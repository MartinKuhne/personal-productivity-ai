//! Floating-window state, menu/tooltip trackers, z-order registry sync, and Escape unwinding.

use std::collections::HashMap;
use std::path::PathBuf;

use hoarfrost::binding::pre_rank::{DragCapture, PreRankCoordinator};
use hoarfrost::focus::FocusState;
use hoarfrost::surface::menu::aim::AimCorridor;
use hoarfrost::surface::menu::cascade::{IgnoredReason, MenuCascade, MenuTreeKind};
use hoarfrost::surface::menu::model::{Menu, MenuId};
use hoarfrost::surface::movable::{GeometryStorage, MovableHost, MovableSpec};
use hoarfrost::surface::tooltip::{HoverController, TooltipAnchor, WarmSession};
use hoarfrost::surface::zorder::{
    DeclineReason, PreRankedEscape, Surface, SurfaceId, SurfaceKind, SurfaceRegistry, UnwindAnswer,
    escape_with_pre_rank,
};
use iced::{Point, Rectangle, Size};

use crate::error_codes::menu as menu_codes;
use crate::ui_iced::about::AboutWindowState;
use crate::ui_iced::agent_debug::AgentDebugWindowState;
use crate::ui_iced::ask_questions_dialog::AskQuestionsDialogState;
use crate::ui_iced::batch_dialog::BatchDialogState;
use crate::ui_iced::context_menu::{self, ContextRow, ContextTarget};
use crate::ui_iced::dialogs::{DialogKind, DialogState};
use crate::ui_iced::editor::EditorViewModel;
use crate::ui_iced::logs::ScrollSnapshot;
use crate::ui_iced::menu_surface::{refusal_label, refusal_row};
use crate::ui_iced::message::Message;
use crate::ui_iced::options_dialog::OptionsDialogState;
use crate::ui_iced::search::SearchViewModel;
use crate::ui_iced::selectable_text::SelectionStore;
use crate::ui_iced::tools_dialog::ToolsDialogState;

use super::view_models::ViewModels;
/// A floating context menu: the target it was opened on, the live menu
/// cascade, and the geometry solved for it.
///
/// The surface is **self-contained** (integration increment INT-3b). The
/// [`MenuCascade`] that owns
/// which card is open and the [`FocusState`] scoped to that card's rows both
/// live here, so dismissing the surface drops the focus trap along with it and
/// no second copy of the state can outlive the menu. The tree/tab context menu
/// and the hamburger each own a surface, which is what keeps
/// [`MenuCascade::open`] — a per-cascade rule — from
/// having to know about the other menu.
///
/// The rows themselves are owned by the cascade, which clones the model on
/// open. What this struct keeps beside it is the **routing table** from a row's
/// key to the self-contained [`Message`] that row publishes ([FMD-068]),
/// because a framework `hoarfrost::surface::menu::model::Row` carries
/// structure and not intent. Both views are derived from the same
/// [`ContextRow`] list, so they cannot disagree.
#[derive(Clone, Debug)]
pub struct ContextMenu {
    /// The workspace target the menu was opened on — §4.9.1's four targets.
    pub target: ContextTarget,
    /// Root-space point in window coordinates, taken from the
    /// [`LayoutMessage::CursorMoved`](crate::ui_iced::message::LayoutMessage::CursorMoved)
    /// that preceded the open request (`UIF-CMENU-001`).
    pub anchor: iced::Point,
    /// Which card of this tree is open, and where the keyboard sits in it.
    pub cascade: MenuCascade,
    /// The focus model scoped to this surface's open cards.
    pub focus: FocusState,
    /// Row key → the intent message that row publishes when activated.
    pub routes: HashMap<String, Message>,
    /// Solved viewport rectangles of the open cards, root first.
    pub rects: Vec<Rectangle>,
}

impl ContextMenu {
    /// Opens the surface on `target` at pointer `anchor` from `rows`.
    ///
    /// Returns `None` when the cascade refuses to open, which happens when the
    /// target produced no navigable rows:
    /// [`MenuCascade::stabilise`] closes any card the
    /// keyboard cannot enter, so an all-disabled or empty card cannot stay
    /// mounted. The caller treats `None` as "render nothing", which is the
    /// behaviour the previous `!items.is_empty()` mount check gave.
    ///
    /// The card geometry is solved here rather than left to a later pass so a
    /// menu never renders at an unsolved position: `rects` is index-aligned
    /// with [`MenuCascade::open_cards`] from the
    /// first frame.
    #[must_use]
    pub fn open(
        target: ContextTarget,
        anchor: iced::Point,
        rows: &[ContextRow],
        viewport: Size,
    ) -> Option<Self> {
        let menu = context_menu::menu_from_rows(context_menu::root_id(&target), rows);
        let mut cascade = MenuCascade::new();
        let mut focus = FocusState::new();
        let outcome = cascade.open(&menu, MenuTreeKind::Context, &mut focus);
        if !cascade.is_open() {
            log_context_open_refused(
                &target,
                &menu,
                outcome.ignored_reason(),
                anchor,
                viewport,
                rows.len(),
            );
            return None;
        }

        Some(Self {
            target,
            anchor,
            rects: context_menu::open_card_rects(&cascade, anchor, viewport),
            routes: context_menu::routes_from_rows(rows),
            cascade,
            focus,
        })
    }

    /// The intent message that row `row` of card `card` publishes, `None`
    /// when the card or row is unknown or the row carries no intent.
    ///
    /// Read **before** the row is activated: a row whose
    /// `hoarfrost::surface::menu::model::ClosePolicy` closes
    /// the tree takes its card with it, so looking the key up afterwards would
    /// find nothing.
    #[must_use]
    pub fn row_message(&self, card: &MenuId, row: usize) -> Option<Message> {
        let key = self.cascade.card_menu(card)?.row(row)?.key();
        self.routes.get(key).cloned()
    }
}

/// Reports a context-menu open the cascade refused ([NFR-001], [NFR-004]).
///
/// Before this, [`ContextMenu::open`] returned a bare `None` and whatever the
/// cascade said about *why* went with it, which is one reason a
/// right-click-that-did-nothing left no trace in the live log. The
/// [`IgnoredReason`] is carried straight through from
/// [`MenuCascade::open`], so the line names the guard that fired rather than
/// only that a guard fired.
///
/// Always `ERROR`. Unlike the hamburger's idempotent re-open — where a
/// refusal is the *correct* answer to a repeated request — a refused
/// context-menu open has no benign reading: the user asked for a menu at a
/// point and no surface exists to show one.
///
/// [NFR-009]: the target is named by its **variant** and the geometry is the
/// anchor point and viewport. Two things are deliberately absent:
///
/// * the target's filesystem path, and
/// * the [`MenuId`] itself — because
///   [`context_menu::root_id`](crate::ui_iced::context_menu::root_id) builds
///   it as `context.dir.<path>` / `context.file.<path>`, so logging the id
///   verbatim would ship the user's path out of the app boundary anyway.
///
/// The reason is mapped through
/// [`refusal_label`](crate::ui_iced::menu_surface::refusal_label) for the same
/// reason: every [`IgnoredReason`] variant carries a [`MenuId`], so `?reason`
/// leaked the path even after the `menu` field was dropped.
///
/// `surface` + `target_kind` + the labelled reason identify the route just as
/// well without the payload.
fn log_context_open_refused(
    target: &ContextTarget,
    menu: &Menu,
    reason: Option<&IgnoredReason>,
    anchor: Point,
    viewport: Size,
    rows: usize,
) {
    tracing::error!(
        error_code = menu_codes::CONTEXT_OPEN_REFUSED,
        surface = "context_menu",
        trigger = "context_menu.open",
        target_kind = context_target_kind(target),
        reason = refusal_label(reason),
        reason_row = ?refusal_row(reason),
        row_count = rows,
        built_rows = menu.rows().len(),
        anchor_x = anchor.x,
        anchor_y = anchor.y,
        viewport_w = viewport.width,
        viewport_h = viewport.height,
        "Context-menu open refused by the cascade: no surface was mounted"
    );
}

/// The [`ContextTarget`] variant name, for the log's `target_kind` field.
///
/// Spelled as a short label rather than `?target` so the field stays a stable,
/// groupable token instead of a debug dump that changes shape with the payload.
pub(super) fn context_target_kind(target: &ContextTarget) -> &'static str {
    match target {
        ContextTarget::TreeDirectory { .. } => "tree_directory",
        ContextTarget::TreeFile { .. } => "tree_file",
        ContextTarget::TreeMultiSelect { .. } => "tree_multi_select",
        ContextTarget::Tab { .. } => "tab",
        ContextTarget::MarkdownViewer => "markdown_viewer",
        ContextTarget::AgentTranscript => "agent_transcript",
        ContextTarget::AgentPrompt { .. } => "agent_prompt",
    }
}

/// Tooltip subsystem state (`UIF-ATOM-007`).
///
/// Each tooltip-bearing control has its own [`HoverController`] for the
/// hover-delay state machine. The [`WarmSession`] is shared across all
/// controls for cross-control warm handoff (100 ms window per
/// `time.delay.tooltip_warm`).
#[derive(Debug, Default)]
pub struct TooltipState {
    /// Controller for the left panel search trigger (magnifier) button.
    pub search_trigger_controller: HoverController,
    /// Controller for the left panel search clear (×) button.
    pub search_clear_controller: HoverController,
    /// Controller for the currently hovered tools dialog error marker.
    pub tools_error_controller: HoverController,
    /// Tooltip text for the tools error controller (set on hover enter).
    pub tools_error_tooltip: Option<String>,
    /// Anchor rectangle for the tools error tooltip (set on hover enter).
    pub tools_error_anchor: Option<TooltipAnchor>,
    /// Shared warm session for cross-control warm handoff.
    pub warm_session: WarmSession,
    /// The currently active tooltip, if any.
    pub active_tooltip: Option<TooltipId>,
    /// Reducer-computed visibility for the active tooltip so `view()` never
    /// reads wall-clock time (`TimeMs::now()`).
    pub visible: bool,
    /// Monotonic generation bumped on every enter/exit so stale delayed ticks
    /// from `ui_iced::timer::delay` are ignored.
    pub tick_generation: u64,
}

/// Which tooltip is currently active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TooltipId {
    /// Left panel search trigger button.
    SearchTrigger,
    /// Left panel search clear button.
    SearchClear,
    /// Tools dialog error marker (carries the tool group name).
    ToolsError,
}

/// Reducer-owned floating-window state.
///
/// Several floating surfaces can genuinely be open at once — a context menu
/// over an open About window — so each one gets its own slot rather than a
/// single blocking overlay. [`mounted_layers`] turns the open slots back into
/// a z-ordered stack.
///
/// # Framework state (integration increment INT-2)
///
/// [`Self::surfaces`] and [`Self::pre_rank`] are the `hoarfrost` band model
/// and Pre-Rank ledger. They are a **derived index** of the fields above,
/// never a second source of truth: the individual window-state fields stay
/// authoritative for *whether* a surface is open, and
/// [`sync_surfaces`](Self::sync_surfaces) mirrors them into the registry on
/// demand. Nothing reads the registry to decide what to draw or what is
/// open; only [`close_topmost`](Self::close_topmost) consults it, to learn
/// the *order* in which to unwind.
///
/// # Tab / focus projection is deliberately deferred
///
/// The app captures **only** `Escape` off the runtime keyboard stream
/// (`ui_iced/subscription.rs:442`, `escape_to_message`); `Tab` traversal
/// is owned exclusively by iced's built-in router today. Introducing
/// [`hoarfrost::focus::FocusState`] plus
/// [`hoarfrost::bridge::tab_task`] here would run a *second* focus model in
/// parallel with iced's, with nothing keeping its member set synchronised
/// against the live widget tree — the app never enumerates its focusables,
/// so the framework's member set would be fiction. That sync problem
/// disappears once the framework widgets of INT-3..7 self-register their
/// focusables as they are built, so the projection belongs there and not
/// now.
///
/// Note for the next reader: the original integration plan named
/// `bridge::advance` / `bridge::sync` / `bridge::apply_transition`. **Those
/// do not exist.** The real bridge API is
/// [`hoarfrost::bridge::tab_task`]`(model, direction)` /
/// [`hoarfrost::bridge::focus_task`] / [`hoarfrost::bridge::focus_operation`]
/// / [`hoarfrost::bridge::widget_id`].
#[derive(Debug)]
pub struct OverlayState {
    /// The small name-entry / move / delete-confirmation dialog.
    pub dialog: DialogState,
    /// Where the small dialog was anchored (`None` = centred).
    pub dialog_anchor: Option<iced::Point>,
    /// The floating tree / tab context menu.
    pub context_menu: Option<ContextMenu>,
    /// Whether the top-bar hamburger menu is open. A reducer-held bool because
    /// the shared menu surface is mounted by the overlay host from state every
    /// frame.
    pub hamburger_open: bool,
    /// The `hoarfrost` cascade that owns the hamburger tree's openness
    /// (`UIF-FMENU-001/002`, `UIF-CMENU-002/003`) — INT-3a.
    ///
    /// It holds a **copy** of each open card's [`Menu`]
    /// with the selection the user just made, which is why the view renders
    /// from `open_cards()` rather than rebuilding the tree from the view
    /// model: the view model is still stale for one frame after a pick.
    /// [`hamburger_open`](Self::hamburger_open) remains the authority for
    /// *whether* the menu shows, exactly as it does for every other
    /// surface; the cascade decides only *which cards* of the tree are up.
    pub hamburger_cascade: MenuCascade,
    /// The diagonal submenu aiming corridor for the hamburger's root card
    /// (`UIF-PRIN-008`, `UIF-FMENU-002`, INT-9).
    ///
    /// The `150ms` (`time.delay.submenu`) grace window that lets a
    /// pointer travel diagonally from an open submenu back across its
    /// sibling rows without retiring the branch it is aiming at. The
    /// corridor itself is pure and clock-free; the reducer feeds it
    /// `TimeMs::now()` and drives it through
    /// [`menu_aim`](crate::ui_iced::menu_aim).
    ///
    /// It lives here, beside the cascade it describes, because it is
    /// **not** part of openness: two cascades showing the same tree are
    /// the same cascade regardless of where the cursor is, which is why
    /// [`MenuCascade::hover_submenu_row`] takes the corridor as a
    /// parameter instead of storing one.
    ///
    /// One corridor, for the one menu in this app with submenus. Context
    /// menus are flat and never touch it.
    ///
    /// Must be reset when the hamburger closes — a stale trigger index
    /// landing on the same row of a menu reopened later would answer
    /// `Preserve` and stop the branch opening at all. See
    /// [`menu_aim::guard_is_live`](crate::ui_iced::menu_aim::guard_is_live).
    pub hamburger_aim: AimCorridor,
    /// The framework focus model scoped to the open hamburger cards.
    ///
    /// # Why this exists now, and why it is scoped to the menu
    ///
    /// `hoarfrost::surface::menu::cascade::MenuCascade::on_key`
    /// takes `&mut FocusState`: the cascade cannot rove a keyboard it has
    /// no member list for. Adopting the framework menu engine therefore
    /// forces this state into the app whether or not anyone reads it yet.
    ///
    /// It is scoped to **one surface** — the menu's own focusable rows,
    /// registered by the cascade as one
    /// `hoarfrost::focus::FocusGroup` per open card, with a
    /// focus trap pushed on open and popped on close. That is the
    /// condition the INT-2 deferral note at the top of this module asked
    /// for: the member set is not fiction, because the framework itself
    /// enumerates it from the menu model as cards mount and close. It is
    /// **not** an app-wide focus model, and nothing outside the hamburger
    /// reads it.
    ///
    /// Reconciled with that deferral note (see
    /// [the module-level discussion](OverlayState#tab--focus-projection-is-deliberately-deferred)):
    /// what was deferred was running a *second app-wide* focus model in
    /// parallel with iced's with nothing keeping it in sync. A single
    /// surface whose members the framework registers itself is the
    /// opposite case, so this field does not contradict the note — it is
    /// the note's stated exit condition, arriving one surface at a time.
    ///
    /// Projected onto iced's router through
    /// `hoarfrost::bridge::focus_task` after every
    /// cascade transition. `Tab` is not routed by the app; the trap keeps
    /// it inside the card once a host hands `Tab` to
    /// `hoarfrost::bridge::tab_task`, which the app
    /// still does not do.
    pub menu_focus: FocusState,
    /// Solved viewport rectangles of every open hamburger card, root
    /// first, as produced by
    /// [`open_card_rects`](crate::ui_iced::hamburger::open_card_rects).
    ///
    /// Kept on the state rather than recomputed in the view so
    /// [`sync_surfaces`](Self::sync_surfaces) can register the geometry
    /// the user actually sees, and so the view paints the same rectangles
    /// the registry holds instead of solving them a second time.
    pub hamburger_rects: Vec<Rectangle>,
    /// The inline editor buffer (owns the live `text_editor::Content`, so
    /// the overlay as a whole is not `Clone`).
    pub editor: Option<EditorViewModel>,
    /// The agent debug window's disclosure state.
    pub debug: AgentDebugWindowState,
    /// The tools dialog window.
    pub tools: ToolsDialogState,
    /// The Options dialog modal.
    pub options: OptionsDialogState,
    /// The About card — identity, licence and the third-party credits list
    /// rendered inside it.
    pub about: AboutWindowState,
    /// The batch prompt dialog and its composed selection.
    pub batch: BatchDialogState,
    /// The interactive `ask_questions` modal dialog and FIFO queue.
    pub ask_questions: AskQuestionsDialogState,
    /// The workspace content-search state (the left panel's search box).
    pub search: SearchViewModel,
    /// Last reported pointer position, the anchor source for context menus.
    pub cursor: Option<iced::Point>,
    /// Zero-message lock-free pointer slot updated by
    /// [`CursorTracker`](crate::ui_iced::pointer_area::CursorTracker) inside
    /// `view::base_bands`.
    pub cursor_slot: crate::ui_iced::pointer_area::CursorSlot,
    /// Shared zero-message selection store for read-only Markdown and transcript surfaces.
    pub text_selection: SelectionStore,
    /// Last reported center document viewer viewport for virtualized rendering.
    pub doc_scroll: crate::ui_iced::render::ScrollSnapshot,
    /// Last reported left-pane file-tree viewport for virtualized rendering.
    pub tree_scroll: Option<ScrollSnapshot>,
    /// Last reported left-pane search-results viewport for virtualized rendering.
    pub search_scroll: Option<ScrollSnapshot>,
    /// The agent transcript's "Thinking Process" disclosure state.
    pub thinking_expanded: bool,
    /// Last reported background-logs viewport.
    pub logs_scroll: Option<ScrollSnapshot>,
    /// Last reported agent-transcript viewport.
    pub agent_scroll: Option<ScrollSnapshot>,
    /// Last reported debug-entry viewport.
    pub debug_scroll: Option<ScrollSnapshot>,
    /// Keyboard modifier state mirrored off the runtime event stream by the
    /// subscription bridge's keyboard lane (UI-022).
    ///
    /// iced's `MouseArea::on_press` and `mouse::Event::ButtonPressed` both
    /// carry **no** modifier state, so the only way to know a tree row was
    /// Shift-clicked is to track the keyboard independently and read the
    /// bit back when the click is reduced. The Shift keydown is delivered
    /// and reduced before the click message, so the tracked value is
    /// current at that point.
    ///
    /// Only the `SHIFT` bit is maintained today; the field keeps the full
    /// [`iced::keyboard::Modifiers`] set so a later `CTRL`-based gesture
    /// needs no shape change.
    ///
    /// Grounded in `src/app/ui/SPEC.md` UI-022: "When the user holds the
    /// shift key, the system shall allow the user to select multiple
    /// documents."
    pub modifiers: iced::keyboard::Modifiers,
    /// The file-tree row the pointer is currently over, by **path**
    /// (INT-10).
    ///
    /// Owned here rather than by the panel because the panel is a pure
    /// view: the row's `mouse_area` reports the crossing, the reducer
    /// records it, and it comes back down as
    /// [`LeftPanelViewModel::hovered_row`](crate::ui_iced::panels::left::LeftPanelViewModel::hovered_row)
    /// for the view to branch on (§6).
    ///
    /// Keyed by **path**, never by row index. iced 0.14 reconciles
    /// widget `Tree`s by *position*
    /// (`iced_core-0.14.0/src/widget/tree.rs:86-107`), so an explicit
    /// widget `Id` cannot make a row's hover state follow its file across
    /// a re-flatten. Path keying is what makes a highlight unable to
    /// migrate onto a different file: the row only paints hover when the
    /// hovered path names *its own* file.
    ///
    /// Cleared on the row's own `RowLeft`, and pruned whenever the
    /// visible row list no longer contains it — see
    /// `prune_hovered_row` in `ui_iced/update/frame_tail.rs`, which runs in the
    /// frame tail right after the tree cache is refreshed.
    pub hovered_tree_row: Option<PathBuf>,
    /// The `hoarfrost` z-band index of the surfaces currently open
    /// (`UIF-ZORD-*`), derived from the fields above by
    /// [`sync_surfaces`](Self::sync_surfaces).
    ///
    /// It carries **no** authority over what is open: it exists so
    /// [`close_topmost`](Self::close_topmost) can walk the `UIF-WIN-003`
    /// escape order instead of re-deriving it from a hardcoded chain.
    /// Every entry is registered with an empty region list, so this index
    /// is not usable for pointer routing — see
    /// [`sync_surfaces`](Self::sync_surfaces) for why that is deliberate
    /// and what has to happen before it changes.
    pub surfaces: SurfaceRegistry,
    /// The `hoarfrost` Pre-Rank ledger (`UIF-WIN-003` step 1, §3.0.4.2):
    /// which control, if any, holds a pointer-captured drag that `Escape`
    /// must cancel **before** any surface is asked.
    ///
    /// Nothing writes it yet — the app has no framework drag widget until
    /// INT-3..7 — but [`close_topmost`](Self::close_topmost) runs the
    /// Pre-Rank step on every `Escape` so the ordering is established and
    /// tested now, rather than being retrofitted under a live drag in
    /// INT-6.
    pub pre_rank: PreRankCoordinator,
    /// The Agent Debug Inspector's movable-overlay host (`UIF-MOV-001` …
    /// `UIF-MOV-004`, INT-6).
    ///
    /// `Some` while the inspector is open. The host owns the card's
    /// rectangle, its drag/resize capture and its follow state; the view
    /// reads the §4.7.1 band rectangles off it and the reducer drives
    /// pointer events through it.
    ///
    /// # Ownership, and why this is not `MovableHost`'s own registration
    ///
    /// [`MovableHost::open`] self-registers its surface into a
    /// [`SurfaceRegistry`] and its control roster into a [`FocusState`].
    /// INT-4/5a/5b/5c each found the same shape on the modal hosts and each
    /// resolved it the same way, because `OverlayState` — not the framework
    /// — decides what is open, in what order, and what `Escape` may close
    /// (see [`close_topmost`](Self::close_topmost)).
    ///
    /// `MovableHost` is the milder case: unlike `ModalHost` it pushes **no
    /// focus trap** on open ("a modeless card that grabbed the keyboard on
    /// open would contradict the only reason it is not a modal"), so the
    /// self-registration does not fight the app. It is therefore driven
    /// against the app's own `surfaces` / `focus`, and
    /// [`sync_surfaces`](Self::sync_surfaces) re-registers the same
    /// rectangle every frame from the host's live geometry — so the index
    /// and the host can never disagree, and the app keeps the deciding vote
    /// on dismissal.
    pub debug_movable: Option<MovableHost>,
    /// The Background Operations Log's movable-overlay host
    /// (`UIF-MOV-001`, INT-6).
    ///
    /// Same arrangement as [`debug_movable`](Self::debug_movable). Note
    /// that being registered here does **not** make the log viewer
    /// `Esc`-closable; the explicit `SURFACE_ID_LOGS` arm of
    /// `ClosableSurfaces::unwind` is what holds that refusal.
    pub logs_movable: Option<MovableHost>,
    /// Mirror of [`BackgroundLogsViewModel::visible`](crate::ui_iced::logs::BackgroundLogsViewModel::visible)
    /// (`crate::ui_iced::logs::BackgroundLogsViewModel`), written by
    /// [`AppState::sync_movable_hosts`](crate::ui_iced::app::AppState::sync_movable_hosts).
    ///
    /// The log viewer's visibility has never been a reducer-held field — it
    /// is application state owned by
    /// [`UserCommand::ToggleBackgroundLogs`](crate::bus::events::user_command::UserCommand::ToggleBackgroundLogs),
    /// which is exactly why only Agent Debug was mappable to a
    /// `MovableCard` before INT-6. Mirroring the flag here lets
    /// [`sync_surfaces`](Self::sync_surfaces) stay a pure function of
    /// `OverlayState` instead of reaching into the view-models.
    ///
    /// It carries **no** authority over what is displayed — the view-model
    /// remains the truth — and it is not what makes the card closable
    /// either: the `SURFACE_ID_LOGS` arm of `ClosableSurfaces::unwind`
    /// refuses the key.
    pub logs_visible: bool,
    /// Mirror of [`crate::ui::Dialogs::find_dialog_open`] for z-band escape
    /// unwinding so [`sync_surfaces`](Self::sync_surfaces) stays a pure
    /// function of `OverlayState`.
    pub find_open: bool,
    /// The [`FocusState`] the two Band-1 movable cards register their
    /// control rosters in.
    ///
    /// Kept separate from [`menu_focus`](Self::menu_focus) so a floating
    /// log's roster cannot appear in the menus' roving order, and vice
    /// versa. The hosts need *a* focus model to register against; giving
    /// them the menus' would make two unrelated subsystems share one
    /// keyboard position.
    ///
    /// Nothing focuses into it yet: `UIF-MOD-001`'s lesson holds here too,
    /// since only `Escape` reaches the app from the keyboard
    /// (`ui_iced/subscription.rs`) and iced's own router owns `Tab`.
    pub utility_focus: FocusState,
    /// Tooltip subsystem state (`UIF-ATOM-007`).
    ///
    /// Each tooltip-bearing control has its own [`HoverController`]. The
    /// [`WarmSession`] is shared across all controls for cross-control warm
    /// handoff (100ms window per `time.delay.tooltip_warm`).
    pub tooltip: TooltipState,
    /// Whether the agent prompt input currently holds keyboard focus.
    ///
    /// Drives conditional mounting of
    /// [`crate::ui_iced::subscription::prompt_history_keyboard_events`] so ArrowUp/ArrowDown
    /// recall prompts only while the user is in the prompt field.
    pub prompt_input_focused: bool,
    /// Whether `agent_panel_state.command_input` was most recently populated by
    /// history recall rather than typing.
    ///
    /// Guards `Submit` and `InputFocusCommitted` against the stale `current`
    /// buffer retained inside `hoarfrost::widget::text_input`'s controller
    /// when a recall replaces text during an open editing gesture.
    pub prompt_recalled: bool,
}

impl Default for OverlayState {
    /// A closed-everything overlay: the thinking block starts expanded and no
    /// scroll viewport has been reported yet.
    fn default() -> Self {
        Self {
            dialog: DialogState::new(),
            dialog_anchor: None,
            context_menu: None,
            hamburger_open: false,
            hamburger_cascade: MenuCascade::new(),
            hamburger_aim: AimCorridor::new(),
            menu_focus: FocusState::new(),
            hamburger_rects: Vec::new(),
            editor: None,
            debug: AgentDebugWindowState::new(),
            tools: ToolsDialogState::new(),
            options: OptionsDialogState::new(),
            about: AboutWindowState::new(),
            batch: BatchDialogState::new(),
            ask_questions: AskQuestionsDialogState::new(),
            debug_movable: None,
            logs_movable: None,
            logs_visible: false,
            find_open: false,
            utility_focus: FocusState::new(),
            search: SearchViewModel::new(),
            cursor: None,
            cursor_slot: crate::ui_iced::pointer_area::CursorSlot::new(),
            text_selection: SelectionStore::new(),
            doc_scroll: crate::ui_iced::render::ScrollSnapshot::default(),
            tree_scroll: None,
            search_scroll: None,
            thinking_expanded: true,
            logs_scroll: None,
            agent_scroll: None,
            debug_scroll: None,
            modifiers: iced::keyboard::Modifiers::empty(),
            hovered_tree_row: None,
            surfaces: SurfaceRegistry::new(),
            pre_rank: PreRankCoordinator::new(),
            tooltip: TooltipState::default(),
            prompt_input_focused: false,
            prompt_recalled: false,
        }
    }
}

/// Refresh or remove one entry of the derived surface index so it agrees
/// with whether `open` says the surface is showing.
///
/// [`SurfaceRegistry::register`] refreshes an already-registered id in
/// place and **keeps its position** in its band, which is what makes the
/// whole sync pass order-stable: a card rebuilt every frame is neither
/// promoted nor demoted, and calling this twice changes nothing.
/// `unregister` on an absent id is a no-op.
///
/// [RUST-021]: the id is always a `&'static str` const, never an inline
/// literal at the call site.
fn sync_surface(registry: &mut SurfaceRegistry, id: &str, kind: SurfaceKind, open: bool) {
    sync_surface_with_regions(registry, id, kind, open, Vec::new());
}

/// Region-carrying form of [`sync_surface`].
///
/// A surface whose card geometry is known registers the real viewport
/// rectangles so [`SurfaceRegistry::route_pointer`] can answer
/// `PointerTarget::Surface` for a point inside the card. The hamburger
/// carries its solved placement here as of INT-3a; the other surfaces
/// still register empty and remain under the review note on
/// [`sync_surfaces`](OverlayState::sync_surfaces).
fn sync_surface_with_regions(
    registry: &mut SurfaceRegistry,
    id: &str,
    kind: SurfaceKind,
    open: bool,
    regions: Vec<Rectangle>,
) {
    if open {
        registry.register(SurfaceId::new(id), kind, regions);
    } else {
        registry.unregister(&SurfaceId::new(id));
    }
}

/// Bring one [`MovableHost`] slot in line with whether its card should be
/// open (`UIF-MOV-001`, INT-6).
///
/// The three live transitions are all this does:
///
/// | visible | slot   | action |
/// |---------|--------|--------|
/// | yes     | empty  | open at the persisted geometry, clamped into `viewport` |
/// | yes     | filled | `set_viewport` — re-clamp against a resized window |
/// | no      | filled | `close` (unregisters, persists the settled geometry), then drop |
/// | no      | empty | nothing |
///
/// Opening goes through [`MovableHost::open`], which resolves the geometry
/// in the framework's order of authority — explicit spec, then the
/// injected sink, then §4.7.1's `680 × 440` — and runs the result through
/// the size policy and the reachability clamp. That last step is why a card
/// saved on a 2560px monitor survives being opened on a 1024px one with
/// its title bar still grabbable (`UIF-MOV-002`).
///
/// The host self-registers into `registry` on open. That is deliberate here
/// rather than a collision: `MovableHost` registers its control roster but
/// focuses nothing, so nothing is stolen from the workspace.
///
/// Keeping the **rectangle** honest is the host's job as well, and by design:
/// `MovableHost` republishes its own card on every geometry change it makes
/// — open, viewport re-clamp, drag settle, resize settle, programmatic set —
/// because a card that moved without republishing keeps owning the ground it
/// left and cannot be reached where it landed. Nothing is published
/// mid-drag, which is also why an `Escape` that rolls a drag back needs no
/// repair: the index still holds the rectangle the card is returning to.
/// [`OverlayState::sync_surfaces`] is the repair pass that re-mirrors the
/// same live rectangle, but it runs only from
/// [`OverlayState::close_topmost`], not from every update, so it must never
/// be relied on to correct a drag the user has just finished.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync_one_movable_host(
    slot: &mut Option<MovableHost>,
    id: &str,
    title: &'static str,
    visible: bool,
    viewport: Rectangle,
    focus: &mut FocusState,
    registry: &mut SurfaceRegistry,
    storage: &mut dyn GeometryStorage,
) {
    match (visible, slot.as_mut()) {
        (true, None) => {
            let spec = MovableSpec::new(SurfaceId::new(id), title);
            *slot = Some(MovableHost::open(spec, viewport, focus, registry, storage));
        }
        (true, Some(host)) => {
            if host.viewport() != viewport {
                host.set_viewport(viewport, registry, storage);
            }
        }
        (false, Some(host)) => {
            host.close(focus, registry, storage);
            *slot = None;
        }
        (false, None) => {}
    }
}

/// Settle a pointer-captured drag for `UIF-WIN-003` step 1.
///
/// Always answers `false` — "the control had nothing to cancel" — because
/// no framework drag widget is mounted in the app yet, so no capture can
/// exist and this body is never reached in production.
///
/// **INT-6 must replace the body** with a dispatch to the capturing
/// control's own
/// `hoarfrost::binding::snapshot::GestureSlot::cancel`,
/// keyed on [`DragCapture::id`]. Until it does, the Pre-Rank step is a
/// clean pass-through, which
/// `test_close_topmost_pre_rank_is_a_clean_pass_through_with_no_capture`
/// pins so the change cannot land unnoticed.
///
/// Named rather than left an inline closure so the INT-6 obligation is a
/// greppable symbol instead of a `false` buried in an argument list.
fn cancel_drag_capture(_capture: &DragCapture) -> bool {
    false
}

impl OverlayState {
    /// Returns the latest pointer position from the zero-message
    /// [`CursorSlot`](crate::ui_iced::pointer_area::CursorSlot), falling back
    /// to [`Self::cursor`] for reducer/test paths that write it directly.
    #[must_use]
    pub fn live_cursor(&self) -> Option<Point> {
        self.cursor_slot.get().or(self.cursor)
    }

    /// Reconciles the derived [`SurfaceRegistry`] against the
    /// reducer-held window-state fields (`UIF-ZORD-*`, `UIF-WIN-003`).
    ///
    /// # The registry is an INDEX, not a second source of truth
    ///
    /// [`Self::batch`], [`Self::about`], [`Self::tools`], [`Self::debug`],
    /// [`Self::dialog`], [`Self::editor`], [`Self::context_menu`] and
    /// [`Self::hamburger_open`] remain the single authority for *whether*
    /// a surface is open. This method only mirrors that into the band
    /// model — open field → `register`, closed field → `unregister`. No
    /// code reads the registry to decide what to draw, and no code sets a
    /// field from a registry answer. The registry contributes exactly one
    /// thing the fields cannot: the **order** in which surfaces unwind.
    ///
    /// # Idempotent and cheap
    ///
    /// Nine `O(n)` lookups over a list that never exceeds nine entries, and
    /// safe to call any number of times in any order: `register` keeps an
    /// existing id's band position, `unregister` tolerates an absent id.
    ///
    /// # Registration order is the overlay host's own draw order
    ///
    /// Surfaces are registered bottom-first within each band, matching the
    /// overlay host's mount order (`ui_iced/view.rs`: the context menu is
    /// mounted before the hamburger, and the batch dialog is mounted
    /// last). Because the escape walk asks the *top* of a band first, that
    /// makes the card actually painted on top the one that unwinds first,
    /// with no depth parameter anywhere.
    ///
    /// # Regions: menus real, the rest still empty — review area
    ///
    /// The hamburger and the tree/tab context menu are registered with the
    /// **solved card rectangles** the framework anchor solver produced
    /// ([`refresh_hamburger_rects`](crate::ui_iced::app::AppState::refresh_hamburger_rects) and
    /// [`refresh_context_rects`](crate::ui_iced::app::AppState::refresh_context_rects)), one
    /// region per open card. That closes the INT-2 review area for both menu
    /// surfaces: `route_pointer` now answers
    /// `hoarfrost::surface::zorder::PointerTarget::Surface`
    /// for a point inside either menu card.
    ///
    /// Every **other** surface is still registered with an empty region
    /// list. Per [`SurfaceRegistry`]'s own contract a regionless surface
    /// is never hit by the pointer but still stacks and still takes part
    /// in `Escape`, which is the half those increments wired. Populating
    /// their real viewport rectangles belongs to the remaining widget
    /// increments (INT-4..7), where each card's geometry becomes known the
    /// same way the menus' did here.
    ///
    /// # Call site
    ///
    /// [`close_topmost`](Self::close_topmost) calls this on entry, which
    /// is the only moment the index must be exact. Hooking every update
    /// path is deliberately not attempted in this increment.
    ///
    /// [RUST-020]: mutates only `self`; no I/O, no bus publish.
    pub fn sync_surfaces(&mut self) {
        // ── Menu band (`ZBand::Menu`, escape rank 3) ────────────────────
        // Registered bottom-first, matching `overlay_host`'s mount order.
        sync_surface_with_regions(
            &mut self.surfaces,
            SURFACE_ID_CONTEXT_MENU,
            SurfaceKind::MenuCard,
            self.context_menu.is_some(),
            self.context_menu
                .as_ref()
                .map_or_else(Vec::new, |menu| menu.rects.clone()),
        );
        sync_surface_with_regions(
            &mut self.surfaces,
            SURFACE_ID_HAMBURGER,
            SurfaceKind::MenuCard,
            self.hamburger_open,
            self.hamburger_rects.clone(),
        );

        // ── Modal band (`ZBand::Modal`, escape rank 2) ──────────────────
        sync_surface(
            &mut self.surfaces,
            SURFACE_ID_EDITOR,
            SurfaceKind::Modal,
            self.editor.is_some(),
        );
        // The app's small name-entry / move / delete-confirmation dialog is
        // a cursor-anchored input dialog, not a blocking card: `InputDialog`
        // is its own `SurfaceKind` and unwinds at the same rank 2 as a
        // `Modal`, so the old relative order against the other cards is
        // preserved by registration position rather than by a special case.
        sync_surface(
            &mut self.surfaces,
            SURFACE_ID_DIALOG,
            SurfaceKind::InputDialog,
            self.dialog.is_open(),
        );
        sync_surface(
            &mut self.surfaces,
            SURFACE_ID_TOOLS,
            SurfaceKind::Modal,
            self.tools.is_open(),
        );
        sync_surface(
            &mut self.surfaces,
            SURFACE_ID_OPTIONS,
            SurfaceKind::Modal,
            self.options.is_open(),
        );
        // `AboutWindowState` holds a single `Option`, so at most one About
        // surface is ever registered. The third-party credits list is not a
        // surface of its own: the owner's ruling moved it inside the About
        // card, so it shares this id, this band entry and this dismissal.
        sync_surface(
            &mut self.surfaces,
            SURFACE_ID_ABOUT,
            SurfaceKind::Modal,
            self.about.is_about(),
        );
        sync_surface(
            &mut self.surfaces,
            SURFACE_ID_BATCH,
            SurfaceKind::Modal,
            self.batch.is_open(),
        );
        sync_surface(
            &mut self.surfaces,
            SURFACE_ID_ASK_QUESTIONS,
            SurfaceKind::Modal,
            self.ask_questions.is_open(),
        );

        // ── Utility-overlay band (`ZBand::UtilityOverlay`, rank 1) ──────
        // Both cards are registered with their **live host rectangle**, not
        // an empty region list, because `UIF-MOV-003` needs
        // `SurfaceRegistry::route_pointer` to answer `Surface` for a point
        // inside the card and `Workspace` for a point outside it. That is
        // the structural form of "no scrim": the registry, not a
        // full-screen blocker, decides what the card owns.
        //
        // The `open` flag still comes from the authoritative `OverlayState`
        // field rather than from the host. The index stays derived from the
        // truth it mirrors, exactly as every other band here — the host
        // supplies geometry only, and never decides what gets registered.
        sync_surface_with_regions(
            &mut self.surfaces,
            SURFACE_ID_AGENT_DEBUG,
            SurfaceKind::MovableCard,
            self.debug.is_open(),
            self.debug_movable
                .as_ref()
                .map_or_else(Vec::new, |host| vec![host.card()]),
        );
        // `logs_visible` is the mirror `AppState::sync_movable_hosts` writes
        // from `BackgroundLogsViewModel::visible`, because the log viewer's
        // visibility has always lived on the view-model instead of on a
        // reducer-held field. Mirroring it keeps `sync_surfaces` a pure
        // function of `OverlayState`, which is its standing contract.
        sync_surface_with_regions(
            &mut self.surfaces,
            SURFACE_ID_LOGS,
            SurfaceKind::MovableCard,
            self.logs_visible,
            self.logs_movable
                .as_ref()
                .map_or_else(Vec::new, |host| vec![host.card()]),
        );
        sync_surface(
            &mut self.surfaces,
            SURFACE_ID_FIND_DIALOG,
            SurfaceKind::MovableCard,
            self.find_open,
        );
    }

    /// Closes the **top-most** open floating layer, one layer per call
    /// (UI-056 — "the dialog shall provide a `Close` action (button and
    /// `Esc` keypress …) that hides the dialog without persisting further
    /// state").
    ///
    /// Returns the name of the layer it closed, or `None` when nothing was
    /// open. The name is a diagnostic identifier for logs and tests, not
    /// user-facing text — the UI strings live in `crate::ui::strings`.
    ///
    /// # The rule
    ///
    /// One `Esc` dismisses exactly one surface, walking the derived
    /// [`SurfaceRegistry`] through
    /// [`escape_with_pre_rank`] in `UIF-WIN-003` order: the Pre-Rank drag
    /// ledger first, then by descending `hoarfrost::surface::zorder::ZBand::escape_rank`
    /// — and within a rank, the top of the band first.
    ///
    /// `Menu` is rank **3**, `Modal` rank **2**, `UtilityOverlay` rank
    /// **1** — note that band index and escape rank are *not* the same
    /// ordering (`ZBand::Menu` is band index 2 but rank 3), which is
    /// precisely the distinction this function used to get wrong.
    ///
    /// # The escape-rank bug this replaced (INT-2)
    ///
    /// The previous implementation was a hardcoded eight-branch `if`-chain
    /// that unwound in this order:
    ///
    /// `Batch` → `Attributions` → `About` → `Tools` → **`AgentDebug`** →
    /// `Dialog` → **`Editor`** → `ContextMenu` → `hamburger`
    ///
    /// Two of those steps contradict `UIF-WIN-003`, which unwinds
    /// *menus before dialogs* and *never a modeless utility card ahead of
    /// a blocking modal*:
    ///
    /// * **`Editor` (Modal, rank 2) closed ahead of `ContextMenu`
    ///   (MenuCard, rank 3).** A menu sits above the surface it was opened
    ///   from; the menu's owner is what the user is looking at *through*
    ///   the menu. Dismissing the owner while its menu is still up throws
    ///   away the context the menu was opened in. `Esc` over an open
    ///   editor with a context menu on top destroyed the editor and left
    ///   the orphan menu.
    /// * **`AgentDebug` (MovableCard, rank 1) closed ahead of `Dialog` /
    ///   `Editor` (rank 2).** A modeless utility overlay must not unwind
    ///   ahead of a blocking modal; the modal is what is holding the user.
    ///
    /// The corrected order for the same fully-open stack is:
    ///
    /// `hamburger` → `ContextMenu` → `Batch` → `About` → `Tools` → `Dialog`
    /// → `Editor` → `AgentDebug`
    ///
    /// (`Attributions` is gone from both lists: the owner's ruling moved the
    /// credits list inside the About card, so there is nothing left between
    /// `Batch` and `About` to unwind.)
    ///
    /// That is what makes `Esc` behave like a native stack: pressing it
    /// over the batch dialog does not also tear down the About window
    /// underneath, a menu on top of a modal is dismissed *first*, and the
    /// modeless debug card is left alone until everything blocking has gone.
    ///
    /// # What `Esc` deliberately does NOT close
    ///
    /// The **docked background-log viewer** ([`OverlayLayer::Logs`]) is
    /// skipped. It is a docked panel, not a modal: it never blocks the
    /// panels beneath it for a *dismissal*, its visibility is application
    /// state owned by `UserCommand::ToggleBackgroundLogs` rather than
    /// reducer-held overlay state, and the user expects it to stay put
    /// while they keep working. It is therefore not in the `Esc` stack at
    /// all — and note it is not even reachable from here, since its
    /// visibility lives on `BackgroundLogsViewModel`, not on
    /// [`OverlayState`].
    ///
    /// The [`OverlayLayer::ContextMenu`] entry is closed whenever the slot
    /// holds a menu. [`mounted_layers`] additionally requires a non-empty
    /// item list before it *mounts* one; that is a render concern, and a
    /// menu slot that is `Some` with no rows is still reducer state worth
    /// clearing rather than leaving stranded.
    ///
    /// # The Pre-Rank step, and why it is wired with no drag to cancel
    ///
    /// `UIF-WIN-003` step 1 is the pointer-captured drag the user is
    /// still holding, and it must settle **before** the rank walk runs —
    /// otherwise the focused surface dismisses while a slider the user is
    /// still holding keeps tracking a pointer nobody is watching. The app
    /// has no framework drag widget yet, so the `cancel_capture` closure
    /// always answers `false` ("nothing to cancel"), which makes the step
    /// a provably clean pass-through today. It is wired now, and tested as
    /// a pass-through, so INT-6 inherits the ordering rather than
    /// re-deriving it — and so the pass-through is not dead code that a
    /// later reader has to trust.
    ///
    /// A `PreRankedEscape::DragCancelled` reports `None` here: the key was
    /// spent on a drag, so no overlay layer closed and there is no layer
    /// name to give. Whether a drag cancel deserves its own reported name
    /// is an INT-6 decision.
    ///
    /// [RUST-020]: mutates only `self`; performs no I/O and publishes no
    /// bus event, which is what keeps the `Esc` reduction thin, and
    /// [FMD-069] keeps the state change on the UI thread that received the
    /// key.
    pub fn close_topmost(&mut self) -> Option<&'static str> {
        self.sync_surfaces();

        // Borrow the closable fields out separately from `surfaces` /
        // `pre_rank` so the registry walk (which needs `&mut` of both)
        // and the field writes the walk performs are disjoint borrows
        // rather than one `&mut self` held across the call.
        let OverlayState {
            context_menu,
            hamburger_open,
            hamburger_cascade,
            hamburger_aim,
            menu_focus,
            hamburger_rects,
            editor,
            dialog,
            dialog_anchor,
            tools,
            options,
            about,
            batch,
            ask_questions,
            debug,
            find_open,
            surfaces,
            pre_rank,
            ..
        } = self;

        let mut closable = ClosableSurfaces {
            context_menu,
            hamburger_open,
            hamburger_cascade,
            hamburger_aim,
            menu_focus,
            hamburger_rects,
            editor,
            dialog,
            dialog_anchor,
            tools,
            options,
            about,
            batch,
            ask_questions,
            debug,
            find_open,
            closed: None,
        };

        let escape = escape_with_pre_rank(
            pre_rank,
            surfaces,
            // No framework drag widget is mounted yet, so there is never a
            // capture to settle. See [`cancel_drag_capture`].
            cancel_drag_capture,
            |surface| closable.unwind(surface),
        );

        match escape {
            // Step 1 spent the key on a drag; no overlay layer closed.
            PreRankedEscape::DragCancelled { .. } => None,
            PreRankedEscape::RankWalked { .. } => {
                if closable.closed.is_none() && self.text_selection.has_any_selection() {
                    self.text_selection.clear();
                }
                closable.closed
            }
        }
    }
}

/// The app-side fields one `Escape` may close, borrowed out of
/// [`OverlayState`] so the registry walk owns `&mut SurfaceRegistry` and
/// `&mut PreRankCoordinator` while these are written independently.
///
/// Dispatch is on the [`SurfaceId`], not the [`SurfaceKind`]: several
/// app surfaces share a kind (`MenuCard` covers both menus, `Modal`
/// covers four cards), so the kind alone cannot say which field to clear.
struct ClosableSurfaces<'a> {
    context_menu: &'a mut Option<ContextMenu>,
    hamburger_open: &'a mut bool,
    hamburger_cascade: &'a mut MenuCascade,
    hamburger_aim: &'a mut AimCorridor,
    menu_focus: &'a mut FocusState,
    hamburger_rects: &'a mut Vec<Rectangle>,
    editor: &'a mut Option<EditorViewModel>,
    dialog: &'a mut DialogState,
    dialog_anchor: &'a mut Option<iced::Point>,
    tools: &'a mut ToolsDialogState,
    options: &'a mut OptionsDialogState,
    about: &'a mut AboutWindowState,
    batch: &'a mut BatchDialogState,
    ask_questions: &'a mut AskQuestionsDialogState,
    debug: &'a mut AgentDebugWindowState,
    find_open: &'a mut bool,
    /// The [`CLOSED_LAYER_*`](CLOSED_LAYER_BATCH) name of the surface that
    /// accepted the walk, once one has.
    closed: Option<&'static str>,
}

impl ClosableSurfaces<'_> {
    /// Answer one `Escape` for one registered surface: close the
    /// app-side field its [`SurfaceId`] names and report the layer
    /// constant back.
    ///
    /// A surface whose field turns out not to be open answers
    /// [`UnwindAnswer::Declined`] rather than pretending to have closed
    /// something, so the walk keeps travelling instead of consuming the
    /// key on a ghost.
    fn unwind(&mut self, surface: &Surface) -> UnwindAnswer {
        let (name, closed_something) = match surface.id().as_str() {
            SURFACE_ID_CONTEXT_MENU => (
                CLOSED_LAYER_CONTEXT_MENU,
                self.context_menu.take().is_some(),
            ),
            SURFACE_ID_HAMBURGER => {
                let was_open = std::mem::take(self.hamburger_open);
                if was_open {
                    // The cascade owns the open cards and the focus trap
                    // they pushed, so dismissing the surface has to unwind
                    // both — a closed surface with a live trap would leave
                    // focus pointing into cards that are no longer mounted.
                    // `Escape` deliberately closes the **whole** tree here
                    // rather than `close_deepest`: one keypress, one
                    // surface is the `UIF-WIN-003` rule this walk
                    // implements, and stepping out one submenu level per
                    // `Esc` would fork that behaviour from the registry's.
                    self.hamburger_cascade.close_tree(self.menu_focus);
                    self.hamburger_rects.clear();
                    // The corridor indexes the root card's rows, so its
                    // trigger index dies with the card. Left behind, the
                    // next menu that happened to put a submenu on the
                    // same row would be answered `Preserve` and never
                    // open on hover.
                    self.hamburger_aim.reset();
                }
                (CLOSED_LAYER_HAMBURGER, was_open)
            }
            // `UIF-MOD-002`: an `Escape` over a dirty editor must not
            // discard it. The guard consumes the key here — the editor
            // stays mounted and the discard confirmation is now the top
            // of the modal band, so the *next* `Escape` closes that and
            // leaves the buffer alone. Letting the key travel on instead
            // would close something the user was not aiming at.
            SURFACE_ID_EDITOR => {
                if !guard_editor_leave(
                    self.editor,
                    self.dialog,
                    self.dialog_anchor,
                    crate::ui_iced::editor::LeaveGesture::Escape,
                ) {
                    return UnwindAnswer::Unwound;
                }
                (CLOSED_LAYER_EDITOR, self.editor.take().is_some())
            }
            SURFACE_ID_DIALOG => (CLOSED_LAYER_DIALOG, self.dialog.close()),
            SURFACE_ID_TOOLS => (CLOSED_LAYER_TOOLS, self.tools.close()),
            SURFACE_ID_OPTIONS => {
                if self.options.has_active_item_editor() {
                    self.options.cancel_active_item_editor();
                    return UnwindAnswer::Unwound;
                }
                (CLOSED_LAYER_OPTIONS, self.options.close())
            }
            SURFACE_ID_ABOUT => (CLOSED_LAYER_ABOUT, self.about.close()),
            SURFACE_ID_BATCH => (CLOSED_LAYER_BATCH, self.batch.close()),
            SURFACE_ID_ASK_QUESTIONS => (
                CLOSED_LAYER_ASK_QUESTIONS,
                self.ask_questions.cancel_if_open(),
            ),
            SURFACE_ID_AGENT_DEBUG => (CLOSED_LAYER_AGENT_DEBUG, self.debug.close()),
            SURFACE_ID_FIND_DIALOG => (CLOSED_LAYER_FIND_DIALOG, std::mem::take(self.find_open)),
            // The Background Operations Log is registered for z-order and
            // click-promotion in Band 1, but is deliberately **not** in the
            // `Esc` stack: its visibility is application state owned by
            // `UserCommand::ToggleBackgroundLogs`, not reducer-held
            // overlay state, and `OverlayState` carries no field for it to
            // clear.
            //
            // Declining with `CannotUnwind` rather than falling through to
            // the catch-all below is the point: the catch-all means "the
            // two halves are wired wrong", whereas this says the surface is
            // open, known, and refuses the key on purpose. The key keeps
            // travelling, exactly as `test_close_topmost_never_closes_the_
            // docked_logs_panel` and
            // `test_escape_pressed_does_not_close_the_docked_logs_panel`
            // require.
            SURFACE_ID_LOGS => {
                return UnwindAnswer::Declined(DeclineReason::CannotUnwind);
            }
            // `sync_surfaces` is the only writer of this index, so an
            // unknown id means the two halves are wired wrong — not a
            // user-facing state worth inventing a layer name for.
            _ => return UnwindAnswer::Declined(DeclineReason::CannotUnwind),
        };

        if closed_something {
            self.closed = Some(name);
            UnwindAnswer::Dismissed
        } else {
            UnwindAnswer::Declined(DeclineReason::NotOpen)
        }
    }
}

/// Applies the inline editor's unsaved-edit guard (`UIF-MOD-002`) to one
/// leave gesture, and raises the discard confirmation when it refuses.
///
/// **This is the single place the editor's dirty flag is consulted on the
/// way out.** Both dismiss paths call it — the `Escape` rank walk through
/// [`ClosableSurfaces::unwind`], and the scrim click through
/// `crate::ui_iced::update::leave_editor` — and both ask the same
/// [`guard_leave`] rule, so neither can drift into answering a dirty
/// buffer differently from the other.
///
/// Returns `true` when the caller may take (drop) the editor, and `false`
/// when the gesture was refused — in which case the discard confirmation
/// has been opened in `dialog` in the caller's place and the caller must
/// consume the gesture without closing anything.
///
/// With no editor open it answers `true` rather than inventing a refusal:
/// there is nothing to guard, and the caller's own `take()` is what
/// reports "was not open anyway".
///
/// [RUST-020]: mutates only the dialog fields handed in; no I/O, no bus
/// publish, which is what keeps both dismiss paths reduction-safe.
pub(crate) fn guard_editor_leave(
    editor: &Option<EditorViewModel>,
    dialog: &mut DialogState,
    dialog_anchor: &mut Option<iced::Point>,
    gesture: crate::ui_iced::editor::LeaveGesture,
) -> bool {
    use crate::ui_iced::editor::{LeaveDecision, guard_leave};

    let Some(vm) = editor.as_ref() else {
        return true;
    };

    match guard_leave(vm.is_dirty(), gesture) {
        LeaveDecision::Proceed => true,
        LeaveDecision::AskBeforeDiscarding => {
            dialog.open(DialogKind::DiscardEditorChanges {
                path: vm.path().to_path_buf(),
            });
            // Centred, not cursor-anchored: this dialog was summoned by a
            // keypress or a scrim click over a card that already fills
            // most of the window, not by a pointer action on a tree row.
            // `None` is what `resolve_dialog_anchor` reads as
            // keyboard-invoked.
            *dialog_anchor = None;
            false
        }
    }
}

/// One floating-window layer of the overlay host, bottom-most first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayLayer {
    /// The floating tree / tab context menu.
    ContextMenu,
    /// The inline editor modal.
    Editor,
    /// A small name-entry / move / delete-confirmation dialog.
    Dialog,
    /// The background-process log viewer.
    Logs,
    /// The agent debug window.
    AgentDebug,
    /// The modeless in-document find bar (Ctrl+F).
    FindDialog,
    /// The tools dialog.
    Tools,
    /// The Options dialog.
    Options,
    /// The About window, third-party credits list included.
    About,
    /// The batch prompt-processing dialog.
    Batch,
    /// The interactive `ask_questions` modal dialog (topmost).
    AskQuestions,
}

/// Layer name [`OverlayState::close_topmost`] reports for the interactive
/// `ask_questions` modal ([UI-056]).
pub const CLOSED_LAYER_ASK_QUESTIONS: &str = "ask_questions";

/// Layer name [`OverlayState::close_topmost`] reports for the batch
/// prompt-processing dialog ([UI-056]).
pub const CLOSED_LAYER_BATCH: &str = "batch";

/// Layer name [`OverlayState::close_topmost`] reports for the About window
/// ([UI-056]).
pub const CLOSED_LAYER_ABOUT: &str = "about";

/// Layer name [`OverlayState::close_topmost`] reports for the tools dialog
/// ([UI-056], UI-051..UI-060).
pub const CLOSED_LAYER_TOOLS: &str = "tools";

/// Layer name [`OverlayState::close_topmost`] reports for the Options dialog
/// ([UI-056]).
pub const CLOSED_LAYER_OPTIONS: &str = "options";

/// Layer name [`OverlayState::close_topmost`] reports for the agent debug
/// window ([UI-056], UI-048).
pub const CLOSED_LAYER_AGENT_DEBUG: &str = "agent_debug";

/// Layer name [`OverlayState::close_topmost`] reports for the in-document find
/// overlay (Ctrl+F).
pub const CLOSED_LAYER_FIND_DIALOG: &str = "find_dialog";

/// Layer name [`OverlayState::close_topmost`] reports for the small
/// name-entry / move / delete-confirmation dialog ([UI-056]).
pub const CLOSED_LAYER_DIALOG: &str = "dialog";

/// Layer name [`OverlayState::close_topmost`] reports for the inline editor
/// modal ([UI-056], UI-045).
pub const CLOSED_LAYER_EDITOR: &str = "editor";

/// Layer name [`OverlayState::close_topmost`] reports for the floating tree
/// / tab context menu ([UI-056]).
pub const CLOSED_LAYER_CONTEXT_MENU: &str = "context_menu";

/// Layer name [`OverlayState::close_topmost`] reports for the top-bar
/// hamburger menu ([UI-056]).
pub const CLOSED_LAYER_HAMBURGER: &str = "hamburger";

// ---------------------------------------------------------------------------
// Framework surface identities (INT-2)
// ---------------------------------------------------------------------------
//
// Registry keys for the derived [`SurfaceRegistry`] index, one per
// closable layer. They are **diagnostic identities**, not user-facing text
// and not `iced::widget::Id`s — the widget ids the reducer addresses live
// in the module that owns the widget (§5 of `src/app/AGENTS.md`). Kept as
// `&'static str` consts so no literal is repeated at a call site
// ([RUST-021]) and so the id a surface is registered under and the id the
// escape walk dispatches on cannot drift apart.

/// Registry id for the floating tree / tab context menu (`MenuCard`).
pub const SURFACE_ID_CONTEXT_MENU: &str = "overlay.context_menu";

/// Registry id for the top-bar hamburger menu (`MenuCard`).
pub const SURFACE_ID_HAMBURGER: &str = "overlay.hamburger";

/// Registry id for the inline editor modal (`Modal`).
pub const SURFACE_ID_EDITOR: &str = "overlay.editor";

/// Registry id for the small name-entry / move / delete-confirmation
/// dialog (`InputDialog`).
pub const SURFACE_ID_DIALOG: &str = "overlay.dialog";

/// Registry id for the tools dialog (`Modal`).
pub const SURFACE_ID_TOOLS: &str = "overlay.tools";

/// Registry id for the Options dialog (`Modal`).
pub const SURFACE_ID_OPTIONS: &str = "overlay.options";

/// Registry id for the About window (`Modal`).
///
/// The third-party credits list has **no id of its own**: it is a region of
/// the About card, so it shares this surface, this band slot and this
/// dismissal.
pub const SURFACE_ID_ABOUT: &str = "overlay.about";

/// Registry id for the batch prompt-processing dialog (`Modal`).
pub const SURFACE_ID_BATCH: &str = "overlay.batch";

/// Registry id for the interactive `ask_questions` modal (`Modal`).
pub const SURFACE_ID_ASK_QUESTIONS: &str = "overlay.ask_questions";

/// Registry id for the agent debug window (`MovableCard`).
pub const SURFACE_ID_AGENT_DEBUG: &str = "overlay.agent_debug";

/// Registry id of the Background Operations Log's movable Band-1 card
/// (`UIF-MOV-001`, INT-6).
///
/// Registered so the card takes part in z-order and click-promotion inside
/// `ZBand::UtilityOverlay` alongside
/// [`SURFACE_ID_AGENT_DEBUG`]. Registration is
/// **not** the same thing as closability here — see the explicit
/// `ClosableSurfaces::unwind` arm for this id, which declines the key.
pub const SURFACE_ID_LOGS: &str = "overlay.logs";

/// Registry id of the modeless in-document find overlay (Ctrl+F).
pub const SURFACE_ID_FIND_DIALOG: &str = "overlay.find_dialog";

/// Returns the Band-1 movable utility draw order (`[bottom, top]`) derived
/// from [`OverlayState::surfaces`], so click-to-raise visually promotes the
/// clicked card above the other.
#[must_use]
pub fn band1_order(overlay: &OverlayState) -> [OverlayLayer; 2] {
    let mut logs_pos = None;
    let mut debug_pos = None;
    for (idx, surface) in overlay.surfaces.surfaces().iter().enumerate() {
        match surface.id().as_str() {
            SURFACE_ID_LOGS => logs_pos = Some(idx),
            SURFACE_ID_AGENT_DEBUG => debug_pos = Some(idx),
            _ => {}
        }
    }
    match (logs_pos, debug_pos) {
        (Some(l), Some(d)) if l > d => [OverlayLayer::AgentDebug, OverlayLayer::Logs],
        _ => [OverlayLayer::Logs, OverlayLayer::AgentDebug],
    }
}

/// The z-ordered set of showing layers, bottom-most first.
///
/// The order is the draw order: the context menu sits above the panels, the
/// editor above that, then the small dialogs, the Band-1 movable cards
/// ordered by [`band1_order`], the find dialog, the tools dialog, options,
/// about, batch, and ask-questions last.
///
/// [RUST-020]: pure.
#[must_use]
pub fn mounted_layers(overlay: &OverlayState, models: &ViewModels) -> Vec<OverlayLayer> {
    let mut layers = Vec::new();
    if overlay.context_menu.is_some() {
        layers.push(OverlayLayer::ContextMenu);
    }
    if overlay.editor.is_some() {
        layers.push(OverlayLayer::Editor);
    }
    if overlay.dialog.is_open() {
        layers.push(OverlayLayer::Dialog);
    }
    for card in band1_order(overlay) {
        match card {
            OverlayLayer::Logs if models.logs.visible => layers.push(OverlayLayer::Logs),
            OverlayLayer::AgentDebug if models.debug.visible => {
                layers.push(OverlayLayer::AgentDebug)
            }
            _ => {}
        }
    }
    if models.find.open {
        layers.push(OverlayLayer::FindDialog);
    }
    if overlay.tools.is_open() {
        layers.push(OverlayLayer::Tools);
    }
    if overlay.options.is_open() {
        layers.push(OverlayLayer::Options);
    }
    if overlay.about.is_about() {
        layers.push(OverlayLayer::About);
    }
    if overlay.batch.is_open() {
        layers.push(OverlayLayer::Batch);
    }
    if overlay.ask_questions.is_open() {
        layers.push(OverlayLayer::AskQuestions);
    }
    layers
}
