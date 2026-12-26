//! Pure Markdown and YAML parsing logic isolated from UI rendering.
//!
//! # Implementation note: pulldown-cmark inline-parser fragmentation
//!
//! Pulldown-cmark's inline parser builds a *tree of items*, not a
//! stream of inline text. Every delimiter run (`*`, `_`, `~`, `=`, `^`)
//! becomes a separate `ItemBody::Text` item in the internal tree
//! even when the delimiter fails to form a valid emphasis /
//! strikethrough / superscript / subscript pair. When the tree is
//! flattened to events, each `ItemBody::Text` becomes a separate
//! `Event::Text` (see pulldown-cmark `parse.rs::item_to_event`,
//! which returns `Event::Text(text[item.start..item.end])` per
//! `Text` item).
//!
//! The practical consequence for this codebase: a plain-text
//! fragment that *happens* to contain a delimiter run is split
//! into multiple `Event::Text` events at every delimiter. Examples:
//!
//!   - `~4,031 / ~19,000` with `ENABLE_STRIKETHROUGH` → 4 events
//!     (`~`, `4,031 / `, `~`, `19,000`). No `Strikethrough`
//!     Start/End pair fires — the single-`~` form isn't a valid
//!     GFM strikethrough — but cmark still fragments the text.
//!     (See cmark 0.13.4 `parse.rs:1063-1106`.)
//!   - `*bold*` with emphasis disabled → 3 events (`*`, `bold`, `*`).
//!   - `_em_` with emphasis disabled → 3 events.
//!   - `^super^` / `=highlight=` with those options disabled → 3 events each.
//!
//! Faithfully mapping each cmark `Event::Text` to its own
//! `InlineElem::Text` would produce ASTs that don't match the
//! table-renderer's contract: a cell containing `~text~` would
//! fragment into 3 elements, the text-measurer would tokenize it
//! as 3 runs, and the FTWA pipeline would produce wrong widths
//! (the production bug fixed by the coalescer).
//!
//! The fix lives in the two helpers `push_text_coalesce` and
//! `push_link_coalesce` (defined below) — helpers that fold
//! consecutive same-style `Text` events (or same-URL `Link` events)
//! into a single `InlineElem` at the push site. See those functions'
//! doc comments for the exact rules. The test
//! `cmark_strikethrough_fragments_single_tilde` in this module pins
//! the cmark event count so a future upgrade / option change that
//! shifts the count surfaces immediately.
//!
//! This is a workaround, not a fix at the source. The cleaner
//! long-term options (none of which we've done) are:
//!   1. Upgrade to a pulldown-cmark version that emits a single
//!      `Text` event for un-delimited fragments (if / when such a
//!      version exists). At the time of writing (0.13.4), none
//!      does.
//!   2. Switch markdown parsers (e.g. comrak). Heavy change,
//!      unjustified for this single quirk.
//!   3. Disable `ENABLE_STRIKETHROUGH` and accept the loss of
//!      GFM strikethrough. The right answer *only* if strikethrough
//!      isn't actually used in any user-facing document.
//!
//! Until any of those land, the coalescer is the right balance:
//! keeps the parser's surface tiny (two ~10-line helpers), keeps
//! GFM strikethrough working, and locks the upstream-fragmentation
//! count in a regression test.
//!
//! Unit tests live in the sibling `parser_tests.rs` sidecar.

use crate::markdown::model::{InlineElem, RenderEvent, TextStyle};

/// Renders markdown source to an HTML string.
pub fn render_markdown_to_html(markdown: &str) -> String {
    use pulldown_cmark::{Options, Parser, html};
    let parser = Parser::new_ext(markdown, Options::all());
    let mut html_output = String::new();
    html::push_html(&mut html_output, parser);
    html_output
}

/// Append a plain-text run to `buffer`, coalescing with the previous
/// `InlineElem::Text` when the style matches.
///
/// # Why this exists
///
/// Pulldown-cmark's inline parser fragments plain text at every
/// delimiter run (`*`, `_`, `~`, `=`, `^`), even when the
/// delimiter fails to form a valid emphasis / strikethrough /
/// superscript / subscript pair. See the module-level doc comment
/// for the full explanation and the upstream behavior we work
/// around. The short version: without this helper, plain content
/// like `~4,031 / ~19,000` becomes four `InlineElem::Text`
/// entries instead of one, the cell text-measurer tokenizes it
/// as four runs, and the FTWA pipeline produces wrong column
/// widths.
///
/// # Coalesce rules
///
/// - **Same `TextStyle`**: append to the previous `Text` element
///   (its string is mutated in place; no new allocation).
/// - **Different `TextStyle`**: push a new `Text` element. Bold /
///   italic / code / strikethrough transitions are preserved as
///   separate elements so the renderer can apply distinct styling
///   to each run.
/// - **Previous element is not `Text`** (e.g. `Link`, `Image`,
///   `Code`, `Html`, `SoftBreak`): push a new `Text` element.
///   The `Text` → non-`Text` → `Text` boundary always produces
///   two elements; only consecutive `Text` elements of the same
///   style coalesce.
///
/// # Where to call this
///
/// Anywhere a cmark `Event::Text` (or `Event::Code` with the same
/// style) is pushed to `buffered_inline` or `heading_elems`. The
/// parser's main `Event::Text` handler routes through this helper
/// for both the main inline path and the heading path.
///
/// # Testing
///
/// Unit tests for the four coalesce branches live in
/// `push_text_coalesce_*` and `push_link_coalesce_*` in this
/// module's test submodule. The end-to-end regression
/// (`parses_laptops_table_cells_to_single_text_element`) verifies
/// the production case.
fn push_text_coalesce(buffer: &mut Vec<InlineElem>, text: &str, style: &TextStyle) {
    if let Some(InlineElem::Text(existing, existing_style)) = buffer.last_mut()
        && existing_style == style
    {
        existing.push_str(text);
        return;
    }
    buffer.push(InlineElem::Text(text.to_string(), style.clone()));
}

/// Like [`push_text_coalesce`] but for `Link` elements.
///
/// # Why this exists
///
/// Inside a `[display text](url)` link, cmark emits one `Event::Text`
/// per delimiter run in the display text (same fragmentation as
/// for plain text). Without coalescing, multiple `Text` events
/// inside a single link become multiple `Link(url, ...)` elements
/// with the same URL but disjoint text fragments — a link to
/// `https://x.com` containing `a *b* c` (with emphasis on) would
/// come out as `Link("https://x.com", "a ")`, `Text("b", bold)`,
/// `Link("https://x.com", " c")` instead of a single
/// `Link("https://x.com", "a b c")` with a nested `Text("b", bold)`.
/// (The latter is what the link-renderer expects: a single
/// `InlineElem::Link` whose text is the flat concatenation of the
/// display content, with nested styles as separate `Text` elements
/// inside that link — but our `InlineElem::Link` carries a single
/// `String` for the text, so the inner style nuance is lost
/// either way; the practical concern is just the URL/text split.)
///
/// # Coalesce rules
///
/// Same as [`push_text_coalesce`] but keying on the URL instead of
/// the style: consecutive `Text` events with the same link URL
/// fold into a single `Link(url, concatenated_text)` element. A
/// URL change starts a new element; a different `InlineElem`
/// variant on the buffer also starts a new element.
fn push_link_coalesce(buffer: &mut Vec<InlineElem>, url: &str, text: &str) {
    if let Some(InlineElem::Link(existing_url, existing_text)) = buffer.last_mut()
        && existing_url == url
    {
        existing_text.push_str(text);
        return;
    }
    buffer.push(InlineElem::Link(url.to_string(), text.to_string()));
}

/// Scans text for bare URLs and wikilinks, coalescing with the previous
/// text element if one exists with the same style to prevent delimiter
/// fragmentation from splitting URLs.
fn push_scanned_text(buffer: &mut Vec<InlineElem>, text: &str, style: &TextStyle) {
    let combined_text;
    let text_to_scan = if let Some(InlineElem::Text(prev, prev_style)) = buffer.last() {
        if prev_style == style {
            combined_text = format!("{prev}{text}");
            buffer.pop();
            &combined_text
        } else {
            text
        }
    } else {
        text
    };

    let scanned = crate::markdown::scan_text_for_links(text_to_scan, style);
    for elem in scanned {
        match elem {
            InlineElem::Text(t, s) => push_text_coalesce(buffer, &t, &s),
            InlineElem::Link(u, t) => push_link_coalesce(buffer, &u, &t),
            other => buffer.push(other),
        }
    }
}

/// The GFM option set FastMD parses with — MD-001's feature list, and the
/// exact set [UI-043] names for the editor's pre-save validation.
///
/// Single source of truth so the renderer and [`super::validation::validate_markdown`]
/// cannot drift apart: UI-043 requires the editor to validate "with the same
/// GFM parser used for rendering", which structurally means the same option set.
///
/// [UI-043]: `src/app/ui/SPEC.md`
pub fn gfm_options() -> pulldown_cmark::Options {
    use pulldown_cmark::Options;

    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_FOOTNOTES);
    // ENABLE_STRIKETHROUGH enables GFM `~~text~~` (double tilde)
    // and `~text~` (single tilde) strikethrough. Required for
    // strikethrough support in user documents. Trade-off (managed
    // by the `push_text_coalesce` helper above): with this option
    // on, cmark also fragments plain text at every `~` delimiter
    // run — see the module-level doc comment for the full
    // explanation and the regression test for the fix.
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options
}

/// Parses markdown text into a sequence of render events.
#[tracing::instrument(skip_all, name = "markdown.parse_to_events", level = "debug")]
pub fn parse_markdown_to_events(markdown_text: &str) -> Vec<RenderEvent> {
    use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};

    let options = gfm_options();
    let parser = Parser::new_ext(markdown_text, options);
    let mut events = Vec::new();

    let mut in_code_block = false;
    let mut code_block_lang: Option<String> = None;
    let mut code_block_content = String::new();
    let mut in_heading = false;
    let mut heading_level = 0;
    let mut heading_elems: Vec<InlineElem> = Vec::new();

    let mut buffered_inline: Vec<InlineElem> = Vec::new();
    let mut current_style = TextStyle::default();
    let mut pending_text = String::new();
    let mut pending_style = TextStyle::default();
    let mut pending_in_heading = false;
    let mut link_url = String::new();
    let mut in_link = false;
    let mut list_depth = 0;
    let mut needs_bullet = false;
    let mut task_checked = None;

    let mut in_table_cell = false;
    let mut table_cells: Vec<Vec<Vec<InlineElem>>> = Vec::new();
    let mut current_row: Vec<Vec<InlineElem>> = Vec::new();

    let mut list_ordinal_stack: Vec<Option<u64>> = Vec::new();

    let flush_pending_text = |pending_text: &mut String,
                              pending_style: &TextStyle,
                              pending_in_heading: bool,
                              heading_elems: &mut Vec<InlineElem>,
                              buffered_inline: &mut Vec<InlineElem>| {
        if pending_text.is_empty() {
            return;
        }
        let target = if pending_in_heading {
            heading_elems
        } else {
            buffered_inline
        };
        push_scanned_text(target, pending_text, pending_style);
        pending_text.clear();
    };

    macro_rules! flush_pending {
        () => {
            flush_pending_text(
                &mut pending_text,
                &pending_style,
                pending_in_heading,
                &mut heading_elems,
                &mut buffered_inline,
            )
        };
    }

    let push_inline = |events: &mut Vec<RenderEvent>,
                       elems: &mut Vec<InlineElem>,
                       bullet: &mut bool,
                       task: &mut Option<bool>,
                       indent: usize,
                       list_ordinal: Option<u64>| {
        if elems.is_empty() && !*bullet && task.is_none() {
            return;
        }
        events.push(RenderEvent::FlushInline {
            elems: std::mem::take(elems),
            needs_bullet: *bullet,
            task_checked: *task,
            indent,
            list_ordinal,
        });
        *bullet = false;
        *task = None;
    };

    macro_rules! flush_buffered {
        () => {
            push_inline(
                &mut events,
                &mut buffered_inline,
                &mut needs_bullet,
                &mut task_checked,
                list_depth,
                list_ordinal_stack.last().copied().flatten(),
            )
        };
    }

    for event in parser {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                flush_pending!();
                if !buffered_inline.is_empty() {
                    flush_buffered!();
                }
                in_code_block = true;
                code_block_content.clear();
                code_block_lang = match kind {
                    pulldown_cmark::CodeBlockKind::Fenced(lang) if !lang.is_empty() => {
                        Some(lang.to_string())
                    }
                    _ => None,
                };
            }
            Event::End(TagEnd::CodeBlock) => {
                if in_code_block {
                    in_code_block = false;
                    events.push(RenderEvent::CodeBlock {
                        language: code_block_lang.take(),
                        content: std::mem::take(&mut code_block_content),
                    });
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush_pending!();
                if !buffered_inline.is_empty() {
                    flush_buffered!();
                }
                in_heading = true;
                heading_level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                heading_elems.clear();
            }
            Event::End(TagEnd::Heading(_)) => {
                flush_pending!();
                events.push(RenderEvent::Heading {
                    level: heading_level,
                    elems: std::mem::take(&mut heading_elems),
                });
                in_heading = false;
                heading_level = 0;
            }
            Event::Start(Tag::Paragraph) => {
                if !in_table_cell {
                    flush_pending!();
                    if !buffered_inline.is_empty() {
                        flush_buffered!();
                    }
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if !in_table_cell {
                    flush_pending!();
                    flush_buffered!();
                    events.push(RenderEvent::Space(4.0));
                }
            }
            Event::Start(Tag::List(list_kind)) => {
                flush_pending!();
                if !buffered_inline.is_empty() {
                    flush_buffered!();
                }
                list_depth += 1;
                list_ordinal_stack.push(list_kind);
            }
            Event::End(TagEnd::List(_)) => {
                flush_pending!();
                flush_buffered!();
                list_depth = list_depth.saturating_sub(1);
                list_ordinal_stack.pop();
            }
            Event::Start(Tag::Item) => {
                flush_pending!();
                if !buffered_inline.is_empty() {
                    flush_buffered!();
                }
                needs_bullet = true;
            }
            Event::End(TagEnd::Item) => {
                flush_pending!();
                flush_buffered!();
                if let Some(Some(n)) = list_ordinal_stack.last_mut() {
                    *n += 1;
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush_pending!();
                if !buffered_inline.is_empty() {
                    flush_buffered!();
                }
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush_pending!();
                flush_buffered!();
            }
            Event::Start(Tag::Table(_)) => {
                flush_pending!();
                if !buffered_inline.is_empty() {
                    flush_buffered!();
                }
                table_cells.clear();
            }
            Event::End(TagEnd::Table) => {
                if !table_cells.is_empty() {
                    events.push(RenderEvent::Table(std::mem::take(&mut table_cells)));
                    events.push(RenderEvent::Space(4.0));
                }
                table_cells.clear();
            }
            Event::Start(Tag::TableHead) => {
                current_row.clear();
            }
            Event::End(TagEnd::TableHead) => {
                if !current_row.is_empty() {
                    table_cells.push(std::mem::take(&mut current_row));
                }
            }
            Event::Start(Tag::TableRow) => {
                current_row.clear();
            }
            Event::End(TagEnd::TableRow) => {
                table_cells.push(std::mem::take(&mut current_row));
            }
            Event::Start(Tag::TableCell) => {
                flush_pending!();
                in_table_cell = true;
                if !buffered_inline.is_empty() {
                    flush_buffered!();
                }
            }
            Event::End(TagEnd::TableCell) => {
                flush_pending!();
                in_table_cell = false;
                current_row.push(std::mem::take(&mut buffered_inline));
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                flush_pending!();
                in_link = true;
                if link_type == pulldown_cmark::LinkType::Email && !dest_url.starts_with("mailto:")
                {
                    link_url = format!("mailto:{dest_url}");
                } else {
                    link_url = dest_url.to_string();
                }
            }
            Event::End(TagEnd::Link) => {
                in_link = false;
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                flush_pending!();
                buffered_inline.push(InlineElem::Image(dest_url.to_string()));
            }
            Event::End(TagEnd::Image) => {}
            Event::Start(Tag::Emphasis) => current_style.italic = true,
            Event::End(TagEnd::Emphasis) => current_style.italic = false,
            Event::Start(Tag::Strong) => current_style.bold = true,
            Event::End(TagEnd::Strong) => current_style.bold = false,
            Event::Start(Tag::Strikethrough) => current_style.strikethrough = true,
            Event::End(TagEnd::Strikethrough) => current_style.strikethrough = false,
            // Text events buffer consecutive same-style runs into
            // `pending_text` and scan for links once on flush, avoiding
            // O(N^2) rescanning when pulldown-cmark fragments plain text at
            // every delimiter run (`*`, `_`, `~`, `=`, `^`).
            Event::Text(text) => {
                if in_code_block {
                    code_block_content.push_str(&text);
                } else if in_link {
                    if in_heading {
                        push_link_coalesce(&mut heading_elems, &link_url, &text);
                    } else {
                        push_link_coalesce(&mut buffered_inline, &link_url, &text);
                    }
                } else {
                    if !pending_text.is_empty()
                        && (pending_style != current_style || pending_in_heading != in_heading)
                    {
                        flush_pending!();
                    }
                    if pending_text.is_empty() {
                        pending_style = current_style.clone();
                        pending_in_heading = in_heading;
                    }
                    pending_text.push_str(&text);
                }
            }
            Event::Code(code) => {
                if in_code_block {
                    code_block_content.push_str(&code);
                } else if in_link {
                    if in_heading {
                        push_link_coalesce(&mut heading_elems, &link_url, &code);
                    } else {
                        push_link_coalesce(&mut buffered_inline, &link_url, &code);
                    }
                } else if in_heading {
                    flush_pending!();
                    let mut s = current_style.clone();
                    s.code = true;
                    heading_elems.push(InlineElem::Text(code.to_string(), s));
                } else {
                    flush_pending!();
                    let mut s = current_style.clone();
                    s.code = true;
                    buffered_inline.push(InlineElem::Text(code.to_string(), s));
                }
            }
            Event::SoftBreak => {
                if !in_code_block && !in_heading {
                    flush_pending!();
                    buffered_inline.push(InlineElem::SoftBreak);
                }
            }
            Event::HardBreak => {
                if !in_code_block && !in_heading {
                    flush_pending!();
                    if !in_table_cell {
                        flush_buffered!();
                    } else {
                        buffered_inline.push(InlineElem::SoftBreak);
                    }
                }
            }
            Event::Rule => {
                flush_pending!();
                flush_buffered!();
                events.push(RenderEvent::Separator);
            }
            Event::TaskListMarker(checked) => {
                flush_pending!();
                task_checked = Some(checked);
                needs_bullet = false;
            }
            Event::Html(html) => {
                flush_pending!();
                buffered_inline.push(InlineElem::Html(html.to_string()));
            }
            Event::InlineHtml(html) => {
                flush_pending!();
                buffered_inline.push(InlineElem::Html(html.to_string()));
            }
            Event::FootnoteReference(name) => {
                flush_pending!();
                let text = format!("[^{}]", name);
                let mut s = current_style.clone();
                s.code = true;
                buffered_inline.push(InlineElem::Text(text, s));
            }
            Event::Start(Tag::FootnoteDefinition(name)) => {
                flush_pending!();
                if !buffered_inline.is_empty() {
                    flush_buffered!();
                }
                events.push(RenderEvent::Separator);
                let text = format!("[^{}]: ", name);
                let mut s = current_style.clone();
                s.bold = true;
                buffered_inline.push(InlineElem::Text(text, s));
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                flush_pending!();
                flush_buffered!();
            }
            Event::Start(Tag::HtmlBlock) => {
                flush_pending!();
                if !buffered_inline.is_empty() {
                    flush_buffered!();
                }
            }
            Event::End(TagEnd::HtmlBlock) => {
                flush_pending!();
                flush_buffered!();
            }
            _ => {}
        }
    }
    flush_pending!();
    flush_buffered!();

    events
}

/// Parses a YAML mapping into a list of key-value string pairs.
pub fn parse_yaml_to_pairs(yaml: &serde_norway::Value) -> Option<Vec<(String, String)>> {
    let mapping = yaml.as_mapping()?;
    let mut pairs = Vec::new();
    for (key, value) in mapping {
        let val_str = match value {
            serde_norway::Value::String(s) => s.clone(),
            serde_norway::Value::Sequence(seq) => {
                let items: Vec<String> = seq
                    .iter()
                    .map(|v| match v {
                        serde_norway::Value::String(s) => s.clone(),
                        _ => serde_norway::to_string(v)
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                    })
                    .collect();
                items.join(", ")
            }
            _ => serde_norway::to_string(value)
                .unwrap_or_default()
                .trim()
                .to_string(),
        };
        pairs.push((
            serde_norway::to_string(key)
                .unwrap_or_default()
                .trim()
                .to_string(),
            val_str,
        ));
    }
    Some(pairs)
}

#[cfg(test)]
#[path = "parser_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "parser_proptests.rs"]
mod parser_proptests;
