//! Full-viewport History page (`arona://history`, `Ctrl+H`): search, day groups, delete, clear all.

use std::sync::Arc;

use crate::theme_util::spx;
use crate::theme_util::ink;
use arona_core::url_util::display_host;
use arona_core::HistoryEntry;
use chrono::{DateTime, Local, NaiveDate, Utc};
use gpui::{
    AnyElement, ClickEvent, Context, Entity, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};

use crate::PagesView;
use crate::downloads_page::{linear_canvas, linear_card, pill_btn};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{Icon, ctrl_svg, hex_rgba, icon_btn, obsidian_or, subtle_white};

/// Persistent search & UI state owned by `PagesView` for `arona://history`.
pub struct HistoryInputs {
    pub search: Entity<TextField>,
    pub scroll_handle: UniformListScrollHandle,
    pub closed_expanded: bool,
    /// Last built row list, reused while [`rows_key`] is unchanged.
    rows: Option<(u64, Arc<Vec<HistoryRowItem>>, usize)>,
}

#[derive(Clone)]
enum HistoryRowItem {
    Day(SharedString),
    Entry(HistoryEntry),
}

/// Fingerprint of everything the row list depends on: every entry, the query and today's date
/// (day labels). ponytail: O(n) hash per render; switch to a history revision counter in
/// arona_core once one exists.
fn rows_key(history: &[HistoryEntry], query: &str, today: NaiveDate) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (query, today, history.len()).hash(&mut h);
    for e in history {
        (&e.url, &e.title, e.visited_at, e.visit_count).hash(&mut h);
    }
    h.finish()
}

/// Filters by `query`, sorts newest first and groups by local day. Returns rows and match count.
fn build_rows(history: &[HistoryEntry], query: &str, today: NaiveDate) -> (Vec<HistoryRowItem>, usize) {
    let mut indexed: Vec<(DateTime<Utc>, usize)> = history
        .iter()
        .enumerate()
        .filter(|(_, h)| {
            query.is_empty() || contains_ascii_ci(&h.title, query) || contains_ascii_ci(&h.url, query)
        })
        .map(|(idx, h)| (h.visited_at, idx))
        .collect();
    let match_count = indexed.len();
    indexed.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut rows = Vec::with_capacity(match_count + 8);
    let mut current_day: Option<NaiveDate> = None;
    for (_, idx) in indexed {
        let entry = &history[idx];
        let local: DateTime<Local> = entry.visited_at.into();
        let day = local.date_naive();
        if current_day != Some(day) {
            current_day = Some(day);
            rows.push(HistoryRowItem::Day(day_label(day, today).into()));
        }
        rows.push(HistoryRowItem::Entry(entry.clone()));
    }
    (rows, match_count)
}

impl HistoryInputs {
    pub fn new(window: &mut Window, cx: &mut Context<PagesView>) -> (Self, Vec<Subscription>) {
        let search = cx.new(|cx| TextField::new("Search history by title or URL...", false, window, cx));
        let sub = cx.subscribe_in(&search, window, |_, _, ev, _, cx| {
            if matches!(ev, TextFieldEvent::Changed(_)) {
                cx.notify();
            }
        });
        (
            Self {
                search,
                scroll_handle: UniformListScrollHandle::new(),
                closed_expanded: true,
                rows: None,
            },
            vec![sub],
        )
    }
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
    window: &mut Window,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let (search_input, scroll_handle, closed_expanded) = {
        let inputs = win.ensure_history_inputs(window, cx);
        (
            inputs.search.clone(),
            inputs.scroll_handle.clone(),
            inputs.closed_expanded,
        )
    };
    crate::sync_field_colors(&search_input, linear_card(), &win.controller, cx);
    let theme = arona_core::appearance::active_theme(&win.controller.read(cx).data);
    let compact = crate::is_compact(window);
    let touch = crate::touch_ui(window);
    let today = Local::now().date_naive();
    let (query_is_empty, total, confirm_clear, match_count, items_arc, recently_closed): (
        bool,
        usize,
        bool,
        usize,
        Arc<Vec<HistoryRowItem>>,
        Vec<arona_core::ArchivedTab>,
    ) = {
        let query = search_input.read(cx).text().trim();
        let ctrl = win.controller.read(cx);
        let history = &ctrl.data.history;
        let key = rows_key(history, query, today);
        let cache = &mut win.history_inputs.as_mut().expect("history_inputs initialized").rows;
        if cache.as_ref().is_none_or(|(k, _, _)| *k != key) {
            let (rows, n) = build_rows(history, query, today);
            *cache = Some((key, Arc::new(rows), n));
        }
        let (_, items, match_count) = cache.as_ref().expect("rows just built");
        let recently_closed = ctrl.data.archived.iter().rev().take(10).cloned().collect();
        (
            query.is_empty(),
            history.len(),
            ctrl.confirm_clear_history,
            *match_count,
            Arc::clone(items),
            recently_closed,
        )
    };

    let hover_bg = subtle_white(0.055);
    let item_count = items_arc.len();
    let ctrl_handle = win.controller.clone();
    let history_body: AnyElement = if item_count == 0 {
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
            .into_any_element()
    } else {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                uniform_list("history-uniform-list", item_count, move |range, _, _cx| {
                    let items = Arc::clone(&items_arc);
                    let mut out = Vec::with_capacity(range.len());
                    for i in range {
                        let el = match &items[i] {
                            HistoryRowItem::Day(label) => div()
                                .id(SharedString::from(format!("hist-day-{i}")))
                                .h(spx(36.))
                                .w_full()
                                .flex()
                                .items_end()
                                .pb(px(6.))
                                .text_xs()
                                .text_color(hex_rgba(ink(0x8A8F9E, true), 0.95))
                                .child(label.clone())
                                .into_any_element(),
                            HistoryRowItem::Entry(entry) => {
                                let local: DateTime<Local> = entry.visited_at.into();
                                let open_url = entry.url.clone();
                                let del_url = entry.url.clone();
                                let ctrl_open = ctrl_handle.clone();
                                let ctrl_del = ctrl_handle.clone();
                                let title = if entry.title.trim().is_empty() {
                                    display_host(&entry.url)
                                } else {
                                    entry.title.clone()
                                };
                                div()
                                    .id(SharedString::from(format!("hist-row-{i}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .px(px(12.))
                                    .h(spx(36.))
                                    .w_full()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hover_bg))
                                    .on_click(move |_: &ClickEvent, _, cx| {
                                        let url = open_url.clone();
                                        ctrl_open.update(cx, |c, cx| {
                                            c.open_url_in_new_tab(url, true, cx);
                                        });
                                    })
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
                                            .max_w(px(if compact { 96. } else { 220. }))
                                            .text_size(spx(11.))
                                            .text_color(hex_rgba(ink(0x8A8F9E, true), 0.9))
                                            .truncate()
                                            .child(SharedString::from(display_host(&entry.url))),
                                    )
                                    .child(
                                        icon_btn(
                                            SharedString::from(format!("hist-del-{i}")),
                                            ctrl_svg(
                                                Icon::Close,
                                                12.,
                                                hex_rgba(ink(0x9BA1B0, true), 0.85),
                                            ),
                                            subtle_white(0.08),
                                        )
                                        .when(touch, |d| d.min_w(px(36.)).min_h(px(36.)))
                                        .on_click(move |_: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            let url = del_url.clone();
                                            ctrl_del.update(cx, |c, cx| {
                                                c.delete_history_entry(url, cx);
                                            });
                                        }),
                                    )
                                    .into_any_element()
                            }
                        };
                        out.push(el);
                    }
                    out
                })
                .track_scroll(&scroll_handle)
                .size_full(),
            )
            .into_any_element()
    };

    let clear_controls = if confirm_clear {
        div()
            .flex()
            .flex_wrap()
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

    let summary = if query_is_empty {
        format!("{total} entries")
    } else {
        format!("{match_count} of {total} entries match")
    };

    let closed_strip = if recently_closed.is_empty() {
        None
    } else {
        let closed_count = recently_closed.len();
        let closed_rows: Vec<AnyElement> = if closed_expanded {
            recently_closed
                .into_iter()
                .enumerate()
                .map(|(i, archived)| {
                    let archived_id = archived.id;
                    let local: DateTime<Local> = archived.archived_at.into();
                    let title = if archived.title.trim().is_empty() {
                        display_host(&archived.url)
                    } else {
                        archived.title
                    };
                    div()
                        .id(SharedString::from(format!("hist-closed-{i}")))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded_md()
                        .hover(move |s| s.bg(hover_bg))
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
                                .truncate()
                                .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                                .child(SharedString::from(title)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .max_w(px(180.))
                                .text_size(spx(11.))
                                .truncate()
                                .text_color(hex_rgba(ink(0x8A8F9E, true), 0.9))
                                .child(SharedString::from(display_host(&archived.url))),
                        )
                        .child(
                            pill_btn(
                                SharedString::from(format!("hist-closed-restore-{i}")),
                                "Restore",
                                false,
                                &theme,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .update(cx, |c, cx| c.restore_archived_tab(archived_id, cx));
                            })),
                        )
                        .into_any_element()
                })
                .collect()
        } else {
            Vec::new()
        };

        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(12.))
                .rounded_lg()
                .bg(hex_rgba(
                    linear_card(),
                    (0.72 * crate::theme_util::surface_alphas().3).max(0.14),
                ))
                .border_1()
                .border_color(subtle_white(0.07))
                .child(
                    div()
                        .id("hist-closed-toggle")
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(inputs) = this.history_inputs.as_mut() {
                                inputs.closed_expanded = !inputs.closed_expanded;
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(ctrl_svg(
                                    if closed_expanded {
                                        Icon::ChevronDown
                                    } else {
                                        Icon::ChevronRight
                                    },
                                    13.,
                                    hex_rgba(ink(0x9BA1B0, true), 0.9),
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                                        .child(format!("Recently closed ({closed_count})")),
                                ),
                        )
                        .child(
                            div()
                                .text_size(spx(11.))
                                .text_color(hex_rgba(ink(0x8A8F9E, true), 0.9))
                                .child(if closed_expanded { "Hide" } else { "Show" }),
                        ),
                )
                .when(closed_expanded, |d| {
                    d.child(div().flex().flex_col().gap(px(2.)).children(closed_rows))
                }),
        )
    };

    let canvas_rgb = obsidian_or(theme.frame_bg, linear_canvas());
    div()
        .id("history-content-scroll")
        .flex_1()
        .h_full()
        .min_h_0()
        .bg(hex_rgba(canvas_rgb, crate::theme_util::surface_alphas().1))
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .max_w(px(820.))
                .px(px(if compact { 14. } else { 32. }))
                .pt(px(if compact { 16. } else { 28. }))
                .pb(px(16.))
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .when(compact, |d| d.flex_wrap().gap(px(8.)))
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
                .when_some(closed_strip, |d, strip| d.child(strip))
                .child(history_body),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The row cache key must move on any content edit (not just length) and on query/day changes.
    #[test]
    fn rows_key_tracks_history_query_and_day() {
        let at = |s: i64| DateTime::<Utc>::from_timestamp(s, 0).unwrap();
        let entry = |u: &str, s| HistoryEntry { url: u.into(), title: u.into(), visited_at: at(s), visit_count: 1 };
        let mut h = vec![entry("https://a.com", 100), entry("https://b.com", 200), entry("https://c.com", 300)];
        let today = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let k = rows_key(&h, "", today);
        assert_eq!(k, rows_key(&h, "", today));
        assert_ne!(k, rows_key(&h, "b", today));
        assert_ne!(k, rows_key(&h, "", today.succ_opt().unwrap()));
        h[1].title = "Renamed".into();
        let renamed = rows_key(&h, "", today);
        assert_ne!(k, renamed);
        h.remove(0);
        assert_ne!(renamed, rows_key(&h, "", today));

        let (rows, n) = build_rows(&h, "renamed", today);
        assert_eq!(n, 1);
        assert!(matches!(&rows[..], [HistoryRowItem::Day(_), HistoryRowItem::Entry(e)] if e.title == "Renamed"));
    }
}
