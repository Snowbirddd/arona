//! Native Chromium Embedded Framework (CEF) backend implementing [`crate::WebEngine`].
//!
//! Architecture & invariants:
//! - Runs pure unbranded Chromium via `libcef.dll` (zero Microsoft Edge WebView2 dependency).
//! - Same-executable subprocess model: `try_run_cef_subprocess()` runs at the very top of
//!   `main()` so every renderer/GPU/network/utility subprocess is literally `arona.exe`
//!   (grouped cleanly under `Arona (N)` in Windows Task Manager with Arona's icon).
//! - Uses `multi_threaded_message_loop = 1` so CEF's UI thread never blocks or re-enters
//!   GPUI's Win32 STA message loop.
//! - Exposes `window.chrome.webview.postMessage(json)` via a native V8 handler in the render
//!   process forwarding over `CefProcessMessage("arona_bridge")`, keeping 100% compatibility
//!   with `arona_core::boosts` (Autofill, Media, Peek, Element Zapper) with zero JS changes.

mod black_tab;
mod downloads;
mod extensions;
mod handlers;
mod response_filter;

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use arona_core::url_util::extract_host;
use arona_core::{AdblockEngine, PermissionDecision, SitePermissionKind, TabId};
use cef::args::Args;
use cef::sys::CEF_API_VERSION_LAST;
use cef::*;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use parking_lot::{Mutex, RwLock};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HDC, HGDIOBJ, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::Threading::{
    GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetProcessInformation,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, IsIconic, IsWindowVisible, IsZoomed, SWP_NOMOVE, PW_RENDERFULLCONTENT, SW_HIDE, SW_MAXIMIZE, SW_RESTORE,
    SW_SHOWNA, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOZORDER, SetParent,
    SetWindowPos, ShowWindow, ShowWindowAsync, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_TABSTOP,
};

use self::extensions::{
    AronaExtSchemeHandlerFactory, StoredExtension, collect_startup_extension_dirs,
    inject_extension_content_scripts_for_url, is_native_cef_extension, load_profile_extensions,
    normalize_ext_dir_key, parse_unpacked_extension, profile_cache_dir,
    resolve_extension_for_hot_inject, save_profile_extensions,
};
use self::handlers::{AronaCefApp, AronaCefClient, AronaRequestContextHandler, run_init_script};
use crate::{
    ParentWindowHandle, RuntimeBrowserExtension, WebEngine, WebEvent, WebRect, WebViewConfig,
};

/// One long-lived worker that applies trailing resize bounds, so drag-resizing
/// never spawns an OS thread per flush.
fn resize_flush_tx() -> &'static std::sync::mpsc::Sender<(Arc<CefSharedState>, TabId)> {
    static TX: OnceLock<std::sync::mpsc::Sender<(Arc<CefSharedState>, TabId)>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<(Arc<CefSharedState>, TabId)>();
        std::thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                std::thread::sleep(std::time::Duration::from_millis(18));
                let mut jobs = vec![first];
                jobs.extend(rx.try_iter());
                for (shared, tab_id) in jobs {
                    let flush = {
                        let mut views = shared.views.lock();
                        views.get_mut(&tab_id).and_then(|live| {
                            live.resize_flush_scheduled = false;
                            let target = live.last_bounds?;
                            if live.last_applied_bounds == Some(target) {
                                return None;
                            }
                            let prev_visible = live
                                .last_applied_bounds
                                .map(|(r, vis)| vis && r.width > 0 && r.height > 0);
                            live.last_applied_bounds = Some(target);
                            live.last_resize_at = Some(std::time::Instant::now());
                            Some((live.browser.0.clone(), target, prev_visible))
                        })
                    };
                    if let Some((browser, (r, vis), prev_visible)) = flush
                        && let Some(host) = browser.host()
                    {
                        apply_browser_bounds(&host, r, vis, prev_visible);
                    }
                }
            }
        });
        tx
    })
}

static CEF_STARTUP_EXT_DIRS: OnceLock<Vec<String>> = OnceLock::new();
static CEF_STARTUP_EXT_KEYS: OnceLock<HashSet<String>> = OnceLock::new();
const _: () = {
    assert!(crate::page_menu_cmd::BACK == cef::sys::cef_menu_id_t::MENU_ID_BACK as i32);
    assert!(crate::page_menu_cmd::FORWARD == cef::sys::cef_menu_id_t::MENU_ID_FORWARD as i32);
    assert!(crate::page_menu_cmd::RELOAD == cef::sys::cef_menu_id_t::MENU_ID_RELOAD as i32);
    assert!(
        crate::page_menu_cmd::RELOAD_NOCACHE
            == cef::sys::cef_menu_id_t::MENU_ID_RELOAD_NOCACHE as i32
    );
    assert!(crate::page_menu_cmd::STOPLOAD == cef::sys::cef_menu_id_t::MENU_ID_STOPLOAD as i32);
    assert!(crate::page_menu_cmd::UNDO == cef::sys::cef_menu_id_t::MENU_ID_UNDO as i32);
    assert!(crate::page_menu_cmd::REDO == cef::sys::cef_menu_id_t::MENU_ID_REDO as i32);
    assert!(crate::page_menu_cmd::CUT == cef::sys::cef_menu_id_t::MENU_ID_CUT as i32);
    assert!(crate::page_menu_cmd::COPY == cef::sys::cef_menu_id_t::MENU_ID_COPY as i32);
    assert!(crate::page_menu_cmd::PASTE == cef::sys::cef_menu_id_t::MENU_ID_PASTE as i32);
    assert!(
        crate::page_menu_cmd::PASTE_MATCH_STYLE
            == cef::sys::cef_menu_id_t::MENU_ID_PASTE_MATCH_STYLE as i32
    );
    assert!(crate::page_menu_cmd::DELETE == cef::sys::cef_menu_id_t::MENU_ID_DELETE as i32);
    assert!(
        crate::page_menu_cmd::SELECT_ALL == cef::sys::cef_menu_id_t::MENU_ID_SELECT_ALL as i32
    );
    assert!(crate::page_menu_cmd::FIND == cef::sys::cef_menu_id_t::MENU_ID_FIND as i32);
    assert!(crate::page_menu_cmd::PRINT == cef::sys::cef_menu_id_t::MENU_ID_PRINT as i32);
    assert!(
        crate::page_menu_cmd::VIEW_SOURCE == cef::sys::cef_menu_id_t::MENU_ID_VIEW_SOURCE as i32
    );
};

/// Wrapper for CEF thread-safe ref-counted handles (`Browser`, `RequestContext`).
/// CEF explicitly documents that `CefBrowser`, `CefBrowserHost`, `CefFrame`, and
/// `CefRequestContext` methods may be called from any thread.
#[derive(Clone)]
struct SendSync<T>(T);
unsafe impl<T> Send for SendSync<T> {}
unsafe impl<T> Sync for SendSync<T> {}

// ============================================================================
// Subprocess Entrypoint & Render-Process V8 Bridge
// ============================================================================

/// Must be called at the very top of `main()` before initializing GPUI/Win32 UI.
///
/// If this process was spawned by CEF as a renderer/GPU/network/utility subprocess,
/// this executes the CEF subprocess loop and returns `Some(exit_code)` so `main()`
/// can immediately call `std::process::exit(exit_code)`.
/// Returns `None` in the main browser process.
pub fn try_run_cef_subprocess() -> Option<i32> {
    let _ = api_hash(CEF_API_VERSION_LAST, 0);
    let args = Args::new();
    let mut app = AronaCefApp::new();
    let code = execute_process(Some(args.as_main_args()), Some(&mut app), ptr::null_mut());
    if code >= 0 {
        Some(code)
    } else {
        None
    }
}

// ============================================================================
// Shared State & Per-View State
// ============================================================================

type SitePermissionRules = HashMap<String, HashMap<SitePermissionKind, PermissionDecision>>;

struct PendingView {
    parent_hwnd: Arc<AtomicIsize>,
    created_url: String,
    config: WebViewConfig,
    latest_bounds: Option<(WebRect, bool)>,
    pending_muted: bool,
    pending_zoom: Option<f64>,
}

struct LiveView {
    parent_hwnd: Arc<AtomicIsize>,
    profile_name: String,
    browser: SendSync<Browser>,
    init_script: Arc<RwLock<Arc<str>>>,
    current_host: Arc<RwLock<String>>,
    last_bounds: Option<(WebRect, bool)>,
    last_applied_bounds: Option<(WebRect, bool)>,
    last_resize_at: Option<std::time::Instant>,
    resize_flush_scheduled: bool,
}

struct PendingPageContextMenu {
    tab_id: TabId,
    callback: SendSync<RunContextMenuCallback>,
    browser: Option<SendSync<Browser>>,
    misspelled_word: String,
    spelling_suggestions: Vec<String>,
}

struct CefSharedState {
    user_data_dir: PathBuf,
    tx: flume::Sender<WebEvent>,
    adblock: Arc<RwLock<Arc<AdblockEngine>>>,
    site_permissions: Arc<RwLock<SitePermissionRules>>,
    pending: Mutex<HashMap<TabId, PendingView>>,
    views: Mutex<HashMap<TabId, LiveView>>,
    request_contexts: Mutex<HashMap<String, SendSync<RequestContext>>>,
    extensions: Arc<RwLock<HashMap<String, Arc<Vec<StoredExtension>>>>>,
    active_downloads: Mutex<HashMap<u32, (SendSync<DownloadItemCallback>, Instant)>>,
    next_ctx_menu_id: AtomicU64,
    pending_context_menus: Mutex<HashMap<u64, PendingPageContextMenu>>,
    /// Spell-check prefs (enabled, dictionary codes) applied to every request context.
    spellcheck: RwLock<(bool, Vec<String>)>,
}

/// Sets Chromium spell-check prefs on `ctx`; must run on the CEF UI thread.
fn apply_spellcheck_prefs(ctx: &RequestContext, enabled: bool, languages: &[String]) {
    if let Some(mut value) = value_create() {
        value.set_bool(enabled as i32);
        let _ = ctx.set_preference(
            Some(&CefString::from("browser.enable_spellchecking")),
            Some(&mut value),
            None,
        );
    }
    if let (Some(mut value), Some(mut list)) = (value_create(), list_value_create()) {
        for (i, lang) in languages.iter().enumerate() {
            list.set_string(i, Some(&CefString::from(lang.as_str())));
        }
        value.set_list(Some(&mut list));
        let _ = ctx.set_preference(
            Some(&CefString::from("spellcheck.dictionaries")),
            Some(&mut value),
            None,
        );
    }
}

wrap_task! {
    struct ApplySpellcheckTask {
        shared: Arc<CefSharedState>,
    }

    impl Task {
        fn execute(&self) {
            let (enabled, languages) = self.shared.spellcheck.read().clone();
            let mut contexts = Vec::new();
            if let Some(global) = request_context_get_global_context() {
                contexts.push(global);
            }
            contexts.extend(self.shared.request_contexts.lock().values().map(|c| c.0.clone()));
            contexts.extend(
                self.shared
                    .views
                    .lock()
                    .values()
                    .filter_map(|v| v.browser.0.host()?.request_context()),
            );
            for ctx in contexts {
                apply_spellcheck_prefs(&ctx, enabled, &languages);
            }
        }
    }
}

/// Writes `extensions.settings.<id>.user_scripts_enabled`, the pref behind Chromium's
/// "Allow user scripts" switch. Must run on the CEF UI thread.
fn write_user_scripts_pref(
    ctx: &RequestContext,
    extension_id: &str,
    allowed: bool,
) -> Result<(), String> {
    let pref = CefString::from("extensions.settings");
    let id = CefString::from(extension_id);
    let settings = ctx
        .preference(Some(&pref))
        .and_then(|v| v.dictionary())
        .and_then(|d| d.copy(0))
        .ok_or("Chromium's extension settings are not readable")?;
    let mut entry = settings
        .dictionary(Some(&id))
        .and_then(|d| d.copy(0))
        .ok_or("Chromium has no saved settings for this extension")?;
    entry.set_bool(Some(&CefString::from("user_scripts_enabled")), allowed as i32);
    settings.set_dictionary(Some(&id), Some(&mut entry));

    let mut settings = settings;
    let mut value = value_create().ok_or("could not create a preference value")?;
    value.set_dictionary(Some(&mut settings));
    let mut error = CefString::default();
    if ctx.set_preference(Some(&pref), Some(&mut value), Some(&mut error)) == 0 {
        return Err(format!("Chromium refused the change: {error}"));
    }
    Ok(())
}

wrap_task! {
    struct UserScriptsTask {
        shared: Arc<CefSharedState>,
        profile_name: String,
        extension_id: String,
        allowed: bool,
    }

    impl Task {
        fn execute(&self) {
            let error = match self.shared.get_or_create_context(&self.profile_name, false) {
                Some(ctx) => {
                    write_user_scripts_pref(&ctx, &self.extension_id, self.allowed).err()
                }
                None => Some("the browser profile is not ready".to_string()),
            };
            let _ = self.shared.tx.send(WebEvent::ExtensionUserScripts {
                profile_name: self.profile_name.clone(),
                extension_id: self.extension_id.clone(),
                allowed: self.allowed,
                error,
            });
        }
    }
}

impl CefSharedState {
    /// True when the tab's view is currently shown (last `set_bounds` was visible).
    pub(super) fn is_tab_visible(&self, tab_id: TabId) -> bool {
        self.views
            .lock()
            .get(&tab_id)
            .and_then(|v| v.last_bounds)
            .is_some_and(|(_, visible)| visible)
    }

    fn get_or_create_context(&self, profile_name: &str, incognito: bool) -> Option<RequestContext> {
        // Every context gets the ad-block handler for requests with no tab (service workers).
        let mut handler = AronaRequestContextHandler::new(Arc::clone(&self.adblock), self.tx.clone());
        if incognito {
            // Empty cache_path creates a pure in-memory incognito RequestContext.
            let settings = RequestContextSettings::default();
            return request_context_create_context(Some(&settings), Some(&mut handler));
        }

        {
            let guard = self.request_contexts.lock();
            if let Some(ctx) = guard.get(profile_name) {
                return Some(ctx.0.clone());
            }
        }

        // The Default profile shares CEF's global RequestContext storage (`profile_Default`)
        // so `--load-extension` and native `profile_Default/Extensions` run in the exact same
        // Chromium ExtensionRegistry as Default-profile tabs and extension windows. The global
        // context itself can't take a handler, so tabs use a shared context that carries one.
        if profile_name.eq_ignore_ascii_case("default")
            && let Some(mut global) = request_context_get_global_context()
        {
            let ctx = request_context_cef_create_context_shared(Some(&mut global), Some(&mut handler))
                .unwrap_or(global);
            self.request_contexts
                .lock()
                .insert(profile_name.to_owned(), SendSync(ctx.clone()));
            return Some(ctx);
        }

        let cache_dir = profile_cache_dir(&self.user_data_dir, profile_name);
        let _ = std::fs::create_dir_all(&cache_dir);
        let cache_str = cache_dir.to_string_lossy().into_owned();

        let settings = RequestContextSettings {
            cache_path: CefString::from(cache_str.as_str()),
            persist_session_cookies: 1,
            ..Default::default()
        };
        let ctx = request_context_create_context(Some(&settings), Some(&mut handler))?;
        let mut factory = AronaExtSchemeHandlerFactory::new(Arc::clone(&self.extensions));
        let _ = ctx.register_scheme_handler_factory(
            Some(&CefString::from("arona-ext")),
            None,
            Some(&mut factory),
        );
        self.request_contexts
            .lock()
            .insert(profile_name.to_owned(), SendSync(ctx.clone()));
        Some(ctx)
    }

    fn extensions_for_profile(&self, profile_name: &str) -> Arc<Vec<StoredExtension>> {
        {
            let guard = self.extensions.read();
            if let Some(list) = guard.get(profile_name) {
                return Arc::clone(list);
            }
        }
        let loaded = Arc::new(load_profile_extensions(&self.user_data_dir, profile_name));
        self.extensions
            .write()
            .insert(profile_name.to_owned(), Arc::clone(&loaded));
        loaded
    }
}

fn normalize_cookie_host(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.contains("://")
        && let Some(h) = extract_host(trimmed)
    {
        return h;
    }
    trimmed
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

wrap_task! {
    struct ClearSiteCookiesTask {
        host: String,
        shared: Arc<CefSharedState>,
    }

    impl Task {
        fn execute(&self) {
            let clean_host = normalize_cookie_host(&self.host);
            if clean_host.is_empty() {
                return;
            }
            let https_url = format!("https://{clean_host}/");
            let http_url = format!("http://{clean_host}/");

            let mut contexts = Vec::new();
            if let Some(global) = request_context_get_global_context() {
                contexts.push(global);
            }
            {
                let guard = self.shared.request_contexts.lock();
                for ctx in guard.values() {
                    contexts.push(ctx.0.clone());
                }
            }

            let https_cef = CefString::from(https_url.as_str());
            let http_cef = CefString::from(http_url.as_str());
            for ctx in contexts {
                if let Some(cm) = ctx.cookie_manager(None) {
                    let _ = cm.delete_cookies(Some(&https_cef), None, None);
                    let _ = cm.delete_cookies(Some(&http_cef), None, None);
                }
            }
        }
    }
}

// ============================================================================
// CefEngine (WebEngine implementation)
// ============================================================================

/// Pure Chromium (CEF) implementation of [`WebEngine`].
pub struct CefEngine {
    shared: Arc<CefSharedState>,
    rx: flume::Receiver<WebEvent>,
    env_ready: AtomicBool,
    initialized: AtomicBool,
    init_lock: Mutex<()>,
}

/// Pre-warms small, hot Chromium ICU/V8/UI asset files on a worker thread while GPUI opens the main window.
pub fn preload_cef_runtime_files() {
    // Warm OS file page cache only for the small 100%-hot assets (~11.7 MB total).
    // Never sequential-read ~280 MB `libcef.dll` or ~15 MB `resources.pak` (let Windows
    // demand-page only the sections actually touched), and never call LoadLibraryW here
    // (holding LdrpLoaderLock stalls GPUI's D3D11/DirectWrite loads on the main thread).
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for name in [
            "icudtl.dat",
            "v8_context_snapshot.bin",
            "chrome_100_percent.pak",
        ] {
            let path = dir.join(name);
            if let Ok(mut file) = std::fs::File::open(path) {
                let mut buf = [0u8; 262_144];
                while matches!(std::io::Read::read(&mut file, &mut buf), Ok(n) if n > 0) {}
            }
        }
    }
}

const OBSOLETE_CEF_TELEMETRY_DIRS: &[&str] = &[
    "segmentation_platform",
    "OptimizationGuideModelsManifest",
    "Safe Browsing",
    "JumpListIconsMostVisited",
];

fn remove_dir_quietly(path: &Path) {
    if !path.exists() {
        return;
    }
    if std::fs::remove_dir_all(path).is_ok() {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                remove_dir_quietly(&p);
            } else {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    let _ = std::fs::remove_dir(path);
}

/// Quietly removes unused Chromium telemetry/ML directories (and `DawnWebGPUCache`).
fn prune_obsolete_cef_dirs(user_data_dir: &Path) {
    for dir_name in OBSOLETE_CEF_TELEMETRY_DIRS {
        remove_dir_quietly(&user_data_dir.join(dir_name));
    }

    let Ok(entries) = std::fs::read_dir(user_data_dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("profile_") {
            continue;
        }
        let profile_dir = entry.path();
        for dir_name in OBSOLETE_CEF_TELEMETRY_DIRS {
            remove_dir_quietly(&profile_dir.join(dir_name));
        }
        remove_dir_quietly(&profile_dir.join("DawnWebGPUCache"));
    }
}

fn wait_for_cef_lock_release(user_data_dir: &Path) {
    let lockfile = user_data_dir.join("lockfile");
    if !lockfile.exists() {
        return;
    }
    for _ in 0..100 {
        match std::fs::OpenOptions::new().write(true).open(&lockfile) {
            Ok(_) => return,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    }
}

impl CefEngine {
    /// Creates a deferred [`CefEngine`] handle without blocking UI startup; call
    /// [`WebEngine::start_initialize`] after the first frame paints.
    pub fn new_deferred(user_data_dir: PathBuf, adblock: Arc<AdblockEngine>) -> Self {
        let (tx, rx) = flume::unbounded();
        let shared = Arc::new(CefSharedState {
            user_data_dir,
            tx,
            adblock: Arc::new(RwLock::new(adblock)),
            site_permissions: Arc::new(RwLock::new(HashMap::new())),
            pending: Mutex::new(HashMap::new()),
            views: Mutex::new(HashMap::new()),
            request_contexts: Mutex::new(HashMap::new()),
            extensions: Arc::new(RwLock::new(HashMap::new())),
            active_downloads: Mutex::new(HashMap::new()),
            next_ctx_menu_id: AtomicU64::new(1),
            pending_context_menus: Mutex::new(HashMap::new()),
            spellcheck: RwLock::new((true, vec!["en-US".to_owned()])),
        });
        Self {
            shared,
            rx,
            env_ready: AtomicBool::new(false),
            initialized: AtomicBool::new(false),
            init_lock: Mutex::new(()),
        }
    }

    /// Initializes the Chromium (CEF) runtime once on the application thread.
    pub fn ensure_initialized(&self) {
        if self.initialized.load(Ordering::Acquire) {
            return;
        }
        let _guard = self.init_lock.lock();
        if self.initialized.load(Ordering::Acquire) {
            return;
        }

        let init_started = std::time::Instant::now();
        let user_data_dir = &self.shared.user_data_dir;
        let _ = std::fs::create_dir_all(user_data_dir);
        // Align CEF's global RequestContext cache_path with `profile_Default` so `--load-extension`
        // and native Chromium extensions share the exact same profile as Default-profile tabs.
        let default_cache = profile_cache_dir(user_data_dir, "Default");
        let _ = std::fs::create_dir_all(&default_cache);

        let (startup_ext_dirs, startup_ext_keys) = collect_startup_extension_dirs(user_data_dir);
        let _ = CEF_STARTUP_EXT_DIRS.set(startup_ext_dirs);
        let _ = CEF_STARTUP_EXT_KEYS.set(startup_ext_keys);

        let _ = api_hash(CEF_API_VERSION_LAST, 0);
        let args = Args::new();
        let mut app = AronaCefApp::new();

        let root_str = user_data_dir.to_string_lossy().into_owned();
        let cache_str = default_cache.to_string_lossy().into_owned();
        let exe_str = std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();

        let mut settings = Settings {
            no_sandbox: 1,
            // Ignore Chromium/CEF switches on Arona's own command line (file/URL associations
            // pass outside input); Arona's switches come from `on_before_command_line_processing`.
            command_line_args_disabled: 1,
            multi_threaded_message_loop: 1,
            root_cache_path: CefString::from(root_str.as_str()),
            cache_path: CefString::from(cache_str.as_str()),
            persist_session_cookies: 1,
            log_severity: LogSeverity::WARNING,
            background_color: 0xFF12_1216,
            ..Default::default()
        };
        if !exe_str.is_empty() {
            settings.browser_subprocess_path = CefString::from(exe_str.as_str());
        }

        // Wait briefly if a just-exited instance's subprocesses are still releasing Chromium's lockfile.
        wait_for_cef_lock_release(user_data_dir);

        let ok = initialize(
            Some(args.as_main_args()),
            Some(&settings),
            Some(&mut app),
            ptr::null_mut(),
        ) != 0;

        self.env_ready.store(ok, Ordering::Release);
        self.initialized.store(true, Ordering::Release);
        tracing::info!(
            elapsed_ms = init_started.elapsed().as_millis() as u64,
            ok,
            "CEF initialize finished"
        );

        if ok {
            let mut ext_factory =
                AronaExtSchemeHandlerFactory::new(Arc::clone(&self.shared.extensions));
            let _ = register_scheme_handler_factory(
                Some(&CefString::from("arona-ext")),
                None,
                Some(&mut ext_factory),
            );
            let prune_dir = user_data_dir.clone();
            std::thread::spawn(move || {
                prune_obsolete_cef_dirs(&prune_dir);
            });
            let _ = self.shared.tx.send(WebEvent::EnvironmentReady);
        } else {
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            let runtime_missing = exe_dir.as_ref().is_some_and(|dir| {
                !dir.join("libcef.dll").is_file() || !dir.join("resources.pak").is_file()
            });
            let err_msg = if runtime_missing {
                "CEF initialize() failed — verify libcef.dll and resources.pak are beside arona.exe"
            } else if user_data_dir.join("lockfile").exists() {
                "CEF initialize() failed — profile cache is locked by another running Arona process"
            } else {
                "CEF initialize() failed — Chromium startup failed (check AppData\\Local\\arc-gpui\\cef\\chrome_debug.log)"
            };
            let _ = self.shared.tx.send(WebEvent::EnvironmentError(err_msg.to_owned()));
        }
    }

    fn show_devtools_for(&self, tab_id: TabId, inspect_at: Option<cef::Point>) {
        let target = {
            let views = self.shared.views.lock();
            views.get(&tab_id).map(|live| {
                (
                    live.browser.0.clone(),
                    live.parent_hwnd.load(Ordering::Acquire),
                )
            })
        };
        if let Some((browser, parent_raw)) = target
            && let Some(host) = browser.host()
        {
            let win_info = WindowInfo::default().set_as_popup(
                cef::sys::HWND(parent_raw as _),
                "Arona DevTools",
            );
            let settings = BrowserSettings::default();
            host.show_dev_tools(Some(&win_info), None, Some(&settings), inspect_at.as_ref());
        }
    }
}

impl Drop for CefEngine {
    fn drop(&mut self) {
        if !self.initialized.swap(false, Ordering::SeqCst) {
            return;
        }
        let pending_menus: Vec<PendingPageContextMenu> = self
            .shared
            .pending_context_menus
            .lock()
            .drain()
            .map(|(_, entry)| entry)
            .collect();
        for entry in pending_menus {
            entry.callback.0.cancel();
        }
        let browsers: Vec<SendSync<Browser>> = {
            let guard = self.shared.views.lock();
            guard.values().map(|v| SendSync(v.browser.0.clone())).collect()
        };
        self.shared.pending.lock().clear();

        for b in &browsers {
            if let Some(host) = b.0.host() {
                host.close_browser(1);
            }
        }
        drop(browsers);

        // Wait for CEF's UI thread to run `on_before_close` and remove views before `shutdown()`.
        let deadline = Instant::now() + Duration::from_millis(250);
        while !self.shared.views.lock().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.shared.views.lock().clear();
        self.shared.active_downloads.lock().clear();
        self.shared.request_contexts.lock().clear();
        shutdown();
    }
}

impl WebEngine for CefEngine {
    fn backend_name(&self) -> &'static str {
        "CEF (Chromium)"
    }

    fn event_receiver(&self) -> flume::Receiver<WebEvent> {
        self.rx.clone()
    }

    fn is_environment_ready(&self) -> bool {
        self.env_ready.load(Ordering::Acquire)
    }

    fn start_initialize(&self) {
        self.ensure_initialized();
    }

    fn create_view(&self, parent: ParentWindowHandle, config: WebViewConfig) -> Result<(), String> {
        if !self.is_environment_ready() {
            return Err("CEF runtime is not initialized".to_owned());
        }
        let parent_hwnd = match parent {
            ParentWindowHandle::Win32(raw) if raw != 0 => raw,
            _ => return Err("invalid Win32 parent HWND".to_owned()),
        };
        let tab_id = config.tab_id;
        if self.has_view(tab_id) {
            return Ok(());
        }

        let initial_url = config.initial_url.clone();
        let profile_name = config.profile_name.clone();
        let incognito = config.incognito;
        let bg_rgb = config.bg_rgb;
        let init_script = Arc::new(RwLock::new(Arc::<str>::from(config.init_script.as_str())));
        let current_host = Arc::new(RwLock::new(
            extract_host(&initial_url).unwrap_or_default(),
        ));
        let parent_hwnd_arc = Arc::new(AtomicIsize::new(parent_hwnd));

        self.shared.pending.lock().insert(
            tab_id,
            PendingView {
                parent_hwnd: Arc::clone(&parent_hwnd_arc),
                created_url: initial_url.clone(),
                config,
                latest_bounds: None,
                pending_muted: false,
                pending_zoom: None,
            },
        );

        let mut window_info = WindowInfo::default().set_as_child(
            cef::sys::HWND(parent_hwnd as _),
            &Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
        );
        // Start hidden until GPUI calls set_bounds(..., visible = true) so tabs never flash at 0,0.
        window_info.style = (WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_TABSTOP).0;
        window_info.runtime_style = RuntimeStyle::ALLOY;

        let browser_settings = BrowserSettings {
            background_color: 0xFF00_0000 | (bg_rgb & 0x00FF_FFFF),
            ..Default::default()
        };

        let mut client = AronaCefClient::new(
            tab_id,
            parent_hwnd,
            parent_hwnd_arc,
            profile_name.clone(),
            init_script,
            current_host,
            Arc::new(Mutex::new(None)),
            Arc::default(),
            Arc::clone(&self.shared),
        );

        let mut req_ctx = self.shared.get_or_create_context(&profile_name, incognito);
        let url_cef = CefString::from(initial_url.as_str());
        let created = browser_host_create_browser(
            Some(&window_info),
            Some(&mut client),
            Some(&url_cef),
            Some(&browser_settings),
            None,
            req_ctx.as_mut(),
        );

        if created == 0 {
            self.shared.pending.lock().remove(&tab_id);
            return Err("cef_browser_host_create_browser returned 0".to_owned());
        }
        Ok(())
    }

    fn navigate(&self, tab_id: TabId, url: &str) {
        if let Some(live) = self.shared.views.lock().get(&tab_id) {
            if let Some(host) = extract_host(url) {
                *live.current_host.write() = host;
            }
            if let Some(frame) = live.browser.0.main_frame() {
                frame.load_url(Some(&CefString::from(url)));
            }
            return;
        }
        if let Some(pending) = self.shared.pending.lock().get_mut(&tab_id) {
            pending.config.initial_url = url.to_owned();
        }
    }

    fn go_back(&self, tab_id: TabId) {
        if let Some(live) = self.shared.views.lock().get(&tab_id) {
            live.browser.0.go_back();
        }
    }

    fn go_forward(&self, tab_id: TabId) {
        if let Some(live) = self.shared.views.lock().get(&tab_id) {
            live.browser.0.go_forward();
        }
    }

    fn can_go_back(&self, tab_id: TabId) -> bool {
        self.shared
            .views
            .lock()
            .get(&tab_id)
            .is_some_and(|live| live.browser.0.can_go_back() != 0)
    }

    fn can_go_forward(&self, tab_id: TabId) -> bool {
        self.shared
            .views
            .lock()
            .get(&tab_id)
            .is_some_and(|live| live.browser.0.can_go_forward() != 0)
    }

    fn reload(&self, tab_id: TabId) {
        if let Some(live) = self.shared.views.lock().get(&tab_id) {
            live.browser.0.reload();
        }
    }

    fn set_bounds(&self, tab_id: TabId, rect: WebRect, visible: bool) {
        enum Action {
            ApplyNow {
                browser: Browser,
                prev_visible: Option<bool>,
            },
            ScheduleFlush,
            None,
        }
        let now = std::time::Instant::now();
        let action = {
            let mut views = self.shared.views.lock();
            if let Some(live) = views.get_mut(&tab_id) {
                if live.last_bounds == Some((rect, visible)) {
                    return;
                }
                live.last_bounds = Some((rect, visible));

                let is_visible = visible && rect.width > 0 && rect.height > 0;
                let prev_applied = live.last_applied_bounds;
                let prev_visible = prev_applied.map(|(r, vis)| vis && r.width > 0 && r.height > 0);
                let visibility_changed = prev_visible != Some(is_visible);
                let size_changed = prev_applied.is_none_or(|(r, _)| {
                    r.width != rect.width || r.height != rect.height
                });
                let due = (crate::LIVE_RESIZE.load(Ordering::Relaxed)
                    && !crate::RESIZE_SLOW.load(Ordering::Relaxed))
                    || live
                    .last_resize_at
                    .is_none_or(|t| now.duration_since(t) >= std::time::Duration::from_millis(16));

                if visibility_changed || !size_changed || !is_visible || due {
                    live.last_applied_bounds = Some((rect, visible));
                    if size_changed {
                        live.last_resize_at = Some(now);
                    }
                    Action::ApplyNow {
                        browser: live.browser.0.clone(),
                        prev_visible,
                    }
                } else if !live.resize_flush_scheduled {
                    live.resize_flush_scheduled = true;
                    Action::ScheduleFlush
                } else {
                    Action::None
                }
            } else {
                Action::None
            }
        };

        match action {
            Action::ApplyNow {
                browser,
                prev_visible,
            } => {
                if let Some(host) = browser.host() {
                    apply_browser_bounds(&host, rect, visible, prev_visible);
                }
                if visible && prev_visible != Some(true) {
                    black_tab::watch(&self.shared, tab_id, black_tab::Trigger::Shown);
                }
                return;
            }
            Action::ScheduleFlush => {
                resize_flush_tx().send((Arc::clone(&self.shared), tab_id)).ok();
                return;
            }
            Action::None => {
                if self.shared.views.lock().contains_key(&tab_id) {
                    return;
                }
            }
        }
        if let Some(pending) = self.shared.pending.lock().get_mut(&tab_id) {
            pending.latest_bounds = Some((rect, visible));
        }
    }

    fn focus_view(&self, tab_id: TabId) {
        if let Some(live) = self.shared.views.lock().get(&tab_id)
            && let Some(host) = live.browser.0.host()
        {
            host.set_focus(1);
        }
    }

    fn toggle_maximize(&self, parent: ParentWindowHandle) {
        let ParentWindowHandle::Win32(raw) = parent else { return };
        if raw != 0 {
            let hwnd = HWND(raw as *mut core::ffi::c_void);
            unsafe {
                let cmd = if IsZoomed(hwnd).as_bool() {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                };
                let _ = ShowWindowAsync(hwnd, cmd);
            }
        }
    }

    fn is_parent_minimized(&self, parent: ParentWindowHandle) -> bool {
        let ParentWindowHandle::Win32(raw) = parent else { return false };
        if raw != 0 {
            return unsafe { IsIconic(HWND(raw as *mut core::ffi::c_void)).as_bool() };
        }
        false
    }

    fn set_window_hidden(&self, hidden: bool) {
        let targets: Vec<(Browser, bool)> = {
            let views = self.shared.views.lock();
            views
                .values()
                .map(|live| {
                    let should_show = !hidden
                        && live
                            .last_bounds
                            .is_some_and(|(r, vis)| vis && r.width > 0 && r.height > 0);
                    (live.browser.0.clone(), should_show)
                })
                .collect()
        };
        for (browser, should_show) in targets {
            if let Some(host) = browser.host() {
                host.was_hidden(i32::from(!should_show));
            }
        }
    }

    fn reparent_view(&self, tab_id: TabId, new_parent: ParentWindowHandle) {
        let ParentWindowHandle::Win32(new_raw) = new_parent else { return };
        if new_raw == 0 {
            return;
        }

        let child_raw_opt = {
            let mut views = self.shared.views.lock();
            if let Some(live) = views.get_mut(&tab_id) {
                if live.parent_hwnd.load(Ordering::Acquire) == new_raw {
                    return;
                }
                live.parent_hwnd.store(new_raw, Ordering::Release);
                live.last_bounds = None;
                live.browser.0.host().map(|h| h.window_handle().0 as isize)
            } else {
                drop(views);
                if let Some(pending) = self.shared.pending.lock().get_mut(&tab_id) {
                    pending.parent_hwnd.store(new_raw, Ordering::Release);
                }
                return;
            }
        };

        if let Some(child_raw) = child_raw_opt
            && child_raw != 0
        {
            let child_hwnd = HWND(child_raw as *mut core::ffi::c_void);
            let new_parent_hwnd = HWND(new_raw as *mut core::ffi::c_void);
            unsafe {
                let _ = SetParent(child_hwnd, Some(new_parent_hwnd));
            }
        }
    }

    fn set_window_hidden_for(&self, parent: ParentWindowHandle, hidden: bool) {
        let ParentWindowHandle::Win32(parent_raw) = parent else { return };
        if parent_raw == 0 {
            return;
        }
        let targets: Vec<(Browser, bool)> = {
            let views = self.shared.views.lock();
            views
                .values()
                .filter(|live| live.parent_hwnd.load(Ordering::Acquire) == parent_raw)
                .map(|live| {
                    let should_show = !hidden
                        && live
                            .last_bounds
                            .is_some_and(|(r, vis)| vis && r.width > 0 && r.height > 0);
                    (live.browser.0.clone(), should_show)
                })
                .collect()
        };
        for (browser, should_show) in targets {
            if let Some(host) = browser.host() {
                host.was_hidden(i32::from(!should_show));
                let raw_hwnd = host.window_handle().0;
                if !raw_hwnd.is_null() {
                    let hwnd = HWND(raw_hwnd.cast());
                    unsafe {
                        let _ = ShowWindowAsync(hwnd, if should_show { SW_SHOWNA } else { SW_HIDE });
                    }
                }
                if should_show {
                    host.was_resized();
                }
            }
        }
    }

    fn update_site_permissions(&self, rules: SitePermissionRules) {
        let normalized = rules
            .into_iter()
            .filter_map(|(host, map)| {
                let norm = host.trim().to_ascii_lowercase();
                (!norm.is_empty()).then_some((norm, map))
            })
            .collect();
        *self.shared.site_permissions.write() = normalized;
    }

    fn clear_site_cookies(&self, host: &str) {
        if host.trim().is_empty() {
            return;
        }
        let mut task = ClearSiteCookiesTask::new(host.to_owned(), Arc::clone(&self.shared));
        let _ = post_task(ThreadId::UI, Some(&mut task));
    }

    fn capture_view_png(&self, tab_id: TabId, dest_path: &Path) -> Result<PathBuf, String> {
        let raw_hwnd = {
            let views = self.shared.views.lock();
            let Some(live) = views.get(&tab_id) else {
                return Err("Tab has no live browser view to capture".to_owned());
            };
            let Some(host) = live.browser.0.host() else {
                return Err("Browser host is unavailable".to_owned());
            };
            host.window_handle().0 as isize
        };
        if raw_hwnd == 0 {
            return Err("Browser view has no native window handle".to_owned());
        }

        let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
        let (width, height, rgba) = capture_hwnd_rgba(hwnd)?;
        let png_bytes = encode_rgba_png(width, height, &rgba)?;

        if let Some(parent) = dest_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create screenshot directory: {e}"))?;
        }
        std::fs::write(dest_path, &png_bytes)
            .map_err(|e| format!("Failed to write PNG screenshot: {e}"))?;
        Ok(dest_path.to_path_buf())
    }

    fn hot_inject_extension(&self, profile_name: &str, extension_id: &str) {
        let Some(ext) = resolve_extension_for_hot_inject(
            &self.shared.user_data_dir,
            &self.shared.extensions,
            profile_name,
            extension_id,
        ) else {
            return;
        };
        if ext.content_scripts.is_empty() {
            return;
        }

        let targets: Vec<SendSync<Browser>> = {
            let views = self.shared.views.lock();
            views
                .values()
                .filter(|v| v.profile_name.eq_ignore_ascii_case(profile_name))
                .map(|v| SendSync(v.browser.0.clone()))
                .collect()
        };

        for browser in targets {
            if let Some(frame) = browser.0.main_frame() {
                let url = cef_userfree_to_string(&frame.url());
                if url.starts_with("http://") || url.starts_with("https://") {
                    inject_extension_content_scripts_for_url(&frame, &url, &ext);
                }
            }
        }
    }

    fn set_background_power_mode(&self, background: bool) {
        // Windows' automatic Efficiency mode is opted out of (see `apply_efficiency`); we only
        // trim memory when backgrounded.
        if background {
            trim_working_sets();
        }
    }

    fn set_efficiency_mode(&self, mode: Option<bool>) {
        use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
        // 0 = off, 1 = on, 2 = Windows decides.
        static MODE: AtomicU8 = AtomicU8::new(0);
        static WATCHER: AtomicBool = AtomicBool::new(false);
        let enc = |m: Option<bool>| match m { Some(false) => 0, Some(true) => 1, None => 2 };
        let dec = |v: u8| match v { 0 => Some(false), 1 => Some(true), _ => None };
        MODE.store(enc(mode), Ordering::Relaxed);
        apply_efficiency(mode);
        // New renderers appear as tabs open; re-apply every few seconds (also when turning off,
        // so Windows never auto-throttles them).
        if !WATCHER.swap(true, Ordering::AcqRel) {
            std::thread::spawn(move || loop {
                // Poll fast only while efficiency is on; when off it just re-opts-out new renderers.
                let m = dec(MODE.load(Ordering::Relaxed));
                std::thread::sleep(std::time::Duration::from_secs(if m == Some(true) { 5 } else { 30 }));
                let m = dec(MODE.load(Ordering::Relaxed));
                if m.is_some() { apply_efficiency(m); }
            });
        }
    }

    fn cancel_download(&self, cef_id: u32) {
        let cb = self
            .shared
            .active_downloads
            .lock()
            .remove(&cef_id)
            .map(|(cb, _)| cb);
        if let Some(cb) = cb {
            cb.0.cancel();
        }
    }

    fn pause_download(&self, cef_id: u32) {
        let cb = self
            .shared
            .active_downloads
            .lock()
            .get(&cef_id)
            .map(|(cb, _)| cb.0.clone());
        if let Some(cb) = cb {
            cb.pause();
        }
    }

    fn resume_download(&self, cef_id: u32) {
        let cb = self
            .shared
            .active_downloads
            .lock()
            .get(&cef_id)
            .map(|(cb, _)| cb.0.clone());
        if let Some(cb) = cb {
            cb.resume();
        }
    }

    fn print_page(&self, tab_id: TabId) {
        if let Some(live) = self.shared.views.lock().get(&tab_id)
            && let Some(host) = live.browser.0.host()
        {
            host.print();
        }
    }

    fn exit_fullscreen(&self, tab_id: TabId) {
        if let Some(live) = self.shared.views.lock().get(&tab_id)
            && let Some(host) = live.browser.0.host()
            && host.is_fullscreen() != 0
        {
            host.exit_fullscreen(1);
        }
    }

    fn run_page_context_menu_command(&self, request_id: u64, command_id: i32) {
        let entry = self.shared.pending_context_menus.lock().remove(&request_id);
        let Some(entry) = entry else {
            return;
        };
        let spell_idx = command_id - crate::page_menu_cmd::SPELLCHECK_SUGGESTION_0;
        let spell_word = if (0..5).contains(&spell_idx) {
            entry.spelling_suggestions.get(spell_idx as usize).cloned()
        } else if command_id == crate::page_menu_cmd::ADD_TO_DICTIONARY {
            Some(entry.misspelled_word.clone())
        } else {
            None
        };
        match (spell_word, entry.browser.as_ref().and_then(|b| b.0.host())) {
            (Some(word), Some(host)) => {
                let word = CefString::from(word.as_str());
                if command_id == crate::page_menu_cmd::ADD_TO_DICTIONARY {
                    host.add_word_to_dictionary(Some(&word));
                } else {
                    host.replace_misspelling(Some(&word));
                }
                entry.callback.0.cancel();
            }
            _ => entry.callback.0.cont(
                command_id,
                EventFlags::from(cef::sys::cef_event_flags_t::EVENTFLAG_NONE),
            ),
        }
    }

    fn set_spellcheck(&self, enabled: bool, languages: Vec<String>) {
        *self.shared.spellcheck.write() = (enabled, languages);
        let mut task = ApplySpellcheckTask::new(Arc::clone(&self.shared));
        let _ = post_task(ThreadId::UI, Some(&mut task));
    }

    fn set_extension_user_scripts(&self, profile: &str, extension_id: &str, allowed: bool) {
        let mut task = UserScriptsTask::new(
            Arc::clone(&self.shared),
            profile.to_string(),
            extension_id.to_string(),
            allowed,
        );
        let _ = post_task(ThreadId::UI, Some(&mut task));
    }

    fn dismiss_page_context_menu(&self, request_id: u64) {
        let entry = self.shared.pending_context_menus.lock().remove(&request_id);
        if let Some(entry) = entry {
            entry.callback.0.cancel();
        }
    }

    fn inspect_element_at(&self, tab_id: TabId, x: i32, y: i32) {
        self.show_devtools_for(tab_id, Some(cef::Point { x, y }));
    }

    fn start_download_url(&self, tab_id: TabId, url: &str) {
        if url.is_empty() {
            return;
        }
        let browser_opt = self
            .shared
            .views
            .lock()
            .get(&tab_id)
            .map(|live| live.browser.0.clone());
        if let Some(browser) = browser_opt
            && let Some(host) = browser.host()
        {
            host.start_download(Some(&CefString::from(url)));
        }
    }

    fn set_muted(&self, tab_id: TabId, muted: bool) {
        if let Some(live) = self.shared.views.lock().get(&tab_id) {
            if let Some(host) = live.browser.0.host() {
                host.set_audio_muted(i32::from(muted));
            }
            return;
        }
        if let Some(pending) = self.shared.pending.lock().get_mut(&tab_id) {
            pending.pending_muted = muted;
        }
    }

    fn set_zoom(&self, tab_id: TabId, factor: f64) {
        let clamped = factor.clamp(0.25, 4.0);
        if let Some(live) = self.shared.views.lock().get(&tab_id) {
            if let Some(host) = live.browser.0.host() {
                host.set_zoom_level(zoom_factor_to_cef_level(clamped));
            }
            return;
        }
        if let Some(pending) = self.shared.pending.lock().get_mut(&tab_id) {
            pending.pending_zoom = Some(clamped);
        }
    }

    fn execute_script(&self, tab_id: TabId, js: &str) {
        if let Some(live) = self.shared.views.lock().get(&tab_id)
            && let Some(frame) = live.browser.0.main_frame()
        {
            let url = cef_userfree_to_string(&frame.url());
            frame.execute_java_script(
                Some(&CefString::from(js)),
                Some(&CefString::from(url.as_str())),
                0,
            );
        }
    }

    fn update_init_script(&self, tab_id: TabId, js: &str) {
        if let Some(live) = self.shared.views.lock().get(&tab_id) {
            *live.init_script.write() = Arc::from(js);
            if let Some(frame) = live.browser.0.main_frame() {
                let url = cef_userfree_to_string(&frame.url());
                run_init_script(&frame, &url, js);
            }
            return;
        }
        if let Some(pending) = self.shared.pending.lock().get_mut(&tab_id) {
            pending.config.init_script = js.to_owned();
        }
    }

    fn open_devtools(&self, tab_id: TabId) {
        self.show_devtools_for(tab_id, None);
    }

    fn find_in_page(&self, tab_id: TabId, query: &str, forward: bool) {
        if let Some(live) = self.shared.views.lock().get(&tab_id)
            && let Some(host) = live.browser.0.host()
        {
            if query.is_empty() {
                host.stop_finding(1);
            } else {
                host.find(
                    Some(&CefString::from(query)),
                    i32::from(forward),
                    0,
                    1,
                );
            }
        }
    }

    fn clear_find(&self, tab_id: TabId) {
        if let Some(live) = self.shared.views.lock().get(&tab_id)
            && let Some(host) = live.browser.0.host()
        {
            host.stop_finding(1);
        }
    }

    fn close_view(&self, tab_id: TabId) {
        self.shared.pending.lock().remove(&tab_id);
        let live_opt = self.shared.views.lock().remove(&tab_id);
        if let Some(live) = live_opt
            && let Some(host) = live.browser.0.host()
        {
            apply_browser_bounds(&host, WebRect::default(), false, None);
            host.close_browser(1);
        }
    }

    fn update_adblock(&self, engine: Arc<AdblockEngine>) {
        *self.shared.adblock.write() = engine;
    }

    fn has_view(&self, tab_id: TabId) -> bool {
        self.shared.views.lock().contains_key(&tab_id)
            || self.shared.pending.lock().contains_key(&tab_id)
    }

    fn is_view_live(&self, tab_id: TabId) -> bool {
        self.shared.views.lock().contains_key(&tab_id)
    }

    fn list_extensions(&self, profile_name: &str) {
        let exts = self.shared.extensions_for_profile(profile_name);
        let snapshots = exts
            .iter()
            .map(|e| RuntimeBrowserExtension {
                id: e.id.clone(),
                name: e.name.clone(),
                is_enabled: e.enabled,
                folder_path: (!e.folder_path.is_empty()).then(|| e.folder_path.clone()),
            })
            .collect();
        let _ = self.shared.tx.send(WebEvent::ExtensionsSynced {
            profile_name: profile_name.to_owned(),
            extensions: snapshots,
        });
    }

    fn add_extension(&self, profile_name: &str, folder_path: &str) {
        let folder_key = normalize_ext_dir_key(Path::new(folder_path));
        let mut exts = (*self.shared.extensions_for_profile(profile_name)).clone();
        if exts
            .iter()
            .any(|e| e.enabled && e.dir_key == folder_key)
        {
            return;
        }
        match parse_unpacked_extension(folder_path) {
            Ok(ext) => {
                let snapshot = RuntimeBrowserExtension {
                    id: ext.id.clone(),
                    name: ext.name.clone(),
                    is_enabled: ext.enabled,
                    folder_path: Some(ext.folder_path.clone()),
                };
                exts.retain(|e| e.id != ext.id);
                exts.push(ext);
                save_profile_extensions(&self.shared.user_data_dir, profile_name, &exts);
                self.shared
                    .extensions
                    .write()
                    .insert(profile_name.to_owned(), Arc::new(exts));
                let _ = self.shared.tx.send(WebEvent::ExtensionAdded {
                    profile_name: profile_name.to_owned(),
                    folder_path: folder_path.to_owned(),
                    extension: snapshot,
                });
            }
            Err(message) => {
                let _ = self.shared.tx.send(WebEvent::ExtensionError {
                    profile_name: profile_name.to_owned(),
                    message,
                });
            }
        }
    }

    fn set_extension_enabled(&self, profile_name: &str, extension_id: &str, enabled: bool) {
        let mut exts = (*self.shared.extensions_for_profile(profile_name)).clone();
        if let Some(entry) = exts.iter_mut().find(|e| e.id == extension_id) {
            entry.enabled = enabled;
            save_profile_extensions(&self.shared.user_data_dir, profile_name, &exts);
            self.shared
                .extensions
                .write()
                .insert(profile_name.to_owned(), Arc::new(exts));
            let _ = self.shared.tx.send(WebEvent::ExtensionToggled {
                profile_name: profile_name.to_owned(),
                extension_id: extension_id.to_owned(),
                enabled,
            });
        } else {
            let _ = self.shared.tx.send(WebEvent::ExtensionError {
                profile_name: profile_name.to_owned(),
                message: format!("Extension '{extension_id}' not found in profile"),
            });
        }
    }

    fn remove_extension(&self, profile_name: &str, extension_id: &str) {
        let mut exts = (*self.shared.extensions_for_profile(profile_name)).clone();
        let removed_paths: Vec<String> = exts
            .iter()
            .filter(|e| e.id == extension_id)
            .map(|e| e.folder_path.clone())
            .collect();
        let before = exts.len();
        exts.retain(|e| e.id != extension_id);
        if exts.len() < before {
            // Also clean up any native CEF `Extensions/<id>` directory if this extension lived there.
            for folder in removed_paths {
                let p = Path::new(&folder);
                if let Some(id_dir) = p.parent()
                    && id_dir.starts_with(&self.shared.user_data_dir)
                    && id_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case(extension_id))
                {
                    let _ = std::fs::remove_dir_all(id_dir);
                }
            }
            save_profile_extensions(&self.shared.user_data_dir, profile_name, &exts);
            self.shared
                .extensions
                .write()
                .insert(profile_name.to_owned(), Arc::new(exts));
            let _ = self.shared.tx.send(WebEvent::ExtensionRemoved {
                profile_name: profile_name.to_owned(),
                extension_id: extension_id.to_owned(),
            });
        } else {
            let _ = self.shared.tx.send(WebEvent::ExtensionError {
                profile_name: profile_name.to_owned(),
                message: format!("Extension '{extension_id}' not found in profile"),
            });
        }
    }

    fn is_extension_loaded_in_runtime(&self, profile_name: &str, extension_id: &str) -> bool {
        if !profile_name.eq_ignore_ascii_case("default") {
            return false;
        }
        let exts = self.shared.extensions_for_profile(profile_name);
        exts.iter()
            .find(|e| e.id.eq_ignore_ascii_case(extension_id))
            .is_some_and(is_native_cef_extension)
    }
}

// ============================================================================
// Helpers
// ============================================================================

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetProcessWorkingSetSize(h_process: *mut std::ffi::c_void, min_size: usize, max_size: usize) -> i32;
}

/// Ask Windows to trim unused pages from this process and every child it spawned (Chromium
/// renderers, GPU, utility). The pages fault back in on demand, so it only lowers idle RAM.
/// `Some(true)`: EcoQoS + idle priority (Windows "Efficiency mode"). `Some(false)`: explicit opt-out so
/// Windows never throttles Arona or its Chromium children on its own. `None`: hand control back to
/// Windows (clears our override, normal priority).
fn apply_efficiency(mode: Option<bool>) {
    let on = mode == Some(true);
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess,
        PROCESS_SET_INFORMATION, SetPriorityClass,
    };
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: if mode.is_some() { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    let prio = if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS };
    let apply = |h: windows::Win32::Foundation::HANDLE| unsafe {
        let _ = SetProcessInformation(
            h,
            ProcessPowerThrottling,
            (&state as *const PROCESS_POWER_THROTTLING_STATE).cast(),
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
        let _ = SetPriorityClass(h, prio);
    };
    unsafe {
        let me = GetCurrentProcessId();
        apply(GetCurrentProcess());
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut entry).is_ok();
        while ok {
            if entry.th32ParentProcessID == me
                && let Ok(h) = OpenProcess(PROCESS_SET_INFORMATION, false, entry.th32ProcessID)
            {
                apply(h);
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
            ok = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
    }
}

fn trim_working_sets() {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
    };
    unsafe {
        let me = GetCurrentProcessId();
        let _ = SetProcessWorkingSetSize(GetCurrentProcess().0, usize::MAX, usize::MAX);
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut entry).is_ok();
        while ok {
            if entry.th32ParentProcessID == me
                && let Ok(h) = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, false, entry.th32ProcessID)
            {
                let _ = SetProcessWorkingSetSize(h.0, usize::MAX, usize::MAX);
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
            ok = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
    }
}

fn apply_browser_bounds(
    host: &BrowserHost,
    rect: WebRect,
    visible: bool,
    prev_visible: Option<bool>,
) {
    let raw_hwnd = host.window_handle().0;
    if raw_hwnd.is_null() {
        return;
    }
    let started = Instant::now();
    let is_visible = visible && rect.width > 0 && rect.height > 0;
    let visibility_changed = prev_visible != Some(is_visible);
    let hwnd = HWND(raw_hwnd.cast());
    unsafe {
        if is_visible {
            // Apply size synchronously on visibility transitions so was_hidden(0)/was_resized()
            // never race ahead of a 1x1 hidden HWND; keep async during continuous drag-resizes.
            let mut flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS;
            if !visibility_changed {
                flags |= SWP_ASYNCWINDOWPOS;
            }
            let _ = SetWindowPos(hwnd, None, rect.x, rect.y, rect.width, rect.height, flags);
            if visibility_changed {
                let _ = ShowWindow(hwnd, SW_SHOWNA);
            }
        } else if visibility_changed {
            let _ = ShowWindowAsync(hwnd, SW_HIDE);
        }
    }
    // Notify Chromium's compositor only on visibility transitions so animations skip redundant IPC.
    if visibility_changed {
        host.was_hidden(i32::from(!is_visible));
    }
    // Heavy page: applying bounds blocks, so fall back to the throttle until it is cheap again.
    crate::RESIZE_SLOW.store(started.elapsed() > Duration::from_millis(8), Ordering::Relaxed);
}

/// Shrinks a visible page window by 1px and restores it. A new view can stay black (never
/// presenting a frame) until its window size really changes; `was_resized` is off-screen only.
fn nudge_repaint(host: &BrowserHost) {
    let hwnd = HWND(host.window_handle().0.cast());
    unsafe {
        if hwnd.0.is_null() || !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        let mut r = RECT::default();
        if GetClientRect(hwnd, &mut r).is_err() || r.bottom < 2 {
            return;
        }
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, None, 0, 0, r.right, r.bottom - 1, flags);
        let _ = SetWindowPos(hwnd, None, 0, 0, r.right, r.bottom, flags);
    }
}

fn zoom_factor_to_cef_level(factor: f64) -> f64 {
    // CEF zoom level uses base 1.2: factor = 1.2 ^ level -> level = ln(factor) / ln(1.2)
    factor.clamp(0.25, 4.0).ln() / 1.2_f64.ln()
}

fn cef_str_to_string(s: &CefString) -> String {
    CefStringUtf8::from(s).to_string()
}

fn cef_userfree_to_string(s: &cef::CefStringUserfree) -> String {
    let utf16 = CefString::from(s);
    CefStringUtf8::from(&utf16).to_string()
}

struct GdiCaptureGuard {
    hwnd: HWND,
    hdc_win: HDC,
    mem_dc: HDC,
    old_obj: HGDIOBJ,
    hbmp: HGDIOBJ,
}

impl Drop for GdiCaptureGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.hbmp.is_invalid() {
                    let _ = DeleteObject(self.hbmp);
                }
                let _ = DeleteDC(self.mem_dc);
            } else if !self.hbmp.is_invalid() {
                let _ = DeleteObject(self.hbmp);
            }
            if !self.hdc_win.is_invalid() {
                let _ = ReleaseDC(Some(self.hwnd), self.hdc_win);
            }
        }
    }
}

fn capture_hwnd_rgba(hwnd: HWND) -> Result<(u32, u32, Vec<u8>), String> {
    let mut rect = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut rect).map_err(|e| format!("GetClientRect failed: {e}"))?;
    }
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if w <= 0 || h <= 0 {
        return Err("Browser viewport has zero size".to_owned());
    }

    let w_usize = w as usize;
    let h_usize = h as usize;
    let byte_len = w_usize
        .checked_mul(h_usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Screenshot dimensions overflow".to_owned())?;

    let hdc_win = unsafe { GetDC(Some(hwnd)) };
    if hdc_win.is_invalid() {
        return Err("GetDC failed for browser view".to_owned());
    }
    let mut guard = GdiCaptureGuard {
        hwnd,
        hdc_win,
        mem_dc: HDC::default(),
        old_obj: HGDIOBJ::default(),
        hbmp: HGDIOBJ::default(),
    };

    let mem_dc = unsafe { CreateCompatibleDC(Some(hdc_win)) };
    if mem_dc.is_invalid() {
        return Err("CreateCompatibleDC failed".to_owned());
    }
    guard.mem_dc = mem_dc;

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut core::ffi::c_void = ptr::null_mut();
    let hbmp = unsafe {
        CreateDIBSection(
            Some(mem_dc),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            None,
            0,
        )
    }
    .map_err(|e| format!("CreateDIBSection failed: {e}"))?;
    if bits_ptr.is_null() {
        unsafe {
            let _ = DeleteObject(HGDIOBJ::from(hbmp));
        }
        return Err("CreateDIBSection returned null pixel buffer".to_owned());
    }
    guard.hbmp = HGDIOBJ::from(hbmp);

    guard.old_obj = unsafe { SelectObject(mem_dc, guard.hbmp) };
    if guard.old_obj.is_invalid() {
        return Err("SelectObject failed".to_owned());
    }

    let printed = unsafe { PrintWindow(hwnd, mem_dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)) };
    unsafe {
        let _ = GdiFlush();
    }
    let needs_bitblt = !printed.as_bool()
        || unsafe { std::slice::from_raw_parts(bits_ptr as *const u8, byte_len) }
            .iter()
            .all(|&b| b == 0);
    if needs_bitblt {
        unsafe {
            let _ = BitBlt(mem_dc, 0, 0, w, h, Some(hdc_win), 0, 0, SRCCOPY);
            let _ = GdiFlush();
        }
    }

    let bgra = unsafe { std::slice::from_raw_parts(bits_ptr as *const u8, byte_len) };
    let mut rgba = vec![0_u8; byte_len];
    for (dst, src) in rgba.chunks_exact_mut(4).zip(bgra.chunks_exact(4)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = 255;
    }

    Ok((w as u32, h as u32, rgba))
}

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0_u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            if (c & 1) != 0 {
                c = 0xEDB8_8320 ^ (c >> 1);
            } else {
                c >>= 1;
            }
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

fn crc32_chunk(tag: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in tag.iter().chain(data.iter()) {
        let idx = ((crc ^ u32::from(b)) & 0xFF) as usize;
        crc = CRC32_TABLE[idx] ^ (crc >> 8);
    }
    !crc
}

fn write_png_chunk(out: &mut Vec<u8>, tag: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&tag);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32_chunk(&tag, data).to_be_bytes());
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let row_stride = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| "PNG row stride overflow".to_owned())?;
    let expected = row_stride
        .checked_mul(height as usize)
        .ok_or_else(|| "PNG buffer size overflow".to_owned())?;
    if rgba.len() != expected {
        return Err("RGBA buffer length mismatch".to_owned());
    }

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    for y in 0..(height as usize) {
        encoder
            .write_all(&[0_u8])
            .map_err(|e| format!("PNG zlib write failed: {e}"))?;
        let row = &rgba[y * row_stride..(y + 1) * row_stride];
        encoder
            .write_all(row)
            .map_err(|e| format!("PNG zlib row write failed: {e}"))?;
    }
    let idat = encoder
        .finish()
        .map_err(|e| format!("PNG zlib finish failed: {e}"))?;

    let mut ihdr = [0_u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // color type: RGBA
    ihdr[10] = 0; // compression: deflate
    ihdr[11] = 0; // filter: adaptive
    ihdr[12] = 0; // interlace: none

    let mut png = Vec::with_capacity(8 + 25 + 12 + idat.len() + 12);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    write_png_chunk(&mut png, *b"IHDR", &ihdr);
    write_png_chunk(&mut png, *b"IDAT", &idat);
    write_png_chunk(&mut png, *b"IEND", &[]);
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::prune_obsolete_cef_dirs;

    #[test]
    fn prune_obsolete_cef_dirs_cleans_telemetry_and_dawn_cache() {
        let root = std::env::temp_dir().join(format!("arona_cef_prune_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let prof = root.join("profile_Default");
        std::fs::create_dir_all(root.join("Safe Browsing")).unwrap();
        std::fs::create_dir_all(prof.join("segmentation_platform")).unwrap();
        std::fs::create_dir_all(prof.join("OptimizationGuideModelsManifest")).unwrap();
        std::fs::create_dir_all(prof.join("JumpListIconsMostVisited")).unwrap();
        std::fs::create_dir_all(prof.join("DawnWebGPUCache")).unwrap();
        std::fs::create_dir_all(prof.join("Extensions")).unwrap();
        std::fs::write(prof.join("DawnWebGPUCache").join("index"), b"x").unwrap();

        prune_obsolete_cef_dirs(&root);
        assert!(!root.join("Safe Browsing").exists());
        assert!(!prof.join("segmentation_platform").exists());
        assert!(!prof.join("OptimizationGuideModelsManifest").exists());
        assert!(!prof.join("JumpListIconsMostVisited").exists());
        assert!(!prof.join("DawnWebGPUCache").exists());
        assert!(prof.join("Extensions").exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
