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
        oauth_token_endpoint: None,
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
        oauth_token_endpoint: None,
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
        oauth_token_endpoint: None,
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
        oauth_token_endpoint: None,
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
async fn test_chat_completion_async_chatgpt_oauth_missing_token_store_dir_returns_config_error() {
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
        .expect_err("ChatGptOAuth without token_store_dir must return ConfigError");
    assert!(
        matches!(
            err,
            AgentError::ConfigError(ref msg)
                if msg.contains(ERR_CHATGPT_NOT_SIGNED_IN)
                    && msg.contains("token store directory")
        ),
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

// ---- ChatGptOAuth Responses API integration & error handling ----

fn seed_chatgpt_token(
    dir: &std::path::Path,
    access_token: &str,
    refresh_token: Option<&str>,
    expires_at: Option<i64>,
    client_id: Option<&str>,
) {
    use crate::lib::llm_oauth::{LLM_TOKEN_STORE_FILE_NAME, OPENAI_CHATGPT_PROVIDER_KEY};
    use crate::lib::oauth::{StoredToken, TokenStore};

    let store = TokenStore::open_named(dir, LLM_TOKEN_STORE_FILE_NAME).expect("open token store");
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        StoredToken {
            access_token: access_token.to_string(),
            token_type: "Bearer".to_string(),
            expires_at,
            refresh_token: refresh_token.map(str::to_string),
            scope: vec!["openid".to_string(), "offline_access".to_string()],
            client_id: client_id.map(str::to_string),
            issuer: None,
        },
    );
    store.flush().expect("flush seeded token");
}

fn future_epoch_secs(delta_secs: i64) -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + delta_secs
}

fn make_chatgpt_oauth_client(
    dir: &std::path::Path,
    responses_url: String,
    token_url: Option<String>,
    oauth_client_id: Option<String>,
) -> LLMClient {
    let cfg = LlmConfig {
        model: "gpt-5".to_string(),
        backend: LlmBackendKind::ChatGptOAuth,
        oauth_client_id,
        ..Default::default()
    };
    LLMClient::from_llm_config(&cfg, 2048, Some(dir.to_path_buf()))
        .with_chatgpt_oauth_override(Some(responses_url), token_url)
}

#[test]
fn test_is_retryable_chatgpt_error_excludes_429_and_401_but_retries_5xx_and_network() {
    assert!(is_retryable_chatgpt_error(&AgentError::HttpError {
        status: 500,
        body: "boom".to_string(),
    }));
    assert!(is_retryable_chatgpt_error(&AgentError::HttpError {
        status: 503,
        body: "unavailable".to_string(),
    }));
    assert!(is_retryable_chatgpt_error(&AgentError::Timeout));
    assert!(is_retryable_chatgpt_error(&AgentError::NetworkError(
        "reset".to_string()
    )));
    assert!(!is_retryable_chatgpt_error(&AgentError::HttpError {
        status: 429,
        body: "rate limited".to_string(),
    }));
    assert!(!is_retryable_chatgpt_error(&AgentError::HttpError {
        status: 401,
        body: "unauthorized".to_string(),
    }));
    assert!(!is_retryable_chatgpt_error(&AgentError::ConfigError(
        "cfg".to_string()
    )));
}

#[test]
fn test_map_chatgpt_rate_limit_error_handles_empty_and_detailed_bodies() {
    let empty = map_chatgpt_rate_limit_error("   ");
    assert!(matches!(
        empty,
        AgentError::HttpError { status: 429, ref body } if body == ERR_CHATGPT_RATE_LIMITED
    ));

    let detailed = map_chatgpt_rate_limit_error("Rate limited (Retry-After: 30)");
    assert!(matches!(
        detailed,
        AgentError::HttpError { status: 429, ref body }
            if body.contains(ERR_CHATGPT_RATE_LIMITED) && body.contains("Retry-After: 30")
    ));
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_signed_out_makes_no_http_request() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/responses", server.uri()),
        Some(format!("{}/oauth/token", server.uri())),
        None,
    );
    let err = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .expect_err("signed-out ChatGptOAuth must fail without HTTP calls");

    assert!(
        matches!(err, AgentError::ConfigError(ref msg) if msg == ERR_CHATGPT_NOT_SIGNED_IN),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_happy_path_json_response() {
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "valid-json-token",
        Some("rt-1"),
        Some(future_epoch_secs(3600)),
        None,
    );

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .and(header("authorization", "Bearer valid-json-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "resp_json_1",
            "status": "completed",
            "output": [
                {
                    "type": "reasoning",
                    "summary": [{"type": "summary_text", "text": "Checked the input."}]
                },
                {
                    "type": "message",
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": "Hello from Responses JSON!"}]
                }
            ],
            "usage": {
                "input_tokens": 42,
                "output_tokens": 13,
                "total_tokens": 55,
                "input_tokens_details": {"cached_tokens": 10},
                "output_tokens_details": {"reasoning_tokens": 5}
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/responses", server.uri()),
        None,
        None,
    );
    let tools = serde_json::json!([{
        "type": "function",
        "function": {
            "name": "list_notes",
            "description": "List notes",
            "parameters": {"type": "object", "properties": {}}
        }
    }]);
    let resp = client
        .chat_completion_async(
            &[
                serde_json::json!({"role": "system", "content": "Be concise."}),
                serde_json::json!({"role": "user", "content": "Say hello"}),
            ],
            &tools,
        )
        .await
        .expect("ChatGptOAuth JSON response must succeed");

    assert_eq!(
        resp["choices"][0]["message"]["content"],
        "Hello from Responses JSON!"
    );
    assert_eq!(
        resp["choices"][0]["message"]["reasoning_content"],
        "Checked the input."
    );
    let usage = parse_usage_block(&resp["usage"]).expect("usage block must parse");
    assert_eq!(usage.prompt_tokens, 42);
    assert_eq!(usage.completion_tokens, 13);
    assert_eq!(usage.total_tokens, 55);
    assert_eq!(usage.cached_tokens, Some(10));
    assert_eq!(usage.reasoning_tokens, Some(5));

    let requests = server.received_requests().await.unwrap();
    let req_body: serde_json::Value = requests[0].body_json().unwrap();
    assert_eq!(req_body["model"], "gpt-5");
    assert_eq!(req_body["instructions"], "Be concise.");
    assert_eq!(req_body["stream"], false);
    assert_eq!(req_body["store"], false);
    assert_eq!(req_body["max_output_tokens"], 2048);
    assert_eq!(req_body["tools"][0]["name"], "list_notes");
    assert_eq!(req_body["tool_choice"], "auto");
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_happy_path_sse_response() {
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "valid-sse-token",
        Some("rt-sse"),
        Some(future_epoch_secs(3600)),
        None,
    );

    let sse_body = concat!(
        "event: response.reasoning_summary_text.delta\n",
        "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"Thinking...\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello \"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"SSE!\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[],\"usage\":{\"input_tokens\":10,\"output_tokens\":4,\"total_tokens\":14}}}\n\n",
        "data: [DONE]\n\n"
    );

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .and(header("authorization", "Bearer valid-sse-token"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(sse_body, "text/event-stream"))
        .expect(1)
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/responses", server.uri()),
        None,
        None,
    );
    let resp = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "Stream hello"})],
            &serde_json::Value::Null,
        )
        .await
        .expect("ChatGptOAuth SSE response must succeed");

    assert_eq!(resp["choices"][0]["message"]["content"], "Hello SSE!");
    assert_eq!(
        resp["choices"][0]["message"]["reasoning_content"],
        "Thinking..."
    );
    let usage = parse_usage_block(&resp["usage"]).expect("SSE usage must parse");
    assert_eq!(usage.prompt_tokens, 10);
    assert_eq!(usage.completion_tokens, 4);
    assert_eq!(usage.total_tokens, 14);
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_expired_token_proactively_refreshes_and_persists()
{
    use crate::lib::llm_oauth::{LLM_TOKEN_STORE_FILE_NAME, OPENAI_CHATGPT_PROVIDER_KEY};
    use crate::lib::oauth::TokenStore;
    use wiremock::matchers::{body_string_contains, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "expired-access-token",
        Some("rt-initial"),
        Some(future_epoch_secs(-600)),
        None,
    );

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("refresh_token=rt-initial"))
        .and(body_string_contains("client_id=custom-cid"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "proactively-refreshed-token",
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": "rt-rotated"
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/responses"))
        .and(header(
            "authorization",
            "Bearer proactively-refreshed-token",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "completed",
            "output": [{
                "type": "message",
                "role": "assistant",
                "content": [{"type": "output_text", "text": "Refreshed OK"}]
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/responses", server.uri()),
        Some(format!("{}/oauth/token", server.uri())),
        Some("custom-cid".to_string()),
    );
    let resp = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .expect("proactive refresh must succeed");
    assert_eq!(resp["choices"][0]["message"]["content"], "Refreshed OK");

    // Verify refreshed credentials were persisted to disk.
    let reopened =
        TokenStore::open_named(dir.path(), LLM_TOKEN_STORE_FILE_NAME).expect("reopen token store");
    let stored = reopened
        .get(OPENAI_CHATGPT_PROVIDER_KEY)
        .expect("stored token must exist");
    assert_eq!(stored.access_token, "proactively-refreshed-token");
    assert_eq!(stored.refresh_token.as_deref(), Some("rt-rotated"));
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_proactive_refresh_error_maps_to_auth_expired() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "expired-access-token",
        Some("rt-revoked"),
        Some(future_epoch_secs(-600)),
        None,
    );

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error": "invalid_grant",
            "error_description": "refresh token revoked"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/responses", server.uri()),
        Some(format!("{}/oauth/token", server.uri())),
        None,
    );
    let err = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .expect_err("revoked refresh token must fail");
    assert!(
        matches!(
            err,
            AgentError::ConfigError(ref msg)
                if msg.contains(ERR_CHATGPT_AUTH_EXPIRED) && msg.contains("invalid_grant")
        ),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_401_refreshes_once_and_succeeds() {
    use crate::lib::llm_oauth::{LLM_TOKEN_STORE_FILE_NAME, OPENAI_CHATGPT_PROVIDER_KEY};
    use crate::lib::oauth::TokenStore;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "stale-access-token",
        Some("rt-401"),
        Some(future_epoch_secs(3600)),
        None,
    );

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .and(header("authorization", "Bearer stale-access-token"))
        .respond_with(ResponseTemplate::new(401).set_body_string("token revoked"))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "fresh-after-401-token",
            "token_type": "Bearer",
            "expires_in": 3600
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/responses"))
        .and(header("authorization", "Bearer fresh-after-401-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "completed",
            "output": [{
                "type": "message",
                "role": "assistant",
                "content": [{"type": "output_text", "text": "Recovered after 401!"}]
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/responses", server.uri()),
        Some(format!("{}/oauth/token", server.uri())),
        None,
    );
    let resp = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "retry me"})],
            &serde_json::Value::Null,
        )
        .await
        .expect("single 401 refresh retry must succeed");
    assert_eq!(
        resp["choices"][0]["message"]["content"],
        "Recovered after 401!"
    );

    let reopened =
        TokenStore::open_named(dir.path(), LLM_TOKEN_STORE_FILE_NAME).expect("reopen store");
    let stored = reopened.get(OPENAI_CHATGPT_PROVIDER_KEY).unwrap();
    assert_eq!(stored.access_token, "fresh-after-401-token");
    assert_eq!(stored.refresh_token.as_deref(), Some("rt-401"));
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_double_401_fails_cleanly_without_loop() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "stale-token",
        Some("rt-still-bad"),
        Some(future_epoch_secs(3600)),
        None,
    );

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(ResponseTemplate::new(401).set_body_string("unauthorized"))
        .expect(2)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "still-rejected-token",
            "token_type": "Bearer",
            "expires_in": 3600
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/responses", server.uri()),
        Some(format!("{}/oauth/token", server.uri())),
        None,
    );
    let err = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .expect_err("double 401 must fail with auth expired");
    assert!(
        matches!(err, AgentError::ConfigError(ref msg) if msg.starts_with(ERR_CHATGPT_AUTH_EXPIRED)),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_401_when_refresh_fails_returns_auth_expired() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "token-without-refresh",
        None,
        Some(future_epoch_secs(3600)),
        None,
    );

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(ResponseTemplate::new(401).set_body_string("unauthorized"))
        .expect(1)
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/responses", server.uri()),
        Some(format!("{}/oauth/token", server.uri())),
        None,
    );
    let err = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .expect_err("401 without refresh token must fail with auth expired");
    assert!(
        matches!(err, AgentError::ConfigError(ref msg) if msg.starts_with(ERR_CHATGPT_AUTH_EXPIRED)),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_429_does_not_retry_and_preserves_retry_after() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "valid-token-429",
        Some("rt-429"),
        Some(future_epoch_secs(3600)),
        None,
    );

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "45")
                .set_body_string("quota exhausted"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/responses", server.uri()),
        None,
        None,
    );
    let err = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .expect_err("HTTP 429 must fail immediately without retries");
    assert!(
        matches!(
            err,
            AgentError::HttpError { status: 429, ref body }
                if body.contains(ERR_CHATGPT_RATE_LIMITED) && body.contains("Retry-After: 45")
        ),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn test_chat_completion_async_chatgpt_oauth_retries_transient_503_then_succeeds() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "valid-token-503",
        Some("rt-503"),
        Some(future_epoch_secs(3600)),
        None,
    );

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(ResponseTemplate::new(503).set_body_string("upstream overloaded"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "completed",
            "output": [{
                "type": "message",
                "role": "assistant",
                "content": [{"type": "output_text", "text": "Recovered from 503"}]
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/responses", server.uri()),
        None,
        None,
    );
    let resp = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .expect("transient 503 must retry and succeed");
    assert_eq!(
        resp["choices"][0]["message"]["content"],
        "Recovered from 503"
    );
}

#[tokio::test]
async fn test_chat_completion_chatgpt_oauth_sets_stream_true_only_for_codex_backend_url() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "valid-token-codex",
        Some("rt-codex"),
        Some(future_epoch_secs(3600)),
        None,
    );

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/backend-api/codex/responses"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "completed",
            "output": [{
                "type": "message",
                "role": "assistant",
                "content": [{"type": "output_text", "text": "Codex reply"}]
            }]
        })))
        .mount(&server)
        .await;

    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/backend-api/codex/responses", server.uri()),
        None,
        None,
    );
    let resp = client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .expect("codex endpoint must succeed");
    assert_eq!(resp["choices"][0]["message"]["content"], "Codex reply");
    let requests = server.received_requests().await.unwrap();
    let body: serde_json::Value = requests[0].body_json().unwrap();
    assert_eq!(body["stream"], true);
}

#[test]
fn test_chat_completion_sync_works_from_os_thread_multi_thread_and_current_thread_tokio() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mock_rt = tokio::runtime::Runtime::new().unwrap();
    let server = mock_rt.block_on(MockServer::start());
    mock_rt.block_on(async {
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "status": "completed",
                "output": [{
                    "type": "message",
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": "Sync OK"}]
                }]
            })))
            .mount(&server)
            .await;
    });

    let dir = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir.path(),
        "sync-token",
        None,
        Some(future_epoch_secs(3600)),
        None,
    );
    let client = make_chatgpt_oauth_client(
        dir.path(),
        format!("{}/v1/responses", server.uri()),
        None,
        None,
    );
    let msgs = vec![serde_json::json!({"role": "user", "content": "ping"})];

    // 1. Plain OS thread
    let r_os = client
        .chat_completion(&msgs, &serde_json::Value::Null)
        .expect("OS thread sync completion");
    assert_eq!(r_os["choices"][0]["message"]["content"], "Sync OK");

    // 2. Multi-threaded Tokio runtime
    let mt_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let r_mt = mt_rt.block_on(async {
        client
            .chat_completion(&msgs, &serde_json::Value::Null)
            .expect("multi-thread Tokio sync completion must not panic")
    });
    assert_eq!(r_mt["choices"][0]["message"]["content"], "Sync OK");

    // 3. Current-thread Tokio runtime
    let ct_rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let r_ct = ct_rt.block_on(async {
        client
            .chat_completion(&msgs, &serde_json::Value::Null)
            .expect("current-thread Tokio sync completion must not panic")
    });
    assert_eq!(r_ct["choices"][0]["message"]["content"], "Sync OK");
}

#[tokio::test]
async fn test_chat_completion_chatgpt_oauth_401_then_429_direct_403_and_corrupt_store() {
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    // (a) Corrupt llm-oauth-tokens.json degrades cleanly to ERR_CHATGPT_NOT_SIGNED_IN.
    let corrupt_dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        corrupt_dir
            .path()
            .join(crate::lib::llm_oauth::LLM_TOKEN_STORE_FILE_NAME),
        "{not valid json",
    )
    .unwrap();
    let corrupt_client = make_chatgpt_oauth_client(
        corrupt_dir.path(),
        "http://127.0.0.1:1/v1/responses".to_string(),
        None,
        None,
    );
    let corrupt_err = corrupt_client
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .unwrap_err();
    assert!(
        corrupt_err
            .user_message()
            .contains(ERR_CHATGPT_NOT_SIGNED_IN),
        "got {corrupt_err:?}"
    );

    // (b) Direct 403 returns HttpError without attempting refresh.
    let dir_403 = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir_403.path(),
        "tok-403",
        Some("rt-403"),
        Some(future_epoch_secs(3600)),
        None,
    );
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/forbidden"))
        .respond_with(ResponseTemplate::new(403).set_body_string("forbidden"))
        .expect(1)
        .mount(&server)
        .await;
    let client_403 = make_chatgpt_oauth_client(
        dir_403.path(),
        format!("{}/forbidden", server.uri()),
        Some(format!("{}/token", server.uri())),
        None,
    );
    let err_403 = client_403
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .unwrap_err();
    assert!(matches!(err_403, AgentError::HttpError { status: 403, .. }));

    // (c) 401 -> refresh -> 429 maps cleanly to ERR_CHATGPT_RATE_LIMITED.
    let dir_401_429 = tempfile::TempDir::new().unwrap();
    seed_chatgpt_token(
        dir_401_429.path(),
        "stale-tok",
        Some("rt-401-429"),
        Some(future_epoch_secs(3600)),
        None,
    );
    Mock::given(method("POST"))
        .and(path("/rl-after-401"))
        .and(header("authorization", "Bearer stale-tok"))
        .respond_with(ResponseTemplate::new(401).set_body_string("expired"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "fresh-tok",
            "token_type": "Bearer",
            "expires_in": 3600
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/rl-after-401"))
        .and(header("authorization", "Bearer fresh-tok"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "45")
                .set_body_string("quota exceeded"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let client_401_429 = make_chatgpt_oauth_client(
        dir_401_429.path(),
        format!("{}/rl-after-401", server.uri()),
        Some(format!("{}/token", server.uri())),
        None,
    );
    let err_429 = client_401_429
        .chat_completion_async(
            &[serde_json::json!({"role": "user", "content": "hi"})],
            &serde_json::Value::Null,
        )
        .await
        .unwrap_err();
    assert!(
        err_429.user_message().contains(ERR_CHATGPT_RATE_LIMITED),
        "got {err_429:?}"
    );
    assert!(err_429.user_message().contains("45"), "got {err_429:?}");
}

#[test]
fn test_from_agent_config_blocks_platform_default_config_dirs() {
    let mut models = std::collections::HashMap::new();
    models.insert(
        "chatgpt".to_string(),
        LlmConfig {
            backend: LlmBackendKind::ChatGptOAuth,
            model: "gpt-5".to_string(),
            ..Default::default()
        },
    );

    if let Ok(app_data) = std::env::var("APPDATA")
        && !app_data.is_empty()
    {
        let cfg = crate::config::AgentConfigBuilder::new()
            .with_models(models.clone())
            .with_config_path(PathBuf::from(&app_data).join("fastmd").join("config.yaml"))
            .build();
        let client = LLMClient::from_agent_config(&cfg, Some("chatgpt")).unwrap();
        assert!(matches!(
            client.transport(),
            LlmTransport::ChatGptOAuth {
                token_store_dir: None,
                ..
            }
        ));
    }

    if let Ok(user_profile) = std::env::var("USERPROFILE")
        && !user_profile.is_empty()
    {
        let cfg = crate::config::AgentConfigBuilder::new()
            .with_models(models)
            .with_config_path(
                PathBuf::from(&user_profile)
                    .join(".fastmd")
                    .join("config.yaml"),
            )
            .build();
        let client = LLMClient::from_agent_config(&cfg, Some("chatgpt")).unwrap();
        assert!(matches!(
            client.transport(),
            LlmTransport::ChatGptOAuth {
                token_store_dir: None,
                ..
            }
        ));
    }
}
