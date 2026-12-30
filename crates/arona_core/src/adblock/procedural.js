function (rules, test) {
  'use strict';
  const doc = document;
  const ACTIONS = new Set(['remove', 'style', 'remove-attr', 'remove-class']);
  const OPS = new Set(['has-text', 'contains', '-abp-contains', 'upward', 'nth-ancestor', 'xpath',
    'matches-css', 'matches-css-before', 'matches-css-after', 'matches-attr', 'matches-path',
    'matches-media', 'matches-prop', 'matches-property', 'min-text-length', 'others', 'watch-attr']);
  const CANON = { 'has-text': 'contains', '-abp-contains': 'contains', '-abp-has': 'has', 'if': 'has',
    'if-not': 'not', 'nth-ancestor': 'upward', 'matches-property': 'matches-prop' };
  const NESTED = new Set(['has', 'not', 'is']);
  const DOC_OK = new Set(['xpath', 'matches-path', 'matches-media']);
  const hasOp = new RegExp(':(' + [...OPS].join('|') + ')\\(');
  const BAD_STYLE = /url\(|image-set\(|@import|expression\(|\\|\/\*|[{}<]/i;
  const watch = { attrs: new Set(), all: false };

  // Index after the quote, attribute bracket, regex literal or escape at i; i if none.
  const skip = (s, i, prev) => {
    const c = s[i];
    if (c === '\\') return i + 2;
    if (c === '"' || c === "'") {
      let j = i + 1;
      while (j < s.length && s[j] !== c) j += s[j] === '\\' ? 2 : 1;
      return j + 1;
    }
    if (c === '[') {
      let j = i + 1;
      while (j < s.length && s[j] !== ']') { const k = skip(s, j, ''); j = k > j ? k : j + 1; }
      return j + 1;
    }
    if (c === '/' && prev && '(,:=.'.includes(prev) && s[i + 1] !== '/') {
      let j = i + 1, cls = false;
      while (j < s.length && (cls || s[j] !== '/')) {
        if (s[j] === '\\') j++; else if (s[j] === '[') cls = true; else if (s[j] === ']') cls = false;
        j++;
      }
      if (j >= s.length) return i;
      let k = j + 1;
      while (/[dgimsuvy]/.test(s[k] || '')) k++;
      const n = s[k];
      return n === undefined || '),.='.includes(n) || /\s/.test(n) ? k : i;
    }
    return i;
  };
  const last = (s, j) => s[Math.min(j, s.length) - 1];

  // Index of the ')' closing the '(' at open, or -1.
  const closeAt = (s, open) => {
    let depth = 0, prev = '';
    for (let i = open; i < s.length;) {
      const j = skip(s, i, prev);
      if (j > i) { i = j; prev = last(s, j); continue; }
      const c = s[i];
      if (c === '(') depth++;
      else if (c === ')' && --depth === 0) return i;
      if (c.trim()) prev = c;
      i++;
    }
    return -1;
  };

  // Splits at ch outside quotes, brackets, parentheses and regex literals.
  const splitTop = (s, ch, prev0) => {
    const out = [];
    let start = 0, depth = 0, prev = prev0 || '';
    for (let i = 0; i < s.length;) {
      const j = skip(s, i, prev);
      if (j > i) { i = j; prev = last(s, j); continue; }
      const c = s[i];
      if (c === '(') depth++;
      else if (c === ')') depth--;
      else if (c === ch && depth === 0) { out.push(s.slice(start, i)); start = i + 1; }
      if (c.trim()) prev = c;
      i++;
    }
    out.push(s.slice(start));
    return out;
  };
  const splitEq = (s) => {
    const p = splitTop(s, '=', '(');
    return p.length < 2 ? [s, null] : [p[0], s.slice(p[0].length + 1)];
  };

  const reCache = new Map();
  const toRe = (s) => {
    if (reCache.has(s)) return reCache.get(s);
    let re = null;
    const m = /^\/([\s\S]+)\/([a-z]*)$/.exec(s);
    if (m) { try { re = new RegExp(m[1], m[2].replace(/[gy]/g, '')); } catch (_) {} }
    reCache.set(s, re);
    return re;
  };
  const unq = (s) => (s.length > 1 && (s[0] === '"' || s[0] === "'") && s[s.length - 1] === s[0] ? s.slice(1, -1) : s);
  // Regex literal, or the (unquoted) text compared exactly or as a substring.
  const valueTest = (str, sub) => {
    const re = toRe(str);
    if (re) return (s) => re.test(s);
    const lit = unq(str);
    return sub ? (s) => s.includes(lit) : (s) => s === lit;
  };
  const uniq = (a) => [...new Set(a.filter(Boolean))];

  const mkOp = (name, arg) => {
    switch (name) {
      case 'contains': {
        if (!arg.trim()) return null;
        const t = valueTest(arg.trim(), true);
        return (els) => els.filter((e) => t(e.textContent || ''));
      }
      case 'min-text-length': {
        const n = parseInt(arg, 10);
        return n >= 0 ? (els) => els.filter((e) => (e.textContent || '').length >= n) : null;
      }
      case 'upward': {
        const a = arg.trim();
        if (/^\d+$/.test(a)) {
          const n = +a;
          return (els) => uniq(els.map((e) => { for (let i = 0; i < n && e; i++) e = e.parentElement; return e; }));
        }
        return a ? (els) => uniq(els.map((e) => e.parentElement && e.parentElement.closest(a))) : null;
      }
      case 'xpath':
        return (els) => {
          const out = [];
          for (const e of els) {
            const s = doc.evaluate(arg, e, null, 7, null);
            for (let i = 0; i < s.snapshotLength; i++) { const n = s.snapshotItem(i); if (n.nodeType === 1) out.push(n); }
          }
          return uniq(out);
        };
      case 'matches-css': case 'matches-css-before': case 'matches-css-after': {
        const pseudo = name.endsWith('before') ? '::before' : name.endsWith('after') ? '::after' : null;
        const i = arg.indexOf(':');
        if (i < 1) return null;
        const prop = arg.slice(0, i).trim().replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());
        const vt = valueTest(arg.slice(i + 1).trim(), false);
        watch.all = true;
        return (els) => els.filter((e) => {
          if (e.nodeType !== 1) return false;
          const v = getComputedStyle(e, pseudo).getPropertyValue(prop).trim();
          return vt(v) || vt(unq(v));
        });
      }
      case 'matches-attr': {
        const [n, v] = splitEq(arg);
        const nt = valueTest(n.trim(), false), vt = v === null ? null : valueTest(v.trim(), false);
        if (toRe(n.trim())) watch.all = true; else watch.attrs.add(unq(n.trim()));
        return (els) => els.filter((e) => {
          if (e.nodeType !== 1) return false;
          for (const a of e.attributes) if (nt(a.name) && (!vt || vt(a.value))) return true;
          return false;
        });
      }
      case 'matches-path': {
        const t = valueTest(arg.trim(), true);
        return (els) => (t(location.pathname + location.search) ? els : []);
      }
      case 'matches-media': {
        const q = arg.trim();
        return (els) => (matchMedia(q).matches ? els : []);
      }
      case 'matches-prop': {
        const [c, v] = splitEq(arg);
        const parts = splitTop(c.trim(), '.', '(').map((p) => ({ re: toRe(p), name: unq(p) }));
        const vt = v === null ? null : valueTest(v.trim(), false);
        const get = (o, i) => {
          if (o == null) return false;
          if (i === parts.length) return vt ? vt(String(o)) : true;
          const p = parts[i];
          if (p.re) {
            for (const k of Object.keys(o)) if (p.re.test(k) && get(o[k], i + 1)) return true;
            return false;
          }
          return get(o[p.name], i + 1);
        };
        return (els) => els.filter((e) => { try { return e.nodeType === 1 && get(e, 0); } catch (_) { return false; } });
      }
      case 'others':
        return (els) => {
          const set = new Set(els), anc = new Set();
          for (const e of els) for (let p = e.parentElement; p && !anc.has(p); p = p.parentElement) anc.add(p);
          return [...doc.querySelectorAll('*')].filter((e) => {
            if (set.has(e) || anc.has(e)) return false;
            for (let p = e.parentElement; p; p = p.parentElement) if (set.has(p)) return false;
            return true;
          });
        };
      case 'watch-attr':
        for (const a of arg.split(',')) if (a.trim()) watch.attrs.add(unq(a.trim()));
        return (els) => els;
      case 'has': case 'not': case 'is': {
        const alts = parseSel(arg);
        if (!alts) return null;
        const hit = (e, self) => alts.some((a) => runAlt(a, e, self).length > 0);
        return (els) => els.filter((e) => e.nodeType === 1 && (name === 'has' ? hit(e, false) : name === 'not' ? !hit(e, false) : hit(e, true)));
      }
    }
    return null;
  };

  // One alternative: steps of plain CSS ({css}) and operators ({name, arg, fn}), plus a trailing action.
  const parseAlt = (s) => {
    const steps = [], opRe = /:([a-zA-Z-]+)\(/y;
    let css = '', action = null;
    const flush = () => { if (css.trim()) steps.push({ css }); css = ''; };
    for (let i = 0; i < s.length;) {
      opRe.lastIndex = i;
      const m = s[i] === ':' ? opRe.exec(s) : null;
      if (m) {
        const open = i + m[0].length - 1, close = closeAt(s, open);
        if (close < 0) return null;
        const raw = m[1].toLowerCase(), name = CANON[raw] || raw, arg = s.slice(open + 1, close);
        if (ACTIONS.has(raw)) {
          if (s.slice(close + 1).trim()) return null;
          action = { type: raw, arg };
        } else if (OPS.has(raw) || (NESTED.has(name) && hasOp.test(arg))) {
          flush();
          const fn = mkOp(name, arg);
          if (!fn) return null;
          steps.push({ name, arg, fn, doc: DOC_OK.has(name) });
        } else {
          css += NESTED.has(name) ? ':' + name + '(' + arg + ')' : s.slice(i, close + 1);
        }
        i = close + 1;
        continue;
      }
      const j = skip(s, i, '');
      const e = j > i ? Math.min(j, s.length) : i + 1;
      css += s.slice(i, e);
      i = e;
    }
    flush();
    return steps.length ? { steps, action } : null;
  };

  const selCache = new Map();
  const parseSel = (text) => {
    if (selCache.has(text)) return selCache.get(text);
    let alts = null;
    try {
      const l = splitTop(text, ',').map((a) => parseAlt(a.trim()));
      if (l.every(Boolean)) alts = l;
    } catch (_) {}
    selCache.set(text, alts);
    return alts;
  };

  // First CSS step: 'doc' / 'desc' (descendants) / 'rel' (relative to the element) / 'self'.
  const cssStep = (els, css, mode) => {
    const out = new Set();
    for (const el of els) {
      if (el.nodeType === 9) for (const n of el.querySelectorAll(css.trim())) out.add(n);
      else if (mode === 'desc') for (const n of el.querySelectorAll(css)) out.add(n);
      else if (mode === 'self') { if (el.matches(css.trim())) out.add(el); }
      else {
        const p = el.parentElement;
        if (!p) continue;
        const n = [...p.children].indexOf(el) + 1;
        for (const x of p.querySelectorAll(':scope > :nth-child(' + n + ')' + css)) out.add(x);
      }
    }
    return [...out];
  };
  const run = (steps, els, mode) => {
    for (let k = 0; k < steps.length && els.length; k++) {
      const st = steps[k];
      els = st.fn ? st.fn(els) : cssStep(els, st.css, k === 0 ? mode : 'rel');
    }
    return els;
  };
  // Nested selector from one element: operators apply to it, a leading combinator is relative.
  const runAlt = (alt, el, self) => {
    const f = alt.steps[0];
    return run(alt.steps, [el], f.fn ? 'op' : self ? 'self' : /^\s*[>+~]/.test(f.css) ? 'rel' : 'desc');
  };

  const mkAction = (type, arg) => {
    arg = String(arg || '');
    switch (type) {
      case 'hide': case 'remove': return { t: type };
      case 'style': {
        if (BAD_STYLE.test(arg)) return null;
        const decls = [];
        for (const d of arg.split(';')) {
          const i = d.indexOf(':');
          const k = d.slice(0, i).trim(), v = d.slice(i + 1).replace(/!\s*important\s*$/i, '').trim();
          if (i > 0 && k && v) decls.push([k, v]);
        }
        return decls.length ? { t: type, decls, done: new WeakSet() } : null;
      }
      case 'remove-attr': case 'remove-class':
        return arg.trim() ? { t: type, m: valueTest(arg.trim(), false) } : null;
    }
    return null;
  };
  const apply = (el, a) => {
    const st = el.style;
    switch (a.t) {
      case 'hide':
        if (st.getPropertyValue('display') !== 'none' || st.getPropertyPriority('display') !== 'important') st.setProperty('display', 'none', 'important');
        return;
      case 'remove': el.remove(); return;
      case 'style':
        if (a.done.has(el)) return;
        a.done.add(el);
        for (const [k, v] of a.decls) st.setProperty(k, v, 'important');
        return;
      case 'remove-attr':
        for (const n of el.getAttributeNames()) if (a.m(n)) el.removeAttribute(n);
        return;
      case 'remove-class':
        for (const c of [...el.classList]) if (a.m(c)) el.classList.remove(c);
    }
  };

  const compiled = [];
  for (const t of rules) {
    try {
      const alts = parseSel(String(t[0]));
      if (!alts) continue;
      const ra = mkAction(t[1], t[2]), ok = [];
      for (const a of alts) {
        const act = a.action ? mkAction(a.action.type, a.action.arg) : ra;
        if (act) ok.push({ steps: a.steps, act });
      }
      if (ok.length) compiled.push({ alts: ok, slow: 0, next: 0, bad: 0 });
    } catch (_) {}
  }

  const exec = (r) => {
    for (const alt of r.alts) {
      const f = alt.steps[0];
      const root = f.fn && !f.doc ? doc.documentElement : doc;
      for (const el of run(alt.steps, [root], 'doc')) if (el.nodeType === 1) apply(el, alt.act);
    }
  };
  let scheduled = false, pendingHidden = false;
  const runAll = () => {
    scheduled = false;
    if (!doc.documentElement) return;
    for (const r of compiled) {
      // ponytail: a rule that was slow three times in a row only gets one try per 2 s.
      if (r.bad >= 3 || (r.slow >= 3 && Date.now() < r.next)) continue;
      const t0 = Date.now();
      try { exec(r); } catch (_) { r.bad++; }
      if (Date.now() - t0 > 50) { if (++r.slow >= 3) r.next = Date.now() + 2000; } else r.slow = 0;
    }
  };
  if (test) return { parse: parseSel, run: runAll, compiled };
  if (!compiled.length) return;

  const rIC = window.requestIdleCallback
    ? (fn) => window.requestIdleCallback(fn, { timeout: 300 })
    : (fn) => setTimeout(fn, 250);
  const kick = () => {
    if (doc.hidden) { pendingHidden = true; return; }
    if (scheduled) return;
    scheduled = true;
    rIC(() => {
      if (doc.hidden) { scheduled = false; pendingHidden = true; return; }
      runAll();
    });
  };
  const opts = { childList: true, subtree: true };
  if (watch.all || watch.attrs.size) {
    opts.attributes = true;
    if (!watch.all) opts.attributeFilter = [...watch.attrs];
  }
  let started = false;
  const begin = () => {
    if (!started && doc.documentElement) {
      started = true;
      new MutationObserver(kick).observe(doc.documentElement, opts);
      doc.addEventListener('visibilitychange', () => {
        if (!doc.hidden && pendingHidden) { pendingHidden = false; kick(); }
      });
    }
    runAll();
  };
  try {
    if (doc.body) begin();
    else {
      // Run as soon as the body exists, and again when parsing is done.
      const o = new MutationObserver(() => { if (doc.body) { o.disconnect(); begin(); } });
      o.observe(doc, { childList: true, subtree: true });
      doc.addEventListener('DOMContentLoaded', begin, { once: true });
    }
  } catch (_) {}
}
