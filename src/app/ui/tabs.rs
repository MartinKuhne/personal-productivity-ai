//! Open-document tab manager - adding, closing, switching tabs, and tracking loaded markdown content, YAML front matter, and TOC.
//!
//! Unit tests live in the sibling `tabs_tests.rs` sidecar.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

use crate::markdown::Document;
use crate::markdown::model::ToCEntry;

/// Cached tab strip data to avoid rebuilding the tab bar every frame.
///
/// `paths` and `titles` are held behind [`Arc`] so the centre panel can take a
/// per-frame [`Arc::clone`] (a pointer bump) instead of cloning both vectors
/// (see `cached_tree_rows` for the established pattern). The cache is keyed by
/// a hash of the tab paths, so it self-invalidates even when `tabs` is mutated
/// directly (bypassing [`Tabs::invalidate_tab_strip_cache`]).
#[derive(Clone, Debug, Default)]
struct TabStripCache {
    /// Hash of the tabs vector to detect changes.
    tabs_hash: u64,
    /// Whether the cache holds a built snapshot.
    valid: bool,
    /// Cached tab paths (the source `tabs` vector).
    paths: Arc<Vec<PathBuf>>,
    /// Cached tab titles (file names).
    titles: Arc<Vec<String>>,
}

/// Target jump query and 0-based match index within the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchJump {
    /// Case-insensitive search query.
    pub query: String,
    /// 0-based index of the target match in the document.
    pub match_index: usize,
}

impl SearchJump {
    /// Purpose: Constructs a new `SearchJump` target.
    /// Inputs: `query` - search term, `match_index` - target match ordinal
    /// Outputs: `SearchJump` instance
    /// Purity: Pure
    pub fn new(query: impl Into<String>, match_index: usize) -> Self {
        Self {
            query: query.into(),
            match_index,
        }
    }
}

impl From<String> for SearchJump {
    fn from(query: String) -> Self {
        Self {
            query,
            match_index: 0,
        }
    }
}

impl From<&str> for SearchJump {
    fn from(query: &str) -> Self {
        Self {
            query: query.to_string(),
            match_index: 0,
        }
    }
}

pub struct Tabs {
    pub loaded_path: Option<PathBuf>,
    pub current_yaml: Option<serde_norway::Value>,
    pub current_markdown: String,
    /// Parsed document snapshot shared via [`Arc`] so render caches, heading
    /// lookup, and find counting reuse parsed [`RenderEvent`](crate::markdown::RenderEvent)s
    /// without re-parsing `current_markdown`.
    document: Option<Arc<Document>>,
    /// Monotonically increasing revision counter bumped whenever the active
    /// document content changes via [`Self::set_current_document`],
    /// [`Self::set_current_markdown`], [`Self::clear_content`], or detected
    /// direct mutation of [`Self::current_markdown`].
    doc_revision: u64,
    /// Hash of `current_markdown` when [`Self::document`] was last synced.
    synced_markdown_hash: Option<u64>,
    pub tabs: Vec<PathBuf>,
    tabs_set: HashSet<PathBuf>,
    pub toc: Vec<ToCEntry>,
    /// Pending scroll target as a stable string id (matches
    /// `ToCEntry::id`). The center panel converts it to an
    /// `Id` at render time. Stored as a string so the
    /// manager is framework-independent.
    pub scroll_to_header_id: Option<String>,
    /// Pending search jump target query and match index. The center panel scrolls
    /// to the requested occurrence of this query within the document,
    /// then clears it.
    pub scroll_to_search: Option<SearchJump>,
    /// Pending task checkbox toggles queued by `render_markdown`.
    /// Drained and applied to `current_markdown` after each frame.
    pub pending_task_toggles: Vec<(usize, bool)>,
    /// Cached tab strip to avoid per-frame rebuild.
    tab_strip_cache: TabStripCache,
    /// Pre-computed heading IDs with duplicate disambiguation.
    /// Keyed by a hash of the markdown content. Held behind [`Arc`] so the
    /// centre panel can take a per-frame [`Arc::clone`] instead of copying.
    heading_ids_cache: Option<(u64, Arc<Vec<String>>)>,
    /// Cached [`toc`](Self::toc) snapshot behind [`Arc`], keyed by a hash of the
    /// ToC entries, so the right panel can take a per-frame [`Arc::clone`].
    toc_cache: Option<(u64, Arc<Vec<ToCEntry>>)>,
}

/// Computes a fast non-cryptographic hash of a markdown string for drift checks.
fn hash_markdown(markdown: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    markdown.len().hash(&mut hasher);
    markdown.hash(&mut hasher);
    hasher.finish()
}

impl Tabs {
    pub fn new() -> Self {
        Self {
            loaded_path: None,
            current_yaml: None,
            current_markdown: String::new(),
            document: None,
            doc_revision: 0,
            synced_markdown_hash: None,
            tabs: Vec::new(),
            tabs_set: HashSet::new(),
            toc: Vec::new(),
            scroll_to_header_id: None,
            scroll_to_search: None,
            pending_task_toggles: Vec::new(),
            tab_strip_cache: TabStripCache::default(),
            heading_ids_cache: None,
            toc_cache: None,
        }
    }

    /// Returns the active parsed [`Document`] when one is synced with
    /// [`Self::current_markdown`].
    #[must_use]
    pub fn current_document(&self) -> Option<&Arc<Document>> {
        let doc = self.document.as_ref()?;
        if let Some(synced_hash) = self.synced_markdown_hash
            && hash_markdown(&self.current_markdown) != synced_hash
        {
            return None;
        }
        Some(doc)
    }

    /// Returns the monotonic revision counter for the active document, or
    /// `None` when no document, markdown body, or loaded path is present.
    #[must_use]
    pub fn current_doc_revision(&self) -> Option<u64> {
        if self.document.is_some()
            || !self.current_markdown.is_empty()
            || self.loaded_path.is_some()
        {
            Some(self.doc_revision)
        } else {
            None
        }
    }

    /// Returns the monotonic revision counter even when empty.
    #[must_use]
    pub fn doc_revision(&self) -> u64 {
        self.doc_revision
    }

    /// Installs a parsed [`Document`] as the active document, keeping
    /// [`Self::current_markdown`] and [`Self::current_yaml`] in sync and
    /// advancing [`Self::doc_revision`] unless the exact same `Arc` and
    /// document revision are already installed.
    pub fn set_current_document(&mut self, doc: Arc<Document>) {
        if let Some(existing) = self.document.as_ref()
            && Arc::ptr_eq(existing, &doc)
            && existing.revision() == doc.revision()
            && self.synced_markdown_hash == Some(hash_markdown(&self.current_markdown))
        {
            return;
        }

        self.current_yaml = doc.yaml().cloned();
        let body = doc.body().to_owned();
        let body_hash = hash_markdown(&body);
        self.current_markdown = body;
        self.document = Some(doc);
        self.synced_markdown_hash = Some(body_hash);
        self.doc_revision = self.doc_revision.wrapping_add(1).max(1);
        self.invalidate_heading_ids_cache();
    }

    /// Replaces [`Self::current_markdown`] while keeping the monotonic
    /// [`Self::doc_revision`] and cached [`Document`] in sync for callers that
    /// have not yet migrated to [`Self::set_current_document`].
    ///
    /// Preserves any existing [`Self::current_yaml`] value.
    pub fn set_current_markdown(&mut self, markdown: String) {
        if self.current_markdown == markdown && self.document.is_some() {
            return;
        }
        let body_hash = hash_markdown(&markdown);
        self.document = if markdown.is_empty() {
            None
        } else {
            Some(Arc::new(Document::new(markdown.clone())))
        };
        self.current_markdown = markdown;
        self.synced_markdown_hash = (!self.current_markdown.is_empty()).then_some(body_hash);
        self.doc_revision = self.doc_revision.wrapping_add(1).max(1);
        self.invalidate_heading_ids_cache();
    }

    /// Clears the cached [`Document`] and bumps [`Self::doc_revision`] if
    /// [`Self::current_markdown`] was mutated directly bypassing
    /// [`Self::set_current_document`] / [`Self::set_current_markdown`].
    pub fn sync_document_if_stale(&mut self) {
        if let Some(synced_hash) = self.synced_markdown_hash
            && hash_markdown(&self.current_markdown) != synced_hash
        {
            self.document = None;
            self.synced_markdown_hash = None;
            self.doc_revision = self.doc_revision.wrapping_add(1).max(1);
            self.invalidate_heading_ids_cache();
        }
    }

    /// Opens the tab for `path` unless it is already open.
    ///
    /// `tabs_set` is the change detector, and mutations may push into
    /// [`Tabs::tabs`](Self::tabs) directly without touching it, so a `path`
    /// **already present in [`Tabs::tabs`](Self::tabs) is treated as open
    /// even when the shadow set has drifted** — the vector is the authority
    /// and the set is healed from it. Without that healing, a `CloseTab`
    /// mutation that left the path in the set (but not the vector) would
    /// silently block every subsequent re-open of the same file.
    ///
    /// Purity: pure — mutates only this manager.
    pub fn open_tab(&mut self, path: PathBuf) {
        if self.tabs.contains(&path) {
            self.tabs_set.insert(path);
            return;
        }
        self.tabs_set.insert(path.clone());
        self.tabs.push(path);
        self.invalidate_tab_strip_cache();
    }

    /// Closes the tab for `path`. The vector is the authority — a path
    /// open in [`Tabs::tabs`](Self::tabs) is removed even if the shadow set
    /// has drifted, and the cache is invalidated only when something
    /// changed.
    pub fn close_tab(&mut self, path: &PathBuf) {
        self.tabs_set.remove(path);
        let len_before = self.tabs.len();
        self.tabs.retain(|p| p != path);
        if self.tabs.len() != len_before {
            self.invalidate_tab_strip_cache();
        }
    }

    /// Closes the tab at `index` (the order in [`Tabs::tabs`]), returning
    /// the closed path, or `None` when the index is out of range. Keeps the
    /// shadow set in sync (UI-049: `CloseTab`).
    #[must_use]
    pub fn close_tab_at(&mut self, index: usize) -> Option<PathBuf> {
        if index >= self.tabs.len() {
            return None;
        }
        let closed = self.tabs.remove(index);
        self.tabs_set.remove(&closed);
        self.invalidate_tab_strip_cache();
        Some(closed)
    }

    /// Closes the tab at `index`'s left, or `None` — every other tab
    /// (UI-049: `CloseOtherTabs`), keeping the set in sync.
    #[must_use]
    pub fn keep_only(&mut self, index: usize) -> Option<PathBuf> {
        let keep = self.tabs.get(index)?.clone();
        self.tabs.clear();
        self.tabs_set.clear();
        self.tabs.push(keep.clone());
        self.tabs_set.insert(keep.clone());
        self.invalidate_tab_strip_cache();
        Some(keep)
    }

    /// Closes every one of `paths` that is open, returning whether any tab
    /// was removed. Keeps the set in sync (UI-049: the file-removal
    /// close-out in `AppOrchestrator::close_tabs_for_removed_files`).
    pub fn close_tabs(&mut self, paths: &[PathBuf]) -> bool {
        let mut closed_any = false;
        for path in paths {
            self.tabs_set.remove(path);
            let len_before = self.tabs.len();
            self.tabs.retain(|p| p != path);
            closed_any |= self.tabs.len() != len_before;
        }
        if closed_any {
            self.invalidate_tab_strip_cache();
        }
        closed_any
    }

    /// Closes every tab (UI-049: `CloseAllTabs`), keeping the set in sync.
    pub fn close_all(&mut self) {
        if self.tabs.is_empty() && self.tabs_set.is_empty() {
            return;
        }
        self.tabs.clear();
        self.tabs_set.clear();
        self.invalidate_tab_strip_cache();
    }

    /// Invalidate the tab strip cache so it rebuilds on next frame.
    fn invalidate_tab_strip_cache(&mut self) {
        self.tab_strip_cache.valid = false;
    }

    /// Hash of the current tab paths (cheap change detector).
    fn tabs_hash(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.tabs.len().hash(&mut hasher);
        for tab in &self.tabs {
            tab.hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Returns the cached `(paths, titles)` tab-strip snapshot, rebuilding it
    /// only when the tab set changed.
    ///
    /// The returned [`Arc`]s are cheap to clone, so the centre panel takes them
    /// once per frame instead of cloning both vectors (RUST-023).
    pub fn tab_strip(&mut self) -> (Arc<Vec<PathBuf>>, Arc<Vec<String>>) {
        let tabs_hash = self.tabs_hash();
        if !self.tab_strip_cache.valid || self.tab_strip_cache.tabs_hash != tabs_hash {
            let titles: Vec<String> = self
                .tabs
                .iter()
                .map(|p| {
                    p.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            self.tab_strip_cache.tabs_hash = tabs_hash;
            self.tab_strip_cache.paths = Arc::new(self.tabs.clone());
            self.tab_strip_cache.titles = Arc::new(titles);
            self.tab_strip_cache.valid = true;
        }
        (
            Arc::clone(&self.tab_strip_cache.paths),
            Arc::clone(&self.tab_strip_cache.titles),
        )
    }

    /// Invalidate the heading IDs cache so it rebuilds on next frame.
    pub fn invalidate_heading_ids_cache(&mut self) {
        self.heading_ids_cache = None;
    }

    /// Get or build the cached tab titles.
    pub fn tab_titles(&mut self) -> &[String] {
        let _ = self.tab_strip();
        self.tab_strip_cache.titles.as_slice()
    }

    /// Get or compute heading IDs for the current markdown content, as a
    /// cheap-to-clone [`Arc`] handle.
    ///
    /// Returns a vector of stable heading IDs (with duplicate disambiguation).
    /// The centre panel uses this handle to pass the ids to the renderer
    /// without copying the vector every frame.
    pub fn heading_ids_arc(&mut self) -> Arc<Vec<String>> {
        let content_hash = hash_markdown(&self.current_markdown);

        // Check if cached version is valid
        let cache_valid = matches!(&self.heading_ids_cache, Some((cached_hash, _)) if *cached_hash == content_hash);

        if !cache_valid {
            // Build heading IDs with duplicate disambiguation (same logic as render_markdown).
            use std::collections::HashMap;
            let mut heading_seen: HashMap<String, usize> = HashMap::new();
            let mut heading_ids = Vec::new();

            // Reuse pre-parsed events from `self.document` when synced to avoid re-parsing.
            let parsed_fallback;
            let events = if let Some(doc) = self.current_document() {
                doc.events()
            } else {
                parsed_fallback = crate::markdown::parse_markdown_to_events(&self.current_markdown);
                parsed_fallback.as_slice()
            };
            for event in events {
                if let crate::markdown::RenderEvent::Heading { level: _, elems } = event {
                    let text = crate::markdown::heading_plain_text(elems);
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let occurrence = heading_seen.entry(trimmed.to_string()).or_insert(0);
                    let id = if *occurrence == 0 {
                        trimmed.to_string()
                    } else {
                        format!("{}#{}", trimmed, *occurrence)
                    };
                    *occurrence += 1;
                    heading_ids.push(id);
                }
            }

            self.heading_ids_cache = Some((content_hash, Arc::new(heading_ids)));
        }

        Arc::clone(&self.heading_ids_cache.as_ref().unwrap().1)
    }

    /// Get or compute heading IDs for the current markdown content.
    /// Returns a slice of stable heading IDs (with duplicate disambiguation).
    pub fn heading_ids(&mut self) -> &[String] {
        let _ = self.heading_ids_arc();
        self.heading_ids_cache
            .as_ref()
            .map(|(_, ids)| ids.as_slice())
            .unwrap_or(&[])
    }

    /// Get or compute the ToC snapshot as a cheap-to-clone [`Arc`] handle.
    ///
    /// Keyed by a hash of the entries so a change to `toc` (including direct
    /// field writes) is picked up without an explicit invalidation hook.
    pub fn toc_arc(&mut self) -> Arc<Vec<ToCEntry>> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.toc.len().hash(&mut hasher);
        for entry in &self.toc {
            entry.id.hash(&mut hasher);
            entry.title.hash(&mut hasher);
            entry.level.hash(&mut hasher);
        }
        let toc_hash = hasher.finish();

        if self.toc_cache.as_ref().map(|(h, _)| *h) != Some(toc_hash) {
            self.toc_cache = Some((toc_hash, Arc::new(self.toc.clone())));
        }
        Arc::clone(&self.toc_cache.as_ref().unwrap().1)
    }

    pub fn has_tabs(&self) -> bool {
        !self.tabs.is_empty()
    }

    pub fn clear_content(&mut self) {
        let had_content = self.loaded_path.is_some()
            || self.document.is_some()
            || !self.current_markdown.is_empty();
        self.loaded_path = None;
        self.current_yaml = None;
        self.current_markdown = String::new();
        self.document = None;
        self.synced_markdown_hash = None;
        if had_content {
            self.doc_revision = self.doc_revision.wrapping_add(1).max(1);
        }
        self.toc.clear();
        self.scroll_to_header_id = None;
        self.scroll_to_search = None;
        self.heading_ids_cache = None;
    }
}

impl Default for Tabs {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "tabs_tests.rs"]
mod tests;
