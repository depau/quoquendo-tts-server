use std::io::Read;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use quoquendo::export::{self, Format};
use quoquendo::loquendo::resolve_data_dir;
use quoquendo::{catalog, discover_voices, Voice, VoiceDescriptor};
use serde::Deserialize;
use serde_json::json;
use tiny_http::{Header, Request, Response, Server};

struct Entry {
    id: String,
    desc: VoiceDescriptor,
    language: String,
    gender: String,
    sample_text: String,
    // ponytail: voices stay loaded once used (~50 MB each); add eviction if the full image's RAM matters
    voice: OnceLock<Result<Voice, String>>,
}

#[derive(Deserialize)]
struct SpeechReq {
    input: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    voice: String,
    #[serde(default)]
    response_format: Option<String>,
}

fn usage(program: &str) -> String {
    format!(
        "usage: {program} [-a|--addr host:port] [-k|--apikey key] [--voices dir]\n\
         \n\
         OpenAI-compatible text-to-speech server for the Loquendo 7 voices.\n\
           -a, --addr <host:port>  listen address (default 0.0.0.0:8080)\n\
           -k, --apikey <key>      require Bearer auth on /v1/audio/speech\n\
           --voices <dir>          LTTS7 voice root (default /voices)\n\
           -h, --help              show this help\n"
    )
}

fn value(args: &mut impl Iterator<Item = String>, flag: &str, program: &str) -> String {
    match args.next() {
        Some(value) => value,
        None => {
            eprintln!("missing value for {flag}");
            eprintln!("{}", usage(program));
            std::process::exit(2);
        }
    }
}

fn parse_args(program: &str) -> (String, Option<String>, String) {
    let mut args = std::env::args().skip(1);
    let (mut addr, mut apikey, mut voices) = ("0.0.0.0:8080".to_string(), None, "/voices".to_string());
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-a" | "--addr" => addr = value(&mut args, &arg, program),
            "-k" | "--apikey" => apikey = Some(value(&mut args, &arg, program)),
            "--voices" => voices = value(&mut args, &arg, program),
            "-h" | "--help" => {
                print!("{}", usage(program));
                std::process::exit(0);
            }
            _ => {
                eprintln!("unknown argument: {arg}");
                eprintln!("{}", usage(program));
                std::process::exit(2);
            }
        }
    }
    (addr, apikey, voices)
}

fn header(name: &'static str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("fixed response header")
}

fn find<'a>(entries: &'a [Entry], model: &str, voice: &str) -> Option<&'a Entry> {
    for id in [model, voice] {
        let name = if id.len() >= 14 && id[..14].eq_ignore_ascii_case("tts-quoquendo-") {
            &id[14..]
        } else if id.len() >= 13 && id[..13].eq_ignore_ascii_case("tts-loquendo-") {
            &id[13..]
        } else {
            id
        };
        if !name.is_empty() {
            if let Some(entry) = entries.iter().find(|e| e.desc.name.eq_ignore_ascii_case(name)) {
                return Some(entry);
            }
        }
    }
    None
}

fn handle(mut rq: Request, entries: Arc<Vec<Entry>>, apikey: Arc<str>) {
    let start = Instant::now();
    let method = rq.method().to_string();
    let path = rq.url().split('?').next().unwrap_or(rq.url()).to_string();
    let (status, content_type, body, extra, detail): (u16, &str, Vec<u8>, Option<Header>, String) =
        match (method.as_str(), path.as_str()) {
            ("OPTIONS", _) => (204, "text/plain", Vec::new(), None, String::new()),
            ("GET", "/") => (
                200,
                "text/html; charset=utf-8",
                include_str!("index.html").as_bytes().to_vec(),
                Some(header("Cache-Control", "no-cache")),
                String::new(),
            ),
            ("GET", "/v1/models") => {
                let data: Vec<_> = entries
                    .iter()
                    .map(|e| {
                        json!({
                            "id": e.id,
                            "object": "model",
                            "name": e.desc.name,
                            "native_language": e.language,
                            "gender": e.gender,
                            "sample_text": e.sample_text,
                        })
                    })
                    .collect();
                let body = serde_json::to_vec(&json!({ "object": "list", "data": data })).unwrap();
                (200, "application/json; charset=utf-8", body, None, String::new())
            }
            ("POST", "/v1/audio/speech") => {
                if !apikey.is_empty()
                    && !rq.headers().iter().any(|h| {
                        h.field.equiv("Authorization")
                            && h.value.as_str() == format!("Bearer {apikey}")
                    })
                {
                    (
                        401,
                        "text/plain; charset=utf-8",
                        b"Unauthorized".to_vec(),
                        None,
                        String::new(),
                    )
                } else {
                    let mut data = Vec::new();
                    let _ = rq.as_reader().take(1 << 20).read_to_end(&mut data);
                    let req: SpeechReq = match serde_json::from_slice(&data) {
                        Ok(req) => req,
                        Err(_) => {
                            return finish(
                                rq,
                                start,
                                &method,
                                &path,
                                400,
                                "text/plain; charset=utf-8",
                                b"Invalid JSON body".to_vec(),
                                None,
                                String::new(),
                            );
                        }
                    };
                    if req.input.trim().is_empty() {
                        return finish(
                            rq,
                            start,
                            &method,
                            &path,
                            400,
                            "text/plain; charset=utf-8",
                            b"input is empty".to_vec(),
                            None,
                            String::new(),
                        );
                    }
                    if req.input.chars().count() > 4096 {
                        return finish(
                            rq,
                            start,
                            &method,
                            &path,
                            400,
                            "text/plain; charset=utf-8",
                            b"input longer than 4096 characters".to_vec(),
                            None,
                            String::new(),
                        );
                    }
                    let name = req.response_format.unwrap_or_else(|| "mp3".to_string());
                    let Some(fmt) = Format::from_ext(&name) else {
                        return finish(
                            rq,
                            start,
                            &method,
                            &path,
                            400,
                            "text/plain; charset=utf-8",
                            b"Unsupported response format (mp3, opus, flac, wav)".to_vec(),
                            None,
                            String::new(),
                        );
                    };
                    let Some(entry) = find(&entries, &req.model, &req.voice) else {
                        let asked = if req.model.is_empty() { &req.voice } else { &req.model };
                        return finish(
                            rq,
                            start,
                            &method,
                            &path,
                            404,
                            "text/plain; charset=utf-8",
                            format!("Requested voice not found: {asked}").into_bytes(),
                            None,
                            String::new(),
                        );
                    };
                    let voice = match entry.voice.get_or_init(|| Voice::open(&entry.desc)) {
                        Ok(voice) => voice,
                        Err(e) => {
                            return finish(
                                rq,
                                start,
                                &method,
                                &path,
                                500,
                                "text/plain; charset=utf-8",
                                format!("voice {} failed to load: {e}", entry.desc.name).into_bytes(),
                                None,
                                String::new(),
                            );
                        }
                    };
                    let speech = match voice.say(&req.input) {
                        Ok(speech) => speech,
                        Err(e) => {
                            return finish(
                                rq,
                                start,
                                &method,
                                &path,
                                500,
                                "text/plain; charset=utf-8",
                                format!("synthesis failed: {e}").into_bytes(),
                                None,
                                String::new(),
                            );
                        }
                    };
                    let audio = match export::encode(&speech, fmt, None) {
                        Ok(audio) => audio,
                        Err(e) => {
                            return finish(
                                rq,
                                start,
                                &method,
                                &path,
                                500,
                                "text/plain; charset=utf-8",
                                format!("encoding failed: {e}").into_bytes(),
                                None,
                                String::new(),
                            );
                        }
                    };
                    let disposition = header(
                        "Content-Disposition",
                        &format!("attachment; filename=tts.{}", fmt.ext()),
                    );
                    let detail = format!(
                        " voice={} format={} chars={}",
                        entry.desc.name,
                        fmt.ext(),
                        req.input.chars().count()
                    );
                    (200, fmt.mime(), audio, Some(disposition), detail)
                }
            }
            _ => (
                404,
                "text/plain; charset=utf-8",
                b"not found".to_vec(),
                None,
                String::new(),
            ),
        };
    finish(rq, start, &method, &path, status, content_type, body, extra, detail)
}

fn finish(
    rq: Request,
    start: Instant,
    method: &str,
    path: &str,
    status: u16,
    content_type: &str,
    body: Vec<u8>,
    extra: Option<Header>,
    detail: String,
) {
    let mut response = Response::from_data(body).with_status_code(status);
    response.add_header(header("Content-Type", content_type));
    response.add_header(header("Access-Control-Allow-Origin", "*"));
    response.add_header(header("Access-Control-Allow-Methods", "GET, POST, OPTIONS"));
    response.add_header(header("Access-Control-Allow-Headers", "Content-Type, Authorization"));
    if let Some(extra) = extra {
        response.add_header(extra);
    }
    let _ = rq.respond(response);
    eprintln!(
        "{} {} {} {}ms{}",
        method,
        path,
        status,
        start.elapsed().as_millis(),
        detail
    );
}

fn main() {
    let program = std::env::args().next().unwrap_or_else(|| "quoquendo-tts-server".into());
    let (addr, apikey, voices) = parse_args(&program);
    let apikey: Arc<str> = Arc::from(apikey.unwrap_or_default().as_str());

    let data = resolve_data_dir(Path::new(&voices));
    let entries: Vec<Entry> = data
        .as_deref()
        .map(discover_voices)
        .unwrap_or_default()
        .into_iter()
        .map(|desc| {
            let installer = catalog::installer_for(&desc.name);
            Entry {
                id: format!("tts-quoquendo-{}", desc.name.to_lowercase()),
                language: installer
                    .map(|i| i.language.to_string())
                    .unwrap_or_else(|| desc.mother_tongue.clone()),
                gender: installer
                    .map(|i| i.gender.to_string())
                    .unwrap_or_else(|| desc.gender.clone()),
                sample_text: desc.sample_text(),
                desc,
                voice: OnceLock::new(),
            }
        })
        .collect();
    if entries.is_empty() {
        eprintln!("no voices in {voices}; add some with qq-install (see README)");
    }
    let entries = Arc::new(entries);

    let server = match Server::http(&addr) {
        Ok(server) => server,
        Err(e) => {
            eprintln!("cannot listen on {addr}: {e}");
            std::process::exit(1);
        }
    };
    eprintln!("listening on {addr}");
    for rq in server.incoming_requests() {
        let entries = Arc::clone(&entries);
        let apikey = Arc::clone(&apikey);
        std::thread::spawn(move || handle(rq, entries, apikey));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_voices_by_id_or_name() {
        let entries: Vec<Entry> = ["Roberto", "Kate"]
            .into_iter()
            .map(|name| Entry {
                id: format!("tts-quoquendo-{}", name.to_lowercase()),
                desc: VoiceDescriptor {
                    name: name.into(),
                    ..Default::default()
                },
                language: String::new(),
                gender: String::new(),
                sample_text: String::new(),
                voice: OnceLock::new(),
            })
            .collect();
        assert_eq!(find(&entries, "tts-quoquendo-roberto", "").unwrap().desc.name, "Roberto");
        assert_eq!(find(&entries, "tts-loquendo-Roberto", "").unwrap().desc.name, "Roberto");
        assert_eq!(find(&entries, "ROBERTO", "").unwrap().desc.name, "Roberto");
        assert_eq!(find(&entries, "tts-1", "kate").unwrap().desc.name, "Kate");
        assert!(find(&entries, "tts-quoquendo-nobody", "").is_none());
    }
}
