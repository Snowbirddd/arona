//! How much of each page Chromium describes to other programs (screen readers, input methods).
//!
//! As soon as any program asks which element has the focus, Chromium describes every page in full
//! until Arona closes. On a long page that takes longer than loading it, and it stalls Chromium's
//! UI thread. Only screen readers and the like need more than what is on screen.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETSCREENREADER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

use crate::PageAccess;

/// Programs that read whole pages but may not announce themselves as a screen reader.
const ASSISTIVE_APPS: &[&str] = &[
    "narrator.exe",
    "magnify.exe",
    "voiceaccess.exe",
    "nvda.exe",
    "jfw.exe",
    "zt.exe",
    "snova.exe",
    "zdsr.exe",
    "natspeak.exe",
];

/// Clients that ask about every program they see leave a connection per program behind.
const EAGER_CLIENT_PIPES: usize = 3;

/// What Chromium is told at start-up; it can't be changed while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Description {
    /// Chromium's own behaviour: nothing until a program asks, then whole pages.
    OnRequest,
    /// The visible part of the page, always.
    OnScreen,
    /// Nothing, whoever asks.
    Never,
}

/// Set while only the visible part of pages is described.
static PARTLY: AtomicBool = AtomicBool::new(false);

pub(super) fn description() -> Description {
    let chosen = choose(crate::page_access(), assistive_app_running, || {
        let pipes = std::fs::read_dir(r"\\.\pipe\").into_iter().flatten().flatten();
        asked_by_other_program(pipes.map(|p| p.file_name().to_string_lossy().into_owned()), std::process::id())
    });
    PARTLY.store(chosen == Description::OnScreen, Ordering::Relaxed);
    chosen
}

/// True once if a screen reader has started since: Chromium can't widen its view while it runs.
pub(super) fn screen_reader_came_late() -> bool {
    PARTLY.load(Ordering::Relaxed)
        && assistive_app_running()
        && PARTLY.swap(false, Ordering::Relaxed)
}

fn choose(
    access: PageAccess,
    assistive_app: impl FnOnce() -> bool,
    asked: impl FnOnce() -> bool,
) -> Description {
    match access {
        PageAccess::Everything => Description::OnRequest,
        PageAccess::Off => Description::Never,
        // Not worth it unless someone asks: describing even the visible part has a price.
        PageAccess::Automatic if asked() && !assistive_app() => Description::OnScreen,
        PageAccess::Automatic => Description::OnRequest,
    }
}

/// Whether a UI Automation client is active: it asked Arona, or several other programs. Windows
/// names those connections `UIA_PIPE_<asked process>_<id>`.
fn asked_by_other_program(pipes: impl Iterator<Item = String>, own_pid: u32) -> bool {
    let asked: Vec<u32> = pipes
        .filter_map(|name| name.strip_prefix("UIA_PIPE_")?.split('_').next()?.parse().ok())
        .collect();
    asked.contains(&own_pid) || asked.len() >= EAGER_CLIENT_PIPES
}

fn screen_reader_announced() -> bool {
    let mut announced = windows::core::BOOL(0);
    // SAFETY: writes one BOOL.
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETSCREENREADER,
            0,
            Some((&raw mut announced).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    announced.as_bool()
}

fn assistive_app_running() -> bool {
    screen_reader_announced()
        || super::processes()
            .iter()
            .any(|(.., name)| ASSISTIVE_APPS.iter().any(|a| name.eq_ignore_ascii_case(a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_readers_always_get_whole_pages_and_nobody_pays_unasked() {
        let auto = |reader, asked| choose(PageAccess::Automatic, || reader, || asked);
        assert_eq!(auto(true, true), Description::OnRequest);
        assert_eq!(auto(true, false), Description::OnRequest);
        assert_eq!(auto(false, true), Description::OnScreen);
        assert_eq!(auto(false, false), Description::OnRequest);
        assert_eq!(choose(PageAccess::Everything, || false, || true), Description::OnRequest);
        assert_eq!(choose(PageAccess::Off, || true, || true), Description::Never);
    }

    #[test]
    fn recognises_programs_that_ask_everyone() {
        let asked = |names: &[&str]| asked_by_other_program(names.iter().map(|n| n.to_string()), 42);
        assert!(!asked(&["lsass", "UIA_PIPE_", "UIA_PIPE_x_1", "UIA_PIPE_7_ab"]));
        assert!(asked(&["UIA_PIPE_42_ab"]));
        assert!(asked(&["UIA_PIPE_7_ab", "UIA_PIPE_8_cd", "UIA_PIPE_9_ef"]));
    }
}
