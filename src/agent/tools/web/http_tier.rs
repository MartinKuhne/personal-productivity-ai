//! Tier 1 HTTP retrieval with manual SSRF-validated redirects, byte caps, and charset decoding.
//!
//! Unit tests live in the sibling `http_tier_tests.rs` sidecar.

use super::security::{HostResolver, UnsafeUrlError, validate_url};
use regex::Regex;
use std::collections::HashMap;
use std::io::Read;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// Default maximum response body size buffered from Tier 1 HTTP (5 MB).
pub const DEFAULT_MAX_BYTES: usize = 5_000_000;

/// Maximum manual redirect hops followed per fetch attempt.
pub const MAX_REDIRECTS: usize = 10;

/// Default User-Agent sent by Tier 1 when no browser-derived User-Agent is available.
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

static RE_CHARSET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)charset=([\w\-]+)").expect("charset regex"));

/// Raw document bytes and metadata returned by Tier 1 HTTP retrieval.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RawHttpResponse {
    /// Upstream HTTP status code.
    pub status: u16,
    /// Number of HTTP redirects followed before reaching the final response.
    pub redirects: usize,
    /// Final resolved URL after redirects.
    pub final_url: String,
    /// Lowercased response headers.
    pub headers: HashMap<String, String>,
    /// Raw response bytes (capped at `max_bytes`).
    pub body: Vec<u8>,
    /// Extracted `Content-Type` header value, if present.
    pub content_type: Option<String>,
    /// `true` when the upstream body exceeded `max_bytes` and was truncated.
    pub truncated: bool,
}

/// Failure modes produced by Tier 1 HTTP retrieval.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HttpTierError {
    /// Initial URL or redirect target failed SSRF / URL normalization validation.
    UnsafeUrl(UnsafeUrlError),
    /// Request exceeded the allocated Tier 1 time budget.
    Timeout(String),
    /// Redirect chain exceeded [`MAX_REDIRECTS`].
    TooManyRedirects,
    /// Redirect response lacked a valid `Location` header.
    BadRedirect(String),
    /// Transport, DNS, TLS, or body read failure.
    Transport(String),
}

impl HttpTierError {
    /// Returns the short machine-readable error code for diagnostics and logs.
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnsafeUrl(err) => err.code,
            Self::Timeout(_) => "timeout",
            Self::TooManyRedirects => "too_many_redirects",
            Self::BadRedirect(_) => "bad_redirect",
            Self::Transport(_) => "connect_error",
        }
    }
}

impl std::fmt::Display for HttpTierError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsafeUrl(err) => write!(f, "{err}"),
            Self::Timeout(msg) => write!(f, "HTTP timeout: {msg}"),
            Self::TooManyRedirects => write!(f, "redirect limit ({MAX_REDIRECTS}) exceeded"),
            Self::BadRedirect(msg) => write!(f, "invalid redirect: {msg}"),
            Self::Transport(msg) => write!(f, "upstream request failed: {msg}"),
        }
    }
}

impl std::error::Error for HttpTierError {}

impl From<UnsafeUrlError> for HttpTierError {
    fn from(value: UnsafeUrlError) -> Self {
        Self::UnsafeUrl(value)
    }
}

/// Abstraction over Tier 1 HTTP retrieval for deterministic unit testing.
pub trait HttpTier: Send + Sync {
    /// Fetches `url` via HTTP(S) within `timeout` and `max_bytes`.
    fn fetch(
        &self,
        url: &str,
        timeout: Duration,
        max_bytes: usize,
        user_agent: &str,
        allow_private: bool,
        resolver: &dyn HostResolver,
    ) -> Result<RawHttpResponse, HttpTierError>;
}

/// Production [`HttpTier`] backed by `reqwest::blocking`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReqwestHttpTier;

impl HttpTier for ReqwestHttpTier {
    fn fetch(
        &self,
        url: &str,
        timeout: Duration,
        max_bytes: usize,
        user_agent: &str,
        allow_private: bool,
        resolver: &dyn HostResolver,
    ) -> Result<RawHttpResponse, HttpTierError> {
        let deadline = Instant::now() + timeout.max(Duration::from_millis(1));
        let mut current = url.to_string();
        let mut redirects = 0usize;
        let effective_ua = if user_agent.trim().is_empty() {
            DEFAULT_USER_AGENT
        } else {
            user_agent
        };

        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(HttpTierError::Timeout("request deadline exceeded".into()));
            }
            let remaining = deadline - now;

            let validated = validate_url(&current, allow_private, resolver)?;

            let mut builder = reqwest::blocking::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(remaining.min(Duration::from_secs(10)))
                .timeout(remaining);

            if !allow_private
                && !validated.resolved_addrs.is_empty()
                && let Some(url::Host::Domain(domain)) =
                    validated.url.host_str().and_then(|_| validated.url.host())
            {
                builder = builder.resolve_to_addrs(domain, &validated.resolved_addrs);
            }

            let client = builder
                .build()
                .map_err(|e| HttpTierError::Transport(e.to_string()))?;

            let response = client
                .get(validated.url.clone())
                .header("User-Agent", effective_ua)
                .header(
                    "Accept",
                    "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
                )
                .header("Accept-Language", "en-US,en;q=0.9")
                .header("Upgrade-Insecure-Requests", "1")
                .header("Sec-Fetch-Dest", "document")
                .header("Sec-Fetch-Mode", "navigate")
                .header("Sec-Fetch-Site", "none")
                .header("Sec-Fetch-User", "?1")
                .header("Cache-Control", "no-cache")
                .header("Pragma", "no-cache")
                .send()
                .map_err(|err| {
                    if err.is_timeout() {
                        HttpTierError::Timeout(err.to_string())
                    } else {
                        HttpTierError::Transport(err.to_string())
                    }
                })?;

            let status = response.status();
            if status.is_redirection() {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| {
                        HttpTierError::BadRedirect("redirect without Location header".into())
                    })?;
                redirects += 1;
                if redirects > MAX_REDIRECTS {
                    return Err(HttpTierError::TooManyRedirects);
                }
                let next = validated
                    .url
                    .join(location)
                    .map_err(|e| HttpTierError::BadRedirect(e.to_string()))?;
                current = next.to_string();
                continue;
            }

            let final_url = response.url().to_string();
            let mut headers = HashMap::new();
            for (name, value) in response.headers() {
                if let Ok(val) = value.to_str() {
                    headers.insert(name.as_str().to_ascii_lowercase(), val.to_string());
                }
            }
            let content_type = headers.get("content-type").cloned();

            let cap = max_bytes.max(1);
            let mut buf = Vec::with_capacity(cap.min(64 * 1024));
            let mut limited = response.take((cap as u64).saturating_add(1));
            limited.read_to_end(&mut buf).map_err(|err| {
                if err.kind() == std::io::ErrorKind::TimedOut {
                    HttpTierError::Timeout(err.to_string())
                } else {
                    HttpTierError::Transport(err.to_string())
                }
            })?;

            let truncated = buf.len() > cap;
            if truncated {
                buf.truncate(cap);
            }

            return Ok(RawHttpResponse {
                status: status.as_u16(),
                redirects,
                final_url,
                headers,
                body: buf,
                content_type,
                truncated,
            });
        }
    }
}

/// Decodes raw HTTP bytes into UTF-8 text using the `charset` parameter of `content_type` if valid.
pub fn decode_body(body: &[u8], content_type: Option<&str>) -> String {
    if let Some(ct) = content_type
        && let Some(cap) = RE_CHARSET.captures(ct)
        && let Some(label) = cap.get(1)
        && let Some(encoding) = encoding_rs::Encoding::for_label(label.as_str().as_bytes())
    {
        let (decoded, _, _) = encoding.decode(body);
        return decoded.into_owned();
    }
    String::from_utf8_lossy(body).into_owned()
}

/// Returns `true` when `content_type` represents a textual document suitable for conversion or reading.
pub fn is_textual(content_type: Option<&str>) -> bool {
    let Some(ct) = content_type else {
        return true;
    };
    let media = ct
        .split(';')
        .next()
        .unwrap_or(ct)
        .trim()
        .to_ascii_lowercase();
    if media.is_empty() {
        return true;
    }
    media.starts_with("text/")
        || matches!(
            media.as_str(),
            "application/xhtml+xml"
                | "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/x-javascript"
                | "application/ld+json"
        )
        || media.ends_with("+json")
        || media.ends_with("+xml")
}

#[cfg(test)]
#[path = "http_tier_tests.rs"]
mod tests;
