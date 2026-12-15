# Arona Self-Hosted E2EE Sync Server

Lightweight, zero-knowledge SQLite-WAL sync server (`arona-sync-server`) for Arona Desktop. All workspace, vault, and history payloads are encrypted client-side with AES-256-GCM before leaving your device.

## Quick Start (Docker Compose)

From the repository root:

```bash
export ARONA_SYNC_AUTH_TOKEN="$(openssl rand -base64 24)"
docker compose -f crates/arona_sync_server/docker-compose.yml up -d --build
```

Verify health locally:

```bash
curl http://127.0.0.1:8484/healthz
```

## Reverse Proxy (HTTPS / TLS)

Put Caddy, Nginx, or Traefik in front of port `8484` so devices sync over HTTPS and SSE (`/v1/sync/events`) streams cleanly without proxy buffering.

Example Caddyfile:

```caddyfile
sync.example.com {
    reverse_proxy 127.0.0.1:8484 {
        flush_interval -1
    }
}
```

## Environment Variables

| Variable | Default | Purpose |
|---|---|---|
| `ARONA_SYNC_BIND` | `127.0.0.1:8787` (`0.0.0.0:8080` in Docker) | Listen address |
| `ARONA_SYNC_DB` | `./arona-sync.db` (`/data/sync.db` in Docker) | SQLite WAL file path |
| `ARONA_SYNC_AUTH_TOKEN` | *(empty — requires `-AllowUnauthenticated`)* | Shared Bearer access token |
| `ARONA_SYNC_PUBLIC_URL` | `http://<bind>` | Base URL shown in pairing helpers |
| `ARONA_SYNC_MAX_BLOB_MB` | `16` | Maximum encrypted blob upload size |
| `ARONA_SYNC_HISTORY_LIMIT` | `20` | Revisions retained per collection |

## Pairing in Arona Desktop

1. Open **Settings → Sync** (`arona://settings`).
2. Enter your HTTPS server address, access token (`ARONA_SYNC_AUTH_TOKEN`), and a shared E2EE passphrase (click **Create a passphrase** if starting fresh).
3. Click **Save server** and **Check connection**, then paste the same credentials (or `arona://sync?...` pairing link) on your other devices.
