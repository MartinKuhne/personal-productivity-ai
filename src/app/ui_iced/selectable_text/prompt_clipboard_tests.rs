//! Unit tests for [`super`] — clipboard normalization and prompt wrapper widget.

use super::*;
use crate::ui_iced::selectable_text::model::{
    SelectionSurfaceId, TextBlockId, TextPosition, TextSelection,
};
use hoarfrost::widget::text_input::{InputKind, TextInput};
use iced::advanced::widget::Tree;
use iced::widget::text;
use iced_test::Simulator;

struct MockClipboard {
    read_value: Option<String>,
    written: Option<(clipboard::Kind, String)>,
}

impl Clipboard for MockClipboard {
    fn read(&self, _kind: clipboard::Kind) -> Option<String> {
        self.read_value.clone()
    }

    fn write(&mut self, kind: clipboard::Kind, contents: String) {
        self.written = Some((kind, contents));
    }
}

#[test]
fn test_normalized_clipboard_normalizes_reads_and_passes_writes_through() {
    let mut inner = MockClipboard {
        read_value: Some("line1\r\nline2\t\tline3\x00!".to_string()),
        written: None,
    };
    {
        let mut decorated = NormalizedClipboard(&mut inner);
        assert_eq!(
            decorated.read(clipboard::Kind::Standard),
            Some("line1 line2 line3!".to_string())
        );
        decorated.write(clipboard::Kind::Standard, "a\nb".to_string());
    }
    assert_eq!(
        inner.written,
        Some((clipboard::Kind::Standard, "a\nb".to_string()))
    );
}

#[test]
fn test_normalized_clipboard_preserves_none() {
    let mut inner = MockClipboard {
        read_value: None,
        written: None,
    };
    let decorated = NormalizedClipboard(&mut inner);
    assert_eq!(decorated.read(clipboard::Kind::Standard), None);
}

#[test]
fn test_read_prompt_cursor_never_panics_on_unexpected_tree() {
    let dummy: Element<'_, ()> = text("not an input").into();
    let tree = Tree::new(&dummy);
    let (selection, cursor_pos) = read_prompt_cursor::<iced::Renderer>(&tree, "abc");
    assert_eq!(selection, None);
    assert_eq!(cursor_pos, 3);
}

#[test]
fn test_prompt_wrapper_clears_store_and_preserves_text_input_selector() {
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Msg {
        Input(String),
        Ctx(Option<(usize, usize)>, usize),
    }

    let store = SelectionStore::new();
    store.set_selection(TextSelection::new(
        SelectionSurfaceId::MarkdownViewer,
        TextPosition::new(TextBlockId(0), 0),
        TextPosition::new(TextBlockId(0), 4),
    ));
    assert!(store.has_selection(SelectionSurfaceId::MarkdownViewer));

    let input: TextInput<'_, Msg, iced::Theme, iced::Renderer> = TextInput::new(
        InputKind::TextEntry,
        "Prompt",
        "hello world",
        Msg::Input,
        "test_prompt_input",
    );
    let wrapped =
        prompt_input_wrapper(input, "hello world", store.clone()).on_context_menu(Msg::Ctx);

    let mut ui = Simulator::with_size(
        iced::Settings::default(),
        iced::Size::new(300.0, 60.0),
        wrapped,
    );
    let info = ui
        .find(iced_test::selector::id("test_prompt_input"))
        .expect("PROMPT_INPUT_ID must remain discoverable through PromptInputWrapper");
    let center = info.bounds().center();

    // Right-click reports cursor/selection state and clears read-only selection.
    ui.point_at(center);
    ui.simulate([
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Right)),
    ]);
    assert!(!store.has_selection(SelectionSurfaceId::MarkdownViewer));
    let messages: Vec<Msg> = ui.into_messages().collect();
    assert!(
        messages.iter().any(|m| matches!(m, Msg::Ctx(_, _))),
        "expected context-menu message, got {messages:?}"
    );
}
