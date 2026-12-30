//! Hands the ad blocker bundle for a document from the browser process to whichever process
//! renders it. A page on another site gets a new page process that no message from
//! `on_before_browse` reaches, so the browser fills a named shared memory section instead and
//! the page process reads it in `on_context_created`, before any page script runs.
//! Layout: `u32 url length, u32 script length, url bytes, script bytes`.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_BASIC_INFORMATION,
    MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
    VirtualQuery,
};
use windows::core::HSTRING;

const MAX_ENTRIES: usize = 64;
const MAX_BYTES: usize = 16 << 20;
const HEADER: usize = 8;

struct Section(HANDLE);
// SAFETY: a section handle is just a kernel object reference, usable from any thread.
unsafe impl Send for Section {}
impl Drop for Section {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and closed only here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct View(MEMORY_MAPPED_VIEW_ADDRESS);
impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: the view came from MapViewOfFile and is unmapped only here.
        unsafe {
            let _ = UnmapViewOfFile(self.0);
        }
    }
}

/// Oldest first. The sections stay alive (and readable) as long as the browser holds them.
static RING: Mutex<VecDeque<(String, Section, usize)>> = Mutex::new(VecDeque::new());

fn section_name(pid: u32, url: &str) -> HSTRING {
    let mut h = DefaultHasher::new();
    url.hash(&mut h);
    HSTRING::from(format!(r"Local\arona-bundle-{pid}-{:016x}", h.finish()))
}

/// Browser process: publishes `script` for `url`. An empty script only removes the entry.
pub(super) fn put(url: &str, script: &str) {
    let Ok(mut ring) = RING.lock() else { return };
    if let Some(i) = ring.iter().position(|(u, ..)| u == url) {
        ring.remove(i);
    }
    let size = HEADER + url.len() + script.len();
    if script.is_empty() || size > MAX_BYTES {
        return;
    }
    let mut total: usize = ring.iter().map(|e| e.2).sum();
    while ring.len() >= MAX_ENTRIES || total + size > MAX_BYTES {
        let Some(old) = ring.pop_front() else { break };
        total -= old.2;
    }
    let name = section_name(std::process::id(), url);
    // SAFETY: plain Win32 calls; the view is written within `size` bytes and dropped at once.
    unsafe {
        let Ok(handle) = CreateFileMappingW(
            HANDLE(usize::MAX as _), // INVALID_HANDLE_VALUE: backed by the page file
            None,
            PAGE_READWRITE,
            0,
            size as u32,
            &name,
        ) else {
            return;
        };
        let section = Section(handle);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return; // not ours; the load-start path covers it
        }
        let view = View(MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, size));
        let base = view.0.Value as *mut u8;
        if base.is_null() {
            return;
        }
        (base as *mut u32).write_unaligned(url.len() as u32);
        (base.add(4) as *mut u32).write_unaligned(script.len() as u32);
        std::ptr::copy_nonoverlapping(url.as_ptr(), base.add(HEADER), url.len());
        std::ptr::copy_nonoverlapping(script.as_ptr(), base.add(HEADER + url.len()), script.len());
        ring.push_back((url.to_owned(), section, size));
    }
}

/// Any process: the script the browser published for exactly this `url`.
pub(super) fn get(url: &str) -> Option<String> {
    let pid = std::env::var("ARONA_BROWSER_PID")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(std::process::id);
    let name = section_name(pid, url);
    // SAFETY: the view is read-only and only read within the size VirtualQuery reports.
    unsafe {
        let section = Section(OpenFileMappingW(FILE_MAP_READ.0, false, &name).ok()?);
        let view = View(MapViewOfFile(section.0, FILE_MAP_READ, 0, 0, 0));
        let base = view.0.Value as *const u8;
        if base.is_null() {
            return None;
        }
        let mut info = MEMORY_BASIC_INFORMATION::default();
        if VirtualQuery(Some(base as _), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) == 0 {
            return None;
        }
        let mapped = info.RegionSize;
        if mapped < HEADER {
            return None;
        }
        let url_len = (base as *const u32).read_unaligned() as usize;
        let script_len = (base.add(4) as *const u32).read_unaligned() as usize;
        if url_len.checked_add(script_len)? > mapped - HEADER {
            return None;
        }
        if std::slice::from_raw_parts(base.add(HEADER), url_len) != url.as_bytes() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(base.add(HEADER + url_len), script_len);
        String::from_utf8(bytes.to_vec()).ok()
    }
}
