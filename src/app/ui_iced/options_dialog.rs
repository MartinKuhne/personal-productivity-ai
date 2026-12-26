//! Options dialog — the application-settings modal with a category rail and
//! one shared Add / Edit / Remove renderer for all four list settings.
//!
//! A **pure view over a plain snapshot**: [`options_dialog_card`] renders an
//! [`OptionsDialogViewModel`] into an [`iced::Element`] of [`Message`] and
//! touches neither the bus, the disk nor `FastMdApp`. The reducer owns the
//! open/close state ([`OptionsDialogState`]) and executes the
//! [`crate::bus::events::user_command::UserCommand::SaveOptions`] the Save button produces ([FMD-068]).
//!
//! # Layout
//!
//! ```text
//! ┌─ Options card · ModalSizing::editor() ────────────────────────────┐
//! │ Options                                                         × │
//! ├───────────────────────────────────────────────────────────────────┤
//! │ General          │  <General form | shared list section>          │
//! │ Models       [2] │                                                │
//! │ JMAP         [1] │                                                │
//! │ CalDAV           │                                                │
//! │ Libraries    [3] │                                                │
//! ├───────────────────────────────────────────────────────────────────┤
//! │ <status line>                               [ Cancel ]  [ Save ] │
//! └───────────────────────────────────────────────────────────────────┘
//! ```
//!
//! # One list renderer for four lists
//!
//! `Models`, `JMAP`, `CalDAV` and `Libraries` all render through
//! [`render_list_section`], [`list_entry_row`], [`list_item_form`] and
//! [`remove_confirm_banner`], so the four sections look and behave
//! identically. Each section only supplies a [`ListSectionSpec`]: its text,
//! its secret-safe row summaries and its form fields.
//!
//! # Secrets
//!
//! Row subtitles come from the domain's `format_*_summary` helpers, which
//! never include `api_key`, `token` or `password`. Secret inputs chain
//! `.masked(..)` **before** `.palette(..)`: hoarfrost 0.14.1's `masked` does
//! not re-sync the inner editor, while `palette` and `invalid` do, so the mask
//! must be set first. An explicit `Show` / `Hide` button beside the input
//! toggles visibility cleanly without rendering an unsupported emoji glyph.
//!
//! Unit tests live in the sibling `options_dialog_tests.rs` sidecar.

#[cfg(test)]
#[path = "options_dialog_tests.rs"]
mod tests;

use std::sync::{Arc, OnceLock};

use iced::widget::{Column, Row, Space, container, mouse_area, rule, scrollable, text};
use iced::{Alignment, Background, Element, Length, Size};

use hoarfrost::binding::Controlled;
use hoarfrost::composite::{form_field, list_tile};
use hoarfrost::state::BaseState;
use hoarfrost::surface::modal::{ModalFrame, ModalSizing};
use hoarfrost::token::{shape, space, typography};
use hoarfrost::widget::badge;
use hoarfrost::widget::badge_model::{BadgeModel, BadgeTone, StatusIcon};
use hoarfrost::widget::button::ButtonVariant;
use hoarfrost::widget::button_widget::Button;
use hoarfrost::widget::text_input::{InputKind, TextInput};
use hoarfrost::widget::toggle_model::{CheckState, RadioGroupModel, RadioOption, RadioOrientation};
use hoarfrost::widget::toggle_widget::{Checkbox, RadioGroup};

use crate::config::AppConfig;
use crate::markdown::table_width::DeficitStrategy;
use crate::ui::options::{
    CalDavClientDraft, ContentLibraryDraft, FieldError, JmapClientDraft, ListEditorMode,
    ModelDraft, OptionsDraft, OptionsField, OptionsSection, OptionsUpdate, first_error_for,
};
use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::message::{Message, OptionsDialogMessage};
use crate::ui_iced::overlay::{modal_card, modal_centered, modal_divider};
use crate::ui_iced::panels::top::{strategy_label, strategy_menu_order};
use crate::ui_iced::tools_dialog::iced_weight;

/// The Options card's sizing policy — the framework's inline-editor policy
/// (80% of the viewport on both axes, floored and capped, clamped last by the
/// viewport gutter).
pub const OPTIONS_SIZING: ModalSizing = ModalSizing::editor();

/// Width of the left category rail — the left-pane floor plus one large
/// spacing step, so it is token-bound end to end.
pub const OPTIONS_RAIL_WIDTH: f32 = hoarfrost::geometry::LEFT_PANE_MIN_W + space::LG;

/// Font family the weighted type rungs are drawn in (the family registered
/// by [`crate::ui_iced::fonts`]).
const FONT_FAMILY: &str = "Fira Sans";

/// Stable id of the Options card box itself.
pub const OPTIONS_CARD_ID: &str = "options.card";
/// Stable id of the right-pane scrollable, shared by every section view.
pub const OPTIONS_CONTENT_SCROLLABLE_ID: &str = "options.content.scroll";
/// Stable focus id of the header `×` button.
pub const OPTIONS_CLOSE_BUTTON_ID: &str = "options.close";
/// Stable focus id of the footer `Save` button.
pub const OPTIONS_SAVE_BUTTON_ID: &str = "options.save";
/// Stable focus id of the footer `Cancel` button.
pub const OPTIONS_CANCEL_BUTTON_ID: &str = "options.cancel";
/// Stable focus id of the General SearXNG URL input.
pub const OPTIONS_SEARXNG_URL_INPUT_ID: &str = "options.general.searxng_url";
/// Stable focus id of the General inline-editor checkbox.
pub const OPTIONS_INLINE_EDITOR_CHECKBOX_ID: &str = "options.general.inline_editor";
/// Stable focus id of the General table-width strategy radio group.
pub const OPTIONS_TABLE_STRATEGY_RADIO_ID: &str = "options.general.table_strategy";
/// Stable focus id of the active list section's `Add` button.
pub const OPTIONS_ADD_ITEM_BUTTON_ID: &str = "options.list.add";
/// Stable focus id of the item form's `Save Item` button.
pub const OPTIONS_ITEM_SAVE_BUTTON_ID: &str = "options.item.save";
/// Stable focus id of the item form's `Cancel` button.
pub const OPTIONS_ITEM_CANCEL_BUTTON_ID: &str = "options.item.cancel";
/// Stable focus id of the remove banner's `Confirm Remove` button.
pub const OPTIONS_CONFIRM_REMOVE_BUTTON_ID: &str = "options.confirm.remove";
/// Stable focus id of the remove banner's `Cancel` button.
pub const OPTIONS_CONFIRM_CANCEL_BUTTON_ID: &str = "options.confirm.cancel";
/// Stable focus id of the shared item name input.
pub const OPTIONS_FIELD_NAME_ID: &str = "options.item.name";
/// Stable focus id of the model identifier input.
pub const OPTIONS_FIELD_MODEL_ID: &str = "options.item.model";
/// Stable focus id of the shared URL input.
pub const OPTIONS_FIELD_URL_ID: &str = "options.item.url";
/// Stable focus id of the shared secret input.
pub const OPTIONS_FIELD_SECRET_ID: &str = "options.item.secret";
/// Stable focus id of the Show/Hide secret toggle button.
pub const OPTIONS_FIELD_SECRET_TOGGLE_ID: &str = "options.item.secret.toggle";
/// Stable focus id of the model cost input.
pub const OPTIONS_FIELD_COST_ID: &str = "options.item.cost";
/// Stable focus id of the model `chat` use-case checkbox.
pub const OPTIONS_FIELD_USE_CASE_CHAT_ID: &str = "options.item.use_case.chat";
/// Stable focus id of the model `embeddings` use-case checkbox.
pub const OPTIONS_FIELD_USE_CASE_EMBEDDINGS_ID: &str = "options.item.use_case.embeddings";
/// Stable focus id of the model `vision` use-case checkbox.
pub const OPTIONS_FIELD_USE_CASE_VISION_ID: &str = "options.item.use_case.vision";
/// Stable focus id of the CalDAV username input.
pub const OPTIONS_FIELD_USERNAME_ID: &str = "options.item.username";
/// Stable focus id of the library root-folder input.
pub const OPTIONS_FIELD_ROOT_FOLDER_ID: &str = "options.item.root_folder";
/// Stable focus id of the library kind input.
pub const OPTIONS_FIELD_KIND_ID: &str = "options.item.kind";
/// Stable focus id of the library priority input.
pub const OPTIONS_FIELD_PRIORITY_ID: &str = "options.item.priority";
/// Stable focus id of the library read-only checkbox.
pub const OPTIONS_FIELD_READONLY_ID: &str = "options.item.readonly";

/// Id slug of the Models list (row button ids and tests).
pub const SLUG_MODELS: &str = "models";
/// Id slug of the JMAP list.
pub const SLUG_JMAP: &str = "jmap";
/// Id slug of the CalDAV list.
pub const SLUG_CALDAV: &str = "caldav";
/// Id slug of the Libraries list.
pub const SLUG_LIBRARIES: &str = "libraries";

/// Focus id of a rail category row.
#[must_use]
pub fn rail_row_id(section: OptionsSection) -> String {
    format!("options.rail.{}", section_slug(section))
}

/// Focus id of a list row's `Edit` button.
#[must_use]
pub fn row_edit_id(slug: &str, index: usize) -> String {
    format!("options.{slug}.row.{index}.edit")
}

/// Focus id of a list row's `Remove` button.
#[must_use]
pub fn row_remove_id(slug: &str, index: usize) -> String {
    format!("options.{slug}.row.{index}.remove")
}

/// The id slug a section's rows and rail entry are keyed by.
#[must_use]
pub const fn section_slug(section: OptionsSection) -> &'static str {
    match section {
        OptionsSection::General => "general",
        OptionsSection::Models => SLUG_MODELS,
        OptionsSection::JmapClients => SLUG_JMAP,
        OptionsSection::CalDavClients => SLUG_CALDAV,
        OptionsSection::ContentLibraries => SLUG_LIBRARIES,
    }
}

/// The rail label of a section.
#[must_use]
pub const fn section_label(section: OptionsSection) -> &'static str {
    match section {
        OptionsSection::General => strings::OPTIONS_SECTION_GENERAL,
        OptionsSection::Models => strings::OPTIONS_SECTION_MODELS,
        OptionsSection::JmapClients => strings::OPTIONS_SECTION_JMAP,
        OptionsSection::CalDavClients => strings::OPTIONS_SECTION_CALDAV,
        OptionsSection::ContentLibraries => strings::OPTIONS_SECTION_LIBRARIES,
    }
}

/// The Options card's outer size for a viewport.
#[must_use]
pub fn options_card_size(viewport: Size) -> Size {
    Size::new(
        OPTIONS_SIZING.width.resolve(viewport.width, 0.0),
        OPTIONS_SIZING.height.resolve(viewport.height, 0.0),
    )
}

/// The frame the card is drawn with.
#[must_use]
pub fn modal_frame() -> ModalFrame {
    ModalFrame::resolve(&Palette::pro())
}

// ---------------------------------------------------------------------------
// Reducer-held state
// ---------------------------------------------------------------------------

/// What one [`OptionsDialogState::apply`] call asks the reducer to do next.
#[derive(Clone, Debug, PartialEq)]
pub enum OptionsOutcome {
    /// State was updated in place; nothing else to do.
    Updated,
    /// The dialog asked to be closed (draft discarded).
    Close,
    /// The draft validated; publish this update and close.
    Save(Box<OptionsUpdate>),
}

/// The reducer-held Options dialog state: the working draft while the dialog
/// is open, and whether the active secret input is revealed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OptionsDialogState {
    draft: Option<OptionsDraft>,
    secret_revealed: bool,
}

impl OptionsDialogState {
    /// A closed dialog.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the dialog is showing.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.draft.is_some()
    }

    /// Open the dialog on a fresh draft seeded from `config`.
    pub fn open(&mut self, config: &AppConfig) {
        self.draft = Some(OptionsDraft::from_config(config));
        self.secret_revealed = false;
    }

    /// Close the dialog and discard the draft. Returns whether it was open.
    pub fn close(&mut self) -> bool {
        self.secret_revealed = false;
        self.draft.take().is_some()
    }

    /// The working draft, while open.
    #[must_use]
    pub fn draft(&self) -> Option<&OptionsDraft> {
        self.draft.as_ref()
    }

    /// Whether secret inputs are currently shown in clear text.
    #[must_use]
    pub fn secret_revealed(&self) -> bool {
        self.secret_revealed
    }

    /// Whether an item form or remove confirmation is open in any section.
    #[must_use]
    pub fn has_active_item_editor(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(OptionsDraft::has_active_item_editor)
    }

    /// Cancel any open item form or remove confirmation (first `Escape`).
    /// Returns whether something was cancelled.
    pub fn cancel_active_item_editor(&mut self) -> bool {
        self.secret_revealed = false;
        self.draft
            .as_mut()
            .is_some_and(OptionsDraft::cancel_any_list_action)
    }

    /// Fold one message into the draft.
    ///
    /// A message arriving while the dialog is closed changes nothing.
    pub fn apply(&mut self, message: OptionsDialogMessage) -> OptionsOutcome {
        match message {
            OptionsDialogMessage::CloseRequested => return OptionsOutcome::Close,
            OptionsDialogMessage::Absorbed => return OptionsOutcome::Updated,
            OptionsDialogMessage::ToggleSecretReveal => {
                self.secret_revealed = !self.secret_revealed;
                return OptionsOutcome::Updated;
            }
            _ => {}
        }
        let Some(draft) = self.draft.as_mut() else {
            return OptionsOutcome::Updated;
        };
        match message {
            OptionsDialogMessage::SaveRequested => return save_outcome(draft),
            OptionsDialogMessage::SectionSelected(section) => {
                draft.cancel_any_list_action();
                draft.set_active_section(section);
                self.secret_revealed = false;
            }
            OptionsDialogMessage::SearxngUrlChanged(value) => draft.searxng_url_input = value,
            OptionsDialogMessage::InlineEditorToggled(on) => draft.inline_editor_enabled = on,
            OptionsDialogMessage::TableWidthStrategyChanged(strategy) => {
                draft.table_width_strategy = strategy;
            }
            OptionsDialogMessage::CancelListAction => {
                draft.cancel_list_action();
                self.secret_revealed = false;
            }
            other => {
                if apply_list_message(draft, other) {
                    self.secret_revealed = false;
                }
            }
        }
        OptionsOutcome::Updated
    }
}

/// Validate the General fields and either produce the update to publish or
/// record the refusal on the draft so the dialog stays open with its edits.
fn save_outcome(draft: &mut OptionsDraft) -> OptionsOutcome {
    if draft.has_active_item_editor() {
        draft.save_error = Some(strings::OPTIONS_FINISH_ITEM_EDIT_HINT.to_string());
        return OptionsOutcome::Updated;
    }
    match draft.to_options_update() {
        Ok(update) => OptionsOutcome::Save(Box::new(update)),
        Err(errors) => {
            draft.save_error = errors.first().map(|e| e.message().to_string());
            OptionsOutcome::Updated
        }
    }
}

/// Apply a list-CRUD or item-field message to the draft. Returns `true` when
/// the secret reveal should reset (an item form was opened, closed or
/// committed).
fn apply_list_message(draft: &mut OptionsDraft, message: OptionsDialogMessage) -> bool {
    use OptionsDialogMessage as M;
    match message {
        M::BeginAdd => {
            begin_add(draft);
            true
        }
        M::BeginEditModel(key) => draft.begin_edit_model(&key),
        M::BeginEditJmap(key) => draft.begin_edit_jmap_client(&key),
        M::BeginEditCalDav(key) => draft.begin_edit_caldav_client(&key),
        M::BeginEditLibrary(index) => draft.begin_edit_library(index),
        M::BeginRemoveModel(key) => draft.begin_remove_model(&key),
        M::BeginRemoveJmap(key) => draft.begin_remove_jmap_client(&key),
        M::BeginRemoveCalDav(key) => draft.begin_remove_caldav_client(&key),
        M::BeginRemoveLibrary(index) => draft.begin_remove_library(index),
        M::ConfirmRemoveItem => confirm_remove(draft),
        M::CommitListItem => commit_item(draft),
        other => {
            apply_item_field(draft, other);
            false
        }
    }
}

/// Open the Add form of the active list section.
fn begin_add(draft: &mut OptionsDraft) {
    match draft.active_section {
        OptionsSection::General => {}
        OptionsSection::Models => draft.begin_add_model(),
        OptionsSection::JmapClients => draft.begin_add_jmap_client(),
        OptionsSection::CalDavClients => draft.begin_add_caldav_client(),
        OptionsSection::ContentLibraries => draft.begin_add_library(),
    }
}

/// Confirm the pending removal of the active list section.
fn confirm_remove(draft: &mut OptionsDraft) -> bool {
    match draft.active_section {
        OptionsSection::General => false,
        OptionsSection::Models => draft.confirm_remove_model(),
        OptionsSection::JmapClients => draft.confirm_remove_jmap_client(),
        OptionsSection::CalDavClients => draft.confirm_remove_caldav_client(),
        OptionsSection::ContentLibraries => draft.confirm_remove_library(),
    }
}

/// Commit the active item form. Returns whether the commit succeeded (the
/// form closed); failures leave `draft.item_errors` populated.
fn commit_item(draft: &mut OptionsDraft) -> bool {
    match draft.active_section {
        OptionsSection::General => false,
        OptionsSection::Models => draft.commit_model().is_ok(),
        OptionsSection::JmapClients => draft.commit_jmap_client().is_ok(),
        OptionsSection::CalDavClients => draft.commit_caldav_client().is_ok(),
        OptionsSection::ContentLibraries => draft.commit_library().is_ok(),
    }
}

/// Validate the active item form against the draft, for live error refresh.
#[must_use]
pub fn active_item_errors(draft: &OptionsDraft) -> Vec<FieldError> {
    match draft.active_section {
        OptionsSection::General => Vec::new(),
        OptionsSection::Models => draft
            .models_mode
            .draft()
            .map(|d| {
                d.validate(
                    &draft.models,
                    draft.models_mode.original_key().map(String::as_str),
                )
            })
            .unwrap_or_default(),
        OptionsSection::JmapClients => draft
            .jmap_mode
            .draft()
            .map(|d| {
                d.validate(
                    &draft.jmap_clients,
                    draft.jmap_mode.original_key().map(String::as_str),
                )
            })
            .unwrap_or_default(),
        OptionsSection::CalDavClients => draft
            .caldav_mode
            .draft()
            .map(|d| {
                d.validate(
                    &draft.caldav_clients,
                    draft.caldav_mode.original_key().map(String::as_str),
                )
            })
            .unwrap_or_default(),
        OptionsSection::ContentLibraries => draft
            .libraries_mode
            .draft()
            .map(ContentLibraryDraft::validate)
            .unwrap_or_default(),
    }
}

/// Write one item-form field edit into the active section's draft, then
/// refresh the inline errors if any were showing.
fn apply_item_field(draft: &mut OptionsDraft, message: OptionsDialogMessage) {
    use OptionsDialogMessage as M;
    match (draft.active_section, message) {
        (OptionsSection::Models, M::ItemNameChanged(v)) => with_model(draft, |d| d.name = v),
        (OptionsSection::Models, M::ItemModelIdChanged(v)) => with_model(draft, |d| d.model = v),
        (OptionsSection::Models, M::ItemUrlChanged(v)) => with_model(draft, |d| d.api_url = v),
        (OptionsSection::Models, M::ItemSecretChanged(v)) => with_model(draft, |d| d.api_key = v),
        (OptionsSection::Models, M::ItemCostChanged(v)) => with_model(draft, |d| d.cost_input = v),
        (OptionsSection::Models, M::ItemUseCaseChatToggled(on)) => {
            with_model(draft, |d| d.use_case_chat = on);
        }
        (OptionsSection::Models, M::ItemUseCaseEmbeddingsToggled(on)) => {
            with_model(draft, |d| d.use_case_embeddings = on);
        }
        (OptionsSection::Models, M::ItemUseCaseVisionToggled(on)) => {
            with_model(draft, |d| d.use_case_vision = on);
        }
        (OptionsSection::JmapClients, M::ItemNameChanged(v)) => with_jmap(draft, |d| d.name = v),
        (OptionsSection::JmapClients, M::ItemUrlChanged(v)) => with_jmap(draft, |d| d.url = v),
        (OptionsSection::JmapClients, M::ItemSecretChanged(v)) => {
            with_jmap(draft, |d| d.token = v);
        }
        (OptionsSection::CalDavClients, M::ItemNameChanged(v)) => {
            with_caldav(draft, |d| d.name = v);
        }
        (OptionsSection::CalDavClients, M::ItemUrlChanged(v)) => with_caldav(draft, |d| d.url = v),
        (OptionsSection::CalDavClients, M::ItemUsernameChanged(v)) => {
            with_caldav(draft, |d| d.username = v);
        }
        (OptionsSection::CalDavClients, M::ItemSecretChanged(v)) => {
            with_caldav(draft, |d| d.password = v);
        }
        (OptionsSection::ContentLibraries, M::ItemNameChanged(v)) => {
            with_library(draft, |d| d.name = v);
        }
        (OptionsSection::ContentLibraries, M::ItemRootFolderChanged(v)) => {
            with_library(draft, |d| d.root_folder = v);
        }
        (OptionsSection::ContentLibraries, M::ItemKindChanged(v)) => {
            with_library(draft, |d| d.kind = v);
        }
        (OptionsSection::ContentLibraries, M::ItemPriorityChanged(v)) => {
            with_library(draft, |d| d.priority_input = v);
        }
        (OptionsSection::ContentLibraries, M::ItemReadonlyToggled(on)) => {
            with_library(draft, |d| d.readonly = on);
        }
        _ => return,
    }
    if !draft.item_errors.is_empty() {
        draft.item_errors = active_item_errors(draft);
    }
}

/// Run `edit` on the open model draft, if any.
fn with_model(draft: &mut OptionsDraft, edit: impl FnOnce(&mut ModelDraft)) {
    if let Some(d) = draft.models_mode.draft_mut() {
        edit(d);
    }
}

/// Run `edit` on the open JMAP draft, if any.
fn with_jmap(draft: &mut OptionsDraft, edit: impl FnOnce(&mut JmapClientDraft)) {
    if let Some(d) = draft.jmap_mode.draft_mut() {
        edit(d);
    }
}

/// Run `edit` on the open CalDAV draft, if any.
fn with_caldav(draft: &mut OptionsDraft, edit: impl FnOnce(&mut CalDavClientDraft)) {
    if let Some(d) = draft.caldav_mode.draft_mut() {
        edit(d);
    }
}

/// Run `edit` on the open content-library draft, if any.
fn with_library(draft: &mut OptionsDraft, edit: impl FnOnce(&mut ContentLibraryDraft)) {
    if let Some(d) = draft.libraries_mode.draft_mut() {
        edit(d);
    }
}

// ---------------------------------------------------------------------------
// View model
// ---------------------------------------------------------------------------

/// Everything the Options card renders.
///
/// The draft and radio model sit behind `Arc` so the closed/empty snapshot
/// ([`Self::empty`]) is memoized in a `OnceLock` and repeated calls during
/// `update()` are O(1) without constructing `AppConfig::default()`.
#[derive(Clone, Debug)]
pub struct OptionsDialogViewModel {
    /// The working draft.
    pub draft: Arc<OptionsDraft>,
    /// Whether secret inputs are shown in clear text.
    pub secret_revealed: bool,
    /// Radio model backing the General table-width strategy group.
    pub strategy_radio_model: Arc<RadioGroupModel<DeficitStrategy>>,
}

impl OptionsDialogViewModel {
    /// Returns a borrowed reference to the process-cached empty snapshot.
    #[must_use]
    pub fn cached_empty() -> &'static Self {
        static EMPTY: OnceLock<OptionsDialogViewModel> = OnceLock::new();
        EMPTY.get_or_init(|| {
            Self::from_draft(OptionsDraft::from_config(&AppConfig::default()), false)
        })
    }

    /// The snapshot used while the dialog is closed (O(1) via `OnceLock`).
    #[must_use]
    pub fn empty() -> Self {
        Self::cached_empty().clone()
    }

    /// Snapshot a draft.
    #[must_use]
    pub fn from_draft(draft: OptionsDraft, secret_revealed: bool) -> Self {
        let strategy_radio_model = Arc::new(strategy_radio_model(draft.table_width_strategy));
        Self {
            draft: Arc::new(draft),
            secret_revealed,
            strategy_radio_model,
        }
    }

    /// Snapshot the reducer-held state ([`Self::empty`] while closed).
    #[must_use]
    pub fn from_state(state: &OptionsDialogState) -> Self {
        match state.draft() {
            Some(draft) => Self::from_draft(draft.clone(), state.secret_revealed()),
            None => Self::empty(),
        }
    }
}

/// The vertical radio model over every wrap strategy, in menu order.
#[must_use]
pub fn strategy_radio_model(selected: DeficitStrategy) -> RadioGroupModel<DeficitStrategy> {
    let options = strategy_menu_order()
        .into_iter()
        .map(|strategy| RadioOption::new(strategy, strategy_label(strategy)))
        .collect();
    RadioGroupModel::new(options)
        .with_selected(selected)
        .with_orientation(RadioOrientation::Vertical)
}

// ---------------------------------------------------------------------------
// Primitive helpers
// ---------------------------------------------------------------------------

/// Paints `value` on a type rung at its resting weight.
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

/// [`rung`] at an explicit framework weight.
fn rung_weighted(
    value: impl Into<String>,
    rung: typography::TypeRung,
    color: iced::Color,
    weight: typography::Weight,
) -> text::Text<'static> {
    text(value.into())
        .size(rung.size)
        .line_height(rung.iced_line_height())
        .font(iced::Font {
            weight: iced_weight(weight),
            ..iced::Font::with_name(FONT_FAMILY)
        })
        .color(color)
}

/// Shorthand for wrapping an Options message.
const fn msg(message: OptionsDialogMessage) -> Message {
    Message::Options(message)
}

/// A framework button with a labelled text run, a mandatory tooltip, and an
/// enabled flag (`UIF-ATOM-001`).
fn labelled_button(
    variant: ButtonVariant,
    label: impl Into<String>,
    on_press: Message,
    focus_id: impl Into<hoarfrost::focus::FocusId>,
    tooltip: &'static str,
    enabled: bool,
) -> Button<'static, Message> {
    let content = rung(label, typography::BODY, Palette::fastmd_dark().text_strong);
    let button = Button::new(variant, content, on_press, focus_id)
        .palette(Palette::pro())
        .with_tooltip(tooltip);
    if enabled { button } else { button.disabled() }
}

/// The count pill of a rail row / list header, `None` for a zero count
/// (hoarfrost resolves `BadgeModel::count(0)` fully transparent).
fn count_badge(count: usize) -> Option<Element<'static, Message>> {
    if count == 0 {
        return None;
    }
    let model =
        BadgeModel::count(u32::try_from(count).unwrap_or(u32::MAX)).with_tone(BadgeTone::Neutral);
    let style = badge::resolve_style(&model, &Palette::pro());
    let label = model.text().unwrap_or_default();
    Some(
        container(rung_weighted(
            label,
            typography::CAPTION,
            style.text,
            style.weight,
        ))
        .height(Length::Fixed(style.height))
        .padding(iced::Padding::from([0.0, style.h_padding]))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_theme: &iced::Theme| container::Style {
            background: Some(Background::Color(style.fill)),
            border: iced::Border {
                color: style.border,
                width: style.border_width,
                radius: style.radius.into(),
            },
            ..container::Style::default()
        })
        .into(),
    )
}

/// A small status chip (the `Read-only` mark on library rows).
fn status_chip(label: &'static str) -> Element<'static, Message> {
    let model = BadgeModel::status(StatusIcon::Info, label).with_tone(BadgeTone::Neutral);
    let style = badge::resolve_style(&model, &Palette::pro());
    container(rung_weighted(
        label,
        typography::CAPTION,
        style.text,
        style.weight,
    ))
    .height(Length::Fixed(style.height))
    .padding(iced::Padding::from([0.0, style.h_padding]))
    .align_y(Alignment::Center)
    .style(move |_theme: &iced::Theme| container::Style {
        background: Some(Background::Color(style.fill)),
        border: iced::Border {
            color: style.border,
            width: style.border_width,
            radius: style.radius.into(),
        },
        ..container::Style::default()
    })
    .into()
}

/// A bordered panel surface: `surface_variant` fill with a hairline border.
fn panel_style(border: iced::Color) -> impl Fn(&iced::Theme) -> container::Style {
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

/// A labelled form field in the framework's stacked band triple
/// (`UIF-COMP-004`).
fn field<'a>(
    label: &'static str,
    required: bool,
    hint: Option<&'static str>,
    helper: Option<&'static str>,
    error: Option<&'static str>,
    control: Element<'a, Message>,
) -> Element<'a, Message> {
    let palette = Palette::pro();
    form_field::stacked(
        form_field::resolve_header(label, required, hint, &palette),
        control,
        form_field::resolve_caption(error.is_none(), helper, error, &palette),
    )
}

/// One text-entry field's static description.
#[derive(Clone, Copy)]
struct TextFieldSpec {
    label: &'static str,
    placeholder: &'static str,
    helper: Option<&'static str>,
    required: bool,
    focus_id: &'static str,
    field: OptionsField,
    on_input: fn(String) -> OptionsDialogMessage,
}

/// Build a plain text-entry field with inline validation.
fn text_field<'a>(spec: TextFieldSpec, value: &str, errors: &[FieldError]) -> Element<'a, Message> {
    let error = first_error_for(errors, spec.field);
    let on_input = spec.on_input;
    let input = TextInput::new(
        InputKind::TextEntry,
        spec.placeholder,
        value,
        move |text| msg(on_input(text)),
        spec.focus_id,
    )
    .width(Length::Fill)
    .palette(Palette::pro());
    let input = if error.is_some() {
        input.invalid()
    } else {
        input
    };
    let hint = (!spec.required).then_some(strings::OPTIONS_OPTIONAL_HINT);
    field(
        spec.label,
        spec.required,
        hint,
        spec.helper,
        error,
        input.into(),
    )
}

/// Build a secret field: masked until revealed, with an explicit Show/Hide toggle.
///
/// `.masked(..)` is chained **before** `.palette(..)`; see the module docs.
/// Uses `InputKind::TextEntry` rather than `InputKind::Password` with
/// `.on_reveal(..)` so the framework's emoji reveal glyph (missing in Fira
/// Sans) does not render beside our labelled `Show` / `Hide` button.
fn secret_field<'a>(
    label: &'static str,
    placeholder: &'static str,
    required: bool,
    value: &str,
    revealed: bool,
    error: Option<&'static str>,
) -> Element<'a, Message> {
    let input = TextInput::new(
        InputKind::TextEntry,
        placeholder,
        value,
        |text| msg(OptionsDialogMessage::ItemSecretChanged(text)),
        OPTIONS_FIELD_SECRET_ID,
    )
    .masked(!revealed)
    .width(Length::Fill)
    .palette(Palette::pro());
    let input = if error.is_some() {
        input.invalid()
    } else {
        input
    };

    let (toggle_label, toggle_tooltip) = if revealed {
        (
            strings::OPTIONS_SECRET_HIDE_BUTTON,
            strings::OPTIONS_SECRET_HIDE_TOOLTIP,
        )
    } else {
        (
            strings::OPTIONS_SECRET_SHOW_BUTTON,
            strings::OPTIONS_SECRET_SHOW_TOOLTIP,
        )
    };
    let toggle = labelled_button(
        ButtonVariant::Ghost,
        toggle_label,
        msg(OptionsDialogMessage::ToggleSecretReveal),
        OPTIONS_FIELD_SECRET_TOGGLE_ID,
        toggle_tooltip,
        true,
    )
    .compact();

    let control = Row::with_children(vec![input.into(), toggle.into()])
        .spacing(space::SM)
        .align_y(Alignment::Center);
    let hint = (!required).then_some(strings::OPTIONS_OPTIONAL_HINT);
    field(label, required, hint, None, error, control.into())
}

/// Build a standalone checkbox bound to `emit`.
fn checkbox<'a>(
    label: &'static str,
    checked: bool,
    focus_id: &'static str,
    emit: fn(bool) -> OptionsDialogMessage,
) -> Element<'a, Message> {
    let state = if checked {
        CheckState::Checked
    } else {
        CheckState::Unchecked
    };
    Checkbox::standalone(label, state, focus_id, move |next| {
        Some(msg(emit(matches!(next, CheckState::Checked))))
    })
    .with_palette(Palette::pro())
    .into()
}

// ---------------------------------------------------------------------------
// Card chrome
// ---------------------------------------------------------------------------

/// Renders the Options card.
///
/// Purity: pure view over `view_model` and `viewport`.
#[must_use]
pub fn options_dialog_card(
    view_model: &OptionsDialogViewModel,
    viewport: Size,
) -> Element<'_, Message> {
    let frame = modal_frame();
    let size = options_card_size(viewport);

    let main = Row::with_children(vec![
        category_rail(&view_model.draft),
        rail_divider(frame),
        container(section_body(view_model, frame))
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
    ])
    .spacing(space::MD)
    .height(Length::Fill);

    let body = Column::with_children(vec![
        title_band(),
        modal_divider(frame).into(),
        main.into(),
        modal_divider(frame).into(),
        footer(&view_model.draft),
    ])
    .width(Length::Fill)
    .spacing(space::SM);

    modal_card(
        body,
        frame,
        OPTIONS_CARD_ID,
        Length::Fixed(size.width),
        Length::Fixed(size.height),
    )
    .into()
}

/// The blocking Options modal: the card centred over a scrim, with the card's
/// own hit-capture boundary (`UIF-VER-003`).
#[must_use]
pub fn options_modal(view_model: &OptionsDialogViewModel, viewport: Size) -> Element<'_, Message> {
    modal_centered(
        options_dialog_card(view_model, viewport),
        msg(OptionsDialogMessage::Absorbed),
        msg(OptionsDialogMessage::CloseRequested),
    )
}

/// The title band: the title and the `×` close button.
fn title_band() -> Element<'static, Message> {
    let close = Button::icon_only(
        ButtonVariant::Ghost,
        rung(
            strings::ICON_CLOSE,
            typography::TITLE_SM,
            Palette::fastmd_dark().text_muted,
        ),
        msg(OptionsDialogMessage::CloseRequested),
        OPTIONS_CLOSE_BUTTON_ID,
        strings::OPTIONS_CLOSE_TOOLTIP,
    )
    .palette(Palette::pro());
    Row::with_children(vec![
        rung(
            strings::OPTIONS_DIALOG_TITLE,
            typography::TITLE_SM,
            Palette::fastmd_dark().text_strong,
        )
        .into(),
        Space::new().width(Length::Fill).into(),
        close.into(),
    ])
    .align_y(Alignment::Center)
    .into()
}

/// The footer: a priority-ordered status line, then `Cancel` and `Save`.
fn footer(draft: &OptionsDraft) -> Element<'_, Message> {
    let status: Element<'_, Message> = match footer_status(draft) {
        Some((text, color)) => container(rung(text, typography::CAPTION, color))
            .width(Length::Fill)
            .into(),
        None => Space::new().width(Length::Fill).into(),
    };
    let cancel = labelled_button(
        ButtonVariant::Ghost,
        strings::CANCEL_BUTTON,
        msg(OptionsDialogMessage::CloseRequested),
        OPTIONS_CANCEL_BUTTON_ID,
        strings::OPTIONS_CANCEL_TOOLTIP,
        true,
    );
    let save = labelled_button(
        ButtonVariant::Primary,
        strings::SAVE_BUTTON,
        msg(OptionsDialogMessage::SaveRequested),
        OPTIONS_SAVE_BUTTON_ID,
        strings::OPTIONS_SAVE_TOOLTIP,
        draft.can_save(),
    );
    Row::with_children(vec![status, cancel.into(), save.into()])
        .spacing(space::SM)
        .align_y(Alignment::Center)
        .into()
}

/// The footer status line, by priority: save error, General validation
/// error, pending item edit; `None` when there is nothing to say.
#[must_use]
pub fn footer_status(draft: &OptionsDraft) -> Option<(String, iced::Color)> {
    let palette = Palette::fastmd_dark();
    if let Some(error) = &draft.save_error {
        return Some((error.clone(), palette.error));
    }
    if let Some(first) = draft.validate_general().first() {
        return Some((first.message().to_string(), palette.error));
    }
    if draft.has_active_item_editor() {
        return Some((
            strings::OPTIONS_FINISH_ITEM_EDIT_HINT.to_string(),
            palette.warning,
        ));
    }
    None
}

/// The left category rail.
fn category_rail(draft: &OptionsDraft) -> Element<'static, Message> {
    let rows = OptionsSection::ALL
        .into_iter()
        .map(|section| {
            rail_row(
                section,
                section == draft.active_section,
                draft.section_item_count(section),
            )
        })
        .collect::<Vec<_>>();
    container(Column::with_children(rows).spacing(space::XS))
        .width(Length::Fixed(OPTIONS_RAIL_WIDTH))
        .height(Length::Fill)
        .into()
}

/// One rail row: label, optional count pill, painted from `list_tile`.
fn rail_row(
    section: OptionsSection,
    selected: bool,
    count: Option<usize>,
) -> Element<'static, Message> {
    let style = list_tile::resolve_style(selected, false, BaseState::Rest, &Palette::pro());
    let weight = if selected {
        typography::Weight::SemiBold
    } else {
        typography::Weight::Regular
    };
    let mut cells: Vec<Element<'static, Message>> = vec![
        container(rung_weighted(
            section_label(section),
            *list_tile::TITLE_RUNG,
            style.title_colour,
            weight,
        ))
        .width(Length::Fill)
        .into(),
    ];
    if let Some(pill) = count.and_then(count_badge) {
        cells.push(pill);
    }
    let surface = container(
        Row::with_children(cells)
            .spacing(space::SM)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(list_tile::SINGLE_LINE_HEIGHT))
    .padding(iced::Padding::from([0.0, list_tile::PADDING_HORIZONTAL]))
    .align_y(Alignment::Center)
    .style(move |_theme: &iced::Theme| container::Style {
        background: if style.background.a == 0.0 {
            None
        } else {
            Some(Background::Color(style.background))
        },
        border: iced::Border {
            radius: shape::RADIUS_WIDGET.into(),
            ..iced::Border::default()
        },
        ..container::Style::default()
    });
    mouse_area(surface)
        .on_press(msg(OptionsDialogMessage::SectionSelected(section)))
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

/// The vertical hairline between the rail and the content pane.
fn rail_divider(frame: ModalFrame) -> Element<'static, Message> {
    rule::vertical(shape::BORDER_HAIRLINE)
        .style(move |theme: &iced::Theme| {
            let mut style = rule::default(theme);
            style.color = frame.divider;
            style
        })
        .into()
}

/// The active section's body.
fn section_body(view_model: &OptionsDialogViewModel, frame: ModalFrame) -> Element<'_, Message> {
    match view_model.draft.active_section {
        OptionsSection::General => general_section(view_model),
        OptionsSection::Models => models_section(view_model, frame),
        OptionsSection::JmapClients => jmap_section(view_model, frame),
        OptionsSection::CalDavClients => caldav_section(view_model, frame),
        OptionsSection::ContentLibraries => libraries_section(view_model, frame),
    }
}

// ---------------------------------------------------------------------------
// General section
// ---------------------------------------------------------------------------

/// The General section: SearXNG URL, inline editor toggle, wrap strategy.
fn general_section(view_model: &OptionsDialogViewModel) -> Element<'_, Message> {
    let draft = &view_model.draft;
    let general_errors = draft.validate_general();
    let searxng_error = first_error_for(&general_errors, OptionsField::SearxngUrl);

    let searxng_input = TextInput::new(
        InputKind::TextEntry,
        strings::OPTIONS_SEARXNG_URL_PLACEHOLDER,
        draft.searxng_url_input.as_str(),
        |text| msg(OptionsDialogMessage::SearxngUrlChanged(text)),
        OPTIONS_SEARXNG_URL_INPUT_ID,
    )
    .width(Length::Fill)
    .palette(Palette::pro());
    let searxng_input = if searxng_error.is_some() {
        searxng_input.invalid()
    } else {
        searxng_input
    };
    let searxng = field(
        strings::OPTIONS_SEARXNG_URL_LABEL,
        false,
        Some(strings::OPTIONS_OPTIONAL_HINT),
        Some(strings::OPTIONS_SEARXNG_URL_HELPER),
        searxng_error,
        searxng_input.into(),
    );

    let inline_editor = field(
        strings::OPTIONS_INLINE_EDITOR_SECTION_LABEL,
        false,
        None,
        Some(strings::OPTIONS_INLINE_EDITOR_HELPER),
        None,
        checkbox(
            strings::OPTIONS_INLINE_EDITOR_LABEL,
            draft.inline_editor_enabled,
            OPTIONS_INLINE_EDITOR_CHECKBOX_ID,
            OptionsDialogMessage::InlineEditorToggled,
        ),
    );

    let content = Column::with_children(vec![
        section_heading(strings::OPTIONS_SECTION_GENERAL),
        searxng,
        inline_editor,
        strategy_field(view_model),
    ])
    .spacing(space::MD)
    .width(Length::Fill);

    scrollable_pane(content.into())
}

/// The wrap-strategy group.
///
/// Not a [`form_field::stacked`]: that fixes its control band at one 32px
/// control and would clip a five-option vertical radio group. The header and
/// caption still come from the framework resolvers.
fn strategy_field(view_model: &OptionsDialogViewModel) -> Element<'_, Message> {
    let palette = Palette::pro();
    let header =
        form_field::resolve_header(strings::OPTIONS_TABLE_STRATEGY_LABEL, false, None, &palette);
    let caption = form_field::resolve_caption(
        true,
        Some(strings::OPTIONS_TABLE_STRATEGY_HELPER),
        None,
        &palette,
    );
    let radio = RadioGroup::controlled(
        Controlled::new(&view_model.strategy_radio_model),
        OPTIONS_TABLE_STRATEGY_RADIO_ID,
        |commit| {
            Some(msg(OptionsDialogMessage::TableWidthStrategyChanged(
                commit.into_value(),
            )))
        },
    )
    .with_palette(Palette::pro());

    let header_row = container(rung(
        header.label,
        typography::UI_COMPACT,
        header.label_colour,
    ))
    .height(Length::Fixed(form_field::HEADER_HEIGHT));

    let mut caption_row = Row::new().spacing(space::XXS).align_y(Alignment::Center);
    if let Some(value) = caption.text {
        caption_row = caption_row.push(rung(value, typography::CAPTION, caption.colour));
    }

    Column::with_children(vec![
        header_row.into(),
        radio.into(),
        container(caption_row)
            .height(Length::Fixed(form_field::CAPTION_SLOT_HEIGHT))
            .align_y(Alignment::Center)
            .into(),
    ])
    .spacing(form_field::BAND_GAP)
    .into()
}

/// A section heading line.
fn section_heading(label: &'static str) -> Element<'static, Message> {
    rung(
        label,
        typography::TITLE_SM,
        Palette::fastmd_dark().text_strong,
    )
    .into()
}

/// The right pane's one shared scrollable.
///
/// Reserves `space::LG` on the right so the vertical scrollbar never overlaps
/// text-input borders or right-aligned `"Optional"` hints.
fn scrollable_pane(content: Element<'_, Message>) -> Element<'_, Message> {
    scrollable(
        container(content)
            .width(Length::Fill)
            .padding(iced::Padding {
                right: space::LG,
                ..iced::Padding::ZERO
            }),
    )
    .id(OPTIONS_CONTENT_SCROLLABLE_ID)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

// ---------------------------------------------------------------------------
// Shared list CRUD renderer
// ---------------------------------------------------------------------------

/// One row of a list section, already reduced to safe display text.
#[derive(Clone, Debug, PartialEq)]
pub struct ListRowSpec {
    /// Row title (map key or library name).
    pub title: String,
    /// Secret-safe summary subtitle.
    pub subtitle: String,
    /// Optional status chip next to the title.
    pub chip: Option<&'static str>,
    /// Message emitted by `Edit`.
    pub on_edit: Message,
    /// Message emitted by `Remove`.
    pub on_remove: Message,
    /// Focus id of the `Edit` button.
    pub edit_id: String,
    /// Focus id of the `Remove` button.
    pub remove_id: String,
}

/// What the list region of a section is currently showing.
pub enum ListPanel<'a> {
    /// The row list.
    Browsing,
    /// The Add / Edit item form.
    Form {
        /// Form title (`Add Model`, `Edit Model`, ...).
        title: &'static str,
        /// The form's field column.
        body: Element<'a, Message>,
    },
    /// The row list under a remove-confirmation banner.
    Confirm {
        /// Non-secret label of the item being removed.
        label: String,
    },
}

/// Static text of one list section.
#[derive(Clone, Copy, Debug)]
pub struct ListSectionText {
    /// Section heading.
    pub heading: &'static str,
    /// `Add ...` button label.
    pub add_label: &'static str,
    /// `Add ...` button tooltip.
    pub add_tooltip: &'static str,
    /// Empty-state message.
    pub empty: &'static str,
}

/// Everything [`render_list_section`] needs for one list section.
pub struct ListSectionSpec<'a> {
    /// Static text.
    pub text: ListSectionText,
    /// Number of items (drives the header badge).
    pub count: usize,
    /// Row descriptions.
    pub rows: Vec<ListRowSpec>,
    /// Current panel.
    pub panel: ListPanel<'a>,
}

/// Map a [`ListEditorMode`] onto the shared [`ListPanel`].
fn list_panel<'a, K, D>(
    mode: &'a ListEditorMode<K, D>,
    add_title: &'static str,
    edit_title: &'static str,
    form: impl FnOnce(&'a D) -> Element<'a, Message>,
) -> ListPanel<'a> {
    match mode {
        ListEditorMode::Browsing => ListPanel::Browsing,
        ListEditorMode::Adding(draft) => ListPanel::Form {
            title: add_title,
            body: form(draft),
        },
        ListEditorMode::Editing { draft, .. } => ListPanel::Form {
            title: edit_title,
            body: form(draft),
        },
        ListEditorMode::ConfirmingRemove { label, .. } => ListPanel::Confirm {
            label: label.clone(),
        },
    }
}

/// Renders one list section: header + count + `Add`, then the row list, the
/// item form, or the row list under the remove banner.
///
/// Shared by Models, JMAP, CalDAV and Libraries so all four are identical.
#[must_use]
pub fn render_list_section<'a>(
    spec: ListSectionSpec<'a>,
    frame: ModalFrame,
) -> Element<'a, Message> {
    let ListSectionSpec {
        text,
        count,
        rows,
        panel,
    } = spec;
    let browsing = matches!(panel, ListPanel::Browsing);
    let header = list_section_header(text, count, browsing);

    let region: Element<'a, Message> = match panel {
        ListPanel::Browsing => list_region(rows, text.empty, true),
        ListPanel::Form { title, body } => container(list_item_form(title, body, frame))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(iced::Padding {
                right: space::LG,
                ..iced::Padding::ZERO
            })
            .into(),
        ListPanel::Confirm { label } => Column::with_children(vec![
            container(remove_confirm_banner(&label))
                .width(Length::Fill)
                .padding(iced::Padding {
                    right: space::LG,
                    ..iced::Padding::ZERO
                })
                .into(),
            list_region(rows, text.empty, false),
        ])
        .spacing(space::SM)
        .height(Length::Fill)
        .into(),
    };

    Column::with_children(vec![header, region])
        .spacing(space::SM)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// The header: heading, count pill, spacer, `Add ...` button (disabled while
/// a form or confirmation is open).
fn list_section_header(
    text: ListSectionText,
    count: usize,
    enabled: bool,
) -> Element<'static, Message> {
    let mut cells: Vec<Element<'static, Message>> = vec![section_heading(text.heading)];
    if let Some(pill) = count_badge(count) {
        cells.push(pill);
    }
    cells.push(Space::new().width(Length::Fill).into());
    cells.push(
        labelled_button(
            ButtonVariant::Secondary,
            text.add_label,
            msg(OptionsDialogMessage::BeginAdd),
            OPTIONS_ADD_ITEM_BUTTON_ID,
            text.add_tooltip,
            enabled,
        )
        .into(),
    );
    container(
        Row::with_children(cells)
            .spacing(space::SM)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(iced::Padding {
        right: space::LG,
        ..iced::Padding::ZERO
    })
    .into()
}

/// The scrollable row list, or the explicit empty-state placeholder.
fn list_region(
    rows: Vec<ListRowSpec>,
    empty: &'static str,
    actions_enabled: bool,
) -> Element<'static, Message> {
    if rows.is_empty() {
        return container(list_empty_state(empty))
            .width(Length::Fill)
            .padding(iced::Padding {
                right: space::LG,
                ..iced::Padding::ZERO
            })
            .into();
    }
    let rows = rows
        .into_iter()
        .map(|row| list_entry_row(row, actions_enabled))
        .collect::<Vec<_>>();
    scrollable_pane(Column::with_children(rows).spacing(space::XS).into())
}

/// The empty-state placeholder (never an empty container).
fn list_empty_state(empty: &'static str) -> Element<'static, Message> {
    container(rung(
        empty,
        typography::BODY,
        Palette::fastmd_dark().text_muted,
    ))
    .width(Length::Fill)
    .padding(space::XL)
    .align_x(Alignment::Center)
    .style(panel_style(Palette::fastmd_dark().border))
    .into()
}

/// One list row: title (+ chip), safe subtitle, `Edit` and `Remove`.
#[must_use]
pub fn list_entry_row(row: ListRowSpec, actions_enabled: bool) -> Element<'static, Message> {
    let palette = Palette::fastmd_dark();
    let mut title_cells: Vec<Element<'static, Message>> = vec![
        rung_weighted(
            row.title,
            *list_tile::TITLE_RUNG,
            palette.text_strong,
            typography::Weight::SemiBold,
        )
        .into(),
    ];
    if let Some(chip) = row.chip {
        title_cells.push(status_chip(chip));
    }
    let text_column = Column::with_children(vec![
        Row::with_children(title_cells)
            .spacing(space::XS)
            .align_y(Alignment::Center)
            .into(),
        rung(row.subtitle, *list_tile::SUBTITLE_RUNG, palette.text_muted).into(),
    ])
    .spacing(list_tile::TITLE_SUBTITLE_GAP)
    .width(Length::Fill);

    let edit = labelled_button(
        ButtonVariant::Secondary,
        strings::OPTIONS_EDIT_ITEM_BUTTON,
        row.on_edit,
        row.edit_id,
        strings::OPTIONS_EDIT_ITEM_TOOLTIP,
        actions_enabled,
    )
    .compact();
    let remove = labelled_button(
        ButtonVariant::Danger,
        strings::OPTIONS_REMOVE_ITEM_BUTTON,
        row.on_remove,
        row.remove_id,
        strings::OPTIONS_REMOVE_ITEM_TOOLTIP,
        actions_enabled,
    )
    .compact();

    container(
        Row::with_children(vec![
            text_column.into(),
            Row::with_children(vec![edit.into(), remove.into()])
                .spacing(space::XS)
                .align_y(Alignment::Center)
                .into(),
        ])
        .spacing(space::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Shrink)
    .padding(iced::Padding::from([
        list_tile::PADDING_VERTICAL,
        list_tile::PADDING_HORIZONTAL,
    ]))
    .align_y(Alignment::Center)
    .style(panel_style(palette.border))
    .into()
}

/// The shared Add / Edit form wrapper: title, divider, fields, and the
/// `Cancel` / `Save Item` action row.
#[must_use]
pub fn list_item_form<'a>(
    title: &'static str,
    fields: Element<'a, Message>,
    frame: ModalFrame,
) -> Element<'a, Message> {
    let actions = Row::with_children(vec![
        Space::new().width(Length::Fill).into(),
        labelled_button(
            ButtonVariant::Ghost,
            strings::CANCEL_BUTTON,
            msg(OptionsDialogMessage::CancelListAction),
            OPTIONS_ITEM_CANCEL_BUTTON_ID,
            strings::OPTIONS_ITEM_CANCEL_TOOLTIP,
            true,
        )
        .into(),
        labelled_button(
            ButtonVariant::Primary,
            strings::OPTIONS_SAVE_ITEM_BUTTON,
            msg(OptionsDialogMessage::CommitListItem),
            OPTIONS_ITEM_SAVE_BUTTON_ID,
            strings::OPTIONS_SAVE_ITEM_TOOLTIP,
            true,
        )
        .into(),
    ])
    .spacing(space::SM)
    .align_y(Alignment::Center);

    container(
        Column::with_children(vec![
            rung_weighted(
                title,
                typography::BODY,
                Palette::fastmd_dark().text_strong,
                typography::Weight::SemiBold,
            )
            .into(),
            modal_divider(frame).into(),
            scrollable_pane(fields),
            modal_divider(frame).into(),
            actions.into(),
        ])
        .spacing(space::XS)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(iced::Padding::from([space::SM, space::MD]))
    .style(panel_style(Palette::fastmd_dark().border_strong))
    .into()
}

/// The inline remove-confirmation banner shown above the (inert) row list.
#[must_use]
pub fn remove_confirm_banner(label: &str) -> Element<'static, Message> {
    let palette = Palette::fastmd_dark();
    let danger = Palette::pro().status_danger_text;
    container(
        Row::with_children(vec![
            container(rung(
                strings::format_options_remove_confirm(label),
                typography::BODY,
                palette.text_strong,
            ))
            .width(Length::Fill)
            .into(),
            labelled_button(
                ButtonVariant::Ghost,
                strings::CANCEL_BUTTON,
                msg(OptionsDialogMessage::CancelListAction),
                OPTIONS_CONFIRM_CANCEL_BUTTON_ID,
                strings::OPTIONS_ITEM_CANCEL_TOOLTIP,
                true,
            )
            .into(),
            labelled_button(
                ButtonVariant::Danger,
                strings::OPTIONS_CONFIRM_REMOVE_BUTTON,
                msg(OptionsDialogMessage::ConfirmRemoveItem),
                OPTIONS_CONFIRM_REMOVE_BUTTON_ID,
                strings::OPTIONS_CONFIRM_REMOVE_TOOLTIP,
                true,
            )
            .into(),
        ])
        .spacing(space::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(space::MD)
    .style(panel_style(danger))
    .into()
}

// ---------------------------------------------------------------------------
// Per-list specs
// ---------------------------------------------------------------------------

/// Spec of the Models section.
fn models_section(view_model: &OptionsDialogViewModel, frame: ModalFrame) -> Element<'_, Message> {
    let draft = &view_model.draft;
    let rows = draft
        .sorted_model_names()
        .into_iter()
        .enumerate()
        .filter_map(|(index, name)| {
            let cfg = draft.models.get(name)?;
            Some(ListRowSpec {
                title: name.to_string(),
                subtitle: OptionsDraft::format_model_summary(cfg),
                chip: None,
                on_edit: msg(OptionsDialogMessage::BeginEditModel(name.to_string())),
                on_remove: msg(OptionsDialogMessage::BeginRemoveModel(name.to_string())),
                edit_id: row_edit_id(SLUG_MODELS, index),
                remove_id: row_remove_id(SLUG_MODELS, index),
            })
        })
        .collect();
    let errors = draft.item_errors.as_slice();
    let revealed = view_model.secret_revealed;
    render_list_section(
        ListSectionSpec {
            text: ListSectionText {
                heading: strings::OPTIONS_SECTION_MODELS,
                add_label: strings::OPTIONS_ADD_MODEL,
                add_tooltip: strings::OPTIONS_ADD_MODEL_TOOLTIP,
                empty: strings::OPTIONS_MODELS_EMPTY,
            },
            count: draft.models.len(),
            rows,
            panel: list_panel(
                &draft.models_mode,
                strings::OPTIONS_ADD_MODEL,
                strings::OPTIONS_EDIT_MODEL,
                |model| model_form_fields(model, errors, revealed),
            ),
        },
        frame,
    )
}

/// Spec of the JMAP section.
fn jmap_section(view_model: &OptionsDialogViewModel, frame: ModalFrame) -> Element<'_, Message> {
    let draft = &view_model.draft;
    let rows = draft
        .sorted_jmap_names()
        .into_iter()
        .enumerate()
        .filter_map(|(index, name)| {
            let client = draft.jmap_clients.get(name)?;
            Some(ListRowSpec {
                title: name.to_string(),
                subtitle: OptionsDraft::format_jmap_summary(client),
                chip: None,
                on_edit: msg(OptionsDialogMessage::BeginEditJmap(name.to_string())),
                on_remove: msg(OptionsDialogMessage::BeginRemoveJmap(name.to_string())),
                edit_id: row_edit_id(SLUG_JMAP, index),
                remove_id: row_remove_id(SLUG_JMAP, index),
            })
        })
        .collect();
    let errors = draft.item_errors.as_slice();
    let revealed = view_model.secret_revealed;
    render_list_section(
        ListSectionSpec {
            text: ListSectionText {
                heading: strings::OPTIONS_SECTION_JMAP,
                add_label: strings::OPTIONS_ADD_JMAP,
                add_tooltip: strings::OPTIONS_ADD_JMAP_TOOLTIP,
                empty: strings::OPTIONS_JMAP_EMPTY,
            },
            count: draft.jmap_clients.len(),
            rows,
            panel: list_panel(
                &draft.jmap_mode,
                strings::OPTIONS_ADD_JMAP,
                strings::OPTIONS_EDIT_JMAP,
                |client| jmap_form_fields(client, errors, revealed),
            ),
        },
        frame,
    )
}

/// Spec of the CalDAV section.
fn caldav_section(view_model: &OptionsDialogViewModel, frame: ModalFrame) -> Element<'_, Message> {
    let draft = &view_model.draft;
    let rows = draft
        .sorted_caldav_names()
        .into_iter()
        .enumerate()
        .filter_map(|(index, name)| {
            let client = draft.caldav_clients.get(name)?;
            Some(ListRowSpec {
                title: name.to_string(),
                subtitle: OptionsDraft::format_caldav_summary(client),
                chip: None,
                on_edit: msg(OptionsDialogMessage::BeginEditCalDav(name.to_string())),
                on_remove: msg(OptionsDialogMessage::BeginRemoveCalDav(name.to_string())),
                edit_id: row_edit_id(SLUG_CALDAV, index),
                remove_id: row_remove_id(SLUG_CALDAV, index),
            })
        })
        .collect();
    let errors = draft.item_errors.as_slice();
    let revealed = view_model.secret_revealed;
    render_list_section(
        ListSectionSpec {
            text: ListSectionText {
                heading: strings::OPTIONS_SECTION_CALDAV,
                add_label: strings::OPTIONS_ADD_CALDAV,
                add_tooltip: strings::OPTIONS_ADD_CALDAV_TOOLTIP,
                empty: strings::OPTIONS_CALDAV_EMPTY,
            },
            count: draft.caldav_clients.len(),
            rows,
            panel: list_panel(
                &draft.caldav_mode,
                strings::OPTIONS_ADD_CALDAV,
                strings::OPTIONS_EDIT_CALDAV,
                |client| caldav_form_fields(client, errors, revealed),
            ),
        },
        frame,
    )
}

/// Spec of the Libraries section.
fn libraries_section(
    view_model: &OptionsDialogViewModel,
    frame: ModalFrame,
) -> Element<'_, Message> {
    let draft = &view_model.draft;
    let rows = draft
        .content_libraries
        .iter()
        .enumerate()
        .map(|(index, lib)| ListRowSpec {
            title: lib.name.clone(),
            subtitle: OptionsDraft::format_library_summary(lib),
            chip: lib
                .readonly
                .then_some(strings::OPTIONS_LIBRARY_READONLY_BADGE),
            on_edit: msg(OptionsDialogMessage::BeginEditLibrary(index)),
            on_remove: msg(OptionsDialogMessage::BeginRemoveLibrary(index)),
            edit_id: row_edit_id(SLUG_LIBRARIES, index),
            remove_id: row_remove_id(SLUG_LIBRARIES, index),
        })
        .collect();
    let errors = draft.item_errors.as_slice();
    render_list_section(
        ListSectionSpec {
            text: ListSectionText {
                heading: strings::OPTIONS_SECTION_LIBRARIES,
                add_label: strings::OPTIONS_ADD_LIBRARY,
                add_tooltip: strings::OPTIONS_ADD_LIBRARY_TOOLTIP,
                empty: strings::OPTIONS_LIBRARIES_EMPTY,
            },
            count: draft.content_libraries.len(),
            rows,
            panel: list_panel(
                &draft.libraries_mode,
                strings::OPTIONS_ADD_LIBRARY,
                strings::OPTIONS_EDIT_LIBRARY,
                |lib| library_form_fields(lib, errors),
            ),
        },
        frame,
    )
}

/// A column of form fields on the compact form-row spacing rung.
fn form_column(fields: Vec<Element<'_, Message>>) -> Element<'_, Message> {
    Column::with_children(fields)
        .spacing(space::XS)
        .width(Length::Fill)
        .into()
}

/// Two form fields placed side by side with proportional widths so multi-field
/// item forms fit cleanly inside the modal viewport without clipping below the
/// fold.
fn field_pair<'a>(
    left: Element<'a, Message>,
    left_portion: u16,
    right: Element<'a, Message>,
    right_portion: u16,
) -> Element<'a, Message> {
    Row::with_children(vec![
        container(left)
            .width(Length::FillPortion(left_portion))
            .into(),
        container(right)
            .width(Length::FillPortion(right_portion))
            .into(),
    ])
    .spacing(space::MD)
    .width(Length::Fill)
    .into()
}

/// The shared name field.
fn name_field<'a>(
    label: &'static str,
    placeholder: &'static str,
    field_id: OptionsField,
    value: &str,
    errors: &[FieldError],
) -> Element<'a, Message> {
    text_field(
        TextFieldSpec {
            label,
            placeholder,
            helper: None,
            required: true,
            focus_id: OPTIONS_FIELD_NAME_ID,
            field: field_id,
            on_input: OptionsDialogMessage::ItemNameChanged,
        },
        value,
        errors,
    )
}

/// The shared URL field.
fn url_field<'a>(
    label: &'static str,
    placeholder: &'static str,
    field_id: OptionsField,
    value: &str,
    errors: &[FieldError],
) -> Element<'a, Message> {
    text_field(
        TextFieldSpec {
            label,
            placeholder,
            helper: None,
            required: true,
            focus_id: OPTIONS_FIELD_URL_ID,
            field: field_id,
            on_input: OptionsDialogMessage::ItemUrlChanged,
        },
        value,
        errors,
    )
}

/// The Model Add / Edit field column.
fn model_form_fields<'a>(
    model: &'a ModelDraft,
    errors: &[FieldError],
    revealed: bool,
) -> Element<'a, Message> {
    let use_case_error = first_error_for(errors, OptionsField::ModelUseCase);
    let use_cases_controls = Row::with_children(vec![
        checkbox(
            strings::OPTIONS_USE_CASE_CHAT_LABEL,
            model.use_case_chat,
            OPTIONS_FIELD_USE_CASE_CHAT_ID,
            OptionsDialogMessage::ItemUseCaseChatToggled,
        ),
        checkbox(
            strings::OPTIONS_USE_CASE_EMBEDDINGS_LABEL,
            model.use_case_embeddings,
            OPTIONS_FIELD_USE_CASE_EMBEDDINGS_ID,
            OptionsDialogMessage::ItemUseCaseEmbeddingsToggled,
        ),
        checkbox(
            strings::OPTIONS_USE_CASE_VISION_LABEL,
            model.use_case_vision,
            OPTIONS_FIELD_USE_CASE_VISION_ID,
            OptionsDialogMessage::ItemUseCaseVisionToggled,
        ),
    ])
    .spacing(space::MD)
    .align_y(Alignment::Center);

    let palette = Palette::pro();
    let use_case_header =
        form_field::resolve_header(strings::OPTIONS_MODEL_USE_CASES_LABEL, true, None, &palette);
    let mut header_cells: Vec<Element<'a, Message>> = vec![
        rung(
            use_case_header.label,
            typography::UI_COMPACT,
            use_case_header.label_colour,
        )
        .into(),
    ];
    if let Some(mark) = use_case_header.marker {
        header_cells.push(rung(mark, typography::UI_COMPACT, use_case_header.marker_colour).into());
    }
    let mut use_case_band: Vec<Element<'a, Message>> = vec![
        Row::with_children(header_cells)
            .spacing(space::XXS)
            .align_y(Alignment::Center)
            .into(),
        use_cases_controls.into(),
    ];
    if let Some(err) = use_case_error {
        use_case_band.push(rung(err, typography::CAPTION, Palette::fastmd_dark().error).into());
    } else if !model.extra_use_cases.is_empty() {
        use_case_band.push(
            rung(
                strings::format_options_extra_use_cases(&model.extra_use_cases),
                typography::CAPTION,
                Palette::fastmd_dark().text_muted,
            )
            .into(),
        );
    }

    form_column(vec![
        field_pair(
            name_field(
                strings::OPTIONS_MODEL_NAME_LABEL,
                strings::OPTIONS_MODEL_NAME_PLACEHOLDER,
                OptionsField::ModelName,
                &model.name,
                errors,
            ),
            2,
            text_field(
                TextFieldSpec {
                    label: strings::OPTIONS_MODEL_ID_LABEL,
                    placeholder: strings::OPTIONS_MODEL_ID_PLACEHOLDER,
                    helper: None,
                    required: true,
                    focus_id: OPTIONS_FIELD_MODEL_ID,
                    field: OptionsField::ModelId,
                    on_input: OptionsDialogMessage::ItemModelIdChanged,
                },
                &model.model,
                errors,
            ),
            3,
        ),
        field_pair(
            url_field(
                strings::OPTIONS_MODEL_API_URL_LABEL,
                strings::OPTIONS_MODEL_API_URL_PLACEHOLDER,
                OptionsField::ModelApiUrl,
                &model.api_url,
                errors,
            ),
            3,
            text_field(
                TextFieldSpec {
                    label: strings::OPTIONS_MODEL_COST_LABEL,
                    placeholder: strings::OPTIONS_MODEL_COST_PLACEHOLDER,
                    helper: None,
                    required: false,
                    focus_id: OPTIONS_FIELD_COST_ID,
                    field: OptionsField::ModelCost,
                    on_input: OptionsDialogMessage::ItemCostChanged,
                },
                &model.cost_input,
                errors,
            ),
            1,
        ),
        secret_field(
            strings::OPTIONS_MODEL_API_KEY_LABEL,
            strings::OPTIONS_MODEL_API_KEY_PLACEHOLDER,
            false,
            &model.api_key,
            revealed,
            None,
        ),
        Column::with_children(use_case_band)
            .spacing(form_field::BAND_GAP)
            .width(Length::Fill)
            .into(),
    ])
}

/// The JMAP Add / Edit field column.
fn jmap_form_fields<'a>(
    client: &'a JmapClientDraft,
    errors: &[FieldError],
    revealed: bool,
) -> Element<'a, Message> {
    form_column(vec![
        name_field(
            strings::OPTIONS_ACCOUNT_NAME_LABEL,
            strings::OPTIONS_JMAP_NAME_PLACEHOLDER,
            OptionsField::JmapName,
            &client.name,
            errors,
        ),
        url_field(
            strings::OPTIONS_SERVER_URL_LABEL,
            strings::OPTIONS_JMAP_URL_PLACEHOLDER,
            OptionsField::JmapUrl,
            &client.url,
            errors,
        ),
        secret_field(
            strings::OPTIONS_JMAP_TOKEN_LABEL,
            strings::OPTIONS_JMAP_TOKEN_PLACEHOLDER,
            true,
            &client.token,
            revealed,
            first_error_for(errors, OptionsField::JmapToken),
        ),
    ])
}

/// The CalDAV Add / Edit field column.
fn caldav_form_fields<'a>(
    client: &'a CalDavClientDraft,
    errors: &[FieldError],
    revealed: bool,
) -> Element<'a, Message> {
    form_column(vec![
        field_pair(
            name_field(
                strings::OPTIONS_ACCOUNT_NAME_LABEL,
                strings::OPTIONS_CALDAV_NAME_PLACEHOLDER,
                OptionsField::CalDavName,
                &client.name,
                errors,
            ),
            1,
            text_field(
                TextFieldSpec {
                    label: strings::OPTIONS_CALDAV_USERNAME_LABEL,
                    placeholder: strings::OPTIONS_CALDAV_USERNAME_PLACEHOLDER,
                    helper: None,
                    required: true,
                    focus_id: OPTIONS_FIELD_USERNAME_ID,
                    field: OptionsField::CalDavUsername,
                    on_input: OptionsDialogMessage::ItemUsernameChanged,
                },
                &client.username,
                errors,
            ),
            1,
        ),
        url_field(
            strings::OPTIONS_SERVER_URL_LABEL,
            strings::OPTIONS_CALDAV_URL_PLACEHOLDER,
            OptionsField::CalDavUrl,
            &client.url,
            errors,
        ),
        secret_field(
            strings::OPTIONS_CALDAV_PASSWORD_LABEL,
            strings::OPTIONS_CALDAV_PASSWORD_PLACEHOLDER,
            true,
            &client.password,
            revealed,
            first_error_for(errors, OptionsField::CalDavPassword),
        ),
    ])
}

/// The Library Add / Edit field column.
fn library_form_fields<'a>(
    lib: &'a ContentLibraryDraft,
    errors: &[FieldError],
) -> Element<'a, Message> {
    form_column(vec![
        field_pair(
            name_field(
                strings::OPTIONS_LIBRARY_NAME_LABEL,
                strings::OPTIONS_LIBRARY_NAME_PLACEHOLDER,
                OptionsField::LibraryName,
                &lib.name,
                errors,
            ),
            2,
            text_field(
                TextFieldSpec {
                    label: strings::OPTIONS_LIBRARY_ROOT_FOLDER_LABEL,
                    placeholder: strings::OPTIONS_LIBRARY_ROOT_FOLDER_PLACEHOLDER,
                    helper: None,
                    required: true,
                    focus_id: OPTIONS_FIELD_ROOT_FOLDER_ID,
                    field: OptionsField::LibraryRootFolder,
                    on_input: OptionsDialogMessage::ItemRootFolderChanged,
                },
                &lib.root_folder,
                errors,
            ),
            3,
        ),
        field_pair(
            text_field(
                TextFieldSpec {
                    label: strings::OPTIONS_LIBRARY_KIND_LABEL,
                    placeholder: strings::OPTIONS_LIBRARY_KIND_PLACEHOLDER,
                    helper: Some(strings::OPTIONS_LIBRARY_KIND_HELPER),
                    required: true,
                    focus_id: OPTIONS_FIELD_KIND_ID,
                    field: OptionsField::LibraryKind,
                    on_input: OptionsDialogMessage::ItemKindChanged,
                },
                &lib.kind,
                errors,
            ),
            2,
            text_field(
                TextFieldSpec {
                    label: strings::OPTIONS_LIBRARY_PRIORITY_LABEL,
                    placeholder: strings::OPTIONS_LIBRARY_PRIORITY_PLACEHOLDER,
                    helper: Some(strings::OPTIONS_LIBRARY_PRIORITY_HELPER),
                    required: true,
                    focus_id: OPTIONS_FIELD_PRIORITY_ID,
                    field: OptionsField::LibraryPriority,
                    on_input: OptionsDialogMessage::ItemPriorityChanged,
                },
                &lib.priority_input,
                errors,
            ),
            1,
        ),
        field(
            strings::OPTIONS_LIBRARY_READONLY_SECTION_LABEL,
            false,
            None,
            None,
            None,
            checkbox(
                strings::OPTIONS_LIBRARY_READONLY_LABEL,
                lib.readonly,
                OPTIONS_FIELD_READONLY_ID,
                OptionsDialogMessage::ItemReadonlyToggled,
            ),
        ),
    ])
}
