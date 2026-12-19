//! Popup and popunder blocking heuristics, trusted OAuth/checkout host exemptions, and `$popup` evaluation.

use std::sync::atomic::{AtomicU64, Ordering};

use super::preprocess::{normalize_host, same_site};
use super::{AdblockEngine, RequestKind};
use crate::url_util::extract_host;

/// Path/query markers commonly used by popunder/clickunder redirect scripts.
const POPUP_URL_SIGNATURES: &[&str] = &[
    "/popunder",
    "/clickunder",
    "popunder=",
    "clickunder=",
    "/afu.php",
    "/apu.php",
    "/adclick",
    "/adredir",
    "/pop.js",
    "/pop.php",
];

/// Trusted identity / checkout hosts that legitimately require cross-site popup windows.
const TRUSTED_POPUP_HOSTS: &[&str] = &[
    "accounts.google.com",
    "appleid.apple.com",
    "login.microsoftonline.com",
    "login.live.com",
    "auth0.com",
    "okta.com",
    "accounts.spotify.com",
    "id.twitch.tv",
    "steamcommunity.com",
    "paypal.com",
    "stripe.com",
];

pub(crate) fn is_trusted_oauth_or_checkout_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    is_trusted_popup_host(&lower) || has_oauth_path(&lower)
}

fn is_trusted_popup_host(lower: &str) -> bool {
    extract_host(lower).is_some_and(|host| {
        let norm = normalize_host(&host);
        TRUSTED_POPUP_HOSTS
            .iter()
            .any(|&h| norm.strip_suffix(h).is_some_and(|p| p.is_empty() || p.ends_with('.')))
    })
}

/// Path-only OAuth/SSO heuristic: a query or fragment like `?x=/sso` must not match.
fn has_oauth_path(lower: &str) -> bool {
    let before_query = lower.split(['?', '#']).next().unwrap_or(lower);
    before_query.contains("/oauth")
        || before_query.contains("/sso")
        || before_query.contains("oauth2")
        || lower.contains("/authorize?")
}

pub(crate) fn should_block_popup(
    engine: &AdblockEngine,
    enabled: bool,
    block_popups: bool,
    blocked_count: &AtomicU64,
    target_url: &str,
    page_host: &str,
    has_user_gesture: bool,
    is_popup_window: bool,
) -> bool {
    if !enabled || !block_popups || engine.is_host_allowlisted(page_host) {
        return false;
    }

    let trimmed = target_url.trim();
    let lower = trimmed.to_ascii_lowercase();

    // Extension targets are not exempt: a web page must not open them as popups. Extension
    // pages opening their own pages are checked later in `is_web_openable_url`.
    if lower.starts_with("devtools://") {
        return false;
    }

    if trimmed.is_empty() || lower == "about:blank" {
        if !has_user_gesture {
            blocked_count.fetch_add(1, Ordering::Relaxed);
            return true;
        }
        return false;
    }

    if is_trusted_popup_host(&lower) {
        return false;
    }

    // A URL-shaped OAuth hint is attacker-controlled, so it only skips the
    // signature/cross-site heuristics below, never the gesture or `$popup` rules.
    if !has_user_gesture {
        blocked_count.fetch_add(1, Ordering::Relaxed);
        return true;
    }

    if engine.should_block_kind(trimmed, page_host, RequestKind::Popup)
        || engine.should_block_kind(trimmed, page_host, RequestKind::Document)
    {
        return true;
    }

    if has_oauth_path(&lower) {
        return false;
    }

    if POPUP_URL_SIGNATURES.iter().any(|sig| lower.contains(sig)) {
        blocked_count.fetch_add(1, Ordering::Relaxed);
        return true;
    }

    if is_popup_window {
        let norm_page = normalize_host(page_host);
        if let Some(req_host) = extract_host(&lower) {
            let norm_req = normalize_host(&req_host);
            if norm_req != "localhost"
                && norm_req != "127.0.0.1"
                && !norm_page.is_empty()
                && !same_site(&norm_req, &norm_page)
            {
                blocked_count.fetch_add(1, Ordering::Relaxed);
                return true;
            }
        }
    }

    false
}
