//! Top of the sidebar: window/nav row, address pill and the Favorites grid.

use arona_ui_kit::motion::Tactile as _;
use super::*;

/// True for hosts on this machine or the local network (private/loopback/link-local IPs,
/// `localhost`, mDNS `.local` and common home-router suffixes).
fn is_local_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Ok(std::net::IpAddr::V6(ip)) => {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
        }
        Err(_) => {
            host == "localhost"
                || [".localhost", ".local", ".lan", ".home.arpa", ".internal"]
                    .iter()
                    .any(|s| host.ends_with(s))
        }
    }
}

/// Leading icon and optional badge for the address pill. Badges only state facts:
/// "Local" for local-network hosts, "Not secure" for plain http on a public host.
pub(crate) fn address_kind(url: &str) -> (Icon, Option<&'static str>) {
    let lower = url.trim().to_ascii_lowercase();
    if arona_core::url_util::is_new_tab_url(url) {
        return (Icon::Search, None);
    }
    if lower.starts_with("file:") {
        return (Icon::File, Some("File"));
    }
    if lower.starts_with("chrome-extension://")
        || lower.starts_with("extension://")
        || lower.starts_with("arona-ext://")
    {
        return (Icon::Extensions, Some("Extension"));
    }
    if !arona_core::url_util::is_web_url(url) {
        return (Icon::Globe, None);
    }
    let host = arona_core::url_util::extract_host(url).unwrap_or_default();
    if is_local_host(&host) {
        (Icon::Server, Some("Local"))
    } else if lower.starts_with("https://") {
        (Icon::Lock, None)
    } else {
        (Icon::Alert, Some("Not secure"))
    }
}

/// Small grey pill used in the address bar ("Local", "Not secure").
fn badge(text: &'static str, pal: Palette) -> Div {
    div()
        .flex_none()
        .px(px(7.))
        .py(px(3.))
        .rounded(px(6.))
        .bg(pal.chip)
        .text_size(spx(11.))
        .line_height(spx(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.badge_text)
        .child(text)
}

/// Dot under a favorite that is loaded (or audible) but not on screen.
fn live_dot(bottom: f32, color: Rgba) -> AnyElement {
    arrive(
        div()
            .absolute()
            .bottom(px(bottom))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(div().id("live-dot").w(px(4.)).h(px(4.)).rounded_full().bg(color).eased()),
        "live-dot-in",
        arona_motion::Tween::Fade,
        0.,
    )
}

/// The favorites grid as `(slots, tiles)` per row, plus the gap and tile height. Tiles share their
/// row's width by `slots`.
fn fav_grid(pattern: &[u8], inner_w: f32, count: usize, icon: f32) -> (Vec<(usize, usize)>, f32, f32) {
    use arona_core::appearance::UiStyle;
    let style = tok(|t| t.ui_style);
    let (gap, tile_h) = match style {
        UiStyle::Default => (6.0, icon + 22.0),
        // Arc's Favorites tiles are taller.
        UiStyle::Arc => (6.0, icon + 30.0),
        UiStyle::Zendia => (4.0, (icon + 22.0).max(46.0)),
    };
    (arona_core::favorites::rows(pattern, count, style, inner_w), gap, tile_h)
}

/// Rows shown before the favorites scroll. A long pattern gets at most two fifths of the window,
/// so the tab list keeps its room. `row` is a tile plus its gap.
fn fav_max_rows(pattern: &[u8], row: f32, window_h: f32) -> usize {
    pattern.len().min((window_h * 0.4 / row) as usize).max(3)
}

fn window_h(s: &Sb) -> f32 {
    s.ctrl.main_window_bounds.map_or(800.0, |b| f32::from(b.size.height))
}

fn render_rail_header(s: &Sb, cx: &Context<BrowserWindow>) -> [AnyElement; 3] {
    let pal = s.pal;
    let active_tab_id = s.ctrl.data.active_tab_id();

    let new_tab_btn = div()
        .flex()
        .flex_none()
        .justify_center()
        .w_full()
        .pb(px(6.))
        .child(
            square_btn("sb-rail-new-tab", 34.0, pal)
                .rounded(px(9.))
                .bg(pal.surface)
                .hover(move |d| d.bg(pal.surface_hover))
                .tooltip(pal.tip("New Tab (Ctrl+T)"))
                .on_click(on_ctrl(cx, move |c, cx| {
                    c.open_command_bar(String::new(), CommandBarMode::NewTab, cx);
                }))
                .child(icon(Icon::Plus, 16.0, pal.icon)),
        );

    let fav_tiles: Vec<AnyElement> = s
        .favorite_ids()
        .filter_map(|tid| s.entry(tid))
        .map(|(tab, fav_icon, is_loaded)| {
            let tid = tab.id;
            let is_visible = s.visible_ids.contains(&tid);
            let is_focused = active_tab_id == Some(tid);
            let tile = rail_tab_tile(
                s,
                ("rail-fav", tid.0.as_u64_pair().0),
                ("rail-fav-spin", tid.0.as_u64_pair().0),
                tab,
                fav_icon,
                is_visible,
                is_focused,
                true,
                cx,
            )
            .when(!is_visible && (is_loaded || tab.is_playing_audio), |d| {
                let dot = if tab.is_playing_audio { pal.accent } else { pal.dim };
                d.child(live_dot(2., dot))
            })
            .drag_over::<DraggedTab>(move |style, _, _, _| {
                style.border_color(pal.accent).bg(pal.chip)
            })
            .on_drop(on_tab_drop(cx, move |c, id, cx| {
                c.promote_to_favorite_at(id, Some(tid), cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let pos = ev.position;
                    let Some(tab) = this.controller.read(cx).data.tabs.get(&tid) else {
                        return;
                    };
                    let items = super::tabs::build_favorite_context_menu(tab);
                    this.controller
                        .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
                }),
            )
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.controller.update(cx, |c, cx| {
                    if ev.click_count() >= 2 {
                        c.reset_pinned_to_origin(tid, cx);
                    } else {
                        c.activate_tab(tid, cx);
                    }
                });
            }));
            glide(("rail-fav-glide", tid.0.as_u64_pair().0), tile)
                .into_any_element()
        })
        .collect();

    let favorites = if fav_tiles.is_empty() {
        div().into_any_element()
    } else {
        let list = div()
            .id("sb-rail-fav-scroll")
            .flex()
            .flex_col()
            .items_center()
            .flex_none()
            .w_full()
            .max_h(px(4.0 * 34.0 + 3.0 * 6.0))
            .overflow_y_scroll()
            .gap(px(6.))
            .on_drop(on_tab_drop(cx, |c, id, cx| {
                c.promote_to_favorite_at(id, None, cx)
            }))
            .children(fav_tiles);
        glide_scope("sb-rail-favs", list).into_any_element()
    };

    let divider = div()
        .flex()
        .flex_none()
        .justify_center()
        .w_full()
        .py(px(6.))
        .child(div().w(px(24.)).h(px(1.)).bg(pal.chip));

    [
        new_tab_btn.into_any_element(),
        favorites,
        divider.into_any_element(),
    ]
}

pub(super) fn render(
    s: &Sb,
    is_maximized: bool,
    sb_chrome_t: f32,
    from_rail: bool,
    cx: &Context<BrowserWindow>,
) -> [AnyElement; 3] {
    if s.rail_mode {
        return render_rail_header(s, cx);
    }
    let (pal, data) = (s.pal, &s.ctrl.data);
    let active_tab = data.active_tab();
    let fav_icon_px = f32::from(data.effective_favorite_icon_size());
    let fav_radius = tok(|t| t.fav_radius);
    let fav_count = s.favorite_ids().filter(|id| data.tabs.contains_key(id)).count();
    let (fav_rows, fav_gap, fav_tile_h) = fav_grid(&data.favorite_rows, s.inner_w, fav_count, fav_icon_px);

    // 1. Top row: sidebar toggle, window drag strip, Back / Forward / Reload.
    let can_back = active_tab.is_some_and(|t| t.can_go_back);
    let can_fwd = active_tab.is_some_and(|t| t.can_go_forward);
    let nav_btn = |id: &'static str, data: Icon, enabled: bool, tip_label: &'static str| {
        square_btn(id, s.hit(28.0), pal)
            .tooltip(pal.tip(tip_label))
            .child(icon(data, 16.0, if enabled { pal.icon } else { pal.dim }).id("glyph").eased())
    };
    // Same height as the content frame's top bar, so both rows of controls line up.
    let top_row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .h(px(crate::content_frame::top_chrome_h()))
        .child(
            nav_btn("sb-collapse", Icon::Sidebar, true, "Hide Sidebar (Ctrl+S)")
                .on_click(on_ctrl(cx, |c, cx| {
                    // The phone slide-over closes; the desktop sidebar collapses.
                    if c.mobile_sidebar_open {
                        c.set_mobile_sidebar_open(false, cx);
                    } else {
                        c.toggle_sidebar(cx);
                    }
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(8.))
                .when(!is_maximized, |d| {
                    d.h(px(crate::content_frame::top_chrome_h() - 4.0))
                })
                .when(is_maximized, |d| d.h_full())
                .when(!cfg!(target_os = "android"), |d| {
                    d.window_control_area(WindowControlArea::Drag)
                }),
        )
        .child(
            nav_btn("sb-back", Icon::Back, can_back, "Back (Alt+Left)")
                .on_click(on_ctrl(cx, |c, cx| {
                    c.data.active_tab_id().map(|id| c.go_back(id, cx))
                })),
        )
        .child(
            nav_btn("sb-fwd", Icon::Forward, can_fwd, "Forward (Alt+Right)")
                .on_click(on_ctrl(cx, |c, cx| {
                    c.data.active_tab_id().map(|id| c.go_forward(id, cx))
                })),
        )
        .child(
            nav_btn("sb-reload", Icon::Reload, true, "Reload (Ctrl+R)")
                .on_click(on_ctrl(cx, |c, _| {
                    c.data.active_tab_id().map(|id| c.engine.reload(id))
                })),
        );

    // 2. Address pill (host, kind icon, fact badge) + Extension Cluster trigger.
    let host = active_tab.map(|t| display_host(&t.url)).unwrap_or_default();
    let url_display = if host.is_empty() || host == "about:blank" || host == "newtab" {
        "New Tab".to_owned()
    } else {
        host
    };
    let (addr_icon, addr_badge) = active_tab.map_or((Icon::Search, None), |t| address_kind(&t.url));
    let arc = tok(|t| t.ui_style) == arona_core::appearance::UiStyle::Arc;
    let pill_h = pill_height(fav_tile_h);
    let url_pill = div()
        .id("sb-url-pill")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(if pal.zendia { 8. } else { 10. }))
        // Same height as a favorite tile, so both follow the favorite icon size; Arc keeps the
        // top-bar pill height (32px, between the 26px top-bar pill and a tile) from multiple-toolbar mode.
        .h(px(pill_h))
        .pl(px(12.))
        .pr(px(8.))
        .mb(px(6.))
        .rounded(px(if pal.zendia { pill_h / 2. } else { fav_radius }))
        .when(pal.zendia, |d| d.border_1().border_color(pal.surface))
        .bg(pal.surface)
        .hover(move |s| s.bg(pal.surface_hover))
        .tooltip(pal.tip("Search or Edit URL (Ctrl+L)"))
        .tactile()
        .on_click(on_ctrl(cx, |c, cx| {
            let cur = c
                .data
                .active_tab()
                .map(|t| t.url.clone())
                .unwrap_or_default();
            c.open_command_bar(cur, CommandBarMode::EditCurrentUrl, cx);
        }))
        // Arc: no leading icon, bare domain centred in the field.
        .when(!arc, |d| {
            d.child(arrive(
                icon(addr_icon, if pal.zendia { 14.0 } else { 16.0 }, if pal.zendia { pal.icon } else { pal.accent }),
                ("sb-addr-icon", addr_icon as usize),
                arona_motion::Tween::Fade,
                0.,
            ))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(arc, |d| d.text_center().font_weight(gpui::FontWeight::MEDIUM))
                .text_size(spx(if pal.zendia { 12.5 } else { 14. }))
                .text_color(pal.text)
                .truncate()
                .child(SharedString::from(url_display)),
        )
        .when_some(addr_badge.filter(|_| !s.compact), |d, b| {
            d.child(arrive(badge(b, pal), b, arona_motion::Tween::Fade, 0.))
        })
        .child(
            square_btn("sb-ext-cluster-btn", 24.0, pal)
                .rounded(px(6.))
                .hover(move |s| s.bg(pal.chip))
                .tooltip(pal.tip("Extensions"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let pos = ev.position;
                        this.controller
                            .update(cx, |c, cx| c.open_extension_cluster(pos, cx));
                    }),
                )
                .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation())
                .child(icon(Icon::Extensions, 14.0, pal.icon)),
        );

    // 3. Icon-only Favorites grid (profile-scoped, drag reorder & drop-to-promote).
    let fav_tiles: Vec<AnyElement> = s
        .favorite_ids()
        .filter_map(|tid| s.entry(tid))
        .map(|(tab, fav_icon, is_loaded)| {
            let tid = tab.id;
            let is_active = s.visible_ids.contains(&tid);
            let tile = div()
                .id(SharedString::from(format!("fav-{}", tid.0)))
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .flex_1()
                .min_w_0()
                .h(px(fav_tile_h))
                .rounded(px(fav_radius))
                .border_1()
                .bg(if is_active { pal.tile_active } else { pal.tile })
                .border_color(if is_active {
                    pal.tile_outline
                } else {
                    gpui::hsla_to_rgba(transparent_black())
                })
                .hover(move |s| {
                    s.bg(if is_active {
                        pal.tile_active_hover
                    } else {
                        pal.tile_hover
                    })
                })
                .tactile()
                .tooltip(pal.tip(super::tab_tooltip_for(s, tab)));
            let tile = tab_drag(tile, tid, tab.display_title().to_owned(), s, cx)
                .drag_over::<DraggedTab>(move |style, _, _, _| {
                    style.border_color(pal.accent).bg(pal.chip)
                })
                .on_drop(on_tab_drop(cx, move |c, id, cx| {
                    c.promote_to_favorite_at(id, Some(tid), cx)
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.controller
                            .update(cx, |c, cx| c.close_tab_without_switching(tid, cx));
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let pos = ev.position;
                        let Some(tab) = this.controller.read(cx).data.tabs.get(&tid) else {
                            return;
                        };
                        let items = super::tabs::build_favorite_context_menu(tab);
                        this.controller
                            .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
                    }),
                )
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.controller.update(cx, |c, cx| {
                        if ev.click_count() >= 2 {
                            c.reset_pinned_to_origin(tid, cx);
                        } else {
                            c.activate_tab(tid, cx);
                        }
                    });
                }))
                .child(
                    div()
                        .id("fav-icon")
                        .opacity(if is_loaded || is_active { 1.0 } else { 0.45 })
                        .eased()
                        .child(render_site_icon(
                            ("fav-spin", tid.0.as_u64_pair().0),
                            fav_icon,
                            &tab.url,
                            tab.display_title(),
                            tab.is_loading,
                            fav_icon_px,
                            &s.theme,
                        )),
                )
                // Loaded (or audible) but not on screen: small dot under the icon.
                .when(!is_active && (is_loaded || tab.is_playing_audio), |d| {
                    let dot = if tab.is_playing_audio {
                        pal.accent
                    } else {
                        pal.dim
                    };
                    d.child(live_dot(4., dot))
                });
            glide(("fav-glide", tid.0.as_u64_pair().0), tile)
                .into_any_element()
        })
        .collect();

    let favorites = div()
        .id("sb-fav-scroll")
        .flex_none()
        // More rows than this scroll.
        .max_h(px(fav_max_rows(&data.favorite_rows, fav_tile_h + fav_gap, window_h(s)) as f32 * (fav_tile_h + fav_gap) - fav_gap))
        .overflow_y_scroll()
        .mb(px(BLOCK_GAP))
        .on_drop(on_tab_drop(cx, |c, id, cx| {
            c.promote_to_favorite_at(id, None, cx)
        }))
        .child(if fav_tiles.is_empty() {
            let empty = div()
                .id("sb-fav-empty")
                .w_full()
                .h(px(fav_tile_h))
                .rounded(px(fav_radius))
                .border_1()
                .border_color(pal.chip)
                .flex()
                .items_center()
                .justify_center()
                .text_size(spx(12.))
                .text_color(pal.label)
                .eased()
                .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface_hover))
                .child("Drop tab here for Favorites");
            arrive(div().child(empty), "sb-fav-empty-in", arona_motion::Tween::Enter, 0.)
        } else {
            let mut tiles = fav_tiles.into_iter();
            let rows = fav_rows.iter().map(|&(slots, n)| {
                div()
                    .flex()
                    .w_full()
                    .gap(px(fav_gap))
                    .children(tiles.by_ref().take(n))
                    .children((n..slots).map(|_| div().flex_1().min_w_0()))
            });
            let grid = div()
                .id("sb-fav-grid")
                .w_full()
                .flex()
                .flex_col()
                .gap(px(fav_gap))
                .rounded(px(fav_radius))
                .eased()
                .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface))
                .children(rows);
            glide_scope("sb-favs", grid).into_any_element()
        });

    // Smoothly animate the sidebar nav row + URL pill collapsing into a crisp 4px top inset
    // below the full-width top bar when switching between SingleToolbar (`1.0`) and MultipleToolbars (`0.0`).
    let t = sb_chrome_t.clamp(0.0, 1.0);
    let from_h = if from_rail { 40.0 } else { 4.0 };
    if t < 0.02 {
        return [
            div().h(px(from_h)).flex_none().into_any_element(),
            div().into_any_element(),
            favorites.into_any_element(),
        ];
    }
    if t < 0.99 {
        let full_h = crate::content_frame::top_chrome_h() + pill_h + 6.0;
        let anim_h = from_h + (full_h - from_h) * t;
        let animated_chrome = div()
            .flex()
            .flex_col()
            .flex_none()
            .h(px(anim_h))
            .overflow_hidden()
            .opacity(t)
            .child(top_row)
            .child(url_pill);
        return [
            animated_chrome.into_any_element(),
            div().into_any_element(),
            favorites.into_any_element(),
        ];
    }

    [
        top_row.into_any_element(),
        url_pill.into_any_element(),
        favorites.into_any_element(),
    ]
}

/// Same height as a favorite tile, except where a style fixes it.
fn pill_height(fav_tile_h: f32) -> f32 {
    use arona_core::appearance::UiStyle;
    match tok(|t| t.ui_style) {
        UiStyle::Default => fav_tile_h,
        UiStyle::Arc => 32.0,
        UiStyle::Zendia => 38.0,
    }
}

/// Rail <-> full sidebar morph: every favorite tile glides between its rail slot (one 34px column)
/// and its grid slot, `t` = 0 at the rail and 1 at the full sidebar. Drawn on top of the
/// (invisible) real favorites, which only reserve the layout space; it is non-interactive.
pub(super) fn render_fav_morph(s: &Sb, t: f32, full_w: f32, chrome_t: f32, from_rail: bool) -> AnyElement {
    let t = t.clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let pal = s.pal;
    let data = &s.ctrl.data;
    let fav_icon_px = f32::from(data.effective_favorite_icon_size());
    let inner_w = full_w - 2.0 * side_pad();
    let count = s.favorite_ids().filter(|id| data.tabs.contains_key(id)).count();
    let (rows, gap, fav_tile_h) = fav_grid(&data.favorite_rows, inner_w, count, fav_icon_px);
    // (row, column, slots in that row) of each tile that is on screen.
    let places: Vec<(usize, usize, usize)> = rows
        .iter()
        .take(fav_max_rows(&data.favorite_rows, fav_tile_h + gap, window_h(s)))
        .enumerate()
        .flat_map(|(row, &(slots, n))| (0..n).map(move |col| (row, col, slots)))
        .collect();
    let fav_radius = tok(|t| t.fav_radius);
    let rail_x = (COLLAPSED_SIDEBAR_WIDTH - 34.0) * 0.5;
    // Where the real grid starts: below the same animated chrome the header draws (see `render`).
    let pill_h = pill_height(fav_tile_h);
    let from_h = if from_rail { 40.0 } else { 4.0 };
    let full_h = crate::content_frame::top_chrome_h() + pill_h + 6.0;
    let grid_y = from_h + (full_h - from_h) * chrome_t.clamp(0.0, 1.0);
    let tiles: Vec<AnyElement> = s
        .favorite_ids()
        .filter_map(|tid| s.entry(tid))
        .zip(places)
        .enumerate()
        .map(|(i, ((tab, fav_icon, _), (row, col, slots)))| {
            let (col, row) = (col as f32, row as f32);
            let gw = ((inner_w + gap) / slots as f32 - gap).max(20.0);
            let visible = s.visible_ids.contains(&tab.id);
            div()
                .absolute()
                .left(px(lerp(rail_x, side_pad() + col * (gw + gap))))
                .top(px(lerp(48.0 + i as f32 * 40.0, grid_y + row * (fav_tile_h + gap))))
                .w(px(lerp(34.0, gw)))
                .h(px(lerp(34.0, fav_tile_h)))
                .rounded(px(lerp(9.0, fav_radius)))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .bg(if visible { pal.tile_active } else { pal.tile })
                .border_color(if visible { pal.tile_outline } else { gpui::hsla_to_rgba(transparent_black()) })
                // Rail shows only 4 favorites; the rest fade in with the grid.
                .opacity(if i < 4 { 1.0 } else { t })
                .child(render_site_icon(
                    ("morph-fav-spin", tab.id.0.as_u64_pair().0),
                    fav_icon,
                    &tab.url,
                    tab.display_title(),
                    tab.is_loading,
                    lerp(18.0, fav_icon_px),
                    &s.theme,
                ))
                .into_any_element()
        })
        .collect();
    div().absolute().top_0().left_0().size_full().children(tiles).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::fav_max_rows;

    #[test]
    fn long_favorite_pattern_leaves_room_for_tabs() {
        assert_eq!(fav_max_rows(&[], 60.0, 600.0), 3);
        assert_eq!(fav_max_rows(&[1; 8], 60.0, 600.0), 4);
        assert_eq!(fav_max_rows(&[1; 8], 60.0, 1440.0), 8);
    }
}
