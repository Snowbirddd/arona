//! URL resolution, host extraction, and search query encoding utilities.

use url::Url;

use crate::model::SearchEngine;

/// Canonical internal URL for the Easels visual board page.
pub const EASELS_URL: &str = "arona://easels";
pub const HISTORY_URL: &str = "arona://history";

/// Encodes a search query component cleanly without requiring an external URL-encoding crate.
pub fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

/// Resolves raw Command Bar / address bar input into either a navigable URL or a search URL.
pub fn resolve_input(raw: &str, engine: &SearchEngine) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "about:blank".to_owned();
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || lower.starts_with("about:")
        || lower.starts_with("arona://")
        || lower.starts_with("arona-ext://")
        || lower.starts_with("chrome-extension://")
        || lower.starts_with("extension://")
    {
        if is_easels_url(trimmed)
            && !trimmed.contains('?')
            && !trimmed.contains('#')
            && trimmed.trim_end_matches('/').eq_ignore_ascii_case(EASELS_URL)
        {
            return EASELS_URL.to_owned();
        }
        return trimmed.to_owned();
    }

    if !trimmed.contains(char::is_whitespace) {
        if lower == "localhost" || lower.starts_with("localhost:") || lower.starts_with("localhost/") {
            return format!("http://{trimmed}");
        }
        if is_ipv4_host_prefix(trimmed) {
            return format!("http://{trimmed}");
        }
        if looks_like_domain(trimmed) {
            return format!("https://{trimmed}");
        }
    }

    engine.search_url(trimmed)
}

fn is_ipv4_host_prefix(s: &str) -> bool {
    let host_part = s.split(['/', '?', '#']).next().unwrap_or("");
    let host_no_port = host_part.split(':').next().unwrap_or("");
    let parts: Vec<&str> = host_no_port.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    parts.iter().all(|p| p.parse::<u8>().is_ok())
}

fn looks_like_domain(s: &str) -> bool {
    let host_part = s.split(['/', '?', '#']).next().unwrap_or("");
    let host_no_port = host_part.split(':').next().unwrap_or("");
    let Some((_prefix, tld)) = host_no_port.rsplit_once('.') else {
        return false;
    };
    if host_no_port.starts_with('.') || host_no_port.ends_with('.') {
        return false;
    }
    // Accept standard alphabetic TLDs (2..=24 chars) or punycode TLDs (`xn--...`).
    let valid_tld = (tld.len() >= 2 && tld.len() <= 24 && tld.chars().all(|c| c.is_ascii_alphabetic()))
        || tld.to_ascii_lowercase().starts_with("xn--");
    let valid_chars = host_no_port
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    valid_tld && valid_chars
}

/// Extracts lowercase hostname from a URL, if present.
pub fn extract_host(raw_url: &str) -> Option<String> {
    Url::parse(raw_url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
}

/// Returns a clean UI display hostname without leading `www.`.
pub fn display_host(raw_url: &str) -> String {
    let trimmed_lower = raw_url.trim().to_ascii_lowercase();
    if trimmed_lower == "arona://newtab" || trimmed_lower == "about:blank" {
        return "New Tab".to_owned();
    }
    if trimmed_lower == "arona://settings" || trimmed_lower.starts_with("arona://settings/") {
        return "Settings".to_owned();
    }
    if trimmed_lower == "arona://downloads" || trimmed_lower.starts_with("arona://downloads/") {
        return "Downloads".to_owned();
    }
    if is_easels_url(raw_url) {
        return "Easels".to_owned();
    }
    if is_history_url(raw_url) {
        return "History".to_owned();
    }
    if trimmed_lower.starts_with("about:") {
        return raw_url.to_owned();
    }
    if trimmed_lower.starts_with("chrome-extension://")
        || trimmed_lower.starts_with("extension://")
        || trimmed_lower.starts_with("arona-ext://")
    {
        if let Some(host) = extract_host(raw_url) {
            let short: String = host.chars().take(8).collect();
            return format!("ext:{short}");
        }
        return "extension".to_owned();
    }
    extract_host(raw_url)
        .map(|h| h.strip_prefix("www.").unwrap_or(&h).to_owned())
        .unwrap_or_else(|| raw_url.to_owned())
}

/// Returns `true` for empty, `about:blank`, or `arona://newtab` URLs (case-insensitive, trimmed).
pub fn is_new_tab_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("about:blank")
        || trimmed.eq_ignore_ascii_case("arona://newtab")
}

/// Returns `true` for `arona://settings` (or `arona://settings/...`) internal settings tab URLs.
pub fn is_settings_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim().to_ascii_lowercase();
    trimmed == "arona://settings" || trimmed.starts_with("arona://settings/")
}

/// Returns `true` for `arona://downloads` (or `arona://downloads/...`) internal downloads tab URLs.
pub fn is_downloads_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim().to_ascii_lowercase();
    trimmed == "arona://downloads" || trimmed.starts_with("arona://downloads/")
}

/// Returns `true` for `arona://history` (or `arona://history/...`) internal history tab URLs.
pub fn is_history_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim().to_ascii_lowercase();
    trimmed == HISTORY_URL || trimmed.starts_with("arona://history/")
}

/// Returns `true` for `arona://easels` (case-insensitive, ignoring trailing slash, query, or fragment).
pub fn is_easels_url(url: &str) -> bool {
    let trimmed = url.trim().to_ascii_lowercase();
    let base = trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/');
    base == EASELS_URL || base.starts_with("arona://easels/")
}

/// Returns `true` for any native GPUI internal page (`arona://newtab`, `about:blank`, `arona://settings`, `arona://downloads`, `arona://easels`).
pub fn is_internal_page_url(raw_url: &str) -> bool {
    is_new_tab_url(raw_url)
        || is_settings_url(raw_url)
        || is_downloads_url(raw_url)
        || is_easels_url(raw_url)
        || is_history_url(raw_url)
}

/// Returns true for standard web protocols eligible for Boosts/Adblock cosmetic injection.
pub fn is_web_url(raw_url: &str) -> bool {
    let lower = raw_url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Zero-allocation registrable-domain (eTLD+1) extractor handling common two-label public suffixes.
pub fn registrable_domain(host: &str) -> &str {
    let trimmed = host.trim_matches('.');
    let Some(last_dot) = trimmed.rfind('.') else {
        return trimmed;
    };
    let before_last = &trimmed[..last_dot];
    let Some(prev_dot) = before_last.rfind('.') else {
        return trimmed;
    };
    let last_two = &trimmed[prev_dot + 1..];
    let is_two_label_psl = matches!(
        last_two,
        "co.uk"
            | "org.uk"
            | "ac.uk"
            | "gov.uk"
            | "com.au"
            | "net.au"
            | "org.au"
            | "edu.au"
            | "co.jp"
            | "ac.jp"
            | "ne.jp"
            | "or.jp"
            | "com.br"
            | "com.cn"
            | "co.nz"
            | "net.nz"
            | "co.kr"
            | "co.in"
            | "co.za"
            | "com.mx"
            | "com.tr"
            | "com.sg"
            | "com.tw"
            | "com.hk"
            | "com.ar"
            | "com.co"
            | "com.ua"
            | "github.io"
            | "gitlab.io"
            | "workers.dev"
            | "pages.dev"
            | "azurewebsites.net"
            | "appspot.com"
            | "cloudfront.net"
            | "blogspot.com"
            | "vercel.app"
            | "netlify.app"
            | "herokuapp.com"
            | "railway.app"
            | "onrender.com"
            | "fly.dev"
            | "web.app"
            | "firebaseapp.com"
            | "amazonaws.com"
    );
    if is_two_label_psl {
        let before_prev = &trimmed[..prev_dot];
        match before_prev.rfind('.') {
            Some(d) => &trimmed[d + 1..],
            None => trimmed,
        }
    } else {
        last_two
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_urls_and_searches() {
        let ddg = SearchEngine::DuckDuckGo;
        assert_eq!(resolve_input("https://rust-lang.org", &ddg), "https://rust-lang.org");
        assert_eq!(resolve_input("github.com/zed-industries/zed", &ddg), "https://github.com/zed-industries/zed");
        assert_eq!(resolve_input("localhost:3000/test", &ddg), "http://localhost:3000/test");
        assert_eq!(resolve_input("127.0.0.1:8080", &ddg), "http://127.0.0.1:8080");
        assert_eq!(
            resolve_input("rust gpui spring animation", &ddg),
            "https://duckduckgo.com/?q=rust+gpui+spring+animation"
        );
        assert_eq!(resolve_input("file.rs", &ddg), "https://file.rs");
        assert_eq!(resolve_input("about:blank", &ddg), "about:blank");
        assert_eq!(resolve_input("arona://newtab", &ddg), "arona://newtab");
        assert_eq!(
            resolve_input(
                "chrome-extension://cjpalhdlnbpafiamejdnhcphjbkeiagm/popup.html",
                &ddg
            ),
            "chrome-extension://cjpalhdlnbpafiamejdnhcphjbkeiagm/popup.html"
        );
        assert_eq!(
            resolve_input("extension://demo-id/options.html", &ddg),
            "extension://demo-id/options.html"
        );
    }

    #[test]
    fn extracts_and_formats_hosts() {
        assert_eq!(extract_host("https://www.GitHub.com/rust-lang/rust").as_deref(), Some("www.github.com"));
        assert_eq!(display_host("https://www.github.com/rust-lang"), "github.com");
        assert_eq!(display_host("about:blank"), "New Tab");
        assert_eq!(display_host("ABOUT:BLANK"), "New Tab");
        assert_eq!(display_host("arona://newtab"), "New Tab");
        assert_eq!(display_host("ARONA://NEWTAB"), "New Tab");
        assert_eq!(
            display_host("chrome-extension://cjpalhdlnbpafiamejdnhcphjbkeiagm/popup.html"),
            "ext:cjpalhdl"
        );
        assert!(is_new_tab_url(""));
        assert!(is_new_tab_url("   "));
        assert!(is_new_tab_url("about:blank"));
        assert!(is_new_tab_url("  ABOUT:BLANK "));
        assert!(is_new_tab_url("arona://newtab"));
        assert!(is_new_tab_url(" ARONA://NewTab "));
        assert!(!is_new_tab_url("https://example.com"));

        assert!(is_easels_url("arona://easels"));
        assert!(is_easels_url("  ARONA://Easels/?board=1#top "));
        assert!(is_easels_url("arona://easels/123"));
        assert!(!is_easels_url("arona://easel"));
        assert!(is_internal_page_url(EASELS_URL));
        assert_eq!(display_host("arona://easels/?foo=bar"), "Easels");
        assert_eq!(
            resolve_input("ARONA://Easels/", &SearchEngine::DuckDuckGo),
            EASELS_URL
        );
    }
}
