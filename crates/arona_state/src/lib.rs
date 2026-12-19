//! Browser controller state, tab/event/extension/sync/autofill logic, and floating popups.

use std::sync::OnceLock;

use arona_core::{DownloadEntry, DownloadStatus};
use gpui::{App, Entity, WindowOptions};

pub use arona_ui_kit::{
    PAGE_AREA, PageArea, backdrop, color_picker, file_dialog, game_mode, hwnd_from_window,
    popup_frame, resolve_app_icon_path, text_field, theme_util,
};

pub mod command_bar;
pub mod context_menu;
pub mod extension_cluster;
pub mod peek_window;
pub mod pip_window;
pub mod site_info_popover;
pub mod state;
pub mod tab_switcher;

pub use state::{BrowserController, InlineOverlay, SharedBrowser, UpdateStatus, VpnStatus};

/// Filter category in the left rail of `arona://downloads`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DownloadsFilter {
    #[default]
    All,
    Active,
    Completed,
    Failed,
}

impl DownloadsFilter {
    pub const ALL: &'static [Self] = &[Self::All, Self::Active, Self::Completed, Self::Failed];

    pub const fn icon(self) -> theme_util::Icon {
        match self {
            Self::All => theme_util::Icon::Download,
            Self::Active => theme_util::Icon::Spinner,
            Self::Completed => theme_util::Icon::Check,
            Self::Failed => theme_util::Icon::Close,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All Downloads",
            Self::Active => "In Progress",
            Self::Completed => "Completed",
            Self::Failed => "Canceled & Failed",
        }
    }

    pub fn matches(self, entry: &DownloadEntry) -> bool {
        match self {
            Self::All => true,
            Self::Active => entry.status == DownloadStatus::InProgress,
            Self::Completed => entry.status == DownloadStatus::Completed,
            Self::Failed => {
                entry.status == DownloadStatus::Canceled
                    || entry.status == DownloadStatus::Interrupted
            }
        }
    }
}

type BrowserWindowOpener = fn(Entity<BrowserController>, WindowOptions, &mut App);
static BROWSER_WINDOW_OPENER: OnceLock<BrowserWindowOpener> = OnceLock::new();

/// Registers the shell's `BrowserWindow` opener so `BrowserController::open_new_window` can spawn
/// additional top-level browser windows without `arona_state` depending on `arona_ui`.
pub fn register_browser_window_opener(opener: BrowserWindowOpener) {
    let _ = BROWSER_WINDOW_OPENER.set(opener);
}

/// Declares a `OnceLock` platform hook: `register_$name` (called once by the platform shell,
/// e.g. `gpui_android`) and `$name` (called by `arona_state`; a no-op/`false` when unregistered).
macro_rules! platform_hook {
    ($name:ident, $register:ident, ($($arg:ident: $ty:ty),*), $hook:ident) => {
        static $hook: OnceLock<fn($($ty),*)> = OnceLock::new();

        pub fn $register(f: fn($($ty),*)) {
            let _ = $hook.set(f);
        }

        /// Returns `false` when the platform shell registered no such hook.
        pub fn $name($($arg: $ty),*) -> bool {
            $hook.get().map(|f| f($($arg),*)).is_some()
        }
    };
}

// Android-only conveniences are routed through hooks so `arona_state` never depends on
// `gpui_android`; every hook is unregistered (and a no-op) on desktop.
platform_hook!(platform_share, register_platform_share, (title: &str, url: &str), PLATFORM_SHARE);
platform_hook!(platform_open_downloads, register_platform_open_downloads, (), PLATFORM_OPEN_DOWNLOADS);
platform_hook!(platform_back_enabled, register_platform_back_enabled, (enabled: bool), PLATFORM_BACK_ENABLED);
platform_hook!(platform_move_to_background, register_platform_move_to_background, (), PLATFORM_MOVE_TO_BACKGROUND);

type PlatformReauth = fn(&str, &str, Box<dyn FnOnce(bool) + Send>);
static PLATFORM_REAUTH: OnceLock<PlatformReauth> = OnceLock::new();

/// Registers the biometric / device-credential prompt: `(title, reason, on_result)`.
pub fn register_platform_reauth(f: PlatformReauth) {
    let _ = PLATFORM_REAUTH.set(f);
}

/// Runs the registered reauth prompt; hands `on_result` back as `Err` when none is registered.
#[cfg_attr(windows, allow(dead_code))] // only the non-Windows `with_reauth` path calls it
pub(crate) fn platform_reauth(
    title: &str,
    reason: &str,
    on_result: Box<dyn FnOnce(bool) + Send>,
) -> Result<(), Box<dyn FnOnce(bool) + Send>> {
    match PLATFORM_REAUTH.get() {
        Some(f) => {
            f(title, reason, on_result);
            Ok(())
        }
        None => Err(on_result),
    }
}

pub(crate) fn open_registered_browser_window(
    ctrl: Entity<BrowserController>,
    options: WindowOptions,
    cx: &mut App,
) {
    if let Some(opener) = BROWSER_WINDOW_OPENER.get() {
        opener(ctrl, options, cx);
    } else {
        tracing::error!("BrowserWindow opener not registered before open_new_window");
    }
}
