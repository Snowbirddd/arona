//! Shared Windows WinHTTP client used by extension downloads, live feeds, and sync.

#[cfg(windows)]
use std::sync::OnceLock;

#[cfg(windows)]
use url::Url;
#[cfg(windows)]
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTP_PORT, INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_ETAG, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LAST_MODIFIED, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};
#[cfg(windows)]
use windows_core::PCWSTR;

const DEFAULT_AGENT: &str = "Arona-Browser/1.0";
const CONDITIONAL_TIMEOUT_MS: i32 = 30_000;
const CONDITIONAL_MAX_REDIRECTS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConditionalGet {
    NotModified,
    Modified {
        body: String,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

pub(crate) fn build_conditional_headers(
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> String {
    let mut headers = String::new();
    if let Some(tag) = etag
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains(['\r', '\n']))
    {
        headers.push_str(&format!("If-None-Match: {tag}\r\n"));
    }
    if let Some(lm) = last_modified
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains(['\r', '\n']))
    {
        headers.push_str(&format!("If-Modified-Since: {lm}\r\n"));
    }
    headers
}

#[cfg(windows)]
struct SharedSession(*mut core::ffi::c_void);

// SAFETY: WinHTTP session handles returned by `WinHttpOpen` are thread-safe and intended
// to be shared across concurrent requests for the lifetime of the process.
#[cfg(windows)]
unsafe impl Send for SharedSession {}
#[cfg(windows)]
unsafe impl Sync for SharedSession {}

#[cfg(windows)]
static SHARED_SESSION: OnceLock<Result<SharedSession, String>> = OnceLock::new();

#[cfg(windows)]
fn shared_session() -> Result<*mut core::ffi::c_void, String> {
    let res = SHARED_SESSION.get_or_init(|| {
        let agent_w = wide_null(DEFAULT_AGENT);
        let mut raw_session = unsafe {
            WinHttpOpen(
                PCWSTR(agent_w.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        };
        if raw_session.is_null() {
            raw_session = unsafe {
                WinHttpOpen(
                    PCWSTR(agent_w.as_ptr()),
                    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    0,
                )
            };
        }
        if raw_session.is_null() {
            return Err(format!(
                "WinHttpOpen failed: {}",
                windows_core::Error::from_thread()
            ));
        }
        Ok(SharedSession(raw_session))
    });
    match res {
        Ok(s) => Ok(s.0),
        Err(e) => Err(e.clone()),
    }
}

#[cfg(windows)]
struct WinHttpHandle(*mut core::ffi::c_void);

#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn query_string_header(req: *mut core::ffi::c_void, info_level: u32) -> Result<Option<String>, String> {
    let mut bytes = 0_u32;
    let mut idx = 0_u32;
    let _ = unsafe {
        WinHttpQueryHeaders(
            req,
            info_level,
            PCWSTR::null(),
            None,
            &mut bytes,
            &mut idx,
        )
    };
    if bytes == 0 {
        return Ok(None);
    }
    let mut buf = vec![0_u16; (bytes as usize / 2) + 2];
    let mut actual_bytes = (buf.len() * 2) as u32;
    let mut idx2 = 0_u32;
    unsafe {
        WinHttpQueryHeaders(
            req,
            info_level,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut actual_bytes,
            &mut idx2,
        )
    }
    .map_err(|e| format!("WinHttpQueryHeaders failed: {e}"))?;
    let chars_len = (actual_bytes as usize / 2).min(buf.len());
    let value = String::from_utf16_lossy(&buf[..chars_len])
        .trim_end_matches('\0')
        .trim()
        .to_owned();
    Ok((!value.is_empty()).then_some(value))
}

#[cfg(windows)]
pub(crate) struct HttpRequest<'a> {
    pub agent: &'a str,
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a str,
    pub body: &'a [u8],
    pub timeouts: [i32; 4],
    pub max_redirects: usize,
    pub max_bytes: usize,
    pub limit_label: &'a str,
}

#[cfg(windows)]
struct HttpResponse {
    status_code: u32,
    body: Vec<u8>,
    etag: Option<String>,
    last_modified: Option<String>,
}

#[cfg(windows)]
pub(crate) fn request(
    spec: &HttpRequest<'_>,
    validate_url: impl FnMut(Option<&Url>, &Url) -> Result<(), String>,
) -> Result<(u32, Vec<u8>), String> {
    let resp = request_inner(spec, validate_url, false)?;
    Ok((resp.status_code, resp.body))
}

#[cfg(windows)]
pub fn get_text_conditional(
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
    max_bytes: usize,
) -> Result<ConditionalGet, String> {
    let headers = build_conditional_headers(etag, last_modified);
    let spec = HttpRequest {
        agent: DEFAULT_AGENT,
        method: "GET",
        url,
        headers: &headers,
        body: &[],
        timeouts: [
            CONDITIONAL_TIMEOUT_MS,
            CONDITIONAL_TIMEOUT_MS,
            CONDITIONAL_TIMEOUT_MS,
            CONDITIONAL_TIMEOUT_MS,
        ],
        max_redirects: CONDITIONAL_MAX_REDIRECTS,
        max_bytes,
        limit_label: "Filter list exceeds maximum download size",
    };
    let resp = request_inner(
        &spec,
        |prev, next| {
            if let Some(prev) = prev
                && prev.scheme() == "https"
                && next.scheme() != "https"
            {
                return Err(format!("Refusing HTTPS -> HTTP redirect to {next}"));
            }
            Ok(())
        },
        true,
    )?;

    if resp.status_code == 304 {
        return Ok(ConditionalGet::NotModified);
    }
    if resp.status_code != 200 {
        return Err(format!("HTTP {}", resp.status_code));
    }

    Ok(ConditionalGet::Modified {
        body: String::from_utf8_lossy(&resp.body).into_owned(),
        etag: resp.etag,
        last_modified: resp.last_modified,
    })
}

#[cfg(not(windows))]
pub fn get_text_conditional(
    _url: &str,
    _etag: Option<&str>,
    _last_modified: Option<&str>,
    _max_bytes: usize,
) -> Result<ConditionalGet, String> {
    Err("Conditional HTTP GET requires Windows WinHttp".to_owned())
}

#[cfg(windows)]
fn request_inner(
    spec: &HttpRequest<'_>,
    mut validate_url: impl FnMut(Option<&Url>, &Url) -> Result<(), String>,
    capture_cache_headers: bool,
) -> Result<HttpResponse, String> {
    let session = shared_session()?;

    let mut current_url = Url::parse(spec.url).map_err(|e| format!("Invalid URL: {e}"))?;
    validate_url(None, &current_url)?;

    let ua_hdr_u16: Option<Vec<u16>> =
        (!spec.agent.is_empty() && spec.agent != DEFAULT_AGENT).then(|| {
            format!("User-Agent: {}\r\n", spec.agent)
                .encode_utf16()
                .collect()
        });
    let hdr_u16: Vec<u16> = if spec.headers.is_empty() {
        Vec::new()
    } else {
        spec.headers.encode_utf16().collect()
    };
    let body_len =
        u32::try_from(spec.body.len()).map_err(|_| "Payload too large".to_owned())?;
    let body_ptr = (!spec.body.is_empty()).then_some(spec.body.as_ptr().cast());

    let total_hops = spec.max_redirects.max(1);
    for _hop in 0..total_hops {
        let is_https = match current_url.scheme() {
            "https" => true,
            "http" => false,
            other => return Err(format!("Unsupported URL scheme: {other}")),
        };
        let host = current_url
            .host_str()
            .ok_or_else(|| "URL missing host".to_owned())?;
        let port = current_url.port().unwrap_or(if is_https {
            INTERNET_DEFAULT_HTTPS_PORT
        } else {
            INTERNET_DEFAULT_HTTP_PORT
        });
        let path_and_query = match current_url.query() {
            Some(q) => format!("{}?{q}", current_url.path()),
            None => current_url.path().to_owned(),
        };

        let host_w = wide_null(host);
        let raw_connect = unsafe { WinHttpConnect(session, PCWSTR(host_w.as_ptr()), port, 0) };
        if raw_connect.is_null() {
            return Err(format!(
                "WinHttpConnect({host}) failed: {}",
                windows_core::Error::from_thread()
            ));
        }
        let connect = WinHttpHandle(raw_connect);

        let verb_w = wide_null(spec.method);
        let path_w = wide_null(&path_and_query);
        let flags = if is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let raw_req = unsafe {
            WinHttpOpenRequest(
                connect.0,
                PCWSTR(verb_w.as_ptr()),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            )
        };
        if raw_req.is_null() {
            return Err(format!(
                "WinHttpOpenRequest failed: {}",
                windows_core::Error::from_thread()
            ));
        }
        let req = WinHttpHandle(raw_req);

        unsafe {
            let _ = WinHttpSetTimeouts(
                req.0,
                spec.timeouts[0],
                spec.timeouts[1],
                spec.timeouts[2],
                spec.timeouts[3],
            );
        }
        if let Some(ua_hdr) = &ua_hdr_u16 {
            unsafe {
                WinHttpAddRequestHeaders(
                    req.0,
                    ua_hdr,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                )
            }
            .map_err(|e| format!("WinHttpAddRequestHeaders(User-Agent) failed: {e}"))?;
        }

        let redirect_never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
        unsafe {
            WinHttpSetOption(
                Some(req.0.cast_const()),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&redirect_never),
            )
        }
        .map_err(|e| format!("WinHttpSetOption(redirect policy) failed: {e}"))?;

        unsafe {
            WinHttpSendRequest(
                req.0,
                (!hdr_u16.is_empty()).then_some(hdr_u16.as_slice()),
                body_ptr,
                body_len,
                body_len,
                0,
            )
        }
        .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
        unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) }
            .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;

        let mut status_code = 0_u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let mut hdr_index = 0_u32;
        unsafe {
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status_code as *mut u32).cast()),
                &mut status_len,
                &mut hdr_index,
            )
        }
        .map_err(|e| format!("WinHttpQueryHeaders(status) failed: {e}"))?;

        if spec.max_redirects > 0 && matches!(status_code, 301 | 302 | 303 | 307 | 308) {
            let loc = query_string_header(req.0, WINHTTP_QUERY_LOCATION)?
                .ok_or_else(|| format!("HTTP {status_code} redirect missing Location header"))?;
            let next = current_url
                .join(&loc)
                .map_err(|e| format!("Invalid redirect URL '{loc}': {e}"))?;
            validate_url(Some(&current_url), &next)?;
            current_url = next;
            continue;
        }

        if status_code == 304 {
            return Ok(HttpResponse {
                status_code,
                body: Vec::new(),
                etag: None,
                last_modified: None,
            });
        }

        let (etag, last_modified) = if capture_cache_headers && status_code == 200 {
            (
                query_string_header(req.0, WINHTTP_QUERY_ETAG).ok().flatten(),
                query_string_header(req.0, WINHTTP_QUERY_LAST_MODIFIED)
                    .ok()
                    .flatten(),
            )
        } else {
            (None, None)
        };

        let mut out = Vec::new();
        loop {
            let mut avail = 0_u32;
            unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) }
                .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
            if avail == 0 {
                break;
            }
            let remaining = spec.max_bytes.saturating_sub(out.len());
            if remaining == 0 {
                return Err(spec.limit_label.to_owned());
            }
            let chunk_len = (avail as usize).min(64 * 1024).min(remaining.saturating_add(1));
            let mut buf = vec![0_u8; chunk_len];
            let mut read = 0_u32;
            unsafe { WinHttpReadData(req.0, buf.as_mut_ptr().cast(), chunk_len as u32, &mut read) }
                .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
            if read == 0 {
                break;
            }
            if out.len().saturating_add(read as usize) > spec.max_bytes {
                return Err(spec.limit_label.to_owned());
            }
            out.extend_from_slice(&buf[..read as usize]);
        }

        return Ok(HttpResponse {
            status_code,
            body: out,
            etag,
            last_modified,
        });
    }

    Err("Too many redirects".to_owned())
}
