//! Shared color conversion and compact UI styling helpers for `arona_ui`.

use std::cell::Cell;
use std::time::Duration;

use arona_core::SpaceTheme;
use arona_motion::ColorRgba;
use gpui::{
    AnyView, AnyWindowHandle, App, Bounds, BoxShadow, Context, DisplayId, Div, ElementId,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, Rgba, SharedString, Stateful,
    Styled, Task, TextRun, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, div, linear_color_stop, linear_gradient, point, prelude::*, px,
    rems, rgba, size,
};

use crate::color_picker::ColorTarget;

/// Orbit-inspired translucent dark glass surface constants.
pub const ORBIT_GLASS: u32 = 0xffffff0f;
pub const ORBIT_GLASS_HOVER: u32 = 0xffffff1a;
pub const ORBIT_GLASS_ACTIVE: u32 = 0xffffff24;
pub const ORBIT_STROKE: u32 = 0xffffff17;
pub const ORBIT_HIGHLIGHT: u32 = 0xffffff21;
pub const ORBIT_RAISED_SHADOW: u32 = 0x0000001f;

/// 1px inset top rim light applied to every Orbit glass surface.
pub fn orbit_edge_highlight() -> BoxShadow {
    BoxShadow::new(px(0.), px(1.), rgba(ORBIT_HIGHLIGHT).into()).inset()
}

/// Raised glass shadow stack (top rim light + soft 6px contact shadow) for active tabs, URL pill, and favorite tiles.
pub fn orbit_raised_shadows() -> Vec<BoxShadow> {
    vec![
        orbit_edge_highlight(),
        BoxShadow::new(px(0.), px(2.), rgba(ORBIT_RAISED_SHADOW).into()).blur_radius(px(6.)),
    ]
}

/// Applies Orbit's raised glass treatment (translucent white fill, 1px hairline stroke, lit top rim, soft drop shadow).
pub fn orbit_glass<E: Styled>(el: E) -> E {
    el.bg(rgba(ORBIT_GLASS))
        .border_1()
        .border_color(rgba(ORBIT_STROKE))
        .shadow(orbit_raised_shadows())
}

/// Applies Orbit's active/elevated glass treatment for focused tabs and active tiles.
pub fn orbit_glass_active<E: Styled>(el: E) -> E {
    el.bg(rgba(ORBIT_GLASS_ACTIVE))
        .border_1()
        .border_color(rgba(ORBIT_HIGHLIGHT))
        .shadow(orbit_raised_shadows())
}

/// Applies Orbit's floating glass surface over page content (Command Bar, Site Info, Tab Switcher).
/// Flat: lit top rim only, no drop shadow.
pub fn orbit_floating_glass<E: Styled>(el: E, base_rgb: u32) -> E {
    el.bg(hex_rgba(base_rgb, 0.94))
        .border_1()
        .border_color(rgba(ORBIT_STROKE))
        .shadow(vec![orbit_edge_highlight()])
}

/// Applies Orbit's solid menu surface (context menus). Flat: lit top rim only, no drop shadow.
pub fn orbit_menu_surface<E: Styled>(el: E, base_rgb: u32) -> E {
    el.bg(hex_rgba(base_rgb, 0.98))
        .border_1()
        .border_color(rgba(ORBIT_STROKE))
        .shadow(vec![orbit_edge_highlight()])
}

/// Darkens a `ColorRgba` toward black by `amount` (`0.0..=1.0`), preserving alpha.
pub fn darken_color(c: ColorRgba, amount: f32) -> ColorRgba {
    let f = (1.0 - amount.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    ColorRgba::new(c.r * f, c.g * f, c.b * f, c.a)
}

/// Renders Orbit's 150-degree Space backdrop gradient and soft radial ambient glow.
/// Keeps pure `#000000` Obsidian Black untouched so AMOLED black themes stay crisp.
pub fn orbit_space_backdrop(frame_bg: ColorRgba, accent: ColorRgba) -> Div {
    let is_pure_black = frame_bg.r < 0.01 && frame_bg.g < 0.01 && frame_bg.b < 0.01;
    if is_pure_black {
        return div()
            .absolute()
            .inset_0()
            .bg(to_gpui_rgba(frame_bg));
    }

    let top = frame_bg.lerp(accent, 0.14);
    let bottom = darken_color(frame_bg, 0.22);
    let glow_color = to_gpui_rgba(accent.with_alpha(0.16));

    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .bg(linear_gradient(
            150.0,
            linear_color_stop(to_gpui_rgba(top), 0.0),
            linear_color_stop(to_gpui_rgba(bottom), 1.0),
        ))
        .child(
            div()
                .absolute()
                .top(px(-90.))
                .left(px(-90.))
                .w(px(260.))
                .h(px(260.))
                .rounded_full()
                .shadow(vec![
                    BoxShadow::new(px(0.), px(0.), glow_color.into()).blur_radius(px(140.)),
                ]),
        )
}

/// Converts `arona_motion::ColorRgba` (`0.0..=1.0`) to `Rgba`.
pub fn to_gpui_rgba(c: ColorRgba) -> Rgba {
    Rgba {
        r: c.r.clamp(0.0, 1.0),
        g: c.g.clamp(0.0, 1.0),
        b: c.b.clamp(0.0, 1.0),
        a: c.a.clamp(0.0, 1.0),
    }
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

/// Returns a scheme/loading indicator glyph matching the URL protocol.
pub fn url_security_icon(url: &str, is_loading: bool) -> &'static str {
    if is_loading {
        return "◌";
    }
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("https://") {
        "🔒"
    } else if lower.starts_with("http://") {
        "⚠"
    } else {
        "•"
    }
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
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(px(TOOLTIP_OUTER_PAD)).child(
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
                .border_color(rgba(ORBIT_STROKE))
                .text_color(hex_rgba(self.text_rgb, 0.98))
                .children(
                    self.text
                        .split('\n')
                        .map(|line| SharedString::from(line.to_owned())),
                ),
        )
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

fn close_tooltip_popup(handle: AnyWindowHandle, cx: &mut App) {
    if OPEN_TOOLTIP_POPUP.get() == Some(handle) {
        OPEN_TOOLTIP_POPUP.set(None);
    }
    let _ = handle.update(cx, |_, window, _| window.remove_window());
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
        };
        let w = window
            .text_system()
            .shape_line(SharedString::from(line.to_owned()), font_size, &[run], None)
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
        let _ = old.update(cx, |_, window, _| window.remove_window());
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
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
            let _ = old.update(cx, |_, window, _| window.remove_window());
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
    border_rgb: u32,
    text_rgb: u32,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    text_tooltip_gated(text, |_| true, bg_rgb, border_rgb, text_rgb)
}

/// Like [`text_tooltip`], but opens no popup when `show` returns false at hover time
/// (e.g. a row tooltip while the cursor is on one of the row's own buttons).
pub fn text_tooltip_gated(
    text: impl Into<SharedString>,
    show: impl Fn(&App) -> bool + 'static,
    bg_rgb: u32,
    _border_rgb: u32,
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
                        .timer(Duration::from_millis(100))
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

/// Monochrome inline SVG icons matching `LOCK_SVG` and `CHEVRON_SVG` (tinted via `.text_color(...)`).
pub const FOLDER_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12"><path fill="none" stroke="#000" stroke-width="1.25" stroke-linejoin="round" d="M1.5 3.25A1 1 0 0 1 2.5 2.25h2.2l1 1.25h3.8a1 1 0 0 1 1 1v4.25a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1z"/></svg>"##;
// Lucide icons (ISC licence, lucide.dev), 24px grid; tinted via `text_color`.
pub const VOLUME_ON_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/><path d="M16 9a5 5 0 0 1 0 6"/><path d="M19.364 18.364a9 9 0 0 0 0-12.728"/></svg>"##;
pub const VOLUME_OFF_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/><line x1="22" x2="16" y1="9" y2="15"/><line x1="16" x2="22" y1="9" y2="15"/></svg>"##;
pub const PLAY_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#000" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="6 3 20 12 6 21 6 3"/></svg>"##;
pub const PAUSE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#000" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/></svg>"##;
pub const SKIP_BACK_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#000" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="19 20 9 12 19 4 19 20"/><line x1="5" x2="5" y1="19" y2="5"/></svg>"##;
pub const SKIP_FORWARD_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#000" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="5 4 15 12 5 20 5 4"/><line x1="19" x2="19" y1="5" y2="19"/></svg>"##;
pub const ROTATE_CCW_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/></svg>"##;
pub const ROTATE_CW_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>"##;
pub const MAXIMIZE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" x2="14" y1="3" y2="10"/><line x1="3" x2="10" y1="21" y2="14"/></svg>"##;
pub const CLOSE_X_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>"##;
pub const PUZZLE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12"><path fill="none" stroke="#000" stroke-width="1.2" stroke-linejoin="round" d="M4.5 2.5a1 1 0 1 1 2 0H9v2.25a1 1 0 1 1 0 2V9.5H6.5a1 1 0 1 0-2 0H2.5V6.75a1 1 0 1 1 0-2V2.5z"/></svg>"##;

/// Preserves pure `#000000` Obsidian Black on internal pages; otherwise returns `fallback`.
pub const fn obsidian_or(theme_bg: u32, fallback: u32) -> u32 {
    if theme_bg == 0x000000 { 0x000000 } else { fallback }
}

/// Returns a subtle pill/icon button container ready for `.on_click(...)`.
pub fn icon_btn(id: impl Into<ElementId>, label: &str, hover_bg: Rgba) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .px_2()
        .h(px(26.))
        .rounded_md()
        .text_xs()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .active(|s| s.bg(rgba(ORBIT_GLASS_ACTIVE)))
        .child(label.to_owned())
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
    }
}

/// Subtle white overlay for hover states on dark Space surfaces.
pub fn subtle_white(alpha: f32) -> Rgba {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    rgba(0xffffff00 | a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_black_is_never_clamped() {
        let black = hex_rgba(0x000000, 1.0);
        assert_eq!(black.r, 0.0);
        assert_eq!(black.g, 0.0);
        assert_eq!(black.b, 0.0);
        assert_eq!(black.a, 1.0);

        let from_motion = to_gpui_rgba(ColorRgba::from_hex(0x000000));
        assert_eq!(from_motion.r, 0.0);
        assert_eq!(from_motion.g, 0.0);
        assert_eq!(from_motion.b, 0.0);
        assert_eq!(from_motion.a, 1.0);

        let accent = hex_rgba(0xff8000, 0.5);
        assert!((accent.r - 1.0).abs() < 1e-6);
        assert!((accent.g - (128.0 / 255.0)).abs() < 1e-3);
        assert_eq!(accent.b, 0.0);
        assert_eq!(accent.a, 0.5);

        let clamped = to_gpui_rgba(ColorRgba {
            r: -0.5,
            g: 1.5,
            b: 0.25,
            a: 2.0,
        });
        assert_eq!(clamped.r, 0.0);
        assert_eq!(clamped.g, 1.0);
        assert_eq!(clamped.b, 0.25);
        assert_eq!(clamped.a, 1.0);
    }
}
