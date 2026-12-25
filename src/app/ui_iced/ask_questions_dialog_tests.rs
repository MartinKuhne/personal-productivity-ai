//! Unit, headless interaction, and visual-audit tests for the interactive
//! `ask_questions` modal dialog and [`IcedQuestionGate`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use fastmd_agent::strings::{ERR_ASK_QUESTIONS_CHANNEL_CLOSED, ERR_ASK_QUESTIONS_TIMEOUT};
use fastmd_agent::tools::question::{
    AskQuestionsOutcome, AskQuestionsRequest, PendingQuestions, QuestionSpec, UserQuestionGate,
};
use hoarfrost::surface::modal::VIEWPORT_GUTTER;
use hoarfrost::test_helpers::screenshot;
use iced::{Point, Rectangle, Size};
use iced_test::selector::Candidate;
use uuid::Uuid;

use super::*;
use crate::bus::core::Bus;
use crate::bus::events::{AgentEvent, ConfigArrived, UserCommand};
use crate::config::{AppConfig, InMemoryConfigStorage};
use crate::ui::PersistedUiState;
use crate::ui::theme::Palette;
use crate::ui_iced::app::{AppState, CLOSED_LAYER_ASK_QUESTIONS, OverlayLayer, build_state};
use crate::ui_iced::message::{
    AskQuestionsMessage, InboundMessage, Message, OverlayMessage, WindowMessage,
};
use crate::ui_iced::persisted::InMemoryUiStateStorage;
use crate::ui_iced::update::update;
use crate::ui_iced::view::view;

const VIEWPORT: Size = Size::new(1000.0, 700.0);

type Sim<'a> = iced_test::Simulator<'a, Message, iced::Theme, iced::Renderer>;

fn sample_request() -> AskQuestionsRequest {
    AskQuestionsRequest {
        title: Some("Clarify refactoring scope".to_string()),
        context: Some(
            "A few quick choices will help keep the patch focused and avoid rework.".to_string(),
        ),
        questions: vec![
            QuestionSpec {
                id: "target_arch".to_string(),
                question: "Which module structure should we use?".to_string(),
                options: vec![
                    "Keep existing module layout".to_string(),
                    "Extract a dedicated submodule".to_string(),
                    "Consolidate into one helper file".to_string(),
                ],
                allow_multiple: false,
                allow_free_text: true,
                free_text_placeholder: Some("Describe another layout if preferred…".to_string()),
            },
            QuestionSpec {
                id: "checks".to_string(),
                question: "Which verification steps should run?".to_string(),
                options: vec![
                    "Unit tests".to_string(),
                    "Headless UI tests".to_string(),
                    "Clippy lint pass".to_string(),
                ],
                allow_multiple: true,
                allow_free_text: true,
                free_text_placeholder: None,
            },
            QuestionSpec {
                id: "notes".to_string(),
                question: "Any constraints or edge cases to watch for?".to_string(),
                options: vec![],
                allow_multiple: false,
                allow_free_text: true,
                free_text_placeholder: Some("e.g. preserve backwards compatibility…".to_string()),
            },
        ],
    }
}

fn make_pending(
    request: AskQuestionsRequest,
) -> (PendingQuestions, mpsc::Receiver<AskQuestionsOutcome>) {
    let (tx, rx) = mpsc::sync_channel(1);
    (PendingQuestions::new(request, tx), rx)
}

fn app_state_in_memory() -> AppState {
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

fn type_into_input(state: &mut AppState, input_id: &str, text: &str) {
    let _ = drive(state, |ui| {
        let bounds = find_text_input_bounds(ui, input_id);
        click_point(ui, bounds.center());
        let _ = ui.typewrite(text);
    });
}

// ---------------------------------------------------------------------------
// Tier 1: Sizing, state queue, lifecycle cancellation, and IcedQuestionGate
// ---------------------------------------------------------------------------

#[test]
fn card_size_uses_tools_policy_and_clamps_to_gutter() {
    let default = ask_questions_card_size(Size::new(1000.0, 700.0));
    assert_eq!(default.width, 720.0);
    assert!(default.height <= 700.0 * 0.9 + f32::EPSILON);
    assert!(default.height >= 320.0);

    let tiny = ask_questions_card_size(Size::new(300.0, 200.0));
    assert_eq!(tiny.width, 300.0 - VIEWPORT_GUTTER);
    assert_eq!(tiny.height, 200.0 - VIEWPORT_GUTTER);
}

#[test]
fn submit_is_gated_until_answered_and_absorbed_is_noop() {
    let mut state = AskQuestionsDialogState::new();
    let (pending, _rx) = make_pending(sample_request());
    state.open(pending);

    assert!(state.is_open());
    assert_eq!(
        state.apply(AskQuestionsMessage::Absorbed),
        AskQuestionsAction::Updated
    );
    assert_eq!(
        state.apply(AskQuestionsMessage::Submit),
        AskQuestionsAction::Updated
    );
    assert!(state.is_open());

    state.apply(AskQuestionsMessage::FreeTextChanged {
        question: 2,
        value: "   ".to_string(),
    });
    assert_eq!(
        state.apply(AskQuestionsMessage::Submit),
        AskQuestionsAction::Updated
    );
    assert!(state.is_open());
}

#[test]
fn queue_preserves_fifo_order_and_advances_on_submit_and_cancel() {
    let mut state = AskQuestionsDialogState::new();
    let mut req1 = sample_request();
    req1.title = Some("First".to_string());
    let mut req2 = sample_request();
    req2.title = Some("Second".to_string());
    let mut req3 = sample_request();
    req3.title = Some("Third".to_string());

    let (p1, _rx1) = make_pending(req1);
    let (p2, _rx2) = make_pending(req2);
    let (p3, _rx3) = make_pending(req3);

    state.open(p1.clone());
    state.open(p2.clone());
    state.open(p3.clone());
    assert_eq!(state.queued_count(), 2);
    assert_eq!(
        state.active_pending().map(|p| p.request_id),
        Some(p1.request_id)
    );

    state.apply(AskQuestionsMessage::SelectSingle {
        question: 0,
        option: 1,
    });
    match state.apply(AskQuestionsMessage::Submit) {
        AskQuestionsAction::Submit(submitted, answers) => {
            assert_eq!(submitted.request_id, p1.request_id);
            assert_eq!(
                answers[0].selected_options,
                vec!["Extract a dedicated submodule"]
            );
        }
        other => panic!("expected Submit, got {other:?}"),
    }

    assert_eq!(state.queued_count(), 1);
    assert_eq!(
        state.active_pending().map(|p| p.request_id),
        Some(p2.request_id)
    );

    match state.apply(AskQuestionsMessage::Cancel) {
        AskQuestionsAction::Cancel(cancelled) => {
            assert_eq!(cancelled.request_id, p2.request_id);
        }
        other => panic!("expected Cancel, got {other:?}"),
    }

    assert_eq!(state.queued_count(), 0);
    assert_eq!(
        state.active_pending().map(|p| p.request_id),
        Some(p3.request_id)
    );
    assert!(state.cancel_if_open());
    assert!(!state.is_open());
    assert!(!state.cancel_if_open());
}

#[test]
fn cancel_if_open_cancels_active_and_all_queued_requests() {
    let mut state = AskQuestionsDialogState::new();
    let (p1, rx1) = make_pending(sample_request());
    let (p2, rx2) = make_pending(sample_request());
    state.open(p1);
    state.open(p2);

    assert!(state.cancel_if_open());
    assert!(!state.is_open());
    assert_eq!(state.queued_count(), 0);
    assert_eq!(rx1.try_recv(), Ok(AskQuestionsOutcome::Cancelled));
    assert_eq!(rx2.try_recv(), Ok(AskQuestionsOutcome::Cancelled));
}

#[test]
fn escape_and_lifecycle_events_close_and_cancel_pending_requests() {
    // 1. Escape / close_topmost
    let mut state = app_state_in_memory();
    let (p1, rx1) = make_pending(sample_request());
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(p1)),
    );
    assert_eq!(state.mounted_layers(), vec![OverlayLayer::AskQuestions]);
    assert_eq!(
        state.overlay.close_topmost(),
        Some(CLOSED_LAYER_ASK_QUESTIONS)
    );
    assert_eq!(rx1.try_recv(), Ok(AskQuestionsOutcome::Cancelled));

    // 2. CancelAgent
    let (p2, rx2) = make_pending(sample_request());
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(p2)),
    );
    let _ = update(&mut state, Message::Command(UserCommand::CancelAgent));
    assert!(!state.overlay.ask_questions.is_open());
    assert_eq!(rx2.try_recv(), Ok(AskQuestionsOutcome::Cancelled));

    // 3. AgentEvent::SessionFinished
    let (p3, rx3) = make_pending(sample_request());
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(p3)),
    );
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Agent(Arc::new(
            AgentEvent::SessionFinished {
                session_id: Uuid::new_v4(),
                history: Vec::new(),
            },
        ))),
    );
    assert!(!state.overlay.ask_questions.is_open());
    assert_eq!(rx3.try_recv(), Ok(AskQuestionsOutcome::Cancelled));

    // 4. AgentEvent::Failed inside batch
    let (p4, rx4) = make_pending(sample_request());
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(p4)),
    );
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::AgentBatch(vec![Arc::new(
            AgentEvent::Failed {
                session_id: Uuid::new_v4(),
                error: "boom".to_string(),
            },
        )])),
    );
    assert!(!state.overlay.ask_questions.is_open());
    assert_eq!(rx4.try_recv(), Ok(AskQuestionsOutcome::Cancelled));

    // 5. Window CloseRequested
    let (p5, rx5) = make_pending(sample_request());
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(p5)),
    );
    let _ = update(
        &mut state,
        Message::Window(WindowMessage::CloseRequested(iced::window::Id::unique())),
    );
    assert!(!state.overlay.ask_questions.is_open());
    assert_eq!(rx5.try_recv(), Ok(AskQuestionsOutcome::Cancelled));
}

#[test]
fn iced_question_gate_round_trip_answered_and_cancelled() {
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let gate = IcedQuestionGate::new(tx, Some(Duration::from_secs(2)));
    let cancel_flag = AtomicBool::new(false);

    // Answered round-trip
    let gate_clone = gate.clone();
    let req = sample_request();
    let worker = std::thread::spawn(move || gate_clone.ask(req, &AtomicBool::new(false)));

    let pending = futures::executor::block_on(futures::StreamExt::next(&mut rx))
        .expect("pending request must arrive");
    let answer = fastmd_agent::tools::dtos::QuestionAnswer {
        id: "target_arch".to_string(),
        question: "Which module structure should we use?".to_string(),
        selected_options: vec!["Keep existing module layout".to_string()],
        free_text: Some("Minimal diff".to_string()),
    };
    assert!(pending.respond(vec![answer.clone()]));
    let resp = worker.join().expect("worker join").expect("ask ok");
    assert!(!resp.cancelled);
    assert_eq!(resp.answers, vec![answer]);

    // Cancelled round-trip
    let gate_clone = gate.clone();
    let req = sample_request();
    let worker = std::thread::spawn(move || gate_clone.ask(req, &AtomicBool::new(false)));
    let pending = futures::executor::block_on(futures::StreamExt::next(&mut rx))
        .expect("pending request must arrive");
    assert!(pending.cancel());
    let resp = worker.join().expect("worker join").expect("ask ok");
    assert!(resp.cancelled);
    assert!(resp.answers.is_empty());

    // Pre-cancelled flag skips sending altogether
    cancel_flag.store(true, Ordering::SeqCst);
    let resp = gate.ask(sample_request(), &cancel_flag).expect("ask ok");
    assert!(resp.cancelled);
    assert!(resp.answers.is_empty());
}

#[test]
fn iced_question_gate_cancel_flag_timeout_and_disconnect() {
    // Mid-wait cancel_flag abort
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let gate = IcedQuestionGate::new(tx, Some(Duration::from_secs(5)));
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cancel_clone = Arc::clone(&cancel_flag);
    let worker = std::thread::spawn(move || gate.ask(sample_request(), &cancel_clone));
    let _pending = futures::executor::block_on(futures::StreamExt::next(&mut rx))
        .expect("pending request must arrive");
    cancel_flag.store(true, Ordering::SeqCst);
    let resp = worker.join().expect("worker join").expect("ask ok");
    assert!(resp.cancelled);

    // Timeout
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let gate = IcedQuestionGate::new(tx, Some(Duration::from_millis(60)));
    let worker = std::thread::spawn(move || gate.ask(sample_request(), &AtomicBool::new(false)));
    let _kept_alive = futures::executor::block_on(futures::StreamExt::next(&mut rx))
        .expect("pending request must arrive");
    let err = worker
        .join()
        .expect("worker join")
        .expect_err("must timeout");
    assert_eq!(err, ERR_ASK_QUESTIONS_TIMEOUT);

    // Disconnected request receiver
    let (tx, rx) = futures::channel::mpsc::unbounded();
    drop(rx);
    let gate = IcedQuestionGate::new(tx, Some(Duration::from_secs(1)));
    let err = gate
        .ask(sample_request(), &AtomicBool::new(false))
        .expect_err("must fail closed");
    assert_eq!(err, ERR_ASK_QUESTIONS_CHANNEL_CLOSED);

    // Dropped pending responder without answering
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let gate = IcedQuestionGate::new(tx, Some(Duration::from_secs(5)));
    let worker = std::thread::spawn(move || gate.ask(sample_request(), &AtomicBool::new(false)));
    let pending = futures::executor::block_on(futures::StreamExt::next(&mut rx))
        .expect("pending request must arrive");
    drop(pending);
    let err = worker
        .join()
        .expect("worker join")
        .expect_err("must detect dropped responder");
    assert_eq!(err, ERR_ASK_QUESTIONS_CHANNEL_CLOSED);
}

// ---------------------------------------------------------------------------
// Tier 2: Headless Simulator interaction tests
// ---------------------------------------------------------------------------

#[test]
fn simulator_selects_radio_checkboxes_free_text_and_submits() {
    let mut state = app_state_in_memory();
    let (pending, rx) = make_pending(sample_request());
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(pending)),
    );

    // Card id is present in view
    {
        let mut ui = full_sim(&state);
        let card_id = iced::widget::Id::from(ASK_QUESTIONS_CARD_ID);
        let card_bounds = ui
            .find(|candidate: Candidate<'_>| match candidate {
                Candidate::Container {
                    id: Some(id),
                    bounds,
                    ..
                } if *id == card_id => Some(bounds),
                _ => None,
            })
            .expect("ASK_QUESTIONS_CARD_ID container must exist in view");
        assert!(card_bounds.width > 0.0 && card_bounds.height > 0.0);
    }

    // Select single radio option 1
    let _ = click_text(&mut state, "Extract a dedicated submodule");
    // Enter secondary free text on question 0
    type_into_input(&mut state, &question_text_id(0), "keep traits small");

    // Toggle two checkboxes on question 1
    let _ = click_focus_id(&mut state, &question_checkbox_id(1, 0));
    let _ = click_focus_id(&mut state, &question_checkbox_id(1, 2));

    // Enter free text on question 2 (free-text-only)
    type_into_input(&mut state, &question_text_id(2), "avoid API breaks");

    assert_eq!(state.models.ask_questions.answered_count, 3);
    assert!(state.models.ask_questions.can_submit);

    // Submit via footer button
    let _ = click_focus_id(&mut state, ASK_QUESTIONS_SUBMIT_ID);

    assert!(!state.overlay.ask_questions.is_open());
    match rx.try_recv().expect("outcome must arrive") {
        AskQuestionsOutcome::Answered(answers) => {
            assert_eq!(answers.len(), 3);
            assert_eq!(answers[0].id, "target_arch");
            assert_eq!(
                answers[0].selected_options,
                vec!["Extract a dedicated submodule"]
            );
            assert_eq!(answers[0].free_text.as_deref(), Some("keep traits small"));

            assert_eq!(answers[1].id, "checks");
            assert_eq!(
                answers[1].selected_options,
                vec!["Unit tests", "Clippy lint pass"]
            );
            assert_eq!(answers[1].free_text, None);

            assert_eq!(answers[2].id, "notes");
            assert!(answers[2].selected_options.is_empty());
            assert_eq!(answers[2].free_text.as_deref(), Some("avoid API breaks"));
        }
        other => panic!("expected Answered, got {other:?}"),
    }
}

#[test]
fn simulator_cancel_button_close_button_and_escape_cancel_prompt() {
    // Footer Cancel button
    let mut state = app_state_in_memory();
    let (p1, rx1) = make_pending(sample_request());
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(p1)),
    );
    let _ = click_focus_id(&mut state, ASK_QUESTIONS_CANCEL_ID);
    assert!(!state.overlay.ask_questions.is_open());
    assert_eq!(rx1.try_recv(), Ok(AskQuestionsOutcome::Cancelled));

    // Header close `×` button
    let (p2, rx2) = make_pending(sample_request());
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(p2)),
    );
    let _ = click_focus_id(&mut state, ASK_QUESTIONS_CLOSE_ID);
    assert!(!state.overlay.ask_questions.is_open());
    assert_eq!(rx2.try_recv(), Ok(AskQuestionsOutcome::Cancelled));

    // Escape key via reducer
    let (p3, rx3) = make_pending(sample_request());
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(p3)),
    );
    let _ = update(&mut state, Message::Overlay(OverlayMessage::EscapePressed));
    assert!(!state.overlay.ask_questions.is_open());
    assert_eq!(rx3.try_recv(), Ok(AskQuestionsOutcome::Cancelled));
}

// ---------------------------------------------------------------------------
// Visual audit screenshots (ignored by default)
// ---------------------------------------------------------------------------

/// Captures full-window (`1000 × 700`, `pixel_scale = 1.0`, dark theme)
/// screenshots of the Ask Questions modal into `FASTMD_CAPTURE_ASK_QUESTIONS_DIR`
/// for visual audit ([RUST-006]).
#[test]
#[ignore = "visual audit capture; run with FASTMD_CAPTURE_ASK_QUESTIONS_DIR=<dir> --ignored"]
fn capture_ask_questions_dialog_visual_audit_screenshots() {
    let out_dir = PathBuf::from(
        std::env::var("FASTMD_CAPTURE_ASK_QUESTIONS_DIR")
            .expect("set FASTMD_CAPTURE_ASK_QUESTIONS_DIR to capture screenshots"),
    );
    std::fs::create_dir_all(&out_dir).expect("create screenshot output dir");

    let clear = Palette::pro().surface_base;
    let save_shot = |state: &AppState, filename: &str| {
        let rgba = screenshot(VIEWPORT, 1.0, clear, view(state));
        let img = image::RgbaImage::from_raw(VIEWPORT.width as u32, VIEWPORT.height as u32, rgba)
            .expect("valid RGBA dimensions");
        img.save(out_dir.join(filename))
            .unwrap_or_else(|e| panic!("failed to save {filename}: {e}"));
    };

    let mut state = app_state_in_memory();
    let (pending, _rx) = make_pending(sample_request());
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::QuestionsRequested(pending)),
    );

    // 1. Initial unselected state
    save_shot(&state, "ask_questions_initial.png");

    // 2. Answered state with radio, checkboxes, and free text entered
    let _ = update(
        &mut state,
        Message::AskQuestions(AskQuestionsMessage::SelectSingle {
            question: 0,
            option: 1,
        }),
    );
    let _ = update(
        &mut state,
        Message::AskQuestions(AskQuestionsMessage::ToggleMulti {
            question: 1,
            option: 0,
        }),
    );
    let _ = update(
        &mut state,
        Message::AskQuestions(AskQuestionsMessage::ToggleMulti {
            question: 1,
            option: 2,
        }),
    );
    let _ = update(
        &mut state,
        Message::AskQuestions(AskQuestionsMessage::FreeTextChanged {
            question: 0,
            value: "Keep the existing public API intact".to_string(),
        }),
    );
    let _ = update(
        &mut state,
        Message::AskQuestions(AskQuestionsMessage::FreeTextChanged {
            question: 2,
            value: "No new external dependencies; verify dark-theme contrast.".to_string(),
        }),
    );
    save_shot(&state, "ask_questions_answered.png");
}
