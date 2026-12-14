FROM rust:alpine AS builder
RUN apk add --no-cache build-base musl-dev
WORKDIR /app
COPY Cargo.lock ./
COPY crates/arona_core ./crates/arona_core
COPY crates/arona_sync_server ./crates/arona_sync_server
RUN cat << 'EOF' > Cargo.toml
[workspace]
resolver = "3"
members = ["crates/arona_core", "crates/arona_sync_server"]

[workspace.package]
version = "0.3.0"
edition = "2024"
license = "MIT"

[workspace.dependencies]
rusqlite = { version = "0.43", features = ["bundled"] }
aes-gcm = "0.10"
aes = "0.8"
cbc = "0.1"
des = "0.8"
pbkdf2 = "0.12"
hmac = "0.12"
sha1 = "0.10"
sha2 = "0.10"
ed25519-dalek = "2"
base64 = "0.23"
flate2 = "1"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
adblock = { version = "0.13.6", default-features = false, features = ["embedded-domain-resolver", "full-regex-handling"] }
url = "2"
psl = "2"
uuid = { version = "1", features = ["v4", "serde"] }
chrono = { version = "0.4", features = ["serde"] }
dirs = "7"
parking_lot = "0.12"
flume = "0.12"
tracing = "0.1"
windows = "0.62"
windows-core = "0.62"
EOF
RUN cargo build --release --bin arona-sync-server

FROM alpine:3.21
COPY --from=builder /app/target/release/arona-sync-server /usr/local/bin/arona-sync-server
ENV ARONA_SYNC_BIND=0.0.0.0:8080
ENV ARONA_SYNC_DB=/data/sync.db
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s CMD wget -qO- http://127.0.0.1:8080/healthz || exit 1
ENTRYPOINT ["/usr/local/bin/arona-sync-server"]
