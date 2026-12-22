(function(){
var __arona_api = (function(cfg){
  var us = window.__aronaUserscripts;
  if (!us || us.nonce !== cfg.nonce || !us.claim(cfg.id)) return null;
  var values = cfg.values, resources = cfg.resources;
  var pending = new Map(), menu = new Map(), listeners = new Map(), waiting = [];
  var seq = 0, active = 0, MAX_ACTIVE = 8;
  function send(op, data){ us.send({ type: 'userscript', token: cfg.token, op: op, data: data }); }
  function copy(v){ return v === undefined ? undefined : JSON.parse(JSON.stringify(v)); }
  function guard(fn, self, arg){
    if (typeof fn !== 'function') return;
    try { fn.call(self, arg); } catch (e) { console.error('[' + cfg.info.script.name + ']', e); }
  }

  Object.defineProperty(window, cfg.channel, { value: function(token, msg){
    if (token !== cfg.token) return;
    if (msg.kind === 'menu') return guard(menu.get(msg.id), window);
    var done = pending.get(msg.id);
    if (!done) return;
    pending.delete(msg.id);
    active--;
    done(msg);
    pump();
  } });
  function pump(){ while (active < MAX_ACTIVE && waiting.length) { active++; waiting.shift()(); } }

  // ---- values
  function changed(key, before, after){
    listeners.forEach(function(l){ if (l.key === key) guard(function(){ l.fn(key, before, after, false); }); });
  }
  function getValue(key, fallback){
    return Object.prototype.hasOwnProperty.call(values, key) ? copy(values[key]) : fallback;
  }
  function setValue(key, value){
    var before = getValue(key);
    if (value === undefined) return deleteValue(key);
    value = copy(value);
    values[key] = value;
    send('set', { key: String(key), value: value });
    changed(key, before, copy(value));
  }
  function deleteValue(key){
    var before = getValue(key);
    delete values[key];
    send('delete', { key: String(key) });
    changed(key, before, undefined);
  }

  // ---- page helpers
  function addStyle(css){
    var el = document.createElement('style');
    el.textContent = css;
    (document.head || document.documentElement).appendChild(el);
    // A page's CSP can refuse inline styles; constructed sheets still apply.
    if (css && !el.sheet) {
      try {
        var sheet = new CSSStyleSheet();
        sheet.replaceSync(css);
        document.adoptedStyleSheets = document.adoptedStyleSheets.concat(sheet);
      } catch (e) { console.error(e); }
    }
    return el;
  }
  function addElement(parent, tag, attrs){
    if (typeof parent === 'string') { attrs = tag; tag = parent; parent = document.head || document.documentElement; }
    var el = document.createElement(tag);
    Object.keys(attrs || {}).forEach(function(k){
      if (k === 'textContent') el.textContent = attrs[k]; else el.setAttribute(k, attrs[k]);
    });
    parent.appendChild(el);
    return el;
  }
  function resourceText(name){
    var r = resources[name];
    return r ? new TextDecoder().decode(Uint8Array.fromBase64(r.data)) : null;
  }
  function resourceURL(name){
    var r = resources[name];
    return r ? 'data:' + r.mime + ';base64,' + r.data : null;
  }
  function openInTab(url, options){
    var front = options && typeof options === 'object' ? !!options.active : !options;
    send('open', { url: new URL(url, location.href).href, active: front });
    return { closed: false, onclose: null, close: function(){} };
  }
  function registerMenu(label, fn){
    var id = ++seq;
    menu.set(id, fn);
    send('menu', { id: id, label: String(label) });
    return id;
  }
  function unregisterMenu(id){ menu.delete(id); send('unmenu', { id: id }); }
  function setClipboard(text){ send('clipboard', { text: String(text) }); }

  // ---- requests
  function xhr(d){
    var state = { readyState: 1, status: 0, statusText: '', responseHeaders: '', finalUrl: '', context: d.context };
    var over = false, timer = 0;
    function finish(name, extra){
      if (over) return;
      over = true;
      clearTimeout(timer);
      Object.assign(state, extra, { readyState: 4 });
      if (name === 'onload') {
        guard(d.onprogress, state, Object.assign({}, state, { lengthComputable: true, loaded: state._size, total: state._size, done: state._size, totalSize: state._size }));
      }
      guard(d.onreadystatechange, state, state);
      guard(d[name], state, state);
      guard(d.onloadend, state, state);
    }
    function deliver(status, statusText, headers, url, bytes){
      var type = (/^content-type:\s*(.*)$/im.exec(headers) || [])[1] || '';
      if (d.overrideMimeType) type = d.overrideMimeType;
      type = type.trim();
      var charset = (/charset=["']?([^"';\s]+)/i.exec(type) || [])[1] || 'utf-8';
      var result = { status: status, statusText: statusText, responseHeaders: headers, finalUrl: url };
      Object.defineProperty(result, '_size', { value: bytes.length });
      Object.defineProperty(state, '_size', { value: bytes.length });
      var kind = (d.responseType || '').toLowerCase();
      try {
        if (kind === 'arraybuffer') result.response = bytes.buffer;
        else if (kind === 'blob') result.response = new Blob([bytes], { type: type });
        else if (kind === 'stream') result.response = new Blob([bytes]).stream();
        else {
          var text;
          try { text = new TextDecoder(charset).decode(bytes); } catch (e) { text = new TextDecoder().decode(bytes); }
          result.responseText = result.response = text;
          if (kind === 'json') { try { result.response = JSON.parse(text); } catch (e) { result.response = null; } }
          if (kind === 'document') result.response = new DOMParser().parseFromString(text, /xml/.test(type) && !/html/.test(type) ? 'text/xml' : 'text/html');
        }
      } catch (e) { return finish('onerror', { error: String(e) }); }
      finish('onload', result);
    }
    var abort = new AbortController();
    if (d.timeout > 0) timer = setTimeout(function(){ finish('ontimeout'); abort.abort(); }, d.timeout);
    guard(d.onloadstart, state, state);

    (async function(){
      var url = new URL(d.url, location.href);
      var method = String(d.method || 'GET').toUpperCase();
      var headers = {}, names = {};
      Object.keys(d.headers || {}).forEach(function(k){ headers[k] = d.headers[k]; names[k.toLowerCase()] = true; });
      var hasBody = d.data !== undefined && d.data !== null && method !== 'GET' && method !== 'HEAD';

      // The site's own address goes through the page, which has its cookies.
      if (url.origin === location.origin && !d.anonymous && !names.referer && !names.cookie && !names['user-agent'] && !names.origin) {
        try {
          var r = await fetch(url.href, { method: method, headers: headers, body: hasBody ? d.data : undefined, credentials: 'include', signal: abort.signal });
          var list = '';
          r.headers.forEach(function(v, k){ list += k + ': ' + v + '\r\n'; });
          return deliver(r.status, r.statusText, list, r.url, new Uint8Array(await r.arrayBuffer()));
        } catch (e) { return finish('onerror', { error: String(e) }); }
      }
      var body = '';
      if (hasBody) {
        var packed = new Response(d.data), type = packed.headers.get('content-type');
        body = new Uint8Array(await packed.arrayBuffer()).toBase64();
        if (type && !names['content-type']) headers['Content-Type'] = type;
      }
      if (!names['user-agent']) headers['User-Agent'] = navigator.userAgent;
      waiting.push(function(){
        var id = ++seq;
        pending.set(id, function(m){
          if (over) return;
          if (m.error) return finish('onerror', { error: m.error });
          deliver(m.status, '', m.headers, m.url, Uint8Array.fromBase64(m.body));
        });
        if (over) { pending.delete(id); active--; return; }
        send('http', { id: id, method: method, url: url.href, headers: headers, body: body, timeout: d.timeout | 0 });
      });
      pump();
    })().catch(function(e){ finish('onerror', { error: String(e) }); });
    return { abort: function(){ finish('onabort'); abort.abort(); } };
  }
  function xhrPromise(d){
    var handle, p = new Promise(function(resolve, reject){
      var o = Object.assign({}, d);
      function also(name, settle){ var own = d[name]; o[name] = function(r){ guard(own, this, r); settle(r); }; }
      also('onload', resolve); also('onerror', reject); also('ontimeout', reject); also('onabort', reject);
      handle = xhr(o);
    });
    p.abort = function(){ handle.abort(); };
    return p;
  }

  // ---- hand out what the script was granted
  var all = {
    getValue: getValue, setValue: setValue, deleteValue: deleteValue,
    listValues: function(){ return Object.keys(values); },
    addValueChangeListener: function(key, fn){ var id = ++seq; listeners.set(id, { key: key, fn: fn }); return id; },
    removeValueChangeListener: function(id){ listeners.delete(id); },
    addStyle: addStyle, addElement: addElement,
    getResourceText: resourceText, getResourceURL: resourceURL,
    openInTab: openInTab, setClipboard: setClipboard,
    registerMenuCommand: registerMenu, unregisterMenuCommand: unregisterMenu,
    xmlhttpRequest: xhr, log: function(){ console.log.apply(console, arguments); }
  };
  var api = { GM: { info: cfg.info } };
  Object.keys(all).forEach(function(name){
    if (cfg.grants.indexOf('gm_' + name.toLowerCase()) < 0) return;
    api[name] = all[name];
    if (name === 'xmlhttpRequest') api.GM.xmlHttpRequest = xhrPromise;
    else api.GM[name === 'getResourceURL' ? 'getResourceUrl' : name] = function(){
      try { return Promise.resolve(all[name].apply(null, arguments)); } catch (e) { return Promise.reject(e); }
    };
  });
  api.start = function(run){
    if (cfg.runAt === 'document-start') return run();
    function go(){ cfg.runAt === 'document-idle' ? setTimeout(run, 0) : run(); }
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', go, { once: true });
    else go();
  };
  return api;
})(__ARONA_CONFIG__);
if (!__arona_api) return;
__arona_api.start(function(){
(function(GM, GM_info, unsafeWindow, GM_getValue, GM_setValue, GM_deleteValue, GM_listValues, GM_addValueChangeListener, GM_removeValueChangeListener, GM_addStyle, GM_addElement, GM_getResourceText, GM_getResourceURL, GM_openInTab, GM_setClipboard, GM_registerMenuCommand, GM_unregisterMenuCommand, GM_xmlhttpRequest, GM_log){
(function(){
/*__ARONA_CODE__*/
}).call(window);
})(__arona_api.GM, __arona_api.GM.info, window, __arona_api.getValue, __arona_api.setValue, __arona_api.deleteValue, __arona_api.listValues, __arona_api.addValueChangeListener, __arona_api.removeValueChangeListener, __arona_api.addStyle, __arona_api.addElement, __arona_api.getResourceText, __arona_api.getResourceURL, __arona_api.openInTab, __arona_api.setClipboard, __arona_api.registerMenuCommand, __arona_api.unregisterMenuCommand, __arona_api.xmlhttpRequest, __arona_api.log);
});
})();
