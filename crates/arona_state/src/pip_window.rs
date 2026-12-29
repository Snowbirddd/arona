//! Detached Picture-in-Picture window.
//!
//! CEF Alloy has no native video PiP (`requestPictureInPicture()` rejects), so the tab's live
//! CEF view is reparented into this always-on-top GPUI window and injected CSS makes its largest
//! playing `<video>` fill the viewport. Closing restores the view and removes the styles.

use arona_ui_kit::motion::Tactile as _;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use arona_core::TabId;
use arona_engine::WebRect;
use gpui::{
    AnyWindowHandle, Bounds, ClickEvent, Context, Entity, InteractiveElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, TitlebarOptions,
    Window, WindowBounds, WindowControlArea, WindowKind,
    WindowOptions, div, point, prelude::*, px, size, svg,
};

use crate::state::{BrowserController, hwnd_from_window};
use crate::theme_util::{
    Icon, hex_rgba, subtle_white,
};

const BAR_H: f32 = 28.0;
/// GPUI margin around the web view so window edges stay resizable (the CEF child HWND eats hit-tests).
const PAD: f32 = 4.0;
const DEFAULT_W: f32 = 480.0;
const DEFAULT_H: f32 = 270.0;
const BOTTOM_RIGHT_MARGIN: f32 = 20.0;

/// Smallest video side (logical px) the user can drag the PiP down to.
const MIN_VIDEO_SIDE: f32 = 120.0;
/// Dark frame around the video; pure black read as a cheap border.
const FRAME_BG: u32 = 0x15161A;

static PIP_OPEN_SEQ: AtomicU64 = AtomicU64::new(0);
/// Video aspect ratio (`f32` bits) the WM_SIZING hook locks to; 0 = unknown, don't constrain.
/// ponytail: one global, fine while only one PiP window can exist.
static PIP_ASPECT_BITS: AtomicU32 = AtomicU32::new(0);

/// Computes outer PiP window logical `(width, height)` matching the video's aspect ratio.
fn pip_window_size_for_aspect(video_w: u32, video_h: u32) -> (f32, f32) {
    if video_w == 0 || video_h == 0 {
        return (DEFAULT_W + PAD * 2.0, DEFAULT_H + BAR_H + PAD);
    }
    let ar = (video_w as f32 / video_h as f32).clamp(0.4, 2.6);
    let (vid_w, vid_h) = if ar >= 1.0 {
        let h = (DEFAULT_W / ar).clamp(160.0, 480.0);
        let w = (h * ar).clamp(240.0, 640.0);
        (w, (w / ar).clamp(160.0, 480.0))
    } else {
        let h = 460.0_f32;
        let w = (h * ar).clamp(200.0, 480.0);
        (w, (w / ar).clamp(240.0, 520.0))
    };
    (
        (vid_w + PAD * 2.0).round(),
        (vid_h + BAR_H + PAD).round(),
    )
}

/// Constrains an outer window rect `(left, top, right, bottom)` being dragged on `edge`
/// (Win32 `WMSZ_*`: 1 L, 2 R, 3 T, 4 TL, 5 TR, 6 B, 7 BL, 8 BR) so the video area
/// (outer size minus `chrome_w`/`chrome_h`) keeps aspect `ar`. Side edges drive the other axis;
/// corners average both axes. Edges opposite the drag stay put. `min_side` bounds the shorter
/// video side. All values are physical pixels.
#[cfg_attr(not(windows), allow(dead_code))]
fn constrain_rect_to_aspect(
    (l, t, r, b): (i32, i32, i32, i32),
    edge: u32,
    chrome_w: i32,
    chrome_h: i32,
    ar: f32,
    min_side: f32,
) -> (i32, i32, i32, i32) {
    let vid_w = (r - l - chrome_w) as f32;
    let vid_h = (b - t - chrome_h) as f32;
    let want_w = match edge {
        1 | 2 => vid_w,
        3 | 6 => vid_h * ar,
        4 | 5 | 7 | 8 => (vid_w + vid_h * ar) * 0.5,
        _ => return (l, t, r, b),
    };
    let min_w = if ar >= 1.0 { min_side * ar } else { min_side };
    let vid_w = want_w.max(min_w);
    let w = vid_w.round() as i32 + chrome_w;
    let h = (vid_w / ar).round() as i32 + chrome_h;
    let (l, r) = if matches!(edge, 1 | 4 | 7) { (r - w, r) } else { (l, l + w) };
    let (t, b) = if matches!(edge, 3 | 4 | 5) { (b - h, b) } else { (t, t + h) };
    (l, t, r, b)
}

/// Fits an outer window rect inside a snapped zone `(zx, zy, zcx, zcy)` within work area
/// `(wl, wt, wr, wb)` so the video area keeps aspect `ar`, anchoring to whichever outer work-area
/// edges/corners the zone touches and centering along unpinned axes. Returns `None` when the zone
/// already matches `ar` within rounding tolerance (so manual `WM_SIZING` drags are untouched).
#[cfg_attr(not(windows), allow(dead_code))]
fn fit_rect_in_zone_to_aspect(
    (zx, zy, zcx, zcy): (i32, i32, i32, i32),
    (wl, wt, wr, wb): (i32, i32, i32, i32),
    chrome_w: i32,
    chrome_h: i32,
    ar: f32,
    min_side: f32,
    snap_tol: i32,
) -> Option<(i32, i32, i32, i32)> {
    if ar <= 0.0 || !ar.is_finite() {
        return None;
    }
    let avail_w = (zcx - chrome_w).max(1) as f32;
    let avail_h = (zcy - chrome_h).max(1) as f32;
    if (avail_w - avail_h * ar).abs() <= (2.0 * ar).max(2.0)
        && (avail_h - avail_w / ar).abs() <= (2.0 / ar).max(2.0)
        && avail_w.min(avail_h) >= min_side - 2.0
    {
        return None;
    }
    let (mut vid_w, mut vid_h) = if avail_w / avail_h >= ar {
        (avail_h * ar, avail_h)
    } else {
        (avail_w, avail_w / ar)
    };
    let min_w = if ar >= 1.0 { min_side * ar } else { min_side };
    if vid_w < min_w {
        let max_vid_w = (wr - wl - chrome_w).max(1) as f32;
        let max_vid_h = (wb - wt - chrome_h).max(1) as f32;
        vid_w = min_w.min(max_vid_w.min(max_vid_h * ar));
        vid_h = vid_w / ar;
    }
    let new_cx = (vid_w.round().max(1.0) as i32 + chrome_w).min((wr - wl).max(chrome_w + 1));
    let new_cy = (vid_h.round().max(1.0) as i32 + chrome_h).min((wb - wt).max(chrome_h + 1));
    let mut new_x = if zx <= wl + snap_tol && zx + zcx < wr - snap_tol {
        zx
    } else if zx + zcx >= wr - snap_tol && zx > wl + snap_tol {
        zx + zcx - new_cx
    } else {
        zx + (zcx - new_cx) / 2
    };
    let mut new_y = if zy <= wt + snap_tol && zy + zcy < wb - snap_tol {
        zy
    } else if zy + zcy >= wb - snap_tol && zy > wt + snap_tol {
        zy + zcy - new_cy
    } else {
        zy + (zcy - new_cy) / 2
    };
    new_x = new_x.clamp(wl, (wr - new_cx).max(wl));
    new_y = new_y.clamp(wt, (wb - new_cy).max(wt));
    Some((new_x, new_y, new_cx, new_cy))
}

const PIP_ENTER_JS: &str = r#"(() => {
  try {
    if (window.__aronaPipVideo) return;
    const fill = 'visibility:visible;position:fixed;inset:0;top:0;left:0;right:0;bottom:0;'
      + 'width:100%;height:100%;min-width:0;min-height:0;max-width:none;max-height:none;'
      + 'margin:0;padding:0;border:0;border-radius:0;z-index:2147483647;object-fit:contain;'
      + 'object-position:center;background:#000;transform:none;translate:none;scale:none;'
      + 'clip:auto;clip-path:none;opacity:1';
    const important = fill.split(';').map((d) => d + '!important').join(';');
    const ancCss = '[data-arona-pip-anc]{transform:none!important;translate:none!important;'
      + 'scale:none!important;rotate:none!important;filter:none!important;'
      + 'backdrop-filter:none!important;contain:none!important;container-type:normal!important;'
      + 'content-visibility:visible!important;will-change:auto!important;perspective:none!important;'
      + 'clip:auto!important;clip-path:none!important;overflow:visible!important;mask:none!important}';
    const docCss = 'html,body{margin:0!important;padding:0!important;width:100%!important;'
      + 'height:100%!important;min-width:0!important;min-height:0!important;overflow:hidden!important;'
      + 'background:#000!important;transform:none!important;zoom:1!important}'
      + 'body *{visibility:hidden!important}'
      + 'video[data-arona-pip]{' + important + '}' + ancCss;
    const shadowCss = 'video[data-arona-pip]{' + important + '}' + ancCss;
    const conflictProps = [
      'position', 'inset', 'top', 'left', 'right', 'bottom',
      'width', 'height', 'min-width', 'min-height', 'max-width', 'max-height',
      'margin', 'padding', 'border', 'border-radius', 'z-index',
      'object-fit', 'object-position', 'transform', 'translate', 'scale',
      'clip', 'clip-path', 'visibility', 'opacity'
    ];
    const findVideo = () => {
      const all = [];
      const collect = (root) => {
        try {
          root.querySelectorAll('video').forEach((el) => all.push(el));
          root.querySelectorAll('*').forEach((el) => { if (el.shadowRoot) collect(el.shadowRoot); });
        } catch (_) {}
      };
      collect(document);
      const area = (el) => el.clientWidth * el.clientHeight;
      const ready = all.filter((el) => el.readyState >= 1).sort((a, b) => area(b) - area(a));
      return ready.find((el) => !el.paused && !el.ended) || ready[0] || null;
    };
    const cleanupVideo = () => {
      const prev = window.__aronaPipVideo;
      if (prev) {
        if (window.__aronaPipOnSize) {
          prev.removeEventListener('loadedmetadata', window.__aronaPipOnSize);
          prev.removeEventListener('resize', window.__aronaPipOnSize);
          prev.removeEventListener('playing', window.__aronaPipOnSize);
        }
        prev.removeAttribute('data-arona-pip');
        prev.controls = !!window.__aronaPipControls;
        const s = window.__aronaPipPrevStyle;
        if (s == null) prev.removeAttribute('style'); else prev.setAttribute('style', s);
      }
      (window.__aronaPipAnc || []).forEach((n) => n.removeAttribute('data-arona-pip-anc'));
      if (window.__aronaPipShadowStyle) {
        try { window.__aronaPipShadowStyle.remove(); } catch (_) {}
        window.__aronaPipShadowStyle = null;
      }
      window.__aronaPipAnc = null;
      window.__aronaPipVideo = null;
    };
    let stripping = false;
    const stripInline = (v) => {
      if (!v || stripping) return;
      stripping = true;
      try {
        for (const p of conflictProps) {
          if (v.style.getPropertyValue(p)) v.style.removeProperty(p);
        }
      } finally {
        stripping = false;
      }
    };
    let lastPosted = '';
    const postSize = () => {
      const v = window.__aronaPipVideo;
      if (!v) return;
      const vw = Math.round(v.videoWidth || 0);
      const vh = Math.round(v.videoHeight || 0);
      const w = vw > 0 && vh > 0 ? vw : (!lastPosted ? Math.round(v.clientWidth || 0) : 0);
      const h = vw > 0 && vh > 0 ? vh : (!lastPosted ? Math.round(v.clientHeight || 0) : 0);
      if (w > 0 && h > 0) {
        const key = w + 'x' + h;
        if (key === lastPosted) return;
        lastPosted = key;
        try { window.chrome.webview.postMessage(JSON.stringify({ type: 'pip_video_size', width: w, height: h })); } catch (_) {}
      }
    };
    window.__aronaPipOnSize = postSize;
    const st = document.createElement('style');
    st.id = '__arona_pip_style';
    st.textContent = docCss;
    document.documentElement.appendChild(st);

    const bindVideo = (v) => {
      window.__aronaPipVideo = v;
      window.__aronaPipPrevStyle = v.getAttribute('style');
      window.__aronaPipControls = v.controls;
      v.controls = false;
      v.setAttribute('data-arona-pip', '');
      stripInline(v);
      window.__aronaPipAnc = [];
      for (let n = v.parentElement || (v.getRootNode() && v.getRootNode().host); n;
           n = n.parentElement || (n.getRootNode() && n.getRootNode().host)) {
        n.setAttribute('data-arona-pip-anc', '');
        window.__aronaPipAnc.push(n);
      }
      const root = v.getRootNode();
      if (root && root !== document) {
        const sst = document.createElement('style');
        sst.id = '__arona_pip_style';
        sst.textContent = shadowCss;
        root.appendChild(sst);
        window.__aronaPipShadowStyle = sst;
      }
      v.addEventListener('loadedmetadata', postSize);
      v.addEventListener('resize', postSize);
      v.addEventListener('playing', postSize);
      if (window.__aronaPipMO) {
        window.__aronaPipMO.disconnect();
        window.__aronaPipMO.observe(v, { attributes: true, attributeFilter: ['style'] });
        if (v.parentNode) window.__aronaPipMO.observe(v.parentNode, { childList: true });
      }
      postSize();
    };

    const first = findVideo();
    if (!first) {
      st.remove();
      try { window.chrome.webview.postMessage(JSON.stringify({ type: 'pip_no_video' })); } catch (_) {}
      return;
    }

    const repinIfNeeded = () => {
      const cur = window.__aronaPipVideo;
      if (cur && cur.isConnected) return false;
      cleanupVideo();
      const next = findVideo();
      if (next) bindVideo(next);
      return true;
    };

    const mo = new MutationObserver(() => {
      if (stripping) return;
      if (repinIfNeeded()) return;
      const cur = window.__aronaPipVideo;
      if (cur) {
        stripInline(cur);
        mo.takeRecords();
        postSize();
      }
    });
    window.__aronaPipMO = mo;

    const ro = new ResizeObserver(() => {
      if (!repinIfNeeded()) {
        const cur = window.__aronaPipVideo;
        if (cur) {
          stripInline(cur);
          mo.takeRecords();
          postSize();
        }
      }
    });
    ro.observe(document.documentElement);
    window.__aronaPipRO = ro;

    bindVideo(first);
    window.dispatchEvent(new Event('resize'));
  } catch (_) {}
})();"#;

const PIP_EXIT_JS: &str = r#"(() => {
  try {
    if (window.__aronaPipRO) { window.__aronaPipRO.disconnect(); window.__aronaPipRO = null; }
    if (window.__aronaPipMO) { window.__aronaPipMO.disconnect(); window.__aronaPipMO = null; }
    const st = document.getElementById('__arona_pip_style');
    if (st) st.remove();
    if (window.__aronaPipShadowStyle) {
      try { window.__aronaPipShadowStyle.remove(); } catch (_) {}
      window.__aronaPipShadowStyle = null;
    }
    const v = window.__aronaPipVideo;
    if (v) {
      if (window.__aronaPipOnSize) {
        v.removeEventListener('loadedmetadata', window.__aronaPipOnSize);
        v.removeEventListener('resize', window.__aronaPipOnSize);
        v.removeEventListener('playing', window.__aronaPipOnSize);
      }
      v.removeAttribute('data-arona-pip');
      v.controls = !!window.__aronaPipControls;
      const s = window.__aronaPipPrevStyle;
      if (s == null) v.removeAttribute('style'); else v.setAttribute('style', s);
    }
    (window.__aronaPipAnc || []).forEach((n) => n.removeAttribute('data-arona-pip-anc'));
    window.__aronaPipVideo = null;
    window.__aronaPipOnSize = null;
    window.__aronaPipPrevStyle = null;
    window.__aronaPipAnc = null;
    window.dispatchEvent(new Event('resize'));
  } catch (_) {}
})();"#;

const PIP_PLAY_PAUSE_JS: &str = r#"(() => {
  const v = window.__aronaPipVideo;
  if (v) { v.paused ? v.play().catch(() => {}) : v.pause(); }
})();"#;

fn pip_seek_js(delta_secs: i32) -> String {
    format!(
        "(() => {{ const v = window.__aronaPipVideo; \
         if (v) v.currentTime = Math.max(0, v.currentTime + ({delta_secs})); }})();"
    )
}


/// Whether the floating window shows a stripped `<video>` PiP player or a full browser tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipMode {
    Video,
    Tab,
}

const POPOUT_DEFAULT_W: f32 = 520.0;
const POPOUT_DEFAULT_H: f32 = 680.0;

/// The tab currently floated into the PiP / Pop-out window.
pub struct PipSession {
    pub tab_id: TabId,
    pub window: AnyWindowHandle,
    pub mode: PipMode,
    /// True while the floating window stays above other normal windows (`HWND_TOPMOST`).
    pub on_top: bool,
    /// Opened by Auto-PiP; closes again when the tab is re-activated.
    pub auto: bool,
    /// Video intrinsic aspect ratio (`videoWidth / videoHeight`), updated once reported by JS.
    pub aspect_ratio: Option<f32>,
    /// True while the window remains in its default bottom-right pinned state (not manually moved).
    pub pinned_bottom_right: bool,
}

impl BrowserController {
    pub fn is_pip_tab(&self, tab_id: TabId) -> bool {
        self.pip.as_ref().is_some_and(|p| p.tab_id == tab_id)
    }

    pub fn is_popout_tab(&self, tab_id: TabId) -> bool {
        self.pip
            .as_ref()
            .is_some_and(|p| p.mode == PipMode::Tab && p.tab_id == tab_id)
    }

    /// The Peek or pop-out window showing `tab_id`; None when it is in the main window.
    pub(crate) fn floating_window_for(&self, tab_id: TabId) -> Option<AnyWindowHandle> {
        self.peek_sessions
            .get(&tab_id)
            .and_then(|p| p.window_handle)
            .or_else(|| self.pip.as_ref().filter(|_| self.is_popout_tab(tab_id)).map(|p| p.window))
    }

    /// Focuses the active float window without docking it back into the main viewport (D1).
    pub fn focus_pip_window(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.pip.as_ref().map(|p| p.window) else {
            return;
        };
        cx.spawn(async move |_, cx| {
            cx.update(|cx| {
                let _ = handle.update(cx, |_, window, _| window.activate());
            });
        })
        .detach();
    }

    /// Pops a tab out into a full floating browser window (D1), or docks it back if already popped out.
    pub fn toggle_popout_tab(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        if self.is_popout_tab(tab_id) {
            self.pip_back_to_tab(cx);
        } else {
            self.open_pip_inner(tab_id, PipMode::Tab, false, cx);
        }
    }

    /// Opens (or closes, if `tab_id` is already floating) the detached Picture-in-Picture window.
    pub fn toggle_picture_in_picture(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        if self.is_pip_tab(tab_id) {
            self.close_pip(cx);
        } else {
            self.open_pip(tab_id, false, cx);
        }
    }

    pub fn open_pip(&mut self, tab_id: TabId, auto: bool, cx: &mut Context<Self>) {
        self.open_pip_inner(tab_id, PipMode::Video, auto, cx);
    }

    fn eject_from_viewport(&mut self, tab_id: TabId) {
        self.data.close_split_pane(tab_id);
        let fallback = self
            .mru_tabs
            .iter()
            .copied()
            .find(|&id| id != tab_id && self.data.tabs.contains_key(&id))
            .or_else(|| {
                self.data
                    .active_space()
                    .and_then(|s| s.today.iter().copied().find(|&id| id != tab_id))
            });
        if self.data.active_tab_id() == Some(tab_id)
            && let Some(sp) = self.data.active_space_mut()
        {
            sp.active_tab = fallback;
        }
    }

    fn open_pip_inner(
        &mut self,
        tab_id: TabId,
        mode: PipMode,
        auto: bool,
        cx: &mut Context<Self>,
    ) {
        if mode == PipMode::Tab {
            if !self.ensure_view_created_for_tab(tab_id) {
                self.show_toast("Open a web page tab before popping it out", cx);
                return;
            }
        } else if !self.engine.is_view_live(tab_id) {
            self.show_toast("No active media tab for Picture-in-Picture", cx);
            return;
        }
        self.close_pip(cx);
        if mode == PipMode::Tab {
            // D1: remove from main viewport while keeping the tab in sidebar lists.
            self.eject_from_viewport(tab_id);
            self.mark_dirty(cx);
            cx.notify();
        }
        let seq = PIP_OPEN_SEQ.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let (init_w, init_h) = match mode {
            PipMode::Video => pip_window_size_for_aspect(0, 0),
            PipMode::Tab => (POPOUT_DEFAULT_W, POPOUT_DEFAULT_H),
        };
        let win_size = size(px(init_w), px(init_h));
        let display_id = self.main_display_id;
        let initial_display_bounds = self.main_display_bounds;
        let saved_bounds = match mode {
            PipMode::Video => self.pip_last_bounds,
            PipMode::Tab => self.popout_last_bounds,
        };
        let title_str = if mode == PipMode::Tab {
            self.data
                .tabs
                .get(&tab_id)
                .map(|t| t.display_title().to_owned())
                .unwrap_or_else(|| "Arona".to_owned())
        } else {
            "Picture-in-Picture".to_owned()
        };
        cx.spawn(async move |this, cx| {
            cx.update(|cx| {
                if PIP_OPEN_SEQ.load(Ordering::SeqCst) != seq {
                    return;
                }
                let Some(ctrl) = this.upgrade() else {
                    return;
                };
                if ctrl.read(cx).pip.is_some() {
                    return;
                }
                // Reopen where the user left it, clamped onto the display that still holds its center.
                let restored = saved_bounds.and_then(|b| {
                    let center = b.center();
                    let d = cx
                        .displays()
                        .into_iter()
                        .map(|d| d.bounds())
                        .find(|d| d.contains(&center))?;
                    // Keep the whole window on that display (top-left wins if it's too big).
                    let x = f32::from(b.origin.x)
                        .min(f32::from(d.origin.x + d.size.width - b.size.width))
                        .max(f32::from(d.origin.x));
                    let y = f32::from(b.origin.y)
                        .min(f32::from(d.origin.y + d.size.height - b.size.height))
                        .max(f32::from(d.origin.y));
                    Some(Bounds {
                        origin: point(px(x), px(y)),
                        size: b.size,
                    })
                });
                let display_bounds = initial_display_bounds.or_else(|| {
                    display_id
                        .and_then(|id| cx.displays().into_iter().find(|d| d.id() == id))
                        .or_else(|| cx.primary_display())
                        .map(|d| d.bounds())
                });
                let pinned = mode == PipMode::Video && restored.is_none();
                let bounds = restored
                    .or_else(|| {
                        if mode == PipMode::Tab {
                            None
                        } else {
                            display_bounds.map(|d| Bounds {
                                origin: point(
                                    d.origin.x + d.size.width - win_size.width - px(BOTTOM_RIGHT_MARGIN),
                                    d.origin.y + d.size.height - win_size.height - px(68.),
                                ),
                                size: win_size,
                            })
                        }
                    })
                    .unwrap_or_else(|| Bounds::centered(display_id, win_size, cx));
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some(title_str.into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    focus: mode == PipMode::Tab,
                    show: true,
                    kind: WindowKind::Floating,
                    is_movable: true,
                    is_resizable: true,
                    is_minimizable: false,
                    display_id,
                    #[cfg(target_os = "windows")]
                    windows_window_background: gpui::WindowsWindowBackground::Opaque,
                    ..Default::default()
                };
                let _ = cx.open_window(options, move |window, cx| {
                    cx.new(|cx| PipWindow::new(ctrl, tab_id, mode, auto, pinned, window, cx))
                });
            });
        })
        .detach();
    }

    /// Detaches the floated view back to the main window without removing the PiP window.
    fn detach_pip(&mut self, cx: &mut Context<Self>) -> Option<PipSession> {
        PIP_OPEN_SEQ.fetch_add(1, Ordering::SeqCst);
        let p = self.pip.take()?;
        PIP_ASPECT_BITS.store(0, Ordering::Relaxed);
        if self.engine.has_view(p.tab_id) {
            if p.mode == PipMode::Video {
                self.engine.execute_script(p.tab_id, PIP_EXIT_JS);
            }
            if let Some(h) = self.main_hwnd {
                self.engine.reparent_view(p.tab_id, h);
                self.engine.set_bounds(p.tab_id, WebRect::default(), false);
            }
        }
        self.ensure_visible_views_created();
        cx.notify();
        Some(p)
    }

    /// Returns the floated view to the main window (hidden until the next layout pass shows it).
    pub fn close_pip(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.detach_pip(cx) else {
            return;
        };
        let handle = p.window;
        let mode = p.mode;
        let pinned = p.pinned_bottom_right;
        cx.spawn(async move |this, cx| {
            let bounds = cx.update(|cx| {
                handle
                    .update(cx, |_, window, _| {
                        let b = window.bounds();
                        remove_pip_hwnd_hooks(window);
                        window.remove_window();
                        b
                    })
                    .ok()
            });
            if let Some(b) = bounds {
                let _ = this.update(cx, |c, _| match mode {
                    PipMode::Video => c.pip_last_bounds = (!pinned).then_some(b),
                    PipMode::Tab => c.popout_last_bounds = Some(b),
                });
            }
        })
        .detach();
    }

    /// Closes PiP and switches the main window back to the floated tab.
    pub fn pip_back_to_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.pip.as_ref().map(|p| p.tab_id) else {
            return;
        };
        self.close_pip(cx);
        self.activate_tab(tab_id, cx);
        if let Some(main) = self.main_window_handle {
            cx.spawn(async move |_, cx| {
                cx.update(|cx| {
                    let _ = main.update(cx, |_, window, _| window.activate());
                });
            })
            .detach();
        }
    }

    /// Auto-PiP hook for `activate_tab`: float the tab being left if it plays media, and
    /// dock an auto-opened PiP when its tab comes back.
    pub(crate) fn auto_pip_on_switch(
        &mut self,
        prev: Option<TabId>,
        next: TabId,
        cx: &mut Context<Self>,
    ) {
        if self
            .pip
            .as_ref()
            .is_some_and(|p| p.mode == PipMode::Video && p.auto && p.tab_id == next)
        {
            self.close_pip(cx);
            return;
        }
        let Some(prev) = prev.filter(|&p| p != next) else {
            return;
        };
        if self.data.auto_pip
            && self.pip.is_none()
            && !self.data.is_tab_visible(prev)
            && self.data.tabs.get(&prev).is_some_and(|t| t.is_playing_audio)
            && self.engine.is_view_live(prev)
        {
            self.open_pip(prev, true, cx);
        }
    }

    /// The injected script found no `<video>` in the floated tab.
    pub(crate) fn pip_no_video(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        if self.is_pip_tab(tab_id) {
            self.close_pip(cx);
            self.show_toast("No video found for Picture-in-Picture", cx);
        }
    }

    /// Resizes the active PiP window to match the video's intrinsic aspect ratio,
    /// keeping it pinned to the bottom-right corner if the user hasn't moved it.
    pub(crate) fn pip_video_size(
        &mut self,
        tab_id: TabId,
        width: u32,
        height: u32,
        cx: &mut Context<Self>,
    ) {
        if width == 0 || height == 0 {
            return;
        }
        let Some(p) = self.pip.as_mut().filter(|p| p.tab_id == tab_id) else {
            return;
        };
        if p.mode != PipMode::Video {
            return;
        }
        let ar = (width as f32 / height as f32).clamp(0.4, 2.6);
        let changed = p
            .aspect_ratio
            .is_none_or(|prev| (prev - ar).abs() > 0.015);
        p.aspect_ratio = Some(ar);
        PIP_ASPECT_BITS.store(ar.to_bits(), Ordering::Relaxed);
        if !changed {
            return;
        }
        let handle = p.window;
        let pinned = p.pinned_bottom_right;
        let (win_w, win_h) = pip_window_size_for_aspect(width, height);
        cx.spawn(async move |_, cx| {
            let _ = cx.update(|cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    if pinned {
                        pin_bottom_right_topmost(window, Some((win_w, win_h)));
                    } else {
                        let cur = window.bounds();
                        let cur_vid_w =
                            (f32::from(cur.size.width) - PAD * 2.0).max(MIN_VIDEO_SIDE);
                        let raw_h = cur_vid_w / ar;
                        let (mut new_vid_w, mut new_vid_h) = if raw_h < MIN_VIDEO_SIDE {
                            (MIN_VIDEO_SIDE * ar, MIN_VIDEO_SIDE)
                        } else {
                            (cur_vid_w, raw_h)
                        };
                        if let Some(d) = window.display(cx).or_else(|| cx.primary_display()) {
                            let db = d.bounds();
                            let max_w =
                                (f32::from(db.size.width) * 0.9 - PAD * 2.0).max(MIN_VIDEO_SIDE);
                            let max_h =
                                (f32::from(db.size.height) * 0.9 - BAR_H - PAD).max(MIN_VIDEO_SIDE);
                            let scale = (max_w / new_vid_w).min(max_h / new_vid_h).min(1.0);
                            new_vid_w *= scale;
                            new_vid_h *= scale;
                        }
                        let new_w = (new_vid_w + PAD * 2.0).round();
                        let new_h = (new_vid_h + BAR_H + PAD).round();
                        window.resize(size(px(new_w), px(new_h)));
                    }
                });
            });
        })
        .detach();
    }
}

pub struct PipWindow {
    controller: Entity<BrowserController>,
    tab_id: TabId,
    mode: PipMode,
    last_bounds: Bounds<gpui::Pixels>,
    last_web_bounds: Option<(WebRect, bool)>,
    /// What the bar last rendered; controller notifies that don't change it skip a re-render.
    bar_snapshot: BarSnapshot,
    _subscriptions: Vec<Subscription>,
}

/// `(is_pip_tab, has_view, title, muted, playing, on_top, can_back, can_fwd)`.
type BarSnapshot = (bool, bool, String, bool, bool, bool, bool, bool);

fn bar_snapshot(c: &BrowserController, tab_id: TabId) -> BarSnapshot {
    let (title, muted, playing, can_back, can_fwd) = c
        .data
        .tabs
        .get(&tab_id)
        .map(|t| {
            (
                t.media_title.clone().unwrap_or_else(|| t.display_title().to_owned()),
                t.is_muted,
                t.is_playing_audio,
                t.can_go_back,
                t.can_go_forward,
            )
        })
        .unwrap_or_default();
    let on_top = c.pip.as_ref().is_some_and(|p| p.tab_id == tab_id && p.on_top);
    (
        c.is_pip_tab(tab_id),
        c.engine.has_view(tab_id),
        title,
        muted,
        playing,
        on_top,
        can_back,
        can_fwd,
    )
}

impl PipWindow {
    fn new(
        controller: Entity<BrowserController>,
        tab_id: TabId,
        mode: PipMode,
        auto: bool,
        pinned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::popup_frame::apply_app_window_icon(window);
        let on_top = mode == PipMode::Video;
        if mode == PipMode::Video {
            let (init_w, init_h) = pip_window_size_for_aspect(0, 0);
            pin_bottom_right_topmost(window, pinned.then_some((init_w, init_h)));
            PIP_ASPECT_BITS.store((DEFAULT_W / DEFAULT_H).to_bits(), Ordering::Relaxed);
        } else {
            arona_ui_kit::win_util::set_window_always_on_top(window, false);
            PIP_ASPECT_BITS.store(0, Ordering::Relaxed);
        }
        install_pip_hwnd_hooks(window);
        let handle = window.window_handle();
        let hwnd = hwnd_from_window(window);
        controller.update(cx, |c, cx| {
            c.pip = Some(PipSession {
                tab_id,
                window: handle,
                mode,
                on_top,
                auto,
                aspect_ratio: None,
                pinned_bottom_right: pinned,
            });
            if let Some(h) = hwnd {
                c.engine.reparent_view(tab_id, h);
            }
            if mode == PipMode::Video {
                c.engine.execute_script(tab_id, PIP_ENTER_JS);
            }
            // Main window may be inactive/minimized; don't keep the process on EcoQoS while video plays.
            c.engine.set_background_power_mode(false);
            cx.notify();
        });

        // Tab closed, hibernated or navigated to an internal page: the view is gone, so close.
        let obs = cx.observe(&controller, move |this: &mut Self, ctrl, cx| {
            let snap = bar_snapshot(ctrl.read(cx), tab_id);
            if snap.0 && !snap.1 {
                ctrl.update(cx, |c, cx| c.close_pip(cx));
            } else if snap != this.bar_snapshot {
                this.bar_snapshot = snap;
                cx.notify();
            }
        });

        // Aspect lock lives in the WM_SIZING hook; this only notices a hand move to unpin.
        let bounds_sub = cx.observe_window_bounds(window, move |this, window, cx| {
            let cur = window.bounds();
            let prev = this.last_bounds;
            this.last_bounds = cur;
            let (cur_w, cur_h) = (f32::from(cur.size.width), f32::from(cur.size.height));
            let (prev_w, prev_h) = (f32::from(prev.size.width), f32::from(prev.size.height));
            let moved_only = (cur_w - prev_w).abs() < 0.5
                && (cur_h - prev_h).abs() < 0.5
                && ((f32::from(cur.origin.x) - f32::from(prev.origin.x)).abs() > 4.0
                    || (f32::from(cur.origin.y) - f32::from(prev.origin.y)).abs() > 4.0);
            if moved_only {
                this.controller.update(cx, |c, _| {
                    if let Some(p) = c.pip.as_mut().filter(|p| p.tab_id == tab_id) {
                        p.pinned_bottom_right = false;
                    }
                });
            }
            this.sync_web_bounds(window, cx);
            if cur.size != prev.size {
                cx.notify();
            }
        });

        let ctrl_for_close = controller.clone();
        window.on_window_should_close(cx, move |window, cx| {
            let b = window.bounds();
            remove_pip_hwnd_hooks(window);
            ctrl_for_close.update(cx, |c, cx| {
                let (mode, pinned) = c
                    .pip
                    .as_ref()
                    .map_or((PipMode::Video, true), |p| (p.mode, p.pinned_bottom_right));
                match mode {
                    PipMode::Video => c.pip_last_bounds = (!pinned).then_some(b),
                    PipMode::Tab => c.popout_last_bounds = Some(b),
                }
                if c.is_pip_tab(tab_id) {
                    c.detach_pip(cx);
                }
            });
            true
        });

        let snapshot = bar_snapshot(controller.read(cx), tab_id);
        Self {
            controller,
            tab_id,
            mode,
            last_bounds: window.bounds(),
            last_web_bounds: None,
            bar_snapshot: snapshot,
            _subscriptions: vec![obs, bounds_sub],
        }
    }
}

fn pip_web_rect(window: &Window) -> WebRect {
    let scale = window.scale_factor();
    let pad_px = (PAD * scale).round() as i32;
    let bar_px = (BAR_H * scale).round() as i32;
    let vp = window.viewport_size();
    #[cfg(windows)]
    let (client_w, client_h) = pip_hwnd(window)
        .and_then(|hwnd| unsafe {
            let mut cr = windows::Win32::Foundation::RECT::default();
            windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut cr)
                .is_ok()
                .then_some((cr.right - cr.left, cr.bottom - cr.top))
        })
        .unwrap_or_else(|| {
            (
                (f32::from(vp.width) * scale).round() as i32,
                (f32::from(vp.height) * scale).round() as i32,
            )
        });
    #[cfg(not(windows))]
    let (client_w, client_h) = (
        (f32::from(vp.width) * scale).round() as i32,
        (f32::from(vp.height) * scale).round() as i32,
    );
    WebRect {
        x: pad_px,
        y: bar_px,
        width: (client_w - pad_px * 2).max(1),
        height: (client_h - bar_px - pad_px).max(1),
    }
}

impl PipWindow {
    fn sync_web_bounds(&mut self, window: &Window, cx: &Context<Self>) {
        let ctrl = self.controller.read(cx);
        if !ctrl.is_pip_tab(self.tab_id) {
            return;
        }
        let rect = pip_web_rect(window);
        let visible = true;
        if self.last_web_bounds.as_ref() == Some(&(rect, visible)) {
            return;
        }
        self.last_web_bounds = Some((rect, visible));
        ctrl.engine.set_bounds(self.tab_id, rect, visible);
    }
}

impl Render for PipWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_id = self.tab_id;
        self.sync_web_bounds(window, cx);
        let ctrl = self.controller.read(cx);
        let (_, _, title, muted, playing, on_top, _can_back, _can_fwd) = bar_snapshot(ctrl, tab_id);
        let is_tab_mode = self.mode == PipMode::Tab;
        let hover = subtle_white(0.14);
        // `occlude` stops GPUI's hit test at the button, so the bar's Drag area underneath
        // doesn't turn the click into a caption drag (HTCAPTION).
        let btn = |id: &'static str, icon: Icon| {
            div()
                .id(id)
                .occlude()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded_md()
                .opacity(0.65)
                .group_hover("pip-bar", |s| s.opacity(1.0))
                .hover(move |s| s.bg(hover).opacity(1.0))
                .tactile()
                .child(svg().data(icon.svg()).size(px(14.)).text_color(hex_rgba(0xffffff, 0.95)))
        };

        crate::theme_util::root_type(div(), window)
            .size_full()
            .flex()
            .flex_col()
            .bg(hex_rgba(FRAME_BG, 1.0))
            .text_color(hex_rgba(0xffffff, 0.95))
            .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                    this.controller.update(cx, |c, cx| {
                        if c.is_pip_tab(tab_id) {
                            c.close_pip(cx);
                        }
                    });
                }
            }))
            .child(
                div()
                    .group("pip-bar")
                    .h(px(BAR_H))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(1.))
                    .pl(px(8.))
                    .pr(px(4.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pr(px(6.))
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(hex_rgba(0xffffff, 0.78))
                            .child(div().truncate().child(SharedString::from(title))),
                    )
                    .when(is_tab_mode, |d| {
                        d.child(btn("popout-back", Icon::Back).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.controller.read(cx).engine.go_back(tab_id);
                            },
                        )))
                        .child(btn("popout-fwd", Icon::Forward).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.controller.read(cx).engine.go_forward(tab_id);
                            },
                        )))
                        .child(btn("popout-reload", Icon::Reload).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.controller.read(cx).engine.reload(tab_id);
                            },
                        )))
                        .child(
                            btn("popout-pin", Icon::Pin)
                                .opacity(if on_top { 1.0 } else { 0.45 })
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    let next = this.controller.update(cx, |c, cx| {
                                        let next = if let Some(p) =
                                            c.pip.as_mut().filter(|p| p.tab_id == tab_id)
                                        {
                                            p.on_top = !p.on_top;
                                            p.on_top
                                        } else {
                                            false
                                        };
                                        cx.notify();
                                        next
                                    });
                                    arona_ui_kit::win_util::set_window_always_on_top(window, next);
                                })),
                        )
                    })
                    .when(!is_tab_mode, |d| {
                        d.child(btn("pip-back10", Icon::RotateCcw).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .read(cx)
                                    .engine
                                    .execute_script(tab_id, &pip_seek_js(-10));
                            },
                        )))
                        .child(btn("pip-play", if playing { Icon::Pause } else { Icon::Play }).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .read(cx)
                                    .engine
                                    .execute_script(tab_id, PIP_PLAY_PAUSE_JS);
                            }),
                        ))
                        .child(btn("pip-fwd10", Icon::RotateCw).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .read(cx)
                                    .engine
                                    .execute_script(tab_id, &pip_seek_js(10));
                            },
                        )))
                        .child(
                            btn("pip-mute", if muted { Icon::VolumeOff } else { Icon::VolumeOn })
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.toggle_mute_tab(tab_id, cx));
                                })),
                        )
                    })
                    .child(btn("pip-back", Icon::FullScreen).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.pip_back_to_tab(cx));
                        },
                    )))
                    .child(btn("pip-close", Icon::CloseWindow).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                if c.is_pip_tab(tab_id) {
                                    c.close_pip(cx);
                                }
                            });
                        },
                    ))),
            )
            .child(div().flex_1())
    }
}

#[cfg(windows)]
fn pip_hwnd(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    match hwnd_from_window(window) {
        Some(arona_engine::ParentWindowHandle::Win32(raw)) if raw != 0 => {
            Some(windows::Win32::Foundation::HWND(raw as *mut core::ffi::c_void))
        }
        _ => None,
    }
}

#[cfg(windows)]
const PIP_SUBCLASS_ID: usize = 0x50_49_50; // "PIP"

#[cfg(windows)]
unsafe fn pip_chrome_and_scale(
    hwnd: windows::Win32::Foundation::HWND,
) -> Option<(i32, i32, f32, windows::Win32::Foundation::RECT, windows::Win32::Foundation::RECT)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};
    // `Win32_UI_HiDpi` isn't a workspace feature; user32 export since Windows 10 1607.
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDpiForWindow(hwnd: *mut core::ffi::c_void) -> u32;
    }
    unsafe {
        let (mut wr, mut cr) = (RECT::default(), RECT::default());
        if !GetWindowRect(hwnd, &mut wr).is_ok() || !GetClientRect(hwnd, &mut cr).is_ok() {
            return None;
        }
        let dpi = GetDpiForWindow(hwnd.0);
        let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        // Real non-client frame + GPUI chrome around the video, in physical px.
        let chrome_w =
            (wr.right - wr.left) - (cr.right - cr.left) + (PAD * 2.0 * scale).round() as i32;
        let chrome_h =
            (wr.bottom - wr.top) - (cr.bottom - cr.top) + ((BAR_H + PAD) * scale).round() as i32;
        Some((chrome_w, chrome_h, scale, wr, cr))
    }
}

#[cfg(windows)]
unsafe fn sync_pip_child_hwnd(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_CHILD, GetWindow, IsWindowVisible, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOCOPYBITS,
        SWP_NOZORDER, SetWindowPos,
    };
    unsafe {
        let Ok(child) = GetWindow(hwnd, GW_CHILD) else {
            return;
        };
        if child.is_invalid() || !IsWindowVisible(child).as_bool() {
            return;
        }
        let Some((_, _, scale, _, cr)) = pip_chrome_and_scale(hwnd) else {
            return;
        };
        let pad_px = (PAD * scale).round() as i32;
        let bar_px = (BAR_H * scale).round() as i32;
        let w = (cr.right - cr.left - pad_px * 2).max(1);
        let h = (cr.bottom - cr.top - bar_px - pad_px).max(1);
        let _ = SetWindowPos(
            child,
            None,
            pad_px,
            bar_px,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// Locks live drag (`WM_SIZING`), Windows Snap (`WM_WINDOWPOSCHANGING`), and maximize
/// (`WM_SYSCOMMAND`) to the video aspect, keeps the CEF child HWND pinned in `WM_SIZE`, and
/// swallows caption double-clicks so the drag bar can't maximize the PiP.
#[cfg(windows)]
unsafe extern "system" fn pip_subclass_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _ref: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{LRESULT, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, MonitorFromWindow,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        HTCAPTION, IsIconic, SC_MAXIMIZE, SET_WINDOW_POS_FLAGS, SIZE_MINIMIZED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WINDOWPOS,
        WM_EXITSIZEMOVE, WM_NCDESTROY, WM_NCLBUTTONDBLCLK, WM_SIZE, WM_SIZING, WM_SYSCOMMAND,
        WM_WINDOWPOSCHANGING,
    };
    unsafe {
        match msg {
            WM_EXITSIZEMOVE => sync_pip_child_hwnd(hwnd),
            WM_SIZING if lparam.0 != 0 => {
                let ar = f32::from_bits(PIP_ASPECT_BITS.load(Ordering::Relaxed));
                if ar > 0.0
                    && let Some((chrome_w, chrome_h, scale, _, _)) = pip_chrome_and_scale(hwnd)
                {
                    let rect = &mut *(lparam.0 as *mut RECT);
                    let (l, t, r, b) = constrain_rect_to_aspect(
                        (rect.left, rect.top, rect.right, rect.bottom),
                        wparam.0 as u32,
                        chrome_w,
                        chrome_h,
                        ar,
                        MIN_VIDEO_SIDE * scale,
                    );
                    *rect = RECT { left: l, top: t, right: r, bottom: b };
                    return LRESULT(1);
                }
            }
            WM_WINDOWPOSCHANGING if lparam.0 != 0 => {
                let ar = f32::from_bits(PIP_ASPECT_BITS.load(Ordering::Relaxed));
                if ar > 0.0 && !IsIconic(hwnd).as_bool() {
                    let wp = &mut *(lparam.0 as *mut WINDOWPOS);
                    if (wp.flags & SWP_NOSIZE) == SET_WINDOW_POS_FLAGS(0)
                        && wp.cx > 0
                        && wp.cy > 0
                        && let Some((chrome_w, chrome_h, scale, wr, _)) = pip_chrome_and_scale(hwnd)
                    {
                        let nomove = (wp.flags & SWP_NOMOVE) != SET_WINDOW_POS_FLAGS(0);
                        let zone_x = if nomove { wr.left } else { wp.x };
                        let zone_y = if nomove { wr.top } else { wp.y };
                        let proposed = RECT {
                            left: zone_x,
                            top: zone_y,
                            right: zone_x + wp.cx,
                            bottom: zone_y + wp.cy,
                        };
                        let mut hmon = MonitorFromRect(&proposed, MONITOR_DEFAULTTONEAREST);
                        if hmon.is_invalid() {
                            hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        }
                        let mut info = MONITORINFO {
                            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        if GetMonitorInfoW(hmon, &mut info).as_bool() {
                            let work = info.rcWork;
                            if let Some((nx, ny, ncx, ncy)) = fit_rect_in_zone_to_aspect(
                                (zone_x, zone_y, wp.cx, wp.cy),
                                (work.left, work.top, work.right, work.bottom),
                                chrome_w,
                                chrome_h,
                                ar,
                                MIN_VIDEO_SIDE * scale,
                                (24.0 * scale).round() as i32,
                            ) {
                                wp.cx = ncx;
                                wp.cy = ncy;
                                if !nomove {
                                    wp.x = nx;
                                    wp.y = ny;
                                }
                            }
                        }
                    }
                }
            }
            WM_SYSCOMMAND if (wparam.0 & 0xFFF0) == SC_MAXIMIZE as usize => {
                let ar = f32::from_bits(PIP_ASPECT_BITS.load(Ordering::Relaxed));
                if ar > 0.0
                    && let Some((chrome_w, chrome_h, scale, _, _)) = pip_chrome_and_scale(hwnd)
                {
                    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut info = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(hmon, &mut info).as_bool() {
                        let work = info.rcWork;
                        let zone = (
                            work.left,
                            work.top,
                            work.right - work.left,
                            work.bottom - work.top,
                        );
                        let (nx, ny, ncx, ncy) = fit_rect_in_zone_to_aspect(
                            zone,
                            (work.left, work.top, work.right, work.bottom),
                            chrome_w,
                            chrome_h,
                            ar,
                            MIN_VIDEO_SIDE * scale,
                            (24.0 * scale).round() as i32,
                        )
                        .unwrap_or(zone);
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            nx,
                            ny,
                            ncx,
                            ncy,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                        return LRESULT(0);
                    }
                }
            }
            WM_SIZE if wparam.0 != SIZE_MINIMIZED as usize => {
                let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                sync_pip_child_hwnd(hwnd);
                return res;
            }
            WM_NCLBUTTONDBLCLK if wparam.0 == HTCAPTION as usize => return LRESULT(0),
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(pip_subclass_proc), PIP_SUBCLASS_ID);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// Installs the WM_SIZING aspect lock and asks DWM for rounded corners (Win11; ignored elsewhere).
#[cfg(windows)]
fn install_pip_hwnd_hooks(window: &Window) {
    use windows::Win32::Graphics::Dwm::{
        DWM_WINDOW_CORNER_PREFERENCE, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use windows::Win32::UI::Shell::SetWindowSubclass;
    let Some(hwnd) = pip_hwnd(window) else {
        return;
    };
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(pip_subclass_proc), PIP_SUBCLASS_ID, 0);
        let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::from_ref(&corner).cast(),
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        // Subtle 1px outline (COLORREF is 0x00BBGGRR).
        let border: u32 = 0x003A3836;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            std::ptr::from_ref(&border).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(windows)]
fn remove_pip_hwnd_hooks(window: &Window) {
    use windows::Win32::UI::Shell::RemoveWindowSubclass;
    if let Some(hwnd) = pip_hwnd(window) {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(pip_subclass_proc), PIP_SUBCLASS_ID);
        }
    }
}

#[cfg(not(windows))]
fn install_pip_hwnd_hooks(_window: &Window) {}

#[cfg(not(windows))]
fn remove_pip_hwnd_hooks(_window: &Window) {}

/// Makes the PiP topmost; with `Some(logical size)` also resizes and pins it bottom-right.
#[cfg(windows)]
fn pin_bottom_right_topmost(window: &Window, pin: Option<(f32, f32)>) {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    if let Some(hwnd) = pip_hwnd(window) {
        let scale = window.scale_factor();
        let (logical_w, logical_h) = pin.unwrap_or_default();
        let w_px = (logical_w * scale).round().max(1.0) as i32;
        let h_px = (logical_h * scale).round().max(1.0) as i32;
        let margin_px = (BOTTOM_RIGHT_MARGIN * scale).round() as i32;
        unsafe {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if pin.is_some() && GetMonitorInfoW(hmon, &mut info).as_bool() {
                let work = info.rcWork;
                let x = (work.right - w_px - margin_px).max(work.left);
                let y = (work.bottom - h_px - margin_px).max(work.top);
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    w_px,
                    h_px,
                    SWP_NOACTIVATE,
                );
            } else {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

#[cfg(not(windows))]
fn pin_bottom_right_topmost(window: &mut Window, pin: Option<(f32, f32)>) {
    if let Some((w, h)) = pin {
        window.resize(size(px(w), px(h)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pip_window_size_scales_with_video_aspect_ratio() {
        // 16:9 landscape
        let (w16, h16) = pip_window_size_for_aspect(1920, 1080);
        assert_eq!((w16, h16), (488.0, 302.0));

        // 9:16 portrait (e.g. YouTube Shorts)
        let (w9, h9) = pip_window_size_for_aspect(1080, 1920);
        assert!(h9 > w9, "portrait video should yield tall PiP: {w9}x{h9}");
        let vid_ar = (w9 - PAD * 2.0) / (h9 - BAR_H - PAD);
        assert!((vid_ar - (9.0 / 16.0)).abs() < 0.02);

        // 4:3 classic video
        let (w4, h4) = pip_window_size_for_aspect(1440, 1080);
        let vid_ar4 = (w4 - PAD * 2.0) / (h4 - BAR_H - PAD);
        assert!((vid_ar4 - (4.0 / 3.0)).abs() < 0.02);

        // 0x0 fallback uses default 16:9
        assert_eq!(pip_window_size_for_aspect(0, 0), (488.0, 302.0));
    }

    #[test]
    fn constrain_rect_keeps_aspect_and_anchors_opposite_edges() {
        let (cw, ch) = (24, 60);
        let start = (100, 100, 600, 400);
        for ar in [16.0_f32 / 9.0, 9.0 / 16.0, 4.0 / 3.0] {
            for edge in 1..=8u32 {
                let (mut l, mut t, mut r, mut b) = start;
                // Simulate the OS growing the dragged side(s) by 80px.
                if matches!(edge, 1 | 4 | 7) { l -= 80; }
                if matches!(edge, 2 | 5 | 8) { r += 80; }
                if matches!(edge, 3 | 4 | 5) { t -= 80; }
                if matches!(edge, 6 | 7 | 8) { b += 80; }
                let (nl, nt, nr, nb) = constrain_rect_to_aspect((l, t, r, b), edge, cw, ch, ar, 120.0);
                let vid_ar = (nr - nl - cw) as f32 / (nb - nt - ch) as f32;
                assert!((vid_ar - ar).abs() < 0.01, "edge {edge} ar {ar}: got {vid_ar}");
                if matches!(edge, 1 | 4 | 7) { assert_eq!(nr, start.2, "edge {edge}: right moved"); }
                else { assert_eq!(nl, start.0, "edge {edge}: left moved"); }
                if matches!(edge, 3 | 4 | 5) { assert_eq!(nb, start.3, "edge {edge}: bottom moved"); }
                else { assert_eq!(nt, start.1, "edge {edge}: top moved"); }
            }
        }
        // Shrinking past the minimum stops at a 120px short side.
        let (l, t, r, b) = constrain_rect_to_aspect((0, 0, 50, 50), 8, cw, ch, 16.0 / 9.0, 120.0);
        assert_eq!((l, t), (0, 0));
        assert_eq!(b - t - ch, 120);
        assert!(r - l - cw >= 213);
        // Unknown edge leaves the rect alone.
        assert_eq!(constrain_rect_to_aspect(start, 0, cw, ch, 1.5, 120.0), start);
    }

    #[test]
    fn fit_rect_in_zone_preserves_aspect_on_left_right_corner_and_full_snaps() {
        let work = (0, 0, 1920, 1040);
        let (cw, ch) = (8, 32);
        let min_side = 120.0;
        let tol = 24;

        for ar in [16.0_f32 / 9.0, 9.0 / 16.0] {
            // Left Half
            let (nx, ny, ncx, ncy) =
                fit_rect_in_zone_to_aspect((0, 0, 960, 1040), work, cw, ch, ar, min_side, tol)
                    .expect("left half snap should adjust");
            let vid_ar = (ncx - cw) as f32 / (ncy - ch) as f32;
            assert!((vid_ar - ar).abs() < 0.01, "left half ar {ar}: got {vid_ar}");
            assert_eq!(nx, 0, "left half should flush left");
            assert_eq!(ny, (1040 - ncy) / 2, "left half should center vertically");

            // Right Half
            let (nx, ny, ncx, ncy) =
                fit_rect_in_zone_to_aspect((960, 0, 960, 1040), work, cw, ch, ar, min_side, tol)
                    .expect("right half snap should adjust");
            let vid_ar = (ncx - cw) as f32 / (ncy - ch) as f32;
            assert!((vid_ar - ar).abs() < 0.01, "right half ar {ar}: got {vid_ar}");
            assert_eq!(nx + ncx, 1920, "right half should flush right");
            assert_eq!(ny, (1040 - ncy) / 2, "right half should center vertically");

            // Top-Left Quarter
            let (nx, ny, ncx, ncy) =
                fit_rect_in_zone_to_aspect((0, 0, 960, 520), work, cw, ch, ar, min_side, tol)
                    .expect("top-left snap should adjust");
            assert!(((ncx - cw) as f32 / (ncy - ch) as f32 - ar).abs() < 0.01);
            assert_eq!((nx, ny), (0, 0));

            // Top-Right Quarter
            let (nx, ny, ncx, ncy) =
                fit_rect_in_zone_to_aspect((960, 0, 960, 520), work, cw, ch, ar, min_side, tol)
                    .expect("top-right snap should adjust");
            assert!(((ncx - cw) as f32 / (ncy - ch) as f32 - ar).abs() < 0.01);
            assert_eq!((nx + ncx, ny), (1920, 0));

            // Bottom-Left Quarter
            let (nx, ny, ncx, ncy) =
                fit_rect_in_zone_to_aspect((0, 520, 960, 520), work, cw, ch, ar, min_side, tol)
                    .expect("bottom-left snap should adjust");
            assert!(((ncx - cw) as f32 / (ncy - ch) as f32 - ar).abs() < 0.01);
            assert_eq!((nx, ny + ncy), (0, 1040));

            // Bottom-Right Quarter
            let (nx, ny, ncx, ncy) =
                fit_rect_in_zone_to_aspect((960, 520, 960, 520), work, cw, ch, ar, min_side, tol)
                    .expect("bottom-right snap should adjust");
            assert!(((ncx - cw) as f32 / (ncy - ch) as f32 - ar).abs() < 0.01);
            assert_eq!((nx + ncx, ny + ncy), (1920, 1040));

            // Full Work Area
            let (nx, ny, ncx, ncy) =
                fit_rect_in_zone_to_aspect((0, 0, 1920, 1040), work, cw, ch, ar, min_side, tol)
                    .expect("full work snap should adjust");
            assert!(((ncx - cw) as f32 / (ncy - ch) as f32 - ar).abs() < 0.01);
            assert_eq!(nx, (1920 - ncx) / 2);
            assert_eq!(ny, (1040 - ncy) / 2);

            // Already aspect-matched zone returns None
            assert_eq!(
                fit_rect_in_zone_to_aspect((nx, ny, ncx, ncy), work, cw, ch, ar, min_side, tol),
                None
            );
        }
    }
}
