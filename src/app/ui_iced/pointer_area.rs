//! Zero-message pointer tracking and press-coordinate widgets.
//!
//! `iced::widget::mouse_area::on_move` publishes a [`Message`](iced) on every
//! pointer movement event — even when the user is only hovering or sweeping
//! across the window — which wakes the Elm loop and rebuilds view models on
//! idle motion. This module supplies two lightweight wrappers that avoid idle
//! message traffic:
//!
//! - [`CursorSlot`] — a cloneable lock-free `Arc<AtomicU64>` packing
//!   `Option<Point>` (`u64::MAX` sentinel for `None`, else two `f32::to_bits()`
//!   halves for finite coordinates).
//! - [`CursorTracker`] — wraps any child `Element` and updates a
//!   [`CursorSlot`] inside `Widget::update` on `CursorMoved` / `CursorLeft`
//!   with **zero `shell.publish(...)` calls**.
//! - [`PointerPressArea`] — wraps any child `Element` and captures
//!   `cursor.position()` directly on `ButtonPressed(Left | Right)` (plus
//!   optional drag-gated `on_move_when(bool, ...)` and `on_release`) without
//!   idle `.on_move(...)` tracking.
//!
//! Unit tests live in the sibling `pointer_area_tests.rs` sidecar.

#[cfg(test)]
#[path = "pointer_area_tests.rs"]
mod tests;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{self, Tree, Widget};
use iced::advanced::{Clipboard, Shell, overlay};
use iced::mouse;
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector};

/// Sentinel bit pattern stored in [`CursorSlot`] for `None`.
///
/// No finite `f32` ever carries all-ones bits (`0xFFFF_FFFF` is a quiet NaN),
/// so `u64::MAX` cannot collide with any finite `(x, y)` coordinate pair.
const NONE_SENTINEL: u64 = u64::MAX;

/// Packs an `Option<Point>` into a single `u64`.
#[inline]
fn pack_point(point: Option<Point>) -> u64 {
    match point {
        Some(p) if p.x.is_finite() && p.y.is_finite() => {
            (u64::from(p.x.to_bits()) << 32) | u64::from(p.y.to_bits())
        }
        _ => NONE_SENTINEL,
    }
}

/// Unpacks a `u64` previously written by [`pack_point`].
#[inline]
fn unpack_point(bits: u64) -> Option<Point> {
    if bits == NONE_SENTINEL {
        return None;
    }
    let x = f32::from_bits((bits >> 32) as u32);
    let y = f32::from_bits(bits as u32);
    Some(Point::new(x, y))
}

/// Lock-free, cloneable cell holding the latest tracked `Option<Point>`.
///
/// Shared between a [`CursorTracker`] widget inside `view()` and reducer
/// handlers inside `update()` so pointer movement never publishes a message.
#[derive(Clone, Debug)]
pub struct CursorSlot(Arc<AtomicU64>);

impl Default for CursorSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl CursorSlot {
    /// Creates an empty slot (`None`).
    #[must_use]
    pub fn new() -> Self {
        Self(Arc::new(AtomicU64::new(NONE_SENTINEL)))
    }

    /// Stores `point` lock-free (`None` or non-finite coordinates clear the slot).
    pub fn set(&self, point: Option<Point>) {
        self.0.store(pack_point(point), Ordering::Release);
    }

    /// Reads the latest stored pointer position, or `None` if unavailable.
    #[must_use]
    pub fn get(&self) -> Option<Point> {
        unpack_point(self.0.load(Ordering::Acquire))
    }
}

/// Wraps `content` in a [`CursorTracker`] that writes pointer motion into `slot`
/// with zero published messages.
#[must_use]
pub fn cursor_tracker<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    slot: CursorSlot,
) -> CursorTracker<'a, Message, Theme, Renderer> {
    CursorTracker::new(content, slot)
}

/// Transparent wrapper widget that records pointer position into a
/// [`CursorSlot`] during `Widget::update` without publishing any messages.
pub struct CursorTracker<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    slot: CursorSlot,
}

impl<'a, Message, Theme, Renderer> CursorTracker<'a, Message, Theme, Renderer> {
    /// Creates a new tracker around `content` writing into `slot`.
    #[must_use]
    pub fn new(
        content: impl Into<Element<'a, Message, Theme, Renderer>>,
        slot: CursorSlot,
    ) -> Self {
        Self {
            content: content.into(),
            slot,
        }
    }
}

impl<'a, Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for CursorTracker<'a, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn tag(&self) -> widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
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
            .operate(tree, layout, renderer, operation);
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
        // Record pointer motion BEFORE forwarding so the slot stays accurate
        // even when a nested widget captures the event or claims a hover cursor.
        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                self.slot.set(Some(cursor.position().unwrap_or(*position)));
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                self.slot.set(None);
            }
            _ => {}
        }

        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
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
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

impl<'a, Message, Theme, Renderer> From<CursorTracker<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    fn from(tracker: CursorTracker<'a, Message, Theme, Renderer>) -> Self {
        Element::new(tracker)
    }
}

/// Callback type receiving a captured root-space [`Point`].
type PointHandler<'a, Message> = Box<dyn Fn(Point) -> Message + 'a>;

/// Callback type emitting one or more messages for a captured [`Point`].
type PointMessagesHandler<'a, Message> = Box<dyn Fn(Point) -> Vec<Message> + 'a>;

/// Wraps `content` in a [`PointerPressArea`] that captures `cursor.position()`
/// on press events without emitting idle cursor-move messages.
#[must_use]
pub fn pointer_press_area<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
) -> PointerPressArea<'a, Message, Theme, Renderer> {
    PointerPressArea::new(content)
}

/// Layout-transparent wrapper that captures `cursor.position()` on left/right
/// button presses and emits move messages **only** when capture is enabled.
///
/// Children are updated first (matching `iced::widget::MouseArea`), so inner
/// buttons and inputs keep their own pointer interactions.
pub struct PointerPressArea<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    on_press: Option<PointHandler<'a, Message>>,
    on_press_all: Option<PointMessagesHandler<'a, Message>>,
    on_right_press: Option<PointHandler<'a, Message>>,
    on_move: Option<PointHandler<'a, Message>>,
    capture_moves: bool,
    on_release: Option<Message>,
    interaction: Option<mouse::Interaction>,
}

impl<'a, Message, Theme, Renderer> PointerPressArea<'a, Message, Theme, Renderer> {
    /// Creates a new press area around `content` with no handlers attached.
    #[must_use]
    pub fn new(content: impl Into<Element<'a, Message, Theme, Renderer>>) -> Self {
        Self {
            content: content.into(),
            on_press: None,
            on_press_all: None,
            on_right_press: None,
            on_move: None,
            capture_moves: false,
            on_release: None,
            interaction: None,
        }
    }

    /// Emits `handler(cursor_position)` when a left press lands inside bounds.
    #[must_use]
    pub fn on_press(mut self, handler: impl Fn(Point) -> Message + 'a) -> Self {
        self.on_press = Some(Box::new(handler));
        self
    }

    /// Emits every message returned by `handler(cursor_position)` in order
    /// when a left press lands inside bounds (e.g., priming a coordinate before
    /// a press event without idle hover tracking).
    #[must_use]
    pub fn on_press_all(mut self, handler: impl Fn(Point) -> Vec<Message> + 'a) -> Self {
        self.on_press_all = Some(Box::new(handler));
        self
    }

    /// Emits `handler(cursor_position)` when a right press lands inside bounds.
    #[must_use]
    pub fn on_right_press(mut self, handler: impl Fn(Point) -> Message + 'a) -> Self {
        self.on_right_press = Some(Box::new(handler));
        self
    }

    /// Emits `handler(cursor_position)` on pointer movement **only** while
    /// `capturing` is `true`; emits zero messages while idle.
    #[must_use]
    pub fn on_move_when(
        mut self,
        capturing: bool,
        handler: impl Fn(Point) -> Message + 'a,
    ) -> Self {
        self.capture_moves = capturing;
        self.on_move = capturing.then(|| Box::new(handler) as PointHandler<'a, Message>);
        self
    }

    /// Emits `message` on left-button release when inside bounds (or while
    /// capturing moves).
    #[must_use]
    pub fn on_release(mut self, message: Message) -> Self {
        self.on_release = Some(message);
        self
    }

    /// Sets the mouse cursor interaction shown while hovering inside bounds.
    #[must_use]
    pub fn interaction(mut self, interaction: mouse::Interaction) -> Self {
        self.interaction = Some(interaction);
        self
    }
}

impl<'a, Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for PointerPressArea<'a, Message, Theme, Renderer>
where
    Message: Clone,
    Renderer: iced::advanced::Renderer,
{
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn tag(&self) -> widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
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
            .operate(tree, layout, renderer, operation);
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
        // Dispatch to content first so nested buttons/inputs keep priority.
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );

        if shell.is_event_captured() {
            return;
        }

        let bounds = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position_over(bounds) {
                    if let Some(handler) = &self.on_press_all {
                        for message in handler(pos) {
                            shell.publish(message);
                        }
                        shell.capture_event();
                    } else if let Some(handler) = &self.on_press {
                        shell.publish(handler(pos));
                        shell.capture_event();
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if let (Some(handler), Some(pos)) =
                    (&self.on_right_press, cursor.position_over(bounds))
                {
                    shell.publish(handler(pos));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if self.capture_moves => {
                if let Some(handler) = &self.on_move {
                    let point = cursor.position().unwrap_or(*position);
                    shell.publish(handler(point));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(message) = &self.on_release
                    && (self.capture_moves || cursor.is_over(bounds))
                {
                    shell.publish(message.clone());
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let content_interaction = self
            .content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer);
        if content_interaction != mouse::Interaction::default() {
            return content_interaction;
        }
        if cursor.is_over(layout.bounds()) {
            return self.interaction.unwrap_or_default();
        }
        mouse::Interaction::default()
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
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

impl<'a, Message, Theme, Renderer> From<PointerPressArea<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: Clone + 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    fn from(area: PointerPressArea<'a, Message, Theme, Renderer>) -> Self {
        Element::new(area)
    }
}
