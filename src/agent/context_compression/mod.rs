//! Non-destructive context-compression projection for previous-turn tool results.
//!
//! Requirements: AGENT-012 (agent tool-use loop), AGENT-021 (session history preservation),
//! AGENT-034..AGENT-037 (previous-turn `web_fetch` context compression).
//! Unit tests live in the sibling `mod_tests.rs` sidecar.

pub mod turn_index;
pub mod web_fetch;

use crate::datamark::EXTERNAL_DATA_START;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

pub use turn_index::{HistoryTurnIndex, ToolCallOrigin};
pub use web_fetch::{WEB_FETCH_TOOL_NAME, WebFetchCompressor};

const FIELD_ROLE: &str = "role";
const FIELD_TOOL_CALL_ID: &str = "tool_call_id";
const FIELD_CONTENT: &str = "content";
const ROLE_TOOL: &str = "tool";
const PROVENANCE_TOOL_PREFIX: &str = "provenance=tool:";

/// Policy governing whether and how historical tool results are compressed before LLM requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressionPolicy {
    /// Master switch enabling send-time compression of previous-turn tool results.
    pub enabled: bool,
    /// Number of newest completed tool turns to leave uncompressed (active unread turn is always kept).
    pub preserve_recent_tool_turns: usize,
}

impl Default for CompressionPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            preserve_recent_tool_turns: 0,
        }
    }
}

/// Byte and message accounting produced by a single [`ContextCompressor::compress`] pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompressionReport {
    /// Number of `role: "tool"` messages compressed in this pass.
    pub compressed_messages: usize,
    /// Aggregate byte length of the compressed messages' original `content` fields.
    pub bytes_before: usize,
    /// Aggregate byte length of those messages' replacement `content` fields.
    pub bytes_after: usize,
}

impl CompressionReport {
    /// Total bytes removed across all compressed messages in this pass.
    pub fn bytes_saved(&self) -> usize {
        self.bytes_before.saturating_sub(self.bytes_after)
    }
}

/// Non-destructive projection returned by [`ContextCompressor::compress`].
#[derive(Debug, Clone)]
pub struct CompressedContext<'a> {
    /// Message slice ready for LLM transmission (`Cow::Borrowed` when nothing was compressed).
    pub messages: Cow<'a, [Value]>,
    /// Compression metrics for logging and debug entries.
    pub report: CompressionReport,
}

/// Per-tool rule transforming a verbose previous-turn `role: "tool"` content string into a compact stub.
pub trait ToolResultCompressor: Send + Sync {
    /// LLM-facing tool name handled by this compressor (e.g. `web_fetch`).
    fn tool_name(&self) -> &'static str;

    /// Attempt to compress `raw_content` using optional originating `call_args`.
    ///
    /// Implementations must return `None` when the payload cannot be parsed, is an error response,
    /// is already compressed, or would not strictly shrink.
    fn compress_tool_content(&self, raw_content: &str, call_args: Option<&Value>)
    -> Option<String>;
}

/// Coordinates turn indexing and tool-specific compressors to project a compressed message slice.
pub struct ContextCompressor {
    policy: CompressionPolicy,
    rules: HashMap<&'static str, Arc<dyn ToolResultCompressor>>,
}

impl std::fmt::Debug for ContextCompressor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut rule_names: Vec<&str> = self.rules.keys().copied().collect();
        rule_names.sort_unstable();
        f.debug_struct("ContextCompressor")
            .field("policy", &self.policy)
            .field("rules", &rule_names)
            .finish()
    }
}

impl Default for ContextCompressor {
    fn default() -> Self {
        Self::new(CompressionPolicy::default())
    }
}

impl ContextCompressor {
    /// Construct a compressor with the default Iteration 1 ruleset (`web_fetch`).
    pub fn new(policy: CompressionPolicy) -> Self {
        Self::with_rules(policy, vec![Arc::new(WebFetchCompressor)])
    }

    /// Construct a compressor with an explicit list of [`ToolResultCompressor`] rules.
    pub fn with_rules(
        policy: CompressionPolicy,
        rules: Vec<Arc<dyn ToolResultCompressor>>,
    ) -> Self {
        let mut map = HashMap::with_capacity(rules.len());
        for rule in rules {
            map.insert(rule.tool_name(), rule);
        }
        Self { policy, rules: map }
    }

    /// Return the active [`CompressionPolicy`].
    pub fn policy(&self) -> &CompressionPolicy {
        &self.policy
    }

    /// Project a send-time message view with eligible previous-turn tool results compressed.
    ///
    /// Never mutates `messages`. Returns `Cow::Borrowed(messages)` with zero allocations when
    /// compression is disabled or no messages qualify.
    pub fn compress<'a>(&self, messages: &'a [Value]) -> CompressedContext<'a> {
        if !self.policy.enabled || self.rules.is_empty() || messages.is_empty() {
            return CompressedContext {
                messages: Cow::Borrowed(messages),
                report: CompressionReport::default(),
            };
        }

        let index = HistoryTurnIndex::analyze(messages, self.policy.preserve_recent_tool_turns);
        let mut owned: Option<Vec<Value>> = None;
        let mut report = CompressionReport::default();

        for (idx, msg) in messages.iter().enumerate() {
            if !index.is_compressible_turn(idx) {
                continue;
            }
            if msg.get(FIELD_ROLE).and_then(|r| r.as_str()) != Some(ROLE_TOOL) {
                continue;
            }
            let Some(raw_content) = msg.get(FIELD_CONTENT).and_then(|c| c.as_str()) else {
                continue;
            };

            let origin = msg
                .get(FIELD_TOOL_CALL_ID)
                .and_then(|id| id.as_str())
                .and_then(|id| index.origin_for_tool_call(id));

            let tool_name = origin
                .map(|o| o.name.as_str())
                .filter(|name| !name.is_empty())
                .or_else(|| infer_tool_name_from_datamark(raw_content));

            let Some(rule) = tool_name.and_then(|name| self.rules.get(name)) else {
                continue;
            };

            let call_args = origin.map(|o| &o.arguments);
            let Some(compressed_content) = rule.compress_tool_content(raw_content, call_args)
            else {
                continue;
            };

            report.compressed_messages += 1;
            report.bytes_before += raw_content.len();
            report.bytes_after += compressed_content.len();

            let buf = owned.get_or_insert_with(|| messages.to_vec());
            if let Some(obj) = buf[idx].as_object_mut() {
                obj.insert(FIELD_CONTENT.to_string(), Value::String(compressed_content));
            }
        }

        CompressedContext {
            messages: match owned {
                Some(v) => Cow::Owned(v),
                None => Cow::Borrowed(messages),
            },
            report,
        }
    }
}

fn infer_tool_name_from_datamark(content: &str) -> Option<&str> {
    let after_start = content
        .strip_prefix(EXTERNAL_DATA_START)?
        .strip_prefix('\n')?;
    let provenance_line = after_start.lines().next()?;
    let after_prefix = provenance_line.strip_prefix(PROVENANCE_TOOL_PREFIX)?;
    after_prefix.split_whitespace().next()
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
