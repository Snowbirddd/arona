//! Left sidebar: navigation controls, URL pill, Favorites grid, Pinned Folders,
//! Today list + Clear sweep, Mini Media Player, Space & Profile dock, and resize handle.

mod footer;
mod header;
pub(crate) use header::address_kind;
mod media;
pub(crate) mod tabs;

use arona_ui_kit::motion::{Tactile as _, arrive, glide, glide_scope};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arona_core::url_util::display_host;
use arona_core::{
    BrowserAction, COLLAPSED_SIDEBAR_WIDTH, DownloadStatus, FolderId, SidebarNode, SpaceId, Tab,
    TabId, ToolbarLayout,
};
use arona_motion::ColorRgba;
use gpui::{
    AnimationExt, AnyElement, AnyView, App, ClickEvent, Context, Div, ElementId,
    FontWeight, Image, InteractiveElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, Render,
    Rgba, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Transformation, Window, WindowControlArea, div, linear_color_stop,
    linear_gradient, prelude::*, px, radians, relative, transparent_black,
};

use crate::browser_window::BrowserWindow;
use crate::command_bar::CommandBarMode;
use crate::context_menu::{ContextMenuAction, ContextMenuItem, build_space_context_menu};
use crate::state::{BrowserController, DrawerTab, SettingsSection, SidebarRename};
use crate::theme_util::{
    Icon, tween, ctrl_svg as icon, format_bytes as format_dl_bytes, hex_rgba, icon_btn,
    orbit_glass, render_site_glyph, spx, subtle_white, text_tooltip, text_tooltip_gated,
    to_gpui_rgba, tok, ts,
};

fn zendia() -> bool {
    tok(|t| t.ui_style) == arona_core::appearance::UiStyle::Zendia
}
/// Vertical gap between rows (their height is the `row_h` token, see `Sb::row_h`).
fn row_gap() -> f32 {
    if zendia() { 4.0 } else { 2.0 }
}
/// Space between the sidebar's edge and its content.
fn side_pad() -> f32 {
    if zendia() { 8.0 } else { BLOCK_GAP }
}
/// Space between the sidebar's blocks (design: 12px padding and 12px gap).
const BLOCK_GAP: f32 = 12.0;

/// Sidebar colours. The design's neutral greys (#1B1D22, #252932, #2A2D35 ... over #101114)
/// are expressed as alphas of the theme's primary text colour, so they track the Space theme
/// (custom sidebar colours, pure black) instead of being hard-coded.
#[derive(Clone, Copy)]
struct Palette {
    text: Rgba,
    icon: Rgba,
    dim: Rgba,
    label: Rgba,
    badge_text: Rgba,
    surface: Rgba,
    surface_hover: Rgba,
    row_hover: Rgba,
    active: Rgba,
    active_hover: Rgba,
    chip: Rgba,
    guide: Rgba,
    accent: Rgba,
    on_accent: Rgba,
    /// Edge of the active tab.
    outline: Rgba,
    /// Favorite tiles.
    tile: Rgba,
    tile_hover: Rgba,
    tile_active: Rgba,
    tile_active_hover: Rgba,
    tile_outline: Rgba,
    /// Card around a top-level folder and its edge (Zendia style only).
    card: Rgba,
    card_edge: Rgba,
    zendia: bool,
    /// Tooltip colours (`sidebar_bg`, `border`, `text_primary`).
    tip_rgb: (u32, u32),
}

impl Palette {
    fn new(theme: &arona_core::SpaceTheme, accent: Rgba) -> Self {
        let t = |a: f32| hex_rgba(theme.text_primary, a);
        let bg = tok(|t| t.tile_bg)
            .unwrap_or_else(|| arona_core::appearance::default_tile_bg(theme.sidebar_bg, theme.surface_bg));
        let tile_a = crate::theme_util::surface_alphas().0;
        let surface = hex_rgba(bg, tile_a);
        let surface_hover = hex_rgba(
            arona_core::appearance::mix(bg, theme.text_primary, 0.08),
            (tile_a + 0.10).min(1.0),
        );
        let active = hex_rgba(
            arona_core::appearance::mix(bg, theme.text_primary, 0.12),
            (tile_a + 0.14).min(1.0),
        );
        let active_hover = hex_rgba(
            arona_core::appearance::mix(bg, theme.text_primary, 0.18),
            (tile_a + 0.20).min(1.0),
        );
        let plain = Self {
            text: t(1.0),
            icon: t(0.75),
            dim: t(0.42),
            label: t(0.63),
            badge_text: t(0.84),
            surface,
            surface_hover,
            row_hover: t(0.05),
            active,
            active_hover,
            chip: t(0.118),
            guide: t(0.136),
            accent,
            on_accent: hex_rgba(tok(|t| t.on_accent), 1.0),
            outline: accent,
            tile: surface,
            tile_hover: surface_hover,
            tile_active: active,
            tile_active_hover: active_hover,
            tile_outline: accent,
            card: t(0.0),
            card_edge: t(0.0),
            zendia: zendia(),
            tip_rgb: (theme.sidebar_bg, theme.text_primary),
        };
        if !plain.zendia {
            return plain;
        }
        // Zendia: see-through plates and no accent outlines. On a light sidebar raised things are
        // white and sunken ones are ink; on a dark one everything is a layer of the text colour.
        let white = |a: f32| hex_rgba(0xFF_FFFF, a);
        if tok(|t| t.light) {
            Self {
                surface: t(0.07),
                surface_hover: t(0.11),
                row_hover: white(0.40),
                active: white(0.80),
                active_hover: white(0.80),
                outline: white(0.95),
                chip: t(0.10),
                tile: t(0.055),
                tile_hover: white(0.68),
                tile_active: white(0.78),
                tile_active_hover: white(0.78),
                tile_outline: t(0.12),
                card: white(0.28),
                card_edge: white(0.42),
                ..plain
            }
        } else {
            Self {
                surface: t(0.11),
                surface_hover: t(0.18),
                row_hover: t(0.08),
                active: t(0.17),
                active_hover: t(0.17),
                outline: t(0.22),
                chip: t(0.14),
                tile: t(0.085),
                tile_hover: t(0.18),
                tile_active: t(0.16),
                tile_active_hover: t(0.18),
                tile_outline: t(0.24),
                card: t(0.045),
                card_edge: t(0.05),
                ..plain
            }
        }
    }

    fn tip(self, text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
        let (bg, fg) = self.tip_rgb;
        text_tooltip(text, bg, fg)
    }
}

/// Per-frame inputs of the section renderers. Borrows the controller instead of cloning it.
struct Sb<'a> {
    ctrl: &'a BrowserController,
    space: Option<&'a arona_core::Space>,
    theme: &'a arona_core::SpaceTheme,
    pal: Palette,
    /// Narrow sidebar: smaller buttons, and secondary labels/badges are dropped.
    compact: bool,
    /// Zen CollapsedSidebar mode: 52px icon-only vertical rail.
    rail_mode: bool,
    /// Row height: the `row_h` token grown with the text scale.
    row_h: f32,
    /// Width of the full sidebar without its side padding.
    inner_w: f32,
    visible_ids: Vec<TabId>,
    /// Touch input: hover-only actions always show and icon buttons grow toward finger size.
    touch: bool,
}

impl<'a> Sb<'a> {
    /// Icon button size: `n` for a mouse, up to the row height (max 40px) for a finger.
    fn hit(&self, n: f32) -> f32 {
        if self.touch { n.max(self.row_h.min(40.0)) } else { n }
    }

    /// A tab with its favicon and whether it has a live view.
    fn entry(&self, id: TabId) -> Option<(&'a Tab, Option<Arc<Image>>, bool)> {
        let tab = self.ctrl.data.tabs.get(&id)?;
        Some((
            tab,
            self.ctrl.favicon_for_url(&tab.url),
            self.ctrl.engine.has_view(id),
        ))
    }

    /// The active profile's favorites, in order.
    fn favorite_ids(&self) -> impl Iterator<Item = TabId> + 'a {
        let data = &self.ctrl.data;
        let profile = data.active_profile().id;
        data.favorites
            .iter()
            .filter(move |f| f.profile_id == profile)
            .map(|f| f.tab_id)
    }
}

/// Square, transparent icon button (design: 32x32, radius 8).
fn square_btn(id: impl Into<ElementId>, size: f32, pal: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(8.))
        .hover(move |s| s.bg(pal.row_hover))
        .tactile()
}

/// 34x34 centered icon tile for the CollapsedSidebar rail (Favorites, Pinned, and Today tabs).
#[allow(clippy::too_many_arguments)]
fn rail_tab_tile(
    s: &Sb,
    id: impl Into<ElementId>,
    spin_id: impl Into<ElementId>,
    tab: &Tab,
    favicon: Option<Arc<Image>>,
    is_visible: bool,
    is_focused: bool,
    surface_idle: bool,
    cx: &Context<BrowserWindow>,
) -> Stateful<Div> {
    let pal = s.pal;
    let tid = tab.id;
    let title = tab.display_title();
    let tile = div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(34.))
        .rounded(px(9.))
        .border_1()
        .border_color(if is_focused {
            if surface_idle { pal.tile_outline } else { pal.outline }
        } else {
            gpui::hsla_to_rgba(transparent_black())
        })
        .when(is_visible, |d| d.bg(pal.active))
        .when(!is_visible && surface_idle, |d| d.bg(pal.tile))
        .hover(move |d| {
            d.bg(if is_visible {
                pal.active_hover
            } else if surface_idle {
                pal.tile_hover
            } else {
                pal.row_hover
            })
        })
        .tactile()
        .tooltip(pal.tip(tab_tooltip_for(s, tab)))
        .when(is_focused && !pal.zendia, |d| {
            d.child(arrive(
                div()
                    .absolute()
                    .left(px(2.))
                    .w(px(2.5))
                    .h(px(14.))
                    .rounded_full()
                    .bg(pal.accent),
                "rail-focus",
                arona_motion::Tween::Settle,
                0.,
            ))
        })
        .child(
            div()
                .flex_none()
                .child(render_site_icon(
                    spin_id,
                    favicon,
                    &tab.url,
                    title,
                    tab.is_loading,
                    18.0,
                    &s.theme,
                )),
        )
        .when(tab.is_playing_audio || tab.is_muted, |d| {
            d.child(arrive(
                div()
                    .absolute()
                    .top(px(3.))
                    .right(px(3.))
                    .w(px(6.))
                    .h(px(6.))
                    .rounded_full()
                    .bg(if tab.is_muted { pal.dim } else { pal.accent }),
                if tab.is_muted { "rail-muted" } else { "rail-audible" },
                arona_motion::Tween::Fade,
                0.,
            ))
        });
    tab_drag(tile, tid, title.to_owned(), s, cx).on_mouse_down(
        MouseButton::Middle,
        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            this.controller
                .update(cx, |c, cx| c.close_tab_without_switching(tid, cx));
        }),
    )
}

/// What the mini media player shows; kept after playback stops so the card can animate out.
#[derive(Clone)]
pub(crate) struct MediaSnapshot {
    tab_id: TabId,
    title: String,
    url: String,
    favicon: Option<Arc<Image>>,
    muted: bool,
    playing: bool,
    pub volume_pct: u8,
}

#[derive(Clone)]
pub(crate) struct DraggedTab {
    pub(crate) tab_id: TabId,
    pub(crate) title: String,
}

struct DragTabPreview {
    title: String,
    bg_rgb: u32,
    text_rgb: u32,
}

impl Render for DragTabPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded_lg()
            .border_1()
            .text_xs()
            .bg(hex_rgba(self.bg_rgb, 0.85))
            .border_color(subtle_white(0.16))
            .text_color(hex_rgba(self.text_rgb, 0.94))
            .max_w(px(180.))
            .truncate()
            .child(SharedString::from(self.title.clone()))
            .with_animation(
                "drag-tab-preview-fade",
                tween(arona_motion::Tween::Fade),
                |el, delta| el.opacity(0.6 + 0.4 * delta.clamp(0.0, 1.0)),
            )
    }
}

/// Makes `el` draggable as tab `tab_id`, with a floating title preview.
fn tab_drag(
    el: Stateful<Div>,
    tab_id: TabId,
    title: String,
    s: &Sb,
    cx: &Context<BrowserWindow>,
) -> Stateful<Div> {
    let (bg_rgb, text_rgb) = (s.theme.surface_bg, s.theme.text_primary);
    let weak = cx.weak_entity();
    el.on_drag(
        DraggedTab { tab_id, title },
        move |dragged, _offset, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |_, cx| {
                let _ = weak.update(cx, |win, cx| {
                    win.dragging_tab_id = Some(tab_id);
                    cx.notify();
                });
            });
            cx.new(|_| DragTabPreview {
                title: dragged.title.clone(),
                bg_rgb,
                text_rgb,
            })
        },
    )
}

/// Drop listener: runs `f` with the dropped tab, then ends the drag.
fn on_tab_drop<R>(
    cx: &Context<BrowserWindow>,
    f: impl Fn(&mut BrowserController, TabId, &mut Context<BrowserController>) -> R + 'static,
) -> impl Fn(&DraggedTab, &mut Window, &mut App) + 'static {
    cx.listener(move |this, dragged: &DraggedTab, _, cx| {
        this.controller.update(cx, |c, cx| f(c, dragged.tab_id, cx));
        this.clear_tab_drag(cx);
    })
}

/// Click listener that runs `f` on the controller; the click goes no further.
fn on_ctrl<R>(
    cx: &Context<BrowserWindow>,
    f: impl Fn(&mut BrowserController, &mut Context<BrowserController>) -> R + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, _: &ClickEvent, _, cx| {
        cx.stop_propagation();
        this.controller.update(cx, |c, cx| f(c, cx));
    })
}

/// `on_hover` listener mirroring the hover state into a `BrowserWindow` flag.
fn hover_flag(
    cx: &Context<BrowserWindow>,
    flag: fn(&mut BrowserWindow) -> &mut bool,
) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    cx.listener(move |this, hovered: &bool, _, cx| {
        let f = flag(this);
        if *f != *hovered {
            *f = *hovered;
            cx.notify();
        }
    })
}

/// `on_hover` listener tracking which row (`id`) is hovered in a `BrowserWindow` slot.
fn hover_id<T: PartialEq + Copy + 'static>(
    cx: &Context<BrowserWindow>,
    id: T,
    slot: fn(&mut BrowserWindow) -> &mut Option<T>,
) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    cx.listener(move |this, hovered: &bool, _, cx| {
        let slot = slot(this);
        if *hovered && *slot != Some(id) {
            *slot = Some(id);
        } else if !*hovered && *slot == Some(id) {
            *slot = None;
        } else {
            return;
        }
        cx.notify();
    })
}

/// Spring host that grows to `total` px (8px of it top padding) while `show`, and collapses
/// to nothing otherwise (calling `on_hidden` once it has). `total` may change while it is open.
fn reveal_host(
    host: Stateful<Div>,
    id: &'static str,
    spring_token: arona_motion::SpringToken,
    show: bool,
    total: f32,
    child: Option<AnyElement>,
    on_hidden: impl FnOnce() + 'static,
) -> impl IntoElement {
    let reveal = move |total: f32| {
        host.with_spring(
            id,
            crate::theme_util::spring_to(spring_token, show),
            move |el, phase| {
                let t = phase.0.clamp(0.0, 1.0);
                if !show && t <= 0.01 {
                    on_hidden();
                    el.h(px(0.))
                        .pt(px(0.))
                        .opacity(0.0)
                        .overflow_hidden()
                        .invisible()
                } else {
                    el.h(px(total * t))
                        .pt(px(8.0 * t))
                        .opacity(t)
                        .overflow_hidden()
                        .when(t < 0.02, |d| d.invisible())
                        .children(child)
                }
            },
        )
    };
    div().flex_none().with_spring(
        (id, 1usize),
        crate::theme_util::spring_to(spring_token, total).with_epsilon(0.25),
        move |el, total| el.child(reveal(total)),
    )
}

/// Row action buttons that slide in from the right over a fade of the sidebar colour while
/// `shown`. `base` carries the caller's id, padding and gap.
fn hover_actions(
    base: Stateful<Div>,
    anim_id: impl Into<ElementId>,
    s: &Sb,
    fade_stop: f32,
    slide: f32,
    shown: bool,
    buttons: Vec<AnyElement>,
) -> impl IntoElement {
    let shown = shown || s.touch; // no hover on touch screens
    let side = ColorRgba::from_hex(s.theme.sidebar_bg);
    let mut fade = ColorRgba::from_hex(s.theme.frame_bg).lerp(side, 0.55); // the window chrome colour
    if s.pal.zendia {
        // Its rows are lighter than the chrome, so the fade is too.
        fade = if tok(|t| t.light) {
            fade.lerp(ColorRgba::from_hex(0xFF_FFFF), 0.6)
        } else {
            fade.lerp(ColorRgba::from_hex(s.theme.text_primary), 0.12)
        };
    }
    base.absolute()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .rounded_r(px(8.))
        .bg(linear_gradient(
            90.0,
            linear_color_stop(crate::theme_util::to_gpui_rgba(fade.with_alpha(0.0)), 0.0),
            linear_color_stop(crate::theme_util::to_gpui_rgba(fade.with_alpha(0.94)), fade_stop),
        ))
        .with_spring(
            anim_id,
            crate::theme_util::spring_to(arona_motion::SpringToken::Edge, shown),
            move |el, phase| {
                let alpha = phase.0.clamp(0.0, 1.0);
                if !shown && alpha < 0.02 {
                    el.right(px(-slide)).opacity(0.0).invisible()
                } else {
                    el.right(px(-(1.0 - alpha) * slide))
                        .opacity(alpha)
                        .children(buttons)
                }
            },
        )
}

/// `label`, or the inline rename field (clicks inside it don't reach the row) while `target`
/// is being renamed.
fn label_or_rename(s: &Sb, win: &BrowserWindow, target: SidebarRename, label: Div) -> AnyElement {
    if s.ctrl.sidebar_rename != Some(target) {
        return label.into_any_element();
    }
    arrive(
        div()
            .flex_1()
            .min_w_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(win.rename_input.clone()),
        "sb-rename-in",
        arona_motion::Tween::Fade,
        0.,
    )
}

/// Hover text for a tab row / favorite tile: title, URL (cut to ~90 chars), and status metadata.
#[cfg(test)]
pub(crate) fn tab_tooltip_text(title: &str, url: &str) -> String {
    tab_tooltip_with_meta(title, url, false, false, None)
}

fn tab_tooltip_for(s: &Sb, tab: &Tab) -> String {
    let z = if (tab.zoom - 1.0).abs() > 0.004 {
        tab.zoom
    } else {
        s.ctrl.data.site_zoom(&tab.url)
    };
    let zoom_pct = ((z - 1.0).abs() > 0.004).then(|| (z * 100.0).round() as u32);
    tab_tooltip_with_meta(
        tab.display_title(),
        &tab.url,
        tab.is_playing_audio,
        tab.is_muted,
        zoom_pct,
    )
}

pub(crate) fn tab_tooltip_with_meta(
    title: &str,
    url: &str,
    is_playing_audio: bool,
    is_muted: bool,
    zoom_pct: Option<u32>,
) -> String {
    fn cut(s: &str, max: usize) -> String {
        if s.chars().count() > max {
            let mut out: String = s.chars().take(max).collect();
            out.push('…');
            out
        } else {
            s.to_owned()
        }
    }
    let url = url.trim();
    let mut out = if url.is_empty() || url == title {
        cut(title, 120)
    } else {
        format!("{}\n{}", cut(title, 120), cut(url, 90))
    };

    let mut status = Vec::new();
    if is_playing_audio {
        status.push("Playing audio".to_owned());
    }
    if is_muted {
        status.push("Muted".to_owned());
    }
    if let Some(pct) = zoom_pct.filter(|&p| p != 100) {
        status.push(format!("Zoom {pct}%"));
    }
    if !status.is_empty() {
        let host = arona_core::url_util::display_host(url);
        if !host.is_empty() && url != title {
            out.push('\n');
            out.push_str(&host);
            out.push_str(" · ");
            out.push_str(&status.join(" · "));
        } else {
            out.push('\n');
            out.push_str(&status.join(" · "));
        }
    }
    out
}

/// Pinned tab ids in sidebar order; with `visible_only`, children of collapsed folders are skipped.
fn collect_pinned_ids(nodes: &[SidebarNode], visible_only: bool, out: &mut Vec<TabId>) {
    for node in nodes {
        match node {
            SidebarNode::Tab { tab_id } => out.push(*tab_id),
            SidebarNode::Folder {
                collapsed,
                children,
                ..
            } => {
                if !(visible_only && *collapsed) {
                    collect_pinned_ids(children, visible_only, out);
                }
            }
        }
    }
}

/// Shift+click range: every row from `anchor` to `target` (inclusive, in `list` order).
/// Falls back to just `target` when the anchor is not in the same list.
fn select_range(list: &[TabId], anchor: Option<TabId>, target: TabId) -> Vec<TabId> {
    let pos = |id: TabId| list.iter().position(|&x| x == id);
    match (anchor.and_then(pos), pos(target)) {
        (Some(a), Some(t)) => list[a.min(t)..=a.max(t)].to_vec(),
        _ => vec![target],
    }
}

/// Site icon, or a spinner while the page loads; each fades in when it takes over.
fn render_site_icon(
    anim_id: impl Into<ElementId>,
    favicon: Option<Arc<Image>>,
    url: &str,
    title: &str,
    is_loading: bool,
    size_px: f32,
    theme: &arona_core::SpaceTheme,
) -> AnyElement {
    let tile = div().flex_none().size(px(size_px));
    let tile = if is_loading {
        tile.flex()
            .items_center()
            .justify_center()
            .rounded(px((size_px * 0.25).max(3.0)))
            .bg(hex_rgba(theme.accent, 0.18))
            .child(crate::theme_util::spinner("spin", (size_px - 4.0).max(8.0), hex_rgba(theme.accent, 1.0)))
    } else {
        tile.child(render_site_glyph(favicon, url, title, size_px))
    };
    arrive(tile, (anim_id.into(), if is_loading { "loading" } else { "loaded" }), arona_motion::Tween::Fade, 0.)
}

/// Leading mark of a toast: a tick that pops in after copying something, a dot otherwise.
// ponytail: goes by the message text; give toasts a kind once a second kind needs its own mark.
pub(crate) fn toast_mark(msg: &str, seq: u64, accent: Rgba) -> AnyElement {
    if msg.starts_with("Copied") {
        return crate::theme_util::check_pop(("toast-tick", seq), 13.0, accent).into_any_element();
    }
    div().size(px(5.)).rounded_full().flex_none().bg(accent).into_any_element()
}

/// Recursively collects `(FolderId, name)` pairs from a pinned `SidebarNode` tree.
fn collect_folders(nodes: &[SidebarNode], out: &mut Vec<(FolderId, String)>) {
    for node in nodes {
        if let SidebarNode::Folder {
            id, name, children, ..
        } = node
        {
            out.push((*id, name.clone()));
            collect_folders(children, out);
        }
    }
}

/// Returns `true` if `target` exists anywhere in the pinned `SidebarNode` tree.
fn contains_folder(nodes: &[SidebarNode], target: FolderId) -> bool {
    nodes.iter().any(|node| match node {
        SidebarNode::Folder { id, children, .. } => {
            *id == target || contains_folder(children, target)
        }
        SidebarNode::Tab { .. } => false,
    })
}

/// Computes the total pixel height occupied by a slice of pinned `SidebarNode`s: every
/// rendered row (tab or folder header) is `row_h` plus the `row_gap()` that precedes it, and an
/// open folder adds its descendants. Pinned ids missing from `tabs` render no row.
fn calculate_nodes_height(nodes: &[SidebarNode], tabs: &HashMap<TabId, Tab>, row_h: f32) -> f32 {
    nodes
        .iter()
        .map(|node| match node {
            SidebarNode::Tab { tab_id } if !tabs.contains_key(tab_id) => 0.0,
            SidebarNode::Tab { .. } => row_h + row_gap(),
            SidebarNode::Folder {
                collapsed: true, ..
            } => row_h + row_gap(),
            SidebarNode::Folder { children, .. } => {
                row_h + row_gap() + calculate_nodes_height(children, tabs, row_h)
            }
        })
        .sum()
}

/// Hover-reveal of the collapsed sidebar: an edge dwell (so brushing the edge does nothing),
/// then a grace period with an intent cone (so overshooting, or heading back toward the panel,
/// never closes it).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Reveal {
    #[default]
    Hidden,
    /// Pointer in the edge strip since `since`.
    Arming { since: Instant },
    /// Open. `left_at`: when the pointer left the panel and stopped heading back to it.
    Shown {
        left_at: Option<Instant>,
        last: (f32, f32),
    },
}

impl Reveal {
    /// Edge strip that arms the reveal, and the edge itself, which reveals at once.
    pub(crate) const EDGE: f32 = 8.0;
    const SLAM: f32 = 1.0;
    const DWELL: Duration = arona_motion::timing::HOVER_DWELL;
    const GRACE: Duration = arona_motion::timing::HOVER_GRACE;
    /// Slack right of the panel that still counts as inside, and the distance that hides at once.
    const MARGIN: f32 = 24.0;
    const FAR: f32 = 160.0;

    pub(crate) fn is_shown(self) -> bool {
        matches!(self, Self::Shown { .. })
    }

    /// Next state for the pointer at `pos` (window-logical px; `None`: not over this window, or
    /// a button held while not shown) at `now`, with edge trigger `trigger_edge` and expanded `width`.
    pub(crate) fn step_zone(
        self,
        pos: Option<(f32, f32)>,
        now: Instant,
        trigger_edge: f32,
        allow_slam: bool,
        width: f32,
    ) -> Self {
        let x = pos.map_or(f32::NAN, |p| p.0);
        let slam = allow_slam && (0.0..=Self::SLAM).contains(&x);
        match self {
            Self::Hidden | Self::Arming { .. } if !(0.0..=trigger_edge).contains(&x) => {
                Self::Hidden
            }
            Self::Hidden if !slam => Self::Arming { since: now },
            Self::Arming { since } if !slam && now.duration_since(since) < Self::DWELL => self,
            Self::Hidden | Self::Arming { .. } => Self::Shown {
                left_at: None,
                last: pos.unwrap_or_default(),
            },
            Self::Shown { left_at, last } => {
                // Inside, or moving back toward the panel within a ~60 degree cone.
                let toward = pos.is_some_and(|(x, y)| {
                    let (dx, dy) = (x - last.0, y - last.1);
                    x <= width + Self::MARGIN || (dx < 0.0 && dy.abs() <= -dx * 1.8)
                });
                let left_at = left_at.unwrap_or(now);
                if toward {
                    Self::Shown {
                        left_at: None,
                        last: pos.unwrap_or(last),
                    }
                } else if x > width + Self::FAR || now.duration_since(left_at) >= Self::GRACE {
                    Self::Hidden
                } else {
                    Self::Shown {
                        left_at: Some(left_at),
                        last: pos.unwrap_or(last),
                    }
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn step(self, pos: Option<(f32, f32)>, now: Instant, width: f32) -> Self {
        self.step_zone(pos, now, Self::EDGE, true, width)
    }
}

pub fn render_sidebar(
    win: &mut BrowserWindow,
    sidebar_width: f32,
    toast_alpha: f32,
    accent: ColorRgba,
    theme: &arona_core::SpaceTheme,
    is_maximized: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    if sidebar_width <= 2.0 {
        win.hovered_tab = None;
        win.hovered_folder = None;
        win.hovered_pinned_hdr = false;
        win.sidebar_hovered = false;
        win.media_trigger_hovered = false;
        win.media_panel_hovered = false;
        win.downloads_trigger_hovered = false;
        win.downloads_flyout_hovered = false;
        win.downloads_flyout_pinned = false;
        win.usage_trigger_hovered = false;
        win.usage_flyout_hovered = false;
        win.usage_flyout_pinned = false;
        win.vpn_trigger_hovered = false;
        win.vpn_flyout_hovered = false;
        win.vpn_flyout_pinned = false;
        return div()
            .w(px(0.))
            .h_full()
            .overflow_hidden()
            .into_any_element();
    }

    let controller = win.controller.clone();
    let ctrl = controller.read(cx);
    let data = &ctrl.data;
    let space = data.active_space();
    let accent_gpui = to_gpui_rgba(accent);
    let layout = data.effective_toolbar_layout();
    let logical_rail =
        layout == ToolbarLayout::CollapsedSidebar && !win.sidebar_hover_reveal && !win.compact_ui;
    // While the width spring travels between the icon rail and the full sidebar, switch the
    // *visual* layout at the midpoint so neither layout is squeezed into / stretched past the
    // animated container (black void on collapse, clipped 220px layout on expand).
    let full_w = if logical_rail {
        tok(|t| t.sidebar_w).max(160.0)
    } else {
        win.sidebar_open_w.max(160.0)
    };
    let rail_mid = (COLLAPSED_SIDEBAR_WIDTH + full_w) * 0.5;
    let rail_transition = layout == ToolbarLayout::CollapsedSidebar
        && !win.compact_ui
        && !win.dragging_sidebar
        && win.sidebar_width_spring.target() >= COLLAPSED_SIDEBAR_WIDTH - 0.5
        && sidebar_width > COLLAPSED_SIDEBAR_WIDTH + 0.5
        && sidebar_width < full_w - 0.5;
    let rail_mode = if rail_transition {
        sidebar_width <= rail_mid
    } else {
        logical_rail
    };
    let s = Sb {
        ctrl,
        space,
        pal: Palette::new(theme, accent_gpui),
        theme,
        compact: if rail_mode {
            win.sidebar_open_w < 220.0
        } else {
            full_w < 220.0
        },
        rail_mode,
        row_h: tok(|t| t.row_h) * ts(),
        inner_w: full_w - 2.0 * side_pad(),
        visible_ids: data.visible_tab_ids(),
        touch: win.touch_ui,
    };

    let active_space_id = data.active_space_id;
    let mut shown: Vec<TabId> = s.favorite_ids().collect();
    if let Some(sp) = space {
        sp.collect_pinned_tab_ids(&mut shown);
        shown.extend(&sp.today);
    }
    let current_tab_ids: HashSet<TabId> = shown
        .into_iter()
        .filter(|id| data.tabs.contains_key(id))
        .collect();
    if win.last_space_id != Some(active_space_id) {
        if let Some(prev_id) = win.last_space_id {
            win.space_switch_seq = win.space_switch_seq.wrapping_add(1);
            let idx = |id| data.spaces.iter().position(|sp| sp.id == id);
            win.space_switch_dir = match (idx(prev_id), idx(active_space_id)) {
                (Some(p), Some(c)) if c < p => -1,
                _ => 1,
            };
            win.hovered_tab = None;
            win.hovered_folder = None;
            win.hovered_pinned_hdr = false;
        }
        win.last_space_id = Some(active_space_id);
        win.selected_tabs.clear();
        win.select_anchor = None;
    } else {
        win.selected_tabs.retain(|id| {
            current_tab_ids.contains(id) && !data.favorites.iter().any(|f| f.tab_id == *id)
        });
    }
    if win
        .hovered_tab
        .is_some_and(|id| !current_tab_ids.contains(&id))
    {
        win.hovered_tab = None;
    }
    if let Some(fid) = win.hovered_folder
        && !contains_folder(space.map_or(&[][..], |sp| &sp.pinned), fid)
    {
        win.hovered_folder = None;
    }

    // Status toast, docked above the footer.
    let toast_a = toast_alpha.clamp(0.0, 1.0);
    let status_toast = win
        .last_toast
        .as_ref()
        .filter(|_| toast_a > 0.02)
        .map(|(msg, seq)| {
            div()
                .flex_none()
                .h(px((8.0 + 28.0 * ts()) * toast_a))
                .pt(px(8.0 * toast_a))
                .overflow_hidden()
                .opacity(toast_a)
                .child(
                    orbit_glass(
                        div()
                            .w_full()
                            .h(spx(28.))
                            .px(px(10.))
                            .rounded(px(9.))
                            .flex()
                            .items_center()
                            .gap(px(6.)),
                    )
                    .bg(hex_rgba(s.theme.surface_bg, 0.94))
                    .border_color(hex_rgba(s.theme.accent, 0.55))
                    .child(toast_mark(msg, *seq, accent_gpui))
                    .child(arrive(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(hex_rgba(s.theme.text_primary, 0.96))
                            .truncate()
                            .child(SharedString::from(msg.clone())),
                        ("toast-text", ctrl.toast_seq),
                        arona_motion::Tween::Fade,
                        0.,
                    )),
                )
        });

    let target_sidebar_width = win.sidebar_open_w;
    let (content_w, content_alpha) = if rail_transition {
        // Content tracks the animated width exactly and dips through the midpoint, so the
        // rail <-> full swap is a cross-fade rather than a pop.
        let span = (full_w - COLLAPSED_SIDEBAR_WIDTH).max(1.0);
        let alpha = ((sidebar_width - rail_mid).abs() / (span * 0.2)).clamp(0.0, 1.0);
        (sidebar_width, alpha)
    } else if rail_mode {
        (
            COLLAPSED_SIDEBAR_WIDTH,
            ((sidebar_width - 12.0) / (COLLAPSED_SIDEBAR_WIDTH - 12.0)).clamp(0.0, 1.0),
        )
    } else {
        (
            target_sidebar_width.max(160.0),
            ((sidebar_width - 28.0) / (target_sidebar_width * 0.45).max(40.0)).clamp(0.0, 1.0),
        )
    };
    let [downloads_flyout, footer] = footer::render(&s, win, cx);
    let show_resize_grip = layout != ToolbarLayout::CollapsedSidebar;

    // Combine Sidebar + Resize Handle
    div()
        .id("sidebar")
        .relative()
        .flex()
        .w(px(sidebar_width))
        .h_full()
        .overflow_hidden()
        .when(s.pal.zendia, |d| d.on_hover(hover_flag(cx, |w| &mut w.sidebar_hovered)))
        .child(glide_scope(
            ("sb-column", usize::from(rail_mode)),
            div()
                .w(px(content_w))
                .flex_none()
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .when(rail_mode, |d| d.items_center().py(px(8.)))
                .when(!rail_mode, |d| d.px(px(side_pad())).pb(px(side_pad())))
                .text_size(spx(if s.pal.zendia { 12.5 } else { 13. }))
                .text_color(s.pal.text)
                .opacity(content_alpha)
                .when(content_alpha < 0.02, |d| d.invisible())
                .children({
                    let mut hdr = header::render(
                        &s,
                        is_maximized,
                        (1.0 - win.toolbar_mode_spring.value()).clamp(0.0, 1.0),
                        win.transitioning_from_rail,
                        cx,
                    );
                    if rail_transition {
                        // The morph layer below draws the favorites; keep their space.
                        let i = if rail_mode { 1 } else { 2 };
                        let real = std::mem::replace(&mut hdr[i], div().into_any_element());
                        hdr[i] = div().w_full().invisible().child(real).into_any_element();
                    }
                    hdr
                })
                // The list slides as one block when the Favorites above it gain or lose a row.
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .overflow_hidden()
                        .child(glide(
                            "sb-tabs-block",
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .w_full()
                                .min_h_0()
                                .child(tabs::render(&s, win, cx)),
                        )),
                )
                .when(!rail_mode, |d| {
                    d.children(status_toast)
                        .child(downloads_flyout)
                        .child(media::render(&s, win, cx))
                })
                .child(footer),
        ))
        .when(rail_transition, |d| {
            let t = (sidebar_width - COLLAPSED_SIDEBAR_WIDTH) / (full_w - COLLAPSED_SIDEBAR_WIDTH).max(1.0);
            d.child(header::render_fav_morph(
                &s,
                t,
                full_w,
                (1.0 - win.toolbar_mode_spring.value()).clamp(0.0, 1.0),
                win.transitioning_from_rail,
            ))
        })
        .when(show_resize_grip, |d| {
            d.child(
                div()
                    .id("sb-resize-grip")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(8.))
                    .cursor_col_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, _| {
                            this.dragging_sidebar = true;
                            this.drag_start_x = f32::from(ev.position.x);
                            this.drag_start_width = this.sidebar_width_spring.value();
                        }),
                    ),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_range_spans_anchor_to_target_in_either_direction() {
        let ids: Vec<TabId> = (0..5).map(|_| TabId::new()).collect();
        assert_eq!(
            select_range(&ids, Some(ids[1]), ids[3]),
            ids[1..=3].to_vec()
        );
        assert_eq!(
            select_range(&ids, Some(ids[3]), ids[1]),
            ids[1..=3].to_vec()
        );
        assert_eq!(select_range(&ids, Some(ids[2]), ids[2]), vec![ids[2]]);
        // Anchor missing or in another list: only the clicked row.
        assert_eq!(select_range(&ids, None, ids[4]), vec![ids[4]]);
        assert_eq!(select_range(&ids, Some(TabId::new()), ids[0]), vec![ids[0]]);
    }

    #[test]
    fn tooltip_text_cuts_long_urls() {
        let url = format!("https://example.com/{}", "a".repeat(200));
        let text = tab_tooltip_text("Title", &url);
        let (title, cut) = text.split_once('\n').unwrap();
        assert_eq!(title, "Title");
        assert_eq!(cut.chars().count(), 91);
        assert!(cut.ends_with('…'));
        assert_eq!(tab_tooltip_text("Title", ""), "Title");

        let meta = tab_tooltip_with_meta(
            "Docs",
            "https://example.com/guide",
            true,
            false,
            Some(125),
        );
        assert!(meta.contains("example.com · Playing audio · Zoom 125%"));
    }

    #[test]
    fn address_badges_only_state_facts() {
        use header::address_kind;
        assert_eq!(
            address_kind("http://10.0.0.5:8080/"),
            (Icon::Server, Some("Local"))
        );
        assert_eq!(
            address_kind("https://192.168.1.1"),
            (Icon::Server, Some("Local"))
        );
        assert_eq!(
            address_kind("http://[::1]:3000"),
            (Icon::Server, Some("Local"))
        );
        assert_eq!(
            address_kind("http://nas.local"),
            (Icon::Server, Some("Local"))
        );
        assert_eq!(
            address_kind("http://localhost:5173"),
            (Icon::Server, Some("Local"))
        );
        assert_eq!(
            address_kind("http://example.com"),
            (Icon::Alert, Some("Not secure"))
        );
        assert_eq!(address_kind("https://example.com"), (Icon::Lock, None));
        assert_eq!(address_kind("https://8.8.8.8"), (Icon::Lock, None));
        assert_eq!(address_kind("arona://newtab"), (Icon::Search, None));
        assert_eq!(address_kind("arona://settings"), (Icon::Globe, None));
    }

    #[test]
    fn edge_reveal_needs_dwell_and_survives_overshoot() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let w = 240.0;
        let run = |steps: &[(Option<(f32, f32)>, u64)]| {
            steps
                .iter()
                .fold(Reveal::Hidden, |r, &(p, t)| r.step(p, ms(t), w))
        };
        // A brush shorter than the dwell, or a click-drag across the edge, does nothing.
        assert_eq!(
            run(&[(Some((4.0, 300.0)), 0), (Some((40.0, 300.0)), 50)]),
            Reveal::Hidden
        );
        assert_eq!(run(&[(None, 0), (None, 200)]), Reveal::Hidden);
        // Resting in the strip past the dwell reveals; slamming into the edge reveals at once.
        assert!(run(&[(Some((4.0, 300.0)), 0), (Some((5.0, 302.0)), 100)]).is_shown());
        assert!(!run(&[(Some((4.0, 300.0)), 0), (Some((5.0, 302.0)), 60)]).is_shown());
        assert!(run(&[(Some((0.0, 300.0)), 0)]).is_shown());
        let open = run(&[(Some((0.0, 300.0)), 0), (Some((120.0, 300.0)), 10)]);
        // Inside the panel (and its margin) it stays open however long.
        assert!(open.step(Some((250.0, 500.0)), ms(5000), w).is_shown());
        // Overshoot: open during the grace period, and heading back (diagonally) keeps it open.
        let out = open.step(Some((300.0, 300.0)), ms(20), w);
        assert!(out.step(Some((310.0, 305.0)), ms(200), w).is_shown());
        let back = out.step(Some((290.0, 315.0)), ms(900), w);
        assert!(back.step(Some((280.0, 330.0)), ms(1300), w).is_shown());
        // Moving away past the grace period, far away, or out of the window hides it.
        assert_eq!(out.step(Some((330.0, 300.0)), ms(400), w), Reveal::Hidden);
        assert_eq!(
            open.step(Some((w + 200.0, 300.0)), ms(20), w),
            Reveal::Hidden
        );
        assert_eq!(
            open.step(None, ms(20), w).step(None, ms(400), w),
            Reveal::Hidden
        );
    }

    #[test]
    fn folder_height_counts_rows_and_open_children() {
        let tab = arona_core::Tab::new(
            arona_core::ProfileId::new(),
            "https://a.com".into(),
            "A".into(),
        );
        let tid = tab.id;
        let map = HashMap::from([(tid, tab)]);
        let leaf = SidebarNode::Tab { tab_id: tid };
        let folder = |collapsed| SidebarNode::Folder {
            id: FolderId::new(),
            name: "F".into(),
            icon: String::new(),
            collapsed,
            children: vec![leaf.clone(), leaf.clone()],
        };
        let row = 32.0 + row_gap();
        assert_eq!(calculate_nodes_height(&[folder(true)], &map, 32.0), row);
        assert_eq!(calculate_nodes_height(&[folder(false)], &map, 32.0), 3.0 * row);
        // Tabs missing from the map are not rendered.
        let gone = SidebarNode::Tab {
            tab_id: TabId::new(),
        };
        assert_eq!(calculate_nodes_height(&[gone], &map, 32.0), 0.0);
    }
}
