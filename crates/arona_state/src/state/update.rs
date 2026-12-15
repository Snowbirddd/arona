//! Self-update methods on BrowserController (see `arona_core::updater`).

use super::*;
use arona_core::updater::{self, UpdateInfo};

#[derive(Clone, Debug, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(UpdateInfo),
    Downloading,
    Error(String),
}

impl BrowserController {
    /// Look for a newer release. `manual` checks report every outcome with a toast; the
    /// automatic one only speaks up when an update exists.
    pub fn check_for_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(self.update_status, UpdateStatus::Checking | UpdateStatus::Downloading) {
            return;
        }
        self.update_status = UpdateStatus::Checking;
        cx.notify();
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let current = option_env!("ARONA_BUILD_VERSION").unwrap_or(updater::APP_VERSION);
            let _ = tx.send(updater::check(current));
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv_async().await else { return };
            let _ = this.update(cx, |c, cx| {
                match res {
                    Ok(Some(info)) => {
                        let v = info.manifest.version.clone();
                        c.update_status = UpdateStatus::Available(info);
                        c.show_toast(format!("Arona {v} is available (Settings > General)"), cx);
                    }
                    Ok(None) => {
                        c.update_status = UpdateStatus::UpToDate;
                        if manual {
                            c.show_toast("Arona is up to date", cx);
                        }
                    }
                    Err(e) => {
                        c.update_status = if manual { UpdateStatus::Error(e.clone()) } else { UpdateStatus::Idle };
                        if manual {
                            c.show_toast(e, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Download the small update, swap it in, and restart. Quits the app on success.
    pub fn install_update(&mut self, cx: &mut Context<Self>) {
        let UpdateStatus::Available(info) = self.update_status.clone() else { return };
        self.update_status = UpdateStatus::Downloading;
        cx.notify();
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(updater::download(&info));
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv_async().await else { return };
            if let Err(e) = res.and_then(|staged| updater::install_and_restart(&staged)) {
                let _ = this.update(cx, |c, cx| {
                    c.update_status = UpdateStatus::Error(e.clone());
                    c.show_toast(format!("Update failed: {e}"), cx);
                    cx.notify();
                });
                return;
            }
            // Exit the way the close button does: save, then close every window so Chromium
            // tears its views down while the message loop still runs; the app quits after the
            // last window. Calling `cx.quit()` with live views hung the UI thread in CEF shutdown.
            let _ = this.update(cx, |c, cx| {
                c.force_save();
                c.close_pip(cx);
            });
            // The restart helper waits for this process to end, so make sure it does.
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(15));
                std::process::exit(0);
            });
            let _ = cx.update(|cx| {
                for w in cx.windows() {
                    let _ = w.update(cx, |_, window, _| window.remove_window());
                }
            });
        })
        .detach();
    }
}

impl BrowserController {
    /// Called from the periodic timer; only the first call does anything.
    pub fn auto_check_for_updates_once(&mut self, cx: &mut Context<Self>) {
        if !self.update_auto_checked {
            self.update_auto_checked = true;
            self.check_for_updates(false, cx);
            self.check_extension_updates(false, cx);
        }
    }
}
