//! Unit tests for the fenced code-block mapping.

use super::*;
use crate::ui::theme::Palette;
use crate::ui_iced::message::RenderMessage;

fn model(language: Option<&str>, content: &str) -> CodeBlockModel {
    code_block_model(language, content)
}

#[test]
fn test_model_keeps_language_and_content_verbatim() {
    let m = model(Some("rust"), "fn main() {}\n");
    assert_eq!(m.language.as_deref(), Some("rust"));
    assert_eq!(m.content.as_ref(), "fn main() {}\n");
}

#[test]
fn test_model_without_a_language_has_none() {
    let m = model(None, "plain");
    assert_eq!(m.language, None);
    assert_eq!(m.content.as_ref(), "plain");
}

#[test]
fn test_empty_fence_still_produces_a_model() {
    let m = model(Some("txt"), "");
    assert_eq!(m.content.as_ref(), "");
    assert!(has_language_caption(&m));
}

#[test]
fn test_copy_message_carries_the_exact_content() {
    let m = model(Some("rs"), "let x = 1;\nlet y = 2;\n");
    assert_eq!(
        m.copy_message,
        Message::Render(RenderMessage::CopyCodeRequested {
            content: "let x = 1;\nlet y = 2;\n".to_string(),
        })
    );
}

#[test]
fn test_copy_message_content_matches_the_model_content() {
    let m = model(Some("sh"), "echo hello\n");
    match &m.copy_message {
        Message::Render(RenderMessage::CopyCodeRequested { content }) => {
            assert_eq!(
                content.as_str(),
                m.content.as_ref(),
                "the clipboard payload is the block"
            );
        }
        other => panic!("expected the render channel, got {other:?}"),
    }
}

#[test]
fn test_language_caption_rules() {
    assert!(
        !has_language_caption(&model(None, "x")),
        "no language → no caption"
    );
    assert!(
        !has_language_caption(&model(Some(""), "x")),
        "empty language tag → no caption"
    );
    assert!(has_language_caption(&model(Some("toml"), "x")));
}

#[test]
fn test_code_block_builds_with_a_caption() {
    let element = code_block(&model(Some("rust"), "fn main() {}"));
    let _ = element;
}

#[test]
fn test_code_block_builds_without_a_caption() {
    let element = code_block(&model(None, "no language here"));
    let _ = element;
}

#[test]
fn test_code_block_builds_for_empty_content() {
    let element = code_block(&model(Some("md"), ""));
    let _ = element;
}

#[test]
fn test_code_block_builds_for_multiline_content() {
    let content = "line one\nline two\nline three\n";
    let element = code_block(&model(Some("text"), content));
    let _ = element;
}

#[test]
fn test_code_surface_and_border_are_palette_tokens() {
    // No numeric colour literal may appear in the render layer:
    // the panel's colours must be exactly the palette's tokens.
    let palette = Palette::fastmd_dark();
    let _surface = palette.code_surface;
    let _border = palette.border;
    const { assert!(CODE_BORDER_WIDTH > 0.0) };
    const { assert!(CODE_BORDER_RADIUS >= 0.0) };
}

#[test]
fn test_copy_icon_string_is_the_shared_phosphor_constant() {
    // The button label must come from `strings`, not a literal.
    assert!(!strings::ICON_COPY.is_empty());
    assert_eq!(strings::CODE_COPY_BUTTON_TOOLTIP, "Copy code");
}

#[test]
fn test_code_block_borrowed_empty_unicode_and_highlighted() {
    let empty = model(None, "");
    let _ = code_block_borrowed(&empty);

    let mut unicode = model(Some("rust"), "let café = \"日本語 🎉\";\n");
    let _ = code_block_borrowed(&unicode);

    unicode.highlight_spans = Some(vec![crate::ui_iced::render::SpanModel {
        text: "let café".to_string(),
        size: CODE_TEXT_SIZE,
        color: Palette::fastmd_dark().text,
        font: Font::MONOSPACE,
        highlight: None,
        search_highlight: false,
        underline: false,
        strikethrough: false,
        link: None,
    }]);
    let _ = code_block_borrowed(&unicode);
}

#[test]
fn test_code_plain_text_and_selectable_code_blocks() {
    use crate::ui_iced::selectable_text::{
        BlockSeparator, SelectionStore, SelectionSurfaceId, TextBlockId,
    };

    let plain = model(Some("rust"), "fn main() {}");
    assert_eq!(code_plain_text(&plain), "fn main() {}");

    let highlighted = code_block_model_with_search(
        Some("rust"),
        "fn main() {}",
        Some("main"),
        true,
        Palette::fastmd_dark(),
    );
    assert_eq!(code_plain_text(&highlighted), "fn main() {}");

    let store = SelectionStore::new();
    let target = SelectionTarget::new(
        &store,
        SelectionSurfaceId::MarkdownViewer,
        TextBlockId(5),
        BlockSeparator::Paragraph,
    );
    let _owned_plain = code_block_with_selection(&plain, Some(target));
    let _owned_hi = code_block_with_selection(&highlighted, Some(target));

    let borrowed = code_block_borrowed_with_selection(&highlighted, Some(target));
    let mut ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        iced::Size::new(400.0, 120.0),
        borrowed,
    );
    ui.click(iced::Point::new(1.0, 1.0))
        .expect("click triggers update");
    assert!(store.select_all(SelectionSurfaceId::MarkdownViewer));
    assert_eq!(
        store
            .selected_text(SelectionSurfaceId::MarkdownViewer)
            .as_deref(),
        Some("fn main() {}")
    );
}
