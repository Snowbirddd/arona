//! Address rewriting that `adblock-rust` refuses: `urlskip=`, `uritransform=`, `removeparam`
//! without a value or with a regex, and `@@...$removeparam` exceptions.
//!
//! A small companion engine (debug, not optimized, so the matched rule text is reported) finds the
//! rule; the actions for that text are kept in a map and applied here.

use std::collections::HashMap;

use adblock::Engine as BraveEngine;
use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request as BraveRequest;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use psl::Psl as _;
use regex::{Regex, RegexBuilder};
use url::Url;

use super::preprocess::host_is_or_subdomain;

/// Names the library (and this crate) know; used to tell the options `$` from a `$` in a regex.
fn is_known_option(tok: &str) -> bool {
    let name = tok.trim_start_matches('~');
    let name = name.split_once('=').map_or(name, |(n, _)| n);
    matches!(
        name,
        "domain" | "from" | "to" | "badfilter" | "important" | "match-case" | "third-party" | "3p"
            | "first-party" | "1p" | "redirect" | "rewrite" | "redirect-rule" | "csp"
            | "removeparam" | "generichide" | "ghide" | "document" | "doc" | "image" | "media"
            | "object" | "object-subrequest" | "other" | "ping" | "beacon" | "script"
            | "stylesheet" | "css" | "subdocument" | "frame" | "xmlhttprequest" | "xhr"
            | "websocket" | "font" | "popup" | "popunder" | "all" | "method" | "denyallow"
            | "reason" | "urlskip" | "uritransform" | "urltransform" | "responseheader"
            | "replace" | "permissions" | "header" | "elemhide" | "ehide" | "specifichide"
            | "shide" | "inline-script" | "inline-font" | "cname" | "ipaddress"
    )
}

fn is_type_option(name: &str) -> bool {
    matches!(
        name.trim_start_matches('~'),
        "document" | "doc" | "all" | "image" | "media" | "object" | "object-subrequest"
            | "other" | "ping" | "beacon" | "script" | "stylesheet" | "css" | "subdocument"
            | "frame" | "xmlhttprequest" | "xhr" | "websocket" | "font" | "popup" | "popunder"
    )
}

/// Splits a network rule into `(pattern incl. @@, options)` at the options `$`, or `None`.
/// Tries `$` from the right, so a `$` inside a regex value is skipped.
pub(super) fn split_options(line: &str) -> Option<(&str, &str)> {
    line.rmatch_indices('$').find_map(|(i, _)| {
        let opts = &line[i + 1..];
        is_known_option(opts.split(',').next().unwrap_or("")).then(|| (&line[..i], opts))
    })
}

/// `/src/` or `/src/i` (a JavaScript regex literal) -> `(src, case_insensitive)`.
fn regex_literal(v: &str) -> Option<(&str, bool)> {
    let r = v.strip_prefix('/')?;
    let end = r.rfind('/')?;
    let (src, flags) = (&r[..end], &r[end + 1..]);
    (!src.is_empty() && matches!(flags, "" | "i")).then_some((src, flags == "i"))
}

fn build_regex(src: &str, ci: bool) -> Option<Regex> {
    RegexBuilder::new(src).case_insensitive(ci).size_limit(1 << 20).build().ok()
}

/// True for rules the library refuses and this module handles.
pub(super) fn is_rewrite_rule(pat: &str, opts: &str) -> bool {
    let exception = pat.starts_with("@@");
    opts.split(',').any(|o| {
        let (name, val) = o.split_once('=').map_or((o, None), |(n, v)| (n, Some(v)));
        match name {
            "urlskip" | "uritransform" | "urltransform" => val.is_some(),
            "removeparam" => {
                exception
                    || val.is_none_or(|v| {
                        v.is_empty() || regex_literal(v.strip_prefix('~').unwrap_or(v)).is_some()
                    })
            }
            _ => false,
        }
    })
}

enum Step {
    Param(String),
    ParamName(usize),
    Fragment,
    Re(Regex),
    Base64,
    SafeBase64,
    UriComponent,
    Https,
}

enum Action {
    UrlSkip(Vec<Step>),
    Transform { re: Regex, repl: String, global: bool },
    RemoveAll,
    RemoveRe { re: Regex, invert: bool },
    Except,
}

struct Entry {
    /// `to=` entries: `(negated, pattern)`.
    to: Vec<(bool, String)>,
    action: Action,
    /// The original rule line, for the logger.
    rule: String,
}

/// Result of [`UrlRewriter::apply`].
pub(crate) enum Rewrite {
    None,
    /// A `@@...$removeparam` exception matched: no parameter removal at all.
    Excepted,
    Url { url: String, rule: String },
}

#[derive(Default)]
pub(crate) struct UrlRewriter {
    engine: BraveEngine,
    actions: HashMap<String, Vec<Entry>>,
    rules: Vec<String>,
}

impl UrlRewriter {
    pub(crate) fn new(rules: Vec<String>) -> Self {
        let mut actions: HashMap<String, Vec<Entry>> = HashMap::new();
        let mut text = String::new();
        for rule in &rules {
            let Some((ctext, entries)) = parse_rule(rule) else {
                continue;
            };
            if !actions.contains_key(&ctext) {
                text.push_str(&ctext);
                text.push('\n');
            }
            actions.entry(ctext).or_default().extend(entries);
        }
        let mut set = FilterSet::new(true);
        set.add_filter_list(text, ParseOptions::default());
        Self {
            engine: BraveEngine::new_with_filter_set_no_optimize(set),
            actions,
            rules,
        }
    }

    /// The raw rules, as stored in the snapshot cache.
    pub(crate) fn rules(&self) -> &[String] {
        &self.rules
    }

    /// `is_document`: the request is a top-level document (only then `urlskip` applies).
    /// ponytail: the library reports one matching rule per request, so only the rules sharing
    /// that rule's pattern text chain; upgrade by one engine per rule if that ever matters.
    pub(crate) fn apply(&self, req: &BraveRequest, url: &str, is_document: bool) -> Rewrite {
        if self.actions.is_empty() {
            return Rewrite::None;
        }
        let res = self.engine.check_network_request_subset(req, false, true);
        let host = req.hostname.as_str();
        if let Some(raw) = res.exception.and_then(|f| f.raw_line)
            && self
                .actions
                .get(&raw)
                .is_some_and(|es| es.iter().any(|e| to_matches(&e.to, host)))
        {
            return Rewrite::Excepted;
        }
        let Some(entries) = res
            .filter
            .and_then(|f| f.raw_line)
            .and_then(|raw| self.actions.get(&raw))
        else {
            return Rewrite::None;
        };
        let mut cur = url.to_owned();
        let mut rule = None;
        for e in entries.iter().filter(|e| to_matches(&e.to, host)) {
            let next = match &e.action {
                Action::UrlSkip(steps) if is_document => run_steps(&cur, steps),
                Action::Transform { re, repl, global } => transform(&cur, re, repl, *global),
                Action::RemoveAll => filter_query(&cur, |_| false),
                Action::RemoveRe { re, invert } => {
                    filter_query(&cur, |p| re.is_match(p) == *invert)
                }
                _ => None,
            };
            if let Some(n) = next.filter(|n| n != &cur) {
                cur = n;
                rule = Some(e.rule.clone());
            }
        }
        match rule {
            Some(rule) if cur != url => Rewrite::Url { url: cur, rule },
            _ => Rewrite::None,
        }
    }
}

/// Builds the text for the companion engine and the actions of one raw rule.
fn parse_rule(rule: &str) -> Option<(String, Vec<Entry>)> {
    let (pat, opts) = split_options(rule)?;
    let exception = pat.starts_with("@@");
    let mut kept: Vec<&str> = Vec::new();
    let mut specials: Vec<(&str, &str)> = Vec::new();
    let mut to = Vec::new();
    let mut has_type = false;
    for o in opts.split(',') {
        let (name, val) = o.split_once('=').unwrap_or((o, ""));
        match name {
            "urlskip" | "uritransform" | "urltransform" | "removeparam" => specials.push((name, val)),
            "to" => to = val.split('|').filter(|s| !s.is_empty()).map(|s| match s.strip_prefix('~') {
                Some(s) => (true, s.to_ascii_lowercase()),
                None => (false, s.to_ascii_lowercase()),
            }).collect(),
            "reason" => {}
            _ => {
                has_type |= is_type_option(name);
                kept.push(o);
            }
        }
    }
    if specials.is_empty() {
        return None;
    }
    let mut entries = Vec::new();
    for (name, val) in specials {
        let action = if exception {
            (name == "removeparam").then_some(Action::Except)?
        } else {
            match name {
                "urlskip" => Action::UrlSkip(parse_urlskip(val)?),
                "uritransform" | "urltransform" => parse_transform(val)?,
                _ if val.is_empty() => Action::RemoveAll,
                _ => {
                    let (v, invert) = val.strip_prefix('~').map_or((val, false), |v| (v, true));
                    let (src, ci) = regex_literal(v)?;
                    Action::RemoveRe { re: build_regex(src, ci)?, invert }
                }
            }
        };
        entries.push(Entry { to: to.clone(), action, rule: rule.to_owned() });
    }
    if !has_type {
        kept.push("all");
    }
    Some((format!("{pat}${}", kept.join(",")), entries))
}

fn parse_urlskip(v: &str) -> Option<Vec<Step>> {
    let mut steps = Vec::new();
    for tok in v.split_whitespace() {
        steps.push(match tok {
            "-base64" => Step::Base64,
            "-safebase64" => Step::SafeBase64,
            "-uricomponent" => Step::UriComponent,
            "+https" => Step::Https,
            "#" => Step::Fragment,
            // `-blocked` (only when the request would be blocked anyway) and anything unknown.
            _ if tok.starts_with('?') && tok.len() > 1 => Step::Param(tok[1..].to_owned()),
            // ponytail: `&n` counts from 1; no list uses it yet.
            _ if tok.starts_with('&') => Step::ParamName(tok[1..].parse().ok()?),
            _ if tok.starts_with('/') => {
                let (src, ci) = regex_literal(tok)?;
                Step::Re(build_regex(src, ci)?)
            }
            _ => return None,
        });
    }
    (!steps.is_empty()).then_some(steps)
}

/// `/regex/replacement/flags`, `\/` being an escaped slash.
fn parse_transform(v: &str) -> Option<Action> {
    let mut parts = [String::new(), String::new(), String::new()];
    let mut i = 0;
    let mut chars = v.strip_prefix('/')?.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('/') => parts[i].push('/'),
                Some(n) => {
                    parts[i].push('\\');
                    parts[i].push(n);
                }
                None => parts[i].push('\\'),
            },
            '/' => {
                i += 1;
                if i > 2 {
                    return None;
                }
            }
            _ => parts[i].push(c),
        }
    }
    if i != 2 || !parts[2].chars().all(|c| matches!(c, 'i' | 'g')) {
        return None;
    }
    let re = build_regex(&parts[0], parts[2].contains('i'))?;
    Some(Action::Transform {
        re,
        repl: js_replacement(&parts[1]),
        global: parts[2].contains('g'),
    })
}

/// JavaScript `$1` / `$&` to the regex crate's `${1}` / `${0}`.
fn js_replacement(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
        } else if chars.peek().is_some_and(char::is_ascii_digit) {
            out.push_str("${");
            while let Some(d) = chars.next_if(char::is_ascii_digit) {
                out.push(d);
            }
            out.push('}');
        } else if chars.next_if_eq(&'&').is_some() {
            out.push_str("${0}");
        } else {
            chars.next_if_eq(&'$');
            out.push_str("$$");
        }
    }
    out
}

fn to_matches(to: &[(bool, String)], host: &str) -> bool {
    let mut positive = None;
    for (neg, p) in to {
        let m = host_matches_to(p, host);
        if *neg {
            if m {
                return false;
            }
        } else {
            positive = Some(positive.unwrap_or(false) || m);
        }
    }
    positive.unwrap_or(true)
}

fn is_suffix(s: &str) -> bool {
    psl::List.suffix(s.as_bytes()).is_some_and(|x| x.as_bytes() == s.as_bytes())
}

/// `a.com` (host or parent), `www.amazon.*` (any public suffix), `com` (end of the host).
fn host_matches_to(p: &str, host: &str) -> bool {
    if let Some(base) = p.strip_suffix(".*") {
        let mut cand = host;
        loop {
            if cand
                .strip_prefix(base)
                .and_then(|r| r.strip_prefix('.'))
                .is_some_and(|rest| !rest.is_empty() && is_suffix(rest))
            {
                return true;
            }
            match cand.split_once('.') {
                Some((_, parent)) => cand = parent,
                None => return false,
            }
        }
    }
    host_is_or_subdomain(host, p)
}

fn query_of(s: &str) -> Option<url::form_urlencoded::Parse<'_>> {
    let q = s.split_once('?')?.1;
    Some(url::form_urlencoded::parse(q.split('#').next().unwrap_or(q).as_bytes()))
}

fn pct_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Applies the steps in order starting from the address; `None` if any step fails or the
/// result is not a different http(s) address with a host.
fn run_steps(url: &str, steps: &[Step]) -> Option<String> {
    let mut cur = url.to_owned();
    for s in steps {
        cur = match s {
            Step::Param(name) => query_of(&cur)?.find(|(k, _)| k == name)?.1.into_owned(),
            Step::ParamName(n) => query_of(&cur)?.nth(n.checked_sub(1)?)?.0.into_owned(),
            Step::Fragment => cur.split_once('#')?.1.to_owned(),
            Step::Re(re) => re.captures(&cur)?.get(1)?.as_str().to_owned(),
            Step::Base64 => String::from_utf8(STANDARD_NO_PAD.decode(cur.trim_end_matches('=')).ok()?).ok()?,
            Step::SafeBase64 => String::from_utf8(URL_SAFE_NO_PAD.decode(cur.trim_end_matches('=')).ok()?).ok()?,
            Step::UriComponent => pct_decode(&cur)?,
            Step::Https if cur.starts_with("http://") => format!("https://{}", &cur[7..]),
            Step::Https if cur.contains("://") => cur,
            Step::Https => format!("https://{cur}"),
        };
    }
    let cur = cur.trim().to_owned();
    let u = Url::parse(&cur).ok()?;
    (matches!(u.scheme(), "http" | "https") && u.host_str().is_some() && cur != url).then_some(cur)
}

/// Regex replace on everything after the origin; the result must stay on the same origin.
fn transform(url: &str, re: &Regex, repl: &str, global: bool) -> Option<String> {
    let auth = url.find("://")? + 3;
    let end = auth + url[auth..].find(['/', '?', '#']).unwrap_or(url.len() - auth);
    let (origin, tail) = url.split_at(end);
    let new = if global { re.replace_all(tail, repl) } else { re.replace(tail, repl) };
    if new == tail || !(new.is_empty() || new.starts_with(['/', '?', '#'])) {
        return None;
    }
    let out = format!("{origin}{new}");
    (Url::parse(&out).ok()?.origin() == Url::parse(url).ok()?.origin()).then_some(out)
}

/// Keeps the query pairs for which `keep` is true; `None` if nothing was removed.
fn filter_query(url: &str, keep: impl Fn(&str) -> bool) -> Option<String> {
    let (rest, frag) = url.split_once('#').map_or((url, None), |(a, b)| (a, Some(b)));
    let (base, q) = rest.split_once('?')?;
    let pairs: Vec<&str> = q.split('&').collect();
    let kept: Vec<&str> = pairs.iter().copied().filter(|p| keep(p)).collect();
    if kept.len() == pairs.len() {
        return None;
    }
    let mut out = base.to_owned();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(rules: &[&str], url: &str, doc: bool) -> Option<String> {
        let rw = UrlRewriter::new(rules.iter().map(|s| (*s).to_owned()).collect());
        let kind = if doc { "document" } else { "xmlhttprequest" };
        let req = BraveRequest::new(url, "https://page.example/", kind, "get").unwrap();
        match rw.apply(&req, url, doc) {
            Rewrite::Url { url, .. } => Some(url),
            _ => None,
        }
    }

    #[test]
    fn urlskip_steps() {
        let r = "||click.redditmail.com/CL0/$urlskip=/\\/CL0\\/(http.*?)\\/\\d\\/[a-f0-9-]+\\// -uricomponent";
        assert_eq!(
            run(&[r], "https://click.redditmail.com/CL0/https%3A%2F%2Fwww.reddit.com%2Fr%2Fx/1/abc-123/rest", true).as_deref(),
            Some("https://www.reddit.com/r/x")
        );
        // Not for sub-requests.
        assert_eq!(run(&[r], "https://click.redditmail.com/CL0/https%3A%2F%2Fwww.reddit.com%2Fr%2Fx/1/abc-123/rest", false), None);
        let b = "||offerdaily.ir/external^$doc,urlskip=/\\/external\\/(.*)/ -base64";
        assert_eq!(
            run(&[b], "https://offerdaily.ir/external/aHR0cHM6Ly9leGFtcGxlLm9yZy9h", true).as_deref(),
            Some("https://example.org/a")
        );
        let y = "||youtube.com/redirect?*^q=http$urlskip=?q +https";
        assert_eq!(
            run(&[y], "https://www.youtube.com/redirect?event=x&q=http%3A%2F%2Fexample.org%2Fa&v=1", true).as_deref(),
            Some("https://example.org/a")
        );
        // Failing step or `-blocked`: nothing happens.
        assert_eq!(run(&[y], "https://www.youtube.com/redirect?x=1&q=http%3A%2F%2F", true), None);
        let blocked = "||jdoqocy.com/click-*?url=$doc,urlskip=?url -blocked";
        assert_eq!(run(&[blocked], "https://jdoqocy.com/click-1?url=https%3A%2F%2Fa.example%2F", true), None);
    }

    #[test]
    fn uritransform_and_removeparam() {
        let t = "||amazon.com/s/ref=$doc,uritransform=/\\/ref=[^\\/?#]+//";
        assert_eq!(
            run(&[t], "https://www.amazon.com/s/ref=nb_sb?k=x", true).as_deref(),
            Some("https://www.amazon.com/s?k=x")
        );
        let b = "||bhphotovideo.com/c/product/*.html/$doc,uritransform=/\\.html\\/[^?#]+/.html/";
        assert_eq!(
            run(&[b], "https://www.bhphotovideo.com/c/product/123-REG.html/BI/1?a=1", true).as_deref(),
            Some("https://www.bhphotovideo.com/c/product/123-REG.html?a=1")
        );
        let r = "||reddit.com^$doc,removeparam=/web_only=/";
        assert_eq!(
            run(&[r], "https://www.reddit.com/r/x?a=1&web_only=true#f", true).as_deref(),
            Some("https://www.reddit.com/r/x?a=1#f")
        );
        let inv = "||site.example^$doc,removeparam=~/^keep=/";
        assert_eq!(
            run(&[inv], "https://site.example/p?keep=1&x=2", true).as_deref(),
            Some("https://site.example/p?keep=1")
        );
        let all = "||all.example^$doc,removeparam";
        assert_eq!(run(&[all], "https://all.example/p?x=2&y=3", true).as_deref(), Some("https://all.example/p"));
        // Not compilable in Rust (look-ahead): the rule is skipped.
        assert_eq!(run(&["||la.example^$doc,removeparam=/a(?=b)/"], "https://la.example/p?ab=1", true), None);
    }

    #[test]
    fn to_option_and_exception() {
        let rule = "/gp/*/ref=$doc,uritransform=/\\/ref=[^\\/?#]+//,to=www.amazon.*|~www.amazon.fr";
        assert!(run(&[rule], "https://www.amazon.co.uk/gp/x/ref=abc", true).is_some());
        assert!(run(&[rule], "https://www.amazon.fr/gp/x/ref=abc", true).is_none());
        assert!(run(&[rule], "https://www.amazon.evil.com/gp/x/ref=abc", true).is_none());
        assert!(host_matches_to("com", "a.example.com"));
        assert!(!host_matches_to("com", "a.example.org"));
        let rm = "||web.archive.org^$doc,removeparam";
        let ex = "@@||web.archive.org/*/http$removeparam";
        let u = "https://web.archive.org/web/2020/http://a.example/?x=1";
        assert_eq!(run(&[rm], u, true).as_deref(), Some("https://web.archive.org/web/2020/http://a.example/"));
        let rw = UrlRewriter::new(vec![rm.to_owned(), ex.to_owned()]);
        let req = BraveRequest::new(u, "https://page.example/", "document", "get").unwrap();
        assert!(matches!(rw.apply(&req, u, true), Rewrite::Excepted));
    }
}
