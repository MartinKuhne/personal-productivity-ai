//! Shared read-only text selection and single-line prompt clipboard helpers.
//!
//! This bounded subsystem provides:
//!
//! - [`model`] — pure text-selection model, UTF-8-safe word/line bounds,
//!   multi-block extraction, single-line paste normalization, and
//!   grapheme-safe prompt slicing/splicing.
//! - [`widget`] — zero-message live selection store ([`SelectionStore`]),
//!   selectable rich/plain text widgets ([`SelectableRich`],
//!   [`SelectableText`]), and surface coordinator ([`SelectableScope`]).
//! - [`prompt_clipboard`] — [`NormalizedClipboard`] decorator and
//!   [`PromptInputWrapper`] for single-line prompt paste normalization and
//!   right-click context-menu state capture.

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
