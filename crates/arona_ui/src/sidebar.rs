//! Left sidebar: navigation controls, URL pill, Favorites grid, Pinned Folders,
//! Today list + Clear sweep, Mini Media Player, Space & Profile dock, and resize handle.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use arona_core::url_util::display_host;
use arona_core::{BrowserAction, DownloadEntry, DownloadStatus, FolderId, SidebarNode, SpaceId, TabId};
use arona_motion::{ColorRgba, ease_out_cubic};
use gpui::{
    Animation, AnimationExt, AnyElement, ClickEvent, Context, Entity, FontWeight, Image,
    InteractiveElement, MouseButton, MouseDownEvent, ObjectFit, ParentElement, Render, Rgba,
    SharedString, SpringAnimation, SpringConfig, StatefulInteractiveElement, Styled,
    Transformation, Window, WindowControlArea, div, ease_out_quint, img, linear_color_stop,
    linear_gradient, prelude::*, px, radians, relative, rgba, svg, transparent_black,
};

use crate::browser_window::BrowserWindow;
use crate::command_bar::CommandBarMode;
use crate::context_menu::{ContextMenuAction, ContextMenuItem, build_space_context_menu};
use crate::state::{DrawerTab, SidebarRename};
use crate::text_field::TextField;
use crate::theme_util::{
    FOLDER_SVG, ORBIT_GLASS, ORBIT_GLASS_HOVER, ORBIT_HIGHLIGHT, ORBIT_STROKE, PAUSE_SVG,
    SKIP_BACK_SVG, SKIP_FORWARD_SVG, VOLUME_OFF_SVG, VOLUME_ON_SVG, hex_rgba, icon_btn, orbit_glass, orbit_raised_shadows, subtle_white,
    text_tooltip, text_tooltip_gated, to_gpui_rgba,
};

const CHEVRON_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12"><path fill="none" stroke="#000" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" d="M4.25 2.5L7.75 6L4.25 9.5"/></svg>"##;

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

/// Computes the total pixel height occupied by a slice of pinned `SidebarNode`s
/// (`32px` per tab row including `2px` gap, `30px` per folder header + open descendants).
fn calculate_nodes_height(
    nodes: &[SidebarNode],
    tabs_map: &HashMap<TabId, (arona_core::Tab, Option<Arc<Image>>, bool)>,
) -> f32 {
    nodes
        .iter()
        .map(|node| match node {
            SidebarNode::Tab { tab_id } => {
                if tabs_map.contains_key(tab_id) {
                    32.0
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
                    30.0
                } else {
                    30.0 + calculate_nodes_height(children, tabs_map)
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
        let media_tab_opt = data.background_playing_tab().cloned();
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
        )
    };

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

    let hover_bg = rgba(ORBIT_GLASS_HOVER);
    let accent_gpui = to_gpui_rgba(accent);
    let is_pure_black_sb = sidebar_bg.r < 0.01 && sidebar_bg.g < 0.01 && sidebar_bg.b < 0.01;
    let sidebar_gpui = if is_pure_black_sb {
        to_gpui_rgba(sidebar_bg)
    } else {
        to_gpui_rgba(sidebar_bg.with_alpha(0.55))
    };
    let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.border, theme.text_primary);
    let compact_top = target_sidebar_width < 220.0;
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

    // 1. Top Nav & Window Drag Strip
    let can_back = active_tab.as_ref().is_some_and(|t| t.can_go_back);
    let can_fwd = active_tab.as_ref().is_some_and(|t| t.can_go_forward);

    let make_top_btn = |id: &'static str, label: &'static str, tip_label: &'static str| {
        let btn = icon_btn(id, label, subtle_white(0.06)).tooltip(tip(tip_label));
        if compact_top { btn.px_1() } else { btn.px_1p5() }
    };

    let top_row = div()
        .flex()
        .items_center()
        .gap_1()
        .h(px(34.))
        .px_2p5()
        .child(
            make_top_btn("sb-collapse", "◧", "Hide Sidebar (Ctrl+S)")
                .text_color(hex_rgba(theme.text_muted, 0.88))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| c.toggle_sidebar(cx));
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(16.))
                .when(!is_maximized, |d| d.h(px(30.)).mt(px(4.)))
                .when(is_maximized, |d| d.h_full())
                .window_control_area(WindowControlArea::Drag),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_0p5()
                .child(
                    make_top_btn("sb-back", "←", "Back (Alt+Left)")
                        .text_color(hex_rgba(
                            theme.text_primary,
                            if can_back { 0.86 } else { 0.28 },
                        ))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                if let Some(id) = c.data.active_tab_id() {
                                    c.go_back(id, cx);
                                }
                            });
                        })),
                )
                .child(
                    make_top_btn("sb-fwd", "→", "Forward (Alt+Right)")
                        .text_color(hex_rgba(
                            theme.text_primary,
                            if can_fwd { 0.86 } else { 0.28 },
                        ))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                if let Some(id) = c.data.active_tab_id() {
                                    c.go_forward(id, cx);
                                }
                            });
                        })),
                )
                .child(
                    make_top_btn("sb-reload", "↻", "Reload (Ctrl+R)")
                        .text_color(hex_rgba(theme.text_primary, 0.78))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            let c = this.controller.read(cx);
                            if let Some(id) = c.data.active_tab_id() {
                                c.engine.reload(id);
                            }
                        })),
                ),
        );

    // 2. Sleek URL Pill + Extension Cluster Trigger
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

    let url_pill = div().px_2p5().pb_2().child(
        orbit_glass(
            div()
                .id("sb-url-pill")
                .flex()
                .items_center()
                .justify_between()
                .gap_1p5()
                .pl_3()
                .pr_1p5()
                .h(px(34.))
                .rounded(px(10.)),
        )
        .cursor_pointer()
        .hover(|s| s.bg(rgba(ORBIT_GLASS_HOVER)))
            .tooltip(tip("Search or Edit URL (Ctrl+L)"))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    let cur = c.data.active_tab().map(|t| t.url.clone()).unwrap_or_default();
                    c.open_command_bar(cur, CommandBarMode::EditCurrentUrl, cx);
                });
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(hex_rgba(theme.text_primary, 0.92))
                    .truncate()
                    .child(SharedString::from(url_display)),
            )
            .child(
                div()
                    .id("sb-ext-cluster-btn")
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(22.))
                    .h(px(22.))
                    .rounded_full()
                    .bg(subtle_white(0.08))
                    .hover(|s| s.bg(subtle_white(0.16)))
                    .text_xs()
                    .text_color(hex_rgba(theme.text_primary, 0.85))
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
                    .child("◎"),
            ),
    );

    // 3. Minimalist Icon-Only Favorites Grid (Profile-scoped, supports drag reorder & drop-to-promote)
    let fav_cols: u16 = win
        .controller
        .read(cx)
        .data
        .effective_favorites_per_row(target_sidebar_width);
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
                .h(px(38.))
                .rounded(px(10.))
                .border_1()
                .border_color(transparent_black())
                .when(is_active, |d| {
                    d.shadow(orbit_raised_shadows())
                        .hover(|s| s.bg(subtle_white(0.18)))
                })
                .when(!is_active, |d| d.hover(|s| s.bg(rgba(ORBIT_GLASS_HOVER))))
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
                .drag_over::<DraggedTab>(|style, _, _, _| {
                    style
                        .border_color(subtle_white(0.24))
                        .bg(subtle_white(0.14))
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
                    16.0,
                    &theme,
                ))
                .when(!is_active && (is_loaded || tab.is_playing_audio), |d| {
                    let dot_alpha = if tab.is_playing_audio { 0.72 } else { 0.42 };
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(3.))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .w(px(4.))
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(subtle_white(dot_alpha)),
                            ),
                    )
                })
                .with_spring(
                    SharedString::from(format!("fav-spring-{}", tid.0)),
                    SpringAnimation::new(SpringConfig::new(340.0, 37.0, 1.0)).to(is_active),
                    |el, phase| {
                        let bg = phase.interpolate_clamped(
                            rgba(ORBIT_GLASS),
                            subtle_white(0.15),
                        );
                        let border = phase.interpolate_clamped(
                            rgba(ORBIT_STROKE),
                            rgba(ORBIT_HIGHLIGHT),
                        );
                        el.bg(bg).border_color(border)
                    },
                )
                .into_any_element()
        })
        .collect();

    let fav_drop_bg = subtle_white(0.08);
    let no_favs = fav_tiles.is_empty();
    let favorites_section = div()
        .id("sb-fav-scroll")
        .flex_shrink_0()
        .max_h(px(136.))
        .min_h(px(38.))
        .overflow_y_scroll()
        .px_2p5()
        .pb_2()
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
                    .h(px(30.))
                    .rounded_lg()
                    .border_1()
                    .border_color(subtle_white(0.08))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(hex_rgba(theme.text_muted, 0.6))
                    .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(fav_drop_bg))
                    .child("Drop tab here for Favorites"),
            )
        })
        .when(!no_favs, |d| {
            d.child(
                div()
                    .w_full()
                    .grid()
                    .grid_cols(fav_cols)
                    .gap_1p5()
                    .rounded_lg()
                    .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(fav_drop_bg))
                    .children(fav_tiles),
            )
        });

    // 4. Quiet Space / Pinned Section (Recursive Folders + Pinned Tabs)
    let space_id = space.as_ref().map(|s| s.id);
    let rename: RenameState = win
        .controller
        .read(cx)
        .sidebar_rename
        .map(|t| (t, win.rename_input.clone()));
    let pinned_rows = render_pinned_nodes(
        &pinned_nodes,
        0,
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
        accent_gpui,
        cx,
    );

    // Bring the active row into view when the active tab changes (never on plain re-renders,
    // so manual scrolling is left alone). Child order of `sb-scroll-tabs`: pinned header,
    // top-level pinned rows, divider, New Tab row, Today rows.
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
                    .map(|i| 1 + rendered_pinned + 2 + i);
            }
            if let Some(ix) = target {
                win.tabs_scroll.scroll_to_item(ix);
            }
        }
    }

    let pin_hdr_drop_bg = subtle_white(0.08);
    let space_name_for_ctx = active_space_name.clone();
    let is_pinned_hdr_hovered = win.hovered_pinned_hdr;
    let space_rename_input = rename_input_for(&rename, SidebarRename::Space(active_space_id));
    let pinned_header = div()
        .id("sb-pinned-hdr")
        .flex()
        .items_center()
        .justify_between()
        .px_2()
        .py_1()
        .rounded_md()
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            if this.hovered_pinned_hdr != *hovered {
                this.hovered_pinned_hdr = *hovered;
                cx.notify();
            }
        }))
        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pin_hdr_drop_bg))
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
                    .truncate()
                    .text_xs()
                    .text_color(hex_rgba(theme.text_muted, 0.72))
                    .child(SharedString::from(active_space_name)),
            ),
        })
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .child(
                    icon_btn("sb-new-folder", "+", subtle_white(0.08))
                        .px_1p5()
                        .text_color(hex_rgba(theme.text_muted, 0.85))
                        .tooltip(tip("New Folder"))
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
                )
                .with_spring(
                    "sb-pinned-hdr-actions",
                    SpringAnimation::new(SpringConfig::new(360.0, 38.0, 1.0))
                        .to(is_pinned_hdr_hovered),
                    |el, phase| {
                        let alpha = phase.0.clamp(0.0, 1.0);
                        el.opacity(alpha).when(alpha < 0.02, |d| d.invisible())
                    },
                ),
        );

    // 5. Hairline Divider with inline `↓ Clear`, `+ New Tab` row, and Today Tabs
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
                0,
                visible_ids.contains(&tid),
                active_tab_id == Some(tid),
                win.hovered_tab == Some(tid),
                win.selected_tabs.contains(&tid),
                !win.seen_tab_ids.contains(&tid),
                &theme,
                accent_gpui,
                cx,
            )
        })
        .collect();

    let today_hdr_drop_bg = subtle_white(0.08);
    let divider_clear_row = div()
        .id("sb-today-divider")
        .flex()
        .items_center()
        .gap_2()
        .px_1()
        .py_1()
        .rounded_md()
        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(today_hdr_drop_bg))
        .on_drop::<DraggedTab>(cx.listener(|this, dragged: &DraggedTab, _, cx| {
            this.controller.update(cx, |c, cx| {
                c.move_tab_to_today(dragged.tab_id, None, cx);
            });
            this.clear_tab_drag(cx);
        }))
        .child(div().flex_1().h(px(1.)).bg(subtle_white(0.08)))
        .when(has_today_tabs, |d| {
            d.child(
                div()
                    .id("sb-clear-today")
                    .flex()
                    .flex_none()
                    .items_center()
                    .px_1p5()
                    .h(px(20.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(hex_rgba(theme.text_muted, 0.72))
                    .hover(|s| {
                        s.bg(subtle_white(0.06))
                            .text_color(hex_rgba(theme.text_primary, 0.9))
                    })
                    .tooltip(tip("Clear All Unpinned Today Tabs"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.controller.update(cx, |c, cx| c.clear_today_tabs(cx));
                    }))
                    .child("↓ Clear"),
            )
        });

    let new_tab_row = div()
        .id("sb-new-tab")
        .flex()
        .items_center()
        .gap_2()
        .w_full()
        .h(px(30.))
        .px_2()
        .rounded_lg()
        .cursor_pointer()
        .hover(|s| s.bg(subtle_white(0.06)))
        .text_xs()
        .text_color(hex_rgba(theme.text_muted, 0.78))
        .tooltip(tip("New Tab (Ctrl+T)"))
        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(today_hdr_drop_bg))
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
        .child("+")
        .child("New Tab");

    // 6. Media Controls Bar (docked at the bottom of the sidebar whenever media is playing)
    let has_media = media_tab_opt.is_some();
    let media_dock_info = media_tab_opt
        .as_ref()
        .map(|t| (t.id, t.is_muted, t.media_title.clone().unwrap_or_else(|| t.display_title().to_owned())));
    if let Some(media_tab) = media_tab_opt {
        let label = media_tab
            .media_title
            .clone()
            .unwrap_or_else(|| media_tab.display_title().to_owned());
        win.media_settled.set(false);
        win.last_media_snapshot = Some((media_tab.id, label, media_tab.is_muted));
    } else {
        win.media_trigger_hovered = false;
        win.media_panel_hovered = false;
        if win.media_settled.get() {
            win.last_media_snapshot = None;
        }
    }
    let show_media_panel = has_media;

    let media_settled_flag = win.media_settled.clone();
    let media_card: Option<AnyElement> = win.last_media_snapshot.clone().map(|(mid, label, muted)| {
        orbit_glass(
            div()
                .w_full()
                .px_2()
                .py(px(6.))
                .rounded(px(10.))
                .flex()
                .flex_col()
                .gap(px(4.)),
        )
        .border_color(hex_rgba(theme.accent, 0.48))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_1p5()
                .child(
                    div()
                        .id("mini-media-jump")
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .cursor_pointer()
                        .tooltip(tip("Jump to Playing Tab"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.activate_tab(mid, cx));
                        }))
                        .child(div().text_xs().text_color(accent_gpui).child("♫"))
                        .child(
                            div()
                                .text_xs()
                                .text_color(hex_rgba(theme.text_primary, 0.95))
                                .truncate()
                                .child(SharedString::from(label)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_0p5()
                        .child(
                            icon_btn("mini-media-pip", "⧉", hover_bg)
                                .h(px(22.))
                                .px_1()
                                .tooltip(tip("Picture-in-Picture (Alt+P)"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.toggle_picture_in_picture(mid, cx));
                                })),
                        )
                        .child(
                            div()
                                .id("mini-media-mute")
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(22.))
                                .px_1()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .tooltip(tip(if muted { "Unmute Tab" } else { "Mute Tab" }))
                                .child(
                                    svg()
                                        .data(if muted { VOLUME_OFF_SVG } else { VOLUME_ON_SVG })
                                        .size(px(12.))
                                        .text_color(hex_rgba(theme.text_primary, 0.85)),
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| c.toggle_mute_tab(mid, cx));
                                })),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .child(
                    icon_btn("mini-media-prev", "", hover_bg)
                        .h(px(22.))
                        .px_2()
                        .child(
                            svg()
                                .data(SKIP_BACK_SVG)
                                .size(px(11.))
                                .text_color(hex_rgba(theme.text_primary, 0.88)),
                        )
                        .tooltip(tip("Previous / Rewind 10s"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.media_prev_track(mid, cx));
                        })),
                )
                .child(
                    icon_btn("mini-media-play-pause", "", hex_rgba(theme.accent, 0.30))
                        .h(px(22.))
                        .px_2p5()
                        .bg(hex_rgba(theme.accent, 0.18))
                        .child(
                            svg()
                                .data(PAUSE_SVG)
                                .size(px(11.))
                                .text_color(hex_rgba(theme.text_primary, 0.98)),
                        )
                        .tooltip(tip("Pause / Play"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.media_toggle_play_pause(mid, cx));
                        })),
                )
                .child(
                    icon_btn("mini-media-next", "", hover_bg)
                        .h(px(22.))
                        .px_2()
                        .child(
                            svg()
                                .data(SKIP_FORWARD_SVG)
                                .size(px(11.))
                                .text_color(hex_rgba(theme.text_primary, 0.88)),
                        )
                        .tooltip(tip("Next / Forward 10s"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.media_next_track(mid, cx));
                        })),
                ),
        )
        .into_any_element()
    });

    let mini_media = div()
        .id("sb-mini-media-host")
        .mx_2p5()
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
                        .pb(px(0.))
                        .opacity(0.0)
                        .overflow_hidden()
                        .invisible()
                } else {
                    el.h(px(66.0 * t))
                        .pb(px(6.0 * t))
                        .opacity(t)
                        .overflow_hidden()
                        .when(t < 0.02, |d| d.invisible())
                        .children(media_card)
                }
            },
        );

    // 6a. Status Toast Notification (docked at the bottom of the sidebar)
    let toast_a = toast_alpha.clamp(0.0, 1.0);
    let status_toast: Option<AnyElement> = if toast_a > 0.02 {
        toast_msg.map(|msg| {
            div()
                .mx_2p5()
                .h(px(34.0 * toast_a))
                .pb(px(6.0 * toast_a))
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

    // 6b. Downloads Flyout (tucked behind bottom dock `↓` progress pill; reveals on hover or click)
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
        .mx_2p5()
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
                        .pb(px(0.))
                        .opacity(0.0)
                        .overflow_hidden()
                        .invisible()
                } else {
                    el.h(px(dl_flyout_target_h * t))
                        .pb(px(6.0 * t))
                        .opacity(t)
                        .overflow_hidden()
                        .when(t < 0.02, |d| d.invisible())
                        .child(downloads_card)
                }
            },
        );

    // 7. Bottom Space & Tool Dock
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
                .w(px(26.))
                .h(px(26.))
                .rounded_md()
                .border_1()
                .border_color(transparent_black())
                .cursor_pointer()
                .tooltip(text_tooltip(
                    format!("Space: {sp_name}"),
                    theme.sidebar_bg,
                    theme.border,
                    theme.text_primary,
                ))
                .when(!is_cur, |d| d.hover(move |s| s.bg(hover_bg)))
                .text_xs()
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
                        el.when(t > 0.005, |d| d.bg(hex_rgba(theme_accent, 0.28 * t)))
                            .border_color(hex_rgba(theme_accent, t))
                            .text_color(text_col)
                    },
                )
        })
        .collect();

    let dock_settings_tip = text_tooltip(
        format!("Settings · Profile: {} (Ctrl+,)", profile.name),
        theme.sidebar_bg,
        theme.border,
        theme.text_primary,
    );

    let bottom_dock = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_1()
        .h(px(38.))
        .px_2p5()
        .border_t_1()
        .border_color(hex_rgba(theme.border, 0.45))
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .id("dock-spaces-scroll")
                        .flex()
                        .items_center()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .overflow_x_scroll()
                        .children(space_buttons),
                )
                .child(
                    icon_btn("dock-add-space", "+", hover_bg)
                        .px_1p5()
                        .text_color(hex_rgba(theme.text_muted, 1.0))
                        .tooltip(tip("Create New Space"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.execute_action(BrowserAction::NewSpace, cx);
                            });
                        })),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .h_full()
                .gap_0p5()
                .when_some(media_dock_info, |d, (mid, muted, title)| {
                    d.child(
                        div()
                            .id("dock-media-wrap")
                            .flex()
                            .items_center()
                            .h_full()
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if this.media_trigger_hovered != *hovered {
                                    this.media_trigger_hovered = *hovered;
                                    cx.notify();
                                }
                            }))
                            .child(
                                icon_btn("dock-media-pill", "♫", hover_bg)
                                    .px_1p5()
                                    .bg(if muted {
                                        subtle_white(0.06)
                                    } else {
                                        hex_rgba(theme.accent, 0.18)
                                    })
                                    .text_color(if muted {
                                        hex_rgba(theme.text_muted, 0.9)
                                    } else {
                                        accent_gpui
                                    })
                                    .tooltip(text_tooltip(
                                        format!("Playing: {title} · Click to open"),
                                        theme.sidebar_bg,
                                        theme.border,
                                        theme.text_primary,
                                    ))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.controller
                                            .update(cx, |c, cx| c.activate_tab(mid, cx));
                                    })),
                            ),
                    )
                })
                .child(
                    div()
                        .id("dock-downloads-wrap")
                        .flex()
                        .items_center()
                        .h_full()
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            if this.downloads_trigger_hovered != *hovered {
                                this.downloads_trigger_hovered = *hovered;
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .id("dock-downloads-btn")
                                .relative()
                                .flex()
                                .items_center()
                                .justify_center()
                                .px_1p5()
                                .h(px(26.))
                                .rounded_md()
                                .text_xs()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .when(has_active_downloads, |d| {
                                    d.bg(hex_rgba(theme.accent, 0.20))
                                        .text_color(accent_gpui)
                                })
                                .when(
                                    !has_active_downloads
                                        && (downloads_page_open || win.downloads_flyout_pinned),
                                    |d| d.bg(hex_rgba(theme.accent, 0.25)),
                                )
                                .when(!has_active_downloads, |d| {
                                    d.text_color(hex_rgba(theme.text_muted, 1.0))
                                })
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
                                .child("↓")
                                .when(has_active_downloads, |d| {
                                    let ratio = overall_dl_progress.unwrap_or(0.4).clamp(0.08, 1.0);
                                    d.child(
                                        div()
                                            .absolute()
                                            .left(px(3.))
                                            .right(px(3.))
                                            .bottom(px(2.))
                                            .h(px(2.5))
                                            .rounded_full()
                                            .bg(subtle_white(0.16))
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
                        ),
                )
                .child(
                    icon_btn("dock-easels", "◫", hover_bg)
                        .px_1p5()
                        .when(active_is_easels, |d| {
                            d.bg(hex_rgba(theme.accent, 0.25))
                        })
                        .text_color(hex_rgba(theme.text_muted, 1.0))
                        .tooltip(tip("Easels (arona://easels)"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.open_easels_page(cx);
                            });
                        })),
                )
                .child(
                    icon_btn("dock-lib", "▤", hover_bg)
                        .px_1p5()
                        .when(active_drawer == Some(DrawerTab::Library), |d| {
                            d.bg(hex_rgba(theme.accent, 0.25))
                        })
                        .text_color(hex_rgba(theme.text_muted, 1.0))
                        .tooltip(tip("History & Downloads"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.toggle_drawer(DrawerTab::Library, cx);
                            });
                        })),
                )
                .child(
                    icon_btn("dock-settings", "⚙", hover_bg)
                        .px_1p5()
                        .when(settings_page_open, |d| {
                            d.bg(hex_rgba(theme.accent, 0.25))
                        })
                        .text_color(hex_rgba(theme.text_muted, 1.0))
                        .tooltip(dock_settings_tip)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.toggle_settings_page(None, cx);
                            });
                        })),
                ),
        );

    let tabs_scroll = div()
        .id("sb-scroll-tabs")
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll()
        .track_scroll(&win.tabs_scroll)
        .px_2p5()
        .gap_0p5()
        .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
            if ev.click_count() == 2 {
                this.controller.update(cx, |c, cx| {
                    c.open_command_bar(String::new(), CommandBarMode::NewTab, cx);
                });
            }
        }))
        .child(pinned_header)
        .children(pinned_rows)
        .child(divider_clear_row)
        .child(new_tab_row)
        .children(today_rows);

    let tabs_section: AnyElement = if win.space_switch_seq > 0 {
        let dir = f32::from(win.space_switch_dir);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .overflow_hidden()
            .child(
                tabs_scroll.with_animation(
                    SharedString::from(format!("sb-space-fade-{}", win.space_switch_seq)),
                    Animation::new(Duration::from_millis(280)).with_easing(ease_out_cubic),
                    move |el, delta| {
                        let t = delta.clamp(0.0, 1.0);
                        let offset = (1.0 - t) * 56.0 * dir;
                        el.opacity(0.25 + 0.75 * t)
                            .pl(px((10.0 + offset).max(0.0)))
                            .pr(px((10.0 - offset).max(0.0)))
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
                .opacity(content_alpha)
                .when(content_alpha < 0.02, |d| d.invisible())
                .child(top_row)
                .child(url_pill)
                .child(favorites_section)
                .child(tabs_section)
                .children(status_toast)
                .child(downloads_flyout)
                .child(mini_media)
                .child(bottom_dock),
        )
        .child(
            div()
                .id("sb-resize-grip")
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(5.))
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

/// Recursively renders pinned `SidebarNode` trees with accordion spring animation,
/// rotating inline SVG chevron, fading child count, and soft hover actions.
#[allow(clippy::too_many_arguments)]
fn render_pinned_nodes(
    nodes: &[SidebarNode],
    depth: usize,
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
    accent_gpui: Rgba,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let hover_bg = subtle_white(0.08);
    let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.border, theme.text_primary);

    nodes
        .iter()
        .filter_map(|node| match node {
            SidebarNode::Folder {
                id: folder_id,
                name,
                icon,
                collapsed,
                children,
            } => {
                let folder_id = *folder_id;
                let collapsed = *collapsed;
                let child_count = children.len();
                let indent = px(8.0 + depth as f32 * 14.0);
                let folder_drop_bg = hex_rgba(theme.accent, 0.18);
                let is_folder_hovered = hovered_folder == Some(folder_id);
                let is_live_folder = live_folder_ids.contains(&folder_id);
                let folder_rename_input = space_id.and_then(|sid| {
                    rename_input_for(rename, SidebarRename::Folder(sid, folder_id))
                });

                let open_h = calculate_nodes_height(children, pinned_tabs_map);
                let child_elements = render_pinned_nodes(
                    children,
                    depth + 1,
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
                    accent_gpui,
                    cx,
                );

                let folder_fade_bg = theme.sidebar_bg;
                let folder_header = div()
                    .id(SharedString::from(format!("pin-folder-{}", folder_id.0)))
                    .relative()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(indent)
                    .pr_1p5()
                    .h(px(28.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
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
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_xs()
                            .text_color(hex_rgba(theme.text_primary, 0.92))
                            .child(
                                svg()
                                    .data(CHEVRON_SVG)
                                    .size(px(10.))
                                    .flex_shrink_0()
                                    .text_color(hex_rgba(theme.text_muted, 0.9))
                                    .with_spring(
                                        SharedString::from(format!("folder-chev-{}", folder_id.0)),
                                        SpringAnimation::new(SpringConfig::new(300.0, 35.0, 1.0))
                                            .to(!collapsed),
                                        |el, phase| {
                                            let t = phase.0.clamp(0.0, 1.0);
                                            el.with_transformation(Transformation::rotate(radians(
                                                t * std::f32::consts::FRAC_PI_2,
                                            )))
                                        },
                                    ),
                            )
                            .when(!icon.is_empty() && icon != "📁", |d| {
                                d.child(SharedString::from(icon.clone()))
                            })
                            .map(|d| match folder_rename_input {
                                Some(input) => d.child(rename_field(input)),
                                None => d.child(div().truncate().child(SharedString::from(name.clone()))),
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
                                        .text_color(hex_rgba(theme.text_muted, 0.7))
                                        .child(format!("({child_count})"))
                                        .with_spring(
                                            SharedString::from(format!(
                                                "folder-cnt-{}",
                                                folder_id.0
                                            )),
                                            SpringAnimation::new(SpringConfig::new(
                                                300.0, 35.0, 1.0,
                                            ))
                                            .to(!collapsed),
                                            |el, phase| {
                                                let t = phase.0.clamp(0.0, 1.0);
                                                if t >= 0.98 {
                                                    el.w(px(0.))
                                                        .opacity(0.0)
                                                        .overflow_hidden()
                                                        .invisible()
                                                } else {
                                                    let alpha = (1.0 - t).clamp(0.0, 1.0);
                                                    el.opacity(alpha)
                                                        .when(alpha < 0.02, |d| d.invisible())
                                                }
                                            },
                                        ),
                                )
                            }),
                    )
                    .child({
                        let pin_btn = icon_btn(
                            SharedString::from(format!("folder-pin-active-{}", folder_id.0)),
                            "⌖",
                            subtle_white(0.14),
                        )
                        .text_color(hex_rgba(theme.text_muted, 0.9))
                        .tooltip(tip("Pin Active Tab Into Folder"))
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
                            .pr(px(2.))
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

                let children_box = div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .with_spring(
                        SharedString::from(format!("folder-children-{}", folder_id.0)),
                        SpringAnimation::new(SpringConfig::new(300.0, 35.0, 1.0)).to(!collapsed),
                        move |el, phase| {
                            let t = phase.0.clamp(0.0, 1.0);
                            if (collapsed && t <= 0.005) || open_h <= 0.0 {
                                el.h(px(0.)).opacity(0.0).overflow_hidden().invisible()
                            } else {
                                el.pt(px(2.0))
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
                    depth,
                    visible_ids.contains(tab_id),
                    active_tab_id == Some(*tab_id),
                    hovered_tab == Some(*tab_id),
                    selected_tabs.contains(tab_id),
                    !seen_tab_ids.contains(tab_id),
                    theme,
                    accent_gpui,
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
    depth: usize,
    is_visible: bool,
    is_focused: bool,
    is_hovered: bool,
    is_selected: bool,
    is_new_tab: bool,
    theme: &arona_core::SpaceTheme,
    accent_gpui: Rgba,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let tid: TabId = tab.id;
    let indent = px(8.0 + depth as f32 * 14.0);
    let title = tab.display_title().to_owned();
    let tab_for_menu = tab.clone();
    let folders_for_menu = folders.to_vec();
    let spaces_for_menu = all_spaces.to_vec();
    let drag_bg = theme.surface_bg;
    let drag_text = theme.text_primary;
    let accent_rgb = theme.accent;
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
        0.72
    } else {
        0.90
    };

    let row_fade_bg = theme.sidebar_bg;
    let has_status_badges = tab.is_playing_audio || tab.is_muted;
    let row_el = div()
        .id(SharedString::from(id_prefix.clone()))
        .relative()
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_between()
        .gap_1()
        .pl(indent)
        .pr_1p5()
        .h(px(30.))
        .rounded(px(10.))
        .border_1()
        .border_color(transparent_black())
        .cursor_pointer()
        .when(is_focused, |d| d.shadow(orbit_raised_shadows()))
        .when(!is_visible, |d| d.hover(|s| s.bg(rgba(ORBIT_GLASS_HOVER))))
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
        .drag_over::<DraggedTab>(|style, _, _, _| {
            style
                .border_t_2()
                .border_color(subtle_white(0.32))
                .bg(subtle_white(0.06))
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
        .child(
            div()
                .absolute()
                .left(px(1.))
                .top(px(7.))
                .w(px(2.))
                .rounded_full()
                .bg(accent_gpui)
                .with_spring(
                    SharedString::from(format!("{id_prefix}-accent-bar")),
                    SpringAnimation::new(SpringConfig::new(420.0, 38.0, 1.0)).to(is_focused),
                    |el, phase| {
                        let t = phase.0.clamp(0.0, 1.0);
                        el.h(px(6.0 + 10.0 * t))
                            .opacity(t)
                            .when(t < 0.02, |d| d.invisible())
                    },
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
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
                            .text_xs()
                            .text_color(hex_rgba(theme.text_primary, text_alpha))
                            .truncate()
                            .child(SharedString::from(title)),
                    ),
                }),
        )
        .when(has_status_badges, |d| {
            d.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_0p5()
                    .when(tab.is_playing_audio || tab.is_muted, |d| {
                        let muted = tab.is_muted;
                        d.child(
                            div()
                                .id(SharedString::from(format!("{id_prefix}-mute")))
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(22.))
                                .px_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|s| s.bg(subtle_white(0.14)))
                                .on_hover(cx.listener(track_actions_hover))
                                .tooltip(tip(if muted { "Unmute Tab" } else { "Mute Tab" }))
                                .child(
                                    svg()
                                        .data(if muted { VOLUME_OFF_SVG } else { VOLUME_ON_SVG })
                                        .size(px(12.))
                                        .text_color(if muted {
                                            hex_rgba(theme.text_muted, 0.85)
                                        } else {
                                            accent_gpui
                                        }),
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.controller
                                        .update(cx, |c, cx| c.toggle_mute_tab(tid, cx));
                                })),
                        )
                    }),
            )
        })
        .child({
            let split_btn = icon_btn(
                SharedString::from(format!("{id_prefix}-split")),
                "◫",
                subtle_white(0.14),
            )
            .px_1p5()
            .text_color(hex_rgba(theme.text_muted, 0.85))
            .tooltip(tip("Open in Split View"))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.controller
                    .update(cx, |c, cx| c.toggle_split_with_tab(Some(tid), cx));
            }));
            let close_btn = icon_btn(
                SharedString::from(format!("{id_prefix}-close")),
                "×",
                subtle_white(0.14),
            )
            .px_1p5()
            .text_color(hex_rgba(theme.text_muted, 0.85))
            .tooltip(tip(if is_pinned {
                "Close Tab (Keep Pinned)"
            } else {
                "Close Tab"
            }))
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
                .gap_0p5()
                .pl(px(18.))
                .pr(px(3.))
                .rounded_r(px(9.))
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
        })
        .with_spring(
            SharedString::from(format!("{id_prefix}-focus")),
            SpringAnimation::new(SpringConfig::new(340.0, 37.0, 1.0)).to(is_focused),
            move |el, phase| {
                let t = phase.0.clamp(0.0, 1.0);
                let bg = if is_visible {
                    Some(phase.interpolate_clamped(
                        rgba(ORBIT_GLASS),
                        subtle_white(0.13),
                    ))
                } else if t > 0.005 {
                    Some(subtle_white(0.13 * t))
                } else {
                    None
                };
                let border = if is_visible {
                    phase.interpolate_clamped(rgba(ORBIT_STROKE), rgba(ORBIT_HIGHLIGHT))
                } else if t > 0.005 {
                    subtle_white(0.13 * t)
                } else {
                    subtle_white(0.0)
                };
                // Multi-selection: accent tint, distinct from the white active-row glass.
                let (bg, border) = match (is_selected, is_focused) {
                    (true, false) => (Some(hex_rgba(accent_rgb, 0.16)), hex_rgba(accent_rgb, 0.55)),
                    (true, true) => (bg, hex_rgba(accent_rgb, 0.55)),
                    _ => (bg, border),
                };
                el.when_some(bg, |d, c| d.bg(c)).border_color(border)
            },
        );

    if is_new_tab {
        div()
            .w_full()
            .overflow_hidden()
            .child(row_el)
            .with_animation(
                SharedString::from(format!("{id_prefix}-enter")),
                Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                |el, delta| {
                    let d = delta.clamp(0.0, 1.0);
                    el.h(px(20.0 + 10.0 * d)).opacity(0.25 + 0.75 * d)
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
}
