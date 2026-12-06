//! Full-viewport Linear-styled Downloads Page (`arona://downloads`, `Ctrl+J`).

use std::path::Path;

use arona_core::url_util::display_host;
use arona_core::{DownloadEntry, DownloadStatus, SpaceTheme};
use arona_motion::ColorRgba;
use chrono::{DateTime, Local, Utc};
use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, Entity, InteractiveElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::*, px,
};

use crate::browser_window::BrowserWindow;
use crate::state::BrowserController;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{hex_rgba, icon_btn, obsidian_or, subtle_white};

// Matches the Linear-inspired neutral dark palette used in `settings_page.rs`.
pub(crate) const LINEAR_CANVAS: u32 = 0x0E0F12;
const LINEAR_RAIL: u32 = 0x111216;
pub(crate) const LINEAR_CARD: u32 = 0x15171C;
const LINEAR_CTRL: u32 = 0x1C1E26;

/// Filter category in the left rail of `arona://downloads`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DownloadsFilter {
    #[default]
    All,
    Active,
    Completed,
    Failed,
}

impl DownloadsFilter {
    pub const ALL: &'static [Self] = &[Self::All, Self::Active, Self::Completed, Self::Failed];

    pub const fn icon(self) -> &'static str {
        match self {
            Self::All => "⇣",
            Self::Active => "◌",
            Self::Completed => "✓",
            Self::Failed => "✕",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All Downloads",
            Self::Active => "In Progress",
            Self::Completed => "Completed",
            Self::Failed => "Canceled & Failed",
        }
    }

    pub fn matches(self, entry: &DownloadEntry) -> bool {
        match self {
            Self::All => true,
            Self::Active => entry.status == DownloadStatus::InProgress,
            Self::Completed => entry.status == DownloadStatus::Completed,
            Self::Failed => {
                entry.status == DownloadStatus::Canceled
                    || entry.status == DownloadStatus::Interrupted
            }
        }
    }
}

/// Persistent GPUI search input owned by `BrowserWindow` for `arona://downloads`.
pub struct DownloadsInputs {
    pub search: Entity<TextField>,
}

impl DownloadsInputs {
    pub fn new(window: &mut Window, cx: &mut Context<BrowserWindow>) -> (Self, Vec<Subscription>) {
        let search =
            cx.new(|cx| TextField::new("Filter downloads by filename or URL...", false, window, cx));
        let sub_search = cx.subscribe_in(&search, window, |_, _, ev, _, cx| {
            if matches!(ev, TextFieldEvent::Changed(_)) {
                cx.notify();
            }
        });
        (Self { search }, vec![sub_search])
    }

    pub fn sync_colors(&self, controller: &Entity<BrowserController>, cx: &mut Context<BrowserWindow>) {
        let theme = controller
            .read(cx)
            .data
            .active_space()
            .map(|s| s.theme.clone())
            .unwrap_or_else(|| SpaceTheme::presets()[0].clone());
        self.search.update(cx, |input, cx| {
            input.set_colors(
                LINEAR_CARD,
                theme.border,
                theme.accent,
                0xF5F6FA,
                0x8A8F9E,
                cx,
            );
        });
    }
}

pub(crate) fn pill_btn(
    id: impl Into<ElementId>,
    label: &str,
    selected: bool,
    theme: &SpaceTheme,
) -> gpui::Stateful<Div> {
    let hover_bg = subtle_white(0.09);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(26.))
        .px(px(10.))
        .rounded_md()
        .text_xs()
        .cursor_pointer()
        .when(selected, |d| {
            d.bg(hex_rgba(theme.accent, 0.18))
                .border_1()
                .border_color(hex_rgba(theme.accent, 0.55))
                .text_color(hex_rgba(0xF5F6FA, 1.0))
        })
        .when(!selected, |d| {
            d.bg(hex_rgba(LINEAR_CTRL, 0.9))
                .border_1()
                .border_color(subtle_white(0.08))
                .text_color(hex_rgba(0xC8CDD8, 0.92))
                .hover(move |s| s.bg(hover_bg))
        })
        .child(label.to_owned())
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn format_timestamp(dt: DateTime<Utc>) -> String {
    let now = Utc::now();
    let mins = (now - dt).num_minutes();
    if mins < 1 {
        "Just now".to_owned()
    } else if mins < 60 {
        format!("{mins}m ago")
    } else if mins < 24 * 60 {
        format!("{}h ago", mins / 60)
    } else {
        let local: DateTime<Local> = dt.into();
        local.format("%b %d, %H:%M").to_string()
    }
}

fn file_badge_glyph(filename: &str) -> &'static str {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "crx" => "📦",
        "exe" | "msi" | "msix" | "bat" | "ps1" => "⚙",
        "pdf" | "doc" | "docx" | "txt" | "md" | "csv" | "json" => "📄",
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "ico" => "🖼",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "🎬",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => "🎵",
        _ => "⇣",
    }
}

/// Renders the full-viewport Linear-styled Downloads page (`arona://downloads`).
pub fn render_downloads_page(
    win: &mut BrowserWindow,
    _frame_bg: ColorRgba,
    _accent: ColorRgba,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    win.ensure_downloads_inputs(window, cx);
    let search_input = {
        let inputs = win
            .downloads_inputs
            .as_ref()
            .expect("downloads_inputs initialized");
        inputs.sync_colors(&win.controller, cx);
        inputs.search.clone()
    };

    let search_query = search_input.read(cx).text().trim().to_ascii_lowercase();

    let (filter, theme, all_downloads) = {
        let ctrl = win.controller.read(cx);
        let theme = ctrl
            .data
            .active_space()
            .map(|s| s.theme.clone())
            .unwrap_or_else(|| SpaceTheme::presets()[0].clone());
        (ctrl.downloads_filter, theme, ctrl.data.downloads.clone())
    };

    let count_all = all_downloads.len();
    let count_active = all_downloads
        .iter()
        .filter(|d| d.status == DownloadStatus::InProgress)
        .count();
    let count_completed = all_downloads
        .iter()
        .filter(|d| d.status == DownloadStatus::Completed)
        .count();
    let count_failed = all_downloads
        .iter()
        .filter(|d| {
            d.status == DownloadStatus::Canceled || d.status == DownloadStatus::Interrupted
        })
        .count();

    let count_for = |f: DownloadsFilter| match f {
        DownloadsFilter::All => count_all,
        DownloadsFilter::Active => count_active,
        DownloadsFilter::Completed => count_completed,
        DownloadsFilter::Failed => count_failed,
    };

    let filtered: Vec<DownloadEntry> = all_downloads
        .into_iter()
        .rev()
        .filter(|dl| filter.matches(dl))
        .filter(|dl| {
            if search_query.is_empty() {
                true
            } else {
                dl.filename.to_ascii_lowercase().contains(&search_query)
                    || dl.url.to_ascii_lowercase().contains(&search_query)
            }
        })
        .collect();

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
                .h(px(28.))
                .px(px(10.))
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .when(active, |d| {
                    d.bg(subtle_white(0.08))
                        .text_color(hex_rgba(0xF5F6FA, 1.0))
                        .child(
                            div()
                                .absolute()
                                .left(px(0.))
                                .top(px(6.))
                                .w(px(2.))
                                .h(px(16.))
                                .rounded_full()
                                .bg(hex_rgba(theme.accent, 0.95)),
                        )
                })
                .when(!active, |d| {
                    d.text_color(hex_rgba(0x8A8F9E, 0.96))
                        .hover(move |s| s.bg(hover_bg).text_color(hex_rgba(0xE2E5EE, 1.0)))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .w(px(14.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(if active { 0.95 } else { 0.65 })
                                .child(f.icon()),
                        )
                        .child(f.label()),
                )
                .when(cnt > 0, |d| {
                    d.child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded_full()
                            .bg(subtle_white(0.07))
                            .text_size(px(10.))
                            .text_color(hex_rgba(0x9BA1B0, 0.92))
                            .child(cnt.to_string()),
                    )
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.downloads_filter = f;
                        cx.notify();
                    });
                }))
        })
        .collect();

    let left_rail = div()
        .flex()
        .flex_col()
        .justify_between()
        .w(px(208.))
        .flex_none()
        .h_full()
        .bg(hex_rgba(LINEAR_RAIL, 1.0))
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
                                .text_color(hex_rgba(0xF5F6FA, 0.96))
                                .child("Downloads"),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(hex_rgba(0x6B7080, 0.85))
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
                                .text_size(px(10.))
                                .text_color(hex_rgba(0x6B7080, 0.9))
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
                .child(
                    pill_btn("dl-open-folder", "Open Downloads Folder", false, &theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.open_downloads_folder(cx));
                        }),
                    ),
                )
                .child(
                    pill_btn("dl-clear-done", "Clear Completed", false, &theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.clear_completed_downloads(cx));
                        }),
                    ),
                ),
        );

    let item_cards: Vec<AnyElement> = if filtered.is_empty() {
        vec![
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .py(px(42.))
                .px(px(20.))
                .rounded_lg()
                .bg(hex_rgba(LINEAR_CARD, 1.0))
                .border_1()
                .border_color(subtle_white(0.07))
                .child(
                    div()
                        .text_sm()
                        .text_color(hex_rgba(0xC8CDD8, 0.92))
                        .child(if search_query.is_empty() {
                            "No downloads here yet"
                        } else {
                            "No downloads match your filter"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(hex_rgba(0x6B7080, 0.9))
                        .child("Files you download in Arona appear here with live progress and quick actions."),
                )
                .into_any_element(),
        ]
    } else {
        filtered
            .into_iter()
            .enumerate()
            .map(|(i, dl)| {
                let dl_id = dl.id;
                let cef_id = dl.cef_download_id;
                let save_path = dl.save_path.clone();
                let url = dl.url.clone();
                let has_path = !save_path.is_empty();
                let file_exists = has_path && Path::new(&save_path).exists();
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
                let path_for_reveal = save_path;
                let url_for_copy = url;

                div()
                    .id(SharedString::from(format!("dl-card-{i}")))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(14.))
                    .rounded_lg()
                    .bg(hex_rgba(LINEAR_CARD, 1.0))
                    .border_1()
                    .border_color(subtle_white(0.07))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(32.))
                                            .h(px(32.))
                                            .flex_none()
                                            .rounded_md()
                                            .bg(hex_rgba(LINEAR_CTRL, 1.0))
                                            .border_1()
                                            .border_color(subtle_white(0.08))
                                            .text_sm()
                                            .child(file_badge_glyph(&dl.filename)),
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
                                                            .text_color(hex_rgba(0xF5F6FA, 0.98))
                                                            .truncate()
                                                            .child(SharedString::from(
                                                                dl.filename.clone(),
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded_sm()
                                                            .bg(hex_rgba(status_col, 0.16))
                                                            .text_size(px(10.))
                                                            .text_color(hex_rgba(status_col, 0.98))
                                                            .child(SharedString::from(status_label)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(hex_rgba(0x8A8F9E, 0.92))
                                                    .truncate()
                                                    .child(SharedString::from(meta_line)),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_none()
                                    .gap(px(6.))
                                    .when(
                                        dl.status == DownloadStatus::InProgress && cef_id.is_some(),
                                        |d| {
                                            let cid = cef_id.unwrap_or(0);
                                            let paused = dl.paused;
                                            d.child(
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
                                            )
                                            .child(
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
                                            )
                                        },
                                    )
                                    .when(
                                        dl.status == DownloadStatus::Completed && file_exists,
                                        |d| {
                                            let open_p = path_for_open.clone();
                                            d.child(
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
                                            )
                                        },
                                    )
                                    .when(has_path, |d| {
                                        let rev_p = path_for_reveal.clone();
                                        d.child(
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
                                        )
                                    })
                                    .when(!url_for_copy.is_empty(), |d| {
                                        let copy_u = url_for_copy.clone();
                                        d.child(
                                            icon_btn(
                                                SharedString::from(format!("dl-copy-{i}")),
                                                "⎘",
                                                subtle_white(0.08),
                                            )
                                            .text_color(hex_rgba(0x9BA1B0, 0.9))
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
                                            "×",
                                            subtle_white(0.08),
                                        )
                                        .text_color(hex_rgba(0x9BA1B0, 0.85))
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
                    .when(dl.status == DownloadStatus::InProgress, |d| {
                        d.child(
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
                                        .w(gpui::relative(if dl.total_bytes > 0 {
                                            progress_ratio.max(0.03)
                                        } else {
                                            0.35
                                        })),
                                ),
                        )
                    })
                    .into_any_element()
            })
            .collect()
    };

    let canvas_rgb = obsidian_or(theme.frame_bg, LINEAR_CANVAS);
    div()
        .flex()
        .flex_1()
        .h_full()
        .overflow_hidden()
        .bg(hex_rgba(canvas_rgb, 1.0))
        .child(left_rail)
        .child(
            div()
                .id("downloads-content-scroll")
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
                        .max_w(px(740.))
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
                                                .text_color(hex_rgba(0xF5F6FA, 1.0))
                                                .child(filter.label()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(hex_rgba(0x8A8F9E, 0.95))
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
                        .child(div().flex().flex_col().gap(px(8.)).children(item_cards)),
                ),
        )
        .into_any_element()
}
