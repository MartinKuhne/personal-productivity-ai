//! Two-tier URL retrieval (`web_fetch`), quality ranking, honest error verdicts, pagination, and caching.
//!
//! Unit tests live in the sibling `fetch_tests.rs` sidecar.

use super::browser_tier::{BrowserStateStore, CdpBrowserRunner};
use super::classify::{
    NOTHING_ARRIVED_VISIBLE, classify_str, looks_like_js_shell, renders_empty, visible_len,
};
use super::data_uri::replace_inline_image_data_uris;
use super::http_tier::{
    DEFAULT_MAX_BYTES, DEFAULT_USER_AGENT, HttpTier, HttpTierError, RawHttpResponse,
    ReqwestHttpTier, decode_body, is_textual,
};
use super::security::{HostResolver, SystemHostResolver, normalize_url, validate_url};
use crate::config::AgentConfig;
use crate::tools::browser_locator::BrowserLocator;
#[cfg(not(test))]
use crate::tools::browser_locator::SystemBrowserLocator;
use crate::tools::browser_runner::{BrowserError, BrowserRunner, RenderedDocument};
use crate::tools::registry::cache::{CachedWebDocument, ToolCache};
use fast_h2m::convert;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Default two-tier request timeout in milliseconds (45 seconds).
pub const DEFAULT_TIMEOUT_MS: u64 = 45_000;

/// Minimum clock reserved for Tier 2 Chromium escalation in auto mode (15 seconds).
pub const BROWSER_RESERVE_MS: u64 = 15_000;

/// Minimum clock granted to Tier 1 HTTP when splitting a budget (8 seconds).
pub const HTTP_MIN_MS: u64 = 8_000;

/// Fraction of total budget allocated to Tier 1 HTTP in auto mode.
pub const HTTP_TIER_SHARE: f64 = 0.45;

const WEB_FETCH_SSRF_ERROR: &str = "WEB-4002";
const WEB_FETCH_BLOCKED_ERROR: &str = "WEB-4003";
const WEB_FETCH_HTTP_ERROR: &str = "WEB-4004";
const WEB_FETCH_SHELL_ERROR: &str = "WEB-4005";

/// Retrieval tier that supplied the final document or failure verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FetchTier {
    /// Direct HTTP(S) client (Tier 1).
    Http,
    /// Headless Chromium CDP renderer (Tier 2).
    Browser,
}

impl std::fmt::Display for FetchTier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http => write!(f, "http"),
            Self::Browser => write!(f, "browser"),
        }
    }
}

/// Configuration knobs controlling a single `web_fetch` invocation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WebFetchOptions {
    /// Whether private/loopback/metadata addresses are permitted (defaults to `false`).
    pub allow_private_networks: bool,
    /// Overall two-tier request timeout budget in milliseconds.
    pub timeout_ms: u64,
    /// Maximum response body size in bytes.
    pub max_bytes: usize,
}

impl Default for WebFetchOptions {
    fn default() -> Self {
        Self {
            allow_private_networks: false,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }
}

impl WebFetchOptions {
    /// Builds [`WebFetchOptions`] from an [`AgentConfig`].
    pub fn from_config(config: &AgentConfig) -> Self {
        Self {
            allow_private_networks: config.web_fetch_allow_private_networks(),
            ..Self::default()
        }
    }
}

/// Structured output returned when `web_fetch` retrieves a verified document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FetchReport {
    /// Final resolved URL after redirects.
    pub final_url: String,
    /// Upstream HTTP status code, when observed.
    pub status: Option<u16>,
    /// Tier that produced the accepted document.
    pub tier: FetchTier,
    /// Byte length of the raw HTML/text body before Markdown conversion.
    pub html_bytes: usize,
    /// Visible character count of the retrieved HTML/text body.
    pub visible_chars: usize,
    /// Converted Markdown (or raw non-HTML text) ready for pagination and caching.
    pub markdown: String,
    /// Lowercased response headers.
    pub headers: HashMap<String, String>,
    /// Elapsed wall-clock time in milliseconds.
    pub elapsed_ms: u64,
}

/// Honest refusal or retrieval failure returned when no usable document was obtained.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FetchFailure {
    /// URL syntax or SSRF validation rejected the target or a redirect hop.
    UrlRejected {
        /// Machine-readable refusal code (e.g. `private_address`).
        code: &'static str,
        /// Human-readable refusal reason.
        message: String,
    },
    /// Upstream returned an anti-bot wall, captcha, rate limit, or login gate.
    Blocked {
        /// Classifier reason code (e.g. `cloudflare_challenge`, `login_gate`).
        reason: &'static str,
        /// Upstream HTTP status code, if known.
        status: Option<u16>,
        /// Retrieval tier that observed the wall.
        tier: FetchTier,
        /// Raw body size in bytes.
        html_bytes: usize,
    },
    /// Browser rendered the page but it still lacked readable substance (< 800 visible chars).
    RenderedShell {
        /// Upstream HTTP status code, if known.
        status: Option<u16>,
        /// Retrieval tier that produced the thin shell.
        tier: FetchTier,
        /// Raw body size in bytes.
        html_bytes: usize,
    },
    /// Upstream returned a non-wall 4xx or 5xx HTTP status.
    HttpStatus {
        /// Upstream HTTP status code.
        status: u16,
        /// Retrieval tier that observed the error status.
        tier: FetchTier,
    },
    /// Upstream returned a non-textual binary payload (e.g. `application/pdf`, `image/png`).
    UnsupportedContentType {
        /// Reported MIME content type.
        content_type: String,
        /// Upstream HTTP status code, if known.
        status: Option<u16>,
    },
    /// Network, timeout, browser launch, or HTML-to-Markdown conversion error.
    Transport {
        /// Short machine-readable error code.
        code: String,
        /// Error detail message.
        message: String,
    },
}

impl std::fmt::Display for FetchFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UrlRejected { code, message } => {
                write!(f, "blocked_url ({code}): {message}")
            }
            Self::Blocked { reason, status, .. } => match status {
                Some(code) => write!(f, "blocked: {reason} (HTTP {code})"),
                None => write!(f, "blocked: {reason}"),
            },
            Self::RenderedShell { status, .. } => match status {
                Some(code) => write!(
                    f,
                    "rendered_shell: page still has almost no text after rendering (HTTP {code})"
                ),
                None => write!(
                    f,
                    "rendered_shell: page still has almost no text after rendering"
                ),
            },
            Self::HttpStatus { status, .. } => {
                write!(f, "http_error: upstream returned HTTP {status}")
            }
            Self::UnsupportedContentType { content_type, .. } => {
                write!(f, "unsupported_content_type: {content_type}")
            }
            Self::Transport { code, message } => {
                write!(f, "fetch_error ({code}): {message}")
            }
        }
    }
}

impl std::error::Error for FetchFailure {}

/// Computes the Tier 1 HTTP time budget from the overall request `budget_ms`.
pub fn tier1_share_ms(budget_ms: u64) -> u64 {
    if budget_ms <= HTTP_MIN_MS + BROWSER_RESERVE_MS {
        return budget_ms.max(1);
    }
    let share = (budget_ms as f64 * HTTP_TIER_SHARE) as u64;
    share
        .max(HTTP_MIN_MS)
        .min(budget_ms.saturating_sub(BROWSER_RESERVE_MS))
}

/// Scores a candidate document as `(usable, visible_chars)` so Tier 1 wins when escalation degrades.
pub fn doc_quality(
    status: Option<u16>,
    html: &str,
    headers: &HashMap<String, String>,
) -> (u8, usize) {
    let info = classify_str(status, Some(html), Some(headers));
    let visible = visible_len(html);
    let empty = visible < NOTHING_ARRIVED_VISIBLE;
    let usable = if info.blocked || status.unwrap_or(200) >= 400 || empty {
        0
    } else {
        1
    };
    (usable, visible)
}

/// Fetches `url` via the agent's default configuration, using Tier 1 HTTP first and escalating to Chromium.
pub fn tool_web_fetch(
    input: &crate::tools::dtos::WebFetchInput,
    cache: &ToolCache,
    uuid_gen: &dyn crate::utils::uuid::UuidGenerator,
) -> Result<crate::tools::dtos::WebFetchResponse, String> {
    tool_web_fetch_with_config(input, &AgentConfig::default(), cache, uuid_gen)
}

/// Fetches `url` honoring `config` (including `web_fetch_allow_private_networks`).
pub fn tool_web_fetch_with_config(
    input: &crate::tools::dtos::WebFetchInput,
    config: &AgentConfig,
    cache: &ToolCache,
    uuid_gen: &dyn crate::utils::uuid::UuidGenerator,
) -> Result<crate::tools::dtos::WebFetchResponse, String> {
    #[cfg(test)]
    let default_locator: Option<&dyn BrowserLocator> = None;
    #[cfg(not(test))]
    let default_loc_val = SystemBrowserLocator::default();
    #[cfg(not(test))]
    let default_locator: Option<&dyn BrowserLocator> = Some(&default_loc_val);

    let options = WebFetchOptions::from_config(config);
    tool_web_fetch_with_tiers(
        input,
        &options,
        cache,
        uuid_gen,
        &ReqwestHttpTier,
        default_locator,
        None,
        &SystemHostResolver,
    )
}

/// Convenience helper for executing `web_fetch` with an injected [`BrowserRunner`].
pub fn tool_web_fetch_with_runner(
    input: &crate::tools::dtos::WebFetchInput,
    cache: &ToolCache,
    uuid_gen: &dyn crate::utils::uuid::UuidGenerator,
    custom_runner: Option<&dyn BrowserRunner>,
) -> Result<crate::tools::dtos::WebFetchResponse, String> {
    tool_web_fetch_with_locator(input, cache, uuid_gen, None, custom_runner)
}

/// Variant of `tool_web_fetch` supporting runner and locator injection for testing and customization.
pub fn tool_web_fetch_with_locator(
    input: &crate::tools::dtos::WebFetchInput,
    cache: &ToolCache,
    uuid_gen: &dyn crate::utils::uuid::UuidGenerator,
    locator: Option<&dyn BrowserLocator>,
    custom_runner: Option<&dyn BrowserRunner>,
) -> Result<crate::tools::dtos::WebFetchResponse, String> {
    tool_web_fetch_with_tiers(
        input,
        &WebFetchOptions::default(),
        cache,
        uuid_gen,
        &ReqwestHttpTier,
        locator,
        custom_runner,
        &SystemHostResolver,
    )
}

/// Full dependency-injected entrypoint for `web_fetch` with caching and cursor pagination.
#[allow(clippy::too_many_arguments)]
pub fn tool_web_fetch_with_tiers(
    input: &crate::tools::dtos::WebFetchInput,
    options: &WebFetchOptions,
    cache: &ToolCache,
    uuid_gen: &dyn crate::utils::uuid::UuidGenerator,
    http_tier: &dyn HttpTier,
    locator: Option<&dyn BrowserLocator>,
    custom_runner: Option<&dyn BrowserRunner>,
    resolver: &dyn HostResolver,
) -> Result<crate::tools::dtos::WebFetchResponse, String> {
    if let Some(cursor) = &input.cursor {
        let page = cache.web_lines.next_page(cursor)?;
        return Ok(crate::tools::dtos::WebFetchResponse {
            content: page.items.join("\n"),
            count: page.count,
            total_lines: page.total,
            cursor: page.cursor,
            hint: page.hint,
            response_headers: None,
            from_cache: true,
        });
    }

    let raw_url: String = input
        .url
        .clone()
        .filter(|u| !u.trim().is_empty())
        .ok_or_else(|| {
            "No `url` and no `cursor` were given. Give `url` to start a new fetch, or `cursor` to read the next page.".to_string()
        })?;

    let cache_key = normalize_url(&raw_url)
        .map(|u| u.to_string())
        .unwrap_or_else(|_| raw_url.trim().to_string());

    let (cached_doc, from_cache) = if !input.force_refetch
        && let Some(doc) = cache.web_documents.get(&cache_key)
    {
        (doc, true)
    } else {
        cache.web_documents.invalidate(&cache_key);
        let report = fetch_url_detailed(
            &raw_url,
            options,
            http_tier,
            locator,
            custom_runner,
            resolver,
            Some(Arc::clone(&cache.browser_state)),
        )
        .map_err(|failure| failure.to_string())?;

        let doc = CachedWebDocument {
            content: report.markdown,
            response_headers: report.headers,
        };
        cache.web_documents.insert(cache_key, doc.clone());
        (doc, false)
    };

    let lines: Vec<String> = cached_doc.content.lines().map(str::to_string).collect();
    let page = cache.web_lines.create_session(lines, uuid_gen);

    Ok(crate::tools::dtos::WebFetchResponse {
        content: page.items.join("\n"),
        count: page.count,
        total_lines: page.total,
        cursor: page.cursor,
        hint: page.hint,
        response_headers: if input.headers {
            Some(cached_doc.response_headers)
        } else {
            None
        },
        from_cache,
    })
}

/// Executes the full two-tier retrieval pipeline and returns a detailed report or structured failure.
#[allow(clippy::too_many_arguments)]
pub fn fetch_url_detailed(
    raw_url: &str,
    options: &WebFetchOptions,
    http_tier: &dyn HttpTier,
    locator: Option<&dyn BrowserLocator>,
    custom_runner: Option<&dyn BrowserRunner>,
    resolver: &dyn HostResolver,
    browser_state: Option<Arc<Mutex<BrowserStateStore>>>,
) -> Result<FetchReport, FetchFailure> {
    let started = Instant::now();
    let deadline = started + Duration::from_millis(options.timeout_ms.max(1));

    let validated =
        validate_url(raw_url, options.allow_private_networks, resolver).map_err(|e| {
            tracing::warn!(
                error_code = WEB_FETCH_SSRF_ERROR,
                code = e.code,
                url = %raw_url,
                "web_fetch rejected unsafe URL"
            );
            FetchFailure::UrlRejected {
                code: e.code,
                message: e.message,
            }
        })?;
    let target_url = validated.url.to_string();

    let owned_cdp_runner: Option<CdpBrowserRunner> = if custom_runner.is_none() {
        locator.and_then(|l| l.locate()).map(|install| {
            let mut r =
                CdpBrowserRunner::new(install.executable_path).with_max_bytes(options.max_bytes);
            if let Some(ref state) = browser_state {
                r = r.with_state_store(Arc::clone(state));
            }
            r
        })
    } else {
        None
    };
    let active_runner: Option<&dyn BrowserRunner> =
        custom_runner.or_else(|| owned_cdp_runner.as_ref().map(|r| r as &dyn BrowserRunner));

    let ua = active_runner
        .and_then(|r| r.user_agent())
        .unwrap_or_else(|| DEFAULT_USER_AGENT.to_string());

    let remaining_ms = deadline
        .saturating_duration_since(Instant::now())
        .as_millis() as u64;
    let tier1_budget = Duration::from_millis(tier1_share_ms(remaining_ms));

    let mut http_error: Option<HttpTierError> = None;
    let http_res: Option<RawHttpResponse> = match http_tier.fetch(
        &target_url,
        tier1_budget,
        options.max_bytes,
        &ua,
        options.allow_private_networks,
        resolver,
    ) {
        Ok(res) => Some(res),
        Err(HttpTierError::UnsafeUrl(err)) => {
            tracing::warn!(
                error_code = WEB_FETCH_SSRF_ERROR,
                code = err.code,
                url = %target_url,
                "web_fetch rejected unsafe redirect"
            );
            return Err(FetchFailure::UrlRejected {
                code: err.code,
                message: err.message,
            });
        }
        Err(err) => {
            tracing::debug!(error = %err, url = %target_url, "Tier 1 HTTP failed; considering browser escalation");
            http_error = Some(err);
            None
        }
    };

    let mut http_decoded: Option<(String, bool, Option<&'static str>, bool)> = None;
    if let Some(ref res) = http_res {
        if !is_textual(res.content_type.as_deref()) {
            return Err(FetchFailure::UnsupportedContentType {
                content_type: res
                    .content_type
                    .clone()
                    .unwrap_or_else(|| "application/octet-stream".to_string()),
                status: Some(res.status),
            });
        }
        let html = decode_body(&res.body, res.content_type.as_deref());
        let info = classify_str(Some(res.status), Some(&html), Some(&res.headers));
        let mut shell =
            looks_like_js_shell(Some(&html), Some(res.status), res.content_type.as_deref());
        if !info.blocked && !shell && res.status < 400 {
            return build_report(
                &res.final_url,
                Some(res.status),
                FetchTier::Http,
                res.content_type.as_deref(),
                &html,
                res.headers.clone(),
                started,
            );
        }
        if !info.blocked && !shell && (400..500).contains(&res.status) {
            shell = true;
        }
        http_decoded = Some((html, info.blocked, info.reason, shell));
    }

    if let Some(runner) = active_runner {
        let browser_budget = deadline.saturating_duration_since(Instant::now());
        if !browser_budget.is_zero() {
            match runner.render_url_with_options(
                &target_url,
                browser_budget,
                options.allow_private_networks,
            ) {
                Ok(doc) => {
                    return evaluate_browser_result(
                        &target_url,
                        doc,
                        http_res.as_ref(),
                        http_decoded.as_ref().map(|(h, _, _, _)| h.as_str()),
                        started,
                    );
                }
                Err(BrowserError::UnsafeRedirect(msg)) => {
                    return Err(FetchFailure::UrlRejected {
                        code: "private_address",
                        message: msg,
                    });
                }
                Err(err) => {
                    tracing::warn!(
                        code = crate::tools::registry::builtin::strings::TOOL_W001_BROWSER_FETCH_FAILED,
                        error = %err,
                        url = %target_url,
                        "Headless browser tier failed; evaluating Tier 1 result if available"
                    );
                    if http_res.is_none() {
                        return Err(FetchFailure::Transport {
                            code: "browser_failed".to_string(),
                            message: err.to_string(),
                        });
                    }
                }
            }
        }
    }

    if let Some(res) = http_res {
        let (html, blocked, reason, shell) =
            http_decoded.expect("http_decoded set when http_res is Some");
        return verdict_for_tier1(res, html, blocked, reason, shell, started);
    }

    let err = http_error.expect("http_error set when http_res is None");
    tracing::error!(
        name = "tool.web.fetch_failed",
        error_code = WEB_FETCH_HTTP_ERROR,
        error = %err,
        url = %target_url,
        "web_fetch failed without a usable response"
    );
    Err(FetchFailure::Transport {
        code: err.code().to_string(),
        message: err.to_string(),
    })
}

fn evaluate_browser_result(
    target_url: &str,
    doc: RenderedDocument,
    http_res: Option<&RawHttpResponse>,
    http_html: Option<&str>,
    started: Instant,
) -> Result<FetchReport, FetchFailure> {
    if !is_textual(doc.content_type.as_deref()) {
        return Err(FetchFailure::UnsupportedContentType {
            content_type: doc
                .content_type
                .clone()
                .unwrap_or_else(|| "application/octet-stream".to_string()),
            status: doc.status,
        });
    }

    if let (Some(h_res), Some(h_html)) = (http_res, http_html) {
        let h_quality = doc_quality(Some(h_res.status), h_html, &h_res.headers);
        let b_quality = doc_quality(doc.status, &doc.html_body, &doc.headers);
        if h_quality.0 == 1 && !renders_empty(Some(h_html)) && b_quality < h_quality {
            tracing::info!(
                url = %target_url,
                "browser result scored lower than Tier 1; keeping Tier 1 document"
            );
            return build_report(
                &h_res.final_url,
                Some(h_res.status),
                FetchTier::Http,
                h_res.content_type.as_deref(),
                h_html,
                h_res.headers.clone(),
                started,
            );
        }
    }

    let info = classify_str(doc.status, Some(&doc.html_body), Some(&doc.headers));
    if info.blocked {
        let reason = info.reason.unwrap_or("blocked");
        tracing::warn!(
            error_code = WEB_FETCH_BLOCKED_ERROR,
            reason,
            status = ?doc.status,
            url = %target_url,
            "web_fetch blocked by upstream wall"
        );
        return Err(FetchFailure::Blocked {
            reason,
            status: doc.status,
            tier: FetchTier::Browser,
            html_bytes: doc.html_body.len(),
        });
    }

    if let Some(status) = doc.status
        && status >= 400
    {
        tracing::warn!(
            error_code = WEB_FETCH_HTTP_ERROR,
            status,
            url = %target_url,
            "web_fetch upstream returned HTTP error status"
        );
        return Err(FetchFailure::HttpStatus {
            status,
            tier: FetchTier::Browser,
        });
    }

    let is_html = doc
        .content_type
        .as_deref()
        .is_none_or(|ct| ct.to_ascii_lowercase().contains("html"));
    if is_html && renders_empty(Some(&doc.html_body)) {
        tracing::warn!(
            error_code = WEB_FETCH_SHELL_ERROR,
            status = ?doc.status,
            html_bytes = doc.html_body.len(),
            url = %target_url,
            "web_fetch browser render produced an empty shell"
        );
        return Err(FetchFailure::RenderedShell {
            status: doc.status,
            tier: FetchTier::Browser,
            html_bytes: doc.html_body.len(),
        });
    }

    build_report(
        &doc.final_url,
        doc.status,
        FetchTier::Browser,
        doc.content_type.as_deref(),
        &doc.html_body,
        doc.headers,
        started,
    )
}

fn verdict_for_tier1(
    res: RawHttpResponse,
    html: String,
    blocked: bool,
    reason: Option<&'static str>,
    shell: bool,
    started: Instant,
) -> Result<FetchReport, FetchFailure> {
    if blocked {
        let r = reason.unwrap_or("blocked");
        return Err(FetchFailure::Blocked {
            reason: r,
            status: Some(res.status),
            tier: FetchTier::Http,
            html_bytes: res.body.len(),
        });
    }
    if res.status >= 400 {
        return Err(FetchFailure::HttpStatus {
            status: res.status,
            tier: FetchTier::Http,
        });
    }
    if shell {
        return Err(FetchFailure::RenderedShell {
            status: Some(res.status),
            tier: FetchTier::Http,
            html_bytes: res.body.len(),
        });
    }
    build_report(
        &res.final_url,
        Some(res.status),
        FetchTier::Http,
        res.content_type.as_deref(),
        &html,
        res.headers,
        started,
    )
}

fn should_convert_html(body: &str, content_type: Option<&str>) -> bool {
    let ct_is_html = content_type
        .map(|ct| ct.to_ascii_lowercase().contains("html"))
        .unwrap_or(true);
    ct_is_html || body.trim_start().starts_with('<')
}

fn build_report(
    final_url: &str,
    status: Option<u16>,
    tier: FetchTier,
    content_type: Option<&str>,
    body: &str,
    headers: HashMap<String, String>,
    started: Instant,
) -> Result<FetchReport, FetchFailure> {
    let markdown = if should_convert_html(body, content_type) {
        let converted = convert(body, None).map_err(|e| FetchFailure::Transport {
            code: "html2md_failed".to_string(),
            message: format!("Failed to convert HTML to Markdown: {e}"),
        })?;
        replace_inline_image_data_uris(&converted.content.unwrap_or_default())
    } else {
        body.to_string()
    };

    Ok(FetchReport {
        final_url: final_url.to_string(),
        status,
        tier,
        html_bytes: body.len(),
        visible_chars: visible_len(body),
        markdown,
        headers,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
