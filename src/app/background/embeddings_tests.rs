//! Unit tests for the OpenAI-compatible embeddings client.

use super::*;
use crate::agent::config::LlmConfig;
use async_openai::config::Config;

fn llm_config(model: &str, api_url: &str, cost: i32, use_case: &[&str]) -> LlmConfig {
    LlmConfig {
        model: model.to_string(),
        api_url: api_url.to_string(),
        api_key: "test-key".to_string(),
        cost: Some(cost),
        use_case: use_case.iter().map(|u| u.to_string()).collect(),
        ..Default::default()
    }
}

#[test]
fn from_config_returns_none_without_embeddings_model() {
    let mut config = AppConfig::default();
    config.models.insert(
        "chat".to_string(),
        llm_config("gpt-4", "https://api.example.com/v1", 0, &["chat"]),
    );
    assert!(EmbeddingClient::from_config(&config).is_none());
}

#[test]
fn from_config_selects_lowest_cost_embeddings_model() {
    let mut config = AppConfig::default();
    config.models.insert(
        "chat".to_string(),
        llm_config("gpt-4", "https://api.example.com/v1", 0, &["chat"]),
    );
    config.models.insert(
        "emb-expensive".to_string(),
        llm_config("embed-a", "http://localhost:9998/v1", 2, &["embeddings"]),
    );
    config.models.insert(
        "emb-cheap".to_string(),
        llm_config("embed-b", "http://localhost:9999/v1/", 1, &["embeddings"]),
    );
    let client = EmbeddingClient::from_config(&config).unwrap();
    assert_eq!(client.model_name(), "embed-b");
    assert_eq!(
        client.client.config().api_base(),
        "http://localhost:9999/v1"
    );
}

#[test]
fn from_config_trims_trailing_slash_and_quotes_from_api_base() {
    let mut config = AppConfig::default();
    config.models.insert(
        "emb".to_string(),
        llm_config(
            "embed-a",
            "\"http://localhost:9999/v1/\"",
            0,
            &["embeddings"],
        ),
    );
    let client = EmbeddingClient::from_config(&config).unwrap();
    assert_eq!(
        client.client.config().api_base(),
        "http://localhost:9999/v1"
    );
}

#[test]
fn embed_empty_input_returns_empty_without_network() {
    let mut config = AppConfig::default();
    config.models.insert(
        "emb".to_string(),
        llm_config("embed-a", "http://localhost:9999/v1", 0, &["embeddings"]),
    );
    let client = EmbeddingClient::from_config(&config).unwrap();
    assert_eq!(client.embed(Vec::new()).unwrap(), Vec::<Vec<f32>>::new());
}

#[test]
fn order_by_index_reorders_out_of_order_embeddings() {
    let data = vec![
        Embedding {
            index: 2,
            object: "embedding".to_string(),
            embedding: vec![2.0],
        },
        Embedding {
            index: 0,
            object: "embedding".to_string(),
            embedding: vec![0.0],
        },
        Embedding {
            index: 1,
            object: "embedding".to_string(),
            embedding: vec![1.0],
        },
    ];
    assert_eq!(order_by_index(data), vec![vec![0.0], vec![1.0], vec![2.0]]);
}

#[test]
fn from_config_returns_none_when_only_embeddings_model_uses_chatgpt_oauth() {
    use crate::agent::config::LlmBackendKind;

    let mut config = AppConfig::default();
    config.models.insert(
        "oauth-embed".to_string(),
        LlmConfig {
            model: "gpt-5".to_string(),
            backend: LlmBackendKind::ChatGptOAuth,
            api_url: String::new(),
            api_key: String::new(),
            cost: Some(0),
            use_case: vec!["chat".to_string(), "embeddings".to_string()],
            ..Default::default()
        },
    );
    assert!(
        EmbeddingClient::from_config(&config).is_none(),
        "ChatGptOAuth models must not be used for embeddings"
    );
}

#[test]
fn from_config_skips_chatgpt_oauth_embeddings_and_selects_openai_compatible() {
    use crate::agent::config::LlmBackendKind;

    let mut config = AppConfig::default();
    config.models.insert(
        "oauth-free".to_string(),
        LlmConfig {
            model: "gpt-5".to_string(),
            backend: LlmBackendKind::ChatGptOAuth,
            api_url: String::new(),
            api_key: String::new(),
            cost: Some(0),
            use_case: vec!["embeddings".to_string()],
            ..Default::default()
        },
    );
    config.models.insert(
        "openai-embed".to_string(),
        llm_config(
            "text-embedding-3-small",
            "http://localhost:9999/v1",
            10,
            &["embeddings"],
        ),
    );

    let client = EmbeddingClient::from_config(&config)
        .expect("OpenAI-compatible embedding model must be selected when ChatGptOAuth is skipped");
    assert_eq!(client.model_name(), "text-embedding-3-small");
}

#[test]
fn embed_succeeds_across_os_thread_multi_thread_and_current_thread_tokio() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mock_rt = tokio::runtime::Runtime::new().unwrap();
    let server = mock_rt.block_on(MockServer::start());
    mock_rt.block_on(async {
        Mock::given(method("POST"))
            .and(path("/embeddings"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "object": "list",
                "data": [{"object": "embedding", "index": 0, "embedding": [0.25, 0.75]}],
                "model": "embed-test",
                "usage": {"prompt_tokens": 2, "total_tokens": 2}
            })))
            .mount(&server)
            .await;
    });

    let mut config = AppConfig::default();
    config.models.insert(
        "embed".to_string(),
        llm_config("embed-test", &server.uri(), 0, &["embeddings"]),
    );
    let client = EmbeddingClient::from_config(&config).expect("client");

    let r_os = client.embed(vec!["hello".to_string()]).expect("OS thread");
    assert_eq!(r_os, vec![vec![0.25, 0.75]]);

    let mt_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let r_mt = mt_rt.block_on(async {
        client
            .embed(vec!["hello".to_string()])
            .expect("multi-thread Tokio must not panic")
    });
    assert_eq!(r_mt, vec![vec![0.25, 0.75]]);

    let ct_rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let r_ct = ct_rt.block_on(async {
        client
            .embed(vec!["hello".to_string()])
            .expect("current-thread Tokio must not panic")
    });
    assert_eq!(r_ct, vec![vec![0.25, 0.75]]);
}
