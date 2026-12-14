//! Self-hosted zero-knowledge SQLite-WAL E2EE sync server for Arona Desktop & Android.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arona_core::sync::{
    EncryptedSyncBlob, SyncCollection, SyncServerPairing, build_sync_pairing_uri,
    normalize_sync_server_url,
};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

const IO_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_CONCURRENT_CLIENTS: usize = 128;
const SSE_CHANNEL_CAPACITY: usize = 64;

struct ServerState {
    db: Mutex<Connection>,
    auth_token: String,
    allow_unauthenticated: bool,
    public_url: String,
    max_blob_bytes: usize,
    history_limit: usize,
    sse_subscribers: Mutex<Vec<flume::Sender<String>>>,
    active_clients: AtomicUsize,
}

struct ActiveClientGuard {
    state: Arc<ServerState>,
}

impl ActiveClientGuard {
    fn try_acquire(state: &Arc<ServerState>) -> Option<Self> {
        state
            .active_clients
            .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                (cur < MAX_CONCURRENT_CLIENTS).then_some(cur + 1)
            })
            .ok()
            .map(|_| Self {
                state: Arc::clone(state),
            })
    }
}

impl Drop for ActiveClientGuard {
    fn drop(&mut self) {
        self.state.active_clients.fetch_sub(1, Ordering::AcqRel);
    }
}

enum HeaderReadError {
    TooLarge,
    Io,
}

fn read_bounded_line(
    reader: &mut impl BufRead,
    remaining: &mut usize,
) -> Result<Option<String>, HeaderReadError> {
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf().map_err(|_| HeaderReadError::Io)?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        let (take, found_newline) = match available.iter().position(|&b| b == b'\n') {
            Some(idx) => (idx + 1, true),
            None => (available.len(), false),
        };
        if take > *remaining {
            return Err(HeaderReadError::TooLarge);
        }
        buf.extend_from_slice(&available[..take]);
        *remaining -= take;
        reader.consume(take);
        if found_newline {
            break;
        }
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| HeaderReadError::Io)
}

#[derive(Serialize)]
struct StatusResponse {
    collections: HashMap<String, u64>,
}

#[derive(Deserialize)]
struct AddServerRequest {
    server_url: String,
    #[serde(default)]
    auth_token: String,
}

fn init_db(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         CREATE TABLE IF NOT EXISTS sync_blobs (
             collection TEXT NOT NULL,
             revision INTEGER NOT NULL,
             nonce_b64 TEXT NOT NULL,
             ciphertext_b64 TEXT NOT NULL,
             device_id TEXT NOT NULL,
             updated_at TEXT NOT NULL,
             PRIMARY KEY (collection, revision)
         );",
    )?;
    Ok(conn)
}

fn current_revision(conn: &Connection, collection: &str) -> rusqlite::Result<u64> {
    let rev: Option<i64> = conn
        .query_row(
            "SELECT MAX(revision) FROM sync_blobs WHERE collection = ?1",
            params![collection],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(rev.unwrap_or(0).max(0) as u64)
}

fn load_latest_blob(conn: &Connection, collection: &str) -> rusqlite::Result<Option<EncryptedSyncBlob>> {
    conn.query_row(
        "SELECT revision, nonce_b64, ciphertext_b64, device_id, updated_at
         FROM sync_blobs WHERE collection = ?1 ORDER BY revision DESC LIMIT 1",
        params![collection],
        |row| {
            let rev: i64 = row.get(0)?;
            let updated_str: String = row.get(4)?;
            Ok(EncryptedSyncBlob {
                collection: collection.to_owned(),
                revision: rev.max(0) as u64,
                base_revision: rev.saturating_sub(1).max(0) as u64,
                nonce_b64: row.get(1)?,
                ciphertext_b64: row.get(2)?,
                device_id: row.get(3)?,
                updated_at: chrono::DateTime::parse_from_rfc3339(&updated_str)
                    .ok()
                    .map(|dt| dt.with_timezone(&Utc)),
            })
        },
    )
    .optional()
}

fn is_valid_collection(c: &str) -> bool {
    SyncCollection::ALL.iter().any(|k| k.as_str() == c)
}

fn write_json(stream: &mut TcpStream, status: &str, body: &impl Serialize) {
    let json = serde_json::to_string(body).unwrap_or_else(|_| "{}".to_owned());
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
        json.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff = a.len() ^ b.len();
    for i in 0..max_len {
        let ba = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(ba ^ bb);
    }
    std::hint::black_box(diff) == 0
}

fn check_auth(
    headers: &HashMap<String, String>,
    expected: &str,
    allow_unauthenticated: bool,
) -> bool {
    if expected.is_empty() {
        return allow_unauthenticated;
    }
    headers
        .get("authorization")
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .is_some_and(|tok| constant_time_eq(tok.trim().as_bytes(), expected.as_bytes()))
}

fn handle_client(mut stream: TcpStream, state: Arc<ServerState>) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_stream);
    let mut header_remaining = MAX_HEADER_BYTES;

    let request_line = match read_bounded_line(&mut reader, &mut header_remaining) {
        Ok(Some(line)) => line,
        Ok(None) | Err(HeaderReadError::Io) => return,
        Err(HeaderReadError::TooLarge) => {
            write_json(
                &mut stream,
                "431 Request Header Fields Too Large",
                &serde_json::json!({ "error": "request headers exceed 16 KiB limit" }),
            );
            return;
        }
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let raw_target = parts.next().unwrap_or("/");
    let path = raw_target.split('?').next().unwrap_or("/");

    let header_deadline = std::time::Instant::now() + IO_TIMEOUT;
    let mut headers = HashMap::new();
    let mut content_len = 0usize;
    let mut saw_content_len = false;
    loop {
        let Some(remaining_time) = header_deadline.checked_duration_since(std::time::Instant::now())
        else {
            return;
        };
        let _ = reader.get_ref().set_read_timeout(Some(remaining_time));
        let line = match read_bounded_line(&mut reader, &mut header_remaining) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(HeaderReadError::Io) => return,
            Err(HeaderReadError::TooLarge) => {
                write_json(
                    &mut stream,
                    "431 Request Header Fields Too Large",
                    &serde_json::json!({ "error": "request headers exceed 16 KiB limit" }),
                );
                return;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_owned();
            if key == "transfer-encoding" {
                write_json(
                    &mut stream,
                    "501 Not Implemented",
                    &serde_json::json!({ "error": "Transfer-Encoding is not supported" }),
                );
                return;
            }
            if key == "content-length" {
                let Ok(parsed) = val.parse::<usize>() else {
                    write_json(
                        &mut stream,
                        "400 Bad Request",
                        &serde_json::json!({ "error": "invalid Content-Length" }),
                    );
                    return;
                };
                if saw_content_len && content_len != parsed {
                    write_json(
                        &mut stream,
                        "400 Bad Request",
                        &serde_json::json!({ "error": "conflicting Content-Length headers" }),
                    );
                    return;
                }
                saw_content_len = true;
                content_len = parsed;
            }
            headers.insert(key, val);
        }
    }
    let _ = reader.get_ref().set_read_timeout(Some(IO_TIMEOUT));

    if method == "OPTIONS" {
        let _ = stream.write_all(
            b"HTTP/1.1 204 No Content\r\nAllow: GET, PUT, POST, OPTIONS\r\nConnection: close\r\n\r\n",
        );
        return;
    }

    if method == "GET" && path == "/healthz" {
        write_json(
            &mut stream,
            "200 OK",
            &serde_json::json!({
                "ok": true,
                "service": "arona-sync-server",
                "version": env!("CARGO_PKG_VERSION"),
            }),
        );
        return;
    }

    if !check_auth(&headers, &state.auth_token, state.allow_unauthenticated) {
        write_json(
            &mut stream,
            "401 Unauthorized",
            &serde_json::json!({ "error": "unauthorized" }),
        );
        return;
    }

    if content_len > state.max_blob_bytes {
        write_json(
            &mut stream,
            "413 Payload Too Large",
            &serde_json::json!({ "error": "payload exceeds ARONA_SYNC_MAX_BLOB_MB" }),
        );
        return;
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 && reader.read_exact(&mut body).is_err() {
        write_json(
            &mut stream,
            "400 Bad Request",
            &serde_json::json!({ "error": "truncated body" }),
        );
        return;
    }

    if method == "GET" && path == "/v1/sync/status" {
        let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
        let mut collections = HashMap::new();
        for c in SyncCollection::ALL {
            match current_revision(&conn, c.as_str()) {
                Ok(rev) => {
                    collections.insert(c.as_str().to_owned(), rev);
                }
                Err(e) => {
                    write_json(
                        &mut stream,
                        "500 Internal Server Error",
                        &serde_json::json!({ "error": e.to_string() }),
                    );
                    return;
                }
            }
        }
        write_json(&mut stream, "200 OK", &StatusResponse { collections });
        return;
    }

    if method == "GET" && path == "/v1/sync/pair" {
        let host_hdr = headers
            .get("host")
            .map(|h| format!("http://{h}"))
            .unwrap_or_else(|| state.public_url.clone());
        let pairing = SyncServerPairing {
            server_url: if !state.public_url.is_empty() {
                state.public_url.clone()
            } else {
                host_hdr
            },
            auth_token: state.auth_token.clone(),
            passphrase: None,
            salt_b64: None,
        };
        write_json(
            &mut stream,
            "200 OK",
            &serde_json::json!({
                "server_url": pairing.server_url,
                "pairing_uri": build_sync_pairing_uri(&pairing),
            }),
        );
        return;
    }

    if method == "POST" && path == "/v1/sync/server" {
        let Ok(req) = serde_json::from_slice::<AddServerRequest>(&body) else {
            write_json(
                &mut stream,
                "400 Bad Request",
                &serde_json::json!({ "error": "invalid JSON body" }),
            );
            return;
        };
        let normalized = normalize_sync_server_url(&req.server_url);
        if normalized.is_empty() {
            write_json(
                &mut stream,
                "400 Bad Request",
                &serde_json::json!({ "error": "server_url required" }),
            );
            return;
        }
        let pairing = SyncServerPairing {
            server_url: normalized.clone(),
            auth_token: if req.auth_token.is_empty() {
                state.auth_token.clone()
            } else {
                req.auth_token
            },
            passphrase: None,
            salt_b64: None,
        };
        write_json(
            &mut stream,
            "200 OK",
            &serde_json::json!({
                "ok": true,
                "server_url": normalized,
                "pairing_uri": build_sync_pairing_uri(&pairing),
            }),
        );
        return;
    }

    if method == "GET" && path == "/v1/sync/events" {
        if stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n: connected\n\n",
            )
            .is_err()
            || stream.flush().is_err()
        {
            return;
        }
        let _ = stream.set_read_timeout(None);
        let (tx, rx) = flume::bounded::<String>(SSE_CHANNEL_CAPACITY);
        {
            let mut subs = state
                .sse_subscribers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            subs.retain(|s| !s.is_disconnected());
            subs.push(tx);
        }
        loop {
            match rx.recv_timeout(Duration::from_secs(15)) {
                Ok(msg) => {
                    if stream.write_all(msg.as_bytes()).is_err() || stream.flush().is_err() {
                        break;
                    }
                }
                Err(flume::RecvTimeoutError::Timeout) => {
                    if stream.write_all(b": ping\n\n").is_err() || stream.flush().is_err() {
                        break;
                    }
                }
                Err(flume::RecvTimeoutError::Disconnected) => break,
            }
        }
        return;
    }

    if let Some(collection) = path.strip_prefix("/v1/sync/")
        && is_valid_collection(collection)
    {
        if method == "GET" {
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            match load_latest_blob(&conn, collection) {
                Ok(Some(blob)) => write_json(&mut stream, "200 OK", &blob),
                Ok(None) => write_json(
                    &mut stream,
                    "404 Not Found",
                    &serde_json::json!({ "error": "collection empty", "revision": 0 }),
                ),
                Err(e) => write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &serde_json::json!({ "error": e.to_string() }),
                ),
            }
            return;
        }

        if method == "PUT" {
            let Ok(incoming) = serde_json::from_slice::<EncryptedSyncBlob>(&body) else {
                write_json(
                    &mut stream,
                    "400 Bad Request",
                    &serde_json::json!({ "error": "invalid EncryptedSyncBlob JSON" }),
                );
                return;
            };
            let mut conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let cur_rev = match current_revision(&conn, collection) {
                Ok(rev) => rev,
                Err(e) => {
                    write_json(
                        &mut stream,
                        "500 Internal Server Error",
                        &serde_json::json!({ "error": e.to_string() }),
                    );
                    return;
                }
            };
            if incoming.base_revision != cur_rev {
                let latest = match load_latest_blob(&conn, collection) {
                    Ok(blob) => blob,
                    Err(e) => {
                        write_json(
                            &mut stream,
                            "500 Internal Server Error",
                            &serde_json::json!({ "error": e.to_string() }),
                        );
                        return;
                    }
                };
                write_json(
                    &mut stream,
                    "409 Conflict",
                    &serde_json::json!({
                        "error": "revision conflict",
                        "current_revision": cur_rev,
                        "latest": latest,
                    }),
                );
                return;
            }
            let next_rev = cur_rev + 1;
            let now_str = Utc::now().to_rfc3339();
            let tx_res = (|| -> rusqlite::Result<()> {
                let tx = conn.transaction()?;
                tx.execute(
                    "INSERT INTO sync_blobs (collection, revision, nonce_b64, ciphertext_b64, device_id, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        collection,
                        next_rev as i64,
                        incoming.nonce_b64,
                        incoming.ciphertext_b64,
                        incoming.device_id,
                        now_str
                    ],
                )?;
                let prune_before = next_rev.saturating_sub(state.history_limit as u64);
                if prune_before > 0 {
                    tx.execute(
                        "DELETE FROM sync_blobs WHERE collection = ?1 AND revision <= ?2",
                        params![collection, prune_before as i64],
                    )?;
                }
                tx.commit()?;
                Ok(())
            })();
            drop(conn);

            match tx_res {
                Ok(()) => {
                    let event_payload = serde_json::json!({
                        "collection": collection,
                        "revision": next_rev,
                        "device_id": incoming.device_id,
                    });
                    let frame = format!("event: sync\ndata: {event_payload}\n\n");
                    let mut subs = state
                        .sse_subscribers
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    subs.retain(|tx| tx.try_send(frame.clone()).is_ok());
                    write_json(
                        &mut stream,
                        "200 OK",
                        &serde_json::json!({ "revision": next_rev }),
                    );
                }
                Err(e) => write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &serde_json::json!({ "error": e.to_string() }),
                ),
            }
            return;
        }
    }

    write_json(
        &mut stream,
        "404 Not Found",
        &serde_json::json!({ "error": "not found" }),
    );
}

fn spawn_client(mut conn: TcpStream, state: Arc<ServerState>) {
    let Some(guard) = ActiveClientGuard::try_acquire(&state) else {
        let _ = conn.set_write_timeout(Some(IO_TIMEOUT));
        write_json(
            &mut conn,
            "503 Service Unavailable",
            &serde_json::json!({ "error": "server busy" }),
        );
        return;
    };
    std::thread::spawn(move || {
        let _guard = guard;
        handle_client(conn, state);
    });
}

fn main() {
    let bind_addr = std::env::var("ARONA_SYNC_BIND").unwrap_or_else(|_| "0.0.0.0:8484".to_owned());
    let db_path = PathBuf::from(
        std::env::var("ARONA_SYNC_DB").unwrap_or_else(|_| "/data/sync.db".to_owned()),
    );
    let auth_token = std::env::var("ARONA_SYNC_AUTH_TOKEN")
        .unwrap_or_default()
        .trim()
        .to_owned();
    let allow_unauthenticated = matches!(
        std::env::var("ARONA_SYNC_ALLOW_INSECURE_NO_AUTH")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true" | "yes"
    );
    if auth_token.is_empty() && !allow_unauthenticated {
        eprintln!(
            "error: ARONA_SYNC_AUTH_TOKEN must be set (or set ARONA_SYNC_ALLOW_INSECURE_NO_AUTH=1 to opt in to unauthenticated mode)"
        );
        std::process::exit(1);
    }
    let public_url = std::env::var("ARONA_SYNC_PUBLIC_URL").unwrap_or_default();
    let max_blob_mb: usize = std::env::var("ARONA_SYNC_MAX_BLOB_MB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(16)
        .max(1);
    let history_limit: usize = std::env::var("ARONA_SYNC_HISTORY_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20)
        .max(1);

    let db = init_db(&db_path).expect("failed to open sqlite sync.db");
    let state = Arc::new(ServerState {
        db: Mutex::new(db),
        auth_token,
        allow_unauthenticated,
        public_url,
        max_blob_bytes: max_blob_mb * 1024 * 1024,
        history_limit,
        sse_subscribers: Mutex::new(Vec::new()),
        active_clients: AtomicUsize::new(0),
    });

    let listener = TcpListener::bind(&bind_addr).expect("failed to bind arona-sync-server");
    eprintln!(
        "arona-sync-server listening on http://{bind_addr} (db: {})",
        db_path.display()
    );

    for conn in listener.incoming().flatten() {
        spawn_client(conn, Arc::clone(&state));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    static TEST_DB_SEQ: AtomicUsize = AtomicUsize::new(0);

    struct TestServer {
        addr: SocketAddr,
        db_path: PathBuf,
        token: String,
    }

    impl TestServer {
        fn start(max_blob_bytes: usize) -> Self {
            let seq = TEST_DB_SEQ.fetch_add(1, Ordering::Relaxed);
            let db_path = std::env::temp_dir().join(format!(
                "arona_sync_server_test_{}_{}.db",
                std::process::id(),
                seq
            ));
            let _ = std::fs::remove_file(&db_path);
            let db = init_db(&db_path).expect("init test db");
            let token = "test-secret-token-123".to_owned();
            let state = Arc::new(ServerState {
                db: Mutex::new(db),
                auth_token: token.clone(),
                allow_unauthenticated: false,
                public_url: String::new(),
                max_blob_bytes,
                history_limit: 20,
                sse_subscribers: Mutex::new(Vec::new()),
                active_clients: AtomicUsize::new(0),
            });
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
            let addr = listener.local_addr().expect("local addr");
            std::thread::spawn(move || {
                for conn in listener.incoming().flatten() {
                    spawn_client(conn, Arc::clone(&state));
                }
            });
            Self {
                addr,
                db_path,
                token,
            }
        }

        fn send_raw(&self, req: &str) -> (u16, String) {
            let mut stream = TcpStream::connect(self.addr).expect("connect test server");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("set read timeout");
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .expect("set write timeout");
            stream.write_all(req.as_bytes()).expect("write request");
            stream.flush().expect("flush request");

            let mut resp = String::new();
            let _ = stream.read_to_string(&mut resp);
            let status_code = resp
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|code| code.parse::<u16>().ok())
                .unwrap_or(0);
            let body = resp
                .split_once("\r\n\r\n")
                .map(|(_, b)| b.to_owned())
                .unwrap_or_default();
            (status_code, body)
        }

        fn put_blob(&self, collection: &str, blob: &EncryptedSyncBlob) -> (u16, String) {
            let payload = serde_json::to_string(blob).expect("serialize blob");
            let req = format!(
                "PUT /v1/sync/{collection} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
                self.token,
                payload.len()
            );
            self.send_raw(&req)
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.db_path);
            let _ = std::fs::remove_file(format!("{}-wal", self.db_path.display()));
            let _ = std::fs::remove_file(format!("{}-shm", self.db_path.display()));
        }
    }

    fn sample_blob(base_revision: u64, ciphertext: &str) -> EncryptedSyncBlob {
        EncryptedSyncBlob {
            collection: "workspace".to_owned(),
            revision: base_revision + 1,
            base_revision,
            nonce_b64: "bm9uY2UxMjM0NTY=".to_owned(),
            ciphertext_b64: ciphertext.to_owned(),
            device_id: "device-test-1".to_owned(),
            updated_at: None,
        }
    }

    #[test]
    fn unauthorized_on_missing_and_bad_token() {
        let srv = TestServer::start(1024 * 1024);

        let (status_missing, _) =
            srv.send_raw("GET /v1/sync/status HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(status_missing, 401);

        let (status_bad, _) = srv.send_raw(
            "GET /v1/sync/status HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer wrong-token\r\n\r\n",
        );
        assert_eq!(status_bad, 401);
    }

    #[test]
    fn put_and_get_roundtrip() {
        let srv = TestServer::start(1024 * 1024);

        let (put_status, put_body) = srv.put_blob("workspace", &sample_blob(0, "Y2lwaGVydGV4dDE="));
        assert_eq!(put_status, 200);
        let put_json: serde_json::Value = serde_json::from_str(&put_body).expect("put json");
        assert_eq!(put_json["revision"], 1);

        let get_req = format!(
            "GET /v1/sync/workspace HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\n\r\n",
            srv.token
        );
        let (get_status, get_body) = srv.send_raw(&get_req);
        assert_eq!(get_status, 200);
        let fetched: EncryptedSyncBlob = serde_json::from_str(&get_body).expect("get blob");
        assert_eq!(fetched.collection, "workspace");
        assert_eq!(fetched.revision, 1);
        assert_eq!(fetched.base_revision, 0);
        assert_eq!(fetched.ciphertext_b64, "Y2lwaGVydGV4dDE=");
        assert_eq!(fetched.device_id, "device-test-1");
    }

    #[test]
    fn stale_base_revision_returns_conflict() {
        let srv = TestServer::start(1024 * 1024);

        let (first_status, _) = srv.put_blob("workspace", &sample_blob(0, "Zmlyc3Q="));
        assert_eq!(first_status, 200);

        let (conflict_status, conflict_body) =
            srv.put_blob("workspace", &sample_blob(0, "c3RhbGU="));
        assert_eq!(conflict_status, 409);
        let conflict_json: serde_json::Value =
            serde_json::from_str(&conflict_body).expect("conflict json");
        assert_eq!(conflict_json["current_revision"], 1);
        assert_eq!(conflict_json["latest"]["ciphertext_b64"], "Zmlyc3Q=");
    }

    #[test]
    fn oversized_content_length_returns_payload_too_large() {
        let srv = TestServer::start(1024);

        let req = format!(
            "PUT /v1/sync/workspace HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Length: 999999999\r\n\r\n",
            srv.token
        );
        let (status, _) = srv.send_raw(&req);
        assert_eq!(status, 413);
    }

    #[test]
    fn add_server_never_echoes_passphrase_or_salt() {
        let srv = TestServer::start(1024 * 1024);
        let body = r#"{"server_url":"https://sync.example.com","passphrase":"super-secret","salt_b64":"c2FsdA=="}"#;
        let req = format!(
            "POST /v1/sync/server HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            srv.token,
            body.len()
        );
        let (status, resp_body) = srv.send_raw(&req);
        assert_eq!(status, 200);
        assert!(!resp_body.contains("super-secret"));
        assert!(!resp_body.contains("passphrase"));
        assert!(!resp_body.contains("c2FsdA"));
    }
}
