//! Core Brave / uBlock Origin compatible scriptlet and redirect resources.

use adblock::resources::{MimeType, PermissionMask, Resource, ResourceType};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

/// Scriptlets that write page state; only the user's own rules may use them, not subscribed lists.
pub(crate) const TRUSTED_PERMISSION: PermissionMask = PermissionMask::from_bits(1);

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
        permission: if trusted_only {
            TRUSTED_PERMISSION
        } else {
            PermissionMask::default()
        },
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
pub(crate) fn core_resources() -> Vec<Resource> {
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
        mime_resource(
            "noop.js",
            &["noopjs"],
            MimeType::ApplicationJavascript,
            b"(() => {})();",
        ),
        mime_resource("noop.css", &["noopcss"], MimeType::TextCss, b""),
        mime_resource(
            "noop.txt",
            &["nooptext", "empty"],
            MimeType::TextPlain,
            b"",
        ),
        mime_resource(
            "noop.html",
            &["noopframe"],
            MimeType::TextHtml,
            b"<!doctype html><html><body></body></html>",
        ),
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
