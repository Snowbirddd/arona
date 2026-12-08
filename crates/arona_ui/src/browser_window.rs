//! Main `BrowserWindow` root view driving GPUI spring motion, WebView2 bounds lockstep,
//! async WebEvent consumption, auto-archive sweeps, and global browser shortcuts.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use arona_core::{EaselCardKind, EaselId, FolderId, SpaceId, TabId};
use arona_engine::ShortcutKey;
use arona_motion::{ColorRgba, ColorSpring, MotionClock, Spring, SpringPreset};
use chrono::Utc;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, InteractiveElement, KeyDownEvent, Keystroke,
    MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Render, ScrollHandle, Styled,
    Subscription,
    Window, div, prelude::*, px,
};
#[cfg(windows)]
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ScreenToClient,
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
        WindowsAndMessaging::{
            GA_ROOT, GetAncestor, GetClientRect, GetCursorPos, GetForegroundWindow, WindowFromPoint,
        },
    },
};

use crate::color_picker::{ColorTarget, format_hex_color, parse_hex_color, rgb_to_hsv};
use crate::content_frame::{
    BEZEL_PAD, TOP_CHROME_HEIGHT, left_bezel_pad, render_content_body, render_top_bar,
    sync_webview_bounds,
};
use crate::downloads_page::DownloadsInputs;
use crate::drawer::{DrawerInputs, render_drawer};
use crate::easels_page::EaselsInputs;
use crate::history_page::HistoryInputs;
use crate::settings_page::SettingsInputs;
use crate::sidebar::{DraggedTab, render_sidebar};
use crate::state::{BrowserController, hwnd_from_window};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{hex_rgba, orbit_glass, orbit_space_backdrop, to_gpui_rgba};

const DRAWER_WIDTH: f32 = 340.0;
const FIND_BAR_HEIGHT: f32 = 42.0;

pub struct BrowserWindow {
    pub controller: Entity<BrowserController>,
    focus_handle: FocusHandle,
    clock: MotionClock,
    pub sidebar_width_spring: Spring,
    pub drawer_width_spring: Spring,
    pub find_bar_height_spring: Spring,
    pub top_bar_height_spring: Spring,
    pub toast_spring: Spring,
    pub zoom_badge_spring: Spring,
    pub tab_switch_spring: Spring,
    pub drag_split_spring: Spring,
    pub last_active_tab_id: Option<TabId>,
    pub frame_bg_spring: ColorSpring,
    pub sidebar_bg_spring: ColorSpring,
    pub accent_spring: ColorSpring,
    anim_scheduled: bool,
    pub dragging_sidebar: bool,
    pub drag_start_x: f32,
    pub drag_start_width: f32,
    pub dragging_split_divider: Option<usize>,
    pub split_drag_start_x: f32,
    pub find_input: Entity<TextField>,
    pub new_tab_input: Entity<TextField>,
    pub color_picker_target: ColorTarget,
    pub color_picker_hsv: (f32, f32, f32),
    pub color_hex_input: Entity<TextField>,
    pub drawer_inputs: Option<DrawerInputs>,
    pub settings_inputs: Option<SettingsInputs>,
    pub downloads_inputs: Option<DownloadsInputs>,
    pub easels_inputs: Option<EaselsInputs>,
    pub history_inputs: Option<HistoryInputs>,
    /// Shared inline rename field for sidebar folders / tabs.
    pub rename_input: Entity<TextField>,
    /// Whether this window is currently fullscreen (sidebar + top bar hidden).
    pub fullscreen: bool,
    pub selected_easel_id: Option<EaselId>,
    pub easel_draft_kind: EaselCardKind,
    pub new_profile_incognito: bool,
    pub last_drawer_host: Option<String>,
    pub last_drawer_space: Option<SpaceId>,
    pub hovered_tab: Option<TabId>,
    pub hovered_folder: Option<FolderId>,
    pub hovered_pinned_hdr: bool,
    pub media_trigger_hovered: bool,
    pub media_panel_hovered: bool,
    pub downloads_trigger_hovered: bool,
    pub downloads_flyout_hovered: bool,
    pub downloads_flyout_pinned: bool,
    pub top_bar_hover_reveal: bool,
    pub sidebar_hover_reveal: bool,
    auto_hide_monitor_active: bool,
    pub dragging_tab_id: Option<TabId>,
    pub drag_over_space_id: Option<SpaceId>,
    pub drag_over_split_zone: bool,
    pub(crate) last_media_snapshot: Option<crate::sidebar::MediaSnapshot>,
    pub(crate) media_settled: Rc<Cell<bool>>,
    pub seen_tab_ids: HashSet<TabId>,
    pub last_space_id: Option<SpaceId>,
    pub space_switch_seq: u64,
    pub space_switch_dir: i8,
    pub window_minimized: bool,
    /// Sidebar multi-selection (Ctrl/Shift+click); window-local, never persisted.
    pub selected_tabs: HashSet<TabId>,
    /// Last plainly or Ctrl-clicked sidebar row: the Shift+click range start.
    pub select_anchor: Option<TabId>,
    /// Scroll state of the sidebar tab list, used to bring the active row into view.
    pub tabs_scroll: ScrollHandle,
    /// Active tab the tab list last scrolled to (scroll only when this changes).
    pub last_scrolled_tab: Option<TabId>,
    /// Tab row whose own buttons are under the cursor; that row's tooltip stays closed.
    pub row_actions_hovered: Option<TabId>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for BrowserWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BrowserWindow {
    pub fn new(
        controller: Entity<BrowserController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let main_hwnd = hwnd_from_window(window);
        let initial_app_icon = controller.read(cx).data.effective_app_icon();
        crate::popup_frame::apply_window_icon_preset(main_hwnd, initial_app_icon);
        let main_handle = window.window_handle();
        let window_id = main_handle.window_id();
        let main_display = window.display(cx);
        let main_display_id = main_display.as_ref().map(|d| d.id());
        let main_display_bounds = main_display.map(|d| d.bounds());
        let main_bounds = window.bounds();

        let (start_background_loops, sidebar_w, sidebar_collapsed, hide_top_bar, theme) = {
            let ctrl = controller.read(cx);
            let theme = ctrl
                .data
                .active_space()
                .map(|s| s.theme.clone())
                .unwrap_or_else(|| arona_core::SpaceTheme::presets()[0].clone());
            (
                ctrl.main_window_handle.is_none(),
                ctrl.data.sidebar_width,
                ctrl.data.sidebar_collapsed,
                ctrl.data.hide_top_bar,
                theme,
            )
        };

        let init_sidebar = if sidebar_collapsed { 0.0 } else { sidebar_w };
        let init_top_bar = if hide_top_bar { 0.0 } else { TOP_CHROME_HEIGHT };

        controller.update(cx, |ctrl, _| {
            ctrl.register_browser_window(window_id, main_hwnd, main_handle);
            ctrl.set_focused_browser_window(
                window_id,
                main_hwnd,
                main_handle,
                Some(main_bounds),
                main_display_bounds,
            );
            ctrl.update_main_window_placement(main_display_id, main_bounds, main_display_bounds);
            ctrl.ensure_visible_views_created();
        });

        let ctrl_for_close = controller.clone();
        window.on_window_should_close(cx, move |_window, cx| {
            ctrl_for_close.update(cx, |ctrl, cx| {
                ctrl.force_save();
                ctrl.close_pip(cx);
                ctrl.unregister_browser_window(window_id);
            });
            true
        });

        let find_input = cx.new(|cx| {
            TextField::new("Find in page...", false, window, cx).with_colors(
                theme.frame_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
            )
        });

        let sub_find = cx.subscribe_in(&find_input, window, |this, _, ev, _window, cx| {
            let tid_opt = this.controller.read(cx).data.active_tab_id();
            match ev {
                TextFieldEvent::Changed(q) => {
                    if let Some(tid) = tid_opt {
                        this.controller.read(cx).engine.find_in_page(tid, q, true);
                    }
                }
                TextFieldEvent::Submit(q) => {
                    if let Some(tid) = tid_opt {
                        this.controller.read(cx).engine.find_in_page(tid, q, true);
                    }
                }
                TextFieldEvent::Cancel => {
                    this.controller.update(cx, |c, cx| {
                        c.find_bar_open = false;
                        if let Some(tid) = tid_opt {
                            c.engine.clear_find(tid);
                        }
                        cx.notify();
                    });
                }
                _ => {}
            }
        });

        let new_tab_input = cx.new(|cx| {
            TextField::new("Search or enter URL...", false, window, cx).with_colors(
                theme.surface_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
            )
        });

        let sub_new_tab = cx.subscribe_in(&new_tab_input, window, |this, tf, ev, window, cx| {
            if let TextFieldEvent::Submit(raw) = ev {
                let query = raw.trim().to_owned();
                if !query.is_empty() {
                    this.controller
                        .update(cx, |c, cx| c.navigate_active_tab(query, cx));
                    tf.update(cx, |tf, cx| tf.set_text("", window, cx));
                }
            }
        });

        let color_hex_input = cx.new(|cx| {
            let mut tf = TextField::new("#000000", false, window, cx).with_colors(
                theme.frame_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
            );
            tf.set_text(format_hex_color(theme.sidebar_bg), window, cx);
            tf
        });

        let sub_color_hex = cx.subscribe_in(&color_hex_input, window, |this, _, ev, _window, cx| {
            let raw = match ev {
                TextFieldEvent::Changed(s) | TextFieldEvent::Submit(s) => s,
                _ => return,
            };
            if let Some(rgb) = parse_hex_color(raw) {
                let target = this.color_picker_target;
                this.color_picker_hsv = rgb_to_hsv(rgb);
                this.controller
                    .update(cx, |c, cx| c.set_active_space_color(target, rgb, cx));
            }
        });

        let sub_ctrl = cx.observe(&controller, |_, _, cx| cx.notify());

        let ctrl_for_keys = controller.clone();
        let sub_keys = cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != main_handle || ev.keystroke.key.is_empty() {
                return;
            }
            if ctrl_for_keys.read(cx).recording_shortcut.is_some() {
                if let Some(chord) = keystroke_chord(&ev.keystroke) {
                    ctrl_for_keys.update(cx, |c, cx| c.record_shortcut_chord(chord, cx));
                    cx.stop_propagation();
                }
                return;
            }
            if let Some(sc) = keystroke_chord(&ev.keystroke).and_then(|c| ShortcutKey::from_chord(&c))
                && sc != ShortcutKey::Escape
            {
                ctrl_for_keys.update(cx, |c, cx| c.handle_shortcut(None, sc, cx));
                cx.stop_propagation();
            }
        });

        let sub_bounds = cx.observe_window_bounds(window, |this, window, cx| {
            let disp = window.display(cx);
            let disp_id = disp.as_ref().map(|d| d.id());
            let disp_bounds = disp.map(|d| d.bounds());
            let win_bounds = window.bounds();
            let win_handle = window.window_handle();
            let win_id = win_handle.window_id();
            let this_hwnd = hwnd_from_window(window);
            let active = window.is_window_active();
            let minimized = this.controller.update(cx, |ctrl, _| {
                if active {
                    ctrl.set_focused_browser_window(
                        win_id,
                        this_hwnd,
                        win_handle,
                        Some(win_bounds),
                        disp_bounds,
                    );
                    ctrl.update_main_window_placement(disp_id, win_bounds, disp_bounds);
                }
                this_hwnd.is_some_and(|h| ctrl.engine.is_parent_minimized(h))
            });
            if minimized != this.window_minimized {
                this.window_minimized = minimized;
                this.controller.update(cx, |ctrl, _| {
                    if let Some(h) = this_hwnd {
                        ctrl.sync_window_visibility(h, minimized);
                    } else {
                        ctrl.engine.set_window_hidden(minimized);
                    }
                    // A floated PiP keeps playing; process-wide EcoQoS would make it stutter.
                    ctrl.engine
                        .set_background_power_mode((minimized || !active) && ctrl.pip.is_none());
                });
            }
            if !minimized {
                sync_webview_bounds(
                    this,
                    this.sidebar_width_spring.value(),
                    this.drawer_width_spring.value(),
                    this.find_bar_height_spring.value(),
                    this.top_bar_height_spring.value(),
                    window,
                    cx,
                );
            }
        });

        let sub_activation = cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            let disp = window.display(cx);
            let disp_id = disp.as_ref().map(|d| d.id());
            let disp_bounds = disp.map(|d| d.bounds());
            let win_bounds = window.bounds();
            let win_handle = window.window_handle();
            let win_id = win_handle.window_id();
            let this_hwnd = hwnd_from_window(window);
            let minimized = this.controller.update(cx, |ctrl, _| {
                if active {
                    ctrl.set_focused_browser_window(
                        win_id,
                        this_hwnd,
                        win_handle,
                        Some(win_bounds),
                        disp_bounds,
                    );
                    ctrl.update_main_window_placement(disp_id, win_bounds, disp_bounds);
                }
                let min = this_hwnd.is_some_and(|h| ctrl.engine.is_parent_minimized(h));
                if let Some(h) = this_hwnd {
                    ctrl.sync_window_visibility(h, min);
                } else {
                    ctrl.engine.set_window_hidden(min);
                }
                ctrl.engine
                    .set_background_power_mode((!active || min) && ctrl.pip.is_none());
                min
            });
            this.window_minimized = minimized;
            if active && !minimized {
                sync_webview_bounds(
                    this,
                    this.sidebar_width_spring.value(),
                    this.drawer_width_spring.value(),
                    this.find_bar_height_spring.value(),
                    this.top_bar_height_spring.value(),
                    window,
                    cx,
                );
            } else if !active {
                this.clear_tab_drag(cx);
            }
        });

        if start_background_loops {
            controller.update(cx, |ctrl, cx| ctrl.start_background_asset_prewarm(cx));

            let ctrl_init = controller.clone();
            window.on_next_frame(move |_, cx| {
                cx.spawn(async move |cx| {
                    // Let GPUI present the first painted frame to DWM before CefInitialize
                    // runs on the main thread.
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    let _ = cx.update(|cx| {
                        ctrl_init.update(cx, |ctrl, _| {
                            ctrl.engine.start_initialize();
                        });
                    });
                })
                .detach();
            });

            // 1. Zero-polling async WebEvent consumer (wakes immediately on WebView2 events)
            let rx = controller.read(cx).engine.event_receiver();
            let ctrl_ev = controller.clone();
            cx.spawn(async move |_this, cx| {
                while let Ok(first) = rx.recv_async().await {
                    let mut batch = vec![first];
                    while let Ok(extra) = rx.try_recv() {
                        batch.push(extra);
                    }
                    let _ = ctrl_ev.update(cx, |ctrl, cx| {
                        for ev in batch {
                            ctrl.handle_web_event(ev, cx);
                        }
                    });
                }
            })
            .detach();

            // 2. Low-frequency periodic idle tab hibernation (15m) & dirty save (every 60s)
            let ctrl_timer = controller.downgrade();
            cx.spawn(async move |_this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(60)).await;
                    let res = ctrl_timer.update(cx, |ctrl, _cx| {
                        let now = Utc::now();
                        // Hibernate idle background non-audio tabs to save RAM/CPU.
                        ctrl.sleep_idle_tabs();
                        if arona_core::filter_lists::auto_refresh_due(now) {
                            ctrl.refresh_filter_lists(None, false, _cx);
                        }
                        ctrl.save_if_dirty();
                    });
                    if res.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }

        let rename_input = cx.new(|cx| {
            TextField::new("Name", false, window, cx).with_colors(
                theme.surface_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
            )
        });
        let sub_rename = cx.subscribe_in(&rename_input, window, |this, _, ev, _window, cx| {
            match ev {
                TextFieldEvent::Submit(text) => {
                    let text = text.clone();
                    this.controller
                        .update(cx, |c, cx| c.commit_sidebar_rename(&text, cx));
                }
                TextFieldEvent::Cancel => {
                    this.controller.update(cx, |c, cx| c.cancel_sidebar_rename(cx));
                }
                _ => {}
            }
        });
        // Clicking away from the rename field cancels it (Enter commits, Escape cancels).
        let rename_focus = rename_input.read(cx).focus_handle(cx);
        let sub_rename_blur = cx.on_blur(&rename_focus, window, |this, _window, cx| {
            this.controller.update(cx, |c, cx| c.cancel_sidebar_rename(cx));
        });

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let subscriptions = vec![
            sub_rename,
            sub_rename_blur,
            sub_find,
            sub_new_tab,
            sub_color_hex,
            sub_ctrl,
            sub_keys,
            sub_bounds,
            sub_activation,
        ];

        Self {
            controller,
            focus_handle,
            clock: MotionClock::new(),
            sidebar_width_spring: Spring::new(init_sidebar, SpringPreset::Sidebar),
            drawer_width_spring: Spring::new(0.0, SpringPreset::Sidebar),
            find_bar_height_spring: Spring::new(0.0, SpringPreset::Sidebar),
            top_bar_height_spring: Spring::new(init_top_bar, SpringPreset::Sidebar),
            toast_spring: Spring::new(0.0, SpringPreset::Toast),
            zoom_badge_spring: Spring::new(0.0, SpringPreset::Toast),
            tab_switch_spring: Spring::new(1.0, SpringPreset::Toast),
            drag_split_spring: Spring::new(0.0, SpringPreset::Snappy),
            last_active_tab_id: None,
            frame_bg_spring: ColorSpring::from_hex(theme.frame_bg, SpringPreset::SpaceSwipe),
            sidebar_bg_spring: ColorSpring::from_hex(theme.sidebar_bg, SpringPreset::SpaceSwipe),
            accent_spring: ColorSpring::from_hex(theme.accent, SpringPreset::SpaceSwipe),
            anim_scheduled: false,
            dragging_sidebar: false,
            drag_start_x: 0.0,
            drag_start_width: sidebar_w,
            dragging_split_divider: None,
            split_drag_start_x: 0.0,
            find_input,
            new_tab_input,
            color_picker_target: ColorTarget::Sidebar,
            color_picker_hsv: rgb_to_hsv(theme.sidebar_bg),
            color_hex_input,
            drawer_inputs: None,
            settings_inputs: None,
            downloads_inputs: None,
            easels_inputs: None,
            history_inputs: None,
            rename_input,
            fullscreen: false,
            selected_easel_id: None,
            easel_draft_kind: EaselCardKind::Text,
            new_profile_incognito: false,
            last_drawer_host: None,
            last_drawer_space: None,
            hovered_tab: None,
            hovered_folder: None,
            hovered_pinned_hdr: false,
            media_trigger_hovered: false,
            media_panel_hovered: false,
            downloads_trigger_hovered: false,
            downloads_flyout_hovered: false,
            downloads_flyout_pinned: false,
            top_bar_hover_reveal: false,
            sidebar_hover_reveal: false,
            auto_hide_monitor_active: false,
            dragging_tab_id: None,
            drag_over_space_id: None,
            drag_over_split_zone: false,
            last_media_snapshot: None,
            media_settled: Rc::new(Cell::new(false)),
            seen_tab_ids: HashSet::new(),
            last_space_id: None,
            space_switch_seq: 0,
            space_switch_dir: 1,
            window_minimized: false,
            selected_tabs: HashSet::new(),
            select_anchor: None,
            tabs_scroll: ScrollHandle::new(),
            last_scrolled_tab: None,
            row_actions_hovered: None,
            _subscriptions: subscriptions,
        }
    }

    /// Lazily initializes and returns the Inspector Drawer text inputs.
    pub fn ensure_drawer_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut DrawerInputs {
        if self.drawer_inputs.is_none() {
            self.drawer_inputs = Some(DrawerInputs::new(window, cx));
        }
        self.drawer_inputs
            .as_mut()
            .expect("drawer_inputs initialized")
    }

    /// Lazily initializes and returns the Settings page text inputs.
    pub fn ensure_settings_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut SettingsInputs {
        if self.settings_inputs.is_none() {
            let (inputs, subs) = SettingsInputs::new(window, cx);
            self._subscriptions.extend(subs);
            self.settings_inputs = Some(inputs);
        }
        self.settings_inputs
            .as_mut()
            .expect("settings_inputs initialized")
    }

    /// Lazily initializes and returns the Downloads page search input.
    pub fn ensure_downloads_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut DownloadsInputs {
        if self.downloads_inputs.is_none() {
            let (inputs, subs) = DownloadsInputs::new(window, cx);
            self._subscriptions.extend(subs);
            self.downloads_inputs = Some(inputs);
        }
        self.downloads_inputs
            .as_mut()
            .expect("downloads_inputs initialized")
    }

    /// Lazily initializes and returns the History page search input.
    pub fn ensure_history_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut HistoryInputs {
        if self.history_inputs.is_none() {
            let (inputs, subs) = HistoryInputs::new(window, cx);
            self._subscriptions.extend(subs);
            self.history_inputs = Some(inputs);
        }
        self.history_inputs
            .as_mut()
            .expect("history_inputs initialized")
    }

    /// Lazily initializes and returns the Easels page text inputs.
    pub fn ensure_easels_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut EaselsInputs {
        if self.easels_inputs.is_none() {
            let (inputs, subs) = EaselsInputs::new(window, cx);
            self._subscriptions.extend(subs);
            self.easels_inputs = Some(inputs);
        }
        self.easels_inputs
            .as_mut()
            .expect("easels_inputs initialized")
    }

    /// Clears any active tab drag-and-drop state and hover highlights.
    pub fn clear_tab_drag(&mut self, cx: &mut Context<Self>) {
        if self.dragging_tab_id.is_some()
            || self.drag_over_space_id.is_some()
            || self.drag_over_split_zone
        {
            self.dragging_tab_id = None;
            self.drag_over_space_id = None;
            self.drag_over_split_zone = false;
            cx.notify();
        }
    }

    fn update_spring_targets(&mut self, cx: &mut Context<Self>) {
        let (
            sidebar_collapsed,
            sidebar_width,
            drawer_target,
            find_target,
            top_bar_target,
            toast_target,
            zoom_target,
            drag_split_target,
            active_tid,
            theme,
        ) = {
            let ctrl = self.controller.read(cx);
            let active_tab = ctrl.data.active_tab();
            let active_is_easels = active_tab.is_some_and(|t| {
                arona_core::url_util::is_easels_url(&t.url) || arona_core::url_util::is_history_url(&t.url)
            });
            let active_is_web = active_tab.is_some_and(|t| !arona_core::url_util::is_internal_page_url(&t.url));
            let internal_open = ctrl.settings_page_open || ctrl.downloads_page_open;
            let dr = if ctrl.active_drawer.is_some() && !internal_open && !active_is_easels {
                DRAWER_WIDTH
            } else {
                0.0
            };
            let fb = if ctrl.find_bar_open {
                FIND_BAR_HEIGHT
            } else {
                0.0
            };
            let tb = if self.fullscreen || (ctrl.data.hide_top_bar && !self.top_bar_hover_reveal) {
                0.0
            } else {
                TOP_CHROME_HEIGHT
            };
            let toast_on = ctrl.toast.is_some();
            let zoom_on = ctrl.zoom_badge_visible && !internal_open && active_is_web;
            let drag_split = if self.dragging_tab_id.is_some() && !internal_open {
                140.0
            } else {
                0.0
            };
            let active_tid = ctrl.data.active_tab_id();
            let theme = ctrl
                .data
                .active_space()
                .map(|s| s.theme.clone())
                .unwrap_or_else(|| arona_core::SpaceTheme::presets()[0].clone());
            (
                ctrl.data.sidebar_collapsed,
                ctrl.data.sidebar_width,
                dr,
                fb,
                tb,
                if toast_on { 1.0 } else { 0.0 },
                if zoom_on { 1.0 } else { 0.0 },
                drag_split,
                active_tid,
                theme,
            )
        };

        if !sidebar_collapsed && self.sidebar_hover_reveal {
            self.sidebar_hover_reveal = false;
        }
        let sidebar_effectively_open = !sidebar_collapsed || self.sidebar_hover_reveal;
        let sidebar_target = if sidebar_effectively_open && !self.fullscreen {
            sidebar_width
        } else {
            0.0
        };

        if self.last_active_tab_id != active_tid {
            if self.last_active_tab_id.is_some() {
                self.tab_switch_spring.snap(0.0);
                self.tab_switch_spring.set_target(1.0);
            }
            self.last_active_tab_id = active_tid;
        }

        if !self.dragging_sidebar {
            self.sidebar_width_spring.set_target(sidebar_target);
        }
        self.drawer_width_spring.set_target(drawer_target);
        self.find_bar_height_spring.set_target(find_target);
        self.top_bar_height_spring.set_target(top_bar_target);
        self.toast_spring.set_target(toast_target);
        self.zoom_badge_spring.set_target(zoom_target);
        self.drag_split_spring.set_target(drag_split_target);
        self.frame_bg_spring.set_target_hex(theme.frame_bg);
        self.sidebar_bg_spring.set_target_hex(theme.sidebar_bg);
        self.accent_spring.set_target_hex(theme.accent);
    }

    fn any_spring_active(&self) -> bool {
        !self.sidebar_width_spring.is_settled()
            || !self.drawer_width_spring.is_settled()
            || !self.find_bar_height_spring.is_settled()
            || !self.top_bar_height_spring.is_settled()
            || !self.toast_spring.is_settled()
            || !self.zoom_badge_spring.is_settled()
            || !self.tab_switch_spring.is_settled()
            || !self.drag_split_spring.is_settled()
            || !self.frame_bg_spring.is_settled()
            || !self.sidebar_bg_spring.is_settled()
            || !self.accent_spring.is_settled()
    }

    fn ensure_motion_loop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.window_minimized {
            // Snap any active springs immediately when minimized so GPUI skips D3D11 redraws.
            self.sidebar_width_spring.snap(self.sidebar_width_spring.target());
            self.drawer_width_spring.snap(self.drawer_width_spring.target());
            self.find_bar_height_spring.snap(self.find_bar_height_spring.target());
            self.top_bar_height_spring.snap(self.top_bar_height_spring.target());
            self.toast_spring.snap(self.toast_spring.target());
            self.zoom_badge_spring.snap(self.zoom_badge_spring.target());
            self.tab_switch_spring.snap(self.tab_switch_spring.target());
            self.drag_split_spring.snap(self.drag_split_spring.target());
            self.clock.reset();
            return;
        }
        if !self.any_spring_active() {
            self.clock.reset();
            return;
        }
        if self.anim_scheduled {
            return;
        }
        self.anim_scheduled = true;
        let weak = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.anim_scheduled = false;
                let dt = this.clock.tick();
                let mut active = false;
                active |= this.sidebar_width_spring.step(dt);
                active |= this.drawer_width_spring.step(dt);
                active |= this.find_bar_height_spring.step(dt);
                active |= this.top_bar_height_spring.step(dt);
                active |= this.toast_spring.step(dt);
                active |= this.zoom_badge_spring.step(dt);
                active |= this.tab_switch_spring.step(dt);
                active |= this.drag_split_spring.step(dt);
                active |= this.frame_bg_spring.step(dt);
                active |= this.sidebar_bg_spring.step(dt);
                active |= this.accent_spring.step(dt);

                sync_webview_bounds(
                    this,
                    this.sidebar_width_spring.value(),
                    this.drawer_width_spring.value(),
                    this.find_bar_height_spring.value(),
                    this.top_bar_height_spring.value(),
                    window,
                    cx,
                );
                if !active {
                    this.clock.reset();
                }
                cx.notify();
            });
        });
    }

    fn sync_auto_hide_top_bar_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (hide_top_bar, popups) = {
            let ctrl = self.controller.read(cx);
            (
                ctrl.data.hide_top_bar,
                [
                    ctrl.site_info_window.map(Into::into),
                    ctrl.context_menu_window,
                    ctrl.extension_cluster_window,
                    ctrl.command_bar_window,
                ],
            )
        };
        // Only windows that still exist hold the bar in place: a stale handle must not freeze it.
        let open: Vec<gpui::AnyWindowHandle> = cx.windows();
        let popup_open = popups.into_iter().flatten().any(|h| open.contains(&h));
        if !hide_top_bar || self.window_minimized {
            if self.top_bar_hover_reveal {
                self.top_bar_hover_reveal = false;
                self.update_spring_targets(cx);
                self.ensure_motion_loop(window, cx);
                cx.notify();
            }
            return false;
        }
        if popup_open {
            return true;
        }
        if let Some(next_reveal) = probe_top_bar_hover_win32(window, self.top_bar_hover_reveal)
            && next_reveal != self.top_bar_hover_reveal
        {
            self.top_bar_hover_reveal = next_reveal;
            self.update_spring_targets(cx);
            self.ensure_motion_loop(window, cx);
            cx.notify();
        }
        true
    }

    fn ensure_auto_hide_top_bar_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.auto_hide_monitor_active
            || self.window_minimized
            || !self.controller.read(cx).data.hide_top_bar
        {
            return;
        }
        let Some(win_handle) = window.window_handle().downcast::<BrowserWindow>() else {
            return;
        };
        self.auto_hide_monitor_active = true;
        cx.spawn(async move |_this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(40)).await;
                let keep = cx.update(|cx| {
                    win_handle
                        .update(cx, |bw, window, cx| {
                            let keep = bw.sync_auto_hide_top_bar_cursor(window, cx);
                            if !keep {
                                bw.auto_hide_monitor_active = false;
                            }
                            keep
                        })
                        .unwrap_or(false)
                });
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key.as_str() == "escape" {
            self.clear_tab_drag(cx);
            if !self.selected_tabs.is_empty() {
                self.selected_tabs.clear();
                cx.notify();
            }
            self.controller
                .update(cx, |c, cx| c.handle_shortcut(None, ShortcutKey::Escape, cx));
            cx.stop_propagation();
        }
    }
}

/// Canonical chord (`Ctrl+Shift+T`, `Escape`) for a GPUI keystroke; `None` for bare modifiers.
fn keystroke_chord(keystroke: &Keystroke) -> Option<String> {
    let m = keystroke.modifiers;
    if keystroke.key == "escape" {
        return (!m.control && !m.alt && !m.shift).then(|| "Escape".to_owned());
    }
    let key = arona_core::shortcuts::key_name_from_gpui(&keystroke.key)?;
    Some(arona_core::shortcuts::chord(m.control, m.alt, m.shift, &key))
}

/// Evaluates using Win32 physical cursor coordinates whether the pointer is inside the auto-hide
/// top bar reveal band, so hovering near the top edge over a child CEF HWND still registers.
#[cfg(windows)]
fn probe_top_bar_hover_win32(window: &Window, currently_revealed: bool) -> Option<bool> {
    let Some(arona_engine::ParentWindowHandle::Win32(raw_hwnd)) = hwnd_from_window(window) else {
        return None;
    };
    if raw_hwnd == 0 {
        return None;
    }
    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
    let scale = window.scale_factor().max(0.5);
    unsafe {
        let mut screen_pt = POINT::default();
        if GetCursorPos(&mut screen_pt).is_err() {
            return None;
        }
        let mut client_rect = RECT::default();
        if GetClientRect(hwnd, &mut client_rect).is_err() {
            return None;
        }
        let mut client_pt = screen_pt;
        if !ScreenToClient(hwnd, &mut client_pt).as_bool() {
            return None;
        }
        let under_root = GetAncestor(WindowFromPoint(screen_pt), GA_ROOT);
        let fg = GetForegroundWindow();
        if under_root != hwnd && fg != hwnd {
            return Some(false);
        }
        let lbutton_down = (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0;
        if !currently_revealed && lbutton_down {
            return Some(false);
        }
        if client_pt.x < 0
            || client_pt.x >= client_rect.right
            || client_pt.y < 0
            || client_pt.y >= client_rect.bottom
        {
            return Some(false);
        }
        let logical_y = client_pt.y as f32 / scale;
        let reveal_zone = if currently_revealed {
            TOP_CHROME_HEIGHT + 16.0
        } else {
            14.0
        };
        Some(logical_y <= reveal_zone)
    }
}

#[cfg(not(windows))]
fn probe_top_bar_hover_win32(_window: &Window, _currently_revealed: bool) -> Option<bool> {
    None
}

impl Render for BrowserWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Focus Find input or New Tab search input if newly opened
        let (focus_find, focus_new_tab) = self.controller.update(cx, |c, _| {
            let pf = c.find_focus_pending;
            let pnt = c.new_tab_focus_pending;
            c.find_focus_pending = false;
            c.new_tab_focus_pending = false;
            (pf, pnt)
        });
        let rename_text = self.controller.update(cx, |c, _| {
            std::mem::take(&mut c.rename_focus_pending).then(|| c.sidebar_rename_initial_text())
        });
        if let Some(text) = rename_text {
            // Clicking the sidebar leaves Windows keyboard focus on the web page, so typing
            // would go there. Take it back before focusing the rename field.
            #[cfg(windows)]
            if let Some(arona_engine::ParentWindowHandle::Win32(raw)) = hwnd_from_window(window) {
                // SAFETY: plain Win32 call on this window's own handle.
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(
                        windows::Win32::Foundation::HWND(raw as *mut std::ffi::c_void),
                    ));
                }
            }
            self.rename_input.update(cx, |tf, cx| {
                tf.set_text(text, window, cx);
                tf.select_all_text(window, cx);
                tf.focus(window, cx);
            });
        }
        if window.is_window_active()
            && let Some(want) = self.controller.update(cx, |c, _| c.fullscreen_request.take())
        {
            if window.is_fullscreen() != want {
                window.toggle_fullscreen();
            }
            self.fullscreen = want;
            self.controller.update(cx, |c, _| c.fullscreen = want);
        }
        if focus_find {
            self.find_input.update(cx, |tf, cx| {
                tf.select_all_text(window, cx);
                tf.focus(window, cx);
            });
        } else if focus_new_tab {
            self.new_tab_input.update(cx, |tf, cx| {
                tf.set_text("", window, cx);
                tf.focus(window, cx);
            });
        }

        self.update_spring_targets(cx);
        self.ensure_motion_loop(window, cx);
        self.ensure_auto_hide_top_bar_monitor(window, cx);

        let sb_w = self.sidebar_width_spring.value();
        let dr_w = self.drawer_width_spring.value();
        let find_h = self.find_bar_height_spring.value();
        let top_bar_h = self.top_bar_height_spring.value();
        let frame_bg = self.frame_bg_spring.value();
        let sidebar_bg = self.sidebar_bg_spring.value();
        let accent = self.accent_spring.value();
        let toast_alpha = self.toast_spring.value();

        sync_webview_bounds(self, sb_w, dr_w, find_h, top_bar_h, window, cx);

        let (setup_active, retard_mode) = {
            let c = self.controller.read(cx);
            (c.setup_tab.is_some(), c.data.retard_mode)
        };
        if setup_active {
            // The setup page's web view covers the viewport; draw no browser chrome under it.
            return div()
                .id("browser-root")
                .size_full()
                .bg(gpui::black())
                .into_any_element();
        }

        let theme = self
            .controller
            .read(cx)
            .data
            .active_space()
            .map(|s| s.theme.clone())
            .unwrap_or_else(|| arona_core::SpaceTheme::presets()[0].clone());

        self.find_input.update(cx, |tf, cx| {
            tf.set_colors(
                theme.frame_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
                cx,
            );
        });
        self.new_tab_input.update(cx, |tf, cx| {
            tf.set_colors(
                theme.surface_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
                cx,
            );
        });
        self.color_hex_input.update(cx, |tf, cx| {
            tf.set_colors(
                theme.frame_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
                cx,
            );
        });

        let sidebar_el = render_sidebar(
            self,
            sb_w,
            toast_alpha,
            sidebar_bg,
            accent,
            window.is_maximized(),
            cx,
        );
        let top_bar_el = render_top_bar(self, top_bar_h, frame_bg, accent, window, cx);
        let content_el = render_content_body(self, find_h, frame_bg, accent, window, cx);
        let drawer_el = render_drawer(self, dr_w, window, cx);

        let collapsed_toast = if sb_w <= 2.0 && toast_alpha > 0.02 {
            let toast_a = toast_alpha.clamp(0.0, 1.0);
            let msg_opt = self.controller.read(cx).toast.as_ref().map(|(m, _)| m.clone());
            msg_opt.map(|msg| {
                orbit_glass(
                    div()
                        .absolute()
                        .left(px(14.))
                        .bottom(px(14.))
                        .max_w(px(320.))
                        .h(px(30.))
                        .px(px(12.))
                        .rounded(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(6.)),
                )
                .bg(hex_rgba(theme.surface_bg, 0.95 * toast_a))
                .border_color(hex_rgba(theme.accent, 0.55 * toast_a))
                .opacity(toast_a)
                .child(
                    div()
                        .w(px(5.))
                        .h(px(5.))
                        .rounded_full()
                        .flex_none()
                        .bg(to_gpui_rgba(accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(hex_rgba(theme.text_primary, 0.96))
                        .truncate()
                        .child(gpui::SharedString::from(msg)),
                )
            })
        } else {
            None
        };

        div()
            .id("browser-root")
            .when(retard_mode, |d| d.font_family("Comic Sans MS"))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                // The release can be missed (let go over the web page or outside the window):
                // a move without the button held ends the resize.
                if this.dragging_sidebar && ev.pressed_button != Some(MouseButton::Left) {
                    this.dragging_sidebar = false;
                    this.controller.update(cx, |c, cx| c.mark_dirty(cx));
                }
                if this.dragging_sidebar {
                    let dx = f32::from(ev.position.x) - this.drag_start_x;
                    let next = (this.drag_start_width + dx).clamp(180.0, 380.0);
                    this.sidebar_width_spring.snap(next);
                    this.controller.update(cx, |c, _| {
                        c.data.sidebar_width = next;
                        c.dirty = true;
                    });
                    sync_webview_bounds(
                        this,
                        next,
                        this.drawer_width_spring.value(),
                        this.find_bar_height_spring.value(),
                        this.top_bar_height_spring.value(),
                        window,
                        cx,
                    );
                    cx.notify();
                } else if let Some(div_idx) = this.dragging_split_divider {
                    let vp_w = f32::from(window.viewport_size().width);
                    let sb = this.sidebar_width_spring.value();
                    let effective_sb = if sb <= 2.0 { 0.0 } else { sb };
                    let dr = this.drawer_width_spring.value();
                    let effective_dr = if dr <= 2.0 { 0.0 } else { dr };
                    let content_w = (vp_w
                        - effective_sb
                        - effective_dr
                        - left_bezel_pad(effective_sb)
                        - BEZEL_PAD)
                        .max(200.0);
                    let cur_x = f32::from(ev.position.x);
                    let dx_ratio = (cur_x - this.split_drag_start_x) / content_w;
                    this.split_drag_start_x = cur_x;
                    this.controller.update(cx, |c, _| {
                        if let Some(sp) = c.data.active_space_mut().and_then(|s| s.split.as_mut()) {
                            sp.adjust_divider(div_idx, dx_ratio);
                            c.dirty = true;
                        }
                    });
                    sync_webview_bounds(
                        this,
                        this.sidebar_width_spring.value(),
                        this.drawer_width_spring.value(),
                        this.find_bar_height_spring.value(),
                        this.top_bar_height_spring.value(),
                        window,
                        cx,
                    );
                    cx.notify();
                } else {
                    let (hide_top_bar, sidebar_collapsed, sidebar_width, popup_open) = {
                        let ctrl = this.controller.read(cx);
                        let data = &ctrl.data;
                        (
                            data.hide_top_bar,
                            data.sidebar_collapsed,
                            data.sidebar_width,
                            ctrl.site_info_window.is_some()
                                || ctrl.context_menu_window.is_some()
                                || ctrl.extension_cluster_window.is_some()
                                || ctrl.command_bar_window.is_some(),
                        )
                    };
                    let mut hover_changed = false;
                    if hide_top_bar {
                        if !popup_open {
                            let y = f32::from(ev.position.y);
                            let reveal_zone = if this.top_bar_hover_reveal {
                                TOP_CHROME_HEIGHT + 16.0
                            } else {
                                14.0
                            };
                            let next_reveal = y <= reveal_zone;
                            if next_reveal != this.top_bar_hover_reveal {
                                this.top_bar_hover_reveal = next_reveal;
                                hover_changed = true;
                            }
                        }
                    } else if this.top_bar_hover_reveal {
                        this.top_bar_hover_reveal = false;
                        hover_changed = true;
                    }

                    if sidebar_collapsed {
                        let x = f32::from(ev.position.x);
                        if !this.sidebar_hover_reveal && x <= 12.0 {
                            this.sidebar_hover_reveal = true;
                            hover_changed = true;
                        } else if this.sidebar_hover_reveal && x > sidebar_width + 24.0 {
                            this.sidebar_hover_reveal = false;
                            hover_changed = true;
                        }
                    } else if this.sidebar_hover_reveal {
                        this.sidebar_hover_reveal = false;
                        hover_changed = true;
                    }

                    if hover_changed {
                        this.update_spring_targets(cx);
                        this.ensure_motion_loop(window, cx);
                        cx.notify();
                    }
                }
            }))
            .on_drop::<DraggedTab>(cx.listener(|this, _: &DraggedTab, _, cx| {
                this.clear_tab_drag(cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    let was_dragging = this.dragging_sidebar || this.dragging_split_divider.is_some();
                    this.dragging_sidebar = false;
                    this.dragging_split_divider = None;
                    this.clear_tab_drag(cx);
                    if was_dragging {
                        this.controller.update(cx, |c, cx| c.mark_dirty(cx));
                    }
                }),
            )
            .relative()
            .flex()
            .size_full()
            .bg(to_gpui_rgba(frame_bg))
            .text_color(hex_rgba(theme.text_primary, 1.0))
            .child(orbit_space_backdrop(frame_bg, accent))
            .child(div().w(px(0.)).h(px(0.)).track_focus(&self.focus_handle))
            .child(sidebar_el)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .child(top_bar_el)
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .w_full()
                            .overflow_hidden()
                            .child(content_el)
                            .child(drawer_el),
                    ),
            )
            .children(collapsed_toast)
            .into_any_element()
    }
}

/// Ensures unused imports (`TabId`, `ColorRgba`) remain referenced cleanly if needed.
const _: Option<(TabId, ColorRgba)> = None;
