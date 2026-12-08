//! Structured diagnostic telemetry and URL redaction for `web_fetch` continuous improvement.
//!
//! Unit tests live in the sibling `telemetry_tests.rs` sidecar.

use serde::{Deserialize, Serialize};
use url::Url;

/// Tracing event name emitted once per `web_fetch` URL or cache-hit invocation.
pub const EVENT_WEB_FETCH_OUTCOME: &str = "tool.web_fetch.outcome";

/// Tracing event name emitted when headless browser rendering fails or finishes with diagnostics.
pub const EVENT_WEB_FETCH_BROWSER: &str = "tool.web_fetch.browser_diagnostics";

/// Tracing event name emitted when serving a cached pagination slice via `cursor`.
pub const EVENT_WEB_FETCH_CURSOR: &str = "tool.web_fetch.cursor_page";

/// Standardized error code for URL syntax or SSRF validation rejections (`NFR-004`).
pub const ERR_WEB_FETCH_SSRF: &str = "WEB-4002";

/// Standardized error code for anti-bot, CAPTCHA, rate-limit, or login-gate blocks (`NFR-004`).
pub const ERR_WEB_FETCH_BLOCKED: &str = "WEB-4003";

/// Standardized error code for upstream 4xx/5xx HTTP status errors (`NFR-004`).
pub const ERR_WEB_FETCH_HTTP: &str = "WEB-4004";

/// Standardized error code for empty post-render JavaScript shells (`NFR-004`).
pub const ERR_WEB_FETCH_SHELL: &str = "WEB-4005";

/// Standardized error code for unsupported non-textual MIME content types (`NFR-004`).
pub const ERR_WEB_FETCH_UNSUPPORTED_CT: &str = "WEB-4006";

/// Standardized error code for transport, timeout, browser launch, or HTML conversion errors (`NFR-004`).
pub const ERR_WEB_FETCH_TRANSPORT: &str = "WEB-4007";

/// Replacement placeholder written in place of redacted credentials or sensitive query values (`NFR-009`).
pub const REDACTED_VALUE: &str = "[REDACTED]";

const MAX_LOG_URL_CHARS: usize = 512;
const MAX_LOG_TITLE_CHARS: usize = 120;

const SENSITIVE_QUERY_KEYS: &[&str] = &[
    "token",
    "access_token",
    "id_token",
    "refresh_token",
    "api_key",
    "apikey",
    "key",
    "secret",
    "client_secret",
    "password",
    "passwd",
    "pwd",
    "auth",
    "authorization",
    "sig",
    "signature",
    "session",
    "session_id",
    "sessionid",
    "sid",
    "cookie",
    "jwt",
    "bearer",
    "code",
    "credential",
    "x-api-key",
    "x-amz-signature",
    "x-amz-security-token",
    "x-amz-credential",
    "email",
];

fn is_sensitive_query_key(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    SENSITIVE_QUERY_KEYS.contains(&lower.as_str())
        || lower.ends_with("_token")
        || lower.ends_with("_secret")
        || lower.ends_with("_key")
        || lower.ends_with("_password")
        || lower.ends_with("_sig")
}

/// Redacts embedded credentials, fragments, and sensitive query parameters from `raw` (`NFR-009`).
pub fn sanitize_url_for_log(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(mut parsed) = Url::parse(trimmed) {
        parsed.set_fragment(None);
        let had_creds = !parsed.username().is_empty() || parsed.password().is_some();
        if had_creds {
            let _ = parsed.set_username(REDACTED_VALUE);
            let _ = parsed.set_password(None);
        }

        let sanitized_query = parsed.query().map(|_| {
            let mut parts: Vec<String> = Vec::new();
            for (k, v) in parsed.query_pairs() {
                let encoded_k: String =
                    url::form_urlencoded::byte_serialize(k.as_bytes()).collect();
                if is_sensitive_query_key(&k) {
                    parts.push(format!("{encoded_k}={REDACTED_VALUE}"));
                } else {
                    let encoded_v: String =
                        url::form_urlencoded::byte_serialize(v.as_bytes()).collect();
                    parts.push(format!("{encoded_k}={encoded_v}"));
                }
            }
            parts.join("&")
        });

        parsed.set_query(None);
        let mut out = parsed.to_string();
        if had_creds {
            out = out.replace("%5BREDACTED%5D", REDACTED_VALUE);
        }
        if let Some(q) = sanitized_query
            && !q.is_empty()
        {
            out.push('?');
            out.push_str(&q);
        }
        return truncate_chars(&out, MAX_LOG_URL_CHARS);
    }

    let without_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let redacted_creds = mask_authority_credentials(without_frag);
    let clean: String = redacted_creds.chars().filter(|c| !c.is_control()).collect();
    truncate_chars(&clean, MAX_LOG_URL_CHARS)
}

fn mask_authority_credentials(raw: &str) -> String {
    let Some(scheme_end) = raw.find("://") else {
        return raw.to_string();
    };
    let authority_start = scheme_end + 3;
    let rest = &raw[authority_start..];
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let Some(at_pos) = authority.rfind('@') else {
        return raw.to_string();
    };
    format!(
        "{}{}{}{}",
        &raw[..authority_start],
        REDACTED_VALUE,
        &authority[at_pos..],
        &rest[authority_end..]
    )
}

/// Extracts the lowercased hostname from `raw` for grouping telemetry by site.
pub fn extract_host_for_log(raw: &str) -> String {
    Url::parse(raw.trim())
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_default()
}

/// Collapses whitespace, strips control characters, and caps `title` length for diagnostic logs.
pub fn sanitize_title_for_log(title: &str) -> Option<String> {
    let collapsed = collapse_clean_whitespace(title);
    if collapsed.is_empty() {
        None
    } else {
        Some(truncate_chars(&collapsed, MAX_LOG_TITLE_CHARS))
    }
}

/// Collapses whitespace/control characters and truncates diagnostic messages to `max_chars`.
pub fn truncate_diagnostic_text(text: &str, max_chars: usize) -> String {
    let collapsed = collapse_clean_whitespace(text);
    truncate_chars(&collapsed, max_chars)
}

fn collapse_clean_whitespace(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    for (count, (idx, _)) in text.char_indices().enumerate() {
        if count == max_chars {
            return text[..idx].to_string();
        }
    }
    text.to_string()
}

/// Fine-grained diagnostics collected inside a Tier 2 CDP browser render pass.
#[derive(Clone, Debug, Default, Serialize, Deserialize, Eq, PartialEq)]
pub struct BrowserDiagnostics {
    /// Count of cached origin cookies replayed into the browser tab (names/values omitted).
    pub cookies_replayed: usize,
    /// Count of cookies captured into the in-memory origin store after rendering.
    pub cookies_stored: usize,
    /// Whether passive anti-bot challenge polling executed on this page.
    pub challenge_watched: bool,
    /// Initial block classification reason that triggered challenge polling.
    pub challenge_initial_reason: Option<String>,
    /// Elapsed milliseconds spent waiting passively on the challenge page.
    pub challenge_waited_ms: u64,
    /// `true` if passive polling observed visible text clearing to usable substance.
    pub challenge_cleared: bool,
    /// `true` if the challenge page remained static past the stability threshold.
    pub challenge_static_wall: bool,
    /// Number of prior consecutive static-wall hits recorded for this origin.
    pub static_wall_prior_hits: usize,
    /// `true` if a newly earned clearance cookie triggered a one-shot page reload.
    pub clearance_reloaded: bool,
    /// Whether DOM stability settlement polling ran for a thin `2xx` SPA page.
    pub settle_ran: bool,
    /// Elapsed milliseconds spent waiting for DOM settlement.
    pub settle_waited_ms: u64,
    /// Visible DOM text length before settlement polling began.
    pub settle_chars_before: usize,
    /// Visible DOM text length after settlement polling ended.
    pub settle_chars_after: usize,
    /// Whether open Shadow DOM flattening evaluated in the tab.
    pub shadow_flatten_ran: bool,
    /// Whether the flattened Shadow DOM snapshot replaced the outer HTML.
    pub shadow_flatten_used: bool,
    /// Visible character count of the HTML before Shadow DOM flattening.
    pub shadow_chars_before: usize,
    /// Visible character count of the flattened Shadow DOM snapshot.
    pub shadow_chars_after: usize,
    /// `true` if the browser runner relaunched after a dead-connection error and retried.
    pub browser_retried: bool,
    /// `true` if the extracted DOM HTML exceeded `max_bytes` and was truncated.
    pub truncated: bool,
}

/// Complete, redacted per-invocation telemetry record for `web_fetch` continuous improvement.
#[derive(Clone, Debug, Default, Serialize, Deserialize, Eq, PartialEq)]
pub struct FetchTelemetry {
    /// Sanitized requested URL (`[REDACTED]` credentials/secrets, fragment stripped).
    pub url: String,
    /// Sanitized final URL after redirects or client navigation, when observed.
    pub final_url: Option<String>,
    /// Lowercased hostname extracted from the requested URL.
    pub host: String,
    /// High-level fetch outcome (`ok`, `cache_hit`, `url_rejected`, `blocked`, `rendered_shell`, `http_error`, `unsupported_content_type`, `transport_error`).
    pub outcome: String,
    /// Standardized error code (`WEB-4002`..`WEB-4007`) when `outcome` is a failure.
    pub error_code: Option<String>,
    /// Machine-readable refusal or error sub-reason (`private_address`, `datadome`, `login_gate`, `http_404`, `timeout`, etc.).
    pub failure_reason: Option<String>,
    /// Truncated human-readable error description on failure.
    pub error_detail: Option<String>,
    /// Winning or deciding tier (`cache`, `http`, `browser`, `none`).
    pub tier: String,
    /// Final upstream HTTP status code, when observed.
    pub status: Option<u16>,
    /// Final upstream `Content-Type`, when observed.
    pub content_type: Option<String>,
    /// Sanitized `<title>` of the final document, when present.
    pub page_title: Option<String>,
    /// Byte length of the accepted raw HTML/text body (0 on failure or cache hit).
    pub html_bytes: usize,
    /// Visible character count of the accepted body (0 on failure or cache hit).
    pub visible_chars: usize,
    /// Byte length of the resulting Markdown document.
    pub markdown_bytes: usize,
    /// Line count produced for cursor pagination, when applicable.
    pub total_lines: Option<usize>,
    /// Total wall-clock elapsed milliseconds for this invocation.
    pub elapsed_ms: u64,
    /// `true` when served directly from `ToolCache::web_documents`.
    pub from_cache: bool,
    /// `true` when the caller requested `force_refetch`.
    pub force_refetch: bool,
    /// `true` when Tier 1 direct HTTP executed.
    pub tier1_attempted: bool,
    /// Elapsed milliseconds spent in Tier 1 HTTP.
    pub tier1_elapsed_ms: Option<u64>,
    /// HTTP status observed by Tier 1.
    pub tier1_status: Option<u16>,
    /// Number of HTTP redirects followed in Tier 1.
    pub tier1_redirects: Option<usize>,
    /// Raw byte length read by Tier 1.
    pub tier1_bytes: Option<usize>,
    /// Whether Tier 1 truncated the response at `max_bytes`.
    pub tier1_truncated: Option<bool>,
    /// Visible characters measured on the Tier 1 decoded HTML/text body.
    pub tier1_visible_chars: Option<usize>,
    /// Classifier block reason observed on the Tier 1 response, if any.
    pub tier1_block_reason: Option<String>,
    /// Whether Tier 1 classified the response as a thin JavaScript shell.
    pub tier1_js_shell: Option<bool>,
    /// Error code returned by Tier 1 when Tier 1 failed before returning an HTTP response.
    pub tier1_error_code: Option<String>,
    /// Truncated error message when Tier 1 failed.
    pub tier1_error: Option<String>,
    /// `true` when retrieval escalated to Tier 2 headless browser rendering.
    pub escalated: bool,
    /// Trigger reason for Tier 2 escalation (`transport_error`, `timeout`, `http_4xx`, `js_shell`, `blocked:<reason>`).
    pub escalation_reason: Option<String>,
    /// `true` when a headless browser runner was available for escalation.
    pub browser_available: bool,
    /// Elapsed milliseconds spent in Tier 2 browser rendering.
    pub tier2_elapsed_ms: Option<u64>,
    /// Main-document HTTP status observed in Tier 2.
    pub tier2_status: Option<u16>,
    /// HTML byte length returned by Tier 2.
    pub tier2_bytes: Option<usize>,
    /// Visible characters measured on the Tier 2 rendered HTML.
    pub tier2_visible_chars: Option<usize>,
    /// Classifier block reason observed on the Tier 2 document, if any.
    pub tier2_block_reason: Option<String>,
    /// Specific login-gate evidence matched on Tier 2 failure, if any.
    pub tier2_login_evidence: Option<String>,
    /// Truncated error message when Tier 2 browser rendering failed.
    pub tier2_error: Option<String>,
    /// `true` when Tier 1 was retained because Tier 2 scored lower in `doc_quality`.
    pub tier1_kept_over_tier2: bool,
    /// Fine-grained Tier 2 CDP browser diagnostics when Tier 2 ran.
    pub browser: Option<BrowserDiagnostics>,
}

/// Emits one non-blocking structured `tracing` event summarizing a `web_fetch` outcome (`NFR-001`, `NFR-002`, `NFR-004`).
pub fn emit_fetch_telemetry(record: &FetchTelemetry) {
    let json = serde_json::to_string(record).unwrap_or_else(|_| "{}".to_string());
    let final_url = record.final_url.as_deref().unwrap_or("");
    let escalation_reason = record.escalation_reason.as_deref().unwrap_or("");

    if record.outcome == "ok" || record.outcome == "cache_hit" {
        tracing::info!(
            name = EVENT_WEB_FETCH_OUTCOME,
            outcome = %record.outcome,
            tier = %record.tier,
            host = %record.host,
            url = %record.url,
            final_url = %final_url,
            status = ?record.status,
            elapsed_ms = record.elapsed_ms,
            html_bytes = record.html_bytes,
            visible_chars = record.visible_chars,
            markdown_bytes = record.markdown_bytes,
            total_lines = ?record.total_lines,
            escalated = record.escalated,
            escalation_reason = %escalation_reason,
            from_cache = record.from_cache,
            telemetry = %json,
            "web_fetch completed"
        );
    } else {
        let error_code = record
            .error_code
            .as_deref()
            .unwrap_or(ERR_WEB_FETCH_TRANSPORT);
        let failure_reason = record.failure_reason.as_deref().unwrap_or("unknown");
        tracing::error!(
            name = EVENT_WEB_FETCH_OUTCOME,
            error_code = %error_code,
            outcome = %record.outcome,
            failure_reason = %failure_reason,
            tier = %record.tier,
            host = %record.host,
            url = %record.url,
            final_url = %final_url,
            status = ?record.status,
            elapsed_ms = record.elapsed_ms,
            escalated = record.escalated,
            escalation_reason = %escalation_reason,
            telemetry = %json,
            "web_fetch failed"
        );
    }
}

/// Emits structured Tier 2 CDP diagnostics for failed or notable browser renders (`NFR-002`, `NFR-009`).
pub fn emit_browser_diagnostics(
    url: &str,
    origin: &str,
    elapsed_ms: u64,
    error: Option<&str>,
    diagnostics: &BrowserDiagnostics,
) {
    let sanitized_url = sanitize_url_for_log(url);
    let sanitized_origin = sanitize_url_for_log(origin);
    let json = serde_json::to_string(diagnostics).unwrap_or_else(|_| "{}".to_string());
    if let Some(err) = error {
        let truncated_err = truncate_diagnostic_text(err, 240);
        tracing::warn!(
            name = EVENT_WEB_FETCH_BROWSER,
            url = %sanitized_url,
            origin = %sanitized_origin,
            elapsed_ms,
            error = %truncated_err,
            diagnostics = %json,
            "Tier 2 browser render failed"
        );
    } else {
        tracing::debug!(
            name = EVENT_WEB_FETCH_BROWSER,
            url = %sanitized_url,
            origin = %sanitized_origin,
            elapsed_ms,
            diagnostics = %json,
            "Tier 2 browser render diagnostics"
        );
    }
}

#[cfg(test)]
#[path = "telemetry_tests.rs"]
mod tests;
