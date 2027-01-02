//! Restorable observation-masking compressor for previous-turn `web_fetch` tool results.
//! Unit tests live in the sibling `web_fetch_tests.rs` sidecar.

use crate::context_compression::ToolResultCompressor;
use crate::datamark::{EXTERNAL_DATA_END, EXTERNAL_DATA_START, wrap_tool_result};
use serde_json::{Map, Value};

/// LLM-facing tool name handled by [`WebFetchCompressor`].
pub const WEB_FETCH_TOOL_NAME: &str = "web_fetch";

const MAX_TITLE_CHARS: usize = 100;
const STATUS_KEY: &str = "status";
const STATUS_SUCCESS: &str = "success";
const DATA_KEY: &str = "data";
const FIELD_COMPRESSED: &str = "compressed";
const FIELD_URL: &str = "url";
const FIELD_TITLE: &str = "title";
const FIELD_CONTENT: &str = "content";
const FIELD_COUNT: &str = "count";
const FIELD_TOTAL_LINES: &str = "total_lines";
const FIELD_ORIGINAL_CHARS: &str = "original_chars";
const FIELD_CURSOR: &str = "cursor";
const FIELD_HINT: &str = "hint";
const FIELD_FROM_CACHE: &str = "from_cache";
const FIELD_RESPONSE_HEADERS: &str = "response_headers";
const FIELD_HEADERS_OMITTED: &str = "headers_omitted";

/// Observation-masking compressor for `web_fetch` tool results from previous turns.
///
/// Replaces verbose Markdown page content (and optional HTTP response headers) with a compact,
/// restorable JSON stub preserving recovery coordinates (`url`, extracted heading `title`,
/// `count`, `total_lines`, `original_chars`, `cursor`, `hint`, `from_cache`) while keeping
/// Spotlighting/datamark envelopes intact.
#[derive(Debug, Default, Clone, Copy)]
pub struct WebFetchCompressor;

impl ToolResultCompressor for WebFetchCompressor {
    fn tool_name(&self) -> &'static str {
        WEB_FETCH_TOOL_NAME
    }

    fn compress_tool_content(
        &self,
        raw_content: &str,
        call_args: Option<&Value>,
    ) -> Option<String> {
        let (is_datamarked, inner_json) = unwrap_datamark_envelope(raw_content);
        let parsed: Value = serde_json::from_str(inner_json).ok()?;

        if parsed.get(STATUS_KEY).and_then(|s| s.as_str()) != Some(STATUS_SUCCESS) {
            return None;
        }
        let data = parsed.get(DATA_KEY)?.as_object()?;
        if data.get(FIELD_COMPRESSED).and_then(|v| v.as_bool()) == Some(true) {
            return None;
        }
        let body = data.get(FIELD_CONTENT)?.as_str()?;

        let url = call_args
            .and_then(|args| args.get(FIELD_URL))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let title = extract_markdown_title(body);
        let count = data.get(FIELD_COUNT).and_then(|v| v.as_u64());
        let total_lines = data.get(FIELD_TOTAL_LINES).and_then(|v| v.as_u64());
        let original_chars = body.chars().count();

        let notice = build_omission_notice(url, count, total_lines, original_chars);
        let mut stub_data = Map::new();
        stub_data.insert(FIELD_COMPRESSED.to_string(), Value::Bool(true));
        if let Some(url_str) = url {
            stub_data.insert(FIELD_URL.to_string(), Value::String(url_str.to_string()));
        }
        if let Some(title_str) = title {
            stub_data.insert(FIELD_TITLE.to_string(), Value::String(title_str));
        }
        stub_data.insert(FIELD_CONTENT.to_string(), Value::String(notice));
        copy_if_present(data, &mut stub_data, FIELD_COUNT);
        copy_if_present(data, &mut stub_data, FIELD_TOTAL_LINES);
        stub_data.insert(
            FIELD_ORIGINAL_CHARS.to_string(),
            Value::from(original_chars as u64),
        );
        copy_if_present(data, &mut stub_data, FIELD_CURSOR);
        copy_if_present(data, &mut stub_data, FIELD_HINT);
        copy_if_present(data, &mut stub_data, FIELD_FROM_CACHE);
        if data
            .get(FIELD_RESPONSE_HEADERS)
            .is_some_and(|v| !v.is_null())
        {
            stub_data.insert(FIELD_HEADERS_OMITTED.to_string(), Value::Bool(true));
        }

        let mut envelope_obj = Map::new();
        envelope_obj.insert(
            STATUS_KEY.to_string(),
            Value::String(STATUS_SUCCESS.to_string()),
        );
        envelope_obj.insert(DATA_KEY.to_string(), Value::Object(stub_data));

        let serialized = serde_json::to_string(&Value::Object(envelope_obj)).ok()?;
        let output = if is_datamarked {
            wrap_tool_result(WEB_FETCH_TOOL_NAME, &serialized)
        } else {
            serialized
        };

        if output.len() >= raw_content.len() {
            return None;
        }
        Some(output)
    }
}

fn copy_if_present(src: &Map<String, Value>, dst: &mut Map<String, Value>, key: &str) {
    if let Some(val) = src.get(key)
        && !val.is_null()
    {
        dst.insert(key.to_string(), val.clone());
    }
}

fn unwrap_datamark_envelope(raw: &str) -> (bool, &str) {
    let Some(after_start) = raw.strip_prefix(EXTERNAL_DATA_START) else {
        return (false, raw);
    };
    let Some(after_start_nl) = after_start.strip_prefix('\n') else {
        return (false, raw);
    };
    let Some((_provenance_line, body_and_end)) = after_start_nl.split_once('\n') else {
        return (false, raw);
    };
    let Some(inner) = body_and_end.strip_suffix(EXTERNAL_DATA_END) else {
        return (false, raw);
    };
    let Some(inner_trimmed) = inner.strip_suffix('\n') else {
        return (false, raw);
    };
    (true, inner_trimmed)
}

fn extract_markdown_title(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('#') {
            continue;
        }
        let heading = trimmed.trim_start_matches('#').trim();
        let cleaned = sanitize_title(heading);
        if cleaned.is_empty()
            || cleaned.contains(EXTERNAL_DATA_START)
            || cleaned.contains(EXTERNAL_DATA_END)
        {
            return None;
        }
        return Some(truncate_chars(&cleaned, MAX_TITLE_CHARS));
    }
    None
}

fn sanitize_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else if !ch.is_control() {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => {
            let mut out = text[..idx].trim_end().to_string();
            out.push('…');
            out
        }
        None => text.to_string(),
    }
}

fn build_omission_notice(
    url: Option<&str>,
    count: Option<u64>,
    total_lines: Option<u64>,
    original_chars: usize,
) -> String {
    let span = match (count, total_lines) {
        (Some(c), Some(t)) => format!("{c} of {t} lines ({original_chars} chars)"),
        (Some(c), None) => format!("{c} lines ({original_chars} chars)"),
        _ => format!("{original_chars} chars"),
    };
    match url {
        Some(u) => format!(
            "[Already read in a previous turn; {span} omitted for {u}. Do not re-fetch unless you need an exact detail not in your prior notes; to read remaining unseen lines, send cursor only.]"
        ),
        None => format!(
            "[Already read in a previous turn; {span} omitted. Do not re-fetch unless you need an exact detail not in your prior notes; to read remaining unseen lines, send cursor only.]"
        ),
    }
}

#[cfg(test)]
#[path = "web_fetch_tests.rs"]
mod tests;
