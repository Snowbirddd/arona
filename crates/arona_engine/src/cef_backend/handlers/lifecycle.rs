//! CEF browser lifespan, popup/PiP clients, HWND teardown, and session history visitor.

use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};

use arona_core::url_util::extract_host;
use arona_core::{AdblockEngine, TabHistoryEntry, TabId};
use cef::*;
use parking_lot::{Mutex, RwLock};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetParent, SetWindowPos,
    WS_EX_TOPMOST,
};

use super::super::{
    black_tab, CefSharedState, LiveView, PendingPageContextMenu, SendSync, apply_browser_bounds,
    apply_spellcheck_prefs, cef_str_to_string, cef_userfree_to_string, zoom_factor_to_cef_level,
};
use super::ui_handlers::pending_collapse_urls;
use crate::{WebEvent, WebRect};

wrap_task! {
    struct DestroyBrowserHwndTask {
        hwnd: isize,
    }

    impl Task {
        fn execute(&self) {
            if self.hwnd == 0 {
                return;
            }
            let hwnd = HWND(self.hwnd as *mut core::ffi::c_void);
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

// Dedicated minimal client for native OAuth/SSO & same-site popup windows.
// Keeps `window.opener` connected for OAuth `postMessage` + `window.close()`, while
// closing delayed `about:blank` -> ad-network popunder redirects immediately.
wrap_request_handler! {
    struct AronaPopupRequestHandler {
        shared: Arc<CefSharedState>,
        opener_tab_id: TabId,
        opener_host: String,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let url = request
                .map(|r| CefString::from(&r.url()).to_string())
                .unwrap_or_default();
            if super::network::intercept_external_app(
                &self.shared.tx,
                self.opener_tab_id,
                &url,
                frame.as_deref(),
                &self.opener_host,
                user_gesture != 0,
            ) {
                return 1;
            }
            if frame.is_none_or(|f| f.is_main() == 0) {
                return 0;
            }
            if !url.is_empty()
                && !url.eq_ignore_ascii_case("about:blank")
                && self.shared.adblock.read().should_block_popup(
                    &url,
                    &self.opener_host,
                    true,
                    true,
                )
            {
                let _ = self.shared.tx.send(WebEvent::AdBlocked {
                    tab_id: self.opener_tab_id,
                    url,
                    host: self.opener_host.clone(),
                });

                if let Some(host) = browser.and_then(|b| b.host()) {
                    host.close_browser(1);
                }
                return 1;
            }
            0
        }
    }
}

wrap_load_handler! {
    struct AronaPopupLoadHandler;

    impl LoadHandler {
        fn on_load_error(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            error_code: Errorcode,
            _error_text: Option<&CefString>,
            _failed_url: Option<&CefString>,
        ) {
            if frame.is_some_and(|f| f.is_main() != 0) {
                let code = error_code.get_raw();
                // Auto-close popups that hit DNS sinkholes or connection blocks
                // (ERR_BLOCKED_BY_CLIENT=-20, ERR_CONNECTION_RESET=-101, ERR_CONNECTION_REFUSED=-102,
                // ERR_NAME_NOT_RESOLVED=-105, ERR_INTERNET_DISCONNECTED=-106, ERR_ADDRESS_UNREACHABLE=-109).
                if matches!(code, -20 | -101 | -102 | -105 | -106 | -109)
                    && let Some(host) = browser.and_then(|b| b.host())
                {
                    host.close_browser(1);
                }
            }
        }
    }
}

wrap_client! {
    struct AronaPopupClient {
        request_handler: RequestHandler,
        load_handler: LoadHandler,
    }

    impl Client {
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(self.request_handler.clone())
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(self.load_handler.clone())
        }
    }
}

// Always-on-top LifeSpanHandler + Client for Document Picture-in-Picture popups.
wrap_life_span_handler! {
    struct AronaPipLifeSpanHandler;

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(host) = browser.and_then(|b| b.host()) {
                let raw_hwnd = host.window_handle().0;
                if !raw_hwnd.is_null() {
                    let hwnd = HWND(raw_hwnd.cast());
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
            }
        }
    }
}

wrap_client! {
    struct AronaPipClient;

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(AronaPipLifeSpanHandler::new())
        }
    }
}

wrap_life_span_handler! {
    pub(in super::super) struct AronaLifeSpanHandler {
        tab_id: TabId,
        initial_parent_hwnd: isize,
        parent_hwnd: Arc<AtomicIsize>,
        profile_name: String,
        init_script: Arc<RwLock<Arc<str>>>,
        current_host: Arc<RwLock<String>>,
        shared: Arc<CefSharedState>,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else {
                return;
            };
            if let Some(ctx) = browser.host().and_then(|h| h.request_context()) {
                let (enabled, languages) = self.shared.spellcheck.read().clone();
                apply_spellcheck_prefs(&ctx, enabled, &languages);
            }
            let browser_owned = browser.clone();
            let pending = {
                let mut pending_guard = self.shared.pending.lock();
                let mut views_guard = self.shared.views.lock();
                let Some(pending) = pending_guard.remove(&self.tab_id) else {
                    drop(views_guard);
                    drop(pending_guard);
                    // Tab was closed while browser creation was in flight.
                    if let Some(host) = browser_owned.host() {
                        host.close_browser(1);
                    }
                    return;
                };
                {
                    let mut script_guard = self.init_script.write();
                    if &**script_guard != pending.config.init_script.as_str() {
                        *script_guard = Arc::from(pending.config.init_script.as_str());
                    }
                }
                let live = LiveView {
                    parent_hwnd: Arc::clone(&self.parent_hwnd),
                    profile_name: self.profile_name.clone(),
                    browser: SendSync(browser_owned.clone()),
                    init_script: Arc::clone(&self.init_script),
                    current_host: Arc::clone(&self.current_host),
                    last_bounds: pending.latest_bounds,
                    last_applied_bounds: pending.latest_bounds,
                    last_resize_at: None,
                    resize_flush_scheduled: false,
                };
                views_guard.insert(self.tab_id, live);
                pending
            };

            let current_parent = pending.parent_hwnd.load(Ordering::Acquire);
            self.parent_hwnd.store(current_parent, Ordering::Release);

            if let Some(host) = browser_owned.host() {
                if current_parent != 0 && current_parent != self.initial_parent_hwnd {
                    let child_raw = host.window_handle().0;
                    if !child_raw.is_null() {
                        unsafe {
                            let _ = SetParent(
                                HWND(child_raw.cast()),
                                Some(HWND(current_parent as *mut core::ffi::c_void)),
                            );
                        }
                    }
                }
                if let Some((rect, visible)) = pending.latest_bounds {
                    apply_browser_bounds(&host, rect, visible, None);
                    if visible {
                        black_tab::watch(&self.shared, self.tab_id, black_tab::Trigger::Shown);
                    }
                } else {
                    apply_browser_bounds(&host, WebRect::default(), false, None);
                }
                if pending.pending_muted {
                    host.set_audio_muted(1);
                }
                if let Some(factor) = pending.pending_zoom {
                    host.set_zoom_level(zoom_factor_to_cef_level(factor));
                }
            }

            if !pending.config.initial_url.is_empty()
                && pending.config.initial_url != pending.created_url
            {
                if let Some(host) = extract_host(&pending.config.initial_url) {
                    *self.current_host.write() = host;
                }
                if let Some(frame) = browser_owned.main_frame() {
                    frame.load_url(Some(&CefString::from(pending.config.initial_url.as_str())));
                }
            }

            let _ = self.shared.tx.send(WebEvent::ViewReady {
                tab_id: self.tab_id,
            });
        }

        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            user_gesture: i32,
            popup_features: Option<&PopupFeatures>,
            window_info: Option<&mut WindowInfo>,
            client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            let url = target_url.map(cef_str_to_string).unwrap_or_default();

            // Support Document Picture-in-Picture windows as floating always-on-top popups.
            if target_disposition == WindowOpenDisposition::NEW_PICTURE_IN_PICTURE {
                if let Some(wi) = window_info {
                    let w = popup_features
                        .filter(|f| f.width_set != 0 && f.width >= 160)
                        .map(|f| f.width)
                        .unwrap_or(440);
                    let h = popup_features
                        .filter(|f| f.height_set != 0 && f.height >= 120)
                        .map(|f| f.height)
                        .unwrap_or(260);
                    let mut pip_wi = WindowInfo::default()
                        .set_as_popup(cef::sys::HWND(ptr::null_mut()), "Arona — Picture-in-Picture");
                    pip_wi.ex_style |= WS_EX_TOPMOST.0;
                    pip_wi.bounds = Rect {
                        x: 160,
                        y: 120,
                        width: w,
                        height: h,
                    };
                    pip_wi.runtime_style = RuntimeStyle::ALLOY;
                    *wi = pip_wi;
                }
                if let Some(c) = client {
                    *c = Some(AronaPipClient::new());
                }
                return 0;
            }

            let page_host = self.current_host.read().clone();
            let is_popup_window = matches!(
                target_disposition,
                WindowOpenDisposition::NEW_POPUP | WindowOpenDisposition::NEW_WINDOW
            );
            let has_user_gesture = user_gesture != 0;

            if self.shared.adblock.read().should_block_popup(
                &url,
                &page_host,
                has_user_gesture,
                is_popup_window,
            ) {
                let _ = self.shared.tx.send(WebEvent::AdBlocked {
                    tab_id: self.tab_id,
                    url,
                    host: page_host,
                });

                return 1;
            }

            // `window.open("app://...")`: no window, just the app.
            if super::network::intercept_external_app(
                &self.shared.tx,
                self.tab_id,
                &url,
                None,
                &page_host,
                has_user_gesture,
            ) {
                return 1;
            }

            // Extension URLs never get a native popup: they go through the tab path, which only
            // lets extension pages open their own extension's pages.
            let lower_url = url.trim().to_ascii_lowercase();
            let is_ext_url = lower_url.starts_with("arona-ext://")
                || lower_url.starts_with("chrome-extension://");
            let trusted_url = AdblockEngine::is_trusted_oauth_or_checkout_url(&url);
            let is_oauth_or_js_popup = !is_ext_url && (is_popup_window || trusted_url);

            if is_oauth_or_js_popup {
                // Keep native popup alive so `window.opener` stays connected for OAuth/SSO
                // `postMessage` + `window.close()` flows (e.g. Reddit "Continue with Google").
                if let Some(wi) = window_info {
                    let w = popup_features
                        .filter(|f| f.width_set != 0 && f.width > 200)
                        .map(|f| f.width)
                        .unwrap_or(520);
                    let h = popup_features
                        .filter(|f| f.height_set != 0 && f.height > 200)
                        .map(|f| f.height)
                        .unwrap_or(680);
                    // A page-chosen window must not look like Arona's own sign-in UI.
                    let title = if trusted_url {
                        "Arona — Sign In"
                    } else {
                        "Arona — Popup from a website"
                    };
                    let mut popup_wi = WindowInfo::default()
                        .set_as_popup(cef::sys::HWND(ptr::null_mut()), title);
                    popup_wi.bounds = Rect {
                        x: 120,
                        y: 80,
                        width: w,
                        height: h,
                    };
                    popup_wi.runtime_style = RuntimeStyle::ALLOY;
                    *wi = popup_wi;
                }
                if let Some(c) = client {
                    let req_handler = AronaPopupRequestHandler::new(
                        Arc::clone(&self.shared),
                        self.tab_id,
                        page_host,
                    );
                    *c = Some(AronaPopupClient::new(
                        req_handler,
                        AronaPopupLoadHandler::new(),
                    ));
                }
                return 0;
            }

            if !url.is_empty() && !url.eq_ignore_ascii_case("about:blank") {
                let activate = target_disposition != WindowOpenDisposition::NEW_BACKGROUND_TAB;
                let _ = self.shared.tx.send(WebEvent::NewWindowRequested {
                    tab_id: self.tab_id,
                    url,
                    activate,
                });
            }
            // Cancel native CEF popup for regular target="_blank" links; open as an Arona tab.
            1
        }

        fn do_close(&self, browser: Option<&mut Browser>) -> i32 {
            // Returning 0 tells CEF to post WM_CLOSE to the browser's top-level parent window
            // (GPUI's main browser window), which would close the entire browser when closing
            // a single tab. Defer detaching + destroying ONLY this tab's child HWND to the next
            // CEF UI tick (avoiding synchronous re-entrancy inside DoClose) and return 1.
            if let Some(host) = browser.and_then(|b| b.host()) {
                let raw_hwnd = host.window_handle().0 as isize;
                if raw_hwnd != 0 {
                    let mut task = DestroyBrowserHwndTask::new(raw_hwnd);
                    let _ = post_task(ThreadId::UI, Some(&mut task));
                }
            }
            1
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            if let Some(b) = browser.as_ref() {
                pending_collapse_urls().lock().remove(&b.identifier());
            }
            let stale: Vec<PendingPageContextMenu> = {
                let mut guard = self.shared.pending_context_menus.lock();
                let stale_ids: Vec<u64> = guard
                    .iter()
                    .filter(|(_, entry)| entry.tab_id == self.tab_id)
                    .map(|(&id, _)| id)
                    .collect();
                stale_ids
                    .into_iter()
                    .filter_map(|id| guard.remove(&id))
                    .collect()
            };
            for entry in stale {
                entry.callback.0.cancel();
            }
            self.shared.views.lock().remove(&self.tab_id);
        }
    }
}

wrap_navigation_entry_visitor! {
    struct AronaNavigationEntryVisitor {
        tab_id: TabId,
        tx: flume::Sender<WebEvent>,
        state: Arc<Mutex<(Vec<TabHistoryEntry>, usize)>>,
    }

    impl NavigationEntryVisitor {
        fn visit(
            &self,
            entry: Option<&mut NavigationEntry>,
            current: i32,
            index: i32,
            total: i32,
        ) -> i32 {
            let mut guard = self.state.lock();
            if let Some(entry) = entry
                && entry.is_valid() != 0
            {
                let url = cef_userfree_to_string(&entry.url());
                let title = cef_userfree_to_string(&entry.title());
                if !url.trim().is_empty() {
                    let pushed_idx = guard.0.len();
                    guard.0.push(TabHistoryEntry { url, title });
                    if current != 0 {
                        guard.1 = pushed_idx;
                    }
                }
            }
            if total > 0 && index + 1 >= total && !guard.0.is_empty() {
                let entries = std::mem::take(&mut guard.0);
                let current_index = guard.1.min(entries.len().saturating_sub(1));
                let _ = self.tx.send(WebEvent::SessionHistoryUpdated {
                    tab_id: self.tab_id,
                    entries,
                    current_index,
                });
            }
            1
        }
    }
}

pub(in super::super) fn send_navigation_entries_snapshot(
    tab_id: TabId,
    browser: Option<&mut Browser>,
    tx: &flume::Sender<WebEvent>,
) {
    let Some(host) = browser.and_then(|b| b.host()) else {
        return;
    };
    let mut visitor = AronaNavigationEntryVisitor::new(
        tab_id,
        tx.clone(),
        Arc::new(Mutex::new((Vec::new(), 0))),
    );
    host.navigation_entries(Some(&mut visitor), 0);
}
