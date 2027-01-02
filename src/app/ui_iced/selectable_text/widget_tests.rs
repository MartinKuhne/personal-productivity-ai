//! Unit tests for [`super`] — selection store, hit-testing, link preservation, and scope shortcuts.

use super::*;
use iced::advanced::text::Span;
use iced::widget::column;
use iced_test::Simulator;

fn test_paragraph(text: &str, width: f32) -> GraphicsParagraph {
    GraphicsParagraph::with_text(iced::advanced::Text {
        content: text,
        bounds: Size::new(width, f32::INFINITY),
        size: Pixels(14.0),
        line_height: LineHeight::default(),
        font: iced::Font::DEFAULT,
        align_x: Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::Word,
    })
}

#[test]
fn test_store_select_all_prefers_full_document_blocks() {
    let store = SelectionStore::new();
    let surface = SelectionSurfaceId::MarkdownViewer;

    // Register only a visible slice.
    store.register_block(
        surface,
        TextBlockId(2),
        Rectangle::new(Point::ORIGIN, Size::new(100.0, 20.0)),
        "Visible only",
        BlockSeparator::Paragraph,
    );
    assert!(store.select_all(surface));
    assert_eq!(
        store.selected_text(surface).as_deref(),
        Some("Visible only")
    );

    // Provide full-document blocks for virtualized Ctrl+A.
    store.set_full_document_blocks(
        surface,
        vec![
            (
                TextBlockId(0),
                "First".to_string(),
                BlockSeparator::Paragraph,
            ),
            (TextBlockId(1), "Second".to_string(), BlockSeparator::Line),
            (
                TextBlockId(2),
                "Visible only".to_string(),
                BlockSeparator::Paragraph,
            ),
        ],
    );
    assert!(store.select_all(surface));
    assert_eq!(
        store.selected_text(surface).as_deref(),
        Some("First\n\nSecond\nVisible only")
    );

    store.clear_surface(SelectionSurfaceId::AgentTranscript);
    assert!(store.has_selection(surface));

    store.clear_surface(surface);
    assert!(!store.has_selection(surface));
    assert_eq!(store.active_surface(), None);
}

#[test]
fn test_buffer_hit_maps_multiline_offsets_flat() {
    let text = "line one\nline two\nline three";
    let paragraph = test_paragraph(text, 400.0);
    let buffer = paragraph.buffer();

    let offset_line0 = buffer_hit_to_flat_offset(buffer, text, Point::new(0.0, 2.0)).unwrap();
    assert_eq!(offset_line0, 0);

    // Hit the second explicit line well below the first line.
    let line1_y = buffer
        .layout_runs()
        .find(|r| r.line_i == 1)
        .map(|r| r.line_top + r.line_height / 2.0)
        .expect("second line run");
    let offset_line1 = buffer_hit_to_flat_offset(buffer, text, Point::new(2.0, line1_y)).unwrap();
    assert!(
        offset_line1 >= "line one\n".len(),
        "expected offset in line 1, got {offset_line1}"
    );

    let quads = selection_highlight_quads(buffer, 0, text.len());
    assert!(
        quads.len() >= 3,
        "expected at least one quad per line, got {}",
        quads.len()
    );
}

#[test]
fn test_selectable_rich_preserves_link_click_and_suppresses_on_drag() {
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Msg {
        Link(String),
        Ctx,
    }

    let store = SelectionStore::new();
    let surface = SelectionSurfaceId::MarkdownViewer;
    let rich: SelectableRich<'_, String, Msg, iced::Theme, iced::Renderer> = selectable_rich(vec![
        Span::new("Click me").link("https://example.com".to_string()),
    ])
    .size(14.0)
    .surface(surface)
    .block_id(TextBlockId(0))
    .store(store.clone())
    .on_link_click(Msg::Link);

    let scoped = selectable_scope(surface, store.clone(), rich).on_context_menu(Msg::Ctx);
    let mut ui = Simulator::with_size(iced::Settings::default(), Size::new(240.0, 60.0), scoped);
    let info = ui
        .find("Click me")
        .expect("SelectableRich must expose text via Widget::operate");
    let start = Point::new(info.bounds().x + 4.0, info.bounds().center_y());

    // Plain click fires link and leaves no selection.
    let _ = ui.click(start);
    let messages: Vec<Msg> = ui.into_messages().collect();
    assert_eq!(messages, vec![Msg::Link("https://example.com".to_string())]);
    assert!(!store.has_selection(surface));

    // Drag past threshold suppresses link click and selects text.
    let rich2: SelectableRich<'_, String, Msg, iced::Theme, iced::Renderer> =
        selectable_rich(vec![
            Span::new("Click me").link("https://example.com".to_string()),
        ])
        .size(14.0)
        .surface(surface)
        .block_id(TextBlockId(0))
        .store(store.clone())
        .on_link_click(Msg::Link);
    let scoped2 = selectable_scope(surface, store.clone(), rich2);
    let mut ui2 = Simulator::with_size(iced::Settings::default(), Size::new(240.0, 60.0), scoped2);
    let info2 = ui2.find("Click me").unwrap();
    let press = Point::new(info2.bounds().x + 2.0, info2.bounds().center_y());
    let drag_end = Point::new(
        info2.bounds().x + info2.bounds().width - 2.0,
        info2.bounds().center_y(),
    );

    ui2.point_at(press);
    ui2.simulate([Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Left,
    ))]);
    ui2.point_at(drag_end);
    ui2.simulate([
        Event::Mouse(mouse::Event::CursorMoved { position: drag_end }),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);
    let drag_messages: Vec<Msg> = ui2.into_messages().collect();
    assert!(
        drag_messages.is_empty(),
        "dragging past threshold must suppress link click, got {drag_messages:?}"
    );
    assert!(
        store.has_selection(surface),
        "dragging across text must produce a selection"
    );
}

#[test]
fn test_selectable_scope_cross_block_drag_and_ctrl_a_ctrl_c() {
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Msg {
        Copied,
        SelectAll,
        ContextMenu,
    }

    let store = SelectionStore::new();
    let surface = SelectionSurfaceId::AgentTranscript;

    let content = column![
        selectable_text::<Msg, iced::Theme, iced::Renderer>("First block")
            .size(14.0)
            .surface(surface)
            .block_id(TextBlockId(0))
            .separator(BlockSeparator::Paragraph)
            .store(store.clone()),
        selectable_text::<Msg, iced::Theme, iced::Renderer>("Second block")
            .size(14.0)
            .surface(surface)
            .block_id(TextBlockId(1))
            .separator(BlockSeparator::Paragraph)
            .store(store.clone()),
    ]
    .spacing(12.0);

    let scoped = selectable_scope(surface, store.clone(), content)
        .on_copy(Msg::Copied)
        .on_select_all(Msg::SelectAll)
        .on_context_menu(Msg::ContextMenu);

    let mut ui = Simulator::with_size(iced::Settings::default(), Size::new(300.0, 120.0), scoped);
    let first = ui.find("First block").unwrap().bounds();
    let second = ui.find("Second block").unwrap().bounds();

    // Drag from first block to second block.
    let end = Point::new(second.x + second.width - 2.0, second.center_y());
    ui.point_at(Point::new(first.x + 2.0, first.center_y()));
    ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Left,
    ))]);
    ui.point_at(end);
    ui.simulate([
        Event::Mouse(mouse::Event::CursorMoved { position: end }),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);

    let selected = store
        .selected_text(surface)
        .expect("cross-block drag must yield selected text");
    assert!(
        selected.contains("First") && selected.contains("Second"),
        "unexpected selection: {selected:?}"
    );

    // Ctrl+A and Ctrl+C trigger callbacks.
    ui.simulate([
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character("a".into()),
            modified_key: keyboard::Key::Character("a".into()),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyA),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::COMMAND,
            text: None,
            repeat: false,
        }),
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character("c".into()),
            modified_key: keyboard::Key::Character("c".into()),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyC),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::COMMAND,
            text: None,
            repeat: false,
        }),
    ]);

    let messages: Vec<Msg> = ui.into_messages().collect();
    assert!(
        messages.contains(&Msg::SelectAll),
        "missing SelectAll in {messages:?}"
    );
    assert!(
        messages.contains(&Msg::Copied),
        "missing Copied in {messages:?}"
    );
    assert_eq!(
        store.selected_text(surface).as_deref(),
        Some("First block\n\nSecond block")
    );
}
