//! E2EE sync, pairing, browser import/export, and live-folder methods on BrowserController.

use super::*;

impl BrowserController {
    pub(super) fn save_sync_config(&self, cx: &mut Context<Self>) {
        // Serialised + sequence-ordered so a slow older write can't overwrite a newer one.
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        static LAST: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let cfg = self.sync_config.clone();
        let path = self.sync_config_path.clone();
        cx.background_executor()
            .spawn(async move {
                let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
                if seq < *last {
                    return;
                }
                *last = seq;
                if let Err(err) = cfg.save(&path) {
                    tracing::warn!("failed to save sync vault: {err}");
                }
            })
            .detach();
    }

    /// Entry point for `arona://sync?...` links, the OS protocol handler and the localhost pairing
    /// endpoint. Never pairs directly: pairing uploads the encrypted vault and pulls remote
    /// Boosts/Userscripts, so it waits for an explicit click in Settings > Sync.
    pub fn apply_sync_pairing(&mut self, raw: &str, cx: &mut Context<Self>) {
        if let Err(err) = parse_sync_pairing_input(raw) {
            self.sync_status_msg = Some(err.clone());
            self.show_toast(err, cx);
            return;
        }
        self.pending_sync_pairing = Some(raw.to_owned());
        self.open_settings_page(Some(SettingsSection::Sync), cx);
        self.show_toast("Review the sync server in Settings > Sync before pairing", cx);
    }

    /// User clicked "Pair" on the pending pairing card.
    pub fn confirm_sync_pairing(&mut self, cx: &mut Context<Self>) {
        if let Some(raw) = self.pending_sync_pairing.take() {
            self.pair_sync_server(&raw, cx);
        }
        cx.notify();
    }

    pub fn cancel_sync_pairing(&mut self, cx: &mut Context<Self>) {
        self.pending_sync_pairing = None;
        cx.notify();
    }

    fn pair_sync_server(&mut self, raw: &str, cx: &mut Context<Self>) {
        if !self.sync_config.server_url.trim().is_empty() {
            self.settings_page_open = true;
            self.settings_section = SettingsSection::Sync;
            let msg = "A sync server is already configured — clear it in Settings > Sync before pairing a new server.".to_owned();
            self.sync_status_msg = Some(msg.clone());
            self.show_toast(msg, cx);
            return;
        }
        let pairing = match parse_sync_pairing_input(raw) {
            Ok(p) => p,
            Err(err) => {
                self.sync_status_msg = Some(err.clone());
                self.show_toast(err, cx);
                return;
            }
        };
        let url = normalize_sync_server_url(&pairing.server_url);
        if url.is_empty() {
            return;
        }
        self.sync_config.server_url = url.clone();
        if !pairing.auth_token.is_empty() {
            self.sync_config.auth_token = pairing.auth_token;
        }
        if let Some(pass) = pairing.passphrase.filter(|p| !p.trim().is_empty()) {
            self.sync_config.passphrase = pass;
        }
        if let Some(salt) = pairing.salt_b64.filter(|s| !s.trim().is_empty()) {
            self.sync_config.salt_b64 = salt;
        }
        if self.sync_config.is_configured() {
            self.sync_config.enabled = true;
        }
        self.save_sync_config(cx);
        self.settings_page_open = true;
        self.settings_section = SettingsSection::Sync;
        self.sync_status_msg = Some(format!("Added sync server {url}"));
        self.show_toast(format!("Sync server saved: {url}"), cx);
        if self.sync_config.is_configured() {
            self.sync_now(cx);
        }
    }

    pub fn save_sync_settings(
        &mut self,
        server_url: String,
        auth_token: String,
        passphrase: String,
        cx: &mut Context<Self>,
    ) {
        let url = normalize_sync_server_url(&server_url);
        let token = auth_token.trim().to_owned();
        let pass = passphrase.trim().to_owned();
        self.sync_config.server_url = url.clone();
        self.sync_config.auth_token = token.clone();
        if !pass.is_empty() {
            self.sync_config.passphrase = pass.clone();
        }
        if self.sync_config.is_configured() {
            self.sync_config.enabled = true;
        }
        self.save_sync_config(cx);
        self.sync_status_msg = Some("Registering server endpoint...".to_owned());
        self.sync_busy = true;
        cx.notify();

        let pairing = SyncServerPairing {
            server_url: url,
            auth_token: token,
            passphrase: (!self.sync_config.passphrase.is_empty())
                .then(|| self.sync_config.passphrase.clone()),
            salt_b64: Some(self.sync_config.salt_b64.clone()),
        };
        let salt = self.sync_config.salt_b64.clone();
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let res = sync_register_server(&pairing, &salt);
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv_async().await {
                let _ = this.update(cx, |ctrl, cx| {
                    ctrl.sync_busy = false;
                    match res {
                        Ok(confirmed) => {
                            ctrl.sync_config.server_url = confirmed.server_url.clone();
                            ctrl.sync_config.enabled = ctrl.sync_config.is_configured();
                            ctrl.save_sync_config(cx);
                            ctrl.sync_status_msg =
                                Some(format!("Registered endpoint at {}", confirmed.server_url));
                            ctrl.show_toast("Sync server endpoint added", cx);
                        }
                        Err(err) => {
                            ctrl.sync_status_msg = Some(format!("Saved locally ({err})"));
                            ctrl.show_toast("Saved sync settings locally", cx);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn generate_sync_recovery_key(&mut self, cx: &mut Context<Self>) -> String {
        let key = self.sync_config.generate_recovery_key();
        self.save_sync_config(cx);
        self.sync_status_msg = Some("Generated new E2EE recovery passphrase".to_owned());
        self.show_toast("Generated E2EE recovery key", cx);
        key
    }

    pub fn copy_sync_pairing_link(&mut self, cx: &mut Context<Self>) {
        let pairing = SyncServerPairing {
            server_url: self.sync_config.server_url.clone(),
            auth_token: self.sync_config.auth_token.clone(),
            passphrase: (!self.sync_config.passphrase.is_empty())
                .then(|| self.sync_config.passphrase.clone()),
            salt_b64: Some(self.sync_config.salt_b64.clone()),
        };
        let uri = build_sync_pairing_uri(&pairing);
        // Contains the sync passphrase.
        self.write_secret_to_clipboard(uri, cx);
        self.sync_status_msg = Some("Copied arona://sync pairing link to clipboard".to_owned());
        self.show_toast("Pairing link copied (contains passphrase!)", cx);
    }

    pub fn test_sync_connection(&mut self, cx: &mut Context<Self>) {
        let url = self.sync_config.server_url.clone();
        let token = self.sync_config.auth_token.clone();
        self.sync_busy = true;
        self.sync_status_msg = Some("Testing connection...".to_owned());
        cx.notify();
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(sync_test_server(&url, &token));
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv_async().await {
                let _ = this.update(cx, |ctrl, cx| {
                    ctrl.sync_busy = false;
                    match res {
                        Ok(msg) => {
                            ctrl.sync_status_msg = Some(msg.clone());
                            ctrl.show_toast(msg, cx);
                        }
                        Err(err) => {
                            ctrl.sync_status_msg = Some(err.clone());
                            ctrl.show_toast(err, cx);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toggle_sync_enabled(&mut self, cx: &mut Context<Self>) {
        self.sync_config.enabled = !self.sync_config.enabled;
        self.save_sync_config(cx);
        cx.notify();
    }

    pub fn toggle_sync_collection(&mut self, col: SyncCollection, cx: &mut Context<Self>) {
        match col {
            SyncCollection::Workspace => {
                self.sync_config.sync_workspace = !self.sync_config.sync_workspace
            }
            SyncCollection::Vault => self.sync_config.sync_vault = !self.sync_config.sync_vault,
            SyncCollection::History => {
                self.sync_config.sync_history = !self.sync_config.sync_history
            }
        }
        self.save_sync_config(cx);
        cx.notify();
    }

    pub fn sync_now(&mut self, cx: &mut Context<Self>) {
        if self.sync_busy {
            return;
        }
        let mut cfg = self.sync_config.clone();
        let data = self.data.without_unpinned_tabs();
        let vault = self.password_vault.clone();
        self.sync_busy = true;
        self.sync_status_msg = Some("Encrypting & syncing collections...".to_owned());
        cx.notify();

        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let res = run_sync_cycle(&mut cfg, &data, &vault).map(|out| (cfg, out));
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv_async().await {
                let _ = this.update(cx, |ctrl, cx| {
                    ctrl.sync_busy = false;
                    match res {
                        Ok((new_cfg, outcome)) => {
                            if let Some(ws) = outcome.workspace {
                                // Preserve only this Windows session's live unpinned tabs; never
                                // resurrect stale remote unpinned (`today`) tabs from Sync.
                                let live_today_by_space: Vec<(
                                    SpaceId,
                                    Vec<TabId>,
                                    Option<TabId>,
                                    Option<arona_core::SplitLayout>,
                                )> = ctrl
                                    .data
                                    .spaces
                                    .iter()
                                    .map(|s| (s.id, s.today.clone(), s.active_tab, s.split.clone()))
                                    .collect();
                                let live_today_tabs: Vec<(TabId, Tab)> = live_today_by_space
                                    .iter()
                                    .flat_map(|(_, ids, _, _)| ids.iter().copied())
                                    .filter_map(|tid| {
                                        ctrl.data.tabs.get(&tid).cloned().map(|t| (tid, t))
                                    })
                                    .collect();

                                ws.apply_into(&mut ctrl.data);
                                ctrl.data = ctrl.data.without_unpinned_tabs();

                                for (tid, tab) in live_today_tabs {
                                    ctrl.data.tabs.entry(tid).or_insert(tab);
                                }
                                for (sid, today_ids, prev_active, prev_split) in live_today_by_space
                                {
                                    if let Some(sp) =
                                        ctrl.data.spaces.iter_mut().find(|s| s.id == sid)
                                    {
                                        for tid in today_ids {
                                            if ctrl.data.tabs.contains_key(&tid)
                                                && !sp.contains_pinned_tab(tid)
                                                && !ctrl.data.favorites.iter().any(|f| f.tab_id == tid)
                                                && !sp.today.contains(&tid)
                                            {
                                                sp.today.push(tid);
                                            }
                                        }
                                        if let Some(act) = prev_active
                                            && ctrl.data.tabs.contains_key(&act)
                                        {
                                            sp.active_tab = Some(act);
                                        }
                                        if let Some(split) = prev_split
                                            && split
                                                .panes
                                                .iter()
                                                .all(|tid| ctrl.data.tabs.contains_key(tid))
                                        {
                                            sp.split = Some(split);
                                        }
                                    }
                                }
                            }
                            if let Some(v) = outcome.vault {
                                v.apply_into(&mut ctrl.password_vault);
                                ctrl.save_password_vault(cx);
                            }
                            if let Some(h) = outcome.history {
                                h.apply_into(&mut ctrl.data);
                            }
                            ctrl.sync_config = new_cfg;
                            ctrl.save_sync_config(cx);
                            ctrl.sync_adblock_to_engine(cx);
                            ctrl.ensure_visible_views_created();
                            ctrl.mark_dirty(cx);
                            let summary = format!("Synced: {}", outcome.synced.join(", "));
                            ctrl.sync_status_msg = Some(summary.clone());
                            ctrl.show_toast(summary, cx);
                        }
                        Err(err) => {
                            ctrl.sync_status_msg = Some(err.clone());
                            ctrl.show_toast(err, cx);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn set_live_folder_feed(
        &mut self,
        folder_id: FolderId,
        feed_url: String,
        refresh_minutes: u32,
        cx: &mut Context<Self>,
    ) {
        let clean = feed_url.trim().to_owned();
        if clean.is_empty() {
            self.show_toast("Enter an RSS, Atom, or JSON feed URL", cx);
            return;
        }
        self.data.set_live_folder_feed(folder_id, clean, refresh_minutes);
        self.mark_dirty(cx);
        self.refresh_live_folder(folder_id, cx);
        cx.notify();
    }

    pub fn remove_live_folder_feed(&mut self, folder_id: FolderId, cx: &mut Context<Self>) {
        if self.data.remove_live_folder_feed(folder_id) {
            self.mark_dirty(cx);
            self.show_toast("Disconnected Live Folder feed", cx);
        }
    }

    pub fn refresh_live_folder(&mut self, folder_id: FolderId, cx: &mut Context<Self>) {
        let Some(feed_url) = self
            .data
            .live_folder_for(folder_id)
            .map(|f| f.feed_url.clone())
        else {
            self.show_toast("No Live Folder feed configured", cx);
            return;
        };
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let res = fetch_live_feed(&feed_url, 15);
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv_async().await {
                let _ = this.update(cx, |ctrl, cx| {
                    ctrl.apply_live_folder_result(folder_id, res, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn apply_live_folder_result(
        &mut self,
        folder_id: FolderId,
        result: Result<Vec<LiveFeedItem>, String>,
        cx: &mut Context<Self>,
    ) {
        let items = match result {
            Ok(items) => {
                if let Some(lf) = self
                    .data
                    .live_folders
                    .iter_mut()
                    .find(|f| f.folder_id == folder_id)
                {
                    lf.last_synced_at = Some(Utc::now());
                    lf.last_error = None;
                }
                items
            }
            Err(err) => {
                if let Some(lf) = self
                    .data
                    .live_folders
                    .iter_mut()
                    .find(|f| f.folder_id == folder_id)
                {
                    lf.last_error = Some(err.clone());
                }
                self.mark_dirty(cx);
                self.show_toast(format!("Live Folder sync failed: {err}"), cx);
                return;
            }
        };

        let mut target_space_info: Option<(usize, ProfileId)> = None;
        for (idx, space) in self.data.spaces.iter().enumerate() {
            if has_folder_in_nodes(&space.pinned, folder_id) {
                target_space_info = Some((idx, space.profile_id));
                break;
            }
        }
        let Some((space_idx, profile_id)) = target_space_info else {
            self.mark_dirty(cx);
            cx.notify();
            return;
        };

        let mut existing_tab_ids: Vec<TabId> = Vec::new();
        let mut preserved_subfolders: Vec<SidebarNode> = Vec::new();
        if let Some(children) =
            find_folder_children_mut(&mut self.data.spaces[space_idx].pinned, folder_id)
        {
            for node in children.iter() {
                match node {
                    SidebarNode::Tab { tab_id } => existing_tab_ids.push(*tab_id),
                    SidebarNode::Folder { .. } => preserved_subfolders.push(node.clone()),
                }
            }
        }

        let mut used_existing: HashSet<TabId> = HashSet::new();
        let mut seen_urls: HashSet<String> = HashSet::new();
        let mut synced_children: Vec<SidebarNode> =
            Vec::with_capacity(items.len() + preserved_subfolders.len());

        for item in items {
            let url = item.url.trim().to_owned();
            if url.is_empty() || !seen_urls.insert(url.clone()) {
                continue;
            }
            let title = if item.title.trim().is_empty() {
                display_host(&url)
            } else {
                item.title.clone()
            };

            let matched_tid = existing_tab_ids.iter().copied().find(|tid| {
                !used_existing.contains(tid)
                    && self.data.tabs.get(tid).is_some_and(|t| {
                        t.pinned_url.as_deref() == Some(url.as_str()) || t.url == url
                    })
            });

            if let Some(tid) = matched_tid {
                used_existing.insert(tid);
                if let Some(tab) = self.data.tabs.get_mut(&tid) {
                    if tab.pinned_url.is_none() {
                        tab.pinned_url = Some(url.clone());
                    }
                    if !title.trim().is_empty() {
                        tab.title = title;
                    }
                }
                synced_children.push(SidebarNode::Tab { tab_id: tid });
            } else {
                let mut tab = Tab::new(profile_id, url.clone(), title);
                tab.pinned_url = Some(url);
                let tid = tab.id;
                self.data.tabs.insert(tid, tab);
                synced_children.push(SidebarNode::Tab { tab_id: tid });
            }
        }

        synced_children.extend(preserved_subfolders);

        if let Some(children) =
            find_folder_children_mut(&mut self.data.spaces[space_idx].pinned, folder_id)
        {
            *children = synced_children;
        }

        let stale_ids: Vec<TabId> = existing_tab_ids
            .into_iter()
            .filter(|tid| !used_existing.contains(tid))
            .collect();

        if !stale_ids.is_empty() {
            let mut still_referenced: HashSet<TabId> = HashSet::new();
            for fav in &self.data.favorites {
                still_referenced.insert(fav.tab_id);
            }
            let mut pinned_buf = Vec::new();
            for space in &self.data.spaces {
                still_referenced.extend(space.today.iter().copied());
                pinned_buf.clear();
                space.collect_pinned_tab_ids(&mut pinned_buf);
                still_referenced.extend(pinned_buf.iter().copied());
            }

            for stale_id in stale_ids {
                if still_referenced.contains(&stale_id) {
                    continue;
                }
                for space in &mut self.data.spaces {
                    if let Some(split) = &mut space.split
                        && split.contains(stale_id)
                        && !split.remove_pane(stale_id)
                    {
                        let rem = split.panes.first().copied();
                        space.split = None;
                        if space.active_tab == Some(stale_id) {
                            space.active_tab = rem;
                        }
                    }
                    if space.active_tab == Some(stale_id) {
                        space.active_tab = space.today.first().copied();
                    }
                }
                self.data.tabs.remove(&stale_id);
                self.mru_tabs.retain(|&id| id != stale_id);
                self.clear_tab_runtime_stats(stale_id);
                self.engine.close_view(stale_id);
            }
        }

        self.mark_dirty(cx);
        self.ensure_visible_views_created();
        self.show_toast("Live Folder synced", cx);
    }

    pub(super) fn apply_zen_icons(&mut self, icons: Vec<(String, ImportedIconFormat, Vec<u8>)>) {
        if icons.is_empty() {
            return;
        }
        let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::with_capacity(icons.len());
        for (host, fmt, bytes) in icons {
            let path = store::favicon_cache_path_with_ext(
                &self.favicon_cache_dir,
                &host,
                fmt.ext(),
            );
            writes.push((path, bytes.clone()));
            let img_fmt = match fmt {
                ImportedIconFormat::Png => ImageFormat::Png,
                ImportedIconFormat::Svg => ImageFormat::Svg,
                ImportedIconFormat::Jpeg => ImageFormat::Jpeg,
                ImportedIconFormat::Webp => ImageFormat::Webp,
            };
            self.favicons
                .insert(host, Arc::new(Image::from_bytes(img_fmt, bytes)));
        }
        // Disk cache writes happen off the UI thread.
        let dir = self.favicon_cache_dir.clone();
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(&dir);
            for (path, bytes) in writes {
                let _ = std::fs::write(path, bytes);
            }
        });
    }

    pub fn refresh_zen_profiles(&mut self, cx: &mut Context<Self>) {
        self.zen_profiles = discover_zen_profiles();
        self.browser_profiles = discover_browser_profiles();
        if self.zen_profiles.is_empty() && self.browser_profiles.is_empty() {
            self.show_toast("No browser profiles detected locally", cx);
        } else {
            self.show_toast(
                format!("Found {} browser profile(s)", self.browser_profiles.len()),
                cx,
            );
        }
    }

    pub fn import_zen_profile(&mut self, profile_dir: PathBuf, cx: &mut Context<Self>) {
        match run_zen_import(&profile_dir, &mut self.data) {
            Ok(res) => {
                self.apply_zen_icons(res.icons);
                let summary = format!(
                    "Imported Zen workspace ({}): {} Space(s), {} Folder(s), {} Favorite(s), {} Pinned tab(s), {} open tab(s)",
                    res.profile_name,
                    res.spaces_imported,
                    res.folders_imported,
                    res.favorites_imported,
                    res.pinned_tabs_imported,
                    res.today_tabs_imported,
                );
                self.last_zen_import_summary = Some(summary.clone());
                self.last_import_summary = Some(summary.clone());
                self.sync_adblock_to_engine(cx);
                self.mark_dirty(cx);
                self.ensure_visible_views_created();
                self.show_toast(summary, cx);
            }
            Err(err) => {
                let msg = format!("Zen import failed: {err}");
                self.last_zen_import_summary = Some(msg.clone());
                self.last_import_summary = Some(msg.clone());
                self.show_toast(msg, cx);
            }
        }
    }

    pub fn refresh_browser_profiles(&mut self, cx: &mut Context<Self>) {
        self.browser_profiles = discover_browser_profiles();
        self.zen_profiles = discover_zen_profiles();
        self.show_toast(
            format!("Detected {} browser profile(s)", self.browser_profiles.len()),
            cx,
        );
    }

    pub fn import_browser_history(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(profile) = self.browser_profiles.get(idx).cloned() else {
            return;
        };
        match import_history_from_profile(&profile, &mut self.data) {
            Ok(rep) => {
                self.mark_dirty(cx);
                let msg = format!(
                    "History imported from {}: +{} new, {} updated ({} skipped)",
                    rep.source, rep.added, rep.updated, rep.skipped
                );
                self.last_import_summary = Some(msg.clone());
                self.show_toast(msg, cx);
            }
            Err(err) => {
                let msg = format!("History import failed ({}): {err}", profile.browser.label());
                self.last_import_summary = Some(msg.clone());
                self.show_toast(msg, cx);
            }
        }
    }

    pub fn import_browser_history_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match import_history_from_path(&path, &mut self.data) {
            Ok(rep) => {
                self.mark_dirty(cx);
                let msg = format!(
                    "History imported from {}: +{} new, {} updated ({} skipped)",
                    rep.source, rep.added, rep.updated, rep.skipped
                );
                self.last_import_summary = Some(msg.clone());
                self.show_toast(msg, cx);
            }
            Err(err) => {
                let msg = format!("History import failed: {err}");
                self.last_import_summary = Some(msg.clone());
                self.show_toast(msg, cx);
            }
        }
    }

    pub fn import_browser_bookmarks(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(profile) = self.browser_profiles.get(idx).cloned() else {
            return;
        };
        let msg = match import_bookmarks_from_profile(&profile, &mut self.data) {
            Ok(0) => format!("No http(s) bookmarks found in {}", profile.browser.label()),
            Ok(n) => {
                self.mark_dirty(cx);
                cx.notify();
                format!(
                    "Imported {n} bookmark(s) into \"Imported Bookmarks ({})\"",
                    profile.browser.label()
                )
            }
            Err(err) => format!("Bookmark import failed ({}): {err}", profile.browser.label()),
        };
        self.last_import_summary = Some(msg.clone());
        self.show_toast(msg, cx);
    }

    pub fn import_browser_passwords(
        &mut self,
        idx: usize,
        primary_pw: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.browser_profiles.get(idx).cloned() else {
            return;
        };
        match import_passwords_from_profile(&profile, primary_pw, &mut self.password_vault) {
            Ok(rep) => {
                self.save_password_vault(cx);
                self.push_autofill_candidates_all_visible();
                let mut msg = format!(
                    "Passwords imported from {}: +{} new, {} updated",
                    rep.source, rep.added, rep.updated
                );
                if rep.skipped_app_bound > 0 {
                    msg.push_str(&format!(" ({} v20 app-bound skipped)", rep.skipped_app_bound));
                }
                if let Some(note) = rep.error_note {
                    msg = format!("{msg}. {note}");
                }
                self.last_import_summary = Some(msg.clone());
                self.show_toast(
                    format!("Passwords: +{} new, {} updated", rep.added, rep.updated),
                    cx,
                );
            }
            Err(err) => {
                let msg = format!("Password import failed ({}): {err}", profile.browser.label());
                self.last_import_summary = Some(msg.clone());
                self.show_toast(msg, cx);
            }
        }
    }

    pub fn import_browser_all(&mut self, idx: usize, primary_pw: &str, cx: &mut Context<Self>) {
        let Some(profile) = self.browser_profiles.get(idx).cloned() else {
            return;
        };
        let mut parts = Vec::new();
        let mut errs = Vec::new();

        if profile.has_history {
            match import_history_from_profile(&profile, &mut self.data) {
                Ok(h) => parts.push(format!("History +{} / {} upd", h.added, h.updated)),
                Err(e) => errs.push(format!("History: {e}")),
            }
        }
        if profile.has_passwords {
            match import_passwords_from_profile(&profile, primary_pw, &mut self.password_vault) {
                Ok(p) => {
                    self.save_password_vault(cx);
                    self.push_autofill_candidates_all_visible();
                    parts.push(format!("Passwords +{} / {} upd", p.added, p.updated));
                    if let Some(note) = p.error_note {
                        errs.push(note);
                    }
                }
                Err(e) => errs.push(format!("Passwords: {e}")),
            }
        }
        if profile.has_bookmarks() {
            match import_bookmarks_from_profile(&profile, &mut self.data) {
                Ok(n) => parts.push(format!("Bookmarks +{n}")),
                Err(e) => errs.push(format!("Bookmarks: {e}")),
            }
        }
        if profile.has_zen_workspace {
            match run_zen_import(&profile.profile_dir, &mut self.data) {
                Ok(z) => {
                    self.apply_zen_icons(z.icons);
                    parts.push(format!(
                        "Zen {} spaces, {} favs, {} pins",
                        z.spaces_imported, z.favorites_imported, z.pinned_tabs_imported
                    ));
                    self.sync_adblock_to_engine(cx);
                    self.ensure_visible_views_created();
                }
                Err(e) => errs.push(format!("Workspace: {e}")),
            }
        }

        self.mark_dirty(cx);
        let source = format!("{} ({})", profile.browser.label(), profile.profile_name);
        let summary = if errs.is_empty() {
            format!("Imported from {source}: {}", parts.join(" · "))
        } else if parts.is_empty() {
            format!("Import from {source} failed: {}", errs.join(" | "))
        } else {
            format!(
                "Imported from {source}: {} (Note: {})",
                parts.join(" · "),
                errs.join(" | ")
            )
        };
        self.last_import_summary = Some(summary.clone());
        self.show_toast(summary, cx);
    }

    pub fn import_passwords_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let result = import_passwords_from_file(&path, &mut self.password_vault);
        // Remove temporary plaintext cache copies created by Android SAF file picking.
        if let Some(parent) = path.parent() {
            if parent.parent().and_then(|p| p.file_name()).is_some_and(|n| n == "picked") {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir(parent);
            }
        }
        match result {
            Ok(rep) => {
                self.save_password_vault(cx);
                self.push_autofill_candidates_all_visible();
                let msg = format!(
                    "Imported {} CSV/JSON: +{} new, {} updated ({} skipped)",
                    rep.source, rep.added, rep.updated, rep.skipped_empty
                );
                self.last_import_summary = Some(msg.clone());
                self.show_toast(msg, cx);
            }
            Err(err) => {
                let msg = format!("File import failed: {err}");
                self.last_import_summary = Some(msg.clone());
                self.show_toast(msg, cx);
            }
        }
    }

    pub fn export_passwords_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.with_reauth(cx, move |this, cx| {
            let csv = this.password_vault.export_csv();
            let res = write_export_file(&path, csv.as_bytes());
            match res {
                Ok(()) => {
                    let msg = format!(
                        "Exported {} login(s) to {}",
                        this.password_vault.entries.len(),
                        path.display()
                    );
                    this.last_import_summary = Some(msg.clone());
                    this.show_toast(msg, cx);
                }
                Err(err) => {
                    this.show_toast(format!("Password CSV export failed: {err}"), cx);
                }
            }
        });
    }
}

fn write_export_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(target_os = "android")]
    if let Some(fd_str) = path.to_str().and_then(|s| s.strip_prefix("/proc/self/fd/"))
        && let Ok(fd) = fd_str.parse::<std::os::unix::io::RawFd>()
        && fd >= 0
    {
        use std::io::Write as _;
        use std::os::unix::io::FromRawFd as _;
        // SAFETY: `MainActivity.createdPath` detached this writable SAF descriptor for this call.
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        file.write_all(bytes)?;
        return file.flush();
    }
    std::fs::write(path, bytes)
}
