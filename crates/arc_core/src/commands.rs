//! Command Bar fuzzy search, action catalog, and quick URL/Search ranking.

use crate::model::{BrowserData, SpaceId, TabId};
use crate::url_util::{display_host, resolve_input};

/// Executable browser commands surfaced in the Command Bar (`>` prefix or inline match).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserAction {
    NewWindow,
    NewSpace,
    NewProfile,
    ToggleSidebar,
    ToggleTopBar,
    ToggleFolderCounts,
    ToggleSplitView,
    SwapSplitPanes,
    OpenBoostStudio,
    OpenAdblockPanel,
    OpenSpaceTheme,
    OpenLibrary,
    OpenDownloads,
    OpenEasels,
    OpenSettings,
    OpenExtensions,
    OpenPasswords,
    AutofillPassword,
    ImportBrowserData,
    ImportFromZen,
    OpenLittleArc,
    ClearTodayTabs,
    ReopenClosedTab,
    CopyCurrentUrl,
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
        Self::ToggleTopBar,
        Self::ToggleFolderCounts,
        Self::ToggleSplitView,
        Self::SwapSplitPanes,
        Self::OpenBoostStudio,
        Self::OpenAdblockPanel,
        Self::OpenSpaceTheme,
        Self::OpenLibrary,
        Self::OpenDownloads,
        Self::OpenEasels,
        Self::OpenSettings,
        Self::OpenExtensions,
        Self::OpenPasswords,
        Self::AutofillPassword,
        Self::ImportBrowserData,
        Self::ImportFromZen,
        Self::OpenLittleArc,
        Self::NewSpace,
        Self::NewProfile,
        Self::ClearTodayTabs,
        Self::ReopenClosedTab,
        Self::CopyCurrentUrl,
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
            Self::ToggleTopBar => "Toggle Top Titlebar",
            Self::ToggleFolderCounts => "Toggle Pinned Folder Counts",
            Self::ToggleSplitView => "Toggle Split View",
            Self::SwapSplitPanes => "Swap Split Panes",
            Self::OpenBoostStudio => "Open Boost Studio (CSS / JS / Zapper)",
            Self::OpenAdblockPanel => "Open Adblock Shield",
            Self::OpenSpaceTheme => "Customize Space Theme & Profile",
            Self::OpenLibrary => "Open Library (Archive & History)",
            Self::OpenDownloads => "Open Downloads",
            Self::OpenEasels => "Open Easels",
            Self::OpenSettings => "Open Settings",
            Self::OpenExtensions => "Manage Chrome Extensions",
            Self::OpenPasswords => "Manage Saved Passwords",
            Self::AutofillPassword => "Autofill Saved Login",
            Self::ImportBrowserData => "Import History & Passwords from Browsers",
            Self::ImportFromZen => "Import Workspace from Zen Browser",
            Self::OpenLittleArc => "Open Little Arc Window",
            Self::ClearTodayTabs => "Clear All Today Tabs",
            Self::ReopenClosedTab => "Reopen Last Archived Tab",
            Self::CopyCurrentUrl => "Copy Current URL",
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
            Self::ToggleSidebar => "Show or collapse the Arc sidebar",
            Self::ToggleTopBar => "Show or hide the top window titlebar",
            Self::ToggleFolderCounts => "Show or hide item counts inside pinned folders",
            Self::ToggleSplitView => "Open or close side-by-side Split View",
            Self::SwapSplitPanes => "Swap Split View panes",
            Self::OpenBoostStudio => "Style site, run JS, or zap DOM elements",
            Self::OpenAdblockPanel => "Inspect blocked trackers and filter rules",
            Self::OpenSpaceTheme => "Edit active Space colors, icon, or profile",
            Self::OpenLibrary => "Browse archived tabs, history, and downloads",
            Self::OpenDownloads => "View active and completed file downloads (arona://downloads)",
            Self::OpenEasels => "Open visual moodboards and pinboards (arona://easels)",
            Self::OpenSettings => "Open full-page Settings for Spaces, passwords, privacy, and browser import",
            Self::OpenExtensions => "Install, enable, pin, and import Chrome extensions",
            Self::OpenPasswords => "View, copy, add, import, and export saved logins",
            Self::AutofillPassword => "Fill matching saved username & password into the active page",
            Self::ImportBrowserData => "Import history & passwords from Zen, Firefox, Chrome, Edge, Brave, Vivaldi, or CSV",
            Self::ImportFromZen => "Import Spaces, folders, Essentials, and pinned tabs from Zen",
            Self::OpenLittleArc => "Launch a compact floating browser window",
            Self::ClearTodayTabs => "Archive unpinned Today tabs in active Space",
            Self::ReopenClosedTab => "Restore the most recently archived tab",
            Self::CopyCurrentUrl => "Copy active tab URL to clipboard",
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
            Self::ToggleTopBar => "Ctrl+Shift+B",
            Self::ToggleSplitView => "Ctrl+\\",
            Self::OpenBoostStudio => "Ctrl+B",
            Self::OpenDownloads => "Ctrl+J",
            Self::OpenSettings => "Ctrl+,",
            Self::AutofillPassword => "Ctrl+Shift+L",
            Self::OpenLittleArc => "Ctrl+Alt+N",
            Self::ReopenClosedTab => "Ctrl+Shift+T",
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
    Action(BrowserAction),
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
    let trimmed = raw_query.trim();
    let actions_only = trimmed.starts_with('>');
    let query = trimmed.strip_prefix('>').unwrap_or(trimmed).trim();

    let mut items = Vec::new();
    let engine = data.active_profile().search_engine.clone();

    if actions_only {
        let in_split = data.active_space().is_some_and(|s| s.split.is_some());
        for &action in BrowserAction::ALL {
            if let Some(score) = fuzzy_score(query, action.title()) {
                let context_adj = if action == BrowserAction::SwapSplitPanes && !in_split {
                    -50
                } else {
                    0
                };
                items.push(CommandItem {
                    title: action.title().to_owned(),
                    subtitle: action.subtitle().to_owned(),
                    badge: "Action".to_owned(),
                    shortcut: crate::shortcuts::current_chord(action.shortcut()),
                    score: score + 200 + context_adj,
                    kind: CommandKind::Action(action),
                });
            }
        }
        items.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
        items.truncate(14);
        return items;
    }

    if query.is_empty() {
        // Empty state: show open tabs in active Space, then quick actions.
        if let Some(space) = data.active_space() {
            for &tab_id in &space.today {
                if let Some(tab) = data.tabs.get(&tab_id) {
                    items.push(CommandItem {
                        title: tab.display_title().to_owned(),
                        subtitle: display_host(&tab.url),
                        badge: "Today".to_owned(),
                        shortcut: String::new(),
                        score: 900,
                        kind: CommandKind::SwitchTab(tab_id),
                    });
                }
            }
            for fav in &data.favorites {
                if fav.profile_id == space.profile_id
                    && let Some(tab) = data.tabs.get(&fav.tab_id)
                {
                    items.push(CommandItem {
                        title: tab.display_title().to_owned(),
                        subtitle: display_host(&tab.url),
                        badge: "Favorite".to_owned(),
                        shortcut: String::new(),
                        score: 800,
                        kind: CommandKind::SwitchTab(tab.id),
                    });
                }
            }
        }
        for action in [
            BrowserAction::ToggleSplitView,
            BrowserAction::OpenBoostStudio,
            BrowserAction::OpenAdblockPanel,
            BrowserAction::OpenLittleArc,
            BrowserAction::ClearTodayTabs,
            BrowserAction::OpenLibrary,
        ] {
            items.push(CommandItem {
                title: action.title().to_owned(),
                subtitle: action.subtitle().to_owned(),
                badge: "Action".to_owned(),
                shortcut: crate::shortcuts::current_chord(action.shortcut()),
                score: 500,
                kind: CommandKind::Action(action),
            });
        }
        items.truncate(12);
        return items;
    }

    // 1. Direct URL or Search action at top for Enter-fast navigation.
    let resolved = resolve_input(query, &engine);
    let looks_url = resolved != engine.search_url(query);
    items.push(CommandItem {
        title: if looks_url {
            format!("Open {query}")
        } else {
            format!("Search {} for \"{query}\"", engine.label())
        },
        subtitle: resolved.clone(),
        badge: if looks_url { "URL" } else { "Search" }.to_owned(),
        shortcut: "Enter".to_owned(),
        score: if looks_url { 2000 } else { 1900 },
        kind: if looks_url {
            CommandKind::NavigateUrl(resolved)
        } else {
            CommandKind::SearchWeb(resolved)
        },
    });

    // 2. Existing tabs (Favorites, Pinned, Today across all spaces)
    let active_space_id = data.active_space_id;
    for space in &data.spaces {
        let space_bonus = if space.id == active_space_id { 150 } else { 0 };
        for &tab_id in &space.today {
            if let Some(tab) = data.tabs.get(&tab_id)
                && let Some(s) = fuzzy_score(query, &format!("{} {}", tab.title, tab.url))
            {
                items.push(CommandItem {
                    title: tab.display_title().to_owned(),
                    subtitle: format!("{} · {}", space.name, display_host(&tab.url)),
                    badge: "Switch Tab".to_owned(),
                    shortcut: String::new(),
                    score: s + 700 + space_bonus,
                    kind: CommandKind::SwitchTab(tab_id),
                });
            }
        }
        let mut pinned_ids = Vec::new();
        space.collect_pinned_tab_ids(&mut pinned_ids);
        for tab_id in pinned_ids {
            if let Some(tab) = data.tabs.get(&tab_id)
                && let Some(s) = fuzzy_score(query, &format!("{} {}", tab.title, tab.url))
            {
                items.push(CommandItem {
                    title: tab.display_title().to_owned(),
                    subtitle: format!("{} · {}", space.name, display_host(&tab.url)),
                    badge: "Pinned".to_owned(),
                    shortcut: String::new(),
                    score: s + 720 + space_bonus,
                    kind: CommandKind::SwitchTab(tab_id),
                });
            }
        }
    }

    for fav in &data.favorites {
        if let Some(tab) = data.tabs.get(&fav.tab_id)
            && let Some(s) = fuzzy_score(query, &format!("{} {}", tab.title, tab.url))
        {
            items.push(CommandItem {
                title: tab.display_title().to_owned(),
                subtitle: display_host(&tab.url),
                badge: "Favorite".to_owned(),
                shortcut: String::new(),
                score: s + 760,
                kind: CommandKind::SwitchTab(tab.id),
            });
        }
    }

    // 3. Spaces
    for space in &data.spaces {
        if let Some(s) = fuzzy_score(query, &space.name) {
            items.push(CommandItem {
                title: format!("{}  {}", space.icon, space.name),
                subtitle: "Switch Space".to_owned(),
                badge: "Space".to_owned(),
                shortcut: String::new(),
                score: s + 640,
                kind: CommandKind::SwitchSpace(space.id),
            });
        }
    }

    // 4. Browser Actions
    for &action in BrowserAction::ALL {
        if let Some(s) = fuzzy_score(query, action.title()) {
            items.push(CommandItem {
                title: action.title().to_owned(),
                subtitle: action.subtitle().to_owned(),
                badge: "Action".to_owned(),
                shortcut: crate::shortcuts::current_chord(action.shortcut()),
                score: s + 620,
                kind: CommandKind::Action(action),
            });
        }
    }

    // 5. History
    for entry in data.history.iter().rev().take(2000) {
        if let Some(s) = fuzzy_score(query, &format!("{} {}", entry.title, entry.url)) {
            items.push(CommandItem {
                title: if entry.title.is_empty() {
                    display_host(&entry.url)
                } else {
                    entry.title.clone()
                },
                subtitle: entry.url.clone(),
                badge: "History".to_owned(),
                shortcut: String::new(),
                score: s + 400,
                kind: CommandKind::OpenHistory(entry.url.clone()),
            });
        }
    }

    items.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    items.truncate(14);
    items
}

/// Simple subsequence fuzzy scorer; higher is better, `None` if characters don't appear in order.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let q: Vec<char> = query.to_ascii_lowercase().chars().collect();
    let c: Vec<char> = candidate.to_ascii_lowercase().chars().collect();
    if let Some(pos) = candidate.to_ascii_lowercase().find(&query.to_ascii_lowercase()) {
        // Exact substring bonus weighted toward start of candidate.
        return Some(250 - (pos as i32).min(120));
    }

    let mut qi = 0;
    let mut score = 0_i32;
    let mut consecutive = 0_i32;
    for (ci, &ch) in c.iter().enumerate() {
        if ch == q[qi] {
            consecutive += 1;
            score += 10 + consecutive * 6;
            if ci == 0 || c.get(ci.wrapping_sub(1)).is_some_and(|p| *p == ' ' || *p == '/' || *p == '.') {
                score += 12;
            }
            qi += 1;
            if qi == q.len() {
                return Some(score);
            }
        } else {
            consecutive = 0;
        }
    }
    None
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
        ] {
            let res = query_command_bar(&data, query);
            assert!(
                res.iter().any(|item| item.kind == CommandKind::Action(expected) && item.shortcut == expected_shortcut),
                "missing expected action for query '{query}'"
            );
        }
    }
}
