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
//! * **Viewport culling.** Off-screen events are rendered in full. iced
//!   `scrollable` virtualises nothing by itself, and culling needs live
//!   scroll offsets that the pure view does not have.
//! * **Scroll-to-target execution.** The pure layer still *marks* the
//!   first block matching a search term ([`RenderBlock::scroll_to_me`]),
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

use crate::markdown::model::{InlineElem, RenderEvent};
use crate::markdown::table_width::DeficitStrategy;
use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::message::{Message, RenderMessage};
use crate::ui_iced::table_width::TablePadding;
use crate::ui_iced::table_width::{IcedTextMeasurer, TextMetrics};
use hoarfrost::token::{shape, space, typography};
use hoarfrost::widget::toggle_model::CheckState;
use hoarfrost::widget::toggle_widget::Checkbox;
use iced::widget::{Column, Space, container, rule, text};
use iced::{Alignment, Element, Length};
use std::path::PathBuf;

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
}

impl RenderContext<'static> {
    /// A context with the FastMD palette, the heuristic measurer and no
    /// search term.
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

/// Renders a paragraph / list-item block.
#[must_use]
pub fn paragraph_block(
    spans: &[SpanModel],
    indent: usize,
    marker: Option<&ListMarker>,
    task: Option<TaskCheckbox>,
    ctx: &RenderContext<'_>,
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

    row.push(inline::rich_text_block(spans, ctx.source_file.as_deref()))
        .into()
}

/// Renders one block into an iced element.
#[must_use]
pub fn render_block(block: &RenderBlock, ctx: &RenderContext<'_>) -> Element<'static, Message> {
    match &block.kind {
        BlockKind::Heading { spans, .. } => {
            heading::heading_block(spans, ctx.source_file.as_deref())
        }
        BlockKind::Paragraph {
            spans,
            indent,
            marker,
            task,
        } => paragraph_block(spans, *indent, marker.as_ref(), *task, ctx),
        BlockKind::Code(model) => code::code_block(model),
        BlockKind::Table(model) => table::table_widget(model),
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
    Column::with_children(blocks.iter().map(|block| render_block(block, ctx)))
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
    let mut children: Vec<Element<'static, Message>> = Vec::with_capacity(2);
    if !front_matter_rows.is_empty() {
        children.push(yaml::yaml_block(front_matter_rows));
    }
    children.push(
        Column::with_children(blocks.iter().map(|block| render_block(block, ctx)))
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

#[derive(Debug)]
struct CachedDocumentEntry {
    markdown: String,
    front_matter: Option<serde_norway::Value>,
    loaded_path: Option<PathBuf>,
    strategy: DeficitStrategy,
    available_width_bits: u32,
    search_term: Option<String>,
    active_match_index: usize,
    front_matter_rows: Vec<yaml::YamlRowModel>,
    blocks: Vec<RenderBlock>,
}

impl CachedDocumentEntry {
    fn matches(
        &self,
        markdown: &str,
        front_matter: Option<&serde_norway::Value>,
        loaded_path: Option<&PathBuf>,
        available_width: f32,
        ctx: &RenderContext<'_>,
    ) -> bool {
        let normalized_term = ctx.search_term.filter(|term| !term.trim().is_empty());
        let search_matches = self.search_term.as_deref() == normalized_term
            && (normalized_term.is_none() || self.active_match_index == ctx.active_match_index);
        self.available_width_bits == available_width.to_bits()
            && self.strategy == ctx.strategy
            && search_matches
            && self.loaded_path.as_ref() == loaded_path
            && self.front_matter.as_ref() == front_matter
            && self.markdown == markdown
    }
}

/// Cached pre-parsed and FTWA-solved document descriptors (`TBL-044`).
///
/// Retained on [`AppState`](crate::ui_iced::app::AppState) and refreshed in
/// [`AppState::rebuild_view_models`](crate::ui_iced::app::AppState::rebuild_view_models)
/// only when the document text, front matter, source path, table-wrap
/// strategy, available render width, or active in-document search state
/// actually changes. Unrelated UI messages (`CursorMoved`, menu hover, tooltip
/// ticks) therefore hit the cache without re-parsing markdown or re-shaping
/// table cells.
#[derive(Debug, Default)]
pub struct DocumentRenderCache {
    entry: Option<CachedDocumentEntry>,
    rebuilds: u64,
}

impl DocumentRenderCache {
    /// Refreshes the cached descriptors when any input differs from the last
    /// build. Returns `true` if the cache was recomputed, `false` on a cache
    /// hit.
    pub fn refresh(
        &mut self,
        markdown: &str,
        front_matter: Option<&serde_norway::Value>,
        loaded_path: Option<&PathBuf>,
        available_width: f32,
        ctx: &RenderContext<'_>,
    ) -> bool {
        if self.entry.as_ref().is_some_and(|cached| {
            cached.matches(markdown, front_matter, loaded_path, available_width, ctx)
        }) {
            return false;
        }

        let events = crate::markdown::parse_markdown_to_events(markdown);
        let front_matter_rows = front_matter
            .map(|yaml| yaml::yaml_rows_from_value(yaml, available_width))
            .unwrap_or_default();
        let blocks = blocks_from_events(&events, available_width, ctx);

        self.entry = Some(CachedDocumentEntry {
            markdown: markdown.to_owned(),
            front_matter: front_matter.cloned(),
            loaded_path: loaded_path.cloned(),
            strategy: ctx.strategy,
            available_width_bits: available_width.to_bits(),
            search_term: ctx
                .search_term
                .filter(|term| !term.trim().is_empty())
                .map(str::to_owned),
            active_match_index: ctx.active_match_index,
            front_matter_rows,
            blocks,
        });
        self.rebuilds += 1;
        true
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
        let cached = self.entry.as_ref()?;
        if cached.matches(markdown, front_matter, loaded_path, available_width, ctx) {
            Some((&cached.front_matter_rows, &cached.blocks))
        } else {
            None
        }
    }

    /// Number of times this cache has parsed markdown and solved layouts.
    #[must_use]
    pub fn rebuild_count(&self) -> u64 {
        self.rebuilds
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
