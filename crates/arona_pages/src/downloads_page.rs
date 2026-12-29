//! Full-viewport Linear-styled Downloads Page (`arona://downloads`, `Ctrl+J`).

use arona_ui_kit::motion::{Tactile as _, glide, glide_scope};
use crate::theme_util::spx;
use crate::theme_util::ink;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use arona_core::url_util::display_host;
use arona_core::{DownloadEntry, DownloadStatus, SpaceTheme};
use chrono::{DateTime, Utc};
use uuid::Uuid;
use gpui::{
    AnimationExt, AnyElement, ClickEvent, Context, Div, ElementId, Entity, InteractiveElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::*, px,
};

use crate::PagesView;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{
    Icon, linear_ctrl, linear_rail, ctrl_svg, format_bytes, hex_rgba, icon_btn, obsidian_or,
    subtle_white,
};

pub(crate) use crate::theme_util::{linear_canvas, linear_card};

pub use arona_state::DownloadsFilter;

/// How long cached on-disk existence results live while the Downloads page remains open.
const FILE_EXISTS_TTL: Duration = Duration::from_secs(3);

/// Persistent GPUI search input owned by `PagesView` for `arona://downloads`.
pub struct DownloadsInputs {
    pub search: Entity<TextField>,
    /// Completed downloads' on-disk check by id, as (save_path, exists). Cleared when the page
    /// opens (see `PagesView::new`) or once `FILE_EXISTS_TTL` elapses; re-checked on path change.
    pub(crate) file_exists: HashMap<Uuid, (String, bool)>,
    /// When `file_exists` was last cleared/refreshed so external deletes/moves do not stay stale.
    pub(crate) file_exists_checked_at: Instant,
    /// `downloads_page_open` at the last controller notify, to detect the page opening.
    pub(crate) was_open: bool,
}

/// Whether a completed download's file is on disk; stats only on a cache miss or path change.
fn file_exists_cached(cache: &mut HashMap<Uuid, (String, bool)>, dl: &DownloadEntry) -> bool {
    if dl.status != DownloadStatus::Completed || dl.save_path.is_empty() {
        return false;
    }
    match cache.get(&dl.id) {
        Some((path, exists)) if *path == dl.save_path => *exists,
        _ => {
            let exists = Path::new(&dl.save_path).exists();
            cache.insert(dl.id, (dl.save_path.clone(), exists));
            exists
        }
    }
}

impl DownloadsInputs {
    pub fn new(window: &mut Window, cx: &mut Context<PagesView>) -> (Self, Vec<Subscription>) {
        let search =
            cx.new(|cx| TextField::new("Filter downloads by filename or URL...", false, window, cx));
        let sub_search = cx.subscribe_in(&search, window, |_, _, ev, _, cx| {
            if matches!(ev, TextFieldEvent::Changed(_)) {
                cx.notify();
            }
        });
        (
            Self {
                search,
                file_exists: HashMap::new(),
                file_exists_checked_at: Instant::now(),
                was_open: false,
            },
            vec![sub_search],
        )
    }
}

pub(crate) fn pill_btn(
    id: impl Into<ElementId>,
    label: &str,
    selected: bool,
    theme: &SpaceTheme,
) -> gpui::Stateful<Div> {
    // ponytail: Android-only touch sizing (no Window here).
    crate::theme_util::pill_btn(id, label, selected, 26., 10., theme)
        .when(cfg!(target_os = "android"), |d| d.min_h(px(36.)))
}

fn format_timestamp(dt: DateTime<Utc>) -> String {
    crate::theme_util::format_relative_timestamp(dt)
}

fn file_badge_icon(filename: &str) -> Icon {
    let Some(ext) = Path::new(filename).extension().and_then(|e| e.to_str()) else {
        return Icon::Download;
    };
    let any = |list: &[&str]| list.iter().any(|candidate| ext.eq_ignore_ascii_case(candidate));
    if any(&["zip", "7z", "rar", "tar", "gz", "xz", "crx"]) {
        Icon::Package
    } else if any(&["exe", "msi", "msix", "bat", "ps1"]) {
        Icon::AppWindow
    } else if any(&["pdf", "doc", "docx", "txt", "md", "csv", "json"]) {
        Icon::File
    } else if any(&["png", "jpg", "jpeg", "webp", "gif", "svg", "ico"]) {
        Icon::Image
    } else if any(&["mp4", "mkv", "webm", "mov", "avi"]) {
        Icon::Film
    } else if any(&["mp3", "wav", "flac", "ogg", "m4a"]) {
        Icon::Music
    } else {
        Icon::Download
    }
}

/// Renders the full-viewport Linear-styled Downloads page (`arona://downloads`).
pub fn render_downloads_page(
    win: &mut PagesView,
    window: &mut Window,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    win.ensure_downloads_inputs(window, cx);
    let search_input = {
        let inputs = win
            .downloads_inputs
            .as_ref()
            .expect("downloads_inputs initialized");
        crate::sync_field_colors(&inputs.search, linear_card(), &win.controller, cx);
        inputs.search.clone()
    };

    let (
        query_is_empty,
        filter,
        theme,
        count_all,
        count_active,
        count_completed,
        count_failed,
        filtered,
    ) = {
        let search_query = search_input.read(cx).text().trim();
        let query_is_empty = search_query.is_empty();
        let ctrl = win.controller.read(cx);
        let filter = ctrl.downloads_filter;
        let theme = arona_core::appearance::active_theme(&ctrl.data);
        let downloads = &ctrl.data.downloads;

        let count_all = downloads.len();
        let (mut count_active, mut count_completed, mut count_failed) = (0usize, 0usize, 0usize);
        for d in downloads {
            match d.status {
                DownloadStatus::InProgress => count_active += 1,
                DownloadStatus::Completed => count_completed += 1,
                DownloadStatus::Canceled | DownloadStatus::Interrupted => count_failed += 1,
            }
        }

        let filtered: Vec<DownloadEntry> = downloads
            .iter()
            .rev()
            .filter(|dl| filter.matches(dl))
            .filter(|dl| {
                query_is_empty
                    || crate::history_page::contains_ascii_ci(&dl.filename, search_query)
                    || crate::history_page::contains_ascii_ci(&dl.url, search_query)
            })
            .cloned()
            .collect();

        (
            query_is_empty,
            filter,
            theme,
            count_all,
            count_active,
            count_completed,
            count_failed,
            filtered,
        )
    };

    let count_for = |f: DownloadsFilter| match f {
        DownloadsFilter::All => count_all,
        DownloadsFilter::Active => count_active,
        DownloadsFilter::Completed => count_completed,
        DownloadsFilter::Failed => count_failed,
    };

    let hover_bg = subtle_white(0.055);
    let nav_rows: Vec<_> = DownloadsFilter::ALL
        .iter()
        .map(|&f| {
            let active = f == filter;
            let cnt = count_for(f);
            div()
                .id(SharedString::from(format!("dl-nav-{f:?}")))
                .relative()
                .flex()
                .items_center()
                .justify_between()
                .h(spx(28.))
                .px(px(10.))
                .rounded_md()
                .text_xs()
                .when(active, |d| {
                    d.bg(subtle_white(0.08)).text_color(hex_rgba(ink(0xF5F6FA, false), 1.0))
                })
                .when(!active, |d| {
                    d.text_color(hex_rgba(ink(0x8A8F9E, true), 0.96))
                        .hover(move |s| s.bg(hover_bg).text_color(hex_rgba(ink(0xE2E5EE, false), 1.0)))
                })
                .child(
                    div()
                        .id("mark")
                        .absolute()
                        .left(px(0.))
                        .top(px(6.))
                        .w(px(2.))
                        .h(spx(16.))
                        .rounded_full()
                        .bg(hex_rgba(theme.accent, 0.95))
                        .opacity(if active { 1.0 } else { 0.0 })
                        .eased(),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("icon")
                                .w(px(14.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(if active { 0.95 } else { 0.65 })
                                .eased()
                                .child(
                                    ctrl_svg(
                                        f.icon(),
                                        12.,
                                        hex_rgba(if active { ink(0xF5F6FA, false) } else { ink(0x8A8F9E, true) }, 1.0),
                                    )
                                    .id("glyph")
                                    .eased(),
                                ),
                        )
                        .child(f.label()),
                )
                .child(
                    div()
                        .id("count")
                        .px(px(6.))
                        .py(px(1.))
                        .rounded_full()
                        .bg(subtle_white(0.07))
                        .text_size(spx(10.))
                        .text_color(hex_rgba(ink(0x9BA1B0, true), 0.92))
                        .opacity(if cnt > 0 { 1.0 } else { 0.0 })
                        .eased()
                        .child(cnt.to_string()),
                )
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.downloads_filter = f;
                        cx.notify();
                    });
                }))
        })
        .collect();

    let compact = crate::is_compact(window);
    let touch = crate::touch_ui(window);
    let open_btn = |cx: &mut Context<PagesView>| {
        pill_btn("dl-open-folder", "Open Downloads Folder", false, &theme).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                this.controller
                    .update(cx, |c, cx| c.open_downloads_folder(cx));
            },
        ))
    };
    let clear_btn = |cx: &mut Context<PagesView>| {
        pill_btn("dl-clear-done", "Clear Completed", false, &theme).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                this.controller
                    .update(cx, |c, cx| c.clear_completed_downloads(cx));
            },
        ))
    };

    // Compact (phone) layout: title, scrollable filter pills, folder/clear buttons on top.
    let compact_strip = if compact {
        let pills: Vec<_> = DownloadsFilter::ALL
            .iter()
            .map(|&f| {
                let cnt = count_for(f);
                pill_btn(
                    SharedString::from(format!("dl-pill-{f:?}")),
                    &format!("{} {cnt}", f.label()),
                    f == filter,
                    &theme,
                )
                .flex_none()
                .whitespace_nowrap()
                .when(touch, |d| d.min_h(px(36.)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.downloads_filter = f;
                        cx.notify();
                    });
                }))
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w_full()
                .gap(px(8.))
                .px(px(14.))
                .pt(px(12.))
                .pb(px(10.))
                .bg(hex_rgba(linear_rail(), crate::theme_util::surface_alphas().2))
                .border_b_1()
                .border_color(subtle_white(0.06))
                .child(
                    div()
                        .text_sm()
                        .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                        .child("Downloads"),
                )
                .child(
                    div()
                        .id("dl-pill-scroll")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .w_full()
                        .min_w_0()
                        .overflow_x_scroll()
                        .children(pills),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(open_btn(cx).when(touch, |d| d.min_h(px(36.))))
                        .child(clear_btn(cx).when(touch, |d| d.min_h(px(36.)))),
                ),
        )
    } else {
        None
    };

    let left_rail = div()
        .flex()
        .flex_col()
        .justify_between()
        .w(px(208.))
        .flex_none()
        .h_full()
        .bg(hex_rgba(linear_rail(), crate::theme_util::surface_alphas().2))
        .border_r_1()
        .border_color(subtle_white(0.06))
        .px(px(12.))
        .py(px(18.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(
                    div()
                        .px(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_sm()
                                .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                                .child("Downloads"),
                        )
                        .child(
                            div()
                                .text_size(spx(10.))
                                .text_color(hex_rgba(ink(0x6B7080, true), 0.85))
                                .child("arona://downloads"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .px(px(10.))
                                .pb(px(4.))
                                .text_size(spx(10.))
                                .text_color(hex_rgba(ink(0x6B7080, true), 0.9))
                                .child("STATUS"),
                        )
                        .children(nav_rows),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .pt(px(10.))
                .border_t_1()
                .border_color(subtle_white(0.05))
                .child(open_btn(cx))
                .child(clear_btn(cx)),
        );

    const MAX_DOWNLOAD_CARDS: usize = 150;
    let file_exists: Vec<bool> = {
        let inputs = win
            .downloads_inputs
            .as_mut()
            .expect("downloads_inputs initialized");
        if inputs.file_exists_checked_at.elapsed() >= FILE_EXISTS_TTL {
            inputs.file_exists.clear();
            inputs.file_exists_checked_at = Instant::now();
        }
        let cache = &mut inputs.file_exists;
        filtered.iter().take(MAX_DOWNLOAD_CARDS).map(|dl| file_exists_cached(cache, dl)).collect()
    };
    let item_cards: Vec<AnyElement> = if filtered.is_empty() {
        vec![
            glide(
                "dl-empty",
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .py(px(42.))
                    .px(px(20.))
                    .rounded_lg()
                    .bg(hex_rgba(linear_card(), crate::theme_util::surface_alphas().3))
                    .border_1()
                    .border_color(subtle_white(0.07))
                    .child(
                        div()
                            .text_sm()
                            .text_color(hex_rgba(ink(0xC8CDD8, true), 0.92))
                            .child(if query_is_empty {
                                "No downloads here yet"
                            } else {
                                "No downloads match your filter"
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(hex_rgba(ink(0x6B7080, true), 0.9))
                            .child("Files you download in Arona appear here with live progress and quick actions."),
                    ),
            )
            .into_any_element(),
        ]
    } else {
        // ponytail: render only the newest MAX_DOWNLOAD_CARDS; use search to reach older ones.
        filtered
            .into_iter()
            .take(MAX_DOWNLOAD_CARDS)
            .enumerate()
            .map(|(i, dl)| {
                let dl_id = dl.id;
                let cef_id = dl.cef_download_id;
                let save_path = dl.save_path.clone();
                let url = dl.url.clone();
                let has_path = !save_path.is_empty();
                // Cached; the Open / Show in Folder handlers still check the disk on click.
                let file_exists = file_exists[i];
                let i = dl_id;
                let host = display_host(&dl.url);
                let time_str = format_timestamp(dl.started_at);

                let progress_ratio = if dl.total_bytes > 0 {
                    (dl.received_bytes as f32 / dl.total_bytes as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let pct = (progress_ratio * 100.0).round() as u32;

                let (status_label, status_col) = match dl.status {
                    DownloadStatus::InProgress if dl.paused => {
                        (format!("Paused · {pct}%"), 0xfbbf24)
                    }
                    DownloadStatus::InProgress => (
                        if dl.total_bytes > 0 {
                            format!("Downloading · {pct}%")
                        } else {
                            "Downloading...".to_owned()
                        },
                        theme.accent,
                    ),
                    DownloadStatus::Completed => ("Completed".to_owned(), 0x34d399),
                    DownloadStatus::Canceled => ("Canceled".to_owned(), 0x94a3b8),
                    DownloadStatus::Interrupted => ("Failed".to_owned(), 0xf87171),
                };

                let mut meta_parts: Vec<String> = Vec::new();
                if dl.status == DownloadStatus::InProgress {
                    if dl.total_bytes > 0 {
                        meta_parts.push(format!(
                            "{} / {}",
                            format_bytes(dl.received_bytes),
                            format_bytes(dl.total_bytes)
                        ));
                    } else if dl.received_bytes > 0 {
                        meta_parts.push(format_bytes(dl.received_bytes));
                    }
                    if dl.speed_bps > 0 {
                        meta_parts.push(format!("{}/s", format_bytes(dl.speed_bps)));
                    }
                } else if dl.total_bytes > 0 {
                    meta_parts.push(format_bytes(dl.total_bytes));
                } else if dl.received_bytes > 0 {
                    meta_parts.push(format_bytes(dl.received_bytes));
                }
                if !host.is_empty() && host != "New Tab" {
                    meta_parts.push(host);
                }
                meta_parts.push(time_str);
                let meta_line = meta_parts.join(" · ");

                let path_for_open = save_path.clone();
                let path_for_copy_img = save_path.clone();
                let path_for_reveal = save_path;
                let url_for_copy = url;

                let card = div()
                    .id(SharedString::from(format!("dl-card-{i}")))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(14.))
                    .rounded_lg()
                    .bg(hex_rgba(linear_card(), 1.0))
                    .border_1()
                    .border_color(subtle_white(0.07))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .when(compact, |d| d.flex_wrap())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .flex_1()
                                    .min_w(px(if compact { 200. } else { 0. }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(32.))
                                            .h(spx(32.))
                                            .flex_none()
                                            .rounded_md()
                                            .bg(hex_rgba(linear_ctrl(), 1.0))
                                            .border_1()
                                            .border_color(subtle_white(0.08))
                                            .child(ctrl_svg(
                                                file_badge_icon(&dl.filename),
                                                16.,
                                                hex_rgba(ink(0xF5F6FA, false), 0.9),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(hex_rgba(ink(0xF5F6FA, false), 0.98))
                                                            .truncate()
                                                            .child(SharedString::from(
                                                                dl.filename.clone(),
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("status")
                                                            .flex_none()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded_sm()
                                                            .bg(hex_rgba(status_col, 0.16))
                                                            .text_size(spx(10.))
                                                            .text_color(hex_rgba(status_col, 0.98))
                                                            .eased()
                                                            .child(SharedString::from(status_label)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(spx(11.))
                                                    .text_color(hex_rgba(ink(0x8A8F9E, true), 0.92))
                                                    .truncate()
                                                    .child(SharedString::from(meta_line)),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .when(!compact, |d| d.flex_none())
                                    .when(compact, |d| d.flex_wrap())
                                    .gap(px(6.))
                                    .when(
                                        dl.status == DownloadStatus::InProgress && cef_id.is_some(),
                                        |d| {
                                            let cid = cef_id.unwrap_or(0);
                                            let paused = dl.paused;
                                            d.child(glide(
                                                "pause",
                                                pill_btn(
                                                    SharedString::from(format!("dl-pause-{i}")),
                                                    if paused { "Resume" } else { "Pause" },
                                                    false,
                                                    &theme,
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _: &ClickEvent, _, cx| {
                                                        this.controller.update(cx, |c, cx| {
                                                            c.set_download_paused(dl_id, cid, !paused, cx);
                                                        });
                                                    },
                                                )),
                                            ))
                                            .child(glide(
                                                "cancel",
                                                pill_btn(
                                                    SharedString::from(format!("dl-cancel-{i}")),
                                                    "Cancel",
                                                    false,
                                                    &theme,
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _: &ClickEvent, _, cx| {
                                                        this.controller.update(cx, |c, cx| {
                                                            c.cancel_download_entry(dl_id, cid, cx);
                                                        });
                                                    },
                                                )),
                                            ))
                                        },
                                    )
                                    .when(
                                        dl.status == DownloadStatus::Completed && file_exists,
                                        |d| {
                                            let open_p = path_for_open.clone();
                                            d.child(glide(
                                                "open",
                                                pill_btn(
                                                    SharedString::from(format!("dl-open-{i}")),
                                                    "Open",
                                                    true,
                                                    &theme,
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _: &ClickEvent, _, cx| {
                                                        let p = open_p.clone();
                                                        this.controller.update(cx, |c, cx| {
                                                            c.open_download_file(&p, cx);
                                                        });
                                                    },
                                                )),
                                            ))
                                        },
                                    )
                                    .when(
                                        dl.status == DownloadStatus::Completed
                                            && file_exists
                                            && arona_core::is_copyable_image_path(&path_for_copy_img),
                                        |d| {
                                            let copy_p = path_for_copy_img;
                                            d.child(glide(
                                                "copy-img",
                                                pill_btn(
                                                    SharedString::from(format!("dl-copy-img-{i}")),
                                                    "Copy Image",
                                                    false,
                                                    &theme,
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _: &ClickEvent, _, cx| {
                                                        let p = copy_p.clone();
                                                        this.controller.update(cx, |c, cx| {
                                                            c.copy_image_file_to_clipboard(&p, cx);
                                                        });
                                                    },
                                                )),
                                            ))
                                        },
                                    )
                                    .when(has_path, |d| {
                                        let rev_p = path_for_reveal.clone();
                                        d.child(glide(
                                            "show",
                                            pill_btn(
                                                SharedString::from(format!("dl-show-{i}")),
                                                "Show in Folder",
                                                false,
                                                &theme,
                                            )
                                            .on_click(cx.listener(
                                                move |this, _: &ClickEvent, _, cx| {
                                                    let p = rev_p.clone();
                                                    this.controller.update(cx, |c, cx| {
                                                        c.reveal_download_in_folder(&p, cx);
                                                    });
                                                },
                                            )),
                                        ))
                                    })
                                    .when(!url_for_copy.is_empty(), |d| {
                                        let copy_u = url_for_copy.clone();
                                        d.child(
                                            icon_btn(
                                                SharedString::from(format!("dl-copy-{i}")),
                                                ctrl_svg(Icon::Link, 12., hex_rgba(ink(0x9BA1B0, true), 0.9)),
                                                subtle_white(0.08),
                                            )
                                            .when(touch, |d| d.min_w(px(36.)).min_h(px(36.)))
                                            .on_click(cx.listener(
                                                move |this, _: &ClickEvent, _, cx| {
                                                    let u = copy_u.clone();
                                                    this.controller.update(cx, |c, cx| {
                                                        c.copy_secret_text("download URL", u, cx);
                                                    });
                                                },
                                            )),
                                        )
                                    })
                                    .child(
                                        icon_btn(
                                            SharedString::from(format!("dl-rm-{i}")),
                                            ctrl_svg(Icon::Close, 12., hex_rgba(ink(0x9BA1B0, true), 0.85)),
                                            subtle_white(0.08),
                                        )
                                        .when(touch, |d| d.min_w(px(36.)).min_h(px(36.)))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.controller.update(cx, |c, cx| {
                                                    c.remove_download_entry(dl_id, cx);
                                                });
                                            },
                                        )),
                                    ),
                            ),
                    )
                    .when(dl.status == DownloadStatus::InProgress && dl.total_bytes > 0, |d| {
                        d.child(glide(
                            "bar",
                            div()
                                .w_full()
                                .h(px(3.))
                                .rounded_full()
                                .bg(subtle_white(0.08))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .bg(hex_rgba(theme.accent, 0.95))
                                        .with_spring(
                                            "fill",
                                            crate::theme_util::spring_to(arona_motion::SpringToken::Reveal, progress_ratio.max(0.03)),
                                            |el, w| el.w(gpui::relative(w.clamp(0.0, 1.0))),
                                        ),
                                ),
                        ))
                    });
                // The card's own parts move inside a scope of their own, apart from the card's slide.
                glide(dl_id, div().child(glide_scope("parts", card))).into_any_element()
            })
            .collect()
    };

    let canvas_rgb = obsidian_or(theme.frame_bg, linear_canvas());
    let canvas_a = crate::theme_util::surface_alphas().1;
    div()
        .flex()
        .when(compact, |d| d.flex_col())
        .flex_1()
        .h_full()
        .overflow_hidden()
        .when_some(compact_strip, |d, strip| d.child(strip))
        .when(!compact, |d| d.child(left_rail))
        .child(
            div()
                .id("downloads-content-scroll")
                .flex_1()
                .when(!compact, |d| d.h_full())
                .min_h_0()
                .overflow_y_scroll()
                .bg(hex_rgba(canvas_rgb, canvas_a))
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
                        .max_w(px(740.))
                        .px(px(if compact { 14. } else { 32. }))
                        .py(px(if compact { 16. } else { 28. }))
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
                                                .child(filter.label()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(hex_rgba(ink(0x8A8F9E, true), 0.95))
                                                .child(format!(
                                                    "{count_all} total · {count_active} active"
                                                )),
                                        ),
                                )
                                .child(
                                    pill_btn("dl-clear-all", "Clear All", false, &theme).on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.controller
                                                .update(cx, |c, cx| c.clear_all_downloads(cx));
                                        }),
                                    ),
                                ),
                        )
                        .child(search_input)
                        // Another filter is another list: it fades in as a whole.
                        .child(glide_scope(
                            "dl-lists",
                            glide(
                                ("dl-list", filter as usize),
                                div().child(glide_scope(
                                    "dl-cards",
                                    div().flex().flex_col().gap(px(8.)).children(item_cards),
                                )),
                            ),
                        )),
                ),
        )
        .into_any_element()
}
