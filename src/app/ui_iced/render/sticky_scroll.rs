//! Horizontal scroll container whose scrollbar stays visible in the viewport.
//!
//! Standard `iced::widget::scrollable(...).horizontal()` positions its
//! horizontal rail strictly at `bounds.y + bounds.height - scrollbar_height`
//! (`iced_widget-0.14.2/src/scrollable.rs:2045-2060`). When a wide markdown
//! table is also tall — extending past the bottom of the outer vertical
//! document viewer — that rail falls below the clip viewport and disappears
//! until the user scrolls all the way to the last row.
//!
//! [`StickyHorizontalScroll`] wraps wide content with the same horizontal
//! clipping and wheel/drag interaction while clamping the scrollbar's vertical
//! position to the bottom edge of `bounds.intersection(viewport)`:
//!
//! * When the bottom of the table is off-screen below the viewport, the
//!   scrollbar floats at the bottom of the visible portion of the table.
//! * When the bottom of the table is on-screen, the scrollbar docks inside a
//!   dedicated [`SCROLLBAR_TRACK_RESERVE`] gutter below the last row so it
//!   never obscures cell text.
//! * Vertical mouse-wheel events are never captured, so scrolling vertically
//!   through the document remains uninterrupted.
//!
//! Unit tests live in the sibling `sticky_scroll_tests.rs` sidecar.

use crate::ui::theme::Palette;
use hoarfrost::token::{shape, size, space};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, RelativeOffset};
use iced::advanced::widget::operation::{self};
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, overlay};
use iced::{Background, Border, Element, Event, Length, Rectangle, Size, Vector, keyboard, mouse};

/// Height of the sticky horizontal scrollbar track, in logical pixels —
/// `space.md` (`UIF-TOK-001`).
pub const SCROLLBAR_HEIGHT: f32 = space::MD;

/// Vertical gap between the bottom of the table grid and the docked scrollbar
/// track — `space.xs` (`UIF-TOK-001`).
pub const SCROLLBAR_GAP: f32 = space::XS;

/// Total vertical height reserved below overflowing content so the docked
/// scrollbar never overlaps the last table row.
pub const SCROLLBAR_TRACK_RESERVE: f32 = SCROLLBAR_HEIGHT + SCROLLBAR_GAP;

/// Inset between the scrollbar track edge and the thumb handle — `space.2xs`
/// (`UIF-TOK-001`).
pub const SCROLLBAR_THUMB_INSET: f32 = space::XXS;

/// Minimum thumb width so very wide tables still expose a grabbable handle —
/// `size.control.sm` (`UIF-TOK-002`).
pub const SCROLLBAR_MIN_THUMB_WIDTH: f32 = size::CONTROL_SM;

/// Stroke width of the scrollbar track perimeter — `border.hairline`
/// (`UIF-TOK-003`).
pub const SCROLLBAR_BORDER_WIDTH: f32 = shape::BORDER_HAIRLINE;

/// Corner radius of the scrollbar track — `radius.widget` (`UIF-TOK-003`).
pub const SCROLLBAR_TRACK_RADIUS: f32 = shape::RADIUS_WIDGET;

/// Corner radius of the scrollbar thumb — `radius.pill` (`UIF-TOK-003`).
pub const SCROLLBAR_THUMB_RADIUS: f32 = shape::RADIUS_PILL;

/// Horizontal scroll pixels per discrete mouse-wheel line tick (mirrors
/// `iced_widget-0.14.2/src/scrollable.rs:873`).
const WHEEL_PIXELS_PER_LINE: f32 = 60.0;

/// Sub-pixel threshold below which content is treated as fitting without
/// horizontal overflow.
const OVERFLOW_EPSILON: f32 = 0.5;

/// Computed track and thumb rectangles of the sticky horizontal scrollbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HorizontalScrollbarGeometry {
    /// Full hit-test and background rectangle of the scrollbar rail.
    pub track: Rectangle,
    /// Draggable thumb handle inside [`Self::track`].
    pub thumb: Rectangle,
}

/// Clamps a horizontal scroll offset to `[0.0, max_offset]`, sanitising
/// non-finite values to `0.0`.
///
/// [RUST-020]: pure.
#[must_use]
pub fn clamped_offset(offset: f32, viewport_width: f32, content_width: f32) -> f32 {
    if !offset.is_finite() || !viewport_width.is_finite() || !content_width.is_finite() {
        return 0.0;
    }
    let max_offset = (content_width - viewport_width).max(0.0);
    offset.clamp(0.0, max_offset)
}

/// Computes the sticky horizontal scrollbar's track and thumb geometry inside
/// `bounds.intersection(viewport)`.
///
/// Returns `None` when `content_width` fits inside `bounds.width` or when the
/// visible slice of `bounds` is too short to host the track.
///
/// [RUST-020]: pure.
#[must_use]
pub fn scrollbar_geometry(
    bounds: Rectangle,
    content_width: f32,
    offset_x: f32,
    viewport: Rectangle,
) -> Option<HorizontalScrollbarGeometry> {
    if !bounds.width.is_finite()
        || !bounds.height.is_finite()
        || !content_width.is_finite()
        || bounds.width <= 0.0
        || bounds.height <= 0.0
        || content_width <= bounds.width + OVERFLOW_EPSILON
    {
        return None;
    }

    let visible = bounds.intersection(&viewport)?;
    if visible.height < SCROLLBAR_HEIGHT {
        return None;
    }

    let max_track_y = (bounds.y + bounds.height - SCROLLBAR_HEIGHT).max(bounds.y);
    let track_y = (visible.y + visible.height - SCROLLBAR_HEIGHT).clamp(bounds.y, max_track_y);

    let track = Rectangle {
        x: bounds.x,
        y: track_y,
        width: bounds.width,
        height: SCROLLBAR_HEIGHT,
    };

    let inner_w = (bounds.width - 2.0 * SCROLLBAR_THUMB_INSET).max(0.0);
    let inner_h = (SCROLLBAR_HEIGHT - 2.0 * SCROLLBAR_THUMB_INSET).max(1.0);
    let ratio = (bounds.width / content_width).clamp(0.0, 1.0);
    let thumb_w = (inner_w * ratio)
        .max(SCROLLBAR_MIN_THUMB_WIDTH)
        .min(inner_w);

    let max_offset = (content_width - bounds.width).max(0.0);
    let offset = clamped_offset(offset_x, bounds.width, content_width);
    let fraction = if max_offset > 0.0 {
        (offset / max_offset).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let travel = (inner_w - thumb_w).max(0.0);
    let thumb = Rectangle {
        x: bounds.x + SCROLLBAR_THUMB_INSET + fraction * travel,
        y: track_y + SCROLLBAR_THUMB_INSET,
        width: thumb_w,
        height: inner_h,
    };

    Some(HorizontalScrollbarGeometry { track, thumb })
}

/// Converts a pointer X coordinate and grab offset inside the thumb into a
/// clamped horizontal scroll offset.
///
/// [RUST-020]: pure.
#[must_use]
pub fn offset_for_thumb_drag(
    cursor_x: f32,
    grab_offset: f32,
    track: Rectangle,
    thumb_width: f32,
    content_width: f32,
) -> f32 {
    let max_offset = (content_width - track.width).max(0.0);
    let inner_w = (track.width - 2.0 * SCROLLBAR_THUMB_INSET).max(0.0);
    let travel = (inner_w - thumb_width).max(0.0);
    if max_offset <= 0.0 || travel <= 0.0 || !cursor_x.is_finite() || !grab_offset.is_finite() {
        return 0.0;
    }
    let thumb_x = cursor_x - grab_offset;
    let origin_x = track.x + SCROLLBAR_THUMB_INSET;
    let fraction = ((thumb_x - origin_x) / travel).clamp(0.0, 1.0);
    fraction * max_offset
}

/// Horizontal scroll container that keeps its scrollbar pinned to the bottom of
/// the visible portion of the wrapped content.
pub struct StickyHorizontalScroll<'a, Message> {
    id: Option<iced::widget::Id>,
    content: Element<'a, Message>,
    palette: Palette,
}

impl<'a, Message> StickyHorizontalScroll<'a, Message> {
    /// Wraps `content` in a sticky horizontal scroll container styled with
    /// `palette`.
    #[must_use]
    pub fn new(content: impl Into<Element<'a, Message>>, palette: Palette) -> Self {
        Self {
            id: None,
            content: content.into(),
            palette,
        }
    }

    /// Assigns a stable [`iced::widget::Id`] so scroll operations can address
    /// this container across rebuilds.
    #[must_use]
    pub fn id(mut self, id: impl Into<iced::widget::Id>) -> Self {
        self.id = Some(id.into());
        self
    }
}

/// Internal interaction state persisted across frames in iced's widget tree.
#[derive(Debug, Default, Clone, Copy)]
struct State {
    offset_x: f32,
    dragging_grab_offset: Option<f32>,
    hovered: bool,
    modifiers: keyboard::Modifiers,
}

impl operation::Scrollable for State {
    fn snap_to(&mut self, offset: RelativeOffset<Option<f32>>) {
        if let Some(x) = offset.x {
            // Relative snapping without bounds only resets cleanly to origin;
            // non-zero offsets are clamped on the next layout/draw pass.
            self.offset_x = if x <= 0.0 { 0.0 } else { self.offset_x };
        }
    }

    fn scroll_to(&mut self, offset: AbsoluteOffset<Option<f32>>) {
        if let Some(x) = offset.x
            && x.is_finite()
        {
            self.offset_x = x.max(0.0);
        }
    }

    fn scroll_by(&mut self, offset: AbsoluteOffset, bounds: Rectangle, content_bounds: Rectangle) {
        self.offset_x =
            clamped_offset(self.offset_x + offset.x, bounds.width, content_bounds.width);
    }
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for StickyHorizontalScroll<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let child_limits = layout::Limits::with_compression(
            limits.min(),
            Size::new(f32::INFINITY, limits.max().height),
            Size::new(true, false),
        );
        let child_node =
            self.content
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, &child_limits);
        let child_size = child_node.size();

        let container_width = limits
            .resolve(Length::Fill, Length::Shrink, child_size)
            .width;
        let overflows = child_size.width > container_width + OVERFLOW_EPSILON;
        let total_height = if overflows {
            child_size.height + SCROLLBAR_TRACK_RESERVE
        } else {
            child_size.height
        };
        let resolved = limits.resolve(
            Length::Fill,
            Length::Shrink,
            Size::new(container_width, total_height),
        );

        layout::Node::with_children(
            Size::new(container_width, resolved.height),
            vec![child_node],
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn operation::Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let content_layout = layout
            .children()
            .next()
            .expect("sticky scroll child layout");
        let content_bounds = content_layout.bounds();
        state.offset_x = clamped_offset(state.offset_x, bounds.width, content_bounds.width);

        operation.scrollable(
            self.id.as_ref(),
            bounds,
            content_bounds,
            Vector::new(state.offset_x, 0.0),
            state,
        );

        operation.traverse(&mut |operation| {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                content_layout,
                renderer,
                operation,
            );
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let content_layout = layout
            .children()
            .next()
            .expect("sticky scroll child layout");
        let content_bounds = content_layout.bounds();
        state.offset_x = clamped_offset(state.offset_x, bounds.width, content_bounds.width);

        if let Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) = event {
            state.modifiers = *modifiers;
        }

        let geom = scrollbar_geometry(bounds, content_bounds.width, state.offset_x, *viewport);
        let mouse_over_track =
            geom.is_some_and(|g| cursor.position().is_some_and(|p| g.track.contains(p)));
        if state.hovered != mouse_over_track {
            state.hovered = mouse_over_track;
            shell.request_redraw();
        }

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let (Some(pos), Some(g)) = (cursor.position(), geom)
                    && g.track.contains(pos)
                {
                    let grab_offset = if g.thumb.contains(pos) {
                        pos.x - g.thumb.x
                    } else {
                        let center = g.thumb.width / 2.0;
                        state.offset_x = offset_for_thumb_drag(
                            pos.x,
                            center,
                            g.track,
                            g.thumb.width,
                            content_bounds.width,
                        );
                        center
                    };
                    state.dragging_grab_offset = Some(grab_offset);
                    shell.capture_event();
                    shell.request_redraw();
                    return;
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let (Some(grab), Some(g)) = (state.dragging_grab_offset, geom) {
                    let cursor_x = cursor.position().map_or(position.x, |p| p.x);
                    let next = offset_for_thumb_drag(
                        cursor_x,
                        grab,
                        g.track,
                        g.thumb.width,
                        content_bounds.width,
                    );
                    if (next - state.offset_x).abs() > f32::EPSILON {
                        state.offset_x = next;
                        shell.request_redraw();
                    }
                    shell.capture_event();
                    return;
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.dragging_grab_offset.take().is_some() =>
            {
                shell.capture_event();
                shell.request_redraw();
                return;
            }
            _ => {}
        }

        let translation = Vector::new(state.offset_x, 0.0);
        let child_cursor = match cursor.position_over(bounds) {
            Some(pos) if !mouse_over_track && state.dragging_grab_offset.is_none() => {
                mouse::Cursor::Available(pos + translation)
            }
            _ => cursor.levitate() + translation,
        };
        let visible = match bounds.intersection(viewport) {
            Some(rect) => rect,
            None if state.dragging_grab_offset.is_none() => return,
            None => *viewport,
        };
        let child_viewport = Rectangle {
            x: visible.x + translation.x,
            y: visible.y,
            ..visible
        };

        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            content_layout,
            child_cursor,
            renderer,
            clipboard,
            shell,
            &child_viewport,
        );

        if shell.is_event_captured() {
            return;
        }

        if let Event::Mouse(mouse::Event::WheelScrolled { delta }) = event
            && cursor.position_over(bounds).is_some()
        {
            let shift = state.modifiers.shift();
            let horizontal_delta = match *delta {
                mouse::ScrollDelta::Lines { x, y } => {
                    let axis = if shift { y } else { x };
                    -axis * WHEEL_PIXELS_PER_LINE
                }
                mouse::ScrollDelta::Pixels { x, y } => {
                    let axis = if shift { y } else { x };
                    -axis
                }
            };
            if horizontal_delta.abs() > f32::EPSILON {
                let next = clamped_offset(
                    state.offset_x + horizontal_delta,
                    bounds.width,
                    content_bounds.width,
                );
                if (next - state.offset_x).abs() > f32::EPSILON {
                    state.offset_x = next;
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let content_layout = layout
            .children()
            .next()
            .expect("sticky scroll child layout");
        let content_bounds = content_layout.bounds();

        let Some(visible_bounds) = bounds.intersection(viewport) else {
            return;
        };

        let offset_x = clamped_offset(state.offset_x, bounds.width, content_bounds.width);
        let geom = scrollbar_geometry(bounds, content_bounds.width, offset_x, *viewport);
        let mouse_over_track =
            geom.is_some_and(|g| cursor.position().is_some_and(|p| g.track.contains(p)));

        let child_cursor = match cursor.position_over(bounds) {
            Some(pos) if !mouse_over_track && state.dragging_grab_offset.is_none() => {
                mouse::Cursor::Available(pos + Vector::new(offset_x, 0.0))
            }
            _ => mouse::Cursor::Unavailable,
        };

        renderer.with_layer(visible_bounds, |renderer| {
            renderer.with_translation(Vector::new(-offset_x, 0.0), |renderer| {
                self.content.as_widget().draw(
                    &tree.children[0],
                    renderer,
                    theme,
                    style,
                    content_layout,
                    child_cursor,
                    &Rectangle {
                        x: visible_bounds.x + offset_x,
                        y: visible_bounds.y,
                        ..visible_bounds
                    },
                );
            });
        });

        if let Some(g) = geom {
            let palette = self.palette;
            let thumb_color = if state.dragging_grab_offset.is_some() || state.hovered {
                palette.accent
            } else {
                palette.text_muted
            };

            renderer.with_layer(visible_bounds, |renderer| {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: g.track,
                        border: Border {
                            color: palette.border,
                            width: SCROLLBAR_BORDER_WIDTH,
                            radius: SCROLLBAR_TRACK_RADIUS.into(),
                        },
                        ..renderer::Quad::default()
                    },
                    Background::Color(palette.surface_variant),
                );
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: g.thumb,
                        border: Border {
                            radius: SCROLLBAR_THUMB_RADIUS.into(),
                            ..Border::default()
                        },
                        ..renderer::Quad::default()
                    },
                    Background::Color(thumb_color),
                );
            });
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let content_layout = layout
            .children()
            .next()
            .expect("sticky scroll child layout");
        let content_bounds = content_layout.bounds();
        let offset_x = clamped_offset(state.offset_x, bounds.width, content_bounds.width);

        if state.dragging_grab_offset.is_some() {
            return mouse::Interaction::Grabbing;
        }

        if let Some(g) = scrollbar_geometry(bounds, content_bounds.width, offset_x, *viewport)
            && cursor.position().is_some_and(|p| g.track.contains(p))
        {
            return mouse::Interaction::Pointer;
        }

        let translation = Vector::new(offset_x, 0.0);
        let child_cursor = match cursor.position_over(bounds) {
            Some(pos) => mouse::Cursor::Available(pos + translation),
            None => cursor.levitate() + translation,
        };
        let visible = bounds.intersection(viewport).unwrap_or(*viewport);
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            content_layout,
            child_cursor,
            &Rectangle {
                x: visible.x + translation.x,
                y: visible.y,
                ..visible
            },
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let content_layout = layout
            .children()
            .next()
            .expect("sticky scroll child layout");
        let content_bounds = content_layout.bounds();
        let offset_x = clamped_offset(state.offset_x, bounds.width, content_bounds.width);
        let visible = bounds.intersection(viewport).unwrap_or(*viewport);

        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            content_layout,
            renderer,
            &visible,
            translation - Vector::new(offset_x, 0.0),
        )
    }
}

impl<'a, Message: 'a> From<StickyHorizontalScroll<'a, Message>> for Element<'a, Message> {
    fn from(widget: StickyHorizontalScroll<'a, Message>) -> Self {
        Element::new(widget)
    }
}

#[cfg(test)]
#[path = "sticky_scroll_tests.rs"]
mod tests;
