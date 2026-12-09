# quoquendo-tts-server

An OpenAI-compatible text-to-speech server for the Loquendo 7 voices, powered by
[pure-Rust quoquendo](https://github.com/depau/quoquendo). No Wine, Windows
binaries, ffmpeg or licence key: synthesis and MP3/FLAC/Opus/WAV encoding all
happen in one small native binary.

## Quick start

```sh
docker run --rm -p 8080:8080 ghcr.io/depau/quoquendo-tts-server-roberto
```

Open <http://localhost:8080/> for the web UI, or POST to the API below.

## Images

| Image | Voices |
|---|---|
| `ghcr.io/depau/quoquendo-tts-server-engine` | none (bring your own) |
| `ghcr.io/depau/quoquendo-tts-server-roberto` | Roberto |
| `ghcr.io/depau/quoquendo-tts-server-slim` | Roberto, Luca, Kate, Juliette, Katrin, Dave, Jorge |
| `ghcr.io/depau/quoquendo-tts-server` | slim + Leonor, Dmitri, Olga, Stefan, Giulia, Bernard, Amalia, Eusebio |
| `ghcr.io/depau/quoquendo-tts-server-full` | every voice in the mirror catalog (48) |

Images have `linux/amd64` and `linux/arm64` variants. Tags: `latest` and `v*` version tags.

## Custom images

`qq-install` downloads a voice and its language data from the mirror, verifies
every file's SHA-256, and skips files already present. It runs as the image's
`qq` user, which owns `/voices`:

```Dockerfile
FROM ghcr.io/depau/quoquendo-tts-server-slim
RUN qq-install Paola Simon
```

Use `RUN qq-install --all` for every voice. `QQ_MIRROR_URL` overrides the
default mirror (`https://quoquendo.depau.eu`) if you host your own.

Alternatively mount an already-unpacked LTTS7 voice folder from the quoquendo
app (read-only is enough):

```sh
docker run -v ~/.local/share/quoquendo/LTTS7:/voices:ro ghcr.io/depau/quoquendo-tts-server-engine
```

## API

`POST /v1/audio/speech`:

| Field | Type | Notes |
|---|---|---|
| `input` | string | Text to speak; required, at most 4096 characters |
| `model` | string | `tts-quoquendo-<voice>`, `tts-loquendo-<voice>`, or a bare voice name (case-insensitive) |
| `voice` | string | Fallback when `model` does not name a voice, e.g. `model: "tts-1"` |
| `response_format` | string | `mp3` (default), `opus`, `flac`, or `wav` |
| `speed`, `instructions`, `stream_format` | — | Accepted and ignored; quoquendo has no rate control or Loquendo parameters |

```sh
curl http://localhost:8080/v1/audio/speech \
  -H "Content-Type: application/json" \
  -d '{"model":"tts-quoquendo-roberto","input":"Attenzione! Allontanarsi dalla linea gialla."}' \
  -o roberto.mp3
```

`GET /v1/models` returns `{"object":"list","data":[{ "id", "object", "name",
"native_language", "gender", "sample_text" }]}` and needs no API key. Only
`POST /v1/audio/speech` is authenticated when a key is configured.

CORS allows all origins; `OPTIONS` returns 204. Responses are whole files, not
streams.

## CLI flags

| Flag | Default | Meaning |
|---|---|---|
| `-a`, `--addr` | `0.0.0.0:8080` | Listen address |
| `-k`, `--apikey` | none | Require `Authorization: Bearer <key>` on speech requests |
| `--voices` | `/voices` | LTTS7 root, its `data` folder, or a voice folder |
| `-h`, `--help` | — | Print usage |

## Local development

```sh
cargo run --release -- --voices ~/.local/share/quoquendo/LTTS7
cargo test
```

## Disclaimer

This project is an unofficial wrapper and is not affiliated with Loquendo or
Nuance. Loquendo TTS 7 is long-discontinued abandonware. Voice data is
downloaded from the quoquendo mirror at image build time; no voice files are
included in this repository.
