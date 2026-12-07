//! Floating MRU visual tab switcher popup (`Ctrl+Tab`) rendered in its own `WindowKind::PopUp` HWND.

use std::sync::Arc;
use std::time::{Duration, Instant};

use arona_core::{SpaceId, TabId};
use arona_motion::poured_spring_curve;
use gpui::{
    Animation, AnimationExt, App, AppContext, Bounds, ClickEvent, Context, Entity, FocusHandle,
    Focusable, FontWeight, Image, InteractiveElement, KeyDownEvent, MouseButton, ObjectFit,
    ParentElement, Pixels, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions, div, img, point, prelude::*, px, size, transparent_black,
};

use crate::state::BrowserController;
use crate::theme_util::{hex_rgba, orbit_floating_glass, subtle_white};

const SWITCHER_WIDTH: f32 = 540.0;
const MAX_HEIGHT: f32 = 520.0;
const OUTER_PAD: f32 = 12.0;
const HEADER_HEIGHT: f32 = 63.0;
const FOOTER_HEIGHT: f32 = 37.0;
const ROW_HEIGHT: f32 = 46.0;
const ROW_GAP: f32 = 2.0;
const ROW_STRIDE: f32 = ROW_HEIGHT + ROW_GAP;
const ACTIVATION_GRACE: Duration = Duration::from_millis(250);

/// One MRU tab entry displayed inside [`TabSwitcherWindow`].
#[derive(Clone)]
pub struct TabSwitcherItem {
    pub tab_id: TabId,
    pub space_id: SpaceId,
    pub space_name: String,
    pub space_accent: u32,
    pub title: String,
    pub host: String,
    pub is_active: bool,
    pub is_playing_audio: bool,
    pub favicon: Option<Arc<Image>>,
}

/// Floating MRU visual tab switcher window rendered above WebView2 child HWNDs.
pub struct TabSwitcherWindow {
    controller: Entity<BrowserController>,
    items: Vec<TabSwitcherItem>,
    selected: usize,
    scroll_handle: ScrollHandle,
    focus_handle: FocusHandle,
    opened_at: Instant,
    was_active: bool,
    closing: bool,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for TabSwitcherWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TabSwitcherWindow {
    fn new(
        controller: Entity<BrowserController>,
        items: Vec<TabSwitcherItem>,
        initial_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected = if items.is_empty() {
            0
        } else {
            initial_index % items.len()
        };

        let scroll_handle = ScrollHandle::new();
        if !items.is_empty() {
            scroll_handle.scroll_to_item(selected);
        }

        let focus_handle = cx.focus_handle();
        window.activate_window();
        window.focus(&focus_handle, cx);

        let sub_active = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.was_active = true;
            } else if this.was_active || this.opened_at.elapsed() > ACTIVATION_GRACE {
                this.close(false, window, cx);
            }
        });

        Self {
            controller,
            items,
            selected,
            scroll_handle,
            focus_handle,
            opened_at: Instant::now(),
            was_active: window.is_window_active(),
            closing: false,
            _subscriptions: vec![sub_active],
        }
    }

    /// Returns `true` if the switcher popup has already started closing.
    pub fn is_closing(&self) -> bool {
        self.closing
    }

    /// Moves the selection cursor by `delta` rows, wrapping modulo `items.len()`,
    /// and scrolls the newly selected row into view.
    pub fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len() as isize;
        let next = (self.selected as isize + delta).rem_euclid(len) as usize;
        self.selected = next;
        self.scroll_handle.scroll_to_item(next);
        cx.notify();
    }

    /// Activates the currently selected tab across any Space and closes the popup window.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        if let Some(item) = self.items.get(self.selected) {
            let tab_id = item.tab_id;
            self.controller.update(cx, |ctrl, cx| {
                ctrl.switch_to_tab_any_space(tab_id, cx);
            });
        }
        self.close(true, window, cx);
    }

    fn close(&mut self, refocus_main: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        let main_h = self.controller.read(cx).main_window_handle;
        let ctrl_entity = self.controller.clone();
        window.remove_window();
        if refocus_main && let Some(h) = main_h {
            cx.spawn(async move |_, cx| {
                let _ = cx.update(|cx| {
                    let _ = h.update(cx, |_, win, _| win.activate_window());
                    ctrl_entity.read(cx).restore_active_tab_focus();
                });
            })
            .detach();
        }
    }
}

impl Render for TabSwitcherWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count_label = SharedString::from(format!("{} open", self.items.len()));

        let rows: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let is_selected = idx == self.selected;
                let accent = item.space_accent;
                let display_title = if item.title.trim().is_empty() {
                    if item.host.trim().is_empty() {
                        "New Tab".to_owned()
                    } else {
                        item.host.clone()
                    }
                } else {
                    item.title.clone()
                };

                let icon_el = if let Some(render_image) = item.favicon.clone() {
                    img(render_image)
                        .w(px(18.))
                        .h(px(18.))
                        .rounded(px(4.))
                        .object_fit(ObjectFit::Contain)
                        .flex_shrink_0()
                        .into_any_element()
                } else {
                    let monogram = fallback_monogram(&item.title, &item.host);
                    div()
                        .w(px(18.))
                        .h(px(18.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .bg(hex_rgba(accent, 0.22))
                        .border_1()
                        .border_color(hex_rgba(accent, 0.45))
                        .text_size(px(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex_rgba(0xF5F6FA, 0.96))
                        .child(SharedString::from(monogram))
                        .into_any_element()
                };

                div()
                    .id(SharedString::from(format!("tab-switcher-row-{idx}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .h(px(ROW_HEIGHT))
                    .px(px(10.))
                    .rounded_lg()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .when(is_selected, |d| {
                        d.bg(hex_rgba(accent, 0.16))
                            .border_1()
                            .border_color(hex_rgba(accent, 0.65))
                    })
                    .when(!is_selected, |d| {
                        d.border_1()
                            .border_color(transparent_black())
                            .hover(|s| s.bg(subtle_white(0.06)))
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && this.selected != idx {
                            this.selected = idx;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.selected = idx;
                        this.confirm(window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(icon_el)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(hex_rgba(0xF5F6FA, 1.0))
                                            .truncate()
                                            .child(SharedString::from(display_title)),
                                    )
                                    .when(!item.host.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(hex_rgba(0x8A8F9E, 1.0))
                                                .truncate()
                                                .child(SharedString::from(item.host.clone())),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .flex_shrink_0()
                            .when(item.is_playing_audio, |d| {
                                d.child(
                                    div()
                                        .px(px(5.))
                                        .py(px(2.))
                                        .rounded_md()
                                        .bg(hex_rgba(0x1C1E26, 0.95))
                                        .border_1()
                                        .border_color(subtle_white(0.08))
                                        .text_xs()
                                        .text_color(hex_rgba(0xF5F6FA, 0.95))
                                        .child("🔊"),
                                )
                            })
                            .when(item.is_active, |d| {
                                d.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded_md()
                                        .bg(hex_rgba(accent, 0.22))
                                        .border_1()
                                        .border_color(hex_rgba(accent, 0.50))
                                        .text_size(px(9.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hex_rgba(0xF5F6FA, 0.95))
                                        .child("CURRENT"),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .px(px(7.))
                                    .py(px(2.))
                                    .rounded_full()
                                    .bg(hex_rgba(0x1C1E26, 0.95))
                                    .border_1()
                                    .border_color(subtle_white(0.08))
                                    .child(
                                        div()
                                            .w(px(6.))
                                            .h(px(6.))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(hex_rgba(accent, 1.0)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(hex_rgba(0x8A8F9E, 0.96))
                                            .max_w(px(110.))
                                            .truncate()
                                            .child(SharedString::from(item.space_name.clone())),
                                    ),
                            ),
                    )
            })
            .collect();

        div()
            .id("tab-switcher-root")
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "tab" => {
                        if ev.keystroke.modifiers.shift {
                            this.step(-1, cx);
                        } else {
                            this.step(1, cx);
                        }
                        cx.stop_propagation();
                    }
                    "down" | "j" => {
                        this.step(1, cx);
                        cx.stop_propagation();
                    }
                    "up" | "k" => {
                        this.step(-1, cx);
                        cx.stop_propagation();
                    }
                    "enter" => {
                        this.confirm(window, cx);
                        cx.stop_propagation();
                    }
                    "escape" => {
                        this.close(true, window, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .size_full()
            .p(px(OUTER_PAD))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close(true, window, cx)),
            )
            .child(
                orbit_floating_glass(
                    div()
                        .flex()
                        .flex_col()
                        .size_full()
                        .rounded(px(14.))
                        .px(px(12.))
                        .py(px(10.))
                        .gap(px(8.)),
                    0x111216,
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(26.))
                            .pb(px(8.))
                            .px(px(4.))
                            .border_b_1()
                            .border_color(subtle_white(0.08))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hex_rgba(0xF5F6FA, 1.0))
                                    .child("Recent Tabs"),
                            )
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded_full()
                                    .bg(hex_rgba(0x1C1E26, 0.95))
                                    .border_1()
                                    .border_color(subtle_white(0.08))
                                    .text_xs()
                                    .text_color(hex_rgba(0x8A8F9E, 1.0))
                                    .child(count_label),
                            ),
                    )
                    .child(
                        div()
                            .id("tab-switcher-list")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(ROW_GAP))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll_handle)
                            .when(rows.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .h(px(ROW_HEIGHT))
                                        .text_xs()
                                        .text_color(hex_rgba(0x8A8F9E, 1.0))
                                        .child("No open tabs"),
                                )
                            })
                            .children(rows),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(18.))
                            .pt(px(8.))
                            .px(px(4.))
                            .border_t_1()
                            .border_color(subtle_white(0.08))
                            .text_xs()
                            .text_color(hex_rgba(0x8A8F9E, 0.90))
                            .child("Tab / ↑↓ Cycle  ·  Enter Switch  ·  Esc Cancel"),
                    )
                    .with_animation(
                        "tab-switcher-enter",
                        Animation::new(Duration::from_millis(210)).with_easing(poured_spring_curve),
                        |el, delta| {
                            el.mt(px((1.0 - delta) * -9.0))
                                .opacity(delta.clamp(0.0, 1.0))
                        },
                    ),
            )
    }
}

/// Opens the centered MRU visual tab switcher popup over `host_bounds`.
pub fn open_tab_switcher(
    controller: Entity<BrowserController>,
    items: Vec<TabSwitcherItem>,
    initial_index: usize,
    host_bounds: Bounds<Pixels>,
    cx: &mut App,
) -> gpui::Task<gpui::Result<WindowHandle<TabSwitcherWindow>>> {
    let rows = items.len().max(1) as f32;
    let win_h = (HEADER_HEIGHT + rows * ROW_STRIDE + FOOTER_HEIGHT + OUTER_PAD * 2.0).min(MAX_HEIGHT);
    let width = px(SWITCHER_WIDTH);
    let height = px(win_h);

    let (display_id, display_bounds) = {
        let ctrl = controller.read(cx);
        (ctrl.main_display_id, ctrl.main_display_bounds)
    };

    let bounds = if host_bounds.size.width > px(0.) && host_bounds.size.height > px(0.) {
        let x = host_bounds.origin.x + (host_bounds.size.width - width) * 0.5;
        let y = host_bounds.origin.y + (host_bounds.size.height - height) * 0.5;
        let raw = Bounds {
            origin: point(x, y),
            size: size(width, height),
        };
        clamp_bounds_to_display(raw, display_bounds)
    } else {
        Bounds::centered(display_id, size(width, height), cx)
    };

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };

    cx.open_window(options, move |window, cx| {
        crate::popup_frame::strip_popup_window_frame(window);
        cx.new(|cx| TabSwitcherWindow::new(controller, items, initial_index, window, cx))
    })
}

fn clamp_bounds_to_display(mut bounds: Bounds<Pixels>, display: Option<Bounds<Pixels>>) -> Bounds<Pixels> {
    if let Some(d) = display {
        let min_x = d.origin.x + px(8.);
        let min_y = d.origin.y + px(8.);
        let max_x = (d.origin.x + d.size.width - bounds.size.width - px(8.)).max(min_x);
        let max_y = (d.origin.y + d.size.height - bounds.size.height - px(8.)).max(min_y);
        bounds.origin.x = bounds.origin.x.clamp(min_x, max_x);
        bounds.origin.y = bounds.origin.y.clamp(min_y, max_y);
    }
    bounds
}

fn fallback_monogram(title: &str, host: &str) -> String {
    title
        .trim()
        .chars()
        .find(|c| c.is_alphanumeric())
        .or_else(|| host.trim().chars().find(|c| c.is_alphanumeric()))
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "•".to_owned())
}
