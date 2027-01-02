//! Iced application state wrapper, dirty-model tracking, and incremental view-model flushing.

use std::path::PathBuf;
use std::sync::Arc;

use iced::widget::pane_grid;
use iced::{Point, Rectangle, Size};

use crate::ui::app::FastMdApp;
use crate::ui::strings;
use crate::ui_iced::about::AboutViewModel;
use crate::ui_iced::agent::panel_state::{AgentPanelViewModel, AgentTranscriptCache};
use crate::ui_iced::agent_debug::AgentDebugViewModel;
use crate::ui_iced::ask_questions_dialog::AskQuestionsViewModel;
use crate::ui_iced::attributions::AttributionsViewModel;
use crate::ui_iced::batch_dialog::BatchDialogViewModel;
use crate::ui_iced::context_menu;
use crate::ui_iced::find_dialog::FindDialogViewModel;
use crate::ui_iced::layout;
use crate::ui_iced::logs::BackgroundLogsCache;
use crate::ui_iced::options_dialog::OptionsDialogViewModel;
use crate::ui_iced::os_shell::OsShell;
use crate::ui_iced::panels::center::CenterPanelViewModel;
use crate::ui_iced::panels::left::LeftPanelViewModel;
use crate::ui_iced::panels::top::TopBarViewModel;
use crate::ui_iced::persisted::{self, UiStateGeometryStorage, UiStateStorage};
use crate::ui_iced::subscription::BusReceivers;
use crate::ui_iced::tools_dialog::ToolsDialogViewModel;

use super::overlay_state::{
    OverlayLayer, OverlayState, SURFACE_ID_AGENT_DEBUG, SURFACE_ID_LOGS, mounted_layers,
    sync_one_movable_host,
};
use super::skill_cache::SkillListingCache;
use super::view_models::{ViewModels, batch_run_status};
/// Bitflags describing which [`ViewModels`] slices and derived caches need
/// refreshing at the end of an `update()` call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirtyModels(u16);

impl DirtyModels {
    /// No view-models or caches need rebuilding.
    pub const NONE: Self = Self(0);
    /// Top toolbar snapshot.
    pub const TOP: Self = Self(1 << 0);
    /// Left file-tree / search panel snapshot.
    pub const LEFT: Self = Self(1 << 1);
    /// Center tab strip and viewer shell snapshot.
    pub const CENTER: Self = Self(1 << 2);
    /// Right-pane agent dialog panel snapshot.
    pub const AGENT: Self = Self(1 << 3);
    /// Background-operations log viewer snapshot.
    pub const LOGS: Self = Self(1 << 4);
    /// Agent debug inspector snapshot.
    pub const DEBUG: Self = Self(1 << 5);
    /// Tools dialog snapshot.
    pub const TOOLS: Self = Self(1 << 6);
    /// Options dialog snapshot.
    pub const OPTIONS: Self = Self(1 << 7);
    /// Batch prompt dialog snapshot.
    pub const BATCH: Self = Self(1 << 8);
    /// Interactive `ask_questions` modal snapshot.
    pub const ASK_QUESTIONS: Self = Self(1 << 9);
    /// About / attributions snapshot.
    pub const ABOUT: Self = Self(1 << 10);
    /// In-document find overlay snapshot.
    pub const FIND: Self = Self(1 << 11);
    /// Parsed & FTWA-solved `DocumentRenderCache`.
    pub const DOCUMENT: Self = Self(1 << 12);
    /// Overlay geometry sync (`hamburger_rects`, `context_rects`, movable hosts).
    pub const OVERLAY: Self = Self(1 << 13);
    /// Every view-model slice, document cache, and overlay sync flag.
    pub const ALL: Self = Self((1 << 14) - 1);

    /// Inserts all bits in `other` into `self`.
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Returns `true` when any bit in `other` is set in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    /// Returns `true` when no bits are set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns the union of `self` and `other`.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Clears all dirty bits.
    pub fn clear(&mut self) {
        self.0 = 0;
    }
}

impl std::ops::BitOr for DirtyModels {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for DirtyModels {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// Cached tag-filtered workspace [`TreeNode`](crate::ui::TreeNode) so simple
/// folder expand/collapse clicks only re-flatten instead of re-filtering the
/// entire workspace.
pub struct TagFilteredTreeCache {
    /// Active tag filter when this tree was built.
    pub selected_tag: Option<String>,
    /// Workspace file count cursor when this tree was built.
    pub file_count: usize,
    /// Workspace dir count cursor when this tree was built.
    pub dir_count: usize,
    /// Workspace tree reset revision when this tree was built.
    pub reset_revision: u64,
    /// Library roots `(name, root_folder)` when this tree was built.
    pub library_roots: Vec<(String, PathBuf)>,
    /// Cached filtered tree hierarchy.
    pub tree: Box<crate::ui::TreeNode>,
}

/// The iced application state.
///
/// A thin wrapper: the framework-free [`FastMdApp`] domain state plus the
/// iced-specific runtime bits — the view-model half ([`ViewModels`]) and the
/// floating-window half ([`OverlayState`]).
pub struct AppState {
    /// The framework-free FastMD domain state (orchestrator + panels + persisted
    /// snapshot). All domain accessors route through here.
    pub app: FastMdApp,
    /// Live bus receivers for the inbound subscription bridge. Built eagerly in
    /// [`crate::ui_iced::app::build_state`], before that function publishes the startup
    /// `ConfigArrived`, so the publish is never missed.
    pub receivers: BusReceivers,
    /// Injected UI-state storage handler ([RUST-024]). Used by the
    /// close/save reduction in [`crate::ui_iced::update`].
    pub storage: Arc<dyn UiStateStorage>,
    /// Injected platform-shell seam ([RUST-024]). Every OS side effect the
    /// reducer performs — open in editor, reveal in explorer, open a URL — goes
    /// through this handle and nowhere else, so a test can install
    /// [`RecordingOsShell`](crate::ui_iced::os_shell::RecordingOsShell) and
    /// observe the intent instead of launching a real process ([RUST-006]).
    /// [`crate::ui_iced::app::build_state`] wires the production [`crate::ui_iced::os_shell::OpenerShell`].
    pub shell: Arc<dyn OsShell>,
    /// OS-reported DPI baseline captured at boot; `None` until the chained
    /// `window::latest()` → `window::scale_factor` task settles.
    ///
    /// Diagnostic only — read through [`AppState::effective_scale_factor`].
    /// iced already multiplies the `.scale_factor(...)` closure's return value
    /// by this same OS factor, so it must NOT be folded back into the request
    /// (see [`AppState::requested_scale_factor`]).
    pub os_scale: Option<f32>,
    /// The last known logical window size; the pane-resize ratio input. Seeded
    /// from the booted (persisted) window size.
    pub viewport: Size,
    /// The middle three-pane grid state.
    pub panes: pane_grid::State<layout::PaneKind>,
    /// The middle-band pane/split ids discovered at construction.
    pub band: layout::MiddleBandPanes,
    /// Every panel and dialog view-model the view renders, rebuilt at the end
    /// of each `update` by [`AppState::rebuild_view_models`].
    pub models: ViewModels,
    /// Cached pre-parsed and FTWA-solved document blocks (`TBL-044`), refreshed
    /// only when document text, front matter, path, wrap strategy, render
    /// width, or active find highlight state changes.
    pub document_cache: crate::ui_iced::render::DocumentRenderCache,
    /// Cached folder and note skill directory listings, refreshed on config or
    /// relevant filesystem events rather than on every `update`.
    pub skill_cache: SkillListingCache,
    /// Cached parsed turns for the right-pane agent transcript, refreshed only
    /// when `agent_transcript.content` changes.
    pub transcript_cache: AgentTranscriptCache,
    /// Cached filtered background log rows paired with lock-free visibility and
    /// revision atomics.
    pub logs_cache: BackgroundLogsCache,
    /// Cached in-document find match summary (`FindMatchCache`).
    pub find_cache: crate::ui::find_dialog::FindMatchCache,
    /// Bitflags indicating which view-model slices and caches need flushing at
    /// the end of the current `update()` call.
    pub dirty: DirtyModels,
    /// Cached tag-filtered workspace tree so expand/collapse only re-flattens.
    pub tag_filtered_tree_cache: Option<TagFilteredTreeCache>,
    /// Last log-buffer revision for which `follow_scroll_tasks` emitted a snap.
    pub last_logs_follow_rev: Option<u64>,
    /// Last transcript content revision for which `follow_scroll_tasks` emitted a snap.
    pub last_agent_follow_rev: Option<u64>,
    /// Last debug-entry count for which `follow_scroll_tasks` emitted a snap.
    pub last_debug_follow_len: Option<usize>,
    /// Reducer-owned floating-window state.
    pub overlay: OverlayState,
}

impl AppState {
    /// The value to hand to iced's `.scale_factor(...)` builder.
    ///
    /// **This is the user multiplier alone.** iced 0.14 multiplies whatever this
    /// closure returns by the window's own OS DPI factor before it builds the
    /// viewport (`iced_winit-0.14.1/src/window/state.rs:68` and `:212`:
    /// `Viewport::with_physical_size(physical, window.scale_factor() * scale_factor)`),
    /// so folding [`AppState::os_scale`] in here would apply the OS scale
    /// **twice**. The persisted multiplier sits on top of the OS baseline, and
    /// iced supplies that baseline itself.
    #[must_use]
    pub fn requested_scale_factor(&self) -> f32 {
        self.app.persisted_ui_state.font_size_scale.unwrap_or(1.0)
    }

    /// The effective on-screen scale: the OS DPI factor iced applies times the
    /// persisted user multiplier.
    ///
    /// Diagnostic only — never feed this to `.scale_factor(...)`, it would
    /// double-count the OS factor (see [`Self::requested_scale_factor`]).
    #[must_use]
    pub fn effective_scale_factor(&self) -> f32 {
        persisted::compose_scale_factor(
            self.os_scale.unwrap_or(1.0),
            self.app.persisted_ui_state.font_size_scale,
        )
    }

    /// Re-snapshots every view-model from the domain state and the
    /// reducer-held overlay state.
    ///
    /// Sets [`DirtyModels::ALL`] and delegates to [`Self::flush_dirty_models`]
    /// so boot and tests that call `rebuild_view_models()` directly always get
    /// a full snapshot.
    pub fn rebuild_view_models(&mut self) {
        self.dirty = DirtyModels::ALL;
        self.flush_dirty_models();
    }

    /// Rebuilds only the [`ViewModels`] slices and derived caches marked in
    /// [`Self::dirty`], skipping closed dialogs and unchanged panels.
    pub fn flush_dirty_models(&mut self) {
        if self.logs_cache.needs_refresh() {
            self.dirty.insert(DirtyModels::LOGS);
        }

        let dirty = self.dirty;
        if dirty.is_empty() {
            return;
        }
        self.dirty.clear();

        let prev_logs_visible = self.models.logs.visible;
        let prev_debug_visible = self.models.debug.visible;
        let logs_visible_now = self
            .logs_cache
            .is_visible(&self.app.orchestrator.background_manager);

        let need_skills = dirty.contains(DirtyModels::LEFT) || dirty.contains(DirtyModels::CENTER);
        let (folder_skills, note_skills) = if need_skills {
            let (f, n) = self.skill_cache.resolve(&self.app);
            (f.to_vec(), n.to_vec())
        } else {
            (Vec::new(), Vec::new())
        };

        if dirty.contains(DirtyModels::TOP) || logs_visible_now != prev_logs_visible {
            self.models.top =
                TopBarViewModel::from_app_with_logs_visible(&self.app, logs_visible_now);
        }

        if dirty.contains(DirtyModels::LEFT) {
            let (_pdf_rev, pdf_backed) = self.app.orchestrator.pdf_backing_tracker.snapshot();
            let mut left = LeftPanelViewModel::from_app_with_skills_and_pdf_backed(
                &self.app,
                folder_skills,
                note_skills.clone(),
                pdf_backed,
            );
            left.set_query(self.overlay.search.query());
            left.is_searching = self.overlay.search.is_filtering();
            left.results = self.overlay.search.results_arc();
            left.tree_scroll = self.overlay.tree_scroll;
            left.search_scroll = self.overlay.search_scroll;
            left.multi_select = self.overlay.modifiers.shift();
            left.hovered_row = self.overlay.hovered_tree_row.clone();
            self.models.left = left;
        }

        if dirty.contains(DirtyModels::CENTER) {
            self.models.center =
                CenterPanelViewModel::from_app_with_note_skills(&self.app, note_skills);
        }

        if dirty.contains(DirtyModels::AGENT) {
            let turns = self.transcript_cache.get_or_parse_with_revision(
                self.app.orchestrator.agent_transcript.content_revision,
                &self.app.orchestrator.agent_transcript.content,
            );
            self.models.agent = AgentPanelViewModel::from_app_with_turns(&self.app, turns)
                .with_thinking_expanded(self.overlay.thinking_expanded);
        }

        if dirty.contains(DirtyModels::LOGS) {
            self.models.logs = self.logs_cache.resolve(
                &self.app.orchestrator.background_manager,
                self.overlay.logs_scroll,
            );
        }

        if dirty.contains(DirtyModels::DEBUG) {
            let mut debug_state = std::mem::take(&mut self.overlay.debug);
            self.models.debug = AgentDebugViewModel::from_app_cached(
                &self.app,
                &mut debug_state,
                self.overlay.debug_scroll,
            );
            self.overlay.debug = debug_state;
        }

        if dirty.contains(DirtyModels::BATCH) {
            self.models.batch = if self.overlay.batch.is_open() {
                self.overlay
                    .batch
                    .model()
                    .clone()
                    .with_status(batch_run_status(&self.app.orchestrator.dialogs))
            } else {
                BatchDialogViewModel::cached_empty()
                    .clone()
                    .with_status(batch_run_status(&self.app.orchestrator.dialogs))
            };
        }

        if dirty.contains(DirtyModels::TOOLS) {
            self.models.tools = if self.overlay.tools.is_open() {
                ToolsDialogViewModel::from_app(&self.app)
            } else {
                ToolsDialogViewModel::empty()
            };
        }

        if dirty.contains(DirtyModels::OPTIONS) {
            self.models.options = if self.overlay.options.is_open() {
                OptionsDialogViewModel::from_state(&self.overlay.options)
            } else {
                OptionsDialogViewModel::cached_empty().clone()
            };
        }

        if dirty.contains(DirtyModels::ASK_QUESTIONS) {
            self.models.ask_questions = if self.overlay.ask_questions.is_open() {
                AskQuestionsViewModel::from_state(&self.overlay.ask_questions)
            } else {
                AskQuestionsViewModel::empty()
            };
        }

        if dirty.contains(DirtyModels::ABOUT) {
            self.models.about = AboutViewModel::shared_from_build().clone();
            self.models.attributions = AttributionsViewModel::from_catalog();
        }

        if dirty.contains(DirtyModels::FIND) {
            self.models.find = FindDialogViewModel::from_app_cached(
                &self.app,
                self.overlay.modifiers.shift(),
                &mut self.find_cache,
            );
            self.overlay.find_open = self.models.find.open;
        }

        // Clear stale scroll snapshots & follow revisions when movable viewers close.
        if prev_logs_visible && !self.models.logs.visible {
            self.overlay.logs_scroll = None;
            self.last_logs_follow_rev = None;
        }
        if prev_debug_visible && !self.models.debug.visible {
            self.overlay.debug_scroll = None;
            self.last_debug_follow_len = None;
        }

        if dirty.contains(DirtyModels::DOCUMENT)
            || dirty.contains(DirtyModels::CENTER)
            || dirty.contains(DirtyModels::FIND)
        {
            self.refresh_document_cache();
        }

        if dirty.contains(DirtyModels::OVERLAY)
            || dirty.contains(DirtyModels::TOP)
            || dirty.contains(DirtyModels::LOGS)
            || dirty.contains(DirtyModels::DEBUG)
        {
            self.refresh_hamburger_rects();
            self.refresh_context_rects();
            self.sync_movable_hosts();
        }
    }

    /// Refreshes [`Self::document_cache`] when the visible document's inputs
    /// have changed (`TBL-044`), reusing the parsed `Arc<Document>` revision
    /// on `Tabs` when available and skipping work when the empty state owns
    /// the center pane.
    fn refresh_document_cache(&mut self) {
        if !self.models.center.has_tabs() {
            return;
        }
        self.app.orchestrator.tabs.sync_document_if_stale();
        let width = crate::ui_iced::view::document_width(self);
        let tabs = &self.app.orchestrator.tabs;
        let strategy = self.app.orchestrator.config.deficit_strategy();
        let ctx = crate::ui_iced::view::build_document_render_context(
            strategy,
            tabs.loaded_path.clone(),
            &self.models.find,
        );
        if let (Some(rev), Some(doc)) = (tabs.current_doc_revision(), tabs.current_document()) {
            self.document_cache
                .refresh_with_doc(rev, doc, tabs.loaded_path.as_ref(), width, &ctx);
        } else {
            self.document_cache.refresh(
                &tabs.current_markdown,
                tabs.current_yaml.as_ref(),
                tabs.loaded_path.as_ref(),
                width,
                &ctx,
            );
        }
    }

    /// Reconcile the two Band-1 movable hosts with the visibility the
    /// view-models just reported (`UIF-MOV-001`, INT-6).
    ///
    /// Run from [`rebuild_view_models`](Self::rebuild_view_models) so the
    /// hosts track exactly the `logs.visible` / `debug.visible` the overlay
    /// host mounts — there is no second copy of "is this card open" that
    /// could disagree — and so a viewport resize reaches them. The second
    /// half matters: `MovableHost` clamps against the viewport it was
    /// given, so a card that outlives a window shrink has to be pulled back
    /// into reach or its title bar ends up off-screen and unreachable,
    /// which is the failure `UIF-MOV-002` exists to prevent.
    ///
    /// Idempotent: opening an already-open card and closing an
    /// already-closed one are both no-ops, so running this on every
    /// `update` costs two `Option` matches and a viewport comparison.
    ///
    /// [RUST-020]: mutates only `overlay`'s hosts/registry/focus and the
    /// persisted geometry through the injected handler. Publishes nothing
    /// to a bus and touches no filesystem path directly — the write goes
    /// through [`UiStateGeometryStorage`], which is the whole point of the
    /// [`hoarfrost::surface::movable::GeometryStorage`] seam ([RUST-024]).
    pub fn sync_movable_hosts(&mut self) {
        let viewport = Rectangle::new(Point::ORIGIN, self.viewport);
        let logs_visible = self.models.logs.visible;
        let debug_visible = self.models.debug.visible;

        let OverlayState {
            debug,
            debug_movable,
            logs_movable,
            logs_visible: logs_visible_flag,
            surfaces,
            utility_focus,
            ..
        } = &mut self.overlay;

        *logs_visible_flag = logs_visible;
        if debug_visible {
            debug.open();
        } else {
            debug.close();
        }

        let mut storage =
            UiStateGeometryStorage::new(&mut self.app.persisted_ui_state, self.storage.as_ref());

        sync_one_movable_host(
            logs_movable,
            SURFACE_ID_LOGS,
            strings::BACKGROUND_LOGS_WINDOW,
            logs_visible,
            viewport,
            utility_focus,
            surfaces,
            &mut storage,
        );
        sync_one_movable_host(
            debug_movable,
            SURFACE_ID_AGENT_DEBUG,
            strings::AGENT_DEBUG_WINDOW,
            debug_visible,
            viewport,
            utility_focus,
            surfaces,
            &mut storage,
        );
    }

    /// Recomputes the solved rectangles of the open hamburger cards
    /// (`UIF-FMENU-001`, `UIF-FMENU-002`) into
    /// [`OverlayState::hamburger_rects`].
    ///
    /// Run from [`rebuild_view_models`](Self::rebuild_view_models) so the
    /// geometry stays current against **both** inputs the cards depend on:
    /// a viewport resize, and a chat-model list that changed while the menu
    /// was open and therefore changed the card's height. Because the
    /// cascade's open state and the anchor inputs are both pure here, the
    /// rectangles the registry holds are the rectangles the view paints —
    /// there is no second solve that could disagree.
    ///
    /// A closed tree refreshes to an empty list, so the registered surface
    /// never keeps a stale region after dismissal.
    ///
    /// [RUST-020]: mutates only `overlay.hamburger_rects`; no I/O.
    pub fn refresh_hamburger_rects(&mut self) {
        self.overlay.hamburger_rects = if self.overlay.hamburger_open {
            crate::ui_iced::hamburger::open_card_rects(
                &self.overlay.hamburger_cascade,
                self.viewport,
            )
        } else {
            Vec::new()
        };
    }

    /// Recomputes the solved rectangles of the open context-menu cards into
    /// [`crate::ui_iced::app::ContextMenu::rects`] (`UIF-CMENU-001`).
    ///
    /// Same reason as [`refresh_hamburger_rects`](Self::refresh_hamburger_rects):
    /// the placement depends on the viewport, and a resize that lands while a
    /// context menu is open must move the card the same way the solver would
    /// have placed it on the frame that opened it. The anchor itself is fixed
    /// at open time — the pointer that opened the menu, not the live cursor —
    /// so only the viewport side of the solve is ever refreshed here.
    ///
    /// [RUST-020]: mutates only `overlay.context_menu.rects`; no I/O.
    pub fn refresh_context_rects(&mut self) {
        if let Some(menu) = self.overlay.context_menu.as_mut() {
            menu.rects = context_menu::open_card_rects(&menu.cascade, menu.anchor, self.viewport);
        }
    }

    /// Which floating windows are showing, bottom-most layer first.
    /// Delegates to [`mounted_layers`].
    #[must_use]
    pub fn mounted_layers(&self) -> Vec<OverlayLayer> {
        mounted_layers(&self.overlay, &self.models)
    }
}

/// `AppState` is not `Debug`-derivable (`FastMdApp` is not `Debug`), so the
/// iced runtime bits are reported and the domain state is named opaquely.
impl core::fmt::Debug for AppState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AppState")
            .field("app", &"<FastMdApp>")
            .field("receivers", &"<BusReceivers>")
            .field("storage", &"<dyn UiStateStorage>")
            .field("shell", &"<dyn OsShell>")
            .field("os_scale", &self.os_scale)
            .field("viewport", &self.viewport)
            .field("panes", &self.panes)
            .field("band", &self.band)
            .field("models", &self.models)
            .field("skill_cache", &self.skill_cache)
            .field("transcript_cache", &self.transcript_cache)
            .field("logs_cache", &self.logs_cache)
            .field("dirty", &self.dirty)
            .field("overlay", &self.overlay)
            .finish()
    }
}
