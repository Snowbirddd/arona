//! CEF application, render-process V8 bridge, client, and handler wrappers.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ptr;
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicIsize, Ordering};

use arona_core::adblock::{NetworkDecision, RequestKind};
use arona_core::url_util::extract_host;
use arona_core::{AdblockEngine, PermissionDecision, SitePermissionKind, TabHistoryEntry, TabId};
use cef::sys::MSG;
use cef::*;
use parking_lot::{Mutex, RwLock};
use serde::Deserialize;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetCursorPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SetParent, SetWindowPos, WS_EX_TOPMOST,
};

use super::downloads::AronaDownloadHandler;
use super::extensions::inject_matching_extension_scripts;
use super::response_filter::{MAX_FILTER_BYTES, classify_prune_mode, create_body_prune_filter};
use super::{
    CEF_STARTUP_EXT_DIRS, CefSharedState, LiveView, PendingPageContextMenu, SendSync,
    SitePermissionRules, apply_browser_bounds, apply_spellcheck_prefs, cef_str_to_string,
    cef_userfree_to_string, zoom_factor_to_cef_level,
};
use crate::{PageContextMenuInfo, ShortcutKey, WebEvent, WebRect};

const BRIDGE_MSG_NAME: &str = "arona_bridge";
const SCRIPTLET_MSG_NAME: &str = "arona_scriptlets";

static RENDERER_PENDING_SCRIPTLETS: OnceLock<Mutex<HashMap<i32, (String, String)>>> =
    OnceLock::new();

fn renderer_pending_scriptlets() -> &'static Mutex<HashMap<i32, (String, String)>> {
    RENDERER_PENDING_SCRIPTLETS.get_or_init(|| Mutex::new(HashMap::new()))
}

static PENDING_COLLAPSE_URLS: OnceLock<Mutex<HashMap<i32, Vec<String>>>> = OnceLock::new();

fn pending_collapse_urls() -> &'static Mutex<HashMap<i32, Vec<String>>> {
    PENDING_COLLAPSE_URLS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn strip_url_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

/// uBlock Origin-style DOM collapser (`collapseBlocked`): when an `<iframe>`, `<img>`,
/// `<object>`, or `<embed>` is blocked at the network layer, hides the element and collapses
/// up to 3 empty ad wrapper ancestors (such as sticky banner bars) so no blank slab remains.
const BLOCKED_ELEMENT_COLLAPSER_JS: &str = r#"(() => {
  'use strict';
  if (window.__aronaCollapseUrl) return;
  const blocked = new Set();
  const norm = (u) => {
    if (typeof u === 'string' && (u.startsWith('http://') || u.startsWith('https://'))) return u;
    try { return new URL(u, location.href).href; } catch (_) { return String(u || ''); }
  };
  const normNoQuery = (u) => u.split('#')[0].split('?')[0];
  const SEL = 'iframe[src], img[src], object[data], embed[src], script[src]';
  const WRAPPER_TAGS = new Set(['DIV', 'ASIDE', 'SECTION', 'INS', 'A', 'SPAN', 'FIGURE', 'HEADER', 'FOOTER']);
  const SKIP_TAGS = new Set(['SCRIPT', 'STYLE', 'LINK', 'META', 'NOSCRIPT', 'TEMPLATE']);
  const hideEl = (el) => {
    if (!el || !el.style) return;
    el.style.setProperty('display', 'none', 'important');
    el.style.setProperty('visibility', 'hidden', 'important');
    el.style.setProperty('height', '0', 'important');
    el.style.setProperty('min-height', '0', 'important');
    el.style.setProperty('max-height', '0', 'important');
    el.style.setProperty('margin', '0', 'important');
    el.style.setProperty('padding', '0', 'important');
    el.dataset.aronaCollapsed = '1';
  };
  const isWrapperEmpty = (p) => {
    if (!p || !WRAPPER_TAGS.has(p.tagName)) return false;
    if ((p.textContent || '').trim().length > 0) return false;
    for (const child of p.children) {
      if (SKIP_TAGS.has(child.tagName)) continue;
      if (child.dataset && child.dataset.aronaCollapsed === '1') continue;
      if (child.hidden || (child.style && child.style.display === 'none')) continue;
      return false;
    }
    return true;
  };
  const collapseElAndEmptyWrappers = (el) => {
    hideEl(el);
    let p = el.parentElement;
    for (let depth = 0; p && depth < 3; depth++) {
      if (!isWrapperEmpty(p)) break;
      hideEl(p);
      p = p.parentElement;
    }
  };
  const checkEl = (el) => {
    if (!el || (el.dataset && el.dataset.aronaCollapsed === '1')) return;
    const raw = el.getAttribute('src') || el.getAttribute('data') || el.currentSrc || '';
    if (!raw) return;
    const full = norm(raw);
    if (blocked.has(full) || blocked.has(normNoQuery(full))) {
      collapseElAndEmptyWrappers(el);
    }
  };
  const pendingSubtrees = new Set();
  const pendingElements = new Set();
  let fullScanNeeded = false;
  const sweep = () => {
    if (!blocked.size || !document.documentElement) return;
    if (fullScanNeeded) {
      fullScanNeeded = false;
      pendingSubtrees.clear();
      pendingElements.clear();
      for (const el of document.querySelectorAll(SEL)) checkEl(el);
      return;
    }
    if (pendingSubtrees.size) {
      const roots = Array.from(pendingSubtrees);
      pendingSubtrees.clear();
      for (const root of roots) {
        if (!root.isConnected) continue;
        if (root.matches && root.matches(SEL)) checkEl(root);
        if (root.firstElementChild) {
          for (const el of root.querySelectorAll(SEL)) checkEl(el);
        }
      }
    }
    if (pendingElements.size) {
      const els = Array.from(pendingElements);
      pendingElements.clear();
      for (const el of els) {
        if (el.isConnected && el.matches && el.matches(SEL)) checkEl(el);
      }
    }
  };
  let timer = 0;
  const schedule = () => {
    if (timer) return;
    timer = setTimeout(() => { timer = 0; sweep(); }, 40);
  };
  let observer = null;
  let domWait = false;
  const ensureObserver = () => {
    if (observer) return;
    if (!document.documentElement) {
      if (!domWait) {
        domWait = true;
        document.addEventListener('DOMContentLoaded', () => {
          domWait = false;
          ensureObserver();
          if (blocked.size) schedule();
        }, { once: true });
      }
      return;
    }
    observer = new MutationObserver((records) => {
      for (const rec of records) {
        if (rec.type === 'attributes') {
          if (rec.target && rec.target.nodeType === 1) pendingElements.add(rec.target);
        } else if (rec.addedNodes) {
          for (const node of rec.addedNodes) {
            if (node.nodeType === 1) pendingSubtrees.add(node);
          }
        }
      }
      if (pendingSubtrees.size || pendingElements.size) schedule();
    });
    observer.observe(document.documentElement, {
      childList: true, subtree: true, attributes: true, attributeFilter: ['src', 'data']
    });
  };
  window.__aronaCollapseUrls = (urls) => {
    if (!Array.isArray(urls) || !urls.length) return;
    let added = false;
    for (const u of urls) {
      if (!u) continue;
      const full = norm(u);
      const noQuery = normNoQuery(full);
      if (!blocked.has(full) || !blocked.has(noQuery)) {
        blocked.add(full);
        blocked.add(noQuery);
        fullScanNeeded = true;
        added = true;
      }
    }
    ensureObserver();
    if (added || fullScanNeeded) schedule();
  };
  window.__aronaCollapseUrl = (u) => {
    if (u) window.__aronaCollapseUrls([u]);
  };
  if (Array.isArray(window.__aronaPendingCollapse) && window.__aronaPendingCollapse.length) {
    window.__aronaCollapseUrls(window.__aronaPendingCollapse.splice(0));
  }
})();"#;

/// Lightweight on-demand generic cosmetic injector (~1.5 KB): collects unseen DOM
/// `class` tokens and `id`s on `DOMContentLoaded` and `MutationObserver` (skipping
/// hidden tabs), queries the browser process in idle batches of up to 256, and
/// appends returned CSS into `<style id="__arona_cosmetic_css">`.
const ON_DEMAND_GENERIC_COSMETICS_JS: &str = r#"(() => {
  'use strict';
  if (window.__aronaAppendCosmeticCss) return;
  window.__aronaAppendCosmeticCss = (css) => {
    if (!css) return;
    const parent = document.head || document.documentElement;
    if (!parent) return;
    let s = document.getElementById('__arona_cosmetic_css');
    if (!s) {
      s = document.createElement('style');
      s.id = '__arona_cosmetic_css';
      parent.appendChild(s);
    }
    s.appendChild(document.createTextNode('\n' + css));
  };
  const seenClasses = new Set();
  const seenIds = new Set();
  const qC = [];
  const qI = [];
  const pending = new Set();
  let needFull = false;
  let scheduled = false;
  const rIC = window.requestIdleCallback
    ? (cb) => window.requestIdleCallback(cb, { timeout: 120 })
    : (cb) => setTimeout(cb, 120);
  const scanEl = (el) => {
    if (el.id && !seenIds.has(el.id)) {
      seenIds.add(el.id);
      qI.push(el.id);
    }
    const cl = el.classList;
    if (cl && cl.length) {
      for (let j = 0; j < cl.length; j++) {
        const c = cl[j];
        if (c && !seenClasses.has(c)) {
          seenClasses.add(c);
          qC.push(c);
        }
      }
    }
  };
  const scanRoot = (root) => {
    if (!root || root.nodeType !== 1) return;
    scanEl(root);
    if (root.firstElementChild) {
      for (const el of root.querySelectorAll('[id],[class]')) scanEl(el);
    }
  };
  let initFlushDone = false;
  const sched = () => {
    if (scheduled || document.hidden) return;
    scheduled = true;
    if (!initFlushDone) {
      initFlushDone = true;
      queueMicrotask(flush);
    } else {
      rIC(flush);
    }
  };
  const flush = () => {
    scheduled = false;
    if (document.hidden) return;
    if (needFull) {
      needFull = false;
      pending.clear();
      if (document.documentElement) scanRoot(document.documentElement);
    } else if (pending.size) {
      const roots = Array.from(pending);
      pending.clear();
      for (const r of roots) {
        if (r.isConnected) scanRoot(r);
      }
    }
    const classes = qC.splice(0, 2048);
    const ids = qI.splice(0, 2048);
    if (classes.length || ids.length) {
      try {
        window.chrome && window.chrome.webview && window.chrome.webview.postMessage(
          JSON.stringify({ type: 'cosmetic_query', classes, ids })
        );
      } catch (_) {}
    }
    if (qC.length || qI.length || needFull || pending.size) sched();
  };
  const start = () => {
    if (!document.documentElement) return;
    needFull = true;
    if (!document.hidden) sched();
    new MutationObserver((recs) => {
      if (document.hidden) {
        needFull = true;
        return;
      }
      let added = false;
      for (const rec of recs) {
        for (const n of rec.addedNodes) {
          if (n.nodeType === 1) {
            if (!needFull) pending.add(n);
            added = true;
          }
        }
      }
      if (added) sched();
    }).observe(document.documentElement, { childList: true, subtree: true });
  };
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', start, { once: true });
  } else {
    start();
  }
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && (needFull || pending.size || qC.length || qI.length)) sched();
  });
})();"#;

fn build_document_start_bundle(adblock: &AdblockEngine, url: &str) -> String {
    let mut bundle = String::new();
    if adblock.is_enabled() {
        bundle.push_str(BLOCKED_ELEMENT_COLLAPSER_JS);
        bundle.push('\n');
    }
    if let Some(csp) = adblock.csp_directives_for_url(url, false) {
        let csp_json = serde_json::to_string(&csp).unwrap_or_else(|_| "\"\"".into());
        bundle.push_str(&format!(
            "(() => {{ try {{ const m = document.createElement('meta'); \
             m.httpEquiv = 'Content-Security-Policy'; m.content = {csp_json}; \
             (document.head || document.documentElement).prepend(m); }} catch (_) {{}} }})();\n"
        ));
    }
    let (cosmetic_css, scriptlets, generichide) =
        adblock.cosmetic_and_scriptlets_with_generichide_for_url(url);
    if !cosmetic_css.is_empty() {
        let css_json = serde_json::to_string(&cosmetic_css).unwrap_or_else(|_| "\"\"".into());
        bundle.push_str(&format!(
            "(() => {{ try {{ const apply = () => {{ \
             let s = document.getElementById('__arona_cosmetic_css'); \
             if (!s) {{ s = document.createElement('style'); s.id = '__arona_cosmetic_css'; \
             (document.head || document.documentElement).appendChild(s); }} \
             s.textContent = {css_json}; }}; \
             if (document.documentElement) apply(); \
             else document.addEventListener('DOMContentLoaded', apply, {{ once: true }}); \
             }} catch (_) {{}} }})();\n"
        ));
    }
    if !generichide {
        bundle.push_str(ON_DEMAND_GENERIC_COSMETICS_JS);
        bundle.push('\n');
    }
    if !scriptlets.is_empty() {
        bundle.push_str(&scriptlets);
    }
    if bundle.is_empty() {
        return String::new();
    }
    format!(
        "(() => {{ if (window.__aronaScriptletsRan === location.href) return; \
         window.__aronaScriptletsRan = location.href;\n{bundle}\n}})();"
    )
}

// CEF event flags (from cef_event_flags_t).
const EVENTFLAG_SHIFT_DOWN: u32 = 1 << 1;
const EVENTFLAG_CONTROL_DOWN: u32 = 1 << 2;
const EVENTFLAG_ALT_DOWN: u32 = 1 << 3;

#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
enum BridgeMessage {
    #[serde(rename = "peek")]
    Peek { url: String },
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
    AutofillRequest { entry_id: String },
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
    #[serde(rename = "cosmetic_query")]
    CosmeticQuery {
        #[serde(default)]
        classes: Vec<String>,
        #[serde(default)]
        ids: Vec<String>,
    },
}

wrap_v8_handler! {
    struct AronaBridgeV8Handler;

    impl V8Handler {
        fn execute(
            &self,
            name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            arguments: Option<&[Option<V8Value>]>,
            retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> i32 {
            let fn_name = name.map(cef_str_to_string).unwrap_or_default();
            if fn_name != "postMessage" {
                return 0;
            }
            if let Some(args) = arguments
                && let Some(Some(first)) = args.first()
                && first.is_string() != 0
            {
                let payload = cef_userfree_to_string(&first.string_value());
                if let Some(ctx) = cef::v8_context_get_current_context()
                    && let Some(frame) = ctx.frame()
                    && let Some(mut msg) = process_message_create(Some(&CefString::from(BRIDGE_MSG_NAME)))
                {
                    if let Some(list) = msg.argument_list() {
                        list.set_string(0, Some(&CefString::from(payload.as_str())));
                    }
                    frame.send_process_message(ProcessId::BROWSER, Some(&mut msg));
                }
            }
            if let Some(ret) = retval {
                *ret = v8_value_create_undefined();
            }
            1
        }
    }
}

wrap_render_process_handler! {
    struct AronaRenderProcessHandler;

    impl RenderProcessHandler {
        fn on_browser_destroyed(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                renderer_pending_scriptlets()
                    .lock()
                    .remove(&browser.identifier());
            }
        }

        fn on_process_message_received(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> i32 {
            let Some(msg) = message else {
                return 0;
            };
            if cef_userfree_to_string(&msg.name()) != SCRIPTLET_MSG_NAME {
                return 0;
            }
            if let (Some(browser), Some(list)) = (browser, msg.argument_list()) {
                let target_url = cef_userfree_to_string(&list.string(0));
                let script = cef_userfree_to_string(&list.string(1));
                let bid = browser.identifier();
                if script.is_empty() || target_url.is_empty() {
                    renderer_pending_scriptlets().lock().remove(&bid);
                } else {
                    renderer_pending_scriptlets()
                        .lock()
                        .insert(bid, (strip_url_fragment(&target_url).to_owned(), script));
                }
            }
            1
        }

        fn on_context_created(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            context: Option<&mut V8Context>,
        ) {
            let Some(ctx) = context else {
                return;
            };
            let Some(global) = ctx.global() else {
                return;
            };

            let chrome_key = CefString::from("chrome");
            let mut chrome_obj = match global.value_bykey(Some(&chrome_key)) {
                Some(existing) if existing.is_object() != 0 => existing,
                _ => match v8_value_create_object(None, None) {
                    Some(obj) => obj,
                    None => return,
                },
            };

            let webview_key = CefString::from("webview");
            let mut webview_obj = match chrome_obj.value_bykey(Some(&webview_key)) {
                Some(existing) if existing.is_object() != 0 => existing,
                _ => match v8_value_create_object(None, None) {
                    Some(obj) => obj,
                    None => return,
                },
            };

            let mut handler = AronaBridgeV8Handler::new();
            let post_key = CefString::from("postMessage");
            if let Some(mut post_fn) = v8_value_create_function(Some(&post_key), Some(&mut handler)) {
                let _ = webview_obj.set_value_bykey(
                    Some(&post_key),
                    Some(&mut post_fn),
                    V8Propertyattribute::default(),
                );
                let _ = chrome_obj.set_value_bykey(
                    Some(&webview_key),
                    Some(&mut webview_obj),
                    V8Propertyattribute::default(),
                );
                let _ = global.set_value_bykey(
                    Some(&chrome_key),
                    Some(&mut chrome_obj),
                    V8Propertyattribute::default(),
                );
            }

            // Zero-race document_start scriptlet + procedural cosmetic execution synchronously
            // inside V8 context creation before any page <script> parses.
            if let (Some(browser), Some(frame)) = (browser, frame)
                && frame.is_main() != 0
            {
                let bid = browser.identifier();
                let frame_url = cef_userfree_to_string(&frame.url());
                let frame_url_no_frag = strip_url_fragment(&frame_url);
                let pending = {
                    let mut map = renderer_pending_scriptlets().lock();
                    if map
                        .get(&bid)
                        .is_some_and(|(target_url, _)| target_url == frame_url_no_frag)
                    {
                        map.remove(&bid).map(|(_, s)| s)
                    } else {
                        None
                    }
                };
                if let Some(script) = pending {
                    let mut retval: Option<V8Value> = None;
                    let mut exception: Option<V8Exception> = None;
                    let _ = ctx.eval(
                        Some(&CefString::from(script.as_str())),
                        Some(&CefString::from(frame_url.as_str())),
                        1,
                        Some(&mut retval),
                        Some(&mut exception),
                    );
                }
            }
        }
    }
}

wrap_app! {
    pub(super) struct AronaCefApp;

    impl App {
        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            let Some(cmd) = command_line else {
                return;
            };
            // Strictly disable background networking, telemetry, pings, first-run work, and built-in autofill popups.
            cmd.append_switch(Some(&CefString::from("no-first-run")));
            cmd.append_switch(Some(&CefString::from("no-default-browser-check")));
            cmd.append_switch(Some(&CefString::from("disable-domain-reliability")));
            cmd.append_switch(Some(&CefString::from("metrics-recording-only")));
            cmd.append_switch(Some(&CefString::from("disable-background-networking")));
            cmd.append_switch(Some(&CefString::from("no-pings")));
            cmd.append_switch(Some(&CefString::from("disable-component-update")));
            cmd.append_switch(Some(&CefString::from("disable-default-apps")));
            cmd.append_switch(Some(&CefString::from("disable-sync")));
            cmd.append_switch(Some(&CefString::from("disable-translate")));
            cmd.append_switch(Some(&CefString::from("disable-client-side-phishing-detection")));
            cmd.append_switch_with_value(
                Some(&CefString::from("enable-features")),
                Some(&CefString::from(
                    "OverlayScrollbar,FluentOverlayScrollbar,CalculateNativeWinOcclusion,UseEcoQoSForBackgroundProcess,IntensiveWakeUpThrottling,PictureInPicture,DocumentPictureInPictureAPI,AutoPictureInPictureForVideoPlayback",
                )),
            );
            // Load enabled Arona extensions natively into Chromium's MV3 runtime on browser startup.
            let is_browser_process = _process_type
                .map(cef_str_to_string)
                .unwrap_or_default()
                .is_empty();
            let startup_ext_dirs = CEF_STARTUP_EXT_DIRS
                .get()
                .filter(|dirs| is_browser_process && !dirs.is_empty());
            // `--load-extension` is only re-enabled when Arona itself passes extensions.
            let disabled_features = if startup_ext_dirs.is_some() {
                "AutofillServerCommunication,OptimizationHints,MediaRouter,PasswordManagerOnboarding,DisableLoadExtensionCommandLineSwitch,BackForwardCache"
            } else {
                "AutofillServerCommunication,OptimizationHints,MediaRouter,PasswordManagerOnboarding,BackForwardCache"
            };
            cmd.append_switch_with_value(
                Some(&CefString::from("disable-features")),
                Some(&CefString::from(disabled_features)),
            );
            if let Some(dirs) = startup_ext_dirs {
                let joined = dirs.join(",");
                // Required in Chromium 138+ so `--load-extension` is honored in non-branded CEF builds.
                cmd.append_switch(Some(&CefString::from("enable-unsafe-extension-debugging")));
                cmd.append_switch_with_value(
                    Some(&CefString::from("load-extension")),
                    Some(&CefString::from(joined.as_str())),
                );
            }
        }

        fn on_register_custom_schemes(&self, registrar: Option<&mut SchemeRegistrar>) {
            if let Some(reg) = registrar {
                let opts = SchemeOptions::STANDARD.get_raw()
                    | SchemeOptions::SECURE.get_raw()
                    | SchemeOptions::CORS_ENABLED.get_raw()
                    | SchemeOptions::FETCH_ENABLED.get_raw();
                reg.add_custom_scheme(Some(&CefString::from("arona-ext")), opts);
            }
        }

        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(AronaRenderProcessHandler::new())
        }
    }
}

// ============================================================================
// CEF Client & Handler Wrappers
// ============================================================================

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

wrap_task! {
    struct FlushCollapseUrlsTask {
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
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            if frame.is_none_or(|f| f.is_main() == 0) {
                return 0;
            }
            let url = request
                .map(|r| CefString::from(&r.url()).to_string())
                .unwrap_or_default();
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
    struct AronaLifeSpanHandler {
        tab_id: TabId,
        initial_parent_hwnd: isize,
        parent_hwnd: Arc<AtomicIsize>,
        profile_name: String,
        init_script: Arc<RwLock<String>>,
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
                    if *script_guard != pending.config.init_script {
                        *script_guard = pending.config.init_script.clone();
                    }
                }
                let live = LiveView {
                    parent_hwnd: Arc::clone(&self.parent_hwnd),
                    profile_name: self.profile_name.clone(),
                    browser: SendSync(browser_owned.clone()),
                    init_script: Arc::clone(&self.init_script),
                    current_host: Arc::clone(&self.current_host),
                    last_bounds: pending.latest_bounds,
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

fn send_navigation_entries_snapshot(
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

wrap_display_handler! {
    struct AronaDisplayHandler {
        tab_id: TabId,
        current_host: Arc<RwLock<String>>,
        tx: flume::Sender<WebEvent>,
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

        fn on_status_message(&self, _browser: Option<&mut Browser>, value: Option<&CefString>) {
            let text = value.map(cef_str_to_string).unwrap_or_default();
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
            let urls: Vec<String> = list.clone().into_iter().collect();
            let Some(first_url) = urls.into_iter().find(|u| !u.is_empty()) else {
                return;
            };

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

wrap_load_handler! {
    struct AronaLoadHandler {
        tab_id: TabId,
        profile_name: String,
        init_script: Arc<RwLock<String>>,
        current_host: Arc<RwLock<String>>,
        doc_start_bundle_cache: Arc<Mutex<Option<(String, u64, String)>>>,
        shared: Arc<CefSharedState>,
    }

    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            browser: Option<&mut Browser>,
            is_loading: i32,
            can_go_back: i32,
            can_go_forward: i32,
        ) {
            let _ = self.shared.tx.send(WebEvent::HistoryChanged {
                tab_id: self.tab_id,
                can_go_back: can_go_back != 0,
                can_go_forward: can_go_forward != 0,
            });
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
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _transition_type: TransitionType,
        ) {
            let Some(frame) = frame else {
                return;
            };
            if frame.is_main() == 0 {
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

            // Fallback document_start injection (guarded by `window.__aronaScriptletsRan` and
            // per-module guards so it is a no-op when `on_context_created` already ran in
            // same-process navigations, while guaranteeing injection on cross-origin first loads
            // where `on_before_browse`'s renderer IPC predates the new renderer process).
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
                    Some(&CefString::from(url.as_str())),
                    0,
                );
            }

            // Inject Arona's page bridge / Boosts / Autofill init script.
            let script = self.init_script.read().clone();
            if !script.is_empty() {
                frame.execute_java_script(
                    Some(&CefString::from(script.as_str())),
                    Some(&CefString::from(url.as_str())),
                    0,
                );
            }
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
            let script = self.init_script.read().clone();
            if !script.is_empty() {
                frame.execute_java_script(
                    Some(&CefString::from(script.as_str())),
                    Some(&CefString::from(url.as_str())),
                    0,
                );
            }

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

/// Never adblock-filter extension pages/assets or inline data/blob URLs.
fn skip_adblock_url(url: &str) -> bool {
    ["chrome-extension://", "extension://", "arona-ext://", "data:", "blob:"]
        .iter()
        .any(|p| url.starts_with(p))
}

// Filters requests that belong to no tab (service and shared workers). CEF also asks this
// handler when a tab's handler returned `None` on purpose, so tab requests are left alone.
wrap_request_context_handler! {
    pub(super) struct AronaRequestContextHandler {
        adblock: Arc<RwLock<Arc<AdblockEngine>>>,
        tx: flume::Sender<WebEvent>,
    }

    impl RequestContextHandler {
        fn resource_request_handler(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            is_navigation: i32,
            _is_download: i32,
            request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            if browser.is_some() || is_navigation != 0 || !self.adblock.read().is_enabled() {
                return None;
            }
            let initiator = request_initiator.map(cef_str_to_string).unwrap_or_default();
            // Extensions' own background workers are not page traffic.
            if skip_adblock_url(&initiator) || skip_adblock_url(&cef_userfree_to_string(&request?.url())) {
                return None;
            }
            // ponytail: no tab, so blocks are counted under a nil tab id (shows in the recent list only).
            Some(AronaResourceRequestHandler::new(
                TabId(Default::default()),
                Arc::new(RwLock::new(extract_host(&initiator).unwrap_or_default())),
                Arc::clone(&self.adblock),
                self.tx.clone(),
                Arc::new(Mutex::new(None)),
            ))
        }
    }
}

struct ParsedDataUri {
    mime_type: String,
    charset: Option<String>,
    body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ByteRange {
    Full,
    Partial { start: usize, end_inclusive: usize },
    Unsatisfiable,
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_percent(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let raw = if input.as_bytes().contains(&b'%') {
        Cow::Owned(decode_percent(input.as_bytes()))
    } else {
        Cow::Borrowed(input.as_bytes())
    };
    let mut out = Vec::with_capacity((raw.len() / 4) * 3);
    let mut buf = 0u32;
    let mut bits = 0u8;
    let mut pad_count = 0u8;
    for &b in raw.iter() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            pad_count = pad_count.saturating_add(1);
            if pad_count > 2 {
                return None;
            }
            continue;
        }
        if pad_count > 0 {
            return None;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    if bits == 6 {
        return None;
    }
    Some(out)
}

fn parse_data_uri(uri: &str) -> Option<ParsedDataUri> {
    let prefix = uri.get(..5)?;
    if !prefix.eq_ignore_ascii_case("data:") {
        return None;
    }
    let (meta, raw_data) = uri[5..].split_once(',')?;
    let mut mime_type = String::new();
    let mut charset = None;
    let mut is_base64 = false;

    for (idx, part) in meta.split(';').enumerate() {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if idx == 0 && !p.contains('=') {
            mime_type = p.to_ascii_lowercase();
            continue;
        }
        if p.eq_ignore_ascii_case("base64") {
            is_base64 = true;
        } else if let Some((k, v)) = p.split_once('=')
            && k.trim().eq_ignore_ascii_case("charset")
        {
            let val = v.trim().trim_matches('"');
            if !val.is_empty() {
                charset = Some(val.to_owned());
            }
        }
    }
    if mime_type.is_empty() {
        mime_type = "text/plain".to_owned();
    }

    let body = if is_base64 {
        decode_base64(raw_data)?
    } else {
        decode_percent(raw_data.as_bytes())
    };

    Some(ParsedDataUri {
        mime_type,
        charset,
        body,
    })
}

fn parse_byte_range(header: &str, total_len: usize) -> ByteRange {
    let trimmed = header.trim();
    if trimmed.len() < 6 || !trimmed[..6].eq_ignore_ascii_case("bytes=") {
        return ByteRange::Full;
    }
    let spec = trimmed[6..].trim();
    if spec.is_empty() || spec.contains(',') || total_len == 0 {
        return ByteRange::Full;
    }
    let Some((start_s, end_s)) = spec.split_once('-') else {
        return ByteRange::Full;
    };
    let start_s = start_s.trim();
    let end_s = end_s.trim();
    if start_s.is_empty() {
        let Ok(suffix) = end_s.parse::<usize>() else {
            return ByteRange::Full;
        };
        if suffix == 0 {
            return ByteRange::Unsatisfiable;
        }
        return ByteRange::Partial {
            start: total_len.saturating_sub(suffix),
            end_inclusive: total_len - 1,
        };
    }
    let Ok(start) = start_s.parse::<usize>() else {
        return ByteRange::Full;
    };
    if start >= total_len {
        return ByteRange::Unsatisfiable;
    }
    let end_inclusive = if end_s.is_empty() {
        total_len - 1
    } else {
        let Ok(end) = end_s.parse::<usize>() else {
            return ByteRange::Full;
        };
        if end < start {
            return ByteRange::Unsatisfiable;
        }
        end.min(total_len - 1)
    };
    ByteRange::Partial {
        start,
        end_inclusive,
    }
}

#[derive(Default)]
struct RedirectResponseState {
    is_options: bool,
    is_head: bool,
    origin: String,
    req_headers: String,
    range: Option<ByteRange>,
    offset: usize,
    end_exclusive: usize,
}

wrap_resource_handler! {
    struct AronaRedirectResourceHandler {
        payload: Arc<ParsedDataUri>,
        state: Arc<Mutex<RedirectResponseState>>,
    }

    impl ResourceHandler {
        fn open(
            &self,
            request: Option<&mut Request>,
            handle_request: Option<&mut i32>,
            _callback: Option<&mut Callback>,
        ) -> i32 {
            let mut st = self.state.lock();
            if let Some(req) = request {
                let method = cef_userfree_to_string(&req.method());
                st.is_options = method.eq_ignore_ascii_case("OPTIONS");
                st.is_head = method.eq_ignore_ascii_case("HEAD");
                st.origin = cef_userfree_to_string(
                    &req.header_by_name(Some(&CefString::from("Origin"))),
                )
                .trim()
                .to_owned();
                st.req_headers = cef_userfree_to_string(&req.header_by_name(Some(
                    &CefString::from("Access-Control-Request-Headers"),
                )))
                .trim()
                .to_owned();
                let range_hdr = cef_userfree_to_string(
                    &req.header_by_name(Some(&CefString::from("Range"))),
                );
                let range = if st.is_options {
                    ByteRange::Full
                } else {
                    parse_byte_range(&range_hdr, self.payload.body.len())
                };
                let (offset, end_exclusive) = if st.is_options || st.is_head {
                    (0, 0)
                } else {
                    match range {
                        ByteRange::Full => (0, self.payload.body.len()),
                        ByteRange::Partial {
                            start,
                            end_inclusive,
                        } => (start, end_inclusive + 1),
                        ByteRange::Unsatisfiable => (0, 0),
                    }
                };
                st.range = Some(range);
                st.offset = offset;
                st.end_exclusive = end_exclusive;
            } else {
                st.range = Some(ByteRange::Full);
                st.offset = 0;
                st.end_exclusive = self.payload.body.len();
            }
            if let Some(flag) = handle_request {
                *flag = 1;
            }
            1
        }

        fn response_headers(
            &self,
            response: Option<&mut Response>,
            response_length: Option<&mut i64>,
            _redirect_url: Option<&mut CefString>,
        ) {
            let st = self.state.lock();
            let total = self.payload.body.len();
            let range = st.range.unwrap_or(ByteRange::Full);
            let mut resp_len = 0i64;

            if let Some(resp) = response {
                if !st.origin.is_empty() && !st.origin.eq_ignore_ascii_case("null") {
                    resp.set_header_by_name(
                        Some(&CefString::from("Access-Control-Allow-Origin")),
                        Some(&CefString::from(st.origin.as_str())),
                        1,
                    );
                    resp.set_header_by_name(
                        Some(&CefString::from("Access-Control-Allow-Credentials")),
                        Some(&CefString::from("true")),
                        1,
                    );
                    resp.set_header_by_name(
                        Some(&CefString::from("Vary")),
                        Some(&CefString::from("Origin")),
                        1,
                    );
                } else {
                    resp.set_header_by_name(
                        Some(&CefString::from("Access-Control-Allow-Origin")),
                        Some(&CefString::from("*")),
                        1,
                    );
                }
                resp.set_header_by_name(
                    Some(&CefString::from("Access-Control-Allow-Methods")),
                    Some(&CefString::from("GET, HEAD, POST, PUT, DELETE, OPTIONS")),
                    1,
                );
                let allow_headers = if st.req_headers.is_empty() {
                    "*"
                } else {
                    st.req_headers.as_str()
                };
                resp.set_header_by_name(
                    Some(&CefString::from("Access-Control-Allow-Headers")),
                    Some(&CefString::from(allow_headers)),
                    1,
                );
                resp.set_header_by_name(
                    Some(&CefString::from("Cross-Origin-Resource-Policy")),
                    Some(&CefString::from("cross-origin")),
                    1,
                );
                resp.set_header_by_name(
                    Some(&CefString::from("Cache-Control")),
                    Some(&CefString::from("no-store")),
                    1,
                );

                if st.is_options {
                    resp.set_status(204);
                    resp.set_status_text(Some(&CefString::from("No Content")));
                    resp.set_header_by_name(
                        Some(&CefString::from("Access-Control-Max-Age")),
                        Some(&CefString::from("86400")),
                        1,
                    );
                    resp.set_header_by_name(
                        Some(&CefString::from("Content-Length")),
                        Some(&CefString::from("0")),
                        1,
                    );
                } else {
                    match range {
                        ByteRange::Unsatisfiable => {
                            resp.set_status(416);
                            resp.set_status_text(Some(&CefString::from("Range Not Satisfiable")));
                            let cr = format!("bytes */{total}");
                            resp.set_header_by_name(
                                Some(&CefString::from("Content-Range")),
                                Some(&CefString::from(cr.as_str())),
                                1,
                            );
                            resp.set_header_by_name(
                                Some(&CefString::from("Content-Length")),
                                Some(&CefString::from("0")),
                                1,
                            );
                        }
                        ByteRange::Partial {
                            start,
                            end_inclusive,
                        } => {
                            let slice_len = end_inclusive - start + 1;
                            resp.set_status(206);
                            resp.set_status_text(Some(&CefString::from("Partial Content")));
                            resp.set_mime_type(Some(&CefString::from(
                                self.payload.mime_type.as_str(),
                            )));
                            if let Some(cs) = self.payload.charset.as_deref() {
                                resp.set_charset(Some(&CefString::from(cs)));
                            }
                            resp.set_header_by_name(
                                Some(&CefString::from("Accept-Ranges")),
                                Some(&CefString::from("bytes")),
                                1,
                            );
                            let cr = format!("bytes {start}-{end_inclusive}/{total}");
                            resp.set_header_by_name(
                                Some(&CefString::from("Content-Range")),
                                Some(&CefString::from(cr.as_str())),
                                1,
                            );
                            let cl = slice_len.to_string();
                            resp.set_header_by_name(
                                Some(&CefString::from("Content-Length")),
                                Some(&CefString::from(cl.as_str())),
                                1,
                            );
                            resp_len = if st.is_head { 0 } else { slice_len as i64 };
                        }
                        ByteRange::Full => {
                            resp.set_status(200);
                            resp.set_status_text(Some(&CefString::from("OK")));
                            resp.set_mime_type(Some(&CefString::from(
                                self.payload.mime_type.as_str(),
                            )));
                            if let Some(cs) = self.payload.charset.as_deref() {
                                resp.set_charset(Some(&CefString::from(cs)));
                            }
                            resp.set_header_by_name(
                                Some(&CefString::from("Accept-Ranges")),
                                Some(&CefString::from("bytes")),
                                1,
                            );
                            let cl = total.to_string();
                            resp.set_header_by_name(
                                Some(&CefString::from("Content-Length")),
                                Some(&CefString::from(cl.as_str())),
                                1,
                            );
                            resp_len = if st.is_head { 0 } else { total as i64 };
                        }
                    }
                }
            }
            if let Some(len) = response_length {
                *len = resp_len;
            }
        }

        fn skip(
            &self,
            bytes_to_skip: i64,
            bytes_skipped: Option<&mut i64>,
            _callback: Option<&mut ResourceSkipCallback>,
        ) -> i32 {
            if bytes_to_skip <= 0 {
                if let Some(s) = bytes_skipped {
                    *s = 0;
                }
                return 1;
            }
            let mut st = self.state.lock();
            let avail = st.end_exclusive.saturating_sub(st.offset);
            let skipped = avail.min(bytes_to_skip as usize);
            st.offset += skipped;
            if skipped == 0 {
                if let Some(s) = bytes_skipped {
                    *s = -2;
                }
                return 0;
            }
            if let Some(s) = bytes_skipped {
                *s = skipped as i64;
            }
            1
        }

        fn read(
            &self,
            data_out: *mut u8,
            bytes_to_read: i32,
            bytes_read: Option<&mut i32>,
            _callback: Option<&mut ResourceReadCallback>,
        ) -> i32 {
            if data_out.is_null() || bytes_to_read <= 0 {
                if let Some(r) = bytes_read {
                    *r = 0;
                }
                return 0;
            }
            let mut st = self.state.lock();
            if st.offset >= st.end_exclusive {
                if let Some(r) = bytes_read {
                    *r = 0;
                }
                return 0;
            }
            let avail = st.end_exclusive - st.offset;
            let n = avail.min(bytes_to_read as usize);
            unsafe {
                ptr::copy_nonoverlapping(self.payload.body.as_ptr().add(st.offset), data_out, n);
            }
            st.offset += n;
            if let Some(r) = bytes_read {
                *r = n as i32;
            }
            1
        }
    }
}

fn resolve_page_host(
    current_host: &RwLock<String>,
    frame: Option<&Frame>,
    req: &Request,
) -> String {
    let host = current_host.read().clone();
    if !host.is_empty() {
        return host;
    }
    if let Some(f) = frame {
        let frame_url = cef_userfree_to_string(&f.url());
        if let Some(h) = extract_host(&frame_url) {
            return h;
        }
    }
    let ref_url = cef_userfree_to_string(&req.referrer_url());
    extract_host(&ref_url).unwrap_or_default()
}

fn strip_response_headers(resp: &mut Response, to_strip: &[String]) {
    if to_strip.is_empty() || resp.is_read_only() != 0 {
        return;
    }
    let strip_set: HashSet<String> = to_strip
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .collect();
    if strip_set.is_empty() {
        return;
    }
    let mut current = CefStringMultimap::new();
    resp.header_map(Some(&mut current));
    let mut filtered = CefStringMultimap::new();
    let mut removed_any = false;
    for (key, values) in current {
        if strip_set.contains(&key.to_ascii_lowercase()) {
            removed_any = true;
            continue;
        }
        for val in values {
            filtered.append(&key, &val);
        }
    }
    if removed_any {
        resp.set_header_map(Some(&mut filtered));
    }
}

wrap_resource_request_handler! {
    struct AronaResourceRequestHandler {
        tab_id: TabId,
        current_host: Arc<RwLock<String>>,
        adblock: Arc<RwLock<Arc<AdblockEngine>>>,
        tx: flume::Sender<WebEvent>,
        redirect_payload: Arc<Mutex<Option<Arc<ParsedDataUri>>>>,
    }

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            *self.redirect_payload.lock() = None;
            let Some(req) = request else {
                return ReturnValue::CONTINUE;
            };
            let url = cef_userfree_to_string(&req.url());
            if skip_adblock_url(&url) {
                return ReturnValue::CONTINUE;
            }
            let page_host = self.current_host.read().clone();
            let engine = Arc::clone(&*self.adblock.read());
            use cef::sys::cef_resource_type_t as Rt;
            let rt = cef::sys::cef_resource_type_t::from(req.resource_type());
            let kind = match rt {
                Rt::RT_SCRIPT | Rt::RT_WORKER | Rt::RT_SHARED_WORKER | Rt::RT_SERVICE_WORKER => {
                    RequestKind::Script
                }
                Rt::RT_IMAGE | Rt::RT_FAVICON => RequestKind::Image,
                Rt::RT_STYLESHEET => RequestKind::Stylesheet,
                Rt::RT_XHR => RequestKind::Xhr,
                Rt::RT_MEDIA => RequestKind::Media,
                Rt::RT_SUB_FRAME => RequestKind::Subdocument,
                _ => RequestKind::Other,
            };
            match engine.check_network_decision(&url, &page_host, kind) {
                NetworkDecision::Block => {
                    if matches!(
                        rt,
                        Rt::RT_IMAGE
                            | Rt::RT_FAVICON
                            | Rt::RT_SUB_FRAME
                            | Rt::RT_OBJECT
                            | Rt::RT_SCRIPT
                    ) && let Some(b) = browser
                    {
                        let should_schedule = {
                            let mut map = pending_collapse_urls().lock();
                            let urls = map.entry(b.identifier()).or_default();
                            let was_empty = urls.is_empty();
                            if urls.len() < 128 && !urls.contains(&url) {
                                urls.push(url.clone());
                            }
                            was_empty && !urls.is_empty()
                        };
                        if should_schedule {
                            let mut task = FlushCollapseUrlsTask::new((*b).clone());
                            let _ = post_delayed_task(ThreadId::UI, Some(&mut task), 100);
                        }
                    }
                    let _ = self.tx.send(WebEvent::AdBlocked {
                        tab_id: self.tab_id,
                        url,
                        host: page_host,
                    });
                    return ReturnValue::CANCEL;
                }
                NetworkDecision::Redirect(data_uri) => {
                    let _ = self.tx.send(WebEvent::AdBlocked {
                        tab_id: self.tab_id,
                        url,
                        host: page_host,
                    });
                    // Serve via `resource_handler` with CORS + Range support rather than redirecting
                    // to a `data:` URL, which Chromium blocks on CORS `fetch`/`XHR` and some media loads.
                    if let Some(parsed) = parse_data_uri(&data_uri) {
                        *self.redirect_payload.lock() = Some(Arc::new(parsed));
                    } else {
                        req.set_url(Some(&CefString::from(data_uri.as_str())));
                    }
                }
                NetworkDecision::RewriteUrl(rewritten) => {
                    req.set_url(Some(&CefString::from(rewritten.as_str())));
                }
                NetworkDecision::Allow => {}
            }
            ReturnValue::CONTINUE
        }

        fn resource_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let payload = self.redirect_payload.lock().take()?;
            Some(AronaRedirectResourceHandler::new(
                payload,
                Arc::new(Mutex::new(RedirectResponseState::default())),
            ))
        }

        fn on_resource_response(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            response: Option<&mut Response>,
        ) -> i32 {
            let Some(resp) = response else {
                return 0;
            };
            if resp.is_read_only() != 0 {
                return 0;
            }
            let Some(req) = request else {
                return 0;
            };
            let url = cef_userfree_to_string(&req.url());
            if skip_adblock_url(&url) {
                return 0;
            }
            let engine = Arc::clone(&*self.adblock.read());
            if !engine.is_enabled() {
                return 0;
            }
            let page_host = resolve_page_host(&self.current_host, frame.as_deref(), req);
            if !page_host.is_empty() && engine.is_host_allowlisted(&page_host) {
                return 0;
            }
            let source_url = if page_host.is_empty() {
                String::new()
            } else {
                format!("https://{page_host}/")
            };
            let to_strip = engine.response_headers_to_strip(&url, &source_url);
            if !to_strip.is_empty() {
                strip_response_headers(resp, &to_strip);
            }
            0
        }

        fn resource_response_filter(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            response: Option<&mut Response>,
        ) -> Option<ResponseFilter> {
            let req = request?;
            let resp = response?;
            let url = cef_userfree_to_string(&req.url());
            if skip_adblock_url(&url) {
                return None;
            }
            let status = resp.status();
            if status != 0 && !(200..300).contains(&status) {
                return None;
            }
            let content_len = cef_userfree_to_string(
                &resp.header_by_name(Some(&CefString::from("content-length"))),
            );
            if let Ok(len) = content_len.trim().parse::<usize>()
                && len > MAX_FILTER_BYTES
            {
                return None;
            }
            let engine = Arc::clone(&*self.adblock.read());
            if !engine.is_enabled() {
                return None;
            }
            let page_host = resolve_page_host(&self.current_host, frame.as_deref(), req);
            if !page_host.is_empty() && engine.is_host_allowlisted(&page_host) {
                return None;
            }
            let mime = cef_userfree_to_string(&resp.mime_type());
            let mode = classify_prune_mode(&mime, &url)?;
            Some(create_body_prune_filter(mode))
        }
    }
}

wrap_request_handler! {
    struct AronaRequestHandler {
        tab_id: TabId,
        current_host: Arc<RwLock<String>>,
        adblock: Arc<RwLock<Arc<AdblockEngine>>>,
        doc_start_bundle_cache: Arc<Mutex<Option<(String, u64, String)>>>,
        tx: flume::Sender<WebEvent>,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            user_gesture: i32,
            is_redirect: i32,
        ) -> i32 {
            let Some(frame) = frame else {
                return 0;
            };
            if frame.is_main() == 0 {
                return 0;
            }
            if let Some(b) = browser.as_ref() {
                pending_collapse_urls().lock().remove(&b.identifier());
            }
            let Some(req) = request else {
                return 0;
            };
            let url = cef_userfree_to_string(&req.url());
            if url.is_empty() || url.eq_ignore_ascii_case("about:blank") {
                return 0;
            }
            let page_host = self.current_host.read().clone();
            let engine = Arc::clone(&*self.adblock.read());
            if is_redirect != 0 || user_gesture == 0 {
                let pop_decision = engine.check_network_decision(
                    &url,
                    &page_host,
                    RequestKind::Popup,
                );
                let net_decision = if matches!(pop_decision, NetworkDecision::Allow) {
                    engine.check_network_decision(
                        &url,
                        &page_host,
                        RequestKind::Unknown,
                    )
                } else {
                    pop_decision
                };
                if matches!(
                    net_decision,
                    NetworkDecision::Block | NetworkDecision::Redirect(_)
                ) {
                    let _ = self.tx.send(WebEvent::AdBlocked {
                        tab_id: self.tab_id,
                        url,
                        host: page_host,
                    });
                    
                    return 1;
                }
            }

            if let NetworkDecision::RewriteUrl(new_url) = engine.check_network_decision(
                &url,
                &page_host,
                RequestKind::Document,
            ) && new_url != url
            {
                frame.load_url(Some(&CefString::from(new_url.as_str())));
                return 1;
            }

            // Pre-deliver document_start scriptlets + procedural cosmetics to the renderer
            // process so `on_context_created` runs them synchronously before any page script.
            let target_url = strip_url_fragment(&url);
            let bundle = build_document_start_bundle(&engine, &url);
            if let Some(mut msg) = process_message_create(Some(&CefString::from(SCRIPTLET_MSG_NAME))) {
                if let Some(list) = msg.argument_list() {
                    list.set_string(0, Some(&CefString::from(target_url)));
                    list.set_string(1, Some(&CefString::from(bundle.as_str())));
                }
                frame.send_process_message(ProcessId::RENDERER, Some(&mut msg));
            }
            *self.doc_start_bundle_cache.lock() = Some((
                target_url.to_owned(),
                engine.source_key(),
                bundle,
            ));
            0
        }

        fn on_open_urlfrom_tab(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            target_url: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            user_gesture: i32,
        ) -> i32 {
            if matches!(
                target_disposition,
                WindowOpenDisposition::NEW_BACKGROUND_TAB
                    | WindowOpenDisposition::NEW_FOREGROUND_TAB
                    | WindowOpenDisposition::NEW_WINDOW
            ) {
                let url = target_url.map(cef_str_to_string).unwrap_or_default();
                let page_host = self.current_host.read().clone();
                if self.adblock.read().should_block_popup(
                    &url,
                    &page_host,
                    user_gesture != 0,
                    target_disposition == WindowOpenDisposition::NEW_WINDOW,
                ) {
                    let _ = self.tx.send(WebEvent::AdBlocked {
                        tab_id: self.tab_id,
                        url,
                        host: page_host,
                    });
                    
                    return 1;
                }
                if !url.is_empty() && !url.eq_ignore_ascii_case("about:blank") {
                    let _ = self.tx.send(WebEvent::NewWindowRequested {
                        tab_id: self.tab_id,
                        url,
                        activate: target_disposition != WindowOpenDisposition::NEW_BACKGROUND_TAB,
                    });
                }
                return 1;
            }
            0
        }

        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            is_navigation: i32,
            _is_download: i32,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            // Never block top-level document navigations; filter subresources and sub-frame navigations.
            if is_navigation != 0 && frame.as_ref().is_none_or(|f| f.is_main() != 0) {
                return None;
            }
            if !self.adblock.read().is_enabled() {
                return None;
            }
            if let Some(req) = request {
                let url = cef_userfree_to_string(&req.url());
                if skip_adblock_url(&url) {
                    return None;
                }
            }
            Some(AronaResourceRequestHandler::new(
                self.tab_id,
                Arc::clone(&self.current_host),
                Arc::clone(&self.adblock),
                self.tx.clone(),
                Arc::new(Mutex::new(None)),
            ))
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
    pub(super) struct AronaCefClient {
        tab_id: TabId,
        initial_parent_hwnd: isize,
        parent_hwnd: Arc<AtomicIsize>,
        profile_name: String,
        init_script: Arc<RwLock<String>>,
        current_host: Arc<RwLock<String>>,
        doc_start_bundle_cache: Arc<Mutex<Option<(String, u64, String)>>>,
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
            _browser: Option<&mut Browser>,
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
                            let css = self
                                .shared
                                .adblock
                                .read()
                                .generic_cosmetic_css_for_classes_ids(&frame_url, &classes, &ids);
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
                    other => dispatch_bridge_message(self.tab_id, other, &self.shared.tx),
                }
            }
            1
        }
    }
}

fn dispatch_bridge_message(tab_id: TabId, msg: BridgeMessage, tx: &flume::Sender<WebEvent>) {
    let ev = match msg {
        BridgeMessage::CosmeticQuery { .. } => return,
        BridgeMessage::Peek { url } => WebEvent::PeekRequested { tab_id, url },
        BridgeMessage::SetupDone(choices) => WebEvent::SetupFinished { tab_id, choices },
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
        BridgeMessage::AutofillRequest { entry_id } => {
            WebEvent::AutofillRequested { tab_id, entry_id }
        }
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
mod setup_message_tests {
    use super::BridgeMessage;

    #[test]
    fn setup_page_message_parses_and_presets_match() {
        let raw = r#"{"type":"setup_done","retard_mode":true,"search_engine":"Kagi","search_suggestions":false,"theme":"Shiroko","adblock":true,"cosmetic_filtering":false,"block_popups":true,"youtube_ad_blocking":true,"auto_pip":true,"spellcheck":false,"open_import":true,"app_icon":"halo_ribbon"}"#;
        let Ok(BridgeMessage::SetupDone(c)) = serde_json::from_str::<BridgeMessage>(raw) else {
            panic!("setup_done did not parse");
        };
        assert!(c.retard_mode && c.auto_pip && c.open_import && !c.cosmetic_filtering);
        assert_eq!((c.search_engine.as_str(), c.theme.as_str()), ("Kagi", "Shiroko"));
        assert_eq!(c.app_icon, "halo_ribbon");

        // The setup page hardcodes preset labels; keep them in sync with the Rust presets.
        let html = include_str!("../../../arona_app/assets/setup/index.html");
        for e in arona_core::SearchEngine::presets() {
            assert!(html.contains(&format!("'{}'", e.label())), "engine {}", e.label());
        }
        for t in arona_core::SpaceTheme::presets() {
            assert!(html.contains(&format!("'{}'", t.name)), "theme {}", t.name);
        }
        for (id, label) in arona_core::model::APP_ICON_PRESETS {
            assert!(html.contains(&format!("'{id}'")), "icon id {id}");
            assert!(html.contains(&format!("'{label}'")), "icon label {label}");
        }
    }
}

#[cfg(test)]
mod skip_adblock_url_tests {
    #[test]
    fn skips_extension_and_inline_urls_only() {
        for u in ["chrome-extension://abc/bg.js", "arona-ext://x/y", "data:text/plain,hi", "blob:https://a.b/1"] {
            assert!(super::skip_adblock_url(u), "{u}");
        }
        for u in ["https://ads.example/a.js", "http://x.y/", ""] {
            assert!(!super::skip_adblock_url(u), "{u}");
        }
    }
}

#[cfg(test)]
mod redirect_handler_tests {
    use super::{ByteRange, parse_byte_range, parse_data_uri};

    #[test]
    fn parses_base64_and_binary_data_uris() {
        let js = parse_data_uri("data:application/javascript;base64,KCgpID0+IHt9KSgpOw==").unwrap();
        assert_eq!(js.mime_type, "application/javascript");
        assert_eq!(js.charset, None);
        assert_eq!(js.body, b"(() => {})();");

        // Binary payload with 0x00 and 0xFF (like MP4/MP3 frames)
        let bin = parse_data_uri("data:video/mp4;base64,AAAA//8=").unwrap();
        assert_eq!(bin.mime_type, "video/mp4");
        assert_eq!(bin.body, vec![0x00, 0x00, 0x00, 0xff, 0xff]);

        let mp3 = parse_data_uri("data:audio/mpeg;base64,//uQ").unwrap();
        assert_eq!(mp3.mime_type, "audio/mpeg");
        assert_eq!(mp3.body, vec![0xff, 0xfb, 0x90]);

        let empty = parse_data_uri("data:text/css;base64,").unwrap();
        assert_eq!(empty.mime_type, "text/css");
        assert!(empty.body.is_empty());
    }

    #[test]
    fn parses_plain_and_percent_encoded_data_uris() {
        let xml = parse_data_uri(
            "data:application/xml;charset=utf-8,%3C?xml%20version=%221.0%22?%3E%3CVAST/%3E",
        )
        .unwrap();
        assert_eq!(xml.mime_type, "application/xml");
        assert_eq!(xml.charset.as_deref(), Some("utf-8"));
        assert_eq!(xml.body, b"<?xml version=\"1.0\"?><VAST/>");

        let default_mime = parse_data_uri("data:,a+b%20c").unwrap();
        assert_eq!(default_mime.mime_type, "text/plain");
        assert_eq!(default_mime.body, b"a+b c");

        assert!(parse_data_uri("https://example.com").is_none());
        assert!(parse_data_uri("data:text/plain;base64,not!valid").is_none());
    }

    #[test]
    fn parses_http_byte_ranges() {
        assert_eq!(parse_byte_range("", 100), ByteRange::Full);
        assert_eq!(
            parse_byte_range("bytes=0-", 100),
            ByteRange::Partial {
                start: 0,
                end_inclusive: 99,
            }
        );
        assert_eq!(
            parse_byte_range("bytes=10-19", 100),
            ByteRange::Partial {
                start: 10,
                end_inclusive: 19,
            }
        );
        assert_eq!(
            parse_byte_range("bytes=50-500", 100),
            ByteRange::Partial {
                start: 50,
                end_inclusive: 99,
            }
        );
        assert_eq!(
            parse_byte_range("bytes=-12", 100),
            ByteRange::Partial {
                start: 88,
                end_inclusive: 99,
            }
        );
        assert_eq!(parse_byte_range("bytes=100-", 100), ByteRange::Unsatisfiable);
        assert_eq!(parse_byte_range("bytes=0-", 0), ByteRange::Full);
        assert_eq!(parse_byte_range("bytes=0-1, 2-3", 100), ByteRange::Full);
    }
}
