//! Read-only template retrieval tool (`get_template`) for loading full template instructions from the system library.
//!
//! Unit tests live in the sibling `templates_tests.rs` sidecar.

use crate::tools::context::ToolContext;
use crate::tools::dtos;
use crate::utils::markdown::parse_front_matter;
use std::path::PathBuf;

/// Folder name inside the system library that stores Markdown templates.
pub const TEMPLATES_DIR_NAME: &str = "Templates";

/// NFR-004 error code emitted when reading a template file from the VFS fails.
const ERROR_CODE_READ_FAILED: &str = "TMPL-4001";

/// Structured template candidate discovered under `<system_root>/Templates`.
struct TemplateCandidate {
    stem: String,
    filename: String,
    path: PathBuf,
}

/// Parsed template metadata and body content.
struct TemplateMeta {
    title: Option<String>,
    summary: Option<String>,
    content: String,
}

/// Retrieve a template by name or YAML front-matter title from `<system_root>/Templates`.
///
/// Uses [`ToolContext::vfs`] exclusively and performs no filesystem mutations.
/// Resolution checks in order against candidates sorted case-insensitively by stem:
/// 1. Exact stem match (e.g. `"TripPlanning"`).
/// 2. Exact filename match (e.g. `"TripPlanning.md"`).
/// 3. Case-insensitive stem or filename match (stripping an optional `.md`/`.markdown` suffix).
/// 4. Case-insensitive YAML front-matter `title` match.
pub fn tool_get_template(
    ctx: &ToolContext,
    name: &str,
) -> Result<dtos::GetTemplateResponse, String> {
    let query = validate_template_name(name)?;
    let (sys_name, sys_root) = resolve_system_library(ctx)?;
    let templates_dir = sys_root.join(TEMPLATES_DIR_NAME);
    let candidates = list_template_candidates(ctx, &templates_dir, &sys_name)?;

    if candidates.is_empty() {
        return Err(format!(
            "No templates were found in '{sys_name}/{TEMPLATES_DIR_NAME}'."
        ));
    }

    if let Some(candidate) = find_by_name(&candidates, query) {
        let raw = read_template_file(ctx, candidate, &sys_name)?;
        let meta = extract_template_meta(raw);
        return Ok(build_response(&sys_name, candidate, meta));
    }

    if let Some((candidate, meta)) = find_by_yaml_title(ctx, &candidates, query) {
        return Ok(build_response(&sys_name, candidate, meta));
    }

    let available = candidates
        .iter()
        .map(|c| c.stem.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "Template '{query}' was not found in '{sys_name}/{TEMPLATES_DIR_NAME}'. Available templates: {available}."
    ))
}

fn validate_template_name(name: &str) -> Result<&str, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Template name must not be empty.".to_string());
    }
    if trimmed.contains('\0') {
        return Err("Template name must not contain null bytes.".to_string());
    }
    if trimmed.contains('/') || trimmed.contains('\\') {
        return Err(
            "Template name must not contain path separators ('/' or '\\'). Pass the template name only."
                .to_string(),
        );
    }
    if trimmed.contains("..") {
        return Err("Template name must not contain '..'.".to_string());
    }
    if trimmed.starts_with('.') {
        return Err("Template name must not start with '.'.".to_string());
    }
    Ok(trimmed)
}

fn resolve_system_library(ctx: &ToolContext) -> Result<(String, PathBuf), String> {
    let sys_name = ctx.config.system_library_display_name();
    let lib = ctx
        .config
        .content_libraries()
        .iter()
        .find(|l| l.name == sys_name)
        .ok_or_else(|| {
            format!("System library '{sys_name}' is not configured, so templates cannot be loaded.")
        })?;
    Ok((lib.name.clone(), PathBuf::from(&lib.root_folder)))
}

fn list_template_candidates(
    ctx: &ToolContext,
    templates_dir: &std::path::Path,
    sys_name: &str,
) -> Result<Vec<TemplateCandidate>, String> {
    let entries = ctx.vfs().read_dir(templates_dir).map_err(|e| {
        format!(
            "No templates directory is available at '{sys_name}/{TEMPLATES_DIR_NAME}': {e}. Available templates: none."
        )
    })?;

    let mut candidates = Vec::new();
    for entry in entries {
        if !entry.is_file {
            continue;
        }
        let Some(filename) = entry.path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if filename.starts_with('.') {
            continue;
        }
        if !is_markdown_path(&entry.path) {
            continue;
        }
        let Some(stem) = entry.path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        candidates.push(TemplateCandidate {
            stem: stem.to_string(),
            filename: filename.to_string(),
            path: entry.path,
        });
    }

    candidates.sort_by(|a, b| {
        a.stem
            .to_lowercase()
            .cmp(&b.stem.to_lowercase())
            .then_with(|| a.stem.cmp(&b.stem))
            .then_with(|| a.filename.cmp(&b.filename))
    });
    Ok(candidates)
}

fn is_markdown_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
}

fn strip_markdown_extension(value: &str) -> &str {
    if value.len() > 9 && value[value.len() - 9..].eq_ignore_ascii_case(".markdown") {
        &value[..value.len() - 9]
    } else if value.len() > 3 && value[value.len() - 3..].eq_ignore_ascii_case(".md") {
        &value[..value.len() - 3]
    } else {
        value
    }
}

fn find_by_name<'a>(
    candidates: &'a [TemplateCandidate],
    query: &str,
) -> Option<&'a TemplateCandidate> {
    if let Some(c) = candidates.iter().find(|c| c.stem == query) {
        return Some(c);
    }
    if let Some(c) = candidates.iter().find(|c| c.filename == query) {
        return Some(c);
    }
    let query_stem = strip_markdown_extension(query);
    candidates.iter().find(|c| {
        c.stem.eq_ignore_ascii_case(query)
            || c.filename.eq_ignore_ascii_case(query)
            || c.stem.eq_ignore_ascii_case(query_stem)
    })
}

fn find_by_yaml_title<'a>(
    ctx: &ToolContext,
    candidates: &'a [TemplateCandidate],
    query: &str,
) -> Option<(&'a TemplateCandidate, TemplateMeta)> {
    for candidate in candidates {
        match ctx.vfs().read_to_string(&candidate.path) {
            Ok(raw) => {
                let meta = extract_template_meta(raw);
                if meta
                    .title
                    .as_deref()
                    .is_some_and(|title| title.eq_ignore_ascii_case(query))
                {
                    return Some((candidate, meta));
                }
            }
            Err(e) => {
                tracing::error!(
                    name = "tool.templates.read_failed",
                    error_code = ERROR_CODE_READ_FAILED,
                    path = %candidate.path.display(),
                    error = %e,
                    "Failed to read template file while matching front-matter title."
                );
            }
        }
    }
    None
}

fn read_template_file(
    ctx: &ToolContext,
    candidate: &TemplateCandidate,
    sys_name: &str,
) -> Result<String, String> {
    ctx.vfs().read_to_string(&candidate.path).map_err(|e| {
        tracing::error!(
            name = "tool.templates.read_failed",
            error_code = ERROR_CODE_READ_FAILED,
            path = %candidate.path.display(),
            error = %e,
            "Failed to read template file from VFS."
        );
        format!(
            "Failed to read template '{}' at '{}': {e}",
            candidate.stem,
            virtual_template_path(sys_name, &candidate.filename)
        )
    })
}

fn extract_template_meta(raw: String) -> TemplateMeta {
    if let Some(fm) = parse_front_matter(&raw) {
        let title = extract_yaml_string(&fm.yaml, "title");
        let summary = extract_yaml_string(&fm.yaml, "summary");
        let content = fm.body.trim_start().to_string();
        TemplateMeta {
            title,
            summary,
            content,
        }
    } else {
        TemplateMeta {
            title: None,
            summary: None,
            content: raw,
        }
    }
}

fn extract_yaml_string(yaml: &serde_norway::Value, key: &str) -> Option<String> {
    yaml.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn virtual_template_path(sys_name: &str, filename: &str) -> String {
    format!("{sys_name}/{TEMPLATES_DIR_NAME}/{filename}")
}

fn build_response(
    sys_name: &str,
    candidate: &TemplateCandidate,
    meta: TemplateMeta,
) -> dtos::GetTemplateResponse {
    dtos::GetTemplateResponse {
        name: candidate.stem.clone(),
        path: virtual_template_path(sys_name, &candidate.filename),
        title: meta.title,
        summary: meta.summary,
        content: meta.content,
    }
}

#[cfg(test)]
#[path = "templates_tests.rs"]
mod tests;
