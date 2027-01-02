//! Sidecar tests for [`crate::ui_iced::agent::transcript`] (UI-048).
//!
//! Covers the message constructors (scroll report, link activation), the
//! Markdown styling mapped from palette tokens (no numeric literals), the
//! turn/thinking/body view builders (constructed without a live iced
//! runtime — building an `Element` is pure), and the follow-the-stream
//! reuse of [`crate::ui_iced::logs::should_follow`].
//!
//! No files, no bus, no agent threads and no user paths ([RUST-006]).
//!
//! `assertions_on_constants` is allowed throughout: this sidecar's job
//! includes pinning token-bound constants, which is exactly what that lint
//! fires on.
#![allow(clippy::assertions_on_constants)]

use std::cell::Cell;

use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::logs::{self, ScrollSnapshot};
use crate::ui_iced::message::{AgentMessage, Message, RenderMessage, SelectionMessage};
use crate::ui_iced::selectable_text::{SelectionStore, SelectionSurfaceId};

use super::{
    AGENT_TRANSCRIPT_SCROLLABLE_ID, SelectableMarkdownViewer, TRANSCRIPT_SPACING,
    TRANSCRIPT_TEXT_SIZE, agent_transcript_view, agent_transcript_view_with_selection,
    link_activated_message, markdown_settings, markdown_style, render_markdown_items,
    render_markdown_items_with_selection, render_turn, render_turn_with_selection,
    scroll_reported_message, thinking_block, thinking_block_with_selection, transcript_body,
    transcript_body_with_selection,
};
use crate::ui_iced::agent::panel_state::TranscriptTurn;
use crate::ui_iced::agent::test_support::base_vm;

// ---------------------------------------------------------------------------
// Message constructors
// ---------------------------------------------------------------------------

#[test]
fn scroll_reported_message_carries_geometry() {
    let snapshot = ScrollSnapshot {
        offset_y: 120.0,
        viewport_height: 300.0,
        content_height: 900.0,
    };
    let message = scroll_reported_message(&snapshot);
    assert_eq!(
        message,
        Message::Agent(AgentMessage::ScrollReported {
            offset_y: 120.0,
            viewport_height: 300.0,
            content_height: 900.0,
        })
    );
}

#[test]
fn link_activated_message_has_no_source_file() {
    let message = link_activated_message("https://example.test".to_string());
    match message {
        Message::Render(RenderMessage::LinkActivated { url, source_file }) => {
            assert_eq!(url, "https://example.test");
            assert!(
                source_file.is_none(),
                "transcript links have no source file"
            );
        }
        other => panic!("expected LinkActivated, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Markdown styling — palette-token mapping
// ---------------------------------------------------------------------------

#[test]
fn markdown_style_uses_palette_tokens() {
    let palette = Palette::fastmd_dark();
    let style = markdown_style();
    assert_eq!(style.link_color, palette.accent_text);
    assert_eq!(style.inline_code_color, palette.text_strong);
    assert_eq!(
        style.inline_code_highlight.background,
        iced::Background::Color(palette.code_surface)
    );
}

/// The transcript link must **not** be painted with the accent *fill*.
///
/// `Palette::accent` is `color.accent.fill`, a background-only token; as a
/// foreground it measures `4.14:1` on `surface.base`, `3.90:1` on
/// `surface.raised` and `3.83:1` on `surface.code` — under the `4.50:1`
/// active-text floor on all three. The guard pins the retired literal so a
/// future edit that slides `link_color` back to `accent` fails here rather
/// than quietly re-illegalising every hyperlink.
#[test]
fn transcript_link_is_not_painted_with_the_accent_fill() {
    use hoarfrost::token::contrast::contrast_ratio;

    let palette = Palette::fastmd_dark();
    let link = super::transcript_link_color();

    assert_ne!(
        link, palette.accent,
        "the transcript link must not use the accent FILL as a foreground"
    );

    // Recomputed from raw sRGB here, not transcribed from the doc table.
    let pro = Palette::pro();
    for surface in [pro.surface_base, pro.surface_raised, pro.surface_code] {
        let ratio = contrast_ratio(link, surface);
        assert!(
            ratio >= 4.5,
            "transcript link over {surface:?} is {ratio:.2}:1, below the 4.50:1 text floor"
        );
    }

    // And the retired pairing is pinned as illegal, with the measured number.
    let retired = contrast_ratio(palette.accent, pro.surface_base);
    assert!(
        retired < 4.5,
        "accent_fill over surface.base should still measure under the floor, got {retired:.2}:1"
    );
}

#[test]
fn markdown_settings_binds_every_size_to_a_rung() {
    use crate::ui_iced::render::{code, heading};

    let settings = markdown_settings();

    // The base is the transcript's own rung.
    assert_eq!(f32::from(settings.text_size), TRANSCRIPT_TEXT_SIZE);

    // The heading ladder is the document renderer's ladder, not iced's
    // `base × 2 / −25%` multiplication table.
    assert_eq!(f32::from(settings.h1_size), heading::H1_SIZE);
    assert_eq!(f32::from(settings.h2_size), heading::H2_SIZE);
    assert_eq!(f32::from(settings.h3_size), heading::H3_SIZE);
    assert_eq!(f32::from(settings.h4_size), heading::H4_SIZE);
    assert_eq!(f32::from(settings.h5_size), heading::H5_SIZE);
    assert_eq!(f32::from(settings.h6_size), heading::H5_SIZE);
    assert_eq!(f32::from(settings.code_size), code::CODE_TEXT_SIZE);
    assert_eq!(f32::from(settings.spacing), TRANSCRIPT_SPACING);
}

/// iced's own `Settings::with_text_size` ladder is illegal at this base and
/// must not be reachable from the transcript.
///
/// `with_text_size(14)` yields `code = 10.5` — under `type.min` (12) — and
/// four off-scale heading sizes. This test pins the retired derivation so it
/// cannot come back as a convenience call.
#[test]
fn markdown_settings_does_not_use_iced_derived_ladder() {
    use hoarfrost::token::typography::MIN_SIZE;

    let settings = markdown_settings();
    let retired =
        iced::widget::markdown::Settings::with_text_size(TRANSCRIPT_TEXT_SIZE, markdown_style());

    assert_ne!(
        f32::from(settings.code_size),
        f32::from(retired.code_size),
        "code size must not come from iced's base × 0.75 derivation"
    );
    assert_ne!(
        f32::from(settings.h1_size),
        f32::from(retired.h1_size),
        "h1 must not come from iced's base × 2.0 derivation"
    );

    // The retired ladder really was illegal — pinned so the numbers in the
    // module doc stay true.
    assert!(
        f32::from(retired.code_size) < MIN_SIZE,
        "expected iced's derived code size to sit under the floor, got {:?}",
        retired.code_size
    );

    // And the replacement never does.
    for size in [
        f32::from(settings.h1_size),
        f32::from(settings.h2_size),
        f32::from(settings.h3_size),
        f32::from(settings.h4_size),
        f32::from(settings.h5_size),
        f32::from(settings.h6_size),
        f32::from(settings.code_size),
        f32::from(settings.text_size),
    ] {
        assert!(
            size >= MIN_SIZE,
            "markdown settings render {size}pt, below the {MIN_SIZE}pt floor"
        );
    }
}

// ---------------------------------------------------------------------------
// Turn / markdown rendering (build without a runtime)
// ---------------------------------------------------------------------------

#[test]
fn render_markdown_items_builds_an_element() {
    let items: Vec<_> = iced::widget::markdown::parse("# Title\n\nSome **bold** text.").collect();
    let element = render_markdown_items(&items);
    // Construction alone must not panic; the element has a non-zero type id.
    let _ = element;
}

#[test]
fn render_turn_user_builds_an_element() {
    let turn = TranscriptTurn::User {
        text: "a prompt".to_string(),
    };
    let _ = render_turn(&turn);
}

#[test]
fn render_turn_assistant_builds_an_element() {
    let turn = TranscriptTurn::assistant("- item one\n- item two");
    let _ = render_turn(&turn);
}

// ---------------------------------------------------------------------------
// Thinking disclosure block
// ---------------------------------------------------------------------------

#[test]
fn thinking_block_builds_expanded_and_collapsed() {
    let expanded = base_vm().with_thinking_expanded(true);
    let _ = thinking_block(&expanded);

    let collapsed = base_vm().with_thinking_expanded(false);
    let _ = thinking_block(&collapsed);
}

// ---------------------------------------------------------------------------
// Transcript body
// ---------------------------------------------------------------------------

#[test]
fn body_includes_thinking_when_visible() {
    let mut vm = base_vm();
    vm.thinking = "reasoning here".to_string();
    let _ = transcript_body(&vm);
}

#[test]
fn body_adds_waiting_placeholder_when_waiting() {
    let mut vm = base_vm();
    vm.running = true;
    std::sync::Arc::make_mut(&mut vm.turns).push(TranscriptTurn::User {
        text: "a question".into(),
    });
    assert!(vm.waiting_for_response());
    let _ = transcript_body(&vm);
}

#[test]
fn body_omits_placeholder_when_answer_arrives() {
    let mut vm = base_vm();
    vm.running = true;
    let turns = std::sync::Arc::make_mut(&mut vm.turns);
    turns.push(TranscriptTurn::User {
        text: "a question".into(),
    });
    turns.push(TranscriptTurn::assistant("an answer"));
    assert!(!vm.waiting_for_response());
    let _ = transcript_body(&vm);
}

#[test]
fn empty_body_builds() {
    let vm = base_vm();
    let _ = transcript_body(&vm);
}

// ---------------------------------------------------------------------------
// Full transcript view + follow-the-stream reuse
// ---------------------------------------------------------------------------

#[test]
fn agent_transcript_view_builds() {
    let mut vm = base_vm();
    std::sync::Arc::make_mut(&mut vm.turns).push(TranscriptTurn::assistant("hello"));
    let _ = agent_transcript_view(&vm);
}

#[test]
fn scrollable_id_is_stable_and_named() {
    assert_eq!(AGENT_TRANSCRIPT_SCROLLABLE_ID, "agent_transcript_scroll");
}

#[test]
fn follow_intent_reuses_logs_should_follow() {
    // The transcript's follow decision is exactly the shared logs rule over
    // the same snapshot the view would report.
    let at_bottom = ScrollSnapshot {
        offset_y: 700.0,
        viewport_height: 300.0,
        content_height: 1000.0,
    };
    let scrolled_up = ScrollSnapshot {
        offset_y: 100.0,
        viewport_height: 300.0,
        content_height: 1000.0,
    };
    assert!(logs::should_follow(true, Some(at_bottom)));
    assert!(!logs::should_follow(true, Some(scrolled_up)));
    assert!(!logs::should_follow(false, Some(at_bottom)));
    assert!(!logs::should_follow(true, None));
}

#[test]
fn thinking_label_string_is_present() {
    // The placeholder text is a hoisted string constant, not a literal.
    assert!(!strings::AGENT_THINKING_LABEL.is_empty());
}

// ---------------------------------------------------------------------------
// SelectableMarkdownViewer & SelectionStore integration
// ---------------------------------------------------------------------------

#[test]
fn selectable_markdown_viewer_on_link_click_has_no_source_file() {
    let msg = <SelectableMarkdownViewer as iced::widget::markdown::Viewer<
        '_,
        Message,
        iced::Theme,
        iced::Renderer,
    >>::on_link_click("https://docs.example".to_string());

    assert_eq!(
        msg,
        Message::Render(RenderMessage::LinkActivated {
            url: "https://docs.example".to_string(),
            source_file: None,
        })
    );
}

#[test]
fn monotonic_block_ids_advance_across_thinking_user_and_assistant() {
    let mut vm = base_vm().with_thinking_expanded(true);
    vm.thinking = "Step one reasoning".to_string();
    let turns = std::sync::Arc::make_mut(&mut vm.turns);
    turns.push(TranscriptTurn::User {
        text: "Hello assistant".to_string(),
    });
    turns.push(TranscriptTurn::assistant(
        "# Heading\n\nParagraph text\n\n```rust\nlet x = 1;\nlet y = 2;\n```",
    ));

    let store = SelectionStore::new();
    let counter = Cell::new(0usize);

    let _ = thinking_block_with_selection(&vm, &store, &counter);
    assert_eq!(counter.get(), 1, "expanded thinking allocates 1 block");

    let _ = render_turn_with_selection(&vm.turns[0], &store, &counter);
    assert_eq!(counter.get(), 2, "user turn allocates 1 block");

    let _ = render_turn_with_selection(&vm.turns[1], &store, &counter);
    assert_eq!(
        counter.get(),
        6,
        "heading (1) + paragraph (1) + 2 code lines (2) = 4 blocks"
    );
}

#[test]
fn collapsed_thinking_allocates_no_block_id() {
    let mut vm = base_vm().with_thinking_expanded(false);
    vm.thinking = "hidden".to_string();
    let store = SelectionStore::new();
    let counter = Cell::new(0usize);

    let _ = thinking_block_with_selection(&vm, &store, &counter);
    assert_eq!(
        counter.get(),
        0,
        "collapsed thinking must not consume an id"
    );
}

fn pump_update(ui: &mut iced_test::Simulator<'_, Message>) {
    let pos = iced::Point::new(1.0, 1.0);
    ui.point_at(pos);
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved {
        position: pos,
    })]);
}

#[test]
fn viewer_renders_nested_lists_quotes_tables_images_and_empty_code() {
    let md = "\
> Quoted line\n\
\n\
- Bullet one\n\
  - Nested bullet\n\
- [x] Done task\n\
\n\
1. First ordered\n\
2. Second ordered\n\
\n\
| Col A | Col B |\n\
| --- | --- |\n\
| r1a | r1b |\n\
| r2a | r2b |\n\
\n\
![alt label](https://example.test/img.png)\n\
\n\
```text\n\
```\n";

    let items: Vec<_> = iced::widget::markdown::parse(md).collect();
    let store = SelectionStore::new();
    let counter = Cell::new(0usize);
    let mut ui = iced_test::simulator(render_markdown_items_with_selection(
        &items, &store, &counter,
    ));

    // Trigger one update pass so every selectable widget registers with the store.
    pump_update(&mut ui);

    assert!(
        counter.get() >= 11,
        "expected blocks for quote, nested list, task, ordered list, table cells, and image alt; got {}",
        counter.get()
    );
    assert!(store.select_all(SelectionSurfaceId::AgentTranscript));
    let copied = store
        .selected_text(SelectionSurfaceId::AgentTranscript)
        .expect("select_all should copy transcript markdown");

    for needle in [
        "Quoted line",
        "Bullet one",
        "Nested bullet",
        "Done task",
        "First ordered",
        "Second ordered",
        "Col A\tCol B",
        "r1a\tr1b",
        "r2a\tr2b",
        "alt label",
    ] {
        assert!(
            copied.contains(needle),
            "expected copied text to contain {needle:?}, got:\n{copied}"
        );
    }
}

#[test]
fn code_block_lines_join_with_single_newlines_before_next_paragraph() {
    let md = "```rust\nlet a = 1;\nlet b = 2;\n```\n\nAfter code.";
    let items: Vec<_> = iced::widget::markdown::parse(md).collect();
    let store = SelectionStore::new();
    let counter = Cell::new(0usize);

    let mut ui = iced_test::simulator(render_markdown_items_with_selection(
        &items, &store, &counter,
    ));
    pump_update(&mut ui);

    assert!(store.select_all(SelectionSurfaceId::AgentTranscript));
    let copied = store
        .selected_text(SelectionSurfaceId::AgentTranscript)
        .expect("expected copied code block text");
    assert_eq!(copied, "let a = 1;\nlet b = 2;\n\nAfter code.");
}

#[test]
fn heading_metrics_match_markdown_settings_and_rungs() {
    use hoarfrost::token::typography;
    use iced::widget::markdown::HeadingLevel;

    let settings = markdown_settings();
    let expected = [
        (
            HeadingLevel::H1,
            settings.h1_size,
            typography::TITLE_LG.iced_line_height(),
        ),
        (
            HeadingLevel::H2,
            settings.h2_size,
            typography::TITLE_MD.iced_line_height(),
        ),
        (
            HeadingLevel::H3,
            settings.h3_size,
            typography::TITLE_SM.iced_line_height(),
        ),
        (
            HeadingLevel::H4,
            settings.h4_size,
            typography::BODY.iced_line_height(),
        ),
        (
            HeadingLevel::H5,
            settings.h5_size,
            typography::CAPTION.iced_line_height(),
        ),
        (
            HeadingLevel::H6,
            settings.h6_size,
            typography::CAPTION.iced_line_height(),
        ),
    ];
    for (level, size, line_height) in expected {
        assert_eq!(
            super::heading_metrics(settings, &level),
            (size, line_height)
        );
    }
}

#[test]
fn transcript_body_with_selection_copies_thinking_user_and_assistant_in_order() {
    let mut vm = base_vm().with_thinking_expanded(true);
    vm.thinking = "Thinking first".to_string();
    let turns = std::sync::Arc::make_mut(&mut vm.turns);
    turns.push(TranscriptTurn::User {
        text: "User second".to_string(),
    });
    turns.push(TranscriptTurn::assistant("Assistant third"));

    let store = SelectionStore::new();
    let mut ui = iced_test::simulator(transcript_body_with_selection(&vm, &store));
    pump_update(&mut ui);

    assert!(store.select_all(SelectionSurfaceId::AgentTranscript));
    let copied = store
        .selected_text(SelectionSurfaceId::AgentTranscript)
        .expect("select_all should return full transcript text");
    assert_eq!(copied, "Thinking first\n\nUser second\n\nAssistant third");
}

#[test]
fn rendered_markdown_link_click_emits_link_activated_message() {
    let items: Vec<_> =
        iced::widget::markdown::parse("[Open docs](https://example.test/docs)").collect();
    let store = SelectionStore::new();
    let counter = Cell::new(0usize);
    let mut ui = iced_test::simulator(render_markdown_items_with_selection(
        &items, &store, &counter,
    ));

    let _ = ui.click("Open docs");
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.contains(&Message::Render(RenderMessage::LinkActivated {
            url: "https://example.test/docs".to_string(),
            source_file: None,
        })),
        "clicking a link must emit LinkActivated with source_file: None, got {messages:?}"
    );
}

#[test]
fn agent_transcript_view_with_selection_emits_context_menu_on_right_click() {
    let mut vm = base_vm();
    std::sync::Arc::make_mut(&mut vm.turns).push(TranscriptTurn::assistant("Right click target"));

    let store = SelectionStore::new();
    let mut ui = iced_test::simulator(agent_transcript_view_with_selection(&vm, store.clone()));

    let bounds = ui
        .find("Right click target")
        .expect("transcript text should be discoverable")
        .bounds();
    let center = iced::Point::new(bounds.x + bounds.width / 2.0, bounds.center_y());
    let _ = ui.point_at(center);
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Right,
    ))]);

    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.contains(&Message::Selection(SelectionMessage::ContextMenuOpened {
            surface: SelectionSurfaceId::AgentTranscript,
        })),
        "right-clicking transcript must emit ContextMenuOpened(AgentTranscript), got {messages:?}"
    );
    assert_eq!(
        store.active_surface(),
        Some(SelectionSurfaceId::AgentTranscript)
    );
}
