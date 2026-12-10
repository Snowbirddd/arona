//! Pure-local Live Folders feed fetcher and parser for RSS 2.0, Atom, and GitHub JSON feeds.
//!
//! Zero AI, zero telemetry, zero external runtime dependencies beyond existing `serde_json`,
//! `url`, and Windows `WinHttp`.

use url::Url;

#[cfg(windows)]
const MAX_FEED_BYTES: usize = 24 * 1024 * 1024;

/// Single normalized link item returned by a Live Folder feed sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveFeedItem {
    pub title: String,
    pub url: String,
}

/// Fetches and parses up to `max_items` items from an RSS 2.0, Atom, or JSON feed URL.
pub fn fetch_live_feed(feed_url: &str, max_items: usize) -> Result<Vec<LiveFeedItem>, String> {
    let trimmed = feed_url.trim();
    if trimmed.is_empty() {
        return Err("Feed URL cannot be empty".to_owned());
    }
    let parsed = Url::parse(trimmed).map_err(|e| format!("Invalid feed URL: {e}"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(format!("Unsupported feed URL scheme: {other}")),
    }
    if max_items == 0 {
        return Ok(Vec::new());
    }

    let body = http_get_text(trimmed, 20_000)?;
    Ok(parse_feed_payload(&body, max_items))
}

/// Parses an RSS 2.0, Atom, or GitHub/JSON feed payload into up to `max_items` [`LiveFeedItem`]s.
pub fn parse_feed_payload(body: &str, max_items: usize) -> Vec<LiveFeedItem> {
    if max_items == 0 {
        return Vec::new();
    }
    let trimmed = body.strip_prefix('\u{feff}').unwrap_or(body).trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    if (trimmed.starts_with('[') || trimmed.starts_with('{'))
        && let Some(items) = try_parse_json_feed(trimmed, max_items)
    {
        return items;
    }

    let lower = trimmed.to_ascii_lowercase();
    let rss_items = parse_xml_blocks(trimmed, &lower, "item", max_items, false);
    if !rss_items.is_empty() {
        return rss_items;
    }

    parse_xml_blocks(trimmed, &lower, "entry", max_items, true)
}

fn try_parse_json_feed(trimmed: &str, max_items: usize) -> Option<Vec<LiveFeedItem>> {
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let array = if let Some(arr) = val.as_array() {
        arr
    } else if let Some(obj) = val.as_object() {
        obj.get("items")
            .or_else(|| obj.get("entries"))
            .or_else(|| obj.get("data"))
            .and_then(|v| v.as_array())?
    } else {
        return Some(Vec::new());
    };

    let mut out = Vec::new();
    for entry in array {
        if out.len() >= max_items {
            break;
        }
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let raw_url = obj
            .get("html_url")
            .or_else(|| obj.get("url"))
            .or_else(|| obj.get("link"))
            .or_else(|| obj.get("external_url"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if !is_http_url(raw_url) {
            continue;
        }

        let raw_title = obj
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                obj.get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| {
                obj.get("tag_name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| {
                obj.get("commit")
                    .and_then(|c| c.get("message"))
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.lines().next())
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or(raw_url);

        let title = collapse_whitespace(raw_title);
        out.push(LiveFeedItem {
            title: if title.is_empty() {
                raw_url.to_owned()
            } else {
                title
            },
            url: raw_url.to_owned(),
        });
    }
    Some(out)
}

fn parse_xml_blocks(
    body: &str,
    lower: &str,
    tag_name: &str,
    max_items: usize,
    is_atom: bool,
) -> Vec<LiveFeedItem> {
    let mut items = Vec::new();
    let mut cursor = 0_usize;
    let open_prefix = format!("<{tag_name}");
    let close_tag = format!("</{tag_name}>");

    while items.len() < max_items && cursor < lower.len() {
        let Some(rel_start) = lower[cursor..].find(&open_prefix) else {
            break;
        };
        let tag_start = cursor + rel_start;
        let after_name = tag_start + open_prefix.len();
        let Some(next_byte) = lower.as_bytes().get(after_name).copied() else {
            break;
        };
        if next_byte != b'>' && !next_byte.is_ascii_whitespace() {
            cursor = after_name;
            continue;
        }
        let Some(rel_open_end) = lower[after_name..].find('>') else {
            break;
        };
        let content_start = after_name + rel_open_end + 1;
        let Some(rel_close) = lower[content_start..].find(&close_tag) else {
            break;
        };
        let content_end = content_start + rel_close;
        cursor = content_end + close_tag.len();

        let block = &body[content_start..content_end];
        let block_lower = &lower[content_start..content_end];

        let url = if is_atom {
            extract_atom_link(block, block_lower)
        } else {
            extract_rss_link(block, block_lower)
        };
        let Some(url) = url.filter(|u| is_http_url(u)) else {
            continue;
        };

        let raw_title = find_tag_inner(block, block_lower, "title").unwrap_or("");
        let title = clean_xml_text(raw_title);
        items.push(LiveFeedItem {
            title: if title.is_empty() { url.clone() } else { title },
            url,
        });
    }

    items
}

fn extract_rss_link(block: &str, block_lower: &str) -> Option<String> {
    if let Some(inner) = find_tag_inner(block, block_lower, "link") {
        let cleaned = clean_xml_url(inner);
        if is_http_url(&cleaned) {
            return Some(cleaned);
        }
    }
    if let Some(href) = extract_first_link_href(block, block_lower, false)
        && is_http_url(&href)
    {
        return Some(href);
    }
    if let Some(guid) = find_tag_inner(block, block_lower, "guid") {
        let cleaned = clean_xml_url(guid);
        if is_http_url(&cleaned) {
            return Some(cleaned);
        }
    }
    None
}

fn extract_atom_link(block: &str, block_lower: &str) -> Option<String> {
    if let Some(href) = extract_first_link_href(block, block_lower, true)
        && is_http_url(&href)
    {
        return Some(href);
    }
    if let Some(inner) = find_tag_inner(block, block_lower, "link") {
        let cleaned = clean_xml_url(inner);
        if is_http_url(&cleaned) {
            return Some(cleaned);
        }
    }
    None
}

fn find_tag_inner<'a>(block: &'a str, block_lower: &str, tag_name: &str) -> Option<&'a str> {
    let open_prefix = format!("<{tag_name}");
    let close_tag = format!("</{tag_name}>");
    let mut pos = 0_usize;

    while let Some(rel) = block_lower[pos..].find(&open_prefix) {
        let start = pos + rel;
        let after = start + open_prefix.len();
        let next = block_lower.as_bytes().get(after).copied()?;
        if next != b'>' && !next.is_ascii_whitespace() && next != b'/' {
            pos = after;
            continue;
        }
        let open_end = after + block_lower[after..].find('>')?;
        if open_end > start && block_lower.as_bytes()[open_end - 1] == b'/' {
            return Some("");
        }
        let inner_start = open_end + 1;
        let inner_end = inner_start + block_lower[inner_start..].find(&close_tag)?;
        return Some(&block[inner_start..inner_end]);
    }
    None
}

fn extract_first_link_href(
    block: &str,
    block_lower: &str,
    prefer_alternate: bool,
) -> Option<String> {
    let mut pos = 0_usize;
    let mut fallback: Option<String> = None;

    while let Some(rel) = block_lower[pos..].find("<link") {
        let start = pos + rel;
        let after = start + 5;
        let Some(next) = block_lower.as_bytes().get(after).copied() else {
            break;
        };
        if next != b'>' && !next.is_ascii_whitespace() && next != b'/' {
            pos = after;
            continue;
        }
        let Some(rel_end) = block_lower[after..].find('>') else {
            break;
        };
        let end = after + rel_end;
        let tag = &block[start..=end];
        let tag_lower = &block_lower[start..=end];
        pos = end + 1;

        if let Some(raw_href) = extract_attr(tag, tag_lower, "href") {
            let href = clean_xml_url(&raw_href);
            if !is_http_url(&href) {
                continue;
            }
            if !prefer_alternate {
                return Some(href);
            }
            let rel_attr = extract_attr(tag, tag_lower, "rel")
                .map(|r| r.trim().to_ascii_lowercase());
            match rel_attr.as_deref() {
                None | Some("alternate") => return Some(href),
                Some(_) if fallback.is_none() => fallback = Some(href),
                _ => {}
            }
        }
    }
    fallback
}

fn extract_attr(tag: &str, tag_lower: &str, attr_name: &str) -> Option<String> {
    let mut pos = 0_usize;
    while let Some(rel) = tag_lower[pos..].find(attr_name) {
        let start = pos + rel;
        let preceded_by_ws = start > 0 && tag_lower.as_bytes()[start - 1].is_ascii_whitespace();
        let after_name = start + attr_name.len();
        if !preceded_by_ws {
            pos = after_name;
            continue;
        }
        let rest_lower = &tag_lower[after_name..];
        let eq_offset = rest_lower.bytes().position(|b| !b.is_ascii_whitespace())?;
        if rest_lower.as_bytes()[eq_offset] != b'=' {
            pos = after_name;
            continue;
        }
        let after_eq = after_name + eq_offset + 1;
        let val_ws = tag[after_eq..]
            .bytes()
            .position(|b| !b.is_ascii_whitespace())?;
        let val_start = after_eq + val_ws;
        let quote = tag.as_bytes()[val_start];
        if quote == b'"' || quote == b'\'' {
            let inner_start = val_start + 1;
            let rel_close = tag[inner_start..].find(quote as char)?;
            return Some(tag[inner_start..inner_start + rel_close].to_owned());
        }
        pos = val_start;
    }
    None
}

fn clean_xml_url(raw: &str) -> String {
    let stripped = strip_cdata(raw);
    decode_xml_entities(&stripped).trim().to_owned()
}

fn clean_xml_text(raw: &str) -> String {
    let stripped = strip_cdata(raw);
    let decoded = decode_xml_entities(&stripped);
    collapse_whitespace(&decoded)
}

fn strip_cdata(raw: &str) -> String {
    let mut rest = raw.trim();
    let mut out = String::with_capacity(rest.len());
    while let Some(start) = rest.find("<![CDATA[") {
        out.push_str(&rest[..start]);
        let inner_start = start + 9;
        if let Some(end) = rest[inner_start..].find("]]>") {
            out.push_str(&rest[inner_start..inner_start + end]);
            rest = &rest[inner_start + end + 3..];
        } else {
            out.push_str(&rest[inner_start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';')
            && semi <= 12
        {
            let entity = &after[..semi];
            let decoded_char = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" | "#x27" | "#X27" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded_char {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_http_url(url: &str) -> bool {
    crate::url_util::is_web_url(url.trim())
}

#[cfg(any(windows, test))]
fn is_local_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    let is_cgnat = o[0] == 100 && (o[1] & 0xc0) == 64;
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || is_cgnat
}

/// Loopback, private-LAN, link-local, CGNAT, or unspecified hosts (redirect targets a public feed
/// must never reach).
#[cfg(any(windows, test))]
fn is_local_network_url(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost" || d.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(ip)) => is_local_ipv4(ip),
        Some(url::Host::Ipv6(ip)) => {
            let first = ip.segments()[0];
            ip.is_loopback()
                || ip.is_unspecified()
                || (first & 0xffc0) == 0xfe80
                || (first & 0xfe00) == 0xfc00
                || ip.to_ipv4_mapped().is_some_and(is_local_ipv4)
        }
        None => false,
    }
}

/// Plain HTTP(S) GET with redirects, a per-phase timeout, and a 24 MiB body cap.
#[cfg(windows)]
pub(crate) fn http_get_text(initial_url: &str, timeout_ms: i32) -> Result<String, String> {
    let spec = crate::winhttp::HttpRequest {
        agent: "Arona-Browser/1.0",
        method: "GET",
        url: initial_url,
        headers: "",
        body: &[],
        timeouts: [timeout_ms, timeout_ms, timeout_ms, timeout_ms],
        max_redirects: 8,
        max_bytes: MAX_FEED_BYTES,
        limit_label: "Feed response exceeds 24 MiB limit",
    };
    let (status_code, out) = crate::winhttp::request(&spec, |prev, next| {
        if let Some(prev) = prev {
            if prev.scheme() == "https" && next.scheme() != "https" {
                return Err(format!("Refusing HTTPS -> HTTP feed redirect to {next}"));
            }
            if !is_local_network_url(prev) && is_local_network_url(next) {
                return Err(format!("Refusing redirect from a public feed to local host {next}"));
            }
        }
        Ok(())
    })?;
    if !(200..300).contains(&status_code) {
        return Err(format!("Feed fetch failed with HTTP {status_code}"));
    }
    if out.is_empty() {
        return Err("Feed returned an empty response".to_owned());
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(not(windows))]
pub(crate) fn http_get_text(_initial_url: &str, _timeout_ms: i32) -> Result<String, String> {
    Err("Live folder feed fetching requires Windows WinHttp".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_json_releases_and_issues() {
        let releases = r#"[
            { "name": "v1.2.0", "tag_name": "v1.2.0", "html_url": "https://github.com/org/repo/releases/tag/v1.2.0" },
            { "title": "", "tag_name": "v1.1.0", "html_url": "https://github.com/org/repo/releases/tag/v1.1.0" },
            { "title": "Bad", "html_url": "javascript:alert(1)" }
        ]"#;
        let parsed = parse_feed_payload(releases, 5);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].title, "v1.2.0");
        assert_eq!(parsed[1].title, "v1.1.0");
    }

    #[test]
    fn parses_rss_with_cdata_and_entities() {
        let rss = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0"><channel><title>Feed</title>
            <item>
                <title><![CDATA[Rust &amp; GPUI: "Fast" <UI> &#39;26]]></title>
                <link>https://example.org/post?a=1&amp;b=2</link>
            </item>
            <item>
                <title>Second</title>
                <link>https://example.org/2</link>
            </item>
        </channel></rss>"#;
        let parsed = parse_feed_payload(rss, 1);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title, "Rust & GPUI: \"Fast\" <UI> '26");
        assert_eq!(parsed[0].url, "https://example.org/post?a=1&b=2");
    }

    #[test]
    fn parses_atom_entries_preferring_alternate_link() {
        let atom = r#"<?xml version="1.0" encoding="utf-8"?>
        <feed xmlns="http://www.w3.org/2005/Atom">
            <entry>
                <title type="html">Release Notes &amp; Fixes</title>
                <link rel="self" href="https://example.org/atom/1"/>
                <link rel="alternate" type="text/html" href="https://example.org/releases/1"/>
            </entry>
        </feed>"#;
        let parsed = parse_feed_payload(atom, 10);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title, "Release Notes & Fixes");
        assert_eq!(parsed[0].url, "https://example.org/releases/1");
    }

    #[test]
    fn blocks_ipv4_mapped_link_local_and_cgnat_ssrf_targets() {
        assert!(is_local_network_url(
            &Url::parse("https://[::ffff:169.254.169.254]/latest/meta-data/").unwrap()
        ));
        assert!(is_local_network_url(
            &Url::parse("http://100.64.0.1/internal").unwrap()
        ));
        assert!(!is_local_network_url(
            &Url::parse("https://93.184.216.34/feed.xml").unwrap()
        ));
    }
}
