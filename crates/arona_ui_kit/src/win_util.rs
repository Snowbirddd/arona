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
