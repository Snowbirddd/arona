//! Tab, space, folder, split-view, peek, PiP, and window-host methods on BrowserController.

use super::*;

/// Live tab views kept when "Unload inactive tabs" is on.
// ponytail: fixed count; scale it by free RAM if a single number turns out wrong for people.
const UNLOAD_KEEP_LIVE_TABS: usize = 8;

/// Which of `live` to unload so at most `keep` stay: least recently used first by position in
/// `mru` (most recent first; tabs missing from it count as oldest), never a `protected` one.
fn lru_unload(
    live: &[TabId],
    mru: &[TabId],
    keep: usize,
    protected: impl Fn(TabId) -> bool,
) -> Vec<TabId> {
    let excess = live.len().saturating_sub(keep);
    let rank = |t: &TabId| mru.iter().position(|m| m == t).unwrap_or(usize::MAX);
    let mut picks: Vec<TabId> = live.iter().copied().filter(|&t| !protected(t)).collect();
    picks.sort_by_key(|t| std::cmp::Reverse(rank(t)));
    picks.truncate(excess);
    picks
}

#[cfg(test)]
mod unload_tests {
    use super::*;

    #[test]
    fn lru_unload_picks_oldest_unprotected() {
        let ids: Vec<TabId> = (0..5).map(|_| TabId::new()).collect();
        // MRU: 0 newest .. 3 oldest; 4 not in MRU at all (oldest).
        let mru = [ids[0], ids[1], ids[2], ids[3]];
        assert!(lru_unload(&ids, &mru, 5, |_| false).is_empty());
        assert_eq!(lru_unload(&ids, &mru, 3, |_| false), vec![ids[4], ids[3]]);
        // Protected tabs are skipped; the next oldest goes instead.
        assert_eq!(lru_unload(&ids, &mru, 3, |t| t == ids[4]), vec![ids[3], ids[2]]);
        // Everything protected: nothing unloaded even over the limit.
        assert!(lru_unload(&ids, &mru, 1, |_| true).is_empty());
    }
}

impl BrowserController {
    pub(super) fn record_mru(&mut self, tab_id: TabId) {
        if !self.data.tabs.contains_key(&tab_id) {
            return;
        }
        self.mru_tabs.retain(|&id| id != tab_id);
        self.mru_tabs.insert(0, tab_id);
        if self.mru_tabs.len() > 256 {
            self.mru_tabs.truncate(256);
        }
    }

    /// Lazily materializes WebView2 controllers for all currently visible tabs in the main window.
    pub fn ensure_visible_views_created(&mut self) {
        // Views wait for the startup ad-block build (`wait_for_startup_adblock` re-runs this).
        if !self.engine.is_environment_ready() || self.startup_adblock_pending() {
            return;
        }
        let Some(hwnd) = self.main_hwnd else {
            return;
        };

        let visible_ids = self.data.visible_tab_ids();
        let suppress_views = self.settings_page_open || self.downloads_page_open;

        for (&tab_id, tab) in &self.data.tabs {
            if self.is_pip_tab(tab_id) {
                continue;
            }
            if (suppress_views
                || !visible_ids.contains(&tab_id)
                || arona_core::url_util::is_internal_page_url(&tab.url))
                && self.engine.has_view(tab_id)
            {
                self.engine
                    .set_bounds(tab_id, arona_engine::WebRect::default(), false);
            }
        }

        if suppress_views {
            return;
        }

        for tab_id in visible_ids {
            if self.engine.has_view(tab_id) {
                if self.window_hosts.len() > 1 && !self.is_pip_tab(tab_id) {
                    self.engine.reparent_view(tab_id, hwnd);
                }
                continue;
            }
            self.ensure_view_created_for_tab(tab_id);
        }
        self.unload_inactive_tabs();
    }

    /// "Unload inactive tabs": closes the least recently used background views beyond
    /// `UNLOAD_KEEP_LIVE_TABS`. An unloaded tab keeps its back/forward list and reloads when shown
    /// (`ensure_view_created_for_tab` -> `prepare_history_for_wake`); form input and scroll are lost.
    pub fn unload_inactive_tabs(&mut self) {
        // Closing a browser can cancel its download, and downloads carry no tab id.
        if !self.data.unload_inactive_tabs
            || self
                .data
                .downloads
                .iter()
                .any(|d| d.status == arona_core::model::DownloadStatus::InProgress)
        {
            return;
        }
        let live: Vec<TabId> = self
            .data
            .tabs
            .keys()
            .copied()
            .filter(|&t| self.engine.has_view(t))
            .collect();
        if live.len() <= UNLOAD_KEEP_LIVE_TABS {
            return;
        }
        let visible = self.data.visible_tab_ids();
        let active = self.data.active_tab_id();
        let picks = lru_unload(&live, &self.mru_tabs, UNLOAD_KEEP_LIVE_TABS, |t| {
            visible.contains(&t)
                || active == Some(t)
                || self.data.spaces.iter().any(|s| s.split.as_ref().is_some_and(|sp| sp.panes.contains(&t)))
                || self.is_pip_tab(t)
                || self.peek_sessions.contains_key(&t)
                || self.inline_peek.as_ref().is_some_and(|p| p.tab_id == t)
                || self
                    .data
                    .tabs
                    .get(&t)
                    .is_none_or(|tab| tab.is_playing_audio || tab.is_loading)
        });
        for t in picks {
            if let Some(tab) = self.data.tabs.get_mut(&t) {
                tab.mark_history_suspended();
            }
            self.tab_init_script_hashes.remove(&t);
            self.engine.close_view(t);
        }
    }

    pub fn set_unload_inactive_tabs(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.unload_inactive_tabs = enabled;
        self.unload_inactive_tabs();
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Creates a live CEF view for a single web tab (even if not currently visible in the main viewport).
    pub(crate) fn ensure_view_created_for_tab(&mut self, tab_id: TabId) -> bool {
        if self.engine.has_view(tab_id) {
            return true;
        }
        if self.startup_adblock_pending() {
            return false;
        }
        let Some(hwnd) = self.main_hwnd else {
            return false;
        };
        let bg_rgb = self
            .data
            .active_space()
            .map(|s| s.theme.frame_bg)
            .unwrap_or(0x101324);
        self.sync_site_zoom(tab_id);
        let Some((profile_id, tab_url, tab_zoom)) =
            self.data.tabs.get_mut(&tab_id).and_then(|tab| {
                if arona_core::url_util::is_internal_page_url(&tab.url) {
                    return None;
                }
                tab.prepare_history_for_wake();
                Some((tab.profile_id, tab.url.clone(), tab.zoom))
            })
        else {
            return false;
        };
        let profile = self
            .data
            .profile(profile_id)
            .unwrap_or_else(|| self.data.active_profile())
            .clone();
        let init_script = self.build_init_script_for_url(&tab_url);
        let cfg = WebViewConfig {
            tab_id,
            profile_name: profile.webview_profile,
            incognito: profile.incognito,
            initial_url: tab_url,
            bg_rgb,
            init_script,
        };
        if let Err(err) = self.engine.create_view(hwnd, cfg) {
            if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
                tab.mark_history_suspended();
            }
            tracing::error!(?tab_id, "create_view failed: {err}");
            false
        } else {
            if (tab_zoom - 1.0).abs() > 0.01 {
                self.engine.set_zoom(tab_id, tab_zoom);
            }
            if self.data.android_desktop_mode {
                self.engine.set_desktop_mode(tab_id, true);
            }
            true
        }
    }

    pub fn set_restore_tabs(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.restore_tabs = enabled;
        self.mark_dirty(cx);
        cx.notify();
    }
    pub fn set_vpn_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.vpn_enabled = enabled;
        self.mark_dirty(cx);
        self.show_toast("VPN module ".to_owned() + if enabled { "enabled" } else { "disabled" } + " - restart Arona to apply", cx);
        cx.notify();
    }
    pub fn set_gpu_boost(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.gpu_boost = enabled;
        self.mark_dirty(cx);
        self.show_toast("GPU boost ".to_owned() + if enabled { "enabled" } else { "disabled" } + " - restart Arona to apply", cx);
        cx.notify();
    }
    /// How much of each page other programs may read.
    pub fn set_page_access(&mut self, access: arona_core::model::PageAccess, cx: &mut Context<Self>) {
        self.data.page_access = access;
        self.mark_dirty(cx);
        self.show_toast("Restart Arona to apply", cx);
        cx.notify();
    }
    /// `Some(bool)` forces Efficiency mode on/off; `None` lets Windows decide.
    pub fn set_efficiency_mode(&mut self, mode: Option<bool>, cx: &mut Context<Self>) {
        self.data.efficiency_system = mode.is_none();
        if let Some(on) = mode {
            self.data.efficiency_mode = on;
        }
        self.engine.set_efficiency_mode(mode);
        self.mark_dirty(cx);
        cx.notify();
    }
    /// Android: moves the address bar to the bottom of the screen (device-local setting).
    pub fn set_android_bottom_address_bar(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.android_bottom_address_bar = enabled;
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Android: requests the desktop site by default and flips already-live views immediately.
    pub fn set_android_desktop_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.android_desktop_mode = enabled;
        let live: Vec<TabId> = self
            .data
            .tabs
            .keys()
            .copied()
            .filter(|&tid| self.engine.is_view_live(tid))
            .collect();
        for tid in live {
            self.engine.set_desktop_mode(tid, enabled);
        }
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn set_android_webview_debugging(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.android_webview_debugging = enabled;
        self.engine.set_webview_debugging(enabled);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn set_game_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.game_mode = enabled;
        if !enabled {
            self.apply_game_mode(false);
        }
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Toggles Auto Peek and pushes the flag into already-open pages (no reload needed).
    pub fn set_auto_peek_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.auto_peek_enabled = enabled;
        let js = format!("window.__arcAutoPeek = {enabled};");
        let live: Vec<TabId> = self
            .data
            .tabs
            .keys()
            .copied()
            .filter(|&tid| self.engine.is_view_live(tid))
            .collect();
        for tid in live {
            self.engine.execute_script(tid, &js);
        }
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Watches for games every two seconds (see `game_mode`).
    pub fn start_game_mode_monitor(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut detector = crate::game_mode::Detector::default();
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if !this.data.game_mode {
                        detector.forget();
                        if this.data.game_running {
                            this.apply_game_mode(false);
                            cx.notify();
                        }
                        return;
                    }
                    let running = detector.poll();
                    if running != this.data.game_running {
                        this.apply_game_mode(running);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_game_mode(&mut self, running: bool) {
        if std::mem::replace(&mut self.data.game_running, running) != running {
            self.engine.set_game_running(running);
        }
    }

    pub fn set_cpu_core_limit(&mut self, cores: u32, cx: &mut Context<Self>) {
        self.data.cpu_core_limit = cores;
        crate::game_mode::apply_cpu_limits(self.data.cpu_core_limit, self.data.cpu_usage_cap_pct);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn set_cpu_usage_cap_pct(&mut self, pct: u8, cx: &mut Context<Self>) {
        self.data.cpu_usage_cap_pct = pct;
        crate::game_mode::apply_cpu_limits(self.data.cpu_core_limit, self.data.cpu_usage_cap_pct);
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Navigates back in `tab_id`, seamlessly stepping through preserved pre-suspension history.
    pub fn go_back(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        if self.peek_sessions.contains_key(&tab_id) {
            self.engine.go_back(tab_id);
            return;
        }
        let can_engine = {
            let Some(tab) = self.data.tabs.get(&tab_id) else {
                return;
            };
            tab.can_engine_go_back()
        };
        if can_engine && self.engine.can_go_back(tab_id) {
            self.engine.go_back(tab_id);
            return;
        }
        let stepped_url = self.data.tabs.get_mut(&tab_id).and_then(|tab| {
            let entry = tab.step_history_back()?;
            tab.is_loading = true;
            tab.last_active_at = Utc::now();
            Some(entry.url)
        });
        if let Some(target_url) = stepped_url {
            let has_view = self.engine.has_view(tab_id);
            let init_script = self.build_init_script_for_url(&target_url);
            self.engine.update_init_script(tab_id, &init_script);
            self.mark_dirty(cx);
            if has_view {
                self.engine.navigate(tab_id, &target_url);
            } else {
                self.ensure_visible_views_created();
            }
            cx.notify();
        } else if self.engine.can_go_back(tab_id) {
            self.engine.go_back(tab_id);
        }
    }

    /// Navigates forward in `tab_id`, seamlessly stepping through preserved history when needed.
    pub fn go_forward(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        if self.peek_sessions.contains_key(&tab_id) {
            self.engine.go_forward(tab_id);
            return;
        }
        let can_engine = {
            let Some(tab) = self.data.tabs.get(&tab_id) else {
                return;
            };
            tab.can_engine_go_forward()
        };
        if can_engine && self.engine.can_go_forward(tab_id) {
            self.engine.go_forward(tab_id);
            return;
        }
        let stepped_url = self.data.tabs.get_mut(&tab_id).and_then(|tab| {
            let entry = tab.step_history_forward()?;
            tab.is_loading = true;
            tab.last_active_at = Utc::now();
            Some(entry.url)
        });
        if let Some(target_url) = stepped_url {
            let has_view = self.engine.has_view(tab_id);
            let init_script = self.build_init_script_for_url(&target_url);
            self.engine.update_init_script(tab_id, &init_script);
            self.mark_dirty(cx);
            if has_view {
                self.engine.navigate(tab_id, &target_url);
            } else {
                self.ensure_visible_views_created();
            }
            cx.notify();
        } else if self.engine.can_go_forward(tab_id) {
            self.engine.go_forward(tab_id);
        }
    }

    pub fn open_url_in_new_tab(&mut self, url: String, activate: bool, cx: &mut Context<Self>) {
        if url.trim().to_ascii_lowercase().starts_with("arona://sync") {
            self.apply_sync_pairing(&url, cx);
            return;
        }
        let resolved = if url.trim().to_ascii_lowercase().starts_with("view-source:") {
            url.trim().to_owned()
        } else {
            resolve_input(&url, &self.data.active_profile().search_engine)
        };
        let is_arona_internal = resolved.to_ascii_lowercase().starts_with("arona://")
            || arona_core::url_util::is_internal_page_url(&resolved);
        let mut air_traffic_toast: Option<String> = None;
        if !is_arona_internal
            && let Some(target_space) = self.data.match_air_traffic_space(&resolved)
            && target_space != self.data.active_space_id
        {
            let space_name = self
                .data
                .spaces
                .iter()
                .find(|s| s.id == target_space)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "Space".to_owned());
            self.switch_space(target_space, cx);
            air_traffic_toast = Some(format!("Air Traffic routed to {space_name}"));
        }
        let is_settings = arona_core::url_util::is_settings_url(&resolved);
        let is_downloads = arona_core::url_util::is_downloads_url(&resolved);
        let title = display_host(&resolved);
        let tid = self.data.open_tab_in_active_space(resolved, title, activate);
        // Middle-click / background tabs append below existing Today tabs instead of pushing to the top.
        if !activate
            && let Some(space) = self.data.active_space_mut()
            && let Some(pos) = space.today.iter().position(|&id| id == tid)
        {
            space.today.remove(pos);
            space.today.push(tid);
        }
        if activate {
            self.record_mru(tid);
            self.settings_page_open = is_settings;
            self.downloads_page_open = is_downloads;
            if !is_settings {
                self.revealed_password_ids.clear();
            }
        }
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        if let Some(msg) = air_traffic_toast {
            self.show_toast(msg, cx);
        } else {
            cx.notify();
        }
    }

    /// Creates and activates a Today tab showing the minimalist Arona New Tab Page.
    pub fn open_new_tab_page(&mut self, cx: &mut Context<Self>) {
        let tid = self.data.open_tab_in_active_space(
            "arona://newtab".to_owned(),
            "New Tab".to_owned(),
            true,
        );
        self.record_mru(tid);
        self.settings_page_open = false;
        self.downloads_page_open = false;
        self.new_tab_focus_pending = true;
        self.revealed_password_ids.clear();
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        cx.notify();
    }

    pub fn navigate_active_tab(&mut self, raw_input: String, cx: &mut Context<Self>) {
        if raw_input.trim().to_ascii_lowercase().starts_with("arona://sync") {
            self.apply_sync_pairing(&raw_input, cx);
            return;
        }
        let resolved = resolve_input(&raw_input, &self.data.active_profile().search_engine);
        let is_settings = arona_core::url_util::is_settings_url(&resolved);
        let is_downloads = arona_core::url_util::is_downloads_url(&resolved);
        self.settings_page_open = is_settings;
        self.downloads_page_open = is_downloads;
        if !is_settings {
            self.revealed_password_ids.clear();
        }
        if let Some(tab_id) = self.data.active_tab_id() {
            self.zoom_badge_visible = false;
            self.record_mru(tab_id);
            let had_view = self.engine.has_view(tab_id);
            let is_internal = arona_core::url_util::is_internal_page_url(&resolved);
            if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
                tab.url = resolved.clone();
                tab.title = display_host(&resolved);
                tab.is_loading = !is_internal;
                tab.last_active_at = Utc::now();
            }
            self.mark_dirty(cx);
            if is_internal {
                self.engine.close_view(tab_id);
                if arona_core::url_util::is_new_tab_url(&resolved) {
                    self.new_tab_focus_pending = true;
                }
            } else {
                self.ensure_visible_views_created();
                if had_view {
                    self.engine.navigate(tab_id, &resolved);
                }
                self.engine.focus_view(tab_id);
            }
            cx.notify();
        } else {
            self.open_url_in_new_tab(resolved, true, cx);
        }
    }

    pub fn activate_tab(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        // D1: clicking a popped-out tab in the sidebar focuses its float window without docking.
        if self.is_popout_tab(tab_id) {
            self.focus_pip_window(cx);
            return;
        }
        let prev_space = self.data.active_space_id;
        let prev_tab = self.data.active_tab_id();
        self.zap_mode_active = false;
        self.zoom_badge_visible = false;
        self.hover_link_url = None;
        self.data.activate_tab(tab_id);
        self.record_mru(tab_id);
        self.auto_pip_on_switch(prev_tab, tab_id, cx);
        let active_url = self
            .data
            .active_tab()
            .map(|t| t.url.clone())
            .unwrap_or_default();
        self.settings_page_open = arona_core::url_util::is_settings_url(&active_url);
        self.downloads_page_open = arona_core::url_util::is_downloads_url(&active_url);
        if !self.settings_page_open {
            self.revealed_password_ids.clear();
        }
        if self.data.active_space_id != prev_space {
            self.sync_adblock_to_engine(cx);
            }
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        if !arona_core::url_util::is_internal_page_url(&active_url) {
            self.engine.focus_view(tab_id);
        }
        cx.notify();
    }

    pub fn close_tab(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        self.close_tab_inner(tab_id, true, cx);
    }

    /// Closes `tab_id` without swapping to another open tab (lands on New Tab Page if active).
    pub fn close_tab_without_switching(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        self.close_tab_inner(tab_id, false, cx);
    }

    /// First launch only: opens the full-window setup page (mode question, then basics).
    pub fn start_first_run_setup(&mut self, cx: &mut Context<Self>) {
        if self.data.setup_completed {
            return;
        }
        let Some(url) = first_run_setup_url() else {
            return;
        };
        // Reuse the setup tab left over from an interrupted first run.
        let existing = self.data.tabs.values().find(|t| t.url == url).map(|t| t.id);
        let tid = match existing {
            Some(tid) => {
                self.data.activate_tab(tid);
                tid
            }
            None => self
                .data
                .open_tab_in_active_space(url, "Welcome".to_owned(), true),
        };
        self.setup_tab = Some(tid);
        self.settings_page_open = false;
        self.downloads_page_open = false;
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        cx.notify();
    }

    /// Applies the setup page's choices. Ignored unless it comes from the setup tab, since any
    /// page can post bridge messages.
    pub(super) fn finish_first_run_setup(
        &mut self,
        tab_id: TabId,
        c: arona_engine::SetupChoices,
        cx: &mut Context<Self>,
    ) {
        let expected_url = first_run_setup_url();
        let current_url = self.data.tabs.get(&tab_id).map(|t| t.url.as_str());
        if self.setup_tab != Some(tab_id)
            || expected_url.is_none()
            || current_url != expected_url.as_deref()
        {
            return;
        }
        self.setup_tab = None;
        let d = &mut self.data;
        d.setup_completed = true;
        d.retard_mode = c.retard_mode;
        d.search_suggestions = c.search_suggestions;
        d.auto_pip = c.auto_pip;
        d.adblock_extra.cosmetic_filtering = c.cosmetic_filtering;
        d.adblock_extra.block_popups = c.block_popups;
        d.adblock_extra.youtube_ad_blocking = c.youtube_ad_blocking;
        let engine = arona_core::SearchEngine::presets()
            .into_iter()
            .find(|e| e.label() == c.search_engine);
        let pid = d.active_profile().id;
        if let Some(p) = d.profile_mut(pid) {
            p.adblock_enabled = c.adblock;
            if let Some(engine) = engine {
                p.search_engine = engine;
            }
        }
        if let Some(theme) = arona_core::SpaceTheme::presets()
            .into_iter()
            .find(|t| t.name == c.theme)
            && let Some(space) = d.active_space_mut()
        {
            space.theme.replace_keeping_pins(theme);
        }
        if let Some((icon_id, _)) = arona_core::model::APP_ICON_PRESETS
            .iter()
            .find(|(id, _)| *id == c.app_icon.trim())
        {
            d.app_icon = (*icon_id).to_owned();
        }
        crate::popup_frame::apply_window_icon_preset(
            self.main_hwnd,
            self.data.effective_app_icon(),
        );
        self.set_spellcheck_enabled(c.spellcheck, cx);
        self.sync_adblock_to_engine(cx);
        self.apply_site_controls_to_open_tabs();
        self.close_tab_inner(tab_id, true, cx);
        self.mark_dirty(cx);
        if c.open_import {
            self.open_settings_page(Some(SettingsSection::Import), cx);
        }
        self.show_toast(
            if c.retard_mode {
                "Welcome to Arona! Retard-mode engaged"
            } else {
                "Welcome to Arona!"
            },
            cx,
        );
    }

    /// Drops a closed tab's per-tab adblock stats (blocked counter).
    pub(super) fn clear_tab_runtime_stats(&mut self, tab_id: TabId) {
        self.tab_blocked_counts.remove(&tab_id);
    }

    pub(super) fn close_tab_inner(&mut self, tab_id: TabId, switch_fallback: bool, cx: &mut Context<Self>) {
        if self.is_pip_tab(tab_id) {
            self.close_pip(cx);
        }
        if self
            .pending_password_save
            .as_ref()
            .is_some_and(|p| p.tab_id == tab_id)
        {
            self.pending_password_save = None;
        }
        let outcome = if switch_fallback {
            self.data.close_tab(tab_id)
        } else {
            self.data.close_tab_without_switching(tab_id)
        };
        match outcome {
            CloseTabOutcome::ArchivedToday(closed_id) | CloseTabOutcome::Removed(closed_id) => {
                self.mru_tabs.retain(|&id| id != closed_id);
                self.clear_tab_runtime_stats(closed_id);
                self.engine.close_view(closed_id);
                self.mark_dirty(cx);
                self.ensure_visible_views_created();
                self.show_toast("Tab closed (Ctrl+Shift+T to reopen)", cx);
            }
            CloseTabOutcome::SwitchedAwayFromPersistent => {
                self.mru_tabs.retain(|&id| id != tab_id);
                self.clear_tab_runtime_stats(tab_id);
                let was_open = self.engine.has_view(tab_id);
                self.engine.close_view(tab_id);
                self.mark_dirty(cx);
                self.ensure_visible_views_created();
                if was_open {
                    self.show_toast("Closed tab (kept in Favorites / Pinned)", cx);
                } else {
                    cx.notify();
                }
            }
            CloseTabOutcome::NotFound => {}
        }
        self.settings_page_open = self
            .data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_settings_url(&t.url));
        self.downloads_page_open = self
            .data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_downloads_url(&t.url));
        self.sync_adblock_to_engine(cx);
    }

    pub fn reopen_last_archived(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.data.reopen_last_archived() {
            self.activate_restored_tab(id, cx);
        } else {
            self.show_toast("No closed tabs to reopen", cx);
        }
    }

    pub fn restore_archived_tab(&mut self, archived_id: uuid::Uuid, cx: &mut Context<Self>) {
        if let Some(id) = self.data.restore_archived(archived_id) {
            self.activate_restored_tab(id, cx);
        } else {
            self.show_toast("Archived tab is no longer available", cx);
        }
    }

    fn activate_restored_tab(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.record_mru(id);
        self.settings_page_open = self
            .data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_settings_url(&t.url));
        self.downloads_page_open = self
            .data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_downloads_url(&t.url));
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        self.engine.focus_view(id);
        cx.notify();
    }

    pub fn save_session_snapshot(&mut self, cx: &mut Context<Self>) {
        if let Some(snap) = self.data.save_session_snapshot(None) {
            let count = snap.urls.len();
            let name = snap.name;
            self.mark_dirty(cx);
            self.show_toast(format!("Saved session \"{name}\" ({count} tabs)"), cx);
        } else {
            self.show_toast("No tabs to snapshot", cx);
        }
    }

    pub fn restore_last_session_snapshot(&mut self, cx: &mut Context<Self>) {
        if let Some((name, created)) = self.data.restore_last_session_snapshot() {
            let count = created.len();
            for id in &created {
                self.record_mru(*id);
            }
            if let Some(&last) = created.last() {
                self.engine.focus_view(last);
            }
            self.settings_page_open = self
                .data
                .active_tab()
                .is_some_and(|t| arona_core::url_util::is_settings_url(&t.url));
            self.downloads_page_open = self
                .data
                .active_tab()
                .is_some_and(|t| arona_core::url_util::is_downloads_url(&t.url));
            self.mark_dirty(cx);
            self.ensure_visible_views_created();
            self.show_toast(format!("Restored \"{name}\" ({count} tabs)"), cx);
            cx.notify();
        } else {
            self.show_toast("No saved session snapshot", cx);
        }
    }

    pub fn clear_today_tabs(&mut self, cx: &mut Context<Self>) {
        let space_id = self.data.active_space_id;
        let removed = self.data.clear_today_tabs(space_id);
        let count = removed.len();
        for id in removed {
            self.mru_tabs.retain(|&x| x != id);
            self.clear_tab_runtime_stats(id);
            self.engine.close_view(id);
        }
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        if count > 0 {
            self.show_toast(format!("Cleared {count} Today tab(s)"), cx);
        } else {
            self.show_toast("No Today tabs to clear", cx);
        }
    }

    pub fn pin_tab(&mut self, tab_id: TabId, folder_id: Option<FolderId>, cx: &mut Context<Self>) {
        self.data.pin_tab(tab_id, folder_id);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn unpin_tab(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        self.data.unpin_tab(tab_id);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn promote_to_favorite(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        self.data.promote_to_favorite(tab_id);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn demote_favorite(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        self.data.demote_favorite(tab_id);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn promote_to_favorite_at(
        &mut self,
        tab_id: TabId,
        before_tab: Option<TabId>,
        cx: &mut Context<Self>,
    ) {
        self.data.promote_to_favorite_at(tab_id, before_tab);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn move_tab_to_pinned(
        &mut self,
        tab_id: TabId,
        folder_id: Option<FolderId>,
        before_tab: Option<TabId>,
        cx: &mut Context<Self>,
    ) {
        self.data.move_tab_to_pinned(tab_id, folder_id, before_tab);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn move_tab_to_today(
        &mut self,
        tab_id: TabId,
        before_tab: Option<TabId>,
        cx: &mut Context<Self>,
    ) {
        self.data.move_tab_to_today(tab_id, before_tab);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn reset_pinned_to_origin(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        let was_live = self.engine.is_view_live(tab_id);
        let prev_url = self
            .data
            .tabs
            .get(&tab_id)
            .map(|t| t.url.clone())
            .unwrap_or_default();
        if let Some(origin) = self.data.reset_pinned_tab_to_origin(tab_id) {
            self.zap_mode_active = false;
            self.data.activate_tab(tab_id);
            self.ensure_visible_views_created();
            if was_live && prev_url.trim_end_matches('/') == origin.trim_end_matches('/') {
                self.engine.reload(tab_id);
            } else {
                self.engine.navigate(tab_id, &origin);
            }
            self.engine.focus_view(tab_id);
            self.mark_dirty(cx);
            cx.notify();
        }
    }

    pub fn toggle_split_with_tab(&mut self, tab_id: Option<TabId>, cx: &mut Context<Self>) {
        self.settings_page_open = false;
        self.downloads_page_open = false;
        self.revealed_password_ids.clear();
        self.data.toggle_split_with_tab(tab_id);
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        cx.notify();
    }

    pub fn open_url_in_split(&mut self, raw_url: String, cx: &mut Context<Self>) {
        let resolved = resolve_input(&raw_url, &self.data.active_profile().search_engine);
        let title = display_host(&resolved);
        let tid = self.data.open_tab_in_active_space(resolved, title, false);
        self.settings_page_open = false;
        self.downloads_page_open = false;
        self.revealed_password_ids.clear();
        self.data.toggle_split_with_tab(Some(tid));
        self.record_mru(tid);
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        cx.notify();
    }

    pub fn switch_space(&mut self, space_id: SpaceId, cx: &mut Context<Self>) {
        self.close_inline_peek(cx);
        self.zap_mode_active = false;
        self.zoom_badge_visible = false;
        self.data.switch_space(space_id);
        if let Some(active_id) = self.data.active_tab_id() {
            self.record_mru(active_id);
        }
        let active_url = self
            .data
            .active_tab()
            .map(|t| t.url.clone())
            .unwrap_or_default();
        self.settings_page_open = arona_core::url_util::is_settings_url(&active_url);
        self.downloads_page_open = arona_core::url_util::is_downloads_url(&active_url);
        self.sync_adblock_to_engine(cx);
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        cx.notify();
    }

    pub fn cycle_space(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.close_inline_peek(cx);
        self.zap_mode_active = false;
        self.zoom_badge_visible = false;
        self.data.cycle_space(delta);
        if let Some(active_id) = self.data.active_tab_id() {
            self.record_mru(active_id);
        }
        let active_url = self
            .data
            .active_tab()
            .map(|t| t.url.clone())
            .unwrap_or_default();
        self.settings_page_open = arona_core::url_util::is_settings_url(&active_url);
        self.downloads_page_open = arona_core::url_util::is_downloads_url(&active_url);
        self.sync_adblock_to_engine(cx);
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        cx.notify();
    }

    pub fn create_space(&mut self, name: String, icon: String, cx: &mut Context<Self>) {
        let presets = SpaceTheme::presets();
        let theme = presets[self.data.spaces.len() % presets.len()].clone();
        let pid = self.data.active_profile().id;
        self.data.create_space(name, icon, pid, theme);
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        cx.notify();
    }

    /// Removes `space_id` if another Space remains, closing its WebView2 controllers.
    pub fn delete_space(&mut self, space_id: SpaceId, cx: &mut Context<Self>) {
        match self.data.delete_space(space_id) {
            DeleteSpaceOutcome::Deleted {
                name,
                removed_tabs,
                active_space_changed,
            } => {
                for tid in &removed_tabs {
                    self.mru_tabs.retain(|&id| id != *tid);
                    self.clear_tab_runtime_stats(*tid);
                    self.engine.close_view(*tid);
                }
                if self
                    .pending_password_save
                    .as_ref()
                    .is_some_and(|p| removed_tabs.contains(&p.tab_id))
                {
                    self.pending_password_save = None;
                }
                if active_space_changed {
                    self.zap_mode_active = false;
                    self.sync_adblock_to_engine(cx);
                            }
                self.ensure_visible_views_created();
                self.push_autofill_candidates_all_visible();
                self.mark_dirty(cx);
                self.show_toast(format!("Removed Space \"{name}\""), cx);
            }
            DeleteSpaceOutcome::CannotDeleteLastSpace => {
                self.show_toast("Cannot remove the last Space", cx);
            }
            DeleteSpaceOutcome::NotFound => {}
        }
    }

    /// Removes `profile_id` if another Profile remains, reassigning Spaces/Tabs to a fallback Profile.
    pub fn delete_profile(&mut self, profile_id: ProfileId, cx: &mut Context<Self>) {
        match self.data.delete_profile(profile_id) {
            DeleteProfileOutcome::Deleted {
                name,
                reassigned_tabs,
                ..
            } => {
                for tid in &reassigned_tabs {
                    self.clear_tab_runtime_stats(*tid);
                    self.engine.close_view(*tid);
                }
                self.sync_adblock_to_engine(cx);
                self.ensure_visible_views_created();
                self.push_autofill_candidates_all_visible();
                self.mark_dirty(cx);
                self.show_toast(format!("Removed Profile \"{name}\""), cx);
            }
            DeleteProfileOutcome::CannotDeleteLastProfile => {
                self.show_toast("Cannot remove the last Profile", cx);
            }
            DeleteProfileOutcome::NotFound => {}
        }
    }

    /// Registers a `BrowserWindow` host HWND/handle pair in multi-window tracking.
    pub fn register_browser_window(
        &mut self,
        window_id: WindowId,
        hwnd: Option<ParentWindowHandle>,
        handle: AnyWindowHandle,
    ) {
        self.window_hosts.insert(window_id, (hwnd, handle));
        if self.main_window_handle.is_none() {
            self.main_window_handle = Some(handle);
            self.main_hwnd = hwnd;
        }
    }

    /// Unregisters a closing `BrowserWindow`, reassigning the primary host & reparenting live views.
    pub fn unregister_browser_window(&mut self, window_id: WindowId) {
        self.window_hosts.remove(&window_id);
        if self.main_window_handle.map(|h| h.window_id()) == Some(window_id) {
            if let Some((_, &(next_hwnd, next_handle))) = self.window_hosts.iter().next() {
                self.main_window_handle = Some(next_handle);
                self.main_hwnd = next_hwnd;
                if let Some(h) = next_hwnd {
                    for tid in self.data.visible_tab_ids() {
                        if self.engine.has_view(tid) {
                            self.engine.reparent_view(tid, h);
                        }
                    }
                    for &tid in self.data.tabs.keys() {
                        if self.engine.has_view(tid) {
                            self.engine.reparent_view(tid, h);
                        }
                    }
                }
            } else {
                self.main_window_handle = None;
                self.main_hwnd = None;
            }
        } else if let Some(h) = self.main_hwnd {
            for &tid in self.data.tabs.keys() {
                if self.engine.has_view(tid) {
                    self.engine.reparent_view(tid, h);
                }
            }
        }
    }

    /// Updates the currently focused `BrowserWindow` host and reparents visible views in multi-window mode.
    pub fn set_focused_browser_window(
        &mut self,
        window_id: WindowId,
        hwnd: Option<ParentWindowHandle>,
        handle: AnyWindowHandle,
        bounds: Option<Bounds<Pixels>>,
        display_bounds: Option<Bounds<Pixels>>,
    ) {
        self.window_hosts.insert(window_id, (hwnd, handle));
        self.main_window_handle = Some(handle);
        self.main_hwnd = hwnd;
        self.main_window_bounds = bounds.or(self.main_window_bounds);
        if display_bounds.is_some() {
            self.main_display_bounds = display_bounds;
        }
        if self.window_hosts.len() > 1
            && let Some(h) = hwnd
        {
            for tid in self.data.visible_tab_ids() {
                if self.engine.has_view(tid) && !self.is_pip_tab(tid) {
                    self.engine.reparent_view(tid, h);
                }
            }
        }
    }

    /// Synchronizes Win32 visibility of WebView2/CEF child views hosted by `hwnd`.
    pub fn sync_window_visibility(&mut self, hwnd: ParentWindowHandle, hidden: bool) {
        self.engine.set_window_hidden_for(hwnd, hidden);
    }

    /// Opens an additional independent `BrowserWindow` sharing `BrowserController`.
    pub fn open_new_browser_window(&mut self, cx: &mut Context<Self>) {
        let (display_id, anchor_bounds, display_bounds) = self.cached_anchor_bounds();
        cx.spawn(async move |this, cx| {
            let _ = cx.update(|cx| {
                let Some(ctrl) = this.upgrade() else {
                    return;
                };
                let bounds = if let Some(parent_bounds) = anchor_bounds {
                    let mut w = f32::from(parent_bounds.size.width).max(900.0);
                    let mut h = f32::from(parent_bounds.size.height).max(640.0);
                    if let Some(d) = display_bounds {
                        w = w.min((f32::from(d.size.width) - 16.0).max(900.0));
                        h = h.min((f32::from(d.size.height) - 16.0).max(640.0));
                    }
                    clamp_bounds_to_display(
                        Bounds {
                            origin: point(
                                parent_bounds.origin.x + px(32.),
                                parent_bounds.origin.y + px(32.),
                            ),
                            size: size(px(w), px(h)),
                        },
                        display_bounds,
                    )
                } else {
                    Bounds::centered(display_id, size(px(1280.), px(820.)), cx)
                };

                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Arona".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_min_size: Some(size(px(800.), px(540.))),
                    #[cfg(target_os = "windows")]
                    windows_window_background: gpui::WindowsWindowBackground::Transparent,
                    display_id,
                    focus: true,
                    show: true,
                    ..Default::default()
                };

                crate::open_registered_browser_window(ctrl.clone(), options, cx);
            });
        })
        .detach();
    }

    /// Moves `tab_id` into `target_space_id`, resetting its renderer view if the Profile changed.
    pub fn move_tab_to_space(
        &mut self,
        tab_id: TabId,
        target_space_id: SpaceId,
        cx: &mut Context<Self>,
    ) {
        let old_profile_id = self.data.tabs.get(&tab_id).map(|t| t.profile_id);
        let Some((target_profile_id, target_space_name)) = self
            .data
            .spaces
            .iter()
            .find(|s| s.id == target_space_id)
            .map(|s| (s.profile_id, s.name.clone()))
        else {
            return;
        };
        if !self.data.move_tab_to_space(tab_id, target_space_id) {
            return;
        }
        if old_profile_id.is_some_and(|old| old != target_profile_id) {
            self.engine.close_view(tab_id);
        }
        self.settings_page_open = self
            .data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_settings_url(&t.url));
        self.downloads_page_open = self
            .data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_downloads_url(&t.url));
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        self.show_toast(format!("Moved tab to {target_space_name}"), cx);
    }

    /// Switches to or opens an `arona://easels` tab in the active Space.
    pub fn open_easels_page(&mut self, cx: &mut Context<Self>) {
        self.open_native_page_tab(EASELS_URL, "Easels", arona_core::url_util::is_easels_url, cx);
    }

    /// Switches to or opens an `arona://history` tab in the active Space.
    pub fn open_history_page(&mut self, cx: &mut Context<Self>) {
        self.open_native_page_tab(HISTORY_URL, "History", arona_core::url_util::is_history_url, cx);
    }

    /// Switches to an existing Today tab matching `is_page`, or opens `url` as a new one.
    pub(super) fn open_native_page_tab(
        &mut self,
        url: &str,
        title: &str,
        is_page: fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) {
        let existing_tab = self.data.active_space().and_then(|space| {
            space
                .today
                .iter()
                .copied()
                .find(|tid| self.data.tabs.get(tid).is_some_and(|t| is_page(&t.url)))
        });
        let tid = if let Some(tid) = existing_tab {
            self.data.activate_tab(tid);
            tid
        } else {
            let tid = self.data.open_tab_in_active_space(url.to_owned(), title.to_owned(), true);
            self.data.activate_tab(tid);
            tid
        };
        self.record_mru(tid);
        self.settings_page_open = false;
        self.downloads_page_open = false;
        self.active_drawer = None;
        self.zap_mode_active = false;
        self.revealed_password_ids.clear();
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        cx.notify();
    }

    pub fn create_easel(&mut self, title: String, cx: &mut Context<Self>) -> EaselId {
        let id = self.data.create_easel(title);
        self.mark_dirty(cx);
        self.show_toast("Created Easel board", cx);
        id
    }

    pub fn delete_easel(&mut self, id: EaselId, cx: &mut Context<Self>) {
        if self.data.delete_easel(id) {
            self.mark_dirty(cx);
            self.show_toast("Deleted Easel board", cx);
        }
    }

    pub fn add_easel_card(&mut self, easel_id: EaselId, card: EaselCard, cx: &mut Context<Self>) {
        if self.data.add_easel_card(easel_id, card) {
            self.mark_dirty(cx);
            self.show_toast("Added card to Easel", cx);
        }
    }

    pub fn delete_easel_card(
        &mut self,
        easel_id: EaselId,
        card_id: EaselCardId,
        cx: &mut Context<Self>,
    ) {
        if self.data.delete_easel_card(easel_id, card_id) {
            self.mark_dirty(cx);
            cx.notify();
        }
    }

    pub fn add_air_traffic_rule(
        &mut self,
        pattern: String,
        target_space_id: SpaceId,
        cx: &mut Context<Self>,
    ) {
        let trimmed = pattern.trim().to_owned();
        if trimmed.is_empty() {
            self.show_toast("Enter a domain or URL pattern first", cx);
            return;
        }
        self.data.add_air_traffic_rule(trimmed.clone(), target_space_id);
        self.mark_dirty(cx);
        let space_name = self
            .data
            .spaces
            .iter()
            .find(|s| s.id == target_space_id)
            .map(|s| s.name.as_str())
            .unwrap_or("Space");
        self.show_toast(format!("Added Air Traffic rule \"{trimmed}\" for {space_name}"), cx);
    }

    pub fn remove_air_traffic_rule(&mut self, id: AirTrafficRuleId, cx: &mut Context<Self>) {
        if self.data.remove_air_traffic_rule(id) {
            self.mark_dirty(cx);
            self.show_toast("Removed Air Traffic rule", cx);
        }
    }

    pub fn toggle_air_traffic_rule(&mut self, id: AirTrafficRuleId, cx: &mut Context<Self>) {
        if self.data.toggle_air_traffic_rule(id) {
            self.mark_dirty(cx);
            cx.notify();
        }
    }

    /// Restores keyboard focus to the active webview when an internal page isn't displayed.
    pub fn restore_active_tab_focus(&self) {
        if self.settings_page_open || self.downloads_page_open {
            return;
        }
        if let Some(tab) = self.data.active_tab()
            && !arona_core::url_util::is_internal_page_url(&tab.url)
        {
            self.engine.focus_view(tab.id);
        }
    }

    /// Opens or steps the floating MRU visual tab switcher popup (`Ctrl+Tab` / `Ctrl+Shift+Tab`).
    pub fn open_or_step_tab_switcher(&mut self, delta: isize, cx: &mut Context<Self>) {
        if cfg!(target_os = "android")
            && let Some(InlineOverlay::TabSwitcher(view)) = self.inline_overlay.clone()
        {
            view.update(cx, |win, cx| win.step(delta, cx));
            return;
        }
        if let Some(handle) = self.tab_switcher_window
            && matches!(
                handle.update(cx, |win, window, cx| {
                    if win.is_closing() {
                        return false;
                    }
                    win.step(delta, cx);
                    window.activate();
                    true
                }),
                Ok(true)
            )
        {
            return;
        }
        self.tab_switcher_window = None;
        if self.tab_switcher_opening {
            self.tab_switcher_pending_delta += delta;
            return;
        }
        self.tab_switcher_opening = true;
        self.tab_switcher_pending_delta = 0;

        let active_tab_id = self.data.active_tab_id();
        let mut seen: HashSet<TabId> = HashSet::new();
        let mut ordered_ids: Vec<TabId> = Vec::new();

        for &tid in &self.mru_tabs {
            if self.data.tabs.contains_key(&tid) && seen.insert(tid) {
                ordered_ids.push(tid);
            }
        }

        for space in &self.data.spaces {
            if let Some(tid) = space.active_tab
                && self.data.tabs.contains_key(&tid)
                && seen.insert(tid)
            {
                ordered_ids.push(tid);
            }
            for &tid in &space.today {
                if self.data.tabs.contains_key(&tid) && seen.insert(tid) {
                    ordered_ids.push(tid);
                }
            }
            let mut pinned_ids = Vec::new();
            space.collect_pinned_tab_ids(&mut pinned_ids);
            for tid in pinned_ids {
                if self.data.tabs.contains_key(&tid)
                    && self.engine.has_view(tid)
                    && seen.insert(tid)
                {
                    ordered_ids.push(tid);
                }
            }
        }

        for &tid in self.data.tabs.keys() {
            if self.engine.has_view(tid) && seen.insert(tid) {
                ordered_ids.push(tid);
            }
        }

        let items: Vec<crate::tab_switcher::TabSwitcherItem> = ordered_ids
            .into_iter()
            .filter_map(|tid| {
                let tab = self.data.tabs.get(&tid)?;
                let space = self
                    .data
                    .active_space()
                    .into_iter()
                    .chain(self.data.spaces.iter())
                    .find(|s| s.today.contains(&tid) || s.contains_pinned_tab(tid))
                    .or_else(|| {
                        self.data
                            .active_space()
                            .filter(|s| s.profile_id == tab.profile_id)
                    })
                    .or_else(|| {
                        self.data
                            .spaces
                            .iter()
                            .find(|s| s.profile_id == tab.profile_id)
                    })
                    .or_else(|| self.data.active_space());
                Some(crate::tab_switcher::TabSwitcherItem {
                    tab_id: tid,
                    space_id: space.map(|s| s.id).unwrap_or(self.data.active_space_id),
                    space_name: space
                        .map(|s| s.name.clone())
                        .unwrap_or_else(|| "Space".to_owned()),
                    space_accent: space.map(|s| s.theme.accent).unwrap_or(0x6c8cff),
                    title: tab.display_title().to_owned(),
                    host: display_host(&tab.url),
                    is_active: active_tab_id == Some(tid),
                    is_playing_audio: tab.is_playing_audio,
                    favicon: self.favicon_for_url(&tab.url),
                })
            })
            .collect();

        if items.len() <= 1 {
            self.tab_switcher_opening = false;
            self.tab_switcher_pending_delta = 0;
            self.show_toast("No other open tabs", cx);
            return;
        }

        let initial_index = if delta >= 0 { 1 } else { items.len() - 1 };
        if cfg!(target_os = "android") {
            self.tab_switcher_opening = false;
            self.dismiss_inline_overlay(cx);
            self.show_inline_overlay(cx, move |ctrl, window, cx| {
                InlineOverlay::TabSwitcher(cx.new(|cx| {
                    crate::tab_switcher::TabSwitcherWindow::new(ctrl, items, initial_index, true, window, cx)
                }))
            });
            return;
        }
        let host_bounds = self.main_window_bounds.unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let _ = cx.update(|cx| {
                let Some(ctrl_entity) = this.upgrade() else {
                    return;
                };
                let task = crate::tab_switcher::open_tab_switcher(
                    ctrl_entity.clone(),
                    items,
                    initial_index,
                    host_bounds,
                    cx,
                );
                crate::popup_frame::when_open(task, cx, move |handle, cx| {
                    let extra = ctrl_entity.update(cx, |ctrl, _| {
                        ctrl.tab_switcher_opening = false;
                        ctrl.tab_switcher_window = handle;
                        std::mem::take(&mut ctrl.tab_switcher_pending_delta)
                    });
                    if extra != 0
                        && let Some(h) = handle
                    {
                        let _ = h.update(cx, |win, window, cx| {
                            win.step(extra, cx);
                            window.activate();
                        });
                    }
                });
            });
        })
        .detach();
    }

    /// Switches across any Space to `tab_id`, syncing theme/adblock, MRU order, and live views.
    pub fn switch_to_tab_any_space(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        self.tab_switcher_window = None;
        self.tab_switcher_opening = false;
        self.tab_switcher_pending_delta = 0;
        self.zoom_badge_visible = false;
        let Some(tab) = self.data.tabs.get(&tab_id).cloned() else {
            return;
        };
        let target_space = self
            .data
            .active_space()
            .into_iter()
            .chain(self.data.spaces.iter())
            .find(|s| s.today.contains(&tab_id) || s.contains_pinned_tab(tab_id))
            .map(|s| s.id)
            .or_else(|| {
                if self.data.active_profile().id == tab.profile_id {
                    Some(self.data.active_space_id)
                } else {
                    self.data
                        .spaces
                        .iter()
                        .find(|s| s.profile_id == tab.profile_id)
                        .map(|s| s.id)
                }
            });
        let prev_space = self.data.active_space_id;
        if let Some(sid) = target_space
            && sid != prev_space
        {
            self.data.switch_space(sid);
        }
        self.zap_mode_active = false;
        self.data.activate_tab(tab_id);
        self.record_mru(tab_id);
        let active_url = self
            .data
            .active_tab()
            .map(|t| t.url.clone())
            .unwrap_or_default();
        self.settings_page_open = arona_core::url_util::is_settings_url(&active_url);
        self.downloads_page_open = arona_core::url_util::is_downloads_url(&active_url);
        if !self.settings_page_open {
            self.revealed_password_ids.clear();
        }
        if self.data.active_space_id != prev_space {
            self.sync_adblock_to_engine(cx);
            }
        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        if !arona_core::url_util::is_internal_page_url(&active_url) {
            self.engine.focus_view(tab_id);
        }
        cx.notify();
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.data.sidebar_collapsed = !self.data.sidebar_collapsed;
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Toggles between Single toolbar and Multiple toolbars (`Ctrl+Shift+B`) and persists immediately.
    pub fn toggle_top_bar(&mut self, cx: &mut Context<Self>) {
        self.toggle_toolbar_pair(
            ToolbarLayout::SingleToolbar,
            ToolbarLayout::MultipleToolbars,
            cx,
        );
    }

    /// Toggles between Single toolbar and Collapsed sidebar (`Alt+Shift+B`).
    pub fn toggle_single_collapsed(&mut self, cx: &mut Context<Self>) {
        self.toggle_toolbar_pair(
            ToolbarLayout::SingleToolbar,
            ToolbarLayout::CollapsedSidebar,
            cx,
        );
    }

    /// Toggles between Multiple toolbars and Collapsed sidebar (`Ctrl+Alt+Shift+B`).
    pub fn toggle_multiple_collapsed(&mut self, cx: &mut Context<Self>) {
        self.toggle_toolbar_pair(
            ToolbarLayout::MultipleToolbars,
            ToolbarLayout::CollapsedSidebar,
            cx,
        );
    }

    fn toggle_toolbar_pair(
        &mut self,
        a: ToolbarLayout,
        b: ToolbarLayout,
        cx: &mut Context<Self>,
    ) {
        let next = if self.data.effective_toolbar_layout() == a { b } else { a };
        self.set_toolbar_layout(next, cx);
        let msg = match next {
            ToolbarLayout::SingleToolbar => "Toolbar layout: Single toolbar",
            ToolbarLayout::MultipleToolbars => "Toolbar layout: Multiple toolbars",
            ToolbarLayout::CollapsedSidebar => "Toolbar layout: Collapsed sidebar",
        };
        self.show_toast(msg, cx);
    }

    /// Cycles through Single toolbar -> Multiple toolbars -> Collapsed sidebar (`Ctrl+Alt+B`).
    pub fn cycle_toolbar_layout(&mut self, cx: &mut Context<Self>) {
        let next = match self.data.effective_toolbar_layout() {
            ToolbarLayout::SingleToolbar => ToolbarLayout::MultipleToolbars,
            ToolbarLayout::MultipleToolbars => ToolbarLayout::CollapsedSidebar,
            ToolbarLayout::CollapsedSidebar => ToolbarLayout::SingleToolbar,
        };
        self.set_toolbar_layout(next, cx);
        let msg = match next {
            ToolbarLayout::SingleToolbar => "Toolbar layout: Single toolbar",
            ToolbarLayout::MultipleToolbars => "Toolbar layout: Multiple toolbars",
            ToolbarLayout::CollapsedSidebar => "Toolbar layout: Collapsed sidebar",
        };
        self.show_toast(msg, cx);
    }

    /// Sets the Zen-style 3-mode toolbar layout (`SingleToolbar`, `MultipleToolbars`, or `CollapsedSidebar`).
    pub fn set_toolbar_layout(&mut self, layout: ToolbarLayout, cx: &mut Context<Self>) {
        self.data.toolbar_layout = Some(layout);
        self.data.hide_top_bar = matches!(layout, ToolbarLayout::SingleToolbar);
        self.data.sidebar_collapsed = false;
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Toggles item count badges inside pinned sidebar folders and persists immediately.
    pub fn toggle_folder_counts(&mut self, cx: &mut Context<Self>) {
        self.data.hide_folder_counts = !self.data.hide_folder_counts;
        self.mark_dirty(cx);
        let msg = if self.data.hide_folder_counts {
            "Pinned folder counts hidden"
        } else {
            "Pinned folder counts shown"
        };
        self.show_toast(msg, cx);
    }

    pub fn rename_theme(&mut self, name: &str, label: &str, cx: &mut Context<Self>) {
        self.data.set_theme_label(name, label);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn set_favorite_icon_size(&mut self, size: Option<u8>, cx: &mut Context<Self>) {
        self.data.favorite_icon_size = size;
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Lets two favorites trade places.
    pub fn swap_favorites(&mut self, a: TabId, b: TabId, cx: &mut Context<Self>) {
        let at = |id| self.data.favorites.iter().position(|f| f.tab_id == id);
        if let (Some(a), Some(b)) = (at(a), at(b)) {
            self.data.favorites.swap(a, b);
            self.mark_dirty(cx);
            cx.notify();
        }
    }

    /// Puts a favorite at the end of row `to` of `rows`, the grid as the user saw it.
    pub fn move_favorite_to_row(&mut self, id: TabId, rows: &[(usize, usize)], to: usize, cx: &mut Context<Self>) {
        let mut ids = self.data.favorite_tab_ids();
        let Some(from) = ids.iter().position(|&i| i == id) else {
            return;
        };
        // The favorites changed during the drag.
        if rows.iter().map(|r| r.1).sum::<usize>() != ids.len() {
            return;
        }
        let Some((index, pattern)) = arona_core::favorites::move_to_row(rows, from, to) else {
            return;
        };
        ids.remove(from);
        self.data.promote_to_favorite_at(id, ids.get(index).copied());
        // Reordering inside a row keeps an automatic layout automatic.
        if pattern != arona_core::favorites::pattern(rows) {
            self.data.favorite_rows = pattern;
        }
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn set_favorite_rows(&mut self, rows: Vec<u8>, cx: &mut Context<Self>) {
        self.data.favorite_rows = rows;
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn set_app_icon(&mut self, icon_id: &str, cx: &mut Context<Self>) {
        let Some(&(valid_id, label)) = arona_core::model::APP_ICON_PRESETS
            .iter()
            .find(|(id, _)| *id == icon_id.trim())
        else {
            return;
        };
        self.data.app_icon = valid_id.to_owned();
        for &(hwnd, _) in self.window_hosts.values() {
            crate::popup_frame::apply_window_icon_preset(hwnd, valid_id);
        }
        crate::popup_frame::apply_window_icon_preset(self.main_hwnd, valid_id);
        self.mark_dirty(cx);
        self.show_toast(format!("Browser icon: {label}"), cx);
        cx.notify();
    }

    pub fn toggle_drawer(&mut self, tab: DrawerTab, cx: &mut Context<Self>) {
        self.settings_page_open = false;
        self.downloads_page_open = false;
        self.revealed_password_ids.clear();
        self.sync_adblock_to_engine(cx);
        if self.active_drawer == Some(tab) {
            self.active_drawer = None;
        } else {
            self.active_drawer = Some(tab);
        }
        cx.notify();
    }

    pub fn set_top_bar_item_visible(
        &mut self,
        item: TopBarItem,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        self.data.set_top_bar_item_visible(item, visible);
        self.mark_dirty(cx);
        let verb = if visible { "Added" } else { "Removed" };
        self.show_toast(format!("{verb} \"{}\" on Top Bar", item.label()), cx);
    }

    pub fn reset_top_bar_items(&mut self, cx: &mut Context<Self>) {
        self.data.reset_top_bar_items();
        self.mark_dirty(cx);
        self.show_toast("Reset all Top Bar icons", cx);
    }

    pub fn open_settings_page(
        &mut self,
        section: Option<SettingsSection>,
        cx: &mut Context<Self>,
    ) {
        // Open or focus a real `arona://settings` tab in the active space.
        let existing_settings_tab = self.data.active_space().and_then(|space| {
            space.today.iter().copied().find(|tid| {
                self.data
                    .tabs
                    .get(tid)
                    .is_some_and(|t| arona_core::url_util::is_settings_url(&t.url))
            })
        });
        let tid = if let Some(tid) = existing_settings_tab {
            self.data.activate_tab(tid);
            tid
        } else {
            self.data.open_tab_in_active_space(
                "arona://settings".to_owned(),
                "Settings".to_owned(),
                true,
            )
        };
        self.record_mru(tid);

        self.settings_page_open = true;
        self.downloads_page_open = false;
        self.active_drawer = None;
        self.zap_mode_active = false;
        if let Some(sec) = section {
            self.settings_section = sec;
        }
        if self.settings_section == SettingsSection::Extensions {
            self.refresh_browser_profiles(cx);
            self.refresh_extensions_discovery(cx);
        } else {
            if self.settings_section == SettingsSection::Import || self.browser_profiles.is_empty() {
                self.browser_profiles = discover_browser_profiles();
            }
        }
        self.mark_dirty(cx);
        self.sync_adblock_to_engine(cx);
        cx.notify();
    }

    pub fn close_settings_page(&mut self, cx: &mut Context<Self>) {
        if let Some(active_id) = self.data.active_tab_id()
            && self
                .data
                .tabs
                .get(&active_id)
                .is_some_and(|t| arona_core::url_util::is_settings_url(&t.url))
        {
            self.close_tab(active_id, cx);
        }
        self.settings_page_open = self
            .data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_settings_url(&t.url));
        self.downloads_page_open = self
            .data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_downloads_url(&t.url));
        self.revealed_password_ids.clear();
        self.sync_adblock_to_engine(cx);
        cx.notify();
    }

    pub fn open_downloads_page(&mut self, cx: &mut Context<Self>) {
        let existing = self.data.active_space().and_then(|space| {
            space.today.iter().copied().find(|tid| {
                self.data
                    .tabs
                    .get(tid)
                    .is_some_and(|t| arona_core::url_util::is_downloads_url(&t.url))
            })
        });
        let tid = if let Some(tid) = existing {
            self.data.activate_tab(tid);
            tid
        } else {
            self.data.open_tab_in_active_space(
                "arona://downloads".to_owned(),
                "Downloads".to_owned(),
                true,
            )
        };
        self.record_mru(tid);
        self.downloads_page_open = true;
        self.settings_page_open = false;
        self.sync_adblock_to_engine(cx);
        self.active_drawer = None;
        self.zap_mode_active = false;
        self.revealed_password_ids.clear();
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn close_downloads_page(&mut self, cx: &mut Context<Self>) {
        if let Some(active_id) = self.data.active_tab_id()
            && self
                .data
                .tabs
                .get(&active_id)
                .is_some_and(|t| arona_core::url_util::is_downloads_url(&t.url))
        {
            self.close_tab(active_id, cx);
        }
        self.downloads_page_open = self
            .data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_downloads_url(&t.url));
        self.settings_page_open = self
            .data
            .active_tab()
            .is_some_and(|t| arona_core::url_util::is_settings_url(&t.url));
        cx.notify();
    }

    pub fn toggle_downloads_page(&mut self, cx: &mut Context<Self>) {
        if self.downloads_page_open {
            self.close_downloads_page(cx);
        } else {
            self.open_downloads_page(cx);
        }
    }

    pub fn cancel_download_entry(&mut self, id: Uuid, cef_id: u32, cx: &mut Context<Self>) {
        self.engine.cancel_download(cef_id);
        if let Some(entry) = self.data.downloads.iter_mut().find(|d| d.id == id) {
            entry.status = DownloadStatus::Canceled;
            entry.speed_bps = 0;
            entry.cef_download_id = None;
        }
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn set_download_paused(&mut self, id: Uuid, cef_id: u32, paused: bool, cx: &mut Context<Self>) {
        if paused {
            self.engine.pause_download(cef_id);
        } else {
            self.engine.resume_download(cef_id);
        }
        if let Some(entry) = self.data.downloads.iter_mut().find(|d| d.id == id) {
            entry.paused = paused;
            entry.speed_bps = 0;
        }
        cx.notify();
    }

    pub fn remove_download_entry(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.data.downloads.retain(|d| d.id != id);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn clear_completed_downloads(&mut self, cx: &mut Context<Self>) {
        self.data
            .downloads
            .retain(|d| d.status == DownloadStatus::InProgress);
        self.mark_dirty(cx);
        self.show_toast("Cleared completed downloads", cx);
    }

    pub fn clear_all_downloads(&mut self, cx: &mut Context<Self>) {
        self.data
            .downloads
            .retain(|d| d.status == DownloadStatus::InProgress);
        self.mark_dirty(cx);
        self.show_toast("Cleared download history", cx);
    }

    pub fn open_download_file(&mut self, path: &str, cx: &mut Context<Self>) {
        let p = Path::new(path);
        if !p.exists() {
            self.show_toast("File no longer exists on disk", cx);
            return;
        }
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
        }
    }

    pub fn reveal_download_in_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        let p = Path::new(path);
        #[cfg(windows)]
        {
            if p.exists() {
                let _ = std::process::Command::new("explorer.exe")
                    .arg(format!("/select,{path}"))
                    .spawn();
            } else if let Some(parent) = p.parent().filter(|d| d.exists()) {
                let _ = std::process::Command::new("explorer.exe")
                    .arg(parent)
                    .spawn();
            } else {
                self.open_downloads_folder(cx);
            }
        }
    }

    pub fn open_downloads_folder(&mut self, cx: &mut Context<Self>) {
        let dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
        if !dir.exists() {
            self.show_toast("Downloads folder unavailable", cx);
            return;
        }
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
        }
        #[cfg(not(windows))]
        {
            if !crate::platform_open_downloads() {
                self.show_toast("Downloads folder unavailable", cx);
            }
        }
    }

    /// Toggles Play / Pause on the active `<video>` or `<audio>` element (or player button) in `tab_id`.
    pub fn media_toggle_play_pause(&mut self, tab_id: TabId, _cx: &mut Context<Self>) {
        if !self.engine.is_view_live(tab_id) {
            return;
        }
        let js = r#"(() => {
  try {
    const media = Array.from(document.querySelectorAll('video, audio')).filter((m) => m.readyState >= 1 || m.currentSrc);
    const playing = media.find((m) => !m.paused && !m.ended);
    if (playing) { playing.pause(); return; }
    const btn = document.querySelector('.ytp-play-button, [data-testid="control-button-playpause"], button[aria-label="Play"], button[aria-label="Pause"]');
    if (btn) { btn.click(); return; }
    if (media[0]) { media[0].paused ? media[0].play().catch(() => {}) : media[0].pause(); }
  } catch (_) {}
})();"#;
        self.engine.execute_script(tab_id, js);
    }

    /// Skips to previous track (or seeks -10s) in `tab_id`.
    pub fn media_prev_track(&mut self, tab_id: TabId, _cx: &mut Context<Self>) {
        if !self.engine.is_view_live(tab_id) {
            return;
        }
        let js = r#"(() => {
  try {
    const btn = document.querySelector('.ytp-prev-button, [data-testid="control-button-skip-back"], button[aria-label*="Previous" i]');
    if (btn && !btn.disabled && btn.offsetParent !== null) { btn.click(); return; }
    const media = Array.from(document.querySelectorAll('video, audio')).find((m) => !m.paused && !m.ended)
      || document.querySelector('video, audio');
    if (media && Number.isFinite(media.currentTime)) {
      media.currentTime = Math.max(0, media.currentTime - 10);
    }
  } catch (_) {}
})();"#;
        self.engine.execute_script(tab_id, js);
    }

    /// Skips to next track (or seeks +10s) in `tab_id`.
    pub fn media_next_track(&mut self, tab_id: TabId, _cx: &mut Context<Self>) {
        if !self.engine.is_view_live(tab_id) {
            return;
        }
        let js = r#"(() => {
  try {
    const btn = document.querySelector('.ytp-next-button, [data-testid="control-button-skip-forward"], button[aria-label*="Next" i]');
    if (btn && !btn.disabled && btn.offsetParent !== null) { btn.click(); return; }
    const media = Array.from(document.querySelectorAll('video, audio')).find((m) => !m.paused && !m.ended)
      || document.querySelector('video, audio');
    if (media && Number.isFinite(media.currentTime)) {
      const dur = Number.isFinite(media.duration) ? media.duration : media.currentTime + 10;
      media.currentTime = Math.min(dur, media.currentTime + 10);
    }
  } catch (_) {}
})();"#;
        self.engine.execute_script(tab_id, js);
    }

    pub fn toggle_settings_page(
        &mut self,
        section: Option<SettingsSection>,
        cx: &mut Context<Self>,
    ) {
        if self.settings_page_open {
            if let Some(sec) = section
                && sec != self.settings_section
            {
                self.open_settings_page(Some(sec), cx);
            } else {
                self.close_settings_page(cx);
            }
        } else {
            self.open_settings_page(section, cx);
        }
    }

    pub fn set_auto_pip(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.auto_pip = enabled;
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn set_search_suggestions(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.search_suggestions = enabled;
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn set_spellcheck_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.spellcheck_enabled = enabled;
        self.apply_spellcheck(cx);
    }

    pub fn toggle_spellcheck_language(&mut self, code: &str, cx: &mut Context<Self>) {
        let langs = &mut self.data.spellcheck_languages;
        if let Some(pos) = langs.iter().position(|l| l == code) {
            if langs.len() > 1 {
                langs.remove(pos);
            }
        } else {
            langs.push(code.to_owned());
        }
        self.apply_spellcheck(cx);
    }

    pub(super) fn apply_spellcheck(&mut self, cx: &mut Context<Self>) {
        self.engine.set_spellcheck(
            self.data.spellcheck_enabled,
            self.data.spellcheck_languages.clone(),
        );
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Registers Arona under HKCU (if missing) and opens Windows Default Apps for it.
    pub fn make_default_browser(&mut self, cx: &mut Context<Self>) {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Err(err) = arona_core::default_browser::ensure_registered(&exe) {
            self.show_toast(err, cx);
            return;
        }
        let uri = format!(
            "ms-settings:defaultapps?registeredAppUser={}",
            arona_core::default_browser::APP_NAME
        );
        let _ = std::process::Command::new("explorer.exe").arg(uri).spawn();
        self.show_toast("Pick Arona as the default browser in Windows Settings", cx);
    }

    pub fn toggle_mute_tab(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
            tab.is_muted = !tab.is_muted;
            let muted = tab.is_muted;
            self.engine.set_muted(tab_id, muted);
            self.mark_dirty(cx);
            cx.notify();
        }
    }

    pub(super) fn apply_tab_volume_script(&self, tab_id: TabId, pct: u8) {
        if self.engine.is_view_live(tab_id) {
            let factor = (pct.min(100) as f32) / 100.0;
            let js = format!(
                "if(window.__aronaSetVolume){{window.__aronaSetVolume({factor:.3});}}else{{document.querySelectorAll('video,audio').forEach(function(e){{e.volume={factor:.3};}});}}"
            );
            self.engine.execute_script(tab_id, &js);
        }
    }

    pub fn set_tab_volume(&mut self, tab_id: TabId, pct: u8, cx: &mut Context<Self>) {
        let pct = pct.min(100);
        let Some(tab) = self.data.tabs.get_mut(&tab_id) else {
            return;
        };
        tab.volume_pct = Some(pct);
        if pct > 0 && tab.is_muted {
            tab.is_muted = false;
            self.engine.set_muted(tab_id, false);
        }
        self.apply_tab_volume_script(tab_id, pct);
        cx.notify();
    }

    pub fn set_video_controls_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.video_controls_enabled = enabled;
        self.save_now();
        let targets: Vec<(TabId, String)> = self
            .data
            .tabs
            .values()
            .filter(|t| self.engine.has_view(t.id))
            .map(|t| (t.id, t.url.clone()))
            .collect();
        for (tid, url) in targets {
            let key = self.init_script_source_key(&url);
            let init_js = self.build_init_script_for_url(&url);
            self.engine.update_init_script(tid, &init_js);
            self.tab_init_script_hashes.insert(tid, key);
        }
        cx.notify();
    }

    pub fn set_downloads_by_host(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.downloads_by_host = enabled;
        self.engine.set_downloads_by_host(enabled);
        self.save_now();
        cx.notify();
    }

    pub fn copy_image_file_to_clipboard(&mut self, path: &str, cx: &mut Context<Self>) {
        const MAX_CLIPBOARD_IMAGE_BYTES: u64 = 64 * 1024 * 1024;
        let Ok(meta) = std::fs::metadata(path) else {
            self.show_toast("Could not read image file", cx);
            return;
        };
        if !meta.is_file() || meta.len() > MAX_CLIPBOARD_IMAGE_BYTES {
            self.show_toast("Could not read image file", cx);
            return;
        }
        let Ok(bytes) = std::fs::read(path) else {
            self.show_toast("Could not read image file", cx);
            return;
        };
        let Some(format) = image_format_for_file(path, &bytes) else {
            self.show_toast("Could not read image file", cx);
            return;
        };
        self.write_image_to_clipboard(format, bytes, cx);
    }

    pub(crate) fn copy_png_bytes_to_clipboard(&mut self, png_bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.write_image_to_clipboard(ImageFormat::Png, png_bytes, cx);
    }

    fn write_image_to_clipboard(
        &mut self,
        format: ImageFormat,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        let img = Image::from_bytes(format, bytes.clone());
        #[cfg(windows)]
        {
            let mut wrote_win32 = false;
            if let Ok(render_img) = img.to_image_data(cx.svg_renderer())
                && let Some(bgra) = render_img.as_bytes(0)
            {
                let size = render_img.size(0);
                let w = size.width.0.max(0) as u32;
                let h = size.height.0.max(0) as u32;
                let dib = build_dib_from_bgra(w, h, bgra);
                if !dib.is_empty() {
                    let png = (format == ImageFormat::Png).then_some(bytes.as_slice());
                    wrote_win32 = write_image_clipboard_win32(&dib, png);
                }
            }
            if !wrote_win32 {
                cx.write_to_clipboard(ClipboardItem::new_image(&img));
            }
        }
        #[cfg(not(windows))]
        {
            cx.write_to_clipboard(ClipboardItem::new_image(&img));
        }
        self.show_toast("Copied image to clipboard", cx);
    }

    pub(super) fn schedule_zoom_badge_hide(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.zoom_badge_seq = self.zoom_badge_seq.wrapping_add(1);
        let seq = self.zoom_badge_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |ctrl, cx| {
                if ctrl.zoom_badge_seq == seq && !ctrl.zoom_badge_hovered {
                    ctrl.zoom_badge_visible = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn set_zoom_badge_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.zoom_badge_hovered == hovered {
            return;
        }
        self.zoom_badge_hovered = hovered;
        if !hovered && self.zoom_badge_visible {
            self.schedule_zoom_badge_hide(Duration::from_millis(900), cx);
        }
    }

    /// Applies the remembered per-site zoom to `tab_id` (called on every navigation).
    pub(crate) fn sync_site_zoom(&mut self, tab_id: TabId) {
        let Some(zoom) = self.data.tabs.get(&tab_id).map(|t| self.data.site_zoom(&t.url)) else {
            return;
        };
        if let Some(tab) = self.data.tabs.get_mut(&tab_id)
            && (tab.zoom - zoom).abs() > 0.001
        {
            tab.zoom = zoom;
            self.engine.set_zoom(tab_id, zoom);
        }
    }

    pub fn adjust_zoom(&mut self, delta: Option<f64>, cx: &mut Context<Self>) {
        if let Some(tab_id) = self.data.active_tab_id()
            && let Some((url, zoom)) = self.data.tabs.get(&tab_id).map(|t| (t.url.clone(), t.zoom))
        {
            let next = self.data.set_site_zoom(&url, delta.map_or(1.0, |d| zoom + d));
            if let Some(tab) = self.data.tabs.get_mut(&tab_id) {
                tab.zoom = next;
            }
            self.engine.set_zoom(tab_id, next);
            self.zoom_badge_visible = true;
            self.mark_dirty(cx);
            self.schedule_zoom_badge_hide(Duration::from_millis(2200), cx);
            self.show_toast(format!("Zoom: {}%", (next * 100.0).round() as i32), cx);
        }
    }

    pub fn copy_active_url(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.data.active_tab() {
            let (clean, stripped) = arona_core::url_util::strip_tracking_params(&tab.url);
            cx.write_to_clipboard(ClipboardItem::new_string(clean));
            let msg = if stripped {
                "Copied clean URL"
            } else {
                "Copied URL to clipboard"
            };
            self.show_toast(msg, cx);
        }
    }

    /// Opens the platform share sheet for `url` (tracking params stripped when `clean`).
    pub(super) fn share_url(&mut self, url: &str, clean: bool, cx: &mut Context<Self>) {
        let url = if clean {
            arona_core::url_util::strip_tracking_params(url).0
        } else {
            url.to_owned()
        };
        let title = self
            .data
            .tabs
            .values()
            .find(|t| t.url == url)
            .map(|t| t.display_title().to_owned())
            .unwrap_or_default();
        if !crate::platform_share(&title, &url) {
            self.show_toast("Sharing is unavailable", cx);
        }
    }

    pub fn share_active_tab(&mut self, clean: bool, cx: &mut Context<Self>) {
        if let Some(url) = self.data.active_tab().map(|t| t.url.clone()) {
            self.share_url(&url, clean, cx);
        }
    }

    pub fn copy_active_markdown_link(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.data.active_tab() {
            if tab.url.trim().is_empty() {
                return;
            }
            let md = arona_core::url_util::format_markdown_link(&tab.title, &tab.url);
            cx.write_to_clipboard(ClipboardItem::new_string(md));
            self.show_toast("Copied Markdown link", cx);
        }
    }

    /// Opens a duplicate of the currently active tab (`Ctrl+Shift+D`).
    pub fn duplicate_active_tab(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.data.active_tab().map(|t| t.url.clone()) else {
            return;
        };
        if url.is_empty() {
            return;
        }
        self.open_url_in_new_tab(url, true, cx);
    }

    /// Closes duplicate unpinned Today tabs in the active Space, keeping the active/most recent copy.
    pub fn close_duplicate_tabs(&mut self, cx: &mut Context<Self>) {
        let Some(space) = self.data.active_space() else {
            return;
        };
        let active_id = space.active_tab;
        let today_ids = space.today.clone();
        let mut by_url: HashMap<String, Vec<TabId>> = HashMap::new();
        for tid in today_ids {
            if let Some(tab) = self.data.tabs.get(&tid) {
                let key = arona_core::url_util::normalize_dedupe_url(&tab.url);
                by_url.entry(key).or_default().push(tid);
            }
        }
        let mut to_close = Vec::new();
        for (_, mut group) in by_url {
            if group.len() <= 1 {
                continue;
            }
            // Prefer keeping the active tab; otherwise keep the most recently active tab.
            group.sort_by_key(|&tid| {
                let is_active = active_id == Some(tid);
                let ts = self
                    .data
                    .tabs
                    .get(&tid)
                    .map(|t| t.last_active_at.timestamp_millis())
                    .unwrap_or(0);
                (is_active, ts)
            });
            group.pop(); // keep the winner
            to_close.extend(group);
        }
        let closed = to_close.len();
        for tid in to_close {
            self.close_tab_without_switching(tid, cx);
        }
        let msg = if closed == 0 {
            "No duplicate tabs found".to_owned()
        } else if closed == 1 {
            "Closed 1 duplicate tab".to_owned()
        } else {
            format!("Closed {closed} duplicate tabs")
        };
        self.show_toast(msg, cx);
    }

    /// Copies the URLs of all open Today tabs in the active Space to the clipboard.
    pub fn copy_all_tab_urls(&mut self, cx: &mut Context<Self>) {
        let Some(space) = self.data.active_space() else {
            return;
        };
        let urls: Vec<String> = space
            .today
            .iter()
            .filter_map(|tid| self.data.tabs.get(tid))
            .map(|t| arona_core::url_util::strip_tracking_params(&t.url).0)
            .filter(|u| !u.is_empty() && !arona_core::url_util::is_new_tab_url(u))
            .collect();
        if urls.is_empty() {
            self.show_toast("No open tab URLs to copy", cx);
            return;
        }
        let count = urls.len();
        cx.write_to_clipboard(ClipboardItem::new_string(urls.join("\n")));
        let msg = if count == 1 {
            "Copied 1 tab URL".to_owned()
        } else {
            format!("Copied {count} tab URLs")
        };
        self.show_toast(msg, cx);
    }

    /// Toggles the inline sidebar tab filter bar (`Ctrl+Shift+A`).
    pub fn toggle_sidebar_filter(&mut self, cx: &mut Context<Self>) {
        self.sidebar_filter_open = !self.sidebar_filter_open;
        if self.sidebar_filter_open {
            if self.data.sidebar_collapsed {
                self.data.sidebar_collapsed = false;
            }
            self.sidebar_filter_focus_pending = true;
        }
        cx.notify();
    }

    /// Closes the inline sidebar tab filter bar.
    pub fn close_sidebar_filter(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_filter_open {
            self.sidebar_filter_open = false;
            self.sidebar_filter_focus_pending = false;
            cx.notify();
        }
    }

    /// Moves the active Today tab up (`delta < 0`) or down (`delta > 0`) in the active Space.
    pub fn move_active_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(tid) = self.data.active_tab_id() else {
            return;
        };
        let Some(space) = self.data.active_space_mut() else {
            return;
        };
        let Some(pos) = space.today.iter().position(|&id| id == tid) else {
            return;
        };
        let target = pos.saturating_add_signed(delta);
        if target >= space.today.len() || target == pos {
            return;
        }
        space.today.swap(pos, target);
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Activates the next tab currently playing audio across all Spaces (`Alt+A`).
    pub fn jump_to_audio_tab(&mut self, cx: &mut Context<Self>) {
        let mut playing: Vec<TabId> = Vec::new();
        for sp in &self.data.spaces {
            for &tid in &sp.today {
                if self.data.tabs.get(&tid).is_some_and(|t| t.is_playing_audio) {
                    playing.push(tid);
                }
            }
            fn collect_pinned_audio(
                nodes: &[SidebarNode],
                tabs: &HashMap<TabId, Tab>,
                out: &mut Vec<TabId>,
            ) {
                for n in nodes {
                    match n {
                        SidebarNode::Tab { tab_id } => {
                            if tabs.get(tab_id).is_some_and(|t| t.is_playing_audio) {
                                out.push(*tab_id);
                            }
                        }
                        SidebarNode::Folder { children, .. } => {
                            collect_pinned_audio(children, tabs, out)
                        }
                    }
                }
            }
            collect_pinned_audio(&sp.pinned, &self.data.tabs, &mut playing);
        }
        for fav in &self.data.favorites {
            let tid = fav.tab_id;
            if self.data.tabs.get(&tid).is_some_and(|t| t.is_playing_audio)
                && !playing.contains(&tid)
            {
                playing.push(tid);
            }
        }
        if playing.is_empty() {
            self.show_toast("No tabs playing audio", cx);
            return;
        }
        let active = self.data.active_tab_id();
        let next = active
            .and_then(|cur| playing.iter().position(|&id| id == cur))
            .map(|idx| playing[(idx + 1) % playing.len()])
            .unwrap_or(playing[0]);
        self.activate_tab(next, cx);
    }

    /// Updates cached main window bounds and display metrics without re-entering `Window`.
    pub fn update_main_window_placement(
        &mut self,
        display_id: Option<DisplayId>,
        window_bounds: Bounds<Pixels>,
        display_bounds: Option<Bounds<Pixels>>,
    ) {
        self.main_display_id = display_id;
        self.main_window_bounds = Some(window_bounds);
        self.main_display_bounds = display_bounds;
    }

    pub(super) fn cached_anchor_bounds(
        &self,
    ) -> (Option<DisplayId>, Option<Bounds<Pixels>>, Option<Bounds<Pixels>>) {
        (
            self.main_display_id,
            self.main_window_bounds,
            self.main_display_bounds,
        )
    }

    /// Dismisses the active in-window Peek popview, if any, restoring the underlying tab.
    pub fn close_inline_peek(&mut self, cx: &mut Context<Self>) {
        if let Some(peek_tid) = self.inline_peek.as_ref().map(|p| p.tab_id) {
            self.close_peek_session(peek_tid, cx);
        }
    }

    /// Opens an in-window Peek popview (`PeekMode::Peek`) or a detached floating Mini Window /
    /// Extension Popup (`PeekMode::MiniWindow` / `PeekMode::ExtensionPopup`).
    pub fn open_peek_window(&mut self, url: String, mut mode: PeekMode, cx: &mut Context<Self>) {
        // Android has no secondary OS windows: every Peek flavour renders inline.
        if cfg!(target_os = "android") {
            mode = PeekMode::Peek;
        }
        let resolved = if url.trim().is_empty() {
            "https://duckduckgo.com".to_owned()
        } else {
            resolve_input(&url, &self.data.active_profile().search_engine)
        };

        let peek_tab_id = TabId::new();

        // Link Peek renders natively inside `BrowserWindow` over a frosted backdrop (0 secondary OS windows).
        if mode == PeekMode::Peek {
            self.close_inline_peek(cx);
            let (backdrop, backdrop_page_rect) = {
                let area = *crate::PAGE_AREA.lock();
                let blurred = area.and_then(|page| {
                    crate::backdrop::blurred_snapshot(page.page_screen_px)
                        .map(|bmp| Arc::new(Image::from_bytes(ImageFormat::Bmp, bmp)))
                });
                // Android: no OS-level blurred snapshot, fall back to the webview's own frame.
                let img = blurred.or_else(|| {
                    self.data
                        .active_tab_id()
                        .and_then(|tid| self.engine.capture_view_png_bytes(tid))
                        .map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)))
                });
                (img, area.map(|page| page.page_rel_logical))
            };
            self.inline_peek_seq = self.inline_peek_seq.wrapping_add(1);
            self.peek_sessions.insert(
                peek_tab_id,
                PeekSession {
                    window_handle: None,
                    tab_id: peek_tab_id,
                    url: resolved,
                    title: "Loading...".to_owned(),
                    is_loading: true,
                    can_go_back: false,
                    can_go_forward: false,
                },
            );
            self.inline_peek = Some(InlinePeekState {
                tab_id: peek_tab_id,
                backdrop,
                backdrop_page_rect,
                seq: self.inline_peek_seq,
            });
            cx.notify();
            return;
        }

        let (display_id, anchor_bounds, display_bounds) = self.cached_anchor_bounds();

        cx.spawn(async move |this, cx| {
            let _ = cx.update(|cx| {
                let Some(controller_entity) = this.upgrade() else {
                    return;
                };

                let (w, h): (Pixels, Pixels) = match mode {
                    PeekMode::Peek => (px(940.), px(640.)),
                    PeekMode::MiniWindow => (px(680.), px(720.)),
                    PeekMode::ExtensionPopup => (px(420.), px(560.)),
                };
                let bounds = if let Some(parent_bounds) = anchor_bounds {
                    let x = parent_bounds.origin.x + (parent_bounds.size.width - w) * 0.5;
                    let y = parent_bounds.origin.y + (parent_bounds.size.height - h) * 0.5;
                    clamp_bounds_to_display(
                        Bounds {
                            origin: point(x, y),
                            size: size(w, h),
                        },
                        display_bounds,
                    )
                } else {
                    Bounds::centered(display_id, size(w, h), cx)
                };

                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some(match mode {
                            PeekMode::Peek => "Arona Peek".into(),
                            PeekMode::MiniWindow => "Mini Window".into(),
                            PeekMode::ExtensionPopup => "Extension".into(),
                        }),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    focus: true,
                    show: true,
                    kind: WindowKind::Floating,
                    is_movable: true,
                    is_resizable: true,
                    is_minimizable: true,
                    display_id,
                    #[cfg(target_os = "windows")]
                    windows_window_background: gpui::WindowsWindowBackground::Transparent,
                    ..Default::default()
                };

                let ctrl_for_view = controller_entity.clone();
                let url_for_win = resolved.clone();
                let task = cx.open_window(options, move |window, cx| {
                    cx.new(|cx| {
                        PeekWindow::new(
                            ctrl_for_view.clone(),
                            peek_tab_id,
                            url_for_win,
                            mode,
                            window,
                            cx,
                        )
                    })
                });
                crate::popup_frame::when_open(task, cx, move |handle, cx| {
                    let Some(win_handle) = handle else {
                        return;
                    };
                    let any_handle: AnyWindowHandle = win_handle.into();
                    controller_entity.update(cx, |ctrl, cx| {
                        ctrl.peek_sessions.insert(
                            peek_tab_id,
                            PeekSession {
                                window_handle: Some(any_handle),
                                tab_id: peek_tab_id,
                                url: resolved,
                                title: "Loading...".to_owned(),
                                is_loading: true,
                                can_go_back: false,
                                can_go_forward: false,
                            },
                        );
                        cx.notify();
                    });
                });
            });
        })
        .detach();
    }

    pub fn close_peek_session(&mut self, peek_tab_id: TabId, cx: &mut Context<Self>) {
        if self
            .inline_peek
            .as_ref()
            .is_some_and(|p| p.tab_id == peek_tab_id)
        {
            // Backdrop asset cleanup is deferred to BrowserWindow after the closing/expand animation settles.
            self.inline_peek.take();
        }
        self.engine.close_view(peek_tab_id);
        self.clear_tab_runtime_stats(peek_tab_id);
        if let Some(handle) = self
            .peek_sessions
            .remove(&peek_tab_id)
            .and_then(|s| s.window_handle)
        {
            cx.spawn(async move |_, cx| {
                let _ = cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, _| {
                        window.remove_window();
                    });
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub fn expand_peek_to_tab(&mut self, peek_tab_id: TabId, in_split: bool, cx: &mut Context<Self>) {
        // In-window Peek is already parented to the main window: adopt its live CEF view directly
        // into the active Space with zero reload. A floating Peek's live view is reparented first.
        if let Some(main) = self.main_hwnd
            && self.engine.has_view(peek_tab_id)
            && let Some(win) = self.peek_sessions.get_mut(&peek_tab_id).and_then(|s| s.window_handle.take())
        {
            self.engine.reparent_view(peek_tab_id, main);
            let main_h = self.main_window_handle;
            cx.spawn(async move |_, cx| {
                let _ = cx.update(|cx| {
                    let _ = win.update(cx, |_, window, _| window.remove_window());
                    let _ = main_h.map(|h| h.update(cx, |_, window, _| window.activate()));
                });
            })
            .detach();
        }
        let floating_adopted = self.peek_sessions.get(&peek_tab_id).is_some_and(|s| s.window_handle.is_none());
        if floating_adopted || self.inline_peek.as_ref().is_some_and(|p| p.tab_id == peek_tab_id) {
            // The backdrop stays until BrowserWindow's expand animation is over (see `close_peek_session`).
            self.inline_peek.take_if(|p| p.tab_id == peek_tab_id);
            if let Some(session) = self.peek_sessions.remove(&peek_tab_id) {
                let title = if session.title.trim().is_empty() || session.title == "Loading..." {
                    display_host(&session.url)
                } else {
                    session.title
                };
                let profile_id = self.data.active_profile().id;
                let mut tab = arona_core::Tab::new(profile_id, session.url, title);
                tab.id = peek_tab_id;
                tab.can_go_back = session.can_go_back;
                tab.can_go_forward = session.can_go_forward;
                tab.is_loading = session.is_loading;
                self.data.tabs.insert(peek_tab_id, tab);
                if let Some(space) = self.data.active_space_mut() {
                    space.today.insert(0, peek_tab_id);
                }
                self.settings_page_open = false;
                self.downloads_page_open = false;
                self.revealed_password_ids.clear();
                if in_split {
                    self.data.toggle_split_with_tab(Some(peek_tab_id));
                } else {
                    self.data.activate_tab(peek_tab_id);
                }
                self.record_mru(peek_tab_id);
                self.mark_dirty(cx);
                self.ensure_visible_views_created();
                cx.notify();
            }
            return;
        }

        let url = self
            .peek_sessions
            .get(&peek_tab_id)
            .map(|s| s.url.clone())
            .unwrap_or_default();
        self.close_peek_session(peek_tab_id, cx);
        if !url.is_empty() {
            if in_split {
                self.open_url_in_split(url, cx);
            } else {
                self.open_url_in_new_tab(url, true, cx);
            }
        }
        if let Some(main_h) = self.main_window_handle {
            cx.spawn(async move |_, cx| {
                let _ = cx.update(|cx| {
                    let _ = main_h.update(cx, |_, window, _| window.activate());
                });
            })
            .detach();
        }
    }

    /// Asks the active window to enter/leave fullscreen (applied in `BrowserWindow::render`).
    pub fn request_fullscreen(&mut self, fullscreen: bool, cx: &mut Context<Self>) {
        if !fullscreen && let Some(tid) = self.data.active_tab_id() {
            self.engine.exit_fullscreen(tid);
        }
        self.fullscreen_request = Some(fullscreen);
        cx.notify();
    }

    /// Starts inline rename of a sidebar folder or tab.
    pub fn start_sidebar_rename(&mut self, target: SidebarRename, cx: &mut Context<Self>) {
        self.sidebar_rename = Some(target);
        self.rename_focus_pending = true;
        cx.notify();
    }

    /// Current name shown in the inline rename field.
    pub fn sidebar_rename_initial_text(&self) -> String {
        match self.sidebar_rename {
            Some(SidebarRename::Tab(tid)) => self
                .data
                .tabs
                .get(&tid)
                .map(|t| t.display_title().to_owned())
                .unwrap_or_default(),
            Some(SidebarRename::Folder(sid, fid)) => self
                .data
                .spaces
                .iter()
                .find(|s| s.id == sid)
                .and_then(|s| s.folder_name(fid))
                .unwrap_or_default(),
            Some(SidebarRename::Space(sid)) => self
                .data
                .spaces
                .iter()
                .find(|s| s.id == sid)
                .map(|s| s.name.clone())
                .unwrap_or_default(),
            None => String::new(),
        }
    }

    /// Commits the inline rename. Blank folder names are rejected (editor stays open);
    /// a blank tab title clears the custom title.
    pub fn commit_sidebar_rename(&mut self, text: &str, cx: &mut Context<Self>) {
        match self.sidebar_rename {
            Some(SidebarRename::Folder(sid, fid)) => {
                if !self.data.rename_folder(sid, fid, text) {
                    self.show_toast("Folder name can't be empty", cx);
                    return;
                }
            }
            Some(SidebarRename::Tab(tid)) => self.data.set_tab_custom_title(tid, text),
            Some(SidebarRename::Space(sid)) => {
                let name = text.trim();
                if name.is_empty() {
                    self.show_toast("Space name can't be empty", cx);
                    return;
                }
                if let Some(sp) = self.data.spaces.iter_mut().find(|s| s.id == sid) {
                    sp.name = name.to_owned();
                }
            }
            None => return,
        }
        self.sidebar_rename = None;
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn cancel_sidebar_rename(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_rename.take().is_some() {
            cx.notify();
        }
    }

    /// Closes several Today tabs through the normal close path (archived for Ctrl+Shift+T).
    pub fn close_tabs_batch(&mut self, keep: TabId, ids: Vec<TabId>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        if self.data.active_tab_id().is_some_and(|a| ids.contains(&a)) {
            self.activate_tab(keep, cx);
        }
        let n = ids.len();
        for id in ids {
            self.close_tab_inner(id, true, cx);
        }
        let plural = if n == 1 { "" } else { "s" };
        self.show_toast(format!("Closed {n} tab{plural} (Ctrl+Shift+T to reopen)"), cx);
    }

    /// Closes each tab through the single-tab close path (pinned/favorite tabs step away and stay),
    /// closing the active tab last so its fallback lands on a tab that survives.
    pub fn close_tabs(&mut self, mut ids: Vec<TabId>, cx: &mut Context<Self>) {
        let active = self.data.active_tab_id();
        ids.sort_by_key(|&id| Some(id) == active);
        let n = ids.len();
        for id in ids {
            self.close_tab_inner(id, true, cx);
        }
        let plural = if n == 1 { "" } else { "s" };
        self.show_toast(format!("Closed {n} tab{plural} (Ctrl+Shift+T to reopen)"), cx);
    }

    /// Creates a pinned folder in the active Space holding `ids` (in order), then starts renaming it.
    pub fn new_folder_with_tabs(&mut self, ids: &[TabId], cx: &mut Context<Self>) {
        let sid = self.data.active_space_id;
        let fid = self.data.create_folder(sid, "New Folder".to_owned(), None);
        for &id in ids {
            self.data.pin_tab(id, Some(fid));
        }
        self.mark_dirty(cx);
        self.start_sidebar_rename(SidebarRename::Folder(sid, fid), cx);
    }

    /// Pins (`pin == true`) the unpinned tabs in `ids`, or unpins the pinned ones, keeping their order.
    pub fn set_tabs_pinned(&mut self, ids: &[TabId], pin: bool, cx: &mut Context<Self>) {
        let is_pinned = |data: &arona_core::BrowserData, id: TabId| {
            data.spaces.iter().any(|s| s.contains_pinned_tab(id))
        };
        if pin {
            for &id in ids {
                if !is_pinned(&self.data, id) {
                    self.data.pin_tab(id, None);
                }
            }
        } else {
            // unpin_tab inserts at the top of Today, so go in reverse to keep the order.
            for &id in ids.iter().rev() {
                if is_pinned(&self.data, id) {
                    self.data.unpin_tab(id);
                }
            }
        }
        self.mark_dirty(cx);
        cx.notify();
    }
}

/// `file:///` URL of the bundled setup page: `<exe dir>/setup/index.html` when installed,
/// else the repo copy (dev builds run from `target/`).
fn first_run_setup_url() -> Option<String> {
    let installed = std::env::current_exe()
        .ok()?
        .parent()?
        .join("setup")
        .join("index.html");
    // Repo copy for dev builds only: release binaries must not embed the build machine's paths.
    #[cfg(debug_assertions)]
    let dev = Some(std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../arona_app/assets/setup/index.html"
    )));
    #[cfg(not(debug_assertions))]
    let dev: Option<std::path::PathBuf> = None;
    let page = [Some(installed), dev].into_iter().flatten().find(|p| p.is_file())?;
    let canon = std::fs::canonicalize(page).ok()?;
    let s = canon.to_string_lossy().replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s).replace(' ', "%20");
    Some(format!("file:///{s}"))
}

fn image_format_for_file(path: &str, bytes: &[u8]) -> Option<ImageFormat> {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png") => return Some(ImageFormat::Png),
        Some("jpg" | "jpeg") => return Some(ImageFormat::Jpeg),
        Some("webp") => return Some(ImageFormat::Webp),
        Some("gif") => return Some(ImageFormat::Gif),
        Some("bmp") => return Some(ImageFormat::Bmp),
        Some("ico") => return Some(ImageFormat::Ico),
        Some("tif" | "tiff") => return Some(ImageFormat::Tiff),
        _ => {}
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if bytes.starts_with(b"BM") {
        Some(ImageFormat::Bmp)
    } else if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        Some(ImageFormat::Ico)
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some(ImageFormat::Tiff)
    } else {
        None
    }
}

fn build_dib_from_bgra(w: u32, h: u32, bgra: &[u8]) -> Vec<u8> {
    let Some(row_bytes) = (w as usize).checked_mul(4) else {
        return Vec::new();
    };
    let Some(pixel_bytes) = row_bytes.checked_mul(h as usize) else {
        return Vec::new();
    };
    if w == 0 || h == 0 || bgra.len() < pixel_bytes {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(40 + pixel_bytes);
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for y in (0..h as usize).rev() {
        let start = y * row_bytes;
        out.extend_from_slice(&bgra[start..start + row_bytes]);
    }
    out
}

#[cfg(windows)]
fn write_image_clipboard_win32(dib: &[u8], png: Option<&[u8]>) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::core::w;
    const CF_DIB: u32 = 8;

    unsafe fn put(format: u32, bytes: &[u8]) -> bool {
        if format == 0 || bytes.is_empty() {
            return false;
        }
        unsafe {
            let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else {
                return false;
            };
            let ptr = GlobalLock(mem) as *mut u8;
            if ptr.is_null() {
                let _ = GlobalFree(Some(mem));
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let _ = GlobalUnlock(mem);
            if SetClipboardData(format, Some(HANDLE(mem.0))).is_ok() {
                true
            } else {
                let _ = GlobalFree(Some(mem));
                false
            }
        }
    }

    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let dib_ok = put(CF_DIB, dib);
        let png_ok = png.is_some_and(|p| put(RegisterClipboardFormatW(w!("PNG")), p));
        let _ = CloseClipboard();
        dib_ok || png_ok
    }
}

#[cfg(test)]
mod dib_tests {
    use super::build_dib_from_bgra;

    #[test]
    fn build_dib_from_bgra_writes_header_and_flips_rows_bottom_up() {
        let row0 = [1u8, 2, 3, 255, 4, 5, 6, 255];
        let row1 = [7u8, 8, 9, 255, 10, 11, 12, 255];
        let mut pixels = Vec::with_capacity(16);
        pixels.extend_from_slice(&row0);
        pixels.extend_from_slice(&row1);

        let dib = build_dib_from_bgra(2, 2, &pixels);
        assert_eq!(dib.len(), 40 + 16);
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 2);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 32);
        assert_eq!(&dib[40..48], &row1);
        assert_eq!(&dib[48..56], &row0);
    }
}
