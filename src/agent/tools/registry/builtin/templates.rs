//! Built-in template retrieval tool implementation and provider for the tool registry.
//!
//! Unit tests live in the sibling `templates_tests.rs` sidecar.

use crate::tools::Tool;
use crate::tools::context::ToolContext;
use crate::tools::dtos;
use crate::tools::provider::{RegisteredTool, ToolProvider};
use crate::tools::registry::groups::{InternalToolGroup, ToolGroupId};
use fastmd_tool_macros::ToolDescriptor;
use std::sync::Arc;

use super::strings;

/// Tool that loads a full Markdown template from `<system_root>/Templates`.
#[derive(ToolDescriptor)]
#[tool(
    name = "get_template",
    desc = strings::GET_TEMPLATE_DESCRIPTION,
    input = dtos::GetTemplateInput,
    safety = crate::tools::Safety::ReadOnly,
    group = Filesystem,
    execute_with = execute_get_template,
)]
pub(crate) struct GetTemplateTool;

fn execute_get_template(
    _self: &GetTemplateTool,
    ctx: &ToolContext,
    args: &str,
) -> Result<serde_json::Value, String> {
    let input: dtos::GetTemplateInput =
        serde_json::from_str(args).map_err(|e| format!("Invalid args: {}", e))?;
    crate::tools::templates::tool_get_template(ctx, &input.name).map(|r| {
        serde_json::to_value(r).unwrap_or_else(|e| serde_json::json!({"error": e.to_string()}))
    })
}

/// Self-registering provider for the template retrieval family.
pub(crate) struct TemplatesProvider;

impl ToolProvider for TemplatesProvider {
    fn id(&self) -> &'static str {
        "templates"
    }

    fn group(&self) -> ToolGroupId {
        ToolGroupId::Internal(InternalToolGroup::Filesystem)
    }

    fn tools(&self) -> Vec<RegisteredTool> {
        vec![registered(GetTemplateTool)]
    }
}

fn registered<T: Tool + 'static>(tool: T) -> RegisteredTool {
    RegisteredTool {
        descriptor: Arc::new(tool.descriptor().clone()),
        executor: Arc::new(tool),
    }
}

#[cfg(test)]
#[path = "templates_tests.rs"]
mod tests;
