//! CPU priority and Windows power throttling (EcoQoS) of Arona and its Chromium processes.
//!
//! Chromium already does this well: hidden tabs idle and throttled, the graphics process above
//! normal. Arona only keeps Windows from throttling the rest, and steps back to "below normal" while
//! a game runs (Game mode) or another program is in front (Efficiency mode). Chromium never uses that
//! class, so idle is always its own choice for a hidden tab, and stays.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use windows::Win32::Foundation::{CloseHandle, HANDLE, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, GetCurrentThread, GetCurrentThreadId, GetPriorityClass,
    GetProcessInformation, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess,
    PROCESS_CREATION_FLAGS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, ProcessPowerThrottling,
    SetPriorityClass, SetProcessInformation, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, KillTimer, MSG,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetTimer, WM_APP, WM_TIMER,
};

const OFF: u8 = 0;
const ON: u8 = 1;
const WINDOWS_DECIDES: u8 = 2;

const IDLE: u32 = IDLE_PRIORITY_CLASS.0;
const SLOW: u32 = BELOW_NORMAL_PRIORITY_CLASS.0;
const NORMAL: u32 = NORMAL_PRIORITY_CLASS.0;

static MODE: AtomicU8 = AtomicU8::new(WINDOWS_DECIDES);
static GAME_RUNNING: AtomicBool = AtomicBool::new(false);

type WinEventProc = unsafe extern "system" fn(isize, u32, isize, i32, i32, u32, u32);
#[link(name = "user32")]
unsafe extern "system" {
    fn SetWinEventHook(
        first: u32,
        last: u32,
        module: isize,
        callback: WinEventProc,
        process: u32,
        thread: u32,
        flags: u32,
    ) -> isize;
}
const EVENT_SYSTEM_FOREGROUND: u32 = 3;

#[link(name = "gdi32")]
unsafe extern "system" {
    /// GPU scheduler priority: 1 is below normal, 2 is normal.
    fn D3DKMTSetProcessSchedulingPriorityClass(process: *mut c_void, class: i32) -> i32;
}

/// `Some(true)`: Efficiency mode. `Some(false)`: Windows never throttles what is in use.
/// `None`: leave it to Windows.
pub(super) fn set_mode(mode: Option<bool>) {
    let mode = match mode {
        Some(false) => OFF,
        Some(true) => ON,
        None => WINDOWS_DECIDES,
    };
    MODE.store(mode, Ordering::Relaxed);
    apply_now();
}

pub(super) fn set_game_running(running: bool) {
    GAME_RUNNING.store(running, Ordering::Relaxed);
    apply_now();
}

/// Wakes the thread that applies all this, or starts it.
fn apply_now() {
    static THREAD: OnceLock<u32> = OnceLock::new();
    let thread = *THREAD.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new().name("arona-priority".into()).spawn(move || watch(&tx));
        rx.recv().unwrap_or_default()
    });
    // SAFETY: posting to a thread that is gone just fails.
    let _ = unsafe { PostThreadMessageW(thread, WM_APP, WPARAM(0), LPARAM(0)) };
}

unsafe extern "system" fn on_foreground(_: isize, _: u32, _: isize, _: i32, _: i32, _: u32, _: u32) {
    if MODE.load(Ordering::Relaxed) == ON {
        // SAFETY: runs on the `watch` thread, which has a message queue.
        let _ = unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_APP, WPARAM(0), LPARAM(0)) };
    }
}

/// Applies the mode when it changes, when another window comes to the front, and every few seconds
/// for tabs opened since.
fn watch(ready: &std::sync::mpsc::Sender<u32>) {
    let mut slowed = HashMap::new();
    let mut timer = 0;
    let mut game_ran = false;
    // SAFETY: a plain message loop; the hook lives as long as the thread, which never ends.
    unsafe {
        // Or it would wait for its turn behind everything Arona has just stepped back for.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let mut msg = MSG::default();
        // Creates the message queue, so `apply_now` can post to it.
        let _ = PeekMessageW(&mut msg, None, WM_APP, WM_APP, PM_NOREMOVE);
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0, on_foreground, 0, 0, 0);
        let _ = ready.send(GetCurrentThreadId());
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message != WM_APP && msg.message != WM_TIMER {
                DispatchMessageW(&msg);
                continue;
            }
            let mode = MODE.load(Ordering::Relaxed);
            let game = GAME_RUNNING.load(Ordering::Relaxed);
            let gpu_class = if game { Some(1) } else { game_ran.then_some(2) };
            game_ran = game;
            apply(mode, game, gpu_class, &mut slowed);
            // One more round after a game, for processes that were just starting when it ended.
            if mode == WINDOWS_DECIDES && gpu_class.is_none() {
                let _ = KillTimer(None, timer);
            } else {
                timer = SetTimer(None, timer, if mode == ON || game { 5_000 } else { 30_000 }, None);
            }
        }
    }
}

/// The class a process should have and, while it is slowed down, the one to give back later.
/// `None`: leave it alone, it is a hidden tab.
fn plan(step_back: bool, class: u32, slowed: Option<u32>) -> Option<(u32, Option<u32>)> {
    // Not known although slow: started by Arona while that was slowed down itself.
    let normal = match class {
        IDLE => return None,
        SLOW => slowed.unwrap_or(NORMAL),
        _ => class,
    };
    Some(if step_back { (SLOW, Some(normal)) } else { (normal, None) })
}

/// `slowed` is the class each process had before it was slowed down.
fn apply(mode: u8, game: bool, gpu_class: Option<i32>, slowed: &mut HashMap<u32, u32>) {
    let own = std::process::id();
    let mut front = 0;
    // SAFETY: window queries only.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut front)) };
    // Nobody is in front for a moment while windows change.
    let away = mode == ON && front != 0 && front != own;
    let mut still_slowed = HashMap::new();
    for pid in super::own_processes() {
        // SAFETY: the handle is closed below; the calls fail if the process has just ended.
        unsafe {
            let access = PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION;
            let Ok(process) = OpenProcess(access, false, pid) else { continue };
            let class = GetPriorityClass(process);
            // Arona itself is no tab: it is idle if an idle program started it.
            let seen = if pid == own && class == IDLE { SLOW } else { class };
            if let Some((new, give_back)) = plan(away || game, seen, slowed.get(&pid).copied()) {
                if new != class {
                    let _ = SetPriorityClass(process, PROCESS_CREATION_FLAGS(new));
                }
                set_throttling(process, (mode != WINDOWS_DECIDES).then_some(away));
                still_slowed.extend(give_back.map(|c| (pid, c)));
            }
            if let Some(gpu_class) = gpu_class {
                D3DKMTSetProcessSchedulingPriorityClass(process.0, gpu_class);
            }
            let _ = CloseHandle(process);
        }
    }
    *slowed = still_slowed;
}

/// `Some(true)` throttled, `Some(false)` never, `None` Windows decides. Keeps the other flags:
/// Chromium asks for exact timers in its graphics and audio processes.
unsafe fn set_throttling(process: HANDLE, throttle: Option<bool>) {
    const SPEED: u32 = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    let size = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..Default::default()
    };
    let bit = |on: bool| if on { SPEED } else { 0 };
    unsafe {
        let _ = GetProcessInformation(process, ProcessPowerThrottling, (&raw mut state).cast(), size);
        state.ControlMask = state.ControlMask & !SPEED | bit(throttle.is_some());
        state.StateMask = state.StateMask & !SPEED | bit(throttle == Some(true));
        let _ = SetProcessInformation(process, ProcessPowerThrottling, (&raw const state).cast(), size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION as TIMER,
    };

    const ABOVE: u32 = 0x8000;

    #[test]
    fn hidden_tabs_stay_chromiums_business() {
        for (step_back, slowed) in [(false, None), (true, None), (false, Some(NORMAL)), (true, Some(NORMAL))] {
            assert_eq!(plan(step_back, IDLE, slowed), None);
        }
    }

    #[test]
    fn steps_back_and_restores_everything() {
        for class in [NORMAL, ABOVE] {
            assert_eq!(plan(false, class, None), Some((class, None)), "in use: as Chromium set it");
            assert_eq!(plan(true, class, None), Some((SLOW, Some(class))));
            assert_eq!(plan(true, SLOW, Some(class)), Some((SLOW, Some(class))), "still away");
            assert_eq!(plan(false, SLOW, Some(class)), Some((class, None)), "back");
        }
        // Started while Arona was away: nothing to give back is known.
        assert_eq!(plan(true, SLOW, None), Some((SLOW, Some(NORMAL))));
        assert_eq!(plan(false, SLOW, None), Some((NORMAL, None)));
    }

    #[test]
    fn throttling_keeps_the_timer_flag() {
        let size = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
        let mut state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: TIMER,
            StateMask: 0,
        };
        // SAFETY: only this test process is changed.
        unsafe {
            let me = GetCurrentProcess();
            SetProcessInformation(me, ProcessPowerThrottling, (&raw const state).cast(), size).unwrap();
            for (throttle, control, on) in [
                (Some(true), TIMER | PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_EXECUTION_SPEED),
                (Some(false), TIMER | PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0),
                (None, TIMER, 0),
            ] {
                set_throttling(me, throttle);
                GetProcessInformation(me, ProcessPowerThrottling, (&raw mut state).cast(), size).unwrap();
                assert_eq!((state.ControlMask, state.StateMask), (control, on), "{throttle:?}");
            }
        }
    }
}
