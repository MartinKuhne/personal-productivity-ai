//! Unit and headless interaction tests for the iced find-in-document overlay
//! (`ui_iced::find_dialog`).

use std::path::PathBuf;

use hoarfrost::token::typography::MIN_SIZE;
use iced::Color;
use iced::keyboard::{self, Key, Modifiers};
use iced_test::simulator;

use super::*;
use crate::bus::events::user_command::UserCommand;
use crate::config::AppConfig;
use crate::markdown::parse_markdown_to_events;
use crate::markdown::table_width::DeficitStrategy;
use crate::ui::app::FastMdApp;
use crate::ui::theme::Palette;
use crate::ui_iced::app::{CLOSED_LAYER_ABOUT, CLOSED_LAYER_FIND_DIALOG, OverlayLayer};
use crate::ui_iced::message::{Message, OverlayMessage};
use crate::ui_iced::render::{BlockKind, RenderContext, blocks_from_events};
use crate::ui_iced::subscription::find_shortcut_to_message;
use crate::ui_iced::test_helpers::test_app_state;
use crate::ui_iced::update::update;
use crate::ui_iced::view::view;

const SAMPLE_DOC: &str = r#"# Target Heading

First target paragraph.

```rust
let target = 42;
```

| Col | Target Cell |
| --- | --- |
| a | b |
"#;

// ---------------------------------------------------------------------------
// Tier 1: Pure view-model & token invariants
// ---------------------------------------------------------------------------

#[test]
fn test_find_dialog_view_model_closed_skips_counting() {
    let mut app = FastMdApp::empty_state(AppConfig::default());
    app.orchestrator.tabs.current_markdown = SAMPLE_DOC.to_string();
    app.orchestrator.dialogs.find_dialog_open = false;
    app.orchestrator.dialogs.find_query = "target".to_string();

    let vm = FindDialogViewModel::from_app(&app, false);
    assert!(!vm.open);
    assert_eq!(vm.total_matches, 0);
    assert_eq!(vm.active_search_term(), None);
    assert!(!vm.can_navigate());
}

#[test]
fn test_find_dialog_view_model_no_document_status() {
    let mut app = FastMdApp::empty_state(AppConfig::default());
    app.orchestrator.dialogs.find_dialog_open = true;
    app.orchestrator.dialogs.find_query = "target".to_string();

    let vm = FindDialogViewModel::from_app(&app, false);
    assert!(vm.open);
    assert!(!vm.has_document);
    assert_eq!(vm.status_text(), strings::FIND_NO_DOCUMENT);
    assert!(!vm.can_navigate());
}

#[test]
fn test_find_dialog_view_model_blank_query_status() {
    let mut app = FastMdApp::empty_state(AppConfig::default());
    app.orchestrator.tabs.current_markdown = SAMPLE_DOC.to_string();
    app.orchestrator.dialogs.find_dialog_open = true;
    app.orchestrator.dialogs.find_query = "   ".to_string();

    let vm = FindDialogViewModel::from_app(&app, false);
    assert_eq!(vm.status_text(), "");
    assert_eq!(vm.active_search_term(), None);
    assert!(!vm.can_navigate());
}

#[test]
fn test_find_dialog_view_model_matching_and_clamping() {
    let mut app = FastMdApp::empty_state(AppConfig::default());
    app.orchestrator.tabs.current_markdown = SAMPLE_DOC.to_string();
    app.orchestrator.dialogs.find_dialog_open = true;
    app.orchestrator.dialogs.find_query = "target".to_string();
    app.orchestrator.dialogs.find_match_index = 99;

    let vm = FindDialogViewModel::from_app(&app, false);
    assert_eq!(vm.total_matches, 4);
    assert_eq!(vm.match_index, 3);
    assert_eq!(vm.status_text(), "4 of 4");
    assert!(vm.can_navigate());
    assert_eq!(vm.active_search_term(), Some("target"));
}

#[test]
fn test_find_dialog_view_model_no_matches_status() {
    let mut app = FastMdApp::empty_state(AppConfig::default());
    app.orchestrator.tabs.current_markdown = SAMPLE_DOC.to_string();
    app.orchestrator.dialogs.find_dialog_open = true;
    app.orchestrator.dialogs.find_query = "nonexistent".to_string();

    let vm = FindDialogViewModel::from_app(&app, false);
    assert_eq!(vm.total_matches, 0);
    assert_eq!(vm.status_text(), strings::FIND_NO_MATCHES);
    assert!(!vm.can_navigate());
}

#[test]
fn test_find_dialog_submit_command_respects_shift() {
    let mut vm = FindDialogViewModel {
        open: true,
        query: "target".to_string(),
        match_index: 0,
        total_matches: 3,
        has_document: true,
        shift_held: false,
    };
    assert_eq!(vm.submit_command(), UserCommand::FindNext);

    vm.shift_held = true;
    assert_eq!(vm.submit_command(), UserCommand::FindPrevious);
}

#[test]
#[allow(clippy::assertions_on_constants)]
fn test_find_dialog_type_sizes_meet_legibility_floor() {
    assert!(FIND_DIALOG_TITLE_SIZE >= MIN_SIZE);
    assert!(FIND_DIALOG_STATUS_SIZE >= MIN_SIZE);
    assert_eq!(FIND_DIALOG_INPUT_ID, "find_dialog_input");
}

// ---------------------------------------------------------------------------
// Tier 1: Keyboard shortcut mapping (Ctrl+F / Cmd+F)
// ---------------------------------------------------------------------------

#[test]
fn test_ctrl_f_shortcut_maps_to_open_find_dialog() {
    let window = iced::window::Id::unique();
    let ctrl_f = iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Character("f".into()),
        modified_key: Key::Character("f".into()),
        physical_key: keyboard::key::Physical::Unidentified(
            keyboard::key::NativeCode::Unidentified,
        ),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::CTRL,
        text: None,
        repeat: false,
    });
    assert_eq!(
        find_shortcut_to_message(ctrl_f.clone(), iced::event::Status::Ignored, window),
        Some(Message::Command(UserCommand::OpenFindDialog))
    );
    assert_eq!(
        find_shortcut_to_message(ctrl_f, iced::event::Status::Captured, window),
        Some(Message::Command(UserCommand::OpenFindDialog))
    );
}

#[test]
fn test_find_shortcut_ignores_unmodified_alt_and_other_keys() {
    let window = iced::window::Id::unique();
    let make_press = |ch: &str, modifiers: Modifiers| {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Character(ch.into()),
            modified_key: Key::Character(ch.into()),
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    };

    assert_eq!(
        find_shortcut_to_message(
            make_press("f", Modifiers::empty()),
            iced::event::Status::Ignored,
            window
        ),
        None
    );
    assert_eq!(
        find_shortcut_to_message(
            make_press("f", Modifiers::CTRL | Modifiers::ALT),
            iced::event::Status::Ignored,
            window
        ),
        None
    );
    assert_eq!(
        find_shortcut_to_message(
            make_press("g", Modifiers::CTRL),
            iced::event::Status::Ignored,
            window
        ),
        None
    );
    assert_eq!(
        find_shortcut_to_message(
            make_press("F", Modifiers::COMMAND),
            iced::event::Status::Ignored,
            window
        ),
        Some(Message::Command(UserCommand::OpenFindDialog))
    );
}

// ---------------------------------------------------------------------------
// Tier 1: Markdown render highlighting and active-match selection
// ---------------------------------------------------------------------------

#[test]
fn test_render_highlights_all_matches_and_marks_active_match_index() {
    let events = parse_markdown_to_events(SAMPLE_DOC);
    let palette = Palette::fastmd_dark();
    let ctx = RenderContext::new(DeficitStrategy::from_config(""), None)
        .with_search("target")
        .with_active_match(1);

    let blocks = blocks_from_events(&events, 800.0, &ctx);

    let scroll_blocks: Vec<usize> = blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| b.scroll_to_me.then_some(i))
        .collect();
    assert_eq!(
        scroll_blocks.len(),
        1,
        "exactly one block must be marked scroll_to_me"
    );

    // Block 0: Heading ("Target Heading") — non-active match -> palette.accent + text_strong.
    let BlockKind::Heading { spans: h_spans, .. } = &blocks[0].kind else {
        panic!("expected heading block at index 0");
    };
    assert!(!blocks[0].scroll_to_me);
    let h_match = h_spans
        .iter()
        .find(|s| s.search_highlight)
        .expect("heading must contain highlighted match span");
    assert_eq!(h_match.text, "Target");
    assert_eq!(h_match.highlight, Some(palette.accent));
    assert_eq!(h_match.color, palette.text_strong);

    // Active match (match ordinal 1): Paragraph ("First target paragraph.") -> palette.warning + BLACK.
    let active_block = &blocks[scroll_blocks[0]];
    let BlockKind::Paragraph { spans: p_spans, .. } = &active_block.kind else {
        panic!("expected active match to be the paragraph block");
    };
    let p_match = p_spans
        .iter()
        .find(|s| s.search_highlight)
        .expect("active paragraph must contain highlighted match span");
    assert_eq!(p_match.text, "target");
    assert_eq!(p_match.highlight, Some(palette.warning));
    assert_eq!(p_match.color, Color::BLACK);

    // Code block match must populate highlight_spans.
    let code_block = blocks
        .iter()
        .find_map(|b| match &b.kind {
            BlockKind::Code(model) => Some(model),
            _ => None,
        })
        .expect("code block must exist");
    let code_spans = code_block
        .highlight_spans
        .as_ref()
        .expect("matching code block must carry highlight spans");
    assert!(
        code_spans
            .iter()
            .any(|s| s.search_highlight && s.text == "target")
    );

    // Table cell match must highlight the cell span.
    let table_block = blocks
        .iter()
        .find_map(|b| match &b.kind {
            BlockKind::Table(model) => Some(model),
            _ => None,
        })
        .expect("table block must exist");
    let table_has_highlight = table_block.rows.iter().any(|row| {
        row.iter().any(|cell| {
            cell.spans
                .iter()
                .any(|s| s.search_highlight && s.text == "Target")
        })
    });
    assert!(
        table_has_highlight,
        "matching table cell must carry highlight span"
    );
}

// ---------------------------------------------------------------------------
// Tier 2: Headless iced_test::Simulator interaction + reducer lifecycle
// ---------------------------------------------------------------------------

#[test]
fn test_find_dialog_buttons_emit_navigation_commands() {
    let vm = FindDialogViewModel {
        open: true,
        query: "target".to_string(),
        match_index: 0,
        total_matches: 3,
        has_document: true,
        shift_held: false,
    };

    let mut ui = simulator(find_dialog_overlay(&vm));
    assert!(ui.click(strings::FIND_NEXT_BUTTON).is_ok());
    let messages: Vec<Message> = ui.into_messages().collect();
    assert_eq!(messages, vec![Message::Command(UserCommand::FindNext)]);

    let mut ui = simulator(find_dialog_overlay(&vm));
    assert!(ui.click(strings::FIND_PREV_BUTTON).is_ok());
    let messages: Vec<Message> = ui.into_messages().collect();
    assert_eq!(messages, vec![Message::Command(UserCommand::FindPrevious)]);
}

#[test]
fn test_find_dialog_navigation_buttons_disabled_when_no_matches() {
    let vm = FindDialogViewModel {
        open: true,
        query: "missing".to_string(),
        match_index: 0,
        total_matches: 0,
        has_document: true,
        shift_held: false,
    };

    let mut ui = simulator(find_dialog_overlay(&vm));
    let _ = ui.click(strings::FIND_NEXT_BUTTON);
    let _ = ui.click(strings::FIND_PREV_BUTTON);
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.is_empty(),
        "disabled Prev/Next buttons must emit no messages, got {messages:?}"
    );
}

#[test]
fn test_find_dialog_full_elm_lifecycle_and_escape_order() {
    let mut state = test_app_state();
    let path = PathBuf::from("doc.md");
    state.app.orchestrator.tabs.tabs.push(path.clone());
    state.app.orchestrator.selection.selected_file = Some(path.clone());
    state.app.orchestrator.tabs.loaded_path = Some(path);
    state.app.orchestrator.tabs.current_markdown = SAMPLE_DOC.to_string();

    // Open via command
    let _ = update(&mut state, Message::Command(UserCommand::OpenFindDialog));
    assert!(state.models.find.open);
    assert!(state.overlay.find_open);
    assert!(!state.app.orchestrator.dialogs.find_focus_requested);
    assert!(state.mounted_layers().contains(&OverlayLayer::FindDialog));

    // Set query -> counts matches and consumes scroll_to_search into a scroll task
    let _ = update(
        &mut state,
        Message::Command(UserCommand::SetFindQuery("target".to_string())),
    );
    assert_eq!(state.models.find.total_matches, 4);
    assert_eq!(state.models.find.match_index, 0);
    assert_eq!(state.app.orchestrator.tabs.scroll_to_search, None);

    // Next / Previous navigation
    let _ = update(&mut state, Message::Command(UserCommand::FindNext));
    assert_eq!(state.models.find.match_index, 1);
    assert_eq!(state.app.orchestrator.tabs.scroll_to_search, None);

    let _ = update(&mut state, Message::Command(UserCommand::FindPrevious));
    assert_eq!(state.models.find.match_index, 0);

    // Full app view renders cleanly with FindDialog mounted and document highlighted
    let _ = simulator(view(&state));

    // When a blocking modal (About) is also open, Escape closes About first,
    // leaving the modeless FindDialog open; the next Escape closes FindDialog.
    let _ = update(&mut state, Message::Command(UserCommand::OpenAboutDialog));
    assert_eq!(state.overlay.close_topmost(), Some(CLOSED_LAYER_ABOUT));
    assert!(state.overlay.find_open);

    // Escape through the reducer closes both overlay.find_open and domain dialogs.find_dialog_open
    let _ = update(&mut state, Message::Overlay(OverlayMessage::EscapePressed));
    assert!(!state.overlay.find_open);
    assert!(!state.app.orchestrator.dialogs.find_dialog_open);
    assert!(!state.models.find.open);
    assert!(!state.mounted_layers().contains(&OverlayLayer::FindDialog));

    // Direct close_topmost check for CLOSED_LAYER_FIND_DIALOG constant
    state.overlay.find_open = true;
    assert_eq!(
        state.overlay.close_topmost(),
        Some(CLOSED_LAYER_FIND_DIALOG)
    );
    assert!(!state.overlay.find_open);
}

#[test]
fn test_document_render_cache_invalidates_on_find_query_and_active_match_changes() {
    use crate::ui_iced::message::LayoutMessage;
    use crate::ui_iced::view::{document_render_context, document_width};

    let mut state = test_app_state();
    let path = PathBuf::from("doc.md");
    state.app.orchestrator.tabs.tabs.push(path.clone());
    state.app.orchestrator.selection.selected_file = Some(path.clone());
    state.app.orchestrator.tabs.loaded_path = Some(path);
    state.app.orchestrator.tabs.current_markdown = SAMPLE_DOC.to_string();
    state.rebuild_view_models();
    assert_eq!(state.document_cache.rebuild_count(), 1);

    // Opening Find with an empty query does not change highlights, so cache stays warm.
    let _ = update(&mut state, Message::Command(UserCommand::OpenFindDialog));
    assert_eq!(state.document_cache.rebuild_count(), 1);

    // Setting a non-empty query must invalidate the cache so highlights render.
    let _ = update(
        &mut state,
        Message::Command(UserCommand::SetFindQuery("target".to_string())),
    );
    assert_eq!(state.document_cache.rebuild_count(), 2);

    let scroll_target_indices = |state: &crate::ui_iced::app::AppState| -> Vec<usize> {
        let tabs = &state.app.orchestrator.tabs;
        let width = document_width(state);
        let ctx = document_render_context(state);
        let (_, blocks) = state
            .document_cache
            .get_if_matching(
                &tabs.current_markdown,
                tabs.current_yaml.as_ref(),
                tabs.loaded_path.as_ref(),
                width,
                &ctx,
            )
            .expect("document cache must match live render context");
        blocks
            .iter()
            .enumerate()
            .filter_map(|(idx, block)| block.scroll_to_me.then_some(idx))
            .collect()
    };

    let first_target = scroll_target_indices(&state);
    assert_eq!(first_target.len(), 1);

    // Unrelated cursor movement while search is active must keep hitting the cache.
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::CursorMoved {
            point: iced::Point::new(120.0, 240.0),
        }),
    );
    assert_eq!(state.document_cache.rebuild_count(), 2);

    // Advancing to the next match must invalidate the cache and move scroll_to_me.
    let _ = update(&mut state, Message::Command(UserCommand::FindNext));
    assert_eq!(state.document_cache.rebuild_count(), 3);
    let second_target = scroll_target_indices(&state);
    assert_eq!(second_target.len(), 1);
    assert_ne!(first_target, second_target);

    // Closing Find must invalidate the cache and clear highlights.
    let _ = update(&mut state, Message::Command(UserCommand::CloseFindDialog));
    assert_eq!(state.document_cache.rebuild_count(), 4);
    assert!(scroll_target_indices(&state).is_empty());
}

#[test]
fn test_find_dialog_from_app_cached_reuses_document_events_and_cache() {
    use crate::markdown::Document;
    use crate::ui::find_dialog::FindMatchCache;
    use std::sync::Arc;

    let mut app = FastMdApp::empty_state(AppConfig::default());
    let doc = Arc::new(Document::new(SAMPLE_DOC.to_string()));
    app.orchestrator.tabs.loaded_path = Some(PathBuf::from("sample.md"));
    app.orchestrator.tabs.set_current_document(doc);
    app.orchestrator.dialogs.find_dialog_open = true;
    app.orchestrator.dialogs.find_query = "target".to_string();

    let mut cache = FindMatchCache::new();
    let vm1 = FindDialogViewModel::from_app_cached(&app, false, &mut cache);
    assert_eq!(vm1.total_matches, 4);
    assert_eq!(cache.recompute_count(), 1);
    assert_eq!(cache.matching_blocks().len(), 4);

    // Repeating with unchanged document revision + query hits the cache.
    let vm2 = FindDialogViewModel::from_app_cached(&app, true, &mut cache);
    assert_eq!(vm2.total_matches, 4);
    assert!(vm2.shift_held);
    assert_eq!(cache.recompute_count(), 1);

    // from_app also matches cleanly using Arc<Document> events.
    let vm_direct = FindDialogViewModel::from_app(&app, false);
    assert_eq!(vm_direct.total_matches, 4);

    // Moving to a new document revision recomputes.
    app.orchestrator
        .tabs
        .set_current_document(Arc::new(Document::new("# Only target\n".to_string())));
    let vm3 = FindDialogViewModel::from_app_cached(&app, false, &mut cache);
    assert_eq!(vm3.total_matches, 1);
    assert_eq!(cache.recompute_count(), 2);
}
