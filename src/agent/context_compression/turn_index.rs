//! Turn boundary and tool-call provenance indexing over chat message histories.
//! Unit tests live in the sibling `turn_index_tests.rs` sidecar.

use serde_json::Value;
use std::collections::{HashMap, HashSet};

const FIELD_ROLE: &str = "role";
const FIELD_TOOL_CALLS: &str = "tool_calls";
const FIELD_ID: &str = "id";
const FIELD_FUNCTION: &str = "function";
const FIELD_NAME: &str = "name";
const FIELD_ARGUMENTS: &str = "arguments";
const ROLE_ASSISTANT: &str = "assistant";
const ROLE_TOOL: &str = "tool";
const ROLE_USER: &str = "user";

/// Provenance metadata linking a `role: "tool"` result back to its originating assistant call.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCallOrigin {
    /// LLM-facing tool name from `assistant.tool_calls[].function.name`.
    pub name: String,
    /// Parsed JSON arguments from `assistant.tool_calls[].function.arguments`.
    pub arguments: Value,
    /// Zero-based index of the assistant tool-calling turn that issued this call.
    pub tool_turn_index: usize,
}

/// Index mapping message positions to completed tool-turn eligibility and call provenance.
#[derive(Debug, Clone, Default)]
pub struct HistoryTurnIndex {
    compressible_indices: HashSet<usize>,
    origins: HashMap<String, ToolCallOrigin>,
}

impl HistoryTurnIndex {
    /// Analyze `messages` to identify completed previous-turn tool results and call origins.
    ///
    /// A contiguous group of `role: "tool"` messages is considered completed (from a previous turn)
    /// only when at least one subsequent message has `role == "assistant"` or `role == "user"`.
    /// Trailing `role: "tool"` messages not yet followed by an assistant or user turn are active
    /// and never marked compressible. The newest `preserve_recent_tool_turns` completed groups are
    /// also kept verbatim.
    pub fn analyze(messages: &[Value], preserve_recent_tool_turns: usize) -> Self {
        let origins = collect_tool_call_origins(messages);
        let completed_groups = collect_completed_tool_groups(messages);

        let eligible_group_count = completed_groups
            .len()
            .saturating_sub(preserve_recent_tool_turns);
        let mut compressible_indices = HashSet::new();
        for group in completed_groups.into_iter().take(eligible_group_count) {
            compressible_indices.extend(group);
        }

        Self {
            compressible_indices,
            origins,
        }
    }

    /// Return `true` when the message at `msg_index` belongs to an eligible completed tool turn.
    pub fn is_compressible_turn(&self, msg_index: usize) -> bool {
        self.compressible_indices.contains(&msg_index)
    }

    /// Look up the originating assistant tool call metadata for `tool_call_id`.
    pub fn origin_for_tool_call(&self, tool_call_id: &str) -> Option<&ToolCallOrigin> {
        self.origins.get(tool_call_id)
    }
}

fn role_of(msg: &Value) -> Option<&str> {
    msg.get(FIELD_ROLE).and_then(|r| r.as_str())
}

fn collect_tool_call_origins(messages: &[Value]) -> HashMap<String, ToolCallOrigin> {
    let mut origins = HashMap::new();
    let mut tool_turn_index = 0usize;

    for msg in messages {
        if role_of(msg) != Some(ROLE_ASSISTANT) {
            continue;
        }
        let Some(tool_calls) = msg.get(FIELD_TOOL_CALLS).and_then(|tc| tc.as_array()) else {
            continue;
        };
        if tool_calls.is_empty() {
            continue;
        }

        for tc in tool_calls {
            let Some(call_id) = tc
                .get(FIELD_ID)
                .and_then(|id| id.as_str())
                .filter(|id| !id.is_empty())
            else {
                continue;
            };
            let func = tc.get(FIELD_FUNCTION);
            let name = func
                .and_then(|f| f.get(FIELD_NAME))
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            let arguments = parse_tool_arguments(func.and_then(|f| f.get(FIELD_ARGUMENTS)));
            origins.insert(
                call_id.to_string(),
                ToolCallOrigin {
                    name,
                    arguments,
                    tool_turn_index,
                },
            );
        }
        tool_turn_index += 1;
    }

    origins
}

fn parse_tool_arguments(raw: Option<&Value>) -> Value {
    match raw {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
        Some(v @ Value::Object(_)) => v.clone(),
        _ => Value::Null,
    }
}

fn collect_completed_tool_groups(messages: &[Value]) -> Vec<Vec<usize>> {
    let mut groups = Vec::new();
    let mut idx = 0usize;

    while idx < messages.len() {
        if role_of(&messages[idx]) != Some(ROLE_TOOL) {
            idx += 1;
            continue;
        }
        let start = idx;
        while idx < messages.len() && role_of(&messages[idx]) == Some(ROLE_TOOL) {
            idx += 1;
        }
        let end = idx - 1;
        let has_subsequent_turn = messages[end + 1..]
            .iter()
            .any(|m| matches!(role_of(m), Some(ROLE_ASSISTANT) | Some(ROLE_USER)));
        if has_subsequent_turn {
            groups.push((start..=end).collect());
        }
    }

    groups
}

#[cfg(test)]
#[path = "turn_index_tests.rs"]
mod tests;
