//! Adblock filter list subscriptions (EasyList etc.): persisted metadata + on-disk text cache.

use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Lists older than this are refreshed automatically (daily background refresh).
pub const MAX_AGE_DAYS: i64 = 1;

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
}

impl FilterSubscription {
    pub fn new(name: &str, url: &str, enabled: bool) -> Self {
        Self {
            name: name.to_owned(),
            url: url.to_owned(),
            enabled,
            last_updated: None,
            rule_count: 0,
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
        "uBlock Origin – Quick Fixes",
        "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt",
        "Fast-updating fixes for YouTube, streaming popups, and anti-adblock walls",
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

/// Fetches (or re-reads, for local files) a list and writes it to the cache.
/// Blocking; call off the UI thread. Returns the rule count.
pub fn download(sub: &FilterSubscription) -> Result<usize, String> {
    let text = if sub.is_remote() {
        crate::live_folders::http_get_text(&sub.url, 30_000)?
    } else {
        std::fs::read_to_string(&sub.url).map_err(|e| format!("{}: {e}", sub.url))?
    };
    let count = count_rules(&text);
    if count == 0 || text.trim_start().starts_with('<') {
        return Err(format!("{} is not a filter list", sub.url));
    }
    let path = sub.cache_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(count)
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
}
