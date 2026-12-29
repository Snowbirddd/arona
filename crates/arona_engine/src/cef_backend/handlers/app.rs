//! CEF application lifecycle, command-line switches, V8 bridge, and document_start injection.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

use arona_core::AdblockEngine;
use arona_core::url_util::{extract_host, is_web_url};
use cef::*;
use parking_lot::Mutex;

use super::super::accessibility::{self, Description};
use super::super::{CEF_STARTUP_EXT_DIRS, cef_str_to_string, cef_userfree_to_string};

pub(super) const BRIDGE_MSG_NAME: &str = "arona_bridge";
pub(super) const SCRIPTLET_MSG_NAME: &str = "arona_scriptlets";

const BASE_ENABLED_FEATURES: &str = "OverlayScrollbar,FluentOverlayScrollbar,\
    IntensiveWakeUpThrottling,\
    DocumentPictureInPictureAPI";

// CalculateNativeWinOcclusion: it wrongly decides embedded page windows are covered and stops
// drawing them, leaving a black page until a click or resize.
// Glic (Gemini) has every page read out for it, 30-40 ms each. AimEnabled asks Google at every start
// whether "AI Mode" is available, NetworkTimeServiceQuerying asks it for the time.
const BASE_DISABLED_FEATURES: &str = "CalculateNativeWinOcclusion,AutofillServerCommunication,OptimizationHints,MediaRouter,\
    PasswordManagerOnboarding,SegmentationPlatform,\
    OptimizationGuideModelDownloading,OptimizationTargetPrediction,PrivacySandboxSettings4,\
    InterestFeedV2,SafeBrowsing,Translate,LensStandalone,SpeechSynthesis,\
    CompressionDictionaryTransport,\
    Glic,AimEnabled,NetworkTimeServiceQuerying";

static RENDERER_PENDING_SCRIPTLETS: OnceLock<Mutex<HashMap<i32, (String, String)>>> =
    OnceLock::new();

fn renderer_pending_scriptlets() -> &'static Mutex<HashMap<i32, (String, String)>> {
    RENDERER_PENDING_SCRIPTLETS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn strip_url_fragment(url: &str) -> &str {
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
  const rIC = window.requestIdleCallback
    ? (fn) => window.requestIdleCallback(fn, { timeout: 250 })
    : (fn) => setTimeout(fn, 150);
  const schedule = () => {
    if (timer) return;
    timer = setTimeout(() => { timer = 0; rIC(sweep); }, 150);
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
/// puts each batch's CSS in its own `<style data-arona-generic>` so Blink parses only the
/// new rules instead of re-parsing one ever-growing sheet.
const ON_DEMAND_GENERIC_COSMETICS_JS: &str = r#"(() => {
  'use strict';
  if (window.__aronaAppendCosmeticCss) return;
  window.__aronaAppendCosmeticCss = (css) => {
    if (!css) return;
    const parent = document.head || document.documentElement;
    if (!parent) return;
    const s = document.createElement('style');
    s.dataset.aronaGeneric = '';
    s.textContent = css;
    parent.appendChild(s);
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
  const sched = () => {
    if (scheduled || document.hidden) return;
    scheduled = true;
    rIC(flush);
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

pub(super) const HOVER_LINK_JS: &str = r#"(() => {
  if (window.__aronaHoverLink) return;
  window.__aronaHoverLink = 1;
  let last = '';
  const send = (u) => {
    if (u === last) return;
    last = u;
    try {
      window.chrome && window.chrome.webview && window.chrome.webview.postMessage(
        JSON.stringify({ type: 'hover_link', url: u })
      );
    } catch (_) {}
  };
  const findHref = (e) => {
    const path = e.composedPath ? e.composedPath() : null;
    if (path) {
      for (let i = 0; i < path.length; i++) {
        const n = path[i];
        if (n && (n.tagName === 'A' || n.tagName === 'AREA') && n.href) return n.href;
      }
      return '';
    }
    const a = e.target && e.target.closest ? e.target.closest('a[href], area[href]') : null;
    return a ? (a.href || '') : '';
  };
  window.addEventListener('pointerover', (e) => send(findHref(e)), { passive: true, capture: true });
  window.addEventListener('mouseout', (e) => { if (!e.relatedTarget) send(''); }, { passive: true, capture: true });
  window.addEventListener('blur', () => send(''), { passive: true });
  window.addEventListener('scroll', () => send(''), { passive: true, capture: true });
  // Arona pauses hidden tabs. If this one keeps running anyway, it wants to know (`page_is_running`).
  // The delay leaves out the moment in which Arona itself wakes a page to pause it.
  let timer = 0;
  const running = () => {
    clearTimeout(timer);
    timer = document.hidden ? 0 : setTimeout(() => {
      try { window.chrome.webview.postMessage('{"type":"page_running"}'); } catch (_) {}
    }, 150);
  };
  document.addEventListener('visibilitychange', running);
  running();
})();"#;

pub(super) fn build_document_start_bundle(adblock: &AdblockEngine, url: &str) -> String {
    if !adblock.is_enabled() {
        return String::new();
    }
    let trimmed = url.trim();
    if !is_web_url(trimmed) {
        return String::new();
    }
    if extract_host(trimmed).is_some_and(|host| adblock.is_host_allowlisted(&host)) {
        return String::new();
    }

    // Build the wrapper in place (no second copy of the bundle via `format!`).
    let mut bundle = String::with_capacity(
        BLOCKED_ELEMENT_COLLAPSER_JS.len() + ON_DEMAND_GENERIC_COSMETICS_JS.len() + 1024,
    );
    bundle.push_str(
        "(() => { if (window.__aronaScriptletsRan === document) return; \
         window.__aronaScriptletsRan = document;\n",
    );
    bundle.push_str(BLOCKED_ELEMENT_COLLAPSER_JS);
    bundle.push('\n');

    if let Some(csp) = adblock.csp_directives_for_url(trimmed, false) {
        let csp_json = serde_json::to_string(&csp).unwrap_or_else(|_| "\"\"".into());
        bundle.push_str(&format!(
            "(() => {{ try {{ const m = document.createElement('meta'); \
             m.httpEquiv = 'Content-Security-Policy'; m.content = {csp_json}; \
             (document.head || document.documentElement).prepend(m); }} catch (_) {{}} }})();\n"
        ));
    }
    let (cosmetic_css, scriptlets, generichide) =
        adblock.cosmetic_and_scriptlets_with_generichide_for_url(trimmed);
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
    bundle.push_str("\n})();");
    bundle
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
    pub(in super::super) struct AronaCefApp;

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            let Some(cmd) = command_line else {
                return;
            };
            // Chromium passes on to its child processes what they need.
            if process_type.is_some_and(|t| !cef_str_to_string(t).is_empty()) {
                return;
            }
            // Strictly disable background networking, telemetry, pings, first-run work, and built-in autofill popups.
            cmd.append_switch(Some(&CefString::from("no-first-run")));
            // Always-on local gateway: direct when the built-in VPN is off, tunnelled when on.
            if let Some(port) = arona_vpn::gateway_port_started() {
                cmd.append_switch_with_value(
                    Some(&CefString::from("proxy-server")),
                    Some(&CefString::from(format!("socks5://127.0.0.1:{port}").as_str())),
                );
            }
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
            cmd.append_switch(Some(&CefString::from("disable-stack-profiler")));
            cmd.append_switch_with_value(
                Some(&CefString::from("disk-cache-size")),
                Some(&CefString::from("536870912")),
            );
            cmd.append_switch_with_value(
                Some(&CefString::from("media-cache-size")),
                Some(&CefString::from("67108864")),
            );

            let gpu_boost = crate::GPU_BOOST.load(std::sync::atomic::Ordering::Relaxed);
            if gpu_boost {
                cmd.append_switch(Some(&CefString::from("enable-gpu-rasterization")));
                cmd.append_switch(Some(&CefString::from("enable-zero-copy")));
            }
            if crate::OLED_FONT_FIX.load(std::sync::atomic::Ordering::Relaxed) {
                cmd.append_switch(Some(&CefString::from("disable-lcd-text")));
            }
            let mut enabled_features = format!(
                "{BASE_ENABLED_FEATURES},RunVideoCaptureServiceInBrowserProcess,ParallelDownloading"
            );
            match accessibility::description() {
                Description::OnRequest => {}
                Description::OnScreen => enabled_features.push_str(",AccessibilityOnScreenAXMode"),
                Description::Never => {
                    let off = CefString::from("disable-platform-accessibility-integration");
                    cmd.append_switch(Some(&off));
                }
            }
            cmd.append_switch_with_value(
                Some(&CefString::from("enable-features")),
                Some(&CefString::from(enabled_features.as_str())),
            );

            // No `renderer-process-limit`: at the limit Chromium keeps no page process in reserve, and
            // every new site waits ~30 ms for one to start. Back/forward pages alone reach 8.
            cmd.append_switch(Some(&CefString::from("process-per-site")));
            cmd.append_switch_with_value(
                Some(&CefString::from("js-flags")),
                Some(&CefString::from("--max-old-space-size=1024")),
            );
            cmd.append_switch(Some(&CefString::from("disable-unsafe-swiftshader")));

            // Load enabled Arona extensions natively into Chromium's MV3 runtime on browser startup.
            let startup_ext_dirs = CEF_STARTUP_EXT_DIRS.get().filter(|dirs| !dirs.is_empty());
            // `--load-extension` is only re-enabled when Arona itself passes extensions.
            let disabled_features: Cow<'static, str> = if startup_ext_dirs.is_some() {
                Cow::Owned(format!(
                    "{BASE_DISABLED_FEATURES},DisableLoadExtensionCommandLineSwitch"
                ))
            } else {
                Cow::Borrowed(BASE_DISABLED_FEATURES)
            };
            cmd.append_switch_with_value(
                Some(&CefString::from("disable-features")),
                Some(&CefString::from(disabled_features.as_ref())),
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

#[cfg(test)]
mod document_start_bundle_tests {
    use arona_core::AdblockEngine;

    use super::build_document_start_bundle;

    #[test]
    fn skips_internal_disabled_and_allowlisted_urls() {
        let enabled = AdblockEngine::new(true, &[], &["allowed.example".to_owned()]);
        for skipped in [
            "",
            "about:blank",
            "arona://newtab",
            "arona-ext://abc/index.html",
            "chrome-extension://abc/popup.html",
            "file:///C:/test.html",
            "https://allowed.example/page",
            "http://sub.allowed.example/page",
        ] {
            assert!(
                build_document_start_bundle(&enabled, skipped).is_empty(),
                "expected empty bundle for {skipped}"
            );
        }

        let disabled = AdblockEngine::new(false, &[], &[]);
        assert!(build_document_start_bundle(&disabled, "https://example.com/").is_empty());

        let bundle = build_document_start_bundle(&enabled, "https://example.com/");
        assert!(bundle.contains("__aronaCollapseUrl"));
        assert!(bundle.contains("__aronaAppendCosmeticCss"));
    }
}

