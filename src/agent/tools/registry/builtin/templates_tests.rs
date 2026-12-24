//! Tests for the `templates` registry provider and `get_template` tool wrapper.

use super::*;
use crate::config::{AgentConfigBuilder, ContentLibrary};
use crate::tools::Safety;
use crate::tools::context::ToolContextBuilder;
use crate::tools::observer::DefaultFileObserver;
use crate::tools::registry::groups::{InternalToolGroup, ToolGroupId};
use crate::tools::registry::{ToolRegistry, execute_tool};
use crate::tools::vfs::{MockVirtualFileSystem, VirtualFileSystemExt};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

fn test_ctx_with_template(filename: &str, content: &str) -> ToolContext {
    let root = "/virtual/system";
    let libs = vec![ContentLibrary {
        name: "System".to_string(),
        root_folder: root.to_string(),
        kind: "text".to_string(),
        readonly: false,
        priority: 0,
    }];
    let mock = Arc::new(MockVirtualFileSystem::with_libraries(libs.clone()));
    mock.add_file(
        Path::new(root)
            .join(crate::tools::templates::TEMPLATES_DIR_NAME)
            .join(filename),
        content.as_bytes(),
    );
    let config = AgentConfigBuilder::new()
        .with_content_libraries(libs)
        .build();
    ToolContextBuilder::new(Arc::new(config), Arc::new(DefaultFileObserver))
        .with_extension(Arc::new(VirtualFileSystemExt(mock)))
        .build()
}

#[test]
fn templates_provider_registers_get_template_in_filesystem_group() {
    let provider = TemplatesProvider;
    assert_eq!(provider.id(), "templates");
    assert_eq!(
        provider.group(),
        ToolGroupId::Internal(InternalToolGroup::Filesystem)
    );
    let tools = provider.tools();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].descriptor.name.as_ref(), "get_template");
    assert_eq!(
        tools[0].descriptor.group,
        ToolGroupId::Internal(InternalToolGroup::Filesystem)
    );
}

#[test]
fn get_template_is_read_only_and_registered_in_default_registry() {
    assert_eq!(GetTemplateTool.safety(), Safety::ReadOnly);

    let registry = ToolRegistry::new();
    let desc = registry
        .descriptor("get_template")
        .expect("get_template must be registered in ToolRegistry::new()");
    assert_eq!(desc.safety, Safety::ReadOnly);
    assert_eq!(
        desc.group,
        ToolGroupId::Internal(InternalToolGroup::Filesystem)
    );
    assert!(!desc.description.is_empty());
}

#[test]
fn get_template_schema_requires_name_property() {
    let registry = ToolRegistry::new();
    let desc = registry.descriptor("get_template").unwrap();
    let schema = &desc.parameters_schema;
    assert!(schema.is_object(), "schema must be a JSON object");
    assert!(schema["properties"]["name"].is_object());
    let required = schema["required"]
        .as_array()
        .expect("required must be an array");
    assert!(required.iter().any(|v| v.as_str() == Some("name")));
}

#[test]
fn execute_tool_round_trip_success_with_metadata() {
    let ctx = test_ctx_with_template(
        "TripPlanning.md",
        "---\ntitle: Trip Planning\nsummary: Plan a trip.\n---\n# Itinerary",
    );
    let raw = execute_tool(
        &ToolRegistry::new(),
        &ctx,
        "get_template",
        r#"{"name":"TripPlanning"}"#,
    );
    let parsed: Value = serde_json::from_str(&raw).expect("valid JSON envelope");
    assert_eq!(parsed["status"], "success");
    assert_eq!(parsed["data"]["name"], "TripPlanning");
    assert_eq!(parsed["data"]["path"], "System/Templates/TripPlanning.md");
    assert_eq!(parsed["data"]["title"], "Trip Planning");
    assert_eq!(parsed["data"]["summary"], "Plan a trip.");
    assert_eq!(parsed["data"]["content"], "# Itinerary");
}

#[test]
fn execute_tool_omits_optional_meta_when_absent() {
    let ctx = test_ctx_with_template("Plain.md", "# Plain Body");
    let raw = execute_tool(
        &ToolRegistry::new(),
        &ctx,
        "get_template",
        r#"{"name":"Plain"}"#,
    );
    let parsed: Value = serde_json::from_str(&raw).expect("valid JSON envelope");
    assert_eq!(parsed["status"], "success");
    assert!(parsed["data"].get("title").is_none());
    assert!(parsed["data"].get("summary").is_none());
    assert_eq!(parsed["data"]["content"], "# Plain Body");
}

#[test]
fn execute_tool_returns_error_on_missing_template_and_invalid_json() {
    let ctx = test_ctx_with_template("TripPlanning.md", "# Itinerary");
    let registry = ToolRegistry::new();

    let missing_raw = execute_tool(&registry, &ctx, "get_template", r#"{"name":"Unknown"}"#);
    let missing: Value = serde_json::from_str(&missing_raw).expect("valid JSON envelope");
    assert_eq!(missing["status"], "error");
    assert!(
        missing["message"]
            .as_str()
            .is_some_and(|m| m.contains("TripPlanning"))
    );

    let bad_raw = execute_tool(&registry, &ctx, "get_template", "not valid json");
    let bad: Value = serde_json::from_str(&bad_raw).expect("valid JSON envelope");
    assert_eq!(bad["status"], "error");
    assert!(
        bad["message"]
            .as_str()
            .is_some_and(|m| m.contains("Invalid args"))
    );
}
