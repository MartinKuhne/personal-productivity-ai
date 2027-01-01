//! Shared read-only text selection and single-line prompt clipboard helpers.
//!
//! This bounded subsystem provides:
//!
//! - [`crate::ui_iced::selectable_text::model`] — pure text-selection model,
//!   UTF-8-safe word/line bounds, multi-block extraction, single-line paste
//!   normalization, and grapheme-safe prompt slicing/splicing.
//! - [`crate::ui_iced::selectable_text::widget`] — zero-message live selection
//!   store ([`crate::ui_iced::selectable_text::SelectionStore`]), selectable
//!   rich/plain text widgets
//!   ([`crate::ui_iced::selectable_text::SelectableRich`],
//!   [`crate::ui_iced::selectable_text::SelectableText`]), and surface
//!   coordinator ([`crate::ui_iced::selectable_text::SelectableScope`]).
//! - [`crate::ui_iced::selectable_text::prompt_clipboard`] —
//!   [`crate::ui_iced::selectable_text::NormalizedClipboard`] decorator and
//!   [`crate::ui_iced::selectable_text::PromptInputWrapper`] for single-line
//!   prompt paste normalization and right-click context-menu state capture.

#[cfg(test)]
mod integration_tests;

pub mod model;
pub mod prompt_clipboard;
pub mod widget;

pub use model::{
    BlockSeparator, SelectionSurfaceId, TextBlockId, TextPosition, TextSelection,
    ceil_char_boundary, extract_selected_text, floor_char_boundary, grapheme_count, line_bounds_at,
    normalize_single_line_paste, remove_grapheme_range, slice_graphemes, splice_grapheme_range,
    word_bounds_at,
};
pub use prompt_clipboard::{NormalizedClipboard, PromptInputWrapper, prompt_input_wrapper};
pub use widget::{
    DRAG_THRESHOLD_PX, SelectableRich, SelectableScope, SelectableText, SelectionStore,
    selectable_rich, selectable_scope, selectable_text,
};
