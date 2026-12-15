//! Full-viewport Linear-styled Easels Page (`arona://easels`) for visual boards & pinned captures.

use crate::theme_util::spx;
use crate::theme_util::ink;
use std::path::{Path, PathBuf};

use arona_core::url_util::display_host;
use arona_core::{EaselBoard, EaselCard, EaselCardKind, SpaceTheme};
use arona_motion::ColorRgba;
use chrono::{DateTime, Utc};
use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, Entity, FontWeight, InteractiveElement,
    ObjectFit, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Subscription, Window, div, img, prelude::*, px,
};
use uuid::Uuid;

use crate::PagesView;
use crate::state::BrowserController;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{
    Icon, linear_canvas, linear_card, linear_ctrl, linear_rail, ctrl_svg,
    format_relative_timestamp, hex_rgba, icon_btn, subtle_white,
};

const ALL_CARD_KINDS: &[EaselCardKind] = &[
    EaselCardKind::Text,
    EaselCardKind::Link,
    EaselCardKind::Image,
];

/// Persistent GPUI text inputs owned by `PagesView` for `arona://easels`.
pub struct EaselsInputs {
    pub new_board_title: Entity<TextField>,
    pub card_title: Entity<TextField>,
    pub card_content: Entity<TextField>,
    pub card_url: Entity<TextField>,
}

impl EaselsInputs {
    pub fn new(window: &mut Window, cx: &mut Context<PagesView>) -> (Self, Vec<Subscription>) {
        let new_board_title =
            cx.new(|cx| TextField::new("New easel title...", false, window, cx));
        let card_title = cx.new(|cx| TextField::new("Card title...", false, window, cx));
        let card_content =
            cx.new(|cx| TextField::new("Notes, snippet, or caption...", true, window, cx));
        let card_url =
            cx.new(|cx| TextField::new("https://... or local image path", false, window, cx));

        let sub_board = cx.subscribe_in(&new_board_title, window, |this, _, ev, window, cx| {
            match ev {
                TextFieldEvent::Changed(_) => cx.notify(),
                TextFieldEvent::Submit(_) => submit_new_easel(this, window, cx),
                _ => {}
            }
        });
        let sub_title = cx.subscribe_in(&card_title, window, |this, _, ev, window, cx| {
            match ev {
                TextFieldEvent::Changed(_) => cx.notify(),
                TextFieldEvent::Submit(_) => submit_new_card(this, window, cx),
                _ => {}
            }
        });
        let sub_content = cx.subscribe_in(&card_content, window, |this, _, ev, window, cx| {
            match ev {
                TextFieldEvent::Changed(_) => cx.notify(),
                TextFieldEvent::Submit(_) => submit_new_card(this, window, cx),
                _ => {}
            }
        });
        let sub_url = cx.subscribe_in(&card_url, window, |this, _, ev, window, cx| {
            match ev {
                TextFieldEvent::Changed(_) => cx.notify(),
                TextFieldEvent::Submit(_) => submit_new_card(this, window, cx),
                _ => {}
            }
        });

        (
            Self {
                new_board_title,
                card_title,
                card_content,
                card_url,
            },
            vec![sub_board, sub_title, sub_content, sub_url],
        )
    }

    pub fn sync_colors(
        &self,
        controller: &Entity<BrowserController>,
        cx: &mut Context<PagesView>,
    ) {
        let theme = arona_core::appearance::active_theme(&controller.read(cx).data);

        self.new_board_title.update(cx, |input, cx| {
            input.set_colors(linear_card(), theme.border, theme.accent, ink(0xF5F6FA, false), ink(0x8A8F9E, true), cx);
        });
        for field in [&self.card_title, &self.card_content, &self.card_url] {
            field.update(cx, |input, cx| {
                input.set_colors(
                    linear_canvas(),
                    theme.border,
                    theme.accent,
                    ink(0xF5F6FA, false),
                    ink(0x8A8F9E, true),
                    cx,
                );
            });
        }
    }
}

fn pill_btn(
    id: impl Into<ElementId>,
    label: &str,
    selected: bool,
    theme: &SpaceTheme,
) -> Stateful<Div> {
    // ponytail: Android-only touch sizing (no Window here).
    crate::theme_util::pill_btn(id, label, selected, 26., 10., theme)
        .when(cfg!(target_os = "android"), |d| d.min_h(px(36.)))
}

fn format_timestamp(dt: DateTime<Utc>) -> String {
    format_relative_timestamp(dt)
}

const fn kind_selector_label(kind: EaselCardKind) -> &'static str {
    match kind {
        EaselCardKind::Text => "Text",
        EaselCardKind::Link => "Link",
        EaselCardKind::Image => "Image",
    }
}

const fn kind_badge_label(kind: EaselCardKind) -> &'static str {
    match kind {
        EaselCardKind::Text => "NOTE",
        EaselCardKind::Link => "LINK",
        EaselCardKind::Image => "CAPTURE",
    }
}

const fn kind_accent_color(kind: EaselCardKind, theme_accent: u32) -> u32 {
    match kind {
        EaselCardKind::Text => theme_accent,
        EaselCardKind::Link => 0x38bdf8,
        EaselCardKind::Image => 0x34d399,
    }
}

fn submit_new_easel(
    win: &mut PagesView,
    window: &mut Window,
    cx: &mut Context<PagesView>,
) {
    let new_board_title = win.ensure_easels_inputs(window, cx).new_board_title.clone();
    let title = new_board_title.read(cx).text().trim().to_owned();
    if title.is_empty() {
        win.controller
            .update(cx, |c, cx| c.show_toast("Enter an easel title first", cx));
        return;
    }

    let id = win
        .controller
        .update(cx, |c, cx| c.create_easel(title, cx));
    win.selected_easel_id = Some(id);
    new_board_title.update(cx, |input, cx| input.set_text("", window, cx));
    cx.notify();
}

fn submit_new_card(win: &mut PagesView, window: &mut Window, cx: &mut Context<PagesView>) {
    let active_board_id = {
        let easels = &win.controller.read(cx).data.easels;
        win.selected_easel_id
            .filter(|id| easels.iter().any(|b| b.id == *id))
            .or_else(|| easels.first().map(|b| b.id))
    };
    let Some(board_id) = active_board_id else {
        win.controller
            .update(cx, |c, cx| c.show_toast("Create an easel board first", cx));
        return;
    };

    let (card_title_tf, card_content_tf, card_url_tf) = {
        let inputs = win.ensure_easels_inputs(window, cx);
        (
            inputs.card_title.clone(),
            inputs.card_content.clone(),
            inputs.card_url.clone(),
        )
    };

    let kind = win.easel_draft_kind;
    let raw_title = card_title_tf.read(cx).text().trim().to_owned();
    let raw_content = card_content_tf.read(cx).text().trim().to_owned();
    let raw_url = card_url_tf.read(cx).text().trim().to_owned();

    if raw_title.is_empty() && raw_content.is_empty() && raw_url.is_empty() {
        win.controller.update(cx, |c, cx| {
            c.show_toast("Add a title, note, URL, or image path", cx);
        });
        return;
    }

    let title = if !raw_title.is_empty() {
        raw_title
    } else if kind == EaselCardKind::Link && !raw_url.is_empty() {
        display_host(&raw_url)
    } else if kind == EaselCardKind::Image && !raw_url.is_empty() {
        Path::new(&raw_url)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Pinned Capture")
            .to_owned()
    } else {
        "Untitled Note".to_owned()
    };

    let (url, image_path) = match kind {
        EaselCardKind::Text => (None, None),
        EaselCardKind::Link => ((!raw_url.is_empty()).then_some(raw_url), None),
        EaselCardKind::Image => {
            if raw_url.is_empty() {
                (None, None)
            } else if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
                (Some(raw_url), None)
            } else {
                (None, Some(raw_url))
            }
        }
    };

    let card = EaselCard {
        id: Uuid::new_v4(),
        kind,
        title,
        content: raw_content,
        url,
        image_path,
        color_hex: linear_card(),
        created_at: Utc::now(),
    };

    win.controller
        .update(cx, |c, cx| c.add_easel_card(board_id, card, cx));

    card_title_tf.update(cx, |input, cx| input.set_text("", window, cx));
    card_content_tf.update(cx, |input, cx| input.set_text("", window, cx));
    card_url_tf.update(cx, |input, cx| input.set_text("", window, cx));
    cx.notify();
}

fn render_easel_card(
    idx: usize,
    board_id: arona_core::EaselId,
    card: &EaselCard,
    theme: &SpaceTheme,
    compact: bool,
    touch: bool,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let card_id = card.id;
    let badge_col = kind_accent_color(card.kind, theme.accent);
    let badge_label = kind_badge_label(card.kind);
    let time_str = format_timestamp(card.created_at);
    let has_content = !card.content.trim().is_empty();

    let image_preview: Option<AnyElement> = if card.kind == EaselCardKind::Image {
        card.image_path.as_ref().map(|path_str| {
            let p = Path::new(path_str);
            let exists = p.is_file();
            let path_for_open = path_str.clone();
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .when(exists, |d| {
                    d.child(
                        img(PathBuf::from(path_str))
                            .w_full()
                            .h(spx(150.))
                            .rounded_lg()
                            .object_fit(ObjectFit::Cover),
                    )
                })
                .when(!exists, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w_full()
                            .h(spx(90.))
                            .rounded_lg()
                            .bg(hex_rgba(linear_canvas(), 0.9))
                            .border_1()
                            .border_color(subtle_white(0.06))
                            .text_xs()
                            .text_color(hex_rgba(ink(0x8A8F9E, true), 0.85))
                            .child("Image file not found on disk"),
                    )
                })
                .child(
                    div().flex().items_center().justify_between().gap(px(8.)).child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(spx(10.))
                            .text_color(hex_rgba(ink(0x6B7080, true), 0.9))
                            .truncate()
                            .child(SharedString::from(
                                p.file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or(path_str)
                                    .to_owned(),
                            )),
                    )
                    .child(
                        pill_btn(
                            SharedString::from(format!("easel-open-img-{idx}")),
                            "Open Image",
                            false,
                            theme,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let p = path_for_open.clone();
                            this.controller
                                .update(cx, |c, cx| c.open_download_file(&p, cx));
                        })),
                    ),
                )
                .into_any_element()
        })
    } else {
        None
    };

    let url_pill: Option<AnyElement> = card.url.as_ref().map(|raw_url| {
        let open_url = raw_url.clone();
        let host = display_host(raw_url);
        let label = if host.is_empty() {
            raw_url.clone()
        } else {
            host
        };
        let hover_bg = hex_rgba(theme.accent, 0.16);
        div()
            .id(SharedString::from(format!("easel-card-url-{idx}")))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(5.))
            .rounded_md()
            .bg(hex_rgba(linear_ctrl(), 0.9))
            .border_1()
            .border_color(subtle_white(0.07))
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).border_color(hex_rgba(badge_col, 0.45)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let target = open_url.clone();
                // Card URLs can come from synced data: web pages only.
                let lower = target.trim().to_ascii_lowercase();
                if !(lower.starts_with("http://") || lower.starts_with("https://")) {
                    return;
                }
                this.controller
                    .update(cx, |c, cx| c.open_url_in_new_tab(target, true, cx));
            }))
            .child(
                ctrl_svg(Icon::External, 10., hex_rgba(badge_col, 0.95)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(hex_rgba(ink(0xC8CDD8, true), 0.95))
                    .truncate()
                    .child(SharedString::from(label)),
            )
            .into_any_element()
    });

    div()
        .id(SharedString::from(format!("easel-card-{idx}")))
        .flex()
        .flex_col()
        .w(px(288.))
        .when(compact, |d| d.w_full().max_w(px(360.)))
        .rounded_xl()
        .bg(hex_rgba(linear_card(), 1.0))
        .border_1()
        .border_color(subtle_white(0.08))
        .overflow_hidden()
        .child(
            div()
                .h(px(2.))
                .w_full()
                .bg(hex_rgba(badge_col, 0.72)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(14.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded_sm()
                                        .bg(hex_rgba(badge_col, 0.16))
                                        .text_size(spx(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hex_rgba(badge_col, 0.98))
                                        .child(badge_label),
                                )
                                .child(
                                    div()
                                        .text_size(spx(10.))
                                        .text_color(hex_rgba(ink(0x6B7080, true), 0.92))
                                        .child(SharedString::from(time_str)),
                                ),
                        )
                        .child(
                            icon_btn(
                                SharedString::from(format!("easel-card-del-{idx}")),
                                ctrl_svg(Icon::Close, 12., hex_rgba(ink(0x8A8F9E, true), 0.78)),
                                subtle_white(0.08),
                            )
                            .when(touch, |d| d.min_w(px(36.)).min_h(px(36.)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    c.delete_easel_card(board_id, card_id, cx);
                                });
                            })),
                        ),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex_rgba(ink(0xF5F6FA, false), 0.98))
                        .child(SharedString::from(card.title.clone())),
                )
                .when_some(image_preview, |d, el| d.child(el))
                .when_some(url_pill, |d, el| d.child(el))
                .when(has_content, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(hex_rgba(ink(0xC8CDD8, true), 0.9))
                            .child(SharedString::from(card.content.clone())),
                    )
                }),
        )
        .into_any_element()
}

/// Renders the full-viewport Linear-styled Easels page (`arona://easels`).
pub fn render_easels_page(
    win: &mut PagesView,
    _frame_bg: ColorRgba,
    _accent: ColorRgba,
    window: &mut Window,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    win.ensure_easels_inputs(window, cx);
    let (new_board_title_tf, card_title_tf, card_content_tf, card_url_tf) = {
        let inputs = win
            .easels_inputs
            .as_ref()
            .expect("easels_inputs initialized");
        inputs.sync_colors(&win.controller, cx);
        (
            inputs.new_board_title.clone(),
            inputs.card_title.clone(),
            inputs.card_content.clone(),
            inputs.card_url.clone(),
        )
    };

    let (theme, easels) = {
        let ctrl = win.controller.read(cx);
        let theme = arona_core::appearance::active_theme(&ctrl.data);
        (theme, ctrl.data.easels.clone())
    };

    let active_board_id = win
        .selected_easel_id
        .filter(|id| easels.iter().any(|b| b.id == *id))
        .or_else(|| easels.first().map(|b| b.id));
    win.selected_easel_id = active_board_id;

    let draft_kind = win.easel_draft_kind;
    let show_url_field = matches!(draft_kind, EaselCardKind::Link | EaselCardKind::Image);
    let hover_bg = subtle_white(0.055);

    let board_rows: Vec<AnyElement> = if easels.is_empty() {
        vec![
            div()
                .px(px(10.))
                .py(px(8.))
                .text_xs()
                .text_color(hex_rgba(ink(0x6B7080, true), 0.85))
                .child("No easels yet")
                .into_any_element(),
        ]
    } else {
        easels
            .iter()
            .enumerate()
            .map(|(i, board)| {
                let bid = board.id;
                let active = Some(bid) == active_board_id;
                let card_count = board.cards.len();
                div()
                    .id(SharedString::from(format!("easel-nav-{i}")))
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .h(spx(30.))
                    .px(px(10.))
                    .rounded_md()
                    .text_xs()
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(subtle_white(0.08))
                            .text_color(hex_rgba(ink(0xF5F6FA, false), 1.0))
                            .child(
                                div()
                                    .absolute()
                                    .left(px(0.))
                                    .top(px(7.))
                                    .w(px(2.))
                                    .h(spx(16.))
                                    .rounded_full()
                                    .bg(hex_rgba(theme.accent, 0.95)),
                            )
                    })
                    .when(!active, |d| {
                        d.text_color(hex_rgba(ink(0x8A8F9E, true), 0.96))
                            .hover(move |s| s.bg(hover_bg).text_color(hex_rgba(ink(0xE2E5EE, false), 1.0)))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.selected_easel_id = Some(bid);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(board.title.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_none()
                            .gap(px(4.))
                            .when(card_count > 0, |d| {
                                d.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded_full()
                                        .bg(subtle_white(0.07))
                                        .text_size(spx(10.))
                                        .text_color(hex_rgba(ink(0x9BA1B0, true), 0.92))
                                        .child(card_count.to_string()),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("easel-del-{i}")))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(18.))
                                    .h(spx(18.))
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(subtle_white(0.09)))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        if this.selected_easel_id == Some(bid) {
                                            this.selected_easel_id = None;
                                        }
                                        this.controller
                                            .update(cx, |c, cx| c.delete_easel(bid, cx));
                                    }))
                                    .child(ctrl_svg(Icon::Close, 10., hex_rgba(ink(0x8A8F9E, true), 0.8))),
                            ),
                    )
                    .into_any_element()
            })
            .collect()
    };

    let compact = crate::is_compact(window);
    let touch = crate::touch_ui(window);

    // Compact (phone) layout: title, horizontally scrollable board pills, new-board row on top.
    let compact_strip = if compact {
        let pills: Vec<_> = easels
            .iter()
            .enumerate()
            .map(|(i, board)| {
                let bid = board.id;
                pill_btn(
                    SharedString::from(format!("easel-pill-{i}")),
                    &board.title,
                    Some(bid) == active_board_id,
                    &theme,
                )
                .flex_none()
                .whitespace_nowrap()
                .when(touch, |d| d.min_h(px(36.)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.selected_easel_id = Some(bid);
                    cx.notify();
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
                .bg(hex_rgba(linear_rail(), 1.0))
                .border_b_1()
                .border_color(subtle_white(0.06))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                        .child("Easels"),
                )
                .child(
                    div()
                        .id("easels-pill-scroll")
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
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().child(new_board_title_tf.clone()))
                        .child(
                            pill_btn("easel-create-btn-compact", "+ New", true, &theme)
                                .when(touch, |d| d.min_h(px(36.)))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    submit_new_easel(this, window, cx);
                                })),
                        ),
                ),
        )
    } else {
        None
    };

    let left_rail = div()
        .flex()
        .flex_col()
        .justify_between()
        .w(px(236.))
        .flex_none()
        .h_full()
        .bg(hex_rgba(linear_rail(), 1.0))
        .border_r_1()
        .border_color(subtle_white(0.06))
        .px(px(12.))
        .py(px(18.))
        .gap(px(14.))
        .child(
            div()
                .px(px(10.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                        .child("Easels"),
                )
                .child(
                    div()
                        .text_size(spx(11.))
                        .text_color(hex_rgba(ink(0x8A8F9E, true), 0.9))
                        .child("Visual boards & pinned captures"),
                ),
        )
        .child(
            div()
                .id("easels-rail-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .px(px(10.))
                        .pb(px(4.))
                        .text_size(spx(10.))
                        .text_color(hex_rgba(ink(0x6B7080, true), 0.9))
                        .child("BOARDS"),
                )
                .children(board_rows),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .pt(px(12.))
                .border_t_1()
                .border_color(subtle_white(0.06))
                .child(new_board_title_tf.clone())
                .child(
                    pill_btn("easel-create-btn", "+ New Easel", true, &theme).on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            submit_new_easel(this, window, cx);
                        }),
                    ),
                ),
        );

    let active_board: Option<EaselBoard> = active_board_id
        .and_then(|id| easels.iter().find(|b| b.id == id).cloned());

    let right_canvas: AnyElement = match active_board {
        None => div()
            .flex_1()
            .when(!compact, |d| d.h_full())
            .min_h_0()
            .bg(hex_rgba(linear_canvas(), 1.0))
            .flex()
            .items_center()
            .justify_center()
            .p(px(if compact { 14. } else { 32. }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .w(px(460.))
                    .when(compact, |d| d.w_full().max_w(px(360.)))
                    .p(px(28.))
                    .rounded_xl()
                    .bg(hex_rgba(linear_card(), 1.0))
                    .border_1()
                    .border_color(subtle_white(0.08))
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded_full()
                            .bg(hex_rgba(theme.accent, 0.16))
                            .text_size(spx(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hex_rgba(theme.accent, 0.98))
                            .child("ARONA EASELS"),
                    )
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hex_rgba(ink(0xF5F6FA, false), 0.98))
                            .child("Create Your First Easel"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(hex_rgba(ink(0x8A8F9E, true), 0.95))
                            .child("Collect notes, links, and visual captures into clean local moodboards."),
                    )
                    .child(
                        div()
                            .w_full()
                            .px(px(12.))
                            .py(px(9.))
                            .rounded_lg()
                            .bg(hex_rgba(linear_canvas(), 0.85))
                            .border_1()
                            .border_color(subtle_white(0.06))
                            .text_xs()
                            .text_color(hex_rgba(ink(0xC8CDD8, true), 0.92))
                            .child("Tip: Press Ctrl+Shift+S on any webpage to capture a screenshot straight to Downloads & Easels."),
                    )
                    .child(
                        pill_btn(
                            "easel-empty-create",
                            "Create Your First Easel",
                            true,
                            &theme,
                        )
                        .h(spx(32.))
                        .px(px(16.))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let draft = new_board_title_tf.read(cx).text().trim().to_owned();
                            let title = if draft.is_empty() {
                                "Inspiration Board".to_owned()
                            } else {
                                draft
                            };
                            let id = this
                                .controller
                                .update(cx, |c, cx| c.create_easel(title, cx));
                            this.selected_easel_id = Some(id);
                            new_board_title_tf.update(cx, |input, cx| input.set_text("", window, cx));
                            cx.notify();
                        })),
                    ),
            )
            .into_any_element(),
        Some(board) => {
            let board_id = board.id;
            let card_count = board.cards.len();
            let updated_str = format_timestamp(board.updated_at);

            let kind_pills: Vec<_> = ALL_CARD_KINDS
                .iter()
                .map(|&kind| {
                    let selected = kind == draft_kind;
                    pill_btn(
                        SharedString::from(format!("easel-kind-{kind:?}")),
                        kind_selector_label(kind),
                        selected,
                        &theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.easel_draft_kind = kind;
                        cx.notify();
                    }))
                })
                .collect();

            let url_field_label = match draft_kind {
                EaselCardKind::Link => "Link URL",
                EaselCardKind::Image => "Local Image Path or Image URL",
                EaselCardKind::Text => "",
            };

            let cards_grid: AnyElement = if board.cards.is_empty() {
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .py(px(36.))
                    .px(px(20.))
                    .rounded_xl()
                    .bg(hex_rgba(linear_card(), 1.0))
                    .border_1()
                    .border_color(subtle_white(0.07))
                    .child(
                        div()
                            .text_sm()
                            .text_color(hex_rgba(ink(0xC8CDD8, true), 0.94))
                            .child("No cards on this board yet"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(hex_rgba(ink(0x6B7080, true), 0.92))
                            .child("Add a note, link, or image above — or press Ctrl+Shift+S on any tab to pin a page capture."),
                    )
                    .into_any_element()
            } else {
                let cards: Vec<AnyElement> = board
                    .cards
                    .iter()
                    .rev()
                    .enumerate()
                    .map(|(i, card)| render_easel_card(i, board_id, card, &theme, compact, touch, cx))
                    .collect();
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(14.))
                    .children(cards)
                    .into_any_element()
            };

            div()
                .id("easels-content-scroll")
                .flex_1()
                .when(!compact, |d| d.h_full())
                .min_h_0()
                .overflow_y_scroll()
                .bg(hex_rgba(linear_canvas(), 1.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .px(px(if compact { 14. } else { 28. }))
                        .py(px(if compact { 16. } else { 24. }))
                        .gap(px(18.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.))
                                .when(compact, |d| d.flex_wrap())
                                .pb(px(12.))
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
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(hex_rgba(ink(0xF5F6FA, false), 1.0))
                                                .child(SharedString::from(board.title)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(hex_rgba(ink(0x8A8F9E, true), 0.95))
                                                .child(format!(
                                                    "{card_count} {} · Updated {updated_str}",
                                                    if card_count == 1 { "card" } else { "cards" }
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .when(compact, |d| d.hidden())
                                        .px(px(10.))
                                        .py(px(5.))
                                        .rounded_md()
                                        .bg(hex_rgba(linear_card(), 1.0))
                                        .border_1()
                                        .border_color(subtle_white(0.07))
                                        .text_xs()
                                        .text_color(hex_rgba(ink(0x9BA1B0, true), 0.94))
                                        .child("Ctrl+Shift+S captures any page to Downloads & Easels"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .p(px(14.))
                                .rounded_xl()
                                .bg(hex_rgba(linear_card(), 1.0))
                                .border_1()
                                .border_color(subtle_white(0.08))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(10.))
                                        .when(compact, |d| d.flex_wrap())
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .children(kind_pills),
                                        )
                                        .child(
                                            pill_btn("easel-add-card-btn", "Add Card", true, &theme)
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, window, cx| {
                                                        submit_new_card(this, window, cx);
                                                    },
                                                )),
                                        ),
                                )
                                .child(card_title_tf)
                                .when(show_url_field, |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(spx(11.))
                                                    .text_color(hex_rgba(ink(0x8A8F9E, true), 0.92))
                                                    .child(url_field_label),
                                            )
                                            .child(card_url_tf),
                                    )
                                })
                                .child(card_content_tf),
                        )
                        .child(cards_grid),
                )
                .into_any_element()
        }
    };

    div()
        .flex()
        .when(compact, |d| d.flex_col())
        .flex_1()
        .h_full()
        .overflow_hidden()
        .bg(hex_rgba(linear_canvas(), 1.0))
        .when_some(compact_strip, |d, strip| d.child(strip))
        .when(!compact, |d| d.child(left_rail))
        .child(right_canvas)
        .into_any_element()
}
