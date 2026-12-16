//! GPUI-based browser interface and spring-motion compositor.

pub use gpui;

pub use arona_pages::{
    ActivePage, PagesView, downloads_page, easels_page, history_page, new_tab_page, settings_page,
};
pub use arona_state::{
    command_bar, context_menu, extension_cluster, peek_window, pip_window, site_info_popover,
    state, tab_switcher,
};
pub use arona_ui_kit::{
    backdrop, color_picker, file_dialog, game_mode, popup_frame, text_field, theme_util,
};

pub mod browser_window;
pub mod content_frame;
pub mod drawer;
pub mod inline_peek;
pub mod overlays;
pub mod sidebar;
pub mod system_usage;

pub use browser_window::BrowserWindow;
pub use state::{BrowserController, SharedBrowser, hwnd_from_window};

#[cfg(test)]
mod token_integration_tests {
    #[test]
    fn default_tokens_match_shell_constants() {
        let data = arona_core::BrowserData::default_workspace();
        let t = arona_core::appearance::resolve(&data, data.active_space_id);
        use crate::site_info_popover::{AMBER, EMERALD, ROSE};
        assert_eq!((t.success, t.warning, t.danger), (EMERALD, AMBER, ROSE));
        assert_eq!(crate::content_frame::top_chrome_h(), crate::content_frame::TOP_CHROME_HEIGHT);
        assert_eq!(t.frame_pad, crate::content_frame::bezel_pad());
    }
}
