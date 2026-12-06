//! Detached Picture-in-Picture window.
//!
//! CEF Alloy has no native video PiP (`requestPictureInPicture()` rejects), so the tab's live
//! CEF view is reparented into this always-on-top GPUI window and injected CSS makes its largest
//! playing `<video>` fill the viewport. Closing restores the view and removes the styles.

use std::sync::atomic::{AtomicU64, Ordering};

use arc_core::TabId;
use arc_engine::WebRect;
use gpui::{
    AnyWindowHandle, Bounds, ClickEvent, Context, Entity, InteractiveElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, TitlebarOptions,
    Window, WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowKind,
    WindowOptions, div, point, prelude::*, px, size, svg,
};

use crate::state::{BrowserController, hwnd_from_window};
use crate::theme_util::{
    CLOSE_X_SVG, MAXIMIZE_SVG, PAUSE_SVG, PLAY_SVG, ROTATE_CCW_SVG, ROTATE_CW_SVG, VOLUME_OFF_SVG,
    VOLUME_ON_SVG, hex_rgba, subtle_white,
};

const BAR_H: f32 = 28.0;
/// GPUI margin around the web view so window edges stay resizable (the CEF child HWND eats hit-tests).
const PAD: f32 = 4.0;
const DEFAULT_W: f32 = 480.0;
const DEFAULT_H: f32 = 270.0;
const BOTTOM_RIGHT_MARGIN: f32 = 20.0;

static PIP_OPEN_SEQ: AtomicU64 = AtomicU64::new(0);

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

/// Adjusts a resized outer PiP window `(w, h)` to preserve video aspect ratio `ar`,
/// returning `Some((new_w, new_h))` if the height/width drifted by more than 2 logical pixels.
fn fit_resize_to_aspect(
    cur_w: f32,
    cur_h: f32,
    prev_w: f32,
    prev_h: f32,
    ar: f32,
) -> Option<(f32, f32)> {
    let ar = ar.clamp(0.4, 2.6);
    let dw = (cur_w - prev_w).abs();
    let dh = (cur_h - prev_h).abs();
    if dw < 0.5 && dh < 0.5 {
        return None;
    }
    let (target_w, target_h) = if dh > dw * 1.15 {
        let vid_h = (cur_h - BAR_H - PAD).clamp(120.0, 900.0);
        let vid_w = (vid_h * ar).clamp(180.0, 1400.0);
        ((vid_w + PAD * 2.0).round(), (vid_h + BAR_H + PAD).round())
    } else {
        let vid_w = (cur_w - PAD * 2.0).clamp(180.0, 1400.0);
        let vid_h = (vid_w / ar).clamp(120.0, 900.0);
        ((vid_w + PAD * 2.0).round(), (vid_h + BAR_H + PAD).round())
    };
    if (target_w - cur_w).abs() <= 2.0 && (target_h - cur_h).abs() <= 2.0 {
        None
    } else {
        Some((target_w, target_h))
    }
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
        // Always default to pinning bottom-right when PiP is enabled.
        let initial_display_bounds = self.main_display_bounds;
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
                let display_bounds = initial_display_bounds.or_else(|| {
                    display_id
                        .and_then(|id| cx.displays().into_iter().find(|d| d.id() == id))
                        .or_else(|| cx.primary_display())
                        .map(|d| d.bounds())
                });
                let bounds = display_bounds
                    .map(|d| Bounds {
                        origin: point(
                            d.origin.x + d.size.width - win_size.width - px(BOTTOM_RIGHT_MARGIN),
                            d.origin.y + d.size.height - win_size.height - px(68.),
                        ),
                        size: win_size,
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
                let _ = cx.open_window(options, move |window, cx| {
                    cx.new(|cx| PipWindow::new(ctrl, tab_id, auto, window, cx))
                });
            });
        })
        .detach();
    }

    /// Detaches the floated view back to the main window without removing the PiP window.
    fn detach_pip(&mut self, cx: &mut Context<Self>) -> Option<PipSession> {
        PIP_OPEN_SEQ.fetch_add(1, Ordering::SeqCst);
        let p = self.pip.take()?;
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
        cx.spawn(async move |this, cx| {
            let bounds = cx.update(|cx| {
                handle
                    .update(cx, |_, window, _| {
                        let b = window.bounds();
                        window.remove_window();
                        b
                    })
                    .ok()
            });
            if let Some(b) = bounds {
                let _ = this.update(cx, |c, _| c.pip_last_bounds = Some(b));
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
                        pin_bottom_right_topmost(window, win_w, win_h);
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
    _subscriptions: Vec<Subscription>,
}

impl PipWindow {
    fn new(
        controller: Entity<BrowserController>,
        tab_id: TabId,
        auto: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::popup_frame::apply_app_window_icon(window);
        let (init_w, init_h) = pip_window_size_for_aspect(0, 0);
        pin_bottom_right_topmost(window, init_w, init_h);
        let handle = window.window_handle();
        let hwnd = hwnd_from_window(window);
        controller.update(cx, |c, cx| {
            c.pip = Some(PipSession {
                tab_id,
                window: handle,
                auto,
                aspect_ratio: None,
                pinned_bottom_right: true,
            });
            if let Some(h) = hwnd {
                c.engine.reparent_view(tab_id, h);
            }
            c.engine.execute_script(tab_id, PIP_ENTER_JS);
            cx.notify();
        });

        // Tab closed, hibernated or navigated to an internal page: the view is gone, so close.
        let obs = cx.observe(&controller, move |_, ctrl, cx| {
            let gone = {
                let c = ctrl.read(cx);
                c.is_pip_tab(tab_id) && !c.engine.has_view(tab_id)
            };
            if gone {
                ctrl.update(cx, |c, cx| c.close_pip(cx));
            } else {
                cx.notify();
            }
        });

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
                return;
            }
            let ar = this
                .controller
                .read(cx)
                .pip
                .as_ref()
                .filter(|p| p.tab_id == tab_id)
                .and_then(|p| p.aspect_ratio);
            if let Some(ar) = ar
                && let Some((new_w, new_h)) = fit_resize_to_aspect(cur_w, cur_h, prev_w, prev_h, ar)
            {
                window.resize(size(px(new_w), px(new_h)));
            }
        });

        let ctrl_for_close = controller.clone();
        window.on_window_should_close(cx, move |window, cx| {
            let b = window.bounds();
            ctrl_for_close.update(cx, |c, cx| {
                c.pip_last_bounds = Some(b);
                if c.is_pip_tab(tab_id) {
                    c.detach_pip(cx);
                }
            });
            true
        });

        Self {
            controller,
            tab_id,
            last_bounds: window.bounds(),
            last_web_bounds: None,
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
        let (title, muted, playing) = ctrl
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
        let hover = subtle_white(0.14);
        let btn = |id: &'static str, icon: &'static [u8]| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded_md()
                .cursor_pointer()
                .opacity(0.6)
                .group_hover("pip-bar", |s| s.opacity(1.0))
                .hover(move |s| s.bg(hover))
                .child(svg().data(icon).size(px(14.)).text_color(hex_rgba(0xffffff, 0.95)))
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(hex_rgba(0x000000, 1.0))
            .text_color(hex_rgba(0xffffff, 0.95))
            .child(
                div()
                    .group("pip-bar")
                    .h(px(BAR_H))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .px(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .pl(px(2.))
                            .text_xs()
                            .text_color(hex_rgba(0xffffff, 0.55))
                            .window_control_area(WindowControlArea::Drag)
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
                    .child(btn("pip-back", MAXIMIZE_SVG).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.pip_back_to_tab(cx));
                        },
                    )))
                    .child(btn("pip-close", CLOSE_X_SVG).on_click(cx.listener(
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
fn pin_bottom_right_topmost(window: &Window, logical_w: f32, logical_h: f32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    if let Some(arc_engine::ParentWindowHandle::Win32(raw)) = hwnd_from_window(window)
        && raw != 0
    {
        let hwnd = HWND(raw as *mut core::ffi::c_void);
        let scale = window.scale_factor();
        let w_px = (logical_w * scale).round().max(1.0) as i32;
        let h_px = (logical_h * scale).round().max(1.0) as i32;
        let margin_px = (BOTTOM_RIGHT_MARGIN * scale).round() as i32;
        unsafe {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut info).as_bool() {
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
fn pin_bottom_right_topmost(window: &Window, logical_w: f32, logical_h: f32) {
    window.resize(size(px(logical_w), px(logical_h)));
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
    fn fit_resize_preserves_aspect_ratio() {
        let ar = 16.0 / 9.0;
        let resized = fit_resize_to_aspect(648.0, 302.0, 488.0, 302.0, ar).expect("should adjust height");
        let vid_ar = (resized.0 - PAD * 2.0) / (resized.1 - BAR_H - PAD);
        assert!((vid_ar - ar).abs() < 0.02);
        // Already matching within 2px returns None (no feedback loop)
        assert!(fit_resize_to_aspect(resized.0, resized.1, 488.0, 302.0, ar).is_none());
    }
}
