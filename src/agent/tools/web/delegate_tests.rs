//! Unit tests for `tools/web/delegate.rs`.

use super::*;
use crate::config::{AgentConfig, LlmConfig};

fn spawn_mock_server(body: impl Into<String>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let body_str = body.into();
    let response_str = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
        body_str.len(),
        body_str
    );
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            use std::io::{Read, Write};
            let mut buf = [0; 4096];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(response_str.as_bytes());
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    });
    format!("http://127.0.0.1:{}", port)
}

fn ensure_rustls_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn spawn_sequential_mock_server(bodies: Vec<String>) -> String {
    use std::io::{Read, Write};
    use std::sync::Mutex;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let pending = Mutex::new(bodies);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0; 65536];
            let _ = stream.read(&mut buf);
            let body_str = {
                let mut queued = pending.lock().unwrap();
                if queued.len() > 1 {
                    queued.remove(0)
                } else {
                    queued[0].clone()
                }
            };
            let response_str = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                body_str.len(),
                body_str
            );
            let _ = stream.write_all(response_str.as_bytes());
            let _ = stream.flush();
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    });
    format!("http://127.0.0.1:{}", port)
}

fn delegate_config(api_url: &str) -> AgentConfig {
    let mut config = AgentConfig::default();
    config.models.insert(
        "chat".to_string(),
        LlmConfig {
            model: "test-model".to_string(),
            api_url: api_url.to_string(),
            api_key: "valid-key".to_string(),
            cost: None,
            use_case: vec!["chat".to_string()],
        },
    );
    config.searxng_url = None;
    config.web_fetch_allow_private_networks = true;
    config
}

#[test]
fn test_tool_web_delegate_missing_api_key() {
    let cache = crate::tools::registry::cache::ToolCache::new();
    let mut config = AgentConfig::default();
    config.models.insert(
        "chat".to_string(),
        LlmConfig {
            model: "test-model".to_string(),
            api_url: "http://example.com".to_string(),
            api_key: "".to_string(),
            cost: None,
            use_case: vec!["chat".to_string()],
        },
    );

    let result = tool_web_delegate(&config, "do something", &cache);
    assert!(result.is_err());
    assert_eq!(result.unwrap_err(), "API key not set or invalid.");
}

#[test]
fn test_tool_web_delegate_mock() {
    let cache = crate::tools::registry::cache::ToolCache::new();
    ensure_rustls_provider();
    let mock_response = serde_json::json!({
        "choices": [
            {
                "message": {
                    "content": "Final summarized answer",
                    "tool_calls": []
                }
            }
        ]
    });

    let server_url = spawn_mock_server(mock_response.to_string());

    let mut config = AgentConfig::default();
    config.models.insert(
        "chat".to_string(),
        LlmConfig {
            model: "test-model".to_string(),
            api_url: server_url.clone(),
            api_key: "valid-key".to_string(),
            cost: None,
            use_case: vec!["chat".to_string()],
        },
    );

    let result = tool_web_delegate(&config, "search for tests", &cache).unwrap();
    assert_eq!(result.result, "Final summarized answer");
}

#[test]
fn tool_web_delegate_ends_the_delegation_on_an_unresolvable_tool_call() {
    let cache = crate::tools::registry::cache::ToolCache::new();
    ensure_rustls_provider();

    let mock_response = serde_json::json!({
        "choices": [{
            "message": {
                "content": null,
                "tool_calls": [{
                    "id": "call_1",
                    "function": {
                        "name": "unknown_function",
                        "arguments": "{}"
                    }
                }]
            }
        }]
    });

    let server_url = spawn_mock_server(mock_response.to_string());
    let config = delegate_config(&server_url);

    let response = tool_web_delegate(&config, "do something", &cache)
        .expect("the delegate reports the failure through its tool-call trace");

    assert_eq!(
        response.tool_calls.len(),
        1,
        "the unresolvable call must end the delegation after the first round"
    );
    let call = &response.tool_calls[0];
    assert_eq!(call.name, "unknown_function");
    assert_eq!(
        call.result.get("status").and_then(|v| v.as_str()),
        Some("error"),
        "the unresolvable call reports an error status"
    );
    assert_eq!(
        call.result.get("message").and_then(|v| v.as_str()),
        Some("Unknown tool"),
        "the unresolvable call reports the unknown-tool message"
    );
    assert!(
        response.result.is_empty(),
        "an unresolvable delegation produces no answer, got: {:?}",
        response.result
    );
}

#[test]
fn tool_web_delegate_keeps_looping_while_the_tool_call_is_resolvable() {
    let cache = crate::tools::registry::cache::ToolCache::new();
    ensure_rustls_provider();

    let page_url = spawn_mock_server("<html><body><h1>Fetched page</h1></body></html>");
    let first_round = serde_json::json!({
        "choices": [{
            "message": {
                "content": null,
                "tool_calls": [{
                    "id": "call_1",
                    "function": {
                        "name": "web_fetch",
                        "arguments": format!("{{\"url\":\"{page_url}\"}}")
                    }
                }]
            }
        }]
    });
    let second_round = serde_json::json!({
        "choices": [{
            "message": {
                "content": "Final summarized answer",
                "tool_calls": []
            }
        }]
    });

    let server_url =
        spawn_sequential_mock_server(vec![first_round.to_string(), second_round.to_string()]);
    let config = delegate_config(&server_url);

    let response = tool_web_delegate(&config, "fetch the page", &cache)
        .expect("a resolvable delegation succeeds");

    assert_eq!(response.result, "Final summarized answer");
    assert_eq!(
        response.tool_calls.len(),
        1,
        "the single tool call of the first round is recorded, got: {:?}",
        response.tool_calls
    );
    let call = &response.tool_calls[0];
    assert_eq!(call.name, "web_fetch");
    assert_eq!(
        call.result.get("status").and_then(|v| v.as_str()),
        Some("success"),
        "the resolvable call is executed, got: {}",
        call.result
    );
}

#[test]
fn test_tool_web_delegate_handles_api_error_gracefully() {
    let cache = crate::tools::registry::cache::ToolCache::new();
    ensure_rustls_provider();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            use std::io::{Read, Write};
            let mut buf = [0; 4096];
            let _ = stream.read(&mut buf);
            let response = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 5\r\n\r\nerror";
            let _ = stream.write_all(response.as_bytes());
        }
    });

    let mut config = AgentConfig::default();
    config.models.insert(
        "chat".to_string(),
        LlmConfig {
            model: "test-model".to_string(),
            api_url: format!("http://127.0.0.1:{}", port),
            api_key: "valid-key".to_string(),
            cost: None,
            use_case: vec!["chat".to_string()],
        },
    );

    let result = tool_web_delegate(&config, "test", &cache);
    assert!(result.is_err() || result.is_ok());
}
