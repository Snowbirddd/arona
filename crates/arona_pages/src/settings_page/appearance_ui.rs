use arona_motion::Tween;
use arona_ui_kit::motion::{Tactile as _, arrive};
use arona_core::appearance::{
    ColorOverrides, FrostIntensity, UiStyle, WindowBackdrop, apply_pack, export_pack, import_pack,
    reset_all, resolve,
};
use arona_core::{SpaceTheme, ToolbarLayout};
use arona_motion::ColorRgba;
use gpui::{
    AnyElement, BoxShadow, ClickEvent, ClipboardItem, Context, FontWeight, InteractiveElement,
    IntoElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, div,
    linear_color_stop, linear_gradient, prelude::FluentBuilder, px,
};

use super::general::{choice_group, setting_row};
use super::{card_note, card_title, pill_btn, section_card, toggle_row};
use crate::PagesView;
use crate::color_picker::{format_hex_color, parse_hex_color};
use crate::theme_util::{hex_rgba, ink, subtle_white, to_gpui_rgba};

const PIN_TOKENS: [(&str, fn(&ColorOverrides) -> Option<u32>, fn(&mut ColorOverrides) -> &mut Option<u32>); 12] = [
    ("Frame", |c| c.frame, |c| &mut c.frame),
    ("Sidebar", |c| c.sidebar, |c| &mut c.sidebar),
    ("Surface", |c| c.surface, |c| &mut c.surface),
    ("Text", |c| c.text, |c| &mut c.text),
    ("Muted", |c| c.text_muted, |c| &mut c.text_muted),
    ("Accent", |c| c.accent, |c| &mut c.accent),
    ("Border", |c| c.border, |c| &mut c.border),
    ("On accent", |c| c.on_accent, |c| &mut c.on_accent),
    ("Success", |c| c.success, |c| &mut c.success),
    ("Warning", |c| c.warning, |c| &mut c.warning),
    ("Danger", |c| c.danger, |c| &mut c.danger),
    ("Backdrop", |c| c.tile_bg, |c| &mut c.tile_bg),
];

fn resolved_pin_color(t: &arona_core::appearance::Tokens, idx: usize) -> u32 {
    match idx {
        0 => t.frame,
        1 => t.sidebar,
        2 => t.surface,
        3 => t.text,
        4 => t.text_muted,
        5 => t.accent,
        6 => t.border,
        7 => t.on_accent,
        8 => t.success,
        9 => t.warning,
        10 => t.danger,
        _ => t.tile_bg.unwrap_or_else(|| arona_core::appearance::default_tile_bg(t.sidebar, t.surface)),
    }
}

/// Miniature browser preview thumbnail for a single `ToolbarLayout` option.
fn render_layout_preview(
    layout: ToolbarLayout,
    style: UiStyle,
    selected: bool,
    group_name: &'static str,
    theme: &SpaceTheme,
) -> gpui::Stateful<gpui::Div> {
    let accent_color = ColorRgba::from_hex(theme.accent);
    let bg_start = to_gpui_rgba(
        ColorRgba::from_hex(theme.sidebar_bg)
            .lerp(accent_color, 0.38)
            .with_alpha(0.95),
    );
    let bg_end = to_gpui_rgba(
        ColorRgba::from_hex(theme.frame_bg)
            .lerp(ColorRgba::from_hex(theme.surface_bg), 0.45)
            .with_alpha(0.98),
    );
    let pane_bg = to_gpui_rgba(
        ColorRgba::from_hex(theme.surface_bg)
            .lerp(ColorRgba { r: 0.95, g: 0.96, b: 0.99, a: 1.0 }, 0.78)
            .with_alpha(0.92),
    );

    // Frame gap / pane corner mirror the style's real metrics (Default = today's look).
    let (gap, pane_r) = match style {
        UiStyle::Default => (4., 4.),
        UiStyle::Arc | UiStyle::Zendia => (5., 6.),
    };
    let content_pane = div()
        .flex_1()
        .h_full()
        .rounded(px(pane_r))
        .bg(pane_bg)
        .border_1()
        .border_color(subtle_white(0.22));

    let has_top_bar = layout != ToolbarLayout::SingleToolbar;
    let top_strip = div()
        .h(px(12.))
        .w_full()
        .px(px(5.))
        .flex()
        .items_center()
        .gap(px(3.))
        .bg(hex_rgba(theme.sidebar_bg, 0.72))
        .border_b_1()
        .border_color(subtle_white(0.08))
        .child(div().w(px(3.)).h(px(3.)).rounded_full().bg(subtle_white(0.38)))
        .child(div().w(px(3.)).h(px(3.)).rounded_full().bg(subtle_white(0.25)))
        .child(div().flex_1().h(px(5.)).rounded(px(2.5)).bg(subtle_white(0.16)))
        .child(div().w(px(4.)).h(px(4.)).rounded_full().bg(subtle_white(0.28)));

    let sidebar_el = match layout {
        ToolbarLayout::SingleToolbar | ToolbarLayout::MultipleToolbars => {
            let wide = layout == ToolbarLayout::SingleToolbar;
            div()
                .w(px(if wide { 40. } else { 34. }))
                .h_full()
                .flex()
                .flex_col()
                .gap(px(3.))
                .when(wide, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(subtle_white(0.36)))
                            .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(subtle_white(0.24)))
                            .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(subtle_white(0.24))),
                    )
                    .child(div().h(px(6.)).w_full().rounded(px(3.)).bg(subtle_white(0.16)))
                })
                .child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .child(div().flex_1().h(px(8.)).rounded(px(2.)).bg(subtle_white(0.14)))
                        .child(div().flex_1().h(px(8.)).rounded(px(2.)).bg(subtle_white(0.14))),
                )
                .child(div().h(px(4.)).w_full().rounded(px(2.)).bg(hex_rgba(theme.accent, 0.72)))
                .child(div().h(px(4.)).w(px(26.)).rounded(px(2.)).bg(subtle_white(0.16)))
                .child(div().h(px(4.)).w(px(20.)).rounded(px(2.)).bg(subtle_white(0.11)))
        }
        ToolbarLayout::CollapsedSidebar => div()
            .w(px(12.))
            .h_full()
            .py(px(3.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(3.))
            .rounded(px(3.))
            .bg(hex_rgba(theme.sidebar_bg, 0.55))
            .child(div().w(px(6.)).h(px(6.)).rounded(px(2.)).bg(hex_rgba(theme.accent, 0.78)))
            .child(div().w(px(6.)).h(px(6.)).rounded(px(2.)).bg(subtle_white(0.22)))
            .child(div().w(px(6.)).h(px(6.)).rounded(px(2.)).bg(subtle_white(0.22)))
            .child(div().w(px(6.)).h(px(6.)).rounded(px(2.)).bg(subtle_white(0.18))),
    };

    let mini_window = div()
        .size_full()
        .flex()
        .flex_col()
        .rounded(px(6.))
        .overflow_hidden()
        .bg(hex_rgba(theme.frame_bg, 0.94))
        .border_1()
        .border_color(subtle_white(0.14))
        .when(has_top_bar, |d| d.child(top_strip))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .p(px(gap))
                .gap(px(gap))
                .child(sidebar_el)
                .child(content_pane),
        );

    let accent_hex = theme.accent;
    let border_hex = theme.border;
    div()
        .id("preview")
        .w(px(148.))
        .h(px(96.))
        .p(px(8.))
        .rounded(px(10.))
        .overflow_hidden()
        .when(selected, |d| {
            d.border_2()
                .border_color(hex_rgba(accent_hex, 0.95))
                .shadow(vec![
                    BoxShadow::new(px(0.), px(0.), gpui::rgb_to_hsla(hex_rgba(accent_hex, 0.28)))
                        .blur_radius(px(12.)),
                    BoxShadow::new(px(0.), px(4.), gpui::rgb_to_hsla(hex_rgba(0x000000, 0.25)))
                        .blur_radius(px(10.)),
                ])
        })
        .when(!selected, |d| {
            d.border_1()
                .border_color(hex_rgba(border_hex, 0.6))
                .group_hover(group_name, move |s| s.border_color(hex_rgba(accent_hex, 0.55)))
        })
        .eased()
        // On its own layer: an eased gradient would wait and then jump instead of blending.
        .child(div().absolute().inset_0().rounded(px(9.)).bg(linear_gradient(
            135.0,
            linear_color_stop(bg_start, 0.0),
            linear_color_stop(bg_end, 1.0),
        )))
        .child(mini_window)
}

/// Visual 3-card browser style picker (Default / Arc-Like / Zendia-Like) above the toolbar layout.
pub(super) fn render_ui_style_card(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let (active, active_backdrop, frost_intensity, backdrop_opacity, surface_opacity) = {
        let ap = &win.controller.read(cx).data.appearance;
        (
            ap.ui_style,
            ap.window_backdrop,
            ap.frost_intensity,
            ap.backdrop_opacity,
            ap.surface_opacity,
        )
    };
    // Preview layout, whether picking it also sets that toolbar layout (Default keeps the user's).
    let options: [(UiStyle, ToolbarLayout, bool, &'static str, &'static str); 3] = [
        (UiStyle::Default, ToolbarLayout::MultipleToolbars, false, "set-ui-style-default", "grp-ui-style-default"),
        (UiStyle::Arc, ToolbarLayout::MultipleToolbars, true, "set-ui-style-arc", "grp-ui-style-arc"),
        (UiStyle::Zendia, ToolbarLayout::SingleToolbar, false, "set-ui-style-zendia", "grp-ui-style-zendia"),
    ];
    let cards = options.into_iter().map(|(style, layout, set_layout, id, group_name)| {
        let selected = active == style;
        div()
            .id(id)
            .group(group_name)
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(render_layout_preview(layout, style, selected, group_name, theme))
            .child(
                div()
                    .id("label")
                    .text_xs()
                    .text_center()
                    .when(selected, |d| {
                        d.font_weight(FontWeight::SEMIBOLD)
                            .text_color(hex_rgba(ink(0xF5F6FA, false), 0.98))
                    })
                    .when(!selected, |d| {
                        d.text_color(hex_rgba(ink(0xA4A9B6, true), 0.92))
                            .group_hover(group_name, |s| {
                                s.text_color(hex_rgba(ink(0xE2E5EE, false), 0.96))
                            })
                    })
                    .eased()
                    .child(style.label()),
            )
            .tactile()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.appearance.ui_style = style;
                    if set_layout {
                        c.set_toolbar_layout(layout, cx);
                    }
                    c.save_now();
                    cx.notify();
                });
            }))
    });

    let backdrop_btns: Vec<_> = WindowBackdrop::ALL
        .into_iter()
        .enumerate()
        .map(|(i, mode)| {
            let selected = active_backdrop == mode;
            pill_btn(SharedString::from(format!("set-win-backdrop-{i}")), mode.label(), selected, theme)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.data.appearance.window_backdrop = mode;
                        c.save_now();
                        cx.notify();
                    });
                }))
        })
        .collect();

    let frost_btns: Vec<_> = FrostIntensity::ALL
        .into_iter()
        .enumerate()
        .map(|(i, level)| {
            let selected = frost_intensity == level;
            pill_btn(SharedString::from(format!("set-frost-lvl-{i}")), level.label(), selected, theme)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.data.appearance.frost_intensity = level;
                        c.save_now();
                        cx.notify();
                    });
                }))
        })
        .collect();

    let opacity_btns: Vec<_> = [
        (Some(0.15), "Pure"),
        (Some(0.38), "Clear"),
        (None, "Balanced"),
        (Some(0.78), "Deep"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (val, label))| {
        let selected = backdrop_opacity
            .map(|v| (v - val.unwrap_or(0.58)).abs() < 0.03)
            .unwrap_or(val.is_none());
        pill_btn(SharedString::from(format!("set-win-opacity-{i}")), label, selected, theme)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.appearance.backdrop_opacity = val;
                    c.save_now();
                    cx.notify();
                });
            }))
    })
    .collect();

    let surface_opacity_btns: Vec<_> = [
        (Some(0.22), "Pure"),
        (Some(0.45), "Clear"),
        (None, "Balanced"),
        (Some(0.85), "Deep"),
        (Some(1.0), "Solid"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (val, label))| {
        let selected = surface_opacity
            .map(|v| (v - val.unwrap_or(0.68)).abs() < 0.03)
            .unwrap_or(val.is_none());
        pill_btn(SharedString::from(format!("set-surf-opacity-{i}")), label, selected, theme)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.appearance.surface_opacity = val;
                    c.save_now();
                    cx.notify();
                });
            }))
    })
    .collect();

    section_card(theme)
        .child(card_title("Browser style", theme))
        .child(card_note(
            "Arc-Like also sets the toolbar layout.",
            theme,
        ))
        .child(div().flex().flex_wrap().gap(px(14.)).children(cards))
        .when(cfg!(target_os = "windows"), |d| {
            let win_transparency_off = active_backdrop.needs_windows_transparency()
                && !arona_ui_kit::win_util::windows_transparency_enabled();
            d.child(choice_group(
                "Window transparency",
                "Show Transparent glass or Frosted Glass (Acrylic) through Arona.",
                backdrop_btns,
                theme,
            ))
            .when(win_transparency_off, |d| {
                d.child(arrive(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(card_note(
                            "Windows \"Transparency effects\" is currently off, so Frosted Glass renders solid.",
                            theme,
                        ))
                        .child(
                            pill_btn("set-open-win-colors", "Open Windows Color Settings", false, theme)
                                .on_click(|_: &ClickEvent, _, cx| {
                                    cx.open_url("ms-settings:colors");
                                }),
                        ),
                    "win-transparency-off",
                    Tween::Enter,
                    6.,
                ))
            })
            .when(active_backdrop == WindowBackdrop::FrostedGlass, |d| {
                let group = choice_group(
                    "Frost intensity",
                    "How heavy the Acrylic frosted blur is.",
                    frost_btns,
                    theme,
                );
                d.child(arrive(group, "frost-group", Tween::Enter, 6.))
            })
            .when(!active_backdrop.is_default(), |d| {
                let tint = choice_group(
                    "Tint opacity",
                    "How strongly your Space theme tints the translucent chrome.",
                    opacity_btns,
                    theme,
                );
                let surface = choice_group(
                    "Surface opacity",
                    "Transparency of surfaces: sidebar tiles, address bar, drawer, and built-in pages.",
                    surface_opacity_btns,
                    theme,
                );
                d.child(arrive(tint, "tint-group", Tween::Enter, 6.))
                    .child(arrive(surface, "surface-group", Tween::Enter, 6.))
            })
        })
        .into_any_element()
}

/// Visual 3-card toolbar layout picker rendered near the top of Settings > Appearance.
pub(super) fn render_toolbar_layout_card(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> gpui::Div {
    let (active_layout, hover_expand, show_title_bar) = {
        let data = &win.controller.read(cx).data;
        (data.effective_toolbar_layout(), data.collapsed_sidebar_hover_expand, data.show_title_bar)
    };
    let options: [(ToolbarLayout, &'static str, &'static str, &'static str); 3] = [
        (
            ToolbarLayout::SingleToolbar,
            "set-layout-single",
            "grp-layout-single",
            "Single toolbar",
        ),
        (
            ToolbarLayout::MultipleToolbars,
            "set-layout-multiple",
            "grp-layout-multiple",
            "Multiple toolbars",
        ),
        (
            ToolbarLayout::CollapsedSidebar,
            "set-layout-collapsed",
            "grp-layout-collapsed",
            "Collapsed sidebar",
        ),
    ];

    let cards = options
        .into_iter()
        .map(|(layout, id, group_name, label)| {
            let selected = active_layout == layout;
            div()
                .id(id)
                .group(group_name)
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .child(render_layout_preview(layout, UiStyle::Default, selected, group_name, theme))
                .child(
                    div()
                        .id("label")
                        .text_xs()
                        .text_center()
                        .when(selected, |d| {
                            d.font_weight(FontWeight::SEMIBOLD)
                                .text_color(hex_rgba(ink(0xF5F6FA, false), 0.98))
                        })
                        .when(!selected, |d| {
                            d.text_color(hex_rgba(ink(0xA4A9B6, true), 0.92))
                                .group_hover(group_name, |s| {
                                    s.text_color(hex_rgba(ink(0xE2E5EE, false), 0.96))
                                })
                        })
                        .eased()
                        .child(label),
                )
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller
                        .update(cx, |c, cx| c.set_toolbar_layout(layout, cx));
                }))
        });

    section_card(theme)
        .child(card_title("Toolbar layout", theme))
        .child(card_note(
            "Choose how the sidebar and top bar are arranged.",
            theme,
        ))
        .child(div().flex().flex_wrap().gap(px(14.)).children(cards))
        .child(toggle_row(
            "set-show-title-bar",
            "Always show the title bar",
            "For the Single toolbar layout: keeps the bar with the page title and window buttons visible. When off, it appears when you move the pointer to the top edge.",
            show_title_bar,
            theme,
            |this, _, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.show_title_bar = !c.data.show_title_bar;
                    c.mark_dirty(cx);
                    cx.notify();
                });
            },
            cx,
        ))
        .child(toggle_row(
            "set-collapsed-hover-expand",
            "Expand collapsed sidebar on hover",
            "Hovering the compact icon rail smoothly expands the full sidebar.",
            hover_expand,
            theme,
            |this, _, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.collapsed_sidebar_hover_expand = !c.data.collapsed_sidebar_hover_expand;
                    c.mark_dirty(cx);
                    cx.notify();
                });
            },
            cx,
        ))
}

pub(super) fn render_appearance_extra_cards(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Vec<gpui::Div> {
    let (ap, ntp, cmd, space_id, space_colors, resolved) = {
        let data = &win.controller.read(cx).data;
        let active_sp = data.active_space();
        let ntp = active_sp.map(|s| s.theme.ntp).unwrap_or_default();
        let space_colors = active_sp.map(|s| s.theme.overrides).unwrap_or_default();
        (
            data.appearance.clone(),
            ntp,
            data.appearance.cmdbar.clone(),
            data.active_space_id,
            space_colors,
            resolve(data, data.active_space_id),
        )
    };
    let (pin_global, pin_idx, pin_hex_tf, cmd_ph_tf) = win
        .settings_inputs
        .as_ref()
        .map(|s| (s.pin_global_scope, s.pin_token_idx.min(10), Some(s.pin_hex.clone()), Some(s.cmdbar_placeholder.clone())))
        .unwrap_or((false, 5, None, None));

    let row_btns: Vec<_> = [
        (Some(26.0), "Compact"),
        (None, "Normal"),
        (Some(38.0), "Relaxed"),
        (Some(44.0), "Spacious"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (val, label))| {
        let active = ap.row_h.map(|v| (v - val.unwrap_or(32.0)).abs() < 0.5).unwrap_or(val.is_none());
        pill_btn(SharedString::from(format!("set-row-h-{i}")), label, active, theme).on_click(
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.appearance.row_h = val;
                    c.save_now();
                    cx.notify();
                });
            }),
        )
    })
    .collect();

    let scale_btns: Vec<_> = [
        (Some(0.85), "85%"),
        (None, "100%"),
        (Some(1.15), "115%"),
        (Some(1.30), "130%"),
        (Some(1.50), "150%"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (val, label))| {
        let active = ap
            .text_scale
            .map(|v| (v - val.unwrap_or(1.0)).abs() < 0.02)
            .unwrap_or(val.is_none());
        pill_btn(SharedString::from(format!("set-txt-sc-{i}")), label, active, theme).on_click(
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.appearance.text_scale = val;
                    c.save_now();
                    cx.notify();
                });
            }),
        )
    })
    .collect();

    let font_btns: Vec<_> = [
        (None, "System"),
        (Some("Segoe UI"), "Segoe UI"),
        (Some("Inter"), "Inter"),
        (Some("Google Sans"), "Google Sans"),
        (Some("Consolas"), "Consolas"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (val, label))| {
        let active = ap.font_family.as_deref() == val;
        pill_btn(SharedString::from(format!("set-font-{i}")), label, active, theme).on_click(
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.appearance.font_family = val.map(str::to_owned);
                    c.save_now();
                    cx.notify();
                });
            }),
        )
    })
    .collect();

    let current = arona_motion::MotionPreset::from_values(
        ap.duration_scale.unwrap_or(1.0),
        ap.reduced_motion.unwrap_or(false),
    );
    let speed_btns: Vec<_> = arona_motion::MotionPreset::ALL
    .into_iter()
    .enumerate()
    .map(|(i, preset)| {
        let active = current == Some(preset);
        pill_btn(SharedString::from(format!("set-anim-sp-{i}")), preset.label(), active, theme).on_click(
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    let ap = &mut c.data.appearance;
                    let std = preset == arona_motion::MotionPreset::Standard;
                    ap.duration_scale = (!std).then(|| preset.duration_scale());
                    ap.reduced_motion = preset.reduced().then_some(true);
                    c.save_now();
                    cx.notify();
                });
            }),
        )
    })
    .collect();

    let reduced_opt = ap.reduced_motion;
    let os_reduced = arona_core::appearance::os_prefers_reduced_motion();
    let reduced_ctrl = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            pill_btn(
                "set-red-mot-auto",
                if os_reduced { "System (On)" } else { "System (Off)" },
                reduced_opt.is_none(),
                theme,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.appearance.reduced_motion = None;
                    c.save_now();
                    cx.notify();
                });
            })),
        )
        .child(
            pill_btn("set-red-mot-off", "Off", reduced_opt == Some(false), theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.data.appearance.reduced_motion = Some(false);
                        c.save_now();
                        cx.notify();
                    });
                },
            )),
        )
        .child(
            pill_btn("set-red-mot-on", "On", reduced_opt == Some(true), theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.data.appearance.reduced_motion = Some(true);
                        c.save_now();
                        cx.notify();
                    });
                },
            )),
        );

    let ntp_toggle = |id: &'static str, label: &'static str, desc: &'static str, on: bool, set: fn(&mut arona_core::appearance::NewTabPrefs, Option<bool>)| {
        setting_row(
            label,
            desc,
            pill_btn(id, if on { "Shown" } else { "Hidden" }, on, theme).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        if let Some(sp) = c.data.active_space_mut() {
                            set(&mut sp.theme.ntp, Some(!on));
                        }
                        c.save_now();
                        cx.notify();
                    });
                },
            )),
            theme,
        )
    };

    let fav_max_btns: Vec<_> = [4u8, 8, 12, 16]
        .into_iter()
        .map(|n| {
            let cur = ntp.max_favorites.or(ap.ntp.max_favorites).unwrap_or(8);
            pill_btn(
                SharedString::from(format!("set-ntp-fav-{n}")),
                &format!("{n}"),
                cur == n,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    if let Some(sp) = c.data.active_space_mut() {
                        sp.theme.ntp.max_favorites = Some(n);
                    }
                    c.save_now();
                    cx.notify();
                });
            }))
        })
        .collect();

    let hist_max_btns: Vec<_> = [0u8, 5, 8, 12]
        .into_iter()
        .map(|n| {
            let cur = ntp.max_history.or(ap.ntp.max_history).unwrap_or(5);
            pill_btn(
                SharedString::from(format!("set-ntp-hist-{n}")),
                &if n == 0 { "None".to_owned() } else { format!("{n}") },
                cur == n,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    if let Some(sp) = c.data.active_space_mut() {
                        sp.theme.ntp.max_history = Some(n);
                    }
                    c.save_now();
                    cx.notify();
                });
            }))
        })
        .collect();

    let cmd_w_btns: Vec<_> = [(500.0, "Compact"), (620.0, "Default"), (760.0, "Wide")]
        .into_iter()
        .enumerate()
        .map(|(i, (w, label))| {
            let cur = cmd.width.unwrap_or(620.0);
            pill_btn(
                SharedString::from(format!("set-cmd-w-{i}")),
                label,
                (cur - w).abs() < 10.0,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.appearance.cmdbar.width = Some(w);
                    c.save_now();
                    cx.notify();
                });
            }))
        })
        .collect();

    let cmd_res_btns: Vec<_> = [5u8, 8, 12, 15]
        .into_iter()
        .map(|n| {
            let cur = cmd.max_results.unwrap_or(8);
            pill_btn(
                SharedString::from(format!("set-cmd-r-{n}")),
                &format!("{n}"),
                cur == n,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.appearance.cmdbar.max_results = Some(n);
                    c.save_now();
                    cx.notify();
                });
            }))
        })
        .collect();

    let sb_min_btns: Vec<_> = [(Some(160.0), "160"), (None, "180"), (Some(200.0), "200"), (Some(220.0), "220")]
        .into_iter()
        .enumerate()
        .map(|(i, (val, label))| {
            let cur = ap.sidebar_min.unwrap_or(180.0);
            let active = val.map_or(ap.sidebar_min.is_none(), |v| (cur - v).abs() < 1.0);
            pill_btn(SharedString::from(format!("set-sb-min-{i}")), label, active, theme).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.data.appearance.sidebar_min = val;
                        c.save_now();
                        cx.notify();
                    });
                }),
            )
        })
        .collect();

    let sb_max_btns: Vec<_> = [(Some(320.0), "320"), (None, "380"), (Some(420.0), "420")]
        .into_iter()
        .enumerate()
        .map(|(i, (val, label))| {
            let cur = ap.sidebar_max.unwrap_or(380.0);
            let active = val.map_or(ap.sidebar_max.is_none(), |v| (cur - v).abs() < 1.0);
            pill_btn(SharedString::from(format!("set-sb-max-{i}")), label, active, theme).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.data.appearance.sidebar_max = val;
                        c.save_now();
                        cx.notify();
                    });
                }),
            )
        })
        .collect();

    let active_pins = if pin_global { ap.colors } else { space_colors };
    let pin_token_btns: Vec<_> = PIN_TOKENS
        .iter()
        .enumerate()
        .map(|(i, (label, get, _))| {
            let pinned = get(&active_pins).is_some();
            let selected = pin_idx == i;
            let swatch = get(&active_pins).unwrap_or_else(|| resolved_pin_color(&resolved, i));
            let txt = if pinned { format!("{label}*") } else { (*label).to_owned() };
            div()
                .id(SharedString::from(format!("set-pin-tok-{i}")))
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(5.))
                .rounded_md()
                .border_1()
                .border_color(if selected {
                    hex_rgba(theme.accent, 0.9)
                } else {
                    hex_rgba(theme.border, 0.55)
                })
                .bg(hex_rgba(if selected { theme.accent } else { theme.frame_bg }, if selected { 0.18 } else { 0.6 }))
                .text_xs()
                .text_color(hex_rgba(theme.text_primary, 0.95))
                .child(
                    div()
                        .w(px(10.))
                        .h(px(10.))
                        .rounded_full()
                        .bg(hex_rgba(swatch, 1.0))
                        .border_1()
                        .border_color(hex_rgba(theme.border, 0.9)),
                )
                .child(txt)
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let tf = this.settings_inputs.as_ref().map(|s| s.pin_hex.clone());
                    if let Some(s) = this.settings_inputs.as_mut() {
                        s.pin_token_idx = i;
                    }
                    if let Some(tf) = tf {
                        let hex = format_hex_color(swatch);
                        tf.update(cx, |input, cx| input.set_text(hex, window, cx));
                    }
                    cx.notify();
                }))
        })
        .collect();

    let pin_editor_row = pin_hex_tf.map(|tf| {
        let tf_apply = tf.clone();
        let (_, get_fn, set_fn) = PIN_TOKENS[pin_idx];
        let is_pinned = get_fn(&active_pins).is_some();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().w(px(140.)).child(tf))
            .child(
                pill_btn("set-pin-apply", "Pin color", false, theme).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        let raw = tf_apply.read(cx).text().to_owned();
                        let Some(rgb) = parse_hex_color(&raw) else {
                            this.controller
                                .update(cx, |c, cx| c.show_toast("Enter hex color like #5cc8ff", cx));
                            return;
                        };
                        this.controller.update(cx, |c, cx| {
                            if pin_global {
                                *set_fn(&mut c.data.appearance.colors) = Some(rgb);
                            } else if let Some(sp) = c.data.active_space_mut() {
                                *set_fn(&mut sp.theme.overrides) = Some(rgb);
                            }
                            c.save_now();
                            cx.notify();
                        });
                    },
                )),
            )
            .when(is_pinned, |d| {
                d.child(arrive(
                    pill_btn("set-pin-clear", "Clear pin", false, theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                if pin_global {
                                    *set_fn(&mut c.data.appearance.colors) = None;
                                } else if let Some(sp) = c.data.active_space_mut() {
                                    *set_fn(&mut sp.theme.overrides) = None;
                                }
                                c.save_now();
                                cx.notify();
                            });
                        },
                    )),
                    "set-pin-clear-in",
                    Tween::Enter,
                    0.,
                ))
            })
            .when(!active_pins.is_empty(), |d| {
                d.child(arrive(
                    pill_btn("set-pin-clear-all", "Clear scope", false, theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                if pin_global {
                                    c.data.appearance.colors = ColorOverrides::default();
                                } else if let Some(sp) = c.data.active_space_mut() {
                                    sp.theme.overrides = ColorOverrides::default();
                                }
                                c.save_now();
                                cx.notify();
                            });
                        }),
                    ),
                    "set-pin-clear-all-in",
                    Tween::Enter,
                    0.,
                ))
            })
    });

    let cmd_ph_row = cmd_ph_tf.map(|tf| {
        let tf_save = tf.clone();
        let tf_reset = tf.clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(tf))
            .child(
                pill_btn("set-cmd-ph-save", "Save", false, theme).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        let text = tf_save.read(cx).text().trim().to_owned();
                        this.controller.update(cx, |c, cx| {
                            c.data.appearance.cmdbar.placeholder =
                                (!text.is_empty()).then_some(text);
                            c.save_now();
                            c.show_toast("Command Bar placeholder updated", cx);
                            cx.notify();
                        });
                    },
                )),
            )
            .when(cmd.placeholder.is_some(), |d| {
                d.child(arrive(
                    pill_btn("set-cmd-ph-reset", "Reset", false, theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            tf_reset.update(cx, |input, cx| input.set_text("", window, cx));
                            this.controller.update(cx, |c, cx| {
                                c.data.appearance.cmdbar.placeholder = None;
                                c.save_now();
                                cx.notify();
                            });
                        },
                    )),
                    "set-cmd-ph-reset-in",
                    Tween::Enter,
                    0.,
                ))
            })
    });

    vec![
        section_card(theme)
            .child(card_title("Density, typography, and motion", theme))
            .child(choice_group(
                "Row density",
                "Controls the height of sidebar tabs, folders, and menu rows.",
                row_btns,
                theme,
            ))
            .child(choice_group(
                "Sidebar min width (px)",
                "Minimum width when resizing the sidebar.",
                sb_min_btns,
                theme,
            ))
            .child(choice_group(
                "Sidebar max width (px)",
                "Maximum width when resizing the sidebar.",
                sb_max_btns,
                theme,
            ))
            .child(choice_group(
                "Text scale",
                "Scales browser chrome text and row heights proportionally.",
                scale_btns,
                theme,
            ))
            .child(choice_group(
                "UI font",
                "Font family for the browser interface.",
                font_btns,
                theme,
            ))
            .child(setting_row(
                "OLED font smoothing",
                "Uses grayscale antialiasing to prevent color fringing on OLED panels. Applies to UI immediately and websites after restart.",
                crate::theme_util::switch("set-oled-font", ap.oled_font_fix.unwrap_or(false), theme)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let next = this.controller.update(cx, |c, cx| {
                        let next = !c.data.appearance.oled_font_fix.unwrap_or(false);
                        c.data.appearance.oled_font_fix = next.then_some(true);
                        c.save_now();
                        c.show_toast(
                            if next {
                                "OLED font smoothing enabled (restart for websites)"
                            } else {
                                "OLED font smoothing disabled (restart for websites)"
                            },
                            cx,
                        );
                        cx.notify();
                        next
                    });
                    cx.set_text_rendering_mode(if next {
                        gpui::TextRenderingMode::Grayscale
                    } else {
                        gpui::TextRenderingMode::Subpixel
                    });
                })),
                theme,
            ))
            .child(choice_group(
                "Animation speed",
                "Scales springs and transitions across the interface.",
                speed_btns,
                theme,
            ))
            .child(setting_row(
                "Reduced motion",
                "Snaps springs and transitions immediately without motion.",
                reduced_ctrl,
                theme,
            ))
            .child(setting_row(
                "Smooth animations",
                "Adapt spring timing to your monitor's live refresh rate (e.g. 240 Hz, 144 Hz, 60 Hz).",
                crate::theme_util::switch("set-smooth-anim", ap.smooth_animations.unwrap_or(true), theme)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        let cur = c.data.appearance.smooth_animations.unwrap_or(true);
                        c.data.appearance.smooth_animations = Some(!cur);
                        c.save_now();
                        cx.notify();
                    });
                })),
                theme,
            )),
        section_card(theme)
            .child(card_title("New Tab Page and Command Bar", theme))
            .child(ntp_toggle(
                "set-ntp-clock",
                "New Tab clock",
                "Show the clock and date on this Space's New Tab Page.",
                ntp.show_clock.or(ap.ntp.show_clock).unwrap_or(true),
                |p, v| p.show_clock = v,
            ))
            .child(ntp_toggle(
                "set-ntp-favs",
                "New Tab favorites",
                "Show favorite tiles on this Space's New Tab Page.",
                ntp.show_favorites.or(ap.ntp.show_favorites).unwrap_or(true),
                |p, v| p.show_favorites = v,
            ))
            .child(ntp_toggle(
                "set-ntp-hist",
                "New Tab recent history",
                "Show recent history on this Space's New Tab Page.",
                ntp.show_history.or(ap.ntp.show_history).unwrap_or(true),
                |p, v| p.show_history = v,
            ))
            .child(ntp_toggle(
                "set-ntp-hint",
                "New Tab shortcut hints",
                "Show the keyboard shortcut line at the bottom.",
                ntp.show_hint.or(ap.ntp.show_hint).unwrap_or(true),
                |p, v| p.show_hint = v,
            ))
            .child(choice_group(
                "Max New Tab favorites",
                "How many favorite tiles appear on this Space's New Tab Page.",
                fav_max_btns,
                theme,
            ))
            .child(choice_group(
                "Max New Tab history items",
                "How many recent pages appear on this Space's New Tab Page.",
                hist_max_btns,
                theme,
            ))
            .child(choice_group(
                "Command Bar width",
                "Width of the floating Command Bar (Ctrl+T / Ctrl+L).",
                cmd_w_btns,
                theme,
            ))
            .child(choice_group(
                "Command Bar max results",
                "Maximum number of rows shown in the Command Bar.",
                cmd_res_btns,
                theme,
            ))
            .children(cmd_ph_row.map(|row| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(card_title("Command Bar placeholder", theme))
                    .child(card_note(
                        cmd.placeholder
                            .as_deref()
                            .unwrap_or("Default: Search tabs, URL, or > commands..."),
                        theme,
                    ))
                    .child(row)
            })),
        section_card(theme)
            .child(card_title("Advanced color pins", theme))
            .child(setting_row(
                "Pin scope",
                "Pin semantic tokens for this Space or across all Spaces (contrast-checked automatically).",
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        pill_btn("set-pin-scope-space", "This Space", !pin_global, theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(s) = this.settings_inputs.as_mut() {
                                    s.pin_global_scope = false;
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        pill_btn("set-pin-scope-global", "All Spaces", pin_global, theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(s) = this.settings_inputs.as_mut() {
                                    s.pin_global_scope = true;
                                }
                                cx.notify();
                            }),
                        ),
                    ),
                theme,
            ))
            .child(div().flex().flex_wrap().gap(px(6.)).children(pin_token_btns))
            .children(pin_editor_row),
        section_card(theme)
            .child(card_title("Preset packs and reset", theme))
            .child(setting_row(
                "Share or import pack",
                "Copy your current appearance as JSON, or import a validated pack from the clipboard.",
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        pill_btn("set-pack-export", "Copy pack JSON", false, theme).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let res = {
                                    let ctrl = this.controller.read(cx);
                                    export_pack(&ctrl.data, space_id, "Arona Pack")
                                };
                                match res {
                                    Ok(json) => {
                                        cx.write_to_clipboard(ClipboardItem::new_string(json));
                                        this.controller
                                            .update(cx, |c, cx| c.show_toast("Copied appearance pack", cx));
                                    }
                                    Err(e) => {
                                        this.controller.update(cx, |c, cx| {
                                            c.show_toast(format!("Export failed: {e}"), cx);
                                        });
                                    }
                                }
                            }),
                        ),
                    )
                    .child(
                        pill_btn("set-pack-import", "Import from clipboard", false, theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                let Some(raw) = cx.read_from_clipboard().and_then(|item| item.text())
                                else {
                                    this.controller.update(cx, |c, cx| {
                                        c.show_toast("Clipboard has no text pack", cx);
                                    });
                                    return;
                                };
                                match import_pack(&raw) {
                                    Ok(pack) => {
                                        let name = pack.name.clone();
                                        this.controller.update(cx, |c, cx| {
                                            apply_pack(&mut c.data, &pack);
                                            c.save_now();
                                            c.show_toast(format!("Applied pack: {name}"), cx);
                                            cx.notify();
                                        });
                                    }
                                    Err(err) => {
                                        this.controller
                                            .update(cx, |c, cx| c.show_toast(err, cx));
                                    }
                                }
                            }),
                        ),
                    ),
                theme,
            ))
            .child(setting_row(
                "Reset appearance",
                "Restores density, typography, motion, New Tab, Command Bar, and all colour pins to defaults.",
                pill_btn("set-app-reset-all", "Reset all", false, theme).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            reset_all(&mut c.data);
                            c.save_now();
                            c.show_toast("Appearance reset to defaults", cx);
                            cx.notify();
                        });
                    },
                )),
                theme,
            )),
    ]
}
