//! Pure-Rust multi-browser History and Password importer (Chromium, Gecko, and CSV/JSON exports).
//!
//! Strictly read-only on source browser profiles (copies SQLite databases + `-wal`/`-shm` to a
//! temporary snapshot before opening with `SQLITE_OPEN_READ_ONLY`). Never bypasses Chromium `v20`
//! App-Bound Encryption or Gecko Primary Passwords.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use aes::Aes256;
use aes::cipher::block_padding::NoPadding;
use aes::cipher::{BlockDecryptMut, KeyIvInit};
use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit as AeadKeyInit, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use chrono::{DateTime, TimeZone, Utc};
use des::TdesEde3;
use hmac::{Hmac, Mac};
use pbkdf2::pbkdf2_hmac;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use sha1::{Digest as _, Sha1};
use sha2::Sha256;
use uuid::Uuid;

use crate::model::{BookmarkNode, BrowserData, HistoryEntry};
use crate::password_vault::{PasswordEntry, PasswordVault, dpapi_unprotect};

type Aes256CbcDec = cbc::Decryptor<Aes256>;
type Des3CbcDec = cbc::Decryptor<TdesEde3>;
type HmacSha1 = Hmac<Sha1>;

const WEBKIT_TO_UNIX_EPOCH_US: i64 = 11_644_473_600_000_000;
const NSS_MAGIC_KEY_ID: [u8; 16] = [
    0xf8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
];

/// Supported desktop browser engines / distributions detected on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserKind {
    Zen,
    Firefox,
    LibreWolf,
    Floorp,
    Chrome,
    Edge,
    Brave,
    Vivaldi,
    Opera,
    OperaGx,
    Custom,
}

impl BrowserKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Zen => "Zen Browser",
            Self::Firefox => "Mozilla Firefox",
            Self::LibreWolf => "LibreWolf",
            Self::Floorp => "Floorp",
            Self::Chrome => "Google Chrome",
            Self::Edge => "Microsoft Edge",
            Self::Brave => "Brave",
            Self::Vivaldi => "Vivaldi",
            Self::Opera => "Opera",
            Self::OperaGx => "Opera GX",
            Self::Custom => "Custom Profile",
        }
    }

    pub const fn is_gecko(self) -> bool {
        matches!(
            self,
            Self::Zen | Self::Firefox | Self::LibreWolf | Self::Floorp
        )
    }
}

/// Discovered local browser profile directory with available import capabilities.
#[derive(Debug, Clone)]
pub struct DetectedBrowserProfile {
    pub browser: BrowserKind,
    pub profile_name: String,
    pub profile_dir: PathBuf,
    pub local_state_path: Option<PathBuf>,
    pub has_history: bool,
    pub has_passwords: bool,
    pub has_zen_workspace: bool,
}

impl DetectedBrowserProfile {
    /// Whether this profile has a bookmark store (`Bookmarks` JSON or `places.sqlite`).
    pub fn has_bookmarks(&self) -> bool {
        if self.browser.is_gecko() {
            self.profile_dir.join("places.sqlite").is_file()
        } else {
            self.profile_dir.join("Bookmarks").is_file()
        }
    }
}

/// Result metrics from importing browser history.
#[derive(Debug, Clone)]
pub struct HistoryImportReport {
    pub source: String,
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

/// Result metrics from importing saved credentials.
#[derive(Debug, Clone)]
pub struct PasswordImportReport {
    pub source: String,
    pub added: usize,
    pub updated: usize,
    pub skipped_empty: usize,
    pub skipped_app_bound: usize,
    pub error_note: Option<String>,
}

/// Scans standard Windows locations for Gecko and Chromium browser profiles.
pub fn discover_browser_profiles() -> Vec<DetectedBrowserProfile> {
    let mut found = Vec::new();
    let appdata = dirs::config_dir(); // %APPDATA% on Windows
    let local = dirs::data_local_dir(); // %LOCALAPPDATA% on Windows

    if let Some(roaming) = appdata.as_deref() {
        scan_gecko_root(&roaming.join("zen").join("Profiles"), BrowserKind::Zen, &mut found);
        scan_gecko_root(
            &roaming.join("Mozilla").join("Firefox").join("Profiles"),
            BrowserKind::Firefox,
            &mut found,
        );
        scan_gecko_root(
            &roaming.join("LibreWolf").join("Profiles"),
            BrowserKind::LibreWolf,
            &mut found,
        );
        scan_gecko_root(
            &roaming.join("Floorp").join("Profiles"),
            BrowserKind::Floorp,
            &mut found,
        );
        scan_single_chromium_dir(
            &roaming.join("Opera Software").join("Opera Stable"),
            BrowserKind::Opera,
            "Opera Stable",
            &mut found,
        );
        scan_single_chromium_dir(
            &roaming.join("Opera Software").join("Opera GX Stable"),
            BrowserKind::OperaGx,
            "Opera GX",
            &mut found,
        );
    }

    if let Some(local_dir) = local.as_deref() {
        scan_chromium_root(
            &local_dir.join("Google").join("Chrome").join("User Data"),
            BrowserKind::Chrome,
            &mut found,
        );
        scan_chromium_root(
            &local_dir.join("Microsoft").join("Edge").join("User Data"),
            BrowserKind::Edge,
            &mut found,
        );
        scan_chromium_root(
            &local_dir
                .join("BraveSoftware")
                .join("Brave-Browser")
                .join("User Data"),
            BrowserKind::Brave,
            &mut found,
        );
        scan_chromium_root(
            &local_dir.join("Vivaldi").join("User Data"),
            BrowserKind::Vivaldi,
            &mut found,
        );
    }

    found
}

fn scan_gecko_root(root: &Path, browser: BrowserKind, out: &mut Vec<DetectedBrowserProfile>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let has_history = dir.join("places.sqlite").is_file();
        let has_passwords = dir.join("logins.json").is_file() && dir.join("key4.db").is_file();
        let has_zen_workspace = browser == BrowserKind::Zen
            && (dir.join("zen-sessions.jsonlz4").is_file()
                || dir
                    .join("sessionstore-backups")
                    .join("recovery.jsonlz4")
                    .is_file());
        if !has_history && !has_passwords && !has_zen_workspace {
            continue;
        }
        let raw_name = entry.file_name().to_string_lossy().into_owned();
        let profile_name = raw_name
            .split_once('.')
            .map(|(_, right)| right.to_owned())
            .unwrap_or(raw_name);
        out.push(DetectedBrowserProfile {
            browser,
            profile_name,
            profile_dir: dir,
            local_state_path: None,
            has_history,
            has_passwords,
            has_zen_workspace,
        });
    }
}

fn read_chromium_profile_names(local_state_path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(raw) = fs::read_to_string(local_state_path) else {
        return map;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return map;
    };
    if let Some(cache) = val
        .pointer("/profile/info_cache")
        .and_then(|v| v.as_object())
    {
        for (dir_name, info) in cache {
            if let Some(name) = info.get("name").and_then(|n| n.as_str())
                && !name.trim().is_empty()
            {
                map.insert(dir_name.clone(), name.trim().to_owned());
            }
        }
    }
    map
}

fn scan_chromium_root(root: &Path, browser: BrowserKind, out: &mut Vec<DetectedBrowserProfile>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let ls_path = root.join("Local State");
    let local_state_opt = ls_path.is_file().then_some(ls_path.clone());
    let friendly_names = read_chromium_profile_names(&ls_path);

    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let folder_name = entry.file_name().to_string_lossy().into_owned();
        if folder_name != "Default" && !folder_name.starts_with("Profile ") {
            continue;
        }
        let has_history = dir.join("History").is_file();
        let has_passwords = dir.join("Login Data").is_file();
        if !has_history && !has_passwords {
            continue;
        }
        let profile_name = friendly_names
            .get(&folder_name)
            .cloned()
            .unwrap_or(folder_name);
        out.push(DetectedBrowserProfile {
            browser,
            profile_name,
            profile_dir: dir,
            local_state_path: local_state_opt.clone(),
            has_history,
            has_passwords,
            has_zen_workspace: false,
        });
    }
}

fn scan_single_chromium_dir(
    dir: &Path,
    browser: BrowserKind,
    default_name: &str,
    out: &mut Vec<DetectedBrowserProfile>,
) {
    if !dir.is_dir() {
        return;
    }
    let has_history = dir.join("History").is_file();
    let has_passwords = dir.join("Login Data").is_file();
    if !has_history && !has_passwords {
        return;
    }
    let ls = dir.join("Local State");
    let local_state_path = ls.is_file().then_some(ls);
    out.push(DetectedBrowserProfile {
        browser,
        profile_name: default_name.to_owned(),
        profile_dir: dir.to_path_buf(),
        local_state_path,
        has_history,
        has_passwords,
        has_zen_workspace: false,
    });
}

struct SnapshotDb {
    temp_dir: PathBuf,
    /// `Option` so `Drop` can close it first: Windows refuses to delete a file SQLite holds open.
    conn: Option<Connection>,
}

impl SnapshotDb {
    fn conn(&self) -> &Connection {
        self.conn.as_ref().expect("snapshot connection is open until drop")
    }
}

impl Drop for SnapshotDb {
    fn drop(&mut self) {
        drop(self.conn.take());
        if let Err(err) = fs::remove_dir_all(&self.temp_dir) {
            eprintln!("[arona_core::browser_import] failed to remove snapshot {}: {err}", self.temp_dir.display());
        }
    }
}

fn open_sqlite_snapshot(db_path: &Path) -> Result<SnapshotDb, String> {
    if !db_path.is_file() {
        return Err(format!("Database file not found: {}", db_path.display()));
    }
    let temp_dir = std::env::temp_dir().join(format!("arc_import_db_{}", Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).map_err(|e| format!("create temp dir failed: {e}"))?;

    let file_name = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("snapshot.sqlite");
    let dst_db = temp_dir.join(file_name);
    if let Err(err) = fs::copy(db_path, &dst_db) {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(format!(
            "Failed to copy {} (close browser if locked): {err}",
            db_path.display()
        ));
    }

    for suffix in ["-wal", "-shm"] {
        let mut wal_os = db_path.as_os_str().to_os_string();
        wal_os.push(suffix);
        let src_wal = PathBuf::from(wal_os);
        if src_wal.is_file() {
            let mut dst_os = dst_db.as_os_str().to_os_string();
            dst_os.push(suffix);
            let _ = fs::copy(&src_wal, PathBuf::from(dst_os));
        }
    }

    match Connection::open_with_flags(&dst_db, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(conn) => Ok(SnapshotDb {
            temp_dir,
            conn: Some(conn),
        }),
        Err(err) => {
            let _ = fs::remove_dir_all(&temp_dir);
            Err(format!("Failed to open SQLite snapshot: {err}"))
        }
    }
}

fn webkit_us_to_utc(webkit_us: i64) -> DateTime<Utc> {
    if webkit_us <= WEBKIT_TO_UNIX_EPOCH_US {
        return Utc::now();
    }
    let unix_us = webkit_us - WEBKIT_TO_UNIX_EPOCH_US;
    let secs = unix_us.div_euclid(1_000_000);
    let nanos = (unix_us.rem_euclid(1_000_000) * 1000) as u32;
    Utc.timestamp_opt(secs, nanos)
        .single()
        .unwrap_or_else(Utc::now)
}

fn prtime_us_to_utc(prtime_us: i64) -> DateTime<Utc> {
    if prtime_us <= 0 {
        return Utc::now();
    }
    let secs = prtime_us.div_euclid(1_000_000);
    let nanos = (prtime_us.rem_euclid(1_000_000) * 1000) as u32;
    Utc.timestamp_opt(secs, nanos)
        .single()
        .unwrap_or_else(Utc::now)
}

fn read_chromium_history_entries(db_path: &Path) -> Result<(Vec<HistoryEntry>, usize), String> {
    let snap = open_sqlite_snapshot(db_path)?;
    let mut stmt = snap
        .conn()
        .prepare(
            "SELECT url, title, visit_count, last_visit_time FROM urls \
             WHERE hidden = 0 AND last_visit_time > 0 ORDER BY last_visit_time DESC LIMIT 5000",
        )
        .map_err(|e| format!("Chromium History query failed: {e}"))?;

    let mut out = Vec::new();
    let mut skipped = 0_usize;
    let mut rows = stmt
        .query([])
        .map_err(|e| format!("Chromium History read failed: {e}"))?;
    while let Some(row) = rows
        .next()
        .map_err(|e| format!("Chromium History row failed: {e}"))?
    {
        let url: String = row.get(0).unwrap_or_default();
        let title: String = row.get(1).unwrap_or_default();
        let visits: i64 = row.get(2).unwrap_or(1);
        let ts: i64 = row.get(3).unwrap_or(0);
        if !url.starts_with("http://") && !url.starts_with("https://") {
            skipped += 1;
            continue;
        }
        out.push(HistoryEntry {
            url,
            title,
            visited_at: webkit_us_to_utc(ts),
            visit_count: visits.max(1) as u32,
        });
    }
    Ok((out, skipped))
}

fn read_gecko_history_entries(db_path: &Path) -> Result<(Vec<HistoryEntry>, usize), String> {
    let snap = open_sqlite_snapshot(db_path)?;
    let mut stmt = snap
        .conn()
        .prepare(
            "SELECT url, COALESCE(title, ''), COALESCE(visit_count, 1), COALESCE(last_visit_date, 0) \
             FROM moz_places WHERE hidden = 0 AND last_visit_date IS NOT NULL AND last_visit_date > 0 \
             ORDER BY last_visit_date DESC LIMIT 5000",
        )
        .map_err(|e| format!("Gecko places.sqlite query failed: {e}"))?;

    let mut out = Vec::new();
    let mut skipped = 0_usize;
    let mut rows = stmt
        .query([])
        .map_err(|e| format!("Gecko places.sqlite read failed: {e}"))?;
    while let Some(row) = rows
        .next()
        .map_err(|e| format!("Gecko places.sqlite row failed: {e}"))?
    {
        let url: String = row.get(0).unwrap_or_default();
        let title: String = row.get(1).unwrap_or_default();
        let visits: i64 = row.get(2).unwrap_or(1);
        let ts: i64 = row.get(3).unwrap_or(0);
        if !url.starts_with("http://") && !url.starts_with("https://") {
            skipped += 1;
            continue;
        }
        out.push(HistoryEntry {
            url,
            title,
            visited_at: prtime_us_to_utc(ts),
            visit_count: visits.max(1) as u32,
        });
    }
    Ok((out, skipped))
}

/// Imports browsing history from a discovered browser profile into `data`.
pub fn import_history_from_profile(
    profile: &DetectedBrowserProfile,
    data: &mut BrowserData,
) -> Result<HistoryImportReport, String> {
    let source = format!("{} ({})", profile.browser.label(), profile.profile_name);
    let (entries, skipped) = if profile.browser.is_gecko() {
        read_gecko_history_entries(&profile.profile_dir.join("places.sqlite"))?
    } else {
        read_chromium_history_entries(&profile.profile_dir.join("History"))?
    };
    let (added, updated) = data.merge_imported_history(entries);
    Ok(HistoryImportReport {
        source,
        added,
        updated,
        skipped,
    })
}

/// Imports history from a custom browser profile folder or direct `History` / `places.sqlite` file.
pub fn import_history_from_path(
    path: &Path,
    data: &mut BrowserData,
) -> Result<HistoryImportReport, String> {
    let (is_gecko, db_path) = if path.is_file() {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.contains("places") || name.ends_with(".sqlite") {
            (true, path.to_path_buf())
        } else {
            (false, path.to_path_buf())
        }
    } else if path.is_dir() {
        let places = path.join("places.sqlite");
        let chromium = path.join("History");
        if places.is_file() {
            (true, places)
        } else if chromium.is_file() {
            (false, chromium)
        } else {
            return Err(format!(
                "No History or places.sqlite found inside {}",
                path.display()
            ));
        }
    } else {
        return Err(format!("Path does not exist: {}", path.display()));
    };

    let (entries, skipped) = if is_gecko {
        read_gecko_history_entries(&db_path)?
    } else {
        read_chromium_history_entries(&db_path)?
    };
    let (added, updated) = data.merge_imported_history(entries);
    Ok(HistoryImportReport {
        source: db_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Custom History")
            .to_owned(),
        added,
        updated,
        skipped,
    })
}

/// Parses a Chromium `Bookmarks` JSON file into top-level root folders.
fn parse_chromium_bookmarks(raw: &str) -> Result<Vec<BookmarkNode>, String> {
    fn convert(v: &serde_json::Value, depth: usize) -> Option<BookmarkNode> {
        let name = v.get("name").and_then(|n| n.as_str()).unwrap_or("").to_owned();
        match v.get("type").and_then(|t| t.as_str()) {
            Some("url") => Some(BookmarkNode::Link {
                title: name,
                url: v.get("url")?.as_str()?.to_owned(),
            }),
            Some("folder") if depth < 32 => Some(BookmarkNode::Folder {
                name,
                children: v
                    .get("children")
                    .and_then(|c| c.as_array())
                    .map(|c| c.iter().filter_map(|n| convert(n, depth + 1)).collect())
                    .unwrap_or_default(),
            }),
            _ => None,
        }
    }
    let val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("Bookmarks JSON parse failed: {e}"))?;
    let roots = val.get("roots").ok_or("Bookmarks JSON has no roots")?;
    Ok([
        ("bookmark_bar", "Bookmarks Bar"),
        ("other", "Other Bookmarks"),
        ("synced", "Mobile Bookmarks"),
    ]
    .into_iter()
    .filter_map(|(key, label)| match convert(roots.get(key)?, 0)? {
        BookmarkNode::Folder { children, .. } => Some(BookmarkNode::Folder {
            name: label.to_owned(),
            children,
        }),
        link => Some(link),
    })
    .collect())
}

/// `moz_bookmarks` row: (id, type, parent, title, url, guid); type 1 = bookmark, 2 = folder.
type GeckoBookmarkRow = (i64, i64, i64, String, Option<String>, String);

/// Reads Gecko `moz_bookmarks` + `moz_places` into top-level root folders (tags are skipped).
fn read_gecko_bookmarks(conn: &Connection) -> Result<Vec<BookmarkNode>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT b.id, b.type, b.parent, COALESCE(b.title, ''), p.url, COALESCE(b.guid, '') \
             FROM moz_bookmarks b LEFT JOIN moz_places p ON b.fk = p.id \
             ORDER BY b.parent, b.position",
        )
        .map_err(|e| format!("places.sqlite bookmark query failed: {e}"))?;
    let rows: Vec<GeckoBookmarkRow> = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })
        .map_err(|e| format!("places.sqlite bookmark read failed: {e}"))?
        .filter_map(Result::ok)
        .collect();
    let mut children: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        children.entry(row.2).or_default().push(i);
    }
    fn build(
        idx: usize,
        rows: &[GeckoBookmarkRow],
        children: &HashMap<i64, Vec<usize>>,
        depth: usize,
    ) -> Option<BookmarkNode> {
        let (id, kind, _, title, url, _) = &rows[idx];
        match kind {
            1 => Some(BookmarkNode::Link {
                title: title.clone(),
                url: url.clone()?,
            }),
            2 if depth < 32 => Some(BookmarkNode::Folder {
                name: title.clone(),
                children: children
                    .get(id)
                    .map(|c| {
                        c.iter()
                            .filter_map(|&i| build(i, rows, children, depth + 1))
                            .collect()
                    })
                    .unwrap_or_default(),
            }),
            _ => None,
        }
    }
    let root_id = rows
        .iter()
        .find(|r| r.5 == "root________")
        .map(|r| r.0)
        .ok_or("places.sqlite has no bookmark root")?;
    Ok(children
        .get(&root_id)
        .into_iter()
        .flatten()
        .filter_map(|&i| {
            let label = match rows[i].5.as_str() {
                "menu________" => "Bookmarks Menu",
                "toolbar_____" => "Bookmarks Toolbar",
                "unfiled_____" => "Other Bookmarks",
                "mobile______" => "Mobile Bookmarks",
                _ => return None, // tags________ and unknown roots
            };
            match build(i, &rows, &children, 0)? {
                BookmarkNode::Folder { children, .. } => Some(BookmarkNode::Folder {
                    name: label.to_owned(),
                    children,
                }),
                link => Some(link),
            }
        })
        .collect())
}

/// Imports bookmarks into a pinned "Imported Bookmarks (<Browser>)" folder in the active Space.
/// Returns the number of http(s) links imported.
pub fn import_bookmarks_from_profile(
    profile: &DetectedBrowserProfile,
    data: &mut BrowserData,
) -> Result<usize, String> {
    let roots = if profile.browser.is_gecko() {
        let snap = open_sqlite_snapshot(&profile.profile_dir.join("places.sqlite"))?;
        read_gecko_bookmarks(snap.conn())?
    } else {
        let path = profile.profile_dir.join("Bookmarks");
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        parse_chromium_bookmarks(&raw)?
    };
    let folder = format!("Imported Bookmarks ({})", profile.browser.label());
    Ok(data.import_bookmark_tree(&folder, roots))
}

fn find_chromium_local_state(profile_dir: &Path, explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit
        && p.is_file()
    {
        return Some(p.to_path_buf());
    }
    let direct = profile_dir.join("Local State");
    if direct.is_file() {
        return Some(direct);
    }
    profile_dir
        .parent()
        .map(|p| p.join("Local State"))
        .filter(|p| p.is_file())
}

fn read_chromium_master_key(local_state_path: &Path) -> Result<Vec<u8>, String> {
    let raw = fs::read_to_string(local_state_path)
        .map_err(|e| format!("Failed to read Local State: {e}"))?;
    let val: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid Local State JSON: {e}"))?;
    let b64 = val
        .pointer("/os_crypt/encrypted_key")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Local State missing os_crypt.encrypted_key".to_owned())?;
    let decoded = BASE64_STANDARD
        .decode(b64.trim())
        .map_err(|e| format!("Invalid base64 encrypted_key: {e}"))?;
    let rest = decoded
        .strip_prefix(b"DPAPI")
        .ok_or_else(|| "Chromium encrypted_key missing DPAPI header".to_owned())?;
    dpapi_unprotect(rest)
}

fn decrypt_chromium_login_blob(blob: &[u8], master_key: Option<&[u8]>) -> Result<Option<String>, &'static str> {
    if blob.is_empty() {
        return Ok(None);
    }
    if blob.starts_with(b"v20") {
        return Err("v20");
    }
    if (blob.starts_with(b"v10") || blob.starts_with(b"v11")) && blob.len() >= 31 {
        let Some(key) = master_key else {
            return Err("missing_key");
        };
        let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "bad_key")?;
        let nonce = Nonce::from_slice(&blob[3..15]);
        let pt = cipher.decrypt(nonce, &blob[15..]).map_err(|_| "decrypt")?;
        return Ok(String::from_utf8(pt).ok());
    }
    match dpapi_unprotect(blob) {
        Ok(pt) => Ok(String::from_utf8(pt).ok()),
        Err(_) => Err("dpapi"),
    }
}

fn import_chromium_passwords(
    profile: &DetectedBrowserProfile,
    vault: &mut PasswordVault,
) -> Result<PasswordImportReport, String> {
    let source = format!("{} ({})", profile.browser.label(), profile.profile_name);
    let login_db = profile.profile_dir.join("Login Data");
    let snap = open_sqlite_snapshot(&login_db)?;

    let master_key =
        find_chromium_local_state(&profile.profile_dir, profile.local_state_path.as_deref())
            .and_then(|p| read_chromium_master_key(&p).ok());

    let mut stmt = snap
        .conn()
        .prepare(
            "SELECT origin_url, action_url, username_value, password_value \
             FROM logins WHERE blacklisted_by_user = 0",
        )
        .map_err(|e| format!("Chromium Login Data query failed: {e}"))?;

    let mut added = 0_usize;
    let mut updated = 0_usize;
    let mut skipped_empty = 0_usize;
    let mut skipped_app_bound = 0_usize;

    let mut rows = stmt
        .query([])
        .map_err(|e| format!("Chromium Login Data read failed: {e}"))?;
    while let Some(row) = rows
        .next()
        .map_err(|e| format!("Chromium Login Data row failed: {e}"))?
    {
        let origin_url: String = row.get(0).unwrap_or_default();
        let action_url: String = row.get(1).unwrap_or_default();
        let username: String = row.get(2).unwrap_or_default();
        let pw_blob: Vec<u8> = row.get(3).unwrap_or_default();

        let url = if !origin_url.trim().is_empty() {
            origin_url
        } else {
            action_url
        };
        if url.trim().is_empty() {
            skipped_empty += 1;
            continue;
        }

        match decrypt_chromium_login_blob(&pw_blob, master_key.as_deref()) {
            Ok(Some(password)) if !password.is_empty() => {
                let entry = PasswordEntry::new(url, username, password, source.clone());
                if vault.upsert(entry) {
                    added += 1;
                } else {
                    updated += 1;
                }
            }
            Err("v20") => skipped_app_bound += 1,
            _ => skipped_empty += 1,
        }
    }

    let error_note = if skipped_app_bound > 0 {
        Some(format!(
            "{skipped_app_bound} login(s) use Chromium v20 App-Bound Encryption. Export passwords as CSV from your browser and use CSV Import below."
        ))
    } else {
        None
    };

    Ok(PasswordImportReport {
        source,
        added,
        updated,
        skipped_empty,
        skipped_app_bound,
        error_note,
    })
}

// --- Compact ASN.1 DER parser for Gecko key4.db & logins.json ---

#[derive(Debug, Clone)]
enum DerItem {
    Sequence(Vec<DerItem>),
    Oid(Vec<u8>),
    OctetString(Vec<u8>),
    Integer(Vec<u8>),
    Other,
}

const MAX_DER_DEPTH: usize = 32;

fn parse_der(input: &[u8]) -> Result<(DerItem, &[u8]), String> {
    parse_der_depth(input, 0)
}

fn parse_der_depth(input: &[u8], depth: usize) -> Result<(DerItem, &[u8]), String> {
    if depth >= MAX_DER_DEPTH {
        return Err("ASN.1 DER nesting depth exceeds limit".to_owned());
    }
    let (&tag, rest) = input
        .split_first()
        .ok_or_else(|| "Unexpected end of ASN.1 DER".to_owned())?;
    let (&len_byte, mut body) = rest
        .split_first()
        .ok_or_else(|| "Missing DER length".to_owned())?;
    let len = if len_byte & 0x80 == 0 {
        len_byte as usize
    } else {
        let count = (len_byte & 0x7f) as usize;
        if count == 0 || count > 4 || body.len() < count {
            return Err("Invalid DER length encoding".to_owned());
        }
        let mut acc = 0usize;
        for &b in &body[..count] {
            acc = (acc << 8) | (b as usize);
        }
        body = &body[count..];
        acc
    };
    if body.len() < len {
        return Err("Truncated DER payload".to_owned());
    }
    let (payload, tail) = body.split_at(len);
    let item = match tag {
        0x30 => {
            let mut items = Vec::new();
            let mut cursor = payload;
            while !cursor.is_empty() {
                let (child, next) = parse_der_depth(cursor, depth + 1)?;
                items.push(child);
                cursor = next;
            }
            DerItem::Sequence(items)
        }
        0x06 => DerItem::Oid(payload.to_vec()),
        0x04 => DerItem::OctetString(payload.to_vec()),
        0x02 => DerItem::Integer(payload.to_vec()),
        _ => DerItem::Other,
    };
    Ok((item, tail))
}

fn der_as_seq(item: &DerItem) -> Result<&[DerItem], String> {
    match item {
        DerItem::Sequence(v) => Ok(v),
        _ => Err("Expected ASN.1 SEQUENCE".to_owned()),
    }
}

fn der_as_bytes(item: &DerItem) -> Result<&[u8], String> {
    match item {
        DerItem::OctetString(b) | DerItem::Oid(b) | DerItem::Integer(b) => Ok(b),
        _ => Err("Expected ASN.1 bytes/OID/integer".to_owned()),
    }
}

fn der_as_u32(item: &DerItem) -> Result<u32, String> {
    let mut bytes = der_as_bytes(item)?;
    if bytes.is_empty() || (bytes[0] & 0x80) != 0 {
        return Err("Invalid unsigned ASN.1 integer".to_owned());
    }
    if bytes.len() > 1 && bytes[0] == 0 {
        bytes = &bytes[1..];
    }
    if bytes.len() > 4 {
        return Err("ASN.1 integer exceeds u32 range".to_owned());
    }
    let mut acc = 0_u32;
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
    }
    Ok(acc)
}

fn unpad_pkcs7(buf: &[u8], block_size: usize) -> Result<Vec<u8>, String> {
    if buf.is_empty() || buf.len() % block_size != 0 {
        return Err("Invalid PKCS#7 padded buffer length".to_owned());
    }
    let pad = *buf.last().unwrap() as usize;
    if pad == 0 || pad > block_size || pad > buf.len() {
        return Err("Invalid PKCS#7 padding byte".to_owned());
    }
    if buf[buf.len() - pad..].iter().any(|&b| usize::from(b) != pad) {
        return Err("Invalid PKCS#7 padding pattern".to_owned());
    }
    Ok(buf[..buf.len() - pad].to_vec())
}

fn decrypt_nss_pbe_blob(
    der_bytes: &[u8],
    global_salt: &[u8],
    primary_pw: &str,
) -> Result<Vec<u8>, String> {
    // 1.2.840.113549.1.5.13 (PBES2)
    const OID_PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];
    // 1.2.840.113549.1.12.5.1.3 (pbeWithSHA1And3-KeyTripleDES-CBC / NSS legacy)
    const OID_NSS_PBE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x05, 0x01, 0x03];

    let (root, _) = parse_der(der_bytes)?;
    let root_seq = der_as_seq(&root)?;
    if root_seq.len() < 2 {
        return Err("Invalid NSS encrypted blob".to_owned());
    }
    let alg_seq = der_as_seq(&root_seq[0])?;
    let ciphertext = der_as_bytes(&root_seq[1])?;
    if alg_seq.len() < 2 {
        return Err("Invalid NSS AlgorithmIdentifier".to_owned());
    }
    let alg_oid = der_as_bytes(&alg_seq[0])?;

    let mut hp_hasher = Sha1::new();
    hp_hasher.update(global_salt);
    hp_hasher.update(primary_pw.as_bytes());
    let hp = hp_hasher.finalize();

    if alg_oid == OID_PBES2 {
        let pbes2_params = der_as_seq(&alg_seq[1])?;
        if pbes2_params.len() < 2 {
            return Err("Invalid PBES2 params".to_owned());
        }
        let kdf_seq = der_as_seq(&pbes2_params[0])?;
        let enc_seq = der_as_seq(&pbes2_params[1])?;
        let kdf_params = der_as_seq(kdf_seq.get(1).ok_or("Missing PBKDF2 params")?)?;
        let entry_salt = der_as_bytes(kdf_params.first().ok_or("Missing PBKDF2 salt")?)?;
        const MAX_NSS_PBKDF2_ITERATIONS: u32 = 10_000_000;
        let iterations = der_as_u32(kdf_params.get(1).ok_or("Missing PBKDF2 iterations")?)?;
        if iterations > MAX_NSS_PBKDF2_ITERATIONS {
            return Err(format!("PBKDF2 iteration count {iterations} exceeds safety limit"));
        }
        let key_len = kdf_params
            .get(2)
            .and_then(|item| der_as_u32(item).ok())
            .unwrap_or(32) as usize;
        if key_len != 32 {
            return Err(format!("Unsupported PBES2 AES key length: {key_len}"));
        }

        let iv_raw = der_as_bytes(enc_seq.get(1).ok_or("Missing PBES2 IV")?)?;
        let iv16: [u8; 16] = if iv_raw.len() == 14 {
            let mut full = [0u8; 16];
            full[0] = 0x04;
            full[1] = 0x0e;
            full[2..].copy_from_slice(iv_raw);
            full
        } else if iv_raw.len() == 16 {
            iv_raw
                .try_into()
                .map_err(|_| "Invalid 16-byte IV".to_owned())?
        } else {
            return Err(format!("Unsupported PBES2 IV length: {}", iv_raw.len()));
        };

        let mut key = [0u8; 32];
        pbkdf2_hmac::<Sha256>(&hp, entry_salt, iterations.max(1), &mut key);
        let mut buf = ciphertext.to_vec();
        Aes256CbcDec::new_from_slices(&key, &iv16)
            .map_err(|e| format!("AES-256-CBC init failed: {e}"))?
            .decrypt_padded_mut::<NoPadding>(&mut buf)
            .map_err(|e| format!("AES-256-CBC decrypt failed: {e}"))?;
        unpad_pkcs7(&buf, 16)
    } else if alg_oid == OID_NSS_PBE {
        let pbe_params = der_as_seq(&alg_seq[1])?;
        let entry_salt = der_as_bytes(pbe_params.first().ok_or("Missing NSS PBE salt")?)?;
        let _iterations = pbe_params
            .get(1)
            .and_then(|v| der_as_u32(v).ok())
            .unwrap_or(1);

        let mut pes = entry_salt.to_vec();
        if pes.len() < 20 {
            pes.resize(20, 0);
        }

        let mut chp_hasher = Sha1::new();
        chp_hasher.update(hp);
        chp_hasher.update(entry_salt);
        let chp = chp_hasher.finalize();

        let mut msg1 = pes.clone();
        msg1.extend_from_slice(entry_salt);
        let mut mac1 = <HmacSha1 as Mac>::new_from_slice(&chp).map_err(|e| format!("{e}"))?;
        mac1.update(&msg1);
        let k1 = mac1.finalize().into_bytes();

        let mut mac_tk = <HmacSha1 as Mac>::new_from_slice(&chp).map_err(|e| format!("{e}"))?;
        mac_tk.update(&pes);
        let tk = mac_tk.finalize().into_bytes();

        let mut msg2 = tk.to_vec();
        msg2.extend_from_slice(entry_salt);
        let mut mac2 = <HmacSha1 as Mac>::new_from_slice(&chp).map_err(|e| format!("{e}"))?;
        mac2.update(&msg2);
        let k2 = mac2.finalize().into_bytes();

        let mut combined = Vec::with_capacity(40);
        combined.extend_from_slice(&k1);
        combined.extend_from_slice(&k2);
        let des3_key = &combined[..24];
        let iv8 = &combined[combined.len() - 8..];

        let mut buf = ciphertext.to_vec();
        Des3CbcDec::new_from_slices(des3_key, iv8)
            .map_err(|e| format!("3DES-CBC init failed: {e}"))?
            .decrypt_padded_mut::<NoPadding>(&mut buf)
            .map_err(|e| format!("3DES-CBC decrypt failed: {e}"))?;
        unpad_pkcs7(&buf, 8)
    } else {
        Err("Unsupported NSS PBE cipher OID".to_owned())
    }
}

fn decrypt_gecko_logins_field(b64: &str, key24: &[u8]) -> Result<String, String> {
    let raw = BASE64_STANDARD
        .decode(b64.trim())
        .map_err(|e| format!("Base64 decode failed: {e}"))?;
    let (root, _) = parse_der(&raw)?;
    let seq = der_as_seq(&root)?;
    if seq.len() < 3 {
        return Err("Invalid Gecko login ciphertext ASN.1".to_owned());
    }
    let alg_seq = der_as_seq(&seq[1])?;
    let iv8 = der_as_bytes(alg_seq.get(1).ok_or("Missing 3DES IV")?)?;
    let ciphertext = der_as_bytes(&seq[2])?;
    if iv8.len() != 8 || key24.len() < 24 {
        return Err("Invalid 3DES key/IV length".to_owned());
    }
    let mut buf = ciphertext.to_vec();
    Des3CbcDec::new_from_slices(&key24[..24], iv8)
        .map_err(|e| format!("3DES init failed: {e}"))?
        .decrypt_padded_mut::<NoPadding>(&mut buf)
        .map_err(|e| format!("3DES decrypt failed: {e}"))?;
    let pt = unpad_pkcs7(&buf, 8)?;
    String::from_utf8(pt).map_err(|e| format!("UTF-8 decode failed: {e}"))
}

#[derive(Debug, Deserialize)]
struct GeckoLoginsFile {
    #[serde(default)]
    logins: Vec<GeckoLoginRow>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeckoLoginRow {
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    form_submit_url: String,
    #[serde(default)]
    encrypted_username: String,
    #[serde(default)]
    encrypted_password: String,
}

fn import_gecko_passwords(
    profile: &DetectedBrowserProfile,
    primary_password: &str,
    vault: &mut PasswordVault,
) -> Result<PasswordImportReport, String> {
    let source = format!("{} ({})", profile.browser.label(), profile.profile_name);
    let key4_path = profile.profile_dir.join("key4.db");
    let logins_path = profile.profile_dir.join("logins.json");
    if !key4_path.is_file() || !logins_path.is_file() {
        return Err(format!("Missing key4.db or logins.json in {}", profile.profile_dir.display()));
    }

    let snap = open_sqlite_snapshot(&key4_path)?;
    let (global_salt, pw_check): (Vec<u8>, Vec<u8>) = snap
        .conn()
        .query_row(
            "SELECT item1, item2 FROM metadata WHERE id = 'password'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|e| format!("Failed reading key4.db metadata: {e}"))?;

    let check_plain = decrypt_nss_pbe_blob(&pw_check, &global_salt, primary_password)
        .map_err(|_| "Incorrect Gecko Primary Password or unsupported key4.db format. Enter the Primary Password or export passwords to CSV.".to_owned())?;
    if !check_plain.starts_with(b"password-check") {
        return Err("Primary Password required (or incorrect) for this Firefox/Zen profile. Enter the Primary Password above or import via CSV.".to_owned());
    }

    let a11_blob: Vec<u8> = {
        let mut stmt = snap
            .conn()
            .prepare("SELECT a11, a102 FROM nssPrivate WHERE a11 IS NOT NULL")
            .map_err(|e| format!("Failed querying nssPrivate: {e}"))?;
        let mut rows = stmt
            .query([])
            .map_err(|e| format!("Failed reading nssPrivate: {e}"))?;
        let mut picked: Option<Vec<u8>> = None;
        while let Some(row) = rows
            .next()
            .map_err(|e| format!("Failed stepping nssPrivate: {e}"))?
        {
            let a11: Vec<u8> = row.get(0).unwrap_or_default();
            let a102: Vec<u8> = row.get(1).unwrap_or_default();
            if a102.as_slice() == NSS_MAGIC_KEY_ID {
                picked = Some(a11);
                break;
            }
            if picked.is_none() && !a11.is_empty() {
                picked = Some(a11);
            }
        }
        picked.ok_or_else(|| "No master key found in key4.db nssPrivate".to_owned())?
    };

    let nss_key = decrypt_nss_pbe_blob(&a11_blob, &global_salt, primary_password)?;
    if nss_key.len() < 24 {
        return Err("Decrypted Gecko key shorter than 24 bytes".to_owned());
    }

    let logins_raw = fs::read_to_string(&logins_path)
        .map_err(|e| format!("Failed reading logins.json: {e}"))?;
    let parsed: GeckoLoginsFile =
        serde_json::from_str(&logins_raw).map_err(|e| format!("Invalid logins.json: {e}"))?;

    let mut added = 0_usize;
    let mut updated = 0_usize;
    let mut skipped_empty = 0_usize;

    for row in parsed.logins {
        let url = if !row.hostname.trim().is_empty() {
            row.hostname
        } else {
            row.form_submit_url
        };
        let Ok(username) = decrypt_gecko_logins_field(&row.encrypted_username, &nss_key) else {
            skipped_empty += 1;
            continue;
        };
        let Ok(password) = decrypt_gecko_logins_field(&row.encrypted_password, &nss_key) else {
            skipped_empty += 1;
            continue;
        };
        if url.trim().is_empty() || password.is_empty() {
            skipped_empty += 1;
            continue;
        }
        let entry = PasswordEntry::new(url, username, password, source.clone());
        if vault.upsert(entry) {
            added += 1;
        } else {
            updated += 1;
        }
    }

    Ok(PasswordImportReport {
        source,
        added,
        updated,
        skipped_empty,
        skipped_app_bound: 0,
        error_note: None,
    })
}

/// Imports saved logins from a discovered Gecko or Chromium browser profile into `vault`.
pub fn import_passwords_from_profile(
    profile: &DetectedBrowserProfile,
    primary_password: &str,
    vault: &mut PasswordVault,
) -> Result<PasswordImportReport, String> {
    if profile.browser.is_gecko() {
        import_gecko_passwords(profile, primary_password, vault)
    } else {
        import_chromium_passwords(profile, vault)
    }
}

// --- Universal RFC-4180 CSV & JSON password importer ---

fn parse_rfc4180_csv(input: &str) -> Vec<Vec<String>> {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;
    let mut at_field_start = true;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' && at_field_start {
            in_quotes = true;
            at_field_start = false;
        } else if ch == ',' {
            row.push(std::mem::take(&mut field));
            at_field_start = true;
        } else if ch == '\r' || ch == '\n' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            if row.iter().any(|c| !c.is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
            at_field_start = true;
        } else {
            field.push(ch);
            at_field_start = false;
        }
    }

    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        if row.iter().any(|c| !c.is_empty()) {
            rows.push(row);
        }
    }
    rows
}

fn find_col(headers: &[String], aliases: &[&str]) -> Option<usize> {
    headers
        .iter()
        .position(|h| aliases.contains(&h.trim().to_ascii_lowercase().as_str()))
}

#[derive(Debug, Deserialize)]
struct BitwardenJsonExport {
    #[serde(default)]
    items: Vec<BitwardenItem>,
}

#[derive(Debug, Deserialize)]
struct BitwardenItem {
    #[serde(default)]
    name: String,
    #[serde(default)]
    notes: Option<String>,
    login: Option<BitwardenLogin>,
}

#[derive(Debug, Deserialize)]
struct BitwardenLogin {
    username: Option<String>,
    password: Option<String>,
    #[serde(default)]
    uris: Vec<BitwardenUri>,
}

#[derive(Debug, Deserialize)]
struct BitwardenUri {
    uri: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SimpleJsonCredential {
    #[serde(default)]
    name: String,
    #[serde(default, alias = "origin", alias = "hostname")]
    url: String,
    #[serde(default, alias = "user")]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    note: String,
}

/// Imports passwords from Chrome, Edge, Brave, Firefox, Zen, Bitwarden, 1Password, or KeePassXC CSV/JSON exports.
pub fn import_passwords_from_file(
    path: &Path,
    vault: &mut PasswordVault,
) -> Result<PasswordImportReport, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let source = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Import File")
        .to_owned();
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw).trim_start();

    let mut added = 0_usize;
    let mut updated = 0_usize;
    let mut skipped_empty = 0_usize;

    let is_json = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        || trimmed.starts_with('{')
        || trimmed.starts_with('[');

    if is_json {
        if let Ok(bw) = serde_json::from_str::<BitwardenJsonExport>(trimmed)
            && !bw.items.is_empty()
        {
            for item in bw.items {
                let Some(login) = item.login else {
                    continue;
                };
                let url = login
                    .uris
                    .into_iter()
                    .find_map(|u| u.uri)
                    .unwrap_or_default();
                let username = login.username.unwrap_or_default();
                let password = login.password.unwrap_or_default();
                if url.trim().is_empty() || password.is_empty() {
                    skipped_empty += 1;
                    continue;
                }
                let mut entry = PasswordEntry::new(url, username, password, source.clone());
                if !item.name.trim().is_empty() {
                    entry.title = item.name;
                }
                if let Some(n) = item.notes {
                    entry.note = n;
                }
                if vault.upsert(entry) {
                    added += 1;
                } else {
                    updated += 1;
                }
            }
            return Ok(PasswordImportReport {
                source,
                added,
                updated,
                skipped_empty,
                skipped_app_bound: 0,
                error_note: None,
            });
        }

        let arr: Vec<SimpleJsonCredential> = serde_json::from_str(trimmed)
            .map_err(|e| format!("Unsupported password JSON format: {e}"))?;
        for item in arr {
            if item.url.trim().is_empty() || item.password.is_empty() {
                skipped_empty += 1;
                continue;
            }
            let mut entry = PasswordEntry::new(item.url, item.username, item.password, source.clone());
            if !item.name.trim().is_empty() {
                entry.title = item.name;
            }
            entry.note = item.note;
            if vault.upsert(entry) {
                added += 1;
            } else {
                updated += 1;
            }
        }
        return Ok(PasswordImportReport {
            source,
            added,
            updated,
            skipped_empty,
            skipped_app_bound: 0,
            error_note: None,
        });
    }

    let rows = parse_rfc4180_csv(&raw);
    let Some(header_row) = rows.first() else {
        return Err("CSV file is empty".to_owned());
    };

    let url_col = find_col(
        header_row,
        &["url", "login_uri", "website", "origin", "hostname", "uri"],
    )
    .ok_or_else(|| "CSV missing url/login_uri column".to_owned())?;
    let user_col = find_col(
        header_row,
        &["username", "login_username", "user", "email", "login"],
    )
    .ok_or_else(|| "CSV missing username column".to_owned())?;
    let pass_col = find_col(header_row, &["password", "login_password", "pass"])
        .ok_or_else(|| "CSV missing password column".to_owned())?;
    let name_col = find_col(header_row, &["name", "title"]);
    let note_col = find_col(header_row, &["note", "notes"]);

    for row in rows.iter().skip(1) {
        let url = row.get(url_col).map(|s| s.trim()).unwrap_or("");
        let username = row.get(user_col).map(|s| s.as_str()).unwrap_or("");
        let password = row.get(pass_col).map(|s| s.as_str()).unwrap_or("");
        if url.is_empty() || password.is_empty() {
            skipped_empty += 1;
            continue;
        }
        let mut entry = PasswordEntry::new(url, username, password, source.clone());
        if let Some(nc) = name_col
            && let Some(title) = row.get(nc)
            && !title.trim().is_empty()
        {
            entry.title = title.trim().to_owned();
        }
        if let Some(ntc) = note_col
            && let Some(note) = row.get(ntc)
        {
            entry.note = note.trim().to_owned();
        }
        if vault.upsert(entry) {
            added += 1;
        } else {
            updated += 1;
        }
    }

    Ok(PasswordImportReport {
        source,
        added,
        updated,
        skipped_empty,
        skipped_app_bound: 0,
        error_note: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::password_vault::dpapi_protect;

    #[test]
    fn parses_chromium_and_gecko_bookmarks_into_pinned_folder() {
        let json = r#"{"roots":{
            "bookmark_bar":{"type":"folder","name":"x","children":[
                {"type":"url","name":"Rust","url":"https://rust-lang.org"},
                {"type":"url","name":"JS","url":"javascript:alert(1)"},
                {"type":"folder","name":"Dev","children":[{"type":"url","name":"GH","url":"https://github.com"}]}
            ]},
            "other":{"type":"folder","name":"o","children":[]}}}"#;
        let roots = parse_chromium_bookmarks(json).unwrap();
        let mut data = BrowserData::default_workspace();
        let before = data.active_space().unwrap().pinned.len();
        assert_eq!(data.import_bookmark_tree("Imported Bookmarks (Test)", roots), 2);
        let space = data.active_space().unwrap();
        assert_eq!(space.pinned.len(), before + 1);
        let folders: Vec<String> = space
            .flatten_pinned()
            .into_iter()
            .filter_map(|i| match i {
                crate::model::FlatPinnedItem::Folder { name, .. } => Some(name),
                _ => None,
            })
            .collect();
        assert!(folders.contains(&"Imported Bookmarks (Test)".to_owned()));

        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT);
             CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER,
                 parent INTEGER, position INTEGER, title TEXT, guid TEXT);
             INSERT INTO moz_places VALUES (1, 'https://example.org'), (2, 'place:tag=x');
             INSERT INTO moz_bookmarks VALUES
               (1, 2, NULL, 0, 0, '', 'root________'),
               (2, 2, NULL, 1, 0, 'menu', 'menu________'),
               (3, 2, NULL, 1, 1, 'tags', 'tags________'),
               (4, 1, 1, 2, 0, 'Example', 'aaaaaaaaaaaa'),
               (5, 1, 2, 3, 0, 'Tag', 'bbbbbbbbbbbb');",
        )
        .unwrap();
        assert_eq!(
            read_gecko_bookmarks(&conn).unwrap(),
            vec![BookmarkNode::Folder {
                name: "Bookmarks Menu".into(),
                children: vec![BookmarkNode::Link {
                    title: "Example".into(),
                    url: "https://example.org".into(),
                }],
            }]
        );
    }
    use aes::cipher::BlockEncryptMut;
    use cbc::cipher::block_padding::Pkcs7;

    type Aes256CbcEnc = cbc::Encryptor<Aes256>;
    type Des3CbcEnc = cbc::Encryptor<TdesEde3>;

    fn der_tlv(tag: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        let len = payload.len();
        if len < 128 {
            out.push(len as u8);
        } else if len < 256 {
            out.push(0x81);
            out.push(len as u8);
        } else {
            out.push(0x82);
            out.push((len >> 8) as u8);
            out.push((len & 0xff) as u8);
        }
        out.extend_from_slice(payload);
        out
    }

    fn der_seq(children: &[Vec<u8>]) -> Vec<u8> {
        let joined: Vec<u8> = children.iter().flat_map(|c| c.iter().copied()).collect();
        der_tlv(0x30, &joined)
    }

    fn build_synthetic_nss_pbe_blob(
        plaintext: &[u8],
        global_salt: &[u8],
        entry_salt: &[u8],
        primary_pw: &str,
    ) -> Vec<u8> {
        let mut hp = Sha1::new();
        hp.update(global_salt);
        hp.update(primary_pw.as_bytes());
        let hp = hp.finalize();

        let iterations: u32 = 10;
        let mut key = [0u8; 32];
        pbkdf2_hmac::<Sha256>(&hp, entry_salt, iterations, &mut key);
        let iv14 = *b"0123456789abcd";
        let mut iv16 = [0u8; 16];
        iv16[0] = 0x04;
        iv16[1] = 0x0e;
        iv16[2..].copy_from_slice(&iv14);

        let mut buf = vec![0u8; plaintext.len() + 16];
        buf[..plaintext.len()].copy_from_slice(plaintext);
        let ct_len = Aes256CbcEnc::new_from_slices(&key, &iv16)
            .unwrap()
            .encrypt_padded_mut::<Pkcs7>(&mut buf, plaintext.len())
            .unwrap()
            .len();

        let pbkdf2_params = der_seq(&[
            der_tlv(0x04, entry_salt),
            der_tlv(0x02, &[iterations as u8]),
            der_tlv(0x02, &[32]),
        ]);
        let kdf = der_seq(&[
            der_tlv(
                0x06,
                &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0c],
            ),
            pbkdf2_params,
        ]);
        let enc = der_seq(&[
            der_tlv(
                0x06,
                &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2a],
            ),
            der_tlv(0x04, &iv14),
        ]);
        let alg = der_seq(&[
            der_tlv(
                0x06,
                &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d],
            ),
            der_seq(&[kdf, enc]),
        ]);
        der_seq(&[alg, der_tlv(0x04, &buf[..ct_len])])
    }

    fn build_synthetic_gecko_login_field(plain: &[u8], key24: &[u8]) -> String {
        let iv8 = *b"iv8bytes";
        let mut buf = vec![0u8; plain.len() + 8];
        buf[..plain.len()].copy_from_slice(plain);
        let ct_len = Des3CbcEnc::new_from_slices(key24, &iv8)
            .unwrap()
            .encrypt_padded_mut::<Pkcs7>(&mut buf, plain.len())
            .unwrap()
            .len();
        let alg = der_seq(&[
            der_tlv(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x07]),
            der_tlv(0x04, &iv8),
        ]);
        let der = der_seq(&[
            der_tlv(0x04, &NSS_MAGIC_KEY_ID),
            alg,
            der_tlv(0x04, &buf[..ct_len]),
        ]);
        BASE64_STANDARD.encode(der)
    }

    #[test]
    fn imports_synthetic_chromium_and_gecko_history_deduped() {
        let dir = std::env::temp_dir().join(format!("arc_hist_import_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let chromium_db = dir.join("History");
        let conn = Connection::open(&chromium_db).unwrap();
        conn.execute(
            "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, hidden INTEGER, last_visit_time INTEGER)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO urls (url, title, visit_count, hidden, last_visit_time) VALUES \
             ('https://rust-lang.org/', 'Rust', 4, 0, ?1),\
             ('chrome://settings', 'Hidden', 1, 0, ?1),\
             ('https://secret.example/', 'HiddenFlag', 1, 1, ?1)",
            [WEBKIT_TO_UNIX_EPOCH_US + 1_700_000_000_000_000],
        )
        .unwrap();
        drop(conn);

        let gecko_db = dir.join("places.sqlite");
        let conn = Connection::open(&gecko_db).unwrap();
        conn.execute(
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, hidden INTEGER, last_visit_date INTEGER)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO moz_places (url, title, visit_count, hidden, last_visit_date) VALUES \
             ('https://rust-lang.org/', 'Rust Language', 9, 0, ?1),\
             ('https://docs.rs/', 'Docs.rs', 2, 0, ?1)",
            [1_710_000_000_000_000_i64],
        )
        .unwrap();
        drop(conn);

        let mut data = BrowserData::default_workspace();
        let rep1 = import_history_from_path(&chromium_db, &mut data).unwrap();
        assert_eq!(rep1.added, 1);
        assert_eq!(rep1.skipped, 1);

        let rep2 = import_history_from_path(&gecko_db, &mut data).unwrap();
        assert_eq!(rep2.added, 1);
        assert_eq!(rep2.updated, 1);
        assert!(
            data.history
                .iter()
                .any(|h| h.url == "https://rust-lang.org/" && h.visit_count == 9)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn imports_synthetic_chromium_v10_and_skips_v20() {
        let dir = std::env::temp_dir().join(format!("arc_chr_pw_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let master_key = [0x42u8; 32];
        let protected = dpapi_protect(&master_key).expect("DPAPI protect test key");
        let mut blob_key = b"DPAPI".to_vec();
        blob_key.extend_from_slice(&protected);
        let ls_json = serde_json::json!({
            "os_crypt": { "encrypted_key": BASE64_STANDARD.encode(&blob_key) }
        });
        let local_state = dir.join("Local State");
        fs::write(&local_state, ls_json.to_string()).unwrap();

        let nonce = [0x11u8; 12];
        let cipher = Aes256Gcm::new_from_slice(&master_key).unwrap();
        let ct = cipher
            .encrypt(Nonce::from_slice(&nonce), b"my-v10-secret".as_slice())
            .unwrap();
        let mut v10_blob = b"v10".to_vec();
        v10_blob.extend_from_slice(&nonce);
        v10_blob.extend_from_slice(&ct);

        let mut v20_blob = b"v20".to_vec();
        v20_blob.extend_from_slice(&[0x99u8; 32]);

        let login_db = dir.join("Login Data");
        let conn = Connection::open(&login_db).unwrap();
        conn.execute(
            "CREATE TABLE logins (origin_url TEXT, action_url TEXT, username_value TEXT, password_value BLOB, blacklisted_by_user INTEGER)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO logins VALUES (?1, '', ?2, ?3, 0)",
            ("https://example.org", "bob", v10_blob),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO logins VALUES (?1, '', ?2, ?3, 0)",
            ("https://bank.example", "carol", v20_blob),
        )
        .unwrap();
        drop(conn);

        let profile = DetectedBrowserProfile {
            browser: BrowserKind::Chrome,
            profile_name: "Default".to_owned(),
            profile_dir: dir.clone(),
            local_state_path: Some(local_state),
            has_history: false,
            has_passwords: true,
            has_zen_workspace: false,
        };
        let mut vault = PasswordVault::default();
        let rep = import_passwords_from_profile(&profile, "", &mut vault).unwrap();
        assert_eq!(rep.added, 1);
        assert_eq!(rep.skipped_app_bound, 1);
        assert!(rep.error_note.is_some());
        assert_eq!(vault.entries[0].username, "bob");
        assert_eq!(vault.entries[0].password, "my-v10-secret");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn imports_synthetic_gecko_key4_and_detects_wrong_primary_password() {
        let dir = std::env::temp_dir().join(format!("arc_gecko_pw_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let global_salt = b"test-global-salt";
        let entry_salt1 = b"entry-salt-11111";
        let entry_salt2 = b"entry-salt-22222";
        let key24 = [0x37u8; 24];

        let pw_check_blob = build_synthetic_nss_pbe_blob(
            b"password-check\x00\x00",
            global_salt,
            entry_salt1,
            "",
        );
        let a11_blob =
            build_synthetic_nss_pbe_blob(&key24, global_salt, entry_salt2, "");

        let key4 = dir.join("key4.db");
        let conn = Connection::open(&key4).unwrap();
        conn.execute("CREATE TABLE metadata (id TEXT, item1 BLOB, item2 BLOB)", [])
            .unwrap();
        conn.execute(
            "INSERT INTO metadata VALUES ('password', ?1, ?2)",
            (global_salt.to_vec(), pw_check_blob),
        )
        .unwrap();
        conn.execute("CREATE TABLE nssPrivate (a11 BLOB, a102 BLOB)", [])
            .unwrap();
        conn.execute(
            "INSERT INTO nssPrivate VALUES (?1, ?2)",
            (a11_blob, NSS_MAGIC_KEY_ID.to_vec()),
        )
        .unwrap();
        drop(conn);

        let logins_json = serde_json::json!({
            "logins": [{
                "hostname": "https://git.example.com",
                "formSubmitURL": "",
                "encryptedUsername": build_synthetic_gecko_login_field(b"alice", &key24),
                "encryptedPassword": build_synthetic_gecko_login_field(b"gecko-pass-99", &key24),
            }]
        });
        fs::write(dir.join("logins.json"), logins_json.to_string()).unwrap();

        let profile = DetectedBrowserProfile {
            browser: BrowserKind::Zen,
            profile_name: "Test".to_owned(),
            profile_dir: dir.clone(),
            local_state_path: None,
            has_history: false,
            has_passwords: true,
            has_zen_workspace: false,
        };
        let mut vault = PasswordVault::default();

        let bad = import_passwords_from_profile(&profile, "wrong-pw", &mut vault);
        assert!(bad.is_err());

        let rep = import_passwords_from_profile(&profile, "", &mut vault).unwrap();
        assert_eq!(rep.added, 1);
        assert_eq!(vault.entries[0].username, "alice");
        assert_eq!(vault.entries[0].password, "gecko-pass-99");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn imports_csv_json_and_roundtrips_export() {
        let dir = std::env::temp_dir().join(format!("arc_csv_pw_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let csv_path = dir.join("chrome_export.csv");
        fs::write(
            &csv_path,
            "\u{feff}name,url,username,password,note\n\
             \"Work, Portal\",https://portal.example.com,me,\"p@ss\"\"word,1\",line1\n\
             EmptyPw,https://empty.example.com,u,,\n",
        )
        .unwrap();

        let bw_path = dir.join("bitwarden.json");
        fs::write(
            &bw_path,
            r#"{"items":[{"name":"NotesApp","notes":"secret note","login":{"username":"u2","password":"bw-password","uris":[{"uri":"https://notes.example.org"}]}}]}"#,
        )
        .unwrap();

        let mut vault = PasswordVault::default();
        let rep_csv = import_passwords_from_file(&csv_path, &mut vault).unwrap();
        assert_eq!(rep_csv.added, 1);
        assert_eq!(rep_csv.skipped_empty, 1);
        assert_eq!(vault.entries[0].password, "p@ss\"word,1");

        let rep_bw = import_passwords_from_file(&bw_path, &mut vault).unwrap();
        assert_eq!(rep_bw.added, 1);
        assert_eq!(vault.entries.len(), 2);

        let exported = dir.join("roundtrip.csv");
        fs::write(&exported, vault.export_csv()).unwrap();
        let mut vault2 = PasswordVault::default();
        let rep_rt = import_passwords_from_file(&exported, &mut vault2).unwrap();
        assert_eq!(rep_rt.added, 2);
        assert_eq!(vault2.entries[0].password, "p@ss\"word,1");
        assert_eq!(vault2.entries[1].password, "bw-password");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn der_parser_rejects_excessive_nesting_and_oversized_u32() {
        let mut nested = vec![0x30u8, 0x00];
        for _ in 0..64 {
            let mut wrap = Vec::with_capacity(nested.len() + 4);
            wrap.push(0x30);
            if nested.len() < 128 {
                wrap.push(nested.len() as u8);
            } else {
                wrap.push(0x82);
                wrap.extend_from_slice(&(nested.len() as u16).to_be_bytes());
            }
            wrap.extend_from_slice(&nested);
            nested = wrap;
        }
        assert!(parse_der(&nested).is_err());
        assert!(der_as_u32(&DerItem::Integer(vec![1, 2, 3, 4, 5])).is_err());
    }
}
