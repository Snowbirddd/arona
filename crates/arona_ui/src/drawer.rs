//! Right-hand spring-animated Inspector Drawer (`340px`):
//! Boost Studio (CSS/JS/Tint/Element Zapper + Userscripts), Adblock Shield,
//! Space & Profile Customizer (8 live palettes), and Library (Archive/History/Downloads).

use arona_ui_kit::motion::{Tactile as _, glide, glide_scope};
use crate::theme_util::{spx, tween};

use arona_core::url_util::display_host;
use arona_core::{BoostTint, SpaceId, SpaceTheme};
use gpui::{
    AnimationExt, AnyElement, ClickEvent, Context, Entity, InteractiveElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::*, px,
};

const DRAWER_PANEL_WIDTH: f32 = 340.0;

use crate::browser_window::BrowserWindow;
use crate::color_picker::{format_hex_color, render_color_picker, rgb_to_hsv};
use crate::state::{BrowserController, DrawerTab};
use crate::text_field::TextField;
use crate::theme_util::{
    Icon, SPACE_ICON_CHOICES, card_surface, ctrl_svg,
    hairline, hex_rgba, icon_btn, subtle_white, svg_icon_btn, text_tooltip,
    theme_color_for_target,
};

/// Persistent GPUI text inputs used inside the Inspector Drawer.
pub struct DrawerInputs {
    pub boost_css: Entity<TextField>,
    pub boost_js: Entity<TextField>,
    pub adblock_rule: Entity<TextField>,
    pub space_name: Entity<TextField>,
    pub userscript_name: Entity<TextField>,
    pub userscript_pattern: Entity<TextField>,
    pub userscript_js: Entity<TextField>,
    /// Stays while the drawer closes, so it leaves with the panel it was showing.
    last_tab: DrawerTab,
}

impl DrawerInputs {
    pub fn new(window: &mut Window, cx: &mut Context<BrowserWindow>) -> Self {
        Self {
            boost_css: cx
                .new(|cx| TextField::new("/* Custom CSS for this site */", true, window, cx)),
            boost_js: cx.new(|cx| TextField::new("// Custom JS on DOM ready", true, window, cx)),
            adblock_rule: cx.new(|cx| {
                TextField::new("||ads.example.com^ or ##.banner", false, window, cx)
            }),
            space_name: cx.new(|cx| TextField::new("Space name", false, window, cx)),
            userscript_name: cx.new(|cx| TextField::new("Script name", false, window, cx)),
            userscript_pattern: cx
                .new(|cx| TextField::new("*.example.com or *", false, window, cx)),
            userscript_js: cx.new(|cx| TextField::new("// Userscript JS", true, window, cx)),
            last_tab: DrawerTab::BoostStudio,
        }
    }

    pub fn sync_from_state(
        &self,
        controller: &Entity<BrowserController>,
        last_drawer_host: &mut Option<String>,
        last_drawer_space: &mut Option<SpaceId>,
        window: &mut Window,
        cx: &mut Context<BrowserWindow>,
    ) {
        let (cur_host, cur_space_id, boost, space_name, theme) = {
            let ctrl = controller.read(cx);
            let cur_host = ctrl.current_host();
            let cur_space_id = ctrl.data.active_space_id;
            let boost = cur_host
                .as_deref()
                .and_then(|h| ctrl.data.boost_for_host(h))
                .cloned();
            let active_space = ctrl.data.active_space();
            let space_name = active_space.map(|s| s.name.clone()).unwrap_or_default();
            let theme = active_space
                .map(|s| s.theme.clone())
                .unwrap_or_else(|| SpaceTheme::presets()[0].clone());
            (cur_host, cur_space_id, boost, space_name, theme)
        };

        for tf in [
            &self.boost_css,
            &self.boost_js,
            &self.adblock_rule,
            &self.space_name,
            &self.userscript_name,
            &self.userscript_pattern,
            &self.userscript_js,
        ] {
            tf.update(cx, |input, cx| {
                input.set_colors(
                    theme.frame_bg,
                    theme.border,
                    theme.accent,
                    theme.text_primary,
                    theme.text_muted,
                    cx,
                );
            });
        }

        if *last_drawer_host != cur_host {
            *last_drawer_host = cur_host;
            let css = boost.as_ref().map(|b| b.css.clone()).unwrap_or_default();
            let js = boost.as_ref().map(|b| b.js.clone()).unwrap_or_default();
            self.boost_css
                .update(cx, |tf, cx| tf.set_text(css, window, cx));
            self.boost_js
                .update(cx, |tf, cx| tf.set_text(js, window, cx));
        }

        if *last_drawer_space != Some(cur_space_id) {
            *last_drawer_space = Some(cur_space_id);
            self.space_name
                .update(cx, |tf, cx| tf.set_text(space_name, window, cx));
        }
    }
}

pub fn render_drawer(
    win: &mut BrowserWindow,
    drawer_w: f32,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    if drawer_w <= 2.0 {
        return div().w(px(0.)).h_full().overflow_hidden().into_any_element();
    }

    win.ensure_drawer_inputs(window, cx);
    if let Some(inputs) = &win.drawer_inputs {
        inputs.sync_from_state(
            &win.controller,
            &mut win.last_drawer_host,
            &mut win.last_drawer_space,
            window,
            cx,
        );
    }

    let (active_tab, theme) = {
        let ctrl = win.controller.read(cx);
        let theme = ctrl
            .data
            .active_space()
            .map(|s| s.theme.clone())
            .unwrap_or_else(|| SpaceTheme::presets()[0].clone());
        (ctrl.active_drawer, theme)
    };
    let active_tab = win.drawer_inputs.as_mut().map_or(DrawerTab::BoostStudio, |inputs| {
        inputs.last_tab = active_tab.unwrap_or(inputs.last_tab);
        inputs.last_tab
    });
    let hover_bg = subtle_white(0.08);
    // Finger-size tap targets on touch; phones get the full width so inputs aren't squeezed.
    let (touch, panel_w) = (win.touch_ui, if win.compact_ui { drawer_w } else { DRAWER_PANEL_WIDTH });
    let tip = |label: &'static str| text_tooltip(label, theme.sidebar_bg, theme.text_primary);

    let make_tab_btn = |id: &'static str,
                        label: &'static str,
                        tooltip_text: &'static str,
                        tab: DrawerTab,
                        cx: &mut Context<BrowserWindow>| {
        let is_cur = active_tab == tab;
        div()
            .id(id)
            .px(px(8.))
            .py(px(if touch { 11. } else { 5. }))
            .rounded_md()
            .text_xs()
            .tooltip(tip(tooltip_text))
            .when(is_cur, |d| {
                d.bg(hex_rgba(theme.accent, 0.24))
                    .text_color(hex_rgba(theme.text_primary, 1.0))
            })
            .when(!is_cur, |d| {
                d.text_color(hex_rgba(theme.text_muted, 1.0))
                    .hover(move |s| s.bg(hover_bg))
            })
            .child(label)
            .tactile()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.active_drawer = Some(tab);
                    cx.notify();
                });
            }))
    };

    let tab_space = make_tab_btn("dr-tab-space", "Space", "Space Theme & Icon", DrawerTab::SpaceTheme, cx);
    let tab_boost = make_tab_btn("dr-tab-boost", "Boost", "Boost Studio (Ctrl+B)", DrawerTab::BoostStudio, cx);
    let tab_shield = make_tab_btn("dr-tab-shield", "Shield", "Adblock Shield", DrawerTab::Adblock, cx);
    let tab_lib = make_tab_btn("dr-tab-lib", "Library", "History & Downloads", DrawerTab::Library, cx);
    let tab_settings = svg_icon_btn(
        "dr-open-settings",
        Icon::Settings,
        14.0,
        hex_rgba(theme.text_muted, 1.0),
        hover_bg,
    )
    .when(touch, |d| d.size(px(40.)))
    .tooltip(tip("Open Settings Page (Ctrl+,)"))
    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
        this.controller
            .update(cx, |c, cx| c.open_settings_page(None, cx));
    }));

    let body = match active_tab {
        DrawerTab::BoostStudio => render_boost_panel(win, &theme, cx),
        DrawerTab::Adblock => render_adblock_panel(win, &theme, cx),
        DrawerTab::SpaceTheme => render_space_panel(win, &theme, cx),
        DrawerTab::Library => render_library_panel(win, &theme, cx),
    };
    let drawer_alpha = ((drawer_w - 24.0) / (DRAWER_PANEL_WIDTH * 0.45)).clamp(0.0, 1.0);
    let drawer_bg_alpha = crate::theme_util::surface_alphas().2;

    div()
        .w(px(drawer_w))
        .h_full()
        .bg(hex_rgba(theme.sidebar_bg, drawer_bg_alpha))
        .border_l_1()
        .border_color(hex_rgba(theme.border, 0.8))
        .overflow_hidden()
        .child(
            div()
                .w(px(panel_w))
                .h_full()
                .flex()
                .flex_col()
                .opacity(drawer_alpha)
                .when(drawer_alpha < 0.02, |d| d.invisible())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(14.))
                        .py(px(10.))
                        .border_b_1()
                        .border_color(hex_rgba(theme.border, 0.5))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(tab_space)
                                .child(tab_boost)
                                .child(tab_shield)
                                .child(tab_lib)
                                .child(tab_settings),
                        )
                        .child(
                            svg_icon_btn(
                                "dr-close",
                                Icon::CloseWindow,
                                14.0,
                                hex_rgba(theme.text_muted, 1.0),
                                hover_bg,
                            )
                            .when(touch, |d| d.size(px(40.)))
                            .tooltip(tip("Close Panel (Esc)"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    c.active_drawer = None;
                                    cx.notify();
                                });
                            })),
                        ),
                )
                .child(
                    div()
                        .id("drawer-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .p(px(14.))
                        .gap(px(14.))
                        .overflow_y_scroll()
                        .child(body)
                        .with_animation(
                            SharedString::from(format!("dr-tab-fade-{active_tab:?}")),
                            tween(arona_motion::Tween::Quick),
                            |el, delta| el.opacity(0.4 + 0.6 * delta.clamp(0.0, 1.0)),
                        ),
                ),
        )
        .into_any_element()
}

/// Saves Boost Studio visual overrides for `host` and applies them live to the active tab.
fn set_boost_visual(
    this: &mut BrowserWindow,
    host: &str,
    visual: arona_core::BoostVisual,
    cx: &mut Context<BrowserWindow>,
) {
    this.controller.update(cx, |c, cx| {
        c.data.set_boost_visual(host, visual);
        c.apply_boost_live_to_active_tab();
        c.save_now();
        cx.notify();
    });
}

/// Small pill button used by the Boost visual controls.
fn boost_pill(id: SharedString, label: SharedString, active: bool, theme: &SpaceTheme) -> gpui::Stateful<gpui::Div> {
    let hover_bg = subtle_white(0.08);
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .text_xs()
        .border_1()
        .border_color(hex_rgba(theme.accent, if active { 0.9 } else { 0.0 }))
        .when(active, |d| d.bg(hex_rgba(theme.accent, 0.28)))
        .when(!active, |d| {
            d.bg(hex_rgba(theme.frame_bg, 0.7))
                .hover(move |s| s.bg(hover_bg))
        })
        .tactile()
        .child(label)
}

/// Stepped slider: a row of clickable segments from `min` to `max`, filled up to `value`
/// (same flush-segment pattern as the colour picker's hue bar).
#[allow(clippy::too_many_arguments)]
fn boost_step_slider(
    id: &'static str,
    label: &'static str,
    unit: &'static str,
    value: i32,
    (min, max, step): (i32, i32, i32),
    host: &str,
    visual: &arona_core::BoostVisual,
    set: fn(&mut arona_core::BoostVisual, i32),
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> gpui::Div {
    let segments: Vec<_> = (0..=(max - min) / step)
        .map(|k| {
            let v = min + k * step;
            let filled = v <= value;
            let host = host.to_owned();
            let visual = visual.clone();
            div()
                .id(SharedString::from(format!("{id}-{k}")))
                .flex_1()
                .h(px(12.))
                .bg(if v == value {
                    hex_rgba(theme.accent, 1.0)
                } else if filled {
                    hex_rgba(theme.accent, 0.45)
                } else {
                    hex_rgba(theme.frame_bg, 0.8)
                })
                .hover(|s| s.bg(subtle_white(0.3)))
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let mut nv = visual.clone();
                    set(&mut nv, v);
                    set_boost_visual(this, &host, nv, cx);
                }))
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .justify_between()
                .text_xs()
                .text_color(hex_rgba(theme.text_muted, 1.0))
                .child(label)
                .child(SharedString::from(format!("{value}{unit}"))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .w_full()
                .gap(px(1.))
                .rounded_md()
                .overflow_hidden()
                .children(segments),
        )
}

/// Boost Studio "visual" mode: font family, page scale, custom hue/saturation/brightness, reset.
fn render_boost_visual(
    host: &str,
    visual: &arona_core::BoostVisual,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> gpui::Div {
    let font_btns: Vec<_> = std::iter::once(None)
        .chain(arona_core::BoostVisual::FONTS.iter().map(|f| Some(*f)))
        .enumerate()
        .map(|(i, font)| {
            let active = visual.font_family.as_deref() == font;
            let host = host.to_owned();
            let visual = visual.clone();
            boost_pill(
                SharedString::from(format!("boost-font-{i}")),
                SharedString::from(font.unwrap_or("Default")),
                active,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let mut nv = visual.clone();
                nv.font_family = font.map(str::to_owned);
                set_boost_visual(this, &host, nv, cx);
            }))
        })
        .collect();

    let reset_host = host.to_owned();
    let muted = hex_rgba(theme.text_muted, 1.0);
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_xs().text_color(muted).child("Visual"))
                .child(
                    boost_pill("boost-visual-reset".into(), "Reset visual".into(), false, theme)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            set_boost_visual(this, &reset_host, Default::default(), cx);
                        })),
                ),
        )
        .child(div().text_xs().text_color(muted).child("Font"))
        .child(div().flex().flex_wrap().gap_1().children(font_btns))
        .child(boost_step_slider(
            "boost-scale", "Text scale", "%", visual.font_scale_pct as i32, (80, 150, 5),
            host, visual, |v, x| v.font_scale_pct = x as u16, theme, cx,
        ))
        .child(boost_step_slider(
            "boost-hue", "Hue", "°", visual.hue_deg as i32, (-180, 180, 15),
            host, visual, |v, x| v.hue_deg = x as i16, theme, cx,
        ))
        .child(boost_step_slider(
            "boost-sat", "Saturation", "%", visual.saturation_pct as i32, (0, 200, 10),
            host, visual, |v, x| v.saturation_pct = x as u16, theme, cx,
        ))
        .child(boost_step_slider(
            "boost-bright", "Brightness", "%", visual.brightness_pct as i32, (50, 150, 5),
            host, visual, |v, x| v.brightness_pct = x as u16, theme, cx,
        ))
}

fn render_boost_panel(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let inputs = win
        .drawer_inputs
        .as_ref()
        .expect("drawer_inputs initialized");
    let boost_css = inputs.boost_css.clone();
    let boost_js = inputs.boost_js.clone();
    let boost_css_toggle = boost_css.clone();
    let boost_js_toggle = boost_js.clone();
    let boost_css_apply = boost_css.clone();
    let boost_js_apply = boost_js.clone();
    let userscript_name = inputs.userscript_name.clone();
    let userscript_pattern = inputs.userscript_pattern.clone();
    let userscript_js = inputs.userscript_js.clone();
    let userscript_name_add = userscript_name.clone();
    let userscript_pattern_add = userscript_pattern.clone();
    let userscript_js_add = userscript_js.clone();

    let ctrl = win.controller.read(cx);
    let host = ctrl
        .current_host()
        .map(|h| h.strip_prefix("www.").unwrap_or(&h).to_owned())
        .unwrap_or_else(|| "No active site".to_owned());
    let boost = ctrl.data.boost_for_host(&host).cloned();
    let boost_enabled = boost.as_ref().map(|b| b.enabled).unwrap_or(true);
    let cur_tint = boost.as_ref().map(|b| b.tint).unwrap_or(BoostTint::None);
    let cur_visual = boost.as_ref().map(|b| b.visual.clone()).unwrap_or_default();
    let zapped = boost
        .as_ref()
        .map(|b| b.zapped_selectors.clone())
        .unwrap_or_default();
    let zap_active = ctrl.zap_mode_active;
    let userscripts = ctrl.data.userscripts.clone();
    let menu_cmds: Vec<_> = ctrl
        .data
        .active_tab_id()
        .map(|tid| ctrl.userscript_runtime.menu_for(tid).cloned().collect())
        .unwrap_or_default();
    let hover_bg = subtle_white(0.08);

    let tint_btns: Vec<_> = BoostTint::ALL
        .iter()
        .enumerate()
        .map(|(i, &tint)| {
            let active = tint == cur_tint;
            let host_clone = host.clone();
            let boost_css_tint = boost_css.clone();
            let boost_js_tint = boost_js.clone();
            boost_pill(SharedString::from(format!("tint-{i}")), tint.label().into(), active, theme)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let css = boost_css_tint.read(cx).text().to_owned();
                    let js = boost_js_tint.read(cx).text().to_owned();
                    this.controller.update(cx, |c, cx| {
                        c.save_boost_and_apply(host_clone.clone(), true, css, js, tint, cx);
                    });
                }))
        })
        .collect();

    let zap_chips: Vec<_> = zapped
        .iter()
        .enumerate()
        .map(|(i, sel)| {
            let sel_clone = sel.clone();
            let host_clone = host.clone();
            let chip = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.))
                .px(px(10.))
                .py(px(6.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.8))
                .text_xs()
                .child(div().truncate().child(SharedString::from(sel.clone())))
                .child(
                    icon_btn(
                        SharedString::from(format!("unzap-{i}")),
                        "Restore",
                        hover_bg,
                    )
                    .text_color(hex_rgba(theme.accent, 1.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.data.remove_zapped_selector(&host_clone, &sel_clone);
                            c.apply_boost_live_to_active_tab();
                            c.save_now();
                            cx.notify();
                        });
                    })),
                );
            glide(SharedString::from(format!("zap-{sel}")), chip)
        })
        .collect();

    let script_rows: Vec<_> = userscripts
        .iter()
        .enumerate()
        .map(|(i, us)| {
            let uid = us.id;
            let row = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.))
                .px(px(10.))
                .py(px(6.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.7))
                .text_xs()
                .child(
                    div()
                        .overflow_hidden()
                        .child(SharedString::from(format!("{} ({})", us.name, us.host_pattern))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            crate::theme_util::switch(
                                SharedString::from(format!("us-toggle-{i}")),
                                us.enabled,
                                &theme,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    if let Some(u) = c.data.userscripts.iter_mut().find(|x| x.id == uid) {
                                        u.enabled = !u.enabled;
                                    }
                                    c.apply_boost_live_to_active_tab();
                                    c.save_now();
                                    cx.notify();
                                });
                            })),
                        )
                        .child(
                            icon_btn(SharedString::from(format!("us-del-{i}")), ctrl_svg(Icon::Close, 12., hex_rgba(theme.text_primary, 0.85)), hover_bg)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.data.userscripts.retain(|x| x.id != uid);
                                        c.userscript_runtime.forget(uid);
                                        arona_core::store::remove_userscript_code(&c.store_path, uid);
                                        c.apply_boost_live_to_active_tab();
                                        c.save_now();
                                        cx.notify();
                                    });
                                })),
                        ),
                );
            glide(("us-row", uid.0.as_u64_pair().0), row)
        })
        .collect();

    let menu_rows: Vec<_> = menu_cmds
        .into_iter()
        .enumerate()
        .map(|(i, cmd)| {
            icon_btn(
                SharedString::from(format!("us-menu-{i}")),
                SharedString::from(cmd.label.clone()),
                hover_bg,
            )
            .justify_start()
            .bg(hex_rgba(theme.surface_bg, 0.85))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, _| {
                    if let Some(js) = c.userscript_runtime.menu_js(&cmd) {
                        c.engine.execute_script(cmd.tab_id, &js);
                    }
                });
            }))
        })
        .collect();

    let host_for_toggle = host.clone();
    let host_for_apply = host.clone();

    let top = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            card_surface(theme.surface_bg, theme.border)
                .rounded_xl()
                .p(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Active Host"))
                        .child(div().text_sm().child(SharedString::from(host.clone()))),
                )
                .child(
                    icon_btn(
                        "boost-enable-toggle",
                        if boost_enabled { "Enabled" } else { "Paused" },
                        hover_bg,
                    )
                    .bg(hex_rgba(
                        if boost_enabled { theme.accent } else { theme.frame_bg },
                        0.28,
                    ))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let css = boost_css_toggle.read(cx).text().to_owned();
                        let js = boost_js_toggle.read(cx).text().to_owned();
                        this.controller.update(cx, |c, cx| {
                            c.save_boost_and_apply(
                                host_for_toggle.clone(),
                                !boost_enabled,
                                css,
                                js,
                                cur_tint,
                                cx,
                            );
                        });
                    })),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Tint Filter"))
                .child(div().flex().flex_wrap().gap_1().children(tint_btns)),
        )
        .child(render_boost_visual(&host, &cur_visual, theme, cx))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .id("boost-zap-btn")
                        .flex()
                        .items_center()
                        .justify_center()
                        .py_1p5()
                        .rounded_lg()
                        .bg(if zap_active {
                            hex_rgba(0xec4899, 0.35)
                        } else {
                            hex_rgba(theme.accent, 0.22)
                        })
                        .border_1()
                        .border_color(if zap_active {
                            hex_rgba(0xec4899, 0.9)
                        } else {
                            hex_rgba(theme.accent, 0.7)
                        })
                        .text_xs()
                        .child(if zap_active {
                            "Zap Active — Click Page Elements (Esc to Exit)"
                        } else {
                            "Zap Page Elements"
                        })
                        .tactile()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.toggle_zap_mode(cx));
                        })),
                )
                .children(zap_chips),
        );
    // Everything below a list slides as one block; lists inside it glide in a scope of their own.
    let rest = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Custom CSS"))
                .child(boost_css),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Custom JS"))
                .child(boost_js),
        )
        .child(
            div()
                .id("boost-apply-btn")
                .flex()
                .items_center()
                .justify_center()
                .py_1p5()
                .rounded_lg()
                .bg(hex_rgba(theme.accent, 0.3))
                .border_1()
                .border_color(hex_rgba(theme.accent, 0.9))
                .text_xs()
                .hover(|s| s.bg(hex_rgba(theme.accent, 0.45)))
                .child("Apply Boost Live")
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let css = boost_css_apply.read(cx).text().to_owned();
                    let js = boost_js_apply.read(cx).text().to_owned();
                    this.controller.update(cx, |c, cx| {
                        c.save_boost_and_apply(host_for_apply.clone(), true, css, js, cur_tint, cx);
                    });
                })),
        )
        .child(hairline(theme.border))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Userscripts"))
                .child(userscript_name)
                .child(userscript_pattern)
                .child(userscript_js)
                .child(
                    icon_btn("us-add-btn", "+ Save Userscript", hex_rgba(theme.accent, 0.25))
                        .bg(hex_rgba(theme.surface_bg, 0.9))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let name = userscript_name_add.read(cx).text().to_owned();
                            let pat = userscript_pattern_add.read(cx).text().to_owned();
                            let js = userscript_js_add.read(cx).text().to_owned();
                            if !js.trim().is_empty() {
                                let label = if name.trim().is_empty() {
                                    arona_core::userscript::parse_metadata(&js)
                                        .map(|m| m.name)
                                        .filter(|n| !n.is_empty())
                                        .unwrap_or_else(|| "Userscript".to_owned())
                                } else {
                                    name
                                };
                                this.controller.update(cx, |c, cx| {
                                    c.add_userscript(label, pat, js, cx);
                                });
                            }
                        })),
                )
                .children(script_rows)
                .when(!menu_rows.is_empty(), |d| {
                    d.child(glide(
                        "us-menu",
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .pt_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(hex_rgba(theme.text_muted, 1.0))
                                    .child("Script Actions"),
                            )
                            .children(menu_rows),
                    ))
                }),
        );
    let rest = glide("dr-boost-rest", div().child(glide_scope("dr-boost-below", rest)));
    glide_scope("dr-boost", top.child(rest)).into_any_element()
}

fn render_adblock_panel(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let adblock_rule = win
        .drawer_inputs
        .as_ref()
        .expect("drawer_inputs initialized")
        .adblock_rule
        .clone();
    let adblock_rule_add = adblock_rule.clone();

    let ctrl = win.controller.read(cx);
    let profile_enabled = ctrl.data.active_profile().adblock_enabled;
    let host = ctrl
        .current_host()
        .map(|h| h.strip_prefix("www.").unwrap_or(&h).to_owned())
        .unwrap_or_else(|| "No active site".to_owned());
    let site_allowlisted = ctrl.adblock.read().is_host_allowlisted(&host);
    let total_blocked = ctrl.adblock.read().blocked_count();
    let custom_rules = ctrl.data.adblock_rules.clone();
    let blocked_log: Vec<(String, String)> = ctrl.recent_blocked.iter().cloned().collect();
    let hover_bg = subtle_white(0.08);

    let rule_rows: Vec<_> = custom_rules
        .iter()
        .enumerate()
        .map(|(i, rule)| {
            let row = div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(10.))
                .py(px(6.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.75))
                .text_xs()
                .child(div().truncate().child(SharedString::from(rule.clone())))
                .child(
                    icon_btn(SharedString::from(format!("ab-del-{i}")), ctrl_svg(Icon::Close, 12., hex_rgba(theme.text_primary, 0.85)), hover_bg).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                if i < c.data.adblock_rules.len() {
                                    c.data.adblock_rules.remove(i);
                                    c.sync_adblock_to_engine(cx);
                                    c.apply_boost_live_to_active_tab();
                                    c.save_now();
                                    cx.notify();
                                }
                            });
                        }),
                    ),
                );
            glide(SharedString::from(rule.clone()), row)
        })
        .collect();

    let log_rows: Vec<_> = blocked_log
        .into_iter()
        .map(|(req, page)| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(10.))
                .py(px(6.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.55))
                .text_xs()
                .child(div().truncate().child(SharedString::from(req)))
                .child(
                    div()
                        .text_color(hex_rgba(theme.text_muted, 0.8))
                        .child(SharedString::from(page)),
                )
        })
        .collect();

    let top = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            card_surface(theme.surface_bg, theme.border)
                .rounded_xl()
                .p(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_sm().child("Built-in Rust Shield"))
                        .child(
                            div()
                                .text_xs()
                                .text_color(hex_rgba(theme.text_muted, 1.0))
                                .child(format!("{total_blocked} trackers/ads blocked")),
                        ),
                )
                .child(
                    crate::theme_util::switch("ab-global-toggle", profile_enabled, &theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            let pid = c.data.active_profile().id;
                            if let Some(p) = c.data.profile_mut(pid) {
                                p.adblock_enabled = !p.adblock_enabled;
                            }
                            c.sync_adblock_to_engine(cx);
                            c.apply_boost_live_to_active_tab();
                            c.save_now();
                            cx.notify();
                        });
                    })),
                ),
        )
        .child(
            card_surface(theme.surface_bg, theme.border)
                .rounded_xl()
                .p(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Current Site"))
                        .child(div().text_xs().child(SharedString::from(host))),
                )
                .child(
                    icon_btn(
                        "ab-site-toggle",
                        if site_allowlisted { "Allowlisted" } else { "Protected" },
                        hover_bg,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.toggle_adblock_for_current_site(cx));
                    })),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Add Custom Rule"))
                .child(adblock_rule)
                .child(
                    icon_btn("ab-add-rule", "+ Add Filter Rule", hex_rgba(theme.accent, 0.25))
                        .bg(hex_rgba(theme.surface_bg, 0.9))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let rule = adblock_rule_add.read(cx).text().trim().to_owned();
                            if !rule.is_empty() {
                                adblock_rule_add.update(cx, |tf, cx| tf.set_text("", window, cx));
                                this.controller.update(cx, |c, cx| {
                                    c.add_adblock_rule(rule, cx);
                                });
                            }
                        })),
                )
                .children(rule_rows),
        );
    let rest = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(hairline(theme.border))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Recent Blocked Requests"))
                .children(log_rows),
        );
    glide_scope("dr-shield", top.child(glide("dr-shield-rest", rest))).into_any_element()
}

fn render_space_panel(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let space_name = win
        .drawer_inputs
        .as_ref()
        .expect("drawer_inputs initialized")
        .space_name
        .clone();
    let space_name_save = space_name.clone();

    let (space_id, can_delete) = {
        let ctrl = win.controller.read(cx);
        (
            ctrl.data.active_space().map(|s| s.id),
            ctrl.data.spaces.len() > 1,
        )
    };
    let hover_bg = subtle_white(0.08);
    let (presets, labels) = {
        let data = &win.controller.read(cx).data;
        let presets = data.theme_choices(theme);
        let labels: Vec<String> = presets.iter().map(|t| data.theme_label(&t.name)).collect();
        (presets, labels)
    };

    let swatches: Vec<_> = presets
        .into_iter()
        .enumerate()
        .map(|(i, preset)| {
            let is_cur = preset.name == theme.name;
            let p_clone = preset.clone();
            div()
                .id(SharedString::from(format!("swatch-{i}")))
                .flex()
                .items_center()
                .gap_1p5()
                .px(px(10.))
                .py(px(6.))
                .rounded_lg()
                .bg(hex_rgba(preset.sidebar_bg, 0.95))
                .border_1()
                .border_color(if is_cur {
                    hex_rgba(preset.accent, 1.0)
                } else {
                    hex_rgba(preset.border, 0.7)
                })
                .text_color(hex_rgba(preset.text_primary, 1.0))
                .child(div().w(px(10.)).h(px(10.)).rounded_full().bg(hex_rgba(preset.accent, 1.0)))
                .child(div().text_xs().child(SharedString::from(labels[i].clone())))
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let rgb = theme_color_for_target(&p_clone, this.color_picker_target);
                    this.color_picker_hsv = rgb_to_hsv(rgb);
                    this.color_hex_input.update(cx, |tf, cx| {
                        tf.set_text(format_hex_color(rgb), window, cx);
                    });
                    this.controller.update(cx, |c, cx| {
                        c.set_active_space_theme(p_clone.clone(), cx);
                    });
                }))
        })
        .collect();

    let icon_btns: Vec<_> = SPACE_ICON_CHOICES
        .iter()
        .enumerate()
        .map(|(i, &glyph)| {
            icon_btn(SharedString::from(format!("sp-icon-{i}")), glyph, hover_bg)
                .bg(hex_rgba(theme.frame_bg, 0.8))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        if let Some(sp) = c.data.active_space_mut() {
                            sp.icon = glyph.to_owned();
                        }
                        c.save_now();
                        cx.notify();
                    });
                }))
        })
        .collect();

    let active_target = win.color_picker_target;
    let current_rgb = theme_color_for_target(theme, active_target);
    let color_picker_el = render_color_picker(
        "dr-cp",
        active_target,
        current_rgb,
        win.color_picker_hsv,
        &win.color_hex_input,
        theme,
        move |target, this: &mut BrowserWindow, window, cx| {
            this.color_picker_target = target;
            let rgb = {
                let ctrl = this.controller.read(cx);
                let t = ctrl
                    .data
                    .active_space()
                    .map(|s| s.theme.clone())
                    .unwrap_or_else(|| SpaceTheme::presets()[0].clone());
                theme_color_for_target(&t, target)
            };
            this.color_picker_hsv = rgb_to_hsv(rgb);
            this.color_hex_input.update(cx, |tf, cx| {
                tf.set_text(format_hex_color(rgb), window, cx);
            });
            cx.notify();
        },
        move |hsv, rgb, this: &mut BrowserWindow, window, cx| {
            let target = this.color_picker_target;
            this.color_picker_hsv = hsv;
            this.color_hex_input.update(cx, |tf, cx| {
                tf.set_text(format_hex_color(rgb), window, cx);
            });
            this.controller.update(cx, |c, cx| {
                c.set_active_space_color(target, rgb, cx);
            });
        },
        cx,
    );

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Space Name & Icon"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(div().flex_1().child(space_name))
                        .child(
                            icon_btn("sp-save-name", "Save", hex_rgba(theme.accent, 0.3))
                                .h(spx(34.))
                                .bg(hex_rgba(theme.surface_bg, 0.9))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let name = space_name_save.read(cx).text().trim().to_owned();
                                    if !name.is_empty()
                                        && let Some(sid) = space_id
                                    {
                                        this.controller.update(cx, |c, cx| {
                                            if let Some(sp) = c.data.spaces.iter_mut().find(|s| s.id == sid) {
                                                sp.name = name;
                                            }
                                            c.save_now();
                                            c.show_toast("Space name saved", cx);
                                        });
                                    }
                                })),
                        ),
                )
                .child(div().flex().flex_wrap().gap(px(6.)).children(icon_btns)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Theme"))
                .child(div().flex().flex_wrap().gap(px(6.)).children(swatches)),
        )
        .child(hairline(theme.border))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_xs()
                        .text_color(hex_rgba(theme.text_muted, 1.0))
                        .child("Custom Colors"),
                )
                .child(color_picker_el),
        )
        .when(can_delete, |d| {
            d.when_some(space_id, |d, sid| {
                d.child(hairline(theme.border)).child(
                    div()
                        .id("dr-delete-space")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w_full()
                        .h(spx(32.))
                        .rounded_lg()
                        .bg(hex_rgba(0xef4444, 0.14))
                        .border_1()
                        .border_color(hex_rgba(0xef4444, 0.35))
                        .text_xs()
                        .text_color(hex_rgba(0xfca5a5, 1.0))
                        .hover(|s| s.bg(hex_rgba(0xef4444, 0.26)))
                        .gap(px(6.))
                        .child(ctrl_svg(Icon::Close, 12.0, hex_rgba(0xfca5a5, 1.0)))
                        .child("Remove Space")
                        .tactile()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.delete_space(sid, cx));
                        })),
                )
            })
        })
        .into_any_element()
}

fn render_library_panel(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let ctrl = win.controller.read(cx);
    let history: Vec<_> = ctrl.data.history.iter().rev().take(40).cloned().collect();
    let downloads: Vec<_> = ctrl.data.downloads.iter().rev().take(15).cloned().collect();
    let hover_bg = subtle_white(0.08);

    let hist_rows: Vec<_> = history
        .into_iter()
        .map(|item| {
            let url = item.url.clone();
            let id = SharedString::from(format!("{} {url}", item.visited_at.timestamp_micros()));
            let row = div()
                .id("lib-hist")
                .flex()
                .items_center()
                .justify_between()
                .px(px(10.))
                .py(px(6.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.6))
                .hover(move |s| s.bg(hover_bg))
                .text_xs()
                .child(
                    div().truncate().child(SharedString::from(if item.title.is_empty() {
                        display_host(&item.url)
                    } else {
                        item.title
                    })),
                )
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller
                        .update(cx, |c, cx| c.open_url_in_new_tab(url.clone(), true, cx));
                }));
            glide(id, div().child(row))
        })
        .collect();

    let dl_rows: Vec<_> = downloads
        .into_iter()
        .map(|dl| {
            let row = div()
                .px(px(10.))
                .py(px(6.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.6))
                .text_xs()
                .child(SharedString::from(dl.filename));
            glide(("lib-dl", dl.id.as_u64_pair().0), row)
        })
        .collect();

    let top = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Recent History"))
                        .child(
                            icon_btn("lib-all-hist", "Show all history (Ctrl+H)", hover_bg)
                                .text_color(hex_rgba(theme.accent, 1.0))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| c.open_history_page(cx));
                                })),
                        )
                        .child(
                            icon_btn("lib-clear-hist", "Clear", hover_bg).on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.data.history.clear();
                                        c.save_now();
                                        cx.notify();
                                    });
                                },
                            )),
                        ),
                )
                .children(hist_rows),
        );
    let rest = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(hairline(theme.border))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(hex_rgba(theme.text_muted, 1.0)).child("Downloads"))
                        .child(
                            icon_btn("lib-open-downloads", "Open Page (Ctrl+J)", hover_bg)
                                .text_color(hex_rgba(theme.accent, 1.0))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| c.open_downloads_page(cx));
                                })),
                        ),
                )
                .children(dl_rows),
        );
    let rest = glide("dr-lib-rest", div().child(glide_scope("dr-lib-downloads", rest)));
    glide_scope("dr-lib", top.child(rest)).into_any_element()
}
