//! Default system note templates and seeding helpers for `<system_root>/Templates`.
//!
//! Unit tests live in the sibling `templates_tests.rs` sidecar.

use std::io;
use std::path::Path;

/// Directory name under the system library root that stores note templates.
pub const TEMPLATES_DIR_NAME: &str = "Templates";

/// Sentinel filename placed in system folders so empty directories stay visible in the tree.
pub const KEEP_FILE_NAME: &str = ".keep";

/// Default filename for the knowledge research template.
pub const KNOWLEDGE_RESEARCH_TEMPLATE_NAME: &str = "KnowledgeResearch.md";

/// Default Markdown content (with YAML front matter) for the knowledge research template.
pub const KNOWLEDGE_RESEARCH_TEMPLATE_CONTENT: &str =
    include_str!("templates/KnowledgeResearch.md");

/// Default filename for the product research template.
pub const PRODUCT_RESEARCH_TEMPLATE_NAME: &str = "ProductResearch.md";

/// Default Markdown content (with YAML front matter) for the product research template.
pub const PRODUCT_RESEARCH_TEMPLATE_CONTENT: &str = include_str!("templates/ProductResearch.md");

/// Default filename for the trip planning template.
pub const TRIP_PLANNING_TEMPLATE_NAME: &str = "TripPlanning.md";

/// Default Markdown content (with YAML front matter) for the trip planning template.
pub const TRIP_PLANNING_TEMPLATE_CONTENT: &str = include_str!("templates/TripPlanning.md");

/// Default filename for the document indexing template.
pub const DOCUMENT_INDEXING_TEMPLATE_NAME: &str = "DocumentIndexing.md";

/// Default Markdown content (with YAML front matter) for the document indexing template.
pub const DOCUMENT_INDEXING_TEMPLATE_CONTENT: &str = include_str!("templates/DocumentIndexing.md");

/// Returns all built-in default templates as `(filename, content)` pairs.
pub fn default_templates() -> &'static [(&'static str, &'static str)] {
    &[
        (
            KNOWLEDGE_RESEARCH_TEMPLATE_NAME,
            KNOWLEDGE_RESEARCH_TEMPLATE_CONTENT,
        ),
        (
            PRODUCT_RESEARCH_TEMPLATE_NAME,
            PRODUCT_RESEARCH_TEMPLATE_CONTENT,
        ),
        (TRIP_PLANNING_TEMPLATE_NAME, TRIP_PLANNING_TEMPLATE_CONTENT),
        (
            DOCUMENT_INDEXING_TEMPLATE_NAME,
            DOCUMENT_INDEXING_TEMPLATE_CONTENT,
        ),
    ]
}

/// Ensures `templates_dir` exists, seeds the default templates only when creating
/// the directory for the first time, and ensures the `.keep` sentinel exists.
///
/// Leaving an existing directory's template files untouched preserves user edits
/// and deletions across restarts, matching `AppConfig::create_skills_dir`.
pub fn create_templates_dir(templates_dir: &Path) -> io::Result<()> {
    if templates_dir.exists() && !templates_dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "Templates path exists and is not a directory: {}",
                templates_dir.display()
            ),
        ));
    }

    if !templates_dir.exists() {
        std::fs::create_dir_all(templates_dir)?;
        for (filename, content) in default_templates() {
            std::fs::write(templates_dir.join(filename), content)?;
        }
    }

    seed_keep_file(templates_dir)?;
    Ok(())
}

/// Writes a `.keep` sentinel file into `dir` if it does not already exist.
fn seed_keep_file(dir: &Path) -> io::Result<()> {
    let keep = dir.join(KEEP_FILE_NAME);
    if !keep.exists() {
        std::fs::write(keep, "")?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests live in the sibling `templates_tests.rs` sidecar.
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "templates_tests.rs"]
mod tests;
