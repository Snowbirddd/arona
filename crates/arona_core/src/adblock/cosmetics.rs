//! Cosmetic CSS, generic class/id hiding, scriptlet injection, and procedural cosmetic compiler.

use std::collections::HashSet;

use super::base::{CompiledBase, DEFAULT_COSMETIC_SELECTORS};
use super::overlay::CompiledOverlay;
use super::preprocess::host_matches_set;
use super::preprocess::normalize_host;
use crate::url_util::extract_host;

fn is_url_allowlisted(url: &str, base: &CompiledBase, overlay: &CompiledOverlay) -> bool {
    let Some(host) = extract_host(url) else {
        return false;
    };
    let norm = normalize_host(&host);
    !norm.is_empty()
        && (host_matches_set(&norm, &overlay.allowlisted_hosts)
            || host_matches_set(&norm, &base.allowlisted_hosts))
}

/// One script rule: `[selector text, action, action argument]`.
type Rule = (String, &'static str, String);

/// Returns `(cosmetic_css, scriptlet_js, generichide)` from Brave's `url_cosmetic_resources`
/// across both `base` and `overlay`. `generichide` is `true` when generic cosmetic hiding
/// should not run (disabled, non-web URL, allowlisted, or `$generichide`).
pub(crate) fn cosmetic_and_scriptlets_with_generichide(
    base: &CompiledBase,
    overlay: &CompiledOverlay,
    url: &str,
) -> (String, String, bool) {
    if !overlay.enabled {
        return (String::new(), String::new(), true);
    }
    let trimmed = url.trim();
    if !crate::url_util::is_web_url(trimmed) || is_url_allowlisted(trimmed, base, overlay) {
        return (String::new(), String::new(), true);
    }

    let base_res = base.engine.url_cosmetic_resources(trimmed);
    let overlay_res = overlay.engine.url_cosmetic_resources(trimmed);
    let any_generichide = base_res.generichide || overlay_res.generichide;
    let generichide = !overlay.cosmetic_filtering || any_generichide;

    let mut css = String::new();
    let mut rules: Vec<Rule> = Vec::new();
    if overlay.cosmetic_filtering {
        // Site rules only: the generic ones never reach the engine (see preprocess).
        let all: Vec<&str> = base_res
            .hide_selectors
            .iter()
            .map(String::as_str)
            .filter(|s| !overlay_res.exceptions.contains(*s))
            .chain(overlay_res.hide_selectors.iter().map(String::as_str))
            .collect();
        let mut selectors: Vec<&str> = all
            .iter()
            .copied()
            .filter(|s| is_plain_css_selector(s))
            .collect();
        rules.extend(all.iter().filter_map(|s| extended_rule(s)));
        // Attribute-based default selectors cannot be matched by `hidden_class_id_selectors`;
        // emit them at document_start (~180 B) unless `$generichide` or `#@#` exempts them.
        if !any_generichide && base.builtin {
            for &sel in DEFAULT_COSMETIC_SELECTORS {
                if sel.contains('[')
                    && !base_res.exceptions.contains(sel)
                    && !overlay_res.exceptions.contains(sel)
                {
                    selectors.push(sel);
                }
            }
        }
        selectors.sort_unstable();
        selectors.dedup();
        css = format_hiding_css(&selectors);
        let (mut style_css, proc_rules) = procedural_rules(
            base_res
                .procedural_actions
                .iter()
                .chain(overlay_res.procedural_actions.iter())
                .map(String::as_str),
        );
        rules.extend(proc_rules);
        style_css.sort_unstable();
        style_css.dedup();
        for rule in style_css {
            if !css.is_empty() {
                css.push('\n');
            }
            css.push_str(&rule);
        }
    }

    let mut script = base_res.injected_script;
    if !overlay_res.injected_script.is_empty() {
        if !script.is_empty() {
            script.push('\n');
        }
        script.push_str(&overlay_res.injected_script);
    }

    rules.sort_unstable();
    rules.dedup();
    if !rules.is_empty() {
        if !script.is_empty() {
            script.push('\n');
        }
        script.push_str(&compile_procedural_cosmetics_js(&rules));
    }

    (css, script, generichide)
}

/// Returns `true` iff cosmetic filtering is enabled, `url` is HTTP(S), its host is not
/// allowlisted, and `$generichide` does not exempt `url`.
pub(crate) fn should_run_generic_cosmetics(
    base: &CompiledBase,
    overlay: &CompiledOverlay,
    url: &str,
) -> bool {
    if !overlay.enabled || !overlay.cosmetic_filtering {
        return false;
    }
    let trimmed = url.trim();
    if !crate::url_util::is_web_url(trimmed) || is_url_allowlisted(trimmed, base, overlay) {
        return false;
    }
    !base.engine.url_cosmetic_resources(trimmed).generichide
        && !overlay.engine.url_cosmetic_resources(trimmed).generichide
}

/// Returns on-demand generic cosmetic hiding CSS for the given DOM `classes` and `ids` on
/// `url`, honoring `$generichide` and hostname exceptions (`#@#` / `~domain##`).
pub(crate) fn generic_cosmetic_css_for_classes_ids(
    base: &CompiledBase,
    overlay: &CompiledOverlay,
    url: &str,
    classes: &[String],
    ids: &[String],
) -> String {
    if classes.is_empty() && ids.is_empty() {
        return String::new();
    }
    generic_cosmetic_exceptions(base, overlay, url)
        .map(|ex| generic_cosmetic_css_with_exceptions(base, overlay, classes, ids, &ex))
        .unwrap_or_default()
}

/// The per-URL half of [`generic_cosmetic_css_for_classes_ids`]: merged `#@#` exceptions for
/// `url`, or `None` when generic hiding must not run there. Callers cache it per page so
/// each DOM batch skips the `url_cosmetic_resources` lookups.
pub(crate) fn generic_cosmetic_exceptions(
    base: &CompiledBase,
    overlay: &CompiledOverlay,
    url: &str,
) -> Option<HashSet<String>> {
    if !overlay.enabled || !overlay.cosmetic_filtering {
        return None;
    }
    let trimmed = url.trim();
    if !crate::url_util::is_web_url(trimmed) || is_url_allowlisted(trimmed, base, overlay) {
        return None;
    }
    let base_res = base.engine.url_cosmetic_resources(trimmed);
    let overlay_res = overlay.engine.url_cosmetic_resources(trimmed);
    if base_res.generichide || overlay_res.generichide {
        return None;
    }
    let mut exceptions = base_res.exceptions;
    exceptions.extend(overlay_res.exceptions);
    Some(exceptions)
}

/// Generic hiding CSS for `classes`/`ids` given exceptions from [`generic_cosmetic_exceptions`].
pub(crate) fn generic_cosmetic_css_with_exceptions(
    base: &CompiledBase,
    overlay: &CompiledOverlay,
    classes: &[String],
    ids: &[String],
    exceptions: &HashSet<String>,
) -> String {
    if classes.is_empty() && ids.is_empty() {
        return String::new();
    }
    let mut matched = base
        .engine
        .hidden_class_id_selectors(classes, ids, exceptions);
    matched.extend(
        overlay
            .engine
            .hidden_class_id_selectors(classes, ids, exceptions),
    );
    let mut refs: Vec<&str> = matched
        .iter()
        .map(String::as_str)
        .filter(|s| is_plain_css_selector(s))
        .collect();
    refs.sort_unstable();
    refs.dedup();
    format_hiding_css(&refs)
}

/// Operators the browser cannot run natively; the script runtime handles them.
const EXTENDED: &[&str] = &[
    ":-abp-",
    ":has-text(",
    ":upward(",
    ":nth-ancestor(",
    ":style(",
    ":remove(",
    ":remove-attr(",
    ":remove-class(",
    ":matches-attr(",
    ":matches-css",
    ":matches-path(",
    ":matches-media(",
    ":matches-prop(",
    ":matches-property(",
    ":min-text-length(",
    ":xpath(",
    ":contains(",
    ":if(",
    ":if-not(",
    ":others(",
    ":watch-attr(",
    ":shadow(",
];

fn has_extended(s: &str) -> bool {
    EXTENDED.iter().any(|tok| s.contains(tok))
}

/// Returns `true` if `sel` is a plain CSS selector suitable for a `<style>` sheet
/// (rejecting uBO HTML filters `^...`, scriptlets `+js(...)`, procedural/extended
/// pseudo-classes, and brace injection).
pub(super) fn is_plain_css_selector(sel: &str) -> bool {
    let s = sel.trim();
    !s.is_empty()
        && !s.starts_with('^')
        && !s.starts_with("+js(")
        && !s.contains('{')
        && !s.contains('}')
        && !has_extended(s)
}

/// Rejects unindexed substring-attribute and `:has(...)` selectors. Only meant for rules
/// that apply to every site; site rules keep them.
pub(super) fn is_slow_unindexed_selector(sel: &str) -> bool {
    const SLOW: &[&str] = &[
        ":has(",
        "[class^=",
        "[class$=",
        "[class*=",
        "[id^=",
        "[id$=",
        "[id*=",
        "[style=",
        "[style^=",
        "[style$=",
        "[style*=",
    ];
    SLOW.iter().any(|tok| sel.contains(tok))
}

/// CSS from list rules must not load resources or break out of its rule.
fn unsafe_style(decls: &str) -> bool {
    let l = decls.to_ascii_lowercase();
    l.contains('\\')
        || ["url(", "image-set(", "@import", "expression(", "/*", "{", "}", "<"]
            .iter()
            .any(|t| l.contains(t))
}

/// `true` if a `:style(...)` inside the selector text carries unsafe declarations.
fn style_tail_unsafe(text: &str) -> bool {
    let l = text.to_ascii_lowercase();
    l.find(":style(").is_some_and(|i| unsafe_style(&l[i..]))
}

/// A selector with extended operators, as a "hide" script rule (None if unusable or unsafe).
fn extended_rule(sel: &str) -> Option<Rule> {
    let s = sel.trim();
    let usable = !s.is_empty() && !s.starts_with('^') && !s.starts_with("+js(");
    (usable && has_extended(s) && !style_tail_unsafe(s)).then(|| (s.to_string(), "hide", String::new()))
}

/// `a:b;c:d` as `a:b!important;c:d!important`, or `None` if empty or it could unbalance the sheet.
fn style_decls(arg: &str) -> Option<String> {
    let balanced = |o: char, c: char| arg.matches(o).count() == arg.matches(c).count();
    if !balanced('(', ')') || arg.matches('"').count() % 2 != 0 || arg.matches('\'').count() % 2 != 0
    {
        return None;
    }
    let decls: Vec<String> = arg
        .split(';')
        .filter_map(|d| {
            let (k, v) = d.split_once(':')?;
            let (k, mut v) = (k.trim(), v.trim());
            if v.to_ascii_lowercase().ends_with("!important") {
                v = v[..v.len() - 10].trim_end();
            }
            let ok = !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            (ok && !v.is_empty()).then(|| format!("{k}:{v}!important"))
        })
        .collect();
    (!decls.is_empty()).then(|| decls.join(";"))
}

/// Parses one `procedural_actions` JSON entry into (selector text, action, argument).
/// The crate's `css-validation` feature is off, so the selector list is one css-selector.
fn parse_procedural(raw: &str) -> Option<Rule> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    let mut sel = String::new();
    for part in v.get("selector")?.as_array()? {
        let arg = part.get("arg").and_then(|a| a.as_str()).unwrap_or("");
        match part.get("type").and_then(|t| t.as_str()) {
            None | Some("css-selector") => sel.push_str(arg),
            Some(t) => sel.push_str(&format!(":{t}({arg})")),
        }
    }
    let Some(action) = v.get("action").filter(|a| !a.is_null()) else {
        return Some((sel, "hide", String::new()));
    };
    let kind = match action.get("type")?.as_str()? {
        "remove" => "remove",
        "style" => "style",
        "remove-attr" => "remove-attr",
        "remove-class" => "remove-class",
        _ => return None,
    };
    let arg = action.get("arg").and_then(|a| a.as_str()).unwrap_or("");
    Some((sel, kind, arg.to_string()))
}

/// Splits `procedural_actions` into CSS rules (plain selector + `:style()`) and script rules.
fn procedural_rules<'a>(raws: impl Iterator<Item = &'a str>) -> (Vec<String>, Vec<Rule>) {
    let (mut css, mut js) = (Vec::new(), Vec::new());
    for raw in raws {
        let Some((sel, action, arg)) = parse_procedural(raw) else {
            continue;
        };
        let s = sel.trim();
        if s.is_empty() || style_tail_unsafe(s) {
            continue;
        }
        if action == "style" {
            if unsafe_style(&arg) {
                continue;
            }
            if is_plain_css_selector(s) {
                if let Some(decls) = style_decls(&arg) {
                    css.push(format!("{s}{{{decls}}}"));
                }
                continue;
            }
        }
        js.push((s.to_string(), action, arg));
    }
    (css, js)
}

/// Formats element-hiding selectors as one rule per selector so Blink's `RuleSet` indexes
/// every `#id`, `.class`, and tag in O(1) hash buckets (instead of forcing `:is(...)` into the
/// universal `*` bucket) while keeping each invalid selector isolated to its own rule.
fn format_hiding_css(selectors: &[&str]) -> String {
    if selectors.is_empty() {
        return String::new();
    }
    const DECL: &str = "{display:none!important}";
    let mut out = String::with_capacity(selectors.len() * 64);
    for (i, &s) in selectors.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(s);
        out.push_str(DECL);
    }
    out
}

/// Bundles the rules (`[selector, action, arg]`) with the procedural runtime. The JSON is
/// escaped so no rule text can end the script or the string it sits in.
fn compile_procedural_cosmetics_js(rules: &[Rule]) -> String {
    const RUNTIME: &str = include_str!("procedural.js");
    let json = serde_json::to_string(rules)
        .unwrap_or_else(|_| "[]".into())
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    format!("({RUNTIME})({json});")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(raw: &str) -> (Vec<String>, Vec<Rule>) {
        procedural_rules(std::iter::once(raw))
    }

    #[test]
    fn extended_selector_goes_to_script_not_css() {
        let s = "div.post:has-text(Sponsored)";
        assert!(!is_plain_css_selector(s));
        let r = extended_rule(s).unwrap();
        assert_eq!((r.0.as_str(), r.1), (s, "hide"));
        assert!(extended_rule("div.post").is_none());
    }

    #[test]
    fn style_on_plain_selector_becomes_css() {
        let raw = r#"{"selector":[{"type":"css-selector","arg":"div.ad"}],"action":{"type":"style","arg":"color: red; margin:0 !important"}}"#;
        let (css, js) = proc(raw);
        assert_eq!(css, vec!["div.ad{color:red!important;margin:0!important}"]);
        assert!(js.is_empty());
    }

    #[test]
    fn extended_style_goes_to_script() {
        let raw = r#"{"selector":[{"type":"css-selector","arg":"div:has-text(x)"}],"action":{"type":"style","arg":"color:red"}}"#;
        let (css, js) = proc(raw);
        assert!(css.is_empty());
        assert_eq!(js, vec![("div:has-text(x)".to_string(), "style", "color:red".to_string())]);
    }

    #[test]
    fn unsafe_style_is_refused() {
        for bad in ["background:url(x)", "a:b}x{c:d", "content:'\\41'", "a:IMAGE-SET(x)", "a:b/*", "a:<b"] {
            let raw = serde_json::json!({
                "selector": [{"type": "css-selector", "arg": "div.ad"}],
                "action": {"type": "style", "arg": bad}
            })
            .to_string();
            let (css, js) = proc(&raw);
            assert!(css.is_empty() && js.is_empty(), "{bad}");
            let raw = raw.replace("div.ad", "div:has-text(x)");
            let (css, js) = proc(&raw);
            assert!(css.is_empty() && js.is_empty(), "{bad}");
        }
        assert!(extended_rule("a:has-text(x):style(background:url(x))").is_none());
    }

    #[test]
    fn slow_site_rule_is_kept_in_css() {
        let s = r#"div[class^="ad-"]:has(a)"#;
        assert!(is_plain_css_selector(s));
        assert!(is_slow_unindexed_selector(s));
        assert!(extended_rule(s).is_none());
    }

    #[test]
    fn quotes_and_script_end_stay_safe() {
        let rules = vec![(
            "a:has-text(\"</script><!--\u{2028}\u{2029}\\\")".to_string(),
            "hide",
            String::new(),
        )];
        let js = compile_procedural_cosmetics_js(&rules);
        assert!(!js.contains("</script") && !js.contains("<!--"));
        assert!(!js.contains('\u{2028}') && !js.contains('\u{2029}'));
        assert!(js.contains("\\u003c/script>"));
    }
}
