//! Integration tests for `run_agent` — mock HTTP server simulating LLM responses, verifying tool calls, streaming, and cancellation.

use crate::agent_impl::run_agent;
use crate::config::AgentConfig;
use crate::config::AgentConfigBuilder;
use crate::config::LlmConfig;
use crate::context::AgentContext;
use crate::events::{
    AgentDebugEntry, AgentObserverEvent, AgentStatus, DebugEntryKind, DebugEntryRow,
    RecordingObserver,
};
use std::sync::Arc;

fn make_agent_config(port: u16) -> AgentConfig {
    use std::collections::HashMap;
    let mut models = HashMap::new();
    models.insert(
        "test".to_string(),
        LlmConfig {
            model: "test".to_string(),
            api_url: format!("http://127.0.0.1:{}", port),
            api_key: "valid-key".to_string(),
            cost: None,
            use_case: vec!["chat".to_string()],
            ..Default::default()
        },
    );
    AgentConfigBuilder::new().with_models(models).build()
}

struct DummyBrowser;
impl crate::tools::browser::BrowserAutomationExt for DummyBrowser {
    fn navigate(&self, _url: &str) -> Result<(String, String), String> {
        Ok(("http://localhost".to_string(), "Mock".to_string()))
    }
    fn get_page_state(&self) -> Result<(String, String, String, usize), String> {
        Ok((
            "http://localhost".to_string(),
            "Mock".to_string(),
            "[]".to_string(),
            0,
        ))
    }
    fn click(&self, _selector: &str) -> Result<(), String> {
        Ok(())
    }
    fn fill_input(&self, _selector: &str, _text: &str) -> Result<(), String> {
        Ok(())
    }
    fn select_dropdown(&self, _selector: &str, _value: &str) -> Result<(), String> {
        Ok(())
    }
    fn press_key(&self, _key: &str) -> Result<(), String> {
        Ok(())
    }
    fn evaluate_js(&self, _script: &str) -> Result<serde_json::Value, String> {
        Ok(serde_json::Value::Null)
    }
    fn screenshot(
        &self,
        _filename: &str,
        _full_page: bool,
    ) -> Result<(std::path::PathBuf, Vec<u8>), String> {
        Ok((std::path::PathBuf::from("screenshot.png"), Vec::new()))
    }
    fn save_storage(&self) -> Result<(), String> {
        Ok(())
    }
    fn resolve_screenshot_path(&self, filename: &str) -> Result<std::path::PathBuf, String> {
        Ok(std::path::PathBuf::from(filename))
    }
}

fn make_ctx(config: AgentConfig) -> (AgentContext, Arc<RecordingObserver>) {
    let default_browser: std::sync::Arc<dyn crate::tools::browser::BrowserAutomationExt> =
        std::sync::Arc::new(DummyBrowser);
    let recorded = Arc::new(RecordingObserver::new());
    let session_id = uuid::Uuid::new_v4();
    let ctx = crate::context::AgentContextBuilder::new(config, session_id, "Hello".to_string())
        .with_file_observer(std::sync::Arc::new(
            crate::tools::observer::DefaultFileObserver,
        ))
        .with_observer(recorded.clone())
        .with_system_prompts(Vec::new())
        .with_extension(Arc::new(crate::tools::browser::BrowserExt(default_browser)))
        .build();
    (ctx, recorded)
}

/// Collect observer events until `SessionFinished` is seen or `timeout` elapses.
fn collect_observer_events(
    recorded: &RecordingObserver,
    timeout: std::time::Duration,
) -> Vec<AgentObserverEvent> {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        let events = recorded.events();
        if events
            .iter()
            .any(|ev| matches!(ev, AgentObserverEvent::SessionFinished(..)))
        {
            return events;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    recorded.events()
}

/// Spawn a one-shot HTTP server on a random localhost port and bind
/// the given `body` as the response to the first incoming request.
fn spawn_one_shot_http_server(body: &[u8]) -> u16 {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let body = body.to_vec();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0; 8192];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(&body);
            let _ = stream.flush();
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    });
    port
}

/// Build a minimal HTTP/1.1 response with the given status line and body.
fn http_response(status_line: &str, body: &str) -> Vec<u8> {
    format!(
        "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

#[test]
fn test_run_agent_missing_api_key() {
    use std::collections::HashMap;
    let mut models = HashMap::new();
    models.insert(
        "test".to_string(),
        LlmConfig {
            model: "test".to_string(),
            api_url: "http://localhost".to_string(),
            api_key: "".to_string(),
            cost: None,
            use_case: vec!["chat".to_string()],
            ..Default::default()
        },
    );
    let config = AgentConfigBuilder::new().with_models(models).build();
    let (ctx, recorded) = make_ctx(config);
    run_agent(ctx);
    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(2));
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::Failed(error) if error.contains("API key not set")
        )),
        "expected Failed with API key message; got: {:?}",
        events
    );
}

#[test]
fn slow_run_agent_network_error() {
    use std::collections::HashMap;
    let mut models = HashMap::new();
    models.insert(
        "test".to_string(),
        LlmConfig {
            model: "test".to_string(),
            api_url: "http://127.0.0.1:0".to_string(),
            api_key: "valid-key".to_string(),
            cost: None,
            use_case: vec!["chat".to_string()],
            ..Default::default()
        },
    );
    let config = AgentConfigBuilder::new().with_models(models).build();
    let (ctx, recorded) = make_ctx(config);
    run_agent(ctx);
    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(30));
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::Failed(error) if error.contains("Network error") || error.contains("timed out")
        )),
        "expected Failed with network error; got: {:?}",
        events
    );
}

#[test]
fn test_run_agent_invalid_json_response() {
    let port = spawn_one_shot_http_server(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n{");
    let (ctx, recorded) = make_ctx(make_agent_config(port));
    run_agent(ctx);
    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::Failed(error) if error.contains("Failed to parse")
        )),
        "expected Failed with parse error; got: {:?}",
        events
    );
}

#[test]
fn test_run_agent_http_status_error() {
    let port = spawn_one_shot_http_server(
        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 11\r\n\r\nbad request",
    );
    let (ctx, recorded) = make_ctx(make_agent_config(port));
    run_agent(ctx);
    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::Failed(error) if error.contains("bad request") || error.contains("Failed to parse")
        )),
        "expected Failed with HTTP 400 error; got: {:?}",
        events
    );
}

#[test]
fn test_run_agent_missing_choices() {
    let port = spawn_one_shot_http_server(&http_response("HTTP/1.1 200 OK", "{}"));
    let (ctx, recorded) = make_ctx(make_agent_config(port));
    run_agent(ctx);
    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::Failed(error) if error.contains("Invalid response schema")
        )),
        "expected Failed with schema error; got: {:?}",
        events
    );
}

#[test]
fn test_run_agent_emits_done_status_on_natural_completion() {
    let body = serde_json::json!({
        "id": "chatcmpl-test", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "All done."}, "finish_reason": "stop"}]
    })
    .to_string();
    let port = spawn_one_shot_http_server(&http_response("HTTP/1.1 200 OK", &body));
    let (ctx, recorded) = make_ctx(make_agent_config(port));
    run_agent(ctx);
    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    let saw_finished = events
        .iter()
        .any(|e| matches!(e, AgentObserverEvent::SessionFinished(..)));
    assert!(saw_finished, "must see SessionFinished");
    let saw_done = events
        .iter()
        .any(|e| matches!(e, AgentObserverEvent::Status(AgentStatus::Done)));
    assert!(saw_done, "must see Status(Done); events: {:?}", events);
}

#[test]
fn test_run_agent_skips_done_status_when_cancelled() {
    let body = serde_json::json!({
        "id": "chatcmpl-test", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "All done."}, "finish_reason": "stop"}]
    })
    .to_string();
    let port = spawn_one_shot_http_server(&http_response("HTTP/1.1 200 OK", &body));
    let default_browser: std::sync::Arc<dyn crate::tools::browser::BrowserAutomationExt> =
        std::sync::Arc::new(DummyBrowser);
    let recorded = Arc::new(RecordingObserver::new());
    let ctx = crate::context::AgentContextBuilder::new(
        make_agent_config(port),
        uuid::Uuid::new_v4(),
        "List files".to_string(),
    )
    .with_file_observer(std::sync::Arc::new(
        crate::tools::observer::DefaultFileObserver,
    ))
    .with_observer(recorded.clone())
    .with_system_prompts(Vec::new())
    .with_extension(Arc::new(crate::tools::browser::BrowserExt(default_browser)))
    .with_cancel_flag(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
        true,
    )))
    .build();
    run_agent(ctx);
    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    let saw_finished = events
        .iter()
        .any(|e| matches!(e, AgentObserverEvent::SessionFinished(..)));
    let saw_done = events
        .iter()
        .any(|e| matches!(e, AgentObserverEvent::Status(AgentStatus::Done)));
    assert!(saw_finished, "must see SessionFinished");
    assert!(!saw_done, "must NOT see Status(Done) when cancelled");
}

#[test]
fn test_run_agent_emits_executing_tool_message_immediately() {
    let tool_call_body = serde_json::json!({
        "id": "chatcmpl-tool", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {
                        "name": "read_tags",
                        "arguments": "{}"
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string();
    let final_body = serde_json::json!({
        "id": "chatcmpl-final", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "Done with tools."}, "finish_reason": "stop"}]
    })
    .to_string();

    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for body in [tool_call_body, final_body] {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0; 8192];
                let _ = stream.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    });
    let (ctx, recorded) = make_ctx(make_agent_config(port));
    run_agent(ctx);
    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::ToolCallStarted { name, .. } if name == "read_tags"
        )),
        "must see ToolCallStarted for read_tags; events: {:?}",
        events
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::ToolResult { name, .. } if name == "read_tags"
        )),
        "must see ToolResult for read_tags; events: {:?}",
        events
    );
}

#[test]
fn test_run_agent_datamarks_tool_results_in_conversation_history() {
    use crate::datamark::{EXTERNAL_DATA_END, EXTERNAL_DATA_START};

    let tool_call_body = serde_json::json!({
        "id": "chatcmpl-tool", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {
                        "name": "read_tags",
                        "arguments": "{}"
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string();
    let final_body = serde_json::json!({
        "id": "chatcmpl-final", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "Done with tools."}, "finish_reason": "stop"}]
    })
    .to_string();

    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for body in [tool_call_body, final_body] {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0; 8192];
                let _ = stream.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    });
    let (ctx, recorded) = make_ctx(make_agent_config(port));
    run_agent(ctx);

    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    let history = events
        .iter()
        .find_map(|e| match e {
            AgentObserverEvent::SessionFinished(history) => Some(history.clone()),
            _ => None,
        })
        .expect("agent must emit SessionFinished with history");

    // Find the role:tool entry.
    let tool_entry = history
        .iter()
        .find(|m| m.get("role").and_then(|r| r.as_str()) == Some("tool"))
        .expect("history must contain a role:tool entry");
    let content = tool_entry
        .get("content")
        .and_then(|c| c.as_str())
        .expect("tool entry must have string content");

    assert!(
        content.contains(EXTERNAL_DATA_START),
        "role:tool content must be wrapped in the EXTERNAL_DATA envelope; got: {content}"
    );
    assert!(
        content.contains(EXTERNAL_DATA_END),
        "role:tool content must end with the EXTERNAL_DATA envelope; got: {content}"
    );
    assert!(
        content.contains("provenance=tool:read_tags"),
        "envelope must carry the tool name as provenance; got: {content}"
    );
    assert!(
        content.contains("trust=untrusted"),
        "envelope must carry the trust=untrusted marker; got: {content}"
    );
}

#[test]
fn test_run_agent_system_prompt_starts_with_security_header() {
    let body = serde_json::json!({
        "id": "chatcmpl-test", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "All done."}, "finish_reason": "stop"}]
    })
    .to_string();
    let port = spawn_one_shot_http_server(&http_response("HTTP/1.1 200 OK", &body));
    let (mut ctx, recorded) = make_ctx(make_agent_config(port));
    ctx.system_prompts = vec![format!(
        "{}\nYou are FastMD AI...",
        crate::datamark::SECURITY_HEADER
    )];
    run_agent(ctx);

    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    let history = events
        .iter()
        .find_map(|e| match e {
            AgentObserverEvent::SessionFinished(history) => Some(history.clone()),
            _ => None,
        })
        .expect("agent must emit SessionFinished with history");

    let system = history
        .first()
        .expect("history must start with a system message");
    assert_eq!(
        system.get("role").and_then(|r| r.as_str()),
        Some("system"),
        "first message must be the system prompt"
    );
    let content = system
        .get("content")
        .and_then(|c| c.as_str())
        .expect("system message must have string content");
    assert!(
        content.starts_with(crate::datamark::SECURITY_HEADER),
        "system prompt must start with the security header; got first 200 chars: {:?}",
        &content[..content.len().min(200)]
    );
}

#[test]
fn test_run_agent_system_prompt_without_context_has_no_file_context() {
    let body = serde_json::json!({
        "id": "chatcmpl-test", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "All done."}, "finish_reason": "stop"}]
    })
    .to_string();
    let port = spawn_one_shot_http_server(&http_response("HTTP/1.1 200 OK", &body));

    let (ctx, recorded) = make_ctx(make_agent_config(port));
    run_agent(ctx);

    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    let history = events
        .iter()
        .find_map(|e| match e {
            AgentObserverEvent::SessionFinished(history) => Some(history.clone()),
            _ => None,
        })
        .expect("agent must emit SessionFinished with history");

    let system = history
        .first()
        .expect("history must start with a system message");
    let content = system
        .get("content")
        .and_then(|c| c.as_str())
        .expect("system message must have string content");
    for marker in [
        "viewing the file",
        "directory context",
        "selected the following files",
    ] {
        assert!(
            !content.contains(marker),
            "system prompt must not contain {marker:?} when no context is handed over; got: {content}"
        );
    }
}

#[test]
fn test_run_agent_emits_debug_entries() {
    let body = serde_json::json!({
        "id": "chatcmpl-test", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "All done."}, "finish_reason": "stop"}]
    })
    .to_string();
    let port = spawn_one_shot_http_server(&http_response("HTTP/1.1 200 OK", &body));
    let (ctx, recorded) = make_ctx(make_agent_config(port));
    run_agent(ctx);

    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    let debug_entries: Vec<AgentDebugEntry> = events
        .iter()
        .filter_map(|e| match e {
            AgentObserverEvent::DebugEntry(entry) => Some(entry.clone()),
            _ => None,
        })
        .collect();

    assert!(
        !debug_entries.is_empty(),
        "must emit at least one debug entry"
    );

    // First entry must be the session boundary
    let boundary = &debug_entries[0];
    assert_eq!(boundary.row_type, DebugEntryRow::SessionBoundary);
    assert_eq!(boundary.turn, 0);
    assert!(boundary.summary.contains("Session"));
    assert!(boundary.content.is_none());

    // Find outgoing entry
    let outgoing = debug_entries
        .iter()
        .find(|e| {
            matches!(e.kind, DebugEntryKind::Outgoing) && matches!(e.row_type, DebugEntryRow::Entry)
        })
        .expect("must emit an outgoing debug entry");
    assert_eq!(outgoing.turn, 1);
    assert!(outgoing.summary.contains("Outgoing"));
    assert!(outgoing.summary.contains("Turn 1"));
    let content = outgoing
        .content
        .as_ref()
        .expect("outgoing must have content");
    assert!(content.get("model").is_some());
    assert!(
        content
            .get("new_messages")
            .and_then(|m| m.as_array())
            .is_some()
    );

    // Find incoming entry
    let incoming = debug_entries
        .iter()
        .find(|e| {
            matches!(e.kind, DebugEntryKind::Incoming) && matches!(e.row_type, DebugEntryRow::Entry)
        })
        .expect("must emit an incoming debug entry");
    assert_eq!(incoming.turn, 1);
    let content = incoming
        .content
        .as_ref()
        .expect("incoming must have content");
    assert!(content.get("choices").is_some());
}

#[test]
fn test_run_agent_debug_entries_with_tool_calls() {
    let tool_call_body = serde_json::json!({
        "id": "chatcmpl-tool", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {
                        "name": "read_tags",
                        "arguments": "{}"
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string();
    let final_body = serde_json::json!({
        "id": "chatcmpl-final", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "Done with tools."}, "finish_reason": "stop"}]
    })
    .to_string();

    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for body in [tool_call_body, final_body] {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0; 8192];
                let _ = stream.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    });
    let (ctx, recorded) = make_ctx(make_agent_config(port));
    run_agent(ctx);

    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    let debug_entries: Vec<AgentDebugEntry> = events
        .iter()
        .filter_map(|e| match e {
            AgentObserverEvent::DebugEntry(entry) => Some(entry.clone()),
            _ => None,
        })
        .collect();

    // Must have a session boundary
    assert!(
        debug_entries
            .iter()
            .any(|e| matches!(e.row_type, DebugEntryRow::SessionBoundary)),
        "must emit session boundary"
    );

    // Must have at least one tool results entry
    let tool_results: Vec<_> = debug_entries
        .iter()
        .filter(|e| matches!(e.kind, DebugEntryKind::ToolResults))
        .collect();
    assert!(
        !tool_results.is_empty(),
        "must emit tool results debug entries"
    );
    let tr = tool_results[0];
    assert_eq!(tr.turn, 1);
    assert!(tr.summary.contains("Tool results"));
    assert!(tr.summary.contains("1 tools"));
    let content = tr.content.as_ref().expect("tool results must have content");
    let arr = content
        .as_array()
        .expect("tool results content must be an array");
    assert_eq!(arr.len(), 1);
    assert_eq!(
        arr[0].get("name").and_then(|v| v.as_str()),
        Some("read_tags")
    );

    // Must have outgoing entries for both turns
    let outgoing: Vec<_> = debug_entries
        .iter()
        .filter(|e| {
            matches!(e.kind, DebugEntryKind::Outgoing) && matches!(e.row_type, DebugEntryRow::Entry)
        })
        .collect();
    assert_eq!(outgoing.len(), 2, "must have outgoing for both turns");

    // Turn 2 outgoing should contain only the delta (assistant + tool results from turn 1)
    let turn2_outgoing = outgoing
        .iter()
        .find(|e| e.turn == 2)
        .expect("must have turn 2 outgoing");
    let delta = turn2_outgoing
        .content
        .as_ref()
        .and_then(|c| c.get("new_messages"))
        .and_then(|m| m.as_array())
        .expect("turn 2 outgoing must have new_messages array");
    assert!(!delta.is_empty(), "turn 2 outgoing delta must not be empty");
}

#[test]
fn test_debug_outgoing_turn1_includes_full_initial_messages() {
    let body = serde_json::json!({
        "id": "chatcmpl-test", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "All done."}, "finish_reason": "stop"}]
    })
    .to_string();
    let port = spawn_one_shot_http_server(&http_response("HTTP/1.1 200 OK", &body));
    let (mut ctx, recorded) = make_ctx(make_agent_config(port));
    ctx.system_prompts = vec![format!(
        "{}\nYou are FastMD AI...",
        crate::datamark::SECURITY_HEADER
    )];
    run_agent(ctx);

    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    let outgoing: Vec<AgentDebugEntry> = events
        .iter()
        .filter_map(|e| match e {
            AgentObserverEvent::DebugEntry(entry) => {
                if matches!(entry.kind, DebugEntryKind::Outgoing)
                    && matches!(entry.row_type, DebugEntryRow::Entry)
                {
                    Some(entry.clone())
                } else {
                    None
                }
            }
            _ => None,
        })
        .collect();

    let turn1 = outgoing
        .iter()
        .find(|e| e.turn == 1)
        .expect("must have turn 1 outgoing");
    let new_messages = turn1
        .content
        .as_ref()
        .and_then(|c| c.get("new_messages"))
        .and_then(|m| m.as_array())
        .expect("turn 1 outgoing must have new_messages");
    assert!(!new_messages.is_empty());

    // The first message should be the system prompt
    let first = &new_messages[0];
    assert_eq!(
        first.get("role").and_then(|r| r.as_str()),
        Some("system"),
        "first message in turn 1 delta must be the system prompt"
    );
}

#[test]
fn test_observer_receives_lifecycle_events() {
    let body = serde_json::json!({
        "id": "chatcmpl-1", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "Hi"}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
    })
    .to_string();
    let port = spawn_one_shot_http_server(&http_response("HTTP/1.1 200 OK", &body));
    let (ctx, recorded) = make_ctx(make_agent_config(port));
    run_agent(ctx);

    let observer_events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));

    assert!(
        observer_events
            .iter()
            .any(|e| matches!(e, AgentObserverEvent::SessionStarted)),
        "Observer must receive SessionStarted"
    );
    assert!(
        observer_events
            .iter()
            .any(|e| matches!(e, AgentObserverEvent::SessionFinished(..))),
        "Observer must receive SessionFinished"
    );
}

/// Strict chat templates (llama.cpp / Ollama / vLLM) reject more than one
/// `system` message: multiple pre-built blocks must be joined into a
/// single `system` message at index 0.
#[test]
fn test_run_agent_joins_system_blocks_into_single_message() {
    let body = serde_json::json!({
        "id": "chatcmpl-test", "object": "chat.completion", "created": 0, "model": "test",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "All done."}, "finish_reason": "stop"}]
    })
    .to_string();
    let port = spawn_one_shot_http_server(&http_response("HTTP/1.1 200 OK", &body));
    let (mut ctx, recorded) = make_ctx(make_agent_config(port));
    ctx.system_prompts = vec!["static block".to_string(), "dynamic block".to_string()];
    run_agent(ctx);

    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    let history = events
        .iter()
        .find_map(|e| match e {
            AgentObserverEvent::SessionFinished(history) => Some(history.clone()),
            _ => None,
        })
        .expect("agent must emit SessionFinished with history");

    let systems: Vec<_> = history
        .iter()
        .filter(|m| m.get("role").and_then(|r| r.as_str()) == Some("system"))
        .collect();
    assert_eq!(
        systems.len(),
        1,
        "history must contain exactly one system message"
    );
    assert_eq!(
        history[0].get("role").and_then(|r| r.as_str()),
        Some("system"),
        "system message must be at index 0"
    );
    assert_eq!(
        history[0].get("content").and_then(|c| c.as_str()),
        Some("static block\n\ndynamic block"),
        "blocks must be joined with a blank line"
    );
    assert_eq!(
        history[1].get("role").and_then(|r| r.as_str()),
        Some("user"),
        "user prompt must follow the system message"
    );
}

fn read_http_request_body(stream: &mut std::net::TcpStream) -> String {
    use std::io::Read;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut header_end = None;
    let mut content_length = 0usize;

    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none()
                    && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let end = pos + 4;
                    header_end = Some(end);
                    let headers = String::from_utf8_lossy(&buf[..end]);
                    for line in headers.lines() {
                        if let Some((name, val)) = line.split_once(':')
                            && name.trim().eq_ignore_ascii_case("content-length")
                            && let Ok(len) = val.trim().parse::<usize>()
                        {
                            content_length = len;
                        }
                    }
                }
                if let Some(end) = header_end
                    && buf.len() >= end + content_length
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    match header_end {
        Some(end) => {
            let body_end = (end + content_length).min(buf.len());
            String::from_utf8_lossy(&buf[end..body_end]).into_owned()
        }
        None => String::new(),
    }
}

fn spawn_capturing_llm_server(
    responses: Vec<String>,
) -> (u16, Arc<std::sync::Mutex<Vec<serde_json::Value>>>) {
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Mutex;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = Arc::clone(&captured);

    std::thread::spawn(move || {
        for body in responses {
            if let Ok((mut stream, _)) = listener.accept() {
                let req_body = read_http_request_body(&mut stream);
                if let Ok(json_req) = serde_json::from_str::<serde_json::Value>(&req_body) {
                    captured_clone.lock().unwrap().push(json_req);
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    });

    (port, captured)
}

fn spawn_html_page_server(title: &str, marker: &str) -> String {
    use std::io::Write;
    use std::net::TcpListener;

    let mut html = format!("<!doctype html><html><body><h1>{title}</h1>");
    for i in 0..40 {
        html.push_str(&format!(
            "<p>{marker} section {i}: Detailed explanatory paragraph ensuring rich readable text content above the JS shell threshold.</p>"
        ));
    }
    html.push_str("</body></html>");

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = read_http_request_body(&mut stream);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                html.len(),
                html
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    format!("http://127.0.0.1:{port}/page")
}

fn make_private_web_agent_config(port: u16) -> AgentConfig {
    use std::collections::HashMap;
    let mut models = HashMap::new();
    models.insert(
        "test".to_string(),
        LlmConfig {
            model: "test".to_string(),
            api_url: format!("http://127.0.0.1:{}", port),
            api_key: "valid-key".to_string(),
            cost: None,
            use_case: vec!["chat".to_string()],
            ..Default::default()
        },
    );
    AgentConfigBuilder::new()
        .with_models(models)
        .with_web_fetch_allow_private_networks(true)
        .build()
}

fn tool_call_response(call_id: &str, tool_name: &str, args: serde_json::Value) -> String {
    serde_json::json!({
        "id": format!("chatcmpl-{call_id}"),
        "object": "chat.completion",
        "created": 0,
        "model": "test",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": call_id,
                    "type": "function",
                    "function": {
                        "name": tool_name,
                        "arguments": args.to_string()
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string()
}

fn final_text_response(text: &str) -> String {
    serde_json::json!({
        "id": "chatcmpl-final",
        "object": "chat.completion",
        "created": 0,
        "model": "test",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": text
            },
            "finish_reason": "stop"
        }]
    })
    .to_string()
}

#[test]
fn test_run_agent_compresses_previous_turn_web_fetch_results() {
    let page1_url = spawn_html_page_server("Alpha Documentation", "ALPHA_BODY_MARKER");
    let page2_url = spawn_html_page_server("Beta Documentation", "BETA_BODY_MARKER");

    let (port, captured) = spawn_capturing_llm_server(vec![
        tool_call_response("call_1", "web_fetch", serde_json::json!({"url": page1_url})),
        tool_call_response("call_2", "web_fetch", serde_json::json!({"url": page2_url})),
        final_text_response("Synthesized answer from Alpha and Beta."),
    ]);

    let (ctx, recorded) = make_ctx(make_private_web_agent_config(port));
    run_agent(ctx);

    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(10));
    let history = events
        .iter()
        .find_map(|e| match e {
            AgentObserverEvent::SessionFinished(h) => Some(h.clone()),
            _ => None,
        })
        .expect("agent must emit SessionFinished");

    let requests = captured.lock().unwrap();
    assert_eq!(requests.len(), 3, "expected 3 LLM turns");

    // Turn 2 sends page 1 verbatim (active turn at that moment).
    let turn2_tool1 = requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["tool_call_id"] == "call_1")
        .expect("turn 2 must include call_1 result")["content"]
        .as_str()
        .unwrap();
    assert!(turn2_tool1.contains("ALPHA_BODY_MARKER"));
    assert!(!turn2_tool1.contains("\"compressed\":true"));

    // Turn 3 sends page 1 compressed (previous turn) and page 2 verbatim (active turn).
    let turn3_msgs = requests[2]["messages"].as_array().unwrap();
    let turn3_tool1 = turn3_msgs
        .iter()
        .find(|m| m["tool_call_id"] == "call_1")
        .expect("turn 3 must include call_1")["content"]
        .as_str()
        .unwrap();
    assert!(turn3_tool1.contains("\"compressed\":true"));
    assert!(turn3_tool1.contains(&page1_url));
    assert!(turn3_tool1.contains("Alpha Documentation"));
    assert!(turn3_tool1.contains(crate::datamark::EXTERNAL_DATA_START));
    assert!(turn3_tool1.contains(crate::datamark::EXTERNAL_DATA_END));
    assert!(!turn3_tool1.contains("ALPHA_BODY_MARKER"));

    let turn3_tool2 = turn3_msgs
        .iter()
        .find(|m| m["tool_call_id"] == "call_2")
        .expect("turn 3 must include call_2")["content"]
        .as_str()
        .unwrap();
    assert!(turn3_tool2.contains("BETA_BODY_MARKER"));
    assert!(!turn3_tool2.contains("\"compressed\":true"));

    // Canonical history returned in SessionFinished remains lossless.
    let canonical_tool1 = history
        .iter()
        .find(|m| m["tool_call_id"] == "call_1")
        .expect("canonical history must include call_1")["content"]
        .as_str()
        .unwrap();
    assert!(canonical_tool1.contains("ALPHA_BODY_MARKER"));
    assert!(!canonical_tool1.contains("\"compressed\":true"));

    // Turn 3 outgoing debug entry records context_compression metrics.
    let turn3_outgoing = events
        .iter()
        .find_map(|e| match e {
            AgentObserverEvent::DebugEntry(entry)
                if entry.turn == 3 && matches!(entry.kind, DebugEntryKind::Outgoing) =>
            {
                Some(entry.clone())
            }
            _ => None,
        })
        .expect("turn 3 outgoing debug entry must exist");
    assert!(turn3_outgoing.summary.contains("compressed 1 tool result"));
    assert_eq!(
        turn3_outgoing.content.unwrap()["context_compression"]["compressed_messages"],
        1
    );
}

#[test]
fn test_run_agent_compresses_web_fetch_across_continuation_prompt() {
    let page1_url = spawn_html_page_server("Prompt One Page", "CONTINUATION_MARKER");

    let (port, captured) = spawn_capturing_llm_server(vec![
        tool_call_response(
            "call_p1",
            "web_fetch",
            serde_json::json!({"url": page1_url}),
        ),
        final_text_response("First prompt answer."),
        final_text_response("Second prompt answer."),
    ]);

    let config = make_private_web_agent_config(port);
    let (ctx1, _) = make_ctx(config.clone());
    let (history1, final_turn1) = run_agent(ctx1);
    assert!(!history1.is_empty());

    let (mut ctx2, _) = make_ctx(config);
    ctx2.prompt = "Follow-up question".to_string();
    ctx2.history = Some(history1);
    ctx2.start_turn = final_turn1;
    run_agent(ctx2);

    let requests = captured.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let prompt2_tool = requests[2]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["tool_call_id"] == "call_p1")
        .expect("continuation must carry prior web_fetch")["content"]
        .as_str()
        .unwrap();
    assert!(prompt2_tool.contains("\"compressed\":true"));
    assert!(prompt2_tool.contains("Prompt One Page"));
    assert!(!prompt2_tool.contains("CONTINUATION_MARKER"));
}

#[test]
fn test_run_agent_compression_disabled_keeps_previous_web_fetch_verbatim() {
    let page1_url = spawn_html_page_server("Uncompressed Page", "NO_COMPRESS_MARKER");
    let page2_url = spawn_html_page_server("Second Page", "SECOND_PAGE_MARKER");

    let (port, captured) = spawn_capturing_llm_server(vec![
        tool_call_response("call_1", "web_fetch", serde_json::json!({"url": page1_url})),
        tool_call_response("call_2", "web_fetch", serde_json::json!({"url": page2_url})),
        final_text_response("Done."),
    ]);

    let (mut ctx, _) = make_ctx(make_private_web_agent_config(port));
    ctx.compression_policy = crate::context_compression::CompressionPolicy {
        enabled: false,
        ..Default::default()
    };
    run_agent(ctx);

    let requests = captured.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let turn3_tool1 = requests[2]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["tool_call_id"] == "call_1")
        .expect("turn 3 must include call_1")["content"]
        .as_str()
        .unwrap();
    assert!(turn3_tool1.contains("NO_COMPRESS_MARKER"));
    assert!(!turn3_tool1.contains("\"compressed\":true"));
}

#[test]
fn test_run_agent_chatgpt_oauth_passes_api_key_check_without_api_key() {
    use crate::config::LlmBackendKind;
    use std::collections::HashMap;

    let mut models = HashMap::new();
    models.insert(
        "chatgpt".to_string(),
        LlmConfig {
            model: "gpt-5".to_string(),
            backend: LlmBackendKind::ChatGptOAuth,
            api_url: String::new(),
            api_key: String::new(),
            use_case: vec!["chat".to_string()],
            ..Default::default()
        },
    );
    let config = AgentConfigBuilder::new().with_models(models).build();
    let (ctx, recorded) = make_ctx(config);
    run_agent(ctx);

    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(2));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentObserverEvent::SessionStarted)),
        "ChatGptOAuth without api_key must pass resolve_ll_client and start session; events: {:?}",
        events
    );
    assert!(
        !events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::Failed(err) if err.contains("API key not set")
        )),
        "ChatGptOAuth must not fail with missing API key error; events: {:?}",
        events
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::Failed(err) if err.contains(crate::strings::ERR_CHATGPT_NOT_SIGNED_IN)
        )),
        "ChatGptOAuth without configured token store dir must fail with not-signed-in config error; events: {:?}",
        events
    );
}

#[test]
fn test_run_agent_chatgpt_oauth_end_to_end_multi_turn_tool_call_and_sse() {
    use crate::config::LlmBackendKind;
    use crate::lib::llm_oauth::{LLM_TOKEN_STORE_FILE_NAME, OPENAI_CHATGPT_PROVIDER_KEY};
    use crate::lib::oauth::{StoredToken, TokenStore};
    use std::collections::HashMap;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    let dir = tempfile::TempDir::new().unwrap();
    let store = TokenStore::open_named(dir.path(), LLM_TOKEN_STORE_FILE_NAME).unwrap();
    let future_exp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + 3600;
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        StoredToken {
            access_token: "e2e-oauth-access-token".to_string(),
            token_type: "Bearer".to_string(),
            expires_at: Some(future_exp),
            refresh_token: Some("e2e-refresh-token".to_string()),
            scope: vec!["openid".to_string(), "offline_access".to_string()],
            client_id: None,
            issuer: None,
        },
    );
    store.flush().unwrap();

    // Drive wiremock on a dedicated runtime outside LLMClient's OnceLock runtime.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(async {
        let server = MockServer::start().await;

        // Turn 1: Responses API returns a function_call item for `read_tags`.
        Mock::given(method("POST"))
            .and(path("/responses"))
            .and(header("authorization", "Bearer e2e-oauth-access-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": "resp_turn_1",
                "status": "completed",
                "output": [{
                    "type": "function_call",
                    "id": "fc_1",
                    "call_id": "call_oauth_1",
                    "name": "read_tags",
                    "arguments": "{}"
                }],
                "usage": {
                    "input_tokens": 50,
                    "output_tokens": 12,
                    "total_tokens": 62
                }
            })))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;

        // Turn 2: Responses API returns SSE stream with reasoning + assistant text + usage.
        let turn2_sse = concat!(
            "event: response.reasoning_summary_text.delta\n",
            "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"Inspected workspace tags.\"}\n\n",
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Tags checked via \"}\n\n",
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ChatGPT OAuth!\"}\n\n",
            "event: response.completed\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_turn_2\",\"status\":\"completed\",\"output\":[],\"usage\":{\"input_tokens\":120,\"output_tokens\":30,\"total_tokens\":150,\"input_tokens_details\":{\"cached_tokens\":40},\"output_tokens_details\":{\"reasoning_tokens\":12}}}}\n\n",
            "data: [DONE]\n\n"
        );
        Mock::given(method("POST"))
            .and(path("/responses"))
            .and(header("authorization", "Bearer e2e-oauth-access-token"))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(turn2_sse, "text/event-stream"),
            )
            .expect(1)
            .mount(&server)
            .await;

        server
    });

    let mut models = HashMap::new();
    models.insert(
        "chatgpt".to_string(),
        LlmConfig {
            model: "gpt-5".to_string(),
            backend: LlmBackendKind::ChatGptOAuth,
            api_url: format!("{}/responses", server.uri()),
            api_key: String::new(),
            use_case: vec!["chat".to_string()],
            ..Default::default()
        },
    );
    let config = AgentConfigBuilder::new()
        .with_config_path(dir.path().join("config.yaml"))
        .with_models(models)
        .build();
    let (mut ctx, recorded) = make_ctx(config);
    ctx.system_prompts = vec!["You are FastMD test assistant.".to_string()];

    let (history, final_turn) = run_agent(ctx);
    assert_eq!(
        final_turn, 2,
        "must complete in 2 turns (tool call + final)"
    );
    assert!(!history.is_empty());

    let events = collect_observer_events(&recorded, std::time::Duration::from_secs(5));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentObserverEvent::SessionStarted)),
        "expected SessionStarted; events: {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::ToolCallStarted { id, name, .. }
                if id == "call_oauth_1" && name == "read_tags"
        )),
        "expected ToolCallStarted for read_tags; events: {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::ToolResult { id, name, .. }
                if id == "call_oauth_1" && name == "read_tags"
        )),
        "expected ToolResult for read_tags; events: {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::Thinking(text) if text.contains("Inspected workspace tags.")
        )),
        "expected Thinking reasoning from SSE; events: {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::ContentDelta(text)
                if text.contains("Tags checked via ChatGPT OAuth!")
        )),
        "expected ContentDelta from SSE; events: {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentObserverEvent::TokenUsage(u)
                if u.prompt_tokens == 120
                    && u.completion_tokens == 30
                    && u.total_tokens == 150
                    && u.cached_tokens == Some(40)
                    && u.reasoning_tokens == Some(12)
        )),
        "expected Turn 2 TokenUsage from Responses SSE; events: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentObserverEvent::Status(AgentStatus::Done))),
        "expected Status(Done); events: {events:?}"
    );

    // Inspect both Responses API wire requests received by wiremock.
    let requests = rt.block_on(server.received_requests()).unwrap();
    assert_eq!(requests.len(), 2, "expected exactly 2 Responses API turns");

    let req1: serde_json::Value = requests[0].body_json().unwrap();
    assert_eq!(req1["model"], "gpt-5");
    assert_eq!(req1["stream"], false);
    assert_eq!(req1["instructions"], "You are FastMD test assistant.");
    assert!(
        req1["tools"].as_array().is_some_and(|a| !a.is_empty()),
        "turn 1 must send flattened tools: {req1}"
    );

    let req2: serde_json::Value = requests[1].body_json().unwrap();
    let turn2_input = req2["input"]
        .as_array()
        .expect("turn 2 must carry input array");
    assert!(
        turn2_input.iter().any(|item| {
            item.get("type").and_then(|v| v.as_str()) == Some("function_call")
                && item.get("call_id").and_then(|v| v.as_str()) == Some("call_oauth_1")
                && item.get("name").and_then(|v| v.as_str()) == Some("read_tags")
        }),
        "turn 2 input must carry prior function_call item: {req2}"
    );
    assert!(
        turn2_input.iter().any(|item| {
            item.get("type").and_then(|v| v.as_str()) == Some("function_call_output")
                && item.get("call_id").and_then(|v| v.as_str()) == Some("call_oauth_1")
                && item
                    .get("output")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.contains(crate::datamark::EXTERNAL_DATA_START))
        }),
        "turn 2 input must carry datamarked function_call_output item: {req2}"
    );
}
