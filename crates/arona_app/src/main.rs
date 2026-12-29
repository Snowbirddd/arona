//! Binary entrypoint for `arona`: a minimal sidebar browser in Rust + GPUI (zero AI).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::cell::Cell;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use arona_core::password_vault::PasswordEntry;
use arona_core::{CommandKind, SpaceTheme, TopBarItem, store};
use arona_engine::{ParentWindowHandle, WebEngine};
use arona_engine::cef_backend::{CefEngine, preload_cef_runtime_files, try_run_cef_subprocess};
use arona_ui::command_bar::CommandBarMode;
use arona_ui::context_menu::build_top_bar_item_menu;
use arona_ui::peek_window::PeekMode;
use arona_ui::{BrowserController, BrowserWindow, SharedBrowser};
use gpui::{
    App, AppContext, AsyncApp, Bounds, TitlebarOptions, WindowBounds,
    WindowOptions, point, px, size,
};
use gpui_platform::application;
use parking_lot::RwLock;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct PersistedWindowBounds {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
}

impl Default for PersistedWindowBounds {
    fn default() -> Self {
        Self {
            x: 100.0,
            y: 60.0,
            width: 1360.0,
            height: 860.0,
            maximized: false,
        }
    }
}

impl PersistedWindowBounds {
    fn from_window_bounds(wb: WindowBounds) -> Self {
        let maximized = matches!(wb, WindowBounds::Maximized(_));
        let b = wb.get_bounds();
        Self {
            x: f32::from(b.origin.x),
            y: f32::from(b.origin.y),
            width: f32::from(b.size.width),
            height: f32::from(b.size.height),
            maximized,
        }
    }

    fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 200.0
            && self.height >= 200.0
            && self.x > -10000.0
            && self.y > -10000.0
    }

    fn to_window_bounds(self) -> WindowBounds {
        let bounds = Bounds::new(
            point(px(self.x), px(self.y)),
            size(px(self.width.max(800.0)), px(self.height.max(540.0))),
        );
        if self.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }
    }

    fn load(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        let out: Self = serde_json::from_str(&raw).ok()?;
        out.is_valid().then_some(out)
    }

    fn save(self, path: &Path) {
        if !self.is_valid() {
            return;
        }
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self) {
            let tmp_path = path.with_extension("json.tmp");
            if fs::write(&tmp_path, json).is_ok() {
                if path.exists() {
                    let _ = fs::remove_file(path);
                }
                let _ = fs::rename(&tmp_path, path);
            }
        }
    }
}

#[derive(Debug, Clone)]
enum SingleInstanceCommand {
    Activate,
    OpenUrl(String),
    AddSyncServer(String),
}

struct SingleInstanceGuard {
    info_path: PathBuf,
    shutting_down: Arc<AtomicBool>,
    #[cfg(windows)]
    mutex_handle: isize,
}

impl SingleInstanceGuard {
    fn begin_shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        let _ = fs::remove_file(&self.info_path);
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.begin_shutdown();
        #[cfg(windows)]
        if self.mutex_handle != 0 {
            unsafe {
                let handle =
                    windows::Win32::Foundation::HANDLE(self.mutex_handle as *mut core::ffi::c_void);
                let _ = windows::Win32::System::Threading::ReleaseMutex(handle);
                let _ = windows::Win32::Foundation::CloseHandle(handle);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForwardOutcome {
    Forwarded,
    ShuttingDown,
    NotReachable,
}

/// Splits the command line at a literal `--`: Arona's own flags come before it, URLs/files after
/// (the shell registrations use `arona.exe -- "%1"`, so a link can never become a flag).
fn split_cli_args() -> (Vec<String>, Vec<String>) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().position(|a| a == "--") {
        Some(i) => (args[..i].to_vec(), args[i + 1..].to_vec()),
        None => (args, Vec::new()),
    }
}

fn collect_launch_urls() -> Vec<String> {
    let (args, after_dashes) = split_cli_args();
    args.iter()
        .enumerate()
        .filter(|(i, _)| *i == 0 || args[i - 1] != "--data-dir")
        .map(|(_, arg)| arg.clone())
        .filter(|arg| !arg.starts_with('-'))
        .chain(after_dashes)
        .filter(|arg| !arg.trim().is_empty())
        .map(|arg| {
            // `.htm/.html` file associations pass a local path; open it as a file:// URL.
            match std::fs::canonicalize(&arg) {
                Ok(p) if p.is_file() => {
                    let s = p.to_string_lossy().replace('\\', "/");
                    let s = s.strip_prefix("//?/").unwrap_or(&s).replace(' ', "%20");
                    format!("file:///{s}")
                }
                _ => arg,
            }
        })
        .collect()
}

#[cfg(windows)]
fn acquire_or_forward_single_instance(
    cef_dir: &Path,
    launch_urls: &[String],
) -> Option<(SingleInstanceGuard, flume::Receiver<SingleInstanceCommand>)> {
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, WAIT_ABANDONED, WAIT_OBJECT_0,
    };
    use windows::Win32::System::Threading::{
        CreateMutexW, GetCurrentProcessId, WaitForSingleObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

    let _ = fs::create_dir_all(cef_dir);
    let info_path = cef_dir.join("instance.info");
    let mutex_name: Vec<u16> = "Local\\AronaBrowserSingleInstance\0"
        .encode_utf16()
        .collect();

    let handle = unsafe {
        CreateMutexW(
            None,
            true,
            windows::core::PCWSTR(mutex_name.as_ptr()),
        )
    }
    .ok();

    if let Some(h) = handle {
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already {
            match try_forward_to_running_instance(&info_path, launch_urls, |pid| unsafe {
                let _ = AllowSetForegroundWindow(pid);
            }) {
                ForwardOutcome::Forwarded => {
                    unsafe {
                        let _ = CloseHandle(h);
                    }
                    return None;
                }
                ForwardOutcome::ShuttingDown | ForwardOutcome::NotReachable => {}
            }
            // Existing instance is shutting down; wait for mutex ownership instead of exiting.
            let wait = unsafe { WaitForSingleObject(h, 5000) };
            if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
                unsafe {
                    let _ = CloseHandle(h);
                }
                return None;
            }
        }
        let shutting_down = Arc::new(AtomicBool::new(false));
        let guard = SingleInstanceGuard {
            info_path: info_path.clone(),
            shutting_down: Arc::clone(&shutting_down),
            mutex_handle: h.0 as isize,
        };
        let pid = unsafe { GetCurrentProcessId() };
        let rx = start_single_instance_listener(
            info_path,
            cef_dir.to_path_buf(),
            pid,
            shutting_down,
        );
        return Some((guard, rx));
    }

    let shutting_down = Arc::new(AtomicBool::new(false));
    let guard = SingleInstanceGuard {
        info_path: info_path.clone(),
        shutting_down: Arc::clone(&shutting_down),
        mutex_handle: 0,
    };
    let pid = unsafe { GetCurrentProcessId() };
    let rx = start_single_instance_listener(info_path, cef_dir.to_path_buf(), pid, shutting_down);
    Some((guard, rx))
}

#[cfg(not(windows))]
fn acquire_or_forward_single_instance(
    cef_dir: &Path,
    _launch_urls: &[String],
) -> Option<(SingleInstanceGuard, flume::Receiver<SingleInstanceCommand>)> {
    let info_path = cef_dir.join("instance.info");
    let shutting_down = Arc::new(AtomicBool::new(false));
    let rx = start_single_instance_listener(
        info_path.clone(),
        cef_dir.to_path_buf(),
        std::process::id(),
        Arc::clone(&shutting_down),
    );
    Some((
        SingleInstanceGuard {
            info_path,
            shutting_down,
        },
        rx,
    ))
}

fn try_forward_to_running_instance(
    info_path: &Path,
    launch_urls: &[String],
    allow_foreground: impl Fn(u32),
) -> ForwardOutcome {
    for attempt in 0..3 {
        if let Ok(raw) = fs::read_to_string(info_path) {
            let mut parts = raw.split_whitespace();
            if let (Some(pid_s), Some(port_s), Some(token)) =
                (parts.next(), parts.next(), parts.next())
                && let (Ok(pid), Ok(port)) = (pid_s.parse::<u32>(), port_s.parse::<u16>())
                && let Ok(mut stream) =
                    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(120))
            {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                allow_foreground(pid);
                if launch_urls.is_empty() {
                    let _ = writeln!(stream, "{token} ACTIVATE");
                } else {
                    for url in launch_urls {
                        let _ = writeln!(stream, "{token} OPEN {url}");
                    }
                }
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let mut ack = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut ack).is_ok() {
                    let trimmed = ack.trim();
                    if trimmed == "OK" {
                        return ForwardOutcome::Forwarded;
                    }
                    if trimmed == "CLOSING" {
                        return ForwardOutcome::ShuttingDown;
                    }
                }
                return ForwardOutcome::NotReachable;
            }
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    ForwardOutcome::NotReachable
}

fn start_single_instance_listener(
    info_path: PathBuf,
    cef_dir: PathBuf,
    pid: u32,
    shutting_down: Arc<AtomicBool>,
) -> flume::Receiver<SingleInstanceCommand> {
    let (tx, rx) = flume::unbounded();
    let sync_tx = tx.clone();
    start_sync_endpoint_listener(cef_dir, sync_tx);

    let token = uuid::Uuid::new_v4().simple().to_string();
    if let Ok(listener) = TcpListener::bind("127.0.0.1:0")
        && let Ok(addr) = listener.local_addr()
    {
        let _ = fs::write(&info_path, format!("{pid} {} {token}", addr.port()));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                if shutting_down.load(Ordering::Acquire) {
                    let _ = stream.write_all(b"CLOSING\n");
                    let _ = stream.flush();
                    continue;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
                let mut handled = false;
                if let Ok(read_stream) = stream.try_clone() {
                    // Bounded: a newline-free stream must not grow a line without limit.
                    let reader = BufReader::new(read_stream.take(16 * 1024));
                    for line in reader.lines().map_while(Result::ok) {
                        let Some(rest) = line.strip_prefix(&token).map(str::trim_start) else {
                            break;
                        };
                        if rest == "ACTIVATE" {
                            if tx.send(SingleInstanceCommand::Activate).is_ok() {
                                handled = true;
                            }
                            break;
                        } else if let Some(url) = rest.strip_prefix("OPEN ") {
                            let clean = url.trim();
                            if !clean.is_empty()
                                && tx.send(SingleInstanceCommand::OpenUrl(clean.to_owned())).is_ok()
                            {
                                handled = true;
                            }
                        }
                    }
                }
                let reply = if shutting_down.load(Ordering::Acquire) || !handled {
                    b"CLOSING\n".as_slice()
                } else {
                    b"OK\n".as_slice()
                };
                let _ = stream.write_all(reply);
                let _ = stream.flush();
            }
        });
    }
    rx
}

fn is_localhost_host_header(host: &str) -> bool {
    let h = host.trim();
    if h.is_empty() {
        return false;
    }
    let hostname = if let Some(rest) = h.strip_prefix('[') {
        let Some((addr, after)) = rest.split_once(']') else {
            return false;
        };
        if !after.is_empty() && !after.starts_with(':') {
            return false;
        }
        addr
    } else {
        match h.rsplit_once(':') {
            Some((name, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
                name
            }
            _ => h,
        }
    };
    hostname.eq_ignore_ascii_case("localhost") || hostname == "127.0.0.1" || hostname == "::1"
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Validates HTTP headers for the local sync endpoint against CSRF (`Origin`),
/// DNS rebinding (`Host`), and unauthorized callers (`Authorization: Bearer <token>`).
fn validate_sync_endpoint_headers(
    headers: &[(String, String)],
    expected_token: &str,
) -> Result<(), (&'static str, &'static str)> {
    let mut host: Option<&str> = None;
    let mut auth: Option<&str> = None;
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("origin") {
            return Err((
                "403 Forbidden",
                r#"{"ok":false,"error":"cross-origin requests are forbidden"}"#,
            ));
        }
        if k.eq_ignore_ascii_case("host") {
            host = Some(v.trim());
        } else if k.eq_ignore_ascii_case("authorization") {
            auth = Some(v.trim());
        }
    }
    if let Some(h) = host
        && !is_localhost_host_header(h)
    {
        return Err((
            "403 Forbidden",
            r#"{"ok":false,"error":"non-localhost Host header rejected"}"#,
        ));
    }
    let authorized = auth
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .is_some_and(|tok| {
            !expected_token.is_empty()
                && constant_time_eq(tok.trim().as_bytes(), expected_token.as_bytes())
        });
    if !authorized {
        return Err((
            "401 Unauthorized",
            r#"{"ok":false,"error":"missing or invalid bearer token"}"#,
        ));
    }
    Ok(())
}

/// Starts the local Desktop HTTP endpoint (`POST /v1/sync/server` on `127.0.0.1:18484`)
/// so `arona-sync-server` setup scripts or curl can add the self-hosted sync server directly.
fn start_sync_endpoint_listener(cef_dir: PathBuf, tx: flume::Sender<SingleInstanceCommand>) {
    let listener = TcpListener::bind("127.0.0.1:18484")
        .or_else(|_| TcpListener::bind("127.0.0.1:0"));
    let Ok(listener) = listener else {
        return;
    };
    let auth_token = uuid::Uuid::new_v4().to_string();
    let _ = fs::create_dir_all(&cef_dir);
    let _ = fs::write(cef_dir.join("sync-endpoint.token"), &auth_token);
    if let Ok(addr) = listener.local_addr() {
        let _ = fs::write(cef_dir.join("sync-endpoint.port"), addr.port().to_string());
    }
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            // Bounded: headers + the 256 KiB body cap; a newline-free stream cannot OOM us.
            let mut reader = BufReader::new((&stream).take(320 * 1024));
            let mut req_line = String::new();
            if reader.read_line(&mut req_line).is_err() {
                continue;
            }
            let mut parts = req_line.split_whitespace();
            let method = parts.next().unwrap_or("");
            let target = parts.next().unwrap_or("/");
            let mut content_len = 0usize;
            let mut headers: Vec<(String, String)> = Vec::new();
            let mut too_many_headers = false;
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            break;
                        }
                        if let Some((k, v)) = trimmed.split_once(':') {
                            let key = k.trim();
                            let val = v.trim();
                            if key.eq_ignore_ascii_case("content-length") {
                                content_len = val.parse().unwrap_or(0).min(256 * 1024);
                            }
                            if headers.len() >= 64 {
                                too_many_headers = true;
                                break;
                            }
                            headers.push((key.to_owned(), val.to_owned()));
                        }
                    }
                }
            }
            let checked = if too_many_headers {
                Err(("431 Request Header Fields Too Large", r#"{"ok":false,"error":"too many headers"}"#))
            } else {
                validate_sync_endpoint_headers(&headers, &auth_token)
            };
            let (status, resp_json) = match checked {
                Err((status, err_json)) => (status, err_json.to_owned()),
                Ok(()) => {
                    let mut body_buf = vec![0u8; content_len];
                    if content_len > 0 && reader.read_exact(&mut body_buf).is_err() {
                        continue;
                    }
                    let body = String::from_utf8_lossy(&body_buf).trim().to_owned();
                    match (method, target.split('?').next().unwrap_or("/")) {
                        ("GET", "/healthz") | ("GET", "/v1/sync/server") => (
                            "200 OK",
                            r#"{"ok":true,"endpoint":"/v1/sync/server","methods":["GET","POST"]}"#
                                .to_owned(),
                        ),
                        ("POST", "/v1/sync/server") | ("PUT", "/v1/sync/server") => {
                            let payload = if body.is_empty() {
                                target
                                    .split_once('?')
                                    .map(|(_, q)| format!("arona://sync?{q}"))
                                    .unwrap_or_default()
                            } else {
                                body
                            };
                            if payload.trim().is_empty() {
                                (
                                    "400 Bad Request",
                                    r#"{"ok":false,"error":"empty sync server payload"}"#.to_owned(),
                                )
                            } else {
                                let _ = tx.send(SingleInstanceCommand::AddSyncServer(payload));
                                (
                                    "200 OK",
                                    r#"{"ok":true,"message":"sync server pairing dispatched to Arona"}"#
                                        .to_owned(),
                                )
                            }
                        }
                        _ => (
                            "404 Not Found",
                            r#"{"ok":false,"error":"not found"}"#.to_owned(),
                        ),
                    }
                }
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_json.len(),
                resp_json
            );
            let _ = stream.write_all(reply.as_bytes());
            let _ = stream.flush();
        }
    });
}

#[cfg(windows)]
fn focus_native_hwnd(handle: Option<ParentWindowHandle>) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
    };

    if let Some(ParentWindowHandle::Win32(raw)) = handle
        && raw != 0
    {
        let hwnd = HWND(raw as *mut core::ffi::c_void);
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(not(windows))]
fn focus_native_hwnd(_handle: Option<ParentWindowHandle>) {}

fn main() {
    // CEF subprocess entrypoint: renderer/GPU/network/utility processes run as `arona.exe`
    // and exit here before initializing GPUI or creating any native window.
    if let Some(exit_code) = try_run_cef_subprocess() {
        std::process::exit(exit_code);
    }

    let (own_flags, _) = split_cli_args();
    // Restarted by the self-updater: wait (max 60 s) for the old process so its single-instance
    // mutex is free, otherwise this launch would just be forwarded to it and exit.
    #[cfg(windows)]
    if let Some(pid) = own_flags
        .iter()
        .find_map(|a| a.strip_prefix(arona_core::updater::WAIT_PID_FLAG))
        .and_then(|p| p.parse::<u32>().ok())
    {
        use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(h, 60_000);
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
        }
    }
    arona_core::updater::cleanup_after_update();
    let smoke_test = own_flags.iter().any(|a| a == "--smoke-test");
    let reset_appearance = own_flags.iter().any(|a| a == "--reset-appearance");

    let smoke_dir = smoke_test
        .then(|| std::env::temp_dir().join(format!("arona-smoke-{}", std::process::id())));
    // Dev: `--data-dir <path>` runs on separate state/CEF data beside an installed instance.
    let dev_data_dir = own_flags
        .into_iter()
        .skip_while(|a| a != "--data-dir")
        .nth(1)
        .map(std::path::PathBuf::from);
    let data_root = smoke_dir.clone().or_else(|| dev_data_dir.clone());
    let store_path = data_root
        .as_ref()
        .map(|d| d.join("state.json"))
        .unwrap_or_else(store::default_state_path);
    let cef_dir = data_root
        .as_ref()
        .map(|d| d.join("cef"))
        .unwrap_or_else(store::default_cef_data_dir);

    // The release build has no console, so a panic would vanish without a trace. Keep the last one.
    let crash_log = store_path.with_file_name("crash.log");
    std::panic::set_hook(Box::new(move |info| {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // Only filled in when RUST_BACKTRACE is set.
        let stack = std::backtrace::Backtrace::capture();
        let line = format!("unix {secs} thread {:?}\n{info}\n{stack}\n\n", std::thread::current().name());
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&crash_log)
            .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
    }));

    let launch_urls = if smoke_test {
        Vec::new()
    } else {
        collect_launch_urls()
    };
    let (_single_instance_guard, instance_rx) = if smoke_test || dev_data_dir.is_some() {
        (None, None)
    } else {
        match acquire_or_forward_single_instance(&cef_dir, &launch_urls) {
            Some((guard, rx)) => (Some(guard), Some(rx)),
            None => std::process::exit(0),
        }
    };
    let single_instance_shutdown = _single_instance_guard
        .as_ref()
        .map(|g| (Arc::clone(&g.shutting_down), g.info_path.clone()));

    if let Some(dir) = &smoke_dir {
        let _ = std::fs::remove_dir_all(dir);
    }

    let launch_started = std::time::Instant::now();
    // Warm up delay-loaded libcef.dll + large .pak/.dat assets on a worker thread
    // in parallel with JSON deserialization and GPUI/D3D11 window creation.
    std::thread::spawn(preload_cef_runtime_files);

    let mut data = if smoke_test {
        store::load_or_default(&store_path)
    } else {
        store::load_or_default(&store_path).persisted()
    };
    // VPN module is opt-in: only then does the local proxy gateway exist (and get passed to CEF).
    if data.vpn_enabled {
        let _ = arona_vpn::gateway_port();
    }
    arona_engine::GPU_BOOST.store(data.gpu_boost, std::sync::atomic::Ordering::Relaxed);
    arona_engine::set_page_access(data.page_access);
    let oled_font_fix = data.appearance.oled_font_fix.unwrap_or(false);
    arona_engine::OLED_FONT_FIX.store(oled_font_fix, std::sync::atomic::Ordering::Relaxed);
    if reset_appearance {
        arona_core::appearance::reset_all(&mut data);
        let _ = store::save(&store_path, &data);
    }
    // Build full filter lists on a background thread in parallel with GPUI/CEF startup,
    // initializing with fast user-rules-only lists (~ms). `EnvironmentReady` awaits the full
    // engine before creating any views so restored tabs still get full filter lists before loading.
    let adblock_startup_key = data.adblock_source_key();
    let adblock_build_handle = std::thread::spawn(data.adblock_build_job(true));
    let adblock = Arc::new(RwLock::new(Arc::new(data.adblock_build_job(false)())));
    let data_load_ms = launch_started.elapsed().as_millis() as u64;

    let window_bounds_path = store_path.with_file_name("window-bounds.json");
    let initial_window_bounds = if smoke_test {
        PersistedWindowBounds::default().to_window_bounds()
    } else {
        PersistedWindowBounds::load(&window_bounds_path)
            .unwrap_or_default()
            .to_window_bounds()
    };

    let options = WindowOptions {
        window_bounds: Some(initial_window_bounds),
        titlebar: Some(TitlebarOptions {
            title: Some("Arona".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        window_min_size: Some(size(px(800.), px(540.))),
        #[cfg(target_os = "windows")]
        windows_window_background: match data.appearance.window_backdrop {
            arona_core::appearance::WindowBackdrop::Opaque => gpui::WindowsWindowBackground::Opaque,
            arona_core::appearance::WindowBackdrop::Transparent => {
                gpui::WindowsWindowBackground::Transparent
            }
            arona_core::appearance::WindowBackdrop::FrostedGlass => {
                gpui::WindowsWindowBackground::Blurred
            }
        },
        focus: true,
        show: true,
        ..Default::default()
    };

    let smoke_passed = Arc::new(AtomicBool::new(!smoke_test));
    let smoke_passed_cb = Arc::clone(&smoke_passed);
    let smoke_root_dir = smoke_dir.clone();
    let initial_tracked_bounds = Rc::new(Cell::new(initial_window_bounds));

    application().run(move |cx: &mut App| {
        cx.set_app_identity("dev.arona.browser", "Arona");
        cx.set_text_rendering_mode(if oled_font_fix {
            gpui::TextRenderingMode::Grayscale
        } else {
            gpui::TextRenderingMode::Subpixel
        });

        let engine: Rc<dyn WebEngine> = Rc::new(CefEngine::new_deferred(
            cef_dir.clone(),
            Arc::clone(&*adblock.read()),
        ));

        let mut adblock_build_handle = Some(adblock_build_handle);
        let controller = cx.new(|_| {
            let mut ctrl = BrowserController::new(data, store_path.clone(), engine, adblock);
            if let Some(handle) = adblock_build_handle.take() {
                ctrl.set_startup_adblock_build(adblock_startup_key, handle);
            }
            ctrl
        });
        cx.set_global(SharedBrowser(controller.clone()));
        controller.update(cx, |c, cx| c.sync_adblock_to_engine(cx));

        let root_controller = controller.clone();
        let main_window = cx.open_window(options, move |window, cx| {
            cx.new(|cx| BrowserWindow::new(root_controller, window, cx))
        });
        // GPUI opens windows asynchronously: the rest of startup runs once the window exists.
        cx.spawn(async move |cx| {
        let main_win_handle = main_window.expect("failed to open Arona main window");
        cx.update(move |cx: &mut App| {
        cx.activate(true);
        tracing::info!(
            data_load_ms,
            window_open_ms = launch_started.elapsed().as_millis() as u64,
            "Arona main window opened"
        );

        if !smoke_test {
            if !launch_urls.is_empty() {
                controller.update(cx, |ctrl, cx| {
                    for url in &launch_urls {
                        ctrl.open_url_in_new_tab(url.clone(), true, cx);
                    }
                });
            }
            controller.update(cx, |ctrl, cx| ctrl.start_first_run_setup(cx));

            if let Some(rx) = instance_rx {
                let ctrl_ipc = controller.clone();
                cx.spawn(async move |cx| {
                    while let Ok(cmd) = rx.recv_async().await {
                        let _ = cx.update(|cx| {
                            cx.activate(true);
                            let target = ctrl_ipc.update(cx, |ctrl, cx| {
                                match cmd {
                                    SingleInstanceCommand::Activate => {}
                                    SingleInstanceCommand::OpenUrl(url) => {
                                        ctrl.open_url_in_new_tab(url, true, cx);
                                    }
                                    SingleInstanceCommand::AddSyncServer(raw) => {
                                        ctrl.apply_sync_pairing(&raw, cx);
                                    }
                                }
                                if ctrl.window_hosts.is_empty() {
                                    ctrl.open_new_browser_window(cx);
                                    return None;
                                }
                                Some((ctrl.main_hwnd, ctrl.main_window_handle))
                            });
                            // Activate outside the controller borrow: activation synchronously
                            // fires `observe_window_activation`, which updates the controller.
                            if let Some((target_hwnd, target_handle)) = target {
                                focus_native_hwnd(target_hwnd);
                                if let Some(h) = target_handle {
                                    let _ = h.update(cx, |_, win, _| win.activate());
                                }
                                ctrl_ipc.update(cx, |ctrl, _| ctrl.restore_active_tab_focus());
                            }
                        });
                    }
                })
                .detach();
            }
        }

        if !smoke_test {
            let tracked_bounds = Rc::clone(&initial_tracked_bounds);
            let _ = main_win_handle.update(cx, |_, window, cx| {
                tracked_bounds.set(window.window_bounds());
                let bounds_cell = Rc::clone(&tracked_bounds);
                cx.observe_window_bounds(window, move |_, window, _| {
                    bounds_cell.set(window.window_bounds());
                })
                .detach();
            });

            let ctrl_quit = controller.clone();
            let bounds_path_quit = window_bounds_path.clone();
            let tracked_bounds = Rc::clone(&initial_tracked_bounds);
            let shutdown_signal = single_instance_shutdown.clone();
            cx.on_app_quit(move |cx| {
                // Immediately stop accepting single-instance forwards so a quick restart
                // waits on the mutex instead of forwarding ACTIVATE into a dying process.
                if let Some((flag, info_path)) = &shutdown_signal {
                    flag.store(true, Ordering::Release);
                    let _ = fs::remove_file(info_path);
                }
                let (main_handle, main_bounds) = ctrl_quit.update(cx, |c, _| {
                    c.force_save();
                    (c.main_window_handle, c.main_window_bounds)
                });
                let final_bounds = main_handle
                    .and_then(|h| h.update(cx, |_, window, _| window.window_bounds()).ok())
                    .unwrap_or_else(|| match (tracked_bounds.get(), main_bounds) {
                        (WindowBounds::Maximized(b), _) => WindowBounds::Maximized(b),
                        (WindowBounds::Fullscreen(b), _) => WindowBounds::Fullscreen(b),
                        (_, Some(b)) => WindowBounds::Windowed(b),
                        (wb, None) => wb,
                    });
                PersistedWindowBounds::from_window_bounds(final_bounds).save(&bounds_path_quit);
                async {}
            })
            .detach();
        }

            if smoke_test {
                let ctrl_smoke = controller.clone();
                let smoke_store_path = store_path.clone();
                let passed_flag = Arc::clone(&smoke_passed_cb);
                cx.spawn(async move |cx| {
                    // Wait for WebView2 environment creation and initial active view readiness.
                    let _ = poll_smoke_until(cx, 100, Duration::from_millis(100), |cx| {
                        let ctrl = ctrl_smoke.read(cx);
                        ctrl.environment_error.is_some()
                            || (ctrl.environment_ready
                                && ctrl
                                    .data
                                    .active_tab_id()
                                    .is_some_and(|id| ctrl.engine.is_view_live(id)))
                    })
                    .await;

                    // Phase 1: Verify space theme save, split toggle, toast, and Command Bar.
                    cx.update(|cx| {
                        ctrl_smoke.update(cx, |ctrl, cx| {
                            ctrl.set_active_space_theme(SpaceTheme::presets()[2].clone(), cx);
                            ctrl.toggle_split_with_tab(None, cx);
                            ctrl.show_toast("Smoke check split active", cx);
                            ctrl.open_command_bar(String::new(), CommandBarMode::NewTab, cx);
                        });
                    });

                    let cmd_bar_opened = poll_smoke_until(cx, 40, Duration::from_millis(50), |cx| {
                        ctrl_smoke.read(cx).command_bar_window.is_some()
                    })
                    .await;

                    // Phase 2: Open a new tab and launch the Mini Window, waiting for both controllers.
                    cx.update(|cx| {
                        ctrl_smoke.update(cx, |ctrl, cx| {
                            ctrl.open_command_bar(String::new(), CommandBarMode::NewTab, cx);
                            ctrl.execute_command(
                                CommandKind::NavigateUrl("https://example.com".into()),
                                false,
                                false,
                                cx,
                            );
                            ctrl.open_peek_window(
                                "https://duckduckgo.com".into(),
                                PeekMode::MiniWindow,
                                cx,
                            );
                        });
                    });

                    let _ = poll_smoke_until(cx, 100, Duration::from_millis(100), |cx| {
                        let ctrl = ctrl_smoke.read(cx);
                        let new_tab_ready = ctrl
                            .data
                            .active_tab_id()
                            .is_some_and(|id| ctrl.engine.is_view_live(id));
                        let peek_ready = !ctrl.peek_sessions.is_empty()
                            && ctrl
                                .peek_sessions
                                .keys()
                                .all(|&pid| ctrl.engine.is_view_live(pid));
                        ctrl.environment_error.is_some() || (new_tab_ready && peek_ready)
                    })
                    .await;

                    // Phase 3: Close the Mini Window after readiness, toggle TopBar/Settings/Context Menu.
                    let peek_opened = cx.update(|cx| {
                        ctrl_smoke.update(cx, |ctrl, cx| {
                            let peek_ok = !ctrl.peek_sessions.is_empty();
                            let peek_ids: Vec<_> = ctrl.peek_sessions.keys().copied().collect();
                            for pid in peek_ids {
                                ctrl.close_peek_session(pid, cx);
                            }
                            peek_ok
                        })
                    });

                    cx.update(|cx| {
                        ctrl_smoke.update(cx, |ctrl, cx| {
                            ctrl.set_top_bar_item_visible(TopBarItem::DevTools, false, cx);
                            ctrl.open_settings_page(None, cx);
                            ctrl.open_context_menu(
                                point(px(120.), px(180.)),
                                build_top_bar_item_menu(Some(TopBarItem::FindInPage)),
                                cx,
                            );
                        });
                    });
                    let settings_page_opened =
                        cx.update(|cx| ctrl_smoke.read(cx).settings_page_open);
                    cx.update(|cx| {
                        ctrl_smoke.update(cx, |ctrl, cx| ctrl.close_settings_page(cx));
                    });

                    let context_menu_opened =
                        poll_smoke_until(cx, 40, Duration::from_millis(50), |cx| {
                            ctrl_smoke.read(cx).context_menu_window.is_some()
                        })
                        .await;

                    cx.update(|cx| {
                        let handle =
                            ctrl_smoke.update(cx, |ctrl, _| ctrl.context_menu_window.take());
                        if let Some(h) = handle {
                            let _ = h.update(cx, |_, window, _| window.remove_window());
                        }
                    });

                    // Phase 4: Real WebView2 Password Autofill, Origin Guard, & Save Prompt
                    let (smoke_login_url, smoke_tid, good_user_pw_len, wrong_entry_id) =
                        cx.update(|cx| {
                            let listener = TcpListener::bind("127.0.0.1:0")
                                .expect("smoke autofill tcp bind");
                            let port = listener.local_addr().expect("smoke addr").port();
                            std::thread::spawn(move || {
                                let html = concat!(
                                    "<!doctype html><html><head><title>SmokeLogin</title></head><body>",
                                    "<form id=\"f\">",
                                    "<input id=\"u\" type=\"email\" autocomplete=\"username\">",
                                    "<input id=\"p\" type=\"password\" autocomplete=\"current-password\">",
                                    "<button type=\"submit\">Sign In</button>",
                                    "</form>",
                                    "<script>",
                                    "const sync = () => {",
                                    "const u = document.getElementById('u').value;",
                                    "const p = document.getElementById('p').value;",
                                    "document.title = 'FILLED:' + u + '|' + p.length;",
                                    "};",
                                    "document.getElementById('u').addEventListener('input', sync);",
                                    "document.getElementById('p').addEventListener('input', sync);",
                                    "document.getElementById('f').addEventListener('submit', (e) => e.preventDefault());",
                                    "</script></body></html>"
                                );
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    html.len(),
                                    html
                                );
                                for stream in listener.incoming().take(12) {
                                    if let Ok(mut s) = stream {
                                        let mut buf = [0_u8; 1024];
                                        let _ = s.read(&mut buf);
                                        let _ = s.write_all(resp.as_bytes());
                                        let _ = s.flush();
                                    }
                                }
                            });

                            let login_url = format!("http://127.0.0.1:{port}/login");
                            let secret = "S3cret!Pass\"Quote";
                            let secret_len = secret.len();
                            let good_entry = PasswordEntry::new(
                                login_url.clone(),
                                "smoke_user@example.com",
                                secret,
                                "Smoke",
                            );
                            let wrong_entry = PasswordEntry::new(
                                "https://unrelated.example.org/login",
                                "wrong_user",
                                "WrongPass",
                                "Smoke",
                            );
                            let wrong_id = wrong_entry.id;
                            let tid = ctrl_smoke.update(cx, |ctrl, cx| {
                                ctrl.password_vault.upsert(good_entry);
                                ctrl.password_vault.upsert(wrong_entry);
                                ctrl.navigate_active_tab(login_url.clone(), cx);
                                ctrl.data.active_tab_id()
                            });
                            (login_url, tid, secret_len, wrong_id)
                        });

                    let _ = poll_smoke_until(cx, 60, Duration::from_millis(50), |cx| {
                        let ctrl = ctrl_smoke.read(cx);
                        ctrl.data.active_tab().is_some_and(|t| {
                            t.url.starts_with(&smoke_login_url)
                                && !t.is_loading
                                && t.title == "SmokeLogin"
                        })
                    })
                    .await;
                    cx.background_executor().timer(Duration::from_millis(150)).await;

                    let autofill_origin_guard = cx.update(|cx| {
                        let Some(tid) = smoke_tid else {
                            return false;
                        };
                        ctrl_smoke.update(cx, |ctrl, cx| {
                            !ctrl.autofill_entry_into_tab(tid, wrong_entry_id, cx)
                        })
                    });

                    cx.update(|cx| {
                        ctrl_smoke.update(cx, |ctrl, cx| {
                            ctrl.trigger_autofill_for_active_tab(cx);
                        });
                    });

                    let expected_title =
                        format!("FILLED:smoke_user@example.com|{good_user_pw_len}");
                    let autofill_verified = poll_smoke_until(cx, 60, Duration::from_millis(50), |cx| {
                        ctrl_smoke
                            .read(cx)
                            .data
                            .active_tab()
                            .is_some_and(|t| t.title == expected_title)
                    })
                    .await;

                    cx.update(|cx| {
                        if let Some(tid) = smoke_tid {
                            ctrl_smoke.read(cx).engine.execute_script(
                                tid,
                                "(() => { const p = document.getElementById('p'); if (p) { p.value = 'NewPass99!'; } const f = document.getElementById('f'); if (f) { f.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })); } })()",
                            );
                        }
                    });

                    let save_prompt_verified = poll_smoke_until(cx, 40, Duration::from_millis(50), |cx| {
                        ctrl_smoke
                            .read(cx)
                            .pending_password_save
                            .as_ref()
                            .is_some_and(|s| {
                                s.username == "smoke_user@example.com"
                                    && s.password == "NewPass99!"
                                    && s.is_update
                            })
                    })
                    .await;

                    // Phase 5: Temporary Space Creation & Deletion
                    let space_deleted_ok = cx.update(|cx| {
                        ctrl_smoke.update(cx, |ctrl, cx| {
                            let prev_space_id = ctrl.data.active_space_id;
                            let before_count = ctrl.data.spaces.len();
                            ctrl.create_space("Smoke Temp".into(), "◈".into(), cx);
                            let after_create = ctrl.data.spaces.len();
                            let temp_id = ctrl.data.active_space_id;
                            if after_create != before_count + 1 || temp_id == prev_space_id {
                                return false;
                            }
                            ctrl.delete_space(temp_id, cx);
                            let after_delete = ctrl.data.spaces.len();
                            let active_valid = ctrl
                                .data
                                .spaces
                                .iter()
                                .any(|s| s.id == ctrl.data.active_space_id);
                            ctrl.switch_space(prev_space_id, cx);
                            after_delete == before_count && active_valid
                        })
                    });

                    // Phase 6: Live WebView2 MV3 Extension Lifecycle
                    let extension_lifecycle_ok = if let Some(ref root) = smoke_root_dir {
                        let test_ext_dir = root.join("test_ext");
                        let prep_ok = std::fs::create_dir_all(&test_ext_dir).is_ok()
                            && std::fs::write(
                                test_ext_dir.join("manifest.json"),
                                r#"{"manifest_version":3,"name":"Smoke Ext","version":"1.0.0","action":{"default_popup":"popup.html"}}"#,
                            )
                            .is_ok()
                            && std::fs::write(
                                test_ext_dir.join("popup.html"),
                                "<!doctype html><html><body><h1>Smoke Ext</h1></body></html>",
                            )
                            .is_ok()
                            && std::fs::create_dir_all(test_ext_dir.join("_metadata")).is_ok()
                            && std::fs::write(
                                test_ext_dir.join("_metadata").join("verified_contents.json"),
                                "{}",
                            )
                            .is_ok();

                        if prep_ok {
                            cx.update(|cx| {
                                ctrl_smoke.update(cx, |ctrl, cx| {
                                    ctrl.install_extension_from_unpacked_folder(
                                        test_ext_dir,
                                        false,
                                        cx,
                                    );
                                });
                            });

                            let added_ok =
                                poll_smoke_until(cx, 100, Duration::from_millis(50), |cx| {
                                    let ctrl = ctrl_smoke.read(cx);
                                    let pid = ctrl.data.active_profile().id;
                                    ctrl.data
                                        .extensions_for_profile(pid)
                                        .iter()
                                        .any(|e| e.name == "Smoke Ext")
                                })
                                .await;

                            let ext_id = cx.update(|cx| {
                                let ctrl = ctrl_smoke.read(cx);
                                let pid = ctrl.data.active_profile().id;
                                ctrl.data
                                    .extensions_for_profile(pid)
                                    .iter()
                                    .find(|e| e.name == "Smoke Ext")
                                    .map(|e| e.runtime_id.clone())
                            });

                            if added_ok && let Some(ext_id) = ext_id {
                                let toggle_id = ext_id.clone();
                                cx.update(|cx| {
                                    ctrl_smoke.update(cx, |ctrl, cx| {
                                        ctrl.toggle_extension_enabled(toggle_id, cx);
                                    });
                                });

                                let disabled_ok =
                                    poll_smoke_until(cx, 60, Duration::from_millis(50), |cx| {
                                        let ctrl = ctrl_smoke.read(cx);
                                        let pid = ctrl.data.active_profile().id;
                                        ctrl.data
                                            .extensions_for_profile(pid)
                                            .iter()
                                            .find(|e| e.runtime_id == ext_id)
                                            .is_some_and(|e| !e.enabled)
                                    })
                                    .await;

                                let remove_id = ext_id.clone();
                                cx.update(|cx| {
                                    ctrl_smoke.update(cx, |ctrl, cx| {
                                        ctrl.remove_extension(remove_id, cx);
                                    });
                                });

                                let removed_ok =
                                    poll_smoke_until(cx, 60, Duration::from_millis(50), |cx| {
                                        let ctrl = ctrl_smoke.read(cx);
                                        let pid = ctrl.data.active_profile().id;
                                        !ctrl
                                            .data
                                            .extensions_for_profile(pid)
                                            .iter()
                                            .any(|e| e.runtime_id == ext_id)
                                    })
                                    .await;

                                disabled_ok && removed_ok
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    };

                    // Phase 7: Verify middle-click / close_tab_without_switching closes ONLY the
                    // tab's child CEF view without closing the main browser window.
                    let tab_close_kept_window_alive = {
                        let closed_id = cx.update(|cx| {
                            ctrl_smoke.update(cx, |ctrl, cx| {
                                let tid = ctrl.data.active_tab_id();
                                if let Some(id) = tid {
                                    ctrl.close_tab_without_switching(id, cx);
                                }
                                tid
                            })
                        });
                        cx.background_executor().timer(Duration::from_millis(350)).await;
                        cx.update(|cx| {
                            let window_alive = main_win_handle.update(cx, |_, _, _| true).unwrap_or(false);
                            let view_closed = closed_id
                                .is_some_and(|id| !ctrl_smoke.read(cx).engine.is_view_live(id));
                            window_alive && view_closed
                        })
                    };

                    let expected_theme = SpaceTheme::presets()[2].clone();
                    let _ = poll_smoke_until(cx, 30, Duration::from_millis(100), |cx| {
                        if ctrl_smoke.read(cx).dirty {
                            return false;
                        }
                        let reloaded = store::load_or_default(&smoke_store_path);
                        let theme_ok = reloaded
                            .spaces
                            .first()
                            .is_some_and(|s| SpaceTheme { overrides: Default::default(), ..s.theme.clone() } == expected_theme);
                        let top_bar_ok =
                            !reloaded.is_top_bar_item_visible(TopBarItem::DevTools);
                        theme_ok && top_bar_ok
                    })
                    .await;
                    cx.update(|cx| {
                        let reloaded = store::load_or_default(&smoke_store_path);
                        let space_theme_saved = reloaded
                            .spaces
                            .first()
                            .is_some_and(|s| SpaceTheme { overrides: Default::default(), ..s.theme.clone() } == expected_theme);
                        let top_bar_saved =
                            !reloaded.is_top_bar_item_visible(TopBarItem::DevTools);
                        let ctrl = ctrl_smoke.read(cx);
                        let visible = ctrl.data.visible_tab_ids();
                        let favicons_cached = ctrl.favicons.len();
                        let titles: Vec<String> = visible
                            .iter()
                            .filter_map(|id| {
                                ctrl.data
                                    .tabs
                                    .get(id)
                                    .map(|t| format!("{}({})", t.title, t.url))
                            })
                            .collect();
                        println!(
                            "SMOKE_TEST backend=\"{}\" env_ready={} env_err={:?} spaces={} favs={} visible_tabs={} space_theme_saved={} top_bar_saved={} settings_page_opened={} context_menu_opened={} favicons_cached={} cmd_bar_opened={} peek_opened={} autofill_origin_guard={} autofill_verified={} save_prompt_verified={} space_deleted_ok={} extension_lifecycle_ok={} tab_close_kept_window_alive={} tabs={:?}",
                            ctrl.engine.backend_name(),
                            ctrl.environment_ready,
                            ctrl.environment_error,
                            ctrl.data.spaces.len(),
                            ctrl.data.favorites.len(),
                            visible.len(),
                            space_theme_saved,
                            top_bar_saved,
                            settings_page_opened,
                            context_menu_opened,
                            favicons_cached,
                            cmd_bar_opened,
                            peek_opened,
                            autofill_origin_guard,
                            autofill_verified,
                            save_prompt_verified,
                            space_deleted_ok,
                            extension_lifecycle_ok,
                            tab_close_kept_window_alive,
                            titles
                        );
                        let passed = ctrl.environment_ready
                            && ctrl.environment_error.is_none()
                            && space_theme_saved
                            && top_bar_saved
                            && settings_page_opened
                            && context_menu_opened
                            && cmd_bar_opened
                            && peek_opened
                            && autofill_origin_guard
                            && autofill_verified
                            && save_prompt_verified
                            && space_deleted_ok
                            && extension_lifecycle_ok
                            && tab_close_kept_window_alive;
                        passed_flag.store(passed, Ordering::SeqCst);
                        let _ = main_win_handle.update(cx, |_, window, _| {
                            window.remove_window();
                        });
                        cx.quit();
                    });
                })
                .detach();
            }
        });
        })
        .detach();
    });

    if let Some(dir) = &smoke_dir {
        let _ = std::fs::remove_dir_all(dir);
    }

    if smoke_test && !smoke_passed.load(Ordering::SeqCst) {
        std::process::exit(1);
    }
}

/// Polls an async GPUI condition on fixed intervals up to `max_ticks`, returning whether it succeeded.
async fn poll_smoke_until(
    cx: &mut AsyncApp,
    max_ticks: usize,
    interval: Duration,
    mut pred: impl FnMut(&App) -> bool,
) -> bool {
    for _ in 0..max_ticks {
        if cx.update(|cx| pred(cx)) {
            return true;
        }
        cx.background_executor().timer(interval).await;
    }
    cx.update(|cx| pred(cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_endpoint_rejects_missing_or_wrong_token() {
        let headers = vec![("Host".to_owned(), "127.0.0.1:18484".to_owned())];
        let err = validate_sync_endpoint_headers(&headers, "secret-token").unwrap_err();
        assert_eq!(err.0, "401 Unauthorized");

        let bad_headers = vec![
            ("Host".to_owned(), "127.0.0.1:18484".to_owned()),
            ("Authorization".to_owned(), "Bearer wrong-token".to_owned()),
        ];
        let err = validate_sync_endpoint_headers(&bad_headers, "secret-token").unwrap_err();
        assert_eq!(err.0, "401 Unauthorized");
    }

    #[test]
    fn sync_endpoint_rejects_foreign_origin() {
        let headers = vec![
            ("Host".to_owned(), "127.0.0.1:18484".to_owned()),
            ("Origin".to_owned(), "https://evil.example".to_owned()),
            ("Authorization".to_owned(), "Bearer secret-token".to_owned()),
        ];
        let err = validate_sync_endpoint_headers(&headers, "secret-token").unwrap_err();
        assert_eq!(err.0, "403 Forbidden");
    }

    #[test]
    fn sync_endpoint_rejects_non_localhost_host() {
        let headers = vec![
            ("Host".to_owned(), "rebind.evil.example:18484".to_owned()),
            ("Authorization".to_owned(), "Bearer secret-token".to_owned()),
        ];
        let err = validate_sync_endpoint_headers(&headers, "secret-token").unwrap_err();
        assert_eq!(err.0, "403 Forbidden");
    }

    #[test]
    fn sync_endpoint_accepts_valid_token_and_localhost() {
        for host in ["127.0.0.1:18484", "localhost:18484", "[::1]:18484", "127.0.0.1"] {
            let headers = vec![
                ("Host".to_owned(), host.to_owned()),
                ("Authorization".to_owned(), "Bearer secret-token".to_owned()),
            ];
            assert!(
                validate_sync_endpoint_headers(&headers, "secret-token").is_ok(),
                "expected {host} to be accepted"
            );
        }
    }
}
