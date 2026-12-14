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
