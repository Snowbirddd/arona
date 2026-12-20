//! Interactive HSV/RGB color picker supporting true `#000000` pure black and arbitrary hex colors.

use arona_core::SpaceTheme;
use gpui::{
    AnyElement, ClickEvent, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};

use crate::text_field::TextField;
use crate::theme_util::{hex_rgba, subtle_white, text_tooltip};

/// Theme color slot edited by the color picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorTarget {
    Sidebar,
    Frame,
    Surface,
    Accent,
    Backdrop,
}

impl ColorTarget {
    /// All editable theme color slots in display order.
    pub const ALL: &'static [Self] = &[
        Self::Sidebar,
        Self::Frame,
        Self::Surface,
        Self::Accent,
        Self::Backdrop,
    ];

    /// Short human-readable label for a theme slot pill.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sidebar => "Sidebar",
            Self::Frame => "Frame",
            Self::Surface => "Surface",
            Self::Accent => "Accent",
            Self::Backdrop => "Backdrop",
        }
    }
}

/// Converts a `0xRRGGBB` color to `(hue: 0.0..360.0, saturation: 0.0..=1.0, value: 0.0..=1.0)`.
///
/// Performs no brightness clamping so `0x000000` maps cleanly to `(0.0, 0.0, 0.0)`.
pub fn rgb_to_hsv(rgb: u32) -> (f32, f32, f32) {
    let r = ((rgb >> 16) & 0xff) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xff) as f32 / 255.0;
    let b = (rgb & 0xff) as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let v = max;
    let s = if max <= 0.0 { 0.0 } else { delta / max };

    let h = if delta <= 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    let h = if h.is_finite() {
        let wrapped = h.rem_euclid(360.0);
        if wrapped >= 360.0 { 0.0 } else { wrapped }
    } else {
        0.0
    };

    (h, s.clamp(0.0, 1.0), v.clamp(0.0, 1.0))
}

/// Converts `(hue: 0.0..360.0, saturation: 0.0..=1.0, value: 0.0..=1.0)` to a `0xRRGGBB` color.
///
/// Performs no brightness clamping so `v <= 0.0` always returns `0x000000`.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0 {
        return 0x000000;
    }

    let h = if h.is_finite() {
        h.rem_euclid(360.0)
    } else {
        0.0
    };

    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;

    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };

    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;

    (r << 16) | (g << 8) | b
}

/// Parses a 3-digit or 6-digit hex color string with optional leading `#` and whitespace.
///
/// Accepts formats such as `"#000000"`, `"000000"`, `"#000"`, and `"000"` case-insensitively.
pub fn parse_hex_color(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);

    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }

    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        3 => {
            let r = u32::from_str_radix(&hex[0..1], 16).ok()?;
            let g = u32::from_str_radix(&hex[1..2], 16).ok()?;
            let b = u32::from_str_radix(&hex[2..3], 16).ok()?;
            Some(((r * 17) << 16) | ((g * 17) << 8) | (b * 17))
        }
        _ => None,
    }
}

/// Formats a `0xRRGGBB` color as a 6-digit lowercase `#rrggbb` string.
pub fn format_hex_color(rgb: u32) -> String {
    format!("#{:06x}", rgb & 0x00ff_ffff)
}

const SV_ROWS: usize = 11;
const SV_COLS: usize = 12;
const HUE_SEGMENTS: usize = 24;

const QUICK_NEUTRAL_CHIPS: &[(&str, u32)] = &[
    ("Pure Black", 0x000000),
    ("#0a0a0c", 0x0a0a0c),
    ("#141418", 0x141418),
    ("#1e1e24", 0x1e1e24),
    ("#ffffff", 0xffffff),
];

/// Renders an interactive HSV color picker with target selector, 2D Saturation x Value grid,
/// 24-segment hue bar, live swatch + hex input, and quick neutral/pure-black chips.
#[allow(clippy::too_many_arguments)]
pub fn render_color_picker<V: 'static>(
    id_prefix: &'static str,
    active_target: ColorTarget,
    current_rgb: u32,
    hsv: (f32, f32, f32),
    hex_input: &Entity<TextField>,
    theme: &SpaceTheme,
    on_select_target: impl Fn(ColorTarget, &mut V, &mut Window, &mut Context<V>) + Clone + 'static,
    on_pick_hsv: impl Fn((f32, f32, f32), u32, &mut V, &mut Window, &mut Context<V>) + Clone + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let current_rgb = current_rgb & 0x00ff_ffff;
    let cur_h = if hsv.0.is_finite() {
        hsv.0.rem_euclid(360.0)
    } else {
        0.0
    };
    let cur_s = hsv.1.clamp(0.0, 1.0);
    let cur_v = hsv.2.clamp(0.0, 1.0);
    let hover_bg = subtle_white(0.08);
    let tip = |label: String| text_tooltip(label, theme.sidebar_bg, theme.border, theme.text_primary);

    // 1. Target slot pills row.
    let mut target_pills = Vec::with_capacity(ColorTarget::ALL.len());
    for &target in ColorTarget::ALL {
        let is_active = target == active_target;
        let on_select = on_select_target.clone();
        let pill_id = SharedString::from(format!("{id_prefix}-target-{}", target.label()));
        target_pills.push(
            div()
                .id(pill_id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .px(px(6.))
                .py(px(5.))
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .border_1()
                .when(is_active, |d| {
                    d.bg(hex_rgba(theme.accent, 0.28))
                        .border_color(hex_rgba(theme.accent, 0.78))
                        .text_color(hex_rgba(theme.text_primary, 1.0))
                })
                .when(!is_active, |d| {
                    d.bg(hex_rgba(theme.frame_bg, 0.65))
                        .border_color(hex_rgba(theme.border, 0.55))
                        .text_color(hex_rgba(theme.text_muted, 1.0))
                        .hover(move |s| s.bg(hover_bg))
                })
                .child(target.label())
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    on_select(target, this, window, cx);
                })),
        );
    }

    // 2. 2D Saturation x Value grid (11 rows x 12 columns = 132 flush cells).
    let selected_col = (cur_s * (SV_COLS - 1) as f32).round() as usize;
    let selected_row = ((1.0 - cur_v) * (SV_ROWS - 1) as f32).round() as usize;

    let mut sv_rows = Vec::with_capacity(SV_ROWS);
    for row in 0..SV_ROWS {
        let v = 1.0 - (row as f32 / (SV_ROWS - 1) as f32);
        let mut row_cells = Vec::with_capacity(SV_COLS);
        for col in 0..SV_COLS {
            let s = col as f32 / (SV_COLS - 1) as f32;
            let cell_rgb = hsv_to_rgb(cur_h, s, v);
            let is_selected = row == selected_row && col == selected_col;
            let ring_color = if v < 0.55 {
                hex_rgba(0xffffff, 0.96)
            } else {
                hex_rgba(0x000000, 0.92)
            };
            let on_pick = on_pick_hsv.clone();
            let cell_id = SharedString::from(format!("{id_prefix}-sv-{row}-{col}"));

            row_cells.push(
                div()
                    .id(cell_id)
                    .flex_1()
                    .h(px(14.))
                    .bg(hex_rgba(cell_rgb, 1.0))
                    .cursor_pointer()
                    .when(is_selected, |d| d.border_2().border_color(ring_color))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        on_pick((cur_h, s, v), cell_rgb, this, window, cx);
                    })),
            );
        }
        sv_rows.push(div().flex().flex_row().w_full().children(row_cells));
    }

    let sv_grid = div()
        .flex()
        .flex_col()
        .w_full()
        .rounded_lg()
        .overflow_hidden()
        .border_1()
        .border_color(hex_rgba(theme.border, 0.85))
        .children(sv_rows);

    // 3. Hue spectrum bar (24 flush clickable segments spanning 0°..360°).
    let selected_hue_seg =
        ((cur_h / (360.0 / HUE_SEGMENTS as f32)).round() as usize) % HUE_SEGMENTS;
    let mut hue_segments = Vec::with_capacity(HUE_SEGMENTS);
    for seg in 0..HUE_SEGMENTS {
        let seg_h = (seg as f32) * (360.0 / HUE_SEGMENTS as f32);
        let seg_display_rgb = hsv_to_rgb(seg_h, 1.0, 1.0);
        let is_selected = seg == selected_hue_seg;
        let on_pick = on_pick_hsv.clone();
        let seg_id = SharedString::from(format!("{id_prefix}-hue-{seg}"));

        hue_segments.push(
            div()
                .id(seg_id)
                .flex_1()
                .h(px(16.))
                .bg(hex_rgba(seg_display_rgb, 1.0))
                .cursor_pointer()
                .when(is_selected, |d| {
                    d.border_2().border_color(hex_rgba(0xffffff, 0.96))
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let picked_rgb = hsv_to_rgb(seg_h, cur_s, cur_v);
                    on_pick((seg_h, cur_s, cur_v), picked_rgb, this, window, cx);
                })),
        );
    }

    let hue_bar = div()
        .flex()
        .flex_row()
        .w_full()
        .rounded_md()
        .overflow_hidden()
        .border_1()
        .border_color(hex_rgba(theme.border, 0.8))
        .children(hue_segments);

    // 4. Live swatch + `#RRGGBB` hex TextField + quick neutral/pure-black chips.
    let swatch_and_input = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .w_full()
        .child(
            div()
                .w(px(28.))
                .h(px(28.))
                .rounded_md()
                .flex_shrink_0()
                .bg(hex_rgba(current_rgb, 1.0))
                .border_1()
                .border_color(subtle_white(0.28)),
        )
        .child(div().flex_1().child(hex_input.clone()));

    let mut quick_chips = Vec::with_capacity(QUICK_NEUTRAL_CHIPS.len());
    for &(label, chip_rgb) in QUICK_NEUTRAL_CHIPS {
        let is_selected = current_rgb == chip_rgb;
        let on_pick = on_pick_hsv.clone();
        let chip_id = SharedString::from(format!("{id_prefix}-chip-{chip_rgb:06x}"));
        let hex_label = format_hex_color(chip_rgb);

        quick_chips.push(
            div()
                .id(chip_id)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.))
                .px(px(7.))
                .py(px(4.))
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .border_1()
                .tooltip(tip(format!("{label} ({hex_label})")))
                .when(is_selected, |d| {
                    d.bg(hex_rgba(theme.accent, 0.26))
                        .border_color(hex_rgba(theme.accent, 0.8))
                        .text_color(hex_rgba(theme.text_primary, 1.0))
                })
                .when(!is_selected, |d| {
                    d.bg(hex_rgba(theme.frame_bg, 0.65))
                        .border_color(hex_rgba(theme.border, 0.6))
                        .text_color(hex_rgba(theme.text_muted, 1.0))
                        .hover(move |s| s.bg(hover_bg))
                })
                .child(
                    div()
                        .w(px(10.))
                        .h(px(10.))
                        .rounded_full()
                        .bg(hex_rgba(chip_rgb, 1.0))
                        .border_1()
                        .border_color(subtle_white(0.32)),
                )
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let chip_hsv = rgb_to_hsv(chip_rgb);
                    on_pick(chip_hsv, chip_rgb, this, window, cx);
                })),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .w_full()
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .w_full()
                .children(target_pills),
        )
        .child(sv_grid)
        .child(hue_bar)
        .child(swatch_and_input)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(5.))
                .w_full()
                .children(quick_chips),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_to_rgb_pure_black_never_clamps() {
        assert_eq!(hsv_to_rgb(0.0, 0.0, 0.0), 0x000000);
        assert_eq!(hsv_to_rgb(220.0, 1.0, 0.0), 0x000000);
        assert_eq!(hsv_to_rgb(359.9, 0.5, 0.0), 0x000000);
    }

    #[test]
    fn parse_hex_color_handles_black_and_shorthand() {
        assert_eq!(parse_hex_color("#000000"), Some(0x000000));
        assert_eq!(parse_hex_color("000000"), Some(0x000000));
        assert_eq!(parse_hex_color("#000"), Some(0x000000));
        assert_eq!(parse_hex_color("000"), Some(0x000000));
        assert_eq!(parse_hex_color("  #FfAa00  "), Some(0xffaa00));
        assert_eq!(parse_hex_color("#f0a"), Some(0xff00aa));
        assert_eq!(parse_hex_color("xyz"), None);
        assert_eq!(parse_hex_color("#12345"), None);
    }

    #[test]
    fn format_hex_color_pads_six_digits() {
        assert_eq!(format_hex_color(0x000000), "#000000");
        assert_eq!(format_hex_color(0x0a0a0c), "#0a0a0c");
        assert_eq!(format_hex_color(0xffffff), "#ffffff");
    }

    #[test]
    fn rgb_to_hsv_roundtrips_key_colors() {
        let samples = [
            0x000000, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0xffff00, 0x00ffff, 0xff00ff,
            0x0a0a0c, 0x141418, 0x1e1e24, 0x6c5ce7, 0x3b82f6, 0x10b981,
        ];
        for rgb in samples {
            let (h, s, v) = rgb_to_hsv(rgb);
            assert!((0.0..360.0).contains(&h), "hue out of range for #{rgb:06x}: {h}");
            assert!((0.0..=1.0).contains(&s), "sat out of range for #{rgb:06x}: {s}");
            assert!((0.0..=1.0).contains(&v), "val out of range for #{rgb:06x}: {v}");
            let back = hsv_to_rgb(h, s, v);
            assert_eq!(back, rgb, "roundtrip mismatch for #{rgb:06x} -> ({h}, {s}, {v}) -> #{back:06x}");
        }
    }
}
