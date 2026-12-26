//! Extension lifecycle, boost/zapper/reader-mode, and adblock/filter-list methods on BrowserController.

use super::*;

impl BrowserController {
    /// Toggles the floating radial/honeycomb extension bubble cluster popup near `anchor`.
    pub fn open_extension_cluster(&mut self, anchor: Point<Pixels>, cx: &mut Context<Self>) {
        self.extension_cluster_seq = self.extension_cluster_seq.wrapping_add(1);
        let seq = self.extension_cluster_seq;

        if cfg!(target_os = "android")
            && matches!(self.inline_overlay, Some(InlineOverlay::ExtensionCluster { .. }))
        {
            self.dismiss_inline_overlay(cx);
            return;
        }

        if let Some(prev) = self.extension_cluster_window.take() {
            cx.spawn(async move |_, cx| {
                let _ = cx.update(|cx| {
                    if let Some(prev) = prev.downcast::<crate::extension_cluster::ExtensionClusterWindow>() {
                        let _ = prev.update(cx, |cluster, win, cx| {
                            let had_focus = win.is_window_active();
                            cluster.close(had_focus, win, cx);
                        });
                    }
                });
            })
            .detach();
            return;
        }

        self.dismiss_pending_page_context_menu();
        let existing_ctx = self.context_menu_window.take();
        let profile_id = self.data.active_profile().id;
        let entries: Vec<crate::extension_cluster::ExtensionBubbleEntry> = self
            .data
            .extensions_for_profile(profile_id)
            .into_iter()
            .filter(|ext| ext.enabled)
            .map(|ext| crate::extension_cluster::ExtensionBubbleEntry {
                runtime_id: ext.runtime_id.clone(),
                name: ext.name.clone(),
                icon: self.extension_icons.get(&ext.runtime_id).cloned(),
                has_popup: ext.default_popup.is_some(),
                has_options: ext.options_page.is_some(),
            })
            .collect();

        if cfg!(target_os = "android") {
            self.dismiss_inline_overlay(cx);
            self.show_inline_overlay(cx, move |ctrl, window, cx| InlineOverlay::ExtensionCluster {
                view: cx.new(|cx| {
                    crate::extension_cluster::ExtensionClusterWindow::new(ctrl, entries, true, window, cx)
                }),
                anchor,
            });
            return;
        }

        let (win_w, win_h) = crate::extension_cluster::cluster_window_dimensions(entries.len());
        let (display_id, anchor_bounds, display_bounds) = self.cached_anchor_bounds();

        cx.spawn(async move |this, cx| {
            let _ = cx.update(|cx| {
                if let Some(handle) = existing_ctx {
                    let _ = handle.update(cx, |_, window, _| {
                        window.remove_window();
                    });
                }
                let Some(controller_entity) = this.upgrade() else {
                    return;
                };
                if controller_entity.read(cx).extension_cluster_seq != seq {
                    return;
                }

                let bounds = if let Some(parent_bounds) = anchor_bounds {
                    let x = parent_bounds.origin.x + anchor.x - px(43.0);
                    let y = parent_bounds.origin.y + anchor.y - px(88.0);
                    clamp_bounds_to_display(
                        Bounds {
                            origin: point(x, y),
                            size: size(px(win_w), px(win_h)),
                        },
                        display_bounds,
                    )
                } else {
                    Bounds::centered(display_id, size(px(win_w), px(win_h)), cx)
                };

                let options = crate::theme_util::popup_window_options(bounds, display_id);

                let ctrl_for_view = controller_entity.clone();
                let task = cx.open_window(options, move |window, cx| {
                    crate::popup_frame::strip_popup_window_frame(window);
                    cx.new(|cx| {
                        crate::extension_cluster::ExtensionClusterWindow::new(
                            ctrl_for_view.clone(),
                            entries,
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
                    if controller_entity.read(cx).extension_cluster_seq != seq {
                        let _ = win_handle.update(cx, |_, window, _| window.remove_window());
                        return;
                    }
                    controller_entity.update(cx, |ctrl, _| {
                        ctrl.extension_cluster_window = Some(win_handle.into());
                    });
                });
            });
        })
        .detach();
    }

    /// Rebuilds the ad-block engine: uses the synchronous `<1 ms` overlay path when only
    /// toggles, custom rules, or allowlist changed, and falls back to a background build when
    /// filter-list subscriptions changed or haven't been loaded yet.
    pub fn sync_adblock_to_engine(&self, cx: &mut Context<Self>) {
        // Space switches etc. call this often; only rebuild when the inputs actually changed.
        self.apply_startup_adblock_if_ready();
        let key = self.data.adblock_source_key();
        if self.adblock.read().source_key() == key || self.adblock_pending_key.get() == key {
            return;
        }
        if self
            .startup_adblock
            .borrow()
            .as_ref()
            .is_some_and(|(startup_key, _)| *startup_key == key)
        {
            return;
        }
        let enabled = self.data.active_profile().adblock_enabled;
        let subs_key = adblock_subscriptions_key(&self.data);
        let can_overlay_only = (!enabled
            || !has_enabled_adblock_subs(&self.data)
            || self.adblock_base_loaded_key.get() == Some(subs_key))
            && self.startup_adblock.borrow().is_none()
            && self.adblock_pending_key.get() == 0;
        if can_overlay_only {
            self.rebuild_adblock_overlay_inner(cx);
            return;
        }

        self.adblock_pending_key.set(key);
        let built_subs_key = (enabled || !has_enabled_adblock_subs(&self.data)).then_some(subs_key);
        let job = self.data.adblock_build_job(true);
        let build = cx.background_executor().spawn(async move { job() });
        cx.spawn(async move |this, cx| {
            let next = Arc::new(build.await);
            let _ = this.update(cx, |c, cx| {
                if c.adblock_pending_key.get() == key {
                    c.adblock_pending_key.set(0);
                }
                // Inputs changed while building (not every change calls sync, e.g. restoring the
                // active space at launch): start a build for the current inputs, unless one is
                // already running. Otherwise the old engine stays for the whole session.
                if c.data.adblock_source_key() != key {
                    c.sync_adblock_to_engine(cx);
                } else {
                    *c.adblock.write() = Arc::clone(&next);
                    c.engine.update_adblock(next);
                    c.adblock_base_loaded_key.set(built_subs_key);
                    if let Some(tab_id) = c.adblock_reload_tab.take() {
                        c.engine.reload(tab_id);
                    }
                }
                // Creates the views held back by `startup_adblock_pending`.
                c.ensure_visible_views_created();
                cx.notify();
            });
        })
        .detach();
    }

    /// Downloads filter lists off the UI thread. `only`: refresh just that URL/path;
    /// otherwise every enabled list (all when `force`, else only ones older than 7 days).
    pub fn refresh_filter_lists(&mut self, only: Option<String>, force: bool, cx: &mut Context<Self>) {
        let announce = force || only.is_some();
        self.fetch_filter_lists(only, force, announce, cx);
    }

    /// Asks every enabled list's server for changes (unchanged lists answer `304`), silently.
    pub fn check_filter_lists_on_startup(&mut self, cx: &mut Context<Self>) {
        arona_core::filter_lists::auto_refresh_due(Utc::now()); // hold off the periodic check
        self.fetch_filter_lists(None, true, false, cx);
    }

    fn fetch_filter_lists(&mut self, only: Option<String>, force: bool, announce: bool, cx: &mut Context<Self>) {
        let now = Utc::now();
        let subs: Vec<_> = self
            .data
            .filter_subscriptions
            .iter()
            .filter(|s| match &only {
                Some(u) => &s.url == u,
                None => s.enabled && (force || s.is_stale(now)),
            })
            .cloned()
            .collect();
        if subs.is_empty() {
            return;
        }
        if announce {
            self.show_toast(format!("Updating {} filter list(s)…", subs.len()), cx);
        }
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let res: Vec<_> = subs
                .into_iter()
                .map(|mut s| {
                    let r = arona_core::filter_lists::fetch_and_cache(&mut s);
                    (s, r)
                })
                .collect();
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv_async().await {
                let _ = this.update(cx, |c, cx| {
                    let mut errors = Vec::new();
                    for (new, r) in res {
                        match r {
                            Ok(_) => {
                                if let Some(s) =
                                    c.data.filter_subscriptions.iter_mut().find(|s| s.url == new.url)
                                {
                                    s.rule_count = new.rule_count;
                                    s.last_updated = new.last_updated;
                                    s.etag = new.etag;
                                    s.last_modified = new.last_modified;
                                }
                            }
                            Err(e) => errors.push(e),
                        }
                    }
                    c.sync_adblock_to_engine(cx);
                    c.apply_boost_live_to_active_tab();
                    c.mark_dirty(cx);
                    if announce {
                        match errors.first() {
                            Some(e) => c.show_toast(format!("Filter list update failed: {e}"), cx),
                            None => c.show_toast("Filter lists updated", cx),
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toggle_adblock_for_current_site(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.current_host() else {
            return;
        };
        self.toggle_adblock_for_host(&host, cx);
    }

    pub fn is_adblock_disabled_for_host(&self, host: &str) -> bool {
        let lower = host.trim().to_ascii_lowercase();
        let clean = lower.strip_prefix("www.").unwrap_or(&lower);
        if clean.is_empty() {
            return false;
        }
        self.adblock.read().is_host_allowlisted(clean)
            || self.data.adblock_allowlist.iter().any(|h| {
                let hl = h.trim().to_ascii_lowercase();
                hl.strip_prefix("www.").unwrap_or(&hl) == clean
            })
    }

    pub fn toggle_adblock_for_host(&mut self, host: &str, cx: &mut Context<Self>) {
        let lower = host.trim().to_ascii_lowercase();
        let clean = lower.strip_prefix("www.").unwrap_or(&lower).to_owned();
        if clean.is_empty() || clean.contains(char::is_whitespace) {
            return;
        }
        if let Some(pos) = self.data.adblock_allowlist.iter().position(|h| {
            let hl = h.trim().to_ascii_lowercase();
            hl.strip_prefix("www.").unwrap_or(&hl) == clean
        }) {
            self.data.adblock_allowlist.remove(pos);
            self.show_toast(format!("Shield enabled on {clean}"), cx);
        } else {
            self.data.adblock_allowlist.push(clean.clone());
            self.show_toast(format!("Shield paused on {clean}"), cx);
        }
        self.rebuild_adblock_overlay(cx);
        self.apply_boost_live_to_active_tab();
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Sets the blocking level for the site `host` shown in `tab_id` and reloads that tab.
    pub fn set_site_block_level(
        &mut self,
        tab_id: TabId,
        host: &str,
        level: arona_core::site_controls::BlockLevel,
        cx: &mut Context<Self>,
    ) {
        if self.data.adblock_extra.level_for(host) == level {
            return;
        }
        self.update_adblock_extra(|e| e.set_site_level(host, level), cx);
        if self.adblock_pending_key.get() != 0 {
            self.adblock_reload_tab.set(Some(tab_id));
        } else if self.engine.has_view(tab_id) {
            self.engine.reload(tab_id);
        }
    }

    pub fn blocked_count_for_tab(&self, tab_id: TabId) -> usize {
        self.tab_blocked_counts.get(&tab_id).copied().unwrap_or(0)
    }

    /// Launches the built-in uBO-style Element Picker overlay on the active web tab.
    pub fn start_element_picker(&mut self, cx: &mut Context<Self>) {
        let Some(tid) = self.data.active_tab_id() else {
            return;
        };
        if !self.engine.has_view(tid) {
            return;
        }
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let js = arona_core::boosts::ADBLOCK_ELEMENT_PICKER_JS
            .replace(arona_core::boosts::ADBLOCK_PICKER_NONCE_PLACEHOLDER, &nonce);
        self.picker_armed = Some((tid, nonce));
        self.engine.execute_script(tid, &js);
        self.engine.focus_view(tid);
        self.show_toast("Element Picker active — click any element to block", cx);
    }

    /// Appends a custom adblock rule to My Filters, rebuilds the engine, and applies live.
    pub fn add_adblock_rule(&mut self, rule: String, cx: &mut Context<Self>) {
        let trimmed = rule.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        if !self.data.adblock_rules.iter().any(|r| r == &trimmed) {
            self.data.adblock_rules.push(trimmed);
        }
        self.tab_init_script_hashes.clear();
        self.rebuild_adblock_overlay(cx);
        self.apply_boost_live_to_active_tab();
        self.save_now();
        cx.notify();
    }

    /// Removes a custom adblock rule by index, rebuilds the engine, and applies live.
    pub fn remove_adblock_rule(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.data.adblock_rules.len() {
            self.data.adblock_rules.remove(index);
            self.tab_init_script_hashes.clear();
            self.rebuild_adblock_overlay(cx);
            self.apply_boost_live_to_active_tab();
            self.save_now();
            cx.notify();
        }
    }

    pub fn open_site_info_popover(&mut self, anchor: Point<Pixels>, cx: &mut Context<Self>) {
        let (tab_id, url) = self
            .data
            .active_tab()
            .map(|t| (t.id, t.url.clone()))
            .unwrap_or_else(|| (TabId::new(), "arona://newtab".to_owned()));
        if cfg!(target_os = "android") {
            self.dismiss_inline_overlay(cx);
            self.show_inline_overlay(cx, move |ctrl, window, cx| InlineOverlay::SiteInfo {
                view: cx.new(|cx| {
                    crate::site_info_popover::SiteInfoWindow::new(ctrl, tab_id, url, true, window, cx)
                }),
                anchor,
            });
            return;
        }
        let existing = self.site_info_window.take();
        let existing_ctx = self.context_menu_window.take();
        cx.spawn(async move |this, cx| {
            let _ = cx.update(|cx| {
                if let Some(handle) = existing {
                    let _ = handle.update(cx, |_, window, _| {
                        window.remove_window();
                    });
                }
                if let Some(handle) = existing_ctx {
                    let _ = handle.update(cx, |_, window, _| {
                        window.remove_window();
                    });
                }
                let Some(ctrl_entity) = this.upgrade() else {
                    return;
                };
                let task = crate::site_info_popover::open_site_info_popover(
                    ctrl_entity.clone(),
                    tab_id,
                    url,
                    anchor,
                    cx,
                );
                crate::popup_frame::when_open(task, cx, move |handle, cx| {
                    let previous = ctrl_entity.update(cx, |ctrl, _| {
                        std::mem::replace(&mut ctrl.site_info_window, handle)
                    });
                    // A second click while the first was still opening: keep only the newest.
                    if let Some(previous) = previous {
                        let _ = previous.update(cx, |_, window, _| window.remove_window());
                    }
                });
            });
        })
        .detach();
    }

    pub fn set_site_permission(
        &mut self,
        host: &str,
        kind: SitePermissionKind,
        decision: PermissionDecision,
        cx: &mut Context<Self>,
    ) {
        self.data.set_site_permission(host, kind, decision);
        self.engine
            .update_site_permissions(self.data.site_permissions.clone());
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn clear_site_data(&mut self, host: &str, cx: &mut Context<Self>) {
        let clean = host.trim();
        if clean.is_empty() {
            return;
        }
        self.engine.clear_site_cookies(clean);
        self.show_toast(format!("Cleared cookies for {clean}"), cx);
    }

    /// Captures the active live tab as a PNG into Downloads and pins an Image card to the first Easel.
    pub fn capture_active_tab_screenshot(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.data.active_tab().cloned() else {
            self.show_toast("No active tab to capture", cx);
            return;
        };
        if arona_core::url_util::is_internal_page_url(&tab.url) || !self.engine.is_view_live(tab.id) {
            self.show_toast("Open a webpage to capture a screenshot", cx);
            return;
        }
        let dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
        let stamp = Local::now().format("%Y%m%d_%H%M%S");
        let filename = format!("Arona_Capture_{stamp}.png");
        let dest = dir.join(&filename);
        match self.engine.capture_view_png(tab.id, &dest) {
            Ok(saved_path) => {
                let easel_id = if let Some(first) = self.data.easels.first() {
                    first.id
                } else {
                    self.data.create_easel("Captures")
                };
                let card_title = if tab.title.trim().is_empty() {
                    display_host(&tab.url)
                } else {
                    tab.title.clone()
                };
                let card = EaselCard {
                    id: Uuid::new_v4(),
                    kind: EaselCardKind::Image,
                    title: card_title,
                    content: format!("Captured {}", display_host(&tab.url)),
                    url: (!tab.url.is_empty()).then_some(tab.url.clone()),
                    image_path: Some(saved_path.to_string_lossy().into_owned()),
                    color_hex: 0x15171C,
                    created_at: Utc::now(),
                };
                self.data.add_easel_card(easel_id, card);
                self.mark_dirty(cx);
                self.show_toast(format!("Captured {filename} to Downloads & Easels"), cx);
            }
            Err(err) => {
                self.show_toast(format!("Screenshot failed: {err}"), cx);
            }
        }
    }

    /// Toggles the distraction-free offline Reader Mode overlay (`Alt+R`) on the active live tab.
    pub fn toggle_reader_mode(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.data.active_tab() else {
            self.show_toast("No active tab for Reader Mode", cx);
            return;
        };
        if arona_core::url_util::is_internal_page_url(&tab.url) || !self.engine.is_view_live(tab.id) {
            self.show_toast("Open an article or webpage for Reader Mode", cx);
            return;
        }
        let js = compile_reader_mode_toggle_script();
        self.engine.execute_script(tab.id, js);
        self.show_toast("Toggled Reader Mode (Alt+R)", cx);
    }

    pub fn apply_boost_live_to_active_tab(&self) {
        let Some(tab_id) = self.data.active_tab_id() else {
            return;
        };
        let Some(tab) = self.data.tabs.get(&tab_id) else {
            return;
        };
        let host = extract_host(&tab.url).unwrap_or_default();
        let boost = self.data.boost_for_host(&host);
        let cosmetic = self.adblock.read().cosmetic_css(&host);
        let live_js = compile_live_boost_update(boost, &cosmetic);
        self.engine.execute_script(tab_id, &live_js);

        let full_init = self.build_init_script_for_url(&tab.url);
        self.engine.update_init_script(tab_id, &full_init);
    }

    pub fn save_boost_and_apply(
        &mut self,
        host: String,
        enabled: bool,
        css: String,
        js: String,
        tint: BoostTint,
        cx: &mut Context<Self>,
    ) {
        self.data
            .upsert_boost_for_host(&host, enabled, css, js.clone(), tint);
        self.apply_boost_live_to_active_tab();
        if enabled && !js.trim().is_empty()
            && let Some(tab_id) = self.data.active_tab_id()
        {
            self.engine.execute_script(tab_id, &js);
        }
        self.mark_dirty(cx);
        self.show_toast(format!("Boost applied for {host}"), cx);
    }

    pub fn toggle_zap_mode(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.data.active_tab_id() else {
            return;
        };
        self.zap_mode_active = !self.zap_mode_active;
        let nonce = if self.zap_mode_active {
            let n = uuid::Uuid::new_v4().simple().to_string();
            self.zap_armed = Some((tab_id, n.clone()));
            n
        } else {
            self.zap_armed = None;
            String::new()
        };
        let script = compile_zap_mode_script(self.zap_mode_active, &nonce);
        self.engine.execute_script(tab_id, &script);
        if self.zap_mode_active {
            self.engine.focus_view(tab_id);
            self.show_toast("Element Zapper active — click elements to hide, Esc to exit", cx);
        } else {
            self.show_toast("Element Zapper exited", cx);
        }
        cx.notify();
    }

    pub fn add_userscript(&mut self, name: String, pattern: String, js: String, cx: &mut Context<Self>) {
        let preload = arona_core::userscript::has_header(&js)
            .then(|| self.userscript_runtime.preload(&js));
        self.data.userscripts.push(Userscript {
            id: UserscriptId::new(),
            name,
            host_pattern: if pattern.trim().is_empty() {
                "*".to_owned()
            } else {
                pattern
            },
            enabled: true,
            js,
        });
        if let Some(job) = preload {
            let work = cx.background_executor().spawn(async move { job() });
            cx.spawn(async move |this, cx| {
                let res = work.await;
                let _ = this.update(cx, |c, cx| {
                    if let Err(e) = res {
                        c.show_toast(format!("Userscript download failed: {e}"), cx);
                    }
                });
            })
            .detach();
        }
        self.apply_boost_live_to_active_tab();
        self.mark_dirty(cx);
        self.show_toast("Userscript added", cx);
    }

    /// Phase 3 sole-blocker coexistence: on a profile's first extension sync, disable overlapping
    /// external adblock extensions (e.g. AdGuard MV3) once if that profile's built-in shield is on.
    /// Runs after CEF's sync so the sync cannot overwrite it.
    pub(super) fn disable_external_adblockers_once(
        &mut self,
        webview_profile: &str,
        pid: ProfileId,
        cx: &mut Context<Self>,
    ) {
        let shield_on = self
            .data
            .profiles
            .iter()
            .any(|p| p.id == pid && p.adblock_enabled);
        let done = &mut self.data.adblock_extra.disabled_external_adblockers_profiles;
        if !shield_on || done.iter().any(|p| p == webview_profile) {
            return;
        }
        done.push(webview_profile.to_owned());
        let mut to_disable = Vec::new();
        for ext in self.data.extensions.iter_mut().filter(|e| {
            e.profile_id == pid
                && e.enabled
                && arona_core::site_controls::is_external_adblocker_extension(&e.name, &e.runtime_id)
        }) {
            ext.enabled = false;
            to_disable.push(ext.runtime_id.clone());
        }
        for rid in &to_disable {
            self.engine.set_extension_enabled(webview_profile, rid, false);
        }
        if !to_disable.is_empty() {
            self.show_toast(
                "Disabled overlapping adblock extension(s) — built-in shield is active",
                cx,
            );
        }
    }

    pub(super) fn profile_id_for_webview(&self, webview_profile: &str) -> Option<ProfileId> {
        self.data
            .profiles
            .iter()
            .find(|p| p.webview_profile == webview_profile)
            .map(|p| p.id)
    }

    pub(super) fn cache_extension_icon(&mut self, ext: &InstalledExtension) {
        if ext.folder_path.is_empty() {
            return;
        }
        if let Some(rel) = ext.icon_rel_path.as_deref()
            && let Some(icon_path) = resolve_safe_rel_path(Path::new(&ext.folder_path), rel)
            && let Some(img) = load_image_from_path(&icon_path)
        {
            self.extension_icons.insert(ext.runtime_id.clone(), img);
        }
    }

    /// Scans local Chromium browser profiles for extensions and syncs runtime extensions for the active profile.
    pub fn refresh_extensions_discovery(&mut self, cx: &mut Context<Self>) {
        if self.browser_profiles.is_empty() {
            self.browser_profiles = discover_browser_profiles();
        }
        self.discovered_browser_extensions = discover_chromium_extensions(&self.browser_profiles);
        let profile = self.data.active_profile().clone();
        if !profile.incognito {
            self.engine.list_extensions(&profile.webview_profile);
        }
        cx.notify();
    }

    pub(super) fn spawn_managed_extension_install<F>(
        &mut self,
        status_msg: String,
        folder_prefix: &str,
        cx: &mut Context<Self>,
        work: F,
    ) where
        F: FnOnce(&Path) -> Result<(ParsedManifest, ExtensionSource, Option<String>), String>
            + Send
            + 'static,
    {
        let profile = self.data.active_profile().clone();
        if profile.incognito {
            let msg = "Extensions cannot be installed in a Private/Incognito profile".to_owned();
            self.extension_status_msg = Some(msg.clone());
            self.show_toast(msg, cx);
            return;
        }

        self.extension_install_busy = true;
        self.extension_status_msg = Some(status_msg);
        cx.notify();

        let dest_dir = self
            .extensions_dir
            .join(format!("{folder_prefix}_{}", Uuid::new_v4().simple()));
        let dest_for_thread = dest_dir.clone();
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let res = work(&dest_for_thread);
            if res.is_err() {
                let _ = std::fs::remove_dir_all(&dest_for_thread);
            }
            let _ = tx.send(res);
        });

        let profile_id = profile.id;
        let webview_profile = profile.webview_profile;
        cx.spawn(async move |this, cx| {
            let recv = rx.recv_async().await;
            let _ = this.update(cx, |ctrl, cx| match recv {
                Ok(Ok((manifest, source, store_id))) => {
                    let folder_key = normalize_ext_folder_key(&dest_dir);
                    let folder_str = dest_dir.to_string_lossy().into_owned();
                    ctrl.pending_extension_installs.insert(
                        (webview_profile.clone(), folder_key),
                        (profile_id, manifest.clone(), source, store_id, true),
                    );
                    ctrl.extension_status_msg =
                        Some(format!("Registering \"{}\" in Arona...", manifest.name));
                    ctrl.engine.add_extension(&webview_profile, &folder_str);
                    cx.notify();
                }
                Ok(Err(err)) => {
                    ctrl.extension_install_busy = false;
                    let msg = format!("Extension install failed: {err}");
                    ctrl.extension_status_msg = Some(msg.clone());
                    ctrl.show_toast(msg, cx);
                }
                Err(_) => {
                    ctrl.extension_install_busy = false;
                    let msg = "Extension install task aborted unexpectedly".to_owned();
                    ctrl.extension_status_msg = Some(msg.clone());
                    ctrl.show_toast(msg, cx);
                }
            });
        })
        .detach();
    }

    /// Downloads and installs a Chrome Web Store or Edge Add-ons extension from a URL or 32-char ID.
    pub fn install_extension_from_store_input(&mut self, raw: String, cx: &mut Context<Self>) {
        let Some((store_kind, ext_id)) = parse_store_extension_target(&raw) else {
            let msg =
                "Enter a valid 32-char extension ID or Chrome Web Store / Edge Add-ons URL"
                    .to_owned();
            self.extension_status_msg = Some(msg.clone());
            self.show_toast(msg, cx);
            return;
        };
        self.install_store_extension(store_kind, ext_id, cx);
    }

    /// Downloads `ext_id` from its store and installs it; for an installed extension this is
    /// the update (same ID, so the new copy replaces the old one).
    fn install_store_extension(&mut self, store_kind: StoreKind, ext_id: String, cx: &mut Context<Self>) {
        let source = match store_kind {
            StoreKind::ChromeWebStore => ExtensionSource::ChromeWebStore,
            StoreKind::EdgeAddons => ExtensionSource::EdgeAddons,
        };
        let prefix = ext_id.clone();
        let status = format!("Downloading extension {ext_id}...");
        self.spawn_managed_extension_install(status, &prefix, cx, move |dest_dir| {
            let bytes = download_store_crx(store_kind, &ext_id)?;
            let (manifest, crx_store_id) = extract_crx_or_zip_to_dir(&bytes, dest_dir)?;
            // Pin the package to the ID that was requested: a mismatched key means the
            // download is not the extension the user asked for.
            if crx_store_id.as_deref().is_some_and(|id| id != ext_id) {
                return Err(format!(
                    "Downloaded package ID {} does not match requested {ext_id}",
                    crx_store_id.unwrap_or_default()
                ));
            }
            Ok((manifest, source, Some(ext_id)))
        });
    }

    /// Asks the stores whether the active profile's enabled store extensions have newer versions
    /// and installs those. `manual` reports every outcome; the automatic check only reports updates.
    pub fn check_extension_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        let profile = self.data.active_profile().clone();
        if profile.incognito {
            return;
        }
        // Disabled ones are skipped: reinstalling would switch them back on.
        let targets: Vec<(StoreKind, String, String)> = self
            .data
            .extensions_for_profile(profile.id)
            .into_iter()
            .filter(|e| e.enabled && e.managed_by_app)
            .filter_map(|e| {
                let store = match e.source {
                    ExtensionSource::ChromeWebStore => StoreKind::ChromeWebStore,
                    ExtensionSource::EdgeAddons => StoreKind::EdgeAddons,
                    _ => return None,
                };
                Some((store, e.store_id.clone()?, e.version.clone()))
            })
            .collect();
        if targets.is_empty() {
            if manual {
                self.show_toast("No Web Store extensions to update", cx);
            }
            return;
        }
        if manual {
            self.show_toast("Checking extensions for updates…", cx);
        }
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let res: Vec<_> = targets
                .into_iter()
                .map(|(store, id, ver)| {
                    let r = arona_core::extensions::check_store_update(store, &id, &ver);
                    (store, id, r)
                })
                .collect();
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv_async().await else { return };
            let _ = this.update(cx, |c, cx| {
                let mut updates = 0;
                let mut errors = Vec::new();
                for (store, id, r) in res {
                    match r {
                        Ok(Some(_)) => {
                            updates += 1;
                            c.install_store_extension(store, id, cx);
                        }
                        Ok(None) => {}
                        Err(e) => errors.push(e),
                    }
                }
                if updates == 0 && manual {
                    match errors.first() {
                        Some(e) => c.show_toast(format!("Extension update check failed: {e}"), cx),
                        None => c.show_toast("Extensions are up to date", cx),
                    }
                }
            });
        })
        .detach();
    }

    /// Extracts and installs a local `.crx` or `.zip` extension archive into managed storage.
    pub fn install_extension_from_archive(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let status = format!("Extracting {}...", path.display());
        self.spawn_managed_extension_install(status, "pkg", cx, move |dest_dir| {
            let bytes = std::fs::read(&path)
                .map_err(|e| format!("Failed reading {}: {e}", path.display()))?;
            // Unverified: no store ID is claimed for a local package.
            let manifest = extract_local_archive_to_dir(&bytes, dest_dir)?;
            Ok((manifest, ExtensionSource::CrxOrZip, None))
        });
    }

    /// Installs an unpacked extension directory, optionally copying it into managed storage.
    pub fn install_extension_from_unpacked_folder(
        &mut self,
        src_dir: PathBuf,
        copy_to_managed: bool,
        cx: &mut Context<Self>,
    ) {
        if copy_to_managed || folder_has_reserved_chromium_entries(&src_dir) {
            let status = format!("Copying {}...", src_dir.display());
            self.spawn_managed_extension_install(status, "unpacked", cx, move |dest_dir| {
                copy_unpacked_extension_to_managed_dir(&src_dir, dest_dir)?;
                // Unverified source: never let its manifest key claim another extension's ID.
                arona_core::extensions::strip_manifest_key(dest_dir)?;
                let manifest = parse_extension_manifest(dest_dir)?;
                Ok((manifest, ExtensionSource::Unpacked, None))
            });
            return;
        }

        // Loaded in place, so its manifest can't be changed: refuse if it would take over the
        // ID of an extension that is already installed.
        let runtime_id = arona_core::extensions::compute_chromium_extension_id(&src_dir);
        if self
            .data
            .extensions
            .iter()
            .any(|e| e.runtime_id == runtime_id)
        {
            let msg = format!(
                "This folder uses the ID of an installed extension ({runtime_id}); remove that one first"
            );
            self.extension_status_msg = Some(msg.clone());
            self.show_toast(msg, cx);
            return;
        }

        let profile = self.data.active_profile().clone();
        if profile.incognito {
            let msg = "Extensions cannot be installed in a Private/Incognito profile".to_owned();
            self.extension_status_msg = Some(msg.clone());
            self.show_toast(msg, cx);
            return;
        }

        match parse_extension_manifest(&src_dir) {
            Ok(manifest) => {
                let folder_key = normalize_ext_folder_key(&src_dir);
                let folder_str = src_dir.to_string_lossy().into_owned();
                self.extension_install_busy = true;
                self.extension_status_msg =
                    Some(format!("Registering \"{}\" in Arona...", manifest.name));
                self.pending_extension_installs.insert(
                    (profile.webview_profile.clone(), folder_key),
                    (profile.id, manifest, ExtensionSource::Unpacked, None, false),
                );
                self.engine.add_extension(&profile.webview_profile, &folder_str);
                cx.notify();
            }
            Err(err) => {
                let msg = format!("Invalid unpacked extension: {err}");
                self.extension_status_msg = Some(msg.clone());
                self.show_toast(msg, cx);
            }
        }
    }

    /// Imports a locally discovered Chromium browser extension by index into managed storage.
    pub fn import_discovered_browser_extension(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(discovered) = self.discovered_browser_extensions.get(idx).cloned() else {
            return;
        };
        let status = format!("Importing \"{}\"...", discovered.name);
        let prefix = discovered.store_id.clone();
        self.spawn_managed_extension_install(status, &prefix, cx, move |dest_dir| {
            let manifest =
                copy_unpacked_extension_to_managed_dir(&discovered.folder_path, dest_dir)?;
            Ok((
                manifest,
                ExtensionSource::ImportedBrowser(discovered.browser_label),
                Some(discovered.store_id),
            ))
        });
    }

    /// Toggles enabled/disabled state in the active profile's WebView2 extension runtime.
    pub fn toggle_extension_enabled(&mut self, runtime_id: String, cx: &mut Context<Self>) {
        let profile = self.data.active_profile().clone();
        if profile.incognito {
            self.show_toast("Extensions are unavailable in Private/Incognito profiles", cx);
            return;
        }
        let Some(ext) = self
            .data
            .extensions_for_profile(profile.id)
            .into_iter()
            .find(|e| e.runtime_id == runtime_id)
        else {
            return;
        };
        let next_enabled = !ext.enabled;
        self.engine
            .set_extension_enabled(&profile.webview_profile, &runtime_id, next_enabled);
    }

    /// Toggles whether an extension is pinned as a top-bar toolbar icon for the active profile.
    pub fn toggle_extension_pin(&mut self, runtime_id: String, cx: &mut Context<Self>) {
        let profile_id = self.data.active_profile().id;
        let Some(cur_pinned) = self
            .data
            .extensions_for_profile(profile_id)
            .into_iter()
            .find(|e| e.runtime_id == runtime_id)
            .map(|e| e.pinned_to_toolbar)
        else {
            return;
        };
        if self
            .data
            .set_extension_pinned(profile_id, &runtime_id, !cur_pinned)
        {
            self.mark_dirty(cx);
            cx.notify();
        }
    }

    /// Flips Chromium's "Allow user scripts" permission for `runtime_id`. The new state is saved
    /// once the engine confirms it.
    pub fn toggle_extension_user_scripts(&mut self, runtime_id: String, cx: &mut Context<Self>) {
        let profile = self.data.active_profile().clone();
        if profile.incognito {
            self.show_toast(
                "Extensions are unavailable in Private/Incognito profiles",
                cx,
            );
            return;
        }
        let Some(allowed) = self
            .data
            .extensions_for_profile(profile.id)
            .into_iter()
            .find(|e| e.runtime_id == runtime_id)
            .map(|e| e.user_scripts_allowed)
        else {
            return;
        };
        self.engine
            .set_extension_user_scripts(&profile.webview_profile, &runtime_id, !allowed);
    }

    /// Requests WebView2 to uninstall and remove `runtime_id` from the active profile.
    pub fn remove_extension(&mut self, runtime_id: String, cx: &mut Context<Self>) {
        let profile = self.data.active_profile().clone();
        if profile.incognito {
            self.show_toast("Extensions are unavailable in Private/Incognito profiles", cx);
            return;
        }
        self.engine
            .remove_extension(&profile.webview_profile, &runtime_id);
    }

    /// Opens an extension's `default_popup` in a compact `ExtensionPopup` floating window, or falls back.
    pub fn open_extension_popup(&mut self, runtime_id: String, cx: &mut Context<Self>) {
        let profile = self.data.active_profile().clone();
        let ext_opt = self
            .data
            .extensions_for_profile(profile.id)
            .into_iter()
            .find(|e| e.runtime_id == runtime_id)
            .cloned();
        let Some(ext) = ext_opt else {
            self.open_settings_page(Some(SettingsSection::Extensions), cx);
            return;
        };
        if let Some(popup) = ext.default_popup.as_deref() {
            if !ext.enabled {
                self.show_toast(format!("\"{}\" is currently disabled", ext.name), cx);
                return;
            }
            let rel = popup.trim_start_matches('/');
            let native_loaded = self
                .engine
                .is_extension_loaded_in_runtime(&profile.webview_profile, &ext.runtime_id);
            let scheme = if native_loaded {
                "chrome-extension"
            } else {
                "arona-ext"
            };
            let url = format!("{scheme}://{}/{rel}", ext.runtime_id);
            self.open_peek_window(url, PeekMode::ExtensionPopup, cx);
            if !native_loaded {
                self.show_toast(
                    "Opened extension preview — restart Arona once to activate full chrome.* APIs",
                    cx,
                );
            }
        } else if ext.options_page.is_some() {
            self.open_extension_options(runtime_id, cx);
        } else {
            self.open_settings_page(Some(SettingsSection::Extensions), cx);
        }
    }

    /// Opens an extension's `options_page` in a new browser tab, or opens Extension Settings if absent.
    pub fn open_extension_options(&mut self, runtime_id: String, cx: &mut Context<Self>) {
        let profile = self.data.active_profile().clone();
        let ext_opt = self
            .data
            .extensions_for_profile(profile.id)
            .into_iter()
            .find(|e| e.runtime_id == runtime_id)
            .cloned();
        let Some(ext) = ext_opt else {
            self.open_settings_page(Some(SettingsSection::Extensions), cx);
            return;
        };
        if let Some(options) = ext.options_page.as_deref() {
            if !ext.enabled {
                self.show_toast(format!("\"{}\" is currently disabled", ext.name), cx);
                return;
            }
            let rel = options.trim_start_matches('/');
            let native_loaded = self
                .engine
                .is_extension_loaded_in_runtime(&profile.webview_profile, &ext.runtime_id);
            let scheme = if native_loaded {
                "chrome-extension"
            } else {
                "arona-ext"
            };
            let url = format!("{scheme}://{}/{rel}", ext.runtime_id);
            self.open_url_in_new_tab(url, true, cx);
            if !native_loaded {
                self.show_toast(
                    "Opened extension preview — restart Arona once to activate full chrome.* APIs",
                    cx,
                );
            }
        } else {
            self.open_settings_page(Some(SettingsSection::Extensions), cx);
        }
    }

    /// Pushes updated init scripts and executes live site-control CSS/JS on every live open tab.
    pub fn apply_site_controls_to_open_tabs(&mut self) {
        let targets: Vec<(TabId, String)> = self
            .data
            .tabs
            .values()
            .filter(|t| self.engine.has_view(t.id))
            .map(|t| (t.id, t.url.clone()))
            .collect();
        for (tid, url) in targets {
            let init_js = self.build_init_script_for_url(&url);
            self.engine.update_init_script(tid, &init_js);
            if let Some(host) = extract_host(&url)
                && let Some(panel_js) = self.data.compile_site_controls_for_host(&host)
            {
                self.engine.execute_script(tid, &panel_js);
            }
        }
    }

    pub fn update_adblock_extra(
        &mut self,
        f: impl FnOnce(&mut arona_core::site_controls::AdblockExtraSettings),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.data.adblock_extra);
        // block_popups / cosmetic_filtering live on the overlay (rebuilt in <1 ms).
        self.rebuild_adblock_overlay(cx);
        self.apply_boost_live_to_active_tab();
        self.apply_site_controls_to_open_tabs();
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn update_x_control_panel(
        &mut self,
        f: impl FnOnce(&mut arona_core::site_controls::XControlPanelSettings),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.data.x_control_panel);
        self.apply_site_controls_to_open_tabs();
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn update_pixiv_control_panel(
        &mut self,
        f: impl FnOnce(&mut arona_core::site_controls::PixivControlPanelSettings),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.data.pixiv_control_panel);
        self.apply_site_controls_to_open_tabs();
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn update_reddit_control_panel(
        &mut self,
        f: impl FnOnce(&mut arona_core::site_controls::RedditControlPanelSettings),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.data.reddit_control_panel);
        self.apply_site_controls_to_open_tabs();
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn update_youtube_control_panel(
        &mut self,
        f: impl FnOnce(&mut arona_core::site_controls::YouTubeControlPanelSettings),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.data.youtube_control_panel);
        self.apply_site_controls_to_open_tabs();
        self.mark_dirty(cx);
        cx.notify();
    }
}
