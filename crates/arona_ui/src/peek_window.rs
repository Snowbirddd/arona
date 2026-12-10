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
use crate::theme_util::{
    Icon, ORBIT_GLASS, ORBIT_GLASS_ACTIVE, ORBIT_GLASS_HOVER, ORBIT_STROKE, ctrl_svg, hex_rgba,
    orbit_edge_highlight, subtle_white, svg_icon_btn, text_tooltip, to_gpui_rgba,
};

const PEEK_HEADER_HEIGHT: f32 = 44.0;
const PEEK_BEZEL_PAD: f32 = 6.0;

/// Sleek frameless header height for the in-window Peek popview.
pub const INLINE_PEEK_HEADER_HEIGHT: f32 = 32.0;
/// Minimal color-matched frame inset around the in-window Peek CEF child view.
pub const INLINE_PEEK_INSET: f32 = 2.0;

fn peek_security_el(url: &str, is_loading: bool, color: gpui::Rgba) -> gpui::AnyElement {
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

/// Computes the centered logical `(x, y, width, height)` of the in-window Peek sheet inside a
/// `vp_w x vp_h` browser viewport.
pub fn compute_inline_peek_rect(vp_w: f32, vp_h: f32) -> (f32, f32, f32, f32) {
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

/// Renders the native, Space-themed in-window Peek popview overlay inside `BrowserWindow`.
pub fn render_inline_peek_overlay(
    win: &crate::browser_window::BrowserWindow,
    frame_bg: arona_motion::ColorRgba,
    accent: arona_motion::ColorRgba,
    theme: &arona_core::SpaceTheme,
    window: &Window,
    cx: &mut Context<crate::browser_window::BrowserWindow>,
) -> Option<gpui::AnyElement> {
    let (peek_tab_id, backdrop, backdrop_rect, seq, url, title, is_loading, can_back, can_fwd) = {
        let ctrl = win.controller.read(cx);
        let peek = ctrl.inline_peek.as_ref()?;
        let session = ctrl.peek_sessions.get(&peek.tab_id)?;
        (
            peek.tab_id,
            peek.backdrop.clone(),
            peek.backdrop_page_rect,
            peek.seq,
            session.url.clone(),
            session.title.clone(),
            session.is_loading,
            session.can_go_back,
            session.can_go_forward,
        )
    };

    let vp = window.viewport_size();
    let vp_w = f32::from(vp.width);
    let vp_h = f32::from(vp.height);
    let (card_x, card_y, card_w, card_h) = compute_inline_peek_rect(vp_w, vp_h);

    let frame_gpui = to_gpui_rgba(frame_bg);
    let accent_rim_glow = to_gpui_rgba(accent.with_alpha(0.18));
    let host = display_host(&url);
    let display_title = if title.trim().is_empty() || title == "Loading..." {
        host.clone()
    } else {
        title
    };
    let show_separate_host = !host.is_empty() && display_title != host;
    let copy_url = url.clone();
    let tip = |s: &'static str| text_tooltip(s, theme.surface_bg, theme.border, theme.text_primary);

    let inline_icon_btn = |id: &'static str, icon: Icon, color: gpui::Rgba, label: &'static str| {
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .w(px(24.))
            .h(px(24.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(gpui::rgba(ORBIT_GLASS_HOVER)))
            .active(|s| s.bg(gpui::rgba(ORBIT_GLASS_ACTIVE)))
            .tooltip(tip(label))
            .child(ctrl_svg(icon, 14.0, color))
    };

    let backdrop_el = backdrop.zip(backdrop_rect).map(|(img_arc, [bx, by, bw, bh])| {
        gpui::img(img_arc)
            .absolute()
            .left(px(bx))
            .top(px(by))
            .w(px(bw))
            .h(px(bh))
            .object_fit(gpui::ObjectFit::Fill)
    });

    let scrim_alpha = if backdrop_el.is_some() { 0.42 } else { 0.64 };

    let card = div()
        .id(SharedString::from(format!("inline-peek-card-{seq}")))
        .absolute()
        .left(px(card_x))
        .top(px(card_y))
        .w(px(card_w))
        .h(px(card_h))
        .flex()
        .flex_col()
        .rounded(px(12.))
        .overflow_hidden()
        .bg(frame_gpui)
        .border_1()
        .border_color(gpui::rgba(ORBIT_STROKE))
        .shadow(vec![
            orbit_edge_highlight(),
            gpui::BoxShadow::new(px(0.), px(0.), accent_rim_glow.into()).blur_radius(px(22.)),
            gpui::BoxShadow::new(px(0.), px(16.), gpui::rgba(0x00000072).into())
                .blur_radius(px(36.)),
        ])
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            // Sleek frameless 32px Orbit-glass header
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .h(px(INLINE_PEEK_HEADER_HEIGHT))
                .px(px(8.))
                .bg(gpui::rgba(ORBIT_GLASS))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            inline_icon_btn(
                                "inline-peek-back",
                                Icon::Back,
                                if can_back {
                                    hex_rgba(theme.text_primary, 0.90)
                                } else {
                                    hex_rgba(theme.text_muted, 0.30)
                                },
                                "Back",
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.go_back(peek_tab_id, cx));
                                },
                            )),
                        )
                        .child(
                            inline_icon_btn(
                                "inline-peek-fwd",
                                Icon::Forward,
                                if can_fwd {
                                    hex_rgba(theme.text_primary, 0.90)
                                } else {
                                    hex_rgba(theme.text_muted, 0.30)
                                },
                                "Forward",
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.go_forward(peek_tab_id, cx));
                                },
                            )),
                        )
                        .child(
                            inline_icon_btn(
                                "inline-peek-reload",
                                Icon::Reload,
                                hex_rgba(theme.text_primary, 0.84),
                                "Reload",
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.controller.read(cx).engine.reload(peek_tab_id);
                                },
                            )),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px(px(6.))
                        .child(
                            div()
                                .id("inline-peek-url-pill")
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .max_w_full()
                                .h(px(22.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(|s| s.bg(gpui::rgba(ORBIT_GLASS_HOVER)))
                                .active(|s| s.bg(gpui::rgba(ORBIT_GLASS_ACTIVE)))
                                .tooltip(tip("Copy link URL"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        copy_url.clone(),
                                    ));
                                    this.controller.update(cx, |c, cx| {
                                        c.show_toast("Copied Peek URL".to_owned(), cx);
                                    });
                                }))
                                .child(peek_security_el(
                                    &url,
                                    is_loading,
                                    hex_rgba(theme.text_muted, 0.78),
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(hex_rgba(theme.text_primary, 0.90))
                                        .truncate()
                                        .child(SharedString::from(display_title)),
                                )
                                .when(show_separate_host, |pill| {
                                    pill.child(
                                        div()
                                            .flex_none()
                                            .text_xs()
                                            .text_color(hex_rgba(theme.text_muted, 0.68))
                                            .child(SharedString::from(host)),
                                    )
                                })
                                .child(ctrl_svg(
                                    Icon::Link,
                                    12.0,
                                    hex_rgba(theme.text_muted, 0.62),
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            inline_icon_btn(
                                "inline-peek-split",
                                Icon::Split,
                                hex_rgba(theme.text_primary, 0.84),
                                "Open in Split View",
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.expand_peek_to_tab(peek_tab_id, true, cx);
                                    });
                                },
                            )),
                        )
                        .child(
                            inline_icon_btn(
                                "inline-peek-expand",
                                Icon::FullScreen,
                                hex_rgba(theme.text_primary, 0.94),
                                "Expand to Tab",
                            )
                            .hover(move |s| s.bg(to_gpui_rgba(accent.with_alpha(0.24))))
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.expand_peek_to_tab(peek_tab_id, false, cx);
                                    });
                                },
                            )),
                        )
                        .child(
                            inline_icon_btn(
                                "inline-peek-close",
                                Icon::CloseWindow,
                                hex_rgba(theme.text_muted, 0.88),
                                "Close Peek (Esc)",
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.close_peek_session(peek_tab_id, cx);
                                    });
                                },
                            )),
                        ),
                ),
        )
        .child(
            // Minimal 2px color-matched frame inset aligned 1:1 with the CEF child HWND
            div()
                .flex_1()
                .w_full()
                .p(px(INLINE_PEEK_INSET))
                .pt_0()
                .bg(frame_gpui)
                .child(div().size_full().rounded(px(10.)).bg(frame_gpui)),
        )
        .with_animation(
            SharedString::from(format!("inline-peek-enter-{seq}")),
            Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
            |el, delta| {
                let t = delta.clamp(0.0, 1.0);
                el.opacity(0.35 + 0.65 * t).mt(px((1.0 - t) * 14.0))
            },
        );

    Some(
        div()
            .id(SharedString::from(format!("inline-peek-backdrop-{seq}")))
            .absolute()
            .inset_0()
            .overflow_hidden()
            .children(backdrop_el)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(hex_rgba(theme.frame_bg, scrim_alpha)),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.controller
                        .update(cx, |c, cx| c.close_peek_session(peek_tab_id, cx));
                }),
            )
            .child(card)
            .into_any_element(),
    )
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
}
