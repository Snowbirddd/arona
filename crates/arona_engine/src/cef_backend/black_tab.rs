//! Finds and repairs pages that stay black, and notes what was wrong in `black-tabs.log`.
//!
//! The cause is not known yet, so every check looks at each place it can go wrong: the page window
//! hidden, Chromium's inner window left at another size, or nothing painted. The log never holds
//! page addresses.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak, mpsc};
use std::time::{Duration, Instant};

use arona_core::TabId;
use cef::*;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_PARENT, GW_CHILD, GWL_STYLE, GetAncestor, GetClientRect, GetWindow, GetWindowLongPtrW, GetWindowRect,
    IsChild, IsIconic, IsWindowVisible, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
    ShowWindow, WS_VISIBLE, WindowFromPoint,
};

use super::CefSharedState;

/// Checks after a page is shown, and after it finished loading.
const AFTER_SHOWN: &[u64] = &[400, 1500];
const AFTER_LOADED: &[u64] = &[300];
/// Repairs per loaded page when it only *looks* black: dark pages do too, and each repair re-lays it out.
const MAX_BLIND_REPAIRS: u8 = 2;
/// Brightest colour channel that still counts as black (Arona's darkest backgrounds included).
const DARK: u8 = 40;
const MAX_LOG_BYTES: u64 = 256 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Trigger {
    Shown,
    Loaded,
}

struct Check {
    due: Instant,
    shared: Weak<CefSharedState>,
    tab_id: TabId,
    trigger: Trigger,
    after_ms: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Problem {
    /// Arona shows this page, but its window is hidden.
    Hidden,
    /// Chromium's window inside the page window has another size.
    InnerSize,
    /// The page area is one dark colour.
    Dark,
}

/// What a page's windows look like right now.
#[derive(Clone, PartialEq, Eq, Debug)]
struct State {
    visible: bool,
    outer: (i32, i32),
    inner: Option<(i32, i32)>,
    /// Colours at a few points of the page; `None` while another window covers it.
    colours: Option<Vec<[u8; 3]>>,
}

fn diagnose(s: &State) -> Option<Problem> {
    if !s.visible {
        return Some(Problem::Hidden);
    }
    if s.inner.is_some_and(|i| (i.0 - s.outer.0).abs() > 1 || (i.1 - s.outer.1).abs() > 1) {
        return Some(Problem::InnerSize);
    }
    let colours = s.colours.as_ref()?;
    let first = *colours.first()?;
    (first.iter().all(|&c| c <= DARK) && colours.iter().all(|c| *c == first)).then_some(Problem::Dark)
}

/// Schedules checks for a page. Never blocks.
pub(super) fn watch(shared: &Arc<CefSharedState>, tab_id: TabId, trigger: Trigger) {
    static TX: OnceLock<mpsc::Sender<Check>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new().name("arona-black-tab".into()).spawn(move || run(rx));
        tx
    });
    let delays = match trigger {
        Trigger::Shown => AFTER_SHOWN,
        Trigger::Loaded => AFTER_LOADED,
    };
    for &after_ms in delays {
        let due = Instant::now() + Duration::from_millis(after_ms);
        let _ = tx.send(Check { due, shared: Arc::downgrade(shared), tab_id, trigger, after_ms });
    }
}

fn run(rx: mpsc::Receiver<Check>) {
    let mut queue: Vec<Check> = Vec::new();
    let mut blind_repairs: HashMap<TabId, u8> = HashMap::new();
    loop {
        let next = match queue.iter().map(|c| c.due).min() {
            Some(due) => rx.recv_timeout(due.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        match next {
            Ok(check) => {
                // A page shown again restarts its checks.
                queue.retain(|c| {
                    (c.tab_id, c.trigger, c.after_ms) != (check.tab_id, check.trigger, check.after_ms)
                });
                queue.push(check);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                let (ready, later): (Vec<_>, Vec<_>) = queue.drain(..).partition(|c| c.due <= now);
                queue = later;
                for check in ready {
                    run_check(&check, &mut blind_repairs);
                }
            }
        }
    }
}

/// The page's browser and size, if Arona currently shows it.
fn shown_view(shared: &CefSharedState, tab_id: TabId) -> Option<(Browser, (i32, i32))> {
    let views = shared.views.lock();
    let live = views.get(&tab_id)?;
    let (rect, visible) = live.last_bounds?;
    (visible && rect.width > 0 && rect.height > 0)
        .then(|| (live.browser.0.clone(), (rect.width, rect.height)))
}

fn run_check(check: &Check, blind_repairs: &mut HashMap<TabId, u8>) {
    let Some(shared) = check.shared.upgrade() else { return };
    let Some((browser, _)) = shown_view(&shared, check.tab_id) else { return };
    let Some(host) = browser.host() else { return };
    let hwnd = HWND(host.window_handle().0.cast());
    // SAFETY: window queries on a handle that may already be gone, in which case they fail.
    let on_screen = unsafe {
        let parent = GetAncestor(hwnd, GA_PARENT);
        !hwnd.0.is_null() && IsWindowVisible(parent).as_bool() && !IsIconic(parent).as_bool()
    };
    if !on_screen {
        return;
    }
    let before = read_state(hwnd);
    let Some(problem) = diagnose(&before) else { return };
    let loading = browser.is_loading() != 0;
    // A page still loading is often dark for good reason: that must not use up its repairs.
    if problem == Problem::Dark && !loading {
        blind_repairs.retain(|id, _| shared.views.lock().contains_key(id));
        let used = blind_repairs.entry(check.tab_id).or_insert(0);
        if *used >= MAX_BLIND_REPAIRS {
            return;
        }
        *used += 1;
    }
    repair(&shared, check.tab_id, hwnd);
    std::thread::sleep(Duration::from_millis(250));
    let after = read_state(hwnd);
    let result = match diagnose(&after) {
        None => "fixed",
        Some(Problem::Dark) => "still dark (may simply be a dark page)",
        Some(_) => "not fixed",
    };
    log(
        &shared,
        &format!(
            "{problem:?} {} ms after {:?}, loading={loading}: {result} | before {before:?} | after {after:?}",
            check.after_ms, check.trigger
        ),
    );
}

/// Shows the window if needed, then makes it 1px shorter for a moment. The pause matters: a change
/// that is undone at once can reach Chromium as no change at all.
fn repair(shared: &CefSharedState, tab_id: TabId, hwnd: HWND) {
    let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
    for shrink in [1, 0] {
        // Read again each time: the page may have been hidden or resized in between.
        let Some((_, (w, h))) = shown_view(shared, tab_id) else { return };
        // SAFETY: plain window calls; they fail when the window is already gone.
        unsafe {
            if GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0 == 0 {
                let _ = ShowWindow(hwnd, SW_SHOWNA);
            }
            let _ = SetWindowPos(hwnd, None, 0, 0, w, (h - shrink).max(1), flags);
        }
        if shrink == 1 {
            std::thread::sleep(Duration::from_millis(60));
        }
    }
}

fn read_state(hwnd: HWND) -> State {
    let size = |h: HWND| {
        let mut r = RECT::default();
        // SAFETY: writes only to `r`.
        unsafe { GetClientRect(h, &mut r) }.is_ok().then_some((r.right, r.bottom))
    };
    // SAFETY: window queries only.
    let (visible, inner) = unsafe {
        (
            GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0,
            GetWindow(hwnd, GW_CHILD).ok().and_then(size),
        )
    };
    let colours = if visible { read_colours(hwnd) } else { None };
    State { visible, outer: size(hwnd).unwrap_or_default(), inner, colours }
}

/// Screen colours at a 3x3 grid inside the page, or `None` when something else is in front.
fn read_colours(hwnd: HWND) -> Option<Vec<[u8; 3]>> {
    let mut r = RECT::default();
    // SAFETY: window queries, plus a screen DC that is released below.
    unsafe {
        GetWindowRect(hwnd, &mut r).ok()?;
        let points: Vec<POINT> = (1..=3)
            .flat_map(|y| (1..=3).map(move |x| (x, y)))
            .map(|(x, y)| POINT { x: r.left + (r.right - r.left) * x / 4, y: r.top + (r.bottom - r.top) * y / 4 })
            .collect();
        for &p in &points {
            let top = WindowFromPoint(p);
            if top != hwnd && !IsChild(hwnd, top).as_bool() {
                return None;
            }
        }
        let dc = GetDC(None);
        let colours = points
            .iter()
            .map(|p| {
                let c = GetPixel(dc, p.x, p.y).0;
                [c as u8, (c >> 8) as u8, (c >> 16) as u8]
            })
            .collect();
        ReleaseDC(None, dc);
        Some(colours)
    }
}

fn log(shared: &CefSharedState, line: &str) {
    use std::io::Write as _;
    let path = shared.user_data_dir.with_file_name("black-tabs.log");
    let fresh = std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG_BYTES);
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!fresh)
        .truncate(fresh)
        .open(path)
        .and_then(|mut f| writeln!(f, "unix {time} {line}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnoses_each_black_tab_cause() {
        let ok = State {
            visible: true,
            outer: (800, 600),
            inner: Some((800, 600)),
            colours: Some(vec![[255, 255, 255]; 9]),
        };
        assert_eq!(diagnose(&ok), None);
        assert_eq!(diagnose(&State { visible: false, ..ok.clone() }), Some(Problem::Hidden));
        assert_eq!(diagnose(&State { inner: Some((1, 1)), ..ok.clone() }), Some(Problem::InnerSize));
        assert_eq!(diagnose(&State { colours: Some(vec![[0, 0, 0]; 9]), ..ok.clone() }), Some(Problem::Dark));
        // Dark page with something on it, or covered by another window: leave it alone.
        let mut mixed = vec![[10, 10, 10]; 9];
        mixed[4] = [200, 200, 200];
        assert_eq!(diagnose(&State { colours: Some(mixed), ..ok.clone() }), None);
        assert_eq!(diagnose(&State { colours: None, inner: None, ..ok }), None);
    }
}
