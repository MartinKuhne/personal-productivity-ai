//! Unit tests for the `interaction` built-in tool provider and `ask_questions` tool.
//!
//! Sidecar of `interaction.rs`.

use super::*;
use crate::config::AgentConfig;
use crate::strings::ERR_ASK_QUESTIONS_UNAVAILABLE;
use crate::tools::Safety;
use crate::tools::context::ToolContextBuilder;
use crate::tools::observer::DefaultFileObserver;
use crate::tools::question::{ChannelQuestionGate, UserQuestionGateExt};
use std::time::Duration;

fn ctx_with_gate(gate: Arc<dyn crate::tools::question::UserQuestionGate>) -> ToolContext {
    ToolContextBuilder::new(
        Arc::new(AgentConfig::default()),
        Arc::new(DefaultFileObserver),
    )
    .with_extension(Arc::new(UserQuestionGateExt(gate)))
    .build()
}

#[test]
fn interaction_provider_registers_ask_questions_mutating() {
    let provider = InteractionProvider;
    assert_eq!(provider.id(), "interaction");
    assert_eq!(
        provider.group(),
        ToolGroupId::Internal(InternalToolGroup::Interaction)
    );
    let tools = provider.tools();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].descriptor.name, "ask_questions");
    assert_eq!(tools[0].descriptor.safety, Safety::Mutating);
    assert_eq!(AskQuestionsTool.safety(), Safety::Mutating);
    assert!(AskQuestionsTool.descriptor().parameters_schema.is_object());
}

#[test]
fn execute_ask_questions_round_trips_answers() {
    let (gate, rx) = ChannelQuestionGate::new(Some(Duration::from_secs(5)));
    let ctx = ctx_with_gate(Arc::new(gate));
    let args = r#"{
        "title": "Decision",
        "questions": [
            {"question": "Choose one", "options": ["A", "B"]}
        ]
    }"#;

    let handle = std::thread::spawn(move || AskQuestionsTool.execute(&ctx, args));
    let pending = rx.recv().expect("expected pending question");
    assert_eq!(pending.request.title.as_deref(), Some("Decision"));
    assert_eq!(pending.request.questions[0].id, "q1");
    assert!(pending.respond(vec![dtos::QuestionAnswer {
        id: "q1".to_string(),
        question: "Choose one".to_string(),
        selected_options: vec!["B".to_string()],
        free_text: None,
    }]));

    let val = handle.join().unwrap().expect("tool should succeed");
    let parsed: dtos::AskQuestionsResponse = serde_json::from_value(val).unwrap();
    assert!(!parsed.cancelled);
    assert_eq!(parsed.answers.len(), 1);
    assert_eq!(parsed.answers[0].selected_options, vec!["B"]);
}

#[test]
fn execute_ask_questions_errors_without_gate_or_with_invalid_args() {
    let default_ctx = ToolContext::default();
    let err = AskQuestionsTool
        .execute(&default_ctx, r#"{"questions":[{"question":"Hi?"}]}"#)
        .unwrap_err()
        .to_string();
    assert!(err.contains(ERR_ASK_QUESTIONS_UNAVAILABLE), "err: {err}");

    let bad_json = AskQuestionsTool
        .execute(&default_ctx, "{not json")
        .unwrap_err()
        .to_string();
    assert!(bad_json.contains("Invalid args"), "err: {bad_json}");

    let empty_q = AskQuestionsTool
        .execute(&default_ctx, r#"{"questions":[]}"#)
        .unwrap_err()
        .to_string();
    assert!(empty_q.contains("At least one question"), "err: {empty_q}");
}
