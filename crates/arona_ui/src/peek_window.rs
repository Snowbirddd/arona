//! Floating Peek (`Shift+Click`) and Mini Window (`Ctrl+Alt+N`) windows.

use std::time::Duration;

use arona_core::TabId;
use arona_core::url_util::{display_host, resolve_input};
use arona_engine::{WebRect, WebViewConfig};
use gpui::{
    Animation, AnimationExt, ClickEvent, Context, Entity, Focusable, InteractiveElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    WindowControlArea, div, ease_out_quint, prelude::*, px,
};

use crate::state::{BrowserController, hwnd_from_window};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{hex_rgba, icon_btn, subtle_white, text_tooltip, url_security_icon};

const PEEK_HEADER_HEIGHT: f32 = 44.0;
const PEEK_BEZEL_PAD: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeekMode {
    Peek,
    MiniWindow,
    ExtensionPopup,
}

/// Floating browser window hosting its own live WebView2 instance.
pub struct PeekWindow {
    controller: Entity<BrowserController>,
    peek_tab_id: TabId,
    initial_url: String,
    last_synced_url: String,
    mode: PeekMode,
    url_input: Option<Entity<TextField>>,
    webview_created: bool,
    _subscriptions: Vec<Subscription>,
}

impl PeekWindow {
    pub fn new(
        controller: Entity<BrowserController>,
        peek_tab_id: TabId,
        initial_url: String,
        mode: PeekMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let theme = controller
            .read(cx)
            .data
            .active_space()
            .map(|s| s.theme.clone())
            .unwrap_or_else(|| arona_core::SpaceTheme::presets()[0].clone());

        crate::popup_frame::apply_app_window_icon(window);
        window.activate_window();

        let mut subs = Vec::new();
        let url_input = if mode == PeekMode::MiniWindow {
            let input = cx.new(|cx| {
                let mut tf =
                    TextField::new("Enter URL or search...", false, window, cx).with_colors(
                        theme.frame_bg,
                        theme.border,
                        theme.accent,
                        theme.text_primary,
                        theme.text_muted,
                    );
                tf.set_text(initial_url.clone(), window, cx);
                tf.select_all_text(window, cx);
                tf
            });
            let focus = input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);

            let sub = cx.subscribe_in(&input, window, |this, _, ev, _window, cx| {
                if let TextFieldEvent::Submit(raw) = ev {
                    let resolved = {
                        let ctrl = this.controller.read(cx);
                        resolve_input(raw, &ctrl.data.active_profile().search_engine)
                    };
                    this.controller
                        .read(cx)
                        .engine
                        .navigate(this.peek_tab_id, &resolved);
                }
            });
            subs.push(sub);
            Some(input)
        } else {
            None
        };

        let obs = cx.observe(&controller, |_, _, cx| cx.notify());
        subs.push(obs);

        let ctrl_for_close = controller.clone();
        window.on_window_should_close(cx, move |_window, cx| {
            ctrl_for_close.update(cx, |ctrl, _| {
                ctrl.engine.close_view(peek_tab_id);
                ctrl.peek_sessions.remove(&peek_tab_id);
            });
            true
        });

        Self {
            controller,
            peek_tab_id,
            last_synced_url: initial_url.clone(),
            initial_url,
            mode,
            url_input,
            webview_created: false,
            _subscriptions: subs,
        }
    }

    fn ensure_webview_and_bounds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.webview_created
            && let Some(hwnd) = hwnd_from_window(window)
        {
            self.webview_created = true;
            let ctrl = self.controller.read(cx);
            let profile = ctrl.data.active_profile().clone();
            let bg_rgb = ctrl
                .data
                .active_space()
                .map(|s| s.theme.frame_bg)
                .unwrap_or(0x101324);
            let init_script = ctrl.build_init_script_for_url(&self.initial_url);
            let cfg = WebViewConfig {
                tab_id: self.peek_tab_id,
                profile_name: profile.webview_profile,
                incognito: profile.incognito,
                initial_url: self.initial_url.clone(),
                bg_rgb,
                init_script,
            };
            let _ = ctrl.engine.create_view(hwnd, cfg);
        }

        let scale = window.scale_factor();
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let vp_h = f32::from(vp.height);
        let left = (PEEK_BEZEL_PAD * scale).round() as i32;
        let top = (PEEK_HEADER_HEIGHT * scale).round() as i32;
        let width = ((vp_w - PEEK_BEZEL_PAD * 2.0).max(1.0) * scale)
            .round()
            .max(1.0) as i32;
        let height = ((vp_h - PEEK_HEADER_HEIGHT - PEEK_BEZEL_PAD).max(1.0) * scale)
            .round()
            .max(1.0) as i32;
        self.controller.read(cx).engine.set_bounds(
            self.peek_tab_id,
            WebRect {
                x: left,
                y: top,
                width,
                height,
            },
            true,
        );
    }
}

impl Render for PeekWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_webview_and_bounds(window, cx);

        let (theme, url, is_loading, can_back, can_fwd, is_live) = {
            let ctrl = self.controller.read(cx);
            let theme = ctrl
                .data
                .active_space()
                .map(|s| s.theme.clone())
                .unwrap_or_else(|| arona_core::SpaceTheme::presets()[0].clone());
            let is_live = ctrl.engine.is_view_live(self.peek_tab_id);
            if let Some(s) = ctrl.peek_sessions.get(&self.peek_tab_id) {
                (theme, s.url.clone(), s.is_loading, s.can_go_back, s.can_go_forward, is_live)
            } else {
                (theme, self.initial_url.clone(), false, false, false, is_live)
            }
        };

        if url != self.last_synced_url {
            self.last_synced_url = url.clone();
            if let Some(input) = &self.url_input {
                let next_url = url.clone();
                input.update(cx, |tf, cx| {
                    tf.set_text(next_url, window, cx);
                });
            }
        }

        let hover_bg = subtle_white(0.08);
        let tab_id = self.peek_tab_id;
        let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.border, theme.text_primary);
        let sec_glyph = url_security_icon(&url, is_loading);
        let frame_gpui = hex_rgba(theme.frame_bg, 1.0);
        let bezel_line_col = hex_rgba(theme.border, 0.45);

        let center_el = if let Some(input) = &self.url_input {
            div()
                .flex()
                .items_center()
                .flex_1()
                .gap_2()
                .child(div().flex_1().max_w(px(360.)).child(input.clone()))
                .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
        } else {
            let mut pill = div()
                .flex_1()
                .flex()
                .items_center()
                .gap_2()
                .px(px(10.))
                .py(px(4.))
                .rounded_md()
                .bg(hex_rgba(theme.frame_bg, 0.85))
                .text_xs()
                .text_color(hex_rgba(theme.text_primary, 0.95))
                .window_control_area(WindowControlArea::Drag);
            if self.mode == PeekMode::ExtensionPopup {
                pill = pill.child("🧩 Extension");
            } else {
                pill = pill
                    .child(sec_glyph)
                    .child(SharedString::from(display_host(&url)));
            }
            pill
        };

        let inner_cutout = if !is_live {
            div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .bg(frame_gpui)
                .text_color(hex_rgba(theme.text_muted, 0.9))
                .child("Loading page...")
                .into_any_element()
        } else {
            div().flex_1().h_full().into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .text_color(hex_rgba(theme.text_primary, 1.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(PEEK_HEADER_HEIGHT))
                    .px(px(12.))
                    .bg(hex_rgba(theme.sidebar_bg, 1.0))
                    .border_b_1()
                    .border_color(hex_rgba(theme.border, 0.5))
                    .child(
                        icon_btn("peek-back", "←", hover_bg)
                            .text_color(hex_rgba(
                                theme.text_primary,
                                if can_back { 1.0 } else { 0.35 },
                            ))
                            .tooltip(tip("Back"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.read(cx).engine.go_back(tab_id);
                            })),
                    )
                    .child(
                        icon_btn("peek-fwd", "→", hover_bg)
                            .text_color(hex_rgba(
                                theme.text_primary,
                                if can_fwd { 1.0 } else { 0.35 },
                            ))
                            .tooltip(tip("Forward"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.read(cx).engine.go_forward(tab_id);
                            })),
                    )
                    .child(
                        icon_btn("peek-reload", "↻", hover_bg)
                            .tooltip(tip("Reload"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.read(cx).engine.reload(tab_id);
                            })),
                    )
                    .child(center_el)
                    .child(
                        div()
                            .id("peek-expand")
                            .px(px(10.))
                            .py(px(4.))
                            .rounded_md()
                            .bg(hex_rgba(theme.accent, 0.22))
                            .border_1()
                            .border_color(hex_rgba(theme.accent, 0.65))
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(hex_rgba(theme.accent, 0.35)))
                            .tooltip(tip("Promote to Space Tab"))
                            .child(match self.mode {
                                PeekMode::MiniWindow => "Move to Space",
                                PeekMode::Peek | PeekMode::ExtensionPopup => "Expand to Tab",
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |ctrl, cx| {
                                    ctrl.expand_peek_to_tab(tab_id, false, cx);
                                });
                            })),
                    )
                    .child(
                        icon_btn("peek-split", "◫", hover_bg)
                            .tooltip(tip("Open in Split View"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |ctrl, cx| {
                                    ctrl.expand_peek_to_tab(tab_id, true, cx);
                                });
                            })),
                    )
                    .child(
                        icon_btn("peek-close", "✕", hover_bg)
                            .tooltip(tip("Close Window (Esc)"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |ctrl, cx| {
                                    ctrl.close_peek_session(tab_id, cx);
                                });
                            })),
                    )
                    .with_animation(
                        "peek-hdr-enter",
                        Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()),
                        |el, delta| el.opacity(0.2 + 0.8 * delta.clamp(0.0, 1.0)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .w_full()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .w(px(PEEK_BEZEL_PAD))
                                    .h_full()
                                    .flex_none()
                                    .bg(frame_gpui)
                                    .child(div().w(px(1.)).h_full().bg(bezel_line_col)),
                            )
                            .child(inner_cutout)
                            .child(
                                div()
                                    .flex()
                                    .justify_start()
                                    .w(px(PEEK_BEZEL_PAD))
                                    .h_full()
                                    .flex_none()
                                    .bg(frame_gpui)
                                    .child(div().w(px(1.)).h_full().bg(bezel_line_col)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .h(px(PEEK_BEZEL_PAD))
                            .w_full()
                            .flex_none()
                            .bg(frame_gpui)
                            .pl(px(PEEK_BEZEL_PAD))
                            .pr(px(PEEK_BEZEL_PAD))
                            .child(div().h(px(1.)).w_full().bg(bezel_line_col)),
                    ),
            )
    }
}
