//! Links that open desktop apps (`discord://`, `mailto:`), the system-wide Mini Window shortcut,
//! and the Command Bar's link lists and "Pin to folder".

use super::*;

/// Answers sooner than this are a key press meant for the page, not for the dialog.
const PROMPT_GUARD: Duration = Duration::from_millis(600);
/// Allowed sites may open their app at most this often.
const REOPEN_DELAY: Duration = Duration::from_secs(1);
/// A host the user went back from is not asked about again in that tab for this long.
const BLOCKED_PAGE_RETRY: Duration = Duration::from_secs(10);

impl BrowserController {
    /// A page asked to open a desktop app: opens it when the site is allowed, asks otherwise.
    pub(super) fn request_external_app(
        &mut self,
        tab_id: TabId,
        raw_url: &str,
        host: String,
        user_gesture: bool,
        cx: &mut Context<Self>,
    ) {
        use arona_core::url_util::{external_app_scheme, external_app_url};
        let (Some(scheme), Some(url)) = (external_app_scheme(raw_url), external_app_url(raw_url)) else {
            return;
        };
        let peek = self.peek_sessions.get(&tab_id);
        let peek_window = peek.and_then(|p| p.window_handle);
        // Background tabs may not open or ask for anything, nor may a page that was just refused.
        if self.external_app_prompt
            || (peek.is_none() && !self.data.is_tab_visible(tab_id) && !self.is_pip_tab(tab_id))
            || (!user_gesture && self.external_app_declined == Some(tab_id))
        {
            return;
        }
        let Some(app) = arona_ui_kit::win_util::app_name_for_scheme(&scheme) else {
            // Pages probe for apps from hidden frames; say it once, then only after a click.
            self.external_app_declined = Some(tab_id);
            self.show_toast(format!("No app on this PC opens {scheme}: links"), cx);
            return;
        };
        let rule = (host.clone(), scheme.clone());
        if self.data.external_apps_allowed.contains(&rule) {
            if self.external_app_opened_at.is_none_or(|t| t.elapsed() > REOPEN_DELAY) {
                self.external_app_opened_at = Some(Instant::now());
                arona_ui_kit::win_util::open_external_app(url);
            }
            return;
        }
        let Some(window) = peek_window.or(self.main_window_handle) else {
            return;
        };
        self.external_app_prompt = true;
        let site = if host.is_empty() { "This page".to_owned() } else { host.clone() };
        // "Always" needs a site to remember, and private browsing leaves nothing behind.
        let can_remember = !host.is_empty() && !self.data.active_profile().incognito;
        cx.spawn(async move |this, cx| {
            let shown_at = Instant::now();
            let title = format!("Open {app}?");
            let detail = format!("{site} wants to open {app} with a {scheme}: link.");
            let mut answers = vec!["Open", "Cancel"];
            if can_remember {
                answers.insert(1, "Always open for this site");
            }
            let reply = cx.update(|cx| {
                window.update(cx, |_, window, cx| {
                    window.prompt(gpui::PromptLevel::Info, &title, Some(&detail), &answers, cx)
                })
            });
            // A closed dialog or window counts as Cancel.
            let picked = match reply {
                Ok(rx) => rx.await.ok().and_then(|i| answers.get(i).copied()),
                Err(_) => None,
            }
            .filter(|a| *a != "Cancel" && shown_at.elapsed() > PROMPT_GUARD);
            let _ = this.update(cx, |this, cx| {
                this.external_app_prompt = false;
                let Some(answer) = picked else {
                    this.external_app_declined = Some(tab_id);
                    return;
                };
                this.external_app_declined = None;
                if answer != "Open" {
                    this.data.external_apps_allowed.insert(rule);
                    this.mark_dirty(cx);
                }
                this.external_app_opened_at = Some(Instant::now());
                arona_ui_kit::win_util::open_external_app(url);
            });
        })
        .detach();
    }

    /// A page that a filter list blocks as a whole was stopped: asks whether to open it anyway.
    pub(super) fn request_blocked_page(&mut self, tab_id: TabId, url: String, cx: &mut Context<Self>) {
        let host = arona_core::url_util::extract_host(&url).unwrap_or_default();
        let peek = self.peek_sessions.get(&tab_id);
        let peek_window = peek.and_then(|p| p.window_handle);
        if self.external_app_prompt
            || self
                .page_blocked_declined
                .as_ref()
                .is_some_and(|(t, h, at)| *t == tab_id && *h == host && at.elapsed() < BLOCKED_PAGE_RETRY)
        {
            return;
        }
        if peek.is_none() && !self.data.is_tab_visible(tab_id) && !self.is_pip_tab(tab_id) {
            self.show_toast(format!("Blocked {host}, a filter list marks it as unsafe"), cx);
            return;
        }
        let Some(window) = peek_window.or(self.main_window_handle) else {
            return;
        };
        self.external_app_prompt = true;
        cx.spawn(async move |this, cx| {
            let shown_at = Instant::now();
            let title = format!("Open {host} anyway?");
            let detail = "One of your filter lists blocks this page. Such pages are often scams, malware or ads.";
            let answers = ["Go back", "Open anyway"];
            let reply = cx.update(|cx| {
                window.update(cx, |_, window, cx| {
                    window.prompt(gpui::PromptLevel::Warning, &title, Some(detail), &answers, cx)
                })
            });
            // A closed dialog or window counts as going back.
            let open = match reply {
                Ok(rx) => rx.await.ok() == Some(1),
                Err(_) => false,
            } && shown_at.elapsed() > PROMPT_GUARD;
            let _ = this.update(cx, |this, _| {
                this.external_app_prompt = false;
                if open {
                    this.engine.allow_page(&url);
                    this.engine.navigate(tab_id, &url);
                } else {
                    this.page_blocked_declined = Some((tab_id, host, Instant::now()));
                }
            });
        })
        .detach();
    }

    pub fn forget_external_app(&mut self, rule: &(String, String), cx: &mut Context<Self>) {
        self.data.external_apps_allowed.remove(rule);
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn set_mini_window_global(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.data.mini_window_global = enabled;
        self.apply_global_hotkey(cx);
        self.mark_dirty(cx);
        cx.notify();
    }

    /// Registers or releases the system-wide Mini Window shortcut to match the settings.
    pub fn apply_global_hotkey(&mut self, cx: &mut Context<Self>) {
        self.global_hotkey = None;
        if !self.data.mini_window_global {
            return;
        }
        let chord = arona_core::shortcuts::binding_for("open_little_arc", &self.data.shortcut_overrides);
        let (tx, rx) = flume::unbounded();
        self.global_hotkey = arona_ui_kit::win_util::GlobalHotkey::register(&chord, move || {
            let _ = tx.send(());
        });
        if self.global_hotkey.is_none() {
            self.show_toast(format!("{chord} is already used by another app"), cx);
            return;
        }
        // Ends when the hotkey thread drops `tx`.
        cx.spawn(async move |this, cx| {
            while rx.recv_async().await.is_ok() {
                let open = this.update(cx, |this, cx| this.execute_action(BrowserAction::OpenMiniWindow, cx));
                if open.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Opens every link in its own tab and shows the first one.
    pub fn open_url_list(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        let count = urls.len();
        // Last to first with the first one active, as new tabs go on top of the list.
        for (i, url) in urls.into_iter().enumerate().rev() {
            self.open_url_in_new_tab(url, i == 0, cx);
        }
        self.show_toast(format!("Opened {count} links"), cx);
    }

    /// Moves the current tab into a folder, in this Space or another one.
    pub(super) fn pin_active_tab_to(&mut self, space: SpaceId, folder: FolderId, cx: &mut Context<Self>) {
        let Some(tab) = self.data.active_tab_id() else {
            self.show_toast("No tab to pin", cx);
            return;
        };
        if self.data.active_space_id != space {
            if self.data.favorites.iter().any(|f| f.tab_id == tab) {
                self.data.demote_favorite(tab);
            }
            self.move_tab_to_space(tab, space, cx);
        }
        self.data.pin_tab_in(tab, space, Some(folder));
        self.mark_dirty(cx);
        self.show_toast("Pinned to folder", cx);
        cx.notify();
    }
}
