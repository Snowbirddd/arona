//! Command Bar fuzzy search, action catalog, and quick URL/Search ranking.

use crate::model::{BrowserData, FolderId, ProfileId, SidebarNode, Space, SpaceId, TabId};
use crate::url_util::{display_host, resolve_input};

/// Executable browser commands surfaced in the Command Bar (`>` prefix or inline match).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserAction {
    NewWindow,
    NewSpace,
    NewProfile,
    ToggleSidebar,
    FilterSidebarTabs,
    MoveTabUp,
    MoveTabDown,
    JumpToAudioTab,
    ToggleTopBar,
    ToggleSingleCollapsed,
    ToggleMultipleCollapsed,
    CycleToolbarLayout,
    ToggleFolderCounts,
    ToggleSplitView,
    SwapSplitPanes,
    TogglePopOutTab,
    OpenBoostStudio,
    OpenAdblockPanel,
    OpenSpaceTheme,
    ResetAppearance,
    OpenLibrary,
    OpenDownloads,
    OpenEasels,
    OpenSettings,
    OpenExtensions,
    OpenPasswords,
    AutofillPassword,
    ImportBrowserData,
    ImportFromZen,
    OpenMiniWindow,
    ClearTodayTabs,
    DuplicateTab,
    CloseDuplicateTabs,
    CopyAllTabUrls,
    ReopenClosedTab,
    SaveSessionSnapshot,
    RestoreLastSessionSnapshot,
    CopyCurrentUrl,
    CopyMarkdownLink,
    CaptureScreenshot,
    ToggleReaderMode,
    OpenSiteInfo,
    RecentTabSwitcher,
    ToggleFindInPage,
    TogglePictureInPicture,
    OpenDevTools,
    ToggleAdblockForSite,
    ReloadTab,
    ToggleMuteTab,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    PrintPage,
    ToggleFullscreen,
    SavePageAs,
    OpenHistory,
    GeneratePassword,
}

impl BrowserAction {
    pub const ALL: &'static [Self] = &[
        Self::NewWindow,
        Self::ToggleSidebar,
        Self::FilterSidebarTabs,
        Self::MoveTabUp,
        Self::MoveTabDown,
        Self::JumpToAudioTab,
        Self::ToggleTopBar,
        Self::ToggleSingleCollapsed,
        Self::ToggleMultipleCollapsed,
        Self::CycleToolbarLayout,
        Self::ToggleFolderCounts,
        Self::ToggleSplitView,
        Self::SwapSplitPanes,
        Self::OpenBoostStudio,
        Self::OpenAdblockPanel,
        Self::OpenSpaceTheme,
        Self::ResetAppearance,
        Self::OpenLibrary,
        Self::OpenDownloads,
        Self::OpenEasels,
        Self::OpenSettings,
        Self::OpenExtensions,
        Self::OpenPasswords,
        Self::AutofillPassword,
        Self::ImportBrowserData,
        Self::ImportFromZen,
        Self::OpenMiniWindow,
        Self::NewSpace,
        Self::NewProfile,
        Self::ClearTodayTabs,
        Self::DuplicateTab,
        Self::CloseDuplicateTabs,
        Self::CopyAllTabUrls,
        Self::ReopenClosedTab,
        Self::SaveSessionSnapshot,
        Self::RestoreLastSessionSnapshot,
        Self::CopyCurrentUrl,
        Self::CopyMarkdownLink,
        Self::CaptureScreenshot,
        Self::ToggleReaderMode,
        Self::OpenSiteInfo,
        Self::RecentTabSwitcher,
        Self::ToggleFindInPage,
        Self::TogglePictureInPicture,
        Self::OpenDevTools,
        Self::ToggleAdblockForSite,
        Self::ReloadTab,
        Self::ToggleMuteTab,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomReset,
        Self::PrintPage,
        Self::ToggleFullscreen,
        Self::SavePageAs,
        Self::OpenHistory,
        Self::GeneratePassword,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::NewWindow => "New Window",
            Self::NewSpace => "New Space",
            Self::NewProfile => "New Profile",
            Self::ToggleSidebar => "Toggle Sidebar",
            Self::FilterSidebarTabs => "Filter Sidebar Tabs",
            Self::MoveTabUp => "Move Active Tab Up",
            Self::MoveTabDown => "Move Active Tab Down",
            Self::JumpToAudioTab => "Jump to Playing Audio Tab",
            Self::ToggleTopBar => "Toggle Single / Multiple Toolbars",
            Self::ToggleSingleCollapsed => "Toggle Single / Collapsed Sidebar",
            Self::ToggleMultipleCollapsed => "Toggle Multiple / Collapsed Sidebar",
            Self::CycleToolbarLayout => "Cycle Toolbar Layout",
            Self::ToggleFolderCounts => "Toggle Pinned Folder Counts",
            Self::ToggleSplitView => "Toggle Split View",
            Self::SwapSplitPanes => "Swap Split Panes",
            Self::TogglePopOutTab => "Pop Out / Dock Tab",
            Self::OpenBoostStudio => "Open Boost Studio (CSS / JS / Zapper)",
            Self::OpenAdblockPanel => "Open Adblock Shield",
            Self::OpenSpaceTheme => "Customize Space Theme & Profile",
            Self::ResetAppearance => "Reset Appearance to Defaults",
            Self::OpenLibrary => "Open Library (Archive & History)",
            Self::OpenDownloads => "Open Downloads",
            Self::OpenEasels => "Open Easels",
            Self::OpenSettings => "Open Settings",
            Self::OpenExtensions => "Manage Chrome Extensions",
            Self::OpenPasswords => "Manage Saved Passwords",
            Self::AutofillPassword => "Autofill Saved Login",
            Self::ImportBrowserData => "Import History & Passwords from Browsers",
            Self::ImportFromZen => "Import Workspace from Zen Browser",
            Self::OpenMiniWindow => "Open Mini Window",
            Self::ClearTodayTabs => "Clear All Today Tabs",
            Self::DuplicateTab => "Duplicate Active Tab",
            Self::CloseDuplicateTabs => "Close Duplicate Tabs",
            Self::CopyAllTabUrls => "Copy All Tab URLs",
            Self::ReopenClosedTab => "Reopen Last Archived Tab",
            Self::SaveSessionSnapshot => "Save Session Snapshot",
            Self::RestoreLastSessionSnapshot => "Restore Last Session Snapshot",
            Self::CopyCurrentUrl => "Copy Current URL",
            Self::CopyMarkdownLink => "Copy Markdown Link",
            Self::CaptureScreenshot => "Capture Screenshot",
            Self::ToggleReaderMode => "Toggle Reader Mode",
            Self::OpenSiteInfo => "Site Info & Permissions",
            Self::RecentTabSwitcher => "Switch Recent Tabs",
            Self::ToggleFindInPage => "Find in Page",
            Self::TogglePictureInPicture => "Toggle Picture-in-Picture",
            Self::OpenDevTools => "Open Developer Tools",
            Self::ToggleAdblockForSite => "Toggle Adblock for Current Site",
            Self::ReloadTab => "Reload Active Tab",
            Self::ToggleMuteTab => "Mute / Unmute Active Tab",
            Self::ZoomIn => "Zoom In",
            Self::ZoomOut => "Zoom Out",
            Self::ZoomReset => "Reset Zoom (100%)",
            Self::PrintPage => "Print Page",
            Self::ToggleFullscreen => "Toggle Fullscreen",
            Self::SavePageAs => "Save Page As...",
            Self::OpenHistory => "Open History",
            Self::GeneratePassword => "Generate Password",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::NewWindow => "Open a new independent Arona browser window",
            Self::NewSpace => "Create a new Space with its own theme",
            Self::NewProfile => "Create an isolated Profile with separate cookies",
            Self::ToggleSidebar => "Show or collapse the sidebar",
            Self::FilterSidebarTabs => "Search and filter tabs directly in the sidebar",
            Self::MoveTabUp => "Move the active Today tab up one position",
            Self::MoveTabDown => "Move the active Today tab down one position",
            Self::JumpToAudioTab => "Switch to the next tab currently playing audio",
            Self::ToggleTopBar => "Switch between Single and Multiple toolbar layouts",
            Self::ToggleSingleCollapsed => "Switch between Single toolbar and Collapsed Sidebar layouts",
            Self::ToggleMultipleCollapsed => "Switch between Multiple toolbars and Collapsed Sidebar layouts",
            Self::CycleToolbarLayout => "Cycle Single, Multiple, and Collapsed Sidebar layouts",
            Self::ToggleFolderCounts => "Show or hide item counts inside pinned folders",
            Self::ToggleSplitView => "Open or close side-by-side Split View",
            Self::SwapSplitPanes => "Swap Split View panes",
            Self::TogglePopOutTab => "Pop the active tab into a floating browser window (or dock it back)",
            Self::OpenBoostStudio => "Style site, run JS, or zap DOM elements",
            Self::OpenAdblockPanel => "Inspect blocked trackers and filter rules",
            Self::OpenSpaceTheme => "Edit active Space colors, icon, or profile",
            Self::ResetAppearance => "Clear all custom appearance overrides and pins",
            Self::OpenLibrary => "Browse archived tabs, history, and downloads",
            Self::OpenDownloads => "View active and completed file downloads (arona://downloads)",
            Self::OpenEasels => "Open visual moodboards and pinboards (arona://easels)",
            Self::OpenSettings => "Open full-page Settings for Spaces, passwords, privacy, and browser import",
            Self::OpenExtensions => "Install, enable, pin, and import Chrome extensions",
            Self::OpenPasswords => "View, copy, add, import, and export saved logins",
            Self::AutofillPassword => "Fill matching saved username & password into the active page",
            Self::ImportBrowserData => "Import history & passwords from Zen, Firefox, Chrome, Edge, Brave, Vivaldi, or CSV",
            Self::ImportFromZen => "Import Spaces, folders, Essentials, and pinned tabs from Zen",
            Self::OpenMiniWindow => "Launch a compact floating browser window",
            Self::ClearTodayTabs => "Archive unpinned Today tabs in active Space",
            Self::DuplicateTab => "Open a copy of the active tab next to it",
            Self::CloseDuplicateTabs => "Close duplicate open tabs in the active Space",
            Self::CopyAllTabUrls => "Copy URLs of all open tabs in the active Space",
            Self::ReopenClosedTab => "Restore the most recently archived tab",
            Self::SaveSessionSnapshot => "Save current Space tabs as a named session snapshot",
            Self::RestoreLastSessionSnapshot => "Reopen tabs from the latest saved session snapshot",
            Self::CopyCurrentUrl => "Copy active tab URL to clipboard",
            Self::CopyMarkdownLink => "Copy active tab as a clean [Title](url) Markdown link",
            Self::CaptureScreenshot => "Capture a screenshot of the active webpage",
            Self::ToggleReaderMode => "Clean distraction-free article view on the active page",
            Self::OpenSiteInfo => "Inspect connection security and manage site permissions",
            Self::RecentTabSwitcher => "Cycle through recently active tabs",
            Self::ToggleFindInPage => "Search text inside the active page",
            Self::TogglePictureInPicture => "Float the active tab's video in an always-on-top mini window",
            Self::OpenDevTools => "Inspect DOM, network, and console",
            Self::ToggleAdblockForSite => "Allowlist or re-enable shield on current host",
            Self::ReloadTab => "Reload the active web view",
            Self::ToggleMuteTab => "Toggle audio mute on active tab",
            Self::ZoomIn => "Increase page zoom by 10%",
            Self::ZoomOut => "Decrease page zoom by 10%",
            Self::ZoomReset => "Reset page zoom to 100%",
            Self::PrintPage => "Print the active page",
            Self::ToggleFullscreen => "Enter or leave fullscreen (hides sidebar and top bar)",
            Self::SavePageAs => "Save the active page to disk",
            Self::OpenHistory => "Search and manage full browsing history (arona://history)",
            Self::GeneratePassword => "Copy a strong random password to the clipboard",
        }
    }

    pub const fn shortcut(self) -> &'static str {
        match self {
            Self::NewWindow => "Ctrl+N",
            Self::ToggleSidebar => "Ctrl+S",
            Self::FilterSidebarTabs => "Ctrl+Shift+A",
            Self::MoveTabUp => "Ctrl+Shift+Up",
            Self::MoveTabDown => "Ctrl+Shift+Down",
            Self::JumpToAudioTab => "Alt+A",
            Self::ToggleTopBar => "Ctrl+Shift+B",
            Self::ToggleSingleCollapsed => "Alt+Shift+B",
            Self::ToggleMultipleCollapsed => "Ctrl+Alt+Shift+B",
            Self::CycleToolbarLayout => "Ctrl+Alt+B",
            Self::ToggleSplitView => "Ctrl+\\",
            Self::OpenBoostStudio => "Ctrl+B",
            Self::OpenDownloads => "Ctrl+J",
            Self::OpenSettings => "Ctrl+,",
            Self::AutofillPassword => "Ctrl+Shift+L",
            Self::OpenMiniWindow => "Ctrl+Alt+N",
            Self::ReopenClosedTab => "Ctrl+Shift+T",
            Self::DuplicateTab => "Ctrl+Shift+D",
            Self::CopyCurrentUrl => "Ctrl+Shift+C",
            Self::CaptureScreenshot => "Ctrl+Shift+S",
            Self::ToggleReaderMode => "Alt+R",
            Self::RecentTabSwitcher => "Ctrl+Tab",
            Self::ToggleFindInPage => "Ctrl+F",
            Self::TogglePictureInPicture => "Alt+P",
            Self::OpenDevTools => "F12",
            Self::ReloadTab => "Ctrl+R",
            Self::ZoomIn => "Ctrl+=",
            Self::ZoomOut => "Ctrl+-",
            Self::ZoomReset => "Ctrl+0",
            Self::PrintPage => "Ctrl+P",
            Self::ToggleFullscreen => "F11",
            Self::OpenHistory => "Ctrl+H",
            Self::ResetAppearance => "Ctrl+Alt+Shift+0",
            _ => "",
        }
    }
}

/// Target payload executed when a Command Bar row is selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandKind {
    SwitchTab(TabId),
    SwitchSpace(SpaceId),
    NavigateUrl(String),
    SearchWeb(String),
    OpenHistory(String),
    RestoreArchived(uuid::Uuid),
    Action(BrowserAction),
    /// A pasted list of links, each opened in its own tab.
    OpenUrls(Vec<String>),
    PinToFolder(SpaceId, FolderId),
}

/// Optional Command Bar filter prefix (`@tabs`, `@pins`, `@history`, `@closed`, `>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandScope {
    All,
    Tabs,
    Pins,
    History,
    Closed,
    Actions,
}

impl CommandScope {
    pub const fn chip_label(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Tabs => Some("@tabs"),
            Self::Pins => Some("@pins"),
            Self::History => Some("@history"),
            Self::Closed => Some("@closed"),
            Self::Actions => Some("> Actions"),
        }
    }
}

/// Extracts an optional scope prefix (`@tabs`, `@pins`, `@history`, `@closed`, `>`) from raw input.
pub fn parse_command_scope(raw_query: &str) -> (CommandScope, &str) {
    let trimmed = raw_query.trim();
    if let Some(rest) = trimmed.strip_prefix('>') {
        return (CommandScope::Actions, rest.trim_start());
    }
    if let Some(after_at) = trimmed.strip_prefix('@') {
        let end = after_at.find(char::is_whitespace).unwrap_or(after_at.len());
        let token = &after_at[..end];
        let rest = after_at[end..].trim_start();
        if token.eq_ignore_ascii_case("tabs") || token.eq_ignore_ascii_case("tab") {
            return (CommandScope::Tabs, rest);
        }
        if token.eq_ignore_ascii_case("pins")
            || token.eq_ignore_ascii_case("pin")
            || token.eq_ignore_ascii_case("pinned")
        {
            return (CommandScope::Pins, rest);
        }
        if token.eq_ignore_ascii_case("history") || token.eq_ignore_ascii_case("hist") {
            return (CommandScope::History, rest);
        }
        if token.eq_ignore_ascii_case("closed") || token.eq_ignore_ascii_case("archive") {
            return (CommandScope::Closed, rest);
        }
    }
    (CommandScope::All, trimmed)
}

/// One ranked entry shown in the Command Bar dropdown.
#[derive(Debug, Clone)]
pub struct CommandItem {
    pub title: String,
    pub subtitle: String,
    pub badge: String,
    pub shortcut: String,
    pub score: i32,
    pub kind: CommandKind,
}

/// Queries open tabs, favorites, spaces, browser actions, history, and direct URL/search.
pub fn query_command_bar(data: &BrowserData, raw_query: &str) -> Vec<CommandItem> {
    let index = PaletteIndex::build(data, &[]);
    let mut hits = Vec::new();
    let direct = query_palette(data, &index, raw_query, &mut hits);
    direct.into_iter().chain(pin_to_folder_items(data, raw_query)).chain(hits.into_iter().map(|hit| index.command_item(data, hit))).collect()
}

/// "Pin to <folder>" rows for `pin [to] <part of a folder's name>`, across all Spaces.
pub fn pin_to_folder_items(data: &BrowserData, raw_query: &str) -> Vec<CommandItem> {
    fn walk(nodes: &[SidebarNode], space: &Space, needle: &str, data: &BrowserData, out: &mut Vec<CommandItem>) {
        for node in nodes {
            let SidebarNode::Folder { id, name, icon, children, .. } = node else { continue };
            let live = data.live_folders.iter().any(|l| l.folder_id == *id);
            if !live && let Some(score) = match_score(needle, &name.to_lowercase(), false) {
                let bonus = if space.id == data.active_space_id { ACTIVE_BONUS } else { 0 };
                out.push(CommandItem {
                    title: format!("Pin to {icon}  {name}"),
                    subtitle: format!("Move the current tab into this folder · {}", space.name),
                    badge: "Folder".into(),
                    shortcut: String::new(),
                    score: score + bonus,
                    kind: CommandKind::PinToFolder(space.id, *id),
                });
            }
            walk(children, space, needle, data, out);
        }
    }
    let (scope, query) = parse_command_scope(raw_query);
    if !matches!(scope, CommandScope::All | CommandScope::Actions) {
        return Vec::new();
    }
    let query = query.to_lowercase();
    let Some(needle) = query.strip_prefix("pin ") else {
        return Vec::new();
    };
    let needle = needle.trim_start();
    let needle = needle.strip_prefix("to ").unwrap_or(needle).trim();
    let mut out = Vec::new();
    for space in &data.spaces {
        walk(&space.pinned, space, needle, data, &mut out);
    }
    out.sort_by_key(|i| std::cmp::Reverse(i.score));
    out.truncate(6);
    out
}

/// Command Bar query against a cached `index`: returns the direct URL/search row (Enter-fast,
/// always first) and fills `hits` with the ranked index rows below it.
pub fn query_palette(data: &BrowserData, index: &PaletteIndex, raw_query: &str, hits: &mut Vec<(i32, u32)>) -> Option<CommandItem> {
    let (scope, query) = parse_command_scope(raw_query);

    match scope {
        CommandScope::Actions => {
            index.query_actions(query, 14, hits);
            return None;
        }
        CommandScope::Tabs => {
            index.query_tabs(query, 16, hits);
            return None;
        }
        CommandScope::Pins => {
            index.query_pins(query, 16, hits);
            return None;
        }
        CommandScope::History => {
            index.query_history(query, 16, hits);
            return None;
        }
        CommandScope::Closed => {
            index.query_closed(query, 16, hits);
            return None;
        }
        CommandScope::All => {}
    }

    if query.is_empty() {
        // Empty: active-space favorites/pinned/today first, then by base rank.
        index.query("", 12, hits);
        return None;
    }

    let engine = &data.active_profile().search_engine;
    if let Some(urls) = crate::url_util::parse_url_list(query, engine) {
        hits.clear();
        return Some(CommandItem {
            title: format!("Open {} links", urls.len()),
            subtitle: "Each one in its own tab".into(),
            badge: "Links".into(),
            shortcut: "Enter".into(),
            score: 2000,
            kind: CommandKind::OpenUrls(urls),
        });
    }
    let resolved = resolve_input(query, engine);
    let looks_url = resolved != engine.search_url(query);
    let (title, badge, score, kind) = if looks_url {
        (format!("Open {query}"), "URL", 2000, CommandKind::NavigateUrl(resolved.clone()))
    } else {
        (format!("Search {} for \"{query}\"", engine.label()), "Search", 1900, CommandKind::SearchWeb(resolved.clone()))
    };
    index.query(query, 13, hits);
    Some(CommandItem { title, subtitle: resolved, badge: badge.into(), shortcut: "Enter".into(), score, kind })
}

/// Tiered scorer, both sides already lowercased, allocation-free. Tiers never overlap:
/// exact 3000 > prefix 2000..=2200 > substring 800..=1400 > subsequence 1..=700.
/// `fuzzy: false` stops at substring (used for URLs, where subsequence hits are noise).
fn match_score(q: &str, h: &str, fuzzy: bool) -> Option<i32> {
    let (qb, hb) = (q.as_bytes(), h.as_bytes());
    if q.is_empty() {
        return Some(0);
    }
    if q.len() > h.len() {
        return None;
    }
    let cover = (100 * q.len() / h.len()) as i32;
    if h == q {
        return Some(3000);
    }
    if h.starts_with(q) {
        return Some(2000 + 2 * cover);
    }
    let boundary = |i: usize| i == 0 || matches!(hb[i - 1], b' ' | b'/' | b'.' | b'-' | b'_');
    if let Some(pos) = h.find(q) {
        return Some(1000 + if boundary(pos) { 300 } else { 0 } + cover - (pos as i32).min(200));
    }
    if !fuzzy {
        return None;
    }
    let (mut pos, mut run, mut score) = (0, 0, 0);
    for &qc in qb {
        let off = hb[pos..].iter().position(|&c| c == qc)?;
        run = if off == 0 && pos > 0 { run + 1 } else { 1 };
        score += 4 + run * 3 + if boundary(pos + off) { 6 } else { 0 };
        pos += off + 1;
    }
    Some(score.min(700))
}

fn byte_mask(s: &str) -> u64 {
    s.bytes().fold(0, |m, b| m | 1 << (b & 63))
}

/// What a palette row opens. Richer than `CommandKind`; see `PaletteIndex::command_item` for the mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteTarget {
    Tab(TabId),
    Folder(SpaceId, FolderId),
    Space(SpaceId),
    Profile(ProfileId),
    History(String),
    Archived(uuid::Uuid),
    Download(uuid::Uuid),
    /// Extension `runtime_id`.
    Extension(String),
    /// Index into the `settings_sections` slice given to `PaletteIndex::build`.
    Settings(usize),
    Action(BrowserAction),
}

/// One searchable row; `key_lc`/`detail_lc` are the pre-lowercased haystacks.
#[derive(Debug, Clone)]
pub struct PaletteEntry {
    pub target: PaletteTarget,
    pub title: String,
    pub subtitle: String,
    pub badge: &'static str,
    pub base: i32,
    key_lc: Box<str>,
    detail_lc: Box<str>,
    /// Bloom of bytes present in either haystack; cheap reject before scoring.
    mask: u64,
}

/// Snapshot of everything the palette can jump to. Rebuild when `BrowserData` changes;
/// `query` is then allocation-free once `out` has grown to fit.
#[derive(Debug, Clone, Default)]
pub struct PaletteIndex {
    pub entries: Vec<PaletteEntry>,
    tab_range: std::ops::Range<usize>,
    pin_range: std::ops::Range<usize>,
    action_range: std::ops::Range<usize>,
    history_range: std::ops::Range<usize>,
    closed_range: std::ops::Range<usize>,
}

const ACTIVE_BONUS: i32 = 150;
const DETAIL_PENALTY: i32 = 100;
const HISTORY_CAP: usize = 10_000;

impl PaletteIndex {
    /// `settings_sections`: labels of the Settings pages (UI-owned), surfaced as `PaletteTarget::Settings(i)`.
    pub fn build(data: &BrowserData, settings_sections: &[&str]) -> Self {
        let mut ix = Self {
            entries: Vec::with_capacity(
                data.history.len().min(HISTORY_CAP) + data.tabs.len() + data.archived.len().min(250) + 128,
            ),
            tab_range: 0..0,
            pin_range: 0..0,
            action_range: 0..0,
            history_range: 0..0,
            closed_range: 0..0,
        };
        let active_profile = data.active_profile().id;
        let tabs_start = ix.entries.len();
        for space in &data.spaces {
            let bonus = if space.id == data.active_space_id { ACTIVE_BONUS } else { 0 };
            for id in &space.today {
                if let Some(t) = data.tabs.get(id) {
                    let sub = format!("{} · {}", space.name, display_host(&t.url));
                    ix.push(PaletteTarget::Tab(*id), "Switch Tab", 200 + bonus, t.display_title(), sub, &t.url);
                }
            }
        }
        ix.tab_range = tabs_start..ix.entries.len();

        let pins_start = ix.entries.len();
        for fav in &data.favorites {
            if let Some(t) = data.tabs.get(&fav.tab_id) {
                let bonus = if fav.profile_id == active_profile { ACTIVE_BONUS } else { 0 };
                ix.push(PaletteTarget::Tab(t.id), "Favorite", 240 + bonus, t.display_title(), display_host(&t.url), &t.url);
            }
        }
        let mut pinned = Vec::new();
        for space in &data.spaces {
            let bonus = if space.id == data.active_space_id { ACTIVE_BONUS } else { 0 };
            pinned.clear();
            space.collect_pinned_tab_ids(&mut pinned);
            for id in &pinned {
                if let Some(t) = data.tabs.get(id) {
                    let sub = format!("{} · {}", space.name, display_host(&t.url));
                    ix.push(PaletteTarget::Tab(*id), "Pinned", 220 + bonus, t.display_title(), sub, &t.url);
                }
            }
        }
        ix.pin_range = pins_start..ix.entries.len();

        for space in &data.spaces {
            let bonus = if space.id == data.active_space_id { ACTIVE_BONUS } else { 0 };
            ix.push_folders(&space.pinned, space, bonus);
            let title = format!("{}  {}", space.icon, space.name);
            ix.push_titled(PaletteTarget::Space(space.id), "Space", 170 + bonus, title, "Switch Space".into(), &space.name, "");
        }
        for p in &data.profiles {
            ix.push(PaletteTarget::Profile(p.id), "Profile", 160, &p.name, "Switch Profile".into(), "");
        }
        let actions_start = ix.entries.len();
        let no_split = data.active_space().is_none_or(|s| s.split.is_none());
        for &a in BrowserAction::ALL {
            let base = if a == BrowserAction::SwapSplitPanes && no_split { 100 } else { 150 };
            ix.push(PaletteTarget::Action(a), "Action", base, a.title(), a.subtitle().into(), "");
        }
        ix.action_range = actions_start..ix.entries.len();
        for (i, s) in settings_sections.iter().enumerate() {
            ix.push(PaletteTarget::Settings(i), "Settings", 140, s, "Open Settings".into(), "");
        }
        for e in &data.extensions {
            ix.push(PaletteTarget::Extension(e.runtime_id.clone()), "Extension", 130, &e.name, e.description.clone(), "");
        }
        for d in &data.downloads {
            ix.push(PaletteTarget::Download(d.id), "Download", 110, &d.filename, d.url.clone(), &d.url);
        }
        let history_start = ix.entries.len();
        for h in data.history.iter().rev().take(HISTORY_CAP) {
            let title = if h.title.is_empty() { display_host(&h.url) } else { h.title.clone() };
            let base = h.visit_count.min(20) as i32 * 5;
            ix.push_titled(PaletteTarget::History(h.url.clone()), "History", base, title, h.url.clone(), &h.title, &h.url);
        }
        ix.history_range = history_start..ix.entries.len();

        let closed_start = ix.entries.len();
        for (recency, archived) in data.archived.iter().rev().take(250).enumerate() {
            let title = if archived.title.trim().is_empty() {
                display_host(&archived.url)
            } else {
                archived.title.clone()
            };
            let sub = format!("Restore · {}", display_host(&archived.url));
            let base = 300 - (recency as i32).min(250);
            ix.push_titled(
                PaletteTarget::Archived(archived.id),
                "Closed",
                base,
                title,
                sub,
                &archived.title,
                &archived.url,
            );
        }
        ix.closed_range = closed_start..ix.entries.len();
        ix
    }

    fn push(&mut self, target: PaletteTarget, badge: &'static str, base: i32, title: &str, sub: String, detail: &str) {
        self.push_titled(target, badge, base, title.to_owned(), sub, title, detail);
    }

    #[allow(clippy::too_many_arguments)]
    fn push_titled(&mut self, target: PaletteTarget, badge: &'static str, base: i32, title: String, subtitle: String, key: &str, detail: &str) {
        let d = detail.to_lowercase();
        let d = d.strip_prefix("https://").or_else(|| d.strip_prefix("http://")).unwrap_or(&d);
        let d: Box<str> = d.strip_prefix("www.").unwrap_or(d).into();
        let key_lc: Box<str> = key.to_lowercase().into();
        let mask = byte_mask(&key_lc) | byte_mask(&d);
        self.entries.push(PaletteEntry { target, title, subtitle, badge, base, key_lc, detail_lc: d, mask });
    }

    fn push_folders(&mut self, nodes: &[SidebarNode], space: &Space, bonus: i32) {
        for node in nodes {
            if let SidebarNode::Folder { id, name, icon, children, .. } = node {
                let target = PaletteTarget::Folder(space.id, *id);
                self.push_titled(target, "Folder", 180 + bonus, format!("{icon}  {name}"), space.name.clone(), name, "");
                self.push_folders(children, space, bonus);
            }
        }
    }

    /// Fills `out` with up to `limit` `(score, entry index)` hits, best first; ties break on index,
    /// so results are deterministic. No allocation once `out` has capacity for every match.
    pub fn query(&self, query: &str, limit: usize, out: &mut Vec<(i32, u32)>) {
        self.query_range(query, limit, 0..self.closed_range.start, out);
    }

    /// Queries only `PaletteTarget::Action` entries without scanning tabs or history.
    pub fn query_actions(&self, query: &str, limit: usize, out: &mut Vec<(i32, u32)>) {
        self.query_range(query, limit, self.action_range.clone(), out);
    }

    /// Queries only open Today tabs (`@tabs`).
    pub fn query_tabs(&self, query: &str, limit: usize, out: &mut Vec<(i32, u32)>) {
        self.query_range(query, limit, self.tab_range.clone(), out);
    }

    /// Queries only Favorites & Pinned tabs (`@pins`).
    pub fn query_pins(&self, query: &str, limit: usize, out: &mut Vec<(i32, u32)>) {
        self.query_range(query, limit, self.pin_range.clone(), out);
    }

    /// Queries only History entries (`@history`).
    pub fn query_history(&self, query: &str, limit: usize, out: &mut Vec<(i32, u32)>) {
        self.query_range(query, limit, self.history_range.clone(), out);
    }

    /// Queries only recently closed / archived tabs (`@closed`).
    pub fn query_closed(&self, query: &str, limit: usize, out: &mut Vec<(i32, u32)>) {
        self.query_range(query, limit, self.closed_range.clone(), out);
    }

    fn query_range(
        &self,
        query: &str,
        limit: usize,
        range: std::ops::Range<usize>,
        out: &mut Vec<(i32, u32)>,
    ) {
        out.clear();
        // ponytail: ASCII-only case folding into a 256-byte stack buffer (longer queries are cut);
        // non-ASCII must be typed lowercase to match.
        let query = query.trim();
        let mut n = query.len().min(256);
        while !query.is_char_boundary(n) {
            n -= 1;
        }
        let mut buf = [0u8; 256];
        buf[..n].copy_from_slice(&query.as_bytes()[..n]);
        buf[..n].make_ascii_lowercase();
        let q = std::str::from_utf8(&buf[..n]).unwrap_or_default();
        let qmask = byte_mask(q);
        for (i, e) in self.entries[range.clone()]
            .iter()
            .enumerate()
            .filter(|(_, e)| e.mask & qmask == qmask)
        {
            let key = match_score(q, &e.key_lc, true);
            let detail = match_score(q, &e.detail_lc, false).map(|s| s - DETAIL_PENALTY);
            if let Some(s) = key.max(detail) {
                out.push((s + e.base, (range.start + i) as u32));
            }
        }
        let order = |a: &(i32, u32), b: &(i32, u32)| b.0.cmp(&a.0).then(a.1.cmp(&b.1));
        if out.len() > limit {
            if limit > 0 {
                out.select_nth_unstable_by(limit - 1, order);
            }
            out.truncate(limit);
        }
        out.sort_unstable_by(order);
    }

    /// Maps a hit onto today's `CommandItem`/`CommandKind` (lossy for targets `CommandKind` can't express).
    pub fn command_item(&self, data: &BrowserData, (score, i): (i32, u32)) -> CommandItem {
        let e = &self.entries[i as usize];
        let kind = match &e.target {
            PaletteTarget::Tab(id) => CommandKind::SwitchTab(*id),
            PaletteTarget::Folder(space, _) | PaletteTarget::Space(space) => CommandKind::SwitchSpace(*space),
            PaletteTarget::Profile(p) => match data.spaces.iter().find(|s| s.profile_id == *p) {
                Some(s) => CommandKind::SwitchSpace(s.id),
                None => CommandKind::Action(BrowserAction::OpenSettings),
            },
            PaletteTarget::History(url) => CommandKind::OpenHistory(url.clone()),
            PaletteTarget::Archived(id) => CommandKind::RestoreArchived(*id),
            PaletteTarget::Download(_) => CommandKind::Action(BrowserAction::OpenDownloads),
            PaletteTarget::Extension(_) => CommandKind::Action(BrowserAction::OpenExtensions),
            PaletteTarget::Settings(_) => CommandKind::Action(BrowserAction::OpenSettings),
            PaletteTarget::Action(a) => CommandKind::Action(*a),
        };
        let shortcut = if let PaletteTarget::Action(a) = e.target { crate::shortcuts::current_chord(a.shortcut()) } else { String::new() };
        CommandItem { title: e.title.clone(), subtitle: e.subtitle.clone(), badge: e.badge.to_owned(), shortcut, score, kind }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_bar_ranks_actions_urls_and_tabs() {
        let data = BrowserData::default_workspace();
        let actions = query_command_bar(&data, ">split");
        assert!(!actions.is_empty());
        assert!(matches!(actions[0].kind, CommandKind::Action(BrowserAction::ToggleSplitView)));

        let url_res = query_command_bar(&data, "crates.io");
        assert!(matches!(url_res[0].kind, CommandKind::NavigateUrl(ref u) if u == "https://crates.io"));

        let tab_res = query_command_bar(&data, "github");
        assert!(matches!(
            tab_res[0].kind,
            CommandKind::SearchWeb(ref u) if u == "https://www.google.com/search?q=github"
        ));
        assert!(tab_res.iter().any(|i| matches!(i.kind, CommandKind::SwitchTab(_))));

        for (query, expected, expected_shortcut) in [
            (">new window", BrowserAction::NewWindow, "Ctrl+N"),
            (">easels", BrowserAction::OpenEasels, ""),
            (">screenshot", BrowserAction::CaptureScreenshot, "Ctrl+Shift+S"),
            (">reader", BrowserAction::ToggleReaderMode, "Alt+R"),
            (">site info", BrowserAction::OpenSiteInfo, ""),
            (">recent tabs", BrowserAction::RecentTabSwitcher, "Ctrl+Tab"),
            (">markdown link", BrowserAction::CopyMarkdownLink, ""),
            (">copy link", BrowserAction::CopyMarkdownLink, ""),
        ] {
            let res = query_command_bar(&data, query);
            assert!(
                res.iter().any(|item| item.kind == CommandKind::Action(expected) && item.shortcut == expected_shortcut),
                "missing expected action for query '{query}'"
            );
        }
    }

    #[test]
    fn pin_to_folder_and_link_lists() {
        let today = |d: &BrowserData, id: SpaceId| d.spaces.iter().find(|s| s.id == id).unwrap().today.clone();
        let mut data = BrowserData::default_workspace();
        let here = data.active_space_id;
        let other = data.spaces.iter().find(|s| s.id != here).unwrap().id;
        let fid = FolderId::new();
        let folder = SidebarNode::Folder {
            id: fid,
            name: "Recipes".into(),
            icon: "x".into(),
            collapsed: false,
            children: Vec::new(),
        };
        data.spaces.iter_mut().find(|s| s.id == other).unwrap().pinned.push(folder);
        let want = CommandKind::PinToFolder(other, fid);
        for q in ["pin rec", "Pin to RECIPES", ">pin rec"] {
            assert!(query_command_bar(&data, q).iter().any(|i| i.kind == want), "{q}");
        }
        // Enter still searches first; other scopes and words do not match.
        assert!(matches!(query_command_bar(&data, "pin rec")[0].kind, CommandKind::SearchWeb(_)));
        for q in ["pinrec", "pin zzz", "@tabs pin rec"] {
            assert!(!query_command_bar(&data, q).iter().any(|i| i.kind == want), "{q}");
        }
        // The tab leaves the old Space and lands inside the folder of the other one.
        let tab = today(&data, here)[0];
        assert!(data.move_tab_to_space(tab, other));
        data.pin_tab_in(tab, other, Some(fid));
        assert!(!today(&data, here).contains(&tab) && !today(&data, other).contains(&tab));
        let space = data.spaces.iter().find(|s| s.id == other).unwrap();
        assert!(space.pinned.iter().any(|n| matches!(n, SidebarNode::Folder { id, children, .. }
            if *id == fid && matches!(children[..], [SidebarNode::Tab { tab_id }] if tab_id == tab))));

        let res = query_command_bar(&data, "https://a.example b.example");
        assert!(matches!(&res[0].kind, CommandKind::OpenUrls(u) if u.len() == 2));
    }

    #[test]
    fn match_score_is_monotonic_and_exact_dominates() {
        for c in ["github.com/rust-lang", "Open Downloads", "Reading list", "x"] {
            let lc = c.to_lowercase();
            let mut prev = 0;
            for k in 1..=lc.len() {
                let s = match_score(&lc[..k], &lc, true).unwrap();
                assert!(s >= prev, "typing more of {c:?} lowered the score at {k}");
                prev = s;
            }
            assert_eq!(prev, 3000);
        }
        // Tier order: exact > prefix > boundary substring > substring > subsequence.
        let s = |q: &str, h: &str| match_score(q, h, true).unwrap();
        assert!(s("abc", "abc") > s("abc", "abcd"));
        assert!(s("abc", "abcdefghijklmnopqrstuvwxyz") > s("abc", "x abc"));
        assert!(s("abc", "x abc") > s("abc", "xabc"));
        assert!(s("abc", &format!("{}abc", "x".repeat(300))) > s("abc", "a-b-c"));
        assert_eq!(match_score("abd", "abc", true), None);
        assert_eq!(match_score("ac", "abc", false), None);
    }

    #[test]
    fn palette_ranks_exact_active_and_url_prefix_over_history_noise() {
        use crate::model::HistoryEntry;
        let mut data = BrowserData::default_workspace();
        for i in 0..2000 {
            data.history.push(HistoryEntry {
                url: format!("https://noise{i}.example/open/downloads/github"),
                title: format!("Open Downloads mirror {i} gxixtxhxuxb"),
                visited_at: chrono::Utc::now(),
                visit_count: 999,
            });
        }
        data.history.push(HistoryEntry {
            url: "https://github.com/rust-lang/rust".into(),
            title: "rust".into(),
            visited_at: chrono::Utc::now(),
            visit_count: 1,
        });
        let index = PaletteIndex::build(&data, &["General", "Keyboard Shortcuts"]);
        let mut hits = Vec::new();
        let top = |q: &str, hits: &mut Vec<(i32, u32)>| {
            index.query(q, 5, hits);
            index.entries[hits[0].1 as usize].target.clone()
        };
        assert_eq!(top("open downloads", &mut hits), PaletteTarget::Action(BrowserAction::OpenDownloads));
        assert_eq!(top("github.com/rust", &mut hits), PaletteTarget::History("https://github.com/rust-lang/rust".into()));
        assert_eq!(top("keyboard", &mut hits), PaletteTarget::Settings(1));
        // Same title in two spaces: the active space's copy wins. Results are deterministic.
        let mut data = BrowserData::default_workspace();
        let other = data.spaces.iter().position(|s| s.id != data.active_space_id).unwrap();
        let (mine, theirs) = (data.active_space().unwrap().today[0], data.spaces[other].today[0]);
        data.tabs.get_mut(&mine).unwrap().title = "Zebra Docs".into();
        data.tabs.get_mut(&theirs).unwrap().title = "Zebra Docs".into();
        let index = PaletteIndex::build(&data, &[]);
        index.query("zebra docs", 5, &mut hits);
        assert_eq!(index.entries[hits[0].1 as usize].target, PaletteTarget::Tab(mine));
        let again = hits.clone();
        index.query("zebra docs", 5, &mut hits);
        assert_eq!(hits, again);
    }

    #[test]
    fn scope_prefixes_filter_tabs_pins_history_and_closed() {
        use crate::model::{ArchivedTab, HistoryEntry};
        let mut data = BrowserData::default_workspace();
        let active_space = data.active_space_id;
        let active_profile = data.active_profile().id;
        data.history.push(HistoryEntry {
            url: "https://history-only.example/docs".into(),
            title: "History Only".into(),
            visited_at: chrono::Utc::now(),
            visit_count: 3,
        });
        let archived_id = uuid::Uuid::new_v4();
        data.archived.push(ArchivedTab {
            id: archived_id,
            space_id: active_space,
            profile_id: active_profile,
            url: "https://closed-tab.example/guide".into(),
            title: "Closed Guide".into(),
            archived_at: chrono::Utc::now(),
        });

        let tabs = query_command_bar(&data, "@tabs");
        assert!(!tabs.is_empty());
        assert!(tabs.iter().all(|i| i.badge == "Switch Tab"));

        let pins = query_command_bar(&data, "@pins");
        assert!(!pins.is_empty());
        assert!(pins.iter().all(|i| i.badge == "Favorite" || i.badge == "Pinned"));

        let hist = query_command_bar(&data, "@history only");
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0].badge, "History");

        let closed = query_command_bar(&data, "@closed guide");
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].badge, "Closed");
        assert_eq!(closed[0].kind, CommandKind::RestoreArchived(archived_id));
    }
}
