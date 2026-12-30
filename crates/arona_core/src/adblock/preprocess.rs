//! Filter list preprocessor: `!#if` conditionals, hosts lines, AdGuard cosmetics and scriptlets,
//! `$popup` / `$responseheader=` / rewrite / whole-page extraction, `$denyallow=`, and host
//! normalization.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::cosmetics::{is_plain_css_selector, is_slow_unindexed_selector};
use super::rewrite::{is_rewrite_rule, split_options};
use crate::url_util::extract_host;

/// What preprocessing pulls out of the lists next to the cleaned text.
#[derive(Default)]
pub(crate) struct Preprocessed {
    pub popup_rules: Vec<String>,
    pub allowlisted_hosts: HashSet<String>,
    pub response_header_rules: Vec<ResponseHeaderRule>,
    /// Raw rules for [`super::rewrite::UrlRewriter`].
    pub rewrite_rules: Vec<String>,
    /// `pattern$document,...` rules for the whole-page engine.
    pub page_rules: Vec<String>,
    /// Subscribed lists: drop generic hiding rules that are slow or not plain CSS, and keep the
    /// rest in `generic_hide` (not in the cleaned text) so `generic_unhide` can filter them.
    pub subscribed: bool,
    /// The current list is trusted, or these are the user's own rules.
    pub trusted: bool,
    pub generic_hide: String,
    /// Selectors of `#@#selector` rules without a site; the library refuses them.
    pub generic_unhide: HashSet<String>,
}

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

/// Writes one scriptlet argument the way the library's `+js(...)` parser reads it back.
fn push_scriptlet_arg(out: &mut String, a: &str) {
    let plain = !a.is_empty()
        && !a.contains(',')
        && a.trim() == a
        && !a.starts_with(['\'', '"', '`']);
    if plain {
        out.push_str(a);
    } else if let Some(q) = ['\'', '"', '`'].into_iter().find(|q| !a.contains(*q)) {
        out.push(q);
        out.push_str(a);
        out.push(q);
    } else {
        // ponytail: an argument holding all three quote characters loses leading/trailing spaces.
        out.push_str(&a.replace(',', "\\,"));
    }
}

/// Translates AdGuard `doms#%#//scriptlet('name', 'arg1', ...)` to uBlock `doms##+js(name, arg1, ...)`,
/// and the exception form `#@%#//scriptlet(` to `#@#+js(`.
pub(crate) fn translate_adguard_scriptlet(line: &str) -> Option<String> {
    let (doms, sep, rest) = if let Some((d, r)) = line.split_once("#%#//scriptlet(") {
        (d, "##", r)
    } else {
        let (d, r) = line.split_once("#@%#//scriptlet(")?;
        (d, "#@#", r)
    };
    let inner = rest.strip_suffix(')')?.trim();
    let mut args: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut quote: Option<char> = None;
    let mut esc = false;
    for ch in inner.chars() {
        if esc {
            cur.push(ch);
            esc = false;
        } else if let Some(q) = quote {
            if ch == '\\' {
                esc = true;
            } else if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
            quoted = true;
        } else if ch == ',' {
            args.push(if quoted { std::mem::take(&mut cur) } else { cur.trim().to_owned() });
            cur.clear();
            quoted = false;
        } else if !(quoted && ch.is_whitespace()) && !(cur.is_empty() && ch.is_whitespace()) {
            cur.push(ch);
        }
    }
    if quoted || !cur.trim().is_empty() {
        args.push(if quoted { cur } else { cur.trim().to_owned() });
    }
    let name = args.first_mut()?;
    for p in ["ubo-", "abp-", "adg-"] {
        if let Some(n) = name.strip_prefix(p) {
            *name = n.to_owned();
            break;
        }
    }
    let mut out = format!("{doms}{sep}+js(");
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        push_scriptlet_arg(&mut out, a);
    }
    out.push(')');
    Some(out)
}

/// AdGuard CSS injection `sites#$#selector { css }` (and the `#@$#` exception, `#$?#`, `#@$?#`)
/// to uBlock `sites##selector[:remove()|:style(css)]`. `None`: not translatable, drop the line.
fn translate_adguard_css(doms: &str, sep: &str, body: &str) -> Option<String> {
    let body = body.trim().strip_suffix('}')?;
    let open = body.rfind('{')?;
    let selector = body[..open].trim();
    let decls = body[open + 1..].trim();
    if selector.is_empty() || decls.is_empty() || selector.starts_with('@') {
        return None;
    }
    let (mut n, mut remove, mut hide) = (0, false, false);
    for d in decls.split(';').map(str::trim).filter(|d| !d.is_empty()) {
        n += 1;
        let (k, v) = d.split_once(':').unwrap_or((d, ""));
        let v = v.trim().trim_end_matches("!important").trim();
        remove |= k.trim().eq_ignore_ascii_case("remove") && v == "true";
        hide |= k.trim().eq_ignore_ascii_case("display") && v == "none";
    }
    Some(if remove {
        format!("{doms}{sep}{selector}:remove()")
    } else if hide && n == 1 {
        format!("{doms}{sep}{selector}")
    } else {
        format!("{doms}{sep}{selector}:style({})", decls.trim_end_matches(';').trim_end())
    })
}

/// Cosmetic separators that start at the first `#` of a line.
const COSMETIC_SEPS: &[&str] = &[
    "##", "#@#", "#?#", "#$#", "#$?#", "#@$#", "#@$?#", "#@?#", "#%#", "#@%#",
];

/// AdGuard-only cosmetics at the first `#` (index `h`) to uBlock syntax. `Some(None)`: drop the
/// line, `None`: already uBlock syntax or not AdGuard.
fn translate_adguard(line: &str, h: usize) -> Option<Option<String>> {
    let (doms, tail) = line.split_at(h);
    let css = |sep: &str, skip: usize| Some(translate_adguard_css(doms, sep, &tail[skip..]));
    match tail.as_bytes().get(1)? {
        b'$' if tail.starts_with("#$?#") => css("##", 4),
        b'$' if tail.starts_with("#$#") => css("##", 3),
        b'@' if tail.starts_with("#@$?#") => css("#@#", 5),
        b'@' if tail.starts_with("#@$#") => css("#@#", 4),
        b'@' if tail.starts_with("#@?#") => Some(Some(format!("{doms}#@#{}", &tail[4..]))),
        b'?' if tail.starts_with("#?#") => Some(Some(format!("{doms}##{}", &tail[3..]))),
        b'%' => translate_adguard_scriptlet(line).map(Some),
        b'@' if tail.starts_with("#@%#") => translate_adguard_scriptlet(line).map(Some),
        _ => None,
    }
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
/// translates AdGuard cosmetics and scriptlets to uBlock syntax, expands `$denyallow=`,
/// extracts `$popup`, `$responseheader=`, rewrite and whole-page rules into `pre`,
/// and collects `@@||host^$document` allowlisted hosts.
pub(crate) fn preprocess_filter_lines<'a>(
    lines: impl IntoIterator<Item = &'a str>,
    capacity_hint: usize,
    pre: &mut Preprocessed,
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
        // Cosmetic rules all have their separator at the first `#`.
        if let Some(h) = line.find('#')
            && COSMETIC_SEPS.iter().any(|s| line[h..].starts_with(s))
        {
            let translated;
            let line = match translate_adguard(line, h) {
                Some(Some(t)) => {
                    translated = t;
                    translated.as_str()
                }
                Some(None) => continue,
                None => line,
            };
            if pre.subscribed && !cosmetic_kept(line, h, pre) {
                continue;
            }
            out.push_str(line);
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
                    pre.allowlisted_hosts.insert(h);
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
                pre.response_header_rules.push(rule);
            }
            continue;
        }
        network_rule(line, &mut out, pre);
    }
    out
}

/// Subscribed lists: whether a cosmetic line stays in the cleaned text. Generic hiding rules go
/// to `pre.generic_hide` (when kept), `#@#selector` without a site to `pre.generic_unhide`.
fn cosmetic_kept(line: &str, h: usize, pre: &mut Preprocessed) -> bool {
    let (doms, tail) = line.split_at(h);
    if !(doms.is_empty() || doms.split(',').all(|d| d.starts_with('~'))) {
        return true;
    }
    if let Some(sel) = tail.strip_prefix("##")
        && !sel.starts_with("+js(")
    {
        if !is_slow_unindexed_selector(sel) && is_plain_css_selector(sel) {
            pre.generic_hide.push_str(line);
            pre.generic_hide.push('\n');
        }
        return false;
    }
    if doms.is_empty()
        && let Some(sel) = tail.strip_prefix("#@#")
        && !sel.starts_with("+js(")
    {
        pre.generic_unhide.insert(sel.to_owned());
        return false;
    }
    true
}

/// `line` without the options for which `drop(name)` is true (`$` removed when none are left).
fn without_options(pat: &str, opts: &str, drop: impl Fn(&str) -> bool) -> String {
    let mut s = String::with_capacity(pat.len() + opts.len() + 1);
    s.push_str(pat);
    let mut first = true;
    for o in opts.split(',') {
        if drop(o.split_once('=').map_or(o, |(n, _)| n)) {
            continue;
        }
        s.push(if first { '$' } else { ',' });
        s.push_str(o);
        first = false;
    }
    s
}

/// `*$script,denyallow=a.com|b.com,domain=x.com` -> the rule without `denyallow` plus one
/// exception per host with the other options. ponytail: the exception also frees those hosts
/// from other rules on that site; upgrade by matching the hosts inside the rule if that matters.
fn expand_denyallow(pat: &str, opts: &str) -> Option<Vec<String>> {
    let hosts: Vec<String> = opts
        .split(',')
        .filter_map(|o| o.strip_prefix("denyallow="))
        .flat_map(|v| v.split('|'))
        .filter(|h| !h.is_empty() && !h.starts_with('~'))
        .map(str::to_ascii_lowercase)
        .collect();
    let base = without_options(pat, opts, |n| n == "denyallow");
    // `*$denyallow=x` alone would block everything.
    if hosts.is_empty() || base.len() == pat.len() {
        return None;
    }
    let ex_opts = without_options("", opts, |n| matches!(n, "denyallow" | "important"));
    let mut v = vec![base];
    v.extend(hosts.iter().map(|h| format!("@@||{h}^{ex_opts}")));
    Some(v)
}

/// Option names that keep a rule out of the whole-page engine.
fn is_special_option(n: &str) -> bool {
    matches!(
        n,
        "csp" | "removeparam" | "urlskip" | "uritransform" | "urltransform" | "to" | "replace"
            | "permissions" | "header" | "generichide" | "ghide" | "elemhide" | "ehide"
            | "specifichide" | "shide" | "inline-script" | "inline-font" | "redirect"
            | "redirect-rule" | "rewrite" | "denyallow"
    )
}

/// Network rule: `$denyallow=`, small option fixes, rewrite / `$popup` / whole-page extraction.
fn network_rule(line: &str, out: &mut String, pre: &mut Preprocessed) {
    let Some((pat, opts)) = split_options(line) else {
        out.push_str(line);
        out.push('\n');
        return;
    };
    let (mut popup, mut page, mut special, mut denyallow, mut reason, mut csp, mut doc) =
        (false, false, false, false, false, false, false);
    for o in opts.split(',') {
        let n = o.split_once('=').map_or(o, |(n, _)| n);
        popup |= n.eq_ignore_ascii_case("popup") || n.eq_ignore_ascii_case("popunder");
        match n {
            "doc" | "document" => (doc, page) = (true, true),
            "all" => page = true,
            "denyallow" => denyallow = true,
            "reason" => reason = true,
            "csp" => csp = true,
            _ => {}
        }
        special |= is_special_option(n);
    }
    let rebuilt = if denyallow && !pat.starts_with("@@") {
        if let Some(lines) = expand_denyallow(pat, opts) {
            for l in lines {
                network_rule(&l, out, pre);
            }
        }
        return;
    } else if reason || (csp && doc) {
        // `reason=` is only a label; the library refuses `csp` together with `doc`.
        Some(without_options(pat, opts, |n| {
            n == "reason" || (csp && matches!(n, "doc" | "document"))
        }))
    } else {
        None
    };
    if let Some(l) = rebuilt {
        return network_rule(&l, out, pre);
    }
    if is_rewrite_rule(pat, opts) {
        // Sending the user to another address is for trusted lists only, as in uBlock Origin.
        let moves = |o: &str| ["urlskip=", "uritransform=", "urltransform="].iter().any(|n| o.starts_with(n));
        if pre.trusted || !opts.split(',').any(moves) {
            pre.rewrite_rules.push(line.to_owned());
        }
        return;
    }
    let is_popup = |n: &str| n.eq_ignore_ascii_case("popup") || n.eq_ignore_ascii_case("popunder");
    if page && !special {
        let rest = without_options("", opts, |n| {
            is_popup(n) || matches!(n, "doc" | "document" | "all")
        });
        pre.page_rules.push(if rest.is_empty() {
            format!("{pat}$document")
        } else {
            format!("{pat}$document,{}", &rest[1..])
        });
    }
    if popup {
        // The popup engine only sees popups, and `doc` would keep the rule from matching them.
        pre.popup_rules
            .push(without_options(pat, opts, |n| is_popup(n) || matches!(n, "doc" | "document")));
        return;
    }
    out.push_str(line);
    out.push('\n');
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

pub(super) fn host_is_or_subdomain(host: &str, domain: &str) -> bool {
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
    use super::{Preprocessed, preprocess_filter_lines, translate_adguard_scriptlet};

    #[test]
    fn document_allowlist_rejects_bare_public_suffixes() {
        let mut pre = Preprocessed::default();
        let _ = preprocess_filter_lines(
            [
                "@@||co.uk^$document",
                "@@||github.io^$document",
                "@@||example.co.uk^$document",
                "@@||site.example^$document",
            ],
            128,
            &mut pre,
        );
        let allowlisted_hosts = pre.allowlisted_hosts;
        assert!(!allowlisted_hosts.contains("co.uk"));
        assert!(!allowlisted_hosts.contains("github.io"));
        assert!(allowlisted_hosts.contains("example.co.uk"));
        assert!(allowlisted_hosts.contains("site.example"));
    }
    fn pre(lines: &[&str]) -> (String, Preprocessed) {
        let mut pre = Preprocessed::default();
        let out = preprocess_filter_lines(lines.iter().copied(), 256, &mut pre);
        (out, pre)
    }

    #[test]
    fn adguard_css_injection_translates() {
        let (out, _) = pre(&[
            "a.com#$#.x { display: none !important; }",
            "a.com,b.com#$?#.y { remove: true; }",
            "a.com#$#.z { height: 1px !important; width: 2px; }",
            "a.com#$#@media print { .q { color: red } }",
            "a.com#@$#.z { height: 1px }",
            "a.com#@$?#.x { display: none }",
            "#$#body { overflow: auto !important; }",
            "a.com#?#.p:has-text(x)",
            "a.com#@?#.p:has-text(x)",
        ]);
        assert_eq!(
            out,
            "a.com##.x\na.com,b.com##.y:remove()\na.com##.z:style(height: 1px !important; width: 2px)\n\
             a.com#@#.z:style(height: 1px)\na.com#@#.x\n##body:style(overflow: auto !important)\n\
             a.com##.p:has-text(x)\na.com#@#.p:has-text(x)\n"
        );
    }

    #[test]
    fn adguard_scriptlet_arguments_survive() {
        let t = |l| translate_adguard_scriptlet(l).unwrap();
        assert_eq!(
            t("a.com#%#//scriptlet('ubo-set', 'x,y', \"it's\", '', ' sp ', 'plain')"),
            "a.com##+js(set, 'x,y', it's, '', ' sp ', plain)"
        );
        assert_eq!(t("a.com#@%#//scriptlet('abp-foo', '')"), "a.com#@#+js(foo, '')");
        assert_eq!(t("#%#//scriptlet('adg-x')"), "##+js(x)");
    }

    #[test]
    fn denyallow_options_and_whole_page_rules() {
        let (out, pre) = pre(&[
            "*$script,3p,denyallow=a.com|b.com,important,domain=x.com",
            "||s.example^$doc,reason=tracker",
            "||c.example^$doc,csp=sandbox",
            "||p.example^$popup,3p,denyallow=a.com",
            "@@||s.example^$all,badfilter",
            "||t.example^$doc,to=a.com",
            "||u.example^$all,important",
        ]);
        assert!(out.starts_with(
            "*$script,3p,important,domain=x.com\n@@||a.com^$script,3p,domain=x.com\n@@||b.com^$script,3p,domain=x.com\n"
        ));
        assert!(out.contains("||s.example^$doc\n"));
        assert!(out.contains("||c.example^$csp=sandbox\n"));
        assert_eq!(pre.popup_rules, ["||p.example^$3p", "@@||a.com^$3p"]);
        assert_eq!(
            pre.page_rules,
            [
                "||s.example^$document",
                "@@||s.example^$document,badfilter",
                "||u.example^$document,important",
            ]
        );
    }

    #[test]
    fn subscribed_generic_hiding_filter() {
        let mut pre = Preprocessed { subscribed: true, ..Default::default() };
        let out = preprocess_filter_lines(
            [
                "##.ok",
                "##div[class*=ad]",
                "~a.com##.x:has-text(y)",
                "##+js(set, a, 1)",
                "a.com##div[class*=ad]",
                "#@#.gone",
                "a.com#@#.gone",
            ],
            64,
            &mut pre,
        );
        assert_eq!(pre.generic_hide, "##.ok\n");
        assert_eq!(out, "##+js(set, a, 1)\na.com##div[class*=ad]\na.com#@#.gone\n");
        assert!(pre.generic_unhide.contains(".gone"));
    }
}
