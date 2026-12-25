//! Per-profile extension registry, manifest parsing, content-script injection,
//! and the `arona-ext://` custom scheme resource handler.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;

use cef::*;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};

use super::{CEF_STARTUP_EXT_KEYS, cef_userfree_to_string};

// ============================================================================
// Extension Registry (Per-Profile Manifest + Content Script Injection)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct StoredExtension {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) folder_path: String,
    #[serde(skip)]
    pub(super) dir_key: String,
    pub(super) enabled: bool,
    #[serde(default)]
    pub(super) content_scripts: Vec<StoredContentScript>,
    /// `web_accessible_resources` entries: the only files a web page may load from the
    /// extension, scoped by MV3 `matches` when present.
    #[serde(default)]
    pub(super) web_accessible: Vec<WebAccessibleEntry>,
}

/// Persisted `web_accessible_resources` entry (MV2 wildcard string or MV3 `{resources, matches}`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum WebAccessibleEntry {
    Legacy(String),
    Scoped {
        resources: Vec<String>,
        #[serde(default)]
        matches: Vec<String>,
    },
}

impl WebAccessibleEntry {
    pub(super) fn allows_request(&self, rel_path: &str, frame_url: &str) -> bool {
        match self {
            Self::Legacy(pat) => wildcard_match(pat, rel_path),
            Self::Scoped { resources, matches } => {
                if !resources.iter().any(|p| wildcard_match(p, rel_path)) {
                    return false;
                }
                if matches.is_empty() {
                    return false;
                }
                let Ok(parsed) = url::Url::parse(frame_url) else {
                    return false;
                };
                matches
                    .iter()
                    .any(|m| url_matches_pattern_parsed(&parsed, m))
            }
        }
    }
}

impl StoredExtension {
    /// True if any content script can be hot-injected outside Chromium's isolated worlds.
    fn has_hot_injectable_scripts(&self) -> bool {
        self.content_scripts
            .iter()
            .any(StoredContentScript::has_hot_injectable_assets)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct StoredContentScript {
    pub(super) matches: Vec<String>,
    pub(super) js_files: Vec<String>,
    pub(super) css_files: Vec<String>,
    /// `"world": "MAIN"`. Only these may be hot-injected with `execute_java_script`, which runs
    /// in the page's main world; isolated-world scripts wait for the native runtime.
    #[serde(default)]
    pub(super) main_world: bool,
}

impl StoredContentScript {
    fn has_hot_injectable_assets(&self) -> bool {
        !self.css_files.is_empty() || (self.main_world && !self.js_files.is_empty())
    }
}

pub(super) fn sanitize_profile_dir(profile_name: &str) -> String {
    let clean: String = profile_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "default".to_owned()
    } else {
        clean
    }
}

pub(super) fn profile_cache_dir(root_dir: &Path, profile_name: &str) -> PathBuf {
    root_dir.join(format!("profile_{}", sanitize_profile_dir(profile_name)))
}

fn profile_extension_roots(user_data_dir: &Path, profile_name: &str) -> Vec<PathBuf> {
    let mut roots = vec![profile_cache_dir(user_data_dir, profile_name).join("Extensions")];
    if profile_name.eq_ignore_ascii_case("default") {
        roots.push(user_data_dir.join("default").join("Extensions"));
    }
    roots
}

fn extension_registry_path(root_dir: &Path, profile_name: &str) -> PathBuf {
    profile_cache_dir(root_dir, profile_name).join("arona_extensions.json")
}

pub(super) fn normalize_ext_dir_key(path: &Path) -> String {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = canon.to_string_lossy().into_owned();
    raw.strip_prefix(r"\\?\")
        .unwrap_or(&raw)
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn try_push_startup_ext(folder: &str, dirs: &mut Vec<String>, keys: &mut HashSet<String>) {
    if folder.is_empty() || folder.contains(',') {
        return;
    }
    let p = Path::new(folder);
    if !p.join("manifest.json").is_file() {
        return;
    }
    let key = normalize_ext_dir_key(p);
    if keys.insert(key) {
        dirs.push(folder.to_owned());
    }
}

pub(super) fn collect_startup_extension_dirs(user_data_dir: &Path) -> (Vec<String>, HashSet<String>) {
    let mut dirs = Vec::new();
    let mut keys = HashSet::new();
    let mut saw_registry = false;

    if let Ok(entries) = std::fs::read_dir(user_data_dir) {
        for entry in entries.flatten() {
            let reg = entry.path().join("arona_extensions.json");
            if let Ok(raw) = std::fs::read_to_string(&reg) {
                saw_registry = true;
                if let Ok(items) = serde_json::from_str::<Vec<StoredExtension>>(&raw) {
                    for ext in items {
                        if ext.enabled {
                            try_push_startup_ext(&ext.folder_path, &mut dirs, &mut keys);
                        }
                    }
                }
            }
        }
    }

    // Fallback: inspect sibling `state.json` only when no per-profile registry exists yet
    // (e.g. first launch upgrading into native CEF).
    if !saw_registry
        && dirs.is_empty()
        && let Some(parent) = user_data_dir.parent()
        && let Ok(raw) = std::fs::read_to_string(parent.join("state.json"))
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(arr) = val.get("extensions").and_then(|v| v.as_array())
    {
        for item in arr {
            let enabled = item.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
            if enabled
                && let Some(folder) = item.get("folder_path").and_then(|v| v.as_str())
            {
                try_push_startup_ext(folder, &mut dirs, &mut keys);
            }
        }
    }

    (dirs, keys)
}

fn parse_latest_versioned_extension(id_dir: &Path, id_lowercase: &str) -> Option<StoredExtension> {
    let ver_entries = std::fs::read_dir(id_dir).ok()?;
    let mut versions: Vec<(String, PathBuf)> = ver_entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.is_dir() && p.join("manifest.json").is_file() {
                Some((e.file_name().to_string_lossy().into_owned(), p))
            } else {
                None
            }
        })
        .collect();
    versions.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, ver_dir) in versions {
        let folder_str = ver_dir.to_string_lossy().into_owned();
        if let Ok(mut parsed) = parse_unpacked_extension(&folder_str) {
            parsed.id = id_lowercase.to_owned();
            return Some(parsed);
        }
    }
    None
}

fn discover_native_cef_extensions(user_data_dir: &Path, profile_name: &str) -> Vec<StoredExtension> {
    let roots = profile_extension_roots(user_data_dir, profile_name);
    let mut found = Vec::new();
    let mut seen_ids = HashSet::new();

    for ext_root in roots {
        let Ok(id_entries) = std::fs::read_dir(&ext_root) else {
            continue;
        };
        for id_entry in id_entries.flatten() {
            let id_dir = id_entry.path();
            if !id_dir.is_dir() {
                continue;
            }
            let id_name = id_entry.file_name().to_string_lossy().to_ascii_lowercase();
            if id_name.len() != 32 || !id_name.bytes().all(|b| matches!(b, b'a'..=b'p')) {
                continue;
            }
            if let Some(parsed) = parse_latest_versioned_extension(&id_dir, &id_name)
                && seen_ids.insert(parsed.id.clone())
            {
                found.push(parsed);
            }
        }
    }

    found
}

pub(super) fn load_profile_extensions(root_dir: &Path, profile_name: &str) -> Vec<StoredExtension> {
    let path = extension_registry_path(root_dir, profile_name);
    let mut items: Vec<StoredExtension> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    // Upgrade any legacy hashed IDs to canonical Chromium 32-char IDs.
    let mut changed = false;
    items.retain(|e| !e.folder_path.is_empty() && Path::new(&e.folder_path).join("manifest.json").is_file());
    for ext in &mut items {
        let folder = Path::new(&ext.folder_path);
        ext.dir_key = normalize_ext_dir_key(folder);
        let canonical = arona_core::extensions::compute_chromium_extension_id(folder);
        if ext.id != canonical {
            ext.id = canonical;
            changed = true;
        }
    }

    // Adopt any extensions unpacked directly inside CEF's native `Extensions/<id>/<ver>` directory
    // so they appear cleanly in Arona's toolbar, extension cluster, and Settings.
    for native in discover_native_cef_extensions(root_dir, profile_name) {
        if !items.iter().any(|e| e.id == native.id) {
            items.push(native);
            changed = true;
        }
    }

    if changed {
        save_profile_extensions(root_dir, profile_name, &items);
    }
    items
}

pub(super) fn save_profile_extensions(root_dir: &Path, profile_name: &str, items: &[StoredExtension]) {
    let path = extension_registry_path(root_dir, profile_name);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(items) {
        let _ = std::fs::write(&path, json);
    }
}

fn string_array_field(val: &serde_json::Value, key: &str) -> Vec<String> {
    val.get(key)
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

pub(super) fn parse_unpacked_extension(folder_path: &str) -> Result<StoredExtension, String> {
    let dir = Path::new(folder_path);
    let manifest_path = dir.join("manifest.json");
    if !manifest_path.is_file() {
        return Err(format!("Missing manifest.json in '{folder_path}'"));
    }
    let parsed_meta = arona_core::extensions::parse_extension_manifest(dir)?;
    let raw = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Failed to read manifest.json: {e}"))?;
    let val: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| format!("Invalid manifest.json: {e}"))?;
    let name = if parsed_meta.name.trim().is_empty() {
        "Unnamed Extension".to_owned()
    } else {
        parsed_meta.name
    };

    let mut content_scripts = Vec::new();
    if let Some(arr) = val.get("content_scripts").and_then(|v| v.as_array()) {
        for item in arr {
            let matches = string_array_field(item, "matches");
            let js_files = string_array_field(item, "js");
            let css_files = string_array_field(item, "css");
            let main_world = item
                .get("world")
                .and_then(|v| v.as_str())
                .is_some_and(|w| w.eq_ignore_ascii_case("MAIN"));
            if !matches.is_empty() && (!js_files.is_empty() || !css_files.is_empty()) {
                content_scripts.push(StoredContentScript {
                    matches,
                    js_files,
                    css_files,
                    main_world,
                });
            }
        }
    }

    // MV2: ["a.png", ...]; MV3: [{"resources": ["a.png", ...], "matches": [...]}, ...].
    let mut web_accessible = Vec::new();
    if let Some(arr) = val.get("web_accessible_resources").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(s) = item.as_str() {
                web_accessible.push(WebAccessibleEntry::Legacy(s.trim_start_matches('/').to_owned()));
            } else if let Some(res_arr) = item.get("resources").and_then(|r| r.as_array()) {
                let resources: Vec<String> = res_arr
                    .iter()
                    .filter_map(|s| s.as_str())
                    .map(|s| s.trim_start_matches('/').to_owned())
                    .collect();
                let matches = string_array_field(item, "matches");
                if !resources.is_empty() {
                    web_accessible.push(WebAccessibleEntry::Scoped { resources, matches });
                }
            }
        }
    }

    Ok(StoredExtension {
        id: arona_core::extensions::compute_chromium_extension_id(dir),
        name,
        folder_path: folder_path.to_owned(),
        dir_key: normalize_ext_dir_key(dir),
        enabled: true,
        content_scripts,
        web_accessible,
    })
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0_usize, 0_usize);
    let (mut star_p, mut star_t) = (None::<usize>, 0_usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

fn url_matches_pattern_parsed(parsed: &url::Url, pattern: &str) -> bool {
    let url_scheme = parsed.scheme();
    if url_scheme != "http" && url_scheme != "https" {
        return false;
    }
    if pattern == "<all_urls>" || pattern == "*://*/*" {
        return true;
    }
    let Some((pat_scheme, pat_rest)) = pattern.split_once("://") else {
        return wildcard_match(pattern, parsed.as_str());
    };
    if pat_scheme != "*" && !pat_scheme.eq_ignore_ascii_case(url_scheme) {
        return false;
    }
    let (pat_host, pat_path) = pat_rest.split_once('/').unwrap_or((pat_rest, ""));
    let url_host = parsed.host_str().unwrap_or("");
    let path_and_query = &parsed[url::Position::BeforePath..url::Position::AfterQuery];
    let url_path = path_and_query.strip_prefix('/').unwrap_or(path_and_query);

    let host_ok = if pat_host == "*" {
        true
    } else if let Some(suffix) = pat_host.strip_prefix("*.") {
        let lower_host = url_host.to_ascii_lowercase();
        let lower_suffix = suffix.to_ascii_lowercase();
        lower_host == lower_suffix || lower_host.ends_with(&format!(".{lower_suffix}"))
    } else {
        wildcard_match(&pat_host.to_ascii_lowercase(), &url_host.to_ascii_lowercase())
    };
    if !host_ok {
        return false;
    }

    if pat_path.is_empty() || pat_path == "*" {
        return true;
    }
    wildcard_match(pat_path, url_path)
}

#[cfg(test)]
fn url_matches_pattern(url: &str, pattern: &str) -> bool {
    // Parse properly: `https://bank.com:443@evil.com/` has host `evil.com`, not `bank.com`.
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    url_matches_pattern_parsed(&parsed, pattern)
}

/// Returns `true` when Chromium's native extension runtime already loaded `ext`
/// (either via startup `--load-extension` or from CEF's native `Extensions/` storage).
pub(super) fn is_native_cef_extension(ext: &StoredExtension) -> bool {
    let normalized;
    let key = if ext.dir_key.is_empty() && !ext.folder_path.is_empty() {
        normalized = normalize_ext_dir_key(Path::new(&ext.folder_path));
        normalized.as_str()
    } else {
        ext.dir_key.as_str()
    };
    CEF_STARTUP_EXT_KEYS
        .get()
        .is_some_and(|loaded| loaded.contains(key))
        || (key.contains("/cef/profile_") && key.contains("/extensions/"))
        || key.contains("/cef/default/extensions/")
}

/// Content-script file text cached by path + mtime, so page loads don't re-read from disk.
fn read_asset_cached(path: &Path) -> Option<Arc<String>> {
    static CACHE: std::sync::OnceLock<Mutex<HashMap<PathBuf, (std::time::SystemTime, Arc<String>)>>> =
        std::sync::OnceLock::new();
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    let cache = CACHE.get_or_init(Default::default);
    if let Some((t, text)) = cache.lock().get(path)
        && *t == mtime
    {
        return Some(Arc::clone(text));
    }
    let text = Arc::new(std::fs::read_to_string(path).ok()?);
    cache.lock().insert(path.to_path_buf(), (mtime, Arc::clone(&text)));
    Some(text)
}

/// Prefixes `js` so it runs at most once per document. Load end fires again when a page is
/// restored from the back/forward cache, where the old run is still live. A thrown guard
/// keeps top-level declarations global, which a block wrapper would not.
/// ponytail: only a leading `'use strict';` with semicolon is kept first; other directive forms become sloppy.
fn once_per_document_js(ext_id: &str, file: &str, js: &str) -> String {
    let key = serde_json::to_string(&format!("{ext_id}/{file}")).unwrap_or_else(|_| "\"\"".into());
    let t = js.trim_start();
    let directive = ["'use strict';", "\"use strict\";"]
        .into_iter()
        .find(|d| t.starts_with(d))
        .unwrap_or("");
    format!(
        "{directive}if ((document.__aronaExtRan || (document.__aronaExtRan = new Set())).has({key})) \
         throw 'arona: content script already ran'; document.__aronaExtRan.add({key});\n{}",
        &t[directive.len()..]
    )
}

fn inject_extension_content_scripts_with_parsed_url(
    frame: &Frame,
    url: &str,
    parsed: &url::Url,
    ext: &StoredExtension,
    once_per_document: bool,
) {
    if !ext.enabled || is_native_cef_extension(ext) || !ext.has_hot_injectable_scripts() {
        return;
    }
    let url_scheme = parsed.scheme();
    if url_scheme != "http" && url_scheme != "https" {
        return;
    }
    let base = Path::new(&ext.folder_path);
    let Ok(canon_base) = std::fs::canonicalize(base) else {
        return;
    };
    let mut encoded_id: Option<String> = None;
    for cs in &ext.content_scripts {
        if !cs.has_hot_injectable_assets()
            || !cs.matches.iter().any(|p| url_matches_pattern_parsed(parsed, p))
        {
            continue;
        }
        if !cs.css_files.is_empty() {
            let encoded_id = encoded_id.get_or_insert_with(|| {
                serde_json::to_string(&ext.id).unwrap_or_else(|_| "\"\"".into())
            });
            for css_rel in &cs.css_files {
                if let Some(path) = resolve_ext_asset_path_with_canon(&canon_base, base, css_rel)
                    && let Some(css) = read_asset_cached(&path)
                {
                    let encoded_css = serde_json::to_string(&*css).unwrap_or_else(|_| "\"\"".into());
                    let encoded_file = serde_json::to_string(css_rel).unwrap_or_else(|_| "\"\"".into());
                    let js = format!(
                        "(() => {{ const root = document.head || document.documentElement; if (!root) return; const id = {encoded_id}; const file = {encoded_file}; root.querySelectorAll('style[data-arona-ext]').forEach(el => {{ if (el.getAttribute('data-arona-ext') === id && el.getAttribute('data-arona-ext-file') === file) el.remove(); }}); const s = document.createElement('style'); s.setAttribute('data-arona-ext', id); s.setAttribute('data-arona-ext-file', file); s.textContent = {encoded_css}; root.appendChild(s); }})()"
                    );
                    frame.execute_java_script(
                        Some(&CefString::from(js.as_str())),
                        Some(&CefString::from(url)),
                        0,
                    );
                }
            }
        }
        // Isolated-world scripts must not run in the page's main world (page JS could read
        // their secrets and vice versa); they load with the native runtime after a restart.
        if !cs.main_world {
            continue;
        }
        for js_rel in &cs.js_files {
            if let Some(path) = resolve_ext_asset_path_with_canon(&canon_base, base, js_rel)
                && let Some(js) = read_asset_cached(&path)
            {
                let guarded;
                let js = if once_per_document {
                    guarded = once_per_document_js(&ext.id, js_rel, &js);
                    guarded.as_str()
                } else {
                    js.as_str()
                };
                frame.execute_java_script(
                    Some(&CefString::from(js)),
                    Some(&CefString::from(url)),
                    0,
                );
            }
        }
    }
}

pub(super) fn inject_extension_content_scripts_for_url(frame: &Frame, url: &str, ext: &StoredExtension) {
    if !ext.enabled || is_native_cef_extension(ext) || !ext.has_hot_injectable_scripts() {
        return;
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return;
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return;
    };
    inject_extension_content_scripts_with_parsed_url(frame, url, &parsed, ext, false);
}

pub(super) fn inject_matching_extension_scripts(
    frame: &Frame,
    url: &str,
    extensions: &[StoredExtension],
) {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return;
    }
    let mut parsed_url: Option<url::Url> = None;
    for ext in extensions {
        if !ext.enabled || is_native_cef_extension(ext) || !ext.has_hot_injectable_scripts() {
            continue;
        }
        let parsed = match parsed_url.as_ref() {
            Some(p) => p,
            None => match url::Url::parse(url) {
                Ok(p) => parsed_url.insert(p),
                Err(_) => return,
            },
        };
        inject_extension_content_scripts_with_parsed_url(frame, url, parsed, ext, true);
    }
}

pub(super) fn resolve_extension_for_hot_inject(
    user_data_dir: &Path,
    extensions_cache: &Arc<RwLock<HashMap<String, Arc<Vec<StoredExtension>>>>>,
    profile_name: &str,
    extension_id: &str,
) -> Option<StoredExtension> {
    let mut loaded = load_profile_extensions(user_data_dir, profile_name);
    if let Some(entry) = loaded.iter_mut().find(|e| e.id.eq_ignore_ascii_case(extension_id)) {
        if !entry.enabled {
            return None;
        }
        if let Ok(mut parsed) = parse_unpacked_extension(&entry.folder_path) {
            parsed.id = entry.id.clone();
            parsed.enabled = entry.enabled;
            *entry = parsed.clone();
            extensions_cache
                .write()
                .insert(profile_name.to_owned(), Arc::new(loaded));
            return Some(parsed);
        }
        return Some(entry.clone());
    }

    // Fallback: inspect Extensions/{id} (unpacked directly or versioned subdir) on disk.
    let id_lower = extension_id.to_ascii_lowercase();
    for root in profile_extension_roots(user_data_dir, profile_name) {
        let dir = root.join(extension_id);
        if dir.join("manifest.json").is_file() {
            let folder_str = dir.to_string_lossy().into_owned();
            if let Ok(mut parsed) = parse_unpacked_extension(&folder_str) {
                parsed.id = id_lower;
                return Some(parsed);
            }
        }
        if let Some(parsed) = parse_latest_versioned_extension(&dir, &id_lower) {
            return Some(parsed);
        }
    }
    None
}

fn mime_type_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn resolve_ext_asset_path_with_canon(canon_base: &Path, base: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = base.to_path_buf();
    for seg in rel.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return None;
        }
        out.push(seg);
    }
    let canon_asset = std::fs::canonicalize(&out).ok()?;
    if !canon_asset.starts_with(canon_base) {
        return None;
    }
    Some(canon_asset)
}

fn resolve_ext_asset_path(base: &Path, rel: &str) -> Option<PathBuf> {
    let canon_base = std::fs::canonicalize(base).ok()?;
    resolve_ext_asset_path_with_canon(&canon_base, base, rel)
}

wrap_resource_handler! {
    struct AronaExtResourceHandler {
        data: Arc<Vec<u8>>,
        mime_type: String,
        status: i32,
        offset: Arc<Mutex<usize>>,
        // Extension HTML page: send the MV3 extension-page CSP.
        page_csp: bool,
    }

    impl ResourceHandler {
        fn open(
            &self,
            _request: Option<&mut Request>,
            handle_request: Option<&mut i32>,
            _callback: Option<&mut Callback>,
        ) -> i32 {
            if let Some(flag) = handle_request {
                *flag = 1;
            }
            1
        }

        fn response_headers(
            &self,
            response: Option<&mut Response>,
            response_length: Option<&mut i64>,
            _redirect_url: Option<&mut CefString>,
        ) {
            if let Some(resp) = response {
                resp.set_status(self.status);
                resp.set_status_text(Some(&CefString::from(if self.status == 200 {
                    "OK"
                } else {
                    "Not Found"
                })));
                // CEF expects a bare MIME type in `set_mime_type`; pass charset separately
                // so `X-Content-Type-Options: nosniff` recognizes text/html, js, css, etc.
                let (bare_mime, charset) = match self.mime_type.split_once(';') {
                    Some((m, rest)) => (
                        m.trim(),
                        rest.trim()
                            .strip_prefix("charset=")
                            .map(str::trim)
                            .filter(|s| !s.is_empty()),
                    ),
                    None => (self.mime_type.as_str(), None),
                };
                resp.set_mime_type(Some(&CefString::from(bare_mime)));
                if let Some(cs) = charset {
                    resp.set_charset(Some(&CefString::from(cs)));
                }
                resp.set_header_by_name(
                    Some(&CefString::from("X-Content-Type-Options")),
                    Some(&CefString::from("nosniff")),
                    1,
                );
                if self.page_csp {
                    resp.set_header_by_name(
                        Some(&CefString::from("Content-Security-Policy")),
                        Some(&CefString::from(
                            "script-src 'self' 'wasm-unsafe-eval'; object-src 'self'",
                        )),
                        1,
                    );
                }
            }
            if let Some(len) = response_length {
                *len = self.data.len() as i64;
            }
        }

        fn read(
            &self,
            data_out: *mut u8,
            bytes_to_read: i32,
            bytes_read: Option<&mut i32>,
            _callback: Option<&mut ResourceReadCallback>,
        ) -> i32 {
            if data_out.is_null() || bytes_to_read <= 0 {
                if let Some(r) = bytes_read {
                    *r = 0;
                }
                return 0;
            }
            let mut off = self.offset.lock();
            if *off >= self.data.len() {
                if let Some(r) = bytes_read {
                    *r = 0;
                }
                return 0;
            }
            let avail = self.data.len() - *off;
            let n = avail.min(bytes_to_read as usize);
            unsafe {
                ptr::copy_nonoverlapping(self.data.as_ptr().add(*off), data_out, n);
            }
            *off += n;
            if let Some(r) = bytes_read {
                *r = n as i32;
            }
            1
        }
    }
}

/// Virtual path of the `chrome.*` compatibility shim injected into extension HTML pages.
const ARONA_SHIM_PATH: &str = "__arona_shim.js";

fn arona_ext_shim_js(ext_id: &str) -> String {
    let ext_id_json = serde_json::to_string(ext_id).unwrap_or_else(|_| "\"\"".to_owned());
    format!(
        "(function(){{var extId={ext_id_json};if(!window.chrome)window.chrome={{}};var c=window.chrome;if(!c.runtime)c.runtime={{}};if(typeof c.runtime.id!=='string')c.runtime.id=extId;if(typeof c.runtime.getURL!=='function'){{c.runtime.getURL=function(p){{return 'arona-ext://'+extId+'/'+String(p||'').replace(/^\\/+/, '');}};}}if(!c.storage)c.storage={{}};if(!c.storage.local){{var pfx='arona_ext_'+extId+':';var rd=function(k){{try{{var r=window.localStorage.getItem(pfx+k);return r===null?undefined:JSON.parse(r);}}catch(_){{return undefined;}}}};c.storage.local={{get:function(keys,cb){{if(typeof keys==='function'){{cb=keys;keys=null;}}var res={{}};try{{if(keys===null||keys===undefined){{for(var i=0;i<window.localStorage.length;i++){{var fk=window.localStorage.key(i);if(fk&&fk.indexOf(pfx)===0){{var k=fk.slice(pfx.length);res[k]=rd(k);}}}}}}else if(typeof keys==='string'){{var v=rd(keys);if(v!==undefined)res[keys]=v;}}else if(Array.isArray(keys)){{for(var j=0;j<keys.length;j++){{var v2=rd(keys[j]);if(v2!==undefined)res[keys[j]]=v2;}}}}else if(typeof keys==='object'){{for(var k2 in keys){{if(Object.prototype.hasOwnProperty.call(keys,k2)){{var v3=rd(k2);res[k2]=v3!==undefined?v3:keys[k2];}}}}}}}}catch(_){{}}if(typeof cb==='function')cb(res);return Promise.resolve(res);}},set:function(items,cb){{try{{if(items&&typeof items==='object'){{for(var k in items){{if(Object.prototype.hasOwnProperty.call(items,k))window.localStorage.setItem(pfx+k,JSON.stringify(items[k]));}}}}}}catch(_){{}}if(typeof cb==='function')cb();return Promise.resolve();}},remove:function(keys,cb){{try{{var l=Array.isArray(keys)?keys:[keys];for(var i=0;i<l.length;i++)window.localStorage.removeItem(pfx+l[i]);}}catch(_){{}}if(typeof cb==='function')cb();return Promise.resolve();}},clear:function(cb){{try{{var rm=[];for(var i=0;i<window.localStorage.length;i++){{var k=window.localStorage.key(i);if(k&&k.indexOf(pfx)===0)rm.push(k);}}for(var j=0;j<rm.length;j++)window.localStorage.removeItem(rm[j]);}}catch(_){{}}if(typeof cb==='function')cb();return Promise.resolve();}}}};}}if(!c.tabs)c.tabs={{}};if(typeof c.tabs.query!=='function'){{c.tabs.query=function(q,cb){{if(typeof q==='function')cb=q;var tabs=[{{id:1,index:0,windowId:1,active:true,highlighted:true,incognito:false,url:window.location.href,title:document.title||''}}];if(typeof cb==='function')cb(tabs);return Promise.resolve(tabs);}};}}}})();"
    )
}

fn inject_arona_ext_html_shim(bytes: Vec<u8>, ext_id: &str) -> Vec<u8> {
    let html = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => return err.into_bytes(),
    };
    // External script (served from `ARONA_SHIM_PATH`) so the page CSP can forbid inline scripts.
    let shim = format!("<script src=\"/{ARONA_SHIM_PATH}\"></script>");
    let _ = ext_id;
    let lower = html.to_ascii_lowercase();
    let insert_at = if let Some(pos) = lower.find("</head>") {
        pos
    } else if let Some(body_start) = lower.find("<body") {
        lower[body_start..]
            .find('>')
            .map(|rel| body_start + rel + 1)
            .unwrap_or(0)
    } else if html.starts_with('\u{feff}') {
        3
    } else {
        0
    };
    let mut out = String::with_capacity(html.len() + shim.len());
    out.push_str(&html[..insert_at]);
    out.push_str(&shim);
    out.push_str(&html[insert_at..]);
    out.into_bytes()
}

wrap_scheme_handler_factory! {
    pub(super) struct AronaExtSchemeHandlerFactory {
        extensions: Arc<RwLock<HashMap<String, Arc<Vec<StoredExtension>>>>>,
    }

    impl SchemeHandlerFactory {
        fn create(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _scheme_name: Option<&CefString>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let frame_url = frame
                .map(|f| cef_userfree_to_string(&f.url()).to_ascii_lowercase())
                .unwrap_or_default();
            let url = request
                .map(|r| cef_userfree_to_string(&r.url()))
                .unwrap_or_default();
            let rest = url
                .strip_prefix("arona-ext://")
                .or_else(|| url.strip_prefix("ARONA-EXT://"))?;
            let (ext_id_raw, path_and_query) = match rest.split_once('/') {
                Some((h, p)) => (h, p),
                None => (rest, ""),
            };
            let ext_id = ext_id_raw.to_ascii_lowercase();
            let rel_path = path_and_query
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .trim_start_matches('/');

            let (folder_opt, web_accessible) = {
                let guard = self.extensions.read();
                guard
                    .values()
                    .flat_map(|v| v.iter())
                    .find(|e| e.enabled && e.id.eq_ignore_ascii_case(&ext_id))
                    .map(|e| (Some(e.folder_path.clone()), e.web_accessible.clone()))
                    .unwrap_or_default()
            };

            // A web page may only load what the manifest lists in `web_accessible_resources`;
            // otherwise it could read any extension file (and fingerprint installed extensions).
            let web_initiated =
                frame_url.starts_with("http://") || frame_url.starts_with("https://");
            if web_initiated
                && !web_accessible
                    .iter()
                    .any(|e| e.allows_request(rel_path, &frame_url))
            {
                return Some(AronaExtResourceHandler::new(
                    Arc::new(b"Extension asset not found".to_vec()),
                    "text/plain; charset=utf-8".to_owned(),
                    404,
                    Arc::new(Mutex::new(0)),
                    false,
                ));
            }

            if folder_opt.is_some() && rel_path == ARONA_SHIM_PATH {
                return Some(AronaExtResourceHandler::new(
                    Arc::new(arona_ext_shim_js(&ext_id).into_bytes()),
                    "text/javascript; charset=utf-8".to_owned(),
                    200,
                    Arc::new(Mutex::new(0)),
                    false,
                ));
            }
            if let Some(folder) = folder_opt
                && let Some(asset) = resolve_ext_asset_path(Path::new(&folder), rel_path)
                && let Ok(bytes) = std::fs::read(&asset)
            {
                let mime = mime_type_for_path(&asset).to_owned();
                let ext = asset.extension().and_then(|e| e.to_str());
                let is_html = ext.is_some_and(|e| {
                    e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm")
                });
                let is_svg = ext.is_some_and(|e| e.eq_ignore_ascii_case("svg"));
                let payload = if is_html {
                    inject_arona_ext_html_shim(bytes, &ext_id)
                } else {
                    bytes
                };
                return Some(AronaExtResourceHandler::new(
                    Arc::new(payload),
                    mime,
                    200,
                    Arc::new(Mutex::new(0)),
                    is_html || is_svg,
                ));
            }

            Some(AronaExtResourceHandler::new(
                Arc::new(b"Extension asset not found".to_vec()),
                "text/plain; charset=utf-8".to_owned(),
                404,
                Arc::new(Mutex::new(0)),
                false,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_ext_asset_path;

    #[test]
    fn once_per_document_guard_keeps_use_strict_first() {
        let js = super::once_per_document_js("ext", "a.js", "  'use strict';\nvar x = 1;");
        assert!(js.starts_with("'use strict';if ((document.__aronaExtRan"));
        assert!(js.contains(".has(\"ext/a.js\")"));
        assert!(js.ends_with("\nvar x = 1;"));
    }

    #[test]
    fn url_patterns_use_the_real_host() {
        use super::url_matches_pattern;
        assert!(url_matches_pattern("https://bank.com/login", "https://bank.com/*"));
        assert!(!url_matches_pattern("https://bank.com:443@evil.com/", "https://bank.com/*"));
        assert!(url_matches_pattern("https://a.bank.com/x?y=1", "*://*.bank.com/x*"));
        assert!(!url_matches_pattern("file:///c:/x", "<all_urls>"));
    }

    #[test]
    fn resolve_ext_asset_path_rejects_escapes() {
        let base = std::env::temp_dir().join(format!("arona_ext_{}", std::process::id()));
        std::fs::create_dir_all(base.join("js")).unwrap();
        std::fs::write(base.join("js").join("a.js"), b"1").unwrap();
        assert!(resolve_ext_asset_path(&base, "js/a.js").is_some());
        assert!(resolve_ext_asset_path(&base, "./js\\a.js").is_some());
        assert!(resolve_ext_asset_path(&base, "../secret.txt").is_none());
        assert!(resolve_ext_asset_path(&base, "js/../../secret.txt").is_none());
        assert!(resolve_ext_asset_path(&base, "C:/Windows/win.ini").is_none());
        assert!(resolve_ext_asset_path(&base, "js/missing.js").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn native_and_hot_injectable_checks_filter_extensions() {
        use super::{
            StoredContentScript, StoredExtension, WebAccessibleEntry, is_native_cef_extension,
            profile_cache_dir,
        };
        let root = std::path::Path::new("C:/Users/test/AppData/Local/arc-gpui/cef");
        assert_eq!(
            profile_cache_dir(root, "Default"),
            root.join("profile_Default")
        );
        assert_eq!(
            profile_cache_dir(root, "Work/1"),
            root.join("profile_Work_1")
        );

        let native = StoredExtension {
            id: "a".repeat(32),
            name: "Native".into(),
            folder_path: "C:/Users/test/AppData/Local/arc-gpui/cef/profile_Default/Extensions/aaa/1.0".into(),
            dir_key: "c:/users/test/appdata/local/arc-gpui/cef/profile_default/extensions/aaa/1.0".into(),
            enabled: true,
            content_scripts: vec![],
            web_accessible: vec![],
        };
        assert!(is_native_cef_extension(&native));

        let isolated_only = StoredExtension {
            id: "b".repeat(32),
            name: "Isolated".into(),
            folder_path: "C:/Users/test/exts/isolated".into(),
            dir_key: "c:/users/test/exts/isolated".into(),
            enabled: true,
            content_scripts: vec![StoredContentScript {
                matches: vec!["<all_urls>".into()],
                js_files: vec!["content.js".into()],
                css_files: vec![],
                main_world: false,
            }],
            web_accessible: vec![],
        };
        assert!(!is_native_cef_extension(&isolated_only));
        assert!(!isolated_only.has_hot_injectable_scripts());

        let main_world = StoredExtension {
            content_scripts: vec![StoredContentScript {
                matches: vec!["<all_urls>".into()],
                js_files: vec!["main.js".into()],
                css_files: vec![],
                main_world: true,
            }],
            ..isolated_only
        };
        assert!(main_world.has_hot_injectable_scripts());

        let scoped = WebAccessibleEntry::Scoped {
            resources: vec!["assets/*.png".into()],
            matches: vec!["https://allowed.example/*".into()],
        };
        assert!(scoped.allows_request("assets/logo.png", "https://allowed.example/page"));
        assert!(!scoped.allows_request("assets/logo.png", "https://evil.example/page"));
        assert!(!scoped.allows_request("secret.js", "https://allowed.example/page"));
    }
}
