//! Pure data model and text algorithms for read-only selection and prompt clipboard edits.
//!
//! Unit tests live in the sibling `model_tests.rs` sidecar.

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;

use iced::widget::text_input::Value;

/// Logical UI surface that owns a read-only text selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectionSurfaceId {
    /// Center Markdown document viewer.
    MarkdownViewer,
    /// Agent conversation transcript.
    AgentTranscript,
    /// Agent context / auxiliary read-only surface.
    AgentContext,
}

/// Stable identifier for a selectable text block within a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TextBlockId(pub usize);

/// Delimiter inserted between consecutive selected blocks when copying text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockSeparator {
    /// Paragraph break (`"\n\n"`).
    Paragraph,
    /// Single newline (`"\n"`).
    Line,
    /// Horizontal tab (`"\t"`).
    Tab,
}

impl BlockSeparator {
    /// Returns the literal delimiter string for this separator.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Paragraph => "\n\n",
            Self::Line => "\n",
            Self::Tab => "\t",
        }
    }
}

/// Byte-accurate position inside a specific selectable text block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TextPosition {
    /// Block containing this position.
    pub block: TextBlockId,
    /// UTF-8 byte offset within the block's text.
    pub byte_offset: usize,
}

impl TextPosition {
    /// Creates a new text position.
    #[must_use]
    pub const fn new(block: TextBlockId, byte_offset: usize) -> Self {
        Self { block, byte_offset }
    }
}

/// Active anchor-to-focus text selection spanning one or more blocks on one surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSelection {
    /// Surface that owns this selection.
    pub surface: SelectionSurfaceId,
    /// Position where the selection gesture started.
    pub anchor: TextPosition,
    /// Current active end of the selection gesture.
    pub focus: TextPosition,
}

impl TextSelection {
    /// Creates a new selection on `surface` between `anchor` and `focus`.
    #[must_use]
    pub const fn new(
        surface: SelectionSurfaceId,
        anchor: TextPosition,
        focus: TextPosition,
    ) -> Self {
        Self {
            surface,
            anchor,
            focus,
        }
    }

    /// Returns `(start, end)` ordered so `start <= end`.
    #[must_use]
    pub fn ordered(&self) -> (TextPosition, TextPosition) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    /// Returns `true` when `anchor` and `focus` coincide.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }

    /// Returns the clamped `(start_byte, end_byte)` range within `block`, or `None` if outside or empty.
    #[must_use]
    pub fn block_range(&self, block: TextBlockId, block_len: usize) -> Option<(usize, usize)> {
        if self.is_empty() {
            return None;
        }
        let (start, end) = self.ordered();
        if block < start.block || block > end.block {
            return None;
        }
        let lo = if block == start.block {
            start.byte_offset.min(block_len)
        } else {
            0
        };
        let hi = if block == end.block {
            end.byte_offset.min(block_len)
        } else {
            block_len
        };
        (lo < hi).then_some((lo, hi))
    }
}

/// Clamps `index` downward to the nearest valid UTF-8 char boundary in `text`.
#[must_use]
pub fn floor_char_boundary(text: &str, index: usize) -> usize {
    let mut idx = index.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Clamps `index` upward to the nearest valid UTF-8 char boundary in `text`.
#[must_use]
pub fn ceil_char_boundary(text: &str, index: usize) -> usize {
    let mut idx = index.min(text.len());
    while idx < text.len() && !text.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

/// Character classification used by [`word_bounds_at`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Whitespace,
    Punctuation,
}

fn classify_char(ch: char) -> CharClass {
    if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else if ch.is_whitespace() {
        CharClass::Whitespace
    } else {
        CharClass::Punctuation
    }
}

/// Returns the UTF-8-safe `(start, end)` byte range of the word, whitespace, or punctuation run at `byte_offset`.
#[must_use]
pub fn word_bounds_at(text: &str, byte_offset: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }

    let clamped = floor_char_boundary(text, byte_offset);
    let target_idx = if clamped < text.len() {
        clamped
    } else {
        text.char_indices().next_back().map_or(0, |(idx, _)| idx)
    };
    let Some(target_char) = text[target_idx..].chars().next() else {
        return (0, 0);
    };
    let target_class = classify_char(target_char);

    let mut start = target_idx;
    for (idx, ch) in text[..target_idx].char_indices().rev() {
        if classify_char(ch) == target_class {
            start = idx;
        } else {
            break;
        }
    }

    let mut end = target_idx + target_char.len_utf8();
    for (rel_idx, ch) in text[end..].char_indices() {
        if classify_char(ch) == target_class {
            end = target_idx + target_char.len_utf8() + rel_idx + ch.len_utf8();
        } else {
            break;
        }
    }

    (start, end)
}

/// Returns the UTF-8-safe `(start, end)` byte range of the `\n`-delimited line containing `byte_offset`.
#[must_use]
pub fn line_bounds_at(text: &str, byte_offset: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }
    let clamped = floor_char_boundary(text, byte_offset);
    let start = text[..clamped].rfind('\n').map_or(0, |idx| idx + 1);
    let end = text[clamped..]
        .find('\n')
        .map_or(text.len(), |rel| clamped + rel);
    (start, end)
}

/// Extracts the plain text covered by `selection` from ordered `(id, text, separator)` blocks.
#[must_use]
pub fn extract_selected_text(
    blocks: &[(TextBlockId, &str, BlockSeparator)],
    selection: &TextSelection,
) -> String {
    if selection.is_empty() {
        return String::new();
    }

    let (start, end) = selection.ordered();
    let mut out = String::new();
    let mut pending_sep: Option<BlockSeparator> = None;
    let mut has_emitted_block = false;

    for &(block_id, text, separator) in blocks {
        if block_id < start.block || block_id > end.block {
            continue;
        }
        let is_interior = block_id > start.block && block_id < end.block;
        let slice = match selection.block_range(block_id, text.len()) {
            Some((lo, hi)) => {
                let lo = floor_char_boundary(text, lo);
                let hi = ceil_char_boundary(text, hi);
                if lo < hi { &text[lo..hi] } else { "" }
            }
            None if is_interior => "",
            None => continue,
        };

        if slice.is_empty() && !is_interior {
            continue;
        }

        if has_emitted_block && let Some(sep) = pending_sep {
            out.push_str(sep.as_str());
        }
        out.push_str(slice);
        has_emitted_block = true;
        pending_sep = Some(separator);
    }

    out
}

/// Normalizes text pasted into a single-line input by collapsing `\r\n`, `\n`, `\r`, and `\t` runs to a single space and stripping other control characters.
#[must_use]
pub fn normalize_single_line_paste(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_break_run = false;

    for ch in raw.chars() {
        match ch {
            '\r' | '\n' | '\t' => {
                if !in_break_run {
                    out.push(' ');
                    in_break_run = true;
                }
            }
            c if c.is_control() => {}
            c => {
                out.push(c);
                in_break_run = false;
            }
        }
    }

    out
}

/// Returns the number of extended grapheme clusters in `text`, matching `iced::widget::text_input::Value`.
#[must_use]
pub fn grapheme_count(text: &str) -> usize {
    Value::new(text).len()
}

/// Returns the substring covering grapheme range `[start, end)` using `iced::widget::text_input::Value` indexing.
#[must_use]
pub fn slice_graphemes(text: &str, start: usize, end: usize) -> String {
    let value = Value::new(text);
    let len = value.len();
    let lo = start.min(end).min(len);
    let hi = start.max(end).min(len);
    if lo == hi {
        return String::new();
    }
    value.select(lo, hi).to_string()
}

/// Removes grapheme range `[start, end)` from `text` using `iced::widget::text_input::Value` indexing.
#[must_use]
pub fn remove_grapheme_range(text: &str, start: usize, end: usize) -> String {
    let mut value = Value::new(text);
    let len = value.len();
    let lo = start.min(end).min(len);
    let hi = start.max(end).min(len);
    if lo < hi {
        value.remove_many(lo, hi);
    }
    value.to_string()
}

/// Replaces grapheme range `[start, end)` in `text` with `replacement` using `iced::widget::text_input::Value` indexing.
#[must_use]
pub fn splice_grapheme_range(text: &str, start: usize, end: usize, replacement: &str) -> String {
    let mut value = Value::new(text);
    let len = value.len();
    let lo = start.min(end).min(len);
    let hi = start.max(end).min(len);
    if lo < hi {
        value.remove_many(lo, hi);
    }
    if !replacement.is_empty() {
        value.insert_many(lo, Value::new(replacement));
    }
    value.to_string()
}
