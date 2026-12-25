//! Interactive `ask_questions` modal dialog and iced question gate.
//!
//! Renders one or more agent-authored questions inside a blocking modal card
//! using `hoarfrost` design tokens, `RadioGroup`, `Checkbox`, and `TextInput`.
//! Also provides [`IcedQuestionGate`], which bridges the blocking
//! [`UserQuestionGate`] trait on the agent thread onto the iced subscription
//! channel without blocking the UI thread ([FMD-060], [FMD-065]).
//!
//! Unit tests live in the sibling `ask_questions_dialog_tests.rs` sidecar.

#[cfg(test)]
#[path = "ask_questions_dialog_tests.rs"]
mod tests;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fastmd_agent::strings::{ERR_ASK_QUESTIONS_CHANNEL_CLOSED, ERR_ASK_QUESTIONS_TIMEOUT};
use fastmd_agent::tools::dtos::{AskQuestionsResponse, QuestionAnswer};
use fastmd_agent::tools::question::{
    AskQuestionsOutcome, AskQuestionsRequest, CANCEL_POLL_INTERVAL, PendingQuestions, QuestionSpec,
    UserQuestionGate,
};
use futures::channel::mpsc::UnboundedSender;
use hoarfrost::binding::Controlled;
use hoarfrost::composite::form_field;
use hoarfrost::surface::modal::{
    AxisPolicy, Cap, Desired, ModalFrame, ModalSizing, TOOLS_HEIGHT_MIN,
};
use hoarfrost::token::{shape, space, typography};
use hoarfrost::widget::button::ButtonVariant;
use hoarfrost::widget::button_widget::Button;
use hoarfrost::widget::text_input::{InputKind, TextInput};
use hoarfrost::widget::toggle_model::{CheckState, RadioGroupModel, RadioOption, RadioOrientation};
use hoarfrost::widget::toggle_widget::{Checkbox, RadioGroup};
use iced::widget::{Column, Row, Space, container, scrollable, text};
use iced::{Alignment, Background, Element, Length, Size};

use crate::ui::ask_questions::{AskQuestionsDraft, QuestionAnswerDraft};
use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::message::{AskQuestionsMessage, Message};
use crate::ui_iced::overlay::{modal_card, modal_centered, modal_divider};

/// Maximum fraction of the viewport height the Ask Questions card may occupy
/// before its question list scrolls.
const ASK_QUESTIONS_HEIGHT_RATIO: f32 = 0.9;

/// Sizing policy for the Ask Questions card (`720px` target width from
/// [`ModalSizing::tools_and_integrations`], height up to `90%` of the viewport
/// height clamped by the framework gutter so typical 3-question prompts fit
/// without scrolling).
pub const ASK_QUESTIONS_SIZING: ModalSizing = ModalSizing::new(
    ModalSizing::tools_and_integrations().width,
    AxisPolicy {
        desired: Desired::Viewport(ASK_QUESTIONS_HEIGHT_RATIO),
        min: TOOLS_HEIGHT_MIN,
        max: Cap::Viewport(ASK_QUESTIONS_HEIGHT_RATIO),
    },
);

/// Vertical padding inside each question section card.
pub const ASK_QUESTIONS_ITEM_PADDING: f32 = space::SM;

/// Stable id of the Ask Questions modal card container.
pub const ASK_QUESTIONS_CARD_ID: &str = "ask_questions.card";

/// Stable id of the scrollable question list container.
pub const ASK_QUESTIONS_SCROLLABLE_ID: &str = "ask_questions.scroll";

/// Stable focus id of the header `×` dismiss button.
pub const ASK_QUESTIONS_CLOSE_ID: &str = "ask_questions.close";

/// Stable focus id of the footer `Submit` button.
pub const ASK_QUESTIONS_SUBMIT_ID: &str = "ask_questions.submit";

/// Stable focus id of the footer `Cancel` button.
pub const ASK_QUESTIONS_CANCEL_ID: &str = "ask_questions.cancel";

/// Stable focus id for the single-choice radio group of question `index`.
#[must_use]
pub fn question_radio_id(index: usize) -> String {
    format!("ask_questions.q.{index}.radio")
}

/// Stable focus id for multi-choice option `option` of question `question`.
#[must_use]
pub fn question_checkbox_id(question: usize, option: usize) -> String {
    format!("ask_questions.q.{question}.opt.{option}")
}

/// Stable focus id for the free-text input of question `index`.
#[must_use]
pub fn question_text_id(index: usize) -> String {
    format!("ask_questions.q.{index}.text")
}

/// Resolves the Ask Questions card's outer size for `viewport`.
#[must_use]
pub fn ask_questions_card_size(viewport: Size) -> Size {
    Size::new(
        ASK_QUESTIONS_SIZING.width.resolve(viewport.width, 0.0),
        ASK_QUESTIONS_SIZING
            .height
            .resolve(viewport.height, viewport.height),
    )
}

/// Resolves the modal frame chrome from the shared pro palette.
#[must_use]
pub fn modal_frame() -> ModalFrame {
    ModalFrame::resolve(&Palette::pro())
}

// ---------------------------------------------------------------------------
// Iced UserQuestionGate bridge
// ---------------------------------------------------------------------------

/// Non-blocking [`UserQuestionGate`] implementation backed by an unbounded
/// `futures::channel::mpsc` sender feeding the iced subscription bridge.
#[derive(Clone, Debug)]
pub struct IcedQuestionGate {
    tx: UnboundedSender<PendingQuestions>,
    timeout: Option<Duration>,
}

impl IcedQuestionGate {
    /// Creates a gate sending pending requests through `tx` with an optional
    /// response `timeout`.
    #[must_use]
    pub fn new(tx: UnboundedSender<PendingQuestions>, timeout: Option<Duration>) -> Self {
        Self { tx, timeout }
    }
}

impl UserQuestionGate for IcedQuestionGate {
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
        if self.tx.unbounded_send(pending).is_err() {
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

fn cancelled_response() -> AskQuestionsResponse {
    AskQuestionsResponse {
        cancelled: true,
        answers: Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Reducer-held state & actions
// ---------------------------------------------------------------------------

/// Side-effect instruction emitted by [`AskQuestionsDialogState::apply`].
#[derive(Clone, Debug, PartialEq)]
pub enum AskQuestionsAction {
    /// Draft updated in place or message absorbed with no channel delivery.
    Updated,
    /// Active prompt submitted; reducer must call `pending.respond(answers)`.
    Submit(PendingQuestions, Vec<QuestionAnswer>),
    /// Active prompt cancelled; reducer must call `pending.cancel()`.
    Cancel(PendingQuestions),
}

/// Reducer-held state for the Ask Questions modal, queuing back-to-back
/// requests so none are overwritten or orphaned.
#[derive(Clone, Debug, Default)]
pub struct AskQuestionsDialogState {
    active: Option<(PendingQuestions, AskQuestionsDraft)>,
    queue: VecDeque<PendingQuestions>,
}

impl AskQuestionsDialogState {
    /// Creates a closed dialog state with an empty queue.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether an active question prompt is currently displayed.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.active.is_some()
    }

    /// Number of additional requests waiting behind the active prompt.
    #[must_use]
    pub fn queued_count(&self) -> usize {
        self.queue.len()
    }

    /// The currently active working draft, if open.
    #[must_use]
    pub fn draft(&self) -> Option<&AskQuestionsDraft> {
        self.active.as_ref().map(|(_, draft)| draft)
    }

    /// The currently active pending request handle, if open.
    #[must_use]
    pub fn active_pending(&self) -> Option<&PendingQuestions> {
        self.active.as_ref().map(|(pending, _)| pending)
    }

    /// Opens `pending` immediately when idle, or appends it to the FIFO queue.
    pub fn open(&mut self, pending: PendingQuestions) {
        if self.active.is_none() {
            let draft = AskQuestionsDraft::from_request(pending.request.clone());
            self.active = Some((pending, draft));
        } else {
            self.queue.push_back(pending);
        }
    }

    /// Cancels the active prompt and every queued prompt, clearing all state.
    ///
    /// Returns `true` if at least one prompt was active or queued.
    pub fn cancel_if_open(&mut self) -> bool {
        let mut cancelled_any = false;
        if let Some((pending, _)) = self.active.take() {
            let _ = pending.cancel();
            cancelled_any = true;
        }
        while let Some(pending) = self.queue.pop_front() {
            let _ = pending.cancel();
            cancelled_any = true;
        }
        cancelled_any
    }

    /// Applies one [`AskQuestionsMessage`] to the active prompt and advances
    /// the queue when submitting or cancelling.
    pub fn apply(&mut self, message: AskQuestionsMessage) -> AskQuestionsAction {
        match message {
            AskQuestionsMessage::Absorbed => AskQuestionsAction::Updated,
            AskQuestionsMessage::SelectSingle { question, option } => {
                if let Some((_, draft)) = self.active.as_mut() {
                    draft.select_single(question, option);
                }
                AskQuestionsAction::Updated
            }
            AskQuestionsMessage::ToggleMulti { question, option } => {
                if let Some((_, draft)) = self.active.as_mut() {
                    draft.toggle_multi(question, option);
                }
                AskQuestionsAction::Updated
            }
            AskQuestionsMessage::FreeTextChanged { question, value } => {
                if let Some((_, draft)) = self.active.as_mut() {
                    draft.set_free_text(question, value);
                }
                AskQuestionsAction::Updated
            }
            AskQuestionsMessage::Submit => {
                let Some((_, draft)) = self.active.as_ref() else {
                    return AskQuestionsAction::Updated;
                };
                if !draft.can_submit() {
                    return AskQuestionsAction::Updated;
                }
                let (pending, draft) = self.active.take().expect("checked above");
                let answers = draft.to_answers();
                self.advance_queue();
                AskQuestionsAction::Submit(pending, answers)
            }
            AskQuestionsMessage::Cancel => {
                let Some((pending, _)) = self.active.take() else {
                    return AskQuestionsAction::Updated;
                };
                self.advance_queue();
                AskQuestionsAction::Cancel(pending)
            }
        }
    }

    fn advance_queue(&mut self) {
        if let Some(next) = self.queue.pop_front() {
            let draft = AskQuestionsDraft::from_request(next.request.clone());
            self.active = Some((next, draft));
        }
    }
}

// ---------------------------------------------------------------------------
// View model
// ---------------------------------------------------------------------------

/// Immutable snapshot driving [`ask_questions_modal`].
#[derive(Debug)]
pub struct AskQuestionsViewModel {
    /// Dialog header title (explicit request title or default literal).
    pub title: String,
    /// Optional context paragraph shown beneath the header.
    pub context: Option<String>,
    /// Working draft of questions and answers.
    pub draft: AskQuestionsDraft,
    /// Per-question radio models (only `Some` for single-choice questions with
    /// preset options). Stored on the view model so `RadioGroup` can borrow
    /// them for the lifetime of the view.
    pub radio_models: Vec<Option<RadioGroupModel<usize>>>,
    /// Count of questions with at least one selection or non-empty free text.
    pub answered_count: usize,
    /// Total number of questions in the active request.
    pub total_count: usize,
    /// Additional requests queued behind the active one.
    pub queued_count: usize,
    /// Whether the `Submit` button should be enabled.
    pub can_submit: bool,
}

impl AskQuestionsViewModel {
    /// Empty snapshot used while the dialog is closed.
    #[must_use]
    pub fn empty() -> Self {
        let draft = AskQuestionsDraft::from_request(AskQuestionsRequest {
            title: None,
            context: None,
            questions: Vec::new(),
        });
        Self {
            title: strings::ASK_QUESTIONS_DIALOG_TITLE.to_string(),
            context: None,
            draft,
            radio_models: Vec::new(),
            answered_count: 0,
            total_count: 0,
            queued_count: 0,
            can_submit: false,
        }
    }

    /// Snapshots a live draft plus the current queue depth.
    #[must_use]
    pub fn from_draft(draft: AskQuestionsDraft, queued_count: usize) -> Self {
        let title = draft
            .request
            .title
            .clone()
            .unwrap_or_else(|| strings::ASK_QUESTIONS_DIALOG_TITLE.to_string());
        let context = draft.request.context.clone();
        let radio_models = draft
            .request
            .questions
            .iter()
            .zip(draft.answers.iter())
            .map(|(spec, answer)| build_radio_model(spec, answer))
            .collect();
        let answered_count = draft.answered_count();
        let total_count = draft.request.questions.len();
        let can_submit = draft.can_submit();
        Self {
            title,
            context,
            draft,
            radio_models,
            answered_count,
            total_count,
            queued_count,
            can_submit,
        }
    }

    /// Snapshots reducer-held `state` ([`Self::empty`] when closed).
    #[must_use]
    pub fn from_state(state: &AskQuestionsDialogState) -> Self {
        match state.draft() {
            Some(draft) => Self::from_draft(draft.clone(), state.queued_count()),
            None => Self::empty(),
        }
    }
}

fn build_radio_model(
    spec: &QuestionSpec,
    answer: &QuestionAnswerDraft,
) -> Option<RadioGroupModel<usize>> {
    if spec.options.is_empty() || spec.allow_multiple {
        return None;
    }
    let options = spec
        .options
        .iter()
        .enumerate()
        .map(|(idx, label)| RadioOption::new(idx, label.clone()))
        .collect();
    let model = RadioGroupModel::new(options).with_orientation(RadioOrientation::Vertical);
    Some(match answer.selected_single {
        Some(selected) => model.with_selected(selected),
        None => model,
    })
}

// ---------------------------------------------------------------------------
// Pure view functions
// ---------------------------------------------------------------------------

const fn msg(message: AskQuestionsMessage) -> Message {
    Message::AskQuestions(message)
}

fn rung(
    value: impl Into<String>,
    rung: typography::TypeRung,
    color: iced::Color,
) -> text::Text<'static> {
    text(value.into())
        .size(rung.size)
        .line_height(rung.iced_line_height())
        .color(color)
}

fn labelled_button(
    variant: ButtonVariant,
    label: &'static str,
    on_press: Message,
    focus_id: &'static str,
    tooltip: &'static str,
    enabled: bool,
) -> Button<'static, Message> {
    let content = rung(label, typography::BODY, Palette::fastmd_dark().text_strong);
    let button = Button::new(variant, content, on_press, focus_id)
        .palette(Palette::pro())
        .with_tooltip(tooltip);
    if enabled { button } else { button.disabled() }
}

fn question_panel_style(border: iced::Color) -> impl Fn(&iced::Theme) -> container::Style {
    let fill = Palette::fastmd_dark().surface_variant;
    move |_theme: &iced::Theme| container::Style {
        background: Some(Background::Color(fill)),
        border: iced::Border {
            color: border,
            width: shape::BORDER_HAIRLINE,
            radius: shape::RADIUS_WIDGET.into(),
        },
        ..container::Style::default()
    }
}

/// Renders the blocking Ask Questions modal centred over a scrim.
#[must_use]
pub fn ask_questions_modal<'a>(
    vm: &'a AskQuestionsViewModel,
    viewport: Size,
) -> Element<'a, Message> {
    modal_centered(
        ask_questions_card(vm, viewport),
        msg(AskQuestionsMessage::Absorbed),
        msg(AskQuestionsMessage::Cancel),
    )
}

/// Renders the framed Ask Questions card without its scrim backdrop.
#[must_use]
pub fn ask_questions_card<'a>(
    vm: &'a AskQuestionsViewModel,
    viewport: Size,
) -> Element<'a, Message> {
    let frame = modal_frame();
    let size = ask_questions_card_size(viewport);

    let mut question_items: Vec<Element<'a, Message>> = Vec::with_capacity(vm.total_count);
    for idx in 0..vm.total_count {
        let spec = &vm.draft.request.questions[idx];
        let answer = &vm.draft.answers[idx];
        let radio_model = vm.radio_models.get(idx).and_then(Option::as_ref);
        question_items.push(question_card(
            idx,
            vm.total_count,
            spec,
            answer,
            radio_model,
        ));
    }

    let scroll_body = scrollable(
        container(
            Column::with_children(question_items)
                .spacing(space::SM)
                .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding(iced::Padding {
            right: space::LG,
            ..iced::Padding::ZERO
        }),
    )
    .id(ASK_QUESTIONS_SCROLLABLE_ID)
    .width(Length::Fill)
    .height(Length::Fill);

    let body = Column::with_children(vec![
        title_band(vm),
        modal_divider(frame).into(),
        scroll_body.into(),
        modal_divider(frame).into(),
        footer(vm),
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .spacing(space::SM);

    modal_card(
        body,
        frame,
        ASK_QUESTIONS_CARD_ID,
        Length::Fixed(size.width),
        Length::Fixed(size.height),
    )
    .into()
}

fn title_band(vm: &AskQuestionsViewModel) -> Element<'_, Message> {
    let colors = Palette::fastmd_dark();
    let close = Button::icon_only(
        ButtonVariant::Ghost,
        rung(strings::ICON_CLOSE, typography::TITLE_SM, colors.text_muted),
        msg(AskQuestionsMessage::Cancel),
        ASK_QUESTIONS_CLOSE_ID,
        strings::ASK_QUESTIONS_CLOSE_TOOLTIP,
    )
    .palette(Palette::pro());

    let subtitle = vm
        .context
        .as_deref()
        .unwrap_or(strings::ASK_QUESTIONS_SUBTITLE);

    let header_row = Row::with_children(vec![
        rung(vm.title.clone(), typography::TITLE_SM, colors.text_strong).into(),
        Space::new().width(Length::Fill).into(),
        close.into(),
    ])
    .align_y(Alignment::Center);

    Column::with_children(vec![
        header_row.into(),
        rung(subtitle, typography::CAPTION, colors.text_muted).into(),
    ])
    .spacing(space::XXS)
    .width(Length::Fill)
    .into()
}

fn question_card<'a>(
    q_idx: usize,
    total: usize,
    spec: &'a QuestionSpec,
    answer: &'a QuestionAnswerDraft,
    radio_model: Option<&'a RadioGroupModel<usize>>,
) -> Element<'a, Message> {
    let pro_palette = Palette::pro();
    let colors = Palette::fastmd_dark();
    let prompt = strings::format_ask_questions_prompt(q_idx, total, &spec.question);

    let hint = if spec.options.is_empty() {
        None
    } else if spec.allow_multiple {
        Some(strings::ASK_QUESTIONS_MULTI_HINT)
    } else {
        Some(strings::ASK_QUESTIONS_SINGLE_HINT)
    };

    let mut children: Vec<Element<'a, Message>> = Vec::new();
    let mut header_row = Row::with_children(vec![
        container(rung(prompt, typography::BODY, colors.text_strong))
            .width(Length::Fill)
            .into(),
    ])
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if let Some(hint_text) = hint {
        header_row = header_row.push(rung(hint_text, typography::CAPTION, colors.text_muted));
    }
    children.push(header_row.into());

    if !spec.options.is_empty() {
        if spec.allow_multiple {
            let checkboxes = spec
                .options
                .iter()
                .enumerate()
                .map(|(opt_idx, label)| {
                    let state = if answer.selected_multi.contains(&opt_idx) {
                        CheckState::Checked
                    } else {
                        CheckState::Unchecked
                    };
                    Checkbox::standalone(
                        label.as_str(),
                        state,
                        question_checkbox_id(q_idx, opt_idx),
                        move |_| {
                            Some(msg(AskQuestionsMessage::ToggleMulti {
                                question: q_idx,
                                option: opt_idx,
                            }))
                        },
                    )
                    .with_palette(pro_palette)
                    .into()
                })
                .collect::<Vec<Element<'a, Message>>>();
            children.push(Column::with_children(checkboxes).spacing(space::XS).into());
        } else if let Some(model) = radio_model {
            // Do not wrap RadioGroup in form_field::stacked (32px fixed slot clips vertical groups).
            let radio = RadioGroup::controlled(
                Controlled::new(model),
                question_radio_id(q_idx),
                move |commit| {
                    Some(msg(AskQuestionsMessage::SelectSingle {
                        question: q_idx,
                        option: commit.into_value(),
                    }))
                },
            )
            .with_palette(pro_palette);
            children.push(radio.into());
        }
    }

    if spec.allow_free_text || spec.options.is_empty() {
        let has_options = !spec.options.is_empty();
        let label = if has_options {
            strings::ASK_QUESTIONS_FREE_TEXT_OTHER_LABEL
        } else {
            strings::ASK_QUESTIONS_FREE_TEXT_LABEL
        };
        let placeholder = spec
            .free_text_placeholder
            .as_deref()
            .unwrap_or(if has_options {
                strings::ASK_QUESTIONS_FREE_TEXT_OTHER_PLACEHOLDER
            } else {
                strings::ASK_QUESTIONS_FREE_TEXT_PLACEHOLDER
            });
        let field_header = form_field::resolve_header(
            label,
            false,
            has_options.then_some(strings::ASK_QUESTIONS_OPTIONAL_HINT),
            &pro_palette,
        );
        let mut label_row = Row::with_children(vec![
            rung(
                field_header.label,
                typography::UI_COMPACT,
                field_header.label_colour,
            )
            .into(),
        ])
        .spacing(space::XS)
        .align_y(Alignment::Center);
        if let Some(hint_text) = field_header.hint {
            label_row = label_row.push(Space::new().width(Length::Fill));
            label_row = label_row.push(rung(hint_text, typography::CAPTION, colors.text_muted));
        }

        let input = TextInput::new(
            InputKind::TextEntry,
            placeholder,
            answer.free_text.as_str(),
            move |value| {
                msg(AskQuestionsMessage::FreeTextChanged {
                    question: q_idx,
                    value,
                })
            },
            question_text_id(q_idx),
        )
        .width(Length::Fill)
        .palette(pro_palette);

        let text_block = Column::with_children(vec![label_row.into(), input.into()])
            .spacing(space::XXS)
            .width(Length::Fill);
        children.push(text_block.into());
    }

    let border = if answer.is_answered(spec) {
        colors.accent
    } else {
        pro_palette.border_subtle
    };

    container(
        Column::with_children(children)
            .spacing(space::XS)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(iced::Padding::from([ASK_QUESTIONS_ITEM_PADDING, space::MD]))
    .style(question_panel_style(border))
    .into()
}

fn footer(vm: &AskQuestionsViewModel) -> Element<'_, Message> {
    let colors = Palette::fastmd_dark();
    let progress = strings::format_ask_questions_progress(vm.answered_count, vm.total_count);
    let mut status = Row::with_children(vec![
        rung(progress, typography::CAPTION, colors.text_muted).into(),
    ])
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if vm.queued_count > 0 {
        status = status.push(rung(
            strings::format_ask_questions_queued(vm.queued_count),
            typography::CAPTION,
            colors.warning,
        ));
    }

    let cancel = labelled_button(
        ButtonVariant::Secondary,
        strings::CANCEL_BUTTON,
        msg(AskQuestionsMessage::Cancel),
        ASK_QUESTIONS_CANCEL_ID,
        strings::ASK_QUESTIONS_CANCEL_TOOLTIP,
        true,
    );
    let submit = labelled_button(
        ButtonVariant::Primary,
        strings::ASK_QUESTIONS_SUBMIT_BUTTON,
        msg(AskQuestionsMessage::Submit),
        ASK_QUESTIONS_SUBMIT_ID,
        strings::ASK_QUESTIONS_SUBMIT_TOOLTIP,
        vm.can_submit,
    );

    Row::with_children(vec![
        status.into(),
        Space::new().width(Length::Fill).into(),
        cancel.into(),
        submit.into(),
    ])
    .spacing(space::SM)
    .align_y(Alignment::Center)
    .into()
}
