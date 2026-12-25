//! Native CEF [`ResponseFilter`] for streaming body pruning of HLS SSAI ads and VAST/VMAP XML.
//!
//! Operates strictly on bounded text/manifest responses (hard 2 MB memory cap; any response
//! exceeding 2 MB immediately transitions to unmodified pass-through) and never attaches to
//! binary media, image, or font MIME types.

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
    is_youtube_host(url).is_some_and(|parsed| {
        let path = parsed.path();
        path.ends_with("/youtubei/v1/player") || path.ends_with("/youtubei/v1/next")
    })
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
        BodyPruneMode::YoutubeHtml => prune_youtube_html(bytes),
    }
}

/// Strips ad keys from the inline `var ytInitialPlayerResponse = {...};` JSON embedded in
/// YouTube HTML responses before the browser parses or executes page scripts (uBO `##^` style).
fn prune_youtube_html(bytes: &[u8]) -> Vec<u8> {
    const MARKER: &str = "var ytInitialPlayerResponse = ";
    let Ok(text) = std::str::from_utf8(bytes) else {
        return bytes.to_vec();
    };
    let Some(pos) = text.find(MARKER) else {
        return bytes.to_vec();
    };
    let json_start = pos + MARKER.len();
    let Some(rel_end) = text[json_start..].find(";</script>") else {
        return bytes.to_vec();
    };
    let json_end = json_start + rel_end;
    let orig_json = &text[json_start..json_end];
    let pruned_json = prune_youtube_ad_json(orig_json.as_bytes());
    if pruned_json == orig_json.as_bytes() {
        return bytes.to_vec();
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(&bytes[..json_start]);
    out.extend_from_slice(&pruned_json);
    out.extend_from_slice(&bytes[json_end..]);
    out
}

/// Removes top-level YouTube ad payload keys from `youtubei/v1/{player,next}` JSON responses
/// (mirroring uBlock Origin's `json-prune` before page scripts read them).
fn prune_youtube_ad_json(bytes: &[u8]) -> Vec<u8> {
    // Most player/next responses carry no ads: skip the full parse and re-serialize.
    let has_ad_key = std::str::from_utf8(bytes)
        .is_ok_and(|text| YOUTUBE_AD_JSON_KEYS.iter().any(|k| text.contains(k)));
    if !has_ad_key {
        return bytes.to_vec();
    }
    let Ok(mut val) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return bytes.to_vec();
    };
    let Some(obj) = val.as_object_mut() else {
        return bytes.to_vec();
    };
    let mut removed = false;
    for key in YOUTUBE_AD_JSON_KEYS {
        if obj.remove(*key).is_some() {
            removed = true;
        }
    }
    if !removed {
        return bytes.to_vec();
    }
    serde_json::to_vec(&val).unwrap_or_else(|_| bytes.to_vec())
}

enum FilterState {
    Buffering { buf: Vec<u8> },
    Passthrough { buf: Vec<u8>, offset: usize },
    Draining { transformed: Vec<u8>, offset: usize },
    Done,
}

/// Pure-Rust streaming state machine backing [`AronaBodyPruneFilter`].
pub(super) struct BodyPruneFilterCore {
    mode: BodyPruneMode,
    max_bytes: usize,
    state: FilterState,
}

impl BodyPruneFilterCore {
    pub(super) fn new(mode: BodyPruneMode) -> Self {
        Self::with_max_bytes(mode, MAX_FILTER_BYTES)
    }

    pub(super) fn with_max_bytes(mode: BodyPruneMode, max_bytes: usize) -> Self {
        Self {
            mode,
            max_bytes,
            state: FilterState::Buffering { buf: Vec::new() },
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

                if in_slice.is_empty() && *offset >= buf.len() {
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

    fn run_streaming(
        mode: BodyPruneMode,
        max_bytes: usize,
        input: &[u8],
        in_chunk: usize,
        out_chunk: usize,
    ) -> Vec<u8> {
        let mut core = BodyPruneFilterCore::with_max_bytes(mode, max_bytes);
        let mut output = Vec::new();
        let mut pos = 0;

        // Feed input chunks until all input is consumed.
        while pos < input.len() {
            let end = (pos + in_chunk).min(input.len());
            let slice = &input[pos..end];
            let mut out_buf = vec![0u8; out_chunk];
            let (read, written, status) = core.filter_chunk(Some(slice), Some(&mut out_buf));
            output.extend_from_slice(&out_buf[..written]);
            pos += read;
            assert_eq!(status, ResponseFilterStatus::NEED_MORE_DATA);
            assert!(
                read > 0 || written > 0,
                "filter made no progress at pos={pos}"
            );
        }

        // Signal EOF (`None`) and drain until `DONE`.
        for _ in 0..10_000 {
            let mut out_buf = vec![0u8; out_chunk];
            let (read, written, status) = core.filter_chunk(None, Some(&mut out_buf));
            assert_eq!(read, 0);
            output.extend_from_slice(&out_buf[..written]);
            if status == ResponseFilterStatus::DONE {
                return output;
            }
            assert!(written > 0, "draining made no progress");
        }
        panic!("filter did not reach DONE");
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
    fn youtube_html_prunes_inline_initial_player_response() {
        let html = br#"<html><script>var ytInitialPlayerResponse = {"videoDetails":{"videoId":"abc"},"adPlacements":[{"a":1}],"playerAds":[{"b":2}]};</script><body>ok</body></html>"#;
        let out = String::from_utf8(prune_youtube_html(html)).unwrap();
        assert!(!out.contains("adPlacements"));
        assert!(!out.contains("playerAds"));
        assert!(out.contains("\"videoId\":\"abc\""));
        assert!(out.contains("<body>ok</body>"));

        let clean = b"<html><script>var other = 1;</script></html>";
        assert_eq!(prune_youtube_html(clean), clean);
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
