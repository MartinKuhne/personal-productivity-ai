//! Default system note templates and seeding helpers for `<system_root>/Templates`.
//!
//! Unit tests live in the sibling `templates_tests.rs` sidecar.

use std::io;
use std::path::Path;

/// Directory name under the system library root that stores note templates.
pub const TEMPLATES_DIR_NAME: &str = "Templates";

/// Sentinel filename placed in system folders so empty directories stay visible in the tree.
pub const KEEP_FILE_NAME: &str = ".keep";

/// Default filename for the appointment preparation template.
pub const APPOINTMENT_PREP_TEMPLATE_NAME: &str = "AppointmentPrep.md";

/// Default Markdown content (with YAML front matter) for the appointment preparation template.
pub const APPOINTMENT_PREP_TEMPLATE_CONTENT: &str = include_str!("templates/AppointmentPrep.md");

/// Default filename for the asset record template.
pub const ASSET_RECORD_TEMPLATE_NAME: &str = "AssetRecord.md";

/// Default Markdown content (with YAML front matter) for the asset record template.
pub const ASSET_RECORD_TEMPLATE_CONTENT: &str = include_str!("templates/AssetRecord.md");

/// Default filename for the budgeting template.
pub const BUDGETING_TEMPLATE_NAME: &str = "Budgeting.md";

/// Default Markdown content (with YAML front matter) for the budgeting template.
pub const BUDGETING_TEMPLATE_CONTENT: &str = include_str!("templates/Budgeting.md");

/// Default filename for the decision log template.
pub const DECISION_LOG_TEMPLATE_NAME: &str = "DecisionLog.md";

/// Default Markdown content (with YAML front matter) for the decision log template.
pub const DECISION_LOG_TEMPLATE_CONTENT: &str = include_str!("templates/DecisionLog.md");

/// Default filename for the document indexing template.
pub const DOCUMENT_INDEXING_TEMPLATE_NAME: &str = "DocumentIndexing.md";

/// Default Markdown content (with YAML front matter) for the document indexing template.
pub const DOCUMENT_INDEXING_TEMPLATE_CONTENT: &str = include_str!("templates/DocumentIndexing.md");

/// Default filename for the how-to runbook template.
pub const HOW_TO_RUNBOOK_TEMPLATE_NAME: &str = "HowToRunbook.md";

/// Default Markdown content (with YAML front matter) for the how-to runbook template.
pub const HOW_TO_RUNBOOK_TEMPLATE_CONTENT: &str = include_str!("templates/HowToRunbook.md");

/// Default filename for the knowledge research template.
pub const KNOWLEDGE_RESEARCH_TEMPLATE_NAME: &str = "KnowledgeResearch.md";

/// Default Markdown content (with YAML front matter) for the knowledge research template.
pub const KNOWLEDGE_RESEARCH_TEMPLATE_CONTENT: &str =
    include_str!("templates/KnowledgeResearch.md");

/// Default filename for the meal planning template.
pub const MEAL_PLANNING_TEMPLATE_NAME: &str = "MealPlanning.md";

/// Default Markdown content (with YAML front matter) for the meal planning template.
pub const MEAL_PLANNING_TEMPLATE_CONTENT: &str = include_str!("templates/MealPlanning.md");

/// Default filename for the meeting notes template.
pub const MEETING_NOTES_TEMPLATE_NAME: &str = "MeetingNotes.md";

/// Default Markdown content (with YAML front matter) for the meeting notes template.
pub const MEETING_NOTES_TEMPLATE_CONTENT: &str = include_str!("templates/MeetingNotes.md");

/// Default filename for the personal health history template.
pub const PERSONAL_HEALTH_HISTORY_TEMPLATE_NAME: &str = "PersonalHealthHistory.md";

/// Default Markdown content (with YAML front matter) for the personal health history template.
pub const PERSONAL_HEALTH_HISTORY_TEMPLATE_CONTENT: &str =
    include_str!("templates/PersonalHealthHistory.md");

/// Default filename for the person note template.
pub const PERSON_NOTE_TEMPLATE_NAME: &str = "PersonNote.md";

/// Default Markdown content (with YAML front matter) for the person note template.
pub const PERSON_NOTE_TEMPLATE_CONTENT: &str = include_str!("templates/PersonNote.md");

/// Default filename for the product research template.
pub const PRODUCT_RESEARCH_TEMPLATE_NAME: &str = "ProductResearch.md";

/// Default Markdown content (with YAML front matter) for the product research template.
pub const PRODUCT_RESEARCH_TEMPLATE_CONTENT: &str = include_str!("templates/ProductResearch.md");

/// Default filename for the project plan template.
pub const PROJECT_PLAN_TEMPLATE_NAME: &str = "ProjectPlan.md";

/// Default Markdown content (with YAML front matter) for the project plan template.
pub const PROJECT_PLAN_TEMPLATE_CONTENT: &str = include_str!("templates/ProjectPlan.md");

/// Default filename for the reading notes template.
pub const READING_NOTES_TEMPLATE_NAME: &str = "ReadingNotes.md";

/// Default Markdown content (with YAML front matter) for the reading notes template.
pub const READING_NOTES_TEMPLATE_CONTENT: &str = include_str!("templates/ReadingNotes.md");

/// Default filename for the recipe template.
pub const RECIPE_TEMPLATE_NAME: &str = "Recipe.md";

/// Default Markdown content (with YAML front matter) for the recipe template.
pub const RECIPE_TEMPLATE_CONTENT: &str = include_str!("templates/Recipe.md");

/// Default filename for the retirement planning template.
pub const RETIREMENT_PLANNING_TEMPLATE_NAME: &str = "RetirementPlanning.md";

/// Default Markdown content (with YAML front matter) for the retirement planning template.
pub const RETIREMENT_PLANNING_TEMPLATE_CONTENT: &str =
    include_str!("templates/RetirementPlanning.md");

/// Default filename for the trip planning template.
pub const TRIP_PLANNING_TEMPLATE_NAME: &str = "TripPlanning.md";

/// Default Markdown content (with YAML front matter) for the trip planning template.
pub const TRIP_PLANNING_TEMPLATE_CONTENT: &str = include_str!("templates/TripPlanning.md");

/// Default filename for the troubleshooting log template.
pub const TROUBLESHOOTING_LOG_TEMPLATE_NAME: &str = "TroubleshootingLog.md";

/// Default Markdown content (with YAML front matter) for the troubleshooting log template.
pub const TROUBLESHOOTING_LOG_TEMPLATE_CONTENT: &str =
    include_str!("templates/TroubleshootingLog.md");

/// Default filename for the weekly review template.
pub const WEEKLY_REVIEW_TEMPLATE_NAME: &str = "WeeklyReview.md";

/// Default Markdown content (with YAML front matter) for the weekly review template.
pub const WEEKLY_REVIEW_TEMPLATE_CONTENT: &str = include_str!("templates/WeeklyReview.md");

/// Returns all built-in default templates as `(filename, content)` pairs in alphabetical order.
pub fn default_templates() -> &'static [(&'static str, &'static str)] {
    &[
        (
            APPOINTMENT_PREP_TEMPLATE_NAME,
            APPOINTMENT_PREP_TEMPLATE_CONTENT,
        ),
        (ASSET_RECORD_TEMPLATE_NAME, ASSET_RECORD_TEMPLATE_CONTENT),
        (BUDGETING_TEMPLATE_NAME, BUDGETING_TEMPLATE_CONTENT),
        (DECISION_LOG_TEMPLATE_NAME, DECISION_LOG_TEMPLATE_CONTENT),
        (
            DOCUMENT_INDEXING_TEMPLATE_NAME,
            DOCUMENT_INDEXING_TEMPLATE_CONTENT,
        ),
        (
            HOW_TO_RUNBOOK_TEMPLATE_NAME,
            HOW_TO_RUNBOOK_TEMPLATE_CONTENT,
        ),
        (
            KNOWLEDGE_RESEARCH_TEMPLATE_NAME,
            KNOWLEDGE_RESEARCH_TEMPLATE_CONTENT,
        ),
        (MEAL_PLANNING_TEMPLATE_NAME, MEAL_PLANNING_TEMPLATE_CONTENT),
        (MEETING_NOTES_TEMPLATE_NAME, MEETING_NOTES_TEMPLATE_CONTENT),
        (
            PERSONAL_HEALTH_HISTORY_TEMPLATE_NAME,
            PERSONAL_HEALTH_HISTORY_TEMPLATE_CONTENT,
        ),
        (PERSON_NOTE_TEMPLATE_NAME, PERSON_NOTE_TEMPLATE_CONTENT),
        (
            PRODUCT_RESEARCH_TEMPLATE_NAME,
            PRODUCT_RESEARCH_TEMPLATE_CONTENT,
        ),
        (PROJECT_PLAN_TEMPLATE_NAME, PROJECT_PLAN_TEMPLATE_CONTENT),
        (READING_NOTES_TEMPLATE_NAME, READING_NOTES_TEMPLATE_CONTENT),
        (RECIPE_TEMPLATE_NAME, RECIPE_TEMPLATE_CONTENT),
        (
            RETIREMENT_PLANNING_TEMPLATE_NAME,
            RETIREMENT_PLANNING_TEMPLATE_CONTENT,
        ),
        (TRIP_PLANNING_TEMPLATE_NAME, TRIP_PLANNING_TEMPLATE_CONTENT),
        (
            TROUBLESHOOTING_LOG_TEMPLATE_NAME,
            TROUBLESHOOTING_LOG_TEMPLATE_CONTENT,
        ),
        (WEEKLY_REVIEW_TEMPLATE_NAME, WEEKLY_REVIEW_TEMPLATE_CONTENT),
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
