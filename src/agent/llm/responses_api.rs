//! OpenAI Responses API wire-protocol translation, SSE frame parsing, and async HTTP transport.
//!
//! Translates FastMD's canonical Chat Completions conversation history and tool schemas into
//! OpenAI Responses API payloads (compatible with both the OpenAI Platform `/v1/responses`
//! endpoint and the ChatGPT subscription `/backend-api/codex/responses` endpoint), and parses
//! non-streaming JSON or streaming SSE responses back into the canonical Chat Completions JSON
//! shape consumed by `agent_impl` and `llm_client::parse_usage_block` (`AGENT-001`).
//! Unit tests live in the sibling `responses_api_tests.rs` sidecar.

use crate::error::AgentError;
use serde_json::{Map, Value, json};

/// Default Responses API endpoint for ChatGPT subscription OAuth backends.
pub const DEFAULT_CHATGPT_RESPONSES_URL: &str = "https://chatgpt.com/backend-api/codex/responses";

/// Default Responses API endpoint for OpenAI Platform API backends.
pub const DEFAULT_OPENAI_RESPONSES_URL: &str = "https://api.openai.com/v1/responses";

/// Standardized `[NFR-004]` error code for HTTP transport and status failures against Responses API.
pub const ERR_CODE_RESPONSES_HTTP: &str = "LLM-RESP-4001";

/// Standardized `[NFR-004]` error code for JSON deserialization or schema mismatches in Responses API payloads.
pub const ERR_CODE_RESPONSES_PARSE: &str = "LLM-RESP-4002";

/// Standardized `[NFR-004]` error code for SSE framing, stream error events, or incomplete stream failures.
pub const ERR_CODE_RESPONSES_STREAM: &str = "LLM-RESP-4003";

// Protocol string constants ([RUST-021]).
const ACCEPT_HEADER_VALUE: &str = "text/event-stream, application/json";
const CONTENT_TYPE_EVENT_STREAM: &str = "text/event-stream";
const SSE_DONE_SENTINEL: &str = "[DONE]";

const ROLE_SYSTEM: &str = "system";
const ROLE_DEVELOPER: &str = "developer";
const ROLE_USER: &str = "user";
const ROLE_ASSISTANT: &str = "assistant";
const ROLE_TOOL: &str = "tool";

const ITEM_TYPE_MESSAGE: &str = "message";
const ITEM_TYPE_FUNCTION_CALL: &str = "function_call";
const ITEM_TYPE_FUNCTION_CALL_OUTPUT: &str = "function_call_output";
const ITEM_TYPE_REASONING: &str = "reasoning";

const PART_TYPE_TEXT: &str = "text";
const PART_TYPE_INPUT_TEXT: &str = "input_text";
const PART_TYPE_IMAGE_URL: &str = "image_url";
const PART_TYPE_INPUT_IMAGE: &str = "input_image";
const PART_TYPE_OUTPUT_TEXT: &str = "output_text";
const PART_TYPE_REFUSAL: &str = "refusal";
const PART_TYPE_SUMMARY_TEXT: &str = "summary_text";

const TOOL_TYPE_FUNCTION: &str = "function";
const TOOL_CHOICE_AUTO: &str = "auto";

const FINISH_REASON_STOP: &str = "stop";
const FINISH_REASON_TOOL_CALLS: &str = "tool_calls";
const FINISH_REASON_LENGTH: &str = "length";
const FINISH_REASON_CONTENT_FILTER: &str = "content_filter";

const EVENT_RESPONSE_COMPLETED: &str = "response.completed";
const EVENT_RESPONSE_INCOMPLETE: &str = "response.incomplete";
const EVENT_RESPONSE_FAILED: &str = "response.failed";
const EVENT_ERROR: &str = "error";
const EVENT_OUTPUT_TEXT_DELTA: &str = "response.output_text.delta";
const EVENT_OUTPUT_TEXT_DONE: &str = "response.output_text.done";
const EVENT_REFUSAL_DELTA: &str = "response.refusal.delta";
const EVENT_REFUSAL_DONE: &str = "response.refusal.done";
const EVENT_REASONING_SUMMARY_DELTA: &str = "response.reasoning_summary_text.delta";
const EVENT_REASONING_SUMMARY_DONE: &str = "response.reasoning_summary_text.done";
const EVENT_OUTPUT_ITEM_ADDED: &str = "response.output_item.added";
const EVENT_OUTPUT_ITEM_DONE: &str = "response.output_item.done";
const EVENT_FN_ARGS_DELTA: &str = "response.function_call_arguments.delta";
const EVENT_FN_ARGS_DONE: &str = "response.function_call_arguments.done";

// ─────────────────────────────────────────────────────────────────────────────
// Request translation (Chat Completions -> Responses API)
// ─────────────────────────────────────────────────────────────────────────────

/// Translate a Chat Completions message list and tool schema into an OpenAI Responses API request body.
///
/// - Leading `system` messages are joined with `"\n\n"` into the top-level `"instructions"` field.
/// - Later `system` messages are preserved as `"developer"` input messages.
/// - `user` messages support both plain text strings and multimodal content arrays (e.g. vision `image_url`).
/// - `assistant` messages emit an `"output_text"` message item when content is non-empty and one
///   `"function_call"` item per entry in `"tool_calls"`.
/// - `tool` messages become `"function_call_output"` items linked by `call_id`.
/// - Non-empty `tools` are flattened from Chat Completions `{ type, function: { ... } }` format to
///   Responses API `{ type, name, description, parameters }` format alongside `"tool_choice": "auto"`.
pub fn build_responses_request(
    model: &str,
    messages: &[Value],
    tools: &Value,
    max_output_tokens: u32,
    stream: bool,
) -> Value {
    let (instructions, rest) = extract_leading_instructions(messages);

    let mut input_items = Vec::with_capacity(rest.len());
    for msg in rest {
        translate_message_to_input_items(msg, &mut input_items);
    }

    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(model.to_string()));
    if let Some(inst) = instructions {
        body.insert("instructions".to_string(), Value::String(inst));
    }
    body.insert("input".to_string(), Value::Array(input_items));
    body.insert("store".to_string(), Value::Bool(false));
    body.insert("stream".to_string(), Value::Bool(stream));

    if max_output_tokens > 0 {
        body.insert(
            "max_output_tokens".to_string(),
            Value::Number(serde_json::Number::from(max_output_tokens)),
        );
    }

    let translated_tools = translate_tools(tools);
    if !translated_tools.is_empty() {
        body.insert("tools".to_string(), Value::Array(translated_tools));
        body.insert(
            "tool_choice".to_string(),
            Value::String(TOOL_CHOICE_AUTO.to_string()),
        );
    }

    Value::Object(body)
}

/// Split leading consecutive `role == "system"` or `role == "developer"` messages
/// into a single joined instructions string.
fn extract_leading_instructions(messages: &[Value]) -> (Option<String>, &[Value]) {
    let leading_count = messages
        .iter()
        .take_while(|m| {
            matches!(
                m.get("role").and_then(Value::as_str),
                Some(ROLE_SYSTEM) | Some(ROLE_DEVELOPER)
            )
        })
        .count();

    if leading_count == 0 {
        return (None, messages);
    }

    let mut parts: Vec<String> = Vec::with_capacity(leading_count);
    for msg in &messages[..leading_count] {
        if let Some(text) = extract_plain_text_content(msg.get("content"))
            && !text.is_empty()
        {
            parts.push(text);
        }
    }

    let instructions = if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    };

    (instructions, &messages[leading_count..])
}

/// Extract plain text from a string or array-of-text-parts message content value.
fn extract_plain_text_content(content: Option<&Value>) -> Option<String> {
    match content? {
        Value::String(s) => Some(s.clone()),
        Value::Array(arr) => {
            let mut joined = String::new();
            for part in arr {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    if !joined.is_empty() {
                        joined.push('\n');
                    }
                    joined.push_str(text);
                }
            }
            Some(joined)
        }
        _ => None,
    }
}

/// Translate a single non-leading Chat Completions message into zero or more Responses API input items.
fn translate_message_to_input_items(msg: &Value, out: &mut Vec<Value>) {
    let role = msg.get("role").and_then(Value::as_str).unwrap_or("");
    match role {
        ROLE_SYSTEM | ROLE_DEVELOPER => {
            let parts = translate_input_content(msg.get("content"));
            out.push(json!({
                "type": ITEM_TYPE_MESSAGE,
                "role": ROLE_DEVELOPER,
                "content": parts,
            }));
        }
        ROLE_USER => {
            let parts = translate_input_content(msg.get("content"));
            out.push(json!({
                "type": ITEM_TYPE_MESSAGE,
                "role": ROLE_USER,
                "content": parts,
            }));
        }
        ROLE_ASSISTANT => {
            translate_assistant_message(msg, out);
        }
        ROLE_TOOL => {
            let call_id = msg
                .get("tool_call_id")
                .or_else(|| msg.get("call_id"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let output = stringify_content_value(msg.get("content"));
            out.push(json!({
                "type": ITEM_TYPE_FUNCTION_CALL_OUTPUT,
                "call_id": call_id,
                "output": output,
            }));
        }
        _ => {
            // Preserve unknown roles as user-like input text if they carry content.
            if !role.is_empty() {
                let parts = translate_input_content(msg.get("content"));
                if !parts.is_empty() {
                    out.push(json!({
                        "type": ITEM_TYPE_MESSAGE,
                        "role": role,
                        "content": parts,
                    }));
                }
            }
        }
    }
}

/// Translate user or developer message `content` into Responses API content parts.
fn translate_input_content(content: Option<&Value>) -> Vec<Value> {
    match content {
        Some(Value::String(s)) => vec![json!({
            "type": PART_TYPE_INPUT_TEXT,
            "text": s,
        })],
        Some(Value::Array(arr)) => arr.iter().filter_map(translate_user_content_part).collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(other) => vec![json!({
            "type": PART_TYPE_INPUT_TEXT,
            "text": stringify_json_value(other),
        })],
    }
}

/// Translate one element of a multimodal user message content array.
fn translate_user_content_part(part: &Value) -> Option<Value> {
    let part_type = part.get("type").and_then(Value::as_str)?;
    match part_type {
        PART_TYPE_TEXT | PART_TYPE_INPUT_TEXT => {
            let text = part.get("text").and_then(Value::as_str).unwrap_or("");
            Some(json!({
                "type": PART_TYPE_INPUT_TEXT,
                "text": text,
            }))
        }
        PART_TYPE_IMAGE_URL => {
            let img_field = part.get("image_url")?;
            let (url, detail) = match img_field {
                Value::String(u) => (u.as_str(), None),
                Value::Object(obj) => (
                    obj.get("url").and_then(Value::as_str)?,
                    obj.get("detail").and_then(Value::as_str),
                ),
                _ => return None,
            };
            let mut mapped = Map::new();
            mapped.insert(
                "type".to_string(),
                Value::String(PART_TYPE_INPUT_IMAGE.to_string()),
            );
            mapped.insert("image_url".to_string(), Value::String(url.to_string()));
            if let Some(d) = detail {
                mapped.insert("detail".to_string(), Value::String(d.to_string()));
            }
            Some(Value::Object(mapped))
        }
        PART_TYPE_INPUT_IMAGE => Some(part.clone()),
        _ => None,
    }
}

/// Translate an `assistant` message into an optional `output_text` message item and `function_call` items.
fn translate_assistant_message(msg: &Value, out: &mut Vec<Value>) {
    match msg.get("content") {
        Some(Value::String(s)) if !s.is_empty() => {
            out.push(json!({
                "type": ITEM_TYPE_MESSAGE,
                "role": ROLE_ASSISTANT,
                "content": [{
                    "type": PART_TYPE_OUTPUT_TEXT,
                    "text": s,
                }],
            }));
        }
        Some(Value::Array(arr)) => {
            let parts: Vec<Value> = arr
                .iter()
                .filter_map(|p| {
                    let t = p.get("type").and_then(Value::as_str)?;
                    if t == PART_TYPE_TEXT || t == PART_TYPE_OUTPUT_TEXT {
                        let text = p.get("text").and_then(Value::as_str)?;
                        if text.is_empty() {
                            return None;
                        }
                        Some(json!({
                            "type": PART_TYPE_OUTPUT_TEXT,
                            "text": text,
                        }))
                    } else {
                        None
                    }
                })
                .collect();
            if !parts.is_empty() {
                out.push(json!({
                    "type": ITEM_TYPE_MESSAGE,
                    "role": ROLE_ASSISTANT,
                    "content": parts,
                }));
            }
        }
        _ => {}
    }

    if let Some(tool_calls) = msg.get("tool_calls").and_then(Value::as_array) {
        for tc in tool_calls {
            out.push(translate_tool_call_to_input_item(tc));
        }
    }
}

/// Translate a single Chat Completions `tool_calls` entry into a Responses API `function_call` item.
fn translate_tool_call_to_input_item(tc: &Value) -> Value {
    let call_id = tc
        .get("id")
        .or_else(|| tc.get("call_id"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let fn_obj = tc.get("function");
    let name = fn_obj
        .and_then(|f| f.get("name"))
        .or_else(|| tc.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let arguments = stringify_arguments_value(
        fn_obj
            .and_then(|f| f.get("arguments"))
            .or_else(|| tc.get("arguments")),
    );

    json!({
        "type": ITEM_TYPE_FUNCTION_CALL,
        "call_id": call_id,
        "name": name,
        "arguments": arguments,
    })
}

/// Flatten Chat Completions tool definitions into Responses API tool definitions.
fn translate_tools(tools: &Value) -> Vec<Value> {
    let Some(arr) = tools.as_array() else {
        return Vec::new();
    };
    arr.iter().filter_map(translate_single_tool).collect()
}

/// Convert one tool entry from Chat Completions nested `{ type, function: { ... } }` format
/// (or pass through an already-flat Responses API function tool).
fn translate_single_tool(tool: &Value) -> Option<Value> {
    let obj = tool.as_object()?;
    if let Some(func) = obj.get("function").and_then(Value::as_object) {
        let name = func.get("name")?.as_str()?;
        let mut flat = Map::new();
        let tool_type = obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or(TOOL_TYPE_FUNCTION);
        flat.insert("type".to_string(), Value::String(tool_type.to_string()));
        flat.insert("name".to_string(), Value::String(name.to_string()));
        if let Some(desc) = func.get("description") {
            flat.insert("description".to_string(), desc.clone());
        }
        if let Some(params) = func.get("parameters") {
            flat.insert("parameters".to_string(), params.clone());
        }
        if let Some(strict) = func.get("strict").or_else(|| obj.get("strict")) {
            flat.insert("strict".to_string(), strict.clone());
        }
        Some(Value::Object(flat))
    } else if obj.get("type").and_then(Value::as_str).is_some()
        && obj.get("name").and_then(Value::as_str).is_some()
    {
        Some(tool.clone())
    } else {
        None
    }
}

fn stringify_arguments_value(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => "{}".to_string(),
        Some(other) => serde_json::to_string(other).unwrap_or_else(|_| "{}".to_string()),
    }
}

fn stringify_content_value(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => stringify_json_value(other),
    }
}

fn stringify_json_value(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Non-streaming JSON response parsing (Responses API -> Chat Completions)
// ─────────────────────────────────────────────────────────────────────────────

/// Extracted message content, reasoning summary, and tool calls from a Responses API `output` array.
struct ParsedOutput {
    content: String,
    reasoning: String,
    tool_calls: Vec<Value>,
}

/// Parse a non-streaming OpenAI Responses API JSON payload into FastMD's canonical
/// Chat Completions JSON shape (`choices[0].message`, `finish_reason`, and `usage`).
pub fn parse_responses_json(resp: &Value) -> Result<Value, AgentError> {
    if !resp.is_object() {
        tracing::error!(
            name = "agent.responses.invalid_schema",
            error_code = ERR_CODE_RESPONSES_PARSE,
            "Responses API payload is not a JSON object."
        );
        return Err(AgentError::InvalidResponseSchema(
            "Responses API payload must be a JSON object".to_string(),
        ));
    }

    if resp.get("status").and_then(Value::as_str) == Some("failed") {
        let detail = resp
            .get("error")
            .map(extract_error_detail)
            .unwrap_or_else(|| "Responses API reported status=failed".to_string());
        tracing::error!(
            name = "agent.responses.failed",
            error_code = ERR_CODE_RESPONSES_PARSE,
            detail = %detail,
            "Responses API returned status=failed."
        );
        return Err(AgentError::RuntimeError(detail));
    }

    if let Some(err_val) = resp.get("error")
        && !err_val.is_null()
        && resp.get("output").is_none()
    {
        let detail = extract_error_detail(err_val);
        tracing::error!(
            name = "agent.responses.error_payload",
            error_code = ERR_CODE_RESPONSES_PARSE,
            detail = %detail,
            "Responses API returned an error payload."
        );
        return Err(AgentError::RuntimeError(detail));
    }

    let output = match resp.get("output").and_then(Value::as_array) {
        Some(arr) => arr,
        None => {
            tracing::error!(
                name = "agent.responses.missing_output",
                error_code = ERR_CODE_RESPONSES_PARSE,
                "Responses API payload missing 'output' array."
            );
            return Err(AgentError::InvalidResponseSchema(
                "Missing 'output' array in Responses API response".to_string(),
            ));
        }
    };

    let parsed = parse_output_items(output);
    let finish_reason = determine_finish_reason(resp, !parsed.tool_calls.is_empty());
    let usage = resp.get("usage").and_then(map_responses_usage);

    Ok(build_canonical_completion(
        parsed.content,
        parsed.reasoning,
        parsed.tool_calls,
        finish_reason,
        usage,
    ))
}

fn parse_output_items(output: &[Value]) -> ParsedOutput {
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut tool_calls = Vec::new();

    for item in output {
        let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
        match item_type {
            ITEM_TYPE_MESSAGE => append_message_item_text(item, &mut content),
            ITEM_TYPE_FUNCTION_CALL => tool_calls.push(parse_function_call_item(item)),
            ITEM_TYPE_REASONING => append_reasoning_item_text(item, &mut reasoning),
            _ => {}
        }
    }

    ParsedOutput {
        content,
        reasoning,
        tool_calls,
    }
}

fn append_message_item_text(item: &Value, content: &mut String) {
    match item.get("content") {
        Some(Value::Array(parts)) => {
            for part in parts {
                let part_type = part.get("type").and_then(Value::as_str).unwrap_or("");
                match part_type {
                    PART_TYPE_OUTPUT_TEXT => {
                        if let Some(text) = part.get("text").and_then(Value::as_str) {
                            content.push_str(text);
                        }
                    }
                    PART_TYPE_REFUSAL => {
                        if let Some(refusal) = part
                            .get("refusal")
                            .or_else(|| part.get("text"))
                            .and_then(Value::as_str)
                        {
                            content.push_str(refusal);
                        }
                    }
                    _ => {}
                }
            }
        }
        Some(Value::String(s)) => content.push_str(s),
        _ => {}
    }
}

fn append_reasoning_item_text(item: &Value, reasoning: &mut String) {
    if let Some(summary) = item.get("summary").and_then(Value::as_array) {
        for part in summary {
            if part.get("type").and_then(Value::as_str) == Some(PART_TYPE_SUMMARY_TEXT)
                && let Some(text) = part.get("text").and_then(Value::as_str)
            {
                reasoning.push_str(text);
            }
        }
    }
}

fn parse_function_call_item(item: &Value) -> Value {
    let id = item
        .get("call_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| item.get("id").and_then(Value::as_str))
        .unwrap_or("");
    let name = item.get("name").and_then(Value::as_str).unwrap_or("");
    let arguments = stringify_arguments_value(item.get("arguments"));

    json!({
        "id": id,
        "type": TOOL_TYPE_FUNCTION,
        "function": {
            "name": name,
            "arguments": arguments,
        }
    })
}

fn determine_finish_reason(resp: &Value, has_tool_calls: bool) -> &'static str {
    if has_tool_calls {
        return FINISH_REASON_TOOL_CALLS;
    }
    match resp.get("status").and_then(Value::as_str) {
        Some("incomplete") => {
            let reason = resp
                .get("incomplete_details")
                .and_then(|d| d.get("reason"))
                .and_then(Value::as_str);
            match reason {
                Some("content_filter") => FINISH_REASON_CONTENT_FILTER,
                _ => FINISH_REASON_LENGTH,
            }
        }
        _ => FINISH_REASON_STOP,
    }
}

/// Map Responses API `usage` fields into canonical Chat Completions `usage` fields
/// expected by `crate::llm_client::parse_usage_block`.
fn map_responses_usage(usage: &Value) -> Option<Value> {
    let prompt_tokens = usage
        .get("input_tokens")
        .or_else(|| usage.get("prompt_tokens"))
        .and_then(Value::as_u64);
    let completion_tokens = usage
        .get("output_tokens")
        .or_else(|| usage.get("completion_tokens"))
        .and_then(Value::as_u64);
    let total_tokens = usage.get("total_tokens").and_then(Value::as_u64);

    if prompt_tokens.is_none() && completion_tokens.is_none() && total_tokens.is_none() {
        return None;
    }

    let prompt = prompt_tokens.unwrap_or(0);
    let completion = completion_tokens.unwrap_or(0);
    let total = total_tokens.unwrap_or_else(|| prompt.saturating_add(completion));

    let cached_tokens = usage
        .get("input_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .or_else(|| {
            usage
                .get("prompt_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
        })
        .and_then(Value::as_u64);

    let reasoning_tokens = usage
        .get("output_tokens_details")
        .and_then(|d| d.get("reasoning_tokens"))
        .or_else(|| {
            usage
                .get("completion_tokens_details")
                .and_then(|d| d.get("reasoning_tokens"))
        })
        .and_then(Value::as_u64);

    let mut mapped = Map::new();
    mapped.insert("prompt_tokens".to_string(), json!(prompt));
    mapped.insert("completion_tokens".to_string(), json!(completion));
    mapped.insert("total_tokens".to_string(), json!(total));

    if let Some(cached) = cached_tokens {
        mapped.insert(
            "prompt_tokens_details".to_string(),
            json!({ "cached_tokens": cached }),
        );
    }
    if let Some(reasoning) = reasoning_tokens {
        mapped.insert(
            "completion_tokens_details".to_string(),
            json!({ "reasoning_tokens": reasoning }),
        );
    }

    Some(Value::Object(mapped))
}

fn build_canonical_completion(
    content: String,
    reasoning: String,
    tool_calls: Vec<Value>,
    finish_reason: &str,
    usage: Option<Value>,
) -> Value {
    let mut message = Map::new();
    message.insert(
        "role".to_string(),
        Value::String(ROLE_ASSISTANT.to_string()),
    );
    message.insert("content".to_string(), Value::String(content));

    if !reasoning.is_empty() {
        message.insert("reasoning_content".to_string(), Value::String(reasoning));
    }
    if !tool_calls.is_empty() {
        message.insert("tool_calls".to_string(), Value::Array(tool_calls));
    }

    let mut root = Map::new();
    root.insert(
        "choices".to_string(),
        json!([{
            "index": 0,
            "message": Value::Object(message),
            "finish_reason": finish_reason,
        }]),
    );

    if let Some(u) = usage {
        root.insert("usage".to_string(), u);
    }

    Value::Object(root)
}

/// Truncate an error snippet to at most `max_chars` characters so verbose
/// upstream error envelopes never bloat logs or leak full response payloads ([NFR-009]).
fn truncate_error_snippet(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}

fn extract_error_detail(err_val: &Value) -> String {
    if let Some(s) = err_val.as_str() {
        return truncate_error_snippet(s, 240);
    }
    let code = err_val
        .get("code")
        .and_then(Value::as_str)
        .or_else(|| err_val.get("type").and_then(Value::as_str));
    let message = err_val.get("message").and_then(Value::as_str);
    match (code, message) {
        (Some(c), Some(m)) if !c.is_empty() && !m.is_empty() => {
            truncate_error_snippet(&format!("{c}: {m}"), 240)
        }
        (_, Some(m)) if !m.is_empty() => truncate_error_snippet(m, 240),
        (Some(c), _) if !c.is_empty() => truncate_error_snippet(c, 240),
        _ => "Unknown error".to_string(),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// SSE streaming response parsing (Responses API SSE -> Chat Completions)
// ─────────────────────────────────────────────────────────────────────────────

/// One parsed Server-Sent Events frame.
struct SseFrame {
    event: Option<String>,
    data: String,
}

/// Incremental state for one streamed `function_call` item.
struct StreamedToolCall {
    item_id: String,
    output_index: Option<u64>,
    call_id: String,
    name: String,
    arguments: String,
}

impl StreamedToolCall {
    fn to_canonical_json(&self) -> Value {
        let id = if !self.call_id.is_empty() {
            self.call_id.as_str()
        } else {
            self.item_id.as_str()
        };
        let args = if self.arguments.is_empty() {
            "{}"
        } else {
            self.arguments.as_str()
        };
        json!({
            "id": id,
            "type": TOOL_TYPE_FUNCTION,
            "function": {
                "name": self.name,
                "arguments": args,
            }
        })
    }
}

/// Parse an OpenAI Responses API Server-Sent Events (SSE) body into FastMD's canonical
/// Chat Completions JSON shape.
///
/// Handles standard CRLF/LF framing, multi-line `data:` payloads, SSE comments (`:`), and
/// `[DONE]` sentinels. Prefers `response.completed` when present while preserving streamed
/// text/reasoning deltas if omitted from the final payload, and falls back to assembling
/// incremental delta / `output_item.done` events if the stream closes without `response.completed`.
pub fn parse_responses_sse(sse_body: &str) -> Result<Value, AgentError> {
    let frames = parse_sse_frames(sse_body);
    let mut acc = SseAccumulator::default();

    for frame in frames {
        acc.apply_frame(frame)?;
    }

    acc.into_result()
}

/// Split an SSE stream body into discrete frames according to the EventSource line protocol.
fn parse_sse_frames(sse_body: &str) -> Vec<SseFrame> {
    let mut frames = Vec::new();
    let mut current_event: Option<String> = None;
    let mut data_lines: Vec<&str> = Vec::new();

    for raw_line in sse_body.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            flush_sse_frame(&mut current_event, &mut data_lines, &mut frames);
            continue;
        }
        if line.starts_with(':') {
            // SSE comment line; ignore.
            continue;
        }
        if let Some((field, raw_val)) = line.split_once(':') {
            let val = raw_val.strip_prefix(' ').unwrap_or(raw_val);
            match field {
                "event" => current_event = Some(val.to_string()),
                "data" => data_lines.push(val),
                _ => {}
            }
        }
    }

    // Flush trailing frame if stream did not end with a blank line.
    flush_sse_frame(&mut current_event, &mut data_lines, &mut frames);
    frames
}

fn flush_sse_frame(
    current_event: &mut Option<String>,
    data_lines: &mut Vec<&str>,
    frames: &mut Vec<SseFrame>,
) {
    let event = current_event.take();
    if data_lines.is_empty() {
        return;
    }
    let data = data_lines.join("\n");
    data_lines.clear();
    if data.trim() == SSE_DONE_SENTINEL {
        return;
    }
    frames.push(SseFrame { event, data });
}

#[derive(Default)]
struct SseAccumulator {
    saw_event: bool,
    output_text: String,
    refusal_text: String,
    reasoning_text: String,
    tool_calls: Vec<StreamedToolCall>,
    completed_response: Option<Value>,
}

impl SseAccumulator {
    fn apply_frame(&mut self, frame: SseFrame) -> Result<(), AgentError> {
        let payload: Value = serde_json::from_str(&frame.data).map_err(|e| {
            tracing::error!(
                name = "agent.responses.sse_invalid_json",
                error_code = ERR_CODE_RESPONSES_STREAM,
                event = ?frame.event,
                error = %e,
                "Malformed JSON in Responses API SSE frame."
            );
            AgentError::JsonParseError(format!("Malformed SSE data JSON: {e}"))
        })?;

        self.saw_event = true;
        let event_kind = payload
            .get("type")
            .and_then(Value::as_str)
            .or(frame.event.as_deref())
            .unwrap_or("");

        match event_kind {
            EVENT_ERROR => return Err(handle_sse_error_event(&payload, false)),
            EVENT_RESPONSE_FAILED => return Err(handle_sse_error_event(&payload, true)),
            EVENT_OUTPUT_TEXT_DELTA => {
                if let Some(delta) = payload.get("delta").and_then(Value::as_str) {
                    self.output_text.push_str(delta);
                }
            }
            EVENT_OUTPUT_TEXT_DONE => {
                if self.output_text.is_empty()
                    && let Some(text) = payload.get("text").and_then(Value::as_str)
                {
                    self.output_text.push_str(text);
                }
            }
            EVENT_REFUSAL_DELTA => {
                if let Some(delta) = payload.get("delta").and_then(Value::as_str) {
                    self.refusal_text.push_str(delta);
                }
            }
            EVENT_REFUSAL_DONE => {
                if self.refusal_text.is_empty()
                    && let Some(text) = payload
                        .get("refusal")
                        .or_else(|| payload.get("text"))
                        .and_then(Value::as_str)
                {
                    self.refusal_text.push_str(text);
                }
            }
            EVENT_REASONING_SUMMARY_DELTA => {
                if let Some(delta) = payload.get("delta").and_then(Value::as_str) {
                    self.reasoning_text.push_str(delta);
                }
            }
            EVENT_REASONING_SUMMARY_DONE => {
                if self.reasoning_text.is_empty()
                    && let Some(text) = payload.get("text").and_then(Value::as_str)
                {
                    self.reasoning_text.push_str(text);
                }
            }
            EVENT_OUTPUT_ITEM_ADDED => self.apply_output_item_added(&payload),
            EVENT_FN_ARGS_DELTA => self.apply_fn_args_delta(&payload),
            EVENT_FN_ARGS_DONE => self.apply_fn_args_done(&payload),
            EVENT_OUTPUT_ITEM_DONE => self.apply_output_item_done(&payload),
            EVENT_RESPONSE_COMPLETED | EVENT_RESPONSE_INCOMPLETE => {
                self.apply_terminal_response(&payload)?;
            }
            _ => {}
        }

        Ok(())
    }

    fn apply_output_item_added(&mut self, payload: &Value) {
        let Some(item) = payload.get("item") else {
            return;
        };
        if item.get("type").and_then(Value::as_str) != Some(ITEM_TYPE_FUNCTION_CALL) {
            return;
        }
        let output_index = payload.get("output_index").and_then(Value::as_u64);
        let item_id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let call_id = item.get("call_id").and_then(Value::as_str).unwrap_or("");
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        let entry = self.find_or_create_tool_call(item_id, call_id, output_index);
        if !name.is_empty() {
            entry.name = name.to_string();
        }
        if !call_id.is_empty() {
            entry.call_id = call_id.to_string();
        }
        if let Some(args) = item.get("arguments").and_then(Value::as_str)
            && !args.is_empty()
            && entry.arguments.is_empty()
        {
            entry.arguments.push_str(args);
        }
    }

    fn apply_fn_args_delta(&mut self, payload: &Value) {
        let item_id = payload.get("item_id").and_then(Value::as_str).unwrap_or("");
        let output_index = payload.get("output_index").and_then(Value::as_u64);
        let delta = payload.get("delta").and_then(Value::as_str).unwrap_or("");
        let entry = self.find_or_create_tool_call(item_id, "", output_index);
        entry.arguments.push_str(delta);
    }

    fn apply_fn_args_done(&mut self, payload: &Value) {
        let item_id = payload.get("item_id").and_then(Value::as_str).unwrap_or("");
        let call_id = payload.get("call_id").and_then(Value::as_str).unwrap_or("");
        let output_index = payload.get("output_index").and_then(Value::as_u64);
        let entry = self.find_or_create_tool_call(item_id, call_id, output_index);
        if let Some(name) = payload.get("name").and_then(Value::as_str)
            && !name.is_empty()
        {
            entry.name = name.to_string();
        }
        if !call_id.is_empty() {
            entry.call_id = call_id.to_string();
        }
        if let Some(args_val) = payload.get("arguments") {
            entry.arguments = stringify_arguments_value(Some(args_val));
        }
    }

    fn apply_output_item_done(&mut self, payload: &Value) {
        let Some(item) = payload.get("item") else {
            return;
        };
        let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
        match item_type {
            ITEM_TYPE_FUNCTION_CALL => {
                let output_index = payload.get("output_index").and_then(Value::as_u64);
                let item_id = item.get("id").and_then(Value::as_str).unwrap_or("");
                let call_id = item.get("call_id").and_then(Value::as_str).unwrap_or("");
                let entry = self.find_or_create_tool_call(item_id, call_id, output_index);
                if !call_id.is_empty() {
                    entry.call_id = call_id.to_string();
                }
                if let Some(name) = item.get("name").and_then(Value::as_str)
                    && !name.is_empty()
                {
                    entry.name = name.to_string();
                }
                if let Some(args_val) = item.get("arguments") {
                    entry.arguments = stringify_arguments_value(Some(args_val));
                }
            }
            ITEM_TYPE_MESSAGE if self.output_text.is_empty() && self.refusal_text.is_empty() => {
                append_message_item_text(item, &mut self.output_text);
            }
            ITEM_TYPE_REASONING if self.reasoning_text.is_empty() => {
                append_reasoning_item_text(item, &mut self.reasoning_text);
            }
            _ => {}
        }
    }

    fn apply_terminal_response(&mut self, payload: &Value) -> Result<(), AgentError> {
        let resp_obj = payload.get("response").unwrap_or(payload);
        let mut canonical = parse_responses_json(resp_obj)?;

        // Backfill streamed deltas if the terminal response object omitted them.
        if let Some(choice) = canonical
            .get_mut("choices")
            .and_then(Value::as_array_mut)
            .and_then(|arr| arr.get_mut(0))
            .and_then(Value::as_object_mut)
            && let Some(msg) = choice.get_mut("message").and_then(Value::as_object_mut)
        {
            let existing_content = msg.get("content").and_then(Value::as_str).unwrap_or("");
            if existing_content.is_empty() {
                let fallback_text = self.combined_text();
                if !fallback_text.is_empty() {
                    msg.insert("content".to_string(), Value::String(fallback_text));
                }
            }

            let has_reasoning = msg
                .get("reasoning_content")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            if !has_reasoning && !self.reasoning_text.is_empty() {
                msg.insert(
                    "reasoning_content".to_string(),
                    Value::String(self.reasoning_text.clone()),
                );
            }

            let has_tools = msg
                .get("tool_calls")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty());
            if !has_tools && !self.tool_calls.is_empty() {
                let calls: Vec<Value> = self
                    .tool_calls
                    .iter()
                    .map(StreamedToolCall::to_canonical_json)
                    .collect();
                msg.insert("tool_calls".to_string(), Value::Array(calls));
                choice.insert(
                    "finish_reason".to_string(),
                    Value::String(FINISH_REASON_TOOL_CALLS.to_string()),
                );
            }
        }

        self.completed_response = Some(canonical);
        Ok(())
    }

    fn find_or_create_tool_call(
        &mut self,
        item_id: &str,
        call_id: &str,
        output_index: Option<u64>,
    ) -> &mut StreamedToolCall {
        if let Some(pos) = self.tool_calls.iter().position(|tc| {
            (!item_id.is_empty() && tc.item_id == item_id)
                || (!call_id.is_empty() && tc.call_id == call_id)
                || (output_index.is_some()
                    && tc.output_index == output_index
                    && (tc.item_id.is_empty() || item_id.is_empty())
                    && (tc.call_id.is_empty() || call_id.is_empty()))
        }) {
            let tc = &mut self.tool_calls[pos];
            if tc.item_id.is_empty() && !item_id.is_empty() {
                tc.item_id = item_id.to_string();
            }
            if tc.call_id.is_empty() && !call_id.is_empty() {
                tc.call_id = call_id.to_string();
            }
            if tc.output_index.is_none() {
                tc.output_index = output_index;
            }
            return &mut self.tool_calls[pos];
        }

        self.tool_calls.push(StreamedToolCall {
            item_id: item_id.to_string(),
            output_index,
            call_id: call_id.to_string(),
            name: String::new(),
            arguments: String::new(),
        });
        let last = self.tool_calls.len() - 1;
        &mut self.tool_calls[last]
    }

    fn combined_text(&self) -> String {
        let mut combined = self.output_text.clone();
        combined.push_str(&self.refusal_text);
        combined
    }

    fn into_result(self) -> Result<Value, AgentError> {
        if let Some(completed) = self.completed_response {
            return Ok(completed);
        }

        if !self.saw_event {
            tracing::error!(
                name = "agent.responses.empty_sse",
                error_code = ERR_CODE_RESPONSES_STREAM,
                "Responses API SSE stream ended without any events."
            );
            return Err(AgentError::InvalidResponseSchema(
                "Empty SSE stream: no response events received".to_string(),
            ));
        }

        let content = self.combined_text();
        let tool_calls: Vec<Value> = self
            .tool_calls
            .iter()
            .map(StreamedToolCall::to_canonical_json)
            .collect();
        let finish_reason = if tool_calls.is_empty() {
            FINISH_REASON_STOP
        } else {
            FINISH_REASON_TOOL_CALLS
        };

        Ok(build_canonical_completion(
            content,
            self.reasoning_text,
            tool_calls,
            finish_reason,
            None,
        ))
    }
}

fn handle_sse_error_event(payload: &Value, is_response_failed: bool) -> AgentError {
    let err_obj = if is_response_failed {
        payload
            .get("response")
            .and_then(|r| r.get("error"))
            .or_else(|| payload.get("error"))
    } else {
        payload.get("error")
    };

    let detail = err_obj
        .map(extract_error_detail)
        .unwrap_or_else(|| extract_error_detail(payload));
    let status = err_obj
        .and_then(|obj| obj.get("status"))
        .or_else(|| payload.get("status"))
        .and_then(Value::as_u64)
        .and_then(|s| u16::try_from(s).ok());

    tracing::error!(
        name = "agent.responses.stream_error",
        error_code = ERR_CODE_RESPONSES_STREAM,
        status = ?status,
        detail = %detail,
        "Responses API SSE stream reported an error event."
    );

    if let Some(code) = status {
        AgentError::HttpError {
            status: code,
            body: detail,
        }
    } else {
        AgentError::RuntimeError(detail)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Async HTTP Transport
// ─────────────────────────────────────────────────────────────────────────────

/// Send a translated Responses API JSON request to `endpoint_url` with Bearer authentication
/// and parse the resulting JSON or SSE response into FastMD's canonical Chat Completions shape.
///
/// Never logs `bearer_token` (`[NFR-009]`). Emits structured `ERROR` logs with `[NFR-004]`
/// error codes on transport, HTTP status, or parsing failures (`[NFR-001]`).
#[tracing::instrument(
    skip_all,
    name = "agent.responses.send",
    fields(
        endpoint = %sanitize_endpoint_for_log(endpoint_url),
        http.status_code = tracing::field::Empty,
        elapsed_ms = tracing::field::Empty
    )
)]
pub async fn send_responses_request(
    http_client: &reqwest::Client,
    endpoint_url: &str,
    bearer_token: &str,
    body: &Value,
) -> Result<Value, AgentError> {
    let started = std::time::Instant::now();
    let response = http_client
        .post(endpoint_url)
        .bearer_auth(bearer_token)
        .header(reqwest::header::ACCEPT, ACCEPT_HEADER_VALUE)
        .json(body)
        .send()
        .await
        .map_err(|e| {
            tracing::Span::current().record("elapsed_ms", started.elapsed().as_millis() as u64);
            let err_str = e.to_string();
            let is_timeout = e.is_timeout() || e.is_connect();
            tracing::error!(
                name = "agent.responses.transport_error",
                error_code = ERR_CODE_RESPONSES_HTTP,
                is_timeout = is_timeout,
                error = %err_str,
                "Failed to send request to Responses API."
            );
            if is_timeout {
                AgentError::Timeout
            } else {
                AgentError::NetworkError(err_str)
            }
        })?;

    let status = response.status();
    let status_code = status.as_u16();
    tracing::Span::current().record("http.status_code", status_code);
    tracing::Span::current().record("elapsed_ms", started.elapsed().as_millis() as u64);
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let retry_after = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let raw_body = response.text().await.map_err(|e| {
        let err_str = e.to_string();
        tracing::error!(
            name = "agent.responses.body_read_error",
            error_code = ERR_CODE_RESPONSES_HTTP,
            status = status_code,
            error = %err_str,
            "Failed to read Responses API response body."
        );
        if e.is_timeout() {
            AgentError::Timeout
        } else {
            AgentError::NetworkError(err_str)
        }
    })?;

    if !status.is_success() {
        let err_body = format_http_error_body(status_code, &raw_body, retry_after.as_deref());
        tracing::error!(
            name = "agent.responses.http_error",
            error_code = ERR_CODE_RESPONSES_HTTP,
            status = status_code,
            retry_after = ?retry_after,
            "Responses API returned non-success HTTP status."
        );
        return Err(AgentError::HttpError {
            status: status_code,
            body: err_body,
        });
    }

    if content_type.contains(CONTENT_TYPE_EVENT_STREAM) || looks_like_sse(&raw_body) {
        parse_responses_sse(&raw_body)
    } else {
        let json_val: Value = serde_json::from_str(&raw_body).map_err(|e| {
            tracing::error!(
                name = "agent.responses.invalid_json",
                error_code = ERR_CODE_RESPONSES_PARSE,
                error = %e,
                "Failed to parse Responses API JSON response."
            );
            AgentError::JsonParseError(e.to_string())
        })?;
        parse_responses_json(&json_val)
    }
}

/// Detect SSE payloads when the server omits or mislabels `Content-Type: text/event-stream`.
fn looks_like_sse(body: &str) -> bool {
    let trimmed = body.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return false;
    }
    trimmed.lines().any(|line| {
        let l = line.strip_suffix('\r').unwrap_or(line);
        l.starts_with("event:") || l.starts_with("data:")
    })
}

/// Format an HTTP error body, attaching `Retry-After` cleanly on HTTP 429 responses.
fn format_http_error_body(status: u16, raw_body: &str, retry_after: Option<&str>) -> String {
    let trimmed = raw_body.trim();
    if status == 429
        && let Some(ra) = retry_after
    {
        if trimmed.is_empty() {
            return format!("Rate limited (Retry-After: {ra})");
        }
        return format!("{trimmed} (Retry-After: {ra})");
    }
    raw_body.to_string()
}

/// Strip any query parameters or credentials from an endpoint URL before logging (`[NFR-009]`).
fn sanitize_endpoint_for_log(endpoint_url: &str) -> String {
    match url::Url::parse(endpoint_url) {
        Ok(mut parsed) => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.set_query(None);
            parsed.set_fragment(None);
            parsed.to_string()
        }
        Err(_) => "<invalid-url>".to_string(),
    }
}

#[cfg(test)]
#[path = "responses_api_tests.rs"]
mod tests;
