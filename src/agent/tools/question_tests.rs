//! Unit tests for `UserQuestionGate`, `PendingQuestions`, `ChannelQuestionGate`,
//! and `validate_and_normalize_input`.
//!
//! Sidecar of `question.rs`.

use super::*;
use crate::tools::dtos::QuestionInput;

fn simple_question(question: &str) -> QuestionInput {
    QuestionInput {
        id: None,
        question: question.to_string(),
        options: Vec::new(),
        allow_multiple: false,
        allow_free_text: true,
        free_text_placeholder: None,
    }
}

fn sample_request() -> AskQuestionsRequest {
    AskQuestionsRequest {
        title: Some("Confirm plan".to_string()),
        context: None,
        questions: vec![QuestionSpec {
            id: "q1".to_string(),
            question: "Proceed?".to_string(),
            options: vec!["Yes".to_string(), "No".to_string()],
            allow_multiple: false,
            allow_free_text: false,
            free_text_placeholder: None,
        }],
    }
}

#[test]
fn validate_accepts_single_choice_multi_choice_free_text_and_mixed() {
    let input = AskQuestionsInput {
        title: Some("  Setup  ".to_string()),
        context: Some("   ".to_string()),
        questions: vec![
            QuestionInput {
                id: Some(" mode ".to_string()),
                question: "  Pick mode  ".to_string(),
                options: vec![" Fast ".to_string(), " Safe ".to_string()],
                allow_multiple: false,
                allow_free_text: false,
                free_text_placeholder: Some("  ".to_string()),
            },
            QuestionInput {
                id: None,
                question: "Select targets".to_string(),
                options: vec!["Linux".to_string(), "Windows".to_string()],
                allow_multiple: true,
                allow_free_text: true,
                free_text_placeholder: Some("  Other target  ".to_string()),
            },
            QuestionInput {
                id: None,
                question: "Any notes?".to_string(),
                options: Vec::new(),
                allow_multiple: false,
                allow_free_text: false, // must be forced true when options are empty
                free_text_placeholder: Some("Enter notes".to_string()),
            },
        ],
    };

    let req = validate_and_normalize_input(input).expect("valid input");
    assert_eq!(req.title.as_deref(), Some("Setup"));
    assert_eq!(req.context, None);
    assert_eq!(req.questions.len(), 3);

    assert_eq!(req.questions[0].id, "mode");
    assert_eq!(req.questions[0].question, "Pick mode");
    assert_eq!(req.questions[0].options, vec!["Fast", "Safe"]);
    assert!(!req.questions[0].allow_multiple);
    assert!(!req.questions[0].allow_free_text);
    assert_eq!(req.questions[0].free_text_placeholder, None);

    assert_eq!(req.questions[1].id, "q1");
    assert!(req.questions[1].allow_multiple);
    assert!(req.questions[1].allow_free_text);
    assert_eq!(
        req.questions[1].free_text_placeholder.as_deref(),
        Some("Other target")
    );

    assert_eq!(req.questions[2].id, "q2");
    assert!(req.questions[2].options.is_empty());
    assert!(req.questions[2].allow_free_text);
    assert_eq!(
        req.questions[2].free_text_placeholder.as_deref(),
        Some("Enter notes")
    );
}

#[test]
fn validate_auto_ids_avoid_collisions_with_explicit_ids() {
    let input = AskQuestionsInput {
        title: None,
        context: None,
        questions: vec![
            simple_question("First auto"),
            QuestionInput {
                id: Some("q1".to_string()),
                ..simple_question("Explicit q1")
            },
            QuestionInput {
                id: Some("  ".to_string()),
                ..simple_question("Blank id becomes auto")
            },
            QuestionInput {
                id: Some("q3".to_string()),
                ..simple_question("Explicit q3")
            },
        ],
    };

    let req = validate_and_normalize_input(input).expect("valid input");
    let ids: Vec<&str> = req.questions.iter().map(|q| q.id.as_str()).collect();
    assert_eq!(ids, vec!["q2", "q1", "q4", "q3"]);
}

#[test]
fn validate_rejects_empty_questions_and_over_max_questions() {
    let empty = AskQuestionsInput {
        title: None,
        context: None,
        questions: Vec::new(),
    };
    assert!(validate_and_normalize_input(empty).is_err());

    let too_many = AskQuestionsInput {
        title: None,
        context: None,
        questions: (0..=MAX_QUESTIONS)
            .map(|i| simple_question(&format!("Q{i}")))
            .collect(),
    };
    assert!(validate_and_normalize_input(too_many).is_err());

    let exact_max = AskQuestionsInput {
        title: None,
        context: None,
        questions: (0..MAX_QUESTIONS)
            .map(|i| simple_question(&format!("Q{i}")))
            .collect(),
    };
    assert!(validate_and_normalize_input(exact_max).is_ok());
}

#[test]
fn validate_rejects_blank_question_duplicate_ids_blank_and_duplicate_options() {
    let blank_q = AskQuestionsInput {
        title: None,
        context: None,
        questions: vec![simple_question("   \t  ")],
    };
    assert!(validate_and_normalize_input(blank_q).is_err());

    let dup_ids = AskQuestionsInput {
        title: None,
        context: None,
        questions: vec![
            QuestionInput {
                id: Some("dup".to_string()),
                ..simple_question("First")
            },
            QuestionInput {
                id: Some(" dup ".to_string()),
                ..simple_question("Second")
            },
        ],
    };
    assert!(validate_and_normalize_input(dup_ids).is_err());

    let blank_opt = AskQuestionsInput {
        title: None,
        context: None,
        questions: vec![QuestionInput {
            options: vec!["A".to_string(), "   ".to_string()],
            ..simple_question("Pick one")
        }],
    };
    assert!(validate_and_normalize_input(blank_opt).is_err());

    let dup_opt = AskQuestionsInput {
        title: None,
        context: None,
        questions: vec![QuestionInput {
            options: vec!["Yes".to_string(), " Yes ".to_string()],
            ..simple_question("Pick one")
        }],
    };
    assert!(validate_and_normalize_input(dup_opt).is_err());
}

#[test]
fn pending_questions_at_most_once_clone_debug_and_eq() {
    let (tx, rx) = mpsc::sync_channel(1);
    let pending = PendingQuestions::new(sample_request(), tx);
    let cloned = pending.clone();

    assert_eq!(pending, cloned);
    let debug = format!("{pending:?}");
    assert!(debug.contains("PendingQuestions"));
    assert!(debug.contains(&pending.request_id.to_string()));
    assert!(!debug.contains("responder"));

    let answer = vec![QuestionAnswer {
        id: "q1".to_string(),
        question: "Proceed?".to_string(),
        selected_options: vec!["Yes".to_string()],
        free_text: None,
    }];
    assert!(cloned.respond(answer.clone()));
    assert!(!pending.respond(Vec::new()));
    assert!(!pending.cancel());

    assert_eq!(rx.recv().unwrap(), AskQuestionsOutcome::Answered(answer));

    // Different PendingQuestions instances have distinct request_ids.
    let (tx2, _rx2) = mpsc::sync_channel(1);
    let other = PendingQuestions::new(sample_request(), tx2);
    assert_ne!(pending, other);

    // Dropping one clone must NOT cancel the request while another clone is alive.
    let (tx3, rx3) = mpsc::sync_channel(1);
    let p3 = PendingQuestions::new(sample_request(), tx3);
    let p3_clone = p3.clone();
    drop(p3_clone);
    assert!(matches!(rx3.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert!(p3.cancel());
    assert_eq!(rx3.recv().unwrap(), AskQuestionsOutcome::Cancelled);
}

#[test]
fn unavailable_gate_returns_catalogued_error() {
    let gate = UnavailableQuestionGate;
    let cancel = AtomicBool::new(false);
    assert_eq!(
        gate.ask(sample_request(), &cancel).unwrap_err(),
        ERR_ASK_QUESTIONS_UNAVAILABLE
    );
}

#[test]
fn channel_gate_round_trips_answers_and_cancel() {
    let (gate, rx) = ChannelQuestionGate::new(Some(Duration::from_secs(5)));
    let cancel = Arc::new(AtomicBool::new(false));

    // Answered path.
    let g1 = gate.clone();
    let c1 = cancel.clone();
    let t1 = std::thread::spawn(move || g1.ask(sample_request(), &c1));
    let pending = rx.recv().expect("expected pending prompt");
    let answers = vec![QuestionAnswer {
        id: "q1".to_string(),
        question: "Proceed?".to_string(),
        selected_options: vec!["Yes".to_string()],
        free_text: Some("Go ahead".to_string()),
    }];
    assert!(pending.respond(answers.clone()));
    assert_eq!(
        t1.join().unwrap().unwrap(),
        AskQuestionsResponse {
            cancelled: false,
            answers,
        }
    );

    // Explicit cancel path.
    let g2 = gate.clone();
    let c2 = cancel.clone();
    let t2 = std::thread::spawn(move || g2.ask(sample_request(), &c2));
    let pending2 = rx.recv().expect("expected pending prompt");
    assert!(pending2.cancel());
    assert_eq!(
        t2.join().unwrap().unwrap(),
        AskQuestionsResponse {
            cancelled: true,
            answers: Vec::new(),
        }
    );
}

#[test]
fn channel_gate_handles_pre_cancelled_and_in_flight_cancel_flag() {
    let (gate, rx) = ChannelQuestionGate::new(Some(Duration::from_secs(5)));

    // Pre-cancelled never sends to channel.
    let pre = AtomicBool::new(true);
    assert_eq!(
        gate.ask(sample_request(), &pre).unwrap(),
        AskQuestionsResponse {
            cancelled: true,
            answers: Vec::new(),
        }
    );
    assert!(rx.try_recv().is_err());

    // In-flight cancel flag unblocks waiting thread promptly.
    let cancel = Arc::new(AtomicBool::new(false));
    let c_thread = cancel.clone();
    let g_thread = gate.clone();
    let handle = std::thread::spawn(move || g_thread.ask(sample_request(), &c_thread));
    let _pending = rx.recv().unwrap();
    cancel.store(true, Ordering::SeqCst);
    assert_eq!(
        handle.join().unwrap().unwrap(),
        AskQuestionsResponse {
            cancelled: true,
            answers: Vec::new(),
        }
    );
}

#[test]
fn channel_gate_handles_timeout_dropped_pending_and_closed_receiver() {
    // Timeout.
    let (timeout_gate, _rx) = ChannelQuestionGate::new(Some(Duration::from_millis(60)));
    let cancel = AtomicBool::new(false);
    assert_eq!(
        timeout_gate.ask(sample_request(), &cancel).unwrap_err(),
        ERR_ASK_QUESTIONS_TIMEOUT
    );

    // Dropped unanswered pending handle -> channel closed error.
    let (gate, rx) = ChannelQuestionGate::new(None);
    let g_thread = gate.clone();
    let handle = std::thread::spawn(move || {
        let cancel = AtomicBool::new(false);
        g_thread.ask(sample_request(), &cancel)
    });
    let pending = rx.recv().unwrap();
    drop(pending);
    assert_eq!(
        handle.join().unwrap().unwrap_err(),
        ERR_ASK_QUESTIONS_CHANNEL_CLOSED
    );

    // Closed receiver -> channel closed error immediately.
    drop(rx);
    assert_eq!(
        gate.ask(sample_request(), &cancel).unwrap_err(),
        ERR_ASK_QUESTIONS_CHANNEL_CLOSED
    );
}

#[test]
fn user_question_gate_ext_clone_and_debug() {
    let ext = UserQuestionGateExt(Arc::new(UnavailableQuestionGate));
    let cloned = ext.clone();
    assert!(Arc::ptr_eq(&ext.0, &cloned.0));
    let debug = format!("{ext:?}");
    assert!(debug.contains("UserQuestionGateExt"));
    assert!(debug.contains("dyn UserQuestionGate"));
}
