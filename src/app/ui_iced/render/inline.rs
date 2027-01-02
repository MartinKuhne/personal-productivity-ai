//! Inline styled-run mapping and the iced `Rich` text builder.
//!
//! A [`Span`] carries size, font, colour, background highlight, underline
//! and strikethrough, and a [`Rich`] text widget lays a slice of them out
//! as one wrapped run with clickable links — one API covers every styled
//! inline run the parser produces.
//!
//! The mapping is split in two so it is testable without a renderer:
//!
//! * [`SpanModel`] — a **pure descriptor**: every palette token already
//!   resolved to an `iced::Color`, the font already chosen, the link
//!   target already carried. Tests assert on these values.
//! * [`to_iced_span`] / [`rich_text_block`] — the thin widget builders that
//!   turn descriptors into widgets and wire the link click to
//!   [`RenderMessage::LinkActivated`].
//!
//! Verified iced APIs (local sources): `Span` fields —
//! `iced_core-0.14.0/src/text.rs:379-402`; `Span::size`/`font`/`color`/
//! `link`/`background`/`underline`/`strikethrough` builders —
//! `iced_core-0.14.0/src/text.rs:423-547`; `Rich::with_spans` —
//! `iced_widget-0.14.2/src/text/rich.rs:64-72`; `Rich::on_link_click` —
//! `rich.rs:140-146`; `rich_text` helper —
//! `iced_widget-0.14.2/src/helpers.rs:1194-1204`.
//!
//! Unit tests live in the sibling `inline_tests.rs` sidecar.

use crate::markdown::{InlineElem, TextStyle, image_placeholder};
use crate::ui::theme::Palette;
use crate::ui_iced::message::{Message, RenderMessage};
use crate::ui_iced::selectable_text::{
    BlockSeparator, SelectableRich, SelectionStore, SelectionSurfaceId, TextBlockId,
    selectable_rich,
};
use hoarfrost::token::space;
use hoarfrost::token::typography;
use iced::widget::rich_text;
use iced::widget::text::{Rich, Span};
use iced::{Background, Color, Element, Font, Length, Padding};
use std::path::Path;

/// Point size of body/paragraph inline text — `type.body` (`UIF-TOK-004`).
/// Value unchanged at `14`.
pub const BODY_SIZE: f32 = typography::BODY.size;

/// Point size of the list bullet / ordinal marker — `type.body`
/// (`UIF-TOK-004`).
///
/// Value unchanged at `14`. The marker rides on the same rung as the prose it
/// introduces: a bullet smaller than its own line reads as a separate object
/// rather than as the line's prefix.
pub const LIST_MARKER_SIZE: f32 = typography::BODY.size;

/// Padding around an inline-code highlight.
///
/// **Movement: `1` uniform → `[2 vertical, 4 horizontal]`.** `1` is not on
/// the base-4 spacing grid. The two axes are resolved against different
/// tokens because they answer different questions:
///
/// * **Horizontal is `space.xs` (4)** — `UIF-TOK-001` names itself as the
///   "compact inner padding for tags, badges, **inline code**", so this is
///   the token's own stated role.
/// * **Vertical is `space.2xs` (2)** — deliberately one rung tighter.
///   Iced applies span padding to the highlight box only and not to the
///   text's own layout box (`iced_core-0.14.0/src/text.rs:395-397`), so a
///   vertical `4` would make the chip `14 + 8 = 22` tall against a
///   `type.body` line box of `20` and the highlight would bleed across the
///   neighbouring line. `2` keeps it at `18`, inside the line.
pub const CODE_HIGHLIGHT_PADDING: Padding = Padding {
    top: space::XXS,
    bottom: space::XXS,
    left: space::XS,
    right: space::XS,
};

/// A single styled inline run with every theme token already resolved.
///
/// `PartialEq` holds because `iced::Color` is `PartialEq`
/// (`iced_core-0.14.0/src/color.rs:14`), which is what lets the render
/// mapping be asserted directly in tests.
#[derive(Clone, Debug, PartialEq)]
pub struct SpanModel {
    /// The text of this run.
    pub text: String,
    /// Point size the run renders at.
    pub size: f32,
    /// Resolved text colour.
    pub color: Color,
    /// Resolved font handle (monospace for code runs, italic where asked).
    pub font: Font,
    /// Background highlight colour, present for inline code and search matches.
    pub highlight: Option<Color>,
    /// Whether [`Self::highlight`] is a search-match highlight (rendered with
    /// zero horizontal padding so substring highlights never distort word spacing).
    pub search_highlight: bool,
    /// Whether the run is underlined (links).
    pub underline: bool,
    /// Whether the run is struck through.
    pub strikethrough: bool,
    /// Raw link target, present only on link runs.
    pub link: Option<String>,
}

impl SpanModel {
    /// A plain run of `text` at `size` in the default body colour.
    #[must_use]
    pub fn plain(text: impl Into<String>, size: f32, palette: Palette) -> Self {
        Self {
            text: text.into(),
            size,
            color: palette.text,
            font: Font::DEFAULT,
            highlight: None,
            search_highlight: false,
            underline: false,
            strikethrough: false,
            link: None,
        }
    }
}

/// The iced [`Font`] a [`TextStyle`] maps onto at a base font.
///
/// Code switches to [`Font::MONOSPACE`] (`iced_core-0.14.0/src/font.rs:27`);
/// italics ride on `Font::style` because iced's text widgets have no
/// `.italic()` helper (the same trick `panels::top::indexing_status_font`
/// uses).
#[must_use]
pub fn font_for_style(style: &TextStyle) -> Font {
    let mut font = if style.code {
        Font::MONOSPACE
    } else {
        Font::DEFAULT
    };
    if style.italic {
        font.style = iced::font::Style::Italic;
    }
    font
}

/// Maps one styled text run onto a [`SpanModel`].
///
/// Colour precedence: `muted` wins over `bold`, `bold` wins over the
/// default body colour. Code runs get the `border` token as their
/// background.
#[must_use]
pub fn span_for_text(text: &str, style: &TextStyle, size: f32, palette: Palette) -> SpanModel {
    let color = if style.muted {
        palette.text_muted
    } else if style.bold {
        palette.text_strong
    } else {
        palette.text
    };
    SpanModel {
        text: text.to_owned(),
        size,
        color,
        font: font_for_style(style),
        highlight: style.code.then_some(palette.border),
        search_highlight: false,
        underline: false,
        strikethrough: style.strikethrough,
        link: None,
    }
}

/// Maps one link onto a [`SpanModel`].
///
/// Links take the `accent_text` token and are underlined.
#[must_use]
pub fn span_for_link(url: &str, label: &str, size: f32, palette: Palette) -> SpanModel {
    SpanModel {
        text: label.to_owned(),
        size,
        color: palette.accent_text,
        font: Font::DEFAULT,
        highlight: None,
        search_highlight: false,
        underline: true,
        strikethrough: false,
        link: Some(url.to_owned()),
    }
}

/// Maps a slice of parser inline elements onto span models.
///
/// `SoftBreak` becomes a single space, `Image` becomes the shared
/// `[Image: url]` placeholder ([`image_placeholder`]) in the muted colour,
/// and `Html` renders muted.
#[must_use]
pub fn spans_from_inline(elems: &[InlineElem], size: f32, palette: Palette) -> Vec<SpanModel> {
    elems
        .iter()
        .map(|elem| match elem {
            InlineElem::Text(text, style) => span_for_text(text, style, size, palette),
            InlineElem::Link(url, label) => span_for_link(url, label, size, palette),
            InlineElem::Image(url) => SpanModel {
                highlight: None,
                color: palette.text_muted,
                ..SpanModel::plain(image_placeholder(url), size, palette)
            },
            InlineElem::Html(html) => SpanModel {
                color: palette.text_muted,
                ..SpanModel::plain(html.clone(), size, palette)
            },
            InlineElem::SoftBreak => SpanModel::plain(" ", size, palette),
        })
        .collect()
}

/// Splits each [`SpanModel`] at case-insensitive occurrences of `query_lower`
/// and applies search-match highlighting to the matched slices.
///
/// Active-match blocks paint `palette.warning` behind `Color::BLACK` so the
/// current target stands out; other matching blocks paint `palette.accent`
/// behind `palette.text_strong` (`UIF-TOK-006` 4.80:1 contrast).
#[must_use]
pub fn highlight_spans(
    spans: Vec<SpanModel>,
    query_lower: &str,
    is_active: bool,
    palette: Palette,
) -> Vec<SpanModel> {
    if query_lower.is_empty() {
        return spans;
    }

    let (bg, fg) = if is_active {
        (palette.warning, Color::BLACK)
    } else {
        (palette.accent, palette.text_strong)
    };

    let mut out = Vec::with_capacity(spans.len());
    for span in spans {
        let segments = crate::ui::find_dialog::split_highlight_segments(&span.text, query_lower);
        if segments.len() == 1 && !segments[0].1 {
            out.push(span);
            continue;
        }
        for (seg_text, matched) in segments {
            let mut next = span.clone();
            next.text = seg_text.to_owned();
            if matched {
                next.highlight = Some(bg);
                next.search_highlight = true;
                next.color = fg;
            }
            out.push(next);
        }
    }
    out
}

/// Builds the iced [`Span`] for one model, borrowing its text directly from
/// `model` with zero `String` clone.
#[must_use]
pub fn to_iced_span_borrowed<'a>(model: &'a SpanModel) -> Span<'a, String> {
    let mut span = Span::<String>::new(std::borrow::Cow::Borrowed(model.text.as_str()))
        .size(model.size)
        .color(model.color)
        .font(model.font)
        .underline(model.underline)
        .strikethrough(model.strikethrough);
    if let Some(background) = model.highlight {
        span = span.background(Background::Color(background));
        if !model.search_highlight {
            span = span.padding(CODE_HIGHLIGHT_PADDING);
        }
    }
    if let Some(link) = model.link.as_ref() {
        span = span.link(link.clone());
    }
    span
}

/// Renders span models as one wrapped iced `Rich` text block, borrowing text
/// slices directly from `models` (`Cow::Borrowed`) to avoid per-frame clones.
#[must_use]
pub fn rich_text_block_borrowed<'a>(
    models: &'a [SpanModel],
    source_file: Option<&Path>,
) -> Rich<'a, String, Message, iced::Theme, iced::Renderer> {
    let spans: Vec<Span<'a, String>> = models.iter().map(to_iced_span_borrowed).collect();
    let source = source_file.map(Path::to_path_buf);
    rich_text(spans)
        .width(Length::Fill)
        .wrapping(iced::widget::text::Wrapping::Word)
        .on_link_click(move |url| {
            Message::Render(RenderMessage::LinkActivated {
                url,
                source_file: source.clone(),
            })
        })
}

/// Binding metadata attaching a rendered text widget to a [`SelectionStore`].
#[derive(Clone, Copy, Debug)]
pub struct SelectionTarget<'a> {
    /// Shared selection store receiving block registrations and drag updates.
    pub store: &'a SelectionStore,
    /// Logical surface owning this text block.
    pub surface: SelectionSurfaceId,
    /// Monotonic document-order identifier for this block.
    pub block_id: TextBlockId,
    /// Separator appended after this block during multi-block copy.
    pub separator: BlockSeparator,
}

impl<'a> SelectionTarget<'a> {
    /// Creates a new selection target for a rendered block.
    #[must_use]
    pub const fn new(
        store: &'a SelectionStore,
        surface: SelectionSurfaceId,
        block_id: TextBlockId,
        separator: BlockSeparator,
    ) -> Self {
        Self {
            store,
            surface,
            block_id,
            separator,
        }
    }
}

/// Concatenates the raw text of `spans` for full-document selection registries.
#[must_use]
pub fn spans_plain_text(spans: &[SpanModel]) -> String {
    let mut out = String::new();
    for span in spans {
        out.push_str(&span.text);
    }
    out
}

/// [`rich_text_block_borrowed`] as a zero-copy [`Element`].
#[must_use]
pub fn rich_text_element_borrowed<'a>(
    models: &'a [SpanModel],
    source_file: Option<&Path>,
) -> Element<'a, Message> {
    Element::new(rich_text_block_borrowed(models, source_file))
}

/// Renders span models as a selectable wrapped rich-text block borrowing text
/// slices directly from `models` (`Cow::Borrowed`).
#[must_use]
pub fn selectable_rich_text_block_borrowed<'a>(
    models: &'a [SpanModel],
    source_file: Option<&Path>,
    target: SelectionTarget<'_>,
) -> SelectableRich<'a, String, Message, iced::Theme, iced::Renderer> {
    let spans: Vec<Span<'a, String>> = models.iter().map(to_iced_span_borrowed).collect();
    let source = source_file.map(Path::to_path_buf);
    selectable_rich(spans)
        .width(Length::Fill)
        .wrapping(iced::widget::text::Wrapping::Word)
        .block_id(target.block_id)
        .separator(target.separator)
        .surface(target.surface)
        .store(target.store.clone())
        .on_link_click(move |url| {
            Message::Render(RenderMessage::LinkActivated {
                url,
                source_file: source.clone(),
            })
        })
}

/// Renders span models as a zero-copy [`Element`], enabling selection when `target` is `Some`.
#[must_use]
pub fn rich_text_element_borrowed_with_selection<'a>(
    models: &'a [SpanModel],
    source_file: Option<&Path>,
    target: Option<SelectionTarget<'_>>,
) -> Element<'a, Message> {
    match target {
        Some(target) => Element::new(selectable_rich_text_block_borrowed(
            models,
            source_file,
            target,
        )),
        None => rich_text_element_borrowed(models, source_file),
    }
}

/// Builds the iced [`Span`] for one model.
#[must_use]
pub fn to_iced_span(model: &SpanModel) -> Span<'static, String> {
    let mut span = Span::<String>::new(model.text.clone())
        .size(model.size)
        .color(model.color)
        .font(model.font)
        .underline(model.underline)
        .strikethrough(model.strikethrough);
    if let Some(background) = model.highlight {
        span = span.background(Background::Color(background));
        if !model.search_highlight {
            span = span.padding(CODE_HIGHLIGHT_PADDING);
        }
    }
    if let Some(link) = model.link.clone() {
        span = span.link(link);
    }
    span
}

/// Renders span models as one wrapped iced `Rich` text block.
///
/// `source_file` is carried into every emitted
/// [`RenderMessage::LinkActivated`] so the reducer can resolve the link
/// relative to the document it came from; `None` means the rendered text
/// is not file-backed. Width is `Fill` and wrapping is word-level.
#[must_use]
pub fn rich_text_block(
    models: &[SpanModel],
    source_file: Option<&Path>,
) -> Rich<'static, String, Message, iced::Theme, iced::Renderer> {
    let spans: Vec<Span<'static, String>> = models.iter().map(to_iced_span).collect();
    let source = source_file.map(Path::to_path_buf);
    rich_text(spans)
        .width(Length::Fill)
        .wrapping(iced::widget::text::Wrapping::Word)
        .on_link_click(move |url| {
            Message::Render(RenderMessage::LinkActivated {
                url,
                source_file: source.clone(),
            })
        })
}

/// [`rich_text_block`] as an [`Element`], for call sites that only need
/// the erased widget type.
///
/// `'static` because every span owns its text and its link target, so the
/// element borrows nothing from the descriptor slice.
#[must_use]
pub fn rich_text_element(
    models: &[SpanModel],
    source_file: Option<&Path>,
) -> Element<'static, Message> {
    Element::new(rich_text_block(models, source_file))
}

/// Renders span models as an owned selectable wrapped rich-text block.
#[must_use]
pub fn selectable_rich_text_block(
    models: &[SpanModel],
    source_file: Option<&Path>,
    target: SelectionTarget<'_>,
) -> SelectableRich<'static, String, Message, iced::Theme, iced::Renderer> {
    let spans: Vec<Span<'static, String>> = models.iter().map(to_iced_span).collect();
    let source = source_file.map(Path::to_path_buf);
    selectable_rich(spans)
        .width(Length::Fill)
        .wrapping(iced::widget::text::Wrapping::Word)
        .block_id(target.block_id)
        .separator(target.separator)
        .surface(target.surface)
        .store(target.store.clone())
        .on_link_click(move |url| {
            Message::Render(RenderMessage::LinkActivated {
                url,
                source_file: source.clone(),
            })
        })
}

/// Renders span models as an owned [`Element`], enabling selection when `target` is `Some`.
#[must_use]
pub fn rich_text_element_with_selection(
    models: &[SpanModel],
    source_file: Option<&Path>,
    target: Option<SelectionTarget<'_>>,
) -> Element<'static, Message> {
    match target {
        Some(target) => Element::new(selectable_rich_text_block(models, source_file, target)),
        None => rich_text_element(models, source_file),
    }
}

#[cfg(test)]
#[path = "inline_tests.rs"]
mod tests;
