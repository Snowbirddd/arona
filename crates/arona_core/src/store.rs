//! Atomic JSON workspace persistence in `%LOCALAPPDATA%\arc-gpui`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::model::BrowserData;

/// Returns the active local data directory (`%LOCALAPPDATA%\arona` on fresh installs,
/// preserving existing `%LOCALAPPDATA%\arc-gpui` state/vault/cookies if present).
pub(crate) fn default_data_dir() -> PathBuf {
    // Android has no `data_local_dir`; the host points this at the app's private files dir.
    if let Some(dir) = std::env::var_os("ARONA_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    let arona_dir = base.join("arona");
    let legacy_dir = base.join("arc-gpui");
    if !arona_dir.join("state.json").is_file() && legacy_dir.join("state.json").is_file() {
        legacy_dir
    } else {
        arona_dir
    }
}

/// Returns the default local state file path (`%LOCALAPPDATA%\arona\state.json`,
/// falling back to existing `%LOCALAPPDATA%\arc-gpui\state.json`).
pub fn default_state_path() -> PathBuf {
    default_data_dir().join("state.json")
}

/// Returns the isolated CEF Chromium Root Cache Folder (`%LOCALAPPDATA%\arona\cef`,
/// falling back to existing `%LOCALAPPDATA%\arc-gpui\cef`).
pub fn default_cef_data_dir() -> PathBuf {
    default_data_dir().join("cef")
}

/// Normalizes a URL or host string into a safe lowercase filename stem for favicon caching.
/// Preserves explicit non-default ports (e.g. `10.0.0.5:8081` -> `10.0.0.5__p8081`) so
/// self-hosted / homelab services sharing an IP or host never overwrite each other's icons.
pub fn normalize_favicon_host(url_or_host: &str) -> Option<String> {
    let trimmed = url_or_host.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("about:")
        || lower.starts_with("arona:")
        || lower.starts_with("data:")
        || lower.starts_with("javascript:")
        || lower.starts_with("blob:")
        || lower.starts_with("chrome-extension:")
        || lower.starts_with("extension:")
    {
        return None;
    }
    let raw = if trimmed.contains("://") {
        let parsed = url::Url::parse(trimmed).ok()?;
        let host = parsed.host_str()?.to_ascii_lowercase();
        let clean = host.strip_prefix("www.").unwrap_or(&host);
        if clean.is_empty() {
            return None;
        }
        match parsed.port() {
            Some(port) => format!("{clean}__p{port}"),
            None => clean.to_owned(),
        }
    } else {
        let clean = lower.strip_prefix("www.").unwrap_or(&lower);
        if clean.is_empty() {
            return None;
        }
        clean.to_owned()
    };
    let sanitized: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        None
    } else {
        Some(sanitized)
    }
}

/// Returns the sibling `favicons/` cache directory for a given state file path.
pub fn favicon_cache_dir_for_state(store_path: &Path) -> PathBuf {
    store_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("favicons")
}

/// Returns the sibling DPAPI-encrypted password vault file for a given state file path.
pub fn password_vault_path_for_state(store_path: &Path) -> PathBuf {
    store_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("passwords.vault.json")
}

/// Userscript downloads and saved `GM_setValue` data.
pub fn userscripts_dir_for_state(state_path: &Path) -> PathBuf {
    state_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("userscripts")
}

/// Returns the sibling `extensions/` directory for a given state file path.
pub fn extensions_dir_for_state(state_path: &Path) -> PathBuf {
    state_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("extensions")
}

/// Returns the `.png` path inside `cache_dir` for a normalized hostname.
pub fn favicon_cache_path(cache_dir: &Path, normalized_host: &str) -> PathBuf {
    favicon_cache_path_with_ext(cache_dir, normalized_host, "png")
}

/// Returns the `<host>.<ext>` path inside `cache_dir` for a normalized hostname.
pub fn favicon_cache_path_with_ext(cache_dir: &Path, normalized_host: &str, ext: &str) -> PathBuf {
    cache_dir.join(format!("{normalized_host}.{ext}"))
}

/// Atomically writes `bytes` to `path` via a unique sibling `.tmp` file, `sync_all`, and an
/// atomic OS replace (never unlinking `path` beforehand). The temp name is unique per write so
/// overlapping saves of the same file never truncate each other's temp file.
pub(crate) fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(format!(".{}.{}.tmp", std::process::id(), uuid::Uuid::new_v4().simple()));
    let tmp_path = PathBuf::from(tmp_os);

    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }

    if let Err(err) = atomic_replace(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

#[cfg(windows)]
fn atomic_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
    }

    let src_w: Vec<u16> = src
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = dst
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let ok = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn atomic_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::rename(src, dst)
}

/// Preserves a corrupt file at `<path>.corrupt` (or `<path>.corrupt-<timestamp>` when an older
/// backup already exists) so user data is never silently overwritten on recovery.
pub(crate) fn backup_corrupt_file(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let mut corrupt_os = path.as_os_str().to_os_string();
    corrupt_os.push(".corrupt");
    let first = PathBuf::from(&corrupt_os);
    if first.exists() {
        // Same bytes already preserved (e.g. a corrupt file re-read every launch): reuse it.
        if fs::read(&first).ok() == fs::read(path).ok() {
            return Some(first);
        }
        corrupt_os.push(format!("-{}", chrono::Local::now().format("%Y%m%d-%H%M%S%.3f")));
    }
    let corrupt_path = PathBuf::from(corrupt_os);
    fs::copy(path, &corrupt_path).ok().map(|_| corrupt_path)
}

/// Loads `BrowserData` from `path`.
/// Returns `Ok(BrowserData::default_workspace())` when `path` does not exist; returns `Err` (and
/// backs up the corrupt file to `<path>.corrupt`) if an existing file cannot be read or parsed.
pub fn load_checked(path: &Path) -> Result<BrowserData, String> {
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(BrowserData::default_workspace());
        }
        Err(e) => return Err(format!("read state file failed: {e}")),
    };
    let mut data = match serde_json::from_slice::<BrowserData>(&raw) {
        Ok(data) => data,
        Err(e) => {
            backup_corrupt_file(path);
            return Err(format!("parse state file failed: {e}"));
        }
    };
    if data.profiles.is_empty() || data.spaces.is_empty() {
        // Parsed but unusable: keep a copy before the caller falls back to a fresh workspace.
        backup_corrupt_file(path);
        return Err("state file has no profiles or spaces".to_owned());
    }
    if !data.spaces.iter().any(|s| s.id == data.active_space_id) {
        data.active_space_id = data.spaces[0].id;
    }
    for tab in data.tabs.values_mut() {
        tab.sync_nav_flags();
    }
    data.upgrade_themes();
    // Drop stale 0-byte ghost downloads and mark any partial prior-session downloads Interrupted.
    data.downloads.retain(|d| {
        !(d.status == crate::model::DownloadStatus::InProgress && d.received_bytes == 0)
    });
    for dl in &mut data.downloads {
        if dl.status == crate::model::DownloadStatus::InProgress {
            dl.status = crate::model::DownloadStatus::Interrupted;
        }
    }
    Ok(data)
}

/// Loads `BrowserData` from `path`, falling back cleanly to `BrowserData::default_workspace()`.
/// Corrupt existing files are backed up to `<path>.corrupt` before falling back.
pub fn load_or_default(path: &Path) -> BrowserData {
    match load_checked(path) {
        Ok(data) => data,
        Err(err) => {
            eprintln!("[arona_core::store] Failed to load {}: {err}", path.display());
            BrowserData::default_workspace()
        }
    }
}

/// Atomically writes `BrowserData` via a `.tmp` sibling file before replacing `path`.
pub fn save(path: &Path, data: &BrowserData) -> Result<(), String> {
    let json = serde_json::to_string(data).map_err(|e| format!("serialize failed: {e}"))?;
    atomic_write_bytes(path, json.as_bytes()).map_err(|e| format!("save state file failed: {e}"))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DpapiEnvelope {
    version: u32,
    encoding: String,
    ciphertext: String,
}

/// Loads a DPAPI-encrypted JSON payload from `path`, backing up corrupt files to `<path>.corrupt`.
pub(crate) fn load_dpapi_json<T: serde::de::DeserializeOwned + Default>(
    path: &Path,
    label: &str,
    allow_plain: bool,
) -> Result<T, String> {
    use base64::Engine as _;
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(format!("read {label} failed: {e}")),
    };
    let env = match serde_json::from_str::<DpapiEnvelope>(&raw) {
        Ok(env) => env,
        Err(e) => {
            backup_corrupt_file(path);
            return Err(format!("parse {label} envelope failed: {e}"));
        }
    };
    let cipher = match base64::engine::general_purpose::STANDARD.decode(env.ciphertext.trim()) {
        Ok(cipher) => cipher,
        Err(e) => {
            backup_corrupt_file(path);
            return Err(format!("decode {label} ciphertext failed: {e}"));
        }
    };
    let plain = if env.encoding == "dpapi-base64" {
        match crate::password_vault::dpapi_unprotect(&cipher) {
            Ok(p) => p,
            Err(e) => {
                backup_corrupt_file(path);
                return Err(format!("decrypt {label} failed: {e}"));
            }
        }
    } else if cfg!(not(windows)) && allow_plain && env.encoding == "plain-json" {
        cipher
    } else {
        backup_corrupt_file(path);
        return Err(format!("unsupported {label} encoding: {}", env.encoding));
    };
    match serde_json::from_slice::<T>(&plain) {
        Ok(val) => Ok(val),
        Err(e) => {
            backup_corrupt_file(path);
            Err(format!("parse {label} payload failed: {e}"))
        }
    }
}

/// Encrypts `value` with DPAPI and atomically persists it as a JSON envelope to `path`.
pub(crate) fn save_dpapi_json<T: serde::Serialize>(
    path: &Path,
    value: &T,
    label: &str,
    allow_plain_non_windows: bool,
    pretty: bool,
) -> Result<(), String> {
    use base64::Engine as _;
    let plain =
        serde_json::to_vec(value).map_err(|e| format!("serialize {label} failed: {e}"))?;
    let (encoding, blob) = if cfg!(windows) || !allow_plain_non_windows {
        ("dpapi-base64", crate::password_vault::dpapi_protect(&plain)?)
    } else {
        ("plain-json", plain)
    };
    let env = DpapiEnvelope {
        version: 1,
        encoding: encoding.to_owned(),
        ciphertext: base64::engine::general_purpose::STANDARD.encode(&blob),
    };
    let json = if pretty {
        serde_json::to_string_pretty(&env)
    } else {
        serde_json::to_string(&env)
    }
    .map_err(|e| format!("serialize {label} envelope failed: {e}"))?;
    atomic_write_bytes(path, json.as_bytes()).map_err(|e| format!("save {label} failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_save_and_load() {
        let dir = std::env::temp_dir().join(format!("arc_gpui_test_{}", uuid::Uuid::new_v4()));
        let file = dir.join("state.json");
        let mut data = BrowserData::default_workspace();
        data.sidebar_width = 300.0;
        save(&file, &data).expect("save ok");

        let loaded = load_or_default(&file);
        assert_eq!(loaded.sidebar_width, 300.0);
        assert_eq!(loaded.spaces.len(), data.spaces.len());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn space_theme_roundtrip_persists() {
        let dir = std::env::temp_dir().join(format!("arc_gpui_theme_{}", uuid::Uuid::new_v4()));
        let file = dir.join("state.json");
        let mut data = BrowserData::default_workspace();
        let presets = crate::model::SpaceTheme::presets();
        let chosen = presets[2].clone();
        data.active_space_mut().unwrap().theme = chosen.clone();
        save(&file, &data).expect("save ok");

        let loaded = load_or_default(&file);
        assert_eq!(loaded.active_space().unwrap().theme, chosen);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_and_resolve_favicon_paths() {
        assert_eq!(
            normalize_favicon_host("https://www.Rust-Lang.org/learn").as_deref(),
            Some("rust-lang.org")
        );
        assert_eq!(
            normalize_favicon_host("https://www.Rust-Lang.org:443/learn").as_deref(),
            Some("rust-lang.org")
        );
        assert_eq!(
            normalize_favicon_host("http://10.0.0.1:80/").as_deref(),
            Some("10.0.0.1")
        );
        assert_eq!(
            normalize_favicon_host("http://10.0.0.5:8080/calendar").as_deref(),
            Some("10.0.0.5__p8080")
        );
        assert_eq!(
            normalize_favicon_host("http://10.0.0.5:8081/channels").as_deref(),
            Some("10.0.0.5__p8081")
        );
        assert_eq!(normalize_favicon_host("about:blank"), None);
        assert_eq!(normalize_favicon_host("arona://newtab"), None);
        assert_eq!(
            normalize_favicon_host("chrome-extension://cjpalhdlnbpafiamejdnhcphjbkeiagm/popup.html"),
            None
        );
        assert_eq!(normalize_favicon_host("extension://demo/index.html"), None);

        let dir = favicon_cache_dir_for_state(Path::new("C:/tmp/arc-gpui/state.json"));
        assert_eq!(dir, PathBuf::from("C:/tmp/arc-gpui/favicons"));
        assert_eq!(
            extensions_dir_for_state(Path::new("C:/tmp/arc-gpui/state.json")),
            PathBuf::from("C:/tmp/arc-gpui/extensions")
        );
        assert_eq!(
            favicon_cache_path(&dir, "rust-lang.org"),
            PathBuf::from("C:/tmp/arc-gpui/favicons/rust-lang.org.png")
        );
        assert_eq!(
            password_vault_path_for_state(Path::new("C:/tmp/arc-gpui/state.json")),
            PathBuf::from("C:/tmp/arc-gpui/passwords.vault.json")
        );
    }

    #[test]
    fn corrupt_state_file_backs_up_and_load_checked_errors() {
        let dir = std::env::temp_dir().join(format!("arc_gpui_corrupt_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let file = dir.join("state.json");
        let corrupt_bytes = b"{not valid json";
        fs::write(&file, corrupt_bytes).expect("write corrupt state");

        assert!(load_checked(&file).is_err());

        let backup = dir.join("state.json.corrupt");
        assert!(backup.is_file());
        assert_eq!(fs::read(&backup).expect("read backup"), corrupt_bytes);

        let fallback = load_or_default(&file);
        assert!(!fallback.spaces.is_empty());

        // A second corruption gets its own timestamped backup instead of being dropped.
        fs::write(&file, b"{also bad").expect("write second corrupt state");
        assert!(load_checked(&file).is_err());
        let backups = fs::read_dir(&dir)
            .expect("list dir")
            .filter(|e| {
                e.as_ref()
                    .is_ok_and(|e| e.file_name().to_string_lossy().starts_with("state.json.corrupt"))
            })
            .count();
        assert_eq!(backups, 2);

        let _ = fs::remove_dir_all(&dir);
    }
}
