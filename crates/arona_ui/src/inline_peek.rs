//! In-window Peek popview overlay rendered inside BrowserWindow.

use arona_core::url_util::display_host;
use std::sync::Arc;

use gpui::{
    ClickEvent, Context, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};

use crate::peek_window::{
    INLINE_PEEK_HEADER_HEIGHT, INLINE_PEEK_INSET, peek_security_el,
};
use crate::theme_util::{
    Icon, ctrl_svg, glass_active, glass_fill, glass_hover, glass_stroke, hex_rgba,
    orbit_edge_highlight, text_tooltip, to_gpui_rgba,
};

/// Lightweight snapshot of the inline Peek, kept so the card can fade out after
/// `ctrl.inline_peek` has already become `None`.
#[derive(Clone)]
pub struct ClosingPeekVisual {
    pub tab_id: arona_core::TabId,
    pub backdrop: Option<Arc<gpui::Image>>,
    pub backdrop_page_rect: Option<[f32; 4]>,
    pub seq: u64,
    pub url: String,
    pub display_title: String,
    pub host: String,
    pub show_separate_host: bool,
    pub is_loading: bool,
    pub can_back: bool,
    pub can_fwd: bool,
}

impl ClosingPeekVisual {
    pub fn new(
        peek: &crate::state::InlinePeekState,
        session: &crate::state::PeekSession,
    ) -> Self {
        let host = display_host(&session.url);
        let display_title = if session.title.trim().is_empty() || session.title == "Loading..." {
            host.clone()
        } else {
            session.title.clone()
        };
        Self {
            tab_id: peek.tab_id,
            backdrop: peek.backdrop.clone(),
            backdrop_page_rect: peek.backdrop_page_rect,
            seq: peek.seq,
            url: session.url.clone(),
            show_separate_host: !host.is_empty() && display_title != host,
            display_title,
            host,
            is_loading: session.is_loading,
            can_back: session.can_go_back,
            can_fwd: session.can_go_forward,
        }
    }
}

/// Renders the native, Space-themed in-window Peek popview overlay inside `BrowserWindow`,
/// either live (`ctrl.inline_peek`) or fading out (`win.closing_inline_peek`). Every layer is
/// driven by `win.inline_peek_spring` so the GPUI card and the CEF child HWND stay in lockstep.
pub fn render_inline_peek_overlay(
    win: &crate::browser_window::BrowserWindow,
    frame_bg: arona_motion::ColorRgba,
    accent: arona_motion::ColorRgba,
    theme: &arona_core::SpaceTheme,
    window: &Window,
    cx: &mut Context<crate::browser_window::BrowserWindow>,
) -> Option<gpui::AnyElement> {
    let (visual, interactive) = {
        let ctrl = win.controller.read(cx);
        match ctrl.inline_peek.as_ref() {
            Some(peek) => (
                ClosingPeekVisual::new(peek, ctrl.peek_sessions.get(&peek.tab_id)?),
                true,
            ),
            None => (win.closing_inline_peek.clone()?, false),
        }
    };
    let p = win.inline_peek_spring.value();
    let expanding = win.closing_inline_peek_expanding || p > 1.0;
    let expand_t = (p - 1.0).clamp(0.0, 1.0);
    if !interactive && ((expanding && expand_t >= 0.99) || (!expanding && p <= 0.01)) {
        return None;
    }
    let alpha = if expanding {
        (1.0 - expand_t).clamp(0.0, 1.0)
    } else {
        p.clamp(0.0, 1.0)
    };
    let card_radius = if expanding { 12.0 * (1.0 - expand_t) } else { 12.0 };
    let ClosingPeekVisual {
        tab_id: peek_tab_id,
        backdrop,
        backdrop_page_rect: backdrop_rect,
        seq,
        url,
        display_title,
        host,
        show_separate_host,
        is_loading,
        can_back,
        can_fwd,
    } = visual;

    let (card_x, card_y, card_w, card_h) = crate::content_frame::inline_peek_card(win, window);
    // Touch: as tall as the header allows (the web view below it is placed in arona_state).
    let btn = if win.touch_ui { INLINE_PEEK_HEADER_HEIGHT } else { 24.0 };

    let frame_gpui = to_gpui_rgba(frame_bg.with_alpha(1.0));
    let accent_rim_glow = to_gpui_rgba(accent.with_alpha(0.18));
    let copy_url = url.clone();
    let tip = |s: &'static str| text_tooltip(s, theme.surface_bg, theme.text_primary);

    let inline_icon_btn = |id: &'static str, icon: Icon, color: gpui::Rgba, label: &'static str| {
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .w(px(btn))
            .h(px(btn))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(gpui::rgba(glass_hover())))
            .active(|s| s.bg(gpui::rgba(glass_active())))
            .tooltip(tip(label))
            .child(ctrl_svg(icon, 14.0, color))
    };

    // Keep the frosted backdrop opaque while closing so the underlying dark frame never flashes
    // before the native CEF WebView reappears on the final frame.
    let backdrop_alpha = if interactive || !expanding { 1.0 } else { alpha };
    let backdrop_el = backdrop.zip(backdrop_rect).map(|(img_arc, [bx, by, bw, bh])| {
        gpui::img(img_arc)
            .absolute()
            .left(px(bx))
            .top(px(by))
            .w(px(bw))
            .h(px(bh))
            .object_fit(gpui::ObjectFit::Fill)
            .opacity(backdrop_alpha)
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
        .rounded(px(card_radius))
        .overflow_hidden()
        .bg(frame_gpui)
        .border_1()
        .border_color(gpui::rgba(glass_stroke()))
        .shadow(vec![
            orbit_edge_highlight(),
            gpui::BoxShadow::new(px(0.), px(0.), gpui::rgb_to_hsla(accent_rim_glow)).blur_radius(px(22.)),
            gpui::BoxShadow::new(px(0.), px(16.), gpui::rgb_to_hsla(gpui::rgba(0x00000072)))
                .blur_radius(px(36.)),
        ])
        .opacity((0.15 + 0.85 * alpha).clamp(0.0, 1.0))
        .when(interactive, |card| {
            card.on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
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
                .bg(gpui::rgba(glass_fill()))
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
                            .when(interactive, |b| {
                                b.on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.controller
                                            .update(cx, |c, cx| c.go_back(peek_tab_id, cx));
                                    },
                                ))
                            }),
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
                            .when(interactive, |b| {
                                b.on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.controller
                                            .update(cx, |c, cx| c.go_forward(peek_tab_id, cx));
                                    },
                                ))
                            }),
                        )
                        .child(
                            inline_icon_btn(
                                "inline-peek-reload",
                                Icon::Reload,
                                hex_rgba(theme.text_primary, 0.84),
                                "Reload",
                            )
                            .when(interactive, |b| {
                                b.on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.controller.read(cx).engine.reload(peek_tab_id);
                                    },
                                ))
                            }),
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
                                .hover(|s| s.bg(gpui::rgba(glass_hover())))
                                .active(|s| s.bg(gpui::rgba(glass_active())))
                                .tooltip(tip("Copy link URL"))
                                .when(interactive, |b| {
                                    b.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            copy_url.clone(),
                                        ));
                                        this.controller.update(cx, |c, cx| {
                                            c.show_toast("Copied Peek URL".to_owned(), cx);
                                        });
                                    }))
                                })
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
                            .when(interactive, |b| {
                                b.on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.controller.update(cx, |c, cx| {
                                            c.expand_peek_to_tab(peek_tab_id, true, cx);
                                        });
                                    },
                                ))
                            }),
                        )
                        .child(
                            inline_icon_btn(
                                "inline-peek-expand",
                                Icon::FullScreen,
                                hex_rgba(theme.text_primary, 0.94),
                                "Expand to Tab (Ctrl+O)",
                            )
                            .hover(move |s| s.bg(to_gpui_rgba(accent.with_alpha(0.24))))
                            .when(interactive, |b| {
                                b.on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.controller.update(cx, |c, cx| {
                                            c.expand_peek_to_tab(peek_tab_id, false, cx);
                                        });
                                    },
                                ))
                            }),
                        )
                        .child(
                            inline_icon_btn(
                                "inline-peek-close",
                                Icon::CloseWindow,
                                hex_rgba(theme.text_muted, 0.88),
                                "Close Peek (Esc)",
                            )
                            .when(interactive, |b| {
                                b.on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.controller.update(cx, |c, cx| {
                                            c.close_peek_session(peek_tab_id, cx);
                                        });
                                    },
                                ))
                            }),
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
        );

    // Fading-out Peek must not swallow clicks: only the live one gets the dismiss handler.
    let dismiss = cx.listener(move |this, _, _, cx| {
        this.controller
            .update(cx, |c, cx| c.close_peek_session(peek_tab_id, cx));
    });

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
                    .bg(hex_rgba(theme.frame_bg, scrim_alpha * alpha)),
            )
            .when(interactive, |d| {
                d.on_mouse_down(gpui::MouseButton::Left, dismiss)
            })
            .child(card)
            .into_any_element(),
    )
}
