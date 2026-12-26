//! Win32/DWM non-client frame stripping for borderless `WindowKind::PopUp` windows.

#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::mem::size_of;
#[cfg(windows)]
use std::ptr::from_ref;

#[cfg(windows)]
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, RECT, WPARAM};
#[cfg(windows)]
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMNCRP_DISABLED, DWMNCRENDERINGPOLICY, DWMWA_BORDER_COLOR,
    DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    DwmSetWindowAttribute,
};
#[cfg(windows)]
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, ICON_BIG,
    ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LR_LOADFROMFILE, LR_SHARED, LoadImageW, SM_CXICON,
    SM_CXSMICON, SM_CYICON, SM_CYSMICON, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SendMessageW, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    WDA_EXCLUDEFROMCAPTURE, WM_SETICON, WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TRANSPARENT, WS_POPUP, WS_THICKFRAME,
};
#[cfg(windows)]
use windows::core::{GUID, PCWSTR};

/// Strips Win32 non-client caption/border styles and Windows 11 DWM border,
/// corner-rounding, and non-client rendering attributes from a `WindowKind::PopUp`
/// window, then shrinks the outer window rectangle to match its client area.
///
/// On non-Windows platforms this is a no-op.
#[cfg(windows)]
pub fn strip_popup_window_frame(window: &gpui::Window) {
    let hwnd = match crate::win_util::hwnd_from_window(window) {
        Some(arona_engine::ParentWindowHandle::Win32(raw)) if raw != 0 => {
            HWND(raw as *mut c_void)
        }
        _ => return,
    };

    unsafe {
        let mut wr = RECT::default();
        let mut cr = RECT::default();
        let has_rects =
            GetWindowRect(hwnd, &mut wr).is_ok() && GetClientRect(hwnd, &mut cr).is_ok();

        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let popup_style =
            (style & !(WS_CAPTION.0 | WS_THICKFRAME.0 | WS_BORDER.0 | WS_DLGFRAME.0)) | WS_POPUP.0;
        SetWindowLongPtrW(hwnd, GWL_STYLE, popup_style as isize);

        let border_color: u32 = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            from_ref(&border_color).cast::<c_void>(),
            size_of::<u32>() as u32,
        );

        let corner_pref: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            from_ref(&corner_pref).cast::<c_void>(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );

        let ncrp: DWMNCRENDERINGPOLICY = DWMNCRP_DISABLED;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY,
            from_ref(&ncrp).cast::<c_void>(),
            size_of::<DWMNCRENDERINGPOLICY>() as u32,
        );

        let cw = cr.right - cr.left;
        let ch = cr.bottom - cr.top;
        let dx = (wr.right - wr.left) - cw;
        let dy = (wr.bottom - wr.top) - ch;
        if has_rects && (dx > 0 || dy > 0) && cw > 0 && ch > 0 {
            let _ = SetWindowPos(
                hwnd,
                None,
                wr.left + dx / 2,
                wr.top + dy / 2,
                cw,
                ch,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        } else {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// Strips Win32 non-client frame styles and DWM border attributes from a popup
/// window (no-op on non-Windows platforms).
#[cfg(not(windows))]
pub fn strip_popup_window_frame(_window: &gpui::Window) {}

/// Marks a popup window as never-activating and mouse-transparent (`WS_EX_NOACTIVATE |
/// WS_EX_TRANSPARENT`), for display-only popups such as tooltips.
#[cfg(windows)]
pub fn make_popup_passive(window: &gpui::Window) {
    add_ex_style(window, WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0);
}

/// [`make_popup_passive`] for a closing popup, so clicks reach what is under it. Windows only lets
/// them through a window that is layered as well.
#[cfg(windows)]
pub(crate) fn let_clicks_through(window: &gpui::Window) {
    add_ex_style(window, WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0);
}

#[cfg(not(windows))]
pub(crate) fn let_clicks_through(_window: &gpui::Window) {}

#[cfg(windows)]
fn add_ex_style(window: &gpui::Window, bits: u32) {
    let hwnd = match crate::win_util::hwnd_from_window(window) {
        Some(arona_engine::ParentWindowHandle::Win32(raw)) if raw != 0 => {
            HWND(raw as *mut c_void)
        }
        _ => return,
    };
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex | bits) as isize);
    }
}

/// Marks a popup window as non-activating (no-op on non-Windows platforms).
#[cfg(not(windows))]
pub fn make_popup_passive(_window: &gpui::Window) {}

/// Applies the embedded Windows executable icon (resource ID `1`) to `window`
/// via `WM_SETICON` (`ICON_BIG` and `ICON_SMALL`) so taskbar and Alt+Tab show Arona.
#[cfg(windows)]
pub fn apply_app_window_icon(window: &gpui::Window) {
    apply_window_icon_preset(crate::win_util::hwnd_from_window(window), "default");
}

/// Applies either an `.ico` preset from `setup/icons/<icon_id>.ico` (when `icon_id != "default"`)
/// or the embedded executable icon resource ID `1` to `hwnd`.
#[cfg(windows)]
pub fn apply_window_icon_preset(hwnd: Option<arona_engine::ParentWindowHandle>, icon_id: &str) {
    let hwnd = match hwnd {
        Some(arona_engine::ParentWindowHandle::Win32(raw)) if raw != 0 => {
            HWND(raw as *mut c_void)
        }
        _ => return,
    };

    let custom_ico = if icon_id != "default" {
        crate::win_util::resolve_app_icon_path(icon_id)
    } else {
        None
    };

    let relaunch_icon = custom_ico
        .as_ref()
        .map(|p| format!("{},0", p.display()))
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .map(|exe| format!("{},0", exe.display()))
        });
    apply_taskbar_relaunch_properties(hwnd, relaunch_icon.as_deref());

    unsafe {
        let big_w = GetSystemMetrics(SM_CXICON).max(32);
        let big_h = GetSystemMetrics(SM_CYICON).max(32);
        let sm_w = GetSystemMetrics(SM_CXSMICON).max(16);
        let sm_h = GetSystemMetrics(SM_CYSMICON).max(16);

        if let Some(ico_path) = custom_ico {
            use std::os::windows::ffi::OsStrExt;
            let wide: Vec<u16> = ico_path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let ptr = PCWSTR(wide.as_ptr());
            if let Ok(h_big) = LoadImageW(None, ptr, IMAGE_ICON, big_w, big_h, LR_LOADFROMFILE)
                && !h_big.is_invalid()
            {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_BIG as usize)),
                    Some(LPARAM(h_big.0 as isize)),
                );
            }
            if let Ok(h_sm) = LoadImageW(None, ptr, IMAGE_ICON, sm_w, sm_h, LR_LOADFROMFILE)
                && !h_sm.is_invalid()
            {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_SMALL as usize)),
                    Some(LPARAM(h_sm.0 as isize)),
                );
            }
            return;
        }

        let Ok(hinst) = GetModuleHandleW(None) else {
            return;
        };
        let res_id = PCWSTR(1usize as *const u16);
        if let Ok(handle) = LoadImageW(
            Some(hinst.into()),
            res_id,
            IMAGE_ICON,
            big_w,
            big_h,
            LR_DEFAULTCOLOR | LR_SHARED,
        ) && !handle.is_invalid()
        {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(handle.0 as isize)),
            );
        }

        if let Ok(handle) = LoadImageW(
            Some(hinst.into()),
            res_id,
            IMAGE_ICON,
            sm_w,
            sm_h,
            LR_DEFAULTCOLOR | LR_SHARED,
        ) && !handle.is_invalid()
        {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(handle.0 as isize)),
            );
        }
    }
}

/// Stamps `AppUserModel` properties on `hwnd` so pinning Arona to the Windows taskbar
/// preserves its display name, relaunch command, and `.exe`/preset icon.
#[cfg(windows)]
fn apply_taskbar_relaunch_properties(hwnd: HWND, icon_resource: Option<&str>) {
    const AUMID_FMTID: GUID = GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3);
    const PKEY_RELAUNCH_COMMAND: PROPERTYKEY = PROPERTYKEY { fmtid: AUMID_FMTID, pid: 2 };
    const PKEY_RELAUNCH_ICON: PROPERTYKEY = PROPERTYKEY { fmtid: AUMID_FMTID, pid: 3 };
    const PKEY_RELAUNCH_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: AUMID_FMTID, pid: 4 };
    const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY { fmtid: AUMID_FMTID, pid: 5 };

    fn set_str(store: &IPropertyStore, key: &PROPERTYKEY, val: &str) {
        let pv = PROPVARIANT::from(val);
        unsafe {
            let _ = store.SetValue(key, &pv);
        }
    }

    let Ok(store) = (unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd) }) else {
        return;
    };
    set_str(&store, &PKEY_APP_USER_MODEL_ID, "dev.arona.browser");
    set_str(&store, &PKEY_RELAUNCH_NAME, "Arona");
    if let Ok(exe) = std::env::current_exe() {
        let cmd = format!("\"{}\"", exe.display());
        set_str(&store, &PKEY_RELAUNCH_COMMAND, &cmd);
    }
    if let Some(icon) = icon_resource {
        set_str(&store, &PKEY_RELAUNCH_ICON, icon);
    }
    unsafe {
        let _ = store.Commit();
    }
}

/// Applies the embedded application icon to `window` (no-op on non-Windows platforms).
#[cfg(not(windows))]
pub fn apply_app_window_icon(_window: &gpui::Window) {}

/// Applies a window icon preset by ID (no-op on non-Windows platforms).
#[cfg(not(windows))]
pub fn apply_window_icon_preset(_hwnd: Option<arona_engine::ParentWindowHandle>, _icon_id: &str) {}

/// Moves and sizes a popup to `[x, y, width, height]` in physical screen pixels.
#[cfg(windows)]
pub fn place_on_screen(window: &gpui::Window, [x, y, w, h]: [i32; 4]) {
    if let Some(arona_engine::ParentWindowHandle::Win32(raw)) = crate::win_util::hwnd_from_window(window)
        && raw != 0
    {
        unsafe {
            let _ = SetWindowPos(
                HWND(raw as *mut c_void),
                None,
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

/// Moves and sizes a popup in physical screen pixels (no-op on non-Windows platforms).
#[cfg(not(windows))]
pub fn place_on_screen(_window: &gpui::Window, _area: [i32; 4]) {}

/// Excludes `window` from screen captures (`WDA_EXCLUDEFROMCAPTURE`) so live backdrop refreshes see
/// the moving webpage underneath instead of capturing the popup itself.
#[cfg(windows)]
pub fn exclude_popup_from_capture(window: &gpui::Window) -> bool {
    if let Some(arona_engine::ParentWindowHandle::Win32(raw)) = crate::win_util::hwnd_from_window(window)
        && raw != 0
    {
        unsafe { SetWindowDisplayAffinity(HWND(raw as *mut c_void), WDA_EXCLUDEFROMCAPTURE).is_ok() }
    } else {
        false
    }
}

/// Excludes `window` from screen captures (no-op returning `false` on non-Windows platforms).
#[cfg(not(windows))]
pub fn exclude_popup_from_capture(_window: &gpui::Window) -> bool {
    false
}

/// Runs `then` with the opened window handle (or `None` if opening failed or closed immediately).
pub fn when_open<V: 'static>(
    result: gpui::Result<gpui::WindowHandle<V>>,
    cx: &mut gpui::App,
    then: impl FnOnce(Option<gpui::WindowHandle<V>>, &mut gpui::App) + 'static,
) {
    let handle = result.ok().filter(|h| h.update(cx, |_, _, _| ()).is_ok());
    then(handle, cx);
}
