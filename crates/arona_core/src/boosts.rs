//! Boosts (CSS/JS/Tint/Element Zapper), Userscripts, and page bridge script compiler.
//!
//! Zero AI hooks. Uses local `window.chrome.webview.postMessage` only for:
//! - Shift+Click -> Peek
//! - Boost Element Zapper selector capture
//! - `<video>/<audio>` play/pause telemetry for the local Mini Media Player

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::model::{Boost, BoostTint, BoostVisual, Userscript};

/// Non-secret credential metadata pushed into top-frame page bridge for inline autofill dropdown.
/// Passwords are NEVER serialized here; they are sent only on explicit fill via [`compile_autofill_apply_script`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutofillCandidate {
    pub id: String,
    pub username: String,
    pub title: String,
    pub host: String,
    /// `login`, `address`, or `card`; selects which focused fields offer this entry.
    #[serde(default)]
    pub kind: String,
}

const HOVER_ZOOM_JS: &str = r#"
// 5b. Imagus-style Image Hover Expand (closed Shadow DOM, zero-dependency, viewport-fitted)
(() => {
  const HOST_ID = '__arona_hover_zoom_host';
  const DWELL_MS = 180;
  let host = null;
  let card = null;
  let previewImg = null;
  let metaEl = null;
  let activeEl = null;
  let lastRawTarget = null;
  let timer = null;
  let lastX = 0;
  let lastY = 0;
  let loadSeq = 0;
  let curFallbackIdx = 0;
  let curUrls = [];
  let curAlt = '';
  let curRect = null;
  let curFromHref = false;
  let shown = false;

  const isDirectImgUrl = (u) => {
    if (!u || !/^https?:\/\//i.test(u)) return false;
    return /\.(?:jpe?g|png|webp|gif|avif|bmp)(?:[?#]|$)/i.test(u)
      || /^https?:\/\/(?:pbs\.twimg\.com\/media\/|i\.redd\.it\/|preview\.redd\.it\/|i\.imgur\.com\/)/i.test(u);
  };

  const largestFromSrcset = (raw) => {
    if (!raw) return null;
    let bestUrl = null;
    let bestScore = -1;
    for (const part of raw.split(',')) {
      const tokens = part.trim().split(/\s+/);
      if (!tokens[0]) continue;
      let score = 1;
      if (tokens[1]) {
        const m = tokens[1].match(/^(\d+(?:\.\d+)?)([wx])$/i);
        if (m) score = parseFloat(m[1]) * (m[2].toLowerCase() === 'x' ? 1000 : 1);
      }
      if (score > bestScore) {
        bestScore = score;
        bestUrl = tokens[0];
      }
    }
    return bestUrl;
  };

  const upgradeUrl = (raw) => {
    if (!raw) return null;
    try {
      const u = new URL(raw, location.href);
      if (u.hostname === 'pbs.twimg.com' && u.pathname.startsWith('/media/')) {
        u.searchParams.set('name', 'orig');
        return u.href;
      }
      if (u.hostname === 'i.imgur.com') {
        const m = u.pathname.match(/^\/([A-Za-z0-9]{7})[sbtmlh](\.[a-z0-9]+)$/i);
        if (m) {
          u.pathname = '/' + m[1] + m[2];
          return u.href;
        }
      }
      if (u.hostname.endsWith('wikimedia.org') && u.pathname.includes('/thumb/')) {
        const stripped = u.pathname.replace('/thumb/', '/').replace(/\/[^/]+$/, '');
        if (stripped !== u.pathname) {
          u.pathname = stripped;
          return u.href;
        }
      }
      return u.href;
    } catch (_) {
      return null;
    }
  };

  const collectUrls = (el) => {
    const out = [];
    const push = (u) => {
      if (!u || typeof u !== 'string') return;
      try {
        const abs = new URL(u, location.href).href;
        if (!/^javascript:/i.test(abs) && !out.includes(abs)) out.push(abs);
      } catch (_) {}
    };
    const anchor = el.closest ? el.closest('a[href]') : null;
    const hrefImg = anchor && isDirectImgUrl(anchor.href) ? anchor.href : null;
    if (hrefImg) {
      push(upgradeUrl(hrefImg));
      push(hrefImg);
    }
    if (el.tagName === 'IMG') {
      const pic = el.closest ? el.closest('picture') : null;
      if (pic) {
        for (const s of pic.querySelectorAll('source[srcset]')) {
          push(largestFromSrcset(s.getAttribute('srcset')));
        }
      }
      const srcsetMax = largestFromSrcset(el.getAttribute('srcset'));
      if (srcsetMax) {
        push(upgradeUrl(srcsetMax));
        push(srcsetMax);
      }
      const baseSrc = el.currentSrc || el.getAttribute('src') || '';
      if (baseSrc && !/^data:image\/svg\+xml/i.test(baseSrc)) {
        push(upgradeUrl(baseSrc));
        push(baseSrc);
      }
    }
    return { urls: out, fromHref: !!hrefImg };
  };

  const ensureDom = () => {
    if (host && host.isConnected) return;
    host = document.createElement('div');
    host.id = HOST_ID;
    host.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483647;';
    const shadow = host.attachShadow({ mode: 'closed' });
    const style = document.createElement('style');
    style.textContent = `
      .wrap {
        position: fixed;
        display: none;
        flex-direction: column;
        border-radius: 8px;
        overflow: hidden;
        background: #0f1117;
        border: 1px solid rgba(255,255,255,0.16);
        box-shadow: 0 18px 50px rgba(0,0,0,0.68);
        opacity: 0;
        transform: scale(0.96);
        transition: opacity 110ms cubic-bezier(0.22,1,0.36,1), transform 110ms cubic-bezier(0.22,1,0.36,1);
        pointer-events: none;
      }
      .wrap.show {
        display: flex;
        opacity: 1;
        transform: scale(1);
      }
      img {
        display: block;
        width: 100%;
        height: 100%;
        object-fit: contain;
        background: #0b0d12;
      }
      .meta {
        padding: 4px 8px;
        font: 500 11px/1.3 -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
        color: rgba(235,238,247,0.88);
        background: rgba(15,17,23,0.92);
        border-top: 1px solid rgba(255,255,255,0.08);
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
      }
    `;
    card = document.createElement('div');
    card.className = 'wrap';
    previewImg = document.createElement('img');
    previewImg.referrerPolicy = 'no-referrer';
    metaEl = document.createElement('div');
    metaEl.className = 'meta';
    card.appendChild(previewImg);
    card.appendChild(metaEl);
    shadow.appendChild(style);
    shadow.appendChild(card);
    (document.documentElement || document.body).appendChild(host);
  };

  const placeCard = (natW, natH) => {
    if (!card || !natW || !natH) return;
    const margin = 12;
    const capH = 24;
    const maxW = Math.max(120, Math.floor(window.innerWidth * 0.94) - margin * 2);
    const maxH = Math.max(120, Math.floor(window.innerHeight * 0.94) - margin * 2 - capH);
    const ratio = Math.min(1, maxW / natW, maxH / natH);
    const drawW = Math.max(48, Math.round(natW * ratio));
    const drawH = Math.max(48, Math.round(natH * ratio));
    const totalH = drawH + capH;

    previewImg.style.width = drawW + 'px';
    previewImg.style.height = drawH + 'px';
    metaEl.style.maxWidth = drawW + 'px';

    const spaceRight = window.innerWidth - lastX - 18 - margin;
    const spaceLeft = lastX - 18 - margin;
    let left = (spaceRight >= drawW || spaceRight >= spaceLeft)
      ? lastX + 18
      : lastX - drawW - 18;
    left = Math.max(margin, Math.min(left, window.innerWidth - drawW - margin));

    let top = lastY - Math.round(totalH * 0.35);
    top = Math.max(margin, Math.min(top, window.innerHeight - totalH - margin));

    card.style.left = left + 'px';
    card.style.top = top + 'px';
  };

  const hide = () => {
    if (!shown && !timer && !activeEl) return;
    clearTimeout(timer);
    timer = null;
    loadSeq += 1;
    activeEl = null;
    shown = false;
    if (card) {
      card.classList.remove('show');
      card.style.display = 'none';
    }
    if (previewImg) previewImg.removeAttribute('src');
  };

  const loadNextUrl = (seq) => {
    if (seq !== loadSeq || curFallbackIdx >= curUrls.length) {
      if (seq === loadSeq) hide();
      return;
    }
    ensureDom();
    const url = curUrls[curFallbackIdx++];
    previewImg.onload = () => {
      if (seq !== loadSeq || !activeEl) return;
      const nw = previewImg.naturalWidth || 0;
      const nh = previewImg.naturalHeight || 0;
      if (nw < 32 || nh < 32) { hide(); return; }
      if (!curFromHref && curRect && nw <= curRect.width * 1.12 && nh <= curRect.height * 1.12) {
        hide();
        return;
      }
      metaEl.textContent = curAlt ? `${nw} × ${nh} · ${curAlt}` : `${nw} × ${nh}`;
      card.style.display = 'flex';
      placeCard(nw, nh);
      shown = true;
      requestAnimationFrame(() => {
        if (seq === loadSeq && card) card.classList.add('show');
      });
    };
    previewImg.onerror = () => {
      if (seq === loadSeq) loadNextUrl(seq);
    };
    previewImg.src = url;
  };

  const findCandidate = (rawTarget) => {
    if (!rawTarget || !rawTarget.closest) return null;
    if (zapActive || document.getElementById('arona-reader-overlay')) return null;
    if (rawTarget.closest('#' + HOST_ID + ', #__arc_zap_overlay, #__arc_cws_install_btn')) return null;
    const img = rawTarget.closest('img');
    if (img) {
      return { el: img };
    }
    const anchor = rawTarget.closest('a[href]');
    if (anchor && isDirectImgUrl(anchor.href)) {
      return { el: anchor };
    }
    return null;
  };

  const startDwell = (cand, delayMs) => {
    const collected = collectUrls(cand.el);
    if (!collected.urls.length) return;
    hide();
    activeEl = cand.el;
    curUrls = collected.urls;
    curFallbackIdx = 0;
    curFromHref = collected.fromHref;
    curRect = null;
    curAlt = (cand.el.getAttribute && (cand.el.getAttribute('alt') || cand.el.getAttribute('title') || ''))
      .replace(/\s+/g, ' ')
      .trim()
      .slice(0, 64);
    const seq = ++loadSeq;
    timer = setTimeout(() => {
      timer = null;
      if (seq !== loadSeq || !activeEl || !activeEl.isConnected) return;
      if (!curFromHref) {
        curRect = activeEl.getBoundingClientRect();
        if (curRect.width < 28 || curRect.height < 28) {
          hide();
          return;
        }
      }
      loadNextUrl(seq);
    }, delayMs);
  };

  const onMove = (e) => {
    lastX = e.clientX;
    lastY = e.clientY;
    if (e.buttons !== 0) { if (shown || timer) hide(); return; }
    if (shown && previewImg && previewImg.naturalWidth) {
      placeCard(previewImg.naturalWidth, previewImg.naturalHeight);
    }
    const target = e.target;
    if (target === lastRawTarget) return;
    lastRawTarget = target;
    if (!(target instanceof Element) || (target.tagName !== 'IMG' && !target.closest('a[href]'))) {
      if (activeEl || timer) hide();
      return;
    }
    const cand = findCandidate(target);
    if (!cand) {
      if (activeEl || timer) hide();
      return;
    }
    if (cand.el === activeEl) return;
    startDwell(cand, DWELL_MS);
  };

  window.addEventListener('mousemove', onMove, { capture: true, passive: true });

  window.addEventListener('touchstart', (e) => {
    if (!e.touches || e.touches.length !== 1) { hide(); return; }
    const t = e.touches[0];
    lastX = t.clientX;
    lastY = t.clientY;
    const cand = findCandidate(e.target);
    if (!cand) return;
    startDwell(cand, 360);
  }, { capture: true, passive: true });
  window.addEventListener('touchmove', (e) => {
    if (!e.touches || !e.touches.length) return;
    const t = e.touches[0];
    if (Math.abs(t.clientX - lastX) > 14 || Math.abs(t.clientY - lastY) > 14) {
      hide();
    }
  }, { capture: true, passive: true });
  window.addEventListener('touchend', hide, true);
  window.addEventListener('touchcancel', hide, true);
  window.addEventListener('mousedown', hide, true);
  window.addEventListener('scroll', hide, { capture: true, passive: true });
  document.addEventListener('mouseleave', hide, true);
  window.addEventListener('blur', hide, true);
  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && (shown || timer)) {
      hide();
    }
  }, true);
})();
"#;

const VIDEO_CONTROLS_JS: &str = r##"
// 5c. Floating Video Controls Pill (Shadow DOM, speed/frame-step/frame-capture)
(() => {
  if (window.__aronaVideoCtlInstalled) return;
  window.__aronaVideoCtlInstalled = true;

  let host = null;
  let pill = null;
  let speedBtn = null;
  let activeVideo = null;
  let hoveredVideo = null;
  let pillHovered = false;
  let lastCustomSpeed = 1.5;
  let flashUntil = 0;
  let flashTimer = null;
  let corsResetTimer = null;
  let corsActive = false;

  const isIgnoredPreview = (v) =>
    !!(v && v.muted && v.closest && v.closest('ytd-thumbnail, ytd-moving-thumbnail-renderer, #mouseover-overlay, ytd-video-preview'));

  const isEligibleVideo = (v) => {
    if (!v || !v.isConnected || isIgnoredPreview(v)) return false;
    const r = v.getBoundingClientRect();
    return r.width >= 160
      && r.height >= 90
      && r.bottom > 0
      && r.right > 0
      && r.top < window.innerHeight
      && r.left < window.innerWidth;
  };

  const formatSpeed = (rate) => {
    const clean = Math.round(rate * 100) / 100;
    const s = clean.toFixed(2).replace(/0$/, '');
    return `${s}×`;
  };

  const updateSpeedLabel = (v) => {
    if (!speedBtn || corsActive) return;
    const rate = v && Number.isFinite(v.playbackRate) ? v.playbackRate : 1;
    speedBtn.textContent = formatSpeed(rate);
  };

  const positionPill = (v) => {
    if (!pill || !v || !v.isConnected) return;
    const r = v.getBoundingClientRect();
    const left = Math.max(8, Math.min(window.innerWidth - 220, Math.round(r.left + 10)));
    const top = Math.max(8, Math.min(window.innerHeight - 38, Math.round(r.top + 10)));
    pill.style.left = `${left}px`;
    pill.style.top = `${top}px`;
  };

  const syncVisibility = () => {
    if (!pill) return;
    if (window.__aronaPipVideo) {
      hoveredVideo = null;
      pillHovered = false;
      pill.style.display = 'none';
      return;
    }
    const flashing = Date.now() < flashUntil;
    const target = (hoveredVideo && isEligibleVideo(hoveredVideo))
      ? hoveredVideo
      : ((pillHovered || flashing) && activeVideo && isEligibleVideo(activeVideo) ? activeVideo : null);
    if (!target) {
      pill.style.display = 'none';
      return;
    }
    activeVideo = target;
    positionPill(target);
    updateSpeedLabel(target);
    pill.style.display = 'flex';
    pill.style.opacity = (pillHovered || flashing) ? '0.95' : '0.22';
  };

  const flash = (ms = 1400) => {
    if (window.__aronaPipVideo) {
      syncVisibility();
      return;
    }
    ensureDom();
    flashUntil = Date.now() + ms;
    if (flashTimer) clearTimeout(flashTimer);
    flashTimer = setTimeout(() => {
      flashTimer = null;
      syncVisibility();
    }, ms + 20);
    syncVisibility();
  };

  const showCors = () => {
    ensureDom();
    corsActive = true;
    if (speedBtn) speedBtn.textContent = 'CORS';
    if (corsResetTimer) clearTimeout(corsResetTimer);
    corsResetTimer = setTimeout(() => {
      corsActive = false;
      corsResetTimer = null;
      updateSpeedLabel(activeVideo);
    }, 1200);
    flash(1200);
  };

  const setSpeed = (v, rate) => {
    if (!v) return;
    const clamped = Math.max(0.25, Math.min(4.0, Math.round(rate * 100) / 100));
    if (Math.abs(clamped - 1.0) > 0.001) lastCustomSpeed = clamped;
    v.playbackRate = clamped;
    activeVideo = v;
    corsActive = false;
    updateSpeedLabel(v);
  };

  const stepSpeed = (v, delta) => {
    if (!v) return;
    setSpeed(v, (v.playbackRate || 1) + delta);
  };

  const toggleSpeed = (v) => {
    if (!v) return;
    const cur = Math.round((v.playbackRate || 1) * 100) / 100;
    if (Math.abs(cur - 1.0) < 0.01) {
      setSpeed(v, lastCustomSpeed);
    } else {
      lastCustomSpeed = cur;
      setSpeed(v, 1.0);
    }
  };

  const stepFrame = (v, dir) => {
    if (!v) return;
    v.pause();
    const dt = dir / 30;
    const next = v.currentTime + dt;
    const maxT = Number.isFinite(v.duration) ? v.duration : next;
    v.currentTime = Math.max(0, Math.min(maxT, next));
    activeVideo = v;
  };

  const captureFrame = (v) => {
    if (!v || !v.videoWidth || !v.videoHeight) return;
    const canvas = document.createElement('canvas');
    canvas.width = v.videoWidth;
    canvas.height = v.videoHeight;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    try {
      ctx.drawImage(v, 0, 0, canvas.width, canvas.height);
      canvas.toBlob((blob) => {
        if (!blob) {
          showCors();
          return;
        }
        const now = new Date();
        const pad = (n) => String(n).padStart(2, '0');
        const ts = `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = `video-frame-${ts}.png`;
        a.style.display = 'none';
        (document.body || document.documentElement).appendChild(a);
        a.click();
        a.remove();
        setTimeout(() => URL.revokeObjectURL(url), 1000);
      }, 'image/png');
    } catch (_) {
      showCors();
    }
  };

  const ensureDom = () => {
    if (host && host.isConnected) return;
    const rootTarget = document.documentElement || document.body;
    if (!rootTarget) return;
    host = document.createElement('div');
    host.id = '__arona_video_ctl_host';
    host.style.cssText = 'position:fixed;left:0;top:0;width:0;height:0;pointer-events:none;z-index:2147483647;';
    const shadow = host.attachShadow({ mode: 'open' });
    const style = document.createElement('style');
    style.textContent = `
      .wrap { position: fixed; inset: 0; pointer-events: none; }
      .pill {
        position: fixed;
        display: none;
        align-items: center;
        gap: 2px;
        padding: 3px 6px;
        border-radius: 999px;
        background: rgba(16, 18, 24, 0.82);
        backdrop-filter: blur(8px);
        -webkit-backdrop-filter: blur(8px);
        border: 1px solid rgba(255, 255, 255, 0.14);
        box-shadow: 0 4px 16px rgba(0, 0, 0, 0.35);
        color: #f4f4f6;
        font: 600 11px/1 system-ui, -apple-system, sans-serif;
        pointer-events: auto;
        user-select: none;
        transition: opacity 140ms ease;
      }
      button {
        appearance: none;
        border: 0;
        background: transparent;
        color: inherit;
        font: inherit;
        min-width: 22px;
        height: 22px;
        padding: 0 5px;
        border-radius: 999px;
        cursor: pointer;
        display: inline-flex;
        align-items: center;
        justify-content: center;
      }
      button:hover { background: rgba(255, 255, 255, 0.16); }
      .spd { min-width: 38px; }
      .sep { width: 1px; height: 12px; background: rgba(255, 255, 255, 0.16); margin: 0 2px; }
    `;
    const wrap = document.createElement('div');
    wrap.className = 'wrap';
    pill = document.createElement('div');
    pill.className = 'pill';

    const makeBtn = (label, title, onClick, cls) => {
      const b = document.createElement('button');
      b.type = 'button';
      if (cls) b.className = cls;
      b.title = title;
      b.textContent = label;
      b.addEventListener('click', (e) => {
        e.preventDefault();
        e.stopPropagation();
        onClick();
      });
      return b;
    };

    const slowerBtn = makeBtn('−', 'Slower (S)', () => { if (activeVideo) stepSpeed(activeVideo, -0.25); });
    speedBtn = makeBtn('1.0×', 'Toggle 1.0× (R)', () => { if (activeVideo) toggleSpeed(activeVideo); }, 'spd');
    const fasterBtn = makeBtn('+', 'Faster (D)', () => { if (activeVideo) stepSpeed(activeVideo, 0.25); });
    const sep1 = document.createElement('span');
    sep1.className = 'sep';
    const backBtn = makeBtn('◀', 'Step back 1/30s (,)', () => { if (activeVideo) stepFrame(activeVideo, -1); });
    const fwdBtn = makeBtn('▶', 'Step forward 1/30s (.)', () => { if (activeVideo) stepFrame(activeVideo, 1); });
    const sep2 = document.createElement('span');
    sep2.className = 'sep';
    const shotBtn = document.createElement('button');
    shotBtn.type = 'button';
    shotBtn.title = 'Save frame as PNG';
    shotBtn.innerHTML = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M23 19a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4l2-3h6l2 3h4a2 2 0 0 1 2 2z"/><circle cx="12" cy="13" r="4"/></svg>';
    shotBtn.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      if (activeVideo) captureFrame(activeVideo);
    });

    pill.addEventListener('mouseenter', () => {
      pillHovered = true;
      syncVisibility();
    });
    pill.addEventListener('mouseleave', () => {
      pillHovered = false;
      syncVisibility();
    });

    pill.append(slowerBtn, speedBtn, fasterBtn, sep1, backBtn, fwdBtn, sep2, shotBtn);
    wrap.appendChild(pill);
    shadow.append(style, wrap);
    rootTarget.appendChild(host);
  };

  const findVideoAtPoint = (target, x, y) => {
    const direct = target && target.closest ? target.closest('video') : null;
    if (direct && isEligibleVideo(direct)) return direct;
    const videos = document.querySelectorAll('video');
    for (const v of videos) {
      if (!isEligibleVideo(v)) continue;
      const r = v.getBoundingClientRect();
      if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) return v;
    }
    return null;
  };

  const pickActiveVideo = () => {
    if (hoveredVideo && isEligibleVideo(hoveredVideo)) return hoveredVideo;
    let best = null;
    let bestScore = -1;
    for (const v of document.querySelectorAll('video')) {
      if (!isEligibleVideo(v)) continue;
      const r = v.getBoundingClientRect();
      const playingBoost = (!v.paused && !v.ended) ? 1e12 : 0;
      const score = playingBoost + r.width * r.height;
      if (score > bestScore) {
        bestScore = score;
        best = v;
      }
    }
    return best;
  };

  window.addEventListener('mousemove', (e) => {
    if (window.__aronaPipVideo) {
      if (pill && pill.style.display !== 'none') syncVisibility();
      return;
    }
    const path = e.composedPath ? e.composedPath() : [];
    if (pill && path.includes(pill)) {
      pillHovered = true;
      syncVisibility();
      return;
    }
    const v = findVideoAtPoint(e.target, e.clientX, e.clientY);
    if (v !== hoveredVideo) {
      hoveredVideo = v;
      if (v) {
        ensureDom();
        activeVideo = v;
      }
      syncVisibility();
    } else if (v && pill && pill.style.display !== 'none') {
      positionPill(v);
    }
  }, { capture: true, passive: true });

  document.addEventListener('mouseleave', () => {
    hoveredVideo = null;
    pillHovered = false;
    syncVisibility();
  }, true);

  window.addEventListener('scroll', () => {
    if (activeVideo && pill && pill.style.display !== 'none') {
      if (isEligibleVideo(activeVideo)) positionPill(activeVideo);
      else {
        hoveredVideo = null;
        syncVisibility();
      }
    }
  }, { capture: true, passive: true });

  window.addEventListener('resize', () => {
    if (window.__aronaPipVideo && pill && pill.style.display !== 'none') syncVisibility();
  }, { passive: true });

  window.addEventListener('keydown', (e) => {
    if (window.__aronaPipVideo) {
      if (pill && pill.style.display !== 'none') syncVisibility();
      return;
    }
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const path = e.composedPath ? e.composedPath() : [e.target];
    for (const node of path) {
      if (!node || node.nodeType !== 1) continue;
      const tag = node.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || node.isContentEditable) return;
    }
    const key = e.key;
    const isSpeedKey = key === 's' || key === 'S' || key === 'd' || key === 'D' || key === 'r' || key === 'R';
    const isStepKey = key === ',' || key === '.';
    if (!isSpeedKey && !isStepKey) return;
    if (isStepKey && /(^|\.)youtube\.com$/i.test(location.hostname || '')) return;
    const v = pickActiveVideo();
    if (!v) return;
    e.preventDefault();
    activeVideo = v;
    if (key === 's' || key === 'S') stepSpeed(v, -0.25);
    else if (key === 'd' || key === 'D') stepSpeed(v, 0.25);
    else if (key === 'r' || key === 'R') toggleSpeed(v);
    else if (key === ',') stepFrame(v, -1);
    else if (key === '.') stepFrame(v, 1);
    flash(1400);
  }, true);
})();
"##;

const AUTOFILL_BRIDGE_JS: &str = r#"
// 5. Local DPAPI Vault Autofill Bridge (metadata-only dropdown + React-safe setter + Save Login probe)
if (window === window.top) {
  let afCandidates = [];
  let afActiveInput = null;
  let afActiveKind = null;
  let afHost = null;
  let afShadow = null;
  let afMenuVisible = false;
  let afSelectedIdx = -1;
  let afFiltered = [];
  let afLastProbeAt = 0;
  let lastTypedUsername = '';
  let lastAutofilledUser = null;
  let lastAutofilledPass = null;
  let lastSubmittedKey = '';
  const boundDocs = new WeakSet();

  const nativeInputSetter = (() => {
    try {
      const desc = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value');
      return desc && typeof desc.set === 'function' ? desc.set : null;
    } catch (_) {
      return null;
    }
  })();

  const isElementVisible = (el) => {
    if (!el || !el.isConnected) return false;
    try {
      const doc = el.ownerDocument || document;
      const win = doc.defaultView || window;
      const style = win.getComputedStyle(el);
      if (!style || style.display === 'none' || style.visibility === 'hidden' || style.opacity === '0') {
        return false;
      }
      const r = el.getBoundingClientRect();
      return r.width >= 8 && r.height >= 8;
    } catch (_) {
      return false;
    }
  };

  const labelTextForInput = (el) => {
    const parts = [];
    if (el.name) parts.push(el.name);
    if (el.id) parts.push(el.id);
    if (el.placeholder) parts.push(el.placeholder);
    const aria = el.getAttribute && el.getAttribute('aria-label');
    if (aria) parts.push(aria);
    try {
      if (el.labels && el.labels.length) {
        for (const lbl of el.labels) {
          if (lbl.textContent) parts.push(lbl.textContent);
        }
      }
    } catch (_) {}
    return parts.join(' ').toLowerCase();
  };

  const isNonLoginField = (el) => {
    const ac = (el.getAttribute && el.getAttribute('autocomplete') || '').toLowerCase();
    if (ac === 'one-time-code' || ac.startsWith('cc-') || ac === 'postal-code') return true;
    const type = (el.type || 'text').toLowerCase();
    if (type === 'search') return true;
    const inputMode = (el.inputMode || (el.getAttribute && el.getAttribute('inputmode')) || '').toLowerCase();
    if (inputMode === 'search') return true;
    const role = (el.getAttribute && el.getAttribute('role') || '').toLowerCase();
    if (role === 'searchbox') return true;
    const hints = labelTextForInput(el);
    if (/searchbox|twotabsearch|keywords/.test(hints)) return true;
    return /\b(search|query|otp|2fa|totp|mfa|verification|captcha|coupon|promo|zip|postal|card|cvv|cvc)\b/.test(hints);
  };

  const attachDocListeners = (doc) => {
    if (!doc || boundDocs.has(doc)) return;
    boundDocs.add(doc);
    doc.addEventListener('focusin', onDocFocusIn, true);
    doc.addEventListener('click', onDocClick, true);
    doc.addEventListener('input', onDocInput, true);
    doc.addEventListener('keydown', onDocKeyDown, true);
    doc.addEventListener('submit', onDocSubmit, true);
  };

  const collectInputs = (root, out) => {
    if (!root) return;
    attachDocListeners(root.nodeType === 9 ? root : root.ownerDocument);
    let nodes = [];
    try {
      // Never descend into (srcdoc/about:blank) iframes: only this document's own fields.
      nodes = root.querySelectorAll('input');
    } catch (_) {
      return;
    }
    for (const node of nodes) {
      out.push(node);
      if (node.shadowRoot) {
        collectInputs(node.shadowRoot, out);
      }
    }
  };

  const allPageInputs = () => {
    const out = [];
    collectInputs(document, out);
    return out;
  };

  const classifyInput = (el, inputsHint) => {
    if (!el || el.tagName !== 'INPUT') return null;
    if (el.disabled || el.readOnly) return null;
    const type = (el.type || 'text').toLowerCase();
    if (['hidden', 'submit', 'button', 'reset', 'checkbox', 'radio', 'file', 'image', 'range', 'color', 'date', 'time', 'number'].includes(type)) {
      return null;
    }
    if (isNonLoginField(el)) return null;

    const ac = (el.getAttribute && el.getAttribute('autocomplete') || '').toLowerCase().trim();
    if (type === 'password' || ac === 'current-password' || ac === 'new-password') {
      return isElementVisible(el) ? 'password' : null;
    }
    if (type === 'email' || ac === 'username' || ac === 'email') {
      return isElementVisible(el) ? 'username' : null;
    }
    if (type === 'text' || type === 'tel' || type === '') {
      const hints = labelTextForInput(el);
      if (/\b(user|username|userid|login|email|e-mail|account|handle|identifier|phone|mobile)\b/.test(hints)) {
        return isElementVisible(el) ? 'username' : null;
      }
      if (inputsHint && inputsHint.length === 0) return null;
      if (!isElementVisible(el)) return null;
      const list = inputsHint || (el.form ? Array.from(el.form.elements || []).filter((n) => n.tagName === 'INPUT') : allPageInputs());
      const scope = el.form && inputsHint ? list.filter((i) => i.form === el.form) : list;
      const idx = scope.indexOf(el);
      if (idx >= 0) {
        const nextPw = scope.slice(idx + 1, idx + 4).find((i) => (i.type || '').toLowerCase() === 'password' && isElementVisible(i));
        if (nextPw) return 'username';
      }
    }
    return null;
  };

  // Address / card field detection: autocomplete tokens first, then name/id/label heuristics.
  const AC_FIELD = {
    'name': 'name', 'given-name': 'given', 'family-name': 'family', 'organization': 'organization',
    'street-address': 'street', 'address-line1': 'street', 'address-line2': 'street2',
    'address-level2': 'city', 'address-level1': 'region', 'postal-code': 'postal',
    'country': 'country', 'country-name': 'country', 'email': 'email', 'tel': 'tel',
    'cc-name': 'cc-name', 'cc-number': 'cc-number', 'cc-exp': 'cc-exp',
    'cc-exp-month': 'cc-exp-month', 'cc-exp-year': 'cc-exp-year',
  };
  const HINT_FIELDS = [
    [/cvv|cvc|csc|security.?code/, null],
    [/e-?mail/, 'email'],
    [/phone|mobile|\btel\b/, 'tel'],
    [/card.?num|cc.?num|credit.?card|cardnumber/, 'cc-number'],
    [/name.?on.?card|card.?holder|cc.?name/, 'cc-name'],
    [/exp.*month|cc.?month/, 'cc-exp-month'],
    [/exp.*year|cc.?year/, 'cc-exp-year'],
    [/expir|cc.?exp/, 'cc-exp'],
    [/post.?code|zip|postal/, 'postal'],
    [/\bcity\b|town|locality/, 'city'],
    [/\bstate\b|province|region|county/, 'region'],
    [/country/, 'country'],
    [/address.?(line)?.?2|apartment|suite/, 'street2'],
    [/street|address/, 'street'],
    [/company|organi[sz]ation/, 'organization'],
    [/first.?name|given.?name|fname/, 'given'],
    [/last.?name|surname|family.?name|lname/, 'family'],
    [/full.?name|^name$/, 'name'],
  ];
  const formFieldKind = (el) => {
    if (!el || (el.tagName !== 'INPUT' && el.tagName !== 'SELECT')) return null;
    const type = (el.type || 'text').toLowerCase();
    if (['hidden', 'submit', 'button', 'reset', 'checkbox', 'radio', 'file', 'image', 'range', 'color', 'password', 'search'].includes(type)) return null;
    const ac = ((el.getAttribute && el.getAttribute('autocomplete')) || '').toLowerCase().split(/\s+/)
      .filter((t) => t && !t.startsWith('section-') && !['shipping', 'billing', 'home', 'work', 'mobile'].includes(t)).pop() || '';
    if (AC_FIELD[ac]) return AC_FIELD[ac];
    if (ac === 'cc-csc' || ac === 'one-time-code') return null;
    const hints = labelTextForInput(el);
    for (const [re, field] of HINT_FIELDS) {
      if (re.test(hints)) return field;
    }
    if (type === 'email') return 'email';
    if (type === 'tel') return 'tel';
    return null;
  };
  const fieldGroup = (f) => (f ? (f.startsWith('cc-') ? 'card' : 'address') : null);
  const fillScope = (el) => {
    const root = (el && el.form) || (el && el.ownerDocument) || document;
    try { return Array.from(root.querySelectorAll('input, select')); } catch (_) { return []; }
  };
  const isNewPassword = (el) => /new-password/.test(((el && el.getAttribute && el.getAttribute('autocomplete')) || '').toLowerCase());
  // Menu kind for a focused input: 'card' | 'address' | 'username' | 'password' | null.
  const fillKindFor = (el) => {
    if (!el || el.tagName !== 'INPUT' || el.disabled || el.readOnly) return null;
    const type = (el.type || 'text').toLowerCase();
    if (['hidden', 'submit', 'button', 'reset', 'checkbox', 'radio', 'file', 'image', 'range', 'color', 'date', 'time', 'number', 'search'].includes(type)) {
      return null;
    }
    const f = formFieldKind(el);
    const g = fieldGroup(f);
    if (g === 'card') return isElementVisible(el) ? 'card' : null;
    if (g === 'address') {
      if (!isElementVisible(el)) return null;
      // email/tel/name alone are ambiguous with login forms: require a real address field nearby.
      if (!['email', 'tel', 'name'].includes(f)) return 'address';
      if (fillScope(el).some((i) => ['street', 'city', 'postal', 'region', 'country'].includes(formFieldKind(i)))) return 'address';
    }
    return classifyInput(el);
  };
  const findLoginFields = (anchorEl) => {
    const inputs = allPageInputs();
    let userEl = null;
    let passEl = null;
    const anchorForm = anchorEl && anchorEl.form ? anchorEl.form : null;
    const primary = anchorForm ? inputs.filter((i) => i.form === anchorForm) : inputs;
    const ordered = primary.concat(inputs.filter((i) => primary.indexOf(i) === -1));

    if (anchorEl && anchorEl.isConnected) {
      const kind = classifyInput(anchorEl, inputs);
      if (kind === 'password') passEl = anchorEl;
      if (kind === 'username') userEl = anchorEl;
    }

    for (const el of ordered) {
      if (!passEl && classifyInput(el, inputs) === 'password') {
        passEl = el;
        break;
      }
    }

    const scopeForUser = passEl && passEl.form
      ? ordered.filter((i) => i.form === passEl.form)
      : ordered;
    if (!userEl) {
      const passIdx = passEl ? scopeForUser.indexOf(passEl) : -1;
      const searchPool = passIdx > 0 ? scopeForUser.slice(0, passIdx).reverse() : scopeForUser;
      for (const el of searchPool) {
        if (classifyInput(el, inputs) === 'username') {
          userEl = el;
          break;
        }
      }
    }
    if (!userEl && scopeForUser.length && passEl) {
      const passIdx = scopeForUser.indexOf(passEl);
      for (let i = passIdx - 1; i >= 0; i--) {
        const el = scopeForUser[i];
        const t = (el.type || 'text').toLowerCase();
        if ((t === 'text' || t === 'email' || t === 'tel') && !el.disabled && !el.readOnly && isElementVisible(el) && !isNonLoginField(el)) {
          userEl = el;
          break;
        }
      }
    }
    return { userEl, passEl };
  };

  const setNativeValue = (el, val) => {
    if (!el) return false;
    try { el.focus(); } catch (_) {}
    try {
      if (nativeInputSetter) {
        nativeInputSetter.call(el, val);
      } else {
        el.value = val;
      }
      if (el._valueTracker && typeof el._valueTracker.setValue === 'function') {
        el._valueTracker.setValue(val ? '' : '__arc_prev__');
      }
      try {
        el.dispatchEvent(new InputEvent('input', {
          bubbles: true,
          cancelable: true,
          data: val,
          inputType: 'insertReplacementText',
        }));
      } catch (_) {
        el.dispatchEvent(new Event('input', { bubbles: true, cancelable: true }));
      }
      el.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    } catch (_) {
      return false;
    }
  };

  const getRectInTopViewport = (el) => {
    const r = el.getBoundingClientRect();
    let left = r.left;
    let top = r.top;
    try {
      let win = el.ownerDocument && el.ownerDocument.defaultView;
      while (win && win !== window.top && win.frameElement) {
        const fr = win.frameElement.getBoundingClientRect();
        left += fr.left;
        top += fr.top;
        win = win.frameElement.ownerDocument && win.frameElement.ownerDocument.defaultView;
      }
    } catch (_) {}
    return { left, top, width: r.width, height: r.height, bottom: top + r.height };
  };

  const ensureAfMenu = () => {
    if (afShadow) return afShadow;
    const parent = document.documentElement || document.body;
    if (!parent) return null;
    afHost = document.createElement('div');
    afHost.id = '__arc_autofill_host';
    afHost.style.cssText = 'position:fixed;top:0;left:0;width:0;height:0;z-index:2147483647;pointer-events:none;';
    parent.appendChild(afHost);
    afShadow = afHost.attachShadow({ mode: 'closed' });
    const style = document.createElement('style');
    style.textContent = `
      .panel {
        position: fixed;
        min-width: 240px;
        max-width: 360px;
        max-height: 240px;
        overflow-y: auto;
        background: #14161c;
        color: #f3f4f6;
        border: 1px solid rgba(255,255,255,0.16);
        border-radius: 10px;
        box-shadow: 0 14px 34px rgba(0,0,0,0.55);
        padding: 6px;
        font-family: "Segoe UI", system-ui, -apple-system, sans-serif;
        pointer-events: auto;
        display: none;
        box-sizing: border-box;
      }
      .hdr {
        font-size: 11px;
        color: rgba(255,255,255,0.58);
        padding: 4px 8px 6px;
        display: flex;
        justify-content: space-between;
        border-bottom: 1px solid rgba(255,255,255,0.08);
        margin-bottom: 4px;
      }
      .row {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 10px;
        padding: 7px 9px;
        border-radius: 7px;
        cursor: pointer;
        user-select: none;
      }
      .row:hover, .row.sel {
        background: rgba(99, 102, 241, 0.24);
      }
      .left {
        display: flex;
        align-items: center;
        gap: 8px;
        min-width: 0;
      }
      .user {
        font-size: 12.5px;
        font-weight: 500;
        color: #f9fafb;
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
      }
      .host {
        font-size: 11px;
        color: rgba(255,255,255,0.54);
        flex-shrink: 0;
      }
    `;
    const panel = document.createElement('div');
    panel.className = 'panel';
    afShadow.appendChild(style);
    afShadow.appendChild(panel);
    return afShadow;
  };

  const hideMenu = () => {
    afMenuVisible = false;
    afSelectedIdx = -1;
    if (!afShadow) return;
    const panel = afShadow.querySelector('.panel');
    if (panel) panel.style.display = 'none';
  };

  // Where the field is, in physical pixels of this page, so Arona's own menu can open under it.
  const fieldBox = (el) => {
    if (!isElementVisible(el)) return null;
    const r = getRectInTopViewport(el);
    return [r.left, r.top, r.width, r.height].map((v) => Math.round(v * (window.devicePixelRatio || 1)));
  };

  const requestFillCandidate = (cand, event) => {
    if (!event || event.isTrusted !== true) return;
    if (!cand || !cand.id) return;
    hideMenu();
    post({ type: 'autofill_request', entry_id: cand.id, field: fieldBox(afActiveInput) });
  };

  const menuPool = () => {
    const wanted = afActiveKind === 'address' || afActiveKind === 'card' ? afActiveKind : 'login';
    const pool = afCandidates.filter((c) => (c.kind || 'login') === wanted);
    if (afActiveKind === 'password' && isNewPassword(afActiveInput)) {
      pool.unshift({ id: 'generate', kind: 'generate', username: 'Use a strong generated password', host: '' });
    }
    return pool;
  };

  const renderMenu = () => {
    const pool = menuPool();
    if (!afActiveInput || !afActiveInput.isConnected || !isElementVisible(afActiveInput) || pool.length === 0) {
      hideMenu();
      return;
    }
    const q = afActiveKind === 'username' ? (afActiveInput.value || '').trim().toLowerCase() : '';
    afFiltered = q
      ? pool.filter((c) => (c.username || '').toLowerCase().includes(q) || (c.host || '').toLowerCase().includes(q))
      : pool.slice();
    if (afFiltered.length === 0) {
      afFiltered = pool.slice();
    }
    const sh = ensureAfMenu();
    if (!sh) return;
    const panel = sh.querySelector('.panel');
    if (!panel) return;
    panel.innerHTML = '';

    const hdr = document.createElement('div');
    hdr.className = 'hdr';
    const lbl = document.createElement('span');
    lbl.textContent = afActiveKind === 'address' ? 'Saved Addresses' : afActiveKind === 'card' ? 'Saved Cards' : 'DPAPI Vault Passwords';
    const shortcut = document.createElement('span');
    shortcut.textContent = afActiveKind === 'address' || afActiveKind === 'card' ? '' : 'Ctrl+Shift+L';
    hdr.appendChild(lbl);
    hdr.appendChild(shortcut);
    panel.appendChild(hdr);

    if (afSelectedIdx >= afFiltered.length) afSelectedIdx = afFiltered.length - 1;

    afFiltered.forEach((cand, idx) => {
      const row = document.createElement('div');
      row.className = 'row' + (idx === afSelectedIdx ? ' sel' : '');
      const left = document.createElement('div');
      left.className = 'left';
      const ico = document.createElement('span');
      ico.textContent = ({ address: '🏠', card: '💳', generate: '✨' })[cand.kind] || '🔑';
      const u = document.createElement('span');
      u.className = 'user';
      u.textContent = cand.username || '(no username)';
      left.appendChild(ico);
      left.appendChild(u);
      const h = document.createElement('span');
      h.className = 'host';
      h.textContent = cand.host || cand.title || '';
      row.appendChild(left);
      row.appendChild(h);
      row.addEventListener('mousedown', (e) => {
        if (!e || e.isTrusted !== true) return;
        e.preventDefault();
        e.stopPropagation();
        requestFillCandidate(cand, e);
      });
      panel.appendChild(row);
    });

    const rect = getRectInTopViewport(afActiveInput);
    const panelW = Math.min(360, Math.max(240, rect.width));
    const left = Math.max(8, Math.min(window.innerWidth - panelW - 8, rect.left));
    const estH = Math.min(240, 38 + afFiltered.length * 36);
    const placeAbove = rect.bottom + 6 + estH > window.innerHeight - 8 && rect.top - estH - 6 >= 8;
    const top = placeAbove ? (rect.top - estH - 6) : (rect.bottom + 6);
    panel.style.width = panelW + 'px';
    panel.style.left = left + 'px';
    panel.style.top = top + 'px';
    panel.style.display = 'block';
    afMenuVisible = true;
  };

  function onDocFocusIn(e) {
    if (!e.isTrusted) return;
    const el = e.target;
    const kind = fillKindFor(el);
    if (!kind) {
      return;
    }
    afActiveInput = el;
    afActiveKind = kind;
    afSelectedIdx = -1;
    if (menuPool().length > 0) {
      renderMenu();
    } else {
      const now = Date.now();
      if (now - afLastProbeAt > 350) {
        afLastProbeAt = now;
        post({ type: 'autofill_probe' });
      }
    }
  }

  function onDocClick(e) {
    if (!e.isTrusted) return;
    const el = e.target;
    if (afHost && el === afHost) return;
    const kind = fillKindFor(el);
    if (kind) {
      afActiveInput = el;
      afActiveKind = kind;
      if (menuPool().length > 0) {
        renderMenu();
      } else {
        const now = Date.now();
        if (now - afLastProbeAt > 350) {
          afLastProbeAt = now;
          post({ type: 'autofill_probe' });
        }
      }
      return;
    }
    if (afMenuVisible) {
      hideMenu();
    }
    const submitBtn = el && el.closest
      ? el.closest('button[type="submit"], input[type="submit"], button:not([type])')
      : null;
    if (submitBtn) {
      setTimeout(() => checkLoginSubmission(submitBtn.form || null), 20);
    }
  }

  function onDocInput(e) {
    const el = e.target;
    if (!el || el.tagName !== 'INPUT') return;
    if (el.value) {
      if (el === afActiveInput && afActiveKind === 'username') {
        lastTypedUsername = el.value.trim();
      } else if (classifyInput(el, []) === 'username') {
        lastTypedUsername = el.value.trim();
      }
    }
    if (afMenuVisible && el === afActiveInput) {
      renderMenu();
    }
  }

  function onDocKeyDown(e) {
    if (afMenuVisible && afFiltered.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        e.stopPropagation();
        afSelectedIdx = (afSelectedIdx + 1) % afFiltered.length;
        renderMenu();
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        e.stopPropagation();
        afSelectedIdx = afSelectedIdx <= 0 ? afFiltered.length - 1 : afSelectedIdx - 1;
        renderMenu();
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        hideMenu();
        return;
      }
      if (e.key === 'Enter' && afSelectedIdx >= 0 && afFiltered[afSelectedIdx]) {
        if (!e || e.isTrusted !== true) return;
        e.preventDefault();
        e.stopPropagation();
        requestFillCandidate(afFiltered[afSelectedIdx], e);
        return;
      }
    }
    if (e.key === 'Enter' && e.target && (e.target.type || '').toLowerCase() === 'password') {
      const formEl = e.target.form || null;
      setTimeout(() => checkLoginSubmission(formEl), 20);
    }
  }

  function checkLoginSubmission(formEl) {
    const inputs = formEl
      ? Array.from(formEl.elements || []).filter((n) => n.tagName === 'INPUT')
      : allPageInputs();
    const scope = formEl ? inputs.filter((i) => i.form === formEl) : inputs;
    const passEl = scope.find((i) => (i.type || '').toLowerCase() === 'password' && i.value && isElementVisible(i));
    if (!passEl) return;
    const password = passEl.value;
    if (!password) return;
    let username = '';
    const passIdx = scope.indexOf(passEl);
    for (let i = passIdx - 1; i >= 0; i--) {
      if (classifyInput(scope[i], inputs) === 'username' && scope[i].value && scope[i].value.trim()) {
        username = scope[i].value.trim();
        break;
      }
    }
    if (!username && lastTypedUsername) {
      username = lastTypedUsername;
    }
    if (username === lastAutofilledUser && password === lastAutofilledPass) {
      return;
    }
    const key = username + '\0' + password;
    if (key === lastSubmittedKey) return;
    lastSubmittedKey = key;
    post({ type: 'login_submitted', username, password });
  }

  function onDocSubmit(e) {
    checkLoginSubmission(e.target && e.target.tagName === 'FORM' ? e.target : null);
  }

  attachDocListeners(document);
  window.addEventListener('scroll', () => { if (afMenuVisible) renderMenu(); }, true);
  window.addEventListener('resize', () => { if (afMenuVisible) renderMenu(); }, true);
  document.addEventListener('focusout', () => {
    if (!afMenuVisible) return;
    setTimeout(() => {
      if (!afMenuVisible) return;
      const doc = afActiveInput && afActiveInput.ownerDocument ? afActiveInput.ownerDocument : document;
      if (!afActiveInput || doc.activeElement !== afActiveInput) {
        hideMenu();
      }
    }, 150);
  }, true);

  const defineBridgeFn = (name, fn) => {
    try {
      Object.defineProperty(window, name, {
        value: fn,
        writable: false,
        configurable: false,
        enumerable: false,
      });
    } catch (_) {}
  };

  defineBridgeFn('__arcSetAutofillCandidates', (list) => {
    afCandidates = Array.isArray(list) ? list : [];
    if (afCandidates.length === 0) {
      hideMenu();
      return;
    }
    if (afActiveInput && afActiveInput.isConnected && isElementVisible(afActiveInput)) {
      const doc = afActiveInput.ownerDocument || document;
      if (doc.activeElement === afActiveInput) {
        renderMenu();
      }
    }
  });

  // Ctrl+Shift+L with several logins: asks for the menu under the focused (or first) login field.
  defineBridgeFn('__arcPickLogin', () => {
    const focused = afActiveInput && afActiveInput.isConnected
      && afActiveInput.ownerDocument.activeElement === afActiveInput ? afActiveInput : null;
    const { userEl, passEl } = focused ? {} : findLoginFields(document.activeElement);
    hideMenu();
    post({ type: 'autofill_request', entry_id: 'picker', field: fieldBox(focused || userEl || passEl) });
  });

  defineBridgeFn('__arcFillGeneratedPassword', (pw) => {
    const anchor = afActiveInput && afActiveInput.isConnected ? afActiveInput : document.activeElement;
    if (!anchor) return;
    for (const el of fillScope(anchor)) {
      if ((el.type || '').toLowerCase() === 'password' && isElementVisible(el) && (el === anchor || isNewPassword(el))) {
        setNativeValue(el, pw);
      }
    }
    hideMenu();
  });

  // Refuse forms that would send credentials to another site or over plain HTTP.
  // ponytail: "same site" = same last two host labels (no public-suffix list in page JS).
  const safeFormAction = (form) => {
    let action;
    try {
      action = new URL(form.getAttribute('action') || location.href, location.href);
    } catch (_) {
      return false;
    }
    if (action.protocol === 'javascript:') return false;
    if (location.protocol === 'https:' && action.protocol !== 'https:') return false;
    if (action.protocol !== 'https:' && action.protocol !== 'http:') return false;
    const site = (h) => h.split('.').slice(-2).join('.');
    return action.hostname === location.hostname || site(action.hostname) === site(location.hostname);
  };

  defineBridgeFn('__arcApplyAutofill', (username, password) => {
    const anchor = afActiveInput && afActiveInput.isConnected ? afActiveInput : document.activeElement;
    const { userEl, passEl } = findLoginFields(anchor && anchor.tagName === 'INPUT' ? anchor : null);
    let filled_username = false;
    let filled_password = false;
    const formEl = (passEl && passEl.form) || (userEl && userEl.form);
    if (formEl && !safeFormAction(formEl)) {
      hideMenu();
      post({ type: 'autofill_result', filled_username, filled_password });
      return { filled_username, filled_password };
    }
    if (userEl && typeof username === 'string' && username.length > 0) {
      filled_username = setNativeValue(userEl, username);
    }
    if (passEl && typeof password === 'string' && password.length > 0) {
      filled_password = setNativeValue(passEl, password);
    } else if (!passEl && userEl && filled_username) {
      userEl.focus();
    }
    lastAutofilledUser = filled_username ? username : (lastTypedUsername || username);
    lastAutofilledPass = filled_password ? password : null;
    hideMenu();
    post({ type: 'autofill_result', filled_username, filled_password });
    return { filled_username, filled_password };
  });
}
"#;

const INIT_SCRIPT_HOST_TAG: &str = "// arona-host:";

/// Whether an init script from [`compile_init_script`] was built for `host` (the
/// `extract_host` of the page URL, or "" when it has none). Untagged scripts match any host.
/// A tab's stored script can still be the previous site's when a new page starts loading,
/// and running it there would apply that site's Boost and lock out the right one.
pub fn init_script_matches_host(script: &str, host: &str) -> bool {
    script
        .strip_prefix(INIT_SCRIPT_HOST_TAG)
        .and_then(|rest| rest.split_once('\n'))
        .is_none_or(|(tagged, _)| tagged == host)
}

/// Compiles the full document-start script injected via `AddScriptToExecuteOnDocumentCreated`.
/// The first line tags the host it was built for; see [`init_script_matches_host`].
pub fn compile_init_script(
    host: &str,
    boost: Option<&Boost>,
    cosmetic_css: &str,
    userscripts: &[&Userscript],
    hover_zoom: bool,
    auto_peek: bool,
    video_controls: bool,
) -> String {
    let style_css = build_combined_css(boost, cosmetic_css);
    let custom_js = boost
        .filter(|b| b.enabled && !b.js.trim().is_empty())
        .map(|b| b.js.as_str())
        .unwrap_or("");

    let mut user_code_runners = String::new();
    if !custom_js.is_empty() {
        let code_json = json!(custom_js).to_string();
        user_code_runners.push_str(&format!(
            "  try {{ new Function({code_json})(); }} catch (e) {{ console.error('[arc boost]', e); }}\n"
        ));
    }
    let mut userscript_bootstrap = "";
    for script in userscripts {
        if script.enabled && !script.js.trim().is_empty() {
            if crate::userscript::has_header(&script.js) {
                userscript_bootstrap = crate::userscript::BOOTSTRAP_JS;
                continue;
            }
            let code_json = json!(&script.js).to_string();
            user_code_runners.push_str(&format!(
                "  try {{ new Function({code_json})(); }} catch (e) {{ console.error('[arc userscript]', e); }}\n"
            ));
        }
    }
    let user_code_iife = if user_code_runners.is_empty() && userscript_bootstrap.is_empty() {
        String::new()
    } else if user_code_runners.is_empty() {
        userscript_bootstrap.to_owned()
    } else {
        format!(
            r#"{userscript_bootstrap}
(() => {{
if (window.__arcUserCodeRan) return;
window.__arcUserCodeRan = true;
const runUserCode = () => {{
{user_code_runners}}};
if (document.readyState === 'loading') {{
  document.addEventListener('DOMContentLoaded', runUserCode, {{ once: true }});
}} else {{
  runUserCode();
}}
}})();"#
        )
    };

    let css_json = json!(style_css).to_string();
    let host_json = json!(host).to_string();

    format!(
        r#"{INIT_SCRIPT_HOST_TAG}{host}
(() => {{
window.__arcAutoPeek = {auto_peek};
if (window.__arcBridgeInstalled) return;
window.__arcBridgeInstalled = true;

const post = (payload) => {{
  try {{
    if (window.chrome && window.chrome.webview) {{
      window.chrome.webview.postMessage(JSON.stringify(payload));
    }}
  }} catch (_) {{}}
}};

// 1. Shift+Click -> Peek
// (also: Auto Peek for cross-site links when window.__arcAutoPeek, top frame only)
window.addEventListener('click', (e) => {{
  if (e.button !== 0 || e.ctrlKey || e.metaKey || e.altKey) return;
  const anchor = e.target && e.target.closest ? e.target.closest('a[href]') : null;
  if (!anchor || !anchor.href) return;
  if (!anchor.href.startsWith('http://') && !anchor.href.startsWith('https://')) return;
  if (e.shiftKey) {{
    e.preventDefault();
    e.stopPropagation();
    post({{ type: 'peek', url: anchor.href, auto: false }});
    return;
  }}
  if (!window.__arcAutoPeek || window.top !== window) return;
  if (anchor.hasAttribute('download')) return;
  let targetHost;
  try {{ targetHost = new URL(anchor.href).hostname.toLowerCase(); }} catch (_) {{ return; }}
  const sourceHost = location.hostname.toLowerCase();
  if (targetHost === sourceHost || targetHost.endsWith('.' + sourceHost) || sourceHost.endsWith('.' + targetHost)) return;
  e.preventDefault();
  e.stopPropagation();
  post({{ type: 'peek', url: anchor.href, auto: true }});
}}, true);

// 2. Live Boost + Cosmetic CSS element
window.__arcApplyBoostCss = (cssText) => {{
  let style = document.getElementById('__arc_boost_style');
  if (!style) {{
    style = document.createElement('style');
    style.id = '__arc_boost_style';
    (document.head || document.documentElement).appendChild(style);
  }}
  style.textContent = cssText || '';
}};

const initialCss = {css_json};
if (document.documentElement) {{
  window.__arcApplyBoostCss(initialCss);
}} else {{
  document.addEventListener('DOMContentLoaded', () => window.__arcApplyBoostCss(initialCss), {{ once: true }});
}}

// 3. Boost Element Zapper
let zapActive = false;
let zapNonce = '';
let zapOverlay = null;
let zapHovered = null;

const ensureOverlay = () => {{
  if (zapOverlay) return zapOverlay;
  const el = document.createElement('div');
  el.id = '__arc_zap_overlay';
  el.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;border:2px solid #ec4899;background:rgba(236,72,153,0.14);border-radius:4px;transition:all 60ms ease-out;display:none;';
  (document.documentElement || document.body).appendChild(el);
  zapOverlay = el;
  return el;
}};

const buildSelector = (el) => {{
  if (!el || el.nodeType !== 1) return '';
  if (el.id && /^[A-Za-z_][A-Za-z0-9_-]*$/.test(el.id)) {{
    return '#' + el.id;
  }}
  const parts = [];
  let cur = el;
  while (cur && cur.nodeType === 1 && cur !== document.documentElement) {{
    let part = cur.tagName.toLowerCase();
    if (cur.id && /^[A-Za-z_][A-Za-z0-9_-]*$/.test(cur.id)) {{
      parts.unshift('#' + cur.id);
      break;
    }}
    const classes = Array.from(cur.classList || []).filter((c) => /^[A-Za-z_][A-Za-z0-9_-]*$/.test(c)).slice(0, 2);
    if (classes.length) {{
      part += '.' + classes.join('.');
    }}
    const parent = cur.parentElement;
    if (parent) {{
      const sameTag = Array.from(parent.children).filter((s) => s.tagName === cur.tagName);
      if (sameTag.length > 1) {{
        part += `:nth-of-type(${{sameTag.indexOf(cur) + 1}})`;
      }}
    }}
    parts.unshift(part);
    cur = parent;
    if (parts.length >= 4) break;
  }}
  return parts.join(' > ');
}};

const onZapMove = (e) => {{
  if (!zapActive) return;
  const target = e.target;
  if (!target || target.id === '__arc_zap_overlay' || target === document.documentElement || target === document.body) return;
  zapHovered = target;
  const r = target.getBoundingClientRect();
  const ov = ensureOverlay();
  ov.style.display = 'block';
  ov.style.left = r.left + 'px';
  ov.style.top = r.top + 'px';
  ov.style.width = r.width + 'px';
  ov.style.height = r.height + 'px';
}};

const onZapClick = (e) => {{
  if (!zapActive) return;
  e.preventDefault();
  e.stopPropagation();
  const target = zapHovered || e.target;
  if (!target || target.id === '__arc_zap_overlay') return;
  const selector = buildSelector(target);
  if (selector) {{
    target.style.setProperty('display', 'none', 'important');
    post({{ type: 'zapped', selector, nonce: zapNonce }});
  }}
}};

const onZapKey = (e) => {{
  if (zapActive && e.key === 'Escape') {{
    e.preventDefault();
    e.stopPropagation();
    window.__arcZapMode(false);
    post({{ type: 'zap_exit' }});
  }}
}};

// Non-writable so page script cannot wrap it and capture the nonce.
const zapMode = (enabled, nonce) => {{
  zapActive = !!enabled;
  zapNonce = typeof nonce === 'string' ? nonce : '';
  if (zapActive) {{
    ensureOverlay();
    document.addEventListener('mousemove', onZapMove, true);
    document.addEventListener('click', onZapClick, true);
    document.addEventListener('keydown', onZapKey, true);
    document.documentElement.style.cursor = 'crosshair';
  }} else {{
    document.removeEventListener('mousemove', onZapMove, true);
    document.removeEventListener('click', onZapClick, true);
    document.removeEventListener('keydown', onZapKey, true);
    document.documentElement.style.cursor = '';
    if (zapOverlay) zapOverlay.style.display = 'none';
    zapHovered = null;
  }}
}};
try {{
  Object.defineProperty(window, '__arcZapMode', {{ value: zapMode, writable: false, configurable: false, enumerable: false }});
}} catch (_) {{}}

// 4. Local Mini Media Player probe
let lastMedia = null;
let mediaPollTimer = null;
const isIgnoredMediaPreview = (m) => {{
  return !!(m && m.muted && m.closest && m.closest('ytd-thumbnail, ytd-moving-thumbnail-renderer, #mouseover-overlay, ytd-video-preview'));
}};
const stopMediaPoll = () => {{
  if (mediaPollTimer !== null) {{
    clearInterval(mediaPollTimer);
    mediaPollTimer = null;
  }}
}};
const startMediaPoll = () => {{
  if (mediaPollTimer === null) {{
    mediaPollTimer = setInterval(() => reportMedia(), 1500);
  }}
}};
const mediaTitle = () => {{
  const msTitle = navigator.mediaSession && navigator.mediaSession.metadata && navigator.mediaSession.metadata.title;
  if (msTitle && String(msTitle).trim()) return String(msTitle).trim();
  const raw = (document.title || '').replace(/^\(\d+\)\s+/, '').replace(/\s+-\s+YouTube$/i, '').trim();
  return raw || {host_json};
}};
// Also in hidden tabs: those are the ones the mini player shows.
const reportMedia = (ev) => {{
  const els = Array.from(document.querySelectorAll('video, audio')).filter((m) => !isIgnoredMediaPreview(m));
  const playing = els.length > 0
    ? els.some((m) => !m.paused && !m.ended && m.readyState >= 2)
    : !!(navigator.mediaSession && navigator.mediaSession.playbackState === 'playing');
  const title = mediaTitle();
  const state = playing + '|' + title;
  if (state !== lastMedia) {{
    lastMedia = state;
    post({{ type: 'media', playing, title }});
  }}
  const target = ev && ev.target;
  const isMediaEl = !!(target && (target.tagName === 'VIDEO' || target.tagName === 'AUDIO') && !isIgnoredMediaPreview(target));
  const evType = ev && ev.type;
  if ((evType === 'play' || evType === 'playing') && isMediaEl) {{
    startMediaPoll();
  }} else if (evType === 'pause' || evType === 'ended' || evType === 'emptied' || evType === 'abort') {{
    if (!playing && !els.some((m) => !m.paused && !m.ended)) stopMediaPoll();
  }} else if (!ev) {{
    if (playing) startMediaPoll();
    else if (!els.some((m) => !m.paused && !m.ended)) stopMediaPoll();
  }}
}};
let aronaVol = null;
const applyVolumeToAll = (v) => {{
  const apply = (root) => {{
    if (!root || !root.querySelectorAll) return;
    for (const el of root.querySelectorAll('video, audio')) {{
      try {{ el.volume = v; }} catch (_) {{}}
    }}
  }};
  apply(document);
  try {{
    for (const host of document.querySelectorAll('*')) {{
      if (host.shadowRoot) apply(host.shadowRoot);
    }}
  }} catch (_) {{}}
}};
window.__aronaSetVolume = (v) => {{
  const c = Math.max(0, Math.min(1, Number(v)));
  if (!Number.isFinite(c)) return;
  aronaVol = c;
  applyVolumeToAll(c);
}};
for (const ev of ['play', 'playing', 'loadedmetadata']) {{
  window.addEventListener(ev, () => {{
    if (aronaVol !== null) applyVolumeToAll(aronaVol);
  }}, true);
}}
for (const ev of ['play', 'playing', 'pause', 'ended', 'emptied', 'abort', 'canplay', 'loadeddata', 'yt-navigate-finish', 'yt-page-data-updated', 'popstate']) {{
  window.addEventListener(ev, reportMedia, true);
}}
document.addEventListener('visibilitychange', () => reportMedia(), true);
window.addEventListener('pagehide', () => {{
  stopMediaPoll();
  if (lastMedia && lastMedia.startsWith('true|')) {{
    lastMedia = 'false|';
    post({{ type: 'media', playing: false, title: mediaTitle() }});
  }}
}}, true);
reportMedia();

{autofill_bridge}

{hover_zoom_bridge}

{video_controls_bridge}

// 6. Chrome Web Store direct 1-click install bridge (intercepts "Add to Chromium" / "Add to Chrome" so installs go to Arona)
const initCwsBridge = () => {{
  const h = (location.hostname || '').toLowerCase();
  if (h !== 'chromewebstore.google.com' && h !== 'chrome.google.com') return;
  const matchDetail = () => /\/detail\/(?:[^/]+\/)?([a-p]{{32}})/i.test(location.pathname || '');
  const isNativeStoreInstallLabel = (raw) => {{
    const txt = (raw || '').replace(/\s+/g, ' ').trim().toLowerCase();
    return (
      txt === 'add to chrome' ||
      txt === 'add to chromium' ||
      txt === 'add to arona' ||
      txt === 'available on chrome' ||
      txt === 'get'
    );
  }};
  const rebrandNativeButtons = () => {{
    if (!matchDetail()) return;
    const buttons = document.querySelectorAll('button, [role="button"]');
    for (const el of buttons) {{
      if (el.id === '__arona_cws_install_btn') continue;
      const txt = (el.textContent || '').replace(/\s+/g, ' ').trim().toLowerCase();
      if (txt === 'add to chromium' || txt === 'add to chrome') {{
        const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
        let replaced = false;
        let node;
        while ((node = walker.nextNode())) {{
          const v = (node.nodeValue || '').trim().toLowerCase();
          if (v === 'add to chromium' || v === 'add to chrome') {{
            node.nodeValue = 'Add to Arona';
            replaced = true;
          }}
        }}
        if (!replaced) {{
          el.textContent = 'Add to Arona';
        }}
        el.dataset.aronaCwsBtn = '1';
      }}
    }}
  }};
  try {{
    if (window.chrome && window.chrome.webstorePrivate) {{
      const interceptInstall = (_details, cb) => {{
        post({{ type: 'install_store_extension', url: location.href }});
        if (typeof cb === 'function') {{
          try {{ cb(''); }} catch (_) {{}}
        }}
      }};
      try {{ window.chrome.webstorePrivate.beginInstallWithManifest3 = interceptInstall; }} catch (_) {{}}
      try {{ window.chrome.webstorePrivate.completeInstall = (_id, cb) => {{ if (typeof cb === 'function') cb(); }}; }} catch (_) {{}}
    }}
  }} catch (_) {{}}
  const ensureBtn = () => {{
    let btn = document.getElementById('__arona_cws_install_btn');
    if (!matchDetail()) {{
      if (btn) btn.remove();
      return;
    }}
    rebrandNativeButtons();
    if (btn) return;
    btn = document.createElement('button');
    btn.id = '__arona_cws_install_btn';
    btn.type = 'button';
    btn.textContent = '+ Add to Arona';
    Object.assign(btn.style, {{
      position: 'fixed',
      right: '20px',
      bottom: '20px',
      zIndex: '2147483647',
      padding: '10px 16px',
      borderRadius: '10px',
      border: '1px solid rgba(255,255,255,0.16)',
      background: '#16181f',
      color: '#f4f6ff',
      fontFamily: 'system-ui, -apple-system, Segoe UI, sans-serif',
      fontSize: '13px',
      fontWeight: '600',
      cursor: 'pointer',
      boxShadow: '0 8px 24px rgba(0,0,0,0.45)',
    }});
    btn.addEventListener('click', (ev) => {{
      ev.preventDefault();
      ev.stopPropagation();
      btn.textContent = 'Installing in Arona...';
      post({{ type: 'install_store_extension', url: location.href }});
      setTimeout(() => {{
        if (btn.isConnected) btn.textContent = '+ Add to Arona';
      }}, 2500);
    }});
    (document.body || document.documentElement).appendChild(btn);
  }};
  let lastTriggerAt = 0;
  const onStoreButtonAction = (e) => {{
    if (!matchDetail()) return;
    const el = e.target && e.target.closest ? e.target.closest('button, [role="button"]') : null;
    if (!el || el.id === '__arona_cws_install_btn') return;
    if (el.dataset.aronaCwsBtn === '1' || isNativeStoreInstallLabel(el.textContent)) {{
      e.preventDefault();
      e.stopPropagation();
      if (typeof e.stopImmediatePropagation === 'function') e.stopImmediatePropagation();
      const now = Date.now();
      if (e.type === 'click' || now - lastTriggerAt > 800) {{
        if (now - lastTriggerAt > 800) {{
          lastTriggerAt = now;
          post({{ type: 'install_store_extension', url: location.href }});
        }}
      }}
    }}
  }};
  window.addEventListener('pointerdown', onStoreButtonAction, true);
  window.addEventListener('mousedown', onStoreButtonAction, true);
  window.addEventListener('click', onStoreButtonAction, true);
  let lastHref = '';
  const check = () => {{
    if (document.hidden) return;
    if (location.href !== lastHref) {{
      lastHref = location.href;
    }}
    ensureBtn();
  }};
  window.addEventListener('popstate', check, true);
  window.addEventListener('hashchange', check, true);
  document.addEventListener('visibilitychange', check, true);
  let moTimer = null;
  const mo = new MutationObserver(() => {{
    if (document.hidden || moTimer) return;
    moTimer = setTimeout(() => {{
      moTimer = null;
      check();
    }}, 300);
  }});
  if (document.documentElement) {{
    mo.observe(document.documentElement, {{ childList: true, subtree: true }});
  }}
  check();
}};
if (document.readyState === 'loading') {{
  document.addEventListener('DOMContentLoaded', initCwsBridge, {{ once: true }});
}} else {{
  initCwsBridge();
}}
}})();{user_code_iife}"#,
        css_json = css_json,
        host_json = host_json,
        auto_peek = auto_peek,
        autofill_bridge = AUTOFILL_BRIDGE_JS,
        hover_zoom_bridge = if hover_zoom { HOVER_ZOOM_JS } else { "" },
        video_controls_bridge = if video_controls { VIDEO_CONTROLS_JS } else { "" },
        user_code_iife = user_code_iife,
    )
}

/// Pushes ONLY non-secret candidate metadata into the top frame's autofill bridge.
pub fn compile_autofill_candidates_script(candidates: &[AutofillCandidate]) -> String {
    let payload = serde_json::to_string(candidates).unwrap_or_else(|_| "[]".to_owned());
    format!(
        "if (window.__arcSetAutofillCandidates) {{ window.__arcSetAutofillCandidates({payload}); }}"
    )
}

/// Fills a freshly generated password into the focused `new-password` field(s).
pub fn compile_fill_generated_password_script(password: &str) -> String {
    format!(
        "if (window.__arcFillGeneratedPassword) {{ window.__arcFillGeneratedPassword({}); }}",
        json!(password)
    )
}

/// One-shot ephemeral script executed ONLY after explicit user selection and Rust URL verification.
pub fn compile_autofill_apply_script(username: &str, password: &str) -> String {
    let u = json!(username).to_string();
    let p = json!(password).to_string();
    format!("if (window.__arcApplyAutofill) {{ window.__arcApplyAutofill({u}, {p}); }}")
}

/// Makes the page ask for the login menu, with the position of its login field.
pub const PICK_LOGIN_JS: &str = "if (window.__arcPickLogin) { window.__arcPickLogin(); }";

/// Like [`compile_autofill_apply_script`], but the script itself refuses to run unless the
/// document is still `page_url`'s origin when it executes (closes the navigation race between
/// the Rust-side origin check and the fill).
pub fn compile_autofill_apply_script_checked(username: &str, password: &str, page_url: &str) -> String {
    let Some(origin) = url::Url::parse(page_url)
        .ok()
        .map(|u| u.origin().ascii_serialization())
        .filter(|o| o != "null")
    else {
        return String::new();
    };
    format!(
        "(() => {{ if (location.origin !== {}) return; {} }})();",
        json!(origin),
        compile_autofill_apply_script(username, password)
    )
}

/// Compiles a fast live update script that swaps Boost CSS, tint, and zapped selectors in-place.
pub fn compile_live_boost_update(boost: Option<&Boost>, cosmetic_css: &str) -> String {
    let css = build_combined_css(boost, cosmetic_css);
    let css_json = json!(css).to_string();
    format!(
        "if (window.__arcApplyBoostCss) {{ window.__arcApplyBoostCss({css_json}); }}"
    )
}

/// Compiles a toggle script for Boost Element Zapper mode on the active page.
pub fn compile_zap_mode_script(enabled: bool, nonce: &str) -> String {
    format!(
        "if (window.__arcZapMode) {{ window.__arcZapMode({}, {}); }}",
        if enabled { "true" } else { "false" },
        json!(nonce)
    )
}

/// Validates a selector posted back by the Element Zapper: it is joined into a CSS rule, so
/// anything that could close the selector list or add rules/resources is rejected.
pub fn validate_zap_selector(selector: &str) -> Option<String> {
    let s = selector.trim();
    let bad = ['{', '}', ';', '@', '\\', '\n', '\r'];
    if s.is_empty()
        || s.len() > 512
        || s.contains(bad)
        || s.to_ascii_lowercase().contains("url(")
        || s.contains("/*")
    {
        return None;
    }
    Some(s.to_owned())
}

const READER_MODE_TOGGLE_JS: &str = r##"(() => {
  const OVERLAY_ID = 'arona-reader-overlay';
  const STYLE_ID = 'arona-reader-style';

  const cleanupReader = () => {
    const existing = document.getElementById(OVERLAY_ID);
    if (!existing) return false;
    const prevOverflow = existing.dataset.prevOverflow || '';
    if (typeof existing.__aronaCleanup === 'function') {
      try { existing.__aronaCleanup(); } catch (_) {}
    }
    existing.remove();
    const styleEl = document.getElementById(STYLE_ID);
    if (styleEl) styleEl.remove();
    if (document.documentElement) {
      document.documentElement.style.overflow = prevOverflow;
    }
    return true;
  };

  if (cleanupReader()) {
    return;
  }

  const rootDoc = document.body || document.documentElement;
  if (!rootDoc) return;

  const isExcludedContainer = (el) => {
    if (!el || el.nodeType !== 1) return true;
    const tag = el.tagName;
    if (['NAV', 'HEADER', 'FOOTER', 'ASIDE', 'SCRIPT', 'STYLE', 'NOSCRIPT', 'IFRAME', 'FORM'].includes(tag)) {
      return true;
    }
    const role = (el.getAttribute('role') || '').toLowerCase();
    if (['navigation', 'banner', 'complementary', 'contentinfo', 'search', 'dialog'].includes(role)) {
      return true;
    }
    const marker = `${el.id || ''} ${typeof el.className === 'string' ? el.className : ''}`.toLowerCase();
    return /\b(nav|navbar|sidebar|footer|header|cookie|banner|promo|advert|ad-box|social-share|comment)\b/.test(marker);
  };

  const paragraphTextScore = (el) => {
    if (!el || isExcludedContainer(el)) return -1;
    const ps = el.querySelectorAll('p');
    let pChars = 0;
    for (const p of ps) {
      if (p.closest && p.closest('nav, aside, footer, header, [role="navigation"], [role="complementary"]')) {
        continue;
      }
      const len = (p.textContent || '').trim().length;
      if (len >= 25) pChars += len;
    }
    const totalChars = (el.textContent || '').trim().length;
    if (totalChars < 80) return -1;
    let linkChars = 0;
    for (const a of el.querySelectorAll('a')) {
      linkChars += (a.textContent || '').trim().length;
    }
    const linkRatio = totalChars > 0 ? linkChars / totalChars : 1;
    if (linkRatio > 0.65 && pChars < 200) return -1;
    return pChars * (1 - linkRatio * 0.5) + Math.min(totalChars, 1200) * 0.1;
  };

  const pickMainContent = () => {
    const prioritySelectors = ['article', 'main', '[role="main"]', '.post-content', '.article-content', '.entry-content', '#content', '#main-content'];
    let bestPrimary = null;
    let bestPrimaryScore = 0;
    for (const sel of prioritySelectors) {
      let matches = [];
      try { matches = document.querySelectorAll(sel); } catch (_) { matches = []; }
      for (const el of matches) {
        if (el.id === OVERLAY_ID) continue;
        const score = paragraphTextScore(el);
        if (score > bestPrimaryScore && score >= 140) {
          bestPrimaryScore = score;
          bestPrimary = el;
        }
      }
      if (bestPrimary) return bestPrimary;
    }

    let bestDensity = null;
    let bestDensityScore = 0;
    const candidates = document.querySelectorAll('article, main, section, div');
    for (const el of candidates) {
      if (el.id === OVERLAY_ID) continue;
      const score = paragraphTextScore(el);
      if (score > bestDensityScore) {
        bestDensityScore = score;
        bestDensity = el;
      }
    }
    return bestDensity || document.body;
  };

  const sourceRoot = pickMainContent();
  const cloned = sourceRoot.cloneNode(true);

  const stripSelectors = [
    'script', 'style', 'noscript', 'iframe', 'frame', 'object', 'embed',
    'nav', 'aside', 'footer', 'form', 'button', 'input', 'select', 'textarea',
    '[role="navigation"]', '[role="banner"]', '[role="complementary"]',
    '[aria-hidden="true"]', '.ad', '.ads', '.advertisement', '.promo',
    '.sidebar', '.comments', '#comments'
  ];
  try {
    for (const bad of cloned.querySelectorAll(stripSelectors.join(','))) {
      bad.remove();
    }
  } catch (_) {}

  const allowedTags = new Set([
    'H1', 'H2', 'H3', 'H4', 'H5', 'H6',
    'P', 'UL', 'OL', 'LI', 'BLOCKQUOTE', 'PRE', 'CODE',
    'IMG', 'FIGURE', 'FIGCAPTION', 'TABLE', 'THEAD', 'TBODY', 'TR', 'TH', 'TD',
    'HR', 'A', 'STRONG', 'B', 'EM', 'I', 'BR', 'SPAN', 'DIV', 'SECTION', 'ARTICLE', 'MAIN'
  ]);

  const stripTags = new Set([
    'BASE', 'META', 'LINK', 'STYLE', 'SCRIPT', 'NOSCRIPT',
    'IFRAME', 'OBJECT', 'EMBED', 'TEMPLATE', 'MATH',
    'SVG', 'VIDEO', 'AUDIO', 'CANVAS'
  ]);

  const sanitizeTree = (node) => {
    const children = Array.from(node.children || []);
    for (const child of children) {
      const tag = (child.tagName || '').toUpperCase();
      if (!allowedTags.has(tag)) {
        if (stripTags.has(tag)) {
          child.remove();
          continue;
        }
        sanitizeTree(child);
        while (child.firstChild) {
          node.insertBefore(child.firstChild, child);
        }
        child.remove();
        continue;
      }
      for (const attr of Array.from(child.attributes || [])) {
        const name = attr.name.toLowerCase();
        if (name.startsWith('on') || name === 'style' || name === 'class' || name === 'id') {
          child.removeAttribute(attr.name);
        }
      }
      if (tag === 'A') {
        const href = (child.getAttribute('href') || '').trim();
        if (!/^https?:\/\//i.test(href) && !href.startsWith('#')) {
          child.removeAttribute('href');
        } else if (/^https?:\/\//i.test(href)) {
          child.setAttribute('target', '_blank');
          child.setAttribute('rel', 'noopener noreferrer');
        }
      }
      if (tag === 'IMG') {
        const rawSrc = (child.getAttribute('src') || child.getAttribute('data-src') || '').trim();
        let resolvedSrc = '';
        if (rawSrc) {
          if (/^data:image\/(?:png|jpe?g|gif|webp|avif);/i.test(rawSrc)) {
            resolvedSrc = rawSrc;
          } else {
            try {
              const abs = new URL(rawSrc, location.href).href;
              if (/^https?:\/\//i.test(abs)) {
                resolvedSrc = abs;
              }
            } catch (_) {}
          }
        }
        if (!resolvedSrc) {
          child.remove();
          continue;
        }
        child.setAttribute('src', resolvedSrc);
        child.removeAttribute('srcset');
        child.removeAttribute('width');
        child.removeAttribute('height');
      }
      sanitizeTree(child);
    }
  };
  sanitizeTree(cloned);

  const rawText = (cloned.textContent || '').replace(/\s+/g, ' ').trim();
  const wordCount = rawText ? rawText.split(' ').length : 0;
  const readMins = Math.max(1, Math.round(wordCount / 220));
  const titleText = (() => {
    const h1 = sourceRoot.querySelector('h1') || document.querySelector('h1');
    const h1Text = h1 ? (h1.textContent || '').trim() : '';
    return h1Text || document.title || location.hostname || 'Reader View';
  })();

  const prevOverflow = document.documentElement ? (document.documentElement.style.overflow || '') : '';
  if (document.documentElement) {
    document.documentElement.style.overflow = 'hidden';
  }

  const styleEl = document.createElement('style');
  styleEl.id = STYLE_ID;
  styleEl.textContent = `
    #arona-reader-overlay {
      position: fixed;
      inset: 0;
      z-index: 2147483647;
      background: #0E0F12;
      color: #E6E8EE;
      overflow-y: auto;
      overflow-x: hidden;
      box-sizing: border-box;
      -webkit-font-smoothing: antialiased;
    }
    #arona-reader-overlay * {
      box-sizing: border-box;
    }
    #arona-reader-toolbar {
      position: fixed;
      top: 16px;
      right: 24px;
      z-index: 2147483647;
      display: flex;
      align-items: center;
      gap: 6px;
      padding: 6px 8px;
      background: #15171C;
      border: 1px solid #262A36;
      border-radius: 10px;
      box-shadow: 0 12px 32px rgba(0, 0, 0, 0.5);
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    }
    #arona-reader-toolbar button {
      background: #1C1E26;
      color: #E6E8EE;
      border: 1px solid #2D3240;
      border-radius: 6px;
      padding: 5px 10px;
      font-size: 12.5px;
      font-weight: 500;
      cursor: pointer;
      line-height: 1.3;
    }
    #arona-reader-toolbar button:hover {
      background: #252834;
      border-color: #3D4457;
    }
    #arona-reader-article {
      max-width: 700px;
      margin: 76px auto 96px;
      padding: 0 24px;
      font-size: 18px;
      line-height: 1.72;
      color: #E6E8EE;
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    }
    #arona-reader-meta {
      font-size: 12.5px;
      color: #8C92A4;
      margin-bottom: 10px;
      letter-spacing: 0.01em;
    }
    #arona-reader-title {
      font-size: 32px;
      line-height: 1.24;
      font-weight: 700;
      color: #F4F6FB;
      margin: 0 0 24px;
      padding-bottom: 18px;
      border-bottom: 1px solid #232632;
    }
    #arona-reader-article h1, #arona-reader-article h2, #arona-reader-article h3,
    #arona-reader-article h4, #arona-reader-article h5, #arona-reader-article h6 {
      color: #F4F6FB;
      line-height: 1.32;
      margin: 1.55em 0 0.55em;
      font-weight: 650;
    }
    #arona-reader-article p {
      margin: 0 0 1.15em;
    }
    #arona-reader-article ul, #arona-reader-article ol {
      margin: 0 0 1.2em;
      padding-left: 1.5em;
    }
    #arona-reader-article li {
      margin-bottom: 0.45em;
    }
    #arona-reader-article a {
      color: #8BA4FF;
      text-decoration: underline;
      text-underline-offset: 3px;
    }
    #arona-reader-article blockquote {
      margin: 1.4em 0;
      padding: 4px 0 4px 16px;
      border-left: 3px solid #444D68;
      color: #B7BDD0;
    }
    #arona-reader-article pre {
      background: #15171C;
      border: 1px solid #262A36;
      border-radius: 8px;
      padding: 14px 16px;
      overflow-x: auto;
      font-size: 14px;
      line-height: 1.55;
      margin: 1.3em 0;
    }
    #arona-reader-article code {
      background: #1C1E26;
      padding: 2px 5px;
      border-radius: 4px;
      font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
      font-size: 0.88em;
    }
    #arona-reader-article pre code {
      background: transparent;
      padding: 0;
    }
    #arona-reader-article img, #arona-reader-article figure {
      max-width: 100%;
      height: auto;
      border-radius: 8px;
      margin: 1.2em 0;
      display: block;
    }
    #arona-reader-article hr {
      border: 0;
      border-top: 1px solid #232632;
      margin: 1.8em 0;
    }
    #arona-reader-article table {
      width: 100%;
      border-collapse: collapse;
      margin: 1.3em 0;
      font-size: 0.92em;
    }
    #arona-reader-article th, #arona-reader-article td {
      border: 1px solid #262A36;
      padding: 8px 10px;
      text-align: left;
    }
  `;
  (document.head || document.documentElement).appendChild(styleEl);

  const overlay = document.createElement('div');
  overlay.id = OVERLAY_ID;
  overlay.dataset.prevOverflow = prevOverflow;

  const toolbar = document.createElement('div');
  toolbar.id = 'arona-reader-toolbar';

  const article = document.createElement('article');
  article.id = 'arona-reader-article';

  let fontSizePx = 18;
  let useSerif = false;

  const btnDec = document.createElement('button');
  btnDec.type = 'button';
  btnDec.textContent = 'A-';
  btnDec.addEventListener('click', () => {
    fontSizePx = Math.max(14, fontSizePx - 2);
    article.style.fontSize = `${fontSizePx}px`;
  });

  const btnInc = document.createElement('button');
  btnInc.type = 'button';
  btnInc.textContent = 'A+';
  btnInc.addEventListener('click', () => {
    fontSizePx = Math.min(28, fontSizePx + 2);
    article.style.fontSize = `${fontSizePx}px`;
  });

  const btnFont = document.createElement('button');
  btnFont.type = 'button';
  btnFont.textContent = 'Serif / Sans';
  btnFont.addEventListener('click', () => {
    useSerif = !useSerif;
    article.style.fontFamily = useSerif
      ? 'Georgia, "Times New Roman", serif'
      : '-apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif';
  });

  const btnExit = document.createElement('button');
  btnExit.type = 'button';
  btnExit.textContent = 'Exit Reader (Alt+R)';
  btnExit.addEventListener('click', () => cleanupReader());

  toolbar.appendChild(btnDec);
  toolbar.appendChild(btnInc);
  toolbar.appendChild(btnFont);
  toolbar.appendChild(btnExit);

  const meta = document.createElement('div');
  meta.id = 'arona-reader-meta';
  meta.textContent = `${location.hostname || 'Article'} · ${readMins} min read`;

  const headerTitle = document.createElement('h1');
  headerTitle.id = 'arona-reader-title';
  headerTitle.textContent = titleText;

  article.appendChild(meta);
  article.appendChild(headerTitle);

  const firstClonedH1 = cloned.querySelector('h1');
  if (firstClonedH1 && (firstClonedH1.textContent || '').trim() === titleText) {
    firstClonedH1.remove();
  }
  while (cloned.firstChild) {
    article.appendChild(cloned.firstChild);
  }

  const onKeyDown = (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      cleanupReader();
    }
  };
  document.addEventListener('keydown', onKeyDown, true);
  overlay.__aronaCleanup = () => {
    document.removeEventListener('keydown', onKeyDown, true);
  };

  overlay.appendChild(toolbar);
  overlay.appendChild(article);
  (document.documentElement || document.body).appendChild(overlay);
})();"##;

/// Returns a self-contained offline JS IIFE that toggles a Linear-dark Reader Mode overlay.
pub fn compile_reader_mode_toggle_script() -> &'static str {
    READER_MODE_TOGGLE_JS
}

/// Builds combined CSS from cosmetic adblock rules, Boost tint, zapped selectors, and user CSS.
pub fn build_combined_css(boost: Option<&Boost>, cosmetic_css: &str) -> String {
    let mut out = String::new();
    if !cosmetic_css.trim().is_empty() {
        out.push_str(cosmetic_css);
        out.push('\n');
    }
    if let Some(b) = boost
        && b.enabled
    {
        // Tint and custom colour share one `filter` declaration; a second would override the first.
        let filters: Vec<String> = b
            .tint
            .css_filter()
            .map(str::to_owned)
            .into_iter()
            .chain(visual_filter(&b.visual))
            .collect();
        if !filters.is_empty() {
            out.push_str(&format!("html {{ filter: {}; }}\n", filters.join(" ")));
        }
        out.push_str(&visual_font_css(&b.visual));
        if !b.zapped_selectors.is_empty() {
            out.push_str(&b.zapped_selectors.join(", "));
            out.push_str(" { display: none !important; }\n");
        }
        if !b.css.trim().is_empty() {
            out.push_str(&b.css);
            out.push('\n');
        }
    }
    out
}

/// Custom hue/saturation/brightness filter functions, or `None` when all are at defaults.
fn visual_filter(v: &BoostVisual) -> Option<String> {
    let mut parts = Vec::new();
    if v.hue_deg != 0 {
        parts.push(format!("hue-rotate({}deg)", v.hue_deg));
    }
    if v.saturation_pct != 100 {
        parts.push(format!("saturate({}%)", v.saturation_pct));
    }
    if v.brightness_pct != 100 {
        parts.push(format!("brightness({}%)", v.brightness_pct));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Font family and scale CSS; empty when both are at defaults.
fn visual_font_css(v: &BoostVisual) -> String {
    let mut out = String::new();
    if let Some(family) = v.font_family.as_deref().filter(|f| !f.trim().is_empty()) {
        let family = family.replace(['"', '\\', ';', '{', '}'], "");
        // ponytail: class-name heuristics to skip icon fonts; misses icon fonts on other elements.
        out.push_str(&format!(
            "body, body *:not(i):not([class*=\"icon\" i]):not([class*=\"material\" i]):not([class*=\"fa-\"]):not(code):not(pre):not(pre *):not(kbd):not(samp) {{ font-family: \"{family}\", sans-serif !important; }}\n"
        ));
    }
    if v.font_scale_pct != 100 {
        // `zoom` scales px-sized text too; `font-size` on html only affects rem-based sites.
        out.push_str(&format!("html {{ zoom: {}%; }}\n", v.font_scale_pct));
    }
    out
}

/// Matches a hostname against a userscript pattern (`*`, `*.example.com`, `example.com`).
pub fn host_matches_pattern(host: &str, pattern: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let p = pattern.trim().to_ascii_lowercase();
    if p.is_empty() || p == "*" {
        return true;
    }
    if let Some(suffix) = p.strip_prefix("*.") {
        return h == suffix || h.ends_with(&format!(".{suffix}"));
    }
    h == p
}

/// Ensures BoostTint imports cleanly even when unused directly in tests.
const _: fn(BoostTint) -> Option<&'static str> = |t| t.css_filter();

/// Interactive uBlock Origin-style Element Picker overlay: highlights hovered elements,
/// lets the user click to lock a target, displays a compact floating bar with an editable
/// `host##selector` rule, and posts `{ type: "adblock_filter_picked", rule }` to save it
/// directly into My Filters.
pub const ADBLOCK_ELEMENT_PICKER_JS: &str = r#"(() => {
  'use strict';
  if (window.__aronaPickerCleanup) { window.__aronaPickerCleanup(); return; }
  const nonce = '__ARONA_PICKER_NONCE__';
  const host = (location.hostname || '').replace(/^www\./, '');
  let pickedEl = null;
  let hoveredEl = null;

  const box = document.createElement('div');
  box.id = '__arona_picker_box';
  box.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483646;border:2px solid #34D399;background:rgba(52,211,153,0.14);border-radius:4px;box-sizing:border-box;display:none;transition:all 40ms ease-out;';
  document.documentElement.appendChild(box);

  const bar = document.createElement('div');
  bar.id = '__arona_picker_bar';
  bar.style.cssText = 'position:fixed;right:18px;bottom:18px;z-index:2147483647;width:420px;max-width:calc(100vw - 36px);background:#14161D;color:#F5F6FA;border:1px solid rgba(255,255,255,0.14);border-radius:12px;padding:12px;box-shadow:0 16px 40px rgba(0,0,0,0.55);font-family:system-ui,-apple-system,sans-serif;font-size:12px;display:flex;flex-direction:column;gap:8px;';
  const title = document.createElement('div');
  title.textContent = 'Arona Element Picker — Click an element to block (Esc to cancel)';
  title.style.cssText = 'font-weight:600;color:#D1D5DB;font-size:11px;';
  const input = document.createElement('input');
  input.type = 'text';
  input.placeholder = 'Click any element on the page...';
  input.style.cssText = 'width:100%;box-sizing:border-box;background:#0D0F14;color:#F5F6FA;border:1px solid rgba(255,255,255,0.14);border-radius:7px;padding:7px 9px;font-family:ui-monospace,Consolas,monospace;font-size:11.5px;outline:none;';
  const row = document.createElement('div');
  row.style.cssText = 'display:flex;justify-content:flex-end;gap:6px;';
  const mkBtn = (label, bg, fg) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = label;
    b.style.cssText = `background:${bg};color:${fg};border:1px solid rgba(255,255,255,0.12);border-radius:6px;padding:5px 11px;font-size:11.5px;font-weight:500;cursor:pointer;`;
    return b;
  };
  const btnPick = mkBtn('Pick again', '#1C1E26', '#D1D5DB');
  const btnCancel = mkBtn('Cancel', '#1C1E26', '#9CA3AF');
  const btnCreate = mkBtn('Create', '#10B981', '#071B12');
  row.append(btnPick, btnCancel, btnCreate);
  bar.append(title, input, row);
  document.documentElement.appendChild(bar);

  const isOwnUi = (el) => !el || el === box || el === bar || bar.contains(el);
  const buildSelector = (el) => {
    if (!el || el.nodeType !== 1) return '';
    if (el.id && /^[A-Za-z_][A-Za-z0-9_-]{0,60}$/.test(el.id)) return '#' + CSS.escape(el.id);
    const parts = [];
    let cur = el;
    for (let depth = 0; cur && cur.nodeType === 1 && cur !== document.documentElement && depth < 4; depth++) {
      let seg = cur.tagName.toLowerCase();
      if (cur.id && /^[A-Za-z_][A-Za-z0-9_-]{0,60}$/.test(cur.id)) {
        parts.unshift('#' + CSS.escape(cur.id));
        break;
      }
      const cls = Array.from(cur.classList || []).filter((c) => /^[A-Za-z_-][A-Za-z0-9_-]{0,39}$/.test(c)).slice(0, 2);
      if (cls.length) seg += '.' + cls.map((c) => CSS.escape(c)).join('.');
      else if (cur.parentElement) {
        const sibs = Array.from(cur.parentElement.children).filter((s) => s.tagName === cur.tagName);
        if (sibs.length > 1) seg += ':nth-of-type(' + (sibs.indexOf(cur) + 1) + ')';
      }
      parts.unshift(seg);
      cur = cur.parentElement;
    }
    return parts.join(' > ');
  };

  const highlight = (el) => {
    if (!el || isOwnUi(el)) { box.style.display = 'none'; return; }
    const r = el.getBoundingClientRect();
    box.style.display = 'block';
    box.style.left = r.left + 'px';
    box.style.top = r.top + 'px';
    box.style.width = r.width + 'px';
    box.style.height = r.height + 'px';
  };

  const onMove = (e) => {
    if (pickedEl) return;
    const el = document.elementFromPoint(e.clientX, e.clientY);
    if (isOwnUi(el)) return;
    hoveredEl = el;
    highlight(el);
  };
  const onClick = (e) => {
    if (isOwnUi(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
    e.stopImmediatePropagation();
    const el = hoveredEl || e.target;
    if (!el || isOwnUi(el)) return;
    pickedEl = el;
    highlight(el);
    const sel = buildSelector(el);
    input.value = host ? (host + '##' + sel) : ('##' + sel);
    input.focus();
    input.select();
  };
  const onKey = (e) => {
    if (e.key === 'Escape') { e.preventDefault(); cleanup(); }
    else if (e.key === 'Enter' && document.activeElement === input) { e.preventDefault(); btnCreate.click(); }
  };
  const cleanup = () => {
    window.removeEventListener('mousemove', onMove, true);
    window.removeEventListener('click', onClick, true);
    window.removeEventListener('keydown', onKey, true);
    box.remove();
    bar.remove();
    delete window.__aronaPickerCleanup;
  };
  window.__aronaPickerCleanup = cleanup;

  btnPick.onclick = () => { pickedEl = null; input.value = ''; box.style.display = 'none'; };
  btnCancel.onclick = cleanup;
  btnCreate.onclick = () => {
    const rule = (input.value || '').trim();
    if (!rule) return;
    try {
      const idx = rule.indexOf('##');
      if (idx >= 0) {
        const sel = rule.slice(idx + 2).trim();
        if (sel) document.querySelectorAll(sel).forEach((el) => el.style.setProperty('display', 'none', 'important'));
      }
    } catch (_) {}
    try {
      if (window.chrome && window.chrome.webview && window.chrome.webview.postMessage) {
        window.chrome.webview.postMessage(JSON.stringify({ type: 'adblock_filter_picked', rule, nonce }));
      }
    } catch (_) {}
    cleanup();
  };

  window.addEventListener('mousemove', onMove, true);
  window.addEventListener('click', onClick, true);
  window.addEventListener('keydown', onKey, true);
})();"#;

/// Placeholder in [`ADBLOCK_ELEMENT_PICKER_JS`] replaced with the per-launch picker token.
pub const ADBLOCK_PICKER_NONCE_PLACEHOLDER: &str = "__ARONA_PICKER_NONCE__";

/// Validates a rule posted back by the Element Picker. Page JS can reach the bridge, so only a
/// single-line `<page_host>##<selector>` cosmetic rule is accepted (no exceptions, scriptlets,
/// CSS injection or network options). Returns the normalized rule.
pub fn validate_picked_rule(rule: &str, page_host: &str) -> Option<String> {
    let rule = rule.trim();
    let page_host = page_host.trim().to_ascii_lowercase();
    let page_host = page_host.strip_prefix("www.").unwrap_or(&page_host);
    let (raw_host, selector) = rule.split_once("##")?;
    let host = raw_host.trim().to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let selector = selector.trim();
    let bad = ['\n', '\r', '$', '{', '}'];
    if page_host.is_empty()
        || !host.eq_ignore_ascii_case(page_host)
        || selector.is_empty()
        || selector.contains(bad)
        || ["@@", "+js(", "#%#", "#@#", "#?#", "##"].iter().any(|p| selector.contains(p))
    {
        return None;
    }
    Some(format!("{page_host}##{selector}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BoostId;

    #[test]
    fn zap_selector_validation() {
        assert_eq!(validate_zap_selector(" #ad > div ").as_deref(), Some("#ad > div"));
        for bad in [
            "x { background: url(https://e.test) }",
            "a, b; @import url(x)",
            "input[value^=a]{}",
            "a /* c */",
            "a\nb",
            "",
        ] {
            assert!(validate_zap_selector(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn picked_rule_validation() {
        let ok = validate_picked_rule("example.com##.ad > div", "www.example.com");
        assert_eq!(ok.as_deref(), Some("example.com##.ad > div"));
        for bad in [
            "@@||evil-ads.com^$document",
            "##body",
            "other.com##.ad",
            "example.com##+js(nowebrtc)",
            "example.com#%#alert(1)",
            "example.com##.a\nexample.com##body",
            "example.com##body { display:none }",
            "example.com##",
        ] {
            assert!(validate_picked_rule(bad, "example.com").is_none(), "{bad}");
        }
    }

    #[test]
    fn compiles_boost_and_zap_css() {
        let boost = Boost {
            id: BoostId::new(),
            host: "example.com".to_owned(),
            enabled: true,
            css: "body { font-size: 18px; }".to_owned(),
            js: "console.log('boost');".to_owned(),
            zapped_selectors: vec!["#cookie-banner".to_owned(), ".sidebar-promo".to_owned()],
            tint: BoostTint::DimOled,
            visual: BoostVisual::default(),
        };
        let css = build_combined_css(Some(&boost), ".ad-box { display: none !important; }");
        assert!(css.contains(".ad-box"));
        assert!(css.contains("brightness(0.84)"));
        assert!(css.contains("#cookie-banner, .sidebar-promo { display: none !important; }"));
        assert!(css.contains("font-size: 18px"));

        let init = compile_init_script("example.com", Some(&boost), "", &[], true, false, false);
        assert!(init.contains("__arcZapMode"));
        assert!(init.contains("Shift+Click") || init.contains("shiftKey"));
        assert!(init.contains("console.log('boost')"));
    }

    #[test]
    fn boost_visual_css_empty_for_defaults_and_set_for_values() {
        let mut boost = Boost {
            id: BoostId::new(),
            host: "example.com".to_owned(),
            enabled: true,
            css: String::new(),
            js: String::new(),
            zapped_selectors: Vec::new(),
            tint: BoostTint::None,
            visual: BoostVisual::default(),
        };
        assert_eq!(build_combined_css(Some(&boost), ""), "");

        boost.visual = BoostVisual {
            font_family: Some("Georgia".to_owned()),
            font_scale_pct: 120,
            hue_deg: 30,
            saturation_pct: 150,
            brightness_pct: 90,
        };
        boost.tint = BoostTint::Warm;
        let css = build_combined_css(Some(&boost), "");
        assert!(css.contains("font-family: \"Georgia\", sans-serif !important"));
        assert!(css.contains("zoom: 120%"));
        assert!(css.contains(
            "filter: sepia(0.18) saturate(1.06) hue-rotate(30deg) saturate(150%) brightness(90%);"
        ));
        assert_eq!(css.matches("filter:").count(), 1);

        // Old persisted boosts without `visual` still load with defaults.
        let mut value = serde_json::to_value(&boost).unwrap();
        value.as_object_mut().unwrap().remove("visual");
        let old: Boost = serde_json::from_value(value).unwrap();
        assert_eq!(old.visual, BoostVisual::default());
    }

    #[test]
    fn host_pattern_matching() {
        assert!(host_matches_pattern("docs.rs", "*"));
        assert!(host_matches_pattern("gist.github.com", "*.github.com"));
        assert!(host_matches_pattern("github.com", "*.github.com"));
        assert!(!host_matches_pattern("notgithub.com", "*.github.com"));
    }

    #[test]
    fn compiles_autofill_scripts_without_leaking_passwords_in_init_or_candidates() {
        let init = compile_init_script("example.com", None, "", &[], true, false, false);
        assert!(init.contains("__arcSetAutofillCandidates"));
        assert!(init.contains("__arcApplyAutofill"));
        assert!(init.contains("attachShadow({ mode: 'closed' })"));

        let cand = AutofillCandidate {
            id: "11111111-1111-1111-1111-111111111111".to_owned(),
            username: "alice@example.com".to_owned(),
            title: "Example".to_owned(),
            host: "example.com".to_owned(),
            kind: "login".to_owned(),
        };
        let cand_js = compile_autofill_candidates_script(&[cand]);
        assert!(cand_js.contains("alice@example.com"));
        assert!(!cand_js.contains("My$Secret\"Pass"));

        let checked = compile_autofill_apply_script_checked("a", "b", "https://login.example.com:8443/x");
        assert!(checked.contains(r#"location.origin !== "https://login.example.com:8443""#));
        assert!(compile_autofill_apply_script_checked("a", "b", "about:blank").is_empty());

        let apply_js = compile_autofill_apply_script("alice@example.com", "My$Secret\"Pass\\n");
        assert!(apply_js.contains("__arcApplyAutofill"));
        assert!(apply_js.contains("My$Secret\\\"Pass\\\\n"));
    }

    #[test]
    fn compiles_offline_reader_mode_toggle_script() {
        let js = compile_reader_mode_toggle_script();
        assert!(js.contains("arona-reader-overlay"));
        assert!(js.contains("#0E0F12"));
        assert!(js.contains("#E6E8EE"));
        assert!(js.contains("700px"));
        assert!(js.contains("1.72"));
        assert!(js.contains("A-"));
        assert!(js.contains("A+"));
        assert!(js.contains("Serif / Sans"));
        assert!(js.contains("Exit Reader (Alt+R)"));
        assert!(!js.contains("fetch("));
        assert!(!js.contains("XMLHttpRequest"));
    }

    #[test]
    fn init_script_is_gated_to_its_host() {
        let init = compile_init_script("example.com", None, "", &[], false, false, false);
        assert!(init_script_matches_host(&init, "example.com"));
        assert!(!init_script_matches_host(&init, "other.com"));
        assert!(!init_script_matches_host(&init, ""));
        let blank = compile_init_script("", None, "", &[], false, false, false);
        assert!(init_script_matches_host(&blank, ""));
        assert!(init_script_matches_host("console.log(1)", "any.com"));
    }

    #[test]
    fn compiles_auto_peek_flag() {
        let on = compile_init_script("example.com", None, "", &[], true, true, false);
        assert!(on.contains("window.__arcAutoPeek = true;"));
        let off = compile_init_script("example.com", None, "", &[], true, false, false);
        assert!(off.contains("window.__arcAutoPeek = false;"));
    }

    #[test]
    fn compiles_hover_zoom_bridge() {
        let init = compile_init_script("example.com", None, "", &[], true, false, false);
        assert!(init.contains("__arona_hover_zoom_host"));
        let off = compile_init_script("example.com", None, "", &[], false, false, false);
        assert!(!off.contains("__arona_hover_zoom_host"), "toggle off must drop the zoom script");
        assert!(init.contains("attachShadow({ mode: 'closed' })"));
        assert!(init.contains("largestFromSrcset"));
        assert!(init.contains("placeCard"));
        assert!(init.contains("Escape"));
        assert!(!init.contains("fetch("));
    }

    #[test]
    fn autofill_bridge_locks_globals_and_requires_trusted_events() {
        let init = compile_init_script("example.com", None, "", &[], true, false, false);
        assert!(init.contains("Object.defineProperty(window, name"));
        assert!(init.contains("writable: false"));
        assert!(init.contains("configurable: false"));
        assert!(!init.contains("window.__arcSetAutofillCandidates ="));
        assert!(!init.contains("window.__arcApplyAutofill ="));
        assert!(!init.contains("window.__arcFillGeneratedPassword ="));
        assert!(init.contains("defineBridgeFn('__arcPickLogin'") && PICK_LOGIN_JS.contains("__arcPickLogin()"));
        assert!(init.contains("event.isTrusted !== true"));
        assert!(init.contains("e.isTrusted !== true"));
    }

    #[test]
    fn boost_custom_js_and_userscripts_are_isolated_outside_bridge_iife() {
        let boost = Boost {
            id: BoostId::new(),
            host: "example.com".to_owned(),
            enabled: true,
            css: String::new(),
            js: "window.__boostMarker = 1; const broken = ;".to_owned(),
            zapped_selectors: Vec::new(),
            tint: BoostTint::None,
            visual: BoostVisual::default(),
        };
        let us = Userscript {
            id: crate::model::UserscriptId::new(),
            name: "test".to_owned(),
            host_pattern: "example.com".to_owned(),
            enabled: true,
            js: "window.__usMarker = 2;".to_owned(),
        };
        let init = compile_init_script("example.com", Some(&boost), "", &[&us], true, false, false);
        let bridge_end = init
            .find("initCwsBridge();\n}\n})();")
            .expect("bridge IIFE should close right after initCwsBridge");
        let run_user_pos = init
            .find("const runUserCode = () => {")
            .expect("separate user code IIFE should exist");
        let boost_pos = init
            .find("__boostMarker")
            .expect("boost JS should be present");
        let us_pos = init
            .find("__usMarker")
            .expect("userscript JS should be present");
        assert!(
            bridge_end < run_user_pos && run_user_pos < boost_pos && boost_pos < us_pos,
            "boost/userscript code must be outside the main bridge IIFE closure"
        );
        assert!(init[run_user_pos..].contains("new Function("));
    }

    #[test]
    fn headered_userscript_uses_bootstrap_not_new_function() {
        let us = Userscript {
            id: crate::model::UserscriptId::new(),
            name: "hdr".to_owned(),
            host_pattern: "*".to_owned(),
            enabled: true,
            js: "// ==UserScript==\n// @match https://example.com/*\n// ==/UserScript==\nwindow.__hdr = 1;".to_owned(),
        };
        let init = compile_init_script("example.com", None, "", &[&us], false, false, false);
        assert!(init.contains("__aronaUserscripts"));
        assert!(!init.contains("window.__hdr"));
    }

    #[test]
    fn reader_mode_sanitize_tree_strips_disallowed_tags_and_blocks_svg_data_uri() {
        let js = compile_reader_mode_toggle_script();
        for tag in [
            "'BASE'",
            "'META'",
            "'LINK'",
            "'STYLE'",
            "'SCRIPT'",
            "'NOSCRIPT'",
            "'IFRAME'",
            "'OBJECT'",
            "'EMBED'",
            "'TEMPLATE'",
            "'MATH'",
            "'SVG'",
            "'VIDEO'",
            "'AUDIO'",
            "'CANVAS'",
        ] {
            assert!(js.contains(tag), "stripTags should contain {tag}");
        }
        assert!(js.contains("node.insertBefore(child.firstChild, child);"));
        assert!(js.contains("data:image\\/(?:png|jpe?g|gif|webp|avif);"));
        assert!(js.contains("/^https?:\\/\\//i.test(abs)"));
        assert!(!js.contains("data:image/svg+xml"));
    }

    #[test]
    fn media_probe_polls_only_while_playing() {
        let init = compile_init_script("example.com", None, "", &[], true, false, false);
        assert!(!init.contains("setInterval(reportMedia, 1500);"));
        assert!(init.contains("startMediaPoll()"));
        assert!(init.contains("stopMediaPoll()"));
        assert!(init.contains("clearInterval(mediaPollTimer)"));
        assert!(!init.contains("if (document.hidden) {"), "the mini player shows hidden tabs");
        assert!(init.contains("evType === 'play' || evType === 'playing'"));
        assert!(init.contains("evType === 'pause' || evType === 'ended'"));
    }

    #[test]
    fn volume_helper_and_video_controls_compile_when_enabled() {
        let on = compile_init_script("example.com", None, "", &[], false, false, true);
        assert!(on.contains("window.__aronaSetVolume"));
        assert!(on.contains("window.__aronaVideoCtlInstalled"));
        assert!(on.contains("__arona_video_ctl_host"));
        assert!(on.contains("youtube"));
        assert!(!on.contains("fetch("));

        let off = compile_init_script("example.com", None, "", &[], false, false, false);
        assert!(off.contains("window.__aronaSetVolume"));
        assert!(!off.contains("window.__aronaVideoCtlInstalled"));
    }
}
