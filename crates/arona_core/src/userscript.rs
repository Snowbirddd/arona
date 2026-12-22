//! Tampermonkey-style userscripts: `// ==UserScript==` parsing, URL matching,
//! `@require`/`@resource` loading and the native half of the `GM_*` API.
//!
//! Scripts run in the page's own world, so a page can reach the same bridge.
//! Every call therefore needs the random token of an injected script, and is
//! checked here against that script's `@grant` and `@connect` lines.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use url::Url;

use crate::model::{TabId, Userscript, UserscriptId};

const RUNTIME_JS: &str = include_str!("userscript_runtime.js");
const MAX_DEPENDENCY_BYTES: usize = 16 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
const MAX_VALUES_BYTES: usize = 8 * 1024 * 1024;
const MAX_SESSIONS: usize = 512;
const MAX_MENU_COMMANDS: usize = 32;
const MAX_REDIRECTS: usize = 8;
const AGENT: &str = "Arona-Browser/1.0";

/// Runs once per document and asks the browser for the scripts of this page.
/// It holds the original bridge functions so later page code can't swap them.
pub const BOOTSTRAP_JS: &str = r#"
(function(){
  if (window.__aronaUserscripts || !/^https?:$/.test(location.protocol)) return;
  var bridge = window.chrome && window.chrome.webview;
  if (!bridge || !bridge.postMessage) return;
  var post = bridge.postMessage.bind(bridge), stringify = JSON.stringify;
  var bytes = crypto.getRandomValues(new Uint8Array(16)), nonce = '';
  for (var i = 0; i < bytes.length; i++) nonce += bytes[i].toString(16).padStart(2, '0');
  var claimed = Object.create(null);
  Object.defineProperty(window, '__aronaUserscripts', { value: Object.freeze({
    nonce: nonce,
    send: function(message){ post(stringify(message)); },
    claim: function(id){ if (claimed[id]) return false; claimed[id] = true; return true; }
  }) });
  post(stringify({ type: 'userscript', op: 'boot', data: { nonce: nonce } }));
})();
"#;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    pub name: String,
    pub version: String,
    pub description: String,
    pub namespace: String,
    pub matches: Vec<String>,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
    pub exclude_matches: Vec<String>,
    pub requires: Vec<String>,
    pub resources: Vec<(String, String)>,
    pub connects: Vec<String>,
    pub grants: Vec<String>,
    pub run_at: String,
}

/// The header lines between the two UserScript markers, or None without one.
fn header(js: &str) -> Option<&str> {
    let start = js.find("==UserScript==")?;
    let rest = &js[start + "==UserScript==".len()..];
    Some(&rest[..rest.find("==/UserScript==")?])
}

pub fn has_header(js: &str) -> bool {
    header(js).is_some()
}

pub fn parse_metadata(js: &str) -> Option<Metadata> {
    let mut meta = Metadata {
        run_at: "document-idle".to_owned(),
        ..Metadata::default()
    };
    for line in header(js)?.lines() {
        let line = line.trim().trim_start_matches('/').trim_start();
        let Some(line) = line.strip_prefix('@') else {
            continue;
        };
        let (key, value) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let value = value.trim().to_owned();
        if value.is_empty() {
            continue;
        }
        match key {
            "name" => meta.name = value,
            "version" => meta.version = value,
            "description" => meta.description = value,
            "namespace" => meta.namespace = value,
            "match" => meta.matches.push(value),
            "include" => meta.includes.push(value),
            "exclude" => meta.excludes.push(value),
            "exclude-match" => meta.exclude_matches.push(value),
            "require" => meta.requires.push(value),
            "resource" => {
                if let Some((name, url)) = value.split_once(char::is_whitespace) {
                    meta.resources.push((name.to_owned(), url.trim().to_owned()));
                }
            }
            "connect" => meta.connects.push(value.to_ascii_lowercase()),
            // `GM_xmlhttpRequest` and `GM.xmlHttpRequest` name the same grant.
            "grant" => meta
                .grants
                .push(value.to_ascii_lowercase().replacen("gm.", "gm_", 1)),
            "run-at" => meta.run_at = value,
            _ => {}
        }
    }
    Some(meta)
}

/// `@include`/`@exclude` regexes that can't be used here (e.g. lookahead).
pub fn unsupported_patterns(meta: &Metadata) -> Vec<&str> {
    meta.includes
        .iter()
        .chain(&meta.excludes)
        .filter(|p| js_regex(p).is_some_and(|r| r.is_err()))
        .map(String::as_str)
        .collect()
}

fn js_regex(pattern: &str) -> Option<Result<regex::Regex, regex::Error>> {
    let body = pattern.strip_prefix('/')?;
    let (body, flags) = body.rsplit_once('/')?;
    Some(
        regex::RegexBuilder::new(body)
            .case_insensitive(flags.contains('i'))
            .build(),
    )
}

fn glob(pattern: &str, text: &str) -> bool {
    let body = regex::escape(pattern).replace(r"\*", ".*");
    regex::RegexBuilder::new(&format!("^(?:{body})$"))
        .case_insensitive(true)
        .dot_matches_new_line(true)
        .build()
        .is_ok_and(|r| r.is_match(text))
}

fn include_matches(pattern: &str, url: &str) -> bool {
    match js_regex(pattern) {
        Some(regex) => regex.is_ok_and(|r| r.is_match(url)),
        None => glob(pattern, url),
    }
}

fn match_pattern(pattern: &str, url: &Url) -> bool {
    if matches!(pattern, "<all_urls>" | "*") {
        return true;
    }
    let Some((scheme, rest)) = pattern.split_once("://") else {
        return false;
    };
    if !matches!(scheme, "*" | "http*") && scheme != url.scheme() {
        return false;
    }
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/*"),
    };
    let (host, port) = match host.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (host, None),
    };
    if let Some(port) = port.filter(|p| *p != "*") {
        if url.port_or_known_default().map(|p| p.to_string()).as_deref() != Some(port) {
            return false;
        }
    }
    let actual = url.host_str().unwrap_or("");
    let host = host.to_ascii_lowercase();
    let host_ok = host == "*"
        || match host.strip_prefix("*.") {
            Some(base) => domain_covers(base, actual),
            None => host == actual,
        };
    host_ok && glob(path, &url[url::Position::BeforePath..url::Position::AfterQuery])
}

fn domain_covers(domain: &str, host: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

/// Whether a script with a header should run on `url`. The host pattern typed
/// in Boost Studio narrows the header further.
fn applies_to(script: &Userscript, meta: &Metadata, url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let host = url.host_str().unwrap_or("");
    if !crate::boosts::host_matches_pattern(host, &script.host_pattern) {
        return false;
    }
    let text = &url[..url::Position::AfterQuery];
    if meta.excludes.iter().any(|p| include_matches(p, text))
        || meta.exclude_matches.iter().any(|p| match_pattern(p, url))
    {
        return false;
    }
    (meta.matches.is_empty() && meta.includes.is_empty())
        || meta.matches.iter().any(|p| match_pattern(p, url))
        || meta.includes.iter().any(|p| include_matches(p, text))
}

/// Whether pages need [`BOOTSTRAP_JS`].
pub fn bootstrap_needed(scripts: &[Userscript]) -> bool {
    scripts.iter().any(|s| s.enabled && has_header(&s.js))
}

fn random_hex() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

// ---------------------------------------------------------------- downloads

/// Load a `@require`/`@resource` URL: inline, from the cache, or over HTTPS.
fn load_dependency(cache_dir: &Path, address: &str) -> Result<(String, Vec<u8>), String> {
    if let Some(rest) = address.strip_prefix("data:") {
        let (kind, body) = rest.split_once(',').ok_or("bad data: URL")?;
        let raw = percent_decode(body);
        let mime = kind.split(';').next().unwrap_or("").to_owned();
        let bytes = if kind.ends_with(";base64") {
            BASE64.decode(raw).map_err(|e| e.to_string())?
        } else {
            raw
        };
        return Ok((mime, bytes));
    }
    let url = Url::parse(address).map_err(|e| format!("{address}: {e}"))?;
    let path = cache_dir.join(format!("{:x}", Sha256::digest(address.as_bytes())));
    let mime = mime_for_path(url.path()).to_owned();
    if let Ok(bytes) = std::fs::read(&path) {
        return Ok((mime, bytes));
    }
    let https_only = |_: Option<&Url>, next: &Url| {
        if next.scheme() == "https" {
            Ok(())
        } else {
            Err(format!("{next} is not https"))
        }
    };
    let mut plain = url.clone();
    plain.set_fragment(None);
    let response = crate::winhttp::fetch(
        crate::winhttp::Fetch {
            agent: AGENT,
            method: "GET",
            url: plain.as_str(),
            headers: &[],
            body: &[],
            timeout_ms: 30_000,
            max_redirects: MAX_REDIRECTS,
            max_bytes: MAX_DEPENDENCY_BYTES,
        },
        https_only,
    )?;
    if response.status != 200 {
        return Err(format!("{address}: HTTP {}", response.status));
    }
    check_integrity(url.fragment(), &response.body)
        .then_some(())
        .ok_or_else(|| format!("{address}: checksum does not match"))?;
    std::fs::create_dir_all(cache_dir).map_err(|e| e.to_string())?;
    crate::store::atomic_write_bytes(&path, &response.body).map_err(|e| e.to_string())?;
    Ok((mime, response.body))
}

/// `#sha256=<hex or base64>` pins, as Tampermonkey reads them.
fn check_integrity(fragment: Option<&str>, body: &[u8]) -> bool {
    let Some(expected) = fragment.and_then(|f| {
        f.split([',', ';', '&'])
            .find_map(|p| p.strip_prefix("sha256=").or(p.strip_prefix("sha256-")))
    }) else {
        return true;
    };
    let digest = Sha256::digest(body);
    expected.eq_ignore_ascii_case(&format!("{digest:x}")) || expected == BASE64.encode(digest)
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(bytes[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    out
}

fn mime_for_path(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "css" => "text/css",
        "js" => "text/javascript",
        "json" => "application/json",
        "html" => "text/html",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        _ => "text/plain",
    }
}

/// One script to inject. [`Injection::build`] may download, so run it off the
/// UI thread.
pub struct Injection {
    script: Userscript,
    meta: Metadata,
    nonce: String,
    token: String,
    channel: String,
    values: Map<String, Value>,
    cache_dir: PathBuf,
}

impl Injection {
    pub fn script_name(&self) -> &str {
        &self.script.name
    }

    pub fn build(&self) -> Result<String, String> {
        let mut code = String::new();
        for address in &self.meta.requires {
            let (_, bytes) = load_dependency(&self.cache_dir, address)?;
            code.push_str(&String::from_utf8_lossy(&bytes));
            code.push_str("\n;\n");
        }
        code.push_str(&self.script.js);

        let mut resources = Map::new();
        for (name, address) in &self.meta.resources {
            let (mime, bytes) = load_dependency(&self.cache_dir, address)?;
            resources.insert(
                name.clone(),
                json!({ "mime": mime, "data": BASE64.encode(bytes) }),
            );
        }
        let meta = &self.meta;
        let config = json!({
            "nonce": self.nonce,
            "id": self.script.id.to_string(),
            "token": self.token,
            "channel": self.channel,
            "values": self.values,
            "resources": resources,
            "grants": meta.grants,
            "runAt": meta.run_at,
            "info": {
                "scriptHandler": "Arona",
                "version": env!("CARGO_PKG_VERSION"),
                "scriptMetaStr": header(&self.script.js).unwrap_or(""),
                "script": {
                    "name": if meta.name.is_empty() { &self.script.name } else { &meta.name },
                    "version": meta.version,
                    "description": meta.description,
                    "namespace": meta.namespace,
                    "matches": meta.matches,
                    "includes": meta.includes,
                    "excludes": meta.excludes,
                    "grant": meta.grants,
                    "run-at": meta.run_at,
                },
            },
        });
        // The code is inlined, not eval'd, so a page's CSP can't stop it.
        Ok(RUNTIME_JS
            .replacen("__ARONA_CONFIG__", &config.to_string(), 1)
            .replacen("/*__ARONA_CODE__*/", &code, 1))
    }
}

// ------------------------------------------------------------------ runtime

struct Session {
    token: String,
    channel: String,
    tab_id: TabId,
    script_id: UserscriptId,
    page_host: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MenuCommand {
    pub tab_id: TabId,
    pub script_id: UserscriptId,
    pub command_id: u64,
    pub label: String,
    token: String,
}

/// What the browser has to do for a `GM_*` call.
pub enum Action {
    None,
    MenuChanged,
    OpenTab { url: String, active: bool },
    Clipboard(String),
    Http(Box<HttpCall>),
}

pub struct HttpCall {
    token: String,
    channel: String,
    id: u64,
    request: Result<HttpSpec, String>,
}

struct HttpSpec {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    timeout_ms: i32,
    connects: Vec<String>,
    page_host: String,
}

impl HttpCall {
    /// Run the request (blocking) and return the JS that delivers the answer.
    pub fn perform(self) -> String {
        let result = self.request.and_then(|spec| {
            crate::winhttp::fetch(
                crate::winhttp::Fetch {
                    agent: AGENT,
                    method: &spec.method,
                    url: &spec.url,
                    headers: &spec.headers,
                    body: &spec.body,
                    timeout_ms: spec.timeout_ms,
                    max_redirects: MAX_REDIRECTS,
                    max_bytes: MAX_RESPONSE_BYTES,
                },
                |_, next| connect_allowed(&spec.connects, &spec.page_host, next),
            )
        });
        let reply = match result {
            Ok(r) => json!({
                "kind": "http", "id": self.id, "status": r.status, "url": r.final_url,
                "headers": r.headers, "body": BASE64.encode(r.body),
            }),
            Err(error) => json!({ "kind": "http", "id": self.id, "error": error }),
        };
        reply_js(&self.channel, &self.token, &reply)
    }
}

fn reply_js(channel: &str, token: &str, reply: &Value) -> String {
    format!("window[{0:?}]&&window[{0:?}]({1:?},{2});", channel, token, reply)
}

fn is_local_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']);
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
        }
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || (ip.segments()[0] & 0xffc0) == 0xfe80
                || ip.to_ipv4_mapped().is_some()
        }
        Err(_) => false,
    }
}

/// `@connect` check, run for the first URL and for every redirect. A bare `*`
/// does not open up this PC or the home network; those need naming.
fn connect_allowed(connects: &[String], page_host: &str, url: &Url) -> Result<(), String> {
    let host = url.host_str().unwrap_or("");
    let named = host == page_host
        || connects
            .iter()
            .any(|c| c != "*" && c != "self" && domain_covers(c.trim_start_matches("*."), host));
    let wildcard = connects.iter().any(|c| c == "*") && !is_local_host(host);
    if matches!(url.scheme(), "http" | "https") && (named || wildcard) {
        Ok(())
    } else {
        Err(format!("{host} is not allowed by @connect"))
    }
}

pub struct Runtime {
    dir: PathBuf,
    sessions: VecDeque<Session>,
    values: HashMap<UserscriptId, Map<String, Value>>,
    menu: Vec<MenuCommand>,
}

impl Runtime {
    pub fn new(state_path: &Path) -> Self {
        Self {
            dir: crate::store::userscripts_dir_for_state(state_path),
            sessions: VecDeque::new(),
            values: HashMap::new(),
            menu: Vec::new(),
        }
    }

    fn values_path(&self, id: UserscriptId) -> PathBuf {
        self.dir.join("values").join(format!("{id}.json"))
    }

    fn values_mut(&mut self, id: UserscriptId) -> &mut Map<String, Value> {
        let path = self.values_path(id);
        self.values.entry(id).or_insert_with(|| {
            std::fs::read(path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        })
    }

    /// Download what a new script needs, so problems show when it is saved.
    pub fn preload(&self, js: &str) -> impl FnOnce() -> Result<(), String> + Send + 'static {
        let cache_dir = self.dir.join("cache");
        let meta = parse_metadata(js).unwrap_or_default();
        move || {
            for address in meta.requires.iter().chain(meta.resources.iter().map(|r| &r.1)) {
                load_dependency(&cache_dir, address)?;
            }
            Ok(())
        }
    }

    /// Drop a deleted script's saved values and menu entries.
    pub fn forget(&mut self, id: UserscriptId) {
        self.values.remove(&id);
        self.menu.retain(|m| m.script_id != id);
        self.sessions.retain(|s| s.script_id != id);
        let _ = std::fs::remove_file(self.values_path(id));
    }

    pub fn menu_for(&self, tab_id: TabId) -> impl Iterator<Item = &MenuCommand> {
        self.menu.iter().filter(move |m| m.tab_id == tab_id)
    }

    /// JS that runs a menu command in its tab.
    pub fn menu_js(&self, command: &MenuCommand) -> Option<String> {
        let session = self.sessions.iter().find(|s| s.token == command.token)?;
        Some(reply_js(
            &session.channel,
            &session.token,
            &json!({ "kind": "menu", "id": command.command_id }),
        ))
    }

    /// A new document asked for its scripts.
    pub fn boot(
        &mut self,
        scripts: &[Userscript],
        tab_id: TabId,
        page_url: &str,
        data: &str,
    ) -> Vec<Injection> {
        self.menu.retain(|m| m.tab_id != tab_id);
        let nonce = serde_json::from_str::<Value>(data)
            .ok()
            .and_then(|v| Some(v.get("nonce")?.as_str()?.to_owned()));
        let (Some(nonce), Ok(url)) = (nonce, Url::parse(page_url)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for script in scripts.iter().filter(|s| s.enabled) {
            let Some(meta) = parse_metadata(&script.js).filter(|m| applies_to(script, m, &url))
            else {
                continue;
            };
            let (Some(token), Some(channel)) = (random_hex(), random_hex()) else {
                continue;
            };
            let channel = format!("__arona_{channel}");
            self.sessions.push_back(Session {
                token: token.clone(),
                channel: channel.clone(),
                tab_id,
                script_id: script.id,
                page_host: url.host_str().unwrap_or("").to_owned(),
            });
            // Old pages stay reachable through back/forward, so sessions are
            // dropped by age instead of on navigation.
            while self.sessions.len() > MAX_SESSIONS {
                self.sessions.pop_front();
            }
            out.push(Injection {
                values: self.values_mut(script.id).clone(),
                script: script.clone(),
                meta,
                nonce: nonce.clone(),
                token,
                channel,
                cache_dir: self.dir.join("cache"),
            });
        }
        out
    }

    /// Check and carry out one `GM_*` call. `persist` is false in incognito.
    #[allow(clippy::too_many_arguments)]
    pub fn call(
        &mut self,
        scripts: &[Userscript],
        tab_id: TabId,
        page_url: &str,
        token: &str,
        op: &str,
        data: &str,
        persist: bool,
    ) -> Action {
        let host = Url::parse(page_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned));
        let Some(session) = self.sessions.iter().find(|s| {
            s.token == token && s.tab_id == tab_id && Some(&s.page_host) == host.as_ref()
        }) else {
            return Action::None;
        };
        let (script_id, channel) = (session.script_id, session.channel.clone());
        let Some(meta) = scripts
            .iter()
            .find(|s| s.id == script_id && s.enabled)
            .and_then(|s| parse_metadata(&s.js))
        else {
            return Action::None;
        };
        let Ok(data) = serde_json::from_str::<Value>(data) else {
            return Action::None;
        };
        let granted = |name: &str| meta.grants.iter().any(|g| g == name);
        let text = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
        let id = data.get("id").and_then(Value::as_u64).unwrap_or(0);
        match op {
            "set" if granted("gm_setvalue") && persist => {
                let value = data.get("value").cloned().unwrap_or(Value::Null);
                self.values_mut(script_id).insert(text("key"), value);
                self.save_values(script_id);
                Action::None
            }
            "delete" if granted("gm_deletevalue") && persist => {
                self.values_mut(script_id).remove(&text("key"));
                self.save_values(script_id);
                Action::None
            }
            "open" if granted("gm_openintab") => match Url::parse(&text("url")) {
                Ok(url) if matches!(url.scheme(), "http" | "https") => Action::OpenTab {
                    url: url.to_string(),
                    active: data.get("active").and_then(Value::as_bool).unwrap_or(true),
                },
                _ => Action::None,
            },
            "clipboard" if granted("gm_setclipboard") => Action::Clipboard(text("text")),
            "menu" if granted("gm_registermenucommand") => {
                self.menu
                    .retain(|m| !(m.token == token && m.command_id == id));
                if self.menu_for(tab_id).count() < MAX_MENU_COMMANDS {
                    self.menu.push(MenuCommand {
                        tab_id,
                        script_id,
                        command_id: id,
                        label: text("label").chars().take(80).collect(),
                        token: token.to_owned(),
                    });
                }
                Action::MenuChanged
            }
            "unmenu" => {
                self.menu
                    .retain(|m| !(m.token == token && m.command_id == id));
                Action::MenuChanged
            }
            "http" if granted("gm_xmlhttprequest") => Action::Http(Box::new(HttpCall {
                token: token.to_owned(),
                channel,
                id,
                request: http_spec(&data, meta.connects, host.unwrap_or_default()),
            })),
            _ => Action::None,
        }
    }

    // ponytail: rewrites the whole file per change; batch it if a script ever
    // stores megabytes.
    fn save_values(&mut self, id: UserscriptId) {
        let path = self.values_path(id);
        let Ok(bytes) = serde_json::to_vec(self.values_mut(id)) else {
            return;
        };
        if bytes.len() > MAX_VALUES_BYTES {
            eprintln!("[userscript] saved values over the size limit, not written");
            return;
        }
        let written = std::fs::create_dir_all(self.dir.join("values"))
            .and_then(|()| crate::store::atomic_write_bytes(&path, &bytes));
        if let Err(e) = written {
            eprintln!("[userscript] saving values failed: {e}");
        }
    }
}

fn http_spec(data: &Value, connects: Vec<String>, page_host: String) -> Result<HttpSpec, String> {
    let text = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or("");
    let method = match text("method").to_ascii_uppercase() {
        m if m.is_empty() => "GET".to_owned(),
        m if m.bytes().all(|b| b.is_ascii_uppercase()) && m != "CONNECT" && m != "TRACE" => m,
        _ => return Err("bad request method".to_owned()),
    };
    let mut headers = Vec::new();
    for (name, value) in data.get("headers").and_then(Value::as_object).into_iter().flatten() {
        let value = match value {
            Value::String(s) => s.clone(),
            Value::Null => continue,
            other => other.to_string(),
        };
        let name_ok = !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
        if !name_ok || value.contains(['\r', '\n', '\0']) {
            return Err(format!("bad request header {name:?}"));
        }
        // These are set by the HTTP layer; compressed bodies are not decoded.
        let lower = name.to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "host" | "content-length" | "accept-encoding" | "connection" | "transfer-encoding"
        ) {
            headers.push((name.clone(), value));
        }
    }
    Ok(HttpSpec {
        method,
        url: text("url").to_owned(),
        headers,
        body: BASE64.decode(text("body")).map_err(|e| e.to_string())?,
        timeout_ms: data
            .get("timeout")
            .and_then(Value::as_i64)
            .filter(|t| *t > 0)
            .unwrap_or(60_000)
            .min(300_000) as i32,
        connects,
        page_host,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const JS: &str = r"// ==UserScript==
// @name         Gallery Helper
// @name:zh-CN   Gallery 助手
// @include      /^https:\/\/([^/]*\.)?(nya|dog|cat)hentai\d*\./
// @match        https://example.net/*
// @exclude      https://example.net/login*
// @require      data:application/javascript,window.x%20%3D%201%3B
// @resource     css  data:text/css;base64,YXt9
// @connect      i.example.net
// @connect      *
// @grant        GM_setValue
// @grant        GM.xmlHttpRequest
// @run-at       document-end
// ==/UserScript==
start();";

    fn script(js: &str) -> Userscript {
        Userscript {
            id: UserscriptId::new(),
            name: "t".to_owned(),
            host_pattern: "*".to_owned(),
            enabled: true,
            js: js.to_owned(),
        }
    }

    fn runs_on(s: &Userscript, url: &str) -> bool {
        applies_to(s, &parse_metadata(&s.js).unwrap(), &Url::parse(url).unwrap())
    }

    #[test]
    fn header_and_url_matching() {
        let s = script(JS);
        let meta = parse_metadata(JS).unwrap();
        assert_eq!(meta.name, "Gallery Helper");
        assert_eq!(meta.grants, ["gm_setvalue", "gm_xmlhttprequest"]);
        assert_eq!(meta.run_at, "document-end");
        assert!(unsupported_patterns(&meta).is_empty());
        assert!(runs_on(&s, "https://example.net/g/1/?a=b#x"));
        assert!(runs_on(&s, "https://www.doghentai2.com/"));
        assert!(!runs_on(&s, "https://example.net/login/"));
        assert!(!runs_on(&s, "http://example.net/"));
        assert!(!runs_on(&s, "https://example.net.evil.com/"));
        assert!(parse_metadata("alert(1)").is_none());
    }

    #[test]
    fn match_pattern_hosts() {
        let m = |p: &str, u: &str| match_pattern(p, &Url::parse(u).unwrap());
        assert!(m("*://*.example.com/*", "http://example.com/"));
        assert!(m("*://*.example.com/*", "https://a.example.com/x"));
        assert!(!m("*://*.example.com/*", "https://badexample.com/"));
        assert!(!m("https://example.com/a*", "https://example.com/b"));
    }

    #[test]
    fn connect_rules() {
        let ok = |list: &[&str], u: &str| {
            let list: Vec<String> = list.iter().map(|s| s.to_string()).collect();
            connect_allowed(&list, "page.com", &Url::parse(u).unwrap()).is_ok()
        };
        assert!(ok(&[], "https://page.com/"));
        assert!(!ok(&[], "https://other.com/"));
        assert!(ok(&["other.com"], "https://a.other.com/"));
        assert!(ok(&["*"], "https://other.com/"));
        for local in ["http://127.0.0.1/", "http://192.168.1.1/", "http://localhost/", "http://[::1]/"] {
            assert!(!ok(&["*"], local), "{local}");
        }
        assert!(ok(&["localhost"], "http://localhost:8080/"));
    }

    #[test]
    fn calls_need_token_grant_and_same_site() {
        let dir = std::env::temp_dir().join(format!("arona-us-{}", random_hex().unwrap()));
        let mut rt = Runtime::new(&dir.join("state.json"));
        let scripts = [script(JS)];
        let tab = TabId::new();
        let page = "https://example.net/";
        let jobs = rt.boot(&scripts, tab, page, r#"{"nonce":"n"}"#);
        assert_eq!(jobs.len(), 1);
        let js = jobs[0].build().unwrap();
        assert!(js.contains("window.x = 1;") && js.contains("start();"));
        assert!(js.contains("\"data\":\"YXt9\""));
        assert!(!js.contains("__ARONA_CO"));

        let token = jobs[0].token.clone();
        let set = r#"{"key":"a","value":5}"#;
        rt.call(&scripts, tab, page, "wrong", "set", set, true);
        rt.call(&scripts, tab, "https://evil.com/", &token, "set", set, true);
        rt.call(&scripts, tab, page, &token, "set", set, false);
        assert!(rt.values_mut(scripts[0].id).is_empty());
        rt.call(&scripts, tab, page, &token, "set", set, true);
        let mut reloaded = Runtime::new(&dir.join("state.json"));
        assert_eq!(reloaded.values_mut(scripts[0].id)["a"], 5);
        // Not granted by this script.
        assert!(matches!(
            rt.call(&scripts, tab, page, &token, "clipboard", r#"{"text":"x"}"#, true),
            Action::None
        ));
        rt.forget(scripts[0].id);
        assert!(!rt.values_path(scripts[0].id).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_header_injection() {
        let data = json!({ "url": "https://a.com", "headers": { "X": "a\r\nHost: b" } });
        assert!(http_spec(&data, vec![], String::new()).is_err());
    }
}
