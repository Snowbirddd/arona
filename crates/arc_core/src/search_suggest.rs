//! Opt-in Command Bar search suggestions from the profile's search engine.
//!
//! Only called when the user enabled the setting; typed text is sent to the engine's
//! suggest endpoint. Engines without a public endpoint (Kagi, Custom) return nothing.

use crate::model::SearchEngine;
use crate::url_util::{percent_encode_query, resolve_input};

/// Suggest endpoint for `engine`, or `None` when it has none or `query` should not be sent.
pub fn suggest_url(engine: &SearchEngine, query: &str) -> Option<String> {
    let q = query.trim();
    if q.is_empty() || q.starts_with('>') || resolve_input(q, engine) != engine.search_url(q) {
        return None; // empty, command, or URL-looking input never leaves the machine
    }
    let enc = percent_encode_query(q);
    match engine {
        SearchEngine::Google => Some(format!(
            "https://suggestqueries.google.com/complete/search?client=firefox&q={enc}"
        )),
        SearchEngine::DuckDuckGo => Some(format!("https://duckduckgo.com/ac/?type=list&q={enc}")),
        SearchEngine::Brave => Some(format!("https://search.brave.com/api/suggest?q={enc}")),
        SearchEngine::Startpage => Some(format!(
            "https://www.startpage.com/suggestions?format=opensearch&q={enc}"
        )),
        SearchEngine::Kagi | SearchEngine::Custom(_) => None,
    }
}

/// Parses an OpenSearch suggestions payload: `["query", ["s1", "s2", ...], ...]`.
pub fn parse_suggestions(body: &str, max: usize) -> Vec<String> {
    let Ok(serde_json::Value::Array(top)) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(serde_json::Value::Array(list)) = top.get(1) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(max)
        .map(str::to_owned)
        .collect()
}

/// Blocking fetch (call off the UI thread); errors and timeouts yield no suggestions.
pub fn fetch_suggestions(engine: &SearchEngine, query: &str) -> Vec<String> {
    let Some(url) = suggest_url(engine, query) else {
        return Vec::new();
    };
    crate::live_folders::http_get_text(&url, 2_000)
        .map(|body| parse_suggestions(&body, 5))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_urls_and_parses_opensearch() {
        assert_eq!(
            suggest_url(&SearchEngine::DuckDuckGo, "rust gpui").as_deref(),
            Some("https://duckduckgo.com/ac/?type=list&q=rust+gpui")
        );
        assert!(suggest_url(&SearchEngine::Google, "crates.io").is_none());
        assert!(suggest_url(&SearchEngine::Google, "  ").is_none());
        assert!(suggest_url(&SearchEngine::Kagi, "rust").is_none());
        let parsed = parse_suggestions(r#"["rust",["rust lang","rustup",""],[]]"#, 5);
        assert_eq!(parsed, vec!["rust lang", "rustup"]);
        assert!(parse_suggestions("not json", 5).is_empty());
    }
}
