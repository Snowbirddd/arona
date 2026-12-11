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

pub use state::{BrowserController, SharedBrowser, UpdateStatus};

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
