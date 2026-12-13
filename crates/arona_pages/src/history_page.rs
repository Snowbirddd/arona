//! Full-viewport History page (`arona://history`, `Ctrl+H`): search, day groups, delete, clear all.

use crate::theme_util::spx;
use crate::theme_util::ink;
use arona_core::url_util::display_host;
use arona_core::{HistoryEntry, SpaceTheme};
use arona_motion::ColorRgba;
use chrono::{DateTime, Local, NaiveDate, Utc};
use gpui::{
    AnyElement, ClickEvent, Context, Entity, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::*, px,
};

use crate::PagesView;
use crate::downloads_page::{linear_canvas, linear_card, pill_btn};
use crate::state::BrowserController;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{Icon, ctrl_svg, hex_rgba, icon_btn, obsidian_or, subtle_white};

// ponytail: renders at most this many matches; switch to `uniform_list` if people need to scroll 5000 rows.
const MAX_ROWS: usize = 500;

/// Persistent search input owned by `PagesView` for `arona://history`.
pub struct HistoryInputs {
    pub search: Entity<TextField>,
}

impl HistoryInputs {
    pub fn new(window: &mut Window, cx: &mut Context<PagesView>) -> (Self, Vec<Subscription>) {
        let search = cx.new(|cx| TextField::new("Search history by title or URL...", false, window, cx));
        let sub = cx.subscribe_in(&search, window, |_, _, ev, _, cx| {
            if matches!(ev, TextFieldEvent::Changed(_)) {
                cx.notify();
            }
        });
        (Self { search }, vec![sub])
    }

    fn sync_colors(&self, controller: &Entity<BrowserController>, cx: &mut Context<PagesView>) {
        let theme = active_theme(controller, cx);
        self.search.update(cx, |input, cx| {
            input.set_colors(linear_card(), theme.border, theme.accent, ink(0xF5F6FA, false), ink(0x8A8F9E, true), cx);
        });
    }
}

fn active_theme(controller: &Entity<BrowserController>, cx: &Context<PagesView>) -> SpaceTheme {
    arona_core::appearance::active_theme(&controller.read(cx).data)
}

/// Zero-allocation ASCII case-insensitive substring check.
pub(crate) fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let n = needle.as_bytes();
    if n.is_empty() {
        return true;
    }
    let h = haystack.as_bytes();
    h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn day_label(day: NaiveDate, today: NaiveDate) -> String {
    match (today - day).num_days() {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ => day.format("%A, %B %-d, %Y").to_string(),
    }
}

/// Renders the full-viewport History page.
pub fn render_history_page(
    win: &mut PagesView,
    _frame_bg: ColorRgba,
    _accent: ColorRgba,
    window: &mut Window,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let search_input = {
        let inputs = win.ensure_history_inputs(window, cx);
        inputs.search.clone()
    };
    if let Some(inputs) = win.history_inputs.as_ref() {
        inputs.sync_colors(&win.controller, cx);
    }
    let theme = active_theme(&win.controller, cx);
    let (query_is_empty, total, confirm_clear, match_count, matches): (
        bool,
        usize,
        bool,
        usize,
        Vec<HistoryEntry>,
    ) = {
        let query = search_input.read(cx).text().trim();
        let query_is_empty = query.is_empty();
        let ctrl = win.controller.read(cx);
        let mut indexed: Vec<(DateTime<Utc>, usize)> = ctrl
            .data
            .history
            .iter()
            .enumerate()
            .filter(|(_, h)| {
                query_is_empty
                    || contains_ascii_ci(&h.title, query)
                    || contains_ascii_ci(&h.url, query)
            })
            .map(|(idx, h)| (h.visited_at, idx))
            .collect();
        let match_count = indexed.len();
        let order = |a: &(DateTime<Utc>, usize), b: &(DateTime<Utc>, usize)| {
            b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1))
        };
        if indexed.len() > MAX_ROWS {
            indexed.select_nth_unstable_by(MAX_ROWS - 1, order);
            indexed.truncate(MAX_ROWS);
        }
        indexed.sort_unstable_by(order);
        let matches = indexed
            .into_iter()
            .map(|(_, idx)| ctrl.data.history[idx].clone())
            .collect();
        (
            query_is_empty,
            ctrl.data.history.len(),
            ctrl.confirm_clear_history,
            match_count,
            matches,
        )
    };

    let hover_bg = subtle_white(0.055);
    let today = Local::now().date_naive();
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut current_day: Option<NaiveDate> = None;
    for (i, entry) in matches.into_iter().enumerate() {
        let local: DateTime<Local> = entry.visited_at.into();
        let day = local.date_naive();
        if current_day != Some(day) {
            current_day = Some(day);
            rows.push(
                div()
                    .pt(px(if i == 0 { 0. } else { 14. }))
                    .pb(px(4.))
                    .text_xs()
                    .text_color(hex_rgba(ink(0x8A8F9E, true), 0.95))
                    .child(day_label(day, today))
                    .into_any_element(),
            );
        }
        let open_url = entry.url.clone();
        let del_url = entry.url.clone();
        let title = if entry.title.trim().is_empty() {
            display_host(&entry.url)
        } else {
            entry.title.clone()
        };
        rows.push(
            div()
                .id(SharedString::from(format!("hist-row-{i}")))
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(12.))
                .h(spx(36.))
                .rounded_md()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let url = open_url.clone();
                    this.controller
                        .update(cx, |c, cx| c.open_url_in_new_tab(url, true, cx));
                }))
                .child(
                    div()
                        .flex_none()
                        .w(px(40.))
                        .text_size(spx(11.))
                        .text_color(hex_rgba(ink(0x6B7080, true), 0.95))
                        .child(local.format("%H:%M").to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                        .truncate()
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(px(220.))
                        .text_size(spx(11.))
                        .text_color(hex_rgba(ink(0x8A8F9E, true), 0.9))
                        .truncate()
                        .child(SharedString::from(display_host(&entry.url))),
                )
                .child(
                    icon_btn(
                        SharedString::from(format!("hist-del-{i}")),
                        ctrl_svg(Icon::Close, 12., hex_rgba(ink(0x9BA1B0, true), 0.85)),
                        subtle_white(0.08),
                    )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let url = del_url.clone();
                            this.controller
                                .update(cx, |c, cx| c.delete_history_entry(url, cx));
                        })),
                )
                .into_any_element(),
        );
    }
    if rows.is_empty() {
        rows.push(
            div()
                .py(px(42.))
                .flex()
                .justify_center()
                .text_sm()
                .text_color(hex_rgba(ink(0xC8CDD8, true), 0.92))
                .child(if query_is_empty {
                    "No browsing history yet"
                } else {
                    "No history matches your search"
                })
                .into_any_element(),
        );
    }

    let clear_controls = if confirm_clear {
        div()
            .flex()
            .gap(px(6.))
            .child(
                pill_btn("hist-clear-confirm", "Confirm: Clear All History", true, &theme).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| c.clear_all_history(cx));
                    }),
                ),
            )
            .child(
                pill_btn("hist-clear-cancel", "Cancel", false, &theme).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.confirm_clear_history = false;
                            cx.notify();
                        });
                    },
                )),
            )
    } else {
        div().child(
            pill_btn("hist-clear", "Clear All History", false, &theme)
                .when(total == 0, |d| d.opacity(0.5))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if total > 0 {
                        this.controller.update(cx, |c, cx| c.clear_all_history(cx));
                    }
                })),
        )
    };

    let summary = if match_count > MAX_ROWS {
        format!("{total} entries · showing {MAX_ROWS} of {match_count} matches")
    } else if query_is_empty {
        format!("{total} entries")
    } else {
        format!("{match_count} of {total} entries match")
    };

    let canvas_rgb = obsidian_or(theme.frame_bg, linear_canvas());
    div()
        .id("history-content-scroll")
        .flex_1()
        .h_full()
        .min_h_0()
        .overflow_y_scroll()
        .bg(hex_rgba(canvas_rgb, 1.0))
        // Column so the content's height can exceed the window; a row sized it to the window.
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .w_full()
                .max_w(px(820.))
                .px(px(32.))
                .py(px(28.))
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pb(px(10.))
                        .border_b_1()
                        .border_color(subtle_white(0.07))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_base()
                                        .text_color(hex_rgba(ink(0xF5F6FA, false), 1.0))
                                        .child("History"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(hex_rgba(ink(0x8A8F9E, true), 0.95))
                                        .child(summary),
                                ),
                        )
                        .child(clear_controls),
                )
                .child(search_input)
                .child(div().flex().flex_col().gap(px(2.)).children(rows)),
        )
        .into_any_element()
}
