//! Fast mutable overlay layer (`CompiledOverlay`) for user rules, allowlists, and runtime flags.

use std::collections::{BTreeMap, HashSet};

use adblock::Engine as BraveEngine;
use adblock::lists::{FilterSet, ParseOptions};

use super::base::build_page_engine;
use super::preprocess::{Preprocessed, ResponseHeaderRule, normalize_host, preprocess_filter_lines};
use super::resources::{TRUSTED_PERMISSION, attach_builtin_resources};
use super::rewrite::UrlRewriter;
use crate::site_controls::BlockLevel;

/// Lightweight user-controlled rule and toggle layer that compiles in <1 ms with zero disk I/O.
pub(crate) struct CompiledOverlay {
    pub(crate) enabled: bool,
    pub(crate) block_popups: bool,
    pub(crate) cosmetic_filtering: bool,
    pub(crate) engine: BraveEngine,
    pub(crate) popup_engine: BraveEngine,
    pub(crate) allowlisted_hosts: HashSet<String>,
    pub(crate) response_header_rules: Vec<ResponseHeaderRule>,
    /// The user's address rewriting and whole-page rules (see the same fields of `CompiledBase`).
    pub(crate) rewriter: UrlRewriter,
    pub(crate) page_engine: BraveEngine,
    pub(crate) level: BlockLevel,
    pub(crate) site_levels: BTreeMap<String, BlockLevel>,
}

impl CompiledOverlay {
    pub(crate) fn build(
        enabled: bool,
        block_popups: bool,
        cosmetic_filtering: bool,
        custom_rules: &[String],
        allowlist: &[String],
    ) -> Self {
        // Keep debug info enabled for tiny user custom rules so Request Logger always identifies them.
        let mut filter_set = FilterSet::new(true);
        let mut popup_set = FilterSet::new(true);
        let mut pre = Preprocessed { trusted: true, ..Default::default() };
        let opts = ParseOptions::default();

        // User custom rules (granted TRUSTED_PERMISSION for state-writing scriptlets)
        let custom_clean: Vec<&str> = custom_rules
            .iter()
            .map(|r| r.trim())
            .filter(|r| !r.is_empty() && (!r.starts_with('!') || r.starts_with("!#")))
            .collect();
        if !custom_clean.is_empty() {
            // Bare hostnames like `ads.example.com` are normalized to `||ads.example.com^`
            let normalized: Vec<String> = custom_clean
                .into_iter()
                .map(|r| {
                    if !r.starts_with('!')
                        && !r.starts_with('[')
                        && !r.contains("##")
                        && !r.contains("#@#")
                        && !r.contains("#?#")
                        && !r.starts_with("@@")
                        && !r.starts_with("||")
                        && !r.starts_with('|')
                        && !r.starts_with('/')
                        && !r.contains('/')
                        && !r.contains('*')
                        && !r.contains('$')
                        && !r.contains(' ')
                    {
                        format!("||{}^", normalize_host(r))
                    } else {
                        r.to_owned()
                    }
                })
                .collect();
            // Brave only reports an exception once a block rule matched, and `$popup` rules live
            // in the companion popup engine, so user `@@` rules must be added there too.
            pre.popup_rules.extend(
                normalized
                    .iter()
                    .filter(|r| r.starts_with("@@") && !r.contains('$'))
                    .cloned(),
            );
            let custom_hint: usize = normalized.iter().map(|r| r.len() + 1).sum();
            let cleaned = preprocess_filter_lines(
                normalized.iter().map(String::as_str),
                custom_hint,
                &mut pre,
            );
            let user_opts = ParseOptions {
                permissions: TRUSTED_PERMISSION,
                ..opts
            };
            filter_set.add_filter_list(cleaned, user_opts);
        }

        // Site allowlist (both fast host-set check and Brave `@@||host^$document`)
        let mut allow_rules: Vec<String> = Vec::new();
        for host in allowlist {
            let norm = normalize_host(host);
            if !norm.is_empty() {
                allow_rules.push(format!("@@||{norm}^$document"));
                pre.allowlisted_hosts.insert(norm);
            }
        }
        if !allow_rules.is_empty() {
            let allow_text = allow_rules.join("\n");
            filter_set.add_filter_list(allow_text.clone(), opts);
            popup_set.add_filter_list(allow_text, opts);
        }
        if !pre.popup_rules.is_empty() {
            popup_set.add_filter_list(pre.popup_rules.join("\n"), opts);
        }

        let mut engine = BraveEngine::new_with_filter_set(filter_set);
        attach_builtin_resources(&mut engine);
        let popup_engine = BraveEngine::new_with_filter_set(popup_set);

        Self {
            enabled,
            block_popups,
            cosmetic_filtering,
            engine,
            popup_engine,
            allowlisted_hosts: pre.allowlisted_hosts,
            response_header_rules: pre.response_header_rules,
            rewriter: UrlRewriter::new(pre.rewrite_rules),
            page_engine: build_page_engine(&pre.page_rules),
            level: BlockLevel::default(),
            site_levels: BTreeMap::new(),
        }
    }

    /// Blocking level for a page on `host` (normalized).
    pub(crate) fn level_for(&self, host: &str) -> BlockLevel {
        crate::site_controls::level_for_host(self.level, &self.site_levels, host)
    }
}
