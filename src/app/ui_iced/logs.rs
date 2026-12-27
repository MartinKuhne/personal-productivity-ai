//! Background-process log viewer (UI-047).
//!
//! # One ring buffer, read-only
//!
//! The rows rendered here come from a single source: [`BackgroundLogs`]
//! (`src/app/background/logs.rs:262-337`) — a
//! `VecDeque<BackgroundLogEntry>` bounded by `MAX_LOG_ENTRIES` (10 000,
//! `logs.rs:14`) shared as `SharedBackgroundLogs = Arc<Mutex<BackgroundLogs>>`
//! (`logs.rs:339`). REQ-460..465 own that buffer and this module leaves them
//! untouched: [`BackgroundLogsViewModel::from_logs`] takes `&BackgroundLogs`
//! and calls only [`BackgroundLogs::get_logs`] (`logs.rs:301`). It never
//! calls `push_log` / `clear_logs`, never locks, never reads a file and never
//! touches the bus — the reducer snapshots the buffer and hands the snapshot
//! down.
//!
//! # Reused, not reimplemented ([RUST-051])
//!
//! The filter predicate is [`is_log_visible`] / [`filter_logs`]. Neither takes
//! a UI-framework type, so the pair lives here and every caller filters
//! through literally the same code, which keeps UI-047's filtering behaviour
//! identical everywhere it is used.
//!
//! # Auto-scroll is an intent, not an action
//!
//! iced 0.14 has no built-in stick-to-bottom flag — programmatic scrolling is
//! a runtime *operation* dispatched from `update`
//! (`iced::widget::operation::scrollable::scroll_to`,
//! `iced_runtime-0.14.0/src/widget/operation.rs:31-39`). The pure layer
//! therefore computes **whether** to follow and the reducer performs it:
//!
//! ```text
//! Scrollable::on_scroll ─▶ Message::Logs(ScrollReported { .. })   (view emits)
//!                                   │
//!              should_follow(auto_scroll, Some(snapshot))          (pure decision)
//!                                   │
//!   scroll_to(LOG_SCROLLABLE_ID, AbsoluteOffset { y: snapshot.max_offset() })
//!                                                         (reducer Task)
//! ```
//!
//! The rule: follow only while the preference is on **and** the viewport was
//! already at the end — or the content is shorter than the viewport, the
//! negative-offset "stuck" case. A user who has scrolled up is never yanked
//! back down. With no report yet ([`should_follow`] gets `None`) the intent is
//! *false*: the view must not invent a scroll position it has never been told
//! about.
//!
//! # Row colour tokens — and why there is no severity mapping
//!
//! There is no level to map: [`BackgroundLogEntry`] carries `timestamp`,
//! `category` and `message` only (`src/app/bus/events/messages.rs:63-68`) —
//! no severity field exists in the ring buffer. Every row is painted with the
//! same two tokens (`palette.log_timestamp` on the time column,
//! `palette.log_category` on the `[Category]` tag, default body text for the
//! message). [`category_color`] is still an exhaustive `match` over all seven
//! [`LogCategory`] variants so the choice is explicit and a future variant is
//! a compile error rather than a silent fall-through ([RUST-041] drift note).
//! No numeric colour is introduced anywhere.
//!
//! # Verified iced 0.14 APIs (local registry sources)
//!
//! | API | Citation |
//! | --- | --- |
//! | `table(columns, rows)` / `column(header, view)` | `iced_widget-0.14.2/src/table.rs:18-28` / `:34-49` |
//! | `Column::width` | `iced_widget-0.14.2/src/table.rs:650-653` |
//! | `table::Style` carries only `separator_x`/`separator_y` | `iced_widget-0.14.2/src/table.rs:676-681` |
//! | `scrollable(...)` builder: `.id` / `.height` / `.on_scroll` | `iced_widget-0.14.2/src/scrollable.rs:144-168` |
//! | `scrollable::Viewport::{absolute_offset, bounds, content_bounds}` | `iced_widget-0.14.2/src/scrollable.rs:1739-1782` |
//! | `checkbox(is_checked)` + `.label` + `.on_toggle` | `iced_widget-0.14.2/src/helpers.rs:1281-1289`, `checkbox.rs:145`, `:155` |
//! | `widget::Id: From<&'static str>` | `iced_core-0.14.0/src/widget/id.rs:26-30` |
//! | reducer-side `operation::scrollable::{scroll_to, snap_to_end}` | `iced_runtime-0.14.0/src/widget/operation.rs:23-39` |
//!
//! Unit tests live in the sibling `logs_tests.rs` sidecar.

#[cfg(test)]
#[path = "logs_tests.rs"]
mod tests;

use std::ops::{Deref, Range};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use hoarfrost::composite::virtual_list::VirtualMetrics;
use hoarfrost::widget::button::ButtonVariant;
use hoarfrost::widget::button_widget::Button;
use hoarfrost::widget::text_input::{InputKind, TextInput};
use iced::widget::{Column, Row, Space, checkbox, container, pick_list, rule, scrollable, text};
use iced::{Alignment, Element, Length};

use crate::background::logs::{
    BackgroundLogs, LOG_TIMESTAMP_FORMAT, LogEntryMeta, SharedBackgroundLogs,
};
use crate::bus::events::messages::{BackgroundLogEntry, LogCategory};
use crate::bus::events::user_command::UserCommand;
use crate::ui::app::FastMdApp;
use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::message::{LogsMessage, Message};
use hoarfrost::surface::movable::{AutoScrollSetting, FollowState, ScrollGeometry};
use hoarfrost::token::shape;
use hoarfrost::token::space;
use hoarfrost::token::typography::{self, TypeRung};

/// Log filter predicate.
///
/// Determines if a log entry matches the given category and search text.
/// Inputs: `log` (the log entry), `category` (optional filter category), `search_lower` (lowercase search string).
/// Outputs: `bool` - true if the log passes the filters.
/// Purity: Pure.
/// Preconditions: `search_lower` must be pre-lowercased for optimal performance.
/// Postconditions: Returns deterministic boolean based on exact category match and substring search match.
#[must_use]
pub fn is_log_visible(
    log: &BackgroundLogEntry,
    category: Option<LogCategory>,
    search_lower: &str,
) -> bool {
    if let Some(cat) = category
        && log.category != cat
    {
        return false;
    }
    search_lower.is_empty() || log.message.to_lowercase().contains(search_lower)
}

/// Filters an iterator of log entries based on category and search text.
/// Inputs: `logs` (iterator of log entries), `category` (optional filter), `search_text` (raw search string).
/// Outputs: `Vec<BackgroundLogEntry>` - a collection of cloned log entries that match the criteria.
/// Purity: Pure.
/// Preconditions: `logs` is a valid iterator.
/// Postconditions: Returns a freshly allocated `Vec` containing only the logs that passed `is_log_visible`.
pub fn filter_logs<'a>(
    logs: impl Iterator<Item = &'a BackgroundLogEntry>,
    category: Option<LogCategory>,
    search_text: &str,
) -> Vec<BackgroundLogEntry> {
    let search_lower = search_text.to_lowercase();
    logs.filter(|log| is_log_visible(log, category, &search_lower))
        .cloned()
        .collect()
}

/// `chrono` format of the timestamp column: `HH:MM:SS.mmm`.
pub const TIMESTAMP_FORMAT: &str = LOG_TIMESTAMP_FORMAT;

/// Default viewport height assumed before the scrollable reports geometry so
/// first-frame and Tier-2 tests render an initial window of rows.
const DEFAULT_LOG_VIEWPORT_HEIGHT: f32 = 400.0;

/// Extra rows materialized above and below the visible log viewport.
const LOG_OVERSCAN_ROWS: usize = 8;

/// Fixed height of a single virtualized log row in logical points.
const LOG_ROW_HEIGHT: f32 = ROW_RUNG.line_height + CELL_PADDING_Y * 2.0;

/// Fixed column width for the `HH:MM:SS.mmm` timestamp column.
const TIMESTAMP_COL_WIDTH: f32 = 88.0;

/// Fixed column width for the `[Category]` tag column.
const CATEGORY_COL_WIDTH: f32 = 112.0;

/// Horizontal spacing between columns in a virtualized log row.
const LOG_COL_SPACING: f32 = space::XS;

/// The rung every log row paints at — `type.body` (`UIF-TOK-004`).
pub const ROW_RUNG: TypeRung = typography::BODY;

/// Logical point size of every log row.
pub const ROW_TEXT_SIZE: f32 = ROW_RUNG.size;

/// Horizontal padding inside a log-table cell — `space.xs` (`UIF-TOK-001`).
pub const CELL_PADDING_X: f32 = space::XS;

/// Vertical padding inside a log-table cell.
///
/// `1.0` is not a `space` rung — `space.2xs` is `2.0` and there is nothing
/// between it and zero. Binding it would move every log row by a pixel,
/// which is a density re-tune of the Logs panel rather than a token
/// binding, and that re-tune is not this increment's call. Recorded as an
/// enumerated exception in
/// [`APP_ALLOW_LIST`](crate::ui_iced::token_lint_gate::APP_ALLOW_LIST) so
/// the next pass over Logs inherits a named list instead of an unmeasured
/// one.
pub const CELL_PADDING_Y: f32 = 1.0;

/// Padding around the whole viewer.
///
/// `6.0` sits exactly between `space.xs` (4) and `space.sm` (8) and is on
/// neither. INT-7c broke that tie on *role* everywhere else — `SM` for
/// sibling gaps, `XS` for inner padding — but the viewer's outer padding
/// is neither, and moving it changes the panel's whole measure. Enumerated
/// in
/// [`APP_ALLOW_LIST`](crate::ui_iced::token_lint_gate::APP_ALLOW_LIST)
/// rather than guessed at.
pub const PANEL_PADDING: f32 = 6.0;

/// Spacing between the controls in the filter row.
pub const FILTER_SPACING: f32 = 6.0;

/// Width of the horizontal rule under the filter row —
/// `shape.border.hairline` (`UIF-TOK-003`).
pub const SEPARATOR_WIDTH: f32 = shape::BORDER_HAIRLINE;

/// Slack, in logical points, allowed when deciding whether the viewport is
/// "at the bottom".
///
/// iced reports the offset after its own clamping and rounding, so an exact
/// `f32` comparison would drop the stick on a sub-pixel difference; 1 pt is
/// far below what a user can perceive and far above the accumulation error
/// of a frame's worth of rows.
///
/// # Delta against the framework's `AT_BOTTOM_TOLERANCE`
///
/// `hoarfrost::surface::movable::AT_BOTTOM_TOLERANCE` is `space::XXS` =
/// **2.0 pt**. This margin stays **1.0 pt**, deliberately narrower, and the
/// follow decision therefore uses this value rather than the framework's
/// `ScrollGeometry::at_bottom`. Adopting 2.0 would widen the band in which
/// a viewport still counts as "at the tail", so a log the user has scrolled
/// up by 1.5 pt would keep being yanked down — precisely the behaviour
/// `logs_tests::just_short_of_the_end_is_at_bottom` and
/// `logs_tests::past_the_margin_is_not_at_bottom` pin from the other side
/// (the latter asserts a viewport 2.0 pt short is **not** at the bottom,
/// which under the framework's tolerance would flip to at-bottom).
///
/// Widening it is a behaviour change that needs its own decision; INT-6
/// unifies the decision *matrix* (`FollowState::resolve`) without silently
/// moving the position threshold underneath the existing pins.
pub const BOTTOM_STICK_TOLERANCE: f32 = 1.0;

/// Stable iced widget id of the log list's `scrollable`.
///
/// The reducer needs a stable id to aim a
/// `operation::scrollable::scroll_to` at
/// (`iced_runtime-0.14.0/src/widget/operation.rs:31-39`); a widget without
/// an explicit id cannot be scrolled programmatically at all. Named once
/// here so the view and the reducer cannot drift apart ([RUST-021]).
pub const LOG_SCROLLABLE_ID: &str = "background_logs_scroll";

/// Stable focus id for the background-log search input (UI-047).
pub const LOG_SEARCH_INPUT_FOCUS_ID: &str = "background_logs_search_input";

/// Stable focus id for the Clear button in the log filter row.
pub const CLEAR_BUTTON_ID: &str = "background_logs_clear_button";

/// Stable focus id for the `Close` button in the movable log card's footer
/// (§4.7.1 footer).
///
/// Named once here so the view and any reducer-side focus routing cannot
/// drift apart ([RUST-021], AGENTS §5).
pub const LOGS_CLOSE_BUTTON_ID: &str = "logs_close";

/// Formatted timestamp of a log row ([`TIMESTAMP_FORMAT`]).
///
/// Purity: pure function of `timestamp`.
#[must_use]
pub fn timestamp_text(timestamp: &chrono::DateTime<chrono::Local>) -> String {
    timestamp.format(TIMESTAMP_FORMAT).to_string()
}

/// The bracketed category tag of a log row, e.g. `[Indexer]`.
///
/// The label comes from [`LogCategory`]'s own `Display` impl
/// (`src/app/bus/events/messages.rs:41-54`), so no label literal is added
/// to this layer and every category the buffer can produce is covered by
/// construction.
///
/// Purity: pure function of `category`.
#[must_use]
pub fn category_tag(category: LogCategory) -> String {
    format!("[{category}]")
}

/// Colour token of the category tag.
///
/// The single `log_category` token is used for **every** category; there is
/// no per-severity colour in the data and none is invented here. The
/// `match` is exhaustive over all seven [`LogCategory`] variants anyway, so
/// differentiating a category later is a deliberate, compiler-checked edit
/// rather than a fall-through.
///
/// Purity: pure function of `category`.
#[must_use]
pub fn category_color(category: LogCategory) -> iced::Color {
    let palette = Palette::fastmd_dark();
    match category {
        LogCategory::Indexer
        | LogCategory::Watcher
        | LogCategory::PdfConverter
        | LogCategory::ImageVision
        | LogCategory::LlmTools
        | LogCategory::Print
        | LogCategory::Batch => palette.log_category,
    }
}

/// Colour token of the timestamp column (`palette.log_timestamp`).
///
/// Purity: pure.
#[must_use]
pub fn timestamp_color() -> iced::Color {
    Palette::fastmd_dark().log_timestamp
}

/// Colour token of the message column (the default body `text` token; no
/// colour is applied to the message label beyond it).
///
/// Purity: pure.
#[must_use]
pub fn message_color() -> iced::Color {
    Palette::fastmd_dark().text
}

/// One entry in the category filter pick list (UI-047's category combo).
///
/// The `category` field — not the label — is what the message carries, so a
/// label can never be mistaken for the "show everything" entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CategoryFilterOption {
    /// Label rendered on the combo button and in the dropdown.
    pub label: String,
    /// The category this option selects; `None` shows every category.
    pub category: Option<LogCategory>,
}

impl CategoryFilterOption {
    /// The "show every category" entry ([`strings::LOG_CATEGORY_ALL`]).
    #[must_use]
    pub fn all() -> Self {
        Self {
            label: strings::LOG_CATEGORY_ALL.to_string(),
            category: None,
        }
    }

    /// A single-category entry labelled with `label`.
    #[must_use]
    pub fn for_category(category: LogCategory, label: &str) -> Self {
        Self {
            label: label.to_string(),
            category: Some(category),
        }
    }

    /// The intent this option publishes when picked.
    #[must_use]
    pub fn command(&self) -> Message {
        Message::Logs(LogsMessage::CategoryFilterChanged(self.category))
    }
}

impl std::fmt::Display for CategoryFilterOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// The category filter options, in display order: "All" first, then the
/// five categories the combo offers, each labelled from
/// [`crate::ui::strings`].
///
/// `LogCategory::Print` and `LogCategory::Batch` are *not* offered here,
/// even though the ring buffer can produce both (`logs.rs:51-54` routes
/// `print`/`batch` targets into them). Their rows still render and are
/// reachable through the "All" view and the text search. Widening the list
/// is a product decision — it needs two new `strings` constants.
#[must_use]
pub fn category_filter_options() -> Vec<CategoryFilterOption> {
    vec![
        CategoryFilterOption::all(),
        CategoryFilterOption::for_category(LogCategory::Indexer, strings::LOG_CATEGORY_INDEXER),
        CategoryFilterOption::for_category(LogCategory::Watcher, strings::LOG_CATEGORY_WATCHER),
        CategoryFilterOption::for_category(
            LogCategory::PdfConverter,
            strings::LOG_CATEGORY_PDF_CONVERTER,
        ),
        CategoryFilterOption::for_category(
            LogCategory::ImageVision,
            strings::LOG_CATEGORY_IMAGE_VISION,
        ),
        CategoryFilterOption::for_category(LogCategory::LlmTools, strings::LOG_CATEGORY_LLM_TOOLS),
    ]
}

/// The vertical scroll geometry of one frame of the log list, in logical
/// points.
///
/// A plain data mirror of `iced::widget::scrollable::Viewport`
/// (`iced_widget-0.14.2/src/scrollable.rs:1730-1782`) so the auto-scroll
/// rule is testable: `Viewport`'s own fields are private and it has no public
/// constructor, so a unit test cannot build one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollSnapshot {
    /// How far the content is scrolled down from the top.
    pub offset_y: f32,
    /// Height of the visible viewport.
    pub viewport_height: f32,
    /// Total height of the scrolled content.
    pub content_height: f32,
}

impl ScrollSnapshot {
    /// Offset of the last row's bottom edge: `content - viewport`, floored
    /// at `0.0` so content shorter than the viewport cannot go negative.
    ///
    /// This is the `y` the reducer passes to
    /// `operation::scrollable::scroll_to` to reach the bottom.
    ///
    /// Purity: pure.
    #[must_use]
    pub fn max_offset(&self) -> f32 {
        (self.content_height - self.viewport_height).max(0.0)
    }

    /// Whether every row already fits inside the viewport (nothing to scroll).
    ///
    /// Purity: pure.
    #[must_use]
    pub fn fits(&self) -> bool {
        self.content_height <= self.viewport_height
    }

    /// Whether the viewport sits at the end of the content.
    ///
    /// True when the content fits ([`Self::fits`]) — nothing left to scroll —
    /// or when the offset is within [`BOTTOM_STICK_TOLERANCE`] of
    /// [`Self::max_offset`].
    ///
    /// Purity: pure.
    #[must_use]
    pub fn is_at_bottom(&self) -> bool {
        self.fits() || self.offset_y >= self.max_offset() - BOTTOM_STICK_TOLERANCE
    }

    /// Whether this frame's geometry should be treated as "the user is
    /// following the tail" given the auto-scroll preference — the full
    /// follow rule, as a method for call-site convenience.
    ///
    /// Purity: pure.
    #[must_use]
    pub fn follows_with(&self, auto_scroll: bool) -> bool {
        should_follow(auto_scroll, Some(*self))
    }

    /// The same frame as the framework's [`ScrollGeometry`], for handing to
    /// `hoarfrost::surface::movable::MovableHost`.
    ///
    /// Note the field order differs from this struct's: the framework's
    /// constructor is `(offset, content, viewport)`, not
    /// `(offset, viewport, content)`. Mapping it here rather than at each
    /// call site keeps that transposition from being re-derived wrong
    /// ([RUST-021]).
    ///
    /// Purity: pure.
    #[must_use]
    pub const fn to_geometry(&self) -> ScrollGeometry {
        ScrollGeometry::new(self.offset_y, self.content_height, self.viewport_height)
    }
}

/// Captures the vertical geometry of an iced scrollable viewport report.
///
/// Called from `Scrollable::on_scroll`; reads only, allocates nothing but
/// the snapshot.
///
/// Purity: pure function of `viewport`.
#[must_use]
pub fn scroll_snapshot(viewport: &scrollable::Viewport) -> ScrollSnapshot {
    ScrollSnapshot {
        offset_y: viewport.absolute_offset().y,
        viewport_height: viewport.bounds().height,
        content_height: viewport.content_bounds().height,
    }
}

/// The auto-scroll preference translated into the framework's vocabulary
/// (`UIF-MOV-004`).
///
/// The app has carried this as a `bool` since before `hoarfrost` named it;
/// going through this one function means the translation exists in exactly
/// one place ([RUST-021]) and the framework's `AutoScrollSetting` is what
/// every follow decision is actually made against.
///
/// Purity: pure.
#[must_use]
pub const fn auto_scroll_setting(auto_scroll: bool) -> AutoScrollSetting {
    if auto_scroll {
        AutoScrollSetting::Enabled
    } else {
        AutoScrollSetting::Disabled
    }
}

/// The follow rule as the framework's own [`FollowState`] (`UIF-MOV-004`).
///
/// Same matrix the framework defines — following requires *both* permission
/// (the setting is on) and position (the viewport is at the tail) — with the
/// position test still supplied by [`ScrollSnapshot::is_at_bottom`] and its
/// [`BOTTOM_STICK_TOLERANCE`]. See that constant for why the app's margin
/// stays tighter than the framework's
/// `hoarfrost::surface::movable::AT_BOTTOM_TOLERANCE`.
///
/// Exposed alongside [`should_follow`] because the two questions are
/// different: `should_follow` answers "scroll now?", `follow_state` answers
/// "what state is this view in", which is what the footer's
/// "N behind" affordance needs.
///
/// Purity: pure.
#[must_use]
pub fn follow_state(auto_scroll: bool, snapshot: Option<ScrollSnapshot>) -> FollowState {
    let at_bottom = snapshot.is_some_and(|viewport| viewport.is_at_bottom());
    FollowState::resolve(auto_scroll_setting(auto_scroll), at_bottom)
}

/// The auto-scroll **intent**: should the reducer scroll the log list to the
/// end this frame?
///
/// `true` only when the preference is on **and** the viewport was already at
/// the end: a user who has scrolled up to read history is never yanked back
/// down, and turning the preference off stops the follow immediately.
///
/// `None` (no viewport report yet) is deliberately **false** — with no
/// geometry there is nothing to follow, and scrolling blind would fight the
/// widget's own initial layout.
///
/// As of INT-6 this is [`follow_state`]'s projection to a bool rather than a
/// locally-written `&&`: the decision matrix is the framework's
/// (`UIF-MOV-004`), and this layer contributes only the position test.
/// Every existing pin — at-bottom follows, scrolled-up does not, setting off
/// does not, no report does not — is exactly one of the framework's four
/// cells, so the unification changes no behaviour.
///
/// Executing the intent is reducer work:
/// `operation::scrollable::scroll_to(LOG_SCROLLABLE_ID.into(),
/// AbsoluteOffset { x: 0.0, y: snapshot.max_offset() })`
/// (`iced_runtime-0.14.0/src/widget/operation.rs:31-39`), or
/// `snap_to_end` for the same result without computing the offset
/// (`:23-28`).
///
/// Purity: pure.
#[must_use]
pub fn should_follow(auto_scroll: bool, snapshot: Option<ScrollSnapshot>) -> bool {
    follow_state(auto_scroll, snapshot).is_following()
}

/// Pre-formatted log row ready for virtualized rendering without per-frame
/// timestamp formatting or `to_lowercase()` calls.
#[derive(Clone, Debug)]
pub struct LogRow {
    /// Original bus entry preserved for callers reading timestamp/category/message.
    pub entry: BackgroundLogEntry,
    /// Pre-formatted `HH:MM:SS.mmm` timestamp string.
    pub timestamp_text: Arc<str>,
    /// Pre-formatted `[Category]` tag.
    pub category_tag: Arc<str>,
    /// Shared message text so rendering visible slices performs no deep clones.
    pub message: Arc<str>,
}

impl LogRow {
    /// Builds a [`LogRow`] from a bus entry and its pre-formatted ingestion metadata.
    #[must_use]
    pub fn from_entry_and_meta(entry: &BackgroundLogEntry, meta: &LogEntryMeta) -> Self {
        Self {
            entry: entry.clone(),
            timestamp_text: Arc::clone(&meta.timestamp_text),
            category_tag: Arc::clone(&meta.category_tag),
            message: Arc::from(entry.message.as_str()),
        }
    }

    /// Builds a [`LogRow`] directly from a raw [`BackgroundLogEntry`].
    #[must_use]
    pub fn from_entry(entry: &BackgroundLogEntry) -> Self {
        let meta = LogEntryMeta::from_entry(entry);
        Self::from_entry_and_meta(entry, &meta)
    }
}

impl Deref for LogRow {
    type Target = BackgroundLogEntry;

    fn deref(&self) -> &Self::Target {
        &self.entry
    }
}

/// Filter predicate operating on pre-lowercased metadata computed at ingestion.
#[must_use]
pub fn is_log_meta_visible(
    entry: &BackgroundLogEntry,
    meta: &LogEntryMeta,
    category: Option<LogCategory>,
    search_lower: &str,
) -> bool {
    if let Some(cat) = category
        && entry.category != cat
    {
        return false;
    }
    search_lower.is_empty() || meta.message_lower.contains(search_lower)
}

/// Cache key gating filtered log snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LogsCacheKey {
    revision: u64,
    category: Option<LogCategory>,
    search_text: String,
}

/// Lock-minimizing cache for [`BackgroundLogsViewModel`].
///
/// Tracks the atomic visibility flag and revision counter from
/// [`BackgroundLogs`] so closed windows skip `Mutex::lock()` completely and
/// unchanged open buffers reuse their cached `Arc<Vec<LogRow>>`.
#[derive(Debug, Default)]
pub struct BackgroundLogsCache {
    visible_handle: Option<Arc<AtomicBool>>,
    revision_handle: Option<Arc<AtomicU64>>,
    len_handle: Option<Arc<AtomicUsize>>,
    cached_key: Option<LogsCacheKey>,
    cached_entries: Arc<Vec<LogRow>>,
    cached_total: usize,
    cached_auto_scroll: bool,
}

impl BackgroundLogsCache {
    /// Syncs cached filter/count metadata from an already-locked [`BackgroundLogs`]
    /// guard so UI reducer commands remain immediately visible even while the
    /// viewer is closed (and closed frames stay completely lock-free).
    pub fn sync_from_guard(&mut self, guard: &BackgroundLogs) {
        self.visible_handle = Some(guard.visible_handle());
        self.revision_handle = Some(guard.revision_handle());
        self.len_handle = Some(guard.len_handle());
        self.cached_total = guard.get_logs().len();
        self.cached_auto_scroll = guard.auto_scroll;
        if let Some(key) = self.cached_key.as_mut() {
            key.category = guard.filter_category;
            key.search_text = guard.search_text.clone();
        } else {
            self.cached_key = Some(LogsCacheKey {
                revision: guard.revision().wrapping_sub(1),
                category: guard.filter_category,
                search_text: guard.search_text.clone(),
            });
        }
    }

    /// Reads the live log-viewer visibility flag without acquiring the mutex
    /// once handles have been captured.
    #[must_use]
    pub fn is_visible(&self, shared_logs: &SharedBackgroundLogs) -> bool {
        if let Some(flag) = &self.visible_handle {
            return flag.load(Ordering::Acquire);
        }
        shared_logs
            .lock()
            .map(|guard| guard.show_background_logs)
            .unwrap_or(false)
    }

    /// Returns the live log-buffer revision atomically when handles have been
    /// captured.
    #[must_use]
    pub fn live_revision(&self) -> Option<u64> {
        self.revision_handle
            .as_ref()
            .map(|flag| flag.load(Ordering::Acquire))
    }

    /// Returns `true` when the log viewer is open and the ring buffer revision
    /// differs from the last cached snapshot.
    #[must_use]
    pub fn needs_refresh(&self) -> bool {
        let Some(visible_flag) = &self.visible_handle else {
            return true;
        };
        if !visible_flag.load(Ordering::Acquire) {
            return false;
        }
        let (Some(rev_flag), Some(key)) = (&self.revision_handle, &self.cached_key) else {
            return true;
        };
        rev_flag.load(Ordering::Acquire) != key.revision
    }

    /// Resolves a [`BackgroundLogsViewModel`] from `shared_logs`, avoiding the
    /// mutex lock whenever the cached visibility atomic says the viewer is closed
    /// and reusing cached filtered rows when `(revision, category, search_text)`
    /// has not changed.
    #[must_use]
    pub fn resolve(
        &mut self,
        shared_logs: &SharedBackgroundLogs,
        scroll: Option<ScrollSnapshot>,
    ) -> BackgroundLogsViewModel {
        // Fast lock-free closed path once handles have been captured.
        if let Some(visible_flag) = &self.visible_handle
            && !visible_flag.load(Ordering::Acquire)
        {
            let live_total = self
                .len_handle
                .as_ref()
                .map_or(self.cached_total, |len| len.load(Ordering::Acquire));
            self.cached_total = live_total;
            return BackgroundLogsViewModel {
                visible: false,
                entries: Arc::new(Vec::new()),
                total_entries: live_total,
                search_text: self
                    .cached_key
                    .as_ref()
                    .map_or_else(String::new, |k| k.search_text.clone()),
                category_filter: self.cached_key.as_ref().and_then(|k| k.category),
                category_options: category_filter_options(),
                auto_scroll: self.cached_auto_scroll,
                access_error: false,
                scroll,
            };
        }

        // Fast lock-free cache-hit path when open and revision is unchanged.
        if let (Some(visible_flag), Some(rev_flag), Some(key)) = (
            &self.visible_handle,
            &self.revision_handle,
            &self.cached_key,
        ) && visible_flag.load(Ordering::Acquire)
            && rev_flag.load(Ordering::Acquire) == key.revision
        {
            return BackgroundLogsViewModel {
                visible: true,
                entries: Arc::clone(&self.cached_entries),
                total_entries: self.cached_total,
                search_text: key.search_text.clone(),
                category_filter: key.category,
                category_options: category_filter_options(),
                auto_scroll: self.cached_auto_scroll,
                access_error: false,
                scroll,
            };
        }

        let guard = match shared_logs.lock() {
            Ok(g) => g,
            Err(_) => return BackgroundLogsViewModel::unavailable(),
        };

        if self.visible_handle.is_none() {
            self.visible_handle = Some(guard.visible_handle());
        }
        if self.revision_handle.is_none() {
            self.revision_handle = Some(guard.revision_handle());
        }
        if self.len_handle.is_none() {
            self.len_handle = Some(guard.len_handle());
        }

        if !guard.show_background_logs {
            self.cached_total = guard.get_logs().len();
            self.cached_auto_scroll = guard.auto_scroll;
            self.cached_key = Some(LogsCacheKey {
                revision: guard.revision().wrapping_sub(1),
                category: guard.filter_category,
                search_text: guard.search_text.clone(),
            });
            return BackgroundLogsViewModel::closed(&guard);
        }

        let revision = guard.revision();
        let category = guard.filter_category;
        let search_text = guard.search_text.clone();
        let auto_scroll = guard.auto_scroll;
        let total_entries = guard.get_logs().len();

        let key = LogsCacheKey {
            revision,
            category,
            search_text: search_text.clone(),
        };

        if self.cached_key.as_ref() != Some(&key) {
            let search_lower = search_text.to_lowercase();
            let filtered: Vec<LogRow> = guard
                .iter_with_meta()
                .filter(|(entry, meta)| is_log_meta_visible(entry, meta, category, &search_lower))
                .map(|(entry, meta)| LogRow::from_entry_and_meta(entry, meta))
                .collect();
            self.cached_entries = Arc::new(filtered);
            self.cached_key = Some(key);
        }

        self.cached_total = total_entries;
        self.cached_auto_scroll = auto_scroll;
        drop(guard);

        BackgroundLogsViewModel {
            visible: true,
            entries: Arc::clone(&self.cached_entries),
            total_entries,
            search_text,
            category_filter: category,
            category_options: category_filter_options(),
            auto_scroll,
            access_error: false,
            scroll,
        }
    }

    /// Forces the next [`Self::resolve`] call to re-read from the mutex (used
    /// if a filter field is mutated without bumping revision).
    pub fn invalidate(&mut self) {
        self.cached_key = None;
    }
}

/// Everything the log viewer needs to render, snapshotted off the ring
/// buffer.
///
/// Mirrors [`super::panels::top::TopBarViewModel`]: the widget tree reads
/// only this struct, which is what makes the viewer unit-testable without a
/// live iced runtime, a bus or a background worker.
///
/// `Clone + Debug` only: [`BackgroundLogEntry`] is a bus type that derives no
/// `PartialEq` and REQ-460..465 keep it that way, so the snapshot cannot
/// derive it either — the sidecar tests assert field by field instead.
#[derive(Clone, Debug)]
pub struct BackgroundLogsViewModel {
    /// Whether the Background Processes window is currently shown
    /// (`BackgroundLogs::show_background_logs`).
    pub visible: bool,
    /// The entries that passed the filter, in ring-buffer order (oldest
    /// first, newest last — the order the tail of the list is read in),
    /// shared via `Arc` so cached rebuilds do zero deep clones.
    pub entries: Arc<Vec<LogRow>>,
    /// Total entries in the buffer before filtering, so the UI can show how
    /// much the filter hid rather than hiding the loss.
    pub total_entries: usize,
    /// The free-text search filter.
    pub search_text: String,
    /// The category filter, `None` = every category.
    pub category_filter: Option<LogCategory>,
    /// The pick-list options, owned by the snapshot so the selected option
    /// can be borrowed out of it for `pick_list` (same shape as
    /// [`super::panels::top::TopBarViewModel::tag_options`]).
    pub category_options: Vec<CategoryFilterOption>,
    /// The stick-to-bottom preference.
    pub auto_scroll: bool,
    /// The buffer could not be read (poisoned lock). The view then renders
    /// [`strings::BACKGROUND_MGR_ACCESS_ERROR`] instead of a table.
    pub access_error: bool,
    /// Last reported scroll geometry driving [`log_table_virtual`].
    pub scroll: Option<ScrollSnapshot>,
}

impl BackgroundLogsViewModel {
    /// Snapshots a ring-buffer borrow using pre-formatted ingestion metadata
    /// (zero per-row `to_lowercase()` or timestamp formatting).
    ///
    /// Read-only: calls [`BackgroundLogs::iter_with_meta`] and reads the public
    /// filter fields.
    ///
    /// Purity: read-only over `logs`.
    #[must_use]
    pub fn from_logs(logs: &BackgroundLogs) -> Self {
        let search_lower = logs.search_text.to_lowercase();
        let entries: Vec<LogRow> = logs
            .iter_with_meta()
            .filter(|(entry, meta)| {
                is_log_meta_visible(entry, meta, logs.filter_category, &search_lower)
            })
            .map(|(entry, meta)| LogRow::from_entry_and_meta(entry, meta))
            .collect();

        Self {
            visible: logs.show_background_logs,
            entries: Arc::new(entries),
            total_entries: logs.get_logs().len(),
            search_text: logs.search_text.clone(),
            category_filter: logs.filter_category,
            category_options: category_filter_options(),
            auto_scroll: logs.auto_scroll,
            access_error: false,
            scroll: None,
        }
    }

    /// The snapshot for a closed log viewer.
    ///
    /// The counters and filter settings ride along so the header and pick-lists
    /// stay coherent, but the whole-buffer clone [`Self::from_logs`] performs is
    /// skipped.
    ///
    /// Purity: read-only over `logs`.
    #[must_use]
    pub fn closed(logs: &BackgroundLogs) -> Self {
        Self {
            visible: false,
            entries: Arc::new(Vec::new()),
            total_entries: logs.get_logs().len(),
            search_text: logs.search_text.clone(),
            category_filter: logs.filter_category,
            category_options: category_filter_options(),
            auto_scroll: logs.auto_scroll,
            access_error: false,
            scroll: None,
        }
    }

    /// Snapshots the buffer off `app`.
    ///
    /// A poisoned lock degrades to [`Self::unavailable`] rather than
    /// panicking, so one wedged worker cannot take the UI down.
    ///
    /// While the viewer is closed the entry clone is skipped — see
    /// [`Self::closed`].
    #[must_use]
    pub fn from_app(app: &FastMdApp) -> Self {
        match app.orchestrator.background_manager.lock() {
            Ok(manager) if manager.show_background_logs => Self::from_logs(&manager),
            Ok(manager) => Self::closed(&manager),
            Err(_) => Self::unavailable(),
        }
    }

    /// The fail-closed snapshot used when the buffer cannot be read.
    ///
    /// `visible` is `false` on purpose: an unreadable buffer must not force a
    /// window open that the user had closed. `access_error` still rides along
    /// so a viewer that *is* mounted says why it is empty.
    #[must_use]
    pub fn unavailable() -> Self {
        Self {
            visible: false,
            entries: Arc::new(Vec::new()),
            total_entries: 0,
            search_text: String::new(),
            category_filter: None,
            category_options: category_filter_options(),
            auto_scroll: false,
            access_error: true,
            scroll: None,
        }
    }

    /// Whether the filtered list is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// How many entries the current filter hid from view.
    #[must_use]
    pub fn filtered_out(&self) -> usize {
        self.total_entries.saturating_sub(self.entries.len())
    }

    /// The [`CategoryFilterOption`] matching [`Self::category_filter`], if
    /// that category is still offered in the pick list.
    ///
    /// Borrows out of [`Self::category_options`] rather than rebuilding the
    /// list, so the reference is valid for the snapshot's lifetime — which is
    /// what `pick_list` needs (`V: Borrow<T> + 'a`,
    /// `iced_widget-0.14.2/src/pick_list.rs:179-195`).
    #[must_use]
    pub fn category_filter_option(&self) -> Option<&CategoryFilterOption> {
        self.category_options
            .iter()
            .find(|option| option.category == self.category_filter)
    }

    /// The auto-scroll intent for this snapshot's preference and the last
    /// reported viewport geometry.
    #[must_use]
    pub fn follow_intent(&self, snapshot: Option<ScrollSnapshot>) -> bool {
        should_follow(self.auto_scroll, snapshot)
    }

    /// Renders the viewer ([`background_logs_view`]) from this snapshot.
    #[must_use]
    pub fn view(&self) -> Element<'_, Message> {
        background_logs_view(self)
    }
}

/// Renders the background-process log viewer from a snapshot (UI-047).
///
/// Layout:
///
/// ```text
/// Search: [__________] Category: [All ▾]  [x] Auto-scroll   [Clear]
/// ────────────────────────────────────────────────────────────────
/// 12:04:31.220  [Indexer]  Indexing workspace...
/// 12:04:31.480  [Watcher]  File modified: note.md
/// ```
///
/// A plain reassembly of [`logs_controls`] and [`logs_viewport`], kept for
/// the callers that want the bare body. The framed, movable form is
/// [`background_logs_movable_card`].
#[must_use]
pub fn background_logs_view(view_model: &BackgroundLogsViewModel) -> Element<'_, Message> {
    Column::with_children(vec![
        logs_controls(view_model).into(),
        rule::horizontal(SEPARATOR_WIDTH).into(),
        logs_viewport(view_model),
    ])
    .spacing(PANEL_PADDING)
    .padding(PANEL_PADDING)
    .into()
}

/// The log viewer's filter / control bar contents (§4.7.1 band 2).
///
/// Split out of [`background_logs_view`] so the very same row can fill the
/// shared movable shell's control band instead of being restated there
/// ([RUST-021], [RUST-023]).
///
/// Emitted messages:
/// * search box → [`LogsMessage::SearchChanged`]
/// * category pick → [`LogsMessage::CategoryFilterChanged`]
/// * auto-scroll checkbox → [`LogsMessage::AutoScrollToggled`]
/// * Clear → [`LogsMessage::Cleared`]
///
/// Every control is **always allocated** — the row's shape never changes
/// across the empty/non-empty transition (AGENTS §6).
///
/// Purity: pure view over `view_model`.
#[must_use]
pub fn logs_controls(view_model: &BackgroundLogsViewModel) -> Row<'_, Message> {
    let palette = Palette::fastmd_dark();

    let search_label = text(strings::SEARCH_LABEL)
        .size(ROW_TEXT_SIZE)
        .color(palette.text);

    let search_field = TextInput::new(
        InputKind::TextEntry,
        String::new(),
        &view_model.search_text,
        |text| Message::Logs(LogsMessage::SearchChanged { text }),
        LOG_SEARCH_INPUT_FOCUS_ID,
    )
    .compact()
    .width(Length::Fill)
    .palette(Palette::pro());

    let category_pick: Element<'_, Message> = pick_list(
        view_model.category_options.clone(),
        view_model.category_filter_option(),
        |option| option.command(),
    )
    .placeholder(strings::LOG_CATEGORY_ALL)
    .width(Length::Shrink)
    .into();

    let auto_scroll_toggle = checkbox(view_model.auto_scroll)
        .label(strings::AUTO_SCROLL_CHECKBOX)
        .on_toggle(|checked| Message::Logs(LogsMessage::AutoScrollToggled(checked)));

    let clear_button = Button::new(
        ButtonVariant::Secondary,
        text(strings::CLEAR_BUTTON)
            .size(ROW_TEXT_SIZE)
            .color(palette.text_strong),
        Message::Logs(LogsMessage::Cleared),
        CLEAR_BUTTON_ID,
    )
    .palette(Palette::pro())
    .with_tooltip(strings::CLEAR_BUTTON);

    Row::with_children(vec![
        search_label.into(),
        search_field.into(),
        text(strings::CATEGORY_LABEL)
            .size(ROW_TEXT_SIZE)
            .color(palette.text)
            .into(),
        category_pick,
        auto_scroll_toggle.into(),
        clear_button.into(),
    ])
    .spacing(FILTER_SPACING)
    .align_y(Alignment::Center)
}

/// The log list's viewport contents (§4.7.1 band 3).
///
/// The access-error branch is a **view-model** branch, not a widget-state
/// one (AGENTS §6): an unreadable buffer says why it is empty rather than
/// collapsing into a blank table.
///
/// Purity: pure view over `view_model`.
#[must_use]
pub fn logs_viewport(view_model: &BackgroundLogsViewModel) -> Element<'_, Message> {
    if view_model.access_error {
        container(
            text(strings::BACKGROUND_MGR_ACCESS_ERROR)
                .size(ROW_TEXT_SIZE)
                .color(Palette::fastmd_dark().error),
        )
        .padding(PANEL_PADDING)
        .into()
    } else {
        log_table_virtual(&view_model.entries, view_model.scroll)
    }
}

/// The Background Operations Log's dismiss intent.
///
/// Not a new message variant: this is the same [`UserCommand`] the menu
/// entry uses, and the one the title-bar `Close ×` is translated into by
/// the reducer, so there is exactly one path out of the window
/// ([FMD-068]).
///
/// Purity: pure.
#[must_use]
pub fn logs_close_command() -> Message {
    Message::Command(UserCommand::ToggleBackgroundLogs(false))
}

/// The footer `Close` label mounted in a fixed
/// `hoarfrost::surface::input_dialog::BUTTON_MIN_WIDTH`
/// box.
///
/// `Button::is_icon_only` is a **geometric** test — any content no wider
/// and no taller than `size::CONTROL_SM` (28 pt) is classed icon-only, and
/// an icon-only button carrying no tooltip trips a `debug_assert!` in
/// `Button::outer_size`. Pinning the label box to the dialog minimum
/// (64 pt) means the content can never fall to that floor, whatever the
/// font measurement says; the control stays a labelled button by
/// construction rather than by luck.
fn close_button_label_box() -> Column<'static, Message> {
    Column::new()
        .width(Length::Fixed(
            hoarfrost::surface::input_dialog::BUTTON_MIN_WIDTH,
        ))
        .align_x(Alignment::Center)
        .push(
            text(strings::CLOSE_BUTTON)
                .size(ROW_TEXT_SIZE)
                .color(Palette::fastmd_dark().text_strong),
        )
}

/// The footer `Close` control as a bare [`Button`], **before** it is
/// mounted.
///
/// Split out so a test can read the control's own reported state —
/// `variant`, `focus_id`, `is_icon_only`, `tooltip_violation` — instead of
/// digging it back out of an [`Element`], which exposes no such accessors.
fn logs_close_button_widget() -> Button<'static, Message> {
    Button::new(
        ButtonVariant::Secondary,
        close_button_label_box(),
        logs_close_command(),
        LOGS_CLOSE_BUTTON_ID,
    )
    .palette(Palette::pro())
}

/// The movable log card's footer status line (§4.7.1 footer).
///
/// Reads `<n> entries …… [Close]`: the shell appends its own `Fill` spacer
/// and the ◢ grip after this element, so the finished band is
/// `count … Close … ◢`.
///
/// Purity: pure view over `view_model`.
#[must_use]
pub fn footer_status(view_model: &BackgroundLogsViewModel) -> Element<'_, Message> {
    let palette = Palette::fastmd_dark();

    let count = text(strings::movable_row_count(view_model.entries.len()))
        .size(ROW_TEXT_SIZE)
        .color(palette.text_muted);

    Row::with_children(vec![
        count.into(),
        Space::new().width(Length::Fill).into(),
        logs_close_button_widget().into(),
    ])
    .spacing(FILTER_SPACING)
    .align_y(Alignment::Center)
    .into()
}

/// The Background Operations Log rendered in the §4.7.1 movable Band-1
/// silhouette (`UIF-MOV-001` … `UIF-MOV-004`).
///
/// Same content as [`background_logs_view`] — the filter row from
/// [`logs_controls`], the list from [`logs_viewport`] — but framed by the
/// shared shell, which supplies the **opaque** card background, the
/// draggable title bar with its `Dock` / `Close ×` actions, the sunken
/// viewport and the footer's ◢ resize grip, all sized from the host's own
/// geometry rather than this module's constants.
///
/// Purity: pure view over `host` and `view_model`.
#[must_use]
pub fn background_logs_movable_card<'a>(
    host: &hoarfrost::surface::movable::MovableHost,
    view_model: &'a BackgroundLogsViewModel,
) -> Element<'a, Message> {
    crate::ui_iced::movable_shell::movable_shell(
        host,
        crate::ui_iced::message::MovableCard::Logs,
        logs_controls(view_model),
        logs_viewport(view_model),
        footer_status(view_model),
    )
}

/// Computes the realized row range plus top and bottom spacer heights for
/// virtualized log rendering via [`VirtualMetrics`].
///
/// Falls back to `DEFAULT_LOG_VIEWPORT_HEIGHT` when `scroll` is `None` or
/// `viewport_height <= 0.0` so first-frame and Tier-2 tests always render an
/// initial window of rows.
///
/// Purity: pure function of `total_rows` and `scroll`.
#[must_use]
pub fn log_virtual_window(
    total_rows: usize,
    scroll: Option<ScrollSnapshot>,
) -> (Range<usize>, f32, f32) {
    if total_rows == 0 {
        return (0..0, 0.0, 0.0);
    }
    let offset_y = scroll.map_or(0.0, |s| s.offset_y.max(0.0));
    let viewport_height = scroll
        .filter(|s| s.viewport_height.is_finite() && s.viewport_height > 0.0)
        .map_or(DEFAULT_LOG_VIEWPORT_HEIGHT, |s| s.viewport_height);
    let metrics = VirtualMetrics::with_row_height(
        total_rows,
        LOG_ROW_HEIGHT,
        viewport_height,
        LOG_OVERSCAN_ROWS,
    );
    let range = metrics.realized_range(offset_y);
    let top_spacer = (range.start as f32 * LOG_ROW_HEIGHT).max(0.0);
    let bottom_spacer = (total_rows.saturating_sub(range.end) as f32 * LOG_ROW_HEIGHT).max(0.0);
    (range, top_spacer, bottom_spacer)
}

/// Renders a single virtualized log row from pre-formatted `Arc<str>` fields.
fn render_log_row(row: &LogRow) -> Element<'static, Message> {
    Row::with_children(vec![
        text(row.timestamp_text.to_string())
            .size(ROW_TEXT_SIZE)
            .color(timestamp_color())
            .width(Length::Fixed(TIMESTAMP_COL_WIDTH))
            .into(),
        text(row.category_tag.to_string())
            .size(ROW_TEXT_SIZE)
            .color(category_color(row.category))
            .width(Length::Fixed(CATEGORY_COL_WIDTH))
            .into(),
        text(row.message.to_string())
            .size(ROW_TEXT_SIZE)
            .color(message_color())
            .width(Length::Fill)
            .into(),
    ])
    .spacing(LOG_COL_SPACING)
    .padding([CELL_PADDING_Y, CELL_PADDING_X])
    .height(Length::Fixed(LOG_ROW_HEIGHT))
    .align_y(Alignment::Center)
    .into()
}

/// Wraps a virtualized row column in the stable [`LOG_SCROLLABLE_ID`] scrollable.
fn wrap_log_scrollable(column: Column<'static, Message>) -> Element<'static, Message> {
    scrollable(column)
        .id(LOG_SCROLLABLE_ID)
        .height(Length::Fill)
        .on_scroll(|viewport| {
            let snapshot = scroll_snapshot(&viewport);
            Message::Logs(LogsMessage::ScrollReported {
                offset_y: snapshot.offset_y,
                viewport_height: snapshot.viewport_height,
                content_height: snapshot.content_height,
            })
        })
        .into()
}

/// Renders the virtualized log list inside its scrollable ([`LOG_SCROLLABLE_ID`]),
/// materializing only the visible rows plus overscan with top/bottom `Space`
/// spacers instead of cloning all `MAX_LOG_ENTRIES` rows per frame.
///
/// Purity: pure over `rows` and `scroll`.
#[must_use]
pub fn log_table_virtual(
    rows: &[LogRow],
    scroll: Option<ScrollSnapshot>,
) -> Element<'static, Message> {
    let (range, top_spacer, bottom_spacer) = log_virtual_window(rows.len(), scroll);

    let mut column = Column::new().width(Length::Fill);
    if top_spacer > 0.0 {
        column = column.push(Space::new().height(Length::Fixed(top_spacer)));
    }
    for row in &rows[range] {
        column = column.push(render_log_row(row));
    }
    if bottom_spacer > 0.0 {
        column = column.push(Space::new().height(Length::Fixed(bottom_spacer)));
    }

    wrap_log_scrollable(column)
}

/// The log table inside its scrollable ([`LOG_SCROLLABLE_ID`]).
///
/// Compatibility wrapper over [`log_table_virtual`] for callers holding raw
/// [`BackgroundLogEntry`] slices.
///
/// Purity: pure over `entries`; the only effect is the `ScrollReported`
/// message the scrollable emits when the user scrolls.
#[must_use]
pub fn log_table(entries: &[BackgroundLogEntry]) -> Element<'static, Message> {
    let (range, top_spacer, bottom_spacer) = log_virtual_window(entries.len(), None);
    let mut column = Column::new().width(Length::Fill);
    if top_spacer > 0.0 {
        column = column.push(Space::new().height(Length::Fixed(top_spacer)));
    }
    for entry in &entries[range] {
        column = column.push(render_log_row(&LogRow::from_entry(entry)));
    }
    if bottom_spacer > 0.0 {
        column = column.push(Space::new().height(Length::Fixed(bottom_spacer)));
    }

    wrap_log_scrollable(column)
}
