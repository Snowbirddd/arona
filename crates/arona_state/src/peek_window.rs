//! Floating Peek (`Shift+Click`) and Mini Window (`Ctrl+Alt+N`) windows.


use arona_ui_kit::motion::Tactile as _;
use arona_core::TabId;
use arona_core::url_util::{display_host, resolve_input};
use arona_engine::{WebRect, WebViewConfig};
use gpui::{
    AnimationExt, ClickEvent, Context, Entity, Focusable, InteractiveElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    WindowControlArea, div, prelude::*, px,
};

use crate::state::{BrowserController, hwnd_from_window};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{
    Icon, ctrl_svg, hex_rgba, subtle_white, svg_icon_btn, text_tooltip, tween,
};

const PEEK_HEADER_HEIGHT: f32 = 44.0;
const PEEK_BEZEL_PAD: f32 = 6.0;

/// Sleek frameless header height for the in-window Peek popview.
pub const INLINE_PEEK_HEADER_HEIGHT: f32 = 32.0;
/// Minimal color-matched frame inset around the in-window Peek CEF child view.
pub const INLINE_PEEK_INSET: f32 = 2.0;

pub fn peek_security_el(url: &str, is_loading: bool, color: gpui::Rgba) -> gpui::AnyElement {
    let lower = url.trim().to_ascii_lowercase();
    if is_loading || lower.starts_with("https://") || lower.starts_with("http://") {
        let icon = if is_loading {
            Icon::Spinner
        } else if lower.starts_with("https://") {
            Icon::Lock
        } else {
            Icon::Alert
        };
        ctrl_svg(icon, 13.0, color).into_any_element()
    } else {
        div()
            .flex_none()
            .text_xs()
            .text_color(color)
            .child("•")
            .into_any_element()
    }
}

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
        let theme = arona_core::appearance::active_theme(&controller.read(cx).data);

        crate::popup_frame::apply_app_window_icon(window);
        window.activate();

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
            && !self.controller.read(cx).startup_adblock_pending()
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
            let theme = arona_core::appearance::active_theme(&ctrl.data);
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
        let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.text_primary);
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
                pill = pill
                    .child(ctrl_svg(
                        Icon::Extensions,
                        14.0,
                        hex_rgba(theme.text_primary, 0.9),
                    ))
                    .child("Extension");
            } else {
                pill = pill
                    .child(peek_security_el(
                        &url,
                        is_loading,
                        hex_rgba(theme.text_muted, 0.85),
                    ))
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

        crate::theme_util::root_type(div(), window)
            .id("peek-window-root")
            .flex()
            .flex_col()
            .size_full()
            .text_color(hex_rgba(theme.text_primary, 1.0))
            .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                    this.controller.update(cx, |c, cx| c.close_peek_session(tab_id, cx));
                }
            }))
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
                        svg_icon_btn(
                            "peek-back",
                            Icon::Back,
                            14.0,
                            hex_rgba(
                                theme.text_primary,
                                if can_back { 1.0 } else { 0.35 },
                            ),
                            hover_bg,
                        )
                        .tooltip(tip("Back"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.read(cx).engine.go_back(tab_id);
                        })),
                    )
                    .child(
                        svg_icon_btn(
                            "peek-fwd",
                            Icon::Forward,
                            14.0,
                            hex_rgba(
                                theme.text_primary,
                                if can_fwd { 1.0 } else { 0.35 },
                            ),
                            hover_bg,
                        )
                        .tooltip(tip("Forward"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.read(cx).engine.go_forward(tab_id);
                        })),
                    )
                    .child(
                        svg_icon_btn(
                            "peek-reload",
                            Icon::Reload,
                            14.0,
                            hex_rgba(theme.text_primary, 0.9),
                            hover_bg,
                        )
                        .tooltip(tip("Reload"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.read(cx).engine.reload(tab_id);
                        })),
                    )
                    .child(center_el)
                    .child(
                        svg_icon_btn("peek-copy", Icon::Link, 14.0, hex_rgba(theme.text_primary, 0.9), hover_bg)
                            .tooltip(tip("Copy Link"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
                                this.controller.update(cx, |c, cx| c.show_toast("Copied Peek URL".to_owned(), cx));
                            })),
                    )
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
                            .hover(|s| s.bg(hex_rgba(theme.accent, 0.35)))
                            .tooltip(tip("Promote to Space Tab"))
                            .child(match self.mode {
                                PeekMode::MiniWindow => "Move to Space",
                                PeekMode::Peek | PeekMode::ExtensionPopup => "Expand to Tab",
                            })
                            .tactile()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |ctrl, cx| {
                                    ctrl.expand_peek_to_tab(tab_id, false, cx);
                                });
                            })),
                    )
                    .child(
                        svg_icon_btn(
                            "peek-split",
                            Icon::Split,
                            14.0,
                            hex_rgba(theme.text_primary, 0.9),
                            hover_bg,
                        )
                        .tooltip(tip("Open in Split View"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |ctrl, cx| {
                                ctrl.expand_peek_to_tab(tab_id, true, cx);
                            });
                        })),
                    )
                    .child(
                        svg_icon_btn(
                            "peek-close",
                            Icon::CloseWindow,
                            14.0,
                            hex_rgba(theme.text_primary, 0.9),
                            hover_bg,
                        )
                        .tooltip(tip("Close Window (Esc)"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |ctrl, cx| {
                                ctrl.close_peek_session(tab_id, cx);
                            });
                        })),
                    )
                    .with_animation(
                        "peek-hdr-enter",
                        tween(arona_motion::Tween::Quick),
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
            .with_animation(
                "peek-window-enter",
                tween(arona_motion::Tween::Enter),
                |el, delta| el.opacity(0.35 + 0.65 * delta.clamp(0.0, 1.0)),
            )
    }
}

/// Computes the centered logical `(x, y, width, height)` of the in-window Peek sheet inside a
/// `vp_w x vp_h` browser viewport.
pub fn compute_inline_peek_rect(vp_w: f32, vp_h: f32) -> (f32, f32, f32, f32) {
    // Phones: near edge-to-edge card (the desktop margins/minimums would overflow the viewport).
    if vp_w < 720.0 {
        let card_w = (vp_w - 20.0).max(240.0);
        let card_h = (vp_h * 0.86).max(320.0);
        return (((vp_w - card_w) * 0.5).max(0.0), ((vp_h - card_h) * 0.5).max(0.0), card_w, card_h);
    }
    let margin_x = (vp_w * 0.05).clamp(28.0, 56.0);
    let margin_y = (vp_h * 0.04).clamp(24.0, 48.0);
    let max_w = (vp_w - margin_x * 2.0).max(240.0).min(vp_w.max(1.0));
    let max_h = (vp_h - margin_y * 2.0).max(200.0).min(vp_h.max(1.0));
    let card_w = (vp_w * 0.90).clamp(480.0, 1600.0).min(max_w);
    let card_h = (vp_h * 0.92).clamp(360.0, 1080.0).min(max_h);
    let card_x = ((vp_w - card_w) * 0.5).max(0.0);
    let card_y = ((vp_h - card_h) * 0.5).max(0.0);
    (card_x, card_y, card_w, card_h)
}

/// Same as [`compute_inline_peek_rect`] but scaled/offset by spring `progress` (0 = closed,
/// 1 = open; slight overshoot allowed) so the card and its CEF child view animate in lockstep.
pub fn compute_animated_inline_peek_rect(
    vp_w: f32,
    vp_h: f32,
    progress: f32,
) -> (f32, f32, f32, f32) {
    let (_, _, tw, th) = compute_inline_peek_rect(vp_w, vp_h);
    let p = progress.max(0.0);
    let scale = 0.90 + 0.10 * p;
    let y_offset = (1.0 - p) * 20.0;
    let w = (tw * scale).clamp(240.0, vp_w.max(240.0));
    let h = (th * scale).clamp(200.0, vp_h.max(200.0));
    let x = ((vp_w - w) * 0.5).max(0.0);
    let y = (((vp_h - h) * 0.5) + y_offset).clamp(0.0, (vp_h - h).max(0.0));
    (x, y, w, h)
}

/// Converts an in-window Peek card's logical rect `(x, y, w, h)` into the physical-pixel `WebRect`
/// of the inner CEF child view (inset below the header and inside the card frame).
pub fn inline_peek_webview_rect(card: (f32, f32, f32, f32), scale: f32) -> WebRect {
    let (card_x, card_y, card_w, card_h) = card;
    let s = scale.max(0.1);
    let inner_x = card_x + INLINE_PEEK_INSET;
    let inner_y = card_y + INLINE_PEEK_HEADER_HEIGHT;
    let inner_w = (card_w - INLINE_PEEK_INSET * 2.0).max(1.0);
    let inner_h = (card_h - INLINE_PEEK_HEADER_HEIGHT - INLINE_PEEK_INSET).max(1.0);
    WebRect {
        x: (inner_x * s).round() as i32,
        y: (inner_y * s).round() as i32,
        width: (inner_w * s).round().max(1.0) as i32,
        height: (inner_h * s).round().max(1.0) as i32,
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_peek_rect_stays_centered_and_bounded() {
        let (x, y, w, h) = compute_inline_peek_rect(1440.0, 900.0);
        assert!((w - 1296.0).abs() < 0.01);
        assert!((h - 828.0).abs() < 0.01);
        assert!((x - 72.0).abs() < 0.01);
        assert!((y - 36.0).abs() < 0.01);

        // Large viewport respects the 1600x1080 cap and remains centered.
        let (lx, ly, lw, lh) = compute_inline_peek_rect(2560.0, 1440.0);
        assert!((lw - 1600.0).abs() < 0.01);
        assert!((lh - 1080.0).abs() < 0.01);
        assert!((lx - 480.0).abs() < 0.01);
        assert!((ly - 180.0).abs() < 0.01);

        // Small window clamps cleanly inside margins without negative coordinates.
        let (sx, sy, sw, sh) = compute_inline_peek_rect(500.0, 400.0);
        assert!(sx >= 0.0 && sy >= 0.0);
        assert!(sx + sw <= 500.0 + 0.01);
        assert!(sy + sh <= 400.0 + 0.01);

        let web = inline_peek_webview_rect((x, y, w, h), 1.5);
        assert_eq!(web.x, ((x + INLINE_PEEK_INSET) * 1.5).round() as i32);
        assert_eq!(
            web.y,
            ((y + INLINE_PEEK_HEADER_HEIGHT) * 1.5).round() as i32
        );
        assert_eq!(
            web.width,
            ((w - INLINE_PEEK_INSET * 2.0) * 1.5).round() as i32
        );
        assert_eq!(
            web.height,
            ((h - INLINE_PEEK_HEADER_HEIGHT - INLINE_PEEK_INSET) * 1.5).round() as i32
        );
        assert!(web.width > 0 && web.height > 0);
    }

    #[test]
    fn animated_inline_peek_rect_interpolates_and_matches_target_at_one() {
        let (vp_w, vp_h) = (1440.0, 900.0);
        let target = compute_inline_peek_rect(vp_w, vp_h);
        let at_one = compute_animated_inline_peek_rect(vp_w, vp_h, 1.0);
        assert!(
            (at_one.0 - target.0).abs() < 0.01
                && (at_one.1 - target.1).abs() < 0.01
                && (at_one.2 - target.2).abs() < 0.01
                && (at_one.3 - target.3).abs() < 0.01
        );

        let (_, ty, tw, th) = target;
        let (_, y0, w0, h0) = compute_animated_inline_peek_rect(vp_w, vp_h, 0.0);
        assert!(w0 < tw && h0 < th);
        assert!(y0 > ty + (th - h0) * 0.5);

        let (x, y, w, h) = compute_animated_inline_peek_rect(vp_w, vp_h, 1.03);
        assert!(x >= 0.0 && y >= 0.0);
        assert!(x + w <= vp_w + 0.01 && y + h <= vp_h + 0.01);
    }
}

#[cfg(test)]
mod inline_peek_rect_tests {
    use super::*;

    #[test]
    fn phone_viewport_gets_near_full_width_card() {
        let (x, _, w, h) = compute_inline_peek_rect(400.0, 800.0);
        assert_eq!((x, w, h), (10.0, 380.0, 688.0));
    }

    #[test]
    fn desktop_viewport_keeps_desktop_sizing() {
        let (_, _, w, _) = compute_inline_peek_rect(1280.0, 800.0);
        assert!(w > 1000.0);
    }
}
