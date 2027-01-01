//! Zero-message live text selection store and selectable text widgets.
//!
//! Provides:
//!
//! - [`SelectionStore`] — cloneable `Arc<Mutex<SelectionStoreInner>>` tracking
//!   active surface, anchor/focus selection, drag state, multi-click timing,
//!   and per-surface block registries without publishing Elm messages on drag.
//! - [`SelectableRich`] — drop-in selectable replacement for
//!   `iced::widget::text::Rich` with link-click preservation.
//! - [`SelectableText`] — lightweight selectable plain-text widget.
//! - [`SelectableScope`] — surface coordinator handling cross-block drags,
//!   `Ctrl+C`, `Ctrl+A`, right-click menus, and click-away clearing.
//!
//! Unit tests live in the sibling `widget_tests.rs` sidecar.

#[cfg(test)]
#[path = "widget_tests.rs"]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::text::{self as text_core, Paragraph as _, Span};
use iced::advanced::widget::text::{
    self, Alignment, Catalog, LineHeight, Shaping, Style, StyleFn, Wrapping,
};
use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::widget::{Operation, Widget};
use iced::advanced::{Clipboard, Shell, clipboard, overlay};
use iced::alignment;
use iced::keyboard;
use iced::mouse;
use iced::{Color, Element, Event, Length, Pixels, Point, Rectangle, Size, Vector};
use iced_graphics::text::Paragraph as GraphicsParagraph;

use crate::ui::theme::Palette;

use super::model::{
    BlockSeparator, SelectionSurfaceId, TextBlockId, TextPosition, TextSelection,
    extract_selected_text, floor_char_boundary, line_bounds_at, word_bounds_at,
};

/// Minimum pointer travel in logical pixels before a press becomes a drag selection (`space.xs`).
pub const DRAG_THRESHOLD_PX: f32 = hoarfrost::token::space::XS;

/// Maximum elapsed time between consecutive clicks for double/triple-click selection.
const MULTI_CLICK_WINDOW: Duration = Duration::from_millis(500);

/// Opacity applied to `Palette::fastmd_dark().accent` for default selection highlights.
const SELECTION_ALPHA: f32 = 0.35;

/// Default translucent selection highlight derived from `Palette::fastmd_dark().accent`.
#[must_use]
pub fn default_selection_color() -> Color {
    let mut color = Palette::fastmd_dark().accent;
    color.a = SELECTION_ALPHA;
    color
}

/// Registered geometry and text metadata for a rendered selectable block.
#[derive(Clone, Debug)]
struct RegisteredBlock {
    block_id: TextBlockId,
    bounds: Rectangle,
    text: String,
    separator: BlockSeparator,
}

/// Multi-click memory for double-click (word) and triple-click (line) gestures.
#[derive(Clone, Debug)]
struct ClickRecord {
    surface: SelectionSurfaceId,
    block: TextBlockId,
    point: Point,
    time: Instant,
    count: u8,
}

/// Drag-extension granularity selected on mouse press.
#[derive(Clone, Copy, Debug)]
enum DragMode {
    Char,
    Word {
        block: TextBlockId,
        anchor_range: (usize, usize),
    },
    Line {
        block: TextBlockId,
        anchor_range: (usize, usize),
    },
}

/// Active pointer-press / drag state inside [`SelectionStore`].
#[derive(Clone, Debug)]
struct DragState {
    surface: SelectionSurfaceId,
    anchor: TextPosition,
    press_point: Point,
    dragging: bool,
    mode: DragMode,
    pending_link_block: Option<TextBlockId>,
}

/// Inner mutable state protected by [`SelectionStore`]'s mutex.
#[derive(Debug, Default)]
struct SelectionStoreInner {
    active_surface: Option<SelectionSurfaceId>,
    selection: Option<TextSelection>,
    drag: Option<DragState>,
    last_click: Option<ClickRecord>,
    shift_held: bool,
    blocks: HashMap<SelectionSurfaceId, Vec<RegisteredBlock>>,
    full_doc_blocks: HashMap<SelectionSurfaceId, Vec<(TextBlockId, String, BlockSeparator)>>,
}

impl SelectionStoreInner {
    fn blocks_for_extraction(
        &self,
        surface: SelectionSurfaceId,
    ) -> Vec<(TextBlockId, &str, BlockSeparator)> {
        if let Some(full) = self.full_doc_blocks.get(&surface)
            && !full.is_empty()
        {
            return full
                .iter()
                .map(|(id, text, sep)| (*id, text.as_str(), *sep))
                .collect();
        }
        self.blocks
            .get(&surface)
            .map(|list| {
                list.iter()
                    .map(|b| (b.block_id, b.text.as_str(), b.separator))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn block_text(&self, surface: SelectionSurfaceId, block_id: TextBlockId) -> Option<&str> {
        if let Some(reg) = self
            .blocks
            .get(&surface)
            .and_then(|list| list.iter().find(|b| b.block_id == block_id))
        {
            return Some(reg.text.as_str());
        }
        self.full_doc_blocks
            .get(&surface)
            .and_then(|list| list.iter().find(|(id, _, _)| *id == block_id))
            .map(|(_, text, _)| text.as_str())
    }

    fn register_block(
        &mut self,
        surface: SelectionSurfaceId,
        block_id: TextBlockId,
        bounds: Rectangle,
        text: String,
        separator: BlockSeparator,
    ) {
        let list = self.blocks.entry(surface).or_default();
        if let Some(existing) = list.iter_mut().find(|b| b.block_id == block_id) {
            existing.bounds = bounds;
            existing.separator = separator;
            if existing.text != text {
                existing.text = text;
            }
            return;
        }
        list.push(RegisteredBlock {
            block_id,
            bounds,
            text,
            separator,
        });
        list.sort_by_key(|b| b.block_id);
    }

    fn update_drag_focus(
        &mut self,
        surface: SelectionSurfaceId,
        block: TextBlockId,
        offset: usize,
    ) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        if drag.surface != surface || !drag.dragging {
            return;
        }

        let (anchor, focus) = match drag.mode {
            DragMode::Char => (drag.anchor, TextPosition::new(block, offset)),
            DragMode::Word {
                block: anchor_block,
                anchor_range,
            } => {
                let text = self
                    .blocks
                    .get(&surface)
                    .and_then(|l| l.iter().find(|b| b.block_id == block))
                    .map(|b| b.text.as_str())
                    .unwrap_or("");
                let target_range = word_bounds_at(text, offset);
                if block < anchor_block || (block == anchor_block && offset < anchor_range.0) {
                    (
                        TextPosition::new(anchor_block, anchor_range.1),
                        TextPosition::new(block, target_range.0),
                    )
                } else {
                    (
                        TextPosition::new(anchor_block, anchor_range.0),
                        TextPosition::new(block, target_range.1),
                    )
                }
            }
            DragMode::Line {
                block: anchor_block,
                anchor_range,
            } => {
                let text = self
                    .blocks
                    .get(&surface)
                    .and_then(|l| l.iter().find(|b| b.block_id == block))
                    .map(|b| b.text.as_str())
                    .unwrap_or("");
                let target_range = line_bounds_at(text, offset);
                if block < anchor_block || (block == anchor_block && offset < anchor_range.0) {
                    (
                        TextPosition::new(anchor_block, anchor_range.1),
                        TextPosition::new(block, target_range.0),
                    )
                } else {
                    (
                        TextPosition::new(anchor_block, anchor_range.0),
                        TextPosition::new(block, target_range.1),
                    )
                }
            }
        };

        self.selection = Some(TextSelection::new(surface, anchor, focus));
    }
}

/// Cloneable shared selection store driving zero-message live text drags across widgets.
#[derive(Clone, Debug, Default)]
pub struct SelectionStore(Arc<Mutex<SelectionStoreInner>>);

impl SelectionStore {
    /// Creates an empty selection store.
    #[must_use]
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(SelectionStoreInner::default())))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SelectionStoreInner> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Clears the active surface, selection, and any in-progress drag.
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.active_surface = None;
        inner.selection = None;
        inner.drag = None;
    }

    /// Clears selection state if it belongs to `surface`.
    pub fn clear_surface(&self, surface: SelectionSurfaceId) {
        let mut inner = self.lock();
        if inner.active_surface == Some(surface) {
            inner.active_surface = None;
        }
        if inner.selection.is_some_and(|sel| sel.surface == surface) {
            inner.selection = None;
        }
        if inner
            .drag
            .as_ref()
            .is_some_and(|drag| drag.surface == surface)
        {
            inner.drag = None;
        }
    }

    /// Directly replaces the current selection and marks its surface active.
    pub fn set_selection(&self, selection: TextSelection) {
        let mut inner = self.lock();
        inner.active_surface = Some(selection.surface);
        inner.selection = Some(selection);
        inner.drag = None;
    }

    /// Registers a full-document fallback block list for virtualized `Ctrl+A` / copy operations.
    pub fn set_full_document_blocks(
        &self,
        surface: SelectionSurfaceId,
        blocks: Vec<(TextBlockId, String, BlockSeparator)>,
    ) {
        let mut inner = self.lock();
        inner.full_doc_blocks.insert(surface, blocks);
    }

    /// Selects the entire content of `surface` using its full-document blocks when present, or its registered blocks.
    ///
    /// Returns `true` if a non-empty range was selected.
    pub fn select_all(&self, surface: SelectionSurfaceId) -> bool {
        let mut inner = self.lock();
        let (first, last) = if let Some(full) = inner.full_doc_blocks.get(&surface)
            && !full.is_empty()
        {
            let first = full.first().map(|(id, _, _)| TextPosition::new(*id, 0));
            let last = full
                .last()
                .map(|(id, text, _)| TextPosition::new(*id, text.len()));
            (first, last)
        } else if let Some(list) = inner.blocks.get(&surface)
            && !list.is_empty()
        {
            let first = list.first().map(|b| TextPosition::new(b.block_id, 0));
            let last = list
                .last()
                .map(|b| TextPosition::new(b.block_id, b.text.len()));
            (first, last)
        } else {
            (None, None)
        };

        let (Some(anchor), Some(focus)) = (first, last) else {
            return false;
        };
        if anchor == focus {
            return false;
        }
        inner.active_surface = Some(surface);
        inner.selection = Some(TextSelection::new(surface, anchor, focus));
        inner.drag = None;
        true
    }

    /// Extracts the currently selected text on `surface`, or `None` when empty or inactive.
    #[must_use]
    pub fn selected_text(&self, surface: SelectionSurfaceId) -> Option<String> {
        let inner = self.lock();
        let sel = inner.selection?;
        if sel.surface != surface || sel.is_empty() {
            return None;
        }
        let blocks = inner.blocks_for_extraction(surface);
        let text = extract_selected_text(&blocks, &sel);
        (!text.is_empty()).then_some(text)
    }

    /// Returns `true` when `surface` has a non-empty selection.
    #[must_use]
    pub fn has_selection(&self, surface: SelectionSurfaceId) -> bool {
        let inner = self.lock();
        inner
            .selection
            .is_some_and(|sel| sel.surface == surface && !sel.is_empty())
    }

    /// Returns `true` when any surface has a non-empty selection.
    #[must_use]
    pub fn has_any_selection(&self) -> bool {
        let inner = self.lock();
        inner.selection.is_some_and(|sel| !sel.is_empty())
    }

    /// Returns the selection owned by `surface`, if any.
    #[must_use]
    pub fn selection_for(&self, surface: SelectionSurfaceId) -> Option<TextSelection> {
        let inner = self.lock();
        inner.selection.filter(|sel| sel.surface == surface)
    }

    /// Returns the currently active read-only selection surface, if any.
    #[must_use]
    pub fn active_surface(&self) -> Option<SelectionSurfaceId> {
        self.lock().active_surface
    }

    /// Marks `surface` as active without altering existing selection.
    pub fn set_active_surface(&self, surface: SelectionSurfaceId) {
        self.lock().active_surface = Some(surface);
    }

    fn set_shift_held(&self, held: bool) {
        self.lock().shift_held = held;
    }

    fn register_block(
        &self,
        surface: SelectionSurfaceId,
        block_id: TextBlockId,
        bounds: Rectangle,
        text: &str,
        separator: BlockSeparator,
    ) {
        let mut inner = self.lock();
        inner.register_block(surface, block_id, bounds, text.to_owned(), separator);
    }

    /// Handles a left mouse press inside a block, returning whether the selection changed visually.
    fn begin_press(
        &self,
        surface: SelectionSurfaceId,
        block: TextBlockId,
        byte_offset: usize,
        point: Point,
        on_link: bool,
    ) -> bool {
        let now = Instant::now();
        let mut inner = self.lock();
        inner.active_surface = Some(surface);

        // Shift+click extends the existing anchor on the same surface.
        if inner.shift_held
            && let Some(existing) = inner.selection.filter(|sel| sel.surface == surface)
        {
            let focus = TextPosition::new(block, byte_offset);
            inner.selection = Some(TextSelection::new(surface, existing.anchor, focus));
            inner.drag = Some(DragState {
                surface,
                anchor: existing.anchor,
                press_point: point,
                dragging: true,
                mode: DragMode::Char,
                pending_link_block: None,
            });
            return true;
        }

        let count = match inner.last_click.as_ref() {
            Some(prev)
                if prev.surface == surface
                    && prev.block == block
                    && now.duration_since(prev.time) <= MULTI_CLICK_WINDOW
                    && prev.point.distance(point) <= DRAG_THRESHOLD_PX =>
            {
                if prev.count >= 3 {
                    1
                } else {
                    prev.count + 1
                }
            }
            _ => 1,
        };
        inner.last_click = Some(ClickRecord {
            surface,
            block,
            point,
            time: now,
            count,
        });

        let anchor = TextPosition::new(block, byte_offset);
        match count {
            2 => {
                let text = inner.block_text(surface, block).unwrap_or("");
                let (lo, hi) = word_bounds_at(text, byte_offset);
                inner.selection = Some(TextSelection::new(
                    surface,
                    TextPosition::new(block, lo),
                    TextPosition::new(block, hi),
                ));
                inner.drag = Some(DragState {
                    surface,
                    anchor: TextPosition::new(block, lo),
                    press_point: point,
                    dragging: true,
                    mode: DragMode::Word {
                        block,
                        anchor_range: (lo, hi),
                    },
                    pending_link_block: None,
                });
                true
            }
            3 => {
                let text = inner.block_text(surface, block).unwrap_or("");
                let (lo, hi) = line_bounds_at(text, byte_offset);
                inner.selection = Some(TextSelection::new(
                    surface,
                    TextPosition::new(block, lo),
                    TextPosition::new(block, hi),
                ));
                inner.drag = Some(DragState {
                    surface,
                    anchor: TextPosition::new(block, lo),
                    press_point: point,
                    dragging: true,
                    mode: DragMode::Line {
                        block,
                        anchor_range: (lo, hi),
                    },
                    pending_link_block: None,
                });
                true
            }
            _ => {
                let had_selection = inner.selection.take().is_some();
                inner.drag = Some(DragState {
                    surface,
                    anchor,
                    press_point: point,
                    dragging: false,
                    mode: DragMode::Char,
                    pending_link_block: on_link.then_some(block),
                });
                had_selection
            }
        }
    }

    /// Updates drag progress on `CursorMoved`, returning `true` when selection quads changed.
    fn update_drag_in_block(
        &self,
        surface: SelectionSurfaceId,
        block: TextBlockId,
        byte_offset: usize,
        point: Point,
    ) -> bool {
        let mut inner = self.lock();
        let Some(drag) = inner.drag.as_mut() else {
            return false;
        };
        if drag.surface != surface {
            return false;
        }
        if !drag.dragging {
            if drag.press_point.distance(point) < DRAG_THRESHOLD_PX {
                return false;
            }
            drag.dragging = true;
            drag.pending_link_block = None;
        }
        let before = inner.selection;
        inner.update_drag_focus(surface, block, byte_offset);
        inner.selection != before
    }

    /// Handles pointer motion outside individual block bounds (inter-block gaps or above/below).
    fn update_drag_gap(&self, surface: SelectionSurfaceId, point: Point) -> bool {
        let mut inner = self.lock();
        let (anchor_press, already_dragging) = match inner.drag.as_ref() {
            Some(drag) if drag.surface == surface => (drag.press_point, drag.dragging),
            _ => return false,
        };
        if !already_dragging && anchor_press.distance(point) < DRAG_THRESHOLD_PX {
            return false;
        }

        let target = {
            let Some(blocks) = inner.blocks.get(&surface) else {
                return false;
            };
            if blocks.is_empty() {
                return false;
            }
            let first = &blocks[0];
            let last = &blocks[blocks.len() - 1];
            if point.y < first.bounds.y {
                (first.block_id, 0)
            } else if point.y > last.bounds.y + last.bounds.height {
                (last.block_id, last.text.len())
            } else {
                let mut chosen = None;
                for pair in blocks.windows(2) {
                    let above = &pair[0];
                    let below = &pair[1];
                    if point.y >= above.bounds.y + above.bounds.height && point.y <= below.bounds.y
                    {
                        let mid = (above.bounds.y + above.bounds.height + below.bounds.y) / 2.0;
                        chosen = Some(if point.y < mid {
                            (above.block_id, above.text.len())
                        } else {
                            (below.block_id, 0)
                        });
                        break;
                    }
                }
                match chosen {
                    Some(pos) => pos,
                    None => return false,
                }
            }
        };

        if let Some(drag) = inner.drag.as_mut() {
            drag.dragging = true;
            drag.pending_link_block = None;
        }
        let before = inner.selection;
        inner.update_drag_focus(surface, target.0, target.1);
        inner.selection != before
    }

    /// Completes a pointer release. Returns `true` if a pending link click on `block` should fire.
    fn finish_press(&self, surface: SelectionSurfaceId, block: Option<TextBlockId>) -> bool {
        let mut inner = self.lock();
        let Some(drag) = inner.drag.take() else {
            return false;
        };
        if drag.surface != surface {
            inner.drag = Some(drag);
            return false;
        }
        let fire_link = !drag.dragging && block.is_some() && drag.pending_link_block == block;
        if fire_link {
            inner.selection = None;
        }
        fire_link
    }

    /// Completes a pointer release for a specific child `block` without stealing
    /// a pending link press owned by a sibling block on the same surface.
    fn finish_press_for_block(
        &self,
        surface: SelectionSurfaceId,
        block: TextBlockId,
        is_link_block: bool,
    ) -> bool {
        let mut inner = self.lock();
        let Some(drag) = inner.drag.as_ref() else {
            return false;
        };
        if drag.surface != surface {
            return false;
        }
        if !drag.dragging
            && let Some(link_block) = drag.pending_link_block
            && link_block != block
        {
            return false;
        }
        let Some(drag) = inner.drag.take() else {
            return false;
        };
        let fire_link = !drag.dragging && is_link_block && drag.pending_link_block == Some(block);
        if fire_link {
            inner.selection = None;
        }
        fire_link
    }
}

/// Computes the flat UTF-8 byte offset of the start of `line_i` within `buffer`.
fn line_start_offset(buffer: &cosmic_text::Buffer, line_i: usize) -> usize {
    buffer
        .lines
        .iter()
        .take(line_i)
        .map(|line| line.text().len() + 1)
        .sum()
}

/// Maps a local hit point on a `cosmic_text::Buffer` to a clamped flat UTF-8 byte offset.
#[must_use]
pub fn buffer_hit_to_flat_offset(
    buffer: &cosmic_text::Buffer,
    flat_text: &str,
    local_point: Point,
) -> Option<usize> {
    let cursor = buffer.hit(local_point.x, local_point.y)?;
    let line = buffer.lines.get(cursor.line)?;
    let line_offset = line_start_offset(buffer, cursor.line);
    let local_idx = cursor.index.min(line.text().len());
    Some(floor_char_boundary(flat_text, line_offset + local_idx))
}

/// Computes per-line selection highlight quads inside `buffer`'s coordinate space.
#[must_use]
pub fn selection_highlight_quads(
    buffer: &cosmic_text::Buffer,
    sel_start: usize,
    sel_end: usize,
) -> Vec<Rectangle> {
    if sel_start >= sel_end {
        return Vec::new();
    }

    let mut quads = Vec::new();
    for run in buffer.layout_runs() {
        let line_base = line_start_offset(buffer, run.line_i);
        let line_end = line_base + run.text.len();
        if sel_end <= line_base || sel_start >= line_end {
            continue;
        }

        let local_start = sel_start.saturating_sub(line_base);
        let local_end = sel_end.saturating_sub(line_base).min(run.text.len());
        let mut current: Option<Rectangle> = None;

        for glyph in run.glyphs {
            if glyph.end <= local_start || glyph.start >= local_end {
                continue;
            }
            let height = glyph.line_height_opt.unwrap_or(run.line_height);
            let rect = Rectangle::new(
                Point::new(glyph.x, run.line_top),
                Size::new(glyph.w, height),
            );
            match current.as_mut() {
                None => current = Some(rect),
                Some(seg) if (rect.x - (seg.x + seg.width)).abs() <= 1.5 => {
                    seg.width = (rect.x + rect.width) - seg.x;
                }
                Some(seg) if rect.x >= seg.x && rect.x <= seg.x + seg.width + 1.5 => {
                    seg.width = (seg.x + seg.width).max(rect.x + rect.width) - seg.x;
                }
                Some(seg) => {
                    quads.push(*seg);
                    current = Some(rect);
                }
            }
        }
        if let Some(seg) = current {
            quads.push(seg);
        }
    }

    quads
}

/// Paint parameters for drawing selection quads behind a paragraph.
struct SelectionPaint<'a> {
    store: Option<&'a SelectionStore>,
    surface: Option<SelectionSurfaceId>,
    block_id: Option<TextBlockId>,
    flat_len: usize,
    color: Color,
}

/// Paints selection quads for `block` before the paragraph glyphs are drawn.
fn draw_selection_quads<Renderer: iced::advanced::Renderer>(
    renderer: &mut Renderer,
    buffer: &cosmic_text::Buffer,
    bounds: Rectangle,
    paint: SelectionPaint<'_>,
) {
    let (Some(store), Some(surface), Some(block_id)) = (paint.store, paint.surface, paint.block_id)
    else {
        return;
    };
    let Some(selection) = store.selection_for(surface) else {
        return;
    };
    let Some((lo, hi)) = selection.block_range(block_id, paint.flat_len) else {
        return;
    };
    let offset = bounds.position() - Point::ORIGIN;
    for rect in selection_highlight_quads(buffer, lo, hi) {
        renderer.fill_quad(
            renderer::Quad {
                bounds: rect + offset,
                ..Default::default()
            },
            paint.color,
        );
    }
}

/// Returns the concatenated plain text of `spans`.
fn spans_flat_text<Link, Font>(spans: &[Span<'_, Link, Font>]) -> String {
    let mut out = String::new();
    for span in spans {
        out.push_str(span.text.as_ref());
    }
    out
}

/// Returns `true` when `event` is `Ctrl/Cmd + key` (ASCII case-insensitive).
fn is_command_key(event: &Event, target: &str) -> bool {
    matches!(
        event,
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character(ch),
            modifiers,
            ..
        }) if modifiers.command() && !modifiers.alt() && ch.as_str().eq_ignore_ascii_case(target)
    )
}

// ---------------------------------------------------------------------------
// SelectableRich
// ---------------------------------------------------------------------------

/// Creates a [`SelectableRich`] text widget from `spans`.
#[must_use]
pub fn selectable_rich<'a, Link, Message, Theme, Renderer>(
    spans: impl AsRef<[Span<'a, Link, Renderer::Font>]> + 'a,
) -> SelectableRich<'a, Link, Message, Theme, Renderer>
where
    Link: Clone + 'static,
    Theme: Catalog,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph>,
    Renderer::Font: 'a,
{
    SelectableRich::with_spans(spans)
}

/// Drop-in selectable equivalent of `iced::widget::text::Rich` backed by [`GraphicsParagraph`].
pub struct SelectableRich<'a, Link, Message, Theme = iced::Theme, Renderer = iced::Renderer>
where
    Link: Clone + 'static,
    Theme: Catalog,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph>,
{
    spans: Box<dyn AsRef<[Span<'a, Link, Renderer::Font>]> + 'a>,
    size: Option<Pixels>,
    line_height: LineHeight,
    width: Length,
    height: Length,
    font: Option<Renderer::Font>,
    align_x: Alignment,
    align_y: alignment::Vertical,
    wrapping: Wrapping,
    class: Theme::Class<'a>,
    hovered_link: Option<usize>,
    on_link_click: Option<Box<dyn Fn(Link) -> Message + 'a>>,
    block_id: Option<TextBlockId>,
    separator: BlockSeparator,
    surface: Option<SelectionSurfaceId>,
    store: Option<SelectionStore>,
    selection_color: Color,
}

impl<'a, Link, Message, Theme, Renderer> SelectableRich<'a, Link, Message, Theme, Renderer>
where
    Link: Clone + 'static,
    Theme: Catalog,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph>,
    Renderer::Font: 'a,
{
    /// Creates an empty [`SelectableRich`] widget.
    #[must_use]
    pub fn new() -> Self {
        Self {
            spans: Box::new([]),
            size: None,
            line_height: LineHeight::default(),
            width: Length::Shrink,
            height: Length::Shrink,
            font: None,
            align_x: Alignment::Default,
            align_y: alignment::Vertical::Top,
            wrapping: Wrapping::default(),
            class: Theme::default(),
            hovered_link: None,
            on_link_click: None,
            block_id: None,
            separator: BlockSeparator::Paragraph,
            surface: None,
            store: None,
            selection_color: default_selection_color(),
        }
    }

    /// Creates a [`SelectableRich`] widget from `spans`.
    #[must_use]
    pub fn with_spans(spans: impl AsRef<[Span<'a, Link, Renderer::Font>]> + 'a) -> Self {
        Self {
            spans: Box::new(spans),
            ..Self::new()
        }
    }

    /// Sets the default text size.
    #[must_use]
    pub fn size(mut self, size: impl Into<Pixels>) -> Self {
        self.size = Some(size.into());
        self
    }

    /// Sets the default [`LineHeight`].
    #[must_use]
    pub fn line_height(mut self, line_height: impl Into<LineHeight>) -> Self {
        self.line_height = line_height.into();
        self
    }

    /// Sets the default font.
    #[must_use]
    pub fn font(mut self, font: impl Into<Renderer::Font>) -> Self {
        self.font = Some(font.into());
        self
    }

    /// Sets the layout width.
    #[must_use]
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    /// Sets the layout height.
    #[must_use]
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }

    /// Sets horizontal alignment.
    #[must_use]
    pub fn align_x(mut self, alignment: impl Into<Alignment>) -> Self {
        self.align_x = alignment.into();
        self
    }

    /// Sets vertical alignment.
    #[must_use]
    pub fn align_y(mut self, alignment: impl Into<alignment::Vertical>) -> Self {
        self.align_y = alignment.into();
        self
    }

    /// Sets the wrapping strategy.
    #[must_use]
    pub fn wrapping(mut self, wrapping: Wrapping) -> Self {
        self.wrapping = wrapping;
        self
    }

    /// Sets the default style closure.
    #[must_use]
    pub fn style(mut self, style: impl Fn(&Theme) -> Style + 'a) -> Self
    where
        Theme::Class<'a>: From<StyleFn<'a, Theme>>,
    {
        self.class = (Box::new(style) as StyleFn<'a, Theme>).into();
        self
    }

    /// Sets the default text colour.
    #[must_use]
    pub fn color(self, color: impl Into<Color>) -> Self
    where
        Theme::Class<'a>: From<StyleFn<'a, Theme>>,
    {
        self.color_maybe(Some(color))
    }

    /// Sets the default text colour when `Some`.
    #[must_use]
    pub fn color_maybe(self, color: Option<impl Into<Color>>) -> Self
    where
        Theme::Class<'a>: From<StyleFn<'a, Theme>>,
    {
        let color = color.map(Into::into);
        self.style(move |_theme| Style { color })
    }

    /// Sets the callback emitted on a non-drag click over a link span.
    #[must_use]
    pub fn on_link_click(mut self, on_link_click: impl Fn(Link) -> Message + 'a) -> Self {
        self.on_link_click = Some(Box::new(on_link_click));
        self
    }

    /// Sets this block's stable [`TextBlockId`].
    #[must_use]
    pub fn block_id(mut self, block_id: TextBlockId) -> Self {
        self.block_id = Some(block_id);
        self
    }

    /// Sets the separator appended after this block during multi-block copy.
    #[must_use]
    pub fn separator(mut self, separator: BlockSeparator) -> Self {
        self.separator = separator;
        self
    }

    /// Sets the owning [`SelectionSurfaceId`].
    #[must_use]
    pub fn surface(mut self, surface: SelectionSurfaceId) -> Self {
        self.surface = Some(surface);
        self
    }

    /// Attaches the shared [`SelectionStore`].
    #[must_use]
    pub fn store(mut self, store: SelectionStore) -> Self {
        self.store = Some(store);
        self
    }

    /// Overrides the selection highlight colour (defaults to translucent `Palette::fastmd_dark().accent`).
    #[must_use]
    pub fn selection_color(mut self, color: Color) -> Self {
        self.selection_color = color;
        self
    }
}

impl<'a, Link, Message, Theme, Renderer> Default
    for SelectableRich<'a, Link, Message, Theme, Renderer>
where
    Link: Clone + 'static,
    Theme: Catalog,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph>,
    Renderer::Font: 'a,
{
    fn default() -> Self {
        Self::new()
    }
}

struct RichState<Link, F: Copy + PartialEq> {
    spans: Vec<Span<'static, Link, F>>,
    flat_text: String,
    span_pressed: Option<usize>,
    paragraph: GraphicsParagraph,
}

impl<Link, Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for SelectableRich<'_, Link, Message, Theme, Renderer>
where
    Link: Clone + 'static,
    Theme: Catalog,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph>,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<RichState<Link, Renderer::Font>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(RichState::<Link, Renderer::Font> {
            spans: Vec::new(),
            flat_text: String::new(),
            span_pressed: None,
            paragraph: GraphicsParagraph::default(),
        })
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, self.height)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<RichState<Link, Renderer::Font>>();
        let spans = self.spans.as_ref().as_ref();

        layout::sized(limits, self.width, self.height, |limits| {
            let bounds = limits.max();
            let size = self.size.unwrap_or_else(|| renderer.default_size());
            let font = self.font.unwrap_or_else(|| renderer.default_font());

            let text_with_spans = || iced::advanced::Text {
                content: spans,
                bounds,
                size,
                line_height: self.line_height,
                font,
                align_x: self.align_x,
                align_y: self.align_y,
                shaping: Shaping::Advanced,
                wrapping: self.wrapping,
            };

            if state.spans != spans {
                state.paragraph = GraphicsParagraph::with_spans(text_with_spans());
                state.spans = spans.iter().cloned().map(Span::to_static).collect();
                state.flat_text = spans_flat_text(spans);
            } else {
                match state.paragraph.compare(iced::advanced::Text {
                    content: (),
                    bounds,
                    size,
                    line_height: self.line_height,
                    font,
                    align_x: self.align_x,
                    align_y: self.align_y,
                    shaping: Shaping::Advanced,
                    wrapping: self.wrapping,
                }) {
                    text_core::Difference::None => {}
                    text_core::Difference::Bounds => state.paragraph.resize(bounds),
                    text_core::Difference::Shape => {
                        state.paragraph = GraphicsParagraph::with_spans(text_with_spans());
                    }
                }
            }

            state.paragraph.min_bounds()
        })
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_ref::<RichState<Link, Renderer::Font>>();
        operation.text(None, layout.bounds(), &state.flat_text);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<RichState<Link, Renderer::Font>>();

        if let (Some(store), Some(surface), Some(block_id)) =
            (self.store.as_ref(), self.surface, self.block_id)
        {
            store.register_block(surface, block_id, bounds, &state.flat_text, self.separator);
        }

        let was_hovered = self.hovered_link.is_some();
        if self.on_link_click.is_some()
            && let Some(position) = cursor.position_in(bounds)
        {
            self.hovered_link = state.paragraph.hit_span(position).and_then(|span| {
                self.spans
                    .as_ref()
                    .as_ref()
                    .get(span)
                    .and_then(|s| s.link.as_ref().map(|_| span))
            });
        } else {
            self.hovered_link = None;
        }
        if was_hovered != self.hovered_link.is_some() {
            shell.request_redraw();
        }

        let (Some(store), Some(surface), Some(block_id)) =
            (self.store.as_ref(), self.surface, self.block_id)
        else {
            // Unwired fallback: preserve plain link clicks.
            if let Some(on_link_click) = &self.on_link_click {
                match event {
                    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                        if self.hovered_link.is_some() {
                            state.span_pressed = self.hovered_link;
                            shell.capture_event();
                        }
                    }
                    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                        if let Some(span) = state.span_pressed.take()
                            && Some(span) == self.hovered_link
                            && let Some(link) = self
                                .spans
                                .as_ref()
                                .as_ref()
                                .get(span)
                                .and_then(|s| s.link.clone())
                        {
                            shell.publish(on_link_click(link));
                        }
                    }
                    _ => {}
                }
            }
            return;
        };

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(global) = cursor.position_over(bounds) {
                    let local = Point::new(global.x - bounds.x, global.y - bounds.y);
                    let offset = buffer_hit_to_flat_offset(
                        state.paragraph.buffer(),
                        &state.flat_text,
                        local,
                    )
                    .unwrap_or(0);
                    let on_link = self.hovered_link.is_some();
                    state.span_pressed = self.hovered_link;
                    if store.begin_press(surface, block_id, offset, global, on_link) {
                        shell.request_redraw();
                    }
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let global = cursor.position().unwrap_or(*position);
                if bounds.contains(global) {
                    let local = Point::new(global.x - bounds.x, global.y - bounds.y);
                    if let Some(offset) =
                        buffer_hit_to_flat_offset(state.paragraph.buffer(), &state.flat_text, local)
                        && store.update_drag_in_block(surface, block_id, offset, global)
                    {
                        shell.request_redraw();
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let pressed_span = state.span_pressed.take();
                let is_link_block = pressed_span.is_some();
                let fire_link = store.finish_press_for_block(surface, block_id, is_link_block);
                if fire_link
                    && let Some(on_link_click) = &self.on_link_click
                    && let Some(span) = pressed_span
                    && Some(span) == self.hovered_link
                    && let Some(link) = self
                        .spans
                        .as_ref()
                        .as_ref()
                        .get(span)
                        .and_then(|s| s.link.clone())
                {
                    shell.publish(on_link_click(link));
                }
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.hovered_link.is_some() {
            mouse::Interaction::Pointer
        } else if self.store.is_some() && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let state = tree.state.downcast_ref::<RichState<Link, Renderer::Font>>();
        let style = theme.style(&self.class);
        let translation = bounds.position() - Point::ORIGIN;

        // Paint selection highlights behind span decorations and text glyphs.
        draw_selection_quads(
            renderer,
            state.paragraph.buffer(),
            bounds,
            SelectionPaint {
                store: self.store.as_ref(),
                surface: self.surface,
                block_id: self.block_id,
                flat_len: state.flat_text.len(),
                color: self.selection_color,
            },
        );

        for (index, span) in self.spans.as_ref().as_ref().iter().enumerate() {
            let is_hovered_link = self.on_link_click.is_some() && Some(index) == self.hovered_link;
            if span.highlight.is_some() || span.underline || span.strikethrough || is_hovered_link {
                let regions = state.paragraph.span_bounds(index);
                if let Some(highlight) = span.highlight {
                    for region in &regions {
                        let padded = Rectangle::new(
                            region.position() - Vector::new(span.padding.left, span.padding.top),
                            region.size() + Size::new(span.padding.x(), span.padding.y()),
                        );
                        renderer.fill_quad(
                            renderer::Quad {
                                bounds: padded + translation,
                                border: highlight.border,
                                ..Default::default()
                            },
                            highlight.background,
                        );
                    }
                }
                if span.underline || span.strikethrough || is_hovered_link {
                    let size = span
                        .size
                        .or(self.size)
                        .unwrap_or_else(|| renderer.default_size());
                    let line_height = span
                        .line_height
                        .unwrap_or(self.line_height)
                        .to_absolute(size);
                    let color = span.color.or(style.color).unwrap_or(defaults.text_color);
                    let baseline =
                        translation + Vector::new(0.0, size.0 + (line_height.0 - size.0) / 2.0);
                    if span.underline || is_hovered_link {
                        for region in &regions {
                            renderer.fill_quad(
                                renderer::Quad {
                                    bounds: Rectangle::new(
                                        region.position() + baseline
                                            - Vector::new(0.0, size.0 * 0.08),
                                        Size::new(region.width, 1.0),
                                    ),
                                    ..Default::default()
                                },
                                color,
                            );
                        }
                    }
                    if span.strikethrough {
                        for region in &regions {
                            renderer.fill_quad(
                                renderer::Quad {
                                    bounds: Rectangle::new(
                                        region.position() + baseline
                                            - Vector::new(0.0, size.0 / 2.0),
                                        Size::new(region.width, 1.0),
                                    ),
                                    ..Default::default()
                                },
                                color,
                            );
                        }
                    }
                }
            }
        }

        text::draw(
            renderer,
            defaults,
            bounds,
            &state.paragraph,
            style,
            viewport,
        );
    }
}

impl<'a, Link, Message, Theme, Renderer> From<SelectableRich<'a, Link, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Link: Clone + 'static,
    Theme: Catalog + 'a,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph> + 'a,
{
    fn from(rich: SelectableRich<'a, Link, Message, Theme, Renderer>) -> Self {
        Element::new(rich)
    }
}

// ---------------------------------------------------------------------------
// SelectableText
// ---------------------------------------------------------------------------

/// Creates a lightweight selectable plain-text widget.
#[must_use]
pub fn selectable_text<'a, Message, Theme, Renderer>(
    content: impl Into<String>,
) -> SelectableText<'a, Message, Theme, Renderer>
where
    Theme: Catalog,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph>,
{
    SelectableText::new(content)
}

/// Lightweight plain-text widget backed by [`GraphicsParagraph`] and [`SelectionStore`].
pub struct SelectableText<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer>
where
    Theme: Catalog,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph>,
{
    content: String,
    size: Option<Pixels>,
    line_height: LineHeight,
    font: Option<Renderer::Font>,
    width: Length,
    height: Length,
    wrapping: Wrapping,
    class: Theme::Class<'a>,
    block_id: Option<TextBlockId>,
    separator: BlockSeparator,
    surface: Option<SelectionSurfaceId>,
    store: Option<SelectionStore>,
    selection_color: Color,
    _message: std::marker::PhantomData<Message>,
}

impl<'a, Message, Theme, Renderer> SelectableText<'a, Message, Theme, Renderer>
where
    Theme: Catalog,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph>,
{
    /// Creates a new [`SelectableText`] displaying `content`.
    #[must_use]
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            size: None,
            line_height: LineHeight::default(),
            font: None,
            width: Length::Shrink,
            height: Length::Shrink,
            wrapping: Wrapping::default(),
            class: Theme::default(),
            block_id: None,
            separator: BlockSeparator::Paragraph,
            surface: None,
            store: None,
            selection_color: default_selection_color(),
            _message: std::marker::PhantomData,
        }
    }

    /// Sets the text size.
    #[must_use]
    pub fn size(mut self, size: impl Into<Pixels>) -> Self {
        self.size = Some(size.into());
        self
    }

    /// Sets the [`LineHeight`].
    #[must_use]
    pub fn line_height(mut self, line_height: impl Into<LineHeight>) -> Self {
        self.line_height = line_height.into();
        self
    }

    /// Sets the font.
    #[must_use]
    pub fn font(mut self, font: impl Into<Renderer::Font>) -> Self {
        self.font = Some(font.into());
        self
    }

    /// Sets the layout width.
    #[must_use]
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    /// Sets the layout height.
    #[must_use]
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }

    /// Sets the wrapping strategy.
    #[must_use]
    pub fn wrapping(mut self, wrapping: Wrapping) -> Self {
        self.wrapping = wrapping;
        self
    }

    /// Sets the style closure.
    #[must_use]
    pub fn style(mut self, style: impl Fn(&Theme) -> Style + 'a) -> Self
    where
        Theme::Class<'a>: From<StyleFn<'a, Theme>>,
    {
        self.class = (Box::new(style) as StyleFn<'a, Theme>).into();
        self
    }

    /// Sets the text colour.
    #[must_use]
    pub fn color(self, color: impl Into<Color>) -> Self
    where
        Theme::Class<'a>: From<StyleFn<'a, Theme>>,
    {
        self.color_maybe(Some(color))
    }

    /// Sets the text colour when `Some`.
    #[must_use]
    pub fn color_maybe(self, color: Option<impl Into<Color>>) -> Self
    where
        Theme::Class<'a>: From<StyleFn<'a, Theme>>,
    {
        let color = color.map(Into::into);
        self.style(move |_theme| Style { color })
    }

    /// Sets this block's stable [`TextBlockId`].
    #[must_use]
    pub fn block_id(mut self, block_id: TextBlockId) -> Self {
        self.block_id = Some(block_id);
        self
    }

    /// Sets the separator appended after this block during multi-block copy.
    #[must_use]
    pub fn separator(mut self, separator: BlockSeparator) -> Self {
        self.separator = separator;
        self
    }

    /// Sets the owning [`SelectionSurfaceId`].
    #[must_use]
    pub fn surface(mut self, surface: SelectionSurfaceId) -> Self {
        self.surface = Some(surface);
        self
    }

    /// Attaches the shared [`SelectionStore`].
    #[must_use]
    pub fn store(mut self, store: SelectionStore) -> Self {
        self.store = Some(store);
        self
    }

    /// Overrides the selection highlight colour.
    #[must_use]
    pub fn selection_color(mut self, color: Color) -> Self {
        self.selection_color = color;
        self
    }
}

struct PlainState {
    content: String,
    paragraph: GraphicsParagraph,
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for SelectableText<'_, Message, Theme, Renderer>
where
    Theme: Catalog,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph>,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<PlainState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(PlainState {
            content: String::new(),
            paragraph: GraphicsParagraph::default(),
        })
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, self.height)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<PlainState>();
        layout::sized(limits, self.width, self.height, |limits| {
            let bounds = limits.max();
            let size = self.size.unwrap_or_else(|| renderer.default_size());
            let font = self.font.unwrap_or_else(|| renderer.default_font());

            let make_text = || iced::advanced::Text {
                content: self.content.as_str(),
                bounds,
                size,
                line_height: self.line_height,
                font,
                align_x: Alignment::Default,
                align_y: alignment::Vertical::Top,
                shaping: Shaping::Advanced,
                wrapping: self.wrapping,
            };

            if state.content != self.content {
                state.paragraph = GraphicsParagraph::with_text(make_text());
                state.content.clone_from(&self.content);
            } else {
                match state.paragraph.compare(iced::advanced::Text {
                    content: (),
                    bounds,
                    size,
                    line_height: self.line_height,
                    font,
                    align_x: Alignment::Default,
                    align_y: alignment::Vertical::Top,
                    shaping: Shaping::Advanced,
                    wrapping: self.wrapping,
                }) {
                    text_core::Difference::None => {}
                    text_core::Difference::Bounds => state.paragraph.resize(bounds),
                    text_core::Difference::Shape => {
                        state.paragraph = GraphicsParagraph::with_text(make_text());
                    }
                }
            }

            state.paragraph.min_bounds()
        })
    }

    fn operate(
        &mut self,
        _tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.text(None, layout.bounds(), &self.content);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let (Some(store), Some(surface), Some(block_id)) =
            (self.store.as_ref(), self.surface, self.block_id)
        else {
            return;
        };
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<PlainState>();
        store.register_block(surface, block_id, bounds, &self.content, self.separator);

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(global) = cursor.position_over(bounds) {
                    let local = Point::new(global.x - bounds.x, global.y - bounds.y);
                    let offset =
                        buffer_hit_to_flat_offset(state.paragraph.buffer(), &self.content, local)
                            .unwrap_or(0);
                    if store.begin_press(surface, block_id, offset, global, false) {
                        shell.request_redraw();
                    }
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let global = cursor.position().unwrap_or(*position);
                if bounds.contains(global) {
                    let local = Point::new(global.x - bounds.x, global.y - bounds.y);
                    if let Some(offset) =
                        buffer_hit_to_flat_offset(state.paragraph.buffer(), &self.content, local)
                        && store.update_drag_in_block(surface, block_id, offset, global)
                    {
                        shell.request_redraw();
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let _ = store.finish_press_for_block(surface, block_id, false);
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.store.is_some() && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let state = tree.state.downcast_ref::<PlainState>();
        let style = theme.style(&self.class);

        draw_selection_quads(
            renderer,
            state.paragraph.buffer(),
            bounds,
            SelectionPaint {
                store: self.store.as_ref(),
                surface: self.surface,
                block_id: self.block_id,
                flat_len: self.content.len(),
                color: self.selection_color,
            },
        );

        text::draw(
            renderer,
            defaults,
            bounds,
            &state.paragraph,
            style,
            viewport,
        );
    }
}

impl<'a, Message, Theme, Renderer> From<SelectableText<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: Catalog + 'a,
    Renderer: text_core::Renderer<Font = iced::Font, Paragraph = GraphicsParagraph> + 'a,
{
    fn from(widget: SelectableText<'a, Message, Theme, Renderer>) -> Self {
        Element::new(widget)
    }
}

// ---------------------------------------------------------------------------
// SelectableScope
// ---------------------------------------------------------------------------

/// Wraps a read-only surface in a [`SelectableScope`] coordinator.
#[must_use]
pub fn selectable_scope<'a, Message, Theme, Renderer>(
    surface: SelectionSurfaceId,
    store: SelectionStore,
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
) -> SelectableScope<'a, Message, Theme, Renderer> {
    SelectableScope::new(surface, store, content)
}

/// Coordinates cross-block drags, `Ctrl+C`, `Ctrl+A`, right-click menus, and click-away clearing for one read-only surface.
pub struct SelectableScope<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    surface: SelectionSurfaceId,
    store: SelectionStore,
    content: Element<'a, Message, Theme, Renderer>,
    on_copy: Option<Message>,
    on_select_all: Option<Message>,
    on_context_menu: Option<Message>,
}

impl<'a, Message, Theme, Renderer> SelectableScope<'a, Message, Theme, Renderer> {
    /// Creates a new scope wrapping `content` for `surface`.
    #[must_use]
    pub fn new(
        surface: SelectionSurfaceId,
        store: SelectionStore,
        content: impl Into<Element<'a, Message, Theme, Renderer>>,
    ) -> Self {
        Self {
            surface,
            store,
            content: content.into(),
            on_copy: None,
            on_select_all: None,
            on_context_menu: None,
        }
    }

    /// Optionally publishes `message` after `Ctrl+C` writes the selection to the clipboard.
    #[must_use]
    pub fn on_copy(mut self, message: Message) -> Self {
        self.on_copy = Some(message);
        self
    }

    /// Optionally publishes `message` after `Ctrl+A` selects all blocks on this surface.
    #[must_use]
    pub fn on_select_all(mut self, message: Message) -> Self {
        self.on_select_all = Some(message);
        self
    }

    /// Optionally publishes `message` when the user right-clicks inside this surface.
    #[must_use]
    pub fn on_context_menu(mut self, message: Message) -> Self {
        self.on_context_menu = Some(message);
        self
    }
}

impl<'a, Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for SelectableScope<'a, Message, Theme, Renderer>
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
        operation: &mut dyn Operation,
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
        if let Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) = event {
            self.store.set_shift_held(modifiers.shift());
        }

        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );

        let bounds = layout.bounds();

        // Cross-block gap drag fallback runs even if children didn't handle motion.
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event {
            let global = cursor.position().unwrap_or(*position);
            if self.store.update_drag_gap(self.surface, global) {
                shell.request_redraw();
            }
        }

        if let Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) = event {
            let _ = self.store.finish_press(self.surface, None);
        }

        if shell.is_event_captured() {
            return;
        }

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if cursor.is_over(bounds) {
                    self.store.set_active_surface(self.surface);
                    if let Some(msg) = &self.on_context_menu {
                        shell.publish(msg.clone());
                        shell.capture_event();
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if cursor.is_over(bounds) {
                    // Clicking empty space inside scope without Shift clears selection on this surface.
                    let shift = self.store.lock().shift_held;
                    if !shift {
                        self.store.clear_surface(self.surface);
                        self.store.set_active_surface(self.surface);
                        shell.request_redraw();
                    }
                } else if self.store.active_surface() == Some(self.surface) {
                    let shift = self.store.lock().shift_held;
                    if !shift {
                        self.store.clear_surface(self.surface);
                        shell.request_redraw();
                    }
                }
            }
            _ if self.store.active_surface() == Some(self.surface)
                && is_command_key(event, "c") =>
            {
                if let Some(text) = self.store.selected_text(self.surface) {
                    clipboard.write(clipboard::Kind::Standard, text);
                    if let Some(msg) = &self.on_copy {
                        shell.publish(msg.clone());
                    }
                    shell.capture_event();
                }
            }
            _ if self.store.active_surface() == Some(self.surface)
                && is_command_key(event, "a")
                && self.store.select_all(self.surface) =>
            {
                if let Some(msg) = &self.on_select_all {
                    shell.publish(msg.clone());
                }
                shell.request_redraw();
                shell.capture_event();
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

impl<'a, Message, Theme, Renderer> From<SelectableScope<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: Clone + 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    fn from(scope: SelectableScope<'a, Message, Theme, Renderer>) -> Self {
        Element::new(scope)
    }
}
