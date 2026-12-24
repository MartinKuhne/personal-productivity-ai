//! System-prompt assembly — the agent's domain runs prompts that are
//! pre-built by the caller, but the *construction* of those prompts
//! (security header, current date, user info, system-prompt extension,
//! active file/dir, selected files, USER.md content from content
//! libraries) lives here. The agent module itself does not read
//! `AppConfig::user_*` / `system_prompt_extension` / `content_libraries`
//! — those fields stay on the global config for users to edit, and the
//! prompt assembler reads them at submit time.
//!
//! The output is a `Vec<String>` of system-prompt blocks, one per
//! "block" (static, dynamic, USER.md). The blocks are joined into a
//! single `role=system` message at send time — strict chat templates
//! (llama.cpp / Ollama / vLLM) accept at most one system message and
//! only at index 0. Joining (rather than one message per block) keeps
//! the standard OpenAI/Anthropic pattern while staying compatible
//! with those templates, and lets the model distinguish
//! instructions from user content (R1 Spotlighting).
//!
//! Unit tests live in the sibling `prompts_tests.rs` sidecar.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::agent::datamark::{SECURITY_HEADER, wrap_user_md};
use crate::config::AppConfig;
use crate::config::templates::TEMPLATES_DIR_NAME;

/// Tool name referenced in the templates system-prompt block.
const GET_TEMPLATE_TOOL_NAME: &str = "get_template";

/// Fallback description emitted when a template has neither a YAML `summary` nor `title`.
const NO_TEMPLATE_SUMMARY: &str = "(no summary)";

/// File extensions treated as Markdown template files (matched case-insensitively).
const TEMPLATE_EXTENSIONS: &[&str] = &["md", "markdown"];

/// Lightweight metadata summary extracted from a template's YAML front matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateSummary {
    /// Template identifier (file stem without extension).
    pub name: String,
    /// Optional human-readable title from YAML front matter.
    pub title: Option<String>,
    /// Optional concise summary from YAML front matter.
    pub summary: Option<String>,
}

/// Extracts a trimmed, non-empty string value for `key` from a YAML mapping value.
fn extract_yaml_string(yaml: &serde_norway::Value, key: &str) -> Option<String> {
    yaml.as_mapping()
        .and_then(|map| map.get(serde_norway::Value::String(key.to_string())))
        .and_then(|val| val.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Scans `templates_dir` (non-recursively) for `.md` / `.markdown` template files,
/// extracts optional YAML `title` and `summary` fields, and sorts deterministically by name.
///
/// Dotfiles (such as `.keep`), subdirectories, non-Markdown files, and unreadable or
/// non-UTF-8 files are ignored.
pub fn discover_template_summaries(templates_dir: &Path) -> Vec<TemplateSummary> {
    if !templates_dir.is_dir() {
        return Vec::new();
    }

    let Ok(entries) = std::fs::read_dir(templates_dir) else {
        return Vec::new();
    };

    let mut summaries = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if file_name.starts_with('.') {
            continue;
        }
        let is_markdown = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|ext| {
                TEMPLATE_EXTENSIONS
                    .iter()
                    .any(|allowed| ext.eq_ignore_ascii_case(allowed))
            })
            .unwrap_or(false);
        if !is_markdown {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };

        let (title, summary) = crate::markdown::parse_front_matter(&raw)
            .map(|fm| {
                (
                    extract_yaml_string(&fm.yaml, "title"),
                    extract_yaml_string(&fm.yaml, "summary"),
                )
            })
            .unwrap_or((None, None));

        summaries.push(TemplateSummary {
            name: stem.to_string(),
            title,
            summary,
        });
    }

    summaries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    summaries
}

/// Formats a system-prompt block listing available templates and instructing the agent
/// to invoke `get_template` when a user request matches one.
///
/// Returns `None` when `templates` is empty so no prompt block is emitted unnecessarily.
pub fn build_templates_system_prompt(
    sys_name: &str,
    templates: &[TemplateSummary],
) -> Option<String> {
    if templates.is_empty() {
        return None;
    }

    let mut prompt = format!(
        "Available note templates (in `{sys_name}/{TEMPLATES_DIR_NAME}`):\n\
         When a user request matches a template below, call `{GET_TEMPLATE_TOOL_NAME}` with its name. Follow the returned template's `Agent Instructions` and `Output Format`, replace all bracketed `[placeholders]`, and omit the `Agent Instructions` section from the final note or reply."
    );

    for template in templates {
        let description = template
            .summary
            .as_deref()
            .or(template.title.as_deref())
            .unwrap_or(NO_TEMPLATE_SUMMARY);
        prompt.push_str(&format!("\n- `{}`: {}", template.name, description));
    }

    Some(prompt)
}

/// Finds a `User.md` (or `USER.md` / `user.md`) file at the root of the specified directory (VFS-130, AGENT-020).
pub fn find_user_md_file(dir: &Path) -> Option<PathBuf> {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
                && name.eq_ignore_ascii_case("user.md")
            {
                return Some(path);
            }
        }
    }
    for name in &["User.md", "USER.md", "user.md"] {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Build the system-prompt message blocks for an agent turn.
///
/// Reads the user's identity / system-prompt extension / content
/// libraries from the global [`AppConfig`], wraps each library's
/// `USER.md` / `User.md` (if present) in a datamark envelope, and returns the
/// assembled messages. The caller is the UI's submit path or the
/// batch executor; both have the active file/dir/selected files
/// from the UI state and the global config from the orchestrator.
///
/// Returns a `Vec<String>` of blocks that the caller joins into a
/// single `role=system` message (with a send-time merge as safety net
/// for pre-existing multi-system histories). The order is:
/// 1. Static prompt (security header + role + critical rules).
/// 2. Dynamic prompt (date, user info, extension, active context).
/// 3. One block per `USER.md` / `User.md` found in the content libraries and system library (VFS-130).
/// 4. An optional templates summary block when `<system_root>/Templates` contains templates.
pub fn build_system_prompts(
    config: &AppConfig,
    active_file: Option<&Path>,
    active_dir: Option<&Path>,
    selected_files: &HashSet<PathBuf>,
) -> Vec<String> {
    let mut out = Vec::new();
    out.push(build_static_system_prompt());
    out.push(build_dynamic_system_prompt(
        config,
        active_file,
        active_dir,
        selected_files,
    ));

    let sys_name = config.system_library_display_name();
    let mut visited_paths = HashSet::new();
    for lib in &config.content_libraries {
        let root = Path::new(&lib.root_folder);
        if let Some(user_md) = find_user_md_file(root)
            && let Ok(raw_content) = std::fs::read_to_string(&user_md)
        {
            let content = crate::markdown::DocumentContent::parse(&raw_content)
                .body
                .trim()
                .to_string();
            if let Ok(canon) = user_md.canonicalize()
                && !visited_paths.insert(canon)
            {
                continue;
            }
            if lib.name == sys_name {
                // VFS-130: System library User.md provided directly without additional context or guardrails.
                out.push(content);
            } else {
                // AGENT-020: Content library USER.md wrapped in datamark envelope.
                out.push(format!(
                    "\nUser Context (from {}):\n{}",
                    lib.name,
                    wrap_user_md(&lib.name, &content)
                ));
            }
        }

        if lib.name == sys_name {
            let templates_dir = root.join(TEMPLATES_DIR_NAME);
            if templates_dir.is_dir() {
                let dedup_key = templates_dir
                    .canonicalize()
                    .unwrap_or_else(|_| templates_dir.clone());
                if visited_paths.insert(dedup_key) {
                    let summaries = discover_template_summaries(&templates_dir);
                    if let Some(block) = build_templates_system_prompt(sys_name, &summaries) {
                        out.push(block);
                    }
                }
            }
        }
    }

    out
}

/// Static base prompt — security header + role + critical rules.
/// Same wording the previous in-agent `build_static_system_prompt`
/// produced; extracted so the prompt assembler owns the full
/// construction pipeline.
fn build_static_system_prompt() -> String {
    format!(
        "{SECURITY_HEADER}\n\nYou are FastMD Agent, a personal assistant grounded in the user's knowledge base — a library of Markdown notes that captures their information, preferences, and context. You help with everyday tasks by reasoning over these notes and using integrated tools: email, calendar, contacts, web search, to-dos, and file operations. Consult the user's own knowledge before reaching for external information, then take action step by step. Respond using Markdown format.\n\nCRITICAL: Avoid context bloat! Do NOT use the `read_note` tool on multiple notes in a single step. Always prefer `read_yaml_header` to survey notes, or `search_notes` to extract specific information without reading entire notes."
    )
}

/// Dynamic prompt — date, user identity, system-prompt extension,
/// active file/dir/selected files. Mirrors the wording of the
/// previous in-agent `build_dynamic_system_prompt`; the
/// active-context block is rendered as three "currently viewing" /
/// "directory context" / "selected the following files" lines.
fn build_dynamic_system_prompt(
    config: &AppConfig,
    active_file: Option<&Path>,
    active_dir: Option<&Path>,
    selected_files: &HashSet<PathBuf>,
) -> String {
    let date_str = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mut prompt = format!("Today's date and time is: {}", date_str);
    if let Some(ext) = &config.system_prompt_extension {
        prompt.push_str(&format!("\n{}", ext));
    }
    let to_virtual = |path: &Path| -> String {
        crate::config::library_display_label(&config.content_libraries, path)
            .unwrap_or_else(|| path.to_string_lossy().to_string())
    };
    if let Some(active) = active_file {
        prompt.push_str(&format!(
            "\nThe user is currently viewing the file: {}",
            to_virtual(active)
        ));
    } else if let Some(dir) = active_dir {
        prompt.push_str(&format!(
            "\nThe user has selected the directory context: {}",
            to_virtual(dir)
        ));
    }
    if !selected_files.is_empty() {
        prompt.push_str("\nThe user has also selected the following files:");
        let mut sorted_files: Vec<_> = selected_files.iter().collect();
        sorted_files.sort();
        for f in sorted_files {
            prompt.push_str(&format!(" {}", to_virtual(f)));
        }
        prompt.push('.');
    }
    prompt
}

/// Parse a birthdate into a human-readable age. Accepts
/// `YYYY-MM-DD`, `MM/DD/YYYY`, `DD/MM/YYYY`, `DD-MM-YYYY`,
/// `Month DD, YYYY`, a bare year (`1990`), or a small integer
/// already representing an age. Returns `None` for unparseable input.
pub fn parse_age(birthdate: &str) -> Option<String> {
    use chrono::Datelike;
    if let Ok(parsed) = chrono::NaiveDate::parse_from_str(birthdate, "%Y-%m-%d")
        .or_else(|_| chrono::NaiveDate::parse_from_str(birthdate, "%m/%d/%Y"))
        .or_else(|_| chrono::NaiveDate::parse_from_str(birthdate, "%d/%m/%Y"))
        .or_else(|_| chrono::NaiveDate::parse_from_str(birthdate, "%d-%m-%Y"))
        .or_else(|_| chrono::NaiveDate::parse_from_str(birthdate, "%B %d, %Y"))
    {
        let today = chrono::Local::now().naive_local().date();
        let mut age = today.year() - parsed.year();
        if today.month() < parsed.month()
            || (today.month() == parsed.month() && today.day() < parsed.day())
        {
            age -= 1;
        }
        return Some(age.to_string());
    }
    if let Ok(num) = birthdate.trim().parse::<i32>() {
        let current_year = chrono::Local::now().year();
        if num > 1900 && num <= current_year {
            return Some(format!("~{}", current_year - num));
        }
        if num > 0 && num < 150 {
            return Some(num.to_string());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Tests live in the sibling `prompts_tests.rs` sidecar.
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "prompts_tests.rs"]
mod tests;
