//! Narrow end-to-end integration tests for the `ask_questions` tool seam.
//!
//! Exercises the real cross-crate flow using in-memory storage only ([RUST-004],
//! [RUST-006]): `ToolExecutor` dispatches `ask_questions` through
//! `IcedQuestionGate` over `futures::channel::mpsc::unbounded`, the resulting
//! `PendingQuestions` enters `AppState` via `InboundMessage::QuestionsRequested`,
//! the headless iced `Simulator` interacts with the live modal view (or presses
//! Escape), and `PendingQuestions::respond` / `cancel` unblocks `ToolExecutor`
//! with the exact `ToolCallRecord` JSON payload.

use std::sync::Arc;
use std::time::Duration;

use fastmd::agent::config::AgentConfig;
use fastmd::agent::tools::ToolCache;
use fastmd::agent::tools::extensions::Extensions;
use fastmd::agent::tools::observer::DefaultFileObserver;
use fastmd::agent::tools::question::{PendingQuestions, UserQuestionGateExt};
use fastmd::agent::tools::registry::ToolRegistry;
use fastmd::agent::{AgentToolContext, ToolExecutor, ToolExecutorBuilder};
use fastmd::bus::core::Bus;
use fastmd::bus::events::ConfigArrived;
use fastmd::config::{AppConfig, InMemoryConfigStorage};
use fastmd::ui::PersistedUiState;
use fastmd::ui_iced::app::{AppState, build_state};
use fastmd::ui_iced::ask_questions_dialog::{
    ASK_QUESTIONS_SUBMIT_ID, IcedQuestionGate, question_text_id,
};
use fastmd::ui_iced::message::{InboundMessage, Message, OverlayMessage};
use fastmd::ui_iced::persisted::InMemoryUiStateStorage;
use fastmd::ui_iced::update::update;
use fastmd::ui_iced::view::view;
use iced::{Point, Rectangle, Size};
use iced_test::selector::Candidate;

const VIEWPORT: Size = Size::new(1000.0, 700.0);

type Sim<'a> = iced_test::Simulator<'a, Message, iced::Theme, iced::Renderer>;

fn make_app_state() -> AppState {
    let config_storage = Arc::new(InMemoryConfigStorage::new());
    let ui_storage = Arc::new(InMemoryUiStateStorage::new());
    let bus = Bus::<ConfigArrived>::new();
    let mut state = build_state(
        AppConfig::default(),
        &bus,
        config_storage,
        ui_storage,
        PersistedUiState::default(),
    );
    state.viewport = VIEWPORT;
    state.rebuild_view_models();
    state
}

fn make_executor_with_iced_gate() -> (
    ToolExecutor,
    futures::channel::mpsc::UnboundedReceiver<PendingQuestions>,
) {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    let gate = IcedQuestionGate::new(tx, Some(Duration::from_secs(5)));
    let mut extensions = Extensions::new();
    extensions.insert(Arc::new(UserQuestionGateExt(Arc::new(gate))));

    let tool_context = Arc::new(arc_swap::ArcSwap::from_pointee(AgentToolContext::new(
        ToolRegistry::new(),
    )));
    let executor = ToolExecutorBuilder::new(
        Arc::new(AgentConfig::default()),
        Arc::new(DefaultFileObserver),
        Arc::new(ToolCache::new()),
        tool_context,
    )
    .with_extensions(extensions)
    .build();
    (executor, rx)
}

fn ask_questions_tool_call() -> serde_json::Value {
    let args = serde_json::json!({
        "title": "Confirm integration choice",
        "questions": [
            {
                "id": "strategy",
                "question": "Which approach should we take?",
                "options": ["Keep minimal", "Refactor first"],
                "allow_multiple": false,
                "allow_free_text": true
            }
        ]
    });
    serde_json::json!({
        "id": "call_ask_1",
        "function": {
            "name": "ask_questions",
            "arguments": args.to_string(),
        }
    })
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

fn drive<F>(state: &mut AppState, interact: F)
where
    F: FnOnce(&mut Sim<'_>),
{
    let emitted: Vec<Message> = {
        let mut ui =
            iced_test::Simulator::with_size(iced::Settings::default(), VIEWPORT, view(state));
        interact(&mut ui);
        ui.into_messages().collect()
    };
    for message in emitted {
        let _ = update(state, message);
    }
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

#[test]
fn ask_questions_end_to_end_answered_with_choice_and_free_text() {
    let mut state = make_app_state();
    let (executor, mut rx) = make_executor_with_iced_gate();
    let call = ask_questions_tool_call();

    let worker = std::thread::spawn(move || executor.execute_all(&[call]));
    let pending = futures::executor::block_on(futures::StreamExt::next(&mut rx))
        .expect("IcedQuestionGate must deliver PendingQuestions");

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(pending)),
    );
    assert!(state.overlay.ask_questions.is_open());

    drive(&mut state, |ui| {
        let option = find_text_bounds(ui, "Keep minimal");
        click_point(ui, option.center());
    });
    drive(&mut state, |ui| {
        let input = find_text_input_bounds(ui, &question_text_id(0));
        click_point(ui, input.center());
        let _ = ui.typewrite("add regression test");
    });
    drive(&mut state, |ui| {
        let submit = find_focusable_bounds(ui, ASK_QUESTIONS_SUBMIT_ID);
        click_point(ui, submit.center());
    });

    assert!(!state.overlay.ask_questions.is_open());
    let (records, effects) = worker.join().expect("ToolExecutor thread panicked");
    assert!(effects.is_empty());
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].call_id, "call_ask_1");
    assert_eq!(records[0].name, "ask_questions");

    let outer: serde_json::Value =
        serde_json::from_str(&records[0].result).expect("ToolCallRecord result must be JSON");
    assert_eq!(outer["status"], "success");
    let data = &outer["data"];
    assert_eq!(data["cancelled"], false);
    assert_eq!(
        data["answers"],
        serde_json::json!([
            {
                "id": "strategy",
                "question": "Which approach should we take?",
                "selected_options": ["Keep minimal"],
                "free_text": "add regression test"
            }
        ])
    );
}

#[test]
fn ask_questions_end_to_end_cancelled_via_escape() {
    let mut state = make_app_state();
    let (executor, mut rx) = make_executor_with_iced_gate();
    let call = ask_questions_tool_call();

    let worker = std::thread::spawn(move || executor.execute_all(&[call]));
    let pending = futures::executor::block_on(futures::StreamExt::next(&mut rx))
        .expect("IcedQuestionGate must deliver PendingQuestions");

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(pending)),
    );
    assert!(state.overlay.ask_questions.is_open());

    let _ = update(&mut state, Message::Overlay(OverlayMessage::EscapePressed));
    assert!(!state.overlay.ask_questions.is_open());

    let (records, effects) = worker.join().expect("ToolExecutor thread panicked");
    assert!(effects.is_empty());
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].call_id, "call_ask_1");
    assert_eq!(records[0].name, "ask_questions");

    let outer: serde_json::Value =
        serde_json::from_str(&records[0].result).expect("ToolCallRecord result must be JSON");
    assert_eq!(outer["status"], "success");
    let data = &outer["data"];
    assert_eq!(data["cancelled"], true);
    assert_eq!(data["answers"], serde_json::json!([]));
}
