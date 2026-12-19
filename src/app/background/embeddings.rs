//! OpenAI-compatible embedding client configured from the `embeddings` model (AGENT-005, AGENT-031).
//!
//! Unit tests live in the sibling `embeddings_tests.rs` sidecar.

use crate::config::AppConfig;
use async_openai::Client;
use async_openai::config::OpenAIConfig;
use async_openai::types::embeddings::{CreateEmbeddingRequestArgs, Embedding, EmbeddingInput};

/// Client that produces text embeddings from the user-configured `embeddings` model.
#[derive(Clone)]
pub struct EmbeddingClient {
    client: Client<OpenAIConfig>,
    model: String,
}

impl EmbeddingClient {
    /// Build a client from the lowest-cost model with the `embeddings` use case.
    /// Returns `None` when no compatible model is configured for embeddings.
    ///
    /// Models using [`crate::config::LlmBackendKind::ChatGptOAuth`] do not support
    /// embeddings; if any are configured with `"embeddings"`, a warning is logged
    /// and they are skipped.
    pub fn from_config(config: &AppConfig) -> Option<Self> {
        let unsupported_models: Vec<&str> = config
            .models
            .iter()
            .filter(|(_, cfg)| {
                cfg.has_use_case("embeddings") && !cfg.supports_use_case("embeddings")
            })
            .map(|(name, _)| name.as_str())
            .collect();
        if !unsupported_models.is_empty() {
            tracing::warn!(
                name = "embeddings.model.unsupported_backend",
                models = ?unsupported_models,
                "Skipping embedding model(s) on unsupported backend (chatgpt_oauth does not support embeddings)."
            );
        }
        let (_, cfg) = config.model_for_use_case("embeddings")?;
        let api_base = cfg.api_url.trim_matches('"').trim_end_matches('/');
        let openai_config = OpenAIConfig::new()
            .with_api_base(api_base.to_string())
            .with_api_key(cfg.api_key.clone());
        Some(Self {
            client: Client::with_config(openai_config),
            model: cfg.model.clone(),
        })
    }

    /// The configured embedding model ID.
    pub fn model_name(&self) -> &str {
        &self.model
    }

    /// Embed a batch of texts asynchronously. Returns vectors in input order.
    #[tracing::instrument(
        skip_all,
        name = "embeddings.embed_async",
        fields(
            model = %self.model,
            batch_size = texts.len(),
            elapsed_ms = tracing::field::Empty
        )
    )]
    pub async fn embed_async(&self, texts: Vec<String>) -> Result<Vec<Vec<f32>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let started = std::time::Instant::now();
        let request = CreateEmbeddingRequestArgs::default()
            .model(&self.model)
            .input(EmbeddingInput::StringArray(texts))
            .build()
            .map_err(|error| {
                tracing::error!(
                    name = "embeddings.request.build_failed",
                    error_code = crate::error_codes::indexer::EMBEDDING_FAILED,
                    model = %self.model,
                    error = %error,
                    "Failed to build embedding request"
                );
                error.to_string()
            })?;
        let response = self
            .client
            .embeddings()
            .create(request)
            .await
            .map_err(|error| {
                tracing::Span::current().record("elapsed_ms", started.elapsed().as_millis() as u64);
                tracing::error!(
                    name = "embeddings.request.failed",
                    error_code = crate::error_codes::indexer::EMBEDDING_FAILED,
                    model = %self.model,
                    error = %error,
                    "Embedding generation request failed"
                );
                error.to_string()
            })?;
        tracing::Span::current().record("elapsed_ms", started.elapsed().as_millis() as u64);
        Ok(order_by_index(response.data))
    }

    /// Embed a batch of texts synchronously. Returns vectors in input order.
    ///
    /// Safe when called from a plain OS thread, a multi-threaded Tokio worker,
    /// or a current-thread Tokio runtime.
    pub fn embed(&self, texts: Vec<String>) -> Result<Vec<Vec<f32>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        match tokio::runtime::Handle::try_current() {
            Err(_) => crate::agent::tools::blocking::block_on(self.embed_async(texts)),
            Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
                tokio::task::block_in_place(|| handle.block_on(self.embed_async(texts)))
            }
            Ok(_) => std::thread::scope(|scope| {
                scope
                    .spawn(|| crate::agent::tools::blocking::block_on(self.embed_async(texts)))
                    .join()
                    .map_err(|_| "embedding worker thread panicked".to_string())?
            }),
        }
    }
}

/// Return embedding vectors ordered by the API-reported index.
fn order_by_index(mut data: Vec<Embedding>) -> Vec<Vec<f32>> {
    data.sort_by_key(|embedding| embedding.index);
    data.into_iter()
        .map(|embedding| embedding.embedding)
        .collect()
}

#[cfg(test)]
#[path = "embeddings_tests.rs"]
mod tests;
