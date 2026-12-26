//! Shared color conversion and compact UI styling helpers for `arona_ui`.

use crate::motion::Tactile as _;
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Duration;

use arona_core::SpaceTheme;
use arona_core::appearance::{Rgba8, Tokens, mix, resolve};
use arona_core::url_util::display_host;
use arona_motion::ColorRgba;
use chrono::{DateTime, Local, Utc};
use gpui::{
    AnimationExt, AnyElement, AnyView, AnyWindowHandle, App, Bounds, BoxShadow, Context, DisplayId, Div,
    ElementId, FontWeight, Image, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    Pixels, Render, Rgba, SharedString, Stateful, Styled, Task, TextRun, WeakEntity, Window,
    WindowBounds, WindowKind, WindowOptions, div, img,
    point, prelude::*, px, rems, rgba, size,
};

use crate::color_picker::ColorTarget;

thread_local! {
    /// Resolved appearance; `BrowserWindow` sets it before layout and render, and every window
    /// (popups included) reads it.
    static TOKENS: RefCell<Tokens> = RefCell::new({
        let d = arona_core::BrowserData::default_workspace();
        resolve(&d, d.active_space_id)
    });
}

/// Reads the current appearance tokens.
pub fn tok<R>(f: impl FnOnce(&Tokens) -> R) -> R {
    TOKENS.with_borrow(f)
}

pub fn set_tokens(t: Tokens) {
    let glide = arona_motion::scale_duration_ms(
        arona_motion::timing::WHEEL_GLIDE.as_millis() as u64,
        t.duration_scale,
        t.reduced_motion,
    );
    gpui::set_wheel_glide(glide.as_secs_f32() * 1000.0);
    TOKENS.set(t);
}

/// Text scale (`rem_px / 16`). Fixed heights that hold text grow with it, so large text never clips.
pub fn ts() -> f32 {
    tok(|t| t.rem_px / 16.0)
}

/// `px(v)` grown with the text scale.
pub fn spx(v: f32) -> Pixels {
    px(v * ts())
}

/// GPUI tween for a motion token: duration and easing come from `arona_motion`, scaled by the active
/// `duration_scale` / `reduced_motion` tokens (never zero-length, so GPUI never sees an empty interval).
pub fn tween(t: arona_motion::Tween) -> gpui::Animation {
    tween_ms(t, t.base_ms())
}

/// [`tween`] with a computed base duration (staggered rows); same easing and scaling.
pub fn tween_ms(t: arona_motion::Tween, base_ms: u64) -> gpui::Animation {
    let (scale, reduced) = tok(|k| (k.duration_scale, k.reduced_motion));
    let ease = t.ease();
    let a = gpui::Animation::new(t.duration_from(base_ms, scale, reduced).max(Duration::from_millis(1)))
        .with_easing(move |d| ease.apply(d));
    // Loops (the spinner) never settle: cap them at 30 fps so they don't redraw the window every vsync.
    if t.is_loop() { a.repeat_synced().with_max_fps(30.) } else { a }
}

/// Fill of a hold-to-confirm button: linear and never rescaled, so it always shows the real time left.
pub fn hold_fill() -> gpui::Animation {
    gpui::Animation::new(arona_motion::timing::HOLD_CONFIRM)
}

/// Spring for a motion token, rescaled by the active motion tokens (critically damped when reduced).
pub fn spring(s: arona_motion::SpringToken) -> gpui::SpringConfig {
    let (scale, reduced) = tok(|k| (k.duration_scale, k.reduced_motion));
    let c = s.config(scale, reduced);
    gpui::SpringConfig::new(c.stiffness, c.damping, c.mass)
}

/// Spring towards `target`; with motion off it is there at once.
pub fn spring_to<T: gpui::SpringTarget>(s: arona_motion::SpringToken, target: T) -> gpui::SpringAnimation<T> {
    let off = tok(|k| k.reduced_motion || k.duration_scale <= 0.01);
    gpui::SpringAnimation::new(spring(s)).to(target).playback(if off {
        gpui::SpringPlayback::Completed
    } else {
        gpui::SpringPlayback::Running
    })
}

/// Rem size and font family from the tokens; apply to the root element of every window.
pub fn root_type<E: Styled>(el: E, window: &mut Window) -> E {
    window.set_rem_size(px(tok(|t| t.rem_px)));
    let el = match crate::motion::leaving_opacity(window) {
        Some(o) => el.opacity(o),
        None => el,
    };
    match tok(|t| t.font_family.clone()) {
        Some(f) => el.font_family(f),
        None => el,
    }
}

fn over(c: Rgba8) -> u32 {
    (c.rgb << 8) | u32::from(c.alpha)
}

/// Orbit glass overlays as `0xRRGGBBAA`: white on dark surfaces, black on light ones.
pub fn glass_fill() -> u32 { tok(|t| over(t.glass)) }
pub fn glass_hover() -> u32 { tok(|t| over(t.glass_hover)) }
pub fn glass_active() -> u32 { tok(|t| over(t.glass_active)) }
pub fn glass_stroke() -> u32 { tok(|t| over(t.stroke)) }
pub fn glass_highlight() -> u32 { tok(|t| over(t.highlight)) }
pub fn glass_shadow() -> u32 { tok(|t| over(t.shadow)) }

/// `dark` (a light grey for dark surfaces) as is, or the token text colour on light surfaces.
pub fn ink(dark: u32, muted: bool) -> u32 {
    tok(|t| if !t.light { dark } else if muted { t.text_muted } else { t.text })
}

/// 1px inset top rim light applied to every Orbit glass surface.
pub fn orbit_edge_highlight() -> BoxShadow {
    BoxShadow::new(px(0.), px(1.), gpui::rgb_to_hsla(rgba(glass_highlight()))).inset()
}

/// Raised glass shadow stack (top rim light + soft 6px contact shadow) for active tabs, URL pill, and favorite tiles.
pub fn orbit_raised_shadows() -> Vec<BoxShadow> {
    vec![
        orbit_edge_highlight(),
        BoxShadow::new(px(0.), px(2.), gpui::rgb_to_hsla(rgba(glass_shadow()))).blur_radius(px(6.)),
    ]
}

/// Applies Orbit's raised glass treatment (translucent white fill, 1px hairline stroke, lit top rim, soft drop shadow).
pub fn orbit_glass<E: Styled>(el: E) -> E {
    el.bg(rgba(glass_fill()))
        .border_1()
        .border_color(rgba(glass_stroke()))
        .shadow(orbit_raised_shadows())
}

/// Applies Orbit's floating glass surface over page content (Command Bar, Site Info, Tab Switcher).
/// Flat: lit top rim only, no drop shadow.
pub fn orbit_floating_glass<E: Styled>(el: E, base_rgb: u32) -> E {
    el.bg(hex_rgba(base_rgb, 0.94))
        .border_1()
        .border_color(rgba(glass_stroke()))
        .shadow(vec![orbit_edge_highlight()])
}

/// Applies Orbit's solid menu surface (context menus). Flat: lit top rim only, no drop shadow.
pub fn orbit_menu_surface<E: Styled>(el: E, base_rgb: u32) -> E {
    el.bg(hex_rgba(base_rgb, 0.98))
        .border_1()
        .border_color(rgba(glass_stroke()))
        .shadow(vec![orbit_edge_highlight()])
}

/// Converts `arona_motion::ColorRgba` (`0.0..=1.0`) to `Rgba`.
pub fn to_gpui_rgba(c: ColorRgba) -> Rgba {
    Rgba::new(
        c.r.clamp(0.0, 1.0),
        c.g.clamp(0.0, 1.0),
        c.b.clamp(0.0, 1.0),
        c.a.clamp(0.0, 1.0),
    )
}

/// Converts a `0xRRGGBB` hex color and alpha (`0..=1`) to `gpui::Rgba`.
pub fn hex_rgba(rgb: u32, alpha: f32) -> Rgba {
    to_gpui_rgba(ColorRgba::from_hex(rgb).with_alpha(alpha))
}

/// Lightens an `0xRRGGBB` color by adding `delta` to each RGB channel.
pub fn lighten_rgb(rgb: u32, delta: u8) -> u32 {
    let r = ((rgb >> 16) as u8).saturating_add(delta) as u32;
    let g = ((rgb >> 8) as u8).saturating_add(delta) as u32;
    let b = (rgb as u8).saturating_add(delta) as u32;
    (r << 16) | (g << 8) | b
}

/// Outer transparent margin around the tooltip pill (room for its shadow).
const TOOLTIP_OUTER_PAD: f32 = 6.;
const TOOLTIP_PAD_X: f32 = 10.;
const TOOLTIP_PAD_Y: f32 = 5.;

thread_local! {
    /// The single tooltip popup window currently open (at most one at a time).
    static OPEN_TOOLTIP_POPUP: Cell<Option<AnyWindowHandle>> = const { Cell::new(None) };
}

/// The tooltip pill, rendered in its own `WindowKind::PopUp` window so it stays above CEF page HWNDs.
struct TooltipPill {
    text: SharedString,
    bg_rgb: u32,
    text_rgb: u32,
}

impl Render for TooltipPill {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        root_type(div(), window).size_full().p(px(TOOLTIP_OUTER_PAD)).child(crate::motion::arrive(
            div()
                .size_full()
                .flex()
                .flex_col()
                .justify_center()
                .px(px(TOOLTIP_PAD_X))
                .py(px(TOOLTIP_PAD_Y))
                .rounded(px(8.))
                .text_xs()
                .whitespace_nowrap()
                .shadow(orbit_raised_shadows())
                .bg(hex_rgba(self.bg_rgb, 0.96))
                .border_1()
                .border_color(rgba(glass_stroke()))
                .text_color(hex_rgba(self.text_rgb, 0.98))
                .children(
                    self.text
                        .split('\n')
                        .map(|line| SharedString::from(line.to_owned())),
                ),
            "tooltip",
            arona_motion::Tween::Fade,
            0.,
        ))
    }
}

/// In-window tooltip placeholder: draws nothing and owns the popup window, which closes
/// when GPUI drops this view (hover ended) or the main window loses hover/activation.
struct TooltipView {
    popup: Option<AnyWindowHandle>,
    _watch: Task<()>,
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Tooltips never have the keyboard, so nothing needs refocusing.
fn fade_tooltip(handle: AnyWindowHandle, cx: &mut App) {
    let _ = handle.update(cx, |_, window, cx| crate::motion::leave(window, cx, true, |_, _| ()));
}

fn close_tooltip_popup(handle: AnyWindowHandle, cx: &mut App) {
    if OPEN_TOOLTIP_POPUP.get() == Some(handle) {
        OPEN_TOOLTIP_POPUP.set(None);
    }
    fade_tooltip(handle, cx);
}

/// Screen-space bounds just below-right of the cursor, sized to the text and clamped to the display.
/// Each `'\n'`-separated line is drawn as its own row.
fn tooltip_popup_bounds(
    text: &SharedString,
    window: &Window,
    cx: &App,
) -> (Bounds<Pixels>, Option<DisplayId>) {
    let font_size = rems(0.75).to_pixels(window.rem_size());
    let style = window.text_style();
    let mut text_w = px(0.);
    let mut line_count = 0usize;
    for line in text.split('\n') {
        line_count += 1;
        let run = TextRun {
            len: line.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
            letter_spacing: None,
        };
        let w = window
            .text_system()
            .shape_line(SharedString::from(line.to_owned()), font_size, &[run])
            .width();
        text_w = text_w.max(w);
    }
    let chrome = |pad: f32| px(2. * (pad + 1. + TOOLTIP_OUTER_PAD));
    let extra_lines = line_count.saturating_sub(1) as f32;
    let popup_size = size(
        (text_w + chrome(TOOLTIP_PAD_X) + px(2.)).ceil(),
        (font_size * (1.7 + 1.62 * extra_lines) + chrome(TOOLTIP_PAD_Y)).ceil(),
    );

    let win = window.bounds();
    let mouse = window.mouse_position();
    let mut origin = point(
        win.origin.x + mouse.x + px(10. - TOOLTIP_OUTER_PAD),
        win.origin.y + mouse.y + px(18. - TOOLTIP_OUTER_PAD),
    );
    let display = window.display(cx);
    if let Some(d) = display.as_ref().map(|d| d.bounds()) {
        let max_x = (d.origin.x + d.size.width - popup_size.width).max(d.origin.x);
        let max_y = (d.origin.y + d.size.height - popup_size.height).max(d.origin.y);
        origin.x = origin.x.clamp(d.origin.x, max_x);
        origin.y = origin.y.clamp(d.origin.y, max_y);
    }
    (
        Bounds {
            origin,
            size: popup_size,
        },
        display.map(|d| d.id()),
    )
}

/// Returns the refresh rate (Hz, clamped `30.0..=360.0`) of the monitor hosting `window`.
pub fn window_refresh_hz(window: &Window, cx: &App) -> f32 {
    // Cached ~5s per window: this does 3 Win32 calls and runs on every animation start.
    thread_local! {
        static CACHE: std::cell::Cell<Option<(gpui::WindowId, std::time::Instant, f32)>> =
            const { std::cell::Cell::new(None) };
    }
    let id = window.window_handle().window_id();
    if let Some((cid, at, hz)) = CACHE.with(|c| c.get())
        && cid == id
        && at.elapsed() < std::time::Duration::from_secs(5)
    {
        return hz;
    }
    let hz = window_refresh_hz_uncached(window, cx);
    CACHE.with(|c| c.set(Some((id, std::time::Instant::now(), hz))));
    hz
}

fn window_refresh_hz_uncached(window: &Window, cx: &App) -> f32 {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Gdi::{
            DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW,
            MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
        };
        if let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(window)
            && let raw_window_handle::RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
            unsafe {
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if !mon.0.is_null() {
                    let mut info = MONITORINFOEXW::default();
                    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
                    if GetMonitorInfoW(mon, (&mut info as *mut MONITORINFOEXW).cast()).as_bool() {
                        let mut dm = DEVMODEW {
                            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                            ..Default::default()
                        };
                        if EnumDisplaySettingsW(
                            windows::core::PCWSTR(info.szDevice.as_ptr()),
                            ENUM_CURRENT_SETTINGS,
                            &mut dm,
                        )
                        .as_bool()
                            && dm.dmDisplayFrequency > 1
                        {
                            return (dm.dmDisplayFrequency as f32).clamp(30.0, 360.0);
                        }
                    }
                }
            }
        }
    }
    window
        .display(cx)
        .and_then(|d| d.refresh_interval())
        .map(|d| (1.0 / d.as_secs_f32()).clamp(30.0, 360.0))
        .unwrap_or(60.0)
}

fn open_tooltip_popup(
    view: WeakEntity<TooltipView>,
    pill: TooltipPill,
    bounds: Bounds<Pixels>,
    display_id: Option<DisplayId>,
    cx: &mut App,
) {
    // Hover already ended before the deferred open ran: open nothing.
    if view.upgrade().is_none() {
        return;
    }
    if let Some(old) = OPEN_TOOLTIP_POPUP.take() {
        fade_tooltip(old, cx);
    }
    let mut options = popup_window_options(bounds, display_id);
    options.focus = false;
    let task = cx.open_window(options, move |window, cx| {
        crate::popup_frame::strip_popup_window_frame(window);
        crate::popup_frame::make_popup_passive(window);
        cx.new(|_| pill)
    });
    crate::popup_frame::when_open(task, cx, move |handle, cx| {
        let Some(handle) = handle else {
            return;
        };
        let handle: AnyWindowHandle = handle.into();
        // Hover ended while the window was opening: close it again.
        let Some(view) = view.upgrade() else {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            return;
        };
        if let Some(old) = OPEN_TOOLTIP_POPUP.take() {
            fade_tooltip(old, cx);
        }
        OPEN_TOOLTIP_POPUP.set(Some(handle));
        view.update(cx, |v, _| v.popup = Some(handle));
    });
}

/// Builds a GPUI hover tooltip view factory styled with the active theme.
///
/// The visible pill is drawn in a separate non-activating popup window (CEF page HWNDs
/// would otherwise cover it); the returned in-window view is empty.
pub fn text_tooltip(
    text: impl Into<SharedString>,
    bg_rgb: u32,
    text_rgb: u32,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    text_tooltip_gated(text, |_| true, bg_rgb, text_rgb)
}

/// Like [`text_tooltip`], but opens no popup when `show` returns false at hover time
/// (e.g. a row tooltip while the cursor is on one of the row's own buttons).
pub fn text_tooltip_gated(
    text: impl Into<SharedString>,
    show: impl Fn(&App) -> bool + 'static,
    bg_rgb: u32,
    text_rgb: u32,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| {
            cx.on_release(|this: &mut TooltipView, cx| {
                if let Some(handle) = this.popup.take() {
                    cx.defer(move |cx| close_tooltip_popup(handle, cx));
                }
            })
            .detach();
            // The main window gets no mouse-move once the cursor enters a CEF child HWND,
            // so GPUI may keep the tooltip alive; drop the popup when hover/activation is lost.
            let watch = cx.spawn_in(&*window, async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    let keep = this
                        .update_in(cx, |view, window, cx| {
                            if window.is_window_hovered() && window.is_window_active() {
                                return true;
                            }
                            if let Some(handle) = view.popup.take() {
                                close_tooltip_popup(handle, cx);
                            }
                            false
                        })
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                }
            });
            TooltipView {
                popup: None,
                _watch: watch,
            }
        });
        if window.is_window_active() && show(cx) {
            let (bounds, display_id) = tooltip_popup_bounds(&text, window, cx);
            let pill = TooltipPill {
                text: text.clone(),
                bg_rgb,
                text_rgb,
            };
            let weak = view.downgrade();
            cx.defer(move |cx| open_tooltip_popup(weak, pill, bounds, display_id, cx));
        }
        view.into()
    }
}

/// Declares [`Icon`]: each entry is the inner markup of a 24x24, `stroke-width="1.5"`, round-cap
/// SVG, tinted via `.text_color(...)`. Fill (`fill="#000"`) only where the meaning needs it.
macro_rules! icons {
    ($($name:ident: $body:literal,)*) => {
        /// The single UI icon registry; render with [`ctrl_svg`] / [`svg_icon_btn`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon { $($name),* }
        impl Icon {
            pub const fn svg(self) -> &'static [u8] {
                match self {
                    $(Self::$name => concat!(
                        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"##,
                        $body,
                        "</svg>"
                    ).as_bytes(),)*
                }
            }
        }
    };
}

// Media/volume/rotate shapes adapted from Lucide (ISC licence, lucide.dev).
icons! {
    Back: r#"<path d="M20 12H4 M10 6l-6 6 6 6"/>"#,
    Forward: r#"<path d="M4 12h16 M14 6l6 6-6 6"/>"#,
    Reload: r#"<path d="M20 12a8 8 0 1 1-2.34-5.66 M20 4v4.5h-4.5"/>"#,
    Plus: r#"<path d="M12 5v14 M5 12h14"/>"#,
    Minus: r#"<path d="M6 12h12"/>"#,
    Close: r#"<path d="M7 7l10 10 M17 7 7 17"/>"#,
    CloseWindow: r#"<path d="M6 6l12 12 M18 6 6 18"/>"#,
    Check: r#"<path d="M5 12l5 5L20 7"/>"#,
    ChevronUp: r#"<path d="M6 15l6-6 6 6"/>"#,
    ChevronDown: r#"<path d="M6 9l6 6 6-6"/>"#,
    ChevronRight: r#"<path d="M9 6l6 6-6 6"/>"#,
    External: r#"<path d="M14 4h6v6 M20 4l-9 9 M18 14v4a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4"/>"#,
    Swap: r#"<path d="M4 8h16 M16 4l4 4-4 4 M20 16H4 M8 12l-4 4 4 4"/>"#,
    Bookmark: r#"<path d="M7 4h10v16l-5-4-5 4z"/>"#,
    Star: r#"<path d="M12 3l2.8 5.7 6.2.9-4.5 4.4 1.1 6.2L12 17.3l-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z"/>"#,
    Pin: r#"<path d="M12 16v5M9 3h6l-1 6 3 3H7l3-3z"/>"#,
    Search: r#"<path d="M5 11a6 6 0 1 0 12 0a6 6 0 1 0 -12 0 M20 20l-4.5-4.5"/>"#,
    Lock: r#"<path d="M7 11h10a2 2 0 0 1 2 2v5a2 2 0 0 1 -2 2h-10a2 2 0 0 1 -2 -2v-5a2 2 0 0 1 2 -2z M8 11V8a4 4 0 0 1 8 0v3"/>"#,
    Key: r#"<circle cx="8" cy="15" r="4"/><path d="M11 12l8-8 M16 7l2 2 M14 9l2 2"/>"#,
    Shield: r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/>"#,
    ShieldOff: r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z M2 2l20 20"/>"#,
    Ban: r#"<circle cx="12" cy="12" r="9"/><path d="M5.6 5.6l12.8 12.8"/>"#,
    Alert: r#"<path d="M12 4l9 16H3z"/><path d="M12 10v4M12 17h.01"/>"#,
    Eye: r#"<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>"#,
    Download: r#"<path d="M12 4v11 M7 10l5 5 5-5 M5 20h14"/>"#,
    Settings: r#"<path d="M4 7h10 M18 7h2 M4 17h2 M10 17h10 M14 7a2 2 0 1 0 4 0a2 2 0 1 0 -4 0 M6 17a2 2 0 1 0 4 0a2 2 0 1 0 -4 0"/>"#,
    Extensions: r#"<path d="M5.5 4h4a1.5 1.5 0 0 1 1.5 1.5v4a1.5 1.5 0 0 1 -1.5 1.5h-4a1.5 1.5 0 0 1 -1.5 -1.5v-4a1.5 1.5 0 0 1 1.5 -1.5z M14.5 4h4a1.5 1.5 0 0 1 1.5 1.5v4a1.5 1.5 0 0 1 -1.5 1.5h-4a1.5 1.5 0 0 1 -1.5 -1.5v-4a1.5 1.5 0 0 1 1.5 -1.5z M5.5 13h4a1.5 1.5 0 0 1 1.5 1.5v4a1.5 1.5 0 0 1 -1.5 1.5h-4a1.5 1.5 0 0 1 -1.5 -1.5v-4a1.5 1.5 0 0 1 1.5 -1.5z M13 16.5a3.5 3.5 0 1 0 7 0a3.5 3.5 0 1 0 -7 0"/>"#,
    More: r#"<path d="M11 5a1 1 0 1 0 2 0a1 1 0 1 0 -2 0 M11 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0 M11 19a1 1 0 1 0 2 0a1 1 0 1 0 -2 0"/>"#,
    FullScreen: r#"<path d="M4 9V4h5 M15 4h5v5 M20 15v5h-5 M9 20H4v-5"/>"#,
    Reader: r#"<path d="M5 6h14 M5 10h14 M5 14h14 M5 18h9"/>"#,
    Sidebar: r#"<path d="M6 5h12a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2z M10 5v14"/>"#,
    Copy: r#"<path d="M10 4h8a2 2 0 0 1 2 2v8a2 2 0 0 1 -2 2h-8a2 2 0 0 1 -2 -2v-8a2 2 0 0 1 2 -2z M16 20H6a2 2 0 0 1-2-2V8"/>"#,
    Link: r#"<path d="M10 14a4 4 0 0 0 5.66 0l3-3a4 4 0 0 0-5.66-5.66l-1 1 M14 10a4 4 0 0 0-5.66 0l-3 3a4 4 0 0 0 5.66 5.66l1-1"/>"#,
    Clipboard: r#"<rect x="8" y="2" width="8" height="4" rx="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/>"#,
    Scissors: r#"<circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M20 4L8.1 15.9 M14.5 14.5L20 20 M8.1 8.1L12 12"/>"#,
    Pencil: r#"<path d="M4 20l1-5L16 4l4 4L9 19z M14 6l4 4"/>"#,
    Code: r#"<path d="M8 7l-5 5 5 5 M16 7l5 5-5 5"/>"#,
    Camera: r#"<path d="M4 8a2 2 0 0 1 2-2h2l1.5-2h5L16 6h2a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z"/><circle cx="12" cy="12.5" r="3.5"/>"#,
    Maximize: r#"<path d="M7.5 6h9a1.5 1.5 0 0 1 1.5 1.5v9a1.5 1.5 0 0 1 -1.5 1.5h-9a1.5 1.5 0 0 1 -1.5 -1.5v-9a1.5 1.5 0 0 1 1.5 -1.5z"/>"#,
    Restore: r#"<path d="M6.5 9h7a1.5 1.5 0 0 1 1.5 1.5v7a1.5 1.5 0 0 1 -1.5 1.5h-7a1.5 1.5 0 0 1 -1.5 -1.5v-7a1.5 1.5 0 0 1 1.5 -1.5z M9 9V6.5A1.5 1.5 0 0 1 10.5 5h7A1.5 1.5 0 0 1 19 6.5v7a1.5 1.5 0 0 1-1.5 1.5H15"/>"#,
    AppWindow: r#"<path d="M6 5h12a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2z M4 9h16"/>"#,
    Split: r#"<path d="M6 5h12a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2z M12 5v14"/>"#,
    Pip: r#"<path d="M5 5h14a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2z M13 12h4a1 1 0 0 1 1 1v2a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1v-2a1 1 0 0 1 1 -1z"/>"#,
    Contrast: r##"<circle cx="12" cy="12" r="8"/><path fill="#000" d="M12 4a8 8 0 0 1 0 16z"/>"##,
    Cloud: r#"<path d="M7 19a5 5 0 0 1-.5-9.98A7 7 0 0 1 20 11a4 4 0 0 1-1 8z"/>"#,
    User: r#"<circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0 1 16 0"/>"#,
    Keyboard: r#"<rect x="2" y="6" width="20" height="12" rx="2"/><path d="M6 10h.01 M10 10h.01 M14 10h.01 M18 10h.01 M7 14h10"/>"#,
    Rss: r#"<path d="M5 11a8 8 0 0 1 8 8 M5 5a14 14 0 0 1 14 14"/><circle cx="6" cy="18" r="1"/>"#,
    Folder: r#"<path d="M3 6.5A2 2 0 0 1 5 4.5h4.4l2 2.5h7.6a2 2 0 0 1 2 2v8.5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#,
    File: r#"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>"#,
    Package: r#"<path d="M12 3l8 4.5v9L12 21l-8-4.5v-9z M4 7.5l8 4.5 8-4.5 M12 12v9"/>"#,
    Image: r#"<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="9" cy="10" r="2"/><path d="M21 16l-5-5L5 20"/>"#,
    Film: r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M7 4v16 M17 4v16 M3 9h4 M3 15h4 M17 9h4 M17 15h4"/>"#,
    Music: r#"<path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/>"#,
    Server: r#"<rect x="4" y="4" width="16" height="7" rx="2"/><rect x="4" y="13" width="16" height="7" rx="2"/><path d="M8 7.5h.01M8 16.5h.01"/>"#,
    Globe: r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/>"#,
    Library: r#"<path d="M5 4h4v16H5zM13 4l4 1-3 15-4-1z"/>"#,
    Activity: r#"<path d="M22 12h-4l-3 9L9 3l-3 9H2"/>"#,
    Spinner: r#"<path stroke-width="3" d="M12 3a9 9 0 1 1-6.36 2.64"/>"#,
    VolumeOn: r#"<path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z M16 9a5 5 0 0 1 0 6 M19.364 18.364a9 9 0 0 0 0-12.728"/>"#,
    VolumeOff: r#"<path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z M22 9l-6 6 M16 9l6 6"/>"#,
    Play: r##"<path fill="#000" d="M6 3l14 9-14 9z"/>"##,
    Pause: r##"<rect fill="#000" x="14" y="4" width="4" height="16" rx="1"/><rect fill="#000" x="6" y="4" width="4" height="16" rx="1"/>"##,
    SkipBack: r##"<path fill="#000" d="M19 20L9 12l10-8z"/><path d="M5 19V5"/>"##,
    SkipForward: r##"<path fill="#000" d="M5 4l10 8-10 8z"/><path d="M19 5v14"/>"##,
    RotateCcw: r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8 M3 3v5h5"/>"#,
    RotateCw: r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8 M21 3v5h-5"/>"#,
    Zap: r#"<path d="M13 2L3 14h9l-1 8 10-12h-9l1-8z"/>"#,
}

/// True when `text` looks like an SVG document (sniffing an image payload, not authoring one).
pub fn looks_like_svg(text: &str) -> bool {
    text.contains("<svg") || text.contains("<?xml")
}

/// Space icon picker presets: user content stored in `Space::icon`, not UI chrome (lint-allowlisted).
pub const SPACE_ICON_CHOICES: [&str; 8] = ["✦", "⌘", "⚡", "🌿", "🔥", "★", "◈", "🎧"];

/// Accepts either `gpui::Rgba` or `gpui::Hsla` without pulling in `palette` directly.
pub trait IntoHsla {
    fn into_hsla(self) -> gpui::Hsla;
}

impl IntoHsla for gpui::Hsla {
    fn into_hsla(self) -> gpui::Hsla {
        self
    }
}

impl IntoHsla for Rgba {
    fn into_hsla(self) -> gpui::Hsla {
        gpui::rgb_to_hsla(self)
    }
}

/// Renders a monochrome [`Icon`] tinted with `color` (an svg never inherits its parent's color).
pub fn ctrl_svg(icon: Icon, size: f32, color: impl IntoHsla) -> gpui::Svg {
    gpui::svg()
        .data(icon.svg())
        .size(px(size))
        .flex_none()
        .text_color(color.into_hsla())
}

/// Returns a subtle pill/icon button container embedding a control SVG, ready for `.on_click(...)`.
pub fn svg_icon_btn(
    id: impl Into<ElementId>,
    icon: Icon,
    size: f32,
    color: impl IntoHsla,
    hover_bg: Rgba,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(28.))
        .h(px(26.))
        .rounded_md()
        .hover(move |s| s.bg(hover_bg))
        .tactile()
        .child(ctrl_svg(icon, size, color).id("icon").eased())
}

/// Preserves pure `#000000` Obsidian Black on internal pages; otherwise returns `fallback`.
pub const fn obsidian_or(theme_bg: u32, fallback: u32) -> u32 {
    if theme_bg == 0x000000 { 0x000000 } else { fallback }
}

/// Returns a subtle pill button around a text label or [`ctrl_svg`] icon, ready for `.on_click(...)`.
pub fn icon_btn(id: impl Into<ElementId>, label: impl IntoElement, hover_bg: Rgba) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .px_2()
        .h(spx(26.))
        .rounded_md()
        .text_xs()
        .hover(move |s| s.bg(hover_bg))
        .tactile()
        .child(label)
}

/// Standard translucent divider line.
pub fn hairline(border_rgb: u32) -> Div {
    div().h(px(1.)).w_full().bg(hex_rgba(border_rgb, 0.55))
}

/// Semi-transparent dark card surface used in Drawers and Command Bar.
pub fn card_surface(surface_rgb: u32, border_rgb: u32) -> Div {
    div()
        .rounded_lg()
        .bg(hex_rgba(surface_rgb, 0.85))
        .border_1()
        .border_color(hex_rgba(border_rgb, 0.7))
}

/// Returns the RGB color field of `theme` corresponding to the selected color-picker `target`.
pub fn theme_color_for_target(theme: &SpaceTheme, target: ColorTarget) -> u32 {
    match target {
        ColorTarget::Sidebar => theme.sidebar_bg,
        ColorTarget::Frame => theme.frame_bg,
        ColorTarget::Surface => theme.surface_bg,
        ColorTarget::Accent => theme.accent,
        ColorTarget::Backdrop => theme
            .overrides
            .tile_bg
            .unwrap_or_else(|| arona_core::appearance::default_tile_bg(theme.sidebar_bg, theme.surface_bg)),
    }
}

/// Overlay for hover states: white on dark surfaces, black on light ones.
pub fn subtle_white(alpha: f32) -> Rgba {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    rgba(tok(|t| t.glass.rgb) << 8 | a)
}

/// Linear-inspired neutral greys (Settings, Downloads, Easels, Site Info): these dark values,
/// or shades of the surface when the tokens are light.
fn linear(dark: u32, shade: f32) -> u32 {
    tok(|t| if t.light { mix(t.surface, 0, shade) } else { dark })
}
pub fn linear_canvas() -> u32 { linear(0x0E0F12, 0.06) }
pub fn linear_rail() -> u32 { linear(0x111216, 0.04) }
pub fn linear_card() -> u32 { linear(0x15171C, 0.0) }
pub fn linear_ctrl() -> u32 { linear(0x1C1E26, 0.09) }

/// Scaled surface alphas `(tile, canvas, rail, card)` for elements composited over `browser-root`
/// (which already paints `frame_bg` at `chrome_alpha`). Avoids double-alpha opacity stacking while
/// keeping `Opaque` / `Solid` (`>= 0.99`) fully opaque.
pub fn surface_alphas() -> (f32, f32, f32, f32) {
    let sa = tok(|t| t.surface_alpha);
    if sa >= 0.99 {
        (1.0, 1.0, 1.0, 1.0)
    } else {
        (
            (sa * 0.52).clamp(0.10, 0.65),
            (sa * 0.25).clamp(0.04, 0.35),
            (sa * 0.38).clamp(0.08, 0.45),
            (sa * 0.55).clamp(0.14, 0.68),
        )
    }
}

pub fn pill_btn(
    id: impl Into<ElementId>,
    label: &str,
    selected: bool,
    height: f32,
    pad_x: f32,
    theme: &SpaceTheme,
) -> Stateful<Div> {
    let hover_bg = subtle_white(0.09);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(spx(height))
        .px(px(pad_x))
        .rounded_md()
        .text_xs()
        .when(selected, |d| {
            d.bg(hex_rgba(theme.accent, 0.18))
                .border_1()
                .border_color(hex_rgba(theme.accent, 0.55))
                .text_color(hex_rgba(ink(0xF5F6FA, false), 1.0))
        })
        .when(!selected, |d| {
            d.bg(hex_rgba(linear_ctrl(), 0.9))
                .border_1()
                .border_color(subtle_white(0.08))
                .text_color(hex_rgba(ink(0xC8CDD8, true), 0.92))
                .hover(move |s| s.bg(hover_bg))
        })
        .tactile()
        .child(label.to_owned())
}

/// Sliding on/off switch, ready for `.on_click(...)`. The knob's place shows the state without colour.
pub fn switch(id: impl Into<ElementId>, on: bool, theme: &SpaceTheme) -> Stateful<Div> {
    let accent = theme.accent;
    let knob_on = if arona_core::appearance::contrast(0xFFFFFF, accent) >= 2.0 { 0xFFFFFF } else { 0x15171C };
    let (track_off, track_on) = (hex_rgba(linear_ctrl(), 0.9), hex_rgba(accent, 0.95));
    let (line_off, line_on) = (subtle_white(0.16), hex_rgba(accent, 0.95));
    let (knob_off, knob_on) = (hex_rgba(ink(0xA4A9B6, true), 1.0), hex_rgba(knob_on, 1.0));
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(if cfg!(target_os = "android") { 36. } else { 26. }))
        .tactile()
        .child(div().relative().w(px(34.)).h(px(20.)).rounded_full().border_1().with_spring(
            "switch",
            spring_to(arona_motion::SpringToken::Dot, on),
            move |track, phase| {
                track
                    .bg(phase.interpolate_clamped(track_off, track_on))
                    .border_color(phase.interpolate_clamped(line_off, line_on))
                    .child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .left(px(2. + 14. * phase.0.clamp(0.0, 1.0)))
                            .size(px(14.))
                            .rounded_full()
                            .bg(phase.interpolate_clamped(knob_off, knob_on)),
                    )
            },
        ))
}

/// Endless loading spinner.
pub fn spinner(id: impl Into<ElementId>, size: f32, color: Rgba) -> impl IntoElement {
    ctrl_svg(Icon::Spinner, size, color).with_animation(id, tween(arona_motion::Tween::Spin), |el, t| {
        el.with_transformation(gpui::Transformation::rotate(gpui::radians(t * std::f32::consts::TAU)))
    })
}

/// Tick that pops in once per `id`.
pub fn check_pop(id: impl Into<ElementId>, side: f32, color: Rgba) -> impl IntoElement {
    ctrl_svg(Icon::Check, side, color).with_animation(id, tween(arona_motion::Tween::Pop), |el, t| {
        el.with_transformation(gpui::Transformation::scale(size(t, t)))
    })
}

/// Ring filled clockwise from the top to `ratio`; a spinner when the amount is unknown.
pub fn progress_ring(id: &'static str, ratio: Option<f32>, side: f32, track: Rgba, fill: Rgba) -> AnyElement {
    let Some(ratio) = ratio else {
        return spinner(id, side, fill).into_any_element();
    };
    div()
        .size(px(side))
        .with_spring(
            id,
            spring_to(arona_motion::SpringToken::Reveal, ratio.clamp(0.0, 1.0)),
            move |el, ratio| {
                el.child(
                    gpui::canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            for (part, color) in [(1.0, track), (ratio, fill)] {
                                if let Some(path) = ring_path(bounds, part) {
                                    window.paint_path(path, color);
                                }
                            }
                        },
                    )
                    .size_full(),
                )
            },
        )
        .into_any_element()
}

fn ring_path(bounds: Bounds<Pixels>, ratio: f32) -> Option<gpui::Path<Pixels>> {
    const STROKE: f32 = 2.0;
    let ratio = ratio.clamp(0.0, 1.0);
    if ratio < 0.005 {
        return None;
    }
    let (c, r) = (bounds.center(), px((f32::from(bounds.size.width) - STROKE) / 2.0));
    let at = |part: f32| {
        let a = part * std::f32::consts::TAU;
        point(c.x + r * a.sin(), c.y - r * a.cos())
    };
    let mut path = gpui::PathBuilder::stroke(px(STROKE));
    path.move_to(at(0.0));
    // Two arcs: one arc can't draw a full circle, as its ends would be the same point.
    for part in [ratio / 2.0, ratio] {
        path.arc_to(point(r, r), px(0.), false, true, at(part));
    }
    path.build().ok()
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_relative_timestamp(dt: DateTime<Utc>) -> String {
    let mins = (Utc::now() - dt).num_minutes();
    if mins < 1 {
        "Just now".to_owned()
    } else if mins < 60 {
        format!("{mins}m ago")
    } else if mins < 24 * 60 {
        format!("{}h ago", mins / 60)
    } else {
        let local: DateTime<Local> = dt.into();
        local.format("%b %d, %H:%M").to_string()
    }
}

pub fn clamp_bounds_to_display(
    mut bounds: Bounds<Pixels>,
    display: Option<Bounds<Pixels>>,
) -> Bounds<Pixels> {
    if let Some(d) = display {
        let min_x = d.origin.x + px(8.0);
        let min_y = d.origin.y + px(8.0);
        let max_x = (d.origin.x + d.size.width - bounds.size.width - px(8.0)).max(min_x);
        let max_y = (d.origin.y + d.size.height - bounds.size.height - px(8.0)).max(min_y);
        bounds.origin.x = bounds.origin.x.clamp(min_x, max_x);
        bounds.origin.y = bounds.origin.y.clamp(min_y, max_y);
    }
    bounds
}

pub fn popup_window_options(
    bounds: Bounds<Pixels>,
    display_id: Option<DisplayId>,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id,
        #[cfg(target_os = "windows")]
        windows_window_background: gpui::WindowsWindowBackground::Transparent,
        ..Default::default()
    }
}

fn host_badge_color(host: &str) -> u32 {
    const PALETTE: &[u32] = &[
        0x4f46e5, 0x0891b2, 0x059669, 0xd97706, 0xdb2777, 0x7c3aed, 0x2563eb, 0xdc2626,
    ];
    let hash = host
        .bytes()
        .fold(5381u32, |acc, b| acc.wrapping_mul(33).wrapping_add(u32::from(b)));
    PALETTE[(hash as usize) % PALETTE.len()]
}

fn site_monogram(url: &str, title: &str) -> String {
    let host = display_host(url);
    let source = if !host.is_empty() && !host.starts_with("about:") {
        host.as_str()
    } else {
        title
    };
    source
        .chars()
        .find(|c| c.is_ascii_alphanumeric())
        .or_else(|| title.chars().next())
        .unwrap_or('•')
        .to_uppercase()
        .to_string()
}

pub fn render_site_glyph(
    favicon: Option<Arc<Image>>,
    url: &str,
    title: &str,
    size_px: f32,
) -> AnyElement {
    let img_radius = (size_px * 0.1875).clamp(2.0, 4.0);
    if let Some(img_arc) = favicon {
        return img(img_arc)
            .w(px(size_px))
            .h(px(size_px))
            .rounded(px(img_radius))
            .object_fit(ObjectFit::Contain)
            .flex_shrink_0()
            .into_any_element();
    }
    let host = display_host(url);
    let badge_bg = host_badge_color(&host);
    let badge_radius = (size_px * 0.25).max(3.0);
    let badge_font_px = (size_px * 0.625).round();
    let ch = site_monogram(url, title);
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px(badge_radius))
        .bg(hex_rgba(badge_bg, 0.88))
        .text_size(px(badge_font_px))
        .line_height(px(size_px))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hex_rgba(0xffffff, 0.96))
        .child(SharedString::from(ch))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_covers_its_share_of_the_circle() {
        let bounds = Bounds { origin: point(px(10.), px(10.)), size: size(px(28.), px(28.)) };
        let extent = |ratio| ring_path(bounds, ratio).map(|p| (f32::from(p.bounds.size.width), f32::from(p.bounds.size.height)));
        assert_eq!(extent(0.0), None);
        for (ratio, w, h) in [(0.25, 14., 14.), (0.5, 14., 28.), (1.0, 28., 28.)] {
            let (got_w, got_h) = extent(ratio).expect("a visible ring");
            assert!((got_w - w).abs() < 1.6 && (got_h - h).abs() < 1.6, "{ratio}: {got_w} x {got_h}");
        }
    }

    /// Phase 1 gate: an untouched workspace resolves to the literals the UI draws with today.
    #[test]
    fn default_tokens_equal_todays_literals() {
        let data = arona_core::BrowserData::default_workspace();
        let t = arona_core::appearance::resolve(&data, data.active_space_id);
        assert_eq!(tok(|g| g.clone()), t, "the published tokens start at the defaults");
        let glass = [glass_fill(), glass_hover(), glass_active(), glass_stroke(), glass_highlight(), glass_shadow()];
        assert_eq!(glass, [0xffffff0f, 0xffffff1a, 0xffffff24, 0xffffff17, 0xffffff21, 0x0000001f]);
        let linear = [linear_canvas(), linear_rail(), linear_card(), linear_ctrl()];
        assert_eq!(linear, [0x0E0F12, 0x111216, 0x15171C, 0x1C1E26]);
        assert_eq!(subtle_white(0.08), rgba(0xffffff14));
        assert_eq!((ink(0xF5F6FA, false), ink(0xC8CDD8, true)), (0xF5F6FA, 0xC8CDD8));
        assert_eq!((t.on_accent, t.success, t.warning, t.danger), (0x101114, 0x34D399, 0xFBBF24, 0xF87171));
        assert_eq!((t.row_h, ts(), spx(13.)), (32.0, 1.0, px(13.)));
        assert_eq!(t.sidebar_w, data.sidebar_width);
        assert_eq!(t.surface, data.active_space().unwrap().theme.surface_bg);

        // Light surfaces flip overlays to black and derive light greys; dark ones never move.
        let mut light = data.clone();
        light.appearance.colors.surface = Some(0xF4F4F6);
        set_tokens(arona_core::appearance::resolve(&light, light.active_space_id));
        assert_eq!(glass_hover() >> 8, 0);
        assert!(linear_canvas() < linear_card() && linear_card() == 0xF4F4F6);
        assert_ne!(ink(0xF5F6FA, false), 0xF5F6FA);
        set_tokens(t);
    }

    #[test]
    fn pure_black_is_never_clamped() {
        let black = hex_rgba(0x000000, 1.0);
        assert_eq!(black.red, 0.0);
        assert_eq!(black.green, 0.0);
        assert_eq!(black.blue, 0.0);
        assert_eq!(black.alpha, 1.0);

        let from_motion = to_gpui_rgba(ColorRgba::from_hex(0x000000));
        assert_eq!(from_motion.red, 0.0);
        assert_eq!(from_motion.green, 0.0);
        assert_eq!(from_motion.blue, 0.0);
        assert_eq!(from_motion.alpha, 1.0);

        let accent = hex_rgba(0xff8000, 0.5);
        assert!((accent.red - 1.0).abs() < 1e-6);
        assert!((accent.green - (128.0 / 255.0)).abs() < 1e-3);
        assert_eq!(accent.blue, 0.0);
        assert_eq!(accent.alpha, 0.5);

        let clamped = to_gpui_rgba(ColorRgba {
            r: -0.5,
            g: 1.5,
            b: 0.25,
            a: 2.0,
        });
        assert_eq!(clamped.red, 0.0);
        assert_eq!(clamped.green, 1.0);
        assert_eq!(clamped.blue, 0.25);
        assert_eq!(clamped.alpha, 1.0);
    }

    /// Icons come only from [`Icon`]: no raw arrow/symbol/emoji glyphs and no `<svg` outside this file.
    #[test]
    fn no_raw_glyphs_or_svg_outside_icon_registry() {
        let banned = |c: char| {
            matches!(c, '\u{2190}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}' | '\u{FE0F}' | '\u{00D7}')
        };
        // User-chosen Space icons (persisted user content, not UI chrome): (file, line needle).
        let allow = [("theme_util.rs", "pub const SPACE_ICON_CHOICES"), ("events.rs", "create_space(format!(\"Space {n}\")")];
        let mut hits = vec![0; allow.len()];
        let mut bad = Vec::new();
        let mut stack: Vec<std::path::PathBuf> = ["arona_ui_kit", "arona_state", "arona_pages", "arona_ui"]
            .iter()
            .map(|c| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(c).join("src"))
            .filter(|p| p.is_dir())
            .collect();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                for (n, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
                    let glyph = line.chars().any(banned);
                    let svg = line.contains("<svg") && name != "theme_util.rs";
                    if !glyph && !svg {
                        continue;
                    }
                    match allow.iter().position(|(f, needle)| *f == name && line.contains(needle)) {
                        Some(i) if !svg => hits[i] += 1,
                        _ => bad.push(format!("{}:{}: {}", path.display(), n + 1, line.trim())),
                    }
                }
            }
        }
        assert!(bad.is_empty(), "raw glyph / <svg outside Icon registry:\n{}", bad.join("\n"));
        assert!(hits.iter().all(|&h| h == 1), "stale allowlist entry: {allow:?} hits {hits:?}");
    }

    /// Text sizes must follow the text scale and chrome greys the theme: use `spx` and `ink`.
    #[test]
    fn no_unscaled_text_or_untokened_greys() {
        const GREYS: [&str; 10] = ["f5f6fa", "e8ecf4", "e2e5ee", "c8cdd8", "a4a9b6", "9ba1b0", "9ca3af", "8a8f9e", "7c8190", "6b7080"];
        let mut bad = Vec::new();
        let mut stack: Vec<std::path::PathBuf> = ["arona_ui_kit", "arona_state", "arona_pages", "arona_ui"]
            .iter()
            .map(|c| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(c).join("src"))
            .filter(|p| p.is_dir())
            .collect();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.ends_with("theme_util.rs") {
                    continue;
                }
                for (n, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
                    let l = line.to_ascii_lowercase();
                    let raw_grey = GREYS.iter().any(|g| {
                        l.match_indices(&format!("0x{g}")).any(|(i, _)| !l[..i].ends_with("ink("))
                    });
                    if raw_grey || l.contains("text_size(px(") || l.contains("line_height(px(") {
                        bad.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "use spx()/ink():\n{}", bad.join("\n"));
    }
}

#[cfg(test)]
mod motion_literals {
    use std::{fs, path::Path};

    fn scan(dir: &Path, hits: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                scan(&p, hits);
            } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("theme_util.rs") {
                for (i, l) in fs::read_to_string(&p).unwrap().lines().enumerate() {
                    let l = l.trim();
                    let bad = !l.starts_with("//")
                        && ["gpui::Animation::new(", " Animation::new(", "(Animation::new(", "SpringConfig::new(", "anim_dur(", "ease_out_quint", "ease_out_cubic", "poured_spring_curve", "Duration::from_millis(250)"]
                            .iter()
                            .any(|n| l.contains(n));
                    if bad {
                        hits.push(format!("{}:{}: {l}", p.display(), i + 1));
                    }
                }
            }
        }
    }

    /// Every animation must come from an `arona_motion` token via `tween`/`spring`.
    #[test]
    fn no_literal_motion_outside_tokens() {
        let mut hits = Vec::new();
        for c in ["arona_ui_kit", "arona_state", "arona_pages", "arona_ui"] {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(c).join("src");
            if dir.is_dir() {
                scan(&dir, &mut hits);
            }
        }
        assert!(hits.is_empty(), "literal motion found:\n{}", hits.join("\n"));
    }
}
