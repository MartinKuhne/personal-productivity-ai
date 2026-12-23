//! Tests for prompt-context logging and `web_delegate` trace stripping (`agent::agent_impl`).

use super::*;
use std::io::Write;
use std::sync::{Arc, Mutex};

/// `MakeWriter` that appends formatted tracing output into a
/// shared byte buffer so tests can assert on it.
#[derive(Clone)]
struct BufferWriter(Arc<Mutex<Vec<u8>>>);

impl Write for BufferWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'writer> tracing_subscriber::fmt::MakeWriter<'writer> for BufferWriter {
    type Writer = BufferWriter;

    fn make_writer(&'writer self) -> Self::Writer {
        self.clone()
    }
}

/// Run `body` under a `fmt` subscriber whose output is captured
/// into a `String`. Returns everything logged at `INFO` or above
/// during the call.
fn capture_log(body: impl FnOnce()) -> String {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .with_writer(BufferWriter(buf.clone()))
        .with_ansi(false)
        .with_max_level(tracing::level_filters::LevelFilter::INFO)
        .finish();
    tracing::subscriber::with_default(subscriber, body);
    String::from_utf8(buf.lock().unwrap().clone()).unwrap_or_default()
}

/// AGENT-026: starting a new prompt must log the file and
/// directory context handed to the LLM, so operators can see what
/// context each prompt carried.
#[test]
fn test_log_prompt_context_emits_file_and_directory_context() {
    let mut files = HashSet::new();
    files.insert(PathBuf::from("notes.md"));
    let out = capture_log(|| {
        log_prompt_context(
            &Some(PathBuf::from("doc.md")),
            &Some(PathBuf::from("lib")),
            &files,
        );
    });
    assert!(out.contains("agent.prompt.started"), "log: {out}");
    assert!(out.contains("doc.md"), "active file must be logged: {out}");
    assert!(
        out.contains("lib"),
        "active directory must be logged: {out}"
    );
    assert!(
        out.contains("notes.md"),
        "selected files must be logged: {out}"
    );
}

/// AGENT-026: with no file or directory context, the log must
/// still fire and record that the context was empty.
#[test]
fn test_log_prompt_context_emits_empty_context() {
    let out = capture_log(|| {
        log_prompt_context(&None, &None, &HashSet::new());
    });
    assert!(out.contains("agent.prompt.started"), "log: {out}");
    assert!(
        out.contains("active_file=None") && out.contains("active_dir=None"),
        "empty context must be logged as None: {out}"
    );
}

/// `strip_web_delegate_trace` must remove the legacy `tool_call_trace`
/// field from a `web_delegate` tool result so it is never sent to the
/// LLM, while preserving `status` and `result`.
#[test]
fn test_strip_web_delegate_trace_removes_trace_field() {
    let result = serde_json::json!({
        "status": "success",
        "data": {
            "result": "Fetched content",
            "tool_call_trace": "**Executing tool `web_fetch`**\n"
        }
    })
    .to_string();
    let stripped = strip_web_delegate_trace("web_delegate", &result);
    let parsed: serde_json::Value =
        serde_json::from_str(&stripped).expect("stripped result is valid JSON");
    assert!(
        parsed
            .get("data")
            .and_then(|d| d.get("tool_call_trace"))
            .is_none(),
        "tool_call_trace must be removed from LLM-bound payload"
    );
    assert_eq!(
        parsed
            .get("data")
            .and_then(|d| d.get("result"))
            .and_then(|r| r.as_str()),
        Some("Fetched content")
    );
    assert_eq!(
        parsed.get("status").and_then(|s| s.as_str()),
        Some("success")
    );
}

/// Non-`web_delegate` tools must pass through unchanged — the strip
/// is scoped to the one tool that carries a `tool_call_trace` field.
#[test]
fn test_strip_web_delegate_trace_leaves_other_tools_unchanged() {
    let result = r#"{"status":"success","data":{"bytes":42}}"#.to_string();
    let stripped = strip_web_delegate_trace("read_file", &result);
    assert_eq!(stripped, result);
}

/// Malformed JSON must round-trip unchanged rather than panic — the
/// LLM still receives the original tool result on a parse failure.
#[test]
fn test_strip_web_delegate_trace_passthrough_on_parse_error() {
    let result = "not json at all".to_string();
    let stripped = strip_web_delegate_trace("web_delegate", &result);
    assert_eq!(stripped, result);
}

/// `web_delegate` result with no `tool_call_trace` field must round-trip
/// unchanged (e.g. when the delegate produced no sub-agent tool calls).
#[test]
fn test_strip_web_delegate_trace_no_trace_field_unchanged() {
    let result = serde_json::json!({
        "status": "success",
        "data": {"result": "answer"}
    })
    .to_string();
    let stripped = strip_web_delegate_trace("web_delegate", &result);
    let parsed: serde_json::Value = serde_json::from_str(&stripped).unwrap();
    assert_eq!(
        parsed
            .get("data")
            .and_then(|d| d.get("result"))
            .and_then(|r| r.as_str()),
        Some("answer")
    );
}

/// Regression test: `strip_web_delegate_trace` must remove `tool_calls`
/// from a real serialized `ToolResponse::Success { data: WebDelegateResponse }`
/// payload so raw sub-agent tool results do not bloat the parent prompt.
#[test]
fn test_strip_web_delegate_trace_removes_tool_calls_from_dto_response() {
    use crate::events::DelegateToolCall;
    use crate::tools::dtos::{ToolResponse, WebDelegateResponse};

    let dto = ToolResponse::Success {
        data: WebDelegateResponse {
            result: "Concise summary".to_string(),
            tool_calls: vec![DelegateToolCall {
                name: "web_fetch".to_string(),
                args: serde_json::json!({"url": "https://example.com"}),
                result: serde_json::json!({
                    "status": "success",
                    "data": {"content": "HUGE_UNCOMPRESSED_PAGE_BODY"}
                }),
            }],
        },
    };
    let raw = serde_json::to_string(&dto).expect("serialize WebDelegateResponse");
    let stripped = strip_web_delegate_trace("web_delegate", &raw);
    let parsed: serde_json::Value =
        serde_json::from_str(&stripped).expect("stripped result is valid JSON");

    assert!(
        parsed
            .get("data")
            .and_then(|d| d.get("tool_calls"))
            .is_none(),
        "tool_calls must be removed from LLM-bound payload: {stripped}"
    );
    assert!(
        !stripped.contains("HUGE_UNCOMPRESSED_PAGE_BODY"),
        "raw delegate tool output must not remain in LLM-bound payload: {stripped}"
    );
    assert_eq!(
        parsed
            .get("data")
            .and_then(|d| d.get("result"))
            .and_then(|r| r.as_str()),
        Some("Concise summary")
    );
    assert_eq!(
        parsed.get("status").and_then(|s| s.as_str()),
        Some("success")
    );
}

/// Regression test: when `web_delegate` hits `max_loops` with an empty
/// `result` string, `tool_calls` must still be stripped rather than leaking
/// all sub-agent fetches into the parent conversation.
#[test]
fn test_strip_web_delegate_trace_removes_tool_calls_when_result_is_empty() {
    use crate::events::DelegateToolCall;
    use crate::tools::dtos::{ToolResponse, WebDelegateResponse};

    let dto = ToolResponse::Success {
        data: WebDelegateResponse {
            result: String::new(),
            tool_calls: vec![DelegateToolCall {
                name: "web_fetch".to_string(),
                args: serde_json::json!({"url": "https://example.com"}),
                result: serde_json::json!({"status": "success", "data": {"content": "PAGE_DATA"}}),
            }],
        },
    };
    let raw = serde_json::to_string(&dto).expect("serialize empty WebDelegateResponse");
    let stripped = strip_web_delegate_trace("web_delegate", &raw);
    let parsed: serde_json::Value =
        serde_json::from_str(&stripped).expect("stripped result is valid JSON");

    assert!(
        parsed
            .get("data")
            .and_then(|d| d.get("tool_calls"))
            .is_none(),
        "tool_calls must be removed even when result is empty: {stripped}"
    );
    assert_eq!(
        parsed
            .get("data")
            .and_then(|d| d.get("result"))
            .and_then(|r| r.as_str()),
        Some("")
    );
}

/// Error envelopes returned by `web_delegate` must pass through intact.
#[test]
fn test_strip_web_delegate_trace_preserves_error_envelope() {
    use crate::tools::dtos::{ToolResponse, WebDelegateResponse};

    let dto = ToolResponse::<WebDelegateResponse>::Error {
        message: "delegate failed".to_string(),
    };
    let raw = serde_json::to_string(&dto).expect("serialize WebDelegateResponse error");
    let stripped = strip_web_delegate_trace("web_delegate", &raw);
    let parsed: serde_json::Value =
        serde_json::from_str(&stripped).expect("stripped error result is valid JSON");

    assert_eq!(parsed.get("status").and_then(|s| s.as_str()), Some("error"));
    assert_eq!(
        parsed.get("message").and_then(|m| m.as_str()),
        Some("delegate failed")
    );
}

/// Narrow integration test: `process_tool_results` must forward the full
/// `tool_calls` trace to the UI observer while stripping `tool_calls` from
/// the datamarked `role: "tool"` message appended to LLM `messages`.
#[test]
fn test_process_tool_results_strips_tool_calls_for_llm_but_preserves_for_observer() {
    use crate::events::{AgentObserverEvent, DelegateToolCall, RecordingObserver};
    use crate::tools::dtos::{ToolResponse, WebDelegateResponse};

    let dto = ToolResponse::Success {
        data: WebDelegateResponse {
            result: "Concise summary".to_string(),
            tool_calls: vec![DelegateToolCall {
                name: "web_fetch".to_string(),
                args: serde_json::json!({"url": "https://example.com"}),
                result: serde_json::json!({
                    "status": "success",
                    "data": {"content": "RAW_DELEGATE_PAGE_BODY"}
                }),
            }],
        },
    };
    let record = ToolCallRecord {
        call_id: "call_1".to_string(),
        name: "web_delegate".to_string(),
        arguments: r#"{"instruction":"find stores"}"#.to_string(),
        result: serde_json::to_string(&dto).expect("serialize ToolResponse"),
    };
    let tool_calls = vec![serde_json::json!({
        "id": "call_1",
        "function": {
            "name": "web_delegate",
            "arguments": "{}"
        }
    })];
    let mut messages = Vec::new();
    let observer = RecordingObserver::new();

    process_tool_results(&[record], &tool_calls, &mut messages, &observer);

    let events = observer.events();
    assert_eq!(events.len(), 1);
    match &events[0] {
        AgentObserverEvent::ToolResult { id, name, result } => {
            assert_eq!(id, "call_1");
            assert_eq!(name, "web_delegate");
            let observer_calls = result
                .get("data")
                .and_then(|d| d.get("tool_calls"))
                .and_then(|tc| tc.as_array())
                .expect("observer must receive structured tool_calls trace");
            assert_eq!(observer_calls.len(), 1);
        }
        other => panic!("expected ToolResult event, got {other:?}"),
    }

    assert_eq!(messages.len(), 1);
    assert_eq!(
        messages[0].get("role").and_then(|r| r.as_str()),
        Some("tool")
    );
    assert_eq!(
        messages[0].get("tool_call_id").and_then(|id| id.as_str()),
        Some("call_1")
    );
    let content = messages[0]
        .get("content")
        .and_then(|c| c.as_str())
        .expect("tool message content must be a string");
    assert!(content.starts_with(datamark::EXTERNAL_DATA_START));
    assert!(content.ends_with(datamark::EXTERNAL_DATA_END));
    assert!(content.contains("Concise summary"));
    assert!(
        !content.contains("tool_calls"),
        "LLM tool message must not contain tool_calls: {content}"
    );
    assert!(
        !content.contains("RAW_DELEGATE_PAGE_BODY"),
        "LLM tool message must not contain raw delegate page body: {content}"
    );
}
