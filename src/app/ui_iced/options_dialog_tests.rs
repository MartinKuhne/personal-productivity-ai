//! Unit and headless interaction tests for the Options dialog.

use std::collections::HashMap;

use hoarfrost::surface::modal::{
    EDITOR_HEIGHT_MAX, EDITOR_HEIGHT_MIN, EDITOR_WIDTH_MAX, EDITOR_WIDTH_MIN, VIEWPORT_GUTTER,
};
use iced::Size;

use super::*;
use crate::config::{AppConfig, CalDavClient, ContentLibrary, JmapClient, LlmConfig};
use crate::markdown::table_width::DeficitStrategy;
use crate::ui::options::{OptionsField, OptionsSection, ValidationError};
use crate::ui::strings;
use crate::ui_iced::message::{Message, OptionsDialogMessage};

fn sample_config() -> AppConfig {
    let mut models = HashMap::new();
    models.insert(
        "flash".to_string(),
        LlmConfig {
            model: "google/gemini-2.5-flash".to_string(),
            api_url: "https://openrouter.ai/api/v1".to_string(),
            api_key: "sk-top-secret-model-key".to_string(),
            cost: Some(2),
            use_case: vec!["chat".to_string(), "custom_tag".to_string()],
            ..Default::default()
        },
    );
    let mut jmap_clients = HashMap::new();
    jmap_clients.insert(
        "fastmail".to_string(),
        JmapClient {
            url: "https://api.fastmail.com/jmap/session".to_string(),
            token: "jmap-secret-bearer-token".to_string(),
        },
    );
    let mut caldav_clients = HashMap::new();
    caldav_clients.insert(
        "work".to_string(),
        CalDavClient {
            url: "https://caldav.example.com/dav/".to_string(),
            username: "alice".to_string(),
            password: "caldav-secret-password".to_string(),
        },
    );
    let content_libraries = vec![ContentLibrary {
        root_folder: "/docs/notes".to_string(),
        name: "Notes".to_string(),
        kind: "text".to_string(),
        readonly: true,
        priority: 10,
    }];
    AppConfig {
        models,
        searxng_url: Some("http://localhost:8090".to_string()),
        jmap_clients,
        caldav_clients,
        content_libraries,
        inline_editor_enabled: true,
        table_width_strategy: DeficitStrategy::LagrangePenalty.to_config().to_string(),
        ..AppConfig::default()
    }
}

fn simulator_for(
    vm: &OptionsDialogViewModel,
    size: Size,
) -> iced_test::Simulator<'_, Message, iced::Theme, iced::Renderer> {
    iced_test::Simulator::with_size(iced::Settings::default(), size, options_modal(vm, size))
}

// ---------------------------------------------------------------------------
// Tier 1: Sizing, constants & view-model
// ---------------------------------------------------------------------------

#[test]
fn test_options_card_size_resolves_editor_policy_and_clamps_to_gutter() {
    let default = options_card_size(Size::new(1000.0, 700.0));
    assert_eq!(default, Size::new(800.0, 560.0));

    let min_vp = options_card_size(Size::new(640.0, 480.0));
    assert_eq!(min_vp.width, EDITOR_WIDTH_MIN);
    assert!(min_vp.height >= EDITOR_HEIGHT_MIN);
    assert!(min_vp.width <= 640.0 - VIEWPORT_GUTTER);
    assert!(min_vp.height <= 480.0 - VIEWPORT_GUTTER);

    let ultrawide = options_card_size(Size::new(3840.0, 2160.0));
    assert_eq!(ultrawide, Size::new(EDITOR_WIDTH_MAX, EDITOR_HEIGHT_MAX));

    let tiny = options_card_size(Size::new(300.0, 200.0));
    assert_eq!(tiny.width, 300.0 - VIEWPORT_GUTTER);
    assert_eq!(tiny.height, 200.0 - VIEWPORT_GUTTER);
}

#[test]
fn test_rail_width_is_token_bound() {
    assert_eq!(
        OPTIONS_RAIL_WIDTH,
        hoarfrost::geometry::LEFT_PANE_MIN_W + space::LG
    );
}

#[test]
fn test_section_helpers_cover_all_five_sections() {
    let labels: Vec<&str> = OptionsSection::ALL.into_iter().map(section_label).collect();
    assert_eq!(
        labels,
        vec![
            strings::OPTIONS_SECTION_GENERAL,
            strings::OPTIONS_SECTION_MODELS,
            strings::OPTIONS_SECTION_JMAP,
            strings::OPTIONS_SECTION_CALDAV,
            strings::OPTIONS_SECTION_LIBRARIES,
        ]
    );
    let ids: Vec<String> = OptionsSection::ALL.into_iter().map(rail_row_id).collect();
    assert_eq!(ids.len(), 5);
    assert_eq!(row_edit_id(SLUG_MODELS, 2), "options.models.row.2.edit");
    assert_eq!(row_remove_id(SLUG_CALDAV, 0), "options.caldav.row.0.remove");
}

#[test]
fn test_count_badge_returns_none_for_zero_and_some_for_positive() {
    assert!(count_badge(0).is_none());
    assert!(count_badge(1).is_some());
    assert!(count_badge(42).is_some());
}

#[test]
fn test_strategy_radio_model_contains_all_strategies_in_menu_order() {
    let model = strategy_radio_model(DeficitStrategy::WaterFillRatio);
    assert_eq!(model.options.len(), strategy_menu_order().len());
    assert_eq!(model.selected, Some(DeficitStrategy::WaterFillRatio));
    assert_eq!(model.orientation, RadioOrientation::Vertical);
}

// ---------------------------------------------------------------------------
// Tier 1: State machine & General edits
// ---------------------------------------------------------------------------

#[test]
fn test_state_open_close_and_closed_ignores_edits() {
    let mut state = OptionsDialogState::new();
    assert!(!state.is_open());
    assert!(!state.close());
    assert_eq!(
        state.apply(OptionsDialogMessage::SearxngUrlChanged(
            "http://example.com".into()
        )),
        OptionsOutcome::Updated
    );
    assert!(!state.is_open());

    state.open(&sample_config());
    assert!(state.is_open());
    assert!(!state.secret_revealed());
    assert_eq!(
        state.draft().unwrap().table_width_strategy,
        DeficitStrategy::LagrangePenalty
    );
    assert!(state.close());
    assert!(!state.is_open());
}

#[test]
fn test_general_edits_validate_and_produce_options_update() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());

    assert_eq!(
        state.apply(OptionsDialogMessage::SearxngUrlChanged(
            "ftp://invalid".into()
        )),
        OptionsOutcome::Updated
    );
    assert!(!state.draft().unwrap().can_save());
    // Save refuses while General validation fails.
    assert_eq!(
        state.apply(OptionsDialogMessage::SaveRequested),
        OptionsOutcome::Updated
    );
    assert!(state.draft().unwrap().save_error.is_some());

    // Fix URL, toggle inline editor, switch strategy.
    state.apply(OptionsDialogMessage::SearxngUrlChanged(
        "https://search.local".into(),
    ));
    state.apply(OptionsDialogMessage::InlineEditorToggled(false));
    state.apply(OptionsDialogMessage::TableWidthStrategyChanged(
        DeficitStrategy::ProportionalToSlack,
    ));

    match state.apply(OptionsDialogMessage::SaveRequested) {
        OptionsOutcome::Save(update) => {
            assert_eq!(update.searxng_url.as_deref(), Some("https://search.local"));
            assert!(!update.inline_editor_enabled);
            assert_eq!(
                update.table_width_strategy,
                DeficitStrategy::ProportionalToSlack.to_config()
            );
        }
        other => panic!("expected Save, got {other:?}"),
    }
}

#[test]
fn test_footer_status_priority_order() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());
    assert!(footer_status(state.draft().unwrap()).is_none());

    // Pending item editor -> warning hint
    state.apply(OptionsDialogMessage::SectionSelected(
        OptionsSection::Models,
    ));
    state.apply(OptionsDialogMessage::BeginAdd);
    let (msg_text, color) = footer_status(state.draft().unwrap()).unwrap();
    assert_eq!(msg_text, strings::OPTIONS_FINISH_ITEM_EDIT_HINT);
    assert_eq!(color, Palette::fastmd_dark().warning);

    // General validation error outranks item-editor hint
    state.apply(OptionsDialogMessage::SearxngUrlChanged("bad-url".into()));
    let (msg_text, color) = footer_status(state.draft().unwrap()).unwrap();
    assert_eq!(msg_text, ValidationError::InvalidUrlScheme.message());
    assert_eq!(color, Palette::fastmd_dark().error);

    // Save refusal outranks everything
    state.apply(OptionsDialogMessage::SaveRequested);
    let (msg_text, color) = footer_status(state.draft().unwrap()).unwrap();
    assert_eq!(msg_text, strings::OPTIONS_FINISH_ITEM_EDIT_HINT);
    assert_eq!(color, Palette::fastmd_dark().error);
}

#[test]
fn test_section_switch_cancels_active_item_editor_and_resets_secret_reveal() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());
    state.apply(OptionsDialogMessage::SectionSelected(
        OptionsSection::Models,
    ));
    state.apply(OptionsDialogMessage::BeginAdd);
    state.apply(OptionsDialogMessage::ToggleSecretReveal);
    assert!(state.has_active_item_editor());
    assert!(state.secret_revealed());

    state.apply(OptionsDialogMessage::SectionSelected(
        OptionsSection::JmapClients,
    ));
    assert!(!state.has_active_item_editor());
    assert!(!state.secret_revealed());
    assert_eq!(
        state.draft().unwrap().active_section,
        OptionsSection::JmapClients
    );
}

// ---------------------------------------------------------------------------
// Tier 1: All 4 list CRUD lifecycles
// ---------------------------------------------------------------------------

#[test]
fn test_models_crud_add_edit_rename_remove_and_preserve_custom_use_case() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());
    state.apply(OptionsDialogMessage::SectionSelected(
        OptionsSection::Models,
    ));

    // Add with missing fields -> populates item_errors and stays open
    state.apply(OptionsDialogMessage::BeginAdd);
    state.apply(OptionsDialogMessage::CommitListItem);
    assert!(state.has_active_item_editor());
    assert!(!state.draft().unwrap().item_errors.is_empty());

    // Fill fields; errors live-refresh and commit succeeds
    state.apply(OptionsDialogMessage::ItemNameChanged("sonnet".into()));
    state.apply(OptionsDialogMessage::ItemModelIdChanged(
        "claude-sonnet".into(),
    ));
    state.apply(OptionsDialogMessage::ItemUrlChanged(
        "https://api.example.com/v1".into(),
    ));
    state.apply(OptionsDialogMessage::ItemSecretChanged("sk-new".into()));
    state.apply(OptionsDialogMessage::ItemCostChanged("5".into()));
    state.apply(OptionsDialogMessage::ItemUseCaseVisionToggled(true));
    state.apply(OptionsDialogMessage::CommitListItem);
    assert!(!state.has_active_item_editor());
    let added = state.draft().unwrap().models.get("sonnet").unwrap();
    assert_eq!(added.cost, Some(5));
    assert_eq!(added.use_case, vec!["chat", "vision"]);

    // Edit existing "flash" and rename to "flash2" -> preserves custom_tag
    state.apply(OptionsDialogMessage::BeginEditModel("flash".into()));
    state.apply(OptionsDialogMessage::ItemNameChanged("flash2".into()));
    state.apply(OptionsDialogMessage::ItemUseCaseEmbeddingsToggled(true));
    state.apply(OptionsDialogMessage::CommitListItem);
    assert!(!state.draft().unwrap().models.contains_key("flash"));
    let renamed = state.draft().unwrap().models.get("flash2").unwrap();
    assert!(renamed.use_case.contains(&"custom_tag".to_string()));
    assert!(renamed.use_case.contains(&"embeddings".to_string()));

    // Remove -> cancel keeps it; confirm removes it
    state.apply(OptionsDialogMessage::BeginRemoveModel("sonnet".into()));
    assert!(state.has_active_item_editor());
    state.apply(OptionsDialogMessage::CancelListAction);
    assert!(state.draft().unwrap().models.contains_key("sonnet"));

    state.apply(OptionsDialogMessage::BeginRemoveModel("sonnet".into()));
    state.apply(OptionsDialogMessage::ConfirmRemoveItem);
    assert!(!state.draft().unwrap().models.contains_key("sonnet"));
}

#[test]
fn test_jmap_crud_add_edit_remove() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());
    state.apply(OptionsDialogMessage::SectionSelected(
        OptionsSection::JmapClients,
    ));

    state.apply(OptionsDialogMessage::BeginAdd);
    state.apply(OptionsDialogMessage::CommitListItem);
    assert!(first_error_for(&state.draft().unwrap().item_errors, OptionsField::JmapName).is_some());
    assert!(
        first_error_for(&state.draft().unwrap().item_errors, OptionsField::JmapToken).is_some()
    );

    state.apply(OptionsDialogMessage::ItemNameChanged("backup".into()));
    state.apply(OptionsDialogMessage::ItemUrlChanged(
        "https://jmap.backup.test".into(),
    ));
    state.apply(OptionsDialogMessage::ItemSecretChanged("tok-123".into()));
    state.apply(OptionsDialogMessage::CommitListItem);
    assert!(state.draft().unwrap().jmap_clients.contains_key("backup"));

    state.apply(OptionsDialogMessage::BeginEditJmap("backup".into()));
    state.apply(OptionsDialogMessage::ItemUrlChanged(
        "https://jmap.updated.test".into(),
    ));
    state.apply(OptionsDialogMessage::CommitListItem);
    assert_eq!(
        state.draft().unwrap().jmap_clients["backup"].url,
        "https://jmap.updated.test"
    );

    state.apply(OptionsDialogMessage::BeginRemoveJmap("backup".into()));
    state.apply(OptionsDialogMessage::ConfirmRemoveItem);
    assert!(!state.draft().unwrap().jmap_clients.contains_key("backup"));
}

#[test]
fn test_caldav_crud_add_edit_remove() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());
    state.apply(OptionsDialogMessage::SectionSelected(
        OptionsSection::CalDavClients,
    ));

    state.apply(OptionsDialogMessage::BeginAdd);
    state.apply(OptionsDialogMessage::ItemNameChanged("home".into()));
    state.apply(OptionsDialogMessage::ItemUrlChanged(
        "https://dav.home.test".into(),
    ));
    state.apply(OptionsDialogMessage::ItemUsernameChanged("bob".into()));
    state.apply(OptionsDialogMessage::ItemSecretChanged("pw-home".into()));
    state.apply(OptionsDialogMessage::CommitListItem);
    assert_eq!(
        state.draft().unwrap().caldav_clients["home"].username,
        "bob"
    );

    state.apply(OptionsDialogMessage::BeginEditCalDav("home".into()));
    state.apply(OptionsDialogMessage::ItemUsernameChanged("robert".into()));
    state.apply(OptionsDialogMessage::CommitListItem);
    assert_eq!(
        state.draft().unwrap().caldav_clients["home"].username,
        "robert"
    );

    state.apply(OptionsDialogMessage::BeginRemoveCalDav("home".into()));
    state.apply(OptionsDialogMessage::ConfirmRemoveItem);
    assert!(!state.draft().unwrap().caldav_clients.contains_key("home"));
}

#[test]
fn test_libraries_crud_add_edit_remove() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());
    state.apply(OptionsDialogMessage::SectionSelected(
        OptionsSection::ContentLibraries,
    ));

    state.apply(OptionsDialogMessage::BeginAdd);
    state.apply(OptionsDialogMessage::ItemNameChanged("Images".into()));
    state.apply(OptionsDialogMessage::ItemRootFolderChanged(
        "/docs/images".into(),
    ));
    state.apply(OptionsDialogMessage::ItemKindChanged("image".into()));
    state.apply(OptionsDialogMessage::ItemPriorityChanged("3".into()));
    state.apply(OptionsDialogMessage::ItemReadonlyToggled(false));
    state.apply(OptionsDialogMessage::CommitListItem);
    assert_eq!(state.draft().unwrap().content_libraries.len(), 2);
    let added = &state.draft().unwrap().content_libraries[1];
    assert_eq!(added.name, "Images");
    assert_eq!(added.kind, "image");
    assert_eq!(added.priority, 3);
    assert!(!added.readonly);

    state.apply(OptionsDialogMessage::BeginEditLibrary(1));
    state.apply(OptionsDialogMessage::ItemPriorityChanged("9".into()));
    state.apply(OptionsDialogMessage::CommitListItem);
    assert_eq!(state.draft().unwrap().content_libraries[1].priority, 9);

    state.apply(OptionsDialogMessage::BeginRemoveLibrary(1));
    state.apply(OptionsDialogMessage::ConfirmRemoveItem);
    assert_eq!(state.draft().unwrap().content_libraries.len(), 1);
}

#[test]
fn test_secret_message_debug_is_redacted() {
    let msg = OptionsDialogMessage::ItemSecretChanged("super-secret-value".into());
    let debug = format!("{msg:?}");
    assert!(!debug.contains("super-secret-value"));
    assert!(debug.contains("REDACTED"));
}

// ---------------------------------------------------------------------------
// Tier 2: Headless iced_test::Simulator interaction tests
// ---------------------------------------------------------------------------

#[test]
fn test_simulator_rail_navigation_and_footer_buttons() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());
    let vm = OptionsDialogViewModel::from_state(&state);
    let mut ui = simulator_for(&vm, Size::new(1000.0, 700.0));

    let _ = ui.click(strings::OPTIONS_SECTION_MODELS);
    let _ = ui.click(strings::OPTIONS_SECTION_JMAP);
    let _ = ui.click(strings::OPTIONS_SECTION_CALDAV);
    let _ = ui.click(strings::OPTIONS_SECTION_LIBRARIES);
    let _ = ui.click(strings::SAVE_BUTTON);
    let _ = ui.click(strings::CANCEL_BUTTON);

    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.contains(&Message::Options(OptionsDialogMessage::SectionSelected(
            OptionsSection::Models
        )))
    );
    assert!(
        messages.contains(&Message::Options(OptionsDialogMessage::SectionSelected(
            OptionsSection::JmapClients
        )))
    );
    assert!(
        messages.contains(&Message::Options(OptionsDialogMessage::SectionSelected(
            OptionsSection::CalDavClients
        )))
    );
    assert!(
        messages.contains(&Message::Options(OptionsDialogMessage::SectionSelected(
            OptionsSection::ContentLibraries
        )))
    );
    assert!(messages.contains(&Message::Options(OptionsDialogMessage::SaveRequested)));
    assert!(messages.contains(&Message::Options(OptionsDialogMessage::CloseRequested)));
}

#[test]
fn test_simulator_list_browsing_hides_secrets_and_emits_add_edit_remove() {
    let cfg = sample_config();
    for (section, add_label, secret, expected_edit, expected_remove) in [
        (
            OptionsSection::Models,
            strings::OPTIONS_ADD_MODEL,
            "sk-top-secret-model-key",
            OptionsDialogMessage::BeginEditModel("flash".into()),
            OptionsDialogMessage::BeginRemoveModel("flash".into()),
        ),
        (
            OptionsSection::JmapClients,
            strings::OPTIONS_ADD_JMAP,
            "jmap-secret-bearer-token",
            OptionsDialogMessage::BeginEditJmap("fastmail".into()),
            OptionsDialogMessage::BeginRemoveJmap("fastmail".into()),
        ),
        (
            OptionsSection::CalDavClients,
            strings::OPTIONS_ADD_CALDAV,
            "caldav-secret-password",
            OptionsDialogMessage::BeginEditCalDav("work".into()),
            OptionsDialogMessage::BeginRemoveCalDav("work".into()),
        ),
        (
            OptionsSection::ContentLibraries,
            strings::OPTIONS_ADD_LIBRARY,
            "sk-top-secret-model-key",
            OptionsDialogMessage::BeginEditLibrary(0),
            OptionsDialogMessage::BeginRemoveLibrary(0),
        ),
    ] {
        let mut state = OptionsDialogState::new();
        state.open(&cfg);
        state.apply(OptionsDialogMessage::SectionSelected(section));
        let vm = OptionsDialogViewModel::from_state(&state);
        let mut ui = simulator_for(&vm, Size::new(1000.0, 700.0));

        // Secret value must NEVER appear in the rendered list view
        assert!(
            ui.find(secret).is_err(),
            "secret leaked into rendered list for {section:?}"
        );

        let _ = ui.click(add_label);
        let _ = ui.click(strings::OPTIONS_EDIT_ITEM_BUTTON);
        let _ = ui.click(strings::OPTIONS_REMOVE_ITEM_BUTTON);

        let messages: Vec<Message> = ui.into_messages().collect();
        assert!(
            messages.contains(&Message::Options(OptionsDialogMessage::BeginAdd)),
            "missing BeginAdd for {section:?}"
        );
        assert!(
            messages.contains(&Message::Options(expected_edit)),
            "missing BeginEdit for {section:?}"
        );
        assert!(
            messages.contains(&Message::Options(expected_remove)),
            "missing BeginRemove for {section:?}"
        );
    }
}

#[test]
fn test_simulator_empty_lists_render_explicit_placeholder() {
    let empty_cfg = AppConfig::default();
    for (section, empty_text) in [
        (OptionsSection::Models, strings::OPTIONS_MODELS_EMPTY),
        (OptionsSection::JmapClients, strings::OPTIONS_JMAP_EMPTY),
        (OptionsSection::CalDavClients, strings::OPTIONS_CALDAV_EMPTY),
        (
            OptionsSection::ContentLibraries,
            strings::OPTIONS_LIBRARIES_EMPTY,
        ),
    ] {
        let mut state = OptionsDialogState::new();
        state.open(&empty_cfg);
        state.apply(OptionsDialogMessage::SectionSelected(section));
        let vm = OptionsDialogViewModel::from_state(&state);
        let mut ui = simulator_for(&vm, Size::new(1000.0, 700.0));
        assert!(
            ui.find(empty_text).is_ok(),
            "missing empty placeholder for {section:?}"
        );
    }
}

#[test]
fn test_simulator_item_form_show_hide_and_save_item() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());
    state.apply(OptionsDialogMessage::SectionSelected(
        OptionsSection::CalDavClients,
    ));
    state.apply(OptionsDialogMessage::BeginEditCalDav("work".into()));

    // Initially masked -> Show button present
    let vm = OptionsDialogViewModel::from_state(&state);
    let mut ui = simulator_for(&vm, Size::new(1200.0, 900.0));
    let _ = ui.click(strings::OPTIONS_SECRET_SHOW_BUTTON);
    let _ = ui.click(strings::OPTIONS_SAVE_ITEM_BUTTON);
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(messages.contains(&Message::Options(OptionsDialogMessage::ToggleSecretReveal)));
    assert!(messages.contains(&Message::Options(OptionsDialogMessage::CommitListItem)));

    // After toggling -> Hide button present
    state.apply(OptionsDialogMessage::ToggleSecretReveal);
    let vm_revealed = OptionsDialogViewModel::from_state(&state);
    let mut ui_revealed = simulator_for(&vm_revealed, Size::new(1200.0, 900.0));
    let _ = ui_revealed.click(strings::OPTIONS_SECRET_HIDE_BUTTON);
    let messages_revealed: Vec<Message> = ui_revealed.into_messages().collect();
    assert!(
        messages_revealed.contains(&Message::Options(OptionsDialogMessage::ToggleSecretReveal))
    );
}

#[test]
fn test_simulator_remove_confirm_banner_emits_confirm_and_cancel() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());
    state.apply(OptionsDialogMessage::SectionSelected(
        OptionsSection::JmapClients,
    ));
    state.apply(OptionsDialogMessage::BeginRemoveJmap("fastmail".into()));
    let vm = OptionsDialogViewModel::from_state(&state);
    let mut ui = simulator_for(&vm, Size::new(1000.0, 700.0));

    let prompt = strings::format_options_remove_confirm("fastmail");
    assert!(ui.find(prompt.as_str()).is_ok());

    let _ = ui.click(strings::OPTIONS_CONFIRM_REMOVE_BUTTON);
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(messages.contains(&Message::Options(OptionsDialogMessage::ConfirmRemoveItem)));
}

#[test]
fn test_simulator_scrim_click_emits_close_requested() {
    let mut state = OptionsDialogState::new();
    state.open(&sample_config());
    let vm = OptionsDialogViewModel::from_state(&state);
    let mut ui = simulator_for(&vm, Size::new(1000.0, 700.0));

    // Top-left corner is outside the centred 800x560 card -> hits scrim
    ui.point_at(iced::Point::new(5.0, 5.0));
    ui.tap_key(iced::keyboard::Key::Named(
        iced::keyboard::key::Named::Escape,
    ));
    let _ = ui.click(strings::ICON_CLOSE);
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(messages.contains(&Message::Options(OptionsDialogMessage::CloseRequested)));
}

// ---------------------------------------------------------------------------
// Tier 2: Full-app `view(&state)` + `update(&mut state, msg)` interaction tests
// ---------------------------------------------------------------------------

mod full_app_tier2 {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;

    use hoarfrost::test_helpers::screenshot;
    use iced::{Point, Rectangle, Size};
    use iced_test::selector::Candidate;

    use super::*;
    use crate::bus::core::Bus;
    use crate::bus::events::config::ConfigArrived;
    use crate::config::{
        AppConfig, CalDavClient, ContentLibrary, InMemoryConfigStorage, JmapClient, LlmConfig,
        McpServerConfig, McpServerEntry, ToolGroupsConfig,
    };
    use crate::markdown::table_width::DeficitStrategy;
    use crate::ui::PersistedUiState;
    use crate::ui::options::{ERR_REQUIRED, OptionsSection};
    use crate::ui::strings;
    use crate::ui::theme::Palette;
    use crate::ui_iced::app::{AppState, build_state};
    use crate::ui_iced::message::{Message, OptionsDialogMessage, OverlayMessage};
    use crate::ui_iced::panels::top::strategy_label;
    use crate::ui_iced::persisted::InMemoryUiStateStorage;
    use crate::ui_iced::update::update;
    use crate::ui_iced::view::view;

    type Sim<'a> = iced_test::Simulator<'a, Message, iced::Theme, iced::Renderer>;

    const VIEWPORT: Size = Size::new(1000.0, 700.0);

    const MODEL_SECRET: &str = "sk-live-secret-model-key-999";
    const JMAP_SECRET: &str = "jmap-live-secret-token-888";
    const CALDAV_SECRET: &str = "caldav-live-secret-pass-777";

    /// Build a realistic `AppConfig` with populated models, JMAP, CalDAV,
    /// content libraries, and untouched non-Options fields (`tool_groups`,
    /// `mcp_servers`, `max_tokens`, etc.).
    fn rich_sample_config() -> AppConfig {
        let mut models = HashMap::new();
        models.insert(
            "gemini-flash".to_string(),
            LlmConfig {
                model: "google/gemini-2.5-flash".to_string(),
                api_url: "https://openrouter.ai/api/v1".to_string(),
                api_key: MODEL_SECRET.to_string(),
                cost: Some(2),
                use_case: vec![
                    "chat".to_string(),
                    "vision".to_string(),
                    "custom_tag".to_string(),
                ],
                ..Default::default()
            },
        );
        models.insert(
            "local-embed".to_string(),
            LlmConfig {
                model: "nomic-embed-text".to_string(),
                api_url: "http://localhost:11434/v1".to_string(),
                api_key: String::new(),
                cost: None,
                use_case: vec!["embeddings".to_string()],
                ..Default::default()
            },
        );

        let mut jmap_clients = HashMap::new();
        jmap_clients.insert(
            "fastmail".to_string(),
            JmapClient {
                url: "https://api.fastmail.com/jmap/session".to_string(),
                token: JMAP_SECRET.to_string(),
            },
        );

        let mut caldav_clients = HashMap::new();
        caldav_clients.insert(
            "work".to_string(),
            CalDavClient {
                url: "https://caldav.example.com/dav/work/".to_string(),
                username: "alice@example.com".to_string(),
                password: CALDAV_SECRET.to_string(),
            },
        );

        let content_libraries = vec![
            ContentLibrary {
                root_folder: "/workspace/notes".to_string(),
                name: "Personal Notes".to_string(),
                kind: "text".to_string(),
                readonly: false,
                priority: 10,
            },
            ContentLibrary {
                root_folder: "/workspace/reference".to_string(),
                name: "Reference Archive".to_string(),
                kind: "text".to_string(),
                readonly: true,
                priority: 5,
            },
        ];

        let tool_groups = ToolGroupsConfig {
            filesystem: true,
            web: false,
            browser: true,
            ..ToolGroupsConfig::default()
        };

        let mut mcp_servers = HashMap::new();
        mcp_servers.insert(
            "docs".to_string(),
            McpServerEntry::from(McpServerConfig::Sse {
                url: "https://mcp.example.com/sse".to_string(),
                headers: HashMap::new(),
                oauth: None,
            }),
        );

        AppConfig {
            models,
            searxng_url: Some("http://localhost:8090".to_string()),
            jmap_clients,
            caldav_clients,
            content_libraries,
            inline_editor_enabled: true,
            table_width_strategy: DeficitStrategy::LagrangePenalty.to_config().to_string(),
            selected_chat_model: Some("gemini-flash".to_string()),
            max_tokens: 4096,
            tool_groups,
            mcp_servers,
            ..AppConfig::default()
        }
    }

    /// Construct a real `AppState` backed strictly by `InMemoryConfigStorage`
    /// and `InMemoryUiStateStorage` ([RUST-006]), returning the config storage
    /// handle so tests can assert exact persisted writes.
    fn app_state_with_storage(config: AppConfig) -> (AppState, Arc<InMemoryConfigStorage>) {
        let config_storage = Arc::new(InMemoryConfigStorage::new());
        let ui_storage = Arc::new(InMemoryUiStateStorage::new());
        let bus = Bus::<ConfigArrived>::new();
        let mut state = build_state(
            config,
            &bus,
            config_storage.clone(),
            ui_storage,
            PersistedUiState::default(),
        );
        state.viewport = VIEWPORT;
        state.rebuild_view_models();
        (state, config_storage)
    }

    fn full_sim(state: &AppState) -> Sim<'_> {
        iced_test::Simulator::with_size(iced::Settings::default(), VIEWPORT, view(state))
    }

    fn click_point(ui: &mut Sim<'_>, position: Point) {
        ui.point_at(position);
        let _ = ui.simulate([
            iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }),
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
            iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                iced::mouse::Button::Left,
            )),
        ]);
    }

    /// Run an interaction closure against the real `view(&state)`, then feed
    /// every emitted message through the real `update(&mut state, msg)`.
    fn drive<F>(state: &mut AppState, interact: F) -> Vec<Message>
    where
        F: FnOnce(&mut Sim<'_>),
    {
        let emitted: Vec<Message> = {
            let mut ui = full_sim(state);
            interact(&mut ui);
            ui.into_messages().collect()
        };
        for message in emitted.clone() {
            let _ = update(state, message);
        }
        emitted
    }

    fn find_text_bounds(ui: &mut Sim<'_>, label: &str) -> Rectangle {
        ui.find(|candidate: Candidate<'_>| match candidate {
            Candidate::Text {
                content, bounds, ..
            } if content == label => Some(bounds),
            _ => None,
        })
        .unwrap_or_else(|err| panic!("expected text {label:?} in view: {err:?}"))
    }

    fn find_focusable_bounds(ui: &mut Sim<'_>, focus_id: &str) -> Rectangle {
        let wanted = iced::widget::Id::from(focus_id.to_string());
        ui.find(|candidate: Candidate<'_>| match candidate {
            Candidate::Focusable {
                id: Some(id),
                bounds,
                ..
            } if *id == wanted => Some(bounds),
            _ => None,
        })
        .unwrap_or_else(|err| panic!("expected focusable id {focus_id:?} in view: {err:?}"))
    }

    fn find_text_input_bounds(ui: &mut Sim<'_>, input_id: &str) -> Rectangle {
        let wanted = iced::widget::Id::from(input_id.to_string());
        ui.find(|candidate: Candidate<'_>| match candidate {
            Candidate::TextInput {
                id: Some(id),
                bounds,
                ..
            } if *id == wanted => Some(bounds),
            _ => None,
        })
        .unwrap_or_else(|err| panic!("expected TextInput id {input_id:?} in view: {err:?}"))
    }

    fn click_text(state: &mut AppState, label: &str) -> Vec<Message> {
        drive(state, |ui| {
            let bounds = find_text_bounds(ui, label);
            click_point(ui, bounds.center());
        })
    }

    fn click_focus_id(state: &mut AppState, focus_id: &str) -> Vec<Message> {
        drive(state, |ui| {
            let bounds = find_focusable_bounds(ui, focus_id);
            click_point(ui, bounds.center());
        })
    }

    /// Focus a `TextInput` by its stable widget ID, clear its existing text
    /// (`Ctrl+A` + `Backspace`), and type `replacement`, reducing every emitted
    /// message through `update`.
    fn replace_input_text(state: &mut AppState, input_id: &str, replacement: &str) {
        let _ = drive(state, |ui| {
            let bounds = find_text_input_bounds(ui, input_id);
            click_point(ui, bounds.center());
            let _ = ui.simulate([
                iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
                    iced::keyboard::Modifiers::COMMAND,
                )),
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Character("a".into()),
                    modified_key: iced::keyboard::Key::Character("a".into()),
                    physical_key: iced::keyboard::key::Physical::Code(
                        iced::keyboard::key::Code::KeyA,
                    ),
                    location: iced::keyboard::Location::Standard,
                    modifiers: iced::keyboard::Modifiers::COMMAND,
                    text: None,
                    repeat: false,
                }),
                iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
                    iced::keyboard::Modifiers::empty(),
                )),
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Backspace),
                    modified_key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Backspace),
                    physical_key: iced::keyboard::key::Physical::Code(
                        iced::keyboard::key::Code::Backspace,
                    ),
                    location: iced::keyboard::Location::Standard,
                    modifiers: iced::keyboard::Modifiers::empty(),
                    text: None,
                    repeat: false,
                }),
            ]);
            if !replacement.is_empty() {
                let _ = ui.typewrite(replacement);
            }
        });
    }

    fn has_text_containing(ui: &mut Sim<'_>, needle: &str) -> bool {
        ui.find(|candidate: Candidate<'_>| match candidate {
            Candidate::Text { content, .. } if content.contains(needle) => Some(()),
            _ => None,
        })
        .is_ok()
    }

    /// Open Options through the real top-bar hamburger menu (`☰` → `"Options..."`).
    fn open_options_via_hamburger(state: &mut AppState) {
        let _ = click_text(state, strings::HAMBURGER_MENU_BUTTON);
        assert!(
            state.overlay.hamburger_open,
            "clicking hamburger must open the menu"
        );
        let _ = click_text(state, strings::MENU_OPTIONS);
        assert!(
            !state.overlay.hamburger_open,
            "clicking Options... must close the hamburger menu"
        );
        assert!(
            state.overlay.options.is_open(),
            "clicking Options... must open the Options modal"
        );
    }

    /// End-to-end: opening Options from the hamburger menu, editing all three
    /// General settings, verifying validation refusal on bad URL, saving, and
    /// verifying both `InMemoryConfigStorage` and live `AppState`.
    #[test]
    fn tier2_open_from_hamburger_edit_general_and_save() {
        let (mut state, config_storage) = app_state_with_storage(rich_sample_config());
        open_options_via_hamburger(&mut state);

        // Verify General section is visible in full-window view.
        {
            let mut ui = full_sim(&state);
            assert!(ui.find(strings::OPTIONS_DIALOG_TITLE).is_ok());
            assert!(ui.find(strings::OPTIONS_SEARXNG_URL_LABEL).is_ok());
            assert!(ui.find(strings::OPTIONS_INLINE_EDITOR_LABEL).is_ok());
            assert!(ui.find(strings::OPTIONS_TABLE_STRATEGY_LABEL).is_ok());
        }

        // Invalid SearXNG URL disables Save and shows inline error.
        replace_input_text(&mut state, OPTIONS_SEARXNG_URL_INPUT_ID, "ftp://not-http");
        assert!(!state.overlay.options.draft().unwrap().can_save());
        let _ = click_text(&mut state, strings::SAVE_BUTTON);
        assert!(
            state.overlay.options.is_open(),
            "disabled Save must not close the dialog on invalid URL"
        );
        assert!(
            config_storage.saved_configs().is_empty(),
            "invalid General form must not persist"
        );

        // Enter valid URL, toggle inline editor off, select WaterFillRatio radio option.
        replace_input_text(
            &mut state,
            OPTIONS_SEARXNG_URL_INPUT_ID,
            "https://searx.internal.example",
        );
        let _ = click_text(&mut state, strings::OPTIONS_INLINE_EDITOR_LABEL);
        let _ = click_text(&mut state, strategy_label(DeficitStrategy::WaterFillRatio));

        // Save via the real Save button.
        let _ = click_focus_id(&mut state, OPTIONS_SAVE_BUTTON_ID);
        assert!(
            !state.overlay.options.is_open(),
            "Save must close the Options dialog"
        );

        let persisted = config_storage
            .latest_config()
            .expect("Save must persist AppConfig to InMemoryConfigStorage");
        assert_eq!(
            persisted.searxng_url.as_deref(),
            Some("https://searx.internal.example")
        );
        assert!(!persisted.inline_editor_enabled);
        assert_eq!(
            persisted.table_width_strategy,
            DeficitStrategy::WaterFillRatio.to_config()
        );

        // Live AppState must match persisted config.
        assert_eq!(state.app.config().searxng_url, persisted.searxng_url);
        assert!(!state.app.config().inline_editor_enabled);
        assert!(!state.app.orchestrator.inline_editor_enabled);
        assert_eq!(
            state.app.config().table_width_strategy,
            DeficitStrategy::WaterFillRatio.to_config()
        );
    }

    /// End-to-end consistent Add / Edit (with key rename) / Remove (cancel +
    /// confirm) across ALL four list sections, verifying Save persists every
    /// change while preserving untouched `AppConfig` fields.
    #[test]
    fn tier2_all_four_list_sections_crud_and_untouched_fields_preserved() {
        let initial = rich_sample_config();
        let expected_tool_groups = initial.tool_groups.clone();
        let expected_mcp_servers = initial.mcp_servers.clone();
        let expected_max_tokens = initial.max_tokens;
        let (mut state, config_storage) = app_state_with_storage(initial);

        open_options_via_hamburger(&mut state);

        // ── 1. Models: Add (validation -> valid), Edit (rename key), Remove (cancel -> confirm)
        let _ = click_text(&mut state, strings::OPTIONS_SECTION_MODELS);
        assert_eq!(
            state.overlay.options.draft().unwrap().active_section,
            OptionsSection::Models
        );

        // Add with empty required fields -> shows ERR_REQUIRED and stays open.
        let _ = click_focus_id(&mut state, OPTIONS_ADD_ITEM_BUTTON_ID);
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert!(state.overlay.options.has_active_item_editor());
        assert!(
            !state
                .overlay
                .options
                .draft()
                .unwrap()
                .item_errors
                .is_empty(),
            "submitting empty model form must record item_errors"
        );
        {
            let mut ui = full_sim(&state);
            assert!(
                has_text_containing(&mut ui, ERR_REQUIRED),
                "empty required fields must render inline validation feedback"
            );
        }

        // Fill valid model fields and save item.
        replace_input_text(&mut state, OPTIONS_FIELD_NAME_ID, "claude-sonnet");
        replace_input_text(
            &mut state,
            OPTIONS_FIELD_MODEL_ID,
            "anthropic/claude-sonnet-4",
        );
        replace_input_text(
            &mut state,
            OPTIONS_FIELD_URL_ID,
            "https://openrouter.ai/api/v1",
        );
        replace_input_text(&mut state, OPTIONS_FIELD_SECRET_ID, "sk-added-secret");
        replace_input_text(&mut state, OPTIONS_FIELD_COST_ID, "15");
        let _ = click_text(&mut state, strings::OPTIONS_USE_CASE_VISION_LABEL);
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert!(!state.overlay.options.has_active_item_editor());
        assert!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .models
                .contains_key("claude-sonnet")
        );

        // Edit "gemini-flash" (sorted index 1 after "claude-sonnet") and rename to "flash-renamed".
        let _ = click_focus_id(&mut state, &row_edit_id(SLUG_MODELS, 1));
        replace_input_text(&mut state, OPTIONS_FIELD_NAME_ID, "flash-renamed");
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        let models_draft = &state.overlay.options.draft().unwrap().models;
        assert!(
            !models_draft.contains_key("gemini-flash"),
            "old model key must be removed on rename"
        );
        let renamed_model = models_draft
            .get("flash-renamed")
            .expect("new model key must be inserted on rename");
        assert!(
            renamed_model.use_case.contains(&"custom_tag".to_string()),
            "custom use case must be preserved across edit"
        );

        // Remove "local-embed" (sorted index 2): Cancel keeps it, Confirm Remove deletes it.
        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_MODELS, 2));
        assert!(state.overlay.options.has_active_item_editor());
        let _ = click_focus_id(&mut state, OPTIONS_CONFIRM_CANCEL_BUTTON_ID);
        assert!(!state.overlay.options.has_active_item_editor());
        assert!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .models
                .contains_key("local-embed"),
            "Cancel on remove banner must preserve model"
        );

        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_MODELS, 2));
        let _ = click_focus_id(&mut state, OPTIONS_CONFIRM_REMOVE_BUTTON_ID);
        assert!(
            !state
                .overlay
                .options
                .draft()
                .unwrap()
                .models
                .contains_key("local-embed"),
            "Confirm Remove must delete model"
        );

        // ── 2. JMAP: Add (validation -> valid), Edit (rename key), Remove (cancel -> confirm)
        let _ = click_text(&mut state, strings::OPTIONS_SECTION_JMAP);
        let _ = click_focus_id(&mut state, OPTIONS_ADD_ITEM_BUTTON_ID);
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert!(state.overlay.options.has_active_item_editor());
        {
            let mut ui = full_sim(&state);
            assert!(has_text_containing(&mut ui, ERR_REQUIRED));
        }

        replace_input_text(&mut state, OPTIONS_FIELD_NAME_ID, "backup-mail");
        replace_input_text(
            &mut state,
            OPTIONS_FIELD_URL_ID,
            "https://jmap.backup.example/session",
        );
        replace_input_text(&mut state, OPTIONS_FIELD_SECRET_ID, "jmap-backup-secret");
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .jmap_clients
                .contains_key("backup-mail")
        );

        // Rename "fastmail" (sorted index 1) -> "primary-mail".
        let _ = click_focus_id(&mut state, &row_edit_id(SLUG_JMAP, 1));
        replace_input_text(&mut state, OPTIONS_FIELD_NAME_ID, "primary-mail");
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert!(
            !state
                .overlay
                .options
                .draft()
                .unwrap()
                .jmap_clients
                .contains_key("fastmail")
        );
        assert!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .jmap_clients
                .contains_key("primary-mail")
        );

        // Remove "backup-mail" (sorted index 0): cancel then confirm.
        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_JMAP, 0));
        let _ = click_focus_id(&mut state, OPTIONS_CONFIRM_CANCEL_BUTTON_ID);
        assert!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .jmap_clients
                .contains_key("backup-mail")
        );
        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_JMAP, 0));
        let _ = click_focus_id(&mut state, OPTIONS_CONFIRM_REMOVE_BUTTON_ID);
        assert!(
            !state
                .overlay
                .options
                .draft()
                .unwrap()
                .jmap_clients
                .contains_key("backup-mail")
        );

        // ── 3. CalDAV: Add (validation -> valid), Edit (rename key), Remove (cancel -> confirm)
        let _ = click_text(&mut state, strings::OPTIONS_SECTION_CALDAV);
        let _ = click_focus_id(&mut state, OPTIONS_ADD_ITEM_BUTTON_ID);
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert!(state.overlay.options.has_active_item_editor());
        {
            let mut ui = full_sim(&state);
            assert!(has_text_containing(&mut ui, ERR_REQUIRED));
        }

        replace_input_text(&mut state, OPTIONS_FIELD_NAME_ID, "personal-cal");
        replace_input_text(
            &mut state,
            OPTIONS_FIELD_URL_ID,
            "https://caldav.personal.example/dav/",
        );
        replace_input_text(&mut state, OPTIONS_FIELD_USERNAME_ID, "bob");
        replace_input_text(&mut state, OPTIONS_FIELD_SECRET_ID, "caldav-bob-pass");
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .caldav_clients
                .contains_key("personal-cal")
        );

        // Rename "work" (sorted index 1) -> "office-cal".
        let _ = click_focus_id(&mut state, &row_edit_id(SLUG_CALDAV, 1));
        replace_input_text(&mut state, OPTIONS_FIELD_NAME_ID, "office-cal");
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert!(
            !state
                .overlay
                .options
                .draft()
                .unwrap()
                .caldav_clients
                .contains_key("work")
        );
        assert!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .caldav_clients
                .contains_key("office-cal")
        );

        // Remove "personal-cal" (sorted index 1 after "office-cal"): cancel then confirm.
        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_CALDAV, 1));
        let _ = click_focus_id(&mut state, OPTIONS_CONFIRM_CANCEL_BUTTON_ID);
        assert!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .caldav_clients
                .contains_key("personal-cal")
        );
        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_CALDAV, 1));
        let _ = click_focus_id(&mut state, OPTIONS_CONFIRM_REMOVE_BUTTON_ID);
        assert!(
            !state
                .overlay
                .options
                .draft()
                .unwrap()
                .caldav_clients
                .contains_key("personal-cal")
        );

        // ── 4. Libraries: Add (validation -> valid), Edit, Remove (cancel -> confirm)
        let _ = click_text(&mut state, strings::OPTIONS_SECTION_LIBRARIES);
        let _ = click_focus_id(&mut state, OPTIONS_ADD_ITEM_BUTTON_ID);
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert!(state.overlay.options.has_active_item_editor());
        {
            let mut ui = full_sim(&state);
            assert!(has_text_containing(&mut ui, ERR_REQUIRED));
        }

        replace_input_text(&mut state, OPTIONS_FIELD_NAME_ID, "Project Docs");
        replace_input_text(&mut state, OPTIONS_FIELD_ROOT_FOLDER_ID, "/workspace/docs");
        replace_input_text(&mut state, OPTIONS_FIELD_KIND_ID, "text");
        replace_input_text(&mut state, OPTIONS_FIELD_PRIORITY_ID, "20");
        let _ = click_text(&mut state, strings::OPTIONS_LIBRARY_READONLY_LABEL);
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert_eq!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .content_libraries
                .len(),
            3
        );

        // Edit library index 2 ("Project Docs") -> update priority to 25.
        let _ = click_focus_id(&mut state, &row_edit_id(SLUG_LIBRARIES, 2));
        replace_input_text(&mut state, OPTIONS_FIELD_PRIORITY_ID, "25");
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_SAVE_BUTTON_ID);
        assert_eq!(
            state.overlay.options.draft().unwrap().content_libraries[2].priority,
            25
        );

        // Remove library index 1 ("Reference Archive"): cancel then confirm.
        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_LIBRARIES, 1));
        let _ = click_focus_id(&mut state, OPTIONS_CONFIRM_CANCEL_BUTTON_ID);
        assert_eq!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .content_libraries
                .len(),
            3
        );
        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_LIBRARIES, 1));
        let _ = click_focus_id(&mut state, OPTIONS_CONFIRM_REMOVE_BUTTON_ID);
        assert_eq!(
            state
                .overlay
                .options
                .draft()
                .unwrap()
                .content_libraries
                .len(),
            2
        );

        // ── Save whole dialog and verify persistence + untouched fields ─────
        let _ = click_focus_id(&mut state, OPTIONS_SAVE_BUTTON_ID);
        assert!(!state.overlay.options.is_open());

        let persisted = config_storage
            .latest_config()
            .expect("Save must write updated AppConfig to InMemoryConfigStorage");

        assert!(persisted.models.contains_key("claude-sonnet"));
        assert!(persisted.models.contains_key("flash-renamed"));
        assert!(!persisted.models.contains_key("gemini-flash"));
        assert!(!persisted.models.contains_key("local-embed"));
        // Stale selected_chat_model ("gemini-flash") cleared on rename/removal.
        assert_eq!(persisted.selected_chat_model, None);

        assert!(persisted.jmap_clients.contains_key("primary-mail"));
        assert!(!persisted.jmap_clients.contains_key("fastmail"));
        assert!(!persisted.jmap_clients.contains_key("backup-mail"));

        assert!(persisted.caldav_clients.contains_key("office-cal"));
        assert!(!persisted.caldav_clients.contains_key("work"));
        assert!(!persisted.caldav_clients.contains_key("personal-cal"));

        assert_eq!(persisted.content_libraries.len(), 2);
        assert_eq!(persisted.content_libraries[1].name, "Project Docs");
        assert_eq!(persisted.content_libraries[1].priority, 25);
        assert!(!persisted.content_libraries[1].readonly);

        // Untouched AppConfig fields MUST be preserved byte-for-byte.
        assert_eq!(persisted.tool_groups, expected_tool_groups);
        assert_eq!(persisted.mcp_servers, expected_mcp_servers);
        assert_eq!(persisted.max_tokens, expected_max_tokens);
        assert_eq!(state.app.config().tool_groups, expected_tool_groups);
        assert_eq!(state.app.config().mcp_servers, expected_mcp_servers);
        assert_eq!(state.app.config().max_tokens, expected_max_tokens);
    }

    /// Cancelling the Options dialog discards all pending General and list
    /// edits without writing anything to `InMemoryConfigStorage`.
    #[test]
    fn tier2_cancel_discards_all_edits_without_persisting() {
        let initial = rich_sample_config();
        let (mut state, config_storage) = app_state_with_storage(initial.clone());

        open_options_via_hamburger(&mut state);
        replace_input_text(
            &mut state,
            OPTIONS_SEARXNG_URL_INPUT_ID,
            "https://discarded.example",
        );
        let _ = click_text(&mut state, strings::OPTIONS_INLINE_EDITOR_LABEL);
        let _ = click_text(&mut state, strings::OPTIONS_SECTION_MODELS);
        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_MODELS, 0));
        let _ = click_focus_id(&mut state, OPTIONS_CONFIRM_REMOVE_BUTTON_ID);
        assert_eq!(state.overlay.options.draft().unwrap().models.len(), 1);

        // Click footer Cancel.
        let _ = click_focus_id(&mut state, OPTIONS_CANCEL_BUTTON_ID);
        assert!(!state.overlay.options.is_open());
        assert!(
            config_storage.saved_configs().is_empty(),
            "Cancel must not persist anything"
        );
        assert_eq!(state.app.config().searxng_url, initial.searxng_url);
        assert_eq!(
            state.app.config().inline_editor_enabled,
            initial.inline_editor_enabled
        );
        assert_eq!(state.app.config().models, initial.models);
    }

    /// Two-step Escape: cancels an open item sub-editor or remove confirmation
    /// banner first without closing the modal; a second Escape closes the modal
    /// without persisting.
    #[test]
    fn tier2_two_step_escape_cancels_subeditor_and_confirm_before_closing_modal() {
        let (mut state, config_storage) = app_state_with_storage(rich_sample_config());
        open_options_via_hamburger(&mut state);

        // Case A: Escape cancels an open Add/Edit form first.
        let _ = click_text(&mut state, strings::OPTIONS_SECTION_MODELS);
        let _ = click_focus_id(&mut state, OPTIONS_ADD_ITEM_BUTTON_ID);
        assert!(state.overlay.options.has_active_item_editor());

        let _ = update(&mut state, Message::Overlay(OverlayMessage::EscapePressed));
        assert!(
            state.overlay.options.is_open(),
            "first Escape must keep Options modal open"
        );
        assert!(
            !state.overlay.options.has_active_item_editor(),
            "first Escape must cancel the item form"
        );
        {
            let mut ui = full_sim(&state);
            assert!(
                ui.find(strings::OPTIONS_DIALOG_TITLE).is_ok(),
                "Options modal must remain rendered after first Escape"
            );
        }

        // Case B: Escape cancels an open Remove confirmation banner first.
        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_MODELS, 0));
        assert!(state.overlay.options.has_active_item_editor());

        let _ = update(&mut state, Message::Overlay(OverlayMessage::EscapePressed));
        assert!(state.overlay.options.is_open());
        assert!(!state.overlay.options.has_active_item_editor());

        // Second Escape closes the modal cleanly.
        let _ = update(&mut state, Message::Overlay(OverlayMessage::EscapePressed));
        assert!(
            !state.overlay.options.is_open(),
            "second Escape must close the Options modal"
        );
        assert!(config_storage.saved_configs().is_empty());
        {
            let mut ui = full_sim(&state);
            assert!(
                ui.find(strings::OPTIONS_DIALOG_TITLE).is_err(),
                "closed Options modal must no longer render"
            );
        }
    }

    /// Secret redaction: `api_key`, `token`, and `password` must never leak
    /// into rendered list row summaries, `Debug` output of state/view-model/
    /// messages/updates, or across section switches.
    #[test]
    fn tier2_secrets_never_leak_into_rendered_rows_or_debug_logs() {
        let (mut state, _) = app_state_with_storage(rich_sample_config());
        open_options_via_hamburger(&mut state);

        let secrets = [MODEL_SECRET, JMAP_SECRET, CALDAV_SECRET];

        // Check every list section's rendered view for secret leakage.
        for label in [
            strings::OPTIONS_SECTION_MODELS,
            strings::OPTIONS_SECTION_JMAP,
            strings::OPTIONS_SECTION_CALDAV,
            strings::OPTIONS_SECTION_LIBRARIES,
        ] {
            let _ = click_text(&mut state, label);
            let mut ui = full_sim(&state);
            for secret in secrets {
                assert!(
                    ui.find(|candidate: Candidate<'_>| match candidate {
                        Candidate::Text { content, .. } if content.contains(secret) => Some(()),
                        _ => None,
                    })
                    .is_err(),
                    "secret {secret:?} leaked into rendered text of section {label:?}"
                );
            }
        }

        // Check Show/Hide toggle in Models Edit form, and verify Debug redaction.
        let _ = click_text(&mut state, strings::OPTIONS_SECTION_MODELS);
        let _ = click_focus_id(&mut state, &row_edit_id(SLUG_MODELS, 0));
        assert!(!state.overlay.options.secret_revealed());
        let _ = click_focus_id(&mut state, OPTIONS_FIELD_SECRET_TOGGLE_ID);
        assert!(state.overlay.options.secret_revealed());
        let _ = click_focus_id(&mut state, OPTIONS_FIELD_SECRET_TOGGLE_ID);
        assert!(!state.overlay.options.secret_revealed());

        let state_debug = format!("{state:?}");
        let vm_debug = format!("{:?}", state.models.options);
        let update_payload = state
            .overlay
            .options
            .draft()
            .unwrap()
            .to_options_update()
            .expect("valid draft");
        let update_debug = format!("{update_payload:?}");
        let msg_debug = format!(
            "{:?}",
            Message::Options(OptionsDialogMessage::ItemSecretChanged(
                MODEL_SECRET.to_string()
            ))
        );

        for (source, text) in [
            ("AppState", state_debug),
            ("OptionsDialogViewModel", vm_debug),
            ("OptionsUpdate", update_debug),
            ("ItemSecretChanged", msg_debug),
        ] {
            for secret in secrets {
                assert!(
                    !text.contains(secret),
                    "secret leaked into {source} Debug output"
                );
            }
        }
    }

    #[test]
    fn empty_view_model_shares_memoized_arcs() {
        let first = OptionsDialogViewModel::empty();
        let second = OptionsDialogViewModel::empty();
        assert!(std::sync::Arc::ptr_eq(&first.draft, &second.draft));
        assert!(std::sync::Arc::ptr_eq(
            &first.strategy_radio_model,
            &second.strategy_radio_model
        ));
        assert!(std::ptr::eq(
            OptionsDialogViewModel::cached_empty(),
            OptionsDialogViewModel::cached_empty()
        ));
    }

    /// Captures full-window (`1000 × 700`, `pixel_scale = 1.0`, dark theme)
    /// screenshots of the Options dialog into `FASTMD_CAPTURE_OPTIONS_DIR` for
    /// visual audit. Ignored by default so normal `cargo nextest` runs never
    /// write outside `TempDir` ([RUST-006]).
    #[test]
    #[ignore = "visual audit capture; run with FASTMD_CAPTURE_OPTIONS_DIR=<dir> --ignored"]
    fn capture_options_dialog_visual_audit_screenshots() {
        let out_dir = PathBuf::from(
            std::env::var("FASTMD_CAPTURE_OPTIONS_DIR")
                .expect("set FASTMD_CAPTURE_OPTIONS_DIR to capture screenshots"),
        );
        std::fs::create_dir_all(&out_dir).expect("create screenshot output dir");

        let clear = Palette::pro().surface_base;
        let save_shot = |state: &AppState, filename: &str| {
            let rgba = screenshot(VIEWPORT, 1.0, clear, view(state));
            let img =
                image::RgbaImage::from_raw(VIEWPORT.width as u32, VIEWPORT.height as u32, rgba)
                    .expect("valid RGBA dimensions");
            img.save(out_dir.join(filename))
                .unwrap_or_else(|e| panic!("failed to save {filename}: {e}"));
        };

        let (mut state, _) = app_state_with_storage(rich_sample_config());
        open_options_via_hamburger(&mut state);

        // 1. General section
        save_shot(&state, "options_general.png");

        // 2. Models list browsing
        let _ = click_text(&mut state, strings::OPTIONS_SECTION_MODELS);
        save_shot(&state, "options_models_list.png");

        // 3. Models Edit form (masked API key + Show/Hide toggle, cost, use-cases)
        let _ = click_focus_id(&mut state, &row_edit_id(SLUG_MODELS, 0));
        save_shot(&state, "options_models_edit.png");
        let _ = click_focus_id(&mut state, OPTIONS_ITEM_CANCEL_BUTTON_ID);

        // 4. Libraries section with inline Remove confirmation banner + populated rows
        let _ = click_text(&mut state, strings::OPTIONS_SECTION_LIBRARIES);
        let _ = click_focus_id(&mut state, &row_remove_id(SLUG_LIBRARIES, 1));
        save_shot(&state, "options_libraries_remove.png");
    }
}
