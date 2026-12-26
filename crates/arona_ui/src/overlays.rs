//! Phone chrome (address bar, More sheet, slide-over sidebar / drawer) and the in-window popups
//! Android draws instead of OS popup windows (`ctrl.inline_overlay`). Every box stays inside the
//! safe area and above the soft keyboard (`content_frame::safe_insets`).

use arona_motion::Tween;
use arona_ui_kit::motion::{Tactile as _, arrive};
use arona_core::url_util::{display_host, is_internal_page_url};
use arona_core::{BrowserAction, SpaceTheme};
use gpui::{
    AnyElement, ClickEvent, Context, MouseButton, MouseDownEvent, Rgba, SharedString, Stateful,
    Window, div, prelude::*, px, rgba,
};

use crate::browser_window::BrowserWindow;
use crate::command_bar::CommandBarMode;
use crate::content_frame::{MOBILE_BAR_H, is_compact, safe_insets};
use crate::state::{BrowserController, InlineOverlay};
use crate::theme_util::{Icon, ctrl_svg, glass_fill, hex_rgba, spx, subtle_white, svg_icon_btn, ts};

/// Clamps a `w`x`h` box at `(x, y)` into `[x0, x1] x [y0, y1]`, shrinking it if it can't fit.
fn clamp_box(x: f32, y: f32, w: f32, h: f32, [x0, y0, x1, y1]: [f32; 4]) -> [f32; 4] {
    let (w, h) = (w.min(x1 - x0).max(0.0), h.min(y1 - y0).max(0.0));
    [x.min(x1 - w).max(x0), y.min(y1 - h).max(y0), w, h]
}

/// Full-window click catcher behind a popup; a tap anywhere on it dismisses.
fn backdrop(
    id: &'static str,
    color: Rgba,
    dismiss: impl Fn(&mut BrowserWindow, &mut Context<BrowserWindow>) + 'static,
    cx: &mut Context<BrowserWindow>,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .bg(color)
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                dismiss(this, cx);
                cx.notify();
            }),
        )
        .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation())
}

/// Absolute, input-occluding box `[x, y, w, h]` holding `child`.
fn place(r: [f32; 4], child: impl IntoElement) -> gpui::Div {
    div()
        .absolute()
        .left(px(r[0]))
        .top(px(r[1]))
        .w(px(r[2]))
        .h(px(r[3]))
        .occlude()
        .child(child)
}

fn dismiss_overlay(this: &mut BrowserWindow, cx: &mut Context<BrowserWindow>) {
    this.controller.update(cx, |c, cx| c.dismiss_inline_overlay(cx));
}

/// 44px touch button.
fn touch_btn(id: &'static str, icon: Icon, color: Rgba) -> Stateful<gpui::Div> {
    svg_icon_btn(id, icon, 18.0, color, subtle_white(0.10))
        .flex_none()
        .w(px(44.))
        .h(px(44.))
        .rounded(px(12.))
}

/// The phone address bar: sidebar, Back, address pill (lock -> site info), Reload, tab count, More.
pub fn render_mobile_bar(win: &BrowserWindow, theme: &SpaceTheme, cx: &mut Context<BrowserWindow>) -> AnyElement {
    let data = &win.controller.read(cx).data;
    let tab = data.active_tab();
    let url = tab.map(|t| t.url.clone()).unwrap_or_default();
    let can_back = tab.is_some_and(|t| t.can_go_back);
    let host = display_host(&url);
    let label = SharedString::from(if host.is_empty() { "Search or enter address".to_owned() } else { host });
    let secure = url.starts_with("https://");
    let tab_count = data.tabs.len();
    let text = |a: f32| hex_rgba(theme.text_primary, a);

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .px(px(4.))
        .h(px(MOBILE_BAR_H))
        .w_full()
        .child(
            touch_btn("mb-sidebar", Icon::Sidebar, text(0.9))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| c.toggle_mobile_sidebar(cx))
                })),
        )
        .child(
            touch_btn("mb-back", Icon::Back, text(if can_back { 0.9 } else { 0.35 }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        if let Some(id) = c.data.active_tab_id() {
                            c.go_back(id, cx)
                        }
                    })
                })),
        )
        .child(
            div()
                .id("mb-address")
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .h(px(40.))
                .pr(px(12.))
                .rounded(px(20.))
                .bg(rgba(glass_fill()))
                .tactile()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        let cur = c.data.active_tab().map(|t| t.url.clone()).unwrap_or_default();
                        c.open_command_bar(cur, CommandBarMode::EditCurrentUrl, cx);
                    })
                }))
                .child(
                    div()
                        .id("mb-lock")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .w(px(40.))
                        .h(px(40.))
                        .tactile()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let pos = ev.position;
                                this.controller.update(cx, |c, cx| c.open_site_info_popover(pos, cx));
                            }),
                        )
                        .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation())
                        .child(ctrl_svg(if secure { Icon::Lock } else { Icon::Shield }, 14.0, text(0.7))),
                )
                .child(div().flex_1().min_w_0().truncate().text_size(spx(14.)).text_color(text(0.9)).child(label)),
        )
        .child(
            touch_btn("mb-reload", Icon::Reload, text(0.9)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let c = this.controller.read(cx);
                if let Some(id) = c.data.active_tab_id() {
                    c.engine.reload(id)
                }
            })),
        )
        .child(
            div()
                .id("mb-tabs")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(44.))
                .h(px(44.))
                .tactile()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| c.open_or_step_tab_switcher(0, cx))
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .min_w(px(24.))
                        .h(px(24.))
                        .px(px(4.))
                        .rounded(px(6.))
                        .border_2()
                        .border_color(text(0.8))
                        .text_size(spx(12.))
                        .text_color(text(0.9))
                        .child(if tab_count > 99 { SharedString::from("99+") } else { tab_count.to_string().into() }),
                ),
        )
        .child(
            touch_btn("mb-more", Icon::More, text(0.9)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |ctrl, cx| ctrl.toggle_mobile_menu(cx));
            })),
        )
        .into_any_element()
}

type MenuAction = fn(&mut BrowserController, &mut Context<BrowserController>);

/// The phone More sheet, next to whichever edge the address bar sits on.
fn render_mobile_menu(win: &BrowserWindow, theme: &SpaceTheme, window: &Window, cx: &mut Context<BrowserWindow>) -> AnyElement {
    let data = &win.controller.read(cx).data;
    let (desktop, bottom_bar) = (data.android_desktop_mode, data.android_bottom_address_bar);
    let items: [(&'static str, Icon, MenuAction); 9] = [
        ("New Tab", Icon::Plus, |c, cx| c.open_new_tab_page(cx)),
        ("Share Current Tab", Icon::External, |c, cx| c.share_active_tab(false, cx)),
        ("Share Clean Link", Icon::Link, |c, cx| c.share_active_tab(true, cx)),
        ("Desktop Site", Icon::AppWindow, |c, cx| c.set_android_desktop_mode(!c.data.android_desktop_mode, cx)),
        ("Find in Page", Icon::Search, |c, cx| c.execute_action(BrowserAction::ToggleFindInPage, cx)),
        ("New Split", Icon::Split, |c, cx| c.execute_action(BrowserAction::ToggleSplitView, cx)),
        ("History", Icon::RotateCcw, |c, cx| c.execute_action(BrowserAction::OpenHistory, cx)),
        ("Downloads", Icon::Download, |c, cx| c.execute_action(BrowserAction::OpenDownloads, cx)),
        ("Settings", Icon::Settings, |c, cx| c.execute_action(BrowserAction::OpenSettings, cx)),
    ];
    let row_h = 44.0;
    let vp = window.viewport_size();
    let (vp_w, vp_h) = (f32::from(vp.width), f32::from(vp.height));
    let [t, l, r, b] = safe_insets(window);
    let (w, h) = (260.0, items.len() as f32 * row_h + 12.0);
    let y = if bottom_bar { vp_h - b - MOBILE_BAR_H - h - 4.0 } else { t + MOBILE_BAR_H + 4.0 };
    let rect = clamp_box(vp_w - r - w - 6.0, y, w, h, [l, t, vp_w - r, vp_h - b]);
    let text = hex_rgba(theme.text_primary, 0.92);

    let rows = items.into_iter().enumerate().map(|(i, (label, icon, act))| {
        div()
            .id(("mb-menu", i))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(14.))
            .h(px(row_h))
            .rounded(px(10.))
            .hover(|s| s.bg(subtle_white(0.08)))
            .child(ctrl_svg(icon, 16.0, text))
            .child(div().flex_1().text_size(spx(14.)).text_color(text).child(label))
            .when(label == "Desktop Site" && desktop, |d| d.child(ctrl_svg(Icon::Check, 16.0, text)))
            .tactile()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, move |ctrl, cx| {
                    ctrl.set_mobile_menu_open(false, cx);
                    act(ctrl, cx);
                });
            }))
    }).collect::<Vec<_>>();
    let sheet = div()
        .absolute()
        .inset_0()
        .child(backdrop("mb-menu-dim", rgba(0x00000044), |this, cx| {
            this.controller.update(cx, |ctrl, cx| ctrl.set_mobile_menu_open(false, cx));
        }, cx))
        .child(
            place(
                rect,
                div()
                    .id("mb-menu-scroll")
                    .size_full()
                    .p(px(6.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(hex_rgba(theme.border, 0.6))
                    .bg(hex_rgba(theme.surface_bg, 0.98))
                    .overflow_y_scroll()
                    .children(rows),
            ),
        );
    arrive(sheet, "mb-menu-in", Tween::Enter, 0.0)
}

/// Phone panels that slide over the page: the More sheet, sidebar and drawer.
pub fn render_mobile_panels(
    win: &mut BrowserWindow,
    toast_alpha: f32,
    accent: arona_motion::ColorRgba,
    theme: &SpaceTheme,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    if !is_compact(window) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let [t, l, r, b] = safe_insets(window);
    let vp_w = f32::from(window.viewport_size().width);
    let (sidebar_open, drawer_open) = {
        let c = win.controller.read(cx);
        (c.mobile_sidebar_open, c.active_drawer.is_some())
    };
    if drawer_open {
        let w = (vp_w - l - r).max(260.0);
        let drawer = crate::drawer::render_drawer(win, w, window, cx);
        out.push(arrive(
            div()
                .absolute()
                .inset_0()
                .child(backdrop(
                    "mb-drawer-dim",
                    rgba(0x00000088),
                    |this, cx| this.controller.update(cx, |c, cx| {
                        c.active_drawer = None;
                        cx.notify();
                    }),
                    cx,
                ))
                .child(div().absolute().top(px(t)).bottom(px(b)).left(px(l)).w(px(w)).occlude().child(drawer)),
            "mb-drawer-in",
            Tween::Enter,
            0.0,
        ));
    }
    if sidebar_open {
        let w = win.sidebar_open_w;
        let sidebar = crate::sidebar::render_sidebar(win, w, toast_alpha, accent, theme, false, cx);
        out.push(arrive(
            div()
                .absolute()
                .inset_0()
                .child(backdrop(
                    "mb-sidebar-dim",
                    rgba(0x00000088),
                    |this, cx| this.controller.update(cx, |c, cx| c.set_mobile_sidebar_open(false, cx)),
                    cx,
                ))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(w + l))
                        .pt(px(t))
                        .pl(px(l))
                        .pb(px(b))
                        .flex()
                        .bg(hex_rgba(theme.sidebar_bg, 1.0))
                        .occlude()
                        .child(sidebar),
                ),
            "mb-sidebar-in",
            Tween::Enter,
            0.0,
        ));
    }
    if win.controller.read(cx).mobile_menu_open {
        out.push(render_mobile_menu(win, theme, window, cx));
    }
    out
}

/// `ctrl.inline_overlay` (Android popups) placed inside the safe area, over a dismissing backdrop.
pub fn render_inline_overlay(win: &BrowserWindow, window: &Window, cx: &mut Context<BrowserWindow>) -> Option<AnyElement> {
    let ctrl = win.controller.read(cx);
    let overlay = ctrl.inline_overlay.as_ref()?;
    let vp = window.viewport_size();
    let (vp_w, vp_h) = (f32::from(vp.width), f32::from(vp.height));
    let [t, l, r, b] = safe_insets(window);
    let area = [l, t, vp_w - r, vp_h - b];
    let (avail_w, avail_h) = (area[2] - l, area[3] - t);
    let compact = is_compact(window);
    let s = ts();
    // Sizes mirror the desktop popup windows' sizing in arona_state.
    let (dim, content): (u32, AnyElement) = match overlay {
        // The command bar draws its own dim + tap-outside close; it gets the whole safe area.
        InlineOverlay::CommandBar(view) => (0, place([l, t, avail_w, avail_h], view.clone()).into_any_element()),
        InlineOverlay::ContextMenu { view, anchor, dims } => {
            let rect = clamp_box(f32::from(anchor.x), f32::from(anchor.y), dims.0, dims.1, area);
            (0, place(rect, view.clone()).into_any_element())
        }
        InlineOverlay::SiteInfo { view, anchor } => {
            let internal = ctrl.data.active_tab().is_some_and(|t| is_internal_page_url(&t.url));
            let (w, h) = (376.0 * s, if internal { 204.0 } else { 592.0 } * s);
            let rect = if compact {
                // Bottom sheet on phones.
                clamp_box((vp_w - w) / 2.0, area[3] - h, w, h, area)
            } else {
                clamp_box(f32::from(anchor.x) - w / 2.0, f32::from(anchor.y) + 8.0, w, h, area)
            };
            (0x00000055, place(rect, view.clone()).into_any_element())
        }
        InlineOverlay::TabSwitcher(view) => {
            // ponytail: sized from the tab count like the desktop popup (header + rows + footer).
            let rows = ctrl.data.tabs.len().max(1) as f32;
            let h = ((63.0 + rows * 48.0 + 37.0 + 24.0).min(520.0)) * s;
            let w = (540.0 * s).min(avail_w - 16.0);
            let rect = clamp_box((vp_w - w) / 2.0, t + (avail_h - h).max(0.0) / 2.0, w, h, area);
            (0x00000055, place(rect, view.clone()).into_any_element())
        }
        InlineOverlay::ExtensionCluster { view, anchor } => {
            let count = ctrl.data.extensions_for_profile(ctrl.data.active_profile().id).len();
            let (w, h) = crate::extension_cluster::cluster_window_dimensions(count);
            let rect = clamp_box(f32::from(anchor.x) - w + 24.0, f32::from(anchor.y), w, h, area);
            (0x00000033, place(rect, view.clone()).into_any_element())
        }
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .child(arrive(
                backdrop("inline-overlay-dim", rgba(dim), dismiss_overlay, cx),
                "inline-overlay-dim-in",
                Tween::Dim,
                0.0,
            ))
            .child(content)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::clamp_box;

    #[test]
    fn clamp_box_stays_inside_area() {
        let area = [10.0, 20.0, 400.0, 800.0];
        // Overflowing right/bottom: pushed back in.
        assert_eq!(clamp_box(390.0, 790.0, 100.0, 50.0, area), [300.0, 750.0, 100.0, 50.0]);
        // Left/top of the safe area: pushed in.
        assert_eq!(clamp_box(0.0, 0.0, 100.0, 50.0, area), [10.0, 20.0, 100.0, 50.0]);
        // Bigger than the area: shrunk to fit.
        assert_eq!(clamp_box(0.0, 0.0, 1000.0, 1000.0, area), [10.0, 20.0, 390.0, 780.0]);
    }
}
