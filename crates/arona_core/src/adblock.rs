//! Brave Shields (`adblock-rust`) powered adblocker, tracker shield, cosmetic filter & scriptlet engine.
//!
//! Uses Brave's official `adblock` crate (Adblock Plus + uBlock Origin + AdGuard syntax, full PSL,
//! `$popup`/`$3p`/`$domain=`/`$badfilter`/regex rules, cosmetic CSS, and `##+js(...)` scriptlet
//! injection via built-in uBlock-compatible scriptlet resources).

use std::collections::HashSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use adblock::Engine as BraveEngine;
use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request as BraveRequest;
use adblock::resources::{MimeType, PermissionMask, Resource, ResourceType};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::url_util::extract_host;

/// Default curated ad/tracker/popunder domain list (fed into Brave's `FilterSet` as `||domain^`).
const DEFAULT_BLOCK_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "google-analytics.com",
    "googletagmanager.com",
    "googletagservices.com",
    "adservice.google.com",
    "pagead2.googlesyndication.com",
    "ads.youtube.com",
    "taboola.com",
    "outbrain.com",
    "amazon-adsystem.com",
    "adnxs.com",
    "criteo.com",
    "criteo.net",
    "adroll.com",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "casalemedia.com",
    "adsrvr.org",
    "scorecardresearch.com",
    "quantserve.com",
    "hotjar.com",
    "clarity.ms",
    "mixpanel.com",
    "segment.io",
    "segment.com",
    "amplitude.com",
    "connect.facebook.net",
    "pixel.facebook.com",
    "ads-twitter.com",
    "analytics.twitter.com",
    "ads.tiktok.com",
    "analytics.tiktok.com",
    "ads.linkedin.com",
    "snap.licdn.com",
    "bat.bing.com",
    "zedo.com",
    "serving-sys.com",
    "mediavine.com",
    "adthrive.com",
    "buysellads.com",
    "revcontent.com",
    "mgid.com",
    "zemanta.com",
    "branch.io",
    "appsflyer.com",
    "adjust.com",
    "chartbeat.com",
    "newrelic.com",
    "nr-data.net",
    "fullstory.com",
    "logrocket.com",
    "smartadserver.com",
    "bidswitch.net",
    "sharethrough.com",
    "triplelift.com",
    "33across.com",
    "indexww.com",
    "moatads.com",
    "omtrdc.net",
    "demdex.net",
    "krxd.net",
    "bluekai.com",
    "rlcdn.com",
    "liveramp.com",
    "popads.net",
    "popcash.net",
    "propellerads.com",
    "adsterra.com",
    "highperformanceformat.com",
    "effectivegatecpm.com",
    "profitablegatecpm.com",
    "topcreativeformat.com",
    "monetag.com",
    "exoclick.com",
    "exosrv.com",
    "realsrv.com",
    "tsyndicate.com",
    "juicyads.com",
    "trafficjunky.net",
    "trafficstars.com",
    "hilltopads.net",
    "hilltopads.com",
    "clickadu.com",
    "clickadu.net",
    "clickadu.org",
    "clickadu.biz",
    "clickadu.info",
    "adcash.com",
    "adcash.net",
    "admaven.com",
    "admaven.net",
    "galaksion.com",
    "galaksion.net",
    "propellerclick.com",
    "propeller-tracking.com",
    "onclasrv.com",
    "onclickmax.com",
    "onclickclear.com",
    "onclickperformance.com",
    "acscdn.net",
    "richpush.co",
    "evadav.com",
    "pushground.com",
    "bidvertiser.com",
    "clickaine.com",
    "adspyglass.com",
    "acscdn.com",
    "onclkds.com",
    "onclickalgo.com",
    "alwingulla.com",
    "pubfuture-ad.com",
    "adskeeper.com",
    "adskeeper.co.uk",
    "pushame.com",
    "pushub.net",
    "propush.me",
    "a-ads.com",
    "coinzilla.com",
    "bitmedia.io",
    "zeroredirect1.com",
];

/// Path/query markers commonly used by popunder/clickunder redirect scripts.
const POPUP_URL_SIGNATURES: &[&str] = &[
    "/popunder",
    "/clickunder",
    "popunder=",
    "clickunder=",
    "/afu.php",
    "/apu.php",
    "/adclick",
    "/adredir",
    "/pop.js",
    "/pop.php",
];

/// Trusted identity / checkout hosts that legitimately require cross-site popup windows.
const TRUSTED_POPUP_HOSTS: &[&str] = &[
    "accounts.google.com",
    "appleid.apple.com",
    "login.microsoftonline.com",
    "login.live.com",
    "auth0.com",
    "okta.com",
    "accounts.spotify.com",
    "id.twitch.tv",
    "steamcommunity.com",
    "paypal.com",
    "stripe.com",
];

/// Default conservative cosmetic selectors that hide common ad containers cleanly.
const DEFAULT_COSMETIC_SELECTORS: &[&str] = &[
    "ins.adsbygoogle",
    "[data-ad-slot]",
    "[data-google-query-id]",
    "iframe[src*='doubleclick.net']",
    "iframe[src*='googlesyndication.com']",
    ".OUTBRAIN",
    "[id^='taboola-']",
    "object[type='application/x-shockwave-flash']",
    "embed[type='application/x-shockwave-flash']",
    "object[data*='.swf']",
    "embed[src*='.swf']",
];

/// Request type reported by the browser engine, mapped directly to Brave `adblock-rust` request types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestKind {
    /// Type not reported; guessed from the URL's file extension.
    Unknown,
    Document,
    Script,
    Image,
    Stylesheet,
    Xhr,
    Media,
    Subdocument,
    Popup,
    /// Reported, but not one of the types filter options can name.
    Other,
}

/// Full uBlock Origin / Brave network filtering decision for a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkDecision {
    Allow,
    Block,
    /// `$redirect=` / `$redirect-rule=` data URI (e.g. `data:application/javascript;base64,...`).
    Redirect(String),
    /// `$removeparam=` rewritten URL with tracking query parameters stripped.
    RewriteUrl(String),
}

/// Network decision paired with the matched filter rule string (for the uBO Request Logger).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkOutcome {
    pub decision: NetworkDecision,
    pub matched_rule: Option<String>,
}

fn infer_request_type(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let file = path.rsplit('/').next().unwrap_or("");
    match file.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).as_deref() {
        Some("js" | "mjs") => "script",
        Some("css") => "stylesheet",
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "avif" | "bmp") => "image",
        _ => "other",
    }
}

/// Scriptlets that write page state; only the user's own rules may use them, not subscribed lists.
const TRUSTED_PERMISSION: PermissionMask = PermissionMask::from_bits(1);

fn scriptlet_resource(name: &str, aliases: &[&str], js_template: &str) -> Resource {
    let trusted_only = matches!(
        name,
        "trusted-set-constant.js" | "cookie-remover.js" | "set-local-storage-item.js"
    );
    Resource {
        name: name.to_owned(),
        aliases: aliases.iter().map(|s| (*s).to_owned()).collect(),
        kind: ResourceType::Template,
        content: BASE64.encode(js_template),
        dependencies: Vec::new(),
        permission: if trusted_only { TRUSTED_PERMISSION } else { PermissionMask::default() },
    }
}

fn mime_resource(name: &str, aliases: &[&str], mime: MimeType, bytes: &[u8]) -> Resource {
    Resource {
        name: name.to_owned(),
        aliases: aliases.iter().map(|s| (*s).to_owned()).collect(),
        kind: ResourceType::Mime(mime),
        content: BASE64.encode(bytes),
        dependencies: Vec::new(),
        permission: PermissionMask::default(),
    }
}

/// Core Brave / uBlock Origin compatible scriptlet & redirect resources so `##+js(...)`
/// rules in uBlock filters, EasyList, and AdGuard Base defuse popunders & anti-adblock scripts
/// at `document_start` before `window.open` ever fires.
fn builtin_resources() -> &'static [Resource] {
    static RESOURCES: OnceLock<Vec<Resource>> = OnceLock::new();
    RESOURCES.get_or_init(|| {
        vec![
        // 1. no-window-open-if (nowoif / AdGuard prevent-window-open): blocks scripted window.open popunders
        scriptlet_resource(
            "no-window-open-if.js",
            &[
                "nowoif.js",
                "window.open-defuser.js",
                "prevent-window-open.js",
            ],
            r#"(() => {
  'use strict';
  let needle = '{{1}}';
  if (needle === '{{1}}') needle = '';
  const negate = needle.startsWith('!');
  if (negate) needle = needle.slice(1);
  let re = null;
  if (needle.startsWith('/') && needle.lastIndexOf('/') > 0) {
    const last = needle.lastIndexOf('/');
    try { re = new RegExp(needle.slice(1, last), needle.slice(last + 1)); } catch (_) {}
  } else if (needle) {
    try { re = new RegExp(needle.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')); } catch (_) {}
  }
  const origOpen = window.open;
  window.open = new Proxy(origOpen, {
    apply(target, thisArg, args) {
      const url = args.length > 0 ? String(args[0] ?? '') : '';
      const matched = re ? re.test(url) : true;
      const shouldBlock = negate ? !matched : matched;
      if (shouldBlock) {
        return { closed: false, close() {}, focus() {}, blur() {}, postMessage() {}, location: { href: url, replace() {}, assign() {} }, document: { write() {}, writeln() {}, open() {}, close() {} } };
      }
      return Reflect.apply(target, thisArg, args);
    }
  });
})();"#,
        ),
        // 2. abort-on-property-read (aopr)
        scriptlet_resource(
            "abort-on-property-read.js",
            &["aopr.js"],
            r#"(() => {
  'use strict';
  const chain = '{{1}}';
  if (!chain || chain === '{{1}}') return;
  const magic = String.fromCharCode(Date.now() % 26 + 97) + Math.random().toString(36).slice(2);
  const abort = () => { throw new ReferenceError(magic); };
  const parts = chain.split('.');
  const trap = (owner, idx) => {
    const prop = parts[idx];
    if (idx === parts.length - 1) {
      try { Object.defineProperty(owner, prop, { get: abort, set() {}, configurable: true }); } catch (_) {}
      return;
    }
    let val = owner[prop];
    if (val && (typeof val === 'object' || typeof val === 'function')) {
      trap(val, idx + 1);
      return;
    }
    try {
      Object.defineProperty(owner, prop, {
        configurable: true,
        get() { return val; },
        set(v) { val = v; if (v && (typeof v === 'object' || typeof v === 'function')) trap(v, idx + 1); }
      });
    } catch (_) {}
  };
  trap(window, 0);
})();"#,
        ),
        // 3. abort-on-property-write (aopw)
        scriptlet_resource(
            "abort-on-property-write.js",
            &["aopw.js"],
            r#"(() => {
  'use strict';
  const chain = '{{1}}';
  if (!chain || chain === '{{1}}') return;
  const magic = String.fromCharCode(Date.now() % 26 + 97) + Math.random().toString(36).slice(2);
  const parts = chain.split('.');
  let owner = window;
  for (let i = 0; i < parts.length - 1; i++) {
    owner = owner && owner[parts[i]];
    if (!owner) return;
  }
  try {
    Object.defineProperty(owner, parts[parts.length - 1], {
      configurable: true,
      get() { return undefined; },
      set() { throw new ReferenceError(magic); }
    });
  } catch (_) {}
})();"#,
        ),
        // 4. set-constant (set)
        scriptlet_resource(
            "set-constant.js",
            &["set.js"],
            r#"(() => {
  'use strict';
  const chain = '{{1}}';
  const rawVal = '{{2}}';
  if (!chain || chain === '{{1}}') return;
  let cValue;
  if (rawVal === 'undefined' || rawVal === '{{2}}') cValue = undefined;
  else if (rawVal === 'false') cValue = false;
  else if (rawVal === 'true') cValue = true;
  else if (rawVal === 'null') cValue = null;
  else if (rawVal === 'noopFunc') cValue = () => {};
  else if (rawVal === 'trueFunc') cValue = () => true;
  else if (rawVal === 'falseFunc') cValue = () => false;
  else if (rawVal === 'emptyObj') cValue = {};
  else if (rawVal === 'emptyArr') cValue = [];
  else if (rawVal === "''") cValue = '';
  else if (/^-?\d+$/.test(rawVal)) cValue = Number(rawVal);
  else cValue = rawVal;
  const parts = chain.split('.');
  let owner = window;
  for (let i = 0; i < parts.length - 1; i++) {
    if (!(parts[i] in owner) || owner[parts[i]] == null) owner[parts[i]] = {};
    owner = owner[parts[i]];
  }
  try {
    Object.defineProperty(owner, parts[parts.length - 1], {
      configurable: true,
      get() { return cValue; },
      set() {}
    });
  } catch (_) {}
})();"#,
        ),
        // 5. no-setTimeout-if (nostif / AdGuard prevent-setTimeout)
        scriptlet_resource(
            "no-setTimeout-if.js",
            &["nostif.js", "prevent-setTimeout.js"],
            r#"(() => {
  'use strict';
  let needle = '{{1}}';
  if (needle === '{{1}}') needle = '';
  const delayArg = '{{2}}';
  const orig = window.setTimeout;
  window.setTimeout = new Proxy(orig, {
    apply(target, thisArg, args) {
      const fnStr = typeof args[0] === 'function' ? String(args[0]) : String(args[0] ?? '');
      const delay = Number(args[1] ?? 0);
      const matchNeedle = !needle || fnStr.includes(needle);
      const matchDelay = delayArg === '{{2}}' || !delayArg || delay === Number(delayArg);
      if (matchNeedle && matchDelay) return 0;
      return Reflect.apply(target, thisArg, args);
    }
  });
})();"#,
        ),
        // 6. no-setInterval-if (nosiif / AdGuard prevent-setInterval)
        scriptlet_resource(
            "no-setInterval-if.js",
            &["nosiif.js", "prevent-setInterval.js"],
            r#"(() => {
  'use strict';
  let needle = '{{1}}';
  if (needle === '{{1}}') needle = '';
  const orig = window.setInterval;
  window.setInterval = new Proxy(orig, {
    apply(target, thisArg, args) {
      const fnStr = typeof args[0] === 'function' ? String(args[0]) : String(args[0] ?? '');
      if (!needle || fnStr.includes(needle)) return 0;
      return Reflect.apply(target, thisArg, args);
    }
  });
})();"#,
        ),
        // 7. addEventListener-defuser (aeld / AdGuard prevent-addEventListener): blocks click-hijack popunders
        scriptlet_resource(
            "addEventListener-defuser.js",
            &["aeld.js", "prevent-addEventListener.js"],
            r#"(() => {
  'use strict';
  let evNeedle = '{{1}}';
  let fnNeedle = '{{2}}';
  if (evNeedle === '{{1}}') evNeedle = '';
  if (fnNeedle === '{{2}}') fnNeedle = '';
  const orig = EventTarget.prototype.addEventListener;
  EventTarget.prototype.addEventListener = function(type, listener, options) {
    try {
      const tStr = String(type || '');
      const lStr = typeof listener === 'function' ? String(listener) : '';
      if ((!evNeedle || tStr.includes(evNeedle)) && (!fnNeedle || lStr.includes(fnNeedle))) {
        return;
      }
    } catch (_) {}
    return orig.call(this, type, listener, options);
  };
})();"#,
        ),
        // 8. abort-current-script (acs)
        scriptlet_resource(
            "abort-current-script.js",
            &["acs.js", "abort-current-inline-script.js"],
            r#"(() => {
  'use strict';
  const prop = '{{1}}';
  const search = '{{2}}';
  if (!prop || prop === '{{1}}') return;
  const magic = String.fromCharCode(Date.now() % 26 + 97) + Math.random().toString(36).slice(2);
  const parts = prop.split('.');
  let owner = window;
  for (let i = 0; i < parts.length - 1; i++) {
    owner = owner && owner[parts[i]];
    if (!owner) return;
  }
  const key = parts[parts.length - 1];
  const desc = Object.getOwnPropertyDescriptor(owner, key);
  let val = desc && 'value' in desc ? desc.value : owner[key];
  try {
    Object.defineProperty(owner, key, {
      configurable: true,
      get() {
        const cs = document.currentScript;
        if (cs && (!search || search === '{{2}}' || (cs.textContent || '').includes(search))) {
          throw new ReferenceError(magic);
        }
        return val;
      },
      set(v) { val = v; }
    });
  } catch (_) {}
})();"#,
        ),
        // 9. json-prune: strips ad/playerAd keys from JSON.parse / Response.prototype.json
        scriptlet_resource(
            "json-prune.js",
            &["json-prune.js"],
            r#"(() => {
  'use strict';
  const rawProps = '{{1}}';
  if (!rawProps || rawProps === '{{1}}') return;
  const rawRequired = '{{2}}';
  const paths = rawProps.split(/\s+/).filter(Boolean).map((p) => p.split('.'));
  const requiredPaths = (rawRequired && rawRequired !== '{{2}}')
    ? rawRequired.split(/\s+/).filter(Boolean).map((p) => p.split('.'))
    : [];
  const hasPath = (root, parts) => {
    let cur = root;
    for (const part of parts) {
      if (!cur || typeof cur !== 'object' || !(part in cur)) return false;
      cur = cur[part];
    }
    return true;
  };
  const prune = (root) => {
    if (!root || typeof root !== 'object') return root;
    for (const req of requiredPaths) {
      if (!hasPath(root, req)) return root;
    }
    for (const parts of paths) {
      let cur = root;
      for (let i = 0; i < parts.length - 1; i++) {
        if (!cur || typeof cur !== 'object') { cur = null; break; }
        cur = cur[parts[i]];
      }
      if (cur && typeof cur === 'object') {
        delete cur[parts[parts.length - 1]];
      }
    }
    return root;
  };
  const origParse = JSON.parse;
  JSON.parse = function(...args) { return prune(origParse.apply(this, args)); };
  const origJson = Response.prototype.json;
  Response.prototype.json = function(...args) { return origJson.apply(this, args).then(prune); };
})();"#,
        ),
        // 10. no-fetch-if (nofif): neuters ad/anti-adblock fetch() calls with empty 200 OK
        scriptlet_resource(
            "no-fetch-if.js",
            &["nofif.js", "prevent-fetch.js"],
            r#"(() => {
  'use strict';
  let needle = '{{1}}';
  if (!needle || needle === '{{1}}') return;
  if (needle.startsWith('url:')) needle = needle.slice(4);
  if (!needle) return;
  let re = null;
  if (needle.length >= 2 && needle.startsWith('/') && needle.endsWith('/')) {
    try { re = new RegExp(needle.slice(1, -1)); } catch (_) { return; }
  }
  const orig = window.fetch;
  if (!orig) return;
  window.fetch = new Proxy(orig, {
    apply(target, thisArg, args) {
      try {
        const url = typeof args[0] === 'string' ? args[0] : (args[0] && args[0].url) || '';
        const matched = re ? re.test(url) : url.includes(needle);
        if (matched) {
          return Promise.resolve(new Response('', { status: 200, statusText: 'OK' }));
        }
      } catch (_) {}
      return Reflect.apply(target, thisArg, args);
    }
  });
})();"#,
        ),
        // 11. no-xhr-if (noxif): neuters ad/anti-adblock XMLHttpRequest calls
        scriptlet_resource(
            "no-xhr-if.js",
            &["noxif.js", "prevent-xhr.js"],
            r#"(() => {
  'use strict';
  let needle = '{{1}}';
  if (!needle || needle === '{{1}}') return;
  if (needle.startsWith('url:')) needle = needle.slice(4);
  if (!needle) return;
  let re = null;
  if (needle.length >= 2 && needle.startsWith('/') && needle.endsWith('/')) {
    try { re = new RegExp(needle.slice(1, -1)); } catch (_) { return; }
  }
  const origOpen = XMLHttpRequest.prototype.open;
  const origSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function(method, url, ...rest) {
    const s = String(url || '');
    this.__aronaBlockXhr = re ? re.test(s) : s.includes(needle);
    return origOpen.call(this, method, url, ...rest);
  };
  XMLHttpRequest.prototype.send = function(...args) {
    if (this.__aronaBlockXhr) {
      Object.defineProperty(this, 'readyState', { value: 4 });
      Object.defineProperty(this, 'status', { value: 200 });
      Object.defineProperty(this, 'responseText', { value: '' });
      setTimeout(() => { this.dispatchEvent(new Event('load')); }, 0);
      return;
    }
    return origSend.apply(this, args);
  };
})();"#,
        ),
        // 12. remove-attr (ra) & remove-class (rc): removes anti-adblock / scroll-lock traps
        scriptlet_resource(
            "remove-attr.js",
            &["ra.js"],
            r#"(() => {
  'use strict';
  const attrs = '{{1}}';
  const sel = '{{2}}';
  if (!attrs || attrs === '{{1}}') return;
  const list = attrs.split('|').filter(Boolean);
  const query = sel && sel !== '{{2}}' ? sel : list.map((a) => '[' + a + ']').join(',');
  let scheduled = false;
  const run = () => {
    scheduled = false;
    try {
      document.querySelectorAll(query).forEach((el) => list.forEach((a) => el.removeAttribute(a)));
    } catch (_) {}
  };
  const kick = () => {
    if (!scheduled) { scheduled = true; setTimeout(run, 60); }
  };
  run();
  new MutationObserver(kick).observe(document.documentElement || document, { childList: true, subtree: true, attributes: true });
})();"#,
        ),
        scriptlet_resource(
            "remove-class.js",
            &["rc.js"],
            r#"(() => {
  'use strict';
  const classes = '{{1}}';
  const sel = '{{2}}';
  if (!classes || classes === '{{1}}') return;
  const list = classes.split('|').filter(Boolean);
  const query = sel && sel !== '{{2}}' ? sel : list.map((c) => '.' + CSS.escape(c)).join(',');
  let scheduled = false;
  const run = () => {
    scheduled = false;
    try {
      document.querySelectorAll(query).forEach((el) => list.forEach((c) => el.classList.remove(c)));
    } catch (_) {}
  };
  const kick = () => {
    if (!scheduled) { scheduled = true; setTimeout(run, 60); }
  };
  run();
  new MutationObserver(kick).observe(document.documentElement || document, { childList: true, subtree: true, attributes: true });
})();"#,
        ),
        // 13. noeval-if & window-close-if & disable-newtab-links
        scriptlet_resource(
            "noeval-if.js",
            &["prevent-eval-if.js"],
            r#"(() => {
  'use strict';
  let needle = '{{1}}';
  if (needle === '{{1}}') needle = '';
  const orig = window.eval;
  window.eval = new Proxy(orig, {
    apply(target, thisArg, args) {
      const code = String(args[0] ?? '');
      if (!needle || code.includes(needle)) return undefined;
      return Reflect.apply(target, thisArg, args);
    }
  });
})();"#,
        ),
        scriptlet_resource(
            "window-close-if.js",
            &["close-window-if.js"],
            r#"(() => {
  'use strict';
  let needle = '{{1}}';
  if (needle === '{{1}}') needle = '';
  if (!needle || location.href.includes(needle)) { try { window.close(); } catch (_) {} }
})();"#,
        ),
        scriptlet_resource(
            "disable-newtab-links.js",
            &["disable-newtab-links"],
            r#"(() => {
  'use strict';
  document.addEventListener('click', (e) => {
    const a = e.target && e.target.closest ? e.target.closest('a[target="_blank"]') : null;
    if (a) a.removeAttribute('target');
  }, true);
})();"#,
        ),
        // 13b. High-frequency uBO Filters / Quick Fixes scriptlets
        scriptlet_resource(
            "trusted-set-constant.js",
            &["trusted-set.js", "trusted-set"],
            r#"(() => {
  'use strict';
  const chain = '{{1}}';
  const raw = '{{2}}';
  if (!chain || chain === '{{1}}') return;
  let val = raw;
  if (raw === 'true') val = true;
  else if (raw === 'false') val = false;
  else if (raw === 'null') val = null;
  else if (raw === 'undefined') val = undefined;
  else if (raw === 'emptyObj') val = {};
  else if (raw === 'emptyArr') val = [];
  else if (raw === 'noopFunc') val = () => {};
  else if (raw === 'trueFunc') val = () => true;
  else if (raw === 'falseFunc') val = () => false;
  else if (/^-?\d+(\.\d+)?$/.test(raw)) val = Number(raw);
  const parts = chain.split('.');
  let owner = window;
  for (let i = 0; i < parts.length - 1; i++) {
    const p = parts[i];
    if (owner[p] == null || typeof owner[p] !== 'object') owner[p] = {};
    owner = owner[p];
  }
  try {
    Object.defineProperty(owner, parts[parts.length - 1], {
      get: () => val,
      set: () => {},
      configurable: true
    });
  } catch (_) {}
})();"#,
        ),
        scriptlet_resource(
            "cookie-remover.js",
            &["remove-cookie.js", "cookie-remover"],
            r#"(() => {
  'use strict';
  const needle = '{{1}}';
  if (!needle || needle === '{{1}}') return;
  let re;
  try {
    re = needle.startsWith('/') && needle.lastIndexOf('/') > 0
      ? new RegExp(needle.slice(1, needle.lastIndexOf('/')), needle.slice(needle.lastIndexOf('/') + 1))
      : new RegExp(needle.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
  } catch (_) { return; }
  const clean = () => {
    for (const part of document.cookie.split(';')) {
      const name = part.split('=')[0].trim();
      if (name && re.test(name)) {
        document.cookie = name + '=; Max-Age=0; path=/';
        document.cookie = name + '=; Max-Age=0; path=/; domain=' + location.hostname;
      }
    }
  };
  clean();
  window.addEventListener('beforeunload', clean);
})();"#,
        ),
        scriptlet_resource(
            "set-local-storage-item.js",
            &["set-session-storage-item.js", "set-local-storage-item"],
            r#"(() => {
  'use strict';
  const key = '{{1}}';
  const val = '{{2}}';
  if (!key || key === '{{1}}') return;
  try {
    if (val === '$remove$') {
      localStorage.removeItem(key);
      sessionStorage.removeItem(key);
    } else if (val !== '{{2}}') {
      localStorage.setItem(key, val);
    }
  } catch (_) {}
})();"#,
        ),
        scriptlet_resource(
            "href-sanitizer.js",
            &["href-sanitizer"],
            r#"(() => {
  'use strict';
  const sel = '{{1}}';
  const attr = '{{2}}';
  if (!sel || sel === '{{1}}') return;
  const run = () => {
    try {
      document.querySelectorAll(sel).forEach((el) => {
        if (!el.href) return;
        if (attr && attr !== '{{2}}' && attr.startsWith('?')) {
          const u = new URL(el.href, location.href);
          const inner = u.searchParams.get(attr.slice(1));
          if (inner && /^https?:\/\//i.test(inner)) el.href = inner;
        }
      });
    } catch (_) {}
  };
  let scheduled = false;
  const kick = () => {
    if (!scheduled) { scheduled = true; setTimeout(() => { scheduled = false; run(); }, 100); }
  };
  run();
  new MutationObserver(kick).observe(document.documentElement || document, { childList: true, subtree: true });
})();"#,
        ),
        scriptlet_resource(
            "window.name-defuser.js",
            &["window.name-defuser"],
            r#"(() => { 'use strict'; if (window === window.top) window.name = ''; })();"#,
        ),
        scriptlet_resource(
            "overlay-buster.js",
            &["overlay-buster"],
            r#"(() => {
  'use strict';
  if (window !== window.top) return;
  const bust = () => {
    try {
      const style = document.documentElement && document.documentElement.style;
      if (style && style.overflow === 'hidden') style.overflow = '';
      if (document.body && document.body.style.overflow === 'hidden') document.body.style.overflow = '';
    } catch (_) {}
  };
  bust();
  document.addEventListener('DOMContentLoaded', bust, { once: true });
})();"#,
        ),
        // 14. Standard uBO / Brave redirect resources (`$redirect=`)
        mime_resource("noop.js", &["noopjs"], MimeType::ApplicationJavascript, b"(() => {})();"),
        mime_resource("noop.css", &["noopcss"], MimeType::TextCss, b""),
        mime_resource("noop.txt", &["nooptext", "empty"], MimeType::TextPlain, b""),
        mime_resource("noop.html", &["noopframe"], MimeType::TextHtml, b"<!doctype html><html><body></body></html>"),
        mime_resource(
            "googlesyndication_adsbygoogle.js",
            &["googlesyndication.com/adsbygoogle.js", "adsbygoogle.js"],
            MimeType::ApplicationJavascript,
            b"(() => { window.adsbygoogle = window.adsbygoogle || []; window.adsbygoogle.loaded = true; window.adsbygoogle.push = () => {}; })();",
        ),
        mime_resource(
            "googletagmanager_gtm.js",
            &["googletagmanager.com/gtm.js", "gtm.js"],
            MimeType::ApplicationJavascript,
            b"(() => { const dl = window.dataLayer; if (Array.isArray(dl)) { dl.forEach((e) => { if (e && typeof e.eventCallback === 'function') setTimeout(e.eventCallback, 1); }); dl.push = (e) => { if (e && typeof e.eventCallback === 'function') setTimeout(e.eventCallback, 1); return 0; }; } })();",
        ),
        mime_resource(
            "google-analytics_analytics.js",
            &["google-analytics.com/analytics.js", "analytics.js"],
            MimeType::ApplicationJavascript,
            b"(() => { const ga = function() { const a = arguments[arguments.length - 1]; if (typeof a === 'function') a(); }; ga.q = []; ga.l = Date.now(); window.ga = ga; })();",
        ),
        mime_resource(
            "popads.net.js",
            &["popads-dummy.js"],
            MimeType::ApplicationJavascript,
            b"(() => { Object.defineProperty(window, 'PopAds', { value: {}, writable: false }); })();",
        ),
        mime_resource(
            "1x1.gif",
            &["1x1-transparent.gif", "2x2.png", "3x2.png", "32x32.png"],
            MimeType::ImageGif,
            b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\xff\xff\x00\x00\x00!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;",
        ),
        ]
    })
}

/// Compiled Brave Shields adblocker & tracker shield.
pub struct AdblockEngine {
    enabled: bool,
    block_popups: bool,
    cosmetic_filtering: bool,
    source_key: u64,
    engine: BraveEngine,
    /// Companion Brave engine for `$popup` rules (since `adblock-rust` 0.13 skips the `popup` option).
    popup_engine: BraveEngine,
    allowlisted_hosts: HashSet<String>,
    blocked_count: AtomicU64,
}

/// Translates AdGuard `doms#%#//scriptlet('name', 'arg1', ...)` to uBlock `doms##+js(name, arg1, ...)`.
fn translate_adguard_scriptlet(line: &str) -> Option<String> {
    let (doms, rest) = line.split_once("#%#//scriptlet(")?;
    let inner = rest.strip_suffix(')')?.trim();
    let mut args: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut esc = false;
    for ch in inner.chars() {
        if esc {
            cur.push(ch);
            esc = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                esc = true;
            } else if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == ',' {
            args.push(cur.trim().to_owned());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() {
        args.push(cur.trim().to_owned());
    }
    if args.is_empty() {
        return None;
    }
    Some(format!("{doms}##+js({})", args.join(", ")))
}

/// Normalizes a filter list: converts `0.0.0.0 host` / `127.0.0.1 host` hosts-file lines to `||host^`,
/// translates AdGuard `#%#//scriptlet(...)` to uBlock `##+js(...)`, extracts `$popup` rules into
/// `popup_rules`, and collects `@@||host^$document` allowlisted hosts.
fn preprocess_filter_lines<'a>(
    lines: impl IntoIterator<Item = &'a str>,
    capacity_hint: usize,
    popup_rules: &mut Vec<String>,
    allowlisted_hosts: &mut HashSet<String>,
) -> String {
    let mut out = String::with_capacity(capacity_hint);
    for raw in lines {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('!') || line.starts_with('[') {
            continue;
        }
        if let Some(translated) = translate_adguard_scriptlet(line) {
            out.push_str(&translated);
            out.push('\n');
            continue;
        }
        // `@@||host^$document` / `$doc`: allowlist the whole site in O(1)
        if let Some(rest) = line.strip_prefix("@@||")
            && let Some((host_pat, opts)) = rest.rsplit_once('$')
            // Only an unconditional exception: `$document,domain=x.com` / `$badfilter` stay scoped.
            && matches!(opts.trim().to_ascii_lowercase().as_str(), "document" | "doc")
        {
            let raw_host = host_pat.trim_end_matches('^');
            // ponytail: no public-suffix check, so `@@||co.uk^$document` is still accepted.
            if !raw_host.contains(['/', '*']) && raw_host.contains('.') {
                let h = normalize_host(raw_host);
                if !h.is_empty() {
                    allowlisted_hosts.insert(h);
                }
            }
        }
        // Hosts-file lines: `0.0.0.0 bad.host` / `127.0.0.1 bad.host`
        if let Some(rest) = line
            .strip_prefix("0.0.0.0 ")
            .or_else(|| line.strip_prefix("127.0.0.1 "))
        {
            if let Some(host) = rest.split_whitespace().next() {
                let h = host.to_ascii_lowercase();
                if h != "localhost" && h != "0.0.0.0" && h.contains('.') {
                    out.push_str("||");
                    out.push_str(&h);
                    out.push_str("^\n");
                }
            }
            continue;
        }
        // Extract `$popup` rules into the companion popup engine
        if !line.contains("##")
            && !line.contains("#@#")
            && let Some(dollar) = line.rfind('$')
        {
            let opts_str = &line[dollar + 1..];
            let has_popup = (opts_str.contains("popup")
                || opts_str.contains("popunder")
                || opts_str.bytes().any(|b| b.is_ascii_uppercase()))
                && opts_str.split(',').map(str::trim).any(|o| {
                    o.eq_ignore_ascii_case("popup") || o.eq_ignore_ascii_case("popunder")
                });
            if has_popup {
                let mut rule = String::with_capacity(line.len());
                rule.push_str(&line[..dollar]);
                let mut wrote_opt = false;
                for opt in opts_str.split(',').map(str::trim) {
                    if opt.eq_ignore_ascii_case("popup") || opt.eq_ignore_ascii_case("popunder") {
                        continue;
                    }
                    rule.push(if wrote_opt { ',' } else { '$' });
                    rule.push_str(opt);
                    wrote_opt = true;
                }
                popup_rules.push(rule);
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

impl std::fmt::Debug for AdblockEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdblockEngine")
            .field("enabled", &self.enabled)
            .field("source_key", &self.source_key)
            .field("allowlisted_hosts", &self.allowlisted_hosts.len())
            .field("blocked_count", &self.blocked_count.load(Ordering::Relaxed))
            .finish()
    }
}

impl AdblockEngine {
    pub fn new(enabled: bool, custom_rules: &[String], allowlist: &[String]) -> Self {
        Self::with_lists(enabled, custom_rules, allowlist, &[])
    }

    pub fn with_lists(
        enabled: bool,
        custom_rules: &[String],
        allowlist: &[String],
        filter_lists: &[String],
    ) -> Self {
        Self::with_lists_debug(enabled, custom_rules, allowlist, filter_lists, false)
    }

    pub fn with_lists_debug(
        enabled: bool,
        custom_rules: &[String],
        allowlist: &[String],
        filter_lists: &[String],
        debug_rules: bool,
    ) -> Self {
        // Keep raw rule strings out of RAM unless the Request Logger is open.
        let mut filter_set = FilterSet::new(debug_rules);
        let mut popup_set = FilterSet::new(debug_rules);
        let mut popup_rules: Vec<String> = Vec::new();
        let mut allowlisted_hosts: HashSet<String> = HashSet::new();
        let opts = ParseOptions::default();

        // 1. Built-in curated ad/tracker/popunder domains + conservative cosmetic selectors
        let builtin_text: String = DEFAULT_BLOCK_DOMAINS
            .iter()
            .map(|d| format!("||{d}^"))
            .chain(DEFAULT_COSMETIC_SELECTORS.iter().map(|s| format!("##{s}")))
            .collect::<Vec<_>>()
            .join("\n");
        filter_set.add_filter_list(builtin_text, opts);

        // 2. Subscribed filter lists (uBlock Origin, AdGuard, EasyList, EasyPrivacy, etc.)
        for list_text in filter_lists {
            let cleaned = preprocess_filter_lines(
                list_text.lines(),
                list_text.len(),
                &mut popup_rules,
                &mut allowlisted_hosts,
            );
            filter_set.add_filter_list(cleaned, opts);
        }

        // 3. User custom rules
        let custom_clean: Vec<&str> = custom_rules
            .iter()
            .map(|r| r.trim())
            .filter(|r| !r.is_empty() && !r.starts_with('!'))
            .collect();
        if !custom_clean.is_empty() {
            // Bare hostnames like `ads.example.com` are normalized to `||ads.example.com^`
            let normalized: Vec<String> = custom_clean
                .into_iter()
                .map(|r| {
                    if !r.contains("##")
                        && !r.contains("#@#")
                        && !r.contains("#?#")
                        && !r.starts_with("@@")
                        && !r.starts_with("||")
                        && !r.starts_with('|')
                        && !r.starts_with('/')
                        && !r.contains('/')
                        && !r.contains('*')
                        && !r.contains('$')
                        && !r.contains(' ')
                    {
                        format!("||{}^", normalize_host(r))
                    } else {
                        r.to_owned()
                    }
                })
                .collect();
            // Brave only reports an exception once a block rule matched, and `$popup` rules live
            // in the companion popup engine, so user `@@` rules must be added there too.
            popup_rules.extend(
                normalized
                    .iter()
                    .filter(|r| r.starts_with("@@") && !r.contains('$'))
                    .cloned(),
            );
            let custom_hint: usize = normalized.iter().map(|r| r.len() + 1).sum();
            let cleaned = preprocess_filter_lines(
                normalized.iter().map(String::as_str),
                custom_hint,
                &mut popup_rules,
                &mut allowlisted_hosts,
            );
            let user_opts = ParseOptions { permissions: TRUSTED_PERMISSION, ..opts };
            filter_set.add_filter_list(cleaned, user_opts);
        }

        // 4. Site allowlist (both fast host-set check and Brave `@@||host^$document`)
        let mut allow_rules: Vec<String> = Vec::new();
        for host in allowlist {
            let norm = normalize_host(host);
            if !norm.is_empty() {
                allow_rules.push(format!("@@||{norm}^$document"));
                allowlisted_hosts.insert(norm);
            }
        }
        if !allow_rules.is_empty() {
            let allow_text = allow_rules.join("\n");
            filter_set.add_filter_list(allow_text.clone(), opts);
            popup_set.add_filter_list(allow_text, opts);
        }
        if !popup_rules.is_empty() {
            popup_set.add_filter_list(popup_rules.join("\n"), opts);
        }

        let mut engine = BraveEngine::new_with_filter_set(filter_set);
        engine.use_resources(builtin_resources().iter().cloned());
        let popup_engine = BraveEngine::new_with_filter_set(popup_set);

        Self {
            enabled,
            block_popups: true,
            cosmetic_filtering: true,
            source_key: 0,
            engine,
            popup_engine,
            allowlisted_hosts,
            blocked_count: AtomicU64::new(0),
        }
    }

    pub fn set_options(&mut self, block_popups: bool, cosmetic_filtering: bool) {
        self.block_popups = block_popups;
        self.cosmetic_filtering = cosmetic_filtering;
    }

    pub fn with_source_key(mut self, key: u64) -> Self {
        self.source_key = key;
        self
    }

    pub fn source_key(&self) -> u64 {
        self.source_key
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn blocked_count(&self) -> u64 {
        self.blocked_count.load(Ordering::Relaxed)
    }

    pub fn total_blocked(&self) -> u64 {
        self.blocked_count()
    }

    pub fn is_host_allowlisted(&self, host: &str) -> bool {
        let norm = normalize_host(host);
        !norm.is_empty() && host_matches_set(&norm, &self.allowlisted_hosts)
    }

    /// Evaluates whether a network request should be blocked.
    /// Never blocks non-HTTP(S) schemes, same-host navigations, or allowlisted pages.
    pub fn should_block(&self, request_url: &str, page_host: &str) -> bool {
        self.should_block_kind(request_url, page_host, RequestKind::Unknown)
    }

    /// [`Self::should_block`] with the browser-reported request type.
    pub fn should_block_kind(&self, request_url: &str, page_host: &str, kind: RequestKind) -> bool {
        matches!(
            self.check_network_decision(request_url, page_host, kind),
            NetworkDecision::Block | NetworkDecision::Redirect(_)
        )
    }

    /// Full uBlock Origin / Brave network evaluation returning `Allow`, `Block`,
    /// `Redirect(data_uri)` (`$redirect=`), or `RewriteUrl(url)` (`$removeparam=`).
    ///
    /// Fast non-logging path that skips building/cloning `matched_rule`.
    pub fn check_network_decision(
        &self,
        url: &str,
        page_host: &str,
        kind: RequestKind,
    ) -> NetworkDecision {
        self.evaluate_network_decision(url, page_host, kind, false)
            .decision
    }

    /// Detailed variant of [`Self::check_network_decision`] that also returns the matched
    /// filter rule string for the uBO Request Logger.
    pub fn check_network_decision_detailed(
        &self,
        request_url: &str,
        page_host: &str,
        kind: RequestKind,
    ) -> NetworkOutcome {
        self.evaluate_network_decision(request_url, page_host, kind, true)
    }

    fn evaluate_network_decision(
        &self,
        request_url: &str,
        page_host: &str,
        kind: RequestKind,
        include_matched_rule: bool,
    ) -> NetworkOutcome {
        let allow = |matched_rule| NetworkOutcome {
            decision: NetworkDecision::Allow,
            matched_rule,
        };
        if !self.enabled {
            return allow(None);
        }
        let trimmed = request_url.trim();
        if !crate::url_util::is_web_url(trimmed) {
            return allow(None);
        }

        let norm_page = normalize_host(page_host);
        if !norm_page.is_empty() && host_matches_set(&norm_page, &self.allowlisted_hosts) {
            return allow(
                include_matched_rule.then(|| format!("@@||{norm_page}^$document")),
            );
        }

        let Some(req_host) = extract_host(trimmed) else {
            return allow(None);
        };
        let norm_req = normalize_host(&req_host);

        // Never block loopback dev servers (first-party ad/popunder rules like
        // `||site.com/api/_/popunder?$popup` must still be evaluated).
        if norm_req == "localhost" || norm_req == "127.0.0.1" {
            return allow(None);
        }

        let source_url = if norm_page.is_empty() {
            String::new()
        } else {
            format!("https://{norm_page}/")
        };

        let req_type = match kind {
            RequestKind::Unknown => infer_request_type(trimmed),
            RequestKind::Document => "document",
            RequestKind::Script => "script",
            RequestKind::Image => "image",
            RequestKind::Stylesheet => "stylesheet",
            RequestKind::Xhr => "xmlhttprequest",
            RequestKind::Media => "media",
            RequestKind::Subdocument => "subdocument",
            RequestKind::Popup => "popup",
            RequestKind::Other => "other",
        };

        let Ok(req) = BraveRequest::new(trimmed, &source_url, req_type, "get") else {
            return allow(None);
        };
        let result = self.engine.check_network_request(&req);
        if result.should_block() {
            self.blocked_count.fetch_add(1, Ordering::Relaxed);
            let matched_rule = if include_matched_rule {
                result.filter.and_then(|f| f.raw_line)
            } else {
                None
            };
            if let Some(data_uri) = result.redirect {
                return NetworkOutcome {
                    decision: NetworkDecision::Redirect(data_uri),
                    matched_rule,
                };
            }
            return NetworkOutcome {
                decision: NetworkDecision::Block,
                matched_rule,
            };
        }
        if kind == RequestKind::Popup && self.block_popups && result.exception.is_none() {
            let pop_res = self.popup_engine.check_network_request(&req);
            if pop_res.should_block() {
                self.blocked_count.fetch_add(1, Ordering::Relaxed);
                return NetworkOutcome {
                    decision: NetworkDecision::Block,
                    matched_rule: if include_matched_rule {
                        pop_res.filter.and_then(|f| f.raw_line)
                    } else {
                        None
                    },
                };
            }
        }
        if let Some(rewritten) = result.rewritten_url
            && rewritten != trimmed
        {
            return NetworkOutcome {
                decision: NetworkDecision::RewriteUrl(rewritten),
                matched_rule: if include_matched_rule {
                    result.filter.and_then(|f| f.raw_line)
                } else {
                    None
                },
            };
        }
        allow(if include_matched_rule {
            result.exception.and_then(|f| f.raw_line)
        } else {
            None
        })
    }

    /// Returns merged `$csp=` directives from uBlock/AdGuard/Brave filter lists for `url`.
    pub fn csp_directives_for_url(&self, url: &str, is_subdocument: bool) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let trimmed = url.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            return None;
        }
        if let Some(host) = extract_host(&lower)
            && self.is_host_allowlisted(&host)
        {
            return None;
        }
        let req_type = if is_subdocument { "subdocument" } else { "document" };
        let req = BraveRequest::new(trimmed, trimmed, req_type, "get").ok()?;
        self.engine.get_csp_directives(&req)
    }

    /// Returns true if `url` is a recognized OAuth, SSO, or payment checkout popup URL.
    pub fn is_trusted_oauth_or_checkout_url(url: &str) -> bool {
        let lower = url.trim().to_ascii_lowercase();
        Self::is_trusted_popup_host(&lower) || Self::has_oauth_path(&lower)
    }

    fn is_trusted_popup_host(lower: &str) -> bool {
        extract_host(lower).is_some_and(|host| {
            let norm = normalize_host(&host);
            TRUSTED_POPUP_HOSTS
                .iter()
                .any(|&h| norm == h || norm.ends_with(&format!(".{h}")))
        })
    }

    /// Path-only OAuth/SSO heuristic: a query or fragment like `?x=/sso` must not match.
    fn has_oauth_path(lower: &str) -> bool {
        let before_query = lower.split(['?', '#']).next().unwrap_or(lower);
        before_query.contains("/oauth")
            || before_query.contains("/sso")
            || before_query.contains("oauth2")
            || lower.contains("/authorize?")
    }

    /// Evaluates whether a popup / new-window navigation should be blocked using Brave's
    /// `$popup` network rules + popunder heuristics:
    /// - Script-initiated popups without a user gesture (`!has_user_gesture`)
    /// - Any target URL matching Brave `$popup` / ad/tracker rules or popunder URL signatures
    /// - Cross-site `NEW_POPUP` (`window.open(..., "width=...")`) windows that are not
    ///   recognized OAuth/SSO/checkout flows
    pub fn should_block_popup(
        &self,
        target_url: &str,
        page_host: &str,
        has_user_gesture: bool,
        is_popup_window: bool,
    ) -> bool {
        if !self.enabled || !self.block_popups || self.is_host_allowlisted(page_host) {
            return false;
        }

        let trimmed = target_url.trim();
        let lower = trimmed.to_ascii_lowercase();

        // Extension targets are not exempt: a web page must not open them as popups. Extension
        // pages opening their own pages are checked later in `is_web_openable_url`.
        if lower.starts_with("devtools://") {
            return false;
        }

        if trimmed.is_empty() || lower == "about:blank" {
            if !has_user_gesture {
                self.blocked_count.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            return false;
        }

        if Self::is_trusted_popup_host(&lower) {
            return false;
        }

        // A URL-shaped OAuth hint is attacker-controlled, so it only skips the
        // signature/cross-site heuristics below, never the gesture or `$popup` rules.
        if !has_user_gesture {
            self.blocked_count.fetch_add(1, Ordering::Relaxed);
            return true;
        }

        if self.should_block_kind(trimmed, page_host, RequestKind::Popup)
            || self.should_block_kind(trimmed, page_host, RequestKind::Document)
        {
            return true;
        }

        if Self::has_oauth_path(&lower) {
            return false;
        }

        if POPUP_URL_SIGNATURES.iter().any(|sig| lower.contains(sig)) {
            self.blocked_count.fetch_add(1, Ordering::Relaxed);
            return true;
        }

        if is_popup_window {
            let norm_page = normalize_host(page_host);
            if let Some(req_host) = extract_host(&lower) {
                let norm_req = normalize_host(&req_host);
                if norm_req != "localhost"
                    && norm_req != "127.0.0.1"
                    && !norm_page.is_empty()
                    && !same_site(&norm_req, &norm_page)
                {
                    self.blocked_count.fetch_add(1, Ordering::Relaxed);
                    return true;
                }
            }
        }

        false
    }

    /// Compiles cosmetic element-hiding CSS for `page_host` using Brave's cosmetic filter cache.
    pub fn cosmetic_css(&self, page_host: &str) -> String {
        if !self.enabled || !self.cosmetic_filtering {
            return String::new();
        }
        let norm = normalize_host(page_host);
        if norm.is_empty() || host_matches_set(&norm, &self.allowlisted_hosts) {
            return String::new();
        }
        let url = format!("https://{norm}/");
        self.cosmetic_and_scriptlets_for_url(&url).0
    }

    /// Returns Brave's `##+js(...)` scriptlet JS to inject at `document_start` for `url`.
    pub fn scriptlets_for_url(&self, url: &str) -> String {
        if !self.enabled {
            return String::new();
        }
        if let Some(host) = extract_host(url)
            && self.is_host_allowlisted(&host)
        {
            return String::new();
        }
        self.cosmetic_and_scriptlets_for_url(url).1
    }

    /// Returns `(cosmetic_css, scriptlet_js)` from Brave's `url_cosmetic_resources(url)`
    /// without unconditional generic class/id CSS megasheets.
    pub fn cosmetic_and_scriptlets_for_url(&self, url: &str) -> (String, String) {
        let (css, script, _) = self.cosmetic_and_scriptlets_with_generichide_for_url(url);
        (css, script)
    }

    /// Returns `(cosmetic_css, scriptlet_js, generichide)` from a single Brave
    /// `url_cosmetic_resources(url)` lookup. `generichide` is `true` when generic
    /// cosmetic hiding should not run (disabled, non-web URL, allowlisted, or `$generichide`).
    pub fn cosmetic_and_scriptlets_with_generichide_for_url(
        &self,
        url: &str,
    ) -> (String, String, bool) {
        if !self.enabled {
            return (String::new(), String::new(), true);
        }
        let trimmed = url.trim();
        if !crate::url_util::is_web_url(trimmed) {
            return (String::new(), String::new(), true);
        }
        if let Some(host) = extract_host(trimmed)
            && self.is_host_allowlisted(&host)
        {
            return (String::new(), String::new(), true);
        }
        let res = self.engine.url_cosmetic_resources(trimmed);
        let generichide = !self.cosmetic_filtering || res.generichide;
        let css = if !self.cosmetic_filtering {
            String::new()
        } else {
            let mut selectors: Vec<&str> = res
                .hide_selectors
                .iter()
                .map(String::as_str)
                .filter(|s| is_plain_css_selector(s))
                .collect();
            // Attribute-based default selectors cannot be matched by `hidden_class_id_selectors`;
            // emit them at document_start (~180 B) unless `$generichide` or `#@#` exempts them.
            if !res.generichide {
                for &sel in DEFAULT_COSMETIC_SELECTORS {
                    if sel.contains('[') && !res.exceptions.contains(sel) {
                        selectors.push(sel);
                    }
                }
            }
            selectors.sort_unstable();
            selectors.dedup();
            format_hiding_css(&selectors)
        };
        let mut script = res.injected_script;
        if self.cosmetic_filtering && !res.procedural_actions.is_empty() {
            let proc_js = compile_procedural_cosmetics_js(&res.procedural_actions);
            if !proc_js.is_empty() {
                if !script.is_empty() {
                    script.push('\n');
                }
                script.push_str(&proc_js);
            }
        }
        (css, script, generichide)
    }

    /// Returns `true` iff cosmetic filtering is enabled, `url` is HTTP(S), its host is not
    /// allowlisted, and `$generichide` does not exempt `url`.
    pub fn should_run_generic_cosmetics(&self, url: &str) -> bool {
        if !self.enabled || !self.cosmetic_filtering {
            return false;
        }
        let trimmed = url.trim();
        if !crate::url_util::is_web_url(trimmed) {
            return false;
        }
        if let Some(host) = extract_host(trimmed)
            && self.is_host_allowlisted(&host)
        {
            return false;
        }
        !self.engine.url_cosmetic_resources(trimmed).generichide
    }

    /// Returns on-demand generic cosmetic hiding CSS for the given DOM `classes` and `ids` on
    /// `url`, honoring `$generichide` and hostname exceptions (`#@#` / `~domain##`).
    pub fn generic_cosmetic_css_for_classes_ids(
        &self,
        url: &str,
        classes: &[String],
        ids: &[String],
    ) -> String {
        if !self.enabled
            || !self.cosmetic_filtering
            || (classes.is_empty() && ids.is_empty())
        {
            return String::new();
        }
        let trimmed = url.trim();
        if !crate::url_util::is_web_url(trimmed) {
            return String::new();
        }
        if let Some(host) = extract_host(trimmed)
            && self.is_host_allowlisted(&host)
        {
            return String::new();
        }
        let res = self.engine.url_cosmetic_resources(trimmed);
        if res.generichide {
            return String::new();
        }
        let matched = self
            .engine
            .hidden_class_id_selectors(classes, ids, &res.exceptions);
        let mut refs: Vec<&str> = matched
            .iter()
            .map(String::as_str)
            .filter(|s| is_plain_css_selector(s))
            .collect();
        refs.sort_unstable();
        refs.dedup();
        format_hiding_css(&refs)
    }
}

/// Returns `true` if `sel` is a plain CSS selector suitable for a `<style>` sheet
/// (rejecting uBO HTML filters `^...`, scriptlets `+js(...)`, procedural/extended
/// pseudo-classes, and brace injection).
fn is_plain_css_selector(sel: &str) -> bool {
    let s = sel.trim();
    if s.is_empty()
        || s.starts_with('^')
        || s.starts_with("+js(")
        || s.contains('{')
        || s.contains('}')
    {
        return false;
    }
    const EXTENDED: &[&str] = &[
        ":-abp-",
        ":has-text(",
        ":upward(",
        ":style(",
        ":remove(",
        ":remove-attr(",
        ":remove-class(",
        ":matches-attr(",
        ":matches-css",
        ":matches-path(",
        ":matches-media(",
        ":matches-prop(",
        ":min-text-length(",
        ":xpath(",
        ":contains(",
        ":if(",
        ":if-not(",
        ":others(",
        ":watch-attr(",
        ":shadow(",
    ];
    !EXTENDED.iter().any(|tok| s.contains(tok))
}

/// Formats element-hiding selectors into forgiving CSS Selectors Level 4 `:is(...)` chunks
/// (128 per rule) so one invalid or browser-specific selector in a filter list can never
/// invalidate the rest of the stylesheet in Chromium.
fn format_hiding_css(selectors: &[&str]) -> String {
    if selectors.is_empty() {
        return String::new();
    }
    const DECL: &str = " { display: none !important; visibility: hidden !important; height: 0 !important; min-height: 0 !important; }";
    let mut plain: Vec<&str> = Vec::with_capacity(selectors.len());
    let mut pseudo_el: Vec<&str> = Vec::new();
    for &s in selectors {
        if s.contains("::") {
            pseudo_el.push(s);
        } else {
            plain.push(s);
        }
    }
    let mut out = String::new();
    for chunk in plain.chunks(128) {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(":is(");
        out.push_str(&chunk.join(", "));
        out.push(')');
        out.push_str(DECL);
    }
    for s in pseudo_el {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(s);
        out.push_str(DECL);
    }
    out
}

/// Compiles Brave / uBlock Origin JSON-encoded `procedural_actions` (`:has-text()`,
/// `:upward()`, `:style()`, `:remove()`, `:remove-attr()`, `:remove-class()`,
/// `:matches-attr()`, `:matches-path()`, `:min-text-length()`, `:xpath()`) into a
/// compact, throttled MutationObserver runtime.
fn compile_procedural_cosmetics_js(actions: &HashSet<String>) -> String {
    let mut items: Vec<String> = actions
        .iter()
        .filter_map(|raw| {
            let val = serde_json::from_str::<serde_json::Value>(raw).ok()?;
            serde_json::to_string(&val).ok()
        })
        .collect();
    if items.is_empty() {
        return String::new();
    }
    items.sort_unstable();
    let json_array = format!("[{}]", items.join(","));
    format!(
        r#"(() => {{
  'use strict';
  const rules = {json_array};
  if (!rules.length) return;
  const reCache = new Map();
  const toRe = (s) => {{
    if (typeof s !== 'string') return null;
    if (reCache.has(s)) return reCache.get(s);
    let re = null;
    if (s.startsWith('/') && s.lastIndexOf('/') > 0) {{
      const i = s.lastIndexOf('/');
      try {{ re = new RegExp(s.slice(1, i), s.slice(i + 1)); }} catch (_) {{}}
    }}
    reCache.set(s, re);
    return re;
  }};
  const testRe = (re, hay) => {{
    if (re.global || re.sticky) re.lastIndex = 0;
    return re.test(hay);
  }};
  const matchStr = (hay, needle) => {{
    const re = toRe(needle);
    return re ? testRe(re, hay) : hay.includes(needle);
  }};
  const applyOp = (els, op) => {{
    const t = op.type, a = op.arg || '';
    if (t === 'css-selector') {{
      const out = [];
      for (const el of els) {{
        try {{
          if (el === document) out.push(...document.querySelectorAll(a));
          else if (el.matches && el.matches(a)) out.push(el);
          else if (el.querySelectorAll) out.push(...el.querySelectorAll(a));
        }} catch (_) {{}}
      }}
      return out;
    }}
    if (t === 'has-text') {{
      const re = toRe(a);
      return re
        ? els.filter((el) => testRe(re, el.textContent || ''))
        : els.filter((el) => (el.textContent || '').includes(a));
    }}
    if (t === 'min-text-length') {{
      const n = parseInt(a, 10) || 0;
      return els.filter((el) => (el.textContent || '').trim().length >= n);
    }}
    if (t === 'matches-path') return matchStr(location.pathname + location.search, a) ? els : [];
    if (t === 'matches-attr') {{
      const eq = a.indexOf('=');
      const name = eq >= 0 ? a.slice(0, eq).replace(/^"|"$/g, '') : a.replace(/^"|"$/g, '');
      const val = eq >= 0 ? a.slice(eq + 1).replace(/^"|"$/g, '') : null;
      const re = val === null ? null : toRe(val);
      return els.filter((el) => el.hasAttribute && el.hasAttribute(name) && (val === null || (re ? testRe(re, el.getAttribute(name) || '') : (el.getAttribute(name) || '').includes(val))));
    }}
    if (t === 'upward') {{
      const n = /^\d+$/.test(a) ? parseInt(a, 10) : 0;
      const out = [];
      for (let el of els) {{
        if (n > 0) {{
          for (let i = 0; i < n && el; i++) el = el.parentElement;
          if (el) out.push(el);
        }} else if (el.closest) {{
          const c = el.closest(a);
          if (c) out.push(c);
        }}
      }}
      return out;
    }}
    if (t === 'xpath') {{
      const out = [];
      for (const el of els) {{
        try {{
          const snap = document.evaluate(a, el, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);
          for (let i = 0; i < snap.snapshotLength; i++) {{
            const node = snap.snapshotItem(i);
            if (node && node.nodeType === 1) out.push(node);
          }}
        }} catch (_) {{}}
      }}
      return out;
    }}
    return els;
  }};
  const applyAction = (el, act) => {{
    if (!act) {{ el.style.setProperty('display', 'none', 'important'); return; }}
    if (act.type === 'remove') {{ el.remove(); return; }}
    if (act.type === 'style' && act.arg) {{
      for (const decl of act.arg.split(';')) {{
        const i = decl.indexOf(':');
        if (i > 0) el.style.setProperty(decl.slice(0, i).trim(), decl.slice(i + 1).replace(/!important/gi, '').trim(), 'important');
      }}
    }} else if (act.type === 'remove-attr' && act.arg) {{
      el.removeAttribute(act.arg);
    }} else if (act.type === 'remove-class' && act.arg) {{
      el.classList.remove(act.arg);
    }}
  }};
  let scheduled = false;
  let pendingWhileHidden = false;
  const run = () => {{
    scheduled = false;
    if (!document.documentElement) return;
    for (const r of rules) {{
      if (!r || !Array.isArray(r.selector)) continue;
      try {{
        let els = [document];
        for (const op of r.selector) {{
          els = applyOp(els, op);
          if (!els.length) break;
        }}
        for (const el of els) {{
          if (el && el !== document) applyAction(el, r.action);
        }}
      }} catch (_) {{}}
    }}
  }};
  const kick = () => {{
    if (document.hidden) {{ pendingWhileHidden = true; return; }}
    if (!scheduled) {{
      scheduled = true;
      setTimeout(() => {{
        if (document.hidden) {{ scheduled = false; pendingWhileHidden = true; return; }}
        run();
      }}, 60);
    }}
  }};
  const start = () => {{
    run();
    if (document.documentElement) {{
      new MutationObserver(kick).observe(document.documentElement, {{ childList: true, subtree: true }});
      document.addEventListener('visibilitychange', () => {{
        if (!document.hidden && pendingWhileHidden) {{
          pendingWhileHidden = false;
          kick();
        }}
      }});
    }}
  }};
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, {{ once: true }});
  else start();
}})();"#
    )
}

fn normalize_host(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let trimmed = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(&trimmed);
    let trimmed = trimmed.split('/').next().unwrap_or(trimmed);
    let trimmed = trimmed.split(':').next().unwrap_or(trimmed);
    trimmed.strip_prefix("www.").unwrap_or(trimmed).to_owned()
}

/// Same matching as [`AdblockEngine::is_host_allowlisted`] (`www.` stripped, parent domains
/// cover subdomains) against a raw user allowlist.
pub fn host_in_allowlist(host: &str, allowlist: &[String]) -> bool {
    let norm = normalize_host(host);
    let set: HashSet<String> = allowlist.iter().map(|h| normalize_host(h)).collect();
    !norm.is_empty() && host_matches_set(&norm, &set)
}

fn host_matches_set(host: &str, set: &HashSet<String>) -> bool {
    let mut candidate = host;
    loop {
        if set.contains(candidate) {
            return true;
        }
        match candidate.find('.') {
            Some(dot) => candidate = &candidate[dot + 1..],
            None => return false,
        }
    }
}

/// Zero-allocation registrable-domain comparison (handles common two-label public suffixes).
fn same_site(a: &str, b: &str) -> bool {
    crate::url_util::registrable_domain(a) == crate::url_util::registrable_domain(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_known_trackers_and_respects_allowlist() {
        let engine = AdblockEngine::new(
            true,
            &[
                "custom-tracker.test".to_owned(),
                "@@allowed-ads.doubleclick.net".to_owned(),
                "##.annoying-banner".to_owned(),
            ],
            &["trusted.example".to_owned()],
        );

        assert!(engine.should_block("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js", "news.org"));
        assert!(engine.should_block("https://sub.custom-tracker.test/pixel.gif", "news.org"));
        assert!(!engine.should_block("https://allowed-ads.doubleclick.net/ok.js", "news.org"));
        assert!(!engine.should_block("https://doubleclick.net/ad.js", "trusted.example"));
        assert!(!engine.should_block("https://localhost:3000/app.js", "localhost"));

        assert!(!engine.cosmetic_css("news.org").contains(".annoying-banner"));
        let generic_css = engine.generic_cosmetic_css_for_classes_ids(
            "https://news.org/",
            &["annoying-banner".to_owned()],
            &[],
        );
        assert!(generic_css.contains(".annoying-banner"));
        assert!(engine.cosmetic_css("trusted.example").is_empty());
        assert!(
            engine
                .generic_cosmetic_css_for_classes_ids(
                    "https://trusted.example/",
                    &["annoying-banner".to_owned()],
                    &[],
                )
                .is_empty()
        );
        assert!(engine.blocked_count() >= 2);
    }

    #[test]
    fn host_suffix_matching() {
        let mut set = HashSet::new();
        set.insert("doubleclick.net".to_owned());
        assert!(host_matches_set("doubleclick.net", &set));
        assert!(host_matches_set("ad.g.doubleclick.net", &set));
        assert!(!host_matches_set("notdoubleclick.net", &set));
    }

    #[test]
    fn blocks_popup_ads_while_allowing_oauth_and_normal_links() {
        let engine = AdblockEngine::new(true, &[], &["allow.example".to_owned()]);

        // Scripted popups without user gesture are always blocked
        assert!(engine.should_block_popup("https://random-site.org/offer", "streaming.site", false, false));
        assert!(engine.should_block_popup("about:blank", "streaming.site", false, true));

        // Known popunder / ad networks are blocked even with a user gesture
        assert!(engine.should_block_popup("https://cdn.popcash.net/click", "streaming.site", true, false));
        assert!(engine.should_block_popup("https://www.effectivegatecpm.com/x", "streaming.site", true, false));
        assert!(engine.should_block_popup("https://promo.example/afu.php?zone=1", "streaming.site", true, false));

        // Cross-site NEW_POPUP windows (non-OAuth) are blocked even with a user gesture
        assert!(engine.should_block_popup("https://casino-promo.xyz/win", "streaming.site", true, true));

        // Legitimate flows stay allowed
        assert!(!engine.should_block_popup("https://accounts.google.com/o/oauth2/v2/auth", "reddit.com", true, true));
        assert!(!engine.should_block_popup("https://sub.streaming.site/player", "streaming.site", true, true));
        assert!(!engine.should_block_popup("https://github.com/rust-lang/rust", "news.ycombinator.com", true, false));
        assert!(!engine.should_block_popup("https://popcash.net/ad", "allow.example", true, true));
    }

    fn list_engine(list: &str) -> AdblockEngine {
        AdblockEngine::with_lists(true, &[], &[], &[list.to_owned()])
    }

    #[test]
    fn oauth_hint_is_path_only_and_extension_popups_are_not_exempt() {
        assert!(AdblockEngine::is_trusted_oauth_or_checkout_url("https://x.test/oauth/cb"));
        assert!(!AdblockEngine::is_trusted_oauth_or_checkout_url("https://ads.test/p?x=/sso"));
        assert!(!AdblockEngine::is_trusted_oauth_or_checkout_url("arona-ext://abc/popup.html"));
        let e = AdblockEngine::new(true, &[], &[]);
        assert!(e.should_block_popup("arona-ext://abc/popup.html", "news.org", false, true));
    }

    #[test]
    fn popup_exception_and_path_scoped_document_rules() {
        let popup = "||partner.example^$popup".to_owned();
        let blocked = AdblockEngine::new(true, std::slice::from_ref(&popup), &[]);
        assert!(blocked.should_block_kind("https://partner.example/deal", "news.org", RequestKind::Popup));
        let excepted = AdblockEngine::new(true, &[popup, "@@||partner.example^".to_owned()], &[]);
        assert!(!excepted.should_block_kind("https://partner.example/deal", "news.org", RequestKind::Popup));

        // A path-scoped `$document` exception must not allowlist the whole site.
        let e = list_engine("@@||shop.example/checkout$document\n@@||whole.example^$document\n");
        assert!(!e.is_host_allowlisted("shop.example"));
        assert!(e.is_host_allowlisted("whole.example"));
    }

    #[test]
    fn filter_list_domain_anchor_and_exceptions() {
        let e = list_engine(
            "! EasyList\n||ads.example.com^\n@@||good.ads.example.com^\n||track.net/pixel*.gif\n0.0.0.0 bad-host.test\n",
        );
        assert!(e.should_block("https://ads.example.com/a.js", "news.org"));
        assert!(e.should_block("https://sub.ads.example.com/a.js", "news.org"));
        assert!(!e.should_block("https://notads.example.com/a.js", "news.org"));
        assert!(!e.should_block("https://good.ads.example.com/a.js", "news.org"));
        assert!(e.should_block("https://track.net/pixel123.gif", "news.org"));
        assert!(!e.should_block("https://track.net/other.png", "news.org"));
        assert!(e.should_block("https://bad-host.test/x", "news.org"));
    }

    #[test]
    fn filter_list_options() {
        let e = list_engine(
            "||widgets.example^$third-party\n||img.example^$image\n||popup.example^$popup\n||only.example^$domain=a.com|~b.a.com\n",
        );
        assert!(e.should_block("https://widgets.example/w.js", "news.org"));
        assert!(!e.should_block("https://widgets.example/w.js", "sub.widgets.example"));
        assert!(e.should_block("https://img.example/a.png", "news.org"));
        assert!(!e.should_block("https://img.example/a.js", "news.org"));
        // `$popup` rules apply to popups, not normal subresources
        assert!(!e.should_block("https://popup.example/x", "news.org"));
        assert!(e.should_block_popup("https://popup.example/x", "news.org", true, false));
        assert!(e.should_block("https://only.example/x", "www.a.com"));
        assert!(!e.should_block("https://only.example/x", "b.a.com"));
        assert!(!e.should_block("https://only.example/x", "c.com"));

        // engine-reported type beats extension sniffing
        let t = list_engine(
            "||api.example^$xmlhttprequest\n||img.example^$image\n||cdn.example^$~media\n",
        );
        assert!(t.should_block_kind("https://api.example/v1/track", "news.org", RequestKind::Xhr));
        assert!(!t.should_block_kind("https://api.example/v1/track", "news.org", RequestKind::Script));
        assert!(t.should_block_kind("https://img.example/pixel?id=1", "news.org", RequestKind::Image));
        assert!(!t.should_block_kind("https://img.example/pixel.png", "news.org", RequestKind::Script));
        assert!(!t.should_block_kind("https://cdn.example/videoplayback?id=1", "news.org", RequestKind::Media));
        assert!(t.should_block_kind("https://cdn.example/videoplayback?id=1", "news.org", RequestKind::Other));
    }

    #[test]
    fn filter_list_cosmetic_rules() {
        let e = list_engine(
            "##.global-ad\nnews.org##.site-banner\nnews.org#@#.global-ad\n~exempt.org##.not-on-exempt\n@@||whitelisted.org^$document\n",
        );
        let news = e.cosmetic_css("www.news.org");
        assert!(news.contains(".site-banner"));
        assert!(!news.contains(".global-ad"));
        assert!(!news.contains(".not-on-exempt"));

        let news_generic = e.generic_cosmetic_css_for_classes_ids(
            "https://www.news.org/",
            &["global-ad".to_owned(), "not-on-exempt".to_owned()],
            &[],
        );
        assert!(!news_generic.contains(".global-ad"));
        assert!(news_generic.contains(".not-on-exempt"));

        let exempt = e.cosmetic_css("exempt.org");
        assert!(!exempt.contains(".global-ad"));
        assert!(!exempt.contains(".site-banner"));
        assert!(!exempt.contains(".not-on-exempt"));

        let exempt_generic = e.generic_cosmetic_css_for_classes_ids(
            "https://exempt.org/",
            &["global-ad".to_owned(), "not-on-exempt".to_owned()],
            &[],
        );
        assert!(exempt_generic.contains(".global-ad"));
        assert!(!exempt_generic.contains(".not-on-exempt"));

        assert!(!e.should_block("https://doubleclick.net/ad.js", "whitelisted.org"));
    }

    #[test]
    fn brave_scriptlets_inject_for_popunder_rules() {
        let e = list_engine(
            "streaming.example##+js(no-window-open-if, adclick)\n\
             streaming.example##+js(aopr, _pop)\n\
             ||firstparty.example/api/_/popunder?$popup\n\
             firstparty.example#%#//scriptlet(\"prevent-window-open\")\n\
             firstparty.example#%#//scriptlet('set-constant', '_n_app.popunder', 'null')\n",
        );
        let js = e.scriptlets_for_url("https://streaming.example/watch/1");
        assert!(js.contains("window.open"), "nowoif scriptlet should inject: {js}");
        assert!(js.contains("_pop"), "aopr scriptlet should inject: {js}");
        assert!(e.scriptlets_for_url("https://other.example/").is_empty());

        // First-party $popup rule + AdGuard #%#//scriptlet translation
        assert!(e.should_block_popup(
            "https://firstparty.example/api/_/popunder?t=123",
            "firstparty.example",
            true,
            false
        ));
        let ag_js = e.scriptlets_for_url("https://firstparty.example/g/1/");
        assert!(ag_js.contains("window.open"), "AdGuard prevent-window-open should inject: {ag_js}");
        assert!(ag_js.contains("_n_app.popunder"), "AdGuard set-constant should inject: {ag_js}");
    }

    #[test]
    fn ubo_redirect_removeparam_and_csp_directives_work() {
        let e = list_engine(
            "||ads.example/ad.js$script,redirect=noopjs\n\
             ||site.example^$removeparam=utm_source\n\
             ||popunder.example^$csp=script-src 'self'\n",
        );
        match e.check_network_decision("https://ads.example/ad.js", "news.org", RequestKind::Script) {
            NetworkDecision::Redirect(uri) => assert!(uri.starts_with("data:application/javascript;base64,")),
            other => panic!("expected Redirect, got {other:?}"),
        }
        match e.check_network_decision("https://site.example/post?utm_source=x&id=42", "news.org", RequestKind::Xhr) {
            NetworkDecision::RewriteUrl(u) => assert_eq!(u, "https://site.example/post?id=42"),
            other => panic!("expected RewriteUrl, got {other:?}"),
        }
        let csp = e.csp_directives_for_url("https://popunder.example/watch", false);
        assert_eq!(csp.as_deref(), Some("script-src 'self'"));
    }

    #[test]
    fn procedural_cosmetics_and_expanded_scriptlets_compile() {
        let rules = "example.com##div.post:has-text(Sponsored):upward(1):remove()\n\
             example.com##+js(trusted-set-constant, adBlocked, false)\n\
             example.com##+js(cookie-remover, tracking_id)\n\
             ||tracker.example/pixel.js$script\n";
        let e = list_engine(rules);
        let (_, script) = e.cosmetic_and_scriptlets_for_url("https://example.com/feed");
        assert!(script.contains("has-text"), "procedural :has-text should compile");
        assert!(script.contains("Sponsored"), "procedural arg should be embedded");
        // State-writing scriptlets from a subscribed list are refused; the user's own rules may use them.
        assert!(!script.contains("adBlocked"), "list must not inject trusted-set-constant");
        assert!(!script.contains("tracking_id"), "list must not inject cookie-remover");
        let user = AdblockEngine::with_lists(
            true,
            &[
                "example.com##+js(trusted-set-constant, adBlocked, false)".to_owned(),
                "example.com##+js(cookie-remover, tracking_id)".to_owned(),
            ],
            &[],
            &[],
        );
        let (_, script) = user.cosmetic_and_scriptlets_for_url("https://example.com/feed");
        assert!(script.contains("adBlocked"), "trusted-set-constant should inject");
        assert!(script.contains("tracking_id"), "cookie-remover should inject");

        let outcome = e.check_network_decision_detailed(
            "https://tracker.example/pixel.js",
            "example.com",
            RequestKind::Script,
        );
        assert_eq!(outcome.decision, NetworkDecision::Block);
        assert!(outcome.matched_rule.is_none(), "default engine omits debug rule text to save RAM");

        let e_dbg = AdblockEngine::with_lists_debug(true, &[], &[], &[rules.to_owned()], true);
        let dbg_out = e_dbg.check_network_decision_detailed(
            "https://tracker.example/pixel.js",
            "example.com",
            RequestKind::Script,
        );
        assert_eq!(dbg_out.decision, NetworkDecision::Block);
        assert!(dbg_out.matched_rule.is_some(), "debug engine returns matched rule for logger");
    }

    #[test]
    fn cosmetic_css_excludes_non_css_filters_and_uses_forgiving_is_rules() {
        let e = list_engine(
            "##^script:has-text(popunder)\n\
             ##.fake:has-text(Sponsored)\n\
             ##.sticky-ad-banner\n\
             ##div.ad-slot\n\
             reader.example##.reader-only-ad\n",
        );
        let css = e.cosmetic_css("reader.example");
        assert!(css.contains(":is("), "should emit forgiving :is() rules");
        assert!(css.contains(".reader-only-ad"), "domain-specific selector should be kept");
        assert!(css.contains("div.ad-slot"), "misc generic selector should be kept");
        assert!(!css.contains(".sticky-ad-banner"), "generic class selector must not be emitted unconditionally");
        assert!(!css.contains("^script"), "HTML filter must not enter CSS");
        assert!(!css.contains(":has-text("), "procedural filter must not enter CSS");

        let generic = e.generic_cosmetic_css_for_classes_ids(
            "https://reader.example/",
            &["sticky-ad-banner".to_owned()],
            &[],
        );
        assert!(generic.contains(":is("));
        assert!(generic.contains(".sticky-ad-banner"));
    }

    #[test]
    fn same_site_respects_public_suffixes() {
        assert!(!same_site("evil.co.uk", "bank.co.uk"));
        assert!(same_site("a.example.com", "b.example.com"));
        assert!(same_site("sub.bank.co.uk", "bank.co.uk"));
        assert!(!same_site("alice.github.io", "bob.github.io"));
        assert!(same_site("localhost", "localhost"));
    }

    #[test]
    fn large_list_parses_fast() {
        let mut big = String::new();
        for i in 0..20_000 {
            big.push_str(&format!("||ad{i}.example.test^\n"));
        }
        let t0 = std::time::Instant::now();
        let e = list_engine(&big);
        assert!(e.should_block("https://ad19999.example.test/x.js", "news.org"));
        assert!(!e.should_block("https://clean.example.org/x.js", "news.org"));
        assert!(t0.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn domain_specific_only_at_document_start() {
        let e = list_engine(
            "##.generic-banner-ad\n\
             ###generic-ad-box\n\
             ##.generic-wrap > .ad\n\
             ~exempt.example##.not-on-exempt\n\
             shop.example##.shop-promo\n\
             shop.example##+js(abort-on-property-read, ads)\n\
             shop.example##div.card:has-text(Sponsored):remove()\n",
        );
        let (css, js) = e.cosmetic_and_scriptlets_for_url("https://www.shop.example/item");
        assert!(css.contains(".shop-promo"), "domain-specific rule should be emitted: {css}");
        assert!(!css.contains(".generic-banner-ad"));
        assert!(!css.contains("#generic-ad-box"));
        assert!(!css.contains(".generic-wrap"));
        assert!(!css.contains(".not-on-exempt"));
        assert!(!css.contains(".OUTBRAIN"), "DEFAULT_COSMETIC_SELECTORS class rule must be on-demand only");
        assert!(js.contains("abort-on-property-read") || js.contains("ads"));
        assert!(js.contains("Sponsored"));

        let (other_css, other_js) = e.cosmetic_and_scriptlets_for_url("https://other.example/");
        assert!(!other_css.contains(".shop-promo"));
        assert!(!other_css.contains(".generic-banner-ad"));
        assert!(!other_css.contains("#generic-ad-box"));
        assert!(!other_css.contains(".OUTBRAIN"));
        assert!(other_js.is_empty());
    }

    #[test]
    fn on_demand_generic_cosmetics_matches_and_respects_exceptions() {
        let rules = "##.generic-ad\n\
                     ###sponsored-slot\n\
                     ##.wrapper > .promo-tile\n\
                     ~exempt.example##.negated-generic\n\
                     unhide.example#@#.generic-ad\n\
                     @@||genhide.example^$generichide\n";
        let e = AdblockEngine::with_lists(true, &[], &["allowlisted.example".to_owned()], &[rules.to_owned()]);

        assert!(e.should_run_generic_cosmetics("https://news.example/article"));
        assert!(e.should_run_generic_cosmetics("  HTTPS://news.example/article  "));
        assert!(!e.should_run_generic_cosmetics("https://genhide.example/page"));
        assert!(!e.should_run_generic_cosmetics("https://allowlisted.example/page"));
        assert!(!e.should_run_generic_cosmetics("chrome://settings"));
        assert!(!e.should_run_generic_cosmetics("about:blank"));

        assert!(e.generic_cosmetic_css_for_classes_ids("https://news.example/", &[], &[]).is_empty());
        assert!(
            e.generic_cosmetic_css_for_classes_ids(
                "https://allowlisted.example/",
                &["generic-ad".to_owned(), "OUTBRAIN".to_owned()],
                &["sponsored-slot".to_owned()],
            )
            .is_empty()
        );
        assert!(
            e.generic_cosmetic_css_for_classes_ids(
                "https://genhide.example/",
                &["generic-ad".to_owned(), "OUTBRAIN".to_owned()],
                &["sponsored-slot".to_owned()],
            )
            .is_empty()
        );

        let matched = e.generic_cosmetic_css_for_classes_ids(
            "https://news.example/",
            &[
                "generic-ad".to_owned(),
                "wrapper".to_owned(),
                "negated-generic".to_owned(),
                "OUTBRAIN".to_owned(),
                "unrelated-class".to_owned(),
            ],
            &["sponsored-slot".to_owned(), "unrelated-id".to_owned()],
        );
        assert!(matched.contains(".generic-ad"));
        assert!(matched.contains(".wrapper > .promo-tile"));
        assert!(matched.contains(".negated-generic"));
        assert!(matched.contains(".OUTBRAIN"));
        assert!(matched.contains("#sponsored-slot"));
        assert!(!matched.contains("unrelated-class"));
        assert!(!matched.contains("unrelated-id"));

        let unhide_css = e.generic_cosmetic_css_for_classes_ids(
            "https://unhide.example/",
            &["generic-ad".to_owned()],
            &["sponsored-slot".to_owned()],
        );
        assert!(!unhide_css.contains(".generic-ad"));
        assert!(unhide_css.contains("#sponsored-slot"));

        let exempt_css = e.generic_cosmetic_css_for_classes_ids(
            "https://exempt.example/",
            &["negated-generic".to_owned(), "generic-ad".to_owned()],
            &[],
        );
        assert!(!exempt_css.contains(".negated-generic"));
        assert!(exempt_css.contains(".generic-ad"));

        let mut no_cosmetic = list_engine(rules);
        no_cosmetic.set_options(true, false);
        assert!(!no_cosmetic.should_run_generic_cosmetics("https://news.example/"));
        assert!(
            no_cosmetic
                .generic_cosmetic_css_for_classes_ids(
                    "https://news.example/",
                    &["generic-ad".to_owned()],
                    &[],
                )
                .is_empty()
        );
    }

    #[test]
    fn fast_network_decision_matches_detailed() {
        let rules = "||tracker.example^\n\
                     @@||ok.tracker.example^\n\
                     ||ads.example/ad.js$script,redirect=noopjs\n\
                     ||site.example^$removeparam=utm_source\n\
                     ||pop.example^$popup\n";
        let e = AdblockEngine::with_lists_debug(
            true,
            &[],
            &["allow.example".to_owned()],
            &[rules.to_owned()],
            true,
        );
        let cases = [
            ("https://tracker.example/pixel.js", "news.org", RequestKind::Script),
            ("https://ok.tracker.example/ok.js", "news.org", RequestKind::Script),
            ("https://ads.example/ad.js", "news.org", RequestKind::Script),
            ("https://site.example/post?utm_source=x&id=42", "news.org", RequestKind::Xhr),
            ("https://pop.example/deal", "news.org", RequestKind::Popup),
            ("https://tracker.example/pixel.js", "allow.example", RequestKind::Script),
            ("http://localhost:3000/tracker.js", "news.org", RequestKind::Script),
            ("http://127.0.0.1:8080/tracker.js", "news.org", RequestKind::Script),
            ("chrome-extension://abc/app.js", "news.org", RequestKind::Script),
            ("about:blank", "news.org", RequestKind::Document),
            ("https://clean.example/app.js", "news.org", RequestKind::Script),
        ];
        for (url, host, kind) in cases {
            let before_fast = e.blocked_count();
            let fast = e.check_network_decision(url, host, kind);
            let fast_delta = e.blocked_count() - before_fast;

            let before_det = e.blocked_count();
            let detailed = e.check_network_decision_detailed(url, host, kind);
            let det_delta = e.blocked_count() - before_det;

            assert_eq!(fast, detailed.decision, "mismatch for {url} on {host}");
            assert_eq!(fast_delta, det_delta, "blocked_count mismatch for {url} on {host}");
        }

        let disabled = AdblockEngine::new(false, &["tracker.example".to_owned()], &[]);
        assert_eq!(
            disabled.check_network_decision("https://tracker.example/x.js", "news.org", RequestKind::Script),
            NetworkDecision::Allow
        );
    }

    #[test]
    fn perf_measure_real_filter_lists_amazon_payload() {
        let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let dir = std::path::PathBuf::from(local_app_data)
            .join("arc-gpui")
            .join("filter-lists");
        if !dir.is_dir() {
            return;
        }
        let mut lists = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("txt")
                    && let Ok(text) = std::fs::read_to_string(&path)
                {
                    lists.push(text);
                }
            }
        }
        if lists.is_empty() {
            return;
        }

        let t_build = std::time::Instant::now();
        let engine = AdblockEngine::with_lists(true, &[], &[], &lists);
        let build_elapsed = t_build.elapsed();

        let t_doc_start = std::time::Instant::now();
        let (css, js) = engine.cosmetic_and_scriptlets_for_url("https://www.amazon.com/");
        let doc_start_elapsed = t_doc_start.elapsed();
        println!(
            "perf_measure_real_filter_lists_amazon_payload: build={build_elapsed:?}, doc_start={doc_start_elapsed:?}, amazon_css_bytes={}, amazon_js_bytes={}",
            css.len(),
            js.len()
        );
        assert!(
            css.len() <= 10_240,
            "amazon.com document_start CSS exceeded 10KB: {} bytes",
            css.len()
        );

        let sample_classes: Vec<String> = (0..100)
            .map(|i| match i {
                0 => "OUTBRAIN".to_owned(),
                1 => "adsbygoogle".to_owned(),
                2 => "ad-banner".to_owned(),
                3 => "sponsored-card".to_owned(),
                _ => format!("a-section-item-{i}"),
            })
            .collect();
        let sample_ids: Vec<String> = (0..100)
            .map(|i| match i {
                0 => "ad-slot".to_owned(),
                1 => "taboola-below-article".to_owned(),
                2 => "google_ads_iframe_1".to_owned(),
                _ => format!("nav-item-{i}"),
            })
            .collect();

        let t_lookup = std::time::Instant::now();
        let generic_css = engine.generic_cosmetic_css_for_classes_ids(
            "https://www.example.org/",
            &sample_classes,
            &sample_ids,
        );
        let lookup_elapsed = t_lookup.elapsed();
        println!(
            "perf_measure_real_filter_lists_amazon_payload: generic_lookup_200={lookup_elapsed:?}, generic_css_bytes={}",
            generic_css.len()
        );
    }
}
