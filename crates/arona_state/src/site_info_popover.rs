//! Floating Site Info & Permissions popover (`WindowKind::PopUp`) rendered above WebView2.

use arona_ui_kit::motion::{Tactile as _, arrive, glide, glide_scope, leave};
use crate::theme_util::ts;
use crate::theme_util::spx;
use std::time::{Duration, Instant};

use arona_core::url_util::{display_host, extract_host, is_web_url};
use arona_core::{PermissionDecision, SitePermissionKind, SpaceTheme, TabId};
use gpui::{
    AnyElement, App, AppContext, Bounds, ClickEvent, Context, Entity,
    FocusHandle, Focusable, FontWeight, InteractiveElement, KeyDownEvent, MouseButton,
    ParentElement, Pixels, Point, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, WindowHandle, div, point, prelude::*, px, size, transparent_black,
};

use crate::state::BrowserController;
use crate::theme_util::{
    Icon, ctrl_svg, hairline, hex_rgba, orbit_floating_glass,
    subtle_white,
};

const POPOVER_OUTER_PAD: f32 = 10.0;
const POPOVER_WIDTH: f32 = 356.0;
const POPOVER_WEB_HEIGHT: f32 = 572.0;
const POPOVER_INTERNAL_HEIGHT: f32 = 184.0;

use crate::theme_util::{
    linear_card, linear_ctrl, linear_rail,
    clamp_bounds_to_display, popup_window_options,
};

pub const EMERALD: u32 = 0x34D399;
pub const AMBER: u32 = 0xFBBF24;
pub const ROSE: u32 = 0xF87171;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SecurityState {
    Secure,
    Internal,
    Insecure,
}

fn classify_security(url: &str) -> SecurityState {
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("https://") {
        SecurityState::Secure
    } else if lower.starts_with("arona://") {
        SecurityState::Internal
    } else {
        SecurityState::Insecure
    }
}

fn popover_dimensions(url: &str) -> (f32, f32) {
    let trimmed = url.trim();
    let has_web_host =
        is_web_url(trimmed) && extract_host(trimmed).is_some_and(|h| !h.is_empty());
    let w = POPOVER_WIDTH + POPOVER_OUTER_PAD * 2.0;
    let h = if has_web_host {
        POPOVER_WEB_HEIGHT
    } else {
        POPOVER_INTERNAL_HEIGHT
    };
    (w * ts(), h * ts())
}

/// Opens the floating Site Info & Permissions popover (`WindowKind::PopUp`) anchored near
/// window-relative `anchor_origin` (offset by `main_window_bounds.origin` and clamped to
/// `main_display_bounds`).
pub fn open_site_info_popover(
    controller: Entity<BrowserController>,
    tab_id: TabId,
    url: String,
    anchor_origin: Point<Pixels>,
    cx: &mut App,
) -> gpui::Result<WindowHandle<SiteInfoWindow>> {
    let (display_id, anchor_bounds, display_bounds) = {
        let ctrl = controller.read(cx);
        (
            ctrl.main_display_id,
            ctrl.main_window_bounds,
            ctrl.main_display_bounds,
        )
    };

    let (win_w, win_h) = popover_dimensions(&url);
    let bounds = if let Some(parent_bounds) = anchor_bounds {
        let offset = px(POPOVER_OUTER_PAD - 2.0);
        let x = parent_bounds.origin.x + anchor_origin.x - offset;
        let y = parent_bounds.origin.y + anchor_origin.y - offset + px(6.0);
        clamp_bounds_to_display(
            Bounds {
                origin: point(x, y),
                size: size(px(win_w), px(win_h)),
            },
            display_bounds,
        )
    } else {
        Bounds::centered(display_id, size(px(win_w), px(win_h)), cx)
    };

    let options = popup_window_options(bounds, display_id);

    cx.open_window(options, move |window, cx| {
        crate::popup_frame::strip_popup_window_frame(window);
        cx.new(|cx| SiteInfoWindow::new(controller, tab_id, url, false, window, cx))
    })
}

/// Floating Site Info, Adblock Shield, Zoom, and Per-Origin Permissions popup window.
pub struct SiteInfoWindow {
    controller: Entity<BrowserController>,
    tab_id: TabId,
    url: String,
    focus_handle: FocusHandle,
    opened_at: Instant,
    was_active: bool,
    closing: bool,
    site_data_cleared: bool,
    clear_seq: u64,
    /// Rendered inside the main window (Android) instead of its own `WindowKind::PopUp`.
    inline_mode: bool,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for SiteInfoWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SiteInfoWindow {
    /// Creates a new floating Site Info popover window with a 250ms deactivation grace window.
    pub fn new(
        controller: Entity<BrowserController>,
        tab_id: TabId,
        url: String,
        inline_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        if !inline_mode {
            window.activate();
        }
        window.focus(&focus_handle, cx);

        let mut subscriptions = Vec::new();
        if !inline_mode {
            subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.was_active = true;
                } else if this.was_active || this.opened_at.elapsed() > arona_motion::timing::ACTIVATION_GRACE {
                    this.close(false, window, cx);
                }
            }));
        }

        subscriptions.push(cx.observe(&controller, |_, _, cx| cx.notify()));

        Self {
            controller,
            tab_id,
            url,
            focus_handle,
            opened_at: Instant::now(),
            was_active: window.is_window_active(),
            closing: false,
            site_data_cleared: false,
            clear_seq: 0,
            inline_mode,
            _subscriptions: subscriptions,
        }
    }

    fn close(&mut self, refocus_main: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        if self.inline_mode {
            self.controller.update(cx, |ctrl, cx| ctrl.dismiss_inline_overlay(cx));
            return;
        }
        let my_handle = window.window_handle();
        let main_h = self.controller.update(cx, |ctrl, _| {
            if ctrl.site_info_window.map(gpui::AnyWindowHandle::from) == Some(my_handle) {
                ctrl.site_info_window = None;
            }
            ctrl.main_window_handle
        });
        leave(window, cx, refocus_main && main_h.is_some(), |_, _| {});
        if refocus_main && let Some(h) = main_h {
            cx.spawn(async move |_, cx| {
                let _ = cx.update(|cx| {
                    let _ = h.update(cx, |_, win, _| win.activate());
                });
            })
            .detach();
        }
    }

    fn trigger_clear_site_data(&mut self, host: String, cx: &mut Context<Self>) {
        self.controller
            .update(cx, |ctrl, cx| ctrl.clear_site_data(&host, cx));
        self.site_data_cleared = true;
        self.clear_seq = self.clear_seq.wrapping_add(1);
        let seq = self.clear_seq;
        cx.notify();

        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(2))
                .await;
            let _ = this.update(cx, |win, cx| {
                if win.clear_seq == seq {
                    win.site_data_cleared = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn render_security_header(&self, theme: &SpaceTheme) -> AnyElement {
        let sec = classify_security(&self.url);
        let (badge_icon, badge_label, badge_color) = match sec {
            SecurityState::Secure => (Icon::Lock, "Connection is secure", EMERALD),
            SecurityState::Internal => (Icon::Settings, "Arona internal page", theme.accent),
            SecurityState::Insecure => (Icon::Alert, "Connection is not secure", AMBER),
        };
        let host_label = display_host(&self.url);
        let full_url = if self.url.trim().is_empty() {
            "about:blank".to_owned()
        } else {
            self.url.clone()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded_md()
                            .bg(hex_rgba(badge_color, 0.14))
                            .border_1()
                            .border_color(hex_rgba(badge_color, 0.32))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hex_rgba(badge_color, 1.0))
                            .child(ctrl_svg(badge_icon, 14.0, hex_rgba(badge_color, 1.0)))
                            .child(badge_label),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hex_rgba(theme.text_primary, 0.96))
                    .truncate()
                    .child(SharedString::from(host_label)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(hex_rgba(theme.text_muted, 0.78))
                    .truncate()
                    .child(SharedString::from(full_url)),
            )
            .into_any_element()
    }

    /// Light / Standard / Strict for this site.
    fn render_level_row(&self, host: &str, theme: &SpaceTheme, cx: &mut Context<Self>) -> gpui::Div {
        use arona_core::site_controls::BlockLevel;
        let current = self.controller.read(cx).data.adblock_extra.level_for(host);
        let tab_id = self.tab_id;
        let pills = BlockLevel::ALL.map(|level| {
            let host = host.to_owned();
            crate::theme_util::pill_btn(level.label(), level.label(), level == current, 26., 8., theme)
                .flex_1()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller
                        .update(cx, |c, cx| c.set_site_block_level(tab_id, &host, level, cx));
                    cx.notify();
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().flex().gap(px(6.0)).children(pills))
            .child(
                div()
                    .text_size(spx(10.5))
                    .text_color(hex_rgba(theme.text_muted, 0.85))
                    .child(current.description()),
            )
    }

    fn render_adblock_card(
        &self,
        host: &str,
        blocked_count: usize,
        disabled: bool,
        theme: &SpaceTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let host_owned = host.to_owned();
        let pill_bg = if disabled {
            hex_rgba(linear_ctrl(), 0.96)
        } else {
            hex_rgba(EMERALD, 0.16)
        };
        let pill_border = if disabled {
            subtle_white(0.12)
        } else {
            hex_rgba(EMERALD, 0.45)
        };
        let pill_text = if disabled {
            hex_rgba(theme.text_muted, 0.88)
        } else {
            hex_rgba(EMERALD, 1.0)
        };
        let pill_label = if disabled { "Paused" } else { "Protected" };
        let count_text = if blocked_count == 1 {
            "1 blocked on this tab".to_owned()
        } else {
            format!("{blocked_count} blocked on this tab")
        };

        let norm_host = host.trim().to_ascii_lowercase();
        let norm_host = norm_host.strip_prefix("www.").unwrap_or(&norm_host).to_owned();
        let site_rules: Vec<(usize, String, String)> = self
            .controller
            .read(cx)
            .data
            .adblock_rules
            .iter()
            .enumerate()
            .filter_map(|(idx, r)| {
                let (rh, sel) = r.split_once("##")?;
                let rh_norm = rh.trim().to_ascii_lowercase();
                let rh_norm = rh_norm.strip_prefix("www.").unwrap_or(&rh_norm);
                (rh_norm == norm_host && !sel.trim().is_empty())
                    .then(|| (idx, r.clone(), sel.trim().to_owned()))
            })
            .collect();

        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded_lg()
            .bg(hex_rgba(linear_card(), 0.96))
            .border_1()
            .border_color(subtle_white(0.08))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .flex_1()
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hex_rgba(theme.text_primary, 0.95))
                                    .child("Ad & Tracker Shield"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(hex_rgba(theme.text_muted, 0.85))
                                    .truncate()
                                    .child(SharedString::from(count_text)),
                            ),
                    )
                    .child(
                        div()
                            .id("site-info-adblock-toggle")
                            .px(px(10.0))
                            .h(spx(26.0))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(pill_bg)
                            .border_1()
                            .border_color(pill_border)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pill_text)
                            .hover(|s| s.bg(subtle_white(0.12)))
                            .tactile()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let target = host_owned.clone();
                                this.controller.update(cx, |ctrl, cx| {
                                    ctrl.toggle_adblock_for_host(&target, cx);
                                });
                                cx.notify();
                            }))
                            .child(pill_label),
                    ),
            )
            .when(!disabled, |card| {
                card.child(glide("site-info-level", self.render_level_row(host, theme, cx)))
            })
            .child(glide(
                "site-info-picker",
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("site-info-element-picker")
                            .flex_1()
                            .h(spx(26.0))
                            .px(px(8.0))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(hex_rgba(linear_ctrl(), 0.96))
                            .border_1()
                            .border_color(subtle_white(0.08))
                            .text_size(spx(11.0))
                            .text_color(hex_rgba(theme.text_primary, 0.9))
                            .hover(|s| s.bg(subtle_white(0.12)))
                            .tactile()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.controller.update(cx, |ctrl, cx| {
                                    ctrl.start_element_picker(cx);
                                });
                                this.close(false, window, cx);
                            }))
                            .child("Element Picker"),
                    ),
            ));

        if !site_rules.is_empty() {
            let mut list = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .pt(px(2.0))
                .child(glide(
                    "site-info-rules-title",
                    div()
                        .text_size(spx(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hex_rgba(theme.text_muted, 0.85))
                        .child(SharedString::from(format!(
                            "Picked filters on this site ({})",
                            site_rules.len()
                        ))),
                ));
            for (rule_idx, rule, sel) in site_rules.into_iter().take(6) {
                list = list.child(glide(
                    SharedString::from(rule),
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded_md()
                        .bg(hex_rgba(linear_ctrl(), 0.72))
                        .border_1()
                        .border_color(subtle_white(0.06))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(spx(10.5))
                                .text_color(hex_rgba(theme.text_primary, 0.88))
                                .child(SharedString::from(sel)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("site-info-rm-rule-{rule_idx}")))
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded_sm()
                                .text_size(spx(10.5))
                                .text_color(hex_rgba(theme.text_muted, 0.88))
                                .hover(|s| s.bg(subtle_white(0.10)).text_color(hex_rgba(theme.text_primary, 0.96)))
                                .tactile()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |ctrl, cx| {
                                        ctrl.remove_adblock_rule(rule_idx, cx);
                                    });
                                    cx.notify();
                                }))
                                .child(ctrl_svg(Icon::Close, 11.0, hex_rgba(theme.text_muted, 0.88))),
                        ),
                ));
            }
            card = card.child(list);
        }

        card.into_any_element()
    }

    fn render_zoom_row(
        &self,
        zoom_pct: i32,
        theme: &SpaceTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(10.0))
            .py(px(6.0))
            .rounded_lg()
            .bg(hex_rgba(linear_card(), 0.96))
            .border_1()
            .border_color(subtle_white(0.08))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hex_rgba(theme.text_primary, 0.92))
                    .child("Page Zoom"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("site-info-zoom-out")
                            .w(px(26.0))
                            .h(spx(24.0))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(hex_rgba(linear_ctrl(), 0.96))
                            .border_1()
                            .border_color(subtle_white(0.08))
                            .hover(|s| s.bg(subtle_white(0.12)))
                            .tactile()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .update(cx, |ctrl, cx| ctrl.adjust_zoom(Some(-0.1), cx));
                                cx.notify();
                            }))
                            .child(ctrl_svg(Icon::Minus, 12., hex_rgba(theme.text_primary, 0.92))),
                    )
                    .child(
                        div()
                            .id("site-info-zoom-reset")
                            .min_w(px(48.0))
                            .h(spx(24.0))
                            .px(px(8.0))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(hex_rgba(linear_ctrl(), 0.96))
                            .border_1()
                            .border_color(subtle_white(0.08))
                            .text_xs()
                            .text_color(if zoom_pct == 100 {
                                hex_rgba(theme.text_muted, 0.92)
                            } else {
                                hex_rgba(theme.accent, 1.0)
                            })
                            .hover(|s| s.bg(subtle_white(0.12)))
                            .tactile()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .update(cx, |ctrl, cx| ctrl.adjust_zoom(None, cx));
                                cx.notify();
                            }))
                            .child(SharedString::from(format!("{zoom_pct}%"))),
                    )
                    .child(
                        div()
                            .id("site-info-zoom-in")
                            .w(px(26.0))
                            .h(spx(24.0))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(hex_rgba(linear_ctrl(), 0.96))
                            .border_1()
                            .border_color(subtle_white(0.08))
                            .hover(|s| s.bg(subtle_white(0.12)))
                            .tactile()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .update(cx, |ctrl, cx| ctrl.adjust_zoom(Some(0.1), cx));
                                cx.notify();
                            }))
                            .child(ctrl_svg(Icon::Plus, 12., hex_rgba(theme.text_primary, 0.92))),
                    ),
            )
            .into_any_element()
    }

    fn render_permissions_section(
        &self,
        host: &str,
        theme: &SpaceTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let decisions = [
            PermissionDecision::Ask,
            PermissionDecision::Allow,
            PermissionDecision::Block,
        ];

        let mut rows: Vec<AnyElement> = Vec::with_capacity(SitePermissionKind::all().len());
        for (kind_idx, &kind) in SitePermissionKind::all().iter().enumerate() {
            let current = self.controller.read(cx).data.site_permission(host, kind);

            let mut segments: Vec<AnyElement> = Vec::with_capacity(3);
            for (dec_idx, &decision) in decisions.iter().enumerate() {
                let selected = current == decision;
                let (seg_bg, seg_border, seg_text) = if selected {
                    match decision {
                        PermissionDecision::Allow => (
                            hex_rgba(EMERALD, 0.20),
                            hex_rgba(EMERALD, 0.55),
                            hex_rgba(EMERALD, 1.0),
                        ),
                        PermissionDecision::Block => (
                            hex_rgba(ROSE, 0.20),
                            hex_rgba(ROSE, 0.55),
                            hex_rgba(ROSE, 1.0),
                        ),
                        PermissionDecision::Ask => (
                            hex_rgba(linear_ctrl(), 1.0),
                            subtle_white(0.20),
                            hex_rgba(theme.text_primary, 0.96),
                        ),
                    }
                } else {
                    (
                        hex_rgba(0x000000, 0.0),
                        hex_rgba(0x000000, 0.0),
                        hex_rgba(theme.text_muted, 0.78),
                    )
                };

                let host_owned = host.to_owned();
                segments.push(
                    div()
                        .id(SharedString::from(format!("site-perm-{kind_idx}-{dec_idx}")))
                        .px(px(8.0))
                        .h(spx(22.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(seg_bg)
                        .border_1()
                        .border_color(seg_border)
                        .text_size(spx(11.0))
                        .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                        .text_color(seg_text)
                        .when(!selected, |d| d.hover(|s| s.bg(subtle_white(0.06))))
                        .tactile()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let target = host_owned.clone();
                            this.controller.update(cx, |ctrl, cx| {
                                ctrl.set_site_permission(&target, kind, decision, cx);
                            });
                            cx.notify();
                        }))
                        .child(decision.label())
                        .into_any_element(),
                );
            }

            rows.push(
                div()
                    .id(("site-perm-row", kind_idx))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .h(spx(28.0))
                    .px(px(6.0))
                    .rounded_md()
                    .hover(|s| s.bg(subtle_white(0.04)))
                    .eased()
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_xs()
                            .text_color(hex_rgba(theme.text_primary, 0.90))
                            .truncate()
                            .child(kind.label()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .p(px(2.0))
                            .rounded_md()
                            .bg(hex_rgba(linear_card(), 0.96))
                            .border_1()
                            .border_color(subtle_white(0.08))
                            .children(segments),
                    )
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .px(px(4.0))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hex_rgba(theme.text_muted, 0.90))
                    .child("Site Permissions"),
            )
            .child(div().flex().flex_col().gap(px(4.0)).children(rows))
            .into_any_element()
    }

    fn render_site_data_footer(
        &self,
        host: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let host_owned = host.to_owned();
        let cleared = self.site_data_cleared;
        let (btn_bg, btn_border, btn_text, label) = if cleared {
            (
                hex_rgba(EMERALD, 0.14),
                hex_rgba(EMERALD, 0.36),
                hex_rgba(EMERALD, 1.0),
                "Cleared",
            )
        } else {
            (
                hex_rgba(0xEF4444, 0.10),
                hex_rgba(0xEF4444, 0.24),
                hex_rgba(0xFCA5A5, 0.94),
                "Clear Cookies & Site Data",
            )
        };

        div()
            .id("site-info-clear-data")
            .w_full()
            .h(spx(32.0))
            .rounded_lg()
            .flex()
            .items_center()
            .justify_center()
            .bg(btn_bg)
            .border_1()
            .border_color(btn_border)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(btn_text)
            .hover(move |s| {
                if cleared {
                    s.bg(hex_rgba(EMERALD, 0.18))
                } else {
                    s.bg(hex_rgba(0xEF4444, 0.20))
                }
            })
            .tactile()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.trigger_clear_site_data(host_owned.clone(), cx);
            }))
            .child(label)
            .into_any_element()
    }
}

impl Render for SiteInfoWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (theme, zoom_pct, blocked_count, adblock_disabled, has_web_host, host) = {
            let ctrl = self.controller.read(cx);
            let theme = arona_core::appearance::active_theme(&ctrl.data);
            let zoom = ctrl
                .data
                .tabs
                .get(&self.tab_id)
                .or_else(|| ctrl.data.active_tab())
                .map(|t| t.zoom)
                .unwrap_or(1.0);
            let zoom_pct = (zoom * 100.0).round() as i32;
            let trimmed = self.url.trim();
            let host = extract_host(trimmed).unwrap_or_default();
            let has_web_host = is_web_url(trimmed) && !host.is_empty();
            let blocked_count = if has_web_host {
                ctrl.blocked_count_for_tab(self.tab_id)
            } else {
                0
            };
            let adblock_disabled = if has_web_host {
                !ctrl.data.active_profile().adblock_enabled
                    || ctrl.is_adblock_disabled_for_host(&host)
            } else {
                false
            };
            (
                theme,
                zoom_pct,
                blocked_count,
                adblock_disabled,
                has_web_host,
                host,
            )
        };

        let mut body_children: Vec<AnyElement> = Vec::with_capacity(7);
        body_children.push(self.render_security_header(&theme));
        body_children.push(hairline(theme.border).into_any_element());
        if has_web_host {
            body_children.push(self.render_adblock_card(
                &host,
                blocked_count,
                adblock_disabled,
                &theme,
                cx,
            ));
        }
        // Pausing the shield or removing a filter resizes the card: what is below slides along.
        let below = |id: &'static str, el: AnyElement| glide(id, div().child(el)).into_any_element();
        body_children.push(below("site-info-zoom", self.render_zoom_row(zoom_pct, &theme, cx)));
        if has_web_host {
            body_children.push(below("site-info-perms", self.render_permissions_section(&host, &theme, cx)));
            body_children.push(below("site-info-line", hairline(theme.border).into_any_element()));
            body_children.push(below("site-info-data", self.render_site_data_footer(&host, cx)));
        }

        crate::theme_util::root_type(div(), window)
            .id("site-info-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    this.close(true, window, cx);
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .bg(transparent_black())
            .p(px(POPOVER_OUTER_PAD))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close(true, window, cx)),
            )
            .child(arrive(
                orbit_floating_glass(
                    div()
                        .flex()
                        .flex_col()
                        .w(spx(POPOVER_WIDTH))
                        .h_full()
                        .rounded(px(14.))
                        .p(px(14.0)),
                    linear_rail(),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(glide_scope(
                    "site-info-rows",
                    div()
                        .id("site-info-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(10.0))
                        .overflow_y_scroll()
                        .children(body_children),
                )),
                "site-info-enter",
                arona_motion::Tween::Panel,
                8.0,
            ))
            // Closing: the fading window takes no more clicks.
            .when(self.closing, |d| d.child(div().absolute().top_0().left_0().size_full().occlude()))
    }
}
