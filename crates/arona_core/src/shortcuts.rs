//! Rebindable keyboard shortcut table shared by the CEF key handler and the GPUI window.
//!
//! Chords are canonical strings: modifiers in `Ctrl`, `Alt`, `Shift` order, then one key name
//! (`Ctrl+Shift+T`, `Alt+Left`, `F12`). Escape is not in the table and stays fixed.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, RwLock};

/// `(id, label, default chord)` for every rebindable shortcut.
pub const BINDINGS: &[(&str, &str, &str)] = &[
    ("command_bar", "Command Bar / New Tab", "Ctrl+T"),
    ("edit_url", "Edit Address / URL", "Ctrl+L"),
    ("close_tab", "Close Tab", "Ctrl+W"),
    ("duplicate_tab", "Duplicate Active Tab", "Ctrl+Shift+D"),
    ("reopen_closed_tab", "Reopen Closed Tab", "Ctrl+Shift+T"),
    ("next_tab", "Next Tab (MRU)", "Ctrl+Tab"),
    ("prev_tab", "Previous Tab (MRU)", "Ctrl+Shift+Tab"),
    ("go_back", "Back", "Alt+Left"),
    ("go_forward", "Forward", "Alt+Right"),
    ("reload", "Reload Page", "Ctrl+R"),
    ("copy_url", "Copy Active URL", "Ctrl+Shift+C"),
    ("new_window", "New Window", "Ctrl+N"),
    ("open_little_arc", "Mini Window", "Ctrl+Alt+N"),
    ("expand_peek", "Expand Peek to Tab", "Ctrl+O"),
    ("toggle_sidebar", "Toggle Sidebar", "Ctrl+S"),
    ("filter_sidebar_tabs", "Filter Sidebar Tabs", "Ctrl+Shift+A"),
    ("move_tab_up", "Move Active Tab Up", "Ctrl+Shift+Up"),
    ("move_tab_down", "Move Active Tab Down", "Ctrl+Shift+Down"),
    ("jump_to_audio_tab", "Jump to Playing Audio Tab", "Alt+A"),
    ("toggle_top_bar", "Toggle Single / Multiple Toolbars", "Ctrl+Shift+B"),
    ("toggle_single_collapsed", "Toggle Single / Collapsed Sidebar", "Alt+Shift+B"),
    ("toggle_multiple_collapsed", "Toggle Multiple / Collapsed Sidebar", "Ctrl+Alt+Shift+B"),
    ("cycle_toolbar_layout", "Cycle Toolbar Layout (Single / Multiple / Collapsed)", "Ctrl+Alt+B"),
    ("toggle_split_view", "Toggle Split View", "Ctrl+\\"),
    ("prev_space", "Previous Space", "Ctrl+Shift+Left"),
    ("next_space", "Next Space", "Ctrl+Shift+Right"),
    ("open_settings", "Open Settings", "Ctrl+,"),
    ("open_downloads", "Open Downloads", "Ctrl+J"),
    ("open_history", "Open History", "Ctrl+H"),
    ("find_in_page", "Find in Page", "Ctrl+F"),
    ("toggle_boost_studio", "Boost Studio", "Ctrl+B"),
    ("toggle_reader_mode", "Toggle Reader Mode", "Alt+R"),
    ("toggle_pip", "Picture-in-Picture", "Alt+P"),
    ("capture_screenshot", "Capture Screenshot", "Ctrl+Shift+S"),
    ("autofill_password", "Autofill Password", "Ctrl+Shift+L"),
    ("zoom_in", "Zoom In", "Ctrl+="),
    ("zoom_out", "Zoom Out", "Ctrl+-"),
    ("zoom_reset", "Reset Zoom", "Ctrl+0"),
    ("print", "Print", "Ctrl+P"),
    ("toggle_fullscreen", "Toggle Fullscreen", "F11"),
    ("devtools", "Developer Tools", "F12"),
    ("reset_appearance", "Reset Appearance to Defaults", "Ctrl+Alt+Shift+0"),
    ("switch_favorite_1", "Switch to Favorite 1", "Ctrl+1"),
    ("switch_favorite_2", "Switch to Favorite 2", "Ctrl+2"),
    ("switch_favorite_3", "Switch to Favorite 3", "Ctrl+3"),
    ("switch_favorite_4", "Switch to Favorite 4", "Ctrl+4"),
    ("switch_favorite_5", "Switch to Favorite 5", "Ctrl+5"),
    ("switch_favorite_6", "Switch to Favorite 6", "Ctrl+6"),
    ("switch_favorite_7", "Switch to Favorite 7", "Ctrl+7"),
    ("switch_favorite_8", "Switch to Favorite 8", "Ctrl+8"),
    ("switch_favorite_9", "Switch to Favorite 9", "Ctrl+9"),
];

// Process-wide copy of `BrowserData::shortcut_overrides`, read from the CEF UI thread too.
static OVERRIDES: LazyLock<RwLock<HashMap<String, String>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Replaces the active overrides (call on load and whenever the user rebinds).
pub fn set_overrides(overrides: &HashMap<String, String>) {
    if let Ok(mut guard) = OVERRIDES.write() {
        *guard = overrides.clone();
    }
}

/// Current chord for the shortcut whose default is `default_chord` (labels in menus and the
/// Command Bar). Unknown chords are returned unchanged.
pub fn current_chord(default_chord: &str) -> String {
    BINDINGS
        .iter()
        .find(|(_, _, d)| *d == default_chord)
        .and_then(|(id, _, _)| OVERRIDES.read().ok()?.get(*id).cloned())
        .unwrap_or_else(|| default_chord.to_owned())
}

/// Effective chord for `id` given `overrides`.
pub fn binding_for(id: &str, overrides: &HashMap<String, String>) -> String {
    overrides.get(id).cloned().unwrap_or_else(|| {
        BINDINGS
            .iter()
            .find(|(bid, _, _)| *bid == id)
            .map(|(_, _, d)| (*d).to_owned())
            .unwrap_or_default()
    })
}

/// Builds a canonical chord string from modifier flags and a canonical key name.
pub fn chord(ctrl: bool, alt: bool, shift: bool, key: &str) -> String {
    let mut out = String::new();
    for (on, name) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(key);
    out
}

/// Shortcut id bound to `chord` under the active overrides.
pub fn lookup(chord: &str) -> Option<&'static str> {
    let guard = OVERRIDES.read().ok()?;
    lookup_in(chord, &guard)
}

fn lookup_in(chord: &str, overrides: &HashMap<String, String>) -> Option<&'static str> {
    BINDINGS
        .iter()
        .find(|(id, _, default)| {
            overrides.get(*id).map(String::as_str).unwrap_or(default) == chord
        })
        .map(|(id, _, _)| *id)
}

/// Ids whose effective chord is shared with another id.
pub fn conflicting_ids(overrides: &HashMap<String, String>) -> HashSet<&'static str> {
    let mut seen: HashMap<&str, &'static str> = HashMap::new();
    let mut out = HashSet::new();
    for (id, _, default) in BINDINGS {
        let chord = overrides.get(*id).map(String::as_str).unwrap_or(default);
        if let Some(other) = seen.insert(chord, id) {
            out.insert(other);
            out.insert(*id);
        }
    }
    out
}

/// A chord needs Ctrl or Alt, or must be a function key, so plain typing is never swallowed.
pub fn is_bindable(chord: &str) -> bool {
    let key = chord.rsplit('+').next().unwrap_or("");
    let is_fn_key = key.len() > 1 && key.starts_with('F') && key[1..].parse::<u8>().is_ok();
    !key.is_empty() && (chord.contains("Ctrl+") || chord.contains("Alt+") || is_fn_key)
}

/// Splits a chord into `(ctrl, alt, shift, virtual-key code)` for `RegisterHotKey`.
pub fn chord_to_vk(chord: &str) -> Option<(bool, bool, bool, u16)> {
    let mut rest = chord;
    let mut take = |name: &str| rest.strip_prefix(name).map(|r| rest = r).is_some();
    let (ctrl, alt, shift) = (take("Ctrl+"), take("Alt+"), take("Shift+"));
    let vk = (1..=0xFEu16).find(|&vk| key_name_from_vk(vk).as_deref() == Some(rest))?;
    Some((ctrl, alt, shift, vk))
}

/// Canonical key name for a Win32 virtual-key code.
pub fn key_name_from_vk(vk: u16) -> Option<String> {
    let name = match vk {
        0x30..=0x39 | 0x41..=0x5A => return Some((vk as u8 as char).to_string()),
        0x70..=0x87 => return Some(format!("F{}", vk - 0x6F)),
        0x09 => "Tab",
        0x0D => "Enter",
        0x20 => "Space",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2E => "Delete",
        0xBA => ";",
        0xBB => "=",
        0xBC => ",",
        0xBD => "-",
        0xBE => ".",
        0xBF => "/",
        0xC0 => "`",
        0xDB => "[",
        0xDC => "\\",
        0xDD => "]",
        0xDE => "'",
        _ => return None,
    };
    Some(name.to_owned())
}

/// Canonical key name for a GPUI `Keystroke::key` string (`"t"`, `"left"`, `"f12"`).
pub fn key_name_from_gpui(key: &str) -> Option<String> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.clone().next()) {
        return Some(if c == '+' { "=".to_owned() } else { c.to_ascii_uppercase().to_string() });
    }
    let name = match key {
        "tab" => "Tab",
        "enter" => "Enter",
        "space" => "Space",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "end" => "End",
        "home" => "Home",
        "left" => "Left",
        "up" => "Up",
        "right" => "Right",
        "down" => "Down",
        "delete" => "Delete",
        k if k.starts_with('f') && k[1..].parse::<u8>().is_ok() => {
            return Some(k.to_ascii_uppercase());
        }
        _ => return None,
    };
    Some(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_respects_overrides_and_detects_conflicts() {
        let mut ov = HashMap::new();
        assert_eq!(lookup_in("Ctrl+T", &ov), Some("command_bar"));
        assert_eq!(chord(true, false, true, &key_name_from_vk(0x54).unwrap()), "Ctrl+Shift+T");
        assert_eq!(key_name_from_gpui("f12").as_deref(), Some("F12"));
        assert_eq!(key_name_from_vk(0xDC).as_deref(), Some("\\"));

        ov.insert("command_bar".to_owned(), "Ctrl+K".to_owned());
        assert_eq!(lookup_in("Ctrl+K", &ov), Some("command_bar"));
        assert_eq!(lookup_in("Ctrl+T", &ov), None);
        assert!(conflicting_ids(&ov).is_empty());

        ov.insert("reload".to_owned(), "Ctrl+K".to_owned());
        let c = conflicting_ids(&ov);
        assert!(c.contains("command_bar") && c.contains("reload"));

        assert!(is_bindable("F5") && is_bindable("Alt+X") && !is_bindable("Shift+X") && !is_bindable("K"));
    }

    #[test]
    fn chords_map_to_virtual_keys() {
        assert_eq!(chord_to_vk("Ctrl+Alt+N"), Some((true, true, false, 0x4E)));
        assert_eq!(chord_to_vk("F12"), Some((false, false, false, 0x7B)));
        assert_eq!(chord_to_vk("Ctrl+Nope"), None);
    }
}
