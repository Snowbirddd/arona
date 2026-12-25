//! Atomic JSON workspace persistence in `%LOCALAPPDATA%\arc-gpui`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::model::{BrowserData, Userscript, UserscriptId};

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
    load_script_code(path, &mut data);
    data.upgrade_themes();
    crate::filter_lists::ensure_builtin(&mut data.filter_subscriptions);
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

/// `userscripts/code/<id>.user.js`: where a userscript's source lives instead of state.json.
pub fn userscript_code_path(state_path: &Path, id: UserscriptId) -> PathBuf {
    userscripts_dir_for_state(state_path)
        .join("code")
        .join(format!("{id}.user.js"))
}

/// Copy of state.json taken before userscript code first moves out of it. Arona 0.4.6 and older
/// only read inline code (they see the scripts as empty), so this is the way back on a downgrade.
pub fn pre_script_files_backup_path(state_path: &Path) -> PathBuf {
    let mut os = state_path.as_os_str().to_os_string();
    os.push(".pre-script-files");
    PathBuf::from(os)
}

/// Userscript IDs whose code file failed to read (non-`NotFound` I/O error) on load.
/// Kept so a subsequent `save` does not delete or overwrite an unreadable file on disk
/// until non-empty code is explicitly saved for that ID.
fn load_failed_script_ids() -> &'static std::sync::Mutex<std::collections::HashSet<UserscriptId>> {
    static FAILED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<UserscriptId>>> =
        std::sync::OnceLock::new();
    FAILED.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

fn is_load_failed_script(id: UserscriptId) -> bool {
    load_failed_script_ids()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&id)
}

fn mark_script_load_failed(id: UserscriptId) {
    load_failed_script_ids()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id);
}

fn clear_script_load_failed(id: UserscriptId) {
    load_failed_script_ids()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
}

/// Fills in userscript code after loading. Non-empty inline code wins: it is either not migrated
/// yet or was edited by an older Arona, and `save` moves it to its file. Empty inline code is read
/// from the file; when reading fails with a non-`NotFound` I/O error the script stays empty in
/// memory and its ID is tracked so `save` will not remove or overwrite the file on disk.
fn load_script_code(path: &Path, data: &mut BrowserData) {
    if data.userscripts.is_empty() {
        return;
    }
    let mut has_inline = false;
    for script in data.userscripts.iter_mut() {
        if !script.js.is_empty() {
            has_inline = true;
            clear_script_load_failed(script.id);
            continue;
        }
        let file = userscript_code_path(path, script.id);
        match fs::read_to_string(&file) {
            Ok(js) => {
                script.js = js;
                clear_script_load_failed(script.id);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                clear_script_load_failed(script.id);
            }
            Err(e) => {
                eprintln!("[arona_core::store] Failed to read {}: {e}", file.display());
                mark_script_load_failed(script.id);
            }
        }
    }
    let backup = pre_script_files_backup_path(path);
    if has_inline && !backup.exists() {
        if let Err(e) = fs::copy(path, &backup) {
            eprintln!("[arona_core::store] Failed to back up {}: {e}", path.display());
        }
    }
}

/// Writes each script's code to its own file (only when it changed), removes the file when a
/// script's code was cleared (unless its last load failed), and returns the scripts as they go
/// into state.json: code blanked where the file now holds it, inline where writing failed.
fn store_script_code(path: &Path, scripts: &[Userscript]) -> Vec<Userscript> {
    let mut seen = std::collections::HashSet::new();
    scripts
        .iter()
        .map(|s| {
            let file = userscript_code_path(path, s.id);
            // A repeated id would share one file: keep the repeat inline instead.
            let first = seen.insert(s.id);
            let in_file = if s.js.is_empty() {
                if first && !is_load_failed_script(s.id) {
                    if let Err(e) = fs::remove_file(&file) {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            eprintln!(
                                "[arona_core::store] Failed to remove {}: {e}",
                                file.display()
                            );
                        }
                    }
                }
                true
            } else if first {
                // ponytail: re-reads each file per save to detect changes (~1 MB from the OS cache, on
                // the writer thread); track a content hash if that ever shows up in profiles.
                let ok = fs::read(&file).is_ok_and(|b| b == s.js.as_bytes())
                    || atomic_write_bytes(&file, s.js.as_bytes())
                        .map_err(|e| {
                            eprintln!("[arona_core::store] Failed to write {}: {e}", file.display())
                        })
                        .is_ok();
                if ok {
                    clear_script_load_failed(s.id);
                }
                ok
            } else {
                false
            };
            Userscript {
                id: s.id,
                name: s.name.clone(),
                host_pattern: s.host_pattern.clone(),
                enabled: s.enabled,
                js: if in_file { String::new() } else { s.js.clone() },
            }
        })
        .collect()
}

/// Removes a deleted userscript's code file. Called only when the user deletes the script: `save`
/// must never clean up "unknown" files, because after a failed state.json load it knows no scripts.
pub fn remove_userscript_code(state_path: &Path, id: UserscriptId) {
    let _ = fs::remove_file(userscript_code_path(state_path, id));
}

/// Atomically writes `BrowserData` via a `.tmp` sibling file before replacing `path`.
/// Userscript code goes to `userscript_code_path` files first; state.json keeps `"js": ""` for
/// those (the key stays so 0.4.6, where it is required, still parses the file).
pub fn save(path: &Path, data: &BrowserData) -> Result<(), String> {
    let mut out = data.clone();
    out.userscripts = store_script_code(path, &data.userscripts).into();
    let json = serde_json::to_string(&out).map_err(|e| format!("serialize failed: {e}"))?;
    atomic_write_bytes(path, json.as_bytes()).map_err(|e| format!("save state file failed: {e}"))?;
    Ok(())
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
    fn userscript_code_migrates_to_files_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("arc_gpui_us_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let file = dir.join("state.json");
        let script = |js: &str| Userscript {
            id: UserscriptId::new(),
            name: "s".to_owned(),
            host_pattern: "*".to_owned(),
            enabled: true,
            js: js.to_owned(),
        };
        let code = "// ==UserScript==\n// @match *://*/*\n// ==/UserScript==\nalert(1);";
        let (a, missing) = (script(code), script(""));
        let mut data = BrowserData::default_workspace();
        data.userscripts = vec![a.clone(), missing.clone()].into();
        // Old (0.4.6) state: code inline.
        fs::write(&file, serde_json::to_vec(&data).unwrap()).unwrap();

        let loaded = load_checked(&file).expect("load");
        assert_eq!(loaded.userscripts[0].js, code);
        let backup = pre_script_files_backup_path(&file);
        assert_eq!(fs::read(&backup).unwrap(), fs::read(&file).unwrap());

        save(&file, &loaded).expect("save");
        assert_eq!(fs::read_to_string(userscript_code_path(&file, a.id)).unwrap(), code);
        // Empty script never gets a file.
        assert!(!userscript_code_path(&file, missing.id).exists());
        let raw: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(raw["userscripts"][0]["js"], "");

        // 0.4.6 needs the `js` key; it must still parse the new file.
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        struct OldUserscript {
            id: UserscriptId,
            name: String,
            host_pattern: String,
            enabled: bool,
            js: String,
        }
        let old: Vec<OldUserscript> = serde_json::from_value(raw["userscripts"].clone()).unwrap();
        assert_eq!(old.len(), 2);

        let reloaded = load_checked(&file).expect("reload");
        assert_eq!(reloaded.userscripts[0].js, code);
        assert_eq!(reloaded.userscripts[1].js, "");

        // Unreadable/missing file: stays empty in memory and saving does not blank the file.
        fs::write(&backup, b"keep").unwrap();
        let moved = dir.join("moved.js");
        fs::rename(userscript_code_path(&file, a.id), &moved).unwrap();
        let without = load_checked(&file).expect("load without file");
        assert_eq!(without.userscripts[0].js, "");
        save(&file, &without).expect("save without file");
        assert!(!userscript_code_path(&file, a.id).exists());
        fs::rename(&moved, userscript_code_path(&file, a.id)).unwrap();
        assert_eq!(load_checked(&file).unwrap().userscripts[0].js, code);
        // Backup is one-time only.
        assert_eq!(fs::read(&backup).unwrap(), b"keep");

        // Inline code (e.g. edited by an older Arona) wins over the file.
        let mut edited = load_checked(&file).unwrap();
        edited.userscripts[0].js = "edited".to_owned();
        fs::write(&file, serde_json::to_vec(&edited).unwrap()).unwrap();
        let after = load_checked(&file).unwrap();
        assert_eq!(after.userscripts[0].js, "edited");
        save(&file, &after).unwrap();
        assert_eq!(fs::read_to_string(userscript_code_path(&file, a.id)).unwrap(), "edited");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn userscript_clear_and_delete_remove_code_files() {
        let dir =
            std::env::temp_dir().join(format!("arc_gpui_us_clean_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let file = dir.join("state.json");
        let mk = |js: &str| Userscript {
            id: UserscriptId::new(),
            name: "s".to_owned(),
            host_pattern: "*".to_owned(),
            enabled: true,
            js: js.to_owned(),
        };
        let a = mk("console.log('a');");
        let b = mk("console.log('b');");
        let kept = mk("console.log('kept');");
        let mut data = BrowserData::default_workspace();
        data.userscripts = vec![a.clone(), b.clone(), kept.clone()].into();
        save(&file, &data).expect("initial save");
        assert!(userscript_code_path(&file, a.id).is_file());
        assert!(userscript_code_path(&file, b.id).is_file());
        assert!(userscript_code_path(&file, kept.id).is_file());

        // Clearing a script's code removes its file so reload keeps it empty.
        let mut cleared = load_checked(&file).expect("load before clear");
        cleared.userscripts[0].js.clear();
        save(&file, &cleared).expect("save after clear");
        assert!(!userscript_code_path(&file, a.id).exists());
        let reloaded = load_checked(&file).expect("reload after clear");
        assert_eq!(reloaded.userscripts[0].js, "");

        // Saving never deletes files of scripts it does not know (a damaged state.json loads as an
        // empty workspace); only an explicit delete does.
        save(&file, &BrowserData::default_workspace()).expect("save after fallback");
        assert!(userscript_code_path(&file, b.id).is_file());
        assert!(userscript_code_path(&file, kept.id).is_file());
        remove_userscript_code(&file, b.id);
        let mut deleted = reloaded;
        deleted.userscripts = deleted
            .userscripts
            .iter()
            .filter(|s| s.id != b.id)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        save(&file, &deleted).expect("save after delete");
        assert!(!userscript_code_path(&file, b.id).exists());
        assert!(userscript_code_path(&file, kept.id).is_file());

        // A script whose file failed to load is NOT deleted on save when empty,
        // and recovers once non-empty code is saved.
        let mut empty_kept = load_checked(&file).expect("load kept");
        mark_script_load_failed(kept.id);
        empty_kept
            .userscripts
            .iter_mut()
            .find(|s| s.id == kept.id)
            .unwrap()
            .js
            .clear();
        save(&file, &empty_kept).expect("save with load-failed empty script");
        assert_eq!(
            fs::read_to_string(userscript_code_path(&file, kept.id)).unwrap(),
            "console.log('kept');"
        );
        let mut updated_kept = empty_kept;
        updated_kept
            .userscripts
            .iter_mut()
            .find(|s| s.id == kept.id)
            .unwrap()
            .js = "console.log('new');".to_owned();
        save(&file, &updated_kept).expect("save non-empty clears failed flag");
        assert!(!is_load_failed_script(kept.id));
        assert_eq!(
            fs::read_to_string(userscript_code_path(&file, kept.id)).unwrap(),
            "console.log('new');"
        );

        clear_script_load_failed(kept.id);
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
