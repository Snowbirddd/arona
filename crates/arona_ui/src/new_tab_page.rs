//! Minimalist Arona New Tab Page rendered inside the content viewport when no live tab is active.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use arona_core::url_util::display_host;
use arona_core::{SpaceTheme, TabId};
use arona_motion::ColorRgba;
use chrono::Local;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, Image, ImageFormat, InteractiveElement, ObjectFit,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, img, prelude::*, px,
};

use crate::browser_window::BrowserWindow;
use crate::theme_util::{hex_rgba, subtle_white, text_tooltip, to_gpui_rgba};

const MAX_FAVORITE_TILES: usize = 8;
const MAX_RECENT_HISTORY: usize = 5;

fn arona_app_icon() -> Arc<Image> {
    static ICON: OnceLock<Arc<Image>> = OnceLock::new();
    Arc::clone(ICON.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/arona.png").to_vec(),
        ))
    }))
}

use crate::theme_util::render_site_glyph;

/// Renders the minimalist Arona New Tab Page with clock, search pill, favorites, and recent history.
pub fn render_new_tab_page(
    win: &BrowserWindow,
    frame_bg: ColorRgba,
    accent: ColorRgba,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let frame_gpui = to_gpui_rgba(frame_bg);
    let accent_gpui = to_gpui_rgba(accent);

    let (theme, favorites, recent_history) = {
        let ctrl = win.controller.read(cx);
        let data = &ctrl.data;
        let profile_id = data.active_profile().id;
        let theme = data
            .active_space()
            .map(|s| s.theme.clone())
            .unwrap_or_else(|| SpaceTheme::presets()[0].clone());

        let favorites: Vec<(TabId, String, String, Option<Arc<Image>>)> = data
            .favorites
            .iter()
            .filter(|f| f.profile_id == profile_id)
            .filter_map(|f| {
                let tab = data.tabs.get(&f.tab_id)?;
                let icon = ctrl.favicon_for_url(&tab.url);
                Some((
                    tab.id,
                    tab.url.clone(),
                    tab.display_title().to_owned(),
                    icon,
                ))
            })
            .take(MAX_FAVORITE_TILES)
            .collect();

        let mut seen_urls: HashSet<&str> = HashSet::with_capacity(MAX_RECENT_HISTORY * 2);
        let mut recent_history: Vec<(String, String, Option<Arc<Image>>)> =
            Vec::with_capacity(MAX_RECENT_HISTORY);
        for entry in data.history.iter().rev() {
            if entry.url.is_empty()
                || entry.url.starts_with("about:")
                || entry.url.starts_with("arona:")
            {
                continue;
            }
            if !seen_urls.insert(entry.url.as_str()) {
                continue;
            }
            let title = if entry.title.trim().is_empty() {
                display_host(&entry.url)
            } else {
                entry.title.clone()
            };
            let icon = ctrl.favicon_for_url(&entry.url);
            recent_history.push((entry.url.clone(), title, icon));
            if recent_history.len() >= MAX_RECENT_HISTORY {
                break;
            }
        }

        (theme, favorites, recent_history)
    };

    let now = Local::now();
    let time_str = SharedString::from(now.format("%H:%M").to_string());
    let date_str = SharedString::from(now.format("%A, %B %d").to_string());

    // 1. Minimalist top header: subtle Arona mark, local clock, date subtitle, quiet label.
    let header = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.))
        .child(
            img(arona_app_icon())
                .w(px(44.))
                .h(px(44.))
                .object_fit(ObjectFit::Contain)
                .opacity(0.92),
        )
        .child(
            div()
                .mt(px(4.))
                .text_size(px(44.))
                .line_height(px(48.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hex_rgba(theme.text_primary, 0.96))
                .child(time_str),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_xs()
                .text_color(hex_rgba(theme.text_muted, 0.85))
                .child(date_str)
                .child(div().text_color(subtle_white(0.22)).child("·"))
                .child(
                    div()
                        .text_color(hex_rgba(theme.text_muted, 0.72))
                        .child("Arona"),
                ),
        );

    // 2. Centered search / URL pill wrapping `win.new_tab_input`.
    let search_pill = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(8.))
        .rounded_xl()
        .border_1()
        .border_color(subtle_white(0.10))
        .bg(hex_rgba(theme.surface_bg, 0.85))
        .child(
            div()
                .flex_shrink_0()
                .text_sm()
                .text_color(accent_gpui)
                .opacity(0.85)
                .child("⌕"),
        )
        .child(div().flex_1().min_w_0().child(win.new_tab_input.clone()));

    // 3. Favorites quick-launch row (up to 8 borderless softly-filled rounded tiles).
    let favorites_section = (!favorites.is_empty()).then(|| {
        let tiles: Vec<AnyElement> = favorites
            .into_iter()
            .map(|(tid, url, title, icon)| {
                let tile_label = SharedString::from(title.clone());
                let tooltip_text = format!("{title} — {}", display_host(&url));
                div()
                    .id(SharedString::from(format!("ntp-fav-{}", tid.0)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .w(px(68.))
                    .px(px(6.))
                    .py(px(10.))
                    .rounded_xl()
                    .bg(subtle_white(0.045))
                    .cursor_pointer()
                    .hover(|s| s.bg(subtle_white(0.10)))
                    .tooltip(text_tooltip(
                        tooltip_text,
                        theme.sidebar_bg,
                        theme.border,
                        theme.text_primary,
                    ))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.activate_tab(tid, cx));
                    }))
                    .child(render_site_glyph(icon, &url, &title, 16.0))
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(11.))
                            .text_color(hex_rgba(theme.text_primary, 0.82))
                            .truncate()
                            .child(tile_label),
                    )
                    .into_any_element()
            })
            .collect();

        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .children(tiles)
            .into_any_element()
    });

    // 4. Recent history section (up to 5 clean recent history items).
    let history_section = (!recent_history.is_empty()).then(|| {
        let rows: Vec<AnyElement> = recent_history
            .into_iter()
            .enumerate()
            .map(|(idx, (url, title, icon))| {
                let host = display_host(&url);
                let title_ss = SharedString::from(title.clone());
                let host_ss = SharedString::from(host);
                let nav_url = url.clone();
                div()
                    .id(SharedString::from(format!("ntp-hist-{idx}")))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(7.))
                    .rounded_lg()
                    .cursor_pointer()
                    .hover(|s| s.bg(subtle_white(0.07)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let target = nav_url.clone();
                        this.controller
                            .update(cx, |c, cx| c.navigate_active_tab(target, cx));
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(10.))
                            .child(render_site_glyph(icon, &url, &title, 16.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(hex_rgba(theme.text_primary, 0.88))
                                    .truncate()
                                    .child(title_ss),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(180.))
                            .text_size(px(11.))
                            .text_color(hex_rgba(theme.text_muted, 0.68))
                            .truncate()
                            .child(host_ss),
                    )
                    .into_any_element()
            })
            .collect();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .px(px(12.))
                    .pb(px(4.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hex_rgba(theme.text_muted, 0.65))
                    .child("Recent"),
            )
            .children(rows)
            .into_any_element()
    });

    // 5. Quiet keyboard-shortcut footer hints.
    let footer = div()
        .pt(px(8.))
        .text_size(px(11.))
        .text_color(hex_rgba(theme.text_muted, 0.55))
        .child("Ctrl+T Command Bar · Ctrl+S Sidebar · Ctrl+Shift+B Top Bar · Ctrl+, Settings");

    // Full-viewport centered vertical stack with generous breathing room.
    div()
        .flex_1()
        .w_full()
        .h_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .bg(frame_gpui)
        .px(px(28.))
        .py(px(24.))
        .child(
            div()
                .w_full()
                .max_w(px(620.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(22.))
                .child(header)
                .child(search_pill)
                .when_some(favorites_section, |d, el| d.child(el))
                .when_some(history_section, |d, el| d.child(el))
                .child(footer),
        )
        .into_any_element()
}
