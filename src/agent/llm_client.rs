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
use async_openai::{Client, config::OpenAIConfig, error::OpenAIError};
use std::future::Future;
use std::path::{Path, PathBuf};

/// Placeholder standing in for credentials in `Debug` output ([NFR-009]).
const REDACTED: &str = "[REDACTED]";

/// Default placeholder API key shipped in example configurations.
const PLACEHOLDER_API_KEY: &str = "your-api-key-here";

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
                .field("api_url", api_url)
                .field("api_key", &REDACTED)
                .finish(),
            Self::ChatGptOAuth {
                endpoint_url,
                oauth_client_id,
                token_store_dir,
            } => f
                .debug_struct("ChatGptOAuth")
                .field("endpoint_url", endpoint_url)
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
        }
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
            config.models().values().next()?
        };
        let token_store_dir = config
            .config_path()
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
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
    pub async fn chat_completion_async(
        &self,
        messages: &[serde_json::Value],
        tools: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentError> {
        match &self.transport {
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
        }
    }

    /// Execute a chat completion request synchronously by driving
    /// [`Self::chat_completion_async`] on the shared tokio runtime.
    pub fn chat_completion(
        &self,
        messages: &[serde_json::Value],
        tools: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentError> {
        get_runtime().block_on(self.chat_completion_async(messages, tools))
    }

    /// Execute an OpenAI-compatible `/chat/completions` request with retry and backoff.
    async fn chat_completion_openai_async(
        &self,
        api_url: &str,
        api_key: &str,
        messages: &[serde_json::Value],
        tools: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentError> {
        let config = OpenAIConfig::new()
            .with_api_key(api_key)
            .with_api_base(api_url.trim_matches('"').trim_end_matches('/'));

        let http_client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(60))
            .timeout(std::time::Duration::from_secs(1800))
            .build()
            .map_err(|e| AgentError::NetworkError(e.to_string()))?;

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

        retry_with_backoff_async(|| {
            let chat = client.chat();
            let req_body = body.clone();
            async move { chat.create_byot(req_body).await.map_err(map_openai_error) }
        })
        .await
    }

    /// Execute a chat completion against the ChatGPT OAuth Responses API transport.
    ///
    /// Isolated into its own helper so Wave 2 can wire `ChatGptOAuthClient` and
    /// `send_responses_request` into this single method.
    async fn chat_completion_chatgpt_oauth(
        &self,
        _endpoint_url: Option<&str>,
        _oauth_client_id: Option<&str>,
        _token_store_dir: Option<&Path>,
        _messages: &[serde_json::Value],
        _tools: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentError> {
        Err(AgentError::ConfigError(
            "ChatGPT OAuth transport pending integration".to_string(),
        ))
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
                tracing::error!(
                    name = "agent.api.failed",
                    status = status,
                    response = %body,
                    "Non-retryable HTTP error from async-openai"
                );
            }
            AgentError::HttpError { status, body }
        }
        OpenAIError::JSONDeserialize(_err, content) => {
            tracing::error!(
                name = "agent.api.invalid_json",
                content = %content,
                "Failed to parse API response."
            );
            AgentError::JsonParseError(content)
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
    retry_with_backoff_async_and_sleep(f, std::time::Duration::from_secs(10), |ms| async move {
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
    })
    .await
}

/// Async backoff loop shared by [`retry_with_backoff_async`] with injectable
/// `total_timeout` and `sleep` so the retry/backoff/cap logic is testable
/// without waiting on real wall-clock sleeps.
async fn retry_with_backoff_async_and_sleep<F, Fut, S, SFut, T>(
    mut f: F,
    total_timeout: std::time::Duration,
    mut sleep: S,
) -> Result<T, AgentError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, AgentError>>,
    S: FnMut(u64) -> SFut,
    SFut: Future<Output = ()>,
{
    let start = std::time::Instant::now();
    let mut delay_ms = 1000u64;
    let max_delay_ms = 8000u64;

    loop {
        match f().await {
            Ok(val) => return Ok(val),
            Err(e) if e.is_retryable() && start.elapsed() < total_timeout => {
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
    get_runtime().block_on(retry_with_backoff_async_and_sleep(
        || {
            let res = f();
            async move { res }
        },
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
