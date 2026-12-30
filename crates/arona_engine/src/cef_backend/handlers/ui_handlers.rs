//! CEF UI, display, load, permission, keyboard, focus, context menu, dialog, and client handlers.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use arona_core::url_util::extract_host;
use arona_core::{AdblockEngine, PermissionDecision, SitePermissionKind, TabId};
use cef::sys::MSG;
use cef::*;
use parking_lot::{Mutex, RwLock};
use serde::Deserialize;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow, IsWindowVisible,
};

use super::super::downloads::AronaDownloadHandler;
use super::super::extensions::inject_matching_extension_scripts;
use super::super::black_tab;
use super::super::{
    CefSharedState, PendingPageContextMenu, SendSync, SitePermissionRules, cef_str_to_string,
    cef_userfree_to_string, page_is_running,
};
use super::super::bundle_mailbox;
use super::app::{BRIDGE_MSG_NAME, BUNDLE_URL, build_document_start_bundle, strip_url_fragment};
use super::lifecycle::{AronaLifeSpanHandler, send_navigation_entries_snapshot};
use super::network::AronaRequestHandler;
use crate::{PageContextMenuInfo, ShortcutKey, WebEvent, WebRect};

// CEF event flags (from cef_event_flags_t).
const EVENTFLAG_SHIFT_DOWN: u32 = 1 << 1;
const EVENTFLAG_CONTROL_DOWN: u32 = 1 << 2;
const EVENTFLAG_ALT_DOWN: u32 = 1 << 3;

/// Per tab: (page URL without fragment, engine it was computed with, generic cosmetic
/// exceptions or `None` when generic hiding is off for that page).
pub(in super::super) type GenericCosmeticCache =
    Arc<Mutex<Option<(String, Weak<AdblockEngine>, Option<HashSet<String>>)>>>;

/// Runs a tab's init script on `frame` unless it was built for another host. The stored
/// script lags a cross-site navigation until `UrlChanged` reaches the UI, and the first copy
/// to run sets `__arcBridgeInstalled`, which would lock out the right site's script.
pub(in super::super) fn run_init_script(frame: &Frame, url: &str, script: &str) {
    let host = extract_host(url).unwrap_or_default();
    if script.is_empty() || !arona_core::boosts::init_script_matches_host(script, &host) {
        return;
    }
    frame.execute_java_script(
        Some(&CefString::from(script)),
        Some(&CefString::from(url)),
        0,
    );
}

static PENDING_COLLAPSE_URLS: OnceLock<Mutex<HashMap<i32, Vec<String>>>> = OnceLock::new();

pub(super) fn pending_collapse_urls() -> &'static Mutex<HashMap<i32, Vec<String>>> {
    PENDING_COLLAPSE_URLS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
pub(super) enum BridgeMessage {
    #[serde(rename = "peek")]
    Peek {
        url: String,
        #[serde(default)]
        auto: bool,
    },
    #[serde(rename = "download")]
    Download { url: String },
    #[serde(rename = "zapped")]
    Zapped {
        selector: String,
        #[serde(default)]
        nonce: String,
    },
    #[serde(rename = "zap_exit")]
    ZapExit,
    #[serde(rename = "adblock_filter_picked")]
    AdblockFilterPicked {
        rule: String,
        #[serde(default)]
        nonce: String,
    },
    #[serde(rename = "media")]
    Media { playing: bool, title: String },
    #[serde(rename = "autofill_probe")]
    AutofillProbe,
    #[serde(rename = "autofill_request")]
    AutofillRequest {
        entry_id: String,
        /// left, top, width, height in physical pixels of the page.
        #[serde(default)]
        field: Option<[i32; 4]>,
    },
    #[serde(rename = "autofill_result")]
    AutofillResult {
        filled_username: bool,
        filled_password: bool,
    },
    #[serde(rename = "login_submitted")]
    LoginSubmitted { username: String, password: String },
    #[serde(rename = "install_store_extension")]
    InstallStoreExtension { url: String },
    #[serde(rename = "pip_no_video")]
    PipNoVideo,
    #[serde(rename = "pip_video_size")]
    PipVideoSize { width: u32, height: u32 },
    #[serde(rename = "setup_done")]
    SetupDone(crate::SetupChoices),
    #[serde(rename = "hover_link")]
    HoverLink { url: String },
    #[serde(rename = "page_running")]
    PageRunning,
    #[serde(rename = "cosmetic_query")]
    CosmeticQuery {
        #[serde(default)]
        classes: Vec<String>,
        #[serde(default)]
        ids: Vec<String>,
    },
    #[serde(rename = "userscript")]
    Userscript {
        #[serde(default)]
        token: String,
        op: String,
        #[serde(default)]
        data: serde_json::Value,
    },
}

wrap_download_image_callback! {
    struct AronaFaviconCallback {
        tab_id: TabId,
        tx: flume::Sender<WebEvent>,
    }

    impl DownloadImageCallback {
        fn on_download_image_finished(
            &self,
            image_url: Option<&CefString>,
            _http_status_code: i32,
            image: Option<&mut Image>,
        ) {
            let favicon_url = image_url.map(cef_str_to_string).unwrap_or_default();
            let png_bytes = image.and_then(|img| {
                let mut pw = 0_i32;
                let mut ph = 0_i32;
                let bin = img.as_png(1.0, 1, Some(&mut pw), Some(&mut ph))?;
                let sz = bin.size();
                if sz == 0 || sz > 512 * 1024 {
                    return None;
                }
                let mut buf = vec![0_u8; sz];
                let copied = bin.data(Some(&mut buf), 0);
                buf.truncate(copied);
                if buf.len() >= 8 && &buf[..8] == b"\x89PNG\r\n\x1a\n" {
                    Some(buf)
                } else {
                    None
                }
            });

            if png_bytes.is_some() || !favicon_url.is_empty() {
                let _ = self.tx.send(WebEvent::FaviconChanged {
                    tab_id: self.tab_id,
                    favicon_url,
                    png_bytes,
                });
            }
        }
    }
}

wrap_download_image_callback! {
    pub(crate) struct AronaPageImageCallback {
        tab_id: TabId,
        requested_url: String,
        action: crate::PageImageAction,
        tx: flume::Sender<WebEvent>,
    }

    impl DownloadImageCallback {
        fn on_download_image_finished(
            &self,
            image_url: Option<&CefString>,
            _http_status_code: i32,
            image: Option<&mut Image>,
        ) {
            let url = image_url
                .map(cef_str_to_string)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| self.requested_url.clone());
            let png_bytes = image.and_then(|img| {
                let mut pw = 0_i32;
                let mut ph = 0_i32;
                let bin = img.as_png(1.0, 1, Some(&mut pw), Some(&mut ph))?;
                let sz = bin.size();
                if sz == 0 || sz > 64 * 1024 * 1024 {
                    return None;
                }
                let mut buf = vec![0_u8; sz];
                let copied = bin.data(Some(&mut buf), 0);
                buf.truncate(copied);
                if buf.len() >= 8 && buf[..8] == [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] {
                    Some(buf)
                } else {
                    None
                }
            });

            let _ = self.tx.send(WebEvent::PageImageFetched {
                tab_id: self.tab_id,
                url,
                action: self.action,
                png_bytes,
            });
        }
    }
}

wrap_task! {
    pub(super) struct FlushCollapseUrlsTask {
        browser: Browser,
    }

    impl Task {
        fn execute(&self) {
            let bid = self.browser.identifier();
            let Some(urls) = pending_collapse_urls().lock().remove(&bid) else {
                return;
            };
            if urls.is_empty() {
                return;
            }
            if let Some(frame) = self.browser.main_frame()
                && let Ok(urls_json) = serde_json::to_string(&urls)
            {
                let frame_url = cef_userfree_to_string(&frame.url());
                let js = format!(
                    "if (window.__aronaCollapseUrls) {{ window.__aronaCollapseUrls({urls_json}); }} \
                     else {{ (window.__aronaPendingCollapse = window.__aronaPendingCollapse || []).push(...{urls_json}); }}"
                );
                frame.execute_java_script(
                    Some(&CefString::from(js.as_str())),
                    Some(&CefString::from(frame_url.as_str())),
                    0,
                );
            }
        }
    }
}

wrap_display_handler! {
    struct AronaDisplayHandler {
        tab_id: TabId,
        current_host: Arc<RwLock<String>>,
        tx: flume::Sender<WebEvent>,
        last_status: Arc<Mutex<String>>,
        last_favicon: Arc<Mutex<String>>,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            if frame.as_ref().is_some_and(|f| f.is_main() == 0) {
                return;
            }
            let url_str = url.map(cef_str_to_string).unwrap_or_default();
            if let Some(host) = extract_host(&url_str) {
                *self.current_host.write() = host;
            }
            let _ = self.tx.send(WebEvent::UrlChanged {
                tab_id: self.tab_id,
                url: url_str,
            });
        }

        fn on_fullscreen_mode_change(&self, _browser: Option<&mut Browser>, fullscreen: i32) {
            let _ = self.tx.send(WebEvent::FullscreenModeChanged {
                tab_id: self.tab_id,
                fullscreen: fullscreen != 0,
            });
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            let title_str = title.map(cef_str_to_string).unwrap_or_default();
            let _ = self.tx.send(WebEvent::TitleChanged {
                tab_id: self.tab_id,
                title: title_str,
            });
        }

        fn on_status_message(&self, browser: Option<&mut Browser>, value: Option<&CefString>) {
            // Web pages drive the hover pill via DOM pointer events (`HOVER_LINK_JS`) because
            // CEF Alloy can skip empty status messages when leaving a link; keep this callback
            // only for non-web pages (chrome://, file://, PDFs).
            let is_web = browser
                .and_then(|b| b.main_frame())
                .map(|f| cef_userfree_to_string(&f.url()))
                .is_some_and(|u| u.starts_with("http://") || u.starts_with("https://"));
            if is_web {
                return;
            }
            let text = value.map(cef_str_to_string).unwrap_or_default();
            {
                let mut last = self.last_status.lock();
                if *last == text {
                    return;
                }
                last.clone_from(&text);
            }
            let _ = self.tx.send(WebEvent::StatusMessage {
                tab_id: self.tab_id,
                text,
            });
        }

        fn on_favicon_urlchange(
            &self,
            browser: Option<&mut Browser>,
            icon_urls: Option<&mut CefStringList>,
        ) {
            let Some(list) = icon_urls else {
                return;
            };
            let Some(first_url) = list.clone().into_iter().find(|u: &String| !u.is_empty()) else {
                return;
            };
            {
                let mut last = self.last_favicon.lock();
                if *last == first_url {
                    return;
                }
                last.clone_from(&first_url);
            }

            if let Some(host) = browser.and_then(|b| b.host()) {
                let mut cb = AronaFaviconCallback::new(self.tab_id, self.tx.clone());
                host.download_image(
                    Some(&CefString::from(first_url.as_str())),
                    1,
                    64,
                    0,
                    Some(&mut cb),
                );
            } else {
                let _ = self.tx.send(WebEvent::FaviconChanged {
                    tab_id: self.tab_id,
                    favicon_url: first_url,
                    png_bytes: None,
                });
            }
        }
    }
}

const COOKIE_BLOAT_COUNT: usize = 100;
const COOKIE_BLOAT_BYTES: usize = 32 * 1024;

// Tracks (browser_id, host) pairs that already triggered a bloat-trim reload so a site
// that immediately re-sets bloated cookies cannot loop reloads indefinitely.
static COOKIE_TRIMMED_TABS: OnceLock<Mutex<HashSet<(i32, String)>>> = OnceLock::new();

fn cookie_trimmed_tabs() -> &'static Mutex<HashSet<(i32, String)>> {
    COOKIE_TRIMMED_TABS.get_or_init(|| Mutex::new(HashSet::new()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CookieMeta {
    name: String,
    domain: String,
    path: String,
    httponly: bool,
    last_access: i64,
    size: usize,
}

fn select_cookies_to_trim(cookies: &[CookieMeta]) -> HashSet<(String, String, String)> {
    let mut bytes: usize = cookies.iter().map(|c| c.size).sum();
    let mut left = cookies.len();
    if left <= COOKIE_BLOAT_COUNT && bytes <= COOKIE_BLOAT_BYTES {
        return HashSet::new();
    }
    let mut order: Vec<usize> = (0..cookies.len()).collect();
    // Drop non-HttpOnly (JS/tracking) cookies before HttpOnly (login/session), oldest first.
    order.sort_by_key(|&i| (cookies[i].httponly, cookies[i].last_access));
    let target_count = COOKIE_BLOAT_COUNT * 3 / 4;
    let target_bytes = COOKIE_BLOAT_BYTES * 3 / 4;
    let mut drop_set = HashSet::new();
    for i in order {
        if left <= target_count && bytes <= target_bytes {
            break;
        }
        let c = &cookies[i];
        drop_set.insert((c.domain.clone(), c.path.clone(), c.name.clone()));
        left -= 1;
        bytes = bytes.saturating_sub(c.size);
    }
    drop_set
}

// Pass 2: delete only the exact (domain, path, name) cookies chosen by select_cookies_to_trim
// using *delete_cookie = 1, then reload once deletions have actually been applied.
wrap_cookie_visitor! {
    struct CookieTrimVisitor {
        browser: Browser,
        to_delete: Arc<HashSet<(String, String, String)>>,
        reload: bool,
        deleted: Arc<AtomicIsize>,
    }

    impl CookieVisitor {
        fn visit(
            &self,
            cookie: Option<&Cookie>,
            count: i32,
            total: i32,
            delete_cookie: Option<&mut i32>,
        ) -> i32 {
            if let Some(c) = cookie {
                let key = (c.domain.to_string(), c.path.to_string(), c.name.to_string());
                if self.to_delete.contains(&key)
                    && let Some(flag) = delete_cookie
                {
                    *flag = 1;
                    self.deleted.fetch_add(1, Ordering::Relaxed);
                }
            }
            if count + 1 == total && self.reload && self.deleted.load(Ordering::Relaxed) > 0 {
                self.browser.clone().reload();
            }
            1
        }
    }
}

// Pass 1: inspect the site's cookie jar on main-frame load end. Normal sites do zero disk I/O.
// Bloated jars drop least-recently-used non-HttpOnly cookies first down to ~75% of limits.
wrap_cookie_visitor! {
    struct CookieBloatVisitor {
        browser: Browser,
        manager: CookieManager,
        url: String,
        seen: Arc<Mutex<Vec<CookieMeta>>>,
    }

    impl CookieVisitor {
        fn visit(
            &self,
            cookie: Option<&Cookie>,
            count: i32,
            total: i32,
            _delete_cookie: Option<&mut i32>,
        ) -> i32 {
            if let Some(c) = cookie {
                let name = c.name.to_string();
                let size = name.len() + c.value.to_string().len();
                let last_access = if c.last_access.val > 0 {
                    c.last_access.val
                } else {
                    c.creation.val
                };
                self.seen.lock().push(CookieMeta {
                    name,
                    domain: c.domain.to_string(),
                    path: c.path.to_string(),
                    httponly: c.httponly != 0,
                    last_access,
                    size,
                });
            }
            if count + 1 < total {
                return 1;
            }
            let seen = std::mem::take(&mut *self.seen.lock());
            let key = (
                self.browser.identifier(),
                extract_host(&self.url).unwrap_or_default(),
            );
            let to_delete = select_cookies_to_trim(&seen);
            if to_delete.is_empty() {
                cookie_trimmed_tabs().lock().remove(&key);
                return 1;
            }
            let total_bytes: usize = seen.iter().map(|c| c.size).sum();
            let reload = cookie_trimmed_tabs().lock().insert(key);
            tracing::warn!(
                url = %self.url,
                cookies = seen.len(),
                bytes = total_bytes,
                dropping = to_delete.len(),
                reload,
                "trimming bloated cookie jar"
            );
            // Diagnostic: temp dir arona-cookies.log, bloated loads only.
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(std::env::temp_dir().join("arona-cookies.log"))
            {
                use std::io::Write;
                let _ = writeln!(
                    f,
                    "{} cookies={} bytes={} dropping={} reload={reload}",
                    self.url,
                    seen.len(),
                    total_bytes,
                    to_delete.len()
                );
            }
            let url = CefString::from(self.url.as_str());
            let mut trimmer = CookieTrimVisitor::new(
                self.browser.clone(),
                Arc::new(to_delete),
                reload,
                Arc::new(AtomicIsize::new(0)),
            );
            self.manager.visit_url_cookies(Some(&url), 1, Some(&mut trimmer));
            1
        }
    }
}

fn check_cookie_bloat(browser: Option<&Browser>, url: &str) {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return;
    }
    let Some(browser) = browser else { return };
    if let Some(cm) = browser
        .host()
        .and_then(|h| h.request_context())
        .and_then(|c| c.cookie_manager(None))
    {
        let mut v =
            CookieBloatVisitor::new(browser.clone(), cm.clone(), url.to_owned(), Arc::default());
        cm.visit_url_cookies(Some(&CefString::from(url)), 1, Some(&mut v));
    }
}

wrap_load_handler! {
    struct AronaLoadHandler {
        tab_id: TabId,
        profile_name: String,
        init_script: Arc<RwLock<Arc<str>>>,
        current_host: Arc<RwLock<String>>,
        doc_start_bundle_cache: Arc<Mutex<Option<(String, u64, String)>>>,
        shared: Arc<CefSharedState>,
        last_history: Arc<Mutex<Option<(bool, bool)>>>,
    }

    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            browser: Option<&mut Browser>,
            is_loading: i32,
            can_go_back: i32,
            can_go_forward: i32,
        ) {
            let history = (can_go_back != 0, can_go_forward != 0);
            if self.last_history.lock().replace(history) != Some(history) {
                let _ = self.shared.tx.send(WebEvent::HistoryChanged {
                    tab_id: self.tab_id,
                    can_go_back: history.0,
                    can_go_forward: history.1,
                });
            }
            if is_loading == 0 {
                send_navigation_entries_snapshot(self.tab_id, browser, &self.shared.tx);
                let _ = self.shared.tx.send(WebEvent::NavigationCompleted {
                    tab_id: self.tab_id,
                    success: true,
                });
            }
        }

        fn on_load_start(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _transition_type: TransitionType,
        ) {
            let Some(frame) = frame else {
                return;
            };
            if frame.is_main() == 0 {
                // Embedded players need their own site's scriptlets and hiding rules too. Fallback
                // for `on_context_created`; the bundle runs only once per document.
                let adblock = Arc::clone(&*self.shared.adblock.read());
                if !adblock.is_host_allowlisted(&self.current_host.read()) {
                    let url = cef_userfree_to_string(&frame.url());
                    let bundle = bundle_mailbox::get(strip_url_fragment(&url))
                        .unwrap_or_else(|| build_document_start_bundle(&adblock, &url));
                    if !bundle.is_empty() {
                        frame.execute_java_script(
                            Some(&CefString::from(bundle.as_str())),
                            Some(&CefString::from(BUNDLE_URL)),
                            0,
                        );
                    }
                }
                return;
            }
            let url = cef_userfree_to_string(&frame.url());
            if let Some(host) = extract_host(&url) {
                *self.current_host.write() = host;
            }
            let _ = self.shared.tx.send(WebEvent::NavigationStarting {
                tab_id: self.tab_id,
                url: url.clone(),
            });

            // Fallback for `on_context_created` (which runs the bundle before the page's scripts):
            // the bundle guards itself with `window.__aronaScriptletsRan`, so this is a no-op then.
            let adblock = Arc::clone(&*self.shared.adblock.read());
            let target_url = strip_url_fragment(&url);
            let source_key = adblock.source_key();
            let cached = {
                let mut guard = self.doc_start_bundle_cache.lock();
                if guard
                    .as_ref()
                    .is_some_and(|(u, key, _)| u == target_url && *key == source_key)
                {
                    guard.take().map(|(_, _, b)| b)
                } else {
                    *guard = None;
                    None
                }
            };
            let bundle = cached.unwrap_or_else(|| build_document_start_bundle(&adblock, &url));
            if !bundle.is_empty() {
                frame.execute_java_script(
                    Some(&CefString::from(bundle.as_str())),
                    Some(&CefString::from(BUNDLE_URL)),
                    0,
                );
            }

            // Inject hover-link tracking on every http(s) page (even when adblock is disabled/allowlisted).
            if url.starts_with("http://") || url.starts_with("https://") {
                frame.execute_java_script(
                    Some(&CefString::from(super::app::HOVER_LINK_JS)),
                    Some(&CefString::from(url.as_str())),
                    0,
                );
            }

            // Inject Arona's page bridge / Boosts / Autofill init script.
            let script = Arc::clone(&*self.init_script.read());
            run_init_script(frame, &url, &script);
        }

        fn on_load_end(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _http_status_code: i32,
        ) {
            let Some(frame) = frame else {
                return;
            };
            if frame.is_main() == 0 {
                return;
            }
            let url = cef_userfree_to_string(&frame.url());
            check_cookie_bloat(browser.as_deref(), &url);
            black_tab::watch(&self.shared, self.tab_id, black_tab::Trigger::Loaded);

            if let Some(b) = browser.as_ref()
                && let Some(urls) = pending_collapse_urls().lock().remove(&b.identifier())
                && !urls.is_empty()
                && let Ok(urls_json) = serde_json::to_string(&urls)
            {
                let js = format!(
                    "if (window.__aronaCollapseUrls) {{ window.__aronaCollapseUrls({urls_json}); }} \
                     else {{ (window.__aronaPendingCollapse = window.__aronaPendingCollapse || []).push(...{urls_json}); }}"
                );
                frame.execute_java_script(
                    Some(&CefString::from(js.as_str())),
                    Some(&CefString::from(url.as_str())),
                    0,
                );
            }

            // Re-run init script after DOM ready so fast local pages & forms always receive listeners.
            let script = Arc::clone(&*self.init_script.read());
            run_init_script(frame, &url, &script);

            // Inject matching unpacked extension content scripts.
            if url.starts_with("http://") || url.starts_with("https://") {
                let exts = self.shared.extensions_for_profile(&self.profile_name);
                if !exts.is_empty() {
                    inject_matching_extension_scripts(frame, &url, &exts);
                }
            }
        }
    }
}

fn lookup_site_permission(
    perms: &SitePermissionRules,
    host: &str,
    kind: SitePermissionKind,
) -> PermissionDecision {
    let norm = host.trim().to_ascii_lowercase();
    if norm.is_empty() {
        return PermissionDecision::Ask;
    }
    if let Some(d) = perms.get(&norm).and_then(|m| m.get(&kind).copied()) {
        return d;
    }
    let stripped = norm.strip_prefix("www.").unwrap_or(&norm);
    if stripped != norm
        && let Some(d) = perms.get(stripped).and_then(|m| m.get(&kind).copied())
    {
        return d;
    }
    if stripped == norm {
        let with_www = format!("www.{norm}");
        if let Some(d) = perms.get(&with_www).and_then(|m| m.get(&kind).copied()) {
            return d;
        }
    }
    PermissionDecision::Ask
}

wrap_permission_handler! {
    struct AronaPermissionHandler {
        site_permissions: Arc<RwLock<SitePermissionRules>>,
    }

    impl PermissionHandler {
        fn on_request_media_access_permission(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> i32 {
            let desktop_mask = (MediaAccessPermissionTypes::DESKTOP_AUDIO_CAPTURE.get_raw() as u32)
                | (MediaAccessPermissionTypes::DESKTOP_VIDEO_CAPTURE.get_raw() as u32);
            if (requested_permissions & desktop_mask) != 0 {
                return 0;
            }
            let audio_bit = MediaAccessPermissionTypes::DEVICE_AUDIO_CAPTURE.get_raw() as u32;
            let video_bit = MediaAccessPermissionTypes::DEVICE_VIDEO_CAPTURE.get_raw() as u32;
            let wants_mic = (requested_permissions & audio_bit) != 0;
            let wants_cam = (requested_permissions & video_bit) != 0;
            if !wants_mic && !wants_cam {
                return 0;
            }
            let origin = requesting_origin.map(cef_str_to_string).unwrap_or_default();
            let Some(host) = extract_host(&origin) else {
                return 0;
            };

            let perms = self.site_permissions.read();
            let mut has_block = false;
            let mut all_allow = true;
            if wants_mic {
                match lookup_site_permission(&perms, &host, SitePermissionKind::Microphone) {
                    PermissionDecision::Block => {
                        has_block = true;
                        all_allow = false;
                    }
                    PermissionDecision::Allow => {}
                    PermissionDecision::Ask => {
                        all_allow = false;
                    }
                }
            }
            if wants_cam {
                match lookup_site_permission(&perms, &host, SitePermissionKind::Camera) {
                    PermissionDecision::Block => {
                        has_block = true;
                        all_allow = false;
                    }
                    PermissionDecision::Allow => {}
                    PermissionDecision::Ask => {
                        all_allow = false;
                    }
                }
            }
            drop(perms);

            if has_block {
                if let Some(cb) = callback {
                    cb.cancel();
                }
                return 1;
            }
            if all_allow {
                if let Some(cb) = callback {
                    // Grant only what was checked (never pass through other requested bits).
                    cb.cont(requested_permissions & (audio_bit | video_bit));
                }
                return 1;
            }
            0
        }

        fn on_show_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            _prompt_id: u64,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> i32 {
            let origin = requesting_origin.map(cef_str_to_string).unwrap_or_default();
            let Some(host) = extract_host(&origin) else {
                return 0;
            };

            let notif_bit = PermissionRequestTypes::NOTIFICATIONS.get_raw() as u32;
            let geo_bit = PermissionRequestTypes::GEOLOCATION.get_raw() as u32;
            let clip_bit = PermissionRequestTypes::CLIPBOARD.get_raw() as u32;
            let cam_mask = (PermissionRequestTypes::CAMERA_STREAM.get_raw() as u32)
                | (PermissionRequestTypes::CAMERA_PAN_TILT_ZOOM.get_raw() as u32);
            let mic_bit = PermissionRequestTypes::MIC_STREAM.get_raw() as u32;

            let mut mapped_mask = 0_u32;
            let mut kinds = Vec::with_capacity(4);
            if (requested_permissions & notif_bit) != 0 {
                mapped_mask |= notif_bit;
                kinds.push(SitePermissionKind::Notifications);
            }
            if (requested_permissions & geo_bit) != 0 {
                mapped_mask |= geo_bit;
                kinds.push(SitePermissionKind::Geolocation);
            }
            if (requested_permissions & clip_bit) != 0 {
                mapped_mask |= clip_bit;
                kinds.push(SitePermissionKind::Clipboard);
            }
            if (requested_permissions & cam_mask) != 0 {
                mapped_mask |= cam_mask;
                kinds.push(SitePermissionKind::Camera);
            }
            if (requested_permissions & mic_bit) != 0 {
                mapped_mask |= mic_bit;
                kinds.push(SitePermissionKind::Microphone);
            }
            if kinds.is_empty() {
                return 0;
            }

            let perms = self.site_permissions.read();
            let mut has_block = false;
            let mut all_allow = (requested_permissions & !mapped_mask) == 0;
            for kind in kinds {
                match lookup_site_permission(&perms, &host, kind) {
                    PermissionDecision::Block => {
                        has_block = true;
                        all_allow = false;
                    }
                    PermissionDecision::Allow => {}
                    PermissionDecision::Ask => {
                        all_allow = false;
                    }
                }
            }
            drop(perms);

            if has_block {
                if let Some(cb) = callback {
                    cb.cont(PermissionRequestResult::DENY);
                }
                return 1;
            }
            if all_allow {
                if let Some(cb) = callback {
                    cb.cont(PermissionRequestResult::ACCEPT);
                }
                return 1;
            }
            0
        }
    }
}

wrap_keyboard_handler! {
    struct AronaKeyboardHandler {
        tab_id: TabId,
        parent_hwnd: Arc<AtomicIsize>,
        tx: flume::Sender<WebEvent>,
    }

    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: Option<&mut MSG>,
            is_keyboard_shortcut: Option<&mut i32>,
        ) -> i32 {
            let Some(ev) = event else {
                return 0;
            };
            if ev.type_ != KeyEventType::RAWKEYDOWN && ev.type_ != KeyEventType::KEYDOWN {
                return 0;
            }

            let ctrl = (ev.modifiers & EVENTFLAG_CONTROL_DOWN) != 0;
            let shift = (ev.modifiers & EVENTFLAG_SHIFT_DOWN) != 0;
            let alt = (ev.modifiers & EVENTFLAG_ALT_DOWN) != 0;
            let vk = ev.windows_key_code as u16;

            if let Some((shortcut, needs_parent_focus)) = map_shortcut(vk, ctrl, shift, alt) {
                if let Some(flag) = is_keyboard_shortcut {
                    *flag = 1;
                }
                let parent_raw = self.parent_hwnd.load(Ordering::Acquire);
                if needs_parent_focus && parent_raw != 0 {
                    unsafe {
                        let _ = SetFocus(Some(HWND(parent_raw as *mut core::ffi::c_void)));
                    }
                }
                let _ = self.tx.send(WebEvent::AcceleratorKey {
                    tab_id: self.tab_id,
                    key: shortcut,
                });
                return 1;
            }
            0
        }
    }
}

wrap_focus_handler! {
    struct AronaFocusHandler {
        tab_id: TabId,
        tx: flume::Sender<WebEvent>,
    }

    impl FocusHandler {
        /// Every page asks for the focus when it starts loading, and getting it also brings the window
        /// around it to the front: a Command Bar that was just opening lost the focus and closed. So a
        /// page only gets it by itself while it is on screen in the window that is in front.
        fn on_set_focus(&self, browser: Option<&mut Browser>, source: FocusSource) -> i32 {
            let in_front = browser.and_then(|b| b.host()).is_some_and(|host| {
                let page = HWND(host.window_handle().0.cast());
                // SAFETY: window queries only.
                unsafe {
                    IsWindowVisible(page).as_bool()
                        && GetAncestor(page, GA_ROOT) == GetForegroundWindow()
                }
            });
            (source == FocusSource::NAVIGATION && !in_front) as i32
        }

        fn on_got_focus(&self, _browser: Option<&mut Browser>) {
            let _ = self.tx.send(WebEvent::ViewFocused {
                tab_id: self.tab_id,
            });
        }
    }
}

wrap_context_menu_handler! {
    struct AronaContextMenuHandler {
        tab_id: TabId,
        parent_hwnd: Arc<AtomicIsize>,
        shared: Arc<CefSharedState>,
    }

    impl ContextMenuHandler {
        fn run_context_menu(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
            callback: Option<&mut RunContextMenuCallback>,
        ) -> i32 {
            let (Some(params), Some(cb)) = (params, callback) else {
                return 0;
            };

            let link_url = cef_userfree_to_string(&params.link_url());
            let image_url = if params.has_image_contents() != 0 {
                cef_userfree_to_string(&params.source_url())
            } else {
                String::new()
            };
            let page_url = cef_userfree_to_string(&params.page_url());
            let selection_text = cef_userfree_to_string(&params.selection_text());
            let is_editable = params.is_editable() != 0;
            let misspelled_word = cef_userfree_to_string(&params.misspelled_word());
            let spelling_suggestions: Vec<String> = if misspelled_word.is_empty() {
                Vec::new()
            } else {
                let mut list = CefStringList::new();
                params.dictionary_suggestions(Some(&mut list));
                list.into_iter().take(5).collect()
            };
            let browser_x = params.xcoord();
            let browser_y = params.ycoord();

            let (can_go_back, can_go_forward) = match browser.as_ref() {
                Some(b) => (b.can_go_back() != 0, b.can_go_forward() != 0),
                None => (false, false),
            };
            let browser_handle = browser.map(|b| SendSync(b.clone()));

            let is_cmd_enabled = |id: MenuId| -> bool {
                model.as_ref().is_some_and(|m| {
                    let idx = m.index_of(id.get_raw());
                    idx >= 0 && m.is_enabled_at(idx as usize) != 0
                })
            };

            let can_undo = is_cmd_enabled(MenuId::UNDO);
            let can_redo = is_cmd_enabled(MenuId::REDO);
            let can_cut = is_cmd_enabled(MenuId::CUT);
            let can_copy = is_cmd_enabled(MenuId::COPY);
            let can_paste = is_cmd_enabled(MenuId::PASTE);
            let can_delete = is_cmd_enabled(MenuId::DELETE);
            let can_select_all = is_cmd_enabled(MenuId::SELECT_ALL);

            let mut pt = POINT::default();
            let parent_raw = self.parent_hwnd.load(Ordering::Acquire);
            let (client_x_px, client_y_px) = if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                if parent_raw != 0
                    && unsafe { ScreenToClient(HWND(parent_raw as _), &mut pt) }.as_bool()
                {
                    (pt.x, pt.y)
                } else {
                    (browser_x, browser_y)
                }
            } else {
                (browser_x, browser_y)
            };

            // Cancel any leftover menu entry for this tab outside the mutex before registering the new one.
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

            let request_id = self.shared.next_ctx_menu_id.fetch_add(1, Ordering::Relaxed);
            self.shared.pending_context_menus.lock().insert(
                request_id,
                PendingPageContextMenu {
                    tab_id: self.tab_id,
                    callback: SendSync(cb.clone()),
                    browser: browser_handle,
                    misspelled_word: misspelled_word.clone(),
                    spelling_suggestions: spelling_suggestions.clone(),
                },
            );

            let _ = self
                .shared
                .tx
                .send(WebEvent::PageContextMenuRequested(PageContextMenuInfo {
                    request_id,
                    tab_id: self.tab_id,
                    client_x_px,
                    client_y_px,
                    browser_x,
                    browser_y,
                    can_go_back,
                    can_go_forward,
                    link_url,
                    image_url,
                    page_url,
                    selection_text,
                    is_editable,
                    can_undo,
                    can_redo,
                    can_cut,
                    can_copy,
                    can_paste,
                    can_delete,
                    can_select_all,
                    misspelled_word,
                    spelling_suggestions,
                }));
            1
        }

        fn on_context_menu_dismissed(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>) {
            self.shared
                .pending_context_menus
                .lock()
                .retain(|_, entry| entry.tab_id != self.tab_id);
        }
    }
}

wrap_jsdialog_handler! {
    struct AronaJsDialogHandler {
        tab_id: TabId,
        shared: Arc<CefSharedState>,
    }

    impl JsdialogHandler {
        fn on_jsdialog(
            &self,
            _browser: Option<&mut Browser>,
            _origin_url: Option<&CefString>,
            _dialog_type: JsdialogType,
            _message_text: Option<&CefString>,
            _default_prompt_text: Option<&CefString>,
            _callback: Option<&mut JsdialogCallback>,
            suppress_message: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            // A hidden tab must not pop a modal alert/confirm/prompt over the tab in front.
            if !self.shared.is_tab_visible(self.tab_id)
                && let Some(s) = suppress_message
            {
                *s = 1;
            }
            0
        }
    }
}

wrap_client! {
    pub(in super::super) struct AronaCefClient {
        tab_id: TabId,
        initial_parent_hwnd: isize,
        parent_hwnd: Arc<AtomicIsize>,
        profile_name: String,
        init_script: Arc<RwLock<Arc<str>>>,
        current_host: Arc<RwLock<String>>,
        doc_start_bundle_cache: Arc<Mutex<Option<(String, u64, String)>>>,
        generic_cosmetic_cache: GenericCosmeticCache,
        shared: Arc<CefSharedState>,
    }

    impl Client {
        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            Some(AronaContextMenuHandler::new(
                self.tab_id,
                Arc::clone(&self.parent_hwnd),
                Arc::clone(&self.shared),
            ))
        }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(AronaLifeSpanHandler::new(
                self.tab_id,
                self.initial_parent_hwnd,
                Arc::clone(&self.parent_hwnd),
                self.profile_name.clone(),
                Arc::clone(&self.init_script),
                Arc::clone(&self.current_host),
                Arc::clone(&self.shared),
            ))
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(AronaDisplayHandler::new(
                self.tab_id,
                Arc::clone(&self.current_host),
                self.shared.tx.clone(),
                Arc::default(),
                Arc::default(),
            ))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(AronaLoadHandler::new(
                self.tab_id,
                self.profile_name.clone(),
                Arc::clone(&self.init_script),
                Arc::clone(&self.current_host),
                Arc::clone(&self.doc_start_bundle_cache),
                Arc::clone(&self.shared),
                Arc::default(),
            ))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(AronaRequestHandler::new(
                self.tab_id,
                Arc::clone(&self.current_host),
                Arc::clone(&self.shared.adblock),
                Arc::clone(&self.doc_start_bundle_cache),
                self.shared.tx.clone(),
            ))
        }

        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(AronaPermissionHandler::new(Arc::clone(
                &self.shared.site_permissions,
            )))
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(AronaKeyboardHandler::new(
                self.tab_id,
                Arc::clone(&self.parent_hwnd),
                self.shared.tx.clone(),
            ))
        }

        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(AronaFocusHandler::new(
                self.tab_id,
                self.shared.tx.clone(),
            ))
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(AronaDownloadHandler::new(
                self.tab_id,
                Arc::clone(&self.shared),
            ))
        }

        fn jsdialog_handler(&self) -> Option<JsdialogHandler> {
            Some(AronaJsDialogHandler::new(
                self.tab_id,
                Arc::clone(&self.shared),
            ))
        }

        fn on_process_message_received(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> i32 {
            let Some(frame) = frame else {
                return 0;
            };
            if frame.is_main() == 0 {
                return 0;
            }
            let Some(msg) = message else {
                return 0;
            };
            let name = cef_userfree_to_string(&msg.name());
            if name != BRIDGE_MSG_NAME {
                return 0;
            }
            let Some(list) = msg.argument_list() else {
                return 1;
            };
            let raw_json = cef_userfree_to_string(&list.string(0));
            if let Ok(parsed) = serde_json::from_str::<BridgeMessage>(&raw_json) {
                match parsed {
                    BridgeMessage::CosmeticQuery {
                        mut classes,
                        mut ids,
                    } => {
                        classes.truncate(2048);
                        ids.truncate(2048);
                        if !classes.is_empty() || !ids.is_empty() {
                            let frame_url = cef_userfree_to_string(&frame.url());
                            let engine = Arc::clone(&*self.shared.adblock.read());
                            // Feeds send many batches per page: do the per-URL lookup once.
                            let page = strip_url_fragment(&frame_url);
                            let mut cache = self.generic_cosmetic_cache.lock();
                            if !cache.as_ref().is_some_and(|(u, e, _)| {
                                u == page && e.upgrade().is_some_and(|old| Arc::ptr_eq(&old, &engine))
                            }) {
                                *cache = Some((
                                    page.to_owned(),
                                    Arc::downgrade(&engine),
                                    engine.generic_cosmetic_exceptions(page),
                                ));
                            }
                            let css = cache
                                .as_ref()
                                .and_then(|(_, _, ex)| ex.as_ref())
                                .map(|ex| engine.generic_cosmetic_css_with_exceptions(page, &classes, &ids, ex))
                                .unwrap_or_default();
                            drop(cache);
                            if !css.is_empty()
                                && let Ok(css_json) = serde_json::to_string(&css)
                            {
                                let js = format!(
                                    "window.__aronaAppendCosmeticCss && window.__aronaAppendCosmeticCss({css_json});"
                                );
                                frame.execute_java_script(
                                    Some(&CefString::from(js.as_str())),
                                    Some(&CefString::from(frame_url.as_str())),
                                    0,
                                );
                            }
                        }
                    }
                    // Pixiv tweak: page script asks to save an original image. Only pximg
                    // hosts are accepted; network.rs adds the Referer pximg demands.
                    BridgeMessage::Download { url } => {
                        let pixiv = cef_userfree_to_string(&frame.url()).contains("pixiv.net");
                        let ok = url.starts_with("https://")
                            && extract_host(&url).is_some_and(|h| h == "pximg.net" || h.ends_with(".pximg.net"));
                        if pixiv
                            && ok
                            && let Some(b) = browser
                            && let Some(host) = b.host()
                        {
                            host.start_download(Some(&CefString::from(url.as_str())));
                        }
                    }
                    BridgeMessage::Userscript { token, op, data } => {
                        let _ = self.shared.tx.send(WebEvent::Userscript {
                            tab_id: self.tab_id,
                            url: cef_userfree_to_string(&frame.url()),
                            token,
                            op,
                            data: data.to_string(),
                        });
                    }
                    BridgeMessage::AutofillRequest { entry_id, field } => {
                        let page = self.shared.views.lock().get(&self.tab_id).map(|v| v.applied);
                        let _ = self.shared.tx.send(WebEvent::AutofillRequested {
                            tab_id: self.tab_id,
                            entry_id,
                            field: field.zip(page).and_then(|(f, (page, _))| field_in_window(page, f)),
                        });
                    }
                    BridgeMessage::PageRunning => page_is_running(&self.shared, self.tab_id),
                    other => dispatch_bridge_message(self.tab_id, other, &self.shared.tx),
                }
            }
            1
        }
    }
}

/// Moves a page-reported field into window coordinates. The numbers come from the page, so they
/// are cut to the page's own area; None when nothing of the field is inside it.
fn field_in_window(page: WebRect, [x, y, w, h]: [i32; 4]) -> Option<WebRect> {
    let (left, right) = (x.clamp(0, page.width), x.saturating_add(w).clamp(0, page.width));
    let (top, bottom) = (y.clamp(0, page.height), y.saturating_add(h).clamp(0, page.height));
    (right > left && bottom > top).then(|| WebRect {
        x: page.x + left,
        y: page.y + top,
        width: right - left,
        height: bottom - top,
    })
}

fn dispatch_bridge_message(tab_id: TabId, msg: BridgeMessage, tx: &flume::Sender<WebEvent>) {
    let ev = match msg {
        BridgeMessage::CosmeticQuery { .. }
        | BridgeMessage::Download { .. }
        | BridgeMessage::AutofillRequest { .. }
        | BridgeMessage::PageRunning
        | BridgeMessage::Userscript { .. } => return,
        BridgeMessage::Peek { url, auto } => WebEvent::PeekRequested { tab_id, url, auto },
        BridgeMessage::SetupDone(choices) => WebEvent::SetupFinished { tab_id, choices },
        BridgeMessage::HoverLink { url } => WebEvent::StatusMessage { tab_id, text: url },
        BridgeMessage::Zapped { selector, nonce } => WebEvent::ElementZapped {
            tab_id,
            selector,
            nonce,
        },
        BridgeMessage::ZapExit => WebEvent::ZapModeExited { tab_id },
        BridgeMessage::AdblockFilterPicked { rule, nonce } => {
            WebEvent::AdblockFilterPicked {
                tab_id,
                rule,
                nonce,
            }
        }
        BridgeMessage::Media { playing, title } => WebEvent::MediaState {
            tab_id,
            title,
            playing,
        },
        BridgeMessage::AutofillProbe => WebEvent::AutofillProbe { tab_id },
        BridgeMessage::AutofillResult {
            filled_username,
            filled_password,
        } => WebEvent::AutofillResult {
            tab_id,
            filled_username,
            filled_password,
        },
        BridgeMessage::LoginSubmitted { username, password } => WebEvent::LoginSubmitted {
            tab_id,
            username,
            password,
        },
        BridgeMessage::InstallStoreExtension { url } => {
            WebEvent::InstallStoreExtensionRequested { tab_id, url }
        }
        BridgeMessage::PipNoVideo => WebEvent::PipNoVideo { tab_id },
        BridgeMessage::PipVideoSize { width, height } => WebEvent::PipVideoSize {
            tab_id,
            width,
            height,
        },
    };
    let _ = tx.send(ev);
}

fn map_shortcut(vk: u16, ctrl: bool, shift: bool, alt: bool) -> Option<(ShortcutKey, bool)> {
    if vk == VK_ESCAPE.0 && !ctrl && !shift && !alt {
        return Some((ShortcutKey::Escape, false));
    }
    let key = arona_core::shortcuts::key_name_from_vk(vk)?;
    let shortcut = ShortcutKey::from_chord(&arona_core::shortcuts::chord(ctrl, alt, shift, &key))?;
    Some((shortcut, shortcut.needs_parent_focus()))
}

#[cfg(test)]
mod cookie_bloat_tests {
    use super::*;

    #[test]
    fn autofill_field_stays_inside_the_page() {
        let page = WebRect { x: 300, y: 50, width: 1000, height: 800 };
        let at = |f| field_in_window(page, f).map(|r| (r.x, r.y, r.width, r.height));
        assert_eq!(at([10, 20, 200, 40]), Some((310, 70, 200, 40)));
        assert_eq!(at([-50, 780, 200, 40]), Some((300, 830, 150, 20)));
        assert_eq!(at([10, 900, 200, 40]), None);
        assert_eq!(at([i32::MAX, i32::MIN, i32::MAX, i32::MIN]), None);
    }

    fn mk(name: &str, domain: &str, path: &str, httponly: bool, last_access: i64, size: usize) -> CookieMeta {
        CookieMeta {
            name: name.to_owned(),
            domain: domain.to_owned(),
            path: path.to_owned(),
            httponly,
            last_access,
            size,
        }
    }

    #[test]
    fn under_limits_trims_nothing() {
        let cookies: Vec<CookieMeta> = (0..COOKIE_BLOAT_COUNT)
            .map(|i| mk(&format!("c{i}"), ".example.com", "/", false, i as i64, 32))
            .collect();
        assert!(select_cookies_to_trim(&cookies).is_empty());
    }

    #[test]
    fn prefers_oldest_non_httponly_and_preserves_httponly_login() {
        let mut cookies = vec![mk("session", ".itch.io", "/", true, 1, 64)];
        for i in 0..COOKIE_BLOAT_COUNT {
            cookies.push(mk(&format!("t{i}"), ".itch.io", "/", false, (i + 10) as i64, 16));
        }
        let drop_set = select_cookies_to_trim(&cookies);
        assert_eq!(drop_set.len(), COOKIE_BLOAT_COUNT + 1 - COOKIE_BLOAT_COUNT * 3 / 4);
        assert!(!drop_set.contains(&(".itch.io".to_owned(), "/".to_owned(), "session".to_owned())));
        assert!(drop_set.contains(&(".itch.io".to_owned(), "/".to_owned(), "t0".to_owned())));
        assert!(!drop_set.contains(&(".itch.io".to_owned(), "/".to_owned(), format!("t{}", COOKIE_BLOAT_COUNT - 1))));
    }

    #[test]
    fn byte_bloat_with_same_name_targets_exact_domain_and_path() {
        let cookies = vec![
            mk("dup", ".itch.io", "/", false, 1, 20 * 1024),
            mk("dup", "game.itch.io", "/play", false, 99, 20 * 1024),
        ];
        let drop_set = select_cookies_to_trim(&cookies);
        assert_eq!(drop_set.len(), 1);
        assert!(drop_set.contains(&(".itch.io".to_owned(), "/".to_owned(), "dup".to_owned())));
        assert!(!drop_set.contains(&("game.itch.io".to_owned(), "/play".to_owned(), "dup".to_owned())));
    }
}
