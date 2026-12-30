//! CEF network interception, adblocking, data-URI redirects, range requests, and header stripping.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ptr;
use std::sync::{Arc, OnceLock};

use arona_core::adblock::{NetworkDecision, RequestKind};
use arona_core::url_util::{extract_host, is_web_url};
use arona_core::{AdblockEngine, TabId};
use cef::*;
use parking_lot::{Mutex, RwLock};

use super::super::response_filter::{
    MAX_FILTER_BYTES, classify_prune_mode, create_body_prune_filter, is_youtube_html_url,
};
use super::super::{cef_str_to_string, cef_userfree_to_string};
use super::super::bundle_mailbox;
use super::app::{build_document_start_bundle, strip_url_fragment};
use super::ui_handlers::{FlushCollapseUrlsTask, pending_collapse_urls};
use crate::WebEvent;

/// Never adblock-filter extension pages/assets or inline data/blob URLs.
pub(super) fn skip_adblock_url(url: &str) -> bool {
    [
        "chrome-extension://",
        "extension://",
        "arona-ext://",
        "data:",
        "blob:",
    ]
    .iter()
    .any(|p| url.starts_with(p))
}

/// Engine only evaluates http(s); anything else is always allowed.
fn is_web_scheme(url: &str) -> bool {
    let b = url.trim_start().as_bytes();
    b.len() >= 7
        && (b[..7].eq_ignore_ascii_case(b"http://")
            || (b.len() >= 8 && b[..8].eq_ignore_ascii_case(b"https://")))
}

// Filters requests that belong to no tab (service and shared workers). CEF also asks this
// handler when a tab's handler returned `None` on purpose, so tab requests are left alone.
wrap_request_context_handler! {
    pub(in super::super) struct AronaRequestContextHandler {
        adblock: Arc<RwLock<Arc<AdblockEngine>>>,
        tx: flume::Sender<WebEvent>,
    }

    impl RequestContextHandler {
        fn resource_request_handler(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            is_navigation: i32,
            _is_download: i32,
            request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            if browser.is_some() || is_navigation != 0 || !self.adblock.read().is_enabled() {
                return None;
            }
            let initiator = request_initiator.map(cef_str_to_string).unwrap_or_default();
            // Extensions' own background workers are not page traffic.
            if skip_adblock_url(&initiator)
                || skip_adblock_url(&cef_userfree_to_string(&request?.url()))
            {
                return None;
            }
            // ponytail: no tab, so blocks are counted under a nil tab id (shows in the recent list only).
            Some(AronaResourceRequestHandler::new(
                TabId(Default::default()),
                Arc::new(RwLock::new(extract_host(&initiator).unwrap_or_default())),
                Arc::clone(&self.adblock),
                self.tx.clone(),
                Arc::new(Mutex::new(None)),
            ))
        }
    }
}

pub(super) struct ParsedDataUri {
    pub(super) mime_type: String,
    pub(super) charset: Option<String>,
    pub(super) body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ByteRange {
    Full,
    Partial { start: usize, end_inclusive: usize },
    Unsatisfiable,
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_percent(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let raw = if input.as_bytes().contains(&b'%') {
        Cow::Owned(decode_percent(input.as_bytes()))
    } else {
        Cow::Borrowed(input.as_bytes())
    };
    let mut out = Vec::with_capacity((raw.len() / 4) * 3);
    let mut buf = 0u32;
    let mut bits = 0u8;
    let mut pad_count = 0u8;
    for &b in raw.iter() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            pad_count = pad_count.saturating_add(1);
            if pad_count > 2 {
                return None;
            }
            continue;
        }
        if pad_count > 0 {
            return None;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    if bits == 6 {
        return None;
    }
    Some(out)
}

pub(super) fn parse_data_uri(uri: &str) -> Option<ParsedDataUri> {
    let prefix = uri.get(..5)?;
    if !prefix.eq_ignore_ascii_case("data:") {
        return None;
    }
    let (meta, raw_data) = uri[5..].split_once(',')?;
    let mut mime_type = String::new();
    let mut charset = None;
    let mut is_base64 = false;

    for (idx, part) in meta.split(';').enumerate() {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if idx == 0 && !p.contains('=') {
            mime_type = p.to_ascii_lowercase();
            continue;
        }
        if p.eq_ignore_ascii_case("base64") {
            is_base64 = true;
        } else if let Some((k, v)) = p.split_once('=')
            && k.trim().eq_ignore_ascii_case("charset")
        {
            let val = v.trim().trim_matches('"');
            if !val.is_empty() {
                charset = Some(val.to_owned());
            }
        }
    }
    if mime_type.is_empty() {
        mime_type = "text/plain".to_owned();
    }

    let body = if is_base64 {
        decode_base64(raw_data)?
    } else {
        decode_percent(raw_data.as_bytes())
    };

    Some(ParsedDataUri {
        mime_type,
        charset,
        body,
    })
}

pub(super) fn parse_byte_range(header: &str, total_len: usize) -> ByteRange {
    let trimmed = header.trim();
    if trimmed.len() < 6 || !trimmed[..6].eq_ignore_ascii_case("bytes=") {
        return ByteRange::Full;
    }
    let spec = trimmed[6..].trim();
    if spec.is_empty() || spec.contains(',') || total_len == 0 {
        return ByteRange::Full;
    }
    let Some((start_s, end_s)) = spec.split_once('-') else {
        return ByteRange::Full;
    };
    let start_s = start_s.trim();
    let end_s = end_s.trim();
    if start_s.is_empty() {
        let Ok(suffix) = end_s.parse::<usize>() else {
            return ByteRange::Full;
        };
        if suffix == 0 {
            return ByteRange::Unsatisfiable;
        }
        return ByteRange::Partial {
            start: total_len.saturating_sub(suffix),
            end_inclusive: total_len - 1,
        };
    }
    let Ok(start) = start_s.parse::<usize>() else {
        return ByteRange::Full;
    };
    if start >= total_len {
        return ByteRange::Unsatisfiable;
    }
    let end_inclusive = if end_s.is_empty() {
        total_len - 1
    } else {
        let Ok(end) = end_s.parse::<usize>() else {
            return ByteRange::Full;
        };
        if end < start {
            return ByteRange::Unsatisfiable;
        }
        end.min(total_len - 1)
    };
    ByteRange::Partial {
        start,
        end_inclusive,
    }
}

#[derive(Default)]
struct RedirectResponseState {
    is_options: bool,
    is_head: bool,
    origin: String,
    req_headers: String,
    range: Option<ByteRange>,
    offset: usize,
    end_exclusive: usize,
}

wrap_resource_handler! {
    struct AronaRedirectResourceHandler {
        payload: Arc<ParsedDataUri>,
        state: Arc<Mutex<RedirectResponseState>>,
    }

    impl ResourceHandler {
        fn open(
            &self,
            request: Option<&mut Request>,
            handle_request: Option<&mut i32>,
            _callback: Option<&mut Callback>,
        ) -> i32 {
            let mut st = self.state.lock();
            if let Some(req) = request {
                let method = cef_userfree_to_string(&req.method());
                st.is_options = method.eq_ignore_ascii_case("OPTIONS");
                st.is_head = method.eq_ignore_ascii_case("HEAD");
                st.origin = cef_userfree_to_string(
                    &req.header_by_name(Some(&CefString::from("Origin"))),
                )
                .trim()
                .to_owned();
                st.req_headers = cef_userfree_to_string(&req.header_by_name(Some(
                    &CefString::from("Access-Control-Request-Headers"),
                )))
                .trim()
                .to_owned();
                let range_hdr = cef_userfree_to_string(
                    &req.header_by_name(Some(&CefString::from("Range"))),
                );
                let range = if st.is_options {
                    ByteRange::Full
                } else {
                    parse_byte_range(&range_hdr, self.payload.body.len())
                };
                let (offset, end_exclusive) = if st.is_options || st.is_head {
                    (0, 0)
                } else {
                    match range {
                        ByteRange::Full => (0, self.payload.body.len()),
                        ByteRange::Partial {
                            start,
                            end_inclusive,
                        } => (start, end_inclusive + 1),
                        ByteRange::Unsatisfiable => (0, 0),
                    }
                };
                st.range = Some(range);
                st.offset = offset;
                st.end_exclusive = end_exclusive;
            } else {
                st.range = Some(ByteRange::Full);
                st.offset = 0;
                st.end_exclusive = self.payload.body.len();
            }
            if let Some(flag) = handle_request {
                *flag = 1;
            }
            1
        }

        fn response_headers(
            &self,
            response: Option<&mut Response>,
            response_length: Option<&mut i64>,
            _redirect_url: Option<&mut CefString>,
        ) {
            let st = self.state.lock();
            let total = self.payload.body.len();
            let range = st.range.unwrap_or(ByteRange::Full);
            let mut resp_len = 0i64;

            if let Some(resp) = response {
                if !st.origin.is_empty() && !st.origin.eq_ignore_ascii_case("null") {
                    resp.set_header_by_name(
                        Some(&CefString::from("Access-Control-Allow-Origin")),
                        Some(&CefString::from(st.origin.as_str())),
                        1,
                    );
                    resp.set_header_by_name(
                        Some(&CefString::from("Access-Control-Allow-Credentials")),
                        Some(&CefString::from("true")),
                        1,
                    );
                    resp.set_header_by_name(
                        Some(&CefString::from("Vary")),
                        Some(&CefString::from("Origin")),
                        1,
                    );
                } else {
                    resp.set_header_by_name(
                        Some(&CefString::from("Access-Control-Allow-Origin")),
                        Some(&CefString::from("*")),
                        1,
                    );
                }
                resp.set_header_by_name(
                    Some(&CefString::from("Access-Control-Allow-Methods")),
                    Some(&CefString::from("GET, HEAD, POST, PUT, DELETE, OPTIONS")),
                    1,
                );
                let allow_headers = if st.req_headers.is_empty() {
                    "*"
                } else {
                    st.req_headers.as_str()
                };
                resp.set_header_by_name(
                    Some(&CefString::from("Access-Control-Allow-Headers")),
                    Some(&CefString::from(allow_headers)),
                    1,
                );
                resp.set_header_by_name(
                    Some(&CefString::from("Cross-Origin-Resource-Policy")),
                    Some(&CefString::from("cross-origin")),
                    1,
                );
                resp.set_header_by_name(
                    Some(&CefString::from("Cache-Control")),
                    Some(&CefString::from("no-store")),
                    1,
                );

                if st.is_options {
                    resp.set_status(204);
                    resp.set_status_text(Some(&CefString::from("No Content")));
                    resp.set_header_by_name(
                        Some(&CefString::from("Access-Control-Max-Age")),
                        Some(&CefString::from("86400")),
                        1,
                    );
                    resp.set_header_by_name(
                        Some(&CefString::from("Content-Length")),
                        Some(&CefString::from("0")),
                        1,
                    );
                } else {
                    match range {
                        ByteRange::Unsatisfiable => {
                            resp.set_status(416);
                            resp.set_status_text(Some(&CefString::from("Range Not Satisfiable")));
                            let cr = format!("bytes */{total}");
                            resp.set_header_by_name(
                                Some(&CefString::from("Content-Range")),
                                Some(&CefString::from(cr.as_str())),
                                1,
                            );
                            resp.set_header_by_name(
                                Some(&CefString::from("Content-Length")),
                                Some(&CefString::from("0")),
                                1,
                            );
                        }
                        ByteRange::Partial {
                            start,
                            end_inclusive,
                        } => {
                            let slice_len = end_inclusive - start + 1;
                            resp.set_status(206);
                            resp.set_status_text(Some(&CefString::from("Partial Content")));
                            resp.set_mime_type(Some(&CefString::from(
                                self.payload.mime_type.as_str(),
                            )));
                            if let Some(cs) = self.payload.charset.as_deref() {
                                resp.set_charset(Some(&CefString::from(cs)));
                            }
                            resp.set_header_by_name(
                                Some(&CefString::from("Accept-Ranges")),
                                Some(&CefString::from("bytes")),
                                1,
                            );
                            let cr = format!("bytes {start}-{end_inclusive}/{total}");
                            resp.set_header_by_name(
                                Some(&CefString::from("Content-Range")),
                                Some(&CefString::from(cr.as_str())),
                                1,
                            );
                            let cl = slice_len.to_string();
                            resp.set_header_by_name(
                                Some(&CefString::from("Content-Length")),
                                Some(&CefString::from(cl.as_str())),
                                1,
                            );
                            resp_len = if st.is_head { 0 } else { slice_len as i64 };
                        }
                        ByteRange::Full => {
                            resp.set_status(200);
                            resp.set_status_text(Some(&CefString::from("OK")));
                            resp.set_mime_type(Some(&CefString::from(
                                self.payload.mime_type.as_str(),
                            )));
                            if let Some(cs) = self.payload.charset.as_deref() {
                                resp.set_charset(Some(&CefString::from(cs)));
                            }
                            resp.set_header_by_name(
                                Some(&CefString::from("Accept-Ranges")),
                                Some(&CefString::from("bytes")),
                                1,
                            );
                            let cl = total.to_string();
                            resp.set_header_by_name(
                                Some(&CefString::from("Content-Length")),
                                Some(&CefString::from(cl.as_str())),
                                1,
                            );
                            resp_len = if st.is_head { 0 } else { total as i64 };
                        }
                    }
                }
            }
            if let Some(len) = response_length {
                *len = resp_len;
            }
        }

        fn skip(
            &self,
            bytes_to_skip: i64,
            bytes_skipped: Option<&mut i64>,
            _callback: Option<&mut ResourceSkipCallback>,
        ) -> i32 {
            if bytes_to_skip <= 0 {
                if let Some(s) = bytes_skipped {
                    *s = 0;
                }
                return 1;
            }
            let mut st = self.state.lock();
            let avail = st.end_exclusive.saturating_sub(st.offset);
            let skipped = avail.min(bytes_to_skip as usize);
            st.offset += skipped;
            if skipped == 0 {
                if let Some(s) = bytes_skipped {
                    *s = -2;
                }
                return 0;
            }
            if let Some(s) = bytes_skipped {
                *s = skipped as i64;
            }
            1
        }

        fn read(
            &self,
            data_out: *mut u8,
            bytes_to_read: i32,
            bytes_read: Option<&mut i32>,
            _callback: Option<&mut ResourceReadCallback>,
        ) -> i32 {
            if data_out.is_null() || bytes_to_read <= 0 {
                if let Some(r) = bytes_read {
                    *r = 0;
                }
                return 0;
            }
            let mut st = self.state.lock();
            if st.offset >= st.end_exclusive {
                if let Some(r) = bytes_read {
                    *r = 0;
                }
                return 0;
            }
            let avail = st.end_exclusive - st.offset;
            let n = avail.min(bytes_to_read as usize);
            unsafe {
                ptr::copy_nonoverlapping(self.payload.body.as_ptr().add(st.offset), data_out, n);
            }
            st.offset += n;
            if let Some(r) = bytes_read {
                *r = n as i32;
            }
            1
        }
    }
}

fn resolve_page_host(
    current_host: &RwLock<String>,
    frame: Option<&Frame>,
    req: &Request,
) -> String {
    let host = current_host.read().clone();
    if !host.is_empty() {
        return host;
    }
    if let Some(f) = frame {
        let frame_url = cef_userfree_to_string(&f.url());
        if let Some(h) = extract_host(&frame_url) {
            return h;
        }
    }
    let ref_url = cef_userfree_to_string(&req.referrer_url());
    extract_host(&ref_url).unwrap_or_default()
}

fn strip_response_headers(resp: &mut Response, to_strip: &[String]) {
    if to_strip.is_empty() || resp.is_read_only() != 0 {
        return;
    }
    let strip_set: HashSet<String> = to_strip
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .collect();
    if strip_set.is_empty() {
        return;
    }
    let mut current = CefStringMultimap::new();
    resp.header_map(Some(&mut current));
    let mut filtered = CefStringMultimap::new();
    let mut removed_any = false;
    for (key, values) in current {
        if strip_set.contains(&key.to_ascii_lowercase()) {
            removed_any = true;
            continue;
        }
        for val in values {
            filtered.append(&key, &val);
        }
    }
    if removed_any {
        resp.set_header_map(Some(&mut filtered));
    }
}

wrap_resource_request_handler! {
    struct AronaResourceRequestHandler {
        tab_id: TabId,
        current_host: Arc<RwLock<String>>,
        adblock: Arc<RwLock<Arc<AdblockEngine>>>,
        tx: flume::Sender<WebEvent>,
        redirect_payload: Arc<Mutex<Option<Arc<ParsedDataUri>>>>,
    }

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            *self.redirect_payload.lock() = None;
            let Some(req) = request else {
                return ReturnValue::CONTINUE;
            };
            use cef::sys::cef_resource_type_t as Rt;
            let rt = cef::sys::cef_resource_type_t::from(req.resource_type());
            // Top-level documents only get here for YouTube HTML pruning: never block them.
            if matches!(rt, Rt::RT_MAIN_FRAME) {
                return ReturnValue::CONTINUE;
            }
            let url = cef_userfree_to_string(&req.url());
            // pximg.net rejects requests without a pixiv.net Referer (Pixiv Tweaks downloads).
            if url.contains("pximg.net")
                && extract_host(&url).is_some_and(|h| h == "pximg.net" || h.ends_with(".pximg.net"))
            {
                req.set_referrer(
                    Some(&CefString::from("https://www.pixiv.net/")),
                    ReferrerPolicy::default(),
                );
                return ReturnValue::CONTINUE;
            }
            if skip_adblock_url(&url) || !is_web_scheme(&url) {
                return ReturnValue::CONTINUE;
            }
            let engine = Arc::clone(&*self.adblock.read());
            if !engine.is_enabled() {
                return ReturnValue::CONTINUE;
            }
            let page_host = self.current_host.read().clone();
            let kind = match rt {
                Rt::RT_SCRIPT | Rt::RT_WORKER | Rt::RT_SHARED_WORKER | Rt::RT_SERVICE_WORKER => {
                    RequestKind::Script
                }
                Rt::RT_IMAGE | Rt::RT_FAVICON => RequestKind::Image,
                Rt::RT_STYLESHEET => RequestKind::Stylesheet,
                Rt::RT_XHR => RequestKind::Xhr,
                Rt::RT_MEDIA => RequestKind::Media,
                Rt::RT_SUB_FRAME => RequestKind::Subdocument,
                _ => RequestKind::Other,
            };
            match engine.check_network_decision(&url, &page_host, kind) {
                NetworkDecision::Block => {
                    if matches!(
                        rt,
                        Rt::RT_IMAGE
                            | Rt::RT_FAVICON
                            | Rt::RT_SUB_FRAME
                            | Rt::RT_OBJECT
                            | Rt::RT_SCRIPT
                    ) && let Some(b) = browser
                    {
                        let should_schedule = {
                            let mut map = pending_collapse_urls().lock();
                            let urls = map.entry(b.identifier()).or_default();
                            let was_empty = urls.is_empty();
                            if urls.len() < 128 && !urls.contains(&url) {
                                urls.push(url.clone());
                            }
                            was_empty && !urls.is_empty()
                        };
                        if should_schedule {
                            let mut task = FlushCollapseUrlsTask::new((*b).clone());
                            let _ = post_delayed_task(ThreadId::UI, Some(&mut task), 100);
                        }
                    }
                    let _ = self.tx.send(WebEvent::AdBlocked {
                        tab_id: self.tab_id,
                        url,
                        host: page_host,
                    });
                    return ReturnValue::CANCEL;
                }
                NetworkDecision::Redirect(data_uri) => {
                    let _ = self.tx.send(WebEvent::AdBlocked {
                        tab_id: self.tab_id,
                        url,
                        host: page_host,
                    });
                    // Serve via `resource_handler` with CORS + Range support rather than redirecting
                    // to a `data:` URL, which Chromium blocks on CORS `fetch`/`XHR` and some media loads.
                    if let Some(parsed) = parse_data_uri(&data_uri) {
                        *self.redirect_payload.lock() = Some(Arc::new(parsed));
                    } else {
                        req.set_url(Some(&CefString::from(data_uri.as_str())));
                    }
                }
                NetworkDecision::RewriteUrl(rewritten) => {
                    req.set_url(Some(&CefString::from(rewritten.as_str())));
                }
                NetworkDecision::Allow => {}
            }
            ReturnValue::CONTINUE
        }

        fn resource_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let payload = self.redirect_payload.lock().take()?;
            Some(AronaRedirectResourceHandler::new(
                payload,
                Arc::new(Mutex::new(RedirectResponseState::default())),
            ))
        }

        fn on_resource_response(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            response: Option<&mut Response>,
        ) -> i32 {
            let Some(resp) = response else {
                return 0;
            };
            if resp.is_read_only() != 0 {
                return 0;
            }
            let Some(req) = request else {
                return 0;
            };
            // Leave top-level document headers alone (see `on_before_resource_load`).
            if matches!(
                cef::sys::cef_resource_type_t::from(req.resource_type()),
                cef::sys::cef_resource_type_t::RT_MAIN_FRAME
            ) {
                return 0;
            }
            let engine = Arc::clone(&*self.adblock.read());
            if !engine.is_enabled() {
                return 0;
            }
            let url = cef_userfree_to_string(&req.url());
            if skip_adblock_url(&url) || !is_web_scheme(&url) {
                return 0;
            }
            let page_host = resolve_page_host(&self.current_host, frame.as_deref(), req);
            if !page_host.is_empty() && engine.is_host_allowlisted(&page_host) {
                return 0;
            }
            let source_url = if page_host.is_empty() {
                String::new()
            } else {
                format!("https://{page_host}/")
            };
            let to_strip = engine.response_headers_to_strip(&url, &source_url);
            if !to_strip.is_empty() {
                strip_response_headers(resp, &to_strip);
            }
            0
        }

        fn resource_response_filter(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            response: Option<&mut Response>,
        ) -> Option<ResponseFilter> {
            let req = request?;
            let resp = response?;
            let url = cef_userfree_to_string(&req.url());
            if skip_adblock_url(&url) {
                return None;
            }
            let status = resp.status();
            if status != 0 && !(200..300).contains(&status) {
                return None;
            }
            let content_len = cef_userfree_to_string(
                &resp.header_by_name(Some(&CefString::from("content-length"))),
            );
            if let Ok(len) = content_len.trim().parse::<usize>()
                && len > MAX_FILTER_BYTES
            {
                return None;
            }
            // Classify first: >95% of responses need no filtering, so skip engine/host work.
            let mime = cef_userfree_to_string(&resp.mime_type());
            let mode = classify_prune_mode(&mime, &url)?;
            let engine = Arc::clone(&*self.adblock.read());
            if !engine.is_enabled() {
                return None;
            }
            // For a top-level document, `current_host` is still the previous page's.
            let page_host = if matches!(
                cef::sys::cef_resource_type_t::from(req.resource_type()),
                cef::sys::cef_resource_type_t::RT_MAIN_FRAME
            ) {
                extract_host(&url).unwrap_or_default()
            } else {
                resolve_page_host(&self.current_host, frame.as_deref(), req)
            };
            if !page_host.is_empty() && engine.is_host_allowlisted(&page_host) {
                return None;
            }
            Some(create_body_prune_filter(mode))
        }
    }
}

static ALLOWED_PAGES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn allowed_pages() -> &'static Mutex<HashSet<String>> {
    ALLOWED_PAGES.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Lets a page through that a filter list blocks as a whole (by host, until Arona closes).
pub(in crate::cef_backend) fn allow_page(url: &str) {
    if let Some(host) = extract_host(url) {
        allowed_pages().lock().insert(host);
    }
}

/// Cancels a navigation to a desktop app's link and reports it as `ExternalAppRequested`.
/// Returns false for links the browser handles itself.
pub(super) fn intercept_external_app(
    tx: &flume::Sender<WebEvent>,
    tab_id: TabId,
    url: &str,
    frame: Option<&Frame>,
    fallback_host: &str,
    user_gesture: bool,
) -> bool {
    if arona_core::url_util::external_app_scheme(url).is_none() {
        return false;
    }
    // The site that asks is the frame's own page; blank frames count as the page around them.
    let mut current = frame.cloned();
    let mut host = None;
    while let Some(f) = current {
        host = extract_host(&cef_userfree_to_string(&f.url()));
        if host.is_some() {
            break;
        }
        current = f.parent();
    }
    let _ = tx.send(WebEvent::ExternalAppRequested {
        tab_id,
        url: url.to_owned(),
        host: host.unwrap_or_else(|| fallback_host.to_owned()),
        user_gesture,
    });
    true
}

wrap_request_handler! {
    pub(super) struct AronaRequestHandler {
        tab_id: TabId,
        current_host: Arc<RwLock<String>>,
        adblock: Arc<RwLock<Arc<AdblockEngine>>>,
        doc_start_bundle_cache: Arc<Mutex<Option<(String, u64, String)>>>,
        tx: flume::Sender<WebEvent>,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            user_gesture: i32,
            is_redirect: i32,
        ) -> i32 {
            let Some(frame) = frame else {
                return 0;
            };
            // Sign-in pages also open apps from hidden frames, so this covers every frame.
            let target = request
                .as_ref()
                .map(|r| cef_userfree_to_string(&r.url()))
                .unwrap_or_default();
            if intercept_external_app(
                &self.tx,
                self.tab_id,
                &target,
                Some(&*frame),
                &self.current_host.read().clone(),
                user_gesture != 0,
            ) {
                return 1;
            }
            if frame.is_main() == 0 {
                // The frame's own bundle, in place before its first script (see `bundle_mailbox`).
                if is_web_url(&target) {
                    let engine = Arc::clone(&*self.adblock.read());
                    let page_host = self.current_host.read().clone();
                    // An empty bundle also removes one from before the user turned blocking off here.
                    let bundle = if engine.is_host_allowlisted(&page_host) {
                        String::new()
                    } else {
                        build_document_start_bundle(&engine, &target)
                    };
                    bundle_mailbox::put(strip_url_fragment(&target), &bundle);
                }
                return 0;
            }
            if let Some(b) = browser.as_ref() {
                pending_collapse_urls().lock().remove(&b.identifier());
            }
            let Some(req) = request else {
                return 0;
            };
            let url = cef_userfree_to_string(&req.url());
            if url.is_empty() || url.eq_ignore_ascii_case("about:blank") {
                return 0;
            }
            let page_host = self.current_host.read().clone();
            let engine = Arc::clone(&*self.adblock.read());
            // A page that a filter list blocks as a whole needs the user's OK, even after a click.
            let blocked_page = engine.is_blocked_page(&url);
            let allowed_page = blocked_page
                && extract_host(&url).is_some_and(|h| allowed_pages().lock().contains(&h));
            if blocked_page && !allowed_page {
                let _ = self.tx.send(WebEvent::PageBlocked {
                    tab_id: self.tab_id,
                    url,
                });
                return 1;
            }
            if !allowed_page && (is_redirect != 0 || user_gesture == 0) {
                let pop_decision = engine.check_network_decision(
                    &url,
                    &page_host,
                    RequestKind::Popup,
                );
                let net_decision = if matches!(pop_decision, NetworkDecision::Allow) {
                    engine.check_network_decision(
                        &url,
                        &page_host,
                        RequestKind::Unknown,
                    )
                } else {
                    pop_decision
                };
                if matches!(
                    net_decision,
                    NetworkDecision::Block | NetworkDecision::Redirect(_)
                ) {
                    let _ = self.tx.send(WebEvent::AdBlocked {
                        tab_id: self.tab_id,
                        url,
                        host: page_host,
                    });

                    return 1;
                }
            }

            if let NetworkDecision::RewriteUrl(new_url) = engine.check_network_decision(
                &url,
                &page_host,
                RequestKind::Document,
            ) && new_url != url
                && cef_userfree_to_string(&req.method()).eq_ignore_ascii_case("GET")
            {
                frame.load_url(Some(&CefString::from(new_url.as_str())));
                return 1;
            }

            // Put the document_start bundle where the page process reads it in
            // `on_context_created`, before any page script.
            let target_url = strip_url_fragment(&url);
            let bundle = build_document_start_bundle(&engine, &url);
            bundle_mailbox::put(target_url, &bundle);
            *self.doc_start_bundle_cache.lock() = Some((
                target_url.to_owned(),
                engine.source_key(),
                bundle,
            ));
            0
        }

        fn on_open_urlfrom_tab(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            target_url: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            user_gesture: i32,
        ) -> i32 {
            if matches!(
                target_disposition,
                WindowOpenDisposition::NEW_BACKGROUND_TAB
                    | WindowOpenDisposition::NEW_FOREGROUND_TAB
                    | WindowOpenDisposition::NEW_WINDOW
            ) {
                let url = target_url.map(cef_str_to_string).unwrap_or_default();
                let page_host = self.current_host.read().clone();
                if intercept_external_app(&self.tx, self.tab_id, &url, None, &page_host, user_gesture != 0) {
                    return 1;
                }
                if self.adblock.read().should_block_popup(
                    &url,
                    &page_host,
                    user_gesture != 0,
                    target_disposition == WindowOpenDisposition::NEW_WINDOW,
                ) {
                    let _ = self.tx.send(WebEvent::AdBlocked {
                        tab_id: self.tab_id,
                        url,
                        host: page_host,
                    });

                    return 1;
                }
                if !url.is_empty() && !url.eq_ignore_ascii_case("about:blank") {
                    let _ = self.tx.send(WebEvent::NewWindowRequested {
                        tab_id: self.tab_id,
                        url,
                        activate: target_disposition != WindowOpenDisposition::NEW_BACKGROUND_TAB,
                    });
                }
                return 1;
            }
            0
        }

        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            is_navigation: i32,
            _is_download: i32,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            // Never block top-level document navigations; filter subresources and sub-frame
            // navigations. YouTube watch/shorts HTML still gets a handler, but only so its
            // inline ad data is pruned (the handler never cancels main-frame requests).
            let url = request.map(|r| cef_userfree_to_string(&r.url())).unwrap_or_default();
            if is_navigation != 0
                && frame.as_ref().is_none_or(|f| f.is_main() != 0)
                && !is_youtube_html_url(&url)
            {
                return None;
            }
            if !self.adblock.read().is_enabled() || skip_adblock_url(&url) {
                return None;
            }
            Some(AronaResourceRequestHandler::new(
                self.tab_id,
                Arc::clone(&self.current_host),
                Arc::clone(&self.adblock),
                self.tx.clone(),
                Arc::new(Mutex::new(None)),
            ))
        }
    }
}
