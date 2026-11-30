//! Content-aware anti-bot, login-gate, and JavaScript-shell classifier.
//!
//! Unit tests live in the sibling `classify_tests.rs` sidecar.

use regex::Regex;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

/// Minimum visible characters in an HTML page with `<script>` before skipping browser escalation.
pub const JS_SHELL_VISIBLE_FLOOR: usize = 1_500;

/// Minimum visible characters required after browser rendering to consider a page non-empty.
pub const RENDERED_SHELL_MAX_VISIBLE: usize = 800;

/// Minimum visible characters for a candidate document to outrank a blocked/error response.
pub const NOTHING_ARRIVED_VISIBLE: usize = 150;

/// Visible character count above which soft vendor markers are treated as embedded widgets, not walls.
pub const CONTENT_RICH_VISIBLE: usize = 1_500;

/// Maximum byte size of a minimal Cloudflare header-triggered empty shell.
pub const EMPTY_SHELL_MAX: usize = 2_000;

/// Prefix byte window scanned by vendor wall signatures.
pub const SIGNATURE_WINDOW_BYTES: usize = 262_144;

/// Classification verdict indicating whether a retrieved response is a block wall or usable document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockInfo {
    /// `true` when the response represents a bot wall, rate limit, captcha, or login gate.
    pub blocked: bool,
    /// Machine-readable reason identifier when `blocked` is `true`.
    pub reason: Option<&'static str>,
}

impl BlockInfo {
    /// Returns a non-blocked [`BlockInfo`].
    pub const fn clean() -> Self {
        Self {
            blocked: false,
            reason: None,
        }
    }

    /// Returns a blocked [`BlockInfo`] carrying the given reason code.
    pub const fn wall(reason: &'static str) -> Self {
        Self {
            blocked: true,
            reason: Some(reason),
        }
    }
}

static RE_STRIP_BLOCKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<script.*?</script>|<style.*?</style>|<!--.*?-->")
        .expect("strip blocks regex")
});
static RE_TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("tags regex"));
static RE_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").expect("title regex"));
static RE_BODY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<body[^>]*>(.*?)</body>").expect("body regex"));
static RE_NOSCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<noscript[^>]*>(.*?)</noscript>").expect("noscript regex"));

static RE_HARD_CLOUDFLARE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(attention required! \| cloudflare|error 1020|cf-error-details)")
        .expect("hard cloudflare regex")
});

static RE_SOFT_CLOUDFLARE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(just a moment\.\.\.|cf-chl|cf_chl_opt|enable javascript and cookies to continue|challenge-platform/h/[bc]/orchestrate/chl_page)",
    )
    .expect("soft cloudflare regex")
});
static RE_SOFT_AKAMAI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)access denied.*reference #").expect("akamai regex"));
static RE_SOFT_IMPERVA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(_incapsula_resource|incapsula incident id|incapsula\.com)")
        .expect("imperva regex")
});
static RE_SOFT_AWS_WAF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(your request was blocked|error-blocked-by-waf|invalid\s*`?accesskeyid|aws_waf_challenge)",
    )
    .expect("aws waf regex")
});
static RE_SOFT_BOT_DETECTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(bot-detection-anonymous|redirecting to login|checking your browser|verifying your browser)",
    )
    .expect("bot detection regex")
});
static RE_SOFT_CAPTCHA_GENERIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(are you a robot|verify you are human|complete the captcha|solve the captcha|unusual traffic)",
    )
    .expect("captcha generic regex")
});
static RE_SOFT_PLEASE_ENABLE_JS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)please enable javascript").expect("please enable js regex"));

static RE_WIDGET_DATADOME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(geo\.captcha-delivery\.com|dd_cookie_test|datadome\.co)")
        .expect("datadome regex")
});
static RE_WIDGET_PERIMETERX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(px-captcha|_pxhd|px-cloud\.net|perimeterx\.net|sec-if-cpt-container)")
        .expect("perimeterx regex")
});

static RE_CAPTCHA_RECAPTCHA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(g-recaptcha|recaptcha/api|recaptcha\.net)").expect("recaptcha regex")
});
static RE_CAPTCHA_HCAPTCHA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(h-captcha|hcaptcha\.com)").expect("hcaptcha regex"));
static RE_CAPTCHA_TURNSTILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(cf-turnstile|challenges\.cloudflare\.com/turnstile)")
        .expect("turnstile regex")
});

static RE_CHALLENGE_TITLES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(just a moment|attention required|access denied|verify you are human|are you a robot|unusual traffic|error 1020|pardon our interruption|prove your humanity|checking your browser|one moment,? please|verify you are a real person|temporarily blocked)",
    )
    .expect("challenge titles regex")
});

static RE_LOGIN_FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)type=["']?password"#).expect("login field regex"));
static RE_LOGIN_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(log ?in|sign ?in|log ?on|authentication)\b").expect("login title regex")
});
static LOGIN_PHRASES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?i)log ?in to\b",
        r"(?i)log into\b",
        r"(?i)sign in to\b",
        r"(?i)forgot (?:your )?password",
        r"(?i)continue with (?:google|apple|phone|facebook)",
        r"(?i)create (?:a |new )?account",
        r"(?i)(?:username|email)[ ,]+or[ ,]+(?:email|password)",
        r"(?i)mobile number, username",
    ]
    .into_iter()
    .map(|p| Regex::new(p).expect("login phrase regex"))
    .collect()
});

/// Extracts and trims the document `<title>` text (up to 200 characters) for diagnostics and wall detection.
pub fn extract_title(html: &str) -> String {
    RE_TITLE
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().chars().take(200).collect())
        .unwrap_or_default()
}

fn collapse_whitespace_char_len(s: &str) -> usize {
    let mut chars = 0usize;
    let mut first = true;
    for word in s.split_whitespace() {
        if !first {
            chars += 1;
        }
        chars += word.chars().count();
        first = false;
    }
    chars
}

/// Counts visible characters in `html` after stripping scripts, styles, comments, and HTML tags.
pub fn visible_len(html: &str) -> usize {
    let stripped = RE_STRIP_BLOCKS.replace_all(html, " ");
    let mut slice: &str = stripped.as_ref();

    // A truncated document leaves its last <script> or <style> open; drop any dangling block
    // before stripping tags so embedded JS does not inflate visible character counts.
    for (open_tag, close_tag) in [("<script", "</script"), ("<style", "</style")] {
        let low = slice.to_ascii_lowercase();
        if let Some(cut) = low.rfind(open_tag)
            && !low[cut..].contains(close_tag)
            && slice.is_char_boundary(cut)
        {
            slice = &slice[..cut];
        }
    }

    let text = RE_TAGS.replace_all(slice, " ");
    collapse_whitespace_char_len(text.as_ref())
}

fn is_content_rich(visible: usize, title: &str) -> bool {
    visible >= CONTENT_RICH_VISIBLE && !RE_CHALLENGE_TITLES.is_match(title)
}

fn has_noscript_js_required(html: &str) -> bool {
    for cap in RE_NOSCRIPT.captures_iter(html) {
        if let Some(inner) = cap.get(1) {
            let lower = inner.as_str().to_ascii_lowercase();
            if let Some(pos) = lower.find("enable javascript")
                && pos <= 300
            {
                return true;
            }
        }
    }
    false
}

/// Inspects `body_text` and `title` for authentication-wall evidence, returning a short diagnostic reason when found.
pub fn login_gate_evidence(body_text: &str, title: &str) -> Option<String> {
    if RE_LOGIN_FIELD.is_match(body_text) {
        return Some("password field rendered".to_string());
    }
    if RE_LOGIN_TITLE.is_match(title) && LOGIN_PHRASES.iter().any(|p| p.is_match(body_text)) {
        let short_title: String = title.chars().take(40).collect();
        return Some(format!("title {short_title:?} plus auth phrasing"));
    }
    let hits = LOGIN_PHRASES
        .iter()
        .filter(|p| p.is_match(body_text))
        .count();
    if hits >= 2 {
        return Some(format!("{hits} distinct authentication phrases"));
    }
    None
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    if max_bytes >= s.len() {
        return s.len();
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Classifies an HTTP/browser response as an anti-bot wall, login gate, or clean document.
pub fn classify(
    status: Option<u16>,
    body: Option<&[u8]>,
    headers: Option<&HashMap<String, String>>,
) -> BlockInfo {
    let raw_bytes = body.unwrap_or(&[]);
    let window_slice = &raw_bytes[..raw_bytes.len().min(SIGNATURE_WINDOW_BYTES)];
    let window_decoded = String::from_utf8_lossy(window_slice);
    let body_text: &str = window_decoded.as_ref();

    if RE_HARD_CLOUDFLARE.is_match(body_text) {
        return BlockInfo::wall("cloudflare_block");
    }

    if status == Some(429) {
        return BlockInfo::wall("rate_limited");
    }

    let full_decoded: Option<Cow<'_, str>> = if raw_bytes.len() >= SIGNATURE_WINDOW_BYTES {
        Some(String::from_utf8_lossy(raw_bytes))
    } else {
        None
    };
    let wide: &str = full_decoded.as_deref().unwrap_or(body_text);
    let visible = visible_len(wide);
    let title = extract_title(body_text);

    if !is_content_rich(visible, &title) {
        let soft_checks: [(&'static str, &Regex); 6] = [
            ("cloudflare_challenge", &RE_SOFT_CLOUDFLARE),
            ("akamai", &RE_SOFT_AKAMAI),
            ("imperva", &RE_SOFT_IMPERVA),
            ("aws_waf", &RE_SOFT_AWS_WAF),
            ("bot_detection", &RE_SOFT_BOT_DETECTION),
            ("captcha_generic", &RE_SOFT_CAPTCHA_GENERIC),
        ];
        for (reason, pattern) in soft_checks {
            if pattern.is_match(body_text) {
                return BlockInfo::wall(reason);
            }
        }
        if has_noscript_js_required(body_text) || RE_SOFT_PLEASE_ENABLE_JS.is_match(body_text) {
            return BlockInfo::wall("js_required");
        }
        if visible < 3_000 {
            for (reason, pattern) in [
                ("datadome", &*RE_WIDGET_DATADOME),
                ("perimeterx", &*RE_WIDGET_PERIMETERX),
            ] {
                if pattern.is_match(body_text) {
                    return BlockInfo::wall(reason);
                }
            }
        }
        if visible < 1_500 {
            for (reason, pattern) in [
                ("recaptcha", &*RE_CAPTCHA_RECAPTCHA),
                ("hcaptcha", &*RE_CAPTCHA_HCAPTCHA),
                ("turnstile", &*RE_CAPTCHA_TURNSTILE),
            ] {
                if pattern.is_match(body_text) {
                    return BlockInfo::wall(reason);
                }
            }
        }
    }

    if visible < JS_SHELL_VISIBLE_FLOOR && RE_CHALLENGE_TITLES.is_match(&title) {
        return BlockInfo::wall("challenge_page");
    }

    if (RENDERED_SHELL_MAX_VISIBLE..JS_SHELL_VISIBLE_FLOOR).contains(&visible)
        && login_gate_evidence(wide, &title).is_some()
    {
        return BlockInfo::wall("login_gate");
    }

    if let Some(code) = status.filter(|s| *s == 403 || *s == 503) {
        if visible < 2_000 {
            return BlockInfo::wall(if code == 403 { "http_403" } else { "http_503" });
        }
        return BlockInfo::clean();
    }

    let server_header = headers
        .and_then(|h| {
            h.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("server"))
                .map(|(_, v)| v.as_str())
        })
        .unwrap_or("");
    if server_header.to_ascii_lowercase().contains("cloudflare")
        && body_text.len() < EMPTY_SHELL_MAX
    {
        let lowered_title = title.to_ascii_lowercase();
        if lowered_title.is_empty()
            || lowered_title.contains("moment")
            || lowered_title.contains("attention")
        {
            return BlockInfo::wall("cloudflare_challenge");
        }
    }

    let _ = floor_char_boundary;
    BlockInfo::clean()
}

/// Convenience wrapper for [`classify`] taking an `&str` body.
pub fn classify_str(
    status: Option<u16>,
    html: Option<&str>,
    headers: Option<&HashMap<String, String>>,
) -> BlockInfo {
    classify(status, html.map(str::as_bytes), headers)
}

/// Returns `true` when an HTML document rendered via Chromium still lacks readable substance.
pub fn renders_empty(html: Option<&str>) -> bool {
    match html {
        Some(h) => visible_len(h) < RENDERED_SHELL_MAX_VISIBLE,
        None => true,
    }
}

/// Returns `true` when an HTML response contains `<script` and has thin visible text (< 1,500 chars).
pub fn looks_like_js_shell(
    html: Option<&str>,
    status: Option<u16>,
    content_type: Option<&str>,
) -> bool {
    if let Some(ct) = content_type
        && !ct.to_ascii_lowercase().contains("html")
    {
        return false;
    }
    let Some(html) = html else {
        return true;
    };
    if html.is_empty() {
        return true;
    }
    if status.is_some_and(|s| s >= 400) {
        return false;
    }
    if !html.to_ascii_lowercase().contains("<script") {
        return false;
    }
    let body_slice = RE_BODY
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
        .unwrap_or(html);
    visible_len(body_slice) < JS_SHELL_VISIBLE_FLOOR
}

#[cfg(test)]
#[path = "classify_tests.rs"]
mod tests;
