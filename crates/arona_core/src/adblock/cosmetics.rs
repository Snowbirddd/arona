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

    let css = if !overlay.cosmetic_filtering {
        String::new()
    } else {
        let mut selectors: Vec<&str> = base_res
            .hide_selectors
            .iter()
            .map(String::as_str)
            .filter(|s| {
                !overlay_res.exceptions.contains(*s)
                    && is_plain_css_selector(s)
                    && !is_slow_unindexed_selector(s)
            })
            .chain(
                overlay_res
                    .hide_selectors
                    .iter()
                    .map(String::as_str)
                    .filter(|s| is_plain_css_selector(s)),
            )
            .collect();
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
        format_hiding_css(&selectors)
    };

    let mut script = base_res.injected_script;
    if !overlay_res.injected_script.is_empty() {
        if !script.is_empty() {
            script.push('\n');
        }
        script.push_str(&overlay_res.injected_script);
    }

    if overlay.cosmetic_filtering
        && (!base_res.procedural_actions.is_empty() || !overlay_res.procedural_actions.is_empty())
    {
        let mut combined_actions: HashSet<String> = base_res.procedural_actions;
        combined_actions.extend(overlay_res.procedural_actions);
        let proc_js = compile_procedural_cosmetics_js(&combined_actions);
        if !proc_js.is_empty() {
            if !script.is_empty() {
                script.push('\n');
            }
            script.push_str(&proc_js);
        }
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

/// Returns `true` if `sel` is a plain CSS selector suitable for a `<style>` sheet
/// (rejecting uBO HTML filters `^...`, scriptlets `+js(...)`, procedural/extended
/// pseudo-classes, and brace injection).
fn is_plain_css_selector(sel: &str) -> bool {
    let s = sel.trim();
    if s.is_empty()
        || s.starts_with('^')
        || s.starts_with("+js(")
        || s.contains('{')
        || s.contains('}')
    {
        return false;
    }
    const EXTENDED: &[&str] = &[
        ":-abp-",
        ":has-text(",
        ":upward(",
        ":style(",
        ":remove(",
        ":remove-attr(",
        ":remove-class(",
        ":matches-attr(",
        ":matches-css",
        ":matches-path(",
        ":matches-media(",
        ":matches-prop(",
        ":min-text-length(",
        ":xpath(",
        ":contains(",
        ":if(",
        ":if-not(",
        ":others(",
        ":watch-attr(",
        ":shadow(",
    ];
    !EXTENDED.iter().any(|tok| s.contains(tok))
}

/// Rejects generic unindexed substring-attribute and `:has(...)` selectors that `adblock-rust`
/// emits on every URL (causing heavy style recalc on animations/hover with near-zero hit rates).
fn is_slow_unindexed_selector(sel: &str) -> bool {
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

/// Compiles Brave / uBlock Origin JSON-encoded `procedural_actions` (`:has-text()`,
/// `:upward()`, `:style()`, `:remove()`, `:remove-attr()`, `:remove-class()`,
/// `:matches-attr()`, `:matches-path()`, `:min-text-length()`, `:xpath()`) into a
/// compact, throttled MutationObserver runtime.
fn compile_procedural_cosmetics_js(actions: &HashSet<String>) -> String {
    let mut items: Vec<String> = actions
        .iter()
        .filter_map(|raw| {
            serde_json::from_str::<serde::de::IgnoredAny>(raw).ok()?;
            Some(raw.clone())
        })
        .collect();
    if items.is_empty() {
        return String::new();
    }
    items.sort_unstable();
    let json_array = format!("[{}]", items.join(","));
    format!(
        r#"(() => {{
  'use strict';
  const rules = {json_array};
  if (!rules.length) return;
  const reCache = new Map();
  const toRe = (s) => {{
    if (typeof s !== 'string') return null;
    if (reCache.has(s)) return reCache.get(s);
    let re = null;
    if (s.startsWith('/') && s.lastIndexOf('/') > 0) {{
      const i = s.lastIndexOf('/');
      try {{ re = new RegExp(s.slice(1, i), s.slice(i + 1)); }} catch (_) {{}}
    }}
    reCache.set(s, re);
    return re;
  }};
  const testRe = (re, hay) => {{
    if (re.global || re.sticky) re.lastIndex = 0;
    return re.test(hay);
  }};
  const matchStr = (hay, needle) => {{
    const re = toRe(needle);
    return re ? testRe(re, hay) : hay.includes(needle);
  }};
  const applyOp = (els, op) => {{
    const t = op.type, a = op.arg || '';
    if (t === 'css-selector') {{
      const out = [];
      for (const el of els) {{
        try {{
          if (el === document) out.push(...document.querySelectorAll(a));
          else if (el.matches && el.matches(a)) out.push(el);
          else if (el.querySelectorAll) out.push(...el.querySelectorAll(a));
        }} catch (_) {{}}
      }}
      return out;
    }}
    if (t === 'has-text') {{
      const re = toRe(a);
      return re
        ? els.filter((el) => testRe(re, el.textContent || ''))
        : els.filter((el) => (el.textContent || '').includes(a));
    }}
    if (t === 'min-text-length') {{
      const n = parseInt(a, 10) || 0;
      return els.filter((el) => (el.textContent || '').trim().length >= n);
    }}
    if (t === 'matches-path') return matchStr(location.pathname + location.search, a) ? els : [];
    if (t === 'matches-attr') {{
      const eq = a.indexOf('=');
      const name = eq >= 0 ? a.slice(0, eq).replace(/^"|"$/g, '') : a.replace(/^"|"$/g, '');
      const val = eq >= 0 ? a.slice(eq + 1).replace(/^"|"$/g, '') : null;
      const re = val === null ? null : toRe(val);
      return els.filter((el) => el.hasAttribute && el.hasAttribute(name) && (val === null || (re ? testRe(re, el.getAttribute(name) || '') : (el.getAttribute(name) || '').includes(val))));
    }}
    if (t === 'upward') {{
      const n = /^\d+$/.test(a) ? parseInt(a, 10) : 0;
      const out = [];
      for (let el of els) {{
        if (n > 0) {{
          for (let i = 0; i < n && el; i++) el = el.parentElement;
          if (el) out.push(el);
        }} else if (el.closest) {{
          const c = el.closest(a);
          if (c) out.push(c);
        }}
      }}
      return out;
    }}
    if (t === 'xpath') {{
      const out = [];
      for (const el of els) {{
        try {{
          const snap = document.evaluate(a, el, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);
          for (let i = 0; i < snap.snapshotLength; i++) {{
            const node = snap.snapshotItem(i);
            if (node && node.nodeType === 1) out.push(node);
          }}
        }} catch (_) {{}}
      }}
      return out;
    }}
    return els;
  }};
  const applyAction = (el, act) => {{
    if (!act) {{ el.style.setProperty('display', 'none', 'important'); return; }}
    if (act.type === 'remove') {{ el.remove(); return; }}
    if (act.type === 'style' && act.arg) {{
      for (const decl of act.arg.split(';')) {{
        const i = decl.indexOf(':');
        if (i > 0) el.style.setProperty(decl.slice(0, i).trim(), decl.slice(i + 1).replace(/!important/gi, '').trim(), 'important');
      }}
    }} else if (act.type === 'remove-attr' && act.arg) {{
      el.removeAttribute(act.arg);
    }} else if (act.type === 'remove-class' && act.arg) {{
      el.classList.remove(act.arg);
    }}
  }};
  let scheduled = false;
  let pendingWhileHidden = false;
  const run = () => {{
    scheduled = false;
    if (!document.documentElement) return;
    for (const r of rules) {{
      if (!r || !Array.isArray(r.selector)) continue;
      try {{
        let els = [document];
        for (const op of r.selector) {{
          els = applyOp(els, op);
          if (!els.length) break;
        }}
        for (const el of els) {{
          if (el && el !== document) applyAction(el, r.action);
        }}
      }} catch (_) {{}}
    }}
  }};
  const rIC = window.requestIdleCallback
    ? (fn) => window.requestIdleCallback(fn, {{ timeout: 300 }})
    : (fn) => setTimeout(fn, 250);
  const kick = () => {{
    if (document.hidden) {{ pendingWhileHidden = true; return; }}
    if (!scheduled) {{
      scheduled = true;
      rIC(() => {{
        if (document.hidden) {{ scheduled = false; pendingWhileHidden = true; return; }}
        run();
      }});
    }}
  }};
  const start = () => {{
    run();
    if (document.documentElement) {{
      new MutationObserver(kick).observe(document.documentElement, {{ childList: true, subtree: true }});
      document.addEventListener('visibilitychange', () => {{
        if (!document.hidden && pendingWhileHidden) {{
          pendingWhileHidden = false;
          kick();
        }}
      }});
    }}
  }};
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, {{ once: true }});
  else start();
}})();"#
    )
}
