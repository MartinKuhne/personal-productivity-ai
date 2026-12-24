//! Tests for `config/templates.rs`.

use super::*;
use crate::markdown::parse_front_matter;
use tempfile::tempdir;

#[test]
fn test_default_templates_contains_all_four_expected_files() {
    let templates = default_templates();
    assert_eq!(templates.len(), 4);

    let names: Vec<&str> = templates.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        vec![
            "KnowledgeResearch.md",
            "ProductResearch.md",
            "TripPlanning.md",
            "DocumentIndexing.md",
        ]
    );
}

#[test]
fn test_all_default_templates_have_valid_front_matter_and_body() {
    for (filename, content) in default_templates() {
        let fm = parse_front_matter(content)
            .unwrap_or_else(|| panic!("{filename} must have valid YAML front matter"));

        let mapping = fm
            .yaml
            .as_mapping()
            .unwrap_or_else(|| panic!("{filename} front matter must be a YAML mapping"));

        let title = mapping
            .get(serde_norway::Value::String("title".to_string()))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        assert!(
            !title.is_empty(),
            "{filename} must have a non-empty YAML title"
        );

        let summary = mapping
            .get(serde_norway::Value::String("summary".to_string()))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        assert!(
            !summary.is_empty(),
            "{filename} must have a non-empty YAML summary"
        );

        let tags = mapping
            .get(serde_norway::Value::String("tags".to_string()))
            .and_then(|v| v.as_sequence())
            .unwrap_or_else(|| panic!("{filename} must have a YAML tags sequence"));
        assert!(
            !tags.is_empty(),
            "{filename} must include at least one YAML tag"
        );
        assert!(
            tags.iter()
                .all(|t| t.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)),
            "{filename} tags must all be non-empty strings"
        );

        assert!(
            !fm.body.trim().is_empty(),
            "{filename} must have a non-empty Markdown body"
        );
    }
}

#[test]
fn test_create_templates_dir_seeds_all_defaults_and_keep_on_fresh_dir() {
    let dir = tempdir().unwrap();
    let templates_dir = dir.path().join(TEMPLATES_DIR_NAME);
    assert!(!templates_dir.exists());

    create_templates_dir(&templates_dir).unwrap();

    assert!(templates_dir.is_dir());
    assert!(templates_dir.join(KEEP_FILE_NAME).is_file());

    for (filename, expected_content) in default_templates() {
        let path = templates_dir.join(filename);
        assert!(path.is_file(), "{filename} must be seeded");
        let actual = std::fs::read_to_string(&path).unwrap();
        assert_eq!(actual, *expected_content, "{filename} content must match");
    }
}

#[test]
fn test_create_templates_dir_preserves_edits_and_does_not_reseed_deleted_files() {
    let dir = tempdir().unwrap();
    let templates_dir = dir.path().join(TEMPLATES_DIR_NAME);

    create_templates_dir(&templates_dir).unwrap();

    // Simulate user editing one template and deleting another.
    let edited_path = templates_dir.join(PRODUCT_RESEARCH_TEMPLATE_NAME);
    let custom_content = "---\ntitle: Custom\nsummary: My custom product template\ntags: [custom]\n---\n\nCustom body.\n";
    std::fs::write(&edited_path, custom_content).unwrap();

    let deleted_path = templates_dir.join(TRIP_PLANNING_TEMPLATE_NAME);
    std::fs::remove_file(&deleted_path).unwrap();

    // Re-run seeding.
    create_templates_dir(&templates_dir).unwrap();

    assert_eq!(
        std::fs::read_to_string(&edited_path).unwrap(),
        custom_content,
        "user edits must be preserved"
    );
    assert!(
        !deleted_path.exists(),
        "deleted default template must not be re-seeded into an existing Templates directory"
    );
}

#[test]
fn test_create_templates_dir_keep_file_is_idempotent() {
    let dir = tempdir().unwrap();
    let templates_dir = dir.path().join(TEMPLATES_DIR_NAME);

    create_templates_dir(&templates_dir).unwrap();
    let keep_path = templates_dir.join(KEEP_FILE_NAME);
    std::fs::write(&keep_path, "sentinel").unwrap();

    // Second call must succeed without overwriting existing .keep.
    create_templates_dir(&templates_dir).unwrap();
    assert_eq!(std::fs::read_to_string(&keep_path).unwrap(), "sentinel");

    // Deleting .keep from an existing directory re-seeds only .keep, not deleted templates.
    std::fs::remove_file(&keep_path).unwrap();
    std::fs::remove_file(templates_dir.join(DOCUMENT_INDEXING_TEMPLATE_NAME)).unwrap();
    create_templates_dir(&templates_dir).unwrap();

    assert!(keep_path.is_file(), ".keep must be re-seeded when missing");
    assert!(
        !templates_dir.join(DOCUMENT_INDEXING_TEMPLATE_NAME).exists(),
        "deleted template must still not be re-seeded"
    );
}

#[test]
fn test_default_templates_use_lf_and_match_markdown_source_files() {
    let source_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("app")
        .join("config")
        .join("templates");
    for (filename, content) in default_templates() {
        assert!(
            !content.contains('\r'),
            "{filename} must use LF line endings (no CR)"
        );
        let source_path = source_dir.join(filename);
        let on_disk = std::fs::read_to_string(&source_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", source_path.display()));
        assert_eq!(
            *content,
            on_disk,
            "{filename} embedded content must match {}",
            source_path.display()
        );
    }
}

#[test]
fn test_create_templates_dir_fails_when_target_is_a_regular_file() {
    let dir = tempdir().unwrap();
    let blocker = dir.path().join(TEMPLATES_DIR_NAME);
    std::fs::write(&blocker, "not a directory").unwrap();

    let result = create_templates_dir(&blocker);
    assert!(
        result.is_err(),
        "create_templates_dir must fail when target path is a regular file"
    );
}
