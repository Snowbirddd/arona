//! Content viewport: frameless top window bar, Find-in-Page bar, Split View headers/dividers,
//! empty state, and physical-pixel WebView2 bounds synchronization.

use arona_ui_kit::motion::{Tactile as _, arrive, glide, glide_scope};
use std::sync::Arc;

use arona_core::url_util::{
    display_host, is_easels_url, is_history_url, is_internal_page_url, is_new_tab_url,
};
use arona_core::{BrowserAction, SpaceTheme, ToolbarLayout, TopBarItem};
use arona_motion::{ColorRgba, Tween};
use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, Image, InteractiveElement, MouseButton,
    MouseDownEvent, ObjectFit, ParentElement, Rgba, SharedString, StatefulInteractiveElement,
    Styled, Window, WindowControlArea, div, img, prelude::*, px, svg,
};

use crate::peek_window::{INLINE_PEEK_HEADER_HEIGHT, INLINE_PEEK_INSET};
use crate::browser_window::BrowserWindow;
use crate::command_bar::CommandBarMode;
use crate::context_menu::{build_extensions_menu, build_top_bar_item_menu};
use crate::ActivePage;
use crate::sidebar::DraggedTab;
use crate::state::{SettingsSection, hwnd_from_window};
use crate::theme_util::{
    Icon, glass_stroke, ctrl_svg, hex_rgba, icon_btn, ink, orbit_edge_highlight, spx, subtle_white,
    svg_icon_btn, text_tooltip, to_gpui_rgba, tok, ts,
};

/// Right-click menu of a top bar item; items with an id also slide and fade as their neighbours change.
fn attach_top_bar_ctx<E: InteractiveElement + IntoElement + 'static>(
    el: E,
    item: Option<TopBarItem>,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let mut el = el.on_mouse_down(
        MouseButton::Right,
        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            let pos = ev.position;
            let items = build_top_bar_item_menu(item);
            this.controller
                .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
        }),
    );
    match el.interactivity().element_id.clone() {
        Some(id) => glide(id, div().flex().flex_none().child(el)).into_any_element(),
        None => el.into_any_element(),
    }
}

pub const TOP_CHROME_HEIGHT: f32 = 38.0;
pub const SAVE_BAR_HEIGHT: f32 = 40.0;
pub const SPLIT_PANE_HEADER_HEIGHT: f32 = 30.0;
pub const SPLIT_DIVIDER_WIDTH: f32 = 4.0;

/// Frame padding around the page (0 with `hide_frame`).
pub fn bezel_pad() -> f32 {
    tok(|t| t.frame_pad)
}

/// Viewports narrower than this (logical px) get the phone layout.
pub const COMPACT_W: f32 = 720.0;
/// Phone chrome bar height (holds 44px touch targets).
pub const MOBILE_BAR_H: f32 = 52.0;

pub fn is_compact(window: &Window) -> bool {
    f32::from(window.viewport_size().width) < COMPACT_W
}

/// `[top, left, right, bottom]` safe-area insets; bottom also clears the soft keyboard.
/// All zero on desktop, so desktop geometry is unchanged.
pub fn safe_insets(window: &Window) -> [f32; 4] {
    let i = window.insets();
    let s = i.safe_area;
    [
        f32::from(s.top),
        f32::from(s.left),
        f32::from(s.right),
        f32::from(s.bottom).max(f32::from(i.ime.bottom)),
    ]
}

/// Phone chrome bar heights `(top, bottom)`; both zero outside the phone layout.
pub fn mobile_bars(win: &BrowserWindow, window: &Window, cx: &App) -> (f32, f32) {
    if !is_compact(window) {
        (0.0, 0.0)
    } else if win.controller.read(cx).data.android_bottom_address_bar {
        (0.0, MOBILE_BAR_H)
    } else {
        (MOBILE_BAR_H, 0.0)
    }
}

/// Height of the chrome above the page: the phone bar, else the (auto-hiding) top bar.
pub fn chrome_top_h(win: &BrowserWindow, window: &Window, cx: &App) -> f32 {
    if is_compact(window) {
        mobile_bars(win, window, cx).0
    } else {
        win.top_bar_height_spring.value()
    }
}

/// The in-window Peek card `(x, y, w, h)` inside the safe area (or expanding out to full tab).
pub fn inline_peek_card(win: &BrowserWindow, window: &Window, cx: &App) -> (f32, f32, f32, f32) {
    let vp = window.viewport_size();
    let [t, l, r, b] = safe_insets(window);
    let safe_w = (f32::from(vp.width) - l - r).max(1.0);
    let safe_h = (f32::from(vp.height) - t - b).max(1.0);
    let p = win.inline_peek_spring.value();
    let at = |p| {
        let (x, y, w, h) = crate::peek_window::compute_animated_inline_peek_rect(safe_w, safe_h, p);
        (x + l, y + t, w, h)
    };
    let Some((tab_id, from_p)) = win.expanding_peek() else { return at(p) };
    // The page inside the card grows to exactly where the tab shows it, while the card's own
    // header and frame shrink away around it.
    let e = (p - 1.0).clamp(0.0, 1.0);
    let (hdr, inset) = (INLINE_PEEK_HEADER_HEIGHT, INLINE_PEEK_INSET);
    let (x, y, w, h) = at(from_p);
    let from = [x + inset, y + hdr, w - 2.0 * inset, h - hdr - inset];
    let (page, panes, ids) = page_layout(win, window, cx);
    let to = ids.iter().position(|&id| id == tab_id).map_or(page, |i| panes[i]);
    let [x, y, w, h] = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * e);
    let (hdr, inset) = (hdr * (1.0 - e), inset * (1.0 - e));
    (x - inset, y - hdr, w + 2.0 * inset, h + hdr + inset)
}

/// Bars that hold text, grown with the text scale.
pub fn top_chrome_h() -> f32 {
    tok(|t| t.top_bar_h) * ts()
}
fn save_bar_h() -> f32 {
    SAVE_BAR_HEIGHT * ts()
}

pub fn left_bezel_pad(sidebar_w: f32) -> f32 {
    if sidebar_w <= 2.0 {
        bezel_pad()
    } else {
        0.0
    }
}

/// Split divider press: drag to resize, double-click to reset the adjacent pair to 50/50.
fn split_divider_down(
    idx: usize,
) -> impl Fn(&mut BrowserWindow, &MouseDownEvent, &mut Window, &mut Context<BrowserWindow>) + 'static {
    move |this, ev, _, cx| {
        if ev.click_count < 2 {
            this.dragging_split_divider = Some(idx);
            this.split_drag_start_x = f32::from(ev.position.x);
            return;
        }
        this.controller.update(cx, |c, cx| {
            if let Some(sp) = c.data.active_space_mut().and_then(|s| s.split.as_mut())
                && let (Some(&a), Some(&b)) = (sp.ratios.get(idx), sp.ratios.get(idx + 1))
            {
                sp.adjust_divider(idx, (b - a) / 2.0);
            }
            c.mark_dirty(cx);
            cx.notify();
        });
    }
}

pub use arona_ui_kit::{PAGE_AREA, PageArea};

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
    let save_h = if win.controller.read(cx).active_pending_password_save().is_some() {
        save_bar_h()
    } else {
        0.0
    };
    let (page, _) = compute_layout(&LayoutInput {
        viewport: (f32::from(vp.width), f32::from(vp.height)),
        sidebar_w,
        drawer_w,
        find_h,
        top_bar_h,
        save_bar_h: save_h,
        frame_pad: bezel_pad(),
        panes: 1,
        ..Default::default()
    });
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
    let page_left_px = (page[0] * scale).round() as i32;
    let page_top_px = (page[1] * scale).round() as i32;
    let page_w_px = (page[2] * scale).round() as i32;
    let page_h_px = (page[3] * scale).round() as i32;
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
    // Follow the panels mid-slide. The web view is a native window drawn above the GPUI chrome,
    // so sizing it for the final layout would cover a collapsing sidebar at once and leave a
    // gap beside an opening one: only internal pages (no native view) would animate properly.
    // ponytail: the page re-lays out every frame of a slide; set_bounds drops identical rects.
    let sidebar_w = win.sidebar_width_spring.value();
    let drawer_w = win.drawer_width_spring.value();
    let find_h = win.find_bar_height_spring.value();
    let top_bar_h = chrome_top_h(win, window, cx);
    let compact = is_compact(window);
    // Pages that move with an animated panel or card must follow it on every frame.
    arona_engine::LIVE_RESIZE.store(
        !win.sidebar_width_spring.is_settled() || !win.inline_peek_spring.is_settled(),
        std::sync::atomic::Ordering::Relaxed,
    );
    #[cfg(windows)]
    if win.controller.read(cx).inline_peek.is_none() && win.closing_inline_peek.is_none() {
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
    // Android's web views sit above the GPUI surface: hide them all while a GPUI overlay or
    // phone panel is up, or it would be covered and lose its touches.
    if cfg!(target_os = "android")
        && (ctrl.inline_overlay.is_some()
            || ctrl.mobile_menu_open
            || (compact && (ctrl.mobile_sidebar_open || ctrl.active_drawer.is_some())))
    {
        for &tab_id in data.tabs.keys() {
            if ctrl.engine.has_view(tab_id) {
                set_bounds(tab_id, arona_engine::WebRect::default(), false);
            }
        }
        if let Some(peek) = ctrl.inline_peek.as_ref() {
            ctrl.engine.set_bounds(peek.tab_id, arona_engine::WebRect::default(), false);
        }
        return;
    }
    // In-window Peek owns the foreground over a frosted backdrop of the underlying tab.
    if let Some(peek) = ctrl.inline_peek.as_ref() {
        for &tab_id in data.tabs.keys() {
            if ctrl.engine.has_view(tab_id) {
                set_bounds(tab_id, arona_engine::WebRect::default(), false);
            }
        }
        let scale = window.scale_factor();
        let card = inline_peek_card(win, window, cx);
        let rect = crate::peek_window::inline_peek_webview_rect(card, scale);
        if !ctrl.engine.has_view(peek.tab_id)
            && !ctrl.startup_adblock_pending()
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
    // Keep underlying native WebViews hidden while the Peek close/expand transition plays out
    // on the GPUI surface, otherwise the Win32 child HWND paints over the animation immediately.
    if let Some(closing) = win.closing_inline_peek.as_ref() {
        // Expanding into a tab: the adopted live page rides the growing card instead of hiding.
        let grow = win.closing_inline_peek_expanding && ctrl.engine.has_view(closing.tab_id);
        for &tab_id in data.tabs.keys() {
            if ctrl.engine.has_view(tab_id) && !(grow && tab_id == closing.tab_id) {
                set_bounds(tab_id, arona_engine::WebRect::default(), false);
            }
        }
        if grow {
            let (x, y, w, h) = inline_peek_card(win, window, cx);
            let e = (1.0 - (win.inline_peek_spring.value() - 1.0).clamp(0.0, 1.0)).max(0.0);
            let (hdr, inset) = (INLINE_PEEK_HEADER_HEIGHT * e, INLINE_PEEK_INSET * e);
            let page = [x + inset, y + hdr, w - inset * 2.0, h - hdr - inset];
            let rect = webview_rect(page, window.scale_factor());
            set_bounds(closing.tab_id, rect, true);
        }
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

    let scale = window.scale_factor();
    let (page, panes, _) = page_layout(win, window, cx);
    if page[2] < MIN_PAGE || page[3] < MIN_PAGE {
        for tab_id in visible_ids {
            set_bounds(tab_id, arona_engine::WebRect::default(), false);
        }
        return;
    }

    for (&tid, r) in visible_ids.iter().zip(panes) {
        if !is_internal(tid) {
            set_bounds(tid, webview_rect(r, scale), true);
        } else if ctrl.engine.has_view(tid) {
            set_bounds(tid, arona_engine::WebRect::default(), false);
        }
    }
}

/// The page area, one rect per visible tab, and those tabs: logical pixels in the window, as the
/// panels stand right now.
fn page_layout(win: &BrowserWindow, window: &Window, cx: &App) -> (Rect, Vec<Rect>, Vec<arona_core::TabId>) {
    let ctrl = win.controller.read(cx);
    let data = &ctrl.data;
    let ids = data.visible_tab_ids();
    let vp = window.viewport_size();
    let [safe_t, safe_l, safe_r, safe_b] = safe_insets(window);
    let (_, bottom_bar_h) = mobile_bars(win, window, cx);
    let save_h = if ctrl.active_pending_password_save().is_some() { save_bar_h() } else { 0.0 };
    let ratios = data
        .active_space()
        .and_then(|s| s.split.as_ref())
        .map_or(&[][..], |sp| sp.ratios.as_slice());
    // Phones slide the sidebar and drawer over the page instead of beside it.
    let (sidebar_w, drawer_w) = if is_compact(window) {
        (0.0, 0.0)
    } else {
        (win.sidebar_width_spring.value(), win.drawer_width_spring.value())
    };
    // Lay out inside the safe area (minus a bottom phone bar), then shift by the top-left inset.
    let (page, panes) = compute_layout(&LayoutInput {
        viewport: (
            f32::from(vp.width) - safe_l - safe_r,
            f32::from(vp.height) - safe_t - safe_b - bottom_bar_h,
        ),
        sidebar_w,
        drawer_w,
        find_h: win.find_bar_height_spring.value(),
        top_bar_h: chrome_top_h(win, window, cx),
        save_bar_h: save_h,
        frame_pad: bezel_pad(),
        right_reserve: win.drag_split_spring.target().clamp(0.0, 140.0),
        split_h: SPLIT_PANE_HEADER_HEIGHT * ts(),
        panes: ids.len(),
        ratios,
    });
    let shift = |r: Rect| [r[0] + safe_l, r[1] + safe_t, r[2], r[3]];
    (shift(page), panes.into_iter().map(shift).collect(), ids)
}

/// Smallest page area (logical px, each axis) that is shown; smaller hides the web views.
pub const MIN_PAGE: f32 = 8.0;

/// `[x, y, width, height]` in logical pixels relative to the window client area.
pub type Rect = [f32; 4];

/// Everything that decides where the web page goes, in logical pixels.
#[derive(Debug, Clone, Copy, Default)]
pub struct LayoutInput<'a> {
    pub viewport: (f32, f32),
    /// Panel sizes; `<= 2` counts as closed.
    pub sidebar_w: f32,
    pub drawer_w: f32,
    pub find_h: f32,
    pub top_bar_h: f32,
    pub save_bar_h: f32,
    /// Frame padding around the page (`bezel_pad()`).
    pub frame_pad: f32,
    /// Extra right-edge room while a tab is dragged toward Split; the frame pad is the minimum.
    pub right_reserve: f32,
    /// Split header height, used with `2+` panes.
    pub split_h: f32,
    /// Visible panes; `2+` adds Split headers and dividers. Missing ratios share equally.
    pub panes: usize,
    pub ratios: &'a [f32],
}

/// Narrowest page (logical px) an open sidebar leaves beside the drawer (the Split drag reserve
/// can still take more). At the 800px minimum window the drawer never has to give way.
pub const MIN_PAGE_W: f32 = 192.0;

/// The open sidebar width (`<= 2`: closed, returned as is) narrowed, down to the hard minimum
/// `SIDEBAR_MIN.0`, so a `vp_w` window keeps [`MIN_PAGE_W`] of page beside a `drawer_w` drawer.
pub fn fit_sidebar(vp_w: f32, frame_pad: f32, sidebar_w: f32, drawer_w: f32) -> f32 {
    let dr = if drawer_w <= 2.0 { 0.0 } else { drawer_w };
    let room = (vp_w - frame_pad - dr - MIN_PAGE_W).max(arona_core::appearance::SIDEBAR_MIN.0);
    if sidebar_w <= 2.0 { sidebar_w } else { sidebar_w.min(room) }
}

/// Page width for the panels as drawn this frame (Split headers, divider drags).
pub fn live_page_w(win: &BrowserWindow, vp_w: f32) -> f32 {
    let (sidebar_w, drawer_w) = (win.sidebar_width_spring.value(), win.drawer_width_spring.value());
    let i = LayoutInput { viewport: (vp_w, 0.0), sidebar_w, drawer_w, frame_pad: bezel_pad(), panes: 1, ..Default::default() };
    compute_layout(&i).0[2]
}

/// Page area (below any Split headers) and one rect per pane. The page may be smaller than
/// [`MIN_PAGE`]; callers hide the views then.
pub fn compute_layout(i: &LayoutInput) -> (Rect, Vec<Rect>) {
    let (vp_w, vp_h) = i.viewport;
    let sb = if i.sidebar_w <= 2.0 { 0.0 } else { i.sidebar_w };
    let dr = if i.drawer_w <= 2.0 { 0.0 } else { i.drawer_w };
    let n = i.panes.max(1);
    let split_h = if n >= 2 { i.split_h } else { 0.0 };
    let left = sb + if sb <= 2.0 { i.frame_pad } else { 0.0 };
    let top = i.top_bar_h.max(i.frame_pad) + i.find_h + i.save_bar_h + split_h;
    let right = (vp_w - dr - i.right_reserve.max(i.frame_pad)).max(left);
    let page = [left, top, (right - left).max(0.0), (vp_h - i.frame_pad - top).max(0.0)];
    if n == 1 {
        return (page, vec![page]);
    }
    let usable_w = (page[2] - SPLIT_DIVIDER_WIDTH * (n - 1) as f32).max(0.0);
    let mut x = left;
    let panes = (0..n)
        .map(|idx| {
            let w = usable_w * i.ratios.get(idx).copied().unwrap_or(1.0 / n as f32);
            let r = [x, top, w, page[3]];
            x += w + SPLIT_DIVIDER_WIDTH;
            r
        })
        .collect();
    (page, panes)
}

/// Physical-pixel web view bounds for a logical rect (at least 1px each way).
fn webview_rect(r: Rect, scale: f32) -> arona_engine::WebRect {
    arona_engine::WebRect {
        x: (r[0] * scale).round() as i32,
        y: (r[1] * scale).round() as i32,
        width: (r[2] * scale).round().max(1.0) as i32,
        height: (r[3] * scale).round().max(1.0) as i32,
    }
}

fn open_address_bar_on_click(
    this: &mut BrowserWindow,
    _: &ClickEvent,
    _: &mut Window,
    cx: &mut Context<BrowserWindow>,
) {
    cx.stop_propagation();
    this.controller.update(cx, |c, cx| {
        let cur = c.data.active_tab().map(|t| t.url.clone()).unwrap_or_default();
        c.open_command_bar(cur, CommandBarMode::EditCurrentUrl, cx);
    });
}

/// The per-frame slice of the active tab the top bar reads (avoids cloning the whole `Tab`).
struct TopBarTab {
    id: arona_core::TabId,
    url: String,
    title: String,
    zoom: f64,
    can_go_back: bool,
    can_go_forward: bool,
    is_playing_audio: bool,
}

impl TopBarTab {
    fn display_title(&self) -> &str {
        &self.title
    }
}

/// Renders the frameless top window chrome bar with smooth spring height collapse.
pub fn render_top_bar(
    win: &BrowserWindow,
    top_bar_h: f32,
    accent: ColorRgba,
    theme: &SpaceTheme,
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
        sidebar_collapsed,
        toolbar_layout,
        active_tab,
        active_is_fav,
        zap_active,
        settings_page_open,
        downloads_page_open,
        settings_section,
        nav_vis,
        fav_vis,
        split_vis,
        popout_vis,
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
        let active_tab = data.active_tab().map(|t| TopBarTab {
            id: t.id,
            url: t.url.clone(),
            title: t.display_title().to_owned(),
            zoom: t.zoom,
            can_go_back: t.can_go_back,
            can_go_forward: t.can_go_forward,
            is_playing_audio: t.is_playing_audio,
        });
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
        (
            data.sidebar_collapsed,
            data.effective_toolbar_layout(),
            active_tab,
            active_is_fav,
            ctrl.zap_mode_active,
            ctrl.settings_page_open,
            ctrl.downloads_page_open,
            ctrl.settings_section,
            data.is_top_bar_item_visible(TopBarItem::Navigation),
            data.is_top_bar_item_visible(TopBarItem::Favorite),
            data.is_top_bar_item_visible(TopBarItem::SplitView),
            data.is_top_bar_item_visible(TopBarItem::PopOut),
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
    let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.text_primary);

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
    let (site_icon, site_color, site_tip): (Icon, Rgba, &'static str) = {
        let lower = site_info_url.trim().to_ascii_lowercase();
        if lower.starts_with("https://") {
            (
                Icon::Lock,
                hex_rgba(theme.text_muted, 0.88),
                "Site Info & Permissions (HTTPS)",
            )
        } else if lower.starts_with("arona://") || lower.starts_with("about:") {
            (
                Icon::Settings,
                hex_rgba(theme.text_muted, 0.9),
                "Arona Internal Page · Site Info",
            )
        } else {
            (
                Icon::Alert,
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
            .h(spx(24.))
            .px_1p5()
            .rounded_md()
            .hover(move |s| s.bg(hover_bg))
            .text_size(spx(11.))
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
            .tactile()
            .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation())
            .child(
                svg()
                    .data(if paused { Icon::ShieldOff } else { Icon::Shield }.svg())
                    .size(px(13.))
                    .text_color(color)
                    .id("icon")
                    .eased(),
            )
            .when(!paused && blocked > 0, |d| {
                let text = if blocked > 999 { "999+".to_owned() } else { blocked.to_string() };
                d.child(SharedString::from(text))
            })
    };

    let top_bar_opacity = (top_bar_h / top_chrome_h()).clamp(0.0, 1.0);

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
        let badge = div()
            .id(id)
            .flex()
            .items_center()
            .h(spx(20.))
            .px(px(6.))
            .rounded_md()
            .text_size(spx(11.))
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
            .tactile()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.controller
                    .update(cx, |c, cx| c.adjust_zoom(None, cx));
            }));
        div().flex().ml(px((zoom_alpha - 1.0) * 4.0)).opacity(zoom_alpha).child(badge)
    };

    // Arc style: slimmer, borderless bar with a pill-shaped address field.
    let arc_bar = tok(|t| t.ui_style) == arona_core::appearance::UiStyle::Arc;
    // Zendia: a taller pill with an edge, on a bar without a line under it.
    let zendia_bar = tok(|t| t.ui_style) == arona_core::appearance::UiStyle::Zendia;
    let toolbar_mode_t = win.toolbar_mode_spring.value().clamp(0.0, 1.0);
    let multiple_t = win.multiple_mode_spring.value().clamp(0.0, 1.0);
    let address_in_top_bar = toolbar_layout != ToolbarLayout::SingleToolbar || toolbar_mode_t > 0.02;
    let top_bar_collapsed_mode = (sidebar_collapsed && !win.sidebar_hover_reveal) || address_in_top_bar;
    let url_pill = top_bar_collapsed_mode.then(|| {
        let url_text = active_tab
            .as_ref()
            .map(|t| display_host(&t.url))
            .filter(|h| !h.is_empty() && h != "about:blank" && h != "newtab")
            .unwrap_or_else(|| "Search or enter URL".to_owned());
        let (addr_icon, url_badge) = active_tab
            .as_ref()
            .map_or((Icon::Search, None), |t| crate::sidebar::address_kind(&t.url));
        let is_placeholder = url_text == "Search or enter URL";
        // Match the floating Command Bar width (capped to viewport) so clicking the
        // true-centered address bar opens the Command Bar on the exact same vertical axis.
        let cmd_w = tok(|t| t.cmdbar_width);
        let max_avail = (f32::from(window.viewport_size().width) - 560.0 * ts()).max(180.0);
        let url_pill_w = cmd_w.min(max_avail);
        // Smoothly grows/fades in lockstep with `toolbar_mode_spring` (or `sidebar_width_spring` when collapsing).
        let sidebar_collapse_t =
            (1.0 - win.sidebar_width_spring.value() / win.sidebar_open_w.max(1.0)).clamp(0.0, 1.0);
        let collapse_t = toolbar_mode_t.max(sidebar_collapse_t);
        // Arc: soft borderless field, a touch stronger at rest, no accent ring on hover.
        let bg = tok(|t| t.tile_bg)
            .unwrap_or_else(|| arona_core::appearance::default_tile_bg(theme.sidebar_bg, theme.surface_bg));
        let tile_a = crate::theme_util::surface_alphas().0;
        let (rest, over) = if tok(|t| t.light) { (0.07, 0.11) } else { (0.11, 0.18) };
        let pill_bg = if zendia_bar { hex_rgba(theme.text_primary, rest) } else { hex_rgba(bg, tile_a) };
        let pill_hover_bg = if zendia_bar { hex_rgba(theme.text_primary, over) } else { hex_rgba(
            arona_core::appearance::mix(bg, theme.text_primary, 0.08),
            (tile_a + 0.10).min(1.0),
        ) };
        let pill_border = hex_rgba(theme.text_primary, 0.085);
        let pill_hover_border = if zendia_bar { pill_border } else if arc_bar { hex_rgba(theme.text_primary, 0.0) } else { hex_rgba(theme.accent, 0.42) };
        let pill_text_color = if is_placeholder {
            hex_rgba(theme.text_muted, 0.85)
        } else {
            hex_rgba(theme.text_primary, if arc_bar { 0.88 } else { 0.94 })
        };
        let in_pill_icons = (multiple_t > 0.02).then(|| {
            let lock_btn = div()
                .id("addr-site-info")
                .flex()
                .items_center()
                .justify_center()
                .h(spx(20.))
                .px(px(4.))
                .rounded(px(5.))
                .hover(move |s| s.bg(hover_bg))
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
                .tactile()
                .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation())
                .child(ctrl_svg(site_icon, 13.0, site_color));
            let shield_el = shield.map(|(paused, blocked)| {
                let btn = shield_btn("addr-shield", paused, blocked, cx)
                    .h(spx(20.))
                    .px(px(4.))
                    .rounded(px(5.));
                glide("addr-shield", div().flex().child(btn))
            });
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.))
                .ml(px((multiple_t - 1.0) * 10.0))
                .opacity(multiple_t)
                .child(lock_btn)
                .when_some(shield_el, |d, el| d.child(el))
        });
        let field = div()
            .id("top-url-pill")
            .flex()
            .flex_shrink(1.0)
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .w(px(url_pill_w * collapse_t))
            .overflow_hidden()
            .h(spx(if zendia_bar { 30. } else { 26. }))
            .pl(px(if multiple_t > 0.5 { 6. } else { 10. }))
            .pr(px(10.))
            .rounded(px(if zendia_bar { 15. * ts() } else if arc_bar { 13. } else { 8. }))
            .bg(pill_bg)
            .border_1()
            .border_color(if arc_bar { hex_rgba(theme.text_primary, 0.0) } else { pill_border })
            .text_size(spx(12.5))
            .text_color(pill_text_color)
            .hover(move |s| s.bg(pill_hover_bg).border_color(pill_hover_border))
            .tooltip(tip("Search or Edit URL (Ctrl+L)"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .tactile()
            .on_click(cx.listener(open_address_bar_on_click))
            .when_some(in_pill_icons, |d, icons| d.child(icons))
            .when(multiple_t < 0.98 && !arc_bar, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .opacity(1.0 - multiple_t)
                        .child(ctrl_svg(
                            addr_icon,
                            13.0,
                            if is_placeholder {
                                hex_rgba(theme.text_muted, 0.78)
                            } else {
                                hex_rgba(theme.accent, 0.92)
                            },
                        )),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    // Arc centres the bare domain in the field.
                    .when(arc_bar, |d| d.text_center().font_weight(FontWeight::MEDIUM))
                    .child(SharedString::from(url_text)),
            )
            .when_some(url_badge, |d, b| {
                d.child(glide(
                    "addr-badge",
                    div()
                        .flex_none()
                        .px(px(6.))
                        .rounded(px(5.))
                        .bg(hex_rgba(theme.text_primary, 0.08))
                        .text_size(spx(10.))
                        .text_color(hex_rgba(theme.text_muted, 0.95))
                        .child(b),
                ))
            });
        div().flex().flex_none().opacity(collapse_t).child(field)
    });
    // Top Frameless Drag & Window Controls Strip (38px Windows-native height, full window width).
    // Only the empty drag spacers carry WindowControlArea::Drag so button and title clicks always fire.
    // Phones and Android have no movable window: no drag areas, no min/max/close.
    let window_controls = !(cfg!(target_os = "android") || is_compact(window));
    let drag_spacer = |cx: &mut Context<BrowserWindow>| {
        attach_top_bar_ctx(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_1()
                .min_w(px(8.))
                .when(!window.is_maximized(), |d| {
                    d.h(px(top_chrome_h() - 4.0)).mt(px(4.))
                })
                .when(window.is_maximized(), |d| d.h(px(top_chrome_h())))
                .when(window_controls, |d| d.window_control_area(WindowControlArea::Drag)),
            None,
            cx,
        )
    };
    let left_group = div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .when(top_bar_collapsed_mode, |d| {
                    let can_back = active_tab.as_ref().is_some_and(|t| t.can_go_back);
                    let can_fwd = active_tab.as_ref().is_some_and(|t| t.can_go_forward);
                    d.child(
                        svg_icon_btn(
                            "top-expand-sb",
                            Icon::Sidebar,
                            15.0,
                            hex_rgba(theme.text_primary, 0.9),
                            hover_bg,
                        )
                        .tooltip(tip(if sidebar_collapsed {
                            "Show Sidebar (Ctrl+S)"
                        } else {
                            "Hide Sidebar (Ctrl+S)"
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.toggle_sidebar(cx));
                        })),
                    )
                    .when(nav_vis, |d| {
                        d.child(attach_top_bar_ctx(
                            svg_icon_btn(
                                "top-back",
                                Icon::Back,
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
                                Icon::Forward,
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
                                Icon::Reload,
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
                    .when(multiple_t < 0.98, |d| {
                        let out_alpha = 1.0 - multiple_t;
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .ml(px(multiple_t * 10.0))
                                .opacity(out_alpha)
                                .child({
                                    div()
                                        .id("top-site-info-col")
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .h(spx(24.))
                                        .px_1p5()
                                        .rounded_md()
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
                                        .tactile()
                                        .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation())
                                        .child(ctrl_svg(site_icon, 14.0, site_color))
                                })
                                .when_some(shield, |d, (paused, blocked)| {
                                    d.child(glide("top-shield-col", div().flex().child(shield_btn("top-shield-col", paused, blocked, cx))))
                                }),
                        )
                    })
                    .when_some(active_zoom_pct, |d, pct| {
                        d.child(zoom_badge("top-zoom-col", pct, cx))
                    })
                    .when(settings_page_open || downloads_page_open, |d| {
                        let is_dl = downloads_page_open;
                        let back_color = hex_rgba(theme.text_primary, 0.92);
                        d.child(glide("top-settings-back-col", div().flex().child(
                            div()
                                .id("top-settings-back-col")
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(4.))
                                .px_2()
                                .h(spx(26.))
                                .rounded_md()
                                .text_xs()
                                .text_color(back_color)
                                .hover(move |s| s.bg(hover_bg))
                                .tooltip(tip("Return to Page (Esc)"))
                                .child(ctrl_svg(Icon::Back, 14.0, back_color))
                                .child("Back")
                                .tactile()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        if is_dl {
                                            c.close_downloads_page(cx);
                                        } else {
                                            c.close_settings_page(cx);
                                        }
                                    });
                                })),
                        )))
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
                        d.child(glide("top-settings-back", div().flex().child(
                            div()
                                .id("top-settings-back")
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(4.))
                                .px_2()
                                .h(spx(26.))
                                .rounded_md()
                                .text_xs()
                                .text_color(back_color)
                                .hover(move |s| s.bg(hover_bg))
                                .tooltip(tip("Return to Page (Esc)"))
                                .child(ctrl_svg(Icon::Back, 14.0, back_color))
                                .child("Back")
                                .tactile()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        if is_dl {
                                            c.close_downloads_page(cx);
                                        } else {
                                            c.close_settings_page(cx);
                                        }
                                    });
                                })),
                        )))
                    })
                    .when(multiple_t < 0.98, |d| {
                        let out_alpha = 1.0 - multiple_t;
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .ml(px(multiple_t * 10.0))
                                .opacity(out_alpha)
                                .child(glide("top-site-info", div().flex().child(
                                    div()
                                        .id("top-site-info")
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .h(spx(24.))
                                        .px_1p5()
                                        .rounded_md()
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
                                        .tactile()
                                        .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation())
                                        .child(ctrl_svg(site_icon, 14.0, site_color)),
                                )))
                                .when_some(shield, |d, (paused, blocked)| {
                                    d.child(glide(
                                        "top-shield",
                                        div().flex().child(
                                            shield_btn("top-shield", paused, blocked, cx)
                                                .when(!window.is_maximized(), |d| d.mt(px(4.))),
                                        ),
                                    ))
                                }),
                        )
                    })
                    .when(!top_bar_collapsed_mode, |d| {
                        d.child(glide("top-page-title", div().flex().child(
                            div()
                                .id("top-page-title")
                                .flex()
                                .items_center()
                                .h(spx(24.))
                                .px_1p5()
                                .rounded_md()
                                .max_w(px(360.))
                                .overflow_hidden()
                                .when(!window.is_maximized(), |d| d.mt(px(4.)))
                                .text_xs()
                                .text_color(hex_rgba(theme.text_muted, 0.9))
                                .hover(move |s| {
                                    s.bg(hover_bg)
                                        .text_color(hex_rgba(theme.text_primary, 0.96))
                                })
                                .tooltip(tip("Search or Edit URL (Ctrl+L)"))
                                .tactile()
                                .on_click(cx.listener(open_address_bar_on_click))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .child(SharedString::from(title)),
                                ),
                        )))
                    })
                    .when_some(active_zoom_pct, |d, pct| {
                        d.child(
                            zoom_badge("top-zoom-pill", pct, cx)
                                .when(!window.is_maximized(), |d| d.mt(px(4.))),
                        )
                    })
                });

    let right_group = div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .when(zap_active, |d| {
                    d.child(glide("top-zap-badge", div().flex().child(
                        div()
                            .id("top-zap-badge")
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(hex_rgba(0xec4899, 0.25))
                            .border_1()
                            .border_color(hex_rgba(0xec4899, 0.8))
                            .text_xs()
                            .text_color(hex_rgba(ink(0xfdf2f8, false), 1.0))
                            .child("Zap Mode On (Click to Exit)")
                            .tactile()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.toggle_zap_mode(cx));
                            })),
                    )))
                })
                .when(fav_vis, |d| {
                    d.when_some(active_tab.as_ref(), |d, tab| {
                        let tid = tab.id;
                        let is_fav = active_is_fav;
                        d.child(attach_top_bar_ctx(
                            svg_icon_btn(
                                "top-fav-btn",
                                Icon::Bookmark,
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
                            Icon::Split,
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
                .when(popout_vis, |d| {
                    d.child(attach_top_bar_ctx(
                        svg_icon_btn(
                            "top-popout-btn",
                            Icon::Pip,
                            15.0,
                            hex_rgba(theme.text_muted, 1.0),
                            hover_bg,
                        )
                        .tooltip(tip("Pop Out Tab"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.execute_action(BrowserAction::TogglePopOutTab, cx);
                            });
                        })),
                        Some(TopBarItem::PopOut),
                        cx,
                    ))
                })
                .when(find_vis, |d| {
                    d.child(attach_top_bar_ctx(
                        svg_icon_btn(
                            "top-find-btn",
                            Icon::Search,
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
                            Icon::Reader,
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
                        icon_btn(
                            "top-screenshot-btn",
                            ctrl_svg(Icon::Camera, 14., hex_rgba(theme.text_muted, 1.0)),
                            hover_bg,
                        )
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
                            d.child(glide("top-pip-btn", div().flex().child(
                                svg_icon_btn(
                                    "top-pip-btn",
                                    Icon::Pip,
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
                            )))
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
                            .hover(move |s| s.bg(hover_bg))
                            .tooltip(text_tooltip(
                                name,
                                theme.sidebar_bg,
                                theme.text_primary,
                            ))
                            .child(glide_scope("face", div().size_full().flex().items_center().justify_center().child(match icon {
                                Some(img_arc) => img(img_arc)
                                    .w(px(16.))
                                    .h(px(16.))
                                    .rounded(px(3.))
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element(),
                                None => ctrl_svg(
                                    Icon::Extensions,
                                    15.0,
                                    hex_rgba(theme.text_primary, 0.94),
                                )
                                .into_any_element(),
                            })
                            .when_some(badge, |d, (b_text, b_color)| {
                                d.child(glide(
                                    "badge",
                                    div()
                                        .absolute()
                                        .bottom(px(-2.))
                                        .right(px(-2.))
                                        .px(px(4.))
                                        .h(spx(13.))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(hex_rgba(b_color, 0.96))
                                        .text_size(spx(9.))
                                        .line_height(spx(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hex_rgba(0xffffff, 1.0))
                                        .child(SharedString::from(b_text)),
                                ))
                            })))
                            .tactile()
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
                        let install_hover = hex_rgba(theme.accent, 0.34);
                        d = d.child(glide("top-ext-store-install-btn", div().flex().child(
                            div()
                                .id("top-ext-store-install-btn")
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .h(spx(24.))
                                .px(px(8.))
                                .rounded_md()
                                .bg(hex_rgba(theme.accent, 0.22))
                                .border_1()
                                .border_color(hex_rgba(theme.accent, 0.55))
                                .text_xs()
                                .text_color(hex_rgba(theme.text_primary, 0.98))
                                .hover(move |s| s.bg(install_hover))
                                .tooltip(tip("Install this extension into Arona"))
                                .child(ctrl_svg(
                                    Icon::Extensions,
                                    14.0,
                                    hex_rgba(theme.text_primary, 0.98),
                                ))
                                .child("Install")
                                .tactile()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let url = store_url.clone();
                                    this.controller.update(cx, |c, cx| {
                                        c.install_extension_from_store_input(url, cx);
                                    });
                                })),
                        )));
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
                            .hover(move |s| s.bg(hover_bg))
                            .tactile()
                            .tooltip(tip("Extensions"))
                            .child(ctrl_svg(
                                Icon::Extensions,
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
                            Icon::Settings,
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
                .when(window_controls, |g| g
                .child(div().w(px(6.)))
                .child(
                    svg_icon_btn(
                        "win-min",
                        Icon::Minus,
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
                            Icon::Restore
                        } else {
                            Icon::Maximize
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
                        Icon::CloseWindow,
                        14.0,
                        hex_rgba(theme.text_primary, 0.9),
                        hex_rgba(0xef4444, 0.78),
                    )
                    .tooltip(tip("Close Window"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.controller.update(cx, |c, _| c.force_save());
                        window.remove_window();
                    })),
                ));

    let bar_base = div()
        .id("top-bar-chrome")
        .relative()
        .flex()
        .items_center()
        .w_full()
        .h(px(top_chrome_h()))
        .px_2p5()
        .gap_2()
        .when(!arc_bar && !zendia_bar, |d| d.border_b_1().border_color(hex_rgba(theme.border, 0.22)))
        .opacity(top_bar_opacity);

    let bar = if let Some(pill) = url_pill {
        // Equal-weight flex_1 wings keep the address pill pixel-centered to the full window width; when
        // their buttons need more room than that, the pill gives way instead of being covered.
        bar_base
            .child(
                div()
                    .flex()
                    .flex_1()
                    .h_full()
                    .items_center()
                    .child(left_group)
                    .child(drag_spacer(cx)),
            )
            .child(pill)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .h_full()
                    .items_center()
                    .justify_end()
                    .child(drag_spacer(cx))
                    .child(right_group),
            )
    } else {
        bar_base
            .justify_between()
            .child(left_group)
            .child(drag_spacer(cx))
            .child(right_group)
    };

    div()
        .w_full()
        .h(px(top_bar_h))
        .flex_none()
        .overflow_hidden()
        .child(glide_scope("top-bar-items", bar))
        .into_any_element()
}

pub fn render_content_body(
    win: &mut BrowserWindow,
    find_h: f32,
    frame_bg: ColorRgba,
    accent: ColorRgba,
    theme: &SpaceTheme,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (
        has_active_tab,
        active_is_history,
        active_is_easels,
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
        let active_tab = data.active_tab();
        let (active_is_history, active_is_easels) = active_tab.map_or((false, false), |t| {
            (is_history_url(&t.url), is_easels_url(&t.url))
        });
        let has_active_tab = active_tab.is_some();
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
        let active_view_live = active_tab.is_some_and(|t| ctrl.engine.is_view_live(t.id));
        let split_view_live: Vec<bool> = split
            .as_ref()
            .map(|sp| sp.panes.iter().map(|id| ctrl.engine.is_view_live(*id)).collect())
            .unwrap_or_default();
        (
            has_active_tab,
            active_is_history,
            active_is_easels,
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
    let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.text_primary);

    let left_pad = left_bezel_pad(win.sidebar_width_spring.value());
    let [_, safe_l, safe_r, _] = safe_insets(window);
    let avail_w = live_page_w(win, f32::from(window.viewport_size().width) - safe_l - safe_r);
    let (find_full_h, split_h) = (42.0 * ts(), SPLIT_PANE_HEADER_HEIGHT * ts());

    let full_internal_open =
        settings_page_open || downloads_page_open || active_is_easels || active_is_history;

    // 1. Spring-Animated Find-in-Page Bar (opaque backing so transparent window never bleeds through)
    let find_bar = if !full_internal_open && find_h > 1.0 {
        let (find_alpha, find_fg) = ((find_h / find_full_h).clamp(0.0, 1.0), hex_rgba(theme.text_primary, 0.9));
        Some(
            div()
                .w_full()
                .h(px(find_h))
                .flex_none()
                .overflow_hidden()
                .bg(hex_rgba(theme.sidebar_bg, 0.96))
                .border_b_1()
                .border_color(gpui::rgba(glass_stroke()))
                .shadow(vec![orbit_edge_highlight()])
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .w_full()
                        .h(px(find_full_h))
                        .px(px(12.))
                        .opacity(find_alpha)
                        .child(div().w(px(280.)).child(win.find_input.clone()))
                        .child(
                            icon_btn("find-prev", ctrl_svg(Icon::ChevronUp, 14., find_fg), hover_bg)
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
                            icon_btn("find-next", ctrl_svg(Icon::ChevronDown, 14., find_fg), hover_bg)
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
                                Icon::Close,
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

            children.push(arrive(
                div().flex_none().child(div()
                    .id(SharedString::from(format!("split-hdr-{idx}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(split_h))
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
                    .tactile()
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
                                    })
                                    .id("dot")
                                    .eased(),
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
                            .children(
                                [(Icon::Back, "Back"), (Icon::Forward, "Forward"), (Icon::Reload, "Reload"), (Icon::Swap, "Swap with Next Pane")]
                                    .into_iter()
                                    .enumerate()
                                    .filter(|&(k, _)| k < 3 || idx + 1 < sp.panes.len())
                                    .map(|(k, (icon, label))| {
                                        svg_icon_btn(SharedString::from(format!("split-nav-{idx}-{k}")), icon, 14.0, hex_rgba(theme.text_muted, 0.95), hover_bg)
                                            .tooltip(tip(label))
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.controller.update(cx, |c, cx| match k {
                                                    0 => c.go_back(tid, cx),
                                                    1 => c.go_forward(tid, cx),
                                                    2 => c.engine.reload(tid),
                                                    _ => {
                                                        if let Some(sp) = c.data.active_space_mut().and_then(|s| s.split.as_mut()) {
                                                            sp.swap_panes(idx, idx + 1);
                                                        }
                                                        c.mark_dirty(cx);
                                                        cx.notify();
                                                    }
                                                });
                                            }))
                                    }),
                            )
                            .child(
                                svg_icon_btn(
                                    SharedString::from(format!("split-close-{idx}")),
                                    Icon::Close,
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
                    )),
                SharedString::from(format!("split-pane-{tid:?}")),
                Tween::Enter,
                0.0,
            ));

            if idx + 1 < sp.panes.len() {
                children.push(
                    div()
                        .id(SharedString::from(format!("split-div-{idx}")))
                        .w(px(SPLIT_DIVIDER_WIDTH))
                        .h(px(split_h))
                        .bg(hex_rgba(theme.border, 0.7))
                        .cursor_ew_resize()
                        .hover(|s| s.bg(accent_gpui))
                        .on_mouse_down(MouseButton::Left, cx.listener(split_divider_down(idx)))
                        .eased()
                        .into_any_element(),
                );
            }
        }

        let opaque_chrome = frame_bg.a >= 0.99;
        div()
            .flex()
            .items_center()
            .w_full()
            .when(opaque_chrome, |d| d.bg(frame_gpui))
            .pl(px(left_pad))
            .pr(px(bezel_pad()))
            .children(children)
    });

    // 3. Web Viewport Cutout (transparent for live Chromium HWNDs so DirectComposition never occludes them)
    //    or Full-Viewport Settings / New Tab Page with a subtle minimal tab-switch settle.
    let switch_t = win.tab_switch_spring.value().clamp(0.0, 1.0);
    let switch_opacity = 0.82 + 0.18 * switch_t;
    let switch_offset_y = (1.0 - switch_t) * 3.0;
    let inner_viewport = if settings_page_open {
        win.pages_view
            .update(cx, |p, _| p.set_active(ActivePage::Settings, frame_bg, accent));
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .opacity(switch_opacity)
            .pt(px(switch_offset_y))
            .child(win.pages_view.clone())
            .into_any_element()
    } else if downloads_page_open {
        win.pages_view
            .update(cx, |p, _| p.set_active(ActivePage::Downloads, frame_bg, accent));
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .opacity(switch_opacity)
            .pt(px(switch_offset_y))
            .child(win.pages_view.clone())
            .into_any_element()
    } else if active_is_history {
        win.pages_view
            .update(cx, |p, _| p.set_active(ActivePage::History, frame_bg, accent));
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .opacity(switch_opacity)
            .pt(px(switch_offset_y))
            .child(win.pages_view.clone())
            .into_any_element()
    } else if active_is_easels {
        win.pages_view
            .update(cx, |p, _| p.set_active(ActivePage::Easels, frame_bg, accent));
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .opacity(switch_opacity)
            .pt(px(switch_offset_y))
            .child(win.pages_view.clone())
            .into_any_element()
    } else if let Some(err) = env_error {
        let panel = div()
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
                    .text_color(hex_rgba(tok(|t| if t.light { t.danger } else { 0xfca5a5 }), 0.92))
                    .child(SharedString::from(err)),
            )
            .child({
                let retry_hover = hex_rgba(theme.accent, 0.34);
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
                    .hover(move |s| s.bg(retry_hover))
                    .tactile()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.environment_error = None;
                            c.engine.start_initialize();
                            cx.notify();
                        });
                    }))
                    .child("Retry Engine")
            });
        arrive(panel, "env-error", Tween::Enter, 0.0)
    } else if show_new_tab_page {
        win.pages_view
            .update(cx, |p, _| p.set_active(ActivePage::NewTab, frame_bg, accent));
        div()
            .flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .opacity(switch_opacity)
            .pt(px(switch_offset_y))
            .child(win.pages_view.clone())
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
                            .child(arrive(div().child("Loading pane..."), ("loading-pane", idx), Tween::Enter, 0.0))
                    })
                    .into_any_element(),
            );
            if idx + 1 < sp.panes.len() {
                pane_els.push(
                    div()
                        .w(px(SPLIT_DIVIDER_WIDTH))
                        .h_full()
                        .flex_none()
                        .bg(frame_gpui)
                        .child(
                            div()
                                .id(SharedString::from(format!("split-body-div-{idx}")))
                                .size_full()
                                .bg(to_gpui_rgba(accent.with_alpha(0.0)))
                                .cursor_ew_resize()
                                .hover(|s| s.bg(accent_gpui))
                                .on_mouse_down(MouseButton::Left, cx.listener(split_divider_down(idx)))
                                .eased(),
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
    } else if has_active_tab {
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
                    .child(arrive(div().child("Loading page..."), "loading-page", Tween::Enter, 0.0))
            })
            .into_any_element()
    } else {
        win.pages_view
            .update(cx, |p, _| p.set_active(ActivePage::NewTab, frame_bg, accent));
        win.pages_view.clone().into_any_element()
    };

    let top_bar_h = chrome_top_h(win, window, cx);
    let effective_top_bar_h = if top_bar_h <= 0.5 { 0.0 } else { top_bar_h };
    let top_bezel_h = (bezel_pad() - effective_top_bar_h).max(0.0);
    let opaque_chrome = frame_bg.a >= 0.99;
    let top_bezel = (top_bezel_h > 0.25).then(|| {
        div()
            .h(px(top_bezel_h))
            .w_full()
            .flex_none()
            .when(opaque_chrome, |d| d.bg(frame_gpui))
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
                    d.child(
                        div()
                            .w(px(left_pad))
                            .h_full()
                            .flex_none()
                            .when(opaque_chrome, |d| d.bg(frame_gpui)),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .h_full()
                        .overflow_hidden()
                        .rounded(px(tok(|t| t.content_radius)))
                        .child(inner_viewport),
                )
                .child(
                    div()
                        .w(px(bezel_pad()))
                        .h_full()
                        .flex_none()
                        .when(opaque_chrome, |d| d.bg(frame_gpui)),
                ),
        )
        .child(
            div()
                .h(px(bezel_pad()))
                .w_full()
                .flex_none()
                .when(opaque_chrome, |d| d.bg(frame_gpui)),
        );

    let save_bar = if !full_internal_open {
        pending_save.map(|save| {
            let prompt = if save.username.trim().is_empty() {
                format!("Save password for {}?", save.host)
            } else if save.is_update {
                format!("Update password for {} ({})?", save.host, save.username)
            } else {
                format!("Save password for {} ({})?", save.host, save.username)
            };
            let bar = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .w_full()
                .h(px(save_bar_h()))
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
                        .child({
                            let save_hover = hex_rgba(theme.accent, 0.42);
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
                                .hover(move |s| s.bg(save_hover))
                                .tactile()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.save_pending_password(cx));
                                }))
                                .child(if save.is_update { "Update" } else { "Save" })
                        })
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
                                .hover(move |s| s.bg(hover_bg))
                                .tactile()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.dismiss_pending_password(cx));
                                }))
                                .child("Not Now"),
                        ),
                );
            arrive(bar, "save-password-bar", Tween::Enter, 0.0)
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
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(px(drag_split_w))
                        .overflow_hidden()
                        .opacity(drag_split_alpha)
                        .child(div()
                        .id("content-split-drop-zone")
                        .size_full()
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
                        .eased()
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
                                    Icon::Split,
                                    18.0,
                                    hex_rgba(text_primary, 0.96),
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(hex_rgba(text_primary, 0.92))
                                .child("Drop to Split"),
                        )),
                )
            },
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page maths exactly as `sync_webview_bounds` had it inline before `compute_layout`.
    #[allow(clippy::too_many_arguments)]
    fn old_sync(
        (vp_w, vp_h): (f32, f32), scale: f32, sidebar_w: f32, drawer_w: f32, find_h: f32,
        top_bar_h: f32, save_h: f32, pad: f32, reserve: f32, n: usize, ratios: &[f32],
    ) -> Option<Vec<arona_engine::WebRect>> {
        let is_split = n >= 2;
        let effective_sb = if sidebar_w <= 2.0 { 0.0 } else { sidebar_w };
        let left_pad = if effective_sb <= 2.0 { pad } else { 0.0 };
        let effective_dr = if drawer_w <= 2.0 { 0.0 } else { drawer_w };
        let top_y = top_bar_h.max(pad) + find_h + save_h + if is_split { SPLIT_PANE_HEADER_HEIGHT } else { 0.0 };
        let left_x = effective_sb + left_pad;
        let right_x = (vp_w - effective_dr - reserve.max(pad)).max(left_x);
        let avail_w = (right_x - left_x).max(0.0);
        let avail_h = (vp_h - pad - top_y).max(0.0);
        if avail_w < 8.0 || avail_h < 8.0 {
            return None;
        }
        let px = |x: f32, w: f32| arona_engine::WebRect {
            x: (x * scale).round() as i32,
            y: (top_y * scale).round() as i32,
            width: (w * scale).round().max(1.0) as i32,
            height: (avail_h * scale).round().max(1.0) as i32,
        };
        if !is_split {
            return Some(vec![px(left_x, avail_w)]);
        }
        let usable_w = (avail_w - SPLIT_DIVIDER_WIDTH * (n - 1) as f32).max(0.0);
        let mut cur_x = left_x;
        Some(
            (0..n)
                .map(|idx| {
                    let pane_w = usable_w * ratios.get(idx).copied().unwrap_or(1.0 / n as f32);
                    let r = px(cur_x, pane_w);
                    cur_x += pane_w + SPLIT_DIVIDER_WIDTH;
                    r
                })
                .collect(),
        )
    }

    #[test]
    fn layout_matches_old_maths_and_keeps_invariants() {
        let ratio_sets: [&[f32]; 3] = [&[], &[0.1, 0.9], &[0.5, 0.25, 0.25]];
        let mut cases = 0;
        for vp in [(800.0, 540.0), (1280.0, 720.0), (3840.0, 2160.0)] {
            for scale in [1.0_f32, 1.5, 2.0] {
                for sb in [0.0, 2.0, 160.0, 256.0, 380.0, 420.0] {
                    for dr in [0.0, 340.0] {
                        for find in [0.0, 42.0] {
                            for top in [0.0, TOP_CHROME_HEIGHT] {
                                for save in [0.0, SAVE_BAR_HEIGHT] {
                                    for pad in [0.0, 6.0] {
                                        for reserve in [0.0, 140.0] {
                                            for n in 1..=4 {
                                                for ratios in ratio_sets {
                                                    if !ratios.is_empty() && ratios.len() != n {
                                                        continue;
                                                    }
                                                    let input = LayoutInput {
                                                        viewport: vp, sidebar_w: sb, drawer_w: dr, find_h: find,
                                                        top_bar_h: top, save_bar_h: save, frame_pad: pad,
                                                        right_reserve: reserve, panes: n, ratios,
                                                        split_h: SPLIT_PANE_HEADER_HEIGHT,
                                                    };
                                                    check(&input, scale, old_sync(vp, scale, sb, dr, find, top, save, pad, reserve, n, ratios));
                                                    cases += 1;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(cases > 10_000);
    }

    fn check(i: &LayoutInput, scale: f32, old: Option<Vec<arona_engine::WebRect>>) {
        let (page, panes) = compute_layout(i);
        let (vp_w, vp_h) = i.viewport;
        let ctx = format!("{i:?} scale {scale}");
        assert!(page.iter().chain(panes.iter().flatten()).all(|v| v.is_finite()), "{ctx}");
        assert_eq!(panes.len(), i.panes.max(1), "{ctx}");
        let visible = page[2] >= MIN_PAGE && page[3] >= MIN_PAGE;
        // Without the Split drag reserve every combination leaves a usable page.
        assert!(visible || i.right_reserve > 0.0, "{ctx}");
        let px: Vec<_> = panes.iter().map(|&r| webview_rect(r, scale)).collect();
        assert_eq!(visible.then(|| px.clone()), old, "{ctx}");
        if !visible {
            return;
        }
        let sb = if i.sidebar_w <= 2.0 { 0.0 } else { i.sidebar_w };
        let dr = if i.drawer_w <= 2.0 { 0.0 } else { i.drawer_w };
        assert!(page[0] >= sb && page[0] + page[2] <= vp_w - dr + 1e-3, "{ctx}");
        assert!(page[1] >= i.top_bar_h && page[1] + page[3] <= vp_h + 1e-3, "{ctx}");
        for (k, r) in panes.iter().enumerate() {
            assert!(r[2] > 0.0 && r[3] >= MIN_PAGE, "{ctx}");
            assert!(r[0] >= page[0] && r[0] + r[2] <= page[0] + page[2] + 1e-3, "{ctx}");
            if let Some(next) = panes.get(k + 1) {
                assert!(r[0] + r[2] < next[0], "{ctx}");
                assert!(px[k].x + px[k].width <= px[k + 1].x, "{ctx}");
            }
        }
    }

    #[test]
    fn narrow_windows_keep_a_usable_page() {
        for vp_w in [800.0, 900.0, 1280.0] {
            for sb in [0.0, 160.0, 256.0, 380.0, 420.0] {
                for dr in [0.0, 340.0] {
                    for pad in [0.0, 6.0] {
                        let fit = fit_sidebar(vp_w, pad, sb, dr);
                        let i = LayoutInput {
                            viewport: (vp_w, 540.0), sidebar_w: fit, drawer_w: dr, top_bar_h: TOP_CHROME_HEIGHT,
                            frame_pad: pad, panes: 1, ..Default::default()
                        };
                        let page = compute_layout(&i).0;
                        let ctx = format!("{vp_w} sb {sb} dr {dr} pad {pad} -> {fit}");
                        assert!(page[2] >= MIN_PAGE_W - 1e-3 && page[3] >= MIN_PAGE, "{ctx}");
                        assert!(fit <= sb && (sb <= 2.0 || fit >= 160.0), "{ctx}");
                        // Untouched wherever the page already had room.
                        if vp_w - pad - sb - dr >= MIN_PAGE_W {
                            assert_eq!(fit, sb, "{ctx}");
                        }
                    }
                }
            }
        }
        // 800x540 with sidebar 420 and drawer 340; the default 256 + drawer is left as it was.
        assert_eq!(fit_sidebar(800.0, 6.0, 420.0, 340.0), 262.0);
        assert_eq!(fit_sidebar(800.0, 6.0, 256.0, 340.0), 256.0);
    }

    #[test]
    fn collapsed_sidebar_rail_sits_flush_with_page() {
        let rail_w = arona_core::COLLAPSED_SIDEBAR_WIDTH;
        let i = LayoutInput {
            viewport: (1280.0, 800.0),
            sidebar_w: rail_w,
            drawer_w: 0.0,
            top_bar_h: TOP_CHROME_HEIGHT,
            frame_pad: 6.0,
            panes: 1,
            ..Default::default()
        };
        let (page, panes) = compute_layout(&i);
        assert_eq!(page[0], rail_w);
        assert_eq!(page[1], TOP_CHROME_HEIGHT);
        assert_eq!(page[2], 1280.0 - rail_w - 6.0);
        assert_eq!(panes, vec![page]);
        assert_eq!(left_bezel_pad(rail_w), 0.0);
    }
}
