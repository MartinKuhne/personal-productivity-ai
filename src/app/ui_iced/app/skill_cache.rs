//! Cached read-only listings of the Skills/Folder and Skills/Note directories.

use std::path::{Path, PathBuf};

use crate::config::{AppConfig, SkillFile};
use crate::ui::app::FastMdApp;
/// Cached read-only listings of the `Skills/Folder` and `Skills/Note`
/// directories so unrelated UI updates do not call `std::fs::read_dir` on the
/// UI thread.
#[derive(Debug, Default)]
pub struct SkillListingCache {
    folder_dir: Option<PathBuf>,
    note_dir: Option<PathBuf>,
    folder_skills: Vec<SkillFile>,
    note_skills: Vec<SkillFile>,
    dirty: bool,
    rebuilds: u64,
}

impl SkillListingCache {
    /// Returns the cached `(folder_skills, note_skills)` listings, re-reading
    /// disk only when invalidated or when either resolved directory path
    /// changed.
    pub fn resolve(&mut self, app: &FastMdApp) -> (&[SkillFile], &[SkillFile]) {
        let folder_dir = crate::ui_iced::panels::left::folder_skill_dir(app);
        let note_dir = crate::ui_iced::panels::left::note_skill_dir(app);
        if !self.dirty
            && self.folder_dir.as_ref() == Some(&folder_dir)
            && self.note_dir.as_ref() == Some(&note_dir)
        {
            return (&self.folder_skills, &self.note_skills);
        }

        self.folder_skills = AppConfig::list_skill_files_in(&folder_dir);
        self.note_skills = AppConfig::list_skill_files_in(&note_dir);
        self.folder_dir = Some(folder_dir);
        self.note_dir = Some(note_dir);
        self.dirty = false;
        self.rebuilds += 1;
        (&self.folder_skills, &self.note_skills)
    }

    /// Marks the cached skill listings stale so the next rebuild re-reads disk.
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    /// Marks the cached listings stale when `path` overlaps either cached skill
    /// directory (either inside it or an ancestor of it).
    pub fn invalidate_if_affects(&mut self, path: &Path) {
        let affects = |dir: &Path| path.starts_with(dir) || dir.starts_with(path);
        if self.folder_dir.as_deref().is_some_and(affects)
            || self.note_dir.as_deref().is_some_and(affects)
        {
            self.dirty = true;
        }
    }

    /// Number of times this cache has read the skill directories from disk.
    #[must_use]
    pub fn rebuild_count(&self) -> u64 {
        self.rebuilds
    }
}
