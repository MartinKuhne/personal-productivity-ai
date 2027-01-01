//! Unit tests for [`super`] — pure selection model and text algorithms.

use super::*;

fn pos(block: usize, byte_offset: usize) -> TextPosition {
    TextPosition::new(TextBlockId(block), byte_offset)
}

#[test]
fn test_block_separator_literals() {
    assert_eq!(BlockSeparator::Paragraph.as_str(), "\n\n");
    assert_eq!(BlockSeparator::Line.as_str(), "\n");
    assert_eq!(BlockSeparator::Tab.as_str(), "\t");
}

#[test]
fn test_selection_ordered_is_empty_and_block_range() {
    let empty = TextSelection::new(SelectionSurfaceId::MarkdownViewer, pos(1, 3), pos(1, 3));
    assert!(empty.is_empty());
    assert_eq!(empty.block_range(TextBlockId(1), 10), None);

    let forward = TextSelection::new(SelectionSurfaceId::MarkdownViewer, pos(1, 2), pos(3, 5));
    let reversed = TextSelection::new(SelectionSurfaceId::MarkdownViewer, pos(3, 5), pos(1, 2));
    assert_eq!(forward.ordered(), (pos(1, 2), pos(3, 5)));
    assert_eq!(reversed.ordered(), (pos(1, 2), pos(3, 5)));

    assert_eq!(reversed.block_range(TextBlockId(0), 10), None);
    assert_eq!(reversed.block_range(TextBlockId(1), 10), Some((2, 10)));
    assert_eq!(reversed.block_range(TextBlockId(2), 7), Some((0, 7)));
    assert_eq!(reversed.block_range(TextBlockId(3), 10), Some((0, 5)));
    assert_eq!(reversed.block_range(TextBlockId(4), 10), None);

    // Out-of-bounds offsets clamp to block length.
    let clamped = TextSelection::new(SelectionSurfaceId::AgentTranscript, pos(1, 99), pos(2, 50));
    assert_eq!(clamped.block_range(TextBlockId(1), 4), None);
    assert_eq!(clamped.block_range(TextBlockId(2), 6), Some((0, 6)));
}

#[test]
fn test_word_bounds_at_utf8_and_classes() {
    assert_eq!(word_bounds_at("", 0), (0, 0));

    let s = "hello_world,   café!";
    // Inside word with underscore.
    assert_eq!(
        &s[word_bounds_at(s, 3).0..word_bounds_at(s, 3).1],
        "hello_world"
    );
    // Punctuation run.
    let comma = s.find(',').unwrap();
    assert_eq!(
        &s[word_bounds_at(s, comma).0..word_bounds_at(s, comma).1],
        ","
    );
    // Whitespace run.
    let ws = s.find(' ').unwrap();
    assert_eq!(
        &s[word_bounds_at(s, ws + 1).0..word_bounds_at(s, ws + 1).1],
        "   "
    );
    // Multi-byte UTF-8 word; pass mid-codepoint offset.
    let e_acute = s.find('é').unwrap();
    assert_eq!(
        &s[word_bounds_at(s, e_acute + 1).0..word_bounds_at(s, e_acute + 1).1],
        "café"
    );
    // Past end selects last character class.
    assert_eq!(&s[word_bounds_at(s, 999).0..word_bounds_at(s, 999).1], "!");
}

#[test]
fn test_line_bounds_at_multiline_and_utf8() {
    assert_eq!(line_bounds_at("", 0), (0, 0));

    let text = "first line\ncafé résumé\nlast";
    assert_eq!(
        &text[line_bounds_at(text, 2).0..line_bounds_at(text, 2).1],
        "first line"
    );
    let mid = text.find('é').unwrap();
    assert_eq!(
        &text[line_bounds_at(text, mid + 1).0..line_bounds_at(text, mid + 1).1],
        "café résumé"
    );
    let last_start = text.rfind("last").unwrap();
    assert_eq!(
        &text[line_bounds_at(text, last_start).0..line_bounds_at(text, last_start).1],
        "last"
    );
    assert_eq!(
        &text[line_bounds_at(text, text.len()).0..line_bounds_at(text, text.len()).1],
        "last"
    );
}

#[test]
fn test_extract_selected_text_single_multi_and_reversed() {
    let blocks = [
        (TextBlockId(0), "Header", BlockSeparator::Paragraph),
        (TextBlockId(1), "Alpha βeta", BlockSeparator::Line),
        (TextBlockId(2), "", BlockSeparator::Paragraph),
        (TextBlockId(3), "Col1", BlockSeparator::Tab),
        (TextBlockId(4), "Col2", BlockSeparator::Paragraph),
    ];

    let empty = TextSelection::new(SelectionSurfaceId::MarkdownViewer, pos(0, 1), pos(0, 1));
    assert_eq!(extract_selected_text(&blocks, &empty), "");

    let single = TextSelection::new(SelectionSurfaceId::MarkdownViewer, pos(1, 6), pos(1, 11));
    assert_eq!(extract_selected_text(&blocks, &single), "βeta");

    // Reversed cross-block selection including empty interior block and mixed separators.
    let multi = TextSelection::new(SelectionSurfaceId::MarkdownViewer, pos(4, 2), pos(0, 3));
    assert_eq!(
        extract_selected_text(&blocks, &multi),
        "der\n\nAlpha βeta\n\n\nCol1\tCo"
    );

    // Mid-UTF-8 byte offsets expand safely rather than panicking.
    let mid_utf8 = TextSelection::new(SelectionSurfaceId::MarkdownViewer, pos(1, 7), pos(1, 8));
    assert_eq!(extract_selected_text(&blocks, &mid_utf8), "β");
}

#[test]
fn test_normalize_single_line_paste() {
    assert_eq!(normalize_single_line_paste("hello\r\nworld"), "hello world");
    assert_eq!(normalize_single_line_paste("a\n\n\tb\rc"), "a b c");
    assert_eq!(
        normalize_single_line_paste("clean\x00text\x07!"),
        "cleantext!"
    );
    assert_eq!(normalize_single_line_paste("plain words"), "plain words");
    assert_eq!(normalize_single_line_paste(""), "");
}

#[test]
fn test_grapheme_helpers_handle_emoji_and_combining_marks() {
    let text = "a👍🏽e\u{0301}z";
    assert_eq!(grapheme_count(text), 4);
    assert_eq!(slice_graphemes(text, 1, 3), "👍🏽e\u{0301}");
    assert_eq!(slice_graphemes(text, 3, 1), "👍🏽e\u{0301}");
    assert_eq!(slice_graphemes(text, 2, 2), "");
    assert_eq!(slice_graphemes(text, 1, 99), "👍🏽e\u{0301}z");

    assert_eq!(remove_grapheme_range(text, 1, 2), "ae\u{0301}z");
    assert_eq!(remove_grapheme_range(text, 99, 100), text);

    assert_eq!(splice_grapheme_range(text, 1, 3, "X"), "aXz");
    assert_eq!(splice_grapheme_range(text, 4, 4, "!"), "a👍🏽e\u{0301}z!");
    assert_eq!(splice_grapheme_range("", 0, 5, "hi"), "hi");
}
