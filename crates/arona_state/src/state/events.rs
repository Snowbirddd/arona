//! Web event handling, context menus, command bar execution, and shortcut dispatch on BrowserController.

use super::*;

impl BrowserController {
    pub fn start_recording_shortcut(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.recording_shortcut = Some(id);
        cx.notify();
    }

    /// Applies a chord captured while recording; rejects conflicts and modifier-less chords.
    pub fn record_shortcut_chord(&mut self, chord: String, cx: &mut Context<Self>) {
        let Some(id) = self.recording_shortcut else {
            return;
        };
        if chord == "Escape" {
            self.recording_shortcut = None;
            cx.notify();
            return;
        }
        if !arona_core::shortcuts::is_bindable(&chord) {
            self.show_toast("Shortcuts need Ctrl or Alt (or a function key)", cx);
            return;
        }
        let taken = arona_core::shortcuts::BINDINGS.iter().find(|(other, _, _)| {
            *other != id
                && arona_core::shortcuts::binding_for(other, &self.data.shortcut_overrides) == chord
        });
        if let Some((_, label, _)) = taken {
            self.show_toast(format!("{chord} is already used by \"{label}\""), cx);
            return;
        }
        self.recording_shortcut = None;
        self.data.shortcut_overrides.insert(id.to_owned(), chord);
        self.apply_shortcut_overrides(cx);
    }

    pub fn reset_shortcut(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        match id {
            Some(id) => {
                self.data.shortcut_overrides.remove(id);
            }
            None => self.data.shortcut_overrides.clear(),
        }
        self.recording_shortcut = None;
        self.apply_shortcut_overrides(cx);
    }

    pub(super) fn apply_shortcut_overrides(&mut self, cx: &mut Context<Self>) {
        arona_core::shortcuts::set_overrides(&self.data.shortcut_overrides);
        if self.global_hotkey.is_some() {
            self.apply_global_hotkey(cx);
        }
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Dismisses any pending CEF page context menu callback so it never hangs.
    pub fn dismiss_pending_page_context_menu(&mut self) {
        if let Some(req_id) = self.pending_page_context_menu_id.take() {
            self.engine.dismiss_page_context_menu(req_id);
        }
    }

    /// Opens a floating right-click context menu outside active GPUI entity/window leases.
    pub fn open_context_menu(
        &mut self,
        anchor_in_window: Point<Pixels>,
        items: Vec<ContextMenuItem>,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_pending_page_context_menu();
        self.open_context_menu_inner(anchor_in_window, false, px(0.), None, items, cx);
    }

    /// Opens a floating GPUI context menu for a webpage right-click reported by CEF.
    pub fn open_page_context_menu(
        &mut self,
        mut info: arona_engine::PageContextMenuInfo,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_pending_page_context_menu();
        if let Some(tab) = self.data.tabs.get(&info.tab_id) {
            info.can_go_back |= tab.can_go_back;
            info.can_go_forward |= tab.can_go_forward;
        }
        let items = crate::context_menu::build_page_context_menu(&info);
        if items.is_empty() {
            self.engine.dismiss_page_context_menu(info.request_id);
            return;
        }
        self.pending_page_context_menu_id = Some(info.request_id);
        let floating = self.floating_window_for(info.tab_id);
        let anchor_px = point(px(info.client_x_px as f32), px(info.client_y_px as f32));
        self.open_context_menu_inner(anchor_px, true, px(0.), floating, items, cx);
    }

    /// `field_h` > 0: the anchor is the top left corner of an input that tall, and the menu opens
    /// under it instead of at the anchor.
    pub(super) fn open_context_menu_inner(
        &mut self,
        anchor_in_window: Point<Pixels>,
        anchor_is_physical_px: bool,
        field_h: Pixels,
        override_window: Option<AnyWindowHandle>,
        items: Vec<ContextMenuItem>,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        self.context_menu_seq = self.context_menu_seq.wrapping_add(1);
        let seq = self.context_menu_seq;
        let existing = self.context_menu_window.take();
        let (display_id, anchor_bounds, display_bounds) = self.cached_anchor_bounds();
        let (menu_w, menu_h) = menu_dimensions(&items);

        if cfg!(target_os = "android") {
            self.dismiss_inline_overlay(cx);
            self.show_inline_overlay(cx, move |ctrl, window, cx| {
                let scale = window.scale_factor();
                let scale = if anchor_is_physical_px && scale.is_finite() && scale > 0.0 {
                    scale
                } else {
                    1.0
                };
                let anchor = point(
                    px(f32::from(anchor_in_window.x) / scale),
                    px(f32::from(anchor_in_window.y) / scale),
                );
                let view = cx.new(|cx| ContextMenuWindow::new(ctrl, items, None, true, window, cx));
                InlineOverlay::ContextMenu {
                    view,
                    anchor,
                    dims: (menu_w, menu_h),
                }
            });
            return;
        }

        cx.spawn(async move |this, cx| {
            let _ = cx.update(|cx| {
                if let Some(handle) = existing {
                    let _ = handle.update(cx, |_, window, _| {
                        window.remove_window();
                    });
                }
                let Some(controller_entity) = this.upgrade() else {
                    return;
                };
                if controller_entity.read(cx).context_menu_seq != seq {
                    return;
                }

                let mut resolved_display_id = display_id;
                let mut resolved_anchor_bounds = anchor_bounds;
                let mut resolved_display_bounds = display_bounds;
                let mut resolved_anchor = anchor_in_window;
                let mut field_h = field_h;

                if anchor_is_physical_px {
                    let target_win = override_window
                        .or_else(|| controller_entity.read(cx).main_window_handle);
                    if let Some(win_handle) = target_win
                        && let Ok((scale, win_bounds, disp)) = win_handle.update(cx, |_, window, cx| {
                            (
                                window.scale_factor(),
                                window.bounds(),
                                window.display(cx).map(|d| (d.id(), d.bounds())),
                            )
                        })
                    {
                        let scale = if scale.is_finite() && scale > 0.0 {
                            scale
                        } else {
                            1.0
                        };
                        resolved_anchor = point(
                            px(f32::from(anchor_in_window.x) / scale),
                            px(f32::from(anchor_in_window.y) / scale),
                        );
                        field_h = field_h / scale;
                        resolved_anchor_bounds = Some(win_bounds);
                        if let Some((did, dbounds)) = disp {
                            resolved_display_id = Some(did);
                            resolved_display_bounds = Some(dbounds);
                        }
                    }
                }

                let bounds = if let Some(parent_bounds) = resolved_anchor_bounds {
                    let offset = px(MENU_OUTER_PAD - 2.0);
                    let x = parent_bounds.origin.x + resolved_anchor.x - offset;
                    let top = parent_bounds.origin.y + resolved_anchor.y;
                    let y = if field_h > px(0.) {
                        crate::context_menu::menu_y_at_field(top, field_h, px(menu_h), resolved_display_bounds)
                    } else {
                        top - offset
                    };
                    clamp_bounds_to_display(
                        Bounds {
                            origin: point(x, y),
                            size: size(px(menu_w), px(menu_h)),
                        },
                        resolved_display_bounds,
                    )
                } else {
                    Bounds::centered(resolved_display_id, size(px(menu_w), px(menu_h)), cx)
                };

                let options = crate::theme_util::popup_window_options(bounds, resolved_display_id);

                let ctrl_for_view = controller_entity.clone();
                let task = cx.open_window(options, move |window, cx| {
                    crate::popup_frame::strip_popup_window_frame(window);
                    cx.new(|cx| {
                        ContextMenuWindow::new(ctrl_for_view.clone(), items, override_window, false, window, cx)
                    })
                });
                crate::popup_frame::when_open(task, cx, move |handle, cx| {
                    let Some(win_handle) = handle else {
                        controller_entity.update(cx, |ctrl, _| {
                            ctrl.dismiss_pending_page_context_menu();
                        });
                        return;
                    };
                    if controller_entity.read(cx).context_menu_seq != seq {
                        let _ = win_handle.update(cx, |_, window, _| window.remove_window());
                        return;
                    }
                    controller_entity.update(cx, |ctrl, _| {
                        ctrl.context_menu_window = Some(win_handle.into());
                    });
                });
            });
        })
        .detach();
    }

    pub fn execute_context_menu_action(
        &mut self,
        action: ContextMenuAction,
        cx: &mut Context<Self>,
    ) {
        if !matches!(action, ContextMenuAction::CefMenuCommand(_, _)) {
            self.dismiss_pending_page_context_menu();
        }
        match action {
            ContextMenuAction::SwitchTab(tid) => self.activate_tab(tid, cx),
            ContextMenuAction::PinTab(tid, fid) => self.pin_tab(tid, fid, cx),
            ContextMenuAction::UnpinTab(tid) => self.unpin_tab(tid, cx),
            ContextMenuAction::ResetPinnedOrigin(tid) => self.reset_pinned_to_origin(tid, cx),
            ContextMenuAction::AddFavorite(tid) => self.promote_to_favorite(tid, cx),
            ContextMenuAction::DemoteFavorite(tid) => self.demote_favorite(tid, cx),
            ContextMenuAction::MoveFavoriteToPinned(tid) => {
                self.data.move_favorite_to_pinned(tid);
                self.mark_dirty(cx);
                cx.notify();
            }
            ContextMenuAction::OpenInSplit(tid) => self.toggle_split_with_tab(Some(tid), cx),
            ContextMenuAction::OpenInPeek(url) => self.open_peek_window(url, PeekMode::Peek, cx),
            ContextMenuAction::ShareUrl(url) => self.share_url(&url, false, cx),
            ContextMenuAction::ShareCleanUrl(url) => self.share_url(&url, true, cx),
            ContextMenuAction::CopyUrl(url) => {
                let (clean, stripped) = arona_core::url_util::strip_tracking_params(&url);
                cx.write_to_clipboard(ClipboardItem::new_string(clean));
                let msg = if stripped {
                    "Copied clean URL"
                } else {
                    "Copied URL to clipboard"
                };
                self.show_toast(msg, cx);
            }
            ContextMenuAction::ReloadTab(tid) => {
                self.tab_init_script_hashes.remove(&tid);
                self.engine.reload(tid);
            }
            ContextMenuAction::ToggleMuteTab(tid) => self.toggle_mute_tab(tid, cx),
            ContextMenuAction::TogglePictureInPicture(tid) => {
                self.toggle_picture_in_picture(tid, cx);
            }
            ContextMenuAction::TogglePopOutTab(tid) => {
                self.toggle_popout_tab(tid, cx);
            }
            ContextMenuAction::CloseTab(tid) => {
                self.tab_init_script_hashes.remove(&tid);
                self.close_tab(tid, cx);
            }
            ContextMenuAction::CloseAndUnpinTab(tid) => {
                match self.data.close_and_unpin_tab(tid) {
                    CloseTabOutcome::ArchivedToday(closed_id) | CloseTabOutcome::Removed(closed_id) => {
                        self.mru_tabs.retain(|&id| id != closed_id);
                        self.clear_tab_runtime_stats(closed_id);
                        self.tab_init_script_hashes.remove(&closed_id);
                        self.engine.close_view(closed_id);
                        self.mark_dirty(cx);
                self.ensure_visible_views_created();
                        self.show_toast("Tab closed (Ctrl+Shift+T to reopen)", cx);
                    }
                    CloseTabOutcome::SwitchedAwayFromPersistent => {
                        self.mru_tabs.retain(|&id| id != tid);
                        self.tab_init_script_hashes.remove(&tid);
                        self.mark_dirty(cx);
                self.ensure_visible_views_created();
                        cx.notify();
                    }
                    CloseTabOutcome::NotFound => {}
                }
            }
            ContextMenuAction::PinActiveTabToFolder(fid) => {
                if let Some(active) = self.data.active_tab_id() {
                    self.pin_tab(active, Some(fid), cx);
                }
            }
            ContextMenuAction::ToggleFolder(sid, fid) => {
                self.data.toggle_folder(sid, fid);
                self.mark_dirty(cx);
                cx.notify();
            }
            ContextMenuAction::ToggleFolderCounts => self.toggle_folder_counts(cx),
            ContextMenuAction::NewSubfolder(sid, parent) => {
                let fid = self.data.create_folder(sid, "New Folder".to_owned(), Some(parent));
                self.mark_dirty(cx);
                self.start_sidebar_rename(SidebarRename::Folder(sid, fid), cx);
            }
            ContextMenuAction::RenameFolder(sid, fid) => {
                self.start_sidebar_rename(SidebarRename::Folder(sid, fid), cx);
            }
            ContextMenuAction::RenameTab(tid) => {
                self.start_sidebar_rename(SidebarRename::Tab(tid), cx);
            }
            ContextMenuAction::DuplicateTab(tid) => {
                if let Some(new_id) = self.data.duplicate_tab(tid) {
                    self.record_mru(new_id);
                    self.mark_dirty(cx);
                self.ensure_visible_views_created();
                    cx.notify();
                }
            }
            ContextMenuAction::CloseOtherTabs(tid) => {
                let ids = self.data.today_tabs_to_close(tid, false);
                for &id in &ids {
                    self.tab_init_script_hashes.remove(&id);
                }
                self.close_tabs_batch(tid, ids, cx);
            }
            ContextMenuAction::CloseTabsBelow(tid) => {
                let ids = self.data.today_tabs_to_close(tid, true);
                for &id in &ids {
                    self.tab_init_script_hashes.remove(&id);
                }
                self.close_tabs_batch(tid, ids, cx);
            }
            ContextMenuAction::CloseTabsAbove(tid) => {
                let ids = self.data.today_tabs_above(tid);
                for &id in &ids {
                    self.tab_init_script_hashes.remove(&id);
                }
                self.close_tabs_batch(tid, ids, cx);
            }
            ContextMenuAction::ReopenClosedTab => self.reopen_last_archived(cx),
            ContextMenuAction::NewFolderWithTabs(ids) => self.new_folder_with_tabs(&ids, cx),
            ContextMenuAction::CloseTabs(ids) => {
                for &id in &ids {
                    self.tab_init_script_hashes.remove(&id);
                }
                self.close_tabs(ids, cx);
            }
            ContextMenuAction::SetTabsPinned(ids, pin) => self.set_tabs_pinned(&ids, pin, cx),
            ContextMenuAction::MoveTabsToSpace(ids, sid) => {
                // Pinned tabs are appended in the target, Today tabs inserted at the top:
                // walk Today tabs in reverse so both keep their order.
                let (pinned, today): (Vec<TabId>, Vec<TabId>) = ids
                    .into_iter()
                    .partition(|&id| self.data.spaces.iter().any(|s| s.contains_pinned_tab(id)));
                for id in pinned.into_iter().chain(today.into_iter().rev()) {
                    self.move_tab_to_space(id, sid, cx);
                }
            }
            ContextMenuAction::RenameSpace(sid) => {
                if self.data.active_space_id != sid {
                    self.switch_space(sid, cx);
                }
                self.start_sidebar_rename(SidebarRename::Space(sid), cx);
            }
            ContextMenuAction::DeleteFolder(sid, fid) => {
                self.data.delete_folder(sid, fid);
                self.mark_dirty(cx);
                self.show_toast("Folder removed (pinned tabs kept)", cx);
            }
            ContextMenuAction::OpenSpaceTheme(sid) => {
                if self.data.active_space_id != sid {
                    self.switch_space(sid, cx);
                }
                self.settings_page_open = false;
                self.downloads_page_open = false;
                self.revealed_password_ids.clear();
                self.active_drawer = Some(DrawerTab::SpaceTheme);
                cx.notify();
            }
            ContextMenuAction::DeleteSpace(sid) => self.delete_space(sid, cx),
            ContextMenuAction::NewFolder(sid) => {
                if self.data.active_space_id != sid {
                    self.switch_space(sid, cx);
                }
                self.new_folder_with_tabs(&[], cx);
            }
            ContextMenuAction::NewSpace => {
                self.execute_action(BrowserAction::NewSpace, cx);
            }
            ContextMenuAction::RemoveTopBarItem(it) => self.set_top_bar_item_visible(it, false, cx),
            ContextMenuAction::ShowTopBarItem(it) => self.set_top_bar_item_visible(it, true, cx),
            ContextMenuAction::ToggleTopBar => self.toggle_top_bar(cx),
            ContextMenuAction::OpenTopBarSettings => {
                self.open_settings_page(Some(SettingsSection::Appearance), cx);
            }
            ContextMenuAction::OpenExtensionPopup(id) => self.open_extension_popup(id, cx),
            ContextMenuAction::OpenExtensionOptions(id) => self.open_extension_options(id, cx),
            ContextMenuAction::OpenExtensionsSettings => {
                self.open_settings_page(Some(SettingsSection::Extensions), cx);
            }
            ContextMenuAction::AutofillEntry(tid, entry_id) => {
                self.autofill_entry_into_tab(tid, entry_id, cx);
            }
            ContextMenuAction::OpenPasswordVault => {
                self.open_settings_page(Some(SettingsSection::Passwords), cx);
            }
            ContextMenuAction::MoveTabToSpace(tid, sid) => self.move_tab_to_space(tid, sid, cx),
            ContextMenuAction::RefreshLiveFolder(fid) => self.refresh_live_folder(fid, cx),
            ContextMenuAction::RemoveLiveFolderFeed(fid) => self.remove_live_folder_feed(fid, cx),
            ContextMenuAction::OpenLiveFoldersSettings => {
                self.open_settings_page(Some(SettingsSection::Profiles), cx);
            }
            ContextMenuAction::PageOpenUrl(_tid, url, activate) => {
                self.open_url_in_new_tab(url, activate, cx);
            }
            ContextMenuAction::PageOpenUrlInSplit(url) => {
                self.open_url_in_split(url, cx);
            }
            ContextMenuAction::PageSaveUrl(tid, url) => {
                self.engine.start_download_url(tid, &url);
            }
            ContextMenuAction::PageSaveImageAsPng(tid, url) => {
                self.engine
                    .fetch_page_image_png(tid, &url, arona_engine::PageImageAction::SaveAsPng);
            }
            ContextMenuAction::PageCopyImage(tid, url) => {
                self.engine
                    .fetch_page_image_png(tid, &url, arona_engine::PageImageAction::CopyToClipboard);
            }
            ContextMenuAction::PageGoBack(tid) => {
                self.go_back(tid, cx);
            }
            ContextMenuAction::PageGoForward(tid) => {
                self.go_forward(tid, cx);
            }
            ContextMenuAction::PageToggleReaderMode => {
                self.toggle_reader_mode(cx);
            }
            ContextMenuAction::PageCaptureScreenshot => {
                self.capture_active_tab_screenshot(cx);
            }
            ContextMenuAction::PageSearchSelection(text) => {
                let url = resolve_input(text.trim(), &self.data.active_profile().search_engine);
                self.open_url_in_new_tab(url, true, cx);
            }
            ContextMenuAction::PageInspectAt(tid, x, y) => {
                self.engine.inspect_element_at(tid, x, y);
            }
            ContextMenuAction::CefMenuCommand(req_id, cmd_id) => {
                if self.pending_page_context_menu_id == Some(req_id) {
                    self.pending_page_context_menu_id = None;
                }
                self.engine.run_page_context_menu_command(req_id, cmd_id);
            }
        }
    }

    /// Opens or focuses the centered floating Command Bar popup window (`Ctrl+T` / `Ctrl+L`).
    pub fn open_command_bar(
        &mut self,
        initial_text: String,
        mode: CommandBarMode,
        cx: &mut Context<Self>,
    ) {
        self.command_bar_seq = self.command_bar_seq.wrapping_add(1);
        let seq = self.command_bar_seq;
        let existing = self.command_bar_window.take();
        let main_h = self.main_window_handle;

        if cfg!(target_os = "android") {
            let was_open = matches!(self.inline_overlay, Some(InlineOverlay::CommandBar(_)));
            self.dismiss_inline_overlay(cx);
            if was_open && mode == CommandBarMode::NewTab && initial_text.is_empty() {
                return;
            }
            // No OS-level blurred snapshot on Android: use the webview's own frame as backdrop.
            let png = self
                .data
                .active_tab_id()
                .and_then(|tid| self.engine.capture_view_png_bytes(tid));
            self.show_inline_overlay(cx, move |ctrl, window, cx| {
                let page_rect = crate::PAGE_AREA.lock().map(|p| p.page_rel_logical);
                let svg = cx.svg_renderer();
                let backdrop = png.and_then(|b| crate::command_bar::decode_backdrop(ImageFormat::Png, b, &svg));
                InlineOverlay::CommandBar(cx.new(|cx| {
                    CommandBarWindow::new(ctrl, initial_text, mode, backdrop, page_rect, None, true, window, cx)
                }))
            });
            return;
        }

        // Close existing command bar if already open so Ctrl+T acts cleanly as toggle.
        if existing.is_some() && mode == CommandBarMode::NewTab && initial_text.is_empty() {
            cx.spawn(async move |_, cx| {
                let _ = cx.update(|cx| {
                    if let Some(bar) = existing.and_then(|h| h.downcast::<CommandBarWindow>()) {
                        let _ = bar.update(cx, |bar, window, cx| bar.close(true, window, cx));
                    }
                    if let Some(main_h) = main_h {
                        let _ = main_h.update(cx, |_, window, _| window.activate());
                    }
                });
            })
            .detach();
            return;
        }

        let (display_id, anchor_bounds, display_bounds) = self.cached_anchor_bounds();

        cx.spawn(async move |this, cx| {
            let _ = cx.update(|cx| {
                if let Some(handle) = existing {
                    let _ = handle.update(cx, |_, window, _| {
                        window.remove_window();
                    });
                }
                let Some(controller_entity) = this.upgrade() else {
                    return;
                };
                if controller_entity.read(cx).command_bar_seq != seq {
                    return;
                }

                // The window covers the whole browser client area so the bar centres on the window,
                // while only the website view (`page_screen_px` / `page_rel_logical`) is blurred.
                let page = *crate::PAGE_AREA.lock();
                let svg = cx.svg_renderer();
                let (backdrop, initial_bgr) = match page
                    .and_then(|p| crate::backdrop::blurred_snapshot_with_state(p.page_screen_px))
                {
                    Some((bmp, bgr)) => (
                        crate::command_bar::decode_backdrop_bmp(bmp, &svg),
                        Some(bgr),
                    ),
                    None => (None, None),
                };
                let bounds = match (page, anchor_bounds, display_bounds) {
                    (Some(p), _, _) => p.window_bounds,
                    (None, Some(parent_bounds), _) => parent_bounds,
                    (None, None, Some(display)) => display,
                    (None, None, None) => Bounds::centered(display_id, size(px(900.), px(640.)), cx),
                };

                let options = crate::theme_util::popup_window_options(bounds, display_id);

                let ctrl_for_view = controller_entity.clone();
                let task = cx.open_window(options, move |window, cx| {
                    crate::popup_frame::strip_popup_window_frame(window);
                    let excluded = crate::popup_frame::exclude_popup_from_capture(window);
                    if let Some(p) = page {
                        crate::popup_frame::place_on_screen(window, p.window_screen_px);
                    }
                    let page_rect = page.map(|p| p.page_rel_logical);
                    let live_area = if excluded {
                        page.zip(initial_bgr).map(|(p, bgr)| (p.page_screen_px, bgr))
                    } else {
                        None
                    };
                    cx.new(|cx| {
                        CommandBarWindow::new(
                            ctrl_for_view.clone(),
                            initial_text,
                            mode,
                            backdrop,
                            page_rect,
                            live_area,
                            false,
                            window,
                            cx,
                        )
                    })
                });
                crate::popup_frame::when_open(task, cx, move |handle, cx| {
                    let Some(win_handle) = handle else {
                        return;
                    };
                    if controller_entity.read(cx).command_bar_seq != seq {
                        let _ = win_handle.update(cx, |_, window, _| window.remove_window());
                        return;
                    }
                    controller_entity.update(cx, |ctrl, _| {
                        ctrl.command_bar_window = Some(win_handle.into());
                    });
                });
            });
        })
        .detach();
    }

    pub fn execute_command(&mut self, kind: CommandKind, split: bool, peek: bool, cx: &mut Context<Self>) {
        match kind {
            CommandKind::SwitchTab(tab_id) => {
                if split {
                    self.toggle_split_with_tab(Some(tab_id), cx);
                } else if peek {
                    if let Some(url) = self.data.tabs.get(&tab_id).map(|t| t.url.clone()) {
                        self.open_peek_window(url, PeekMode::Peek, cx);
                    }
                } else {
                    self.activate_tab(tab_id, cx);
                }
            }
            CommandKind::SwitchSpace(space_id) => self.switch_space(space_id, cx),
            CommandKind::NavigateUrl(url) | CommandKind::SearchWeb(url) | CommandKind::OpenHistory(url) => {
                if peek {
                    self.open_peek_window(url, PeekMode::Peek, cx);
                } else if split {
                    self.open_url_in_split(url, cx);
                } else {
                    self.open_url_in_new_tab(url, true, cx);
                }
            }
            CommandKind::RestoreArchived(archived_id) => {
                self.restore_archived_tab(archived_id, cx);
            }
            CommandKind::Action(action) => self.execute_action(action, cx),
            CommandKind::OpenUrls(urls) => self.open_url_list(urls, cx),
            CommandKind::PinToFolder(space, folder) => self.pin_active_tab_to(space, folder, cx),
        }
    }

    pub fn execute_action(&mut self, action: BrowserAction, cx: &mut Context<Self>) {
        match action {
            BrowserAction::NewWindow => self.open_new_browser_window(cx),
            BrowserAction::NewSpace => {
                let n = self.data.spaces.len() + 1;
                self.create_space(format!("Space {n}"), "◆".to_owned(), cx);
            }
            BrowserAction::NewProfile => {
                let n = self.data.profiles.len() + 1;
                let pid = self.data.create_profile(format!("Profile {n}"), false);
                if let Some(space) = self.data.active_space_mut() {
                    space.profile_id = pid;
                }
                self.mark_dirty(cx);
                self.show_toast(format!("Switched Space to Profile {n}"), cx);
            }
            BrowserAction::ToggleSidebar => self.toggle_sidebar(cx),
            BrowserAction::FilterSidebarTabs => self.toggle_sidebar_filter(cx),
            BrowserAction::MoveTabUp => self.move_active_tab(-1, cx),
            BrowserAction::MoveTabDown => self.move_active_tab(1, cx),
            BrowserAction::JumpToAudioTab => self.jump_to_audio_tab(cx),
            BrowserAction::ToggleTopBar => self.toggle_top_bar(cx),
            BrowserAction::ToggleSingleCollapsed => self.toggle_single_collapsed(cx),
            BrowserAction::ToggleMultipleCollapsed => self.toggle_multiple_collapsed(cx),
            BrowserAction::CycleToolbarLayout => self.cycle_toolbar_layout(cx),
            BrowserAction::ToggleFolderCounts => self.toggle_folder_counts(cx),
            BrowserAction::ToggleSplitView => self.toggle_split_with_tab(None, cx),
            BrowserAction::TogglePopOutTab => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.toggle_popout_tab(tid, cx);
                }
            }
            BrowserAction::SwapSplitPanes => {
                self.data.swap_split_panes();
                self.mark_dirty(cx);
                cx.notify();
            }
            BrowserAction::OpenBoostStudio => self.toggle_drawer(DrawerTab::BoostStudio, cx),
            BrowserAction::OpenAdblockPanel => self.toggle_drawer(DrawerTab::Adblock, cx),
            BrowserAction::OpenSpaceTheme => self.toggle_drawer(DrawerTab::SpaceTheme, cx),
            BrowserAction::ResetAppearance => self.reset_appearance_to_defaults(cx),
            BrowserAction::OpenLibrary => self.toggle_drawer(DrawerTab::Library, cx),
            BrowserAction::OpenDownloads => self.open_downloads_page(cx),
            BrowserAction::OpenEasels => self.open_easels_page(cx),
            BrowserAction::OpenSettings => self.open_settings_page(None, cx),
            BrowserAction::OpenExtensions => {
                self.open_settings_page(Some(SettingsSection::Extensions), cx);
            }
            BrowserAction::OpenPasswords => {
                self.open_settings_page(Some(SettingsSection::Passwords), cx);
            }
            BrowserAction::AutofillPassword => {
                self.trigger_autofill_for_active_tab(cx);
            }
            BrowserAction::ImportBrowserData | BrowserAction::ImportFromZen => {
                self.open_settings_page(Some(SettingsSection::Import), cx);
            }
            BrowserAction::OpenMiniWindow => {
                self.open_peek_window("https://duckduckgo.com".into(), PeekMode::MiniWindow, cx);
            }
            BrowserAction::ClearTodayTabs => self.clear_today_tabs(cx),
            BrowserAction::DuplicateTab => self.duplicate_active_tab(cx),
            BrowserAction::CloseDuplicateTabs => self.close_duplicate_tabs(cx),
            BrowserAction::CopyAllTabUrls => self.copy_all_tab_urls(cx),
            BrowserAction::ReopenClosedTab => self.reopen_last_archived(cx),
            BrowserAction::SaveSessionSnapshot => self.save_session_snapshot(cx),
            BrowserAction::RestoreLastSessionSnapshot => self.restore_last_session_snapshot(cx),
            BrowserAction::CopyCurrentUrl => self.copy_active_url(cx),
            BrowserAction::CopyMarkdownLink => self.copy_active_markdown_link(cx),
            BrowserAction::CaptureScreenshot => self.capture_active_tab_screenshot(cx),
            BrowserAction::ToggleReaderMode => self.toggle_reader_mode(cx),
            BrowserAction::OpenSiteInfo => self.open_site_info_popover(point(px(140.), px(44.)), cx),
            BrowserAction::RecentTabSwitcher => self.open_or_step_tab_switcher(1, cx),
            BrowserAction::ToggleFindInPage => {
                self.find_bar_open = !self.find_bar_open;
                if self.find_bar_open {
                    self.find_focus_pending = true;
                } else if let Some(tid) = self.data.active_tab_id() {
                    self.engine.clear_find(tid);
                }
                cx.notify();
            }
            BrowserAction::TogglePictureInPicture => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.toggle_picture_in_picture(tid, cx);
                }
            }
            BrowserAction::OpenDevTools => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.engine.open_devtools(tid);
                }
            }
            BrowserAction::ToggleAdblockForSite => self.toggle_adblock_for_current_site(cx),
            BrowserAction::ReloadTab => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.tab_init_script_hashes.remove(&tid);
                    self.engine.reload(tid);
                }
            }
            BrowserAction::ToggleMuteTab => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.toggle_mute_tab(tid, cx);
                }
            }
            BrowserAction::ZoomIn => self.adjust_zoom(Some(0.1), cx),
            BrowserAction::ZoomOut => self.adjust_zoom(Some(-0.1), cx),
            BrowserAction::ZoomReset => self.adjust_zoom(None, cx),
            BrowserAction::PrintPage => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.engine.print_page(tid);
                }
            }
            BrowserAction::ToggleFullscreen => self.request_fullscreen(!self.fullscreen, cx),
            BrowserAction::SavePageAs => {
                if let Some(tab) = self.data.active_tab()
                    && arona_core::url_util::is_web_url(&tab.url)
                {
                    // ponytail: tabs use the Alloy runtime, so Chrome's IDC_SAVE_PAGE is unavailable;
                    // this saves the page HTML through the regular download path (Save As dialog).
                    self.engine.start_download_url(tab.id, &tab.url);
                }
            }
            BrowserAction::OpenHistory => self.open_history_page(cx),
            BrowserAction::GeneratePassword => self.generate_password_to_clipboard(cx),
        }
    }

    pub fn handle_shortcut(&mut self, source_tab: Option<TabId>, key: ShortcutKey, cx: &mut Context<Self>) {
        // Route PiP / Pop-out float window Escape locally so pressing Esc inside the page closes it.
        if let Some(tid) = source_tab
            && self.is_pip_tab(tid)
            && key == ShortcutKey::Escape
        {
            self.close_pip(cx);
            return;
        }
        // A popped-out tab is not the active tab, so its logins are asked for by id.
        if let Some(tid) = source_tab
            && self.is_popout_tab(tid)
            && key == ShortcutKey::AutofillPassword
        {
            self.trigger_autofill_for_tab(tid, cx);
            return;
        }
        // Route Peek/Mini Window shortcuts locally when applicable.
        if let Some(tid) = source_tab
            && self.peek_sessions.contains_key(&tid)
        {
            match key {
                ShortcutKey::CloseTab | ShortcutKey::Escape => self.close_peek_session(tid, cx),
                ShortcutKey::ExpandPeek => self.expand_peek_to_tab(tid, false, cx),
                ShortcutKey::Reload => self.engine.reload(tid),
                ShortcutKey::GoBack => self.engine.go_back(tid),
                ShortcutKey::GoForward => self.engine.go_forward(tid),
                ShortcutKey::DevTools => self.engine.open_devtools(tid),
                ShortcutKey::AutofillPassword => self.trigger_autofill_for_tab(tid, cx),
                _ => {}
            }
            return;
        }

        match key {
            ShortcutKey::CommandBar => {
                self.open_command_bar(String::new(), CommandBarMode::NewTab, cx);
            }
            ShortcutKey::EditUrl => {
                let current = self.data.active_tab().map(|t| t.url.clone()).unwrap_or_default();
                self.open_command_bar(current, CommandBarMode::EditCurrentUrl, cx);
            }
            ShortcutKey::ToggleSidebar => self.toggle_sidebar(cx),
            ShortcutKey::FilterSidebarTabs => self.toggle_sidebar_filter(cx),
            ShortcutKey::MoveTabUp => self.move_active_tab(-1, cx),
            ShortcutKey::MoveTabDown => self.move_active_tab(1, cx),
            ShortcutKey::JumpToAudioTab => self.jump_to_audio_tab(cx),
            ShortcutKey::ToggleTopBar => self.toggle_top_bar(cx),
            ShortcutKey::ToggleSingleCollapsed => self.toggle_single_collapsed(cx),
            ShortcutKey::ToggleMultipleCollapsed => self.toggle_multiple_collapsed(cx),
            ShortcutKey::CycleToolbarLayout => self.cycle_toolbar_layout(cx),
            ShortcutKey::NewWindow => self.open_new_browser_window(cx),
            ShortcutKey::CloseTab => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.tab_init_script_hashes.remove(&tid);
                    self.close_tab(tid, cx);
                }
            }
            ShortcutKey::DuplicateTab => self.duplicate_active_tab(cx),
            ShortcutKey::ReopenClosedTab => self.reopen_last_archived(cx),
            ShortcutKey::CopyUrl => self.copy_active_url(cx),
            ShortcutKey::FindInPage => self.execute_action(BrowserAction::ToggleFindInPage, cx),
            ShortcutKey::CaptureScreenshot => self.capture_active_tab_screenshot(cx),
            ShortcutKey::ToggleSplitView => self.toggle_split_with_tab(None, cx),
            ShortcutKey::OpenMiniWindow => self.execute_action(BrowserAction::OpenMiniWindow, cx),
            ShortcutKey::ExpandPeek => {
                if let Some(tid) = self.inline_peek.as_ref().map(|p| p.tab_id) {
                    self.expand_peek_to_tab(tid, false, cx);
                }
            }
            ShortcutKey::ToggleBoostStudio => self.toggle_drawer(DrawerTab::BoostStudio, cx),
            ShortcutKey::ToggleReaderMode => self.toggle_reader_mode(cx),
            ShortcutKey::OpenDownloads => self.toggle_downloads_page(cx),
            ShortcutKey::OpenSettings => self.toggle_settings_page(None, cx),
            ShortcutKey::TogglePictureInPicture => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.toggle_picture_in_picture(tid, cx);
                }
            }
            ShortcutKey::Reload => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.tab_init_script_hashes.remove(&tid);
                    self.engine.reload(tid);
                }
            }
            ShortcutKey::DevTools => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.engine.open_devtools(tid);
                }
            }
            ShortcutKey::GoBack => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.go_back(tid, cx);
                }
            }
            ShortcutKey::GoForward => {
                if let Some(tid) = self.data.active_tab_id() {
                    self.go_forward(tid, cx);
                }
            }
            ShortcutKey::PrevSpace => self.cycle_space(-1, cx),
            ShortcutKey::NextSpace => self.cycle_space(1, cx),
            ShortcutKey::SwitchFavorite(idx) => {
                let pid = self.data.active_profile().id;
                let favs: Vec<TabId> = self
                    .data
                    .favorites
                    .iter()
                    .filter(|f| f.profile_id == pid)
                    .map(|f| f.tab_id)
                    .collect();
                if let Some(&tid) = favs.get(idx as usize) {
                    self.activate_tab(tid, cx);
                }
            }
            ShortcutKey::PrevTab => self.open_or_step_tab_switcher(-1, cx),
            ShortcutKey::NextTab => self.open_or_step_tab_switcher(1, cx),
            ShortcutKey::ZoomIn => self.adjust_zoom(Some(0.1), cx),
            ShortcutKey::ZoomOut => self.adjust_zoom(Some(-0.1), cx),
            ShortcutKey::ZoomReset => self.adjust_zoom(None, cx),
            ShortcutKey::AutofillPassword => self.trigger_autofill_for_active_tab(cx),
            ShortcutKey::Print => self.execute_action(BrowserAction::PrintPage, cx),
            ShortcutKey::ToggleFullscreen => self.execute_action(BrowserAction::ToggleFullscreen, cx),
            ShortcutKey::OpenHistory => self.open_history_page(cx),
            ShortcutKey::ResetAppearance => self.reset_appearance_to_defaults(cx),
            ShortcutKey::Escape => {
                if let Some(peek_tid) = self.inline_peek.as_ref().map(|p| p.tab_id) {
                    self.close_peek_session(peek_tid, cx);
                } else if self.fullscreen {
                    self.request_fullscreen(false, cx);
                } else if self.sidebar_filter_open {
                    self.close_sidebar_filter(cx);
                } else if self.find_bar_open {
                    self.find_bar_open = false;
                    if let Some(tid) = self.data.active_tab_id() {
                        self.engine.clear_find(tid);
                    }
                    cx.notify();
                } else if self.settings_page_open {
                    self.close_settings_page(cx);
                } else if self.downloads_page_open {
                    self.close_downloads_page(cx);
                } else if self.active_drawer.is_some() {
                    self.active_drawer = None;
                    cx.notify();
                } else if self.pending_password_save.take().is_some() {
                    cx.notify();
                }
            }
        }
    }

    pub fn reset_appearance_to_defaults(&mut self, cx: &mut Context<Self>) {
        arona_core::appearance::reset_all(&mut self.data);
        self.mark_dirty(cx);
        self.show_toast("Appearance reset to defaults", cx);
        cx.notify();
    }

    pub fn handle_web_event(&mut self, event: WebEvent, cx: &mut Context<Self>) {
        match event {
            WebEvent::EnvironmentReady => {
                self.environment_ready = true;
                // Re-hydrate persisted extensions for every non-incognito profile so Chrome
                // Web Store / unpacked installs survive browser restarts reliably.
                let profiles: Vec<(ProfileId, String)> = self
                    .data
                    .profiles
                    .iter()
                    .filter(|p| !p.incognito)
                    .map(|p| (p.id, p.webview_profile.clone()))
                    .collect();
                for (pid, wv_profile) in profiles {
                    let persisted: Vec<(String, String, bool)> = self
                        .data
                        .extensions
                        .iter()
                        .filter(|e| e.profile_id == pid && !e.folder_path.is_empty())
                        .map(|e| (e.runtime_id.clone(), e.folder_path.clone(), e.enabled))
                        .collect();
                    for (rt_id, folder, enabled) in persisted {
                        if Path::new(&folder).join("manifest.json").is_file() {
                            self.engine.add_extension(&wv_profile, &folder);
                            if !enabled {
                                self.engine.set_extension_enabled(&wv_profile, &rt_id, false);
                            }
                        }
                    }
                    self.engine.list_extensions(&wv_profile);
                }
                self.ensure_visible_views_created();
                self.wait_for_startup_adblock(cx);
                cx.notify();
            }
            WebEvent::EnvironmentError(err) => {
                self.environment_error = Some(err.clone());
                tracing::error!("{err}");
                cx.notify();
            }
            WebEvent::StatusMessage { tab_id, text } => {
                if self.data.active_tab_id() == Some(tab_id) {
                    let trimmed = text.trim();
                    let next = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                    if self.hover_link_url != next {
                        self.hover_link_url = next;
                        cx.notify();
                    }
                }
            }
            WebEvent::ViewReady { tab_id } => {
                self.tab_init_script_hashes.remove(&tab_id);
                cx.notify();
            }
            WebEvent::ViewFocused { tab_id } => {
                self.record_mru(tab_id);
                if let Some(space) = self.data.active_space_mut()
                    && let Some(split) = &mut space.split
                    && let Some(idx) = split.panes.iter().position(|&id| id == tab_id)
                {
                    split.focused_pane = idx;
                    space.active_tab = Some(tab_id);
                    self.mark_dirty(cx);
                    cx.notify();
                }
            }
            WebEvent::NavigationStarting { tab_id, url } => {
                if self.data.active_tab_id() == Some(tab_id) {
                    self.hover_link_url = None;
                }
                self.tab_blocked_counts.remove(&tab_id);
                if let Some(peek) = self.peek_sessions.get_mut(&tab_id) {
                    peek.url = url;
                    peek.is_loading = true;
                } else if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
                    tab.url = url;
                    tab.is_loading = true;
                    tab.is_playing_audio = false;
                    tab.media_title = None;
                    self.sync_site_zoom(tab_id);
                }
                cx.notify();
            }
            WebEvent::NavigationCompleted { tab_id, success } => {
                self.last_adblock_notify = None;
                if let Some(peek) = self.peek_sessions.get_mut(&tab_id) {
                    peek.is_loading = false;
                } else if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
                    tab.is_loading = false;
                    let u = tab.url.clone();
                    let t = tab.title.clone();
                    self.data.record_history(&u, &t);
                    self.mark_dirty(cx);
                }
                if success {
                    self.push_autofill_candidates(tab_id);
                    if let Some(pct) = self.data.tabs.get(&tab_id).and_then(|t| t.volume_pct)
                        && pct < 100
                    {
                        self.apply_tab_volume_script(tab_id, pct);
                    }
                }
                cx.notify();
            }
            WebEvent::UrlChanged { tab_id, url } => {
                if let Some(peek) = self.peek_sessions.get_mut(&tab_id) {
                    peek.url = url.clone();
                    // Page scripts only run on the host they were built for.
                    let init = self.build_init_script_for_url(&url);
                    self.engine.update_init_script(tab_id, &init);
                } else if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
                    let url_changed = tab.url != url;
                    tab.url = url.clone();
                    let reapply_vol = tab.volume_pct.filter(|&p| p < 100);
                    self.sync_site_zoom(tab_id);
                    let script_key = self.init_script_source_key(&url);
                    if self.tab_init_script_hashes.get(&tab_id).copied() != Some(script_key) {
                        let full_init = self.build_init_script_for_url(&url);
                        self.engine.update_init_script(tab_id, &full_init);
                        self.tab_init_script_hashes.insert(tab_id, script_key);
                    }
                    if self.tab_init_script_hashes.len() > self.data.tabs.len().saturating_add(32) {
                        self.tab_init_script_hashes
                            .retain(|id, _| self.data.tabs.contains_key(id));
                    }
                    if url_changed {
                        if self.external_app_declined == Some(tab_id) {
                            self.external_app_declined = None;
                        }
                        self.mark_dirty(cx);
                    }
                    if let Some(pct) = reapply_vol {
                        self.apply_tab_volume_script(tab_id, pct);
                    }
                }
                self.push_autofill_candidates(tab_id);
                cx.notify();
            }
            WebEvent::FullscreenModeChanged { tab_id, fullscreen } => {
                if self.data.active_tab_id() == Some(tab_id) && fullscreen != self.fullscreen {
                    self.fullscreen_request = Some(fullscreen);
                    cx.notify();
                }
            }
            WebEvent::TitleChanged { tab_id, title } => {
                if let Some(peek) = self.peek_sessions.get_mut(&tab_id) {
                    peek.title = title;
                } else if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
                    if tab.title != title {
                        tab.title = title.clone();
                        tab.update_current_nav_title(&title);
                        let u = tab.url.clone();
                        self.data.update_history_title(&u, &title);
                        self.mark_dirty(cx);
                    }
                }
                cx.notify();
            }
            WebEvent::FaviconChanged {
                tab_id,
                favicon_url,
                png_bytes,
            } => {
                let mut changed = false;
                if let Some(tab) = self.data.tabs.get_mut(&tab_id)
                    && !favicon_url.is_empty()
                {
                    tab.favicon_url = Some(favicon_url);
                    self.mark_dirty(cx);
                    changed = true;
                }
                let tab_url = self
                    .data
                    .tabs
                    .get(&tab_id)
                    .map(|t| t.url.clone())
                    .or_else(|| self.peek_sessions.get(&tab_id).map(|p| p.url.clone()));
                if let Some(bytes) = png_bytes
                    && bytes.len() >= 8
                    && &bytes[..8] == b"\x89PNG\r\n\x1a\n"
                    && let Some(url) = tab_url
                    && let Some(host) = store::normalize_favicon_host(&url)
                {
                    let cache_dir = self.favicon_cache_dir.clone();
                    let path = store::favicon_cache_path(&cache_dir, &host);
                    let bytes_for_disk = bytes.clone();
                    cx.background_executor()
                        .spawn(async move {
                            if !path.exists() {
                                let _ = std::fs::create_dir_all(&cache_dir);
                                let _ = std::fs::write(&path, &bytes_for_disk);
                            }
                        })
                        .detach();
                    self.favicons
                        .insert(host, Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            }
            WebEvent::PageImageFetched {
                tab_id,
                url,
                action,
                png_bytes,
            } => match png_bytes {
                None => self.show_toast("Could not load image", cx),
                Some(bytes) => match action {
                    arona_engine::PageImageAction::CopyToClipboard => {
                        self.copy_png_bytes_to_clipboard(bytes, cx);
                    }
                    arona_engine::PageImageAction::SaveAsPng => {
                        let mut dl_dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
                        if self.data.downloads_by_host {
                            let page_url =
                                self.data.tabs.get(&tab_id).map(|t| t.url.as_str()).unwrap_or("");
                            if let Some(folder) = arona_core::download_host_folder(page_url, &url) {
                                dl_dir = dl_dir.join(folder);
                            }
                        }
                        let _ = std::fs::create_dir_all(&dl_dir);
                        let filename = arona_core::png_filename_from_url(&url);
                        let dest = arona_core::unique_download_path(&dl_dir, &filename);
                        if std::fs::write(&dest, &bytes).is_err() {
                            self.show_toast("Could not save PNG", cx);
                        } else {
                            let final_name = dest
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(&filename)
                                .to_owned();
                            let dest_str = dest.to_string_lossy().into_owned();
                            let len = bytes.len() as u64;
                            self.data.downloads.push(DownloadEntry {
                                id: Uuid::new_v4(),
                                filename: final_name.clone(),
                                url,
                                started_at: Utc::now(),
                                save_path: dest_str,
                                received_bytes: len,
                                total_bytes: len,
                                status: DownloadStatus::Completed,
                                speed_bps: 0,
                                cef_download_id: None,
                                paused: false,
                            });
                            let at = Instant::now();
                            self.download_done = Some(at);
                            cx.spawn(async move |this, cx| {
                                cx.background_executor()
                                    .timer(arona_motion::timing::DONE_TICK)
                                    .await;
                                let _ = this.update(cx, |this, cx| {
                                    if this.download_done == Some(at) {
                                        this.download_done = None;
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                            self.mark_dirty(cx);
                            self.show_toast(format!("Saved PNG: {final_name}"), cx);
                            cx.notify();
                        }
                    }
                },
            },
            WebEvent::HistoryChanged {
                tab_id,
                can_go_back,
                can_go_forward,
            } => {
                if let Some(peek) = self.peek_sessions.get_mut(&tab_id) {
                    peek.can_go_back = can_go_back;
                    peek.can_go_forward = can_go_forward;
                } else if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
                    if tab.nav_history.is_empty() && tab.pending_history_jump.is_none() {
                        tab.can_go_back = can_go_back;
                        tab.can_go_forward = can_go_forward;
                    } else {
                        tab.sync_nav_flags();
                    }
                }
                cx.notify();
            }
            WebEvent::SessionHistoryUpdated {
                tab_id,
                entries,
                current_index,
            } => {
                if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
                    tab.apply_live_history(entries, current_index);
                    self.mark_dirty(cx);
                    cx.notify();
                }
            }
            WebEvent::MediaState {
                tab_id,
                title,
                playing,
            } => {
                if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
                    tab.is_playing_audio = playing;
                    tab.media_title = Some(title);
                    cx.notify();
                }
            }
            WebEvent::AutofillProbe { tab_id } => {
                self.push_autofill_candidates(tab_id);
            }
            WebEvent::AutofillRequested { tab_id, entry_id, field } => {
                self.handle_autofill_request(tab_id, &entry_id, field, cx);
            }
            WebEvent::AutofillResult {
                filled_username,
                filled_password,
                ..
            } => {
                if !filled_username && !filled_password {
                    self.show_toast("No login input field detected on page", cx);
                }
            }
            WebEvent::LoginSubmitted {
                tab_id,
                username,
                password,
            } => {
                if !self.data.active_profile().incognito
                    && !password.is_empty()
                    && let Some(url) = self.tab_url_for(tab_id)
                    && (url.starts_with("http://") || url.starts_with("https://"))
                    && !self
                        .password_vault
                        .has_exact_credential(&url, &username, &password)
                {
                    let is_update = !username.trim().is_empty()
                        && self.password_vault.has_username_for_url(&url, &username);
                    let host = display_host(&url);
                    self.pending_password_save = Some(PendingPasswordSave {
                        tab_id,
                        url,
                        host,
                        username,
                        password,
                        is_update,
                    });
                    cx.notify();
                }
            }
            WebEvent::ExternalAppRequested {
                tab_id,
                url,
                host,
                user_gesture,
            } => self.request_external_app(tab_id, &url, host, user_gesture, cx),
            WebEvent::PageBlocked { tab_id, url } => self.request_blocked_page(tab_id, url, cx),
            WebEvent::NewWindowRequested {
                tab_id,
                url,
                activate,
            } => {
                let opener = self.tab_url_for(tab_id).unwrap_or_default();
                if is_web_openable_url(&url, &opener) {
                    if self.data.auto_peek_enabled
                        && activate
                        && self.inline_peek.is_none()
                        && self.data.is_tab_visible(tab_id)
                        && arona_core::url_util::should_auto_peek_link(&opener, &url)
                    {
                        self.open_peek_window(url, PeekMode::Peek, cx);
                    } else {
                        self.open_url_in_new_tab(url, activate, cx);
                    }
                } else {
                    tracing::warn!(?tab_id, "blocked page-initiated open of non-web URL");
                }
            }
            WebEvent::PageContextMenuRequested(info) => {
                self.open_page_context_menu(info, cx);
            }
            WebEvent::PeekRequested { tab_id, url, auto } => {
                // Page-posted: only web URLs, not blocked by popup blocker, only from a visible tab, one Peek at a time.
                let source_url = self.tab_url_for(tab_id).unwrap_or_default();
                let page_host = extract_host(&source_url).unwrap_or_default();
                let blocked = self.data.adblock_extra.block_popups
                    && self
                        .adblock
                        .read()
                        .should_block_popup(&url, &page_host, true, false);
                let is_inline_peek_tab = self.inline_peek.as_ref().is_some_and(|p| p.tab_id == tab_id);
                let can_peek = !blocked
                    && self.data.is_tab_visible(tab_id)
                    && self.inline_peek.is_none();
                if !auto {
                    if is_http_url(&url) && can_peek {
                        self.open_peek_window(url, PeekMode::Peek, cx);
                    }
                } else if !is_inline_peek_tab
                    && can_peek
                    && arona_core::url_util::should_auto_peek_link(&source_url, &url)
                {
                    self.open_peek_window(url, PeekMode::Peek, cx);
                } else if !blocked && is_web_openable_url(&url, &source_url) {
                    // Auto-peek declined: the page JS swallowed the click, so navigate normally.
                    self.engine.navigate(tab_id, &url);
                }
            }
            WebEvent::SetupFinished { tab_id, choices } => {
                self.finish_first_run_setup(tab_id, choices, cx);
            }
            WebEvent::ElementZapped {
                tab_id,
                selector,
                nonce,
            } => {
                // Only while the user has the Zapper on for this tab, with its session token, and
                // only a plain selector (it is joined into a persisted CSS rule).
                let armed = self.zap_mode_active
                    && self
                        .zap_armed
                        .as_ref()
                        .is_some_and(|(t, n)| *t == tab_id && !nonce.is_empty() && *n == nonce);
                if armed
                    && let Some(selector) = arona_core::boosts::validate_zap_selector(&selector)
                    && let Some(host) = self
                    .data
                    .tabs
                    .get(&tab_id)
                    .and_then(|t| extract_host(&t.url))
                {
                    self.data.add_zapped_selector(&host, selector.clone());
                    self.tab_init_script_hashes.remove(&tab_id);
                    self.apply_boost_live_to_active_tab();
                    self.mark_dirty(cx);
                    self.show_toast(format!("Zapped {selector}"), cx);
                }
            }
            WebEvent::ZapModeExited { .. } => {
                self.zap_mode_active = false;
                self.zap_armed = None;
                cx.notify();
            }
            WebEvent::AdBlocked { tab_id, url, host } => {
                *self.tab_blocked_counts.entry(tab_id).or_insert(0) += 1;
                let (decision, rule) =
                    self.adblock
                        .read()
                        .check_network_with_rule(&url, &host, RequestKind::Unknown);
                let action = match decision {
                    arona_core::adblock::NetworkDecision::Redirect(_) => AdblockLogAction::Redirected,
                    arona_core::adblock::NetworkDecision::RewriteUrl(_) => AdblockLogAction::Rewritten,
                    arona_core::adblock::NetworkDecision::Block
                    | arona_core::adblock::NetworkDecision::Allow => AdblockLogAction::Blocked,
                };
                while self.adblock_log.len() >= ADBLOCK_LOG_CAP {
                    self.adblock_log.pop_back();
                }
                let timestamp_ms = Utc::now().timestamp_millis().max(0) as u64;
                self.adblock_log.push_front(AdblockLogEntry {
                    url: url.clone(),
                    source_host: host.clone(),
                    kind: RequestKind::Unknown,
                    action,
                    rule,
                    timestamp_ms,
                });
                if self.recent_blocked.len() >= 48 {
                    self.recent_blocked.pop_back();
                }
                let blocked_host = extract_host(&url).unwrap_or(url);
                self.recent_blocked.push_front((blocked_host, host));
                let shield_popover_open = if let Some(handle) = self.site_info_window {
                    let handle_any: AnyWindowHandle = handle.into();
                    if cx.windows().contains(&handle_any) {
                        true
                    } else {
                        self.site_info_window = None;
                        false
                    }
                } else {
                    false
                };
                let adblock_ui_open = (self.settings_page_open
                    && self.settings_section == SettingsSection::Adblock)
                    || (!self.settings_page_open
                        && !self.downloads_page_open
                        && self.active_drawer == Some(DrawerTab::Adblock))
                    || shield_popover_open;
                let throttle_elapsed = self
                    .last_adblock_notify
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(500));
                if adblock_ui_open || throttle_elapsed {
                    self.last_adblock_notify = Some(Instant::now());
                    cx.notify();
                }
            }
            WebEvent::AdblockFilterPicked { tab_id, rule, nonce } => {
                // Only the picker the user launched (matching tab + one-shot token) may add a
                // rule, and only a host-scoped cosmetic one: page JS can reach this bridge too.
                let armed = self
                    .picker_armed
                    .as_ref()
                    .is_some_and(|(t, n)| *t == tab_id && !nonce.is_empty() && *n == nonce);
                if armed {
                    self.picker_armed = None;
                    let host = self
                        .tab_url_for(tab_id)
                        .and_then(|u| arona_core::url_util::extract_host(&u))
                        .unwrap_or_default();
                    match arona_core::boosts::validate_picked_rule(&rule, &host) {
                        Some(rule) => {
                            self.add_adblock_rule(rule.clone(), cx);
                            self.show_toast(format!("Filter added: {rule}"), cx);
                        }
                        None => self.show_toast("Picked rule rejected", cx),
                    }
                }
            }
            WebEvent::DownloadStarted {
                cef_id,
                filename,
                url,
                save_path,
                ..
            } => {
                if let Some(cid) = cef_id
                    && let Some(existing) = self
                        .data
                        .downloads
                        .iter_mut()
                        .rev()
                        .find(|d| d.cef_download_id == Some(cid))
                {
                    if !filename.is_empty() {
                        existing.filename = filename.clone();
                    }
                    if !url.is_empty() {
                        existing.url = url;
                    }
                    if !save_path.is_empty() {
                        existing.save_path = save_path;
                    }
                } else {
                    self.data.downloads.push(DownloadEntry {
                        id: Uuid::new_v4(),
                        filename: filename.clone(),
                        url,
                        started_at: Utc::now(),
                        save_path,
                        received_bytes: 0,
                        total_bytes: 0,
                        status: DownloadStatus::InProgress,
                        speed_bps: 0,
                        cef_download_id: cef_id,
                        paused: false,
                    });
                }
                self.mark_dirty(cx);
                self.show_toast(format!("Downloading {filename}"), cx);
            }
            WebEvent::DownloadUpdated {
                cef_id,
                filename,
                url,
                save_path,
                received_bytes,
                total_bytes,
                speed_bps,
                is_in_progress,
                is_complete,
                is_canceled,
                is_interrupted,
                is_paused,
            } => {
                let next_status = if is_complete {
                    DownloadStatus::Completed
                } else if is_canceled {
                    DownloadStatus::Canceled
                } else if is_interrupted {
                    DownloadStatus::Interrupted
                } else if is_in_progress {
                    DownloadStatus::InProgress
                } else {
                    DownloadStatus::Completed
                };
                // If the user canceled the Save-As dialog before any bytes downloaded, drop the entry cleanly.
                if next_status == DownloadStatus::Canceled && received_bytes == 0 {
                    self.data
                        .downloads
                        .retain(|d| d.cef_download_id != Some(cef_id));
                    self.mark_dirty(cx);
                    cx.notify();
                    return;
                }
                let mut completed_name: Option<(bool, String)> = None;
                let mut matched_id: Option<Uuid> = None;
                if let Some(entry) = self
                    .data
                    .downloads
                    .iter_mut()
                    .rev()
                    .find(|d| d.cef_download_id == Some(cef_id))
                {
                    matched_id = Some(entry.id);
                    let was_in_progress = entry.status == DownloadStatus::InProgress;
                    if !filename.is_empty() {
                        entry.filename = filename.clone();
                    }
                    if !save_path.is_empty() {
                        entry.save_path = save_path;
                    }
                    entry.received_bytes = received_bytes;
                    if total_bytes > 0 {
                        entry.total_bytes = total_bytes;
                    }
                    entry.speed_bps = if next_status == DownloadStatus::InProgress {
                        speed_bps
                    } else {
                        0
                    };
                    entry.status = next_status;
                    entry.paused = is_paused && next_status == DownloadStatus::InProgress;
                    if next_status != DownloadStatus::InProgress {
                        entry.cef_download_id = None;
                        if was_in_progress && next_status == DownloadStatus::Completed {
                            completed_name = Some((true, entry.filename.clone()));
                        } else if was_in_progress && next_status == DownloadStatus::Interrupted {
                            completed_name = Some((false, entry.filename.clone()));
                        }
                    }
                } else {
                    self.data.downloads.push(DownloadEntry {
                        id: Uuid::new_v4(),
                        filename: filename.clone(),
                        url,
                        started_at: Utc::now(),
                        save_path,
                        received_bytes,
                        total_bytes,
                        status: next_status,
                        speed_bps: if next_status == DownloadStatus::InProgress {
                            speed_bps
                        } else {
                            0
                        },
                        cef_download_id: (next_status == DownloadStatus::InProgress)
                            .then_some(cef_id),
                        paused: is_paused,
                    });
                }
                // Remove any stray duplicate entries sharing the same `cef_id`.
                if let Some(keep_id) = matched_id {
                    self.data
                        .downloads
                        .retain(|d| d.id == keep_id || d.cef_download_id != Some(cef_id));
                }
                if next_status != DownloadStatus::InProgress {
                    self.mark_dirty(cx);
                }
                if let Some((ok, done_name)) = completed_name {
                    if ok {
                        let at = Instant::now();
                        self.download_done = Some(at);
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(arona_motion::timing::DONE_TICK).await;
                            let _ = this.update(cx, |this, cx| {
                                if this.download_done == Some(at) {
                                    this.download_done = None;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                    let msg = if ok {
                        format!("Downloaded {done_name} (Ctrl+J)")
                    } else {
                        format!("Download failed: {done_name}")
                    };
                    self.show_toast(msg, cx);
                } else {
                    cx.notify();
                }
            }
            WebEvent::AcceleratorKey { tab_id, key } => {
                self.handle_shortcut(Some(tab_id), key, cx);
            }
            WebEvent::ExtensionsSynced {
                profile_name,
                extensions,
            } => {
                if let Some(pid) = self.profile_id_for_webview(&profile_name) {
                    let runtime_ids: HashSet<&str> =
                        extensions.iter().map(|e| e.id.as_str()).collect();
                    self.data
                        .extensions
                        .retain(|e| e.profile_id != pid || runtime_ids.contains(e.runtime_id.as_str()));

                    for rt in extensions {
                        let existing = self
                            .data
                            .extensions
                            .iter()
                            .find(|e| e.profile_id == pid && e.runtime_id == rt.id)
                            .cloned();
                        let updated = match existing {
                            Some(mut prev) => {
                                prev.enabled = rt.is_enabled;
                                if let Ok(m) = parse_extension_manifest(Path::new(&prev.folder_path)) {
                                    prev.has_user_scripts = m.has_user_scripts;
                                }
                                if prev.name.trim().is_empty() && !rt.name.trim().is_empty() {
                                    prev.name = rt.name;
                                }
                                prev
                            }
                            None => {
                                let folder = rt.folder_path.clone().unwrap_or_default();
                                let parsed = (!folder.is_empty())
                                    .then(|| parse_extension_manifest(Path::new(&folder)).ok())
                                    .flatten();
                                let name = parsed
                                    .as_ref()
                                    .map(|p| p.name.clone())
                                    .filter(|n| !n.trim().is_empty())
                                    .unwrap_or(rt.name);
                                let managed = !folder.is_empty()
                                    && is_strict_subpath(Path::new(&folder), &self.extensions_dir);
                                InstalledExtension {
                                    runtime_id: rt.id.clone(),
                                    store_id: Some(rt.id),
                                    profile_id: pid,
                                    name,
                                    version: parsed
                                        .as_ref()
                                        .map(|p| p.version.clone())
                                        .unwrap_or_default(),
                                    description: parsed
                                        .as_ref()
                                        .map(|p| p.description.clone())
                                        .unwrap_or_default(),
                                    folder_path: folder,
                                    managed_by_app: managed,
                                    enabled: rt.is_enabled,
                                    pinned_to_toolbar: true,
                                    default_popup: parsed
                                        .as_ref()
                                        .and_then(|p| p.default_popup.clone()),
                                    options_page: parsed
                                        .as_ref()
                                        .and_then(|p| p.options_page.clone()),
                                    icon_rel_path: parsed
                                        .as_ref()
                                        .and_then(|p| p.icon_rel_path.clone()),
                                    source: ExtensionSource::ChromeWebStore,
                                    badge_text: parsed
                                        .as_ref()
                                        .and_then(|p| p.default_badge.clone()),
                                    badge_color: None,
                                    has_user_scripts: parsed
                                        .as_ref()
                                        .is_some_and(|p| p.has_user_scripts),
                                    user_scripts_allowed: false,
                                }
                            }
                        };
                        self.cache_extension_icon(&updated);
                        self.data.upsert_extension(updated);
                    }
                    self.disable_external_adblockers_once(&profile_name, pid, cx);
                    self.mark_dirty(cx);
                    cx.notify();
                }
            }
            WebEvent::ExtensionAdded {
                profile_name,
                folder_path,
                extension,
            } => {
                self.extension_install_busy = false;
                let folder_key = normalize_ext_folder_key(Path::new(&folder_path));
                let pending = self
                    .pending_extension_installs
                    .remove(&(profile_name.clone(), folder_key));
                let was_pending = pending.is_some();

                let (profile_id, parsed, source, store_id, managed_by_app) = match pending {
                    Some(meta) => meta,
                    None => {
                        let pid = self
                            .profile_id_for_webview(&profile_name)
                            .unwrap_or_else(|| self.data.active_profile().id);
                        let p = Path::new(&folder_path);
                        let parsed = parse_extension_manifest(p).unwrap_or(ParsedManifest {
                            name: extension.name.clone(),
                            version: String::new(),
                            description: String::new(),
                            default_popup: None,
                            options_page: None,
                            icon_rel_path: None,
                            default_badge: None,
                            manifest_version: 3,
                            has_user_scripts: false,
                        });
                        let managed = !folder_path.is_empty()
                            && is_strict_subpath(p, &self.extensions_dir);
                        (pid, parsed, ExtensionSource::Unpacked, None, managed)
                    }
                };

                let already_present = self
                    .data
                    .extensions
                    .iter()
                    .any(|e| e.profile_id == profile_id && e.runtime_id == extension.id);
                let prev = self
                    .data
                    .extensions
                    .iter()
                    .find(|e| e.profile_id == profile_id && e.runtime_id == extension.id);
                let prev_pinned = prev.map(|e| e.pinned_to_toolbar);
                let prev_user_scripts = prev.is_some_and(|e| e.user_scripts_allowed);
                // An update installs into a new folder; the old managed copy is no longer used.
                let old_folder = prev
                    .filter(|e| e.managed_by_app && e.folder_path != folder_path)
                    .map(|e| PathBuf::from(&e.folder_path))
                    .filter(|p| is_strict_subpath(p, &self.extensions_dir));
                let prev_version = prev.map(|e| e.version.clone());
                let name = if parsed.name.trim().is_empty() {
                    extension.name.clone()
                } else {
                    parsed.name
                };
                let hot_id = extension.id.clone();
                let installed = InstalledExtension {
                    runtime_id: extension.id,
                    store_id,
                    profile_id,
                    name: name.clone(),
                    version: parsed.version,
                    description: parsed.description,
                    folder_path,
                    managed_by_app,
                    enabled: extension.is_enabled,
                    pinned_to_toolbar: prev_pinned.unwrap_or(true),
                    default_popup: parsed.default_popup,
                    options_page: parsed.options_page,
                    icon_rel_path: parsed.icon_rel_path,
                    source,
                    badge_text: parsed.default_badge,
                    badge_color: None,
                    has_user_scripts: parsed.has_user_scripts,
                    user_scripts_allowed: prev_user_scripts,
                };
                let new_version = installed.version.clone();
                self.cache_extension_icon(&installed);
                self.data.upsert_extension(installed);
                self.engine.hot_inject_extension(&profile_name, &hot_id);
                if let Some(old) = old_folder {
                    let _ = std::fs::remove_dir_all(old);
                }
                if was_pending && already_present && prev_version.as_deref() != Some(new_version.as_str()) {
                    self.extension_status_msg = Some(format!("Updated \"{name}\" to {new_version}"));
                    self.mark_dirty(cx);
                    self.show_toast(format!("Updated extension \"{name}\" to {new_version}"), cx);
                } else if was_pending || !already_present {
                    self.extension_status_msg = Some(format!("Installed \"{name}\""));
                    self.mark_dirty(cx);
                    self.show_toast(format!("Installed extension \"{name}\""), cx);
                } else {
                    cx.notify();
                }
            }
            WebEvent::ExtensionUserScripts {
                profile_name,
                extension_id,
                allowed,
                error,
            } => {
                if let Some(e) = error {
                    self.show_toast(format!("Couldn't change user scripts: {e}"), cx);
                } else if let Some(pid) = self.profile_id_for_webview(&profile_name)
                    && self
                        .data
                        .set_extension_user_scripts(pid, &extension_id, allowed)
                {
                    self.mark_dirty(cx);
                    self.show_toast(
                        if allowed {
                            "User scripts allowed - restart Arona to apply"
                        } else {
                            "User scripts blocked - restart Arona to apply"
                        },
                        cx,
                    );
                    cx.notify();
                }
            }
            WebEvent::ExtensionToggled {
                profile_name,
                extension_id,
                enabled,
            } => {
                if let Some(pid) = self.profile_id_for_webview(&profile_name)
                    && self.data.set_extension_enabled(pid, &extension_id, enabled)
                {
                    self.mark_dirty(cx);
                    cx.notify();
                }
            }
            WebEvent::ExtensionRemoved {
                profile_name,
                extension_id,
            } => {
                self.extension_install_busy = false;
                if let Some(pid) = self.profile_id_for_webview(&profile_name)
                    && let Some(removed) = self.data.remove_extension(pid, &extension_id)
                {
                    if removed.managed_by_app && !removed.folder_path.is_empty() {
                        let folder = Path::new(&removed.folder_path);
                        let still_used = self
                            .data
                            .extensions
                            .iter()
                            .any(|e| e.folder_path == removed.folder_path);
                        if !still_used && is_strict_subpath(folder, &self.extensions_dir) {
                            let _ = std::fs::remove_dir_all(folder);
                        }
                    }
                    let icon_still_used = self
                        .data
                        .extensions
                        .iter()
                        .any(|e| e.runtime_id == extension_id);
                    if !icon_still_used {
                        self.extension_icons.remove(&extension_id);
                    }
                    self.extension_status_msg = Some(format!("Removed \"{}\"", removed.name));
                    self.mark_dirty(cx);
                    self.show_toast(format!("Removed extension \"{}\"", removed.name), cx);
                }
            }
            WebEvent::ExtensionError {
                profile_name,
                message,
            } => {
                self.extension_install_busy = false;
                let failed_keys: Vec<(String, String)> = self
                    .pending_extension_installs
                    .keys()
                    .filter(|(p, _)| p == &profile_name)
                    .cloned()
                    .collect();
                for key in failed_keys {
                    if let Some((_, _, _, _, managed)) =
                        self.pending_extension_installs.remove(&key)
                        && managed
                    {
                        let folder = Path::new(&key.1);
                        if is_strict_subpath(folder, &self.extensions_dir) {
                            let _ = std::fs::remove_dir_all(folder);
                        }
                    }
                }
                self.extension_status_msg = Some(message.clone());
                self.show_toast(format!("Extension error: {message}"), cx);
            }
            WebEvent::InstallStoreExtensionRequested { tab_id, url } => {
                // Only from a store page the user is looking at.
                let tab_allowed = self.data.active_tab_id() == Some(tab_id)
                    && self
                        .tab_url_for(tab_id)
                        .is_some_and(|tab_url| is_allowed_store_origin_url(&tab_url));
                let url_allowed = is_allowed_store_origin_url(&url)
                    && parse_store_extension_target(&url).is_some();
                if tab_allowed && url_allowed {
                    self.install_extension_from_store_input(url, cx);
                } else {
                    tracing::warn!(
                        tab_id = ?tab_id,
                        "ignored InstallStoreExtensionRequested from non-store origin or invalid store URL"
                    );
                }
            }
            WebEvent::PipNoVideo { tab_id } => self.pip_no_video(tab_id, cx),
            WebEvent::PipVideoSize {
                tab_id,
                width,
                height,
            } => self.pip_video_size(tab_id, width, height, cx),
            WebEvent::Userscript {
                tab_id,
                url,
                token,
                op,
                data,
            } => self.handle_userscript_event(tab_id, url, token, op, data, cx),
        }
    }

    fn handle_userscript_event(
        &mut self,
        tab_id: TabId,
        url: String,
        token: String,
        op: String,
        data: String,
        cx: &mut Context<Self>,
    ) {
        if op == "boot" {
            let jobs = self
                .userscript_runtime
                .boot(&self.data.userscripts, tab_id, &url, &data);
            for job in jobs {
                let build = cx.background_executor().spawn(async move { job.build() });
                cx.spawn(async move |this, cx| {
                    let result = build.await;
                    let _ = this.update(cx, |c, cx| match result {
                        Ok(js) => c.engine.execute_script(tab_id, &js),
                        Err(e) => c.show_toast(format!("Userscript failed: {e}"), cx),
                    });
                })
                .detach();
            }
            return;
        }
        let persist = !self
            .data
            .tabs
            .get(&tab_id)
            .and_then(|t| self.data.profiles.iter().find(|p| p.id == t.profile_id))
            .is_some_and(|p| p.incognito);
        match self.userscript_runtime.call(
            &self.data.userscripts,
            tab_id,
            &url,
            &token,
            &op,
            &data,
            persist,
        ) {
            arona_core::userscript::Action::None => {}
            arona_core::userscript::Action::MenuChanged => cx.notify(),
            arona_core::userscript::Action::OpenTab { url, active } => {
                self.open_url_in_new_tab(url, active, cx);
            }
            arona_core::userscript::Action::Clipboard(text) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            }
            arona_core::userscript::Action::Http(call) => {
                let work = cx.background_executor().spawn(async move { call.perform() });
                cx.spawn(async move |this, cx| {
                    let js = work.await;
                    let _ = this.update(cx, |c, _| {
                        c.engine.execute_script(tab_id, &js);
                    });
                })
                .detach();
            }
        }
    }
}

fn is_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Pages may only open web URLs in new tabs (no `arona://`, `file://`, `about:`, `chrome://`).
/// Extension pages may also open pages of their own extension scheme.
fn is_web_openable_url(url: &str, opener_url: &str) -> bool {
    if is_http_url(url) {
        return true;
    }
    let lower = url.trim().to_ascii_lowercase();
    let opener = opener_url.trim().to_ascii_lowercase();
    ["chrome-extension://", "arona-ext://"]
        .iter()
        .any(|s| lower.starts_with(s) && opener.starts_with(s))
}

#[cfg(test)]
mod web_open_tests {
    use super::is_web_openable_url;

    #[test]
    fn pages_only_open_web_urls() {
        assert!(is_web_openable_url("https://example.com/", "https://a.test/"));
        for bad in [
            "arona://sync?server=https://evil.test&passphrase=x",
            "file://attacker/share/x",
            "about:settings",
            "chrome://gpu",
            "arona-ext://abc/popup.html",
        ] {
            assert!(!is_web_openable_url(bad, "https://a.test/"), "{bad}");
        }
        assert!(is_web_openable_url("chrome-extension://abc/o.html", "chrome-extension://abc/p.html"));
    }
}
