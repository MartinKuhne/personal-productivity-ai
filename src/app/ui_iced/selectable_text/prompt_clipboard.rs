//! Single-line clipboard normalization and prompt right-click wrapper widget.
//!
//! Unit tests live in the sibling `prompt_clipboard_tests.rs` sidecar.

#[cfg(test)]
#[path = "prompt_clipboard_tests.rs"]
mod tests;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{self, Tree, Widget};
use iced::advanced::{Clipboard, Shell, clipboard, overlay};
use iced::mouse;
use iced::widget::text_input;
use iced::{Element, Event, Length, Rectangle, Size, Vector};

use super::model::normalize_single_line_paste;
use super::widget::SelectionStore;

/// Clipboard decorator that normalizes reads for single-line inputs while forwarding writes unchanged.
pub struct NormalizedClipboard<'a>(pub &'a mut dyn Clipboard);

impl Clipboard for NormalizedClipboard<'_> {
    fn read(&self, kind: clipboard::Kind) -> Option<String> {
        self.0
            .read(kind)
            .map(|raw| normalize_single_line_paste(&raw))
    }

    fn write(&mut self, kind: clipboard::Kind, contents: String) {
        self.0.write(kind, contents);
    }
}

/// Callback invoked on right-click inside the prompt input with `(selection, cursor_pos)`.
type PromptContextMenuHandler<'a, Message> =
    Box<dyn Fn(Option<(usize, usize)>, usize) -> Message + 'a>;

/// Safely attempts to downcast a tree node's internal state without panicking.
fn try_downcast_state<T: 'static>(node: &Tree) -> Option<&T> {
    match &node.state {
        widget::tree::State::Some(boxed) => boxed.downcast_ref::<T>(),
        widget::tree::State::None => None,
    }
}

/// Extracts `(selection, cursor_pos)` from a wrapped `hoarfrost::TextInput`'s inner `iced::widget::text_input::State`.
///
/// Uses `downcast_ref` guards and never panics if the wrapped tree layout differs.
fn read_prompt_cursor<Renderer>(tree: &Tree, current_value: &str) -> (Option<(usize, usize)>, usize)
where
    Renderer: iced::advanced::text::Renderer,
{
    let value = text_input::Value::new(current_value);
    let state = tree.children.first().and_then(|hoarfrost_node| {
        hoarfrost_node
            .children
            .first()
            .and_then(try_downcast_state::<text_input::State<Renderer::Paragraph>>)
            .or_else(|| {
                try_downcast_state::<text_input::State<Renderer::Paragraph>>(hoarfrost_node)
            })
    });

    let Some(state) = state else {
        return (None, value.len());
    };

    let cursor = state.cursor();
    let selection = cursor.selection(&value);
    let cursor_pos = match cursor.state(&value) {
        text_input::cursor::State::Index(idx) => idx,
        text_input::cursor::State::Selection { end, .. } => end,
    };

    (selection, cursor_pos)
}

/// Wraps `content` in a [`PromptInputWrapper`] that normalizes paste reads, clears read-only selection on focus/click, and reports right-click cursor state.
#[must_use]
pub fn prompt_input_wrapper<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    current_value: impl Into<String>,
    selection_store: SelectionStore,
) -> PromptInputWrapper<'a, Message, Theme, Renderer> {
    PromptInputWrapper::new(content, current_value, selection_store)
}

/// Transparent wrapper around `hoarfrost::widget::text_input::TextInput` preserving its widget identity and selector surface.
pub struct PromptInputWrapper<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    current_value: String,
    selection_store: SelectionStore,
    on_context_menu: Option<PromptContextMenuHandler<'a, Message>>,
}

impl<'a, Message, Theme, Renderer> PromptInputWrapper<'a, Message, Theme, Renderer> {
    /// Creates a new prompt wrapper around `content`.
    #[must_use]
    pub fn new(
        content: impl Into<Element<'a, Message, Theme, Renderer>>,
        current_value: impl Into<String>,
        selection_store: SelectionStore,
    ) -> Self {
        Self {
            content: content.into(),
            current_value: current_value.into(),
            selection_store,
            on_context_menu: None,
        }
    }

    /// Attaches a right-click handler receiving `(selection, cursor_pos)` in grapheme indices.
    #[must_use]
    pub fn on_context_menu(
        mut self,
        handler: impl Fn(Option<(usize, usize)>, usize) -> Message + 'a,
    ) -> Self {
        self.on_context_menu = Some(Box::new(handler));
        self
    }
}

impl<'a, Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for PromptInputWrapper<'a, Message, Theme, Renderer>
where
    Renderer: iced::advanced::text::Renderer,
{
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let inside = cursor.is_over(layout.bounds());

        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
        ) && inside
            && let Some(on_context_menu) = &self.on_context_menu
        {
            self.selection_store.clear();
            let (selection, cursor_pos) = read_prompt_cursor::<Renderer>(tree, &self.current_value);
            shell.publish(on_context_menu(selection, cursor_pos));
            shell.capture_event();
            return;
        }

        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        ) && inside
        {
            self.selection_store.clear();
        }

        let mut normalized = NormalizedClipboard(clipboard);
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            &mut normalized,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<PromptInputWrapper<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::text::Renderer + 'a,
{
    fn from(wrapper: PromptInputWrapper<'a, Message, Theme, Renderer>) -> Self {
        Element::new(wrapper)
    }
}
