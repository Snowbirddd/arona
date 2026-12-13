//! Video-ad scriptlet resources (`##+js(...)`) compatible with uBlock Origin and AdGuard.
//!
//! Covers dynamic player ad-response pruning for JSON (`fetch` / `XMLHttpRequest`),
//! VAST/VMAP XML (`DOMParser` + `XMLSerializer`), and HLS `.m3u8` playlists.

use adblock::resources::{PermissionMask, Resource, ResourceType};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

fn video_scriptlet(name: &str, aliases: &[&str], js_template: &str) -> Resource {
    Resource {
        name: name.to_owned(),
        aliases: aliases.iter().map(|s| (*s).to_owned()).collect(),
        kind: ResourceType::Template,
        content: BASE64.encode(js_template),
        dependencies: Vec::new(),
        permission: PermissionMask::default(),
    }
}

/// Returns uBlock Origin / AdGuard compatible video-ad scriptlets as `ResourceType::Template`
/// entries using `{{1}}`, `{{2}}`, `{{3}}` argument placeholders.
pub(crate) fn video_scriptlet_resources() -> Vec<Resource> {
    vec![
        // 1. json-prune-fetch-response: prunes ad keys from matching fetch() JSON responses
        video_scriptlet(
            "json-prune-fetch-response.js",
            &["json-prune-fetch-response", "json-prune-fetch-response.js"],
            r#"(() => {
  'use strict';
  try {
    const raw1 = "{{1}}";
    const raw2 = "{{2}}";
    const raw3 = "{{3}}";
    const arg = (s, n) => (!s || s === '{' + '{' + n + '}}') ? '' : s;
    const propsArg = arg(raw1, 1);
    if (!propsArg) return;
    const matchArg = arg(raw2, 2);
    const urlArg = arg(raw3, 3);

    const parseRegex = (s) => {
      const m = /^\/(.+)\/([gimsuy]*)$/.exec(s);
      if (!m) return null;
      try { return new RegExp(m[1], m[2]); } catch (_) { return null; }
    };
    const makeMatcher = (pat) => {
      const neg = pat.startsWith('!');
      const raw = neg ? pat.slice(1) : pat;
      const re = parseRegex(raw);
      return (val) => {
        const hit = re ? re.test(val) : val.includes(raw);
        return neg ? !hit : hit;
      };
    };

    const prunePaths = propsArg.split(/\s+/).filter(Boolean).map((p) => p.split('.').filter(Boolean));
    if (prunePaths.length === 0) return;

    const reqProps = [];
    const reqFilters = [];
    const addReqToken = (tok, asUrlOnly) => {
      if (!tok) return;
      const neg = tok.startsWith('!');
      const body = neg ? tok.slice(1) : tok;
      if (body.startsWith('url:')) {
        reqFilters.push({ kind: 'url', test: makeMatcher((neg ? '!' : '') + body.slice(4)) });
      } else if (body.startsWith('method:')) {
        reqFilters.push({ kind: 'method', test: makeMatcher((neg ? '!' : '') + body.slice(7).toUpperCase()) });
      } else if (asUrlOnly) {
        reqFilters.push({ kind: 'url', test: makeMatcher(tok) });
      } else {
        const eq = tok.indexOf('=');
        if (eq > 0) {
          const path = tok.slice(0, eq).split('.').filter(Boolean);
          const v = tok.slice(eq + 1);
          reqProps.push({ path, expected: parseRegex(v) || v });
        } else {
          reqProps.push({ path: tok.split('.').filter(Boolean), expected: null });
        }
      }
    };

    if (matchArg) {
      for (const tok of matchArg.split(/\s+/).filter(Boolean)) addReqToken(tok, false);
    }
    if (urlArg) {
      for (const tok of urlArg.split(/\s+/).filter(Boolean)) addReqToken(tok, true);
    }

    const matchRequest = (url, method) => {
      if (reqFilters.length === 0) return true;
      let abs = url;
      try { abs = new URL(url, location.href).href; } catch (_) {}
      for (const f of reqFilters) {
        if (f.kind === 'method') {
          if (!f.test(method)) return false;
        } else {
          if (!f.test(url) && !f.test(abs)) return false;
        }
      }
      return true;
    };

    const isObj = (v) => v !== null && typeof v === 'object';
    const matchVal = (val, expected) => {
      if (expected === null) return val !== undefined;
      const s = val == null ? String(val) : (typeof val === 'object' ? '' : String(val));
      return expected instanceof RegExp ? expected.test(s) : s === expected;
    };
    const hasReqPath = (node, parts, idx, expected) => {
      if (!isObj(node)) return false;
      const part = parts[idx];
      const last = idx === parts.length - 1;
      if (part === '*' || part === '[]') {
        if (Array.isArray(node)) {
          for (let i = 0; i < node.length; i++) {
            if (last ? matchVal(node[i], expected) : hasReqPath(node[i], parts, idx + 1, expected)) return true;
          }
          return false;
        }
        for (const k of Object.keys(node)) {
          if (last ? matchVal(node[k], expected) : hasReqPath(node[k], parts, idx + 1, expected)) return true;
        }
        return false;
      }
      if (Array.isArray(node)) {
        if (/^\d+$/.test(part)) {
          const n = Number(part);
          if (n >= node.length) return false;
          return last ? matchVal(node[n], expected) : hasReqPath(node[n], parts, idx + 1, expected);
        }
        for (let i = 0; i < node.length; i++) {
          if (hasReqPath(node[i], parts, idx, expected)) return true;
        }
        return false;
      }
      if (!Object.prototype.hasOwnProperty.call(node, part)) return false;
      return last ? matchVal(node[part], expected) : hasReqPath(node[part], parts, idx + 1, expected);
    };

    const pruneAt = (node, parts, idx) => {
      if (!isObj(node)) return false;
      const part = parts[idx];
      const last = idx === parts.length - 1;
      if (part === '*' || part === '[]') {
        let changed = false;
        if (Array.isArray(node)) {
          if (last) {
            if (node.length > 0) { node.length = 0; return true; }
            return false;
          }
          for (let i = 0; i < node.length; i++) {
            if (pruneAt(node[i], parts, idx + 1)) changed = true;
          }
          return changed;
        }
        for (const k of Object.keys(node)) {
          if (last) {
            delete node[k];
            changed = true;
          } else if (pruneAt(node[k], parts, idx + 1)) {
            changed = true;
          }
        }
        return changed;
      }
      if (Array.isArray(node)) {
        if (/^\d+$/.test(part)) {
          const n = Number(part);
          if (n < node.length) {
            if (last) { node.splice(n, 1); return true; }
            return pruneAt(node[n], parts, idx + 1);
          }
          return false;
        }
        let changed = false;
        for (let i = 0; i < node.length; i++) {
          if (pruneAt(node[i], parts, idx)) changed = true;
        }
        return changed;
      }
      if (!Object.prototype.hasOwnProperty.call(node, part)) return false;
      if (last) {
        delete node[part];
        return true;
      }
      return pruneAt(node[part], parts, idx + 1);
    };

    const pruneObject = (root) => {
      if (!isObj(root)) return false;
      for (const req of reqProps) {
        if (!hasReqPath(root, req.path, 0, req.expected)) return false;
      }
      let changed = false;
      for (const parts of prunePaths) {
        if (pruneAt(root, parts, 0)) changed = true;
      }
      return changed;
    };

    const origFetch = window.fetch;
    if (typeof origFetch !== 'function') return;
    window.fetch = new Proxy(origFetch, {
      apply(target, thisArg, args) {
        let reqUrl = '';
        let reqMethod = 'GET';
        let matched = false;
        try {
          const input = args[0];
          const init = args[1];
          reqUrl = typeof input === 'string'
            ? input
            : (input && typeof input.url === 'string' ? input.url : String(input || ''));
          reqMethod = ((init && init.method) || (input && input.method) || 'GET').toUpperCase();
          matched = matchRequest(reqUrl, reqMethod);
        } catch (_) {}
        const promise = Reflect.apply(target, thisArg, args);
        if (!matched) return promise;
        return promise.then(async (res) => {
          try {
            if (!res || res.type === 'opaque' || res.status === 0) return res;
            const ct = (res.headers && res.headers.get('content-type')) || '';
            if (ct && /^(video|audio|image|font)\//i.test(ct)) return res;
            const text = await res.clone().text();
            if (!text) return res;
            let data;
            try { data = JSON.parse(text); } catch (_) { return res; }
            if (!pruneObject(data)) return res;
            const headers = new Headers(res.headers);
            headers.delete('content-length');
            headers.delete('content-encoding');
            const out = new Response(JSON.stringify(data), {
              status: res.status,
              statusText: res.statusText,
              headers
            });
            try { Object.defineProperty(out, 'url', { value: res.url }); } catch (_) {}
            return out;
          } catch (_) {
            return res;
          }
        });
      }
    });
  } catch (_) {}
})();"#,
        ),
        // 2. json-prune-xhr-response: prunes ad keys from matching XMLHttpRequest JSON responses
        video_scriptlet(
            "json-prune-xhr-response.js",
            &["json-prune-xhr-response", "json-prune-xhr-response.js"],
            r#"(() => {
  'use strict';
  try {
    const raw1 = "{{1}}";
    const raw2 = "{{2}}";
    const raw3 = "{{3}}";
    const arg = (s, n) => (!s || s === '{' + '{' + n + '}}') ? '' : s;
    const propsArg = arg(raw1, 1);
    if (!propsArg) return;
    const matchArg = arg(raw2, 2);
    const urlArg = arg(raw3, 3);

    const parseRegex = (s) => {
      const m = /^\/(.+)\/([gimsuy]*)$/.exec(s);
      if (!m) return null;
      try { return new RegExp(m[1], m[2]); } catch (_) { return null; }
    };
    const makeMatcher = (pat) => {
      const neg = pat.startsWith('!');
      const raw = neg ? pat.slice(1) : pat;
      const re = parseRegex(raw);
      return (val) => {
        const hit = re ? re.test(val) : val.includes(raw);
        return neg ? !hit : hit;
      };
    };

    const prunePaths = propsArg.split(/\s+/).filter(Boolean).map((p) => p.split('.').filter(Boolean));
    if (prunePaths.length === 0) return;

    const reqProps = [];
    const reqFilters = [];
    const addReqToken = (tok, asUrlOnly) => {
      if (!tok) return;
      const neg = tok.startsWith('!');
      const body = neg ? tok.slice(1) : tok;
      if (body.startsWith('url:')) {
        reqFilters.push({ kind: 'url', test: makeMatcher((neg ? '!' : '') + body.slice(4)) });
      } else if (body.startsWith('method:')) {
        reqFilters.push({ kind: 'method', test: makeMatcher((neg ? '!' : '') + body.slice(7).toUpperCase()) });
      } else if (asUrlOnly) {
        reqFilters.push({ kind: 'url', test: makeMatcher(tok) });
      } else {
        const eq = tok.indexOf('=');
        if (eq > 0) {
          const path = tok.slice(0, eq).split('.').filter(Boolean);
          const v = tok.slice(eq + 1);
          reqProps.push({ path, expected: parseRegex(v) || v });
        } else {
          reqProps.push({ path: tok.split('.').filter(Boolean), expected: null });
        }
      }
    };

    if (matchArg) {
      for (const tok of matchArg.split(/\s+/).filter(Boolean)) addReqToken(tok, false);
    }
    if (urlArg) {
      for (const tok of urlArg.split(/\s+/).filter(Boolean)) addReqToken(tok, true);
    }

    const matchRequest = (url, method) => {
      if (reqFilters.length === 0) return true;
      let abs = url;
      try { abs = new URL(url, location.href).href; } catch (_) {}
      for (const f of reqFilters) {
        if (f.kind === 'method') {
          if (!f.test(method)) return false;
        } else {
          if (!f.test(url) && !f.test(abs)) return false;
        }
      }
      return true;
    };

    const isObj = (v) => v !== null && typeof v === 'object';
    const matchVal = (val, expected) => {
      if (expected === null) return val !== undefined;
      const s = val == null ? String(val) : (typeof val === 'object' ? '' : String(val));
      return expected instanceof RegExp ? expected.test(s) : s === expected;
    };
    const hasReqPath = (node, parts, idx, expected) => {
      if (!isObj(node)) return false;
      const part = parts[idx];
      const last = idx === parts.length - 1;
      if (part === '*' || part === '[]') {
        if (Array.isArray(node)) {
          for (let i = 0; i < node.length; i++) {
            if (last ? matchVal(node[i], expected) : hasReqPath(node[i], parts, idx + 1, expected)) return true;
          }
          return false;
        }
        for (const k of Object.keys(node)) {
          if (last ? matchVal(node[k], expected) : hasReqPath(node[k], parts, idx + 1, expected)) return true;
        }
        return false;
      }
      if (Array.isArray(node)) {
        if (/^\d+$/.test(part)) {
          const n = Number(part);
          if (n >= node.length) return false;
          return last ? matchVal(node[n], expected) : hasReqPath(node[n], parts, idx + 1, expected);
        }
        for (let i = 0; i < node.length; i++) {
          if (hasReqPath(node[i], parts, idx, expected)) return true;
        }
        return false;
      }
      if (!Object.prototype.hasOwnProperty.call(node, part)) return false;
      return last ? matchVal(node[part], expected) : hasReqPath(node[part], parts, idx + 1, expected);
    };

    const pruneAt = (node, parts, idx) => {
      if (!isObj(node)) return false;
      const part = parts[idx];
      const last = idx === parts.length - 1;
      if (part === '*' || part === '[]') {
        let changed = false;
        if (Array.isArray(node)) {
          if (last) {
            if (node.length > 0) { node.length = 0; return true; }
            return false;
          }
          for (let i = 0; i < node.length; i++) {
            if (pruneAt(node[i], parts, idx + 1)) changed = true;
          }
          return changed;
        }
        for (const k of Object.keys(node)) {
          if (last) {
            delete node[k];
            changed = true;
          } else if (pruneAt(node[k], parts, idx + 1)) {
            changed = true;
          }
        }
        return changed;
      }
      if (Array.isArray(node)) {
        if (/^\d+$/.test(part)) {
          const n = Number(part);
          if (n < node.length) {
            if (last) { node.splice(n, 1); return true; }
            return pruneAt(node[n], parts, idx + 1);
          }
          return false;
        }
        let changed = false;
        for (let i = 0; i < node.length; i++) {
          if (pruneAt(node[i], parts, idx)) changed = true;
        }
        return changed;
      }
      if (!Object.prototype.hasOwnProperty.call(node, part)) return false;
      if (last) {
        delete node[part];
        return true;
      }
      return pruneAt(node[part], parts, idx + 1);
    };

    const pruneObject = (root) => {
      if (!isObj(root)) return false;
      for (const req of reqProps) {
        if (!hasReqPath(root, req.path, 0, req.expected)) return false;
      }
      let changed = false;
      for (const parts of prunePaths) {
        if (pruneAt(root, parts, 0)) changed = true;
      }
      return changed;
    };

    const xhrProto = typeof XMLHttpRequest === 'function' ? XMLHttpRequest.prototype : null;
    if (!xhrProto) return;
    const origOpen = xhrProto.open;
    const respTextDesc = Object.getOwnPropertyDescriptor(xhrProto, 'responseText');
    const respDesc = Object.getOwnPropertyDescriptor(xhrProto, 'response');
    if (!origOpen || !respTextDesc || !respTextDesc.get || !respDesc || !respDesc.get) return;

    const stateMap = new WeakMap();
    xhrProto.open = function(method, url) {
      try {
        const m = String(method || 'GET').toUpperCase();
        const u = String(url || '');
        stateMap.set(this, { matched: matchRequest(u, m), done: false, raw: undefined, text: undefined, obj: undefined });
      } catch (_) {}
      return origOpen.apply(this, arguments);
    };

    const pruneText = (st, orig) => {
      if (st.done && st.raw === orig) return st.text;
      let data;
      try { data = JSON.parse(orig); } catch (_) { return orig; }
      const changed = pruneObject(data);
      st.done = true;
      st.raw = orig;
      st.text = changed ? JSON.stringify(data) : orig;
      st.obj = changed ? data : undefined;
      return st.text;
    };

    Object.defineProperty(xhrProto, 'responseText', {
      configurable: true,
      enumerable: respTextDesc.enumerable,
      get() {
        const orig = respTextDesc.get.call(this);
        try {
          if (this.readyState !== 4) return orig;
          const st = stateMap.get(this);
          if (!st || !st.matched || typeof orig !== 'string' || !orig) return orig;
          return pruneText(st, orig);
        } catch (_) {
          return orig;
        }
      }
    });

    Object.defineProperty(xhrProto, 'response', {
      configurable: true,
      enumerable: respDesc.enumerable,
      get() {
        const orig = respDesc.get.call(this);
        try {
          if (this.readyState !== 4) return orig;
          const st = stateMap.get(this);
          if (!st || !st.matched) return orig;
          const rt = this.responseType;
          if (rt === '' || rt === 'text') {
            if (typeof orig !== 'string' || !orig) return orig;
            return pruneText(st, orig);
          }
          if (rt === 'json') {
            if (!isObj(orig)) return orig;
            if (st.done && st.raw === orig) return st.obj;
            st.done = true;
            st.raw = orig;
            pruneObject(orig);
            st.obj = orig;
            return orig;
          }
        } catch (_) {}
        return orig;
      }
    });
  } catch (_) {}
})();"#,
        ),
        // 3. xml-prune: removes matching XML nodes from VAST/VMAP responses in fetch & XMLHttpRequest
        video_scriptlet(
            "xml-prune.js",
            &["xml-prune", "xml-prune.js"],
            r#"(() => {
  'use strict';
  try {
    const raw1 = "{{1}}";
    const raw2 = "{{2}}";
    const raw3 = "{{3}}";
    const arg = (s, n) => (!s || s === '{' + '{' + n + '}}') ? '' : s;
    const selectorArg = arg(raw1, 1);
    if (!selectorArg) return;
    const guardArg = arg(raw2, 2);
    const urlArg = arg(raw3, 3);

    const parseRegex = (s) => {
      const m = /^\/(.+)\/([gimsuy]*)$/.exec(s);
      if (!m) return null;
      try { return new RegExp(m[1], m[2]); } catch (_) { return null; }
    };
    const makeUrlMatcher = (pat) => {
      const neg = pat.startsWith('!');
      let raw = neg ? pat.slice(1) : pat;
      if (raw.startsWith('url:')) raw = raw.slice(4);
      if (!raw) return () => true;
      const re = parseRegex(raw);
      return (url) => {
        let abs = url;
        try { abs = new URL(url, location.href).href; } catch (_) {}
        const hit = re ? (re.test(url) || re.test(abs)) : (url.includes(raw) || abs.includes(raw));
        return neg ? !hit : hit;
      };
    };
    const matchUrl = urlArg ? makeUrlMatcher(urlArg) : () => true;

    const evalXpath = (doc, expr) => {
      const nodes = [];
      try {
        const nsResolver = (prefix) => {
          const ns = doc.documentElement && doc.documentElement.lookupNamespaceURI(prefix);
          if (ns) return ns;
          if (prefix === 'vmap') return 'http://www.iab.net/videosuite/vmap';
          if (prefix === 'vast') return 'http://www.iab.net/videosuite/vast';
          return null;
        };
        const snap = doc.evaluate(expr, doc, nsResolver, 7, null);
        for (let i = 0; i < snap.snapshotLength; i++) {
          const item = snap.snapshotItem(i);
          if (item) nodes.push(item);
        }
      } catch (_) {}
      return nodes;
    };

    const queryXmlNodes = (doc, sel) => {
      if (sel.startsWith('xpath(') && sel.endsWith(')')) {
        return evalXpath(doc, sel.slice(6, -1));
      }
      let nodes = [];
      try { nodes = Array.from(doc.querySelectorAll(sel)); } catch (_) {}
      if (nodes.length === 0 && /^[\w-]+\\?:[\w-]+$/.test(sel)) {
        const qname = sel.replace(/\\:/g, ':');
        try { nodes = Array.from(doc.getElementsByTagName(qname)); } catch (_) {}
        if (nodes.length === 0) {
          const local = qname.split(':')[1];
          if (local) {
            try { nodes = Array.from(doc.getElementsByTagNameNS('*', local)); } catch (_) {}
          }
        }
      }
      return nodes;
    };

    const passesGuard = (doc, rawText) => {
      if (!guardArg) return true;
      const neg = guardArg.startsWith('!');
      const g = neg ? guardArg.slice(1) : guardArg;
      if (!g) return true;
      let hit = false;
      if (g.startsWith('xpath(') && g.endsWith(')')) {
        hit = evalXpath(doc, g.slice(6, -1)).length > 0;
      } else {
        const re = parseRegex(g);
        if (re) {
          hit = re.test(rawText);
        } else {
          hit = queryXmlNodes(doc, g).length > 0;
          if (!hit && !/[#>+~[\].:]/.test(g)) {
            hit = rawText.includes(g);
          }
        }
      }
      return neg ? !hit : hit;
    };

    const pruneXmlDoc = (doc, rawText) => {
      if (!doc || !doc.documentElement) return false;
      try { if (doc.querySelector('parsererror')) return false; } catch (_) {}
      if (!passesGuard(doc, rawText || '')) return false;
      const targets = queryXmlNodes(doc, selectorArg);
      let removed = 0;
      for (const node of targets) {
        if (node.nodeType === 2 && node.ownerElement) {
          node.ownerElement.removeAttributeNode(node);
          removed++;
        } else if (node.parentNode) {
          node.parentNode.removeChild(node);
          removed++;
        }
      }
      return removed > 0;
    };

    const pruneXmlText = (text) => {
      if (typeof text !== 'string' || !text) return null;
      const trimmed = text.trimStart();
      if (!trimmed.startsWith('<')) return null;
      if (/^<!doctype\s+html|^<html[\s>]/i.test(trimmed)) return null;
      if (typeof DOMParser !== 'function' || typeof XMLSerializer !== 'function') return null;
      const doc = new DOMParser().parseFromString(text, 'text/xml');
      if (!pruneXmlDoc(doc, text)) return null;
      return { text: new XMLSerializer().serializeToString(doc), doc };
    };

    const origFetch = window.fetch;
    if (typeof origFetch === 'function') {
      window.fetch = new Proxy(origFetch, {
        apply(target, thisArg, args) {
          let reqUrl = '';
          let matched = false;
          try {
            const input = args[0];
            reqUrl = typeof input === 'string'
              ? input
              : (input && typeof input.url === 'string' ? input.url : String(input || ''));
            matched = matchUrl(reqUrl);
          } catch (_) {}
          const promise = Reflect.apply(target, thisArg, args);
          if (!matched) return promise;
          return promise.then(async (res) => {
            try {
              if (!res || res.type === 'opaque' || res.status === 0) return res;
              const ct = (res.headers && res.headers.get('content-type')) || '';
              if (ct && /^(video|audio|image|font)\//i.test(ct) && !/mpegurl/i.test(ct)) return res;
              if (ct && /text\/html/i.test(ct)) return res;
              const raw = await res.clone().text();
              const pruned = pruneXmlText(raw);
              if (!pruned) return res;
              const headers = new Headers(res.headers);
              headers.delete('content-length');
              headers.delete('content-encoding');
              const out = new Response(pruned.text, {
                status: res.status,
                statusText: res.statusText,
                headers
              });
              try { Object.defineProperty(out, 'url', { value: res.url }); } catch (_) {}
              return out;
            } catch (_) {
              return res;
            }
          });
        }
      });
    }

    const xhrProto = typeof XMLHttpRequest === 'function' ? XMLHttpRequest.prototype : null;
    if (!xhrProto) return;
    const origOpen = xhrProto.open;
    const respTextDesc = Object.getOwnPropertyDescriptor(xhrProto, 'responseText');
    const respDesc = Object.getOwnPropertyDescriptor(xhrProto, 'response');
    const respXmlDesc = Object.getOwnPropertyDescriptor(xhrProto, 'responseXML');
    if (!origOpen || !respTextDesc || !respTextDesc.get || !respDesc || !respDesc.get) return;

    const stateMap = new WeakMap();
    xhrProto.open = function(_method, url) {
      try {
        stateMap.set(this, { matched: matchUrl(String(url || '')), done: false, raw: undefined, text: undefined, doc: undefined });
      } catch (_) {}
      return origOpen.apply(this, arguments);
    };

    const ensureTextPruned = (st, orig) => {
      if (st.done && st.raw === orig) return st;
      const res = pruneXmlText(orig);
      st.done = true;
      st.raw = orig;
      st.text = res ? res.text : orig;
      st.doc = res ? res.doc : null;
      return st;
    };

    Object.defineProperty(xhrProto, 'responseText', {
      configurable: true,
      enumerable: respTextDesc.enumerable,
      get() {
        const orig = respTextDesc.get.call(this);
        try {
          if (this.readyState !== 4) return orig;
          const st = stateMap.get(this);
          if (!st || !st.matched || typeof orig !== 'string' || !orig) return orig;
          return ensureTextPruned(st, orig).text;
        } catch (_) {
          return orig;
        }
      }
    });

    if (respXmlDesc && respXmlDesc.get) {
      Object.defineProperty(xhrProto, 'responseXML', {
        configurable: true,
        enumerable: respXmlDesc.enumerable,
        get() {
          const orig = respXmlDesc.get.call(this);
          try {
            if (this.readyState !== 4) return orig;
            const st = stateMap.get(this);
            if (!st || !st.matched) return orig;
            const rt = this.responseType;
            if (rt === '') {
              const rawText = respTextDesc.get.call(this);
              if (typeof rawText === 'string' && rawText) {
                const entry = ensureTextPruned(st, rawText);
                if (entry.doc) return entry.doc;
              }
              return orig;
            }
            if (rt === 'document' && orig && orig.documentElement) {
              if (st.done && st.raw === orig) return st.doc;
              st.done = true;
              st.raw = orig;
              const rawXml = typeof XMLSerializer === 'function' ? new XMLSerializer().serializeToString(orig) : '';
              pruneXmlDoc(orig, rawXml);
              st.doc = orig;
              return orig;
            }
          } catch (_) {}
          return orig;
        }
      });
    }

    Object.defineProperty(xhrProto, 'response', {
      configurable: true,
      enumerable: respDesc.enumerable,
      get() {
        const orig = respDesc.get.call(this);
        try {
          if (this.readyState !== 4) return orig;
          const st = stateMap.get(this);
          if (!st || !st.matched) return orig;
          const rt = this.responseType;
          if (rt === '' || rt === 'text') {
            if (typeof orig !== 'string' || !orig) return orig;
            return ensureTextPruned(st, orig).text;
          }
          if (rt === 'document' && orig && orig.documentElement) {
            if (st.done && st.raw === orig) return st.doc;
            st.done = true;
            st.raw = orig;
            const rawXml = typeof XMLSerializer === 'function' ? new XMLSerializer().serializeToString(orig) : '';
            pruneXmlDoc(orig, rawXml);
            st.doc = orig;
            return orig;
          }
        } catch (_) {}
        return orig;
      }
    });
  } catch (_) {}
})();"#,
        ),
        // 4. m3u8-prune: strips ad segments, #EXT-X-DISCONTINUITY blocks, and #EXT-X-DATERANGE ads from HLS playlists
        video_scriptlet(
            "m3u8-prune.js",
            &["m3u8-prune", "m3u8-prune.js"],
            r#"(() => {
  'use strict';
  try {
    const raw1 = "{{1}}";
    const raw2 = "{{2}}";
    const arg = (s, n) => (!s || s === '{' + '{' + n + '}}') ? '' : s;
    const patArg = arg(raw1, 1);
    if (!patArg) return;
    const urlArg = arg(raw2, 2);

    const parseRegex = (s) => {
      const m = /^\/(.+)\/([gimsuy]*)$/.exec(s);
      if (!m) return null;
      try { return new RegExp(m[1], m[2]); } catch (_) { return null; }
    };
    const patRe = parseRegex(patArg);
    const matchLine = (line) => patRe ? patRe.test(line) : line.includes(patArg);

    const makeUrlMatcher = (pat) => {
      const neg = pat.startsWith('!');
      let raw = neg ? pat.slice(1) : pat;
      if (raw.startsWith('url:')) raw = raw.slice(4);
      if (!raw) return () => true;
      const re = parseRegex(raw);
      return (url) => {
        let abs = url;
        try { abs = new URL(url, location.href).href; } catch (_) {}
        const hit = re ? (re.test(url) || re.test(abs)) : (url.includes(raw) || abs.includes(raw));
        return neg ? !hit : hit;
      };
    };
    const matchUrl = urlArg ? makeUrlMatcher(urlArg) : null;

    const isSegMeta = (t) =>
      t.startsWith('#EXT-X-BYTERANGE') ||
      t.startsWith('#EXT-X-PROGRAM-DATE-TIME') ||
      t.startsWith('#EXT-X-BITRATE');

    const pruneSegmentLines = (lines) => {
      const out = [];
      let changed = false;
      for (let i = 0; i < lines.length; i++) {
        const line = lines[i];
        const t = line.trim();
        if (t.startsWith('#EXT-X-DATERANGE') && matchLine(line)) {
          changed = true;
          continue;
        }
        if (t.startsWith('#EXTINF')) {
          let end = i;
          let j = i + 1;
          while (j < lines.length) {
            const nt = lines[j].trim();
            if (!nt) { j++; continue; }
            if (nt.startsWith('#')) {
              if (isSegMeta(nt)) { j++; continue; }
              break;
            }
            end = j;
            break;
          }
          let segMatch = false;
          for (let k = i; k <= end; k++) {
            if (matchLine(lines[k])) { segMatch = true; break; }
          }
          if (segMatch) {
            changed = true;
            i = end;
            continue;
          }
          for (let k = i; k <= end; k++) out.push(lines[k]);
          i = end;
          continue;
        }
        out.push(line);
      }
      return { out, changed };
    };

    const pruneM3u8 = (text) => {
      if (typeof text !== 'string' || !text.trimStart().startsWith('#EXTM3U')) return null;
      const eol = text.includes('\r\n') ? '\r\n' : '\n';
      const lines = text.split(/\r?\n/);

      // Separate trailing #EXT-X-ENDLIST (and anything after it) so VOD playlists stay closed.
      let bodyEnd = lines.length;
      for (let i = lines.length - 1; i >= 0; i--) {
        if (lines[i].trim() === '#EXT-X-ENDLIST') {
          bodyEnd = i;
          break;
        }
      }
      const tail = lines.slice(bodyEnd);
      const body = lines.slice(0, bodyEnd);

      // Partition body into pre-discontinuity lines and #EXT-X-DISCONTINUITY blocks.
      const pre = [];
      const blocks = [];
      let curBlock = null;
      for (const line of body) {
        if (line.trim() === '#EXT-X-DISCONTINUITY') {
          if (curBlock) blocks.push(curBlock);
          curBlock = [line];
        } else if (curBlock) {
          curBlock.push(line);
        } else {
          pre.push(line);
        }
      }
      if (curBlock) blocks.push(curBlock);

      let changed = false;
      const preRes = pruneSegmentLines(pre);
      if (preRes.changed) changed = true;
      const result = preRes.out;

      let dropLeadingDisc = false;
      for (const blk of blocks) {
        if (blk.some((l) => matchLine(l))) {
          changed = true;
          dropLeadingDisc = true;
          continue;
        }
        const kept = dropLeadingDisc ? blk.slice(1) : blk;
        if (dropLeadingDisc) {
          changed = true;
          dropLeadingDisc = false;
        }
        const blkRes = pruneSegmentLines(kept);
        if (blkRes.changed) changed = true;
        for (const l of blkRes.out) result.push(l);
      }

      if (tail.length > 0) {
        const tailRes = pruneSegmentLines(tail);
        if (tailRes.changed) changed = true;
        for (const l of tailRes.out) result.push(l);
      }

      if (!changed) return null;
      return result.join(eol);
    };

    const mayBePlaylistUrl = (url) => /\.m3u8(\b|[?#]|$)/i.test(url);

    const origFetch = window.fetch;
    if (typeof origFetch === 'function') {
      window.fetch = new Proxy(origFetch, {
        apply(target, thisArg, args) {
          let reqUrl = '';
          let urlOk = true;
          try {
            const input = args[0];
            reqUrl = typeof input === 'string'
              ? input
              : (input && typeof input.url === 'string' ? input.url : String(input || ''));
            urlOk = matchUrl ? matchUrl(reqUrl) : true;
          } catch (_) {}
          const promise = Reflect.apply(target, thisArg, args);
          if (!urlOk) return promise;
          return promise.then(async (res) => {
            try {
              if (!res || res.type === 'opaque' || res.status === 0) return res;
              const ct = (res.headers && res.headers.get('content-type')) || '';
              if (ct && /^(video|audio|image|font)\//i.test(ct) && !/mpegurl/i.test(ct)) return res;
              if (!matchUrl && !mayBePlaylistUrl(reqUrl) && !mayBePlaylistUrl(res.url || '') && !/mpegurl|text\/plain/i.test(ct)) {
                return res;
              }
              const raw = await res.clone().text();
              const pruned = pruneM3u8(raw);
              if (pruned === null) return res;
              const headers = new Headers(res.headers);
              headers.delete('content-length');
              headers.delete('content-encoding');
              const out = new Response(pruned, {
                status: res.status,
                statusText: res.statusText,
                headers
              });
              try { Object.defineProperty(out, 'url', { value: res.url }); } catch (_) {}
              return out;
            } catch (_) {
              return res;
            }
          });
        }
      });
    }

    const xhrProto = typeof XMLHttpRequest === 'function' ? XMLHttpRequest.prototype : null;
    if (!xhrProto) return;
    const origOpen = xhrProto.open;
    const respTextDesc = Object.getOwnPropertyDescriptor(xhrProto, 'responseText');
    const respDesc = Object.getOwnPropertyDescriptor(xhrProto, 'response');
    if (!origOpen || !respTextDesc || !respTextDesc.get || !respDesc || !respDesc.get) return;

    const stateMap = new WeakMap();
    xhrProto.open = function(_method, url) {
      try {
        const u = String(url || '');
        const ok = matchUrl ? matchUrl(u) : true;
        stateMap.set(this, { matched: ok, done: false, raw: undefined, text: undefined });
      } catch (_) {}
      return origOpen.apply(this, arguments);
    };

    const ensurePruned = (st, orig) => {
      if (st.done && st.raw === orig) return st.text;
      const pruned = pruneM3u8(orig);
      st.done = true;
      st.raw = orig;
      st.text = pruned !== null ? pruned : orig;
      return st.text;
    };

    Object.defineProperty(xhrProto, 'responseText', {
      configurable: true,
      enumerable: respTextDesc.enumerable,
      get() {
        const orig = respTextDesc.get.call(this);
        try {
          if (this.readyState !== 4) return orig;
          const st = stateMap.get(this);
          if (!st || !st.matched || typeof orig !== 'string' || !orig) return orig;
          return ensurePruned(st, orig);
        } catch (_) {
          return orig;
        }
      }
    });

    Object.defineProperty(xhrProto, 'response', {
      configurable: true,
      enumerable: respDesc.enumerable,
      get() {
        const orig = respDesc.get.call(this);
        try {
          if (this.readyState !== 4) return orig;
          const st = stateMap.get(this);
          if (!st || !st.matched) return orig;
          const rt = this.responseType;
          if ((rt === '' || rt === 'text') && typeof orig === 'string' && orig) {
            return ensurePruned(st, orig);
          }
        } catch (_) {}
        return orig;
      }
    });
  } catch (_) {}
})();"#,
        ),
    ]
}
