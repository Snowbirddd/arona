// Own implementations (MIT) of the property, timer, network and JSON scriptlets.
// The loader drops blank lines, comment-only lines and indentation, so keep comments on their own lines.

//# matcher.fn
function matcher(pattern) {
  let s = typeof pattern === 'string' ? pattern : '';
  const neg = s.startsWith('!');
  if (neg) s = s.slice(1);
  const all = s === '' || s === '*';
  let t = () => true;
  const m = /^\/(.+)\/([dgimsuvy]*)$/.exec(s);
  if (m) {
    let re;
    try { re = new RegExp(m[1], m[2]); } catch (e) { return () => false; }
    t = (x) => { re.lastIndex = 0; return re.test(x); };
  } else if (!all) {
    t = (x) => String(x).includes(s);
  }
  const r = neg ? (x) => !t(x) : t;
  if (all && !neg) r.all = true;
  return r;
}

//# runAt.fn
function runAt(fn, state) {
  const s = String(state);
  if (s === 'loading' || s === 'asap') { fn(); return; }
  const late = s === 'complete' || s === 'idle';
  const rs = document.readyState;
  if (late ? rs === 'complete' : rs === 'interactive' || rs === 'complete') fn();
  else if (late) window.addEventListener('load', fn, { once: true });
  else document.addEventListener('DOMContentLoaded', fn, { once: true });
}

//# abortToken.fn
function abortToken() {
  const token = String.fromCharCode(Date.now() % 26 + 97) + Math.random().toString(36).slice(2);
  const prev = window.onerror;
  window.onerror = function (msg) {
    if (typeof msg === 'string' && msg.includes(token)) return true;
    if (typeof prev === 'function') return prev.apply(this, arguments);
  };
  window.addEventListener('error', (e) => {
    if (typeof e.message === 'string' && e.message.includes(token)) { e.stopImmediatePropagation(); e.preventDefault(); }
  }, true);
  return {
    abort() {
      const e = new ReferenceError(token);
      (abortToken.made = abortToken.made || new WeakSet()).add(e);
      throw e;
    }
  };
}

//# stackText.fn
function stackText() {
  const lim = Error.stackTraceLimit;
  Error.stackTraceLimit = 50;
  const raw = String(new Error().stack);
  Error.stackTraceLimit = lim;
  const page = location.href.split('#')[0].replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  // our own frames carry this address, see BUNDLE_URL in the engine crate
  return raw.split('\n').slice(1).filter((l) => !l.includes('arona://filters')).join('\n')
    .replace(new RegExp(page + ':\\d+:\\d+', 'g'), 'inlineScript')
    .replace(/<anonymous>(:\d+:\d+)?/g, 'injectedScript');
}

//# onProperty.fn
function onProperty(chain, install) {
  const parts = String(chain).split('.');
  const isObj = (v) => v !== null && (typeof v === 'object' || typeof v === 'function');
  const walk = (owner, i) => {
    const prop = parts[i];
    const d = Object.getOwnPropertyDescriptor(owner, prop);
    if (i === parts.length - 1) {
      if (!d || d.configurable) install(owner, prop);
      return;
    }
    let cur;
    try { cur = owner[prop]; } catch (e) { return; }
    if (isObj(cur)) { walk(cur, i + 1); return; }
    if (d && !d.configurable) return;
    let val = cur;
    try {
      Object.defineProperty(owner, prop, {
        configurable: true,
        enumerable: d ? d.enumerable : true,
        get() { return d && d.get ? d.get.call(this) : val; },
        set(v) {
          if (d && d.set) d.set.call(this, v);
          else if (!d || d.writable) val = v;
          if (isObj(v)) { try { walk(v, i + 1); } catch (e) {} }
        }
      });
    } catch (e) {}
  };
  walk(window, 0);
}

//# proxyCall.fn
//# deps abortToken.fn
function proxyCall(path, handler) {
  const parts = String(path).split('.');
  const prop = parts.pop();
  let owner = window;
  for (const p of parts) {
    if (owner === null || owner === undefined) return;
    owner = owner[p];
  }
  if (owner === null || owner === undefined) return;
  const target = owner[prop];
  if (typeof target !== 'function') return;
  let busy = false;
  const run = (t, thisArg, args, isNew, nt) => {
    const orig = () => (isNew ? Reflect.construct(t, args, nt) : Reflect.apply(t, thisArg, args));
    // the handler itself may use the function it wraps
    if (busy) return orig();
    let called = false, failed = null, res;
    const call = () => {
      called = true;
      busy = false;
      try { return (res = orig()); }
      catch (e) { failed = { e }; throw e; }
      finally { busy = true; }
    };
    busy = true;
    try {
      return handler({ target: t, thisArg, args, isNew, call });
    } catch (e) {
      const made = abortToken.made;
      if ((failed && failed.e === e) || (made && made.has(e))) throw e;
      return called ? res : call();
    } finally { busy = false; }
  };
  const proxy = new Proxy(target, {
    apply(t, thisArg, args) { return run(t, thisArg, args, false); },
    construct(t, args, nt) { return run(t, undefined, args, true, nt); }
  });
  try { owner[prop] = proxy; } catch (e) {}
  if (owner[prop] !== proxy) {
    try { Object.defineProperty(owner, prop, { value: proxy, configurable: true, writable: true }); } catch (e) {}
  }
}

//# absUrl.fn
function absUrl(u) {
  try { return new URL(String(u), location.href).href; } catch (e) { return String(u); }
}

//# fnSource.fn
function fnSource(f) {
  try {
    const ts = Function.prototype.toString;
    if (typeof f === 'function') return ts.call(f);
    if (f && typeof f.handleEvent === 'function') return ts.call(f.handleEvent);
    return String(f);
  } catch (e) { return ''; }
}

//# argPairs.fn
function argPairs(list) {
  const o = Object.create(null);
  for (let i = 0; i + 1 < list.length; i += 2) o[list[i]] = list[i + 1];
  return o;
}

//# findProperty.fn
function findProperty(owner, prop) {
  // document.createElement and most others sit on a prototype, not on the object itself
  for (let o = owner; o !== null && o !== undefined; o = Object.getPrototypeOf(o)) {
    const d = Object.getOwnPropertyDescriptor(o, prop);
    if (d) return d;
  }
}

//# once.fn
function once(check) {
  // the check may itself use the property that is being watched
  let busy = false;
  return () => {
    if (busy) return false;
    busy = true;
    try { return check(); } finally { busy = false; }
  };
}

//# abortOnAccess.fn
//# deps abortToken.fn findProperty.fn once.fn onProperty.fn
function abortOnAccess(chain, check) {
  const token = abortToken();
  const shouldAbort = once(check);
  onProperty(chain, (owner, prop) => {
    const d = findProperty(owner, prop);
    let v = d ? d.value : undefined;
    try {
      Object.defineProperty(owner, prop, {
        configurable: true,
        enumerable: d ? d.enumerable : true,
        get() {
          if (shouldAbort()) token.abort();
          return d && d.get ? d.get.call(this) : v;
        },
        set(x) {
          if (shouldAbort()) token.abort();
          if (d && d.set) d.set.call(this, x);
          else if (!d || d.writable) v = x;
        }
      });
    } catch (e) {}
  });
}

//# abort-on-property-read.js aopr.js
//# deps abortToken.fn onProperty.fn
function abortOnPropertyRead(chain = '') {
  if (!chain) return;
  const token = abortToken();
  onProperty(chain, (owner, prop) => {
    try { Object.defineProperty(owner, prop, { configurable: true, get() { token.abort(); }, set() {} }); } catch (e) {}
  });
}

//# abort-on-property-write.js aopw.js
//# deps abortToken.fn findProperty.fn onProperty.fn
function abortOnPropertyWrite(chain = '') {
  if (!chain) return;
  const token = abortToken();
  onProperty(chain, (owner, prop) => {
    const d = findProperty(owner, prop);
    try {
      Object.defineProperty(owner, prop, {
        configurable: true,
        get() { return d && (d.get ? d.get.call(this) : d.value); },
        set() { token.abort(); }
      });
    } catch (e) {}
  });
}

//# abort-current-script.js acs.js abort-current-inline-script.js acis.js
//# deps abortOnAccess.fn matcher.fn
function abortCurrentScript(chain = '', needle = '', context = '') {
  if (!chain) return;
  const test = matcher(needle), ctx = matcher(context);
  abortOnAccess(chain, () => {
    const s = document.currentScript;
    if (!s || s.tagName !== 'SCRIPT') return false;
    let code = s.textContent;
    const m = /^data:([^,]*),([\s\S]*)$/i.exec(s.src);
    if (m) {
      try { code = /;base64$/i.test(m[1]) ? atob(m[2]) : decodeURIComponent(m[2]); } catch (e) {}
    }
    return test(code) && (!context || ctx(s.src));
  });
}

//# abort-on-stack-trace.js aost.js
//# deps abortOnAccess.fn matcher.fn stackText.fn
function abortOnStackTrace(chain = '', stackPattern = '') {
  if (!chain) return;
  const test = matcher(stackPattern);
  abortOnAccess(chain, () => test(stackText()));
}

//# constValue.fn
function constValue(raw, trusted) {
  const s = String(raw);
  if (trusted) {
    const js = s.startsWith('json:');
    if (js || /^\s*\{\s*"value"\s*:/.test(s)) {
      try { const o = JSON.parse(js ? s.slice(5) : s); return { v: js ? o : o.value }; } catch (e) { return null; }
    }
  }
  const k = {
    undefined: undefined, false: false, true: true, null: null,
    yes: 'yes', no: 'no', on: 'on', off: 'off', "''": '', '': '',
    emptyObj: {}, emptyArr: [],
    noopFunc: () => {}, trueFunc: () => true, falseFunc: () => false,
    throwFunc: () => { throw new Error(); },
    noopCallbackFunc: () => () => {},
    noopPromiseResolve: () => Promise.resolve(typeof Response === 'function' ? new Response('{}') : {}),
    noopPromiseReject: () => Promise.reject(new Error())
  };
  if (Object.prototype.hasOwnProperty.call(k, s)) return { v: k[s] };
  if (/^[-+]?(\d+\.?\d*|\.\d+)$/.test(s)) {
    const n = Number(s);
    return trusted || Math.abs(n) <= 32767 ? { v: n } : null;
  }
  return trusted ? { v: s } : null;
}

//# defineConstant.fn
//# deps matcher.fn once.fn onProperty.fn runAt.fn stackText.fn
function defineConstant(chain, c, extra) {
  let state = '', as = '', stack = '';
  for (let i = 0; i < extra.length; i++) {
    const k = extra[i];
    if (k === 'runAt' && i + 1 < extra.length) state = extra[++i];
    else if (k === 'as' && i + 1 < extra.length) as = extra[++i];
    else if (/^(interactive|complete|loading|asap|end|idle)$/.test(k)) state = k;
    else if (k) stack = k;
  }
  const x = c.v;
  let v = x;
  if (as === 'function') v = () => x;
  else if (as === 'callback') v = () => () => x;
  else if (as === 'resolved') v = () => Promise.resolve(x);
  else if (as === 'rejected') v = () => Promise.reject(x);
  const from = matcher(stack), here = stack ? once(() => from(stackText())) : null;
  const go = () => onProperty(chain, (owner, prop) => {
    let cur;
    try { cur = owner[prop]; } catch (e) { return; }
    if (cur !== undefined && cur !== null && typeof cur !== typeof v) return;
    const d = Object.getOwnPropertyDescriptor(owner, prop);
    try {
      Object.defineProperty(owner, prop, {
        configurable: true,
        enumerable: d ? d.enumerable : true,
        get() { return here && !here() ? cur : v; },
        set() {}
      });
    } catch (e) {}
  });
  if (state) runAt(go, state); else go();
}

//# set-constant.js set.js
//# deps constValue.fn defineConstant.fn
function setConstant(chain = '', value, ...extra) {
  if (!chain || value === undefined) return;
  const c = constValue(value, false);
  if (c) defineConstant(chain, c, extra);
}

//# trusted-set-constant.js trusted-set.js
//# trusted
//# deps constValue.fn defineConstant.fn
function trustedSetConstant(chain = '', value, ...extra) {
  if (!chain || value === undefined) return;
  const c = constValue(value, true);
  if (c) defineConstant(chain, c, extra);
}

//# timerHook.fn
//# deps matcher.fn proxyCall.fn fnSource.fn
function timerHook(name, needle, delay, boost) {
  const test = matcher(needle);
  let neg = false, s = String(delay || '');
  if (s.startsWith('!')) { neg = true; s = s.slice(1); }
  const m = /^(\d+(?:\.\d+)?)-(\d+(?:\.\d+)?)$/.exec(s);
  const lo = m ? +m[1] : +s, hi = m ? +m[2] : lo;
  const anyDelay = s === '' || s === '*';
  proxyCall(name, (ctx) => {
    const d = Number(ctx.args[1]) || 0;
    if ((test.all || test(fnSource(ctx.args[0]))) && (anyDelay || ((d >= lo && d <= hi) !== neg))) {
      if (boost === undefined) ctx.args[0] = () => {};
      else ctx.args[1] = d * boost;
    }
    return ctx.call();
  });
}

//# no-setTimeout-if.js nostif.js prevent-setTimeout.js setTimeout-defuser.js
//# deps timerHook.fn
function noSetTimeoutIf(needle = '', delay = '') {
  if (needle || delay) timerHook('setTimeout', needle, delay);
}

//# no-setInterval-if.js nosiif.js prevent-setInterval.js setInterval-defuser.js
//# deps timerHook.fn
function noSetIntervalIf(needle = '', delay = '') {
  if (needle || delay) timerHook('setInterval', needle, delay);
}

//# no-requestAnimationFrame-if.js norafif.js prevent-requestAnimationFrame.js
//# deps matcher.fn proxyCall.fn fnSource.fn
function noRequestAnimationFrameIf(needle = '') {
  if (!needle) return;
  const test = matcher(needle);
  proxyCall('requestAnimationFrame', (ctx) => {
    if (test(fnSource(ctx.args[0]))) ctx.args[0] = () => {};
    return ctx.call();
  });
}

//# adjust-setTimeout.js nano-setTimeout-booster.js nano-stb.js
//# deps timerHook.fn
function adjustSetTimeout(needle = '', delay = '1000', boost = '0.05') {
  const b = parseFloat(boost);
  timerHook('setTimeout', needle, delay || '1000', isNaN(b) ? 0.05 : Math.min(50, Math.max(0.001, b)));
}

//# adjust-setInterval.js nano-setInterval-booster.js nano-sib.js
//# deps timerHook.fn
function adjustSetInterval(needle = '', delay = '1000', boost = '0.05') {
  const b = parseFloat(boost);
  timerHook('setInterval', needle, delay || '1000', isNaN(b) ? 0.05 : Math.min(50, Math.max(0.001, b)));
}

//# addEventListener-defuser.js aeld.js prevent-addEventListener.js
//# deps matcher.fn proxyCall.fn runAt.fn fnSource.fn argPairs.fn
function addEventListenerDefuser(typePattern = '', handlerPattern = '', ...extra) {
  if (!typePattern && !handlerPattern) return;
  const a = argPairs(extra);
  const tt = matcher(typePattern), ht = matcher(handlerPattern);
  const el = a.elements;
  const onEl = (t) => {
    if (!el) return true;
    if (el === 'window') return t === window;
    if (el === 'document') return t === document;
    try { return !!(t && t.matches && t.matches(el)); } catch (e) { return false; }
  };
  const install = () => proxyCall('EventTarget.prototype.addEventListener', (ctx) => {
    if (onEl(ctx.thisArg) && tt(String(ctx.args[0])) && (ht.all || ht(fnSource(ctx.args[1])))) return;
    return ctx.call();
  });
  if (a.runAt) runAt(install, a.runAt); else install();
}

//# no-window-open-if.js nowoif.js prevent-window-open.js window.open-defuser.js
//# deps matcher.fn proxyCall.fn
function noWindowOpenIf(pattern = '', delay = '', decoy = '') {
  let inv = false;
  if (pattern === '0' || pattern === '1') { inv = pattern === '0'; pattern = delay; }
  const test = matcher(pattern);
  // ponytail: delay and decoy are accepted but not used
  const fake = () => new Proxy(function () {}, {
    get(t, k) {
      if (k === 'closed') return false;
      if (k === 'then') return undefined;
      if (k === Symbol.toPrimitive) return () => '';
      if (k === 'document' || k === 'location') return fake();
      return function () {};
    },
    set() { return true; },
    apply() {}
  });
  proxyCall('open', (ctx) => (test(String(ctx.args[0] === undefined ? '' : ctx.args[0])) !== inv ? fake() : ctx.call()));
}

//# propsMatcher.fn
//# deps matcher.fn
function propsMatcher(props) {
  const conds = [];
  let s = String(props || '').trim();
  const re = /^(?:(url|method|body|mode|credentials|cache|redirect|referrer):)?(!?\/.+?\/[a-z]*(?=\s|$)|\S*)\s*/;
  while (s) {
    const m = re.exec(s);
    if (!m || !m[0]) break;
    conds.push([m[1] || 'url', matcher(m[2])]);
    s = s.slice(m[0].length);
  }
  return (info) => conds.every(([k, t]) => t(String(info[k] === undefined || info[k] === null ? '' : info[k])));
}

//# fetchInfo.fn
//# deps absUrl.fn
function fetchInfo(args) {
  const input = args[0];
  const o = args[1] && typeof args[1] === 'object' ? args[1] : {};
  const req = input !== null && typeof input === 'object' && typeof input.url === 'string' ? input : {};
  const b = o.body;
  return {
    url: absUrl(req.url !== undefined ? req.url : input),
    method: String(o.method || req.method || 'GET').toUpperCase(),
    body: typeof b === 'string' ? b : (typeof URLSearchParams === 'function' && b instanceof URLSearchParams ? String(b) : ''),
    mode: o.mode || req.mode,
    credentials: o.credentials || req.credentials,
    cache: o.cache || req.cache,
    redirect: o.redirect || req.redirect,
    referrer: o.referrer !== undefined ? o.referrer : req.referrer
  };
}

//# fakeBody.fn
function fakeBody(spec, trusted) {
  const s = String(spec || '');
  if (s === '' || s === 'emptyStr') return '';
  if (s === 'emptyObj') return '{}';
  if (s === 'emptyArr') return '[]';
  const rnd = (n) => {
    let r = '';
    while (r.length < n) r += Math.random().toString(36).slice(2);
    return r.slice(0, n);
  };
  if (s === 'true') return rnd(10);
  const m = /^length:(\d+)(?:-(\d+))?$/.exec(s);
  if (m) {
    const a = +m[1], b = m[2] ? +m[2] : a;
    const lo = Math.min(a, b), hi = Math.max(a, b);
    return rnd(Math.min(500000, lo + Math.floor(Math.random() * (hi - lo + 1))));
  }
  return trusted ? s : '';
}

//# fetchDefuse.fn
//# deps proxyCall.fn propsMatcher.fn fetchInfo.fn fakeBody.fn
function fetchDefuse(props, body, type, init, trusted) {
  if (!props) return;
  const ok = propsMatcher(props);
  let extra = {};
  if (init) { try { extra = JSON.parse(init); } catch (e) { return; } }
  proxyCall('fetch', (ctx) => {
    const info = fetchInfo(ctx.args);
    if (!ok(info)) return ctx.call();
    const r = new Response(fakeBody(body, trusted), Object.assign({ status: 200, statusText: 'OK' }, extra));
    try { Object.defineProperty(r, 'url', { value: info.url }); } catch (e) {}
    if (type) { try { Object.defineProperty(r, 'type', { value: type }); } catch (e) {} }
    return Promise.resolve(r);
  });
}

//# no-fetch-if.js nofif.js prevent-fetch.js
//# deps fetchDefuse.fn
function noFetchIf(props = '', body = '', type = '') {
  fetchDefuse(props, body, type, '', false);
}

//# trusted-prevent-fetch.js
//# trusted
//# deps fetchDefuse.fn
function trustedPreventFetch(props = '', body = '', init = '') {
  fetchDefuse(props, body, '', init, true);
}

//# xhrDefuse.fn
//# deps proxyCall.fn propsMatcher.fn absUrl.fn fakeBody.fn
function xhrDefuse(props, body, trusted) {
  if (typeof XMLHttpRequest !== 'function' || !props) return;
  const ok = propsMatcher(props);
  const st = new WeakMap();
  proxyCall('XMLHttpRequest.prototype.open', (ctx) => {
    st.set(ctx.thisArg, { method: String(ctx.args[0]).toUpperCase(), url: absUrl(ctx.args[1]), body: '' });
    return ctx.call();
  });
  proxyCall('XMLHttpRequest.prototype.send', (ctx) => {
    const x = ctx.thisArg, s = st.get(x);
    if (!s) return ctx.call();
    s.body = typeof ctx.args[0] === 'string' ? ctx.args[0] : '';
    if (!ok(s)) return ctx.call();
    const b = fakeBody(body, trusted);
    const h = { 'content-type': /^\s*[[{]/.test(b) ? 'application/json' : 'text/plain; charset=utf-8', 'content-length': String(b.length) };
    const def = (k, v) => Object.defineProperty(x, k, { configurable: true, value: v });
    const get = (k, f) => Object.defineProperty(x, k, { configurable: true, get: f });
    get('readyState', () => 4);
    get('status', () => 200);
    get('statusText', () => 'OK');
    get('responseURL', () => s.url);
    get('responseText', () => b);
    get('responseXML', () => (x.responseType === 'document' ? new DOMParser().parseFromString(b, 'text/html') : null));
    get('response', () => {
      switch (x.responseType) {
        case 'json': try { return JSON.parse(b); } catch (e) { return null; }
        case 'document': return new DOMParser().parseFromString(b, 'text/html');
        case 'arraybuffer': return new TextEncoder().encode(b).buffer;
        case 'blob': return new Blob([b]);
        default: return b;
      }
    });
    def('getResponseHeader', (n) => { const v = h[String(n).toLowerCase()]; return v === undefined ? null : v; });
    def('getAllResponseHeaders', () => Object.keys(h).map((k) => k + ': ' + h[k] + '\r\n').join(''));
    setTimeout(() => {
      for (const t of ['readystatechange', 'load', 'loadend']) {
        try { x.dispatchEvent(typeof ProgressEvent === 'function' ? new ProgressEvent(t) : new Event(t)); } catch (e) {}
      }
    }, 0);
  });
}

//# no-xhr-if.js noxif.js prevent-xhr.js
//# deps xhrDefuse.fn
function noXhrIf(props = '', body = '') {
  xhrDefuse(props, body, false);
}

//# trusted-prevent-xhr.js
//# trusted
//# deps xhrDefuse.fn
function trustedPreventXhr(props = '', body = '') {
  xhrDefuse(props, body, true);
}

//# noeval.js silent-noeval.js
//# deps proxyCall.fn
function noeval() {
  proxyCall('eval', () => undefined);
}

//# noeval-if.js prevent-eval-if.js
//# deps matcher.fn proxyCall.fn
function noevalIf(pattern = '') {
  if (!pattern) return;
  const test = matcher(pattern);
  proxyCall('eval', (ctx) => (test(String(ctx.args[0])) ? undefined : ctx.call()));
}

//# nowebrtc.js
//# deps proxyCall.fn
function nowebrtc() {
  const fake = () => {
    const noop = () => {}, p = () => Promise.resolve();
    return {
      close: noop, addEventListener: noop, removeEventListener: noop,
      createDataChannel: () => ({ close: noop, send: noop, addEventListener: noop }),
      createOffer: p, createAnswer: p, setLocalDescription: p, setRemoteDescription: p, addIceCandidate: p,
      getStats: () => Promise.resolve(new Map()), localDescription: null, remoteDescription: null
    };
  };
  for (const n of ['RTCPeerConnection', 'webkitRTCPeerConnection']) proxyCall(n, (ctx) => (ctx.isNew ? fake() : ctx.call()));
}

//# prevent-bab.js nobab.js
//# deps proxyCall.fn
function preventBab() {
  const marks = [/String\.fromCharCode/, /charAt/, /DOMContentLoaded/, /doScroll/, /clientWidth/, /random/, /adblock|babasbm|blockadblock/i];
  proxyCall('eval', (ctx) => {
    const c = ctx.args[0];
    return typeof c === 'string' && marks.every((r) => r.test(c)) ? undefined : ctx.call();
  });
  for (const n of ['setTimeout', 'setInterval']) {
    proxyCall(n, (ctx) => {
      if (typeof ctx.args[0] === 'string' && ctx.args[0].includes('bab_elementid')) ctx.args[0] = () => {};
      return ctx.call();
    });
  }
}

//# nofab.js prevent-fab-3.2.0.js fuckadblock.js-3.2.0.js
function nofab() {
  class Fab {
    setOption() { return this; }
    check() { return this; }
    emitEvent() { return this; }
    clearEvent() { return this; }
    onDetected() { return this; }
    onNotDetected(cb) { if (typeof cb === 'function') cb(); return this; }
    on(detected, cb) { if (!detected && typeof cb === 'function') cb(); return this; }
  }
  const put = (n, v) => { try { Object.defineProperty(window, n, { value: v, configurable: true, writable: true }); } catch (e) {} };
  for (const n of ['FuckAdBlock', 'BlockAdBlock', 'SniffAdBlock']) {
    const C = class extends Fab {};
    try { Object.defineProperty(C, 'name', { value: n }); } catch (e) {}
    put(n, C);
    put(n[0].toLowerCase() + n.slice(1), new C());
  }
}

//# jsonPrune.fn
function jsonPruneFn(paths, required) {
  const split = (s) => String(s || '').split(/\s+/).filter(Boolean).map((p) => p.split('.').filter(Boolean));
  const P = split(paths), R = split(required);
  const isObj = (v) => v !== null && typeof v === 'object';
  const has = Object.prototype.hasOwnProperty;
  const drop = (node, k) => { if (Array.isArray(node)) node.splice(+k, 1); else delete node[k]; };
  // del=false: does the chain exist. del=true: delete what it reaches and say if anything was there.
  const visit = (node, parts, i, del) => {
    if (i === parts.length) return true;
    if (!isObj(node)) return false;
    const t = parts[i], last = i === parts.length - 1, arr = Array.isArray(node);
    let hit = false;
    if (t === '[-]' || t === '{-}') {
      const keys = Object.keys(node);
      for (let n = keys.length - 1; n >= 0; n--) {
        if (!visit(node[keys[n]], parts, i + 1, false)) continue;
        hit = true;
        if (!del) return true;
        drop(node, keys[n]);
      }
      return hit;
    }
    if (t === '*' || t === '[]' || t === '{}') {
      if (last) {
        const keys = Object.keys(node);
        if (del) { if (arr) node.length = 0; else for (const k of keys) delete node[k]; }
        return keys.length > 0;
      }
      for (const k of Object.keys(node)) {
        if (visit(node[k], parts, i + 1, del)) { hit = true; if (!del) return true; }
      }
      return hit;
    }
    if (arr && !/^\d+$/.test(t)) {
      for (const el of node) {
        if (visit(el, parts, i, del)) { hit = true; if (!del) return true; }
      }
      return hit;
    }
    if (!has.call(node, t)) return false;
    if (last) { if (del) drop(node, t); return true; }
    return visit(node[t], parts, i + 1, del);
  };
  const prune = (root) => {
    if (!isObj(root)) return false;
    for (const r of R) if (!visit(root, r, 0, false)) return false;
    let changed = false;
    for (const p of P) if (visit(root, p, 0, true)) changed = true;
    return changed;
  };
  prune.n = P.length;
  return prune;
}

//# jsonPath.fn
//# deps matcher.fn
function jsonPathFn(expr) {
  const s = String(expr || '');
  let i = 0;
  const steps = [];
  const NAME = /^(?:\*|(?:[^.\[\]=+!<>^$*]|\$(?!=))+)/;
  const name = () => {
    const m = NAME.exec(s.slice(i));
    if (!m) return '';
    i += m[0].length;
    return m[0];
  };
  const filter = () => {
    const path = [];
    while (s[i] === '.') { i++; path.push(name()); }
    if (s[i] === ']') { i++; return { t: 'f', path }; }
    const m = /^(==|!=|\^=|\$=|\*=|<=|>=|<|>|=)/.exec(s.slice(i));
    if (!m) return null;
    const op = m[1];
    i += op.length;
    const start = i;
    if (op === '=') {
      if (s[i] !== '/') return null;
      let cls = false;
      for (i++; i < s.length; i++) {
        const c = s[i];
        if (c === '\\') i++;
        else if (c === '[') cls = true;
        else if (c === ']') cls = false;
        else if (c === '/' && !cls) break;
      }
      for (i++; /[a-z]/.test(s[i] || ''); i++);
      if (s[i] !== ']') return null;
      const f = { t: 'f', path, op, test: matcher(s.slice(start, i)) };
      i++;
      return f;
    }
    let depth = 0;
    for (; i < s.length; i++) {
      const c = s[i];
      if (c === '"') { for (i++; i < s.length && s[i] !== '"'; i++) if (s[i] === '\\') i++; }
      else if (c === '[' || c === '{') depth++;
      else if (c === '}') depth--;
      else if (c === ']') { if (depth === 0) break; depth--; }
    }
    if (s[i] !== ']') return null;
    let lit;
    try { lit = JSON.parse(s.slice(start, i)); } catch (e) { return null; }
    i++;
    return { t: 'f', path, op, lit };
  };
  if (s[i] === '$') i++;
  while (i < s.length) {
    if (s[i] === '.') {
      if (s[i + 1] === '.') { i += 2; steps.push({ t: 'd', k: name() }); }
      else {
        i++;
        const k = name();
        if (!k) return null;
        steps.push(k === '*' ? { t: 'a' } : { t: 'k', k });
      }
    } else if (s[i] === '[' && s[i + 1] === '?') {
      i += 2;
      const f = filter();
      if (!f) return null;
      steps.push(f);
    } else break;
  }
  const rest = s.slice(i);
  let mode = 'del', arg;
  try {
    let m;
    if (rest === '') mode = 'del';
    else if (rest.startsWith('+=')) { mode = 'merge'; arg = rest.slice(2); JSON.parse(arg); }
    else if ((m = /^=repl\(([\s\S]*)\)$/.exec(rest))) {
      mode = 'repl';
      const o = JSON.parse(m[1]);
      let src = String(o.regex), fl = o.flags || '';
      const q = /^\/([\s\S]+)\/([a-z]*)$/.exec(src);
      if (q) { src = q[1]; fl = fl || q[2]; }
      const re = new RegExp(src, fl), rep = String(o.replacement === undefined ? '' : o.replacement);
      arg = (v) => v.replace(re, rep);
    }
    else if (rest[0] === '=') { mode = 'set'; arg = rest.slice(1); JSON.parse(arg); }
    else return null;
  } catch (e) { return null; }
  const has = Object.prototype.hasOwnProperty;
  const isObj = (v) => v !== null && typeof v === 'object';
  const kids = (v) => (isObj(v) ? Object.keys(v).map((k) => ({ p: v, k, v: v[k] })) : []);
  const reach = (v, path, n) => {
    if (n === path.length) return [v];
    if (!isObj(v)) return [];
    const k = path[n];
    if (k === '*') return Object.values(v).flatMap((c) => reach(c, path, n + 1));
    return has.call(v, k) ? reach(v[k], path, n + 1) : [];
  };
  const eq = (a, b) => a === b || (isObj(a) && isObj(b) && JSON.stringify(a) === JSON.stringify(b));
  const cmp = (st, x) => {
    const l = st.lit, str = typeof x === 'string' && typeof l === 'string', same = typeof x === typeof l;
    switch (st.op) {
      case '==': return eq(x, l);
      case '!=': return !eq(x, l);
      case '^=': return str && x.startsWith(l);
      case '$=': return str && x.endsWith(l);
      case '*=': return str && x.includes(l);
      case '<': return same && x < l;
      case '>': return same && x > l;
      case '<=': return same && x <= l;
      case '>=': return same && x >= l;
      default: return typeof x === 'string' && st.test(x);
    }
  };
  const holds = (st, v) => {
    const vals = reach(v, st.path, 0);
    return st.op ? vals.some((x) => cmp(st, x)) : vals.length > 0;
  };
  const run = (refs, st) => {
    const out = [];
    for (const r of refs) {
      const v = r.v;
      if (st.t === 'k') {
        if (isObj(v) && has.call(v, st.k)) out.push({ p: v, k: st.k, v: v[st.k] });
      } else if (st.t === 'a') {
        for (const c of kids(v)) out.push(c);
      } else if (st.t === 'd') {
        const any = st.k === '' || st.k === '*';
        const walk = (n) => {
          if (!isObj(n)) return;
          if (any) for (const c of kids(n)) out.push(c);
          else if (has.call(n, st.k)) out.push({ p: n, k: st.k, v: n[st.k] });
          for (const c of Object.values(n)) walk(c);
        };
        walk(v);
      } else if (Array.isArray(v)) {
        v.forEach((e, k) => { if (holds(st, e)) out.push({ p: v, k, v: e }); });
      } else if (holds(st, v)) out.push(r);
    }
    return out;
  };
  return (root) => {
    let refs = [{ p: null, k: null, v: root }];
    for (const st of steps) {
      refs = run(refs, st);
      if (!refs.length) return false;
    }
    let changed = false;
    const seen = new Map();
    for (let n = refs.length - 1; n >= 0; n--) {
      const { p, k, v } = refs[n];
      if (p === null) continue;
      let ks = seen.get(p);
      if (!ks) seen.set(p, (ks = new Set()));
      if (ks.has(String(k))) continue;
      ks.add(String(k));
      if (mode === 'del') { if (Array.isArray(p)) p.splice(+k, 1); else delete p[k]; changed = true; }
      else if (mode === 'set') { p[k] = JSON.parse(arg); changed = true; }
      else if (mode === 'merge') {
        if (isObj(v) && !Array.isArray(v)) { Object.assign(v, JSON.parse(arg)); changed = true; }
      } else if (typeof v === 'string') {
        const o = arg(v);
        if (o !== v) { p[k] = o; changed = true; }
      }
    }
    return changed;
  };
}

//# editJsonText.fn
//# deps matcher.fn
function editJsonText(edit, jsonl, matches) {
  const t = matches ? matcher(matches) : null;
  return (text) => {
    if (typeof text !== 'string' || (t && !t(text))) return null;
    let changed = false;
    const one = (s) => {
      try {
        const o = JSON.parse(s);
        if (edit(o)) { changed = true; return JSON.stringify(o); }
      } catch (e) {}
      return s;
    };
    const out = jsonl ? text.split('\n').map(one).join('\n') : one(text);
    return changed ? out : null;
  };
}

//# fetchRewrite.fn
//# deps proxyCall.fn fetchInfo.fn
function fetchRewrite(ok, rewrite) {
  // ponytail: no content-type check, the request condition has to keep this off binary downloads
  proxyCall('fetch', (ctx) => {
    let hit = false;
    try { hit = ok(fetchInfo(ctx.args)); } catch (e) {}
    const p = ctx.call();
    if (!hit) return p;
    return p.then(async (res) => {
      try {
        if (!res || res.type === 'opaque' || res.status === 0) return res;
        const out = rewrite(await res.clone().text());
        if (out === null || out === undefined) return res;
        const h = new Headers(res.headers);
        h.delete('content-length');
        h.delete('content-encoding');
        const r = new Response(out, { status: res.status, statusText: res.statusText, headers: h });
        try { Object.defineProperty(r, 'url', { value: res.url }); } catch (e) {}
        return r;
      } catch (e) { return res; }
    });
  });
}

//# xhrRewrite.fn
//# deps proxyCall.fn absUrl.fn
function xhrRewrite(ok, rewrite) {
  if (typeof XMLHttpRequest !== 'function') return;
  const P = XMLHttpRequest.prototype;
  const st = new WeakMap();
  proxyCall('XMLHttpRequest.prototype.open', (ctx) => {
    st.set(ctx.thisArg, { method: String(ctx.args[0]).toUpperCase(), url: absUrl(ctx.args[1]), body: '', hit: false });
    return ctx.call();
  });
  proxyCall('XMLHttpRequest.prototype.send', (ctx) => {
    const s = st.get(ctx.thisArg);
    if (s) {
      s.body = typeof ctx.args[0] === 'string' ? ctx.args[0] : '';
      s.hit = !!ok(s);
    }
    return ctx.call();
  });
  const patch = (name, fix) => {
    const d = Object.getOwnPropertyDescriptor(P, name);
    if (!d || !d.get) return;
    Object.defineProperty(P, name, {
      configurable: true,
      enumerable: d.enumerable,
      get: new Proxy(d.get, {
        apply(g, th, a) {
          const v = Reflect.apply(g, th, a);
          const s = st.get(th);
          if (!s || !s.hit || th.readyState !== 4 || v === null || v === undefined || v === '') return v;
          try { return fix(v, s, th); } catch (e) { return v; }
        }
      })
    });
  };
  const text = (v, s) => {
    if (typeof v !== 'string') return v;
    if (s.raw !== v) { s.raw = v; const o = rewrite(v); s.out = o === null || o === undefined ? v : o; }
    return s.out;
  };
  const doc = (v, s) => {
    if (s.draw !== v) {
      s.draw = v;
      const o = rewrite(new XMLSerializer().serializeToString(v));
      s.dout = o === null || o === undefined ? v : new DOMParser().parseFromString(o, v.contentType || 'text/xml');
    }
    return s.dout;
  };
  patch('responseText', text);
  patch('responseXML', doc);
  patch('response', (v, s, x) => {
    const t = x.responseType;
    if (t === '' || t === 'text') return text(v, s);
    if (t === 'document') return doc(v, s);
    if (t === 'json') {
      if (s.jraw !== v) { s.jraw = v; const o = rewrite(JSON.stringify(v)); s.jout = o === null || o === undefined ? v : JSON.parse(o); }
      return s.jout;
    }
    return v;
  });
}

//# json-prune.js
//# deps jsonPrune.fn proxyCall.fn matcher.fn stackText.fn argPairs.fn
function jsonPrune(paths = '', required = '', ...extra) {
  const prune = jsonPruneFn(paths, required);
  if (!prune.n) return;
  const a = argPairs(extra);
  const stack = a.stack ? matcher(a.stack) : null;
  proxyCall('JSON.parse', (ctx) => {
    const r = ctx.call();
    if (!stack || stack(stackText())) prune(r);
    return r;
  });
  proxyCall('Response.prototype.json', (ctx) => {
    const go = !stack || stack(stackText());
    return ctx.call().then((r) => { if (go) prune(r); return r; });
  });
}

//# json-prune-fetch-response.js
//# deps jsonPrune.fn editJsonText.fn fetchRewrite.fn propsMatcher.fn argPairs.fn
function jsonPruneFetchResponse(paths = '', required = '', ...extra) {
  const prune = jsonPruneFn(paths, required);
  if (!prune.n) return;
  const a = argPairs(extra);
  fetchRewrite(propsMatcher(a.propsToMatch !== undefined ? a.propsToMatch : extra[0]), editJsonText(prune, false, ''));
}

//# json-prune-xhr-response.js
//# deps jsonPrune.fn editJsonText.fn xhrRewrite.fn propsMatcher.fn argPairs.fn
function jsonPruneXhrResponse(paths = '', required = '', ...extra) {
  const prune = jsonPruneFn(paths, required);
  if (!prune.n) return;
  const a = argPairs(extra);
  xhrRewrite(propsMatcher(a.propsToMatch !== undefined ? a.propsToMatch : extra[0]), editJsonText(prune, false, ''));
}

//# json-edit.js
//# deps jsonPath.fn proxyCall.fn matcher.fn argPairs.fn
function jsonEdit(path = '', ...extra) {
  const edit = jsonPathFn(path);
  if (!edit) return;
  const a = argPairs(extra);
  const t = a.matches ? matcher(a.matches) : null;
  proxyCall('JSON.parse', (ctx) => {
    const r = ctx.call();
    if (!t || t(String(ctx.args[0]))) edit(r);
    return r;
  });
  // ponytail: Response.json() has no raw text, so it is only hooked without a matches pattern
  if (!t) proxyCall('Response.prototype.json', (ctx) => ctx.call().then((r) => { edit(r); return r; }));
}

//# json-edit-fetch-response.js
//# deps jsonPath.fn editJsonText.fn fetchRewrite.fn propsMatcher.fn argPairs.fn
function jsonEditFetchResponse(path = '', ...extra) {
  const edit = jsonPathFn(path);
  if (!edit) return;
  const a = argPairs(extra);
  fetchRewrite(propsMatcher(a.propsToMatch), editJsonText(edit, false, a.matches));
}

//# json-edit-xhr-response.js
//# deps jsonPath.fn editJsonText.fn xhrRewrite.fn propsMatcher.fn argPairs.fn
function jsonEditXhrResponse(path = '', ...extra) {
  const edit = jsonPathFn(path);
  if (!edit) return;
  const a = argPairs(extra);
  xhrRewrite(propsMatcher(a.propsToMatch), editJsonText(edit, false, a.matches));
}

//# jsonl-edit-fetch-response.js
//# deps jsonPath.fn editJsonText.fn fetchRewrite.fn propsMatcher.fn argPairs.fn
function jsonlEditFetchResponse(path = '', ...extra) {
  const edit = jsonPathFn(path);
  if (!edit) return;
  const a = argPairs(extra);
  fetchRewrite(propsMatcher(a.propsToMatch), editJsonText(edit, true, a.matches));
}

//# jsonl-edit-xhr-response.js
//# deps jsonPath.fn editJsonText.fn xhrRewrite.fn propsMatcher.fn argPairs.fn
function jsonlEditXhrResponse(path = '', ...extra) {
  const edit = jsonPathFn(path);
  if (!edit) return;
  const a = argPairs(extra);
  xhrRewrite(propsMatcher(a.propsToMatch), editJsonText(edit, true, a.matches));
}

//# json-edit-fetch-request.js
//# deps jsonPath.fn editJsonText.fn proxyCall.fn fetchInfo.fn propsMatcher.fn argPairs.fn
function jsonEditFetchRequest(path = '', ...extra) {
  const edit = jsonPathFn(path);
  if (!edit) return;
  const a = argPairs(extra);
  const ok = propsMatcher(a.propsToMatch), rw = editJsonText(edit, false, a.matches);
  // ponytail: only a string body in the init object, not the body of a Request object
  proxyCall('fetch', (ctx) => {
    const init = ctx.args[1];
    if (init && typeof init.body === 'string' && ok(fetchInfo(ctx.args))) {
      const out = rw(init.body);
      if (out !== null) ctx.args[1] = Object.assign({}, init, { body: out });
    }
    return ctx.call();
  });
}

//# trusted-edit-inbound-object.js
//# trusted
//# deps jsonPath.fn proxyCall.fn
function trustedEditInboundObject(functionPath = '', argIndex = '0', path = '') {
  const edit = jsonPathFn(path);
  if (!edit || !functionPath) return;
  const i = parseInt(argIndex, 10) || 0;
  proxyCall(functionPath, (ctx) => {
    const v = ctx.args[i];
    if (v !== null && typeof v === 'object') edit(v);
    return ctx.call();
  });
}

//# xml-prune.js
//# deps matcher.fn fetchRewrite.fn xhrRewrite.fn
function xmlPrune(selector = '', guard = '', urlPattern = '') {
  if (!selector) return;
  const urlOk = matcher(urlPattern.replace(/^(!?)url:/, '$1'));
  const xpath = (g) => (g.startsWith('xpath(') && g.endsWith(')') ? g.slice(6, -1) : null);
  const evalXpath = (doc, expr) => {
    const nodes = [];
    try {
      const resolver = (prefix) => {
        const ns = doc.documentElement && doc.documentElement.lookupNamespaceURI(prefix);
        if (ns) return ns;
        if (prefix === 'vmap') return 'http://www.iab.net/videosuite/vmap';
        if (prefix === 'vast') return 'http://www.iab.net/videosuite/vast';
        return null;
      };
      const snap = doc.evaluate(expr, doc, resolver, 7, null);
      for (let i = 0; i < snap.snapshotLength; i++) nodes.push(snap.snapshotItem(i));
    } catch (e) {}
    return nodes;
  };
  const query = (doc, sel) => {
    const x = xpath(sel);
    if (x !== null) return evalXpath(doc, x);
    let nodes = [];
    try { nodes = Array.from(doc.querySelectorAll(sel)); } catch (e) {}
    if (!nodes.length && /^[\w-]+\\?:[\w-]+$/.test(sel)) {
      const q = sel.replace(/\\:/g, ':');
      try { nodes = Array.from(doc.getElementsByTagName(q)); } catch (e) {}
      if (!nodes.length) {
        try { nodes = Array.from(doc.getElementsByTagNameNS('*', q.split(':')[1])); } catch (e) {}
      }
    }
    return nodes;
  };
  const passes = (doc, raw) => {
    const neg = guard.startsWith('!');
    const g = neg ? guard.slice(1) : guard;
    if (!g) return true;
    let hit;
    if (xpath(g) === null && /^\/.+\/[dgimsuvy]*$/.test(g)) hit = matcher(g)(raw);
    else {
      hit = query(doc, g).length > 0;
      if (!hit && !/[#>+~[\].:]/.test(g) && xpath(g) === null) hit = raw.includes(g);
    }
    return neg ? !hit : hit;
  };
  const prune = (text) => {
    if (typeof text !== 'string') return null;
    const t = text.trimStart();
    if (!t.startsWith('<') || /^<!doctype\s+html|^<html[\s>]/i.test(t)) return null;
    if (typeof DOMParser !== 'function' || typeof XMLSerializer !== 'function') return null;
    const doc = new DOMParser().parseFromString(text, 'text/xml');
    if (!doc.documentElement || doc.querySelector('parsererror') || !passes(doc, text)) return null;
    let n = 0;
    for (const node of query(doc, selector)) {
      if (node.nodeType === 2 && node.ownerElement) node.ownerElement.removeAttributeNode(node);
      else if (node.parentNode) node.parentNode.removeChild(node);
      else continue;
      n++;
    }
    return n ? new XMLSerializer().serializeToString(doc) : null;
  };
  const ok = (info) => urlOk(info.url);
  fetchRewrite(ok, prune);
  xhrRewrite(ok, prune);
}

//# m3u-prune.js m3u8-prune.js
//# deps matcher.fn fetchRewrite.fn xhrRewrite.fn
function m3uPrune(pattern = '', urlPattern = '') {
  if (!pattern) return;
  const hit = matcher(pattern);
  const urlOk = urlPattern ? matcher(urlPattern.replace(/^(!?)url:/, '$1')) : (u) => /\.m3u8?(\b|[?#]|$)/i.test(u);
  const isMeta = (t) => /^#EXT-X-(BYTERANGE|PROGRAM-DATE-TIME|BITRATE)/.test(t);
  const pruneLines = (lines) => {
    const out = [];
    let changed = false;
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i], t = line.trim();
      if (t.startsWith('#EXT-X-DATERANGE') && hit(line)) { changed = true; continue; }
      if (!t.startsWith('#EXTINF')) { out.push(line); continue; }
      let end = i;
      for (let j = i + 1; j < lines.length; j++) {
        const nt = lines[j].trim();
        if (!nt) continue;
        if (nt.startsWith('#')) {
          if (isMeta(nt)) continue;
          break;
        }
        end = j;
        break;
      }
      let seg = false;
      for (let k = i; k <= end; k++) if (hit(lines[k])) { seg = true; break; }
      if (seg) changed = true;
      else for (let k = i; k <= end; k++) out.push(lines[k]);
      i = end;
    }
    return { out, changed };
  };
  const prune = (text) => {
    if (typeof text !== 'string' || !text.trimStart().startsWith('#EXTM3U')) return null;
    const eol = text.includes('\r\n') ? '\r\n' : '\n';
    const lines = text.split(/\r?\n/);
    let bodyEnd = lines.length;
    for (let i = lines.length - 1; i >= 0; i--) {
      if (lines[i].trim() === '#EXT-X-ENDLIST') { bodyEnd = i; break; }
    }
    const tail = lines.slice(bodyEnd), body = lines.slice(0, bodyEnd);
    const pre = [], blocks = [];
    let cur = null;
    for (const line of body) {
      if (line.trim() === '#EXT-X-DISCONTINUITY') {
        if (cur) blocks.push(cur);
        cur = [line];
      } else if (cur) cur.push(line);
      else pre.push(line);
    }
    if (cur) blocks.push(cur);
    let changed = false;
    const first = pruneLines(pre);
    if (first.changed) changed = true;
    const result = first.out;
    let dropLead = false;
    for (const blk of blocks) {
      if (blk.some((l) => hit(l))) { changed = true; dropLead = true; continue; }
      const kept = dropLead ? blk.slice(1) : blk;
      if (dropLead) { changed = true; dropLead = false; }
      const r = pruneLines(kept);
      if (r.changed) changed = true;
      for (const l of r.out) result.push(l);
    }
    if (tail.length) {
      const r = pruneLines(tail);
      if (r.changed) changed = true;
      for (const l of r.out) result.push(l);
    }
    return changed ? result.join(eol) : null;
  };
  const ok = (info) => urlOk(info.url);
  fetchRewrite(ok, prune);
  xhrRewrite(ok, prune);
}

//# textReplacer.fn
function textReplacer(pattern, replacement) {
  const rep = String(replacement === undefined ? '' : replacement);
  const p = pattern === undefined ? '' : String(pattern);
  if (p === '' || p === '*') return () => rep;
  const m = /^\/([\s\S]+)\/([dgimsuvy]*)$/.exec(p);
  if (m) {
    let re;
    try { re = new RegExp(m[1], m[2]); } catch (e) { return (t) => t; }
    return (t) => t.replace(re, rep);
  }
  return (t) => t.replace(p, () => rep);
}

//# trusted-replace-fetch-response.js trusted-rpfr.js
//# trusted
//# deps textReplacer.fn fetchRewrite.fn propsMatcher.fn
function trustedReplaceFetchResponse(pattern = '', replacement = '', props = '') {
  if (!pattern && !props) return;
  const rep = textReplacer(pattern, replacement);
  fetchRewrite(propsMatcher(props), (t) => { const o = rep(t); return o === t ? null : o; });
}

//# trusted-replace-xhr-response.js
//# trusted
//# deps textReplacer.fn xhrRewrite.fn propsMatcher.fn
function trustedReplaceXhrResponse(pattern = '', replacement = '', props = '') {
  if (!pattern && !props) return;
  const rep = textReplacer(pattern, replacement);
  xhrRewrite(propsMatcher(props), (t) => { const o = rep(t); return o === t ? null : o; });
}

//# trusted-replace-argument.js
//# trusted
//# deps constValue.fn proxyCall.fn matcher.fn stackText.fn argPairs.fn
function trustedReplaceArgument(functionPath = '', index = '0', value = '', ...extra) {
  if (!functionPath) return;
  const a = argPairs(extra);
  const cond = a.condition !== undefined ? matcher(a.condition) : null;
  const st = a.stack ? matcher(a.stack) : null;
  const i = parseInt(index, 10) || 0;
  let make;
  const r = /^replace:\/((?:\\.|[^\/\\])+)\/((?:\\.|[^\/\\])*)\/([a-z]*)$/.exec(value);
  if (r) {
    let re;
    try { re = new RegExp(r[1], r[3]); } catch (e) { return; }
    make = (o) => String(o).replace(re, r[2]);
  } else {
    const c = constValue(value, true);
    if (!c) return;
    make = () => c.v;
  }
  proxyCall(functionPath, (ctx) => {
    if ((!cond || cond(String(ctx.args[i]))) && (!st || st(stackText()))) ctx.args[i] = make(ctx.args[i]);
    return ctx.call();
  });
}

//# trusted-replace-outbound-text.js
//# trusted
//# deps textReplacer.fn proxyCall.fn matcher.fn stackText.fn argPairs.fn
function trustedReplaceOutboundText(functionPath = '', pattern = '', replacement = '', ...extra) {
  if (!functionPath) return;
  const a = argPairs(extra);
  const cond = a.condition !== undefined ? matcher(a.condition) : null;
  const st = a.stack ? matcher(a.stack) : null;
  const rep = textReplacer(pattern, replacement);
  proxyCall(functionPath, (ctx) => {
    const r = ctx.call();
    if (typeof r !== 'string' || (cond && !cond(r)) || (st && !st(stackText()))) return r;
    return rep(r);
  });
}

//# trusted-suppress-native-method.js
//# trusted
//# deps abortToken.fn proxyCall.fn matcher.fn stackText.fn
function trustedSuppressNativeMethod(functionPath = '', signature = '', how = 'abort', stack = '') {
  if (!functionPath || !signature) return;
  const token = abortToken();
  const st = stack ? matcher(stack) : null;
  const sigs = signature.split('|').map((p) => {
    if (p === '') return null;
    if (p.startsWith('{')) {
      try {
        const o = JSON.parse(p);
        return (a) => a !== null && typeof a === 'object' && Object.keys(o).every((k) => String(a[k]) === String(o[k]));
      } catch (e) {}
    }
    const t = matcher(p);
    return (a) => t(String(a));
  });
  proxyCall(functionPath, (ctx) => {
    const args = ctx.args;
    if (sigs.every((f, i) => !f || (i < args.length && f(args[i]))) && (!st || st(stackText()))) {
      if (how === 'prevent') return undefined;
      token.abort();
    }
    return ctx.call();
  });
}

//# trusted-override-element-method.js
//# trusted
//# deps proxyCall.fn
function trustedOverrideElementMethod(functionPath = '', selector = '') {
  if (!functionPath || !selector) return;
  proxyCall(functionPath, (ctx) => {
    const t = ctx.thisArg;
    try { if (t && t.matches && t.matches(selector)) return undefined; } catch (e) {}
    return ctx.call();
  });
}

//# trusted-prevent-dom-bypass.js
//# trusted
//# deps proxyCall.fn
function trustedPreventDomBypass(functionPath = '', targetPath = '') {
  if (!functionPath) return;
  const fix = (f) => {
    if (!f.isConnected) return;
    try {
      if (!targetPath) { Object.defineProperty(f, 'contentWindow', { configurable: true, get: () => window }); return; }
      const w = f.contentWindow;
      if (!w) return;
      const parts = targetPath.split('.'), k = parts.pop();
      let ours = window, theirs = w;
      for (const p of parts) { ours = ours[p]; theirs = theirs[p]; }
      // ponytail: a non-writable target such as a constructor's prototype is left alone
      theirs[k] = ours[k];
    } catch (e) {}
  };
  proxyCall(functionPath, (ctx) => {
    const r = ctx.call();
    for (const a of ctx.args) {
      if (!a || typeof a !== 'object') continue;
      if (a.tagName === 'IFRAME') fix(a);
      else if (a.querySelectorAll) for (const f of a.querySelectorAll('iframe')) fix(f);
    }
    return r;
  });
}
