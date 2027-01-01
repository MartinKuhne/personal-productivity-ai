//! The iced agent transcript view — the streaming conversation surface
//! (UI-048).
//!
//! Renders an [`AgentPanelViewModel`] snapshot into a scrollable column:
//! the gated "Thinking Process" disclosure, the ordered turn list (user
//! turns as themed text, assistant turns through iced's **built-in**
//! Markdown widget), and the "Agent is thinking…" placeholder while the
//! first assistant chunk is still in flight.
//!
//! # Built-in Markdown widget (verified iced 0.14.2 API)
//!
//! The transcript renders through `iced::widget::markdown` rather than the
//! custom renderer the document viewer uses, which exists for FTWA tables
//! plus theme-token control. Verified against the local registry source
//! `iced_widget-0.14.2/src/markdown.rs`:
//!
//! | API | Citation |
//! | --- | --- |
//! | `markdown::parse(&str) -> impl Iterator<Item = Item> + '_` | `markdown.rs:426-429` |
//! | `markdown::view(items, settings) -> Element<'a, Uri, Theme, Renderer>` | `markdown.rs:1197-1206` |
//! | `markdown::view_with(items, settings, viewer)` (custom image viewer hook) | `markdown.rs:1213-1231` |
//! | `Item::{ Heading, Paragraph, CodeBlock{language,code,lines}, List, Image{url,title,alt}, Quote, Rule, Table }` | `markdown.rs:192-235` |
//! | `Content::{ parse, push_str, items }` (incremental streaming buffer) | `markdown.rs:95-182` |
//! | `Settings::with_text_size(size, style)` | `markdown.rs:1067-1085` |
//! | `Style { font, inline_code_highlight, inline_code_padding, inline_code_color, inline_code_font, code_block_font, link_color }` | `markdown.rs:1102-1117` |
//! | `Viewer::image(settings, url, title, alt)` (customisable image rendering) | `markdown.rs:1576-1593` |
//! | `Catalog` impl for `iced::Theme` (code-block container) | `markdown.rs:1706-1722` |
//!
//! `markdown::view` emits its link clicks as the `Uri` (= `String`) message
//! type, so the view `.map`s them onto
//! [`RenderMessage::LinkActivated`] with `source_file: None` — the variant
//! the message channel already reserves for "text not backed by a file
//! (e.g. an agent transcript)"
//! (`src/app/ui_iced/message.rs:538-544`). The reducer resolves the link.
//!
//! # Feature gate
//!
//! The widget needs iced's `markdown` cargo feature
//! (`iced-0.14.0/Cargo.toml:93` `markdown = ["iced_widget/markdown"]`,
//! `iced_widget-0.14.2/Cargo.toml:51` `markdown = ["dep:pulldown-cmark"]`).
//! It is enabled in the workspace `Cargo.toml`.
//!
//! # Auto-scroll
//!
//! Follow-the-stream reuses [`crate::ui_iced::logs::should_follow`] exactly
//! as [`crate::ui_iced::agent_debug`] does — one rule, three windows. The
//! view only reports its viewport geometry through
//! [`AgentMessage::ScrollReported`]; the reducer decides and dispatches the
//! scroll operation against [`AGENT_TRANSCRIPT_SCROLLABLE_ID`].
//!
//! Unit tests live in the sibling `transcript_tests.rs` sidecar.

use std::cell::Cell;

use hoarfrost::token::typography::{self, TypeRung};
use hoarfrost::token::{shape, space};
use hoarfrost::widget::button::ButtonVariant;
use hoarfrost::widget::button_widget::Button;
use iced::widget::{Column, Row, container, scrollable, text};
use iced::{Alignment, Element, Length};

use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::logs;
use crate::ui_iced::message::{AgentMessage, Message, RenderMessage, SelectionMessage};
use crate::ui_iced::selectable_text::{
    BlockSeparator, SelectionStore, SelectionSurfaceId, TextBlockId, selectable_rich,
    selectable_scope, selectable_text,
};

use super::panel_state::{AgentPanelViewModel, TranscriptTurn};

/// Stable iced widget id of the transcript `scrollable`.
///
/// The reducer needs a stable id to aim
/// `operation::scrollable::scroll_to` at
/// (`iced_runtime-0.14.0/src/widget/operation.rs:31-39`); a widget without
/// an explicit id cannot be scrolled programmatically. Named once so the
/// view and the reducer cannot drift ([RUST-021]).
pub const AGENT_TRANSCRIPT_SCROLLABLE_ID: &str = "agent_transcript_scroll";

/// The rung the transcript body renders on — `type.body` (`UIF-TOK-004`).
///
/// §2.4 puts document prose and text-input values on this rung; the
/// transcript is prose the user reads, so it takes the same one. Held as a
/// rung because the body needs the size *and* the 20 px line box.
pub const TRANSCRIPT_RUNG: TypeRung = typography::BODY;

/// Base logical point size of the transcript body text — `type.body`
/// (`UIF-TOK-004`). Value unchanged at `14`.
pub const TRANSCRIPT_TEXT_SIZE: f32 = TRANSCRIPT_RUNG.size;

/// Spacing between transcript blocks — `space.sm` (`UIF-TOK-001`), the
/// standard sibling-gap rung. Value unchanged at `8`.
pub const TRANSCRIPT_SPACING: f32 = space::SM;

/// Spacing inside the thinking disclosure — `space.xs` (`UIF-TOK-001`).
/// Value unchanged at `4`.
pub const THINKING_SPACING: f32 = space::XS;

/// Padding around the whole transcript body — `space.sm` (`UIF-TOK-001`).
/// Value unchanged at `8`.
pub const TRANSCRIPT_PADDING: f32 = space::SM;

/// Padding inside a user-turn bubble — `space.xs` (`UIF-TOK-001`).
///
/// **Replaces a bare `.padding(4)` literal** ([RUST-021]).
pub const TURN_PADDING: f32 = space::XS;

/// Perimeter stroke of a user-turn bubble — `border.hairline`
/// (`UIF-TOK-003`). **Replaces a bare `1.0` literal.**
pub const TURN_BORDER_WIDTH: f32 = shape::BORDER_HAIRLINE;

/// Corner radius of a user-turn bubble — `shape.radius.widget`
/// (`UIF-TOK-003`). **Replaces a bare `4.0` literal.**
pub const TURN_BORDER_RADIUS: f32 = shape::RADIUS_WIDGET;

/// The [`Message`] the transcript scrollable emits for a viewport report,
/// built from a reused [`logs::ScrollSnapshot`].
///
/// Purity: pure function of `snapshot`.
#[must_use]
pub fn scroll_reported_message(snapshot: &logs::ScrollSnapshot) -> Message {
    Message::Agent(AgentMessage::ScrollReported {
        offset_y: snapshot.offset_y,
        viewport_height: snapshot.viewport_height,
        content_height: snapshot.content_height,
    })
}

/// The [`Message`] a clicked Markdown link in the transcript produces.
///
/// `source_file` is `None` because the transcript is not backed by a file —
/// the same reading the [`RenderMessage::LinkActivated`] docs give for an
/// agent transcript (`src/app/ui_iced/message.rs:541-543`).
///
/// Purity: pure function of `url`.
#[must_use]
pub fn link_activated_message(url: String) -> Message {
    Message::Render(RenderMessage::LinkActivated {
        url,
        source_file: None,
    })
}

/// The link colour a transcript hyperlink paints — `color.accent.text`
/// (`UIF-TOK-005`).
///
/// **A real contrast fix, not a rename.** This used to be
/// [`Palette::accent`], which *is* `color.accent.fill` — one of the four
/// tokens `UIF-TOK-005` rule 4 reserves for **backgrounds**. Painted as a
/// foreground it measures:
///
/// | over | ratio |
/// | --- | --- |
/// | `surface.base` | `4.14:1` |
/// | `surface.raised` | `3.90:1` |
/// | `surface.code` | `3.83:1` |
///
/// — every one of them **below** the `4.50:1` active-text floor §2.5 rule 1
/// sets, on every surface the transcript can sit on. `color.accent.text` is
/// the token the semantic system actually provides for accent-coloured
/// *foreground*, and it measures `10.66:1` / `10.02:1` / `9.85:1` over the
/// same three surfaces.
///
/// The fix is the role change, **not** a retune of the fill: `accent.fill`
/// stays exactly where it is for the fills that use it, and nothing that
/// paints *on* it moves.
///
/// Ratios recomputed from raw sRGB through
/// `hoarfrost::token::contrast::contrast_ratio`,
/// not transcribed.
///
/// Purity: pure.
#[must_use]
pub fn transcript_link_color() -> iced::Color {
    Palette::fastmd_dark().accent_text
}

/// The Markdown text [`iced::widget::markdown::Style`] mapped from the FastMD dark palette tokens
/// — no numeric colour literal is introduced.
///
/// The inline-code chip reuses
/// [`CODE_HIGHLIGHT_PADDING`](crate::ui_iced::render::inline::CODE_HIGHLIGHT_PADDING)
/// rather than restating a padding of its own, so an `` `inline code` `` chip
/// is the same shape in the transcript and in the document viewer — one
/// definition, one look ([RUST-021]).
///
/// Purity: pure.
#[must_use]
pub fn markdown_style() -> iced::widget::markdown::Style {
    let palette = Palette::fastmd_dark();
    iced::widget::markdown::Style {
        font: iced::Font::DEFAULT,
        inline_code_highlight: iced::widget::markdown::Highlight {
            background: iced::Background::Color(palette.code_surface),
            border: iced::Border::default().rounded(shape::RADIUS_WIDGET),
        },
        inline_code_padding: crate::ui_iced::render::inline::CODE_HIGHLIGHT_PADDING,
        inline_code_color: palette.text_strong,
        inline_code_font: iced::Font::MONOSPACE,
        code_block_font: iced::Font::MONOSPACE,
        link_color: transcript_link_color(),
    }
}

/// The [`iced::widget::markdown::Settings`] handed to `markdown::view`.
///
/// # Why the fields are set by hand
///
/// `Settings::with_text_size` derives its whole ladder arithmetically off
/// the base — `h1 = base × 2`, then 25% smaller per level, and
/// `code = base × 0.75` (`iced_widget-0.14.2/src/markdown.rs:1073-1083`).
/// At the transcript's `type.body` base of 14 that produces:
///
/// | field | derived | verdict |
/// | --- | --- | --- |
/// | `h1_size` | 28.00 | off-scale (scale tops out at 24) |
/// | `h2_size` | 24.50 | off-scale |
/// | `h3_size` | 21.00 | off-scale |
/// | `h4_size` | 17.50 | off-scale |
/// | `h5_size` | 14.00 | legal |
/// | `h6_size` | 14.00 | legal |
/// | `code_size` | **10.50** | **below `type.min` (12)** |
/// | `spacing` | 12.25 | off the base-4 grid |
///
/// i.e. one size under the legibility floor and five off the scale, none of
/// them chosen by anyone — they are a side effect of a multiplication table
/// that knows nothing about `UIF-TOK-004`. So every field is bound to a rung
/// here instead, reusing the **same** ladder the document viewer's
/// [heading module](crate::ui_iced::render::heading) produces. The
/// transcript and the document now render
/// one Markdown at one set of sizes, and the floor test has something to
/// hold.
///
/// Purity: pure.
#[must_use]
pub fn markdown_settings() -> iced::widget::markdown::Settings {
    use crate::ui_iced::render::heading;

    iced::widget::markdown::Settings {
        text_size: iced::Pixels(TRANSCRIPT_TEXT_SIZE),
        h1_size: iced::Pixels(heading::H1_SIZE),
        h2_size: iced::Pixels(heading::H2_SIZE),
        h3_size: iced::Pixels(heading::H3_SIZE),
        h4_size: iced::Pixels(heading::H4_SIZE),
        h5_size: iced::Pixels(heading::H5_SIZE),
        // §2.4's ladder has no rung below CAPTION, and the document renderer
        // floors H5 and H6 together — same rule here.
        h6_size: iced::Pixels(heading::H5_SIZE),
        code_size: iced::Pixels(crate::ui_iced::render::code::CODE_TEXT_SIZE),
        spacing: iced::Pixels(TRANSCRIPT_SPACING),
        style: markdown_style(),
    }
}

/// Custom [`iced::widget::markdown::Viewer`] emitting selectable rich text
/// blocks backed by a shared [`SelectionStore`] and monotonic [`TextBlockId`]
/// counter.
///
/// Recursive structures (`unordered_list`, `ordered_list`, `quote`, `table`)
/// delegate back through `iced::widget::markdown` using `self`, so nested
/// lists, blockquotes, and table cells are all selectable and copyable while
/// preserving [`markdown_settings`] sizes and [`markdown_style`] chips/links.
pub struct SelectableMarkdownViewer {
    surface: SelectionSurfaceId,
    store: SelectionStore,
    next_block_id: Cell<usize>,
    table_state: Cell<Option<(usize, usize)>>,
}

impl SelectableMarkdownViewer {
    /// Creates a viewer targeting `surface`, backed by `store` and starting
    /// monotonic [`TextBlockId`] allocation at `initial_block_id`.
    #[must_use]
    pub fn new(
        surface: SelectionSurfaceId,
        store: SelectionStore,
        initial_block_id: usize,
    ) -> Self {
        Self {
            surface,
            store,
            next_block_id: Cell::new(initial_block_id),
            table_state: Cell::new(None),
        }
    }

    /// Returns the next unallocated block id after rendering items through
    /// this viewer.
    #[must_use]
    pub fn next_block_id(&self) -> usize {
        self.next_block_id.get()
    }

    fn next_id(&self) -> TextBlockId {
        alloc_block_id(&self.next_block_id)
    }

    fn take_block_separator(&self) -> BlockSeparator {
        match self.table_state.get() {
            None => BlockSeparator::Paragraph,
            Some((num_cols, idx)) => {
                self.table_state.set(Some((num_cols, idx + 1)));
                if num_cols <= 1 || (idx + 1) % num_cols == 0 {
                    BlockSeparator::Line
                } else {
                    BlockSeparator::Tab
                }
            }
        }
    }
}

fn alloc_block_id(next_block_id: &Cell<usize>) -> TextBlockId {
    let id = next_block_id.get();
    next_block_id.set(id + 1);
    TextBlockId(id)
}

fn heading_metrics(
    settings: iced::widget::markdown::Settings,
    level: &iced::widget::markdown::HeadingLevel,
) -> (iced::Pixels, iced::widget::text::LineHeight) {
    use iced::widget::markdown::HeadingLevel;
    match level {
        HeadingLevel::H1 => (settings.h1_size, typography::TITLE_LG.iced_line_height()),
        HeadingLevel::H2 => (settings.h2_size, typography::TITLE_MD.iced_line_height()),
        HeadingLevel::H3 => (settings.h3_size, typography::TITLE_SM.iced_line_height()),
        HeadingLevel::H4 => (settings.h4_size, typography::BODY.iced_line_height()),
        HeadingLevel::H5 => (settings.h5_size, typography::CAPTION.iced_line_height()),
        HeadingLevel::H6 => (settings.h6_size, typography::CAPTION.iced_line_height()),
    }
}

impl<'a> iced::widget::markdown::Viewer<'a, Message, iced::Theme, iced::Renderer>
    for SelectableMarkdownViewer
{
    fn on_link_click(url: iced::widget::markdown::Uri) -> Message {
        link_activated_message(url)
    }

    fn image(
        &self,
        settings: iced::widget::markdown::Settings,
        _url: &'a iced::widget::markdown::Uri,
        _title: &'a str,
        alt: &iced::widget::markdown::Text,
    ) -> Element<'a, Message, iced::Theme, iced::Renderer> {
        let block_id = self.next_id();
        let separator = self.take_block_separator();
        container(
            selectable_rich(alt.spans(settings.style))
                .size(settings.text_size)
                .line_height(TRANSCRIPT_RUNG.iced_line_height())
                .on_link_click(Self::on_link_click)
                .block_id(block_id)
                .separator(separator)
                .surface(self.surface)
                .store(self.store.clone()),
        )
        .padding(settings.spacing.0)
        .class(<iced::Theme as iced::widget::markdown::Catalog>::code_block())
        .into()
    }

    fn heading(
        &self,
        settings: iced::widget::markdown::Settings,
        level: &'a iced::widget::markdown::HeadingLevel,
        text: &'a iced::widget::markdown::Text,
        index: usize,
    ) -> Element<'a, Message, iced::Theme, iced::Renderer> {
        let (size, line_height) = heading_metrics(settings, level);
        let block_id = self.next_id();
        let separator = self.take_block_separator();
        container(
            selectable_rich(text.spans(settings.style))
                .on_link_click(Self::on_link_click)
                .size(size)
                .line_height(line_height)
                .block_id(block_id)
                .separator(separator)
                .surface(self.surface)
                .store(self.store.clone()),
        )
        .padding(iced::padding::top(if index > 0 {
            settings.text_size / 2.0
        } else {
            iced::Pixels::ZERO
        }))
        .into()
    }

    fn paragraph(
        &self,
        settings: iced::widget::markdown::Settings,
        text: &iced::widget::markdown::Text,
    ) -> Element<'a, Message, iced::Theme, iced::Renderer> {
        let block_id = self.next_id();
        let separator = self.take_block_separator();
        selectable_rich(text.spans(settings.style))
            .size(settings.text_size)
            .line_height(TRANSCRIPT_RUNG.iced_line_height())
            .on_link_click(Self::on_link_click)
            .block_id(block_id)
            .separator(separator)
            .surface(self.surface)
            .store(self.store.clone())
            .into()
    }

    fn code_block(
        &self,
        settings: iced::widget::markdown::Settings,
        _language: Option<&'a str>,
        _code: &'a str,
        lines: &'a [iced::widget::markdown::Text],
    ) -> Element<'a, Message, iced::Theme, iced::Renderer> {
        let code_line_height = crate::ui_iced::render::code::CODE_RUNG.iced_line_height();
        let last_idx = lines.len().saturating_sub(1);
        let trailing_sep = if lines.is_empty() {
            BlockSeparator::Paragraph
        } else {
            self.take_block_separator()
        };
        let line_elements: Vec<Element<'a, Message, iced::Theme, iced::Renderer>> = lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let block_id = self.next_id();
                let separator = if i < last_idx {
                    BlockSeparator::Line
                } else {
                    trailing_sep
                };
                selectable_rich(line.spans(settings.style))
                    .on_link_click(Self::on_link_click)
                    .font(settings.style.code_block_font)
                    .size(settings.code_size)
                    .line_height(code_line_height)
                    .block_id(block_id)
                    .separator(separator)
                    .surface(self.surface)
                    .store(self.store.clone())
                    .into()
            })
            .collect();

        container(
            scrollable(container(Column::with_children(line_elements)).padding(settings.code_size))
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::default()
                        .width(settings.code_size / 2)
                        .scroller_width(settings.code_size / 2),
                )),
        )
        .width(Length::Fill)
        .padding(settings.code_size / 4)
        .class(<iced::Theme as iced::widget::markdown::Catalog>::code_block())
        .into()
    }

    fn unordered_list(
        &self,
        settings: iced::widget::markdown::Settings,
        bullets: &'a [iced::widget::markdown::Bullet],
    ) -> Element<'a, Message, iced::Theme, iced::Renderer> {
        iced::widget::markdown::unordered_list(self, settings, bullets)
    }

    fn ordered_list(
        &self,
        settings: iced::widget::markdown::Settings,
        start: u64,
        bullets: &'a [iced::widget::markdown::Bullet],
    ) -> Element<'a, Message, iced::Theme, iced::Renderer> {
        iced::widget::markdown::ordered_list(self, settings, start, bullets)
    }

    fn quote(
        &self,
        settings: iced::widget::markdown::Settings,
        contents: &'a [iced::widget::markdown::Item],
    ) -> Element<'a, Message, iced::Theme, iced::Renderer> {
        iced::widget::markdown::quote(self, settings, contents)
    }

    fn table(
        &self,
        settings: iced::widget::markdown::Settings,
        columns: &'a [iced::widget::markdown::Column],
        rows: &'a [iced::widget::markdown::Row],
    ) -> Element<'a, Message, iced::Theme, iced::Renderer> {
        let prev = self.table_state.get();
        self.table_state.set(Some((columns.len(), 0)));
        let element = iced::widget::markdown::table(self, settings, columns, rows);
        self.table_state.set(prev);
        element
    }
}

/// Renders pre-parsed Markdown items through [`SelectableMarkdownViewer`]
/// using the supplied [`SelectionStore`] and monotonic `next_block_id`
/// counter.
///
/// Link clicks emit [`link_activated_message`].
#[must_use]
pub fn render_markdown_items_with_selection<'a>(
    items: &'a [iced::widget::markdown::Item],
    selection: &SelectionStore,
    next_block_id: &Cell<usize>,
) -> Element<'a, Message> {
    let viewer = SelectableMarkdownViewer::new(
        SelectionSurfaceId::AgentTranscript,
        selection.clone(),
        next_block_id.get(),
    );
    let element = iced::widget::markdown::view_with(items, markdown_settings(), &viewer);
    next_block_id.set(viewer.next_block_id());
    element
}

/// Renders pre-parsed Markdown items through the built-in Markdown widget
/// backed by a fresh [`SelectionStore`].
///
/// The items are owned by the caller (the [`TranscriptTurn`]) because
/// `markdown::view_with` borrows them for the returned `Element`'s lifetime
/// (`iced_widget-0.14.2/src/markdown.rs:1213-1231`). Link clicks map to
/// [`link_activated_message`].
///
/// Purity: pure over `items` (the only effect is the message the widget
/// emits on a link click).
#[must_use]
pub fn render_markdown_items(items: &[iced::widget::markdown::Item]) -> Element<'_, Message> {
    render_markdown_items_with_selection(items, &SelectionStore::new(), &Cell::new(0))
}

/// Renders a single turn with read-only selection support: a user turn as
/// selectable themed text, an assistant turn through
/// [`SelectableMarkdownViewer`].
///
/// Shares `next_block_id` with the surrounding transcript so every block
/// receives a unique, strictly increasing [`TextBlockId`].
#[must_use]
pub fn render_turn_with_selection<'a>(
    turn: &'a TranscriptTurn,
    selection: &SelectionStore,
    next_block_id: &Cell<usize>,
) -> Element<'a, Message> {
    let palette = Palette::fastmd_dark();
    match turn {
        TranscriptTurn::User { text: user_text } => container(
            selectable_text(user_text.as_str())
                .size(TRANSCRIPT_TEXT_SIZE)
                .line_height(TRANSCRIPT_RUNG.iced_line_height())
                .color(palette.text_strong)
                .block_id(alloc_block_id(next_block_id))
                .separator(BlockSeparator::Paragraph)
                .surface(SelectionSurfaceId::AgentTranscript)
                .store(selection.clone()),
        )
        .padding(TURN_PADDING)
        .style(move |_theme| container::Style {
            background: Some(iced::Background::Color(palette.surface_variant)),
            border: iced::Border {
                color: palette.border,
                width: TURN_BORDER_WIDTH,
                radius: TURN_BORDER_RADIUS.into(),
            },
            ..container::Style::default()
        })
        .width(Length::Fill)
        .into(),
        TranscriptTurn::Assistant { items, .. } => {
            render_markdown_items_with_selection(items, selection, next_block_id)
        }
    }
}

/// Renders a single turn: a user turn as themed text, an assistant turn as
/// Markdown (from its pre-parsed items).
///
/// Purity: pure over `turn`.
#[must_use]
pub fn render_turn(turn: &TranscriptTurn) -> Element<'_, Message> {
    render_turn_with_selection(turn, &SelectionStore::new(), &Cell::new(0))
}

/// The gated, disclosable "Thinking Process" block (UI-048) with read-only
/// selection support.
///
/// The block is allocated only when [`AgentPanelViewModel::show_thinking`]
/// holds; the header is a button that flips the disclosure via
/// [`AgentMessage::ThinkingToggled`], and the body renders the extracted
/// thinking text in muted italic [`SelectableText`](crate::ui_iced::selectable_text::SelectableText)
/// sharing `next_block_id` with the transcript turn list.
#[must_use]
pub fn thinking_block_with_selection<'a>(
    view_model: &'a AgentPanelViewModel,
    selection: &SelectionStore,
    next_block_id: &Cell<usize>,
) -> Element<'a, Message> {
    let palette = Palette::fastmd_dark();

    let chevron = if view_model.thinking_expanded {
        strings::ICON_DISCLOSE_EXPANDED
    } else {
        strings::ICON_DISCLOSE_COLLAPSED
    };

    let header: Element<'a, Message> = container(
        Button::new(
            ButtonVariant::Ghost,
            Row::with_children(vec![
                text(strings::AGENT_THINKING_PROCESS)
                    .size(TRANSCRIPT_TEXT_SIZE)
                    .line_height(TRANSCRIPT_RUNG.iced_line_height())
                    .color(palette.text_strong)
                    .into(),
                container(text(chevron).size(TRANSCRIPT_TEXT_SIZE))
                    .width(Length::Fill)
                    .align_right(Length::Shrink)
                    .into(),
            ])
            .align_y(Alignment::Center),
            Message::Agent(AgentMessage::ThinkingToggled {
                expanded: !view_model.thinking_expanded,
            }),
            "thinking_toggle",
        )
        .palette(Palette::pro()),
    )
    .width(Length::Fill)
    .into();

    let body: Element<'a, Message> = if view_model.thinking_expanded {
        selectable_text(view_model.thinking.as_str())
            .size(TRANSCRIPT_TEXT_SIZE)
            .line_height(TRANSCRIPT_RUNG.iced_line_height())
            .font(italic_font())
            .color(palette.text_muted)
            .block_id(alloc_block_id(next_block_id))
            .separator(BlockSeparator::Paragraph)
            .surface(SelectionSurfaceId::AgentTranscript)
            .store(selection.clone())
            .into()
    } else {
        Column::<Message>::new().into()
    };

    Column::with_children(vec![header, body])
        .spacing(THINKING_SPACING)
        .into()
}

/// The gated, disclosable "Thinking Process" block (UI-048).
///
/// The block is allocated only when [`AgentPanelViewModel::show_thinking`]
/// holds; the header is a button that flips the disclosure via
/// [`AgentMessage::ThinkingToggled`], and the body renders the extracted
/// thinking text in muted italics.
///
/// # Why the header is iced's `button`, not the framework's
///
/// [`Button`] has no `.width()`
/// builder — its width comes from the content `size_hint` inside a fixed
/// control band (`hoarfrost::widget::button::HEIGHT_COMPACT`
/// / `HEIGHT_STANDARD`), and the only width-shaped constructor is
/// `hoarfrost::widget::button_widget::Button::icon_only`. A
/// disclosure header has to stretch the full pane
/// width so the whole row is the click target, which the framework control
/// cannot express. That is a framework gap, not a preference — recorded here
/// so the next pass does not read the iced widget as an oversight.
///
/// Purity: pure over `view_model`.
#[must_use]
pub fn thinking_block(view_model: &AgentPanelViewModel) -> Element<'_, Message> {
    thinking_block_with_selection(view_model, &SelectionStore::new(), &Cell::new(0))
}

/// The transcript body with read-only selection support: thinking block, turn
/// list, and the waiting placeholder — assembled in order with one monotonic
/// [`TextBlockId`] counter shared across the whole surface.
#[must_use]
pub fn transcript_body_with_selection<'a>(
    view_model: &'a AgentPanelViewModel,
    selection: &SelectionStore,
) -> Element<'a, Message> {
    let palette = Palette::fastmd_dark();
    let next_block_id = Cell::new(0usize);

    let mut children: Vec<Element<'a, Message>> = Vec::new();

    if view_model.show_thinking() {
        children.push(thinking_block_with_selection(
            view_model,
            selection,
            &next_block_id,
        ));
    }

    for turn in view_model.turns.iter() {
        children.push(render_turn_with_selection(turn, selection, &next_block_id));
    }

    if view_model.waiting_for_response() {
        children.push(
            text(strings::AGENT_THINKING_LABEL)
                .size(TRANSCRIPT_TEXT_SIZE)
                .line_height(TRANSCRIPT_RUNG.iced_line_height())
                .font(italic_font())
                .color(palette.text_muted)
                .into(),
        );
    }

    Column::with_children(children)
        .width(Length::Fill)
        .spacing(TRANSCRIPT_SPACING)
        .padding(TRANSCRIPT_PADDING)
        .into()
}

/// The transcript body: thinking block, turn list, and the waiting
/// placeholder — assembled in order.
///
/// Purity: pure over `view_model`.
#[must_use]
pub fn transcript_body(view_model: &AgentPanelViewModel) -> Element<'_, Message> {
    transcript_body_with_selection(view_model, &SelectionStore::new())
}

/// Renders the scrolling agent transcript from a snapshot with read-only text
/// selection, `Ctrl+A`, `Ctrl+C`, and right-click context-menu support.
///
/// The [`SelectableScope`](crate::ui_iced::selectable_text::SelectableScope)
/// sits **inside** the `scrollable` so pointer coordinates during gap drags
/// match the registered block bounds in scrolled content space.
#[must_use]
pub fn agent_transcript_view_with_selection<'a>(
    view_model: &'a AgentPanelViewModel,
    selection: SelectionStore,
) -> Element<'a, Message> {
    let scoped_body = selectable_scope(
        SelectionSurfaceId::AgentTranscript,
        selection.clone(),
        transcript_body_with_selection(view_model, &selection),
    )
    .on_context_menu(Message::Selection(SelectionMessage::ContextMenuOpened {
        surface: SelectionSurfaceId::AgentTranscript,
    }));

    scrollable(scoped_body)
        .id(AGENT_TRANSCRIPT_SCROLLABLE_ID)
        .height(Length::Fill)
        .on_scroll(|viewport| scroll_reported_message(&logs::scroll_snapshot(&viewport)))
        .into()
}

/// Renders the scrolling agent transcript from a snapshot.
///
/// Emitted messages:
/// * thinking header → [`AgentMessage::ThinkingToggled`]
/// * Markdown link → [`RenderMessage::LinkActivated`] (`source_file: None`)
/// * any scroll of the list → [`AgentMessage::ScrollReported`], the input
///   the reducer feeds to [`crate::ui_iced::logs::should_follow`].
/// * right-click → [`SelectionMessage::ContextMenuOpened`] for
///   [`SelectionSurfaceId::AgentTranscript`].
///
/// The scrollable is always allocated; an empty transcript renders an empty
/// column inside it, so the shape never changes across the empty/non-empty
/// transition.
#[must_use]
pub fn agent_transcript_view(view_model: &AgentPanelViewModel) -> Element<'_, Message> {
    agent_transcript_view_with_selection(view_model, SelectionStore::new())
}

/// Italic variant of the default UI font — iced's `Text` has no `.italic()`
/// helper, so the style rides on the [`iced::Font`] struct (the same trick
/// as `ui_iced::panels::center::italic_font`).
fn italic_font() -> iced::Font {
    iced::Font {
        style: iced::font::Style::Italic,
        ..iced::Font::DEFAULT
    }
}

// ---------------------------------------------------------------------------
// Tests live in the sibling `transcript_tests.rs` sidecar.
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "transcript_tests.rs"]
mod tests;
