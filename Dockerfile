FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/quoquendo-tts-server /quoquendo-tts-server

# ponytail: a new alpine:3.23 patch image re-downloads every voice layer; pin by digest if that churn hurts
FROM alpine:3.23 AS os
RUN apk add --no-cache curl jq && adduser -D -H qq && install -d -o qq -g qq /voices
COPY qq-install /usr/local/bin/qq-install
USER qq
EXPOSE 8080
ENTRYPOINT ["quoquendo-tts-server"]

FROM os AS voices-roberto
RUN qq-install Roberto
FROM voices-roberto AS voices-slim
RUN qq-install Luca Kate Juliette Katrin Dave Jorge
FROM voices-slim AS voices-regular
RUN qq-install Leonor Dmitri Olga Stefan Giulia Bernard Amalia Eusebio
FROM voices-regular AS voices-full
RUN qq-install --all

FROM os AS engine
COPY --from=build /quoquendo-tts-server /usr/local/bin/
FROM voices-roberto AS roberto
COPY --from=build /quoquendo-tts-server /usr/local/bin/
FROM voices-slim AS slim
COPY --from=build /quoquendo-tts-server /usr/local/bin/
FROM voices-full AS full
COPY --from=build /quoquendo-tts-server /usr/local/bin/
FROM voices-regular AS regular
COPY --from=build /quoquendo-tts-server /usr/local/bin/
