//! Filter list preprocessor: `!#if` conditionals, hosts lines, AdGuard scriptlets,
//! `$popup` extraction, `$responseheader=` extraction, and host normalization.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::url_util::extract_host;

/// Parsed `$responseheader=` rule or exception (`@@...$responseheader=...`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ResponseHeaderRule {
    pub is_exception: bool,
    /// Lowercase header name to strip, or `None` for wildcard exception (`@@...$responseheader`).
    pub header_name: Option<String>,
    /// Lowercase URL pattern (without `@@` prefix or `$options`).
    pub pattern: String,
    pub include_domains: Vec<String>,
    pub exclude_domains: Vec<String>,
    /// `Some(true)` = third-party only, `Some(false)` = first-party only, `None` = any.
    pub third_party: Option<bool>,
}

/// Evaluates uBO / AdGuard `!#if` boolean conditional expressions.
///
/// Supported platform/capability tokens:
/// - `true`: `env_chromium`, `env_desktop`, `ext_ublock`, `cap_user_stylesheet`, `true`
/// - `false`: `env_mobile`, `env_firefox`, `env_safari`, `env_edge`, `env_mv3`, `false`, and unknown tokens
/// - Operators: `!`, `&&`, `||`, parentheses `(` `)`
pub(crate) fn eval_if_expr(expr: &str) -> bool {
    struct Parser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> Parser<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
        }

        fn parse_or(&mut self) -> Option<bool> {
            let mut val = self.parse_and()?;
            loop {
                self.skip_ws();
                if self.bytes.get(self.pos..self.pos + 2) == Some(b"||") {
                    self.pos += 2;
                    let rhs = self.parse_and()?;
                    val = val || rhs;
                } else {
                    break;
                }
            }
            Some(val)
        }

        fn parse_and(&mut self) -> Option<bool> {
            let mut val = self.parse_unary()?;
            loop {
                self.skip_ws();
                if self.bytes.get(self.pos..self.pos + 2) == Some(b"&&") {
                    self.pos += 2;
                    let rhs = self.parse_unary()?;
                    val = val && rhs;
                } else {
                    break;
                }
            }
            Some(val)
        }

        fn parse_unary(&mut self) -> Option<bool> {
            self.skip_ws();
            if self.bytes.get(self.pos) == Some(&b'!') {
                self.pos += 1;
                return Some(!self.parse_unary()?);
            }
            if self.bytes.get(self.pos) == Some(&b'(') {
                self.pos += 1;
                let inner = self.parse_or()?;
                self.skip_ws();
                if self.bytes.get(self.pos) == Some(&b')') {
                    self.pos += 1;
                    return Some(inner);
                }
                return None;
            }
            let start = self.pos;
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.pos == start {
                return None;
            }
            let token = std::str::from_utf8(&self.bytes[start..self.pos])
                .ok()?
                .to_ascii_lowercase();
            Some(matches!(
                token.as_str(),
                "env_chromium" | "env_desktop" | "ext_ublock" | "cap_user_stylesheet" | "true"
            ))
        }
    }

    let mut parser = Parser {
        bytes: expr.as_bytes(),
        pos: 0,
    };
    let Some(val) = parser.parse_or() else {
        return false;
    };
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return false;
    }
    val
}

#[derive(Debug, Clone, Copy)]
struct CondFrame {
    parent_active: bool,
    branch_taken: bool,
    current_active: bool,
}

/// Translates AdGuard `doms#%#//scriptlet('name', 'arg1', ...)` to uBlock `doms##+js(name, arg1, ...)`.
pub(crate) fn translate_adguard_scriptlet(line: &str) -> Option<String> {
    let (doms, rest) = line.split_once("#%#//scriptlet(")?;
    let inner = rest.strip_suffix(')')?.trim();
    let mut args: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut esc = false;
    for ch in inner.chars() {
        if esc {
            cur.push(ch);
            esc = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                esc = true;
            } else if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == ',' {
            args.push(cur.trim().to_owned());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() {
        args.push(cur.trim().to_owned());
    }
    if args.is_empty() {
        return None;
    }
    Some(format!("{doms}##+js({})", args.join(", ")))
}

/// Attempts to recognize a `$responseheader=` network rule or exception.
/// Returns `Some(Some(rule))` if valid, `Some(None)` if it is a malformed `$responseheader`
/// rule that should still be skipped from `FilterSet`, and `None` if it is not a `$responseheader` rule.
fn try_parse_responseheader_rule(line: &str) -> Option<Option<ResponseHeaderRule>> {
    if line.contains("##") || line.contains("#@#") || line.contains("#?#") || line.contains("#%#") {
        return None;
    }
    let dollar = line.rfind('$')?;
    let opts_str = &line[dollar + 1..];
    // Fast ASCII check before splitting options.
    if !opts_str.to_ascii_lowercase().contains("responseheader") {
        return None;
    }
    let mut has_responseheader_opt = false;
    let mut header_name: Option<String> = None;
    let mut include_domains: Vec<String> = Vec::new();
    let mut exclude_domains: Vec<String> = Vec::new();
    let mut third_party: Option<bool> = None;

    for raw_opt in opts_str.split(',').map(str::trim) {
        if raw_opt.is_empty() {
            continue;
        }
        let lower = raw_opt.to_ascii_lowercase();
        if lower == "responseheader" {
            has_responseheader_opt = true;
            header_name = None;
        } else if let Some(val) = lower.strip_prefix("responseheader=") {
            has_responseheader_opt = true;
            let trimmed = val.trim();
            if trimmed.is_empty() {
                return Some(None);
            }
            header_name = Some(trimmed.to_owned());
        } else if let Some(dom_list) = lower.strip_prefix("domain=") {
            for d in dom_list.split('|').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(neg) = d.strip_prefix('~') {
                    let clean = neg.trim().to_owned();
                    if !clean.is_empty() {
                        exclude_domains.push(clean);
                    }
                } else {
                    include_domains.push(d.to_owned());
                }
            }
        } else if matches!(lower.as_str(), "third-party" | "3p") {
            third_party = Some(true);
        } else if matches!(
            lower.as_str(),
            "~third-party" | "1p" | "~3p" | "first-party"
        ) {
            third_party = Some(false);
        }
    }

    if !has_responseheader_opt {
        return None;
    }

    let raw_pat = line[..dollar].trim();
    let (is_exception, pat_body) = if let Some(rest) = raw_pat.strip_prefix("@@") {
        (true, rest)
    } else {
        (false, raw_pat)
    };

    // Only `@@` exceptions may omit `=<header_name>` to exempt all headers.
    if !is_exception && header_name.is_none() {
        return Some(None);
    }

    Some(Some(ResponseHeaderRule {
        is_exception,
        header_name,
        pattern: pat_body.to_ascii_lowercase(),
        include_domains,
        exclude_domains,
        third_party,
    }))
}

/// Normalizes a filter list: evaluates `!#if` / `!#else` / `!#endif` conditionals,
/// converts `0.0.0.0 host` / `127.0.0.1 host` hosts-file lines to `||host^`,
/// translates AdGuard `#%#//scriptlet(...)` to uBlock `##+js(...)`, extracts `$popup`
/// rules into `popup_rules`, extracts `$responseheader=` rules into `response_header_rules`,
/// and collects `@@||host^$document` allowlisted hosts.
pub(crate) fn preprocess_filter_lines<'a>(
    lines: impl IntoIterator<Item = &'a str>,
    capacity_hint: usize,
    popup_rules: &mut Vec<String>,
    allowlisted_hosts: &mut HashSet<String>,
    response_header_rules: &mut Vec<ResponseHeaderRule>,
) -> String {
    let mut out = String::with_capacity(capacity_hint);
    let mut cond_stack: Vec<CondFrame> = Vec::new();

    for raw in lines {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        // Evaluate uBO/AdGuard `!#if` / `!#else` / `!#elif` / `!#endif` before comment stripping.
        if let Some(directive) = line.strip_prefix("!#") {
            let trimmed_dir = directive.trim();
            if let Some(expr) = trimmed_dir.strip_prefix("if ") {
                let parent_active = cond_stack.last().is_none_or(|f| f.current_active);
                let cond = if parent_active {
                    eval_if_expr(expr)
                } else {
                    false
                };
                cond_stack.push(CondFrame {
                    parent_active,
                    branch_taken: cond,
                    current_active: parent_active && cond,
                });
            } else if trimmed_dir == "else" || trimmed_dir.starts_with("else ") {
                if let Some(top) = cond_stack.last_mut() {
                    top.current_active = top.parent_active && !top.branch_taken;
                    top.branch_taken = true;
                }
            } else if let Some(expr) = trimmed_dir
                .strip_prefix("elif ")
                .or_else(|| trimmed_dir.strip_prefix("elseif "))
            {
                if let Some(top) = cond_stack.last_mut() {
                    if top.parent_active && !top.branch_taken {
                        let cond = eval_if_expr(expr);
                        top.current_active = cond;
                        top.branch_taken = cond;
                    } else {
                        top.current_active = false;
                    }
                }
            } else if trimmed_dir == "endif" || trimmed_dir.starts_with("endif ") {
                let _ = cond_stack.pop();
            }
            continue;
        }

        if cond_stack.last().is_some_and(|f| !f.current_active) {
            continue;
        }

        if line.starts_with('!') || line.starts_with('[') {
            continue;
        }
        if let Some(translated) = translate_adguard_scriptlet(line) {
            out.push_str(&translated);
            out.push('\n');
            continue;
        }
        // `@@||host^$document` / `$doc`: allowlist the whole site in O(1)
        if let Some(rest) = line.strip_prefix("@@||")
            && let Some((host_pat, opts)) = rest.rsplit_once('$')
            // Only an unconditional exception: `$document,domain=x.com` / `$badfilter` stay scoped.
            && matches!(opts.trim().to_ascii_lowercase().as_str(), "document" | "doc")
        {
            let raw_host = host_pat.trim_end_matches('^');
            if !raw_host.contains(['/', '*']) && raw_host.contains('.') {
                let h = normalize_host(raw_host);
                let is_bare_public_suffix = psl::List
                    .suffix(h.as_bytes())
                    .is_some_and(|s| s.as_bytes() == h.as_bytes());
                if !h.is_empty() && !is_bare_public_suffix {
                    allowlisted_hosts.insert(h);
                }
            }
        }
        // Hosts-file lines: `0.0.0.0 bad.host` / `127.0.0.1 bad.host`
        if let Some(rest) = line
            .strip_prefix("0.0.0.0 ")
            .or_else(|| line.strip_prefix("127.0.0.1 "))
        {
            if let Some(host) = rest.split_whitespace().next() {
                let h = host.to_ascii_lowercase();
                if h != "localhost" && h != "0.0.0.0" && h.contains('.') {
                    out.push_str("||");
                    out.push_str(&h);
                    out.push_str("^\n");
                }
            }
            continue;
        }
        // Extract `$responseheader=` rules before passing lines to `adblock-rust` (which skips them).
        if let Some(parsed) = try_parse_responseheader_rule(line) {
            if let Some(rule) = parsed {
                response_header_rules.push(rule);
            }
            continue;
        }
        // Extract `$popup` rules into the companion popup engine
        if !line.contains("##")
            && !line.contains("#@#")
            && let Some(dollar) = line.rfind('$')
        {
            let opts_str = &line[dollar + 1..];
            let has_popup = (opts_str.contains("popup")
                || opts_str.contains("popunder")
                || opts_str.bytes().any(|b| b.is_ascii_uppercase()))
                && opts_str.split(',').map(str::trim).any(|o| {
                    o.eq_ignore_ascii_case("popup") || o.eq_ignore_ascii_case("popunder")
                });
            if has_popup {
                let mut rule = String::with_capacity(line.len());
                rule.push_str(&line[..dollar]);
                let mut wrote_opt = false;
                for opt in opts_str.split(',').map(str::trim) {
                    if opt.eq_ignore_ascii_case("popup") || opt.eq_ignore_ascii_case("popunder") {
                        continue;
                    }
                    rule.push(if wrote_opt { ',' } else { '$' });
                    rule.push_str(opt);
                    wrote_opt = true;
                }
                popup_rules.push(rule);
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn is_separator(b: u8) -> bool {
    !(b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.' || b == b'%')
}

/// Matches a uBO/ABP glob pattern (`*` wildcard, `^` separator/EOS, optional trailing `|`)
/// as a prefix of `text`.
fn glob_match_prefix(pat: &[u8], text: &[u8]) -> bool {
    if pat.is_empty() {
        return true;
    }
    if pat == b"|" {
        return text.is_empty();
    }
    match pat[0] {
        b'*' => {
            // Collapse consecutive '*'
            let mut next = 1;
            while next < pat.len() && pat[next] == b'*' {
                next += 1;
            }
            let rest_pat = &pat[next..];
            for i in 0..=text.len() {
                if glob_match_prefix(rest_pat, &text[i..]) {
                    return true;
                }
            }
            false
        }
        b'^' => {
            if text.is_empty() {
                glob_match_prefix(&pat[1..], text)
            } else if is_separator(text[0]) {
                glob_match_prefix(&pat[1..], &text[1..])
            } else {
                false
            }
        }
        ch => {
            if !text.is_empty() && text[0] == ch {
                glob_match_prefix(&pat[1..], &text[1..])
            } else {
                false
            }
        }
    }
}

fn glob_match_anywhere(pat: &[u8], text: &[u8]) -> bool {
    for i in 0..=text.len() {
        if glob_match_prefix(pat, &text[i..]) {
            return true;
        }
    }
    false
}

fn host_is_or_subdomain(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

fn url_after_host<'a>(lower_url: &'a str, raw_host: &str) -> &'a str {
    if let Some((_, after_scheme)) = lower_url.split_once("://") {
        let authority_end = after_scheme
            .find(['/', '?', '#'])
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..authority_end];
        let host_start_in_auth = authority.rfind('@').map(|i| i + 1).unwrap_or(0);
        if let Some(pos) = authority[host_start_in_auth..].find(raw_host) {
            let offset = host_start_in_auth + pos + raw_host.len();
            return &after_scheme[offset..];
        }
        return &after_scheme[authority_end..];
    }
    ""
}

impl ResponseHeaderRule {
    pub(crate) fn matches(
        &self,
        lower_url: &str,
        raw_req_host: &str,
        raw_source_host: &str,
    ) -> bool {
        if let Some(want_3p) = self.third_party {
            let is_3p = !raw_source_host.is_empty() && !same_site(raw_req_host, raw_source_host);
            if is_3p != want_3p {
                return false;
            }
        }
        let domain_subject = if raw_source_host.is_empty() {
            raw_req_host
        } else {
            raw_source_host
        };
        if self
            .exclude_domains
            .iter()
            .any(|d| host_is_or_subdomain(domain_subject, d))
        {
            return false;
        }
        if !self.include_domains.is_empty()
            && !self
                .include_domains
                .iter()
                .any(|d| host_is_or_subdomain(domain_subject, d))
        {
            return false;
        }

        let pat = self.pattern.as_str();
        if pat.is_empty() || pat == "*" {
            return true;
        }
        if let Some(rest) = pat.strip_prefix("||") {
            let split = rest.find(['^', '/', '?', '*', '|']).unwrap_or(rest.len());
            let host_pat = &rest[..split];
            let tail_pat = &rest[split..];
            if !host_pat.is_empty() && !host_pat.contains('*') {
                if !host_is_or_subdomain(raw_req_host, host_pat) {
                    return false;
                }
                let tail = url_after_host(lower_url, raw_req_host);
                return glob_match_prefix(tail_pat.as_bytes(), tail.as_bytes());
            }
            if let Some((_, after_scheme)) = lower_url.split_once("://") {
                return glob_match_anywhere(rest.as_bytes(), after_scheme.as_bytes());
            }
            return glob_match_anywhere(rest.as_bytes(), lower_url.as_bytes());
        }
        if let Some(rest) = pat.strip_prefix('|') {
            return glob_match_prefix(rest.as_bytes(), lower_url.as_bytes());
        }
        glob_match_anywhere(pat.as_bytes(), lower_url.as_bytes())
    }
}

/// Evaluates `$responseheader=` rules across overlay and base layers, returning deduplicated
/// lowercase header names to strip while honoring `@@...$responseheader=` exceptions.
pub(crate) fn match_response_headers(
    overlay_rules: &[ResponseHeaderRule],
    base_rules: &[ResponseHeaderRule],
    url: &str,
    source_url: &str,
) -> Vec<String> {
    if overlay_rules.is_empty() && base_rules.is_empty() {
        return Vec::new();
    }
    let lower_url = url.trim().to_ascii_lowercase();
    let Some(raw_req_host) = extract_host(&lower_url) else {
        return Vec::new();
    };
    let raw_source_host = extract_raw_host(source_url);

    let mut headers: Vec<String> = Vec::new();
    let mut excepted_all = false;
    let mut excepted_headers: HashSet<String> = HashSet::new();

    for rule in overlay_rules.iter().chain(base_rules.iter()) {
        if !rule.matches(&lower_url, &raw_req_host, &raw_source_host) {
            continue;
        }
        if rule.is_exception {
            match &rule.header_name {
                None => {
                    excepted_all = true;
                    break;
                }
                Some(name) => {
                    excepted_headers.insert(name.clone());
                }
            }
        } else if let Some(name) = &rule.header_name
            && !headers.contains(name)
        {
            headers.push(name.clone());
        }
    }

    if excepted_all {
        return Vec::new();
    }
    if !excepted_headers.is_empty() {
        headers.retain(|h| !excepted_headers.contains(h));
    }
    headers
}

fn extract_raw_host(url_or_host: &str) -> String {
    let trimmed = url_or_host.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.contains("://") {
        return extract_host(&trimmed).unwrap_or_default();
    }
    let host = trimmed.split('/').next().unwrap_or(&trimmed);
    host.split(':').next().unwrap_or(host).to_owned()
}

pub(crate) fn normalize_host(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let trimmed = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(&trimmed);
    let trimmed = trimmed.split('/').next().unwrap_or(trimmed);
    let trimmed = trimmed.split(':').next().unwrap_or(trimmed);
    trimmed.strip_prefix("www.").unwrap_or(trimmed).to_owned()
}

/// Same matching as [`super::AdblockEngine::is_host_allowlisted`] (`www.` stripped, parent domains
/// cover subdomains) against a raw user allowlist.
pub fn host_in_allowlist(host: &str, allowlist: &[String]) -> bool {
    let norm = normalize_host(host);
    if norm.is_empty() {
        return false;
    }
    let entries: Vec<String> = allowlist.iter().map(|h| normalize_host(h)).collect();
    let mut candidate = norm.as_str();
    loop {
        if entries.iter().any(|e| e == candidate) {
            return true;
        }
        match candidate.find('.') {
            Some(dot) => candidate = &candidate[dot + 1..],
            None => return false,
        }
    }
}

pub(crate) fn host_matches_set(host: &str, set: &HashSet<String>) -> bool {
    let mut candidate = host;
    loop {
        if set.contains(candidate) {
            return true;
        }
        match candidate.find('.') {
            Some(dot) => candidate = &candidate[dot + 1..],
            None => return false,
        }
    }
}

/// Zero-allocation registrable-domain comparison (handles common two-label public suffixes).
pub(crate) fn same_site(a: &str, b: &str) -> bool {
    crate::url_util::registrable_domain(a) == crate::url_util::registrable_domain(b)
}

use psl::Psl as _;

#[cfg(test)]
mod psl_allowlist_tests {
    use std::collections::HashSet;

    use super::preprocess_filter_lines;

    #[test]
    fn document_allowlist_rejects_bare_public_suffixes() {
        let mut popups = Vec::new();
        let mut allowlisted_hosts = HashSet::new();
        let mut resp_headers = Vec::new();
        let _ = preprocess_filter_lines(
            [
                "@@||co.uk^$document",
                "@@||github.io^$document",
                "@@||example.co.uk^$document",
                "@@||site.example^$document",
            ],
            128,
            &mut popups,
            &mut allowlisted_hosts,
            &mut resp_headers,
        );
        assert!(!allowlisted_hosts.contains("co.uk"));
        assert!(!allowlisted_hosts.contains("github.io"));
        assert!(allowlisted_hosts.contains("example.co.uk"));
        assert!(allowlisted_hosts.contains("site.example"));
    }
}
