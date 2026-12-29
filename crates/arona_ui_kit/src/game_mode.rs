//! Game mode: while a full-screen or borderless game is on screen, Arona yields GPU and CPU time.
//!
//! Detection is a heuristic: a foreground window that Direct3D reports as exclusive full screen,
//! or that covers its whole monitor without a title bar and is not a known non-game app.

/// Apps that go borderless full screen but are not games.
const NOT_GAMES: &[&str] = &[
    "explorer.exe",
    "arona.exe",
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "zen.exe",
    "vlc.exe",
    "mpv.exe",
    "mpc-hc64.exe",
    "mpc-be64.exe",
    "plex.exe",
    "jellyfinmediaplayer.exe",
    "jellyfin desktop.exe",
    "claude.exe",
    "code.exe",
    "discord.exe",
    "obs64.exe",
    "searchhost.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "lockapp.exe",
];

/// Whether a borderless foreground window should count as a game. `exe_name` is empty when the
/// process cannot be queried, which protected games (anti-cheat) can cause.
fn looks_like_game(covers_monitor: bool, maximized: bool, has_title_bar: bool, exe_name: &str) -> bool {
    covers_monitor
        && !maximized
        && !has_title_bar
        && !NOT_GAMES.iter().any(|n| exe_name.eq_ignore_ascii_case(n))
}

/// Remembers the detected game, so game mode stays on while the game is on screen even if
/// another window (on a second monitor) has focus.
#[derive(Default)]
pub struct Detector {
    game: Option<isize>,
}

/// Number of logical CPU cores available on this machine (at least 1).
pub fn logical_cpu_count() -> u32 {
    std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(1)
}

/// Builds an affinity bitmask choosing up to `core_limit` set bits from `sys_mask`.
/// Returns `sys_mask` unchanged when `core_limit == 0` or `>= sys_mask.count_ones()`.
fn compute_affinity_mask(sys_mask: usize, core_limit: u32) -> usize {
    if core_limit == 0 || sys_mask == 0 || core_limit >= sys_mask.count_ones() {
        return sys_mask;
    }
    let mut picked = 0usize;
    let mut remaining = core_limit;
    for bit in 0..usize::BITS {
        let m = 1usize << bit;
        if sys_mask & m != 0 {
            picked |= m;
            remaining -= 1;
            if remaining == 0 {
                break;
            }
        }
    }
    picked
}

/// Converts a `1..=100` CPU percentage cap to Windows' `CpuRate` hundredths-of-a-percent unit.
fn cpu_rate_hundredths(pct: u8) -> u32 {
    u32::from(pct.clamp(1, 100)) * 100
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::sync::OnceLock;

    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_CPU_RATE_CONTROL,
        JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP, JOB_OBJECT_LIMIT,
        JOB_OBJECT_LIMIT_AFFINITY, JOBOBJECT_BASIC_LIMIT_INFORMATION,
        JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0,
        JobObjectBasicLimitInformation, JobObjectCpuRateControlInformation, SetInformationJobObject,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetProcessAffinityMask, OpenProcess,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, WS_CAPTION,
    };
    use windows::core::PWSTR;

    fn covers_monitor(hwnd: HWND) -> bool {
        unsafe {
            let mut rect = RECT::default();
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if GetWindowRect(hwnd, &mut rect).is_err()
                || !GetMonitorInfoW(monitor, &mut info).as_bool()
            {
                return false;
            }
            let screen = info.rcMonitor;
            rect.left <= screen.left
                && rect.top <= screen.top
                && rect.right >= screen.right
                && rect.bottom >= screen.bottom
        }
    }

    fn exe_name(pid: u32) -> String {
        unsafe {
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return String::new();
            };
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(process);
            if !ok {
                return String::new();
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            path.rsplit('\\').next().unwrap_or_default().to_owned()
        }
    }

    /// The window handle, if it is still on screen and covering its monitor.
    pub fn still_on_screen(raw: isize) -> bool {
        let hwnd = HWND(raw as *mut c_void);
        unsafe {
            IsWindow(Some(hwnd)).as_bool()
                && IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && covers_monitor(hwnd)
        }
    }

    fn foreground_window_and_pid() -> Option<(HWND, u32)> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            Some((hwnd, pid))
        }
    }

    /// Whether an Arona window currently owns foreground focus.
    pub fn arona_is_foreground() -> bool {
        foreground_window_and_pid()
            .is_some_and(|(_, pid)| pid == unsafe { GetCurrentProcessId() })
    }

    pub fn foreground_game() -> Option<isize> {
        let (hwnd, pid) = foreground_window_and_pid()?;
        unsafe {
            if pid == GetCurrentProcessId() {
                return None;
            }
            let exclusive = SHQueryUserNotificationState()
                .is_ok_and(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN);
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let game = exclusive
                || super::looks_like_game(
                    covers_monitor(hwnd),
                    IsZoomed(hwnd).as_bool(),
                    style & WS_CAPTION.0 == WS_CAPTION.0,
                    &exe_name(pid),
                );
            game.then_some(hwnd.0 as isize)
        }
    }

    static CPU_LIMIT_JOB: OnceLock<Option<isize>> = OnceLock::new();

    fn ensure_cpu_limit_job() -> Option<HANDLE> {
        let raw = *CPU_LIMIT_JOB.get_or_init(|| unsafe {
            let Ok(job) = CreateJobObjectW(None, None) else {
                tracing::warn!("CreateJobObjectW failed; CPU limits unavailable");
                return None;
            };
            if let Err(err) = AssignProcessToJobObject(job, GetCurrentProcess()) {
                tracing::warn!("AssignProcessToJobObject failed: {err}");
                let _ = CloseHandle(job);
                return None;
            }
            Some(job.0 as isize)
        });
        raw.map(|r| HANDLE(r as *mut c_void))
    }

    /// Applies a logical-core affinity limit (`0` = unlimited) and a hard CPU % cap (`0` = unlimited)
    /// to Arona and all inherited CEF child processes via a Windows Job Object.
    pub fn apply_cpu_limits(core_limit: u32, cpu_cap_pct: u8) {
        let Some(job) = ensure_cpu_limit_job() else {
            return;
        };
        unsafe {
            let mut proc_mask = 0usize;
            let mut sys_mask = 0usize;
            if GetProcessAffinityMask(GetCurrentProcess(), &mut proc_mask, &mut sys_mask).is_ok()
                && sys_mask != 0
            {
                let target_mask = super::compute_affinity_mask(sys_mask, core_limit);
                let mut basic = JOBOBJECT_BASIC_LIMIT_INFORMATION {
                    LimitFlags: JOB_OBJECT_LIMIT_AFFINITY,
                    Affinity: target_mask,
                    ..Default::default()
                };
                if let Err(err) = SetInformationJobObject(
                    job,
                    JobObjectBasicLimitInformation,
                    (&basic as *const JOBOBJECT_BASIC_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_BASIC_LIMIT_INFORMATION>() as u32,
                ) {
                    tracing::warn!("SetInformationJobObject(affinity) failed: {err}");
                }
                if core_limit == 0 {
                    // Clear the job affinity flag after widening all member processes back to sys_mask.
                    basic.LimitFlags = JOB_OBJECT_LIMIT(0);
                    let _ = SetInformationJobObject(
                        job,
                        JobObjectBasicLimitInformation,
                        (&basic as *const JOBOBJECT_BASIC_LIMIT_INFORMATION).cast(),
                        size_of::<JOBOBJECT_BASIC_LIMIT_INFORMATION>() as u32,
                    );
                }
            }

            let rate_info = if cpu_cap_pct == 0 {
                JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                    ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL(0),
                    Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: 0 },
                }
            } else {
                JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                    ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE
                        | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
                    Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 {
                        CpuRate: super::cpu_rate_hundredths(cpu_cap_pct),
                    },
                }
            };
            if let Err(err) = SetInformationJobObject(
                job,
                JobObjectCpuRateControlInformation,
                (&rate_info as *const JOBOBJECT_CPU_RATE_CONTROL_INFORMATION).cast(),
                size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
            ) {
                tracing::warn!("SetInformationJobObject(cpu_rate) failed: {err}");
            }
        }
    }
}

impl Detector {
    /// Whether a game is on screen right now.
    #[cfg(windows)]
    pub fn poll(&mut self) -> bool {
        if win::arona_is_foreground() {
            return false;
        }
        if !self.game.is_some_and(win::still_on_screen) {
            self.game = win::foreground_game();
        }
        self.game.is_some()
    }

    #[cfg(not(windows))]
    pub fn poll(&mut self) -> bool {
        self.game.is_some()
    }

    pub fn forget(&mut self) {
        self.game = None;
    }
}

#[cfg(windows)]
pub use win::apply_cpu_limits;

#[cfg(not(windows))]
pub fn apply_cpu_limits(_core_limit: u32, _cpu_cap_pct: u8) {}

#[cfg(test)]
mod tests {
    use super::{compute_affinity_mask, cpu_rate_hundredths, looks_like_game};

    #[test]
    fn borderless_fullscreen_is_a_game_but_apps_and_maximized_windows_are_not() {
        assert!(looks_like_game(true, false, false, "League of Legends.exe"));
        assert!(looks_like_game(true, false, false, ""));
        assert!(!looks_like_game(false, false, false, "game.exe"));
        assert!(!looks_like_game(true, true, false, "game.exe"));
        assert!(!looks_like_game(true, false, true, "game.exe"));
        assert!(!looks_like_game(true, false, false, "VLC.exe"));
    }

    #[test]
    fn affinity_mask_and_cpu_rate_helpers_handle_bounds() {
        assert_eq!(compute_affinity_mask(0b1111_1111, 0), 0b1111_1111);
        assert_eq!(compute_affinity_mask(0b1111_1111, 4), 0b0000_1111);
        assert_eq!(compute_affinity_mask(0b1010_1010, 2), 0b0000_1010);
        assert_eq!(compute_affinity_mask(0b1111, 8), 0b1111);
        assert_eq!(cpu_rate_hundredths(25), 2500);
        assert_eq!(cpu_rate_hundredths(50), 5000);
        assert_eq!(cpu_rate_hundredths(75), 7500);
        assert_eq!(cpu_rate_hundredths(150), 10000);
    }
}
