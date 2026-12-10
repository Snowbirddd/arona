//! Content viewport: frameless top window bar, Find-in-Page bar, Split View headers/dividers,
//! empty state, and physical-pixel WebView2 bounds synchronization.

use std::sync::Arc;

use arona_core::url_util::{
    display_host, is_easels_url, is_history_url, is_internal_page_url, is_new_tab_url,
};
use arona_core::{BrowserAction, SpaceTheme, TopBarItem};
use arona_motion::ColorRgba;
use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, Image, InteractiveElement, MouseButton,
    MouseDownEvent, ObjectFit, ParentElement, Rgba, SharedString, StatefulInteractiveElement,
    Styled, Window, WindowControlArea, div, img, prelude::*, px, rgba, svg,
};

const SHIELD_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/></svg>"##;
const SHIELD_OFF_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m2 2 20 20"/></svg>"##;

use crate::browser_window::BrowserWindow;
use crate::command_bar::CommandBarMode;
use crate::context_menu::{build_extensions_menu, build_top_bar_item_menu};
use crate::downloads_page::render_downloads_page;
use crate::settings_page::render_settings_page;
use crate::sidebar::DraggedTab;
use crate::state::{SettingsSection, hwnd_from_window};
use crate::theme_util::{
    CTRL_BACK_SVG, CTRL_BOOKMARK_SVG, CTRL_CLOSE_TAB_SVG, CTRL_CLOSE_WINDOW_SVG,
    CTRL_EXTENSIONS_SVG, CTRL_FORWARD_SVG, CTRL_MAXIMIZE_SVG, CTRL_MINIMIZE_SVG, CTRL_PIP_SVG,
    CTRL_READER_SVG, CTRL_RELOAD_SVG, CTRL_RESTORE_SVG, CTRL_SEARCH_SVG, CTRL_SECURE_SVG,
    CTRL_SETTINGS_SVG, CTRL_SIDEBAR_SVG, CTRL_SPLIT_VIEW_SVG, ORBIT_GLASS_ACTIVE, ORBIT_STROKE,
    ctrl_svg, hex_rgba, icon_btn, orbit_edge_highlight, subtle_white, svg_icon_btn, text_tooltip,
    to_gpui_rgba,
};

fn attach_top_bar_ctx<E: InteractiveElement>(
    el: E,
    item: Option<TopBarItem>,
    cx: &mut Context<BrowserWindow>,
) -> E {
    el.on_mouse_down(
        MouseButton::Right,
        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            let pos = ev.position;
            let items = build_top_bar_item_menu(item);
            this.controller
                .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
        }),
    )
}

pub const TOP_CHROME_HEIGHT: f32 = 34.0;
pub const SAVE_BAR_HEIGHT: f32 = 40.0;
pub const SPLIT_PANE_HEADER_HEIGHT: f32 = 30.0;
pub const SPLIT_DIVIDER_WIDTH: f32 = 4.0;
pub const BEZEL_PAD: f32 = 6.0;

pub fn left_bezel_pad(sidebar_w: f32) -> f32 {
    if sidebar_w <= 2.0 {
        BEZEL_PAD
    } else {
        0.0
    }
}

/// Screen and logical bounds of the browser client area and website viewport.
#[derive(Debug, Clone, Copy)]
pub struct PageArea {
    /// Whole browser client area on screen `[x, y, width, height]` in physical pixels.
    pub window_screen_px: [i32; 4],
    /// Whole browser client area in logical GPUI pixels.
    pub window_bounds: gpui::Bounds<gpui::Pixels>,
    /// Website viewport on screen `[x, y, width, height]` in physical pixels.
    pub page_screen_px: [i32; 4],
    /// Website viewport relative to the browser client origin `[left, top, width, height]` in logical pixels.
    pub page_rel_logical: [f32; 4],
}

/// Where the focused browser client area and website view are on screen. Updated on layout sync
/// and window activation; the Command Bar centres on the whole window while blurring only the page.
pub static PAGE_AREA: parking_lot::Mutex<Option<PageArea>> = parking_lot::Mutex::new(None);

#[cfg(windows)]
fn record_page_area(
    win: &BrowserWindow,
    sidebar_w: f32,
    drawer_w: f32,
    find_h: f32,
    top_bar_h: f32,
    window: &Window,
    cx: &App,
) {
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;

    if !window.is_window_active() && PAGE_AREA.lock().is_some() {
        return;
    }
    let Some(arona_engine::ParentWindowHandle::Win32(raw)) = hwnd_from_window(window) else {
        return;
    };
    let vp = window.viewport_size();
    let scale = window.scale_factor().max(0.1);
    let sb = if sidebar_w <= 2.0 { 0.0 } else { sidebar_w };
    let dr = if drawer_w <= 2.0 { 0.0 } else { drawer_w };
    let save_h = if win.controller.read(cx).active_pending_password_save().is_some() {
        SAVE_BAR_HEIGHT
    } else {
        0.0
    };
    let left = sb + left_bezel_pad(sb);
    let top = top_bar_h.max(BEZEL_PAD) + find_h + save_h;
    let right = (f32::from(vp.width) - dr - BEZEL_PAD).max(left);
    let bottom = (f32::from(vp.height) - BEZEL_PAD).max(top);
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: plain Win32 call on this window's own handle.
    if !unsafe { ClientToScreen(HWND(raw as *mut std::ffi::c_void), &mut origin) }.as_bool() {
        return;
    }
    let win_w_px = (f32::from(vp.width) * scale).round() as i32;
    let win_h_px = (f32::from(vp.height) * scale).round() as i32;
    let window_screen_px = [origin.x, origin.y, win_w_px, win_h_px];
    let window_bounds = gpui::Bounds {
        origin: gpui::point(
            px(origin.x as f32 / scale),
            px(origin.y as f32 / scale),
        ),
        size: gpui::size(
            px(win_w_px as f32 / scale),
            px(win_h_px as f32 / scale),
        ),
    };
    let page_left_px = (left * scale).round() as i32;
    let page_top_px = (top * scale).round() as i32;
    let page_w_px = ((right - left) * scale).round() as i32;
    let page_h_px = ((bottom - top) * scale).round() as i32;
    let page_screen_px = [
        origin.x + page_left_px,
        origin.y + page_top_px,
        page_w_px,
        page_h_px,
    ];
    let page_rel_logical = [
        page_left_px as f32 / scale,
        page_top_px as f32 / scale,
        page_w_px as f32 / scale,
        page_h_px as f32 / scale,
    ];
    *PAGE_AREA.lock() = Some(PageArea {
        window_screen_px,
        window_bounds,
        page_screen_px,
        page_rel_logical,
    });
}

/// Computes exact physical-pixel WebView2 bounds and applies visibility for all tabs.
pub fn sync_webview_bounds(win: &BrowserWindow, window: &Window, cx: &App) {
    // Size the page for where the panels are going, not where they are mid-slide: resizing it on
    // every animation frame made the page lay itself out again and again.
    let sidebar_w = win.sidebar_width_spring.target();
    let drawer_w = win.drawer_width_spring.target();
    let find_h = win.find_bar_height_spring.target();
    let top_bar_h = win.top_bar_height_spring.target();
    let inline_peek_open = win.controller.read(cx).inline_peek.is_some();
    #[cfg(windows)]
    if !inline_peek_open {
        record_page_area(win, sidebar_w, drawer_w, find_h, top_bar_h, window, cx);
    }
    let ctrl = win.controller.read(cx);
    // The floated PiP view is positioned by its own window.
    let set_bounds = |tid, rect, visible| {
        if !ctrl.is_pip_tab(tid) {
            ctrl.engine.set_bounds(tid, rect, visible);
        }
    };
    let data = &ctrl.data;
    // First-time setup owns the whole window.
    if let Some(setup) = ctrl.setup_tab.filter(|&t| ctrl.engine.has_view(t)) {
        for &tab_id in data.tabs.keys() {
            if tab_id != setup && ctrl.engine.has_view(tab_id) {
                set_bounds(tab_id, arona_engine::WebRect::default(), false);
            }
        }
        let vp = window.viewport_size();
        let scale = window.scale_factor();
        let rect = arona_engine::WebRect {
            x: 0,
            y: 0,
            width: (f32::from(vp.width) * scale).round().max(1.0) as i32,
            height: (f32::from(vp.height) * scale).round().max(1.0) as i32,
        };
        set_bounds(setup, rect, true);
        return;
    }
    // In-window Peek owns the foreground over a frosted backdrop of the underlying tab.
    if let Some(peek) = ctrl.inline_peek.as_ref() {
        for &tab_id in data.tabs.keys() {
            if ctrl.engine.has_view(tab_id) {
                set_bounds(tab_id, arona_engine::WebRect::default(), false);
            }
        }
        let vp = window.viewport_size();
        let scale = window.scale_factor();
        let card = crate::peek_window::compute_inline_peek_rect(
            f32::from(vp.width),
            f32::from(vp.height),
        );
        let rect = crate::peek_window::inline_peek_webview_rect(card, scale);
        if !ctrl.engine.has_view(peek.tab_id)
            && let Some(hwnd) = hwnd_from_window(window)
            && let Some(session) = ctrl.peek_sessions.get(&peek.tab_id)
        {
            let profile = data.active_profile().clone();
            let bg_rgb = data
                .active_space()
                .map(|s| s.theme.frame_bg)
                .unwrap_or(0x101324);
            let init_script = ctrl.build_init_script_for_url(&session.url);
            let cfg = arona_engine::WebViewConfig {
                tab_id: peek.tab_id,
                profile_name: profile.webview_profile,
                incognito: profile.incognito,
                initial_url: session.url.clone(),
                bg_rgb,
                init_script,
            };
            let _ = ctrl.engine.create_view(hwnd, cfg);
        }
        ctrl.engine.set_bounds(peek.tab_id, rect, true);
        return;
    }
    let active_is_easels = data
        .active_tab()
        .is_some_and(|t| is_easels_url(&t.url) || is_history_url(&t.url));
    if ctrl.settings_page_open || ctrl.downloads_page_open || active_is_easels {
        for &tab_id in data.tabs.keys() {
            if ctrl.engine.has_view(tab_id) {
                set_bounds(tab_id, arona_engine::WebRect::default(), false);
            }
        }
        return;
    }
    let visible_ids = data.visible_tab_ids();
    let is_internal = |tab_id| {
        data.tabs
            .get(&tab_id)
            .is_some_and(|t| is_internal_page_url(&t.url))
    };

    for &tab_id in data.tabs.keys() {
        if (!visible_ids.contains(&tab_id) || is_internal(tab_id)) && ctrl.engine.has_view(tab_id) {
            set_bounds(tab_id, arona_engine::WebRect::default(), false);
        }
    }

    if visible_ids.is_empty() || visible_ids.iter().all(|&id| is_internal(id)) {
        return;
    }

    let vp = window.viewport_size();
    let scale = window.scale_factor();
    let vp_w = f32::from(vp.width);
    let vp_h = f32::from(vp.height);

    let is_split = visible_ids.len() >= 2;
    let effective_sb = if sidebar_w <= 2.0 { 0.0 } else { sidebar_w };
    let left_pad = left_bezel_pad(effective_sb);
    let effective_dr = if drawer_w <= 2.0 { 0.0 } else { drawer_w };
    let save_h = if ctrl.active_pending_password_save().is_some() {
        SAVE_BAR_HEIGHT
    } else {
        0.0
    };
    let top_pad = top_bar_h.max(BEZEL_PAD);
    let top_y =
        top_pad + find_h + save_h + if is_split { SPLIT_PANE_HEADER_HEIGHT } else { 0.0 };
    let drag_split_reserve: f32 = win.drag_split_spring.target().clamp(0.0, 140.0);
    let left_x = effective_sb + left_pad;
    let right_x = (vp_w - effective_dr - drag_split_reserve.max(BEZEL_PAD)).max(left_x);
    let avail_w = (right_x - left_x).max(0.0);
    let avail_h = (vp_h - BEZEL_PAD - top_y).max(0.0);

    if avail_w < 8.0 || avail_h < 8.0 {
        for tab_id in visible_ids {
            set_bounds(tab_id, arona_engine::WebRect::default(), false);
        }
        return;
    }

    if !is_split {
        let tid = visible_ids[0];
        let rect = arona_engine::WebRect {
            x: (left_x * scale).round() as i32,
            y: (top_y * scale).round() as i32,
            width: (avail_w * scale).round().max(1.0) as i32,
            height: (avail_h * scale).round().max(1.0) as i32,
        };
        set_bounds(tid, rect, true);
        return;
    }

    let ratios = data
        .active_space()
        .and_then(|s| s.split.as_ref())
        .map(|sp| sp.ratios.clone())
        .unwrap_or_else(|| vec![1.0 / visible_ids.len() as f32; visible_ids.len()]);

    let total_dividers = SPLIT_DIVIDER_WIDTH * (visible_ids.len().saturating_sub(1)) as f32;
    let usable_w = (avail_w - total_dividers).max(0.0);
    let mut cur_x = left_x;

    for (idx, &tid) in visible_ids.iter().enumerate() {
        let ratio = ratios.get(idx).copied().unwrap_or(1.0 / visible_ids.len() as f32);
        let pane_w = usable_w * ratio;
        if is_internal(tid) {
            if ctrl.engine.has_view(tid) {
                set_bounds(tid, arona_engine::WebRect::default(), false);
            }
        } else {
            let rect = arona_engine::WebRect {
                x: (cur_x * scale).round() as i32,
                y: (top_y * scale).round() as i32,
                width: (pane_w * scale).round().max(1.0) as i32,
                height: (avail_h * scale).round().max(1.0) as i32,
            };
            set_bounds(tid, rect, true);
        }
        cur_x += pane_w + SPLIT_DIVIDER_WIDTH;
    }
}

/// Renders the frameless top window chrome bar with smooth spring height collapse.
pub fn render_top_bar(
    win: &BrowserWindow,
    top_bar_h: f32,
    frame_bg: ColorRgba,
    accent: ColorRgba,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    if top_bar_h <= 0.5 {
        return div()
            .w_full()
            .h(px(0.))
            .opacity(0.0)
            .overflow_hidden()
            .invisible()
            .into_any_element();
    }
    let (
        theme,
        sidebar_collapsed,
        active_tab,
        active_is_fav,
        zap_active,
        settings_page_open,
        downloads_page_open,
        settings_section,
        nav_vis,
        fav_vis,
        split_vis,
        find_vis,
        devtools_vis,
        show_reader,
        show_screenshot,
        extensions_vis,
        settings_vis,
        enabled_extensions,
    ) = {
        let ctrl = win.controller.read(cx);
        let data = &ctrl.data;
        let space = data.active_space();
        let theme = space
            .map(|s| s.theme.clone())
            .unwrap_or_else(|| SpaceTheme::presets()[0].clone());
        let active_tab = data.active_tab().cloned();
        let active_is_fav = active_tab.as_ref().is_some_and(|t| data.is_favorite(t.id));
        let active_profile_id = data.active_profile().id;
        let enabled_extensions: Vec<(
            String,
            String,
            Option<Arc<Image>>,
            bool,
            bool,
            bool,
            Option<String>,
            Option<u32>,
        )> = data
            .extensions_for_profile(active_profile_id)
            .into_iter()
            .filter(|ext| ext.enabled)
            .map(|ext| {
                (
                    ext.runtime_id.clone(),
                    ext.name.clone(),
                    ctrl.extension_icons.get(&ext.runtime_id).cloned(),
                    ext.pinned_to_toolbar,
                    ext.default_popup.is_some(),
                    ext.options_page.is_some(),
                    ext.badge_text.clone(),
                    ext.badge_color,
                )
            })
            .collect();
        // Request Logger events cost per-request allocations + main-loop wakeups, so the engine
        // only emits them while the Logger page is on screen (cheap atomic store per render).
        ctrl.engine.set_network_logging(
            ctrl.settings_page_open && ctrl.settings_section == SettingsSection::AdblockLogger,
        );
        (
            theme,
            data.sidebar_collapsed,
            active_tab,
            active_is_fav,
            ctrl.zap_mode_active,
            ctrl.settings_page_open,
            ctrl.downloads_page_open,
            ctrl.settings_section,
            data.is_top_bar_item_visible(TopBarItem::Navigation),
            data.is_top_bar_item_visible(TopBarItem::Favorite),
            data.is_top_bar_item_visible(TopBarItem::SplitView),
            data.is_top_bar_item_visible(TopBarItem::FindInPage),
            data.is_top_bar_item_visible(TopBarItem::DevTools),
            data.is_top_bar_item_visible(TopBarItem::ReaderMode),
            data.is_top_bar_item_visible(TopBarItem::Screenshot),
            data.is_top_bar_item_visible(TopBarItem::Extensions),
            data.is_top_bar_item_visible(TopBarItem::Settings),
            enabled_extensions,
        )
    };
    let ext_menu_entries: Vec<(String, String, bool, bool)> = enabled_extensions
        .iter()
        .map(|(id, name, _, _, has_popup, has_options, _, _)| {
            (id.clone(), name.clone(), *has_popup, *has_options)
        })
        .collect();
    let hover_bg = subtle_white(0.08);
    let accent_gpui = to_gpui_rgba(accent);
    let frame_gpui = to_gpui_rgba(frame_bg);
    let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.border, theme.text_primary);

    let site_info_url = if settings_page_open {
        "arona://settings".to_owned()
    } else if downloads_page_open {
        "arona://downloads".to_owned()
    } else {
        active_tab
            .as_ref()
            .map(|t| t.url.clone())
            .unwrap_or_else(|| "arona://newtab".to_owned())
    };
    let (site_svg, site_fallback, site_color, site_tip): (
        Option<&'static [u8]>,
        &'static str,
        Rgba,
        &'static str,
    ) = {
        let lower = site_info_url.trim().to_ascii_lowercase();
        if lower.starts_with("https://") {
            (
                Some(CTRL_SECURE_SVG),
                "",
                hex_rgba(theme.text_muted, 0.88),
                "Site Info & Permissions (HTTPS)",
            )
        } else if lower.starts_with("arona://") || lower.starts_with("about:") {
            (
                Some(CTRL_SETTINGS_SVG),
                "",
                hex_rgba(theme.text_muted, 0.9),
                "Arona Internal Page · Site Info",
            )
        } else {
            (
                None,
                "⚠",
                hex_rgba(theme.text_muted, 0.9),
                "Not Secure (HTTP) · Site Info & Permissions",
            )
        }
    };
    let active_is_web = !settings_page_open
        && !downloads_page_open
        && active_tab
            .as_ref()
            .is_some_and(|t| !is_internal_page_url(&t.url));

    // Ad blocker shield on web pages: (paused for this site, requests blocked on this tab).
    let shield = active_tab.as_ref().filter(|_| active_is_web).and_then(|t| {
        let ctrl = win.controller.read(cx);
        let host = arona_core::url_util::extract_host(&t.url)?;
        let paused = !ctrl.data.active_profile().adblock_enabled
            || ctrl.is_adblock_disabled_for_host(&host);
        Some((paused, ctrl.blocked_count_for_tab(t.id)))
    });
    let shield_btn = |id: &'static str, paused: bool, blocked: usize, cx: &mut Context<BrowserWindow>| {
        let color = if paused {
            hex_rgba(theme.text_muted, 0.75)
        } else {
            hex_rgba(theme.accent, 1.0)
        };
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .h(px(24.))
            .px_1p5()
            .rounded_md()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .text_size(px(11.))
            .text_color(color)
            .tooltip(tip(if paused {
                "Ad blocker is off here · click to change"
            } else {
                "Ad blocker is on · click for details"
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let pos = ev.position;
                    this.controller
                        .update(cx, |c, cx| c.open_site_info_popover(pos, cx));
                }),
            )
            .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation())
            .child(
                svg()
                    .data(if paused { SHIELD_OFF_SVG } else { SHIELD_SVG })
                    .size(px(13.))
                    .text_color(color),
            )
            .when(!paused && blocked > 0, |d| {
                let text = if blocked > 999 { "999+".to_owned() } else { blocked.to_string() };
                d.child(SharedString::from(text))
            })
    };

    let top_bar_opacity = (top_bar_h / TOP_CHROME_HEIGHT).clamp(0.0, 1.0);

    let zoom_alpha = win.zoom_badge_spring.value().clamp(0.0, 1.0);
    let active_zoom_pct = (zoom_alpha > 0.02 && !settings_page_open && !downloads_page_open)
        .then(|| {
            active_tab
                .as_ref()
                .filter(|t| !is_internal_page_url(&t.url))
                .map(|t| (t.zoom * 100.0).round() as i32)
        })
        .flatten();
    let zoom_badge = |id: &'static str, pct: i32, cx: &mut Context<BrowserWindow>| {
        let non_default = pct != 100;
        div()
            .id(id)
            .flex()
            .items_center()
            .h(px(20.))
            .px(px(6.))
            .ml(px((zoom_alpha - 1.0) * 4.0))
            .rounded_md()
            .text_size(px(11.))
            .opacity(zoom_alpha)
            .cursor_pointer()
            .when(non_default, |d| {
                d.bg(hex_rgba(theme.accent, 0.16))
                    .border_1()
                    .border_color(hex_rgba(theme.accent, 0.42))
                    .text_color(hex_rgba(theme.text_primary, 0.95))
            })
            .when(!non_default, |d| {
                d.bg(subtle_white(0.05))
                    .border_1()
                    .border_color(subtle_white(0.08))
                    .text_color(hex_rgba(theme.text_muted, 0.85))
            })
            .hover(move |s| s.bg(hover_bg))
            .tooltip(tip("Click to Reset Zoom (Ctrl+0) · Ctrl+/- to adjust"))
            .child(SharedString::from(format!("{pct}%")))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.controller
                    .update(cx, |c, cx| c.set_zoom_badge_hovered(*hovered, cx));
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.controller
                    .update(cx, |c, cx| c.adjust_zoom(None, cx));
            }))
    };

    let top_bar_collapsed_mode = sidebar_collapsed && !win.sidebar_hover_reveal;
    // Top Frameless Drag & Window Controls Strip (34px, full width across content + drawer).
    // Only empty drag spacers and non-interactive title text carry WindowControlArea::Drag so button clicks always fire.
    let bar = div()
        .id("top-bar-chrome")
        .flex()
        .items_center()
        .justify_between()
        .w_full()
        .h(px(TOP_CHROME_HEIGHT))
        .px_2p5()
        .gap_2()
        .border_b_1()
        .border_color(hex_rgba(theme.border, 0.22))
        .opacity(top_bar_opacity)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .when(top_bar_collapsed_mode, |d| {
                    let can_back = active_tab.as_ref().is_some_and(|t| t.can_go_back);
                    let can_fwd = active_tab.as_ref().is_some_and(|t| t.can_go_forward);
                    let url_text = active_tab
                        .as_ref()
                        .map(|t| display_host(&t.url))
                        .unwrap_or_else(|| "Command Bar (Ctrl+T)".to_owned());

                    d.child(
                        svg_icon_btn(
                            "top-expand-sb",
                            CTRL_SIDEBAR_SVG,
                            15.0,
                            hex_rgba(theme.text_primary, 0.9),
                            hover_bg,
                        )
                        .tooltip(tip("Show Sidebar (Ctrl+S)"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.toggle_sidebar(cx));
                        })),
                    )
                    .when(nav_vis, |d| {
                        d.child(attach_top_bar_ctx(
                            svg_icon_btn(
                                "top-back",
                                CTRL_BACK_SVG,
                                15.0,
                                hex_rgba(
                                    theme.text_primary,
                                    if can_back { 1.0 } else { 0.35 },
                                ),
                                hover_bg,
                            )
                            .tooltip(tip("Back (Alt+Left)"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    if let Some(id) = c.data.active_tab_id() {
                                        c.go_back(id, cx);
                                    }
                                });
                            })),
                            Some(TopBarItem::Navigation),
                            cx,
                        ))
                        .child(attach_top_bar_ctx(
                            svg_icon_btn(
                                "top-fwd",
                                CTRL_FORWARD_SVG,
                                15.0,
                                hex_rgba(
                                    theme.text_primary,
                                    if can_fwd { 1.0 } else { 0.35 },
                                ),
                                hover_bg,
                            )
                            .tooltip(tip("Forward (Alt+Right)"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    if let Some(id) = c.data.active_tab_id() {
                                        c.go_forward(id, cx);
                                    }
                                });
                            })),
                            Some(TopBarItem::Navigation),
                            cx,
                        ))
                        .child(attach_top_bar_ctx(
                            svg_icon_btn(
                                "top-reload",
                                CTRL_RELOAD_SVG,
                                15.0,
                                hex_rgba(theme.text_muted, 1.0),
                                hover_bg,
                            )
                            .tooltip(tip("Reload (Ctrl+R)"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let c = this.controller.read(cx);
                                if let Some(id) = c.data.active_tab_id() {
                                    c.engine.reload(id);
                                }
                            })),
                            Some(TopBarItem::Navigation),
                            cx,
                        ))
                    })
                    .child({
                        let mut btn = div()
                            .id("top-site-info-col")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(px(24.))
                            .px_1p5()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .text_xs()
                            .text_color(site_color)
                            .tooltip(tip(site_tip))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let pos = ev.position;
                                    this.controller
                                        .update(cx, |c, cx| c.open_site_info_popover(pos, cx));
                                }),
                            )
                            .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation());
                        if let Some(icon_svg) = site_svg {
                            btn = btn.child(ctrl_svg(icon_svg, 14.0, site_color));
                        } else {
                            btn = btn.child(site_fallback);
                        }
                        btn
                    })
                    .when_some(shield, |d, (paused, blocked)| {
                        d.child(shield_btn("top-shield-col", paused, blocked, cx))
                    })
                    .child(
                        div()
                            .id("top-url-pill")
                            .px_2p5()
                            .py_0p5()
                            .rounded_md()
                            .bg(hex_rgba(theme.surface_bg, 0.85))
                            .text_xs()
                            .text_color(hex_rgba(theme.text_primary, 0.92))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .tooltip(tip("Edit URL / Command Bar (Ctrl+L)"))
                            .child(SharedString::from(url_text))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    let cur = c.data.active_tab().map(|t| t.url.clone()).unwrap_or_default();
                                    c.open_command_bar(cur, CommandBarMode::EditCurrentUrl, cx);
                                });
                            })),
                    )
                    .when_some(active_zoom_pct, |d, pct| {
                        d.child(zoom_badge("top-zoom-col", pct, cx))
                    })
                    .when(settings_page_open || downloads_page_open, |d| {
                        let is_dl = downloads_page_open;
                        let back_color = hex_rgba(theme.text_primary, 0.92);
                        d.child(
                            div()
                                .id("top-settings-back-col")
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(4.))
                                .px_2()
                                .h(px(26.))
                                .rounded_md()
                                .text_xs()
                                .text_color(back_color)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .active(|s| s.bg(rgba(ORBIT_GLASS_ACTIVE)))
                                .tooltip(tip("Return to Page (Esc)"))
                                .child(ctrl_svg(CTRL_BACK_SVG, 14.0, back_color))
                                .child("Back")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        if is_dl {
                                            c.close_downloads_page(cx);
                                        } else {
                                            c.close_settings_page(cx);
                                        }
                                    });
                                })),
                        )
                    })
                })
                .when(!top_bar_collapsed_mode, |d| {
                    let title = if settings_page_open {
                        format!("Settings · {}", settings_section.label())
                    } else if downloads_page_open {
                        "Downloads".to_owned()
                    } else {
                        active_tab
                            .as_ref()
                            .map(|t| t.display_title().to_owned())
                            .unwrap_or_else(|| "Arona".to_owned())
                    };
                    d.when(settings_page_open || downloads_page_open, |d| {
                        let is_dl = downloads_page_open;
                        let back_color = hex_rgba(theme.text_primary, 0.92);
                        d.child(
                            div()
                                .id("top-settings-back")
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(4.))
                                .px_2()
                                .h(px(26.))
                                .rounded_md()
                                .text_xs()
                                .text_color(back_color)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .active(|s| s.bg(rgba(ORBIT_GLASS_ACTIVE)))
                                .tooltip(tip("Return to Page (Esc)"))
                                .child(ctrl_svg(CTRL_BACK_SVG, 14.0, back_color))
                                .child("Back")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        if is_dl {
                                            c.close_downloads_page(cx);
                                        } else {
                                            c.close_settings_page(cx);
                                        }
                                    });
                                })),
                        )
                    })
                    .child({
                        let mut btn = div()
                            .id("top-site-info")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(px(24.))
                            .px_1p5()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .text_xs()
                            .when(!window.is_maximized(), |d| d.mt(px(4.)))
                            .text_color(site_color)
                            .tooltip(tip(site_tip))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let pos = ev.position;
                                    this.controller
                                        .update(cx, |c, cx| c.open_site_info_popover(pos, cx));
                                }),
                            )
                            .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation());
                        if let Some(icon_svg) = site_svg {
                            btn = btn.child(ctrl_svg(icon_svg, 14.0, site_color));
                        } else {
                            btn = btn.child(site_fallback);
                        }
                        btn
                    })
                    .when_some(shield, |d, (paused, blocked)| {
                        d.child(
                            shield_btn("top-shield", paused, blocked, cx)
                                .when(!window.is_maximized(), |d| d.mt(px(4.))),
                        )
                    })
                    .child(
                        div()
                            .when(!window.is_maximized(), |d| d.mt(px(4.)))
                            .text_xs()
                            .text_color(hex_rgba(theme.text_muted, 0.9))
                            .max_w(px(360.))
                            .truncate()
                            .window_control_area(WindowControlArea::Drag)
                            .child(SharedString::from(title)),
                    )
                    .when_some(active_zoom_pct, |d, pct| {
                        d.child(
                            zoom_badge("top-zoom-pill", pct, cx)
                                .when(!window.is_maximized(), |d| d.mt(px(4.))),
                        )
                    })
                }),
        )
        .child(
            attach_top_bar_ctx(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .when(!window.is_maximized(), |d| d.h(px(30.)).mt(px(4.)))
                    .when(window.is_maximized(), |d| d.h_full())
                    .window_control_area(WindowControlArea::Drag),
                None,
                cx,
            ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .when(zap_active, |d| {
                    d.child(
                        div()
                            .id("top-zap-badge")
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(hex_rgba(0xec4899, 0.25))
                            .border_1()
                            .border_color(hex_rgba(0xec4899, 0.8))
                            .text_xs()
                            .text_color(hex_rgba(0xfdf2f8, 1.0))
                            .cursor_pointer()
                            .child("Zap Mode On (Click to Exit)")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.toggle_zap_mode(cx));
                            })),
                    )
                })
                .when(fav_vis, |d| {
                    d.when_some(active_tab.as_ref(), |d, tab| {
                        let tid = tab.id;
                        let is_fav = active_is_fav;
                        d.child(attach_top_bar_ctx(
                            svg_icon_btn(
                                "top-fav-btn",
                                CTRL_BOOKMARK_SVG,
                                15.0,
                                if is_fav {
                                    accent_gpui
                                } else {
                                    hex_rgba(theme.text_muted, 1.0)
                                },
                                hover_bg,
                            )
                            .tooltip(tip(if is_fav {
                                "Remove from Favorites"
                            } else {
                                "Add to Favorites"
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    if c.data.is_favorite(tid) {
                                        c.demote_favorite(tid, cx);
                                    } else {
                                        c.promote_to_favorite(tid, cx);
                                    }
                                });
                            })),
                            Some(TopBarItem::Favorite),
                            cx,
                        ))
                    })
                })
                .when(split_vis, |d| {
                    d.child(attach_top_bar_ctx(
                        svg_icon_btn(
                            "top-split-btn",
                            CTRL_SPLIT_VIEW_SVG,
                            15.0,
                            hex_rgba(theme.text_muted, 1.0),
                            hover_bg,
                        )
                        .tooltip(tip("Toggle Split View (Ctrl+\\)"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.execute_action(BrowserAction::ToggleSplitView, cx);
                            });
                        })),
                        Some(TopBarItem::SplitView),
                        cx,
                    ))
                })
                .when(find_vis, |d| {
                    d.child(attach_top_bar_ctx(
                        svg_icon_btn(
                            "top-find-btn",
                            CTRL_SEARCH_SVG,
                            15.0,
                            hex_rgba(theme.text_muted, 1.0),
                            hover_bg,
                        )
                        .tooltip(tip("Find in Page (Ctrl+F)"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.execute_action(BrowserAction::ToggleFindInPage, cx);
                            });
                        })),
                        Some(TopBarItem::FindInPage),
                        cx,
                    ))
                })
                .when(devtools_vis, |d| {
                    d.child(attach_top_bar_ctx(
                        icon_btn("top-devtools-btn", "{ }", hover_bg)
                            .text_color(hex_rgba(theme.text_muted, 1.0))
                            .tooltip(tip("Developer Tools (F12)"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    c.execute_action(BrowserAction::OpenDevTools, cx);
                                });
                            })),
                        Some(TopBarItem::DevTools),
                        cx,
                    ))
                })
                .when(active_is_web && show_reader, |d| {
                    d.child(attach_top_bar_ctx(
                        svg_icon_btn(
                            "top-reader-btn",
                            CTRL_READER_SVG,
                            15.0,
                            hex_rgba(theme.text_muted, 1.0),
                            hover_bg,
                        )
                        .tooltip(tip("Reader Mode (Alt+R)"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.toggle_reader_mode(cx));
                        })),
                        Some(TopBarItem::ReaderMode),
                        cx,
                    ))
                })
                .when(active_is_web && show_screenshot, |d| {
                    d.child(attach_top_bar_ctx(
                        icon_btn("top-screenshot-btn", "📷", hover_bg)
                            .text_color(hex_rgba(theme.text_muted, 1.0))
                            .tooltip(tip("Capture Screenshot (Ctrl+Shift+S)"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .update(cx, |c, cx| c.capture_active_tab_screenshot(cx));
                            })),
                        Some(TopBarItem::Screenshot),
                        cx,
                    ))
                })
                .when(
                    !settings_page_open
                        && !downloads_page_open
                        && active_tab.as_ref().is_some_and(|t| t.is_playing_audio),
                    |d| {
                        let tid = active_tab.as_ref().map(|t| t.id);
                        d.when_some(tid, |d, tid| {
                            d.child(
                                svg_icon_btn(
                                    "top-pip-btn",
                                    CTRL_PIP_SVG,
                                    15.0,
                                    accent_gpui,
                                    hover_bg,
                                )
                                .tooltip(tip("Picture-in-Picture (Alt+P)"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.toggle_picture_in_picture(tid, cx);
                                    });
                                })),
                            )
                        })
                    },
                )
                .when(!settings_page_open && !downloads_page_open && extensions_vis, |mut d| {
                    for (
                        id,
                        name,
                        icon,
                        pinned,
                        has_popup,
                        has_options,
                        badge_text,
                        badge_color,
                    ) in enabled_extensions
                    {
                        if !pinned {
                            continue;
                        }
                        let ext_id = id.clone();
                        let badge = badge_text
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| (s.to_owned(), badge_color.unwrap_or(theme.accent)));
                        let btn = div()
                            .id(SharedString::from(format!("top-ext-{id}")))
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(26.))
                            .h(px(26.))
                            .rounded_md()
                            .text_xs()
                            .text_color(hex_rgba(theme.text_primary, 0.94))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .tooltip(text_tooltip(
                                name,
                                theme.sidebar_bg,
                                theme.border,
                                theme.text_primary,
                            ))
                            .child(match icon {
                                Some(img_arc) => img(img_arc)
                                    .w(px(16.))
                                    .h(px(16.))
                                    .rounded(px(3.))
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element(),
                                None => ctrl_svg(
                                    CTRL_EXTENSIONS_SVG,
                                    15.0,
                                    hex_rgba(theme.text_primary, 0.94),
                                )
                                .into_any_element(),
                            })
                            .when_some(badge, |d, (b_text, b_color)| {
                                d.child(
                                    div()
                                        .absolute()
                                        .bottom(px(-2.))
                                        .right(px(-2.))
                                        .px(px(4.))
                                        .h(px(13.))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(hex_rgba(b_color, 0.96))
                                        .text_size(px(9.))
                                        .line_height(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hex_rgba(0xffffff, 1.0))
                                        .child(SharedString::from(b_text)),
                                )
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let target_id = ext_id.clone();
                                this.controller.update(cx, |c, cx| {
                                    if has_popup {
                                        c.open_extension_popup(target_id, cx);
                                    } else if has_options {
                                        c.open_extension_options(target_id, cx);
                                    } else {
                                        c.open_settings_page(Some(SettingsSection::Extensions), cx);
                                    }
                                });
                            }));
                        d = d.child(attach_top_bar_ctx(
                            btn,
                            Some(TopBarItem::Extensions),
                            cx,
                        ));
                    }

                    let store_install_url = active_tab
                        .as_ref()
                        .filter(|t| {
                            arona_core::extensions::parse_store_extension_target(&t.url).is_some()
                        })
                        .map(|t| t.url.clone());
                    if let Some(store_url) = store_install_url {
                        d = d.child(
                            div()
                                .id("top-ext-store-install-btn")
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .h(px(24.))
                                .px(px(8.))
                                .rounded_md()
                                .bg(hex_rgba(theme.accent, 0.22))
                                .border_1()
                                .border_color(hex_rgba(theme.accent, 0.55))
                                .text_xs()
                                .text_color(hex_rgba(theme.text_primary, 0.98))
                                .cursor_pointer()
                                .hover(move |s| s.bg(hex_rgba(theme.accent, 0.34)))
                                .tooltip(tip("Install this extension into Arona"))
                                .child(ctrl_svg(
                                    CTRL_EXTENSIONS_SVG,
                                    14.0,
                                    hex_rgba(theme.text_primary, 0.98),
                                ))
                                .child("Install")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let url = store_url.clone();
                                    this.controller.update(cx, |c, cx| {
                                        c.install_extension_from_store_input(url, cx);
                                    });
                                })),
                        );
                    }

                    let menu_entries = ext_menu_entries;
                    d.child(attach_top_bar_ctx(
                        div()
                            .id("top-extensions-btn")
                            .flex()
                            .items_center()
                            .justify_center()
                            .px_2()
                            .h(px(26.))
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .tooltip(tip("Extensions"))
                            .child(ctrl_svg(
                                CTRL_EXTENSIONS_SVG,
                                15.0,
                                hex_rgba(theme.text_muted, 1.0),
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let pos = ev.position;
                                    let items = build_extensions_menu(&menu_entries);
                                    this.controller
                                        .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
                                }),
                            ),
                        Some(TopBarItem::Extensions),
                        cx,
                    ))
                })
                .when(settings_vis, |d| {
                    d.child(attach_top_bar_ctx(
                        svg_icon_btn(
                            "top-settings-btn",
                            CTRL_SETTINGS_SVG,
                            15.0,
                            hex_rgba(theme.text_muted, 1.0),
                            hover_bg,
                        )
                        .when(settings_page_open, |d| {
                            d.bg(hex_rgba(theme.accent, 0.25))
                        })
                        .tooltip(tip("Settings Page (Ctrl+,)"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.toggle_settings_page(None, cx);
                            });
                        })),
                        Some(TopBarItem::Settings),
                        cx,
                    ))
                })
                .child(div().w(px(6.)))
                .child(
                    svg_icon_btn(
                        "win-min",
                        CTRL_MINIMIZE_SVG,
                        14.0,
                        hex_rgba(theme.text_muted, 1.0),
                        hover_bg,
                    )
                    .tooltip(tip("Minimize"))
                    .on_click(|_, window, _| window.minimize_window()),
                )
                .child(
                    svg_icon_btn(
                        "win-max",
                        if window.is_maximized() {
                            CTRL_RESTORE_SVG
                        } else {
                            CTRL_MAXIMIZE_SVG
                        },
                        14.0,
                        hex_rgba(theme.text_muted, 1.0),
                        hover_bg,
                    )
                    .tooltip(tip(if window.is_maximized() {
                        "Restore"
                    } else {
                        "Maximize"
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if let Some(hwnd) = hwnd_from_window(window) {
                            this.controller.read(cx).engine.toggle_maximize(hwnd);
                        } else {
                            window.zoom_window();
                        }
                    })),
                )
                .child(
                    svg_icon_btn(
                        "win-close",
                        CTRL_CLOSE_WINDOW_SVG,
                        14.0,
                        hex_rgba(theme.text_primary, 0.9),
                        hex_rgba(0xef4444, 0.78),
                    )
                    .tooltip(tip("Close Window"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.controller.update(cx, |c, _| c.force_save());
                        window.remove_window();
                    })),
                ),
        );

    let is_pure_black_top = frame_bg.r < 0.01 && frame_bg.g < 0.01 && frame_bg.b < 0.01;
    let top_bar_bg = if is_pure_black_top {
        frame_gpui
    } else {
        to_gpui_rgba(frame_bg.with_alpha(0.32))
    };

    div()
        .w_full()
        .h(px(top_bar_h))
        .flex_none()
        .overflow_hidden()
        .bg(top_bar_bg)
        .child(bar)
        .into_any_element()
}

pub fn render_content_body(
    win: &mut BrowserWindow,
    find_h: f32,
    frame_bg: ColorRgba,
    accent: ColorRgba,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (
        theme,
        active_tab,
        show_new_tab_page,
        split,
        split_hosts,
        env_error,
        active_view_live,
        split_view_live,
        settings_page_open,
        downloads_page_open,
        pending_save,
    ) = {
        let ctrl = win.controller.read(cx);
        let data = &ctrl.data;
        let space = data.active_space();
        let theme = space
            .map(|s| s.theme.clone())
            .unwrap_or_else(|| SpaceTheme::presets()[0].clone());
        let active_tab = data.active_tab().cloned();
        let visible_ids = data.visible_tab_ids();
        let show_new_tab_page = visible_ids.is_empty()
            || (visible_ids.len() == 1
                && data
                    .tabs
                    .get(&visible_ids[0])
                    .is_some_and(|t| is_new_tab_url(&t.url)));
        let split = space.and_then(|s| s.split.clone());
        let split_hosts: Vec<String> = split
            .as_ref()
            .map(|sp| {
                sp.panes
                    .iter()
                    .map(|tid| {
                        data.tabs
                            .get(tid)
                            .map(|t| display_host(&t.url))
                            .unwrap_or_else(|| "Tab".to_owned())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let active_view_live = active_tab
            .as_ref()
            .is_some_and(|t| ctrl.engine.is_view_live(t.id));
        let split_view_live: Vec<bool> = split
            .as_ref()
            .map(|sp| sp.panes.iter().map(|id| ctrl.engine.is_view_live(*id)).collect())
            .unwrap_or_default();
        (
            theme,
            active_tab,
            show_new_tab_page,
            split,
            split_hosts,
            ctrl.environment_error.clone(),
            active_view_live,
            split_view_live,
            ctrl.settings_page_open,
            ctrl.downloads_page_open,
            ctrl.active_pending_password_save().cloned(),
        )
    };
    let hover_bg = subtle_white(0.08);
    let accent_gpui = to_gpui_rgba(accent);
    let frame_gpui = to_gpui_rgba(frame_bg);
    let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.border, theme.text_primary);

    let effective_sb = if win.sidebar_width_spring.value() <= 2.0 {
        0.0
    } else {
        win.sidebar_width_spring.value()
    };
    let left_pad = left_bezel_pad(effective_sb);
    let effective_dr = if win.drawer_width_spring.value() <= 2.0 {
        0.0
    } else {
        win.drawer_width_spring.value()
    };
    let avail_w =
        (f32::from(window.viewport_size().width) - effective_sb - effective_dr - left_pad - BEZEL_PAD)
            .max(0.0);

    let active_is_history = active_tab
        .as_ref()
        .is_some_and(|t| is_history_url(&t.url));
    let active_is_easels = active_tab
        .as_ref()
        .is_some_and(|t| is_easels_url(&t.url));
    let full_internal_open =
        settings_page_open || downloads_page_open || active_is_easels || active_is_history;

    // 1. Spring-Animated Find-in-Page Bar (opaque backing so transparent window never bleeds through)
    let find_bar = if !full_internal_open && find_h > 1.0 {
        let find_alpha = (find_h / 42.0).clamp(0.0, 1.0);
        Some(
            div()
                .w_full()
                .h(px(find_h))
                .flex_none()
                .overflow_hidden()
                .bg(hex_rgba(theme.sidebar_bg, 0.96))
                .border_b_1()
                .border_color(gpui::rgba(ORBIT_STROKE))
                .shadow(vec![orbit_edge_highlight()])
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .w_full()
                        .h(px(42.))
                        .px(px(12.))
                        .opacity(find_alpha)
                        .child(div().w(px(280.)).child(win.find_input.clone()))
                        .child(
                            icon_btn("find-prev", "↑", hover_bg)
                                .tooltip(tip("Previous match"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    let q = this.find_input.read(cx).text().to_owned();
                                    let c = this.controller.read(cx);
                                    if let Some(tid) = c.data.active_tab_id() {
                                        c.engine.find_in_page(tid, &q, false);
                                    }
                                })),
                        )
                        .child(
                            icon_btn("find-next", "↓", hover_bg)
                                .tooltip(tip("Next match"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    let q = this.find_input.read(cx).text().to_owned();
                                    let c = this.controller.read(cx);
                                    if let Some(tid) = c.data.active_tab_id() {
                                        c.engine.find_in_page(tid, &q, true);
                                    }
                                })),
                        )
                        .child(
                            svg_icon_btn(
                                "find-close",
                                CTRL_CLOSE_TAB_SVG,
                                14.0,
                                hex_rgba(theme.text_muted, 0.95),
                                hover_bg,
                            )
                            .tooltip(tip("Close Find Bar (Esc)"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    c.find_bar_open = false;
                                    if let Some(tid) = c.data.active_tab_id() {
                                        c.engine.clear_find(tid);
                                    }
                                    cx.notify();
                                });
                            })),
                        ),
                ),
        )
    } else {
        None
    };

    // 2. Split View Pane Header Row + Interactive Divider Strip
    let split_headers = (!full_internal_open)
        .then(|| split.as_ref().filter(|sp| sp.panes.len() >= 2))
        .flatten()
        .map(|sp| {
        let total_dividers = SPLIT_DIVIDER_WIDTH * (sp.panes.len().saturating_sub(1)) as f32;
        let usable_w = (avail_w - total_dividers).max(0.0);
        let mut children: Vec<AnyElement> = Vec::new();
        for (idx, &tid) in sp.panes.iter().enumerate() {
            let ratio = sp.ratios.get(idx).copied().unwrap_or(0.5);
            let pane_w = usable_w * ratio;
            let is_focused = sp.focused_pane == idx;
            let host = split_hosts
                .get(idx)
                .cloned()
                .unwrap_or_else(|| "Tab".to_owned());

            children.push(
                div()
                    .id(SharedString::from(format!("split-hdr-{idx}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(SPLIT_PANE_HEADER_HEIGHT))
                    .px_2()
                    .w(px(pane_w))
                    .flex_none()
                    .overflow_hidden()
                    .bg(if is_focused {
                        hex_rgba(theme.surface_bg, 0.92)
                    } else {
                        hex_rgba(theme.sidebar_bg, 0.85)
                    })
                    .border_b_2()
                    .border_color(if is_focused {
                        accent_gpui
                    } else {
                        hex_rgba(theme.border, 0.45)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.data.focus_split_pane(idx);
                            c.engine.focus_view(tid);
                            c.mark_dirty(cx);
                            cx.notify();
                        });
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .overflow_hidden()
                            .child(
                                div()
                                    .w(px(6.))
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(if is_focused {
                                        accent_gpui
                                    } else {
                                        hex_rgba(theme.text_muted, 0.4)
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(hex_rgba(theme.text_primary, 0.92))
                                    .truncate()
                                    .child(SharedString::from(format!(
                                        "{host} ({}%)",
                                        (ratio * 100.0).round() as i32
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .when(idx == 0, |d| {
                                d.child(
                                    icon_btn(
                                        SharedString::from(format!("split-swap-{idx}")),
                                        "⇄",
                                        hover_bg,
                                    )
                                    .tooltip(tip("Swap Split Panes"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.controller.update(cx, |c, cx| {
                                            c.execute_action(BrowserAction::SwapSplitPanes, cx);
                                        });
                                    })),
                                )
                            })
                            .child(
                                svg_icon_btn(
                                    SharedString::from(format!("split-close-{idx}")),
                                    CTRL_CLOSE_TAB_SVG,
                                    14.0,
                                    hex_rgba(theme.text_muted, 0.95),
                                    hover_bg,
                                )
                                .tooltip(tip("Close Split Pane"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.controller.update(cx, |c, cx| {
                                        c.data.close_split_pane(tid);
                                        c.mark_dirty(cx);
                                        cx.notify();
                                    });
                                })),
                            ),
                    )
                    .into_any_element(),
            );

            if idx + 1 < sp.panes.len() {
                children.push(
                    div()
                        .id(SharedString::from(format!("split-div-{idx}")))
                        .w(px(SPLIT_DIVIDER_WIDTH))
                        .h(px(SPLIT_PANE_HEADER_HEIGHT))
                        .bg(hex_rgba(theme.border, 0.7))
                        .cursor_ew_resize()
                        .hover(|s| s.bg(accent_gpui))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                                this.dragging_split_divider = Some(idx);
                                this.split_drag_start_x = f32::from(ev.position.x);
                            }),
                        )
                        .into_any_element(),
                );
            }
        }

        div()
            .flex()
            .items_center()
            .w_full()
            .bg(frame_gpui)
            .pl(px(left_pad))
            .pr(px(BEZEL_PAD))
            .children(children)
    });

    // 3. Web Viewport Cutout (transparent for live Chromium HWNDs so DirectComposition never occludes them)
    //    or Full-Viewport Settings / New Tab Page with a subtle minimal tab-switch settle.
    let switch_t = win.tab_switch_spring.value().clamp(0.0, 1.0);
    let switch_opacity = 0.82 + 0.18 * switch_t;
    let switch_offset_y = (1.0 - switch_t) * 3.0;
    let inner_viewport = if settings_page_open {
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .opacity(switch_opacity)
            .pt(px(switch_offset_y))
            .child(render_settings_page(win, frame_bg, accent, window, cx))
            .into_any_element()
    } else if downloads_page_open {
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .opacity(switch_opacity)
            .pt(px(switch_offset_y))
            .child(render_downloads_page(win, frame_bg, accent, window, cx))
            .into_any_element()
    } else if active_is_history {
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .opacity(switch_opacity)
            .pt(px(switch_offset_y))
            .child(crate::history_page::render_history_page(
                win, frame_bg, accent, window, cx,
            ))
            .into_any_element()
    } else if active_is_easels {
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .opacity(switch_opacity)
            .pt(px(switch_offset_y))
            .child(crate::easels_page::render_easels_page(
                win, frame_bg, accent, window, cx,
            ))
            .into_any_element()
    } else if let Some(err) = env_error {
        div()
            .flex_1()
            .h_full()
            .bg(hex_rgba(theme.frame_bg, 1.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .p_6()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hex_rgba(theme.text_primary, 0.96))
                    .child("Browser engine couldn't start"),
            )
            .child(
                div()
                    .max_w(px(460.))
                    .text_xs()
                    .text_color(hex_rgba(0xfca5a5, 0.92))
                    .child(SharedString::from(err)),
            )
            .child(
                div()
                    .id("env-error-retry")
                    .px(px(12.))
                    .py(px(6.))
                    .rounded_md()
                    .bg(hex_rgba(theme.accent, 0.22))
                    .border_1()
                    .border_color(hex_rgba(theme.accent, 0.55))
                    .text_xs()
                    .text_color(hex_rgba(theme.text_primary, 0.98))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hex_rgba(theme.accent, 0.34)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.environment_error = None;
                            c.engine.start_initialize();
                            cx.notify();
                        });
                    }))
                    .child("Retry Engine"),
            )
            .into_any_element()
    } else if show_new_tab_page {
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .opacity(switch_opacity)
            .pt(px(switch_offset_y))
            .child(crate::new_tab_page::render_new_tab_page(
                win, frame_bg, accent, cx,
            ))
            .into_any_element()
    } else if let Some(sp) = split.as_ref().filter(|s| s.panes.len() >= 2) {
        let total_dividers = SPLIT_DIVIDER_WIDTH * (sp.panes.len().saturating_sub(1)) as f32;
        let usable_w = (avail_w - total_dividers).max(0.0);
        let mut pane_els: Vec<AnyElement> = Vec::new();
        for (idx, _) in sp.panes.iter().enumerate() {
            let ratio = sp.ratios.get(idx).copied().unwrap_or(0.5);
            let pane_w = usable_w * ratio;
            let live = split_view_live.get(idx).copied().unwrap_or(false);
            pane_els.push(
                div()
                    .w(px(pane_w))
                    .h_full()
                    .flex_none()
                    .when(!live, |d| {
                        d.bg(frame_gpui)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(hex_rgba(theme.text_muted, 0.9))
                            .child("Loading pane...")
                    })
                    .into_any_element(),
            );
            if idx + 1 < sp.panes.len() {
                pane_els.push(
                    div()
                        .id(SharedString::from(format!("split-body-div-{idx}")))
                        .w(px(SPLIT_DIVIDER_WIDTH))
                        .h_full()
                        .flex_none()
                        .bg(frame_gpui)
                        .cursor_ew_resize()
                        .hover(|s| s.bg(accent_gpui))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                                this.dragging_split_divider = Some(idx);
                                this.split_drag_start_x = f32::from(ev.position.x);
                            }),
                        )
                        .into_any_element(),
                );
            }
        }
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .children(pane_els)
            .into_any_element()
    } else if active_tab.is_some() {
        div()
            .flex_1()
            .h_full()
            .when(!active_view_live, |d| {
                d.bg(frame_gpui)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(hex_rgba(theme.text_muted, 0.9))
                    .child("Loading page...")
            })
            .into_any_element()
    } else {
        crate::new_tab_page::render_new_tab_page(win, frame_bg, accent, cx)
    };

    let top_bar_h = win.top_bar_height_spring.value();
    let effective_top_bar_h = if top_bar_h <= 0.5 { 0.0 } else { top_bar_h };
    let top_bezel_h = (BEZEL_PAD - effective_top_bar_h).max(0.0);
    let top_bezel = (top_bezel_h > 0.25).then(|| {
        div()
            .h(px(top_bezel_h))
            .w_full()
            .flex_none()
            .bg(frame_gpui)
    });
    let viewport_area = div()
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
                .when(left_pad > 0.5, |d| {
                    d.child(div().w(px(left_pad)).h_full().flex_none().bg(frame_gpui))
                })
                .child(inner_viewport)
                .child(div().w(px(BEZEL_PAD)).h_full().flex_none().bg(frame_gpui)),
        )
        .child(div().h(px(BEZEL_PAD)).w_full().flex_none().bg(frame_gpui));

    let save_bar = if !full_internal_open {
        pending_save.map(|save| {
            let prompt = if save.username.trim().is_empty() {
                format!("🔑 Save password for {}?", save.host)
            } else if save.is_update {
                format!("🔑 Update password for {} ({})?", save.host, save.username)
            } else {
                format!("🔑 Save password for {} ({})?", save.host, save.username)
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .w_full()
                .h(px(SAVE_BAR_HEIGHT))
                .flex_none()
                .px(px(14.))
                .bg(hex_rgba(theme.sidebar_bg, 0.98))
                .border_b_1()
                .border_color(hex_rgba(theme.border, 0.55))
                .child(
                    div()
                        .text_xs()
                        .text_color(hex_rgba(theme.text_primary, 0.96))
                        .truncate()
                        .child(SharedString::from(prompt)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_none()
                        .child(
                            div()
                                .id("save-pw-confirm")
                                .px(px(12.))
                                .py(px(4.))
                                .rounded_md()
                                .bg(hex_rgba(theme.accent, 0.28))
                                .border_1()
                                .border_color(hex_rgba(theme.accent, 0.78))
                                .text_xs()
                                .text_color(hex_rgba(theme.text_primary, 1.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(hex_rgba(theme.accent, 0.42)))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.save_pending_password(cx));
                                }))
                                .child(if save.is_update { "Update" } else { "Save" }),
                        )
                        .child(
                            div()
                                .id("save-pw-dismiss")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded_md()
                                .bg(hex_rgba(theme.surface_bg, 0.85))
                                .border_1()
                                .border_color(hex_rgba(theme.border, 0.6))
                                .text_xs()
                                .text_color(hex_rgba(theme.text_muted, 0.95))
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.dismiss_pending_password(cx));
                                }))
                                .child("Not Now"),
                        ),
                )
        })
    } else {
        None
    };

    let drag_split_w = win.drag_split_spring.value().clamp(0.0, 140.0);
    let drag_split_alpha = (drag_split_w / 140.0).clamp(0.0, 1.0);

    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .h_full()
        .overflow_hidden()
        .children(top_bezel)
        .children(find_bar)
        .children(save_bar)
        .children(split_headers)
        .child(viewport_area)
        .when(
            drag_split_w > 1.0 && !settings_page_open && !downloads_page_open,
            |d| {
                let accent_hex = theme.accent;
                let text_primary = theme.text_primary;
                d.child(
                    div()
                        .id("content-split-drop-zone")
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(px(drag_split_w))
                        .overflow_hidden()
                        .opacity(drag_split_alpha)
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_1p5()
                        .bg(hex_rgba(accent_hex, 0.10))
                        .border_l_2()
                        .border_color(hex_rgba(accent_hex, 0.45))
                        .drag_over::<DraggedTab>(move |style, _, _, _| {
                            style
                                .bg(hex_rgba(accent_hex, 0.24))
                                .border_color(hex_rgba(accent_hex, 0.92))
                        })
                        .on_drop::<DraggedTab>(cx.listener(|this, dragged: &DraggedTab, _, cx| {
                            let tid = dragged.tab_id;
                            this.controller.update(cx, |ctrl, cx| {
                                ctrl.toggle_split_with_tab(Some(tid), cx);
                            });
                            this.clear_tab_drag(cx);
                        }))
                        .child(
                            div()
                                .w(px(34.))
                                .h(px(34.))
                                .rounded_lg()
                                .bg(hex_rgba(accent_hex, 0.22))
                                .border_1()
                                .border_color(hex_rgba(accent_hex, 0.55))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(ctrl_svg(
                                    CTRL_SPLIT_VIEW_SVG,
                                    18.0,
                                    hex_rgba(text_primary, 0.96),
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(hex_rgba(text_primary, 0.92))
                                .child("Drop to Split"),
                        ),
                )
            },
        )
        .into_any_element()
}
