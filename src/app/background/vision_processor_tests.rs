//! Tests for `background/vision_processor.rs`.

use super::*;
use crate::bus::events::file::{FileChanged, FileChangedKind};
use crate::config::{AppConfig, LlmConfig};
use std::path::PathBuf;

use crate::ui_iced::test_helpers::noop_producer;

#[tokio::test]
async fn test_process_image_no_model() {
    let job = ImageJob {
        image_path: PathBuf::from("test.jpg"),
        md_path: PathBuf::from("test.md"),
    };
    let config = AppConfig::default();
    let (tx, _rx) = tokio::sync::broadcast::channel(16);
    let result = process_image(
        job,
        config,
        BackgroundEventSender::new(tx),
        &noop_producer(),
    )
    .await;
    assert!(result.is_err());
    assert_eq!(result.unwrap_err(), "No vision model configured");
}

#[tokio::test]
async fn test_process_image_missing_file() {
    let job = ImageJob {
        image_path: PathBuf::from("nonexistent.jpg"),
        md_path: PathBuf::from("test.md"),
    };
    let mut config = AppConfig::default();
    config.models.insert(
        "test".to_string(),
        LlmConfig {
            model: "test-vision".to_string(),
            api_key: "dummy".to_string(),
            api_url: "dummy".to_string(),
            cost: None,
            use_case: vec!["vision".to_string()],
            ..Default::default()
        },
    );
    let (tx, _rx) = tokio::sync::broadcast::channel(16);
    let result = process_image(
        job,
        config,
        BackgroundEventSender::new(tx),
        &noop_producer(),
    )
    .await;
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("Failed to read image"));
}

#[tokio::test]
async fn test_process_image_success() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mock_server = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = r#"{"choices": [{"message": {"content": "Mock description"}}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        std::thread::spawn(move || {
            if let Some(mut stream) = listener.incoming().flatten().next() {
                use std::io::{Read, Write};
                let mut buf = [0; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(response.as_bytes());
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
        format!("http://127.0.0.1:{}", port)
    };

    let temp_dir = tempfile::tempdir().unwrap();
    let image_path = temp_dir.path().join("test_image.png");
    std::fs::write(&image_path, b"fake image data").unwrap();
    let md_path = temp_dir.path().join("test_output.md");

    let job = ImageJob {
        image_path: image_path.clone(),
        md_path: md_path.clone(),
    };

    let mut config = AppConfig::default();
    config.models.insert(
        "test".to_string(),
        LlmConfig {
            model: "test-vision".to_string(),
            api_key: "dummy".to_string(),
            api_url: mock_server,
            cost: None,
            use_case: vec!["vision".to_string()],
            ..Default::default()
        },
    );

    // Wire up a real bus + reader so we can verify that
    // `process_image` publishes a Discovered event for the
    // produced `.md` once the file is on disk. The bus is
    // owned (no leak needed since `FileEventProducer` is now
    // lifetime-free).
    let bus: Bus<FileChanged> = Bus::new();
    let reader = bus.subscribe();
    let producer = FileEventProducer::new(bus);

    let (tx, _rx) = tokio::sync::broadcast::channel(16);
    let result = process_image(job, config, BackgroundEventSender::new(tx), &producer).await;

    assert!(result.is_ok());
    let md_content = std::fs::read_to_string(&md_path).unwrap();
    assert_eq!(md_content, "Mock description");

    // The bus must have received a `[FileChanged][Added]` event for the
    // output `.md` ([REQ-332]: a not-previously-seen file is an addition).
    // This is what the directory tree and render tab rely on to pick up
    // the new file.
    let event = reader
        .recv_timeout(std::time::Duration::from_millis(200))
        .expect("process_image should publish an Added file event for the output .md");
    assert!(matches!(
        &event,
        changed
            if changed.kind == FileChangedKind::Added
                && changed.files.len() == 1
                && changed.files[0].path == md_path
    ));
}

#[tokio::test]
async fn test_process_image_api_error() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mock_server = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = r#"{"error": "bad request"}"#;
        let response = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        std::thread::spawn(move || {
            if let Some(mut stream) = listener.incoming().flatten().next() {
                use std::io::{Read, Write};
                let mut buf = [0; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(response.as_bytes());
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
        format!("http://127.0.0.1:{}", port)
    };

    let temp_dir = tempfile::tempdir().unwrap();
    let image_path = temp_dir.path().join("test_image2.png");
    std::fs::write(&image_path, b"fake image data").unwrap();
    let md_path = temp_dir.path().join("test_output2.md");

    let job = ImageJob {
        image_path: image_path.clone(),
        md_path: md_path.clone(),
    };

    let mut config = AppConfig::default();
    config.models.insert(
        "test".to_string(),
        LlmConfig {
            model: "test-vision".to_string(),
            api_key: "dummy".to_string(),
            api_url: mock_server,
            cost: None,
            use_case: vec!["vision".to_string()],
            ..Default::default()
        },
    );

    let (tx, _rx) = tokio::sync::broadcast::channel(16);
    let result = process_image(
        job,
        config,
        BackgroundEventSender::new(tx),
        &noop_producer(),
    )
    .await;

    assert!(result.is_err());
    assert!(result.unwrap_err().contains("API request failed"));
}

#[tokio::test]
async fn test_process_image_no_content() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mock_server = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = r#"{"choices": [{"message": {}}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        std::thread::spawn(move || {
            if let Some(mut stream) = listener.incoming().flatten().next() {
                use std::io::{Read, Write};
                let mut buf = [0; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(response.as_bytes());
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
        format!("http://127.0.0.1:{}", port)
    };

    let temp_dir = tempfile::tempdir().unwrap();
    let image_path = temp_dir.path().join("test_image3.png");
    std::fs::write(&image_path, b"fake image data").unwrap();
    let md_path = temp_dir.path().join("test_output3.md");

    let job = ImageJob {
        image_path: image_path.clone(),
        md_path: md_path.clone(),
    };

    let mut config = AppConfig::default();
    config.models.insert(
        "test".to_string(),
        LlmConfig {
            model: "test-vision".to_string(),
            api_key: "dummy".to_string(),
            api_url: mock_server,
            cost: None,
            use_case: vec!["vision".to_string()],
            ..Default::default()
        },
    );

    let (tx, _rx) = tokio::sync::broadcast::channel(16);
    let result = process_image(
        job,
        config,
        BackgroundEventSender::new(tx),
        &noop_producer(),
    )
    .await;

    assert!(result.is_err());
    assert!(result.unwrap_err().contains("No content in response"));
}

#[tokio::test]
async fn test_process_image_routes_chatgpt_oauth_through_llm_client() {
    use crate::config::LlmBackendKind;

    let temp_dir = tempfile::tempdir().unwrap();
    let image_path = temp_dir.path().join("oauth_image.png");
    std::fs::write(&image_path, b"fake image bytes").unwrap();
    let md_path = temp_dir.path().join("oauth_image.md");

    let job = ImageJob {
        image_path,
        md_path,
    };

    let mut config = AppConfig::default();
    config.models.insert(
        "chatgpt_vision".to_string(),
        LlmConfig {
            model: "gpt-5".to_string(),
            backend: LlmBackendKind::ChatGptOAuth,
            api_url: String::new(),
            api_key: String::new(),
            use_case: vec!["vision".to_string()],
            ..Default::default()
        },
    );

    let (tx, mut rx) = tokio::sync::broadcast::channel(16);
    let err = process_image_with_token_store_dir(
        job,
        config,
        BackgroundEventSender::new(tx),
        &noop_producer(),
        Some(temp_dir.path().to_path_buf()),
    )
    .await
    .expect_err("signed-out ChatGptOAuth vision request must fail with not-signed-in error");

    assert!(
        err.contains("API request failed"),
        "expected standard vision error prefix, got: {err}"
    );
    assert!(
        err.contains(crate::agent::strings::ERR_CHATGPT_NOT_SIGNED_IN),
        "vision_processor must route through wired ChatGptOAuth LLMClient transport, got: {err}"
    );

    // Ensure background log entries were emitted (analyzing + error).
    let mut log_count = 0;
    while rx.try_recv().is_ok() {
        log_count += 1;
    }
    assert!(
        log_count >= 2,
        "expected analyzing and error BackgroundLogEntry events, got {log_count}"
    );
}

#[tokio::test]
async fn test_process_image_sends_multimodal_payload_via_llm_client_without_tools() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "# Diagram\nClean description"}
            }]
        })))
        .mount(&server)
        .await;

    let temp_dir = tempfile::tempdir().unwrap();
    let image_path = temp_dir.path().join("diagram.webp");
    std::fs::write(&image_path, b"webp-bytes").unwrap();
    let md_path = temp_dir.path().join("diagram.md");

    let mut config = AppConfig {
        max_tokens: 2048,
        ..AppConfig::default()
    };
    config.models.insert(
        "expensive_vision".to_string(),
        LlmConfig {
            model: "expensive-vision".to_string(),
            api_url: "http://127.0.0.1:0".to_string(),
            api_key: "key".to_string(),
            cost: Some(99),
            use_case: vec!["vision".to_string()],
            ..Default::default()
        },
    );
    config.models.insert(
        "cheap_vision".to_string(),
        LlmConfig {
            model: "cheap-vision".to_string(),
            api_url: server.uri(),
            api_key: "vision-key".to_string(),
            cost: Some(1),
            use_case: vec!["vision".to_string()],
            ..Default::default()
        },
    );

    let (tx, _rx) = tokio::sync::broadcast::channel(16);
    process_image(
        ImageJob {
            image_path,
            md_path: md_path.clone(),
        },
        config,
        BackgroundEventSender::new(tx),
        &noop_producer(),
    )
    .await
    .expect("vision processing must succeed through LLMClient");

    assert_eq!(
        std::fs::read_to_string(&md_path).unwrap(),
        "# Diagram\nClean description"
    );

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let req_body: serde_json::Value = requests[0].body_json().unwrap();
    assert_eq!(req_body["model"], "cheap-vision");
    assert_eq!(req_body["max_tokens"], 2048);
    assert!(
        req_body.get("tools").is_none(),
        "vision request must omit tools field: {req_body}"
    );
    assert!(
        req_body.get("tool_choice").is_none(),
        "vision request must omit tool_choice field: {req_body}"
    );
    let url = req_body["messages"][0]["content"][1]["image_url"]["url"]
        .as_str()
        .unwrap();
    assert!(url.starts_with("data:image/webp;base64,"));
}

#[tokio::test]
async fn test_process_image_chatgpt_oauth_happy_path_writes_markdown_and_publishes_added_event() {
    use crate::agent::lib::llm_oauth::{LLM_TOKEN_STORE_FILE_NAME, OPENAI_CHATGPT_PROVIDER_KEY};
    use crate::agent::lib::oauth::{StoredToken, TokenStore};
    use crate::bus::events::file::FileChangedKind;
    use crate::config::LlmBackendKind;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .and(header("authorization", "Bearer vision-oauth-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "completed",
            "output": [{
                "type": "message",
                "role": "assistant",
                "content": [{"type": "output_text", "text": "# Vision via ChatGPT OAuth"}]
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let temp_dir = tempfile::tempdir().unwrap();
    let store = TokenStore::open_named(temp_dir.path(), LLM_TOKEN_STORE_FILE_NAME).unwrap();
    let future_exp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + 3600;
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        StoredToken {
            access_token: "vision-oauth-token".to_string(),
            token_type: "Bearer".to_string(),
            expires_at: Some(future_exp),
            refresh_token: Some("rt-vision".to_string()),
            scope: vec!["openid".to_string()],
            client_id: None,
            issuer: None,
        },
    );
    store.flush().unwrap();

    let image_path = temp_dir.path().join("chart.png");
    std::fs::write(&image_path, b"png-bytes").unwrap();
    let md_path = temp_dir.path().join("chart.md");

    let mut config = AppConfig::default();
    config.models.insert(
        "chatgpt_vision".to_string(),
        LlmConfig {
            model: "gpt-5".to_string(),
            backend: LlmBackendKind::ChatGptOAuth,
            api_url: format!("{}/v1/responses", server.uri()),
            api_key: String::new(),
            use_case: vec!["vision".to_string()],
            ..Default::default()
        },
    );

    let file_bus = Bus::new();
    let file_rx = file_bus.subscribe();
    let producer = FileEventProducer::new(file_bus);
    let (tx, _rx) = tokio::sync::broadcast::channel(16);

    process_image_with_token_store_dir(
        ImageJob {
            image_path,
            md_path: md_path.clone(),
        },
        config,
        BackgroundEventSender::new(tx),
        &producer,
        Some(temp_dir.path().to_path_buf()),
    )
    .await
    .expect("ChatGptOAuth vision request must succeed");

    assert_eq!(
        std::fs::read_to_string(&md_path).unwrap(),
        "# Vision via ChatGPT OAuth"
    );
    let event = file_rx.try_recv().expect("must publish FileChanged event");
    assert_eq!(event.kind, FileChangedKind::Added);
    assert!(
        event.files.iter().any(|entry| entry.path == md_path),
        "expected {md_path:?} in {:?}",
        event.files
    );

    let requests = server.received_requests().await.unwrap();
    let req_body: serde_json::Value = requests[0].body_json().unwrap();
    assert!(req_body.get("tools").is_none());
    assert_eq!(req_body["input"][0]["content"][0]["type"], "input_text");
    assert_eq!(req_body["input"][0]["content"][1]["type"], "input_image");
    assert!(
        req_body["input"][0]["content"][1]["image_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
}

#[tokio::test]
async fn test_process_image_default_token_store_dir_is_shielded_in_tests() {
    use crate::config::LlmBackendKind;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let temp_dir = tempfile::tempdir().unwrap();
    let image_path = temp_dir.path().join("shielded.png");
    std::fs::write(&image_path, b"png").unwrap();

    let mut config = AppConfig::default();
    config.models.insert(
        "chatgpt_vision".to_string(),
        LlmConfig {
            model: "gpt-5".to_string(),
            backend: LlmBackendKind::ChatGptOAuth,
            api_url: format!("{}/v1/responses", server.uri()),
            use_case: vec!["vision".to_string()],
            ..Default::default()
        },
    );

    let (tx, _rx) = tokio::sync::broadcast::channel(16);
    let err = process_image(
        ImageJob {
            image_path,
            md_path: temp_dir.path().join("shielded.md"),
        },
        config,
        BackgroundEventSender::new(tx),
        &noop_producer(),
    )
    .await
    .expect_err("default process_image under test must shield token_store_dir to None");
    assert!(err.contains(crate::agent::strings::ERR_CHATGPT_NOT_SIGNED_IN));
}
