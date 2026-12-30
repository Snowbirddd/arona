//! Central `BrowserController` entity and `SharedBrowser` GPUI global state.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arona_core::boosts::{
    AutofillCandidate, compile_autofill_apply_script_checked,
    PICK_LOGIN_JS, compile_autofill_candidates_script,
    compile_fill_generated_password_script,
    compile_init_script, compile_live_boost_update, compile_reader_mode_toggle_script,
    compile_zap_mode_script,
};
use arona_core::browser_import::{
    DetectedBrowserProfile, discover_browser_profiles, import_history_from_path,
    import_bookmarks_from_profile, import_history_from_profile, import_passwords_from_file,
    import_passwords_from_profile,
};
use arona_core::extensions::{
    DiscoveredBrowserExtension, ExtensionSource, InstalledExtension, ParsedManifest, StoreKind,
    copy_unpacked_extension_to_managed_dir, discover_chromium_extensions, download_store_crx,
    extract_crx_or_zip_to_dir, extract_local_archive_to_dir, folder_has_reserved_chromium_entries, parse_extension_manifest,
    parse_store_extension_target,
};
use arona_core::password_vault::{
    AddressEntry, CardEntry, PasswordEntry, PasswordGenOptions, PasswordVault, generate_password,
};
use arona_core::sync::{
    SyncCollection, SyncConfig, SyncServerPairing,
    normalize_sync_server_url, parse_sync_pairing_input, run_sync_cycle, sync_register_server,
    sync_test_server,
};
use arona_core::url_util::{EASELS_URL, HISTORY_URL, display_host, extract_host, resolve_input};
use arona_core::zen_import::{ImportedIconFormat, import_zen_profile as run_zen_import};
use arona_core::adblock::{AdblockLogAction, AdblockLogEntry};
use arona_core::{
    AdblockEngine, AirTrafficRuleId, BoostTint, BrowserAction, BrowserData, CloseTabOutcome,
    CommandKind, DeleteProfileOutcome, DeleteSpaceOutcome, DownloadEntry, DownloadStatus, EaselCard,
    EaselCardId,
    EaselCardKind, EaselId, FolderId, LiveFeedItem, PermissionDecision, ProfileId, RequestKind,
    SidebarNode, SitePermissionKind, SpaceId, SpaceTheme, Tab, TabId, ToolbarLayout, TopBarItem,
    Userscript, UserscriptId, fetch_live_feed, store,
};
use arona_engine::{ParentWindowHandle, ShortcutKey, WebEngine, WebEvent, WebViewConfig};
use chrono::{Local, Utc};
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, ClipboardItem, Context, DisplayId, Entity, Global,
    Image, ImageFormat, Pixels, Point, TitlebarOptions,
    Window, WindowBounds, WindowHandle, WindowId, WindowKind, WindowOptions, point, px, size,
};
use parking_lot::RwLock;
use uuid::Uuid;

use crate::command_bar::{CommandBarMode, CommandBarWindow};
use crate::context_menu::{
    ContextMenuAction, ContextMenuItem, ContextMenuWindow, MENU_OUTER_PAD, build_autofill_menu,
    menu_dimensions,
};
use crate::DownloadsFilter;
use crate::theme_util::Icon;
use crate::peek_window::{PeekMode, PeekWindow};

pub use arona_ui_kit::win_util::{hwnd_from_window, resolve_app_icon_path};

/// Returns `true` for HTTPS URLs and loopback HTTP (`localhost`, `127.0.0.1`, `::1`).
fn is_secure_or_localhost_url(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.starts_with("https://") {
        return true;
    }
    if lower.starts_with("http://") {
        return matches!(
            extract_host(&lower).as_deref(),
            Some("localhost") | Some("127.0.0.1") | Some("::1") | Some("[::1]")
        );
    }
    false
}

/// Returns `true` only for HTTPS URLs on supported extension store origins
/// (`chromewebstore.google.com`, `chrome.google.com/webstore`, `microsoftedge.microsoft.com/addons`).
fn is_allowed_store_origin_url(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://") else {
        return false;
    };
    let (authority, path) = match rest.find(|c| ['/', '?', '#'].contains(&c)) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if authority.contains('@') {
        return false;
    }
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    if host == "chromewebstore.google.com" {
        true
    } else if host == "chrome.google.com" {
        path == "/webstore" || path.starts_with("/webstore/")
    } else if host == "microsoftedge.microsoft.com" {
        path == "/addons" || path.starts_with("/addons/")
    } else {
        false
    }
}

/// Sidebar item being renamed inline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarRename {
    Folder(SpaceId, FolderId),
    Tab(TabId),
    Space(SpaceId),
}

/// Which right-hand inspector drawer tab is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerTab {
    BoostStudio,
    Adblock,
    SpaceTheme,
    Library,
}

/// Active category inside the full-viewport Settings page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    General,
    Appearance,
    Performance,
    Profiles,
    Shortcuts,
    Passwords,
    HistoryPrivacy,
    Adblock,
    ControlPanelYouTube,
    ControlPanelX,
    ControlPanelReddit,
    ControlPanelPixiv,
    Sync,
    Import,
    Extensions,
}

impl SettingsSection {
    pub const ALL: &'static [Self] = &[
        Self::General,
        Self::Appearance,
        Self::Performance,
        Self::Profiles,
        Self::Shortcuts,
        Self::Passwords,
        Self::HistoryPrivacy,
        Self::Adblock,
        Self::ControlPanelYouTube,
        Self::ControlPanelX,
        Self::ControlPanelReddit,
        Self::ControlPanelPixiv,
        Self::Sync,
        Self::Import,
        Self::Extensions,
    ];

    pub const fn icon(self) -> Icon {
        match self {
            Self::General => Icon::Settings,
            Self::Appearance => Icon::Contrast,
            Self::Performance => Icon::Zap,
            Self::Profiles => Icon::User,
            Self::Shortcuts => Icon::Keyboard,
            Self::Passwords => Icon::Key,
            Self::HistoryPrivacy => Icon::Shield,
            Self::Adblock => Icon::Ban,
            Self::ControlPanelYouTube => Icon::Play,
            Self::ControlPanelX => Icon::Close,
            Self::ControlPanelReddit => Icon::Globe,
            Self::ControlPanelPixiv => Icon::Download,
            Self::Sync => Icon::Cloud,
            Self::Import => Icon::Download,
            Self::Extensions => Icon::Extensions,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Performance => "Performance",
            Self::Profiles => "Profiles & Spaces",
            Self::Shortcuts => "Keyboard Shortcuts",
            Self::Passwords => "Passwords",
            Self::HistoryPrivacy => "History & Privacy",
            Self::Adblock => "Ad Blocker",
            Self::ControlPanelYouTube => "YouTube Tweaks",
            Self::ControlPanelX => "X (Twitter) Tweaks",
            Self::ControlPanelReddit => "Reddit Tweaks",
            Self::ControlPanelPixiv => "Pixiv Tweaks",
            Self::Sync => "Sync",
            Self::Import => "Import Browser Data",
            Self::Extensions => "Extensions",
        }
    }

    /// Words for the Settings search box besides the label: what the page lets you change.
    pub const fn keywords(self) -> &'static str {
        match self {
            Self::General => "search engine suggestions spell check spelling languages writing \
                videos picture-in-picture pip playback media controls pictures images hover zoom \
                enlarge default browser updates version",
            Self::Appearance => "theme colors colours accent dark light font text size sidebar \
                top bar page frame app icon space name motion animation \
                toolbar layout collapsed sidebar single multiple",
            Self::Performance => "performance sleep tabs timeout memory restore tabs \
                slim chromium engine webgpu swiftshader process \
                game mode cpu cores core limit usage cap throttle",
            Self::Profiles => "profiles spaces add remove delete rename",
            Self::Shortcuts => "keyboard shortcuts hotkeys keys bindings",
            Self::Passwords => "passwords logins autofill addresses cards payment vault generate",
            Self::HistoryPrivacy => "history privacy clear browsing data cookies site permissions \
                camera microphone location notifications",
            Self::Adblock => "ad blocker ads filters filter lists rules allowlist popups cosmetic \
                element picker zapper",
            Self::ControlPanelYouTube => "youtube videos ads oled shorts",
            Self::ControlPanelX => "x twitter tweets download",
            Self::ControlPanelReddit => "reddit",
            Self::ControlPanelPixiv => "pixiv download images art",
            Self::Sync => "sync server pairing encryption passphrase devices",
            Self::Import => "import chrome firefox zen arc edge bookmarks passwords history",
            Self::Extensions => "extensions add-ons addons chrome web store",
        }
    }

    /// True when every word of `query` appears in the label or keywords (case-insensitive).
    pub fn matches_search(self, query: &str) -> bool {
        Self::words_match(&format!("{} {}", self.label(), self.keywords()), query)
    }

    /// True when every word of `query` appears in `hay` (case-insensitive).
    pub fn words_match(hay: &str, query: &str) -> bool {
        let hay = hay.to_lowercase();
        query.to_lowercase().split_whitespace().all(|w| hay.contains(w))
    }
}

/// Global handle allowing popup windows (Command Bar, Peek, Mini Window) to drive the main browser.
#[derive(Clone)]
pub struct SharedBrowser(pub Entity<BrowserController>);

impl Global for SharedBrowser {}

/// Tracks live Peek / Mini Window / Extension Popup sessions backed by temporary WebView2/CEF views.
pub struct PeekSession {
    /// `None` for in-window Peek overlays; `Some` for detached Mini Windows / Extension Popups.
    pub window_handle: Option<AnyWindowHandle>,
    pub tab_id: TabId,
    pub url: String,
    pub title: String,
    pub is_loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

/// Active in-window Peek popview rendered inside `BrowserWindow` over a frosted backdrop.
pub struct InlinePeekState {
    pub tab_id: TabId,
    pub backdrop: Option<Arc<Image>>,
    /// Logical `[left, top, width, height]` of the captured page area relative to the window.
    pub backdrop_page_rect: Option<[f32; 4]>,
    pub seq: u64,
}

/// Snapshot of everything the Android Back button can unwind (kept plain so the priority
/// order is unit-testable without a `BrowserController`).
#[derive(Default, Clone, Copy)]
struct BackState {
    fullscreen: bool,
    inline_overlay: bool,
    mobile_menu: bool,
    inline_peek: bool,
    find_bar: bool,
    drawer: bool,
    settings_page: bool,
    downloads_page: bool,
    mobile_sidebar: bool,
    can_go_back: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum BackStep {
    ExitFullscreen,
    DismissOverlay,
    CloseMobileMenu,
    ClosePeek,
    CloseFind,
    CloseDrawer,
    CloseSettings,
    CloseDownloads,
    CollapseSidebar,
    GoBack,
}

/// First applicable Back action, highest priority first.
fn next_back_step(s: &BackState) -> Option<BackStep> {
    Some(if s.fullscreen {
        BackStep::ExitFullscreen
    } else if s.inline_overlay {
        BackStep::DismissOverlay
    } else if s.mobile_menu {
        BackStep::CloseMobileMenu
    } else if s.inline_peek {
        BackStep::ClosePeek
    } else if s.find_bar {
        BackStep::CloseFind
    } else if s.drawer {
        BackStep::CloseDrawer
    } else if s.settings_page {
        BackStep::CloseSettings
    } else if s.downloads_page {
        BackStep::CloseDownloads
    } else if s.mobile_sidebar {
        BackStep::CollapseSidebar
    } else if s.can_go_back {
        BackStep::GoBack
    } else {
        return None;
    })
}

/// Popup surface rendered inside the main window (Android) instead of its own OS popup window.
/// `anchor` / `dims` are logical window-relative coordinates for the renderer to position it.
#[derive(Clone)]
pub enum InlineOverlay {
    CommandBar(Entity<crate::command_bar::CommandBarWindow>),
    ContextMenu {
        view: Entity<crate::context_menu::ContextMenuWindow>,
        anchor: Point<Pixels>,
        dims: (f32, f32),
    },
    SiteInfo {
        view: Entity<crate::site_info_popover::SiteInfoWindow>,
        anchor: Point<Pixels>,
    },
    TabSwitcher(Entity<crate::tab_switcher::TabSwitcherWindow>),
    ExtensionCluster {
        view: Entity<crate::extension_cluster::ExtensionClusterWindow>,
        anchor: Point<Pixels>,
    },
}

/// Credential captured on form submit awaiting user confirmation to save or update.
#[derive(Debug, Clone)]
pub struct PendingPasswordSave {
    pub tab_id: TabId,
    pub url: String,
    pub host: String,
    pub username: String,
    pub password: String,
    pub is_update: bool,
}

struct SaveSlot {
    pending: Option<(PathBuf, BrowserData)>,
    ack_waiters: Vec<flume::Sender<()>>,
    shutdown: bool,
}

/// Dedicated background writer thread with a latest-wins slot so coalesced saves
/// serialize cleanly in order without spawning an OS thread per mutation.
struct StateWriter {
    shared: Arc<(parking_lot::Mutex<SaveSlot>, parking_lot::Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl StateWriter {
    fn new() -> Self {
        let shared = Arc::new((
            parking_lot::Mutex::new(SaveSlot {
                pending: None,
                ack_waiters: Vec::new(),
                shutdown: false,
            }),
            parking_lot::Condvar::new(),
        ));
        let worker_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("arona-state-writer".into())
            .spawn(move || {
                let (lock, cvar) = &*worker_shared;
                loop {
                    let (job, waiters, stop) = {
                        let mut guard = lock.lock();
                        while guard.pending.is_none()
                            && guard.ack_waiters.is_empty()
                            && !guard.shutdown
                        {
                            cvar.wait(&mut guard);
                        }
                        (
                            guard.pending.take(),
                            std::mem::take(&mut guard.ack_waiters),
                            guard.shutdown,
                        )
                    };
                    if let Some((path, snapshot)) = job
                        && let Err(err) = store::save(&path, &snapshot)
                    {
                        tracing::warn!("failed to save workspace state: {err}");
                    }
                    for tx in waiters {
                        let _ = tx.send(());
                    }
                    if stop {
                        break;
                    }
                }
            })
            .ok();
        Self { shared, thread }
    }

    fn enqueue(&self, path: PathBuf, snapshot: BrowserData) {
        if self.thread.is_none() {
            if let Err(err) = store::save(&path, &snapshot) {
                tracing::warn!("failed to save workspace state: {err}");
            }
            return;
        }
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock();
        guard.pending = Some((path, snapshot));
        cvar.notify_one();
    }

    fn flush_sync(&self, path: PathBuf, snapshot: BrowserData) {
        if self.thread.is_none() {
            if let Err(err) = store::save(&path, &snapshot) {
                tracing::warn!("failed to save workspace state: {err}");
            }
            return;
        }
        let (tx, rx) = flume::bounded(1);
        {
            let (lock, cvar) = &*self.shared;
            let mut guard = lock.lock();
            guard.pending = Some((path, snapshot));
            guard.ack_waiters.push(tx);
            cvar.notify_one();
        }
        let _ = rx.recv();
    }
}

impl Drop for StateWriter {
    fn drop(&mut self) {
        {
            let (lock, cvar) = &*self.shared;
            let mut guard = lock.lock();
            guard.shutdown = true;
            cvar.notify_one();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn merge_unique_by_id<T>(dst: &mut Vec<T>, src: Vec<T>, id: fn(&T) -> Uuid) {
    if dst.is_empty() {
        *dst = src;
        return;
    }
    let mut seen: HashSet<Uuid> = dst.iter().map(id).collect();
    for item in src {
        if seen.insert(id(&item)) {
            dst.push(item);
        }
    }
}

/// Owns all browser workspace state, WebEngine handle, adblock shield, and popup coordination.
pub struct BrowserController {
    pub data: BrowserData,
    pub store_path: PathBuf,
    pub engine: Rc<dyn WebEngine>,
    pub adblock: Arc<RwLock<Arc<AdblockEngine>>>,
    pub environment_ready: bool,
    pub environment_error: Option<String>,
    pub recent_blocked: VecDeque<(String, String)>,
    pub adblock_log: VecDeque<AdblockLogEntry>,
    /// Currently hovered link URL reported by CEF `DisplayHandler::on_status_message`.
    pub hover_link_url: Option<String>,
    pub active_drawer: Option<DrawerTab>,
    pub settings_page_open: bool,
    pub settings_section: SettingsSection,
    pub downloads_page_open: bool,
    pub downloads_filter: DownloadsFilter,
    pub password_vault: PasswordVault,
    pub password_vault_path: PathBuf,
    pub revealed_password_ids: HashSet<Uuid>,
    /// Until when a successful OS re-authentication keeps password reveal/copy/export unlocked.
    pub(crate) reauth_until: Option<std::time::Instant>,
    pub(crate) reauth_in_flight: bool,
    /// Source key of the ad-block build in flight, so repeated syncs don't start another.
    pub(crate) adblock_pending_key: std::cell::Cell<u64>,
    /// Subscription-list key of the compiled base currently loaded in `self.adblock`.
    pub(crate) adblock_base_loaded_key: std::cell::Cell<Option<u64>>,
    /// Tab to reload once the ad-block build in flight is applied (its site's level changed).
    pub(crate) adblock_reload_tab: std::cell::Cell<Option<TabId>>,
    /// Full-list ad-block engine spawned on a background thread at startup.
    pub(crate) startup_adblock:
        std::cell::RefCell<Option<(u64, std::thread::JoinHandle<AdblockEngine>)>>,
    pub browser_profiles: Vec<DetectedBrowserProfile>,
    pub last_import_summary: Option<String>,
    /// Set for a moment after a download finished, for the tick on the download button.
    pub download_done: Option<Instant>,
    pub pending_password_save: Option<PendingPasswordSave>,
    /// An "Open this app?" dialog is showing; further requests are dropped meanwhile.
    external_app_prompt: bool,
    /// Tab whose last app link was declined: it may only ask again after a click.
    external_app_declined: Option<TabId>,
    /// Tab, host and time of the last "Open anyway?" that was answered with "Go back".
    page_blocked_declined: Option<(TabId, String, Instant)>,
    /// When a link last opened its app without asking.
    external_app_opened_at: Option<Instant>,
    global_hotkey: Option<arona_ui_kit::win_util::GlobalHotkey>,
    pub find_bar_open: bool,
    pub sidebar_filter_open: bool,
    pub sidebar_filter_focus_pending: bool,
    pub find_query: String,
    pub find_focus_pending: bool,
    pub new_tab_focus_pending: bool,
    /// Sidebar item currently being renamed inline (folder or tab).
    pub sidebar_rename: Option<SidebarRename>,
    pub rename_focus_pending: bool,
    /// Last fullscreen state applied to the window, and a pending change for the active window.
    pub fullscreen: bool,
    pub fullscreen_request: Option<bool>,
    pub zap_mode_active: bool,
    pub toast: Option<(String, Instant)>,
    /// Counts up with every toast.
    pub toast_seq: u64,
    pub update_status: UpdateStatus,
    pub vpn: Option<arona_vpn::Vpn>,
    pub vpn_status: VpnStatus,
    pub vpn_relays: Vec<arona_core::mullvad::Relay>,
    pub vpn_loading: bool,
    pub vpn_has_login: bool,
    update_auto_checked: bool,
    pub main_window_handle: Option<AnyWindowHandle>,
    pub main_hwnd: Option<ParentWindowHandle>,
    pub window_hosts: HashMap<WindowId, (Option<ParentWindowHandle>, AnyWindowHandle)>,
    pub main_window_bounds: Option<Bounds<Pixels>>,
    pub main_display_id: Option<DisplayId>,
    pub main_display_bounds: Option<Bounds<Pixels>>,
    pub command_bar_window: Option<AnyWindowHandle>,
    command_bar_seq: u64,
    pub context_menu_window: Option<AnyWindowHandle>,
    context_menu_seq: u64,
    pub pending_page_context_menu_id: Option<u64>,
    pub extension_cluster_window: Option<AnyWindowHandle>,
    extension_cluster_seq: u64,
    pub tab_switcher_window: Option<WindowHandle<crate::tab_switcher::TabSwitcherWindow>>,
    tab_switcher_opening: bool,
    tab_switcher_pending_delta: isize,
    pub zoom_badge_visible: bool,
    pub zoom_badge_hovered: bool,
    zoom_badge_seq: u64,
    pub site_info_window: Option<WindowHandle<crate::site_info_popover::SiteInfoWindow>>,
    pub mru_tabs: Vec<TabId>,
    pub tab_blocked_counts: HashMap<TabId, usize>,
    pub last_adblock_notify: Option<Instant>,
    tab_init_script_hashes: HashMap<TabId, u64>,
    /// One-shot token armed by `start_element_picker`; a picked rule is accepted only with it.
    pub picker_armed: Option<(TabId, String)>,
    /// Tab showing the full-window first-time setup page, while it is open.
    pub setup_tab: Option<TabId>,
    /// `arona://sync?...` pairing waiting for the user's confirmation in Settings > Sync.
    pub pending_sync_pairing: Option<String>,
    /// One token per Element Zapper session; zapped selectors are accepted only with it.
    pub zap_armed: Option<(TabId, String)>,
    pub peek_sessions: HashMap<TabId, PeekSession>,
    /// Tabs whose view was put to sleep; their next view gets `__aronaWake` so the page restores scroll.
    /// Live tab view state (no longer sleeps tabs automatically).
    /// Active in-window link Peek popview (never spawns a secondary OS window).
    pub inline_peek: Option<InlinePeekState>,
    pub(super) inline_peek_seq: u64,
    /// Active in-window popup (command bar, context menu, …); Android only.
    pub inline_overlay: Option<InlineOverlay>,
    /// Mobile slide-over sidebar (Android).
    pub mobile_sidebar_open: bool,
    /// Phone-width "More" sheet from the mobile chrome bar.
    pub mobile_menu_open: bool,
    /// Tab floated in the detached Picture-in-Picture window (see `pip_window.rs`).
    pub pip: Option<crate::pip_window::PipSession>,
    pub pip_last_bounds: Option<Bounds<Pixels>>,
    pub popout_last_bounds: Option<Bounds<Pixels>>,
    pub favicons: HashMap<String, Arc<Image>>,
    favicon_cache_dir: PathBuf,
    pub extensions_dir: PathBuf,
    pub extension_icons: HashMap<String, Arc<Image>>,
    pub userscript_runtime: arona_core::userscript::Runtime,
    pub assets_prewarmed: bool,
    pub discovered_browser_extensions: Vec<DiscoveredBrowserExtension>,
    pub pending_extension_installs:
        HashMap<(String, String), (ProfileId, ParsedManifest, ExtensionSource, Option<String>, bool)>,
    pub extension_status_msg: Option<String>,
    pub extension_install_busy: bool,
    pub sync_config: SyncConfig,
    pub sync_config_path: PathBuf,
    pub sync_status_msg: Option<String>,
    pub sync_busy: bool,
    save_scheduled: bool,
    state_writer: StateWriter,
    pub dirty: bool,
    /// Shortcut id waiting for a new key chord in Settings > Keyboard Shortcuts.
    pub recording_shortcut: Option<&'static str>,
}

fn load_image_from_path(path: &Path) -> Option<Arc<Image>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let bytes = std::fs::read(path).ok()?;
    let fmt = match ext.as_deref() {
        Some("png") if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" => {
            Some(ImageFormat::Png)
        }
        Some("svg")
            if std::str::from_utf8(&bytes)
                .map(|s| s.to_ascii_lowercase())
                .is_ok_and(|s| crate::theme_util::looks_like_svg(&s)) =>
        {
            Some(ImageFormat::Svg)
        }
        Some("jpg" | "jpeg") if bytes.len() >= 3 && bytes[0] == 0xff && bytes[1] == 0xd8 => {
            Some(ImageFormat::Jpeg)
        }
        Some("webp")
            if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" =>
        {
            Some(ImageFormat::Webp)
        }
        _ => None,
    }?;
    Some(Arc::new(Image::from_bytes(fmt, bytes)))
}

fn resolve_safe_rel_path(base: &Path, rel: &str) -> Option<PathBuf> {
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
    Some(out)
}

fn preload_favicons(cache_dir: &Path) -> HashMap<String, Arc<Image>> {
    let mut map = HashMap::new();
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return map;
    };
    // Only the most recently written icons are kept in RAM; older ones reload when a page needs them.
    const MAX_PRELOADED_FAVICONS: usize = 256;
    let mut files: Vec<_> = entries
        .flatten()
        .map(|e| (e.metadata().and_then(|m| m.modified()).ok(), e.path()))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in files.into_iter().take(MAX_PRELOADED_FAVICONS) {
        let Some(host) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(img) = load_image_from_path(&path) {
            map.insert(host.to_ascii_lowercase(), img);
        }
    }
    map
}

fn preload_extension_icons(extensions: &[InstalledExtension]) -> HashMap<String, Arc<Image>> {
    let mut map = HashMap::new();
    for ext in extensions {
        if ext.folder_path.is_empty() {
            continue;
        }
        if let Some(rel) = ext.icon_rel_path.as_deref()
            && let Some(icon_path) = resolve_safe_rel_path(Path::new(&ext.folder_path), rel)
            && let Some(img) = load_image_from_path(&icon_path)
        {
            map.insert(ext.runtime_id.clone(), img);
        }
    }
    map
}

fn normalize_ext_folder_key(path: &Path) -> String {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = canon.to_string_lossy().into_owned();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    stripped
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn is_strict_subpath(path: &Path, root: &Path) -> bool {
    let Ok(path_canon) = std::fs::canonicalize(path) else {
        return false;
    };
    let Ok(root_canon) = std::fs::canonicalize(root) else {
        return false;
    };
    path_canon.starts_with(&root_canon) && path_canon != root_canon
}

mod autofill;
mod events;
mod external_apps;
mod extensions;
mod sync;
mod tabs;
mod update;
mod vpn;
pub use vpn::VpnStatus;
pub use update::UpdateStatus;

impl BrowserController {
    pub fn new(
        data: BrowserData,
        store_path: PathBuf,
        engine: Rc<dyn WebEngine>,
        adblock: Arc<RwLock<Arc<AdblockEngine>>>,
    ) -> Self {
        engine.update_site_permissions(data.site_permissions.clone());
        engine.set_spellcheck(data.spellcheck_enabled, data.spellcheck_languages.clone());
        arona_core::shortcuts::set_overrides(&data.shortcut_overrides);
        crate::game_mode::apply_cpu_limits(data.cpu_core_limit, data.cpu_usage_cap_pct);
        engine.set_efficiency_mode(data.efficiency_setting());
        engine.set_downloads_by_host(data.downloads_by_host);
        let favicon_cache_dir = store::favicon_cache_dir_for_state(&store_path);
        let favicons = HashMap::new();
        let extensions_dir = store::extensions_dir_for_state(&store_path);
        let extension_icons = HashMap::new();
        let userscript_runtime = arona_core::userscript::Runtime::new(&store_path);
        let password_vault_path = store::password_vault_path_for_state(&store_path);
        let password_vault = PasswordVault::default();
        let sync_config_path = SyncConfig::vault_path_for_state(&store_path);
        let sync_config = SyncConfig::default();
        let initial_settings_open = data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_settings_url(&t.url));
        let initial_downloads_open = data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_downloads_url(&t.url));
        let mru_tabs = data.active_tab_id().into_iter().collect();
        Self {
            data,
            store_path,
            engine,
            adblock,
            environment_ready: false,
            environment_error: None,
            recent_blocked: VecDeque::with_capacity(64),
            adblock_log: VecDeque::with_capacity(ADBLOCK_LOG_CAP),
            hover_link_url: None,
            active_drawer: None,
            settings_page_open: initial_settings_open,
            settings_section: SettingsSection::General,
            downloads_page_open: initial_downloads_open,
            downloads_filter: DownloadsFilter::All,
            password_vault,
            password_vault_path,
            revealed_password_ids: HashSet::new(),
            reauth_until: None,
            reauth_in_flight: false,
            adblock_pending_key: std::cell::Cell::new(0),
            adblock_base_loaded_key: std::cell::Cell::new(None),
            adblock_reload_tab: std::cell::Cell::new(None),
            startup_adblock: std::cell::RefCell::new(None),
            browser_profiles: Vec::new(),
            last_import_summary: None,
            download_done: None,
            pending_password_save: None,
            external_app_prompt: false,
            external_app_declined: None,
            page_blocked_declined: None,
            external_app_opened_at: None,
            global_hotkey: None,
            find_bar_open: false,
            sidebar_filter_open: false,
            sidebar_filter_focus_pending: false,
            find_query: String::new(),
            find_focus_pending: false,
            sidebar_rename: None,
            rename_focus_pending: false,
            fullscreen: false,
            fullscreen_request: None,
            new_tab_focus_pending: false,
            zap_mode_active: false,
            toast: None,
            toast_seq: 0,
            update_status: UpdateStatus::Idle,
            vpn: None,
            vpn_status: VpnStatus::Off,
            vpn_relays: Vec::new(),
            vpn_loading: false,
            vpn_has_login: arona_core::mullvad::load_login().is_some(),
            update_auto_checked: false,
            main_window_handle: None,
            main_hwnd: None,
            window_hosts: HashMap::new(),
            main_window_bounds: None,
            main_display_id: None,
            main_display_bounds: None,
            command_bar_window: None,
            command_bar_seq: 0,
            context_menu_window: None,
            context_menu_seq: 0,
            pending_page_context_menu_id: None,
            extension_cluster_window: None,
            extension_cluster_seq: 0,
            tab_switcher_window: None,
            tab_switcher_opening: false,
            tab_switcher_pending_delta: 0,
            zoom_badge_visible: false,
            zoom_badge_hovered: false,
            zoom_badge_seq: 0,
            site_info_window: None,
            mru_tabs,
            tab_blocked_counts: HashMap::new(),
            last_adblock_notify: None,
            tab_init_script_hashes: HashMap::new(),
            picker_armed: None,
            setup_tab: None,
            pending_sync_pairing: None,
            zap_armed: None,
            peek_sessions: HashMap::new(),
            inline_peek: None,
            inline_peek_seq: 0,
            inline_overlay: None,
            mobile_sidebar_open: false,
            mobile_menu_open: false,
            pip: None,
            pip_last_bounds: None,
            popout_last_bounds: None,
            favicons,
            favicon_cache_dir,
            extensions_dir,
            extension_icons,
            userscript_runtime,
            assets_prewarmed: false,
            discovered_browser_extensions: Vec::new(),
            pending_extension_installs: HashMap::new(),
            extension_status_msg: None,
            extension_install_busy: false,
            sync_config,
            sync_config_path,
            sync_status_msg: None,
            sync_busy: false,
            save_scheduled: false,
            state_writer: StateWriter::new(),
            dirty: false,
            recording_shortcut: None,
        }
    }

    /// Attaches the startup full-list ad-block build so `EnvironmentReady` awaits it before
    /// creating restored tab views.
    pub fn set_startup_adblock_build(
        &mut self,
        source_key: u64,
        handle: std::thread::JoinHandle<AdblockEngine>,
    ) {
        *self.startup_adblock.borrow_mut() = Some((source_key, handle));
    }

    /// Applies the startup background ad-block build if it has finished; never blocks.
    pub(crate) fn apply_startup_adblock_if_ready(&self) {
        let Ok(mut slot) = self.startup_adblock.try_borrow_mut() else {
            return;
        };
        let Some((key, handle)) = slot.take() else {
            return;
        };
        if !handle.is_finished() {
            *slot = Some((key, handle));
            return;
        }
        drop(slot);
        if let Ok(engine) = handle.join() {
            let current_key = self.adblock.read().source_key();
            if current_key == 0 || self.data.adblock_source_key() == key {
                let subs_key = adblock_subscriptions_key(&self.data);
                let has_lists = self.data.active_profile().adblock_enabled
                    || !has_enabled_adblock_subs(&self.data);
                let next = Arc::new(engine);
                *self.adblock.write() = Arc::clone(&next);
                self.engine.update_adblock(next);
                if self.data.adblock_source_key() == key && has_lists {
                    self.adblock_base_loaded_key.set(Some(subs_key));
                }
            }
        }
    }

    /// True while the first full-list ad-block build is still running: at startup, or later when
    /// ad blocking was off at startup and gets turned on (setting or profile switch). No page view
    /// may be created until it is false, so pages never load without the full filter lists.
    pub fn startup_adblock_pending(&self) -> bool {
        self.apply_startup_adblock_if_ready();
        if self.adblock_pending_key.get() != 0 && self.adblock_base_loaded_key.get().is_none() {
            return true;
        }
        self.startup_adblock
            .try_borrow()
            .map_or(true, |slot| slot.is_some())
    }

    /// Waits for the startup ad-block build off the UI thread (polling `is_finished`), then
    /// applies it and creates the visible views that were held back.
    pub(crate) fn wait_for_startup_adblock(&self, cx: &mut Context<Self>) {
        if !self.startup_adblock_pending() {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let done = this.update(cx, |c, cx| {
                    if c.startup_adblock_pending() {
                        return false;
                    }
                    c.ensure_visible_views_created();
                    cx.notify();
                    true
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Rebuilds only the lightweight adblock overlay (`enabled`, `block_popups`,
    /// `cosmetic_filtering`, `custom_rules`, `allowlist`) synchronously in `<1 ms`
    /// without re-reading or recompiling base filter lists.
    pub fn rebuild_adblock_overlay(&mut self, cx: &mut Context<Self>) {
        self.rebuild_adblock_overlay_inner(cx);
    }

    pub(crate) fn rebuild_adblock_overlay_inner(&self, cx: &mut Context<Self>) {
        self.apply_startup_adblock_if_ready();
        let key = self.data.adblock_source_key();
        let enabled = self.data.active_profile().adblock_enabled;
        let subs_key = adblock_subscriptions_key(&self.data);
        let base_ready = (!enabled
            || !has_enabled_adblock_subs(&self.data)
            || self.adblock_base_loaded_key.get() == Some(subs_key))
            && self.startup_adblock.borrow().is_none()
            && self.adblock_pending_key.get() == 0;

        let next_key = if base_ready { key } else { 0 };
        let next = {
            let current = self.adblock.read();
            let mut next = current
                .with_updated_overlay(
                    enabled,
                    self.data.adblock_extra.block_popups,
                    self.data.adblock_extra.cosmetic_filtering,
                    &self.data.adblock_rules,
                    &self.data.adblock_allowlist,
                )
                .with_source_key(next_key);
            let extra = &self.data.adblock_extra;
            next.set_levels(extra.level, &extra.site_levels);
            Arc::new(next)
        };
        *self.adblock.write() = Arc::clone(&next);
        self.engine.update_adblock(next);

        if !base_ready {
            self.sync_adblock_to_engine(cx);
        }
    }

    /// Clears the live adblock request log and legacy recent-blocked list.
    pub fn clear_adblock_log(&mut self, cx: &mut Context<Self>) {
        self.adblock_log.clear();
        self.recent_blocked.clear();
        cx.notify();
    }

    /// Adds `host` (or URL's host) to the site allowlist and updates the adblock overlay in `<1 ms`.
    pub fn allow_adblock_host(&mut self, host: &str, cx: &mut Context<Self>) {
        let Some(clean) = normalize_adblock_host(host) else {
            return;
        };
        let already = self.data.adblock_allowlist.iter().any(|h| {
            let hl = h.trim().to_ascii_lowercase();
            hl.strip_prefix("www.").unwrap_or(&hl) == clean
        });
        if !already {
            self.data.adblock_allowlist.push(clean.clone());
        }
        self.rebuild_adblock_overlay(cx);
        self.apply_boost_live_to_active_tab();
        self.apply_site_controls_to_open_tabs();
        self.mark_dirty(cx);
        self.show_toast(format!("Allowed {clean}"), cx);
        cx.notify();
    }

    /// Adds `||host^` to custom adblock rules and updates the adblock overlay in `<1 ms`.
    pub fn block_adblock_domain(&mut self, host: &str, cx: &mut Context<Self>) {
        let Some(clean) = normalize_adblock_host(host) else {
            return;
        };
        let rule = format!("||{clean}^");
        if !self.data.adblock_rules.iter().any(|r| r == &rule) {
            self.data.adblock_rules.push(rule);
        }
        self.rebuild_adblock_overlay(cx);
        self.apply_boost_live_to_active_tab();
        self.mark_dirty(cx);
        self.show_toast(format!("Blocked {clean}"), cx);
        cx.notify();
    }

    pub fn start_background_asset_prewarm(&mut self, cx: &mut Context<Self>) {
        if self.assets_prewarmed {
            return;
        }
        self.assets_prewarmed = true;
        let cache_dir = self.favicon_cache_dir.clone();
        let vault_path = self.password_vault_path.clone();
        let sync_path = self.sync_config_path.clone();
        let exts = self.data.extensions.clone();
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let vault = PasswordVault::load_or_default(&vault_path);
            let sync_cfg = SyncConfig::load_or_default(&sync_path);
            let favs = preload_favicons(&cache_dir);
            let ext_icons = preload_extension_icons(&exts);
            let _ = tx.send((vault, sync_cfg, favs, ext_icons));
        });
        cx.spawn(async move |this, cx| {
            if let Ok((vault, sync_cfg, favs, ext_icons)) = rx.recv_async().await {
                let _ = this.update(cx, |ctrl, cx| {
                    merge_unique_by_id(&mut ctrl.password_vault.entries, vault.entries, |e| e.id);
                    merge_unique_by_id(
                        &mut ctrl.password_vault.addresses,
                        vault.addresses,
                        |a| a.id,
                    );
                    merge_unique_by_id(&mut ctrl.password_vault.cards, vault.cards, |c| c.id);
                    if ctrl.sync_config.server_url.is_empty() && !ctrl.sync_config.is_configured() {
                        ctrl.sync_config = sync_cfg;
                    }
                    for (k, v) in favs {
                        ctrl.favicons.entry(k).or_insert(v);
                    }
                    for (k, v) in ext_icons {
                        ctrl.extension_icons.entry(k).or_insert(v);
                    }
                    if ctrl.sync_config.enabled && ctrl.sync_config.is_configured() {
                        ctrl.sync_now(cx);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Closes the in-window overlay (Android popups). Idempotent.
    pub fn dismiss_inline_overlay(&mut self, cx: &mut Context<Self>) {
        let Some(overlay) = self.inline_overlay.take() else {
            return;
        };
        if matches!(overlay, InlineOverlay::ContextMenu { .. }) {
            self.dismiss_pending_page_context_menu();
        }
        if matches!(overlay, InlineOverlay::TabSwitcher(_)) {
            self.tab_switcher_opening = false;
            self.tab_switcher_pending_delta = 0;
        }
        self.restore_active_tab_focus();
        cx.notify();
    }

    fn back_state(&self) -> BackState {
        BackState {
            fullscreen: self.fullscreen,
            inline_overlay: self.inline_overlay.is_some(),
            mobile_menu: self.mobile_menu_open,
            inline_peek: self.inline_peek.is_some(),
            find_bar: self.find_bar_open,
            drawer: self.active_drawer.is_some(),
            settings_page: self.settings_page_open,
            downloads_page: self.downloads_page_open,
            mobile_sidebar: self.mobile_sidebar_open,
            can_go_back: self.data.active_tab().is_some_and(|t| t.can_go_back),
        }
    }

    /// True when the Android hardware Back button has something in-app to dismiss or undo.
    pub fn can_handle_android_back(&self) -> bool {
        next_back_step(&self.back_state()).is_some()
    }

    /// Tells the platform shell whether to route Back here (else Android backgrounds the app).
    pub fn sync_android_back_enabled(&self) {
        crate::platform_back_enabled(self.can_handle_android_back());
    }

    /// Handles Android hardware Back; returns `false` when nothing was consumed.
    pub fn handle_android_back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(step) = next_back_step(&self.back_state()) else {
            return false;
        };
        let active = self.data.active_tab_id();
        match step {
            BackStep::ExitFullscreen => {
                if let Some(tid) = active {
                    self.engine.exit_fullscreen(tid);
                }
                self.fullscreen = false;
                cx.notify();
            }
            BackStep::DismissOverlay => self.dismiss_inline_overlay(cx),
            BackStep::CloseMobileMenu => self.set_mobile_menu_open(false, cx),
            BackStep::ClosePeek => self.close_inline_peek(cx),
            BackStep::CloseFind => {
                self.find_bar_open = false;
                if let Some(tid) = active {
                    self.engine.clear_find(tid);
                }
                cx.notify();
            }
            BackStep::CloseDrawer => {
                self.active_drawer = None;
                cx.notify();
            }
            BackStep::CloseSettings => self.close_settings_page(cx),
            BackStep::CloseDownloads => self.close_downloads_page(cx),
            BackStep::CollapseSidebar => self.set_mobile_sidebar_open(false, cx),
            BackStep::GoBack => {
                if let Some(tid) = active {
                    self.go_back(tid, cx);
                }
            }
        }
        self.sync_android_back_enabled();
        true
    }

    pub fn set_mobile_sidebar_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.mobile_sidebar_open != open {
            self.mobile_sidebar_open = open;
            cx.notify();
        }
    }

    pub fn toggle_mobile_sidebar(&mut self, cx: &mut Context<Self>) {
        self.set_mobile_sidebar_open(!self.mobile_sidebar_open, cx);
    }

    pub fn set_mobile_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.mobile_menu_open != open {
            self.mobile_menu_open = open;
            cx.notify();
        }
    }

    pub fn toggle_mobile_menu(&mut self, cx: &mut Context<Self>) {
        self.set_mobile_menu_open(!self.mobile_menu_open, cx);
    }

    /// Opens an in-window overlay: `build` runs inside the main window on a later tick (deferred
    /// so it never re-enters a window update that is already in progress).
    pub(super) fn show_inline_overlay(
        &mut self,
        cx: &mut Context<Self>,
        build: impl FnOnce(Entity<Self>, &mut Window, &mut App) -> InlineOverlay + 'static,
    ) {
        let Some(main_handle) = self.main_window_handle else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let _ = cx.update(|cx| {
                let Some(ctrl) = this.upgrade() else {
                    return;
                };
                let ctrl_for_build = ctrl.clone();
                let mut build = Some(build);
                let overlay = main_handle
                    .update(cx, |_, window, cx| {
                        build.take().map(|b| b(ctrl_for_build, window, cx))
                    })
                    .ok()
                    .flatten();
                if let Some(overlay) = overlay {
                    ctrl.update(cx, |ctrl, cx| {
                        ctrl.inline_overlay = Some(overlay);
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    pub fn show_toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_seq = self.toast_seq.wrapping_add(1);
        let seq = self.toast_seq;
        let mut msg: String = msg.into();
        if self.data.retard_mode {
            const GAGS: &[&str] = &[
                " (big brain move)",
                " - wow, so smart",
                " (Arona is proud of you)",
                " ...probably",
                " (no take-backs)",
            ];
            msg.push_str(GAGS[(seq % GAGS.len() as u64) as usize]);
        }
        self.toast = Some((msg, Instant::now()));
        cx.notify();

        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |ctrl, cx| {
                if ctrl.toast_seq == seq {
                    ctrl.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn save_if_dirty(&mut self) {
        if self.dirty {
            self.dirty = false;
            let path = self.store_path.clone();
            let snapshot = self.data.persisted();
            self.state_writer.enqueue(path, snapshot);
        }
    }

    pub fn force_save(&mut self) {
        self.dirty = false;
        let snapshot = self.data.persisted();
        self.state_writer
            .flush_sync(self.store_path.clone(), snapshot);
    }

    /// Queue a save on the writer thread (non-blocking); `force_save` is the synchronous exit path.
    pub fn save_now(&mut self) {
        self.dirty = true;
        self.save_if_dirty();
    }

    pub fn mark_dirty(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        if self.save_scheduled {
            return;
        }
        self.save_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(2))
                .await;
            let _ = this.update(cx, |ctrl, _| {
                ctrl.save_scheduled = false;
                ctrl.save_if_dirty();
            });
        })
        .detach();
    }

    pub fn set_active_space_theme(&mut self, theme: SpaceTheme, cx: &mut Context<Self>) {
        let is_preset = SpaceTheme::presets().iter().any(|p| p.name == theme.name);
        if let Some(sp) = self.data.active_space_mut() {
            sp.theme.replace_keeping_pins(theme.clone());
            if is_preset {
                // Let preset themes supply their own matching backdrop unless re-picked afterward.
                sp.theme.overrides.tile_bg = None;
            } else if theme.overrides.tile_bg.is_some() {
                sp.theme.overrides.tile_bg = theme.overrides.tile_bg;
            }
        }
        if theme.name == arona_core::model::CUSTOM_THEME_NAME {
            self.data.custom_theme = Some(theme.clone());
        }
        self.mark_dirty(cx);
        let label = self.data.theme_label(&theme.name);
        self.show_toast(format!("Space color saved: {label}"), cx);
    }

    /// Saves the active Space's colors (including Backdrop) as a named reusable custom theme.
    pub fn save_custom_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(cur) = self.data.active_space().map(|s| s.theme.clone()) else {
            return;
        };
        match self.data.save_custom_theme(name, &cur) {
            Ok(saved) => {
                if let Some(sp) = self.data.active_space_mut() {
                    sp.theme.name = saved.name.clone();
                }
                self.mark_dirty(cx);
                self.save_now();
                self.show_toast(format!("Saved theme: {}", saved.name), cx);
            }
            Err(msg) => self.show_toast(msg, cx),
        }
    }

    /// Removes a user-saved custom theme, keeping the active Space's current colors intact.
    pub fn delete_saved_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.data.delete_saved_theme(name) {
            return;
        }
        if let Some(sp) = self.data.active_space_mut() {
            if sp.theme.name == name {
                sp.theme.name = arona_core::model::CUSTOM_THEME_NAME.to_owned();
            }
        }
        self.mark_dirty(cx);
        self.save_now();
        self.show_toast(format!("Deleted theme: {name}"), cx);
    }

    /// Updates a single color slot on the active Space's theme without brightness clamping.
    pub fn set_active_space_color(
        &mut self,
        target: crate::color_picker::ColorTarget,
        rgb: u32,
        cx: &mut Context<Self>,
    ) {
        let clean_rgb = rgb & 0x00ff_ffff;
        if let Some(sp) = self.data.active_space_mut() {
            match target {
                crate::color_picker::ColorTarget::Sidebar => sp.theme.sidebar_bg = clean_rgb,
                crate::color_picker::ColorTarget::Frame => sp.theme.frame_bg = clean_rgb,
                crate::color_picker::ColorTarget::Surface => sp.theme.surface_bg = clean_rgb,
                crate::color_picker::ColorTarget::Accent => sp.theme.accent = clean_rgb,
                crate::color_picker::ColorTarget::Backdrop => sp.theme.overrides.tile_bg = Some(clean_rgb),
            }
            // Hand-picked colors become the custom theme; ready-made ones stay as they were.
            sp.theme.name = arona_core::model::CUSTOM_THEME_NAME.to_owned();
            // Keep Backdrop with the custom theme; leave other Space pins separate.
            self.data.custom_theme = Some(SpaceTheme {
                overrides: arona_core::appearance::ColorOverrides {
                    tile_bg: sp.theme.overrides.tile_bg,
                    ..Default::default()
                },
                ntp: Default::default(),
                ..sp.theme.clone()
            });
        }
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn favicon_for_url(&self, url: &str) -> Option<Arc<Image>> {
        let host = store::normalize_favicon_host(url)?;
        self.favicons.get(&host).cloned()
    }

    pub fn current_host(&self) -> Option<String> {
        self.data.active_tab().and_then(|t| extract_host(&t.url))
    }

    /// Fingerprint of all inputs read by `build_init_script_for_url(&url)`, so repeated
    /// same-host SPA `UrlChanged` events avoid rebuilding or re-sending an unchanged script.
    pub(super) fn init_script_source_key(&self, url: &str) -> u64 {
        use std::fmt::Write as _;
        use std::hash::{Hash, Hasher};

        struct HashWriter<'a>(&'a mut std::collections::hash_map::DefaultHasher);
        impl std::fmt::Write for HashWriter<'_> {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                self.0.write(s.as_bytes());
                Ok(())
            }
        }

        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut hw = HashWriter(&mut h);
        let host = extract_host(url).unwrap_or_default();
        host.hash(hw.0);
        self.data.hover_zoom_enabled.hash(hw.0);
        self.data.auto_peek_enabled.hash(hw.0);
        self.data.video_controls_enabled.hash(hw.0);
        if let Some(b) = self.data.boost_for_host(&host) {
            true.hash(hw.0);
            let _ = write!(hw, "{b:?}");
        } else {
            false.hash(hw.0);
        }
        let scripts = self.data.userscripts_for_host(&host);
        scripts.len().hash(hw.0);
        for s in scripts {
            let _ = write!(hw, "{s:?}");
        }
        if arona_core::site_controls::is_youtube_host(&host) {
            let yt_ad = self.data.active_profile().adblock_enabled
                && !arona_core::adblock::host_in_allowlist(&host, &self.data.adblock_allowlist)
                && self.data.adblock_extra.youtube_ad_blocking;
            yt_ad.hash(hw.0);
            let _ = write!(hw, "{:?}", self.data.youtube_control_panel);
        }
        if arona_core::site_controls::is_x_host(&host) {
            let _ = write!(hw, "{:?}", self.data.x_control_panel);
        }
        if arona_core::site_controls::is_reddit_host(&host) {
            let _ = write!(hw, "{:?}", self.data.reddit_control_panel);
        }
        if arona_core::site_controls::is_pixiv_host(&host) {
            let _ = write!(hw, "{:?}", self.data.pixiv_control_panel);
        }
        h.finish()
    }

    pub fn build_init_script_for_url(&self, url: &str) -> String {
        let host = extract_host(url).unwrap_or_default();
        let boost = self.data.boost_for_host(&host);
        // Adblock cosmetic CSS (#__arona_cosmetic_css), scriptlets, and procedural cosmetics
        // are injected once per document by the engine; passing "" avoids injecting and
        // re-parsing duplicate cosmetic CSS here on load start, load end, and UrlChanged.
        let scripts = self.data.userscripts_for_host(&host);
        let mut js = compile_init_script(
            &host,
            boost,
            "",
            &scripts,
            self.data.hover_zoom_enabled,
            self.data.auto_peek_enabled,
            self.data.video_controls_enabled,
        );
        if let Some(panel_js) = self.data.compile_site_controls_for_host(&host) {
            js.push('\n');
            js.push_str(&panel_js);
        }
        js
    }
}

fn has_folder_in_nodes(nodes: &[SidebarNode], target_id: FolderId) -> bool {
    for node in nodes {
        if let SidebarNode::Folder { id, children, .. } = node
            && (*id == target_id || has_folder_in_nodes(children, target_id))
        {
            return true;
        }
    }
    false
}

fn find_folder_children_mut(
    nodes: &mut [SidebarNode],
    target_id: FolderId,
) -> Option<&mut Vec<SidebarNode>> {
    for node in nodes {
        if let SidebarNode::Folder { id, children, .. } = node {
            if *id == target_id {
                return Some(children);
            }
            if let Some(found) = find_folder_children_mut(children, target_id) {
                return Some(found);
            }
        }
    }
    None
}

pub(crate) const ADBLOCK_LOG_CAP: usize = 120;

pub(crate) fn adblock_subscriptions_key(data: &BrowserData) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for s in &data.filter_subscriptions {
        (&s.url, s.enabled, s.cache_fingerprint()).hash(&mut h);
    }
    // The trackers-only engine is loaded with the lists.
    data.adblock_extra.uses_light().hash(&mut h);
    h.finish()
}

pub(crate) fn has_enabled_adblock_subs(data: &BrowserData) -> bool {
    data.filter_subscriptions.iter().any(|s| s.enabled)
}

fn normalize_adblock_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let extracted = if trimmed.contains("://") {
        extract_host(trimmed)?
    } else {
        trimmed.to_owned()
    };
    let lower = extracted.trim().to_ascii_lowercase();
    let clean = lower.strip_prefix("www.").unwrap_or(&lower).to_owned();
    if clean.is_empty() || clean.contains(char::is_whitespace) {
        return None;
    }
    Some(clean)
}

pub(super) use crate::theme_util::clamp_bounds_to_display;

#[cfg(test)]
mod settings_search_tests {
    use super::SettingsSection;

    #[test]
    fn settings_search_matches_labels_and_keywords() {
        assert!(SettingsSection::General.matches_search(""));
        assert!(SettingsSection::General.matches_search("hover ZOOM"));
        assert!(SettingsSection::Passwords.matches_search("autofill"));
        assert!(SettingsSection::Adblock.matches_search("ad blocker"));
        assert!(!SettingsSection::Sync.matches_search("youtube"));
        assert!(!SettingsSection::ALL.iter().any(|s| s.matches_search("request log")));
    }
}

#[cfg(test)]
mod android_back_tests {
    use super::*;

    #[test]
    fn nothing_to_do_is_unhandled() {
        assert_eq!(next_back_step(&BackState::default()), None);
    }

    #[test]
    fn priority_order_is_respected() {
        let mut s = BackState {
            fullscreen: true,
            inline_overlay: true,
            mobile_menu: true,
            inline_peek: true,
            find_bar: true,
            drawer: true,
            settings_page: true,
            downloads_page: true,
            mobile_sidebar: true,
            can_go_back: true,
        };
        let expected = [
            BackStep::ExitFullscreen,
            BackStep::DismissOverlay,
            BackStep::CloseMobileMenu,
            BackStep::ClosePeek,
            BackStep::CloseFind,
            BackStep::CloseDrawer,
            BackStep::CloseSettings,
            BackStep::CloseDownloads,
            BackStep::CollapseSidebar,
            BackStep::GoBack,
        ];
        for want in expected {
            assert_eq!(next_back_step(&s), Some(want));
            match next_back_step(&s).unwrap() {
                BackStep::ExitFullscreen => s.fullscreen = false,
                BackStep::DismissOverlay => s.inline_overlay = false,
                BackStep::CloseMobileMenu => s.mobile_menu = false,
                BackStep::ClosePeek => s.inline_peek = false,
                BackStep::CloseFind => s.find_bar = false,
                BackStep::CloseDrawer => s.drawer = false,
                BackStep::CloseSettings => s.settings_page = false,
                BackStep::CloseDownloads => s.downloads_page = false,
                BackStep::CollapseSidebar => s.mobile_sidebar = false,
                BackStep::GoBack => s.can_go_back = false,
            }
        }
        assert_eq!(next_back_step(&s), None);
    }

    #[test]
    fn history_alone_is_handled() {
        let s = BackState { can_go_back: true, ..Default::default() };
        assert_eq!(next_back_step(&s), Some(BackStep::GoBack));
    }
}
