use crate::{
    dispatcher::AndroidDispatcher, display::AndroidDisplay, input, slot::Slot, text,
    window::{AndroidWindow, RawWindow, WindowState, density_scale},
};
use android_activity::{AndroidApp, InputStatus, MainEvent, PollEvent};
use anyhow::anyhow;
use futures::channel::oneshot;
use gpui::{
    Action, AnyWindowHandle, AppLifecyclePhase, BackgroundExecutor, ClipboardItem, CursorStyle,
    DummyKeyboardMapper, ForegroundExecutor, Keymap, Menu, MenuItem, PathPromptOptions, Platform,
    PlatformDisplay, PlatformKeyboardLayout, PlatformKeyboardMapper, PlatformTextSystem,
    PlatformWindow, Result, Task, ThermalState,
    WindowAppearance, WindowParams, profiler,
};
use gpui_wgpu::GpuContext;
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const FRAME: Duration = Duration::from_millis(16);

struct State {
    app: AndroidApp,
    background: BackgroundExecutor,
    foreground: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    main_queue: Arc<crate::dispatcher::Queue>,
    gpu_context: GpuContext,
    window: RefCell<Option<Rc<WindowState>>>,
    clipboard: RefCell<Option<ClipboardItem>>,
    quit_requested: Cell<bool>,
    quit: Slot<Box<dyn FnMut()>>,
    lifecycle: Slot<Box<dyn FnMut(AppLifecyclePhase)>>,
    memory: Slot<Box<dyn FnMut()>>,
    displays_changed: Slot<Box<dyn FnMut()>>,
    open_urls: Slot<Box<dyn FnMut(Vec<String>)>>,
}

pub struct AndroidPlatform(Rc<State>);

impl AndroidPlatform {
    pub fn new(app: AndroidApp) -> Rc<Self> {
        crate::bridge::init(&app);
        let (dispatcher, main_queue) = AndroidDispatcher::new(app.create_waker());
        let dispatcher = Arc::new(dispatcher);
        Rc::new(Self(Rc::new(State {
            background: BackgroundExecutor::new(dispatcher.clone()),
            foreground: ForegroundExecutor::new(dispatcher),
            text_system: Arc::new(text::system()),
            main_queue: main_queue,
            gpu_context: Rc::new(RefCell::new(None)),
            window: RefCell::new(None),
            clipboard: RefCell::new(None),
            quit_requested: Cell::new(false),
            quit: Slot::default(),
            lifecycle: Slot::default(),
            memory: Slot::default(),
            displays_changed: Slot::default(),
            open_urls: Slot::default(),
            app,
        })))
    }
}

/// What `poll_events` saw; handled after it returns so callbacks never run inside it.
#[derive(Default)]
struct Pending {
    init_window: bool,
    terminate_window: bool,
    resized: bool,
    lifecycle: Vec<AppLifecyclePhase>,
    gained_focus: Option<bool>,
    insets: bool,
    low_memory: bool,
    destroy: bool,
}

impl State {
    fn pump(&self, timeout: Option<Duration>) -> Pending {
        let mut p = Pending::default();
        self.app.poll_events(timeout, |ev| {
            let PollEvent::Main(ev) = ev else { return };
            match ev {
                MainEvent::InitWindow { .. } => p.init_window = true,
                MainEvent::TerminateWindow { .. } => p.terminate_window = true,
                MainEvent::WindowResized { .. }
                | MainEvent::RedrawNeeded { .. }
                | MainEvent::ConfigChanged { .. } => p.resized = true,
                MainEvent::ContentRectChanged { .. } | MainEvent::InsetsChanged { .. } => {
                    p.insets = true
                }
                MainEvent::GainedFocus => p.gained_focus = Some(true),
                MainEvent::LostFocus => p.gained_focus = Some(false),
                MainEvent::Resume { .. } => p.lifecycle.push(AppLifecyclePhase::Foreground),
                MainEvent::Pause => p.lifecycle.push(AppLifecyclePhase::Inactive),
                MainEvent::Stop => p.lifecycle.push(AppLifecyclePhase::Background),
                MainEvent::Start => p.lifecycle.push(AppLifecyclePhase::Active),
                MainEvent::LowMemory => p.low_memory = true,
                MainEvent::Destroy => p.destroy = true,
                _ => {}
            }
        });
        p
    }

    fn drain_main_queue(&self) {
        loop {
            match self.main_queue.try_pop() {
                Some(runnable) => {
                    let (loc, spawned) = (runnable.metadata().location, runnable.metadata().spawned);
                    profiler::update_running_task(spawned, loc);
                    runnable.run();
                    profiler::save_task_timing();
                }
                None => break,
            }
        }
    }

    fn drain_input(&self) {
        let Some(window) = self.window.borrow().clone() else { return };
        let Ok(mut iter) = self.app.input_events_iter() else { return };
        while iter.next(|ev| {
            if input::handle(&window, ev) { InputStatus::Handled } else { InputStatus::Unhandled }
        }) {}
    }

    /// Events queued by Java (insets, open-url, appearance, back) -> GPUI callbacks, on this thread.
    fn drain_bridge(&self) {
        let ev = crate::bridge::drain(!self.open_urls.is_set());
        let window = self.window.borrow().clone();
        if let Some(w) = &window {
            if ev.insets {
                w.refresh_insets();
            }
            if ev.appearance {
                w.appearance_changed();
            }
            if ev.back && !crate::bridge::invoke_back_handler() {
                w.handle_back();
            }
        }
        if !ev.urls.is_empty() {
            self.open_urls.with(|cb| cb(ev.urls));
        }
    }

    fn handle(&self, p: Pending) {
        for phase in p.lifecycle {
            let window = self.window.borrow().clone();
            if let Some(w) = &window {
                w.set_visible(!matches!(phase, AppLifecyclePhase::Background));
            }
            self.lifecycle.with(|cb| cb(phase));
        }
        if p.terminate_window {
            if let Some(w) = self.window.borrow().as_ref() {
                w.surface_lost();
            }
        }
        if p.init_window || p.resized {
            if let (Some(w), Some(native)) =
                (self.window.borrow().clone(), self.app.native_window())
            {
                w.surface_changed(RawWindow(native), p.init_window && !w.has_surface());
            }
        }
        if p.insets {
            if let Some(w) = self.window.borrow().as_ref() {
                w.refresh_insets();
            }
        }
        if let (Some(focus), Some(w)) = (p.gained_focus, self.window.borrow().as_ref()) {
            w.set_active(focus);
        }
        if p.low_memory {
            self.memory.with(|cb| cb());
        }
        if p.destroy {
            self.quit_requested.set(true);
        }
    }
}

impl Platform for AndroidPlatform {
    fn platform_info(&self) -> gpui::PlatformInfo {
        gpui::PlatformInfo {
            os: gpui::OperatingSystem::Android,
            target: gpui::PlatformTarget::Native,
        }
    }
    fn background_executor(&self) -> BackgroundExecutor {
        self.0.background.clone()
    }
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.0.foreground.clone()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.0.text_system.clone()
    }

    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        let s = &self.0;
        // GPUI opens its window from `on_finish_launching`, which needs a live surface.
        let mut launch = Some(on_finish_launching);
        let mut last_frame = Instant::now();
        while !s.quit_requested.get() {
            let timeout = (launch.is_none()).then_some(FRAME).map(|f| {
                f.saturating_sub(last_frame.elapsed())
            });
            let pending = s.pump(timeout);
            let init = pending.init_window;
            s.handle(pending);
            s.drain_bridge();
            if init {
                if let Some(f) = launch.take() {
                    f();
                }
            }
            s.drain_input();
            s.drain_main_queue();
            if last_frame.elapsed() >= FRAME {
                last_frame = Instant::now();
                if let Some(w) = s.window.borrow().clone() {
                    w.frame();
                }
                s.drain_main_queue();
            }
        }
        s.quit.with(|cb| cb());
    }

    fn quit(&self) {
        self.0.quit_requested.set(true);
        self.0.app.create_waker().wake();
    }
    fn restart(&self, _b: Option<PathBuf>, _a: Vec<std::ffi::OsString>) {}
    fn activate(&self, _ignoring_other_apps: bool) {}
    fn hide(&self) {}
    fn hide_other_apps(&self) {}
    fn unhide_other_apps(&self) {}

    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        self.primary_display().into_iter().collect()
    }
    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        let w = self.0.window.borrow();
        let bounds = w.as_ref().map(|w| w.display().bounds).unwrap_or_default();
        Some(Rc::new(AndroidDisplay { bounds, refresh_hz: 60.0 }))
    }
    fn on_displays_changed(&self, cb: Box<dyn FnMut()>) {
        self.0.displays_changed.set(cb);
    }
    fn active_window(&self) -> Option<AnyWindowHandle> {
        None
    }

    fn open_window(
        &self,
        handle: AnyWindowHandle,
        params: WindowParams,
    ) -> anyhow::Result<Box<dyn PlatformWindow>> {
        let s = &self.0;
        if s.window.borrow().is_some() {
            return Err(anyhow!("Android supports a single root window; use in-window overlays"));
        }
        let native = s.app.native_window().ok_or_else(|| anyhow!("no native window yet"))?;
        let state = WindowState::new(s.app.clone(), s.gpu_context.clone(), RawWindow(native), &params)?;
        let _ = density_scale(&s.app);
        *s.window.borrow_mut() = Some(state.clone());
        Ok(Box::new(AndroidWindow { state, _handle: handle }))
    }

    fn window_appearance(&self) -> WindowAppearance {
        crate::window::appearance()
    }
    fn open_url(&self, url: &str) {
        crate::jni_util::open_url(&self.0.app, url);
    }
    fn on_open_urls(&self, cb: Box<dyn FnMut(Vec<String>)>) {
        self.0.open_urls.set(cb);
    }
    fn register_url_scheme(&self, _url: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }
    fn prompt_for_paths(
        &self,
        o: PathPromptOptions,
    ) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> {
        // ponytail: files are copied to the app cache by MainActivity; directories come back as content:// tree URIs.
        crate::bridge::open_paths(o.multiple, o.directories && !o.files)
    }
    fn prompt_for_new_path(
        &self,
        _d: &Path,
        n: Option<&str>,
    ) -> oneshot::Receiver<Result<Option<PathBuf>>> {
        let rx = crate::bridge::create_path(n.unwrap_or(""));
        let (tx, out) = oneshot::channel();
        // Single-path result: keep the first of the (always 0-or-1) returned paths.
        self.0.foreground.spawn(async move {
            let r = match rx.await {
                Ok(Ok(p)) => Ok(p.and_then(|v| v.into_iter().next())),
                Ok(Err(e)) => Err(e),
                Err(_) => Ok(None),
            };
            tx.send(r).ok();
        }).detach();
        out
    }
    fn can_select_mixed_files_and_dirs(&self) -> bool {
        false
    }
    fn reveal_path(&self, _p: &Path) {}
    fn open_with_system(&self, _p: &Path) {}
    fn on_quit(&self, mut cb: Box<dyn FnMut() -> bool>) {
        self.0.quit.set(Box::new(move || {
            cb();
        }));
    }
    fn on_reopen(&self, _cb: Box<dyn FnMut()>) {}
    fn on_system_sleep(&self, _cb: Box<dyn FnMut()>) {}
    fn on_system_wake(&self, _cb: Box<dyn FnMut()>) {}
    fn prevent_idle_sleep(&self, _r: &str) -> Task<Result<gpui::ActivityGuard>> {
        Task::ready(Err(anyhow!("idle sleep prevention not implemented on Android")))
    }
    fn on_app_lifecycle(&self, cb: Box<dyn FnMut(AppLifecyclePhase)>) {
        self.0.lifecycle.set(cb);
    }
    fn on_memory_warning(&self, cb: Box<dyn FnMut()>) {
        self.0.memory.set(cb);
    }
    fn set_menus(&self, _m: Vec<Menu>, _k: &Keymap) {}
    fn set_dock_menu(&self, _m: Vec<MenuItem>, _k: &Keymap) {}
    fn on_app_menu_action(&self, _cb: Box<dyn FnMut(&dyn Action)>) {}
    fn on_will_open_app_menu(&self, _cb: Box<dyn FnMut()>) {}
    fn on_validate_app_menu_command(&self, _cb: Box<dyn FnMut(&dyn Action) -> bool>) {}
    fn thermal_state(&self) -> ThermalState {
        ThermalState::Nominal
    }
    fn on_thermal_state_change(&self, _cb: Box<dyn FnMut()>) {}
    fn app_path(&self) -> Result<PathBuf> {
        self.0
            .app
            .internal_data_path()
            .ok_or_else(|| anyhow!("no internal data path"))
    }
    fn path_for_auxiliary_executable(&self, name: &str) -> Result<PathBuf> {
        Ok(self.app_path()?.join(name))
    }
    fn set_cursor_style(&self, _s: CursorStyle) {}
    fn hide_cursor_until_mouse_moves(&self) {}
    fn is_cursor_visible(&self) -> bool {
        false
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        true
    }
    fn write_to_clipboard(&self, item: ClipboardItem) {
        if let Some(t) = item.text() {
            crate::jni_util::set_clipboard(&self.0.app, &t);
        }
        *self.0.clipboard.borrow_mut() = Some(item);
    }
    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        crate::jni_util::get_clipboard(&self.0.app)
            .map(ClipboardItem::new_string)
            .or_else(|| self.0.clipboard.borrow().clone())
    }
    // ponytail: credentials need Android Keystore (JNI); the vault already encrypts its own data.
    fn write_credentials(&self, _u: &str, _n: &str, _p: &[u8]) -> Task<Result<()>> {
        Task::ready(Err(anyhow!("credential storage not implemented on Android")))
    }
    fn read_credentials(&self, _u: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(None))
    }
    fn delete_credentials(&self, _u: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }
    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        Box::new(Layout)
    }
    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        Rc::new(DummyKeyboardMapper)
    }
    fn on_keyboard_layout_change(&self, _cb: Box<dyn FnMut()>) {}
}

struct Layout;
impl PlatformKeyboardLayout for Layout {
    fn id(&self) -> &str {
        "android"
    }
    fn name(&self) -> &str {
        "Android"
    }
}
