//! Core Brave / uBlock Origin compatible scriptlet and redirect resources.

use adblock::resources::{MimeType, PermissionMask, Resource, ResourceType};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

/// Scriptlets that write page state; only the user's own rules and uBlock Origin's own lists may use them.
pub(crate) const TRUSTED_PERMISSION: PermissionMask = PermissionMask::from_bits(1);

fn mime_resource(name: &str, aliases: &[&str], mime: MimeType, bytes: &[u8]) -> Resource {
    Resource {
        name: name.to_owned(),
        aliases: aliases.iter().map(|s| (*s).to_owned()).collect(),
        kind: ResourceType::Mime(mime),
        content: BASE64.encode(bytes),
        dependencies: Vec::new(),
        permission: PermissionMask::default(),
    }
}

/// Splits a `scriptlets*.js` file into resources. A block starts at a `//# name alias...` line and may
/// have `//# deps a.fn b.fn` and `//# trusted` lines. Blank lines, comment-only lines and indentation are
/// dropped from the body, so the injected bundle stays small. Each body is a plain `function name(...)`,
/// which the engine calls with its arguments as JSON strings.
fn js_resources(src: &str) -> Vec<Resource> {
    let mut out: Vec<Resource> = Vec::new();
    for line in src.lines().map(str::trim) {
        if let Some(head) = line.strip_prefix("//# ") {
            let mut words = head.split_whitespace();
            let first = words.next().unwrap_or("");
            match first {
                "deps" => {
                    if let Some(r) = out.last_mut() {
                        r.dependencies.extend(words.map(str::to_owned));
                    }
                }
                "trusted" => {
                    if let Some(r) = out.last_mut() {
                        r.permission = TRUSTED_PERMISSION;
                    }
                }
                name => out.push(Resource {
                    name: name.to_owned(),
                    aliases: words.map(str::to_owned).collect(),
                    kind: ResourceType::Mime(if name.ends_with(".fn") {
                        MimeType::FnJavascript
                    } else {
                        MimeType::ApplicationJavascript
                    }),
                    content: String::new(),
                    dependencies: Vec::new(),
                    permission: PermissionMask::default(),
                }),
            }
        } else if !line.is_empty() && !line.starts_with("//") {
            if let Some(r) = out.last_mut() {
                r.content.push_str(line);
                r.content.push('\n');
            }
        }
    }
    for r in &mut out {
        r.content = BASE64.encode(&r.content);
    }
    out
}

/// Core Brave / uBlock Origin compatible scriptlet & redirect resources so `##+js(...)`
/// rules in uBlock filters, EasyList, and AdGuard Base defuse popunders & anti-adblock scripts
/// at `document_start` before `window.open` ever fires.
pub(crate) fn core_resources() -> Vec<Resource> {
    let mut out = js_resources(include_str!("scriptlets.js"));
    out.extend(js_resources(include_str!("scriptlets_page.js")));
    out.extend([
        // Standard uBO / Brave redirect resources (`$redirect=`)
        mime_resource(
            "noop.js",
            &["noopjs"],
            MimeType::ApplicationJavascript,
            b"(() => {})();",
        ),
        mime_resource("noop.css", &["noopcss"], MimeType::TextCss, b""),
        mime_resource(
            "noop.txt",
            &["nooptext", "empty"],
            MimeType::TextPlain,
            b"",
        ),
        mime_resource(
            "noop.html",
            &["noopframe"],
            MimeType::TextHtml,
            b"<!doctype html><html><body></body></html>",
        ),
        mime_resource(
            "googlesyndication_adsbygoogle.js",
            &[
                "googlesyndication.com/adsbygoogle.js",
                "googlesyndication-adsbygoogle.js",
                "adsbygoogle.js",
            ],
            MimeType::ApplicationJavascript,
            b"(() => { window.adsbygoogle = window.adsbygoogle || []; window.adsbygoogle.loaded = true; window.adsbygoogle.push = () => {}; })();",
        ),
        mime_resource(
            "googletagmanager_gtm.js",
            &["googletagmanager.com/gtm.js", "gtm.js"],
            MimeType::ApplicationJavascript,
            b"(() => { const dl = window.dataLayer; if (Array.isArray(dl)) { dl.forEach((e) => { if (e && typeof e.eventCallback === 'function') setTimeout(e.eventCallback, 1); }); dl.push = (e) => { if (e && typeof e.eventCallback === 'function') setTimeout(e.eventCallback, 1); return 0; }; } })();",
        ),
        mime_resource(
            "google-analytics_analytics.js",
            &[
                "google-analytics.com/analytics.js",
                "google-analytics.js",
                "analytics.js",
            ],
            MimeType::ApplicationJavascript,
            b"(() => { const ga = function() { const a = arguments[arguments.length - 1]; if (typeof a === 'function') a(); }; ga.q = []; ga.l = Date.now(); window.ga = ga; })();",
        ),
        mime_resource(
            "popads.net.js",
            &["popads-dummy.js", "prevent-popads-net.js"],
            MimeType::ApplicationJavascript,
            b"(() => { Object.defineProperty(window, 'PopAds', { value: {}, writable: false }); })();",
        ),
        mime_resource(
            "1x1.gif",
            &["1x1-transparent.gif", "2x2.png", "3x2.png", "32x32.png"],
            MimeType::ImageGif,
            b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\xff\xff\x00\x00\x00!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;",
        ),
    ]);
    out
}
