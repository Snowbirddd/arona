//! Live RAM / CPU / GPU readout for the sidebar "System Usage" flyout.
//! Sampled only while the flyout is open; non-Windows builds get an empty `Default`.

#[derive(Clone, Debug, Default)]
pub struct SystemUsage {
    pub sampled: bool,
    /// Arona process tree working set, bytes.
    pub app_ram: u64,
    pub sys_ram_used: u64,
    pub sys_ram_total: u64,
    /// 0..=100
    pub sys_cpu: f32,
    pub app_cpu: f32,
    pub gpu_name: String,
    /// Bytes; `gpu_budget == 0` means unavailable.
    pub gpu_used: u64,
    pub gpu_budget: u64,
}

#[cfg(windows)]
pub use win::Sampler;

#[cfg(not(windows))]
#[derive(Default)]
pub struct Sampler;
#[cfg(not(windows))]
impl Sampler {
    pub fn sample(&mut self) -> SystemUsage {
        SystemUsage::default()
    }
}

#[cfg(windows)]
mod win {
    use super::SystemUsage;
    use std::time::Instant;
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
        DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory1,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, GetProcessTimes, GetSystemTimes, OpenProcess,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::core::Interface;

    fn ft(f: FILETIME) -> u64 {
        ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
    }

    #[derive(Default)]
    pub struct Sampler {
        prev_sys: Option<(u64, u64)>, // (idle, kernel+user) in 100ns
        prev_app: Option<(u64, Instant)>,
        gpu_name: Option<String>,
    }

    impl Sampler {
        pub fn sample(&mut self) -> SystemUsage {
            let mut u = SystemUsage { sampled: true, ..Default::default() };
            unsafe {
                let mut m = MEMORYSTATUSEX {
                    dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                    ..Default::default()
                };
                if GlobalMemoryStatusEx(&mut m).is_ok() {
                    u.sys_ram_total = m.ullTotalPhys;
                    u.sys_ram_used = m.ullTotalPhys.saturating_sub(m.ullAvailPhys);
                }

                let (mut idle, mut kernel, mut user) =
                    (FILETIME::default(), FILETIME::default(), FILETIME::default());
                if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_ok() {
                    // kernel time already includes idle time.
                    let (i, total) = (ft(idle), ft(kernel) + ft(user));
                    if let Some((pi, pt)) = self.prev_sys {
                        let dt = total.saturating_sub(pt);
                        if dt > 0 {
                            let busy = dt.saturating_sub(i.saturating_sub(pi));
                            u.sys_cpu = (busy as f32 / dt as f32 * 100.0).clamp(0.0, 100.0);
                        }
                    }
                    self.prev_sys = Some((i, total));
                }

                let (ram, cpu_time) = process_tree_stats();
                u.app_ram = ram;
                let now = Instant::now();
                if let Some((pc, pn)) = self.prev_app {
                    let wall = now.duration_since(pn).as_secs_f64() * 1e7; // 100ns units
                    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
                    if wall > 0.0 {
                        u.app_cpu = (cpu_time.saturating_sub(pc) as f64 / wall / cores * 100.0)
                            .clamp(0.0, 100.0) as f32;
                    }
                }
                self.prev_app = Some((cpu_time, now));

                if let Some((name, used, budget)) = gpu_info() {
                    self.gpu_name.get_or_insert(name);
                    u.gpu_used = used;
                    u.gpu_budget = budget;
                }
                u.gpu_name = self.gpu_name.clone().unwrap_or_default();
            }
            u
        }
    }

    /// Working set (bytes) and CPU time (100ns) summed over this process and its descendants.
    unsafe fn process_tree_stats() -> (u64, u64) {
        unsafe {
            let me = GetCurrentProcessId();
            let mut pids = vec![me];
            if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
                let mut e = PROCESSENTRY32W {
                    dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                    ..Default::default()
                };
                let mut all = Vec::new();
                if Process32FirstW(snap, &mut e).is_ok() {
                    loop {
                        all.push((e.th32ProcessID, e.th32ParentProcessID));
                        if Process32NextW(snap, &mut e).is_err() {
                            break;
                        }
                    }
                }
                let _ = CloseHandle(snap);
                // Grow the set until no new children appear.
                let mut seen: std::collections::HashSet<u32> = pids.iter().copied().collect();
                loop {
                    let before = pids.len();
                    for &(pid, parent) in &all {
                        if seen.contains(&parent) && seen.insert(pid) {
                            pids.push(pid);
                        }
                    }
                    if pids.len() == before {
                        break;
                    }
                }
            }
            let (mut ram, mut cpu) = (0u64, 0u64);
            for pid in pids {
                let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                    continue;
                };
                let mut c = PROCESS_MEMORY_COUNTERS {
                    cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                    ..Default::default()
                };
                if K32GetProcessMemoryInfo(h, &mut c, c.cb).as_bool() {
                    ram += c.WorkingSetSize as u64;
                }
                let (mut cr, mut ex, mut k, mut us) = (
                    FILETIME::default(),
                    FILETIME::default(),
                    FILETIME::default(),
                    FILETIME::default(),
                );
                if GetProcessTimes(h, &mut cr, &mut ex, &mut k, &mut us).is_ok() {
                    cpu += ft(k) + ft(us);
                }
                let _ = CloseHandle(h);
            }
            (ram, cpu)
        }
    }

    /// First hardware adapter: (name, this process's VRAM use, VRAM budget).
    unsafe fn gpu_info() -> Option<(String, u64, u64)> {
        unsafe {
            let f: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            let mut i = 0;
            while let Ok(a) = f.EnumAdapters1(i) {
                i += 1;
                let d = a.GetDesc1().ok()?;
                if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let len = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
                let name = String::from_utf16_lossy(&d.Description[..len]);
                let a3: IDXGIAdapter3 = a.cast().ok()?;
                let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                a3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info).ok()?;
                return Some((name, info.CurrentUsage, info.Budget));
            }
            None
        }
    }
}
