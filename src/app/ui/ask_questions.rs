//! Framework-free draft state for the interactive `ask_questions` dialog.
//!
//! Tracks single-choice, multi-choice, and free-text answers per question and
//! converts the draft into [`QuestionAnswer`] records while preserving both
//! selected options and trimmed non-empty free text.
//!
//! Unit tests live in the sibling `ask_questions_tests.rs` sidecar.

use std::collections::BTreeSet;

use fastmd_agent::tools::dtos::QuestionAnswer;
use fastmd_agent::tools::question::{AskQuestionsRequest, QuestionSpec};

/// Draft answer for a single question inside an [`AskQuestionsDraft`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestionAnswerDraft {
    /// Selected option index for a single-choice question.
    pub selected_single: Option<usize>,
    /// Selected option indices for a multi-choice question, kept sorted.
    pub selected_multi: BTreeSet<usize>,
    /// Raw free-text value entered by the user.
    pub free_text: String,
}

impl QuestionAnswerDraft {
    /// Whether this draft contains a selection or non-whitespace free text for
    /// `spec`.
    #[must_use]
    pub fn is_answered(&self, spec: &QuestionSpec) -> bool {
        let has_selection = if spec.options.is_empty() {
            false
        } else if spec.allow_multiple {
            self.selected_multi
                .iter()
                .any(|&idx| idx < spec.options.len())
        } else {
            self.selected_single
                .is_some_and(|idx| idx < spec.options.len())
        };
        let has_text = spec.allow_free_text && !self.free_text.trim().is_empty();
        has_selection || has_text
    }

    /// Converts this draft into a normalized [`QuestionAnswer`] for `spec`.
    ///
    /// Preserves both mapped `selected_options` (in ascending option order) and
    /// trimmed non-empty `free_text` when allowed.
    #[must_use]
    pub fn to_answer(&self, spec: &QuestionSpec) -> QuestionAnswer {
        let selected_options = if spec.options.is_empty() {
            Vec::new()
        } else if spec.allow_multiple {
            self.selected_multi
                .iter()
                .filter_map(|&idx| spec.options.get(idx).cloned())
                .collect()
        } else {
            self.selected_single
                .and_then(|idx| spec.options.get(idx).cloned())
                .into_iter()
                .collect()
        };

        let free_text = if spec.allow_free_text {
            let trimmed = self.free_text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        } else {
            None
        };

        QuestionAnswer {
            id: spec.id.clone(),
            question: spec.question.clone(),
            selected_options,
            free_text,
        }
    }
}

/// Complete working draft for one [`AskQuestionsRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskQuestionsDraft {
    /// Normalized request being answered.
    pub request: AskQuestionsRequest,
    /// Per-question drafts, index-aligned with `request.questions`.
    pub answers: Vec<QuestionAnswerDraft>,
}

impl AskQuestionsDraft {
    /// Creates an empty, unselected draft matching `request`.
    #[must_use]
    pub fn from_request(request: AskQuestionsRequest) -> Self {
        let count = request.questions.len();
        Self {
            request,
            answers: vec![QuestionAnswerDraft::default(); count],
        }
    }

    /// Selects option `opt_idx` for a single-choice question at `q_idx`.
    ///
    /// Out-of-bounds indices or multi-choice / optionless questions are
    /// ignored cleanly.
    pub fn select_single(&mut self, q_idx: usize, opt_idx: usize) {
        let Some(spec) = self.request.questions.get(q_idx) else {
            return;
        };
        if spec.allow_multiple || opt_idx >= spec.options.len() {
            return;
        }
        if let Some(answer) = self.answers.get_mut(q_idx) {
            answer.selected_single = Some(opt_idx);
        }
    }

    /// Toggles option `opt_idx` for a multi-choice question at `q_idx`.
    ///
    /// Out-of-bounds indices or single-choice / optionless questions are
    /// ignored cleanly.
    pub fn toggle_multi(&mut self, q_idx: usize, opt_idx: usize) {
        let Some(spec) = self.request.questions.get(q_idx) else {
            return;
        };
        if !spec.allow_multiple || opt_idx >= spec.options.len() {
            return;
        }
        if let Some(answer) = self.answers.get_mut(q_idx)
            && !answer.selected_multi.remove(&opt_idx)
        {
            answer.selected_multi.insert(opt_idx);
        }
    }

    /// Updates the raw free-text response for question `q_idx`.
    ///
    /// Out-of-bounds indices or questions with `allow_free_text == false` are
    /// ignored cleanly.
    pub fn set_free_text(&mut self, q_idx: usize, text: String) {
        let Some(spec) = self.request.questions.get(q_idx) else {
            return;
        };
        if !spec.allow_free_text {
            return;
        }
        if let Some(answer) = self.answers.get_mut(q_idx) {
            answer.free_text = text;
        }
    }

    /// Number of questions that currently have a selection or non-empty trimmed
    /// free text.
    #[must_use]
    pub fn answered_count(&self) -> usize {
        self.request
            .questions
            .iter()
            .zip(self.answers.iter())
            .filter(|(spec, answer)| answer.is_answered(spec))
            .count()
    }

    /// Whether the draft can be submitted (at least one question answered).
    #[must_use]
    pub fn can_submit(&self) -> bool {
        self.answered_count() > 0
    }

    /// Converts all questions into ordered [`QuestionAnswer`] values.
    #[must_use]
    pub fn to_answers(&self) -> Vec<QuestionAnswer> {
        self.request
            .questions
            .iter()
            .zip(self.answers.iter())
            .map(|(spec, answer)| answer.to_answer(spec))
            .collect()
    }
}

#[cfg(test)]
#[path = "ask_questions_tests.rs"]
mod tests;
