//! In-document find dialog — modeless iced overlay card for Ctrl+F search.
//!
//! Pure view over [`FindDialogViewModel`]: takes an immutable snapshot rebuilt
//! at the end of `update` and emits [`Message::Command`] intents
//! (`SetFindQuery`, `FindNext`, `FindPrevious`, `CloseFindDialog`). All pure
//! matching, counting, index wrapping and status formatting live in
//! [`crate::ui::find_dialog`].
//!
//! Unit tests live in the sibling `find_dialog_tests.rs` sidecar.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Row, Space, container, text, text_input};
use iced::{Alignment, Background, Border, Element, Length, Padding};

use hoarfrost::surface::input_dialog;
use hoarfrost::token::{shape, size, space, typography};
use hoarfrost::widget::button::ButtonVariant;
use hoarfrost::widget::button_widget::Button;

use crate::bus::events::user_command::UserCommand;
use crate::ui::app::FastMdApp;
use crate::ui::find_dialog::{
    FindMatchCache, count_document_matches, count_matches_in_events, format_match_status,
};
use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::message::Message;
use crate::ui_iced::panels::top::phosphor_font;

// ---------------------------------------------------------------------------
// Stable widget identities (§5 of src/app/AGENTS.md)
// ---------------------------------------------------------------------------

/// Stable iced widget id for the find-in-document search text input.
pub const FIND_DIALOG_INPUT_ID: &str = "find_dialog_input";

/// Stable iced widget id for the "Prev" navigation button.
pub const FIND_DIALOG_PREV_BUTTON_ID: &str = "find_dialog_prev";

/// Stable iced widget id for the "Next" navigation button.
pub const FIND_DIALOG_NEXT_BUTTON_ID: &str = "find_dialog_next";

/// Stable iced widget id for the close (`×`) icon button.
pub const FIND_DIALOG_CLOSE_BUTTON_ID: &str = "find_dialog_close";

// ---------------------------------------------------------------------------
// Token-bound layout measurements (UIF-TOK-001..004)
// ---------------------------------------------------------------------------

/// Width of the floating find card — re-exported from §4.5.1 `CARD_WIDTH` (320px).
pub use input_dialog::CARD_WIDTH as FIND_DIALOG_WIDTH;

/// Inner padding of the find card — `space.md` (`UIF-TOK-001`).
pub const FIND_DIALOG_PADDING: f32 = space::MD;

/// Vertical gap between rows inside the find card — `space.sm` (`UIF-TOK-001`).
pub const FIND_DIALOG_SPACING: f32 = space::SM;

/// Horizontal gap between controls in the search row — `space.xs` (`UIF-TOK-001`).
pub const FIND_DIALOG_ROW_SPACING: f32 = space::XS;

/// Border thickness of the find card — `shape.border.hairline` (`UIF-TOK-003`).
pub const FIND_DIALOG_BORDER_WIDTH: f32 = shape::BORDER_HAIRLINE;

/// Corner radius of the find card — `shape.radius.widget` (`UIF-TOK-003`).
pub const FIND_DIALOG_BORDER_RADIUS: f32 = shape::RADIUS_WIDGET;

/// Point size of the find card title and controls — `type.ui_compact` (`UIF-TOK-004`).
pub const FIND_DIALOG_TITLE_SIZE: f32 = typography::UI_COMPACT.size;

/// Point size of the match-counter status text — `type.caption` (`UIF-TOK-004`).
pub const FIND_DIALOG_STATUS_SIZE: f32 = typography::CAPTION.size;

/// Point size of the close icon glyph — `size.icon.sm` (`UIF-TOK-002`).
pub const FIND_DIALOG_CLOSE_GLYPH_SIZE: f32 = size::ICON_SM;

/// Right inset from the window edge — `space.xl` (`UIF-TOK-001`).
pub const FIND_DIALOG_MARGIN_RIGHT: f32 = space::XL;

/// Top inset below the top toolbar — `size.control.lg + space.lg`.
pub const FIND_DIALOG_MARGIN_TOP: f32 = size::CONTROL_LG + space::LG;

/// Immutable view-model snapshot for the in-document find overlay.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindDialogViewModel {
    /// Whether the floating find bar is currently visible.
    pub open: bool,
    /// Current search query text.
    pub query: String,
    /// Zero-based index of the active match in the document.
    pub match_index: usize,
    /// Total matching blocks found in the active document.
    pub total_matches: usize,
    /// Whether the viewer currently has markdown content loaded.
    pub has_document: bool,
    /// Whether the Shift modifier is currently held (switches Enter to `FindPrevious`).
    pub shift_held: bool,
}

impl FindDialogViewModel {
    /// Snapshots the find dialog state from `app` and the tracked `shift_held` modifier.
    ///
    /// Match counting is skipped while the dialog is closed so idle frames pay
    /// no markdown-parsing cost. Reuses pre-parsed [`Document`](crate::markdown::Document)
    /// events when synced on [`Tabs`](crate::ui::tabs::Tabs).
    #[must_use]
    pub fn from_app(app: &FastMdApp, shift_held: bool) -> Self {
        let dialogs = &app.orchestrator.dialogs;
        let tabs = &app.orchestrator.tabs;
        let markdown = &tabs.current_markdown;
        let open = dialogs.find_dialog_open;
        let has_document = !markdown.is_empty();
        let query = dialogs.find_query.clone();
        let total_matches = if open && has_document && !query.trim().is_empty() {
            if let Some(doc) = tabs.current_document() {
                count_matches_in_events(doc.events(), &query)
            } else {
                count_document_matches(markdown, &query)
            }
        } else {
            0
        };
        let match_index = if total_matches == 0 {
            0
        } else {
            dialogs.find_match_index.min(total_matches - 1)
        };

        Self {
            open,
            query,
            match_index,
            total_matches,
            has_document,
            shift_held,
        }
    }

    /// Snapshots the find dialog state using a caller-owned [`FindMatchCache`]
    /// so repeated `update()` calls reuse cached match counts and block indices
    /// without re-parsing or re-scanning markdown.
    #[must_use]
    pub fn from_app_cached(app: &FastMdApp, shift_held: bool, cache: &mut FindMatchCache) -> Self {
        let dialogs = &app.orchestrator.dialogs;
        let tabs = &app.orchestrator.tabs;
        let markdown = &tabs.current_markdown;
        let open = dialogs.find_dialog_open;
        let has_document = !markdown.is_empty();
        let query = dialogs.find_query.clone();
        let total_matches = if open && has_document && !query.trim().is_empty() {
            if let Some(doc) = tabs.current_document() {
                cache
                    .get_or_compute_with_events(
                        doc.events(),
                        &query,
                        tabs.current_doc_revision(),
                        tabs.loaded_path.as_deref(),
                        0,
                        0,
                    )
                    .total_matches
            } else {
                cache
                    .get_or_compute(markdown, &query, None, tabs.loaded_path.as_deref())
                    .total_matches
            }
        } else {
            0
        };
        let match_index = if total_matches == 0 {
            0
        } else {
            dialogs.find_match_index.min(total_matches - 1)
        };

        Self {
            open,
            query,
            match_index,
            total_matches,
            has_document,
            shift_held,
        }
    }

    /// Returns the user-facing status text shown beneath the search input.
    #[must_use]
    pub fn status_text(&self) -> String {
        if !self.has_document {
            strings::FIND_NO_DOCUMENT.to_string()
        } else if self.query.trim().is_empty() {
            String::new()
        } else {
            format_match_status(self.match_index, self.total_matches)
        }
    }

    /// Whether the Prev / Next buttons should be enabled.
    #[must_use]
    pub fn can_navigate(&self) -> bool {
        self.has_document && self.total_matches > 0
    }

    /// Returns the active non-blank search query when the dialog is open,
    /// or `None` when closed or blank.
    #[must_use]
    pub fn active_search_term(&self) -> Option<&str> {
        if self.open && !self.query.trim().is_empty() {
            Some(self.query.as_str())
        } else {
            None
        }
    }

    /// Returns the command emitted when the user submits the find input
    /// (`Enter` → `FindNext`, `Shift+Enter` → `FindPrevious`).
    #[must_use]
    pub fn submit_command(&self) -> UserCommand {
        if self.shift_held {
            UserCommand::FindPrevious
        } else {
            UserCommand::FindNext
        }
    }
}

/// Renders the floating find-in-document card.
#[must_use]
pub fn find_dialog_card(view_model: &FindDialogViewModel) -> Element<'_, Message> {
    let palette = Palette::fastmd_dark();
    let can_nav = view_model.can_navigate();

    let title = text(strings::FIND_DIALOG_TITLE)
        .size(FIND_DIALOG_TITLE_SIZE)
        .line_height(typography::UI_COMPACT.iced_line_height())
        .color(palette.text_strong);

    let close_button = Button::icon_only(
        ButtonVariant::Ghost,
        text(strings::ICON_X)
            .font(phosphor_font())
            .size(FIND_DIALOG_CLOSE_GLYPH_SIZE),
        Message::Command(UserCommand::CloseFindDialog),
        FIND_DIALOG_CLOSE_BUTTON_ID,
        strings::CLOSE_BUTTON,
    )
    .compact()
    .palette(Palette::pro());

    let header = Row::with_children(vec![
        title.into(),
        Space::new().width(Length::Fill).into(),
        close_button.into(),
    ])
    .align_y(Alignment::Center)
    .spacing(FIND_DIALOG_ROW_SPACING);

    let input = text_input(strings::FIND_INPUT_HINT, &view_model.query)
        .id(FIND_DIALOG_INPUT_ID)
        .size(FIND_DIALOG_TITLE_SIZE)
        .on_input(|q| Message::Command(UserCommand::SetFindQuery(q)))
        .on_submit(Message::Command(view_model.submit_command()))
        .width(Length::Fill);

    let prev_button = {
        let btn = Button::new(
            ButtonVariant::Ghost,
            text(strings::FIND_PREV_BUTTON)
                .size(FIND_DIALOG_TITLE_SIZE)
                .line_height(typography::UI_COMPACT.iced_line_height()),
            Message::Command(UserCommand::FindPrevious),
            FIND_DIALOG_PREV_BUTTON_ID,
        )
        .compact()
        .palette(Palette::pro())
        .with_tooltip(strings::FIND_PREV_BUTTON);
        if can_nav { btn } else { btn.disabled() }
    };

    let next_button = {
        let btn = Button::new(
            ButtonVariant::Ghost,
            text(strings::FIND_NEXT_BUTTON)
                .size(FIND_DIALOG_TITLE_SIZE)
                .line_height(typography::UI_COMPACT.iced_line_height()),
            Message::Command(UserCommand::FindNext),
            FIND_DIALOG_NEXT_BUTTON_ID,
        )
        .compact()
        .palette(Palette::pro())
        .with_tooltip(strings::FIND_NEXT_BUTTON);
        if can_nav { btn } else { btn.disabled() }
    };

    let controls_row =
        Row::with_children(vec![input.into(), prev_button.into(), next_button.into()])
            .align_y(Alignment::Center)
            .spacing(FIND_DIALOG_ROW_SPACING);

    let status = text(view_model.status_text())
        .size(FIND_DIALOG_STATUS_SIZE)
        .line_height(typography::CAPTION.iced_line_height())
        .color(palette.accent_text_subtle);

    let content = Column::with_children(vec![header.into(), controls_row.into(), status.into()])
        .spacing(FIND_DIALOG_SPACING);

    container(content)
        .width(Length::Fixed(FIND_DIALOG_WIDTH))
        .padding(Padding::from(FIND_DIALOG_PADDING))
        .style(move |_theme| container::Style {
            background: Some(Background::Color(palette.table_surface)),
            border: Border {
                color: palette.border_strong,
                width: FIND_DIALOG_BORDER_WIDTH,
                radius: FIND_DIALOG_BORDER_RADIUS.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// Renders the modeless, scrim-free top-right overlay layer for the find dialog.
///
/// Clicking outside the card falls straight through to the document beneath so
/// the user can scroll and interact with the document while searching.
#[must_use]
pub fn find_dialog_overlay(view_model: &FindDialogViewModel) -> Element<'_, Message> {
    container(find_dialog_card(view_model))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Right)
        .align_y(Vertical::Top)
        .padding(Padding {
            top: FIND_DIALOG_MARGIN_TOP,
            right: FIND_DIALOG_MARGIN_RIGHT,
            bottom: 0.0,
            left: 0.0,
        })
        .into()
}

#[cfg(test)]
#[path = "find_dialog_tests.rs"]
mod tests;
