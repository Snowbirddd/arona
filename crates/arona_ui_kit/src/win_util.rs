//! Platform window handle and app icon helpers shared across UI crates.

use std::path::PathBuf;

use arona_engine::ParentWindowHandle;
use gpui::Window;

/// Extracts the Win32 `HWND` wrapped as `ParentWindowHandle` from a GPUI `Window`.
pub fn hwnd_from_window(window: &Window) -> Option<ParentWindowHandle> {
    let raw = raw_window_handle::HasWindowHandle::window_handle(window).ok()?;
    match raw.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(h) => {
            Some(ParentWindowHandle::Win32(h.hwnd.get()))
        }
        raw_window_handle::RawWindowHandle::AndroidNdk(h) => {
            Some(ParentWindowHandle::Android(h.a_native_window.as_ptr() as isize))
        }
        _ => None,
    }
}

/// Pins or unpins a window above other normal windows (`HWND_TOPMOST` / `HWND_NOTOPMOST`).
pub fn set_window_always_on_top(window: &Window, enabled: bool) {
    #[cfg(windows)]
    if let Some(ParentWindowHandle::Win32(raw)) = hwnd_from_window(window) {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        };
        let hwnd = HWND(raw as *mut std::ffi::c_void);
        let insert_after = if enabled { HWND_TOPMOST } else { HWND_NOTOPMOST };
        // SAFETY: plain Win32 z-order update on this window's own handle.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = (window, enabled);
}

/// Name of the installed app that opens `scheme:` links, or `None` when nothing does.
pub fn app_name_for_scheme(scheme: &str) -> Option<String> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{
            ASSOCF_INIT_IGNOREUNKNOWN, ASSOCF_IS_PROTOCOL, ASSOCSTR_FRIENDLYAPPNAME, AssocQueryStringW,
        };
        use windows::core::{HSTRING, PCWSTR, PWSTR};
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` and `len` describe the same live buffer; the call writes at most `len`.
        let ok = unsafe {
            AssocQueryStringW(
                ASSOCF_IS_PROTOCOL | ASSOCF_INIT_IGNOREUNKNOWN,
                ASSOCSTR_FRIENDLYAPPNAME,
                &HSTRING::from(scheme),
                PCWSTR::null(),
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
            )
        }
        .is_ok();
        let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
        (ok && end > 0).then(|| String::from_utf16_lossy(&buf[..end]))
    }
    #[cfg(not(windows))]
    {
        let _ = scheme;
        None
    }
}

/// Opens a link in its desktop app. `url` must come from `url_util::external_app_url`.
pub fn open_external_app(url: String) {
    #[cfg(windows)]
    // Own thread: some handlers take seconds to answer. They also need COM to be started.
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{HSTRING, PCWSTR, w};
        // SAFETY: COM is started and stopped on this thread; the strings outlive the call.
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let result = ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(url),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
            if result.0 as isize <= 32 {
                tracing::warn!(code = result.0 as isize, "could not open the desktop app for a link");
            }
            if com.is_ok() {
                CoUninitialize();
            }
        }
    });
    #[cfg(not(windows))]
    let _ = url;
}

/// System-wide keyboard shortcut; released when dropped.
pub struct GlobalHotkey {
    #[cfg(windows)]
    thread_id: u32,
    #[cfg(windows)]
    thread: Option<std::thread::JoinHandle<()>>,
}

impl GlobalHotkey {
    /// Calls `on_press` (on a private thread) for `chord`. `None` when it is unusable or another
    /// app already owns it.
    pub fn register(chord: &str, on_press: impl Fn() + Send + 'static) -> Option<Self> {
        #[cfg(windows)]
        {
            use windows::Win32::System::Threading::GetCurrentThreadId;
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
            };
            use windows::Win32::UI::WindowsAndMessaging::{
                GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, WM_HOTKEY,
            };
            let (ctrl, alt, shift, vk) = arona_core::shortcuts::chord_to_vk(chord)?;
            let (tx, rx) = std::sync::mpsc::channel();
            let thread = std::thread::spawn(move || {
                let mut mods = MOD_NOREPEAT;
                for (on, m) in [(ctrl, MOD_CONTROL), (alt, MOD_ALT), (shift, MOD_SHIFT)] {
                    if on {
                        mods |= m;
                    }
                }
                // SAFETY: the hotkey belongs to this thread, which registers it, reads its
                // messages and removes it again.
                unsafe {
                    if RegisterHotKey(None, 1, mods, u32::from(vk)).is_err() {
                        let _ = tx.send(None);
                        return;
                    }
                    let mut msg = MSG::default();
                    // Creates the message queue, so the quit message in `drop` always arrives.
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    let _ = tx.send(Some(GetCurrentThreadId()));
                    // Ends on WM_QUIT (0) or an error (-1).
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        if msg.message == WM_HOTKEY {
                            on_press();
                        }
                    }
                    let _ = UnregisterHotKey(None, 1);
                }
            });
            rx.recv().ok().flatten().map(|thread_id| Self { thread_id, thread: Some(thread) })
        }
        #[cfg(not(windows))]
        {
            let _ = (chord, on_press);
            None
        }
    }
}

#[cfg(windows)]
impl Drop for GlobalHotkey {
    fn drop(&mut self) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
        // SAFETY: only posts a message; a thread that is already gone makes the call fail.
        let posted = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        // Wait until the shortcut is free, so registering it again right away works.
        if posted.is_ok() && let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Moves Win32 keyboard focus back from a child webview HWND to the host GPUI window.
pub fn reclaim_win32_focus(window: &Window) {
    #[cfg(windows)]
    if let Some(ParentWindowHandle::Win32(raw)) = hwnd_from_window(window) {
        // SAFETY: plain Win32 call on this window's own handle.
        // Only when a webview child holds focus: SetFocus across the CEF thread's attached input
        // queue waits on that thread, and doing it on every new tab / field click stalls input.
        unsafe {
            use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
            let hwnd = windows::Win32::Foundation::HWND(raw as *mut std::ffi::c_void);
            if GetFocus() != hwnd {
                let _ = SetFocus(Some(hwnd));
            }
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// Resolves `<id>.ico` from `<exe dir>/setup/icons/` or the repo dev assets directory.
pub fn resolve_app_icon_path(icon_id: &str) -> Option<PathBuf> {
    let valid_id = arona_core::model::APP_ICON_PRESETS
        .iter()
        .find(|(id, _)| *id == icon_id.trim())
        .map(|(id, _)| *id)?;
    let filename = format!("{valid_id}.ico");
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let installed = parent.join("setup").join("icons").join(&filename);
        if installed.is_file() {
            return Some(installed);
        }
    }
    // Repo copy for dev builds only: release binaries must not embed the build machine's paths.
    #[cfg(debug_assertions)]
    {
        let dev = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../arona_app/assets/setup/icons"
        ))
        .join(&filename);
        return dev.is_file().then_some(dev);
    }
    #[cfg(not(debug_assertions))]
    None
}

/// Screen and logical bounds of the browser client area and website viewport.
#[derive(Debug, Clone, Copy)]
pub struct PageArea {
    /// Whole browser client area on screen `[x, y, width, height]` in physical pixels.
    pub window_screen_px: [i32; 4],
    /// Whole browser client area in logical GPUI pixels.
    pub window_bounds: gpui::Bounds<gpui::Pixels>,
    /// Website viewport on screen `[x, y, width, height]` in physical pixels.
    pub page_screen_px: [i32; 4],
    /// Website viewport relative to the browser client origin `[left, top, width, height]` in logical pixels.
    pub page_rel_logical: [f32; 4],
}

/// Where the focused browser client area and website view are on screen. Updated on layout sync
/// and window activation; the Command Bar centres on the whole window while blurring only the page.
pub static PAGE_AREA: parking_lot::Mutex<Option<PageArea>> = parking_lot::Mutex::new(None);

/// Returns whether Windows' "Transparency effects" toggle is enabled (`EnableTransparency != 0`).
/// When off, Windows DWM forces Acrylic and Mica backdrops to render solid opaque.
pub fn windows_transparency_enabled() -> bool {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
        use windows::core::w;

        let mut value: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("EnableTransparency"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut value as *mut u32) as *mut c_void),
                Some(&mut size),
            )
            .is_ok()
        };
        if ok { value != 0 } else { true }
    }
    #[cfg(not(windows))]
    true
}

/// Applies Acrylic frosted-glass intensity (`ACCENT_ENABLE_ACRYLICBLURBEHIND`) with a theme-tinted
/// `(rgb, frost_alpha)` gradient color so Light / Medium / Heavy frost levels are visibly distinct.
/// Returns `false` if the Win32 HWND is not ready yet so the caller can retry on the next render.
pub fn apply_window_frost(window: &Window, rgb: u32, frost_alpha: u8) -> bool {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        use windows::core::PCSTR;

        #[repr(C)]
        struct AccentPolicy {
            accent_state: u32,
            accent_flags: u32,
            gradient_color: u32,
            animation_id: u32,
        }
        #[repr(C)]
        struct WindowCompositionAttribData {
            attrib: u32,
            pv_data: *mut c_void,
            cb_data: usize,
        }

        let Some(ParentWindowHandle::Win32(raw)) = hwnd_from_window(window) else {
            return false;
        };
        let r = ((rgb >> 16) & 0xFF) as u32;
        let g = ((rgb >> 8) & 0xFF) as u32;
        let b = (rgb & 0xFF) as u32;
        let a = u32::from(frost_alpha.max(1));
        unsafe {
            type SetWcaFn =
                unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;
            let Ok(user32) = GetModuleHandleA(PCSTR(c"user32.dll".as_ptr().cast())) else {
                return true;
            };
            let Some(proc) = GetProcAddress(user32, PCSTR(c"SetWindowCompositionAttribute".as_ptr().cast()))
            else {
                return true;
            };
            let set_wca: SetWcaFn = std::mem::transmute(proc);
            let mut accent = AccentPolicy {
                accent_state: 4, // ACCENT_ENABLE_ACRYLICBLURBEHIND
                accent_flags: 0,
                gradient_color: r | (g << 8) | (b << 16) | (a << 24),
                animation_id: 0,
            };
            let mut data = WindowCompositionAttribData {
                attrib: 0x13, // WCA_ACCENT_POLICY
                pv_data: (&mut accent as *mut AccentPolicy).cast(),
                cb_data: std::mem::size_of::<AccentPolicy>(),
            };
            let _ = set_wca(HWND(raw as *mut c_void), &mut data);
        }
        true
    }
    #[cfg(not(windows))]
    {
        let _ = (window, rgb, frost_alpha);
        true
    }
}

/// Syncs Windows 11 DWM dark/light frame polarity (`DWMWA_USE_IMMERSIVE_DARK_MODE`) so Mica and
/// Acrylic backdrops match the active Space theme even when it differs from the OS theme.
/// Returns `false` if the Win32 HWND is not ready yet so the caller can retry on the next render.
pub fn set_window_dark_mode(window: &Window, dark: bool) -> bool {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

        let Some(ParentWindowHandle::Win32(raw)) = hwnd_from_window(window) else {
            return false;
        };
        let enabled: i32 = i32::from(dark);
        unsafe {
            let _ = DwmSetWindowAttribute(
                HWND(raw as *mut c_void),
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&enabled as *const i32) as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
        }
        true
    }
    #[cfg(not(windows))]
    {
        let _ = (window, dark);
        true
    }
}

/// Displays or hides a non-activating, click-through bottom-left hover link pill above the page.
/// Uses an owned Win32 layered popup with DWM rounded corners so it renders cleanly over CEF views.
pub fn sync_hover_link_pill(
    window: &Window,
    text: Option<&str>,
    bg_rgb: u32,
    accent_rgb: u32,
    text_rgb: u32,
    bottom_offset_logical: f32,
) {
    #[cfg(windows)]
    win_hover_pill::sync(window, text, bg_rgb, accent_rgb, text_rgb, bottom_offset_logical);
    #[cfg(not(windows))]
    let _ = (window, text, bg_rgb, accent_rgb, text_rgb, bottom_offset_logical);
}

#[cfg(windows)]
mod win_hover_pill {
    use std::ffi::c_void;
    use std::sync::Once;

    use parking_lot::Mutex;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL,
        DwmSetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CLEARTYPE_QUALITY, CreateFontW, CreateSolidBrush, DT_END_ELLIPSIS, DT_NOPREFIX,
        DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, Ellipse, EndPaint, FONT_CHARSET,
        FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FillRect, GetDC, GetTextExtentPoint32W,
        HFONT, InvalidateRect, PAINTSTRUCT, ReleaseDC, SelectObject, SetBkMode, SetTextColor,
        TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, GetCursorPos, GetForegroundWindow, HWND_TOP, IsIconic,
        KillTimer, LWA_ALPHA, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
        SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow, WNDCLASSW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
    };
    use windows::core::PCWSTR;

    use super::{PAGE_AREA, ParentWindowHandle, Window, hwnd_from_window};

    const CLASS_NAME: &[u16] = &[
        b'A' as u16, b'r' as u16, b'o' as u16, b'n' as u16, b'a' as u16, b'H' as u16, b'o' as u16,
        b'v' as u16, b'e' as u16, b'r' as u16, b'P' as u16, b'i' as u16, b'l' as u16, b'l' as u16,
        0,
    ];
    const FONT_NAME: &[u16] = &[
        b'S' as u16, b'e' as u16, b'g' as u16, b'o' as u16, b'e' as u16, b' ' as u16, b'U' as u16,
        b'I' as u16, 0,
    ];

    struct PillState {
        hwnd: isize,
        owner: isize,
        visible: bool,
        text: String,
        /// Set when auto-hidden on leave so returning to blank page space won't re-show a stale URL.
        suppressed_text: Option<String>,
        rect: [i32; 4],
        bg_rgb: u32,
        accent_rgb: u32,
        text_rgb: u32,
        scale_x100: i32,
    }

    static STATE: Mutex<Option<PillState>> = Mutex::new(None);
    static REGISTER_ONCE: Once = Once::new();

    fn rgb_to_colorref(rgb: u32) -> COLORREF {
        COLORREF(((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff))
    }

    fn blend_rgb(a: u32, b: u32, t: f32) -> u32 {
        let mix = |ca: u32, cb: u32| -> u32 {
            ((ca as f32) * (1.0 - t) + (cb as f32) * t).round().clamp(0.0, 255.0) as u32
        };
        (mix((a >> 16) & 0xff, (b >> 16) & 0xff) << 16)
            | (mix((a >> 8) & 0xff, (b >> 8) & 0xff) << 8)
            | mix(a & 0xff, b & 0xff)
    }

    unsafe fn create_pill_font(scale: f32) -> HFONT {
        let font_h = -((12.0 * scale).round().max(10.0) as i32);
        unsafe {
            CreateFontW(
                font_h,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                FONT_CHARSET(1),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                PCWSTR(FONT_NAME.as_ptr()),
            )
        }
    }

    const HIDE_TIMER_ID: usize = 1;
    const HIDE_TIMER_MS: u32 = 80;

    fn cursor_in_page_and_active(owner_raw: isize) -> bool {
        let Some(page) = *PAGE_AREA.lock() else {
            return false;
        };
        let [px_left, px_top, px_w, px_h] = page.page_screen_px;
        if px_w < 80 || px_h < 40 {
            return false;
        }
        unsafe {
            let owner = HWND(owner_raw as *mut c_void);
            if GetForegroundWindow() != owner || IsIconic(owner).as_bool() {
                return false;
            }
            let mut pt = POINT::default();
            GetCursorPos(&mut pt).is_ok()
                && pt.x >= px_left
                && pt.x < px_left + px_w
                && pt.y >= px_top
                && pt.y < px_top + px_h
        }
    }

    fn hide_pill(st: &mut PillState, suppress_current: bool) {
        if suppress_current && !st.text.is_empty() {
            st.suppressed_text = Some(st.text.clone());
        }
        if st.visible {
            st.visible = false;
            let hwnd = HWND(st.hwnd as *mut c_void);
            unsafe {
                let _ = KillTimer(Some(hwnd), HIDE_TIMER_ID);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        const WM_PAINT: u32 = 0x000F;
        const WM_ERASEBKGND: u32 = 0x0014;
        const WM_TIMER: u32 = 0x0113;
        if msg == WM_ERASEBKGND {
            return LRESULT(1);
        }
        if msg == WM_TIMER && wparam.0 == HIDE_TIMER_ID {
            let mut guard = STATE.lock();
            if let Some(st) = guard.as_mut()
                && st.visible
                && !cursor_in_page_and_active(st.owner)
            {
                hide_pill(st, true);
            }
            return LRESULT(0);
        }
        if msg == WM_PAINT {
            let snapshot = {
                let guard = STATE.lock();
                guard.as_ref().map(|s| {
                    (s.text.clone(), s.bg_rgb, s.accent_rgb, s.text_rgb, s.scale_x100)
                })
            };
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                if let Some((text, bg_rgb, accent_rgb, text_rgb, scale_x100)) = snapshot {
                    let scale = (scale_x100 as f32 / 100.0).max(0.75);
                    let mut rc = RECT::default();
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);

                    let bg_brush = CreateSolidBrush(rgb_to_colorref(bg_rgb));
                    FillRect(hdc, &rc, bg_brush);
                    let _ = DeleteObject(bg_brush.into());

                    // Small accent dot matching the floating toast pill aesthetic.
                    let dot_r = (2.5 * scale).round().max(2.0) as i32;
                    let dot_cx = (12.0 * scale).round() as i32;
                    let dot_cy = (rc.top + rc.bottom) / 2;
                    let dot_brush = CreateSolidBrush(rgb_to_colorref(accent_rgb));
                    let old_brush = SelectObject(hdc, dot_brush.into());
                    let _ = Ellipse(
                        hdc,
                        dot_cx - dot_r,
                        dot_cy - dot_r,
                        dot_cx + dot_r + 1,
                        dot_cy + dot_r + 1,
                    );
                    SelectObject(hdc, old_brush);
                    let _ = DeleteObject(dot_brush.into());

                    let font = create_pill_font(scale);
                    let old_font = SelectObject(hdc, font.into());
                    SetBkMode(hdc, TRANSPARENT);
                    SetTextColor(hdc, rgb_to_colorref(text_rgb));

                    let mut text_rc = RECT {
                        left: (22.0 * scale).round() as i32,
                        top: rc.top,
                        right: (rc.right - (10.0 * scale).round() as i32).max(rc.left + 4),
                        bottom: rc.bottom,
                    };
                    let mut wide: Vec<u16> = text.encode_utf16().collect();
                    let _ = DrawTextW(
                        hdc,
                        &mut wide,
                        &mut text_rc,
                        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                    SelectObject(hdc, old_font);
                    let _ = DeleteObject(font.into());
                }
                let _ = EndPaint(hwnd, &ps);
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub fn sync(
        window: &Window,
        text: Option<&str>,
        bg_rgb: u32,
        accent_rgb: u32,
        text_rgb: u32,
        bottom_offset_logical: f32,
    ) {
        let clean = text
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|url| {
                url.strip_prefix("https://")
                    .or_else(|| url.strip_prefix("http://"))
                    .unwrap_or(url)
            });

        let Some(display) = clean else {
            if let Some(st) = STATE.lock().as_mut() {
                st.suppressed_text = None;
                hide_pill(st, false);
            }
            return;
        };

        let Some(ParentWindowHandle::Win32(owner_raw)) = hwnd_from_window(window) else {
            return;
        };
        let Some(page) = *PAGE_AREA.lock() else {
            return;
        };
        let [px_left, px_top, px_w, px_h] = page.page_screen_px;
        if px_w < 80 || px_h < 40 {
            return;
        }
        // Hide immediately if the cursor left the webpage (or the window lost focus / minimized)
        // even when CEF didn't emit an empty status message.
        if !cursor_in_page_and_active(owner_raw) {
            if let Some(st) = STATE.lock().as_mut() {
                hide_pill(st, true);
            }
            return;
        }
        // Returning to blank space inside the page after leaving must not re-show a stale URL.
        if STATE
            .lock()
            .as_ref()
            .is_some_and(|st| st.suppressed_text.as_deref() == Some(display))
        {
            return;
        }

        let scale = window.scale_factor().max(0.75);
        let scale_x100 = (scale * 100.0).round() as i32;
        let pill_h = (28.0 * scale).round() as i32;
        let max_w = ((440.0 * scale).round() as i32).min(px_w - (28.0 * scale).round() as i32).max(96);

        let text_w = unsafe {
            let hdc = GetDC(None);
            let font = create_pill_font(scale);
            let old = SelectObject(hdc, font.into());
            let wide: Vec<u16> = display.encode_utf16().collect();
            let mut sz = SIZE::default();
            let _ = GetTextExtentPoint32W(hdc, &wide, &mut sz);
            SelectObject(hdc, old);
            let _ = DeleteObject(font.into());
            ReleaseDC(None, hdc);
            sz.cx
        };

        let pill_w = (text_w + (34.0 * scale).round() as i32).clamp((80.0 * scale).round() as i32, max_w);
        let margin_x = (12.0 * scale).round() as i32;
        let margin_y = ((12.0 + bottom_offset_logical) * scale).round() as i32;
        let x = px_left + margin_x;
        let y = (px_top + px_h - pill_h - margin_y).max(px_top + 4);
        let rect = [x, y, pill_w, pill_h];

        let mut guard = STATE.lock();
        let need_create = guard.as_ref().is_none_or(|st| st.owner != owner_raw);
        if need_create {
            if let Some(old) = guard.take() {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(HWND(
                        old.hwnd as *mut c_void,
                    ));
                }
            }
            let hinst = unsafe { GetModuleHandleW(None).ok() };
            REGISTER_ONCE.call_once(|| unsafe {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: hinst.unwrap_or_default().into(),
                    lpszClassName: PCWSTR(CLASS_NAME.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);
            });
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                    PCWSTR(CLASS_NAME.as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP,
                    x,
                    y,
                    pill_w,
                    pill_h,
                    Some(HWND(owner_raw as *mut c_void)),
                    None,
                    hinst.map(Into::into),
                    None,
                )
            };
            let Ok(hwnd) = hwnd else {
                return;
            };
            unsafe {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 244, LWA_ALPHA);
                let pref = DWMWCP_ROUNDSMALL;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&pref as *const _) as *const c_void,
                    std::mem::size_of_val(&pref) as u32,
                );
            }
            *guard = Some(PillState {
                hwnd: hwnd.0 as isize,
                owner: owner_raw,
                visible: false,
                text: String::new(),
                suppressed_text: None,
                rect: [0; 4],
                bg_rgb: 0,
                accent_rgb: 0,
                text_rgb: 0,
                scale_x100: 0,
            });
        }

        let Some(st) = guard.as_mut() else {
            return;
        };
        let border_changed = st.bg_rgb != bg_rgb || st.accent_rgb != accent_rgb;
        let dirty = !st.visible
            || st.text != display
            || st.rect != rect
            || border_changed
            || st.text_rgb != text_rgb
            || st.scale_x100 != scale_x100;
        if !dirty {
            return;
        }
        st.text.clear();
        st.text.push_str(display);
        st.suppressed_text = None;
        st.rect = rect;
        st.bg_rgb = bg_rgb;
        st.accent_rgb = accent_rgb;
        st.text_rgb = text_rgb;
        st.scale_x100 = scale_x100;
        st.visible = true;
        let hwnd = HWND(st.hwnd as *mut c_void);
        drop(guard);

        unsafe {
            if border_changed {
                let border = rgb_to_colorref(blend_rgb(bg_rgb, accent_rgb, 0.55));
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_BORDER_COLOR,
                    (&border as *const _) as *const c_void,
                    std::mem::size_of_val(&border) as u32,
                );
            }
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                x,
                y,
                pill_w,
                pill_h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = SetTimer(Some(hwnd), HIDE_TIMER_ID, HIDE_TIMER_MS, None);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

#[cfg(all(test, windows))]
mod external_app_tests {
    use super::*;

    #[test]
    fn unknown_schemes_have_no_app() {
        assert_eq!(app_name_for_scheme("arona-test-no-such-app"), None);
        // Known on every Windows install.
        assert!(app_name_for_scheme("https").is_some() || app_name_for_scheme("ms-settings").is_some());
    }

    #[test]
    fn global_hotkey_is_exclusive_and_released_on_drop() {
        const CHORD: &str = "Ctrl+Alt+Shift+F23";
        let first = GlobalHotkey::register(CHORD, || {}).expect("free chord");
        assert!(GlobalHotkey::register(CHORD, || {}).is_none());
        drop(first);
        assert!(GlobalHotkey::register(CHORD, || {}).is_some());
        assert!(GlobalHotkey::register("Ctrl+Nope", || {}).is_none());
    }
}
