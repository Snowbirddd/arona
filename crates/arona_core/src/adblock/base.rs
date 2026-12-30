//! Base filter-list compilation layer (`CompiledBase`) with binary `.dat` snapshot caching.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use adblock::Engine as BraveEngine;
use adblock::lists::{FilterSet, ParseOptions};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::FilterList;
use super::preprocess::{Preprocessed, ResponseHeaderRule, preprocess_filter_lines};
use super::resources::{TRUSTED_PERMISSION, attach_builtin_resources};
use super::rewrite::UrlRewriter;
use crate::store::atomic_write_bytes;

const BASE_CACHE_SCHEMA_VERSION: u32 = 2;

/// Default curated ad/tracker/popunder domain list (fed into Brave's `FilterSet` as `||domain^`).
const DEFAULT_BLOCK_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "google-analytics.com",
    "googletagmanager.com",
    "googletagservices.com",
    "adservice.google.com",
    "pagead2.googlesyndication.com",
    "ads.youtube.com",
    "taboola.com",
    "outbrain.com",
    "amazon-adsystem.com",
    "adnxs.com",
    "criteo.com",
    "criteo.net",
    "adroll.com",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "casalemedia.com",
    "adsrvr.org",
    "scorecardresearch.com",
    "quantserve.com",
    "hotjar.com",
    "clarity.ms",
    "mixpanel.com",
    "segment.io",
    "segment.com",
    "amplitude.com",
    "connect.facebook.net",
    "pixel.facebook.com",
    "ads-twitter.com",
    "analytics.twitter.com",
    "analytics.tiktok.com",
    "ads.linkedin.com",
    "snap.licdn.com",
    "bat.bing.com",
    "zedo.com",
    "serving-sys.com",
    "mediavine.com",
    "adthrive.com",
    "buysellads.com",
    "revcontent.com",
    "mgid.com",
    "zemanta.com",
    "branch.io",
    "appsflyer.com",
    "adjust.com",
    "chartbeat.com",
    "newrelic.com",
    "nr-data.net",
    "fullstory.com",
    "logrocket.com",
    "smartadserver.com",
    "bidswitch.net",
    "sharethrough.com",
    "triplelift.com",
    "33across.com",
    "indexww.com",
    "moatads.com",
    "omtrdc.net",
    "demdex.net",
    "krxd.net",
    "bluekai.com",
    "rlcdn.com",
    "liveramp.com",
    "popads.net",
    "popcash.net",
    "propellerads.com",
    "adsterra.com",
    "highperformanceformat.com",
    "effectivegatecpm.com",
    "profitablegatecpm.com",
    "topcreativeformat.com",
    "monetag.com",
    "exoclick.com",
    "exosrv.com",
    "realsrv.com",
    "tsyndicate.com",
    "juicyads.com",
    "trafficjunky.net",
    "trafficstars.com",
    "hilltopads.net",
    "hilltopads.com",
    "clickadu.com",
    "clickadu.net",
    "clickadu.org",
    "clickadu.biz",
    "clickadu.info",
    "adcash.com",
    "adcash.net",
    "admaven.com",
    "admaven.net",
    "galaksion.com",
    "galaksion.net",
    "propellerclick.com",
    "propeller-tracking.com",
    "onclasrv.com",
    "onclickmax.com",
    "onclickclear.com",
    "onclickperformance.com",
    "acscdn.net",
    "richpush.co",
    "evadav.com",
    "pushground.com",
    "bidvertiser.com",
    "clickaine.com",
    "adspyglass.com",
    "acscdn.com",
    "onclkds.com",
    "onclickalgo.com",
    "alwingulla.com",
    "pubfuture-ad.com",
    "adskeeper.com",
    "adskeeper.co.uk",
    "pushame.com",
    "pushub.net",
    "propush.me",
    "a-ads.com",
    "coinzilla.com",
    "bitmedia.io",
    "zeroredirect1.com",
];

/// Blocked on other sites only (`$third-party`): most belong to services people also visit
/// directly, and e.g. instagram.com needs `i.instagram.com` itself.
const DEFAULT_BLOCK_THIRD_PARTY: &[&str] = &[
    "servicer.mgid.com",
    "inmobi.com",
    "ironsource.mobi",
    "s.youtube.com",
    "tagmanager.google.com",
    "quantcast.com",
    "eu.posthog.com",
    "rudderstack.com",
    "graph.facebook.com",
    "graph.instagram.com",
    "i.instagram.com",
    "widgets.pinterest.com",
    "xp.apple.com",
    "ngfts.lge.com",
    "settings-win.data.microsoft.com",
    "redirect.viglink.com",
    "cdn.dynamicyield.com",
    "st.dynamicyield.com",
    "clientstream.launchdarkly.com",
    "click.mailchimp.com",
    "widget.intercom.io",
    "static.klaviyo.com",
    "dai.google.com",
    "bea4.v.fwmrm.net",
    "2975c.v.fwmrm.net",
    // uBO cancels a plain `||ads.tiktok.com^` with `$badfilter`; this form is not affected.
    "ads.tiktok.com",
];

/// Built-in rules that need more than a domain.
const DEFAULT_EXTRA_RULES: &[&str] = &[
    // Video pre-rolls: an empty VAST reply lets the player go straight to the video.
    "||adtng.com/get/$xmlhttprequest,redirect=noopvast-2.0",
    // `important`: uBO allows this host's video requests.
    "||vid.connatix.com^$third-party,important",
];

/// Default conservative cosmetic selectors that hide common ad containers cleanly.
pub(crate) const DEFAULT_COSMETIC_SELECTORS: &[&str] = &[
    "ins.adsbygoogle",
    "[data-ad-slot]",
    "[data-google-query-id]",
    "iframe[src*='doubleclick.net']",
    "iframe[src*='googlesyndication.com']",
    ".OUTBRAIN",
    "[id^='taboola-']",
    "object[type='application/x-shockwave-flash']",
    "embed[type='application/x-shockwave-flash']",
    "object[data*='.swf']",
    "embed[src*='.swf']",
];

/// Compiled immutable base engine built exclusively from built-in defaults + subscribed filter lists.
/// Shared across cheap overlay rebuilds via `Arc<CompiledBase>`.
pub(crate) struct CompiledBase {
    pub(crate) engine: BraveEngine,
    /// Companion Brave engine for `$popup` rules (since `adblock-rust` 0.13 skips the `popup` option).
    pub(crate) popup_engine: BraveEngine,
    pub(crate) allowlisted_hosts: HashSet<String>,
    pub(crate) response_header_rules: Vec<ResponseHeaderRule>,
    /// Address rewriting the library refuses (`urlskip`, `uritransform`, regex `removeparam`, ...).
    pub(crate) rewriter: UrlRewriter,
    /// Rules of `page_engine`, kept for the snapshot cache.
    page_rules: Vec<String>,
    /// Companion engine for whole-page rules (`$doc` / `$all`), see `AdblockEngine::is_blocked_page`.
    pub(crate) page_engine: BraveEngine,
    /// Contains the built-in ad domains and selectors (`false` for the trackers-only engine).
    pub(crate) builtin: bool,
}

#[derive(Serialize, Deserialize)]
struct BaseCacheMeta {
    schema_version: u32,
    lists_hash: String,
    engine_len: usize,
    popup_len: usize,
    allowlisted_hosts: Vec<String>,
    response_header_rules: Vec<ResponseHeaderRule>,
    rewrite_rules: Vec<String>,
    page_rules: Vec<String>,
}

/// Engine of `pattern$document,...` rules (small: ~6,000 rules).
pub(super) fn build_page_engine(rules: &[String]) -> BraveEngine {
    let mut set = FilterSet::new(false);
    if !rules.is_empty() {
        set.add_filter_list(rules.join("\n"), ParseOptions::default());
    }
    BraveEngine::new_with_filter_set(set)
}

impl CompiledBase {
    /// Returns a process-wide shared base containing only built-in defaults (`filter_lists` empty).
    pub(crate) fn default_shared() -> Arc<Self> {
        static DEFAULT_BASE: OnceLock<Arc<CompiledBase>> = OnceLock::new();
        Arc::clone(DEFAULT_BASE.get_or_init(|| Arc::new(Self::build(&[], false))))
    }

    pub(crate) fn build(filter_lists: &[FilterList], debug_rules: bool) -> Self {
        Self::build_with(filter_lists, debug_rules, true)
    }

    fn build_with(filter_lists: &[FilterList], debug_rules: bool, builtin: bool) -> Self {
        let mut filter_set = FilterSet::new(debug_rules);
        let mut popup_set = FilterSet::new(debug_rules);
        let mut pre = Preprocessed { subscribed: true, ..Default::default() };
        // Security invariant: only a list flagged `trusted` (uBlock Origin's own, see
        // `FilterSubscription::is_trusted`) receives TRUSTED_PERMISSION; all others never do.
        let opts = ParseOptions::default();

        // 1. Built-in curated ad/tracker/popunder domains + conservative cosmetic selectors
        let builtin_text: String = DEFAULT_BLOCK_DOMAINS
            .iter()
            .map(|d| format!("||{d}^"))
            .chain(DEFAULT_BLOCK_THIRD_PARTY.iter().map(|d| format!("||{d}^$third-party")))
            .chain(DEFAULT_COSMETIC_SELECTORS.iter().map(|s| format!("##{s}")))
            .chain(DEFAULT_EXTRA_RULES.iter().map(|r| (*r).to_owned()))
            .collect::<Vec<_>>()
            .join("\n");
        if builtin {
            filter_set.add_filter_list(builtin_text, opts);
        }

        // 2. Subscribed filter lists (uBlock Origin, AdGuard, EasyList, EasyPrivacy, etc.)
        for list in filter_lists {
            pre.trusted = list.trusted;
            let cleaned = preprocess_filter_lines(list.text.lines(), list.text.len(), &mut pre);
            let list_opts = if list.trusted {
                ParseOptions { permissions: TRUSTED_PERMISSION, ..opts }
            } else {
                opts
            };
            filter_set.add_filter_list(cleaned, list_opts);
        }

        // Generic hiding rules that survived, minus the ones some list unhides everywhere.
        let mut generic = std::mem::take(&mut pre.generic_hide);
        if !pre.generic_unhide.is_empty() {
            generic = generic
                .lines()
                .filter(|l| l.strip_prefix("##").is_none_or(|s| !pre.generic_unhide.contains(s)))
                .flat_map(|l| [l, "\n"])
                .collect();
        }
        if !generic.is_empty() {
            filter_set.add_filter_list(generic, opts);
        }
        if !pre.popup_rules.is_empty() {
            popup_set.add_filter_list(pre.popup_rules.join("\n"), opts);
        }

        let mut engine = BraveEngine::new_with_filter_set(filter_set);
        attach_builtin_resources(&mut engine);
        let popup_engine = BraveEngine::new_with_filter_set(popup_set);

        Self {
            engine,
            popup_engine,
            allowlisted_hosts: pre.allowlisted_hosts,
            response_header_rules: pre.response_header_rules,
            rewriter: UrlRewriter::new(pre.rewrite_rules),
            page_engine: build_page_engine(&pre.page_rules),
            page_rules: pre.page_rules,
            builtin,
        }
    }

    /// Loads `CompiledBase` from `<cache_dir>/engine-v1.dat` + `popup-v1.dat` when the schema
    /// version and `fingerprint` (cheap file metadata) match; otherwise compiles the lists from
    /// `load` and writes the snapshot.
    pub(crate) fn load_or_build_cached_fp(
        cache_dir: &Path,
        fingerprint: &str,
        load: impl FnOnce() -> Vec<FilterList>,
    ) -> Arc<Self> {
        Self::load_or_build_named(cache_dir, "", true, fingerprint, load)
    }

    /// Same as [`Self::load_or_build_cached_fp`] for the trackers-only engine
    /// (`light-engine-v1.dat`), without the built-in ad domains and selectors.
    pub(crate) fn load_or_build_light(
        cache_dir: &Path,
        fingerprint: &str,
        load: impl FnOnce() -> Vec<FilterList>,
    ) -> Arc<Self> {
        Self::load_or_build_named(cache_dir, "light-", false, fingerprint, load)
    }

    fn load_or_build_named(
        cache_dir: &Path,
        prefix: &str,
        builtin: bool,
        fingerprint: &str,
        load: impl FnOnce() -> Vec<FilterList>,
    ) -> Arc<Self> {
        let mut hasher = Sha256::new();
        hasher.update(BASE_CACHE_SCHEMA_VERSION.to_le_bytes());
        // A changed built-in list must not be hidden by an older snapshot.
        for rule in DEFAULT_BLOCK_DOMAINS
            .iter()
            .chain(DEFAULT_BLOCK_THIRD_PARTY)
            .chain(DEFAULT_EXTRA_RULES)
        {
            hasher.update(rule.as_bytes());
        }
        hasher.update(b"fp:");
        hasher.update(fingerprint.as_bytes());
        let lists_hash = hex_digest(&hasher.finalize());
        let engine_path = cache_dir.join(format!("{prefix}engine-v1.dat"));
        let popup_path = cache_dir.join(format!("{prefix}popup-v1.dat"));
        let meta_path = cache_dir.join(format!("{prefix}engine-v1.meta.json"));

        if let Some(loaded) =
            Self::try_load_cached(&meta_path, &engine_path, &popup_path, &lists_hash)
        {
            return Arc::new(Self { builtin, ..loaded });
        }
        let lists = load();
        if lists.is_empty() && builtin {
            return Self::default_shared();
        }
        let compiled = Self::build_with(&lists, false, builtin);
        Self::write_cache(&compiled, &meta_path, &engine_path, &popup_path, lists_hash);
        Arc::new(compiled)
    }

    fn try_load_cached(
        meta_path: &Path,
        engine_path: &Path,
        popup_path: &Path,
        expected_lists_hash: &str,
    ) -> Option<Self> {
        let meta_bytes = std::fs::read(meta_path).ok()?;
        let meta: BaseCacheMeta = serde_json::from_slice(&meta_bytes).ok()?;
        if meta.schema_version != BASE_CACHE_SCHEMA_VERSION
            || meta.lists_hash != expected_lists_hash
        {
            return None;
        }

        let engine_bytes = std::fs::read(engine_path).ok()?;
        let popup_bytes = std::fs::read(popup_path).ok()?;
        if engine_bytes.len() != meta.engine_len || popup_bytes.len() != meta.popup_len {
            return None;
        }

        // `BraveEngine::deserialize` verifies the built-in SeaHash checksum over the payload.
        let mut engine = BraveEngine::default();
        engine.deserialize(&engine_bytes).ok()?;
        attach_builtin_resources(&mut engine);

        let mut popup_engine = BraveEngine::default();
        popup_engine.deserialize(&popup_bytes).ok()?;

        Some(Self {
            engine,
            popup_engine,
            allowlisted_hosts: meta.allowlisted_hosts.into_iter().collect(),
            response_header_rules: meta.response_header_rules,
            page_engine: build_page_engine(&meta.page_rules),
            page_rules: meta.page_rules,
            rewriter: UrlRewriter::new(meta.rewrite_rules),
            builtin: true,
        })
    }

    fn write_cache(
        compiled: &Self,
        meta_path: &Path,
        engine_path: &Path,
        popup_path: &Path,
        lists_hash: String,
    ) {
        let engine_bytes = compiled.engine.serialize();
        let popup_bytes = compiled.popup_engine.serialize();
        let mut hosts: Vec<String> = compiled.allowlisted_hosts.iter().cloned().collect();
        hosts.sort_unstable();

        let meta = BaseCacheMeta {
            schema_version: BASE_CACHE_SCHEMA_VERSION,
            lists_hash,
            engine_len: engine_bytes.len(),
            popup_len: popup_bytes.len(),
            allowlisted_hosts: hosts,
            response_header_rules: compiled.response_header_rules.clone(),
            rewrite_rules: compiled.rewriter.rules().to_vec(),
            page_rules: compiled.page_rules.clone(),
        };
        let Ok(meta_bytes) = serde_json::to_vec(&meta) else {
            return;
        };

        let _ = atomic_write_bytes(engine_path, &engine_bytes);
        let _ = atomic_write_bytes(popup_path, &popup_bytes);
        let _ = atomic_write_bytes(meta_path, &meta_bytes);
    }
}

fn hex_digest(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}
