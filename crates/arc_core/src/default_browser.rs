//! Windows "default browser" registration under HKCU (same keys as `installer/install.ps1`).
//!
//! Windows does not let apps make themselves default; we register capabilities and then the
//! user picks Arona in `ms-settings:defaultapps`.

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
};
use windows_core::{HSTRING, PCWSTR};

/// Registered application name (matches the installer's `$AppName`).
pub const APP_NAME: &str = "Arona";
const PROG_ID: &str = "AronaURL";
const CLIENT_KEY: &str = r"Software\Clients\StartMenuInternet\Arona";

fn read_hkcu(subkey: &str, value: Option<&str>) -> Option<String> {
    let sub = HSTRING::from(subkey);
    let val = value.map(HSTRING::from);
    let val_ptr = val.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
    let mut buf = [0_u16; 1024];
    let mut cb = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &sub,
            val_ptr,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut cb),
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let len = (cb as usize / 2).saturating_sub(1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn write_hkcu(subkey: &str, value: Option<&str>, data: &str) -> Result<(), String> {
    let sub = HSTRING::from(subkey);
    let val = value.map(HSTRING::from);
    let val_ptr = val.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
    let data_w: Vec<u16> = data.encode_utf16().chain(Some(0)).collect();
    let rc = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &sub,
            val_ptr,
            REG_SZ.0,
            Some(data_w.as_ptr().cast()),
            (data_w.len() * 2) as u32,
        )
    };
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Registry write failed for HKCU\\{subkey}: {rc:?}"))
    }
}

/// True when the user's https handler (`UserChoice` ProgId) is Arona.
pub fn is_default_browser() -> bool {
    ["UserChoiceLatest", "UserChoice"]
        .iter()
        .find_map(|leaf| {
            read_hkcu(
                &format!(r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\{leaf}"),
                Some("ProgId"),
            )
        })
        .is_some_and(|id| id.eq_ignore_ascii_case(PROG_ID))
}

/// Writes the HKCU browser capability keys for `exe` when they are not registered yet.
pub fn ensure_registered(exe: &str) -> Result<(), String> {
    if read_hkcu(r"Software\RegisteredApplications", Some(APP_NAME)).is_some() {
        return Ok(());
    }
    let icon = format!("{exe},0");
    let open = format!("\"{exe}\" \"%1\"");
    let caps = format!(r"{CLIENT_KEY}\Capabilities");
    let classes = format!(r"Software\Classes\{PROG_ID}");
    let shell_cmd = format!("\"{exe}\"");
    let entries: Vec<(String, Option<&str>, &str)> = vec![
        (classes.clone(), None, "Arona HTML Document"),
        (format!(r"{classes}\DefaultIcon"), None, &icon),
        (format!(r"{classes}\shell\open\command"), None, &open),
        (CLIENT_KEY.to_owned(), None, APP_NAME),
        (format!(r"{CLIENT_KEY}\DefaultIcon"), None, &icon),
        (format!(r"{CLIENT_KEY}\shell\open\command"), None, &shell_cmd),
        (caps.clone(), Some("ApplicationName"), APP_NAME),
        (caps.clone(), Some("ApplicationDescription"), "Arona — fast, zero-AI Arc-inspired desktop browser"),
        (caps.clone(), Some("ApplicationIcon"), &icon),
        (format!(r"{caps}\Startmenu"), Some("StartMenuInternet"), APP_NAME),
        (format!(r"{caps}\URLAssociations"), Some("http"), PROG_ID),
        (format!(r"{caps}\URLAssociations"), Some("https"), PROG_ID),
        (format!(r"{caps}\FileAssociations"), Some(".htm"), PROG_ID),
        (format!(r"{caps}\FileAssociations"), Some(".html"), PROG_ID),
        // RegisteredApplications last so a partial failure retries next time.
        (r"Software\RegisteredApplications".to_owned(), Some(APP_NAME), &caps),
    ];
    for (key, value, data) in &entries {
        write_hkcu(key, *value, data)?;
    }
    Ok(())
}
