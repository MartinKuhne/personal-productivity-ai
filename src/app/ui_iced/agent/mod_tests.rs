//! Sidecar tests for [`crate::ui_iced::agent`] composition (UI-048).
//!
//! Verifies the top-level `agent_panel` builder assembles without a live
//! iced runtime across the idle ⇄ running and empty ⇄ populated transitions,
//! and that the header close intent matches the shared `ClearAgentSession`
//! command.
//!
//! No files, no bus, no agent threads and no user paths ([RUST-006]).

use crate::bus::events::user_command::UserCommand;
use crate::ui::strings;
use crate::ui_iced::message::{Message, SelectionMessage};
use crate::ui_iced::selectable_text::{SelectionStore, SelectionSurfaceId};
use hoarfrost::widget::text_input_model::TextInputModel;

use super::{TranscriptTurn, agent_panel, agent_panel_with_selection, close_message};
use crate::ui_iced::agent::test_support::base_vm;

#[test]
fn close_message_is_clear_agent_session() {
    assert_eq!(
        close_message(),
        Message::Command(UserCommand::ClearAgentSession)
    );
}

#[test]
fn agent_panel_header_clear_button_emits_clear_agent_session() {
    let vm = base_vm();
    let mut ui = iced_test::simulator(agent_panel(&vm));
    assert!(
        ui.find(strings::CLEAR_BUTTON).is_ok(),
        "header must label its action button with CLEAR_BUTTON"
    );
    let _ = ui.click(strings::CLEAR_BUTTON);
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.contains(&Message::Command(UserCommand::ClearAgentSession)),
        "clicking header Clear must emit ClearAgentSession, got {messages:?}"
    );
}

#[test]
fn agent_panel_builds_empty() {
    let vm = base_vm();
    let _ = agent_panel(&vm);
}

#[test]
fn agent_panel_builds_with_conversation() {
    let mut vm = base_vm();
    let turns = std::sync::Arc::make_mut(&mut vm.turns);
    turns.push(TranscriptTurn::User {
        text: "what is this?".into(),
    });
    turns.push(TranscriptTurn::assistant(
        "It is **a document**.\n\n```rust\nfn main() {}\n```",
    ));
    vm.thinking = "considering the request".to_string();
    vm.status = "Streaming".to_string();
    vm.running = true;
    vm.command_input = TextInputModel::new("next").with_clearable(false);
    vm.queued_prompts = vec!["q1".into()];
    let _ = agent_panel(&vm);
}

#[test]
fn agent_panel_builds_collapsed_thinking() {
    let mut vm = base_vm();
    vm.thinking = "hidden reasoning".to_string();
    vm.thinking_expanded = false;
    let _ = agent_panel(&vm);
}

#[test]
fn re_exports_are_reachable() {
    // Compile-time reachability of the module's public surface.
    let _ = super::thinking_section_visible("x");
    let _ = super::turns_from_content("hi");
    let _ = super::send_enabled("x", false);
    let _ = super::queue_display(&[]);
    let _ = super::AGENT_TRANSCRIPT_SCROLLABLE_ID;
    let _: super::TurnRole = super::TurnRole::User;
    let _: super::TranscriptBlock = super::TranscriptBlock::Content {
        text: "x".to_string(),
    };
    let _: super::AgentPanelState = super::AgentPanelState::new();
}

#[test]
fn agent_panel_with_selection_separates_status_and_transcript_surfaces() {
    let mut vm = base_vm();
    vm.status = "Streaming".to_string();
    std::sync::Arc::make_mut(&mut vm.turns).push(TranscriptTurn::User {
        text: "Prompt body".to_string(),
    });

    let store = SelectionStore::new();
    let mut ui = iced_test::simulator(agent_panel_with_selection(&vm, store.clone()));
    let pos = iced::Point::new(1.0, 1.0);
    ui.point_at(pos);
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved {
        position: pos,
    })]);

    assert!(store.select_all(SelectionSurfaceId::AgentContext));
    let expected_context = format!(
        "{}Streaming\n{}",
        strings::AGENT_STATUS_PREFIX,
        vm.prompt_prefix
    );
    assert_eq!(
        store.selected_text(SelectionSurfaceId::AgentContext),
        Some(expected_context),
        "status line (TextBlockId(0)) and prompt prefix (TextBlockId(1)) must register on AgentContext"
    );

    assert!(store.select_all(SelectionSurfaceId::AgentTranscript));
    assert_eq!(
        store.selected_text(SelectionSurfaceId::AgentTranscript),
        Some("Prompt body".to_string()),
        "transcript must register independently on AgentTranscript"
    );
}

#[test]
fn agent_panel_with_selection_status_right_click_emits_context_menu() {
    let mut vm = base_vm();
    vm.status = "Ready".to_string();
    let status_label = format!("{}Ready", strings::AGENT_STATUS_PREFIX);

    let store = SelectionStore::new();
    let mut ui = iced_test::simulator(agent_panel_with_selection(&vm, store.clone()));
    let bounds = ui
        .find(status_label.as_str())
        .expect("status label must be discoverable")
        .bounds();
    let center = iced::Point::new(bounds.x + bounds.width / 2.0, bounds.center_y());
    let _ = ui.point_at(center);
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Right,
    ))]);

    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.contains(&Message::Selection(SelectionMessage::ContextMenuOpened {
            surface: SelectionSurfaceId::AgentContext,
        })),
        "right-clicking status line must emit ContextMenuOpened(AgentContext), got {messages:?}"
    );
    assert_eq!(
        store.active_surface(),
        Some(SelectionSurfaceId::AgentContext)
    );
}
