//! Brave Shields (`adblock-rust`) powered adblocker, tracker shield, cosmetic filter & scriptlet engine.
//!
//! Uses Brave's official `adblock` crate (Adblock Plus + uBlock Origin + AdGuard syntax, full PSL,
//! `$popup`/`$3p`/`$domain=`/`$badfilter`/regex rules, cosmetic CSS, and `##+js(...)` scriptlet
//! injection via built-in uBlock-compatible scriptlet resources).

use std::collections::HashSet;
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

fn scriptlet_resource(name: &str, aliases: &[&str], js_template: &str) -> Resource {
    Resource {
        name: name.to_owned(),
        aliases: aliases.iter().map(|s| (*s).to_owned()).collect(),
        kind: ResourceType::Template,
        content: BASE64.encode(js_template),
        dependencies: Vec::new(),
        permission: PermissionMask::default(),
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
fn builtin_resources() -> Vec<Resource> {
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
  const paths = rawProps.split(/\s+/).filter(Boolean).map((p) => p.split('.'));
  const prune = (root) => {
    if (!root || typeof root !== 'object') return root;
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
  if (needle === '{{1}}') needle = '';
  const orig = window.fetch;
  if (!orig) return;
  window.fetch = new Proxy(orig, {
    apply(target, thisArg, args) {
      try {
        const url = typeof args[0] === 'string' ? args[0] : (args[0] && args[0].url) || '';
        if (!needle || url.includes(needle)) {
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
  if (needle === '{{1}}') needle = '';
  const origOpen = XMLHttpRequest.prototype.open;
  const origSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function(method, url, ...rest) {
    this.__aronaBlockXhr = !needle || String(url || '').includes(needle);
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
    /// Precomputed sorted/deduped generic cosmetic selectors with no excluded domains (`##.sel`).
    unconditional_generic_selectors: Vec<String>,
    /// Pre-joined CSS rule for `unconditional_generic_selectors` (fast path when a page has no exceptions).
    unconditional_generic_css: String,
    /// Generic cosmetic rules with excluded domains (`~excluded.org##.sel`).
    excluded_generic_cosmetics: Vec<(Vec<String>, String)>,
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
/// `popup_rules`, and records generic/negated cosmetic hiding rules (`##sel` or `~dom##sel`).
fn preprocess_filter_lines<'a>(
    lines: impl IntoIterator<Item = &'a str>,
    popup_rules: &mut Vec<String>,
    generic_cosmetics: &mut Vec<(Vec<String>, String)>,
    allowlisted_hosts: &mut HashSet<String>,
) -> String {
    let mut out = String::new();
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
            && opts
                .split(',')
                .any(|o| matches!(o.trim().to_ascii_lowercase().as_str(), "document" | "doc"))
        {
            let raw_host = host_pat.trim_end_matches('^');
            if !raw_host.contains(['/', '*']) {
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
        // Generic (`##sel`) or negated-only (`~a.org,~b.org##sel`) plain CSS hiding rules.
        // Skip HTML filters (`##^...`), scriptlets (`##+js(...)`), and procedural/extended syntax
        // so non-CSS selectors never land in a CSS stylesheet.
        if !line.contains("#@#")
            && !line.contains("#?#")
            && !line.contains("#$#")
            && let Some((doms, sel)) = line.split_once("##")
        {
            let sel_trimmed = sel.trim();
            if is_plain_css_selector(sel_trimmed) {
                if doms.is_empty() {
                    generic_cosmetics.push((Vec::new(), sel_trimmed.to_owned()));
                } else {
                    let parts: Vec<&str> = doms
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !parts.is_empty() && parts.iter().all(|p| p.starts_with('~')) {
                        let excluded = parts
                            .into_iter()
                            .map(|p| normalize_host(&p[1..]))
                            .filter(|h| !h.is_empty())
                            .collect();
                        generic_cosmetics.push((excluded, sel_trimmed.to_owned()));
                    }
                }
            }
        }
        // Extract `$popup` rules into the companion popup engine
        if !line.contains("##")
            && !line.contains("#@#")
            && let Some(dollar) = line.rfind('$')
        {
            let opts: Vec<&str> = line[dollar + 1..].split(',').map(str::trim).collect();
            if opts.iter().any(|o| o.eq_ignore_ascii_case("popup")) {
                let remaining: Vec<&str> = opts
                    .into_iter()
                    .filter(|o| !o.eq_ignore_ascii_case("popup"))
                    .collect();
                let mut rule = line[..dollar].to_owned();
                if !remaining.is_empty() {
                    rule.push('$');
                    rule.push_str(&remaining.join(","));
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
        let mut generic_cosmetics: Vec<(Vec<String>, String)> = Vec::new();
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
                &mut popup_rules,
                &mut generic_cosmetics,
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
            let cleaned = preprocess_filter_lines(
                normalized.iter().map(String::as_str),
                &mut popup_rules,
                &mut generic_cosmetics,
                &mut allowlisted_hosts,
            );
            filter_set.add_filter_list(cleaned, opts);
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
        engine.use_resources(builtin_resources());
        let popup_engine = BraveEngine::new_with_filter_set(popup_set);

        let mut unconditional_generic_selectors: Vec<String> = DEFAULT_COSMETIC_SELECTORS
            .iter()
            .map(|&s| s.to_owned())
            .collect();
        let mut excluded_generic_cosmetics: Vec<(Vec<String>, String)> = Vec::new();
        for (excluded, sel) in generic_cosmetics {
            if excluded.is_empty() {
                unconditional_generic_selectors.push(sel);
            } else {
                excluded_generic_cosmetics.push((excluded, sel));
            }
        }
        unconditional_generic_selectors.sort_unstable();
        unconditional_generic_selectors.dedup();
        let unconditional_generic_refs: Vec<&str> = unconditional_generic_selectors
            .iter()
            .map(String::as_str)
            .collect();
        let unconditional_generic_css = format_hiding_css(&unconditional_generic_refs);

        Self {
            enabled,
            block_popups: true,
            cosmetic_filtering: true,
            source_key: 0,
            engine,
            popup_engine,
            unconditional_generic_selectors,
            unconditional_generic_css,
            excluded_generic_cosmetics,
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
    pub fn check_network_decision(
        &self,
        request_url: &str,
        page_host: &str,
        kind: RequestKind,
    ) -> NetworkDecision {
        self.check_network_decision_detailed(request_url, page_host, kind)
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
        let allow = |matched_rule| NetworkOutcome {
            decision: NetworkDecision::Allow,
            matched_rule,
        };
        if !self.enabled {
            return allow(None);
        }
        let lower_url = request_url.trim().to_ascii_lowercase();
        if !lower_url.starts_with("http://") && !lower_url.starts_with("https://") {
            return allow(None);
        }

        let norm_page = normalize_host(page_host);
        if !norm_page.is_empty() && host_matches_set(&norm_page, &self.allowlisted_hosts) {
            return allow(Some(format!("@@||{norm_page}^$document")));
        }

        let Some(req_host) = extract_host(&lower_url) else {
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
            RequestKind::Unknown => infer_request_type(&lower_url),
            RequestKind::Document => "document",
            RequestKind::Script => "script",
            RequestKind::Image => "image",
            RequestKind::Stylesheet => "stylesheet",
            RequestKind::Xhr => "xmlhttprequest",
            RequestKind::Subdocument => "subdocument",
            RequestKind::Popup => "popup",
            RequestKind::Other => "other",
        };

        let Ok(req) = BraveRequest::new(request_url.trim(), &source_url, req_type, "get") else {
            return allow(None);
        };
        let result = self.engine.check_network_request(&req);
        if result.should_block() {
            self.blocked_count.fetch_add(1, Ordering::Relaxed);
            if let Some(data_uri) = result.redirect {
                return NetworkOutcome {
                    decision: NetworkDecision::Redirect(data_uri),
                    matched_rule: result.filter.and_then(|f| f.raw_line),
                };
            }
            return NetworkOutcome {
                decision: NetworkDecision::Block,
                matched_rule: result.filter.and_then(|f| f.raw_line),
            };
        }
        if kind == RequestKind::Popup && self.block_popups && result.exception.is_none() {
            let pop_res = self.popup_engine.check_network_request(&req);
            if pop_res.should_block() {
                self.blocked_count.fetch_add(1, Ordering::Relaxed);
                return NetworkOutcome {
                    decision: NetworkDecision::Block,
                    matched_rule: pop_res.filter.and_then(|f| f.raw_line),
                };
            }
        }
        if let Some(rewritten) = result.rewritten_url
            && rewritten != request_url.trim()
        {
            return NetworkOutcome {
                decision: NetworkDecision::RewriteUrl(rewritten),
                matched_rule: result.filter.and_then(|f| f.raw_line),
            };
        }
        allow(result.exception.and_then(|f| f.raw_line))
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
        if lower.starts_with("chrome-extension://") || lower.starts_with("arona-ext://") {
            return true;
        }
        if let Some(host) = extract_host(&lower) {
            let norm = normalize_host(&host);
            if TRUSTED_POPUP_HOSTS
                .iter()
                .any(|&h| norm == h || norm.ends_with(&format!(".{h}")))
            {
                return true;
            }
        }
        lower.contains("/oauth")
            || lower.contains("/sso")
            || lower.contains("oauth2")
            || lower.contains("authorize?")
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

        if lower.starts_with("arona-ext://")
            || lower.starts_with("chrome-extension://")
            || lower.starts_with("devtools://")
        {
            return false;
        }

        if trimmed.is_empty() || lower == "about:blank" {
            if !has_user_gesture {
                self.blocked_count.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            return false;
        }

        if Self::is_trusted_oauth_or_checkout_url(&lower) {
            return false;
        }

        if !has_user_gesture {
            self.blocked_count.fetch_add(1, Ordering::Relaxed);
            return true;
        }

        if self.should_block_kind(trimmed, page_host, RequestKind::Popup) {
            return true;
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

    /// Returns `(cosmetic_css, scriptlet_js)` from Brave's `url_cosmetic_resources(url)`.
    pub fn cosmetic_and_scriptlets_for_url(&self, url: &str) -> (String, String) {
        if !self.enabled {
            return (String::new(), String::new());
        }
        let lower = url.trim().to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            return (String::new(), String::new());
        }
        if let Some(host) = extract_host(&lower)
            && self.is_host_allowlisted(&host)
        {
            return (String::new(), String::new());
        }
        let page_norm = extract_host(&lower).map(|h| normalize_host(&h)).unwrap_or_default();
        let res = self.engine.url_cosmetic_resources(url.trim());
        let css = if !self.cosmetic_filtering {
            String::new()
        } else {
            let mut selectors: Vec<&str> = res
                .hide_selectors
                .iter()
                .map(String::as_str)
                .filter(|s| is_plain_css_selector(s))
                .collect();
            let mut use_precomputed_generic = false;
            if !res.generichide {
                if res.exceptions.is_empty() {
                    use_precomputed_generic = !self.unconditional_generic_css.is_empty();
                } else {
                    for s in &self.unconditional_generic_selectors {
                        if !res.exceptions.contains(s.as_str()) {
                            selectors.push(s.as_str());
                        }
                    }
                }
                for (excluded, sel) in &self.excluded_generic_cosmetics {
                    if res.exceptions.contains(sel.as_str()) {
                        continue;
                    }
                    if excluded
                        .iter()
                        .any(|d| host_is_or_subdomain(&page_norm, d))
                    {
                        continue;
                    }
                    selectors.push(sel.as_str());
                }
            }
            selectors.sort_unstable();
            selectors.dedup();
            let extra_css = format_hiding_css(&selectors);
            match (use_precomputed_generic, extra_css.is_empty()) {
                (false, true) => String::new(),
                (true, true) => self.unconditional_generic_css.clone(),
                (false, false) => extra_css,
                (true, false) => format!("{}\n{}", self.unconditional_generic_css, extra_css),
            }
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
        (css, script)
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
  const toRe = (s) => {{
    if (typeof s === 'string' && s.startsWith('/') && s.lastIndexOf('/') > 0) {{
      const i = s.lastIndexOf('/');
      try {{ return new RegExp(s.slice(1, i), s.slice(i + 1)); }} catch (_) {{}}
    }}
    return null;
  }};
  const matchStr = (hay, needle) => {{
    const re = toRe(needle);
    return re ? re.test(hay) : hay.includes(needle);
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
    if (t === 'has-text') return els.filter((el) => matchStr(el.textContent || '', a));
    if (t === 'min-text-length') {{
      const n = parseInt(a, 10) || 0;
      return els.filter((el) => (el.textContent || '').trim().length >= n);
    }}
    if (t === 'matches-path') return matchStr(location.pathname + location.search, a) ? els : [];
    if (t === 'matches-attr') {{
      const eq = a.indexOf('=');
      const name = eq >= 0 ? a.slice(0, eq).replace(/^"|"$/g, '') : a.replace(/^"|"$/g, '');
      const val = eq >= 0 ? a.slice(eq + 1).replace(/^"|"$/g, '') : null;
      return els.filter((el) => el.hasAttribute && el.hasAttribute(name) && (val === null || matchStr(el.getAttribute(name) || '', val)));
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
    if (!scheduled) {{ scheduled = true; setTimeout(run, 60); }}
  }};
  const start = () => {{
    run();
    if (document.documentElement) {{
      new MutationObserver(kick).observe(document.documentElement, {{ childList: true, subtree: true }});
    }}
  }};
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, {{ once: true }});
  else start();
}})();"#
    )
}

fn host_is_or_subdomain(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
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
    fn registrable(h: &str) -> &str {
        let Some(last_dot) = h.rfind('.') else {
            return h;
        };
        let before_last = &h[..last_dot];
        let Some(prev_dot) = before_last.rfind('.') else {
            return h;
        };
        let last_two = &h[prev_dot + 1..];
        let is_two_label_psl = matches!(
            last_two,
            "co.uk"
                | "org.uk"
                | "ac.uk"
                | "com.au"
                | "net.au"
                | "co.jp"
                | "co.nz"
                | "co.za"
                | "com.br"
                | "com.cn"
                | "co.kr"
                | "com.mx"
                | "co.in"
                | "com.tr"
                | "com.tw"
                | "com.hk"
                | "com.sg"
                | "github.io"
                | "pages.dev"
                | "workers.dev"
                | "vercel.app"
                | "netlify.app"
                | "azurewebsites.net"
                | "appspot.com"
                | "cloudfront.net"
                | "blogspot.com"
        );
        if is_two_label_psl {
            let before_prev = &h[..prev_dot];
            match before_prev.rfind('.') {
                Some(d) => &h[d + 1..],
                None => h,
            }
        } else {
            last_two
        }
    }
    registrable(a) == registrable(b)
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

        let css = engine.cosmetic_css("news.org");
        assert!(css.contains(".annoying-banner"));
        assert!(engine.cosmetic_css("trusted.example").is_empty());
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
        let t = list_engine("||api.example^$xmlhttprequest\n||img.example^$image\n");
        assert!(t.should_block_kind("https://api.example/v1/track", "news.org", RequestKind::Xhr));
        assert!(!t.should_block_kind("https://api.example/v1/track", "news.org", RequestKind::Script));
        assert!(t.should_block_kind("https://img.example/pixel?id=1", "news.org", RequestKind::Image));
        assert!(!t.should_block_kind("https://img.example/pixel.png", "news.org", RequestKind::Script));
    }

    #[test]
    fn filter_list_cosmetic_rules() {
        let e = list_engine(
            "##.global-ad\nnews.org##.site-banner\nnews.org#@#.global-ad\n~exempt.org##.not-on-exempt\n@@||whitelisted.org^$document\n",
        );
        let news = e.cosmetic_css("www.news.org");
        assert!(news.contains(".site-banner"));
        assert!(!news.contains(".global-ad"));
        assert!(news.contains(".not-on-exempt"));

        let exempt = e.cosmetic_css("exempt.org");
        assert!(exempt.contains(".global-ad"));
        assert!(!exempt.contains(".site-banner"));
        assert!(!exempt.contains(".not-on-exempt"));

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
             ##div.ad-slot\n",
        );
        let css = e.cosmetic_css("reader.example");
        assert!(css.contains(":is("), "should emit forgiving :is() rules");
        assert!(css.contains(".sticky-ad-banner"), "valid generic selector should be kept");
        assert!(!css.contains("^script"), "HTML filter must not enter CSS");
        assert!(!css.contains(":has-text("), "procedural filter must not enter CSS");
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
}
