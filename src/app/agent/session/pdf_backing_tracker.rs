//! PDF-backing tracker — maintains the set of Markdown files that have a
//! same-stem `.pdf` sibling, built from bus events on the UI thread and
//! shared read-only with tool executors.
//!
//! The tracker stores the set in an `Arc<RwLock<HashSet>>` so it can be
//! cheaply cloned and shared across threads. The UI thread drains
//! `FileChanged` bus events and updates the set via `process_discovered` /
//! `process_removed`. Tool executors read the set via `is_pdf_backed`
//! under a read lock.
//!
//! Spec: REQ-450 — PDF derivation (PDF-backed rendering / write blocking).
//!
//! **Home:** this type lives in `crate::app::session` so that
//! the LLM agent and the application orchestrator can share it
//! without either having to reach into the file-watcher plumbing
//! (`crate::app::watcher`) directly. The old path still
//! re-exports this module for backwards compatibility.
//!
//! Unit tests live in the sibling `pdf_backing_tracker_tests.rs` sidecar.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// Normalized `(parent_dir, lowercase_stem)` key pairing `.md` and `.pdf`
/// sibling paths without hitting the filesystem.
fn stem_key(path: &Path) -> Option<(PathBuf, String)> {
    let parent = path.parent()?.to_path_buf();
    let stem = path.file_stem()?.to_string_lossy().to_lowercase();
    Some((parent, stem))
}

/// Internal state protected by a single `RwLock` so the revision and cached
/// `Arc<HashSet<PathBuf>>` snapshot stay consistent across threads.
#[derive(Default)]
struct TrackerState {
    pdf_backed_md: HashSet<PathBuf>,
    known_md: HashMap<(PathBuf, String), HashSet<PathBuf>>,
    known_pdf: HashSet<(PathBuf, String)>,
    revision: u64,
    snapshot: Arc<HashSet<PathBuf>>,
}

impl TrackerState {
    /// Marks `path` as PDF-backed and returns `true` if newly inserted.
    fn insert_backed(&mut self, path: PathBuf) -> bool {
        self.pdf_backed_md.insert(path)
    }

    /// Rebuilds the cached snapshot and advances `revision` when membership
    /// changed.
    fn bump_snapshot(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.snapshot = Arc::new(self.pdf_backed_md.clone());
    }
}

/// Tracks which Markdown files have a same-stem `.pdf` sibling.
///
/// The tracker owns the set of PDF-backed paths in an `Arc<RwLock>`.
/// The UI thread calls `process_discovered_from_events` / `process_removed` to
/// update the set without filesystem `stat()` calls. Tool executors call
/// `is_pdf_backed` to check membership under a read lock, and view-models read
/// the cached snapshot via [`Self::snapshot`].
#[derive(Clone)]
pub struct PdfBackingTracker {
    state: Arc<RwLock<TrackerState>>,
}

impl PdfBackingTracker {
    /// Create a new empty tracker.
    pub fn new() -> Self {
        Self {
            state: Arc::new(RwLock::new(TrackerState::default())),
        }
    }

    /// Process `[FileChanged][Added]` paths using filesystem existence checks
    /// for `.pdf` siblings.
    ///
    /// Prefer [`Self::process_discovered_from_events`] on the UI thread to
    /// avoid per-file `stat()` calls. Returns `true` if any PDF-backing
    /// membership changed.
    pub fn process_discovered(&self, paths: &[PathBuf]) -> bool {
        let mut changed = false;
        let mut state = self.state.write().unwrap();
        for p in paths {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")) {
                if let Some(key) = stem_key(p) {
                    state.known_md.entry(key).or_default().insert(p.clone());
                }
                if p.with_extension("pdf").exists() && state.insert_backed(p.clone()) {
                    changed = true;
                }
            } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
                && let Some(key) = stem_key(p)
                && state.known_pdf.insert(key.clone())
                && let Some(md_paths) = state.known_md.get(&key).cloned()
            {
                for md in md_paths {
                    if state.insert_backed(md) {
                        changed = true;
                    }
                }
            }
        }
        if changed {
            state.bump_snapshot();
        }
        changed
    }

    /// Process `[FileChanged][Added]` paths **purely from event data** with
    /// zero filesystem `stat()` calls ([FMD-060], [FMD-061]).
    ///
    /// Tracks discovered `.md` and `.pdf` paths by normalized `(parent, stem)`
    /// regardless of arrival order: when both siblings have been announced,
    /// the `.md` path becomes PDF-backed and [`Self::snapshot`] advances.
    /// Returns `true` if any PDF-backing membership changed.
    pub fn process_discovered_from_events(&self, paths: &[PathBuf]) -> bool {
        let mut changed = false;
        let mut state = self.state.write().unwrap();
        for p in paths {
            let Some(ext) = p.extension() else {
                continue;
            };
            if ext.eq_ignore_ascii_case("md") {
                if let Some(key) = stem_key(p) {
                    let has_pdf = state.known_pdf.contains(&key);
                    state.known_md.entry(key).or_default().insert(p.clone());
                    if has_pdf && state.insert_backed(p.clone()) {
                        changed = true;
                    }
                }
            } else if ext.eq_ignore_ascii_case("pdf")
                && let Some(key) = stem_key(p)
            {
                state.known_pdf.insert(key.clone());
                if let Some(md_paths) = state.known_md.get(&key).cloned() {
                    for md in md_paths {
                        if state.insert_backed(md) {
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed {
            state.bump_snapshot();
        }
        changed
    }

    /// Process `[FileChanged][Deleted]` paths.
    ///
    /// Call on the UI thread after draining the bus for `Removed` events.
    pub fn process_removed(&self, paths: &[PathBuf]) -> bool {
        let mut changed = false;
        let mut state = self.state.write().unwrap();
        for p in paths {
            if let Some(ext) = p.extension() {
                if ext.eq_ignore_ascii_case("md") {
                    if let Some(key) = stem_key(p)
                        && let Some(set) = state.known_md.get_mut(&key)
                    {
                        set.remove(p);
                        if set.is_empty() {
                            state.known_md.remove(&key);
                        }
                    }
                } else if ext.eq_ignore_ascii_case("pdf")
                    && let Some(key) = stem_key(p)
                {
                    state.known_pdf.remove(&key);
                    if let Some(md_paths) = state.known_md.get(&key).cloned() {
                        for md in md_paths {
                            if state.pdf_backed_md.remove(&md) {
                                changed = true;
                            }
                        }
                    }
                }
            }
            if state.pdf_backed_md.remove(p) {
                changed = true;
            }
        }
        if changed {
            state.bump_snapshot();
        }
        changed
    }

    /// Returns the revision-cached `(revision, Arc<HashSet<PathBuf>>)` snapshot
    /// of currently PDF-backed Markdown paths in O(1).
    #[must_use]
    pub fn snapshot(&self) -> (u64, Arc<HashSet<PathBuf>>) {
        let state = self.state.read().unwrap();
        (state.revision, Arc::clone(&state.snapshot))
    }

    /// Check whether the given path is a Markdown file with a PDF sibling.
    ///
    /// Returns `false` for non-`.md` files and paths not yet discovered
    /// (the tracker only tracks files that have appeared on the bus).
    pub fn is_pdf_backed(&self, path: &Path) -> bool {
        let state = self.state.read().unwrap();
        state.pdf_backed_md.contains(path)
    }

    /// Number of tracked PDF-backed Markdown files.
    pub fn len(&self) -> usize {
        let state = self.state.read().unwrap();
        state.pdf_backed_md.len()
    }

    /// Check whether the tracker has no entries.
    pub fn is_empty(&self) -> bool {
        let state = self.state.read().unwrap();
        state.pdf_backed_md.is_empty()
    }
}

impl Default for PdfBackingTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::agent::tools::policy::ToolCallPolicy for PdfBackingTracker {
    fn check_write_allowed(&self, path: &std::path::Path) -> Result<(), String> {
        if self.is_pdf_backed(path) {
            Err(crate::ui::strings::PDF_BACKED_ERROR.to_string())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "pdf_backing_tracker_tests.rs"]
mod tests;
