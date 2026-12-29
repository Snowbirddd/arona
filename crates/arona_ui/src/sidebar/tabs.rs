//! The scrolling tab list: Space header, pinned folders and tabs, `Clear` divider, New Tab and
//! Today rows, plus the tab context menus.

use arona_ui_kit::motion::Tactile as _;
use super::*;
use arona_core::appearance::UiStyle;

/// Alloc-free element-id keys: the high 64 bits of a v4 UUID are unique in practice.
fn tab_key(id: TabId) -> u64 {
    id.0.as_u64_pair().0
}
fn folder_key(id: FolderId) -> u64 {
    id.0.as_u64_pair().0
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
            Icon::Pin,
            format!("{} {n} Tabs", if all_pinned { "Unpin" } else { "Pin" }),
            ContextMenuAction::SetTabsPinned(ids.clone(), !all_pinned),
        ),
        ContextMenuItem::new(
            Icon::Folder,
            format!("New Folder with {n} Tabs"),
            ContextMenuAction::NewFolderWithTabs(ids.clone()),
        ),
    ];
    for (sid, name) in all_spaces {
        if *sid == current_space_id {
            continue;
        }
        let item = ContextMenuItem::new(
            Icon::Forward,
            format!("Move to Space \"{name}\""),
            ContextMenuAction::MoveTabsToSpace(ids.clone(), *sid),
        );
        items.push(if items.len() == 2 {
            item.with_separator()
        } else {
            item
        });
    }
    items.push(
        ContextMenuItem::new(
            Icon::Close,
            format!("Close {n} Tabs"),
            ContextMenuAction::CloseTabs(ids),
        )
        .with_separator()
        .destructive(),
    );
    items
}

/// Split View, Peek, Copy URL, Reload and Mute: shared by the tab and favorite menus.
fn open_items(tab: &Tab) -> [ContextMenuItem; 5] {
    let tid = tab.id;
    [
        ContextMenuItem::new(
            Icon::Split,
            "Open in Split View",
            ContextMenuAction::OpenInSplit(tid),
        )
        .with_separator(),
        ContextMenuItem::new(
            Icon::Eye,
            "Open in Peek",
            ContextMenuAction::OpenInPeek(tab.url.clone()),
        ),
        ContextMenuItem::new(
            Icon::Link,
            "Copy URL",
            ContextMenuAction::CopyUrl(tab.url.clone()),
        )
        .with_separator(),
        ContextMenuItem::new(Icon::Reload, "Reload", ContextMenuAction::ReloadTab(tid)),
        ContextMenuItem::new(
            if tab.is_muted {
                Icon::VolumeOn
            } else {
                Icon::VolumeOff
            },
            if tab.is_muted { "Unmute" } else { "Mute" },
            ContextMenuAction::ToggleMuteTab(tid),
        ),
    ]
}

fn build_tab_context_menu(
    tab: &Tab,
    is_pinned: bool,
    is_fav: bool,
    folders: &[(FolderId, String)],
    current_space_id: SpaceId,
    all_spaces: &[(SpaceId, String)],
) -> Vec<ContextMenuItem> {
    let tid = tab.id;
    let mut items = Vec::new();
    if !is_pinned {
        items.push(ContextMenuItem::new(
            Icon::Pin,
            "Pin Tab",
            ContextMenuAction::PinTab(tid, None),
        ));
        items.extend(folders.iter().map(|(fid, fname)| {
            ContextMenuItem::new(
                Icon::Folder,
                format!("Pin to \"{fname}\""),
                ContextMenuAction::PinTab(tid, Some(*fid)),
            )
        }));
    } else {
        if tab.has_drifted_from_pin() {
            items.push(ContextMenuItem::new(
                Icon::RotateCcw,
                "Reset to Pinned URL",
                ContextMenuAction::ResetPinnedOrigin(tid),
            ));
        }
        items.push(ContextMenuItem::new(
            Icon::Pin,
            "Unpin to Today",
            ContextMenuAction::UnpinTab(tid),
        ));
    }
    items.push(
        if is_fav {
            ContextMenuItem::new(
                Icon::Star,
                "Remove from Favorites",
                ContextMenuAction::DemoteFavorite(tid),
            )
        } else {
            ContextMenuItem::new(
                Icon::Star,
                "Add to Favorites",
                ContextMenuAction::AddFavorite(tid),
            )
        }
        .with_separator(),
    );
    items.extend([
        ContextMenuItem::new(
            Icon::Folder,
            "New Folder with This Tab",
            ContextMenuAction::NewFolderWithTabs(vec![tid]),
        ),
        ContextMenuItem::new(Icon::Pencil, "Rename", ContextMenuAction::RenameTab(tid))
            .with_separator(),
        ContextMenuItem::new(
            Icon::Copy,
            "Duplicate Tab",
            ContextMenuAction::DuplicateTab(tid),
        ),
    ]);
    items.extend(open_items(tab));
    if !arona_core::url_util::is_internal_page_url(&tab.url) {
        items.push(ContextMenuItem::new(
            Icon::Pip,
            "Pop Out / Dock Tab",
            ContextMenuAction::TogglePopOutTab(tid),
        ));
    }
    if tab.is_playing_audio || tab.media_title.is_some() {
        items.push(ContextMenuItem::new(
            Icon::Pip,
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
                Icon::Close,
                "Close & Unpin",
                ContextMenuAction::CloseAndUnpinTab(tid),
            )
        } else {
            ContextMenuItem::new(Icon::Close, "Close Tab", ContextMenuAction::CloseTab(tid))
        }
        .with_separator()
        .destructive(),
    );
    items.push(
        ContextMenuItem::new(
            Icon::Close,
            "Close Other Tabs",
            ContextMenuAction::CloseOtherTabs(tid),
        )
        .destructive(),
    );
    if !is_pinned {
        items.push(
            ContextMenuItem::new(
                Icon::ChevronUp,
                "Close Tabs Above",
                ContextMenuAction::CloseTabsAbove(tid),
            )
            .destructive(),
        );
    }
    items.push(
        ContextMenuItem::new(
            Icon::ChevronDown,
            "Close Tabs Below",
            ContextMenuAction::CloseTabsBelow(tid),
        )
        .destructive(),
    );
    items.push(
        ContextMenuItem::new(
            Icon::RotateCcw,
            "Reopen Closed Tab",
            ContextMenuAction::ReopenClosedTab,
        )
        .with_separator(),
    );
    items
}

pub(super) fn build_favorite_context_menu(tab: &Tab) -> Vec<ContextMenuItem> {
    let tid = tab.id;
    let mut items = vec![
        ContextMenuItem::new(
            Icon::Star,
            "Unpin from Favorites",
            ContextMenuAction::DemoteFavorite(tid),
        ),
        ContextMenuItem::new(
            Icon::Pin,
            "Move to Pinned",
            ContextMenuAction::MoveFavoriteToPinned(tid),
        ),
    ];
    items.extend(open_items(tab));
    items.push(
        ContextMenuItem::new(
            Icon::Close,
            "Close & Unpin",
            ContextMenuAction::CloseAndUnpinTab(tid),
        )
        .with_separator()
        .destructive(),
    );
    items
}

fn render_rail_tab_tile(
    s: &Sb,
    tid: TabId,
    is_pinned: bool,
    cx: &Context<BrowserWindow>,
) -> Option<AnyElement> {
    let (tab, favicon, _is_loaded) = s.entry(tid)?;
    let pal = s.pal;
    let is_visible = s.visible_ids.contains(&tid);
    let is_focused = s.ctrl.data.active_tab_id() == Some(tid);
    let key = tab_key(tid);

    let tile =
        rail_tab_tile(
            s,
            ("rail-tab", key),
            ("rail-tab-spin", key),
            tab,
            favicon,
            is_visible,
            is_focused,
            false,
            cx,
        )
        .drag_over::<DraggedTab>(move |style, _, _, _| {
            style
                .border_t_2()
                .border_color(pal.accent)
                .bg(pal.row_hover)
        })
        .on_drop(on_tab_drop(cx, move |c, id, cx| {
            if is_pinned {
                c.move_tab_to_pinned(id, None, Some(tid), cx);
            } else {
                c.move_tab_to_today(id, Some(tid), cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let c = this.controller.read(cx);
                let (Some(space), Some(tab)) = (c.data.active_space(), c.data.tabs.get(&tid))
                else {
                    return;
                };
                let spaces: Vec<(SpaceId, String)> = c
                    .data
                    .spaces
                    .iter()
                    .map(|sp| (sp.id, sp.name.clone()))
                    .collect();
                let mut folders = Vec::new();
                collect_folders(&space.pinned, &mut folders);
                let is_fav = c.data.favorites.iter().any(|f| f.tab_id == tid);
                let items = build_tab_context_menu(
                    tab, is_pinned, is_fav, &folders, space.id, &spaces,
                );
                this.controller
                    .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
            }),
        )
        .on_click(on_ctrl(cx, move |c, cx| c.activate_tab(tid, cx)));
    Some(glide(("rail-tab-glide", key), tile).into_any_element())
}

fn render_rail_pinned_nodes(
    nodes: &[SidebarNode],
    s: &Sb,
    cx: &Context<BrowserWindow>,
    top: bool,
    out: &mut Vec<AnyElement>,
) {
    let (pal, data) = (s.pal, &s.ctrl.data);
    let sid = data.active_space_id;
    let is_open = |tid| is_pinned_tab_open(s.ctrl, &s.visible_ids, tid);
    let folder_drop_bg = hex_rgba(s.theme.accent, 0.18);

    for node in nodes {
        match node {
            SidebarNode::Tab { tab_id } => {
                if let Some(el) = render_rail_tab_tile(s, *tab_id, true, cx) {
                    out.push(el);
                }
            }
            SidebarNode::Folder {
                id,
                name,
                collapsed,
                children,
                ..
            } => {
                let folder_id = *id;
                let collapsed = *collapsed;
                let is_live_folder = data.live_folders.iter().any(|lf| lf.folder_id == folder_id);
                let mut open_ids = Vec::new();
                collect_open_tabs(children, &is_open, &mut open_ids);
                let has_visible_child = open_ids.iter().any(|tid| s.visible_ids.contains(tid));
                // Zendia style: a top-level folder and its tabs are grouped with their own spacing.
                let card = pal.zendia && top;
                let mut in_card = Vec::new();
                let slot = if card { &mut in_card } else { &mut *out };

                let folder_tile = div()
                    .id(("rail-folder", folder_key(folder_id)))
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(34.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(if has_visible_child && collapsed {
                        pal.outline
                    } else {
                        gpui::hsla_to_rgba(transparent_black())
                    })
                    .when(!collapsed && !pal.zendia, |d| d.bg(pal.surface))
                    .hover(move |d| {
                        d.bg(if !collapsed && !pal.zendia {
                            pal.surface_hover
                        } else {
                            pal.row_hover
                        })
                    })
                    .tooltip(pal.tip(name.clone()))
                    .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(folder_drop_bg))
                    .on_drop(on_tab_drop(cx, move |c, tid, cx| {
                        c.move_tab_to_pinned(tid, Some(folder_id), None, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let pos = ev.position;
                            let items = vec![
                                ContextMenuItem::new(
                                    Icon::Pin,
                                    "Pin Active Tab Here",
                                    ContextMenuAction::PinActiveTabToFolder(folder_id),
                                ),
                                ContextMenuItem::new(
                                    if collapsed {
                                        Icon::ChevronRight
                                    } else {
                                        Icon::ChevronDown
                                    },
                                    if collapsed {
                                        "Expand Folder"
                                    } else {
                                        "Collapse Folder"
                                    },
                                    ContextMenuAction::ToggleFolder(sid, folder_id),
                                ),
                                ContextMenuItem::new(
                                    Icon::Close,
                                    "Delete Folder (Keep Tabs)",
                                    ContextMenuAction::DeleteFolder(sid, folder_id),
                                )
                                .with_separator()
                                .destructive(),
                            ];
                            this.controller
                                .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
                        }),
                    )
                    .tactile()
                    .on_click(on_ctrl(cx, move |c, cx| {
                        c.data.toggle_folder(sid, folder_id);
                        c.mark_dirty(cx);
                        cx.notify();
                    }))
                    .child(icon(
                        if is_live_folder {
                            Icon::Rss
                        } else {
                            Icon::Folder
                        },
                        16.0,
                        if (!collapsed || has_visible_child) && !pal.zendia {
                            pal.accent
                        } else {
                            pal.icon
                        },
                    ).id("rail-folder-icon").eased())
                    .when(!collapsed && !pal.zendia, |d| {
                        d.child(arrive(
                            div()
                                .absolute()
                                .bottom(px(3.))
                                .w(px(10.))
                                .h(px(2.))
                                .rounded_full()
                                .bg(pal.accent),
                            "rail-open",
                            arona_motion::Tween::Fade,
                            0.,
                        ))
                    });

                slot.push(
                    glide(
                        ("rail-folder-glide", folder_key(folder_id)),
                        folder_tile,
                    )
                    .into_any_element(),
                );

                if collapsed {
                    for tid in open_ids {
                        if let Some(el) = render_rail_tab_tile(s, tid, true, cx) {
                            slot.push(el);
                        }
                    }
                } else {
                    render_rail_pinned_nodes(children, s, cx, false, slot);
                }
                if card {
                    let body = div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .p(px(3.))
                        .rounded(px(12.))
                        .border_1()
                        .bg(pal.card)
                        .border_color(pal.card_edge)
                        .children(in_card);
                    let body = glide_scope(("rail-card-rows", folder_key(folder_id)), body);
                    out.push(
                        glide(("rail-card", folder_key(folder_id)), div().flex_none().child(body))
                            .into_any_element(),
                    );
                }
            }
        }
    }
}

fn render_rail_tabs(s: &Sb, win: &mut BrowserWindow, cx: &Context<BrowserWindow>) -> AnyElement {
    let (pal, data) = (s.pal, &s.ctrl.data);
    let active_tab_id = data.active_tab_id();
    let pinned: &[SidebarNode] = s.space.map_or(&[], |sp| &sp.pinned);
    let mut pinned_tiles = Vec::new();
    render_rail_pinned_nodes(pinned, s, cx, true, &mut pinned_tiles);

    let today: Vec<TabId> = s
        .space
        .map_or(&[][..], |sp| &sp.today)
        .iter()
        .copied()
        .filter(|id| data.tabs.contains_key(id))
        .collect();

    if win.last_scrolled_tab != active_tab_id {
        win.last_scrolled_tab = active_tab_id;
        if let Some(active) = active_tab_id {
            let sep = usize::from(!pinned_tiles.is_empty() && !today.is_empty());
            if let Some(i) = today.iter().position(|&t| t == active) {
                win.tabs_scroll.scroll_to_item(pinned_tiles.len() + sep + i);
            }
        }
    }

    let today_tiles: Vec<AnyElement> = today
        .iter()
        .filter_map(|&tid| render_rail_tab_tile(s, tid, false, cx))
        .collect();
    let has_both = !pinned_tiles.is_empty() && !today_tiles.is_empty();

    let tabs_scroll = div()
        .id("sb-scroll-tabs")
        .flex()
        .flex_col()
        .items_center()
        .flex_1()
        .w_full()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&win.tabs_scroll)
        .gap(px(4.))
        .children(pinned_tiles)
        .when(has_both, |d| {
            d.child(glide(
                "rail-sep",
                div().flex_none().w(px(14.)).h(px(1.)).my(px(2.)).bg(pal.chip),
            ))
        })
        .children(today_tiles)
        .child(
            div()
                .flex_1()
                .w_full()
                .min_h(px(8.))
                .window_control_area(WindowControlArea::Drag),
        );

    let scope = ("sb-rail-list", data.active_space_id.0.as_u64_pair().0);
    if win.space_switch_seq == 0 {
        return glide_scope(scope, tabs_scroll).into_any_element();
    }
    let dir = f32::from(win.space_switch_dir);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_h_0()
        .overflow_hidden()
        .child(glide_scope(
            scope,
            tabs_scroll.relative().with_animation(
                ("sb-space-fade", win.space_switch_seq),
                tween(arona_motion::Tween::Slide),
                move |el, delta| {
                    let t = delta.clamp(0.0, 1.0);
                    el.opacity(0.25 + 0.75 * t).left(px((1.0 - t) * 56.0 * dir))
                },
            ),
        ))
        .into_any_element()
}

/// Case-insensitive match against a tab's title or URL for the inline sidebar filter.
pub(crate) fn tab_matches_filter(tab: &Tab, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    let ci = |h: &str| {
        let (h, q) = (h.as_bytes(), query_lower.as_bytes());
        h.windows(q.len()).any(|w| w.eq_ignore_ascii_case(q))
    };
    ci(&tab.display_title()) || ci(&tab.url)
}

/// First tab in the active space (Pinned, then Today, then Favorites) matching `query_lower`.
pub(crate) fn first_matching_tab(data: &arona_core::BrowserData, query_lower: &str) -> Option<TabId> {
    if let Some(space) = data.active_space() {
        let mut pinned_ids = Vec::new();
        collect_pinned_ids(&space.pinned, false, &mut pinned_ids);
        for tid in pinned_ids.into_iter().chain(space.today.iter().copied()) {
            if let Some(tab) = data.tabs.get(&tid)
                && tab_matches_filter(tab, query_lower)
            {
                return Some(tid);
            }
        }
    }
    let profile_id = data.active_profile().id;
    for fav in data.favorites.iter().filter(|f| f.profile_id == profile_id) {
        if let Some(tab) = data.tabs.get(&fav.tab_id)
            && tab_matches_filter(tab, query_lower)
        {
            return Some(fav.tab_id);
        }
    }
    None
}

/// Space header, pinned rows, `Clear` divider, New Tab row and Today rows in one scroller.
pub(super) fn render(s: &Sb, win: &mut BrowserWindow, cx: &Context<BrowserWindow>) -> AnyElement {
    if s.rail_mode {
        return render_rail_tabs(s, win, cx);
    }
    let (pal, data) = (s.pal, &s.ctrl.data);
    let active_space_id = data.active_space_id;
    let active_tab_id = data.active_tab_id();
    let pinned: &[SidebarNode] = s.space.map_or(&[], |sp| &sp.pinned);
    let filter_open = s.ctrl.sidebar_filter_open;
    let filter_query = if filter_open {
        win.sidebar_filter_input
            .read(cx)
            .text()
            .trim()
            .to_ascii_lowercase()
    } else {
        String::new()
    };
    let filtering = filter_open && !filter_query.is_empty();
    let today: Vec<TabId> = s
        .space
        .map_or(&[][..], |sp| &sp.today)
        .iter()
        .copied()
        .filter(|id| {
            data.tabs
                .get(id)
                .is_some_and(|t| !filtering || tab_matches_filter(t, &filter_query))
        })
        .collect();

    let can_delete_space = data.spaces.len() > 1;
    let space_rename = SidebarRename::Space(active_space_id);
    // Zendia: no header, except while the space is being renamed (from the footer menu).
    let show_space_header = (!pal.zendia && can_delete_space) || s.ctrl.sidebar_rename == Some(space_rename);
    // Without a header or pinned rows there is nothing to drop a tab on to pin it.
    let show_pin_drop = !show_space_header && pinned.is_empty() && win.dragging_tab_id.is_some();

    // Bring the active row into view when the active tab changes (never on plain re-renders,
    // so manual scrolling is left alone). Child order of `sb-scroll-tabs`: pinned header (or drop row),
    // top-level pinned rows, divider, New Tab row, Today rows.
    if win.last_scrolled_tab != active_tab_id {
        win.last_scrolled_tab = active_tab_id;
        if let Some(active) = active_tab_id {
            let header = usize::from(show_space_header || show_pin_drop);
            let mut rendered_pinned = 0;
            let mut target = None;
            for node in pinned {
                let mut ids = Vec::new();
                collect_pinned_ids(std::slice::from_ref(node), false, &mut ids);
                let rendered = match node {
                    SidebarNode::Tab { tab_id } => data.tabs.contains_key(tab_id),
                    SidebarNode::Folder { .. } => true,
                };
                if rendered && ids.contains(&active) {
                    target = Some(header + rendered_pinned);
                }
                rendered_pinned += usize::from(rendered);
            }
            let target = target.or_else(|| {
                today
                    .iter()
                    .position(|&t| t == active)
                    .map(|i| header + rendered_pinned + 2 + i)
            });
            if let Some(ix) = target {
                win.tabs_scroll.scroll_to_item(ix);
            }
        }
    }

    // Space header (name or rename field, Remove Space, New Folder).
    let space_name = s
        .space
        .map_or_else(|| "Space".to_owned(), |sp| sp.name.clone());
    let show_remove = win.hovered_pinned_hdr || s.touch; // no hover on touch screens
    let pinned_header = div()
        .id("sb-pinned-hdr")
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .h(spx(if pal.zendia { 32. } else { 28. }))
        .pl(px(8.))
        .rounded(px(8.))
        .when(pal.zendia, |d| d.gap(px(8.)).hover(move |s| s.bg(pal.row_hover)))
        .eased()
        .on_hover(hover_flag(cx, |w| &mut w.hovered_pinned_hdr))
        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface_hover))
        .on_drop(on_tab_drop(cx, |c, id, cx| {
            c.move_tab_to_pinned(id, None, None, cx)
        }))
        .on_mouse_down(MouseButton::Right, {
            let space_name = space_name.clone();
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let items =
                    build_space_context_menu(active_space_id, &space_name, can_delete_space);
                this.controller
                    .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
            })
        })
        .child(label_or_rename(
            s,
            win,
            space_rename,
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .map(|d| {
                    if pal.zendia {
                        d.text_color(pal.text).child(SharedString::from(space_name))
                    } else {
                        d.text_size(spx(11.))
                            .text_color(pal.label)
                            .child(SharedString::from(space_name.to_uppercase()))
                    }
                }),
        ))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.))
                .when(can_delete_space, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .child(
                                square_btn("sb-remove-space", 28.0, pal)
                                    .tooltip(pal.tip("Remove Space"))
                                    .child(icon(Icon::Close, 14.0, pal.icon))
                                    // Never clickable while it can't be seen.
                                    .when(show_remove, |d| {
                                        d.on_click(on_ctrl(cx, move |c, cx| {
                                            c.delete_space(active_space_id, cx)
                                        }))
                                    }),
                            )
                            .with_spring(
                                "sb-remove-space-in",
                                crate::theme_util::spring_to(arona_motion::SpringToken::Edge, show_remove),
                                move |el, phase| {
                                    let t = phase.0.clamp(0.0, 1.0);
                                    if !show_remove && t < 0.02 { el.invisible() } else { el.opacity(t) }
                                },
                            ),
                    )
                })
                .child(
                    square_btn("sb-new-folder", 28.0, pal)
                        .tooltip(pal.tip("New Folder"))
                        .child(icon(Icon::Plus, 16.0, pal.icon))
                        .on_click(on_ctrl(cx, |c, cx| {
                            let Some(space) = c.data.active_space() else {
                                return;
                            };
                            let (sid, count) = (space.id, space.pinned.len() + 1);
                            c.data.create_folder(sid, format!("Folder {count}"), None);
                            c.save_now();
                            cx.notify();
                        })),
                ),
        );

    // Hairline divider with inline `Clear`, then the `New Tab` row.
    let divider_clear_row = div()
        .id("sb-today-divider")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(4.))
        // A fixed height in Zendia style: the list must not move when `Clear` appears.
        .map(|d| if pal.zendia { d.h(spx(22.)) } else { d.py(px(4.)) })
        .rounded(px(6.))
        .eased()
        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface_hover))
        .on_drop(on_tab_drop(cx, |c, id, cx| {
            c.move_tab_to_today(id, None, cx)
        }))
        .child(div().flex_1().h(px(1.)).bg(pal.chip))
        // Zendia: only while the pointer is in the sidebar.
        .when(!today.is_empty() && (!pal.zendia || win.sidebar_hovered || s.touch), |d| {
            let clear =
                div()
                    .id("sb-clear-today")
                    .flex()
                    .flex_none()
                    .items_center()
                    .px(px(6.))
                    .h(spx(20.))
                    .rounded(px(6.))
                    .text_size(spx(11.))
                    .text_color(pal.label)
                    .hover(move |s| s.bg(pal.row_hover).text_color(pal.text))
                    .tooltip(pal.tip("Clear All Unpinned Today Tabs"))
                    .tactile()
                    .on_click(on_ctrl(cx, move |c, cx| c.clear_today_tabs(cx)))
                    .child("Clear");
            d.child(arrive(
                div().flex_none().child(clear),
                "sb-clear-in",
                arona_motion::Tween::Fade,
                0.,
            ))
        });

    let new_tab_hint = arona_core::shortcuts::binding_for("command_bar", &data.shortcut_overrides);
    let new_tab_row = div()
        .id("sb-new-tab")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(if pal.zendia { 8. } else { 10. }))
        .w_full()
        .h(px(s.row_h))
        .px(px(8.))
        .rounded(px(8.))
        .hover(move |s| s.bg(pal.row_hover))
        .text_color(pal.icon)
        .tooltip(pal.tip("New Tab (Ctrl+T)"))
        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface_hover))
        .on_drop(on_tab_drop(cx, |c, id, cx| {
            c.move_tab_to_today(id, None, cx)
        }))
        .tactile()
        .on_click(on_ctrl(cx, move |c, cx| c.open_new_tab_page(cx)))
        .child(icon(Icon::Plus, 16.0, pal.icon))
        .child(div().flex_1().min_w_0().truncate().child("New Tab"))
        .when(!s.compact && !pal.zendia && !new_tab_hint.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(spx(11.))
                    .text_color(pal.label)
                    .child(SharedString::from(new_tab_hint.replace('+', " "))),
            )
        });

    let filter_bar =
        div()
            .id("sb-tab-filter")
            .mt(px(-8.)) // cancels the top padding `reveal_host` adds
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(spx(30.))
            .px(px(8.))
            .rounded(px(8.))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.accent)
            .child(icon(Icon::Search, 14.0, pal.accent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(win.sidebar_filter_input.clone()),
            )
            .child(
                square_btn("sb-tab-filter-close", 22.0, pal)
                    .rounded(px(6.))
                    .tooltip(pal.tip("Close Filter (Esc)"))
                    .child(icon(Icon::Close, 13.0, pal.icon))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.sidebar_filter_input
                            .update(cx, |tf, cx| tf.set_text(String::new(), window, cx));
                        this.controller
                            .update(cx, |c, cx| c.close_sidebar_filter(cx));
                    })),
            );
    let filter_bar = reveal_host(
        div().id("sb-tab-filter-host").flex_none(),
        "sb-tab-filter-wrap",
        arona_motion::SpringToken::Reveal,
        filter_open,
        30.0 * ts() + 6.0,
        Some(filter_bar.into_any_element()),
        || {},
    );

    let tabs_scroll = if filtering {
        let mut all_pinned_ids = Vec::new();
        collect_pinned_ids(pinned, false, &mut all_pinned_ids);
        let matching_pinned: Vec<AnyElement> = all_pinned_ids
            .into_iter()
            .filter(|id| {
                data.tabs
                    .get(id)
                    .is_some_and(|t| tab_matches_filter(t, &filter_query))
            })
            .filter_map(|tid| tab_row(s, win, tid, true, cx))
            .collect();
        let matching_today: Vec<AnyElement> = today
            .iter()
            .filter_map(|&tid| tab_row(s, win, tid, false, cx))
            .collect();
        let no_matches = matching_pinned.is_empty() && matching_today.is_empty();
        div()
            .id("sb-scroll-tabs")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&win.tabs_scroll)
            .gap(px(row_gap()))
            .children(matching_pinned)
            .children(matching_today)
            .when(no_matches, |d| {
                d.child(arrive(
                    div()
                        .px(px(8.))
                        .py(px(12.))
                        .text_size(spx(12.))
                        .text_color(pal.label)
                        .child("No matching tabs"),
                    "sb-no-matches",
                    arona_motion::Tween::Enter,
                    0.,
                ))
            })
    } else {
        div()
            .id("sb-scroll-tabs")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&win.tabs_scroll)
            .gap(px(row_gap()))
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                if ev.click_count() == 2 {
                    this.controller.update(cx, |c, cx| {
                        c.open_command_bar(String::new(), CommandBarMode::NewTab, cx);
                    });
                }
            }))
            .when(show_space_header, |d| {
                d.child(glide("sb-hdr-glide", pinned_header))
            })
            .when(show_pin_drop, |d| {
                d.child(
                    div()
                        .id("sb-pin-drop")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .h(px(s.row_h))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(pal.chip)
                        .text_size(spx(12.))
                        .text_color(pal.label)
                        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(pal.surface_hover))
                        .on_drop(on_tab_drop(cx, |c, id, cx| {
                            c.move_tab_to_pinned(id, None, None, cx)
                        }))
                        .child("Drop tab here to pin it"),
                )
            })
            .children(pinned_nodes(pinned, true, s, win, cx))
            .child(glide("sb-divider-glide", divider_clear_row))
            .child(glide("sb-new-tab-glide", new_tab_row))
            .children(
                today
                    .iter()
                    .filter_map(|&tid| tab_row(s, win, tid, false, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(12.))
                    .window_control_area(WindowControlArea::Drag),
            )
    };

    let tabs_body = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(filter_bar)
        .child(glide_scope(
            ("sb-list", active_space_id.0.as_u64_pair().0),
            tabs_scroll,
        ));

    if win.space_switch_seq == 0 {
        return tabs_body.into_any_element();
    }
    let dir = f32::from(win.space_switch_dir);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(tabs_body.relative().with_animation(
            ("sb-space-fade", win.space_switch_seq),
            tween(arona_motion::Tween::Slide),
            move |el, delta| {
                let t = delta.clamp(0.0, 1.0);
                el.opacity(0.25 + 0.75 * t).left(px((1.0 - t) * 56.0 * dir))
            },
        ))
        .into_any_element()
}

/// Whether `tid` is currently open (visible on screen, backed by a live WebView, or audible).
fn is_pinned_tab_open(ctrl: &BrowserController, visible_ids: &[TabId], tid: TabId) -> bool {
    let Some(tab) = ctrl.data.tabs.get(&tid) else {
        return false;
    };
    visible_ids.contains(&tid) || ctrl.engine.has_view(tid) || tab.is_playing_audio
}

/// Collects open pinned tab IDs inside `nodes` (including nested subfolders) in sidebar order.
fn collect_open_tabs(
    nodes: &[SidebarNode],
    is_open: &impl Fn(TabId) -> bool,
    out: &mut Vec<TabId>,
) {
    for node in nodes {
        match node {
            SidebarNode::Tab { tab_id } => {
                if is_open(*tab_id) {
                    out.push(*tab_id);
                }
            }
            SidebarNode::Folder { children, .. } => collect_open_tabs(children, is_open, out),
        }
    }
}

/// Additional height contributed by open tabs kept visible under collapsed descendant folders.
fn collapsed_open_extra_height(
    nodes: &[SidebarNode],
    is_open: &impl Fn(TabId) -> bool,
    row_h: f32,
) -> f32 {
    nodes
        .iter()
        .map(|node| match node {
            SidebarNode::Tab { .. } => 0.0,
            SidebarNode::Folder {
                collapsed: true,
                children,
                ..
            } => {
                let mut open = Vec::new();
                collect_open_tabs(children, is_open, &mut open);
                (open.len() as f32) * (row_h + row_gap())
            }
            SidebarNode::Folder { children, .. } => {
                collapsed_open_extra_height(children, is_open, row_h)
            }
        })
        .sum()
}

/// Pinned tab IDs currently visible in sidebar order (all in expanded folders, open-only in collapsed).
fn collect_visible_pinned_ids(
    nodes: &[SidebarNode],
    is_open: &impl Fn(TabId) -> bool,
    out: &mut Vec<TabId>,
) {
    for node in nodes {
        match node {
            SidebarNode::Tab { tab_id } => out.push(*tab_id),
            SidebarNode::Folder {
                collapsed: true,
                children,
                ..
            } => collect_open_tabs(children, is_open, out),
            SidebarNode::Folder { children, .. } => {
                collect_visible_pinned_ids(children, is_open, out);
            }
        }
    }
}

/// Recursively renders pinned `SidebarNode` trees: folder rows with a rotating chevron and an
/// accordion spring for their children (indented behind a 1px guide line), plus tab rows.
/// Collapsed folders keep any currently open descendant tabs visible while hiding closed ones.
fn pinned_nodes(
    nodes: &[SidebarNode],
    top: bool,
    s: &Sb,
    win: &mut BrowserWindow,
    cx: &Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let (pal, data) = (s.pal, &s.ctrl.data);
    let sid = data.active_space_id;
    let hide_folder_counts = data.hide_folder_counts;
    nodes
        .iter()
        .filter_map(|node| {
            let (folder_id, name, folder_icon, collapsed, children) = match node {
                SidebarNode::Tab { tab_id } => return tab_row(s, win, *tab_id, true, cx),
                SidebarNode::Folder {
                    id,
                    name,
                    icon,
                    collapsed,
                    children,
                } => (id, name, icon, collapsed, children),
            };
            let (folder_id, collapsed) = (*folder_id, *collapsed);
            let child_count = children.len();
            let folder_drop_bg = hex_rgba(s.theme.accent, 0.18);
            let is_live_folder = data.live_folders.iter().any(|lf| lf.folder_id == folder_id);
            let is_settled_collapsed =
                collapsed && win.settled_folders.borrow().contains(&folder_id);
            if !collapsed {
                win.settled_folders.borrow_mut().remove(&folder_id);
            }
            let is_open = |tid| is_pinned_tab_open(s.ctrl, &s.visible_ids, tid);
            let mut open_ids = Vec::new();
            collect_open_tabs(children, &is_open, &mut open_ids);
            let collapsed_h = (open_ids.len() as f32) * (s.row_h + row_gap());
            let (open_h, child_elements, collapsing_extra_elements): (f32, Vec<AnyElement>, Vec<AnyElement>) =
                if is_settled_collapsed {
                    let els = open_ids
                        .into_iter()
                        .filter_map(|tid| tab_row(s, win, tid, true, cx))
                        .collect();
                    (collapsed_h, els, Vec::new())
                } else {
                    let full_h = calculate_nodes_height(children, &data.tabs, s.row_h)
                        + collapsed_open_extra_height(children, &is_open, s.row_h);
                    if collapsed && !open_ids.is_empty() {
                        // Keep open tabs pinned at the top while the remaining children fade out
                        // inside the shrinking container (no instant blank gap or dangling guide).
                        let open_set: std::collections::HashSet<TabId> = open_ids.iter().copied().collect();
                        let open_els = open_ids
                            .into_iter()
                            .filter_map(|tid| tab_row(s, win, tid, true, cx))
                            .collect();
                        let rest_nodes: Vec<SidebarNode> = children
                            .iter()
                            .filter(|n| !matches!(n, SidebarNode::Tab { tab_id: tid } if open_set.contains(tid)))
                            .cloned()
                            .collect();
                        let rest_els = pinned_nodes(&rest_nodes, false, s, win, cx);
                        (full_h, open_els, rest_els)
                    } else {
                        (full_h, pinned_nodes(children, false, s, win, cx), Vec::new())
                    }
                };

            let pin_btn = square_btn(
                ("folder-pin-active", folder_key(folder_id)),
                24.0,
                pal,
            )
            .tooltip(pal.tip("Pin Active Tab Into Folder"))
            .child(icon(Icon::Pin, 14.0, pal.icon))
            .on_click(on_ctrl(cx, move |c, cx| {
                c.data
                    .active_tab_id()
                    .map(|id| c.pin_tab(id, Some(folder_id), cx))
            }));
            let chevron = |glyph, size, color, turn: f32| {
                icon(glyph, size, color).with_spring(
                    ("folder-chev", folder_key(folder_id)),
                    crate::theme_util::spring_to(arona_motion::SpringToken::Reveal, !collapsed),
                    move |el, phase| {
                        let t = phase.0.clamp(0.0, 1.0);
                        el.with_transformation(Transformation::rotate(radians(t * turn)))
                    },
                )
            };
            let folder_header = div()
                .id(("pin-folder", folder_key(folder_id)))
                .relative()
                .overflow_hidden()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(if pal.zendia { 8. } else { 10. }))
                .px(px(8.))
                .h(px(s.row_h))
                .rounded(px(8.))
                .text_color(if collapsed && !pal.zendia { pal.icon } else { pal.text })
                .when(!collapsed || pal.zendia, |d| d.font_weight(FontWeight::SEMIBOLD))
                .hover(move |s| s.bg(pal.row_hover))
                .on_hover(hover_id(cx, folder_id, |w| &mut w.hovered_folder))
                .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(folder_drop_bg))
                .on_drop(on_tab_drop(cx, move |c, id, cx| {
                    c.move_tab_to_pinned(id, Some(folder_id), None, cx)
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let pos = ev.position;
                        let mut items = vec![
                            ContextMenuItem::new(
                                Icon::Pin,
                                "Pin Active Tab Here",
                                ContextMenuAction::PinActiveTabToFolder(folder_id),
                            ),
                            ContextMenuItem::new(
                                if collapsed {
                                    Icon::ChevronRight
                                } else {
                                    Icon::ChevronDown
                                },
                                if collapsed {
                                    "Expand Folder"
                                } else {
                                    "Collapse Folder"
                                },
                                ContextMenuAction::ToggleFolder(sid, folder_id),
                            ),
                            ContextMenuItem::new(
                                Icon::Pencil,
                                "Rename",
                                ContextMenuAction::RenameFolder(sid, folder_id),
                            ),
                            ContextMenuItem::new(
                                Icon::Folder,
                                "New Subfolder",
                                ContextMenuAction::NewSubfolder(sid, folder_id),
                            ),
                        ];
                        if is_live_folder {
                            items.push(
                                ContextMenuItem::new(
                                    Icon::Reload,
                                    "Refresh Live Folder",
                                    ContextMenuAction::RefreshLiveFolder(folder_id),
                                )
                                .with_separator(),
                            );
                            items.push(ContextMenuItem::new(
                                Icon::Close,
                                "Detach Live Feed",
                                ContextMenuAction::RemoveLiveFolderFeed(folder_id),
                            ));
                        } else {
                            items.push(
                                ContextMenuItem::new(
                                    Icon::Rss,
                                    "Make Live Folder...",
                                    ContextMenuAction::OpenLiveFoldersSettings,
                                )
                                .with_separator(),
                            );
                        }
                        items.push(
                            ContextMenuItem::new(
                                Icon::Eye,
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
                                Icon::Close,
                                "Delete Folder (Keep Tabs)",
                                ContextMenuAction::DeleteFolder(sid, folder_id),
                            )
                            .with_separator()
                            .destructive(),
                        );
                        this.controller
                            .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
                    }),
                )
                .tactile()
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.controller.update(cx, |c, cx| {
                        c.data.toggle_folder(sid, folder_id);
                        if ev.click_count() >= 2 {
                            // The second toggle undid the first click's; rename instead.
                            c.start_sidebar_rename(SidebarRename::Folder(sid, folder_id), cx);
                            return;
                        }
                        c.save_now();
                        cx.notify();
                    });
                }))
                .when(!pal.zendia, |d| d.child(chevron(Icon::ChevronRight, 14.0, pal.icon, std::f32::consts::FRAC_PI_2)))
                // A custom folder emoji replaces the folder glyph.
                .map(|d| {
                    if !folder_icon.is_empty() && folder_icon != arona_core::DEFAULT_FOLDER_ICON {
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
                            Icon::Folder,
                            16.0,
                            if pal.zendia {
                                pal.text
                            } else if collapsed {
                                pal.icon
                            } else {
                                pal.accent
                            },
                        ).id("folder-icon").eased())
                    }
                })
                .child(label_or_rename(
                    s,
                    win,
                    SidebarRename::Folder(sid, folder_id),
                    div()
                        .when(!pal.zendia, |d| d.flex_1())
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(name.clone())),
                ))
                // Zendia: the arrow follows the name.
                .when(pal.zendia && s.ctrl.sidebar_rename != Some(SidebarRename::Folder(sid, folder_id)), |d| {
                    d.child(div().flex_none().ml(px(-3.)).child(chevron(
                        Icon::ChevronDown,
                        12.0,
                        pal.label,
                        std::f32::consts::PI,
                    )))
                    .child(div().flex_1())
                })
                .when(is_live_folder, |d| {
                    d.child(arrive(
                        div()
                            .flex_none()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded_full()
                            .bg(hex_rgba(0x10b981, 0.18))
                            .border_1()
                            .border_color(hex_rgba(tok(|t| t.success), 0.45))
                            .text_size(spx(9.))
                            .line_height(spx(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hex_rgba(tok(|t| t.success), 0.98))
                            .child("LIVE"),
                        "folder-live",
                        arona_motion::Tween::Fade,
                        0.,
                    ))
                })
                .when(child_count > 0 && !hide_folder_counts, |d| {
                    d.child(arrive(
                        div()
                            .flex_none()
                            .text_size(spx(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.label)
                            .child(child_count.to_string()),
                        "folder-count",
                        arona_motion::Tween::Fade,
                        0.,
                    ))
                })
                .child(hover_actions(
                    div()
                        .id(("folder-act-wrap", folder_key(folder_id)))
                        .pl(px(14.))
                        .pr(px(4.)),
                    ("folder-act", folder_key(folder_id)),
                    s,
                    0.42,
                    8.0,
                    win.hovered_folder == Some(folder_id),
                    vec![pin_btn.into_any_element()],
                ));

            // Children sit behind a 1px guide line (margin-left 15, padding-left 8), or are only
            // indented in Zendia style.
            let settled_folders = win.settled_folders.clone();
            // The folder glides as a whole; its rows glide in their own scope, so only when they
            // move inside it. A closed folder draws no scope: opening it shows no "new" rows.
            let rows = move |t: f32| {
                glide_scope(
                    ("folder-rows", folder_key(folder_id)),
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(row_gap()))
                        .children(child_elements)
                        .when(!collapsing_extra_elements.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(row_gap()))
                                    .opacity(t)
                                    .children(collapsing_extra_elements),
                            )
                        }),
                )
            };
            let children_box = div()
                .flex()
                .flex_col()
                .flex_none()
                .map(|d| {
                    if pal.zendia {
                        d.ml(px(12.))
                    } else {
                        d.ml(px(15.)).pl(px(8.)).border_l_1().border_color(pal.guide)
                    }
                })
                .with_spring(
                    ("folder-children", folder_key(folder_id)),
                    crate::theme_util::spring_to(arona_motion::SpringToken::Reveal, !collapsed),
                    move |el, phase| {
                        let t = phase.0.clamp(0.0, 1.0);
                        if (collapsed && t <= 0.005) || (open_h <= 0.0 && collapsed_h <= 0.0) {
                            if collapsed {
                                settled_folders.borrow_mut().insert(folder_id);
                            }
                            if collapsed && collapsed_h > 0.0 {
                                el.pt(px(row_gap()))
                                    .h(px(collapsed_h))
                                    .opacity(1.0)
                                    .overflow_hidden()
                                    .child(rows(t))
                            } else {
                                el.h(px(0.)).opacity(0.0).overflow_hidden().invisible()
                            }
                        } else {
                            settled_folders.borrow_mut().remove(&folder_id);
                            if collapsed_h > 0.0 {
                                let h = collapsed_h + (open_h - collapsed_h).max(0.0) * t;
                                // row_gap() is already shown while collapsed, so it stays constant here.
                                el.pt(px(row_gap()))
                                    .h(px(h))
                                    .opacity(1.0)
                                    .overflow_hidden()
                                    .child(rows(t))
                            } else {
                                el.pt(px(row_gap() * t))
                                    .h(px(open_h * t))
                                    .opacity(t)
                                    .overflow_hidden()
                                    .when(t < 0.02, |d| d.invisible())
                                    .child(rows(t))
                            }
                        }
                    },
                );

            Some(
                glide(
                    ("folder-glide", folder_key(folder_id)),
                    div()
                        .id(("pin-folder-wrap", folder_key(folder_id)))
                        .flex()
                        .flex_col()
                        .flex_none()
                        .when(pal.zendia && top, |d| {
                            d.p(px(3.)).rounded(px(12.)).border_1().bg(pal.card).border_color(pal.card_edge)
                        })
                        .child(folder_header)
                        .child(children_box),
                )
                .into_any_element(),
            )
        })
        .collect()
}

/// One pinned or Today tab row; `None` when the tab no longer exists.
fn tab_row(
    s: &Sb,
    win: &mut BrowserWindow,
    tid: TabId,
    is_pinned: bool,
    cx: &Context<BrowserWindow>,
) -> Option<AnyElement> {
    let (tab, favicon, _is_loaded) = s.entry(tid)?;
    let pal = s.pal;
    let key = tab_key(tid);
    let title = tab.display_title();
    let is_visible = s.visible_ids.contains(&tid);
    let is_focused = s.ctrl.data.active_tab_id() == Some(tid);
    let is_selected = win.selected_tabs.contains(&tid);
    let row_tip = {
        let weak = cx.weak_entity();
        let (bg, fg) = pal.tip_rgb;
        text_tooltip_gated(
            super::tab_tooltip_for(s, tab),
            move |cx| {
                weak.upgrade()
                    .is_none_or(|w| w.read(cx).row_actions_hovered != Some(tid))
            },
            bg,
            fg,
        )
    };
    // Tracks the cursor over the row's own buttons so the row tooltip doesn't cover theirs.
    let track_actions_hover = move |this: &mut BrowserWindow,
                                    hovered: &bool,
                                    _: &mut Window,
                                    _: &mut Context<BrowserWindow>| {
        if *hovered {
            this.row_actions_hovered = Some(tid);
        } else if this.row_actions_hovered == Some(tid) {
            this.row_actions_hovered = None;
        }
    };

    let text_alpha = match (is_visible, pal.zendia) {
        (true, _) => 1.0,
        (false, true) => 0.72,
        (false, false) => 0.9,
    };

    // Active row: raised surface + 1px accent border. Split partners on screen get the surface
    // only; a multi-selection is an accent tint (bordered only when it is also the active row).
    let accent_tint = hex_rgba(s.theme.accent, 0.16);
    let ui_style = tok(|t| t.ui_style);
    let (row_bg, row_border, row_hover) = if is_selected {
        (
            Some(accent_tint),
            if is_focused {
                pal.accent
            } else {
                gpui::hsla_to_rgba(transparent_black())
            },
            accent_tint,
        )
    } else if is_focused {
        match ui_style {
            // Arc: bright raised card with a hairline (shadow added on the row below).
            UiStyle::Arc => (Some(hex_rgba(s.theme.text_primary, 0.16)), pal.chip, pal.active_hover),
            UiStyle::Default | UiStyle::Zendia => (Some(pal.active), pal.outline, pal.active_hover),
        }
    } else if is_visible {
        (
            Some(pal.active),
            gpui::hsla_to_rgba(transparent_black()),
            pal.active_hover,
        )
    } else {
        (None, gpui::hsla_to_rgba(transparent_black()), pal.row_hover)
    };

    let row = div()
        .id(("tab-row", key))
        .relative()
        .overflow_hidden()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(if pal.zendia { 8. } else { 10. }))
        .px(px(8.))
        .h(px(s.row_h))
        .rounded(px(tok(|t| t.tab_radius)))
        .border_1()
        .border_color(row_border)
        .when_some(row_bg, |d, bg| d.bg(bg))
        .when(is_focused && !is_selected && ui_style == UiStyle::Arc, |d| {
            d.shadow(vec![
                gpui::BoxShadow::new(px(0.), px(2.), gpui::rgb_to_hsla(gpui::rgba(0x00000040)))
                    .blur_radius(px(6.)),
            ])
        })
        .when(is_focused && !is_selected && pal.zendia, |d| {
            let (color, blur) = if tok(|t| t.light) { (0x28143C16, 8.) } else { (0x00000028, 6.) };
            d.shadow(vec![
                gpui::BoxShadow::new(px(0.), px(1.), gpui::rgb_to_hsla(gpui::rgba(color)))
                    .blur_radius(px(blur)),
            ])
        })
        .hover(move |s| s.bg(row_hover))
        .tactile()
        .tooltip(row_tip)
        .on_hover(hover_id(cx, tid, |w| &mut w.hovered_tab));
    let row_el = tab_drag(row, tid, title.to_owned(), s, cx)
        .drag_over::<DraggedTab>(move |style, _, _, _| {
            style
                .border_t_2()
                .border_color(pal.accent)
                .bg(pal.row_hover)
        })
        .on_drop(on_tab_drop(cx, move |c, id, cx| {
            if is_pinned {
                c.move_tab_to_pinned(id, None, Some(tid), cx);
            } else {
                c.move_tab_to_today(id, Some(tid), cx);
            }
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
                let c = this.controller.read(cx);
                let (Some(space), Some(tab)) = (c.data.active_space(), c.data.tabs.get(&tid))
                else {
                    return;
                };
                let spaces: Vec<(SpaceId, String)> = c
                    .data
                    .spaces
                    .iter()
                    .map(|sp| (sp.id, sp.name.clone()))
                    .collect();
                // Selected rows in sidebar order (pinned, then Today); bulk menu only for 2 or more.
                let mut order = Vec::new();
                if this.selected_tabs.contains(&tid) {
                    collect_pinned_ids(&space.pinned, false, &mut order);
                    order.extend(space.today.iter().copied());
                    order.retain(|id| this.selected_tabs.contains(id));
                }
                let items = if order.len() >= 2 {
                    let all_pinned = order.iter().all(|&id| space.contains_pinned_tab(id));
                    build_bulk_tab_context_menu(order, all_pinned, space.id, &spaces)
                } else {
                    let mut folders = Vec::new();
                    collect_folders(&space.pinned, &mut folders);
                    let is_fav = c.data.favorites.iter().any(|f| f.tab_id == tid);
                    build_tab_context_menu(
                        tab, is_pinned, is_fav, &folders, space.id, &spaces,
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
                        let visible_ids = ctrl.data.visible_tab_ids();
                        let is_open = |id| is_pinned_tab_open(ctrl, &visible_ids, id);
                        collect_visible_pinned_ids(&s.pinned, &is_open, &mut list);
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
                .flex_none()
                .child(render_site_icon(
                    ("tab-row-spin", key),
                    favicon,
                    &tab.url,
                    title,
                    tab.is_loading,
                    16.0,
                    &s.theme,
                )),
        )
        // Left of the title: the split/close buttons appear over the right end on hover.
        .when(s.ctrl.is_popout_tab(tid), |d| {
            d.child(arrive(
                div()
                    .id(("tab-row-popout", key))
                    .flex_none()
                    .px(px(2.))
                    .tooltip(pal.tip("Popped out — click to focus window"))
                    .child(icon(Icon::Pip, 13.0, pal.accent)),
                "tab-row-popout-in",
                arona_motion::Tween::Enter,
                0.,
            ))
        })
        .when(tab.is_playing_audio || tab.is_muted, |d| {
            let muted = tab.is_muted;
            let mute_btn =
                square_btn(("tab-row-mute", key), s.hit(24.0), pal)
                    .on_hover(cx.listener(track_actions_hover))
                    .tooltip(pal.tip(if muted { "Unmute Tab" } else { "Mute Tab" }))
                    .child(icon(
                        if muted {
                            Icon::VolumeOff
                        } else {
                            Icon::VolumeOn
                        },
                        14.0,
                        if muted { pal.dim } else { pal.accent },
                    ))
                    .on_click(on_ctrl(cx, move |c, cx| c.toggle_mute_tab(tid, cx)));
            d.child(arrive(
                div().flex_none().child(mute_btn),
                if muted { "tab-row-muted" } else { "tab-row-audible" },
                arona_motion::Tween::Enter,
                0.,
            ))
        })
        .child(label_or_rename(
            s,
            win,
            SidebarRename::Tab(tid),
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(hex_rgba(s.theme.text_primary, text_alpha))
                .when(is_focused, |d| {
                    d.font_weight(if pal.zendia { FontWeight::MEDIUM } else { FontWeight::SEMIBOLD })
                })
                .child(SharedString::from(title.to_owned())),
        ))
        .child({
            let split_btn = square_btn(("tab-row-split", key), s.hit(24.0), pal)
                .tooltip(pal.tip("Open in Split View"))
                .child(icon(Icon::Split, 14.0, pal.icon))
                .on_click(on_ctrl(cx, move |c, cx| {
                    c.toggle_split_with_tab(Some(tid), cx)
                }));
            let is_popped = s.ctrl.is_popout_tab(tid);
            let show_popout = !arona_core::url_util::is_internal_page_url(&tab.url);
            let close_btn = square_btn(("tab-row-close", key), s.hit(24.0), pal)
                .tooltip(pal.tip(if is_pinned {
                    "Close Tab (Keep Pinned)"
                } else {
                    "Close Tab"
                }))
                .child(icon(Icon::Close, 14.0, pal.icon))
                .on_click(on_ctrl(cx, move |c, cx| c.close_tab(tid, cx)));
            let mut action_btns = vec![split_btn.into_any_element()];
            if show_popout {
                let popout_btn = square_btn(("tab-row-popout-btn", key), s.hit(24.0), pal)
                    .tooltip(pal.tip(if is_popped {
                        "Dock Tab Back to Window"
                    } else {
                        "Pop Out Tab"
                    }))
                    .child(icon(Icon::Pip, 14.0, if is_popped { pal.accent } else { pal.icon }))
                    .on_click(on_ctrl(cx, move |c, cx| c.toggle_popout_tab(tid, cx)));
                action_btns.push(popout_btn.into_any_element());
            }
            action_btns.push(close_btn.into_any_element());
            hover_actions(
                div()
                    .id(("tab-row-actions-wrap", key))
                    .on_hover(cx.listener(track_actions_hover))
                    .gap(px(2.))
                    .pl(px(18.))
                    .pr(px(3.)),
                ("tab-row-actions", key),
                s,
                0.36,
                10.0,
                win.hovered_tab == Some(tid),
                action_btns,
            )
        });

    Some(glide(("tab-glide", key), row_el).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn collapsed_folder_collects_only_open_tabs_including_nested_subfolders() {
        let t_closed_1 = TabId::new();
        let t_open_1 = TabId::new();
        let t_nested_closed = TabId::new();
        let t_nested_open = TabId::new();
        let t_closed_2 = TabId::new();

        let tree = vec![SidebarNode::Folder {
            id: FolderId::new(),
            name: "Work".into(),
            icon: String::new(),
            collapsed: true,
            children: vec![
                SidebarNode::Tab { tab_id: t_closed_1 },
                SidebarNode::Tab { tab_id: t_open_1 },
                SidebarNode::Folder {
                    id: FolderId::new(),
                    name: "Sub".into(),
                    icon: String::new(),
                    collapsed: false,
                    children: vec![
                        SidebarNode::Tab {
                            tab_id: t_nested_closed,
                        },
                        SidebarNode::Tab {
                            tab_id: t_nested_open,
                        },
                    ],
                },
                SidebarNode::Tab { tab_id: t_closed_2 },
            ],
        }];

        let open: HashSet<TabId> = [t_open_1, t_nested_open].into_iter().collect();
        let is_open = |id| open.contains(&id);

        let mut collected = Vec::new();
        collect_open_tabs(&tree, &is_open, &mut collected);
        assert_eq!(collected, vec![t_open_1, t_nested_open]);

        // Visible pinned order includes only the open tabs under the collapsed folder.
        let mut visible = Vec::new();
        collect_visible_pinned_ids(&tree, &is_open, &mut visible);
        assert_eq!(visible, vec![t_open_1, t_nested_open]);

        // Extra height for an expanded parent containing a collapsed subfolder with 2 open tabs.
        assert_eq!(
            collapsed_open_extra_height(&tree, &is_open, 32.0),
            2.0 * (32.0 + row_gap())
        );

        // When no tabs are open, nothing is collected and extra height is 0.
        let none_open = |_: TabId| false;
        let mut empty = Vec::new();
        collect_open_tabs(&tree, &none_open, &mut empty);
        assert!(empty.is_empty());
        assert_eq!(collapsed_open_extra_height(&tree, &none_open, 32.0), 0.0);
    }

    #[test]
    fn sidebar_filter_matches_title_and_url_case_insensitively() {
        let mut data = arona_core::BrowserData::default_workspace();
        let t1 = data.open_tab_in_active_space("https://github.com/Snowbirddd/arona".into(), "Arona Repo".into(), false);
        let t2 = data.open_tab_in_active_space("https://docs.rs/gpui".into(), "GPUI Docs".into(), false);

        assert!(tab_matches_filter(&data.tabs[&t1], "arona"));
        assert!(tab_matches_filter(&data.tabs[&t1], "github.com"));
        assert!(!tab_matches_filter(&data.tabs[&t1], "gpui"));
        assert_eq!(first_matching_tab(&data, "docs.rs"), Some(t2));
        assert_eq!(first_matching_tab(&data, "nonexistent-xyz"), None);
    }
}
