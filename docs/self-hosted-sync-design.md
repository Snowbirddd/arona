# Arona Self-Hosted Docker Sync Server — Design Notes

## Goals
- Lightweight, single-container Docker sync server (`arona-sync`) suitable for homelab / LAN / Tailscale / reverse-proxy deployment.
- **Zero-knowledge end-to-end encryption (E2EE)**: the server stores only opaque ciphertext blobs and minimal sync metadata.
- **No external database required**: single embedded SQLite (WAL mode) database in `/data/sync.db`.

---

## 1. Security & Cryptography
- **Local credentials**: Arona stores the user's `Server URL`, `Auth Token`, and `Sync Passphrase` locally using Windows DPAPI (matching `passwords.vault.json`).
- **Key derivation**: Derive a 256-bit `master_sync_key` client-side from the Sync Passphrase + random per-vault salt using Argon2id (or PBKDF2-HMAC-SHA256). The key never leaves the device.
- **Encryption**: Every collection payload is encrypted client-side with **AES-256-GCM** using a fresh 96-bit random nonce and AAD binding `collection || revision`.
- **Server visibility**: Only sees `{ collection, revision, nonce, ciphertext, updated_at, device_id, size_bytes }`.

---

## 2. Synced Collections
Split state into independent collections to avoid monolithic `state.json` conflicts across concurrent devices:

| Collection | Contents | Merge Strategy |
|---|---|---|
| `workspace` | Spaces, Pinned folders/tabs, Favorites, Space Themes, Appearance settings (`hide_top_bar`, `favorites_per_row`, `hidden_top_bar_items`), Adblock rules/allowlist, Boosts, Userscripts | Per-UUID merge with `updated_at` timestamps + deletion tombstones |
| `vault` | Passwords (decrypted from local DPAPI in memory, re-encrypted with `master_sync_key` before upload) | Per-`PasswordEntry.id` LWW (`updated_at`) + deletion tombstones |
| `history` | Browsing history entries | Set union by `(url, visited_at)` capped to rolling recent window |
| `extensions` | Installed extension metadata only (`store_id`, `enabled`, `pinned_to_toolbar`, `source`) | Per-`store_id` merge; other devices download missing Chrome Web Store / Edge Add-ons CRXs locally |

**Not synced (device-local)**:
- `webview2/` cookies, site storage, and cache
- Window position/size
- Local unpacked dev extensions without a store ID
- Today tabs (optional future per-device `devices/<device_id>` snapshot for "Open Tabs on Other Devices")

---

## 3. HTTP API & Conflict Resolution
Single Rust binary (`crates/arona_sync_server`) backed by SQLite WAL:

- `GET /healthz` → `200 OK` healthcheck for Docker.
- `GET /v1/sync/status` → `{ collections: { workspace: rev, vault: rev, history: rev, extensions: rev } }`.
- `GET /v1/sync/{collection}` → `{ revision, nonce, ciphertext, updated_at, device_id }`.
- `PUT /v1/sync/{collection}` (body includes `base_revision`, `nonce`, `ciphertext`, `device_id`):
  - If `base_revision == current_revision`: atomically insert new revision, increment `revision`, retain last ~20 revisions as automatic rollback snapshots, broadcast SSE update, return `200 OK { revision }`.
  - If `base_revision != current_revision`: return `409 Conflict` with latest remote blob → client decrypts remote, runs deterministic per-UUID + tombstone merge, re-encrypts, and retries `PUT`.
- `GET /v1/sync/events` (SSE) → pushes `{ collection, revision, device_id }` when another device commits a revision so open Arona instances pull immediately.

Auth header: `Authorization: Bearer <ARONA_SYNC_AUTH_TOKEN>` (single-user homelab mode by default; extensible to multi-user accounts later).

---

## 4. Docker Deployment
Multi-stage Rust `musl` build into `scratch` / `distroless` (~5–10 MB image, ~5 MB RAM idle):

```yaml
services:
  arona-sync:
    image: arona-sync:latest
    container_name: arona-sync
    restart: unless-stopped
    ports:
      - "8484:8080"
    environment:
      - ARONA_SYNC_AUTH_TOKEN=change-me-to-random-secret
      - ARONA_SYNC_MAX_BLOB_MB=16
      - ARONA_SYNC_HISTORY_LIMIT=20
    volumes:
      - ./data:/data
```

---

## 5. Arona Client Integration (`Settings → Sync`)
- Config fields: **Server URL**, **Auth Token**, **Sync Passphrase** (plus a "Generate Recovery Key" button).
- Per-collection sync toggles (Spaces & Favorites, Passwords, History, Extensions).
- Background behavior:
  - Pull on startup.
  - Debounced push (~3 seconds after `mark_dirty` / vault change).
  - SSE listener (with graceful fallback to periodic polling when offline/reconnecting).
  - Manual **Sync Now** button and live status line (`Synced · rev 14 · just now`).
