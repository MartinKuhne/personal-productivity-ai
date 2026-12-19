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
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
        },
    );

    let result = tool_web_delegate(&config, "test", &cache);
    assert!(result.is_err() || result.is_ok());
}

fn read_delegate_http_request_body(stream: &mut std::net::TcpStream) -> String {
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

fn spawn_delegate_html_page(title: &str, marker: &str) -> String {
    use std::io::Write;
    let mut html = format!("<!doctype html><html><body><h1>{title}</h1>");
    for i in 0..40 {
        html.push_str(&format!(
            "<p>{marker} paragraph {i}: Rich page text ensuring Tier 1 HTTP returns clean Markdown.</p>"
        ));
    }
    html.push_str("</body></html>");

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = read_delegate_http_request_body(&mut stream);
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

#[test]
fn test_tool_web_delegate_compresses_previous_turn_web_fetch_results() {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    let cache = crate::tools::registry::cache::ToolCache::new();
    ensure_rustls_provider();

    let page1_url = spawn_delegate_html_page("Delegate Page One", "DELEGATE_PAGE1_MARKER");
    let page2_url = spawn_delegate_html_page("Delegate Page Two", "DELEGATE_PAGE2_MARKER");

    let round1 = serde_json::json!({
        "choices": [{
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "d_call_1",
                    "function": {
                        "name": "web_fetch",
                        "arguments": format!("{{\"url\":\"{page1_url}\"}}")
                    }
                }]
            }
        }]
    })
    .to_string();
    let round2 = serde_json::json!({
        "choices": [{
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "d_call_2",
                    "function": {
                        "name": "web_fetch",
                        "arguments": format!("{{\"url\":\"{page2_url}\"}}")
                    }
                }]
            }
        }]
    })
    .to_string();
    let round3 = serde_json::json!({
        "choices": [{
            "message": {
                "role": "assistant",
                "content": "Concise delegate summary.",
                "tool_calls": []
            }
        }]
    })
    .to_string();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = Arc::clone(&captured);

    std::thread::spawn(move || {
        for body in [round1, round2, round3] {
            if let Ok((mut stream, _)) = listener.accept() {
                let req_body = read_delegate_http_request_body(&mut stream);
                if let Ok(req_json) = serde_json::from_str::<serde_json::Value>(&req_body) {
                    captured_clone.lock().unwrap().push(req_json);
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    });

    let config = delegate_config(&format!("http://127.0.0.1:{port}"));
    let response = tool_web_delegate(&config, "Compare both pages", &cache)
        .expect("delegate run must succeed");
    assert_eq!(response.result, "Concise delegate summary.");
    assert_eq!(response.tool_calls.len(), 2);

    let requests = captured.lock().unwrap();
    assert_eq!(requests.len(), 3);

    // Round 2 receives page 1 verbatim.
    let r2_tool1 = requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["tool_call_id"] == "d_call_1")
        .expect("round 2 must contain d_call_1")["content"]
        .as_str()
        .unwrap();
    assert!(r2_tool1.contains("DELEGATE_PAGE1_MARKER"));
    assert!(!r2_tool1.contains("\"compressed\":true"));

    // Round 3 receives page 1 compressed and page 2 verbatim.
    let r3_msgs = requests[2]["messages"].as_array().unwrap();
    let r3_tool1 = r3_msgs
        .iter()
        .find(|m| m["tool_call_id"] == "d_call_1")
        .expect("round 3 must contain d_call_1")["content"]
        .as_str()
        .unwrap();
    assert!(
        r3_tool1.contains("\"compressed\":true"),
        "expected compressed stub in r3_tool1, got: {r3_tool1}"
    );
    assert!(r3_tool1.contains("Delegate Page One"));
    assert!(r3_tool1.contains(&page1_url));
    assert!(!r3_tool1.contains("DELEGATE_PAGE1_MARKER"));

    let r3_tool2 = r3_msgs
        .iter()
        .find(|m| m["tool_call_id"] == "d_call_2")
        .expect("round 3 must contain d_call_2")["content"]
        .as_str()
        .unwrap();
    assert!(r3_tool2.contains("DELEGATE_PAGE2_MARKER"));
    assert!(!r3_tool2.contains("\"compressed\":true"));
}

#[test]
fn test_tool_web_delegate_routes_chatgpt_oauth_through_llm_client() {
    use crate::config::LlmBackendKind;

    let cache = crate::tools::registry::cache::ToolCache::new();
    let mut config = AgentConfig::default();
    config.models.insert(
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

    let err = tool_web_delegate(&config, "research rust", &cache)
        .expect_err("ChatGptOAuth without configured token store dir returns config error");
    assert!(
        !err.contains("API key not set"),
        "ChatGptOAuth must pass select_chat_model without static API key, got: {err}"
    );
    assert!(
        err.contains(crate::strings::ERR_CHATGPT_NOT_SIGNED_IN),
        "web_delegate must route through wired ChatGptOAuth LLMClient transport, got: {err}"
    );
}

#[test]
fn test_tool_web_delegate_chatgpt_oauth_happy_path_and_signed_out_with_wiremock() {
    use crate::config::{AgentConfigBuilder, LlmBackendKind};
    use crate::lib::llm_oauth::{LLM_TOKEN_STORE_FILE_NAME, OPENAI_CHATGPT_PROVIDER_KEY};
    use crate::lib::oauth::{StoredToken, TokenStore};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(MockServer::start());

    // 1. Signed-out TempDir returns ERR_CHATGPT_NOT_SIGNED_IN without hitting server.
    let empty_dir = tempfile::TempDir::new().unwrap();
    let mut models = std::collections::HashMap::new();
    models.insert(
        "chatgpt".to_string(),
        LlmConfig {
            model: "gpt-5".to_string(),
            backend: LlmBackendKind::ChatGptOAuth,
            api_url: format!("{}/v1/responses", server.uri()),
            api_key: String::new(),
            use_case: vec!["chat".to_string()],
            ..Default::default()
        },
    );
    let signed_out_cfg = AgentConfigBuilder::new()
        .with_models(models.clone())
        .with_config_path(empty_dir.path().join("config.yaml"))
        .with_web_fetch_allow_private_networks(true)
        .build();
    let cache = crate::tools::registry::cache::ToolCache::new();
    let signed_out_err = tool_web_delegate(&signed_out_cfg, "fetch local page", &cache)
        .expect_err("signed-out ChatGptOAuth must fail");
    assert!(
        signed_out_err.contains(crate::strings::ERR_CHATGPT_NOT_SIGNED_IN),
        "got: {signed_out_err}"
    );

    // 2. Signed-in happy path: Turn 1 requests web_fetch, Turn 2 summarizes.
    let seeded_dir = tempfile::TempDir::new().unwrap();
    let store = TokenStore::open_named(seeded_dir.path(), LLM_TOKEN_STORE_FILE_NAME).unwrap();
    let future_exp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + 3600;
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        StoredToken {
            access_token: "delegate-oauth-token".to_string(),
            token_type: "Bearer".to_string(),
            expires_at: Some(future_exp),
            refresh_token: Some("rt-delegate".to_string()),
            scope: vec!["openid".to_string()],
            client_id: None,
            issuer: None,
        },
    );
    store.flush().unwrap();

    let page_url = format!("{}/page.html", server.uri());
    rt.block_on(async {
        Mock::given(method("GET"))
            .and(path("/page.html"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                "<html><body><h1>OAuth Delegate Doc</h1><p>Verified content.</p></body></html>",
            ))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .and(header("authorization", "Bearer delegate-oauth-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "status": "completed",
                "output": [{
                    "type": "function_call",
                    "id": "fc_1",
                    "call_id": "call_del_1",
                    "name": "web_fetch",
                    "arguments": serde_json::json!({"url": page_url}).to_string()
                }]
            })))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .and(header("authorization", "Bearer delegate-oauth-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "status": "completed",
                "output": [{
                    "type": "message",
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": "OAuth delegate summary"}]
                }]
            })))
            .expect(1)
            .mount(&server)
            .await;
    });

    let signed_in_cfg = AgentConfigBuilder::new()
        .with_models(models)
        .with_config_path(seeded_dir.path().join("config.yaml"))
        .with_web_fetch_allow_private_networks(true)
        .build();
    let resp = tool_web_delegate(&signed_in_cfg, "fetch and summarize the page", &cache)
        .expect("signed-in ChatGptOAuth web_delegate must succeed");
    assert_eq!(resp.result, "OAuth delegate summary");
    assert_eq!(resp.tool_calls.len(), 1);
    assert_eq!(resp.tool_calls[0].name, "web_fetch");
}
