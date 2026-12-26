//! Floating centered Command Bar popup (`Ctrl+T` / `Ctrl+L`).

use arona_ui_kit::motion::{Tactile as _, arrive, leave};
use crate::theme_util::{spx, tween};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arona_core::CommandKind;
use arona_core::commands::{
    CommandItem, CommandScope, PaletteIndex, PaletteTarget, parse_command_scope,
    pin_to_folder_items, query_palette,
};
use arona_core::site_search::{SiteSearch, match_site};
use arona_core::{DownloadStatus, FolderId, SidebarNode};
use arona_core::search_suggest::{fetch_suggestions, suggest_url};
use gpui::{
    AnimationExt, ClickEvent, Context, Entity, Focusable, Image, ImageFormat,
    InteractiveElement, MouseButton, ObjectFit, ParentElement, Render, RenderImage, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, Subscription, SvgRenderer,
    Window, div, img, prelude::*, px,
};

use crate::state::{BrowserController, SettingsSection};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{hex_rgba, orbit_floating_glass, subtle_white, tok};

/// Whether the Command Bar should open a new tab or edit the active tab in-place (`Ctrl+L`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandBarMode {
    NewTab,
    EditCurrentUrl,
}

/// Decodes a blurred BMP snapshot into a ready-to-paint `RenderImage` so swapping frames never
/// hits GPUI's 1-frame async asset decode flicker.
pub(crate) fn decode_backdrop_bmp(bmp: Vec<u8>, svg: &SvgRenderer) -> Option<Arc<RenderImage>> {
    decode_backdrop(ImageFormat::Bmp, bmp, svg)
}

pub(crate) fn decode_backdrop(
    format: ImageFormat,
    bytes: Vec<u8>,
    svg: &SvgRenderer,
) -> Option<Arc<RenderImage>> {
    Image::from_bytes(format, bytes).to_image_data(svg.clone()).ok()
}

fn folder_collapsed(nodes: &[SidebarNode], fid: FolderId) -> Option<bool> {
    nodes.iter().find_map(|n| match n {
        SidebarNode::Folder { id, collapsed, .. } if *id == fid => Some(*collapsed),
        SidebarNode::Folder { children, .. } => folder_collapsed(children, fid),
        _ => None,
    })
}

/// Floating fuzzy Command Bar window rendered in its own `WindowKind::PopUp` HWND.
pub struct CommandBarWindow {
    controller: Entity<BrowserController>,
    input: Entity<TextField>,
    results: Vec<CommandItem>,
    /// Index entry behind each row of `results` (`None`: direct URL/search or suggestion).
    targets: Vec<Option<u32>>,
    /// Built once per open (data rarely changes while the bar is up); queried per keystroke.
    index: PaletteIndex,
    hits: Vec<(i32, u32)>,
    selected: usize,
    scroll_handle: ScrollHandle,
    scope: CommandScope,
    /// Site being searched directly (its name was typed, then Tab).
    site: Option<&'static SiteSearch>,
    /// Site that Tab would pick for the current text.
    site_hint: Option<&'static SiteSearch>,
    mode: CommandBarMode,
    backdrop: Option<Arc<RenderImage>>,
    page_rect: Option<[f32; 4]>,
    opened_at: Instant,
    was_active: bool,
    closing: bool,
    /// Bumped per keystroke so debounced / in-flight suggestion fetches for older text are dropped.
    suggest_seq: u64,
    /// Rendered inside the main window (Android) instead of its own `WindowKind::PopUp`.
    inline_mode: bool,
    _subscriptions: Vec<Subscription>,
}

impl CommandBarWindow {
    pub fn new(
        controller: Entity<BrowserController>,
        initial_text: String,
        mode: CommandBarMode,
        backdrop: Option<Arc<RenderImage>>,
        page_rect: Option<[f32; 4]>,
        live_capture_area: Option<([i32; 4], Vec<u8>)>,
        inline_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let theme = arona_core::appearance::active_theme(&controller.read(cx).data);

        let placeholder = tok(|t| t.cmdbar_placeholder.clone())
            .unwrap_or_else(|| "Search tabs, URL, or > commands...".to_owned());
        let input = cx.new(|cx| {
            let mut tf = TextField::new(placeholder, false, window, cx)
                .with_colors(
                    theme.frame_bg,
                    theme.border,
                    theme.accent,
                    theme.text_primary,
                    theme.text_muted,
                );
            if !initial_text.is_empty() {
                tf.set_text(initial_text.clone(), window, cx);
                tf.select_all_text(window, cx);
            }
            tf
        });

        if !inline_mode {
            window.activate();
        }
        let focus_handle = input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);

        let labels: Vec<&str> = SettingsSection::ALL.iter().map(|s| s.label()).collect();
        let index = PaletteIndex::build(&controller.read(cx).data, &labels);

        let sub_input = cx.subscribe_in(&input, window, |this, _, ev, window, cx| match ev {
            _ if this.closing => {}
            TextFieldEvent::Changed(q) => {
                this.refresh(q, cx);
                this.selected = 0;
                this.scroll_handle.scroll_to_item(0);
                this.request_suggestions(q.clone(), cx);
                cx.notify();
            }
            TextFieldEvent::MoveUp => {
                if !this.results.is_empty() {
                    this.selected = if this.selected == 0 {
                        this.results.len() - 1
                    } else {
                        this.selected - 1
                    };
                    this.scroll_handle.scroll_to_item(this.selected);
                    cx.notify();
                }
            }
            TextFieldEvent::MoveDown => {
                if !this.results.is_empty() {
                    this.selected = (this.selected + 1) % this.results.len();
                    this.scroll_handle.scroll_to_item(this.selected);
                    cx.notify();
                }
            }
            TextFieldEvent::Submit(_) => this.run_selected(false, false, window, cx),
            TextFieldEvent::SubmitSplit(_) => this.run_selected(true, false, window, cx),
            TextFieldEvent::SubmitPeek(_) => this.run_selected(false, true, window, cx),
            TextFieldEvent::Cancel => this.close(true, window, cx),
        });

        let mut subscriptions = vec![sub_input];
        if !inline_mode {
            subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.was_active = true;
                } else if this.was_active || this.opened_at.elapsed() > arona_motion::timing::ACTIVATION_GRACE {
                    this.close(false, window, cx);
                }
            }));
        }

        if let Some((initial_area, initial_bgr)) = live_capture_area {
            let win_handle = window.window_handle();
            let svg = cx.svg_renderer();
            cx.spawn(async move |this, cx| {
                const MIN_POLL_MS: u64 = 33;
                const MAX_POLL_MS: u64 = 250;
                let mut prev_bgr = initial_bgr;
                let mut poll_ms = MIN_POLL_MS;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(poll_ms))
                        .await;
                    let still_open = this
                        .update(cx, |this, _| !this.closing)
                        .unwrap_or(false);
                    if !still_open {
                        break;
                    }
                    // Window in the background: nothing visible changes, skip the capture.
                    let active = cx
                        .update(|cx| {
                            win_handle
                                .update(cx, |_, window, _| window.is_window_active())
                                .unwrap_or(true)
                        });
                    if !active {
                        poll_ms = MAX_POLL_MS;
                        continue;
                    }
                    let cur_page = *crate::PAGE_AREA.lock();
                    let area = cur_page
                        .map(|p| p.page_screen_px)
                        .unwrap_or(initial_area);
                    let latest_rect = cur_page.map(|p| p.page_rel_logical);
                    let svg_clone = svg.clone();
                    let (changed, next_img, updated_bgr) = cx
                        .background_executor()
                        .spawn(async move {
                            let (changed, next) = match crate::backdrop::blurred_frame_if_changed(
                                area,
                                &mut prev_bgr,
                            ) {
                                Some(Some(bmp)) => (true, decode_backdrop_bmp(bmp, &svg_clone)),
                                _ => (false, None),
                            };
                            (changed, next, prev_bgr)
                        })
                        .await;
                    prev_bgr = updated_bgr;
                    poll_ms = if changed {
                        MIN_POLL_MS
                    } else {
                        (poll_ms * 2).min(MAX_POLL_MS)
                    };
                    let Some(render_img) = next_img else {
                        continue;
                    };
                    let keep_going = cx
                        .update(|cx| {
                            win_handle
                                .update(cx, |_, window, cx| {
                                    this.update(cx, |this, cx| {
                                        if this.closing {
                                            cx.drop_image(render_img, Some(window));
                                            return false;
                                        }
                                        if let Some(r) = latest_rect {
                                            this.page_rect = Some(r);
                                        }
                                        if let Some(old) = this.backdrop.replace(render_img) {
                                            cx.drop_image(old, Some(window));
                                        }
                                        cx.notify();
                                        true
                                    })
                                    .unwrap_or(false)
                                })
                                .unwrap_or(false)
                        });
                    if !keep_going {
                        break;
                    }
                }
            })
            .detach();
        }

        let mut this = Self {
            controller,
            input,
            results: Vec::new(),
            targets: Vec::new(),
            index,
            hits: Vec::new(),
            selected: 0,
            scroll_handle: ScrollHandle::new(),
            scope: CommandScope::All,
            site: None,
            site_hint: None,
            mode,
            backdrop,
            page_rect,
            opened_at: Instant::now(),
            was_active: window.is_window_active(),
            closing: false,
            suggest_seq: 0,
            inline_mode,
            _subscriptions: subscriptions,
        };
        this.refresh(&initial_text, cx);
        this
    }

    /// Enters or leaves (`None`) direct site search with an empty field.
    fn set_site(&mut self, site: Option<&'static SiteSearch>, window: &mut Window, cx: &mut Context<Self>) {
        self.site = site;
        self.suggest_seq += 1;
        self.input.update(cx, |tf, cx| tf.set_text("", window, cx));
        self.refresh("", cx);
        self.selected = 0;
        self.scroll_handle.scroll_to_item(0);
        cx.notify();
    }

    fn refresh(&mut self, query: &str, cx: &mut Context<Self>) {
        if let Some(site) = self.site {
            let q = query.trim();
            let (title, url) = if q.is_empty() {
                (format!("Open {}", site.name), site.home_url())
            } else {
                (format!("Search {} for \"{q}\"", site.name), site.search_url(q))
            };
            self.scope = CommandScope::All;
            self.site_hint = None;
            self.results = vec![CommandItem {
                title,
                subtitle: url.clone(),
                badge: site.name.to_owned(),
                shortcut: "Enter".to_owned(),
                score: 0,
                kind: CommandKind::NavigateUrl(url),
            }];
            self.targets = vec![None];
            return;
        }
        let (scope, _) = parse_command_scope(query);
        self.scope = scope;
        self.site_hint = (scope == CommandScope::All).then(|| match_site(query)).flatten();
        let data = &self.controller.read(cx).data;
        let direct = query_palette(data, &self.index, query, &mut self.hits);
        self.results.clear();
        self.targets.clear();
        if let Some(d) = direct {
            self.results.push(d);
            self.targets.push(None);
        }
        for item in pin_to_folder_items(data, query) {
            self.results.push(item);
            self.targets.push(None);
        }
        for &hit in &self.hits {
            self.results.push(self.index.command_item(data, hit));
            self.targets.push(Some(hit.1));
        }
        let max_res = tok(|t| t.cmdbar_max_results);
        self.results.truncate(max_res);
        self.targets.truncate(max_res);
    }

    /// Targets `CommandKind` can't express. Returns `None` to fall back to the row's `CommandKind`,
    /// otherwise whether to refocus the main window afterwards.
    fn run_target(&mut self, target: PaletteTarget, cx: &mut Context<Self>) -> Option<bool> {
        self.controller.update(cx, |c, cx| match target {
            PaletteTarget::Folder(sid, fid) => {
                c.switch_space(sid, cx);
                let collapsed = c.data.spaces.iter().find(|s| s.id == sid).and_then(|s| folder_collapsed(&s.pinned, fid));
                if collapsed == Some(true) {
                    c.data.toggle_folder(sid, fid);
                    c.mark_dirty(cx);
                }
                Some(true)
            }
            PaletteTarget::Profile(pid) if !c.data.spaces.iter().any(|s| s.profile_id == pid) => {
                c.open_settings_page(Some(SettingsSection::Profiles), cx);
                Some(true)
            }
            PaletteTarget::Download(id) => {
                let done = c.data.downloads.iter().find(|d| d.id == id && d.status == DownloadStatus::Completed);
                match done.map(|d| d.save_path.clone()).filter(|p| !p.is_empty()) {
                    Some(path) => c.open_download_file(&path, cx),
                    None => c.open_downloads_page(cx),
                }
                Some(true)
            }
            PaletteTarget::Extension(rt) => {
                c.open_extension_popup(rt, cx);
                Some(false)
            }
            PaletteTarget::Settings(i) => {
                c.open_settings_page(SettingsSection::ALL.get(i).copied(), cx);
                Some(true)
            }
            _ => None,
        })
    }

    /// Opt-in search suggestions: 150 ms debounce, fetched on a worker thread, stale replies dropped.
    fn request_suggestions(&mut self, query: String, cx: &mut Context<Self>) {
        self.suggest_seq += 1;
        let seq = self.suggest_seq;
        if self.site.is_some() || parse_command_scope(&query).0 != CommandScope::All {
            return;
        }
        let data = &self.controller.read(cx).data;
        let engine = data.active_profile().search_engine.clone();
        if !data.search_suggestions || suggest_url(&engine, &query).is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            if this
                .update(cx, |this, _| this.suggest_seq != seq)
                .unwrap_or(true)
            {
                return;
            }
            let (tx, rx) = flume::bounded(1);
            let fetch_engine = engine.clone();
            std::thread::spawn(move || {
                let _ = tx.send(fetch_suggestions(&fetch_engine, &query));
            });
            let Ok(list) = rx.recv_async().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.suggest_seq != seq {
                    return;
                }
                this.results.extend(list.into_iter().map(|s| CommandItem {
                    subtitle: format!("Search {}", engine.label()),
                    badge: "Suggestion".to_owned(),
                    shortcut: String::new(),
                    score: 0,
                    kind: CommandKind::SearchWeb(engine.search_url(&s)),
                    title: s,
                }));
                cx.notify();
            });
        })
        .detach();
    }

    fn dispatch_kind(
        &mut self,
        kind: CommandKind,
        split: bool,
        peek: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing {
            return;
        }
        let in_place = self.mode == CommandBarMode::EditCurrentUrl && !split && !peek;
        let opens_popup = peek
            || matches!(
                kind,
                CommandKind::Action(arona_core::BrowserAction::OpenMiniWindow)
            );
        self.controller.update(cx, |ctrl, cx| match &kind {
            CommandKind::NavigateUrl(url) | CommandKind::SearchWeb(url) if in_place => {
                ctrl.navigate_active_tab(url.clone(), cx);
            }
            _ => ctrl.execute_command(kind, split, peek, cx),
        });
        self.close(!opens_popup, window, cx);
    }

    fn run_selected(
        &mut self,
        split: bool,
        peek: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(item) = self.results.get(self.selected).cloned() {
            let target = self.targets.get(self.selected).copied().flatten();
            if !split
                && !peek
                && let Some(i) = target
                && let Some(refocus) = self.run_target(self.index.entries[i as usize].target.clone(), cx)
            {
                self.close(refocus, window, cx);
                return;
            }
            self.dispatch_kind(item.kind, split, peek, window, cx);
        } else {
            self.close(true, window, cx);
        }
    }

    pub(crate) fn close(&mut self, refocus_main: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        if self.inline_mode {
            if let Some(old) = self.backdrop.take() {
                cx.drop_image(old, Some(window));
            }
            self.controller.update(cx, |ctrl, cx| ctrl.dismiss_inline_overlay(cx));
            return;
        }
        let my_handle = window.window_handle();
        let main_h = self.controller.update(cx, |ctrl, _| {
            if ctrl.command_bar_window == Some(my_handle) {
                ctrl.command_bar_window = None;
            }
            ctrl.main_window_handle
        });
        // The backdrop fades with the bar, so its image is released last.
        let backdrop = self.backdrop.clone();
        leave(window, cx, refocus_main && main_h.is_some(), move |window, cx| {
            if let Some(old) = backdrop {
                cx.drop_image(old, Some(window));
            }
        });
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

impl Render for CommandBarWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = arona_core::appearance::active_theme(&self.controller.read(cx).data);

        let rows: Vec<_> = self
            .results
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let is_selected = idx == self.selected;
                let kind = item.kind.clone();
                div()
                    .id(SharedString::from(format!("cmd-row-{idx}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded_lg()
                    .when(is_selected, |d| {
                        d.bg(hex_rgba(theme.accent, 0.22))
                            .border_1()
                            .border_color(hex_rgba(theme.accent, 0.6))
                    })
                    .when(!is_selected, |d| {
                        d.border_1()
                            .border_color(hex_rgba(theme.border, 0.0))
                            .hover(|s| s.bg(subtle_white(0.06)))
                    })
                    .tactile()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.dispatch_kind(kind.clone(), false, false, window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .flex_1()
                            .overflow_hidden()
                            .child(
                                div()
                                    .px(px(7.))
                                    .py(px(2.))
                                    .rounded_md()
                                    .bg(hex_rgba(theme.surface_bg, 0.95))
                                    .text_xs()
                                    .text_color(hex_rgba(theme.accent, 1.0))
                                    .child(item.badge.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(hex_rgba(theme.text_primary, 1.0))
                                            .truncate()
                                            .child(item.title.clone()),
                                    )
                                    .when(!item.subtitle.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(hex_rgba(theme.text_muted, 0.9))
                                                .truncate()
                                                .child(item.subtitle.clone()),
                                        )
                                    }),
                            ),
                    )
                    .when(!item.shortcut.is_empty(), |d| {
                        d.child(
                            div()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded_md()
                                .bg(hex_rgba(theme.frame_bg, 0.9))
                                .text_xs()
                                .text_color(hex_rgba(theme.text_muted, 1.0))
                                .child(item.shortcut.clone()),
                        )
                    })
            })
            .collect();

        // The window covers the whole browser client area so the bar sits in the exact middle of
        // the window, while `backdrop` + the dim fade cover only `page_rect` (the website view),
        // leaving the sidebar and top bar crisp. Clicking anywhere outside the bar closes it.
        let page_layer = match self.page_rect {
            Some([x, y, w, h]) => div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)),
            None => div().absolute().top_0().left_0().size_full(),
        };

        crate::theme_util::root_type(div(), window)
            .size_full()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close(true, window, cx)),
            )
            // Before the text field sees the key: Tab picks the hinted site, Backspace in an
            // empty field leaves it again.
            .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if this.closing {
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.modifiers.modified() {
                    return;
                }
                let next = match ev.keystroke.key.as_str() {
                    "tab" if this.site_hint.is_some() => this.site_hint,
                    "backspace" if this.site.is_some() && this.input.read(cx).text().is_empty() => None,
                    _ => return,
                };
                cx.stop_propagation();
                this.set_site(next, window, cx);
            }))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                let m = &ev.keystroke.modifiers;
                if (m.control || m.platform)
                    && m.shift
                    && !m.alt
                    && ev.keystroke.key.eq_ignore_ascii_case("v")
                {
                    if let Some(raw) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        let pasted = raw.trim().to_owned();
                        if !pasted.is_empty() {
                            cx.stop_propagation();
                            let edit_current = this.mode == CommandBarMode::EditCurrentUrl;
                            this.controller.update(cx, |c, cx| {
                                let engine = c.data.active_profile().search_engine.clone();
                                if let Some(urls) = arona_core::url_util::parse_url_list(&pasted, &engine) {
                                    c.open_url_list(urls, cx);
                                } else if edit_current {
                                    c.navigate_active_tab(pasted, cx);
                                } else {
                                    c.open_url_in_new_tab(pasted, true, cx);
                                }
                            });
                            this.close(false, window, cx);
                        }
                    }
                }
            }))
            .child(
                page_layer
                    .overflow_hidden()
                    .when_some(self.backdrop.clone(), |d, image| {
                        let blur = div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .bg(hex_rgba(0x0B0C10, 1.0))
                            .child(img(image).size_full().object_fit(ObjectFit::Fill));
                        // Inline there is no page behind the bar to fade from.
                        d.child(if self.inline_mode {
                            blur.into_any_element()
                        } else {
                            arrive(blur, "cmd-bar-blur", arona_motion::Tween::Dim, 0.0)
                        })
                    })
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .with_animation(
                                "cmd-bar-dim",
                                tween(arona_motion::Tween::Dim),
                                |el, delta| {
                                    el.bg(hex_rgba(0x05060A, 0.35 * delta.clamp(0.0, 1.0)))
                                },
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(tok(|t| t.cmdbar_width) + 24.))
                    .h(spx(460.))
                    .max_w_full()
                    .max_h_full()
                    .p(px(12.))
                    .child(arrive(
                        orbit_floating_glass(
                            div()
                                .flex()
                                .flex_col()
                                .size_full()
                                .rounded(px(14.))
                                .p(px(14.))
                                .gap(px(10.)),
                            theme.sidebar_bg,
                        )
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .when_some(self.site.map(|s| s.name).or(self.scope.chip_label()), |d, chip| {
                                    d.child(arrive(
                                        div()
                                            .flex_none()
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded_md()
                                            .bg(hex_rgba(theme.accent, 0.2))
                                            .border_1()
                                            .border_color(hex_rgba(theme.accent, 0.55))
                                            .text_xs()
                                            .text_color(hex_rgba(theme.text_primary, 0.96))
                                            .child(chip),
                                        SharedString::from(format!("cmd-chip-{chip}")),
                                        arona_motion::Tween::Fade,
                                        0.0,
                                    ))
                                })
                                .child(div().flex_1().min_w_0().child(self.input.clone()))
                                .when_some(self.site_hint, |d, site| {
                                    d.child(arrive(
                                        div()
                                            .flex_none()
                                            .text_xs()
                                            .text_color(hex_rgba(theme.text_muted, 0.95))
                                            .child(format!("Tab  Search {}", site.name)),
                                        SharedString::from(format!("cmd-hint-{}", site.name)),
                                        arona_motion::Tween::Fade,
                                        0.0,
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .id("cmd-list")
                                .flex()
                                .flex_col()
                                .flex_1()
                                .gap(px(4.))
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll_handle)
                                .when(rows.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .py(px(18.))
                                            .text_xs()
                                            .text_color(hex_rgba(theme.text_muted, 0.85))
                                            .child(match self.scope {
                                                CommandScope::Closed => "No recently closed tabs match",
                                                CommandScope::Tabs => "No open tabs match",
                                                CommandScope::Pins => "No favorites or pinned tabs match",
                                                CommandScope::History => "No history entries match",
                                                CommandScope::Actions => "No browser commands match",
                                                CommandScope::All => "No matching tabs or commands",
                                            }),
                                    )
                                })
                                .children(rows),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pt(px(10.))
                                .px(px(4.))
                                .border_t_1()
                                .border_color(hex_rgba(theme.border, 0.5))
                                .text_xs()
                                .text_color(hex_rgba(theme.text_muted, 0.85))
                                .child("Enter Open  ·  Shift+Enter Split  ·  Alt+Enter Peek  ·  @tabs @pins @history @closed >")
                                .child("Esc"),
                        ),
                        "cmd-bar-enter",
                        arona_motion::Tween::Hero,
                        10.0,
                    )),
            )
    }
}
