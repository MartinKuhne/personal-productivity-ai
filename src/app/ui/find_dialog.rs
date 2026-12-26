//! Framework-free in-document find helpers — match counting, index navigation,
//! match status formatting, Unicode-safe highlight splitting, and scroll-ratio
//! estimation.
//!
//! Unit tests live in the sibling `find_dialog_tests.rs` sidecar.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use crate::markdown::model::{InlineElem, RenderEvent};
use crate::markdown::{heading_plain_text, parse_markdown_to_events};
use crate::ui::strings;

/// Checks whether any inline element's searchable text contains `term_lower`.
///
/// Images and soft breaks are excluded because they carry no searchable body text.
#[must_use]
pub fn inline_elems_contain(elems: &[InlineElem], term_lower: &str) -> bool {
    if term_lower.is_empty() {
        return false;
    }
    elems.iter().any(|elem| match elem {
        InlineElem::Text(text, _) => text.to_lowercase().contains(term_lower),
        InlineElem::Link(_, label) => label.to_lowercase().contains(term_lower),
        InlineElem::Html(html) => html.to_lowercase().contains(term_lower),
        InlineElem::Image(_) | InlineElem::SoftBreak => false,
    })
}

/// Checks whether any cell in a markdown table contains `term_lower`.
#[must_use]
pub fn table_cells_contain(cells: &[Vec<Vec<InlineElem>>], term_lower: &str) -> bool {
    if term_lower.is_empty() {
        return false;
    }
    cells.iter().any(|row| {
        row.iter()
            .any(|cell| inline_elems_contain(cell, term_lower))
    })
}

/// Checks whether a parsed markdown [`RenderEvent`] contains `term_lower`.
///
/// Blank headings (whose plain text trims to empty) never match because the
/// renderer drops them from the block stream.
#[must_use]
pub fn render_event_contains_query(event: &RenderEvent, term_lower: &str) -> bool {
    if term_lower.is_empty() {
        return false;
    }
    match event {
        RenderEvent::FlushInline { elems, .. } => inline_elems_contain(elems, term_lower),
        RenderEvent::CodeBlock { content, .. } => content.to_lowercase().contains(term_lower),
        RenderEvent::Heading { elems, .. } => {
            !heading_plain_text(elems).trim().is_empty() && inline_elems_contain(elems, term_lower)
        }
        RenderEvent::Table(cells) => table_cells_contain(cells, term_lower),
        RenderEvent::Space(_) | RenderEvent::Separator => false,
    }
}

/// Returns the 0-based rendered-block indices matching `query`
/// (case-insensitive) across pre-parsed [`RenderEvent`]s.
///
/// Blank headings are skipped so indices match the renderer's block stream.
#[must_use]
pub fn matching_block_indices_in_events(events: &[RenderEvent], query: &str) -> Vec<usize> {
    if query.trim().is_empty() || events.is_empty() {
        return Vec::new();
    }
    let query_lower = query.to_lowercase();
    let mut matching = Vec::new();
    let mut block_index = 0usize;
    for event in events {
        if let RenderEvent::Heading { elems, .. } = event
            && heading_plain_text(elems).trim().is_empty()
        {
            continue;
        }
        if render_event_contains_query(event, &query_lower) {
            matching.push(block_index);
        }
        block_index += 1;
    }
    matching
}

/// Counts the number of matching markdown blocks for `query` (case-insensitive)
/// across pre-parsed [`RenderEvent`]s without re-parsing markdown.
#[must_use]
pub fn count_matches_in_events(events: &[RenderEvent], query: &str) -> usize {
    if query.trim().is_empty() || events.is_empty() {
        return 0;
    }
    let query_lower = query.to_lowercase();
    events
        .iter()
        .filter(|ev| render_event_contains_query(ev, &query_lower))
        .count()
}

/// Counts the number of matching markdown blocks for `query` (case-insensitive).
///
/// Returns `0` when `query` is empty or whitespace-only, or when `markdown` is empty.
#[must_use]
pub fn count_document_matches(markdown: &str, query: &str) -> usize {
    if query.trim().is_empty() || markdown.is_empty() {
        return 0;
    }
    let events = parse_markdown_to_events(markdown);
    count_matches_in_events(&events, query)
}

/// Cached result of scanning a document for an in-document find query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindMatchSummary {
    /// Total number of matching rendered blocks.
    pub total_matches: usize,
    /// Zero-based indices of matching rendered blocks (blank headings omitted).
    pub matching_blocks: Vec<usize>,
}

/// Cache key distinguishing document content revisions and search queries.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FindMatchCacheKey {
    doc_revision: Option<u64>,
    loaded_path: Option<PathBuf>,
    content_len: usize,
    content_hash: u64,
    query: String,
}

/// Memoizes in-document find match counts and matching block indices so
/// repeated `update()` calls avoid re-parsing or re-scanning markdown.
#[derive(Clone, Debug, Default)]
pub struct FindMatchCache {
    key: Option<FindMatchCacheKey>,
    summary: FindMatchSummary,
    recomputes: u64,
}

fn hash_content(markdown: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    markdown.len().hash(&mut hasher);
    markdown.hash(&mut hasher);
    hasher.finish()
}

impl FindMatchCache {
    /// Creates an empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns cached match summary for pre-parsed `events`, recomputing only
    /// when `(doc_revision, loaded_path, query)` (or fallback content hash) changes.
    ///
    /// When `doc_revision` is `Some`, matching is O(1) and does not inspect or
    /// hash markdown content.
    pub fn get_or_compute_with_events(
        &mut self,
        events: &[RenderEvent],
        query: &str,
        doc_revision: Option<u64>,
        loaded_path: Option<&Path>,
        content_len: usize,
        content_hash: u64,
    ) -> &FindMatchSummary {
        let hit = self.key.as_ref().is_some_and(|k| {
            k.query == query
                && k.doc_revision == doc_revision
                && k.loaded_path.as_deref() == loaded_path
                && (doc_revision.is_some()
                    || (k.content_len == content_len && k.content_hash == content_hash))
        });
        if hit {
            return &self.summary;
        }

        let matching_blocks = matching_block_indices_in_events(events, query);
        self.summary = FindMatchSummary {
            total_matches: matching_blocks.len(),
            matching_blocks,
        };
        self.key = Some(FindMatchCacheKey {
            doc_revision,
            loaded_path: loaded_path.map(Path::to_path_buf),
            content_len,
            content_hash,
            query: query.to_owned(),
        });
        self.recomputes += 1;
        &self.summary
    }

    /// Returns cached match summary for raw `markdown`, parsing only on a
    /// cache miss.
    pub fn get_or_compute(
        &mut self,
        markdown: &str,
        query: &str,
        doc_revision: Option<u64>,
        loaded_path: Option<&Path>,
    ) -> &FindMatchSummary {
        if query.trim().is_empty() || markdown.is_empty() {
            let content_len = markdown.len();
            return self.get_or_compute_with_events(
                &[],
                query,
                doc_revision,
                loaded_path,
                content_len,
                0,
            );
        }

        let (content_len, content_hash) = if doc_revision.is_some() {
            (0, 0)
        } else {
            (markdown.len(), hash_content(markdown))
        };
        let hit = self.key.as_ref().is_some_and(|k| {
            k.query == query
                && k.doc_revision == doc_revision
                && k.loaded_path.as_deref() == loaded_path
                && (doc_revision.is_some()
                    || (k.content_len == content_len && k.content_hash == content_hash))
        });
        if hit {
            return &self.summary;
        }

        let events = parse_markdown_to_events(markdown);
        self.get_or_compute_with_events(
            &events,
            query,
            doc_revision,
            loaded_path,
            content_len,
            content_hash,
        )
    }

    /// Returns the total cached matches from the last lookup.
    #[must_use]
    pub fn total_matches(&self) -> usize {
        self.summary.total_matches
    }

    /// Returns the cached matching block indices from the last lookup.
    #[must_use]
    pub fn matching_blocks(&self) -> &[usize] {
        &self.summary.matching_blocks
    }

    /// Number of times this cache recomputed match results.
    #[must_use]
    pub fn recompute_count(&self) -> u64 {
        self.recomputes
    }

    /// Clears the cached key and results.
    pub fn invalidate(&mut self) {
        self.key = None;
        self.summary = FindMatchSummary::default();
    }
}

/// Advances to the next match index, wrapping around to `0`.
#[must_use]
pub fn next_match_index(current: usize, total: usize) -> usize {
    if total == 0 { 0 } else { (current + 1) % total }
}

/// Moves to the previous match index, wrapping around to `total - 1`.
#[must_use]
pub fn prev_match_index(current: usize, total: usize) -> usize {
    if total == 0 {
        0
    } else {
        (current + total - 1) % total
    }
}

/// Formats the user-facing match counter string (`"1 of 5"` or `"No matches"`).
#[must_use]
pub fn format_match_status(current: usize, total: usize) -> String {
    if total == 0 {
        strings::FIND_NO_MATCHES.to_string()
    } else {
        let clamped = current.min(total - 1);
        strings::FIND_MATCH_STATUS_FORMAT
            .replacen("{}", &(clamped + 1).to_string(), 1)
            .replacen("{}", &total.to_string(), 1)
    }
}

/// Splits `text` into non-overlapping `(slice, is_match)` segments using
/// Unicode-safe case-insensitive matching against `query_lower`.
///
/// Every returned slice is guaranteed to lie on valid UTF-8 boundaries of
/// `text`, and concatenating all slices reproduces `text` verbatim — even for
/// characters whose lowercase expansion changes byte or char length (such as
/// Turkish `'İ'`).
#[must_use]
pub fn split_highlight_segments<'a>(text: &'a str, query_lower: &str) -> Vec<(&'a str, bool)> {
    if text.is_empty() {
        return Vec::new();
    }
    if query_lower.is_empty() {
        return vec![(text, false)];
    }

    let needle: Vec<char> = query_lower.chars().collect();
    if needle.is_empty() {
        return vec![(text, false)];
    }

    let mut lower_chars: Vec<char> = Vec::with_capacity(text.len());
    let mut orig_ranges: Vec<(usize, usize)> = Vec::with_capacity(text.len());
    for (byte_idx, ch) in text.char_indices() {
        let end_idx = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            lower_chars.push(lc);
            orig_ranges.push((byte_idx, end_idx));
        }
    }

    if needle.len() > lower_chars.len() {
        return vec![(text, false)];
    }

    let mut segments: Vec<(&'a str, bool)> = Vec::new();
    let mut emitted_byte = 0usize;
    let mut i = 0usize;

    while i + needle.len() <= lower_chars.len() {
        if lower_chars[i..i + needle.len()] == needle[..] {
            let match_start = orig_ranges[i].0;
            let match_end = orig_ranges[i + needle.len() - 1].1;
            if match_start >= emitted_byte {
                if match_start > emitted_byte {
                    segments.push((&text[emitted_byte..match_start], false));
                }
                segments.push((&text[match_start..match_end], true));
                emitted_byte = match_end;
                i += needle.len();
                continue;
            }
        }
        i += 1;
    }

    if emitted_byte < text.len() {
        segments.push((&text[emitted_byte..], false));
    }

    segments
}

/// Estimates a relative vertical scroll ratio in `0.0..=1.0` for the
/// `match_index`-th matching block in `markdown`.
///
/// Uses a line-count weight heuristic per block so long code blocks and tables
/// are weighted proportionally to prose paragraphs. Returns `None` when the
/// query is blank or no block matches.
#[must_use]
pub fn match_scroll_ratio(markdown: &str, query: &str, match_index: usize) -> Option<f32> {
    if query.trim().is_empty() || markdown.is_empty() {
        return None;
    }
    let query_lower = query.to_lowercase();
    let events = parse_markdown_to_events(markdown);

    let mut cumulative_weight: usize = 0;
    let mut match_ordinal: usize = 0;
    let mut target: Option<(usize, usize)> = None;

    for event in &events {
        if let RenderEvent::Heading { elems, .. } = event
            && heading_plain_text(elems).trim().is_empty()
        {
            continue;
        }
        let weight = estimated_event_weight(event);
        if render_event_contains_query(event, &query_lower) {
            if match_ordinal == match_index {
                target = Some((cumulative_weight, weight));
            }
            match_ordinal += 1;
        }
        cumulative_weight += weight;
    }

    let (target_offset, target_weight) = target?;
    let denom = cumulative_weight.saturating_sub(target_weight);
    if denom == 0 {
        Some(0.0)
    } else {
        Some((target_offset as f32 / denom as f32).clamp(0.0, 1.0))
    }
}

/// Rough line-equivalent height weight for one markdown render event.
fn estimated_event_weight(event: &RenderEvent) -> usize {
    const CHARS_PER_LINE: usize = 80;
    match event {
        RenderEvent::FlushInline { elems, .. } => {
            let chars: usize = elems
                .iter()
                .map(|elem| match elem {
                    InlineElem::Text(t, _) => t.chars().count(),
                    InlineElem::Link(_, label) => label.chars().count(),
                    InlineElem::Html(h) => h.chars().count(),
                    InlineElem::Image(_) | InlineElem::SoftBreak => 1,
                })
                .sum();
            (chars / CHARS_PER_LINE).max(1)
        }
        RenderEvent::CodeBlock { content, .. } => content.lines().count().max(1) + 2,
        RenderEvent::Heading { .. } => 2,
        RenderEvent::Table(rows) => rows.len().max(1) + 1,
        RenderEvent::Space(_) | RenderEvent::Separator => 1,
    }
}

#[cfg(test)]
#[path = "find_dialog_tests.rs"]
mod tests;
