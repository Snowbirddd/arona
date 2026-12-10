//! Detached Picture-in-Picture window.
//!
//! CEF Alloy has no native video PiP (`requestPictureInPicture()` rejects), so the tab's live
//! CEF view is reparented into this always-on-top GPUI window and injected CSS makes its largest
//! playing `<video>` fill the viewport. Closing restores the view and removes the styles.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use arona_core::TabId;
use arona_engine::WebRect;
use gpui::{
    AnyWindowHandle, Bounds, ClickEvent, Context, Entity, InteractiveElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, TitlebarOptions,
    Window, WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowKind,
    WindowOptions, div, point, prelude::*, px, size, svg,
};

use crate::state::{BrowserController, hwnd_from_window};
use crate::theme_util::{
    CTRL_CLOSE_WINDOW_SVG, CTRL_FULL_SCREEN_SVG, PAUSE_SVG, PLAY_SVG, ROTATE_CCW_SVG,
    ROTATE_CW_SVG, VOLUME_OFF_SVG, VOLUME_ON_SVG, hex_rgba, subtle_white,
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

const PIP_ENTER_JS: &str = r#"(() => {
  try {
    if (window.__aronaPipVideo) return;
    const all = [];
    const collect = (root) => {
      try {
        root.querySelectorAll('video').forEach((v) => all.push(v));
        root.querySelectorAll('*').forEach((el) => { if (el.shadowRoot) collect(el.shadowRoot); });
      } catch (_) {}
    };
    collect(document);
    const area = (v) => v.clientWidth * v.clientHeight;
    const ready = all.filter((v) => v.readyState >= 1).sort((a, b) => area(b) - area(a));
    const v = ready.find((v) => !v.paused && !v.ended) || ready[0];
    if (!v) {
      try { window.chrome.webview.postMessage(JSON.stringify({ type: 'pip_no_video' })); } catch (_) {}
      return;
    }
    window.__aronaPipVideo = v;
    window.__aronaPipPrevStyle = v.getAttribute('style');
    window.__aronaPipControls = v.controls;
    v.controls = false;
    v.setAttribute('data-arona-pip', '');
    window.__aronaPipAnc = [];
    for (let n = v.parentElement || (v.getRootNode() && v.getRootNode().host); n;
         n = n.parentElement || (n.getRootNode() && n.getRootNode().host)) {
      n.setAttribute('data-arona-pip-anc', '');
      window.__aronaPipAnc.push(n);
    }
    // Fill rules live in a stylesheet with !important: players like YouTube rewrite the video's
    // inline width/height/left/top on every resize, which would clobber inline !important values.
    const fill = 'visibility:visible;position:fixed;inset:0;left:0;top:0;right:auto;bottom:auto;'
      + 'width:100vw;height:100vh;min-width:0;min-height:0;max-width:none;max-height:none;'
      + 'margin:0;padding:0;border:0;border-radius:0;z-index:2147483647;object-fit:contain;'
      + 'object-position:center;background:#000;transform:none;translate:none;scale:none';
    const important = fill.split(';').map((d) => d + '!important').join(';');
    const st = document.createElement('style');
    st.id = '__arona_pip_style';
    st.textContent = 'html,body{overflow:hidden!important;background:#000!important}'
      + 'body *{visibility:hidden!important}'
      + 'video[data-arona-pip]{' + important + '}'
      + '[data-arona-pip-anc]{transform:none!important;filter:none!important;contain:none!important;'
      + 'will-change:auto!important;perspective:none!important;clip-path:none!important}';
    document.documentElement.appendChild(st);
    // Document stylesheets don't reach into shadow roots, so mirror the rules inline there.
    if (v.getRootNode() !== document) {
      fill.split(';').forEach((d) => {
        const i = d.indexOf(':');
        v.style.setProperty(d.slice(0, i), d.slice(i + 1), 'important');
      });
    }
    const postSize = () => {
      const w = Math.round(v.videoWidth || v.clientWidth || 0);
      const h = Math.round(v.videoHeight || v.clientHeight || 0);
      if (w > 0 && h > 0) {
        try { window.chrome.webview.postMessage(JSON.stringify({ type: 'pip_video_size', width: w, height: h })); } catch (_) {}
      }
    };
    window.__aronaPipOnSize = postSize;
    v.addEventListener('loadedmetadata', postSize);
    v.addEventListener('resize', postSize);
    postSize();
    window.dispatchEvent(new Event('resize'));
  } catch (_) {}
})();"#;

const PIP_EXIT_JS: &str = r#"(() => {
  try {
    const st = document.getElementById('__arona_pip_style');
    if (st) st.remove();
    const v = window.__aronaPipVideo;
    if (v) {
      if (window.__aronaPipOnSize) {
        v.removeEventListener('loadedmetadata', window.__aronaPipOnSize);
        v.removeEventListener('resize', window.__aronaPipOnSize);
      }
      v.removeAttribute('data-arona-pip');
      v.controls = !!window.__aronaPipControls;
      if (v.getRootNode() !== document) {
        const s = window.__aronaPipPrevStyle;
        if (s == null) v.removeAttribute('style'); else v.setAttribute('style', s);
      }
    }
    (window.__aronaPipAnc || []).forEach((n) => n.removeAttribute('data-arona-pip-anc'));
    window.__aronaPipVideo = null;
    window.__aronaPipOnSize = null;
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


/// The tab currently floated into the PiP window.
pub struct PipSession {
    pub tab_id: TabId,
    pub window: AnyWindowHandle,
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

    /// Opens (or closes, if `tab_id` is already floating) the detached Picture-in-Picture window.
    pub fn toggle_picture_in_picture(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        if self.is_pip_tab(tab_id) {
            self.close_pip(cx);
        } else {
            self.open_pip(tab_id, false, cx);
        }
    }

    pub fn open_pip(&mut self, tab_id: TabId, auto: bool, cx: &mut Context<Self>) {
        if !self.engine.is_view_live(tab_id) {
            self.show_toast("No active media tab for Picture-in-Picture", cx);
            return;
        }
        self.close_pip(cx);
        let seq = PIP_OPEN_SEQ.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let (init_w, init_h) = pip_window_size_for_aspect(0, 0);
        let win_size = size(px(init_w), px(init_h));
        let display_id = self.main_display_id;
        let initial_display_bounds = self.main_display_bounds;
        // Only set when the previous PiP was moved by hand (see `close_pip`).
        let saved_bounds = self.pip_last_bounds;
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
                let pinned = restored.is_none();
                let bounds = restored
                    .or_else(|| {
                        display_bounds.map(|d| Bounds {
                            origin: point(
                                d.origin.x + d.size.width - win_size.width - px(BOTTOM_RIGHT_MARGIN),
                                d.origin.y + d.size.height - win_size.height - px(68.),
                            ),
                            size: win_size,
                        })
                    })
                    .unwrap_or_else(|| Bounds::centered(display_id, win_size, cx));
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Picture-in-Picture".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    focus: false,
                    show: true,
                    kind: WindowKind::Floating,
                    is_movable: true,
                    is_resizable: true,
                    is_minimizable: false,
                    display_id,
                    window_background: WindowBackgroundAppearance::Opaque,
                    ..Default::default()
                };
                cx.open_window(options, move |window, cx| {
                    cx.new(|cx| PipWindow::new(ctrl, tab_id, auto, pinned, window, cx))
                })
                .detach();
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
            self.engine.execute_script(p.tab_id, PIP_EXIT_JS);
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
                // Remember only a hand-moved position; a pinned PiP re-pins bottom-right next time.
                let _ = this.update(cx, |c, _| c.pip_last_bounds = (!pinned).then_some(b));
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
                    let _ = main.update(cx, |_, window, _| window.activate_window());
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
        if self.pip.as_ref().is_some_and(|p| p.auto && p.tab_id == next) {
            self.close_pip(cx);
            return;
        }
        let Some(prev) = prev.filter(|&p| p != next) else {
            return;
        };
        if self.data.auto_pip
            && self.pip.is_none()
            && !self.data.visible_tab_ids().contains(&prev)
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
                let _ = handle.update(cx, |_, window, _| {
                    if pinned {
                        pin_bottom_right_topmost(window, Some((win_w, win_h)));
                    } else {
                        window.resize(size(px(win_w), px(win_h)));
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
    last_bounds: Bounds<gpui::Pixels>,
    last_web_bounds: Option<(WebRect, bool)>,
    /// What the bar last rendered; controller notifies that don't change it skip a re-render.
    bar_snapshot: BarSnapshot,
    _subscriptions: Vec<Subscription>,
}

/// `(is_pip_tab, has_view, title, muted, playing)`.
type BarSnapshot = (bool, bool, String, bool, bool);

fn bar_snapshot(c: &BrowserController, tab_id: TabId) -> BarSnapshot {
    let (title, muted, playing) = c
        .data
        .tabs
        .get(&tab_id)
        .map(|t| {
            (
                t.media_title.clone().unwrap_or_else(|| t.display_title().to_owned()),
                t.is_muted,
                t.is_playing_audio,
            )
        })
        .unwrap_or_default();
    (c.is_pip_tab(tab_id), c.engine.has_view(tab_id), title, muted, playing)
}

impl PipWindow {
    fn new(
        controller: Entity<BrowserController>,
        tab_id: TabId,
        auto: bool,
        pinned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::popup_frame::apply_app_window_icon(window);
        let (init_w, init_h) = pip_window_size_for_aspect(0, 0);
        pin_bottom_right_topmost(window, pinned.then_some((init_w, init_h)));
        PIP_ASPECT_BITS.store(0, Ordering::Relaxed);
        install_pip_hwnd_hooks(window);
        let handle = window.window_handle();
        let hwnd = hwnd_from_window(window);
        controller.update(cx, |c, cx| {
            c.pip = Some(PipSession {
                tab_id,
                window: handle,
                auto,
                aspect_ratio: None,
                pinned_bottom_right: pinned,
            });
            if let Some(h) = hwnd {
                c.engine.reparent_view(tab_id, h);
            }
            c.engine.execute_script(tab_id, PIP_ENTER_JS);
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
        });

        let ctrl_for_close = controller.clone();
        window.on_window_should_close(cx, move |window, cx| {
            let b = window.bounds();
            remove_pip_hwnd_hooks(window);
            ctrl_for_close.update(cx, |c, cx| {
                let pinned = c.pip.as_ref().is_none_or(|p| p.pinned_bottom_right);
                c.pip_last_bounds = (!pinned).then_some(b);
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
            last_bounds: window.bounds(),
            last_web_bounds: None,
            bar_snapshot: snapshot,
            _subscriptions: vec![obs, bounds_sub],
        }
    }
}

impl Render for PipWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_id = self.tab_id;
        let ctrl = self.controller.read(cx);
        if ctrl.is_pip_tab(tab_id) {
            let scale = window.scale_factor();
            let vp = window.viewport_size();
            let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
            let x = (PAD * scale).round() as i32;
            let y = (BAR_H * scale).round() as i32;
            let width = ((vw - PAD * 2.0).max(1.0) * scale).round() as i32;
            let height = ((vh - BAR_H - PAD).max(1.0) * scale).round() as i32;
            let visible = true;
            let unchanged = matches!(
                self.last_web_bounds,
                Some((ref prev, prev_vis))
                    if prev.x == x
                        && prev.y == y
                        && prev.width == width
                        && prev.height == height
                        && prev_vis == visible
            );
            if !unchanged {
                self.last_web_bounds = Some((
                    WebRect {
                        x,
                        y,
                        width,
                        height,
                    },
                    visible,
                ));
                ctrl.engine.set_bounds(
                    tab_id,
                    WebRect {
                        x,
                        y,
                        width,
                        height,
                    },
                    visible,
                );
            }
        }
        let (_, _, title, muted, playing) = bar_snapshot(ctrl, tab_id);
        let hover = subtle_white(0.14);
        // `occlude` stops GPUI's hit test at the button, so the bar's Drag area underneath
        // doesn't turn the click into a caption drag (HTCAPTION).
        let btn = |id: &'static str, icon: &'static [u8]| {
            div()
                .id(id)
                .occlude()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded_md()
                .cursor_pointer()
                .opacity(0.65)
                .group_hover("pip-bar", |s| s.opacity(1.0))
                .hover(move |s| s.bg(hover).opacity(1.0))
                .child(svg().data(icon).size(px(14.)).text_color(hex_rgba(0xffffff, 0.95)))
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(hex_rgba(FRAME_BG, 1.0))
            .text_color(hex_rgba(0xffffff, 0.95))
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
                    .child(btn("pip-back10", ROTATE_CCW_SVG).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .read(cx)
                                .engine
                                .execute_script(tab_id, &pip_seek_js(-10));
                        },
                    )))
                    .child(btn("pip-play", if playing { PAUSE_SVG } else { PLAY_SVG }).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .read(cx)
                                .engine
                                .execute_script(tab_id, PIP_PLAY_PAUSE_JS);
                        }),
                    ))
                    .child(btn("pip-fwd10", ROTATE_CW_SVG).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .read(cx)
                                .engine
                                .execute_script(tab_id, &pip_seek_js(10));
                        },
                    )))
                    .child(
                        btn("pip-mute", if muted { VOLUME_OFF_SVG } else { VOLUME_ON_SVG })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .update(cx, |c, cx| c.toggle_mute_tab(tab_id, cx));
                            })),
                    )
                    .child(btn("pip-back", CTRL_FULL_SCREEN_SVG).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.pip_back_to_tab(cx));
                        },
                    )))
                    .child(btn("pip-close", CTRL_CLOSE_WINDOW_SVG).on_click(cx.listener(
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

/// Locks the live drag rect to the video aspect (no after-the-fact correction, so no fighting
/// or flicker) and swallows caption double-clicks so the drag bar can't maximize the PiP.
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
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowRect, HTCAPTION, WM_NCDESTROY, WM_NCLBUTTONDBLCLK, WM_SIZING,
    };
    // `Win32_UI_HiDpi` isn't a workspace feature; user32 export since Windows 10 1607.
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDpiForWindow(hwnd: *mut core::ffi::c_void) -> u32;
    }
    unsafe {
        match msg {
            WM_SIZING if lparam.0 != 0 => {
                let ar = f32::from_bits(PIP_ASPECT_BITS.load(Ordering::Relaxed));
                let (mut wr, mut cr) = (RECT::default(), RECT::default());
                if ar > 0.0
                    && GetWindowRect(hwnd, &mut wr).is_ok()
                    && GetClientRect(hwnd, &mut cr).is_ok()
                {
                    let dpi = GetDpiForWindow(hwnd.0);
                    let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
                    // Real non-client frame + GPUI chrome around the video, in physical px.
                    let chrome_w = (wr.right - wr.left) - (cr.right - cr.left)
                        + (PAD * 2.0 * scale).round() as i32;
                    let chrome_h = (wr.bottom - wr.top) - (cr.bottom - cr.top)
                        + ((BAR_H + PAD) * scale).round() as i32;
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
fn pin_bottom_right_topmost(window: &Window, pin: Option<(f32, f32)>) {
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
}
