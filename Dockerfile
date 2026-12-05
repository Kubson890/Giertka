# syntax=docker/dockerfile:1
FROM rust:1.83-slim-bookworm AS builder

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src

# Kompilacja samego lekkiego serwera bez zależności GUI/GPU/Audio
RUN cargo build --release --no-default-features --bin giertka-server

FROM debian:bookworm-slim

RUN useradd --create-home --shell /bin/bash giertka
WORKDIR /app

COPY --from=builder /src/target/release/giertka-server /usr/local/bin/giertka-server
RUN mkdir -p /data /app/seed_maps && chown -R giertka:giertka /data /app

ENV GIERTKA_DATA_DIR=/data \
    GIERTKA_SEED_DIR=/app/seed_maps \
    GIERTKA_UDP_PORT=27960 \
    GIERTKA_HTTP_PORT=27961

VOLUME ["/data"]
EXPOSE 27960/udp
EXPOSE 27961/tcp

ENTRYPOINT ["/bin/sh", "-c", "mkdir -p /data/maps /data/models && chown -R giertka:giertka /data && exec setpriv --reuid=$(id -u giertka) --regid=$(id -g giertka) --clear-groups /usr/local/bin/giertka-server"]
