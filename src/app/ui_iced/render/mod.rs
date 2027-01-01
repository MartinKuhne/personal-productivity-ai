//! Iced markdown render path.
//!
//! Maps the **existing, untouched** document model — `crate::markdown`'s
//! [`RenderEvent`] / [`InlineElem`] / [`crate::markdown::model::TextStyle`]
//! — onto iced widgets. The parser is not modified; nothing here reads a
//! file, touches the bus or mutates application state. Every colour comes
//! from a [`Palette`] token directly.
//!
//! # Pure descriptor layer
//!
//! Rendering is split so the mapping is testable without an iced runtime,
//! following the top panel's `MenuEntry` pattern:
//!
//! ```text
//! RenderEvent ──blocks_from_events──▶ RenderBlock { kind: BlockKind, scroll_to_me }
//!                                        │
//!                          BlockKind::{Heading, Paragraph, Code, Table, Spacer, Separator}
//!                                        │
//!                              render_block ──▶ Element<'static, Message>
//! ```
//!
//! Every `BlockKind` carries fully resolved descriptors —
//! [`SpanModel`], [`CodeBlockModel`],
//! [`TableModel`], [`YamlRowModel`](yaml::YamlRowModel)
//! — so a test asserts on data (sizes, colours, solved widths, the exact
//! message a link or copy button carries) rather than on a widget tree.
//!
//! # Sub-modules (by concern, [RUST-051])
//!
//! * [`inline`] — styled runs → iced `Span` / `Rich` (paragraph, list
//!   item and heading leaves), link click → [`RenderMessage::LinkActivated`]
//! * [`heading`] — the H1..H6 size ladder and the blank-heading rule
//! * [`code`] — fenced blocks in `Font::MONOSPACE` on `code_surface`,
//!   copy button → [`RenderMessage::CopyCodeRequested`]
//! * [`table`] — the FTWA-solved grid on `iced::widget::table`
//! * [`yaml`] — front-matter key/value rows
//!
//! # Not implemented
//!
//! * **Scroll-to-target execution.** The pure layer still *marks* the
//!   first block matching a search term ([`RenderBlock::scroll_to_me`]) and
//!   computes prefix-sum offsets via [`BlockHeightIndex`],
//!   but performing the scroll needs a `Task` against a `scrollable` `Id`,
//!   which is reducer work.
//! * **Column alignment.** GFM's `|:---|:--:|` row never reaches the
//!   document model — see the [`table`] module docs.
//! * **Per-link hover tooltips.** iced's `Rich` text uses one widget for the
//!   whole paragraph, so a per-span tooltip is not expressible.
//!
//! Unit tests live in the sibling `mod_tests.rs` sidecar.

pub mod code;
pub mod heading;
pub mod inline;
pub mod sticky_scroll;
pub mod table;
pub mod yaml;

use crate::markdown::Document;
use crate::markdown::model::{InlineElem, RenderEvent};
use crate::markdown::table_layout::TextMeasurer;
use crate::markdown::table_width::{
    Breakpoint, CellTokens, DeficitStrategy, compute_column_breakpoints,
    first_wrap_column_breakpoint, ftwa,
};
use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::message::{Message, RenderMessage};
use crate::ui_iced::selectable_text::{
    BlockSeparator, SelectionStore, SelectionSurfaceId, TextBlockId,
};
use crate::ui_iced::table_width::{
    COLUMN_SPACING, IcedTextMeasurer, TablePadding, TextMetrics, solver_available_width,
};
use hoarfrost::token::{shape, space, typography};
use hoarfrost::widget::toggle_model::CheckState;
use hoarfrost::widget::toggle_widget::Checkbox;
use iced::widget::{Column, Space, container, rule, text};
use iced::{Alignment, Element, Length};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use code::CodeBlockModel;
use inline::SpanModel;
use table::TableModel;

/// Vertical gap between rendered blocks — `space.sm` (`UIF-TOK-001`).
///
/// **Movement: 6 → 8 (+2).** `6` is not on the base-4 grid and sits exactly
/// midway between `XS` (4) and `SM` (8). The tie is broken on *role*, the
/// same way INT-7a broke it for `BAND_PADDING` and INT-7c for the center
/// panel's `VIEWER_SPACING`: `SM` is the standard **sibling gap** and `XS`
/// the compact **inner padding**, and these are sibling blocks.
///
/// This is the mirror of
/// [`VIEWER_SPACING`](crate::ui_iced::panels::center::VIEWER_SPACING),
/// whose doc says the render path follows the band's rhythm — moving both to
/// the same rung is what stops the two drifting apart again.
pub const BLOCK_SPACING: f32 = space::SM;

/// Vertical gap between the front-matter block and the document body —
/// `space.sm` (`UIF-TOK-001`). Value unchanged at `8`.
pub const DOCUMENT_SPACING: f32 = space::SM;

/// One indentation level of a nested list item, in logical pixels —
/// `space.lg` (`UIF-TOK-001`).
///
/// **Movement: 20 → 16 (−4).** `20` sits on the base-4 grid but is **not a
/// named rung**, and `UIF-TOK-001` says a spacing value that is not one of
/// the rungs must not appear in layout code. Between `LG` (16) and `XL` (24)
/// the tie is broken on *consistency*: the file tree's row indent is
/// `tree_row::INDENT_STEP` = `16`, so a nested list in the document now
/// steps the same distance as a nested folder in the tree. `XL` would have
/// made document nesting visibly looser than the tree's for no stated reason.
pub const INDENT_UNIT: f32 = space::LG;

/// Space around a task-list checkbox — `space.xs` (`UIF-TOK-001`). Value
/// unchanged at `4`.
pub const TASK_CHECKBOX_SPACING: f32 = space::XS;

/// Width of the rendered horizontal rule — `border.hairline`
/// (`UIF-TOK-003`), the passive structural-divider stroke. Value unchanged
/// at `1`.
pub const SEPARATOR_WIDTH: f32 = shape::BORDER_HAIRLINE;

/// Point size of the list bullet / ordinal marker — the inline module's own
/// constant, re-exported so the marker size has exactly one definition
/// ([RUST-021]).
pub const LIST_MARKER_SIZE: f32 = inline::LIST_MARKER_SIZE;

/// Line height of the list bullet / ordinal marker — `type.body`'s
/// authoritative 20 px line (`UIF-TOK-004`).
///
/// The marker is laid out on the same line box as the prose it prefixes, so
/// a bullet never sits on a shorter line than its own text.
pub const LIST_MARKER_LINE_HEIGHT: f32 = typography::BODY.line_height;

/// A list-item prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListMarker {
    /// Unordered item — the [`strings::LIST_BULLET`] glyph.
    Bullet,
    /// Ordered item, rendered as `"<n>. "`.
    Ordinal(u64),
}

impl ListMarker {
    /// The text this marker renders as.
    #[must_use]
    pub fn text(self) -> String {
        match self {
            Self::Bullet => format!("{} ", strings::LIST_BULLET),
            Self::Ordinal(n) => format!("{n}{}", strings::ORDERED_LIST_MARKER_SUFFIX),
        }
    }
}

/// A task-list checkbox and its state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskCheckbox {
    /// Zero-based index of the task item within the document, the ordinal
    /// `apply_task_toggle` consumes.
    pub task_index: usize,
    /// Current checked state.
    pub checked: bool,
}

/// One rendered block of a markdown document.
#[derive(Clone, Debug, PartialEq)]
pub enum BlockKind {
    /// A heading at `level` (1..=6).
    Heading {
        /// Heading level.
        level: u32,
        /// Styled heading runs.
        spans: Vec<SpanModel>,
    },
    /// A paragraph or list item.
    Paragraph {
        /// Styled body runs.
        spans: Vec<SpanModel>,
        /// Nesting depth in list-indent units.
        indent: usize,
        /// Bullet or ordinal prefix, when this is a list item.
        marker: Option<ListMarker>,
        /// Task checkbox, when this is a task item.
        task: Option<TaskCheckbox>,
    },
    /// A fenced code block.
    Code(CodeBlockModel),
    /// A solved markdown table.
    Table(TableModel),
    /// A vertical spacer of `f32` logical pixels.
    Spacer(f32),
    /// A horizontal rule.
    Separator,
}

/// A block plus the render path's scroll intent.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderBlock {
    /// What to render.
    pub kind: BlockKind,
    /// First block matching the active search term, following the
    /// first-match-then-clear rule. The pure layer only marks it; executing
    /// the scroll is reducer work.
    pub scroll_to_me: bool,
}

/// Everything the mapping needs that is not in the document itself.
///
/// Built once per render pass. The default [`IcedTextMeasurer`] is the
/// deterministic heuristic; a renderer-backed one can be injected without
/// touching the mapping.
pub struct RenderContext<'a> {
    /// Resolved colour tokens for this pass.
    pub palette: Palette,
    /// FTWA deficit strategy for tables.
    pub strategy: DeficitStrategy,
    /// File the rendered text came from, carried into link and task
    /// intents. `None` for non-file-backed text (agent transcript).
    pub source_file: Option<PathBuf>,
    /// Per-cell table padding folded into the width solve (`TBL-033`).
    pub table_padding: TablePadding,
    /// Text measurer the solver runs against.
    pub measurer: IcedTextMeasurer<'a>,
    /// Active content-search term; highlights matches and marks the active match block.
    pub search_term: Option<&'a str>,
    /// Zero-based matching-block ordinal that is the active find target
    /// (`scroll_to_me = true` and active-match highlight colour).
    pub active_match_index: usize,
    /// Shared read-only text selection store enabling marking and copy when `Some`.
    ///
    /// Excluded from [`DocumentRenderCache`] keys so live selection changes
    /// never invalidate parsed or width-solved document layers.
    pub selection: Option<SelectionStore>,
}

impl RenderContext<'static> {
    /// A context with the FastMD palette, the heuristic measurer, no
    /// search term, and text selection disabled.
    #[must_use]
    pub fn new(strategy: DeficitStrategy, source_file: Option<PathBuf>) -> Self {
        Self {
            palette: Palette::fastmd_dark(),
            strategy,
            source_file,
            table_padding: TablePadding::ZERO,
            measurer: IcedTextMeasurer::heuristic(TextMetrics::FASTMD),
            search_term: None,
            active_match_index: 0,
            selection: None,
        }
    }
}

impl<'a> RenderContext<'a> {
    /// Overrides the text measurer (renderer-backed path).
    #[must_use]
    pub fn with_measurer(mut self, measurer: IcedTextMeasurer<'a>) -> Self {
        self.measurer = measurer;
        self
    }

    /// Overrides the per-cell table padding.
    #[must_use]
    pub fn with_table_padding(mut self, padding: TablePadding) -> Self {
        self.table_padding = padding;
        self
    }

    /// Sets the content-search term.
    #[must_use]
    pub fn with_search(mut self, term: &'a str) -> Self {
        self.search_term = Some(term);
        self
    }

    /// Sets the zero-based matching-block ordinal that receives active-match
    /// emphasis and `scroll_to_me = true`.
    #[must_use]
    pub fn with_active_match(mut self, index: usize) -> Self {
        self.active_match_index = index;
        self
    }

    /// Attaches a shared [`SelectionStore`] to enable read-only text marking and copy.
    #[must_use]
    pub fn with_selection(mut self, store: SelectionStore) -> Self {
        self.selection = Some(store);
        self
    }
}

/// Whether one inline element's text carries `term_lower`.
///
/// Images are excluded because their placeholder is not searchable text.
#[must_use]
pub fn inline_elems_contain(elems: &[InlineElem], term_lower: &str) -> bool {
    crate::ui::find_dialog::inline_elems_contain(elems, term_lower)
}

/// Whether an event's rendered content contains `term_lower`.
#[must_use]
pub fn event_contains(event: &RenderEvent, term_lower: &str) -> bool {
    crate::ui::find_dialog::render_event_contains_query(event, term_lower)
}

/// Maps the parser's event stream onto render blocks.
///
/// `task_index` counts task items in document order, so the index a toggle
/// carries matches the index `apply_task_toggle` expects. Blank headings are
/// dropped and produce no block.
#[must_use]
pub fn blocks_from_events(
    events: &[RenderEvent],
    available_width: f32,
    ctx: &RenderContext<'_>,
) -> Vec<RenderBlock> {
    let term = ctx
        .search_term
        .filter(|term| !term.trim().is_empty())
        .map(str::to_lowercase);
    let mut blocks = Vec::with_capacity(events.len());
    let mut task_index = 0usize;
    let mut match_ordinal = 0usize;

    for event in events {
        if let RenderEvent::Heading { elems, .. } = event
            && heading::is_blank_heading(elems)
        {
            continue;
        }

        let is_match = term
            .as_deref()
            .is_some_and(|term| event_contains(event, term));
        let scroll_to_me = if is_match {
            let is_target = match_ordinal == ctx.active_match_index;
            match_ordinal += 1;
            is_target
        } else {
            false
        };

        let active_term = if is_match { term.as_deref() } else { None };

        let kind = match event {
            RenderEvent::FlushInline {
                elems,
                needs_bullet,
                task_checked,
                indent,
                list_ordinal,
            } => {
                let mut spans = inline::spans_from_inline(elems, inline::BODY_SIZE, ctx.palette);
                if let Some(q) = active_term {
                    spans = inline::highlight_spans(spans, q, scroll_to_me, ctx.palette);
                }
                let block = BlockKind::Paragraph {
                    spans,
                    indent: *indent,
                    marker: needs_bullet.then(|| match list_ordinal {
                        Some(ordinal) => ListMarker::Ordinal(*ordinal),
                        None => ListMarker::Bullet,
                    }),
                    task: task_checked.map(|checked| TaskCheckbox {
                        task_index,
                        checked,
                    }),
                };
                if task_checked.is_some() {
                    task_index += 1;
                }
                block
            }
            RenderEvent::CodeBlock { language, content } => {
                BlockKind::Code(code::code_block_model_with_search(
                    language.as_deref(),
                    content,
                    active_term,
                    scroll_to_me,
                    ctx.palette,
                ))
            }
            RenderEvent::Heading { level, elems } => {
                let mut spans = heading::heading_spans(elems, *level, ctx.palette);
                if let Some(q) = active_term {
                    spans = inline::highlight_spans(spans, q, scroll_to_me, ctx.palette);
                }
                BlockKind::Heading {
                    level: *level,
                    spans,
                }
            }
            RenderEvent::Table(cells) => {
                let mut model = table::table_model(
                    cells,
                    available_width,
                    ctx.strategy,
                    ctx.table_padding,
                    &ctx.measurer,
                    ctx.palette,
                );
                if let Some(q) = active_term {
                    for row in &mut model.rows {
                        for cell in row {
                            let existing = std::mem::take(&mut cell.spans);
                            cell.spans =
                                inline::highlight_spans(existing, q, scroll_to_me, ctx.palette);
                        }
                    }
                }
                BlockKind::Table(model)
            }
            RenderEvent::Space(amount) => BlockKind::Spacer(*amount),
            RenderEvent::Separator => BlockKind::Separator,
        };

        blocks.push(RenderBlock { kind, scroll_to_me });
    }

    blocks
}

/// The message a task checkbox produces, `None` when the rendered text is
/// not backed by a file (nothing to write the toggle back to).
#[must_use]
pub fn task_toggle_message(
    source_file: Option<&PathBuf>,
    task: TaskCheckbox,
    checked: bool,
) -> Option<Message> {
    source_file.map(|document| {
        Message::Render(RenderMessage::TaskToggled {
            document: document.clone(),
            task_index: task.task_index,
            checked,
        })
    })
}

/// Number of monotonic [`TextBlockId`] slots consumed by one [`RenderBlock`].
#[must_use]
pub fn block_id_count(block: &RenderBlock) -> usize {
    match &block.kind {
        BlockKind::Heading { .. } | BlockKind::Paragraph { .. } | BlockKind::Code(_) => 1,
        BlockKind::Table(model) => model.rows.len() * model.column_count(),
        BlockKind::Spacer(_) | BlockKind::Separator => 0,
    }
}

/// Collects the complete document's ordered selectable blocks `(id, text, separator)`
/// across front matter and body blocks so `Ctrl+A` and cross-scroll copy stay accurate
/// even when the document viewer virtualizes off-screen blocks.
#[must_use]
pub fn collect_full_document_blocks(
    front_matter_rows: &[yaml::YamlRowModel],
    blocks: &[RenderBlock],
) -> Vec<(TextBlockId, String, BlockSeparator)> {
    let mut out = Vec::with_capacity(front_matter_rows.len() * 2 + blocks.len());
    let mut next_id = 0usize;

    for row in front_matter_rows {
        out.push((TextBlockId(next_id), row.key.clone(), BlockSeparator::Tab));
        next_id += 1;
        out.push((
            TextBlockId(next_id),
            row.value.clone(),
            BlockSeparator::Line,
        ));
        next_id += 1;
    }

    for block in blocks {
        match &block.kind {
            BlockKind::Heading { spans, .. } | BlockKind::Paragraph { spans, .. } => {
                out.push((
                    TextBlockId(next_id),
                    inline::spans_plain_text(spans),
                    BlockSeparator::Paragraph,
                ));
                next_id += 1;
            }
            BlockKind::Code(model) => {
                out.push((
                    TextBlockId(next_id),
                    code::code_plain_text(model),
                    BlockSeparator::Paragraph,
                ));
                next_id += 1;
            }
            BlockKind::Table(model) => {
                let col_count = model.column_count();
                if col_count == 0 {
                    continue;
                }
                for row in &model.rows {
                    for col_index in 0..col_count {
                        let cell_text = row
                            .get(col_index)
                            .map(|cell| inline::spans_plain_text(&cell.spans))
                            .unwrap_or_default();
                        out.push((
                            TextBlockId(next_id),
                            cell_text,
                            table::cell_separator(col_index, col_count),
                        ));
                        next_id += 1;
                    }
                }
            }
            BlockKind::Spacer(_) | BlockKind::Separator => {}
        }
    }

    out
}

/// Renders a paragraph / list-item block.
#[must_use]
pub fn paragraph_block(
    spans: &[SpanModel],
    indent: usize,
    marker: Option<&ListMarker>,
    task: Option<TaskCheckbox>,
    ctx: &RenderContext<'_>,
) -> Element<'static, Message> {
    paragraph_block_with_selection(spans, indent, marker, task, ctx, None)
}

/// Renders an owned paragraph / list-item block, enabling selection when `target` is `Some`.
#[must_use]
pub fn paragraph_block_with_selection(
    spans: &[SpanModel],
    indent: usize,
    marker: Option<&ListMarker>,
    task: Option<TaskCheckbox>,
    ctx: &RenderContext<'_>,
    target: Option<inline::SelectionTarget<'_>>,
) -> Element<'static, Message> {
    let mut row = iced::widget::Row::new()
        .align_y(Alignment::Center)
        .spacing(if task.is_some() {
            TASK_CHECKBOX_SPACING
        } else {
            0.0
        });

    if indent > 0 {
        row = row.push(Space::new().width(Length::Fixed(indent as f32 * INDENT_UNIT)));
    }
    if let Some(marker) = marker {
        row = row.push(
            text(marker.text())
                .size(LIST_MARKER_SIZE)
                .line_height(typography::BODY.iced_line_height())
                .color(ctx.palette.text),
        );
    }
    if let Some(task) = task {
        let toggle = task_toggle_message(ctx.source_file.as_ref(), task, !task.checked);
        let check_state = if task.checked {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let source_name = ctx
            .source_file
            .as_ref()
            .map(|p| p.file_stem().and_then(|s| s.to_str()).unwrap_or("unknown"))
            .unwrap_or("inline");
        let focus_id = format!("render.task.{}.{}", source_name, task.task_index);
        let box_widget = match toggle {
            Some(message) => {
                Checkbox::standalone("", check_state, focus_id, move |_| Some(message.clone()))
            }
            None => Checkbox::standalone(
                "",
                check_state,
                format!("render.task.{}.disabled", task.task_index),
                |_| None,
            ),
        };
        row = row.push(box_widget.with_palette(Palette::pro()));
    }

    row.push(inline::rich_text_element_with_selection(
        spans,
        ctx.source_file.as_deref(),
        target,
    ))
    .into()
}

/// Renders one block into an iced element.
#[must_use]
pub fn render_block(block: &RenderBlock, ctx: &RenderContext<'_>) -> Element<'static, Message> {
    render_block_with_selection(block, TextBlockId(0), ctx)
}

/// Renders one owned block using `base_id` as its starting [`TextBlockId`] when `ctx.selection` is `Some`.
#[must_use]
pub fn render_block_with_selection(
    block: &RenderBlock,
    base_id: TextBlockId,
    ctx: &RenderContext<'_>,
) -> Element<'static, Message> {
    let target = ctx.selection.as_ref().map(|store| {
        inline::SelectionTarget::new(
            store,
            SelectionSurfaceId::MarkdownViewer,
            base_id,
            BlockSeparator::Paragraph,
        )
    });
    match &block.kind {
        BlockKind::Heading { spans, .. } => {
            heading::heading_block_with_selection(spans, ctx.source_file.as_deref(), target)
        }
        BlockKind::Paragraph {
            spans,
            indent,
            marker,
            task,
        } => paragraph_block_with_selection(spans, *indent, marker.as_ref(), *task, ctx, target),
        BlockKind::Code(model) => code::code_block_with_selection(model, target),
        BlockKind::Table(model) => {
            let table_sel = ctx
                .selection
                .as_ref()
                .map(|store| (store, SelectionSurfaceId::MarkdownViewer, base_id));
            table::table_widget_with_selection(model, table_sel)
        }
        BlockKind::Spacer(amount) => Space::new().height(*amount).into(),
        BlockKind::Separator => rule::horizontal(SEPARATOR_WIDTH).into(),
    }
}

/// Renders parsed markdown events into one column.
///
/// `available_width` is the pixel width the viewer area has been given;
/// it drives the table width solve. The returned element borrows nothing,
/// so callers can build it from a temporary event vector.
#[must_use]
pub fn render_markdown(
    events: &[RenderEvent],
    available_width: f32,
    ctx: &RenderContext<'_>,
) -> Element<'static, Message> {
    let blocks = blocks_from_events(events, available_width, ctx);
    if let Some(store) = ctx.selection.as_ref() {
        store.set_full_document_blocks(
            SelectionSurfaceId::MarkdownViewer,
            collect_full_document_blocks(&[], &blocks),
        );
    }
    let mut next_id = 0usize;
    let body_items = blocks.iter().map(|block| {
        let base_id = TextBlockId(next_id);
        next_id += block_id_count(block);
        render_block_with_selection(block, base_id, ctx)
    });
    Column::with_children(body_items)
        .spacing(BLOCK_SPACING)
        .width(Length::Fill)
        .into()
}

/// Renders pre-solved front-matter rows and document blocks without
/// re-parsing markdown or re-running FTWA table layout (`TBL-044`).
#[must_use]
pub fn render_cached_document(
    front_matter_rows: &[yaml::YamlRowModel],
    blocks: &[RenderBlock],
    ctx: &RenderContext<'_>,
) -> Element<'static, Message> {
    if let Some(store) = ctx.selection.as_ref() {
        store.set_full_document_blocks(
            SelectionSurfaceId::MarkdownViewer,
            collect_full_document_blocks(front_matter_rows, blocks),
        );
    }
    let mut children: Vec<Element<'static, Message>> = Vec::with_capacity(2);
    if !front_matter_rows.is_empty() {
        let yaml_sel = ctx
            .selection
            .as_ref()
            .map(|store| (store, SelectionSurfaceId::MarkdownViewer, TextBlockId(0)));
        children.push(yaml::yaml_block_with_selection(front_matter_rows, yaml_sel));
    }
    let mut next_id = front_matter_rows.len() * 2;
    let body_items = blocks.iter().map(|block| {
        let base_id = TextBlockId(next_id);
        next_id += block_id_count(block);
        render_block_with_selection(block, base_id, ctx)
    });
    children.push(
        Column::with_children(body_items)
            .spacing(BLOCK_SPACING)
            .width(Length::Fill)
            .into(),
    );

    container(Column::with_children(children).spacing(DOCUMENT_SPACING))
        .width(Length::Fill)
        .into()
}

/// Minimum number of rendered blocks before [`render_cached_document_virtual`]
/// switches to prefix-sum viewport culling.
pub const VIRTUALIZATION_BLOCK_THRESHOLD: usize = 120;

/// Default document viewport height assumed before the scrollable reports live
/// geometry, so first-frame and Tier-2 tests render a full initial window.
const DEFAULT_DOC_VIEWPORT_HEIGHT: f32 = 800.0;

/// Overscan margin (logical pixels) rendered above and below the visible
/// viewport to keep scrolling smooth.
const DOC_OVERSCAN_PX: f32 = 600.0;

/// Estimated average characters per wrapped prose line for block height math.
const ESTIMATED_CHARS_PER_LINE_FLOOR: usize = 24;

/// Snapshot of the document viewer's vertical scroll position and viewport
/// height, reported by `scrollable::on_scroll`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollSnapshot {
    /// Current vertical scroll offset in logical pixels.
    pub offset_y: f32,
    /// Current visible height of the document viewport in logical pixels.
    pub viewport_height: f32,
}

impl Default for ScrollSnapshot {
    fn default() -> Self {
        Self {
            offset_y: 0.0,
            viewport_height: DEFAULT_DOC_VIEWPORT_HEIGHT,
        }
    }
}

impl ScrollSnapshot {
    /// Constructs a sanitized scroll snapshot (clamping negative or non-finite
    /// values to safe defaults).
    #[must_use]
    pub fn new(offset_y: f32, viewport_height: f32) -> Self {
        let safe_offset = if offset_y.is_finite() {
            offset_y.max(0.0)
        } else {
            0.0
        };
        let safe_height = if viewport_height.is_finite() && viewport_height > 0.0 {
            viewport_height
        } else {
            DEFAULT_DOC_VIEWPORT_HEIGHT
        };
        Self {
            offset_y: safe_offset,
            viewport_height: safe_height,
        }
    }

    /// Returns the `[start_y, end_y]` window expanded by `overscan_px` on both
    /// sides.
    #[must_use]
    pub fn visible_window(self, overscan_px: f32) -> (f32, f32) {
        let overscan = if overscan_px.is_finite() {
            overscan_px.max(0.0)
        } else {
            0.0
        };
        let start = (self.offset_y - overscan).max(0.0);
        let end = self.offset_y + self.viewport_height + overscan;
        (start, end)
    }
}

/// Prefix-sum vertical height index over rendered document blocks for O(log N)
/// viewport culling and scroll-to-block offset estimation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockHeightIndex {
    /// Cumulative top offsets of length `block_count + 1` (includes
    /// [`BLOCK_SPACING`] gaps between adjacent blocks).
    offsets: Vec<f32>,
    /// Per-block estimated or measured height (excluding inter-block gap).
    heights: Vec<f32>,
    /// Height of the front-matter block above the body, when present.
    front_matter_height: f32,
}

impl BlockHeightIndex {
    /// Builds a prefix-sum index from `blocks` and optional front-matter rows.
    #[must_use]
    pub fn from_blocks(
        front_matter_rows: &[yaml::YamlRowModel],
        blocks: &[RenderBlock],
        available_width: f32,
    ) -> Self {
        let front_matter_height = if front_matter_rows.is_empty() {
            0.0
        } else {
            front_matter_rows.len() as f32 * (typography::BODY.line_height + yaml::YAML_ROW_SPACING)
                + DOCUMENT_SPACING
        };

        let mut heights = Vec::with_capacity(blocks.len());
        let mut offsets = Vec::with_capacity(blocks.len() + 1);
        offsets.push(0.0);
        let mut cursor = 0.0_f32;
        for (idx, block) in blocks.iter().enumerate() {
            let h = estimate_block_height(block, available_width);
            heights.push(h);
            cursor += h;
            if idx + 1 < blocks.len() {
                cursor += BLOCK_SPACING;
            }
            offsets.push(cursor);
        }

        Self {
            offsets,
            heights,
            front_matter_height,
        }
    }

    /// Number of indexed blocks.
    #[must_use]
    pub fn block_count(&self) -> usize {
        self.heights.len()
    }

    /// Total estimated height of the document body (including front matter).
    #[must_use]
    pub fn total_height(&self) -> f32 {
        self.front_matter_height + self.offsets.last().copied().unwrap_or(0.0)
    }

    /// Height reserved for the front-matter block above the body.
    #[must_use]
    pub fn front_matter_height(&self) -> f32 {
        self.front_matter_height
    }

    /// Top Y offset of `index` relative to the start of the document body.
    #[must_use]
    pub fn block_top(&self, index: usize) -> f32 {
        self.offsets.get(index).copied().unwrap_or(0.0)
    }

    /// Bottom Y offset of `index` relative to the start of the document body.
    #[must_use]
    pub fn block_bottom(&self, index: usize) -> f32 {
        self.block_top(index) + self.heights.get(index).copied().unwrap_or(0.0)
    }

    /// Target scrollable Y offset to bring block `index` to the top of the
    /// viewer (includes front-matter height).
    #[must_use]
    pub fn scroll_offset_for_block(&self, index: usize) -> f32 {
        self.front_matter_height + self.block_top(index)
    }

    /// Updates the measured height of a single block and shifts subsequent
    /// prefix-sum offsets accordingly.
    pub fn update_measured_height(&mut self, index: usize, height: f32) {
        if index >= self.heights.len() || !height.is_finite() || height < 0.0 {
            return;
        }
        let delta = height - self.heights[index];
        if delta.abs() <= f32::EPSILON {
            return;
        }
        self.heights[index] = height;
        for offset in &mut self.offsets[index + 1..] {
            *offset = (*offset + delta).max(0.0);
        }
    }

    /// Returns the half-open block index range overlapping `scroll` expanded by
    /// `overscan_px` on both sides.
    #[must_use]
    pub fn visible_range(&self, scroll: ScrollSnapshot, overscan_px: f32) -> Range<usize> {
        let count = self.heights.len();
        if count == 0 {
            return 0..0;
        }

        let (win_start, win_end) = scroll.visible_window(overscan_px);
        let body_start = (win_start - self.front_matter_height).max(0.0);
        let body_end = (win_end - self.front_matter_height).max(0.0);

        let start = self
            .heights
            .iter()
            .enumerate()
            .position(|(i, h)| self.offsets[i] + *h >= body_start)
            .unwrap_or(count.saturating_sub(1));

        // Use binary search on `offsets` for O(log N) upper bound discovery.
        let raw_end = self.offsets[..count].partition_point(|&top| top <= body_end);
        let end = raw_end.max(start + 1).min(count);
        start..end
    }

    /// Returns `(top_spacer_px, bottom_spacer_px)` representing blocks outside
    /// `range`, excluding the inter-block gaps adjacent to the live window.
    #[must_use]
    pub fn spacers_for_range(&self, range: &Range<usize>) -> (f32, f32) {
        let count = self.heights.len();
        if count == 0 || range.start >= range.end {
            return (0.0, 0.0);
        }
        let top = if range.start == 0 {
            0.0
        } else {
            self.front_matter_height + (self.offsets[range.start] - BLOCK_SPACING).max(0.0)
        };
        let body_total = self.offsets[count];
        let bottom = if range.end >= count {
            0.0
        } else {
            (body_total - self.block_bottom(range.end - 1) - BLOCK_SPACING).max(0.0)
        };
        (top, bottom)
    }
}

/// Estimates the rendered height (logical pixels) of one [`RenderBlock`] at
/// `available_width` for prefix-sum virtualization.
#[must_use]
pub fn estimate_block_height(block: &RenderBlock, available_width: f32) -> f32 {
    let width = available_width.max(120.0);
    let chars_per_line =
        ((width / (typography::BODY.size * 0.5)) as usize).max(ESTIMATED_CHARS_PER_LINE_FLOOR);

    match &block.kind {
        BlockKind::Heading { level, spans } => {
            let line_h = heading::heading_size(*level) * 1.3;
            let chars: usize = spans.iter().map(|s| s.text.chars().count()).sum();
            let head_cpl = ((width / (heading::heading_size(*level) * 0.55)) as usize).max(16);
            let lines = chars.div_ceil(head_cpl).max(1);
            lines as f32 * line_h
        }
        BlockKind::Paragraph { spans, indent, .. } => {
            let chars: usize = spans.iter().map(|s| s.text.chars().count()).sum();
            let effective_width = (width - *indent as f32 * INDENT_UNIT).max(100.0);
            let effective_cpl = ((effective_width / (typography::BODY.size * 0.5)) as usize)
                .max(ESTIMATED_CHARS_PER_LINE_FLOOR);
            let lines = chars.div_ceil(effective_cpl).max(1);
            lines as f32 * typography::BODY.line_height
        }
        BlockKind::Code(model) => {
            let line_count = model.content.lines().count().max(1);
            let caption = if code::has_language_caption(model) {
                typography::CAPTION.line_height + code::CODE_SPACING
            } else {
                0.0
            };
            caption
                + line_count as f32 * code::CODE_RUNG.line_height
                + 2.0 * code::CODE_PADDING
                + 2.0 * code::CODE_BORDER_WIDTH
        }
        BlockKind::Table(model) => {
            let rows = model.rows.len().max(1);
            let scroll_reserve = if model.needs_horizontal_scroll {
                sticky_scroll::SCROLLBAR_TRACK_RESERVE
            } else {
                0.0
            };
            let _ = chars_per_line;
            rows as f32
                * (typography::BODY.line_height + 2.0 * crate::ui_iced::table_width::CELL_PADDING_Y)
                + scroll_reserve
                + 2.0 * table::TABLE_PERIMETER_WIDTH
        }
        BlockKind::Spacer(amount) => (*amount).max(0.0),
        BlockKind::Separator => SEPARATOR_WIDTH,
    }
}

/// Renders a paragraph / list-item block borrowing span text directly from
/// `spans` (`Cow::Borrowed`) to eliminate per-frame `String` clones.
#[must_use]
pub fn paragraph_block_borrowed<'a>(
    spans: &'a [SpanModel],
    indent: usize,
    marker: Option<&ListMarker>,
    task: Option<TaskCheckbox>,
    ctx: &RenderContext<'_>,
) -> Element<'a, Message> {
    paragraph_block_borrowed_with_selection(spans, indent, marker, task, ctx, None)
}

/// Renders a paragraph / list-item block borrowing from `spans`, enabling selection when `target` is `Some`.
#[must_use]
pub fn paragraph_block_borrowed_with_selection<'a>(
    spans: &'a [SpanModel],
    indent: usize,
    marker: Option<&ListMarker>,
    task: Option<TaskCheckbox>,
    ctx: &RenderContext<'_>,
    target: Option<inline::SelectionTarget<'_>>,
) -> Element<'a, Message> {
    let mut row = iced::widget::Row::new()
        .align_y(Alignment::Center)
        .spacing(if task.is_some() {
            TASK_CHECKBOX_SPACING
        } else {
            0.0
        });

    if indent > 0 {
        row = row.push(Space::new().width(Length::Fixed(indent as f32 * INDENT_UNIT)));
    }
    if let Some(marker) = marker {
        row = row.push(
            text(marker.text())
                .size(LIST_MARKER_SIZE)
                .line_height(typography::BODY.iced_line_height())
                .color(ctx.palette.text),
        );
    }
    if let Some(task) = task {
        let toggle = task_toggle_message(ctx.source_file.as_ref(), task, !task.checked);
        let check_state = if task.checked {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let source_name = ctx
            .source_file
            .as_ref()
            .map(|p| p.file_stem().and_then(|s| s.to_str()).unwrap_or("unknown"))
            .unwrap_or("inline");
        let focus_id = format!("render.task.{}.{}", source_name, task.task_index);
        let box_widget = match toggle {
            Some(message) => {
                Checkbox::standalone("", check_state, focus_id, move |_| Some(message.clone()))
            }
            None => Checkbox::standalone(
                "",
                check_state,
                format!("render.task.{}.disabled", task.task_index),
                |_| None,
            ),
        };
        row = row.push(box_widget.with_palette(Palette::pro()));
    }

    row.push(inline::rich_text_element_borrowed_with_selection(
        spans,
        ctx.source_file.as_deref(),
        target,
    ))
    .into()
}

/// Renders one block borrowing all text and table cells directly from `block`.
#[must_use]
pub fn render_block_borrowed<'a>(
    block: &'a RenderBlock,
    table_index: usize,
    ctx: &RenderContext<'_>,
) -> Element<'a, Message> {
    render_block_borrowed_with_selection(block, table_index, TextBlockId(0), ctx)
}

/// Renders one block borrowing from `block`, assigning `base_id` as its starting [`TextBlockId`] when `ctx.selection` is `Some`.
#[must_use]
pub fn render_block_borrowed_with_selection<'a>(
    block: &'a RenderBlock,
    table_index: usize,
    base_id: TextBlockId,
    ctx: &RenderContext<'_>,
) -> Element<'a, Message> {
    let target = ctx.selection.as_ref().map(|store| {
        inline::SelectionTarget::new(
            store,
            SelectionSurfaceId::MarkdownViewer,
            base_id,
            BlockSeparator::Paragraph,
        )
    });
    match &block.kind {
        BlockKind::Heading { spans, .. } => heading::heading_block_borrowed_with_selection(
            spans,
            ctx.source_file.as_deref(),
            target,
        ),
        BlockKind::Paragraph {
            spans,
            indent,
            marker,
            task,
        } => paragraph_block_borrowed_with_selection(
            spans,
            *indent,
            marker.as_ref(),
            *task,
            ctx,
            target,
        ),
        BlockKind::Code(model) => code::code_block_borrowed_with_selection(model, target),
        BlockKind::Table(model) => {
            let table_sel = ctx
                .selection
                .as_ref()
                .map(|store| (store, SelectionSurfaceId::MarkdownViewer, base_id));
            table::table_widget_borrowed_with_selection(model, table_index, table_sel)
        }
        BlockKind::Spacer(amount) => Space::new().height(*amount).into(),
        BlockKind::Separator => rule::horizontal(SEPARATOR_WIDTH).into(),
    }
}

/// Renders pre-solved front-matter rows and document blocks borrowing directly
/// from the cached slices with zero per-frame `String` or table-cell clones.
#[must_use]
pub fn render_cached_document_borrowed<'a>(
    front_matter_rows: &'a [yaml::YamlRowModel],
    blocks: &'a [RenderBlock],
    ctx: &RenderContext<'_>,
) -> Element<'a, Message> {
    render_cached_document_borrowed_inner(front_matter_rows, blocks, ctx, true)
}

fn render_cached_document_borrowed_inner<'a>(
    front_matter_rows: &'a [yaml::YamlRowModel],
    blocks: &'a [RenderBlock],
    ctx: &RenderContext<'_>,
    sync_store: bool,
) -> Element<'a, Message> {
    if sync_store && let Some(store) = ctx.selection.as_ref() {
        store.set_full_document_blocks(
            SelectionSurfaceId::MarkdownViewer,
            collect_full_document_blocks(front_matter_rows, blocks),
        );
    }

    let mut children: Vec<Element<'a, Message>> = Vec::with_capacity(2);
    if !front_matter_rows.is_empty() {
        let yaml_sel = ctx
            .selection
            .as_ref()
            .map(|store| (store, SelectionSurfaceId::MarkdownViewer, TextBlockId(0)));
        children.push(yaml::yaml_block_borrowed_with_selection(
            front_matter_rows,
            yaml_sel,
        ));
    }
    let mut table_index = 0usize;
    let mut next_id = front_matter_rows.len() * 2;
    let body_items = blocks.iter().map(|block| {
        let idx = table_index;
        if matches!(block.kind, BlockKind::Table(_)) {
            table_index += 1;
        }
        let base_id = TextBlockId(next_id);
        next_id += block_id_count(block);
        render_block_borrowed_with_selection(block, idx, base_id, ctx)
    });
    children.push(
        Column::with_children(body_items)
            .spacing(BLOCK_SPACING)
            .width(Length::Fill)
            .into(),
    );

    container(Column::with_children(children).spacing(DOCUMENT_SPACING))
        .width(Length::Fill)
        .into()
}

/// Renders pre-solved front-matter rows and blocks using zero-copy borrowing
/// and prefix-sum viewport culling when `blocks.len() > VIRTUALIZATION_BLOCK_THRESHOLD`.
///
/// Populates full-document blocks on `ctx.selection` so `Ctrl+A` copies the
/// entire document even when off-screen blocks are culled.
#[must_use]
pub fn render_cached_document_virtual<'a>(
    front_matter_rows: &'a [yaml::YamlRowModel],
    blocks: &'a [RenderBlock],
    height_index: &BlockHeightIndex,
    scroll: ScrollSnapshot,
    ctx: &RenderContext<'_>,
) -> Element<'a, Message> {
    render_cached_document_virtual_inner(front_matter_rows, blocks, height_index, scroll, ctx, true)
}

/// Variant of [`render_cached_document_virtual`] for callers that have already
/// synced full-document blocks via [`DocumentRenderCache::sync_selection_blocks`].
#[must_use]
pub fn render_cached_document_virtual_presynced<'a>(
    front_matter_rows: &'a [yaml::YamlRowModel],
    blocks: &'a [RenderBlock],
    height_index: &BlockHeightIndex,
    scroll: ScrollSnapshot,
    ctx: &RenderContext<'_>,
) -> Element<'a, Message> {
    render_cached_document_virtual_inner(
        front_matter_rows,
        blocks,
        height_index,
        scroll,
        ctx,
        false,
    )
}

fn render_cached_document_virtual_inner<'a>(
    front_matter_rows: &'a [yaml::YamlRowModel],
    blocks: &'a [RenderBlock],
    height_index: &BlockHeightIndex,
    scroll: ScrollSnapshot,
    ctx: &RenderContext<'_>,
    sync_store: bool,
) -> Element<'a, Message> {
    if sync_store && let Some(store) = ctx.selection.as_ref() {
        store.set_full_document_blocks(
            SelectionSurfaceId::MarkdownViewer,
            collect_full_document_blocks(front_matter_rows, blocks),
        );
    }

    if blocks.len() <= VIRTUALIZATION_BLOCK_THRESHOLD {
        return render_cached_document_borrowed_inner(front_matter_rows, blocks, ctx, false);
    }

    let range = height_index.visible_range(scroll, DOC_OVERSCAN_PX);
    let (top_spacer, bottom_spacer) = height_index.spacers_for_range(&range);

    let mut table_index = blocks[..range.start]
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Table(_)))
        .count();
    let mut next_id = front_matter_rows.len() * 2
        + blocks[..range.start]
            .iter()
            .map(block_id_count)
            .sum::<usize>();

    let mut body_children: Vec<Element<'a, Message>> = Vec::with_capacity(range.len() + 2);
    if top_spacer > 0.0 {
        body_children.push(Space::new().height(top_spacer).into());
    }
    for block in &blocks[range.clone()] {
        let idx = table_index;
        if matches!(block.kind, BlockKind::Table(_)) {
            table_index += 1;
        }
        let base_id = TextBlockId(next_id);
        next_id += block_id_count(block);
        body_children.push(render_block_borrowed_with_selection(
            block, idx, base_id, ctx,
        ));
    }
    if bottom_spacer > 0.0 {
        body_children.push(Space::new().height(bottom_spacer).into());
    }

    let mut children: Vec<Element<'a, Message>> = Vec::with_capacity(2);
    if range.start == 0 && !front_matter_rows.is_empty() {
        let yaml_sel = ctx
            .selection
            .as_ref()
            .map(|store| (store, SelectionSurfaceId::MarkdownViewer, TextBlockId(0)));
        children.push(yaml::yaml_block_borrowed_with_selection(
            front_matter_rows,
            yaml_sel,
        ));
    }
    children.push(
        Column::with_children(body_children)
            .spacing(BLOCK_SPACING)
            .width(Length::Fill)
            .into(),
    );

    container(Column::with_children(children).spacing(DOCUMENT_SPACING))
        .width(Length::Fill)
        .into()
}

/// Renders a whole document: front-matter block (when present) above the
/// markdown body.
///
/// This is the shape `panels::center`'s viewer area appends to its
/// always-allocated `Column` — the extension point named in
/// `src/app/ui_iced/panels/center.rs:652-671`.
#[must_use]
pub fn render_document(
    events: &[RenderEvent],
    front_matter: Option<&serde_norway::Value>,
    available_width: f32,
    ctx: &RenderContext<'_>,
) -> Element<'static, Message> {
    let front_matter_rows = front_matter
        .map(|yaml| yaml::yaml_rows_from_value(yaml, available_width))
        .unwrap_or_default();
    let blocks = blocks_from_events(events, available_width, ctx);
    render_cached_document(&front_matter_rows, &blocks, ctx)
}

/// Quantizes a viewport width into 1px buckets for Layer 2 cache keys so
/// sub-pixel layout jitter does not trigger redundant FTWA re-solves.
#[must_use]
pub fn width_bucket_px(available_width: f32) -> u32 {
    if !available_width.is_finite() || available_width <= 0.0 {
        0
    } else {
        available_width.round() as u32
    }
}

/// Pre-measured, width-independent FTWA inputs for one markdown table.
struct PreMeasuredTable {
    n_cols: usize,
    max_w: Vec<f32>,
    min_w: Vec<f32>,
    sum_max: f32,
    sum_min: f32,
    cell_tokens_per_col: Vec<Vec<CellTokens>>,
    space_w: f32,
    standard_breakpoints: Option<Vec<Vec<Breakpoint>>>,
    first_wrap_breakpoints: Option<Vec<Vec<Breakpoint>>>,
}

impl std::fmt::Debug for PreMeasuredTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreMeasuredTable")
            .field("n_cols", &self.n_cols)
            .field("max_w", &self.max_w)
            .field("min_w", &self.min_w)
            .field("sum_max", &self.sum_max)
            .field("sum_min", &self.sum_min)
            .field("space_w", &self.space_w)
            .field("has_standard_bps", &self.standard_breakpoints.is_some())
            .field("has_first_wrap_bps", &self.first_wrap_breakpoints.is_some())
            .finish()
    }
}

impl PreMeasuredTable {
    fn from_cells(
        cells: &[Vec<Vec<InlineElem>>],
        padding_h: f32,
        measurer: &IcedTextMeasurer<'_>,
    ) -> Self {
        let n_cols = cells.iter().map(|row| row.len()).max().unwrap_or(0);
        if n_cols == 0 {
            return Self {
                n_cols: 0,
                max_w: Vec::new(),
                min_w: Vec::new(),
                sum_max: 0.0,
                sum_min: 0.0,
                cell_tokens_per_col: Vec::new(),
                space_w: 0.0,
                standard_breakpoints: None,
                first_wrap_breakpoints: None,
            };
        }

        let mut max_w = vec![0.0_f32; n_cols];
        let mut min_w = vec![0.0_f32; n_cols];
        let mut cell_tokens_per_col: Vec<Vec<CellTokens>> = vec![Vec::new(); n_cols];

        for row in cells {
            for (j, cell) in row.iter().enumerate() {
                let (cell_max, cell_min, tokens) = measurer.measure_cell(cell);
                if cell_max > max_w[j] {
                    max_w[j] = cell_max;
                }
                if cell_min > min_w[j] {
                    min_w[j] = cell_min;
                }
                cell_tokens_per_col[j].push(tokens);
            }
        }

        for w in &mut max_w {
            if *w <= 0.0 {
                *w = 1.0;
            }
            *w += padding_h;
        }
        for w in &mut min_w {
            if *w <= 0.0 {
                *w = 1.0;
            }
            *w += padding_h;
        }

        let sum_max = max_w.iter().sum();
        let sum_min = min_w.iter().sum();
        let space_w = measurer.space_width();

        Self {
            n_cols,
            max_w,
            min_w,
            sum_max,
            sum_min,
            cell_tokens_per_col,
            space_w,
            standard_breakpoints: None,
            first_wrap_breakpoints: None,
        }
    }

    fn ensure_standard_breakpoints(&mut self) {
        if self.standard_breakpoints.is_none() {
            let space_w = self.space_w;
            let bps = self
                .cell_tokens_per_col
                .iter()
                .map(|col_tokens| compute_column_breakpoints(col_tokens, space_w))
                .collect();
            self.standard_breakpoints = Some(bps);
        }
    }

    fn ensure_first_wrap_breakpoints(&mut self) {
        if self.first_wrap_breakpoints.is_none() {
            let space_w = self.space_w;
            let max_w = &self.max_w;
            let bps = self
                .cell_tokens_per_col
                .iter()
                .enumerate()
                .map(|(j, col_tokens)| first_wrap_column_breakpoint(col_tokens, space_w, max_w[j]))
                .collect();
            self.first_wrap_breakpoints = Some(bps);
        }
    }

    /// Runs pure FTWA width math on pre-measured inputs — skipping cell
    /// re-measurement, unused row-height `greedy_line_count`, and cell clones.
    fn solve(&mut self, available_width: f32, strategy: DeficitStrategy) -> SolvedTableGeometry {
        if self.n_cols == 0 {
            return SolvedTableGeometry {
                column_widths: Vec::new(),
                total_width: 0.0,
                needs_horizontal_scroll: false,
            };
        }

        let avail = solver_available_width(available_width);
        let content_avail = (avail - (self.n_cols as f32 - 1.0) * COLUMN_SPACING).max(0.0);
        let skip_breakpoints = matches!(
            strategy,
            DeficitStrategy::ProportionalToSlack | DeficitStrategy::WaterFillRatio
        ) || content_avail >= self.sum_max
            || content_avail < self.sum_min;

        let empty_bps: Vec<Vec<Breakpoint>>;
        let breakpoints = if skip_breakpoints {
            empty_bps = vec![Vec::new(); self.n_cols];
            empty_bps.as_slice()
        } else if strategy == DeficitStrategy::HybridMinPenaltyWaterFill {
            self.ensure_first_wrap_breakpoints();
            self.first_wrap_breakpoints.as_deref().unwrap()
        } else {
            self.ensure_standard_breakpoints();
            self.standard_breakpoints.as_deref().unwrap()
        };

        let decision = ftwa(
            &self.max_w,
            &self.min_w,
            breakpoints,
            content_avail,
            strategy,
        );
        let total_width =
            decision.widths.iter().sum::<f32>() + (self.n_cols as f32 - 1.0) * COLUMN_SPACING;

        SolvedTableGeometry {
            column_widths: decision.widths,
            total_width,
            needs_horizontal_scroll: decision.needs_horizontal_scroll,
        }
    }
}

/// Width-solved table geometry stored in Layer 2.
#[derive(Clone, Debug)]
struct SolvedTableGeometry {
    column_widths: Vec<f32>,
    total_width: f32,
    needs_horizontal_scroll: bool,
}

/// Unhighlighted block descriptors produced by Layer 1.
#[derive(Debug)]
enum BaseBlock {
    Heading {
        level: u32,
        spans: Vec<SpanModel>,
        searchable: Vec<bool>,
    },
    Paragraph {
        spans: Vec<SpanModel>,
        indent: usize,
        marker: Option<ListMarker>,
        task: Option<TaskCheckbox>,
        searchable: Vec<bool>,
    },
    Code(CodeBlockModel),
    Table {
        table_index: usize,
        rows: Vec<Vec<Vec<SpanModel>>>,
        has_searchable: Vec<Vec<Vec<bool>>>,
    },
    Spacer(f32),
    Separator,
}

fn searchable_mask(elems: &[InlineElem]) -> Vec<bool> {
    elems
        .iter()
        .map(|e| {
            matches!(
                e,
                InlineElem::Text(_, _) | InlineElem::Link(_, _) | InlineElem::Html(_)
            )
        })
        .collect()
}

fn spans_contain_query(spans: &[SpanModel], mask: &[bool], term_lower: &str) -> bool {
    spans
        .iter()
        .zip(mask.iter())
        .any(|(s, &is_searchable)| is_searchable && s.text.to_lowercase().contains(term_lower))
}

impl BaseBlock {
    fn matches_query(&self, term_lower: &str) -> bool {
        if term_lower.is_empty() {
            return false;
        }
        match self {
            Self::Heading {
                spans, searchable, ..
            }
            | Self::Paragraph {
                spans, searchable, ..
            } => spans_contain_query(spans, searchable, term_lower),
            Self::Code(model) => model.content.to_lowercase().contains(term_lower),
            Self::Table {
                rows,
                has_searchable,
                ..
            } => rows.iter().zip(has_searchable.iter()).any(|(row, rmask)| {
                row.iter()
                    .zip(rmask.iter())
                    .any(|(cell, cmask)| spans_contain_query(cell, cmask, term_lower))
            }),
            Self::Spacer(_) | Self::Separator => false,
        }
    }

    fn build_render_block(
        &self,
        tables: &[SolvedTableGeometry],
        term_lower: Option<&str>,
        is_active: bool,
        palette: Palette,
    ) -> RenderBlock {
        let kind = match self {
            Self::Heading { level, spans, .. } => {
                let spans = match term_lower {
                    Some(q) => inline::highlight_spans(spans.clone(), q, is_active, palette),
                    None => spans.clone(),
                };
                BlockKind::Heading {
                    level: *level,
                    spans,
                }
            }
            Self::Paragraph {
                spans,
                indent,
                marker,
                task,
                ..
            } => {
                let spans = match term_lower {
                    Some(q) => inline::highlight_spans(spans.clone(), q, is_active, palette),
                    None => spans.clone(),
                };
                BlockKind::Paragraph {
                    spans,
                    indent: *indent,
                    marker: *marker,
                    task: *task,
                }
            }
            Self::Code(model) => match term_lower {
                Some(q) => BlockKind::Code(code::code_block_model_with_search_arc(
                    model.language.as_deref(),
                    Arc::clone(&model.content),
                    Some(q),
                    is_active,
                    palette,
                )),
                None => BlockKind::Code(model.clone()),
            },
            Self::Table {
                table_index, rows, ..
            } => {
                let geom = &tables[*table_index];
                let mapped_rows = rows
                    .iter()
                    .enumerate()
                    .map(|(row_index, row)| {
                        let is_header = row_index == 0;
                        row.iter()
                            .enumerate()
                            .map(|(col_index, cell_spans)| {
                                let spans = match term_lower {
                                    Some(q) => inline::highlight_spans(
                                        cell_spans.clone(),
                                        q,
                                        is_active,
                                        palette,
                                    ),
                                    None => cell_spans.clone(),
                                };
                                table::TableCellModel {
                                    spans,
                                    width: geom
                                        .column_widths
                                        .get(col_index)
                                        .copied()
                                        .unwrap_or(0.0),
                                    is_header,
                                }
                            })
                            .collect()
                    })
                    .collect();
                BlockKind::Table(table::TableModel {
                    rows: mapped_rows,
                    column_widths: geom.column_widths.clone(),
                    needs_horizontal_scroll: geom.needs_horizontal_scroll,
                    total_width: geom.total_width,
                })
            }
            Self::Spacer(amount) => BlockKind::Spacer(*amount),
            Self::Separator => BlockKind::Separator,
        };
        RenderBlock {
            kind,
            scroll_to_me: is_active,
        }
    }
}

fn padding_bits(padding: TablePadding) -> [u32; 4] {
    let p = padding.sanitised();
    [
        p.top.to_bits(),
        p.bottom.to_bits(),
        p.left.to_bits(),
        p.right.to_bits(),
    ]
}

/// Layer 1: parsed document descriptors and pre-measured table inputs.
#[derive(Debug)]
struct Layer1Entry {
    doc_revision: Option<u64>,
    markdown: Option<String>,
    front_matter: Option<serde_norway::Value>,
    loaded_path: Option<PathBuf>,
    padding_bits: [u32; 4],
    palette: Palette,
    rev: u64,
    yaml_pairs: Vec<(String, String)>,
    base_blocks: Vec<BaseBlock>,
    tables: Vec<PreMeasuredTable>,
}

impl Layer1Entry {
    fn matches_rev(
        &self,
        doc_revision: u64,
        loaded_path: Option<&PathBuf>,
        ctx: &RenderContext<'_>,
    ) -> bool {
        self.doc_revision == Some(doc_revision)
            && self.loaded_path.as_ref() == loaded_path
            && self.padding_bits == padding_bits(ctx.table_padding)
            && self.palette == ctx.palette
    }

    fn matches_raw(
        &self,
        markdown: &str,
        front_matter: Option<&serde_norway::Value>,
        loaded_path: Option<&PathBuf>,
        ctx: &RenderContext<'_>,
    ) -> bool {
        self.doc_revision.is_none()
            && self.loaded_path.as_ref() == loaded_path
            && self.padding_bits == padding_bits(ctx.table_padding)
            && self.palette == ctx.palette
            && self.front_matter.as_ref() == front_matter
            && self.markdown.as_deref() == Some(markdown)
    }

    fn build_from_events(
        events: &[RenderEvent],
        front_matter: Option<&serde_norway::Value>,
        doc_revision: Option<u64>,
        markdown: Option<String>,
        loaded_path: Option<&PathBuf>,
        ctx: &RenderContext<'_>,
        rev: u64,
    ) -> Self {
        let padding_h = ctx.table_padding.sanitised().horizontal();
        let yaml_pairs = front_matter
            .and_then(crate::markdown::parse_yaml_to_pairs)
            .unwrap_or_default();

        let mut base_blocks = Vec::with_capacity(events.len());
        let mut tables = Vec::new();
        let mut task_index = 0usize;

        for event in events {
            if let RenderEvent::Heading { elems, .. } = event
                && heading::is_blank_heading(elems)
            {
                continue;
            }
            let block = match event {
                RenderEvent::FlushInline {
                    elems,
                    needs_bullet,
                    task_checked,
                    indent,
                    list_ordinal,
                } => {
                    let spans = inline::spans_from_inline(elems, inline::BODY_SIZE, ctx.palette);
                    let block = BaseBlock::Paragraph {
                        spans,
                        indent: *indent,
                        marker: needs_bullet.then(|| match list_ordinal {
                            Some(ordinal) => ListMarker::Ordinal(*ordinal),
                            None => ListMarker::Bullet,
                        }),
                        task: task_checked.map(|checked| TaskCheckbox {
                            task_index,
                            checked,
                        }),
                        searchable: searchable_mask(elems),
                    };
                    if task_checked.is_some() {
                        task_index += 1;
                    }
                    block
                }
                RenderEvent::CodeBlock { language, content } => {
                    BaseBlock::Code(code::code_block_model(language.as_deref(), content))
                }
                RenderEvent::Heading { level, elems } => BaseBlock::Heading {
                    level: *level,
                    spans: heading::heading_spans(elems, *level, ctx.palette),
                    searchable: searchable_mask(elems),
                },
                RenderEvent::Table(cells) => {
                    let table_index = tables.len();
                    tables.push(PreMeasuredTable::from_cells(
                        cells,
                        padding_h,
                        &ctx.measurer,
                    ));
                    let strong = ctx.palette.text_strong;
                    let mut has_searchable = Vec::with_capacity(cells.len());
                    let rows = cells
                        .iter()
                        .enumerate()
                        .map(|(row_index, row)| {
                            let is_header = row_index == 0;
                            let mut row_masks = Vec::with_capacity(row.len());
                            let mapped_row = row
                                .iter()
                                .map(|cell| {
                                    row_masks.push(searchable_mask(cell));
                                    let mut spans = inline::spans_from_inline(
                                        cell,
                                        inline::BODY_SIZE,
                                        ctx.palette,
                                    );
                                    if is_header {
                                        for span in &mut spans {
                                            span.color = strong;
                                        }
                                    }
                                    spans
                                })
                                .collect();
                            has_searchable.push(row_masks);
                            mapped_row
                        })
                        .collect();
                    BaseBlock::Table {
                        table_index,
                        rows,
                        has_searchable,
                    }
                }
                RenderEvent::Space(amount) => BaseBlock::Spacer(*amount),
                RenderEvent::Separator => BaseBlock::Separator,
            };
            base_blocks.push(block);
        }

        Self {
            doc_revision,
            markdown,
            front_matter: front_matter.cloned(),
            loaded_path: loaded_path.cloned(),
            padding_bits: padding_bits(ctx.table_padding),
            palette: ctx.palette,
            rev,
            yaml_pairs,
            base_blocks,
            tables,
        }
    }
}

/// Layer 2: width-solved table geometry and YAML column widths.
#[derive(Debug)]
struct Layer2Entry {
    layer1_rev: u64,
    width_bucket: u32,
    strategy: DeficitStrategy,
    rev: u64,
    yaml_widths: (f32, f32),
    tables: Vec<SolvedTableGeometry>,
}

impl Layer2Entry {
    fn matches(&self, layer1_rev: u64, width_bucket: u32, strategy: DeficitStrategy) -> bool {
        self.layer1_rev == layer1_rev
            && self.width_bucket == width_bucket
            && self.strategy == strategy
    }
}

/// Layer 3: highlighted `RenderBlock` models and prefix-sum height index.
#[derive(Debug)]
struct Layer3Entry {
    layer2_rev: u64,
    search_term: Option<String>,
    active_match_index: usize,
    matching_blocks: Vec<usize>,
    active_block_index: Option<usize>,
    front_matter_rows: Vec<yaml::YamlRowModel>,
    blocks: Vec<RenderBlock>,
    height_index: BlockHeightIndex,
}

impl Layer3Entry {
    fn matches(
        &self,
        layer2_rev: u64,
        normalized_term: Option<&str>,
        active_match_index: usize,
    ) -> bool {
        self.layer2_rev == layer2_rev
            && self.search_term.as_deref() == normalized_term
            && (normalized_term.is_none() || self.active_match_index == active_match_index)
    }
}

/// 3-layer cached document render pipeline (`TBL-044`).
///
/// * **Layer 1** (keyed on `doc_revision` or fallback `(markdown, front_matter, path, padding, palette)`):
///   parsed `BaseBlock` descriptors + pre-measured table inputs (`max_w`, `min_w`, token widths, lazy breakpoints).
/// * **Layer 2** (keyed on `(layer1_rev, width_bucket_px, strategy)`):
///   solved FTWA column widths & `needs_horizontal_scroll` (pure fast math, no re-measurement or row-height work).
/// * **Layer 3** (keyed on `(layer2_rev, search_term, active_match_index)`):
///   highlighted [`RenderBlock`] models and prefix-sum [`BlockHeightIndex`].
///   Advancing `active_match_index` only re-splits the old and new active blocks.
#[derive(Debug, Default)]
pub struct DocumentRenderCache {
    layer1: Option<Layer1Entry>,
    layer2: Option<Layer2Entry>,
    layer3: Option<Layer3Entry>,
    layer1_rebuilds: u64,
    layer2_rebuilds: u64,
    layer3_rebuilds: u64,
    full_blocks_rev: u64,
    synced_selection_rev: std::sync::Mutex<Option<u64>>,
}

impl DocumentRenderCache {
    /// Refreshes cache layers as needed from a pre-parsed [`Arc<Document>`],
    /// keying Layer 1 on the monotonic `doc_revision` in O(1) without hashing
    /// or re-parsing markdown.
    ///
    /// Returns `true` if any layer was recomputed, `false` on a full hit.
    pub fn refresh_with_doc(
        &mut self,
        doc_revision: u64,
        doc: &Arc<Document>,
        loaded_path: Option<&PathBuf>,
        available_width: f32,
        ctx: &RenderContext<'_>,
    ) -> bool {
        let l1_hit = self
            .layer1
            .as_ref()
            .is_some_and(|l1| l1.matches_rev(doc_revision, loaded_path, ctx));
        let mut rebuilt = false;
        if !l1_hit {
            self.layer1_rebuilds += 1;
            let entry = Layer1Entry::build_from_events(
                doc.events(),
                doc.yaml(),
                Some(doc_revision),
                None,
                loaded_path,
                ctx,
                self.layer1_rebuilds,
            );
            self.layer1 = Some(entry);
            rebuilt = true;
        }
        rebuilt |= self.refresh_layers_2_and_3(available_width, ctx);
        rebuilt
    }

    /// Refreshes the cached descriptors when any input differs from the last
    /// build. Returns `true` if any layer was recomputed, `false` on a full hit.
    pub fn refresh(
        &mut self,
        markdown: &str,
        front_matter: Option<&serde_norway::Value>,
        loaded_path: Option<&PathBuf>,
        available_width: f32,
        ctx: &RenderContext<'_>,
    ) -> bool {
        let l1_hit = self
            .layer1
            .as_ref()
            .is_some_and(|l1| l1.matches_raw(markdown, front_matter, loaded_path, ctx));
        let mut rebuilt = false;
        if !l1_hit {
            self.layer1_rebuilds += 1;
            let events = crate::markdown::parse_markdown_to_events(markdown);
            let entry = Layer1Entry::build_from_events(
                &events,
                front_matter,
                None,
                Some(markdown.to_owned()),
                loaded_path,
                ctx,
                self.layer1_rebuilds,
            );
            self.layer1 = Some(entry);
            rebuilt = true;
        }
        rebuilt |= self.refresh_layers_2_and_3(available_width, ctx);
        rebuilt
    }

    fn refresh_layers_2_and_3(&mut self, available_width: f32, ctx: &RenderContext<'_>) -> bool {
        let l1 = self.layer1.as_mut().expect("layer1 initialized");
        let l1_rev = l1.rev;
        let width_bucket = width_bucket_px(available_width);
        let strategy = ctx.strategy;
        let mut rebuilt = false;

        let l2_hit = self
            .layer2
            .as_ref()
            .is_some_and(|l2| l2.matches(l1_rev, width_bucket, strategy));
        if !l2_hit {
            self.layer2_rebuilds += 1;
            let solved_width = available_width.max(0.0);
            let yaml_widths = yaml::yaml_column_widths(solved_width);
            let tables = l1
                .tables
                .iter_mut()
                .map(|tbl| tbl.solve(solved_width, strategy))
                .collect();
            self.layer2 = Some(Layer2Entry {
                layer1_rev: l1_rev,
                width_bucket,
                strategy,
                rev: self.layer2_rebuilds,
                yaml_widths,
                tables,
            });
            rebuilt = true;
        }

        let l2 = self.layer2.as_ref().expect("layer2 initialized");
        let l2_rev = l2.rev;
        let normalized_term = ctx.search_term.filter(|term| !term.trim().is_empty());
        let l3_hit = self
            .layer3
            .as_ref()
            .is_some_and(|l3| l3.matches(l2_rev, normalized_term, ctx.active_match_index));
        if l3_hit {
            return rebuilt;
        }

        let term_lower = normalized_term.map(str::to_lowercase);
        self.layer3_rebuilds += 1;

        // Fast incremental path: when only `active_match_index` moved within
        // the same Layer 2 layout and same query, re-highlight only the old
        // and new active blocks.
        let can_patch_active_only = self.layer3.as_ref().is_some_and(|l3| {
            l3.layer2_rev == l2_rev
                && l3.search_term.as_deref() == normalized_term
                && normalized_term.is_some()
        });
        if can_patch_active_only {
            let l3 = self.layer3.as_mut().expect("layer3 exists");
            let q = term_lower.as_deref();
            let old_active = l3.active_block_index;
            let new_active = l3.matching_blocks.get(ctx.active_match_index).copied();
            if let Some(old_idx) = old_active
                && old_idx < l3.blocks.len()
                && old_idx < l1.base_blocks.len()
            {
                l3.blocks[old_idx] =
                    l1.base_blocks[old_idx].build_render_block(&l2.tables, q, false, ctx.palette);
            }
            if let Some(new_idx) = new_active
                && new_idx < l3.blocks.len()
                && new_idx < l1.base_blocks.len()
            {
                l3.blocks[new_idx] =
                    l1.base_blocks[new_idx].build_render_block(&l2.tables, q, true, ctx.palette);
            }
            l3.active_match_index = ctx.active_match_index;
            l3.active_block_index = new_active;
            return true;
        }

        let (key_width, value_width) = l2.yaml_widths;
        let front_matter_rows = l1
            .yaml_pairs
            .iter()
            .enumerate()
            .map(|(index, (key, value))| yaml::YamlRowModel {
                key: key.clone(),
                value: value.clone(),
                key_width,
                value_width,
                striped: yaml::is_striped(index),
            })
            .collect::<Vec<_>>();

        let mut matching_blocks = Vec::new();
        let mut active_block_index = None;
        let mut blocks = Vec::with_capacity(l1.base_blocks.len());
        for (idx, base) in l1.base_blocks.iter().enumerate() {
            let is_match = term_lower.as_deref().is_some_and(|q| base.matches_query(q));
            let is_active = if is_match {
                let ord = matching_blocks.len();
                matching_blocks.push(idx);
                if ord == ctx.active_match_index {
                    active_block_index = Some(idx);
                    true
                } else {
                    false
                }
            } else {
                false
            };
            let active_term = if is_match {
                term_lower.as_deref()
            } else {
                None
            };
            blocks.push(base.build_render_block(&l2.tables, active_term, is_active, ctx.palette));
        }

        let height_index =
            BlockHeightIndex::from_blocks(&front_matter_rows, &blocks, available_width);

        self.full_blocks_rev += 1;
        self.layer3 = Some(Layer3Entry {
            layer2_rev: l2_rev,
            search_term: normalized_term.map(str::to_owned),
            active_match_index: ctx.active_match_index,
            matching_blocks,
            active_block_index,
            front_matter_rows,
            blocks,
            height_index,
        });
        true
    }

    /// Borrows the cached `(front_matter_rows, blocks)` when every cache key
    /// component matches the caller's live `doc_revision` inputs.
    #[must_use]
    pub fn get_if_matching_rev(
        &self,
        doc_revision: u64,
        loaded_path: Option<&PathBuf>,
        available_width: f32,
        ctx: &RenderContext<'_>,
    ) -> Option<(&[yaml::YamlRowModel], &[RenderBlock])> {
        let l1 = self.layer1.as_ref()?;
        let l2 = self.layer2.as_ref()?;
        let l3 = self.layer3.as_ref()?;
        let normalized_term = ctx.search_term.filter(|term| !term.trim().is_empty());
        if l1.matches_rev(doc_revision, loaded_path, ctx)
            && l2.matches(l1.rev, width_bucket_px(available_width), ctx.strategy)
            && l3.matches(l2.rev, normalized_term, ctx.active_match_index)
        {
            Some((&l3.front_matter_rows, &l3.blocks))
        } else {
            None
        }
    }

    /// Borrows the cached `(front_matter_rows, blocks)` when every cache key
    /// component matches the caller's live inputs.
    #[must_use]
    pub fn get_if_matching(
        &self,
        markdown: &str,
        front_matter: Option<&serde_norway::Value>,
        loaded_path: Option<&PathBuf>,
        available_width: f32,
        ctx: &RenderContext<'_>,
    ) -> Option<(&[yaml::YamlRowModel], &[RenderBlock])> {
        let l1 = self.layer1.as_ref()?;
        let l2 = self.layer2.as_ref()?;
        let l3 = self.layer3.as_ref()?;
        let normalized_term = ctx.search_term.filter(|term| !term.trim().is_empty());
        if l1.matches_raw(markdown, front_matter, loaded_path, ctx)
            && l2.matches(l1.rev, width_bucket_px(available_width), ctx.strategy)
            && l3.matches(l2.rev, normalized_term, ctx.active_match_index)
        {
            Some((&l3.front_matter_rows, &l3.blocks))
        } else {
            None
        }
    }

    /// Returns the cached prefix-sum [`BlockHeightIndex`] for the current Layer 3 blocks.
    #[must_use]
    pub fn height_index(&self) -> Option<&BlockHeightIndex> {
        self.layer3.as_ref().map(|l3| &l3.height_index)
    }

    /// Returns the estimated scrollable Y offset of the active search match block.
    #[must_use]
    pub fn scroll_offset_for_active_match(&self) -> Option<f32> {
        let l3 = self.layer3.as_ref()?;
        let idx = l3.active_block_index?;
        Some(l3.height_index.scroll_offset_for_block(idx))
    }

    /// Number of times Layer 1 parsed markdown and measured table cells.
    #[must_use]
    pub fn layer1_rebuilds(&self) -> u64 {
        self.layer1_rebuilds
    }

    /// Number of times Layer 2 ran FTWA width solving.
    #[must_use]
    pub fn layer2_rebuilds(&self) -> u64 {
        self.layer2_rebuilds
    }

    /// Number of times Layer 3 rebuilt highlighted block models.
    #[must_use]
    pub fn layer3_rebuilds(&self) -> u64 {
        self.layer3_rebuilds
    }

    /// Syncs the full document's ordered selectable blocks into `store` once per
    /// full Layer 3 rebuild so virtualized `Ctrl+A` and cross-scroll copy cover
    /// the entire document without per-frame allocations.
    pub fn sync_selection_blocks(&self, store: &SelectionStore) {
        let Some(l3) = self.layer3.as_ref() else {
            return;
        };
        let mut synced = self
            .synced_selection_rev
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *synced == Some(self.full_blocks_rev) {
            return;
        }
        let all_blocks = collect_full_document_blocks(&l3.front_matter_rows, &l3.blocks);
        store.set_full_document_blocks(SelectionSurfaceId::MarkdownViewer, all_blocks);
        *synced = Some(self.full_blocks_rev);
    }

    /// Number of times this cache has rebuilt its final render blocks (Layer 3).
    #[must_use]
    pub fn rebuild_count(&self) -> u64 {
        self.layer3_rebuilds
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
