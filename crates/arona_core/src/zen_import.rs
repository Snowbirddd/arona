//! Pure-Rust Zen Browser workspace importer (`zen-sessions.jsonlz4` & `recovery.jsonlz4`).
//!
//! Strictly read-only on Zen Browser profile files; zero external compression/base64 dependencies.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::model::{
    BrowserData, Favorite, FolderId, Profile, ProfileId, SidebarNode, Space, SpaceId, SpaceTheme,
    Tab, TabId,
};
use crate::store::normalize_favicon_host;
use crate::url_util::display_host;

/// Image format decoded from inline Zen Browser `data:` favicon URIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportedIconFormat {
    Png,
    Svg,
    Jpeg,
    Webp,
}

impl ImportedIconFormat {
    pub const fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }
}

/// Discovered Zen Browser profile summary shown in the Settings import UI.
#[derive(Debug, Clone)]
pub struct ZenProfileInfo {
    pub name: String,
    pub path: PathBuf,
    pub space_count: usize,
    pub folder_count: usize,
    pub essential_count: usize,
    pub pinned_count: usize,
}

/// Summary & extracted favicon payloads produced by [`import_zen_profile`].
#[derive(Debug, Clone)]
pub struct ZenImportResult {
    pub profile_name: String,
    pub spaces_imported: usize,
    pub folders_imported: usize,
    pub favorites_imported: usize,
    pub pinned_tabs_imported: usize,
    pub today_tabs_imported: usize,
    pub icons: Vec<(String, ImportedIconFormat, Vec<u8>)>,
}

/// Decompresses a Mozilla `mozLz40\0` binary LZ4 container.
pub fn decompress_mozlz4(data: &[u8]) -> Result<Vec<u8>, String> {
    const MAGIC: &[u8; 8] = b"mozLz40\0";
    const MAX_UNCOMPRESSED: usize = 64 * 1024 * 1024;

    if data.len() < 12 {
        return Err("file too short to be mozLz40".to_owned());
    }
    if &data[..8] != MAGIC {
        return Err("invalid mozLz40 header magic".to_owned());
    }
    let expected_len = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
    if expected_len > MAX_UNCOMPRESSED {
        return Err(format!("mozLz40 payload too large ({expected_len} bytes)"));
    }

    let src = &data[12..];
    let mut out = Vec::with_capacity(expected_len);
    let mut i = 0;

    while i < src.len() {
        let token = src[i];
        i += 1;

        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 {
            loop {
                let Some(&b) = src.get(i) else {
                    return Err("truncated mozLz40 literal length".to_owned());
                };
                i += 1;
                lit_len = lit_len
                    .checked_add(b as usize)
                    .ok_or_else(|| "mozLz40 literal overflow".to_owned())?;
                if b != 255 {
                    break;
                }
            }
        }

        if i.saturating_add(lit_len) > src.len() {
            return Err("truncated mozLz40 literal block".to_owned());
        }
        if out.len().saturating_add(lit_len) > MAX_UNCOMPRESSED {
            return Err("mozLz40 output exceeds safety limit".to_owned());
        }
        out.extend_from_slice(&src[i..i + lit_len]);
        i += lit_len;

        if i >= src.len() {
            break;
        }

        if i + 2 > src.len() {
            return Err("truncated mozLz40 match offset".to_owned());
        }
        let offset = u16::from_le_bytes([src[i], src[i + 1]]) as usize;
        i += 2;
        if offset == 0 || offset > out.len() {
            return Err("invalid mozLz40 backreference offset".to_owned());
        }

        let mut match_len = ((token & 0x0f) as usize) + 4;
        if (token & 0x0f) == 15 {
            loop {
                let Some(&b) = src.get(i) else {
                    return Err("truncated mozLz40 match length".to_owned());
                };
                i += 1;
                match_len = match_len
                    .checked_add(b as usize)
                    .ok_or_else(|| "mozLz40 match overflow".to_owned())?;
                if b != 255 {
                    break;
                }
            }
        }

        if out.len().saturating_add(match_len) > MAX_UNCOMPRESSED {
            return Err("mozLz40 match exceeds safety limit".to_owned());
        }
        for _ in 0..match_len {
            let b = out[out.len() - offset];
            out.push(b);
        }
    }

    if out.len() != expected_len {
        return Err(format!(
            "mozLz40 size mismatch: expected {expected_len} bytes, got {}",
            out.len()
        ));
    }
    Ok(out)
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }

    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return None;
    }

    let mut out = Vec::with_capacity((cleaned.len() * 3) / 4);
    for chunk in cleaned.chunks(4) {
        if chunk.len() < 2 {
            break;
        }
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));

        if chunk.len() > 2 && chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk.len() > 3 && chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Some(out)
}

fn extract_png_from_ico(ico: &[u8]) -> Option<Vec<u8>> {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if ico.len() >= 6 && ico[0] == 0 && ico[1] == 0 && ico[2] == 1 && ico[3] == 0 {
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        let mut best: Option<&[u8]> = None;
        for idx in 0..count {
            let dir_off = 6 + idx * 16;
            if dir_off + 16 > ico.len() {
                break;
            }
            let size = u32::from_le_bytes([
                ico[dir_off + 8],
                ico[dir_off + 9],
                ico[dir_off + 10],
                ico[dir_off + 11],
            ]) as usize;
            let offset = u32::from_le_bytes([
                ico[dir_off + 12],
                ico[dir_off + 13],
                ico[dir_off + 14],
                ico[dir_off + 15],
            ]) as usize;
            if let Some(end) = offset.checked_add(size)
                && end <= ico.len()
                && size >= PNG_SIG.len()
                && &ico[offset..offset + 8] == PNG_SIG
                && best.is_none_or(|cur| size > cur.len())
            {
                best = Some(&ico[offset..end]);
            }
        }
        if let Some(slice) = best {
            return Some(slice.to_vec());
        }
    }

    if let Some(pos) = ico.windows(PNG_SIG.len()).position(|w| w == PNG_SIG) {
        return Some(ico[pos..].to_vec());
    }
    None
}

/// Decodes a `data:image/...;base64,...` favicon URI into GPUI-compatible image bytes.
pub fn decode_data_uri_icon(uri: &str) -> Option<(ImportedIconFormat, Vec<u8>)> {
    let rest = uri.trim().strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let meta_lower = meta.to_ascii_lowercase();
    if !meta_lower.contains(";base64") {
        return None;
    }
    let mime = meta_lower.split(';').next().unwrap_or("");
    let bytes = decode_base64(payload)?;

    match mime {
        "image/png" => {
            (bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n")
                .then_some((ImportedIconFormat::Png, bytes))
        }
        "image/svg+xml" => {
            let text = std::str::from_utf8(&bytes).ok()?;
            let lower = text.to_ascii_lowercase();
            (lower.contains("<svg") || lower.contains("<?xml"))
                .then_some((ImportedIconFormat::Svg, bytes))
        }
        "image/jpeg" | "image/jpg" => {
            (bytes.len() >= 3 && bytes[0] == 0xff && bytes[1] == 0xd8)
                .then_some((ImportedIconFormat::Jpeg, bytes))
        }
        "image/webp" => {
            (bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
                .then_some((ImportedIconFormat::Webp, bytes))
        }
        "image/x-icon" | "image/vnd.microsoft.icon" => {
            extract_png_from_ico(&bytes).map(|png| (ImportedIconFormat::Png, png))
        }
        _ => None,
    }
}

#[derive(Debug, Deserialize, Default)]
struct ZenSessionFile {
    #[serde(default)]
    tabs: Vec<ZenTab>,
    #[serde(default)]
    folders: Vec<ZenFolder>,
    #[serde(default)]
    spaces: Vec<ZenSpace>,
}

#[derive(Debug, Deserialize, Default)]
struct ZenRecoveryFile {
    #[serde(default)]
    windows: Vec<ZenRecoveryWindow>,
}

#[derive(Debug, Deserialize, Default)]
struct ZenRecoveryWindow {
    #[serde(default)]
    tabs: Vec<ZenTab>,
}

#[derive(Debug, Deserialize, Default)]
struct ZenEntry {
    #[serde(default)]
    url: String,
    #[serde(default)]
    title: String,
}

#[derive(Debug, Deserialize, Default)]
struct ZenPinnedInitialState {
    #[serde(default)]
    entry: Option<ZenEntry>,
    #[serde(default)]
    image: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct ZenTab {
    #[serde(default)]
    entries: Vec<ZenEntry>,
    #[serde(default)]
    index: usize,
    #[serde(default)]
    pinned: bool,
    #[serde(default, rename = "groupId")]
    group_id: Option<String>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default, rename = "zenWorkspace")]
    zen_workspace: Option<String>,
    #[serde(default, rename = "zenEssential")]
    zen_essential: bool,
    #[serde(default, rename = "zenIsEmpty")]
    zen_is_empty: bool,
    #[serde(default, rename = "zenIsGlance")]
    zen_is_glance: bool,
    #[serde(default, rename = "_zenPinnedInitialState")]
    pinned_initial: Option<ZenPinnedInitialState>,
    #[serde(default, rename = "_zenIsActiveTab")]
    is_active_tab: bool,
}

#[derive(Debug, Deserialize, Default)]
struct ZenFolder {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    collapsed: bool,
    #[serde(default, rename = "parentId")]
    parent_id: Option<String>,
    #[serde(default, rename = "splitViewGroup")]
    split_view_group: bool,
    #[serde(default, rename = "userIcon")]
    user_icon: String,
    #[serde(default, rename = "workspaceId")]
    workspace_id: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct ZenSpace {
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default, rename = "containerTabId")]
    container_tab_id: u32,
    #[serde(default)]
    theme: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize, Default)]
struct ContainersFile {
    #[serde(default)]
    identities: Vec<ContainerIdentity>,
}

#[derive(Debug, Deserialize, Default)]
struct ContainerIdentity {
    #[serde(default, rename = "userContextId")]
    user_context_id: u32,
    #[serde(default)]
    name: String,
}

fn zen_root_dir() -> Option<PathBuf> {
    if let Some(cfg) = dirs::config_dir() {
        let candidate = cfg.join("zen");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let candidate = PathBuf::from(appdata).join("zen");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

fn is_supported_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file://")
}

fn read_zen_session(profile_dir: &Path) -> Result<ZenSessionFile, String> {
    let session_path = profile_dir.join("zen-sessions.jsonlz4");
    if session_path.is_file() {
        let raw = fs::read(&session_path)
            .map_err(|e| format!("failed to read {}: {e}", session_path.display()))?;
        let json_bytes = decompress_mozlz4(&raw)?;
        return serde_json::from_slice::<ZenSessionFile>(&json_bytes)
            .map_err(|e| format!("failed to parse {}: {e}", session_path.display()));
    }

    let recovery_path = profile_dir
        .join("sessionstore-backups")
        .join("recovery.jsonlz4");
    if recovery_path.is_file() {
        let raw = fs::read(&recovery_path)
            .map_err(|e| format!("failed to read {}: {e}", recovery_path.display()))?;
        let json_bytes = decompress_mozlz4(&raw)?;
        let rec: ZenRecoveryFile = serde_json::from_slice(&json_bytes)
            .map_err(|e| format!("failed to parse {}: {e}", recovery_path.display()))?;
        let tabs = rec.windows.into_iter().flat_map(|w| w.tabs).collect();
        return Ok(ZenSessionFile {
            tabs,
            folders: Vec::new(),
            spaces: Vec::new(),
        });
    }

    Err(format!(
        "no zen-sessions.jsonlz4 or recovery.jsonlz4 found in {}",
        profile_dir.display()
    ))
}

fn read_zen_recovery_tabs(profile_dir: &Path) -> Vec<ZenTab> {
    let recovery_path = profile_dir
        .join("sessionstore-backups")
        .join("recovery.jsonlz4");
    let Ok(raw) = fs::read(recovery_path) else {
        return Vec::new();
    };
    let Ok(json_bytes) = decompress_mozlz4(&raw) else {
        return Vec::new();
    };
    let Ok(rec) = serde_json::from_slice::<ZenRecoveryFile>(&json_bytes) else {
        return Vec::new();
    };
    rec.windows.into_iter().flat_map(|w| w.tabs).collect()
}

/// Discovers local Zen Browser profiles containing workspace/session data (read-only).
pub fn discover_zen_profiles() -> Vec<ZenProfileInfo> {
    let Some(root) = zen_root_dir() else {
        return Vec::new();
    };

    let mut default_rel: Option<String> = None;
    let mut ini_entries: Vec<(String, PathBuf)> = Vec::new();

    if let Ok(ini) = fs::read_to_string(root.join("profiles.ini")) {
        let mut section = String::new();
        let mut cur_name: Option<String> = None;
        let mut cur_path: Option<String> = None;
        let mut cur_rel = true;

        let flush_profile = |sec: &str,
                             name: &mut Option<String>,
                             path: &mut Option<String>,
                             rel: &mut bool,
                             out: &mut Vec<(String, PathBuf)>| {
            if sec.starts_with("Profile")
                && let Some(p) = path.take()
            {
                let resolved = if *rel { root.join(&p) } else { PathBuf::from(&p) };
                let label = name
                    .take()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        resolved
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Zen Profile")
                            .to_owned()
                    });
                out.push((label, resolved));
            }
            *name = None;
            *path = None;
            *rel = true;
        };

        for raw_line in ini.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                flush_profile(
                    &section,
                    &mut cur_name,
                    &mut cur_path,
                    &mut cur_rel,
                    &mut ini_entries,
                );
                section = line[1..line.len() - 1].to_owned();
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            if section.starts_with("Install") && k == "Default" && default_rel.is_none() {
                default_rel = Some(v.to_owned());
            } else if section.starts_with("Profile") {
                match k {
                    "Name" => cur_name = Some(v.to_owned()),
                    "Path" => cur_path = Some(v.to_owned()),
                    "IsRelative" => cur_rel = v != "0",
                    _ => {}
                }
            }
        }
        flush_profile(
            &section,
            &mut cur_name,
            &mut cur_path,
            &mut cur_rel,
            &mut ini_entries,
        );
    }

    if let Ok(entries) = fs::read_dir(root.join("Profiles")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let label = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Zen Profile")
                    .to_owned();
                ini_entries.push((label, path));
            }
        }
    }

    let default_target = default_rel.map(|r| root.join(r));
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut out = Vec::new();

    for (name, path) in ini_entries {
        let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !path.is_dir() || !seen.insert(canon.clone()) {
            continue;
        }
        let has_session = path.join("zen-sessions.jsonlz4").is_file()
            || path
                .join("sessionstore-backups")
                .join("recovery.jsonlz4")
                .is_file();
        if !has_session {
            continue;
        }

        let summary = read_zen_session(&path).ok();
        let space_count = summary.as_ref().map(|s| s.spaces.len()).unwrap_or(0);
        let folder_count = summary
            .as_ref()
            .map(|s| s.folders.iter().filter(|f| !f.split_view_group).count())
            .unwrap_or(0);
        let essential_count = summary
            .as_ref()
            .map(|s| {
                s.tabs
                    .iter()
                    .filter(|t| !t.zen_is_empty && t.zen_essential)
                    .count()
            })
            .unwrap_or(0);
        let pinned_count = summary
            .as_ref()
            .map(|s| {
                s.tabs
                    .iter()
                    .filter(|t| !t.zen_is_empty && t.pinned && !t.zen_essential)
                    .count()
            })
            .unwrap_or(0);

        let info = ZenProfileInfo {
            name,
            path: path.clone(),
            space_count,
            folder_count,
            essential_count,
            pinned_count,
        };
        let is_default = default_target
            .as_ref()
            .and_then(|d| fs::canonicalize(d).ok())
            .is_some_and(|d| d == canon);
        if is_default {
            out.insert(0, info);
        } else {
            out.push(info);
        }
    }

    out
}

fn space_theme_from_zen(space: &ZenSpace, fallback_idx: usize) -> SpaceTheme {
    let presets = SpaceTheme::presets();
    let base = presets[fallback_idx % presets.len()].clone();

    let Some(theme_val) = &space.theme else {
        return base;
    };
    let Some(grad) = theme_val.get("gradientColors").and_then(|v| v.as_array()) else {
        return base;
    };
    for color_entry in grad {
        let rgb_arr = color_entry
            .get("c")
            .and_then(|v| v.as_array())
            .or_else(|| color_entry.as_array());
        if let Some(arr) = rgb_arr
            && arr.len() >= 3
            && let (Some(r), Some(g), Some(b)) =
                (arr[0].as_u64(), arr[1].as_u64(), arr[2].as_u64())
        {
            let r = r.min(255) as u32;
            let g = g.min(255) as u32;
            let b = b.min(255) as u32;
            let accent = (r << 16) | (g << 8) | b;
            let scale = |c: u32, num: u32, min_c: u32| -> u32 {
                ((c * num) / 100).max(min_c).min(255)
            };
            let rgb = |rn: u32, gn: u32, bn: u32| (rn << 16) | (gn << 8) | bn;
            let frame_bg = rgb(scale(r, 14, 10), scale(g, 14, 12), scale(b, 14, 16));
            let sidebar_bg = rgb(scale(r, 18, 15), scale(g, 18, 17), scale(b, 18, 22));
            let surface_bg = rgb(scale(r, 25, 22), scale(g, 25, 25), scale(b, 25, 32));
            let border = rgb(scale(r, 38, 36), scale(g, 38, 40), scale(b, 38, 52));
            return SpaceTheme {
                name: format!("Zen {}", space.name),
                frame_bg,
                sidebar_bg,
                surface_bg,
                accent,
                text_primary: base.text_primary,
                text_muted: base.text_muted,
                border,
            };
        }
    }
    base
}

fn resolve_zen_tab_info(tab: &ZenTab) -> Option<(String, String, Option<String>)> {
    if tab.zen_is_empty || tab.zen_is_glance {
        return None;
    }

    let current_entry = if !tab.entries.is_empty() {
        let idx = tab
            .index
            .saturating_sub(1)
            .min(tab.entries.len().saturating_sub(1));
        Some(&tab.entries[idx])
    } else {
        None
    };

    let init_entry = tab.pinned_initial.as_ref().and_then(|s| s.entry.as_ref());

    let url = current_entry
        .map(|e| e.url.trim())
        .filter(|u| is_supported_url(u))
        .or_else(|| {
            tab.entries
                .iter()
                .rev()
                .map(|e| e.url.trim())
                .find(|u| is_supported_url(u))
        })
        .or_else(|| {
            init_entry
                .map(|e| e.url.trim())
                .filter(|u| is_supported_url(u))
        })?
        .to_owned();

    let title = current_entry
        .map(|e| e.title.trim())
        .filter(|t| !t.is_empty())
        .or_else(|| {
            init_entry
                .map(|e| e.title.trim())
                .filter(|t| !t.is_empty())
        })
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| display_host(&url));

    let origin_url = if tab.pinned || tab.zen_essential {
        Some(
            init_entry
                .map(|e| e.url.trim())
                .filter(|u| is_supported_url(u))
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| url.clone()),
        )
    } else {
        None
    };

    Some((url, title, origin_url))
}

fn extract_tab_icon(
    tab: &ZenTab,
    url: &str,
    seen_hosts: &mut HashSet<String>,
    icons: &mut Vec<(String, ImportedIconFormat, Vec<u8>)>,
) {
    let Some(host) = normalize_favicon_host(url) else {
        return;
    };
    if seen_hosts.contains(&host) {
        return;
    }
    let candidates = [
        tab.image.as_deref(),
        tab.pinned_initial.as_ref().and_then(|s| s.image.as_deref()),
    ];
    for uri in candidates.into_iter().flatten() {
        if let Some((fmt, bytes)) = decode_data_uri_icon(uri) {
            seen_hosts.insert(host.clone());
            icons.push((host, fmt, bytes));
            return;
        }
    }
}

fn normalize_dedup_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn build_folder_tree(
    zen_id: &str,
    folders: &HashMap<String, (&ZenFolder, FolderId)>,
    children_map: &HashMap<String, Vec<String>>,
    folder_tabs: &mut HashMap<String, Vec<TabId>>,
    visited: &mut HashSet<String>,
) -> Option<SidebarNode> {
    if !visited.insert(zen_id.to_owned()) {
        return None;
    }
    let &(zf, folder_id) = folders.get(zen_id)?;
    let mut children = Vec::new();
    if let Some(sub_ids) = children_map.get(zen_id) {
        for sub_id in sub_ids {
            if let Some(node) =
                build_folder_tree(sub_id, folders, children_map, folder_tabs, visited)
            {
                children.push(node);
            }
        }
    }
    if let Some(tabs) = folder_tabs.remove(zen_id) {
        for tab_id in tabs {
            children.push(SidebarNode::Tab { tab_id });
        }
    }
    let icon = if zf.user_icon.trim().is_empty() {
        "📁".to_owned()
    } else {
        zf.user_icon.trim().to_owned()
    };
    let name = if zf.name.trim().is_empty() {
        "Folder".to_owned()
    } else {
        zf.name.trim().to_owned()
    };
    Some(SidebarNode::Folder {
        id: folder_id,
        name,
        icon,
        collapsed: zf.collapsed,
        children,
    })
}

/// Imports Spaces, nested Folders, Essentials (Favorites), Pinned Tabs, open tabs, and icons
/// from a Zen Browser profile into `target`. Read-only on Zen's directory.
pub fn import_zen_profile(
    profile_dir: &Path,
    target: &mut BrowserData,
) -> Result<ZenImportResult, String> {
    let session = read_zen_session(profile_dir)?;
    let recovery_tabs = read_zen_recovery_tabs(profile_dir);

    let containers_map: HashMap<u32, String> = fs::read_to_string(profile_dir.join("containers.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<ContainersFile>(&s).ok())
        .map(|cf| {
            cf.identities
                .into_iter()
                .filter(|id| id.user_context_id > 0 && !id.name.trim().is_empty())
                .map(|id| (id.user_context_id, id.name))
                .collect()
        })
        .unwrap_or_default();

    let default_profile_id = target.active_profile().id;
    let mut container_profiles: HashMap<u32, ProfileId> = HashMap::new();
    for (&ctx_id, cname) in &containers_map {
        if let Some(existing) = target
            .profiles
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(cname))
        {
            container_profiles.insert(ctx_id, existing.id);
        } else {
            let pid = ProfileId::new();
            target.profiles.push(Profile {
                id: pid,
                name: format!("Zen: {cname}"),
                webview_profile: format!("ZenContainer{ctx_id}"),
                incognito: false,
                search_engine: target.active_profile().search_engine.clone(),
                adblock_enabled: true,
                auto_archive_hours: target.active_profile().auto_archive_hours,
            });
            container_profiles.insert(ctx_id, pid);
        }
    }

    let mut existing_space_names: HashSet<String> =
        target.spaces.iter().map(|s| s.name.clone()).collect();
    let mut zen_space_map: HashMap<String, SpaceId> = HashMap::new();
    let mut space_order: Vec<SpaceId> = Vec::new();
    let mut space_profile_map: HashMap<SpaceId, ProfileId> = HashMap::new();

    if session.spaces.is_empty() {
        let base_name = if existing_space_names.contains("Zen") {
            "Zen Imported".to_owned()
        } else {
            "Zen".to_owned()
        };
        let sid = SpaceId::new();
        target.spaces.push(Space {
            id: sid,
            name: base_name,
            icon: "✦".to_owned(),
            profile_id: default_profile_id,
            theme: SpaceTheme::presets()[0].clone(),
            pinned: Vec::new(),
            today: Vec::new(),
            active_tab: None,
            split: None,
        });
        space_order.push(sid);
        space_profile_map.insert(sid, default_profile_id);
    } else {
        for (idx, zs) in session.spaces.iter().enumerate() {
            let raw_name = if zs.name.trim().is_empty() {
                format!("Zen Space {}", idx + 1)
            } else {
                zs.name.trim().to_owned()
            };
            let name = if existing_space_names.contains(&raw_name) {
                format!("{raw_name} (Zen)")
            } else {
                raw_name
            };
            existing_space_names.insert(name.clone());

            let pid = if zs.container_tab_id > 0 {
                container_profiles
                    .get(&zs.container_tab_id)
                    .copied()
                    .unwrap_or(default_profile_id)
            } else {
                default_profile_id
            };
            let sid = SpaceId::new();
            let icon = zs
                .icon
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("✦")
                .to_owned();
            target.spaces.push(Space {
                id: sid,
                name,
                icon,
                profile_id: pid,
                theme: space_theme_from_zen(zs, idx),
                pinned: Vec::new(),
                today: Vec::new(),
                active_tab: None,
                split: None,
            });
            zen_space_map.insert(zs.uuid.clone(), sid);
            space_order.push(sid);
            space_profile_map.insert(sid, pid);
        }
    }

    let first_space_id = space_order[0];
    let resolve_space_id = |ws: Option<&str>| -> SpaceId {
        ws.and_then(|u| zen_space_map.get(u).copied())
            .unwrap_or(first_space_id)
    };

    // Map folders (excluding temporary splitViewGroup containers)
    let mut folder_lookup: HashMap<String, (&ZenFolder, FolderId)> = HashMap::new();
    let mut root_folders_by_space: HashMap<SpaceId, Vec<String>> = HashMap::new();
    let mut folder_children: HashMap<String, Vec<String>> = HashMap::new();

    for zf in &session.folders {
        if zf.split_view_group || zf.id.is_empty() {
            continue;
        }
        folder_lookup.insert(zf.id.clone(), (zf, FolderId::new()));
    }
    let folders_imported = folder_lookup.len();

    for zf in &session.folders {
        if !folder_lookup.contains_key(&zf.id) {
            continue;
        }
        if let Some(pid) = zf.parent_id.as_deref().filter(|p| folder_lookup.contains_key(*p)) {
            folder_children
                .entry(pid.to_owned())
                .or_default()
                .push(zf.id.clone());
        } else {
            let sid = resolve_space_id(zf.workspace_id.as_deref());
            root_folders_by_space
                .entry(sid)
                .or_default()
                .push(zf.id.clone());
        }
    }

    let mut folder_tabs: HashMap<String, Vec<TabId>> = HashMap::new();
    let mut root_pinned_by_space: HashMap<SpaceId, Vec<TabId>> = HashMap::new();
    let mut seen_favs: HashSet<(ProfileId, String)> = target
        .favorites
        .iter()
        .filter_map(|f| {
            target
                .tabs
                .get(&f.tab_id)
                .map(|t| (f.profile_id, normalize_dedup_url(&t.url)))
        })
        .collect();
    let mut seen_pinned_or_today: HashSet<(SpaceId, String)> = HashSet::new();

    let mut favorites_imported = 0usize;
    let mut pinned_tabs_imported = 0usize;
    let mut today_tabs_imported = 0usize;
    let mut first_active_tab: Option<(SpaceId, TabId)> = None;
    let mut icons = Vec::new();
    let mut seen_icon_hosts: HashSet<String> = HashSet::new();

    for ztab in &session.tabs {
        let Some((url, title, origin_url)) = resolve_zen_tab_info(ztab) else {
            continue;
        };
        let sid = resolve_space_id(ztab.zen_workspace.as_deref());
        let pid = space_profile_map
            .get(&sid)
            .copied()
            .unwrap_or(default_profile_id);

        extract_tab_icon(ztab, &url, &mut seen_icon_hosts, &mut icons);
        let dedup_url = normalize_dedup_url(&url);

        if ztab.zen_essential {
            if !seen_favs.insert((pid, dedup_url)) {
                continue;
            }
            let mut tab = Tab::new(pid, url, title);
            tab.pinned_url = origin_url;
            let tid = tab.id;
            target.tabs.insert(tid, tab);
            target.favorites.push(Favorite {
                tab_id: tid,
                profile_id: pid,
            });
            favorites_imported += 1;
            if ztab.is_active_tab && first_active_tab.is_none() {
                first_active_tab = Some((sid, tid));
            }
            continue;
        }

        if ztab.pinned {
            seen_pinned_or_today.insert((sid, dedup_url));
            let mut tab = Tab::new(pid, url, title);
            tab.pinned_url = origin_url;
            let tid = tab.id;
            target.tabs.insert(tid, tab);
            if let Some(gid) = ztab.group_id.as_deref().filter(|g| folder_lookup.contains_key(*g))
            {
                folder_tabs.entry(gid.to_owned()).or_default().push(tid);
            } else {
                root_pinned_by_space.entry(sid).or_default().push(tid);
            }
            pinned_tabs_imported += 1;
            if ztab.is_active_tab && first_active_tab.is_none() {
                first_active_tab = Some((sid, tid));
            }
            continue;
        }

        // Unpinned open tab in zen-sessions
        if seen_pinned_or_today.insert((sid, dedup_url)) {
            let tab = Tab::new(pid, url, title);
            let tid = tab.id;
            target.tabs.insert(tid, tab);
            if let Some(sp) = target.spaces.iter_mut().find(|s| s.id == sid) {
                sp.today.push(tid);
            }
            today_tabs_imported += 1;
            if ztab.is_active_tab && first_active_tab.is_none() {
                first_active_tab = Some((sid, tid));
            }
        }
    }

    // Also pull any unpinned open tabs recorded in recovery.jsonlz4.
    for rtab in &recovery_tabs {
        if rtab.pinned || rtab.zen_essential || rtab.zen_is_empty || rtab.zen_is_glance {
            continue;
        }
        let Some((url, title, _)) = resolve_zen_tab_info(rtab) else {
            continue;
        };
        let sid = resolve_space_id(rtab.zen_workspace.as_deref());
        let pid = space_profile_map
            .get(&sid)
            .copied()
            .unwrap_or(default_profile_id);
        extract_tab_icon(rtab, &url, &mut seen_icon_hosts, &mut icons);
        if seen_pinned_or_today.insert((sid, normalize_dedup_url(&url))) {
            let tab = Tab::new(pid, url, title);
            let tid = tab.id;
            target.tabs.insert(tid, tab);
            if let Some(sp) = target.spaces.iter_mut().find(|s| s.id == sid) {
                sp.today.push(tid);
            }
            today_tabs_imported += 1;
        }
    }

    // Materialize Folder trees and root Pinned tabs on each imported Space.
    let mut visited_folders = HashSet::new();
    for sid in &space_order {
        let Some(sp) = target.spaces.iter_mut().find(|s| s.id == *sid) else {
            continue;
        };
        if let Some(root_fids) = root_folders_by_space.get(sid) {
            for zfid in root_fids {
                if let Some(node) = build_folder_tree(
                    zfid,
                    &folder_lookup,
                    &folder_children,
                    &mut folder_tabs,
                    &mut visited_folders,
                ) {
                    sp.pinned.push(node);
                }
            }
        }
        if let Some(root_tabs) = root_pinned_by_space.get(sid) {
            for &tid in root_tabs {
                sp.pinned.push(SidebarNode::Tab { tab_id: tid });
            }
        }
        if sp.active_tab.is_none() {
            let mut fallback = sp.today.first().copied();
            if fallback.is_none() {
                let mut pinned = Vec::new();
                sp.collect_pinned_tab_ids(&mut pinned);
                fallback = pinned.first().copied();
            }
            if fallback.is_none() {
                fallback = target
                    .favorites
                    .iter()
                    .find(|f| f.profile_id == sp.profile_id)
                    .map(|f| f.tab_id);
            }
            sp.active_tab = fallback;
        }
    }

    target.active_space_id = first_space_id;
    if let Some((active_sid, active_tid)) = first_active_tab
        && let Some(sp) = target.spaces.iter_mut().find(|s| s.id == active_sid)
    {
        sp.active_tab = Some(active_tid);
        target.active_space_id = active_sid;
    }

    let profile_name = profile_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Zen Profile")
        .to_owned();

    Ok(ZenImportResult {
        profile_name,
        spaces_imported: space_order.len(),
        folders_imported,
        favorites_imported,
        pinned_tabs_imported,
        today_tabs_imported,
        icons,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_mozlz4_literals_only(payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + payload.len() + 8);
        out.extend_from_slice(b"mozLz40\0");
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        let len = payload.len();
        if len < 15 {
            out.push((len as u8) << 4);
        } else {
            out.push(0xf0);
            let mut rem = len - 15;
            while rem >= 255 {
                out.push(255);
                rem -= 255;
            }
            out.push(rem as u8);
        }
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn mozlz4_decompress_roundtrip_and_errors() {
        let sample = br#"{"spaces":[{"uuid":"{abc}","name":"Work"}]}"#;
        let encoded = make_mozlz4_literals_only(sample);
        let decoded = decompress_mozlz4(&encoded).expect("valid mozlz4");
        assert_eq!(decoded, sample);

        assert!(decompress_mozlz4(b"notlz4").is_err());
        assert!(decompress_mozlz4(b"BADMAGIC\x01\x00\x00\x00\x10a").is_err());
    }

    #[test]
    fn decode_data_uri_icons_png_svg_and_ico() {
        // Minimal valid 8-byte PNG signature
        let png_uri = "data:image/png;base64,iVBORw0KGgo=";
        let (fmt, bytes) = decode_data_uri_icon(png_uri).expect("png icon");
        assert_eq!(fmt, ImportedIconFormat::Png);
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");

        // SVG
        let svg_uri = "data:image/svg+xml;base64,PHN2ZyB2aWV3Qm94PSIwIDAgMTYgMTYiPjwvc3ZnPg==";
        let (fmt2, bytes2) = decode_data_uri_icon(svg_uri).expect("svg icon");
        assert_eq!(fmt2, ImportedIconFormat::Svg);
        assert!(std::str::from_utf8(&bytes2).unwrap().contains("<svg"));

        // ICO wrapping PNG
        let ico_uri = "data:image/x-icon;base64,AAABAAEAEBAAAAEAIAAIAAAADAAAAA+JUE5HDQoaCgAAAA==";
        // Let's craft exact ICO directory with PNG bytes
        let fake_png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x00IEND";
        let mut ico = vec![0u8, 0, 1, 0, 1, 0];
        ico.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&(fake_png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&(22u32).to_le_bytes());
        ico.extend_from_slice(fake_png);
        assert!(extract_png_from_ico(&ico).is_some());
        let _ = ico_uri;
    }

    #[test]
    fn import_zen_profile_preserves_spaces_folders_essentials_pins_and_icons() {
        let dir = std::env::temp_dir().join(format!("arc_gpui_zen_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let json_payload = r#"{
            "spaces": [
                {"uuid": "{ws-1}", "name": "Studio", "theme": {"gradientColors": [{"c": [90, 140, 255]}]}}
            ],
            "folders": [
                {"id": "f-root", "name": "Docs", "collapsed": false, "parentId": null, "splitViewGroup": false, "userIcon": "📚", "workspaceId": "{ws-1}"},
                {"id": "f-sub", "name": "Rust", "collapsed": true, "parentId": "f-root", "splitViewGroup": false, "userIcon": "", "workspaceId": "{ws-1}"},
                {"id": "f-split", "name": "Temp", "collapsed": false, "parentId": null, "splitViewGroup": true, "userIcon": "", "workspaceId": "{ws-1}"}
            ],
            "tabs": [
                {
                    "entries": [{"url": "https://linear.app", "title": "Linear"}],
                    "index": 1,
                    "pinned": true,
                    "zenEssential": true,
                    "zenWorkspace": "{ws-1}",
                    "image": "data:image/png;base64,iVBORw0KGgo=",
                    "_zenPinnedInitialState": {"entry": {"url": "https://linear.app", "title": "Linear"}}
                },
                {
                    "entries": [{"url": "https://docs.rs/gpui", "title": "gpui docs"}],
                    "index": 1,
                    "pinned": true,
                    "groupId": "f-sub",
                    "zenWorkspace": "{ws-1}",
                    "image": "data:image/svg+xml;base64,PHN2Zy8+",
                    "_zenPinnedInitialState": {"entry": {"url": "https://docs.rs", "title": "docs.rs"}}
                },
                {
                    "entries": [{"url": "about:blank", "title": "Empty"}],
                    "index": 1,
                    "pinned": true,
                    "zenIsEmpty": true,
                    "zenWorkspace": "{ws-1}"
                }
            ]
        }"#;

        fs::write(
            dir.join("zen-sessions.jsonlz4"),
            make_mozlz4_literals_only(json_payload.as_bytes()),
        )
        .unwrap();

        let mut data = BrowserData::default_workspace();
        let res = import_zen_profile(&dir, &mut data).expect("zen import");
        assert_eq!(res.spaces_imported, 1);
        assert_eq!(res.folders_imported, 2);
        assert_eq!(res.favorites_imported, 1);
        assert_eq!(res.pinned_tabs_imported, 1);
        assert_eq!(res.icons.len(), 2);

        let sp = data.spaces.iter().find(|s| s.name == "Studio").expect("Studio space");
        assert_eq!(sp.pinned.len(), 1);
        match &sp.pinned[0] {
            SidebarNode::Folder { name, children, .. } => {
                assert_eq!(name, "Docs");
                assert_eq!(children.len(), 1);
                match &children[0] {
                    SidebarNode::Folder { name, collapsed, children, .. } => {
                        assert_eq!(name, "Rust");
                        assert!(*collapsed);
                        assert_eq!(children.len(), 1);
                    }
                    _ => panic!("expected subfolder"),
                }
            }
            _ => panic!("expected root folder"),
        }

        let res2 = import_zen_profile(&dir, &mut data).expect("second import");
        assert_eq!(res2.favorites_imported, 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discover_and_dry_run_local_zen_profile_if_present() {
        let profiles = discover_zen_profiles();
        if profiles.is_empty() {
            return;
        }
        let mut data = BrowserData::default_workspace();
        let res = import_zen_profile(&profiles[0].path, &mut data).expect("local zen import");
        assert!(res.spaces_imported >= 1);
        assert!(
            res.favorites_imported + res.pinned_tabs_imported + res.today_tabs_imported >= 1
        );
        eprintln!(
            "ZEN_LOCAL_DRY_RUN profiles={} spaces={} folders={} favs={} pinned={} today={} icons={}",
            profiles.len(),
            res.spaces_imported,
            res.folders_imported,
            res.favorites_imported,
            res.pinned_tabs_imported,
            res.today_tabs_imported,
            res.icons.len(),
        );
    }
}
