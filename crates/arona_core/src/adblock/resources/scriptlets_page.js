// Own implementations (MIT) of scriptlets that work on the page, cookies and storage.
// The loader drops blank lines, comment-only lines and indentation, so keep comments on their own lines.

//# watchDom.fn
function watchDom(run, attributes, root) {
  const doc = document, later = setTimeout;
  let pending = false, missed = false, stopped = false;
  const mo = new MutationObserver(() => {
    if (!pending && !stopped) { pending = true; later(go, 60); }
  });
  const halt = () => { stopped = true; mo.disconnect(); };
  const go = () => {
    pending = false;
    if (stopped) return;
    if (doc.hidden) { missed = true; return; }
    try { if (run() === true) halt(); } catch (e) {}
    // our own changes must not wake us again
    mo.takeRecords();
  };
  const opts = { childList: true, subtree: true };
  if (attributes) {
    opts.attributes = true;
    if (Array.isArray(attributes)) opts.attributeFilter = attributes;
  }
  mo.observe(root || doc, opts);
  doc.addEventListener('DOMContentLoaded', go, { once: true });
  doc.addEventListener('visibilitychange', () => {
    if (missed && !doc.hidden) { missed = false; go(); }
  });
  go();
  return halt;
}

//# trustedText.fn
function trustedText(kind, text) {
  const me = trustedText;
  if (!('policy' in me)) {
    me.policy = null;
    try {
      const tt = window.trustedTypes;
      if (tt && tt.createPolicy) {
        me.policy = tt.createPolicy('arona-' + Math.random().toString(36).slice(2), {
          createScript: (s) => s, createHTML: (s) => s, createScriptURL: (s) => s,
        });
      }
    } catch (e) {}
  }
  const p = me.policy;
  if (!p) return text;
  const k = String(kind).toLowerCase().replace(/^trusted/, '');
  try {
    if (k === 'script') return p.createScript(text);
    if (k === 'html') return p.createHTML(text);
    if (k === 'scripturl') return p.createScriptURL(text);
  } catch (e) {}
  return text;
}

//# safeValue.fn
function safeValue(value) {
  if (typeof value !== 'string') return false;
  const me = safeValue;
  if (!me.words) {
    me.words = new Set(('accept accepted reject rejected notaccepted allow allowed disallow deny denied approved ' +
      'disapproved checked unchecked dismiss dismissed enable enabled disable disabled essential nonessential ' +
      'forbidden forever hide hidden necessary required ok on off true t false f yes y no n all none functional ' +
      'granted done decline declined closed next mandatory agree disagree').split(' '));
    me.words.add('');
  }
  if (me.words.has(value.toLowerCase())) return true;
  return /^\d{1,5}$/.test(value) && +value <= 32767;
}

//# stampValue.fn
function stampValue(value) {
  const d = new Date();
  return String(value)
    .replace(/\$now\$/g, () => d.getTime())
    .replace(/\$currentDate\$/g, () => d.toString())
    .replace(/\$currentISODate\$/g, () => d.toISOString());
}

//# writeCookie.fn
function writeCookie(name, value, expires, path, domain, reload) {
  const doc = document;
  const bad = /[;\x00-\x1f]/;
  const key = String(name).replace(/[^!#$%&'*+\-.^_`|~0-9A-Za-z]/gu,
    (c) => encodeURIComponent(c).replace(/\(/g, '%28').replace(/\)/g, '%29'));
  const val = String(value).replace(/[;\x00-\x1f]/g, encodeURIComponent);
  const read = () => {
    for (const c of doc.cookie.split(';')) {
      const p = c.trim();
      if (p.startsWith(key + '=')) return p.slice(key.length + 1);
    }
    return null;
  };
  if (read() === val) return;
  let cookie = key + '=' + val;
  const e = String(expires ?? '').trim();
  let ms = NaN;
  if (e === '1day') ms = 864e5;
  else if (e === '1year') ms = 365 * 864e5;
  else if (e !== '' && isFinite(e)) ms = e * 1000;
  if (!isNaN(ms)) cookie += '; expires=' + new Date(Date.now() + ms).toUTCString();
  let p = path === undefined ? '/' : String(path);
  if (p === '') p = '/';
  if (bad.test(p) || bad.test(domain || '')) return;
  if (p !== 'none') cookie += '; path=' + p;
  if (domain) cookie += '; domain=' + domain;
  if (location.protocol === 'https:') cookie += '; Secure';
  doc.cookie = cookie;
  if (!reload || read() !== val) return;
  // ponytail: one reload per 30 s and cookie, so a page that deletes it again cannot loop us
  const flag = 'arona-reload:' + key;
  try {
    const last = +sessionStorage.getItem(flag);
    if (last && Date.now() - last < 30000) return;
    sessionStorage.setItem(flag, String(Date.now()));
  } catch (err) {}
  location.reload();
}

//# writeStorage.fn
//# deps matcher.fn safeValue.fn stampValue.fn
function writeStorage(which, key, value, trusted) {
  if (!key || typeof value !== 'string') return;
  let v = value;
  if (v === 'emptyObj') v = '{}';
  else if (v === 'emptyArr') v = '[]';
  else if (v === 'emptyStr') v = '';
  const store = window[which];
  if (v === '$remove$') {
    if (/^\/.+\/[a-z]*$/.test(key)) {
      const m = matcher(key);
      for (const k of Object.keys(store)) if (m(k)) store.removeItem(k);
    } else store.removeItem(key);
    return;
  }
  if (trusted) v = stampValue(v);
  else if (!['undefined', 'null', '{}', '[]', '""'].includes(v) && !safeValue(v)) return;
  if (store.getItem(key) !== v) store.setItem(key, v);
}

//# attrSetter.fn
//# deps watchDom.fn
function attrSetter(selector, attribute, value) {
  if (!selector || !attribute) return;
  const copy = /^\[(.+)\]$/.exec(value);
  watchDom(() => {
    for (const el of document.querySelectorAll(selector)) {
      const v = copy ? el.getAttribute(copy[1]) : value;
      if (v !== null && el.getAttribute(attribute) !== v) el.setAttribute(attribute, v);
    }
  }, true);
}

//# shadowRoots.fn
function shadowRoots(baseSelector, cb) {
  const E = Element.prototype, orig = E.attachShadow;
  const give = (host, root) => {
    try { if (!baseSelector || host.matches(baseSelector)) cb(root); } catch (e) {}
  };
  const scan = (from) => {
    for (const el of from.querySelectorAll('*')) {
      const r = el.shadowRoot;
      if (r) { give(el, r); scan(r); }
    }
  };
  try { scan(document); } catch (e) {}
  E.attachShadow = function () {
    const root = orig.apply(this, arguments);
    give(this, root);
    return root;
  };
}

//# shadowCss.fn
//# deps shadowRoots.fn
function shadowCss(css, baseSelector, hide) {
  if (!css || /url\(|src\(|image-set\(|@import|\\/i.test(css)) return;
  if (hide || !css.includes('{')) {
    if (/[{}]/.test(css)) return;
    css += '{display:none!important}';
  }
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(css);
  shadowRoots(baseSelector, (root) => { root.adoptedStyleSheets = [...root.adoptedStyleSheets, sheet]; });
}

//# nodeText.fn
//# deps matcher.fn stampValue.fn trustedText.fn
function nodeText(replace, nodeName, pattern, replacement, extra) {
  const name = String(nodeName).toLowerCase();
  if (!name) return;
  const words = ['includes', 'excludes', 'condition', 'sedcount', 'stay'];
  let inc = null, exc = null, left = Infinity, stay = false, parent = '';
  if (extra.length === 1 && !words.includes(String(extra[0]).toLowerCase())) parent = String(extra[0]);
  else {
    for (let i = 0; i + 1 < extra.length; i += 2) {
      const k = String(extra[i]).toLowerCase(), v = extra[i + 1];
      if (k === 'includes' || k === 'condition') inc = matcher(v);
      else if (k === 'excludes') exc = matcher(v);
      else if (k === 'sedcount') left = +v > 0 ? +v : Infinity;
      else if (k === 'stay') stay = true;
    }
  }
  let test = null, find = null, rep = '';
  if (replace) {
    const m = /^\/(.+)\/([a-z]*)$/s.exec(pattern);
    if (m) {
      try { find = new RegExp(m[1], m[2]); } catch (e) { return; }
    } else if (pattern) find = pattern;
    else return;
    rep = stampValue(replacement ?? '');
  } else test = matcher(pattern);
  const change = (text) => {
    if ((inc && !inc(text)) || (exc && exc(text))) return null;
    if (!replace) return text && test(text) ? '' : null;
    const out = typeof find === 'string' ? text.replace(find, () => rep) : text.replace(find, rep);
    return out !== text ? out : null;
  };
  const visit = (n) => {
    if (left <= 0) return;
    const el = n.nodeType === 1;
    if (n.nodeType === 3 && name !== '#text') {
      const p = n.parentNode;
      if (p && p.nodeType === 1 && p.nodeName.toLowerCase() === name) visit(p);
      return;
    }
    if (el ? n.nodeName.toLowerCase() === name : n.nodeType === 3) {
      if (parent && !(n.parentElement && n.parentElement.matches(parent))) return;
      const out = change(el ? n.textContent : n.nodeValue);
      if (out === null) return;
      left--;
      if (!el) n.nodeValue = out;
      else n.textContent = name === 'script' ? trustedText('script', out) : out;
      return;
    }
    for (const c of Array.from(n.childNodes)) visit(c);
  };
  if (document.readyState === 'complete' && !stay) { try { visit(document); } catch (e) {} return; }
  const mo = new MutationObserver((records) => {
    try {
      for (const r of records) for (const n of r.addedNodes) visit(n);
    } catch (e) {}
    // drop the records of our own edits
    mo.takeRecords();
    if (left <= 0) mo.disconnect();
  });
  mo.observe(document, { childList: true, subtree: true });
  if (!stay) window.addEventListener('load', () => mo.disconnect(), { once: true });
  try { visit(document); } catch (e) {}
}

//# set-cookie.js
//# deps safeValue.fn writeCookie.fn
function setCookie(name = '', value = '', path = '/') {
  if (!name || !safeValue(value)) return;
  writeCookie(name, value, '', path);
}

//# set-cookie-reload.js
//# deps safeValue.fn writeCookie.fn
function setCookieReload(name = '', value = '', path = '/') {
  if (!name || !safeValue(value)) return;
  writeCookie(name, value, '', path, '', true);
}

//# trusted-set-cookie.js
//# deps stampValue.fn writeCookie.fn
//# trusted
function trustedSetCookie(name = '', value = '', expires = '', path = '/', domain = '') {
  if (!name) return;
  writeCookie(name, stampValue(value), expires, path, domain);
}

//# trusted-set-cookie-reload.js
//# deps stampValue.fn writeCookie.fn
//# trusted
function trustedSetCookieReload(name = '', value = '', expires = '', path = '/', domain = '') {
  if (!name) return;
  writeCookie(name, stampValue(value), expires, path, domain, true);
}

//# remove-cookie.js cookie-remover.js
//# deps matcher.fn
function removeCookie(pattern = '', ...extra) {
  if (!pattern) return;
  const m = matcher(pattern);
  const doc = document, win = window, now = Date.now;
  const parts = location.hostname.split('.');
  const domains = [''];
  for (let i = 0; i < parts.length; i++) {
    const h = parts.slice(i).join('.');
    domains.push(h, '.' + h);
  }
  const paths = location.pathname === '/' ? ['/'] : ['/', location.pathname];
  const run = () => {
    try {
      for (const c of doc.cookie.split(';')) {
        const name = c.split('=')[0].trim();
        if (!name || !m(name)) continue;
        for (const d of domains) {
          for (const p of paths) {
            doc.cookie = name + '=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=' + p + (d ? '; domain=' + d : '');
          }
        }
      }
    } catch (e) {}
  };
  const at = extra.indexOf('when');
  const events = at >= 0 && extra[at + 1] ? String(extra[at + 1]).split(/\s+/).filter(Boolean) : [];
  let last = 0;
  const onEvent = () => {
    const t = now();
    if (t - last >= 1000) { last = t; run(); }
  };
  run();
  win.addEventListener('beforeunload', run);
  for (const ev of events) win.addEventListener(ev, onEvent, { capture: true, passive: true });
}

//# set-local-storage-item.js
//# deps writeStorage.fn matcher.fn safeValue.fn stampValue.fn
function setLocalStorageItem(key = '', value) {
  writeStorage('localStorage', key, value, false);
}

//# set-session-storage-item.js
//# deps writeStorage.fn matcher.fn safeValue.fn stampValue.fn
function setSessionStorageItem(key = '', value) {
  writeStorage('sessionStorage', key, value, false);
}

//# trusted-set-local-storage-item.js
//# deps writeStorage.fn matcher.fn safeValue.fn stampValue.fn
//# trusted
function trustedSetLocalStorageItem(key = '', value) {
  writeStorage('localStorage', key, value, true);
}

//# trusted-set-session-storage-item.js
//# deps writeStorage.fn matcher.fn safeValue.fn stampValue.fn
//# trusted
function trustedSetSessionStorageItem(key = '', value) {
  writeStorage('sessionStorage', key, value, true);
}

//# remove-attr.js ra.js
//# deps watchDom.fn runAt.fn
function removeAttr(names = '', selector = '', when = '') {
  const list = names.split('|').filter(Boolean);
  if (!list.length) return;
  const sel = selector || list.map((n) => '[' + CSS.escape(n) + ']').join(',');
  const run = () => {
    for (const el of document.querySelectorAll(sel)) {
      for (const n of list) if (el.hasAttribute(n)) el.removeAttribute(n);
    }
  };
  runAt(() => watchDom(run, list), /complete/.test(when) ? 'complete' : 'loading');
}

//# remove-class.js rc.js
//# deps watchDom.fn runAt.fn
function removeClass(classes = '', selector = '', when = '') {
  const list = classes.split('|').filter(Boolean);
  if (!list.length) return;
  const sel = selector || list.map((c) => '.' + CSS.escape(c)).join(',');
  const run = () => {
    for (const el of document.querySelectorAll(sel)) {
      for (const c of list) if (el.classList.contains(c)) el.classList.remove(c);
    }
  };
  runAt(() => watchDom(run, ['class']), /complete/.test(when) ? 'complete' : 'loading');
}

//# set-attr.js
//# deps attrSetter.fn watchDom.fn
function setAttr(selector = '', attribute = '', value = '') {
  if (/^on/i.test(attribute)) return;
  if (!/^(|true|false|\d{1,5}|\[[^\]]+\])$/.test(value)) return;
  if (/^\d+$/.test(value) && +value > 32767) return;
  attrSetter(selector, attribute, value);
}

//# trusted-set-attr.js
//# deps attrSetter.fn watchDom.fn
//# trusted
function trustedSetAttr(selector = '', attribute = '', value = '') {
  attrSetter(selector, attribute, value);
}

//# remove-node-text.js rmnt.js
//# deps nodeText.fn matcher.fn stampValue.fn trustedText.fn
function removeNodeText(nodeName = '', pattern = '', ...extra) {
  nodeText(false, nodeName, pattern, '', extra);
}

//# replace-node-text.js rpnt.js trusted-replace-node-text.js trusted-rpnt.js
//# deps nodeText.fn matcher.fn stampValue.fn trustedText.fn
//# trusted
function replaceNodeText(nodeName = '', pattern = '', replacement = '', ...extra) {
  nodeText(true, nodeName, pattern, replacement, extra);
}

//# href-sanitizer.js
//# deps watchDom.fn
function hrefSanitizer(selector = '', source = '') {
  if (!selector) return;
  const src = source.trim();
  const steps = /^(text|\[.+\])?$/.test(src) ? null : src.split(/\s+/);
  const pick = (el) => {
    if (!steps) return src === '' || src === 'text' ? el.textContent.trim() : el.getAttribute(src.slice(1, -1));
    let s = el.getAttribute('href');
    for (const step of steps) {
      if (s === null) return null;
      if (step[0] === '?') s = new URL(s, location.href).searchParams.get(step.slice(1));
      else if (step === '-base64') s = atob(s.replace(/-/g, '+').replace(/_/g, '/'));
      else if (step === '-uricomponent') s = decodeURIComponent(s);
      else if (step === '+https') s = /^https?:\/\//i.test(s) ? s : 'https://' + s.replace(/^\/+/, '');
      else return null;
    }
    return s;
  };
  watchDom(() => {
    for (const el of document.querySelectorAll(selector)) {
      try {
        const s = pick(el);
        if (typeof s !== 'string' || !/^https?:\/\//i.test(s)) continue;
        const href = new URL(s).href;
        if (el.getAttribute('href') !== href) el.setAttribute('href', href);
      } catch (e) {}
    }
  }, true);
}

//# prevent-innerHTML.js
//# deps matcher.fn
function preventInnerHtml(selector = '', pattern = '') {
  const m = matcher(pattern);
  const proto = Element.prototype;
  const d = Object.getOwnPropertyDescriptor(proto, 'innerHTML');
  if (!d || !d.set) return;
  const set = d.set;
  Object.defineProperty(proto, 'innerHTML', {
    get: d.get,
    enumerable: d.enumerable,
    configurable: true,
    set(v) {
      try { if (m(String(v)) && (!selector || this.matches(selector))) return; } catch (e) {}
      set.call(this, v);
    },
  });
}

//# prevent-refresh.js refresh-defuser.js
function preventRefresh(delay = '') {
  const seen = new WeakSet(), later = setTimeout, stop = window.stop.bind(window);
  const run = () => {
    for (const m of document.querySelectorAll('meta[http-equiv]')) {
      if (seen.has(m) || !/^refresh$/i.test(m.httpEquiv)) continue;
      seen.add(m);
      const secs = delay !== '' && isFinite(delay) ? +delay : parseFloat(m.content) || 0;
      const ms = secs * 1000 - 100;
      if (ms <= 0) stop();
      else later(stop, ms);
    }
  };
  const mo = new MutationObserver(run);
  mo.observe(document, { childList: true, subtree: true });
  window.addEventListener('load', () => mo.disconnect(), { once: true });
  run();
}

//# prevent-element-src-loading.js
//# deps matcher.fn trustedText.fn
function preventElementSrcLoading(tag = '', pattern = '') {
  const kinds = {
    script: ['HTMLScriptElement', 'src', 'data:text/javascript;charset=utf-8,'],
    img: ['HTMLImageElement', 'src', 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7'],
    iframe: ['HTMLIFrameElement', 'src', 'data:text/html,'],
    link: ['HTMLLinkElement', 'href', 'data:text/css,'],
  };
  const t = String(tag).toLowerCase();
  const k = Object.prototype.hasOwnProperty.call(kinds, t) ? kinds[t] : null;
  if (!k || !pattern) return;
  const C = window[k[0]], prop = k[1], empty = k[2];
  const m = matcher(pattern);
  const seen = new WeakMap();
  const swap = (el, v) => {
    const s = String(v);
    if (!m(s)) { seen.delete(el); return v; }
    seen.set(el, s);
    return t === 'script' ? trustedText('scripturl', empty) : empty;
  };
  const resolve = (s) => { try { return new URL(s, document.baseURI).href; } catch (e) { return s; } };
  const d = Object.getOwnPropertyDescriptor(C.prototype, prop);
  Object.defineProperty(C.prototype, prop, {
    enumerable: d.enumerable,
    configurable: true,
    get() {
      const s = seen.get(this);
      return s === undefined ? d.get.call(this) : resolve(s);
    },
    set(v) { d.set.call(this, swap(this, v)); },
  });
  const E = Element.prototype, sa = E.setAttribute, sans = E.setAttributeNS, ga = E.getAttribute;
  // ponytail: removeAttribute does not clear the remembered URL
  E.setAttribute = function (n, v) {
    if (this instanceof C && String(n).toLowerCase() === prop) v = swap(this, v);
    return sa.call(this, n, v);
  };
  E.setAttributeNS = function (ns, n, v) {
    if (this instanceof C && !ns && String(n) === prop) v = swap(this, v);
    return sans.call(this, ns, n, v);
  };
  E.getAttribute = function (n) {
    const s = this instanceof C && String(n).toLowerCase() === prop ? seen.get(this) : undefined;
    return s === undefined ? ga.apply(this, arguments) : s;
  };
}

//# hide-in-shadow-dom.js
//# deps shadowCss.fn shadowRoots.fn
function hideInShadowDom(selector = '', baseSelector = '') {
  shadowCss(selector, baseSelector, true);
}

//# remove-in-shadow-dom.js
//# deps shadowRoots.fn watchDom.fn
function removeInShadowDom(selector = '', baseSelector = '') {
  if (!selector) return;
  shadowRoots(baseSelector, (root) => watchDom(() => {
    for (const el of root.querySelectorAll(selector)) el.remove();
  }, false, root));
}

//# inject-css-in-shadow-dom.js
//# deps shadowCss.fn shadowRoots.fn
function injectCssInShadowDom(css = '', baseSelector = '') {
  shadowCss(css, baseSelector, false);
}

//# window-close-if.js close-window.js close-window-if.js
//# deps matcher.fn
function windowCloseIf(pattern = '') {
  if (matcher(pattern)(location.href)) window.close();
}

//# window.name-defuser.js window.name-defuser
function windowNameDefuser() {
  if (window === window.top) window.name = '';
}

//# overlay-buster.js overlay-buster
function overlayBuster() {
  if (window !== window.top) return;
  const bust = () => {
    try {
      const style = document.documentElement && document.documentElement.style;
      if (style && style.overflow === 'hidden') style.overflow = '';
      if (document.body && document.body.style.overflow === 'hidden') document.body.style.overflow = '';
    } catch (e) {}
  };
  bust();
  document.addEventListener('DOMContentLoaded', bust, { once: true });
}

//# disable-newtab-links.js disable-newtab-links
function disableNewtabLinks() {
  document.addEventListener('click', (e) => {
    const a = e.target && e.target.closest ? e.target.closest('a[target="_blank"]') : null;
    if (a) a.removeAttribute('target');
  }, true);
}

//# prevent-navigation.js
//# deps matcher.fn
function preventNavigation(pattern = '') {
  const nav = window.navigation;
  if (!pattern || !nav) return;
  const m = matcher(pattern);
  nav.addEventListener('navigate', (e) => {
    try { if (e.cancelable && m(e.destination.url)) e.preventDefault(); } catch (err) {}
  });
}

//# trusted-create-html.js
//# deps watchDom.fn trustedText.fn
//# trusted
function trustedCreateHtml(parentSelector = '', html = '', durationMs = '') {
  if (!parentSelector || !html) return;
  const later = setTimeout;
  watchDom(() => {
    const parent = document.querySelector(parentSelector);
    if (!parent) return;
    const tpl = document.createElement('template');
    tpl.innerHTML = trustedText('html', html);
    const nodes = Array.from(tpl.content.childNodes);
    parent.append(...nodes);
    const ms = Number(durationMs);
    if (ms > 0) later(() => { for (const n of nodes) n.remove(); }, ms);
    return true;
  }, false);
}
