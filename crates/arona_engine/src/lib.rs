//! Engine-agnostic web rendering abstraction (`WebEngine`) + platform backends.
//!
//! The live backend is CEF (`cef_backend`).

#[cfg(windows)]
pub mod cef_backend;

/// Opt-in GPU rasterization / zero-copy switches; read once when CEF builds its command line.
pub static GPU_BOOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// When true, CEF appends `--disable-lcd-text` to eliminate RGB subpixel color fringing on OLED panels.
pub static OLED_FONT_FIX: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

use std::sync::Arc;

use arona_core::model::PageAccess;
use arona_core::{AdblockEngine, TabId};

/// How much of each page other programs may read; see `cef_backend::accessibility`. Set before
/// CEF starts, changes need a restart.
static PAGE_ACCESS: std::sync::OnceLock<PageAccess> = std::sync::OnceLock::new();

pub fn set_page_access(access: PageAccess) {
    let _ = PAGE_ACCESS.set(access);
}

pub(crate) fn page_access() -> PageAccess {
    PAGE_ACCESS.get().copied().unwrap_or_default()
}

/// Native parent window handle passed by GPUI (`HasWindowHandle`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParentWindowHandle {
    Win32(isize),
    /// `ANativeWindow*` of the GPUI surface; the System WebView layers over the activity itself.
    Android(isize),
}

/// Physical pixel rectangle relative to the parent window's client area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WebRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Keyboard shortcuts intercepted from the embedded web view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutKey {
    CommandBar,
    EditUrl,
    ToggleSidebar,
    FilterSidebarTabs,
    MoveTabUp,
    MoveTabDown,
    JumpToAudioTab,
    ToggleTopBar,
    ToggleSingleCollapsed,
    ToggleMultipleCollapsed,
    CycleToolbarLayout,
    NewWindow,
    CloseTab,
    DuplicateTab,
    ReopenClosedTab,
    CopyUrl,
    FindInPage,
    CaptureScreenshot,
    ToggleSplitView,
    OpenMiniWindow,
    ExpandPeek,
    ToggleBoostStudio,
    ToggleReaderMode,
    OpenDownloads,
    OpenSettings,
    TogglePictureInPicture,
    Reload,
    DevTools,
    GoBack,
    GoForward,
    PrevSpace,
    NextSpace,
    SwitchFavorite(u8),
    PrevTab,
    NextTab,
    AutofillPassword,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Print,
    ToggleFullscreen,
    OpenHistory,
    ResetAppearance,
    Escape,
}

impl ShortcutKey {
    /// Maps an `arona_core::shortcuts::BINDINGS` id to its shortcut.
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "command_bar" => Self::CommandBar,
            "edit_url" => Self::EditUrl,
            "toggle_sidebar" => Self::ToggleSidebar,
            "filter_sidebar_tabs" => Self::FilterSidebarTabs,
            "move_tab_up" => Self::MoveTabUp,
            "move_tab_down" => Self::MoveTabDown,
            "jump_to_audio_tab" => Self::JumpToAudioTab,
            "toggle_top_bar" => Self::ToggleTopBar,
            "toggle_single_collapsed" => Self::ToggleSingleCollapsed,
            "toggle_multiple_collapsed" => Self::ToggleMultipleCollapsed,
            "cycle_toolbar_layout" => Self::CycleToolbarLayout,
            "new_window" => Self::NewWindow,
            "close_tab" => Self::CloseTab,
            "duplicate_tab" => Self::DuplicateTab,
            "reopen_closed_tab" => Self::ReopenClosedTab,
            "copy_url" => Self::CopyUrl,
            "find_in_page" => Self::FindInPage,
            "capture_screenshot" => Self::CaptureScreenshot,
            "toggle_split_view" => Self::ToggleSplitView,
            "open_little_arc" => Self::OpenMiniWindow,
            "expand_peek" => Self::ExpandPeek,
            "toggle_boost_studio" => Self::ToggleBoostStudio,
            "toggle_reader_mode" => Self::ToggleReaderMode,
            "open_downloads" => Self::OpenDownloads,
            "open_settings" => Self::OpenSettings,
            "toggle_pip" => Self::TogglePictureInPicture,
            "reload" => Self::Reload,
            "devtools" => Self::DevTools,
            "go_back" => Self::GoBack,
            "go_forward" => Self::GoForward,
            "prev_space" => Self::PrevSpace,
            "next_space" => Self::NextSpace,
            "prev_tab" => Self::PrevTab,
            "next_tab" => Self::NextTab,
            "autofill_password" => Self::AutofillPassword,
            "zoom_in" => Self::ZoomIn,
            "zoom_out" => Self::ZoomOut,
            "zoom_reset" => Self::ZoomReset,
            "print" => Self::Print,
            "toggle_fullscreen" => Self::ToggleFullscreen,
            "open_history" => Self::OpenHistory,
            "reset_appearance" => Self::ResetAppearance,
            other => {
                let n: u8 = other.strip_prefix("switch_favorite_")?.parse().ok()?;
                Self::SwitchFavorite(n.checked_sub(1).filter(|i| *i < 9)?)
            }
        })
    }

    /// Resolves a canonical chord (`Ctrl+Shift+T`) using the user's overrides; Escape is fixed.
    pub fn from_chord(chord: &str) -> Option<Self> {
        if chord == "Escape" {
            return Some(Self::Escape);
        }
        Self::from_id(arona_core::shortcuts::lookup(chord)?)
    }

    /// Shortcuts that open GPUI text input and need keyboard focus moved off the web view.
    pub fn needs_parent_focus(self) -> bool {
        matches!(
            self,
            Self::CommandBar
                | Self::EditUrl
                | Self::FilterSidebarTabs
                | Self::ToggleTopBar
                | Self::FindInPage
                | Self::ToggleBoostStudio
                | Self::OpenDownloads
                | Self::OpenHistory
                | Self::OpenSettings
        )
    }
}

/// Snapshot of a browser extension reported by the underlying WebView profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeBrowserExtension {
    pub id: String,
    pub name: String,
    pub is_enabled: bool,
    pub folder_path: Option<String>,
}

/// Standard Chromium / CEF context-menu command IDs (`cef_menu_id_t`) exposed for UI dispatch.
pub mod page_menu_cmd {
    pub const BACK: i32 = 100;
    pub const FORWARD: i32 = 101;
    pub const RELOAD: i32 = 102;
    pub const RELOAD_NOCACHE: i32 = 103;
    pub const STOPLOAD: i32 = 104;
    pub const UNDO: i32 = 110;
    pub const REDO: i32 = 111;
    pub const CUT: i32 = 112;
    pub const COPY: i32 = 113;
    pub const PASTE: i32 = 114;
    pub const PASTE_MATCH_STYLE: i32 = 115;
    pub const DELETE: i32 = 116;
    pub const SELECT_ALL: i32 = 117;
    pub const FIND: i32 = 130;
    pub const PRINT: i32 = 131;
    pub const VIEW_SOURCE: i32 = 132;
    /// `MENU_ID_SPELLCHECK_SUGGESTION_0`; suggestions 0..=4 use consecutive ids.
    pub const SPELLCHECK_SUGGESTION_0: i32 = 200;
    pub const ADD_TO_DICTIONARY: i32 = 206;
}

/// Context captured from a right-click inside a web page for native/GPUI context menus.
#[derive(Debug, Clone)]
pub struct PageContextMenuInfo {
    pub request_id: u64,
    pub tab_id: TabId,
    pub client_x_px: i32,
    pub client_y_px: i32,
    pub browser_x: i32,
    pub browser_y: i32,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub link_url: String,
    pub image_url: String,
    pub page_url: String,
    pub selection_text: String,
    pub is_editable: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub can_cut: bool,
    pub can_copy: bool,
    pub can_paste: bool,
    pub can_delete: bool,
    pub can_select_all: bool,
    /// Misspelled word under the cursor (empty when none) and up to 5 dictionary suggestions.
    pub misspelled_word: String,
    pub spelling_suggestions: Vec<String>,
}

/// Answers from the first-time setup page (`setup_done` bridge message). Search engine and
/// theme are preset labels/names; unknown values are ignored.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct SetupChoices {
    pub retard_mode: bool,
    pub search_engine: String,
    pub search_suggestions: bool,
    pub theme: String,
    pub adblock: bool,
    pub cosmetic_filtering: bool,
    pub block_popups: bool,
    pub youtube_ad_blocking: bool,
    pub auto_pip: bool,
    pub spellcheck: bool,
    pub open_import: bool,
    pub app_icon: String,
}

/// Action to take after fetching a page image as PNG bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageImageAction {
    SaveAsPng,
    CopyToClipboard,
}

/// Asynchronous events emitted from the web rendering backend to the UI controller.
#[derive(Debug, Clone)]
pub enum WebEvent {
    EnvironmentReady,
    EnvironmentError(String),
    ViewReady {
        tab_id: TabId,
    },
    ViewFocused {
        tab_id: TabId,
    },
    StatusMessage {
        tab_id: TabId,
        text: String,
    },
    NavigationStarting {
        tab_id: TabId,
        url: String,
    },
    NavigationCompleted {
        tab_id: TabId,
        success: bool,
    },
    UrlChanged {
        tab_id: TabId,
        url: String,
    },
    TitleChanged {
        tab_id: TabId,
        title: String,
    },
    FaviconChanged {
        tab_id: TabId,
        favicon_url: String,
        png_bytes: Option<Vec<u8>>,
    },
    HistoryChanged {
        tab_id: TabId,
        can_go_back: bool,
        can_go_forward: bool,
    },
    SessionHistoryUpdated {
        tab_id: TabId,
        entries: Vec<arona_core::TabHistoryEntry>,
        current_index: usize,
    },
    MediaState {
        tab_id: TabId,
        title: String,
        playing: bool,
    },
    AutofillProbe {
        tab_id: TabId,
    },
    AutofillRequested {
        tab_id: TabId,
        entry_id: String,
        /// The input it was asked from, clipped to the page. None when it isn't on screen.
        field: Option<WebRect>,
    },
    AutofillResult {
        tab_id: TabId,
        filled_username: bool,
        filled_password: bool,
    },
    LoginSubmitted {
        tab_id: TabId,
        username: String,
        password: String,
    },
    NewWindowRequested {
        tab_id: TabId,
        url: String,
        activate: bool,
    },
    /// A page wants to open a desktop app through its link (`discord://`, `mailto:`). The
    /// navigation itself was cancelled.
    ExternalAppRequested {
        tab_id: TabId,
        url: String,
        /// Site that asked.
        host: String,
        user_gesture: bool,
    },
    /// A navigation was cancelled because a filter list blocks the whole page (scams, malware).
    PageBlocked {
        tab_id: TabId,
        url: String,
    },
    PageContextMenuRequested(PageContextMenuInfo),
    PeekRequested {
        tab_id: TabId,
        url: String,
        /// True when the page's Auto Peek (not Shift+Click) requested it.
        auto: bool,
    },
    /// The first-time setup page finished (only honoured from the controller's setup tab).
    SetupFinished {
        tab_id: TabId,
        choices: SetupChoices,
    },
    ElementZapped {
        tab_id: TabId,
        selector: String,
        nonce: String,
    },
    ZapModeExited {
        tab_id: TabId,
    },
    AdBlocked {
        tab_id: TabId,
        url: String,
        host: String,
    },
    /// User created a cosmetic filter rule via the built-in Element Picker overlay.
    AdblockFilterPicked {
        tab_id: TabId,
        rule: String,
        nonce: String,
    },
    DownloadStarted {
        tab_id: TabId,
        cef_id: Option<u32>,
        filename: String,
        url: String,
        save_path: String,
    },
    DownloadUpdated {
        cef_id: u32,
        filename: String,
        url: String,
        save_path: String,
        received_bytes: u64,
        total_bytes: u64,
        speed_bps: u64,
        is_in_progress: bool,
        is_complete: bool,
        is_canceled: bool,
        is_interrupted: bool,
        is_paused: bool,
    },
    /// The page entered or left HTML fullscreen (e.g. a video player).
    FullscreenModeChanged {
        tab_id: TabId,
        fullscreen: bool,
    },
    AcceleratorKey {
        tab_id: TabId,
        key: ShortcutKey,
    },
    ExtensionsSynced {
        profile_name: String,
        extensions: Vec<RuntimeBrowserExtension>,
    },
    ExtensionAdded {
        profile_name: String,
        folder_path: String,
        extension: RuntimeBrowserExtension,
    },
    ExtensionToggled {
        profile_name: String,
        extension_id: String,
        enabled: bool,
    },
    ExtensionRemoved {
        profile_name: String,
        extension_id: String,
    },
    /// Result of changing an extension's "Allow user scripts" permission.
    ExtensionUserScripts {
        profile_name: String,
        extension_id: String,
        allowed: bool,
        error: Option<String>,
    },
    ExtensionError {
        profile_name: String,
        message: String,
    },
    InstallStoreExtensionRequested {
        tab_id: TabId,
        url: String,
    },
    /// The detached Picture-in-Picture script found no `<video>` to float.
    PipNoVideo {
        tab_id: TabId,
    },
    /// Video intrinsic dimensions reported by the Picture-in-Picture script so the PiP window
    /// can size itself to match the video's aspect ratio.
    PipVideoSize {
        tab_id: TabId,
        width: u32,
        height: u32,
    },
    /// Message from the Boost Studio userscript runtime (`GM_*` calls and page boot).
    Userscript {
        tab_id: TabId,
        url: String,
        token: String,
        op: String,
        data: String,
    },
    PageImageFetched {
        tab_id: TabId,
        url: String,
        action: PageImageAction,
        png_bytes: Option<Vec<u8>>,
    },
}

/// Configuration used when creating a new web rendering view for a tab or popup.
#[derive(Debug, Clone)]
pub struct WebViewConfig {
    pub tab_id: TabId,
    pub profile_name: String,
    pub incognito: bool,
    pub initial_url: String,
    pub bg_rgb: u32,
    pub init_script: String,
}

/// Engine-agnostic interface between the UI (`arona_ui`) and the underlying Chromium runtime.
pub trait WebEngine {
    fn backend_name(&self) -> &'static str;
    fn event_receiver(&self) -> flume::Receiver<WebEvent>;
    fn is_environment_ready(&self) -> bool;
    /// Triggers deferred runtime initialization (no-op when already initialized or in flight).
    fn start_initialize(&self) {}

    fn create_view(&self, parent: ParentWindowHandle, config: WebViewConfig) -> Result<(), String>;
    fn navigate(&self, tab_id: TabId, url: &str);
    /// Lets a page through that a filter list blocks as a whole, until Arona closes.
    fn allow_page(&self, _url: &str) {}
    fn go_back(&self, tab_id: TabId);
    fn go_forward(&self, tab_id: TabId);
    fn can_go_back(&self, _tab_id: TabId) -> bool {
        false
    }
    fn can_go_forward(&self, _tab_id: TabId) -> bool {
        false
    }
    fn reload(&self, tab_id: TabId);

    fn set_bounds(&self, tab_id: TabId, rect: WebRect, visible: bool);
    fn focus_view(&self, tab_id: TabId);
    fn toggle_maximize(&self, parent: ParentWindowHandle);
    fn is_parent_minimized(&self, _parent: ParentWindowHandle) -> bool {
        false
    }
    fn set_window_hidden(&self, _hidden: bool) {}
    fn reparent_view(&self, _tab_id: TabId, _new_parent: ParentWindowHandle) {}
    fn set_window_hidden_for(&self, _parent: ParentWindowHandle, _hidden: bool) {}
    fn update_site_permissions(
        &self,
        _rules: std::collections::HashMap<
            String,
            std::collections::HashMap<arona_core::SitePermissionKind, arona_core::PermissionDecision>,
        >,
    ) {
    }
    fn clear_site_cookies(&self, _host: &str) {}
    fn capture_view_png(
        &self,
        _tab_id: TabId,
        _dest_path: &std::path::Path,
    ) -> Result<std::path::PathBuf, String> {
        Err("Screenshot capture not supported on this backend".into())
    }
    fn hot_inject_extension(&self, _profile_name: &str, _extension_id: &str) {}
    fn set_background_power_mode(&self, _background: bool) {}
    /// Windows Efficiency mode for Arona and its child processes: `Some(true)` on, `Some(false)` off
    /// (explicit opt-out), `None` leaves it to Windows.
    fn set_efficiency_mode(&self, _mode: Option<bool>) {}
    /// Game mode: Arona yields CPU and GPU time while a game is on screen.
    fn set_game_running(&self, _running: bool) {}
    /// True once if a screen reader was started after Arona, which it can't read whole pages with.
    fn screen_reader_came_late(&self) -> bool {
        false
    }
    fn cancel_download(&self, _cef_id: u32) {}
    fn pause_download(&self, _cef_id: u32) {}
    fn resume_download(&self, _cef_id: u32) {}
    fn print_page(&self, _tab_id: TabId) {}
    fn exit_fullscreen(&self, _tab_id: TabId) {}
    fn run_page_context_menu_command(&self, _request_id: u64, _command_id: i32) {}
    fn dismiss_page_context_menu(&self, _request_id: u64) {}
    fn inspect_element_at(&self, _tab_id: TabId, _x: i32, _y: i32) {}
    fn start_download_url(&self, _tab_id: TabId, _url: &str) {}
    fn fetch_page_image_png(&self, _tab_id: TabId, _url: &str, _action: PageImageAction) {}
    fn set_downloads_by_host(&self, _enabled: bool) {}
    /// Applies spell-check prefs (`enabled`, dictionary codes like `en-US`) to every profile.
    fn set_spellcheck(&self, _enabled: bool, _languages: Vec<String>) {}

    /// Sets Chromium's per-extension "Allow user scripts" permission. The outcome arrives as
    /// [`WebEvent::ExtensionUserScripts`].
    fn set_extension_user_scripts(&self, _profile: &str, _extension_id: &str, _allowed: bool) {}
    /// Switches a tab between the mobile and desktop user agent / viewport (Android only).
    fn set_desktop_mode(&self, _tab_id: TabId, _enabled: bool) {}
    /// Toggles remote WebView debugging (Android only).
    fn set_webview_debugging(&self, _enabled: bool) {}
    /// PNG bytes of the tab's current view, if the backend can capture one.
    fn capture_view_png_bytes(&self, _tab_id: TabId) -> Option<Vec<u8>> {
        None
    }

    fn set_muted(&self, tab_id: TabId, muted: bool);
    fn set_zoom(&self, tab_id: TabId, factor: f64);
    fn execute_script(&self, tab_id: TabId, js: &str);
    fn update_init_script(&self, tab_id: TabId, js: &str);
    fn open_devtools(&self, tab_id: TabId);

    fn find_in_page(&self, tab_id: TabId, query: &str, forward: bool);
    fn clear_find(&self, tab_id: TabId);

    fn close_view(&self, tab_id: TabId);
    fn update_adblock(&self, engine: Arc<AdblockEngine>);
    fn has_view(&self, tab_id: TabId) -> bool;
    fn is_view_live(&self, tab_id: TabId) -> bool;

    fn list_extensions(&self, profile_name: &str);
    fn add_extension(&self, profile_name: &str, folder_path: &str);
    fn set_extension_enabled(&self, profile_name: &str, extension_id: &str, enabled: bool);
    fn remove_extension(&self, profile_name: &str, extension_id: &str);
    fn is_extension_loaded_in_runtime(&self, _profile_name: &str, _extension_id: &str) -> bool {
        true
    }
}
