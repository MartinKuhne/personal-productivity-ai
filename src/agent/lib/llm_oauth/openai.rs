//! OpenAI / ChatGPT subscription OAuth 2.0 + PKCE client.
//!
//! Drives the interactive loopback sign-in flow (`S256` PKCE + CSRF `state`),
//! persists tokens in an injected [`TokenStore`] (never hardcoding platform
//! user directories per `RUST-006` / `RUST-024`), refreshes tokens proactively
//! on expiry or reactively on HTTP 401, and never opens a browser during
//! background token retrieval.
//!
//! Unit tests live in the sibling `openai_tests.rs` sidecar.

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tokio::sync::Mutex as AsyncMutex;
use url::Url;

use crate::lib::oauth::{
    AuthorizationUrlInputs, BrowserOverride, LoopbackServer, OAuthError, OAuthErrorBody, PkcePair,
    State, StoredToken, TokenResponse, TokenStore, build_authorization_url_with_extra_params,
    open_browser, percent_encode, start_loopback,
};
use crate::strings::{
    ERR_CHATGPT_AUTH_EXPIRED, ERR_CHATGPT_NO_REFRESH_TOKEN, ERR_CHATGPT_RATE_LIMITED,
    ERR_CHATGPT_SIGN_IN_FAILED,
};

/// File name used for persisted LLM OAuth tokens under an injected config directory.
pub const LLM_TOKEN_STORE_FILE_NAME: &str = "llm-oauth-tokens.json";

/// Token store key for the OpenAI / ChatGPT subscription OAuth session.
pub const OPENAI_CHATGPT_PROVIDER_KEY: &str = "openai_chatgpt";

/// Default OpenAI OAuth authorization endpoint for ChatGPT subscription sign-in.
pub const DEFAULT_OPENAI_AUTH_ENDPOINT: &str = "https://auth.openai.com/api/accounts/authorize";

/// Default OpenAI OAuth token exchange and refresh endpoint.
pub const DEFAULT_OPENAI_TOKEN_ENDPOINT: &str = "https://auth.openai.com/api/accounts/oauth/token";

/// Default OpenAI dynamic agent OAuth `client_id`.
pub const DEFAULT_OPENAI_CLIENT_ID: &str = "dynamic_agent_client";

/// Default RFC 8707 `resource` URI requested for OpenAI API access.
pub const DEFAULT_OPENAI_RESOURCE: &str = "https://api.openai.com/v1";

/// Default human-readable agent name hint sent with `dynamic_agent_client`.
pub const DEFAULT_OPENAI_AGENT_NAME_HINT: &str = "FastMD";

/// Default OAuth scopes requested for ChatGPT subscription tokens.
pub const DEFAULT_OPENAI_SCOPES: &[&str] = &[
    "openid",
    "profile",
    "email",
    "offline_access",
    "resource.invoke",
    "chatgpt.tokens.use.direct",
];

/// `[NFR-004]` error code emitted when interactive ChatGPT sign-in fails.
pub const ERR_CODE_OAUTH_SIGN_IN_FAILED: &str = "LLM-OAUTH-4001";

/// `[NFR-004]` error code emitted when authorization code token exchange fails.
pub const ERR_CODE_OAUTH_TOKEN_EXCHANGE_FAILED: &str = "LLM-OAUTH-4002";

/// `[NFR-004]` error code emitted when access token refresh fails.
pub const ERR_CODE_OAUTH_REFRESH_FAILED: &str = "LLM-OAUTH-4003";

/// `[NFR-004]` error code emitted when a token is requested while signed out.
pub const ERR_CODE_OAUTH_NOT_SIGNED_IN: &str = "LLM-OAUTH-4004";

/// `[NFR-004]` error code emitted when persisting or clearing the token store fails.
pub const ERR_CODE_OAUTH_STORE_FAILED: &str = "LLM-OAUTH-4005";

/// Metadata key used in [`TokenStore`] to persist the stable host identifier URN.
const METADATA_KEY_HOST_ID: &str = "ext_agent_host_id";

/// Default HTTP request timeout for token exchange and refresh requests.
const DEFAULT_TOKEN_HTTP_TIMEOUT: Duration = Duration::from_secs(30);

/// Current authentication status for an OAuth-backed LLM provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlmAuthStatus {
    /// No stored OAuth session exists for this provider.
    SignedOut,
    /// A stored OAuth session exists for this provider.
    SignedIn {
        /// Epoch-second expiration timestamp of the cached access token, if known.
        expires_at: Option<i64>,
        /// Whether a refresh token is stored alongside the access token.
        has_refresh_token: bool,
    },
}

/// Configuration for [`ChatGptOAuthClient`].
#[derive(Clone)]
pub struct ChatGptOAuthConfig {
    /// OAuth 2.0 authorization endpoint URL.
    pub authorize_endpoint: String,
    /// OAuth 2.0 token endpoint URL.
    pub token_endpoint: String,
    /// OAuth `client_id` sent on authorization and token requests.
    pub client_id: String,
    /// RFC 8707 `resource` URI sent on authorization and token requests.
    pub resource: String,
    /// OAuth scopes requested during sign-in.
    pub scopes: Vec<String>,
    /// Human-readable application name sent as `agent_name_hint` when using
    /// [`DEFAULT_OPENAI_CLIENT_ID`].
    pub agent_name_hint: String,
    /// Optional explicit `ext_agent_host_id` value. When `None`, a stable
    /// `urn:uuid:<v4>` is generated and persisted in the [`TokenStore`].
    pub host_id: Option<String>,
    /// Optional timeout for waiting on the loopback redirect callback.
    pub timeout: Option<Duration>,
    /// Optional test seam overriding the loopback redirect server.
    pub loopback_override: Option<LoopbackServer>,
    /// Optional test seam overriding browser launch during sign-in.
    pub browser_override: Option<BrowserOverride>,
}

impl Default for ChatGptOAuthConfig {
    fn default() -> Self {
        Self {
            authorize_endpoint: DEFAULT_OPENAI_AUTH_ENDPOINT.to_owned(),
            token_endpoint: DEFAULT_OPENAI_TOKEN_ENDPOINT.to_owned(),
            client_id: DEFAULT_OPENAI_CLIENT_ID.to_owned(),
            resource: DEFAULT_OPENAI_RESOURCE.to_owned(),
            scopes: DEFAULT_OPENAI_SCOPES
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            agent_name_hint: DEFAULT_OPENAI_AGENT_NAME_HINT.to_owned(),
            host_id: None,
            timeout: None,
            loopback_override: None,
            browser_override: None,
        }
    }
}

impl fmt::Debug for ChatGptOAuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatGptOAuthConfig")
            .field("authorize_endpoint", &self.authorize_endpoint)
            .field("token_endpoint", &self.token_endpoint)
            .field("client_id", &self.client_id)
            .field("resource", &self.resource)
            .field("scopes", &self.scopes)
            .field("agent_name_hint", &self.agent_name_hint)
            .field("host_id", &self.host_id)
            .field("timeout", &self.timeout)
            .field("loopback_override", &self.loopback_override)
            .field(
                "browser_override",
                &self.browser_override.as_ref().map(|_| "<fn>"),
            )
            .finish()
    }
}

/// Async OAuth 2.0 + PKCE client for OpenAI / ChatGPT subscription access.
#[derive(Clone)]
pub struct ChatGptOAuthClient {
    store: Arc<TokenStore>,
    config: ChatGptOAuthConfig,
    http: reqwest::Client,
    refresh_lock: Arc<AsyncMutex<()>>,
}

impl fmt::Debug for ChatGptOAuthClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatGptOAuthClient")
            .field("store", &self.store)
            .field("config", &self.config)
            .finish()
    }
}

impl ChatGptOAuthClient {
    /// Open (or create) the LLM token store inside `dir` and build a client
    /// using `config`.
    ///
    /// Always persists under the caller-supplied `dir` (`RUST-006`, `RUST-024`).
    pub fn open_in_dir(dir: &Path, config: ChatGptOAuthConfig) -> Result<Self, OAuthError> {
        let store = TokenStore::open_named(dir, LLM_TOKEN_STORE_FILE_NAME).map_err(|err| {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_STORE_FAILED,
                error = %err,
                "failed to open LLM OAuth token store"
            );
            err
        })?;
        Ok(Self::with_store(Arc::new(store), config))
    }

    /// Build a client backed by an existing [`TokenStore`] (on-disk or in-memory).
    pub fn with_store(store: Arc<TokenStore>, config: ChatGptOAuthConfig) -> Self {
        let http = reqwest::Client::builder()
            .timeout(DEFAULT_TOKEN_HTTP_TIMEOUT)
            .build()
            .expect("reqwest::Client builder should not fail with default configuration");
        Self {
            store,
            config,
            http,
            refresh_lock: Arc::new(AsyncMutex::new(())),
        }
    }

    /// Run the interactive OAuth 2.0 + PKCE (`S256`) sign-in flow and persist
    /// the resulting token in the store under [`OPENAI_CHATGPT_PROVIDER_KEY`].
    pub async fn sign_in(&self) -> Result<StoredToken, OAuthError> {
        validate_endpoint_url(&self.config.authorize_endpoint, "authorization").map_err(|err| {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_SIGN_IN_FAILED,
                endpoint = %self.config.authorize_endpoint,
                error = %err,
                "invalid OpenAI authorization endpoint"
            );
            err
        })?;
        validate_endpoint_url(&self.config.token_endpoint, "token").map_err(|err| {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_TOKEN_EXCHANGE_FAILED,
                endpoint = %self.config.token_endpoint,
                error = %err,
                "invalid OpenAI token endpoint"
            );
            err
        })?;

        let pkce = PkcePair::generate();
        let state = State::generate();

        let server = match self.config.loopback_override.clone() {
            Some(s) => s,
            None => start_loopback(None, self.config.timeout).map_err(|err| {
                tracing::error!(
                    error_code = ERR_CODE_OAUTH_SIGN_IN_FAILED,
                    error = %err,
                    "failed to start loopback redirect server for ChatGPT OAuth"
                );
                err
            })?,
        };
        let redirect_uri = server.redirect_uri.clone();

        let scope_str = join_scopes(&self.config.scopes);
        let extra_owned = self.dynamic_client_extra_params()?;
        let extra_refs: Vec<(&str, &str)> = extra_owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let auth_url = build_authorization_url_with_extra_params(
            &AuthorizationUrlInputs {
                authorization_endpoint: &self.config.authorize_endpoint,
                client_id: &self.config.client_id,
                redirect_uri: &redirect_uri,
                state: state.as_str(),
                pkce: &pkce,
                scope: scope_str.as_deref(),
                resource: &self.config.resource,
            },
            &extra_refs,
        )
        .map_err(|err| {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_SIGN_IN_FAILED,
                error = %err,
                "failed to build ChatGPT OAuth authorization URL"
            );
            err
        })?;

        self.launch_browser(&auth_url).await;

        let callback_server = server.clone();
        let params = tokio::task::spawn_blocking(move || callback_server.wait_for_code())
            .await
            .map_err(|err| {
                let oauth_err = OAuthError::Internal(format!(
                    "{ERR_CHATGPT_SIGN_IN_FAILED} (callback task join error: {err})"
                ));
                tracing::error!(
                    error_code = ERR_CODE_OAUTH_SIGN_IN_FAILED,
                    error = %oauth_err,
                    "loopback callback wait task panicked"
                );
                oauth_err
            })?
            .map_err(|err| {
                tracing::error!(
                    error_code = ERR_CODE_OAUTH_SIGN_IN_FAILED,
                    error = %err,
                    "ChatGPT OAuth callback failed"
                );
                err
            })?;

        if params.state != state.as_str() {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_SIGN_IN_FAILED,
                provider = OPENAI_CHATGPT_PROVIDER_KEY,
                "ChatGPT OAuth state mismatch on redirect callback"
            );
            return Err(OAuthError::StateMismatch);
        }

        let token_response = self
            .exchange_code(&redirect_uri, &params.code, &pkce.verifier)
            .await?;

        let stored = StoredToken::from_response(
            &token_response,
            SystemTime::now(),
            Some(self.config.client_id.clone()),
            issuer_origin(&self.config.token_endpoint),
        );
        self.persist_token(stored.clone())?;
        Ok(stored)
    }

    /// Return a valid bearer access token for API calls.
    ///
    /// Returns the cached token when non-expired; proactively refreshes it if
    /// expired and a `refresh_token` is present. NEVER launches a browser —
    /// returns [`OAuthError::NotSignedIn`] when no session is stored.
    pub async fn get_valid_access_token(&self) -> Result<String, OAuthError> {
        let Some(token) = self.store.get(OPENAI_CHATGPT_PROVIDER_KEY) else {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_NOT_SIGNED_IN,
                provider = OPENAI_CHATGPT_PROVIDER_KEY,
                "requested ChatGPT access token while signed out"
            );
            return Err(OAuthError::NotSignedIn);
        };

        if !token.is_expired(SystemTime::now(), self.store.skew()) {
            return Ok(token.access_token);
        }

        let _guard = self.refresh_lock.lock().await;
        let Some(latest) = self.store.get(OPENAI_CHATGPT_PROVIDER_KEY) else {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_NOT_SIGNED_IN,
                provider = OPENAI_CHATGPT_PROVIDER_KEY,
                "ChatGPT OAuth token removed before refresh"
            );
            return Err(OAuthError::NotSignedIn);
        };
        if !latest.is_expired(SystemTime::now(), self.store.skew()) {
            return Ok(latest.access_token);
        }
        self.refresh_locked(&latest).await
    }

    /// Force-refresh the access token using the stored `refresh_token`
    /// (typically after an HTTP 401 from the API).
    ///
    /// Persists the updated token while preserving the prior `refresh_token`
    /// if the authorization server does not rotate it.
    pub async fn force_refresh_access_token(&self) -> Result<String, OAuthError> {
        let _guard = self.refresh_lock.lock().await;
        let Some(stored) = self.store.get(OPENAI_CHATGPT_PROVIDER_KEY) else {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_NOT_SIGNED_IN,
                provider = OPENAI_CHATGPT_PROVIDER_KEY,
                "cannot force-refresh ChatGPT access token while signed out"
            );
            return Err(OAuthError::NotSignedIn);
        };
        self.refresh_locked(&stored).await
    }

    /// Remove the stored ChatGPT OAuth token and persist the change to disk.
    pub fn sign_out(&self) -> Result<(), OAuthError> {
        self.store
            .remove(OPENAI_CHATGPT_PROVIDER_KEY)
            .map_err(|err| {
                tracing::error!(
                    error_code = ERR_CODE_OAUTH_STORE_FAILED,
                    provider = OPENAI_CHATGPT_PROVIDER_KEY,
                    error = %err,
                    "failed to remove ChatGPT OAuth token on sign-out"
                );
                err
            })
    }

    /// Returns `true` when a ChatGPT OAuth token is currently stored.
    pub fn is_signed_in(&self) -> bool {
        self.store.get(OPENAI_CHATGPT_PROVIDER_KEY).is_some()
    }

    /// Return the current [`LlmAuthStatus`] snapshot for UI and diagnostics.
    pub fn auth_status(&self) -> LlmAuthStatus {
        match self.store.get(OPENAI_CHATGPT_PROVIDER_KEY) {
            None => LlmAuthStatus::SignedOut,
            Some(token) => LlmAuthStatus::SignedIn {
                expires_at: token.expires_at,
                has_refresh_token: token.refresh_token.is_some(),
            },
        }
    }

    /// Build extra authorization URL parameters required by OpenAI's
    /// `dynamic_agent_client`.
    fn dynamic_client_extra_params(&self) -> Result<Vec<(String, String)>, OAuthError> {
        if self.config.client_id != DEFAULT_OPENAI_CLIENT_ID {
            return Ok(Vec::new());
        }
        let mut extras = Vec::with_capacity(2);
        if !self.config.agent_name_hint.trim().is_empty() {
            extras.push((
                "agent_name_hint".to_owned(),
                self.config.agent_name_hint.clone(),
            ));
        }
        let host_id = self.resolve_host_id()?;
        if !host_id.trim().is_empty() {
            extras.push(("ext_agent_host_id".to_owned(), host_id));
        }
        Ok(extras)
    }

    /// Resolve a stable `ext_agent_host_id` URN from explicit config or the
    /// persisted token store metadata.
    fn resolve_host_id(&self) -> Result<String, OAuthError> {
        if let Some(id) = &self.config.host_id
            && !id.trim().is_empty()
        {
            return Ok(id.clone());
        }
        self.store
            .get_or_create_metadata(METADATA_KEY_HOST_ID, || {
                format!("urn:uuid:{}", uuid::Uuid::new_v4())
            })
            .map_err(|err| {
                tracing::error!(
                    error_code = ERR_CODE_OAUTH_STORE_FAILED,
                    error = %err,
                    "failed to persist ext_agent_host_id metadata"
                );
                err
            })
    }

    /// Launch either the configured test seam or the OS browser on a blocking thread.
    async fn launch_browser(&self, auth_url: &str) {
        let url_owned = auth_url.to_owned();
        let browser_override = self.config.browser_override.clone();
        let result = tokio::task::spawn_blocking(move || match browser_override {
            Some(override_fn) => override_fn(&url_owned),
            None => open_browser(&url_owned),
        })
        .await;

        match result {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                tracing::warn!(
                    error = %err,
                    "failed to open browser for ChatGPT OAuth; waiting for manual callback"
                );
            }
            Err(join_err) => {
                tracing::warn!(
                    error = %join_err,
                    "browser launch task panicked during ChatGPT OAuth"
                );
            }
        }
    }

    /// Exchange an authorization code + PKCE verifier for a token response.
    async fn exchange_code(
        &self,
        redirect_uri: &str,
        code: &str,
        code_verifier: &str,
    ) -> Result<TokenResponse, OAuthError> {
        let mut form: Vec<(&str, &str)> = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", &self.config.client_id),
            ("code_verifier", code_verifier),
        ];
        if !self.config.resource.trim().is_empty() {
            form.push(("resource", &self.config.resource));
        }

        let token_response = self
            .send_token_request(
                &form,
                "authorization_code",
                ERR_CODE_OAUTH_TOKEN_EXCHANGE_FAILED,
            )
            .await?;

        if !token_response.is_bearer() {
            let err = OAuthError::Protocol(format!(
                "token endpoint returned token_type '{}', expected 'Bearer'",
                token_response.token_type
            ));
            tracing::error!(
                error_code = ERR_CODE_OAUTH_TOKEN_EXCHANGE_FAILED,
                token_type = %token_response.token_type,
                "token endpoint returned non-Bearer token"
            );
            return Err(err);
        }
        Ok(token_response)
    }

    /// Refresh an expired or rejected access token while holding `refresh_lock`.
    async fn refresh_locked(&self, stored: &StoredToken) -> Result<String, OAuthError> {
        let Some(refresh_token) = stored.refresh_token.as_deref() else {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_REFRESH_FAILED,
                provider = OPENAI_CHATGPT_PROVIDER_KEY,
                "cannot refresh ChatGPT OAuth token without refresh_token"
            );
            return Err(OAuthError::RefreshFailed(
                ERR_CHATGPT_NO_REFRESH_TOKEN.to_owned(),
            ));
        };

        validate_endpoint_url(&self.config.token_endpoint, "token").map_err(|err| {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_REFRESH_FAILED,
                endpoint = %self.config.token_endpoint,
                error = %err,
                "invalid OpenAI token endpoint during refresh"
            );
            err
        })?;

        let client_id = stored
            .client_id
            .as_deref()
            .unwrap_or(&self.config.client_id);
        let mut form: Vec<(&str, &str)> = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", client_id),
        ];
        if !self.config.resource.trim().is_empty() {
            form.push(("resource", &self.config.resource));
        }

        let token_response = self
            .send_token_request(&form, "refresh_token", ERR_CODE_OAUTH_REFRESH_FAILED)
            .await
            .map_err(|err| match err {
                OAuthError::OAuth { body, .. } => {
                    let detail = match &body.error_description {
                        Some(desc) => {
                            format!("{} ({}: {desc})", ERR_CHATGPT_AUTH_EXPIRED, body.error)
                        }
                        None => format!("{} ({})", ERR_CHATGPT_AUTH_EXPIRED, body.error),
                    };
                    OAuthError::RefreshFailed(detail)
                }
                other => other,
            })?;

        if !token_response.is_bearer() {
            let err = OAuthError::Protocol(format!(
                "refresh endpoint returned token_type '{}', expected 'Bearer'",
                token_response.token_type
            ));
            tracing::error!(
                error_code = ERR_CODE_OAUTH_REFRESH_FAILED,
                token_type = %token_response.token_type,
                "refresh endpoint returned non-Bearer token"
            );
            return Err(err);
        }

        let mut updated = StoredToken::from_response(
            &token_response,
            SystemTime::now(),
            Some(client_id.to_owned()),
            stored
                .issuer
                .clone()
                .or_else(|| issuer_origin(&self.config.token_endpoint)),
        );
        if updated.refresh_token.is_none() {
            updated.refresh_token = stored.refresh_token.clone();
        }
        if updated.scope.is_empty() {
            updated.scope = stored.scope.clone();
        }

        let access_token = updated.access_token.clone();
        self.persist_token(updated)?;
        Ok(access_token)
    }

    /// POST an `application/x-www-form-urlencoded` request to `token_endpoint`
    /// and parse the resulting [`TokenResponse`].
    async fn send_token_request(
        &self,
        form: &[(&str, &str)],
        grant: &str,
        error_code: &'static str,
    ) -> Result<TokenResponse, OAuthError> {
        let encoded_body = encode_form(form);
        let response = self
            .http
            .post(&self.config.token_endpoint)
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(encoded_body)
            .send()
            .await
            .map_err(|err| {
                tracing::error!(
                    error_code = error_code,
                    grant = grant,
                    error = %err,
                    "ChatGPT OAuth token endpoint transport failure"
                );
                OAuthError::Transport(format!("token request failed ({grant}): {err}"))
            })?;

        let status = response.status();
        let body_text = response.text().await.map_err(|err| {
            tracing::error!(
                error_code = error_code,
                grant = grant,
                status = status.as_u16(),
                error = %err,
                "failed to read ChatGPT OAuth token endpoint response body"
            );
            OAuthError::Transport(format!("token response read failed ({grant}): {err}"))
        })?;

        if status.as_u16() == 429 {
            tracing::error!(
                error_code = error_code,
                grant = grant,
                status = 429u16,
                "ChatGPT OAuth token endpoint rate limited"
            );
            return Err(OAuthError::Transport(format!(
                "{ERR_CHATGPT_RATE_LIMITED} (HTTP 429)"
            )));
        }

        if status.as_u16() >= 400 {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&body_text)
                && let Some(oauth_err) = OAuthErrorBody::from_json(&value)
            {
                tracing::error!(
                    error_code = error_code,
                    grant = grant,
                    status = status.as_u16(),
                    oauth_error = %oauth_err.error,
                    "ChatGPT OAuth token endpoint returned error envelope"
                );
                return Err(OAuthError::OAuth {
                    endpoint: "token",
                    body: oauth_err,
                });
            }
            tracing::error!(
                error_code = error_code,
                grant = grant,
                status = status.as_u16(),
                "ChatGPT OAuth token endpoint returned non-JSON HTTP error"
            );
            return Err(OAuthError::Transport(format!(
                "token endpoint returned HTTP {} during {grant}",
                status.as_u16()
            )));
        }

        let value: serde_json::Value = serde_json::from_str(&body_text).map_err(|err| {
            tracing::error!(
                error_code = error_code,
                grant = grant,
                error = %err,
                "ChatGPT OAuth token endpoint returned malformed JSON"
            );
            OAuthError::Protocol(format!("token response json parse error: {err}"))
        })?;

        if let Some(oauth_err) = OAuthErrorBody::from_json(&value) {
            tracing::error!(
                error_code = error_code,
                grant = grant,
                oauth_error = %oauth_err.error,
                "ChatGPT OAuth token endpoint returned error envelope with 2xx status"
            );
            return Err(OAuthError::OAuth {
                endpoint: "token",
                body: oauth_err,
            });
        }

        serde_json::from_value::<TokenResponse>(value).map_err(|err| {
            tracing::error!(
                error_code = error_code,
                grant = grant,
                error = %err,
                "ChatGPT OAuth token response had unexpected JSON shape"
            );
            OAuthError::Protocol(format!("token response shape error: {err}"))
        })
    }

    /// Store and flush a token under [`OPENAI_CHATGPT_PROVIDER_KEY`].
    fn persist_token(&self, token: StoredToken) -> Result<(), OAuthError> {
        self.store.put(OPENAI_CHATGPT_PROVIDER_KEY, token);
        self.store.flush().map_err(|err| {
            tracing::error!(
                error_code = ERR_CODE_OAUTH_STORE_FAILED,
                provider = OPENAI_CHATGPT_PROVIDER_KEY,
                error = %err,
                "failed to flush LLM OAuth token store"
            );
            err
        })
    }
}

/// Validate that an OAuth endpoint uses HTTPS or a local loopback address
/// (permitted for local tests).
fn validate_endpoint_url(url: &str, label: &str) -> Result<(), OAuthError> {
    if url.starts_with("https://")
        || url.starts_with("http://127.0.0.1:")
        || url.starts_with("http://localhost:")
    {
        Ok(())
    } else {
        Err(OAuthError::SpecViolation(format!(
            "{label} endpoint '{url}' must use https://"
        )))
    }
}

/// Join non-empty scopes with single spaces, returning `None` if empty.
fn join_scopes(scopes: &[String]) -> Option<String> {
    let filtered: Vec<&str> = scopes
        .iter()
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .collect();
    if filtered.is_empty() {
        None
    } else {
        Some(filtered.join(" "))
    }
}

/// Derive an issuer origin string (`scheme://host[:port]`) from an endpoint URL.
fn issuer_origin(endpoint: &str) -> Option<String> {
    let parsed = Url::parse(endpoint).ok()?;
    let host = parsed.host_str()?;
    match parsed.port() {
        Some(port) => Some(format!("{}://{host}:{port}", parsed.scheme())),
        None => Some(format!("{}://{host}", parsed.scheme())),
    }
}

/// Encode key/value pairs as `application/x-www-form-urlencoded`.
fn encode_form(form: &[(&str, &str)]) -> String {
    form.iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "openai_tests.rs"]
mod tests;
