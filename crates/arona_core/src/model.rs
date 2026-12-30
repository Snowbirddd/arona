//! Core browser domain model: Profiles, Spaces, Favorites, Pinned Folders,
//! Today Tabs, Split View, Boosts, Userscripts, and History.

use std::collections::{HashMap, HashSet};
use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::adblock::AdblockEngine;
use crate::boosts::host_matches_pattern;
use crate::extensions::InstalledExtension;
use crate::url_util::display_host;

macro_rules! define_id {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

define_id!(ProfileId);
define_id!(SpaceId);
define_id!(TabId);
define_id!(FolderId);
define_id!(BoostId);
define_id!(UserscriptId);

pub type EaselId = Uuid;
pub type EaselCardId = Uuid;
pub type AirTrafficRuleId = Uuid;

const fn default_card_color() -> u32 {
    0x15171C
}

const fn default_true() -> bool {
    true
}

const fn default_live_folder_refresh() -> u32 {
    30
}

/// Visual card kind placed inside an Easel board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EaselCardKind {
    #[default]
    Text,
    Link,
    Image,
}

/// Individual card item on an Easel board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EaselCard {
    pub id: EaselCardId,
    pub kind: EaselCardKind,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub image_path: Option<String>,
    #[serde(default = "default_card_color")]
    pub color_hex: u32,
    pub created_at: DateTime<Utc>,
}

/// Freeform visual board / moodboard stored locally in workspace state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EaselBoard {
    pub id: EaselId,
    pub title: String,
    #[serde(default)]
    pub cards: Vec<EaselCard>,
    pub updated_at: DateTime<Utc>,
}

/// Air Traffic Control rule routing matching URLs into a target Space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AirTrafficRule {
    pub id: AirTrafficRuleId,
    pub pattern: String,
    pub target_space_id: SpaceId,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Feed subscription attached to a Pinned folder to sync live items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveFolderFeed {
    pub folder_id: FolderId,
    pub feed_url: String,
    #[serde(default = "default_live_folder_refresh")]
    pub refresh_minutes: u32,
    #[serde(default)]
    pub last_synced_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// Per-origin browser permission categories surfaced in Site Info.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SitePermissionKind {
    Camera,
    Microphone,
    Notifications,
    Geolocation,
    Clipboard,
    AutoPip,
}

impl SitePermissionKind {
    pub const ALL: &'static [Self] = &[
        Self::Camera,
        Self::Microphone,
        Self::Notifications,
        Self::Geolocation,
        Self::Clipboard,
        Self::AutoPip,
    ];

    pub fn all() -> &'static [Self] {
        Self::ALL
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => "Camera",
            Self::Microphone => "Microphone",
            Self::Notifications => "Notifications",
            Self::Geolocation => "Location",
            Self::Clipboard => "Clipboard",
            Self::AutoPip => "Auto Picture-in-Picture",
        }
    }
}

/// Decision state for a site permission category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PermissionDecision {
    #[default]
    Ask,
    Allow,
    Block,
}

impl PermissionDecision {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::Allow => "Allow",
            Self::Block => "Block",
        }
    }
}

/// Search engine configured per Profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SearchEngine {
    #[default]
    DuckDuckGo,
    Brave,
    Kagi,
    Google,
    Startpage,
    Custom(String),
}

impl SearchEngine {
    pub fn presets() -> Vec<Self> {
        vec![
            Self::DuckDuckGo,
            Self::Brave,
            Self::Kagi,
            Self::Google,
            Self::Startpage,
        ]
    }

    pub fn label(&self) -> &str {
        match self {
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Brave => "Brave Search",
            Self::Kagi => "Kagi",
            Self::Google => "Google",
            Self::Startpage => "Startpage",
            Self::Custom(_) => "Custom",
        }
    }

    pub fn search_url(&self, query: &str) -> String {
        let encoded = crate::url_util::percent_encode_query(query);
        match self {
            Self::DuckDuckGo => format!("https://duckduckgo.com/?q={encoded}"),
            Self::Brave => format!("https://search.brave.com/search?q={encoded}"),
            Self::Kagi => format!("https://kagi.com/search?q={encoded}"),
            Self::Google => format!("https://www.google.com/search?q={encoded}"),
            Self::Startpage => format!("https://www.startpage.com/do/search?q={encoded}"),
            Self::Custom(tmpl) => {
                if tmpl.contains("{query}") {
                    tmpl.replace("{query}", &encoded)
                } else {
                    format!("{tmpl}{encoded}")
                }
            }
        }
    }
}

/// Isolated browsing profile with its own WebView2 profile store and cookies.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    pub webview_profile: String,
    pub incognito: bool,
    pub search_engine: SearchEngine,
    pub adblock_enabled: bool,
    /// Unused. Kept because older versions refuse saved or synced data without it.
    pub auto_archive_hours: u32,
}

/// Space color palette (animated smoothly via `ColorSpring` on Space switch).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceTheme {
    pub name: String,
    pub frame_bg: u32,
    pub sidebar_bg: u32,
    pub surface_bg: u32,
    pub accent: u32,
    pub text_primary: u32,
    pub text_muted: u32,
    pub border: u32,
    /// Colour pins for this Space only (see `appearance::resolve`); empty is not written.
    #[serde(
        default,
        deserialize_with = "crate::appearance::de_colors",
        skip_serializing_if = "crate::appearance::ColorOverrides::is_empty"
    )]
    pub overrides: crate::appearance::ColorOverrides,
    /// Per-Space New Tab Page overrides; empty is not written.
    #[serde(
        default,
        deserialize_with = "crate::appearance::de_ntp",
        skip_serializing_if = "crate::appearance::NewTabPrefs::is_empty"
    )]
    pub ntp: crate::appearance::NewTabPrefs,
}

/// Name of the user's own theme (see `BrowserData::custom_theme`).
pub const CUSTOM_THEME_NAME: &str = "Custom";

impl SpaceTheme {
    /// Takes `new`'s name and colours, keeping this Space's own colour and NTP pins.
    pub fn replace_keeping_pins(&mut self, new: SpaceTheme) {
        *self = SpaceTheme {
            overrides: self.overrides,
            ntp: self.ntp,
            ..new
        };
    }

    /// Colour themes named after Blue Archive characters.
    pub fn presets() -> Vec<Self> {
        vec![
            Self {
                name: "Arona".to_owned(),
                frame_bg: 0x0f1626,
                sidebar_bg: 0x141d33,
                surface_bg: 0x1d2a49,
                accent: 0x5cc8ff,
                text_primary: 0xf0f8ff,
                text_muted: 0x93acc9,
                border: 0x2b3c61,
                overrides: Default::default(),
                ntp: Default::default(),
            },
            Self {
                name: "Hina".to_owned(),
                frame_bg: 0x161124,
                sidebar_bg: 0x1d1630,
                surface_bg: 0x2a2045,
                accent: 0xa77bff,
                text_primary: 0xf5f0ff,
                text_muted: 0xab9bc8,
                border: 0x3b2d5c,
                overrides: Default::default(),
                ntp: Default::default(),
            },
            Self {
                name: "Shiroko".to_owned(),
                frame_bg: 0x0f1b20,
                sidebar_bg: 0x13242b,
                surface_bg: 0x1b333d,
                accent: 0x6fd6e0,
                text_primary: 0xeef9fb,
                text_muted: 0x8fb0b8,
                border: 0x28464f,
                overrides: Default::default(),
                ntp: Default::default(),
            },
            Self {
                name: "Midori".to_owned(),
                frame_bg: 0x0f1e19,
                sidebar_bg: 0x142821,
                surface_bg: 0x1c382f,
                accent: 0x5fd991,
                text_primary: 0xecfdf3,
                text_muted: 0x8cb59e,
                border: 0x274c3a,
                overrides: Default::default(),
                ntp: Default::default(),
            },
            Self {
                name: "Aru".to_owned(),
                frame_bg: 0x231114,
                sidebar_bg: 0x2c161a,
                surface_bg: 0x3f1f26,
                accent: 0xff5d6c,
                text_primary: 0xfff1f2,
                text_muted: 0xc49aa0,
                border: 0x592c35,
                overrides: Default::default(),
                ntp: Default::default(),
            },
            Self {
                name: "Hoshino".to_owned(),
                frame_bg: 0x22141f,
                sidebar_bg: 0x2b1928,
                surface_bg: 0x3d2439,
                accent: 0xff9ac6,
                text_primary: 0xfff0f7,
                text_muted: 0xc59db5,
                border: 0x573350,
                overrides: Default::default(),
                ntp: Default::default(),
            },
            Self {
                name: "Asuna".to_owned(),
                frame_bg: 0x1f1910,
                sidebar_bg: 0x292114,
                surface_bg: 0x3a2f1c,
                accent: 0xf5c451,
                text_primary: 0xfffaeb,
                text_muted: 0xc2b28e,
                border: 0x52432a,
                overrides: Default::default(),
                ntp: Default::default(),
            },
            Self {
                name: "Plana".to_owned(),
                frame_bg: 0x07070a,
                sidebar_bg: 0x0d0d12,
                surface_bg: 0x17171f,
                accent: 0xc9b8ff,
                text_primary: 0xf4f2fb,
                text_muted: 0x9a97ad,
                border: 0x24242f,
                overrides: Default::default(),
                ntp: Default::default(),
            },
            Self {
                name: "Kuroko".to_owned(),
                frame_bg: 0x000000,
                sidebar_bg: 0x000000,
                surface_bg: 0x111113,
                accent: 0xff4d6d,
                text_primary: 0xf4f4f5,
                text_muted: 0x8e8e93,
                border: 0x222226,
                overrides: Default::default(),
                ntp: Default::default(),
            },
            Self {
                name: "Daylight".to_owned(),
                frame_bg: 0xeaf0f6,
                sidebar_bg: 0xf4f7fb,
                surface_bg: 0xffffff,
                accent: 0x0284c7,
                text_primary: 0x0f172a,
                text_muted: 0x475569,
                border: 0xcbd5e1,
                overrides: Default::default(),
                ntp: Default::default(),
            },
        ]
    }
}

/// Tree node inside a Space's Pinned section (supports nested Folders).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum SidebarNode {
    Tab {
        tab_id: TabId,
    },
    Folder {
        id: FolderId,
        name: String,
        icon: String,
        collapsed: bool,
        children: Vec<SidebarNode>,
    },
}

/// Flattened representation of `SidebarNode` for direct UI list rendering.
#[derive(Debug, Clone)]
pub enum FlatPinnedItem {
    Tab {
        tab_id: TabId,
        depth: usize,
    },
    Folder {
        id: FolderId,
        name: String,
        icon: String,
        collapsed: bool,
        child_count: usize,
        depth: usize,
    },
}

impl SidebarNode {
    fn flatten_into(&self, depth: usize, out: &mut Vec<FlatPinnedItem>) {
        match self {
            Self::Tab { tab_id } => out.push(FlatPinnedItem::Tab {
                tab_id: *tab_id,
                depth,
            }),
            Self::Folder {
                id,
                name,
                icon,
                collapsed,
                children,
            } => {
                out.push(FlatPinnedItem::Folder {
                    id: *id,
                    name: name.clone(),
                    icon: icon.clone(),
                    collapsed: *collapsed,
                    child_count: children.len(),
                    depth,
                });
                if !collapsed {
                    for child in children {
                        child.flatten_into(depth + 1, out);
                    }
                }
            }
        }
    }

    fn collect_tab_ids(&self, out: &mut Vec<TabId>) {
        match self {
            Self::Tab { tab_id } => out.push(*tab_id),
            Self::Folder { children, .. } => {
                for child in children {
                    child.collect_tab_ids(out);
                }
            }
        }
    }

    fn toggle_folder(&mut self, target_id: FolderId) -> bool {
        match self {
            Self::Tab { .. } => false,
            Self::Folder {
                id,
                collapsed,
                children,
                ..
            } => {
                if *id == target_id {
                    *collapsed = !*collapsed;
                    return true;
                }
                children.iter_mut().any(|c| c.toggle_folder(target_id))
            }
        }
    }

    fn insert_into_folder(&mut self, target_id: FolderId, node: SidebarNode) -> Option<SidebarNode> {
        match self {
            Self::Tab { .. } => Some(node),
            Self::Folder {
                id,
                collapsed,
                children,
                ..
            } => {
                if *id == target_id {
                    *collapsed = false;
                    children.push(node);
                    return None;
                }
                let mut current = Some(node);
                for child in children.iter_mut() {
                    if let Some(pending) = current.take() {
                        current = child.insert_into_folder(target_id, pending);
                        if current.is_none() {
                            return None;
                        }
                    }
                }
                current
            }
        }
    }
}

fn remove_tab_from_nodes(nodes: &mut Vec<SidebarNode>, tab_id: TabId) -> bool {
    let mut removed = false;
    nodes.retain(|node| {
        if let SidebarNode::Tab { tab_id: id } = node
            && *id == tab_id
        {
            removed = true;
            return false;
        }
        true
    });
    for node in nodes.iter_mut() {
        if let SidebarNode::Folder { children, .. } = node {
            removed |= remove_tab_from_nodes(children, tab_id);
        }
    }
    removed
}

fn rename_folder_in(nodes: &mut [SidebarNode], target_id: FolderId, new_name: &str) -> bool {
    nodes.iter_mut().any(|node| match node {
        SidebarNode::Folder { id, name, children, .. } => {
            if *id == target_id {
                *name = new_name.to_owned();
                true
            } else {
                rename_folder_in(children, target_id, new_name)
            }
        }
        SidebarNode::Tab { .. } => false,
    })
}

fn remove_folder_lifting_children(nodes: &mut Vec<SidebarNode>, target_id: FolderId) -> bool {
    let mut i = 0;
    while i < nodes.len() {
        match &nodes[i] {
            SidebarNode::Folder { id, .. } if *id == target_id => {
                if let SidebarNode::Folder { children, .. } = nodes.remove(i) {
                    let count = children.len();
                    nodes.splice(i..i, children);
                    let _ = count;
                }
                return true;
            }
            _ => {}
        }
        if let SidebarNode::Folder { children, .. } = &mut nodes[i]
            && remove_folder_lifting_children(children, target_id)
        {
            return true;
        }
        i += 1;
    }
    false
}

fn insert_node_before_tab(
    nodes: &mut Vec<SidebarNode>,
    target_tab: TabId,
    node: SidebarNode,
) -> Option<SidebarNode> {
    if let Some(pos) = nodes
        .iter()
        .position(|n| matches!(n, SidebarNode::Tab { tab_id } if *tab_id == target_tab))
    {
        nodes.insert(pos, node);
        return None;
    }
    let mut pending = Some(node);
    for child in nodes.iter_mut() {
        if let SidebarNode::Folder { children, .. } = child
            && let Some(n) = pending.take()
        {
            pending = insert_node_before_tab(children, target_tab, n);
            if pending.is_none() {
                return None;
            }
        }
    }
    pending
}

/// One navigation history entry persisted per tab across hibernation and restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabHistoryEntry {
    pub url: String,
    #[serde(default)]
    pub title: String,
}

const MAX_TAB_HISTORY_ENTRIES: usize = 60;

/// Core tab record shared across Favorites, Pinned, Today, and Split View panes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tab {
    pub id: TabId,
    pub profile_id: ProfileId,
    pub url: String,
    pub pinned_url: Option<String>,
    pub title: String,
    /// User-chosen title that overrides the page title in the sidebar (custom rename).
    #[serde(default)]
    pub custom_title: Option<String>,
    pub favicon_url: Option<String>,
    #[serde(default)]
    pub nav_history: Vec<TabHistoryEntry>,
    #[serde(default)]
    pub nav_history_index: usize,
    #[serde(skip)]
    pub live_history_slice: Option<(usize, usize, usize)>,
    #[serde(skip)]
    pub pending_history_jump: Option<usize>,
    #[serde(skip)]
    pub is_loading: bool,
    #[serde(skip)]
    pub can_go_back: bool,
    #[serde(skip)]
    pub can_go_forward: bool,
    #[serde(skip)]
    pub is_playing_audio: bool,
    #[serde(default)]
    pub is_muted: bool,
    #[serde(skip)]
    pub volume_pct: Option<u8>,
    #[serde(skip)]
    pub media_title: Option<String>,
    #[serde(default = "default_zoom")]
    pub zoom: f64,
    pub created_at: DateTime<Utc>,
    pub last_active_at: DateTime<Utc>,
}

const fn default_zoom() -> f64 {
    1.0
}

impl Tab {
    pub fn new(profile_id: ProfileId, url: String, title: String) -> Self {
        let now = Utc::now();
        let clean_title = if title.trim().is_empty() {
            display_host(&url)
        } else {
            title
        };
        let nav_history = if url.trim().is_empty() || crate::url_util::is_internal_page_url(&url) {
            Vec::new()
        } else {
            vec![TabHistoryEntry {
                url: url.clone(),
                title: clean_title.clone(),
            }]
        };
        Self {
            id: TabId::new(),
            profile_id,
            url,
            pinned_url: None,
            title: clean_title,
            custom_title: None,
            favicon_url: None,
            nav_history,
            nav_history_index: 0,
            live_history_slice: None,
            pending_history_jump: None,
            is_loading: false,
            can_go_back: false,
            can_go_forward: false,
            is_playing_audio: false,
            is_muted: false,
            volume_pct: None,
            media_title: None,
            zoom: 1.0,
            created_at: now,
            last_active_at: now,
        }
    }

    pub fn volume_pct(&self) -> u8 {
        self.volume_pct.unwrap_or(100).min(100)
    }

    pub fn display_title(&self) -> &str {
        if let Some(custom) = self.custom_title.as_deref() {
            return custom;
        }
        if self.title.trim().is_empty() {
            &self.url
        } else {
            &self.title
        }
    }

    /// True if this is a Pinned/Favorite tab that has navigated away from its saved origin URL.
    pub fn has_drifted_from_pin(&self) -> bool {
        self.pinned_url.as_ref().is_some_and(|origin| origin != &self.url)
    }

    /// Recomputes `can_go_back` and `can_go_forward` from `nav_history` and `nav_history_index`.
    pub fn sync_nav_flags(&mut self) {
        if self.nav_history.is_empty() {
            self.nav_history_index = 0;
            self.can_go_back = false;
            self.can_go_forward = false;
        } else {
            self.nav_history_index = self.nav_history_index.min(self.nav_history.len() - 1);
            self.can_go_back = self.nav_history_index > 0;
            self.can_go_forward = self.nav_history_index + 1 < self.nav_history.len();
        }
    }

    /// Anchors a fresh live engine view onto the preserved `nav_history_index` before waking.
    pub fn prepare_history_for_wake(&mut self) {
        let is_internal = crate::url_util::is_internal_page_url(&self.url);
        if self.nav_history.is_empty() && !self.url.trim().is_empty() && !is_internal {
            self.nav_history.push(TabHistoryEntry {
                url: self.url.clone(),
                title: self.display_title().to_owned(),
            });
            self.nav_history_index = 0;
        }
        if self.nav_history.is_empty() {
            self.live_history_slice = None;
        } else {
            let idx = self.nav_history_index.min(self.nav_history.len() - 1);
            self.nav_history_index = idx;
            self.live_history_slice = Some((idx, idx, 0));
        }
        self.pending_history_jump = None;
        self.sync_nav_flags();
    }

    /// Marks the renderer view as suspended while preserving the full `nav_history` stack.
    pub fn mark_history_suspended(&mut self) {
        self.live_history_slice = None;
        self.pending_history_jump = None;
        self.sync_nav_flags();
    }

    /// Updates the title on the active history entry when page titles resolve asynchronously.
    pub fn update_current_nav_title(&mut self, title: &str) {
        if title.trim().is_empty() {
            return;
        }
        if let Some(entry) = self.nav_history.get_mut(self.nav_history_index) {
            entry.title = title.to_owned();
        }
    }

    /// True if stepping back once stays inside the current live Chromium session stack.
    pub fn can_engine_go_back(&self) -> bool {
        self.live_history_slice
            .is_some_and(|(lo, _, _)| self.nav_history_index > lo)
    }

    /// True if stepping forward once stays inside the current live Chromium session stack.
    pub fn can_engine_go_forward(&self) -> bool {
        self.live_history_slice
            .is_some_and(|(_, hi, _)| self.nav_history_index < hi)
    }

    /// Steps one entry backward through preserved `nav_history` when Chromium lacks pre-wake entries.
    pub fn step_history_back(&mut self) -> Option<TabHistoryEntry> {
        if self.nav_history.is_empty() || self.nav_history_index == 0 {
            return None;
        }
        self.nav_history_index -= 1;
        let entry = self.nav_history[self.nav_history_index].clone();
        self.pending_history_jump = Some(self.nav_history_index);
        self.url = entry.url.clone();
        if !entry.title.is_empty() {
            self.title = entry.title.clone();
        }
        self.sync_nav_flags();
        Some(entry)
    }

    /// Steps one entry forward through preserved `nav_history` when Chromium lacks pre-jump entries.
    pub fn step_history_forward(&mut self) -> Option<TabHistoryEntry> {
        if self.nav_history_index + 1 >= self.nav_history.len() {
            return None;
        }
        self.nav_history_index += 1;
        let entry = self.nav_history[self.nav_history_index].clone();
        self.pending_history_jump = Some(self.nav_history_index);
        self.url = entry.url.clone();
        if !entry.title.is_empty() {
            self.title = entry.title.clone();
        }
        self.sync_nav_flags();
        Some(entry)
    }

    /// Merges live Chromium session entries into `nav_history` without clobbering pre-wake history.
    pub fn apply_live_history(&mut self, entries: Vec<TabHistoryEntry>, current_index: usize) {
        if entries.is_empty() {
            return;
        }
        let cef_cur = current_index.min(entries.len() - 1);

        if let Some(target_idx) = self.pending_history_jump.take() {
            let clamped = target_idx.min(self.nav_history.len().saturating_sub(1));
            self.nav_history_index = clamped;
            self.live_history_slice = Some((clamped, clamped, cef_cur));
            if let Some(slot) = self.nav_history.get_mut(clamped) {
                let cur_entry = &entries[cef_cur];
                if !cur_entry.url.trim().is_empty()
                    && !crate::url_util::is_internal_page_url(&cur_entry.url)
                {
                    slot.url = cur_entry.url.clone();
                }
                if !cur_entry.title.trim().is_empty() {
                    slot.title = cur_entry.title.clone();
                }
            }
            self.sync_nav_flags();
            return;
        }

        if self.nav_history.is_empty() {
            self.nav_history = entries;
            self.nav_history_index = cef_cur;
            self.live_history_slice = Some((0, self.nav_history.len() - 1, 0));
        } else {
            let (lo, hi, cef_base) = self
                .live_history_slice
                .unwrap_or((self.nav_history_index, self.nav_history_index, 0));
            let lo = lo.min(self.nav_history.len().saturating_sub(1));
            let hi = hi.clamp(lo, self.nav_history.len().saturating_sub(1));
            let cef_base = cef_base.min(entries.len() - 1);
            let cef_tail = &entries[cef_base..];

            // Keep any preserved forward history after `lo` until Chromium genuinely creates new forward entries.
            if hi == lo && cef_tail.len() == 1 && cef_cur <= cef_base {
                let single = &cef_tail[0];
                if let Some(slot) = self.nav_history.get_mut(lo) {
                    if !single.url.trim().is_empty()
                        && !crate::url_util::is_internal_page_url(&single.url)
                    {
                        slot.url = single.url.clone();
                    }
                    if !single.title.trim().is_empty() {
                        slot.title = single.title.clone();
                    }
                }
                self.nav_history_index = lo;
                self.live_history_slice = Some((lo, lo, cef_cur));
            } else if cef_cur >= cef_base {
                self.nav_history.truncate(lo);
                self.nav_history.extend(cef_tail.iter().cloned());
                let new_hi = self.nav_history.len().saturating_sub(1);
                self.nav_history_index = (lo + (cef_cur - cef_base)).min(new_hi);
                self.live_history_slice = Some((lo, new_hi, cef_base));
            } else {
                // Page JS navigated earlier than `cef_base`; treat Chromium's slice cleanly from `cef_cur`.
                let keep_prefix = lo;
                self.nav_history.truncate(keep_prefix);
                self.nav_history.extend(entries[cef_cur..].iter().cloned());
                let new_hi = self.nav_history.len().saturating_sub(1);
                self.nav_history_index = keep_prefix.min(new_hi);
                self.live_history_slice = Some((keep_prefix, new_hi, cef_cur));
            }
        }

        if self.nav_history.len() > MAX_TAB_HISTORY_ENTRIES {
            let excess = self.nav_history.len() - MAX_TAB_HISTORY_ENTRIES;
            self.nav_history.drain(0..excess);
            self.nav_history_index = self.nav_history_index.saturating_sub(excess);
            if let Some((lo, hi, cef_base)) = self.live_history_slice {
                self.live_history_slice = Some((
                    lo.saturating_sub(excess),
                    hi.saturating_sub(excess),
                    cef_base,
                ));
            }
        }

        self.sync_nav_flags();
    }
}

/// Side-by-side Split View configuration (2..=4 panes with adjustable normalized ratios).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitLayout {
    pub panes: Vec<TabId>,
    pub ratios: Vec<f32>,
    pub focused_pane: usize,
}

impl SplitLayout {
    pub fn new(first: TabId, second: TabId) -> Self {
        Self {
            panes: vec![first, second],
            ratios: vec![0.5, 0.5],
            focused_pane: 1,
        }
    }

    pub fn contains(&self, tab_id: TabId) -> bool {
        self.panes.contains(&tab_id)
    }

    pub fn normalize_ratios(&mut self) {
        if self.panes.is_empty() {
            self.ratios.clear();
            return;
        }
        if self.ratios.len() != self.panes.len() {
            let even = 1.0 / self.panes.len() as f32;
            self.ratios = vec![even; self.panes.len()];
            return;
        }
        let sum: f32 = self.ratios.iter().copied().map(|r| r.max(0.15)).sum();
        for r in &mut self.ratios {
            *r = (*r).max(0.15) / sum;
        }
    }

    pub fn add_pane(&mut self, tab_id: TabId) -> bool {
        if self.panes.contains(&tab_id) || self.panes.len() >= 4 {
            return false;
        }
        self.panes.push(tab_id);
        let n = self.panes.len() as f32;
        self.ratios = vec![1.0 / n; self.panes.len()];
        self.focused_pane = self.panes.len() - 1;
        true
    }

    /// Removes a pane; returns `true` if Split View remains active (>= 2 panes).
    pub fn remove_pane(&mut self, tab_id: TabId) -> bool {
        if let Some(idx) = self.panes.iter().position(|&id| id == tab_id) {
            self.panes.remove(idx);
            if idx < self.ratios.len() {
                self.ratios.remove(idx);
            }
            if self.focused_pane > idx || self.focused_pane >= self.panes.len() {
                self.focused_pane = self.focused_pane.saturating_sub(1);
            }
            self.normalize_ratios();
        }
        self.panes.len() >= 2
    }

    pub fn swap_panes(&mut self, a: usize, b: usize) {
        if a < self.panes.len() && b < self.panes.len() && a != b {
            self.panes.swap(a, b);
            self.ratios.swap(a, b);
            if self.focused_pane == a {
                self.focused_pane = b;
            } else if self.focused_pane == b {
                self.focused_pane = a;
            }
        }
    }

    /// Adjusts divider `divider_idx` (between pane `divider_idx` and `divider_idx + 1`).
    pub fn adjust_divider(&mut self, divider_idx: usize, delta_ratio: f32) {
        if self.ratios.len() != self.panes.len() || self.ratios.iter().any(|r| !r.is_finite()) {
            self.normalize_ratios(); // repairs corrupt ratios loaded from disk
        }
        if divider_idx + 1 >= self.ratios.len() || !delta_ratio.is_finite() {
            return;
        }
        let combined = self.ratios[divider_idx] + self.ratios[divider_idx + 1];
        let min_pane = 0.16_f32.min(combined * 0.45);
        let next_left = (self.ratios[divider_idx] + delta_ratio).clamp(min_pane, combined - min_pane);
        self.ratios[divider_idx] = next_left;
        self.ratios[divider_idx + 1] = combined - next_left;
    }
}

/// A Space bound to a Profile and Theme, containing Pinned folders/tabs and Today tabs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Space {
    pub id: SpaceId,
    pub name: String,
    pub icon: String,
    pub profile_id: ProfileId,
    pub theme: SpaceTheme,
    pub pinned: Vec<SidebarNode>,
    pub today: Vec<TabId>,
    pub active_tab: Option<TabId>,
    pub split: Option<SplitLayout>,
}

impl Space {
    /// Drops `tab_id` from this Space's split; below 2 panes the split closes onto the survivor.
    fn drop_split_pane(&mut self, tab_id: TabId) {
        let Some(split) = &mut self.split else { return };
        split.remove_pane(tab_id);
        if split.panes.len() < 2 {
            self.active_tab = split.panes.first().copied().or(self.active_tab);
            self.split = None;
        } else if self.active_tab == Some(tab_id) {
            self.active_tab = split.panes.get(split.focused_pane).copied();
        }
    }

    pub fn flatten_pinned(&self) -> Vec<FlatPinnedItem> {
        let mut out = Vec::new();
        for node in &self.pinned {
            node.flatten_into(0, &mut out);
        }
        out
    }

    /// Name of a pinned folder at any depth.
    pub fn folder_name(&self, folder_id: FolderId) -> Option<String> {
        fn find(nodes: &[SidebarNode], target: FolderId) -> Option<String> {
            nodes.iter().find_map(|n| match n {
                SidebarNode::Folder { id, name, .. } if *id == target => Some(name.clone()),
                SidebarNode::Folder { children, .. } => find(children, target),
                SidebarNode::Tab { .. } => None,
            })
        }
        find(&self.pinned, folder_id)
    }

    pub fn collect_pinned_tab_ids(&self, out: &mut Vec<TabId>) {
        for node in &self.pinned {
            node.collect_tab_ids(out);
        }
    }

    pub fn contains_pinned_tab(&self, tab_id: TabId) -> bool {
        let mut ids = Vec::new();
        self.collect_pinned_tab_ids(&mut ids);
        ids.contains(&tab_id)
    }

    pub fn toggle_folder(&mut self, folder_id: FolderId) -> bool {
        self.pinned.iter_mut().any(|n| n.toggle_folder(folder_id))
    }

    pub fn add_node_to_folder(&mut self, folder_id: FolderId, node: SidebarNode) {
        let mut pending = Some(node);
        for item in &mut self.pinned {
            if let Some(n) = pending.take() {
                pending = item.insert_into_folder(folder_id, n);
                if pending.is_none() {
                    return;
                }
            }
        }
        if let Some(fallback) = pending {
            self.pinned.push(fallback);
        }
    }
}

/// Top-of-sidebar Favorite icon shared by all Spaces sharing the same `profile_id`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Favorite {
    pub tab_id: TabId,
    pub profile_id: ProfileId,
}

/// Closed Today tab stored in the Library Archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchivedTab {
    pub id: Uuid,
    pub space_id: SpaceId,
    pub profile_id: ProfileId,
    pub url: String,
    pub title: String,
    pub archived_at: DateTime<Utc>,
}

/// Lightweight named snapshot of open Today URLs in the active Space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub id: Uuid,
    pub name: String,
    pub saved_at: DateTime<Utc>,
    #[serde(default)]
    pub urls: Vec<String>,
}

/// Visited URL record in local browser history.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visited_at: DateTime<Utc>,
    pub visit_count: u32,
}

/// Lifecycle status of a tracked file download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DownloadStatus {
    InProgress,
    #[default]
    Completed,
    Canceled,
    Interrupted,
}

/// Download record tracked in `arona://downloads` and Library -> Downloads.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadEntry {
    pub id: Uuid,
    pub filename: String,
    pub url: String,
    pub started_at: DateTime<Utc>,
    #[serde(default)]
    pub save_path: String,
    #[serde(default)]
    pub received_bytes: u64,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub status: DownloadStatus,
    #[serde(skip)]
    pub speed_bps: u64,
    #[serde(skip)]
    pub cef_download_id: Option<u32>,
    #[serde(skip)]
    pub paused: bool,
}

/// Preset CSS filter tint applied by a Boost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BoostTint {
    #[default]
    None,
    Warm,
    HighContrast,
    DimOled,
    Invert,
}

impl BoostTint {
    pub const ALL: &'static [Self] = &[
        Self::None,
        Self::Warm,
        Self::HighContrast,
        Self::DimOled,
        Self::Invert,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Warm => "Warm",
            Self::HighContrast => "Crisp",
            Self::DimOled => "Dim",
            Self::Invert => "Invert",
        }
    }

    pub const fn css_filter(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Warm => Some("sepia(0.18) saturate(1.06)"),
            Self::HighContrast => Some("contrast(1.14) saturate(1.08)"),
            Self::DimOled => Some("brightness(0.84) contrast(1.04)"),
            Self::Invert => Some("invert(0.92) hue-rotate(180deg)"),
        }
    }
}

/// Per-host Boost (custom CSS, JS, zapped selectors, and visual tint).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Boost {
    pub id: BoostId,
    pub host: String,
    pub enabled: bool,
    pub css: String,
    pub js: String,
    pub zapped_selectors: Vec<String>,
    pub tint: BoostTint,
    #[serde(default)]
    pub visual: BoostVisual,
}

/// Boost Studio "visual" overrides: font family/scale and a custom hue/saturation/brightness filter.
/// Default values emit no CSS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoostVisual {
    /// Font family override; `None` keeps the site's fonts.
    pub font_family: Option<String>,
    /// Page scale in percent (100 = off).
    pub font_scale_pct: u16,
    /// Hue rotation in degrees (0 = off).
    pub hue_deg: i16,
    /// Saturation in percent (100 = off).
    pub saturation_pct: u16,
    /// Brightness in percent (100 = off).
    pub brightness_pct: u16,
}

impl Default for BoostVisual {
    fn default() -> Self {
        Self {
            font_family: None,
            font_scale_pct: 100,
            hue_deg: 0,
            saturation_pct: 100,
            brightness_pct: 100,
        }
    }
}

impl BoostVisual {
    /// Curated Windows font families offered in Boost Studio.
    pub const FONTS: &'static [&'static str] = &[
        "Segoe UI",
        "Google Sans",
        "Inter",
        "Roboto",
        "Calibri",
        "Arial",
        "Verdana",
        "Tahoma",
        "Trebuchet MS",
        "Georgia",
        "Cambria",
        "Times New Roman",
        "Palatino Linotype",
        "Garamond",
        "Consolas",
        "Cascadia Code",
        "JetBrains Mono",
        "Courier New",
    ];
}

/// Local userscript matched by host pattern (`*`, `*.domain.com`, `domain.com`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Userscript {
    pub id: UserscriptId,
    pub name: String,
    pub host_pattern: String,
    pub enabled: bool,
    pub js: String,
}

/// `Vec` behind an `Arc`: cloning (e.g. the save snapshot) is a refcount bump, and the first
/// write after a clone copies once (`Arc::make_mut`). Reads and writes go through `Deref`, so it
/// is used like a plain `Vec`; serialized exactly like one.
#[derive(Debug, Clone)]
pub struct CowVec<T>(std::sync::Arc<Vec<T>>);

impl<T> Default for CowVec<T> {
    fn default() -> Self {
        Self(std::sync::Arc::new(Vec::new()))
    }
}

impl<T> From<Vec<T>> for CowVec<T> {
    fn from(v: Vec<T>) -> Self {
        Self(std::sync::Arc::new(v))
    }
}

impl<T> std::ops::Deref for CowVec<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Vec<T> {
        &self.0
    }
}

impl<T: Clone> std::ops::DerefMut for CowVec<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        std::sync::Arc::make_mut(&mut self.0)
    }
}

impl<'a, T> IntoIterator for &'a CowVec<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<T: Serialize> Serialize for CowVec<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.as_slice().serialize(s)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for CowVec<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Vec::<T>::deserialize(d).map(Self::from)
    }
}

/// Outcome returned when closing a tab so the UI/WebEngine layer knows which view to destroy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTabOutcome {
    ArchivedToday(TabId),
    SwitchedAwayFromPersistent,
    Removed(TabId),
    NotFound,
}

/// Outcome returned when deleting a Space so UI/WebEngine layers can close views and sync state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteSpaceOutcome {
    Deleted {
        name: String,
        removed_tabs: Vec<TabId>,
        active_space_changed: bool,
    },
    CannotDeleteLastSpace,
    NotFound,
}

/// Outcome returned when deleting a Profile so UI/WebEngine layers can recycle views and sync state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteProfileOutcome {
    Deleted {
        name: String,
        fallback_profile_id: ProfileId,
        reassigned_tabs: Vec<TabId>,
        active_profile_changed: bool,
    },
    CannotDeleteLastProfile,
    NotFound,
}

const fn default_game_mode() -> bool {
    true
}

pub(crate) const fn default_sidebar_width() -> f32 {
    256.0
}

/// Width in logical pixels of the icon-only vertical sidebar rail (`ToolbarLayout::CollapsedSidebar`).
pub const COLLAPSED_SIDEBAR_WIDTH: f32 = 52.0;

/// Zen-style arrangement of the browser's top toolbar and left sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ToolbarLayout {
    /// No top bar; nav controls & URL pill live in the full left sidebar.
    SingleToolbar,
    /// Full top bar + full left sidebar (default).
    #[default]
    MultipleToolbars,
    /// Full top bar + narrow icon-only vertical sidebar rail (`COLLAPSED_SIDEBAR_WIDTH`).
    CollapsedSidebar,
}

/// Customizable optional icon groups rendered in the main browser top bar / sidebar top strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TopBarItem {
    Navigation,
    CopyUrl,
    Shield,
    Boosts,
    Favorite,
    SplitView,
    PopOut,
    FindInPage,
    DevTools,
    ReaderMode,
    Screenshot,
    Extensions,
    Settings,
}

impl TopBarItem {
    pub const ALL: &'static [Self] = &[
        Self::Navigation,
        Self::CopyUrl,
        Self::Shield,
        Self::Favorite,
        Self::SplitView,
        Self::PopOut,
        Self::FindInPage,
        Self::DevTools,
        Self::ReaderMode,
        Self::Screenshot,
        Self::Extensions,
        Self::Settings,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Navigation => "Back / Forward / Reload",
            Self::CopyUrl => "Copy URL",
            Self::Shield => "Adblock Shield",
            Self::Boosts => "Boost Studio",
            Self::Favorite => "Favorite Star",
            Self::SplitView => "Split View",
            Self::PopOut => "Pop Out Tab",
            Self::FindInPage => "Find in Page",
            Self::DevTools => "Developer Tools",
            Self::ReaderMode => "Reader Mode",
            Self::Screenshot => "Capture Screenshot",
            Self::Extensions => "Extensions",
            Self::Settings => "Settings",
        }
    }
}

/// Default `Folder::icon`; the sidebar draws its own folder icon for it.
pub const DEFAULT_FOLDER_ICON: &str = "📁";

/// How much of each page other programs may read. Describing a long page takes longer than loading it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageAccess {
    /// Only what is on screen, or everything while a screen reader runs.
    #[default]
    Automatic,
    Off,
    Everything,
}

/// Root persisted workspace state for `arc-gpui`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserData {
    pub profiles: Vec<Profile>,
    pub spaces: Vec<Space>,
    pub active_space_id: SpaceId,
    pub favorites: Vec<Favorite>,
    pub tabs: HashMap<TabId, Tab>,
    #[serde(default)]
    pub archived: Vec<ArchivedTab>,
    #[serde(default)]
    pub session_snapshots: Vec<SessionSnapshot>,
    #[serde(default)]
    pub history: CowVec<HistoryEntry>,
    #[serde(default)]
    pub downloads: Vec<DownloadEntry>,
    #[serde(default)]
    pub boosts: Vec<Boost>,
    /// Code lives in `userscripts/code/<id>.user.js` on disk (see `store::save`); in memory
    /// `js` is always the full source.
    #[serde(default)]
    pub userscripts: CowVec<Userscript>,
    #[serde(default)]
    pub adblock_rules: Vec<String>,
    #[serde(default)]
    pub adblock_allowlist: Vec<String>,
    #[serde(default = "crate::filter_lists::default_subscriptions")]
    pub filter_subscriptions: Vec<crate::filter_lists::FilterSubscription>,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default)]
    pub hide_top_bar: bool,
    /// Android only: address bar at the bottom of the screen. Device-local, never synced.
    #[serde(default)]
    pub android_bottom_address_bar: bool,
    /// Android only: request the desktop site by default.
    #[serde(default)]
    pub android_desktop_mode: bool,
    /// Android only: allow remote WebView debugging.
    #[serde(default)]
    pub android_webview_debugging: bool,
    /// Smoothly expand the 52 px Collapsed Sidebar rail to full width when hovered.
    #[serde(default)]
    pub collapsed_sidebar_hover_expand: bool,
    /// Keep the title bar on screen in the Single toolbar layout, instead of only while hovering the top edge.
    #[serde(default)]
    pub show_title_bar: bool,
    /// Preferred toolbar & sidebar arrangement (`None` derives from `hide_top_bar`).
    #[serde(default)]
    pub toolbar_layout: Option<ToolbarLayout>,
    /// No border around the web page.
    #[serde(default)]
    pub hide_frame: bool,
    #[serde(default)]
    pub hide_folder_counts: bool,
    /// Favourite icon size in pixels; `None` is the standard 18.
    #[serde(default)]
    pub favorite_icon_size: Option<u8>,
    /// Favorites in each sidebar row, top to bottom, repeating; empty is the style's own layout.
    #[serde(default)]
    pub favorite_rows: Vec<u8>,
    #[serde(default)]
    pub hidden_top_bar_items: Vec<TopBarItem>,
    #[serde(default)]
    pub extensions: Vec<InstalledExtension>,
    #[serde(default)]
    pub easels: Vec<EaselBoard>,
    #[serde(default)]
    pub air_traffic_rules: Vec<AirTrafficRule>,
    #[serde(default)]
    pub live_folders: Vec<LiveFolderFeed>,
    /// `(site, link scheme)` pairs that open their desktop app without asking.
    #[serde(default)]
    pub external_apps_allowed: std::collections::BTreeSet<(String, String)>,
    /// The Mini Window shortcut also works while another app is focused (off by default).
    #[serde(default)]
    pub mini_window_global: bool,
    #[serde(default)]
    pub site_permissions: HashMap<String, HashMap<SitePermissionKind, PermissionDecision>>,
    /// Fetch Command Bar search suggestions from the profile's search engine (off by default).
    #[serde(default)]
    pub search_suggestions: bool,
    /// Maximum logical CPU cores Arona and its subprocesses may use (`0` = Unlimited).
    #[serde(default)]
    pub cpu_core_limit: u32,
    /// Hard cap on total CPU usage percentage across all Arona processes (`0` = Unlimited).
    #[serde(default)]
    pub cpu_usage_cap_pct: u8,
    /// Keep open (unpinned) tabs across restarts instead of dropping them on save/load.
    #[serde(default)]
    pub restore_tabs: bool,
    /// Close the live views of the least recently used background tabs once more than a few are
    /// loaded; they reload when opened. Off by default (new name: older builds' `tab_sleep_*`
    /// keys must not turn it on).
    #[serde(default)]
    pub unload_inactive_tabs: bool,
    /// Put Arona and all its processes into Windows Efficiency mode (EcoQoS + idle priority).
    #[serde(default)]
    pub efficiency_mode: bool,
    /// Third efficiency state: leave power throttling to Windows (overrides `efficiency_mode`).
    #[serde(default)]
    pub efficiency_system: bool,
    /// Built-in Mullvad VPN module; off by default and needs a restart (proxy gateway is set up at launch).
    #[serde(default)]
    pub vpn_enabled: bool,
    /// GPU rasterization + zero-copy in Chromium; off by default, needs a restart.
    #[serde(default)]
    pub gpu_boost: bool,
    /// How much of a page screen readers, input methods and the like may read; needs a restart.
    #[serde(default)]
    pub page_access: PageAccess,
    /// Last chosen Mullvad location, e.g. "Sweden, Gothenburg".
    #[serde(default)]
    pub vpn_city: String,
    /// Yield GPU and CPU time while a game is on screen.
    #[serde(default = "default_game_mode")]
    pub game_mode: bool,
    /// True while a game is on screen (never saved).
    #[serde(skip)]
    pub game_running: bool,
    /// User shortcut rebinds: shortcut id (see `shortcuts::BINDINGS`) -> chord like `Ctrl+Shift+K`.
    #[serde(default)]
    pub shortcut_overrides: HashMap<String, String>,
    #[serde(default = "default_true")]
    pub spellcheck_enabled: bool,
    #[serde(default = "default_spellcheck_languages")]
    pub spellcheck_languages: Vec<String>,
    /// Open the floating Picture-in-Picture window when leaving a tab with a playing video.
    #[serde(default)]
    pub auto_pip: bool,
    /// Extra AdGuard-grade adblock controls (cosmetic filtering, popup blocker, YouTube ad blocking).
    #[serde(default)]
    pub adblock_extra: crate::site_controls::AdblockExtraSettings,
    /// Native built-in Control Panel for X (Twitter).
    #[serde(default)]
    pub x_control_panel: crate::site_controls::XControlPanelSettings,
    /// Native built-in Control Panel for YouTube.
    #[serde(default)]
    pub youtube_control_panel: crate::site_controls::YouTubeControlPanelSettings,
    /// Native built-in Control Panel for Reddit.
    #[serde(default)]
    pub reddit_control_panel: crate::site_controls::RedditControlPanelSettings,
    #[serde(default)]
    pub pixiv_control_panel: crate::site_controls::PixivControlPanelSettings,
    /// First-time setup done. Defaults to `true` for state files written before setup existed,
    /// so only brand-new workspaces see it.
    #[serde(default = "default_true")]
    pub setup_completed: bool,
    /// Joke cosmetic mode offered in first-time setup (Comic Sans UI, silly toasts).
    #[serde(default)]
    pub retard_mode: bool,
    /// Enlarged preview when the pointer rests on an image or image link.
    #[serde(default = "default_true")]
    pub hover_zoom_enabled: bool,
    /// Floating speed/frame-step/screenshot controls on hovered `<video>` elements.
    #[serde(default = "default_true")]
    pub video_controls_enabled: bool,
    /// Organize downloads into subfolders named after the page or download host.
    #[serde(default)]
    pub downloads_by_host: bool,
    /// Clicking an external (cross-site) link opens it in Peek instead of navigating.
    #[serde(default)]
    pub auto_peek_enabled: bool,
    /// Keep the main browser window floating above other windows (`HWND_TOPMOST`).
    #[serde(default)]
    pub always_on_top: bool,
    /// Selected desktop window/taskbar icon ID (`APP_ICON_PRESETS`).
    #[serde(default)]
    pub app_icon: String,
    /// The user's own colour theme, offered next to the ready-made ones.
    #[serde(default)]
    pub custom_theme: Option<SpaceTheme>,
    /// Additional named custom themes saved by the user.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_themes: Vec<SpaceTheme>,
    /// Names the user gave themes, keyed by the theme's original name.
    #[serde(default)]
    pub theme_names: HashMap<String, String>,
    /// Normalized hostnames excluded from the sidebar Mini Media Player controls.
    #[serde(default)]
    pub media_controls_excluded_hosts: Vec<String>,
    /// Per-host page zoom (normalized host -> factor in `ZOOM_MIN..=ZOOM_MAX`; 1.0 is never stored).
    #[serde(default)]
    pub site_zoom: HashMap<String, f64>,
    /// Unified appearance settings (see `appearance.rs`); local only, not synced. Untouched, it is
    /// not written.
    #[serde(
        default,
        deserialize_with = "crate::appearance::de_appearance",
        skip_serializing_if = "crate::appearance::Appearance::is_default"
    )]
    pub appearance: crate::appearance::Appearance,
}

/// Bundled Arona desktop icon presets: `(id, display_label)`.
pub const APP_ICON_PRESETS: &[(&str, &str)] = &[
    ("default", "Classic Arona"),
    ("halo_ribbon", "Halo Ribbon"),
    ("monolith_a", "Monolith A"),
    ("minimal_silhouette", "Minimal Silhouette"),
    ("pure_halo_orb", "Pure Halo Orb"),
];

fn default_spellcheck_languages() -> Vec<String> {
    vec!["en-US".to_owned()]
}

impl BrowserData {
    /// Creates an out-of-the-box workspace with Personal & Dev spaces, Favorites, and a Reading folder.
    pub fn default_workspace() -> Self {
        let themes = SpaceTheme::presets();
        let personal_profile = Profile {
            id: ProfileId::new(),
            name: "Default".to_owned(),
            webview_profile: "Default".to_owned(),
            incognito: false,
            search_engine: SearchEngine::Google,
            adblock_enabled: true,
            auto_archive_hours: 12,
        };
        let dev_profile = Profile {
            id: ProfileId::new(),
            name: "Work / Dev".to_owned(),
            webview_profile: "WorkDev".to_owned(),
            incognito: false,
            search_engine: SearchEngine::Google,
            adblock_enabled: true,
            auto_archive_hours: 24,
        };

        let mut tabs = HashMap::new();
        let mut make_tab = |profile_id: ProfileId, url: &str, title: &str, pinned: bool| -> TabId {
            let mut tab = Tab::new(profile_id, url.to_owned(), title.to_owned());
            if pinned {
                tab.pinned_url = Some(url.to_owned());
            }
            let id = tab.id;
            tabs.insert(id, tab);
            id
        };

        // Favorites for Default profile
        let fav_ddg = make_tab(personal_profile.id, "https://duckduckgo.com", "DuckDuckGo", true);
        let fav_gh = make_tab(personal_profile.id, "https://github.com", "GitHub", true);
        let fav_hn = make_tab(personal_profile.id, "https://news.ycombinator.com", "Hacker News", true);
        let fav_rust = make_tab(personal_profile.id, "https://doc.rust-lang.org/std/", "Rust Docs", true);

        // Pinned folder tabs
        let pin_crate = make_tab(personal_profile.id, "https://crates.io", "crates.io", true);
        let pin_mdn = make_tab(personal_profile.id, "https://developer.mozilla.org", "MDN Web Docs", true);

        // Initial Today tabs so the app opens straight into clean live pages
        let today_personal = make_tab(personal_profile.id, "https://duckduckgo.com", "DuckDuckGo", false);
        let today_dev = make_tab(dev_profile.id, "https://github.com/zed-industries/zed", "Zed / GPUI", false);

        let personal_space = Space {
            id: SpaceId::new(),
            name: "Personal".to_owned(),
            icon: "✦".to_owned(),
            profile_id: personal_profile.id,
            theme: themes[0].clone(),
            pinned: vec![SidebarNode::Folder {
                id: FolderId::new(),
                name: "Reading & Docs".to_owned(),
                icon: "📁".to_owned(),
                collapsed: false,
                children: vec![
                    SidebarNode::Tab { tab_id: pin_crate },
                    SidebarNode::Tab { tab_id: pin_mdn },
                ],
            }],
            today: vec![today_personal],
            active_tab: Some(today_personal),
            split: None,
        };

        let dev_space = Space {
            id: SpaceId::new(),
            name: "Dev".to_owned(),
            icon: "⌘".to_owned(),
            profile_id: dev_profile.id,
            theme: themes[1].clone(),
            pinned: vec![],
            today: vec![today_dev],
            active_tab: Some(today_dev),
            split: None,
        };

        let active_space_id = personal_space.id;

        Self {
            profiles: vec![personal_profile.clone(), dev_profile],
            spaces: vec![personal_space, dev_space],
            active_space_id,
            favorites: vec![
                Favorite { tab_id: fav_ddg, profile_id: personal_profile.id },
                Favorite { tab_id: fav_gh, profile_id: personal_profile.id },
                Favorite { tab_id: fav_hn, profile_id: personal_profile.id },
                Favorite { tab_id: fav_rust, profile_id: personal_profile.id },
            ],
            tabs,
            archived: Vec::new(),
            session_snapshots: Vec::new(),
            history: CowVec::default(),
            downloads: Vec::new(),
            boosts: Vec::new(),
            userscripts: CowVec::default(),
            adblock_rules: Vec::new(),
            adblock_allowlist: Vec::new(),
            filter_subscriptions: crate::filter_lists::default_subscriptions(),
            sidebar_width: default_sidebar_width(),
            sidebar_collapsed: false,
            hide_top_bar: false,
            android_bottom_address_bar: false,
            android_desktop_mode: false,
            android_webview_debugging: false,
            collapsed_sidebar_hover_expand: false,
            show_title_bar: false,
            toolbar_layout: None,
            hide_frame: false,
            hide_folder_counts: false,
            favorite_icon_size: None,
            favorite_rows: Vec::new(),
            hidden_top_bar_items: Vec::new(),
            extensions: Vec::new(),
            easels: Vec::new(),
            air_traffic_rules: Vec::new(),
            live_folders: Vec::new(),
            external_apps_allowed: Default::default(),
            mini_window_global: false,
            site_permissions: HashMap::new(),
            search_suggestions: false,
            cpu_core_limit: 0,
            cpu_usage_cap_pct: 0,
            restore_tabs: false,
            unload_inactive_tabs: false,
            efficiency_mode: false,
            efficiency_system: false,
            page_access: PageAccess::default(),
            vpn_enabled: false,
            gpu_boost: false,
            vpn_city: String::new(),
            game_mode: true,
            game_running: false,
            shortcut_overrides: HashMap::new(),
            spellcheck_enabled: true,
            spellcheck_languages: default_spellcheck_languages(),
            auto_pip: false,
            adblock_extra: crate::site_controls::AdblockExtraSettings::default(),
            x_control_panel: crate::site_controls::XControlPanelSettings::default(),
            youtube_control_panel: crate::site_controls::YouTubeControlPanelSettings::default(),
            reddit_control_panel: crate::site_controls::RedditControlPanelSettings::default(),
            pixiv_control_panel: crate::site_controls::PixivControlPanelSettings::default(),
            setup_completed: false,
            retard_mode: false,
            hover_zoom_enabled: true,
            video_controls_enabled: true,
            downloads_by_host: false,
            auto_peek_enabled: false,
            always_on_top: false,
            app_icon: "default".to_owned(),
            custom_theme: None,
            saved_themes: Vec::new(),
            theme_names: HashMap::new(),
            media_controls_excluded_hosts: Vec::new(),
            site_zoom: HashMap::new(),
            appearance: Default::default(),
        }
    }

    /// Returns the effective toolbar layout, falling back to `hide_top_bar` for legacy workspaces.
    pub fn effective_toolbar_layout(&self) -> ToolbarLayout {
        self.toolbar_layout.unwrap_or(if self.hide_top_bar {
            ToolbarLayout::SingleToolbar
        } else {
            ToolbarLayout::MultipleToolbars
        })
    }

    /// Whether the top bar is hidden until the pointer reaches the top edge.
    pub fn top_bar_auto_hides(&self) -> bool {
        self.effective_toolbar_layout() == ToolbarLayout::SingleToolbar && !self.show_title_bar
    }

    /// Normalizes a user-supplied hostname or URL for the Mini Media Player exclusion list.
    pub fn normalize_excluded_host(raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }

        let raw_host = if let Some(host) = crate::url_util::extract_host(trimmed) {
            host
        } else {
            if trimmed.contains("://") || trimmed.chars().any(char::is_whitespace) {
                return None;
            }
            let authority = trimmed.split(['/', '?', '#']).next().unwrap_or("");
            let host_port = authority
                .rsplit_once('@')
                .map(|(_, h)| h)
                .unwrap_or(authority);
            let host_only = match host_port.split_once(':') {
                Some((h, port)) => {
                    if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
                        return None;
                    }
                    h
                }
                None => host_port,
            };
            host_only.to_ascii_lowercase()
        };

        let normalized = raw_host
            .strip_prefix("www.")
            .unwrap_or(&raw_host)
            .trim_end_matches('.');
        if normalized.is_empty()
            || normalized.starts_with('.')
            || normalized.contains("..")
            || !normalized
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        {
            return None;
        }
        Some(normalized.to_owned())
    }

    /// Normalized host of a web URL (`None` for internal pages and host-less URLs).
    fn host_key(url: &str) -> Option<String> {
        if crate::url_util::is_internal_page_url(url) {
            return None;
        }
        crate::url_util::extract_host(url).and_then(|h| Self::normalize_excluded_host(&h))
    }

    /// Clamps a zoom factor to 25%..=300% in 1% steps (non-finite -> 100%).
    pub fn clamp_zoom(zoom: f64) -> f64 {
        if zoom.is_finite() { (zoom.clamp(0.25, 3.0) * 100.0).round() / 100.0 } else { 1.0 }
    }

    /// Saved zoom for exactly `url`'s host (never a parent or sibling domain); 1.0 if none.
    pub fn site_zoom(&self, url: &str) -> f64 {
        Self::host_key(url).and_then(|h| self.site_zoom.get(&h).copied()).map_or(1.0, Self::clamp_zoom)
    }

    /// Clamps and saves `zoom` for `url`'s host (not in incognito), returning the level to apply.
    pub fn set_site_zoom(&mut self, url: &str, zoom: f64) -> f64 {
        let zoom = Self::clamp_zoom(zoom);
        if let Some(host) = Self::host_key(url).filter(|_| !self.active_profile().incognito) {
            if zoom == 1.0 {
                self.site_zoom.remove(&host);
            } else {
                self.site_zoom.insert(host, zoom);
            }
        }
        zoom
    }

    /// Excludes a host or URL, returning the normalized host if newly inserted.
    pub fn add_media_controls_excluded_host(&mut self, raw: &str) -> Option<String> {
        let normalized = Self::normalize_excluded_host(raw)?;
        if self.media_controls_excluded_hosts.contains(&normalized) {
            return None;
        }
        self.media_controls_excluded_hosts.push(normalized.clone());
        Some(normalized)
    }

    /// Removes a host (raw or normalized), returning `true` if removed.
    pub fn remove_media_controls_excluded_host(&mut self, host: &str) -> bool {
        let target = Self::normalize_excluded_host(host);
        let list = &mut self.media_controls_excluded_hosts;
        let before = list.len();
        list.retain(|entry| entry != host && (target.is_none() || Self::normalize_excluded_host(entry) != target));
        list.len() != before
    }

    /// `url`'s host equals an excluded entry or is a dot-bounded subdomain of one.
    pub fn is_media_controls_excluded(&self, url: &str) -> bool {
        let Some(host) = Self::host_key(url) else {
            return false;
        };
        self.media_controls_excluded_hosts.iter().filter_map(|e| Self::normalize_excluded_host(e)).any(|entry| {
            host == entry || host.strip_suffix(&entry).is_some_and(|rest| rest.ends_with('.'))
        })
    }

    /// Returns the normalized selected app icon preset ID (`"default"` fallback).
    pub fn effective_app_icon(&self) -> &'static str {
        let trimmed = self.app_icon.trim();
        APP_ICON_PRESETS
            .iter()
            .find(|(id, _)| *id == trimmed)
            .map(|(id, _)| *id)
            .unwrap_or("default")
    }

    /// Compiles native site control scripts (YouTube ad-blocker, Control Panel for X,
    /// Control Panel for YouTube) for `host`.
    pub fn compile_site_controls_for_host(&self, host: &str) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        let adblock_on = self.active_profile().adblock_enabled
            && !crate::adblock::host_in_allowlist(host, &self.adblock_allowlist);
        if let Some(yt_ad) = crate::site_controls::compile_youtube_adblock_js(
            adblock_on && self.adblock_extra.youtube_ad_blocking,
            host,
        ) {
            parts.push(yt_ad);
        }
        if let Some(x_js) =
            crate::site_controls::compile_x_control_panel_js(&self.x_control_panel, host)
        {
            parts.push(x_js);
        }
        if let Some(yt_js) = crate::site_controls::compile_youtube_control_panel_js(
            &self.youtube_control_panel,
            host,
        ) {
            parts.push(yt_js);
        }
        if let Some(reddit_js) = crate::site_controls::compile_reddit_control_panel_js(
            &self.reddit_control_panel,
            host,
        ) {
            parts.push(reddit_js);
        }
        if let Some(px_js) =
            crate::site_controls::compile_pixiv_control_panel_js(&self.pixiv_control_panel, host)
        {
            parts.push(px_js);
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("\n"))
        }
    }

    /// Returns the number of Favorite columns to render for a given sidebar width.
    /// `None` uses adaptive sizing (`3` at `>= 270px`, `2` below); explicit values clamp to `1..=6`.
    /// Moves Spaces still using one of the earlier ready-made themes onto its replacement, and
    /// carries over any name the user gave it. Hand-edited colours are left alone.
    pub fn upgrade_themes(&mut self) {
        // (earlier name, sidebar colour, accent) in the order of `SpaceTheme::presets()`.
        const EARLIER: [(&str, u32, u32); 9] = [
            ("Midnight Indigo", 0x151930, 0x6c8cff),
            ("Obsidian Violet", 0x1d1630, 0xb17cff),
            ("Deep Ocean", 0x112430, 0x38bdf8),
            ("Forest Pine", 0x142821, 0x34d399),
            ("Warm Terracotta", 0x2c1915, 0xf97352),
            ("Slate Rose", 0x2b1926, 0xf472b6),
            ("Amber Dusk", 0x292114, 0xfbbf24),
            ("Pure OLED", 0x0d0d11, 0x94a3b8),
            ("Obsidian Black", 0x000000, 0x6c8cff),
        ];
        let presets = SpaceTheme::presets();
        for ((name, sidebar, accent), new) in EARLIER.into_iter().zip(presets) {
            for space in &mut self.spaces {
                let theme = &space.theme;
                if theme.name == name && theme.sidebar_bg == sidebar && theme.accent == accent {
                    space.theme.replace_keeping_pins(new.clone());
                }
            }
            if let Some(label) = self.theme_names.remove(name) {
                self.theme_names.insert(new.name, label);
            }
        }
    }

    /// What to call a theme in the UI.
    pub fn theme_label(&self, name: &str) -> String {
        self.theme_names
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_owned())
    }

    /// Renames a theme; an empty name (or the original one) restores the original.
    pub fn set_theme_label(&mut self, name: &str, label: &str) {
        let label: String = label.trim().chars().take(32).collect();
        if label.is_empty() || label == name {
            self.theme_names.remove(name);
        } else {
            self.theme_names.insert(name.to_owned(), label);
        }
    }

    /// The ready-made themes, followed by saved custom themes, followed by the active custom slot.
    pub fn theme_choices(&self, current: &SpaceTheme) -> Vec<SpaceTheme> {
        let mut list = SpaceTheme::presets();
        list.extend(self.saved_themes.iter().cloned());
        list.push(self.custom_theme.clone().unwrap_or_else(|| SpaceTheme {
            name: CUSTOM_THEME_NAME.to_owned(),
            ..current.clone()
        }));
        list
    }

    pub fn is_saved_theme(&self, name: &str) -> bool {
        self.saved_themes.iter().any(|t| t.name == name)
    }

    /// Saves a named copy of `theme` (keeping its Backdrop override) in `saved_themes`.
    /// Overwrites an existing saved theme with the same name (case-insensitive).
    pub fn save_custom_theme(&mut self, name: &str, theme: &SpaceTheme) -> Result<SpaceTheme, &'static str> {
        let clean: String = name.trim().chars().take(32).collect();
        if clean.is_empty() {
            return Err("Enter a theme name first");
        }
        if clean.eq_ignore_ascii_case(CUSTOM_THEME_NAME)
            || SpaceTheme::presets().iter().any(|p| p.name.eq_ignore_ascii_case(&clean))
        {
            return Err("Choose a different name than a built-in theme");
        }
        let saved = SpaceTheme {
            name: clean.clone(),
            overrides: crate::appearance::ColorOverrides {
                tile_bg: theme.overrides.tile_bg,
                ..Default::default()
            },
            ntp: Default::default(),
            ..theme.clone()
        };
        if let Some(existing) = self
            .saved_themes
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(&clean))
        {
            *existing = saved.clone();
        } else {
            self.saved_themes.push(saved.clone());
        }
        Ok(saved)
    }

    /// Deletes a user-saved custom theme by name.
    pub fn delete_saved_theme(&mut self, name: &str) -> bool {
        let before = self.saved_themes.len();
        self.saved_themes.retain(|t| t.name != name);
        self.saved_themes.len() != before
    }

    pub fn effective_favorite_icon_size(&self) -> u8 {
        self.favorite_icon_size.unwrap_or(18).clamp(14, 28)
    }

    pub fn active_space(&self) -> Option<&Space> {
        self.spaces
            .iter()
            .find(|s| s.id == self.active_space_id)
            .or_else(|| self.spaces.first())
    }

    pub fn active_space_mut(&mut self) -> Option<&mut Space> {
        let id = self.active_space_id;
        if self.spaces.iter().any(|s| s.id == id) {
            self.spaces.iter_mut().find(|s| s.id == id)
        } else {
            self.spaces.first_mut()
        }
    }

    pub fn profile(&self, id: ProfileId) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn profile_mut(&mut self, id: ProfileId) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }

    pub fn active_profile(&self) -> &Profile {
        let pid = self.active_space().map(|s| s.profile_id);
        pid.and_then(|id| self.profile(id))
            .unwrap_or(&self.profiles[0])
    }

    pub fn active_tab_id(&self) -> Option<TabId> {
        let space = self.active_space()?;
        if let Some(split) = &space.split
            && let Some(&focused) = split.panes.get(split.focused_pane)
        {
            return Some(focused);
        }
        space.active_tab
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active_tab_id().and_then(|id| self.tabs.get(&id))
    }

    /// Returns the currently visible tab ID(s) in the main browser viewport (1 active or 2..=4 split panes).
    pub fn visible_tab_ids(&self) -> Vec<TabId> {
        let Some(space) = self.active_space() else {
            return Vec::new();
        };
        if let Some(split) = &space.split
            && split.panes.len() >= 2
        {
            return split.panes.clone();
        }
        space.active_tab.into_iter().collect()
    }

    /// Alloc-free `visible_tab_ids().contains(&id)`.
    /// Engine efficiency setting: `None` = Windows decides, else forced on/off.
    pub fn efficiency_setting(&self) -> Option<bool> {
        (!self.efficiency_system).then_some(self.efficiency_mode)
    }

    pub fn is_tab_visible(&self, id: TabId) -> bool {
        let Some(space) = self.active_space() else {
            return false;
        };
        if let Some(split) = &space.split
            && split.panes.len() >= 2
        {
            return split.panes.contains(&id);
        }
        space.active_tab == Some(id)
    }

    /// The active profile's favorites in order.
    pub fn favorite_tab_ids(&self) -> Vec<TabId> {
        let profile = self.active_profile().id;
        self.favorites
            .iter()
            .filter(|f| f.profile_id == profile && self.tabs.contains_key(&f.tab_id))
            .map(|f| f.tab_id)
            .collect()
    }

    pub fn is_favorite(&self, tab_id: TabId) -> bool {
        self.favorites.iter().any(|f| f.tab_id == tab_id)
    }

    pub fn is_pinned(&self, tab_id: TabId) -> bool {
        self.spaces.iter().any(|s| s.contains_pinned_tab(tab_id))
    }

    pub fn is_persistent(&self, tab_id: TabId) -> bool {
        self.is_favorite(tab_id) || self.is_pinned(tab_id)
    }

    /// Opens a new Today tab inside `space_id` (or active space) and optionally activates it.
    pub fn open_tab(&mut self, space_id: SpaceId, url: String, title: String, activate: bool) -> TabId {
        let profile_id = self
            .spaces
            .iter()
            .find(|s| s.id == space_id)
            .map(|s| s.profile_id)
            .unwrap_or_else(|| self.active_profile().id);

        let tab = Tab::new(profile_id, url, title);
        let tab_id = tab.id;
        self.tabs.insert(tab_id, tab);

        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == space_id) {
            space.today.insert(0, tab_id);
            if activate {
                space.active_tab = Some(tab_id);
                if let Some(split) = &mut space.split {
                    if let Some(slot) = split.panes.get_mut(split.focused_pane) {
                        *slot = tab_id;
                    }
                }
            }
        }
        tab_id
    }

    pub fn open_tab_in_active_space(&mut self, url: String, title: String, activate: bool) -> TabId {
        self.open_tab(self.active_space_id, url, title, activate)
    }

    /// Activates `tab_id` in its owning Space (or current Space if it's a shared profile Favorite).
    pub fn activate_tab(&mut self, tab_id: TabId) {
        if !self.tabs.contains_key(&tab_id) {
            return;
        }
        // Stamp the tab being left too, so its idle time starts now and not when it was opened.
        let leaving = self.active_tab_id();
        let now = Utc::now();
        for id in leaving.into_iter().chain([tab_id]) {
            if let Some(tab) = self.tabs.get_mut(&id) {
                tab.last_active_at = now;
            }
        }

        // If tab belongs to a specific space's Today or Pinned list, switch to that space.
        let owning_space = self
            .spaces
            .iter()
            .find(|s| s.today.contains(&tab_id) || s.contains_pinned_tab(tab_id))
            .map(|s| s.id);

        if let Some(sid) = owning_space {
            self.active_space_id = sid;
        }

        if let Some(space) = self.active_space_mut() {
            space.active_tab = Some(tab_id);
            if let Some(split) = &mut space.split {
                if let Some(idx) = split.panes.iter().position(|&id| id == tab_id) {
                    split.focused_pane = idx;
                } else {
                    // Clicking a sidebar tab exits split view smoothly unless user chose Open in Split,
                    // keeping the active tab clean.
                    space.split = None;
                }
            }
        }
    }

    /// Closes a Today tab (archiving it for Ctrl+Shift+T) or steps away from a Pinned/Favorite tab.
    pub fn close_tab(&mut self, tab_id: TabId) -> CloseTabOutcome {
        self.close_tab_inner(tab_id, true)
    }

    /// Closes `tab_id` without switching the active viewport to another open tab
    /// (used for middle-click close so closing the active tab lands on the New Tab Page).
    pub fn close_tab_without_switching(&mut self, tab_id: TabId) -> CloseTabOutcome {
        self.close_tab_inner(tab_id, false)
    }

    fn close_tab_inner(&mut self, tab_id: TabId, switch_today_fallback: bool) -> CloseTabOutcome {
        if !self.tabs.contains_key(&tab_id) {
            return CloseTabOutcome::NotFound;
        }

        if self.is_persistent(tab_id) {
            // Clear any Space showing this persistent tab to the New Tab Page without
            // swapping to another open tab or deleting the Pinned/Favorite item.
            self.scrub_tab_refs(&[tab_id], false);
            if let Some(tab) = self.tabs.get_mut(&tab_id) {
                tab.is_loading = false;
                tab.is_playing_audio = false;
                tab.can_go_back = false;
                tab.can_go_forward = false;
            }
            return CloseTabOutcome::SwitchedAwayFromPersistent;
        }

        // Remove from Space Today list & archive it.
        let mut owning_space = self.active_space_id;
        for space in &mut self.spaces {
            if let Some(pos) = space.today.iter().position(|&id| id == tab_id) {
                owning_space = space.id;
                space.today.remove(pos);
                // Prefer the neighbouring Today tab; `scrub_tab_refs` handles splits and the rest.
                if space.active_tab == Some(tab_id)
                    && switch_today_fallback
                    && !space.split.as_ref().is_some_and(|s| s.contains(tab_id))
                    && let Some(&next) = space.today.get(pos.min(space.today.len().saturating_sub(1)))
                {
                    space.active_tab = Some(next);
                }
                break;
            }
        }

        if let Some(tab) = self.tabs.remove(&tab_id) {
            self.archived.push(ArchivedTab {
                id: Uuid::new_v4(),
                space_id: owning_space,
                profile_id: tab.profile_id,
                url: tab.url,
                title: tab.title,
                archived_at: Utc::now(),
            });
            if self.archived.len() > 250 {
                let excess = self.archived.len() - 250;
                self.archived.drain(0..excess);
            }
        }

        self.scrub_tab_refs(&[tab_id], switch_today_fallback);
        CloseTabOutcome::ArchivedToday(tab_id)
    }

    /// Removes every reference to `gone` tabs from all Spaces' splits and active slots,
    /// falling back to another tab of that Space (or the New Tab Page if `fallback` is false).
    fn scrub_tab_refs(&mut self, gone: &[TabId], fallback: bool) {
        for i in 0..self.spaces.len() {
            for &tid in gone {
                self.spaces[i].drop_split_pane(tid);
            }
            if self.spaces[i].active_tab.is_some_and(|t| gone.contains(&t)) {
                let sid = self.spaces[i].id;
                self.spaces[i].active_tab = fallback.then(|| self.pick_fallback_tab(sid, None)).flatten();
            }
        }
    }

    fn pick_fallback_tab(&self, space_id: SpaceId, exclude: Option<TabId>) -> Option<TabId> {
        let space = self.spaces.iter().find(|s| s.id == space_id)?;
        if let Some(&id) = space.today.iter().find(|&&id| Some(id) != exclude) {
            return Some(id);
        }
        let mut pinned = Vec::new();
        space.collect_pinned_tab_ids(&mut pinned);
        if let Some(&id) = pinned.iter().find(|&&id| Some(id) != exclude) {
            return Some(id);
        }
        self.favorites
            .iter()
            .find(|f| f.profile_id == space.profile_id && Some(f.tab_id) != exclude)
            .map(|f| f.tab_id)
    }

    /// Reopens the most recently archived tab (`Ctrl+Shift+T`).
    pub fn reopen_last_archived(&mut self) -> Option<TabId> {
        let entry = self.archived.pop()?;
        let target_space = if self.spaces.iter().any(|s| s.id == entry.space_id) {
            entry.space_id
        } else {
            self.active_space_id
        };
        self.active_space_id = target_space;
        Some(self.open_tab(target_space, entry.url, entry.title, true))
    }

    pub fn restore_archived(&mut self, archived_id: Uuid) -> Option<TabId> {
        let idx = self.archived.iter().position(|a| a.id == archived_id)?;
        let entry = self.archived.remove(idx);
        let target_space = if self.spaces.iter().any(|s| s.id == entry.space_id) {
            entry.space_id
        } else {
            self.active_space_id
        };
        self.active_space_id = target_space;
        Some(self.open_tab(target_space, entry.url, entry.title, true))
    }

    /// Saves a named snapshot of the active Space's Today tab URLs (or active tab URL).
    pub fn save_session_snapshot(&mut self, name: Option<String>) -> Option<SessionSnapshot> {
        let space = self.active_space()?;
        let mut urls: Vec<String> = space
            .today
            .iter()
            .filter_map(|id| self.tabs.get(id))
            .map(|t| t.url.trim().to_owned())
            .filter(|u| !u.is_empty() && u != "about:blank")
            .collect();
        if urls.is_empty()
            && let Some(active) = self.active_tab()
        {
            let u = active.url.trim();
            if !u.is_empty() && u != "about:blank" {
                urls.push(u.to_owned());
            }
        }
        if urls.is_empty() {
            return None;
        }
        let saved_at = Utc::now();
        let label = name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{} · {}",
                    space.name,
                    saved_at.with_timezone(&chrono::Local).format("%b %d %H:%M")
                )
            });
        let snap = SessionSnapshot {
            id: Uuid::new_v4(),
            name: label,
            saved_at,
            urls,
        };
        self.session_snapshots.push(snap.clone());
        if self.session_snapshots.len() > 50 {
            let excess = self.session_snapshots.len() - 50;
            self.session_snapshots.drain(0..excess);
        }
        Some(snap)
    }

    /// Opens the URLs stored in the most recent [`SessionSnapshot`] in the active Space.
    pub fn restore_last_session_snapshot(&mut self) -> Option<(String, Vec<TabId>)> {
        let snap = self.session_snapshots.last()?.clone();
        let space_id = self.active_space_id;
        let mut created = Vec::with_capacity(snap.urls.len());
        for (i, url) in snap.urls.iter().enumerate() {
            let title = crate::url_util::display_host(url);
            let activate = i + 1 == snap.urls.len();
            created.push(self.open_tab(space_id, url.clone(), title, activate));
        }
        Some((snap.name, created))
    }

    /// Pins a Today/Favorite tab into the active Space's Pinned area (or into a folder).
    pub fn pin_tab(&mut self, tab_id: TabId, folder_id: Option<FolderId>) {
        self.pin_tab_in(tab_id, self.active_space_id, folder_id);
    }

    /// [`Self::pin_tab`] into a given Space.
    pub fn pin_tab_in(&mut self, tab_id: TabId, space_id: SpaceId, folder_id: Option<FolderId>) {
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            if tab.pinned_url.is_none() {
                tab.pinned_url = Some(tab.url.clone());
            }
        } else {
            return;
        }
        self.favorites.retain(|f| f.tab_id != tab_id);
        for space in &mut self.spaces {
            space.today.retain(|&id| id != tab_id);
            remove_tab_from_nodes(&mut space.pinned, tab_id);
        }
        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == space_id) {
            let node = SidebarNode::Tab { tab_id };
            match folder_id {
                Some(fid) => space.add_node_to_folder(fid, node),
                None => space.pinned.push(node),
            }
        }
    }

    /// Unpins a Pinned tab back to Today in the active Space.
    pub fn unpin_tab(&mut self, tab_id: TabId) {
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            tab.pinned_url = None;
        } else {
            return;
        }
        let mut target_space = None;
        for space in &mut self.spaces {
            if remove_tab_from_nodes(&mut space.pinned, tab_id) {
                target_space = Some(space.id);
            }
        }
        let sid = target_space.unwrap_or(self.active_space_id);
        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == sid)
            && !space.today.contains(&tab_id)
        {
            space.today.insert(0, tab_id);
        }
    }

    /// Promotes a tab to the top-of-sidebar Favorites grid for the active Space's Profile.
    pub fn promote_to_favorite(&mut self, tab_id: TabId) {
        let profile_id = self.active_profile().id;
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            tab.profile_id = profile_id;
            if tab.pinned_url.is_none() {
                tab.pinned_url = Some(tab.url.clone());
            }
        } else {
            return;
        }
        for space in &mut self.spaces {
            space.today.retain(|&id| id != tab_id);
            remove_tab_from_nodes(&mut space.pinned, tab_id);
        }
        if !self.favorites.iter().any(|f| f.tab_id == tab_id) {
            self.favorites.push(Favorite { tab_id, profile_id });
        }
    }

    /// Demotes a Favorite back into the active Space's Today list.
    pub fn demote_favorite(&mut self, tab_id: TabId) {
        self.favorites.retain(|f| f.tab_id != tab_id);
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            tab.pinned_url = None;
        }
        if let Some(space) = self.active_space_mut()
            && !space.today.contains(&tab_id)
        {
            space.today.insert(0, tab_id);
        }
    }

    /// Resets a drifted Pinned/Favorite tab back to its saved `pinned_url`, returning it.
    pub fn reset_pinned_tab_to_origin(&mut self, tab_id: TabId) -> Option<String> {
        let tab = self.tabs.get_mut(&tab_id)?;
        let origin = match tab
            .pinned_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            Some(u) => u.to_owned(),
            None => {
                let fallback = tab.url.clone();
                tab.pinned_url = Some(fallback.clone());
                fallback
            }
        };
        tab.url = origin.clone();
        tab.is_loading = true;
        Some(origin)
    }

    pub fn create_folder(
        &mut self,
        space_id: SpaceId,
        name: String,
        parent_folder: Option<FolderId>,
    ) -> FolderId {
        let id = FolderId::new();
        let folder = SidebarNode::Folder {
            id,
            name,
            icon: "📁".to_owned(),
            collapsed: false,
            children: Vec::new(),
        };
        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == space_id) {
            match parent_folder {
                Some(pf) => space.add_node_to_folder(pf, folder),
                None => space.pinned.push(folder),
            }
        }
        id
    }

    pub fn toggle_folder(&mut self, space_id: SpaceId, folder_id: FolderId) {
        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == space_id) {
            space.toggle_folder(folder_id);
        }
    }

    /// Renames a pinned folder (at any depth); rejects blank names.
    pub fn rename_folder(&mut self, space_id: SpaceId, folder_id: FolderId, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        self.spaces
            .iter_mut()
            .find(|s| s.id == space_id)
            .is_some_and(|space| rename_folder_in(&mut space.pinned, folder_id, name))
    }

    /// Sets a tab's custom title override; a blank title clears it.
    pub fn set_tab_custom_title(&mut self, tab_id: TabId, title: &str) {
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            let title = title.trim();
            tab.custom_title = (!title.is_empty()).then(|| title.to_owned());
        }
    }

    /// Opens a new Today tab with the same URL right after `tab_id` in its owning Space.
    pub fn duplicate_tab(&mut self, tab_id: TabId) -> Option<TabId> {
        let tab = self.tabs.get(&tab_id)?;
        let (url, title) = (tab.url.clone(), tab.title.clone());
        let space_id = self
            .spaces
            .iter()
            .find(|s| s.today.contains(&tab_id) || s.contains_pinned_tab(tab_id))
            .map_or(self.active_space_id, |s| s.id);
        let new_id = self.open_tab(space_id, url, title, true);
        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == space_id)
            && space.today.contains(&tab_id)
        {
            space.today.retain(|&id| id != new_id);
            let pos = space.today.iter().position(|&id| id == tab_id).unwrap_or(0);
            space.today.insert(pos + 1, new_id);
        }
        self.activate_tab(new_id);
        Some(new_id)
    }

    /// Today tabs in `tab_id`'s Space that "Close Other Tabs" (`below == false`) or
    /// "Close Tabs Below" (`below == true`) would close. Pinned tabs and Favorites are never included;
    /// for a pinned tab, every Today tab counts as "below".
    pub fn today_tabs_to_close(&self, tab_id: TabId, below: bool) -> Vec<TabId> {
        let Some(space) = self
            .spaces
            .iter()
            .find(|s| s.today.contains(&tab_id) || s.contains_pinned_tab(tab_id))
            .or_else(|| self.active_space())
        else {
            return Vec::new();
        };
        let start = match space.today.iter().position(|&id| id == tab_id) {
            Some(pos) if below => pos + 1,
            _ => 0,
        };
        space.today[start..]
            .iter()
            .copied()
            .filter(|&id| id != tab_id && !self.is_persistent(id))
            .collect()
    }

    /// Today tabs above `tab_id` that "Close Tabs Above" would close (mirror of
    /// `today_tabs_to_close(_, true)`). A pinned tab sits above every Today tab, so it has none.
    pub fn today_tabs_above(&self, tab_id: TabId) -> Vec<TabId> {
        let Some(space) = self.spaces.iter().find(|s| s.today.contains(&tab_id)) else {
            return Vec::new();
        };
        let pos = space.today.iter().position(|&id| id == tab_id).unwrap_or(0);
        space.today[..pos]
            .iter()
            .copied()
            .filter(|&id| !self.is_persistent(id))
            .collect()
    }

    /// Deletes a pinned folder while lifting its children into the parent node list.
    pub fn delete_folder(&mut self, space_id: SpaceId, folder_id: FolderId) {
        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == space_id) {
            remove_folder_lifting_children(&mut space.pinned, folder_id);
        }
        self.live_folders.retain(|f| f.folder_id != folder_id);
    }

    /// Moves a Favorite directly into the active Space's Pinned section.
    pub fn move_favorite_to_pinned(&mut self, tab_id: TabId) {
        self.pin_tab(tab_id, None);
    }

    /// Promotes or reorders a tab in Favorites for the active Space's Profile, optionally before `before_tab`.
    pub fn promote_to_favorite_at(&mut self, tab_id: TabId, before_tab: Option<TabId>) {
        if before_tab == Some(tab_id) || !self.tabs.contains_key(&tab_id) {
            return;
        }
        let profile_id = self.active_profile().id;
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            tab.profile_id = profile_id;
            if tab.pinned_url.is_none() {
                tab.pinned_url = Some(tab.url.clone());
            }
        }
        self.favorites.retain(|f| f.tab_id != tab_id);
        for space in &mut self.spaces {
            space.today.retain(|&id| id != tab_id);
            remove_tab_from_nodes(&mut space.pinned, tab_id);
        }
        let fav = Favorite { tab_id, profile_id };
        if let Some(target) = before_tab
            && let Some(pos) = self.favorites.iter().position(|f| f.tab_id == target)
        {
            self.favorites.insert(pos, fav);
        } else {
            self.favorites.push(fav);
        }
    }

    /// Moves or reorders a tab into the active Space's Pinned section (optionally in a folder or before `before_tab`).
    pub fn move_tab_to_pinned(
        &mut self,
        tab_id: TabId,
        folder_id: Option<FolderId>,
        before_tab: Option<TabId>,
    ) {
        if before_tab == Some(tab_id) || !self.tabs.contains_key(&tab_id) {
            return;
        }
        if let Some(tab) = self.tabs.get_mut(&tab_id)
            && tab.pinned_url.is_none()
        {
            tab.pinned_url = Some(tab.url.clone());
        }
        self.favorites.retain(|f| f.tab_id != tab_id);
        for space in &mut self.spaces {
            space.today.retain(|&id| id != tab_id);
            remove_tab_from_nodes(&mut space.pinned, tab_id);
        }
        if let Some(space) = self.active_space_mut() {
            let node = SidebarNode::Tab { tab_id };
            if let Some(target) = before_tab {
                if let Some(pending) = insert_node_before_tab(&mut space.pinned, target, node) {
                    match folder_id {
                        Some(fid) => space.add_node_to_folder(fid, pending),
                        None => space.pinned.push(pending),
                    }
                }
            } else {
                match folder_id {
                    Some(fid) => space.add_node_to_folder(fid, node),
                    None => space.pinned.push(node),
                }
            }
        }
    }

    /// Moves or reorders a tab into the active Space's Today section, optionally before `before_tab`.
    pub fn move_tab_to_today(&mut self, tab_id: TabId, before_tab: Option<TabId>) {
        if before_tab == Some(tab_id) || !self.tabs.contains_key(&tab_id) {
            return;
        }
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            tab.pinned_url = None;
        }
        self.favorites.retain(|f| f.tab_id != tab_id);
        for space in &mut self.spaces {
            remove_tab_from_nodes(&mut space.pinned, tab_id);
            space.today.retain(|&id| id != tab_id);
        }
        if let Some(space) = self.active_space_mut() {
            if let Some(target) = before_tab
                && let Some(pos) = space.today.iter().position(|&id| id == target)
            {
                space.today.insert(pos, tab_id);
            } else {
                space.today.push(tab_id);
            }
        }
    }

    /// Unpins/demotes a tab if needed and closes/archives it completely.
    pub fn close_and_unpin_tab(&mut self, tab_id: TabId) -> CloseTabOutcome {
        self.favorites.retain(|f| f.tab_id != tab_id);
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            tab.pinned_url = None;
        }
        for space in &mut self.spaces {
            remove_tab_from_nodes(&mut space.pinned, tab_id);
        }
        self.close_tab(tab_id)
    }

    pub fn is_top_bar_item_visible(&self, item: TopBarItem) -> bool {
        !self.hidden_top_bar_items.contains(&item)
    }

    pub fn set_top_bar_item_visible(&mut self, item: TopBarItem, visible: bool) {
        if visible {
            self.hidden_top_bar_items.retain(|&x| x != item);
        } else if !self.hidden_top_bar_items.contains(&item) {
            self.hidden_top_bar_items.push(item);
        }
    }

    pub fn reset_top_bar_items(&mut self) {
        self.hidden_top_bar_items.clear();
    }

    /// Clears all Today tabs in `space_id` (except tabs currently pinned/favorited), returning their IDs.
    pub fn clear_today_tabs(&mut self, space_id: SpaceId) -> Vec<TabId> {
        let Some(space) = self.spaces.iter_mut().find(|s| s.id == space_id) else {
            return Vec::new();
        };
        let to_clear = std::mem::take(&mut space.today);
        let now = Utc::now();
        for &tab_id in &to_clear {
            if let Some(tab) = self.tabs.remove(&tab_id) {
                self.archived.push(ArchivedTab {
                    id: Uuid::new_v4(),
                    space_id,
                    profile_id: tab.profile_id,
                    url: tab.url,
                    title: tab.title,
                    archived_at: now,
                });
            }
        }
        self.scrub_tab_refs(&to_clear, true);
        if let Some(fallback) = self.pick_fallback_tab(space_id, None)
            && let Some(space) = self.spaces.iter_mut().find(|s| s.id == space_id)
            && space.active_tab.is_none()
        {
            space.active_tab = Some(fallback);
        }
        to_clear
    }

    /// Toggles Split View with `other_tab_id`, or creates a new blank/search pane if `None`.
    pub fn toggle_split_with_tab(&mut self, other_tab_id: Option<TabId>) -> Option<TabId> {
        if other_tab_id.is_some_and(|id| !self.tabs.contains_key(&id)) {
            return None;
        }
        let active_id = self.active_tab_id();
        let space = self.active_space_mut()?;

        // If no target specified and already in split, exit split cleanly.
        if other_tab_id.is_none() && space.split.is_some() {
            if let Some(split) = space.split.take()
                && let Some(&focused) = split.panes.get(split.focused_pane)
            {
                space.active_tab = Some(focused);
            }
            return None;
        }

        let second_id = match other_tab_id {
            Some(id) => id,
            None => {
                let url = "https://duckduckgo.com".to_owned();
                let tid = self.open_tab(self.active_space_id, url, "New Split Pane".to_owned(), false);
                tid
            }
        };

        let space = self.active_space_mut()?;
        if space.split.as_ref().is_some_and(|s| s.contains(second_id)) {
            space.drop_split_pane(second_id);
        } else if let Some(split) = &mut space.split {
            split.add_pane(second_id);
        } else if let Some(first) = active_id.or(space.active_tab) {
            if first != second_id {
                space.split = Some(SplitLayout::new(first, second_id));
                space.active_tab = Some(second_id);
            }
        } else {
            space.active_tab = Some(second_id);
        }
        Some(second_id)
    }

    pub fn focus_split_pane(&mut self, pane_idx: usize) {
        if let Some(space) = self.active_space_mut()
            && let Some(split) = &mut space.split
            && pane_idx < split.panes.len()
        {
            split.focused_pane = pane_idx;
            space.active_tab = Some(split.panes[pane_idx]);
        }
    }

    pub fn close_split_pane(&mut self, tab_id: TabId) {
        if let Some(space) = self.active_space_mut() {
            space.drop_split_pane(tab_id);
        }
    }

    pub fn swap_split_panes(&mut self) {
        if let Some(space) = self.active_space_mut()
            && let Some(split) = &mut space.split
            && split.panes.len() >= 2
        {
            let a = split.focused_pane.min(split.panes.len() - 1);
            let b = (a + 1) % split.panes.len();
            split.swap_panes(a, b);
        }
    }

    pub fn switch_space(&mut self, space_id: SpaceId) {
        if self.spaces.iter().any(|s| s.id == space_id) {
            self.active_space_id = space_id;
        }
    }

    pub fn cycle_space(&mut self, delta: isize) {
        if self.spaces.is_empty() {
            return;
        }
        let cur = self
            .spaces
            .iter()
            .position(|s| s.id == self.active_space_id)
            .unwrap_or(0) as isize;
        let len = self.spaces.len() as isize;
        let next = (cur + delta).rem_euclid(len) as usize;
        self.active_space_id = self.spaces[next].id;
    }

    pub fn create_space(
        &mut self,
        name: String,
        icon: String,
        profile_id: ProfileId,
        theme: SpaceTheme,
    ) -> SpaceId {
        let space = Space {
            id: SpaceId::new(),
            name,
            icon,
            profile_id,
            theme,
            pinned: Vec::new(),
            today: Vec::new(),
            active_tab: None,
            split: None,
        };
        let id = space.id;
        self.spaces.push(space);
        self.active_space_id = id;
        id
    }

    /// Deletes `space_id` if another Space remains, cleaning unreferenced tabs and dangling references.
    pub fn delete_space(&mut self, space_id: SpaceId) -> DeleteSpaceOutcome {
        if self.spaces.len() <= 1 {
            return DeleteSpaceOutcome::CannotDeleteLastSpace;
        }
        let Some(idx) = self.spaces.iter().position(|s| s.id == space_id) else {
            return DeleteSpaceOutcome::NotFound;
        };

        let removed_space = self.spaces.remove(idx);
        let name = removed_space.name.clone();

        // Collect candidates only from Today and Pinned (never active_tab/split because Favorites can appear there).
        let mut raw_candidates = removed_space.today.clone();
        removed_space.collect_pinned_tab_ids(&mut raw_candidates);
        let mut seen = HashSet::with_capacity(raw_candidates.len());
        let mut candidates = Vec::with_capacity(raw_candidates.len());
        for tid in raw_candidates {
            if seen.insert(tid) {
                candidates.push(tid);
            }
        }

        let mut still_referenced = HashSet::new();
        let mut pinned_buf = Vec::new();
        for space in &self.spaces {
            still_referenced.extend(space.today.iter().copied());
            pinned_buf.clear();
            space.collect_pinned_tab_ids(&mut pinned_buf);
            still_referenced.extend(pinned_buf.iter().copied());
        }

        let mut removed_tabs = Vec::new();
        for tid in candidates {
            if !self.is_favorite(tid)
                && !still_referenced.contains(&tid)
                && self.tabs.remove(&tid).is_some()
            {
                removed_tabs.push(tid);
            }
        }

        self.scrub_tab_refs(&removed_tabs, true);

        let active_space_changed = if self.active_space_id == space_id
            || !self.spaces.iter().any(|s| s.id == self.active_space_id)
        {
            self.active_space_id = self.spaces[idx.saturating_sub(1)].id;
            true
        } else {
            false
        };

        DeleteSpaceOutcome::Deleted {
            name,
            removed_tabs,
            active_space_changed,
        }
    }

    pub fn create_profile(&mut self, name: String, incognito: bool) -> ProfileId {
        let sanitized: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let webview_profile = if sanitized.is_empty() {
            format!("Profile_{}", self.profiles.len() + 1)
        } else {
            format!("{sanitized}_{}", self.profiles.len() + 1)
        };
        let profile = Profile {
            id: ProfileId::new(),
            name,
            webview_profile,
            incognito,
            search_engine: SearchEngine::Google,
            adblock_enabled: true,
            auto_archive_hours: 12,
        };
        let id = profile.id;
        self.profiles.push(profile);
        id
    }

    /// Deletes `profile_id` if another Profile remains, reassigning Spaces, Tabs, Favorites,
    /// and archived tabs to a remaining Profile and dropping extensions tied to the removed one.
    pub fn delete_profile(&mut self, profile_id: ProfileId) -> DeleteProfileOutcome {
        if self.profiles.len() <= 1 {
            return DeleteProfileOutcome::CannotDeleteLastProfile;
        }
        let Some(idx) = self.profiles.iter().position(|p| p.id == profile_id) else {
            return DeleteProfileOutcome::NotFound;
        };

        let active_profile_changed = self.active_profile().id == profile_id;
        let removed = self.profiles.remove(idx);
        let fallback_profile_id = self.profiles[idx.min(self.profiles.len() - 1)].id;

        for space in &mut self.spaces {
            if space.profile_id == profile_id {
                space.profile_id = fallback_profile_id;
            }
        }

        let mut reassigned_tabs = Vec::new();
        for (&tid, tab) in &mut self.tabs {
            if tab.profile_id == profile_id {
                tab.profile_id = fallback_profile_id;
                reassigned_tabs.push(tid);
            }
        }

        for fav in &mut self.favorites {
            if fav.profile_id == profile_id {
                fav.profile_id = fallback_profile_id;
            }
        }

        for entry in &mut self.archived {
            if entry.profile_id == profile_id {
                entry.profile_id = fallback_profile_id;
            }
        }

        self.extensions.retain(|e| e.profile_id != profile_id);

        DeleteProfileOutcome::Deleted {
            name: removed.name,
            fallback_profile_id,
            reassigned_tabs,
            active_profile_changed,
        }
    }

    pub fn record_history(&mut self, url: &str, title: &str) {
        if url.is_empty() || url.starts_with("about:") {
            return;
        }
        if self.active_profile().incognito {
            return;
        }
        let now = Utc::now();
        if let Some(last) = self.history.last_mut()
            && last.url == url
        {
            if !title.trim().is_empty() {
                last.title = title.to_owned();
            }
            last.visited_at = now;
            last.visit_count += 1;
            return;
        }
        self.history.push(HistoryEntry {
            url: url.to_owned(),
            title: title.to_owned(),
            visited_at: now,
            visit_count: 1,
        });
        if self.history.len() > 5000 {
            let excess = self.history.len() - 5000;
            self.history.drain(0..excess);
        }
    }

    /// Title-only update (no real navigation): refreshes the last entry's title without
    /// counting another visit; falls back to [`Self::record_history`] if it is a different URL.
    pub fn update_history_title(&mut self, url: &str, title: &str) {
        let incognito = self.active_profile().incognito;
        match self.history.last_mut() {
            Some(last) if last.url == url && !incognito => {
                if !title.trim().is_empty() {
                    last.title = title.to_owned();
                }
            }
            _ => self.record_history(url, title),
        }
    }

    /// Merges imported browser history entries, deduplicating by URL and capping at 5000 items.
    pub fn merge_imported_history(&mut self, incoming: Vec<HistoryEntry>) -> (usize, usize) {
        let mut by_url: HashMap<String, usize> = HashMap::new();
        for (idx, existing) in self.history.iter().enumerate() {
            by_url.insert(existing.url.clone(), idx);
        }

        let mut added = 0_usize;
        let mut updated = 0_usize;

        for mut entry in incoming {
            let trimmed = entry.url.trim();
            if trimmed.is_empty()
                || (!trimmed.starts_with("http://") && !trimmed.starts_with("https://"))
            {
                continue;
            }
            if trimmed.len() != entry.url.len() {
                entry.url = trimmed.to_owned();
            }

            if let Some(&idx) = by_url.get(&entry.url) {
                let cur = &mut self.history[idx];
                let mut changed = false;
                if cur.title.trim().is_empty() && !entry.title.trim().is_empty() {
                    cur.title = entry.title;
                    changed = true;
                }
                if entry.visited_at > cur.visited_at {
                    cur.visited_at = entry.visited_at;
                    changed = true;
                }
                if entry.visit_count > cur.visit_count {
                    cur.visit_count = entry.visit_count;
                    changed = true;
                }
                if changed {
                    updated += 1;
                }
            } else {
                let next_idx = self.history.len();
                by_url.insert(entry.url.clone(), next_idx);
                self.history.push(entry);
                added += 1;
            }
        }

        self.history.sort_by_key(|e| e.visited_at);
        if self.history.len() > 5000 {
            let excess = self.history.len() - 5000;
            self.history.drain(0..excess);
        }
        (added, updated)
    }

    /// Removes all history entries matching `url`.
    pub fn delete_history_url(&mut self, url: &str) -> bool {
        let before = self.history.len();
        self.history.retain(|e| e.url != url);
        self.history.len() < before
    }

    pub fn boost_for_host(&self, host: &str) -> Option<&Boost> {
        let norm = host.trim().to_ascii_lowercase();
        let stripped = norm.strip_prefix("www.").unwrap_or(&norm);
        self.boosts.iter().find(|b| {
            let bh = b.host.trim().to_ascii_lowercase();
            bh == norm || bh == stripped
        })
    }

    pub fn upsert_boost_for_host(
        &mut self,
        host: &str,
        enabled: bool,
        css: String,
        js: String,
        tint: BoostTint,
    ) {
        let Some(clean_host) = boost_host_key(host) else {
            return;
        };
        if let Some(existing) = self.boosts.iter_mut().find(|b| b.host == clean_host) {
            existing.enabled = enabled;
            existing.css = css;
            existing.js = js;
            existing.tint = tint;
        } else {
            self.boosts.push(Boost {
                id: BoostId::new(),
                host: clean_host,
                enabled,
                css,
                js,
                zapped_selectors: Vec::new(),
                tint,
                visual: BoostVisual::default(),
            });
        }
    }

    pub fn add_zapped_selector(&mut self, host: &str, selector: String) {
        let Some(clean_host) = boost_host_key(host) else {
            return;
        };
        if let Some(existing) = self.boosts.iter_mut().find(|b| b.host == clean_host) {
            existing.enabled = true;
            // ponytail: fixed cap so a page cannot grow persisted boost data without bound.
            if existing.zapped_selectors.len() < 500 && !existing.zapped_selectors.contains(&selector) {
                existing.zapped_selectors.push(selector);
            }
        } else {
            self.boosts.push(Boost {
                id: BoostId::new(),
                host: clean_host,
                enabled: true,
                css: String::new(),
                js: String::new(),
                zapped_selectors: vec![selector],
                tint: BoostTint::None,
                visual: BoostVisual::default(),
            });
        }
    }

    /// Sets Boost Studio visual overrides for `host`, creating an enabled Boost if needed.
    pub fn set_boost_visual(&mut self, host: &str, visual: BoostVisual) {
        let Some(clean_host) = boost_host_key(host) else {
            return;
        };
        if let Some(existing) = self.boosts.iter_mut().find(|b| b.host == clean_host) {
            existing.visual = visual;
        } else {
            self.boosts.push(Boost {
                id: BoostId::new(),
                host: clean_host,
                enabled: true,
                css: String::new(),
                js: String::new(),
                zapped_selectors: Vec::new(),
                tint: BoostTint::None,
                visual,
            });
        }
    }

    pub fn remove_zapped_selector(&mut self, host: &str, selector: &str) {
        let norm = host.trim().to_ascii_lowercase();
        let clean_host = norm.strip_prefix("www.").unwrap_or(&norm);
        if let Some(existing) = self.boosts.iter_mut().find(|b| b.host == clean_host) {
            existing.zapped_selectors.retain(|s| s != selector);
        }
    }

    pub fn userscripts_for_host(&self, host: &str) -> Vec<&Userscript> {
        self.userscripts
            .iter()
            .filter(|u| u.enabled && host_matches_pattern(host, &u.host_pattern))
            .collect()
    }

    /// Fingerprint of everything `rebuild_adblock_engine` reads, so callers can skip
    /// a rebuild (re-reading and re-parsing every filter list) when nothing relevant changed.
    pub fn adblock_source_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.active_profile().adblock_enabled.hash(&mut h);
        self.adblock_rules.hash(&mut h);
        self.adblock_allowlist.hash(&mut h);
        self.adblock_extra.block_popups.hash(&mut h);
        self.adblock_extra.cosmetic_filtering.hash(&mut h);
        self.adblock_extra.level.hash(&mut h);
        self.adblock_extra.site_levels.hash(&mut h);
        for s in &self.filter_subscriptions {
            (&s.url, s.enabled, s.cache_fingerprint()).hash(&mut h);
        }
        h.finish()
    }

    pub fn rebuild_adblock_engine(&self) -> AdblockEngine {
        self.adblock_build_job(true)()
    }

    /// Owns everything the build reads, so the slow part (reading and parsing ~36 MB of
    /// filter lists, ~0.6 s) can run off the UI thread. `with_lists: false` builds only the
    /// user's own rules and allowlist (milliseconds) and gets source key 0, so the next
    /// `sync_adblock_to_engine` still sees it as stale and builds the full engine.
    pub fn adblock_build_job(&self, with_lists: bool) -> impl FnOnce() -> AdblockEngine + Send + 'static {
        let key = if with_lists { self.adblock_source_key() } else { 0 };
        let enabled = self.active_profile().adblock_enabled;
        let subs: Vec<_> = if enabled && with_lists {
            self.filter_subscriptions.iter().filter(|s| s.enabled).cloned().collect()
        } else {
            Vec::new()
        };
        let light_subs: Vec<_> = if self.adblock_extra.uses_light() {
            subs.iter()
                .filter(|s| crate::filter_lists::LIGHT_LISTS.contains(&s.url.as_str()))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let (level, site_levels) = (self.adblock_extra.level, self.adblock_extra.site_levels.clone());
        let rules = self.adblock_rules.clone();
        let allowlist = self.adblock_allowlist.clone();
        let (block_popups, cosmetic) =
            (self.adblock_extra.block_popups, self.adblock_extra.cosmetic_filtering);
        move || {
            let load_lists = |subs: &[crate::filter_lists::FilterSubscription]| -> Vec<crate::adblock::FilterList> {
                subs.iter()
                    .filter_map(|s| {
                        Some(crate::adblock::FilterList { text: s.load_cached()?, trusted: s.is_trusted() })
                    })
                    .collect()
            };
            let load = || load_lists(&subs);
            let prints: Vec<String> = subs.iter().filter_map(|s| s.cache_fingerprint()).collect();
            let mut engine = if with_lists && !prints.is_empty() {
                AdblockEngine::with_lists_cached_fp(enabled, &rules, &allowlist, &prints.join("
"), load)
            } else {
                AdblockEngine::with_lists_debug(enabled, &rules, &allowlist, &[], false)
            }
            .with_source_key(key);
            engine.set_options(block_popups, cosmetic);
            engine.set_levels(level, &site_levels);
            if !light_subs.is_empty() {
                let prints: Vec<String> =
                    light_subs.iter().filter_map(|s| s.cache_fingerprint()).collect();
                engine.load_light_lists(&prints.join("|"), || load_lists(&light_subs));
            }
            engine
        }
    }

    /// Returns all persisted extensions belonging to `profile_id`.
    pub fn extensions_for_profile(&self, profile_id: ProfileId) -> Vec<&InstalledExtension> {
        self.extensions
            .iter()
            .filter(|e| e.profile_id == profile_id)
            .collect()
    }

    /// Inserts or updates an extension keyed by `(profile_id, runtime_id)`.
    pub fn upsert_extension(&mut self, ext: InstalledExtension) {
        if let Some(existing) = self
            .extensions
            .iter_mut()
            .find(|e| e.profile_id == ext.profile_id && e.runtime_id == ext.runtime_id)
        {
            *existing = ext;
        } else {
            self.extensions.push(ext);
        }
    }

    /// Updates the enabled state of `(profile_id, runtime_id)`, returning `true` if found.
    pub fn set_extension_enabled(
        &mut self,
        profile_id: ProfileId,
        runtime_id: &str,
        enabled: bool,
    ) -> bool {
        if let Some(ext) = self
            .extensions
            .iter_mut()
            .find(|e| e.profile_id == profile_id && e.runtime_id == runtime_id)
        {
            ext.enabled = enabled;
            true
        } else {
            false
        }
    }

    /// Updates the toolbar-pin state of `(profile_id, runtime_id)`, returning `true` if found.
    pub fn set_extension_user_scripts(
        &mut self,
        profile_id: ProfileId,
        runtime_id: &str,
        allowed: bool,
    ) -> bool {
        let Some(ext) = self
            .extensions
            .iter_mut()
            .find(|e| e.profile_id == profile_id && e.runtime_id == runtime_id)
        else {
            return false;
        };
        ext.user_scripts_allowed = allowed;
        true
    }

    pub fn set_extension_pinned(
        &mut self,
        profile_id: ProfileId,
        runtime_id: &str,
        pinned: bool,
    ) -> bool {
        if let Some(ext) = self
            .extensions
            .iter_mut()
            .find(|e| e.profile_id == profile_id && e.runtime_id == runtime_id)
        {
            ext.pinned_to_toolbar = pinned;
            true
        } else {
            false
        }
    }

    /// Removes `(profile_id, runtime_id)` from persisted extensions and returns it if found.
    pub fn remove_extension(
        &mut self,
        profile_id: ProfileId,
        runtime_id: &str,
    ) -> Option<InstalledExtension> {
        let idx = self
            .extensions
            .iter()
            .position(|e| e.profile_id == profile_id && e.runtime_id == runtime_id)?;
        Some(self.extensions.remove(idx))
    }

    /// Matches `url` against enabled Air Traffic Control rules whose target Space still exists.
    pub fn match_air_traffic_space(&self, url: &str) -> Option<SpaceId> {
        let url_trimmed = url.trim();
        if url_trimmed.is_empty() || crate::url_util::is_internal_page_url(url_trimmed) {
            return None;
        }
        let url_lower = url_trimmed.to_ascii_lowercase();
        let parsed = url::Url::parse(url_trimmed).ok().or_else(|| {
            if !url_lower.contains("://")
                && !url_lower.starts_with("about:")
                && !url_lower.starts_with("arona:")
            {
                url::Url::parse(&format!("https://{url_trimmed}")).ok()
            } else {
                None
            }
        });
        let host_lower = parsed
            .as_ref()
            .and_then(|u| u.host_str())
            .map(|h| h.to_ascii_lowercase());
        let path_lower = parsed
            .as_ref()
            .map(|u| u.path().to_ascii_lowercase())
            .unwrap_or_default();

        for rule in &self.air_traffic_rules {
            if !rule.enabled || !self.spaces.iter().any(|s| s.id == rule.target_space_id) {
                continue;
            }
            if air_traffic_pattern_matches(
                &rule.pattern,
                &url_lower,
                host_lower.as_deref(),
                &path_lower,
            ) {
                return Some(rule.target_space_id);
            }
        }
        None
    }

    /// Returns the stored permission decision for `(host, kind)`, defaulting to `Ask`.
    pub fn site_permission(&self, host: &str, kind: SitePermissionKind) -> PermissionDecision {
        let key = host.trim().to_ascii_lowercase();
        if key.is_empty() {
            return PermissionDecision::Ask;
        }
        self.site_permissions
            .get(&key)
            .and_then(|m| m.get(&kind).copied())
            .unwrap_or(PermissionDecision::Ask)
    }

    /// Updates `(host, kind)` permission decision, pruning `Ask` entries and empty host maps.
    pub fn set_site_permission(
        &mut self,
        host: &str,
        kind: SitePermissionKind,
        decision: PermissionDecision,
    ) {
        let key = host.trim().to_ascii_lowercase();
        if key.is_empty() {
            return;
        }
        if decision == PermissionDecision::Ask {
            if let Some(perms) = self.site_permissions.get_mut(&key) {
                perms.remove(&kind);
                if perms.is_empty() {
                    self.site_permissions.remove(&key);
                }
            }
        } else {
            self.site_permissions
                .entry(key)
                .or_default()
                .insert(kind, decision);
        }
    }

    /// Moves `tab_id` cleanly from its current Space into `target_space_id`, preserving pinned/today status.
    pub fn move_tab_to_space(&mut self, tab_id: TabId, target_space_id: SpaceId) -> bool {
        let Some(target_profile_id) = self
            .spaces
            .iter()
            .find(|s| s.id == target_space_id)
            .map(|s| s.profile_id)
        else {
            return false;
        };
        if !self.tabs.contains_key(&tab_id) {
            return false;
        }
        let Some(source_space_id) = self
            .spaces
            .iter()
            .find(|s| s.today.contains(&tab_id) || s.contains_pinned_tab(tab_id))
            .map(|s| s.id)
        else {
            return false;
        };
        if source_space_id == target_space_id {
            return false;
        }

        let mut was_pinned = false;
        let mut source_needs_fallback = false;
        if let Some(source) = self.spaces.iter_mut().find(|s| s.id == source_space_id) {
            was_pinned = remove_tab_from_nodes(&mut source.pinned, tab_id);
            source.today.retain(|&id| id != tab_id);
            source.drop_split_pane(tab_id);
            if source.active_tab == Some(tab_id) {
                source.active_tab = None;
                source_needs_fallback = true;
            }
        }
        if source_needs_fallback {
            let fallback = self.pick_fallback_tab(source_space_id, Some(tab_id));
            if let Some(source) = self.spaces.iter_mut().find(|s| s.id == source_space_id) {
                source.active_tab = fallback;
            }
        }

        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            tab.profile_id = target_profile_id;
            tab.last_active_at = Utc::now();
            if was_pinned && tab.pinned_url.is_none() {
                tab.pinned_url = Some(tab.url.clone());
            }
        }

        if let Some(target) = self.spaces.iter_mut().find(|s| s.id == target_space_id) {
            if was_pinned {
                target.pinned.push(SidebarNode::Tab { tab_id });
            } else if !target.today.contains(&tab_id) {
                target.today.insert(0, tab_id);
            }
            target.active_tab = Some(tab_id);
            if let Some(split) = &mut target.split {
                if let Some(idx) = split.panes.iter().position(|&id| id == tab_id) {
                    split.focused_pane = idx;
                } else {
                    target.split = None;
                }
            }
        }
        true
    }

    pub fn create_easel(&mut self, title: impl Into<String>) -> EaselId {
        let id = Uuid::new_v4();
        let raw_title = title.into();
        let clean = if raw_title.trim().is_empty() {
            "Untitled Easel".to_owned()
        } else {
            raw_title
        };
        self.easels.push(EaselBoard {
            id,
            title: clean,
            cards: Vec::new(),
            updated_at: Utc::now(),
        });
        id
    }

    pub fn delete_easel(&mut self, id: EaselId) -> bool {
        let before = self.easels.len();
        self.easels.retain(|e| e.id != id);
        self.easels.len() < before
    }

    pub fn add_easel_card(&mut self, easel_id: EaselId, card: EaselCard) -> bool {
        if let Some(easel) = self.easels.iter_mut().find(|e| e.id == easel_id) {
            easel.cards.push(card);
            easel.updated_at = Utc::now();
            true
        } else {
            false
        }
    }

    pub fn delete_easel_card(&mut self, easel_id: EaselId, card_id: EaselCardId) -> bool {
        if let Some(easel) = self.easels.iter_mut().find(|e| e.id == easel_id) {
            let before = easel.cards.len();
            easel.cards.retain(|c| c.id != card_id);
            if easel.cards.len() < before {
                easel.updated_at = Utc::now();
                return true;
            }
        }
        false
    }

    pub fn add_air_traffic_rule(
        &mut self,
        pattern: impl Into<String>,
        target_space_id: SpaceId,
    ) -> AirTrafficRuleId {
        let id = Uuid::new_v4();
        self.air_traffic_rules.push(AirTrafficRule {
            id,
            pattern: pattern.into().trim().to_owned(),
            target_space_id,
            enabled: true,
        });
        id
    }

    pub fn remove_air_traffic_rule(&mut self, id: AirTrafficRuleId) -> bool {
        let before = self.air_traffic_rules.len();
        self.air_traffic_rules.retain(|r| r.id != id);
        self.air_traffic_rules.len() < before
    }

    pub fn toggle_air_traffic_rule(&mut self, id: AirTrafficRuleId) -> bool {
        if let Some(rule) = self.air_traffic_rules.iter_mut().find(|r| r.id == id) {
            rule.enabled = !rule.enabled;
            true
        } else {
            false
        }
    }

    pub fn live_folder_for(&self, folder_id: FolderId) -> Option<&LiveFolderFeed> {
        self.live_folders.iter().find(|f| f.folder_id == folder_id)
    }

    pub fn set_live_folder_feed(
        &mut self,
        folder_id: FolderId,
        feed_url: impl Into<String>,
        refresh_minutes: u32,
    ) {
        let clean_url = feed_url.into().trim().to_owned();
        let refresh = refresh_minutes.max(1);
        if let Some(existing) = self
            .live_folders
            .iter_mut()
            .find(|f| f.folder_id == folder_id)
        {
            existing.feed_url = clean_url;
            existing.refresh_minutes = refresh;
            existing.last_error = None;
        } else {
            self.live_folders.push(LiveFolderFeed {
                folder_id,
                feed_url: clean_url,
                refresh_minutes: refresh,
                last_synced_at: None,
                last_error: None,
            });
        }
    }

    pub fn remove_live_folder_feed(&mut self, folder_id: FolderId) -> bool {
        let before = self.live_folders.len();
        self.live_folders.retain(|f| f.folder_id != folder_id);
        self.live_folders.len() < before
    }

    /// Pins an imported bookmark tree as a new collapsed folder in the active Space, keeping
    /// subfolders and skipping non-http(s) links and empty folders. Returns links added.
    pub fn import_bookmark_tree(&mut self, folder_name: &str, nodes: Vec<BookmarkNode>) -> usize {
        fn convert(
            nodes: Vec<BookmarkNode>,
            profile_id: ProfileId,
            tabs: &mut HashMap<TabId, Tab>,
            count: &mut usize,
        ) -> Vec<SidebarNode> {
            nodes
                .into_iter()
                .filter_map(|node| match node {
                    BookmarkNode::Link { title, url } => {
                        let lower = url.to_ascii_lowercase();
                        if !lower.starts_with("http://") && !lower.starts_with("https://") {
                            return None;
                        }
                        let mut tab = Tab::new(profile_id, url.clone(), title);
                        tab.pinned_url = Some(url);
                        let tab_id = tab.id;
                        tabs.insert(tab_id, tab);
                        *count += 1;
                        Some(SidebarNode::Tab { tab_id })
                    }
                    BookmarkNode::Folder { name, children } => {
                        let children = convert(children, profile_id, tabs, count);
                        (!children.is_empty()).then(|| SidebarNode::Folder {
                            id: FolderId::new(),
                            name,
                            icon: "📁".to_owned(),
                            collapsed: true,
                            children,
                        })
                    }
                })
                .collect()
        }

        let Some(profile_id) = self.active_space().map(|s| s.profile_id) else {
            return 0;
        };
        let mut count = 0;
        let children = convert(nodes, profile_id, &mut self.tabs, &mut count);
        if count > 0
            && let Some(space) = self.active_space_mut()
        {
            space.pinned.push(SidebarNode::Folder {
                id: FolderId::new(),
                name: folder_name.to_owned(),
                icon: "📁".to_owned(),
                collapsed: true,
                children,
            });
        }
        count
    }
}

/// Bookmark tree produced by browser bookmark importers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookmarkNode {
    Folder {
        name: String,
        children: Vec<BookmarkNode>,
    },
    Link {
        title: String,
        url: String,
    },
}

fn air_traffic_pattern_matches(
    pattern: &str,
    url_lower: &str,
    host_lower: Option<&str>,
    path_lower: &str,
) -> bool {
    let pat = pattern.trim().to_ascii_lowercase();
    if pat.is_empty() {
        return false;
    }

    if pat.contains('*') {
        if !pat.contains('/') && !pat.contains(':') {
            if let Some(suffix) = pat.strip_prefix("*.")
                && !suffix.contains('*')
            {
                return host_lower.is_some_and(|h| host_matches_domain(h, suffix));
            }
            return host_lower.is_some_and(|h| glob_match(&pat, h))
                || glob_match(&pat, url_lower);
        }
        let after_scheme = url_lower
            .split_once("://")
            .map(|(_, rest)| rest)
            .unwrap_or(url_lower);
        return glob_match(&pat, url_lower) || glob_match(&pat, after_scheme);
    }

    if pat.contains("://") {
        return url_lower.starts_with(&pat);
    }

    if let Some((p_host, p_path)) = pat.split_once('/') {
        if p_host.is_empty() {
            return path_lower.contains(&pat) || url_lower.contains(&pat);
        }
        let host_ok = host_lower.is_some_and(|h| host_matches_domain(h, p_host));
        if !host_ok {
            return false;
        }
        if p_path.is_empty() {
            return true;
        }
        let prefix = format!("/{p_path}");
        return path_lower.starts_with(&prefix);
    }

    if pat.contains(':') {
        let after_scheme = url_lower
            .split_once("://")
            .map(|(_, rest)| rest)
            .unwrap_or(url_lower);
        return after_scheme == pat || after_scheme.starts_with(&format!("{pat}/"));
    }

    host_lower.is_some_and(|h| host_matches_domain(h, &pat))
}

fn host_matches_domain(host: &str, pattern_host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let p = pattern_host.trim().to_ascii_lowercase();
    if h.is_empty() || p.is_empty() {
        return false;
    }
    let clean_h = h.strip_prefix("www.").unwrap_or(&h);
    let clean_p = p.strip_prefix("www.").unwrap_or(&p);
    if h == p || clean_h == clean_p || h.ends_with(&format!(".{clean_p}")) {
        return true;
    }
    !p.contains('.') && h.split('.').any(|label| label == p)
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0_usize, 0_usize);
    let (mut star_pi, mut star_ti) = (None, 0_usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

impl BrowserData {
    /// What gets written to disk and loaded at startup: everything when `restore_tabs` is on,
    /// otherwise without the unpinned tabs.
    pub fn persisted(&self) -> Self {
        if self.restore_tabs { self.clone() } else { self.without_unpinned_tabs() }
    }

    /// Returns a persistence snapshot with all unpinned (`today`) tabs removed across all Spaces,
    /// keeping Favorites, Pinned tabs/folders, history, archive, and settings intact.
    pub fn without_unpinned_tabs(&self) -> Self {
        let mut out = self.clone();
        let mut persistent_ids = std::collections::HashSet::new();
        for fav in &out.favorites {
            persistent_ids.insert(fav.tab_id);
        }
        for sp in &out.spaces {
            let mut pinned_ids = Vec::new();
            sp.collect_pinned_tab_ids(&mut pinned_ids);
            persistent_ids.extend(pinned_ids);
        }

        let favs_by_profile: Vec<(ProfileId, TabId)> = out
            .favorites
            .iter()
            .map(|f| (f.profile_id, f.tab_id))
            .collect();

        for sp in &mut out.spaces {
            sp.today.clear();
            if let Some(split) = &mut sp.split {
                split.panes.retain(|tid| persistent_ids.contains(tid));
                if split.panes.len() < 2 {
                    sp.split = None;
                } else {
                    let n = split.panes.len();
                    split.ratios = vec![1.0 / n as f32; n];
                    if split.focused_pane >= n {
                        split.focused_pane = 0;
                    }
                }
            }
            if sp
                .active_tab
                .is_some_and(|tid| !persistent_ids.contains(&tid))
            {
                let mut pinned_ids = Vec::new();
                sp.collect_pinned_tab_ids(&mut pinned_ids);
                sp.active_tab = pinned_ids.into_iter().next().or_else(|| {
                    favs_by_profile
                        .iter()
                        .find(|(pid, _)| *pid == sp.profile_id)
                        .map(|(_, tid)| *tid)
                });
            }
        }

        out.tabs.retain(|tid, _| persistent_ids.contains(tid));
        out
    }
}


/// Normalized Boost key for `host`, or `None` when there is no real site (empty, or UI
/// placeholder text such as "No active site").
fn boost_host_key(host: &str) -> Option<String> {
    let norm = host.trim().to_ascii_lowercase();
    let clean = norm.strip_prefix("www.").unwrap_or(&norm);
    (!clean.is_empty() && !clean.contains(char::is_whitespace)).then(|| clean.to_owned())
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    matches!(stem.to_ascii_lowercase().as_str(), "con" | "prn" | "aux" | "nul")
        || matches!(
            stem.as_bytes(),
            [b'c' | b'C', b'o' | b'O', b'm' | b'M', b'1'..=b'9']
                | [b'l' | b'L', b'p' | b'P', b't' | b'T', b'1'..=b'9']
        )
}

fn host_folder_from_url(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let stripped = host.strip_prefix("www.").unwrap_or(&host);
    let sanitized: String = stripped
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    let clean = sanitized.trim_matches(['.', '-']);
    if clean.is_empty()
        || clean == "."
        || clean == ".."
        || clean.contains("..")
        || is_windows_reserved_name(clean)
    {
        return None;
    }
    Some(clean.to_owned())
}

/// Extracts a safe host subfolder name from `page_url` first, falling back to `download_url`.
pub fn download_host_folder(page_url: &str, download_url: &str) -> Option<String> {
    host_folder_from_url(page_url).or_else(|| host_folder_from_url(download_url))
}

/// Returns `true` if `path` has a copyable raster/icon image extension (case-insensitive).
pub fn is_copyable_image_path(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "tif", "tiff"]
                .iter()
                .any(|cand| ext.eq_ignore_ascii_case(cand))
        })
}

/// Derives a safe `.png` filename from `url` (or raw string fallback).
pub fn png_filename_from_url(url: &str) -> String {
    let trimmed = url.trim();
    let last_seg = if let Ok(parsed) = url::Url::parse(trimmed) {
        parsed
            .path_segments()
            .and_then(|segs| segs.filter(|s| !s.is_empty()).next_back())
            .map(str::to_owned)
    } else {
        trimmed
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .split(['/', '\\'])
            .rfind(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let raw_stem = match last_seg.as_deref() {
        Some(seg) => match seg.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem,
            _ => seg,
        },
        None => "",
    };
    let mut clean: String = raw_stem
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    while clean.ends_with(['.', ' ']) {
        clean.pop();
    }
    if clean.is_empty() {
        clean = "image".to_owned();
    }
    if is_windows_reserved_name(&clean) {
        clean.insert(0, '_');
    }
    format!("{clean}.png")
}

/// Returns a non-colliding path in `dir` for `filename` (`stem (1).ext` .. `stem (999).ext`, then UUID).
pub fn unique_download_path(dir: &std::path::Path, filename: &str) -> std::path::PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let path = std::path::Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("file");
    let ext = path.extension().and_then(|e| e.to_str());
    let format_name = |suffix: &str| match ext {
        Some(ext) if !ext.is_empty() => format!("{stem} ({suffix}).{ext}"),
        _ => format!("{stem} ({suffix})"),
    };
    for idx in 1..=999 {
        let p = dir.join(format_name(&idx.to_string()));
        if !p.exists() {
            return p;
        }
    }
    let id_str = Uuid::new_v4().simple().to_string();
    dir.join(format_name(&id_str[..8]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_menu_helpers_rename_duplicate_and_close_sets() {
        let mut data = BrowserData::default_workspace();
        let sid = data.active_space_id;
        let c = data.open_tab(sid, "https://c.example".into(), "C".into(), false);
        let b = data.open_tab(sid, "https://b.example".into(), "B".into(), false);
        let a = data.open_tab(sid, "https://a.example".into(), "A".into(), false);
        let today_before: Vec<TabId> = data.active_space().unwrap().today.clone();
        assert_eq!(&today_before[..3], &[a, b, c]);

        // Duplicate lands right after the original.
        let dup = data.duplicate_tab(a).unwrap();
        assert_eq!(&data.active_space().unwrap().today[..2], &[a, dup]);
        assert_eq!(data.tabs[&dup].url, "https://a.example");

        // Close sets never include the anchor or persistent tabs.
        let below = data.today_tabs_to_close(dup, true);
        assert!(below.starts_with(&[b, c]) && !below.contains(&dup) && !below.contains(&a));
        let others = data.today_tabs_to_close(b, false);
        assert!(others.contains(&a) && others.contains(&dup) && !others.contains(&b));
        data.pin_tab(c, None);
        assert!(!data.today_tabs_to_close(a, false).contains(&c));

        // Close Tabs Above mirrors Below: nothing above the first row or a pinned tab.
        assert_eq!(data.today_tabs_above(b), vec![a, dup]);
        assert!(data.today_tabs_above(a).is_empty());
        assert!(data.today_tabs_above(c).is_empty());

        // Custom title overrides display; blank clears it.
        data.set_tab_custom_title(c, "  Mail  ");
        assert_eq!(data.tabs[&c].display_title(), "Mail");
        data.reset_pinned_tab_to_origin(c);
        assert_eq!(data.tabs[&c].display_title(), "Mail");
        data.set_tab_custom_title(c, " ");
        assert_eq!(data.tabs[&c].custom_title, None);

        // Nested folder rename; blank rejected.
        let parent = data.create_folder(sid, "Work".into(), None);
        let child = data.create_folder(sid, "Sub".into(), Some(parent));
        assert!(data.rename_folder(sid, child, " Docs "));
        assert!(!data.rename_folder(sid, child, "   "));
        let flat = data.active_space().unwrap().flatten_pinned();
        assert!(flat.iter().any(|f| matches!(f, FlatPinnedItem::Folder { id, name, depth: 1, .. } if *id == child && name == "Docs")));
    }

    #[test]
    fn today_close_archives_and_reopens_but_persistent_survives() {
        let mut data = BrowserData::default_workspace();
        let fav_id = data.favorites[0].tab_id;
        let today_id = data.open_tab_in_active_space("https://example.org".into(), "Example".into(), true);
        assert_eq!(data.active_tab_id(), Some(today_id));

        assert_eq!(data.close_tab(today_id), CloseTabOutcome::ArchivedToday(today_id));
        assert!(!data.tabs.contains_key(&today_id));
        assert_eq!(data.archived.len(), 1);

        let reopened = data.reopen_last_archived().expect("reopened");
        assert_ne!(reopened, today_id);
        assert_eq!(data.tabs[&reopened].url, "https://example.org");

        // Closing a favorite switches away without removing the favorite
        data.activate_tab(fav_id);
        assert_eq!(data.close_tab(fav_id), CloseTabOutcome::SwitchedAwayFromPersistent);
        assert!(data.is_favorite(fav_id));
    }

    #[test]
    fn without_unpinned_tabs_strips_today_and_preserves_pinned_and_favorites() {
        let mut data = BrowserData::default_workspace();
        let fav_id = data.favorites[0].tab_id;
        let pinned_id = data.open_tab_in_active_space("https://pinned.example".into(), "Pinned".into(), false);
        data.pin_tab(pinned_id, None);
        let today_id = data.open_tab_in_active_space("https://ephemeral.example".into(), "Today".into(), true);
        data.toggle_split_with_tab(Some(pinned_id));

        let persisted = data.without_unpinned_tabs();
        assert!(persisted.tabs.contains_key(&fav_id));
        assert!(persisted.tabs.contains_key(&pinned_id));
        assert!(!persisted.tabs.contains_key(&today_id));
        assert!(persisted.spaces.iter().all(|s| s.today.is_empty()));
        let active_sp = persisted.active_space().unwrap();
        assert!(active_sp.split.is_none());
        assert_ne!(active_sp.active_tab, Some(today_id));
    }

    #[test]
    fn persisted_keeps_open_tabs_only_when_restore_tabs_is_on() {
        let mut data = BrowserData::default_workspace();
        let today = data.open_tab_in_active_space("https://a.example".into(), "A".into(), true);
        assert!(!data.persisted().tabs.contains_key(&today));
        data.restore_tabs = true;
        assert!(data.persisted().tabs.contains_key(&today));
    }

    #[test]
    fn split_view_and_pinned_folders_work() {
        let mut data = BrowserData::default_workspace();
        let first = data.active_tab_id().unwrap();
        let second = data.open_tab_in_active_space("https://example.net".into(), "Net".into(), false);
        data.toggle_split_with_tab(Some(second));
        assert_eq!(data.visible_tab_ids(), vec![first, second]);

        data.swap_split_panes();
        assert_eq!(data.visible_tab_ids(), vec![second, first]);

        let folder_id = data.create_folder(data.active_space_id, "Sub".into(), None);
        data.pin_tab(second, Some(folder_id));
        let space = data.active_space().unwrap();
        assert!(space.contains_pinned_tab(second));
        assert!(!space.today.contains(&second));
    }

    #[test]
    fn split_with_pinned_tabs_does_not_hang_or_panic() {
        let mut data = BrowserData::default_workspace();
        let a = data.active_tab_id().unwrap();
        let b = data.open_tab_in_active_space("https://example.net".into(), "Net".into(), false);
        data.pin_tab(a, None);
        data.pin_tab(b, None);
        data.toggle_split_with_tab(Some(b));
        assert_eq!(data.visible_tab_ids().len(), 2);
        data.toggle_split_with_tab(None);
        let c = data.open_tab_in_active_space("https://example.org".into(), "Org".into(), false);
        data.toggle_split_with_tab(Some(c));
        assert_eq!(data.visible_tab_ids().len(), 2);
        let json = serde_json::to_string(&data).unwrap();
        assert!(!json.is_empty());
    }

    #[test]
    fn top_bar_items_and_folder_delete_work() {
        let mut data = BrowserData::default_workspace();
        assert!(data.is_top_bar_item_visible(TopBarItem::DevTools));
        data.set_top_bar_item_visible(TopBarItem::DevTools, false);
        assert!(!data.is_top_bar_item_visible(TopBarItem::DevTools));
        data.reset_top_bar_items();
        assert!(data.is_top_bar_item_visible(TopBarItem::DevTools));

        let sid = data.active_space_id;
        let fid = data.create_folder(sid, "Temp".into(), None);
        let tid = data.open_tab_in_active_space("https://example.org".into(), "Ex".into(), true);
        data.pin_tab(tid, Some(fid));
        data.delete_folder(sid, fid);
        assert!(data.active_space().unwrap().contains_pinned_tab(tid));
    }

    #[test]
    fn favorite_close_keeps_favorite_and_reset_returns_to_origin() {
        let mut data = BrowserData::default_workspace();
        let fav_id = data.favorites[0].tab_id;
        let origin = data.tabs[&fav_id]
            .pinned_url
            .clone()
            .expect("default favorite has pinned_url");
        let prof_id = data.favorites[0].profile_id;

        // Share the same profile across two Spaces and activate the Favorite in both.
        let s1 = data.active_space_id;
        let s2 = data.create_space("Alt".into(), "★".into(), prof_id, SpaceTheme::presets()[1].clone());
        data.activate_tab(fav_id);
        data.switch_space(s1);
        data.activate_tab(fav_id);

        {
            let tab = data.tabs.get_mut(&fav_id).unwrap();
            tab.is_loading = true;
            tab.is_playing_audio = true;
            tab.can_go_back = true;
            tab.can_go_forward = true;
        }

        // Closing the active Favorite switches all Spaces showing it away without removing it.
        assert_eq!(data.close_tab(fav_id), CloseTabOutcome::SwitchedAwayFromPersistent);
        assert!(data.is_favorite(fav_id));
        assert!(data.tabs.contains_key(&fav_id));
        assert_ne!(data.spaces.iter().find(|s| s.id == s1).unwrap().active_tab, Some(fav_id));
        assert_ne!(data.spaces.iter().find(|s| s.id == s2).unwrap().active_tab, Some(fav_id));

        let closed_tab = &data.tabs[&fav_id];
        assert!(!closed_tab.is_loading);
        assert!(!closed_tab.is_playing_audio);
        assert!(!closed_tab.can_go_back);
        assert!(!closed_tab.can_go_forward);

        // Drifting away then resetting returns to origin; resetting at origin still succeeds.
        data.tabs.get_mut(&fav_id).unwrap().url = "https://duckduckgo.com/?q=test".to_owned();
        assert_eq!(data.reset_pinned_tab_to_origin(fav_id), Some(origin.clone()));
        assert_eq!(data.tabs[&fav_id].url, origin);
        assert!(data.tabs[&fav_id].is_loading);
        assert_eq!(data.reset_pinned_tab_to_origin(fav_id), Some(origin));

        // Closing a Pinned tab switches away and resets transient state without unpinning.
        let pin_id = data.open_tab_in_active_space("https://example.org".into(), "Ex".into(), true);
        data.pin_tab(pin_id, None);
        data.activate_tab(pin_id);
        {
            let ptab = data.tabs.get_mut(&pin_id).unwrap();
            ptab.is_loading = true;
            ptab.is_playing_audio = true;
        }
        assert_eq!(data.close_tab(pin_id), CloseTabOutcome::SwitchedAwayFromPersistent);
        assert!(data.spaces.iter().find(|s| s.id == data.active_space_id).unwrap().contains_pinned_tab(pin_id));
        assert_ne!(data.active_tab_id(), Some(pin_id));
        assert!(!data.tabs[&pin_id].is_loading);
        assert!(!data.tabs[&pin_id].is_playing_audio);
    }

    #[test]
    fn drag_and_drop_reorder_and_move_tabs_works() {
        let mut data = BrowserData::default_workspace();
        let f0 = data.favorites[0].tab_id;
        let f1 = data.favorites[1].tab_id;
        let f2 = data.favorites[2].tab_id;

        // 1. Reorder Favorite f2 before f0
        data.promote_to_favorite_at(f2, Some(f0));
        assert_eq!(data.favorites[0].tab_id, f2);
        assert_eq!(data.favorites[1].tab_id, f0);
        assert_eq!(data.favorites[2].tab_id, f1);

        // 2. Promote a Today tab before f0 in Favorites
        let t_a = data.open_tab_in_active_space("https://a.example".into(), "A".into(), false);
        let t_b = data.open_tab_in_active_space("https://b.example".into(), "B".into(), false);
        data.promote_to_favorite_at(t_a, Some(f0));
        assert!(data.is_favorite(t_a));
        assert_eq!(data.favorites[0].tab_id, f2);
        assert_eq!(data.favorites[1].tab_id, t_a);
        assert_eq!(data.favorites[2].tab_id, f0);
        assert!(!data.active_space().unwrap().today.contains(&t_a));

        // 3. Reorder Pinned tabs inside a Folder & drag Today tab t_b into that Folder
        let sid = data.active_space_id;
        let fid = data.create_folder(sid, "Work".into(), None);
        let p1 = data.open_tab_in_active_space("https://p1.example".into(), "P1".into(), false);
        let p2 = data.open_tab_in_active_space("https://p2.example".into(), "P2".into(), false);
        data.pin_tab(p1, Some(fid));
        data.pin_tab(p2, Some(fid));
        data.move_tab_to_pinned(p2, None, Some(p1));
        data.move_tab_to_pinned(t_b, Some(fid), None);

        let flat = data.active_space().unwrap().flatten_pinned();
        let tab_order: Vec<TabId> = flat
            .iter()
            .filter_map(|item| match item {
                FlatPinnedItem::Tab { tab_id, .. } => Some(*tab_id),
                _ => None,
            })
            .collect();
        let pos_p2 = tab_order.iter().position(|&id| id == p2).unwrap();
        let pos_p1 = tab_order.iter().position(|&id| id == p1).unwrap();
        let pos_tb = tab_order.iter().position(|&id| id == t_b).unwrap();
        assert!(pos_p2 < pos_p1);
        assert!(pos_p1 < pos_tb);
        assert!(!data.active_space().unwrap().today.contains(&t_b));

        // 4. Reorder Today tabs and drag Pinned tab p2 back to Today before t_c
        let t_c = data.open_tab_in_active_space("https://c.example".into(), "C".into(), false);
        let t_d = data.open_tab_in_active_space("https://d.example".into(), "D".into(), false);
        data.move_tab_to_today(t_d, Some(t_c));
        data.move_tab_to_today(p2, Some(t_c));

        let today = &data.active_space().unwrap().today;
        let pos_td = today.iter().position(|&id| id == t_d).unwrap();
        let pos_p2_today = today.iter().position(|&id| id == p2).unwrap();
        let pos_tc = today.iter().position(|&id| id == t_c).unwrap();
        assert!(pos_td < pos_p2_today);
        assert!(pos_p2_today < pos_tc);
        assert!(data.tabs[&p2].pinned_url.is_none());
        assert!(!data.active_space().unwrap().contains_pinned_tab(p2));
    }

    #[test]
    fn delete_space_refuses_last_space() {
        let mut data = BrowserData::default_workspace();
        let second = data.spaces[1].id;
        assert!(matches!(
            data.delete_space(second),
            DeleteSpaceOutcome::Deleted { .. }
        ));
        assert_eq!(data.spaces.len(), 1);
        let remaining = data.spaces[0].id;
        assert_eq!(
            data.delete_space(remaining),
            DeleteSpaceOutcome::CannotDeleteLastSpace
        );
        assert_eq!(data.spaces.len(), 1);
    }

    #[test]
    fn delete_space_not_found_is_noop() {
        let mut data = BrowserData::default_workspace();
        let before_spaces = data.spaces.len();
        let before_tabs = data.tabs.len();
        let before_active = data.active_space_id;

        assert_eq!(data.delete_space(SpaceId::new()), DeleteSpaceOutcome::NotFound);
        assert_eq!(data.spaces.len(), before_spaces);
        assert_eq!(data.tabs.len(), before_tabs);
        assert_eq!(data.active_space_id, before_active);
    }

    #[test]
    fn delete_active_space_cleans_today_and_nested_pinned_tabs_and_selects_fallback() {
        // Deleting active space at index 0 selects the next space.
        let mut data = BrowserData::default_workspace();
        let s0 = data.spaces[0].id;
        let s1 = data.spaces[1].id;
        data.switch_space(s0);

        let today_t = data.open_tab(s0, "https://today.example".into(), "Today".into(), true);
        let top_pinned = data.open_tab(s0, "https://top-pin.example".into(), "TopPin".into(), false);
        data.pin_tab(top_pinned, None);

        let root_folder = data.create_folder(s0, "Outer".into(), None);
        let sub_folder = data.create_folder(s0, "Inner".into(), Some(root_folder));
        let nested_pinned =
            data.open_tab(s0, "https://nested-pin.example".into(), "NestedPin".into(), false);
        data.pin_tab(nested_pinned, Some(sub_folder));

        let s1_today = data.spaces[1].today[0];
        let initial_s0_tabs: Vec<TabId> = {
            let space0 = &data.spaces[0];
            let mut all = space0.today.clone();
            space0.collect_pinned_tab_ids(&mut all);
            all
        };

        match data.delete_space(s0) {
            DeleteSpaceOutcome::Deleted {
                name,
                removed_tabs,
                active_space_changed,
            } => {
                assert_eq!(name, "Personal");
                assert!(active_space_changed);
                assert!(removed_tabs.contains(&today_t));
                assert!(removed_tabs.contains(&top_pinned));
                assert!(removed_tabs.contains(&nested_pinned));
                for tid in &initial_s0_tabs {
                    assert!(removed_tabs.contains(tid));
                    assert!(!data.tabs.contains_key(tid));
                }
            }
            other => panic!("expected Deleted, got {other:?}"),
        }
        assert_eq!(data.active_space_id, s1);
        assert!(data.tabs.contains_key(&s1_today));

        // Deleting active middle/last space selects the previous space.
        let prof_id = data.profiles[0].id;
        let s2 = data.create_space(
            "Middle".into(),
            "★".into(),
            prof_id,
            SpaceTheme::presets()[2].clone(),
        );
        let s3 = data.create_space(
            "Last".into(),
            "◈".into(),
            prof_id,
            SpaceTheme::presets()[3].clone(),
        );
        data.switch_space(s2);
        let mid_today = data.open_tab(s2, "https://mid.example".into(), "Mid".into(), true);
        let mid_folder = data.create_folder(s2, "MidFolder".into(), None);
        let mid_sub = data.create_folder(s2, "MidSub".into(), Some(mid_folder));
        let mid_nested =
            data.open_tab(s2, "https://mid-nested.example".into(), "MidNested".into(), false);
        data.pin_tab(mid_nested, Some(mid_sub));

        match data.delete_space(s2) {
            DeleteSpaceOutcome::Deleted {
                name,
                removed_tabs,
                active_space_changed,
            } => {
                assert_eq!(name, "Middle");
                assert!(active_space_changed);
                assert!(removed_tabs.contains(&mid_today));
                assert!(removed_tabs.contains(&mid_nested));
            }
            other => panic!("expected Deleted, got {other:?}"),
        }
        assert_eq!(data.active_space_id, s1);
        assert!(!data.tabs.contains_key(&mid_today));
        assert!(!data.tabs.contains_key(&mid_nested));

        data.switch_space(s3);
        match data.delete_space(s3) {
            DeleteSpaceOutcome::Deleted {
                active_space_changed,
                ..
            } => assert!(active_space_changed),
            other => panic!("expected Deleted, got {other:?}"),
        }
        assert_eq!(data.active_space_id, s1);
    }

    #[test]
    fn delete_inactive_space_preserves_active_space() {
        let mut data = BrowserData::default_workspace();
        let s0 = data.spaces[0].id;
        let s1 = data.spaces[1].id;
        data.switch_space(s0);
        let s1_extra = data.open_tab(s1, "https://inactive.example".into(), "Inactive".into(), false);
        let s0_tab = data.spaces[0].today[0];

        match data.delete_space(s1) {
            DeleteSpaceOutcome::Deleted {
                name,
                removed_tabs,
                active_space_changed,
            } => {
                assert_eq!(name, "Dev");
                assert!(!active_space_changed);
                assert!(removed_tabs.contains(&s1_extra));
            }
            other => panic!("expected Deleted, got {other:?}"),
        }
        assert_eq!(data.active_space_id, s0);
        assert_eq!(data.spaces.len(), 1);
        assert!(!data.tabs.contains_key(&s1_extra));
        assert!(data.tabs.contains_key(&s0_tab));
    }

    #[test]
    fn delete_space_preserves_profile_favorites_even_when_active_or_split() {
        let mut data = BrowserData::default_workspace();
        let s0 = data.spaces[0].id;
        let fav0 = data.favorites[0].tab_id;
        let fav1 = data.favorites[1].tab_id;

        data.switch_space(s0);
        data.activate_tab(fav0);
        data.toggle_split_with_tab(Some(fav1));
        assert_eq!(data.visible_tab_ids(), vec![fav0, fav1]);

        let s0_today =
            data.open_tab(s0, "https://disposable.example".into(), "Disposable".into(), false);

        match data.delete_space(s0) {
            DeleteSpaceOutcome::Deleted { removed_tabs, .. } => {
                assert!(removed_tabs.contains(&s0_today));
                assert!(!removed_tabs.contains(&fav0));
                assert!(!removed_tabs.contains(&fav1));
            }
            other => panic!("expected Deleted, got {other:?}"),
        }

        assert!(data.is_favorite(fav0));
        assert!(data.is_favorite(fav1));
        assert!(data.tabs.contains_key(&fav0));
        assert!(data.tabs.contains_key(&fav1));
        assert!(!data.tabs.contains_key(&s0_today));
    }

    #[test]
    fn delete_space_scrubs_cross_space_split_and_active_tab_references() {
        let mut data = BrowserData::default_workspace();
        let s0 = data.spaces[0].id;
        let s1 = data.spaces[1].id;
        let prof_id = data.profiles[0].id;
        let s2 = data.create_space(
            "Third".into(),
            "★".into(),
            prof_id,
            SpaceTheme::presets()[2].clone(),
        );

        let t0_a = data.open_tab(s0, "https://s0a.example".into(), "S0A".into(), false);
        let t1_keep = data.open_tab(s1, "https://s1keep.example".into(), "S1Keep".into(), true);
        let t2_a = data.open_tab(s2, "https://s2a.example".into(), "S2A".into(), false);
        let t2_b = data.open_tab(s2, "https://s2b.example".into(), "S2B".into(), false);

        {
            let space1 = data.spaces.iter_mut().find(|s| s.id == s1).unwrap();
            space1.split = Some(SplitLayout::new(t0_a, t1_keep));
            space1.active_tab = Some(t0_a);
        }
        {
            let space2 = data.spaces.iter_mut().find(|s| s.id == s2).unwrap();
            space2.active_tab = Some(t0_a);
        }

        data.switch_space(s1);
        match data.delete_space(s0) {
            DeleteSpaceOutcome::Deleted {
                removed_tabs,
                active_space_changed,
                ..
            } => {
                assert!(!active_space_changed);
                assert!(removed_tabs.contains(&t0_a));
            }
            other => panic!("expected Deleted, got {other:?}"),
        }

        let space1 = data.spaces.iter().find(|s| s.id == s1).unwrap();
        assert!(space1.split.is_none());
        assert_eq!(space1.active_tab, Some(t1_keep));

        let space2 = data.spaces.iter().find(|s| s.id == s2).unwrap();
        assert_ne!(space2.active_tab, Some(t0_a));
        assert!(space2.active_tab.is_some_and(|id| data.tabs.contains_key(&id)));

        // Also test scrubbing when all panes of a remaining space's split belong to the deleted space.
        {
            let space1_mut = data.spaces.iter_mut().find(|s| s.id == s1).unwrap();
            space1_mut.split = Some(SplitLayout::new(t2_a, t2_b));
            space1_mut.active_tab = Some(t2_a);
        }
        assert!(matches!(data.delete_space(s2), DeleteSpaceOutcome::Deleted { .. }));
        let space1 = data.spaces.iter().find(|s| s.id == s1).unwrap();
        assert!(space1.split.is_none());
        assert_eq!(space1.active_tab, Some(t1_keep));
    }

    #[test]
    fn reopen_archived_tab_from_deleted_space_falls_back_to_active_space() {
        let mut data = BrowserData::default_workspace();
        let s0 = data.spaces[0].id;
        let s1 = data.spaces[1].id;

        let t_arch = data.open_tab(
            s1,
            "https://archived-s1.example".into(),
            "Archived S1".into(),
            true,
        );
        assert_eq!(data.close_tab(t_arch), CloseTabOutcome::ArchivedToday(t_arch));
        assert_eq!(data.archived.len(), 1);
        assert_eq!(data.archived[0].space_id, s1);

        data.switch_space(s0);
        assert!(matches!(data.delete_space(s1), DeleteSpaceOutcome::Deleted { .. }));
        assert_eq!(data.active_space_id, s0);

        let reopened = data.reopen_last_archived().expect("reopened archived tab");
        assert_eq!(data.active_space_id, s0);
        assert_eq!(data.tabs[&reopened].url, "https://archived-s1.example");
        assert!(
            data.spaces
                .iter()
                .find(|s| s.id == s0)
                .unwrap()
                .today
                .contains(&reopened)
        );
    }

    #[test]
    fn browser_data_extension_helpers_and_top_bar_item_work() {
        use crate::extensions::ExtensionSource;

        let mut data = BrowserData::default_workspace();
        let p0 = data.profiles[0].id;
        let p1 = data.profiles[1].id;
        assert!(data.is_top_bar_item_visible(TopBarItem::Extensions));
        assert_eq!(TopBarItem::Extensions.label(), "Extensions");

        let make_ext = |profile_id: ProfileId, runtime_id: &str, name: &str| InstalledExtension {
            runtime_id: runtime_id.to_owned(),
            store_id: None,
            profile_id,
            name: name.to_owned(),
            version: "1.0.0".to_owned(),
            description: String::new(),
            folder_path: String::new(),
            managed_by_app: false,
            enabled: true,
            pinned_to_toolbar: false,
            default_popup: Some("popup.html".to_owned()),
            options_page: None,
            icon_rel_path: None,
            source: ExtensionSource::Unpacked,
            badge_text: None,
            badge_color: None,
            has_user_scripts: false,
            user_scripts_allowed: false,
        };

        data.upsert_extension(make_ext(p0, "ext-a", "Ext A"));
        data.upsert_extension(make_ext(p1, "ext-a", "Ext A Other Profile"));
        assert_eq!(data.extensions_for_profile(p0).len(), 1);
        assert_eq!(data.extensions_for_profile(p1).len(), 1);

        // Upsert deduplicates by (profile_id, runtime_id).
        data.upsert_extension(make_ext(p0, "ext-a", "Ext A Updated"));
        assert_eq!(data.extensions_for_profile(p0).len(), 1);
        assert_eq!(data.extensions_for_profile(p0)[0].name, "Ext A Updated");

        assert!(data.set_extension_enabled(p0, "ext-a", false));
        assert!(!data.extensions_for_profile(p0)[0].enabled);
        assert!(!data.set_extension_enabled(p0, "missing", true));

        assert!(data.set_extension_pinned(p0, "ext-a", true));
        assert!(data.extensions_for_profile(p0)[0].pinned_to_toolbar);
        assert!(!data.set_extension_pinned(p0, "missing", true));

        let removed = data.remove_extension(p0, "ext-a").expect("removed");
        assert_eq!(removed.name, "Ext A Updated");
        assert!(data.extensions_for_profile(p0).is_empty());
        assert_eq!(data.extensions_for_profile(p1).len(), 1);
        assert!(data.remove_extension(p0, "ext-a").is_none());
    }

    #[test]
    fn hide_top_bar_defaults_false_and_obsidian_black_is_pure_black() {
        let data = BrowserData::default_workspace();
        assert!(!data.hide_top_bar);

        // Simulate older persisted JSON lacking the `hide_top_bar` field.
        let mut val = serde_json::to_value(&data).expect("serialize");
        val.as_object_mut().expect("object").remove("hide_top_bar");
        let parsed: BrowserData = serde_json::from_value(val).expect("deserialize");
        assert!(!parsed.hide_top_bar);

        let presets = SpaceTheme::presets();
        assert_eq!(presets[2].name, "Shiroko");
        let obsidian = presets
            .iter()
            .find(|p| p.name == "Kuroko")
            .expect("pure black preset");
        assert_eq!(obsidian.frame_bg, 0x000000);
        assert_eq!(obsidian.sidebar_bg, 0x000000);
        assert_eq!(obsidian.surface_bg, 0x111113);
        assert_eq!(obsidian.border, 0x222226);
        assert_eq!(obsidian.accent, 0xff4d6d);
        assert_eq!(obsidian.text_primary, 0xf4f4f5);
        assert_eq!(obsidian.text_muted, 0x8e8e93);
    }

    #[test]
    fn hide_folder_counts_defaults_false() {
        let data = BrowserData::default_workspace();
        assert!(!data.hide_folder_counts);

        let mut val = serde_json::to_value(&data).expect("serialize");
        val.as_object_mut().expect("object").remove("hide_folder_counts");
        let parsed: BrowserData = serde_json::from_value(val).expect("deserialize");
        assert!(!parsed.hide_folder_counts);
    }

    #[test]
    fn earlier_themes_are_replaced_but_edited_colors_are_kept() {
        let mut data = BrowserData::default_workspace();
        data.spaces[0].theme.name = "Deep Ocean".into();
        data.spaces[0].theme.sidebar_bg = 0x112430;
        data.spaces[0].theme.accent = 0x38bdf8;
        data.theme_names.insert("Deep Ocean".into(), "Work".into());
        data.upgrade_themes();
        assert_eq!(data.spaces[0].theme, SpaceTheme::presets()[2]);
        assert_eq!(data.theme_label("Shiroko"), "Work");
        data.spaces[0].theme.name = "Deep Ocean".into();
        data.spaces[0].theme.accent = 0x123456;
        data.upgrade_themes();
        assert_eq!(data.spaces[0].theme.accent, 0x123456);
    }

    #[test]
    fn themes_can_be_renamed_and_custom_is_always_offered() {
        let mut data = BrowserData::default_workspace();
        let current = SpaceTheme::presets()[1].clone();
        let choices = data.theme_choices(&current);
        assert_eq!(choices.len(), SpaceTheme::presets().len() + 1);
        let custom = choices.last().unwrap();
        assert_eq!((custom.name.as_str(), custom.accent), ("Custom", current.accent));
        data.set_theme_label("Shiroko", "  Work  ");
        assert_eq!(data.theme_label("Shiroko"), "Work");
        data.set_theme_label("Shiroko", "");
        assert_eq!(data.theme_label("Shiroko"), "Shiroko");
    }

    #[test]
    fn pinned_and_middle_click_close_show_new_tab_without_swapping() {
        let mut data = BrowserData::default_workspace();
        let t1 = data.open_tab_in_active_space("https://one.example".into(), "One".into(), true);
        let t2 = data.open_tab_in_active_space("https://two.example".into(), "Two".into(), true);

        // Middle-clicking a background Today tab keeps the active tab unchanged.
        assert_eq!(
            data.close_tab_without_switching(t1),
            CloseTabOutcome::ArchivedToday(t1)
        );
        assert_eq!(data.active_tab_id(), Some(t2));

        // Middle-clicking the active Today tab clears active_tab to None (New Tab Page) instead of swapping.
        assert_eq!(
            data.close_tab_without_switching(t2),
            CloseTabOutcome::ArchivedToday(t2)
        );
        assert_eq!(data.active_tab_id(), None);

        // Closing an active Pinned tab also clears active_tab to None instead of swapping.
        let pin_id = data
            .active_space()
            .unwrap()
            .flatten_pinned()
            .into_iter()
            .find_map(|item| match item {
                FlatPinnedItem::Tab { tab_id, .. } => Some(tab_id),
                _ => None,
            })
            .unwrap();
        data.activate_tab(pin_id);
        assert_eq!(
            data.close_tab(pin_id),
            CloseTabOutcome::SwitchedAwayFromPersistent
        );
        assert_eq!(data.active_tab_id(), None);
        assert!(data.active_space().unwrap().contains_pinned_tab(pin_id));
    }

    #[test]
    fn air_traffic_permissions_move_easels_and_live_folders_work() {
        let mut data = BrowserData::default_workspace();
        let s0 = data.spaces[0].id;
        let s1 = data.spaces[1].id;

        // Air Traffic Control rules
        let r_gh = data.add_air_traffic_rule("  GitHub.com  ", s1);
        let r_lin = data.add_air_traffic_rule("*.linear.app", s1);
        let r_sheet = data.add_air_traffic_rule("docs.google.com/spreadsheets", s1);
        assert_eq!(data.match_air_traffic_space("https://docs.github.com/en"), Some(s1));
        assert_eq!(data.match_air_traffic_space("https://notgithub.com"), None);
        assert_eq!(data.match_air_traffic_space("https://team.linear.app/issue/1"), Some(s1));
        assert_eq!(data.match_air_traffic_space("https://docs.google.com/spreadsheets/d/1"), Some(s1));
        assert_eq!(data.match_air_traffic_space("https://docs.google.com/document/d/1"), None);

        assert!(data.toggle_air_traffic_rule(r_gh));
        assert_eq!(data.match_air_traffic_space("https://github.com/rust-lang"), None);
        assert!(data.remove_air_traffic_rule(r_lin));
        assert_eq!(data.match_air_traffic_space("https://team.linear.app"), None);
        assert!(data.remove_air_traffic_rule(r_sheet));

        // Site permissions + Ask pruning
        assert_eq!(
            data.site_permission("Meet.Google.com", SitePermissionKind::Camera),
            PermissionDecision::Ask
        );
        data.set_site_permission("Meet.Google.com", SitePermissionKind::Camera, PermissionDecision::Allow);
        assert_eq!(
            data.site_permission("meet.google.com", SitePermissionKind::Camera),
            PermissionDecision::Allow
        );
        data.set_site_permission("meet.google.com", SitePermissionKind::Camera, PermissionDecision::Ask);
        assert!(!data.site_permissions.contains_key("meet.google.com"));

        // Move Today & Pinned tabs between spaces
        let today_id = data.open_tab(s0, "https://move-today.example".into(), "Move".into(), true);
        assert!(!data.move_tab_to_space(today_id, s0));
        assert!(data.move_tab_to_space(today_id, s1));
        assert!(!data.spaces.iter().find(|s| s.id == s0).unwrap().today.contains(&today_id));
        assert!(data.spaces.iter().find(|s| s.id == s1).unwrap().today.contains(&today_id));
        assert_eq!(data.spaces.iter().find(|s| s.id == s1).unwrap().active_tab, Some(today_id));
        assert_ne!(data.spaces.iter().find(|s| s.id == s0).unwrap().active_tab, Some(today_id));

        let fid = data.create_folder(s0, "Nested".into(), None);
        let pin_id = data.open_tab(s0, "https://move-pin.example".into(), "Pin".into(), false);
        data.pin_tab(pin_id, Some(fid));
        assert!(data.move_tab_to_space(pin_id, s1));
        assert!(!data.spaces.iter().find(|s| s.id == s0).unwrap().contains_pinned_tab(pin_id));
        assert!(data.spaces.iter().find(|s| s.id == s1).unwrap().contains_pinned_tab(pin_id));

        // Easels CRUD
        let eid = data.create_easel("Moodboard");
        let cid = Uuid::new_v4();
        assert!(data.add_easel_card(
            eid,
            EaselCard {
                id: cid,
                kind: EaselCardKind::Text,
                title: "Idea".into(),
                content: "Minimal dark grid".into(),
                url: None,
                image_path: None,
                color_hex: 0x15171C,
                created_at: Utc::now(),
            }
        ));
        assert_eq!(data.easels[0].cards.len(), 1);
        assert!(data.delete_easel_card(eid, cid));
        assert!(data.easels[0].cards.is_empty());
        assert!(data.delete_easel(eid));
        assert!(data.easels.is_empty());

        // Live folder feeds
        data.set_live_folder_feed(fid, "https://api.github.com/repos/rust-lang/rust/releases", 15);
        assert_eq!(data.live_folder_for(fid).unwrap().refresh_minutes, 15);
        assert!(data.remove_live_folder_feed(fid));
        assert!(data.live_folder_for(fid).is_none());

        // Backwards compatibility when persisted JSON omits new fields
        let mut val = serde_json::to_value(&data).expect("serialize");
        let obj = val.as_object_mut().expect("object");
        obj.remove("easels");
        obj.remove("air_traffic_rules");
        obj.remove("live_folders");
        obj.remove("site_permissions");
        let parsed: BrowserData = serde_json::from_value(val).expect("deserialize");
        assert!(parsed.easels.is_empty());
        assert!(parsed.air_traffic_rules.is_empty());
        assert!(parsed.live_folders.is_empty());
        assert!(parsed.site_permissions.is_empty());
    }

    #[test]
    fn tab_preserves_navigation_history_across_suspension_and_branching() {
        let mut tab = Tab::new(
            ProfileId::new(),
            "https://a.example/".into(),
            "Page A".into(),
        );
        tab.prepare_history_for_wake();
        tab.apply_live_history(
            vec![
                TabHistoryEntry {
                    url: "https://a.example/".into(),
                    title: "A".into(),
                },
                TabHistoryEntry {
                    url: "https://b.example/".into(),
                    title: "B".into(),
                },
                TabHistoryEntry {
                    url: "https://c.example/".into(),
                    title: "C".into(),
                },
            ],
            2,
        );
        assert!(tab.can_go_back);
        assert!(!tab.can_go_forward);

        // Step natively inside Chromium from C -> B before hibernating so forward history [C] exists too.
        tab.apply_live_history(
            vec![
                TabHistoryEntry {
                    url: "https://a.example/".into(),
                    title: "A".into(),
                },
                TabHistoryEntry {
                    url: "https://b.example/".into(),
                    title: "B".into(),
                },
                TabHistoryEntry {
                    url: "https://c.example/".into(),
                    title: "C".into(),
                },
            ],
            1,
        );
        assert!(tab.can_go_back);
        assert!(tab.can_go_forward);

        // Suspend and wake: Chromium reports only [B] at index 0.
        tab.mark_history_suspended();
        assert!(tab.can_go_back);
        assert!(tab.can_go_forward);

        tab.prepare_history_for_wake();
        tab.apply_live_history(
            vec![TabHistoryEntry {
                url: "https://b.example/".into(),
                title: "B".into(),
            }],
            0,
        );
        assert!(tab.can_go_back);
        assert!(tab.can_go_forward);
        assert_eq!(tab.nav_history.len(), 3);
        assert!(!tab.can_engine_go_back());
        assert!(!tab.can_engine_go_forward());

        // Step back into pre-wake A and forward into pre-wake C without losing stack.
        let back = tab.step_history_back().unwrap();
        assert_eq!(back.url, "https://a.example/");
        tab.apply_live_history(
            vec![
                TabHistoryEntry {
                    url: "https://b.example/".into(),
                    title: "B".into(),
                },
                TabHistoryEntry {
                    url: "https://a.example/".into(),
                    title: "A".into(),
                },
            ],
            1,
        );
        assert!(!tab.can_go_back);
        assert!(tab.can_go_forward);

        let fwd = tab.step_history_forward().unwrap();
        assert_eq!(fwd.url, "https://b.example/");
        tab.apply_live_history(
            vec![
                TabHistoryEntry {
                    url: "https://b.example/".into(),
                    title: "B".into(),
                },
                TabHistoryEntry {
                    url: "https://a.example/".into(),
                    title: "A".into(),
                },
                TabHistoryEntry {
                    url: "https://b.example/".into(),
                    title: "B".into(),
                },
            ],
            2,
        );
        // Branch to X from B: truncates C cleanly while preserving A.
        tab.apply_live_history(
            vec![
                TabHistoryEntry {
                    url: "https://b.example/".into(),
                    title: "B".into(),
                },
                TabHistoryEntry {
                    url: "https://a.example/".into(),
                    title: "A".into(),
                },
                TabHistoryEntry {
                    url: "https://b.example/".into(),
                    title: "B".into(),
                },
                TabHistoryEntry {
                    url: "https://x.example/".into(),
                    title: "X".into(),
                },
            ],
            3,
        );
        assert_eq!(
            tab.nav_history.iter().map(|e| e.url.as_str()).collect::<Vec<_>>(),
            vec!["https://a.example/", "https://b.example/", "https://x.example/"]
        );
        assert!(tab.can_engine_go_back());
        assert!(!tab.can_go_forward);
    }

    #[test]
    fn media_controls_excluded_host_normalization() {
        assert_eq!(
            BrowserData::normalize_excluded_host("https://www.Twitch.tv/channel?a=1#live")
                .as_deref(),
            Some("twitch.tv")
        );
        assert_eq!(
            BrowserData::normalize_excluded_host("  http://WWW.Discord.COM:8443/channels/1  ")
                .as_deref(),
            Some("discord.com")
        );
        assert_eq!(
            BrowserData::normalize_excluded_host("twitch.tv.").as_deref(),
            Some("twitch.tv")
        );
        assert_eq!(
            BrowserData::normalize_excluded_host("WWW.Example.org:443/path?x=1").as_deref(),
            Some("example.org")
        );
        assert_eq!(
            BrowserData::normalize_excluded_host("music.youtube.com").as_deref(),
            Some("music.youtube.com")
        );
        assert_eq!(BrowserData::normalize_excluded_host(""), None);
        assert_eq!(BrowserData::normalize_excluded_host("   "), None);
        assert_eq!(BrowserData::normalize_excluded_host("www."), None);
        assert_eq!(BrowserData::normalize_excluded_host("https://"), None);
        assert_eq!(BrowserData::normalize_excluded_host("not a host"), None);
        assert_eq!(BrowserData::normalize_excluded_host(".twitch.tv"), None);
        assert_eq!(BrowserData::normalize_excluded_host("twitch..tv"), None);
        assert_eq!(BrowserData::normalize_excluded_host("bad_host.tv"), None);
    }

    #[test]
    fn media_controls_exclusion_matching_dedup_and_removal() {
        let mut data = BrowserData::default_workspace();
        assert!(data.media_controls_excluded_hosts.is_empty());

        // Deduplication across URL and bare host forms.
        assert_eq!(
            data.add_media_controls_excluded_host("https://www.Twitch.tv/channel")
                .as_deref(),
            Some("twitch.tv")
        );
        assert_eq!(data.add_media_controls_excluded_host("twitch.tv"), None);
        assert_eq!(data.add_media_controls_excluded_host("WWW.TWITCH.TV."), None);
        assert_eq!(data.media_controls_excluded_hosts, vec!["twitch.tv"]);

        // Exact, www., and dot-bounded subdomain matches.
        assert!(data.is_media_controls_excluded("https://twitch.tv/streamer"));
        assert!(data.is_media_controls_excluded("https://www.twitch.tv/streamer"));
        assert!(data.is_media_controls_excluded("https://clips.twitch.tv/AwesomeClip"));
        assert!(data.is_media_controls_excluded("https://a.b.twitch.tv/"));

        // Non-matching suffixes and unrelated URLs.
        assert!(!data.is_media_controls_excluded("https://notwitch.tv/live"));
        assert!(!data.is_media_controls_excluded("https://youtube.com/watch?v=123"));
        assert!(!data.is_media_controls_excluded("about:blank"));

        // Removal returns true when present and false when absent.
        assert!(data.remove_media_controls_excluded_host("twitch.tv"));
        assert!(!data.remove_media_controls_excluded_host("twitch.tv"));
        assert!(data.media_controls_excluded_hosts.is_empty());
        assert!(!data.is_media_controls_excluded("https://twitch.tv/streamer"));
    }

    #[test]
    fn delete_profile_reassigns_references_and_refuses_last_profile() {
        let mut data = BrowserData::default_workspace();
        assert!(data.profiles.len() >= 2);
        assert_eq!(
            data.delete_profile(ProfileId::new()),
            DeleteProfileOutcome::NotFound
        );
        let doomed = data.profiles[1].id;
        let doomed_name = data.profiles[1].name.clone();
        let fallback = data.profiles[0].id;

        match data.delete_profile(doomed) {
            DeleteProfileOutcome::Deleted {
                name,
                fallback_profile_id,
                ..
            } => {
                assert_eq!(name, doomed_name);
                assert_eq!(fallback_profile_id, fallback);
            }
            other => panic!("expected Deleted, got {other:?}"),
        }

        assert!(data.profile(doomed).is_none());
        assert!(data.spaces.iter().all(|s| s.profile_id != doomed));
        assert!(data.tabs.values().all(|t| t.profile_id != doomed));
        assert!(data.favorites.iter().all(|f| f.profile_id != doomed));
        assert!(data.archived.iter().all(|a| a.profile_id != doomed));
        assert!(data.extensions.iter().all(|e| e.profile_id != doomed));

        // Remove any extra profiles down to 1, then verify the last profile cannot be deleted.
        while data.profiles.len() > 1 {
            let pid = data.profiles.last().unwrap().id;
            assert!(matches!(
                data.delete_profile(pid),
                DeleteProfileOutcome::Deleted { .. }
            ));
        }
        let last = data.profiles[0].id;
        assert_eq!(
            data.delete_profile(last),
            DeleteProfileOutcome::CannotDeleteLastProfile
        );
    }

    fn assert_invariants(d: &BrowserData, ctx: &str) {
        assert!(d.spaces.iter().any(|s| s.id == d.active_space_id), "{ctx}: active space gone");
        assert!(d.favorites.iter().all(|f| d.tabs.contains_key(&f.tab_id)), "{ctx}: favorite dangling");
        for s in &d.spaces {
            let mut ids = s.today.clone();
            s.collect_pinned_tab_ids(&mut ids);
            assert!(ids.iter().all(|t| d.tabs.contains_key(t)), "{ctx}: today/pinned dangling");
            assert!(s.active_tab.is_none_or(|t| d.tabs.contains_key(&t)), "{ctx}: active_tab dangling");
            let Some(sp) = &s.split else { continue };
            let n = sp.panes.len();
            assert!((2..=4).contains(&n) && sp.ratios.len() == n && sp.focused_pane < n, "{ctx}: bad split {sp:?}");
            assert!(sp.ratios.iter().all(|r| r.is_finite() && *r > 0.0), "{ctx}: bad ratio {sp:?}");
            assert!((sp.ratios.iter().sum::<f32>() - 1.0).abs() < 1e-3, "{ctx}: ratios sum {sp:?}");
            assert_eq!(sp.panes.iter().collect::<HashSet<_>>().len(), n, "{ctx}: duplicate pane");
            assert!(sp.panes.iter().all(|t| d.tabs.contains_key(t)), "{ctx}: dangling pane");
        }
    }

    /// Deterministic candidate list (never iterate `tabs`: HashMap order is per-process random).
    fn known_tabs(d: &BrowserData) -> Vec<TabId> {
        let mut out: Vec<TabId> = d.favorites.iter().map(|f| f.tab_id).collect();
        for s in &d.spaces {
            out.extend(&s.today);
            s.collect_pinned_tab_ids(&mut out);
            out.extend(s.split.iter().flat_map(|sp| sp.panes.iter().copied()));
        }
        out
    }

    /// 200 fresh workspaces x 50 random ops = 10,000 ops over every split/tab/space/profile/peek path.
    #[test]
    fn randomized_split_layout_invariants_hold() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut rng = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for run in 0..200 {
            let mut d = BrowserData::default_workspace();
            for step in 0..50 {
                let r = rng();
                let ctx = format!("run {run} step {step} op {}", r % 18);
                let tabs = known_tabs(&d);
                let tab = if r % 23 == 0 || tabs.is_empty() {
                    TabId::new()
                } else {
                    tabs[(r >> 8) as usize % tabs.len()]
                };
                let space = d.spaces[(r >> 16) as usize % d.spaces.len()].id;
                let profile = d.profiles[(r >> 24) as usize % d.profiles.len()].id;
                match r % 18 {
                    0 => {
                        d.open_tab(space, format!("https://h{}.example/", r % 7), String::new(), r & 64 != 0);
                    }
                    1 => {
                        d.toggle_split_with_tab(None);
                    }
                    2 => {
                        d.toggle_split_with_tab(Some(tab));
                    }
                    3 => {
                        let delta = ((r >> 32) % 200) as f32 / 100.0 - 1.0;
                        if let Some(sp) = d.active_space_mut().and_then(|s| s.split.as_mut()) {
                            sp.adjust_divider((r >> 40) as usize % 4, delta);
                        }
                    }
                    4 => d.swap_split_panes(),
                    5 => {
                        d.close_tab(tab);
                    }
                    6 => {
                        d.close_tab_without_switching(tab);
                    }
                    7 => {
                        d.delete_space(space);
                    }
                    8 => {
                        d.delete_profile(profile);
                    }
                    9 => {
                        // Mirrors the UI's `expand_peek_to_tab` for an in-window Peek.
                        let mut t = Tab::new(d.active_profile().id, "https://peek.example/".into(), "Peek".into());
                        let id = TabId::new();
                        t.id = id;
                        d.tabs.insert(id, t);
                        if let Some(s) = d.active_space_mut() {
                            s.today.insert(0, id);
                        }
                        if r & 64 != 0 {
                            d.toggle_split_with_tab(Some(id));
                        } else {
                            d.activate_tab(id);
                        }
                    }
                    10 => d.activate_tab(tab),
                    11 => d.switch_space(space),
                    12 => {
                        d.clear_today_tabs(space);
                    }
                    13 => d.close_split_pane(tab),
                    14 => d.focus_split_pane((r >> 8) as usize % 4),
                    15 => {
                        d.move_tab_to_space(tab, space);
                    }
                    16 => {
                        if let Some(t) = d.tabs.get_mut(&tab) {
                            t.is_playing_audio = !t.is_playing_audio;
                        }
                    }
                    _ => {
                        if r & 64 != 0 {
                            d.create_space("S".into(), "*".into(), profile, SpaceTheme::presets()[0].clone());
                        } else {
                            d.create_profile("P".into(), false);
                        }
                    }
                }
                assert_invariants(&d, &ctx);
            }
        }
    }

    #[test]
    fn split_pane_removal_keeps_focus_and_repairs_bad_ratios() {
        let ids: Vec<TabId> = (0..4).map(|_| TabId::new()).collect();
        let mut sp = SplitLayout::new(ids[0], ids[1]);
        sp.add_pane(ids[2]);
        sp.add_pane(ids[3]);
        sp.focused_pane = 2;
        sp.remove_pane(ids[0]);
        assert_eq!(sp.panes[sp.focused_pane], ids[2], "focus must stay on the same tab");
        sp.ratios = vec![f32::NAN, 0.5, 0.5, 0.1];
        sp.adjust_divider(0, 0.1);
        sp.adjust_divider(1, f32::INFINITY);
        assert!(sp.ratios.iter().all(|r| r.is_finite()) && (sp.ratios.iter().sum::<f32>() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn site_zoom_is_clamped_normalized_and_per_host() {
        let mut d = BrowserData::default_workspace();
        assert_eq!(d.set_site_zoom("https://WWW.Example.com:8443/a", 1.234), 1.23);
        assert_eq!(d.site_zoom("http://example.com/other"), 1.23);
        assert_eq!(d.site_zoom("https://docs.example.com/"), 1.0, "no subdomain leak");
        assert_eq!(d.site_zoom("https://notexample.com/"), 1.0, "no suffix leak");
        assert_eq!(d.set_site_zoom("https://big.example/", 9.0), 3.0);
        assert_eq!(d.set_site_zoom("https://small.example/", 0.01), 0.25);
        assert_eq!(d.set_site_zoom("https://nan.example/", f64::NAN), 1.0);
        assert_eq!(d.set_site_zoom("about:blank", 2.0), 2.0);
        assert_eq!(d.set_site_zoom("arona://settings", 2.0), 2.0);
        assert_eq!(d.site_zoom.len(), 3, "internal/NaN levels are not stored");
        d.set_site_zoom("https://example.com/", 1.0);
        assert!(!d.site_zoom.contains_key("example.com"), "100% removes the entry");
        d.site_zoom.insert("bad.example".into(), 50.0);
        assert_eq!(d.site_zoom("https://bad.example/"), 3.0, "persisted junk is clamped on read");

        let mut json = serde_json::to_value(&d).unwrap();
        let obj = json.as_object_mut().unwrap();
        obj.remove("site_zoom");
        let old: BrowserData = serde_json::from_value(json).unwrap();
        assert!(old.site_zoom.is_empty());
        let back: BrowserData = serde_json::from_value(serde_json::to_value(&d).unwrap()).unwrap();
        assert_eq!(back.site_zoom("https://big.example/"), 3.0);
    }

    #[test]
    fn toolbar_layout_backward_compat_and_serde_roundtrip() {
        let mut data = BrowserData::default_workspace();
        assert_eq!(data.toolbar_layout, None);
        assert_eq!(data.effective_toolbar_layout(), ToolbarLayout::MultipleToolbars);

        // Legacy workspace with `hide_top_bar: true` and no `toolbar_layout` field.
        data.hide_top_bar = true;
        let mut json = serde_json::to_value(&data).unwrap();
        json.as_object_mut().unwrap().remove("toolbar_layout");
        let legacy: BrowserData = serde_json::from_value(json).unwrap();
        assert_eq!(legacy.toolbar_layout, None);
        assert_eq!(legacy.effective_toolbar_layout(), ToolbarLayout::SingleToolbar);

        // Explicit variants round-trip and override `hide_top_bar` fallback.
        for layout in [
            ToolbarLayout::SingleToolbar,
            ToolbarLayout::MultipleToolbars,
            ToolbarLayout::CollapsedSidebar,
        ] {
            data.toolbar_layout = Some(layout);
            let roundtrip: BrowserData =
                serde_json::from_value(serde_json::to_value(&data).unwrap()).unwrap();
            assert_eq!(roundtrip.toolbar_layout, Some(layout));
            assert_eq!(roundtrip.effective_toolbar_layout(), layout);
            assert_eq!(roundtrip.top_bar_auto_hides(), layout == ToolbarLayout::SingleToolbar);
            data.show_title_bar = true;
            assert!(!data.top_bar_auto_hides());
            data.show_title_bar = false;
        }
    }

    #[test]
    fn session_snapshot_saves_roundtrips_and_restores() {
        let mut data = BrowserData::default_workspace();
        let snap = data
            .save_session_snapshot(Some("Research Batch".to_owned()))
            .expect("expected snapshot");
        assert_eq!(snap.name, "Research Batch");
        assert!(!snap.urls.is_empty());

        let roundtrip: BrowserData =
            serde_json::from_value(serde_json::to_value(&data).unwrap()).unwrap();
        assert_eq!(roundtrip.session_snapshots.len(), 1);
        assert_eq!(roundtrip.session_snapshots[0], snap);

        let mut restored_data = roundtrip;
        let before_count = restored_data.active_space().unwrap().today.len();
        let (name, created) = restored_data
            .restore_last_session_snapshot()
            .expect("restore snapshot");
        assert_eq!(name, "Research Batch");
        assert_eq!(created.len(), snap.urls.len());
        assert_eq!(
            restored_data.active_space().unwrap().today.len(),
            before_count + snap.urls.len()
        );
    }

    #[test]
    fn saved_custom_themes_roundtrip_and_preserve_backdrop() {
        let mut data = BrowserData::default_workspace();
        let mut theme = SpaceTheme::presets()[0].clone();
        theme.accent = 0x11aa22;
        theme.overrides.tile_bg = Some(0x222233);
        theme.overrides.border = Some(0x444455);

        assert!(data.save_custom_theme("", &theme).is_err());
        assert!(data.save_custom_theme("Arona", &theme).is_err());
        assert!(data.save_custom_theme(CUSTOM_THEME_NAME, &theme).is_err());

        let saved = data.save_custom_theme("Nightfall", &theme).expect("save theme");
        assert_eq!(saved.name, "Nightfall");
        assert_eq!(saved.accent, 0x11aa22);
        assert_eq!(saved.overrides.tile_bg, Some(0x222233));
        assert_eq!(saved.overrides.border, None);

        let roundtrip: BrowserData =
            serde_json::from_value(serde_json::to_value(&data).unwrap()).unwrap();
        assert!(roundtrip.is_saved_theme("Nightfall"));
        assert!(roundtrip.theme_choices(&theme).iter().any(|t| t.name == "Nightfall"));

        let mut after = roundtrip;
        assert!(after.delete_saved_theme("Nightfall"));
        assert!(!after.is_saved_theme("Nightfall"));
    }

    #[test]
    fn tab_volume_pct_defaults_and_clamps() {
        let mut tab = Tab::new(ProfileId::new(), "https://example.com".into(), "Example".into());
        assert_eq!(tab.volume_pct, None);
        assert_eq!(tab.volume_pct(), 100);
        tab.volume_pct = Some(42);
        assert_eq!(tab.volume_pct(), 42);
        tab.volume_pct = Some(150);
        assert_eq!(tab.volume_pct(), 100);
    }

    #[test]
    fn download_host_folder_prefers_page_url_and_filters_non_http() {
        assert_eq!(
            download_host_folder("https://www.pixiv.net/artworks/1", "https://i.pximg.net/img-original/a.png").as_deref(),
            Some("pixiv.net")
        );
        assert_eq!(
            download_host_folder("arona://downloads", "https://WWW.Example.COM/file.zip").as_deref(),
            Some("example.com")
        );
        assert_eq!(download_host_folder("about:blank", "data:image/png;base64,AAA"), None);
        assert_eq!(download_host_folder("blob:https://example.com/1", "file:///C:/a.png"), None);
        assert_eq!(download_host_folder("https://CON/", "https://NUL/"), None);
    }

    #[test]
    fn is_copyable_image_path_checks_supported_extensions() {
        for ext in ["png", "PNG", "jpg", "JPEG", "webp", "gif", "bmp", "ico", "tif", "TIFF"] {
            assert!(is_copyable_image_path(&format!("C:/tmp/shot.{ext}")));
        }
        assert!(!is_copyable_image_path("C:/tmp/archive.zip"));
        assert!(!is_copyable_image_path("C:/tmp/noext"));
        assert!(!is_copyable_image_path("C:/tmp/vector.svg"));
    }

    #[test]
    fn png_filename_from_url_handles_extensions_queries_and_empty() {
        assert_eq!(
            png_filename_from_url("https://cdn.example.com/img/hero.webp?w=1200#top"),
            "hero.png"
        );
        assert_eq!(png_filename_from_url("https://example.com/"), "image.png");
        assert_eq!(png_filename_from_url(""), "image.png");
        assert_eq!(png_filename_from_url("https://example.com/con.jpg"), "_con.png");
        assert_eq!(png_filename_from_url("https://example.com/a:b*c.jpeg"), "a_b_c.png");
        assert_eq!(png_filename_from_url("dir/a*b<c>.jpeg?q=1"), "a_b_c_.png");
    }

    #[test]
    fn unique_download_path_avoids_collisions() {
        let dir = std::env::temp_dir().join(format!("arona_unique_dl_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();

        let p0 = unique_download_path(&dir, "shot.png");
        assert_eq!(p0, dir.join("shot.png"));
        std::fs::write(&p0, b"0").unwrap();

        let p1 = unique_download_path(&dir, "shot.png");
        assert_eq!(p1, dir.join("shot (1).png"));
        std::fs::write(&p1, b"1").unwrap();

        let p2 = unique_download_path(&dir, "shot.png");
        assert_eq!(p2, dir.join("shot (2).png"));

        let no_ext0 = unique_download_path(&dir, "README");
        assert_eq!(no_ext0, dir.join("README"));
        std::fs::write(&no_ext0, b"a").unwrap();
        let no_ext1 = unique_download_path(&dir, "README");
        assert_eq!(no_ext1, dir.join("README (1)"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
