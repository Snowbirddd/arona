//! Password vault, card/address autofill, password generation, and login save prompt methods on BrowserController.

use super::*;

impl BrowserController {
    pub(super) fn save_password_vault(&self, cx: &mut Context<Self>) {
        // Serialised + sequence-ordered so a slow older write can't overwrite a newer one.
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        static LAST: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let vault = self.password_vault.clone();
        let path = self.password_vault_path.clone();
        cx.background_executor()
            .spawn(async move {
                let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
                if seq < *last {
                    return;
                }
                *last = seq;
                if let Err(err) = vault.save(&path) {
                    tracing::warn!("failed to save encrypted password vault: {err}");
                }
            })
            .detach();
    }

    pub fn generate_password_to_clipboard(&mut self, cx: &mut Context<Self>) {
        match generate_password(PasswordGenOptions::default()) {
            Ok(pw) => {
                self.write_secret_to_clipboard(pw, cx);
                self.show_toast("Copied a new strong password to the clipboard", cx);
            }
            Err(err) => self.show_toast(err, cx),
        }
    }

    pub fn upsert_address(&mut self, mut addr: AddressEntry, cx: &mut Context<Self>) {
        if addr.label().is_empty() {
            self.show_toast("Enter at least a name or street", cx);
            return;
        }
        if addr.id.is_nil() {
            addr.id = Uuid::new_v4();
        }
        match self.password_vault.addresses.iter_mut().find(|a| a.id == addr.id) {
            Some(existing) => *existing = addr,
            None => self.password_vault.addresses.push(addr),
        }
        self.save_password_vault(cx);
        self.push_autofill_candidates_all_visible();
        self.show_toast("Saved address to the encrypted vault", cx);
    }

    pub fn delete_address(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.password_vault.addresses.retain(|a| a.id != id);
        self.save_password_vault(cx);
        self.push_autofill_candidates_all_visible();
        self.show_toast("Removed address", cx);
    }

    pub fn upsert_card(&mut self, mut card: CardEntry, cx: &mut Context<Self>) {
        let digits = card.digits();
        if !(12..=19).contains(&digits.len()) {
            self.show_toast("Card number must have 12-19 digits", cx);
            return;
        }
        if !(1..=12).contains(&card.exp_month) || card.exp_year < 2000 {
            self.show_toast("Enter expiry as MM and YYYY", cx);
            return;
        }
        card.number = digits;
        if card.id.is_nil() {
            card.id = Uuid::new_v4();
        }
        match self.password_vault.cards.iter_mut().find(|c| c.id == card.id) {
            Some(existing) => *existing = card,
            None => self.password_vault.cards.push(card),
        }
        self.save_password_vault(cx);
        self.push_autofill_candidates_all_visible();
        self.show_toast("Card saved (stored encrypted on this computer)", cx);
    }

    pub fn delete_card(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.password_vault.cards.retain(|c| c.id != id);
        self.save_password_vault(cx);
        self.push_autofill_candidates_all_visible();
        self.show_toast("Removed card", cx);
    }

    pub fn add_password_entry(
        &mut self,
        url: String,
        username: String,
        password: String,
        cx: &mut Context<Self>,
    ) {
        let trimmed_url = url.trim();
        if trimmed_url.is_empty() || password.is_empty() {
            self.show_toast("Site URL and password are required", cx);
            return;
        }
        let resolved_url = if trimmed_url.contains("://") {
            trimmed_url.to_owned()
        } else {
            format!("https://{trimmed_url}")
        };
        let entry = PasswordEntry::new(resolved_url, username.trim().to_owned(), password, "Manual");
        let inserted = self.password_vault.upsert(entry);
        self.save_password_vault(cx);
        self.push_autofill_candidates_all_visible();
        self.show_toast(
            if inserted {
                "Saved new login to DPAPI Vault"
            } else {
                "Updated existing login in DPAPI Vault"
            },
            cx,
        );
    }

    pub fn delete_password_entry(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.revealed_password_ids.remove(&id);
        if self.password_vault.remove(id) {
            self.save_password_vault(cx);
            self.push_autofill_candidates_all_visible();
            self.show_toast("Removed saved login", cx);
        }
    }

    /// Asks Windows (Hello / PIN / password) asynchronously to confirm the user before the vault
    /// reveals, copies or exports a secret; a success stays valid for 5 minutes.
    pub fn with_reauth(
        &mut self,
        cx: &mut Context<Self>,
        on_ok: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        if self.reauth_until.is_some_and(|t| t > std::time::Instant::now()) {
            on_ok(self, cx);
            return;
        }
        if self.reauth_in_flight {
            return;
        }
        let (tx, rx) = flume::bounded(1);
        #[cfg(windows)]
        {
            let hwnd = self.main_hwnd.and_then(|h| match h {
                arona_engine::ParentWindowHandle::Win32(raw) => Some(raw),
                _ => None,
            });
            std::thread::spawn(move || {
                let _ = tx.send(verify_os_user(hwnd));
            });
        }
        #[cfg(not(windows))]
        {
            // Android: biometric / device-credential prompt registered by the platform shell.
            let reply: Box<dyn FnOnce(bool) + Send> = Box::new(move |ok| {
                let _ = tx.send(ok);
            });
            if crate::platform_reauth("Arona", "Confirm it's you to use saved logins", reply).is_err() {
                // No prompt registered (desktop non-Windows, tests): keep the old pass-through.
                self.reauth_until =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(300));
                on_ok(self, cx);
                return;
            }
        }
        self.reauth_in_flight = true;
        cx.spawn(async move |this, cx| {
            let ok = rx.recv_async().await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                this.reauth_in_flight = false;
                if ok {
                    this.reauth_until =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(300));
                    on_ok(this, cx);
                } else if cfg!(windows) {
                    this.show_toast("Windows sign-in was not confirmed", cx);
                } else {
                    this.show_toast("Authentication was not confirmed", cx);
                }
            });
        })
        .detach();
    }

    pub fn toggle_reveal_password(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.revealed_password_ids.remove(&id) {
            cx.notify();
            return;
        }
        self.with_reauth(cx, move |this, cx| {
            this.revealed_password_ids.insert(id);
            cx.notify();
        });
    }

    pub fn copy_secret_text(&mut self, label: &str, value: String, cx: &mut Context<Self>) {
        let label = label.to_owned();
        if label == "password" {
            self.with_reauth(cx, move |this, cx| {
                this.write_secret_to_clipboard(value, cx);
                this.show_toast(format!("Copied {label} (clears in 30 s)"), cx);
            });
        } else {
            self.write_secret_to_clipboard(value, cx);
            self.show_toast(format!("Copied {label} (clears in 30 s)"), cx);
        }
    }

    /// Copies a secret so Windows keeps it out of Clipboard History / cloud clipboard, and
    /// clears it after 30 s if it is still there.
    pub(super) fn write_secret_to_clipboard(&mut self, secret: String, cx: &mut Context<Self>) {
        #[cfg(windows)]
        let written = write_secret_clipboard_win32(&secret);
        #[cfg(not(windows))]
        let written = false;
        if !written {
            cx.write_to_clipboard(ClipboardItem::new_string(secret.clone()));
        }
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(30)).await;
            let _ = cx.update(|cx| {
                let still_there = cx
                    .read_from_clipboard()
                    .and_then(|c| c.text())
                    .is_some_and(|t| t == secret);
                if still_there {
                    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                }
            });
        })
        .detach();
    }

    pub fn delete_history_entry(&mut self, url: String, cx: &mut Context<Self>) {
        if self.data.delete_history_url(&url) {
            self.mark_dirty(cx);
            cx.notify();
        }
    }

    pub fn clear_all_history(&mut self, cx: &mut Context<Self>) {
        self.data.history.clear();
        self.mark_dirty(cx);
        self.show_toast("Cleared all browsing history", cx);
    }

    pub fn clear_all_passwords(&mut self, cx: &mut Context<Self>) {
        self.revealed_password_ids.clear();
        self.password_vault.clear();
        self.save_password_vault(cx);
        self.push_autofill_candidates_all_visible();
        self.show_toast("Cleared all saved passwords", cx);
    }

    pub fn active_pending_password_save(&self) -> Option<&PendingPasswordSave> {
        let active_id = self.data.active_tab_id()?;
        self.pending_password_save
            .as_ref()
            .filter(|p| p.tab_id == active_id)
    }

    pub(super) fn tab_url_for(&self, tab_id: TabId) -> Option<String> {
        self.data
            .tabs
            .get(&tab_id)
            .map(|t| t.url.clone())
            .or_else(|| self.peek_sessions.get(&tab_id).map(|p| p.url.clone()))
    }

    /// Pushes only non-secret origin-matched login metadata into the top frame's autofill bridge
    /// on HTTPS/localhost pages. Addresses and payment cards are never pushed automatically to
    /// untrusted pages.
    pub fn push_autofill_candidates(&self, tab_id: TabId) {
        let Some(url) = self.tab_url_for(tab_id) else {
            return;
        };
        // The page only learns that logins exist: one placeholder entry that opens Arona's native
        // picker. Vault ids and usernames never enter page JS.
        let has_logins = is_secure_or_localhost_url(&url)
            && !self.password_vault.matches_for_url(&url).is_empty();
        let candidates: Vec<AutofillCandidate> = if has_logins {
            vec![AutofillCandidate {
                id: "picker".to_owned(),
                username: "Choose a saved login...".to_owned(),
                title: String::new(),
                host: String::new(),
                kind: "login".to_owned(),
            }]
        } else {
            Vec::new()
        };
        let js = compile_autofill_candidates_script(&candidates);
        self.engine.execute_script(tab_id, &js);
    }

    pub fn push_autofill_candidates_all_visible(&self) {
        for tid in self.data.visible_tab_ids() {
            self.push_autofill_candidates(tid);
        }
        for &pid in self.peek_sessions.keys() {
            self.push_autofill_candidates(pid);
        }
    }

    pub(super) fn autofill_fallback_anchor(&self) -> Point<Pixels> {
        let width_px = self
            .main_window_bounds
            .map(|b| f32::from(b.size.width))
            .unwrap_or(1120.0);
        point(px((width_px - 300.0).max(120.0)), px(40.0))
    }

    /// Strictly verifies origin matching against `tab_id`'s tracked URL before applying credentials.
    pub fn autofill_entry_into_tab(
        &mut self,
        tab_id: TabId,
        entry_id: Uuid,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(trusted_url) = self.tab_url_for(tab_id) else {
            return false;
        };
        let Some(entry) = self.password_vault.find_by_id(entry_id).cloned() else {
            return false;
        };
        if PasswordVault::entry_matches_url(&entry, &trusted_url).is_none() {
            self.show_toast("Autofill blocked: login origin does not match page", cx);
            return false;
        }
        let js = compile_autofill_apply_script_checked(&entry.username, &entry.password, &trusted_url);
        if js.is_empty() {
            return false;
        }
        self.engine.execute_script(tab_id, &js);
        self.engine.focus_view(tab_id);
        true
    }

    /// Routes an in-page dropdown pick from the untrusted page bridge.
    /// Rejects `addr:` and `card:` requests from page `postMessage` so untrusted scripts
    /// cannot exfiltrate saved addresses or payment cards; login entries require HTTPS/localhost
    /// and strict origin matching in `autofill_entry_into_tab`.
    pub(super) fn handle_autofill_request(
        &mut self,
        tab_id: TabId,
        entry_id: &str,
        field: Option<arona_engine::WebRect>,
        cx: &mut Context<Self>,
    ) {
        // Page-posted, so never trusted to pick a credential: it can only ask for the native
        // picker (the user clicks the login) or a generated password, and only from the tab
        // the user is looking at.
        let on_screen = self.data.active_tab_id() == Some(tab_id)
            || self.peek_sessions.contains_key(&tab_id)
            || self.is_popout_tab(tab_id);
        if !on_screen {
            return;
        }
        match entry_id {
            "generate" => match generate_password(PasswordGenOptions::default()) {
                Ok(pw) => {
                    self.engine
                        .execute_script(tab_id, &compile_fill_generated_password_script(&pw));
                    self.show_toast("Filled a generated password - save it when you sign up", cx);
                }
                Err(err) => self.show_toast(err, cx),
            },
            "picker" => self.open_autofill_picker(tab_id, field, false, cx),
            _ => tracing::warn!(?tab_id, "blocked page autofill request for a specific entry"),
        }
    }

    /// User-triggered (shortcut / toolbar): fills directly when there is exactly one login for
    /// this exact host, otherwise the page asks for the native picker at its login field.
    pub(super) fn trigger_autofill_for_tab(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        self.open_autofill_picker(tab_id, None, true, cx);
    }

    fn open_autofill_picker(
        &mut self,
        tab_id: TabId,
        field: Option<arona_engine::WebRect>,
        by_user: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(url) = self.tab_url_for(tab_id) else {
            return;
        };
        let matches: Vec<(Uuid, String, String)> = self
            .password_vault
            .matches_for_url(&url)
            .into_iter()
            .map(|e| {
                (
                    e.id,
                    e.username.clone(),
                    if e.host.is_empty() {
                        display_host(&e.url)
                    } else {
                        e.host.clone()
                    },
                )
            })
            .collect();
        if matches.is_empty() {
            self.show_toast("No saved logins for this site", cx);
            return;
        }
        // Sibling-subdomain / alias matches always go through the picker.
        let single_exact = matches.len() == 1
            && self
                .password_vault
                .find_by_id(matches[0].0)
                .and_then(|e| PasswordVault::entry_matches_url(e, &url))
                .is_some_and(|score| score >= 90);
        if by_user {
            if single_exact {
                self.autofill_entry_into_tab(tab_id, matches[0].0, cx);
            } else {
                // Comes back through `handle_autofill_request`, with the field's position.
                self.engine.execute_script(tab_id, PICK_LOGIN_JS);
                // A page that is busy or has no init script never answers: open the menu anyway.
                // ponytail: an answer later than this opens the menu again, at the field.
                let seq = self.context_menu_seq;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(400)).await;
                    let _ = this.update(cx, |ctrl, cx| {
                        if ctrl.context_menu_seq == seq {
                            ctrl.handle_autofill_request(tab_id, "picker", None, cx);
                        }
                    });
                })
                .detach();
            }
            return;
        }
        let items = build_autofill_menu(tab_id, &matches);
        let window = self.floating_window_for(tab_id);
        let (corner, field_h) = match field {
            Some(f) => (point(px(f.x as f32), px(f.y as f32)), px(f.height as f32)),
            // No field to open at: the top left of the floating window the page is in.
            None if window.is_some() => (point(px(24.), px(64.)), px(0.)),
            None => {
                self.open_context_menu(self.autofill_fallback_anchor(), items, cx);
                return;
            }
        };
        self.dismiss_pending_page_context_menu();
        self.open_context_menu_inner(corner, true, field_h, window, items, cx);
    }

    pub fn trigger_autofill_for_active_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.data.active_tab_id() else {
            return;
        };
        self.trigger_autofill_for_tab(tab_id, cx);
    }

    pub fn save_pending_password(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_password_save.take() else {
            return;
        };
        let entry = PasswordEntry::new(
            pending.url,
            pending.username.trim().to_owned(),
            pending.password,
            "Saved",
        );
        let inserted = self.password_vault.upsert(entry);
        self.save_password_vault(cx);
        self.push_autofill_candidates_all_visible();
        self.show_toast(
            if inserted {
                format!("Saved login for {} to DPAPI Vault", pending.host)
            } else {
                format!("Updated login for {} in DPAPI Vault", pending.host)
            },
            cx,
        );
    }

    pub fn dismiss_pending_password(&mut self, cx: &mut Context<Self>) {
        if self.pending_password_save.take().is_some() {
            cx.notify();
        }
    }
}

/// Windows Hello / PIN / password prompt for the foreground window. Returns true when the user
/// confirmed, or when Windows has no sign-in method to ask for (nothing to confirm with).
#[cfg(windows)]
fn verify_os_user(parent_hwnd: Option<isize>) -> bool {
    use windows::Security::Credentials::UI::{
        UserConsentVerifier, UserConsentVerifierAvailability, UserConsentVerificationResult,
    };
    use windows::Win32::System::WinRT::{
        IUserConsentVerifierInterop, RO_INIT_MULTITHREADED, RoInitialize,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    use windows::core::{HSTRING, factory};

    // Runs on a worker thread so the UI thread stays responsive while Windows Hello prompts.
    let hwnd_raw = parent_hwnd.unwrap_or_else(|| unsafe { GetForegroundWindow() }.0 as isize);
    let hwnd = windows::Win32::Foundation::HWND(hwnd_raw as *mut _);
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let available = UserConsentVerifier::CheckAvailabilityAsync()
        .and_then(|op| op.join())
        .ok();
    if available != Some(UserConsentVerifierAvailability::Available) {
        return true;
    }
    let Ok(interop) = factory::<UserConsentVerifier, IUserConsentVerifierInterop>() else {
        return true;
    };
    let result = unsafe {
        interop.RequestVerificationForWindowAsync(hwnd, &HSTRING::from("Confirm it's you to use your saved passwords"))
    }
    .and_then(|op: windows_future::IAsyncOperation<UserConsentVerificationResult>| op.join());
    result == Ok(UserConsentVerificationResult::Verified)
}

/// Puts `text` on the clipboard as CF_UNICODETEXT plus the formats that tell Windows not to keep
/// it in Clipboard History, not to sync it to the cloud clipboard, and not to show it to
/// clipboard monitors.
#[cfg(windows)]
fn write_secret_clipboard_win32(text: &str) -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::core::w;
    const CF_UNICODETEXT: u32 = 13;

    unsafe fn put(format: u32, bytes: &[u8]) -> bool {
        if format == 0 {
            return false;
        }
        unsafe {
            let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) else {
                return false;
            };
            let ptr = GlobalLock(mem) as *mut u8;
            if ptr.is_null() {
                let _ = GlobalFree(Some(mem));
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let _ = GlobalUnlock(mem);
            if SetClipboardData(format, Some(HANDLE(mem.0))).is_ok() {
                true
            } else {
                let _ = GlobalFree(Some(mem));
                false
            }
        }
    }

    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_le_bytes()).collect();
    let zero = 0u32.to_le_bytes();
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = put(CF_UNICODETEXT, &wide_bytes);
        if ok {
            let _ = put(RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")), &zero);
            let _ = put(RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")), &zero);
            let _ = put(RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")), &zero);
        }
        let _ = CloseClipboard();
        ok
    }
}
