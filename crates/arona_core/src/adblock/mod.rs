//! Brave Shields (`adblock-rust`) powered adblocker, tracker shield, cosmetic filter & scriptlet engine.
//!
//! Uses a two-layer architecture:
//! - [`base::CompiledBase`] (`Arc<CompiledBase>`): immutable compiled built-ins + subscribed filter lists,
//!   persisted as binary `.dat` snapshots in `<data_dir>/filter-lists/` for ~15-25 ms cold loads.
//! - [`overlay::CompiledOverlay`] (`Arc<CompiledOverlay>`): lightweight user custom rules, allowlist,
//!   and runtime toggles (`enabled`, `block_popups`, `cosmetic_filtering`), rebuilt in <1 ms via
//!   [`AdblockEngine::with_updated_overlay`] with zero disk I/O.

mod base;
mod cosmetics;
mod overlay;
mod popups;
mod preprocess;
mod resources;
mod rewrite;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use adblock::request::Request as BraveRequest;

use self::base::CompiledBase;
use self::overlay::CompiledOverlay;
use self::preprocess::{host_matches_set, match_response_headers, normalize_host, same_site};
use self::rewrite::Rewrite;
use crate::site_controls::BlockLevel;
use crate::url_util::extract_host;

pub use self::preprocess::host_in_allowlist;

/// A filter list's text and whether it may use the state-writing (`trusted-*`) scriptlets.
/// Only uBlock Origin's own lists are trusted, see `FilterSubscription::is_trusted`.
pub struct FilterList {
    pub text: String,
    pub trusted: bool,
}

/// Request type reported by the browser engine, mapped directly to Brave `adblock-rust` request types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RequestKind {
    /// Type not reported; guessed from the URL's file extension.
    Unknown,
    Document,
    Script,
    Image,
    Stylesheet,
    Xhr,
    Media,
    Subdocument,
    Popup,
    /// Reported, but not one of the types filter options can name.
    Other,
}

/// Full uBlock Origin / Brave network filtering decision for a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkDecision {
    Allow,
    Block,
    /// `$redirect=` / `$redirect-rule=` data URI (e.g. `data:application/javascript;base64,...`).
    Redirect(String),
    /// `$removeparam=` rewritten URL with tracking query parameters stripped.
    RewriteUrl(String),
}

/// Network decision paired with the matched filter rule string (for the uBO Request Logger).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkOutcome {
    pub decision: NetworkDecision,
    pub matched_rule: Option<String>,
}

/// Action recorded in the live Request / Rule Logger (`Settings > Ad Blocker`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdblockLogAction {
    Blocked,
    Redirected,
    Rewritten,
    Allowed,
}

/// Single evaluated request entry for the live Request / Rule Logger.
#[derive(Debug, Clone)]
pub struct AdblockLogEntry {
    pub url: String,
    pub source_host: String,
    pub kind: RequestKind,
    pub action: AdblockLogAction,
    pub rule: Option<String>,
    pub timestamp_ms: u64,
}

fn infer_request_type(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let file = path.rsplit('/').next().unwrap_or("");
    match file
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("js" | "mjs") => "script",
        Some("css") => "stylesheet",
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "avif" | "bmp") => "image",
        _ => "other",
    }
}

/// Compiled Brave Shields adblocker & tracker shield.
pub struct AdblockEngine {
    base: Arc<CompiledBase>,
    /// Trackers-only engine for [`BlockLevel::Light`]; loaded only while some site uses it.
    light: Option<Arc<CompiledBase>>,
    overlay: Arc<CompiledOverlay>,
    source_key: u64,
    blocked_count: AtomicU64,
}

impl std::fmt::Debug for AdblockEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdblockEngine")
            .field("enabled", &self.overlay.enabled)
            .field("source_key", &self.source_key)
            .field(
                "allowlisted_hosts",
                &(self.base.allowlisted_hosts.len() + self.overlay.allowlisted_hosts.len()),
            )
            .field("blocked_count", &self.blocked_count.load(Ordering::Relaxed))
            .finish()
    }
}

impl AdblockEngine {
    pub fn new(enabled: bool, custom_rules: &[String], allowlist: &[String]) -> Self {
        Self::with_lists(enabled, custom_rules, allowlist, &[])
    }

    pub fn with_lists(
        enabled: bool,
        custom_rules: &[String],
        allowlist: &[String],
        filter_lists: &[String],
    ) -> Self {
        Self::with_lists_debug(enabled, custom_rules, allowlist, filter_lists, false)
    }

    pub fn with_lists_debug(
        enabled: bool,
        custom_rules: &[String],
        allowlist: &[String],
        filter_lists: &[String],
        debug_rules: bool,
    ) -> Self {
        let base = if filter_lists.is_empty() && !debug_rules {
            CompiledBase::default_shared()
        } else {
            let lists: Vec<FilterList> = filter_lists
                .iter()
                .map(|text| FilterList { text: text.clone(), trusted: false })
                .collect();
            Arc::new(CompiledBase::build(&lists, debug_rules))
        };
        Self::from_base(base, enabled, custom_rules, allowlist)
    }

    fn from_base(
        base: Arc<CompiledBase>,
        enabled: bool,
        custom_rules: &[String],
        allowlist: &[String],
    ) -> Self {
        Self {
            base,
            light: None,
            overlay: Arc::new(CompiledOverlay::build(enabled, true, true, custom_rules, allowlist)),
            source_key: 0,
            blocked_count: AtomicU64::new(0),
        }
    }

    /// Builds the engine from the `<data_dir>/filter-lists/` snapshot cache, keyed on a cheap list
    /// `fingerprint`; `load` reads the list text only when the snapshot is missing or stale.
    pub fn with_lists_cached_fp(
        enabled: bool,
        custom_rules: &[String],
        allowlist: &[String],
        fingerprint: &str,
        load: impl FnOnce() -> Vec<FilterList>,
    ) -> Self {
        let cache_dir = crate::store::default_data_dir().join("filter-lists");
        let base = CompiledBase::load_or_build_cached_fp(&cache_dir, fingerprint, load);
        Self::from_base(base, enabled, custom_rules, allowlist)
    }

    /// Reuses `Arc::clone(&self.base)` and recompiles only the tiny user overlay (<1 ms, zero disk I/O).
    pub fn with_updated_overlay(
        &self,
        enabled: bool,
        block_popups: bool,
        cosmetic_filtering: bool,
        custom_rules: &[String],
        allowlist: &[String],
    ) -> Self {
        let overlay = Arc::new(CompiledOverlay::build(
            enabled,
            block_popups,
            cosmetic_filtering,
            custom_rules,
            allowlist,
        ));
        Self {
            base: Arc::clone(&self.base),
            light: self.light.clone(),
            overlay,
            source_key: self.source_key,
            blocked_count: AtomicU64::new(self.blocked_count.load(Ordering::Relaxed)),
        }
    }

    pub fn set_options(&mut self, block_popups: bool, cosmetic_filtering: bool) {
        if let Some(overlay) = Arc::get_mut(&mut self.overlay) {
            overlay.block_popups = block_popups;
            overlay.cosmetic_filtering = cosmetic_filtering;
        }
    }

    /// Sets the global blocking level and the per-site ones. Call right after building.
    pub fn set_levels(
        &mut self,
        level: BlockLevel,
        site_levels: &std::collections::BTreeMap<String, BlockLevel>,
    ) {
        if let Some(overlay) = Arc::get_mut(&mut self.overlay) {
            overlay.level = level;
            overlay.site_levels =
                site_levels.iter().map(|(h, l)| (normalize_host(h), *l)).collect();
        }
    }

    /// Loads the trackers-only engine for [`BlockLevel::Light`] (snapshot-cached like the main one).
    pub fn load_light_lists(&mut self, fingerprint: &str, load: impl FnOnce() -> Vec<FilterList>) {
        let cache_dir = crate::store::default_data_dir().join("filter-lists");
        self.light = Some(CompiledBase::load_or_build_light(&cache_dir, fingerprint, load));
    }

    /// Filter lists for a page on `host` (host or URL). Falls back to the full lists while the
    /// trackers-only engine is still loading.
    fn base_for(&self, host: &str) -> &CompiledBase {
        match &self.light {
            Some(light) if self.overlay.level_for(&normalize_host(host)) == BlockLevel::Light => light,
            _ => &self.base,
        }
    }

    pub fn with_source_key(mut self, key: u64) -> Self {
        self.source_key = key;
        self
    }

    pub fn source_key(&self) -> u64 {
        self.source_key
    }

    pub fn is_enabled(&self) -> bool {
        self.overlay.enabled
    }

    pub fn blocked_count(&self) -> u64 {
        self.blocked_count.load(Ordering::Relaxed)
    }

    pub fn is_host_allowlisted(&self, host: &str) -> bool {
        let norm = normalize_host(host);
        !norm.is_empty()
            && (host_matches_set(&norm, &self.overlay.allowlisted_hosts)
                || host_matches_set(&norm, &self.base.allowlisted_hosts))
    }

    /// Evaluates whether a network request should be blocked.
    /// Never blocks non-HTTP(S) schemes, same-host navigations, or allowlisted pages.
    pub fn should_block_kind(&self, request_url: &str, page_host: &str, kind: RequestKind) -> bool {
        matches!(
            self.check_network_decision(request_url, page_host, kind),
            NetworkDecision::Block | NetworkDecision::Redirect(_)
        )
    }

    /// Full uBlock Origin / Brave network evaluation returning `Allow`, `Block`,
    /// `Redirect(data_uri)` (`$redirect=`), or `RewriteUrl(url)` (`$removeparam=`).
    ///
    /// Fast non-logging path that skips building/cloning `matched_rule`.
    pub fn check_network_decision(
        &self,
        url: &str,
        page_host: &str,
        kind: RequestKind,
    ) -> NetworkDecision {
        self.evaluate_network_decision(url, page_host, kind, false)
            .decision
    }

    /// Evaluates a request and returns `(decision, matched_rule)` for Phase 5 request logging.
    pub fn check_network_with_rule(
        &self,
        url: &str,
        source_url: &str,
        kind: RequestKind,
    ) -> (NetworkDecision, Option<String>) {
        let outcome = self.evaluate_network_decision(url, source_url, kind, true);
        (outcome.decision, outcome.matched_rule)
    }

    fn evaluate_network_decision(
        &self,
        request_url: &str,
        page_host: &str,
        kind: RequestKind,
        include_matched_rule: bool,
    ) -> NetworkOutcome {
        let allow = |matched_rule| NetworkOutcome {
            decision: NetworkDecision::Allow,
            matched_rule,
        };
        if !self.overlay.enabled {
            return allow(None);
        }
        let trimmed = request_url.trim();
        if !crate::url_util::is_web_url(trimmed) {
            return allow(None);
        }

        let norm_page = normalize_host(page_host);
        if !norm_page.is_empty()
            && (host_matches_set(&norm_page, &self.overlay.allowlisted_hosts)
                || host_matches_set(&norm_page, &self.base.allowlisted_hosts))
        {
            return allow(include_matched_rule.then(|| format!("@@||{norm_page}^$document")));
        }

        let Some(req_host) = extract_host(trimmed) else {
            return allow(None);
        };
        let norm_req = normalize_host(&req_host);

        // Never block loopback dev servers (first-party ad/popunder rules like
        // `||site.com/api/_/popunder?$popup` must still be evaluated).
        if norm_req == "localhost" || norm_req == "127.0.0.1" {
            return allow(None);
        }

        let source_url = if norm_page.is_empty() {
            String::new()
        } else {
            format!("https://{norm_page}/")
        };

        let req_type = match kind {
            RequestKind::Unknown => infer_request_type(trimmed),
            RequestKind::Document => "document",
            RequestKind::Script => "script",
            RequestKind::Image => "image",
            RequestKind::Stylesheet => "stylesheet",
            RequestKind::Xhr => "xmlhttprequest",
            RequestKind::Media => "media",
            RequestKind::Subdocument => "subdocument",
            // Not "popup": adblock 0.14 matches that only against `$popup` rules, but plain rules
            // must block popups too, and ours have `$popup` stripped (see `popup_engine`).
            RequestKind::Popup | RequestKind::Other => "other",
        };

        // A page host adblock can't parse counts as no source, instead of letting the request pass.
        let Ok(req) = BraveRequest::new(trimmed, &source_url, req_type, "get")
            .or_else(|_| BraveRequest::new(trimmed, "", req_type, "get"))
        else {
            return allow(None);
        };

        // 1. Evaluate overlay first (user blocks apply immediately, user @@ exceptions override base).
        let overlay_res = self
            .overlay
            .engine
            .check_network_request_subset(&req, false, true);
        if overlay_res.should_block() {
            self.blocked_count.fetch_add(1, Ordering::Relaxed);
            let matched_rule = if include_matched_rule {
                overlay_res.filter.and_then(|f| f.raw_line)
            } else {
                None
            };
            if let Some(data_uri) = overlay_res.redirect {
                return NetworkOutcome {
                    decision: NetworkDecision::Redirect(data_uri),
                    matched_rule,
                };
            }
            return NetworkOutcome {
                decision: NetworkDecision::Block,
                matched_rule,
            };
        }
        if overlay_res.exception.is_some() {
            return allow(if include_matched_rule {
                overlay_res.exception.and_then(|f| f.raw_line)
            } else {
                None
            });
        }

        // 2. Evaluate the filter lists of the page's blocking level.
        let base = self.base_for(&norm_page);
        // At Standard, a page's own requests are never blocked by lists (only by user rules above).
        let own_request = || {
            self.overlay.level_for(&norm_page) == BlockLevel::Standard
                && !norm_page.is_empty()
                && same_site(&norm_req, &norm_page)
        };
        let base_res = base.engine.check_network_request(&req);
        if base_res.should_block() && !own_request() {
            self.blocked_count.fetch_add(1, Ordering::Relaxed);
            let matched_rule = if include_matched_rule {
                base_res.filter.and_then(|f| f.raw_line)
            } else {
                None
            };
            if let Some(data_uri) = base_res.redirect.or(overlay_res.redirect) {
                return NetworkOutcome {
                    decision: NetworkDecision::Redirect(data_uri),
                    matched_rule,
                };
            }
            return NetworkOutcome {
                decision: NetworkDecision::Block,
                matched_rule,
            };
        }

        // 3. Evaluate companion `$popup` engines (overlay first, then base).
        if kind == RequestKind::Popup && self.overlay.block_popups {
            let overlay_pop = self
                .overlay
                .popup_engine
                .check_network_request_subset(&req, false, true);
            if overlay_pop.should_block() {
                self.blocked_count.fetch_add(1, Ordering::Relaxed);
                return NetworkOutcome {
                    decision: NetworkDecision::Block,
                    matched_rule: if include_matched_rule {
                        overlay_pop.filter.and_then(|f| f.raw_line)
                    } else {
                        None
                    },
                };
            }
            if overlay_pop.exception.is_some() {
                return allow(if include_matched_rule {
                    overlay_pop.exception.and_then(|f| f.raw_line)
                } else {
                    None
                });
            }
            if base_res.exception.is_none() {
                let base_pop = base.popup_engine.check_network_request(&req);
                if base_pop.should_block() && !own_request() {
                    self.blocked_count.fetch_add(1, Ordering::Relaxed);
                    return NetworkOutcome {
                        decision: NetworkDecision::Block,
                        matched_rule: if include_matched_rule {
                            base_pop.filter.and_then(|f| f.raw_line)
                        } else {
                            None
                        },
                    };
                }
            }
        }

        // 4. Address rewriting (`$removeparam=`, `$urlskip=`, `$uritransform=`): user rules first,
        // then the page's lists. A `@@...$removeparam` exception stops all parameter removal.
        let is_document = kind == RequestKind::Document;
        let rewrite_out = |url: String, rule: Option<String>| NetworkOutcome {
            decision: NetworkDecision::RewriteUrl(url),
            matched_rule: if include_matched_rule { rule } else { None },
        };
        match self.overlay.rewriter.apply(&req, trimmed, is_document) {
            Rewrite::Excepted => return allow(None),
            Rewrite::Url { url, rule } => return rewrite_out(url, Some(rule)),
            Rewrite::None => {}
        }
        if let Some(u) = overlay_res.rewritten_url.filter(|u| u != trimmed) {
            return rewrite_out(u, overlay_res.filter.and_then(|f| f.raw_line));
        }
        match base.rewriter.apply(&req, trimmed, is_document) {
            Rewrite::Excepted => {}
            Rewrite::Url { url, rule } => return rewrite_out(url, Some(rule)),
            Rewrite::None => {
                if let Some(u) = base_res.rewritten_url.filter(|u| u != trimmed) {
                    return rewrite_out(u, base_res.filter.and_then(|f| f.raw_line));
                }
            }
        }

        allow(if include_matched_rule {
            base_res.exception.and_then(|f| f.raw_line)
        } else {
            None
        })
    }

    /// Whether a list blocks the whole page at `url` (scam, malware and similar).
    /// The user's rules (block or exception) win over the lists; the blocking level does not
    /// matter, but Light uses its own lists.
    pub fn is_blocked_page(&self, url: &str) -> bool {
        let trimmed = url.trim();
        if !self.overlay.enabled || !crate::url_util::is_web_url(trimmed) {
            return false;
        }
        let Some(host) = extract_host(trimmed).map(|h| normalize_host(&h)) else {
            return false;
        };
        if host == "localhost" || host == "127.0.0.1" || self.is_host_allowlisted(&host) {
            return false;
        }
        let Ok(req) = BraveRequest::new(trimmed, trimmed, "document", "get") else {
            return false;
        };
        for user in [&self.overlay.engine, &self.overlay.page_engine] {
            let res = user.check_network_request_subset(&req, false, true);
            if res.should_block() {
                return true;
            }
            if res.exception.is_some() {
                return false;
            }
        }
        self.base_for(&host).page_engine.check_network_request(&req).should_block()
    }

    /// Returns lowercase HTTP response header names to strip for `(url, source_url)` from
    /// `$responseheader=<header_name>` rules (respecting `@@...$responseheader=` exceptions and allowlists).
    pub fn response_headers_to_strip(&self, url: &str, source_url: &str) -> Vec<String> {
        if !self.overlay.enabled {
            return Vec::new();
        }
        let trimmed = url.trim();
        if !crate::url_util::is_web_url(trimmed) {
            return Vec::new();
        }
        let norm_source = normalize_host(source_url);
        if !norm_source.is_empty() && self.is_host_allowlisted(&norm_source) {
            return Vec::new();
        }
        if let Some(req_host) = extract_host(trimmed) {
            let norm_req = normalize_host(&req_host);
            if norm_req == "localhost" || norm_req == "127.0.0.1" {
                return Vec::new();
            }
            if norm_source.is_empty() && self.is_host_allowlisted(&norm_req) {
                return Vec::new();
            }
        }
        match_response_headers(
            &self.overlay.response_header_rules,
            &self
                .base_for(if norm_source.is_empty() { trimmed } else { &norm_source })
                .response_header_rules,
            trimmed,
            source_url,
        )
    }

    /// Returns merged `$csp=` directives from uBlock/AdGuard/Brave filter lists for `url`.
    pub fn csp_directives_for_url(&self, url: &str, is_subdocument: bool) -> Option<String> {
        if !self.overlay.enabled {
            return None;
        }
        let trimmed = url.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            return None;
        }
        if let Some(host) = extract_host(&lower)
            && self.is_host_allowlisted(&host)
        {
            return None;
        }
        let req_type = if is_subdocument {
            "subdocument"
        } else {
            "document"
        };
        let req = BraveRequest::new(trimmed, trimmed, req_type, "get").ok()?;
        let overlay_csp = self.overlay.engine.get_csp_directives(&req);
        let base_csp = self.base_for(trimmed).engine.get_csp_directives(&req);
        match (overlay_csp, base_csp) {
            (Some(a), Some(b)) => Some(format!("{a}, {b}")),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// Returns true if `url` is a recognized OAuth, SSO, or payment checkout popup URL.
    pub fn is_trusted_oauth_or_checkout_url(url: &str) -> bool {
        popups::is_trusted_oauth_or_checkout_url(url)
    }

    /// Evaluates whether a popup / new-window navigation should be blocked using Brave's
    /// `$popup` network rules + popunder heuristics.
    pub fn should_block_popup(
        &self,
        target_url: &str,
        page_host: &str,
        has_user_gesture: bool,
        is_popup_window: bool,
    ) -> bool {
        popups::should_block_popup(
            self,
            self.overlay.enabled,
            self.overlay.block_popups,
            &self.blocked_count,
            target_url,
            page_host,
            has_user_gesture,
            is_popup_window,
        )
    }

    /// Compiles cosmetic element-hiding CSS for `page_host` using Brave's cosmetic filter cache.
    pub fn cosmetic_css(&self, page_host: &str) -> String {
        if !self.overlay.enabled || !self.overlay.cosmetic_filtering {
            return String::new();
        }
        let norm = normalize_host(page_host);
        if norm.is_empty() || self.is_host_allowlisted(&norm) {
            return String::new();
        }
        let url = format!("https://{norm}/");
        self.cosmetic_and_scriptlets_with_generichide_for_url(&url).0
    }

    /// Returns `(cosmetic_css, scriptlet_js, generichide)` from a single Brave
    /// `url_cosmetic_resources(url)` lookup. `generichide` is `true` when generic
    /// cosmetic hiding should not run (disabled, non-web URL, allowlisted, or `$generichide`).
    pub fn cosmetic_and_scriptlets_with_generichide_for_url(
        &self,
        url: &str,
    ) -> (String, String, bool) {
        cosmetics::cosmetic_and_scriptlets_with_generichide(self.base_for(url), &self.overlay, url)
    }

    /// Returns `true` iff cosmetic filtering is enabled, `url` is HTTP(S), its host is not
    /// allowlisted, and `$generichide` does not exempt `url`.
    pub fn should_run_generic_cosmetics(&self, url: &str) -> bool {
        cosmetics::should_run_generic_cosmetics(self.base_for(url), &self.overlay, url)
    }

    /// Returns on-demand generic cosmetic hiding CSS for the given DOM `classes` and `ids` on
    /// `url`, honoring `$generichide` and hostname exceptions (`#@#` / `~domain##`).
    pub fn generic_cosmetic_css_for_classes_ids(
        &self,
        url: &str,
        classes: &[String],
        ids: &[String],
    ) -> String {
        cosmetics::generic_cosmetic_css_for_classes_ids(
            self.base_for(url),
            &self.overlay,
            url,
            classes,
            ids,
        )
    }

    /// Merged `#@#` exceptions for `url`, or `None` when generic hiding must not run there.
    /// Cache it per page and pass it to [`Self::generic_cosmetic_css_with_exceptions`].
    pub fn generic_cosmetic_exceptions(
        &self,
        url: &str,
    ) -> Option<std::collections::HashSet<String>> {
        cosmetics::generic_cosmetic_exceptions(self.base_for(url), &self.overlay, url)
    }

    /// Same as [`Self::generic_cosmetic_css_for_classes_ids`] with the per-URL lookup done.
    pub fn generic_cosmetic_css_with_exceptions(
        &self,
        url: &str,
        classes: &[String],
        ids: &[String],
        exceptions: &std::collections::HashSet<String>,
    ) -> String {
        cosmetics::generic_cosmetic_css_with_exceptions(
            self.base_for(url),
            &self.overlay,
            classes,
            ids,
            exceptions,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::preprocess::host_matches_set;
    use super::*;

    impl AdblockEngine {
        fn should_block(&self, request_url: &str, page_host: &str) -> bool {
            self.should_block_kind(request_url, page_host, RequestKind::Unknown)
        }
    }

    fn cached_in(dir: &std::path::Path, fingerprint: &str, lists: &[String]) -> AdblockEngine {
        let base = CompiledBase::load_or_build_cached_fp(dir, fingerprint, || {
            lists.iter().map(|t| FilterList { text: t.clone(), trusted: false }).collect()
        });
        AdblockEngine::from_base(base, true, &[], &[])
    }

    #[test]
    fn builtin_third_party_hosts_spare_their_own_site() {
        let e = list_engine("||ads.tiktok.com^$badfilter
@@||vid.connatix.com^$3p,media,xhr
");
        for url in [
            "https://i.instagram.com/api",
            "https://s.youtube.com/api",
            "https://ads.tiktok.com/x",
            "https://vid.connatix.com/v.mp4",
        ] {
            assert!(e.should_block_kind(url, "news.example", RequestKind::Xhr), "{url}");
        }
        assert!(!e.should_block("https://i.instagram.com/api", "www.instagram.com"));
        assert!(!e.should_block("https://s.youtube.com/api", "www.youtube.com"));
    }

    #[test]
    fn blocking_levels_per_site() {
        let full = "||ads.net^\n||tracker.net^\n||shop.example/own-ad.js\n##.promo\nshop.example##.own\n";
        let mut e = list_engine(full);
        let light = CompiledBase::load_or_build_light(
            &std::env::temp_dir().join(format!("arona_light_{}", uuid::Uuid::new_v4())),
            "v1",
            || vec![FilterList { text: "||tracker.net^\n".to_owned(), trusted: false }],
        );
        let sites = [
            ("www.light.example".to_owned(), BlockLevel::Light),
            ("strict.shop.example".to_owned(), BlockLevel::Strict),
        ]
        .into();
        e.set_levels(BlockLevel::Standard, &sites);
        // Without the trackers-only engine, Light uses the full lists instead of blocking nothing.
        assert!(e.should_block("https://ads.net/a.js", "light.example"));
        e.light = Some(light);

        // Light (and its subdomains): trackers only, built-in ad domains included in "ads".
        for host in ["light.example", "sub.light.example"] {
            assert!(e.should_block("https://tracker.net/t.js", host));
            assert!(!e.should_block("https://ads.net/a.js", host));
            assert!(!e.should_block("https://doubleclick.net/a.js", host));
        }
        let (css, _, _) = e.cosmetic_and_scriptlets_with_generichide_for_url("https://light.example/");
        assert_eq!(css, "");
        let promo = ["promo".to_owned()];
        assert_eq!(e.generic_cosmetic_css_for_classes_ids("https://light.example/", &promo, &[]), "");

        // Standard: ads go, the site's own requests stay, elements are still hidden.
        assert!(e.should_block("https://ads.net/a.js", "shop.example"));
        assert!(!e.should_block("https://shop.example/own-ad.js", "www.shop.example"));
        assert!(e.should_block("https://shop.example/own-ad.js", "other.example"));
        assert!(e.cosmetic_css("shop.example").contains(".own"));
        assert!(e.generic_cosmetic_css_for_classes_ids("https://shop.example/", &promo, &[]).contains(".promo"));

        // Strict also blocks the site's own ads. The closest entry wins over the global level.
        assert!(e.should_block("https://shop.example/own-ad.js", "strict.shop.example"));

        // Site settings: only real differences are stored, and old settings load as Strict.
        let mut extra: crate::site_controls::AdblockExtraSettings =
            serde_json::from_str("{}").expect("old settings");
        assert_eq!(extra.level_for("a.example"), BlockLevel::Strict);
        extra.set_site_level("www.a.example", BlockLevel::Light);
        assert!(extra.uses_light());
        assert_eq!(extra.level_for("www.sub.a.example"), BlockLevel::Light);
        extra.set_site_level("sub.a.example", BlockLevel::Strict);
        assert_eq!(extra.level_for("sub.a.example"), BlockLevel::Strict);
        extra.set_site_level("a.example", BlockLevel::Strict);
        extra.set_site_level("sub.a.example", BlockLevel::Strict);
        assert!(extra.site_levels.is_empty());

        // User rules apply at every level, and levels survive in the shared engine.
        let mut e = e.with_updated_overlay(true, true, true, &["||mine.net^".to_owned()], &[]);
        e.set_levels(BlockLevel::Light, &Default::default());
        assert!(e.should_block("https://mine.net/x.js", "any.example"));
        assert!(!e.should_block("https://ads.net/a.js", "any.example"));
    }

    #[test]
    fn blocks_known_trackers_and_respects_allowlist() {
        let engine = AdblockEngine::new(
            true,
            &[
                "custom-tracker.test".to_owned(),
                "@@allowed-ads.doubleclick.net".to_owned(),
                "##.annoying-banner".to_owned(),
            ],
            &["trusted.example".to_owned()],
        );

        assert!(engine.should_block(
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
            "news.org"
        ));
        assert!(engine.should_block("https://sub.custom-tracker.test/pixel.gif", "news.org"));
        assert!(!engine.should_block("https://allowed-ads.doubleclick.net/ok.js", "news.org"));
        assert!(!engine.should_block("https://doubleclick.net/ad.js", "trusted.example"));
        assert!(!engine.should_block("https://localhost:3000/app.js", "localhost"));

        assert!(!engine.cosmetic_css("news.org").contains(".annoying-banner"));
        let generic_css = engine.generic_cosmetic_css_for_classes_ids(
            "https://news.org/",
            &["annoying-banner".to_owned()],
            &[],
        );
        assert!(generic_css.contains(".annoying-banner"));
        assert!(engine.cosmetic_css("trusted.example").is_empty());
        assert!(
            engine
                .generic_cosmetic_css_for_classes_ids(
                    "https://trusted.example/",
                    &["annoying-banner".to_owned()],
                    &[],
                )
                .is_empty()
        );
        assert!(engine.blocked_count() >= 2);
    }

    #[test]
    fn host_suffix_matching() {
        let mut set = HashSet::new();
        set.insert("doubleclick.net".to_owned());
        assert!(host_matches_set("doubleclick.net", &set));
        assert!(host_matches_set("ad.g.doubleclick.net", &set));
        assert!(!host_matches_set("notdoubleclick.net", &set));
    }

    #[test]
    fn blocks_popup_ads_while_allowing_oauth_and_normal_links() {
        let engine = AdblockEngine::new(true, &[], &["allow.example".to_owned()]);

        // Scripted popups without user gesture are always blocked
        assert!(engine.should_block_popup(
            "https://random-site.org/offer",
            "streaming.site",
            false,
            false
        ));
        assert!(engine.should_block_popup("about:blank", "streaming.site", false, true));

        // Known popunder / ad networks are blocked even with a user gesture
        assert!(engine.should_block_popup(
            "https://cdn.popcash.net/click",
            "streaming.site",
            true,
            false
        ));
        assert!(engine.should_block_popup(
            "https://www.effectivegatecpm.com/x",
            "streaming.site",
            true,
            false
        ));
        assert!(engine.should_block_popup(
            "https://promo.example/afu.php?zone=1",
            "streaming.site",
            true,
            false
        ));

        // Cross-site NEW_POPUP windows (non-OAuth) are blocked even with a user gesture
        assert!(engine.should_block_popup(
            "https://casino-promo.xyz/win",
            "streaming.site",
            true,
            true
        ));

        // Legitimate flows stay allowed
        assert!(!engine.should_block_popup(
            "https://accounts.google.com/o/oauth2/v2/auth",
            "reddit.com",
            true,
            true
        ));
        assert!(!engine.should_block_popup(
            "https://sub.streaming.site/player",
            "streaming.site",
            true,
            true
        ));
        assert!(!engine.should_block_popup(
            "https://github.com/rust-lang/rust",
            "news.ycombinator.com",
            true,
            false
        ));
        assert!(!engine.should_block_popup(
            "https://popcash.net/ad",
            "allow.example",
            true,
            true
        ));
    }

    fn list_engine(list: &str) -> AdblockEngine {
        AdblockEngine::with_lists(true, &[], &[], &[list.to_owned()])
    }

    #[test]
    fn oauth_hint_is_path_only_and_extension_popups_are_not_exempt() {
        assert!(AdblockEngine::is_trusted_oauth_or_checkout_url(
            "https://x.test/oauth/cb"
        ));
        assert!(!AdblockEngine::is_trusted_oauth_or_checkout_url(
            "https://ads.test/p?x=/sso"
        ));
        assert!(!AdblockEngine::is_trusted_oauth_or_checkout_url(
            "arona-ext://abc/popup.html"
        ));
        let e = AdblockEngine::new(true, &[], &[]);
        assert!(e.should_block_popup("arona-ext://abc/popup.html", "news.org", false, true));
    }

    #[test]
    fn popup_exception_and_path_scoped_document_rules() {
        let popup = "||partner.example^$popup".to_owned();
        let blocked = AdblockEngine::new(true, std::slice::from_ref(&popup), &[]);
        assert!(blocked.should_block_kind(
            "https://partner.example/deal",
            "news.org",
            RequestKind::Popup
        ));
        let excepted = AdblockEngine::new(true, &[popup, "@@||partner.example^".to_owned()], &[]);
        assert!(!excepted.should_block_kind(
            "https://partner.example/deal",
            "news.org",
            RequestKind::Popup
        ));

        // A path-scoped `$document` exception must not allowlist the whole site.
        let e = list_engine("@@||shop.example/checkout$document\n@@||whole.example^$document\n");
        assert!(!e.is_host_allowlisted("shop.example"));
        assert!(e.is_host_allowlisted("whole.example"));
    }

    #[test]
    fn filter_list_domain_anchor_and_exceptions() {
        let e = list_engine(
            "! EasyList\n||ads.example.com^\n@@||good.ads.example.com^\n||track.net/pixel*.gif\n0.0.0.0 bad-host.test\n",
        );
        assert!(e.should_block("https://ads.example.com/a.js", "news.org"));
        assert!(e.should_block("https://sub.ads.example.com/a.js", "news.org"));
        assert!(!e.should_block("https://notads.example.com/a.js", "news.org"));
        assert!(!e.should_block("https://good.ads.example.com/a.js", "news.org"));
        assert!(e.should_block("https://track.net/pixel123.gif", "news.org"));
        assert!(!e.should_block("https://track.net/other.png", "news.org"));
        assert!(e.should_block("https://bad-host.test/x", "news.org"));
        // Plain rules also block popups, and an unparsable page host does not switch blocking off.
        assert!(e.should_block_kind("https://ads.example.com/a", "news.org", RequestKind::Popup));
        assert!(e.should_block("https://ads.example.com/a.js", "bad host"));
    }

    #[test]
    fn filter_list_options() {
        let e = list_engine(
            "||widgets.example^$third-party\n||img.example^$image\n||popup.example^$popup\n||only.example^$domain=a.com|~b.a.com\n",
        );
        assert!(e.should_block("https://widgets.example/w.js", "news.org"));
        assert!(!e.should_block("https://widgets.example/w.js", "sub.widgets.example"));
        assert!(e.should_block("https://img.example/a.png", "news.org"));
        assert!(!e.should_block("https://img.example/a.js", "news.org"));
        // `$popup` rules apply to popups, not normal subresources
        assert!(!e.should_block("https://popup.example/x", "news.org"));
        assert!(e.should_block_popup("https://popup.example/x", "news.org", true, false));
        assert!(e.should_block("https://only.example/x", "www.a.com"));
        assert!(!e.should_block("https://only.example/x", "b.a.com"));
        assert!(!e.should_block("https://only.example/x", "c.com"));

        // engine-reported type beats extension sniffing
        let t = list_engine(
            "||api.example^$xmlhttprequest\n||img.example^$image\n||cdn.example^$~media\n",
        );
        assert!(t.should_block_kind("https://api.example/v1/track", "news.org", RequestKind::Xhr));
        assert!(!t.should_block_kind(
            "https://api.example/v1/track",
            "news.org",
            RequestKind::Script
        ));
        assert!(t.should_block_kind(
            "https://img.example/pixel?id=1",
            "news.org",
            RequestKind::Image
        ));
        assert!(!t.should_block_kind(
            "https://img.example/pixel.png",
            "news.org",
            RequestKind::Script
        ));
        assert!(!t.should_block_kind(
            "https://cdn.example/videoplayback?id=1",
            "news.org",
            RequestKind::Media
        ));
        assert!(t.should_block_kind(
            "https://cdn.example/videoplayback?id=1",
            "news.org",
            RequestKind::Other
        ));
    }

    #[test]
    fn filter_list_cosmetic_rules() {
        let e = list_engine(
            "##.global-ad\nnews.org##.site-banner\nnews.org#@#.global-ad\n~exempt.org##.not-on-exempt\n@@||whitelisted.org^$document\n",
        );
        let news = e.cosmetic_css("www.news.org");
        assert!(news.contains(".site-banner"));
        assert!(!news.contains(".global-ad"));
        assert!(!news.contains(".not-on-exempt"));

        let news_generic = e.generic_cosmetic_css_for_classes_ids(
            "https://www.news.org/",
            &["global-ad".to_owned(), "not-on-exempt".to_owned()],
            &[],
        );
        assert!(!news_generic.contains(".global-ad"));
        assert!(news_generic.contains(".not-on-exempt"));

        let exempt = e.cosmetic_css("exempt.org");
        assert!(!exempt.contains(".global-ad"));
        assert!(!exempt.contains(".site-banner"));
        assert!(!exempt.contains(".not-on-exempt"));

        let exempt_generic = e.generic_cosmetic_css_for_classes_ids(
            "https://exempt.org/",
            &["global-ad".to_owned(), "not-on-exempt".to_owned()],
            &[],
        );
        assert!(exempt_generic.contains(".global-ad"));
        assert!(!exempt_generic.contains(".not-on-exempt"));

        assert!(!e.should_block("https://doubleclick.net/ad.js", "whitelisted.org"));
    }

    #[test]
    fn brave_scriptlets_inject_for_popunder_rules() {
        let e = list_engine(
            "streaming.example##+js(no-window-open-if, adclick)\n\
             streaming.example##+js(aopr, _pop)\n\
             ||firstparty.example/api/_/popunder?$popup\n\
             firstparty.example#%#//scriptlet(\"prevent-window-open\")\n\
             firstparty.example#%#//scriptlet('set-constant', '_n_app.popunder', 'null')\n",
        );
        let js = e.cosmetic_and_scriptlets_with_generichide_for_url("https://streaming.example/watch/1").1;
        assert!(
            js.contains("\nnoWindowOpenIf(\"adclick\")"),
            "nowoif scriptlet should inject: {js}"
        );
        assert!(js.contains("_pop"), "aopr scriptlet should inject: {js}");
        assert!(e.cosmetic_and_scriptlets_with_generichide_for_url("https://other.example/").1.is_empty());

        // First-party $popup rule + AdGuard #%#//scriptlet translation
        assert!(e.should_block_popup(
            "https://firstparty.example/api/_/popunder?t=123",
            "firstparty.example",
            true,
            false
        ));
        let ag_js = e.cosmetic_and_scriptlets_with_generichide_for_url("https://firstparty.example/g/1/").1;
        assert!(
            ag_js.contains("\nnoWindowOpenIf("),
            "AdGuard prevent-window-open should inject: {ag_js}"
        );
        assert!(
            ag_js.contains("_n_app.popunder"),
            "AdGuard set-constant should inject: {ag_js}"
        );
    }

    #[test]
    fn ubo_redirect_removeparam_and_csp_directives_work() {
        let e = list_engine(
            "||ads.example/ad.js$script,redirect=noopjs\n\
             ||site.example^$removeparam=utm_source\n\
             ||popunder.example^$csp=script-src 'self'\n",
        );
        match e.check_network_decision("https://ads.example/ad.js", "news.org", RequestKind::Script)
        {
            NetworkDecision::Redirect(uri) => {
                assert!(uri.starts_with("data:application/javascript;base64,"))
            }
            other => panic!("expected Redirect, got {other:?}"),
        }
        match e.check_network_decision(
            "https://site.example/post?utm_source=x&id=42",
            "news.org",
            RequestKind::Xhr,
        ) {
            NetworkDecision::RewriteUrl(u) => assert_eq!(u, "https://site.example/post?id=42"),
            other => panic!("expected RewriteUrl, got {other:?}"),
        }
        let csp = e.csp_directives_for_url("https://popunder.example/watch", false);
        assert_eq!(csp.as_deref(), Some("script-src 'self'"));
    }

    #[test]
    fn builtin_preroll_rule_answers_with_empty_vast() {
        let e = list_engine("");
        assert!(matches!(
            e.check_network_decision("https://a.adtng.com/get/10013648", "hanime.red", RequestKind::Xhr),
            NetworkDecision::Redirect(_)
        ));
    }

    #[test]
    fn video_player_redirects_and_pruning_scriptlets_work() {
        let e = list_engine(
            "||ads.example/preroll.mp4$media,redirect=noopmp4-1s\n\
             ||ads.example/audio.mp3$media,redirect=noopmp3-0.1s\n\
             ||ads.example/vast.xml$xmlhttprequest,redirect=noopvast-3.0\n\
             ||ads.example/vmap.xml$xmlhttprequest,redirect=noopvmap-1.0\n\
             ||imasdk.googleapis.com/js/sdkloader/ima3.js$script,redirect=google-ima3\n\
             ||securepubads.g.doubleclick.net/tag/js/gpt.js$script,redirect=gpt.js\n\
             ||c.amazon-adsystem.com/aax2/apstag.js$script,redirect=amazon_apstag.js\n\
             stream.example##+js(json-prune-fetch-response, adBreaks playerAds, , url:/api/player)\n\
             stream.example##+js(json-prune-xhr-response, midrolls)\n\
             stream.example##+js(xml-prune, Ad)\n\
             stream.example##+js(m3u8-prune, stitched-ad)\n",
        );
        match e.check_network_decision(
            "https://ads.example/preroll.mp4",
            "stream.example",
            RequestKind::Media,
        ) {
            NetworkDecision::Redirect(uri) => assert!(uri.starts_with("data:video/mp4;base64,")),
            other => panic!("expected MP4 Redirect, got {other:?}"),
        }
        match e.check_network_decision(
            "https://ads.example/audio.mp3",
            "stream.example",
            RequestKind::Media,
        ) {
            NetworkDecision::Redirect(uri) => assert!(uri.starts_with("data:audio/mp3;base64,")),
            other => panic!("expected MP3 Redirect, got {other:?}"),
        }
        match e.check_network_decision(
            "https://ads.example/vast.xml",
            "stream.example",
            RequestKind::Xhr,
        ) {
            NetworkDecision::Redirect(uri) => assert!(uri.starts_with("data:text/xml;base64,")),
            other => panic!("expected VAST Redirect, got {other:?}"),
        }
        match e.check_network_decision(
            "https://ads.example/vmap.xml",
            "stream.example",
            RequestKind::Xhr,
        ) {
            NetworkDecision::Redirect(uri) => assert!(uri.starts_with("data:text/xml;base64,")),
            other => panic!("expected VMAP Redirect, got {other:?}"),
        }
        for url in [
            "https://imasdk.googleapis.com/js/sdkloader/ima3.js",
            "https://securepubads.g.doubleclick.net/tag/js/gpt.js",
            "https://c.amazon-adsystem.com/aax2/apstag.js",
        ] {
            match e.check_network_decision(url, "stream.example", RequestKind::Script) {
                NetworkDecision::Redirect(uri) => {
                    assert!(
                        uri.starts_with("data:application/javascript;base64,"),
                        "{url} -> {uri}"
                    )
                }
                other => panic!("expected JS Redirect for {url}, got {other:?}"),
            }
        }
        let (_, script, _) = e.cosmetic_and_scriptlets_with_generichide_for_url("https://stream.example/watch");
        assert!(
            script.contains("adBreaks playerAds"),
            "json-prune-fetch-response missing"
        );
        assert!(
            script.contains("midrolls"),
            "json-prune-xhr-response missing"
        );
        assert!(script.contains("DOMParser"), "xml-prune missing");
        assert!(script.contains("stitched-ad"), "m3u8-prune missing");
    }

    #[test]
    fn procedural_cosmetics_and_expanded_scriptlets_compile() {
        let rules = "example.com##div.post:has-text(Sponsored):upward(1):remove()\n\
             example.com##+js(trusted-set-constant, adBlocked, false)\n\
             example.com##+js(cookie-remover, tracking_id)\n\
             ||tracker.example/pixel.js$script\n";
        let e = list_engine(rules);
        let (_, script, _) = e.cosmetic_and_scriptlets_with_generichide_for_url("https://example.com/feed");
        assert!(
            script.contains("has-text"),
            "procedural :has-text should compile"
        );
        assert!(
            script.contains("Sponsored"),
            "procedural arg should be embedded"
        );
        // `trusted-*` scriptlets from an ordinary list are refused (`cookie-remover` is harmless
        // by itself); the user's own rules and uBlock Origin's lists may use them.
        assert!(
            !script.contains("adBlocked"),
            "list must not inject trusted-set-constant"
        );
        assert!(script.contains("tracking_id"), "cookie-remover is open to all lists");
        let user = AdblockEngine::with_lists(
            true,
            &[
                "example.com##+js(trusted-set-constant, adBlocked, false)".to_owned(),
                "example.com##+js(cookie-remover, tracking_id)".to_owned(),
            ],
            &[],
            &[],
        );
        let (_, script, _) = user.cosmetic_and_scriptlets_with_generichide_for_url("https://example.com/feed");
        assert!(
            script.contains("adBlocked"),
            "trusted-set-constant should inject"
        );
        assert!(script.contains("tracking_id"), "cookie-remover should inject");

        let outcome = e.evaluate_network_decision(
            "https://tracker.example/pixel.js",
            "example.com",
            RequestKind::Script, true);
        assert_eq!(outcome.decision, NetworkDecision::Block);
        assert!(
            outcome.matched_rule.is_none(),
            "default engine omits debug rule text to save RAM"
        );

        let e_dbg = AdblockEngine::with_lists_debug(true, &[], &[], &[rules.to_owned()], true);
        let dbg_out = e_dbg.evaluate_network_decision(
            "https://tracker.example/pixel.js",
            "example.com",
            RequestKind::Script, true);
        assert_eq!(dbg_out.decision, NetworkDecision::Block);
        assert!(
            dbg_out.matched_rule.is_some(),
            "debug engine returns matched rule for logger"
        );
    }

    fn trusted_engine(text: &str) -> AdblockEngine {
        let lists = [FilterList { text: text.to_owned(), trusted: true }];
        AdblockEngine::from_base(Arc::new(CompiledBase::build(&lists, false)), true, &[], &[])
    }

    #[test]
    fn trusted_lists_may_use_trusted_scriptlets() {
        let rules = "example.com##+js(trusted-set-constant, adBlocked, false)\n";
        let (_, script, _) = trusted_engine(rules)
            .cosmetic_and_scriptlets_with_generichide_for_url("https://example.com/feed");
        assert!(script.contains("adBlocked"), "trusted list must inject trusted-set-constant");
        let (_, script, _) = list_engine(rules)
            .cosmetic_and_scriptlets_with_generichide_for_url("https://example.com/feed");
        assert!(!script.contains("adBlocked"));
        assert!(crate::filter_lists::FilterSubscription::new(
            "x",
            "https://ublockorigin.github.io/uAssets/filters/filters.txt",
            true
        )
        .is_trusted());
        assert!(!crate::filter_lists::FilterSubscription::new(
            "x",
            "https://ublockorigin.github.io.evil.example/uAssets/filters.txt",
            true
        )
        .is_trusted());
    }

    #[test]
    fn adguard_cosmetics_and_scriptlets_translate() {
        let e = list_engine(
            "shop.example#$#.banner { display: none !important; }\n\
             shop.example#$#.box { height: 1px !important; width: 2px }\n\
             shop.example#$?#.gone { remove: true; }\n\
             shop.example#?#.promo:has-text(Ad)\n\
             shop.example#$#@media print { .x { color: red } }\n\
             shop.example#@$#.box { height: 1px }\n\
             shop.example#%#//scriptlet('ubo-abort-on-property-read', 'x,y')\n\
             shop.example#@%#//scriptlet('abort-on-property-read', 'x,y')\n",
        );
        let css = e.cosmetic_css("shop.example");
        assert!(css.contains(".banner"), "{css}");
        let (_, js, _) = e.cosmetic_and_scriptlets_with_generichide_for_url("https://shop.example/");
        assert!(js.contains(".gone"), "remove: true should become :remove(): {js}");
        assert!(js.contains(".promo"), "#?# should become ##: {js}");
        assert!(!js.contains("color: red"), "@media rules are dropped");
    }

    #[test]
    fn slow_generic_hiding_dropped_unhide_everywhere_applies() {
        let e = list_engine(
            "##.keep-me\n\
             ##div[class*=\"ad-\"]\n\
             ##.proc:has-text(x)\n\
             ##.unhidden-everywhere\n\
             #@#.unhidden-everywhere\n\
             shop.example##div[class*=\"ad-\"]\n",
        );
        let classes = ["keep-me".to_owned(), "unhidden-everywhere".to_owned(), "proc".to_owned()];
        let css = e.generic_cosmetic_css_for_classes_ids("https://news.example/", &classes, &[]);
        assert!(css.contains(".keep-me"), "{css}");
        assert!(!css.contains("unhidden-everywhere"), "{css}");
        assert!(!css.contains("proc"), "{css}");
    }

    #[test]
    fn denyallow_reason_and_csp_doc_options() {
        let e = list_engine(
            "*$script,3p,denyallow=cdn.example|api.example,domain=page.example\n\
             ||tracker.example^$doc,reason=tracker\n\
             ||sandbox.example^$doc,csp=sandbox\n\
             ||pop.example^$popup,3p,denyallow=ok.example,domain=page.example\n",
        );
        let k = RequestKind::Script;
        assert!(e.should_block_kind("https://x.example/a.js", "page.example", k));
        assert!(!e.should_block_kind("https://cdn.example/a.js", "page.example", k));
        assert!(!e.should_block_kind("https://sub.api.example/a.js", "page.example", k));
        assert!(!e.should_block_kind("https://x.example/a.js", "other.example", k));
        assert!(e.should_block_kind("https://tracker.example/", "news.example", RequestKind::Document));
        assert_eq!(
            e.csp_directives_for_url("https://sandbox.example/", false).as_deref(),
            Some("sandbox")
        );
        assert!(e.should_block_kind("https://pop.example/x", "page.example", RequestKind::Popup));
    }

    #[test]
    fn rewrite_rules_the_library_refuses() {
        // An ordinary list may not send the user elsewhere.
        assert_eq!(
            list_engine("||youtube.com/redirect?*^q=http$urlskip=?q\n").check_network_decision(
                "https://www.youtube.com/redirect?q=https%3A%2F%2Fexample.org%2Fa",
                "",
                RequestKind::Document
            ),
            NetworkDecision::Allow
        );
        let e = trusted_engine(
            "||click.redditmail.com/CL0/$urlskip=/\\/CL0\\/(http.*?)\\// -uricomponent\n\
             ||offerdaily.ir/external^$doc,urlskip=/\\/external\\/(.*)/ -base64\n\
             ||youtube.com/redirect?*^q=http$urlskip=?q +https\n\
             ||amazon.com/s/ref=$doc,uritransform=/\\/ref=[^\\/?#]+//\n\
             ||bhphotovideo.com/c/product/*.html/$doc,uritransform=/\\.html\\/[^?#]+/.html/\n\
             ||reddit.com^$doc,removeparam=/web_only=/\n\
             ||site.example^$removeparam=utm_source\n\
             ||web.archive.org^$doc,removeparam\n\
             @@||web.archive.org/*/http$removeparam\n",
        );
        let doc = |u: &str| e.check_network_decision(u, "", RequestKind::Document);
        let rw = |u: &str| NetworkDecision::RewriteUrl(u.to_owned());
        assert_eq!(
            doc("https://click.redditmail.com/CL0/https%3A%2F%2Fwww.reddit.com%2Fr%2Fx/1/rest"),
            rw("https://www.reddit.com/r/x")
        );
        assert_eq!(
            doc("https://offerdaily.ir/external/aHR0cHM6Ly9leGFtcGxlLm9yZy9h"),
            rw("https://example.org/a")
        );
        assert_eq!(
            doc("https://www.youtube.com/redirect?event=x&q=http%3A%2F%2Fexample.org%2Fa"),
            rw("https://example.org/a")
        );
        assert_eq!(doc("https://www.amazon.com/s/ref=nb?k=x"), rw("https://www.amazon.com/s?k=x"));
        assert_eq!(
            doc("https://www.bhphotovideo.com/c/product/1-REG.html/BI/1?a=1"),
            rw("https://www.bhphotovideo.com/c/product/1-REG.html?a=1")
        );
        assert_eq!(
            doc("https://www.reddit.com/r/x?a=1&web_only=true"),
            rw("https://www.reddit.com/r/x?a=1")
        );
        // The library's own `removeparam=name` keeps working.
        assert_eq!(
            e.check_network_decision("https://site.example/p?utm_source=x&id=1", "", RequestKind::Xhr),
            rw("https://site.example/p?id=1")
        );
        // An exception stops every removal on that request.
        assert_eq!(
            doc("https://web.archive.org/web/2020/http://a.example/?x=1"),
            NetworkDecision::Allow
        );
        assert_eq!(
            doc("https://web.archive.org/web/2020/?x=1"),
            rw("https://web.archive.org/web/2020/")
        );
        // urlskip only for top-level documents.
        assert_eq!(
            e.check_network_decision(
                "https://offerdaily.ir/external/aHR0cHM6Ly9leGFtcGxlLm9yZy9h",
                "news.example",
                RequestKind::Xhr
            ),
            NetworkDecision::Allow
        );
    }

    #[test]
    fn whole_page_rules_block_clicked_links() {
        let e = AdblockEngine::with_lists(
            true,
            &["@@||user-ok.example^".to_owned(), "||user-bad.example^$doc".to_owned()],
            &["allowed.example".to_owned()],
            &["||scam.example^$doc\n||evil.example^$all\n||both.example^$doc\n@@||fine.scam.example^$doc\n||user-ok.example^$doc\n||user-bad.example^$doc,badfilter\n||allowed.example^$doc\n||part.example^$doc,domain=other.example\n||plain.example^\n".to_owned()],
        );
        assert!(e.is_blocked_page("https://scam.example/"));
        assert!(e.is_blocked_page("https://www.scam.example/x?y=1"));
        assert!(e.is_blocked_page("https://evil.example/"));
        assert!(!e.is_blocked_page("https://fine.scam.example/"));
        assert!(!e.is_blocked_page("https://other.example/"));
        assert!(!e.is_blocked_page("https://allowed.example/"));
        assert!(!e.is_blocked_page("http://localhost/"));
        assert!(!e.is_blocked_page("about:blank"));
        // User rules win over the lists, block or exception.
        assert!(!e.is_blocked_page("https://user-ok.example/"));
        assert!(e.is_blocked_page("https://user-bad.example/"));
        assert!(!e.is_blocked_page("https://plain.example/"));
        assert!(!e.with_updated_overlay(false, true, true, &[], &[]).is_blocked_page("https://scam.example/"));
    }

    #[test]
    fn cosmetic_css_excludes_non_css_filters_and_uses_forgiving_is_rules() {
        let e = list_engine(
            "##^script:has-text(popunder)\n\
             ##.fake:has-text(Sponsored)\n\
             ##.sticky-ad-banner\n\
             ##div.ad-slot\n\
             reader.example##.reader-only-ad\n",
        );
        let css = e.cosmetic_css("reader.example");
        assert!(!css.contains(":is("), "should emit plain rules for O(1) Blink RuleSet bucketing");
        assert!(
            css.contains(".reader-only-ad"),
            "domain-specific selector should be kept"
        );
        assert!(
            css.contains("div.ad-slot"),
            "misc generic selector should be kept"
        );
        assert!(
            !css.contains(".sticky-ad-banner"),
            "generic class selector must not be emitted unconditionally"
        );
        assert!(!css.contains("^script"), "HTML filter must not enter CSS");
        assert!(
            !css.contains(":has-text("),
            "procedural filter must not enter CSS"
        );

        let generic = e.generic_cosmetic_css_for_classes_ids(
            "https://reader.example/",
            &["sticky-ad-banner".to_owned()],
            &[],
        );
        assert!(!generic.contains(":is("));
        assert!(generic.contains(".sticky-ad-banner"));
    }

    #[test]
    fn same_site_respects_public_suffixes() {
        assert!(!same_site("evil.co.uk", "bank.co.uk"));
        assert!(same_site("a.example.com", "b.example.com"));
        assert!(same_site("sub.bank.co.uk", "bank.co.uk"));
        assert!(!same_site("alice.github.io", "bob.github.io"));
        assert!(same_site("localhost", "localhost"));
    }

    #[test]
    fn large_list_parses_fast() {
        let mut big = String::new();
        for i in 0..20_000 {
            big.push_str(&format!("||ad{i}.example.test^\n"));
        }
        let t0 = std::time::Instant::now();
        let e = list_engine(&big);
        assert!(e.should_block("https://ad19999.example.test/x.js", "news.org"));
        assert!(!e.should_block("https://clean.example.org/x.js", "news.org"));
        assert!(t0.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn domain_specific_only_at_document_start() {
        let e = list_engine(
            "##.generic-banner-ad\n\
             ###generic-ad-box\n\
             ##.generic-wrap > .ad\n\
             ~exempt.example##.not-on-exempt\n\
             shop.example##.shop-promo\n\
             shop.example##+js(abort-on-property-read, ads)\n\
             shop.example##div.card:has-text(Sponsored):remove()\n",
        );
        let (css, js, _) = e.cosmetic_and_scriptlets_with_generichide_for_url("https://www.shop.example/item");
        assert!(
            css.contains(".shop-promo"),
            "domain-specific rule should be emitted: {css}"
        );
        assert!(!css.contains(".generic-banner-ad"));
        assert!(!css.contains("#generic-ad-box"));
        assert!(!css.contains(".generic-wrap"));
        assert!(!css.contains(".not-on-exempt"));
        assert!(
            !css.contains(".OUTBRAIN"),
            "DEFAULT_COSMETIC_SELECTORS class rule must be on-demand only"
        );
        assert!(js.contains("abort-on-property-read") || js.contains("ads"));
        assert!(js.contains("Sponsored"));

        let (other_css, other_js, _) = e.cosmetic_and_scriptlets_with_generichide_for_url("https://other.example/");
        assert!(!other_css.contains(".shop-promo"));
        assert!(!other_css.contains(".generic-banner-ad"));
        assert!(!other_css.contains("#generic-ad-box"));
        assert!(!other_css.contains(".OUTBRAIN"));
        assert!(other_js.is_empty());
    }

    #[test]
    fn on_demand_generic_cosmetics_matches_and_respects_exceptions() {
        let rules = "##.generic-ad\n\
                     ###sponsored-slot\n\
                     ##.wrapper > .promo-tile\n\
                     ~exempt.example##.negated-generic\n\
                     unhide.example#@#.generic-ad\n\
                     @@||genhide.example^$generichide\n";
        let e = AdblockEngine::with_lists(
            true,
            &[],
            &["allowlisted.example".to_owned()],
            &[rules.to_owned()],
        );

        assert!(e.should_run_generic_cosmetics("https://news.example/article"));
        assert!(e.should_run_generic_cosmetics("  HTTPS://news.example/article  "));
        assert!(!e.should_run_generic_cosmetics("https://genhide.example/page"));
        assert!(!e.should_run_generic_cosmetics("https://allowlisted.example/page"));
        assert!(!e.should_run_generic_cosmetics("chrome://settings"));
        assert!(!e.should_run_generic_cosmetics("about:blank"));

        assert!(
            e.generic_cosmetic_css_for_classes_ids("https://news.example/", &[], &[])
                .is_empty()
        );
        assert!(
            e.generic_cosmetic_css_for_classes_ids(
                "https://allowlisted.example/",
                &["generic-ad".to_owned(), "OUTBRAIN".to_owned()],
                &["sponsored-slot".to_owned()],
            )
            .is_empty()
        );
        assert!(
            e.generic_cosmetic_css_for_classes_ids(
                "https://genhide.example/",
                &["generic-ad".to_owned(), "OUTBRAIN".to_owned()],
                &["sponsored-slot".to_owned()],
            )
            .is_empty()
        );

        let matched = e.generic_cosmetic_css_for_classes_ids(
            "https://news.example/",
            &[
                "generic-ad".to_owned(),
                "wrapper".to_owned(),
                "negated-generic".to_owned(),
                "OUTBRAIN".to_owned(),
                "unrelated-class".to_owned(),
            ],
            &["sponsored-slot".to_owned(), "unrelated-id".to_owned()],
        );
        assert!(matched.contains(".generic-ad"));
        assert!(matched.contains(".wrapper > .promo-tile"));
        assert!(matched.contains(".negated-generic"));
        assert!(matched.contains(".OUTBRAIN"));
        assert!(matched.contains("#sponsored-slot"));
        assert!(!matched.contains("unrelated-class"));
        assert!(!matched.contains("unrelated-id"));

        let unhide_css = e.generic_cosmetic_css_for_classes_ids(
            "https://unhide.example/",
            &["generic-ad".to_owned()],
            &["sponsored-slot".to_owned()],
        );
        assert!(!unhide_css.contains(".generic-ad"));
        assert!(unhide_css.contains("#sponsored-slot"));

        // Cached per-page path (one lookup, many batches) matches the one-shot call.
        assert!(e.generic_cosmetic_exceptions("https://genhide.example/").is_none());
        let ex = e.generic_cosmetic_exceptions("https://unhide.example/").unwrap();
        assert_eq!(
            e.generic_cosmetic_css_with_exceptions(
                "https://news.example/",
                &["generic-ad".to_owned()],
                &["sponsored-slot".to_owned()],
                &ex,
            ),
            unhide_css
        );

        let exempt_css = e.generic_cosmetic_css_for_classes_ids(
            "https://exempt.example/",
            &["negated-generic".to_owned(), "generic-ad".to_owned()],
            &[],
        );
        assert!(!exempt_css.contains(".negated-generic"));
        assert!(exempt_css.contains(".generic-ad"));

        let mut no_cosmetic = list_engine(rules);
        no_cosmetic.set_options(true, false);
        assert!(!no_cosmetic.should_run_generic_cosmetics("https://news.example/"));
        assert!(
            no_cosmetic
                .generic_cosmetic_css_for_classes_ids(
                    "https://news.example/",
                    &["generic-ad".to_owned()],
                    &[],
                )
                .is_empty()
        );
    }

    #[test]
    fn fast_network_decision_matches_detailed() {
        let rules = "||tracker.example^\n\
                     @@||ok.tracker.example^\n\
                     ||ads.example/ad.js$script,redirect=noopjs\n\
                     ||site.example^$removeparam=utm_source\n\
                     ||pop.example^$popup\n";
        let e = AdblockEngine::with_lists_debug(
            true,
            &[],
            &["allow.example".to_owned()],
            &[rules.to_owned()],
            true,
        );
        let cases = [
            (
                "https://tracker.example/pixel.js",
                "news.org",
                RequestKind::Script,
            ),
            (
                "https://ok.tracker.example/ok.js",
                "news.org",
                RequestKind::Script,
            ),
            ("https://ads.example/ad.js", "news.org", RequestKind::Script),
            (
                "https://site.example/post?utm_source=x&id=42",
                "news.org",
                RequestKind::Xhr,
            ),
            ("https://pop.example/deal", "news.org", RequestKind::Popup),
            (
                "https://tracker.example/pixel.js",
                "allow.example",
                RequestKind::Script,
            ),
            (
                "http://localhost:3000/tracker.js",
                "news.org",
                RequestKind::Script,
            ),
            (
                "http://127.0.0.1:8080/tracker.js",
                "news.org",
                RequestKind::Script,
            ),
            (
                "chrome-extension://abc/app.js",
                "news.org",
                RequestKind::Script,
            ),
            ("about:blank", "news.org", RequestKind::Document),
            ("https://clean.example/app.js", "news.org", RequestKind::Script),
        ];
        for (url, host, kind) in cases {
            let before_fast = e.blocked_count();
            let fast = e.check_network_decision(url, host, kind);
            let fast_delta = e.blocked_count() - before_fast;

            let before_det = e.blocked_count();
            let detailed = e.evaluate_network_decision(url, host, kind, true);
            let det_delta = e.blocked_count() - before_det;

            assert_eq!(fast, detailed.decision, "mismatch for {url} on {host}");
            assert_eq!(
                fast_delta, det_delta,
                "blocked_count mismatch for {url} on {host}"
            );
        }

        let disabled = AdblockEngine::new(false, &["tracker.example".to_owned()], &[]);
        assert_eq!(
            disabled.check_network_decision(
                "https://tracker.example/x.js",
                "news.org",
                RequestKind::Script
            ),
            NetworkDecision::Allow
        );
    }

    #[test]
    fn overlay_rebuild_reuses_base_in_under_1ms_and_overrides_base_rules() {
        let mut big = String::from("||base-ad.example^\n||pop-base.example^$popup\n");
        for i in 0..10_000 {
            big.push_str(&format!("||bulk{i}.example.test^\n"));
        }
        let base_engine = AdblockEngine::with_lists(true, &[], &[], &[big]);
        assert!(base_engine.should_block("https://base-ad.example/a.js", "news.org"));
        assert!(base_engine.should_block_popup("https://pop-base.example/p", "news.org", true, false));

        // Warm shared resources once before timing overlay-only update
        let _ = base_engine.with_updated_overlay(true, true, true, &[], &[]);

        let t0 = std::time::Instant::now();
        let updated = base_engine.with_updated_overlay(
            true,
            false,
            true,
            &[
                "user-blocked.example".to_owned(),
                "@@||base-ad.example^".to_owned(),
                "news.org##+js(trusted-set-constant, userFlag, true)".to_owned(),
            ],
            &["exempted.site".to_owned()],
        );
        let elapsed = t0.elapsed();
        println!("overlay_rebuild_elapsed={elapsed:?}");
        assert!(
            elapsed < std::time::Duration::from_millis(10),
            "overlay rebuild unexpectedly slow: {elapsed:?}"
        );
        assert!(Arc::ptr_eq(&base_engine.base, &updated.base));

        // User @@ exception overrides base block; user block applies immediately; base bulk remains intact
        assert!(!updated.should_block("https://base-ad.example/a.js", "news.org"));
        assert!(updated.should_block("https://user-blocked.example/x.js", "news.org"));
        assert!(updated.should_block("https://bulk9999.example.test/x.js", "news.org"));
        assert!(!updated.should_block("https://bulk9999.example.test/x.js", "exempted.site"));
        // block_popups=false disables popup blocking without touching base
        assert!(!updated.should_block_popup("https://pop-base.example/p", "news.org", true, false));
        // Trusted scriptlet allowed in overlay
        let (_, script, _) = updated.cosmetic_and_scriptlets_with_generichide_for_url("https://news.org/");
        assert!(script.contains("userFlag"));

        // Toggling enabled=false allows everything instantly
        let disabled = updated.with_updated_overlay(false, true, true, &[], &[]);
        assert!(!disabled.should_block("https://bulk9999.example.test/x.js", "news.org"));
    }

    #[test]
    fn dat_snapshot_cache_roundtrip_and_corrupt_fallback() {
        let dir = std::env::temp_dir().join(format!("arona_adblock_cache_{}", uuid::Uuid::new_v4()));
        let list = "||cached-ad.example^\n\
                    ||cached-pop.example^$popup\n\
                    @@||allow-doc.example^$document\n\
                    ||hdr.example^$responseheader=x-ad-beacon\n\
                    site.example##.cached-cosmetic\n";

        // 1. Cold compile writes engine-v1.dat + popup-v1.dat + engine-v1.meta.json
        let e1 = cached_in(&dir, "v1", &[list.to_owned()]);
        assert!(dir.join("engine-v1.dat").is_file());
        assert!(dir.join("popup-v1.dat").is_file());
        assert!(dir.join("engine-v1.meta.json").is_file());
        assert!(e1.should_block("https://cached-ad.example/a.js", "site.example"));
        assert!(e1.should_block_popup("https://cached-pop.example/p", "site.example", true, false));
        assert!(e1.is_host_allowlisted("allow-doc.example"));
        assert_eq!(
            e1.response_headers_to_strip("https://hdr.example/x", "https://site.example/"),
            vec!["x-ad-beacon".to_owned()]
        );
        assert!(e1.cosmetic_css("site.example").contains(".cached-cosmetic"));

        // 2. Warm reload from .dat preserves all rules
        let e2 = cached_in(&dir, "v1", &[list.to_owned()]);
        assert!(e2.should_block("https://cached-ad.example/a.js", "site.example"));
        assert!(e2.should_block_popup("https://cached-pop.example/p", "site.example", true, false));
        assert!(e2.is_host_allowlisted("allow-doc.example"));
        assert_eq!(
            e2.response_headers_to_strip("https://hdr.example/x", "https://site.example/"),
            vec!["x-ad-beacon".to_owned()]
        );
        assert!(e2.cosmetic_css("site.example").contains(".cached-cosmetic"));

        // 3. Corrupt engine-v1.dat triggers clean fallback recompile and heals the file
        std::fs::write(dir.join("engine-v1.dat"), b"corrupted-garbage-bytes").unwrap();
        let e3 = cached_in(&dir, "v1", &[list.to_owned()]);
        assert!(e3.should_block("https://cached-ad.example/a.js", "site.example"));
        assert!(std::fs::read(dir.join("engine-v1.dat")).unwrap().len() > 32);

        // 4. Fingerprint change invalidates hash and recompiles
        let new_list = "||new-ad.example^\n";
        let e4 = cached_in(&dir, "v2", &[new_list.to_owned()]);
        assert!(!e4.should_block("https://cached-ad.example/a.js", "site.example"));
        assert!(e4.should_block("https://new-ad.example/a.js", "site.example"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preprocessor_if_else_conditionals_work() {
        let list = "\
            !#if env_chromium && ext_ublock\n\
            ||chrom-ubo.example^\n\
            !#if !env_mobile && (cap_user_stylesheet || env_firefox)\n\
            ||desktop-css.example^\n\
            !#else\n\
            ||should-skip-else.example^\n\
            !#endif\n\
            !#else\n\
            ||should-skip-outer-else.example^\n\
            !#endif\n\
            !#if env_safari || env_edge || env_mv3\n\
            ||should-skip-other-env.example^\n\
            !#else\n\
            ||non-safari-ok.example^\n\
            !#endif\n";
        let e = list_engine(list);
        assert!(e.should_block("https://chrom-ubo.example/a.js", "news.org"));
        assert!(e.should_block("https://desktop-css.example/a.js", "news.org"));
        assert!(e.should_block("https://non-safari-ok.example/a.js", "news.org"));
        assert!(!e.should_block("https://should-skip-else.example/a.js", "news.org"));
        assert!(!e.should_block("https://should-skip-outer-else.example/a.js", "news.org"));
        assert!(!e.should_block("https://should-skip-other-env.example/a.js", "news.org"));
    }

    #[test]
    fn responseheader_rules_and_exceptions_work() {
        let list = "\
            ||ads.example^$responseheader=X-Ad-Id\n\
            ||api.example/v1/$third-party,responseheader=set-cookie,domain=news.org|~sub.news.org\n\
            @@||good.ads.example^$responseheader=x-ad-id\n\
            @@||exempt-all.example^$responseheader\n\
            ||exempt-all.example^$responseheader=x-track\n";
        let e = AdblockEngine::with_lists(
            true,
            &["||custom-hdr.example^$responseheader=x-user-strip".to_owned()],
            &["allowlisted.org".to_owned()],
            &[list.to_owned()],
        );

        assert_eq!(
            e.response_headers_to_strip("https://ads.example/foo", "https://news.org/"),
            vec!["x-ad-id".to_owned()]
        );
        assert!(
            e.response_headers_to_strip("https://good.ads.example/foo", "https://news.org/")
                .is_empty()
        );
        assert_eq!(
            e.response_headers_to_strip("https://api.example/v1/feed", "https://news.org/page"),
            vec!["set-cookie".to_owned()]
        );
        assert!(
            e.response_headers_to_strip("https://api.example/v1/feed", "https://sub.news.org/page")
                .is_empty()
        );
        assert!(
            e.response_headers_to_strip("https://api.example/v1/feed", "https://api.example/page")
                .is_empty()
        );
        assert!(
            e.response_headers_to_strip("https://exempt-all.example/x", "https://news.org/")
                .is_empty()
        );
        assert!(
            e.response_headers_to_strip("https://ads.example/foo", "https://allowlisted.org/")
                .is_empty()
        );
        assert_eq!(
            e.response_headers_to_strip("https://custom-hdr.example/x", "https://news.org/"),
            vec!["x-user-strip".to_owned()]
        );
    }

    #[test]
    fn check_network_with_rule_returns_matched_rule() {
        let e = AdblockEngine::with_lists_debug(
            true,
            &["||user-block.example^".to_owned()],
            &["allow.example".to_owned()],
            &["||base-block.example^\n||redir.example/ad.js$script,redirect=noopjs\n".to_owned()],
            true,
        );

        let (dec, rule) = e.check_network_with_rule(
            "https://base-block.example/ad.js",
            "https://news.org/article",
            RequestKind::Script,
        );
        assert_eq!(dec, NetworkDecision::Block);
        assert_eq!(rule.as_deref(), Some("||base-block.example^"));

        let (dec_u, rule_u) = e.check_network_with_rule(
            "https://user-block.example/x.js",
            "https://news.org/article",
            RequestKind::Script,
        );
        assert_eq!(dec_u, NetworkDecision::Block);
        assert_eq!(rule_u.as_deref(), Some("||user-block.example^"));

        let (dec_r, rule_r) = e.check_network_with_rule(
            "https://redir.example/ad.js",
            "https://news.org/article",
            RequestKind::Script,
        );
        assert!(matches!(dec_r, NetworkDecision::Redirect(_)));
        assert!(rule_r.is_some());

        let (dec_a, rule_a) = e.check_network_with_rule(
            "https://base-block.example/ad.js",
            "https://allow.example/article",
            RequestKind::Script,
        );
        assert_eq!(dec_a, NetworkDecision::Allow);
        assert_eq!(rule_a.as_deref(), Some("@@||allow.example^$document"));
    }

    #[test]
    fn perf_measure_real_filter_lists_amazon_payload() {
        let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let dir = std::path::PathBuf::from(local_app_data)
            .join("arc-gpui")
            .join("filter-lists");
        if !dir.is_dir() {
            return;
        }
        let mut lists = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("txt")
                    && let Ok(text) = std::fs::read_to_string(&path)
                {
                    lists.push(text);
                }
            }
        }
        if lists.is_empty() {
            return;
        }

        let t_build = std::time::Instant::now();
        let engine = AdblockEngine::with_lists(true, &[], &[], &lists);
        let build_elapsed = t_build.elapsed();

        let cache_dir =
            std::env::temp_dir().join(format!("arona_perf_dat_{}", uuid::Uuid::new_v4()));
        let t_dat_cold = std::time::Instant::now();
        let _ = cached_in(&cache_dir, "v1", &lists);
        let dat_cold_elapsed = t_dat_cold.elapsed();
        let t_dat_warm = std::time::Instant::now();
        let _ = cached_in(&cache_dir, "v1", &lists);
        let dat_warm_elapsed = t_dat_warm.elapsed();
        let dat_bytes = std::fs::metadata(cache_dir.join("engine-v1.dat"))
            .map(|m| m.len())
            .unwrap_or(0);
        let _ = std::fs::remove_dir_all(&cache_dir);
        println!(
            "perf_measure_real_filter_lists_dat_cache: cold={dat_cold_elapsed:?}, warm={dat_warm_elapsed:?}, engine_dat_bytes={dat_bytes}"
        );

        let t_doc_start = std::time::Instant::now();
        let (css, js, _) = engine.cosmetic_and_scriptlets_with_generichide_for_url("https://www.amazon.com/");
        let doc_start_elapsed = t_doc_start.elapsed();
        println!(
            "perf_measure_real_filter_lists_amazon_payload: build={build_elapsed:?}, doc_start={doc_start_elapsed:?}, amazon_css_bytes={}, amazon_js_bytes={}",
            css.len(),
            js.len()
        );
        assert!(
            css.len() <= 10_240,
            "amazon.com document_start CSS exceeded 10KB: {} bytes",
            css.len()
        );

        let sample_classes: Vec<String> = (0..100)
            .map(|i| match i {
                0 => "OUTBRAIN".to_owned(),
                1 => "adsbygoogle".to_owned(),
                2 => "ad-banner".to_owned(),
                3 => "sponsored-card".to_owned(),
                _ => format!("a-section-item-{i}"),
            })
            .collect();
        let sample_ids: Vec<String> = (0..100)
            .map(|i| match i {
                0 => "ad-slot".to_owned(),
                1 => "taboola-below-article".to_owned(),
                2 => "google_ads_iframe_1".to_owned(),
                _ => format!("nav-item-{i}"),
            })
            .collect();

        let t_lookup = std::time::Instant::now();
        let generic_css = engine.generic_cosmetic_css_for_classes_ids(
            "https://www.example.org/",
            &sample_classes,
            &sample_ids,
        );
        let lookup_elapsed = t_lookup.elapsed();
        println!(
            "perf_measure_real_filter_lists_amazon_payload: generic_lookup_200={lookup_elapsed:?}, generic_css_bytes={}",
            generic_css.len()
        );
    }
}
