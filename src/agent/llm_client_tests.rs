//! Tests for token-usage parsing, model selection, error mapping, system-message merging and retry backoff (`agent::llm_client`).

use super::*;
use crate::config::AgentConfigBuilder;

#[test]
fn test_parse_usage_openai() {
    let usage = serde_json::json!({
        "prompt_tokens": 123,
        "completion_tokens": 45,
        "total_tokens": 168,
        "prompt_tokens_details": { "cached_tokens": 10 },
        "completion_tokens_details": { "reasoning_tokens": 7 }
    });
    let info = parse_usage_block(&usage).unwrap();
    assert_eq!(info.prompt_tokens, 123);
    assert_eq!(info.completion_tokens, 45);
    assert_eq!(info.total_tokens, 168);
    assert_eq!(info.cached_tokens, Some(10));
    assert_eq!(info.reasoning_tokens, Some(7));
}

#[test]
fn test_parse_usage_anthropic() {
    let usage = serde_json::json!({ "input_tokens": 200, "output_tokens": 50 });
    let info = parse_usage_block(&usage).unwrap();
    assert_eq!(info.prompt_tokens, 200);
    assert_eq!(info.completion_tokens, 50);
    assert_eq!(info.total_tokens, 250);
}

#[test]
fn test_parse_usage_missing() {
    assert!(parse_usage_block(&serde_json::json!({})).is_none());
}

#[test]
fn test_parse_usage_partial() {
    let usage = serde_json::json!({ "prompt_tokens": 1, "completion_tokens": 2 });
    let info = parse_usage_block(&usage).unwrap();
    assert_eq!(info.total_tokens, 3);
}

#[test]
fn test_llm_client_api_key_valid() {
    let client = LLMClient {
        transport: LlmTransport::OpenAiChatCompletions {
            api_url: "http://localhost".to_string(),
            api_key: "real-key".to_string(),
        },
        model_name: "test".to_string(),
        max_tokens: 32768,
    };
    assert!(client.api_key_valid());
}

#[test]
fn test_llm_client_api_key_invalid_empty() {
    let client = LLMClient {
        transport: LlmTransport::OpenAiChatCompletions {
            api_url: "http://localhost".to_string(),
            api_key: "".to_string(),
        },
        model_name: "test".to_string(),
        max_tokens: 32768,
    };
    assert!(!client.api_key_valid());
}

#[test]
fn test_llm_client_api_key_invalid_default() {
    let client = LLMClient {
        transport: LlmTransport::OpenAiChatCompletions {
            api_url: "http://localhost".to_string(),
            api_key: "your-api-key-here".to_string(),
        },
        model_name: "test".to_string(),
        max_tokens: 32768,
    };
    assert!(!client.api_key_valid());
}

#[test]
fn test_llm_client_from_agent_config_includes_max_tokens() {
    let config = AgentConfigBuilder::new()
        .with_max_tokens(16384)
        .with_models(std::collections::HashMap::from([(
            "test_model".to_string(),
            crate::config::LlmConfig {
                model: "gpt-4".to_string(),
                api_url: "http://api.example.com".to_string(),
                api_key: "test-key".to_string(),
                cost: None,
                use_case: vec!["chat".to_string()],
                ..Default::default()
            },
        )]))
        .build();
    let client = LLMClient::from_agent_config(&config, None).unwrap();
    assert_eq!(client.max_tokens, 16384);
}

// ---- from_agent_config corner cases ----

#[test]
fn test_from_agent_config_model_name_not_present_returns_none() {
    let config = AgentConfigBuilder::new()
        .with_models(std::collections::HashMap::from([(
            "existing".to_string(),
            crate::config::LlmConfig {
                model: "m1".to_string(),
                api_url: "http://a".to_string(),
                api_key: "k".to_string(),
                cost: None,
                use_case: vec!["chat".to_string()],
                ..Default::default()
            },
        )]))
        .build();
    assert!(LLMClient::from_agent_config(&config, Some("missing")).is_none());
}

#[test]
fn test_from_agent_config_empty_models_returns_none() {
    let config = AgentConfigBuilder::new()
        .with_models(std::collections::HashMap::new())
        .build();
    assert!(LLMClient::from_agent_config(&config, None).is_none());
    assert!(LLMClient::from_agent_config(&config, Some("x")).is_none());
}

#[test]
fn test_from_agent_config_no_chat_use_case_falls_back_to_first() {
    let config = AgentConfigBuilder::new()
        .with_models(std::collections::HashMap::from([(
            "vision_only".to_string(),
            crate::config::LlmConfig {
                model: "vision-model".to_string(),
                api_url: "http://a".to_string(),
                api_key: "k".to_string(),
                cost: None,
                use_case: vec!["vision".to_string()],
                ..Default::default()
            },
        )]))
        .build();
    let client = LLMClient::from_agent_config(&config, None).unwrap();
    assert_eq!(client.model_name(), "vision-model");
}

#[test]
fn test_from_agent_config_chooses_cheapest_chat_model() {
    let config = AgentConfigBuilder::new()
        .with_models(std::collections::HashMap::from([
            (
                "cheap".to_string(),
                crate::config::LlmConfig {
                    model: "cheap-model".to_string(),
                    api_url: "http://a".to_string(),
                    api_key: "k".to_string(),
                    cost: Some(1),
                    use_case: vec!["chat".to_string()],
                    ..Default::default()
                },
            ),
            (
                "expensive".to_string(),
                crate::config::LlmConfig {
                    model: "expensive-model".to_string(),
                    api_url: "http://a".to_string(),
                    api_key: "k".to_string(),
                    cost: Some(9),
                    use_case: vec!["chat".to_string()],
                    ..Default::default()
                },
            ),
        ]))
        .build();
    let client = LLMClient::from_agent_config(&config, None).unwrap();
    assert_eq!(client.model_name(), "cheap-model");
}

#[test]
fn test_from_agent_config_prefers_selected_chat_model_over_cheapest() {
    let config = AgentConfigBuilder::new()
        .with_selected_chat_model(Some("expensive".to_string()))
        .with_models(std::collections::HashMap::from([
            (
                "cheap".to_string(),
                crate::config::LlmConfig {
                    model: "cheap-model".to_string(),
                    api_url: "http://a".to_string(),
                    api_key: "k".to_string(),
                    cost: Some(1),
                    use_case: vec!["chat".to_string()],
                    ..Default::default()
                },
            ),
            (
                "expensive".to_string(),
                crate::config::LlmConfig {
                    model: "expensive-model".to_string(),
                    api_url: "http://a".to_string(),
                    api_key: "k".to_string(),
                    cost: Some(9),
                    use_case: vec!["chat".to_string()],
                    ..Default::default()
                },
            ),
        ]))
        .build();
    let client = LLMClient::from_agent_config(&config, None).unwrap();
    assert_eq!(client.model_name(), "expensive-model");
}

#[test]
fn test_from_agent_config_explicit_model_name_overrides_selected_chat_model() {
    let config = AgentConfigBuilder::new()
        .with_selected_chat_model(Some("expensive".to_string()))
        .with_models(std::collections::HashMap::from([
            (
                "cheap".to_string(),
                crate::config::LlmConfig {
                    model: "cheap-model".to_string(),
                    api_url: "http://a".to_string(),
                    api_key: "k".to_string(),
                    cost: Some(1),
                    use_case: vec!["chat".to_string()],
                    ..Default::default()
                },
            ),
            (
                "expensive".to_string(),
                crate::config::LlmConfig {
                    model: "expensive-model".to_string(),
                    api_url: "http://a".to_string(),
                    api_key: "k".to_string(),
                    cost: Some(9),
                    use_case: vec!["chat".to_string()],
                    ..Default::default()
                },
            ),
        ]))
        .build();
    let client = LLMClient::from_agent_config(&config, Some("cheap")).unwrap();
    assert_eq!(client.model_name(), "cheap-model");
}

#[test]
fn test_from_agent_config_invalid_selected_chat_model_falls_back_to_cheapest() {
    let config = AgentConfigBuilder::new()
        .with_selected_chat_model(Some("nonexistent".to_string()))
        .with_models(std::collections::HashMap::from([
            (
                "cheap".to_string(),
                crate::config::LlmConfig {
                    model: "cheap-model".to_string(),
                    api_url: "http://a".to_string(),
                    api_key: "k".to_string(),
                    cost: Some(1),
                    use_case: vec!["chat".to_string()],
                    ..Default::default()
                },
            ),
            (
                "expensive".to_string(),
                crate::config::LlmConfig {
                    model: "expensive-model".to_string(),
                    api_url: "http://a".to_string(),
                    api_key: "k".to_string(),
                    cost: Some(9),
                    use_case: vec!["chat".to_string()],
                    ..Default::default()
                },
            ),
        ]))
        .build();
    let client = LLMClient::from_agent_config(&config, None).unwrap();
    assert_eq!(client.model_name(), "cheap-model");
}

// ---- map_openai_error ----

fn api_err(status: u16, message: &str) -> OpenAIError {
    OpenAIError::ApiError(async_openai::error::ApiErrorResponse {
        status_code: reqwest::StatusCode::from_u16(status).unwrap(),
        api_error: async_openai::error::ApiError {
            message: message.to_string(),
            r#type: None,
            param: None,
            code: None,
        },
    })
}

#[test]
fn test_map_api_error_retryable_5xx() {
    let err = map_openai_error(api_err(500, "boom"));
    assert!(matches!(err, AgentError::HttpError { status: 500, .. }));
    assert!(err.is_retryable());
}

#[test]
fn test_map_api_error_429_retryable() {
    let err = map_openai_error(api_err(429, "rate limited"));
    assert!(matches!(err, AgentError::HttpError { status: 429, .. }));
    assert!(err.is_retryable());
}

#[test]
fn test_map_api_error_400_not_retryable() {
    let err = map_openai_error(api_err(400, "bad request"));
    assert!(matches!(err, AgentError::HttpError { status: 400, .. }));
    assert!(!err.is_retryable());
}

// ---- merge_leading_system_messages ----

fn sys(content: &str) -> serde_json::Value {
    serde_json::json!({"role": "system", "content": content})
}

#[test]
fn test_merge_single_system_untouched() {
    let msgs = vec![
        sys("a"),
        serde_json::json!({"role": "user", "content": "hi"}),
    ];
    let out = merge_leading_system_messages(&msgs);
    assert_eq!(out, msgs);
}

#[test]
fn test_merge_multiple_leading_systems_joined() {
    let msgs = vec![
        sys("static"),
        sys("dynamic"),
        sys("user-md"),
        serde_json::json!({"role": "user", "content": "hi"}),
    ];
    let out = merge_leading_system_messages(&msgs);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0]["role"], "system");
    assert_eq!(out[0]["content"], "static\n\ndynamic\n\nuser-md");
    assert_eq!(out[1]["role"], "user");
}

#[test]
fn test_merge_no_system_untouched() {
    let msgs = vec![serde_json::json!({"role": "user", "content": "hi"})];
    let out = merge_leading_system_messages(&msgs);
    assert_eq!(out, msgs);
}

#[test]
fn test_merge_empty_untouched() {
    let out = merge_leading_system_messages(&[]);
    assert!(out.is_empty());
}

#[test]
fn test_merge_non_leading_system_left_alone() {
    let msgs = vec![
        sys("first"),
        serde_json::json!({"role": "user", "content": "hi"}),
        sys("stray"),
    ];
    let out = merge_leading_system_messages(&msgs);
    assert_eq!(out, msgs, "only the leading run is merged");
}

#[test]
fn test_map_json_deserialize_error() {
    let serde_err = serde_json::from_str::<serde_json::Value>("{not json}").unwrap_err();
    let err = map_openai_error(OpenAIError::JSONDeserialize(serde_err, "{not json}".into()));
    assert!(matches!(err, AgentError::JsonParseError(_)));
    assert!(!err.is_retryable());
}

#[test]
fn test_map_invalid_argument_is_runtime_error() {
    let err = map_openai_error(OpenAIError::InvalidArgument("bad model".into()));
    assert!(matches!(err, AgentError::RuntimeError(ref m) if m.contains("Invalid argument")));
    assert!(!err.is_retryable());
}

#[test]
fn test_map_catch_all_runtime_error() {
    let err = map_openai_error(OpenAIError::FileSaveError("disk full".into()));
    assert!(matches!(err, AgentError::RuntimeError(_)));
    assert!(!err.is_retryable());
}

// ---- retry_with_backoff_and_sleep ----

fn retryable(msg: &str) -> AgentError {
    AgentError::NetworkError(msg.to_string())
}

#[test]
fn test_backoff_first_success_no_retry() {
    let mut calls = 0;
    let mut sleeps = Vec::new();
    let result = retry_with_backoff_and_sleep(
        || {
            calls += 1;
            Ok(42)
        },
        std::time::Duration::from_secs(10),
        |ms| sleeps.push(ms),
    );
    assert_eq!(result.unwrap(), 42);
    assert_eq!(calls, 1);
    assert!(sleeps.is_empty(), "no sleep on first success");
}

#[test]
fn test_backoff_non_retryable_error_returns_immediately() {
    let mut calls = 0;
    let result: Result<(), AgentError> = retry_with_backoff_and_sleep(
        || {
            calls += 1;
            Err(AgentError::MissingApiKey)
        },
        std::time::Duration::from_secs(10),
        |_| panic!("non-retryable error must not sleep"),
    );
    assert!(matches!(result, Err(AgentError::MissingApiKey)));
    assert_eq!(calls, 1);
}

#[test]
fn test_backoff_retries_then_succeeds_with_backoff() {
    let mut calls = 0;
    let mut sleeps = Vec::new();
    let result = retry_with_backoff_and_sleep(
        || {
            calls += 1;
            if calls <= 3 {
                Err(retryable("conn reset"))
            } else {
                Ok("done")
            }
        },
        std::time::Duration::from_secs(10),
        |ms| sleeps.push(ms),
    );
    assert_eq!(result.unwrap(), "done");
    assert_eq!(calls, 4);
    assert_eq!(
        sleeps,
        vec![1000, 2000, 4000],
        "backoff doubles then succeeds"
    );
}

#[test]
fn test_backoff_caps_at_max_delay() {
    let mut calls = 0;
    let mut sleeps = Vec::new();
    let result = retry_with_backoff_and_sleep(
        || {
            calls += 1;
            if calls < 8 {
                Err(retryable("flaky"))
            } else {
                Ok(())
            }
        },
        std::time::Duration::from_secs(60),
        |ms| sleeps.push(ms),
    );
    assert!(result.is_ok());
    assert_eq!(sleeps[2], 4000);
    assert_eq!(sleeps[3], 8000);
    assert_eq!(sleeps[4], 8000, "delay must cap at max_delay_ms");
    assert_eq!(sleeps.len(), 7);
}

#[test]
fn test_backoff_stops_after_timeout_returns_last_error() {
    let mut calls = 0;
    let result: Result<(), AgentError> = retry_with_backoff_and_sleep(
        || {
            calls += 1;
            Err(retryable("never recovers"))
        },
        std::time::Duration::from_millis(10),
        |_ms| std::thread::sleep(std::time::Duration::from_millis(20)),
    );
    assert!(matches!(result, Err(AgentError::NetworkError(_))));
    assert!(
        calls >= 2,
        "must have attempted more than once before timeout"
    );
}

// ---- LlmTransport & multi-backend LLMClient ----

#[test]
fn test_llm_transport_debug_redacts_api_key() {
    let transport = LlmTransport::OpenAiChatCompletions {
        api_url: "https://api.example.com/v1".to_string(),
        api_key: "sk-top-secret-token".to_string(),
    };
    let debug = format!("{transport:?}");
    assert!(debug.contains("[REDACTED]"), "debug: {debug}");
    assert!(
        !debug.contains("sk-top-secret-token"),
        "api_key must not appear in LlmTransport Debug: {debug}"
    );

    let client = LLMClient {
        transport,
        model_name: "gpt-4o".to_string(),
        max_tokens: 4096,
    };
    let client_debug = format!("{client:?}");
    assert!(client_debug.contains("[REDACTED]"), "debug: {client_debug}");
    assert!(
        !client_debug.contains("sk-top-secret-token"),
        "api_key must not appear in LLMClient Debug: {client_debug}"
    );
}

#[test]
fn test_from_llm_config_builds_chatgpt_oauth_transport() {
    let cfg = LlmConfig {
        model: "gpt-5".to_string(),
        backend: LlmBackendKind::ChatGptOAuth,
        api_url: String::new(),
        api_key: String::new(),
        oauth_client_id: Some("custom-client".to_string()),
        cost: Some(0),
        use_case: vec!["chat".to_string()],
    };
    let dir = PathBuf::from("/tmp/fastmd-config-dir");
    let client = LLMClient::from_llm_config(&cfg, 8192, Some(dir.clone()));

    assert_eq!(client.backend_kind(), LlmBackendKind::ChatGptOAuth);
    assert!(
        client.api_key_valid(),
        "ChatGptOAuth client must pass api_key_valid without a static API key"
    );
    assert_eq!(client.model_name(), "gpt-5");
    assert_eq!(client.max_tokens(), 8192);
    assert_eq!(
        client.transport(),
        &LlmTransport::ChatGptOAuth {
            endpoint_url: None,
            oauth_client_id: Some("custom-client".to_string()),
            token_store_dir: Some(dir),
        }
    );
}

#[test]
fn test_from_llm_config_preserves_non_empty_chatgpt_endpoint_override() {
    let cfg = LlmConfig {
        model: "gpt-5".to_string(),
        backend: LlmBackendKind::ChatGptOAuth,
        api_url: "\"https://custom.responses.local/v1/responses\"".to_string(),
        ..Default::default()
    };
    let client = LLMClient::from_llm_config(&cfg, 4096, None);
    assert_eq!(
        client.transport(),
        &LlmTransport::ChatGptOAuth {
            endpoint_url: Some("https://custom.responses.local/v1/responses".to_string()),
            oauth_client_id: None,
            token_store_dir: None,
        }
    );
}

#[test]
fn test_from_agent_config_derives_token_store_dir_from_config_path() {
    let cfg_path = PathBuf::from("/isolated/dir/config.yaml");
    let config = AgentConfigBuilder::new()
        .with_config_path(cfg_path)
        .with_max_tokens(4096)
        .with_models(std::collections::HashMap::from([(
            "chatgpt".to_string(),
            LlmConfig {
                model: "gpt-5".to_string(),
                backend: LlmBackendKind::ChatGptOAuth,
                ..Default::default()
            },
        )]))
        .build();
    let client = LLMClient::from_agent_config(&config, None).unwrap();
    assert_eq!(client.backend_kind(), LlmBackendKind::ChatGptOAuth);
    assert_eq!(
        client.transport(),
        &LlmTransport::ChatGptOAuth {
            endpoint_url: None,
            oauth_client_id: None,
            token_store_dir: Some(PathBuf::from("/isolated/dir")),
        }
    );

    // Empty config path produces token_store_dir = None.
    let empty_path_cfg = AgentConfigBuilder::new()
        .with_models(std::collections::HashMap::from([(
            "chatgpt".to_string(),
            LlmConfig {
                model: "gpt-5".to_string(),
                backend: LlmBackendKind::ChatGptOAuth,
                ..Default::default()
            },
        )]))
        .build();
    let client2 = LLMClient::from_agent_config(&empty_path_cfg, None).unwrap();
    assert_eq!(
        client2.transport(),
        &LlmTransport::ChatGptOAuth {
            endpoint_url: None,
            oauth_client_id: None,
            token_store_dir: None,
        }
    );
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_returns_pending_integration_error() {
    let cfg = LlmConfig {
        model: "gpt-5".to_string(),
        backend: LlmBackendKind::ChatGptOAuth,
        ..Default::default()
    };
    let client = LLMClient::from_llm_config(&cfg, 1024, None);
    let err = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .expect_err("Wave 1 ChatGptOAuth transport must return pending integration error");
    assert!(
        matches!(err, AgentError::ConfigError(ref msg) if msg == "ChatGPT OAuth transport pending integration"),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn test_chat_completion_async_openai_omits_tools_when_null_and_includes_when_present() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "ok"}
            }]
        })))
        .mount(&server)
        .await;

    let cfg = LlmConfig {
        model: "test-model".to_string(),
        backend: LlmBackendKind::OpenAiCompatible,
        api_url: server.uri(),
        api_key: "sk-test".to_string(),
        ..Default::default()
    };
    let client = LLMClient::from_llm_config(&cfg, 512, None);

    // Call 1: Null tools -> body omits `tools` and `tool_choice`.
    let resp1 = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hello"})],
            &serde_json::Value::Null,
        )
        .await
        .expect("completion with Null tools must succeed");
    assert_eq!(resp1["choices"][0]["message"]["content"], "ok");

    // Call 2: Non-empty tools -> body includes `tools` and `tool_choice: "auto"`.
    let tools = serde_json::json!([{
        "type": "function",
        "function": {"name": "ping", "parameters": {"type": "object", "properties": {}}}
    }]);
    let resp2 = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hello"})],
            &tools,
        )
        .await
        .expect("completion with tools must succeed");
    assert_eq!(resp2["choices"][0]["message"]["content"], "ok");

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    let body1: serde_json::Value = requests[0].body_json().unwrap();
    assert!(
        body1.get("tools").is_none(),
        "Null tools must be omitted from request body: {body1}"
    );
    assert!(
        body1.get("tool_choice").is_none(),
        "tool_choice must be omitted when tools are omitted: {body1}"
    );

    let body2: serde_json::Value = requests[1].body_json().unwrap();
    assert_eq!(body2["tools"], tools);
    assert_eq!(body2["tool_choice"], "auto");
}
