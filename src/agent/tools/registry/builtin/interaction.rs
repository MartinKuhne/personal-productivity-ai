//! User-interaction tools (e.g. `ask_questions`) and provider for the tool registry.
//!
//! Unit tests live in the sibling `interaction_tests.rs` sidecar.

use crate::tools::Tool;
use crate::tools::context::ToolContext;
use crate::tools::dtos;
use crate::tools::provider::{RegisteredTool, ToolProvider};
use crate::tools::question::validate_and_normalize_input;
use crate::tools::registry::groups::{InternalToolGroup, ToolGroupId};
use fastmd_tool_macros::ToolDescriptor;
use std::sync::Arc;

use super::strings;

/// Tool that asks the user one or more structured questions and waits for a response.
#[derive(ToolDescriptor)]
#[tool(
    name = "ask_questions",
    desc = strings::ASK_QUESTIONS_DESCRIPTION,
    input = dtos::AskQuestionsInput,
    safety = crate::tools::Safety::Mutating,
    group = Interaction,
    execute_with = execute_ask_questions,
)]
pub(crate) struct AskQuestionsTool;

fn execute_ask_questions(
    _self: &AskQuestionsTool,
    ctx: &ToolContext,
    args: &str,
) -> Result<serde_json::Value, String> {
    let input: dtos::AskQuestionsInput =
        serde_json::from_str(args).map_err(|e| format!("Invalid args: {e}"))?;
    let request = validate_and_normalize_input(input)?;
    let response = ctx.user_question_gate().ask(request, &ctx.cancel_flag())?;
    serde_json::to_value(response).map_err(|e| format!("Failed to serialize response: {e}"))
}

/// Self-registering provider for the user-interaction tool family.
pub(crate) struct InteractionProvider;

impl ToolProvider for InteractionProvider {
    fn id(&self) -> &'static str {
        "interaction"
    }

    fn group(&self) -> ToolGroupId {
        ToolGroupId::Internal(InternalToolGroup::Interaction)
    }

    fn tools(&self) -> Vec<RegisteredTool> {
        vec![registered(AskQuestionsTool)]
    }
}

fn registered<T: Tool + 'static>(tool: T) -> RegisteredTool {
    RegisteredTool {
        descriptor: Arc::new(tool.descriptor().clone()),
        executor: Arc::new(tool),
    }
}

#[cfg(test)]
#[path = "interaction_tests.rs"]
mod tests;
