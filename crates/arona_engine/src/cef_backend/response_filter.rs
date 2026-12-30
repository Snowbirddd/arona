//! Native CEF [`ResponseFilter`] for streaming body pruning of HLS SSAI ads, VAST/VMAP XML and
//! YouTube's ad data.
//!
//! Operates strictly on bounded text/manifest responses (hard 2 MB memory cap; any response
//! exceeding 2 MB immediately transitions to unmodified pass-through) and never attaches to
//! binary media, image, or font MIME types. YouTube pages are streamed, see [`HtmlPruner`].

use std::sync::Arc;

use cef::*;
use parking_lot::Mutex;

/// Maximum response size buffered for body pruning (2 MiB).
/// Responses larger than this immediately pass through unmodified to guarantee bounded memory.
pub(super) const MAX_FILTER_BYTES: usize = 2 * 1024 * 1024;

const HLS_AD_MARKERS: &[&str] = &[
    "stitched-ad",
    "ad-break",
    "scte35-out",
    "amazon-adsystem",
    "doubleclick",
    "googlesyndication",
    "freewheel",
    "fwmrm",
    "dai.google.com",
    "spotx",
    "springserve",
    "pubmatic",
    "adnxs",
    "ima3",
];

const DATERANGE_AD_MARKERS: &[&str] = &[
    "com.apple.hls.interstitial",
    "scte35-out",
    "x-ad-",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BodyPruneMode {
    HlsPlaylist,
    VastVmapXml,
    YoutubeAdJson,
    YoutubeHtml,
}

const YOUTUBE_AD_JSON_KEYS: &[&str] = &[
    "adPlacements",
    "playerAds",
    "adSlots",
    "adBreakHeartbeatParams",
];

fn is_youtube_host(url: &str) -> Option<url::Url> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let is_yt = host.eq_ignore_ascii_case("youtube.com")
        || host.to_ascii_lowercase().ends_with(".youtube.com");
    is_yt.then_some(parsed)
}

fn is_youtube_ad_json_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    let known = ["youtube.com", "youtube-nocookie.com", "youtubekids.com"]
        .iter()
        .any(|d| host == *d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.')));
    let path = parsed.path();
    known
        && (path == "/playlist"
            || path.rsplit('/').next() == Some("reel_watch_sequence")
            || ["player", "next", "get_watch", "navigation/resolve_url"]
                .iter()
                .any(|p| path.ends_with(&format!("/youtubei/v1/{p}"))))
}

pub(super) fn is_youtube_html_url(url: &str) -> bool {
    is_youtube_host(url).is_some_and(|parsed| {
        let path = parsed.path();
        path.starts_with("/watch") || path.starts_with("/shorts") || path.starts_with("/embed")
    })
}

/// Classifies whether a response should have [`AronaBodyPruneFilter`] attached based on its
/// MIME type and URL. Rejects all binary video/image/font/audio MIME types.
pub(super) fn classify_prune_mode(mime_type: &str, url: &str) -> Option<BodyPruneMode> {
    let mime = mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    if mime == "application/json" && is_youtube_ad_json_url(url) {
        return Some(BodyPruneMode::YoutubeAdJson);
    }
    if mime == "text/html" && is_youtube_html_url(url) {
        return Some(BodyPruneMode::YoutubeHtml);
    }

    // Never attach to binary video, image, font, or non-playlist audio MIME types.
    if mime.starts_with("video/")
        || mime.starts_with("image/")
        || mime.starts_with("font/")
        || (mime.starts_with("audio/")
            && mime != "audio/mpegurl"
            && mime != "audio/x-mpegurl")
        || matches!(
            mime.as_str(),
            "application/pdf"
                | "application/zip"
                | "application/gzip"
                | "application/wasm"
                | "application/font-woff"
                | "application/font-woff2"
                | "application/vnd.ms-fontobject"
                | "application/x-font-ttf"
                | "application/x-font-otf"
                | "text/html"
                | "application/xhtml+xml"
                | "text/css"
                | "application/javascript"
                | "text/javascript"
                | "application/json"
        )
    {
        return None;
    }

    if matches!(
        mime.as_str(),
        "application/vnd.apple.mpegurl"
            | "application/x-mpegurl"
            | "audio/mpegurl"
            | "audio/x-mpegurl"
    ) {
        return Some(BodyPruneMode::HlsPlaylist);
    }

    if matches!(
        mime.as_str(),
        "application/xml" | "text/xml" | "application/vast+xml" | "application/vmap+xml"
    ) {
        return Some(BodyPruneMode::VastVmapXml);
    }

    let url_path = url.split(['?', '#']).next().unwrap_or("");
    if url_path
        .get(url_path.len().saturating_sub(5)..)
        .is_some_and(|ext| ext.eq_ignore_ascii_case(".m3u8"))
    {
        return Some(BodyPruneMode::HlsPlaylist);
    }

    None
}

fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn has_hls_ad_marker(line: &str) -> bool {
    HLS_AD_MARKERS.iter().any(|m| contains_ascii_ci(line, m))
}

fn is_ad_daterange(line: &str) -> bool {
    line.trim_start().starts_with("#EXT-X-DATERANGE")
        && (DATERANGE_AD_MARKERS
            .iter()
            .any(|m| contains_ascii_ci(line, m))
            || has_hls_ad_marker(line))
}

/// Prunes SSAI ad blocks (`#EXT-X-DISCONTINUITY`..`#EXT-X-DISCONTINUITY`), `#EXT-X-DATERANGE`
/// interstitial/SCTE-35 tags, and matching `#EXTINF` + URI pairs from an HLS `.m3u8` playlist.
/// Returns the original bytes untouched if not `#EXTM3U` or if no ad markers match.
pub(super) fn prune_m3u8(bytes: &[u8]) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return bytes.to_vec();
    };
    let trimmed_start = text.trim_start_matches('\u{feff}').trim_start();
    if !trimmed_start.starts_with("#EXTM3U") {
        return bytes.to_vec();
    }

    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_nl = text.ends_with('\n');

    let mut out: Vec<&str> = Vec::new();
    let mut in_disc = false;
    let mut disc_lines: Vec<&str> = Vec::new();
    let mut disc_has_ad = false;
    let mut seg_lines: Vec<&str> = Vec::new();
    let mut modified = false;

    fn flush_segment<'a>(
        seg: &mut Vec<&'a str>,
        dest: &mut Vec<&'a str>,
        modified: &mut bool,
    ) {
        if seg.is_empty() {
            return;
        }
        if seg.iter().any(|l| has_hls_ad_marker(l)) {
            *modified = true;
        } else {
            dest.extend(seg.iter().copied());
        }
        seg.clear();
    }

    for line in text.lines() {
        let trimmed = line.trim();

        if trimmed == "#EXT-X-DISCONTINUITY" {
            flush_segment(&mut seg_lines, &mut out, &mut modified);
            if !in_disc {
                in_disc = true;
                disc_lines.clear();
                disc_lines.push(line);
                disc_has_ad = false;
            } else if disc_has_ad {
                // Closing discontinuity of an ad block: drop the whole ad block including both markers.
                disc_lines.clear();
                disc_has_ad = false;
                in_disc = false;
                modified = true;
            } else {
                // Previous discontinuity block had no ads: keep it and open a new block at this tag.
                out.extend(disc_lines.iter().copied());
                disc_lines.clear();
                disc_lines.push(line);
                disc_has_ad = false;
            }
            continue;
        }

        if trimmed == "#EXT-X-ENDLIST" {
            flush_segment(&mut seg_lines, &mut out, &mut modified);
            if in_disc {
                if disc_has_ad {
                    modified = true;
                } else {
                    out.extend(disc_lines.iter().copied());
                }
                disc_lines.clear();
                disc_has_ad = false;
                in_disc = false;
            }
            out.push(line);
            continue;
        }

        if in_disc {
            if has_hls_ad_marker(line) || is_ad_daterange(line) {
                disc_has_ad = true;
            }
            disc_lines.push(line);
            continue;
        }

        if is_ad_daterange(line) {
            flush_segment(&mut seg_lines, &mut out, &mut modified);
            modified = true;
            continue;
        }

        if !seg_lines.is_empty() {
            let is_tag_or_empty = trimmed.is_empty() || trimmed.starts_with('#');
            if trimmed.starts_with("#EXTINF:") {
                flush_segment(&mut seg_lines, &mut out, &mut modified);
                seg_lines.push(line);
            } else if is_tag_or_empty {
                seg_lines.push(line);
            } else {
                // Segment URI line closes the `#EXTINF` + URI pair.
                seg_lines.push(line);
                flush_segment(&mut seg_lines, &mut out, &mut modified);
            }
            continue;
        }

        if trimmed.starts_with("#EXTINF:") {
            seg_lines.push(line);
        } else {
            out.push(line);
        }
    }

    flush_segment(&mut seg_lines, &mut out, &mut modified);
    if in_disc {
        if disc_has_ad {
            modified = true;
        } else {
            out.extend(disc_lines.iter().copied());
        }
    }

    if !modified {
        return bytes.to_vec();
    }

    let mut result = out.join(eol);
    if trailing_nl && !result.is_empty() {
        result.push_str(eol);
    }
    result.into_bytes()
}

fn is_tag_boundary(b: u8) -> bool {
    b.is_ascii_whitespace() || b == b'>' || b == b'/'
}

fn match_open_tag<'t>(s: &str, tag_names: &[&'t str]) -> Option<&'t str> {
    let rest = s.strip_prefix('<')?;
    for &name in tag_names {
        if let Some(after) = rest.strip_prefix(name)
            && after.as_bytes().first().copied().is_some_and(is_tag_boundary)
        {
            return Some(name);
        }
    }
    None
}

fn match_close_tag(s: &str, tag_name: &str) -> Option<usize> {
    let rest = s.strip_prefix("</")?.strip_prefix(tag_name)?;
    let trimmed = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
    if !trimmed.starts_with('>') {
        return None;
    }
    let gt_offset = s.len() - trimmed.len() + 1;
    Some(gt_offset)
}

fn contains_xml_tag(xml: &str, tag_name: &str) -> bool {
    let mut search = xml;
    while let Some(pos) = search.find('<') {
        let candidate = &search[pos..];
        if match_open_tag(candidate, &[tag_name]).is_some() {
            return true;
        }
        search = &search[pos + 1..];
    }
    false
}

/// Scans past `<tag ...>` honoring quoted attributes, returning `(end_index, is_self_closing)`.
fn scan_open_tag_end(s: &str) -> Option<(usize, bool)> {
    let bytes = s.as_bytes();
    let mut i = 1; // skip '<'
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => {
                if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    let self_closing = i > 1 && bytes[i - 1] == b'/';
                    return Some((i + 1, self_closing));
                }
            }
        }
        i += 1;
    }
    None
}

/// Prunes `<Ad ...>...</Ad>`, `<vmap:AdBreak ...>...</vmap:AdBreak>`, and `<AdBreak ...>...</AdBreak>`
/// elements from VAST / VMAP XML payloads so players see a valid empty manifest instead of stalling.
/// Non-VAST/non-VMAP XML is returned completely unmodified.
pub(super) fn prune_vast_vmap_xml(bytes: &[u8]) -> Vec<u8> {
    let Ok(xml) = std::str::from_utf8(bytes) else {
        return bytes.to_vec();
    };

    let is_vast_or_vmap = contains_xml_tag(xml, "VAST")
        || contains_xml_tag(xml, "vmap:VMAP")
        || contains_xml_tag(xml, "VMAP");
    if !is_vast_or_vmap {
        return bytes.to_vec();
    }

    let has_ad_nodes = contains_xml_tag(xml, "Ad")
        || contains_xml_tag(xml, "vmap:AdBreak")
        || contains_xml_tag(xml, "AdBreak");
    if !has_ad_nodes {
        return bytes.to_vec();
    }

    const TARGET_TAGS: &[&str] = &["vmap:AdBreak", "AdBreak", "Ad"];

    let mut out = String::with_capacity(xml.len());
    let mut i = 0;
    let mut modified = false;

    while i < xml.len() {
        let rest = &xml[i..];
        let Some(rel_lt) = rest.find('<') else {
            out.push_str(rest);
            break;
        };
        if rel_lt > 0 {
            out.push_str(&rest[..rel_lt]);
            i += rel_lt;
        }

        let tag_slice = &xml[i..];
        if tag_slice.starts_with("<!--") {
            let end = tag_slice.find("-->").map_or(tag_slice.len(), |p| p + 3);
            out.push_str(&tag_slice[..end]);
            i += end;
            continue;
        }
        if tag_slice.starts_with("<![CDATA[") {
            let end = tag_slice.find("]]>").map_or(tag_slice.len(), |p| p + 3);
            out.push_str(&tag_slice[..end]);
            i += end;
            continue;
        }

        let Some(target) = match_open_tag(tag_slice, TARGET_TAGS) else {
            out.push('<');
            i += 1;
            continue;
        };

        let Some((open_end, self_closing)) = scan_open_tag_end(tag_slice) else {
            out.push_str(tag_slice);
            break;
        };

        modified = true;
        i += open_end;
        if self_closing {
            continue;
        }

        let mut depth: usize = 1;
        while i < xml.len() && depth > 0 {
            let inner = &xml[i..];
            let Some(next_lt) = inner.find('<') else {
                i = xml.len();
                break;
            };
            i += next_lt;
            let cur = &xml[i..];

            if cur.starts_with("<!--") {
                i += cur.find("-->").map_or(cur.len(), |p| p + 3);
            } else if cur.starts_with("<![CDATA[") {
                i += cur.find("]]>").map_or(cur.len(), |p| p + 3);
            } else if let Some(close_len) = match_close_tag(cur, target) {
                depth -= 1;
                i += close_len;
            } else if match_open_tag(cur, &[target]).is_some() {
                if let Some((nested_end, nested_self_closing)) = scan_open_tag_end(cur) {
                    if !nested_self_closing {
                        depth += 1;
                    }
                    i += nested_end;
                } else {
                    i = xml.len();
                }
            } else {
                i += 1;
            }
        }
    }

    if !modified {
        bytes.to_vec()
    } else {
        out.into_bytes()
    }
}

fn transform_body(mode: BodyPruneMode, bytes: &[u8]) -> Vec<u8> {
    match mode {
        BodyPruneMode::HlsPlaylist => prune_m3u8(bytes),
        BodyPruneMode::VastVmapXml => prune_vast_vmap_xml(bytes),
        BodyPruneMode::YoutubeAdJson => prune_youtube_ad_json(bytes),
        // Streamed instead, see `HtmlPruner`.
        BodyPruneMode::YoutubeHtml => bytes.to_vec(),
    }
}

/// Strips the ad keys from the player data inside a YouTube page (uBO `##^` style) before the page's
/// scripts can read them. Everything else passes through as it arrives: the browser needs the head
/// of the page early, long before the last byte.
#[derive(Default)]
struct HtmlPruner {
    stage: HtmlStage,
    /// Not passed on yet: the last bytes, in case the marker starts in them, or the player data.
    held: Vec<u8>,
}

#[derive(Default)]
enum HtmlStage {
    #[default]
    BeforeData,
    InData(JsonObject),
    AfterData,
}

/// Position in a JSON object that arrives in pieces.
#[derive(Default)]
struct JsonObject {
    depth: usize,
    in_string: bool,
    escaped: bool,
}

impl JsonObject {
    /// Index just past the closing brace, if it is in `bytes`. `Some(0)` if no object starts here.
    fn end(&mut self, bytes: &[u8]) -> Option<usize> {
        for (i, &b) in bytes.iter().enumerate() {
            if self.in_string {
                match b {
                    _ if self.escaped => self.escaped = false,
                    b'\\' => self.escaped = true,
                    b'"' => self.in_string = false,
                    _ => {}
                }
                continue;
            }
            match b {
                b'"' if self.depth > 0 => self.in_string = true,
                b'{' => self.depth += 1,
                b'}' if self.depth > 1 => self.depth -= 1,
                b'}' if self.depth == 1 => return Some(i + 1),
                _ if self.depth == 0 => return Some(0),
                _ => {}
            }
        }
        None
    }
}

impl HtmlPruner {
    const MARKER: &[u8] = b"var ytInitialPlayerResponse = ";

    fn push(&mut self, input: &[u8], out: &mut Vec<u8>) {
        match &mut self.stage {
            HtmlStage::BeforeData => {
                self.held.extend_from_slice(input);
                let len = Self::MARKER.len();
                let found = self.held.windows(len).position(|w| w[0] == b'v' && w == Self::MARKER);
                match found {
                    Some(at) => {
                        let rest = self.held.split_off(at + len);
                        out.append(&mut self.held);
                        self.stage = HtmlStage::InData(JsonObject::default());
                        self.push(&rest, out);
                    }
                    None => {
                        let safe = self.held.len().saturating_sub(len - 1);
                        out.extend(self.held.drain(..safe));
                    }
                }
            }
            HtmlStage::InData(object) => match object.end(input) {
                Some(end) => {
                    self.held.extend_from_slice(&input[..end]);
                    out.extend(prune_youtube_ad_json(&std::mem::take(&mut self.held)));
                    out.extend_from_slice(&input[end..]);
                    self.stage = HtmlStage::AfterData;
                }
                None if self.held.len() + input.len() > MAX_FILTER_BYTES => {
                    out.append(&mut self.held);
                    out.extend_from_slice(input);
                    self.stage = HtmlStage::AfterData;
                }
                None => self.held.extend_from_slice(input),
            },
            HtmlStage::AfterData => out.extend_from_slice(input),
        }
    }

    /// The page is complete: whatever is still held goes out as it is.
    fn finish(&mut self, out: &mut Vec<u8>) {
        out.append(&mut self.held);
        self.stage = HtmlStage::AfterData;
    }
}

fn strip_youtube_ad_keys(v: &mut serde_json::Value) -> bool {
    let Some(obj) = v.as_object_mut() else {
        return false;
    };
    let mut removed = false;
    for key in YOUTUBE_AD_JSON_KEYS {
        removed |= obj.remove(*key).is_some();
    }
    removed
}

/// Drops `adSlotRenderer` items from every `contents` array, at any depth.
fn drop_youtube_ad_slots(v: &mut serde_json::Value) -> bool {
    use serde_json::Value;
    let mut removed = false;
    match v {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if let (true, Value::Array(items)) = (key == "contents", &mut *child) {
                    let before = items.len();
                    items.retain(|i| !i.as_object().is_some_and(|o| o.contains_key("adSlotRenderer")));
                    removed |= items.len() != before;
                }
                removed |= drop_youtube_ad_slots(child);
            }
        }
        Value::Array(items) => {
            for child in items {
                removed |= drop_youtube_ad_slots(child);
            }
        }
        _ => {}
    }
    removed
}

fn prune_youtube_response(v: &mut serde_json::Value) -> bool {
    use serde_json::Value;
    let mut removed = strip_youtube_ad_keys(v);
    for path in [
        "/playerResponse",
        "/endpoint/watchEndpoint/unserializedPrefetchData/playerResponse",
    ] {
        if let Some(p) = v.pointer_mut(path) {
            removed |= strip_youtube_ad_keys(p);
        }
    }
    // Shorts feed entries that are ads.
    for path in ["/entries", "/reelWatchSequenceResponse/entries"] {
        if let Some(Value::Array(items)) = v.pointer_mut(path) {
            let before = items.len();
            items.retain(|e| {
                !e.pointer("/command/reelWatchEndpoint/adClientParams/isAd")
                    .is_some_and(|ad| *ad != Value::Bool(false))
            });
            removed |= items.len() != before;
        }
    }
    removed | drop_youtube_ad_slots(v)
}

/// Removes ad payloads from YouTube's `youtubei/v1` JSON responses (mirroring uBlock Origin's
/// `json-prune` before page scripts read them). The rules are shape-based, not per endpoint.
fn prune_youtube_ad_json(bytes: &[u8]) -> Vec<u8> {
    // Most responses carry no ads: skip the full parse and re-serialize.
    let has_marker = std::str::from_utf8(bytes).is_ok_and(|text| {
        YOUTUBE_AD_JSON_KEYS
            .iter()
            .chain(&["adSlotRenderer", "isAd"])
            .any(|k| text.contains(k))
    });
    if !has_marker {
        return bytes.to_vec();
    }
    let Ok(mut val) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return bytes.to_vec();
    };
    let removed = match &mut val {
        serde_json::Value::Array(items) => {
            let mut removed = false;
            for item in items {
                removed |= prune_youtube_response(item);
            }
            removed
        }
        v => prune_youtube_response(v),
    };
    if !removed {
        return bytes.to_vec();
    }
    serde_json::to_vec(&val).unwrap_or_else(|_| bytes.to_vec())
}

enum FilterState {
    Buffering { buf: Vec<u8> },
    Passthrough { buf: Vec<u8>, offset: usize },
    Draining { transformed: Vec<u8>, offset: usize },
    /// `out` is ready to be passed on, from `offset`.
    Streaming { pruner: HtmlPruner, out: Vec<u8>, offset: usize },
    Done,
}

/// Pure-Rust streaming state machine backing [`AronaBodyPruneFilter`].
pub(super) struct BodyPruneFilterCore {
    mode: BodyPruneMode,
    max_bytes: usize,
    state: FilterState,
    /// The last call filled CEF's whole output buffer.
    filled: bool,
    /// The response has arrived completely.
    ended: bool,
}

impl BodyPruneFilterCore {
    pub(super) fn new(mode: BodyPruneMode) -> Self {
        Self::with_max_bytes(mode, MAX_FILTER_BYTES)
    }

    pub(super) fn with_max_bytes(mode: BodyPruneMode, max_bytes: usize) -> Self {
        Self {
            mode,
            max_bytes,
            filled: false,
            ended: false,
            state: match mode {
                BodyPruneMode::YoutubeHtml => {
                    FilterState::Streaming { pruner: HtmlPruner::default(), out: Vec::new(), offset: 0 }
                }
                _ => FilterState::Buffering { buf: Vec::new() },
            },
        }
    }

    /// Processes a single CEF `filter(...)` invocation, returning `(data_in_read, data_out_written, status)`.
    pub(super) fn filter_chunk(
        &mut self,
        data_in: Option<&[u8]>,
        data_out: Option<&mut [u8]>,
    ) -> (usize, usize, ResponseFilterStatus) {
        let in_slice = data_in.unwrap_or(&[]);
        let out_buf = data_out.unwrap_or(&mut []);
        // No input means the response is complete, unless the last call filled the output buffer:
        // then CEF only comes back for the rest, and more input may follow.
        self.ended |= in_slice.is_empty() && !self.filled;
        let size = out_buf.len();
        let result = self.step(in_slice, out_buf);
        self.filled = size > 0 && result.1 == size;
        result
    }

    fn step(&mut self, in_slice: &[u8], out_buf: &mut [u8]) -> (usize, usize, ResponseFilterStatus) {
        if let FilterState::Buffering { buf } = &mut self.state {
            if !in_slice.is_empty() {
                if buf.len().saturating_add(in_slice.len()) <= self.max_bytes {
                    buf.extend_from_slice(in_slice);
                    return (in_slice.len(), 0, ResponseFilterStatus::NEED_MORE_DATA);
                }
                // Exceeded 2 MB cap: immediately switch to unmodified pass-through.
                let taken = std::mem::take(buf);
                self.state = FilterState::Passthrough {
                    buf: taken,
                    offset: 0,
                };
            } else {
                let transformed = transform_body(self.mode, buf);
                self.state = FilterState::Draining {
                    transformed,
                    offset: 0,
                };
            }
        }

        match &mut self.state {
            FilterState::Buffering { .. } => unreachable!(),
            FilterState::Streaming { pruner, out, offset } => {
                if self.ended {
                    pruner.finish(out);
                } else {
                    pruner.push(in_slice, out);
                }
                let n = (out.len() - *offset).min(out_buf.len());
                out_buf[..n].copy_from_slice(&out[*offset..*offset + n]);
                *offset += n;
                if *offset < out.len() {
                    return (in_slice.len(), n, ResponseFilterStatus::NEED_MORE_DATA);
                }
                out.clear();
                *offset = 0;
                if self.ended {
                    self.state = FilterState::Done;
                    return (0, n, ResponseFilterStatus::DONE);
                }
                (in_slice.len(), n, ResponseFilterStatus::NEED_MORE_DATA)
            }
            FilterState::Passthrough { buf, offset } => {
                let mut written = 0;
                if *offset < buf.len() && !out_buf.is_empty() {
                    let avail = buf.len() - *offset;
                    let n = avail.min(out_buf.len());
                    out_buf[..n].copy_from_slice(&buf[*offset..*offset + n]);
                    *offset += n;
                    written += n;
                    if *offset >= buf.len() {
                        *buf = Vec::new();
                        *offset = 0;
                    }
                }

                let mut read = 0;
                if *offset >= buf.len() && !in_slice.is_empty() && written < out_buf.len() {
                    let n = in_slice.len().min(out_buf.len() - written);
                    out_buf[written..written + n].copy_from_slice(&in_slice[..n]);
                    read = n;
                    written += n;
                }

                if self.ended && *offset >= buf.len() {
                    self.state = FilterState::Done;
                    (0, written, ResponseFilterStatus::DONE)
                } else {
                    (read, written, ResponseFilterStatus::NEED_MORE_DATA)
                }
            }
            FilterState::Draining {
                transformed,
                offset,
            } => {
                let avail = transformed.len().saturating_sub(*offset);
                let n = avail.min(out_buf.len());
                if n > 0 {
                    out_buf[..n].copy_from_slice(&transformed[*offset..*offset + n]);
                    *offset += n;
                }
                if *offset >= transformed.len() || (avail > 0 && out_buf.is_empty()) {
                    self.state = FilterState::Done;
                    (0, n, ResponseFilterStatus::DONE)
                } else {
                    (0, n, ResponseFilterStatus::NEED_MORE_DATA)
                }
            }
            FilterState::Done => (in_slice.len(), 0, ResponseFilterStatus::DONE),
        }
    }
}

wrap_response_filter! {
    pub(super) struct AronaBodyPruneFilter {
        core: Arc<Mutex<BodyPruneFilterCore>>,
    }

    impl ResponseFilter {
        fn init_filter(&self) -> i32 {
            1
        }

        fn filter(
            &self,
            data_in: Option<&mut Vec<u8>>,
            data_in_read: Option<&mut usize>,
            data_out: Option<&mut Vec<u8>>,
            data_out_written: Option<&mut usize>,
        ) -> ResponseFilterStatus {
            let in_slice = data_in.as_deref().map(Vec::as_slice);
            let out_slice = data_out.map(Vec::as_mut_slice);
            let (read, written, status) = self.core.lock().filter_chunk(in_slice, out_slice);
            if let Some(r) = data_in_read {
                *r = read;
            }
            if let Some(w) = data_out_written {
                *w = written;
            }
            status
        }
    }
}

pub(super) fn create_body_prune_filter(mode: BodyPruneMode) -> ResponseFilter {
    AronaBodyPruneFilter::new(Arc::new(Mutex::new(BodyPruneFilterCore::new(mode))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds a response through the way CEF does (`ResponseFilterWrapper::Filter` and `Drain`), with
    /// `in_chunk` bytes arriving at a time and an output buffer of `buffer` bytes.
    fn run_streaming(
        mode: BodyPruneMode,
        max_bytes: usize,
        input: &[u8],
        in_chunk: usize,
        buffer: usize,
    ) -> Vec<u8> {
        let mut core = BodyPruneFilterCore::with_max_bytes(mode, max_bytes);
        let mut output = Vec::new();
        let min_space = (buffer / 64).max(1);
        let mut feed = |mut data: &[u8]| -> ResponseFilterStatus {
            let mut offset = 0;
            loop {
                let mut out = vec![0u8; buffer - offset];
                let (read, written, status) =
                    core.filter_chunk((!data.is_empty()).then_some(data), Some(&mut out));
                assert!(read <= data.len() && written <= out.len());
                assert!(written > 0 || read == data.len(), "all input must be read if nothing is written");
                output.extend_from_slice(&out[..written]);
                offset += written;
                if offset > buffer - min_space {
                    offset = 0;
                }
                if read < data.len() {
                    data = &data[read..];
                    continue;
                }
                data = &[];
                if written == out.len() && status == ResponseFilterStatus::NEED_MORE_DATA {
                    continue;
                }
                return status;
            }
        };
        let mut status = ResponseFilterStatus::NEED_MORE_DATA;
        for chunk in input.chunks(in_chunk) {
            status = feed(chunk);
        }
        if status == ResponseFilterStatus::NEED_MORE_DATA {
            status = feed(&[]);
        }
        assert_eq!(status, ResponseFilterStatus::DONE, "CEF would report a failed load");
        output
    }

    #[test]
    fn classify_rejects_binary_and_matches_hls_and_xml() {
        assert_eq!(
            classify_prune_mode("application/vnd.apple.mpegurl; charset=utf-8", "https://cdn.example.com/live/stream"),
            Some(BodyPruneMode::HlsPlaylist)
        );
        assert_eq!(
            classify_prune_mode("application/x-mpegurl", "https://cdn.example.com/p"),
            Some(BodyPruneMode::HlsPlaylist)
        );
        assert_eq!(
            classify_prune_mode("audio/mpegurl", "https://cdn.example.com/p"),
            Some(BodyPruneMode::HlsPlaylist)
        );
        assert_eq!(
            classify_prune_mode("text/plain", "https://cdn.example.com/master.m3u8?token=xyz#frag"),
            Some(BodyPruneMode::HlsPlaylist)
        );
        assert_eq!(
            classify_prune_mode("application/xml; charset=utf-8", "https://ads.example.com/vast"),
            Some(BodyPruneMode::VastVmapXml)
        );
        assert_eq!(
            classify_prune_mode("text/xml", "https://example.com/vmap.xml"),
            Some(BodyPruneMode::VastVmapXml)
        );

        // Never attach to binary video/image/font/audio/HTML/JS/general JSON.
        assert_eq!(classify_prune_mode("video/mp4", "https://cdn.example.com/fake.m3u8"), None);
        assert_eq!(classify_prune_mode("video/mp2t", "https://cdn.example.com/seg1.ts"), None);
        assert_eq!(classify_prune_mode("image/png", "https://cdn.example.com/a.m3u8"), None);
        assert_eq!(classify_prune_mode("font/woff2", "https://cdn.example.com/a.woff2"), None);
        assert_eq!(classify_prune_mode("audio/mpeg", "https://cdn.example.com/a.mp3"), None);
        assert_eq!(classify_prune_mode("text/html", "https://example.com/index.html"), None);
        assert_eq!(classify_prune_mode("application/json", "https://example.com/youtubei/v1/player"), None);
        assert_eq!(
            classify_prune_mode("application/json; charset=utf-8", "https://www.youtube.com/youtubei/v1/player?key=abc"),
            Some(BodyPruneMode::YoutubeAdJson)
        );
        assert_eq!(
            classify_prune_mode("application/json", "https://music.youtube.com/youtubei/v1/next"),
            Some(BodyPruneMode::YoutubeAdJson)
        );
        assert_eq!(
            classify_prune_mode("text/html; charset=utf-8", "https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            Some(BodyPruneMode::YoutubeHtml)
        );
        assert_eq!(classify_prune_mode("text/html", "https://example.com/watch?v=1"), None);
    }

    #[test]
    fn youtube_html_loses_only_its_ad_data_however_it_is_cut() {
        // As YouTube sends it: braces and quotes inside strings, and more code after the object.
        let data = r#"{"videoDetails":{"title":"a } \\\" { b"},"adPlacements":[{"a":{"b":1}}],"playerAds":[2]}"#;
        let after = r#";var meta = document.createElement('meta'); x = {};</script><body>ok</body>"#;
        let head = "<html><head><script src=base.js></script><script>var ytInitialPlayerResponse = ";
        let page = format!("{head}{data}{after}");
        for (in_chunk, out_chunk) in [(1, 7), (5, 3), (29, 64), (64, 1), (4096, 4096), (4096, 10)] {
            let out = run_streaming(BodyPruneMode::YoutubeHtml, 0, page.as_bytes(), in_chunk, out_chunk);
            let out = String::from_utf8(out).unwrap();
            let kept = out.strip_prefix(head).and_then(|o| o.strip_suffix(after)).expect("page around it changed");
            let kept: serde_json::Value = serde_json::from_str(kept).unwrap();
            assert_eq!(kept["videoDetails"]["title"], r#"a } \" { b"#);
            assert!(kept.get("adPlacements").is_none() && kept.get("playerAds").is_none());
        }
        // Nothing to strip, no object, never finished: the page arrives unchanged.
        for same in [
            "<html><script>var other = 1;</script></html>".to_owned(),
            format!("{head}null;</script>"),
            format!("{head}{}", &data[..40]),
            format!("{head}{{\"videoDetails\":1}}{after}"),
            "var ytInitialPlayer".to_owned(),
            String::new(),
        ] {
            for in_chunk in [1, 13, 4096] {
                let out = run_streaming(BodyPruneMode::YoutubeHtml, 0, same.as_bytes(), in_chunk, 32);
                assert_eq!(String::from_utf8(out).unwrap(), same);
            }
        }
    }

    #[test]
    fn youtube_html_does_not_wait_for_the_whole_page() {
        let mut core = BodyPruneFilterCore::new(BodyPruneMode::YoutubeHtml);
        let head = [b'x'; 1000];
        let mut out = [0u8; 4096];
        let (read, written, status) = core.filter_chunk(Some(&head), Some(&mut out));
        assert_eq!((read, status), (1000, ResponseFilterStatus::NEED_MORE_DATA));
        assert!(written > 1000 - HtmlPruner::MARKER.len(), "only {written} of 1000 bytes came through");
    }

    #[test]
    fn youtube_ad_json_prunes_ad_keys_and_preserves_video_data() {
        let raw = br#"{"videoDetails":{"videoId":"dQw4w9WgXcQ"},"adPlacements":[{"a":1}],"playerAds":[{"b":2}],"adSlots":[{"c":3}],"adBreakHeartbeatParams":"tok","streamingData":{"ok":true}}"#;
        let pruned = prune_youtube_ad_json(raw);
        let v: serde_json::Value = serde_json::from_slice(&pruned).unwrap();
        assert!(v.get("adPlacements").is_none());
        assert!(v.get("playerAds").is_none());
        assert!(v.get("adSlots").is_none());
        assert!(v.get("adBreakHeartbeatParams").is_none());
        assert_eq!(v["videoDetails"]["videoId"], "dQw4w9WgXcQ");
        assert_eq!(v["streamingData"]["ok"], true);

        let clean = br#"{"videoDetails":{"videoId":"abc"}}"#;
        assert_eq!(prune_youtube_ad_json(clean), clean);
        assert_eq!(prune_youtube_ad_json(b"not-json"), b"not-json");
    }

    #[test]
    fn youtube_ad_json_urls() {
        for yes in [
            "https://www.youtube.com/youtubei/v1/get_watch?prettyPrint=false",
            "https://m.youtube.com/youtubei/v1/reel/reel_watch_sequence",
            "https://www.youtube.com/youtubei/v1/navigation/resolve_url",
            "https://www.youtube.com/youtubei/v1/next",
            "https://music.youtube.com/playlist?list=PL1",
            "https://www.youtube-nocookie.com/youtubei/v1/player",
            "https://www.youtubekids.com/youtubei/v1/player",
        ] {
            assert!(is_youtube_ad_json_url(yes), "{yes}");
        }
        for no in [
            "https://www.youtube.com/youtubei/v1/search",
            "https://evilyoutube.com/youtubei/v1/player",
            "https://example.com/youtubei/v1/player",
            "https://www.youtube.com/playlist/extra",
        ] {
            assert!(!is_youtube_ad_json_url(no), "{no}");
        }
    }

    #[test]
    fn youtube_ad_json_prunes_nested_and_array_shapes() {
        let parse = |raw: &[u8]| serde_json::from_slice::<serde_json::Value>(&prune_youtube_ad_json(raw)).unwrap();
        // Array top level, playerResponse and prefetched player response.
        let v = parse(
            br#"[{"playerResponse":{"adPlacements":[1],"keep":1}},{"endpoint":{"watchEndpoint":{"unserializedPrefetchData":{"playerResponse":{"playerAds":[1],"keep":2}}}}}]"#,
        );
        assert_eq!(v, serde_json::json!([{"playerResponse":{"keep":1}},{"endpoint":{"watchEndpoint":{"unserializedPrefetchData":{"playerResponse":{"keep":2}}}}}]));
        // Shorts feed: only entries flagged as ads go.
        let v = parse(
            br#"{"entries":[{"command":{"reelWatchEndpoint":{"adClientParams":{"isAd":true}}}},{"command":{"reelWatchEndpoint":{"adClientParams":{"isAd":false}}}},{"command":{"reelWatchEndpoint":{"videoId":"a"}}}],"reelWatchSequenceResponse":{"entries":[{"command":{"reelWatchEndpoint":{"adClientParams":{"isAd":true}}}},{"id":1}]}}"#,
        );
        assert_eq!(v["entries"].as_array().unwrap().len(), 2);
        assert_eq!(v["reelWatchSequenceResponse"]["entries"], serde_json::json!([{"id":1}]));
        // Ad slots in nested `contents`.
        let v = parse(br#"{"a":{"b":[{"contents":[{"adSlotRenderer":{}},{"videoRenderer":{}}]}]},"contents":[{"adSlotRenderer":{}}]}"#);
        assert_eq!(v["a"]["b"][0]["contents"], serde_json::json!([{"videoRenderer":{}}]));
        assert_eq!(v["contents"], serde_json::json!([]));
        // Markers present but nothing to remove: the bytes stay as they are.
        for same in [
            &br#"{ "x": {"isAd": 1}, "entries": [{"command":{"reelWatchEndpoint":{"adClientParams":{"isAd":false}}}}] }"#[..],
            br#"{ "adSlotRenderer": 1, "contents": [{"a":1}] }"#,
            br#"{ "nested": {"adPlacements": []} }"#,
        ] {
            assert_eq!(prune_youtube_ad_json(same), same);
        }
    }

    #[test]
    fn m3u8_prunes_ssai_discontinuity_daterange_and_extinf_pairs() {
        let playlist = "\
#EXTM3U\r\n\
#EXT-X-VERSION:3\r\n\
#EXT-X-TARGETDURATION:6\r\n\
#EXT-X-DATERANGE:ID=\"ad1\",CLASS=\"com.apple.hls.interstitial\",START-DATE=\"2026-01-01T00:00:00Z\"\r\n\
#EXT-X-DATERANGE:ID=\"ad2\",SCTE35-OUT=0xFC30\r\n\
#EXT-X-DATERANGE:ID=\"ad3\",X-AD-TYPE=\"preroll\"\r\n\
#EXT-X-DATERANGE:ID=\"keep\",START-DATE=\"2026-01-01T00:01:00Z\"\r\n\
#EXTINF:6.0,\r\n\
https://cdn.example.com/content/seg1.ts\r\n\
#EXT-X-DISCONTINUITY\r\n\
#EXTINF:5.0,\r\n\
https://dai.google.com/ssai/ad_seg1.ts\r\n\
#EXTINF:5.0,\r\n\
https://doubleclick.net/ssai/ad_seg2.ts\r\n\
#EXT-X-DISCONTINUITY\r\n\
#EXTINF:6.0,\r\n\
https://cdn.example.com/content/seg2.ts\r\n\
#EXTINF:4.0,\r\n\
https://pubmatic.com/inline-ad.ts\r\n\
#EXTINF:6.0,\r\n\
https://cdn.example.com/content/seg3.ts\r\n\
#EXT-X-ENDLIST\r\n";

        let pruned = String::from_utf8(prune_m3u8(playlist.as_bytes())).unwrap();
        let expected = "\
#EXTM3U\r\n\
#EXT-X-VERSION:3\r\n\
#EXT-X-TARGETDURATION:6\r\n\
#EXT-X-DATERANGE:ID=\"keep\",START-DATE=\"2026-01-01T00:01:00Z\"\r\n\
#EXTINF:6.0,\r\n\
https://cdn.example.com/content/seg1.ts\r\n\
#EXTINF:6.0,\r\n\
https://cdn.example.com/content/seg2.ts\r\n\
#EXTINF:6.0,\r\n\
https://cdn.example.com/content/seg3.ts\r\n\
#EXT-X-ENDLIST\r\n";

        assert_eq!(pruned, expected);
    }

    #[test]
    fn m3u8_passes_through_clean_stream_and_non_extm3u() {
        let clean = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-DISCONTINUITY\n#EXTINF:6.0,\nhttps://cdn.example.com/seg1.ts\n#EXT-X-ENDLIST\n";
        assert_eq!(prune_m3u8(clean.as_bytes()), clean.as_bytes());

        let not_m3u8 = "doubleclick.net\nad-break\n";
        assert_eq!(prune_m3u8(not_m3u8.as_bytes()), not_m3u8.as_bytes());
    }

    #[test]
    fn vast_and_vmap_prune_ads_and_leave_non_vast_xml_untouched() {
        let vast = r#"<?xml version="1.0" encoding="UTF-8"?>
<VAST version="3.0">
  <Ad id="preroll-1">
    <InLine>
      <AdTitle><![CDATA[Ignore </Ad> inside CDATA]]></AdTitle>
    </InLine>
  </Ad>
  <Ad id="self-closing" />
</VAST>"#;
        let pruned_vast = String::from_utf8(prune_vast_vmap_xml(vast.as_bytes())).unwrap();
        assert!(pruned_vast.contains("<VAST version=\"3.0\">"));
        assert!(pruned_vast.contains("</VAST>"));
        assert!(!pruned_vast.contains("<Ad "));
        assert!(!pruned_vast.contains("<InLine>"));

        let vmap = r#"<?xml version="1.0" encoding="UTF-8"?>
<vmap:VMAP xmlns:vmap="http://www.iab.net/videosuite/vmap" version="1.0">
  <vmap:AdBreak timeOffset="start" breakType="linear" breakId="preroll">
    <vmap:AdSource id="preroll-ad-1" allowMultipleAds="false">
      <vmap:VASTAdData><VAST version="3.0"><Ad id="1"/></VAST></vmap:VASTAdData>
    </vmap:AdSource>
  </vmap:AdBreak>
  <vmap:Extensions><vmap:Extension type="keep"/></vmap:Extensions>
</vmap:VMAP>"#;
        let pruned_vmap = String::from_utf8(prune_vast_vmap_xml(vmap.as_bytes())).unwrap();
        assert!(pruned_vmap.contains("<vmap:VMAP"));
        assert!(pruned_vmap.contains("<vmap:Extensions>"));
        assert!(pruned_vmap.contains("</vmap:VMAP>"));
        assert!(!pruned_vmap.contains("<vmap:AdBreak"));

        let other_xml = r#"<?xml version="1.0"?><rss><channel><Ad>keep-me</Ad></channel></rss>"#;
        assert_eq!(prune_vast_vmap_xml(other_xml.as_bytes()), other_xml.as_bytes());
    }

    #[test]
    fn size_cap_exceeded_passes_through_unmodified() {
        // Build an M3U8 playlist with an ad marker that exceeds a 256-byte cap.
        let mut big = String::from("#EXTM3U\n#EXTINF:5.0,\nhttps://doubleclick.net/ad.ts\n");
        while big.len() < 400 {
            big.push_str("#EXTINF:6.0,\nhttps://cdn.example.com/content/segment_123456.ts\n");
        }
        big.push_str("#EXT-X-ENDLIST\n");

        // Test with tiny output chunks (37 bytes) and input chunks (90 bytes) across the cap boundary.
        let streamed = run_streaming(BodyPruneMode::HlsPlaylist, 256, big.as_bytes(), 90, 37);
        assert_eq!(streamed, big.as_bytes());

        // Also test single chunk larger than cap.
        let streamed_single = run_streaming(
            BodyPruneMode::HlsPlaylist,
            256,
            big.as_bytes(),
            big.len(),
            64,
        );
        assert_eq!(streamed_single, big.as_bytes());

        // Verify the real constant is strictly 2 MB.
        assert_eq!(MAX_FILTER_BYTES, 2 * 1024 * 1024);
    }

    #[test]
    fn big_responses_arrive_complete() {
        // Larger than CEF's 64 KB output buffer, so it comes back for the rest in between.
        let xml = format!("<rss>{}</rss>", "<item>text</item>".repeat(20_000));
        let page = format!("<html>{}</html>", "<p>text</p>".repeat(30_000));
        for in_chunk in [1000, 65_536, 200_000] {
            for (mode, cap, body) in [
                (BodyPruneMode::VastVmapXml, 100_000, &xml),
                (BodyPruneMode::VastVmapXml, MAX_FILTER_BYTES, &xml),
                (BodyPruneMode::YoutubeHtml, 0, &page),
            ] {
                let out = run_streaming(mode, cap, body.as_bytes(), in_chunk, 65_536);
                assert_eq!(out.len(), body.len(), "{mode:?}, {in_chunk} bytes at a time");
                assert_eq!(out, body.as_bytes());
            }
        }
    }

    #[test]
    fn multi_chunk_draining_with_small_output_buffer() {
        let vast = r#"<?xml version="1.0" encoding="UTF-8"?>
<VAST version="3.0">
  <Ad id="1"><InLine><AdSystem>Test</AdSystem></InLine></Ad>
  <Ad id="2"><Wrapper><VASTAdTagURI>https://ads.example.com</VASTAdTagURI></Wrapper></Ad>
</VAST>"#;
        // Input in 13-byte chunks, output buffer only 11 bytes (much smaller than transformed body).
        let streamed = run_streaming(
            BodyPruneMode::VastVmapXml,
            MAX_FILTER_BYTES,
            vast.as_bytes(),
            13,
            11,
        );
        let text = String::from_utf8(streamed).unwrap();
        assert!(text.contains("<VAST version=\"3.0\">"));
        assert!(text.contains("</VAST>"));
        assert!(!text.contains("<Ad"));
    }
}
