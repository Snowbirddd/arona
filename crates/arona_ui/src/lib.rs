//! GPUI-based browser interface and spring-motion compositor.

pub use gpui;

pub mod backdrop;
pub mod browser_window;
pub mod color_picker;
pub mod command_bar;
pub mod content_frame;
pub mod context_menu;
pub mod downloads_page;
pub mod drawer;
pub mod easels_page;
pub mod history_page;
pub mod extension_cluster;
pub mod game_mode;
pub mod new_tab_page;
pub mod peek_window;
pub mod pip_window;
pub mod popup_frame;
pub mod settings_page;
pub mod sidebar;
pub mod site_info_popover;
pub mod state;
pub mod tab_switcher;
pub mod text_field;
pub mod theme_util;

pub use browser_window::BrowserWindow;
pub use state::{BrowserController, SharedBrowser, hwnd_from_window};
