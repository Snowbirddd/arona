//! URL resolution, host extraction, and search query encoding utilities.

use url::Url;

use crate::model::SearchEngine;

/// Canonical internal URL for the Easels visual board page.
pub const EASELS_URL: &str = "arona://easels";
pub const HISTORY_URL: &str = "arona://history";

/// Encodes a search query component (spaces become `+`).
pub fn percent_encode_query(input: &str) -> String {
    url::form_urlencoded::byte_serialize(input.as_bytes()).collect()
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

/// Strips well-known tracking query parameters (`utm_*`, `fbclid`, `gclid`, `si`, etc.)
/// while preserving functional query parameters and URL fragments.
/// Returns `(cleaned_url, was_stripped)`.
pub fn strip_tracking_params(raw_url: &str) -> (String, bool) {
    let Ok(mut parsed) = Url::parse(raw_url) else {
        return (raw_url.to_owned(), false);
    };
    if !matches!(parsed.scheme(), "http" | "https") || parsed.query().is_none() {
        return (raw_url.to_owned(), false);
    }
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let kept: Vec<(String, String)> = pairs
        .iter()
        .filter(|(k, _)| !is_tracking_param(k))
        .cloned()
        .collect();
    if kept.len() == pairs.len() {
        return (raw_url.to_owned(), false);
    }
    if kept.is_empty() {
        parsed.set_query(None);
    } else {
        let mut ser = parsed.query_pairs_mut();
        ser.clear();
        for (k, v) in &kept {
            ser.append_pair(k, v);
        }
    }
    (parsed.to_string(), true)
}

/// Formats a page title and URL as a clean `[Title](url)` Markdown link,
/// stripping tracking parameters and escaping bracket characters in the title.
pub fn format_markdown_link(title: &str, raw_url: &str) -> String {
    let (clean, _) = strip_tracking_params(raw_url.trim());
    let collapsed = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let base_label = if collapsed.is_empty() {
        let host = display_host(&clean);
        if host.is_empty() { clean.clone() } else { host }
    } else {
        collapsed
    };
    let escaped_label = base_label
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    if clean.contains(' ') || clean.contains('(') || clean.contains(')') {
        format!("[{escaped_label}](<{clean}>)")
    } else {
        format!("[{escaped_label}]({clean})")
    }
}

fn is_tracking_param(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.starts_with("utm_")
        || matches!(
            lower.as_str(),
            "fbclid"
                | "gclid"
                | "dclid"
                | "gbraid"
                | "wbraid"
                | "msclkid"
                | "si"
                | "igshid"
                | "mc_cid"
                | "mc_eid"
                | "yclid"
                | "_hsenc"
                | "_hsmi"
                | "ref_src"
                | "ref_url"
        )
}

/// Normalizes a URL for duplicate-tab detection (lowercases scheme/host, strips trailing slash).
pub fn normalize_dedupe_url(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    if let Ok(mut u) = Url::parse(trimmed) {
        let _ = u.set_fragment(None);
        let mut s = u.to_string();
        if s.ends_with('/') && u.path() == "/" && u.query().is_none() {
            s.pop();
        }
        return s;
    }
    trimmed.trim_end_matches('/').to_ascii_lowercase()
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
    let starts = |p: &str| raw_url.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p));
    starts("http://") || starts("https://")
}

/// Most links opened at once from a pasted list.
pub const MAX_URL_LIST: usize = 50;

/// Web addresses in a pasted list (one per line, or separated by spaces or commas). `None` unless
/// there are at least two and nothing else but list markers (`-`, `1.`), so sentences stay searches.
pub fn parse_url_list(raw: &str, engine: &SearchEngine) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for token in raw.split_whitespace() {
        let token = token.trim_matches(|c| matches!(c, ',' | ';' | '<' | '>' | '"'));
        if !token.contains(char::is_alphabetic) {
            continue;
        }
        let resolved = resolve_input(token, engine);
        if resolved == engine.search_url(token) || !is_web_url(&resolved) {
            return None;
        }
        if !out.contains(&resolved) {
            out.push(resolved);
        }
    }
    out.truncate(MAX_URL_LIST);
    (out.len() >= 2).then_some(out)
}

/// Schemes never handed to Windows: pages the browser owns, and handlers that run code, read
/// local files or have been used in attacks (Chromium's deny list plus Windows' own).
const NO_EXTERNAL_APP: &[&str] = &[
    "http", "https", "ws", "wss", "about", "data", "blob", "filesystem", "javascript", "file",
    "arona", "arona-ext", "extension", "chrome", "chrome-extension", "chrome-untrusted",
    "chrome-error", "chrome-search", "devtools", "view-source", "edge", "microsoft-edge",
    "afp", "disk", "disks", "hcp", "ie.http", "its", "mk", "ms-help", "ms-its", "nntp", "res",
    "shell", "vbscript", "vnd.ms.radio", "ldap", "search", "search-ms", "ms-search", "ms-msdt",
    "ms-officecmd", "ms-cxh", "ms-cxh-full", "ms-appinstaller", "ms-availablenetworks", "jar",
];

/// Lowercase scheme of a link that belongs to a desktop app (`discord://`, `mailto:`), or `None`
/// when the browser handles it itself or it must not be opened.
pub fn external_app_scheme(raw_url: &str) -> Option<String> {
    let url = Url::parse(raw_url.trim()).ok()?;
    let scheme = url.scheme();
    // One letter is a drive (`C:`), not an app.
    (scheme.len() > 1 && !NO_EXTERNAL_APP.contains(&scheme)).then(|| scheme.to_owned())
}

/// Link text safe to pass to Windows: quotes, spaces and other characters that could split a
/// program's command line are percent-encoded. `None` for unusable or overlong links.
pub fn external_app_url(raw_url: &str) -> Option<String> {
    external_app_scheme(raw_url)?;
    let mut out = String::with_capacity(raw_url.len());
    for b in raw_url.trim().bytes() {
        if b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    (out.len() <= 8192).then_some(out)
}

/// Registrable domain (eTLD+1) from the Public Suffix List, private suffixes (`github.io`) included.
/// IPs, `localhost` and bare suffixes have none and are returned whole.
pub fn registrable_domain(host: &str) -> &str {
    let trimmed = host.trim_matches('.');
    if trimmed.parse::<std::net::IpAddr>().is_ok() || trimmed.starts_with('[') {
        return trimmed;
    }
    psl::domain_str(trimmed).unwrap_or(trimmed)
}

/// True when clicking `target_url` on `source_url` should auto-open in Peek: cross-site web links
/// outside trusted OAuth/checkout flows. Same-site links stay in the tab or open a normal tab.
pub fn should_auto_peek_link(source_url: &str, target_url: &str) -> bool {
    if !is_web_url(source_url) || !is_web_url(target_url) {
        return false;
    }
    let (Some(source_host), Some(target_host)) = (extract_host(source_url), extract_host(target_url)) else {
        return false;
    };
    if registrable_domain(&source_host).eq_ignore_ascii_case(registrable_domain(&target_host)) {
        return false;
    }
    !crate::adblock::AdblockEngine::is_trusted_oauth_or_checkout_url(target_url)
}

#[cfg(test)]
mod tests {

    #[test]
    fn auto_peek_link_rules() {
        let x = "https://x.com/home";
        assert!(should_auto_peek_link(x, "https://t.co/abc"));
        assert!(should_auto_peek_link(x, "https://example.com/post"));
        assert!(!should_auto_peek_link(x, "https://x.com/user/status/1"));
        assert!(should_auto_peek_link("https://www.youtube.com/watch?v=1", "https://example.com"));
        assert!(!should_auto_peek_link(
            "https://www.youtube.com/watch?v=1",
            "https://www.youtube.com/watch?v=2"
        ));
        assert!(!should_auto_peek_link(x, "https://accounts.google.com/o/oauth2/auth"));
        assert!(!should_auto_peek_link("arona://settings", "https://example.com"));
    }

    #[test]
    fn url_lists_need_only_links() {
        let e = SearchEngine::DuckDuckGo;
        let list = |s: &str| parse_url_list(s, &e);
        assert_eq!(
            list("- https://a.example/x\r\n2. b.example,\nhttps://a.example/x"),
            Some(vec!["https://a.example/x".to_owned(), "https://b.example".to_owned()])
        );
        assert_eq!(list("https://a.example"), None);
        assert_eq!(list("github.com vs gitlab.com"), None);
        assert_eq!(list("https://a.example file:///c:/x"), None);
        assert_eq!(list("rust borrow checker"), None);
        let many: String = (0..200).map(|i| format!("https://a.example/{i}\n")).collect();
        assert_eq!(list(&many).unwrap().len(), MAX_URL_LIST);
    }

    #[test]
    fn external_app_links_are_filtered_and_escaped() {
        for (url, scheme) in [
            ("discord://-/channels/1", "discord"),
            ("MAILTO:a@b.example", "mailto"),
            ("vscode://vscode.github-authentication/did-authenticate?code=1", "vscode"),
        ] {
            assert_eq!(external_app_scheme(url).as_deref(), Some(scheme));
        }
        for url in [
            "https://a.example", "javascript:alert(1)", "file:///c:/x.exe", "C:\\x.exe", "arona://sync?x=1",
            "ms-msdt:/id PCWDiagnostic", "SEARCH-MS:query=x", "shell:startup", "not a url", "",
        ] {
            assert_eq!(external_app_scheme(url), None, "{url}");
            assert_eq!(external_app_url(url), None, "{url}");
        }
        assert_eq!(
            external_app_url("app://x/\" --evil `a`|b\\c?ok=1%20&t=\u{e4}").as_deref(),
            Some("app://x/%22%20--evil%20%60a%60%7Cb%5Cc?ok=1%20&t=%C3%A4")
        );
        assert_eq!(external_app_url(&format!("app://{}", "a".repeat(9000))), None);
    }

    #[test]
    fn registrable_domain_uses_the_public_suffix_list() {
        assert_eq!(registrable_domain("a.b.example.co.uk"), "example.co.uk");
        assert_eq!(registrable_domain("evil.github.io"), "evil.github.io");
        assert_eq!(registrable_domain("www.example.com"), "example.com");
        assert_eq!(registrable_domain("evil.myshopify.com"), "evil.myshopify.com");
        assert_eq!(registrable_domain("localhost"), "localhost");
        assert_eq!(registrable_domain("127.0.0.1"), "127.0.0.1");
    }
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

    #[test]
    fn strips_tracking_params_without_breaking_functional_queries() {
        let (clean, stripped) = strip_tracking_params(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&si=abc123&utm_source=share#t=42",
        );
        assert!(stripped);
        assert_eq!(clean, "https://www.youtube.com/watch?v=dQw4w9WgXcQ#t=42");

        let (clean2, stripped2) =
            strip_tracking_params("https://example.com/post?fbclid=xyz&utm_medium=social");
        assert!(stripped2);
        assert_eq!(clean2, "https://example.com/post");

        let (unchanged, stripped3) =
            strip_tracking_params("https://example.com/search?q=rust&page=2");
        assert!(!stripped3);
        assert_eq!(unchanged, "https://example.com/search?q=rust&page=2");

        let (internal, stripped4) = strip_tracking_params("arona://settings?utm_source=x");
        assert!(!stripped4);
        assert_eq!(internal, "arona://settings?utm_source=x");
    }

    #[test]
    fn formats_markdown_links_with_clean_urls_and_escaped_titles() {
        assert_eq!(
            format_markdown_link(
                "  Release [v0.3.2] Notes \n ",
                "https://example.com/notes?utm_source=x&page=2"
            ),
            "[Release \\[v0.3.2\\] Notes](https://example.com/notes?page=2)"
        );
        assert_eq!(
            format_markdown_link("C:\\back\\", "https://example.com/path"),
            "[C:\\\\back\\\\](https://example.com/path)"
        );
        assert_eq!(
            format_markdown_link("   ", "https://www.rust-lang.org/?utm_medium=social"),
            "[rust-lang.org](https://www.rust-lang.org/)"
        );
        assert_eq!(
            format_markdown_link(
                "Paren Wiki",
                "https://en.wikipedia.org/wiki/Rust_(programming_language)"
            ),
            "[Paren Wiki](<https://en.wikipedia.org/wiki/Rust_(programming_language)>)"
        );
    }
}
