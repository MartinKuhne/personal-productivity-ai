//! LLM HTTP client — builds requests, streams responses, parses tool calls, and extracts token-usage blocks from OpenAI/Anthropic APIs.
//!
//! Transport uses `async-openai` (with the `byot` feature for raw-JSON request/response
//! round-trips, preserving non-standard fields such as `reasoning_content`).
//! The agent loop remains synchronous: each `chat_completion` call drives the async
//! client on a process-wide tokio runtime via `std::sync::OnceLock<Runtime>`.
//! Unit tests live in the sibling `llm_client_tests.rs` sidecar.

use crate::config::{AgentConfig, LlmBackendKind, LlmConfig};
use crate::error::AgentError;
use crate::events::TokenUsageInfo;
use crate::lib::llm_oauth::{ChatGptOAuthClient, ChatGptOAuthConfig};
use crate::lib::oauth::OAuthError;
use crate::llm::responses_api::{
    DEFAULT_OPENAI_RESPONSES_URL, build_responses_request, send_responses_request,
};
use crate::strings::{
    ERR_CHATGPT_AUTH_EXPIRED, ERR_CHATGPT_NOT_SIGNED_IN, ERR_CHATGPT_RATE_LIMITED,
};
use async_openai::{Client, config::OpenAIConfig, error::OpenAIError};
use std::future::Future;
use std::path::{Path, PathBuf};

/// Placeholder standing in for credentials in `Debug` output ([NFR-009]).
const REDACTED: &str = "[REDACTED]";

/// Default placeholder API key shipped in example configurations.
const PLACEHOLDER_API_KEY: &str = "your-api-key-here";

/// `[NFR-004]` error code emitted when a ChatGPT OAuth request has no configured token store directory.
pub const ERR_CODE_CHATGPT_STORE_MISSING: &str = "LLM-CLIENT-4001";

/// `[NFR-004]` error code emitted when opening the token store or fetching a ChatGPT OAuth access token fails.
pub const ERR_CODE_CHATGPT_AUTH_FAILED: &str = "LLM-CLIENT-4002";

/// `[NFR-004]` error code emitted when reactive refresh or post-refresh retry fails with HTTP 401.
pub const ERR_CODE_CHATGPT_AUTH_EXPIRED: &str = "LLM-CLIENT-4003";

/// `[NFR-004]` error code emitted when the ChatGPT Responses API returns HTTP 429 rate limiting.
pub const ERR_CODE_CHATGPT_RATE_LIMITED: &str = "LLM-CLIENT-4004";

/// `[NFR-004]` error code emitted when an OpenAI-compatible HTTP completion request fails.
pub const ERR_CODE_OPENAI_HTTP: &str = "LLM-CLIENT-4005";

/// `[NFR-004]` error code emitted when an OpenAI-compatible completion response fails JSON parsing.
pub const ERR_CODE_OPENAI_PARSE: &str = "LLM-CLIENT-4006";

/// `[NFR-004]` error code emitted on LLM transport, HTTP client build, or worker thread failure.
pub const ERR_CODE_OPENAI_TRANSPORT: &str = "LLM-CLIENT-4007";

/// Parse an OpenAI- or Anthropic-shaped `usage` JSON object into [`TokenUsageInfo`].
pub fn parse_usage_block(usage: &serde_json::Value) -> Option<TokenUsageInfo> {
    let prompt_tokens = usage
        .get("prompt_tokens")
        .and_then(|v| v.as_u64())
        .or_else(|| usage.get("input_tokens").and_then(|v| v.as_u64()));
    let completion_tokens = usage
        .get("completion_tokens")
        .and_then(|v| v.as_u64())
        .or_else(|| usage.get("output_tokens").and_then(|v| v.as_u64()));
    let total_tokens = usage.get("total_tokens").and_then(|v| v.as_u64());

    if prompt_tokens.is_none() && completion_tokens.is_none() && total_tokens.is_none() {
        return None;
    }

    let cached_tokens = usage
        .get("prompt_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(|v| v.as_u64());
    let reasoning_tokens = usage
        .get("completion_tokens_details")
        .and_then(|d| d.get("reasoning_tokens"))
        .and_then(|v| v.as_u64());

    Some(TokenUsageInfo {
        prompt_tokens: prompt_tokens.unwrap_or(0),
        completion_tokens: completion_tokens.unwrap_or(0),
        total_tokens: total_tokens.unwrap_or_else(|| {
            prompt_tokens
                .unwrap_or(0)
                .saturating_add(completion_tokens.unwrap_or(0))
        }),
        cached_tokens,
        reasoning_tokens,
    })
}

static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();

fn get_runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Runtime::new().expect("Failed to create tokio runtime for LLMClient")
    })
}

/// Concrete transport and authentication mechanism used by [`LLMClient`].
#[derive(Clone, PartialEq, Eq)]
pub enum LlmTransport {
    /// OpenAI-compatible `/chat/completions` endpoint authenticated with a static bearer key.
    OpenAiChatCompletions {
        /// Base API URL (e.g. `https://openrouter.ai/api/v1`).
        api_url: String,
        /// Static bearer API key (redacted in logs).
        api_key: String,
    },
    /// ChatGPT subscription OAuth + Responses API transport.
    ChatGptOAuth {
        /// Responses API endpoint override; empty means default ChatGPT Responses URL.
        endpoint_url: Option<String>,
        /// Optional custom OAuth client ID override.
        oauth_client_id: Option<String>,
        /// Directory where the OAuth token store lives (derived from config path; never hardcoded `%APPDATA%`).
        token_store_dir: Option<PathBuf>,
    },
}

impl std::fmt::Debug for LlmTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OpenAiChatCompletions { api_url, .. } => f
                .debug_struct("OpenAiChatCompletions")
                .field("api_url", &crate::lib::oauth::sanitize_url_for_log(api_url))
                .field("api_key", &REDACTED)
                .finish(),
            Self::ChatGptOAuth {
                endpoint_url,
                oauth_client_id,
                token_store_dir,
            } => f
                .debug_struct("ChatGptOAuth")
                .field(
                    "endpoint_url",
                    &endpoint_url
                        .as_deref()
                        .map(crate::lib::oauth::sanitize_url_for_log),
                )
                .field("oauth_client_id", oauth_client_id)
                .field("token_store_dir", token_store_dir)
                .finish(),
        }
    }
}

/// Unified LLM completion client supporting OpenAI-compatible and ChatGPT OAuth backends.
#[derive(Clone, Debug)]
pub struct LLMClient {
    transport: LlmTransport,
    model_name: String,
    max_tokens: u32,
    oauth_token_endpoint: Option<String>,
}

/// Merge leading consecutive `role=system` messages into a single message.
///
/// Strict chat templates (llama.cpp / Ollama / vLLM) reject requests with
/// more than one `system` message or a `system` message past index 0 with
/// `chat template rejected the request: System message must be at the
/// beginning`. This is a send-time safety net for histories assembled
/// before the single-system fix (or by other submitters): the leading run
/// of `system` blocks is joined with a blank line, later messages are left
/// untouched.
pub(crate) fn merge_leading_system_messages(
    messages: &[serde_json::Value],
) -> Vec<serde_json::Value> {
    let leading = messages
        .iter()
        .take_while(|m| m.get("role").and_then(|r| r.as_str()) == Some("system"))
        .count();
    if leading <= 1 {
        return messages.to_vec();
    }
    let mut merged = String::new();
    for m in &messages[..leading] {
        if let Some(content) = m.get("content").and_then(|c| c.as_str()) {
            if !merged.is_empty() {
                merged.push_str("\n\n");
            }
            merged.push_str(content);
        }
    }
    let mut out = Vec::with_capacity(messages.len() - leading + 1);
    out.push(serde_json::json!({"role": "system", "content": merged}));
    out.extend_from_slice(&messages[leading..]);
    out
}

impl LLMClient {
    /// Construct an `LLMClient` directly from an [`LlmConfig`] entry.
    pub fn from_llm_config(
        model_cfg: &LlmConfig,
        max_tokens: u32,
        token_store_dir: Option<PathBuf>,
    ) -> Self {
        let transport = match model_cfg.backend {
            LlmBackendKind::OpenAiCompatible => LlmTransport::OpenAiChatCompletions {
                api_url: model_cfg.api_url.clone(),
                api_key: model_cfg.api_key.clone(),
            },
            LlmBackendKind::ChatGptOAuth => {
                let trimmed_url = model_cfg.api_url.trim().trim_matches('"').trim();
                let endpoint_url = if trimmed_url.is_empty() {
                    None
                } else {
                    Some(trimmed_url.to_string())
                };
                LlmTransport::ChatGptOAuth {
                    endpoint_url,
                    oauth_client_id: model_cfg.oauth_client_id.clone(),
                    token_store_dir,
                }
            }
        };
        Self {
            transport,
            model_name: model_cfg.model.clone(),
            max_tokens,
            oauth_token_endpoint: None,
        }
    }

    /// Override the Responses API endpoint URL and/or OAuth token endpoint for a
    /// [`LlmTransport::ChatGptOAuth`] client.
    ///
    /// Primarily intended for local integration tests (e.g. pointing at `wiremock`
    /// servers without touching live OpenAI endpoints) or custom OAuth gateways.
    pub fn with_chatgpt_oauth_override(
        mut self,
        endpoint_url: Option<String>,
        token_endpoint: Option<String>,
    ) -> Self {
        if let LlmTransport::ChatGptOAuth {
            endpoint_url: ref mut ep,
            ..
        } = self.transport
            && endpoint_url.is_some()
        {
            *ep = endpoint_url;
        }
        if token_endpoint.is_some() {
            self.oauth_token_endpoint = token_endpoint;
        }
        self
    }

    /// Construct an `LLMClient` from an [`AgentConfig`].
    ///
    /// If `model_name` is explicitly provided, uses that model. Otherwise, checks
    /// `config.selected_chat_model()`, falling back to the lowest-cost model configured
    /// for the "chat" use case, and finally the first available model.
    pub fn from_agent_config(config: &AgentConfig, model_name: Option<&str>) -> Option<Self> {
        let model_cfg = if let Some(name) = model_name {
            config.models().get(name)?
        } else if let Some(cfg) = config
            .selected_chat_model()
            .and_then(|name| config.models().get(name))
        {
            cfg
        } else if let Some((_key, cfg)) = config.model_for_use_case("chat") {
            cfg
        } else {
            config
                .models()
                .iter()
                .min_by_key(|(key, _)| key.as_str())
                .map(|(_, cfg)| cfg)?
        };
        let token_store_dir = config
            .config_path()
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .filter(|p| !(is_running_under_test_runner() && is_platform_default_config_dir(p)))
            .map(Path::to_path_buf);
        Some(Self::from_llm_config(
            model_cfg,
            config.max_tokens(),
            token_store_dir,
        ))
    }

    /// Returns `true` when the client satisfies static API-key requirements.
    ///
    /// Returns `true` unconditionally for [`LlmTransport::ChatGptOAuth`], which
    /// authenticates via OAuth tokens rather than a static key.
    pub fn api_key_valid(&self) -> bool {
        match &self.transport {
            LlmTransport::OpenAiChatCompletions { api_key, .. } => {
                !api_key.is_empty() && api_key != PLACEHOLDER_API_KEY
            }
            LlmTransport::ChatGptOAuth { .. } => true,
        }
    }

    /// Returns the backend kind associated with this client's transport.
    pub fn backend_kind(&self) -> LlmBackendKind {
        match &self.transport {
            LlmTransport::OpenAiChatCompletions { .. } => LlmBackendKind::OpenAiCompatible,
            LlmTransport::ChatGptOAuth { .. } => LlmBackendKind::ChatGptOAuth,
        }
    }

    /// Returns a reference to the underlying [`LlmTransport`].
    pub fn transport(&self) -> &LlmTransport {
        &self.transport
    }

    /// Returns the literal model ID sent to the backend API.
    pub fn model_name(&self) -> &str {
        &self.model_name
    }

    /// Returns the configured maximum output token budget.
    pub fn max_tokens(&self) -> u32 {
        self.max_tokens
    }

    /// Execute a chat completion request asynchronously over the configured transport.
    #[tracing::instrument(
        skip_all,
        name = "agent.llm.chat_completion",
        fields(
            backend = ?self.backend_kind(),
            model = %self.model_name,
            elapsed_ms = tracing::field::Empty
        )
    )]
    pub async fn chat_completion_async(
        &self,
        messages: &[serde_json::Value],
        tools: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentError> {
        let started = std::time::Instant::now();
        let result = match &self.transport {
            LlmTransport::OpenAiChatCompletions { api_url, api_key } => {
                self.chat_completion_openai_async(api_url, api_key, messages, tools)
                    .await
            }
            LlmTransport::ChatGptOAuth {
                endpoint_url,
                oauth_client_id,
                token_store_dir,
            } => {
                self.chat_completion_chatgpt_oauth(
                    endpoint_url.as_deref(),
                    oauth_client_id.as_deref(),
                    token_store_dir.as_deref(),
                    messages,
                    tools,
                )
                .await
            }
        };
        tracing::Span::current().record("elapsed_ms", started.elapsed().as_millis() as u64);
        result
    }

    /// Execute a chat completion request synchronously by driving
    /// [`Self::chat_completion_async`] safely whether called from a plain OS
    /// thread, a multi-threaded Tokio worker, or a current-thread Tokio runtime.
    pub fn chat_completion(
        &self,
        messages: &[serde_json::Value],
        tools: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentError> {
        match tokio::runtime::Handle::try_current() {
            Err(_) => get_runtime().block_on(self.chat_completion_async(messages, tools)),
            Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
                tokio::task::block_in_place(|| {
                    handle.block_on(self.chat_completion_async(messages, tools))
                })
            }
            Ok(_) => std::thread::scope(|scope| {
                scope
                    .spawn(|| get_runtime().block_on(self.chat_completion_async(messages, tools)))
                    .join()
                    .map_err(|_| {
                        AgentError::RuntimeError(
                            "LLM completion worker thread panicked".to_string(),
                        )
                    })?
            }),
        }
    }

    /// Execute an OpenAI-compatible `/chat/completions` request with retry and backoff.
    #[tracing::instrument(
        skip_all,
        name = "agent.llm.openai_chat_completions",
        fields(
            endpoint = %crate::lib::oauth::sanitize_url_for_log(api_url.trim_matches('"')),
            model = %self.model_name,
            http.status_code = tracing::field::Empty,
            elapsed_ms = tracing::field::Empty
        )
    )]
    async fn chat_completion_openai_async(
        &self,
        api_url: &str,
        api_key: &str,
        messages: &[serde_json::Value],
        tools: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentError> {
        let started = std::time::Instant::now();
        let config = OpenAIConfig::new()
            .with_api_key(api_key)
            .with_api_base(api_url.trim_matches('"').trim_end_matches('/'));

        let http_client = build_llm_http_client()?;

        let client = Client::build(http_client, config);

        let mut body = serde_json::json!({
            "model": self.model_name,
            "messages": merge_leading_system_messages(messages),
            "max_tokens": self.max_tokens
        });
        if let Some(arr) = tools.as_array()
            && !arr.is_empty()
            && let Some(obj) = body.as_object_mut()
        {
            obj.insert("tools".to_string(), serde_json::Value::Array(arr.clone()));
            obj.insert(
                "tool_choice".to_string(),
                serde_json::Value::String("auto".to_string()),
            );
        }

        let result = retry_with_backoff_async(|| {
            let chat = client.chat();
            let req_body = body.clone();
            async move { chat.create_byot(req_body).await.map_err(map_openai_error) }
        })
        .await;
        tracing::Span::current().record("elapsed_ms", started.elapsed().as_millis() as u64);
        match &result {
            Ok(_) => {
                tracing::Span::current().record("http.status_code", 200u16);
            }
            Err(AgentError::HttpError { status, .. }) => {
                tracing::Span::current().record("http.status_code", *status);
                if *status >= 500 || *status == 429 {
                    tracing::error!(
                        name = "agent.api.retries_exhausted",
                        error_code = ERR_CODE_OPENAI_HTTP,
                        status = *status,
                        "OpenAI-compatible request failed after exhausting retries."
                    );
                }
            }
            Err(AgentError::Timeout) | Err(AgentError::NetworkError(_)) => {
                tracing::error!(
                    name = "agent.api.transport_failed",
                    error_code = ERR_CODE_OPENAI_TRANSPORT,
                    error = %result.as_ref().unwrap_err(),
                    "OpenAI-compatible transport request failed."
                );
            }
            Err(AgentError::RuntimeError(msg)) => {
                tracing::error!(
                    name = "agent.api.runtime_error",
                    error_code = ERR_CODE_OPENAI_TRANSPORT,
                    error = %msg,
                    "OpenAI-compatible client returned runtime error."
                );
            }
            Err(_) => {}
        }
        result
    }

    /// Execute a chat completion against the ChatGPT OAuth Responses API transport.
    ///
    /// Resolves a valid OAuth bearer token from `token_store_dir` (never launching
    /// a browser or falling back to platform-default user paths per `RUST-006` /
    /// `RUST-024`), translates messages/tools into a Responses API payload, and
    /// handles single-retry reactive refresh on HTTP 401, non-retrying HTTP 429
    /// rate-limit mapping, and transient 5xx/timeout/network backoff retries.
    async fn chat_completion_chatgpt_oauth(
        &self,
        endpoint_url: Option<&str>,
        oauth_client_id: Option<&str>,
        token_store_dir: Option<&Path>,
        messages: &[serde_json::Value],
        tools: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentError> {
        let dir = token_store_dir
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| {
                tracing::error!(
                    name = "agent.llm.chatgpt_store_missing",
                    error_code = ERR_CODE_CHATGPT_STORE_MISSING,
                    "ChatGPT OAuth request aborted: no token store directory configured."
                );
                AgentError::ConfigError(format!(
                    "{ERR_CHATGPT_NOT_SIGNED_IN} (no token store directory configured)"
                ))
            })?;

        let mut oauth_cfg = ChatGptOAuthConfig::default();
        if let Some(client_id) = oauth_client_id.map(str::trim).filter(|id| !id.is_empty()) {
            oauth_cfg.client_id = client_id.to_string();
        }
        if let Some(token_ep) = self
            .oauth_token_endpoint
            .as_deref()
            .map(str::trim)
            .filter(|ep| !ep.is_empty())
        {
            oauth_cfg.token_endpoint = token_ep.to_string();
        }

        let oauth_client = ChatGptOAuthClient::shared_in_dir(dir, oauth_cfg).map_err(|e| {
            tracing::error!(
                name = "agent.llm.chatgpt_store_open_failed",
                error_code = ERR_CODE_CHATGPT_AUTH_FAILED,
                error = %e,
                "Failed to open ChatGPT OAuth token store."
            );
            AgentError::ConfigError(format!("{ERR_CHATGPT_AUTH_EXPIRED} ({e})"))
        })?;

        let token = fetch_chatgpt_access_token(&oauth_client).await?;
        let http_client = build_llm_http_client()?;
        let target_url = endpoint_url
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .unwrap_or(DEFAULT_OPENAI_RESPONSES_URL);
        // Codex's internal backend-api route requires SSE (`stream: true`), while
        // the public `/v1/responses` endpoint returns compact non-streaming JSON
        // (and `send_responses_request` still transparently parses SSE if returned).
        let use_stream = target_url.contains("/backend-api/codex");
        let body = build_responses_request(
            &self.model_name,
            messages,
            tools,
            self.max_tokens,
            use_stream,
        );

        match send_responses_with_retry(&http_client, target_url, &token, &body).await {
            Ok(resp) => Ok(resp),
            Err(AgentError::HttpError { status: 401, .. }) => {
                self.retry_chatgpt_after_401(&oauth_client, &http_client, target_url, &token, &body)
                    .await
            }
            Err(AgentError::HttpError { status: 429, body }) => {
                Err(map_chatgpt_rate_limit_error(&body))
            }
            Err(other) => Err(other),
        }
    }

    /// Perform a single reactive OAuth token refresh after an HTTP 401 and retry
    /// the Responses API request once with the refreshed bearer token.
    async fn retry_chatgpt_after_401(
        &self,
        oauth_client: &ChatGptOAuthClient,
        http_client: &reqwest::Client,
        target_url: &str,
        rejected_token: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentError> {
        tracing::warn!(
            name = "agent.llm.chatgpt_401_refresh",
            "ChatGPT Responses API returned HTTP 401; attempting single OAuth token refresh."
        );
        let refreshed_token = oauth_client
            .force_refresh_access_token_if_unchanged(rejected_token)
            .await
            .map_err(|e| {
                tracing::error!(
                    name = "agent.llm.chatgpt_force_refresh_failed",
                    error_code = ERR_CODE_CHATGPT_AUTH_EXPIRED,
                    error = %e,
                    "ChatGPT OAuth force-refresh failed after HTTP 401."
                );
                AgentError::ConfigError(format!("{ERR_CHATGPT_AUTH_EXPIRED} ({e})"))
            })?;

        match send_responses_with_retry(http_client, target_url, &refreshed_token, body).await {
            Ok(resp) => Ok(resp),
            Err(AgentError::HttpError { status: 401, .. }) => {
                tracing::error!(
                    name = "agent.llm.chatgpt_401_after_refresh",
                    error_code = ERR_CODE_CHATGPT_AUTH_EXPIRED,
                    status = 401u16,
                    "ChatGPT Responses API rejected refreshed OAuth token with HTTP 401."
                );
                Err(AgentError::ConfigError(
                    ERR_CHATGPT_AUTH_EXPIRED.to_string(),
                ))
            }
            Err(AgentError::HttpError { status: 429, body }) => {
                Err(map_chatgpt_rate_limit_error(&body))
            }
            Err(other) => Err(other),
        }
    }
}

/// Returns `true` when executing inside a test build or test runner (`[RUST-006]`).
fn is_running_under_test_runner() -> bool {
    cfg!(test) || std::env::var("NEXTEST").is_ok() || std::env::var("FASTMD_IS_TESTING").is_ok()
}

/// Returns `true` when `dir` points to a platform-default user config directory
/// (`%APPDATA%\fastmd`, `%USERPROFILE%`, `%USERPROFILE%\.fastmd`, `$HOME`,
/// `$HOME/.fastmd`, or `$HOME/.config/fastmd`).
fn is_platform_default_config_dir(dir: &Path) -> bool {
    if let Ok(app_data) = std::env::var("APPDATA")
        && !app_data.is_empty()
        && dir == Path::new(&app_data).join("fastmd")
    {
        return true;
    }
    if let Ok(user_profile) = std::env::var("USERPROFILE")
        && !user_profile.is_empty()
        && (dir == Path::new(&user_profile) || dir == Path::new(&user_profile).join(".fastmd"))
    {
        return true;
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
        && (dir == Path::new(&home)
            || dir == Path::new(&home).join(".fastmd")
            || dir == Path::new(&home).join(".config").join("fastmd"))
    {
        return true;
    }
    false
}

/// Process-wide pooled `reqwest::Client` reused across LLM HTTP requests.
static SHARED_LLM_HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();

/// Return a clone of the shared pooled `reqwest::Client` for LLM API calls.
fn build_llm_http_client() -> Result<reqwest::Client, AgentError> {
    if let Some(client) = SHARED_LLM_HTTP.get() {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(60))
        .timeout(std::time::Duration::from_secs(1800))
        .build()
        .map_err(|e| {
            tracing::error!(
                name = "agent.llm.http_client_build_failed",
                error_code = ERR_CODE_OPENAI_TRANSPORT,
                error = %e,
                "Failed to build shared LLM HTTP client."
            );
            AgentError::NetworkError(e.to_string())
        })?;
    let _ = SHARED_LLM_HTTP.set(client.clone());
    Ok(SHARED_LLM_HTTP.get().cloned().unwrap_or(client))
}

/// Retrieve a valid ChatGPT OAuth bearer token without ever opening a browser.
async fn fetch_chatgpt_access_token(
    oauth_client: &ChatGptOAuthClient,
) -> Result<String, AgentError> {
    oauth_client
        .get_valid_access_token()
        .await
        .map_err(|e| match e {
            OAuthError::NotSignedIn => {
                AgentError::ConfigError(ERR_CHATGPT_NOT_SIGNED_IN.to_string())
            }
            other => {
                tracing::error!(
                    name = "agent.llm.chatgpt_token_fetch_failed",
                    error_code = ERR_CODE_CHATGPT_AUTH_FAILED,
                    error = %other,
                    "Failed to acquire valid ChatGPT OAuth access token."
                );
                AgentError::ConfigError(format!("{ERR_CHATGPT_AUTH_EXPIRED} ({other})"))
            }
        })
}

/// Retry transient 5xx, timeout, and network errors on the ChatGPT Responses API
/// while surfacing HTTP 401 and HTTP 429 immediately without burning retries.
async fn send_responses_with_retry(
    http_client: &reqwest::Client,
    target_url: &str,
    bearer_token: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, AgentError> {
    retry_with_backoff_async_where(
        || send_responses_request(http_client, target_url, bearer_token, body),
        is_retryable_chatgpt_error,
    )
    .await
}

/// Predicate controlling retry eligibility for ChatGPT Responses API calls:
/// retries transient 5xx, network, and timeout failures, but never retries HTTP 429.
fn is_retryable_chatgpt_error(err: &AgentError) -> bool {
    match err {
        AgentError::HttpError { status: 429, .. } => false,
        other => other.is_retryable(),
    }
}

/// Map an HTTP 429 rate-limit response from the ChatGPT Responses API to a clean,
/// user-facing error preserving any `Retry-After` detail from the response body.
fn map_chatgpt_rate_limit_error(raw_body: &str) -> AgentError {
    let trimmed = raw_body.trim();
    tracing::error!(
        name = "agent.llm.chatgpt_rate_limited",
        error_code = ERR_CODE_CHATGPT_RATE_LIMITED,
        status = 429u16,
        detail = %trimmed,
        "ChatGPT Responses API returned HTTP 429 rate limit."
    );
    let message = if trimmed.is_empty() {
        ERR_CHATGPT_RATE_LIMITED.to_string()
    } else {
        format!("{ERR_CHATGPT_RATE_LIMITED} ({trimmed})")
    };
    AgentError::HttpError {
        status: 429,
        body: message,
    }
}

fn map_openai_error(e: OpenAIError) -> AgentError {
    match e {
        OpenAIError::Reqwest(e) => {
            let err_str = e.to_string();
            let is_timeout = e.is_timeout()
                || e.is_connect()
                || err_str.contains("timed out")
                || err_str.contains("Timeout")
                || err_str.contains("Network is unreachable");
            if is_timeout {
                AgentError::Timeout
            } else {
                AgentError::NetworkError(err_str)
            }
        }
        OpenAIError::ApiError(api_err) => {
            let status = api_err.status_code.as_u16();
            let body = api_err.api_error.message.clone();
            if status >= 500 || status == 429 {
                tracing::warn!(
                    name = "agent.api.retry",
                    status = status,
                    "Retryable HTTP error from async-openai"
                );
            } else {
                let snippet: String = body.chars().take(240).collect();
                tracing::error!(
                    name = "agent.api.failed",
                    error_code = ERR_CODE_OPENAI_HTTP,
                    status = status,
                    response = %snippet,
                    "Non-retryable HTTP error from async-openai"
                );
            }
            AgentError::HttpError { status, body }
        }
        OpenAIError::JSONDeserialize(err, content) => {
            tracing::error!(
                name = "agent.api.invalid_json",
                error_code = ERR_CODE_OPENAI_PARSE,
                error = %err,
                content_len = content.len(),
                "Failed to parse API response."
            );
            AgentError::JsonParseError(err.to_string())
        }
        OpenAIError::InvalidArgument(msg) => {
            AgentError::RuntimeError(format!("Invalid argument: {msg}"))
        }
        e => AgentError::RuntimeError(e.to_string()),
    }
}

async fn retry_with_backoff_async<F, Fut, T>(f: F) -> Result<T, AgentError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, AgentError>>,
{
    retry_with_backoff_async_where(f, AgentError::is_retryable).await
}

async fn retry_with_backoff_async_where<F, Fut, P, T>(
    f: F,
    should_retry: P,
) -> Result<T, AgentError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, AgentError>>,
    P: FnMut(&AgentError) -> bool,
{
    retry_with_backoff_async_and_sleep_where(
        f,
        should_retry,
        std::time::Duration::from_secs(10),
        |ms| async move {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        },
    )
    .await
}

/// Async backoff loop shared by [`retry_with_backoff_async`] with injectable
/// `total_timeout` and `sleep` so the retry/backoff/cap logic is testable
/// without waiting on real wall-clock sleeps.
async fn retry_with_backoff_async_and_sleep_where<F, Fut, P, S, SFut, T>(
    mut f: F,
    mut should_retry: P,
    total_timeout: std::time::Duration,
    mut sleep: S,
) -> Result<T, AgentError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, AgentError>>,
    P: FnMut(&AgentError) -> bool,
    S: FnMut(u64) -> SFut,
    SFut: Future<Output = ()>,
{
    let start = std::time::Instant::now();
    let mut delay_ms = 1000u64;
    let max_delay_ms = 8000u64;

    loop {
        match f().await {
            Ok(val) => return Ok(val),
            Err(e) if should_retry(&e) && start.elapsed() < total_timeout => {
                tracing::warn!(
                    name = "agent.api.retry",
                    error = %e,
                    "Retrying after backoff"
                );
                sleep(delay_ms).await;
                delay_ms = std::cmp::min(delay_ms * 2, max_delay_ms);
            }
            Err(e) => return Err(e),
        }
    }
}

/// Synchronous backoff helper retained for unit-test coverage of the
/// backoff/cap/timeout contract.
#[cfg(test)]
fn retry_with_backoff_and_sleep<F, S, T>(
    mut f: F,
    total_timeout: std::time::Duration,
    mut sleep: S,
) -> Result<T, AgentError>
where
    F: FnMut() -> Result<T, AgentError>,
    S: FnMut(u64),
{
    get_runtime().block_on(retry_with_backoff_async_and_sleep_where(
        || {
            let res = f();
            async move { res }
        },
        AgentError::is_retryable,
        total_timeout,
        |ms| {
            sleep(ms);
            async {}
        },
    ))
}

#[cfg(test)]
#[path = "llm_client_tests.rs"]
mod tests;
