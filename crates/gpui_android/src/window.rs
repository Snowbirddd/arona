//! The single Android window: a `WgpuRenderer` over the activity's `ANativeWindow`.
//! The surface can disappear (background) and come back; the renderer outlives both.

use crate::{display::AndroidDisplay, slot::Slot};
use android_activity::AndroidApp;
use gpui::{
    AnyWindowHandle, Bounds, Capslock, DevicePixels, DispatchEventResult, GpuSpecs, Modifiers,
    Pixels, PlatformAtlas, PlatformDisplay, PlatformInput, PlatformInputHandler, PlatformWindow,
    Point, PromptButton, PromptLevel, RequestFrameOptions, Scene, Size, TextInputStateChange,
    WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowInsets, WindowParams,
    WindowVisibility, point, px, size,
};
use gpui_wgpu::{GpuContext, WgpuRenderer, WgpuSurfaceConfig};
use raw_window_handle::{
    AndroidNdkWindowHandle, DisplayHandle, HandleError, HasDisplayHandle,
    HasWindowHandle, RawWindowHandle, WindowHandle,
};
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
    sync::Arc,
};

/// Cloneable handle to the native window that wgpu can build a surface from.
#[derive(Clone, Debug)]
pub(crate) struct RawWindow(pub ndk::native_window::NativeWindow);

impl HasWindowHandle for RawWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let ptr = NonNull::new(self.0.ptr().as_ptr().cast()).ok_or(HandleError::Unavailable)?;
        let raw = RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(ptr));
        // SAFETY: the ANativeWindow is kept alive by `self.0` (acquire/release refcount).
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}
impl HasDisplayHandle for RawWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::android())
    }
}

pub(crate) struct WindowState {
    pub app: AndroidApp,
    gpu_context: GpuContext,
    ime_text: RefCell<String>,
    ime_composing: Cell<bool>,
    renderer: RefCell<WgpuRenderer>,
    raw: RefCell<Option<RawWindow>>,
    size_px: Cell<Size<DevicePixels>>,
    scale: Cell<f32>,
    insets: RefCell<WindowInsets>,
    active: Cell<bool>,
    visible: Cell<bool>,
    input_handler: RefCell<Option<PlatformInputHandler>>,
    pub touch_pos: Cell<Point<Pixels>>,
    force_next_frame: Cell<bool>,
    request_frame: Slot<Box<dyn FnMut(RequestFrameOptions)>>,
    input: Slot<Box<dyn FnMut(PlatformInput) -> DispatchEventResult>>,
    active_changed: Slot<Box<dyn FnMut(bool)>>,
    visibility_changed: Slot<Box<dyn FnMut(WindowVisibility)>>,
    resized: Slot<Box<dyn FnMut(Size<Pixels>, f32)>>,
    insets_changed: Slot<Box<dyn FnMut(WindowInsets)>>,
    appearance_changed: Slot<Box<dyn FnMut()>>,
    back: Slot<Box<dyn FnMut()>>,
    back_enabled: Cell<bool>,
    close: RefCell<Option<Box<dyn FnOnce()>>>,
}

pub(crate) fn density_scale(app: &AndroidApp) -> f32 {
    app.config().density().map_or(2.0, |dpi| dpi as f32 / 160.0).max(0.5)
}

impl WindowState {
    pub fn new(
        app: AndroidApp,
        gpu_context: GpuContext,
        raw: RawWindow,
        _params: &WindowParams,
    ) -> anyhow::Result<Rc<Self>> {
        let size_px = size(
            DevicePixels(raw.0.width()),
            DevicePixels(raw.0.height()),
        );
        let renderer = WgpuRenderer::new(
            gpu_context.clone(),
            &raw,
            WgpuSurfaceConfig {
                size: size_px,
                transparent: false,
                // Mailbox avoids blocking in get_current_texture during lifecycle transitions.
                preferred_present_mode: Some(gpui_wgpu::wgpu::PresentMode::Mailbox),
            },
            None,
        )?;
        let scale = density_scale(&app);
        let state = Rc::new(Self {
            app,
            gpu_context,
            ime_text: RefCell::new(String::new()),
            ime_composing: Cell::new(false),
            renderer: RefCell::new(renderer),
            raw: RefCell::new(Some(raw)),
            size_px: Cell::new(size_px),
            scale: Cell::new(scale),
            insets: RefCell::new(WindowInsets::default()),
            active: Cell::new(true),
            visible: Cell::new(true),
            input_handler: RefCell::new(None),
            touch_pos: Cell::new(Point::default()),
            force_next_frame: Cell::new(true),
            request_frame: Slot::default(),
            input: Slot::default(),
            active_changed: Slot::default(),
            visibility_changed: Slot::default(),
            resized: Slot::default(),
            insets_changed: Slot::default(),
            appearance_changed: Slot::default(),
            back: Slot::default(),
            back_enabled: Cell::new(false),
            close: RefCell::new(None),
        });
        state.refresh_insets();
        Ok(state)
    }

    pub fn logical_size(&self) -> Size<Pixels> {
        let (s, p) = (self.scale.get(), self.size_px.get());
        size(px(p.width.0 as f32 / s), px(p.height.0 as f32 / s))
    }

    pub fn display(&self) -> AndroidDisplay {
        AndroidDisplay {
            bounds: Bounds::new(Point::default(), self.logical_size()),
            refresh_hz: 60.0,
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale.get()
    }

    pub fn back_enabled(&self) -> bool {
        self.back_enabled.get()
    }

    fn key(&self, key: &str) {
        let keystroke = gpui::Keystroke { modifiers: Modifiers::default(), key: key.into(), key_char: None };
        self.dispatch_input(PlatformInput::KeyDown(gpui::KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        }));
    }

    /// GameActivity reports the whole editable text; turn the delta into GPUI text input.
    /// The IME's composing region (byte offsets) becomes GPUI marked text; the rest is committed
    /// text, diffed against what was already delivered.
    pub fn ime_text_changed(&self, state: &android_activity::input::TextInputState) {
        let text = &state.text;
        let (committed, marked) = match state.compose_region {
            Some(r) if r.end > r.start => match (text.get(..r.start), text.get(r.start..r.end), text.get(r.end..)) {
                (Some(a), Some(m), Some(z)) => (format!("{a}{z}"), m.to_owned()),
                _ => (text.clone(), String::new()),
            },
            _ => (text.clone(), String::new()),
        };
        let old = self.ime_text.replace(committed.clone());
        let common = old.chars().zip(committed.chars()).take_while(|(a, b)| a == b).count();
        let removed = old.chars().count() - common;
        let added: String = committed.chars().skip(common).collect();
        // Drop the previous marked text first so backspaces/inserts act on committed text only.
        if self.ime_composing.replace(!marked.is_empty()) {
            if let Some(h) = self.input_handler.borrow_mut().as_mut() {
                h.replace_text_in_range(None, "");
            }
        }
        for _ in 0..removed {
            self.key("backspace");
        }
        if added == "
" {
            self.key("enter");
        } else if !added.is_empty() {
            if let Some(h) = self.input_handler.borrow_mut().as_mut() {
                h.replace_text_in_range(None, &added);
            }
        }
        if !marked.is_empty() {
            if let Some(h) = self.input_handler.borrow_mut().as_mut() {
                h.replace_and_mark_text_in_range(None, &marked, None);
            }
        }
    }

    pub fn has_surface(&self) -> bool {
        self.raw.borrow().is_some()
    }

    // ---- lifecycle, driven by the event loop ----

    /// `TerminateWindow`: the ANativeWindow is gone; drop the wgpu surface but keep the renderer.
    pub fn surface_lost(&self) {
        self.renderer.borrow_mut().unconfigure_surface();
        *self.raw.borrow_mut() = None;
    }

    /// `InitWindow` after a loss (or `WindowResized` / `ConfigChanged`).
    pub fn surface_changed(&self, raw: RawWindow, replace: bool) {
        let size_px = size(DevicePixels(raw.0.width()), DevicePixels(raw.0.height()));
        let scale = density_scale(&self.app);
        if replace {
            let mut r = self.renderer.borrow_mut();
            let instance = self.gpu_context.borrow().as_ref().map(|c| c.instance.clone());
            let Some(instance) = instance else { return };
            r.replace_surface(
                &raw,
                WgpuSurfaceConfig {
                    size: size_px,
                    transparent: false,
                    preferred_present_mode: Some(gpui_wgpu::wgpu::PresentMode::Mailbox),
                },
                &instance,
            )
            .map_err(|e| log::error!("replace_surface: {e:#}"))
            .ok();
        } else if size_px != self.size_px.get() {
            self.renderer.borrow_mut().update_drawable_size(size_px);
        }
        *self.raw.borrow_mut() = Some(raw);
        let changed = size_px != self.size_px.get() || scale != self.scale.get();
        self.size_px.set(size_px);
        self.scale.set(scale);
        self.force_next_frame.set(true);
        self.refresh_insets();
        if changed {
            let logical = self.logical_size();
            self.resized.with(|cb| cb(logical, scale));
        }
    }

    pub fn set_active(&self, active: bool) {
        if self.active.replace(active) != active {
            self.active_changed.with(|cb| cb(active));
        }
    }

    pub fn set_visible(&self, visible: bool) {
        if self.visible.replace(visible) != visible {
            let v = if visible { WindowVisibility::Visible } else { WindowVisibility::Hidden };
            self.visibility_changed.with(|cb| cb(v));
        }
    }

    /// Prefer the exact `WindowInsetsCompat` values from `MainActivity` (system bars + cutout as
    /// safe area, IME separately); until Java reports, fall back to the native content rect.
    pub fn refresh_insets(&self) {
        let (s, p) = (self.scale.get(), self.size_px.get());
        let edge = |v: i32| px((v.max(0)) as f32 / s);
        let (safe_area, ime) = match crate::bridge::insets_px() {
            Some([top, left, bottom, right, ime]) => (
                gpui::Edges { top: edge(top), left: edge(left), bottom: edge(bottom), right: edge(right) },
                gpui::Edges { bottom: edge(ime), ..Default::default() },
            ),
            None => {
                let rect = self.app.content_rect();
                (
                    gpui::Edges {
                        top: edge(rect.top),
                        left: edge(rect.left),
                        bottom: edge(p.height.0 - rect.bottom),
                        right: edge(p.width.0 - rect.right),
                    },
                    self.insets.borrow().ime.clone(),
                )
            }
        };
        let insets = WindowInsets { safe_area, ime, ..self.insets.borrow().clone() };
        if insets != *self.insets.borrow() {
            *self.insets.borrow_mut() = insets.clone();
            self.force_next_frame.set(true);
            self.insets_changed.with(|cb| cb(insets));
        }
    }

    pub fn appearance_changed(&self) {
        self.force_next_frame.set(true);
        self.appearance_changed.with(|cb| cb());
    }

    // ---- per-iteration hooks ----

    /// Deliver a frame request when there is a surface to draw into.
    pub fn frame(&self) {
        if !self.has_surface() || !self.visible.get() {
            return;
        }
        let force_render = self.force_next_frame.replace(false);
        self.request_frame.with(|cb| {
            cb(RequestFrameOptions { force_render, ..Default::default() });
        });
    }

    pub fn dispatch_input(&self, input: PlatformInput) -> DispatchEventResult {
        let mut result = DispatchEventResult::default();
        self.input.with(|cb| result = cb(input));
        result
    }

    /// Returns true when GPUI's back handler consumed the key.
    pub fn handle_back(&self) -> bool {
        if !self.back_enabled.get() {
            return false;
        }
        self.back.with(|cb| cb());
        true
    }

    pub fn fire_close(&self) {
        if let Some(cb) = self.close.borrow_mut().take() {
            cb();
        }
    }
}

pub(crate) struct AndroidWindow {
    pub state: Rc<WindowState>,
    pub _handle: AnyWindowHandle,
}

impl HasWindowHandle for AndroidWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // The handle borrows from `raw`, which lives as long as `state`; hand out a fresh borrow.
        let raw = self.state.raw.borrow();
        let raw = raw.as_ref().ok_or(HandleError::Unavailable)?;
        let ptr = NonNull::new(raw.0.ptr().as_ptr().cast()).ok_or(HandleError::Unavailable)?;
        let h = RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(ptr));
        // SAFETY: the NativeWindow is refcounted and owned by `state` while a surface exists.
        Ok(unsafe { WindowHandle::borrow_raw(h) })
    }
}
impl HasDisplayHandle for AndroidWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::android())
    }
}

impl PlatformWindow for AndroidWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(Point::default(), self.state.logical_size())
    }
    fn is_maximized(&self) -> bool {
        true
    }
    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Fullscreen(self.bounds())
    }
    fn content_size(&self) -> Size<Pixels> {
        self.state.logical_size()
    }
    fn resize(&mut self, _size: Size<Pixels>) {}
    fn scale_factor(&self) -> f32 {
        self.state.scale.get()
    }
    fn appearance(&self) -> WindowAppearance {
        appearance()
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(Rc::new(self.state.display()))
    }
    fn mouse_position(&self) -> Point<Pixels> {
        self.state.touch_pos.get()
    }
    fn modifiers(&self) -> Modifiers {
        Modifiers::default()
    }
    fn capslock(&self) -> Capslock {
        Capslock::default()
    }
    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        *self.state.input_handler.borrow_mut() = Some(input_handler);
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.state.input_handler.borrow_mut().take()
    }
    fn prompt(
        &self,
        _level: PromptLevel,
        _msg: &str,
        _detail: Option<&str>,
        _answers: &[PromptButton],
    ) -> Option<futures::channel::oneshot::Receiver<usize>> {
        None
    }
    fn activate(&self) {}
    fn is_active(&self) -> bool {
        self.state.active.get()
    }
    fn visibility(&self) -> WindowVisibility {
        if self.state.visible.get() { WindowVisibility::Visible } else { WindowVisibility::Hidden }
    }
    fn is_hovered(&self) -> bool {
        false
    }
    fn background_appearance(&self) -> WindowBackgroundAppearance {
        WindowBackgroundAppearance::Opaque
    }
    fn set_title(&mut self, _title: &str) {}
    fn set_background_appearance(&self, _a: WindowBackgroundAppearance) {}
    fn minimize(&self) {}
    fn zoom(&self) {}
    fn toggle_fullscreen(&self) {}
    fn is_fullscreen(&self) -> bool {
        true
    }
    fn on_request_frame(&self, cb: Box<dyn FnMut(RequestFrameOptions)>) {
        self.state.request_frame.set(cb);
    }
    fn on_input(&self, cb: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.state.input.set(cb);
    }
    fn on_active_status_change(&self, cb: Box<dyn FnMut(bool)>) {
        self.state.active_changed.set(cb);
    }
    fn on_visibility_change(&self, cb: Box<dyn FnMut(WindowVisibility)>) {
        self.state.visibility_changed.set(cb);
    }
    fn on_hover_status_change(&self, _cb: Box<dyn FnMut(bool)>) {}
    fn on_resize(&self, cb: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.state.resized.set(cb);
    }
    fn on_moved(&self, _cb: Box<dyn FnMut()>) {}
    fn on_display_changed(&self, _cb: Box<dyn FnMut()>) {}
    fn on_should_close(&self, _cb: Box<dyn FnMut() -> bool>) {}
    fn on_hit_test_window_control(&self, _cb: Box<dyn FnMut() -> Option<gpui::WindowControlArea>>) {}
    fn on_close(&self, cb: Box<dyn FnOnce()>) {
        *self.state.close.borrow_mut() = Some(cb);
    }
    fn on_appearance_changed(&self, cb: Box<dyn FnMut()>) {
        self.state.appearance_changed.set(cb);
    }
    fn draw(&self, scene: &Scene) {
        if self.state.has_surface() {
            self.state.renderer.borrow_mut().draw(scene);
        }
    }
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.state.renderer.borrow().sprite_atlas().clone()
    }
    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        self.state.renderer.borrow().gpu_specs()
    }
    fn update_ime_position(&self, _bounds: Bounds<Pixels>) {}

    fn insets(&self) -> WindowInsets {
        self.state.insets.borrow().clone()
    }
    fn on_insets_changed(&self, cb: Box<dyn FnMut(WindowInsets)>) {
        self.state.insets_changed.set(cb);
    }
    fn set_back_handler(&self, cb: Box<dyn FnMut()>) {
        self.state.back.set(cb);
    }
    fn set_back_enabled(&self, enabled: bool) {
        self.state.back_enabled.set(enabled);
        // The OnBackPressedCallback is enabled only while GPUI wants back; otherwise the system default runs.
        crate::bridge::set_back_enabled(enabled);
    }
    fn show_soft_keyboard(&self) {
        self.state.app.show_soft_input(true);
    }
    fn hide_soft_keyboard(&self) {
        self.state.app.hide_soft_input(true);
    }
    fn text_input_state_changed(&self, change: TextInputStateChange) {
        match change {
            TextInputStateChange::FocusGained => {
                self.state.ime_text.borrow_mut().clear();
                self.state.ime_composing.set(false);
                self.state.app.set_text_input_state(android_activity::input::TextInputState::default());
                self.state.app.show_soft_input(true)
            }
            TextInputStateChange::FocusLost => self.state.app.hide_soft_input(true),
            _ => {}
        }
    }
}

pub(crate) fn appearance() -> WindowAppearance {
    if crate::bridge::is_night_mode() { WindowAppearance::Dark } else { WindowAppearance::Light }
}

pub(crate) fn _p(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}
