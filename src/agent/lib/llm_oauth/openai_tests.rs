//! Unit and `wiremock` integration tests for [`ChatGptOAuthClient`]
//! (`agent::lib::llm_oauth::openai`).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::*;
use crate::lib::oauth::{TokenResponse, s256};

/// Build a blocking HTTP browser override that follows redirects from the
/// authorization URL to the local loopback server.
fn redirect_following_browser() -> BrowserOverride {
    Arc::new(|url: &str| -> Result<(), OAuthError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| OAuthError::Transport(format!("test browser client: {e}")))?;
        client
            .get(url)
            .send()
            .map_err(|e| OAuthError::Transport(format!("test browser GET: {e}")))?;
        Ok(())
    })
}

/// Build a [`ChatGptOAuthConfig`] wired against a `wiremock` [`MockServer`].
fn mock_config(server: &MockServer) -> ChatGptOAuthConfig {
    ChatGptOAuthConfig {
        authorize_endpoint: format!("{}/api/accounts/authorize", server.uri()),
        token_endpoint: format!("{}/api/accounts/oauth/token", server.uri()),
        timeout: Some(Duration::from_secs(5)),
        browser_override: Some(redirect_following_browser()),
        ..ChatGptOAuthConfig::default()
    }
}

/// Parse an `application/x-www-form-urlencoded` body into a map.
fn parse_form_body(body: &[u8]) -> HashMap<String, String> {
    url::form_urlencoded::parse(body)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

/// Mount an `/api/accounts/authorize` handler that 302-redirects to the
/// caller's `redirect_uri` with `code` and either the echoed `state` or an
/// overridden state value.
async fn mount_authorize_redirect(
    server: &MockServer,
    code: &'static str,
    state_override: Option<&'static str>,
) {
    Mock::given(method("GET"))
        .and(path("/api/accounts/authorize"))
        .respond_with(move |req: &Request| {
            let query: HashMap<String, String> = req
                .url
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            let redirect_uri = query
                .get("redirect_uri")
                .expect("authorize request must carry redirect_uri");
            let state = match state_override {
                Some(forced) => forced.to_owned(),
                None => query
                    .get("state")
                    .expect("authorize request must carry state")
                    .clone(),
            };
            let mut location = Url::parse(redirect_uri).expect("valid redirect_uri");
            location
                .query_pairs_mut()
                .append_pair("code", code)
                .append_pair("state", &state);
            ResponseTemplate::new(302).insert_header("Location", location.as_str())
        })
        .mount(server)
        .await;
}

/// Helper to create a [`StoredToken`] expiring at `now + offset_secs` (or
/// `now - abs(offset_secs)` when negative).
fn make_stored_token(
    access: &str,
    refresh: Option<&str>,
    offset_secs: i64,
    scopes: &[&str],
) -> StoredToken {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after unix epoch")
        .as_secs() as i64;
    StoredToken {
        access_token: access.to_owned(),
        token_type: "Bearer".to_owned(),
        expires_at: Some(now_secs + offset_secs),
        refresh_token: refresh.map(str::to_owned),
        scope: scopes.iter().map(|s| (*s).to_owned()).collect(),
        client_id: Some(DEFAULT_OPENAI_CLIENT_ID.to_owned()),
        issuer: Some("https://auth.openai.com".to_owned()),
    }
}

#[test]
fn default_config_and_constants_match_openai_spec() {
    assert_eq!(LLM_TOKEN_STORE_FILE_NAME, "llm-oauth-tokens.json");
    assert_eq!(OPENAI_CHATGPT_PROVIDER_KEY, "openai_chatgpt");
    assert_eq!(
        DEFAULT_OPENAI_AUTH_ENDPOINT,
        "https://auth.openai.com/api/accounts/authorize"
    );
    assert_eq!(
        DEFAULT_OPENAI_TOKEN_ENDPOINT,
        "https://auth.openai.com/api/accounts/oauth/token"
    );
    assert_eq!(DEFAULT_OPENAI_CLIENT_ID, "dynamic_agent_client");
    assert_eq!(DEFAULT_OPENAI_RESOURCE, "https://api.openai.com/v1");
    assert_eq!(DEFAULT_OPENAI_AGENT_NAME_HINT, "FastMD");
    assert_eq!(
        DEFAULT_OPENAI_SCOPES,
        &[
            "openid",
            "profile",
            "email",
            "offline_access",
            "resource.invoke",
            "chatgpt.tokens.use.direct",
        ]
    );

    let cfg = ChatGptOAuthConfig::default();
    assert_eq!(cfg.authorize_endpoint, DEFAULT_OPENAI_AUTH_ENDPOINT);
    assert_eq!(cfg.token_endpoint, DEFAULT_OPENAI_TOKEN_ENDPOINT);
    assert_eq!(cfg.client_id, DEFAULT_OPENAI_CLIENT_ID);
    assert_eq!(cfg.resource, DEFAULT_OPENAI_RESOURCE);
    assert_eq!(cfg.agent_name_hint, DEFAULT_OPENAI_AGENT_NAME_HINT);
    assert_eq!(cfg.scopes.len(), DEFAULT_OPENAI_SCOPES.len());
    assert!(cfg.host_id.is_none());
    assert!(cfg.timeout.is_none());
    assert!(cfg.loopback_override.is_none());
    assert!(cfg.browser_override.is_none());
}

#[test]
fn debug_impls_redact_tokens_and_secrets() {
    let store = Arc::new(TokenStore::in_memory());
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        make_stored_token(
            "super-secret-access-token",
            Some("super-secret-refresh-token"),
            3600,
            &["openid"],
        ),
    );
    let cfg = ChatGptOAuthConfig {
        browser_override: Some(Arc::new(|_| Ok(()))),
        ..ChatGptOAuthConfig::default()
    };
    let client = ChatGptOAuthClient::with_store(Arc::clone(&store), cfg.clone());

    let client_debug = format!("{client:?}");
    assert!(client_debug.contains("ChatGptOAuthClient"));
    assert!(!client_debug.contains("super-secret-access-token"));
    assert!(!client_debug.contains("super-secret-refresh-token"));

    let cfg_debug = format!("{cfg:?}");
    assert!(cfg_debug.contains("<fn>"));

    let token = store.get(OPENAI_CHATGPT_PROVIDER_KEY).expect("stored");
    let token_debug = format!("{token:?}");
    assert!(token_debug.contains("[REDACTED]"));
    assert!(!token_debug.contains("super-secret-access-token"));
    assert!(!token_debug.contains("super-secret-refresh-token"));

    let resp = TokenResponse {
        access_token: "raw-access-123".to_owned(),
        token_type: "Bearer".to_owned(),
        expires_in: Some(3600),
        refresh_token: Some("raw-refresh-456".to_owned()),
        scope: vec!["openid".to_owned()],
    };
    let resp_debug = format!("{resp:?}");
    assert!(resp_debug.contains("[REDACTED]"));
    assert!(!resp_debug.contains("raw-access-123"));
    assert!(!resp_debug.contains("raw-refresh-456"));
}

#[tokio::test]
async fn sign_in_happy_path_sends_pkce_dynamic_params_and_persists_token() {
    let server = MockServer::start().await;
    mount_authorize_redirect(&server, "auth-code-123", None).await;

    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "chatgpt-access-1",
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": "chatgpt-refresh-1",
            "scope": "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct"
        })))
        .mount(&server)
        .await;

    let store = Arc::new(TokenStore::in_memory());
    let client = ChatGptOAuthClient::with_store(Arc::clone(&store), mock_config(&server));
    assert!(!client.is_signed_in());
    assert_eq!(client.auth_status(), LlmAuthStatus::SignedOut);

    let stored = client.sign_in().await.expect("sign_in must succeed");
    assert_eq!(stored.access_token, "chatgpt-access-1");
    assert_eq!(stored.refresh_token.as_deref(), Some("chatgpt-refresh-1"));
    assert!(stored.expires_at.is_some());
    assert!(client.is_signed_in());
    assert_eq!(
        client.auth_status(),
        LlmAuthStatus::SignedIn {
            expires_at: stored.expires_at,
            has_refresh_token: true,
        }
    );

    // Inspect recorded HTTP requests to verify PKCE S256 and dynamic client parameters.
    let requests = server.received_requests().await.expect("received requests");
    let auth_req = requests
        .iter()
        .find(|r| r.url.path() == "/api/accounts/authorize")
        .expect("authorize request recorded");
    let auth_query: HashMap<String, String> = auth_req
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        auth_query.get("response_type").map(String::as_str),
        Some("code")
    );
    assert_eq!(
        auth_query.get("client_id").map(String::as_str),
        Some(DEFAULT_OPENAI_CLIENT_ID)
    );
    assert_eq!(
        auth_query.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert_eq!(
        auth_query.get("resource").map(String::as_str),
        Some(DEFAULT_OPENAI_RESOURCE)
    );
    assert_eq!(
        auth_query.get("agent_name_hint").map(String::as_str),
        Some(DEFAULT_OPENAI_AGENT_NAME_HINT)
    );
    let host_id = auth_query
        .get("ext_agent_host_id")
        .expect("dynamic_agent_client must send ext_agent_host_id");
    assert!(
        host_id.starts_with("urn:uuid:"),
        "expected urn:uuid:<v4>, got {host_id}"
    );
    assert_eq!(
        store.get_metadata("ext_agent_host_id").as_deref(),
        Some(host_id.as_str()),
        "host_id must be persisted in store metadata"
    );

    let token_req = requests
        .iter()
        .find(|r| r.url.path() == "/api/accounts/oauth/token")
        .expect("token request recorded");
    let form = parse_form_body(&token_req.body);
    assert_eq!(
        form.get("grant_type").map(String::as_str),
        Some("authorization_code")
    );
    assert_eq!(form.get("code").map(String::as_str), Some("auth-code-123"));
    assert_eq!(
        form.get("client_id").map(String::as_str),
        Some(DEFAULT_OPENAI_CLIENT_ID)
    );
    assert_eq!(
        form.get("resource").map(String::as_str),
        Some(DEFAULT_OPENAI_RESOURCE)
    );
    let verifier = form
        .get("code_verifier")
        .expect("token request must include code_verifier");
    let challenge = auth_query
        .get("code_challenge")
        .expect("authorize request must include code_challenge");
    assert_eq!(
        s256(verifier),
        *challenge,
        "S256(code_verifier) must match authorization code_challenge"
    );
}

#[tokio::test]
async fn sign_in_custom_client_id_omits_dynamic_agent_extra_params() {
    let server = MockServer::start().await;
    mount_authorize_redirect(&server, "custom-code", None).await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "custom-access",
            "token_type": "Bearer",
            "expires_in": 3600
        })))
        .mount(&server)
        .await;

    let mut cfg = mock_config(&server);
    cfg.client_id = "my_custom_client".to_owned();
    let client = ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), cfg);

    let stored = client.sign_in().await.expect("sign_in must succeed");
    assert_eq!(stored.client_id.as_deref(), Some("my_custom_client"));

    let requests = server.received_requests().await.expect("requests");
    let auth_req = requests
        .iter()
        .find(|r| r.url.path() == "/api/accounts/authorize")
        .expect("authorize request");
    let auth_query: HashMap<String, String> = auth_req
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert!(!auth_query.contains_key("agent_name_hint"));
    assert!(!auth_query.contains_key("ext_agent_host_id"));
}

#[tokio::test]
async fn sign_in_uses_explicit_host_id_when_configured() {
    let server = MockServer::start().await;
    mount_authorize_redirect(&server, "code-with-host", None).await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "access-explicit-host",
            "token_type": "Bearer",
            "expires_in": 3600
        })))
        .mount(&server)
        .await;

    let mut cfg = mock_config(&server);
    cfg.host_id = Some("urn:uuid:11111111-2222-4333-8444-555555555555".to_owned());
    let client = ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), cfg);

    client.sign_in().await.expect("sign_in must succeed");
    let requests = server.received_requests().await.expect("requests");
    let auth_req = requests
        .iter()
        .find(|r| r.url.path() == "/api/accounts/authorize")
        .expect("authorize request");
    let auth_query: HashMap<String, String> = auth_req
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        auth_query.get("ext_agent_host_id").map(String::as_str),
        Some("urn:uuid:11111111-2222-4333-8444-555555555555")
    );
}

#[tokio::test]
async fn sign_in_rejects_state_mismatch_without_persisting_token() {
    let server = MockServer::start().await;
    mount_authorize_redirect(&server, "code-xyz", Some("tampered-state")).await;

    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let client =
        ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), mock_config(&server));
    let err = client
        .sign_in()
        .await
        .expect_err("state mismatch must be rejected");
    assert!(
        matches!(err, OAuthError::StateMismatch),
        "expected StateMismatch, got {err:?}"
    );
    assert!(!client.is_signed_in());
}

#[tokio::test]
async fn sign_in_rejects_plain_http_non_loopback_endpoints() {
    let cfg = ChatGptOAuthConfig {
        authorize_endpoint: "http://auth.openai.com/api/accounts/authorize".to_owned(),
        ..ChatGptOAuthConfig::default()
    };
    let client = ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), cfg);
    let err = client.sign_in().await.expect_err("must reject plain http");
    assert!(
        matches!(err, OAuthError::SpecViolation(_)),
        "expected SpecViolation, got {err:?}"
    );

    let cfg2 = ChatGptOAuthConfig {
        token_endpoint: "http://auth.openai.com/api/accounts/oauth/token".to_owned(),
        ..ChatGptOAuthConfig::default()
    };
    let client2 = ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), cfg2);
    let err2 = client2
        .sign_in()
        .await
        .expect_err("must reject plain http token endpoint");
    assert!(
        matches!(err2, OAuthError::SpecViolation(_)),
        "expected SpecViolation, got {err2:?}"
    );
}

#[tokio::test]
async fn sign_in_callback_timeout_surfaces_timeout_error() {
    let server = MockServer::start().await;
    let mut cfg = mock_config(&server);
    cfg.timeout = Some(Duration::from_millis(80));
    cfg.browser_override = Some(Arc::new(|_url| Ok(())));
    let client = ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), cfg);

    let err = client.sign_in().await.expect_err("must time out");
    assert!(
        matches!(err, OAuthError::CallbackTimeout(_)),
        "expected CallbackTimeout, got {err:?}"
    );
}

#[tokio::test]
async fn sign_in_surfaces_token_endpoint_errors_rate_limits_and_protocol_failures() {
    // 1. Structured OAuth error envelope on 400
    {
        let server = MockServer::start().await;
        mount_authorize_redirect(&server, "bad-code", None).await;
        Mock::given(method("POST"))
            .and(path("/api/accounts/oauth/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant",
                "error_description": "authorization code expired"
            })))
            .mount(&server)
            .await;

        let client =
            ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), mock_config(&server));
        match client.sign_in().await.expect_err("must fail") {
            OAuthError::OAuth { endpoint, body } => {
                assert_eq!(endpoint, "token");
                assert_eq!(body.error, "invalid_grant");
                assert_eq!(
                    body.error_description.as_deref(),
                    Some("authorization code expired")
                );
            }
            other => panic!("expected OAuthError::OAuth, got {other:?}"),
        }
    }

    // 2. HTTP 429 rate limit
    {
        let server = MockServer::start().await;
        mount_authorize_redirect(&server, "code-429", None).await;
        Mock::given(method("POST"))
            .and(path("/api/accounts/oauth/token"))
            .respond_with(ResponseTemplate::new(429).set_body_string("slow down"))
            .mount(&server)
            .await;

        let client =
            ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), mock_config(&server));
        let err = client.sign_in().await.expect_err("must fail on 429");
        assert!(matches!(err, OAuthError::Transport(_)), "got {err:?}");
        assert!(
            err.to_string().contains(ERR_CHATGPT_RATE_LIMITED),
            "429 error should carry catalogued message: {err}"
        );
    }

    // 3. Non-Bearer token_type rejected
    {
        let server = MockServer::start().await;
        mount_authorize_redirect(&server, "code-mac", None).await;
        Mock::given(method("POST"))
            .and(path("/api/accounts/oauth/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "tok",
                "token_type": "MAC",
                "expires_in": 3600
            })))
            .mount(&server)
            .await;

        let client =
            ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), mock_config(&server));
        let err = client
            .sign_in()
            .await
            .expect_err("non-Bearer must be rejected");
        assert!(matches!(err, OAuthError::Protocol(_)), "got {err:?}");
    }

    // 4. Malformed JSON response
    {
        let server = MockServer::start().await;
        mount_authorize_redirect(&server, "code-bad-json", None).await;
        Mock::given(method("POST"))
            .and(path("/api/accounts/oauth/token"))
            .respond_with(ResponseTemplate::new(200).set_body_string("{not-json"))
            .mount(&server)
            .await;

        let client =
            ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), mock_config(&server));
        let err = client.sign_in().await.expect_err("malformed json");
        assert!(matches!(err, OAuthError::Protocol(_)), "got {err:?}");
    }
}

#[tokio::test]
async fn get_valid_access_token_returns_cached_fresh_token_without_network() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let store = Arc::new(TokenStore::in_memory());
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        make_stored_token("cached-valid-token", Some("rt-1"), 3600, &["openid"]),
    );
    let client = ChatGptOAuthClient::with_store(store, mock_config(&server));

    let token = client
        .get_valid_access_token()
        .await
        .expect("cached token must be returned");
    assert_eq!(token, "cached-valid-token");
}

#[tokio::test]
async fn get_valid_access_token_when_signed_out_returns_not_signed_in_and_never_opens_browser() {
    let server = MockServer::start().await;
    let browser_called = Arc::new(AtomicBool::new(false));
    let browser_called_flag = Arc::clone(&browser_called);

    let mut cfg = mock_config(&server);
    cfg.browser_override = Some(Arc::new(move |_url| {
        browser_called_flag.store(true, Ordering::SeqCst);
        Ok(())
    }));
    let client = ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), cfg);

    let err = client
        .get_valid_access_token()
        .await
        .expect_err("signed out must return NotSignedIn");
    assert!(
        matches!(err, OAuthError::NotSignedIn),
        "expected NotSignedIn, got {err:?}"
    );
    assert!(
        !browser_called.load(Ordering::SeqCst),
        "get_valid_access_token must never open a browser"
    );
}

#[tokio::test]
async fn get_valid_access_token_proactively_refreshes_expired_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "refreshed-access-2",
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": "rotated-refresh-2",
            "scope": "openid offline_access"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(TokenStore::in_memory());
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        make_stored_token("expired-access-1", Some("old-refresh-1"), -60, &["openid"]),
    );
    let client = ChatGptOAuthClient::with_store(Arc::clone(&store), mock_config(&server));

    let token = client
        .get_valid_access_token()
        .await
        .expect("proactive refresh must succeed");
    assert_eq!(token, "refreshed-access-2");

    let persisted = store
        .get(OPENAI_CHATGPT_PROVIDER_KEY)
        .expect("refreshed token persisted");
    assert_eq!(persisted.access_token, "refreshed-access-2");
    assert_eq!(
        persisted.refresh_token.as_deref(),
        Some("rotated-refresh-2")
    );

    let requests = server.received_requests().await.expect("requests");
    assert_eq!(requests.len(), 1);
    let form = parse_form_body(&requests[0].body);
    assert_eq!(
        form.get("grant_type").map(String::as_str),
        Some("refresh_token")
    );
    assert_eq!(
        form.get("refresh_token").map(String::as_str),
        Some("old-refresh-1")
    );
    assert_eq!(
        form.get("client_id").map(String::as_str),
        Some(DEFAULT_OPENAI_CLIENT_ID)
    );
}

#[tokio::test]
async fn get_valid_access_token_expired_without_refresh_token_returns_refresh_failed() {
    let server = MockServer::start().await;
    let store = Arc::new(TokenStore::in_memory());
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        make_stored_token("expired-no-rt", None, -120, &["openid"]),
    );
    let client = ChatGptOAuthClient::with_store(store, mock_config(&server));

    let err = client
        .get_valid_access_token()
        .await
        .expect_err("cannot refresh without refresh_token");
    assert!(matches!(err, OAuthError::RefreshFailed(_)), "got {err:?}");
    assert!(
        err.to_string().contains(ERR_CHATGPT_NO_REFRESH_TOKEN),
        "unexpected error message: {err}"
    );
}

#[tokio::test]
async fn force_refresh_preserves_old_refresh_token_when_server_omits_rotation() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "forced-access-new",
            "token_type": "Bearer",
            "expires_in": 1800
        })))
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(TokenStore::in_memory());
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        make_stored_token(
            "still-fresh-but-401",
            Some("sticky-refresh-token"),
            3600,
            &["openid", "offline_access"],
        ),
    );
    let client = ChatGptOAuthClient::with_store(Arc::clone(&store), mock_config(&server));

    let token = client
        .force_refresh_access_token()
        .await
        .expect("force refresh must succeed");
    assert_eq!(token, "forced-access-new");

    let persisted = store
        .get(OPENAI_CHATGPT_PROVIDER_KEY)
        .expect("updated token persisted");
    assert_eq!(persisted.access_token, "forced-access-new");
    assert_eq!(
        persisted.refresh_token.as_deref(),
        Some("sticky-refresh-token"),
        "existing refresh_token must be preserved when server omits a rotated one"
    );
    assert_eq!(
        persisted.scope,
        vec!["openid".to_owned(), "offline_access".to_owned()],
        "existing scopes must be preserved when server omits scope on refresh"
    );
}

#[tokio::test]
async fn force_refresh_maps_invalid_grant_to_refresh_failed_and_signed_out_to_not_signed_in() {
    let server = MockServer::start().await;
    let empty_client =
        ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), mock_config(&server));
    assert!(matches!(
        empty_client.force_refresh_access_token().await,
        Err(OAuthError::NotSignedIn)
    ));

    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error": "invalid_grant",
            "error_description": "refresh token revoked"
        })))
        .mount(&server)
        .await;

    let store = Arc::new(TokenStore::in_memory());
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        make_stored_token("tok", Some("revoked-rt"), 3600, &["openid"]),
    );
    let client = ChatGptOAuthClient::with_store(store, mock_config(&server));
    let err = client
        .force_refresh_access_token()
        .await
        .expect_err("revoked refresh token must fail");
    assert!(matches!(err, OAuthError::RefreshFailed(_)), "got {err:?}");
    let msg = err.to_string();
    assert!(msg.contains(ERR_CHATGPT_AUTH_EXPIRED), "got: {msg}");
    assert!(msg.contains("invalid_grant"), "got: {msg}");
}

#[tokio::test]
async fn tempdir_persistence_survives_reload_and_sign_out_clears_disk() {
    let temp = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    mount_authorize_redirect(&server, "persist-code", None).await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "persisted-access-token",
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": "persisted-refresh-token",
            "scope": "openid offline_access"
        })))
        .expect(1)
        .mount(&server)
        .await;

    {
        let client = ChatGptOAuthClient::open_in_dir(temp.path(), mock_config(&server))
            .expect("open_in_dir");
        client.sign_in().await.expect("sign_in");
        assert!(temp.path().join(LLM_TOKEN_STORE_FILE_NAME).exists());
    }

    // Reopen from disk in a fresh client instance.
    let reloaded =
        ChatGptOAuthClient::open_in_dir(temp.path(), mock_config(&server)).expect("reopen");
    assert!(reloaded.is_signed_in());
    assert!(matches!(
        reloaded.auth_status(),
        LlmAuthStatus::SignedIn {
            expires_at: Some(_),
            has_refresh_token: true
        }
    ));
    assert_eq!(
        reloaded
            .get_valid_access_token()
            .await
            .expect("reloaded token must be valid"),
        "persisted-access-token"
    );

    // Sign out and verify the cleared state persists across another reload.
    reloaded.sign_out().expect("sign_out");
    assert!(!reloaded.is_signed_in());
    assert_eq!(reloaded.auth_status(), LlmAuthStatus::SignedOut);
    drop(reloaded);

    let after_sign_out =
        ChatGptOAuthClient::open_in_dir(temp.path(), mock_config(&server)).expect("reopen 2");
    assert!(!after_sign_out.is_signed_in());
    assert_eq!(after_sign_out.auth_status(), LlmAuthStatus::SignedOut);
    assert!(matches!(
        after_sign_out.get_valid_access_token().await,
        Err(OAuthError::NotSignedIn)
    ));
}

#[tokio::test]
async fn concurrent_get_valid_access_token_coalesces_refresh_requests() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(50))
                .set_body_json(serde_json::json!({
                    "access_token": "coalesced-access",
                    "token_type": "Bearer",
                    "expires_in": 3600,
                    "refresh_token": "coalesced-refresh"
                })),
        )
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(TokenStore::in_memory());
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        make_stored_token("expired-token", Some("rt-shared"), -30, &["openid"]),
    );
    let client = ChatGptOAuthClient::with_store(store, mock_config(&server));

    let (r1, r2) = tokio::join!(
        client.get_valid_access_token(),
        client.get_valid_access_token()
    );
    assert_eq!(r1.expect("first caller"), "coalesced-access");
    assert_eq!(r2.expect("second caller"), "coalesced-access");
}

#[tokio::test]
async fn shared_in_dir_caches_client_per_canonical_dir_and_propagates_sign_out() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let cfg = ChatGptOAuthConfig::default();
    let c1 = ChatGptOAuthClient::shared_in_dir(temp.path(), cfg.clone()).expect("shared 1");
    let c2 = ChatGptOAuthClient::shared_in_dir(temp.path(), cfg.clone()).expect("shared 2");
    assert!(
        Arc::ptr_eq(&c1, &c2),
        "shared_in_dir must return the same Arc for identical (dir, config)"
    );

    c1.store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        make_stored_token("tok-shared", Some("rt-shared"), 3600, &["openid"]),
    );
    assert!(c2.is_signed_in());
    c2.sign_out().expect("sign out through second handle");
    assert!(
        !c1.is_signed_in(),
        "sign_out on one shared handle must immediately update sibling handles"
    );

    let cfg_with_override = ChatGptOAuthConfig {
        browser_override: Some(Arc::new(|_| Ok(()))),
        ..cfg
    };
    let uncached =
        ChatGptOAuthClient::shared_in_dir(temp.path(), cfg_with_override).expect("uncached");
    assert!(
        !Arc::ptr_eq(&c1, &uncached),
        "configs carrying browser_override must bypass the shared cache"
    );
}

#[tokio::test]
async fn sign_in_persists_issued_dynamic_client_id_and_reuses_it_without_agent_name_hint() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/accounts/authorize"))
        .respond_with(|req: &Request| {
            let query: HashMap<String, String> = req
                .url
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            let redirect_uri = query.get("redirect_uri").expect("redirect_uri");
            let state = query.get("state").expect("state");
            let mut location = Url::parse(redirect_uri).expect("valid redirect_uri");
            location
                .query_pairs_mut()
                .append_pair("code", "code-dyn")
                .append_pair("state", state)
                .append_pair("client_id", "oaiapp_issued_123");
            ResponseTemplate::new(302).insert_header("Location", location.as_str())
        })
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "dyn-access-1",
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": "dyn-refresh-1"
        })))
        .mount(&server)
        .await;

    let temp = tempfile::TempDir::new().expect("temp dir");
    let client = ChatGptOAuthClient::open_in_dir(temp.path(), mock_config(&server)).expect("open");

    let first = client.sign_in().await.expect("first sign-in");
    assert_eq!(first.client_id.as_deref(), Some("oaiapp_issued_123"));
    assert_eq!(
        client
            .store
            .get_metadata(METADATA_KEY_ISSUED_CLIENT_ID)
            .as_deref(),
        Some("oaiapp_issued_123")
    );

    client.sign_out().expect("sign out");
    let second = client.sign_in().await.expect("second sign-in");
    assert_eq!(second.client_id.as_deref(), Some("oaiapp_issued_123"));

    let requests = server.received_requests().await.expect("received requests");
    let auth_reqs: Vec<_> = requests
        .iter()
        .filter(|r| r.url.path() == "/api/accounts/authorize")
        .collect();
    assert_eq!(auth_reqs.len(), 2);

    let q1: HashMap<String, String> = auth_reqs[0]
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        q1.get("client_id").map(String::as_str),
        Some(DEFAULT_OPENAI_CLIENT_ID)
    );
    assert_eq!(
        q1.get("agent_name_hint").map(String::as_str),
        Some(DEFAULT_OPENAI_AGENT_NAME_HINT)
    );
    assert!(q1.contains_key("ext_agent_host_id"));

    let q2: HashMap<String, String> = auth_reqs[1]
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        q2.get("client_id").map(String::as_str),
        Some("oaiapp_issued_123")
    );
    assert!(
        !q2.contains_key("agent_name_hint"),
        "re-login with an issued client_id must omit agent_name_hint"
    );
    assert!(q2.contains_key("ext_agent_host_id"));

    let token_reqs: Vec<_> = requests
        .iter()
        .filter(|r| r.url.path() == "/api/accounts/oauth/token")
        .collect();
    assert_eq!(token_reqs.len(), 2);
    for req in token_reqs {
        let form = parse_form_body(&req.body);
        assert_eq!(
            form.get("client_id").map(String::as_str),
            Some("oaiapp_issued_123")
        );
    }
}

#[tokio::test]
async fn force_refresh_access_token_if_unchanged_coalesces_already_rotated_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "fresh-after-match",
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": "rt-new"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(TokenStore::in_memory());
    store.put(
        OPENAI_CHATGPT_PROVIDER_KEY,
        make_stored_token("already-rotated", Some("rt-1"), 3600, &["openid"]),
    );
    let client = ChatGptOAuthClient::with_store(store, mock_config(&server));

    // When another caller already rotated past `stale-rejected`, no network call fires.
    let coalesced = client
        .force_refresh_access_token_if_unchanged("stale-rejected")
        .await
        .expect("must return already-rotated token");
    assert_eq!(coalesced, "already-rotated");
    assert_eq!(
        server.received_requests().await.expect("requests").len(),
        0,
        "coalesced 401 caller must not issue a duplicate refresh"
    );

    // When the stored token still matches the rejected token, refresh runs once.
    let refreshed = client
        .force_refresh_access_token_if_unchanged("already-rotated")
        .await
        .expect("must refresh matching rejected token");
    assert_eq!(refreshed, "fresh-after-match");
}

#[tokio::test]
async fn refresh_invalid_grant_removes_dead_session_from_disk_while_transient_error_keeps_it() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(503).set_body_string("temporarily unavailable"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error": "invalid_grant",
            "error_description": "Refresh token revoked"
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let temp = tempfile::TempDir::new().expect("temp dir");
    let client = ChatGptOAuthClient::open_in_dir(temp.path(), mock_config(&server)).expect("open");
    client
        .persist_token(make_stored_token(
            "expired-tok",
            Some("rt-dead"),
            -60,
            &["openid"],
        ))
        .expect("seed token");

    // 1. Transient 503 fails refresh but preserves the stored session.
    let transient = client.get_valid_access_token().await;
    assert!(transient.is_err());
    assert!(
        client.is_signed_in(),
        "transient server error must not erase session"
    );

    // 2. Permanent `invalid_grant` removes the dead session from memory and disk.
    let revoked = client.get_valid_access_token().await;
    assert!(matches!(revoked, Err(OAuthError::RefreshFailed(_))));
    assert!(
        !client.is_signed_in(),
        "invalid_grant must clear dead session so UI offers Sign In again"
    );
    let reopened =
        ChatGptOAuthClient::open_in_dir(temp.path(), mock_config(&server)).expect("reopen");
    assert!(!reopened.is_signed_in());
}

#[tokio::test]
async fn sign_in_surfaces_authorization_denied_and_survives_browser_launch_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/accounts/authorize"))
        .respond_with(|req: &Request| {
            let query: HashMap<String, String> = req
                .url
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            let redirect_uri = query.get("redirect_uri").expect("redirect_uri");
            let mut location = Url::parse(redirect_uri).expect("valid redirect_uri");
            location
                .query_pairs_mut()
                .append_pair("error", "access_denied")
                .append_pair("error_description", "User declined consent");
            ResponseTemplate::new(302).insert_header("Location", location.as_str())
        })
        .mount(&server)
        .await;

    let store = Arc::new(TokenStore::in_memory());
    let client = ChatGptOAuthClient::with_store(store, mock_config(&server));
    let err = client
        .sign_in()
        .await
        .expect_err("denied consent must fail");
    assert!(
        matches!(err, OAuthError::AuthorizationDenied(_)),
        "got {err:?}"
    );
    assert!(!client.is_signed_in());

    // Best-effort browser launch: even when browser_override returns Err, hitting the
    // callback still completes sign-in.
    let ok_server = MockServer::start().await;
    mount_authorize_redirect(&ok_server, "manual-code", None).await;
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "manual-access",
            "token_type": "Bearer",
            "expires_in": 3600
        })))
        .mount(&ok_server)
        .await;

    let mut cfg = mock_config(&ok_server);
    cfg.browser_override = Some(Arc::new(|url: &str| {
        let _ = redirect_following_browser()(url);
        Err(OAuthError::Transport(
            "simulated browser launch warning".to_owned(),
        ))
    }));
    let ok_client = ChatGptOAuthClient::with_store(Arc::new(TokenStore::in_memory()), cfg);
    let stored = ok_client
        .sign_in()
        .await
        .expect("best-effort browser warning must not abort valid callback");
    assert_eq!(stored.access_token, "manual-access");
}
