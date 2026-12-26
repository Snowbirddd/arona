//! Floating radial/honeycomb circular extension bubble cluster popup (`WindowKind::PopUp`)
//! rendered cleanly above native WebView2 child HWNDs.

use arona_ui_kit::motion::{Tactile as _, arrive, leave};
use crate::theme_util::{spx, tween_ms};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnimationExt, AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable,
    FontWeight, Image, InteractiveElement, KeyDownEvent, MouseButton, ObjectFit, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    img, prelude::*, px,
};

use crate::state::{BrowserController, SettingsSection};
use crate::theme_util::{
    Icon, ctrl_svg, hex_rgba, subtle_white, text_tooltip,
};

const BUBBLE_SIZE: f32 = 38.0;
const BASE_WIDTH: f32 = 190.0;
const BASE_HEIGHT: f32 = 176.0;
const COL_STEP: f32 = 48.0;
const ROW_STEP: f32 = 43.0;
const ANCHOR_X: f32 = 24.0;
const ANCHOR_Y: f32 = 69.0;

/// One extension bubble shown inside [`ExtensionClusterWindow`].
#[derive(Clone)]
pub struct ExtensionBubbleEntry {
    pub runtime_id: String,
    pub name: String,
    pub icon: Option<Arc<Image>>,
    pub has_popup: bool,
    pub has_options: bool,
}

/// Computes the logical `(width, height)` for the floating transparent cluster popup window
/// hosting the `•••` anchor bubble plus `count` extension bubbles.
pub fn cluster_window_dimensions(count: usize) -> (f32, f32) {
    if count <= 6 {
        (BASE_WIDTH, BASE_HEIGHT)
    } else {
        let extra_cols = (count - 6).div_ceil(3);
        (BASE_WIDTH + extra_cols as f32 * COL_STEP, BASE_HEIGHT)
    }
}

/// Returns the target `(left, top)` coordinate for the `ext_idx`-th extension bubble
/// arranged in a tight honeycomb cluster fanning right, top-right, and bottom-right of
/// the `•••` anchor bubble at `(ANCHOR_X, ANCHOR_Y)`.
fn extension_bubble_position(ext_idx: usize) -> (f32, f32) {
    let top_y = ANCHOR_Y - ROW_STEP;
    let bot_y = ANCHOR_Y + ROW_STEP;
    let half_step = COL_STEP * 0.5;

    match ext_idx {
        // Middle-center & middle-right (same row as anchor)
        0 => (ANCHOR_X + COL_STEP, ANCHOR_Y),
        1 => (ANCHOR_X + COL_STEP * 2.0, ANCHOR_Y),
        // Top-mid, bottom-left, bottom-right, top-right (staggered honeycomb rows)
        2 => (ANCHOR_X + half_step, top_y),
        3 => (ANCHOR_X + half_step, bot_y),
        4 => (ANCHOR_X + half_step + COL_STEP, bot_y),
        5 => (ANCHOR_X + half_step + COL_STEP, top_y),
        // Additional columns fanning smoothly to the right for >6 extensions
        n => {
            let offset = n - 6;
            let extra_col = (offset / 3 + 1) as f32;
            match offset % 3 {
                0 => (ANCHOR_X + COL_STEP * 2.0 + extra_col * COL_STEP, ANCHOR_Y),
                1 => (
                    ANCHOR_X + half_step + COL_STEP + extra_col * COL_STEP,
                    top_y,
                ),
                _ => (
                    ANCHOR_X + half_step + COL_STEP + extra_col * COL_STEP,
                    bot_y,
                ),
            }
        }
    }
}

/// Floating transparent popup window rendering the clustered circular extension bubbles.
pub struct ExtensionClusterWindow {
    controller: Entity<BrowserController>,
    entries: Vec<ExtensionBubbleEntry>,
    focus_handle: FocusHandle,
    opened_at: Instant,
    was_active: bool,
    closing: bool,
    /// Rendered inside the main window (Android) instead of its own `WindowKind::PopUp`.
    inline_mode: bool,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ExtensionClusterWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ExtensionClusterWindow {
    /// Creates a new floating extension cluster popup window and installs click-outside
    /// deactivation dismissal with the standard 250ms activation grace window.
    pub fn new(
        controller: Entity<BrowserController>,
        entries: Vec<ExtensionBubbleEntry>,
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

        Self {
            controller,
            entries,
            focus_handle,
            opened_at: Instant::now(),
            was_active: window.is_window_active(),
            closing: false,
            inline_mode,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn close(&mut self, refocus_main: bool, window: &mut Window, cx: &mut Context<Self>) {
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
            if ctrl.extension_cluster_window == Some(my_handle) {
                ctrl.extension_cluster_window = None;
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
}

impl Render for ExtensionClusterWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (theme, badge_map): (
            arona_core::SpaceTheme,
            HashMap<String, (Option<String>, Option<u32>)>,
        ) = {
            let ctrl = self.controller.read(cx);
            let prof_id = ctrl.data.active_profile().id;
            let theme = arona_core::appearance::active_theme(&ctrl.data);
            let badge_map = ctrl
                .data
                .extensions_for_profile(prof_id)
                .into_iter()
                .map(|ext| {
                    (
                        ext.runtime_id.clone(),
                        (ext.badge_text.clone(), ext.badge_color),
                    )
                })
                .collect();
            (theme, badge_map)
        };
        let accent_hex = theme.accent;

        let mut bubbles: Vec<AnyElement> = Vec::with_capacity(self.entries.len() + 1);

        // Bubble 0: left-middle `•••` anchor -> Settings > Extensions
        let anchor_bubble = div()
            .id("ext-cluster-manage")
            .w(px(BUBBLE_SIZE))
            .h(px(BUBBLE_SIZE))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hex_rgba(0x1c1c20, 0.96))
            .border_1()
            .border_color(subtle_white(0.14))
            .hover(|s| {
                s.bg(hex_rgba(0x2a2a30, 0.98))
                    .border_color(subtle_white(0.28))
            })
            .tooltip(text_tooltip(
                "Manage Extensions",
                theme.sidebar_bg,
                theme.text_primary,
            ))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .tactile()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.controller.update(cx, |ctrl, cx| {
                    ctrl.open_settings_page(Some(SettingsSection::Extensions), cx);
                });
                this.close(true, window, cx);
            }))
            .child(ctrl_svg(
                Icon::More,
                15.0,
                hex_rgba(theme.text_primary, 0.92),
            ));
        // The entrance drives a wrapper's opacity, so a bubble's own hover and press can ease.
        bubbles.push(arrive(
            div().absolute().left(px(ANCHOR_X)).top(px(ANCHOR_Y)).child(anchor_bubble),
            "ext-cluster-bubble-anim-0",
            arona_motion::Tween::Enter,
            0.0,
        ));

        // Extension bubbles fanning out in a staggered honeycomb from the anchor
        for (entry_idx, entry) in self.entries.iter().enumerate() {
            let idx = entry_idx + 1;
            let (target_x, target_y) = extension_bubble_position(entry_idx);
            let runtime_id = entry.runtime_id.clone();
            let has_popup = entry.has_popup;
            let has_options = entry.has_options;
            let name = entry.name.clone();
            let icon = entry.icon.clone();
            let badge_info: Option<(String, u32)> =
                badge_map.get(&entry.runtime_id).and_then(|(text, color)| {
                    let trimmed = text.as_deref()?.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some((trimmed.to_owned(), color.unwrap_or(accent_hex)))
                    }
                });
            let duration_ms = arona_motion::Tween::Enter.base_ms() + arona_motion::stagger_ms(idx);

            let icon_el: AnyElement = match icon {
                Some(img_arc) => img(img_arc)
                    .w(px(20.))
                    .h(spx(20.))
                    .rounded(px(4.))
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                None => ctrl_svg(
                    Icon::Extensions,
                    15.0,
                    hex_rgba(theme.text_primary, 0.94),
                )
                .into_any_element(),
            };

            let bubble = div()
                .id(SharedString::from(format!("ext-cluster-item-{entry_idx}")))
                .w(px(BUBBLE_SIZE))
                .h(px(BUBBLE_SIZE))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(hex_rgba(0x1c1c20, 0.96))
                .border_1()
                .border_color(subtle_white(0.14))
                .hover(|s| {
                    s.bg(hex_rgba(0x2a2a30, 0.98))
                        .border_color(subtle_white(0.28))
                })
                .tooltip(text_tooltip(
                    name,
                    theme.sidebar_bg,
                    theme.text_primary,
                ))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let target_id = runtime_id.clone();
                    this.controller.update(cx, |ctrl, cx| {
                        if has_popup {
                            ctrl.open_extension_popup(target_id, cx);
                        } else if has_options {
                            ctrl.open_extension_options(target_id, cx);
                        } else {
                            ctrl.open_settings_page(Some(SettingsSection::Extensions), cx);
                        }
                    });
                    this.close(!has_popup, window, cx);
                }))
                .child(icon_el)
                .when_some(badge_info, |d, (badge_text, badge_color)| {
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(-2.))
                            .right(px(-2.))
                            .px(px(4.))
                            .h(px(13.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(hex_rgba(badge_color, 0.96))
                            .text_size(spx(9.))
                            .line_height(spx(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hex_rgba(0xffffff, 1.0))
                            .child(SharedString::from(badge_text)),
                    )
                });
            let bubble = div()
                .absolute()
                .child(bubble)
                .with_animation(
                    SharedString::from(format!("ext-cluster-bubble-anim-{idx}")),
                    tween_ms(arona_motion::Tween::Enter, duration_ms),
                    move |el, delta| {
                        let t = delta.clamp(0.0, 1.0);
                        let cur_x = ANCHOR_X + (target_x - ANCHOR_X) * t;
                        let cur_y = ANCHOR_Y + (target_y - ANCHOR_Y) * t;
                        el.left(px(cur_x)).top(px(cur_y)).opacity(t)
                    },
                )
                .into_any_element();

            bubbles.push(bubble);
        }

        crate::theme_util::root_type(div(), window)
            .id("extension-cluster-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    this.close(true, window, cx);
                    cx.stop_propagation();
                }
            }))
            .relative()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close(true, window, cx)),
            )
            .children(bubbles)
            // Closing: the fading window takes no more clicks.
            .when(self.closing, |d| d.child(div().absolute().top_0().left_0().size_full().occlude()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_dimensions_scale_gently() {
        assert_eq!(cluster_window_dimensions(0), (190.0, 176.0));
        assert_eq!(cluster_window_dimensions(5), (190.0, 176.0));
        assert_eq!(cluster_window_dimensions(6), (190.0, 176.0));
        assert_eq!(cluster_window_dimensions(7), (238.0, 176.0));
        assert_eq!(cluster_window_dimensions(9), (238.0, 176.0));
        assert_eq!(cluster_window_dimensions(10), (286.0, 176.0));
    }

    #[test]
    fn bubbles_stay_within_bounds_and_do_not_overlap() {
        for count in 0..=12 {
            let (w, h) = cluster_window_dimensions(count);
            let mut coords = vec![(ANCHOR_X, ANCHOR_Y)];
            for i in 0..count {
                coords.push(extension_bubble_position(i));
            }
            for &(x, y) in &coords {
                assert!(x >= 16.0 && x + BUBBLE_SIZE <= w - 16.0);
                assert!(y >= 16.0 && y + BUBBLE_SIZE <= h - 16.0);
            }
            for i in 0..coords.len() {
                for j in (i + 1)..coords.len() {
                    let dx = coords[i].0 - coords[j].0;
                    let dy = coords[i].1 - coords[j].1;
                    let dist = (dx * dx + dy * dy).sqrt();
                    assert!(
                        dist >= BUBBLE_SIZE + 8.0,
                        "bubbles {i} and {j} too close: {dist}"
                    );
                }
            }
        }
    }
}
