//! Mini media player for a tab playing in the background.

use arona_ui_kit::motion::Tactile as _;
use super::*;

/// Shown only for a tab that is playing, not on screen (there the page's own controls are
/// enough) and not on an excluded host. The last snapshot is kept until the card has animated out.
pub(super) fn render(
    s: &Sb,
    win: &mut BrowserWindow,
    cx: &Context<BrowserWindow>,
) -> impl IntoElement {
    let data = &s.ctrl.data;
    let media_tab = data.tabs.values().find(|t| {
        t.is_playing_audio
            && !s.visible_ids.contains(&t.id)
            && !data.is_media_controls_excluded(&t.url)
    });
    if let Some(t) = media_tab {
        win.media_settled.set(false);
        win.last_media_snapshot = Some(MediaSnapshot {
            tab_id: t.id,
            title: t
                .media_title
                .clone()
                .unwrap_or_else(|| t.display_title().to_owned()),
            url: t.url.clone(),
            favicon: s.ctrl.favicon_for_url(&t.url),
            muted: t.is_muted,
            playing: t.is_playing_audio,
            volume_pct: t.volume_pct(),
        });
    } else {
        win.media_trigger_hovered = false;
        win.media_panel_hovered = false;
        if win.media_settled.get() {
            win.last_media_snapshot = None;
        }
    }
    let settled = win.media_settled.clone();
    // Card: 10 + 32 (title row, grows with the text) + 6 + 32 (controls) + 6 + 22 (volume) + 6 = 114px, plus 8px above it.
    reveal_host(
        div()
            .id("sb-mini-media-host")
            .flex_none()
            .on_hover(hover_flag(cx, |w| &mut w.media_panel_hovered)),
        "sb-mini-media-wrap",
        arona_motion::SpringToken::Reveal,
        media_tab.is_some(),
        114.0 + 8.0 + 32.0 * (ts() - 1.0),
        win.last_media_snapshot.clone().map(|m| card(s, m, cx)),
        move || settled.set(true),
    )
}

fn card(s: &Sb, m: MediaSnapshot, cx: &Context<BrowserWindow>) -> AnyElement {
    let (pal, mid) = (s.pal, m.tab_id);
    let status = if m.muted {
        "Muted"
    } else if m.playing {
        "Playing"
    } else {
        "Paused"
    };
    let site = display_host(&m.url);
    // Narrow sidebar: 28 + 32 + 32 + 28 + 3 * 4 = 132px still fits a 180px sidebar.
    let (skip_w, wide_w) = if s.compact {
        (28.0, 32.0)
    } else {
        (32.0, 44.0)
    };
    let small_btn = |id: &'static str, data: Icon, tip_label: &'static str| {
        square_btn(id, 28.0, pal)
            .tooltip(pal.tip(tip_label))
            .child(icon(data, 16.0, pal.icon))
    };
    let url = m.url.clone();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.))
        .pt(px(10.))
        .px(px(8.))
        .pb(px(6.))
        .rounded(px(12.))
        .bg(pal.surface)
        .child(
            div()
                .flex()
                .flex_none()
                .h(spx(32.))
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .id("mini-media-jump")
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .tooltip(pal.tip("Jump to Playing Tab"))
                        .tactile()
                        .on_click(on_ctrl(cx, move |c, cx| c.activate_tab(mid, cx)))
                        .child(render_site_icon(
                            SharedString::from("mini-media-icon"),
                            m.favicon,
                            &m.url,
                            &m.title,
                            false,
                            20.0,
                            &s.theme,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(arrive(
                                    div()
                                        .line_height(spx(17.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text)
                                        .truncate()
                                        .child(SharedString::from(m.title.clone())),
                                    SharedString::from(m.title),
                                    arona_motion::Tween::Enter,
                                    0.,
                                ))
                                .child(
                                    div()
                                        .text_size(spx(11.))
                                        .line_height(spx(15.))
                                        .text_color(pal.label)
                                        .truncate()
                                        .child(SharedString::from(format!("{site} · {status}"))),
                                ),
                        ),
                )
                .child(
                    small_btn("mini-media-pip", Icon::Pip, "Picture-in-Picture (Alt+P)").on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.toggle_picture_in_picture(mid, cx));
                        }),
                    ),
                )
                .child(
                    small_btn("mini-media-exclude", Icon::Ban, "Hide Player for This Site")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.data.add_media_controls_excluded_host(&url);
                                c.mark_dirty(cx);
                                cx.notify();
                            });
                        })),
                )
                .child(
                    small_btn("mini-media-close", Icon::Close, "Close Tab").on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.close_tab(mid, cx));
                        },
                    )),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(if s.compact { 4. } else { 12. }))
                .child(
                    square_btn("mini-media-prev", skip_w, pal)
                        .tooltip(pal.tip("Previous / Rewind 10s"))
                        .child(icon(Icon::SkipBack, 16.0, pal.icon))
                        .on_click(on_ctrl(cx, move |c, cx| c.media_prev_track(mid, cx))),
                )
                .child(
                    square_btn("mini-media-play-pause", 32.0, pal)
                        .w(px(wide_w))
                        .bg(pal.accent)
                        .hover(|s| s.opacity(0.85))
                        .active(move |s| s.bg(pal.accent))
                        .tooltip(pal.tip("Pause / Play"))
                        .child(arrive(
                            icon(
                                if m.playing { Icon::Pause } else { Icon::Play },
                                16.0,
                                pal.on_accent,
                            ),
                            if m.playing { "playing" } else { "paused" },
                            arona_motion::Tween::Fade,
                            0.,
                        ))
                        .on_click(on_ctrl(cx, move |c, cx| c.media_toggle_play_pause(mid, cx))),
                )
                .child(
                    square_btn("mini-media-mute", 32.0, pal)
                        .w(px(wide_w))
                        .bg(pal.chip)
                        .hover(move |s| s.bg(pal.guide))
                        .active(move |s| s.bg(pal.guide))
                        .tooltip(pal.tip(if m.muted { "Unmute Tab" } else { "Mute Tab" }))
                        .child(arrive(
                            icon(
                                if m.muted {
                                    Icon::VolumeOff
                                } else {
                                    Icon::VolumeOn
                                },
                                16.0,
                                pal.text,
                            ),
                            if m.muted { "muted" } else { "audible" },
                            arona_motion::Tween::Fade,
                            0.,
                        ))
                        .on_click(on_ctrl(cx, move |c, cx| c.toggle_mute_tab(mid, cx))),
                )
                .child(
                    square_btn("mini-media-next", skip_w, pal)
                        .tooltip(pal.tip("Next / Forward 10s"))
                        .child(icon(Icon::SkipForward, 16.0, pal.icon))
                        .on_click(on_ctrl(cx, move |c, cx| c.media_next_track(mid, cx))),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .w_full()
                .h(px(22.))
                .child(icon(
                    if m.muted || m.volume_pct == 0 {
                        Icon::VolumeOff
                    } else {
                        Icon::VolumeOn
                    },
                    12.0,
                    pal.dim,
                ))
                .child(div().flex().flex_1().items_center().children((0..=20usize).map(
                    |i| {
                        let pct = (i * 5) as u8;
                        let filled = !m.muted && pct <= m.volume_pct && m.volume_pct > 0;
                        div()
                            .id(("mini-media-vol", i))
                            .flex_1()
                            .h(px(16.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .eased()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    if m.volume_pct != pct || m.muted {
                                        this.controller
                                            .update(cx, |c, cx| c.set_tab_volume(mid, pct, cx));
                                    }
                                }),
                            )
                            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                                if ev.pressed_button == Some(MouseButton::Left)
                                    && (m.volume_pct != pct || m.muted)
                                {
                                    this.controller
                                        .update(cx, |c, cx| c.set_tab_volume(mid, pct, cx));
                                }
                            }))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.))
                                    .bg(if filled { pal.accent } else { pal.guide })
                                    .when(i == 0, |d| d.rounded_l(px(2.)))
                                    .when(i == 20, |d| d.rounded_r(px(2.))),
                            )
                    },
                )))
                .child(
                    div()
                        .w(px(30.))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .text_size(spx(10.5))
                        .text_color(pal.dim)
                        .child(SharedString::from(format!(
                            "{}%",
                            if m.muted { 0 } else { m.volume_pct }
                        ))),
                ),
        )
        .into_any_element()
}
