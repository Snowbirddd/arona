//! Chrome / WebView2 extension manifest parsing, CRX2/CRX3/ZIP extraction,
//! Chrome Web Store / Edge Add-ons downloading, and Chromium extension discovery.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use url::Url;

#[cfg(not(target_os = "android"))]
use crate::browser_import::DetectedBrowserProfile;
use crate::model::ProfileId;

const MAX_ZIP_FILES: usize = 50_000;
const MAX_ZIP_UNPACKED_BYTES: usize = 1024 * 1024 * 1024;
const MAX_STORE_CRX_BYTES: usize = 512 * 1024 * 1024;

/// Origin of an installed or imported extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtensionSource {
    ChromeWebStore,
    EdgeAddons,
    CrxOrZip,
    Unpacked,
    ImportedBrowser(String),
}

/// Supported online extension stores for direct ID/URL installs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StoreKind {
    ChromeWebStore,
    EdgeAddons,
}

/// Persisted metadata for an extension attached to a browsing Profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledExtension {
    pub runtime_id: String,
    pub store_id: Option<String>,
    pub profile_id: ProfileId,
    pub name: String,
    pub version: String,
    pub description: String,
    pub folder_path: String,
    pub managed_by_app: bool,
    pub enabled: bool,
    pub pinned_to_toolbar: bool,
    pub default_popup: Option<String>,
    pub options_page: Option<String>,
    pub icon_rel_path: Option<String>,
    pub source: ExtensionSource,
    #[serde(default)]
    pub badge_text: Option<String>,
    #[serde(default)]
    pub badge_color: Option<u32>,
}

/// Normalized metadata parsed from an extension's `manifest.json` and `_locales`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedManifest {
    pub name: String,
    pub version: String,
    pub description: String,
    pub default_popup: Option<String>,
    pub options_page: Option<String>,
    pub icon_rel_path: Option<String>,
    #[serde(default)]
    pub default_badge: Option<String>,
    pub manifest_version: u32,
}

/// Extension discovered inside an installed local Chromium browser profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredBrowserExtension {
    pub browser_label: String,
    pub profile_name: String,
    pub store_id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub folder_path: PathBuf,
    pub icon_rel_path: Option<String>,
}

/// Parses `manifest.json` inside `dir`, resolving `__MSG_key__` tokens against `_locales`.
pub fn parse_extension_manifest(dir: &Path) -> Result<ParsedManifest, String> {
    let manifest_path = dir.join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Failed to read {}: {e}", manifest_path.display()))?;
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let val: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Invalid manifest.json in {}: {e}", dir.display()))?;
    if !val.is_object() {
        return Err(format!("manifest.json in {} must be a JSON object", dir.display()));
    }

    let manifest_version = val
        .get("manifest_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(2) as u32;
    let default_locale = val.get("default_locale").and_then(|v| v.as_str());
    let messages = load_locale_messages(dir, default_locale);

    let raw_name = val
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let name = resolve_i18n_string(raw_name, &messages).trim().to_owned();
    if name.is_empty() {
        return Err(format!(
            "manifest.json in {} is missing a non-empty 'name'",
            dir.display()
        ));
    }

    let version = val
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_owned();

    let raw_desc = val
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let description = resolve_i18n_string(raw_desc, &messages).trim().to_owned();

    let action_obj = val
        .get("action")
        .or_else(|| val.get("browser_action"))
        .or_else(|| val.get("page_action"));

    let default_popup = action_obj
        .and_then(|a| a.get("default_popup"))
        .and_then(|v| v.as_str())
        .and_then(clean_rel_path);

    let default_badge = action_obj
        .and_then(|a| a.get("default_badge"))
        .and_then(|v| v.as_str())
        .map(|raw| resolve_i18n_string(raw, &messages).trim().to_owned())
        .filter(|s| !s.is_empty());

    let action_icon = action_obj
        .and_then(|a| a.get("default_icon"))
        .and_then(pick_icon_from_value);
    let top_icon = val.get("icons").and_then(pick_icon_from_value);
    let icon_rel_path = top_icon.or(action_icon);

    let options_page = val
        .get("options_page")
        .and_then(|v| v.as_str())
        .or_else(|| val.pointer("/options_ui/page").and_then(|v| v.as_str()))
        .and_then(clean_rel_path);

    Ok(ParsedManifest {
        name,
        version,
        description,
        default_popup,
        options_page,
        icon_rel_path,
        default_badge,
        manifest_version,
    })
}

/// Extracts a CRX3, CRX2, or raw ZIP extension package into `dest_dir`, injecting `"key"`
/// into `manifest.json` when derived from a CRX header so WebView2 preserves the store ID.
pub fn extract_crx_or_zip_to_dir(
    bytes: &[u8],
    dest_dir: &Path,
) -> Result<(ParsedManifest, Option<String>), String> {
    extract_archive(bytes, dest_dir, true)
}

/// Extracts a user-supplied local `.crx`/`.zip`. CRX signatures are not verified, so the header's
/// public key is untrusted: it is neither injected as `"key"` nor reported as a store ID (a
/// tampered `.crx` could otherwise claim any extension's ID).
pub fn extract_local_archive_to_dir(bytes: &[u8], dest_dir: &Path) -> Result<ParsedManifest, String> {
    extract_archive(bytes, dest_dir, false)?;
    strip_manifest_key(dest_dir)?;
    parse_extension_manifest(dest_dir)
}

/// Removes `"key"` from an unverified extension's `manifest.json`, so it gets a path-derived ID
/// instead of claiming (and replacing) an installed store extension's ID and origin.
pub fn strip_manifest_key(dir: &Path) -> Result<(), String> {
    let manifest_path = dir.join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Failed reading {}: {e}", manifest_path.display()))?;
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut val: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Invalid manifest.json: {e}"))?;
    if val.as_object_mut().and_then(|o| o.remove("key")).is_some() {
        let updated = serde_json::to_string_pretty(&val)
            .map_err(|e| format!("Failed serializing manifest.json: {e}"))?;
        fs::write(&manifest_path, updated)
            .map_err(|e| format!("Failed updating manifest.json: {e}"))?;
    }
    Ok(())
}

fn extract_archive(
    bytes: &[u8],
    dest_dir: &Path,
    trust_crx_key: bool,
) -> Result<(ParsedManifest, Option<String>), String> {
    let (zip_bytes, canonical_store_id, key_b64) = unwrap_crx_container(bytes)?;
    let (canonical_store_id, key_b64) = if trust_crx_key {
        (canonical_store_id, key_b64)
    } else {
        (None, None)
    };
    extract_zip_bytes_to_dir(zip_bytes, dest_dir)?;

    let manifest_path = dest_dir.join("manifest.json");
    if !manifest_path.is_file() {
        return Err("Extracted archive does not contain manifest.json".to_owned());
    }

    if let Some(key) = key_b64 {
        inject_manifest_key_if_missing(&manifest_path, &key)?;
    }

    let parsed = parse_extension_manifest(dest_dir)?;
    Ok((parsed, canonical_store_id))
}

/// Copies an unpacked extension folder cleanly into `dest_dir`, skipping symlinks.
pub fn copy_unpacked_extension_to_managed_dir(
    src_dir: &Path,
    dest_dir: &Path,
) -> Result<ParsedManifest, String> {
    if !src_dir.is_dir() {
        return Err(format!("Extension folder does not exist: {}", src_dir.display()));
    }
    if !src_dir.join("manifest.json").is_file() {
        return Err(format!(
            "Extension folder is missing manifest.json: {}",
            src_dir.display()
        ));
    }

    // Validate manifest before touching destination disk state.
    let _ = parse_extension_manifest(src_dir)?;

    let src_canon = fs::canonicalize(src_dir).map_err(|e| format!("Invalid source path: {e}"))?;
    if let Ok(dest_canon) = fs::canonicalize(dest_dir)
        && dest_canon.starts_with(&src_canon)
    {
        return Err("Destination folder cannot be inside source extension folder".to_owned());
    }

    fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Failed to create {}: {e}", dest_dir.display()))?;
    let mut state = CopyLimits {
        files_copied: 0,
        bytes_copied: 0,
    };
    copy_dir_recursive_no_symlinks(&src_canon, dest_dir, true, &mut state)?;
    parse_extension_manifest(dest_dir)
}

/// Returns `true` if `dir` contains top-level reserved Chromium `_`-prefixed
/// entries (such as `_metadata`) that WebView2's `AddBrowserExtension` rejects.
pub fn folder_has_reserved_chromium_entries(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(is_reserved_chromium_top_entry)
    })
}

/// Parses a raw 32-char `[a-p]` extension ID or Chrome Web Store / Edge Add-ons URL.
pub fn parse_store_extension_target(input: &str) -> Option<(StoreKind, String)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    let lower = trimmed.to_ascii_lowercase();
    if is_valid_extension_id(&lower) {
        return Some((StoreKind::ChromeWebStore, lower));
    }

    let parsed = Url::parse(trimmed).ok().or_else(|| {
        if lower.starts_with("chromewebstore.google.com/")
            || lower.starts_with("chrome.google.com/")
            || lower.starts_with("microsoftedge.microsoft.com/")
        {
            Url::parse(&format!("https://{trimmed}")).ok()
        } else {
            None
        }
    })?;

    let host = parsed.host_str()?.to_ascii_lowercase();
    let path_lower = parsed.path().to_ascii_lowercase();
    let store = if host == "chromewebstore.google.com" {
        StoreKind::ChromeWebStore
    } else if host == "chrome.google.com" && path_lower.starts_with("/webstore") {
        StoreKind::ChromeWebStore
    } else if host == "microsoftedge.microsoft.com" && path_lower.starts_with("/addons") {
        StoreKind::EdgeAddons
    } else {
        return None;
    };

    let ext_id = parsed
        .path_segments()?
        .map(|s| s.trim().to_ascii_lowercase())
        .find(|s| is_valid_extension_id(s))?;

    Some((store, ext_id))
}

/// Downloads a CRX package synchronously from the Chrome Web Store or Microsoft Edge Add-ons.
#[cfg(windows)]
pub fn download_store_crx(store: StoreKind, ext_id: &str) -> Result<Vec<u8>, String> {
    let id = ext_id.trim().to_ascii_lowercase();
    if !is_valid_extension_id(&id) {
        return Err("Invalid extension ID (expected 32 lowercase characters a-p)".to_owned());
    }

    let initial_url = match store {
        StoreKind::ChromeWebStore => format!(
            "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=150.0.7871.287&acceptformat=crx2,crx3&x=id%3D{id}%26installsource%3Dondemand%26uc"
        ),
        StoreKind::EdgeAddons => format!(
            "https://edge.microsoft.com/extensionwebstorebase/v1/crx?response=redirect&prod=chromiumcrx&prodchannel=&x=id%3D{id}%26installsource%3Dondemand%26uc"
        ),
    };

    winhttp_download_with_redirects(&initial_url, MAX_STORE_CRX_BYTES)
}

/// Non-Windows fallback returning a clear unsupported error.
#[cfg(not(windows))]
pub fn download_store_crx(_store: StoreKind, _ext_id: &str) -> Result<Vec<u8>, String> {
    Err("Store CRX downloads require Windows WinHttp".to_owned())
}

/// Scans detected Chromium profiles for installed unpacked extensions under `Extensions/<id>/<version>/`.
#[cfg(not(target_os = "android"))]
pub fn discover_chromium_extensions(
    profiles: &[DetectedBrowserProfile],
) -> Vec<DiscoveredBrowserExtension> {
    let mut found = Vec::new();

    for profile in profiles {
        if profile.browser.is_gecko() {
            continue;
        }
        let ext_root = profile.profile_dir.join("Extensions");
        let Ok(id_entries) = fs::read_dir(&ext_root) else {
            continue;
        };

        for id_entry in id_entries.flatten() {
            let id_dir = id_entry.path();
            if !id_dir.is_dir() {
                continue;
            }
            let store_id = id_entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !is_valid_extension_id(&store_id) {
                continue;
            }

            let Ok(ver_entries) = fs::read_dir(&id_dir) else {
                continue;
            };
            let mut candidates: Vec<(Vec<u64>, String, PathBuf)> = ver_entries
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    if !p.is_dir() || !p.join("manifest.json").is_file() {
                        return None;
                    }
                    let ver_name = e.file_name().to_string_lossy().into_owned();
                    let parts = parse_version_parts(&ver_name);
                    Some((parts, ver_name, p))
                })
                .collect();

            candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

            for (_, _, version_dir) in candidates {
                if let Ok(parsed) = parse_extension_manifest(&version_dir) {
                    found.push(DiscoveredBrowserExtension {
                        browser_label: profile.browser.label().to_owned(),
                        profile_name: profile.profile_name.clone(),
                        store_id,
                        name: parsed.name,
                        version: parsed.version,
                        description: parsed.description,
                        folder_path: version_dir,
                        icon_rel_path: parsed.icon_rel_path,
                    });
                    break;
                }
            }
        }
    }

    found.sort_by(|a, b| {
        a.browser_label
            .cmp(&b.browser_label)
            .then_with(|| a.profile_name.cmp(&b.profile_name))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.store_id.cmp(&b.store_id))
    });
    found
}

fn is_valid_extension_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'a'..=b'p'))
}

/// Computes the canonical 32-char `[a-p]` Chromium extension ID for an unpacked folder:
/// 1. Uses `SHA-256(base64_decode(manifest.key))[..16]` when `"key"` is present in `manifest.json`.
/// 2. Uses parent `<32-char-id>` folder name when located under `.../Extensions/<id>/<version>`.
/// 3. Falls back to `SHA-256(utf16le(normalized_path))[..16]` matching Chromium on Windows.
pub fn compute_chromium_extension_id(dir: &Path) -> String {
    let manifest_path = dir.join("manifest.json");
    if let Ok(raw) = fs::read_to_string(&manifest_path)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(key_str) = val.get("key").and_then(|k| k.as_str())
    {
        let trimmed: String = key_str.chars().filter(|c| !c.is_whitespace()).collect();
        if let Ok(pk_bytes) = BASE64_STANDARD.decode(trimmed)
            && !pk_bytes.is_empty()
        {
            let digest = Sha256::digest(&pk_bytes);
            return encode_extension_id(&digest[..16]);
        }
    }

    if let Some(parent_name) = dir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        let candidate = parent_name.to_ascii_lowercase();
        if is_valid_extension_id(&candidate) {
            return candidate;
        }
    }

    let canon = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let raw_path = canon.to_string_lossy().into_owned();
    let mut cleaned = raw_path
        .strip_prefix(r"\\?\")
        .unwrap_or(&raw_path)
        .to_owned();
    let bytes = cleaned.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_lowercase() {
        cleaned[..1].make_ascii_uppercase();
    }
    let mut utf16_le = Vec::with_capacity(cleaned.len() * 2);
    for unit in cleaned.encode_utf16() {
        utf16_le.extend_from_slice(&unit.to_le_bytes());
    }
    let digest = Sha256::digest(&utf16_le);
    encode_extension_id(&digest[..16])
}

fn parse_version_parts(ver: &str) -> Vec<u64> {
    ver.split(['.', '_', '-'])
        .map(|part| part.parse::<u64>().unwrap_or(0))
        .collect()
}

fn encode_extension_id(first_16_bytes: &[u8]) -> String {
    let mut out = String::with_capacity(32);
    for &b in first_16_bytes.iter().take(16) {
        out.push((b'a' + ((b >> 4) & 0x0f)) as char);
        out.push((b'a' + (b & 0x0f)) as char);
    }
    out
}

fn clean_rel_path(raw: &str) -> Option<String> {
    let raw_trimmed = raw.trim();
    if raw_trimmed.is_empty()
        || raw_trimmed.contains('\0')
        || raw_trimmed.contains(':')
        || raw_trimmed.starts_with('\\')
    {
        return None;
    }
    let normalized = raw_trimmed.replace('\\', "/");
    let trimmed = normalized
        .trim_start_matches("./")
        .trim_start_matches('/')
        .trim();
    if trimmed.is_empty() || trimmed.split('/').any(|seg| seg == "..") {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn pick_icon_from_value(val: &serde_json::Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        return clean_rel_path(s);
    }
    let obj = val.as_object()?;
    let mut sized: Vec<(u32, String)> = Vec::new();
    let mut unsized_paths: Vec<String> = Vec::new();
    for (k, v) in obj {
        if let Some(path_str) = v.as_str().and_then(clean_rel_path) {
            if let Ok(sz) = k.trim().parse::<u32>() {
                sized.push((sz, path_str));
            } else {
                unsized_paths.push(path_str);
            }
        }
    }
    if let Some((_, best)) = sized
        .iter()
        .filter(|(sz, _)| *sz <= 128)
        .max_by_key(|(sz, _)| *sz)
    {
        return Some(best.clone());
    }
    if let Some((_, fallback)) = sized.iter().max_by_key(|(sz, _)| *sz) {
        return Some(fallback.clone());
    }
    unsized_paths.into_iter().next()
}

fn load_locale_messages(dir: &Path, default_locale: Option<&str>) -> HashMap<String, String> {
    let locales_dir = dir.join("_locales");
    if !locales_dir.is_dir() {
        return HashMap::new();
    }

    let mut candidates: Vec<String> = Vec::new();
    if let Some(loc) = default_locale.map(str::trim).filter(|s| !s.is_empty())
        && !loc.contains(['/', '\\', '.'])
    {
        candidates.push(loc.to_owned());
        let underscored = loc.replace('-', "_");
        if underscored != loc {
            candidates.push(underscored);
        }
    }
    for fallback in ["en", "en_US", "en_GB"] {
        if !candidates.iter().any(|c| c.eq_ignore_ascii_case(fallback)) {
            candidates.push(fallback.to_owned());
        }
    }

    for loc in candidates {
        let msg_path = locales_dir.join(&loc).join("messages.json");
        if let Some(map) = read_messages_json(&msg_path) {
            return map;
        }
    }
    HashMap::new()
}

fn read_messages_json(path: &Path) -> Option<HashMap<String, String>> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let obj = val.as_object()?;
    let mut map = HashMap::with_capacity(obj.len());
    for (k, v) in obj {
        if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
            map.insert(k.to_ascii_lowercase(), msg.to_owned());
        }
    }
    Some(map)
}

fn resolve_i18n_string(input: &str, messages: &HashMap<String, String>) -> String {
    if !input.contains("__MSG_") || messages.is_empty() {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("__MSG_") {
        out.push_str(&rest[..start]);
        let after_prefix = &rest[start + 6..];
        if let Some(end) = after_prefix.find("__") {
            let key = &after_prefix[..end];
            if !key.is_empty()
                && !key.chars().any(char::is_whitespace)
                && let Some(msg) = messages.get(&key.to_ascii_lowercase())
            {
                out.push_str(msg);
                rest = &after_prefix[end + 2..];
                continue;
            }
        }
        out.push_str("__MSG_");
        rest = after_prefix;
    }
    out.push_str(rest);
    out
}

fn unwrap_crx_container(bytes: &[u8]) -> Result<(&[u8], Option<String>, Option<String>), String> {
    if bytes.starts_with(b"Cr24") {
        if bytes.len() < 12 {
            return Err("Truncated CRX header".to_owned());
        }
        let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        match version {
            3 => {
                let header_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
                let zip_offset = 12_usize
                    .checked_add(header_len)
                    .ok_or_else(|| "CRX3 header length overflow".to_owned())?;
                if zip_offset > bytes.len() {
                    return Err("CRX3 header extends past end of file".to_owned());
                }
                let header_bytes = &bytes[12..zip_offset];
                let zip_bytes = &bytes[zip_offset..];
                let (store_id, key_b64) = parse_crx3_header(header_bytes)?;
                Ok((zip_bytes, store_id, key_b64))
            }
            2 => {
                if bytes.len() < 16 {
                    return Err("Truncated CRX2 header".to_owned());
                }
                let pk_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
                let sig_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
                let pk_end = 16_usize
                    .checked_add(pk_len)
                    .ok_or_else(|| "CRX2 public key length overflow".to_owned())?;
                let zip_offset = pk_end
                    .checked_add(sig_len)
                    .ok_or_else(|| "CRX2 signature length overflow".to_owned())?;
                if zip_offset > bytes.len() {
                    return Err("CRX2 header extends past end of file".to_owned());
                }
                let pk = &bytes[16..pk_end];
                let zip_bytes = &bytes[zip_offset..];
                if pk.is_empty() {
                    Ok((zip_bytes, None, None))
                } else {
                    let digest = Sha256::digest(pk);
                    let id = encode_extension_id(&digest[..16]);
                    let key_b64 = BASE64_STANDARD.encode(pk);
                    Ok((zip_bytes, Some(id), Some(key_b64)))
                }
            }
            other => Err(format!("Unsupported CRX version: {other}")),
        }
    } else if bytes.starts_with(b"PK\x03\x04") {
        Ok((bytes, None, None))
    } else {
        Err("Unrecognized extension package (expected CRX3, CRX2, or ZIP)".to_owned())
    }
}

fn parse_crx3_header(header_bytes: &[u8]) -> Result<(Option<String>, Option<String>), String> {
    let mut cursor = 0_usize;
    let mut public_keys: Vec<&[u8]> = Vec::new();
    let mut crx_id: Option<&[u8]> = None;

    while cursor < header_bytes.len() {
        let tag = read_varint(header_bytes, &mut cursor)?;
        let field_num = tag >> 3;
        let wire_type = (tag & 0x07) as u8;
        match (field_num, wire_type) {
            (2 | 3, 2) => {
                let proof_bytes = read_len_delimited(header_bytes, &mut cursor)?;
                if let Some(pk) = parse_crx3_asymmetric_proof(proof_bytes)?
                    && !pk.is_empty()
                {
                    public_keys.push(pk);
                }
            }
            (10000, 2) => {
                let signed_data = read_len_delimited(header_bytes, &mut cursor)?;
                if let Some(id) = parse_crx3_signed_data(signed_data)? {
                    crx_id = Some(id);
                }
            }
            _ => skip_protobuf_field(header_bytes, &mut cursor, wire_type)?,
        }
    }

    if public_keys.is_empty() {
        return Err("Invalid CRX3 header: missing public key proof".to_owned());
    }

    match crx_id {
        Some(id_bytes) => {
            if id_bytes.len() != 16 {
                return Err(format!(
                    "Invalid CRX3 crx_id length: expected 16 bytes, got {}",
                    id_bytes.len()
                ));
            }
            let matching_pk = public_keys
                .iter()
                .copied()
                .find(|pk| Sha256::digest(pk)[..16] == *id_bytes)
                .ok_or_else(|| {
                    "CRX3 verification failed: SHA-256(public_key)[..16] != crx_id".to_owned()
                })?;
            Ok((
                Some(encode_extension_id(id_bytes)),
                Some(BASE64_STANDARD.encode(matching_pk)),
            ))
        }
        None => {
            let pk = public_keys[0];
            let digest = Sha256::digest(pk);
            Ok((
                Some(encode_extension_id(&digest[..16])),
                Some(BASE64_STANDARD.encode(pk)),
            ))
        }
    }
}

fn parse_crx3_asymmetric_proof(bytes: &[u8]) -> Result<Option<&[u8]>, String> {
    let mut cursor = 0_usize;
    let mut public_key: Option<&[u8]> = None;
    while cursor < bytes.len() {
        let tag = read_varint(bytes, &mut cursor)?;
        let field_num = tag >> 3;
        let wire_type = (tag & 0x07) as u8;
        if field_num == 1 && wire_type == 2 {
            public_key = Some(read_len_delimited(bytes, &mut cursor)?);
        } else {
            skip_protobuf_field(bytes, &mut cursor, wire_type)?;
        }
    }
    Ok(public_key)
}

fn parse_crx3_signed_data(bytes: &[u8]) -> Result<Option<&[u8]>, String> {
    let mut cursor = 0_usize;
    let mut crx_id: Option<&[u8]> = None;
    while cursor < bytes.len() {
        let tag = read_varint(bytes, &mut cursor)?;
        let field_num = tag >> 3;
        let wire_type = (tag & 0x07) as u8;
        if field_num == 1 && wire_type == 2 {
            crx_id = Some(read_len_delimited(bytes, &mut cursor)?);
        } else {
            skip_protobuf_field(bytes, &mut cursor, wire_type)?;
        }
    }
    Ok(crx_id)
}

fn read_varint(data: &[u8], cursor: &mut usize) -> Result<u64, String> {
    let mut result = 0_u64;
    let mut shift = 0_u32;
    for _ in 0..10 {
        let byte = *data
            .get(*cursor)
            .ok_or_else(|| "Truncated protobuf varint in CRX3 header".to_owned())?;
        *cursor += 1;
        result |= u64::from(byte & 0x7f) << shift;
        if (byte & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
    }
    Err("Overflowed protobuf varint in CRX3 header".to_owned())
}

fn read_len_delimited<'a>(data: &'a [u8], cursor: &mut usize) -> Result<&'a [u8], String> {
    let len_u64 = read_varint(data, cursor)?;
    let len = usize::try_from(len_u64)
        .map_err(|_| "Length-delimited protobuf field exceeds address space".to_owned())?;
    let end = cursor
        .checked_add(len)
        .ok_or_else(|| "Length-delimited protobuf offset overflow".to_owned())?;
    if end > data.len() {
        return Err("Truncated length-delimited protobuf field in CRX3 header".to_owned());
    }
    let slice = &data[*cursor..end];
    *cursor = end;
    Ok(slice)
}

fn skip_protobuf_field(data: &[u8], cursor: &mut usize, wire_type: u8) -> Result<(), String> {
    match wire_type {
        0 => {
            let _ = read_varint(data, cursor)?;
            Ok(())
        }
        1 => {
            let end = cursor
                .checked_add(8)
                .ok_or_else(|| "Protobuf 64-bit offset overflow".to_owned())?;
            if end > data.len() {
                return Err("Truncated 64-bit protobuf field".to_owned());
            }
            *cursor = end;
            Ok(())
        }
        2 => {
            let _ = read_len_delimited(data, cursor)?;
            Ok(())
        }
        5 => {
            let end = cursor
                .checked_add(4)
                .ok_or_else(|| "Protobuf 32-bit offset overflow".to_owned())?;
            if end > data.len() {
                return Err("Truncated 32-bit protobuf field".to_owned());
            }
            *cursor = end;
            Ok(())
        }
        other => Err(format!("Unsupported CRX3 protobuf wire type: {other}")),
    }
}

struct ZipEntry {
    segments: Vec<String>,
    is_dir: bool,
    method: u16,
    compressed_size: usize,
    uncompressed_size: usize,
    local_header_offset: usize,
}

fn extract_zip_bytes_to_dir(zip_bytes: &[u8], dest_dir: &Path) -> Result<(), String> {
    let (eocd_pos, entries_count, cd_size, cd_offset) = find_zip_eocd(zip_bytes)?;
    if entries_count > MAX_ZIP_FILES {
        return Err(format!(
            "Extension archive contains {entries_count} entries, exceeding {MAX_ZIP_FILES} limit"
        ));
    }

    let cd_end = cd_offset
        .checked_add(cd_size)
        .ok_or_else(|| "ZIP central directory offset overflow".to_owned())?;
    if cd_end > eocd_pos {
        return Err("ZIP central directory extends past EOCD".to_owned());
    }

    let mut cursor = cd_offset;
    let mut entries = Vec::with_capacity(entries_count);
    for _ in 0..entries_count {
        if cursor + 46 > cd_end {
            return Err("Truncated ZIP central directory header".to_owned());
        }
        if read_u32_le(zip_bytes, cursor) != 0x0201_4b50 {
            return Err("Invalid ZIP central directory signature".to_owned());
        }

        let version_made_by = read_u16_le(zip_bytes, cursor + 4);
        let flags = read_u16_le(zip_bytes, cursor + 8);
        let method = read_u16_le(zip_bytes, cursor + 10);
        let mut compressed_size = read_u32_le(zip_bytes, cursor + 20) as usize;
        let mut uncompressed_size = read_u32_le(zip_bytes, cursor + 24) as usize;
        let name_len = read_u16_le(zip_bytes, cursor + 28) as usize;
        let extra_len = read_u16_le(zip_bytes, cursor + 30) as usize;
        let comment_len = read_u16_le(zip_bytes, cursor + 32) as usize;
        let external_attrs = read_u32_le(zip_bytes, cursor + 38);
        let mut local_header_offset = read_u32_le(zip_bytes, cursor + 42) as usize;

        let header_end = cursor + 46 + name_len + extra_len + comment_len;
        if header_end > cd_end {
            return Err("Truncated ZIP central directory filename/extra".to_owned());
        }

        if (flags & 0x0001) != 0 {
            return Err("Encrypted ZIP extension archives are not supported".to_owned());
        }

        let raw_name = String::from_utf8_lossy(&zip_bytes[cursor + 46..cursor + 46 + name_len]);
        let extra_slice =
            &zip_bytes[cursor + 46 + name_len..cursor + 46 + name_len + extra_len];
        if uncompressed_size == 0xffff_ffff
            || compressed_size == 0xffff_ffff
            || local_header_offset == 0xffff_ffff
        {
            apply_zip64_extra(
                extra_slice,
                &mut uncompressed_size,
                &mut compressed_size,
                &mut local_header_offset,
            )?;
        }
        cursor = header_end;

        let made_by_os = version_made_by >> 8;
        let is_unix_symlink =
            (made_by_os == 3 || made_by_os == 19) && ((external_attrs >> 16) & 0o17_0000) == 0o12_0000;
        if is_unix_symlink {
            continue;
        }

        let is_dir = raw_name.ends_with('/') || raw_name.ends_with('\\');
        let segments = sanitize_zip_path(&raw_name)?;
        if segments.is_empty() {
            continue;
        }
        if !is_dir && method != 0 && method != 8 {
            return Err(format!("Unsupported ZIP compression method: {method}"));
        }

        entries.push(ZipEntry {
            segments,
            is_dir,
            method,
            compressed_size,
            uncompressed_size,
            local_header_offset,
        });
    }

    if entries.len() > MAX_ZIP_FILES {
        return Err(format!(
            "Extension archive exceeds {MAX_ZIP_FILES} file limit"
        ));
    }

    // Unwrap a single outer folder if manifest.json is missing at archive root.
    let has_root_manifest = entries
        .iter()
        .any(|e| !e.is_dir && e.segments.len() == 1 && e.segments[0] == "manifest.json");
    if !has_root_manifest {
        let mut top_dirs: HashSet<String> = HashSet::new();
        for e in &entries {
            if let Some(first) = e.segments.first() {
                top_dirs.insert(first.clone());
            }
        }
        if top_dirs.len() == 1 {
            let only_top = top_dirs.into_iter().next().unwrap();
            let has_nested_manifest = entries.iter().any(|e| {
                !e.is_dir
                    && e.segments.len() == 2
                    && e.segments[0] == only_top
                    && e.segments[1] == "manifest.json"
            });
            if has_nested_manifest {
                for entry in &mut entries {
                    if !entry.segments.is_empty() {
                        entry.segments.remove(0);
                    }
                }
            }
        }
    }

    // Strip reserved top-level Chromium `_`-prefixed entries (e.g. `_metadata`)
    // that WebView2's `AddBrowserExtension` rejects in unpacked extension folders.
    entries.retain(|e| {
        e.segments
            .first()
            .is_some_and(|first| !is_reserved_chromium_top_entry(first))
    });

    fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Failed to create destination {}: {e}", dest_dir.display()))?;

    let mut total_unpacked = 0_usize;
    for entry in entries {
        if entry.segments.is_empty() {
            continue;
        }
        let mut target = dest_dir.to_path_buf();
        for seg in &entry.segments {
            target.push(seg);
        }

        if entry.is_dir {
            fs::create_dir_all(&target)
                .map_err(|e| format!("Failed creating dir {}: {e}", target.display()))?;
            continue;
        }

        if entry
            .local_header_offset
            .checked_add(30)
            .is_none_or(|end| end > cd_offset)
        {
            return Err("ZIP local file header extends past central directory".to_owned());
        }
        if read_u32_le(zip_bytes, entry.local_header_offset) != 0x0403_4b50 {
            return Err("Invalid ZIP local file header signature".to_owned());
        }
        let lf_name_len = read_u16_le(zip_bytes, entry.local_header_offset + 26) as usize;
        let lf_extra_len = read_u16_le(zip_bytes, entry.local_header_offset + 28) as usize;
        let data_start = entry
            .local_header_offset
            .checked_add(30 + lf_name_len + lf_extra_len)
            .ok_or_else(|| "ZIP local file data offset overflow".to_owned())?;
        let data_end = data_start
            .checked_add(entry.compressed_size)
            .ok_or_else(|| "ZIP compressed data offset overflow".to_owned())?;
        if data_end > cd_offset {
            return Err("ZIP compressed entry extends past central directory".to_owned());
        }

        let remaining_budget = MAX_ZIP_UNPACKED_BYTES.saturating_sub(total_unpacked);
        if entry.uncompressed_size > remaining_budget {
            return Err("Extension archive exceeds 1 GiB unpacked size limit".to_owned());
        }

        let comp_slice = &zip_bytes[data_start..data_end];
        let unpacked: Vec<u8> = match entry.method {
            0 => {
                if comp_slice.len() > remaining_budget {
                    return Err("Extension archive exceeds 1 GiB unpacked size limit".to_owned());
                }
                comp_slice.to_vec()
            }
            8 => {
                let mut decoder = DeflateDecoder::new(comp_slice);
                let mut buf =
                    Vec::with_capacity(entry.uncompressed_size.min(remaining_budget).min(64 * 1024));
                decoder
                    .by_ref()
                    .take((remaining_budget + 1) as u64)
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("Deflate decompression failed: {e}"))?;
                if buf.len() > remaining_budget {
                    return Err("Extension archive exceeds 1 GiB unpacked size limit".to_owned());
                }
                buf
            }
            other => return Err(format!("Unsupported ZIP compression method: {other}")),
        };

        total_unpacked = total_unpacked
            .checked_add(unpacked.len())
            .ok_or_else(|| "Unpacked size overflow".to_owned())?;

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating dir {}: {e}", parent.display()))?;
        }
        fs::write(&target, &unpacked)
            .map_err(|e| format!("Failed writing extracted file {}: {e}", target.display()))?;
    }

    Ok(())
}

fn find_zip_eocd(zip_bytes: &[u8]) -> Result<(usize, usize, usize, usize), String> {
    if zip_bytes.len() < 22 {
        return Err("ZIP archive too small for EOCD".to_owned());
    }
    let min_pos = zip_bytes.len().saturating_sub(22 + 65_535);
    let max_pos = zip_bytes.len() - 22;

    for pos in (min_pos..=max_pos).rev() {
        if read_u32_le(zip_bytes, pos) == 0x0605_4b50 {
            let comment_len = read_u16_le(zip_bytes, pos + 20) as usize;
            if pos + 22 + comment_len != zip_bytes.len() {
                continue;
            }
            let disk_num = read_u16_le(zip_bytes, pos + 4);
            let cd_disk = read_u16_le(zip_bytes, pos + 6);
            if disk_num != 0 || cd_disk != 0 {
                return Err("Multi-disk ZIP archives are not supported".to_owned());
            }
            let entries_count = read_u16_le(zip_bytes, pos + 10) as usize;
            let cd_size = read_u32_le(zip_bytes, pos + 12) as usize;
            let cd_offset = read_u32_le(zip_bytes, pos + 16) as usize;
            if entries_count == 0xffff || cd_size == 0xffff_ffff || cd_offset == 0xffff_ffff {
                return find_zip64_eocd(zip_bytes, pos);
            }
            return Ok((pos, entries_count, cd_size, cd_offset));
        }
    }

    Err("ZIP End of Central Directory record not found".to_owned())
}

fn find_zip64_eocd(zip_bytes: &[u8], eocd_pos: usize) -> Result<(usize, usize, usize, usize), String> {
    if eocd_pos < 20 {
        return Err("Missing ZIP64 End of Central Directory locator".to_owned());
    }
    let loc_pos = eocd_pos - 20;
    if read_u32_le(zip_bytes, loc_pos) != 0x0706_4b50 {
        return Err("Invalid ZIP64 End of Central Directory locator signature".to_owned());
    }
    let z64_offset = usize::try_from(read_u64_le(zip_bytes, loc_pos + 8))
        .map_err(|_| "ZIP64 EOCD offset overflow".to_owned())?;
    if z64_offset.checked_add(56).is_none_or(|end| end > loc_pos)
        || read_u32_le(zip_bytes, z64_offset) != 0x0606_4b50
    {
        return Err("Invalid ZIP64 End of Central Directory record".to_owned());
    }
    let entries_count = usize::try_from(read_u64_le(zip_bytes, z64_offset + 32))
        .map_err(|_| "ZIP64 entry count overflow".to_owned())?;
    let cd_size = usize::try_from(read_u64_le(zip_bytes, z64_offset + 40))
        .map_err(|_| "ZIP64 central directory size overflow".to_owned())?;
    let cd_offset = usize::try_from(read_u64_le(zip_bytes, z64_offset + 48))
        .map_err(|_| "ZIP64 central directory offset overflow".to_owned())?;
    Ok((z64_offset, entries_count, cd_size, cd_offset))
}

fn apply_zip64_extra(
    extra: &[u8],
    uncompressed_size: &mut usize,
    compressed_size: &mut usize,
    local_header_offset: &mut usize,
) -> Result<(), String> {
    let mut pos = 0_usize;
    while pos + 4 <= extra.len() {
        let header_id = read_u16_le(extra, pos);
        let data_size = read_u16_le(extra, pos + 2) as usize;
        pos += 4;
        if pos + data_size > extra.len() {
            break;
        }
        if header_id == 0x0001 {
            let field = &extra[pos..pos + data_size];
            let mut fpos = 0_usize;
            if *uncompressed_size == 0xffff_ffff && fpos + 8 <= field.len() {
                *uncompressed_size = usize::try_from(read_u64_le(field, fpos))
                    .map_err(|_| "ZIP64 uncompressed size overflow".to_owned())?;
                fpos += 8;
            }
            if *compressed_size == 0xffff_ffff && fpos + 8 <= field.len() {
                *compressed_size = usize::try_from(read_u64_le(field, fpos))
                    .map_err(|_| "ZIP64 compressed size overflow".to_owned())?;
                fpos += 8;
            }
            if *local_header_offset == 0xffff_ffff && fpos + 8 <= field.len() {
                *local_header_offset = usize::try_from(read_u64_le(field, fpos))
                    .map_err(|_| "ZIP64 local header offset overflow".to_owned())?;
            }
            return Ok(());
        }
        pos += data_size;
    }
    Err("ZIP entry uses ZIP64 sentinel without matching ZIP64 extra field".to_owned())
}

fn is_windows_reserved_device_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment).trim_end();
    if stem.eq_ignore_ascii_case("CON")
        || stem.eq_ignore_ascii_case("PRN")
        || stem.eq_ignore_ascii_case("AUX")
        || stem.eq_ignore_ascii_case("NUL")
    {
        return true;
    }
    let bytes = stem.as_bytes();
    bytes.len() == 4
        && (bytes[..3].eq_ignore_ascii_case(b"COM") || bytes[..3].eq_ignore_ascii_case(b"LPT"))
        && matches!(bytes[3], b'1'..=b'9')
}

fn sanitize_zip_path(raw_name: &str) -> Result<Vec<String>, String> {
    if raw_name.contains('\0') {
        return Err("Archive path contains NUL byte".to_owned());
    }
    if raw_name.starts_with('/') || raw_name.starts_with('\\') {
        return Err(format!("Unsafe absolute archive path rejected: {raw_name}"));
    }
    let bytes = raw_name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(format!("Unsafe drive-letter archive path rejected: {raw_name}"));
    }

    let mut segments = Vec::new();
    for part in raw_name.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return Err(format!("Unsafe traversal path rejected: {raw_name}"));
        }
        if is_windows_reserved_device_name(part) {
            return Err(format!(
                "Unsafe Windows reserved device name rejected: {raw_name}"
            ));
        }
        segments.push(part.to_owned());
    }
    Ok(segments)
}

fn inject_manifest_key_if_missing(manifest_path: &Path, key_b64: &str) -> Result<(), String> {
    let raw = fs::read_to_string(manifest_path)
        .map_err(|e| format!("Failed reading {}: {e}", manifest_path.display()))?;
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut val: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Invalid manifest.json during key injection: {e}"))?;
    let Some(obj) = val.as_object_mut() else {
        return Err("manifest.json must be a JSON object".to_owned());
    };
    if !obj.contains_key("key") {
        obj.insert(
            "key".to_owned(),
            serde_json::Value::String(key_b64.to_owned()),
        );
        let updated = serde_json::to_string_pretty(&val)
            .map_err(|e| format!("Failed serializing manifest.json: {e}"))?;
        fs::write(manifest_path, updated)
            .map_err(|e| format!("Failed updating manifest.json with CRX key: {e}"))?;
    }
    Ok(())
}

fn is_reserved_chromium_top_entry(name: &str) -> bool {
    name.starts_with('_')
        && !name.eq_ignore_ascii_case("_locales")
        && !name.eq_ignore_ascii_case("_platform_specific")
}

struct CopyLimits {
    files_copied: usize,
    bytes_copied: usize,
}

fn copy_dir_recursive_no_symlinks(
    src: &Path,
    dest: &Path,
    is_root: bool,
    limits: &mut CopyLimits,
) -> Result<(), String> {
    let entries =
        fs::read_dir(src).map_err(|e| format!("Failed reading {}: {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed iterating {}: {e}", src.display()))?;
        if is_root
            && let Some(name) = entry.file_name().to_str()
            && is_reserved_chromium_top_entry(name)
        {
            continue;
        }
        let src_path = entry.path();
        let meta = fs::symlink_metadata(&src_path)
            .map_err(|e| format!("Failed stat {}: {e}", src_path.display()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let dest_path = dest.join(entry.file_name());
        if meta.is_dir() {
            fs::create_dir_all(&dest_path)
                .map_err(|e| format!("Failed creating {}: {e}", dest_path.display()))?;
            copy_dir_recursive_no_symlinks(&src_path, &dest_path, false, limits)?;
        } else if meta.is_file() {
            limits.files_copied += 1;
            if limits.files_copied > MAX_ZIP_FILES {
                return Err(format!("Extension exceeds {MAX_ZIP_FILES} files limit"));
            }
            let file_len = usize::try_from(meta.len()).unwrap_or(usize::MAX);
            limits.bytes_copied = limits
                .bytes_copied
                .checked_add(file_len)
                .filter(|&n| n <= MAX_ZIP_UNPACKED_BYTES)
                .ok_or_else(|| "Extension exceeds 1 GiB size limit".to_owned())?;
            fs::copy(&src_path, &dest_path).map_err(|e| {
                format!(
                    "Failed copying {} to {}: {e}",
                    src_path.display(),
                    dest_path.display()
                )
            })?;
        }
    }
    Ok(())
}

fn read_u16_le(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32_le(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn read_u64_le(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
        bytes[offset + 4],
        bytes[offset + 5],
        bytes[offset + 6],
        bytes[offset + 7],
    ])
}

#[cfg(windows)]
struct WinHttpHandle(*mut core::ffi::c_void);

#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = windows::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(any(windows, test))]
fn validate_store_download_url(url: &Url) -> Result<String, String> {
    if url.scheme() != "https" {
        return Err(format!(
            "Unsupported redirect URL scheme (HTTPS required): {}",
            url.scheme()
        ));
    }
    let domain = match url.host() {
        Some(url::Host::Domain(d)) => d.trim_end_matches('.').to_ascii_lowercase(),
        Some(url::Host::Ipv4(_) | url::Host::Ipv6(_)) => {
            return Err("Refusing extension download from IP address host".to_owned());
        }
        None => return Err("Download URL missing host".to_owned()),
    };

    const ALLOWED_DOMAINS: &[&str] = &[
        "google.com",
        "googleapis.com",
        "googleusercontent.com",
        "gvt1.com",
        "microsoft.com",
        "microsoftedge.com",
        "azureedge.net",
        "msedge.net",
        "akamaized.net",
    ];
    let allowed = ALLOWED_DOMAINS.iter().any(|d| {
        domain == *d
            || (domain.len() > d.len()
                && domain.ends_with(d)
                && domain.as_bytes()[domain.len() - d.len() - 1] == b'.')
    });
    if !allowed {
        return Err(format!(
            "Refusing extension download redirect to untrusted host: {domain}"
        ));
    }

    Ok(domain)
}

#[cfg(windows)]
fn winhttp_download_with_redirects(initial_url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    use windows::Win32::Networking::WinHttp::{
        INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
        WINHTTP_QUERY_STATUS_CODE, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    };
    use windows_core::PCWSTR;

    let agent_w = wide_null("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36");
    let mut raw_session = unsafe {
        WinHttpOpen(
            PCWSTR(agent_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if raw_session.is_null() {
        raw_session = unsafe {
            WinHttpOpen(
                PCWSTR(agent_w.as_ptr()),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        };
    }
    if raw_session.is_null() {
        return Err(format!(
            "WinHttpOpen failed: {}",
            windows_core::Error::from_thread()
        ));
    }
    let session = WinHttpHandle(raw_session);
    unsafe {
        let _ = WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 60_000);
    }

    let mut current_url = Url::parse(initial_url)
        .map_err(|e| format!("Invalid store download URL: {e}"))?;

    for _hop in 0..10 {
        let host = validate_store_download_url(&current_url)?;
        let port = current_url.port().unwrap_or(INTERNET_DEFAULT_HTTPS_PORT);
        let path_and_query = match current_url.query() {
            Some(q) => format!("{}?{q}", current_url.path()),
            None => current_url.path().to_owned(),
        };

        let host_w = wide_null(&host);
        let raw_connect = unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), port, 0) };
        if raw_connect.is_null() {
            return Err(format!(
                "WinHttpConnect({host}) failed: {}",
                windows_core::Error::from_thread()
            ));
        }
        let connect = WinHttpHandle(raw_connect);

        let verb_w = wide_null("GET");
        let path_w = wide_null(&path_and_query);
        let raw_req = unsafe {
            WinHttpOpenRequest(
                connect.0,
                PCWSTR(verb_w.as_ptr()),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        };
        if raw_req.is_null() {
            return Err(format!(
                "WinHttpOpenRequest failed: {}",
                windows_core::Error::from_thread()
            ));
        }
        let req = WinHttpHandle(raw_req);

        let redirect_never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
        unsafe {
            let _ = WinHttpSetOption(
                Some(req.0.cast_const()),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&redirect_never),
            );
        }

        unsafe { WinHttpSendRequest(req.0, None, None, 0, 0, 0) }
            .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
        unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) }
            .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;

        let mut status_code = 0_u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let mut hdr_index = 0_u32;
        unsafe {
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status_code as *mut u32).cast()),
                &mut status_len,
                &mut hdr_index,
            )
        }
        .map_err(|e| format!("WinHttpQueryHeaders(status) failed: {e}"))?;

        if matches!(status_code, 301 | 302 | 303 | 307 | 308) {
            let mut loc_bytes = 0_u32;
            let mut loc_idx = 0_u32;
            let _ = unsafe {
                WinHttpQueryHeaders(
                    req.0,
                    WINHTTP_QUERY_LOCATION,
                    PCWSTR::null(),
                    None,
                    &mut loc_bytes,
                    &mut loc_idx,
                )
            };
            if loc_bytes == 0 {
                return Err(format!("HTTP {status_code} redirect missing Location header"));
            }
            let mut buf = vec![0_u16; (loc_bytes as usize / 2) + 2];
            let mut actual_bytes = (buf.len() * 2) as u32;
            let mut loc_idx2 = 0_u32;
            unsafe {
                WinHttpQueryHeaders(
                    req.0,
                    WINHTTP_QUERY_LOCATION,
                    PCWSTR::null(),
                    Some(buf.as_mut_ptr().cast()),
                    &mut actual_bytes,
                    &mut loc_idx2,
                )
            }
            .map_err(|e| format!("WinHttpQueryHeaders(Location) failed: {e}"))?;
            let chars_len = (actual_bytes as usize / 2).min(buf.len());
            let loc = String::from_utf16_lossy(&buf[..chars_len])
                .trim_end_matches('\0')
                .trim()
                .to_owned();
            current_url = current_url
                .join(&loc)
                .map_err(|e| format!("Invalid redirect URL '{loc}': {e}"))?;
            continue;
        }

        if status_code == 204 {
            return Err("Extension package is not available on store (HTTP 204)".to_owned());
        }
        if !(200..300).contains(&status_code) {
            return Err(format!("Store download failed with HTTP {status_code}"));
        }

        let mut out = Vec::new();
        loop {
            let mut avail = 0_u32;
            unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) }
                .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
            if avail == 0 {
                break;
            }
            let remaining = max_bytes.saturating_sub(out.len());
            if remaining == 0 {
                return Err("Extension download exceeds 512 MiB limit".to_owned());
            }
            let chunk_len = (avail as usize).min(64 * 1024).min(remaining + 1);
            let mut buf = vec![0_u8; chunk_len];
            let mut read = 0_u32;
            unsafe { WinHttpReadData(req.0, buf.as_mut_ptr().cast(), chunk_len as u32, &mut read) }
                .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
            if read == 0 {
                break;
            }
            if out.len().saturating_add(read as usize) > max_bytes {
                return Err("Extension download exceeds 512 MiB limit".to_owned());
            }
            out.extend_from_slice(&buf[..read as usize]);
        }

        if out.is_empty() {
            return Err("Store returned an empty extension payload".to_owned());
        }
        return Ok(out);
    }

    Err("Too many redirects while downloading extension CRX".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::DeflateEncoder;
    use std::io::Write;

    fn write_varint(buf: &mut Vec<u8>, mut v: u64) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                buf.push(b);
                break;
            } else {
                buf.push(b | 0x80);
            }
        }
    }

    fn write_len_field(buf: &mut Vec<u8>, field_num: u64, payload: &[u8]) {
        write_varint(buf, (field_num << 3) | 2);
        write_varint(buf, payload.len() as u64);
        buf.extend_from_slice(payload);
    }

    fn build_test_zip(entries: &[(&str, &[u8], bool, bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();

        for &(name, data, deflate, use_data_descriptor) in entries {
            let local_offset = out.len() as u32;
            let flags: u16 = if use_data_descriptor { 0x0008 } else { 0 };
            let method: u16 = if deflate { 8 } else { 0 };
            let comp = if deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(data).unwrap();
                enc.finish().unwrap()
            } else {
                data.to_vec()
            };

            let lf_comp_sz = if use_data_descriptor {
                0_u32
            } else {
                comp.len() as u32
            };
            let lf_uncomp_sz = if use_data_descriptor {
                0_u32
            } else {
                data.len() as u32
            };

            out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
            out.extend_from_slice(&20_u16.to_le_bytes());
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(&0_u32.to_le_bytes());
            out.extend_from_slice(&lf_comp_sz.to_le_bytes());
            out.extend_from_slice(&lf_uncomp_sz.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&comp);
            if use_data_descriptor {
                out.extend_from_slice(&0x0807_4b50_u32.to_le_bytes());
                out.extend_from_slice(&0_u32.to_le_bytes());
                out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
                out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            }

            central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
            central.extend_from_slice(&20_u16.to_le_bytes());
            central.extend_from_slice(&20_u16.to_le_bytes());
            central.extend_from_slice(&flags.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u32.to_le_bytes());
            central.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u32.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }

        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);

        out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out
    }

    #[test]
    fn parses_manifest_and_resolves_locales() {
        let dir = std::env::temp_dir().join(format!("arc_ext_manifest_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("_locales").join("en_US")).unwrap();
        fs::write(
            dir.join("_locales").join("en_US").join("messages.json"),
            r#"{
                "extName": { "message": "Test Blocker" },
                "extDesc": { "message": "Blocks trackers cleanly" }
            }"#,
        )
        .unwrap();
        fs::write(
            dir.join("manifest.json"),
            r#"{
                "manifest_version": 3,
                "default_locale": "fr",
                "name": "__MSG_extName__",
                "version": "1.2.3",
                "description": "__MSG_extDesc__",
                "action": {
                    "default_popup": "./popup.html",
                    "default_badge": "3",
                    "default_icon": { "16": "icons/16.png", "32": "icons/32.png" }
                },
                "icons": {
                    "48": "icons/48.png",
                    "128": "icons/128.png",
                    "256": "icons/256.png"
                },
                "options_ui": { "page": "options.html" }
            }"#,
        )
        .unwrap();

        let parsed = parse_extension_manifest(&dir).expect("manifest parses");
        assert_eq!(parsed.name, "Test Blocker");
        assert_eq!(parsed.description, "Blocks trackers cleanly");
        assert_eq!(parsed.version, "1.2.3");
        assert_eq!(parsed.manifest_version, 3);
        assert_eq!(parsed.default_popup.as_deref(), Some("popup.html"));
        assert_eq!(parsed.options_page.as_deref(), Some("options.html"));
        assert_eq!(parsed.icon_rel_path.as_deref(), Some("icons/128.png"));
        assert_eq!(parsed.default_badge.as_deref(), Some("3"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_store_targets() {
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        assert_eq!(
            parse_store_extension_target(id),
            Some((StoreKind::ChromeWebStore, id.to_owned()))
        );
        assert_eq!(
            parse_store_extension_target(
                "https://chromewebstore.google.com/detail/ublock-origin/cjpalhdlnbpafiamejdnhcphjbkeiagm?hl=en"
            ),
            Some((StoreKind::ChromeWebStore, id.to_owned()))
        );
        assert_eq!(
            parse_store_extension_target(
                "https://chrome.google.com/webstore/detail/ublock-origin/cjpalhdlnbpafiamejdnhcphjbkeiagm"
            ),
            Some((StoreKind::ChromeWebStore, id.to_owned()))
        );
        let edge_id = "odfafepnkmbhccpbejgmiehpchacaeak";
        assert_eq!(
            parse_store_extension_target(
                "https://microsoftedge.microsoft.com/addons/detail/ublock-origin/odfafepnkmbhccpbejgmiehpchacaeak"
            ),
            Some((StoreKind::EdgeAddons, edge_id.to_owned()))
        );
        assert_eq!(parse_store_extension_target("https://example.com/foo"), None);
        assert_eq!(parse_store_extension_target("notanextensionid"), None);
    }

    #[test]
    fn extracts_zip_and_synthetic_crx3_and_rejects_zip_slip() {
        let manifest_bytes = br#"{"manifest_version":3,"name":"Demo Ext","version":"0.1.0"}"#;
        let zip = build_test_zip(&[
            ("outer-dir/manifest.json", manifest_bytes, true, true),
            ("outer-dir/popup.html", b"<h1>Hi</h1>", false, false),
        ]);

        // 1. Raw ZIP with single outer folder unwrap + Deflate + data descriptor
        let dest_zip = std::env::temp_dir().join(format!("arc_ext_zip_{}", uuid::Uuid::new_v4()));
        let (parsed_zip, zip_id) =
            extract_crx_or_zip_to_dir(&zip, &dest_zip).expect("raw zip extracts");
        assert_eq!(parsed_zip.name, "Demo Ext");
        assert_eq!(zip_id, None);
        assert!(dest_zip.join("popup.html").is_file());
        let _ = fs::remove_dir_all(&dest_zip);

        // 2. Synthetic CRX3 with key proof + signed crx_id + manifest "key" injection
        let sample_pk = b"demo-public-key-der-bytes-123456";
        let pk_hash = Sha256::digest(sample_pk);
        let crx_id_bytes = &pk_hash[..16];
        let expected_id = encode_extension_id(crx_id_bytes);

        let mut proof = Vec::new();
        write_len_field(&mut proof, 1, sample_pk);
        let mut signed_data = Vec::new();
        write_len_field(&mut signed_data, 1, crx_id_bytes);
        let mut header = Vec::new();
        write_len_field(&mut header, 2, &proof);
        write_len_field(&mut header, 10000, &signed_data);

        let mut crx3 = Vec::new();
        crx3.extend_from_slice(b"Cr24");
        crx3.extend_from_slice(&3_u32.to_le_bytes());
        crx3.extend_from_slice(&(header.len() as u32).to_le_bytes());
        crx3.extend_from_slice(&header);
        crx3.extend_from_slice(&zip);

        let dest_crx = std::env::temp_dir().join(format!("arc_ext_crx3_{}", uuid::Uuid::new_v4()));
        let (parsed_crx, got_id) =
            extract_crx_or_zip_to_dir(&crx3, &dest_crx).expect("crx3 extracts");
        assert_eq!(parsed_crx.name, "Demo Ext");
        assert_eq!(got_id.as_deref(), Some(expected_id.as_str()));
        let injected: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(dest_crx.join("manifest.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            injected.get("key").and_then(|v| v.as_str()),
            Some(BASE64_STANDARD.encode(sample_pk).as_str())
        );
        let _ = fs::remove_dir_all(&dest_crx);

        // 3. Zip-Slip rejection
        let evil_zip = build_test_zip(&[
            ("manifest.json", manifest_bytes, false, false),
            ("../escape.txt", b"bad", false, false),
        ]);
        let dest_evil =
            std::env::temp_dir().join(format!("arc_ext_evil_{}", uuid::Uuid::new_v4()));
        assert!(extract_crx_or_zip_to_dir(&evil_zip, &dest_evil).is_err());
        let _ = fs::remove_dir_all(&dest_evil);

        // 4. Strips reserved `_metadata/` while preserving `_locales/`
        let meta_zip = build_test_zip(&[
            ("manifest.json", manifest_bytes, false, false),
            ("_metadata/verified_contents.json", b"{}", false, false),
            ("_locales/en/messages.json", b"{}", false, false),
        ]);
        let dest_meta =
            std::env::temp_dir().join(format!("arc_ext_meta_{}", uuid::Uuid::new_v4()));
        extract_crx_or_zip_to_dir(&meta_zip, &dest_meta).expect("meta zip extracts");
        assert!(!dest_meta.join("_metadata").exists());
        assert!(dest_meta.join("_locales").join("en").join("messages.json").is_file());
        let _ = fs::remove_dir_all(&dest_meta);
    }

    #[test]
    fn clean_rel_path_rejects_traversal_and_unsafe_paths() {
        assert_eq!(clean_rel_path("./popup.html").as_deref(), Some("popup.html"));
        assert_eq!(clean_rel_path("/icons/128.png").as_deref(), Some("icons/128.png"));
        assert_eq!(clean_rel_path("../evil.html"), None);
        assert_eq!(clean_rel_path("..\\evil.html"), None);
        assert_eq!(clean_rel_path("sub/../../evil.html"), None);
        assert_eq!(clean_rel_path("C:/evil.html"), None);
        assert_eq!(clean_rel_path("C:\\evil.html"), None);
        assert_eq!(clean_rel_path("\\\\server\\share\\evil.html"), None);
        assert_eq!(clean_rel_path("popup.html\0.png"), None);
    }

    #[test]
    fn sanitize_zip_path_rejects_windows_reserved_device_names() {
        assert!(sanitize_zip_path("CON").is_err());
        assert!(sanitize_zip_path("NUL.txt").is_err());
        assert!(sanitize_zip_path("sub/COM1.js").is_err());
        assert!(sanitize_zip_path("sub/lpt9.tar.gz").is_err());
        assert!(sanitize_zip_path("sub/aux").is_err());
        assert!(sanitize_zip_path("sub/PRN.json").is_err());
        assert_eq!(
            sanitize_zip_path("sub/console.js").unwrap(),
            vec!["sub".to_owned(), "console.js".to_owned()]
        );
    }

    #[test]
    fn zip_extractor_caps_preallocation_on_bogus_uncompressed_size() {
        let manifest_bytes = br#"{"manifest_version":3,"name":"Tiny Ext","version":"0.1.0"}"#;
        let mut zip = build_test_zip(&[
            ("manifest.json", manifest_bytes, false, false),
            ("tiny.txt", b"hello", true, false),
        ]);

        // Patch central directory uncompressed_size of `tiny.txt` to 500 MiB.
        let cd_offset = read_u32_le(&zip, zip.len() - 6) as usize;
        let cd_entry2 = cd_offset + 46 + "manifest.json".len();
        assert_eq!(read_u32_le(&zip, cd_entry2), 0x0201_4b50);
        let bogus_size = (500 * 1024 * 1024_u32).to_le_bytes();
        zip[cd_entry2 + 24..cd_entry2 + 28].copy_from_slice(&bogus_size);

        let dest = std::env::temp_dir().join(format!("arc_ext_bogus_{}", uuid::Uuid::new_v4()));
        let (parsed, _) = extract_crx_or_zip_to_dir(&zip, &dest).expect("bogus size extracts without OOM");
        assert_eq!(parsed.name, "Tiny Ext");
        assert_eq!(fs::read_to_string(dest.join("tiny.txt")).unwrap(), "hello");
        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn crx3_header_rejects_missing_public_key_and_store_url_validator_blocks_untrusted() {
        let mut signed_data = Vec::new();
        write_len_field(&mut signed_data, 1, &[0x11_u8; 16]);
        let mut header_no_pk = Vec::new();
        write_len_field(&mut header_no_pk, 10000, &signed_data);
        assert!(parse_crx3_header(&header_no_pk).is_err());
        assert!(parse_crx3_header(&[]).is_err());

        assert!(validate_store_download_url(&Url::parse("https://clients2.google.com/crx").unwrap()).is_ok());
        assert!(validate_store_download_url(&Url::parse("https://edge.microsoft.com/crx").unwrap()).is_ok());
        assert!(validate_store_download_url(&Url::parse("https://cdn.azureedge.net/ext.crx").unwrap()).is_ok());
        assert!(validate_store_download_url(&Url::parse("http://clients2.google.com/crx").unwrap()).is_err());
        assert!(validate_store_download_url(&Url::parse("https://evilgoogle.com/crx").unwrap()).is_err());
        assert!(validate_store_download_url(&Url::parse("https://127.0.0.1/crx").unwrap()).is_err());
        assert!(validate_store_download_url(&Url::parse("https://[::1]/crx").unwrap()).is_err());
        assert!(validate_store_download_url(&Url::parse("https://169.254.169.254/latest").unwrap()).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn extension_id_ignores_drive_letter_case() {
        // Non-existent paths skip canonicalize, so the raw drive letter reaches the hash.
        let lower = compute_chromium_extension_id(Path::new(r"c:\arona-no-such\ext"));
        let upper = compute_chromium_extension_id(Path::new(r"C:\arona-no-such\ext"));
        assert_eq!(lower, upper);
        assert!(is_valid_extension_id(&lower));
    }
}
