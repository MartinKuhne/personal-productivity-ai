//! Unit tests for the framework-free in-document find helpers (`ui::find_dialog`).

use std::path::PathBuf;

use super::*;
use crate::bus::events::user_command::UserCommand;
use crate::config::AppConfig;
use crate::ui::app::FastMdApp;
use crate::ui::tabs::SearchJump;

#[test]
fn test_count_document_matches_empty_query() {
    let md = "# Title\n\nParagraph text.\n";
    assert_eq!(count_document_matches(md, ""), 0);
    assert_eq!(count_document_matches(md, "   "), 0);
}

#[test]
fn test_count_document_matches_empty_doc() {
    assert_eq!(count_document_matches("", "test"), 0);
}

#[test]
fn test_count_document_matches_case_insensitive() {
    let md = "# Hello World\n\nhello again\n\nHELLO there\n";
    assert_eq!(count_document_matches(md, "hello"), 3);
    assert_eq!(count_document_matches(md, "HELLO"), 3);
    assert_eq!(count_document_matches(md, "HeLLo"), 3);
}

#[test]
fn test_count_document_matches_across_element_types() {
    let md = r#"# Matching Heading

A paragraph with matching term.

```rust
let matching = true;
```

| Header | Matching Col |
| --- | --- |
| row1 | cell |
"#;
    assert_eq!(count_document_matches(md, "matching"), 4);
}

#[test]
fn test_next_match_index() {
    assert_eq!(next_match_index(0, 0), 0);
    assert_eq!(next_match_index(0, 1), 0);
    assert_eq!(next_match_index(0, 3), 1);
    assert_eq!(next_match_index(1, 3), 2);
    assert_eq!(next_match_index(2, 3), 0); // wrap-around
}

#[test]
fn test_prev_match_index() {
    assert_eq!(prev_match_index(0, 0), 0);
    assert_eq!(prev_match_index(0, 1), 0);
    assert_eq!(prev_match_index(0, 3), 2); // wrap-around
    assert_eq!(prev_match_index(2, 3), 1);
    assert_eq!(prev_match_index(1, 3), 0);
}

#[test]
fn test_format_match_status() {
    assert_eq!(format_match_status(0, 0), "No matches");
    assert_eq!(format_match_status(0, 5), "1 of 5");
    assert_eq!(format_match_status(2, 5), "3 of 5");
    // Out-of-bounds index clamps cleanly instead of displaying "10 of 5".
    assert_eq!(format_match_status(9, 5), "5 of 5");
}

#[test]
fn test_split_highlight_segments_basic_and_case_insensitive() {
    assert_eq!(
        split_highlight_segments("Hello world, HELLO!", "hello"),
        vec![
            ("Hello", true),
            (" world, ", false),
            ("HELLO", true),
            ("!", false),
        ]
    );
}

#[test]
fn test_split_highlight_segments_edge_cases() {
    assert!(split_highlight_segments("", "abc").is_empty());
    assert_eq!(
        split_highlight_segments("unchanged", ""),
        vec![("unchanged", false)]
    );
    assert_eq!(
        split_highlight_segments("no hit here", "xyz"),
        vec![("no hit here", false)]
    );
    assert_eq!(
        split_highlight_segments("aaa", "aa"),
        vec![("aa", true), ("a", false)]
    );
    assert_eq!(
        split_highlight_segments("short", "much longer query"),
        vec![("short", false)]
    );
}

#[test]
fn test_split_highlight_segments_unicode_safe() {
    // Multi-byte UTF-8 and Turkish dotted capital I ('İ' lowercases to 2 chars).
    let text = "İstanbul café 🚀 Café";
    let segments = split_highlight_segments(text, "café");
    let reconstructed: String = segments.iter().map(|(s, _)| *s).collect();
    assert_eq!(reconstructed, text);
    assert_eq!(
        segments,
        vec![
            ("İstanbul ", false),
            ("café", true),
            (" 🚀 ", false),
            ("Café", true),
        ]
    );
}

#[test]
fn test_match_scroll_ratio_positions() {
    let md = "# First target\n\nMiddle target paragraph.\n\nLast target paragraph.\n";
    let r0 = match_scroll_ratio(md, "target", 0).expect("match 0");
    let r1 = match_scroll_ratio(md, "target", 1).expect("match 1");
    let r2 = match_scroll_ratio(md, "target", 2).expect("match 2");

    assert!((r0 - 0.0).abs() < f32::EPSILON);
    assert!(r0 < r1 && r1 < r2);
    assert!(r2 <= 1.0);
    assert_eq!(match_scroll_ratio(md, "target", 99), None);
    assert_eq!(match_scroll_ratio(md, "   ", 0), None);
    assert_eq!(match_scroll_ratio("", "target", 0), None);
}

#[test]
fn test_find_command_lifecycle_and_navigation() {
    let mut app = FastMdApp::empty_state(AppConfig::default());
    let path = PathBuf::from("doc.md");
    app.orchestrator.tabs.tabs.push(path.clone());
    app.orchestrator.selection.selected_file = Some(path);
    app.orchestrator.tabs.current_markdown =
        "# Target Heading\n\nFirst target paragraph.\n\nSecond target paragraph.\n".to_string();

    // 1. Open Find Dialog
    app.orchestrator
        .apply_user_command(UserCommand::OpenFindDialog);
    assert!(app.orchestrator.dialogs.find_dialog_open);
    assert!(app.orchestrator.dialogs.find_focus_requested);

    // 2. Set Find Query (jumps to first match index 0)
    app.orchestrator
        .apply_user_command(UserCommand::SetFindQuery("target".to_string()));
    assert_eq!(app.orchestrator.dialogs.find_query, "target");
    assert_eq!(app.orchestrator.dialogs.find_match_index, 0);
    assert_eq!(
        app.orchestrator.tabs.scroll_to_search,
        Some(SearchJump::new("target", 0))
    );

    // 3. Find Next (jumps to second match index 1)
    app.orchestrator.apply_user_command(UserCommand::FindNext);
    assert_eq!(app.orchestrator.dialogs.find_match_index, 1);
    assert_eq!(
        app.orchestrator.tabs.scroll_to_search,
        Some(SearchJump::new("target", 1))
    );

    // 4. Find Next (jumps to third match index 2)
    app.orchestrator.apply_user_command(UserCommand::FindNext);
    assert_eq!(app.orchestrator.dialogs.find_match_index, 2);
    assert_eq!(
        app.orchestrator.tabs.scroll_to_search,
        Some(SearchJump::new("target", 2))
    );

    // 5. Find Next (wraps around back to match index 0)
    app.orchestrator.apply_user_command(UserCommand::FindNext);
    assert_eq!(app.orchestrator.dialogs.find_match_index, 0);
    assert_eq!(
        app.orchestrator.tabs.scroll_to_search,
        Some(SearchJump::new("target", 0))
    );

    // 6. Find Previous (wraps backwards to match index 2)
    app.orchestrator
        .apply_user_command(UserCommand::FindPrevious);
    assert_eq!(app.orchestrator.dialogs.find_match_index, 2);
    assert_eq!(
        app.orchestrator.tabs.scroll_to_search,
        Some(SearchJump::new("target", 2))
    );

    // 7. Close Find Dialog
    app.orchestrator
        .apply_user_command(UserCommand::CloseFindDialog);
    assert!(!app.orchestrator.dialogs.find_dialog_open);
}

#[test]
fn test_find_command_no_match_does_not_jump() {
    let mut app = FastMdApp::empty_state(AppConfig::default());
    let path = PathBuf::from("doc.md");
    app.orchestrator.tabs.tabs.push(path.clone());
    app.orchestrator.selection.selected_file = Some(path);
    app.orchestrator.tabs.current_markdown = "# Plain text\n".to_string();

    app.orchestrator
        .apply_user_command(UserCommand::SetFindQuery("nonexistent".to_string()));
    assert_eq!(app.orchestrator.tabs.scroll_to_search, None);

    app.orchestrator.apply_user_command(UserCommand::FindNext);
    assert_eq!(app.orchestrator.tabs.scroll_to_search, None);

    app.orchestrator
        .apply_user_command(UserCommand::FindPrevious);
    assert_eq!(app.orchestrator.tabs.scroll_to_search, None);
}

#[test]
fn test_count_and_indices_in_events_skip_blank_headings() {
    let md = "#   \n\n# Alpha target\n\nPlain line\n\nSecond target\n";
    let events = parse_markdown_to_events(md);
    assert_eq!(count_matches_in_events(&events, "target"), 2);
    let indices = matching_block_indices_in_events(&events, "target");
    assert_eq!(indices.len(), 2);
    // Blank heading is skipped so the first heading is block 0.
    assert_eq!(indices[0], 0);
    assert!(indices[1] > indices[0]);
    assert_eq!(count_matches_in_events(&events, "   "), 0);
    assert!(matching_block_indices_in_events(&[], "target").is_empty());
}

#[test]
fn test_find_match_cache_hits_on_revision_and_fallback_hash() {
    let md = "# First target\n\nSecond target\n";
    let events = parse_markdown_to_events(md);
    let path = PathBuf::from("note.md");
    let mut cache = FindMatchCache::new();

    // First lookup with revision computes once.
    let s1 = cache.get_or_compute_with_events(&events, "target", Some(1), Some(&path), 0, 0);
    assert_eq!(s1.total_matches, 2);
    assert_eq!(cache.recompute_count(), 1);

    // Repeating same revision + query is a cache hit.
    let s2 = cache.get_or_compute_with_events(&events, "target", Some(1), Some(&path), 999, 999);
    assert_eq!(s2.total_matches, 2);
    assert_eq!(cache.recompute_count(), 1);
    assert_eq!(cache.total_matches(), 2);
    assert_eq!(cache.matching_blocks().len(), 2);

    // Changing query recomputes.
    let s3 = cache.get_or_compute_with_events(&events, "second", Some(1), Some(&path), 0, 0);
    assert_eq!(s3.total_matches, 1);
    assert_eq!(cache.recompute_count(), 2);

    // Fallback (no revision) hits when markdown content matches, recomputes when content changes.
    let _ = cache.get_or_compute(md, "target", None, Some(&path));
    assert_eq!(cache.recompute_count(), 3);
    let _ = cache.get_or_compute(md, "target", None, Some(&path));
    assert_eq!(cache.recompute_count(), 3);
    let _ = cache.get_or_compute("# Changed target", "target", None, Some(&path));
    assert_eq!(cache.recompute_count(), 4);

    // Explicit invalidate forces recompute.
    cache.invalidate();
    let _ = cache.get_or_compute("# Changed target", "target", None, Some(&path));
    assert_eq!(cache.recompute_count(), 5);
}

#[test]
fn test_regex_metacharacters_are_matched_literally_and_unicode_overlapping_edges() {
    // `count_document_matches` counts matching markdown blocks, so place the two
    // literal regex-metacharacter hits in separate paragraphs.
    let doc = "match a.+b[0]+(c)?$^ here.\n\nand a.+b[0]+(c)?$^ again.\n\nfoo aaa café CAFÉ 🚀.\n";
    assert_eq!(count_document_matches(doc, "a.+b[0]+(c)?$^"), 2);
    assert_eq!(
        split_highlight_segments("aaa", "aa"),
        vec![("aa", true), ("a", false)],
        "non-overlapping highlight match"
    );
    assert_eq!(count_document_matches(doc, "café"), 1);
    assert_eq!(count_document_matches(doc, "🚀"), 1);

    let events = parse_markdown_to_events(doc);
    let mut cache = FindMatchCache::new();
    let summary = cache.get_or_compute_with_events(&events, "a.+b[0]+(c)?$^", Some(1), None, 0, 0);
    assert_eq!(summary.total_matches, 2);
    let summary_overlap = cache.get_or_compute_with_events(&events, "aa", Some(1), None, 0, 0);
    assert_eq!(summary_overlap.total_matches, 1);
}
