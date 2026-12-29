//! CEF download handler and unique download path resolution.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use arona_core::TabId;
use cef::*;

use super::{CefSharedState, SendSync, cef_str_to_string, cef_userfree_to_string};
use crate::WebEvent;

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn sanitize_download_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let replaced: String = base
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = replaced.trim_end_matches(['.', ' ']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return "download".to_owned();
    }
    if is_windows_reserved_name(trimmed) {
        return format!("_{trimmed}");
    }
    trimmed.to_owned()
}

fn unique_download_path(dir: &Path, filename: &str) -> PathBuf {
    let safe_name = sanitize_download_filename(filename);
    let base = dir.join(&safe_name);
    if !base.exists() {
        return base;
    }
    let stem = Path::new(&safe_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = Path::new(&safe_name)
        .extension()
        .and_then(|e| e.to_str());
    for idx in 1..=999 {
        let candidate_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({idx}).{e}"),
            _ => format!("{stem} ({idx})"),
        };
        let candidate = dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    base
}

wrap_download_handler! {
    pub(super) struct AronaDownloadHandler {
        tab_id: TabId,
        shared: Arc<CefSharedState>,
    }

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> i32 {
            // Hidden background tabs may not start downloads (no surprise Save As dialogs).
            i32::from(self.shared.is_tab_visible(self.tab_id))
        }

        fn on_before_download(
            &self,
            browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 {
            let filename = sanitize_download_filename(
                &suggested_name.map(cef_str_to_string).unwrap_or_default(),
            );
            let (cef_id, url) = match download_item {
                Some(d) => (Some(d.id()), cef_userfree_to_string(&d.url())),
                None => (None, String::new()),
            };

            let mut dl_dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
            if self.shared.downloads_by_host.load(Ordering::Relaxed) {
                let page_url = browser
                    .and_then(|b| b.main_frame())
                    .map(|f| cef_userfree_to_string(&f.url()))
                    .unwrap_or_default();
                if let Some(host_folder) = arona_core::download_host_folder(&page_url, &url) {
                    dl_dir = dl_dir.join(host_folder);
                }
            }
            let _ = std::fs::create_dir_all(&dl_dir);
            let dest_path = unique_download_path(&dl_dir, &filename);
            let final_name = dest_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&filename)
                .to_owned();
            let dest_str = dest_path.to_string_lossy().into_owned();

            let _ = self.shared.tx.send(WebEvent::DownloadStarted {
                tab_id: self.tab_id,
                cef_id,
                filename: final_name,
                url,
                save_path: dest_str.clone(),
            });

            if let Some(cb) = callback {
                cb.cont(Some(&CefString::from(dest_str.as_str())), 1);
            }
            1
        }

        fn on_download_updated(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>,
        ) {
            let Some(item) = download_item else {
                return;
            };
            if item.is_valid() == 0 {
                return;
            }
            let cef_id = item.id();
            let is_in_progress = item.is_in_progress() != 0;
            let is_complete = item.is_complete() != 0;
            let is_canceled = item.is_canceled() != 0;
            let is_interrupted = item.is_interrupted() != 0;
            let is_paused = item.is_paused() != 0;
            let terminal = is_complete || is_canceled || is_interrupted;

            let now = Instant::now();
            let should_emit = {
                let mut guard = self.shared.active_downloads.lock();
                if terminal {
                    guard.remove(&cef_id);
                    true
                } else if let Some(cb) = callback {
                    let emit = guard
                        .get(&cef_id)
                        .is_none_or(|(_, last)| now.duration_since(*last) >= Duration::from_millis(120));
                    if emit {
                        guard.insert(cef_id, (SendSync(cb.clone()), now));
                    } else if let Some(entry) = guard.get_mut(&cef_id) {
                        entry.0 = SendSync(cb.clone());
                    }
                    emit
                } else {
                    true
                }
            };

            if !should_emit {
                return;
            }

            let save_path = cef_userfree_to_string(&item.full_path());
            let filename = Path::new(&save_path)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    let s = cef_userfree_to_string(&item.suggested_file_name());
                    if s.is_empty() { "download".to_owned() } else { s }
                });
            let url = cef_userfree_to_string(&item.url());
            let received_bytes = item.received_bytes().max(0) as u64;
            let total_bytes = item.total_bytes().max(0) as u64;
            let speed_bps = item.current_speed().max(0) as u64;

            let _ = self.shared.tx.send(WebEvent::DownloadUpdated {
                cef_id,
                filename,
                url,
                save_path,
                received_bytes,
                total_bytes,
                speed_bps,
                is_in_progress,
                is_complete,
                is_canceled,
                is_interrupted,
                is_paused,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{sanitize_download_filename, unique_download_path};

    #[test]
    fn unique_download_path_stays_in_dir_and_dedupes() {
        let dir = std::env::temp_dir().join(format!("arona_dl_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = unique_download_path(&dir, r"..\..\a.txt");
        assert_eq!(first, dir.join("a.txt"));
        std::fs::write(&first, b"x").unwrap();
        assert_eq!(unique_download_path(&dir, "a.txt"), dir.join("a (1).txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_download_filename_blocks_traversal_and_invalid_chars() {
        assert_eq!(sanitize_download_filename(r"..\..\evil.exe"), "evil.exe");
        assert_eq!(sanitize_download_filename(r"C:\x\a.txt"), "a.txt");
        assert_eq!(sanitize_download_filename("a/b/c:d*e?f.zip"), "c_d_e_f.zip");
        assert_eq!(sanitize_download_filename("report.pdf...  "), "report.pdf");
        assert_eq!(sanitize_download_filename(""), "download");
        assert_eq!(sanitize_download_filename("...   "), "download");
        assert_eq!(sanitize_download_filename(".."), "download");
        assert_eq!(sanitize_download_filename("con"), "_con");
        assert_eq!(sanitize_download_filename("CON.txt"), "_CON.txt");
    }
}
