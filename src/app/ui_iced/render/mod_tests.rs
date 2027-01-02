//! Unit tests for the iced markdown render mapping.
//!
//! Covers the pure `RenderEvent` → `RenderBlock` mapping — every event
//! kind, the task-index counter, the blank-heading rule and the
//! search first-match marking — plus widget construction for each block
//! kind and one narrow integration pass over the real parser.
//!
//! Related cases are grouped into one process and each case names itself in
//! its failure message, so a merged failure still reports which event kind or
//! which decoration broke.

use super::*;
use crate::markdown::model::{InlineElem, RenderEvent, TextStyle};
use crate::markdown::parse_markdown_to_events;
use crate::ui::theme::Palette;
use crate::ui_iced::table_width::TextMetrics;
use serde_norway::{Mapping, Value};

fn palette() -> Palette {
    Palette::fastmd_dark()
}

fn text(t: &str) -> InlineElem {
    InlineElem::Text(t.to_string(), TextStyle::default())
}

fn plain_ctx<'a>(source: Option<PathBuf>) -> RenderContext<'a> {
    RenderContext::new(DeficitStrategy::HybridMinPenaltyWaterFill, source)
}

fn mapped(events: &[RenderEvent], width: f32) -> Vec<RenderBlock> {
    blocks_from_events(events, width, &plain_ctx(None))
}

/// A `FlushInline` event, the shape most mapping cases need.
fn flush(
    elems: Vec<InlineElem>,
    needs_bullet: bool,
    task_checked: Option<bool>,
    indent: usize,
    list_ordinal: Option<u64>,
) -> RenderEvent {
    RenderEvent::FlushInline {
        elems,
        needs_bullet,
        task_checked,
        indent,
        list_ordinal,
    }
}

/// The indices of the blocks the search marked.
fn marked_indices(blocks: &[RenderBlock]) -> Vec<usize> {
    blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| block.scroll_to_me)
        .map(|(index, _)| index)
        .collect()
}

// --- list markers ---------------------------------------------------------

#[test]
fn test_marker_text_uses_the_strings_constants() {
    assert_eq!(
        ListMarker::Bullet.text(),
        format!("{} ", strings::LIST_BULLET),
        "bullet: the glyph comes from the strings module"
    );
    assert_eq!(
        ListMarker::Ordinal(1).text(),
        format!("1{}", strings::ORDERED_LIST_MARKER_SUFFIX),
        "ordinal: the suffix comes from the strings module"
    );
    assert_eq!(
        ListMarker::Ordinal(42).text(),
        "42. ",
        "ordinal: a two-digit ordinal renders as `\"<n>. \"`"
    );
}

// --- task toggle intent ----------------------------------------------------

#[test]
fn test_task_toggle_message_carries_the_document_only_when_there_is_one() {
    let message = task_toggle_message(
        Some(&PathBuf::from("/tmp/note.md")),
        TaskCheckbox {
            task_index: 3,
            checked: false,
        },
        true,
    );
    assert_eq!(
        message,
        Some(Message::Render(RenderMessage::TaskToggled {
            document: PathBuf::from("/tmp/note.md"),
            task_index: 3,
            checked: true,
        })),
        "with a source file: the toggle carries the document and the index"
    );

    // Nothing to write the toggle back to, so the checkbox renders inert.
    let message = task_toggle_message(
        None,
        TaskCheckbox {
            task_index: 0,
            checked: true,
        },
        false,
    );
    assert_eq!(
        message, None,
        "without a source file: no intent can be emitted"
    );
}

// --- search matching --------------------------------------------------------

#[test]
fn test_the_search_predicates_match_rendered_text_only() {
    // Inline elements: text, link labels and raw HTML are searchable; image
    // placeholders and breaks are not.
    assert!(
        inline_elems_contain(&[text("Hello World")], "world"),
        "inline text is searchable"
    );
    assert!(
        inline_elems_contain(&[InlineElem::Link("u".into(), "Label".into())], "label"),
        "a link label is searchable"
    );
    assert!(
        inline_elems_contain(&[InlineElem::Html("<em>note</em>".into())], "note"),
        "raw HTML is searchable"
    );
    assert!(
        !inline_elems_contain(&[InlineElem::Image("needle.png".into())], "needle"),
        "image placeholders are not searchable"
    );
    assert!(
        !inline_elems_contain(&[InlineElem::SoftBreak], "x"),
        "a soft break carries no text"
    );
    assert!(
        !inline_elems_contain(&[], "x"),
        "an empty run carries no text"
    );

    // Events: each content-bearing kind is searched through its own text.
    let table = RenderEvent::Table(vec![vec![vec![text("cellvalue")]]]);
    assert!(
        event_contains(&flush(vec![text("find me")], false, None, 0, None), "find"),
        "a flushed inline run is searched through its spans"
    );
    assert!(
        event_contains(
            &RenderEvent::CodeBlock {
                language: None,
                content: "SECRET = 1".to_string(),
            },
            "secret"
        ),
        "a code block is searched through its content"
    );
    assert!(
        event_contains(
            &RenderEvent::Heading {
                level: 1,
                elems: vec![text("Chapter")],
            },
            "chapter"
        ),
        "a heading is searched through its runs"
    );
    assert!(
        event_contains(&table, "cellvalue"),
        "a table is searched through its cells"
    );
    assert!(
        !event_contains(&RenderEvent::Space(10.0), "x"),
        "a spacer carries no text"
    );
    assert!(
        !event_contains(&RenderEvent::Separator, "x"),
        "a separator carries no text"
    );
}

#[test]
fn test_only_the_first_matching_block_is_marked() {
    let events = vec![
        flush(vec![text("nothing here")], false, None, 0, None),
        flush(vec![text("first needle")], false, None, 0, None),
        flush(vec![text("second needle")], false, None, 0, None),
    ];
    let ctx = plain_ctx(None).with_search("needle");
    let blocks = blocks_from_events(&events, 800.0, &ctx);
    assert_eq!(
        marked_indices(&blocks),
        vec![1],
        "with a search term: the search clears after the first hit"
    );

    let events = vec![flush(vec![text("needle")], false, None, 0, None)];
    let blocks = mapped(&events, 800.0);
    assert!(
        blocks.iter().all(|block| !block.scroll_to_me),
        "without a search term: nothing is marked"
    );
}

// --- event mapping -----------------------------------------------------------

#[test]
fn test_flush_inline_events_map_to_paragraphs_with_their_decoration() {
    let cases: Vec<(&str, RenderEvent, &str, Option<ListMarker>, usize)> = vec![
        (
            "plain paragraph",
            flush(vec![text("body text")], false, None, 0, None),
            "body text",
            None,
            0,
        ),
        (
            "unordered list item",
            flush(vec![text("item")], true, None, 0, None),
            "item",
            Some(ListMarker::Bullet),
            0,
        ),
        (
            "ordered list item",
            flush(vec![text("step")], true, None, 1, Some(7)),
            "step",
            Some(ListMarker::Ordinal(7)),
            1,
        ),
    ];

    for (label, event, expected_text, expected_marker, expected_indent) in &cases {
        let blocks = mapped(std::slice::from_ref(event), 800.0);
        assert_eq!(blocks.len(), 1, "{label}: one event maps to one block");
        match &blocks[0].kind {
            BlockKind::Paragraph {
                spans,
                indent,
                marker,
                task,
            } => {
                assert_eq!(spans.len(), 1, "{label}: one span per inline run");
                assert_eq!(
                    spans[0].text, *expected_text,
                    "{label}: the span carries the event's text"
                );
                assert_eq!(
                    *indent, *expected_indent,
                    "{label}: the list indent maps through"
                );
                assert_eq!(
                    *marker, *expected_marker,
                    "{label}: the marker maps from the event's bullet or ordinal"
                );
                assert!(task.is_none(), "{label}: a non-task item has no checkbox");
            }
            other => panic!("{label}: expected a paragraph, got {other:?}"),
        }
    }
}

#[test]
fn test_the_task_counter_counts_task_items_in_document_order() {
    // Two task items get consecutive indices in document order.
    let events = vec![
        flush(vec![text("first")], true, Some(false), 0, None),
        flush(vec![text("second")], true, Some(true), 0, None),
    ];
    let blocks = mapped(&events, 800.0);
    let tasks: Vec<TaskCheckbox> = blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { task, .. } => *task,
            _ => None,
        })
        .collect();
    assert_eq!(
        tasks,
        vec![
            TaskCheckbox {
                task_index: 0,
                checked: false
            },
            TaskCheckbox {
                task_index: 1,
                checked: true
            }
        ],
        "task items: task indices count in document order"
    );

    // A plain item in front of a task item must not consume an index.
    let events = vec![
        flush(vec![text("plain")], true, None, 0, None),
        flush(vec![text("task")], true, Some(false), 0, None),
    ];
    let blocks = mapped(&events, 800.0);
    match &blocks[1].kind {
        BlockKind::Paragraph {
            task: Some(task), ..
        } => assert_eq!(task.task_index, 0, "plain items: only task items count"),
        other => panic!("plain items: expected a task paragraph, got {other:?}"),
    }
}

#[test]
fn test_non_paragraph_events_map_to_their_own_block_kinds() {
    // A fenced code block becomes a code model carrying its own copy intent.
    let events = vec![RenderEvent::CodeBlock {
        language: Some("rust".to_string()),
        content: "fn main() {}".to_string(),
    }];
    let blocks = mapped(&events, 800.0);
    match &blocks[0].kind {
        BlockKind::Code(model) => {
            assert_eq!(
                model.language.as_deref(),
                Some("rust"),
                "code block: the info string carries the language"
            );
            assert_eq!(
                model.content.as_ref(),
                "fn main() {}",
                "code block: the body maps verbatim"
            );
            assert_eq!(
                model.copy_message,
                Message::Render(RenderMessage::CopyCodeRequested {
                    content: "fn main() {}".to_string()
                }),
                "code block: the copy button carries the block's own content"
            );
        }
        other => panic!("code block: expected a code block, got {other:?}"),
    }

    // A heading maps at its level's rung size.
    let events = vec![RenderEvent::Heading {
        level: 2,
        elems: vec![text("Title")],
    }];
    let blocks = mapped(&events, 800.0);
    match &blocks[0].kind {
        BlockKind::Heading { level, spans } => {
            assert_eq!(*level, 2, "heading: the level maps through");
            assert_eq!(
                spans[0].size,
                heading::H2_SIZE,
                "heading: the run takes the level's own size"
            );
        }
        other => panic!("heading: expected a heading, got {other:?}"),
    }

    // A heading with no visible text produces no block at all.
    let events = vec![
        RenderEvent::Heading {
            level: 1,
            elems: vec![text("   ")],
        },
        flush(vec![text("body")], false, None, 0, None),
    ];
    let blocks = mapped(&events, 800.0);
    assert_eq!(
        blocks.len(),
        1,
        "blank heading: the empty heading produces no block"
    );
    assert!(
        matches!(blocks[0].kind, BlockKind::Paragraph { .. }),
        "blank heading: only the body survives"
    );

    // Spacers and rules map straight through.
    let events = vec![RenderEvent::Space(12.0), RenderEvent::Separator];
    let blocks = mapped(&events, 800.0);
    assert_eq!(blocks.len(), 2, "spacer and separator: both map through");
    assert!(
        matches!(blocks[0].kind, BlockKind::Spacer(12.0)),
        "spacer: the pixel extent maps through"
    );
    assert!(
        matches!(blocks[1].kind, BlockKind::Separator),
        "separator: the rule maps through"
    );
}

#[test]
fn test_table_events_are_solved_during_mapping() {
    let events = vec![RenderEvent::Table(vec![
        vec![vec![text("a")], vec![text("b")]],
        vec![vec![text("c")], vec![text("d")]],
    ])];
    let blocks = mapped(&events, 1000.0);
    match &blocks[0].kind {
        BlockKind::Table(model) => {
            assert_eq!(model.column_count(), 2, "roomy table: two columns");
            assert_eq!(model.rows.len(), 2, "roomy table: header plus one data row");
            assert!(
                !model.needs_horizontal_scroll,
                "roomy table: 1000 px holds the content"
            );
        }
        other => panic!("roomy table: expected a table, got {other:?}"),
    }

    let events = vec![RenderEvent::Table(vec![vec![
        vec![text("unbreakabletokenone")],
        vec![text("unbreakabletokentwo")],
    ]])];
    let blocks = mapped(&events, 20.0);
    match &blocks[0].kind {
        BlockKind::Table(model) => assert!(
            model.needs_horizontal_scroll,
            "narrow table: 20 px cannot hold two long tokens"
        ),
        other => panic!("narrow table: expected a table, got {other:?}"),
    }
}

#[test]
fn test_context_measurer_is_used_by_the_table_solve() {
    // A renderer-backed measurer (1 px per char) must produce narrower
    // columns than the default heuristic at the same available width.
    let events = vec![RenderEvent::Table(vec![vec![vec![text("hello world")]]])];
    let heuristic = mapped(&events, 1000.0);
    let tight_ctx = plain_ctx(None).with_measurer(IcedTextMeasurer::new(
        &|text, _font, _size| text.chars().count() as f32,
        TextMetrics {
            body_size: 14.0,
            mono_size: 13.0,
            line_height: 18.0,
        },
    ));
    let tight = blocks_from_events(&events, 1000.0, &tight_ctx);

    let width_of = |blocks: &[RenderBlock]| match &blocks[0].kind {
        BlockKind::Table(model) => model.column_widths[0],
        other => panic!("expected a table, got {other:?}"),
    };
    assert!(
        width_of(&tight) < width_of(&heuristic),
        "the injected measurer must drive the solve"
    );
}

// --- widget construction -------------------------------------------------------

#[test]
fn test_every_block_kind_renders() {
    let events = vec![
        RenderEvent::Heading {
            level: 1,
            elems: vec![text("H")],
        },
        flush(vec![text("p")], false, None, 2, None),
        flush(vec![text("t")], true, Some(true), 0, Some(3)),
        RenderEvent::CodeBlock {
            language: Some("md".to_string()),
            content: "x".to_string(),
        },
        RenderEvent::Table(vec![vec![vec![text("a")]]]),
        RenderEvent::Space(4.0),
        RenderEvent::Separator,
    ];
    let ctx = plain_ctx(Some(PathBuf::from("/tmp/doc.md")));
    let blocks = blocks_from_events(&events, 900.0, &ctx);
    assert_eq!(blocks.len(), 7);
    for block in &blocks {
        let element = render_block(block, &ctx);
        let _ = element;
    }
}

#[test]
fn test_paragraph_block_renders_without_a_source_file() {
    let ctx = plain_ctx(None);
    let spans = inline::spans_from_inline(&[text("x")], inline::BODY_SIZE, palette());
    let element = paragraph_block(
        &spans,
        1,
        Some(&ListMarker::Bullet),
        Some(TaskCheckbox {
            task_index: 0,
            checked: false,
        }),
        &ctx,
    );
    let _ = element;
}

#[test]
fn test_render_markdown_builds_a_fill_width_column() {
    let element = render_markdown(
        &parse_markdown_to_events("# H\n\npara\n\n- item\n"),
        800.0,
        &plain_ctx(None),
    );
    assert_eq!(
        element.as_widget().size().width,
        Length::Fill,
        "a populated document fills the available width"
    );

    // An empty event stream still builds a column rather than panicking.
    let empty = render_markdown(&[], 800.0, &plain_ctx(None));
    let _ = empty;
}

#[test]
fn test_render_document_tolerates_every_front_matter_shape() {
    let mut map = Mapping::new();
    map.insert(
        Value::String("title".to_string()),
        Value::String("Doc".to_string()),
    );

    let cases: Vec<(&str, Option<Value>, Option<PathBuf>)> = vec![
        (
            "a mapping prepends the table",
            Some(Value::Mapping(map)),
            Some(PathBuf::from("/tmp/doc.md")),
        ),
        ("no front matter", None, None),
        (
            "a non-mapping scalar is ignored",
            Some(Value::String("not a mapping".to_string())),
            None,
        ),
    ];

    let events = parse_markdown_to_events("body");
    for (label, front_matter, source) in &cases {
        let element = render_document(
            &events,
            front_matter.as_ref(),
            800.0,
            &plain_ctx(source.clone()),
        );
        // Reaching here at all is the assertion: none of the three shapes
        // may panic or reject the document.
        let _ = (element, label);
    }
}

// --- narrow integration over the real parser --------------------------------

#[test]
fn test_real_documents_map_to_the_expected_blocks() {
    let markdown = concat!(
        "# Title\n",
        "\n",
        "A paragraph with **bold** and a [link](https://x.test).\n",
        "\n",
        "- bullet one\n",
        "- [x] checked task\n",
        "\n",
        "```rust\n",
        "fn main() {}\n",
        "```\n",
        "\n",
        "| a | b |\n",
        "| --- | --- |\n",
        "| 1 | 2 |\n",
    );
    let events = parse_markdown_to_events(markdown);
    let blocks = mapped(&events, 1200.0);

    let kinds: Vec<&str> = blocks
        .iter()
        .map(|block| match &block.kind {
            BlockKind::Heading { .. } => "heading",
            BlockKind::Paragraph { .. } => "paragraph",
            BlockKind::Code(_) => "code",
            BlockKind::Table(_) => "table",
            BlockKind::Spacer(_) => "spacer",
            BlockKind::Separator => "separator",
        })
        .collect();

    assert_eq!(
        kinds.first().copied(),
        Some("heading"),
        "real document: the heading opens the page"
    );
    assert!(
        kinds.contains(&"paragraph"),
        "real document: the paragraph is rendered"
    );
    assert!(
        kinds.contains(&"code"),
        "real document: the fence is rendered as code"
    );
    assert!(
        kinds.contains(&"table"),
        "real document: the table is rendered"
    );

    let link = blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { spans, .. } => Some(spans),
            _ => None,
        })
        .flatten()
        .find(|span| span.link.is_some());
    assert_eq!(
        link.unwrap().link.as_deref(),
        Some("https://x.test"),
        "real document: the inline link carries its target"
    );

    let task = blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { task, .. } => *task,
            _ => None,
        })
        .next();
    assert_eq!(
        task,
        Some(TaskCheckbox {
            task_index: 0,
            checked: true
        }),
        "real document: the checked task is index 0"
    );

    // The parser consumes `| --- | --- |`; the model never carries it.
    let events = parse_markdown_to_events("| a | b |\n|:---|---:|\n| 1 | 2 |\n");
    let blocks = mapped(&events, 1200.0);
    match &blocks[0].kind {
        BlockKind::Table(model) => {
            assert_eq!(
                model.rows.len(),
                2,
                "alignment row: header + 1 data row only"
            );
            assert_eq!(
                model.rows[0][0].spans[0].text, "a",
                "alignment row: the header cell is the first row"
            );
            assert_eq!(
                model.rows[1][0].spans[0].text, "1",
                "alignment row: the data cell follows it"
            );
        }
        other => panic!("alignment row: expected a table, got {other:?}"),
    }
}

#[test]
fn test_context_defaults_are_the_fastmd_palette_and_zero_padding() {
    let ctx = plain_ctx(None);
    assert_eq!(ctx.palette, palette());
    assert_eq!(ctx.table_padding, TablePadding::ZERO);
    assert!(ctx.search_term.is_none());
    assert_eq!(ctx.palette.text, Palette::fastmd_dark().text);
}

// --- 3-layer DocumentRenderCache -------------------------------------------

#[test]
fn test_three_layer_cache_resize_skips_layer1_and_remeasure() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let md = concat!(
        "# Report\n\n",
        "Some body text with needle word.\n\n",
        "| Column One | Column Two | Column Three |\n",
        "| --- | --- | --- |\n",
        "| alpha beta gamma | delta epsilon zeta | eta theta iota |\n",
        "| longer cell text here | another multiword cell | short |\n",
    );
    let doc = Arc::new(Document::new(md.to_string()));
    let path = PathBuf::from("/tmp/report.md");

    let measure_calls = AtomicUsize::new(0);
    let counting_width = |s: &str, _font: iced::Font, _size: f32| -> f32 {
        measure_calls.fetch_add(1, Ordering::Relaxed);
        s.chars().count() as f32 * 7.0
    };
    let measurer = IcedTextMeasurer::new(&counting_width, TextMetrics::FASTMD);
    let ctx = RenderContext::new(
        DeficitStrategy::HybridMinPenaltyWaterFill,
        Some(path.clone()),
    )
    .with_measurer(measurer);

    let mut cache = DocumentRenderCache::default();
    assert!(cache.refresh_with_doc(1, &doc, Some(&path), 800.0, &ctx));
    assert_eq!(cache.layer1_rebuilds(), 1);
    assert_eq!(cache.layer2_rebuilds(), 1);
    assert_eq!(cache.layer3_rebuilds(), 1);
    let calls_after_initial = measure_calls.load(Ordering::Relaxed);
    assert!(
        calls_after_initial > 0,
        "Layer 1 must measure table cells once"
    );

    // Sub-pixel jitter within the same 1px bucket hits all 3 layers.
    assert!(!cache.refresh_with_doc(1, &doc, Some(&path), 800.2, &ctx));
    assert_eq!(cache.layer1_rebuilds(), 1);
    assert_eq!(cache.layer2_rebuilds(), 1);
    assert_eq!(cache.layer3_rebuilds(), 1);
    assert_eq!(measure_calls.load(Ordering::Relaxed), calls_after_initial);

    // Resizing width rebuilds Layer 2 and Layer 3, NEVER Layer 1 or cell measurement!
    assert!(cache.refresh_with_doc(1, &doc, Some(&path), 360.0, &ctx));
    assert_eq!(
        cache.layer1_rebuilds(),
        1,
        "resize must not rebuild Layer 1"
    );
    assert_eq!(cache.layer2_rebuilds(), 2, "resize must re-solve Layer 2");
    assert_eq!(cache.layer3_rebuilds(), 2, "resize must refresh Layer 3");
    assert_eq!(
        measure_calls.load(Ordering::Relaxed),
        calls_after_initial,
        "resize must not re-measure table cells"
    );

    // Verify Layer 2 solved widths match table_model() directly.
    let (_, cached_blocks) = cache
        .get_if_matching_rev(1, Some(&path), 360.0, &ctx)
        .expect("cache should match revision & width");
    let cached_table = cached_blocks
        .iter()
        .find_map(|b| match &b.kind {
            BlockKind::Table(m) => Some(m),
            _ => None,
        })
        .expect("table block must exist");
    let direct_blocks = blocks_from_events(doc.events(), 360.0, &ctx);
    let direct_table = direct_blocks
        .iter()
        .find_map(|b| match &b.kind {
            BlockKind::Table(m) => Some(m),
            _ => None,
        })
        .expect("direct table block must exist");
    assert_eq!(cached_table.column_widths, direct_table.column_widths);
    assert_eq!(
        cached_table.needs_horizontal_scroll,
        direct_table.needs_horizontal_scroll
    );
}

#[test]
fn test_three_layer_cache_find_changes_skip_layer1_and_layer2() {
    let md = concat!(
        "# First needle\n\n",
        "Second needle paragraph.\n\n",
        "```rust\nlet needle = 1;\n```\n\n",
        "| Col | Value |\n| --- | --- |\n| a | needle |\n",
    );
    let doc = Arc::new(Document::new(md.to_string()));
    let path = PathBuf::from("/tmp/find.md");

    let mut cache = DocumentRenderCache::default();
    let ctx_plain = plain_ctx(Some(path.clone()));
    assert!(cache.refresh_with_doc(10, &doc, Some(&path), 700.0, &ctx_plain));
    assert_eq!(
        (
            cache.layer1_rebuilds(),
            cache.layer2_rebuilds(),
            cache.layer3_rebuilds()
        ),
        (1, 1, 1)
    );

    // Changing search_term rebuilds ONLY Layer 3.
    let ctx_search_0 = plain_ctx(Some(path.clone()))
        .with_search("needle")
        .with_active_match(0);
    assert!(cache.refresh_with_doc(10, &doc, Some(&path), 700.0, &ctx_search_0));
    assert_eq!(
        (
            cache.layer1_rebuilds(),
            cache.layer2_rebuilds(),
            cache.layer3_rebuilds()
        ),
        (1, 1, 2),
        "search query change must skip Layer 1 and Layer 2"
    );

    // Advancing active_match_index rebuilds ONLY Layer 3 (incremental patch).
    let ctx_search_2 = plain_ctx(Some(path.clone()))
        .with_search("needle")
        .with_active_match(2);
    assert!(cache.refresh_with_doc(10, &doc, Some(&path), 700.0, &ctx_search_2));
    assert_eq!(
        (
            cache.layer1_rebuilds(),
            cache.layer2_rebuilds(),
            cache.layer3_rebuilds()
        ),
        (1, 1, 3),
        "active_match_index change must skip Layer 1 and Layer 2"
    );

    let (_, blocks) = cache
        .get_if_matching_rev(10, Some(&path), 700.0, &ctx_search_2)
        .expect("cache should match");
    let marked = marked_indices(blocks);
    assert_eq!(marked.len(), 1);
    assert!(
        matches!(&blocks[marked[0]].kind, BlockKind::Code(c) if c.highlight_spans.is_some()),
        "active match index 2 must point to the code block"
    );

    // Old active block (index 0 heading) is still highlighted, just not active.
    let BlockKind::Heading { spans, .. } = &blocks[0].kind else {
        panic!("expected heading at block 0");
    };
    assert!(!blocks[0].scroll_to_me);
    assert!(
        spans
            .iter()
            .any(|s| s.search_highlight && s.highlight == Some(palette().accent)),
        "previous active block must downgrade to passive accent highlight"
    );
    assert!(cache.scroll_offset_for_active_match().is_some());
}

#[test]
fn test_three_layer_cache_image_not_searchable_parity() {
    let md = "![alt](needle.png)\n\nReal needle here.\n";
    let events = parse_markdown_to_events(md);
    let mut cache = DocumentRenderCache::default();
    let ctx = plain_ctx(None).with_search("needle").with_active_match(0);
    cache.refresh(md, None, None, 800.0, &ctx);
    let (_, cached_blocks) = cache
        .get_if_matching(md, None, None, 800.0, &ctx)
        .expect("cache hit");
    let direct_blocks = blocks_from_events(&events, 800.0, &ctx);
    assert_eq!(
        marked_indices(cached_blocks),
        marked_indices(&direct_blocks)
    );

    // Direct synthetic `InlineElem::Image` URL must not match.
    let synthetic = vec![
        flush(
            vec![InlineElem::Image("needle.png".into())],
            false,
            None,
            0,
            None,
        ),
        flush(vec![text("Real needle here.")], false, None, 0, None),
    ];
    let entry = Layer1Entry::build_from_events(&synthetic, None, Some(1), None, None, &ctx, 1);
    assert!(!entry.base_blocks[0].matches_query("needle"));
    assert!(entry.base_blocks[1].matches_query("needle"));
}

// --- Zero-copy & large-document virtualization -----------------------------

#[test]
fn test_scroll_snapshot_sanitizes_and_expands_window() {
    let snap = ScrollSnapshot::new(-50.0, f32::NAN);
    assert_eq!(snap.offset_y, 0.0);
    assert_eq!(snap.viewport_height, DEFAULT_DOC_VIEWPORT_HEIGHT);

    let (start, end) = ScrollSnapshot::new(1000.0, 600.0).visible_window(200.0);
    assert_eq!((start, end), (800.0, 1800.0));
}

#[test]
fn test_block_height_index_prefix_sums_and_update() {
    let events = vec![
        RenderEvent::Heading {
            level: 1,
            elems: vec![text("Header")],
        },
        flush(vec![text("Line one")], false, None, 0, None),
        flush(vec![text("Line two")], false, None, 0, None),
    ];
    let blocks = mapped(&events, 800.0);
    let mut idx = BlockHeightIndex::from_blocks(&[], &blocks, 800.0);
    assert_eq!(idx.block_count(), 3);
    assert!(idx.total_height() > 0.0);
    assert!(idx.block_top(1) > idx.block_bottom(0));

    let total_before = idx.total_height();
    idx.update_measured_height(0, 120.0);
    assert!(idx.total_height() > total_before);

    let range = idx.visible_range(ScrollSnapshot::new(0.0, 400.0), 0.0);
    assert_eq!(range.start, 0);
    assert_eq!(idx.spacers_for_range(&range).0, 0.0);
}

#[test]
fn test_virtualized_1000_block_document_materializes_bounded_window() {
    use iced_test::selector::Candidate;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Include fenced code blocks so iced_test's `Candidate::Text` selector
    // observes real materialized block widgets (`Rich` does not implement `operate`).
    let mut md = String::new();
    for i in 0..1050 {
        md.push_str(&format!("```\nCODE-{i:04}\n```\n\n"));
    }
    let doc = Arc::new(Document::new(md));
    let ctx = plain_ctx(None);
    let mut cache = DocumentRenderCache::default();
    cache.refresh_with_doc(1, &doc, None, 800.0, &ctx);

    let (fm, blocks) = cache
        .get_if_matching_rev(1, None, 800.0, &ctx)
        .expect("cached 1050+ blocks");
    assert!(
        blocks.len() > 1000,
        "fixture must exceed 1000 blocks, got {}",
        blocks.len()
    );
    let height_index = cache.height_index().expect("height index present");

    // Near top (offset 0)
    let top_scroll = ScrollSnapshot::new(0.0, 600.0);
    let top_range = height_index.visible_range(top_scroll, DOC_OVERSCAN_PX);
    assert!(
        top_range.len() < 150,
        "virtualized top window must stay bounded, got {}",
        top_range.len()
    );
    assert_eq!(top_range.start, 0);

    // Near middle (50% down)
    let mid_y = height_index.total_height() * 0.5;
    let mid_scroll = ScrollSnapshot::new(mid_y, 600.0);
    let mid_range = height_index.visible_range(mid_scroll, DOC_OVERSCAN_PX);
    assert!(
        mid_range.len() < 150,
        "virtualized mid window must stay bounded, got {}",
        mid_range.len()
    );
    assert!(mid_range.start > 200 && mid_range.end < blocks.len());

    // Build through Simulator and confirm only window text nodes exist (not block 0 or last block).
    let elem = render_cached_document_virtual(fm, blocks, height_index, mid_scroll, &ctx);
    let mut ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        iced::Size::new(800.0, 600.0),
        elem,
    );
    let has_text = |ui: &mut iced_test::Simulator<'_, Message, iced::Theme, iced::Renderer>,
                    needle: &str| {
        let needle = needle.to_owned();
        ui.find(move |candidate: Candidate<'_>| match candidate {
            Candidate::Text { content, .. } if content.contains(needle.as_str()) => Some(()),
            _ => None,
        })
        .is_ok()
    };
    assert!(
        !has_text(&mut ui, "CODE-0000"),
        "far-above block must be culled when scrolled to middle"
    );
    assert!(
        !has_text(&mut ui, "CODE-1049"),
        "far-below block must be culled when scrolled to middle"
    );

    // Count materialized CODE-xxxx nodes in the live widget tree.
    let materialized = AtomicUsize::new(0);
    let _ = ui.find(|candidate: Candidate<'_>| {
        if let Candidate::Text { content, .. } = candidate
            && content.starts_with("CODE-")
        {
            materialized.fetch_add(1, Ordering::Relaxed);
        }
        None::<()>
    });
    let count = materialized.load(Ordering::Relaxed);
    assert!(
        count > 0 && count < 150,
        "expected a bounded non-empty window of materialized code blocks, got {count}"
    );

    // Find an actual code marker strictly inside the materialized mid window.
    let mid_marker = blocks[mid_range.clone()]
        .iter()
        .find_map(|b| match &b.kind {
            BlockKind::Code(c) => Some(c.content.trim().to_owned()),
            _ => None,
        })
        .expect("mid window must contain a code block");
    assert!(
        has_text(&mut ui, &mid_marker),
        "visible mid block {mid_marker} must be materialized"
    );
}

#[test]
fn test_render_cached_document_borrowed_builds_with_all_block_kinds() {
    let md = concat!(
        "---\ntitle: Borrowed Test\n---\n",
        "# Heading\n\n",
        "Paragraph with **bold** and [link](https://example.test).\n\n",
        "```rust\nfn demo() {}\n```\n\n",
        "| A | B |\n| --- | --- |\n| 1 | 2 |\n",
    );
    let doc = Arc::new(Document::new(md.to_string()));
    let ctx = plain_ctx(Some(PathBuf::from("/tmp/borrowed.md")));
    let mut cache = DocumentRenderCache::default();
    cache.refresh_with_doc(1, &doc, ctx.source_file.as_ref(), 900.0, &ctx);
    let (fm, blocks) = cache
        .get_if_matching_rev(1, ctx.source_file.as_ref(), 900.0, &ctx)
        .expect("cached");
    let elem = render_cached_document_borrowed(fm, blocks, &ctx);
    let mut ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        iced::Size::new(900.0, 600.0),
        elem,
    );
    assert!(ui.find("Borrowed Test").is_ok());
    let has_code = ui
        .find(
            |candidate: iced_test::selector::Candidate<'_>| match candidate {
                iced_test::selector::Candidate::Text { content, .. }
                    if content.contains("fn demo() {}") =>
                {
                    Some(())
                }
                _ => None,
            },
        )
        .is_ok();
    assert!(has_code, "borrowed code block must expose its text content");
    assert!(
        blocks.iter().any(|b| matches!(
            &b.kind,
            BlockKind::Heading { spans, .. } if spans.iter().any(|s| s.text.contains("Heading"))
        )),
        "cached heading block must preserve text"
    );
    assert!(
        blocks
            .iter()
            .any(|b| matches!(&b.kind, BlockKind::Table(_))),
        "cached table block must be present"
    );
}

#[test]
fn test_block_height_index_boundaries_zero_one_threshold_and_extreme_scroll() {
    // 0 blocks
    let empty_idx = BlockHeightIndex::from_blocks(&[], &[], 800.0);
    assert_eq!(empty_idx.block_count(), 0);
    assert_eq!(empty_idx.total_height(), 0.0);
    assert_eq!(
        empty_idx.visible_range(ScrollSnapshot::new(0.0, 600.0), DOC_OVERSCAN_PX),
        0..0
    );
    assert_eq!(empty_idx.spacers_for_range(&(0..0)), (0.0, 0.0));

    // 1 block
    let one_block = mapped(&[flush(vec![text("solo")], false, None, 0, None)], 800.0);
    let one_idx = BlockHeightIndex::from_blocks(&[], &one_block, 800.0);
    assert_eq!(one_idx.block_count(), 1);
    assert_eq!(
        one_idx.visible_range(ScrollSnapshot::new(0.0, 0.0), 0.0),
        0..1
    );

    // Threshold boundary: 119, 120 (non-virtual), 121 (virtual).
    // Note: each separated paragraph produces a content block plus a spacer block,
    // so build exact block counts via `BlockHeightIndex::from_blocks` and cache refresh.
    for count in [
        VIRTUALIZATION_BLOCK_THRESHOLD - 1,
        VIRTUALIZATION_BLOCK_THRESHOLD,
        VIRTUALIZATION_BLOCK_THRESHOLD + 1,
    ] {
        let mut md = String::new();
        for i in 0..count {
            md.push_str(&format!("# Heading {i}\n"));
        }
        let doc = Arc::new(Document::new(md));
        let ctx = plain_ctx(None);
        let mut cache = DocumentRenderCache::default();
        cache.refresh_with_doc(1, &doc, None, 800.0, &ctx);
        let (fm, blocks) = cache
            .get_if_matching_rev(1, None, 800.0, &ctx)
            .expect("cached blocks");
        let idx = cache.height_index().expect("height index");
        assert_eq!(idx.block_count(), blocks.len());
        assert!(idx.block_count() >= count);

        // Scroll far past end & NaN offset do not panic or yield inverted ranges.
        let past_end = idx.visible_range(ScrollSnapshot::new(1e9, 600.0), DOC_OVERSCAN_PX);
        assert!(past_end.start <= past_end.end && past_end.end <= blocks.len());
        let nan_scroll = idx.visible_range(ScrollSnapshot::new(f32::NAN, 0.0), DOC_OVERSCAN_PX);
        assert_eq!(nan_scroll.start, 0);

        let _elem =
            render_cached_document_virtual(fm, blocks, idx, ScrollSnapshot::new(0.0, 600.0), &ctx);
    }
}

#[test]
fn test_three_layer_cache_wrap_around_multi_match_per_block_empty_and_no_match() {
    let md = "alpha needle beta needle gamma.\n\nsecond needle line.\n";
    let doc = Arc::new(Document::new(md.to_string()));
    let path = PathBuf::from("/tmp/multi.md");
    let mut cache = DocumentRenderCache::default();

    // Two matches in paragraph 0 (block 0), spacer at block 1, one match in paragraph 1 (block 2).
    // `active_match_index` indexes matching blocks (0 -> block 0, 1 -> block 2).
    let ctx_0 = plain_ctx(Some(path.clone()))
        .with_search("needle")
        .with_active_match(0);
    cache.refresh_with_doc(1, &doc, Some(&path), 800.0, &ctx_0);
    assert_eq!(
        (
            cache.layer1_rebuilds(),
            cache.layer2_rebuilds(),
            cache.layer3_rebuilds()
        ),
        (1, 1, 1)
    );
    let (_, b0) = cache
        .get_if_matching_rev(1, Some(&path), 800.0, &ctx_0)
        .expect("cache hit");
    assert_eq!(marked_indices(b0), vec![0]);
    let BlockKind::Paragraph { spans, .. } = &b0[0].kind else {
        panic!("expected paragraph at block 0");
    };
    assert_eq!(
        spans.iter().filter(|s| s.search_highlight).count(),
        2,
        "both occurrences inside block 0 must be highlighted"
    );

    // Move active match to matching block 1 (paragraph 1 at block index 2).
    let ctx_1 = plain_ctx(Some(path.clone()))
        .with_search("needle")
        .with_active_match(1);
    cache.refresh_with_doc(1, &doc, Some(&path), 800.0, &ctx_1);
    assert_eq!(cache.layer1_rebuilds(), 1);
    assert_eq!(cache.layer2_rebuilds(), 1);
    let (_, b1) = cache
        .get_if_matching_rev(1, Some(&path), 800.0, &ctx_1)
        .expect("cache hit");
    assert_eq!(marked_indices(b1), vec![2]);

    // Wrap back to matching block 0.
    cache.refresh_with_doc(1, &doc, Some(&path), 800.0, &ctx_0);
    let (_, b_wrap) = cache
        .get_if_matching_rev(1, Some(&path), 800.0, &ctx_0)
        .expect("cache hit");
    assert_eq!(marked_indices(b_wrap), vec![0]);

    // No-match query produces zero scroll targets and skips Layer 1 & 2.
    let ctx_miss = plain_ctx(Some(path.clone()))
        .with_search("zzzz_not_found")
        .with_active_match(0);
    cache.refresh_with_doc(1, &doc, Some(&path), 800.0, &ctx_miss);
    let (_, b_miss) = cache
        .get_if_matching_rev(1, Some(&path), 800.0, &ctx_miss)
        .expect("cache hit");
    assert!(marked_indices(b_miss).is_empty());

    // Empty query clears all search highlights.
    let ctx_empty = plain_ctx(Some(path.clone())).with_search("");
    cache.refresh_with_doc(1, &doc, Some(&path), 800.0, &ctx_empty);
    assert_eq!(cache.layer1_rebuilds(), 1);
    assert_eq!(cache.layer2_rebuilds(), 1);
    let (_, b_empty) = cache
        .get_if_matching_rev(1, Some(&path), 800.0, &ctx_empty)
        .expect("cache hit");
    assert!(marked_indices(b_empty).is_empty());
}

#[test]
fn test_render_cached_document_borrowed_empty_document() {
    let doc = Arc::new(Document::new(String::new()));
    let ctx = plain_ctx(None);
    let mut cache = DocumentRenderCache::default();
    cache.refresh_with_doc(1, &doc, None, 800.0, &ctx);
    let (fm, blocks) = cache
        .get_if_matching_rev(1, None, 800.0, &ctx)
        .expect("cached empty");
    assert!(fm.is_empty() && blocks.is_empty());
    let elem = render_cached_document_borrowed(fm, blocks, &ctx);
    let _ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        iced::Size::new(800.0, 600.0),
        elem,
    );
}

#[test]
fn test_render_context_with_selection_does_not_invalidate_cache() {
    let store = SelectionStore::new();
    let doc = Arc::new(Document::new("# Title\n\nBody paragraph.".to_string()));
    let ctx_plain = plain_ctx(None);
    let ctx_sel = plain_ctx(None).with_selection(store.clone());
    assert!(ctx_plain.selection.is_none());
    assert!(ctx_sel.selection.is_some());

    let mut cache = DocumentRenderCache::default();
    cache.refresh_with_doc(1, &doc, None, 800.0, &ctx_plain);
    assert_eq!(cache.layer1_rebuilds(), 1);
    assert_eq!(cache.layer2_rebuilds(), 1);
    assert_eq!(cache.layer3_rebuilds(), 1);

    // Passing a SelectionStore must still hit all three cache layers.
    assert!(
        cache
            .get_if_matching_rev(1, None, 800.0, &ctx_sel)
            .is_some()
    );
    cache.refresh_with_doc(1, &doc, None, 800.0, &ctx_sel);
    assert_eq!(cache.layer1_rebuilds(), 1);
    assert_eq!(cache.layer2_rebuilds(), 1);
    assert_eq!(cache.layer3_rebuilds(), 1);
}

#[test]
fn test_collect_full_document_blocks_orders_ids_and_separators() {
    let md = "\
# Heading

Paragraph text.

```rust
let x = 1;
```

| H1 | H2 |
| --- | --- |
| A1 | A2 |

---
";
    let fm_rows = yaml::yaml_rows(&[("title".to_string(), "Doc".to_string())], 600.0);
    let events = crate::markdown::parse_markdown_to_events(md);
    let blocks = blocks_from_events(&events, 600.0, &plain_ctx(None));
    let collected = collect_full_document_blocks(&fm_rows, &blocks);

    let expected_ids: Vec<TextBlockId> = (0..collected.len()).map(TextBlockId).collect();
    let actual_ids: Vec<TextBlockId> = collected.iter().map(|(id, _, _)| *id).collect();
    assert_eq!(
        actual_ids, expected_ids,
        "block IDs must be strictly monotonic"
    );

    assert_eq!(
        collected[0],
        (TextBlockId(0), "title".to_string(), BlockSeparator::Tab)
    );
    assert_eq!(
        collected[1],
        (TextBlockId(1), "Doc".to_string(), BlockSeparator::Line)
    );
    assert_eq!(
        collected[2],
        (
            TextBlockId(2),
            "Heading".to_string(),
            BlockSeparator::Paragraph
        )
    );
    assert_eq!(
        collected[3],
        (
            TextBlockId(3),
            "Paragraph text.".to_string(),
            BlockSeparator::Paragraph
        )
    );
    assert_eq!(
        collected[4],
        (
            TextBlockId(4),
            "let x = 1;\n".to_string(),
            BlockSeparator::Paragraph
        )
    );
    assert_eq!(
        collected[5],
        (TextBlockId(5), "H1".to_string(), BlockSeparator::Tab)
    );
    assert_eq!(
        collected[6],
        (TextBlockId(6), "H2".to_string(), BlockSeparator::Line)
    );
    assert_eq!(
        collected[7],
        (TextBlockId(7), "A1".to_string(), BlockSeparator::Tab)
    );
    assert_eq!(
        collected[8],
        (TextBlockId(8), "A2".to_string(), BlockSeparator::Line)
    );
    assert_eq!(
        collected.len(),
        9,
        "separators and spacers consume zero IDs"
    );
}

#[test]
fn test_virtualized_render_populates_full_document_blocks_for_select_all() {
    let mut md = String::new();
    for i in 0..160 {
        md.push_str(&format!("Paragraph number {i}.\n\n"));
    }
    let doc = Arc::new(Document::new(md));
    let store = SelectionStore::new();
    let ctx = plain_ctx(None).with_selection(store.clone());
    let mut cache = DocumentRenderCache::default();
    cache.refresh_with_doc(1, &doc, None, 800.0, &ctx);

    let (fm, blocks) = cache
        .get_if_matching_rev(1, None, 800.0, &ctx)
        .expect("cached doc");
    assert!(blocks.len() > VIRTUALIZATION_BLOCK_THRESHOLD);
    let height_index = cache.height_index().expect("height index");

    let elem = render_cached_document_virtual(
        fm,
        blocks,
        height_index,
        ScrollSnapshot::new(0.0, 600.0),
        &ctx,
    );
    let _ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        iced::Size::new(800.0, 600.0),
        elem,
    );

    assert!(store.select_all(SelectionSurfaceId::MarkdownViewer));
    let copied = store
        .selected_text(SelectionSurfaceId::MarkdownViewer)
        .expect("full document selected");
    assert!(copied.contains("Paragraph number 0."));
    assert!(copied.contains("Paragraph number 159."));
}

#[test]
fn test_sync_selection_blocks_runs_once_per_full_layer3_rebuild() {
    let doc = Arc::new(Document::new("First alpha.\n\nSecond alpha.".to_string()));
    let store = SelectionStore::new();
    let ctx = plain_ctx(None).with_search("alpha").with_active_match(0);
    let mut cache = DocumentRenderCache::default();
    cache.refresh_with_doc(1, &doc, None, 800.0, &ctx);

    cache.sync_selection_blocks(&store);
    assert!(store.select_all(SelectionSurfaceId::MarkdownViewer));
    let initial = store
        .selected_text(SelectionSurfaceId::MarkdownViewer)
        .expect("selected");
    assert!(initial.contains("First alpha."));
    assert!(initial.contains("Second alpha."));

    // Advance active match (active-only patch): text unchanged, no overwrite needed.
    let ctx_next = plain_ctx(None).with_search("alpha").with_active_match(1);
    cache.refresh_with_doc(1, &doc, None, 800.0, &ctx_next);
    store.set_full_document_blocks(
        SelectionSurfaceId::MarkdownViewer,
        vec![(
            TextBlockId(0),
            "sentinel".to_string(),
            BlockSeparator::Paragraph,
        )],
    );
    cache.sync_selection_blocks(&store);
    assert!(store.select_all(SelectionSurfaceId::MarkdownViewer));
    assert_eq!(
        store
            .selected_text(SelectionSurfaceId::MarkdownViewer)
            .as_deref(),
        Some("sentinel"),
        "active-match-only patch must not trigger a full block re-sync"
    );

    // Changing doc revision triggers a full Layer 3 rebuild and re-syncs.
    let doc2 = Arc::new(Document::new("Updated doc.".to_string()));
    cache.refresh_with_doc(2, &doc2, None, 800.0, &plain_ctx(None));
    cache.sync_selection_blocks(&store);
    assert!(store.select_all(SelectionSurfaceId::MarkdownViewer));
    assert_eq!(
        store
            .selected_text(SelectionSurfaceId::MarkdownViewer)
            .as_deref(),
        Some("Updated doc.")
    );
}
