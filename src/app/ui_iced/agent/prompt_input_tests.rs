//! Sidecar tests for [`crate::ui_iced::agent::prompt_input`].
//!
//! Covers the relocated command & context helpers (`compute_prompt_prefix`,
//! `compute_file_context`, `format_models_list`, `parse_command_intent`,
//! `clear_command_input_command`, `clear_agent_session_command`,
//! `submit_commands`, `stop_button_variant`, `stop_button_color`), the send /
//! queue / cancel gating predicates, the queued-prompt badge, the
//! `AgentPanelViewModel` context snapshots, and live `agent_prompt_row`
//! simulator interactions.
//!
//! No files, no bus, no agent threads and no user paths ([RUST-006]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::bus::events::user_command::UserCommand;
use crate::config::LlmConfig;
use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::message::{AgentMessage, Message};
use crate::ui_iced::test_helpers::test_app;
use hoarfrost::binding::{Cancel, Commit, Live};
use hoarfrost::state::{BaseState, VisualState};
use hoarfrost::token::typography;
use hoarfrost::widget::button::{self, ButtonVariant};
use hoarfrost::widget::text_input_controller::{TextInputController, TextInputEmission};
use hoarfrost::widget::text_input_model::TextInputModel;

use super::{
    FILE_CONTEXT_BASE_SIZE, FILE_CONTEXT_MIN_SIZE, PROMPT_INPUT_ID, QUEUE_BUTTON_ID,
    SEND_BUTTON_ID, STOP_BUTTON_ID, agent_prompt_row, cancel_enabled, clear_agent_session_command,
    clear_command_input_command, clear_session_message, compute_file_context,
    compute_prompt_prefix, format_models_list, parse_command_intent, prompt_field_emit,
    queue_display, queue_enabled, send_enabled, stop_button_color, stop_button_variant,
    stop_button_widget, submit_commands,
};
use crate::ui_iced::agent::panel_state::AgentPanelViewModel;

fn base_vm() -> AgentPanelViewModel {
    AgentPanelViewModel {
        visible: true,
        turns: crate::ui_iced::agent::panel_state::share_turns(Vec::new()),
        thinking: String::new(),
        thinking_expanded: true,
        status: "Idle".to_string(),
        running: false,
        queued_prompts: Vec::new(),
        command_input: prompt_model(""),
        auto_scroll: true,
        prompt_prefix: ">".to_string(),
        file_context: None,
    }
}

fn prompt_model(value: &str) -> TextInputModel {
    TextInputModel::new(value)
        .with_placeholder(strings::COMMAND_INPUT_HINT)
        .with_clearable(false)
}

/// A file path that never touches the filesystem — the prompt row only formats it.
fn note_path() -> PathBuf {
    PathBuf::from("workspace/notes/note.md")
}

/// Open `path` as a tab and select it — the state `AgentPanelViewModel::from_app` reads.
fn open_and_select(app: &mut crate::ui::app::FastMdApp, path: &Path) {
    app.orchestrator.tabs.tabs.push(path.to_path_buf());
    app.selection_mut().selected_file = Some(path.to_path_buf());
}

// ---------------------------------------------------------------------------
// Relocated domain & command helpers ([RUST-051])
// ---------------------------------------------------------------------------

#[test]
fn parse_command_intent_maps_every_known_prefix() {
    assert_eq!(
        parse_command_intent("/models"),
        Some(UserCommand::ShowModels),
        "exact command"
    );
    assert_eq!(
        parse_command_intent("/models extra"),
        Some(UserCommand::ShowModels),
        "prefix match"
    );
    assert_eq!(
        parse_command_intent("/model gpt-x"),
        Some(UserCommand::ShowDeprecatedModelMessage),
        "deprecated switch"
    );
    assert_eq!(
        parse_command_intent("summarise this"),
        Some(UserCommand::RunAgent("summarise this".to_string())),
        "anything else is a prompt"
    );
    assert_eq!(parse_command_intent(""), None, "blank is not a command");
    assert_eq!(
        parse_command_intent("   "),
        None,
        "whitespace is not a command"
    );
}

#[test]
fn prompt_prefix_falls_back_to_the_raw_directory() {
    assert_eq!(compute_prompt_prefix(None, &[]), ">");
    assert_eq!(compute_prompt_prefix(Some(Path::new("")), &[]), ">");
    let prefix = compute_prompt_prefix(Some(Path::new("some/dir")), &[]);
    assert!(
        prefix.ends_with(" >"),
        "a directory prefix always ends the prompt: {prefix}"
    );
    assert!(prefix.contains("some"));
}

#[test]
fn file_context_is_none_without_an_active_file() {
    assert_eq!(compute_file_context(None, ">"), None);
    assert_eq!(compute_file_context(Some(Path::new("")), ">"), None);
}

#[test]
fn file_context_keeps_the_base_size_when_the_directory_is_not_longer() {
    let (name, size) = compute_file_context(Some(Path::new("a.md")), "Long Directory >")
        .expect("a file name is present");
    assert_eq!(name, "a.md");
    assert_eq!(
        size, FILE_CONTEXT_BASE_SIZE,
        "file shorter than the directory keeps base size"
    );
    assert_eq!(size, 12.0);
}

#[test]
fn file_context_never_renders_below_the_typography_floor() {
    let cases = [
        ("a-very-long-file-name.md", "Notes >"),
        (
            "an-absurdly-long-file-name-that-should-shrink-further.md",
            "N >",
        ),
        ("x.md", "Notes >"),
    ];
    for (file, prefix) in cases {
        let (_, size) =
            compute_file_context(Some(Path::new(file)), prefix).expect("a file name is present");
        assert!(
            size >= typography::MIN_SIZE,
            "`{file}` against `{prefix}` rendered at {size}, below MIN_SIZE {}",
            typography::MIN_SIZE
        );
        assert_eq!(size, FILE_CONTEXT_MIN_SIZE);
        assert_ne!(
            size, 8.0,
            "the retired 8 pt floor must not come back for `{file}`"
        );
    }
    assert_eq!(FILE_CONTEXT_MIN_SIZE, 12.0);
}

#[test]
fn format_models_list_reports_an_empty_catalogue() {
    let output = format_models_list(&HashMap::new());
    assert!(output.starts_with(strings::MODELS_LIST_HEADER));
    assert!(output.contains(strings::MODELS_LIST_NO_ADDITIONAL));
}

#[test]
fn format_models_list_lists_name_cost_and_use_case() {
    let mut models = HashMap::new();
    models.insert(
        "alpha".to_string(),
        LlmConfig {
            model: "alpha-model".to_string(),
            api_url: "http://localhost:1".to_string(),
            api_key: "key".to_string(),
            cost: Some(7),
            use_case: vec!["chat".to_string(), "vision".to_string()],
            ..Default::default()
        },
    );

    let output = format_models_list(&models);
    assert!(output.starts_with(strings::MODELS_LIST_HEADER));
    assert!(output.contains("- alpha [cost: 7, use_case: chat, vision]"));
    assert!(
        !output.contains(strings::MODELS_LIST_NO_ADDITIONAL),
        "a populated catalogue is not 'no additional models'"
    );
}

#[test]
fn clear_command_input_command_returns_clear() {
    assert_eq!(
        clear_command_input_command(),
        UserCommand::ClearCommandInput
    );
}

#[test]
fn clear_agent_session_command_returns_clear_session() {
    assert_eq!(
        clear_agent_session_command(),
        UserCommand::ClearAgentSession
    );
}

// ---------------------------------------------------------------------------
// Send / queue / cancel gating
// ---------------------------------------------------------------------------

#[test]
fn send_requires_nonempty_prompt_and_idle() {
    assert!(!send_enabled("", false));
    assert!(!send_enabled("   ", false));
    assert!(send_enabled("do it", false));
    assert!(
        !send_enabled("do it", true),
        "running blocks Send (use Queue)"
    );
}

#[test]
fn queue_requires_nonempty_prompt_and_running() {
    assert!(!queue_enabled("", true));
    assert!(!queue_enabled("  ", true));
    assert!(queue_enabled("do it", true));
    assert!(!queue_enabled("do it", false), "idle does not queue");
}

#[test]
fn cancel_only_while_running() {
    assert!(cancel_enabled(true));
    assert!(!cancel_enabled(false));
}

/// The agent panel's always-allocated Stop label must read as inactive
/// while idle (`stop_button_color`).
#[test]
fn cancel_button_label_drops_to_muted_while_idle() {
    let palette = Palette::fastmd_dark();
    assert_eq!(stop_button_color(true), palette.error);
    assert_eq!(stop_button_color(false), palette.text_muted);
}

#[test]
fn stop_button_is_danger_only_while_work_is_running() {
    assert_eq!(stop_button_variant(true), ButtonVariant::Danger);
    assert_eq!(stop_button_variant(false), ButtonVariant::Secondary);
    assert_ne!(
        stop_button_variant(false),
        ButtonVariant::Danger,
        "idle must not read as a live destructive action"
    );
    for running in [true, false] {
        assert_eq!(
            cancel_enabled(running),
            stop_button_variant(running) == ButtonVariant::Danger,
            "enabled and Danger must agree for running = {running}"
        );
    }
}

#[test]
fn stop_button_label_colour_matches_the_danger_rest_lock() {
    let pro = Palette::pro();
    let rest = VisualState {
        base: BaseState::Rest,
        focused: false,
    };
    let danger = button::resolve_style(ButtonVariant::Danger, rest, &pro);
    assert_eq!(stop_button_color(true), danger.foreground);
    assert_eq!(stop_button_color(false), pro.text_muted);
    assert_ne!(
        stop_button_color(false),
        danger.foreground,
        "the idle label must sit below the danger lock"
    );
}

#[test]
fn the_stop_button_is_icon_only_under_floor_and_carries_its_tooltip() {
    let idle_vm = base_vm();
    let idle_button = stop_button_widget(&idle_vm);
    let tiny = iced::Size::new(8.0, 16.0);

    assert!(
        idle_button.is_icon_only(tiny),
        "a tiny content box measures under the icon-only floor"
    );
    assert_eq!(
        idle_button.tooltip_violation(tiny),
        None,
        "an icon-only stop button with no tooltip trips `Button::outer_size`'s debug_assert"
    );
    assert_eq!(
        idle_button.tooltip_text(),
        Some(strings::STOP_AGENT_TOOLTIP),
        "the stop button must carry a tooltip"
    );

    let mut running_vm = base_vm();
    running_vm.running = true;
    let running_button = stop_button_widget(&running_vm);
    assert_eq!(
        running_button.tooltip_violation(tiny),
        None,
        "an icon-only running stop button must also satisfy the tooltip rule"
    );
    assert_eq!(
        running_button.tooltip_text(),
        Some(strings::STOP_AGENT_TOOLTIP),
        "the running stop button must carry a tooltip"
    );
}

#[test]
fn prompt_controls_have_stable_ids() {
    assert_eq!(PROMPT_INPUT_ID, "agent_prompt_input");
    assert_eq!(SEND_BUTTON_ID, "agent_send_button");
    assert_eq!(QUEUE_BUTTON_ID, "agent_queue_button");
    assert_eq!(STOP_BUTTON_ID, "agent_stop_button");
}

#[test]
fn send_and_queue_are_mutually_exclusive_for_a_prompt() {
    for running in [false, true] {
        let prompt = "hello";
        assert_ne!(
            send_enabled(prompt, running),
            queue_enabled(prompt, running),
            "exactly one of Send/Queue fires for a non-empty prompt"
        );
    }
}

// ---------------------------------------------------------------------------
// Queue badge
// ---------------------------------------------------------------------------

#[test]
fn queue_display_none_when_empty() {
    assert_eq!(queue_display(&[]), None);
}

#[test]
fn queue_display_counts_parked_prompts() {
    let queued = vec!["a".to_string(), "b".to_string(), "c".to_string()];
    assert_eq!(
        queue_display(&queued),
        Some(strings::format_queued_prompts_label(3))
    );
    assert_eq!(queue_display(&queued).unwrap(), "Queued: 3");
}

// ---------------------------------------------------------------------------
// Message constructors
// ---------------------------------------------------------------------------

#[test]
fn clear_session_message_is_clear_agent_session() {
    assert_eq!(
        clear_session_message(),
        Message::Command(UserCommand::ClearAgentSession)
    );
}

// ---------------------------------------------------------------------------
// Submit solver (the reducer's decision, exercised here)
// ---------------------------------------------------------------------------

#[test]
fn submit_idle_runs_agent_and_parses_slash_commands() {
    assert_eq!(
        submit_commands(false, "summarize this"),
        vec![
            UserCommand::RunAgent("summarize this".to_string()),
            UserCommand::ClearCommandInput,
        ]
    );
    assert_eq!(
        submit_commands(false, "/models"),
        vec![UserCommand::ShowModels, UserCommand::ClearCommandInput]
    );
    assert_eq!(
        submit_commands(false, "/model gpt-x"),
        vec![
            UserCommand::ShowDeprecatedModelMessage,
            UserCommand::ClearCommandInput,
        ]
    );
}

#[test]
fn submit_running_queues_then_clears() {
    let commands = submit_commands(true, "next thing");
    assert_eq!(
        commands,
        vec![
            UserCommand::QueueAgentPrompt("next thing".to_string()),
            UserCommand::ClearCommandInput,
        ]
    );
}

#[test]
fn running_submit_does_not_parse_slash_commands() {
    assert_eq!(
        submit_commands(true, "/models"),
        vec![
            UserCommand::QueueAgentPrompt("/models".to_string()),
            UserCommand::ClearCommandInput,
        ]
    );
}

#[test]
fn submit_trims_only_trailing_whitespace() {
    assert_eq!(
        submit_commands(true, "  keep me\n"),
        vec![
            UserCommand::QueueAgentPrompt("  keep me".to_string()),
            UserCommand::ClearCommandInput,
        ]
    );
    assert_eq!(
        submit_commands(false, "hello  world"),
        vec![
            UserCommand::RunAgent("hello  world".to_string()),
            UserCommand::ClearCommandInput,
        ]
    );
}

#[test]
fn submit_blank_produces_nothing() {
    assert!(submit_commands(false, "").is_empty());
    assert!(submit_commands(false, "   ").is_empty());
    assert!(submit_commands(false, "\n").is_empty());
    assert!(submit_commands(true, "").is_empty());
    assert!(submit_commands(true, "   ").is_empty());
}

// ---------------------------------------------------------------------------
// View-model context snapshots (`from_app`)
// ---------------------------------------------------------------------------

#[test]
fn from_app_reports_no_file_context_until_a_tab_is_open() {
    let mut app = test_app();
    app.selection_mut().selected_file = Some(note_path());
    assert_eq!(AgentPanelViewModel::from_app(&app).file_context, None);
}

#[test]
fn from_app_shows_the_active_file_once_its_tab_is_open() {
    let mut app = test_app();
    open_and_select(&mut app, &note_path());

    let view_model = AgentPanelViewModel::from_app(&app);
    let (name, size) = view_model
        .file_context
        .expect("an open tab gives the agent panel a file context");
    assert_eq!(name, "note.md");
    assert_eq!(
        size,
        typography::MIN_SIZE,
        "the file line sits on the typography floor, its lowest legal size"
    );
    assert_ne!(size, 8.0, "the retired 8 pt floor must not come back");
}

#[test]
fn from_app_prefix_matches_the_prompt_directory() {
    let mut app = test_app();
    app.selection_mut().selected_dir = Some(PathBuf::from("workspace/notes"));

    let view_model = AgentPanelViewModel::from_app(&app);
    assert_eq!(
        view_model.prompt_prefix,
        compute_prompt_prefix(Some(Path::new("workspace/notes")), app.content_libraries()),
        "the displayed prefix must be the same directory the prompt runs against"
    );
    assert!(view_model.prompt_prefix.ends_with(" >"));
}

// ---------------------------------------------------------------------------
// Prompt row smoke build & rendered context
// ---------------------------------------------------------------------------

#[test]
fn prompt_row_builds_idle() {
    let mut vm = base_vm();
    vm.command_input = prompt_model("hello");
    let _ = agent_prompt_row(&vm);
}

#[test]
fn prompt_row_builds_running_with_queue() {
    let mut vm = base_vm();
    vm.running = true;
    vm.command_input = prompt_model("queued prompt");
    vm.queued_prompts = vec!["p1".to_string()];
    let _ = agent_prompt_row(&vm);
}

#[test]
fn prompt_row_renders_context_band_controls_and_no_close_button() {
    let mut vm = base_vm();
    vm.prompt_prefix = "notes >".to_string();
    vm.file_context = Some(("note.md".to_string(), FILE_CONTEXT_BASE_SIZE));
    vm.queued_prompts = vec!["queued".to_string()];
    let mut ui = iced_test::simulator(agent_prompt_row(&vm));

    assert!(ui.find("Model:").is_err());
    assert!(ui.find("notes >").is_ok());
    assert!(ui.find("note.md").is_ok());
    assert!(ui.find(strings::AGENT_SEND_BUTTON).is_ok());
    assert!(ui.find(strings::AGENT_QUEUE_BUTTON).is_ok());
    assert!(ui.find(strings::STOP_AGENT_BUTTON).is_ok());
    assert!(
        ui.find(strings::format_queued_prompts_label(1).as_str())
            .is_ok()
    );
    assert!(
        ui.find(strings::AGENT_SESSION_CLOSE_BUTTON).is_err(),
        "duplicate Close button must not live in the prompt row"
    );
}

#[test]
fn rendered_command_input_and_submit_command_share_one_value() {
    let displayed_value = "displayed value";
    let mut vm = base_vm();
    vm.command_input = prompt_model(displayed_value);
    let mut ui = iced_test::simulator(agent_prompt_row(&vm));

    assert!(
        ui.find(displayed_value).is_ok(),
        "the command input must render its view-model value"
    );
    assert_eq!(
        submit_commands(vm.running, &vm.command_input.value),
        vec![
            UserCommand::RunAgent(displayed_value.to_string()),
            UserCommand::ClearCommandInput,
        ],
        "submitting must use the same value shown in the command input"
    );
}

#[test]
fn submit_message_from_row_is_agent_submit() {
    let message = Message::Agent(AgentMessage::Submit {
        text: "x".to_string(),
    });
    match message {
        Message::Agent(AgentMessage::Submit { text }) => assert_eq!(text, "x"),
        other => panic!("expected Submit, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Controlled prompt emissions
// ---------------------------------------------------------------------------

#[test]
fn prompt_emissions_map_to_the_existing_agent_message_contract() {
    assert_eq!(
        prompt_field_emit(TextInputEmission::Changed(Live::new("typed".to_string()))),
        Some(Message::Agent(AgentMessage::InputChanged {
            text: "typed".to_string(),
        }))
    );
    assert_eq!(
        prompt_field_emit(TextInputEmission::Committed(Commit::new(
            "submitted".to_string()
        ))),
        Some(Message::Agent(AgentMessage::Submit {
            text: "submitted".to_string(),
        }))
    );
    assert_eq!(
        prompt_field_emit(TextInputEmission::FocusCommitted(Commit::new(
            "blurred".to_string()
        ))),
        Some(Message::Agent(AgentMessage::InputFocusCommitted {
            text: "blurred".to_string(),
        }))
    );
}

#[test]
fn prompt_focus_loss_syncs_the_value_without_submitting() {
    let mut controller = TextInputController::with_value("before");
    controller.note_focus(true);
    assert!(controller.note_edit("typed prompt".to_string()));

    let messages: Vec<_> = controller
        .note_focus(false)
        .into_iter()
        .filter_map(prompt_field_emit)
        .collect();

    assert_eq!(
        messages,
        vec![
            Message::Agent(AgentMessage::InputFocusCommitted {
                text: "typed prompt".to_string(),
            }),
            Message::Agent(AgentMessage::InputFocusChanged { focused: false }),
        ],
        "blur must preserve the settled text, report focus loss, and never dispatch Submit"
    );
}

#[test]
fn prompt_enter_still_submits_the_edited_value() {
    let mut controller = TextInputController::with_value("before");
    controller.note_focus(true);
    assert!(controller.note_edit("typed prompt".to_string()));

    let message = controller.commit().and_then(prompt_field_emit);

    assert_eq!(
        message,
        Some(Message::Agent(AgentMessage::Submit {
            text: "typed prompt".to_string(),
        }))
    );
}

#[test]
fn prompt_cancel_restores_the_host_owned_text_without_submitting() {
    assert_eq!(
        prompt_field_emit(TextInputEmission::Cancelled(Cancel::new(
            "before edit".to_string()
        ))),
        Some(Message::Agent(AgentMessage::InputChanged {
            text: "before edit".to_string(),
        }))
    );
}

#[test]
fn prompt_focus_edges_report_focus_and_clear_emission_has_no_message() {
    assert_eq!(
        prompt_field_emit(TextInputEmission::FocusChanged(true)),
        Some(Message::Agent(AgentMessage::InputFocusChanged {
            focused: true,
        }))
    );
    assert_eq!(
        prompt_field_emit(TextInputEmission::FocusChanged(false)),
        Some(Message::Agent(AgentMessage::InputFocusChanged {
            focused: false,
        }))
    );
    assert_eq!(
        prompt_field_emit(TextInputEmission::Cleared(Commit::new(String::new()))),
        None,
        "the prompt has no clear affordance, so a clear tier is not routed"
    );
}

#[test]
fn live_prompt_typing_emits_the_existing_input_changed_message() {
    use iced_test::selector::Candidate;

    let vm = base_vm();
    let prompt_id = iced::widget::Id::from(PROMPT_INPUT_ID);
    let mut ui = iced_test::simulator(agent_prompt_row(&vm));
    let bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::TextInput {
                id: Some(id),
                bounds,
                ..
            } if *id == prompt_id => Some(bounds),
            _ => None,
        })
        .expect("the prompt row must mount its controlled text input");

    ui.point_at(bounds.center());
    let _ = ui.simulate([
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    let _ = ui.typewrite("summarize");

    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.contains(&Message::Agent(AgentMessage::InputChanged {
            text: "summarize".to_string(),
        })),
        "the live controlled prompt must preserve InputChanged, got {messages:?}"
    );
}

#[test]
fn live_prompt_enter_emits_submit_with_the_edited_value() {
    use iced_test::selector::Candidate;

    let vm = base_vm();
    let prompt_id = iced::widget::Id::from(PROMPT_INPUT_ID);
    let mut ui = iced_test::simulator(agent_prompt_row(&vm));
    let bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::TextInput {
                id: Some(id),
                bounds,
                ..
            } if *id == prompt_id => Some(bounds),
            _ => None,
        })
        .expect("the prompt row must mount its controlled text input");

    ui.point_at(bounds.center());
    let _ = ui.simulate([
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    let _ = ui.typewrite("summarize");
    let _ = ui.tap_key(iced::keyboard::key::Named::Enter);

    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.contains(&Message::Agent(AgentMessage::Submit {
            text: "summarize".to_string(),
        })),
        "Enter must submit the live editor value, got {messages:?}"
    );
}

#[test]
fn live_prompt_escape_restores_the_pre_edit_text() {
    use iced_test::selector::Candidate;

    let mut vm = base_vm();
    vm.command_input = prompt_model("original");
    let prompt_id = iced::widget::Id::from(PROMPT_INPUT_ID);
    let mut ui = iced_test::simulator(agent_prompt_row(&vm));
    let bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::TextInput {
                id: Some(id),
                bounds,
                ..
            } if *id == prompt_id => Some(bounds),
            _ => None,
        })
        .expect("the prompt row must mount its controlled text input");

    ui.point_at(bounds.center());
    let _ = ui.simulate([
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    let _ = ui.typewrite(" edited");
    let _ = ui.tap_key(iced::keyboard::key::Named::Escape);

    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.contains(&Message::Agent(AgentMessage::InputChanged {
            text: "original".to_string(),
        })),
        "Escape must synchronize the pre-edit text, got {messages:?}"
    );
    assert!(
        !messages
            .iter()
            .any(|message| matches!(message, Message::Agent(AgentMessage::Submit { .. }))),
        "Escape must never submit, got {messages:?}"
    );
}

#[test]
fn live_prompt_blur_syncs_without_submitting() {
    use iced_test::selector::Candidate;

    let vm = base_vm();
    let prompt_id = iced::widget::Id::from(PROMPT_INPUT_ID);
    let mut ui = iced_test::simulator(agent_prompt_row(&vm));
    let bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::TextInput {
                id: Some(id),
                bounds,
                ..
            } if *id == prompt_id => Some(bounds),
            _ => None,
        })
        .expect("the prompt row must mount its controlled text input");

    ui.point_at(bounds.center());
    let _ = ui.simulate([
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    let _ = ui.typewrite("draft");
    let _ = ui.click(">");

    let messages: Vec<Message> = ui.into_messages().collect();
    let last_change = messages.iter().rev().find_map(|message| match message {
        Message::Agent(AgentMessage::InputChanged { text }) => Some(text.as_str()),
        _ => None,
    });
    let focus_commit = messages.iter().rev().find_map(|message| match message {
        Message::Agent(AgentMessage::InputFocusCommitted { text }) => Some(text.as_str()),
        _ => None,
    });
    assert_eq!(
        last_change,
        Some("draft"),
        "the last keystroke must carry the settled value, got {messages:?}"
    );
    assert_eq!(
        focus_commit,
        Some("draft"),
        "the focus-loss commit must carry the settled value, got {messages:?}"
    );
    assert!(
        messages.contains(&Message::Agent(AgentMessage::InputFocusChanged {
            focused: false,
        })),
        "blur must emit InputFocusChanged(false), got {messages:?}"
    );
    assert!(
        !messages
            .iter()
            .any(|message| matches!(message, Message::Agent(AgentMessage::Submit { .. }))),
        "blur must never submit, got {messages:?}"
    );
}

#[test]
fn prompt_model_uses_command_input_as_its_only_value_and_has_no_clear_action() {
    let mut vm = base_vm();
    vm.command_input = prompt_model("draft");

    assert_eq!(vm.command_input.value, "draft");
    assert!(!vm.command_input.clearable);
}

// ---------------------------------------------------------------------------
// Selection store & prompt context-menu wrapper integration
// ---------------------------------------------------------------------------

#[test]
fn prompt_row_with_selection_keeps_input_selector_and_emits_context_menu() {
    use crate::ui_iced::selectable_text::{
        SelectionStore, SelectionSurfaceId, TextBlockId, TextPosition, TextSelection,
    };
    use iced_test::selector::Candidate;

    let mut vm = base_vm();
    vm.prompt_prefix = "notes >".to_string();
    vm.file_context = Some(("note.md".to_string(), FILE_CONTEXT_BASE_SIZE));
    vm.command_input = prompt_model("hello world");

    let store = SelectionStore::new();
    store.set_selection(TextSelection::new(
        SelectionSurfaceId::MarkdownViewer,
        TextPosition::new(TextBlockId(0), 0),
        TextPosition::new(TextBlockId(0), 5),
    ));
    assert!(store.has_selection(SelectionSurfaceId::MarkdownViewer));

    let prompt_id = iced::widget::Id::from(PROMPT_INPUT_ID);
    let mut ui = iced_test::simulator(super::agent_prompt_row_with_selection(&vm, store.clone()));

    assert!(ui.find("notes >").is_ok());
    assert!(ui.find("note.md").is_ok());

    let bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::TextInput {
                id: Some(id),
                bounds,
                ..
            } if *id == prompt_id => Some(bounds),
            _ => None,
        })
        .expect("agent_prompt_row_with_selection must keep PROMPT_INPUT_ID selectable");

    ui.point_at(bounds.center());
    let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Right,
    ))]);

    assert!(
        !store.has_selection(SelectionSurfaceId::MarkdownViewer),
        "right-clicking the prompt input must clear read-only selection"
    );

    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.iter().any(|message| matches!(
            message,
            Message::Agent(AgentMessage::PromptContextMenuOpened { .. })
        )),
        "right-clicking the wrapped prompt input must emit PromptContextMenuOpened, got {messages:?}"
    );
}

#[test]
fn prompt_row_with_selection_registers_distinct_context_block_ids() {
    use crate::ui_iced::selectable_text::{SelectionStore, SelectionSurfaceId};

    let mut vm = base_vm();
    vm.prompt_prefix = "notes >".to_string();
    vm.file_context = Some(("note.md".to_string(), FILE_CONTEXT_BASE_SIZE));

    let store = SelectionStore::new();
    let mut ui = iced_test::simulator(super::agent_prompt_row_with_selection(&vm, store.clone()));

    // Trigger one update pass so SelectableText registers its blocks in the store.
    let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved {
        position: iced::Point::new(1.0, 1.0),
    })]);

    assert!(store.select_all(SelectionSurfaceId::AgentContext));
    let selected = store
        .selected_text(SelectionSurfaceId::AgentContext)
        .expect("AgentContext selection should contain prompt prefix and file label");
    assert_eq!(selected, "notes >\nnote.md");
    assert_eq!(super::PROMPT_PREFIX_BLOCK_ID.0, 1);
    assert_eq!(super::FILE_CONTEXT_BLOCK_ID.0, 2);
}

#[test]
fn prompt_row_with_selection_left_click_clears_read_only_selection() {
    use crate::ui_iced::selectable_text::{
        SelectionStore, SelectionSurfaceId, TextBlockId, TextPosition, TextSelection,
    };
    use iced_test::selector::Candidate;

    let vm = base_vm();
    let store = SelectionStore::new();
    store.set_selection(TextSelection::new(
        SelectionSurfaceId::AgentTranscript,
        TextPosition::new(TextBlockId(0), 0),
        TextPosition::new(TextBlockId(0), 4),
    ));

    let prompt_id = iced::widget::Id::from(PROMPT_INPUT_ID);
    let mut ui = iced_test::simulator(super::agent_prompt_row_with_selection(&vm, store.clone()));
    let bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::TextInput {
                id: Some(id),
                bounds,
                ..
            } if *id == prompt_id => Some(bounds),
            _ => None,
        })
        .expect("the wrapped prompt input must remain findable");

    ui.point_at(bounds.center());
    let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Left,
    ))]);

    assert!(
        !store.has_selection(SelectionSurfaceId::AgentTranscript),
        "left-clicking the prompt input must clear read-only selection"
    );
}
