//! DPAPI-encrypted local Password Vault persisted separately from workspace `state.json`.
//!
//! Passwords are never stored in plaintext inside `state.json`. On Windows, the vault
//! payload is serialized to JSON and encrypted via `CryptProtectData` (`CRYPTPROTECT_UI_FORBIDDEN`)
//! before being written atomically to `passwords.vault.json`.

use std::fs;
use std::net::IpAddr;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::url_util::{display_host, extract_host};

/// Single saved credential entry stored inside [`PasswordVault`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordEntry {
    pub id: Uuid,
    pub url: String,
    pub host: String,
    pub title: String,
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub source: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl std::fmt::Debug for PasswordEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordEntry")
            .field("id", &self.id)
            .field("url", &self.url)
            .field("host", &self.host)
            .field("title", &self.title)
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .field("note", &self.note)
            .field("source", &self.source)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

impl PasswordEntry {
    /// Creates a new credential entry, deriving `host` and a readable `title` from `url`.
    pub fn new(
        url: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
        source: impl Into<String>,
    ) -> Self {
        let raw_url = url.into().trim().to_owned();
        let host = extract_host(&raw_url).unwrap_or_default();
        let title = if !host.is_empty() {
            display_host(&raw_url)
        } else {
            raw_url.clone()
        };
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            url: raw_url,
            host,
            title,
            username: username.into(),
            password: password.into(),
            note: String::new(),
            source: source.into(),
            created_at: now,
            updated_at: now,
        }
    }

    fn dedupe_key(&self) -> (String, String) {
        let clean_host = self.host.trim().to_ascii_lowercase();
        let host_key = clean_host
            .strip_prefix("www.")
            .unwrap_or(&clean_host)
            .to_owned();
        let origin_key = if host_key.is_empty() {
            self.url.trim().to_ascii_lowercase()
        } else {
            // Explicit non-default ports are distinct origins (homelab services share one IP).
            let raw = self.url.trim();
            let parsed = if raw.contains("://") {
                Url::parse(raw)
            } else {
                Url::parse(&format!("https://{raw}"))
            };
            match parsed.ok().and_then(|u| u.port()) {
                Some(port) => format!("{host_key}:{port}"),
                None => host_key,
            }
        };
        (origin_key, self.username.trim().to_ascii_lowercase())
    }
}

/// Saved postal/contact address for form autofill (stored only inside the encrypted vault).
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressEntry {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub organization: String,
    #[serde(default)]
    pub street: String,
    #[serde(default)]
    pub city: String,
    #[serde(default)]
    pub postal_code: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub phone: String,
}

impl AddressEntry {
    /// Short non-secret label for the autofill dropdown / settings list.
    pub fn label(&self) -> String {
        [self.name.as_str(), self.street.as_str(), self.city.as_str()]
            .iter()
            .filter(|s| !s.trim().is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl std::fmt::Debug for AddressEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AddressEntry({})", self.id)
    }
}

/// Saved payment card (no CVV, ever). Stored only inside the encrypted vault.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardEntry {
    pub id: Uuid,
    pub name: String,
    pub number: String,
    pub exp_month: u8,
    pub exp_year: u16,
}

impl CardEntry {
    /// Digits-only card number.
    pub fn digits(&self) -> String {
        self.number.chars().filter(char::is_ascii_digit).collect()
    }

    /// Masked display form: `•••• 4242`.
    pub fn masked(&self) -> String {
        let d = self.digits();
        format!("•••• {}", &d[d.len().saturating_sub(4)..])
    }
}

impl std::fmt::Debug for CardEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CardEntry({}, {})", self.id, self.masked())
    }
}

/// Encrypted local credential vault holding saved and imported logins, addresses and cards.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PasswordVault {
    pub entries: Vec<PasswordEntry>,
    #[serde(default)]
    pub addresses: Vec<AddressEntry>,
    #[serde(default)]
    pub cards: Vec<CardEntry>,
}

/// Options for [`generate_password`].
#[derive(Debug, Clone, Copy)]
pub struct PasswordGenOptions {
    pub length: usize,
    pub lowercase: bool,
    pub uppercase: bool,
    pub digits: bool,
    pub symbols: bool,
    pub avoid_ambiguous: bool,
}

impl Default for PasswordGenOptions {
    fn default() -> Self {
        Self {
            length: 20,
            lowercase: true,
            uppercase: true,
            digits: true,
            symbols: true,
            avoid_ambiguous: true,
        }
    }
}

/// Generates a password from the OS CSPRNG containing at least one char of each enabled class.
pub fn generate_password(opts: PasswordGenOptions) -> Result<String, String> {
    const AMBIGUOUS: &str = "Il1O0o|`'\"";
    let classes: Vec<Vec<char>> = [
        (opts.lowercase, "abcdefghijklmnopqrstuvwxyz"),
        (opts.uppercase, "ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
        (opts.digits, "0123456789"),
        (opts.symbols, "!@#$%^&*()-_=+[]{};:,.?/~|`'\""),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, set)| {
        set.chars()
            .filter(|c| !opts.avoid_ambiguous || !AMBIGUOUS.contains(*c))
            .collect()
    })
    .collect();
    if classes.is_empty() {
        return Err("Select at least one character class".to_owned());
    }
    if opts.length < classes.len() {
        return Err(format!("Length must be at least {}", classes.len()));
    }
    let all: Vec<char> = classes.iter().flatten().copied().collect();

    // Unbiased index in 0..n via rejection sampling on u32s from the OS CSPRNG.
    let rand_below = |n: usize| -> Result<usize, String> {
        let zone = u32::MAX - (u32::MAX % n as u32);
        loop {
            let mut b = [0_u8; 4];
            getrandom::fill(&mut b).map_err(|e| format!("OS RNG unavailable: {e}"))?;
            let v = u32::from_le_bytes(b);
            if v < zone {
                return Ok((v % n as u32) as usize);
            }
        }
    };

    let mut out: Vec<char> = Vec::with_capacity(opts.length);
    for class in &classes {
        out.push(class[rand_below(class.len())?]);
    }
    while out.len() < opts.length {
        out.push(all[rand_below(all.len())?]);
    }
    for i in (1..out.len()).rev() {
        out.swap(i, rand_below(i + 1)?);
    }
    Ok(out.into_iter().collect())
}

#[derive(Debug, Serialize, Deserialize)]
struct VaultEnvelope {
    version: u32,
    encoding: String,
    ciphertext: String,
}

impl PasswordVault {
    /// Loads and decrypts the vault from `path`.
    /// Returns `Ok(Self::default())` when `path` does not exist; returns `Err` (and backs up
    /// the corrupt file to `<path>.corrupt`) if an existing file cannot be parsed or decrypted.
    pub fn load_checked(path: &Path) -> Result<Self, String> {
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("read vault failed: {e}")),
        };
        let env = match serde_json::from_str::<VaultEnvelope>(&raw) {
            Ok(env) => env,
            Err(e) => {
                crate::store::backup_corrupt_file(path);
                return Err(format!("parse vault envelope failed: {e}"));
            }
        };
        if env.encoding != "dpapi-base64" {
            crate::store::backup_corrupt_file(path);
            return Err(format!("unsupported vault encoding: {}", env.encoding));
        }
        let cipher = match BASE64_STANDARD.decode(env.ciphertext.trim()) {
            Ok(cipher) => cipher,
            Err(e) => {
                crate::store::backup_corrupt_file(path);
                return Err(format!("decode vault ciphertext failed: {e}"));
            }
        };
        let plain = match dpapi_unprotect(&cipher) {
            Ok(plain) => plain,
            Err(e) => {
                crate::store::backup_corrupt_file(path);
                return Err(format!("decrypt vault failed: {e}"));
            }
        };
        match serde_json::from_slice::<Self>(&plain) {
            Ok(vault) => Ok(vault),
            Err(e) => {
                crate::store::backup_corrupt_file(path);
                Err(format!("parse vault payload failed: {e}"))
            }
        }
    }

    /// Loads and decrypts the vault from `path`, falling back to an empty vault if missing or unreadable.
    /// Corrupt existing files are backed up to `<path>.corrupt` before falling back.
    pub fn load_or_default(path: &Path) -> Self {
        match Self::load_checked(path) {
            Ok(vault) => vault,
            Err(err) => {
                eprintln!(
                    "[arona_core::password_vault] Failed to load {}: {err}",
                    path.display()
                );
                Self::default()
            }
        }
    }

    /// Encrypts the vault using Windows DPAPI and persists it atomically to `path`.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let plain =
            serde_json::to_vec(self).map_err(|e| format!("serialize vault failed: {e}"))?;
        let cipher = dpapi_protect(&plain)?;
        let env = VaultEnvelope {
            version: 1,
            encoding: "dpapi-base64".to_owned(),
            ciphertext: BASE64_STANDARD.encode(&cipher),
        };
        let json = serde_json::to_string_pretty(&env)
            .map_err(|e| format!("serialize envelope failed: {e}"))?;
        crate::store::atomic_write_bytes(path, json.as_bytes())
            .map_err(|e| format!("save vault failed: {e}"))
    }

    /// Inserts or updates a credential entry deduplicated by `(host_or_url, username)`.
    /// Returns `true` when inserted as a new entry, `false` when an existing entry was updated.
    pub fn upsert(&mut self, mut entry: PasswordEntry) -> bool {
        if entry.host.is_empty() && !entry.url.is_empty() {
            entry.host = extract_host(&entry.url).unwrap_or_default();
        }
        if entry.title.trim().is_empty() && !entry.url.is_empty() {
            entry.title = display_host(&entry.url);
        }
        let key = entry.dedupe_key();
        if let Some(existing) = self.entries.iter_mut().find(|e| e.dedupe_key() == key) {
            if !entry.password.is_empty() {
                existing.password = entry.password;
            }
            if !entry.url.is_empty() {
                existing.url = entry.url;
            }
            if !entry.host.is_empty() {
                existing.host = entry.host;
            }
            if !entry.title.trim().is_empty() {
                existing.title = entry.title;
            }
            if !entry.note.trim().is_empty() {
                existing.note = entry.note;
            }
            if !entry.source.trim().is_empty() {
                existing.source = entry.source;
            }
            existing.updated_at = Utc::now();
            false
        } else {
            self.entries.push(entry);
            true
        }
    }

    /// Removes a credential by ID, returning `true` if found and deleted.
    pub fn remove(&mut self, id: Uuid) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() < before
    }

    /// Deletes all saved credentials in memory.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Looks up a credential entry by UUID.
    pub fn find_by_id(&self, id: Uuid) -> Option<&PasswordEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Returns true if an entry matching `page_url` already holds the exact username & password.
    pub fn has_exact_credential(&self, page_url: &str, username: &str, password: &str) -> bool {
        let user_trimmed = username.trim();
        self.matches_for_url(page_url).into_iter().any(|e| {
            e.username.trim().eq_ignore_ascii_case(user_trimmed) && e.password == password
        })
    }

    /// Returns true if an entry matching `page_url` already stores this username.
    pub fn has_username_for_url(&self, page_url: &str, username: &str) -> bool {
        let user_trimmed = username.trim();
        self.matches_for_url(page_url)
            .into_iter()
            .any(|e| e.username.trim().eq_ignore_ascii_case(user_trimmed))
    }

    /// Scores how well `entry` matches `page_url` (higher = closer match).
    /// Blocks HTTPS -> HTTP downgrades on non-local domains.
    pub fn entry_matches_url(entry: &PasswordEntry, page_url: &str) -> Option<u8> {
        let page = Url::parse(page_url).ok()?;
        let page_scheme = page.scheme().to_ascii_lowercase();
        if page_scheme != "http" && page_scheme != "https" {
            return None;
        }
        let page_host = page
            .host_str()?
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if page_host.is_empty() {
            return None;
        }
        let page_port = page.port_or_known_default();

        let raw_entry = entry.url.trim();
        let (entry_url, has_explicit_scheme) = if raw_entry.contains("://") {
            let parsed = Url::parse(raw_entry).ok()?;
            let s = parsed.scheme().to_ascii_lowercase();
            if s != "http" && s != "https" {
                return None;
            }
            (parsed, true)
        } else if !raw_entry.is_empty() {
            (Url::parse(&format!("https://{raw_entry}")).ok()?, false)
        } else if !entry.host.trim().is_empty() {
            (
                Url::parse(&format!("https://{}", entry.host.trim())).ok()?,
                false,
            )
        } else {
            return None;
        };

        let entry_host = entry_url
            .host_str()?
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if entry_host.is_empty() {
            return None;
        }
        let entry_scheme = if has_explicit_scheme {
            Some(entry_url.scheme().to_ascii_lowercase())
        } else {
            None
        };
        let entry_port = if has_explicit_scheme {
            entry_url.port_or_known_default()
        } else {
            entry_url.port()
        };

        if page_scheme == "http" {
            match entry_scheme.as_deref() {
                Some("https") if !is_local_or_private_host(&page_host) => return None,
                None if !is_loopback_host(&page_host) => return None,
                _ => {}
            }
        }

        if is_ip_or_localhost(&page_host) || is_ip_or_localhost(&entry_host) {
            if entry_host != page_host {
                return None;
            }
            // Different ports on one IP/localhost are different services: never cross-fill.
            // An entry without an explicit port only matches pages without one, so a LAN
            // `https://ip/` login still fills on `http://ip/` (allowed above).
            let same_port = match entry_url.port() {
                Some(ep) => Some(ep) == page_port,
                None => page.port().is_none(),
            };
            if !same_port {
                return None;
            }
            return Some(100);
        }

        let clean_page = page_host.strip_prefix("www.").unwrap_or(&page_host);
        let clean_entry = entry_host.strip_prefix("www.").unwrap_or(&entry_host);

        if clean_entry == clean_page {
            let same_port = match entry_port {
                Some(ep) => Some(ep) == page_port,
                None => true,
            };
            return Some(if same_port { 100 } else { 90 });
        }

        if registrable_domain(clean_entry) == registrable_domain(clean_page) {
            return Some(70);
        }

        if matches!(
            (clean_entry, clean_page),
            ("x.com", "twitter.com") | ("twitter.com", "x.com")
        ) {
            return Some(65);
        }

        None
    }

    /// Returns all credentials matching `page_url`, sorted by match specificity then recency.
    pub fn matches_for_url(&self, page_url: &str) -> Vec<&PasswordEntry> {
        let mut matched: Vec<(u8, &PasswordEntry)> = self
            .entries
            .iter()
            .filter_map(|e| Self::entry_matches_url(e, page_url).map(|score| (score, e)))
            .collect();
        matched.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.updated_at.cmp(&a.1.updated_at))
                .then_with(|| {
                    a.1.username
                        .to_ascii_lowercase()
                        .cmp(&b.1.username.to_ascii_lowercase())
                })
        });
        matched.into_iter().map(|(_, e)| e).collect()
    }

    /// Exports credentials in RFC-4180 Chromium/standard `name,url,username,password,note` CSV format.
    pub fn export_csv(&self) -> String {
        let mut out = String::from("name,url,username,password,note\n");
        for e in &self.entries {
            out.push_str(&csv_escape(&e.title));
            out.push(',');
            out.push_str(&csv_escape(&e.url));
            out.push(',');
            out.push_str(&csv_escape(&e.username));
            out.push(',');
            out.push_str(&csv_escape(&e.password));
            out.push(',');
            out.push_str(&csv_escape(&e.note));
            out.push('\n');
        }
        out
    }
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        let escaped = field.replace('"', "\"\"");
        format!("\"{escaped}\"")
    } else {
        field.to_owned()
    }
}

fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim_start_matches('[').trim_end_matches(']');
    host == "localhost"
        || trimmed
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn is_ip_or_localhost(host: &str) -> bool {
    let trimmed = host.trim_start_matches('[').trim_end_matches(']');
    host == "localhost" || trimmed.parse::<IpAddr>().is_ok()
}

/// Loopback, RFC 1918 / ULA private and link-local addresses only (not public IPs).
fn is_private_ip(host: &str) -> bool {
    let trimmed = host.trim_start_matches('[').trim_end_matches(']');
    match trimmed.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        Ok(IpAddr::V6(v6)) => {
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xffc0) == 0xfe80 || (first & 0xfe00) == 0xfc00
        }
        Err(_) => false,
    }
}

fn is_local_or_private_host(host: &str) -> bool {
    host == "localhost"
        || is_private_ip(host)
        || host.ends_with(".local")
        || host.ends_with(".lan")
        || host.ends_with(".home")
        || host.ends_with(".arpa")
        || host.ends_with(".internal")
}

fn registrable_domain(clean_host: &str) -> String {
    const TWO_LABEL_PUBLIC_SUFFIXES: &[&str] = &[
        "co.uk",
        "org.uk",
        "ac.uk",
        "gov.uk",
        "com.au",
        "net.au",
        "org.au",
        "edu.au",
        "co.jp",
        "ac.jp",
        "ne.jp",
        "or.jp",
        "com.br",
        "com.cn",
        "co.nz",
        "net.nz",
        "co.kr",
        "co.in",
        "co.za",
        "com.mx",
        "com.tr",
        "com.sg",
        "com.tw",
        "com.hk",
        "com.ar",
        "com.co",
        "com.ua",
        "github.io",
        "gitlab.io",
        "workers.dev",
        "pages.dev",
        "azurewebsites.net",
        "appspot.com",
        "cloudfront.net",
        "blogspot.com",
        "vercel.app",
        "netlify.app",
        "herokuapp.com",
        "railway.app",
        "onrender.com",
        "fly.dev",
        "web.app",
        "firebaseapp.com",
        "amazonaws.com",
    ];
    let labels: Vec<&str> = clean_host.split('.').filter(|s| !s.is_empty()).collect();
    if labels.len() <= 2 {
        return clean_host.to_owned();
    }
    let last_two = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
    if TWO_LABEL_PUBLIC_SUFFIXES.contains(&last_two.as_str()) {
        labels[labels.len().saturating_sub(3)..].join(".")
    } else {
        last_two
    }
}

/// Encrypts `plain` under the current Windows user's DPAPI key without interactive UI.
#[cfg(windows)]
pub(crate) fn dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };
    use windows_core::PCWSTR;

    let mut in_buf = plain.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: in_buf.len() as u32,
        pbData: if in_buf.is_empty() {
            std::ptr::null_mut()
        } else {
            in_buf.as_mut_ptr()
        },
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &in_blob,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("DPAPI CryptProtectData failed: {e}"))?;
        let slice = if out_blob.pbData.is_null() || out_blob.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
        };
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        }
        Ok(slice)
    }
}

#[cfg(not(windows))]
pub(crate) fn dpapi_protect(_plain: &[u8]) -> Result<Vec<u8>, String> {
    Err("DPAPI encryption is only supported on Windows".to_owned())
}

/// Decrypts `cipher` produced by Windows DPAPI (`CryptProtectData`).
#[cfg(windows)]
pub(crate) fn dpapi_unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    if cipher.is_empty() {
        return Err("empty DPAPI ciphertext".to_owned());
    }
    let mut in_buf = cipher.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: in_buf.len() as u32,
        pbData: in_buf.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("DPAPI CryptUnprotectData failed: {e}"))?;
        let slice = if out_blob.pbData.is_null() || out_blob.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
        };
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        }
        Ok(slice)
    }
}

#[cfg(not(windows))]
pub(crate) fn dpapi_unprotect(_cipher: &[u8]) -> Result<Vec<u8>, String> {
    Err("DPAPI decryption is only supported on Windows".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_password_has_every_class_and_no_ambiguous_chars() {
        for _ in 0..50 {
            let pw = generate_password(PasswordGenOptions { length: 12, ..Default::default() }).unwrap();
            assert_eq!(pw.chars().count(), 12);
            assert!(pw.chars().any(|c| c.is_ascii_lowercase()));
            assert!(pw.chars().any(|c| c.is_ascii_uppercase()));
            assert!(pw.chars().any(|c| c.is_ascii_digit()));
            assert!(pw.chars().any(|c| !c.is_ascii_alphanumeric()));
            assert!(!pw.chars().any(|c| "Il1O0o".contains(c)));
        }
        let digits_only = PasswordGenOptions {
            length: 6,
            lowercase: false,
            uppercase: false,
            symbols: false,
            ..Default::default()
        };
        assert!(generate_password(digits_only).unwrap().chars().all(|c| c.is_ascii_digit()));
        assert!(generate_password(PasswordGenOptions { length: 3, ..Default::default() }).is_err());
        let card = CardEntry { number: "4242 4242 4242 4242".into(), ..Default::default() };
        assert_eq!(card.masked(), "•••• 4242");
        assert!(!format!("{card:?}").contains("4242 4242"));
    }

    #[test]
    fn dpapi_vault_roundtrips_without_plaintext_leak() {
        let dir = std::env::temp_dir().join(format!("arc_vault_test_{}", Uuid::new_v4()));
        let path = dir.join("passwords.vault.json");
        let mut vault = PasswordVault::default();
        let entry = PasswordEntry::new(
            "https://example.com/login",
            "alice@example.com",
            "SuperSecret!123",
            "Manual",
        );
        assert!(vault.upsert(entry));
        vault.save(&path).expect("vault save ok");

        let raw = fs::read_to_string(&path).expect("raw vault text");
        assert!(raw.contains("dpapi-base64"));
        assert!(!raw.contains("SuperSecret!123"));
        assert!(!raw.contains("alice@example.com"));

        let loaded = PasswordVault::load_or_default(&path);
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].username, "alice@example.com");
        assert_eq!(loaded.entries[0].password, "SuperSecret!123");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn upsert_dedupes_remove_and_csv_export() {
        let mut vault = PasswordVault::default();
        let first = PasswordEntry::new(
            "https://github.com/login",
            "dev@example.org",
            "old-pw",
            "Chrome",
        );
        let id = first.id;
        assert!(vault.upsert(first));

        let updated = PasswordEntry::new(
            "https://www.github.com/session",
            "DEV@example.org",
            "new,pw\"quoted",
            "CSV",
        );
        assert!(!vault.upsert(updated));
        assert_eq!(vault.entries.len(), 1);
        assert_eq!(vault.entries[0].password, "new,pw\"quoted");

        let csv = vault.export_csv();
        assert!(csv.starts_with("name,url,username,password,note\n"));
        assert!(csv.contains("\"new,pw\"\"quoted\""));

        assert!(vault.remove(id));
        assert!(vault.entries.is_empty());
    }

    #[test]
    fn matches_for_url_ranks_exact_subdomain_alias_and_blocks_https_downgrade() {
        let mut vault = PasswordVault::default();
        let exact_gh = PasswordEntry::new(
            "https://github.com/login",
            "exact@gh.dev",
            "pw1",
            "Manual",
        );
        let www_gh = PasswordEntry::new(
            "https://www.github.com/session",
            "www@gh.dev",
            "pw2",
            "Manual",
        );
        let gist_gh = PasswordEntry::new(
            "https://gist.github.com/",
            "gist@gh.dev",
            "pw3",
            "Manual",
        );
        let twitter = PasswordEntry::new(
            "https://twitter.com/i/flow/login",
            "bird@x.com",
            "pw4",
            "Manual",
        );
        let proxmox = PasswordEntry::new(
            "https://192.168.1.50:8006/",
            "root@pam",
            "pw5",
            "Manual",
        );
        let portainer = PasswordEntry::new(
            "http://192.168.1.50:9000/#!/auth",
            "admin",
            "pw6",
            "Manual",
        );
        let user_page_a = PasswordEntry::new(
            "https://alice.github.io/login",
            "alice",
            "pw7",
            "Manual",
        );
        let uk_site = PasswordEntry::new(
            "https://login.foo.co.uk/auth",
            "uk@foo",
            "pw8",
            "Manual",
        );

        for e in [
            gist_gh,
            exact_gh,
            www_gh,
            twitter,
            proxmox,
            portainer,
            user_page_a,
            uk_site,
        ] {
            vault.upsert(e);
        }

        // Exact + www vs subdomain ranking on accounts.github.com and github.com
        let gh_root = vault.matches_for_url("https://github.com/login");
        let gh_root_users: Vec<&str> = gh_root.iter().map(|e| e.username.as_str()).collect();
        assert_eq!(gh_root_users.len(), 3);
        assert!(gh_root_users[..2].contains(&"exact@gh.dev"));
        assert!(gh_root_users[..2].contains(&"www@gh.dev"));
        assert_eq!(gh_root_users[2], "gist@gh.dev");

        // HTTPS -> HTTP downgrade on public domain is blocked!
        assert!(vault.matches_for_url("http://github.com/login").is_empty());

        // x.com <-> twitter.com migration alias matches
        let x_matches = vault.matches_for_url("https://x.com/i/flow/login");
        assert_eq!(x_matches.len(), 1);
        assert_eq!(x_matches[0].username, "bird@x.com");

        // Homelab IP + port prioritization
        let pve_matches = vault.matches_for_url("https://192.168.1.50:8006/");
        assert_eq!(pve_matches.len(), 1);
        assert_eq!(pve_matches[0].username, "root@pam");

        // Same username on another port of the same IP is a separate entry, not an overwrite.
        let mut ports = PasswordVault::default();
        ports.upsert(PasswordEntry::new("https://192.168.1.50:8006/", "admin", "a", "Manual"));
        ports.upsert(PasswordEntry::new("https://192.168.1.50:9000/", "admin", "b", "Manual"));
        assert_eq!(ports.entries.len(), 2);

        // HTTPS login on a public IP never fills over plain HTTP; a LAN IP may.
        assert!(PasswordVault::entry_matches_url(
            &PasswordEntry::new("https://8.8.8.8/", "u", "p", "Manual"),
            "http://8.8.8.8/"
        )
        .is_none());
        assert!(PasswordVault::entry_matches_url(
            &PasswordEntry::new("https://10.0.0.2/", "u", "p", "Manual"),
            "http://10.0.0.2/"
        )
        .is_some());

        // Multi-part public suffix isolation
        assert!(vault.matches_for_url("https://bob.github.io/").is_empty());
        assert_eq!(vault.matches_for_url("https://alice.github.io/").len(), 1);
        assert!(vault.matches_for_url("https://bar.co.uk/").is_empty());
        assert_eq!(vault.matches_for_url("https://account.foo.co.uk/").len(), 1);
    }

    #[test]
    fn corrupt_vault_file_backs_up_and_load_checked_errors() {
        let dir = std::env::temp_dir().join(format!("arc_vault_corrupt_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("passwords.vault.json");
        let corrupt_bytes = b"{corrupt vault json";
        fs::write(&path, corrupt_bytes).expect("write corrupt vault");

        assert!(PasswordVault::load_checked(&path).is_err());

        let backup = dir.join("passwords.vault.json.corrupt");
        assert!(backup.is_file());
        assert_eq!(fs::read(&backup).expect("read backup"), corrupt_bytes);

        let fallback = PasswordVault::load_or_default(&path);
        assert!(fallback.entries.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn password_entry_debug_redacts_password() {
        let entry = PasswordEntry::new(
            "https://example.com/login",
            "alice@example.com",
            "TopSecretPass!999",
            "Manual",
        );
        let debug_str = format!("{entry:?}");
        assert!(!debug_str.contains("TopSecretPass!999"));
        assert!(debug_str.contains("[REDACTED]"));
    }

    #[test]
    fn entry_matches_url_rejects_http_for_schemeless_and_isolates_workers_dev() {
        let schemeless = PasswordEntry::new("example.com/login", "alice", "pw1", "Manual");
        assert!(PasswordVault::entry_matches_url(&schemeless, "http://example.com/login").is_none());
        assert!(
            PasswordVault::entry_matches_url(&schemeless, "https://example.com/login").is_some()
        );

        let loopback = PasswordEntry::new("localhost:3000", "dev", "pw2", "Manual");
        assert!(PasswordVault::entry_matches_url(&loopback, "http://localhost:3000/").is_some());

        let victim = PasswordEntry::new("https://victim.workers.dev/login", "v", "pw3", "Manual");
        assert!(
            PasswordVault::entry_matches_url(&victim, "https://attacker.workers.dev/").is_none()
        );
        assert!(
            PasswordVault::entry_matches_url(&victim, "https://victim.workers.dev/").is_some()
        );
    }
}
