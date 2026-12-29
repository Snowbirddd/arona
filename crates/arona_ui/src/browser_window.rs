//! Main `BrowserWindow` root view driving GPUI spring motion, WebView2 bounds lockstep,
//! async WebEvent consumption, and global browser shortcuts.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use arona_core::appearance::{FrostIntensity, WindowBackdrop, active_theme, resolve};
use arona_core::{COLLAPSED_SIDEBAR_WIDTH, FolderId, SpaceId, TabId, ToolbarLayout};
use arona_engine::ShortcutKey;
use arona_motion::{ColorSpring, MotionClock, Spring, SpringPreset};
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

use crate::ActivePage;
use crate::color_picker::{ColorTarget, format_hex_color, parse_hex_color, rgb_to_hsv};
use crate::content_frame::{
    bezel_pad, fit_sidebar, live_page_w, mobile_bars, render_content_body, render_top_bar,
    safe_insets, sync_webview_bounds, top_chrome_h,
};
use crate::drawer::{DrawerInputs, render_drawer};
use crate::sidebar::{DraggedTab, Reveal, render_sidebar};
use crate::state::{BrowserController, hwnd_from_window};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{hex_rgba, orbit_glass, root_type, set_tokens, spx, to_gpui_rgba, tok, ts};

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
    /// `0.0` = SingleToolbar (address bar in sidebar), `1.0` = MultipleToolbars / CollapsedSidebar (address bar in top bar).
    pub toolbar_mode_spring: Spring,
    /// `1.0` = MultipleToolbars (lock & shield live inside the top address bar), `0.0` otherwise.
    pub multiple_mode_spring: Spring,
    pub toast_spring: Spring,
    pub zoom_badge_spring: Spring,
    pub tab_switch_spring: Spring,
    pub drag_split_spring: Spring,
    /// In-window Peek enter/close progress (0 = closed, 1 = open); drives every Peek layer + CEF bounds.
    pub inline_peek_spring: Spring,
    pub last_inline_peek: Option<(TabId, u64)>,
    pub cached_inline_peek_visual: Option<crate::inline_peek::ClosingPeekVisual>,
    pub closing_inline_peek: Option<crate::inline_peek::ClosingPeekVisual>,
    pub closing_inline_peek_expanding: bool,
    /// `inline_peek_spring` value when Peek began to expand: a card still opening grows from there.
    peek_expand_from: f32,
    pub last_active_tab_id: Option<TabId>,
    /// Whether Settings/Downloads was open on the previous layout pass, so leaving it animates the tab switch.
    pub last_was_internal_open: bool,
    /// Internal page shown on the previous layout pass (`None`: a web page), so opening one in the same tab eases in.
    last_page: Option<ActivePage>,
    /// The newest toast and its `toast_seq`, kept so it can fade out after `ctrl.toast` is `None`.
    pub last_toast: Option<(String, u64)>,
    /// True while transitioning out of `CollapsedSidebar` into `SingleToolbar` so Essentials don't dip.
    pub transitioning_from_rail: bool,
    last_toolbar_layout: Option<ToolbarLayout>,
    pub frame_bg_spring: ColorSpring,
    pub sidebar_bg_spring: ColorSpring,
    pub accent_spring: ColorSpring,
    anim_scheduled: bool,
    pub dragging_sidebar: bool,
    /// Width the sidebar has when open, fitted to the window (see `fit_sidebar`).
    pub sidebar_open_w: f32,
    pub drag_start_x: f32,
    pub drag_start_width: f32,
    pub dragging_split_divider: Option<usize>,
    pub split_drag_start_x: f32,
    pub find_input: Entity<TextField>,
    pub color_picker_target: ColorTarget,
    pub color_picker_hsv: (f32, f32, f32),
    pub color_hex_input: Entity<TextField>,
    pub drawer_inputs: Option<DrawerInputs>,
    pub pages_view: Entity<arona_pages::PagesView>,
    /// Shared inline rename field for sidebar folders / tabs.
    pub rename_input: Entity<TextField>,
    /// Inline sidebar tab filter field (`Ctrl+Shift+A`).
    pub sidebar_filter_input: Entity<TextField>,
    /// Whether this window is currently fullscreen (sidebar + top bar hidden).
    pub fullscreen: bool,
    pub last_drawer_host: Option<String>,
    pub last_drawer_space: Option<SpaceId>,
    pub hovered_tab: Option<TabId>,
    pub hovered_folder: Option<FolderId>,
    pub hovered_pinned_hdr: bool,
    /// Tracked in Zendia style only.
    pub sidebar_hovered: bool,
    pub media_trigger_hovered: bool,
    pub media_panel_hovered: bool,
    pub downloads_trigger_hovered: bool,
    pub downloads_flyout_hovered: bool,
    pub downloads_flyout_pinned: bool,
    pub usage_trigger_hovered: bool,
    pub usage_flyout_hovered: bool,
    pub usage_flyout_pinned: bool,
    pub vpn_trigger_hovered: bool,
    pub vpn_flyout_hovered: bool,
    pub vpn_flyout_pinned: bool,
    pub vpn_input: Entity<TextField>,
    pub usage: crate::system_usage::SystemUsage,
    /// True while the 1s sampling loop runs (only while the usage flyout is open).
    pub usage_sampling: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub top_bar_hover_reveal: bool,
    /// `sidebar_reveal.is_shown()`, mirrored for readers that only need the flag.
    pub sidebar_hover_reveal: bool,
    /// Android, or the last input was a touch: hover-only controls show and hit boxes grow.
    pub touch_ui: bool,
    /// Viewport is phone-width (`content_frame::is_compact`), as of the last layout pass.
    pub compact_ui: bool,
    /// Last value sent to Android's back callback, so the JNI call only runs on change.
    back_enabled_sent: Option<bool>,
    sidebar_reveal: Reveal,
    auto_hide_monitor_active: bool,
    pub dragging_tab_id: Option<TabId>,
    pub drag_over_space_id: Option<SpaceId>,
    pub drag_over_split_zone: bool,
    pub(crate) last_media_snapshot: Option<crate::sidebar::MediaSnapshot>,
    pub(crate) media_settled: Rc<Cell<bool>>,
    pub(crate) settled_folders: Rc<RefCell<HashSet<FolderId>>>,
    /// Debounce timestamp for Space switcher scroll-wheel cycling.
    pub last_space_scroll: Option<std::time::Instant>,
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
    /// Last applied `(WindowBackdrop, FrostIntensity, dark_mode, frame_rgb)` synced to Win32 DWM.
    applied_backdrop: Option<(WindowBackdrop, FrostIntensity, bool, u32)>,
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
        arona_state::register_browser_window_opener(|ctrl, options, cx| {
            let _ = cx.open_window(options, move |window, cx| {
                cx.new(|cx| BrowserWindow::new(ctrl.clone(), window, cx))
            });
        });
        let main_hwnd = hwnd_from_window(window);
        let initial_app_icon = controller.read(cx).data.effective_app_icon();
        crate::popup_frame::apply_window_icon_preset(main_hwnd, initial_app_icon);
        if controller.read(cx).data.always_on_top {
            arona_ui_kit::win_util::set_window_always_on_top(window, true);
        }
        let main_handle = window.window_handle();
        let window_id = main_handle.window_id();
        let main_display = window.display(cx);
        let main_display_id = main_display.as_ref().map(|d| d.id());
        let main_display_bounds = main_display.map(|d| d.bounds());
        let main_bounds = window.bounds();

        // `raw` seeds the colour editor (stored colours); everything drawn uses the resolved `theme`.
        let (start_background_loops, sidebar_w, sidebar_collapsed, auto_hide, toolbar_layout, raw, theme) = {
            let ctrl = controller.read(cx);
            let raw = ctrl.data.active_space().map_or_else(|| arona_core::SpaceTheme::presets()[0].clone(), |s| s.theme.clone());
            set_tokens(resolve(&ctrl.data, ctrl.data.active_space_id));
            let layout = ctrl.data.effective_toolbar_layout();
            (
                ctrl.main_window_handle.is_none(),
                tok(|t| t.sidebar_w),
                ctrl.data.sidebar_collapsed,
                ctrl.data.top_bar_auto_hides(),
                layout,
                raw,
                active_theme(&ctrl.data),
            )
        };

        let init_sidebar = if sidebar_collapsed {
            0.0
        } else if toolbar_layout == ToolbarLayout::CollapsedSidebar {
            COLLAPSED_SIDEBAR_WIDTH
        } else {
            sidebar_w
        };
        let init_top_bar = if auto_hide { 0.0 } else { top_chrome_h() };
        let init_toolbar_mode = if toolbar_layout == ToolbarLayout::SingleToolbar { 0.0 } else { 1.0 };
        let init_multiple_mode = if toolbar_layout == ToolbarLayout::MultipleToolbars {
            1.0
        } else {
            0.0
        };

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

        let pages_view = cx.new(|cx| arona_pages::PagesView::new(controller.clone(), window, cx));

        let color_hex_input = cx.new(|cx| {
            let mut tf = TextField::new("#000000", false, window, cx).with_colors(
                theme.frame_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
            );
            tf.set_text(format_hex_color(raw.sidebar_bg), window, cx);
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
                    // Only throttle when minimized so unfocusing or popups don't put CEF into EcoQoS mid-load.
                    ctrl.engine
                        .set_background_power_mode(minimized && ctrl.pip.is_none());
                });
            }
            if !minimized {
                sync_webview_bounds(this, window, cx);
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
                } else {
                    ctrl.hover_link_url = None;
                }
                let min = this_hwnd.is_some_and(|h| ctrl.engine.is_parent_minimized(h));
                if let Some(h) = this_hwnd {
                    ctrl.sync_window_visibility(h, min);
                } else {
                    ctrl.engine.set_window_hidden(min);
                }
                ctrl.engine
                    .set_background_power_mode(min && ctrl.pip.is_none());
                min
            });
            if !active {
                arona_ui_kit::win_util::sync_hover_link_pill(window, None, 0, 0, 0, 0.0);
            } else if this.controller.read(cx).engine.screen_reader_came_late() {
                this.controller.update(cx, |ctrl, cx| {
                    ctrl.show_toast("Restart Arona so your screen reader can read whole pages", cx);
                });
            }
            this.window_minimized = minimized;
            if active && !minimized {
                sync_webview_bounds(this, window, cx);
            } else if !active {
                this.clear_tab_drag(cx);
            }
        });

        if start_background_loops {
            controller.update(cx, |ctrl, cx| ctrl.start_background_asset_prewarm(cx));
            controller.update(cx, |ctrl, cx| ctrl.start_game_mode_monitor(cx));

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

            controller.update(cx, |c, cx| {
                c.check_filter_lists_on_startup(cx);
                c.apply_global_hotkey(cx);
            });

            // 2. Low-frequency periodic idle tab hibernation (15m) & dirty save (every 60s)
            let ctrl_timer = controller.downgrade();
            cx.spawn(async move |_this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(60)).await;
                    let res = ctrl_timer.update(cx, |ctrl, _cx| {
                        let now = Utc::now();
                        ctrl.auto_check_for_updates_once(_cx);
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
            TextField::new("Name", false, window, cx)
                .compact()
                .with_colors(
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

        let vpn_input = cx.new(|cx| {
            TextField::new("Mullvad account number", false, window, cx).compact().with_colors(
                theme.surface_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
            )
        });

        let sidebar_filter_input = cx.new(|cx| {
            TextField::new("Filter tabs...", false, window, cx).with_colors(
                theme.surface_bg,
                theme.border,
                theme.accent,
                theme.text_primary,
                theme.text_muted,
            )
        });
        let sub_sidebar_filter = cx.subscribe_in(
            &sidebar_filter_input,
            window,
            |this, input, ev, window, cx| match ev {
                TextFieldEvent::Changed(_) => {
                    cx.notify();
                }
                TextFieldEvent::Submit(text) => {
                    let query = text.trim().to_ascii_lowercase();
                    let target = {
                        let ctrl = this.controller.read(cx);
                        crate::sidebar::tabs::first_matching_tab(&ctrl.data, &query)
                    };
                    input.update(cx, |tf, cx| tf.set_text(String::new(), window, cx));
                    this.controller.update(cx, |c, cx| {
                        c.close_sidebar_filter(cx);
                        if let Some(tid) = target {
                            c.activate_tab(tid, cx);
                        }
                    });
                }
                TextFieldEvent::Cancel => {
                    input.update(cx, |tf, cx| tf.set_text(String::new(), window, cx));
                    this.controller
                        .update(cx, |c, cx| c.close_sidebar_filter(cx));
                }
                _ => {}
            },
        );

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let subscriptions = vec![
            sub_rename,
            sub_rename_blur,
            sub_sidebar_filter,
            sub_find,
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
            toolbar_mode_spring: Spring::new(init_toolbar_mode, SpringPreset::Sidebar),
            multiple_mode_spring: Spring::new(init_multiple_mode, SpringPreset::Sidebar),
            toast_spring: Spring::new(0.0, SpringPreset::Toast),
            zoom_badge_spring: Spring::new(0.0, SpringPreset::Toast),
            tab_switch_spring: Spring::new(1.0, SpringPreset::Toast),
            drag_split_spring: Spring::new(0.0, SpringPreset::Snappy),
            inline_peek_spring: Spring::new(0.0, SpringPreset::Poured),
            last_inline_peek: None,
            cached_inline_peek_visual: None,
            closing_inline_peek: None,
            closing_inline_peek_expanding: false,
            peek_expand_from: 1.0,
            last_active_tab_id: None,
            last_was_internal_open: false,
            last_page: None,
            last_toast: None,
            transitioning_from_rail: false,
            last_toolbar_layout: None,
            frame_bg_spring: ColorSpring::from_hex(theme.frame_bg, SpringPreset::SpaceSwipe),
            sidebar_bg_spring: ColorSpring::from_hex(theme.sidebar_bg, SpringPreset::SpaceSwipe),
            accent_spring: ColorSpring::from_hex(theme.accent, SpringPreset::SpaceSwipe),
            anim_scheduled: false,
            dragging_sidebar: false,
            sidebar_open_w: sidebar_w,
            drag_start_x: 0.0,
            drag_start_width: sidebar_w,
            dragging_split_divider: None,
            split_drag_start_x: 0.0,
            find_input,
            color_picker_target: ColorTarget::Sidebar,
            color_picker_hsv: rgb_to_hsv(raw.sidebar_bg),
            color_hex_input,
            drawer_inputs: None,
            pages_view,
            rename_input,
            sidebar_filter_input,
            fullscreen: false,
            last_drawer_host: None,
            last_drawer_space: None,
            hovered_tab: None,
            hovered_folder: None,
            hovered_pinned_hdr: false,
            sidebar_hovered: false,
            media_trigger_hovered: false,
            media_panel_hovered: false,
            downloads_trigger_hovered: false,
            downloads_flyout_hovered: false,
            downloads_flyout_pinned: false,
            usage_trigger_hovered: false,
            usage_flyout_hovered: false,
            usage_flyout_pinned: false,
            vpn_trigger_hovered: false,
            vpn_flyout_hovered: false,
            vpn_flyout_pinned: false,
            vpn_input,
            usage: Default::default(),
            usage_sampling: Default::default(),
            top_bar_hover_reveal: false,
            sidebar_hover_reveal: false,
            touch_ui: cfg!(target_os = "android"),
            compact_ui: false,
            back_enabled_sent: None,
            sidebar_reveal: Reveal::Hidden,
            auto_hide_monitor_active: false,
            dragging_tab_id: None,
            drag_over_space_id: None,
            drag_over_split_zone: false,
            last_media_snapshot: None,
            media_settled: Rc::new(Cell::new(false)),
            settled_folders: Rc::new(RefCell::new(HashSet::new())),
            last_space_scroll: None,
            last_space_id: None,
            space_switch_seq: 0,
            space_switch_dir: 1,
            window_minimized: false,
            selected_tabs: HashSet::new(),
            select_anchor: None,
            tabs_scroll: ScrollHandle::new(),
            last_scrolled_tab: None,
            row_actions_hovered: None,
            applied_backdrop: None,
            _subscriptions: subscriptions,
        }
    }

    /// Lazily initializes and returns the Inspector Drawer text inputs.
    pub fn ensure_drawer_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut DrawerInputs {
        self.drawer_inputs
            .get_or_insert_with(|| DrawerInputs::new(window, cx))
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

    /// Publishes the resolved appearance tokens and points every spring at its target.
    fn update_spring_targets(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (
            sidebar_collapsed,
            collapsed_hover_expand,
            toolbar_layout,
            drawer_target,
            find_target,
            toast_target,
            zoom_target,
            drag_split_target,
            active_tid,
            internal_open,
            animate_tab_switch,
            page,
        ) = {
            let ctrl = self.controller.read(cx);
            set_tokens(resolve(&ctrl.data, ctrl.data.active_space_id));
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
                FIND_BAR_HEIGHT * ts()
            } else {
                0.0
            };
            let layout = ctrl.data.effective_toolbar_layout();
            if self.last_toolbar_layout != Some(layout) {
                if self.last_toolbar_layout == Some(ToolbarLayout::CollapsedSidebar)
                    && layout == ToolbarLayout::SingleToolbar
                {
                    self.transitioning_from_rail = true;
                } else if layout != ToolbarLayout::SingleToolbar {
                    self.transitioning_from_rail = false;
                }
                self.last_toolbar_layout = Some(layout);
            }
            let auto_hide = ctrl.data.top_bar_auto_hides();
            if !auto_hide {
                self.top_bar_hover_reveal = false;
            }
            let tb = if self.fullscreen || (auto_hide && !self.top_bar_hover_reveal) {
                0.0
            } else {
                top_chrome_h()
            };
            self.top_bar_height_spring.set_target(tb);
            self.toolbar_mode_spring
                .set_target(if layout == ToolbarLayout::SingleToolbar { 0.0 } else { 1.0 });
            self.multiple_mode_spring
                .set_target(if layout == ToolbarLayout::MultipleToolbars {
                    1.0
                } else {
                    0.0
                });
            let page = if ctrl.settings_page_open {
                Some(ActivePage::Settings)
            } else if ctrl.downloads_page_open {
                Some(ActivePage::Downloads)
            } else if active_tab.is_some_and(|t| arona_core::url_util::is_history_url(&t.url)) {
                Some(ActivePage::History)
            } else if active_is_easels {
                Some(ActivePage::Easels)
            } else {
                (!active_is_web).then_some(ActivePage::NewTab)
            };
            let toast_on = ctrl.toast.is_some();
            if let Some((msg, _)) = &ctrl.toast {
                self.last_toast = Some((msg.clone(), ctrl.toast_seq));
            }
            let zoomed = ctrl.data.active_tab().is_some_and(|t| (t.zoom - 1.0).abs() > 0.004);
            let zoom_on = (ctrl.zoom_badge_visible || zoomed) && !internal_open && active_is_web;
            let drag_split = if self.dragging_tab_id.is_some() && !internal_open {
                140.0
            } else {
                0.0
            };
            (
                ctrl.data.sidebar_collapsed,
                ctrl.data.collapsed_sidebar_hover_expand,
                layout,
                dr,
                fb,
                if toast_on { 1.0 } else { 0.0 },
                if zoom_on { 1.0 } else { 0.0 },
                drag_split,
                ctrl.data.active_tab_id(),
                internal_open,
                internal_open || !active_is_web,
                page,
            )
        };
        // Leaving Settings/Downloads for a web tab also needs the transition.
        let animate_tab_switch = animate_tab_switch || self.last_was_internal_open;

        let rail_hover_expand =
            !sidebar_collapsed && toolbar_layout == ToolbarLayout::CollapsedSidebar && collapsed_hover_expand;
        if !(sidebar_collapsed || rail_hover_expand) {
            self.step_sidebar_reveal(None, Reveal::EDGE, true, 0.0, false);
        }
        let vp_w = f32::from(window.viewport_size().width);
        let full_sidebar_w = fit_sidebar(vp_w, bezel_pad(), tok(|t| t.sidebar_w), drawer_target);
        // CollapsedSidebar targets the 52px icon rail directly (never clamped up to SIDEBAR_MIN)
        // unless hover-expanded from a fully collapsed state.
        // Phones never squeeze the page: the sidebar and drawer slide over it instead (overlays.rs).
        let compact = crate::content_frame::is_compact(window);
        self.compact_ui = compact;
        self.touch_ui = cfg!(target_os = "android") || window.last_input_was_touch();
        self.sidebar_open_w = if compact {
            300f32.min(vp_w * 0.82)
        } else if toolbar_layout == ToolbarLayout::CollapsedSidebar && !self.sidebar_hover_reveal {
            COLLAPSED_SIDEBAR_WIDTH
        } else {
            full_sidebar_w
        };
        let sidebar_effectively_open = !sidebar_collapsed || self.sidebar_hover_reveal;
        let drawer_target = if compact { 0.0 } else { drawer_target };
        let sidebar_target = if sidebar_effectively_open && !self.fullscreen && !compact {
            self.sidebar_open_w
        } else {
            0.0
        };

        if self.last_active_tab_id != active_tid || (page.is_some() && self.last_page != page) {
            if self.last_active_tab_id.is_some() {
                if animate_tab_switch {
                    self.tab_switch_spring.snap(0.0);
                    self.tab_switch_spring.set_target(1.0);
                } else {
                    self.tab_switch_spring.snap(1.0);
                }
            }
            self.last_active_tab_id = active_tid;
        }
        self.last_was_internal_open = internal_open;
        self.last_page = page;

        if !self.dragging_sidebar {
            self.sidebar_width_spring.set_target(sidebar_target);
        }
        self.drawer_width_spring.set_target(drawer_target);
        self.find_bar_height_spring.set_target(find_target);
        self.toast_spring.set_target(toast_target);
        self.zoom_badge_spring.set_target(zoom_target);
        self.drag_split_spring.set_target(drag_split_target);
        self.update_inline_peek_spring(cx);
        let (frame, sidebar, accent) = tok(|t| (t.frame, t.sidebar, t.accent));
        self.frame_bg_spring.set_target_hex(frame);
        self.sidebar_bg_spring.set_target_hex(sidebar);
        self.accent_spring.set_target_hex(accent);
        if self.toolbar_mode_spring.is_settled() && self.toolbar_mode_spring.value() <= 0.01 {
            self.transitioning_from_rail = false;
        }
        if tok(|t| t.reduced_motion) {
            self.snap_all_springs();
        }
    }

    fn snap_all_springs(&mut self) {
        self.sidebar_width_spring.snap_to_target();
        self.drawer_width_spring.snap_to_target();
        self.find_bar_height_spring.snap_to_target();
        self.top_bar_height_spring.snap_to_target();
        self.toolbar_mode_spring.snap_to_target();
        self.multiple_mode_spring.snap_to_target();
        self.toast_spring.snap_to_target();
        self.zoom_badge_spring.snap_to_target();
        self.tab_switch_spring.snap_to_target();
        self.drag_split_spring.snap_to_target();
        self.inline_peek_spring.snap_to_target();
        self.frame_bg_spring.snap_to_target();
        self.sidebar_bg_spring.snap_to_target();
        self.accent_spring.snap_to_target();
        self.transitioning_from_rail = false;
    }

    /// The tab a Peek is growing into, and the spring value it started from.
    pub(crate) fn expanding_peek(&self) -> Option<(TabId, f32)> {
        let closing = self.closing_inline_peek.as_ref().filter(|_| self.closing_inline_peek_expanding)?;
        Some((closing.tab_id, self.peek_expand_from))
    }

    /// Points `inline_peek_spring` at open/closed/expand and keeps the closing-fade snapshot in sync.
    fn update_inline_peek_spring(&mut self, cx: &mut Context<Self>) {
        let reduced = tok(|t| t.reduced_motion);
        let (has_peek, visual, tab_seq, expanded) = {
            let ctrl = self.controller.read(cx);
            if let Some(peek) = ctrl.inline_peek.as_ref() {
                let visual = ctrl
                    .peek_sessions
                    .get(&peek.tab_id)
                    .map(|s| crate::inline_peek::ClosingPeekVisual::new(peek, s));
                (true, visual, Some((peek.tab_id, peek.seq)), false)
            } else {
                let expanded = self
                    .last_inline_peek
                    .is_some_and(|(prev_tid, _)| ctrl.data.tabs.contains_key(&prev_tid));
                (false, None, None, expanded)
            }
        };

        if has_peek {
            if let Some(prev) = self.closing_inline_peek.take()
                && let Some(img) = prev.backdrop
            {
                img.remove_asset(cx);
            }
            self.closing_inline_peek_expanding = false;
            let (tab_id, seq) = tab_seq.unwrap();
            self.cached_inline_peek_visual = visual.or_else(|| self.cached_inline_peek_visual.take());
            if self.last_inline_peek.map(|(_, s)| s) != Some(seq) {
                self.last_inline_peek = Some((tab_id, seq));
                self.inline_peek_spring = Spring::new(if reduced { 1.0 } else { 0.0 }, SpringPreset::Poured);
            }
            self.inline_peek_spring.set_target(1.0);
        } else {
            if self.last_inline_peek.take().is_some() {
                if !reduced {
                    self.closing_inline_peek = self.cached_inline_peek_visual.take();
                    self.closing_inline_peek_expanding = expanded;
                    if expanded {
                        // Slows down into its place; the opening spring overshoots, so it would stop hard.
                        self.peek_expand_from = self.inline_peek_spring.value();
                        self.inline_peek_spring = Spring::new(1.0, SpringPreset::Snappy);
                    }
                    self.inline_peek_spring
                        .set_target(if expanded { 2.0 } else { 0.0 });
                } else {
                    if let Some(img) = self.cached_inline_peek_visual.take().and_then(|v| v.backdrop) {
                        img.remove_asset(cx);
                    }
                    if let Some(img) = self.closing_inline_peek.take().and_then(|v| v.backdrop) {
                        img.remove_asset(cx);
                    }
                    self.closing_inline_peek_expanding = false;
                    self.inline_peek_spring.snap(0.0);
                }
            }
            let done = self.inline_peek_spring.is_settled()
                || (!self.closing_inline_peek_expanding && self.inline_peek_spring.value() <= 0.01);
            if self.closing_inline_peek.is_some() && done {
                if let Some(img) = self.closing_inline_peek.take().and_then(|v| v.backdrop) {
                    img.remove_asset(cx);
                }
                self.closing_inline_peek_expanding = false;
                self.inline_peek_spring = Spring::new(0.0, SpringPreset::Poured);
            }
        }
    }

    fn any_spring_active(&self) -> bool {
        !self.inline_peek_spring.is_settled()
            || !self.sidebar_width_spring.is_settled()
            || !self.drawer_width_spring.is_settled()
            || !self.find_bar_height_spring.is_settled()
            || !self.top_bar_height_spring.is_settled()
            || !self.toolbar_mode_spring.is_settled()
            || !self.multiple_mode_spring.is_settled()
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
            // Snap all active springs (including color springs) immediately when minimized so
            // GPUI skips D3D11 redraws.
            self.snap_all_springs();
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
        if self.clock.is_idle() {
            let smooth = self
                .controller
                .read(cx)
                .data
                .appearance
                .smooth_animations
                .unwrap_or(true);
            let hz = if smooth {
                crate::theme_util::window_refresh_hz(window, cx)
            } else {
                60.0
            };
            self.clock.set_refresh_hz(hz);
        }
        self.anim_scheduled = true;
        let weak = cx.weak_entity();
        window.on_next_frame(move |_window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.anim_scheduled = false;
                let dt = this.clock.tick();
                let (dur_scale, reduced) = tok(|t| (t.duration_scale, t.reduced_motion));
                let mut active = false;
                active |= this.sidebar_width_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.drawer_width_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.find_bar_height_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.top_bar_height_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.toolbar_mode_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.multiple_mode_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.toast_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.zoom_badge_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.tab_switch_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.drag_split_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.inline_peek_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.frame_bg_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.sidebar_bg_spring.step_scaled(dt, dur_scale, reduced);
                active |= this.accent_spring.step_scaled(dt, dur_scale, reduced);

                if !active {
                    this.clock.reset();
                }
                cx.notify();
            });
        });
    }

    /// Advances the collapsed-sidebar hover-reveal (closed when inactive); true when it opened or closed.
    fn step_sidebar_reveal(
        &mut self,
        pos: Option<(f32, f32)>,
        trigger_edge: f32,
        allow_slam: bool,
        width: f32,
        active: bool,
    ) -> bool {
        self.sidebar_reveal = match active {
            true => self.sidebar_reveal.step_zone(pos, std::time::Instant::now(), trigger_edge, allow_slam, width),
            false => Reveal::Hidden,
        };
        let shown = self.sidebar_reveal.is_shown();
        std::mem::replace(&mut self.sidebar_hover_reveal, shown) != shown
    }

    /// Polled while the top bar auto-hides or the sidebar is collapsed/rail-hover-expand:
    /// the CEF child HWND swallows GPUI mouse moves, so both reveal zones also follow the Win32 cursor.
    /// Returns `None` when the monitor should stop, or `Some(next_interval)` to keep polling.
    fn sync_auto_hide_top_bar_cursor(
        &mut self,
        last_cursor: &mut Option<(f32, f32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Duration> {
        let (hide_top_bar, collapsed, rail_hover_expand, full_sidebar_w, popups) = {
            let ctrl = self.controller.read(cx);
            let layout = ctrl.data.effective_toolbar_layout();
            let collapsed = ctrl.data.sidebar_collapsed;
            let rail_hover_expand = !collapsed
                && layout == ToolbarLayout::CollapsedSidebar
                && ctrl.data.collapsed_sidebar_hover_expand;
            let vp_w = f32::from(window.viewport_size().width);
            let drawer_w = if ctrl.active_drawer.is_some() { 320.0 } else { 0.0 };
            let full_w = fit_sidebar(vp_w, bezel_pad(), tok(|t| t.sidebar_w), drawer_w);
            (
                ctrl.data.top_bar_auto_hides(),
                collapsed,
                rail_hover_expand,
                full_w,
                [
                    ctrl.site_info_window.map(Into::into),
                    ctrl.context_menu_window,
                    ctrl.extension_cluster_window,
                    ctrl.command_bar_window,
                ],
            )
        };
        // Only windows that still exist hold the bar in place: a stale handle must not freeze it.
        let popup_open = popups.iter().any(Option::is_some) && {
            let open = cx.windows();
            popups.into_iter().flatten().any(|h| open.contains(&h))
        };
        let reveal_sidebar = collapsed || rail_hover_expand;
        let keep = !self.window_minimized && (hide_top_bar || reveal_sidebar);
        let window_active = window.is_window_active();
        // An open popup (e.g. a row's context menu) holds both in place.
        // Skip Win32 cursor syscalls when unfocused (GetForegroundWindow() != hwnd anyway).
        let probe = if keep && !popup_open && window_active {
            cursor_in_client_win32(window)
        } else {
            None
        };
        let raw_pos = probe.and_then(|(p, _)| p);
        let cursor_moved = raw_pos != *last_cursor;
        *last_cursor = raw_pos;
        let mut changed = false;
        if !keep || probe.is_some() || (!window_active && !popup_open) {
            let (pos, lbutton) = probe.unwrap_or((None, false));
            let top = self.top_bar_hover_reveal;
            let zone = if top { top_chrome_h() + 16.0 } else { 14.0 };
            let next_top = hide_top_bar && keep && pos.is_some_and(|(_, y)| (top || !lbutton) && y <= zone);
            changed |= std::mem::replace(&mut self.top_bar_hover_reveal, next_top) != next_top;
            let pos = pos.filter(|_| self.sidebar_hover_reveal || !lbutton);
            let trigger_edge = if rail_hover_expand { COLLAPSED_SIDEBAR_WIDTH } else { Reveal::EDGE };
            let allow_slam = collapsed;
            changed |= self.step_sidebar_reveal(pos, trigger_edge, allow_slam, full_sidebar_w, reveal_sidebar && keep);
        }
        if changed {
            self.update_spring_targets(window, cx);
            self.ensure_motion_loop(window, cx);
            cx.notify();
        }
        if !keep {
            return None;
        }
        let reveals_active =
            self.top_bar_hover_reveal || !matches!(self.sidebar_reveal, Reveal::Hidden);
        let interval_ms = if !window_active {
            500
        } else if !reveals_active && !cursor_moved {
            250
        } else {
            40
        };
        Some(Duration::from_millis(interval_ms))
    }

    fn ensure_auto_hide_top_bar_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let data = &self.controller.read(cx).data;
        let layout = data.effective_toolbar_layout();
        let hide_top_bar = data.top_bar_auto_hides();
        let rail_hover_expand = !data.sidebar_collapsed
            && layout == ToolbarLayout::CollapsedSidebar
            && data.collapsed_sidebar_hover_expand;
        if self.auto_hide_monitor_active
            || self.window_minimized
            || !(hide_top_bar || data.sidebar_collapsed || rail_hover_expand)
        {
            return;
        }
        let Some(win_handle) = window.window_handle().downcast::<BrowserWindow>() else {
            return;
        };
        self.auto_hide_monitor_active = true;
        cx.spawn(async move |_this, cx| {
            let mut interval = Duration::from_millis(40);
            let mut last_cursor = None;
            loop {
                cx.background_executor().timer(interval).await;
                let next = cx.update(|cx| {
                    win_handle
                        .update(cx, |bw, window, cx| {
                            let next = bw.sync_auto_hide_top_bar_cursor(&mut last_cursor, window, cx);
                            if next.is_none() {
                                bw.auto_hide_monitor_active = false;
                            }
                            next
                        })
                        .unwrap_or(None)
                });
                let Some(d) = next else {
                    break;
                };
                interval = d;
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

/// The cursor in window-logical px from Win32, so it is also seen over the child CEF HWND, plus
/// whether the left button is down. Position `None`: outside the client area, or over another
/// window while this one is not in the foreground. `None` when it cannot be read.
#[cfg(windows)]
fn cursor_in_client_win32(window: &Window) -> Option<(Option<(f32, f32)>, bool)> {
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
        // Hover reveals only act on the foreground window: a background one must stay still.
        let ours = under_root == hwnd && GetForegroundWindow() == hwnd;
        let lbutton_down = (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0;
        let inside = (0..client_rect.right).contains(&client_pt.x)
            && (0..client_rect.bottom).contains(&client_pt.y);
        let pos = (ours && inside).then(|| (client_pt.x as f32 / scale, client_pt.y as f32 / scale));
        Some((pos, lbutton_down))
    }
}

#[cfg(not(windows))]
fn cursor_in_client_win32(_window: &Window) -> Option<(Option<(f32, f32)>, bool)> {
    None
}

impl Render for BrowserWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Focus Find input, New Tab search input, or Sidebar tab filter if newly opened
        let (focus_find, focus_new_tab, focus_sidebar_filter, sidebar_filter_open) =
            self.controller.update(cx, |c, _| {
                let pf = c.find_focus_pending;
                let pnt = c.new_tab_focus_pending;
                let psf = c.sidebar_filter_focus_pending;
                c.find_focus_pending = false;
                c.new_tab_focus_pending = false;
                c.sidebar_filter_focus_pending = false;
                (pf, pnt, psf, c.sidebar_filter_open)
            });
        if !sidebar_filter_open && !self.sidebar_filter_input.read(cx).text().is_empty() {
            self.sidebar_filter_input
                .update(cx, |tf, cx| tf.set_text(String::new(), window, cx));
        }
        let rename_text = self.controller.update(cx, |c, _| {
            std::mem::take(&mut c.rename_focus_pending).then(|| c.sidebar_rename_initial_text())
        });
        if let Some(text) = rename_text {
            // Clicking the sidebar leaves Windows keyboard focus on the web page, so typing
            // would go there. Take it back before focusing the rename field.
            arona_ui_kit::win_util::reclaim_win32_focus(window);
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
        if focus_sidebar_filter {
            arona_ui_kit::win_util::reclaim_win32_focus(window);
            self.sidebar_filter_input.update(cx, |tf, cx| {
                tf.select_all_text(window, cx);
                tf.focus(window, cx);
            });
        } else if focus_find {
            arona_ui_kit::win_util::reclaim_win32_focus(window);
            self.find_input.update(cx, |tf, cx| {
                tf.select_all_text(window, cx);
                tf.focus(window, cx);
            });
        } else if focus_new_tab {
            arona_ui_kit::win_util::reclaim_win32_focus(window);
            self.pages_view.update(cx, |p, cx| p.focus_new_tab(window, cx));
        }

        self.update_spring_targets(window, cx);
        self.ensure_motion_loop(window, cx);
        self.ensure_auto_hide_top_bar_monitor(window, cx);

        let (backdrop, frost_intensity, chrome_alpha, dark_mode, frame_rgb) = tok(|t| {
            (
                t.window_backdrop,
                t.frost_intensity,
                t.chrome_alpha,
                !t.light,
                t.frame,
            )
        });
        let backdrop_key = (backdrop, frost_intensity, dark_mode, frame_rgb);
        if self.applied_backdrop != Some(backdrop_key) {
            let bg_appearance = match backdrop {
                WindowBackdrop::Opaque => gpui::WindowBackgroundAppearance::Opaque,
                WindowBackdrop::Transparent => gpui::WindowBackgroundAppearance::Transparent,
                WindowBackdrop::FrostedGlass => gpui::WindowBackgroundAppearance::Blurred,
            };
            window.set_background_appearance(bg_appearance);
            let frost_ok = if backdrop == WindowBackdrop::FrostedGlass {
                arona_ui_kit::win_util::apply_window_frost(
                    window,
                    frame_rgb,
                    frost_intensity.acrylic_alpha(),
                )
            } else {
                true
            };
            let dark_ok = arona_ui_kit::win_util::set_window_dark_mode(window, dark_mode);
            if dark_ok && frost_ok {
                self.applied_backdrop = Some(backdrop_key);
            }
        }

        let sb_w = self.sidebar_width_spring.value();
        let dr_w = self.drawer_width_spring.value();
        let find_h = self.find_bar_height_spring.value();
        let top_bar_h = self.top_bar_height_spring.value();
        // One chrome colour for the whole window: the sidebar tint is blended in here,
        // so the sidebar and the top bar beside it can't differ.
        let (frame, side) = (self.frame_bg_spring.value(), self.sidebar_bg_spring.value());
        let k = if side.r < 0.01 && side.g < 0.01 && side.b < 0.01 { 1.0 } else { 0.55 };
        let frame_bg = frame.lerp(side, k).with_alpha(chrome_alpha);
        let accent = self.accent_spring.value();
        let toast_alpha = self.toast_spring.value();

        sync_webview_bounds(self, window, cx);
        let back = self.controller.read(cx).can_handle_android_back();
        if self.back_enabled_sent != Some(back) {
            self.back_enabled_sent = Some(back);
            self.controller.read(cx).sync_android_back_enabled();
        }

        if self.controller.read(cx).setup_tab.is_some() {
            // The setup page's web view covers the viewport; draw no browser chrome under it.
            return div()
                .id("browser-root")
                .size_full()
                .bg(gpui::black())
                .into_any_element();
        }

        let theme = active_theme(&self.controller.read(cx).data);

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
        self.pages_view.update(cx, |p, cx| p.sync_theme_colors(&theme, cx));
        self.sidebar_filter_input.update(cx, |tf, cx| {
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

        // Phones: one address bar (top or bottom) and full-width page; sidebar/drawer slide over.
        let compact = self.compact_ui;
        let [safe_t, safe_l, safe_r, safe_b] = safe_insets(window);
        let (_, bottom_bar_h) = mobile_bars(self, window, cx);
        let sidebar_el = (!compact).then(|| {
            render_sidebar(self, sb_w, toast_alpha, accent, &theme, window.is_maximized(), cx)
        });
        let top_bar_el = if compact {
            crate::overlays::render_mobile_bar(self, &theme, cx)
        } else {
            render_top_bar(self, top_bar_h, accent, &theme, window, cx)
        };
        let content_el = render_content_body(self, find_h, frame_bg, accent, &theme, window, cx);
        let drawer_el = (!compact).then(|| render_drawer(self, dr_w, window, cx));
        let inline_peek_el =
            crate::inline_peek::render_inline_peek_overlay(self, frame_bg, accent, &theme, window, cx);
        let mobile_panels =
            crate::overlays::render_mobile_panels(self, toast_alpha, accent, &theme, window, cx);
        let inline_overlay_el = crate::overlays::render_inline_overlay(self, window, cx);

        let rail_mode = self.controller.read(cx).data.effective_toolbar_layout()
            == ToolbarLayout::CollapsedSidebar
            && !self.sidebar_hover_reveal;
        let show_collapsed_toast = (sb_w <= 2.0 || rail_mode) && toast_alpha > 0.02;
        {
            let ctrl = self.controller.read(cx);
            let popup_blocking = ctrl.command_bar_window.is_some()
                || ctrl.context_menu_window.is_some()
                || ctrl.site_info_window.is_some()
                || ctrl.inline_peek.is_some();
            let hover_url = (window.is_window_active() && !self.window_minimized && !popup_blocking)
                .then(|| ctrl.hover_link_url.as_deref())
                .flatten();
            let bottom_offset = if show_collapsed_toast { 38.0 } else { 0.0 };
            arona_ui_kit::win_util::sync_hover_link_pill(
                window,
                hover_url,
                theme.surface_bg,
                theme.accent,
                theme.text_primary,
                bottom_offset,
            );
        }
        let collapsed_toast = if show_collapsed_toast {
            // Settings/Downloads draw a left rail with a footer note in the bottom-left corner;
            // lift the toast clear of it.
            let internal_rail_open = {
                let ctrl = self.controller.read(cx);
                !compact && (ctrl.settings_page_open || ctrl.downloads_page_open)
            };
            let toast_bottom = if internal_rail_open { 56.0 } else { 14.0 };
            let toast_a = toast_alpha.clamp(0.0, 1.0);
            self.last_toast.clone().map(|(msg, seq)| {
                orbit_glass(
                    div()
                        .absolute()
                        .left(px(sb_w.max(0.0) + 14. + safe_l))
                        .bottom(px(toast_bottom + safe_b + bottom_bar_h))
                        .max_w(px(320.))
                        .h(spx(30.))
                        .px(px(12.))
                        .rounded(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(6.)),
                )
                .bg(hex_rgba(theme.surface_bg, 0.95 * toast_a))
                .border_color(hex_rgba(theme.accent, 0.55 * toast_a))
                .opacity(toast_a)
                .child(crate::sidebar::toast_mark(&msg, seq, to_gpui_rgba(accent)))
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

        // Keep the full-width top bar above the sidebar until `toolbar_mode_spring` settles,
        // otherwise switching Multiple -> Single teleports the sidebar (and Essentials) up by
        // `top_bar_h` on frame 0 before `header::render` starts growing back down.
        let full_width_top_bar = self.controller.read(cx).data.effective_toolbar_layout()
            != ToolbarLayout::SingleToolbar
            || self.toolbar_mode_spring.value() > 0.02;
        let main_body = if compact {
            let (top_el, bottom_el) = if bottom_bar_h > 0.0 {
                (None, Some(div().bg(to_gpui_rgba(frame_bg)).child(top_bar_el)))
            } else {
                (Some(top_bar_el), None)
            };
            div()
                .flex()
                .flex_col()
                .flex_1()
                .size_full()
                .overflow_hidden()
                .children(top_el)
                .child(div().flex().flex_1().min_h_0().w_full().overflow_hidden().child(content_el))
                .children(bottom_el)
        } else if full_width_top_bar {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .size_full()
                .overflow_hidden()
                .child(top_bar_el)
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .children(sidebar_el)
                        .child(content_el)
                        .children(drawer_el),
                )
        } else {
            div()
                .flex()
                .flex_1()
                .size_full()
                .overflow_hidden()
                .children(sidebar_el)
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
                                .min_h_0()
                                .w_full()
                                .overflow_hidden()
                                .child(content_el)
                                .children(drawer_el),
                        ),
                )
        };
        // Keep chrome clear of the status bar, cutouts, gesture bar and soft keyboard.
        let main_body = main_body.pt(px(safe_t)).pl(px(safe_l)).pr(px(safe_r)).pb(px(safe_b));

        root_type(div(), window)
            .id("browser-root")
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if this.controller.read(cx).sidebar_rename.is_some() {
                    this.controller.update(cx, |c, cx| c.cancel_sidebar_rename(cx));
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                if this.controller.read(cx).sidebar_rename.is_some() {
                    this.controller.update(cx, |c, cx| c.cancel_sidebar_rename(cx));
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                // The release can be missed (let go over the web page or outside the window):
                // a move without the button held ends the resize.
                let is_rail_layout = this.controller.read(cx).data.effective_toolbar_layout()
                    == ToolbarLayout::CollapsedSidebar;
                if this.dragging_sidebar
                    && (ev.pressed_button != Some(MouseButton::Left) || is_rail_layout)
                {
                    this.dragging_sidebar = false;
                    this.controller.update(cx, |c, cx| c.mark_dirty(cx));
                }
                if this.dragging_sidebar {
                    let dx = f32::from(ev.position.x) - this.drag_start_x;
                    let next = tok(|t| (this.drag_start_width + dx).clamp(t.sidebar_min, t.sidebar_max));
                    let vp_w = f32::from(window.viewport_size().width);
                    let next = fit_sidebar(vp_w, bezel_pad(), next, this.drawer_width_spring.target());
                    this.sidebar_width_spring.snap(next);
                    this.sidebar_open_w = next;
                    this.controller.update(cx, |c, _| {
                        c.data.sidebar_width = next;
                        c.dirty = true;
                    });
                    sync_webview_bounds(this, window, cx);
                    cx.notify();
                } else if let Some(div_idx) = this.dragging_split_divider {
                    // Never below 200: it divides the drag distance.
                    let content_w = live_page_w(this, f32::from(window.viewport_size().width)).max(200.0);
                    let cur_x = f32::from(ev.position.x);
                    let dx_ratio = (cur_x - this.split_drag_start_x) / content_w;
                    this.split_drag_start_x = cur_x;
                    this.controller.update(cx, |c, _| {
                        if let Some(sp) = c.data.active_space_mut().and_then(|s| s.split.as_mut()) {
                            sp.adjust_divider(div_idx, dx_ratio);
                            c.dirty = true;
                        }
                    });
                    sync_webview_bounds(this, window, cx);
                    cx.notify();
                } else {
                    let (hide_top_bar, sidebar_collapsed, rail_hover_expand, full_sidebar_w, popup_open) = {
                        let ctrl = this.controller.read(cx);
                        let data = &ctrl.data;
                        let layout = data.effective_toolbar_layout();
                        let collapsed = data.sidebar_collapsed;
                        let rail_hover_expand = !collapsed
                            && layout == ToolbarLayout::CollapsedSidebar
                            && data.collapsed_sidebar_hover_expand;
                        let vp_w = f32::from(window.viewport_size().width);
                        let drawer_w = if ctrl.active_drawer.is_some() { 320.0 } else { 0.0 };
                        let full_w = fit_sidebar(vp_w, bezel_pad(), tok(|t| t.sidebar_w), drawer_w);
                        (
                            data.top_bar_auto_hides(),
                            collapsed,
                            rail_hover_expand,
                            full_w,
                            ctrl.site_info_window.is_some()
                                || ctrl.context_menu_window.is_some()
                                || ctrl.extension_cluster_window.is_some()
                                || ctrl.command_bar_window.is_some(),
                        )
                    };
                    let mut hover_changed = false;
                    if hide_top_bar {
                        if !popup_open && window.is_window_active() {
                            let y = f32::from(ev.position.y);
                            let reveal_zone = if this.top_bar_hover_reveal {
                                top_chrome_h() + 16.0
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

                    let pos = (f32::from(ev.position.x), f32::from(ev.position.y));
                    let pos = Some(pos)
                        .filter(|_| window.is_window_active())
                        .filter(|_| this.sidebar_hover_reveal || ev.pressed_button.is_none());
                    let trigger_edge = if rail_hover_expand {
                        COLLAPSED_SIDEBAR_WIDTH
                    } else {
                        Reveal::EDGE
                    };
                    hover_changed |= this.step_sidebar_reveal(
                        pos,
                        trigger_edge,
                        sidebar_collapsed,
                        full_sidebar_w,
                        sidebar_collapsed || rail_hover_expand,
                    );

                    if hover_changed {
                        this.update_spring_targets(window, cx);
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
            .child(div().w(px(0.)).h(px(0.)).track_focus(&self.focus_handle))
            .child(main_body)
            .children(collapsed_toast)
            .children(inline_peek_el)
            .children(mobile_panels)
            .children(inline_overlay_el)
            .into_any_element()
    }
}
