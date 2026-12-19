//! Unit tests for the framework-free Options dialog domain model (`ui::options`).

use std::collections::HashMap;

use super::*;
use crate::config::{AppConfig, CalDavClient, ContentLibrary, JmapClient, LlmConfig};
use crate::markdown::table_width::DeficitStrategy;

fn sample_model(model: &str, api_key: &str) -> LlmConfig {
    LlmConfig {
        model: model.to_string(),
        api_url: "https://api.example.com/v1".to_string(),
        api_key: api_key.to_string(),
        cost: Some(3),
        use_case: vec!["chat".to_string(), "vision".to_string()],
        ..Default::default()
    }
}

fn sample_jmap(token: &str) -> JmapClient {
    JmapClient {
        url: "https://jmap.example.com/session".to_string(),
        token: token.to_string(),
    }
}

fn sample_caldav(password: &str) -> CalDavClient {
    CalDavClient {
        url: "https://caldav.example.com/dav".to_string(),
        username: "alice".to_string(),
        password: password.to_string(),
    }
}

fn sample_library(name: &str, folder: &str) -> ContentLibrary {
    ContentLibrary {
        root_folder: folder.to_string(),
        name: name.to_string(),
        kind: "text".to_string(),
        readonly: false,
        priority: 5,
    }
}

fn populated_config() -> AppConfig {
    let mut cfg = AppConfig::default();
    cfg.searxng_url = Some("http://localhost:8090".to_string());
    cfg.inline_editor_enabled = true;
    cfg.table_width_strategy = DeficitStrategy::LagrangePenalty.to_config().to_string();
    cfg.models.insert(
        "zeta".to_string(),
        sample_model("zeta-v1", "sk-secret-zeta"),
    );
    cfg.models.insert(
        "alpha".to_string(),
        sample_model("alpha-v1", "sk-secret-alpha"),
    );
    cfg.jmap_clients
        .insert("work".to_string(), sample_jmap("jmap-secret-work"));
    cfg.jmap_clients
        .insert("home".to_string(), sample_jmap("jmap-secret-home"));
    cfg.caldav_clients
        .insert("team".to_string(), sample_caldav("caldav-secret-team"));
    cfg.caldav_clients
        .insert("personal".to_string(), sample_caldav("caldav-secret-pers"));
    cfg.content_libraries = vec![
        sample_library("Notes", "/vault/notes"),
        sample_library("Archive", "/vault/archive"),
    ];
    cfg
}

// ---------------------------------------------------------------------------
// Initialization, Sections, Sorting & Dirty Tracking
// ---------------------------------------------------------------------------

#[test]
fn from_config_populates_all_seven_settings_and_starts_clean() {
    let cfg = populated_config();
    let draft = OptionsDraft::from_config(&cfg);

    assert_eq!(draft.active_section, OptionsSection::General);
    assert_eq!(draft.searxng_url_input, "http://localhost:8090");
    assert!(draft.inline_editor_enabled);
    assert_eq!(draft.table_width_strategy, DeficitStrategy::LagrangePenalty);
    assert_eq!(draft.models, cfg.models);
    assert_eq!(draft.jmap_clients, cfg.jmap_clients);
    assert_eq!(draft.caldav_clients, cfg.caldav_clients);
    assert_eq!(draft.content_libraries, cfg.content_libraries);
    assert!(!draft.has_active_item_editor());
    assert!(draft.can_save());
    assert!(!draft.is_dirty(&cfg));
    assert!(draft.item_errors.is_empty());
    assert!(draft.save_error.is_none());
}

#[test]
fn options_section_all_lists_all_five_sections_in_order() {
    assert_eq!(
        OptionsSection::ALL,
        [
            OptionsSection::General,
            OptionsSection::Models,
            OptionsSection::JmapClients,
            OptionsSection::CalDavClients,
            OptionsSection::ContentLibraries,
        ]
    );
}

#[test]
fn section_item_count_returns_none_for_general_and_counts_for_lists() {
    let draft = OptionsDraft::from_config(&populated_config());
    assert_eq!(draft.section_item_count(OptionsSection::General), None);
    assert_eq!(draft.section_item_count(OptionsSection::Models), Some(2));
    assert_eq!(
        draft.section_item_count(OptionsSection::JmapClients),
        Some(2)
    );
    assert_eq!(
        draft.section_item_count(OptionsSection::CalDavClients),
        Some(2)
    );
    assert_eq!(
        draft.section_item_count(OptionsSection::ContentLibraries),
        Some(2)
    );
}

#[test]
fn sorted_name_getters_are_deterministic_and_lexicographical() {
    let draft = OptionsDraft::from_config(&populated_config());
    assert_eq!(draft.sorted_model_names(), vec!["alpha", "zeta"]);
    assert_eq!(draft.sorted_jmap_names(), vec!["home", "work"]);
    assert_eq!(draft.sorted_caldav_names(), vec!["personal", "team"]);
}

#[test]
fn is_dirty_detects_changes_to_each_of_the_seven_settings() {
    let cfg = populated_config();

    let mut d = OptionsDraft::from_config(&cfg);
    d.searxng_url_input = "https://search.example.com".to_string();
    assert!(d.is_dirty(&cfg));

    let mut d = OptionsDraft::from_config(&cfg);
    d.searxng_url_input = "   ".to_string();
    assert!(d.is_dirty(&cfg));

    let mut d = OptionsDraft::from_config(&cfg);
    d.inline_editor_enabled = !cfg.inline_editor_enabled;
    assert!(d.is_dirty(&cfg));

    let mut d = OptionsDraft::from_config(&cfg);
    d.table_width_strategy = DeficitStrategy::WaterFillRatio;
    assert!(d.is_dirty(&cfg));

    let mut d = OptionsDraft::from_config(&cfg);
    d.models.remove("alpha");
    assert!(d.is_dirty(&cfg));

    let mut d = OptionsDraft::from_config(&cfg);
    d.jmap_clients.remove("home");
    assert!(d.is_dirty(&cfg));

    let mut d = OptionsDraft::from_config(&cfg);
    d.caldav_clients.remove("team");
    assert!(d.is_dirty(&cfg));

    let mut d = OptionsDraft::from_config(&cfg);
    d.content_libraries.pop();
    assert!(d.is_dirty(&cfg));
}

#[test]
fn is_dirty_treats_none_and_whitespace_searxng_url_as_equal() {
    let mut cfg = AppConfig::default();
    cfg.searxng_url = None;
    let mut draft = OptionsDraft::from_config(&cfg);
    assert!(!draft.is_dirty(&cfg));
    draft.searxng_url_input = "   ".to_string();
    assert!(!draft.is_dirty(&cfg));
}

// ---------------------------------------------------------------------------
// General Validation & OptionsUpdate Construction
// ---------------------------------------------------------------------------

#[test]
fn validate_general_allows_blank_or_http_https_and_rejects_invalid_schemes() {
    let mut draft = OptionsDraft::from_config(&AppConfig::default());

    draft.searxng_url_input = "".to_string();
    assert!(draft.validate_general().is_empty());
    assert!(draft.can_save());

    draft.searxng_url_input = "   ".to_string();
    assert!(draft.validate_general().is_empty());

    draft.searxng_url_input = "http://localhost:8090".to_string();
    assert!(draft.validate_general().is_empty());

    draft.searxng_url_input = "https://searx.example.org/search".to_string();
    assert!(draft.validate_general().is_empty());

    for bad in [
        "localhost:8090",
        "ftp://searx.example.org",
        "http://",
        "https://",
        "https://bad url.example",
    ] {
        draft.searxng_url_input = bad.to_string();
        let errors = draft.validate_general();
        assert_eq!(
            errors,
            vec![FieldError::new(
                OptionsField::SearxngUrl,
                ValidationError::InvalidUrlScheme,
            )],
            "expected invalid URL error for {bad:?}"
        );
        assert_eq!(
            first_error_for(&errors, OptionsField::SearxngUrl),
            Some(ERR_INVALID_URL_SCHEME)
        );
        assert!(!draft.can_save());
        assert!(draft.to_options_update().is_err());
    }
}

#[test]
fn to_options_update_trims_searxng_url_and_serializes_strategy() {
    let mut draft = OptionsDraft::from_config(&populated_config());
    draft.searxng_url_input = "  https://searx.example.org  ".to_string();
    draft.inline_editor_enabled = false;
    draft.table_width_strategy = DeficitStrategy::BreakpointWaterFill;

    let update = draft.to_options_update().expect("valid update");
    assert_eq!(
        update.searxng_url.as_deref(),
        Some("https://searx.example.org")
    );
    assert!(!update.inline_editor_enabled);
    assert_eq!(update.table_width_strategy, "waterfill");
    assert_eq!(update.models.len(), 2);
    assert_eq!(update.jmap_clients.len(), 2);
    assert_eq!(update.caldav_clients.len(), 2);
    assert_eq!(update.content_libraries.len(), 2);

    draft.searxng_url_input = "   ".to_string();
    let update = draft.to_options_update().expect("blank disables searxng");
    assert_eq!(update.searxng_url, None);
}

// ---------------------------------------------------------------------------
// Secret Redaction (NFR-009) & Safe Row Summaries
// ---------------------------------------------------------------------------

#[test]
fn options_update_and_draft_debug_never_expose_secrets() {
    let cfg = populated_config();
    let mut draft = OptionsDraft::from_config(&cfg);
    let update = draft.to_options_update().expect("valid update");

    let update_debug = format!("{update:?}");
    for secret in [
        "sk-secret-zeta",
        "sk-secret-alpha",
        "jmap-secret-work",
        "jmap-secret-home",
        "caldav-secret-team",
        "caldav-secret-pers",
    ] {
        assert!(
            !update_debug.contains(secret),
            "OptionsUpdate Debug leaked secret {secret:?}: {update_debug}"
        );
    }
    assert!(update_debug.contains("[REDACTED]"));

    // Also verify in-progress item drafts redact secrets in Debug.
    draft.begin_add_model();
    draft.models_mode.draft_mut().unwrap().api_key = "sk-draft-only-secret".to_string();
    draft.begin_add_jmap_client();
    draft.jmap_mode.draft_mut().unwrap().token = "jmap-draft-only-token".to_string();
    draft.begin_add_caldav_client();
    draft.caldav_mode.draft_mut().unwrap().password = "caldav-draft-only-pass".to_string();

    let draft_debug = format!("{draft:?}");
    for secret in [
        "sk-draft-only-secret",
        "jmap-draft-only-token",
        "caldav-draft-only-pass",
        "sk-secret-alpha",
        "jmap-secret-work",
        "caldav-secret-team",
    ] {
        assert!(
            !draft_debug.contains(secret),
            "OptionsDraft Debug leaked secret {secret:?}: {draft_debug}"
        );
    }
}

#[test]
fn safe_row_summaries_omit_all_secrets_and_format_metadata() {
    let free_model = LlmConfig {
        model: "llama3".to_string(),
        api_url: "http://localhost:11434/v1".to_string(),
        api_key: "secret-model-key".to_string(),
        cost: None,
        use_case: vec!["chat".to_string()],
        ..Default::default()
    };
    let summary = OptionsDraft::format_model_summary(&free_model);
    assert!(!summary.contains("secret-model-key"));
    assert!(summary.contains("llama3"));
    assert!(summary.contains("http://localhost:11434/v1"));
    assert!(summary.contains("free"));
    assert!(summary.contains("chat"));

    let priced_model = LlmConfig {
        cost: Some(12),
        use_case: vec![],
        ..free_model
    };
    let priced_summary = OptionsDraft::format_model_summary(&priced_model);
    assert!(priced_summary.contains("cost 12"));
    assert!(priced_summary.contains("no use cases"));

    let jmap = sample_jmap("ultra-secret-jmap-token");
    let jmap_summary = OptionsDraft::format_jmap_summary(&jmap);
    assert!(!jmap_summary.contains("ultra-secret-jmap-token"));
    assert_eq!(jmap_summary, "https://jmap.example.com/session");

    let caldav = sample_caldav("ultra-secret-caldav-password");
    let caldav_summary = OptionsDraft::format_caldav_summary(&caldav);
    assert!(!caldav_summary.contains("ultra-secret-caldav-password"));
    assert_eq!(caldav_summary, "alice @ https://caldav.example.com/dav");

    let ro_lib = ContentLibrary {
        root_folder: "/docs".to_string(),
        name: "Docs".to_string(),
        kind: "text".to_string(),
        readonly: true,
        priority: 2,
    };
    let ro_summary = OptionsDraft::format_library_summary(&ro_lib);
    assert!(ro_summary.contains("/docs"));
    assert!(ro_summary.contains("text"));
    assert!(ro_summary.contains("read-only"));
    assert!(ro_summary.contains("priority 2"));

    let rw_lib = ContentLibrary {
        readonly: false,
        ..ro_lib
    };
    assert!(OptionsDraft::format_library_summary(&rw_lib).contains("writable"));
}

// ---------------------------------------------------------------------------
// Generic ListEditorMode Helpers
// ---------------------------------------------------------------------------

#[test]
fn list_editor_mode_helpers_reflect_each_variant() {
    let mut mode: ListEditorMode<String, ModelDraft> = ListEditorMode::default();
    assert!(mode.is_browsing());
    assert!(!mode.is_editing_form());
    assert!(!mode.is_confirming_remove());
    assert!(mode.draft().is_none());
    assert!(mode.draft_mut().is_none());
    assert!(mode.original_key().is_none());
    assert!(mode.confirming_remove_label().is_none());

    mode = ListEditorMode::Adding(ModelDraft::new());
    assert!(!mode.is_browsing());
    assert!(mode.is_editing_form());
    assert!(!mode.is_confirming_remove());
    assert!(mode.draft().is_some());
    assert!(mode.original_key().is_none());

    mode = ListEditorMode::Editing {
        original: "m1".to_string(),
        draft: ModelDraft::new(),
    };
    assert!(!mode.is_browsing());
    assert!(mode.is_editing_form());
    assert_eq!(mode.original_key().map(String::as_str), Some("m1"));
    assert!(mode.draft_mut().is_some());

    mode = ListEditorMode::ConfirmingRemove {
        key: "m1".to_string(),
        label: "m1".to_string(),
    };
    assert!(!mode.is_browsing());
    assert!(!mode.is_editing_form());
    assert!(mode.is_confirming_remove());
    assert_eq!(mode.confirming_remove_label(), Some("m1"));

    mode.cancel();
    assert!(mode.is_browsing());
}

// ---------------------------------------------------------------------------
// Models CRUD & Validation
// ---------------------------------------------------------------------------

#[test]
fn model_draft_default_selects_chat_only() {
    let draft = ModelDraft::new();
    assert!(draft.use_case_chat);
    assert!(!draft.use_case_embeddings);
    assert!(!draft.use_case_vision);
    assert!(draft.extra_use_cases.is_empty());
    assert!(draft.has_any_use_case());
}

#[test]
fn model_crud_add_edit_rename_and_remove_flow() {
    let mut draft = OptionsDraft::from_config(&AppConfig::default());
    draft.set_active_section(OptionsSection::Models);

    // Add valid model (with blank cost -> None, empty api_key allowed)
    draft.begin_add_model();
    assert!(draft.has_active_item_editor());
    assert!(draft.active_section_has_item_editor());
    assert!(!draft.can_save());

    {
        let form = draft.models_mode.draft_mut().unwrap();
        form.name = "  local-llm  ".to_string();
        form.model = " llama3:8b ".to_string();
        form.api_url = " http://localhost:11434/v1 ".to_string();
        form.api_key = "".to_string();
        form.cost_input = "  ".to_string();
        form.use_case_vision = true;
    }

    draft.commit_model().expect("valid model commits");
    assert!(draft.models_mode.is_browsing());
    assert!(draft.can_save());
    let stored = draft
        .models
        .get("local-llm")
        .expect("inserted under trimmed key");
    assert_eq!(stored.model, "llama3:8b");
    assert_eq!(stored.api_url, "http://localhost:11434/v1");
    assert_eq!(stored.api_key, "");
    assert_eq!(stored.cost, None);
    assert_eq!(stored.use_case, vec!["chat", "vision"]);

    // Edit and preserve unknown/custom use cases + rename key
    draft.models.get_mut("local-llm").unwrap().use_case =
        vec!["chat".to_string(), "rerank".to_string(), "code".to_string()];

    assert!(draft.begin_edit_model("local-llm"));
    {
        let form = draft.models_mode.draft_mut().unwrap();
        assert!(form.use_case_chat);
        assert!(!form.use_case_embeddings);
        assert!(!form.use_case_vision);
        assert_eq!(form.extra_use_cases, vec!["rerank", "code"]);
        form.name = "renamed-llm".to_string();
        form.cost_input = "42".to_string();
    }
    draft.commit_model().expect("rename commits cleanly");
    assert!(!draft.models.contains_key("local-llm"));
    let renamed = draft
        .models
        .get("renamed-llm")
        .expect("renamed key present");
    assert_eq!(renamed.cost, Some(42));
    assert_eq!(renamed.use_case, vec!["chat", "rerank", "code"]);

    // Remove confirmation
    assert!(!draft.begin_remove_model("missing"));
    assert!(draft.begin_remove_model("renamed-llm"));
    assert!(draft.models_mode.is_confirming_remove());
    assert!(!draft.can_save());
    assert!(draft.confirm_remove_model());
    assert!(draft.models.is_empty());
    assert!(draft.models_mode.is_browsing());
    assert!(!draft.confirm_remove_model());
}

#[test]
fn model_validation_catches_required_duplicate_url_cost_and_use_case_errors() {
    let mut draft = OptionsDraft::from_config(&populated_config());

    draft.begin_add_model();
    {
        let form = draft.models_mode.draft_mut().unwrap();
        form.name = "alpha".to_string(); // duplicate
        form.model = "   ".to_string(); // required
        form.api_url = "ws://bad".to_string(); // invalid scheme
        form.cost_input = "not-a-number".to_string(); // invalid int
        form.use_case_chat = false; // no use case
    }
    let errors = draft.commit_model().expect_err("must fail validation");
    assert_eq!(draft.item_errors, errors);
    assert!(draft.models_mode.is_editing_form());
    assert!(errors.contains(&FieldError::new(
        OptionsField::ModelName,
        ValidationError::DuplicateName
    )));
    assert!(errors.contains(&FieldError::new(
        OptionsField::ModelId,
        ValidationError::Required
    )));
    assert!(errors.contains(&FieldError::new(
        OptionsField::ModelApiUrl,
        ValidationError::InvalidUrlScheme
    )));
    assert!(errors.contains(&FieldError::new(
        OptionsField::ModelCost,
        ValidationError::InvalidInteger
    )));
    assert!(errors.contains(&FieldError::new(
        OptionsField::ModelUseCase,
        ValidationError::UseCaseRequired
    )));

    // Editing an existing model allows keeping its own key, but rejects renaming to another existing key
    assert!(draft.begin_edit_model("alpha"));
    assert!(draft.commit_model().is_ok());

    assert!(draft.begin_edit_model("alpha"));
    draft.models_mode.draft_mut().unwrap().name = "zeta".to_string();
    let dup_err = draft.commit_model().expect_err("collision with zeta");
    assert_eq!(
        dup_err,
        vec![FieldError::new(
            OptionsField::ModelName,
            ValidationError::DuplicateName
        )]
    );
    assert!(draft.models.contains_key("alpha"));
    assert!(!draft.begin_edit_model("nonexistent"));
}

// ---------------------------------------------------------------------------
// JMAP Clients CRUD & Validation
// ---------------------------------------------------------------------------

#[test]
fn jmap_crud_add_edit_rename_remove_and_validation() {
    let mut draft = OptionsDraft::from_config(&populated_config());
    draft.set_active_section(OptionsSection::JmapClients);

    // Invalid add
    draft.begin_add_jmap_client();
    let errs = draft.commit_jmap_client().expect_err("empty jmap fails");
    assert_eq!(
        errs,
        vec![
            FieldError::new(OptionsField::JmapName, ValidationError::Required),
            FieldError::new(OptionsField::JmapUrl, ValidationError::Required),
            FieldError::new(OptionsField::JmapToken, ValidationError::Required),
        ]
    );

    // Duplicate name + bad URL
    {
        let form = draft.jmap_mode.draft_mut().unwrap();
        form.name = "work".to_string();
        form.url = "imap://mail.example".to_string();
        form.token = "tok".to_string();
    }
    let errs = draft.commit_jmap_client().expect_err("dup + bad url");
    assert!(errs.contains(&FieldError::new(
        OptionsField::JmapName,
        ValidationError::DuplicateName
    )));
    assert!(errs.contains(&FieldError::new(
        OptionsField::JmapUrl,
        ValidationError::InvalidUrlScheme
    )));

    // Valid add
    {
        let form = draft.jmap_mode.draft_mut().unwrap();
        form.name = "fastmail".to_string();
        form.url = "https://api.fastmail.com/jmap/session".to_string();
        form.token = "fm-token".to_string();
    }
    draft.commit_jmap_client().expect("valid jmap adds");
    assert!(draft.jmap_clients.contains_key("fastmail"));

    // Rename on edit
    assert!(draft.begin_edit_jmap_client("fastmail"));
    draft.jmap_mode.draft_mut().unwrap().name = "fastmail-main".to_string();
    draft.commit_jmap_client().expect("rename succeeds");
    assert!(!draft.jmap_clients.contains_key("fastmail"));
    assert!(draft.jmap_clients.contains_key("fastmail-main"));

    // Remove
    assert!(!draft.begin_remove_jmap_client("missing"));
    assert!(draft.begin_remove_jmap_client("fastmail-main"));
    assert!(draft.confirm_remove_jmap_client());
    assert!(!draft.jmap_clients.contains_key("fastmail-main"));
    assert!(!draft.begin_edit_jmap_client("missing"));
}

// ---------------------------------------------------------------------------
// CalDAV Clients CRUD & Validation
// ---------------------------------------------------------------------------

#[test]
fn caldav_crud_add_edit_rename_remove_and_validation() {
    let mut draft = OptionsDraft::from_config(&populated_config());
    draft.set_active_section(OptionsSection::CalDavClients);

    // Invalid add
    draft.begin_add_caldav_client();
    let errs = draft
        .commit_caldav_client()
        .expect_err("empty caldav fails");
    assert_eq!(
        errs,
        vec![
            FieldError::new(OptionsField::CalDavName, ValidationError::Required),
            FieldError::new(OptionsField::CalDavUrl, ValidationError::Required),
            FieldError::new(OptionsField::CalDavUsername, ValidationError::Required),
            FieldError::new(OptionsField::CalDavPassword, ValidationError::Required),
        ]
    );

    // Valid add
    {
        let form = draft.caldav_mode.draft_mut().unwrap();
        form.name = "icloud".to_string();
        form.url = "https://caldav.icloud.com".to_string();
        form.username = "bob@example.com".to_string();
        form.password = "app-pass".to_string();
    }
    draft.commit_caldav_client().expect("valid caldav adds");
    assert_eq!(draft.caldav_clients["icloud"].username, "bob@example.com");

    // Duplicate rename rejected
    assert!(draft.begin_edit_caldav_client("icloud"));
    draft.caldav_mode.draft_mut().unwrap().name = "team".to_string();
    assert!(draft.commit_caldav_client().is_err());

    // Valid rename
    draft.caldav_mode.draft_mut().unwrap().name = "icloud-cal".to_string();
    draft.commit_caldav_client().expect("rename succeeds");
    assert!(!draft.caldav_clients.contains_key("icloud"));
    assert!(draft.caldav_clients.contains_key("icloud-cal"));

    // Remove
    assert!(!draft.begin_remove_caldav_client("missing"));
    assert!(draft.begin_remove_caldav_client("icloud-cal"));
    assert!(draft.confirm_remove_caldav_client());
    assert!(!draft.caldav_clients.contains_key("icloud-cal"));
    assert!(!draft.begin_edit_caldav_client("missing"));
}

// ---------------------------------------------------------------------------
// Content Libraries CRUD & Validation
// ---------------------------------------------------------------------------

#[test]
fn content_library_draft_defaults_match_serde_defaults() {
    let draft = ContentLibraryDraft::new();
    assert_eq!(draft.kind, LIBRARY_KIND_TEXT);
    assert!(draft.readonly);
    assert_eq!(draft.priority_input, "0");
}

#[test]
fn content_library_crud_preserves_custom_kind_and_validates() {
    let mut draft = OptionsDraft::from_config(&AppConfig::default());
    draft.set_active_section(OptionsSection::ContentLibraries);

    // Invalid add
    draft.begin_add_library();
    {
        let form = draft.libraries_mode.draft_mut().unwrap();
        form.name = " ".to_string();
        form.root_folder = "".to_string();
        form.kind = "".to_string();
        form.priority_input = "abc".to_string();
    }
    let errs = draft.commit_library().expect_err("invalid library fails");
    assert_eq!(
        errs,
        vec![
            FieldError::new(OptionsField::LibraryName, ValidationError::Required),
            FieldError::new(OptionsField::LibraryRootFolder, ValidationError::Required),
            FieldError::new(OptionsField::LibraryKind, ValidationError::Required),
            FieldError::new(
                OptionsField::LibraryPriority,
                ValidationError::InvalidInteger
            ),
        ]
    );

    // Empty priority reports Required
    draft.libraries_mode.draft_mut().unwrap().priority_input = "  ".to_string();
    let errs = draft.commit_library().expect_err("empty priority fails");
    assert!(errs.contains(&FieldError::new(
        OptionsField::LibraryPriority,
        ValidationError::Required
    )));

    // Valid add with negative priority and custom kind
    {
        let form = draft.libraries_mode.draft_mut().unwrap();
        form.name = "Sprites".to_string();
        form.root_folder = "/assets/sprites".to_string();
        form.kind = "audio".to_string();
        form.readonly = false;
        form.priority_input = "-5".to_string();
    }
    draft.commit_library().expect("valid library commits");
    assert_eq!(draft.content_libraries.len(), 1);
    assert_eq!(draft.content_libraries[0].kind, "audio");
    assert_eq!(draft.content_libraries[0].priority, -5);
    assert!(!draft.content_libraries[0].readonly);

    // Edit preserves custom kind
    assert!(draft.begin_edit_library(0));
    assert_eq!(draft.libraries_mode.draft().unwrap().kind, "audio");
    draft.libraries_mode.draft_mut().unwrap().name = "Audio Vault".to_string();
    draft.commit_library().expect("edit commits");
    assert_eq!(draft.content_libraries[0].name, "Audio Vault");
    assert_eq!(draft.content_libraries[0].kind, "audio");

    // Out-of-bounds guards
    assert!(!draft.begin_edit_library(99));
    assert!(!draft.begin_remove_library(99));

    // Remove
    assert!(draft.begin_remove_library(0));
    assert_eq!(
        draft.libraries_mode.confirming_remove_label(),
        Some("Audio Vault")
    );
    assert!(draft.confirm_remove_library());
    assert!(draft.content_libraries.is_empty());
    assert!(!draft.confirm_remove_library());
}

// ---------------------------------------------------------------------------
// Cancellation, Cross-Section Guard & No-Op Commits
// ---------------------------------------------------------------------------

#[test]
fn cancel_list_action_cancels_active_section_and_escape_helpers_work() {
    let mut draft = OptionsDraft::from_config(&populated_config());

    // Nothing active on General
    assert!(!draft.cancel_list_action());
    assert!(!draft.cancel_any_list_action());

    // Open model form, switch to General -> active_section_has_item_editor is false,
    // but has_active_item_editor is true and blocks can_save.
    draft.set_active_section(OptionsSection::Models);
    draft.begin_add_model();
    let _ = draft.commit_model(); // populate item_errors
    assert!(!draft.item_errors.is_empty());

    draft.set_active_section(OptionsSection::General);
    assert!(draft.has_active_item_editor());
    assert!(!draft.active_section_has_item_editor());
    assert!(!draft.can_save());
    assert!(!draft.cancel_list_action());

    // cancel_any_list_action clears it across sections
    assert!(draft.cancel_any_list_action());
    assert!(!draft.has_active_item_editor());
    assert!(draft.item_errors.is_empty());
    assert!(draft.can_save());

    // cancel_list_action on each list section
    draft.set_active_section(OptionsSection::JmapClients);
    draft.begin_add_jmap_client();
    assert!(draft.cancel_list_action());
    assert!(draft.jmap_mode.is_browsing());

    draft.set_active_section(OptionsSection::CalDavClients);
    draft.begin_add_caldav_client();
    assert!(draft.cancel_list_action());
    assert!(draft.caldav_mode.is_browsing());

    draft.set_active_section(OptionsSection::ContentLibraries);
    draft.begin_add_library();
    assert!(draft.cancel_list_action());
    assert!(draft.libraries_mode.is_browsing());
}

#[test]
fn commit_in_browsing_mode_is_safe_noop() {
    let mut draft = OptionsDraft::from_config(&AppConfig::default());
    assert!(draft.commit_model().is_ok());
    assert!(draft.commit_jmap_client().is_ok());
    assert!(draft.commit_caldav_client().is_ok());
    assert!(draft.commit_library().is_ok());
}

#[test]
fn validation_error_messages_are_non_empty_and_distinct() {
    let all = [
        ValidationError::Required.message(),
        ValidationError::InvalidUrlScheme.message(),
        ValidationError::InvalidInteger.message(),
        ValidationError::DuplicateName.message(),
        ValidationError::UseCaseRequired.message(),
    ];
    for msg in all {
        assert!(!msg.is_empty());
    }
    let unique: std::collections::HashSet<&str> = all.into_iter().collect();
    assert_eq!(unique.len(), all.len());
}

#[test]
fn model_draft_to_entry_directly_works_without_options_draft() {
    let existing: HashMap<String, LlmConfig> = HashMap::new();
    let mut draft = ModelDraft::new();
    draft.name = "claude".to_string();
    draft.model = "claude-sonnet".to_string();
    draft.api_url = "https://api.anthropic.com".to_string();
    draft.api_key = "sk-ant".to_string();
    draft.cost_input = "0".to_string();
    draft.use_case_embeddings = true;

    let (key, cfg) = draft.to_entry(&existing, None).expect("valid model");
    assert_eq!(key, "claude");
    assert_eq!(cfg.cost, Some(0));
    assert_eq!(cfg.use_case, vec!["chat", "embeddings"]);
}

#[test]
fn model_draft_preserves_chatgpt_oauth_backend_and_allows_empty_api_url() {
    let existing: HashMap<String, LlmConfig> = HashMap::new();
    let original = LlmConfig {
        model: "gpt-5".to_string(),
        backend: LlmBackendKind::ChatGptOAuth,
        api_url: String::new(),
        api_key: String::new(),
        oauth_client_id: Some("custom-client-id".to_string()),
        cost: Some(0),
        use_case: vec!["chat".to_string(), "vision".to_string()],
    };

    let draft = ModelDraft::from_entry("chatgpt", &original);
    assert_eq!(draft.backend, LlmBackendKind::ChatGptOAuth);
    assert_eq!(draft.oauth_client_id.as_deref(), Some("custom-client-id"));

    let (key, roundtrip) = draft
        .to_entry(&existing, Some("chatgpt"))
        .expect("chatgpt_oauth model with empty api_url must remain valid");
    assert_eq!(key, "chatgpt");
    assert_eq!(roundtrip, original);

    let mut bad_url = draft;
    bad_url.api_url = "ftp://invalid.example".to_string();
    let errs = bad_url.validate(&existing, Some("chatgpt"));
    assert_eq!(
        errs,
        vec![FieldError::new(
            OptionsField::ModelApiUrl,
            ValidationError::InvalidUrlScheme
        )]
    );
}
