//! In-window Peek popview overlay rendered inside BrowserWindow.

use arona_core::url_util::display_host;
use gpui::{
    AnimationExt, ClickEvent, Context, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};

use crate::peek_window::{
    INLINE_PEEK_HEADER_HEIGHT, INLINE_PEEK_INSET, compute_inline_peek_rect, peek_security_el,
};
use crate::theme_util::{
    Icon, ctrl_svg, glass_active, glass_fill, glass_hover, glass_stroke, hex_rgba,
    orbit_edge_highlight, text_tooltip, to_gpui_rgba, tween,
};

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
            .hover(|s| s.bg(gpui::rgba(glass_hover())))
            .active(|s| s.bg(gpui::rgba(glass_active())))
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
        .border_color(gpui::rgba(glass_stroke()))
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
                                .hover(|s| s.bg(gpui::rgba(glass_hover())))
                                .active(|s| s.bg(gpui::rgba(glass_active())))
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
            tween(arona_motion::Tween::Enter),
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
