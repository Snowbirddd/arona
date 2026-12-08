//! Left sidebar: navigation controls, URL pill, Favorites grid, Pinned Folders,
//! Today list + Clear sweep, Mini Media Player, Space & Profile dock, and resize handle.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use arona_core::url_util::display_host;
use arona_core::{BrowserAction, DownloadEntry, DownloadStatus, FolderId, SidebarNode, SpaceId, TabId};
use arona_motion::{ColorRgba, ease_out_cubic};
use gpui::{
    Animation, AnimationExt, AnyElement, ClickEvent, Context, Div, ElementId, Entity, FontWeight,
    Image, InteractiveElement, MouseButton, MouseDownEvent, ObjectFit, ParentElement, Render, Rgba,
    SharedString, SpringAnimation, SpringConfig, Stateful, StatefulInteractiveElement, Styled, Svg,
    Transformation, Window, WindowControlArea, div, ease_out_quint, img, linear_color_stop,
    linear_gradient, prelude::*, px, radians, relative, svg, transparent_black,
};

use crate::browser_window::BrowserWindow;
use crate::command_bar::CommandBarMode;
use crate::context_menu::{ContextMenuAction, ContextMenuItem, build_space_context_menu};
use crate::state::{DrawerTab, SettingsSection, SidebarRename};
use crate::text_field::TextField;
use crate::theme_util::{
    FOLDER_SVG, PUZZLE_SVG, hex_rgba, icon_btn, orbit_glass, subtle_white, text_tooltip,
    text_tooltip_gated, to_gpui_rgba,
};

/// Height of a pinned/Today/folder row, and the vertical gap between rows.
const ROW_H: f32 = 32.0;
const ROW_GAP: f32 = 2.0;
/// Space between the sidebar's blocks (design: 12px padding and 12px gap).
const BLOCK_GAP: f32 = 12.0;

/// 24x24 stroke icon (stroke-width 1.8, round caps); tinted with `.text_color()`.
macro_rules! icon_svg {
    ($body:literal) => {
        concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"##,
            $body,
            "</svg>"
        )
        .as_bytes()
    };
}

const ICON_SIDEBAR: &[u8] = icon_svg!(r#"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16"/>"#);
const ICON_BACK: &[u8] = icon_svg!(r#"<path d="M19 12H5M11 6l-6 6 6 6"/>"#);
const ICON_FORWARD: &[u8] = icon_svg!(r#"<path d="M5 12h14M13 6l6 6-6 6"/>"#);
const ICON_RELOAD: &[u8] = icon_svg!(r#"<path d="M20 11a8 8 0 1 0-2.3 6.3M20 4v7h-7"/>"#);
const ICON_SERVER: &[u8] = icon_svg!(r#"<rect x="4" y="4" width="16" height="7" rx="2"/><rect x="4" y="13" width="16" height="7" rx="2"/><path d="M8 7.5h.01M8 16.5h.01"/>"#);
const ICON_LOCK: &[u8] = icon_svg!(r#"<rect x="5" y="11" width="14" height="9" rx="2"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/>"#);
const ICON_ALERT: &[u8] = icon_svg!(r#"<path d="M12 4l9 16H3z"/><path d="M12 10v4M12 17h.01"/>"#);
const ICON_GLOBE: &[u8] = icon_svg!(r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/>"#);
const ICON_SEARCH: &[u8] = icon_svg!(r#"<circle cx="11" cy="11" r="6"/><path d="M20 20l-4.5-4.5"/>"#);
const ICON_FILE: &[u8] = icon_svg!(r#"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>"#);
const ICON_PLUS: &[u8] = icon_svg!(r#"<path d="M12 5v14M5 12h14"/>"#);
const ICON_CHEVRON_RIGHT: &[u8] = icon_svg!(r#"<path d="M9 6l6 6-6 6"/>"#);
const ICON_CHEVRON_DOWN: &[u8] = icon_svg!(r#"<path d="M6 9l6 6 6-6"/>"#);
const ICON_FOLDER: &[u8] = icon_svg!(r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#);
const ICON_CLOSE: &[u8] = icon_svg!(r#"<path d="M6 6l12 12M18 6L6 18"/>"#);
const ICON_PLAY: &[u8] = icon_svg!(r#"<path d="M8 5l11 7-11 7z"/>"#);
const ICON_PAUSE: &[u8] = icon_svg!(r#"<path d="M9 5v14M15 5v14"/>"#);
const ICON_VOLUME_ON: &[u8] = icon_svg!(r#"<path d="M4 9v6h4l5 4V5L8 9zM16 9a4 4 0 0 1 0 6M19 6a8 8 0 0 1 0 12"/>"#);
const ICON_VOLUME_OFF: &[u8] = icon_svg!(r#"<path d="M4 9v6h4l5 4V5L8 9zM17 9l5 6M22 9l-5 6"/>"#);
const ICON_SKIP_BACK: &[u8] = icon_svg!(r#"<path d="M18 6l-8 6 8 6zM6 6v12"/>"#);
const ICON_SKIP_FORWARD: &[u8] = icon_svg!(r#"<path d="M6 6l8 6-8 6zM18 6v12"/>"#);
const ICON_PIP: &[u8] = icon_svg!(r#"<rect x="3" y="5" width="18" height="14" rx="2"/><rect x="12" y="12" width="6" height="4" rx="1"/>"#);
const ICON_SPLIT: &[u8] = icon_svg!(r#"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M12 4v16"/>"#);
const ICON_PIN: &[u8] = icon_svg!(r#"<path d="M12 16v5M9 3h6l-1 6 3 3H7l3-3z"/>"#);
const ICON_SLIDERS: &[u8] = icon_svg!(r#"<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>"#);
const ICON_DOWNLOAD: &[u8] = icon_svg!(r#"<path d="M12 4v11M7 10l5 5 5-5M5 20h14"/>"#);
const ICON_LIBRARY: &[u8] = icon_svg!(r#"<path d="M5 4h4v16H5zM13 4l4 1-3 15-4-1z"/>"#);
const ICON_EASELS: &[u8] = icon_svg!(r#"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M12 4v16M3 12h9"/>"#);

/// Dark ink on accent-coloured surfaces (play button, profile avatar).
const ON_ACCENT: u32 = 0x101114;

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
}

impl Palette {
    fn new(theme: &arona_core::SpaceTheme, accent: Rgba) -> Self {
        let t = |a: f32| hex_rgba(theme.text_primary, a);
        Self {
            text: t(1.0),
            icon: t(0.75),
            dim: t(0.42),
            label: t(0.63),
            badge_text: t(0.84),
            surface: t(0.05),
            surface_hover: t(0.08),
            row_hover: t(0.05),
            active: t(0.095),
            active_hover: t(0.12),
            chip: t(0.118),
            guide: t(0.136),
            accent,
            on_accent: hex_rgba(ON_ACCENT, 1.0),
        }
    }
}

fn icon(data: &'static [u8], size: f32, color: Rgba) -> Svg {
    svg().data(data).size(px(size)).flex_none().text_color(color)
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
        .cursor_pointer()
        .hover(move |s| s.bg(pal.row_hover))
        .active(move |s| s.bg(pal.chip))
}

/// Small grey pill used in the address bar ("Local", "Not secure").
fn badge(text: &'static str, pal: Palette) -> Div {
    div()
        .flex_none()
        .px(px(7.))
        .py(px(3.))
        .rounded(px(6.))
        .bg(pal.chip)
        .text_size(px(11.))
        .line_height(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.badge_text)
        .child(text)
}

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
fn address_kind(url: &str) -> (&'static [u8], Option<&'static str>) {
    let lower = url.trim().to_ascii_lowercase();
    if arona_core::url_util::is_new_tab_url(url) {
        return (ICON_SEARCH, None);
    }
    if lower.starts_with("file:") {
        return (ICON_FILE, Some("File"));
    }
    if lower.starts_with("chrome-extension://")
        || lower.starts_with("extension://")
        || lower.starts_with("arona-ext://")
    {
        return (PUZZLE_SVG, Some("Extension"));
    }
    if !arona_core::url_util::is_web_url(url) {
        return (ICON_GLOBE, None);
    }
    let host = arona_core::url_util::extract_host(url).unwrap_or_default();
    if is_local_host(&host) {
        (ICON_SERVER, Some("Local"))
    } else if lower.starts_with("https://") {
        (ICON_LOCK, None)
    } else {
        (ICON_ALERT, Some("Not secure"))
    }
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
        let bg = hex_rgba(self.bg_rgb, 0.85);
        let text_color = hex_rgba(self.text_rgb, 0.94);
        let title = SharedString::from(self.title.clone());
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded_lg()
            .border_1()
            .text_xs()
            .bg(bg)
            .border_color(subtle_white(0.16))
            .text_color(text_color)
            .max_w(px(180.))
            .truncate()
            .child(title)
            .with_animation(
                "drag-tab-preview-fade",
                Animation::new(Duration::from_millis(90)).with_easing(ease_out_quint()),
                |el, delta| el.opacity(0.6 + 0.4 * delta.clamp(0.0, 1.0)),
            )
    }
}

type RenameState = Option<(SidebarRename, Entity<TextField>)>;

/// The inline rename field when `target` is the item being renamed.
fn rename_input_for(rename: &RenameState, target: SidebarRename) -> Option<Entity<TextField>> {
    rename
        .as_ref()
        .filter(|(t, _)| *t == target)
        .map(|(_, input)| input.clone())
}

/// Wraps the rename `TextField` so clicks inside it don't toggle/activate/drag the row.
fn rename_field(input: Entity<TextField>) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(input)
        .into_any_element()
}

/// Hover text for a tab row / favorite tile: full title, then the URL (long URLs cut to ~90 chars).
fn tab_tooltip_text(title: &str, url: &str) -> String {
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
    if url.is_empty() || url == title {
        cut(title, 120)
    } else {
        format!("{}\n{}", cut(title, 120), cut(url, 90))
    }
}

/// Pinned tab ids in sidebar order; with `visible_only`, children of collapsed folders are skipped.
fn collect_pinned_ids(nodes: &[SidebarNode], visible_only: bool, out: &mut Vec<TabId>) {
    for node in nodes {
        match node {
            SidebarNode::Tab { tab_id } => out.push(*tab_id),
            SidebarNode::Folder {
                collapsed, children, ..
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

/// Right-click menu for a multi-row selection (`ids` in sidebar order, 2 or more).
fn build_bulk_tab_context_menu(
    ids: Vec<TabId>,
    all_pinned: bool,
    current_space_id: SpaceId,
    all_spaces: &[(SpaceId, String)],
) -> Vec<ContextMenuItem> {
    let n = ids.len();
    let mut items = vec![
        ContextMenuItem::new(
            if all_pinned { "⊟" } else { "📌" },
            format!("{} {n} Tabs", if all_pinned { "Unpin" } else { "Pin" }),
            ContextMenuAction::SetTabsPinned(ids.clone(), !all_pinned),
        ),
        ContextMenuItem::new(
            "📁",
            format!("New Folder with {n} Tabs"),
            ContextMenuAction::NewFolderWithTabs(ids.clone()),
        ),
        ContextMenuItem::new("☾", "Sleep Tabs", ContextMenuAction::SleepTabs(ids.clone())),
    ];
    for (sid, name) in all_spaces {
        if *sid == current_space_id {
            continue;
        }
        let item = ContextMenuItem::new(
            "↪",
            format!("Move to Space \"{name}\""),
            ContextMenuAction::MoveTabsToSpace(ids.clone(), *sid),
        );
        items.push(if items.len() == 3 { item.with_separator() } else { item });
    }
    items.push(
        ContextMenuItem::new("✕", format!("Close {n} Tabs"), ContextMenuAction::CloseTabs(ids))
            .with_separator()
            .destructive(),
    );
    items
}

#[allow(clippy::too_many_arguments)]
fn build_tab_context_menu(
    tab: &arona_core::Tab,
    is_pinned: bool,
    is_fav: bool,
    can_sleep: bool,
    folders: &[(FolderId, String)],
    current_space_id: SpaceId,
    all_spaces: &[(SpaceId, String)],
) -> Vec<ContextMenuItem> {
    let tid = tab.id;
    let mut items = Vec::new();

    if !is_pinned {
        items.push(ContextMenuItem::new(
            "📌",
            "Pin Tab",
            ContextMenuAction::PinTab(tid, None),
        ));
        for (fid, fname) in folders {
            items.push(ContextMenuItem::new(
                "📁",
                format!("Pin to \"{fname}\""),
                ContextMenuAction::PinTab(tid, Some(*fid)),
            ));
        }
    } else {
        if tab.has_drifted_from_pin() {
            items.push(ContextMenuItem::new(
                "↺",
                "Reset to Pinned URL",
                ContextMenuAction::ResetPinnedOrigin(tid),
            ));
        }
        items.push(ContextMenuItem::new(
            "⊟",
            "Unpin to Today",
            ContextMenuAction::UnpinTab(tid),
        ));
    }

    let fav_item = if is_fav {
        ContextMenuItem::new(
            "☆",
            "Remove from Favorites",
            ContextMenuAction::DemoteFavorite(tid),
        )
    } else {
        ContextMenuItem::new(
            "★",
            "Add to Favorites",
            ContextMenuAction::AddFavorite(tid),
        )
    };
    items.push(fav_item.with_separator());
    items.push(ContextMenuItem::new(
        "📁",
        "New Folder with This Tab",
        ContextMenuAction::NewFolderWithTabs(vec![tid]),
    ));

    items.push(
        ContextMenuItem::new("✎", "Rename", ContextMenuAction::RenameTab(tid)).with_separator(),
    );
    items.push(ContextMenuItem::new(
        "⧉",
        "Duplicate Tab",
        ContextMenuAction::DuplicateTab(tid),
    ));
    items.push(
        ContextMenuItem::new("◫", "Open in Split View", ContextMenuAction::OpenInSplit(tid))
            .with_separator(),
    );
    items.push(ContextMenuItem::new(
        "◎",
        "Open in Peek",
        ContextMenuAction::OpenInPeek(tab.url.clone()),
    ));
    items.push(
        ContextMenuItem::new("⎘", "Copy URL", ContextMenuAction::CopyUrl(tab.url.clone()))
            .with_separator(),
    );
    items.push(ContextMenuItem::new(
        "↻",
        "Reload",
        ContextMenuAction::ReloadTab(tid),
    ));
    items.push(ContextMenuItem::new(
        if tab.is_muted { "🔊" } else { "🔇" },
        if tab.is_muted { "Unmute" } else { "Mute" },
        ContextMenuAction::ToggleMuteTab(tid),
    ));
    if can_sleep {
        items.push(ContextMenuItem::new(
            "☾",
            "Sleep Tab",
            ContextMenuAction::SleepTabs(vec![tid]),
        ));
    }
    if tab.is_playing_audio || tab.media_title.is_some() {
        items.push(ContextMenuItem::new(
            "⧉",
            "Picture-in-Picture",
            ContextMenuAction::TogglePictureInPicture(tid),
        ));
    }
    items.extend(crate::context_menu::build_tab_move_to_space_items(
        tid,
        current_space_id,
        all_spaces,
    ));
    items.push(
        if is_pinned {
            ContextMenuItem::new(
                "✕",
                "Close & Unpin",
                ContextMenuAction::CloseAndUnpinTab(tid),
            )
        } else {
            ContextMenuItem::new("✕", "Close Tab", ContextMenuAction::CloseTab(tid))
        }
        .with_separator()
        .destructive(),
    );
    items.push(
        ContextMenuItem::new("✕", "Close Other Tabs", ContextMenuAction::CloseOtherTabs(tid))
            .destructive(),
    );
    if !is_pinned {
        items.push(
            ContextMenuItem::new("↑", "Close Tabs Above", ContextMenuAction::CloseTabsAbove(tid))
                .destructive(),
        );
    }
    items.push(
        ContextMenuItem::new("↓", "Close Tabs Below", ContextMenuAction::CloseTabsBelow(tid))
            .destructive(),
    );
    items.push(
        ContextMenuItem::new("↺", "Reopen Closed Tab", ContextMenuAction::ReopenClosedTab)
            .with_separator(),
    );
    items
}

fn build_favorite_context_menu(tab: &arona_core::Tab) -> Vec<ContextMenuItem> {
    let tid = tab.id;
    vec![
        ContextMenuItem::new(
            "☆",
            "Unpin from Favorites",
            ContextMenuAction::DemoteFavorite(tid),
        ),
        ContextMenuItem::new(
            "📌",
            "Move to Pinned",
            ContextMenuAction::MoveFavoriteToPinned(tid),
        ),
        ContextMenuItem::new("◫", "Open in Split View", ContextMenuAction::OpenInSplit(tid))
            .with_separator(),
        ContextMenuItem::new(
            "◎",
            "Open in Peek",
            ContextMenuAction::OpenInPeek(tab.url.clone()),
        ),
        ContextMenuItem::new("⎘", "Copy URL", ContextMenuAction::CopyUrl(tab.url.clone()))
            .with_separator(),
        ContextMenuItem::new("↻", "Reload", ContextMenuAction::ReloadTab(tid)),
        ContextMenuItem::new(
            if tab.is_muted { "🔊" } else { "🔇" },
            if tab.is_muted { "Unmute" } else { "Mute" },
            ContextMenuAction::ToggleMuteTab(tid),
        ),
        ContextMenuItem::new(
            "✕",
            "Close & Unpin",
            ContextMenuAction::CloseAndUnpinTab(tid),
        )
        .with_separator()
        .destructive(),
    ]
}

fn host_badge_color(host: &str) -> u32 {
    const PALETTE: &[u32] = &[
        0x4f46e5, // indigo
        0x0891b2, // cyan
        0x059669, // emerald
        0xd97706, // amber
        0xdb2777, // pink
        0x7c3aed, // violet
        0x2563eb, // blue
        0xdc2626, // red
    ];
    let hash = host
        .bytes()
        .fold(5381u32, |acc, b| acc.wrapping_mul(33).wrapping_add(u32::from(b)));
    PALETTE[(hash as usize) % PALETTE.len()]
}

fn site_monogram(url: &str, title: &str) -> String {
    let host = display_host(url);
    let source = if !host.is_empty() && !host.starts_with("about:") {
        host.as_str()
    } else {
        title
    };
    source
        .chars()
        .find(|c| c.is_ascii_alphanumeric())
        .or_else(|| title.chars().next())
        .unwrap_or('•')
        .to_uppercase()
        .to_string()
}

const SPINNER_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12"><path fill="none" stroke="#000" stroke-width="1.6" stroke-linecap="round" d="M6 1.5a4.5 4.5 0 1 1-3.18 1.32"/></svg>"##;

fn render_site_icon(
    anim_id: SharedString,
    favicon: Option<Arc<Image>>,
    url: &str,
    title: &str,
    is_loading: bool,
    size_px: f32,
    theme: &arona_core::SpaceTheme,
) -> AnyElement {
    let badge_radius = (size_px * 0.25).max(3.0);
    let img_radius = (size_px * 0.1875).clamp(2.0, 4.0);
    let badge_font_px = (size_px * 0.625).round();
    if is_loading {
        return div()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .w(px(size_px))
            .h(px(size_px))
            .rounded(px(badge_radius))
            .bg(hex_rgba(theme.accent, 0.18))
            .child(
                svg()
                    .data(SPINNER_SVG)
                    .size(px((size_px - 4.0).max(8.0)))
                    .text_color(hex_rgba(theme.accent, 1.0))
                    .with_animation(
                        anim_id,
                        Animation::new(Duration::from_millis(850)).repeat_synced(),
                        |el, delta| {
                            el.with_transformation(Transformation::rotate(radians(
                                delta * std::f32::consts::TAU,
                            )))
                        },
                    ),
            )
            .into_any_element();
    }
    if let Some(img_arc) = favicon {
        return img(img_arc)
            .w(px(size_px))
            .h(px(size_px))
            .rounded(px(img_radius))
            .object_fit(ObjectFit::Contain)
            .flex_shrink_0()
            .into_any_element();
    }
    let host = display_host(url);
    let badge_bg = host_badge_color(&host);
    let ch = site_monogram(url, title);
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px(badge_radius))
        .bg(hex_rgba(badge_bg, 0.88))
        .text_size(px(badge_font_px))
        .line_height(px(size_px))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hex_rgba(0xffffff, 0.96))
        .child(SharedString::from(ch))
        .into_any_element()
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

/// Computes the total pixel height occupied by a slice of pinned `SidebarNode`s: every
/// rendered row (tab or folder header) is `ROW_H` plus the `ROW_GAP` that precedes it, and an
/// open folder adds its descendants.
fn calculate_nodes_height(
    nodes: &[SidebarNode],
    tabs_map: &HashMap<TabId, (arona_core::Tab, Option<Arc<Image>>, bool)>,
) -> f32 {
    nodes
        .iter()
        .map(|node| match node {
            SidebarNode::Tab { tab_id } => {
                if tabs_map.contains_key(tab_id) {
                    ROW_H + ROW_GAP
                } else {
                    0.0
                }
            }
            SidebarNode::Folder {
                collapsed,
                children,
                ..
            } => {
                if *collapsed {
                    ROW_H + ROW_GAP
                } else {
                    ROW_H + ROW_GAP + calculate_nodes_height(children, tabs_map)
                }
            }
        })
        .sum()
}

fn format_dl_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn render_sidebar(
    win: &mut BrowserWindow,
    sidebar_width: f32,
    toast_alpha: f32,
    sidebar_bg: ColorRgba,
    accent: ColorRgba,
    is_maximized: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    if sidebar_width <= 2.0 {
        win.hovered_tab = None;
        win.hovered_folder = None;
        win.hovered_pinned_hdr = false;
        win.media_trigger_hovered = false;
        win.media_panel_hovered = false;
        win.downloads_trigger_hovered = false;
        win.downloads_flyout_hovered = false;
        win.downloads_flyout_pinned = false;
        return div().w(px(0.)).h_full().overflow_hidden().into_any_element();
    }

    let (
        space,
        theme,
        profile,
        active_tab,
        active_tab_id,
        visible_ids,
        active_drawer,
        settings_page_open,
        downloads_page_open,
        fav_tabs,
        pinned_nodes,
        pinned_tabs_map,
        folders_in_space,
        live_folder_ids,
        fav_tab_ids,
        today_tabs,
        media_tab_opt,
        toast_msg,
        downloads_snapshot,
        spaces_snapshot,
        active_space_id,
        target_sidebar_width,
        hide_folder_counts,
        fav_cols,
        fav_icon_size,
        new_tab_hint,
    ) = {
        let ctrl = win.controller.read(cx);
        let data = &ctrl.data;
        let space = data.active_space().cloned();
        let theme = space
            .as_ref()
            .map(|s| s.theme.clone())
            .unwrap_or_else(|| arona_core::SpaceTheme::presets()[0].clone());
        let profile = data.active_profile().clone();
        let active_tab = data.active_tab().cloned();
        let active_tab_id = active_tab.as_ref().map(|t| t.id);
        let visible_ids = data.visible_tab_ids();
        let active_drawer = ctrl.active_drawer;
        let settings_page_open = ctrl.settings_page_open;
        let downloads_page_open = ctrl.downloads_page_open;

        let fav_tabs: Vec<(arona_core::Tab, Option<Arc<Image>>, bool)> = data
            .favorites
            .iter()
            .filter(|f| f.profile_id == profile.id)
            .filter_map(|f| {
                let tab = data.tabs.get(&f.tab_id)?.clone();
                let icon = ctrl.favicon_for_url(&tab.url);
                let is_loaded = ctrl.engine.has_view(tab.id);
                Some((tab, icon, is_loaded))
            })
            .collect();

        let fav_tab_ids: Vec<TabId> = data.favorites.iter().map(|f| f.tab_id).collect();

        let pinned_nodes: Vec<SidebarNode> = space
            .as_ref()
            .map(|s| s.pinned.clone())
            .unwrap_or_default();

        let mut folders_in_space: Vec<(FolderId, String)> = Vec::new();
        collect_folders(&pinned_nodes, &mut folders_in_space);
        let live_folder_ids: HashSet<FolderId> = data
            .live_folders
            .iter()
            .map(|lf| lf.folder_id)
            .collect();

        let mut pinned_tab_ids = Vec::new();
        if let Some(s) = &space {
            s.collect_pinned_tab_ids(&mut pinned_tab_ids);
        }
        let pinned_tabs_map: HashMap<TabId, (arona_core::Tab, Option<Arc<Image>>, bool)> =
            pinned_tab_ids
                .into_iter()
                .filter_map(|tid| {
                    let tab = data.tabs.get(&tid)?.clone();
                    let icon = ctrl.favicon_for_url(&tab.url);
                    let is_loaded = ctrl.engine.has_view(tab.id);
                    Some((tid, (tab, icon, is_loaded)))
                })
                .collect();

        let today_tabs: Vec<(arona_core::Tab, Option<Arc<Image>>, bool)> = space
            .as_ref()
            .map(|s| &s.today)
            .into_iter()
            .flatten()
            .filter_map(|tid| {
                let tab = data.tabs.get(tid)?.clone();
                let icon = ctrl.favicon_for_url(&tab.url);
                let is_loaded = ctrl.engine.has_view(tab.id);
                Some((tab, icon, is_loaded))
            })
            .collect();

        // Mini player only for a playing tab that is not on screen; while you are in the
        // playing tab itself the page's own controls are enough.
        let media_tab_opt = data.background_playing_tab().cloned().map(|t| {
            let icon = ctrl.favicon_for_url(&t.url);
            (t, icon)
        });
        let toast_msg = ctrl.toast.as_ref().map(|(m, _)| m.clone());
        let mut downloads_snapshot: Vec<DownloadEntry> = data.downloads.iter().rev().cloned().collect();
        downloads_snapshot.sort_by_key(|d| if d.status == DownloadStatus::InProgress { 0 } else { 1 });
        downloads_snapshot.truncate(4);
        let spaces_snapshot: Vec<(SpaceId, String, String)> = data
            .spaces
            .iter()
            .map(|s| (s.id, s.icon.clone(), s.name.clone()))
            .collect();

        (
            space,
            theme,
            profile,
            active_tab,
            active_tab_id,
            visible_ids,
            active_drawer,
            settings_page_open,
            downloads_page_open,
            fav_tabs,
            pinned_nodes,
            pinned_tabs_map,
            folders_in_space,
            live_folder_ids,
            fav_tab_ids,
            today_tabs,
            media_tab_opt,
            toast_msg,
            downloads_snapshot,
            spaces_snapshot,
            data.active_space_id,
            data.sidebar_width,
            data.hide_folder_counts,
            // Design default is 3 columns; an explicit user setting wins.
            data.favorites_per_row.map_or(3, |n| u16::from(n.clamp(1, 6))),
            data.effective_favorite_icon_size(),
            arona_core::shortcuts::binding_for("command_bar", &data.shortcut_overrides),
        )
    };

    let fav_icon_px = f32::from(fav_icon_size);
    let fav_tile_h = fav_icon_px + 22.0;
    let current_tab_ids: HashSet<TabId> = fav_tabs
        .iter()
        .map(|(t, _, _)| t.id)
        .chain(pinned_tabs_map.keys().copied())
        .chain(today_tabs.iter().map(|(t, _, _)| t.id))
        .collect();

    if win.last_space_id != Some(active_space_id) {
        if let Some(prev_id) = win.last_space_id {
            win.space_switch_seq = win.space_switch_seq.wrapping_add(1);
            let prev_idx = spaces_snapshot.iter().position(|(id, _, _)| *id == prev_id);
            let cur_idx = spaces_snapshot
                .iter()
                .position(|(id, _, _)| *id == active_space_id);
            win.space_switch_dir = match (prev_idx, cur_idx) {
                (Some(p), Some(c)) if c < p => -1,
                _ => 1,
            };
            win.hovered_tab = None;
            win.hovered_folder = None;
            win.hovered_pinned_hdr = false;
        }
        win.last_space_id = Some(active_space_id);
        win.seen_tab_ids = current_tab_ids.clone();
        win.selected_tabs.clear();
        win.select_anchor = None;
    } else {
        win.seen_tab_ids.retain(|id| current_tab_ids.contains(id));
        win.selected_tabs
            .retain(|id| current_tab_ids.contains(id) && !fav_tab_ids.contains(id));
    }

    if win
        .hovered_tab
        .is_some_and(|id| !current_tab_ids.contains(&id))
    {
        win.hovered_tab = None;
    }
    if win
        .hovered_folder
        .is_some_and(|fid| !folders_in_space.iter().any(|(id, _)| *id == fid))
    {
        win.hovered_folder = None;
    }

    let accent_gpui = to_gpui_rgba(accent);
    let pal = Palette::new(&theme, accent_gpui);
    let is_pure_black_sb = sidebar_bg.r < 0.01 && sidebar_bg.g < 0.01 && sidebar_bg.b < 0.01;
    let sidebar_gpui = if is_pure_black_sb {
        to_gpui_rgba(sidebar_bg)
    } else {
        to_gpui_rgba(sidebar_bg.with_alpha(0.55))
    };
    let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.border, theme.text_primary);
    // Narrow sidebar: smaller buttons, and secondary labels/badges are dropped.
    let compact = target_sidebar_width < 220.0;
    let can_delete_space = spaces_snapshot.len() > 1;
    let all_spaces: Vec<(SpaceId, String)> = spaces_snapshot
        .iter()
        .map(|(id, _, name)| (*id, name.clone()))
        .collect();
    let active_is_easels = active_tab
        .as_ref()
        .is_some_and(|t| arona_core::url_util::is_easels_url(&t.url));
    let active_space_name = space
        .as_ref()
        .map(|s| s.name.clone())
        .unwrap_or_else(|| "Space".to_owned());

    // 1. Top row: sidebar toggle, window drag strip, Back / Forward / Reload.
    let can_back = active_tab.as_ref().is_some_and(|t| t.can_go_back);
    let can_fwd = active_tab.as_ref().is_some_and(|t| t.can_go_forward);

    let nav_btn = |id: &'static str, data: &'static [u8], enabled: bool, tip_label: &'static str| {
        square_btn(id, 28.0, pal)
            .tooltip(tip(tip_label))
            .child(icon(data, 16.0, if enabled { pal.icon } else { pal.dim }))
    };

    // Same height as the content frame's top bar, so both rows of controls line up.
    let top_row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .h(px(crate::content_frame::TOP_CHROME_HEIGHT))
        .child(
            nav_btn("sb-collapse", ICON_SIDEBAR, true, "Hide Sidebar (Ctrl+S)").on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| c.toggle_sidebar(cx));
                }),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(8.))
                .when(!is_maximized, |d| d.h(px(crate::content_frame::TOP_CHROME_HEIGHT - 4.0)))
                .when(is_maximized, |d| d.h_full())
                .window_control_area(WindowControlArea::Drag),
        )
        .child(
            nav_btn("sb-back", ICON_BACK, can_back, "Back (Alt+Left)").on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        if let Some(id) = c.data.active_tab_id() {
                            c.go_back(id, cx);
                        }
                    });
                },
            )),
        )
        .child(
            nav_btn("sb-fwd", ICON_FORWARD, can_fwd, "Forward (Alt+Right)").on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        if let Some(id) = c.data.active_tab_id() {
                            c.go_forward(id, cx);
                        }
                    });
                },
            )),
        )
        .child(
            nav_btn("sb-reload", ICON_RELOAD, true, "Reload (Ctrl+R)").on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    let c = this.controller.read(cx);
                    if let Some(id) = c.data.active_tab_id() {
                        c.engine.reload(id);
                    }
                },
            )),
        );

    // 2. Address pill (host, kind icon, fact badge) + Extension Cluster trigger.
    let url_display = active_tab
        .as_ref()
        .map(|t| {
            let host = display_host(&t.url);
            if host.is_empty() || host == "about:blank" || host == "newtab" {
                "New Tab".to_owned()
            } else {
                host
            }
        })
        .unwrap_or_else(|| "New Tab".to_owned());
    let (addr_icon, addr_badge) = active_tab
        .as_ref()
        .map_or((ICON_SEARCH, None), |t| address_kind(&t.url));

    let url_pill = div()
        .id("sb-url-pill")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        // Same height as a favorite tile, so both follow the favorite icon size.
        .h(px(fav_tile_h))
        .pl(px(12.))
        .pr(px(8.))
        .mb(px(6.))
        .rounded(px(10.))
        .bg(pal.surface)
        .cursor_pointer()
        .hover(move |s| s.bg(pal.surface_hover))
        .tooltip(tip("Search or Edit URL (Ctrl+L)"))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.controller.update(cx, |c, cx| {
                let cur = c.data.active_tab().map(|t| t.url.clone()).unwrap_or_default();
                c.open_command_bar(cur, CommandBarMode::EditCurrentUrl, cx);
            });
        }))
        .child(icon(addr_icon, 16.0, pal.accent))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(14.))
                .text_color(pal.text)
                .truncate()
                .child(SharedString::from(url_display)),
        )
        .when_some(addr_badge.filter(|_| !compact), |d, b| d.child(badge(b, pal)))
        .child(
            div()
                .id("sb-ext-cluster-btn")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded(px(6.))
                .hover(move |s| s.bg(pal.chip))
                .cursor_pointer()
                .tooltip(tip("Extensions"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let pos = ev.position;
                        this.controller
                            .update(cx, |c, cx| c.open_extension_cluster(pos, cx));
                    }),
                )
                .on_click(|_: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                })
                .child(icon(PUZZLE_SVG, 14.0, pal.icon)),
        );

    // 3. Icon-only Favorites grid (profile-scoped, drag reorder & drop-to-promote).
    let fav_tiles: Vec<AnyElement> = fav_tabs
        .iter()
        .map(|(tab, fav_icon, is_loaded)| {
            let tid = tab.id;
            let is_active = visible_ids.contains(&tid);
            let is_loaded = *is_loaded;
            let tab_title = tab.display_title().to_owned();
            let drag_bg = theme.surface_bg;
            let drag_text = theme.text_primary;

            div()
                .id(SharedString::from(format!("fav-{}", tid.0)))
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .w_full()
                .min_w_0()
                .h(px(fav_tile_h))
                .rounded(px(10.))
                .border_1()
                .bg(if is_active { pal.active } else { pal.surface })
                .border_color(if is_active { pal.accent } else { transparent_black().into() })
                .hover(move |s| s.bg(if is_active { pal.active_hover } else { pal.surface_hover }))
                .cursor_pointer()
                .tooltip(text_tooltip(
                    tab_tooltip_text(&tab_title, &tab.url),
                    theme.sidebar_bg,
                    theme.border,
                    theme.text_primary,
                ))
                .on_drag(
                    DraggedTab {
                        tab_id: tid,
                        title: tab_title,
                    },
                    {
                        let weak = cx.weak_entity();
                        move |dragged, _offset, window, cx| {
                            let tab_id = dragged.tab_id;
                            let weak = weak.clone();
                            window.defer(cx, move |_, cx| {
                                let _ = weak.update(cx, |win, cx| {
                                    win.dragging_tab_id = Some(tab_id);
                                    cx.notify();
                                });
                            });
                            cx.new(|_| DragTabPreview {
                                title: dragged.title.clone(),
                                bg_rgb: drag_bg,
                                text_rgb: drag_text,
                            })
                        }
                    },
                )
                .drag_over::<DraggedTab>(move |style, _, _, _| {
                    style.border_color(pal.accent).bg(pal.chip)
                })
                .on_drop::<DraggedTab>(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.promote_to_favorite_at(dragged.tab_id, Some(tid), cx);
                    });
                    this.clear_tab_drag(cx);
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
                    cx.listener({
                        let tab_clone = tab.clone();
                        move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let pos = ev.position;
                            let menu_items = build_favorite_context_menu(&tab_clone);
                            this.controller
                                .update(cx, |c, cx| c.open_context_menu(pos, menu_items, cx));
                        }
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
                .child(render_site_icon(
                    SharedString::from(format!("fav-spin-{}", tid.0)),
                    fav_icon.clone(),
                    &tab.url,
                    tab.display_title(),
                    tab.is_loading,
                    fav_icon_px,
                    &theme,
                ))
                // Loaded (or audible) but not on screen: small dot under the icon.
                .when(!is_active && (is_loaded || tab.is_playing_audio), |d| {
                    let dot = if tab.is_playing_audio { pal.accent } else { pal.dim };
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(4.))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(div().w(px(4.)).h(px(4.)).rounded_full().bg(dot)),
                    )
                })
                .into_any_element()
        })
        .collect();

    let no_favs = fav_tiles.is_empty();
    let favorites_section = div()
        .id("sb-fav-scroll")
        .flex_none()
        // Three rows of tiles; more scroll.
        .max_h(px(3.0 * fav_tile_h + 2.0 * 6.0))
        .overflow_y_scroll()
        .mb(px(BLOCK_GAP))
        .on_drop::<DraggedTab>(cx.listener(|this, dragged: &DraggedTab, _, cx| {
            this.controller.update(cx, |c, cx| {
                c.promote_to_favorite_at(dragged.tab_id, None, cx);
            });
            this.clear_tab_drag(cx);
        }))
        .when(no_favs, |d| {
            d.child(
                div()
                    .w_full()
                    .h(px(fav_tile_h))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(pal.chip)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(pal.label)
                    .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface_hover))
                    .child("Drop tab here for Favorites"),
            )
        })
        .when(!no_favs, |d| {
            d.child(
                div()
                    .w_full()
                    .grid()
                    .grid_cols(fav_cols)
                    .gap(px(6.))
                    .rounded(px(10.))
                    .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface))
                    .children(fav_tiles),
            )
        });

    // 4. Pinned section (Space header, recursive folders + pinned tabs).
    let space_id = space.as_ref().map(|s| s.id);
    let rename: RenameState = win
        .controller
        .read(cx)
        .sidebar_rename
        .map(|t| (t, win.rename_input.clone()));
    let pinned_rows = render_pinned_nodes(
        &pinned_nodes,
        &rename,
        space_id,
        win.hovered_tab,
        win.hovered_folder,
        &win.seen_tab_ids,
        &win.selected_tabs,
        &pinned_tabs_map,
        &folders_in_space,
        &live_folder_ids,
        active_space_id,
        &all_spaces,
        &fav_tab_ids,
        &visible_ids,
        active_tab_id,
        hide_folder_counts,
        &theme,
        pal,
        cx,
    );

    // Bring the active row into view when the active tab changes (never on plain re-renders,
    // so manual scrolling is left alone). Child order of `sb-scroll-tabs`: pinned header,
    // top-level pinned rows, spacer, Open Tabs header, New Tab row, Today rows.
    if win.last_scrolled_tab != active_tab_id {
        win.last_scrolled_tab = active_tab_id;
        if let Some(active) = active_tab_id {
            let mut rendered_pinned = 0;
            let mut target = None;
            for node in &pinned_nodes {
                let mut ids = Vec::new();
                collect_pinned_ids(std::slice::from_ref(node), false, &mut ids);
                let rendered = match node {
                    SidebarNode::Tab { tab_id } => pinned_tabs_map.contains_key(tab_id),
                    SidebarNode::Folder { .. } => true,
                };
                if rendered && ids.contains(&active) {
                    target = Some(1 + rendered_pinned);
                }
                rendered_pinned += usize::from(rendered);
            }
            if target.is_none() {
                target = today_tabs
                    .iter()
                    .position(|(t, _, _)| t.id == active)
                    .map(|i| 1 + rendered_pinned + 3 + i);
            }
            if let Some(ix) = target {
                win.tabs_scroll.scroll_to_item(ix);
            }
        }
    }

    let space_name_for_ctx = active_space_name.clone();
    let space_rename_input = rename_input_for(&rename, SidebarRename::Space(active_space_id));
    let pinned_header = div()
        .id("sb-pinned-hdr")
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .h(px(28.))
        .pl(px(8.))
        .rounded(px(8.))
        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface_hover))
        .on_drop::<DraggedTab>(cx.listener(|this, dragged: &DraggedTab, _, cx| {
            this.controller.update(cx, |c, cx| {
                c.move_tab_to_pinned(dragged.tab_id, None, None, cx);
            });
            this.clear_tab_drag(cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let items =
                    build_space_context_menu(active_space_id, &space_name_for_ctx, can_delete_space);
                this.controller
                    .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
            }),
        )
        .map(|d| match space_rename_input {
            Some(input) => d.child(rename_field(input)),
            None => d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.label)
                    .child(SharedString::from(active_space_name.to_uppercase())),
            ),
        })
        .child(
            square_btn("sb-new-folder", 28.0, pal)
                .tooltip(tip("New Folder"))
                .child(icon(ICON_PLUS, 16.0, pal.icon))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(sid) = space_id {
                        this.controller.update(cx, |c, cx| {
                            let count = c
                                .data
                                .active_space()
                                .map(|s| s.pinned.len() + 1)
                                .unwrap_or(1);
                            c.data.create_folder(sid, format!("Folder {count}"), None);
                            c.save_now();
                            cx.notify();
                        });
                    }
                })),
        );

    // 5. Open Tabs block: header with `Clear`, `New tab` row, and the Today tabs.
    let has_today_tabs = !today_tabs.is_empty();
    let today_rows: Vec<_> = today_tabs
        .iter()
        .map(|(tab, icon, is_loaded)| {
            let tid = tab.id;
            let is_fav = fav_tab_ids.contains(&tid);
            render_tab_row(
                format!("today-tab-{}", tid.0),
                rename_input_for(&rename, SidebarRename::Tab(tid)),
                tab,
                icon.clone(),
                false,
                is_fav,
                *is_loaded,
                &folders_in_space,
                active_space_id,
                &all_spaces,
                visible_ids.contains(&tid),
                active_tab_id == Some(tid),
                win.hovered_tab == Some(tid),
                win.selected_tabs.contains(&tid),
                !win.seen_tab_ids.contains(&tid),
                &theme,
                pal,
                cx,
            )
        })
        .collect();

    let open_tabs_header = div()
        .id("sb-today-divider")
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .h(px(28.0 + 9.0))
        .pt(px(8.))
        .pl(px(8.))
        .mb(px(4.))
        .border_t_1()
        .border_color(pal.chip)
        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface_hover))
        .on_drop::<DraggedTab>(cx.listener(|this, dragged: &DraggedTab, _, cx| {
            this.controller.update(cx, |c, cx| {
                c.move_tab_to_today(dragged.tab_id, None, cx);
            });
            this.clear_tab_drag(cx);
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.label)
                .child("OPEN TABS"),
        )
        .when(has_today_tabs, |d| {
            d.child(
                div()
                    .id("sb-clear-today")
                    .flex()
                    .flex_none()
                    .items_center()
                    .px(px(8.))
                    .h(px(28.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(pal.icon)
                    .hover(move |s| s.bg(pal.row_hover).text_color(pal.text))
                    .tooltip(tip("Clear All Unpinned Today Tabs"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.controller.update(cx, |c, cx| c.clear_today_tabs(cx));
                    }))
                    .child("Clear"),
            )
        });

    let new_tab_row = div()
        .id("sb-new-tab")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .w_full()
        .h(px(ROW_H))
        .px(px(8.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(move |s| s.bg(pal.row_hover))
        .text_color(pal.icon)
        .tooltip(tip("New Tab (Ctrl+T)"))
        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface_hover))
        .on_drop::<DraggedTab>(cx.listener(|this, dragged: &DraggedTab, _, cx| {
            this.controller.update(cx, |c, cx| {
                c.move_tab_to_today(dragged.tab_id, None, cx);
            });
            this.clear_tab_drag(cx);
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            this.controller
                .update(cx, |c, cx| c.open_new_tab_page(cx));
        }))
        .child(icon(ICON_PLUS, 16.0, pal.icon))
        .child(div().flex_1().min_w_0().truncate().child("New tab"))
        .when(!compact && !new_tab_hint.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(pal.label)
                    .child(SharedString::from(new_tab_hint.replace('+', " "))),
            )
        });

    // 6. Mini media player: only for a tab playing in the background (not on screen).
    let has_media = media_tab_opt.is_some();
    if let Some((media_tab, media_icon)) = media_tab_opt {
        win.media_settled.set(false);
        win.last_media_snapshot = Some(MediaSnapshot {
            tab_id: media_tab.id,
            title: media_tab
                .media_title
                .clone()
                .unwrap_or_else(|| media_tab.display_title().to_owned()),
            url: media_tab.url.clone(),
            favicon: media_icon,
            muted: media_tab.is_muted,
            playing: media_tab.is_playing_audio,
        });
    } else {
        win.media_trigger_hovered = false;
        win.media_panel_hovered = false;
        if win.media_settled.get() {
            win.last_media_snapshot = None;
        }
    }
    let show_media_panel = has_media;

    let media_settled_flag = win.media_settled.clone();
    let media_card: Option<AnyElement> = win.last_media_snapshot.clone().map(|m| {
        let mid = m.tab_id;
        let status = if m.muted {
            "Muted"
        } else if m.playing {
            "Playing"
        } else {
            "Paused"
        };
        let site = display_host(&m.url);
        // Narrow sidebar: 28 + 32 + 32 + 28 + 3 * 4 = 132px still fits a 180px sidebar.
        let (skip_w, wide_w) = if compact { (28.0, 32.0) } else { (32.0, 44.0) };
        let small_btn = |id: &'static str, data: &'static [u8], tip_label: &'static str| {
            square_btn(id, 28.0, pal)
                .tooltip(tip(tip_label))
                .child(icon(data, 16.0, pal.icon))
        };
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
                    .h(px(32.))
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
                            .cursor_pointer()
                            .tooltip(tip("Jump to Playing Tab"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.activate_tab(mid, cx));
                            }))
                            .child(render_site_icon(
                                SharedString::from("mini-media-icon"),
                                m.favicon.clone(),
                                &m.url,
                                &m.title,
                                false,
                                20.0,
                                &theme,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .line_height(px(17.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text)
                                            .truncate()
                                            .child(SharedString::from(m.title.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .line_height(px(15.))
                                            .text_color(pal.label)
                                            .truncate()
                                            .child(SharedString::from(format!("{site} · {status}"))),
                                    ),
                            ),
                    )
                    .child(
                        small_btn("mini-media-pip", ICON_PIP, "Picture-in-Picture (Alt+P)").on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .update(cx, |c, cx| c.toggle_picture_in_picture(mid, cx));
                            }),
                        ),
                    )
                    .child(small_btn("mini-media-close", ICON_CLOSE, "Close Tab").on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.close_tab(mid, cx));
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(if compact { 4. } else { 12. }))
                    .child(
                        square_btn("mini-media-prev", skip_w, pal)
                            .tooltip(tip("Previous / Rewind 10s"))
                            .child(icon(ICON_SKIP_BACK, 16.0, pal.icon))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.media_prev_track(mid, cx));
                            })),
                    )
                    .child(
                        div()
                            .id("mini-media-play-pause")
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(wide_w))
                            .h(px(32.))
                            .rounded(px(8.))
                            .bg(pal.accent)
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.85))
                            .tooltip(tip("Pause / Play"))
                            .child(icon(
                                if m.playing { ICON_PAUSE } else { ICON_PLAY },
                                16.0,
                                pal.on_accent,
                            ))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .update(cx, |c, cx| c.media_toggle_play_pause(mid, cx));
                            })),
                    )
                    .child(
                        div()
                            .id("mini-media-mute")
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(wide_w))
                            .h(px(32.))
                            .rounded(px(8.))
                            .bg(pal.chip)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.guide))
                            .tooltip(tip(if m.muted { "Unmute Tab" } else { "Mute Tab" }))
                            .child(icon(
                                if m.muted { ICON_VOLUME_OFF } else { ICON_VOLUME_ON },
                                16.0,
                                pal.text,
                            ))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.toggle_mute_tab(mid, cx));
                            })),
                    )
                    .child(
                        square_btn("mini-media-next", skip_w, pal)
                            .tooltip(tip("Next / Forward 10s"))
                            .child(icon(ICON_SKIP_FORWARD, 16.0, pal.icon))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.media_next_track(mid, cx));
                            })),
                    ),
            )
            .into_any_element()
    });

    // Card: 10 + 32 (title row) + 6 + 32 (controls) + 6 = 86px, plus 8px above it.
    const MEDIA_CARD_H: f32 = 86.0;
    const MEDIA_GAP: f32 = 8.0;
    let mini_media = div()
        .id("sb-mini-media-host")
        .flex_none()
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            if this.media_panel_hovered != *hovered {
                this.media_panel_hovered = *hovered;
                cx.notify();
            }
        }))
        .with_spring(
            "sb-mini-media-wrap",
            SpringAnimation::new(SpringConfig::new(280.0, 34.0, 1.0)).to(show_media_panel),
            move |el, phase| {
                let t = phase.0.clamp(0.0, 1.0);
                if !show_media_panel && t <= 0.01 {
                    if !has_media {
                        media_settled_flag.set(true);
                    }
                    el.h(px(0.))
                        .pt(px(0.))
                        .opacity(0.0)
                        .overflow_hidden()
                        .invisible()
                } else {
                    el.h(px((MEDIA_CARD_H + MEDIA_GAP) * t))
                        .pt(px(MEDIA_GAP * t))
                        .opacity(t)
                        .overflow_hidden()
                        .when(t < 0.02, |d| d.invisible())
                        .children(media_card)
                }
            },
        );

    // 6a. Status Toast Notification (docked above the footer).
    let toast_a = toast_alpha.clamp(0.0, 1.0);
    let status_toast: Option<AnyElement> = if toast_a > 0.02 {
        toast_msg.map(|msg| {
            div()
                .flex_none()
                .h(px(36.0 * toast_a))
                .pt(px(8.0 * toast_a))
                .overflow_hidden()
                .opacity(toast_a)
                .child(
                    orbit_glass(
                        div()
                            .w_full()
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(9.))
                            .flex()
                            .items_center()
                            .gap(px(6.)),
                    )
                    .bg(hex_rgba(theme.surface_bg, 0.94))
                    .border_color(hex_rgba(theme.accent, 0.55))
                    .child(div().w(px(5.)).h(px(5.)).rounded_full().flex_none().bg(accent_gpui))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(hex_rgba(theme.text_primary, 0.96))
                            .truncate()
                            .child(SharedString::from(msg)),
                    ),
                )
                .into_any_element()
        })
    } else {
        None
    };
    // 6b. Downloads Flyout (above the footer's downloads button; reveals on hover or click)
    let active_downloads_count = downloads_snapshot
        .iter()
        .filter(|d| d.status == DownloadStatus::InProgress)
        .count();
    let has_active_downloads = active_downloads_count > 0;
    let (active_rx_sum, active_total_sum) = downloads_snapshot
        .iter()
        .filter(|d| d.status == DownloadStatus::InProgress)
        .fold((0u64, 0u64), |(rx, tot), d| {
            (rx.saturating_add(d.received_bytes), tot.saturating_add(d.total_bytes))
        });
    let overall_dl_progress: Option<f32> = if has_active_downloads && active_total_sum > 0 {
        Some((active_rx_sum as f32 / active_total_sum as f32).clamp(0.0, 1.0))
    } else {
        None
    };

    let show_downloads_flyout =
        win.downloads_flyout_pinned || win.downloads_trigger_hovered || win.downloads_flyout_hovered;
    let dl_flyout_target_h: f32 = if downloads_snapshot.is_empty() {
        76.0
    } else {
        36.0 + (downloads_snapshot.len() as f32 * 46.0) + 12.0
    };

    let dl_rows: Vec<AnyElement> = downloads_snapshot
        .iter()
        .map(|entry| {
            let dl_id = entry.id;
            let filename = if entry.filename.trim().is_empty() {
                "Download".to_owned()
            } else {
                entry.filename.clone()
            };
            let save_path_open = entry.save_path.clone();
            let save_path_reveal = entry.save_path.clone();
            let has_path = !entry.save_path.trim().is_empty();
            let is_active = entry.status == DownloadStatus::InProgress;
            let pct = if entry.total_bytes > 0 {
                Some((entry.received_bytes as f32 / entry.total_bytes as f32).clamp(0.0, 1.0))
            } else {
                None
            };
            let meta_text = match entry.status {
                DownloadStatus::InProgress => {
                    let size_part = if entry.total_bytes > 0 {
                        let pct_int = (pct.unwrap_or(0.0) * 100.0).round() as u32;
                        format!(
                            "{} / {} · {}%",
                            format_dl_bytes(entry.received_bytes),
                            format_dl_bytes(entry.total_bytes),
                            pct_int
                        )
                    } else {
                        format_dl_bytes(entry.received_bytes)
                    };
                    if entry.speed_bps > 0 {
                        format!("{size_part} · {}/s", format_dl_bytes(entry.speed_bps))
                    } else {
                        size_part
                    }
                }
                DownloadStatus::Completed => {
                    let sz = entry.total_bytes.max(entry.received_bytes);
                    if sz > 0 {
                        format!("Completed · {}", format_dl_bytes(sz))
                    } else {
                        "Completed".to_owned()
                    }
                }
                DownloadStatus::Canceled => "Canceled".to_owned(),
                DownloadStatus::Interrupted => "Interrupted".to_owned(),
            };
            let meta_color = match entry.status {
                DownloadStatus::InProgress => accent_gpui,
                DownloadStatus::Completed => hex_rgba(theme.text_muted, 0.88),
                DownloadStatus::Canceled | DownloadStatus::Interrupted => hex_rgba(0xf87171, 0.92),
            };

            div()
                .id(SharedString::from(format!("sb-dl-row-{dl_id}")))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(3.))
                .h(px(42.))
                .px(px(6.))
                .rounded(px(7.))
                .hover(|s| s.bg(subtle_white(0.06)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(hex_rgba(theme.text_primary, 0.95))
                                .truncate()
                                .child(SharedString::from(filename)),
                        )
                        .when(entry.status == DownloadStatus::Completed && has_path, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(2.))
                                    .child(
                                        icon_btn(
                                            SharedString::from(format!("sb-dl-open-{dl_id}")),
                                            "↗",
                                            subtle_white(0.14),
                                        )
                                        .h(px(20.))
                                        .px_1()
                                        .text_color(hex_rgba(theme.text_primary, 0.85))
                                        .tooltip(tip("Open File"))
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            let p = save_path_open.clone();
                                            this.controller
                                                .update(cx, |c, cx| c.open_download_file(&p, cx));
                                        })),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("sb-dl-dir-{dl_id}")))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h(px(20.))
                                            .px_1()
                                            .rounded_md()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(subtle_white(0.14)))
                                            .tooltip(tip("Show in Folder"))
                                            .child(
                                                svg()
                                                    .data(FOLDER_SVG)
                                                    .size(px(12.))
                                                    .text_color(hex_rgba(theme.text_muted, 0.9)),
                                            )
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                let p = save_path_reveal.clone();
                                                this.controller.update(cx, |c, cx| {
                                                    c.reveal_download_in_folder(&p, cx);
                                                });
                                            })),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(meta_color)
                        .truncate()
                        .child(SharedString::from(meta_text)),
                )
                .when(is_active, |d| {
                    let bar_ratio = pct.unwrap_or(0.35).clamp(0.04, 1.0);
                    d.child(
                        div()
                            .w_full()
                            .h(px(3.))
                            .rounded_full()
                            .bg(subtle_white(0.10))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(bar_ratio))
                                    .rounded_full()
                                    .bg(accent_gpui),
                            ),
                    )
                })
                .into_any_element()
        })
        .collect();

    let downloads_card: AnyElement = orbit_glass(
        div()
            .w_full()
            .p_2()
            .rounded(px(10.))
            .flex()
            .flex_col()
            .gap(px(4.)),
    )
    .bg(hex_rgba(theme.surface_bg, 0.94))
    .child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(4.))
            .pb(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(has_active_downloads, |d| {
                        d.child(div().w(px(6.)).h(px(6.)).rounded_full().bg(accent_gpui))
                    })
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hex_rgba(theme.text_primary, 0.96))
                            .child(if has_active_downloads {
                                SharedString::from(format!("Downloading ({active_downloads_count})"))
                            } else {
                                SharedString::from("Downloads")
                            }),
                    ),
            )
            .child(
                div()
                    .id("sb-dl-view-all")
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(5.))
                    .text_size(px(10.5))
                    .text_color(accent_gpui)
                    .cursor_pointer()
                    .hover(|s| s.bg(subtle_white(0.08)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.downloads_flyout_pinned = false;
                        this.downloads_trigger_hovered = false;
                        this.downloads_flyout_hovered = false;
                        this.controller
                            .update(cx, |c, cx| c.open_downloads_page(cx));
                    }))
                    .child("All →"),
            ),
    )
    .when(dl_rows.is_empty(), |d| {
        d.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(4.))
                .py(px(6.))
                .child(
                    div()
                        .text_xs()
                        .text_color(hex_rgba(theme.text_muted, 0.78))
                        .child("No recent downloads"),
                )
                .child(
                    div()
                        .id("sb-dl-open-folder")
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(22.))
                        .px_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|s| s.bg(subtle_white(0.12)))
                        .tooltip(tip("Open Downloads Folder"))
                        .child(
                            svg()
                                .data(FOLDER_SVG)
                                .size(px(12.))
                                .text_color(hex_rgba(theme.text_muted, 0.9)),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.open_downloads_folder(cx));
                        })),
                ),
        )
    })
    .children(dl_rows)
    .into_any_element();

    let downloads_flyout = div()
        .id("sb-downloads-flyout-host")
        .flex_none()
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            if this.downloads_flyout_hovered != *hovered {
                this.downloads_flyout_hovered = *hovered;
                cx.notify();
            }
        }))
        .with_spring(
            "sb-downloads-flyout-wrap",
            SpringAnimation::new(SpringConfig::new(300.0, 35.0, 1.0)).to(show_downloads_flyout),
            move |el, phase| {
                let t = phase.0.clamp(0.0, 1.0);
                if !show_downloads_flyout && t <= 0.01 {
                    el.h(px(0.))
                        .pt(px(0.))
                        .opacity(0.0)
                        .overflow_hidden()
                        .invisible()
                } else {
                    el.h(px((dl_flyout_target_h + 2.0) * t))
                        .pt(px(8.0 * t))
                        .opacity(t)
                        .overflow_hidden()
                        .when(t < 0.02, |d| d.invisible())
                        .child(downloads_card)
                }
            },
        );

    // 7. Footer: Space switcher strip, then profile button + tools + sidebar settings.
    let space_buttons: Vec<_> = spaces_snapshot
        .into_iter()
        .map(|(sid, sp_icon, sp_name)| {
            let is_cur = sid == active_space_id;
            let sp_name_for_ctx = sp_name.clone();
            let theme_accent = theme.accent;
            let theme_text_primary = theme.text_primary;
            let theme_text_muted = theme.text_muted;
            div()
                .id(SharedString::from(format!("space-dot-{}", sid.0)))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded(px(8.))
                .border_1()
                .border_color(transparent_black())
                .cursor_pointer()
                .tooltip(text_tooltip(
                    format!("Space: {sp_name}"),
                    theme.sidebar_bg,
                    theme.border,
                    theme.text_primary,
                ))
                .when(!is_cur, |d| d.hover(move |s| s.bg(pal.row_hover)))
                .text_size(px(13.))
                .child(SharedString::from(sp_icon))
                .drag_over::<DraggedTab>(move |style, _, _, _| {
                    style
                        .bg(hex_rgba(theme_accent, 0.34))
                        .border_color(hex_rgba(theme_accent, 0.95))
                })
                .on_drop::<DraggedTab>(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                    let tid = dragged.tab_id;
                    this.controller.update(cx, |ctrl, cx| {
                        ctrl.move_tab_to_space(tid, sid, cx);
                    });
                    this.clear_tab_drag(cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let pos = ev.position;
                        let items =
                            build_space_context_menu(sid, &sp_name_for_ctx, can_delete_space);
                        this.controller
                            .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
                    }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| c.switch_space(sid, cx));
                }))
                .with_spring(
                    SharedString::from(format!("space-dot-spring-{}", sid.0)),
                    SpringAnimation::new(SpringConfig::new(340.0, 37.0, 1.0)).to(is_cur),
                    move |el, phase| {
                        let t = phase.0.clamp(0.0, 1.0);
                        let text_col = phase.interpolate_clamped(
                            hex_rgba(theme_text_muted, 1.0),
                            hex_rgba(theme_text_primary, 1.0),
                        );
                        el.when(t > 0.005, |d| d.bg(hex_rgba(theme_accent, 0.22 * t)))
                            .border_color(hex_rgba(theme_accent, t))
                            .text_color(text_col)
                    },
                )
        })
        .collect();

    let spaces_row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(28.))
        .child(
            div()
                .id("dock-spaces-scroll")
                .flex()
                .items_center()
                .gap(px(4.))
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .children(space_buttons),
        )
        .child(
            square_btn("dock-add-space", 28.0, pal)
                .tooltip(tip("Create New Space"))
                .child(icon(ICON_PLUS, 14.0, pal.icon))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.execute_action(BrowserAction::NewSpace, cx);
                    });
                })),
        );

    let tool_size = if compact { 28.0 } else { 32.0 };
    let selected_bg = hex_rgba(theme.accent, 0.22);
    let profile_initial = profile
        .name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "•".to_owned());
    let profile_btn = div()
        .id("sb-profile-btn")
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(32.))
        .px(px(if compact { 6. } else { 8. }))
        .min_w_0()
        .rounded(px(8.))
        .cursor_pointer()
        .hover(move |s| s.bg(pal.row_hover))
        .tooltip(text_tooltip(
            format!("Profile: {} · Manage Profiles", profile.name),
            theme.sidebar_bg,
            theme.border,
            theme.text_primary,
        ))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.controller.update(cx, |c, cx| {
                c.toggle_settings_page(Some(SettingsSection::Profiles), cx);
            });
        }))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded(px(6.))
                .bg(pal.accent)
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(pal.on_accent)
                .child(SharedString::from(profile_initial)),
        )
        .when(!compact, |d| {
            d.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(pal.text)
                    .child(SharedString::from(profile.name.clone())),
            )
            .child(icon(ICON_CHEVRON_DOWN, 14.0, pal.icon))
        });

    let dock_settings_tip = text_tooltip(
        format!("Settings · Profile: {} (Ctrl+,)", profile.name),
        theme.sidebar_bg,
        theme.border,
        theme.text_primary,
    );

    let downloads_btn = div()
        .id("dock-downloads-wrap")
        .flex()
        .flex_none()
        .items_center()
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            if this.downloads_trigger_hovered != *hovered {
                this.downloads_trigger_hovered = *hovered;
                cx.notify();
            }
        }))
        .child(
            square_btn("dock-downloads-btn", tool_size, pal)
                .relative()
                .when(has_active_downloads, |d| d.bg(hex_rgba(theme.accent, 0.20)))
                .when(
                    !has_active_downloads && (downloads_page_open || win.downloads_flyout_pinned),
                    |d| d.bg(selected_bg),
                )
                .tooltip(text_tooltip(
                    if has_active_downloads {
                        if let Some(p) = overall_dl_progress {
                            format!(
                                "Downloading ({active_downloads_count}) · {}% — Click to pin",
                                (p * 100.0).round() as u32
                            )
                        } else {
                            format!("Downloading ({active_downloads_count}) — Click to pin")
                        }
                    } else {
                        "Downloads (Ctrl+J) — Hover for flyout".to_owned()
                    },
                    theme.sidebar_bg,
                    theme.border,
                    theme.text_primary,
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.downloads_flyout_pinned = !this.downloads_flyout_pinned;
                    cx.notify();
                }))
                .child(icon(
                    ICON_DOWNLOAD,
                    16.0,
                    if has_active_downloads { pal.accent } else { pal.icon },
                ))
                .when(has_active_downloads, |d| {
                    let ratio = overall_dl_progress.unwrap_or(0.4).clamp(0.08, 1.0);
                    d.child(
                        div()
                            .absolute()
                            .left(px(5.))
                            .right(px(5.))
                            .bottom(px(3.))
                            .h(px(2.5))
                            .rounded_full()
                            .bg(pal.chip)
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(ratio))
                                    .rounded_full()
                                    .bg(accent_gpui),
                            ),
                    )
                }),
        );

    let footer_row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .child(profile_btn)
        .child(div().flex_1())
        .child(downloads_btn)
        .child(
            square_btn("dock-easels", tool_size, pal)
                .when(active_is_easels, |d| d.bg(selected_bg))
                .tooltip(tip("Easels (arona://easels)"))
                .child(icon(ICON_EASELS, 16.0, pal.icon))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.open_easels_page(cx);
                    });
                })),
        )
        .child(
            square_btn("dock-lib", tool_size, pal)
                .when(active_drawer == Some(DrawerTab::Library), |d| d.bg(selected_bg))
                .tooltip(tip("History & Downloads"))
                .child(icon(ICON_LIBRARY, 16.0, pal.icon))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.toggle_drawer(DrawerTab::Library, cx);
                    });
                })),
        )
        .child(
            square_btn("dock-settings", tool_size, pal)
                .when(settings_page_open, |d| d.bg(selected_bg))
                .tooltip(dock_settings_tip)
                .child(icon(ICON_SLIDERS, 16.0, pal.icon))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.toggle_settings_page(None, cx);
                    });
                })),
        );

    let footer = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(8.))
        .pt(px(BLOCK_GAP))
        // The space switcher is only useful with a second space (Settings can add one).
        .when(can_delete_space, |d| d.child(spaces_row))
        .child(footer_row);

    let show_open_tabs = !today_tabs.is_empty() || win.dragging_tab_id.is_some();

    let tabs_scroll = div()
        .id("sb-scroll-tabs")
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll()
        .track_scroll(&win.tabs_scroll)
        .gap(px(ROW_GAP))
        .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
            if ev.click_count() == 2 {
                this.controller.update(cx, |c, cx| {
                    c.open_command_bar(String::new(), CommandBarMode::NewTab, cx);
                });
            }
        }))
        .child(pinned_header)
        .children(pinned_rows)
        // Pushes the Open Tabs block to the bottom while everything fits; collapses to
        // `BLOCK_GAP` once the list scrolls.
        .child(div().flex_1().min_h(px(BLOCK_GAP)))
        // Only with tabs open, or while dragging a tab (the header is where it is unpinned).
        .when(show_open_tabs, |d| d.child(open_tabs_header).child(new_tab_row))
        .children(today_rows);

    let tabs_section: AnyElement = if win.space_switch_seq > 0 {
        let dir = f32::from(win.space_switch_dir);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                tabs_scroll.relative().with_animation(
                    SharedString::from(format!("sb-space-fade-{}", win.space_switch_seq)),
                    Animation::new(Duration::from_millis(280)).with_easing(ease_out_cubic),
                    move |el, delta| {
                        let t = delta.clamp(0.0, 1.0);
                        let offset = (1.0 - t) * 56.0 * dir;
                        el.opacity(0.25 + 0.75 * t).left(px(offset))
                    },
                ),
            )
            .into_any_element()
    } else {
        tabs_scroll.into_any_element()
    };

    let content_w = target_sidebar_width.max(160.0);
    let content_alpha =
        ((sidebar_width - 28.0) / (target_sidebar_width * 0.45).max(40.0)).clamp(0.0, 1.0);

    // Combine Sidebar + Resize Handle
    div()
        .relative()
        .flex()
        .w(px(sidebar_width))
        .h_full()
        .overflow_hidden()
        .bg(sidebar_gpui)
        .child(
            div()
                .w(px(content_w))
                .flex_none()
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .px(px(BLOCK_GAP))
                .pb(px(BLOCK_GAP))
                .text_size(px(13.))
                .text_color(pal.text)
                .opacity(content_alpha)
                .when(content_alpha < 0.02, |d| d.invisible())
                .child(top_row)
                .child(url_pill)
                .child(favorites_section)
                .child(tabs_section)
                .children(status_toast)
                .child(downloads_flyout)
                .child(mini_media)
                .child(footer),
        )
        .child(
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
        .into_any_element()
}

/// Recursively renders pinned `SidebarNode` trees: folder rows with a rotating chevron and an
/// accordion spring for their children (indented behind a 1px guide line), plus tab rows.
#[allow(clippy::too_many_arguments)]
fn render_pinned_nodes(
    nodes: &[SidebarNode],
    rename: &RenameState,
    space_id: Option<SpaceId>,
    hovered_tab: Option<TabId>,
    hovered_folder: Option<FolderId>,
    seen_tab_ids: &HashSet<TabId>,
    selected_tabs: &HashSet<TabId>,
    pinned_tabs_map: &HashMap<TabId, (arona_core::Tab, Option<Arc<Image>>, bool)>,
    folders_in_space: &[(FolderId, String)],
    live_folder_ids: &HashSet<FolderId>,
    current_space_id: SpaceId,
    all_spaces: &[(SpaceId, String)],
    fav_tab_ids: &[TabId],
    visible_ids: &[TabId],
    active_tab_id: Option<TabId>,
    hide_folder_counts: bool,
    theme: &arona_core::SpaceTheme,
    pal: Palette,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.border, theme.text_primary);

    nodes
        .iter()
        .filter_map(|node| match node {
            SidebarNode::Folder {
                id: folder_id,
                name,
                icon: folder_icon,
                collapsed,
                children,
            } => {
                let folder_id = *folder_id;
                let collapsed = *collapsed;
                let child_count = children.len();
                let folder_drop_bg = hex_rgba(theme.accent, 0.18);
                let is_folder_hovered = hovered_folder == Some(folder_id);
                let is_live_folder = live_folder_ids.contains(&folder_id);
                let folder_rename_input = space_id.and_then(|sid| {
                    rename_input_for(rename, SidebarRename::Folder(sid, folder_id))
                });

                let open_h = calculate_nodes_height(children, pinned_tabs_map);
                let child_elements = render_pinned_nodes(
                    children,
                    rename,
                    space_id,
                    hovered_tab,
                    hovered_folder,
                    seen_tab_ids,
                    selected_tabs,
                    pinned_tabs_map,
                    folders_in_space,
                    live_folder_ids,
                    current_space_id,
                    all_spaces,
                    fav_tab_ids,
                    visible_ids,
                    active_tab_id,
                    hide_folder_counts,
                    theme,
                    pal,
                    cx,
                );

                let folder_fade_bg = theme.sidebar_bg;
                let folder_header = div()
                    .id(SharedString::from(format!("pin-folder-{}", folder_id.0)))
                    .relative()
                    .overflow_hidden()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .h(px(ROW_H))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_color(if collapsed { pal.icon } else { pal.text })
                    .when(!collapsed, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .hover(move |s| s.bg(pal.row_hover))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            if this.hovered_folder != Some(folder_id) {
                                this.hovered_folder = Some(folder_id);
                                cx.notify();
                            }
                        } else if this.hovered_folder == Some(folder_id) {
                            this.hovered_folder = None;
                            cx.notify();
                        }
                    }))
                    .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(folder_drop_bg))
                    .on_drop::<DraggedTab>(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.move_tab_to_pinned(dragged.tab_id, Some(folder_id), None, cx);
                        });
                        this.clear_tab_drag(cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if let Some(sid) = space_id {
                                let pos = ev.position;
                                let mut items = vec![
                                    ContextMenuItem::new(
                                        "📌",
                                        "Pin Active Tab Here",
                                        ContextMenuAction::PinActiveTabToFolder(folder_id),
                                    ),
                                    ContextMenuItem::new(
                                        if collapsed { "▸" } else { "▾" },
                                        if collapsed {
                                            "Expand Folder"
                                        } else {
                                            "Collapse Folder"
                                        },
                                        ContextMenuAction::ToggleFolder(sid, folder_id),
                                    ),
                                    ContextMenuItem::new(
                                        "✎",
                                        "Rename",
                                        ContextMenuAction::RenameFolder(sid, folder_id),
                                    ),
                                    ContextMenuItem::new(
                                        "📁",
                                        "New Subfolder",
                                        ContextMenuAction::NewSubfolder(sid, folder_id),
                                    ),
                                ];
                                if is_live_folder {
                                    items.push(
                                        ContextMenuItem::new(
                                            "↻",
                                            "Refresh Live Folder",
                                            ContextMenuAction::RefreshLiveFolder(folder_id),
                                        )
                                        .with_separator(),
                                    );
                                    items.push(ContextMenuItem::new(
                                        "✕",
                                        "Detach Live Feed",
                                        ContextMenuAction::RemoveLiveFolderFeed(folder_id),
                                    ));
                                } else {
                                    items.push(
                                        ContextMenuItem::new(
                                            "📡",
                                            "Make Live Folder...",
                                            ContextMenuAction::OpenLiveFoldersSettings,
                                        )
                                        .with_separator(),
                                    );
                                }
                                items.push(
                                    ContextMenuItem::new(
                                        if hide_folder_counts { "◉" } else { "○" },
                                        if hide_folder_counts {
                                            "Show Folder Item Counts"
                                        } else {
                                            "Hide Folder Item Counts"
                                        },
                                        ContextMenuAction::ToggleFolderCounts,
                                    )
                                    .with_separator(),
                                );
                                items.push(
                                    ContextMenuItem::new(
                                        "✕",
                                        "Delete Folder (Keep Tabs)",
                                        ContextMenuAction::DeleteFolder(sid, folder_id),
                                    )
                                    .with_separator()
                                    .destructive(),
                                );
                                this.controller
                                    .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
                            }
                        }),
                    )
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(sid) = space_id {
                            this.controller.update(cx, |c, cx| {
                                if ev.click_count() >= 2 {
                                    // Undo the first click's toggle, then rename.
                                    c.data.toggle_folder(sid, folder_id);
                                    c.start_sidebar_rename(SidebarRename::Folder(sid, folder_id), cx);
                                    return;
                                }
                                c.data.toggle_folder(sid, folder_id);
                                c.save_now();
                                cx.notify();
                            });
                        }
                    }))
                    .child(
                        icon(ICON_CHEVRON_RIGHT, 14.0, pal.icon).with_spring(
                            SharedString::from(format!("folder-chev-{}", folder_id.0)),
                            SpringAnimation::new(SpringConfig::new(300.0, 35.0, 1.0)).to(!collapsed),
                            |el, phase| {
                                let t = phase.0.clamp(0.0, 1.0);
                                el.with_transformation(Transformation::rotate(radians(
                                    t * std::f32::consts::FRAC_PI_2,
                                )))
                            },
                        ),
                    )
                    // A custom folder emoji replaces the folder glyph.
                    .map(|d| {
                        if !folder_icon.is_empty() && folder_icon != "📁" {
                            d.child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .justify_center()
                                    .w(px(16.))
                                    .child(SharedString::from(folder_icon.clone())),
                            )
                        } else {
                            d.child(icon(
                                ICON_FOLDER,
                                16.0,
                                if collapsed { pal.icon } else { pal.accent },
                            ))
                        }
                    })
                    .map(|d| match folder_rename_input {
                        Some(input) => d.child(rename_field(input)),
                        None => d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(name.clone())),
                        ),
                    })
                    .when(is_live_folder, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded_full()
                                .bg(hex_rgba(0x10b981, 0.18))
                                .border_1()
                                .border_color(hex_rgba(0x34d399, 0.45))
                                .text_size(px(9.))
                                .line_height(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hex_rgba(0x34d399, 0.98))
                                .child("LIVE"),
                        )
                    })
                    .when(child_count > 0 && !hide_folder_counts, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.label)
                                .child(child_count.to_string()),
                        )
                    })
                    .child({
                        let pin_btn = square_btn(
                            SharedString::from(format!("folder-pin-active-{}", folder_id.0)),
                            24.0,
                            pal,
                        )
                        .tooltip(tip("Pin Active Tab Into Folder"))
                        .child(icon(ICON_PIN, 14.0, pal.icon))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.controller.update(cx, |c, cx| {
                                if let Some(active_id) = c.data.active_tab_id() {
                                    c.pin_tab(active_id, Some(folder_id), cx);
                                }
                            });
                        }));
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .pl(px(14.))
                            .pr(px(4.))
                            .rounded_r(px(8.))
                            .bg(linear_gradient(
                                90.0,
                                linear_color_stop(hex_rgba(folder_fade_bg, 0.0), 0.0),
                                linear_color_stop(hex_rgba(folder_fade_bg, 0.94), 0.42),
                            ))
                            .with_spring(
                                SharedString::from(format!("folder-act-{}", folder_id.0)),
                                SpringAnimation::new(SpringConfig::new(360.0, 38.0, 1.0))
                                    .to(is_folder_hovered),
                                move |el, phase| {
                                    let alpha = phase.0.clamp(0.0, 1.0);
                                    if !is_folder_hovered && alpha < 0.02 {
                                        el.right(px(-8.0)).opacity(0.0).invisible()
                                    } else {
                                        el.right(px(-(1.0 - alpha) * 8.0))
                                            .opacity(alpha)
                                            .child(pin_btn)
                                    }
                                },
                            )
                    });

                // Children sit behind a 1px guide line (margin-left 15, padding-left 8).
                let children_box = div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(ROW_GAP))
                    .ml(px(15.))
                    .pl(px(8.))
                    .border_l_1()
                    .border_color(pal.guide)
                    .with_spring(
                        SharedString::from(format!("folder-children-{}", folder_id.0)),
                        SpringAnimation::new(SpringConfig::new(300.0, 35.0, 1.0)).to(!collapsed),
                        move |el, phase| {
                            let t = phase.0.clamp(0.0, 1.0);
                            if (collapsed && t <= 0.005) || open_h <= 0.0 {
                                el.h(px(0.)).opacity(0.0).overflow_hidden().invisible()
                            } else {
                                el.pt(px(ROW_GAP))
                                    .h(px(open_h * t))
                                    .opacity(t)
                                    .overflow_hidden()
                                    .when(t < 0.02, |d| d.invisible())
                                    .children(child_elements)
                            }
                        },
                    );

                Some(
                    div()
                        .id(SharedString::from(format!("pin-folder-wrap-{}", folder_id.0)))
                        .flex()
                        .flex_col()
                        .flex_none()
                        .child(folder_header)
                        .child(children_box)
                        .into_any_element(),
                )
            }
            SidebarNode::Tab { tab_id } => {
                let (tab, icon, is_loaded) = pinned_tabs_map.get(tab_id)?;
                let is_fav = fav_tab_ids.contains(tab_id);
                Some(render_tab_row(
                    format!("pin-tab-{}", tab.id.0),
                    rename_input_for(rename, SidebarRename::Tab(*tab_id)),
                    tab,
                    icon.clone(),
                    true,
                    is_fav,
                    *is_loaded,
                    folders_in_space,
                    current_space_id,
                    all_spaces,
                    visible_ids.contains(tab_id),
                    active_tab_id == Some(*tab_id),
                    hovered_tab == Some(*tab_id),
                    selected_tabs.contains(tab_id),
                    !seen_tab_ids.contains(tab_id),
                    theme,
                    pal,
                    cx,
                ))
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn render_tab_row(
    id_prefix: String,
    rename_input: Option<Entity<TextField>>,
    tab: &arona_core::Tab,
    favicon: Option<Arc<Image>>,
    is_pinned: bool,
    is_fav: bool,
    is_loaded: bool,
    folders: &[(FolderId, String)],
    current_space_id: SpaceId,
    all_spaces: &[(SpaceId, String)],
    is_visible: bool,
    is_focused: bool,
    is_hovered: bool,
    is_selected: bool,
    is_new_tab: bool,
    theme: &arona_core::SpaceTheme,
    pal: Palette,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let tid: TabId = tab.id;
    let title = tab.display_title().to_owned();
    let tab_for_menu = tab.clone();
    let folders_for_menu = folders.to_vec();
    let spaces_for_menu = all_spaces.to_vec();
    let drag_bg = theme.surface_bg;
    let drag_text = theme.text_primary;
    let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.border, theme.text_primary);
    let row_tip = {
        let weak = cx.weak_entity();
        text_tooltip_gated(
            tab_tooltip_text(&title, &tab.url),
            move |cx| weak.upgrade().is_none_or(|w| w.read(cx).row_actions_hovered != Some(tid)),
            theme.sidebar_bg,
            theme.border,
            theme.text_primary,
        )
    };
    // Tracks the cursor over the row's own buttons so the row tooltip doesn't cover theirs.
    let track_actions_hover = move |this: &mut BrowserWindow, hovered: &bool, _: &mut Window, _: &mut Context<BrowserWindow>| {
        if *hovered {
            this.row_actions_hovered = Some(tid);
        } else if this.row_actions_hovered == Some(tid) {
            this.row_actions_hovered = None;
        }
    };

    // Sleeping = no live view; internal arona:// pages never have one, so they don't count.
    let is_sleeping =
        !is_loaded && (is_pinned || !arona_core::url_util::is_internal_page_url(&tab.url));
    let text_alpha = if is_visible {
        1.0
    } else if is_sleeping {
        0.6
    } else {
        0.9
    };

    // Active row: raised surface + 1px accent border. Split partners on screen get the surface
    // only; a multi-selection is an accent tint (bordered only when it is also the active row).
    let accent_tint = hex_rgba(theme.accent, 0.16);
    let (row_bg, row_border, row_hover) = if is_selected {
        (
            Some(accent_tint),
            if is_focused { pal.accent } else { transparent_black().into() },
            accent_tint,
        )
    } else if is_focused {
        (Some(pal.active), pal.accent, pal.active_hover)
    } else if is_visible {
        (Some(pal.active), transparent_black().into(), pal.active_hover)
    } else {
        (None, transparent_black().into(), pal.row_hover)
    };

    let row_fade_bg = theme.sidebar_bg;
    let has_status_badges = tab.is_playing_audio || tab.is_muted;
    let row_el = div()
        .id(SharedString::from(id_prefix.clone()))
        .relative()
        .overflow_hidden()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px(px(8.))
        .h(px(ROW_H))
        .rounded(px(8.))
        .border_1()
        .border_color(row_border)
        .when_some(row_bg, |d, bg| d.bg(bg))
        .cursor_pointer()
        .hover(move |s| s.bg(row_hover))
        .tooltip(row_tip)
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered {
                if this.hovered_tab != Some(tid) {
                    this.hovered_tab = Some(tid);
                    cx.notify();
                }
            } else if this.hovered_tab == Some(tid) {
                this.hovered_tab = None;
                cx.notify();
            }
        }))
        .on_drag(
            DraggedTab {
                tab_id: tid,
                title: title.clone(),
            },
            {
                let weak = cx.weak_entity();
                move |dragged, _offset, window, cx| {
                    let tab_id = dragged.tab_id;
                    let weak = weak.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = weak.update(cx, |win, cx| {
                            win.dragging_tab_id = Some(tab_id);
                            cx.notify();
                        });
                    });
                    cx.new(|_| DragTabPreview {
                        title: dragged.title.clone(),
                        bg_rgb: drag_bg,
                        text_rgb: drag_text,
                    })
                }
            },
        )
        .drag_over::<DraggedTab>(move |style, _, _, _| {
            style
                .border_t_2()
                .border_color(pal.accent)
                .bg(pal.row_hover)
        })
        .on_drop::<DraggedTab>(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
            this.controller.update(cx, |c, cx| {
                if is_pinned {
                    c.move_tab_to_pinned(dragged.tab_id, None, Some(tid), cx);
                } else {
                    c.move_tab_to_today(dragged.tab_id, Some(tid), cx);
                }
            });
            this.clear_tab_drag(cx);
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
                // Selected rows in sidebar order (pinned, then Today); bulk menu only for 2 or more.
                let mut order = Vec::new();
                let mut all_pinned = false;
                if this.selected_tabs.contains(&tid)
                    && let Some(s) = this.controller.read(cx).data.active_space()
                {
                    collect_pinned_ids(&s.pinned, false, &mut order);
                    order.extend(s.today.iter().copied());
                    order.retain(|id| this.selected_tabs.contains(id));
                    all_pinned = order.iter().all(|&id| s.contains_pinned_tab(id));
                }
                let items = if order.len() >= 2 {
                    build_bulk_tab_context_menu(order, all_pinned, current_space_id, &spaces_for_menu)
                } else {
                    let can_sleep = this.controller.read(cx).can_sleep_tab(tid);
                    build_tab_context_menu(
                        &tab_for_menu,
                        is_pinned,
                        is_fav,
                        can_sleep,
                        &folders_for_menu,
                        current_space_id,
                        &spaces_for_menu,
                    )
                };
                this.controller
                    .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
            }),
        )
        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
            cx.stop_propagation();
            let mods = ev.modifiers();
            if mods.control {
                if !this.selected_tabs.remove(&tid) {
                    this.selected_tabs.insert(tid);
                }
                this.select_anchor = Some(tid);
                cx.notify();
                return;
            }
            if mods.shift {
                let ctrl = this.controller.read(cx);
                let mut list = Vec::new();
                if let Some(s) = ctrl.data.active_space() {
                    if is_pinned {
                        collect_pinned_ids(&s.pinned, true, &mut list);
                    } else {
                        list = s.today.clone();
                    }
                }
                let anchor = this.select_anchor.or(ctrl.data.active_tab_id());
                this.selected_tabs = select_range(&list, anchor, tid).into_iter().collect();
                cx.notify();
                return;
            }
            if !this.selected_tabs.is_empty() {
                this.selected_tabs.clear();
                cx.notify();
            }
            this.select_anchor = Some(tid);
            this.controller.update(cx, |c, cx| {
                if ev.click_count() >= 2 {
                    c.start_sidebar_rename(SidebarRename::Tab(tid), cx);
                } else {
                    c.activate_tab(tid, cx);
                }
            });
        }))
        .child(render_site_icon(
            SharedString::from(format!("{id_prefix}-spin")),
            favicon,
            &tab.url,
            &title,
            tab.is_loading,
            16.0,
            theme,
        ))
        .map(|d| match rename_input {
            Some(input) => d.child(rename_field(input)),
            None => d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hex_rgba(theme.text_primary, text_alpha))
                    .when(is_focused, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(SharedString::from(title)),
            ),
        })
        .when(has_status_badges, |d| {
            let muted = tab.is_muted;
            d.child(
                square_btn(SharedString::from(format!("{id_prefix}-mute")), 24.0, pal)
                    .on_hover(cx.listener(track_actions_hover))
                    .tooltip(tip(if muted { "Unmute Tab" } else { "Mute Tab" }))
                    .child(icon(
                        if muted { ICON_VOLUME_OFF } else { ICON_VOLUME_ON },
                        14.0,
                        if muted { pal.dim } else { pal.accent },
                    ))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.controller
                            .update(cx, |c, cx| c.toggle_mute_tab(tid, cx));
                    })),
            )
        })
        .child({
            let split_btn = square_btn(SharedString::from(format!("{id_prefix}-split")), 24.0, pal)
                .tooltip(tip("Open in Split View"))
                .child(icon(ICON_SPLIT, 14.0, pal.icon))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.controller
                        .update(cx, |c, cx| c.toggle_split_with_tab(Some(tid), cx));
                }));
            let close_btn = square_btn(SharedString::from(format!("{id_prefix}-close")), 24.0, pal)
                .tooltip(tip(if is_pinned {
                    "Close Tab (Keep Pinned)"
                } else {
                    "Close Tab"
                }))
                .child(icon(ICON_CLOSE, 14.0, pal.icon))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.controller.update(cx, |c, cx| c.close_tab(tid, cx));
                }));
            div()
                .id(SharedString::from(format!("{id_prefix}-actions-wrap")))
                .on_hover(cx.listener(track_actions_hover))
                .absolute()
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .gap(px(2.))
                .pl(px(18.))
                .pr(px(3.))
                .rounded_r(px(8.))
                .bg(linear_gradient(
                    90.0,
                    linear_color_stop(hex_rgba(row_fade_bg, 0.0), 0.0),
                    linear_color_stop(hex_rgba(row_fade_bg, 0.94), 0.36),
                ))
                .with_spring(
                    SharedString::from(format!("{id_prefix}-actions")),
                    SpringAnimation::new(SpringConfig::new(360.0, 38.0, 1.0)).to(is_hovered),
                    move |el, phase| {
                        let alpha = phase.0.clamp(0.0, 1.0);
                        if !is_hovered && alpha < 0.02 {
                            el.right(px(-10.0)).opacity(0.0).invisible()
                        } else {
                            el.right(px(-(1.0 - alpha) * 10.0))
                                .opacity(alpha)
                                .child(split_btn)
                                .child(close_btn)
                        }
                    },
                )
        });

    if is_new_tab {
        div()
            .w_full()
            .flex_none()
            .overflow_hidden()
            .child(row_el)
            .with_animation(
                SharedString::from(format!("{id_prefix}-enter")),
                Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                |el, delta| {
                    let d = delta.clamp(0.0, 1.0);
                    el.h(px(ROW_H * (0.65 + 0.35 * d))).opacity(0.25 + 0.75 * d)
                },
            )
            .into_any_element()
    } else {
        row_el.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_range_spans_anchor_to_target_in_either_direction() {
        let ids: Vec<TabId> = (0..5).map(|_| TabId::new()).collect();
        assert_eq!(select_range(&ids, Some(ids[1]), ids[3]), ids[1..=3].to_vec());
        assert_eq!(select_range(&ids, Some(ids[3]), ids[1]), ids[1..=3].to_vec());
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
    }

    #[test]
    fn address_badges_only_state_facts() {
        assert_eq!(address_kind("http://10.0.0.20:8989/"), (ICON_SERVER, Some("Local")));
        assert_eq!(address_kind("https://192.168.1.1"), (ICON_SERVER, Some("Local")));
        assert_eq!(address_kind("http://[::1]:3000"), (ICON_SERVER, Some("Local")));
        assert_eq!(address_kind("http://nas.local"), (ICON_SERVER, Some("Local")));
        assert_eq!(address_kind("http://localhost:5173"), (ICON_SERVER, Some("Local")));
        assert_eq!(address_kind("http://example.com"), (ICON_ALERT, Some("Not secure")));
        assert_eq!(address_kind("https://example.com"), (ICON_LOCK, None));
        assert_eq!(address_kind("https://8.8.8.8"), (ICON_LOCK, None));
        assert_eq!(address_kind("arona://newtab"), (ICON_SEARCH, None));
        assert_eq!(address_kind("arona://settings"), (ICON_GLOBE, None));
    }

    #[test]
    fn folder_height_counts_rows_and_open_children() {
        let tab = arona_core::Tab::new(
            arona_core::ProfileId::new(),
            "https://a.com".into(),
            "A".into(),
        );
        let tid = tab.id;
        let map = HashMap::from([(tid, (tab, None, false))]);
        let leaf = SidebarNode::Tab { tab_id: tid };
        let folder = |collapsed| SidebarNode::Folder {
            id: FolderId::new(),
            name: "F".into(),
            icon: String::new(),
            collapsed,
            children: vec![leaf.clone(), leaf.clone()],
        };
        let row = ROW_H + ROW_GAP;
        assert_eq!(calculate_nodes_height(&[folder(true)], &map), row);
        assert_eq!(calculate_nodes_height(&[folder(false)], &map), 3.0 * row);
        // Tabs missing from the map are not rendered.
        let gone = SidebarNode::Tab { tab_id: TabId::new() };
        assert_eq!(calculate_nodes_height(&[gone], &map), 0.0);
    }
}
