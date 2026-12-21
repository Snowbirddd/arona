//! Adblock filter list subscriptions (EasyList etc.): persisted metadata + on-disk text cache.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Lists older than this are refreshed automatically (daily background refresh).
pub const MAX_AGE_DAYS: i64 = 1;
/// Maximum size accepted when downloading a remote filter list (32 MiB).
pub const MAX_FILTER_LIST_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterSubscription {
    #[serde(default)]
    pub name: String,
    /// `http(s)://` URL, or a local file path for imported lists.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub last_updated: Option<DateTime<Utc>>,
    #[serde(default)]
    pub rule_count: usize,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
}

impl FilterSubscription {
    pub fn new(name: &str, url: &str, enabled: bool) -> Self {
        Self {
            name: name.to_owned(),
            url: url.to_owned(),
            enabled,
            last_updated: None,
            rule_count: 0,
            etag: None,
            last_modified: None,
        }
    }

    pub fn is_remote(&self) -> bool {
        let u = self.url.to_ascii_lowercase();
        u.starts_with("https://") || u.starts_with("http://")
    }

    /// Enabled remote list never fetched or older than [`MAX_AGE_DAYS`].
    pub fn is_stale(&self, now: DateTime<Utc>) -> bool {
        self.enabled
            && self.is_remote()
            && self
                .last_updated
                .is_none_or(|t| now - t > Duration::days(MAX_AGE_DAYS))
    }

    pub fn cache_path(&self) -> PathBuf {
        let digest = Sha256::digest(self.url.as_bytes());
        let name: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        crate::store::default_data_dir()
            .join("filter-lists")
            .join(format!("{name}.txt"))
    }

    /// `(path, mtime, len)` of the cached `.txt`; changes whenever the list is rewritten, so
    /// callers can key the compiled-engine cache on it without reading the text.
    pub fn cache_fingerprint(&self) -> Option<String> {
        let path = self.cache_path();
        let m = std::fs::metadata(&path).ok()?;
        let mtime = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        Some(format!("{}|{mtime}|{}", path.display(), m.len()))
    }

    pub fn load_cached(&self) -> Option<String> {
        std::fs::read_to_string(self.cache_path()).ok()
    }
}

/// Curated Brave / uBlock Origin / AdGuard / EasyList filter subscriptions available for 1-click toggle in Ad Blocker settings.
pub const PRESET_FILTER_LISTS: &[(&str, &str, &str)] = &[
    (
        "uBlock Origin – Filters (Brave Default)",
        "https://ublockorigin.github.io/uAssets/filters/filters.txt",
        "Core anti-popunder, scriptlet (##+js), and ad blocking rules used by Brave Shields",
    ),
    (
        "uBlock Origin – Privacy",
        "https://ublockorigin.github.io/uAssets/filters/privacy.txt",
        "Blocks trackers, beacons, and error-monitoring SDKs (Sentry, Bugsnag, etc.)",
    ),
    (
        "uBlock Origin – Quick Fixes",
        "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt",
        "Fast-updating fixes for YouTube, streaming popups, and anti-adblock walls",
    ),
    (
        "uBlock Origin – Unbreak",
        "https://ublockorigin.github.io/uAssets/filters/unbreak.txt",
        "Fixes sites broken by filter lists",
    ),
    (
        "uBlock Origin – Badware Risks",
        "https://ublockorigin.github.io/uAssets/filters/badware.txt",
        "Blocks malicious redirect and scam popup domains",
    ),
    (
        "AdGuard Base Filter",
        "https://filters.adtidy.org/extension/chromium/filters/2.txt",
        "Core ad blocking rules (AdGuard)",
    ),
    (
        "AdGuard Tracking Protection",
        "https://filters.adtidy.org/extension/chromium/filters/3.txt",
        "Blocks analytics, telemetry, and tracking scripts",
    ),
    (
        "AdGuard Annoyances",
        "https://filters.adtidy.org/extension/chromium/filters/14.txt",
        "Cookie notices, popups, newsletters, and floating widgets",
    ),
    (
        "AdGuard Social Media",
        "https://filters.adtidy.org/extension/chromium/filters/4.txt",
        "Social share buttons and embedded widgets",
    ),
    (
        "EasyList",
        "https://easylist.to/easylist/easylist.txt",
        "Standard web ad blocking list",
    ),
    (
        "EasyPrivacy",
        "https://easylist.to/easylist/easyprivacy.txt",
        "Standard web tracker blocking list",
    ),
    // ponytail: uBO auto-enables regional lists by browser locale; here it's a manual toggle.
    (
        "EasyList Germany",
        "https://easylist.to/easylistgermany/easylistgermany.txt",
        "Regional list for German-language sites (kicker.de, spiegel.de, …)",
    ),
];

/// Returns the matching preset filter list `(name, url, description)` for a BCP-47 locale tag, if any.
pub fn recommended_regional_list_for_tag(tag: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let lang = tag.trim().split(['-', '_']).next()?.to_ascii_lowercase();
    let preset_name = match lang.as_str() {
        "de" => "EasyList Germany",
        _ => return None,
    };
    PRESET_FILTER_LISTS
        .iter()
        .copied()
        .find(|(name, _, _)| *name == preset_name)
}

/// Detects the current user's UI BCP-47 locale tag (e.g. `de-DE`, `en-US`).
pub fn detect_ui_locale_tag() -> Option<String> {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultLocaleName(lpLocaleName: *mut u16, cchLocaleName: i32) -> i32;
        }
        let mut buf = [0u16; 85];
        let len = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if len > 1 {
            let tag = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
            let trimmed = tag.trim().to_owned();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.split('.').next().unwrap_or("").trim();
            if !trimmed.is_empty() {
                return Some(trimmed.replace('_', "-"));
            }
        }
    }
    None
}

/// Defaults: EasyList + EasyPrivacy, present but disabled.
pub fn default_subscriptions() -> Vec<FilterSubscription> {
    vec![
        FilterSubscription::new("EasyList", "https://easylist.to/easylist/easylist.txt", false),
        FilterSubscription::new(
            "EasyPrivacy",
            "https://easylist.to/easylist/easyprivacy.txt",
            false,
        ),
    ]
}

/// Number of rule lines (non-empty, non-comment, non-header).
pub fn count_rules(text: &str) -> usize {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('!') && !l.starts_with('['))
        .count()
}

/// Result of refreshing a [`FilterSubscription`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchOutcome {
    /// Server returned `304 Not Modified`; the existing `.txt` and compiled `.dat` caches stay valid.
    NotModified,
    /// List was downloaded (or read from disk) and written to the `.txt` cache.
    Updated { rule_count: usize },
}

use crate::winhttp::ConditionalGet;

fn fetch_remote_conditional(
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
    max_bytes: usize,
) -> Result<ConditionalGet, String> {
    crate::winhttp::get_text_conditional(url, etag, last_modified, max_bytes)
}

fn write_validated_cache(url: &str, cache_path: &Path, text: &str) -> Result<usize, String> {
    let count = count_rules(text);
    if count == 0 || text.trim_start().starts_with('<') {
        return Err(format!("{url} is not a filter list"));
    }
    if let Some(dir) = cache_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(cache_path, text).map_err(|e| e.to_string())?;
    Ok(count)
}

fn fetch_and_cache_with(
    sub: &mut FilterSubscription,
    cache_path: &Path,
    fetch_remote: impl FnOnce(&str, Option<&str>, Option<&str>) -> Result<ConditionalGet, String>,
) -> Result<FetchOutcome, String> {
    if !sub.is_remote() {
        let text = std::fs::read_to_string(&sub.url).map_err(|e| format!("{}: {e}", sub.url))?;
        let count = write_validated_cache(&sub.url, cache_path, &text)?;
        sub.rule_count = count;
        sub.last_updated = Some(Utc::now());
        sub.etag = None;
        sub.last_modified = None;
        return Ok(FetchOutcome::Updated { rule_count: count });
    }

    // Only send conditional validators when a non-empty cached `.txt` already exists on disk;
    // otherwise a `304` would leave us without list rules to load.
    let has_cached_txt = std::fs::metadata(cache_path).is_ok_and(|m| m.is_file() && m.len() > 0);
    let send_etag = has_cached_txt.then(|| sub.etag.as_deref()).flatten();
    let send_last_modified = has_cached_txt
        .then(|| sub.last_modified.as_deref())
        .flatten();

    match fetch_remote(&sub.url, send_etag, send_last_modified)? {
        ConditionalGet::NotModified => {
            sub.last_updated = Some(Utc::now());
            Ok(FetchOutcome::NotModified)
        }
        ConditionalGet::Modified {
            body,
            etag,
            last_modified,
        } => {
            let count = write_validated_cache(&sub.url, cache_path, &body)?;
            sub.rule_count = count;
            sub.last_updated = Some(Utc::now());
            sub.etag = etag;
            sub.last_modified = last_modified;
            Ok(FetchOutcome::Updated { rule_count: count })
        }
    }
}

/// Fetches (or re-reads, for local files) a list and updates the subscription & `.txt` cache.
///
/// Uses conditional `If-None-Match` / `If-Modified-Since` headers when a cached `.txt` exists on
/// disk; on `304 Not Modified`, updates `last_updated` without rewriting the cached `.txt`.
/// Blocking; call off the UI thread.
pub fn fetch_and_cache(sub: &mut FilterSubscription) -> Result<FetchOutcome, String> {
    let cache_path = sub.cache_path();
    fetch_and_cache_with(sub, &cache_path, |url, etag, last_modified| {
        fetch_remote_conditional(url, etag, last_modified, MAX_FILTER_LIST_BYTES)
    })
}

/// Fetches (or re-reads, for local files) a list and writes it to the cache.
/// Blocking; call off the UI thread. Returns the rule count.
pub fn download(sub: &FilterSubscription) -> Result<usize, String> {
    let mut updated = sub.clone();
    match fetch_and_cache(&mut updated)? {
        FetchOutcome::NotModified => Ok(if updated.rule_count > 0 {
            updated.rule_count
        } else {
            updated
                .load_cached()
                .map(|text| count_rules(&text))
                .unwrap_or(0)
        }),
        FetchOutcome::Updated { rule_count } => Ok(rule_count),
    }
}

static LAST_AUTO_ATTEMPT: AtomicI64 = AtomicI64::new(0);

/// Throttles automatic background refresh attempts to once per hour.
pub fn auto_refresh_due(now: DateTime<Utc>) -> bool {
    let now = now.timestamp();
    let last = LAST_AUTO_ATTEMPT.load(Ordering::Relaxed);
    now - last >= 3600 && LAST_AUTO_ATTEMPT.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration as StdDuration, SystemTime};

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "arona-filter-lists-{tag}-{}-{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn defaults_disabled_and_stale_logic() {
        let subs = default_subscriptions();
        assert_eq!(subs.len(), 2);
        assert!(subs.iter().all(|s| !s.enabled && s.is_remote()));
        let now = Utc::now();
        let mut s = subs[0].clone();
        assert!(!s.is_stale(now));
        s.enabled = true;
        assert!(s.is_stale(now));
        s.last_updated = Some(now - Duration::hours(12));
        assert!(!s.is_stale(now));
        s.last_updated = Some(now - Duration::hours(25));
        assert!(s.is_stale(now));
        assert_eq!(count_rules("[Adblock Plus 2.0]\n! x\n\n||a^\n##.b\n"), 2);
    }

    #[test]
    fn serde_backward_compatibility_without_etag_or_last_modified() {
        let legacy_json = r#"{
            "name": "EasyList",
            "url": "https://easylist.to/easylist/easylist.txt",
            "enabled": true,
            "last_updated": "2026-01-01T00:00:00Z",
            "rule_count": 42000
        }"#;
        let sub: FilterSubscription = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(sub.name, "EasyList");
        assert_eq!(sub.url, "https://easylist.to/easylist/easylist.txt");
        assert!(sub.enabled);
        assert!(sub.last_updated.is_some());
        assert_eq!(sub.rule_count, 42000);
        assert_eq!(sub.etag, None);
        assert_eq!(sub.last_modified, None);

        let mut with_validators = sub.clone();
        with_validators.etag = Some("\"abc-123\"".to_owned());
        with_validators.last_modified = Some("Wed, 21 Oct 2015 07:28:00 GMT".to_owned());
        let roundtrip: FilterSubscription =
            serde_json::from_str(&serde_json::to_string(&with_validators).unwrap()).unwrap();
        assert_eq!(roundtrip, with_validators);
    }

    #[test]
    fn fetch_and_cache_conditional_304_and_200_behavior() {
        let tmp = TempDirGuard::new("conditional");
        let cache_path = tmp.0.join("list.txt");

        // Even if validators were persisted in JSON, when no `.txt` cache exists on disk
        // we must not send conditional headers (otherwise 304 would leave cache missing).
        let mut sub = FilterSubscription::new("Test", "https://example.com/list.txt", true);
        sub.etag = Some("\"stale-tag\"".to_owned());
        sub.last_modified = Some("Mon, 01 Jan 2024 00:00:00 GMT".to_owned());

        let outcome = fetch_and_cache_with(&mut sub, &cache_path, |_, etag, lm| {
            assert_eq!(etag, None);
            assert_eq!(lm, None);
            Ok(ConditionalGet::Modified {
                body: "[Adblock Plus 2.0]\n||ads.example^\n||tracker.example^\n".to_owned(),
                etag: Some("\"v1\"".to_owned()),
                last_modified: Some("Tue, 02 Jan 2024 00:00:00 GMT".to_owned()),
            })
        })
        .unwrap();
        assert_eq!(outcome, FetchOutcome::Updated { rule_count: 2 });
        assert_eq!(sub.rule_count, 2);
        assert_eq!(sub.etag.as_deref(), Some("\"v1\""));
        assert_eq!(
            sub.last_modified.as_deref(),
            Some("Tue, 02 Jan 2024 00:00:00 GMT")
        );
        assert!(sub.last_updated.is_some());

        // Pin file mtime in the past to assert 304 does NOT rewrite the cached `.txt`.
        let pinned_mtime = SystemTime::UNIX_EPOCH + StdDuration::from_secs(1_700_000_000);
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&cache_path)
            .unwrap();
        file.set_modified(pinned_mtime).unwrap();
        drop(file);
        sub.last_updated = None;

        let outcome = fetch_and_cache_with(&mut sub, &cache_path, |_, etag, lm| {
            assert_eq!(etag, Some("\"v1\""));
            assert_eq!(lm, Some("Tue, 02 Jan 2024 00:00:00 GMT"));
            Ok(ConditionalGet::NotModified)
        })
        .unwrap();
        assert_eq!(outcome, FetchOutcome::NotModified);
        assert!(sub.last_updated.is_some());
        assert_eq!(sub.rule_count, 2);
        assert_eq!(sub.etag.as_deref(), Some("\"v1\""));
        assert_eq!(
            std::fs::metadata(&cache_path).unwrap().modified().unwrap(),
            pinned_mtime
        );

        // Invalid HTML error page must not clobber existing `.txt` cache or validators.
        let err = fetch_and_cache_with(&mut sub, &cache_path, |_, _, _| {
            Ok(ConditionalGet::Modified {
                body: "<html>502 Bad Gateway</html>".to_owned(),
                etag: Some("\"bad\"".to_owned()),
                last_modified: None,
            })
        })
        .unwrap_err();
        assert!(err.contains("not a filter list"));
        assert_eq!(sub.etag.as_deref(), Some("\"v1\""));
        assert_eq!(
            std::fs::read_to_string(&cache_path).unwrap(),
            "[Adblock Plus 2.0]\n||ads.example^\n||tracker.example^\n"
        );

        // 200 OK with updated body rewrites cache and stores new ETag / Last-Modified.
        let outcome = fetch_and_cache_with(&mut sub, &cache_path, |_, etag, lm| {
            assert_eq!(etag, Some("\"v1\""));
            assert_eq!(lm, Some("Tue, 02 Jan 2024 00:00:00 GMT"));
            Ok(ConditionalGet::Modified {
                body: "||a^\n||b^\n||c^\n".to_owned(),
                etag: Some("\"v2\"".to_owned()),
                last_modified: None,
            })
        })
        .unwrap();
        assert_eq!(outcome, FetchOutcome::Updated { rule_count: 3 });
        assert_eq!(sub.rule_count, 3);
        assert_eq!(sub.etag.as_deref(), Some("\"v2\""));
        assert_eq!(sub.last_modified, None);
        assert_eq!(
            std::fs::read_to_string(&cache_path).unwrap(),
            "||a^\n||b^\n||c^\n"
        );
    }

    #[cfg(windows)]
    #[test]
    fn winhttp_conditional_headers_and_local_304_roundtrip() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let hdrs = crate::winhttp::build_conditional_headers(
            Some("  \"tag-1\" "),
            Some("Wed, 21 Oct 2015 07:28:00 GMT"),
        );
        assert_eq!(
            hdrs,
            "If-None-Match: \"tag-1\"\r\nIf-Modified-Since: Wed, 21 Oct 2015 07:28:00 GMT\r\n"
        );
        assert_eq!(
            crate::winhttp::build_conditional_headers(Some("bad\r\nInjected: 1"), Some("")),
            ""
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for idx in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0_u8; 4096];
                let mut req_bytes = Vec::new();
                loop {
                    let n = stream.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    req_bytes.extend_from_slice(&buf[..n]);
                    if req_bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let req_text = String::from_utf8_lossy(&req_bytes).to_ascii_lowercase();
                match idx {
                    0 => {
                        assert!(!req_text.contains("if-none-match:"));
                        assert!(!req_text.contains("if-modified-since:"));
                        let body = "[Adblock Plus 2.0]\n||ads.example^\n";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nLast-Modified: Wed, 21 Oct 2015 07:28:00 GMT\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        stream.write_all(resp.as_bytes()).unwrap();
                    }
                    1 => {
                        assert!(req_text.contains("if-none-match: \"v1\""));
                        assert!(req_text.contains("if-modified-since: wed, 21 oct 2015 07:28:00 gmt"));
                        let resp = "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n";
                        stream.write_all(resp.as_bytes()).unwrap();
                    }
                    _ => {
                        let body = "||too-big^\n||exceeds-limit^\n";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        stream.write_all(resp.as_bytes()).unwrap();
                    }
                }
            }
        });

        let url = format!("http://{addr}/list.txt");
        let first = crate::winhttp::get_text_conditional(&url, None, None, 4096).unwrap();
        assert_eq!(
            first,
            ConditionalGet::Modified {
                body: "[Adblock Plus 2.0]\n||ads.example^\n".to_owned(),
                etag: Some("\"v1\"".to_owned()),
                last_modified: Some("Wed, 21 Oct 2015 07:28:00 GMT".to_owned()),
            }
        );

        let second = crate::winhttp::get_text_conditional(
            &url,
            Some("\"v1\""),
            Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            4096,
        )
        .unwrap();
        assert_eq!(second, ConditionalGet::NotModified);

        let third = crate::winhttp::get_text_conditional(&url, None, None, 8).unwrap_err();
        assert!(third.contains("exceeds"));

        server.join().unwrap();
    }

    #[test]
    fn recommended_regional_list_matches_locale_language() {
        let de = recommended_regional_list_for_tag("de-DE").expect("de-DE should match");
        assert_eq!(de.0, "EasyList Germany");
        assert!(recommended_regional_list_for_tag("de_AT").is_some());
        assert!(recommended_regional_list_for_tag("en-US").is_none());
        assert!(recommended_regional_list_for_tag("").is_none());
    }
}
