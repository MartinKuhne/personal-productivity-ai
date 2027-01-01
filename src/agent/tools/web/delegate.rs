//! Sub-agent web research delegation loop (`web_delegate`).
//!
//! Unit tests live in the sibling `delegate_tests.rs` sidecar.

use super::fetch::tool_web_fetch_with_config;
use super::search::tool_web_search;
use crate::config::AgentConfig;
use crate::datamark::{self, SECURITY_HEADER};
use crate::events::DelegateToolCall;
use crate::llm_client::LLMClient;
use crate::tools::registry::builtin::strings;
use std::path::Path;

/// Error code logged when the delegate model asks for a tool the delegate does
/// not offer (NFR-004).
const WEB_DELEGATE_UNKNOWN_TOOL_ERROR: &str = "WEB-4001";

/// Error code logged when the delegate cannot select a configured chat model (NFR-004).
const WEB_DELEGATE_CONFIG_ERROR: &str = "WEB-4008";

/// Error code logged when the delegate LLM completion request fails (NFR-004).
const WEB_DELEGATE_API_ERROR: &str = "WEB-4009";

/// Error code logged when the delegate LLM response has an invalid schema (NFR-004).
const WEB_DELEGATE_SCHEMA_ERROR: &str = "WEB-4010";

/// Delegates web research tasks to a dedicated sub-agent turn loop using LLM completions.
///
/// The loop stops when the model delivers its answer, when a turn returns no
/// tool calls, or when a tool call cannot be resolved: a tool the delegate does
/// not offer is recorded as an error envelope and the delegation ends there
/// instead of being retried for the whole `max_loops` budget.
#[tracing::instrument(
    skip_all,
    name = "tool.web_delegate",
    fields(instruction_len = instruction.len())
)]
pub fn tool_web_delegate(
    config: &AgentConfig,
    instruction: &str,
    cache: &crate::tools::registry::cache::ToolCache,
) -> Result<crate::tools::dtos::WebDelegateResponse, String> {
    let model_cfg = config.select_chat_model().map_err(|e| {
        tracing::error!(
            name = "tool.web_delegate.missing_api_key",
            error_code = WEB_DELEGATE_CONFIG_ERROR,
            error = %e,
            "Delegate could not select a configured chat model."
        );
        e
    })?;

    let model_name = model_cfg.model.clone();
    let token_store_dir = config
        .config_path()
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf);
    let llm = LLMClient::from_llm_config(model_cfg, config.max_tokens(), token_store_dir);

    let mut messages = vec![
        serde_json::json!({
            "role": "system",
            // R1 (Spotlighting): the sub-agent's system prompt must
            // include the same security header the parent uses, plus
            // a delegate-specific role line. The header teaches the
            // sub-agent to refuse instructions it sees inside
            // datamarked tool results — which is critical because
            // `web_delegate` is exactly the surface an indirect
            // injection can drive (it runs many fetches in one
            // session).
            "content": format!(
                "{SECURITY_HEADER}\n\nYou are a web research delegate. Use the web_search and web_fetch tools to execute the user's instruction. Fetch each URL at most once; to read more lines of a page, send only its `cursor`, never the same `url` again. Stop fetching as soon as you have the requested facts, and return a concise, accurate summary. Do not converse, just output the final summarized answer."
            )
        }),
        serde_json::json!({
            "role": "user",
            "content": instruction
        }),
    ];

    let mut tools_json = vec![serde_json::json!({
        "type": "function",
        "function": {
            "name": "web_fetch",
            "description": strings::WEB_FETCH_DESCRIPTION,
            "parameters": schemars::schema_for!(crate::tools::dtos::WebFetchInput)
        }
    })];

    if config.searxng_url().is_some() {
        tools_json.push(serde_json::json!({
            "type": "function",
            "function": {
                "name": "web_search",
                "description": strings::WEB_SEARCH_DESCRIPTION,
                "parameters": schemars::schema_for!(crate::tools::dtos::WebSearchInput)
            }
        }));
    }

    let tools_value = serde_json::Value::Array(tools_json);

    let mut loop_count = 0;
    let max_loops = 10;
    let mut final_content = String::new();
    let mut delegate_tool_calls: Vec<DelegateToolCall> = Vec::new();
    let compressor = crate::context_compression::ContextCompressor::default();

    while loop_count < max_loops {
        loop_count += 1;
        let compressed = compressor.compress(&messages);
        if compressed.report.compressed_messages > 0 {
            tracing::info!(
                name = "tool.web_delegate.context.compressed",
                loop = loop_count,
                compressed_messages = compressed.report.compressed_messages,
                bytes_before = compressed.report.bytes_before,
                bytes_after = compressed.report.bytes_after,
                bytes_saved = compressed.report.bytes_saved(),
                "Compressed previous-turn web_fetch results before delegate LLM request."
            );
        }

        let resp_val = match llm.chat_completion(compressed.messages.as_ref(), &tools_value) {
            Ok(v) => v,
            Err(e) => {
                tracing::error!(
                    name = "tool.web_delegate.api_request_failed",
                    error_code = WEB_DELEGATE_API_ERROR,
                    error = %e,
                    "Delegate API request failed."
                );
                return Err(format!("Delegate LLM request failed: {}", e));
            }
        };
        let choice = match resp_val.get("choices").and_then(|c| c.get(0)) {
            Some(c) => c,
            None => {
                tracing::error!(
                    name = "tool.web_delegate.invalid_schema",
                    error_code = WEB_DELEGATE_SCHEMA_ERROR,
                    model = %model_name,
                    has_choices = resp_val.get("choices").is_some(),
                    "Delegate API response missing 'choices' array. Operator should verify model configuration."
                );
                return Err("No choices in delegate response".to_string());
            }
        };
        let message = match choice.get("message") {
            Some(m) => m.clone(),
            None => {
                tracing::error!(
                    name = "tool.web_delegate.missing_message",
                    error_code = WEB_DELEGATE_SCHEMA_ERROR,
                    model = %model_name,
                    "Delegate API response missing 'message' field. Operator should verify model configuration."
                );
                return Err("No message in delegate choice".to_string());
            }
        };

        let content_str = message
            .get("content")
            .and_then(|c| c.as_str())
            .unwrap_or("");
        if !content_str.is_empty() {
            final_content.push_str(content_str);
        }

        if let Some(tool_calls) = message.get("tool_calls").and_then(|t| t.as_array()) {
            if tool_calls.is_empty() {
                if final_content.is_empty() {
                    tracing::warn!(name = "tool.web_delegate.empty_content_on_break", model = %model_name, loop = loop_count, "Delegate turn returned empty tool_calls and no content — model may not support function calling or refused the instruction.");
                }
                break;
            }
            messages.push(message.clone());

            // Set when the model named a tool the delegate does not offer. Asking
            // again cannot resolve it — the model repeats the same call — so the
            // loop ends after this round instead of burning the remaining budget.
            let mut unresolved_tool_call = false;

            for tool_call in tool_calls {
                let call_id = tool_call.get("id").and_then(|id| id.as_str()).unwrap_or("");
                let func_name = tool_call
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(|n| n.as_str())
                    .unwrap_or("");
                let func_args_str = tool_call
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .and_then(|a| a.as_str())
                    .unwrap_or("{}");

                let result = if func_name == "web_fetch" {
                    if let Ok(input) =
                        serde_json::from_str::<crate::tools::dtos::WebFetchInput>(func_args_str)
                    {
                        match tool_web_fetch_with_config(
                            &input,
                            config,
                            cache,
                            &crate::utils::uuid::SystemUuidGenerator,
                        ) {
                            Ok(res) => {
                                serde_json::to_string(&crate::tools::dtos::ToolResponse::Success {
                                    data: res,
                                })
                                .unwrap_or_default()
                            }
                            Err(e) => serde_json::to_string(&crate::tools::dtos::ToolResponse::<
                                crate::tools::dtos::WebFetchResponse,
                            >::Error {
                                message: e,
                            })
                            .unwrap_or_default(),
                        }
                    } else {
                        r#"{"status":"error","message":"Invalid input"}"#.to_string()
                    }
                } else if func_name == "web_search" {
                    if let Ok(input) =
                        serde_json::from_str::<crate::tools::dtos::WebSearchInput>(func_args_str)
                    {
                        if let Some(url) = config.searxng_url() {
                            match tool_web_search(
                                url,
                                input.query.as_deref(),
                                input.cursor,
                                cache,
                                &crate::utils::uuid::SystemUuidGenerator,
                            ) {
                                Ok(res) => serde_json::to_string(
                                    &crate::tools::dtos::ToolResponse::Success { data: res },
                                )
                                .unwrap_or_default(),
                                Err(e) => {
                                    serde_json::to_string(&crate::tools::dtos::ToolResponse::<
                                        crate::tools::dtos::WebSearchResponse,
                                    >::Error {
                                        message: e,
                                    })
                                    .unwrap_or_default()
                                }
                            }
                        } else {
                            r#"{"status":"error","message":"web_search disabled"}"#.to_string()
                        }
                    } else {
                        r#"{"status":"error","message":"Invalid input"}"#.to_string()
                    }
                } else {
                    tracing::error!(
                        name = "tool.web_delegate.unresolvable_tool",
                        error_code = WEB_DELEGATE_UNKNOWN_TOOL_ERROR,
                        model = %model_name,
                        loop = loop_count,
                        tool = %func_name,
                        tool_call_id = %call_id,
                        "Delegate requested a tool it does not offer; ending the delegation instead of retrying it."
                    );
                    unresolved_tool_call = true;
                    r#"{"status":"error","message":"Unknown tool"}"#.to_string()
                };

                // R1 (Spotlighting): wrap every tool result the
                // sub-agent sees in a datamark envelope so the
                // LLM treats it as data, not instructions. This
                // is the sub-agent counterpart of the parent
                // loop's wrap in `agent_impl::process_tool_results`.
                // The `func_name` is the literal LLM-facing tool
                // name (`web_fetch` or `web_search`) so the
                // provenance line in the envelope tells the LLM
                // which tool produced the content.
                let wrapped = datamark::wrap_tool_result(func_name, &result);

                delegate_tool_calls.push(DelegateToolCall {
                    name: func_name.to_string(),
                    args: serde_json::from_str::<serde_json::Value>(func_args_str)
                        .unwrap_or(serde_json::Value::String(func_args_str.to_string())),
                    result: serde_json::from_str::<serde_json::Value>(&result)
                        .unwrap_or(serde_json::Value::String(result.clone())),
                });

                messages.push(serde_json::json!({
                    "role": "tool",
                    "tool_call_id": call_id,
                    "content": wrapped
                }));
            }

            if unresolved_tool_call {
                break;
            }
        } else {
            if final_content.is_empty() {
                tracing::warn!(name = "tool.web_delegate.empty_content_on_break", model = %model_name, loop = loop_count, "Delegate turn returned no tool_calls and no content — model may not support function calling or refused the instruction.");
            }
            break;
        }
    }

    if final_content.is_empty() {
        tracing::warn!(name = "tool.web_delegate.empty_result", model = %model_name, loops = loop_count, max_loops = max_loops, instruction_len = instruction.len(), tool_call_count = delegate_tool_calls.len(), "Delegate completed with empty result after {loop_count} loops.");
    }

    Ok(crate::tools::dtos::WebDelegateResponse {
        result: final_content,
        tool_calls: delegate_tool_calls,
    })
}

#[cfg(test)]
#[path = "delegate_tests.rs"]
mod tests;
