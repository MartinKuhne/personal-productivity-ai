//! The iced agent prompt row — context band, prompt box, send / queue / cancel controls.
//!
//! This is the agent-panel-composed prompt surface. It owns the pure,
//! framework-free command & context helpers ([`compute_prompt_prefix`],
//! [`compute_file_context`], [`format_models_list`], [`parse_command_intent`],
//! [`clear_command_input_command`], [`submit_commands`],
//! [`clear_agent_session_command`]): the Send and Queue buttons both emit
//! [`AgentMessage::Submit`], and the reducer runs [`submit_commands`] to decide
//! `RunAgent` (idle) vs `QueueAgentPrompt` (running), so the running-vs-idle
//! branch lives in one place instead of per widget. Cancel emits
//! [`UserCommand::CancelAgent`].
//!
//! # Send / queue gating
//!
//! The Send, Queue, and Stop buttons are **always allocated** and toggled by
//! [`send_enabled`] (non-empty prompt **and** idle), [`queue_enabled`]
//! (non-empty prompt **and** running), and [`cancel_enabled`] (running) via
//! `.disabled()`, so the row's shape never changes across the idle ⇄ running
//! or empty ⇄ filled transitions (AGENTS §6).
//!
//! Unit tests live in the sibling `prompt_input_tests.rs` sidecar.

use iced::widget::{Column, Row, text};
use iced::{Alignment, Color, Element, Font, Length};

use hoarfrost::token::space;
use hoarfrost::token::typography::{self, TypeRung};
use hoarfrost::widget::button::ButtonVariant;
use hoarfrost::widget::button_widget::Button;
use hoarfrost::widget::text_input::{InputKind, TextInput};
use hoarfrost::widget::text_input_controller::TextInputEmission;

use crate::bus::events::user_command::UserCommand;
use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::message::{AgentMessage, Message};
use crate::ui_iced::selectable_text::{
    BlockSeparator, SelectionStore, SelectionSurfaceId, TextBlockId, prompt_input_wrapper,
    selectable_text,
};

use super::panel_state::AgentPanelViewModel;

// ---------------------------------------------------------------------------
// Framework-free command & context helpers ([RUST-051])
// ---------------------------------------------------------------------------

/// Computes the prompt prefix based on the selected directory and available content libraries.
#[must_use]
pub fn compute_prompt_prefix(
    selected_dir: Option<&std::path::Path>,
    content_libraries: &[crate::config::ContentLibrary],
) -> String {
    if let Some(dir) = selected_dir {
        let rel_str = crate::config::library_display_label(content_libraries, dir)
            .unwrap_or_else(|| dir.to_string_lossy().to_string());
        if rel_str.is_empty() {
            ">".to_string()
        } else {
            format!("{} >", rel_str)
        }
    } else {
        ">".to_string()
    }
}

/// Computes the file name context display from the active file.
/// Returns `None` when there is no active file context.
#[must_use]
pub fn compute_file_context(
    active_file: Option<&std::path::Path>,
    prompt_prefix: &str,
) -> Option<(String, f32)> {
    let file_name = active_file?.file_name()?.to_string_lossy().to_string();
    if file_name.is_empty() {
        return None;
    }

    let dir_display = prompt_prefix.trim_end_matches(" >").trim_end_matches('>');
    let dir_len = dir_display.chars().count();
    let file_len = file_name.chars().count();

    let base_size = FILE_CONTEXT_BASE_SIZE;
    let min_size = FILE_CONTEXT_MIN_SIZE;

    let font_size = if file_len > dir_len && dir_len > 0 {
        let ratio = dir_len as f32 / file_len as f32;
        (base_size * ratio).max(min_size)
    } else {
        base_size
    };

    Some((file_name, font_size))
}

/// Renders the chat-model catalogue the `/models` command reports.
#[must_use]
pub fn format_models_list(
    models: &std::collections::HashMap<String, crate::config::LlmConfig>,
) -> String {
    let mut output = strings::MODELS_LIST_HEADER.to_string();
    let mut sorted_names: Vec<&String> = models.keys().collect();
    sorted_names.sort();

    for name in sorted_names {
        let model_cfg = &models[name];
        let use_cases = model_cfg.use_case.join(", ");
        // An unconfigured price is "unknown", never 0: a model with no declared
        // price must not read as a free one.
        let cost = match model_cfg.cost {
            Some(cost) => cost.to_string(),
            None => strings::COST_LABEL_UNKNOWN.to_string(),
        };
        output.push_str(&format!(
            "- {} [cost: {}, use_case: {}]\n",
            name, cost, use_cases
        ));
    }
    if models.is_empty() {
        output.push_str(strings::MODELS_LIST_NO_ADDITIONAL);
    }
    output
}

/// Parses the user prompt and returns the appropriate [`UserCommand`] to dispatch.
///
/// Purity: pure (no state mutation).
#[must_use]
pub fn parse_command_intent(prompt: &str) -> Option<UserCommand> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with("/models") {
        Some(UserCommand::ShowModels)
    } else if trimmed.starts_with("/model ") {
        Some(UserCommand::ShowDeprecatedModelMessage)
    } else {
        Some(UserCommand::RunAgent(trimmed.to_string()))
    }
}

/// Returns a command to clear the command input.
///
/// Purity: pure (returns command, no state mutation).
#[must_use]
pub fn clear_command_input_command() -> UserCommand {
    UserCommand::ClearCommandInput
}

/// Returns a command to clear the agent session state.
///
/// Purity: pure (returns command, no state mutation).
#[must_use]
pub fn clear_agent_session_command() -> UserCommand {
    UserCommand::ClearAgentSession
}

/// The commands a submit produces, in publish order.
///
/// * **Agent running** — the prompt is queued behind the current turn
///   ([`UserCommand::QueueAgentPrompt`]) and the input is cleared. A
///   blank/whitespace prompt queues nothing, so no stray clear is published
///   either.
/// * **Agent idle** — [`parse_command_intent`] decides the command
///   (`/models` → `ShowModels`, `/model …` → the deprecation notice,
///   anything else → `RunAgent`), followed by
///   [`clear_command_input_command`]. A blank prompt parses to `None`, so
///   nothing is published at all.
///
/// Purity: pure function of `(agent_running, raw)`.
#[must_use]
pub fn submit_commands(agent_running: bool, raw: &str) -> Vec<UserCommand> {
    let prompt = raw.trim_end();

    if agent_running {
        if prompt.is_empty() {
            return Vec::new();
        }
        return vec![
            UserCommand::QueueAgentPrompt(prompt.to_string()),
            clear_command_input_command(),
        ];
    }

    match parse_command_intent(prompt) {
        Some(command) => vec![command, clear_command_input_command()],
        None => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Token-bound typography & spacing constants
// ---------------------------------------------------------------------------

/// The rung every control label in the prompt row wears — `type.body`
/// (`UIF-TOK-004`).
///
/// Held as a rung because the row needs the size *and* the 20 px line box:
/// the field, the buttons and the queue badge all have to sit on the same
/// baseline, and a rung makes that one fact rather than five.
pub const CONTROL_RUNG: TypeRung = typography::BODY;

/// Logical point size of the prompt controls — `type.body` (`UIF-TOK-004`).
/// Value unchanged at `14`.
pub const CONTROL_TEXT_SIZE: f32 = CONTROL_RUNG.size;

/// Logical point size of the prompt prefix label — `type.caption`
/// (`UIF-TOK-004`).
pub const PROMPT_PREFIX_SIZE: f32 = typography::CAPTION.size;

/// Starting size of the file-context label — `type.caption` (`UIF-TOK-004`).
pub const FILE_CONTEXT_BASE_SIZE: f32 = typography::CAPTION.size;

/// Floor the file-context label may shrink to — `MIN_SIZE` (`UIF-TOK-004`).
pub const FILE_CONTEXT_MIN_SIZE: f32 = typography::MIN_SIZE;

/// Fallback size for the file-context label when [`compute_file_context`]
/// produces `None` — `MIN_SIZE` (`UIF-TOK-004`).
pub const FILE_CONTEXT_FALLBACK_SIZE: f32 = typography::MIN_SIZE;

/// Vertical spacing between the prompt prefix and the file-context label —
/// `space.2xs` (`UIF-TOK-001`), the dense inline micro-gap rung.
pub const CONTEXT_SPACING: f32 = space::XXS;

/// Spacing between the controls in the row — `space.sm` (`UIF-TOK-001`),
/// the standard sibling-control gap.
pub const ROW_SPACING: f32 = space::SM;

/// Padding inside the prompt block — `space.xs` (`UIF-TOK-001`), the compact
/// inner padding rung.
pub const ROW_PADDING: f32 = space::XS;

/// Stable block id for the prompt prefix label on [`SelectionSurfaceId::AgentContext`].
/// Distinct from the agent status line (`TextBlockId(0)`).
const PROMPT_PREFIX_BLOCK_ID: TextBlockId = TextBlockId(1);

/// Stable block id for the active file context label on [`SelectionSurfaceId::AgentContext`].
/// Distinct from the agent status line (`TextBlockId(0)`) and prompt prefix (`TextBlockId(1)`).
const FILE_CONTEXT_BLOCK_ID: TextBlockId = TextBlockId(2);

/// Stable id for the agent prompt field ([AGENTS §5]).
pub const PROMPT_INPUT_ID: &str = "agent_prompt_input";

/// Stable id for the Send button ([AGENTS §5]).
pub const SEND_BUTTON_ID: &str = "agent_send_button";

/// Stable id for the Queue button ([AGENTS §5]).
pub const QUEUE_BUTTON_ID: &str = "agent_queue_button";

/// Stable id for the Stop button ([AGENTS §5]).
pub const STOP_BUTTON_ID: &str = "agent_stop_button";

/// Colour of the always-allocated Stop button's label.
///
/// Drops to `text_muted` while idle and returns to `error` when a turn is
/// cancellable.
///
/// Purity: pure function of `running`.
#[must_use]
pub fn stop_button_color(running: bool) -> Color {
    let palette = Palette::fastmd_dark();
    if running {
        palette.error
    } else {
        palette.text_muted
    }
}

/// Framework button variant the Stop control wears.
///
/// `Danger` while a turn is actually cancellable; `Secondary` when idle,
/// so the row never paints a red CTA over nothing to stop.
///
/// Purity: pure function of `running`.
#[must_use]
pub fn stop_button_variant(running: bool) -> ButtonVariant {
    if running {
        ButtonVariant::Danger
    } else {
        ButtonVariant::Secondary
    }
}

/// A framework button that stays **allocated** whether or not it can fire.
///
/// [`Button::new`] takes an unconditional press, so the AGENTS §6
/// "always allocate, gate the action" rule is applied here by adding
/// `.disabled()` when the gate is closed rather than by dropping the widget.
#[must_use]
fn gated_button(
    variant: ButtonVariant,
    label: &'static str,
    message: Message,
    id: &'static str,
    enabled: bool,
) -> Button<'static, Message> {
    let button = Button::new(
        variant,
        text(label)
            .size(CONTROL_TEXT_SIZE)
            .line_height(CONTROL_RUNG.iced_line_height()),
        message,
        id,
    )
    .with_tooltip(label)
    .compact();
    if enabled { button } else { button.disabled() }
}

/// The Stop control as a framework [`Button`], before it is mounted into the
/// prompt row.
///
/// Carries [`strings::STOP_AGENT_TOOLTIP`] so that if the content measures
/// under §3.1's icon-only floor (`UIF-ATOM-001`), `Button::outer_size`'s
/// icon-only tooltip requirement is satisfied.
#[must_use]
pub fn stop_button_widget(view_model: &AgentPanelViewModel) -> Button<'static, Message> {
    let stop_label = text(strings::STOP_AGENT_BUTTON)
        .size(CONTROL_TEXT_SIZE)
        .line_height(CONTROL_RUNG.iced_line_height())
        .color(stop_button_color(view_model.running));

    let stop_button = Button::new(
        stop_button_variant(view_model.running),
        stop_label,
        Message::Command(UserCommand::CancelAgent),
        STOP_BUTTON_ID,
    )
    .palette(Palette::pro())
    .with_tooltip(strings::STOP_AGENT_TOOLTIP)
    .compact();

    if cancel_enabled(view_model.running) {
        stop_button
    } else {
        stop_button.disabled()
    }
}

/// Whether the Send button can fire: a non-blank prompt and the agent idle.
///
/// Purity: pure.
#[must_use]
pub fn send_enabled(prompt: &str, running: bool) -> bool {
    !prompt.trim().is_empty() && !running
}

/// Whether the Queue button can fire: a non-blank prompt and the agent
/// already running (the prompt parks behind the current turn).
///
/// Purity: pure.
#[must_use]
pub fn queue_enabled(prompt: &str, running: bool) -> bool {
    !prompt.trim().is_empty() && running
}

/// Whether the Cancel (Stop) button can fire: only while the agent runs.
///
/// Purity: pure.
#[must_use]
pub fn cancel_enabled(running: bool) -> bool {
    running
}

/// The queued-prompt count badge label, `None` when nothing is parked.
///
/// Purity: pure function of `queued`.
#[must_use]
pub fn queue_display(queued: &[String]) -> Option<String> {
    if queued.is_empty() {
        None
    } else {
        Some(strings::format_queued_prompts_label(queued.len()))
    }
}

/// The [`Message`] the Clear-session control produces: the
/// `ClearAgentSession` intent.
///
/// Purity: pure.
#[must_use]
pub fn clear_session_message() -> Message {
    Message::Command(clear_agent_session_command())
}

/// Maps the controlled prompt field's tiers onto its existing message channel.
///
/// Typing updates the host-owned command input, Enter submits the tier's value,
/// and Escape restores the pre-edit value through the same input-change
/// message. A focus-loss commit emits [`AgentMessage::InputFocusCommitted`] so
/// the reducer can ignore a stale pre-recall buffer without submitting it.
/// Focus edges emit [`AgentMessage::InputFocusChanged`] so the reducer can gate
/// the prompt-history ArrowUp/ArrowDown subscription on focus. Clear is
/// deliberately ignored: the prompt uses a non-clearable text-entry model and
/// has no clear affordance.
fn prompt_field_emit(emission: TextInputEmission) -> Option<Message> {
    match emission {
        TextInputEmission::Changed(live) => Some(Message::Agent(AgentMessage::InputChanged {
            text: live.value().to_string(),
        })),
        TextInputEmission::Committed(commit) => Some(Message::Agent(AgentMessage::Submit {
            text: commit.value().to_string(),
        })),
        TextInputEmission::FocusCommitted(commit) => {
            Some(Message::Agent(AgentMessage::InputFocusCommitted {
                text: commit.value().to_string(),
            }))
        }
        TextInputEmission::Cancelled(cancel) => Some(Message::Agent(AgentMessage::InputChanged {
            text: cancel.restored().to_string(),
        })),
        TextInputEmission::FocusChanged(focused) => {
            Some(Message::Agent(AgentMessage::InputFocusChanged { focused }))
        }
        TextInputEmission::Cleared(_) => None,
    }
}

/// Renders the agent prompt block with an empty transient [`SelectionStore`].
///
/// Delegates to [`agent_prompt_row_with_selection`].
#[must_use]
pub fn agent_prompt_row(view_model: &AgentPanelViewModel) -> Element<'_, Message> {
    agent_prompt_row_with_selection(view_model, SelectionStore::new())
}

/// Renders the agent prompt block from a snapshot with shared text selection
/// and prompt context-menu wiring, stacked vertically for a narrow right pane:
///
/// 1. Context band (`prompt_prefix` + `file_context`, always allocated and
///    selectable on [`SelectionSurfaceId::AgentContext`])
/// 2. Full-width controlled `TextInput` wrapped in [`prompt_input_wrapper`] for
///    single-line paste normalization and right-click context menu reporting
/// 3. Controls row (`[Send] [Queue] [Stop]`, always allocated)
/// 4. Queue badge (when prompts are queued)
///
/// Emitted messages:
/// * typing / restoring an edit with Escape → [`AgentMessage::InputChanged`]
/// * Enter / Send → [`AgentMessage::Submit`] (reducer runs
///   [`submit_commands`])
/// * Queue while running → [`AgentMessage::Submit`] (reducer queues)
/// * Stop while running → [`UserCommand::CancelAgent`]
/// * blur → [`AgentMessage::InputFocusCommitted`] with the settled value, never Submit
/// * focus edges → [`AgentMessage::InputFocusChanged`]
/// * right-click in prompt input → [`AgentMessage::PromptContextMenuOpened`]
/// * clear tier → no message
#[must_use]
pub fn agent_prompt_row_with_selection<'a>(
    view_model: &'a AgentPanelViewModel,
    selection: SelectionStore,
) -> Element<'a, Message> {
    let palette = Palette::fastmd_dark();
    let prompt = view_model.command_input.value.as_str();

    let prompt_prefix = selectable_text(&view_model.prompt_prefix)
        .font(Font::MONOSPACE)
        .size(PROMPT_PREFIX_SIZE)
        .line_height(typography::CAPTION.iced_line_height())
        .color(palette.text_strong)
        .block_id(PROMPT_PREFIX_BLOCK_ID)
        .separator(BlockSeparator::Line)
        .surface(SelectionSurfaceId::AgentContext)
        .store(selection.clone());

    let (file_name, file_size) = view_model
        .file_context
        .clone()
        .unwrap_or_else(|| (String::new(), FILE_CONTEXT_FALLBACK_SIZE));

    let file_label = selectable_text(file_name)
        .font(Font::MONOSPACE)
        .size(file_size)
        .line_height(typography::CAPTION.iced_line_height())
        .color(palette.text_muted)
        .block_id(FILE_CONTEXT_BLOCK_ID)
        .separator(BlockSeparator::Line)
        .surface(SelectionSurfaceId::AgentContext)
        .store(selection.clone());

    let context_band = Column::with_children(vec![prompt_prefix.into(), file_label.into()])
        .spacing(CONTEXT_SPACING);

    let command_field = prompt_input_wrapper(
        TextInput::controlled(
            InputKind::TextEntry,
            view_model.command_input.controlled(),
            PROMPT_INPUT_ID,
            prompt_field_emit,
        )
        .width(Length::Fill)
        .compact()
        .palette(Palette::pro()),
        prompt,
        selection,
    )
    .on_context_menu(|selection, cursor_pos| {
        Message::Agent(AgentMessage::PromptContextMenuOpened {
            selection,
            cursor_pos,
        })
    });

    let send_button = gated_button(
        ButtonVariant::Primary,
        strings::AGENT_SEND_BUTTON,
        Message::Agent(AgentMessage::Submit {
            text: prompt.to_string(),
        }),
        SEND_BUTTON_ID,
        send_enabled(prompt, view_model.running),
    );

    let queue_button = gated_button(
        ButtonVariant::Secondary,
        strings::AGENT_QUEUE_BUTTON,
        Message::Agent(AgentMessage::Submit {
            text: prompt.to_string(),
        }),
        QUEUE_BUTTON_ID,
        queue_enabled(prompt, view_model.running),
    );

    let cancel_button = stop_button_widget(view_model);

    let controls_row = Row::with_children(vec![
        send_button.into(),
        queue_button.into(),
        cancel_button.into(),
    ])
    .spacing(ROW_SPACING)
    .align_y(Alignment::Center);

    let queue_badge: Element<'_, Message> = match queue_display(&view_model.queued_prompts) {
        Some(label) => text(label)
            .size(CONTROL_TEXT_SIZE)
            .line_height(CONTROL_RUNG.iced_line_height())
            .color(palette.warning)
            .into(),
        None => Column::<Message>::new().into(),
    };

    Column::with_children(vec![
        context_band.into(),
        command_field.into(),
        controls_row.into(),
        queue_badge,
    ])
    .width(Length::Fill)
    .spacing(ROW_SPACING)
    .padding(ROW_PADDING)
    .into()
}

// ---------------------------------------------------------------------------
// Tests live in the sibling `prompt_input_tests.rs` sidecar.
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "prompt_input_tests.rs"]
mod tests;
