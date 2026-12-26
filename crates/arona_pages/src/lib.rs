//! Internal full-viewport pages (`arona://settings`, `downloads`, `history`, `easels`, `newtab`).

use arona_core::appearance::active_theme;
use arona_core::{EaselCardKind, EaselId, SpaceTheme};
use arona_motion::ColorRgba;
use gpui::{Context, Entity, IntoElement, Render, Subscription, Window, div, prelude::*};

pub use arona_state::{
    BrowserController, DownloadsFilter, SharedBrowser, command_bar, context_menu,
    extension_cluster, peek_window, pip_window, site_info_popover, state, tab_switcher,
};
pub use arona_ui_kit::{
    backdrop, color_picker, file_dialog, game_mode, popup_frame, text_field, theme_util,
};

pub mod downloads_page;
pub mod easels_page;
pub mod history_page;
mod hold;
pub mod new_tab_page;
pub mod settings_page;

use crate::color_picker::{ColorTarget, format_hex_color, parse_hex_color, rgb_to_hsv};
use crate::downloads_page::DownloadsInputs;
use crate::easels_page::EaselsInputs;
use crate::history_page::HistoryInputs;
use crate::settings_page::SettingsInputs;
use crate::text_field::{TextField, TextFieldEvent};

/// Narrow (phone-portrait) viewport: pages collapse side rails into top strips.
pub(crate) fn is_compact(window: &Window) -> bool {
    f32::from(window.viewport_size().width) < 720.0
}

/// Touch-first UI: bigger hitboxes on Android or after the last touch input.
pub(crate) fn touch_ui(window: &Window) -> bool {
    cfg!(target_os = "android") || window.last_input_was_touch()
}

/// "this computer" on desktop, "this device" on Android, for user-facing copy.
pub(crate) const THIS_DEVICE: &str = if cfg!(target_os = "android") {
    "this device"
} else {
    "this computer"
};

/// Applies the active theme to a page text field drawn on `bg`.
pub(crate) fn sync_field_colors(
    field: &Entity<TextField>,
    bg: u32,
    controller: &Entity<BrowserController>,
    cx: &mut Context<PagesView>,
) {
    let theme = active_theme(&controller.read(cx).data);
    field.update(cx, |input, cx| {
        input.set_colors(
            bg,
            theme.border,
            theme.accent,
            theme_util::ink(0xF5F6FA, false),
            theme_util::ink(0x8A8F9E, true),
            cx,
        );
    });
}

/// Which internal full-viewport page `PagesView` is currently displaying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePage {
    Settings,
    Downloads,
    History,
    Easels,
    NewTab,
}

/// Dedicated GPUI view hosting all internal `arona://*` pages and their text inputs.
pub struct PagesView {
    pub controller: Entity<BrowserController>,
    pub new_tab_input: Entity<TextField>,
    pub color_picker_target: ColorTarget,
    pub color_picker_hsv: (f32, f32, f32),
    pub color_hex_input: Entity<TextField>,
    pub settings_inputs: Option<SettingsInputs>,
    pub downloads_inputs: Option<DownloadsInputs>,
    pub easels_inputs: Option<EaselsInputs>,
    pub history_inputs: Option<HistoryInputs>,
    pub selected_easel_id: Option<EaselId>,
    pub easel_draft_kind: EaselCardKind,
    pub new_profile_incognito: bool,
    pub active_page: ActivePage,
    pub frame_bg: ColorRgba,
    pub accent: ColorRgba,
    hold: Option<hold::Hold>,
    hold_seq: u64,
    _subscriptions: Vec<Subscription>,
}

impl PagesView {
    pub fn new(
        controller: Entity<BrowserController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (raw, theme) = {
            let ctrl = controller.read(cx);
            let raw = ctrl
                .data
                .active_space()
                .map_or_else(|| SpaceTheme::presets()[0].clone(), |s| s.theme.clone());
            let theme = active_theme(&ctrl.data);
            (raw, theme)
        };

        let new_tab_input = cx.new(|cx| {
            TextField::new("Search or enter URL...", false, window, cx)
                .borderless()
                .with_colors(
                    theme.surface_bg,
                    theme.border,
                    theme.accent,
                    theme.text_primary,
                    theme.text_muted,
                )
        });

        let sub_new_tab = cx.subscribe_in(&new_tab_input, window, |this, tf, ev, window, cx| {
            if let TextFieldEvent::Submit(raw) = ev {
                let query = raw.trim().to_owned();
                if !query.is_empty() {
                    this.controller
                        .update(cx, |c, cx| c.navigate_active_tab(query, cx));
                    tf.update(cx, |tf, cx| tf.set_text("", window, cx));
                }
            }
        });

        let color_hex_input = cx.new(|cx| {
            let mut tf = TextField::new("#000000", false, window, cx).with_colors(
                theme.frame_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
            );
            tf.set_text(format_hex_color(raw.sidebar_bg), window, cx);
            tf
        });

        let sub_color_hex = cx.subscribe_in(&color_hex_input, window, |this, _, ev, _window, cx| {
            let raw = match ev {
                TextFieldEvent::Changed(s) | TextFieldEvent::Submit(s) => s,
                _ => return,
            };
            if let Some(rgb) = parse_hex_color(raw) {
                let target = this.color_picker_target;
                this.color_picker_hsv = rgb_to_hsv(rgb);
                this.controller
                    .update(cx, |c, cx| c.set_active_space_color(target, rgb, cx));
            }
        });

        let sub_ctrl = cx.observe(&controller, |this, ctrl, cx| {
            // Downloads page just opened: drop the cached file-exists checks so they re-stat.
            let open = ctrl.read(cx).downloads_page_open;
            if let Some(dl) = this.downloads_inputs.as_mut() {
                if open && !dl.was_open {
                    dl.file_exists.clear();
                    dl.file_exists_checked_at = std::time::Instant::now();
                }
                dl.was_open = open;
            }
            cx.notify()
        });

        Self {
            controller,
            new_tab_input,
            color_picker_target: ColorTarget::Sidebar,
            color_picker_hsv: rgb_to_hsv(raw.sidebar_bg),
            color_hex_input,
            settings_inputs: None,
            downloads_inputs: None,
            easels_inputs: None,
            history_inputs: None,
            selected_easel_id: None,
            easel_draft_kind: EaselCardKind::Text,
            new_profile_incognito: false,
            active_page: ActivePage::NewTab,
            frame_bg: ColorRgba::from_hex(theme.frame_bg),
            accent: ColorRgba::from_hex(theme.accent),
            hold: None,
            hold_seq: 0,
            _subscriptions: vec![sub_new_tab, sub_color_hex, sub_ctrl],
        }
    }

    pub fn set_active(&mut self, page: ActivePage, frame_bg: ColorRgba, accent: ColorRgba) {
        self.active_page = page;
        self.frame_bg = frame_bg;
        self.accent = accent;
    }

    pub fn focus_new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_tab_input.update(cx, |tf, cx| {
            tf.set_text("", window, cx);
            tf.focus(window, cx);
        });
    }

    pub fn sync_theme_colors(&mut self, theme: &SpaceTheme, cx: &mut Context<Self>) {
        self.new_tab_input.update(cx, |tf, cx| {
            tf.set_colors(
                theme.surface_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
                cx,
            );
        });
        self.color_hex_input.update(cx, |tf, cx| {
            tf.set_colors(
                theme.frame_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
                cx,
            );
        });
    }

    pub fn ensure_settings_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut SettingsInputs {
        let subs = &mut self._subscriptions;
        self.settings_inputs.get_or_insert_with(|| {
            let (inputs, new_subs) = SettingsInputs::new(window, cx);
            subs.extend(new_subs);
            inputs
        })
    }

    pub fn ensure_downloads_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut DownloadsInputs {
        let subs = &mut self._subscriptions;
        self.downloads_inputs.get_or_insert_with(|| {
            let (inputs, new_subs) = DownloadsInputs::new(window, cx);
            subs.extend(new_subs);
            inputs
        })
    }

    pub fn ensure_history_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut HistoryInputs {
        let subs = &mut self._subscriptions;
        self.history_inputs.get_or_insert_with(|| {
            let (inputs, new_subs) = HistoryInputs::new(window, cx);
            subs.extend(new_subs);
            inputs
        })
    }

    pub fn ensure_easels_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut EaselsInputs {
        let subs = &mut self._subscriptions;
        self.easels_inputs.get_or_insert_with(|| {
            let (inputs, new_subs) = EaselsInputs::new(window, cx);
            subs.extend(new_subs);
            inputs
        })
    }
}

impl Render for PagesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame_bg = self.frame_bg;
        let accent = self.accent;
        let content = match self.active_page {
            ActivePage::Settings => {
                settings_page::render_settings_page(self, window, cx)
            }
            ActivePage::Downloads => {
                downloads_page::render_downloads_page(self, window, cx)
            }
            ActivePage::History => {
                history_page::render_history_page(self, window, cx)
            }
            ActivePage::Easels => {
                easels_page::render_easels_page(self, window, cx)
            }
            ActivePage::NewTab => {
                new_tab_page::render_new_tab_page(self, frame_bg, accent, window, cx)
            }
        };
        div().flex().flex_1().size_full().overflow_hidden().child(content)
    }
}
