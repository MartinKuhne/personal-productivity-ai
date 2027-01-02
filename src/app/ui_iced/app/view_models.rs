//! Snapshot view-models consumed by the iced panels and floating dialogs.

use crate::config::SkillFile;
use crate::ui::app::FastMdApp;
use crate::ui_iced::about::AboutViewModel;
use crate::ui_iced::agent::panel_state::{AgentPanelViewModel, AgentTranscriptCache};
use crate::ui_iced::agent_debug::{AgentDebugViewModel, AgentDebugWindowState};
use crate::ui_iced::ask_questions_dialog::AskQuestionsViewModel;
use crate::ui_iced::attributions::AttributionsViewModel;
use crate::ui_iced::batch_dialog::{BatchDialogViewModel, BatchRunStatus};
use crate::ui_iced::find_dialog::FindDialogViewModel;
use crate::ui_iced::logs::{BackgroundLogsCache, BackgroundLogsViewModel};
use crate::ui_iced::options_dialog::OptionsDialogViewModel;
use crate::ui_iced::panels::center::CenterPanelViewModel;
use crate::ui_iced::panels::left::LeftPanelViewModel;
use crate::ui_iced::panels::top::TopBarViewModel;
use crate::ui_iced::tools_dialog::ToolsDialogViewModel;

use super::overlay_state::OverlayState;
use super::skill_cache::SkillListingCache;
/// Every panel and dialog view-model the iced view renders.
///
/// The view holds no state of its own: each field is a snapshot the reducer
/// rebuilt after the last mutation, which is what lets
/// [`crate::ui_iced::view::view`] borrow them (see
/// [`crate::ui_iced::app::AppState::rebuild_view_models`] for why they cannot be built there).
#[derive(Debug)]
pub struct ViewModels {
    /// Top toolbar.
    pub top: TopBarViewModel,
    /// Left file-tree / search panel.
    pub left: LeftPanelViewModel,
    /// Center tab strip and document viewer.
    pub center: CenterPanelViewModel,
    /// Right-pane agent dialog panel.
    pub agent: AgentPanelViewModel,
    /// Background-process log viewer.
    pub logs: BackgroundLogsViewModel,
    /// Agent debug window.
    pub debug: AgentDebugViewModel,
    /// Tools dialog card.
    pub tools: ToolsDialogViewModel,
    /// Options dialog card.
    pub options: OptionsDialogViewModel,
    /// Batch prompt dialog card.
    pub batch: BatchDialogViewModel,
    /// Interactive `ask_questions` modal card.
    pub ask_questions: AskQuestionsViewModel,
    /// About card.
    pub about: AboutViewModel,
    /// Third-party attributions card.
    pub attributions: AttributionsViewModel,
    /// In-document find overlay (Ctrl+F).
    pub find: FindDialogViewModel,
}

impl ViewModels {
    /// Snapshots every view-model off `app`, merging in the reducer-held state
    /// that the individual `from_app` constructors cannot see.
    ///
    /// Five merges are required because each underlying `from_app` reports a
    /// default where the iced reducer owns the real value:
    ///
    /// * the left panel's search fields come from [`crate::ui_iced::search::SearchViewModel`], because
    ///   `LeftPanelViewModel::from_app` reads the domain `TreeSearch`, which
    ///   stays empty in this build;
    /// * the left panel's `multi_select` comes from
    ///   [`OverlayState::modifiers`], because `LeftPanelViewModel::from_app`
    ///   has no modifier input and reports `false` (UI-022);
    /// * the left panel's `hovered_row` comes from
    ///   [`OverlayState::hovered_tree_row`], because the pointer crossing is
    ///   reported by the row's `mouse_area` into the reducer and
    ///   `LeftPanelViewModel::from_app` has no pointer input (INT-10);
    /// * the agent panel's disclosure comes from
    ///   [`OverlayState::thinking_expanded`], because
    ///   `AgentPanelViewModel::from_app` hardcodes `true`;
    /// * the debug window's expanded rows come from [`AgentDebugWindowState`],
    ///   because `AgentDebugViewModel::from_app` returns an empty set.
    ///
    /// Side effects: everything a closed window or unchanged buffer would need
    /// is skipped so a workspace scan or pointer burst cannot starve the UI
    /// thread:
    ///
    /// * the Typst PATH probe is memoised process-wide
    ///   (`fastmd_pdf::find_typst_binary`);
    /// * the folder- and note-skill listings are read once per uncached rebuild
    ///   (shared across the left panel and tab strip); [`Self::from_app_cached`]
    ///   additionally memoises them in [`SkillListingCache`] until config or
    ///   relevant filesystem events invalidate them;
    /// * the Tools registry deep clone is built only while that dialog is open;
    /// * the debug window's per-entry deep clone + JSON pretty-print is skipped
    ///   while it is closed ([`AgentDebugViewModel::closed`]);
    /// * the background-log ring buffer is not cloned while the viewer is
    ///   closed ([`BackgroundLogsViewModel::closed`]) — which also stops the
    ///   UI contending that mutex with the worker thread that fills it;
    /// * [`Self::from_app_cached`] reuses [`AgentTranscriptCache`] so the agent
    ///   transcript is only re-parsed when its content changes.
    ///
    /// [`AgentDebugViewModel::closed`]: crate::ui_iced::agent_debug::AgentDebugViewModel::closed
    /// [`BackgroundLogsViewModel::closed`]: crate::ui_iced::logs::BackgroundLogsViewModel::closed
    #[must_use]
    pub fn from_app(app: &FastMdApp, overlay: &OverlayState) -> Self {
        let folder_skills = crate::ui_iced::panels::left::folder_skill_files(app);
        let note_skills = crate::ui_iced::panels::left::note_skill_files(app);
        let turns = crate::ui_iced::agent::panel_state::share_turns(
            crate::ui_iced::agent::panel_state::turns_from_content(
                &app.orchestrator.agent_transcript.content,
            ),
        );
        let mut scratch_debug = overlay.debug.clone();
        let mut scratch_logs = BackgroundLogsCache::default();
        let mut scratch_find = crate::ui::find_dialog::FindMatchCache::default();
        Self::build(
            app,
            overlay,
            &mut scratch_debug,
            &mut scratch_logs,
            &mut scratch_find,
            folder_skills,
            note_skills,
            turns,
        )
    }

    /// Snapshots every view-model off `app`, reusing `skill_cache`,
    /// `transcript_cache`, and `logs_cache` to avoid filesystem scans,
    /// transcript re-parsing, deep clones, and closed-Logs mutex locking.
    #[must_use]
    pub fn from_app_cached(
        app: &FastMdApp,
        overlay: &mut OverlayState,
        skill_cache: &mut SkillListingCache,
        transcript_cache: &mut AgentTranscriptCache,
        logs_cache: &mut BackgroundLogsCache,
    ) -> Self {
        let mut scratch_find = crate::ui::find_dialog::FindMatchCache::default();
        Self::from_app_cached_with_find(
            app,
            overlay,
            skill_cache,
            transcript_cache,
            logs_cache,
            &mut scratch_find,
        )
    }

    /// Like [`Self::from_app_cached`], also reusing a caller-owned
    /// [`FindMatchCache`](crate::ui::find_dialog::FindMatchCache).
    #[must_use]
    pub fn from_app_cached_with_find(
        app: &FastMdApp,
        overlay: &mut OverlayState,
        skill_cache: &mut SkillListingCache,
        transcript_cache: &mut AgentTranscriptCache,
        logs_cache: &mut BackgroundLogsCache,
        find_cache: &mut crate::ui::find_dialog::FindMatchCache,
    ) -> Self {
        let (folder_skills, note_skills) = skill_cache.resolve(app);
        let folder_skills = folder_skills.to_vec();
        let note_skills = note_skills.to_vec();
        let turns = transcript_cache.get_or_parse_with_revision(
            app.orchestrator.agent_transcript.content_revision,
            &app.orchestrator.agent_transcript.content,
        );
        let mut debug = std::mem::take(&mut overlay.debug);
        let models = Self::build(
            app,
            overlay,
            &mut debug,
            logs_cache,
            find_cache,
            folder_skills,
            note_skills,
            turns,
        );
        overlay.debug = debug;
        models
    }

    /// Shared view-model assembly given pre-resolved skill listings and parsed
    /// transcript turns.
    #[allow(clippy::too_many_arguments)]
    fn build(
        app: &FastMdApp,
        overlay: &OverlayState,
        debug_state: &mut AgentDebugWindowState,
        logs_cache: &mut BackgroundLogsCache,
        find_cache: &mut crate::ui::find_dialog::FindMatchCache,
        folder_skills: Vec<SkillFile>,
        note_skills: Vec<SkillFile>,
        turns: std::sync::Arc<Vec<crate::ui_iced::agent::panel_state::TranscriptTurn>>,
    ) -> Self {
        let (_pdf_rev, pdf_backed) = app.orchestrator.pdf_backing_tracker.snapshot();
        let mut left = LeftPanelViewModel::from_app_with_skills_and_pdf_backed(
            app,
            folder_skills,
            note_skills.clone(),
            pdf_backed,
        );
        left.set_query(overlay.search.query());
        left.is_searching = overlay.search.is_filtering();
        left.results = overlay.search.results_arc();
        left.tree_scroll = overlay.tree_scroll;
        left.search_scroll = overlay.search_scroll;
        // UI-022: `from_app` has no modifier input and defaults the field
        // to `false`; the tracked keyboard state lives on the overlay, so
        // the override happens here alongside the other search merges.
        left.multi_select = overlay.modifiers.shift();
        left.hovered_row = overlay.hovered_tree_row.clone();

        let center = CenterPanelViewModel::from_app_with_note_skills(app, note_skills);

        let agent = AgentPanelViewModel::from_app_with_turns(app, turns)
            .with_thinking_expanded(overlay.thinking_expanded);

        let debug = AgentDebugViewModel::from_app_cached(app, debug_state, overlay.debug_scroll);

        let batch = if overlay.batch.is_open() {
            overlay.batch.model().clone()
        } else {
            BatchDialogViewModel::cached_empty().clone()
        }
        .with_status(batch_run_status(&app.orchestrator.dialogs));

        // The tools snapshot deep-clones the whole tool-group registry plus
        // per-tool auth facts and char counts. It is only rendered while the
        // dialog is open, so building it every message is pure waste during
        // a workspace scan.
        let tools = if overlay.tools.is_open() {
            ToolsDialogViewModel::from_app(app)
        } else {
            ToolsDialogViewModel::empty()
        };

        let options = if overlay.options.is_open() {
            OptionsDialogViewModel::from_state(&overlay.options)
        } else {
            OptionsDialogViewModel::cached_empty().clone()
        };

        let ask_questions = if overlay.ask_questions.is_open() {
            AskQuestionsViewModel::from_state(&overlay.ask_questions)
        } else {
            AskQuestionsViewModel::empty()
        };

        let logs_visible = logs_cache.is_visible(&app.orchestrator.background_manager);

        Self {
            top: TopBarViewModel::from_app_with_logs_visible(app, logs_visible),
            left,
            center,
            agent,
            logs: logs_cache.resolve(&app.orchestrator.background_manager, overlay.logs_scroll),
            debug,
            tools,
            options,
            batch,
            ask_questions,
            about: AboutViewModel::shared_from_build().clone(),
            attributions: AttributionsViewModel::from_catalog(),
            find: FindDialogViewModel::from_app_cached(app, overlay.modifiers.shift(), find_cache),
        }
    }
}

/// Projects the [`crate::ui::Dialogs`] batch-run fields onto the
/// [`BatchRunStatus`] the card renders.
///
/// [RUST-020]: pure — reads the handle's liveness, mutates nothing.
#[must_use]
pub(super) fn batch_run_status(dialogs: &crate::ui::Dialogs) -> BatchRunStatus {
    use std::sync::atomic::Ordering;

    BatchRunStatus {
        has_handle: dialogs.batch_handle.is_some(),
        finished: dialogs
            .batch_handle
            .as_ref()
            .is_some_and(|handle| handle.thread.is_finished()),
        cancel_requested: dialogs
            .batch_cancel_flag
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed)),
    }
}
