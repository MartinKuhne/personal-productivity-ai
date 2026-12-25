//! Unit tests for the framework-free `ask_questions` draft state.

use super::*;
use fastmd_agent::tools::question::{AskQuestionsRequest, QuestionSpec};

fn sample_request() -> AskQuestionsRequest {
    AskQuestionsRequest {
        title: Some("Clarify scope".to_string()),
        context: Some("A couple of details before editing.".to_string()),
        questions: vec![
            QuestionSpec {
                id: "q_single".to_string(),
                question: "Which target?".to_string(),
                options: vec!["Alpha".to_string(), "Beta".to_string(), "Gamma".to_string()],
                allow_multiple: false,
                allow_free_text: true,
                free_text_placeholder: None,
            },
            QuestionSpec {
                id: "q_multi".to_string(),
                question: "Which checks?".to_string(),
                options: vec!["Unit".to_string(), "Clippy".to_string(), "Fmt".to_string()],
                allow_multiple: true,
                allow_free_text: true,
                free_text_placeholder: Some("Extra check…".to_string()),
            },
            QuestionSpec {
                id: "q_text".to_string(),
                question: "Any constraints?".to_string(),
                options: vec![],
                allow_multiple: false,
                allow_free_text: true,
                free_text_placeholder: None,
            },
            QuestionSpec {
                id: "q_choice_only".to_string(),
                question: "Proceed?".to_string(),
                options: vec!["Yes".to_string(), "No".to_string()],
                allow_multiple: false,
                allow_free_text: false,
                free_text_placeholder: None,
            },
        ],
    }
}

#[test]
fn starts_unselected_and_cannot_submit() {
    let draft = AskQuestionsDraft::from_request(sample_request());
    assert_eq!(draft.answers.len(), 4);
    assert_eq!(draft.answered_count(), 0);
    assert!(!draft.can_submit());
    assert!(draft.answers.iter().all(|a| a.selected_single.is_none()
        && a.selected_multi.is_empty()
        && a.free_text.is_empty()));
}

#[test]
fn single_select_replaces_previous_and_preserves_free_text() {
    let mut draft = AskQuestionsDraft::from_request(sample_request());
    draft.select_single(0, 0);
    draft.select_single(0, 2);
    draft.set_free_text(0, "  custom detail  ".to_string());

    assert_eq!(draft.answered_count(), 1);
    assert!(draft.can_submit());

    let answers = draft.to_answers();
    assert_eq!(answers[0].id, "q_single");
    assert_eq!(answers[0].question, "Which target?");
    assert_eq!(answers[0].selected_options, vec!["Gamma"]);
    assert_eq!(answers[0].free_text.as_deref(), Some("custom detail"));
}

#[test]
fn multi_select_toggles_in_option_order_and_preserves_free_text() {
    let mut draft = AskQuestionsDraft::from_request(sample_request());
    draft.toggle_multi(1, 2);
    draft.toggle_multi(1, 0);
    draft.toggle_multi(1, 1);
    draft.toggle_multi(1, 1); // untoggle middle
    draft.set_free_text(1, "  also docs ".to_string());

    let answers = draft.to_answers();
    assert_eq!(answers[1].selected_options, vec!["Unit", "Fmt"]);
    assert_eq!(answers[1].free_text.as_deref(), Some("also docs"));
}

#[test]
fn whitespace_only_free_text_does_not_count_as_answered() {
    let mut draft = AskQuestionsDraft::from_request(sample_request());
    draft.set_free_text(2, "   \t\n  ".to_string());
    assert_eq!(draft.answered_count(), 0);
    assert!(!draft.can_submit());
    assert_eq!(draft.to_answers()[2].free_text, None);

    draft.set_free_text(2, "  Keep it small ".to_string());
    assert_eq!(draft.answered_count(), 1);
    assert!(draft.can_submit());
    assert_eq!(
        draft.to_answers()[2].free_text.as_deref(),
        Some("Keep it small")
    );
}

#[test]
fn ignores_mismatched_and_out_of_bounds_mutations() {
    let mut draft = AskQuestionsDraft::from_request(sample_request());
    // Out-of-bounds question & option indices.
    draft.select_single(99, 0);
    draft.select_single(0, 99);
    draft.toggle_multi(99, 0);
    draft.toggle_multi(1, 99);
    draft.set_free_text(99, "nope".to_string());

    // Wrong question kind.
    draft.toggle_multi(0, 0);
    draft.select_single(1, 0);
    draft.select_single(2, 0);
    draft.toggle_multi(2, 0);

    // Free text disabled.
    draft.set_free_text(3, "disallowed".to_string());

    assert_eq!(draft.answered_count(), 0);
    assert!(!draft.can_submit());
    assert_eq!(draft.to_answers()[3].free_text, None);
}
