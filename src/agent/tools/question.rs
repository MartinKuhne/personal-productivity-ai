//! Interactive user-question gate trait, channel-backed implementation,
//! pending request handle, and input validation/normalization helpers.
//!
//! Unit tests live in the sibling `question_tests.rs` sidecar.

use crate::strings::{
    ERR_ASK_QUESTIONS_CHANNEL_CLOSED, ERR_ASK_QUESTIONS_TIMEOUT, ERR_ASK_QUESTIONS_UNAVAILABLE,
};
use crate::tools::dtos::{AskQuestionsInput, AskQuestionsResponse, QuestionAnswer, QuestionInput};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Default maximum time to wait for a user to answer an `ask_questions` prompt.
pub const DEFAULT_QUESTION_TIMEOUT: Duration = Duration::from_secs(300);

/// Maximum number of questions accepted in a single `ask_questions` call.
pub const MAX_QUESTIONS: usize = 10;

/// Polling interval used to observe `cancel_flag` and optional timeouts while
/// waiting on a [`ChannelQuestionGate`] responder.
pub const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Validated, normalized specification for a single user question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionSpec {
    /// Guaranteed unique identifier (explicit or auto-assigned `q1`, `q2`, ...).
    pub id: String,
    /// Trimmed non-empty question text shown to the user.
    pub question: String,
    /// Trimmed, deduplicated choice labels (empty for free-text-only).
    pub options: Vec<String>,
    /// When `true`, user may select multiple options (checkboxes).
    pub allow_multiple: bool,
    /// When `true`, user may enter free text (forced `true` if `options` is empty).
    pub allow_free_text: bool,
    /// Optional trimmed placeholder for the free-text field.
    pub free_text_placeholder: Option<String>,
}

/// Validated, normalized request delivered to a [`UserQuestionGate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskQuestionsRequest {
    /// Optional trimmed dialog title.
    pub title: Option<String>,
    /// Optional trimmed background context paragraph.
    pub context: Option<String>,
    /// Non-empty ordered list of normalized questions (`1..=MAX_QUESTIONS`).
    pub questions: Vec<QuestionSpec>,
}

/// Outcome sent back through a [`PendingQuestions`] responder channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskQuestionsOutcome {
    /// User submitted answers for the requested questions.
    Answered(Vec<QuestionAnswer>),
    /// User cancelled or dismissed the prompt.
    Cancelled,
}

/// Cloneable handle representing one pending `ask_questions` prompt.
///
/// Delivery is at-most-once across all clones via an internal `Option::take()`.
/// Dropping the last clone without calling [`PendingQuestions::respond`] or
/// [`PendingQuestions::cancel`] drops the sender and causes the waiting gate to
/// fail with [`ERR_ASK_QUESTIONS_CHANNEL_CLOSED`].
#[derive(Clone)]
pub struct PendingQuestions {
    /// Unique identifier for this prompt instance.
    pub request_id: Uuid,
    /// Normalized questions to display to the user.
    pub request: AskQuestionsRequest,
    responder: Arc<Mutex<Option<mpsc::SyncSender<AskQuestionsOutcome>>>>,
}

impl std::fmt::Debug for PendingQuestions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingQuestions")
            .field("request_id", &self.request_id)
            .field("request", &self.request)
            .finish_non_exhaustive()
    }
}

impl PartialEq for PendingQuestions {
    fn eq(&self, other: &Self) -> bool {
        self.request_id == other.request_id && self.request == other.request
    }
}

impl Eq for PendingQuestions {}

impl PendingQuestions {
    /// Wrap a validated `request` and its one-shot `responder` sender.
    pub fn new(
        request: AskQuestionsRequest,
        responder: mpsc::SyncSender<AskQuestionsOutcome>,
    ) -> Self {
        Self {
            request_id: Uuid::new_v4(),
            request,
            responder: Arc::new(Mutex::new(Some(responder))),
        }
    }

    /// Deliver user `answers` to the waiting tool call.
    ///
    /// Returns `true` if this call successfully delivered the response, or
    /// `false` if the prompt was already resolved or the receiver disconnected.
    pub fn respond(&self, answers: Vec<QuestionAnswer>) -> bool {
        self.send_once(AskQuestionsOutcome::Answered(answers))
    }

    /// Cancel the pending prompt and unblock the waiting tool call.
    ///
    /// Returns `true` if this call successfully delivered the cancellation, or
    /// `false` if the prompt was already resolved or the receiver disconnected.
    pub fn cancel(&self) -> bool {
        self.send_once(AskQuestionsOutcome::Cancelled)
    }

    fn send_once(&self, outcome: AskQuestionsOutcome) -> bool {
        let sender = self
            .responder
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        sender.is_some_and(|tx| tx.try_send(outcome).is_ok())
    }
}

/// Boundary trait decoupling the `ask_questions` tool from any UI host.
pub trait UserQuestionGate: Send + Sync {
    /// Present `request` to the user and wait for answers, cancellation, or timeout.
    ///
    /// Implementations SHOULD poll `cancel_flag` so aborting a turn unblocks
    /// the call promptly.
    fn ask(
        &self,
        request: AskQuestionsRequest,
        cancel_flag: &AtomicBool,
    ) -> Result<AskQuestionsResponse, String>;
}

/// Default gate used when no interactive UI host is connected.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnavailableQuestionGate;

impl UserQuestionGate for UnavailableQuestionGate {
    fn ask(
        &self,
        _request: AskQuestionsRequest,
        _cancel_flag: &AtomicBool,
    ) -> Result<AskQuestionsResponse, String> {
        Err(ERR_ASK_QUESTIONS_UNAVAILABLE.to_string())
    }
}

/// Channel-backed [`UserQuestionGate`] suitable for UIs, CLIs, or tests.
#[derive(Clone, Debug)]
pub struct ChannelQuestionGate {
    tx: mpsc::Sender<PendingQuestions>,
    timeout: Option<Duration>,
}

impl ChannelQuestionGate {
    /// Construct a gate and return the receiving end for the host consumer.
    pub fn new(timeout: Option<Duration>) -> (Self, mpsc::Receiver<PendingQuestions>) {
        let (tx, rx) = mpsc::channel();
        (Self { tx, timeout }, rx)
    }

    /// Construct a gate around an existing sender.
    pub fn with_sender(tx: mpsc::Sender<PendingQuestions>, timeout: Option<Duration>) -> Self {
        Self { tx, timeout }
    }
}

impl UserQuestionGate for ChannelQuestionGate {
    fn ask(
        &self,
        request: AskQuestionsRequest,
        cancel_flag: &AtomicBool,
    ) -> Result<AskQuestionsResponse, String> {
        if cancel_flag.load(Ordering::SeqCst) {
            return Ok(cancelled_response());
        }

        let (resp_tx, resp_rx) = mpsc::sync_channel(1);
        let pending = PendingQuestions::new(request, resp_tx);
        if self.tx.send(pending).is_err() {
            return Err(ERR_ASK_QUESTIONS_CHANNEL_CLOSED.to_string());
        }

        let deadline = self.timeout.map(|duration| Instant::now() + duration);
        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                return Ok(cancelled_response());
            }

            let wait = match deadline {
                Some(dl) => {
                    let remaining = dl.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(ERR_ASK_QUESTIONS_TIMEOUT.to_string());
                    }
                    remaining.min(CANCEL_POLL_INTERVAL)
                }
                None => CANCEL_POLL_INTERVAL,
            };

            match resp_rx.recv_timeout(wait) {
                Ok(AskQuestionsOutcome::Answered(answers)) => {
                    return Ok(AskQuestionsResponse {
                        cancelled: false,
                        answers,
                    });
                }
                Ok(AskQuestionsOutcome::Cancelled) => {
                    return Ok(cancelled_response());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(ERR_ASK_QUESTIONS_CHANNEL_CLOSED.to_string());
                }
            }
        }
    }
}

/// Extension wrapper injecting a [`UserQuestionGate`] into [`crate::tools::context::ToolContext`].
pub struct UserQuestionGateExt(pub Arc<dyn UserQuestionGate>);

impl Clone for UserQuestionGateExt {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl std::fmt::Debug for UserQuestionGateExt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("UserQuestionGateExt")
            .field(&"<dyn UserQuestionGate>")
            .finish()
    }
}

/// Validate and normalize raw [`AskQuestionsInput`] before sending it to a gate.
///
/// Enforces non-empty questions (at most [`MAX_QUESTIONS`]), non-blank question
/// text, unique explicit IDs, non-blank deduplicated options per question,
/// collision-free auto-generated IDs (`q1`, `q2`, ...), forced
/// `allow_free_text = true` when a question has no options, and trimming of all
/// text fields (blank optional strings become `None`).
pub fn validate_and_normalize_input(
    input: AskQuestionsInput,
) -> Result<AskQuestionsRequest, String> {
    if input.questions.is_empty() {
        return Err("At least one question is required.".to_string());
    }
    if input.questions.len() > MAX_QUESTIONS {
        return Err(format!(
            "Too many questions: received {}, maximum is {MAX_QUESTIONS}.",
            input.questions.len()
        ));
    }

    let mut used_ids = collect_explicit_ids(&input.questions)?;
    let mut next_auto_index = 1usize;
    let mut questions = Vec::with_capacity(input.questions.len());

    for (idx, raw) in input.questions.into_iter().enumerate() {
        let id = match trim_optional(raw.id) {
            Some(explicit) => explicit,
            None => allocate_question_id(&mut used_ids, &mut next_auto_index),
        };
        let question = raw.question.trim().to_string();
        if question.is_empty() {
            return Err(format!("Question {} text cannot be empty.", idx + 1));
        }

        let options = normalize_options(raw.options, idx + 1)?;
        let allow_free_text = if options.is_empty() {
            true
        } else {
            raw.allow_free_text
        };

        questions.push(QuestionSpec {
            id,
            question,
            options,
            allow_multiple: raw.allow_multiple,
            allow_free_text,
            free_text_placeholder: trim_optional(raw.free_text_placeholder),
        });
    }

    Ok(AskQuestionsRequest {
        title: trim_optional(input.title),
        context: trim_optional(input.context),
        questions,
    })
}

fn cancelled_response() -> AskQuestionsResponse {
    AskQuestionsResponse {
        cancelled: true,
        answers: Vec::new(),
    }
}

fn trim_optional(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn collect_explicit_ids(questions: &[QuestionInput]) -> Result<HashSet<String>, String> {
    let mut explicit_ids = HashSet::new();
    for raw in questions {
        if let Some(id) = raw.id.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && !explicit_ids.insert(id.to_string())
        {
            return Err(format!("Duplicate question id: '{id}'."));
        }
    }
    Ok(explicit_ids)
}

fn allocate_question_id(used_ids: &mut HashSet<String>, next_index: &mut usize) -> String {
    loop {
        let candidate = format!("q{}", *next_index);
        *next_index += 1;
        if used_ids.insert(candidate.clone()) {
            return candidate;
        }
    }
}

fn normalize_options(options: Vec<String>, question_number: usize) -> Result<Vec<String>, String> {
    let mut seen = HashSet::with_capacity(options.len());
    let mut normalized = Vec::with_capacity(options.len());
    for raw in options {
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            return Err(format!(
                "Question {question_number} contains an empty option."
            ));
        }
        if !seen.insert(trimmed.clone()) {
            return Err(format!(
                "Question {question_number} contains duplicate option: '{trimmed}'."
            ));
        }
        normalized.push(trimmed);
    }
    Ok(normalized)
}

#[cfg(test)]
#[path = "question_tests.rs"]
mod tests;
