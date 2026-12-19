//! Vision-model inference worker — generates markdown descriptions for discovered images using an LLM.
//!
//! Unit tests live in the sibling `vision_processor_tests.rs` sidecar.

use crate::agent::error::AgentError;
use crate::agent::llm_client::LLMClient;
use crate::background::models::{BackgroundLogEntry, ImageJob, LogCategory};
use crate::bus::core::Bus;
use crate::bus::events::file::{FileChanged, FileEventProducer};
use crate::bus::events::typed::BackgroundEventSender;
use crate::config::AppConfig;
use base64::{Engine as _, engine::general_purpose::STANDARD as b64};
use serde_json::json;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

/// Resolve the token-store directory from the active configuration path in
/// production while returning `None` under test runners ([RUST-006], [RUST-024]).
fn default_token_store_dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        if std::env::var("NEXTEST").is_ok() || std::env::var("FASTMD_IS_TESTING").is_ok() {
            return None;
        }
        crate::config::get_config_path()
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(std::path::Path::to_path_buf)
    }
}

/// Analyze a single discovered image using the configured vision model and write
/// the generated markdown description alongside the image.
#[tracing::instrument(skip_all, name = "vision.process_image")]
pub async fn process_image(
    job: ImageJob,
    config: AppConfig,
    tx: BackgroundEventSender,
    producer: &FileEventProducer,
) -> Result<(), String> {
    process_image_with_token_store_dir(job, config, tx, producer, default_token_store_dir()).await
}

/// Inner implementation of [`process_image`] with an injectable `token_store_dir`
/// so callers and tests can supply an isolated directory without touching
/// platform-default user paths ([RUST-006], [RUST-024]).
pub(crate) async fn process_image_with_token_store_dir(
    job: ImageJob,
    config: AppConfig,
    tx: BackgroundEventSender,
    producer: &FileEventProducer,
    token_store_dir: Option<PathBuf>,
) -> Result<(), String> {
    // Find lowest-cost vision model that supports the "vision" use case.
    let model_cfg = match config.model_for_use_case("vision").map(|(_, m)| m) {
        Some(m) => m,
        None => {
            tracing::warn!(
                name = "vision.model.missing",
                "No vision model configured. Image processing skipped. Operator should configure a model with the 'vision' use case."
            );
            return Err("No vision model configured".to_string());
        }
    };

    // Read and encode image
    let img_data = match std::fs::read(&job.image_path) {
        Ok(data) => data,
        Err(e) => {
            tracing::error!(
                name = "vision.image.read_failed",
                error_code = crate::error_codes::fs::READ_FAILED,
                error = %e,
                "Failed to read image file from disk. Likely cause: missing file or permission denied. Operator should verify file permissions."
            );
            return Err(format!("Failed to read image: {}", e));
        }
    };
    let b64_encoded = b64.encode(&img_data);

    let ext = job
        .image_path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tiff" => "image/tiff",
        "avif" => "image/avif",
        _ => "image/jpeg",
    };

    let messages = vec![json!({
        "role": "user",
        "content": [
            {
                "type": "text",
                "text": "Describe this image in detailed Markdown. Include text, objects, scenes, charts, diagrams, and UI elements."
            },
            {
                "type": "image_url",
                "image_url": {
                    "url": format!("data:{};base64,{}", mime, b64_encoded)
                }
            }
        ]
    })];

    let img_name = job
        .image_path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();

    let _ = tx.send(
        BackgroundLogEntry::new(
            LogCategory::ImageVision,
            format!("Analyzing image {:?}", img_name),
        )
        .into(),
    );

    let llm = LLMClient::from_llm_config(model_cfg, config.max_tokens, token_store_dir);
    let response = llm
        .chat_completion_async(&messages, &serde_json::Value::Null)
        .await;

    match response {
        Ok(json) => {
            if let Some(content) = json["choices"][0]["message"]["content"].as_str() {
                if let Err(e) = std::fs::write(&job.md_path, content) {
                    tracing::error!(
                        name = "vision.output.write_failed",
                        error_code = crate::error_codes::fs::WRITE_FAILED,
                        image = %img_name,
                        error = %e,
                        "Failed to write markdown output from vision analysis. Operator should verify disk space and write permissions."
                    );
                    let msg = format!("Failed to write markdown for {:?}: {}", img_name, e);
                    let _ = tx.send(
                        BackgroundLogEntry::new(LogCategory::ImageVision, msg.clone()).into(),
                    );
                    return Err(msg);
                }

                // Tell the rest of the app the new `.md` exists so the
                // directory tree, tag manager, and render tab pick it
                // up without waiting for the notify watcher to fire.
                // Same pattern as `tool_create_note` and `editor.save`.
                producer.publish_discovered(&job.md_path);

                let _ = tx.send(
                    BackgroundLogEntry::new(
                        LogCategory::ImageVision,
                        format!("Successfully analyzed {:?}", img_name),
                    )
                    .into(),
                );
                Ok(())
            } else {
                tracing::error!(
                    name = "vision.api.no_content",
                    error_code = crate::error_codes::fs::IMAGE_PROCESSING_FAILED,
                    image = %img_name,
                    has_choices = json.get("choices").is_some(),
                    "Vision API returned no content in choices. Operator should check model compatibility."
                );
                let msg = format!("No content in response for {:?}", img_name);
                let _ =
                    tx.send(BackgroundLogEntry::new(LogCategory::ImageVision, msg.clone()).into());
                Err(msg)
            }
        }
        Err(err) => {
            let err_msg = match &err {
                AgentError::HttpError { status, body } => {
                    let snippet: String = body.chars().take(240).collect();
                    tracing::error!(
                        name = "vision.api.request_failed",
                        error_code = crate::error_codes::agent::LLM_CLIENT_ERROR,
                        image = %img_name,
                        status = status,
                        detail = %snippet,
                        "Vision API request failed with HTTP error."
                    );
                    format!("API request failed for {:?}: HTTP {}", img_name, status)
                }
                AgentError::JsonParseError(parse_err) => {
                    let snippet: String = parse_err.chars().take(240).collect();
                    tracing::error!(
                        name = "vision.api.invalid_json",
                        error_code = crate::error_codes::agent::LLM_CLIENT_ERROR,
                        error = %snippet,
                        image = %img_name,
                        "Failed to parse JSON response from vision API. Operator should check model provider."
                    );
                    format!(
                        "API request failed for {:?}: invalid JSON response",
                        img_name
                    )
                }
                AgentError::ConfigError(msg) => {
                    tracing::error!(
                        name = "vision.api.config_error",
                        error_code = crate::error_codes::agent::LLM_CLIENT_ERROR,
                        image = %img_name,
                        error = %msg,
                        "Vision API request aborted due to model or authentication configuration."
                    );
                    format!("API request failed for {:?}: {}", img_name, err)
                }
                _ => {
                    tracing::error!(
                        name = "vision.api.network_error",
                        error_code = crate::error_codes::agent::LLM_CLIENT_ERROR,
                        image = %img_name,
                        error = %err,
                        "Vision API request failed completely. Operator should check network connectivity."
                    );
                    format!("API request failed for {:?}: {}", img_name, err)
                }
            };
            let _ =
                tx.send(BackgroundLogEntry::new(LogCategory::ImageVision, err_msg.clone()).into());
            Err(err_msg)
        }
    }
}

pub struct ImageVisionWorker {
    rx: Receiver<PathBuf>,
    tx: BackgroundEventSender,
    config: AppConfig,
    bus: Bus<FileChanged>,
}

impl ImageVisionWorker {
    pub fn new(
        rx: Receiver<PathBuf>,
        tx: BackgroundEventSender,
        config: AppConfig,
        bus: Bus<FileChanged>,
    ) -> Self {
        Self {
            rx,
            tx,
            config,
            bus,
        }
    }

    pub fn spawn(self) {
        let ImageVisionWorker {
            rx,
            tx,
            config,
            bus,
        } = self;
        crate::bus::router::spawn_path_worker(rx, move |path| {
            let bus = bus.clone();
            let tx = tx.clone();
            let config = config.clone();
            async move {
                let job = ImageJob::new(path);
                if job.should_process() {
                    let producer = FileEventProducer::new(bus.clone());
                    let _ = process_image(job, config, tx, &producer).await;
                }
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Tests live in the sibling `vision_processor_tests.rs` sidecar.
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "vision_processor_tests.rs"]
mod tests;
