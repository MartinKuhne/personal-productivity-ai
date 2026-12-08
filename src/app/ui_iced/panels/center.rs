//! Center panel — the document tab strip and the viewer area
//! (UI-026..UI-034, UI-048, UI-049).
//!
//! Like [`top`](super::top) and [`left`](super::left), the panel is a
//! **pure view**: it renders a [`CenterPanelViewModel`] snapshot into an
//! [`iced::Element`] of [`Message`] and *emits* [`Message::Command`] for
//! user intent. It never touches the `UserCommand` bus, never reads a file
//! and never mutates `FastMdApp` — the reducer does all of that, so every
//! intent is self-contained and replayable.
//!
//! # Shape
//!
//! ```text
//! [ note.md × ][ other.md × ][ notes.md × ]    <- hoarfrost TabStrip (UI-049)
//! ┌──────────────────────────────────────────┐
//! │ document viewer area                     │
//! └──────────────────────────────────────────┘
//! ```
//!
//! The strip is **always allocated**, including when no tab is open (it is
//! then an empty band) and including when the agent session owns the pane —
//! the band's shape never changes across those transitions.
//!
//! # Tab interactions → messages
//!
//! | Interaction | Emitted |
//! | --- | --- |
//! | left-click tab label | `Command(SelectFile { path, multi: false })` |
//! | middle-click tab | `Command(CloseTab(index))` |
//! | `×` button | `Command(CloseTab(index))` |
//! | right-click tab | `Tab(ContextMenuOpened { index })` |
//! | pointer motion over the app | `Layout(CursorMoved { point })` (root-space menu anchor) |
//!
//! **Tab selection is a command, not view state.** The panel keeps no active
//! tab index of its own — the active tab *is* `selection().selected_file()`,
//! so a click emits the `SelectFile` intent and the active flag is derived
//! from the snapshot. There is deliberately no
//! `TabMessage::TabSelected` variant ([`message`](crate::ui_iced::message)
//! routing rule 1).
//!
//! # Native `hoarfrost::composite::tab_strip::TabStrip` integration
//!
//! The tab strip itself is rendered through
//! [`hoarfrost::composite::tab_strip::TabStrip`], backed by a
//! [`TabStripModel`] snapshot
//! built into [`CenterPanelViewModel::tab_strip`]. `hoarfrost` provides:
//!
//! * the `36px` (`size.control.lg`) recessed `surface.sunken` track with a
//!   `1px` `border.subtle` border;
//! * the `surface.overlay` active tab fill, `accent.border` `2px` top accent
//!   indicator, `SemiBold` active title label, and `border.strong` perimeter;
//! * `[TAB_MIN_WIDTH, TAB_MAX_WIDTH]` (`96..=220px`) width clamping inside a
//!   horizontal scrollable container;
//! * the `24×24px` (`size.hit_target.min`) close button target with `14px`
//!   close glyph and independent hover styling;
//! * full-path hover tooltips (`Tooltip`).
//!
//! Two spec-drift notes are recorded per [RUST-041]:
//!
//! * **Unsaved-changes marker and dirty-close guard (UI-027/UI-029, §4.4.1 slot
//!   2, `UIF-TAB-003`).** `is_dirty` and `is_pinned` are kept `false` under
//!   this app's editing model: the only thing that edits a document is
//!   [`editor`](crate::ui_iced::editor), which is a scrimmed, focus-trapped
//!   **modal** surface (`SURFACE_ID_EDITOR`) that
//!   [`guard_leave`](crate::ui_iced::editor::guard_leave) refuses to close
//!   while dirty — so while a buffer is dirty the tab strip is behind the
//!   scrim, and when the modal closes the buffer is saved or explicitly
//!   discarded. `UIF-TAB-003`'s dirty-close guard is satisfied by substitution
//!   through `UIF-MOD-002`.
//! * **Inactive-tab hover chrome (§4.4.1 / §4.4.2).** `hoarfrost 0.14.1`'s
//!   `TabStrip` passes `is_hovered: false` to `resolve_tab_style` internally,
//!   so inactive-tab hover chrome is deferred upstream rather than tracked in
//!   app overlay state.
//!
//! # Tab context menu (UI-026..UI-034)
//!
//! [`tab_context_menu_items`] is the single definition of the tab menu. It
//! emits [`ContextRow`]s in §4.9.1's **group order**: **Tab Lifecycle** (Close
//! Tab, Close Others, Close All Tabs), then **Edit & Automation** (Edit, Open
//! in Editor, then the VFS-121 note skills), then **Location** (Copy path,
//! Show in File Explorer).
//!
//! **UI-033 "Format Markdown" is not a `UserCommand`.** It is a seeded
//! VFS-121 *note skill* (`Skills/Note/FormatMarkdown.md`) whose click reads
//! the skill file and publishes
//! `UserCommand::RunSkillPrompt { content, target_dir: None, target_file }`.
//! A pure view may not read files, so the row emits the **existing**
//! [`TreeMessage::SkillRunRequested`](crate::ui_iced::message::TreeMessage::SkillRunRequested)
//! deferred-intent variant — the same one
//! the file-tree's note-skill rows emit. Reusing it rather than adding a
//! `TabMessage` twin keeps UI-034's "consistent behaviour across both menu
//! locations" and keeps `TabMessage: Copy` intact. The reducer routes both
//! variants through one handler.
//!
//! # UI-048 — the thinking delimiter
//!
//! The `🤔…🤔` extraction is NOT a center-panel concern: it lives in
//! `AgentTranscript::apply_event` / `split_thinking_and_content`
//! (`src/app/ui/agent/transcript.rs`) and in the agent's response formatter
//! (AGENT-022). What the center panel owns is the *gate* — show the
//! "Thinking Process" block only when the buffer is non-empty — expressed
//! here as the pure [`thinking_section_visible`].
//!
//! # Framework-free `UserCommand` constructors
//!
//! This module owns four framework-free `UserCommand` constructors
//! ([`clear_agent_session_command`], [`apply_tab_close_click`],
//! [`apply_tab_close_others_click`], [`apply_tab_close_all_click`]). Every
//! one is a pure `usize`/`() → UserCommand` constructor with **no framework
//! type** in its signature or body, so the view and the reducer call exactly
//! the same code.
//!
//! Unit tests live in the sibling `center_tests.rs` sidecar.

#[cfg(test)]
#[path = "center_tests.rs"]
mod tests;

use std::path::{Path, PathBuf};

use iced::widget::{Column, Row, container, scrollable, text};
use iced::{Alignment, Background, Element, Length};

use hoarfrost::composite::tab_strip::{
    self as hf_tab_strip, TabItem as HfTabItem, TabStrip, TabStripModel,
};
use hoarfrost::token::space;
use hoarfrost::token::typography::{self, TypeRung};
use hoarfrost::widget::button::ButtonVariant;
use hoarfrost::widget::button_widget::Button;

use crate::bus::events::user_command::UserCommand;
use crate::config::SkillFile;
use crate::ui::app::FastMdApp;
use crate::ui::strings;
use crate::ui::theme::Palette;
use crate::ui_iced::context_menu::{
    ContextGroup, ContextRow, KEY_CLOSE_ALL_TABS, KEY_CLOSE_OTHERS, KEY_CLOSE_TAB, KEY_COPY_PATH,
    KEY_EDIT, KEY_OPEN_IN_EDITOR, KEY_SHOW_IN_EXPLORER,
};
use crate::ui_iced::message::{Message, TabMessage};

use super::left::note_skill_files;

// Framework-free `UserCommand` constructors owned by this module. Each is a
// pure `usize`/`()`→[`UserCommand`] constructor with no framework type in
// its signature or body, so the view and the reducer call exactly the same
// code.

/// Purpose: Creates a `UserCommand` to clear all agent-related session state.
/// Inputs: None
/// Outputs: `UserCommand::ClearAgentSession`
/// Purity: Pure (returns command, no state mutation).
/// Preconditions: None.
/// Postconditions: Returns command that, when executed, hides agent results, clears history and text buffers, and cancels any running agent.
#[must_use]
pub fn clear_agent_session_command() -> UserCommand {
    UserCommand::ClearAgentSession
}

/// Purpose: Applies the side effect of clicking the tab close `×`
/// button in the center panel.
/// Inputs: i (the index of the tab to close, as it appeared in the tab
/// strip on the frame the button was clicked)
/// Outputs: the `UserCommand::CloseTab` intent for that index.
/// Purity: Pure (returns command, no state mutation).
/// Preconditions: None — `i` is bounds-checked inside the executor; an
/// out-of-range index is a silent no-op.
/// Postconditions: Returns the command that, when executed, removes the tab
/// at that index; if the closed tab was the selected file the selection
/// falls back to the new last tab (or `None` if no tabs remain).
#[must_use]
pub fn apply_tab_close_click(i: usize) -> UserCommand {
    UserCommand::CloseTab(i)
}

/// The intent for "Close Other Tabs" on the tab at index `i`.
#[must_use]
pub fn apply_tab_close_others_click(i: usize) -> UserCommand {
    UserCommand::CloseOtherTabs(i)
}

/// The intent for "Close All Tabs".
#[must_use]
pub fn apply_tab_close_all_click() -> UserCommand {
    UserCommand::CloseAllTabs
}

/// The type rung a tab label sits on — `type.ui_compact` (`UIF-TOK-004`).
///
/// §4.4.1 prices the tab's title label at `13px`, and §2.4 names
/// `type.ui_compact` as the dense-list rung that carries tab labels. It is
/// held as a whole [`TypeRung`] rather than a bare size because the tab needs
/// three things out of it: the point size, the authoritative 18 px line box,
/// and the weight the *active* label promotes to (§4.4.2 "13px SemiBold"
/// active / "13px Regular" inactive) — and `UI_COMPACT` permits all four
/// weights, so the promotion never leaves the scale.
pub const TAB_RUNG: TypeRung = typography::UI_COMPACT;

/// Logical point size of a tab label — `type.ui_compact` (`UIF-TOK-004`).
///
/// **Value unchanged at 13.** The old constant was a hand-written `13.0`
/// described as "the nearest whole point to the 12.5 px default body size";
/// that number happens to *be* the `ui_compact` rung, so the movement here is
/// the binding, not the pixels.
pub const TAB_TEXT_SIZE: f32 = TAB_RUNG.size;

/// Height of the **tab-strip band** — [`hf_tab_strip::TAB_STRIP_HEIGHT`]
/// (`size.control.lg`, 36px, `UIF-TOK-002`, `UIF-TAB-001`).
pub const STRIP_HEIGHT: f32 = hf_tab_strip::TAB_STRIP_HEIGHT;

/// The rung the viewer's prose sits on — `type.body` (`UIF-TOK-004`).
///
/// Held as a rung for the same reason [`TAB_RUNG`] is: the viewer needs the
/// size *and* the authoritative 20 px line box, and binding both to one
/// constant is what stops a size retune leaving a line height behind that no
/// longer matches it.
pub const BODY_RUNG: TypeRung = typography::BODY;

/// The rung the center panel's header lines sit on — `type.title_sm`
/// (`UIF-TOK-004`).
///
/// Both the document-title placeholder and the agent-session band's header
/// are panel headers, so they share one rung and one line box.
pub const HEADER_RUNG: TypeRung = typography::TITLE_SM;

/// Logical point size of the document title in the viewer area —
/// `type.title_sm` (`UIF-TOK-004`).
///
/// **Movement: 18 → 16 (−2).** `18` is not a rung: `TITLE_SM` is 16 and
/// `TITLE_MD` is 20, so nothing on the scale produced that number, and the
/// whole point of the rung system is that off-scale sizes are illegal.
/// `TITLE_MD` was rejected because §2.4 reserves it for *document H2
/// headings* and the About header — this is the pane's title line, not a
/// heading inside the document. `TITLE_SM` is the rung §2.4 gives to panel
/// section titles and "side sheet / empty-state headlines", which is what
/// this placeholder is.
pub const DOCUMENT_TITLE_SIZE: f32 = HEADER_RUNG.size;

/// Logical point size of the agent-session header — `type.title_sm`
/// (`UIF-TOK-004`).
///
/// **Movement: 18 → 16 (−2).** The same off-scale `18` as the document
/// title, reached from a different direction and fixed the same way. §2.4
/// assigns `type.title_sm` to "movable overlay headers" and panel section
/// titles; the agent band is a panel header, so it takes that rung. `TITLE_MD`
/// would put a *document-H2* size on a chrome band whose controls are 28 pt
/// tall.
pub const AGENT_HEADER_SIZE: f32 = HEADER_RUNG.size;

/// Logical point size of the agent status and thinking text — `type.body`
/// (`UIF-TOK-004`). Value unchanged at `14`.
pub const AGENT_BODY_SIZE: f32 = BODY_RUNG.size;

/// Logical point size of the empty-state prompt — `type.body`
/// (`UIF-TOK-004`).
///
/// **Movement: 15 → 14 (−1).** `15` is not a rung. `CAPTION` (12) was
/// rejected because the empty-state prompt is the pane's only content and its
/// primary reading voice, not a caption subordinate to something else;
/// `TITLE_SM` (16) was rejected because §2.4's empty-state *headline* is a
/// heading, and this is a one-line prompt string. `BODY` is the document-prose
/// rung the viewer actually carries once the real render lands, so the
/// placeholder now matches the content it stands in for.
pub const EMPTY_STATE_SIZE: f32 = BODY_RUNG.size;

/// Padding inside the document-viewer area — `space.sm` (`UIF-TOK-001`),
/// the standard gap rung used as the pane's inner inset. Value unchanged
/// at `8`.
pub const VIEWER_PADDING: f32 = space::SM;

/// Gap between blocks inside the viewer area — `space.sm` (`UIF-TOK-001`).
///
/// **Movement: 6 → 8 (+2).** `6` is not on the base-4 grid and sits exactly
/// midway between `XS` (4) and `SM` (8). The tie is broken on *role*, the
/// same way INT-7a broke it for `BAND_PADDING`: `SM` is the standard
/// **sibling gap**, `XS` is the compact **inner padding**, and this is a gap
/// between sibling blocks. It also puts the viewer's block rhythm on the
/// same rung as the render path's own
/// [`BLOCK_SPACING`](crate::ui_iced::render::BLOCK_SPACING), whose module
/// doc says it mirrors this constant — so the two stop drifting apart.
pub const VIEWER_SPACING: f32 = space::SM;

/// Stable iced widget id of the document-viewer `scrollable`.
///
/// The reducer needs a stable id to aim a scroll operation at the viewer
/// (e.g. a jump to a heading), and a widget without an explicit id is
/// re-keyed on every rebuild and loses its scroll position. Named once so
/// the view and the reducer cannot drift (§5 id-stability rule, [RUST-021]).
pub const DOCUMENT_VIEWER_SCROLLABLE_ID: &str = "document_viewer_scroll";

/// Stable focus id of the agent-session close button in the tab strip.
///
/// Named once in the module that owns the widget so the view and anything
/// addressing the button later cannot drift (§5 id-stability rule,
/// [RUST-021]).
pub const AGENT_SESSION_CLOSE_BUTTON_ID: &str = "agent_session_close";

/// Stable iced widget id of the tab-strip **band** container.
///
/// The band is the box whose laid-out height every geometry test measures
/// against [`STRIP_HEIGHT`], and whose laid-out right edge is the line the
/// strip must never paint past (defect #16). Named once so the view and
/// anything addressing it later cannot drift (§5 id-stability rule,
/// [RUST-021]).
pub const TAB_STRIP_BAND_ID: &str = "center.tab_strip.band";

/// The title a tab renders: the file name, or the empty string when the path
/// has none (e.g. a bare root).
///
/// This is the same mapping `Tabs::tab_strip` caches; the view cannot call
/// `tab_strip()` because that cache needs `&mut Tabs` while a view model is
/// built from `&FastMdApp`.
///
/// Purity: pure function of `path`.
#[must_use]
pub fn tab_title(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Index of the tab holding `selected`, `None` when the selected file is not
/// open (or nothing is selected).
///
/// The `selected_file() == Some(tab_path)` test is stated once here so the
/// strip and the view model cannot disagree.
///
/// Purity: pure.
#[must_use]
pub fn active_tab_index(paths: &[PathBuf], selected: Option<&Path>) -> Option<usize> {
    match selected {
        Some(path) => paths.iter().position(|tab| tab == path),
        None => None,
    }
}

/// Builds the tab-strip entries for `paths`, marking the one holding
/// `selected` active.
///
/// Purity: pure.
#[must_use]
pub fn tab_entries(paths: &[PathBuf], selected: Option<&Path>) -> Vec<TabEntry> {
    let active = active_tab_index(paths, selected);
    paths
        .iter()
        .enumerate()
        .map(|(index, path)| TabEntry {
            path: path.clone(),
            title: tab_title(path),
            active: active == Some(index),
        })
        .collect()
}

/// Every tab index except `keep` — the set `Close Others` (UI-028) closes.
///
/// The command itself carries only the kept index and the reducer does the
/// work; this helper exists so the rule is stated once and a future
/// confirmation dialog (UI-029) can enumerate what would close without
/// re-deriving it. A `keep` outside `0..tabs.len()` closes everything,
/// matching the reducer's "nothing was kept" reading.
///
/// Purity: pure.
#[must_use]
pub fn other_tab_indices(tabs: &[TabEntry], keep: usize) -> Vec<usize> {
    (0..tabs.len()).filter(|index| *index != keep).collect()
}

/// The intent a left-click on a tab produces.
///
/// Selecting a tab publishes `UserCommand::SelectFile { path, multi: false }`
/// — never a multi-select, because the tab strip has no modifier semantics.
///
/// Purity: pure.
#[must_use]
pub fn tab_select_command(path: &Path) -> UserCommand {
    UserCommand::SelectFile {
        path: path.to_path_buf(),
        multi: false,
    }
}

/// The message a middle-click or `×` click on tab `index` produces
/// (UI-049, UI-027).
///
/// Purity: pure.
#[must_use]
pub fn tab_close_message(index: usize) -> Message {
    Message::Command(apply_tab_close_click(index))
}

/// The message that opens tab `index`'s context menu (UI-026).
///
/// Purity: pure.
#[must_use]
pub fn tab_context_menu_open_message(index: usize) -> Message {
    Message::Tab(TabMessage::ContextMenuOpened { index })
}

/// The message that dismisses the tab context menu.
///
/// Purity: pure.
#[must_use]
pub fn tab_context_menu_close_message() -> Message {
    Message::Tab(TabMessage::ContextMenuClosed)
}

/// The message the agent-session band's Close button produces: the
/// `ClearAgentSession` intent that hides the session and clears its state.
///
/// Purity: pure.
#[must_use]
pub fn agent_session_close_message() -> Message {
    Message::Command(clear_agent_session_command())
}

/// UI-048 gate: whether the "Thinking Process" block has anything to show.
///
/// The `🤔…🤔` delimiter itself is already resolved upstream by
/// `AgentTranscript::apply_event` / `split_thinking_and_content`
/// (`src/app/ui/agent/transcript.rs`) and the agent's response formatter
/// (AGENT-022); the panel only decides whether the extracted buffer is
/// non-empty.
///
/// Purity: pure function of `thinking`.
#[must_use]
pub fn thinking_section_visible(thinking: &str) -> bool {
    !thinking.is_empty()
}

/// Stable identifier string for an open tab in [`TabStripModel`].
///
/// Uses the document's path string so each open tab has a unique, deterministic
/// identity independent of its position in the strip.
///
/// Purity: pure function of `path`.
#[must_use]
pub fn tab_item_id(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Finds the strip index of the tab matching `id`, or `None` if no tab matches.
///
/// Purity: pure.
#[must_use]
pub fn tab_index_by_id(tabs: &[TabEntry], id: &str) -> Option<usize> {
    tabs.iter().position(|tab| tab_item_id(&tab.path) == id)
}

/// Builds a framework [`TabStripModel`] from the panel's [`TabEntry`] slice and
/// active index.
///
/// Each entry maps to an [`HfTabItem`] carrying its file name as the title and
/// its full path as the hover tooltip. `is_dirty` and `is_pinned` remain `false`
/// under FastMD's modal editing model (`UIF-MOD-002`).
///
/// Purity: pure.
#[must_use]
pub fn tab_strip_model(tabs: &[TabEntry], active_tab: Option<usize>) -> TabStripModel {
    let hf_tabs = tabs
        .iter()
        .map(|tab| {
            HfTabItem::new(tab_item_id(&tab.path), tab.title.clone())
                .with_tooltip(tab.path.display().to_string())
        })
        .collect();
    let active_id = active_tab
        .and_then(|idx| tabs.get(idx))
        .map(|tab| tab_item_id(&tab.path));
    let mru_history = active_id.iter().cloned().collect();

    TabStripModel {
        tabs: hf_tabs,
        active_id,
        mru_history,
    }
}

/// Context-menu rows for the tab at `index`, in menu order (UI-026..UI-033),
/// followed by the VFS-121 note skills.
///
/// `note_skills` is passed in rather than looked up here so the builder stays
/// pure: `list_note_skills()` creates its directories as a side effect,
/// which a per-frame view must not do.
///
/// Purity: pure.
#[must_use]
pub fn tab_context_menu_items(
    index: usize,
    path: &Path,
    note_skills: &[SkillFile],
) -> Vec<ContextRow> {
    let path = path.to_path_buf();
    let mut items = vec![
        ContextRow::new(
            KEY_CLOSE_TAB,
            strings::CLOSE_TAB_MENU,
            ContextGroup::Primary,
            Message::Command(apply_tab_close_click(index)),
        ),
        ContextRow::new(
            KEY_CLOSE_OTHERS,
            strings::CLOSE_OTHERS_MENU,
            ContextGroup::Primary,
            Message::Command(apply_tab_close_others_click(index)),
        ),
        ContextRow::new(
            KEY_CLOSE_ALL_TABS,
            strings::CLOSE_ALL_TABS_MENU,
            ContextGroup::Primary,
            Message::Command(apply_tab_close_all_click()),
        ),
        ContextRow::new(
            KEY_EDIT,
            strings::EDIT_BUTTON,
            ContextGroup::Automation,
            Message::Command(UserCommand::OpenInEditor(path.clone())),
        ),
        ContextRow::new(
            KEY_OPEN_IN_EDITOR,
            strings::OPEN_IN_EDITOR_ACTION,
            ContextGroup::Automation,
            Message::Command(UserCommand::OpenInEditor(path.clone())),
        ),
    ];

    items.extend(
        note_skills
            .iter()
            .map(|skill| ContextRow::skill(skill, None, &path)),
    );

    items.extend([
        ContextRow::new(
            KEY_COPY_PATH,
            strings::COPY_PATH_ACTION,
            ContextGroup::Management,
            Message::Command(UserCommand::CopyPath(path.clone())),
        ),
        ContextRow::new(
            KEY_SHOW_IN_EXPLORER,
            strings::SHOW_IN_EXPLORER_ACTION,
            ContextGroup::Management,
            Message::Command(UserCommand::ShowInExplorer(path.clone())),
        ),
    ]);

    items
}

/// One open document in the tab strip.
///
/// There is no unsaved-changes field: §4.4.1 slot 2 is not implementable under
/// this app's modal editing model, so the field would be permanently `false`
/// state nothing could observe. See the note at the module header and
/// `doc/planning/tab-strip-dead-space.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabEntry {
    /// The document's full path — what every tab command carries.
    pub path: PathBuf,
    /// The rendered label (the file name).
    pub title: String,
    /// Whether this is the active document.
    pub active: bool,
}

impl TabEntry {
    /// A tab for `path`, titled from its file name.
    #[must_use]
    pub fn new(path: PathBuf, active: bool) -> Self {
        Self {
            title: tab_title(&path),
            path,
            active,
        }
    }
}

/// Everything the center panel needs to render, snapshotted off `FastMdApp`.
///
/// Same contract as [`super::top::TopBarViewModel`] and
/// [`super::left::LeftPanelViewModel`]: the widget tree reads only this
/// struct, which keeps the view unit-testable without a live iced runtime.
#[derive(Clone, Debug, PartialEq)]
pub struct CenterPanelViewModel {
    /// Open tabs, in strip order (UI-049).
    pub tabs: Vec<TabEntry>,
    /// Index of the active tab, `None` when no open document is selected.
    /// Kept alongside the per-tab `active` flag because the reducer wants
    /// the index; both come from the same [`active_tab_index`] call.
    pub active_tab: Option<usize>,
    /// Whether the agent session owns the center pane
    /// (`agent_panel_state.show_results`).
    pub show_agent_session: bool,
    /// The agent's status line text (`agent().state().status`).
    pub agent_status: String,
    /// Whether the agent is currently running. iced 0.14 has no spinner
    /// widget, so the running state is carried through the status text
    /// (see [`super::top`]).
    pub agent_running: bool,
    /// The extracted agent thinking buffer (UI-048), gated by
    /// [`thinking_section_visible`].
    pub thinking: String,
    /// Whether the active document is PDF-backed — the viewer paints the
    /// `pdf_surface` token behind it.
    pub active_pdf_backed: bool,
    /// Note skills offered on the tab context menu (VFS-121), which is
    /// where "Format Markdown" (UI-033) comes from.
    pub note_skills: Vec<SkillFile>,
    /// Framework tab-strip model derived from [`Self::tabs`] and
    /// [`Self::active_tab`].
    pub tab_strip: TabStripModel,
}

impl CenterPanelViewModel {
    /// Snapshots the center panel's inputs off `app`.
    ///
    /// Reads the note-skill folder itself; prefer
    /// [`Self::from_app_with_note_skills`] when the caller already has the
    /// listing.
    pub fn from_app(app: &FastMdApp) -> Self {
        let note_skills = note_skill_files(app);
        Self::from_app_with_note_skills(app, note_skills)
    }

    /// [`Self::from_app`] with the note-skill listing supplied by the caller.
    ///
    /// The same folder backs the left panel's file menu and the tab strip's
    /// context menu, so [`ViewModels::from_app`](crate::ui_iced::app::ViewModels)
    /// reads it once per rebuild and hands the result to both instead of each
    /// panel hitting the directory itself.
    pub fn from_app_with_note_skills(app: &FastMdApp, note_skills: Vec<SkillFile>) -> Self {
        let selected = app.selection().selected_file().cloned();
        let paths = &app.tabs().tabs;
        let active_tab = active_tab_index(paths, selected.as_deref());
        let tabs = tab_entries(paths, selected.as_deref());
        let tab_strip = tab_strip_model(&tabs, active_tab);

        Self {
            tabs,
            active_tab,
            show_agent_session: app.orchestrator.agent_panel_state.show_results,
            agent_status: app.agent().state().status.clone(),
            agent_running: app.agent().state().running,
            thinking: app.orchestrator.agent_transcript.thinking.clone(),
            active_pdf_backed: selected
                .as_deref()
                .is_some_and(|path| app.pdf_backing_tracker().is_pdf_backed(path)),
            note_skills,
            tab_strip,
        }
    }

    /// The active tab, `None` when nothing is selected or no tab matches.
    #[must_use]
    pub fn active_tab_entry(&self) -> Option<&TabEntry> {
        self.active_tab.and_then(|index| self.tabs.get(index))
    }

    /// Whether the tab strip has any tab open.
    #[must_use]
    pub fn has_tabs(&self) -> bool {
        !self.tabs.is_empty()
    }

    /// The context-menu rows for the tab at `index`; empty for an index that
    /// is not open, so a stale menu request renders nothing.
    #[must_use]
    pub fn menu_items_for(&self, index: usize) -> Vec<ContextRow> {
        match self.tabs.get(index) {
            Some(tab) => tab_context_menu_items(index, &tab.path, &self.note_skills),
            None => Vec::new(),
        }
    }

    /// Whether the UI-048 thinking block renders for this snapshot.
    #[must_use]
    pub fn show_thinking(&self) -> bool {
        thinking_section_visible(&self.thinking)
    }
}

/// Renders the center panel from a view-model snapshot.
///
/// Emitted messages:
/// * tab left-click → [`Message::Command`] `SelectFile { multi: false }`
/// * tab middle-click / `×` → [`Message::Command`] `CloseTab(index)`
/// * tab right-click → [`Message::Tab`] `ContextMenuOpened { index }`
/// * pointer motion → [`Message::Layout`] `CursorMoved` (the menu anchor)
/// * agent-session Close → [`Message::Command`] `ClearAgentSession`
///
/// The tab strip is always allocated; the viewer area below it is always
/// allocated too, showing the empty-state prompt when no document is active.
pub fn center_panel(view_model: &CenterPanelViewModel) -> Element<'_, Message> {
    center_panel_rendered(view_model, None)
}

/// The center panel with a pre-rendered document body in the viewer area.
///
/// Same chrome as [`center_panel`]; the rendered element replaces the
/// placeholder title inside the always-allocated scrollable. The body is
/// passed in rather than held on the view-model because
/// [`crate::ui_iced::render::render_document`] produces an
/// `Element<'static, Message>`, and `Element` is neither `Clone` nor
/// `Debug` — a snapshot struct could not own one.
///
/// `None` keeps the placeholder behaviour, which is what the empty state
/// (no open tab) renders.
pub fn center_panel_rendered<'a>(
    view_model: &'a CenterPanelViewModel,
    document: Option<iced::Element<'static, Message>>,
) -> Element<'a, Message> {
    let body: Element<'a, Message> = if view_model.show_agent_session {
        agent_session_area(view_model)
    } else {
        Column::with_children(vec![
            tab_strip(view_model),
            viewer_area(view_model, document),
        ])
        .height(Length::Fill)
        .into()
    };

    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// The tab-strip band rendered through
/// [`hoarfrost::composite::tab_strip::TabStrip`]. An empty snapshot renders
/// the same recessed 36px track with no tabs, so the strip's shape never
/// changes (UI-049).
fn tab_strip(view_model: &CenterPanelViewModel) -> Element<'_, Message> {
    let tabs = &view_model.tabs;
    let strip = TabStrip::new(&view_model.tab_strip)
        .with_palette(Palette::pro())
        .on_select_tab(move |id| {
            let path = tab_index_by_id(tabs, &id)
                .map(|idx| tabs[idx].path.as_path())
                .unwrap_or_else(|| Path::new(&id));
            Message::Command(tab_select_command(path))
        })
        .on_close_tab(move |id| {
            let index = tab_index_by_id(tabs, &id).unwrap_or(usize::MAX);
            tab_close_message(index)
        })
        .on_context_menu(move |id, _cursor| {
            let index = tab_index_by_id(tabs, &id).unwrap_or(usize::MAX);
            tab_context_menu_open_message(index)
        });

    container(strip)
        .id(TAB_STRIP_BAND_ID)
        .width(Length::Fill)
        .height(Length::Fixed(STRIP_HEIGHT))
        .into()
}

/// The document-viewer area below the strip.
///
/// The `pdf_surface` frame tints the area for PDF-backed documents; the
/// empty state shows [`strings::NO_FILE_SELECTED_PROMPT`].
fn viewer_area<'a>(
    view_model: &'a CenterPanelViewModel,
    document: Option<iced::Element<'static, Message>>,
) -> Element<'a, Message> {
    let palette = Palette::fastmd_dark();
    let pdf_backed = view_model.active_pdf_backed;

    let body: Element<'a, Message> = match (view_model.active_tab_entry(), document) {
        (Some(_), Some(rendered)) => rendered,
        (Some(tab), None) => document_preview(tab),
        (None, _) => text(strings::NO_FILE_SELECTED_PROMPT)
            .size(EMPTY_STATE_SIZE)
            .line_height(BODY_RUNG.iced_line_height())
            .color(palette.text_muted)
            .into(),
    };

    container(
        scrollable(container(body).width(Length::Fill).padding(VIEWER_PADDING))
            .id(DOCUMENT_VIEWER_SCROLLABLE_ID)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_theme| container::Style {
        background: pdf_backed.then_some(Background::Color(palette.pdf_surface)),
        ..container::Style::default()
    })
    .into()
}

/// The active document's render block — the placeholder.
///
/// The real render (YAML front-matter table, search-aware markdown, FTWA
/// table strategy, task-checkbox toggles) is supplied to
/// [`center_panel_rendered`] by the root view; this is what shows when no
/// rendered body was handed in, so the pane is never blank.
fn document_preview<'a>(tab: &'a TabEntry) -> Element<'a, Message> {
    let palette = Palette::fastmd_dark();

    Column::with_children(vec![
        text(&tab.title)
            .size(DOCUMENT_TITLE_SIZE)
            .line_height(HEADER_RUNG.iced_line_height())
            .font(iced::Font {
                weight: HEADER_RUNG.weight.iced(),
                ..iced::Font::with_name("Fira Sans")
            })
            .color(palette.text_strong)
            .into(),
    ])
    .spacing(VIEWER_SPACING)
    .into()
}

/// The agent-session band that replaces the document view while
/// `show_results` is on.
///
/// Carries the header, the close intent and the UI-048 thinking block. The
/// streaming response markdown and the collapsible disclosure belong to the
/// agent-session render path.
fn agent_session_area(view_model: &CenterPanelViewModel) -> Element<'_, Message> {
    let palette = Palette::fastmd_dark();

    let header = Row::with_children(vec![
        text(strings::AGENT_SESSION_HEADER)
            .size(AGENT_HEADER_SIZE)
            .line_height(HEADER_RUNG.iced_line_height())
            .font(iced::Font {
                weight: HEADER_RUNG.weight.iced(),
                ..iced::Font::with_name("Fira Sans")
            })
            .color(palette.accent_text)
            .into(),
        container(
            Button::new(
                ButtonVariant::Ghost,
                text(strings::AGENT_SESSION_CLOSE_BUTTON)
                    .size(TAB_TEXT_SIZE)
                    .line_height(TAB_RUNG.iced_line_height()),
                agent_session_close_message(),
                AGENT_SESSION_CLOSE_BUTTON_ID,
            )
            .palette(Palette::pro())
            .with_tooltip(strings::AGENT_SESSION_CLOSE_BUTTON),
        )
        .width(Length::Fill)
        .align_right(Length::Shrink)
        .into(),
    ])
    .align_y(Alignment::Center);

    let status = text(format!(
        "{}{}",
        strings::AGENT_STATUS_PREFIX,
        view_model.agent_status
    ))
    .size(AGENT_BODY_SIZE)
    .line_height(BODY_RUNG.iced_line_height())
    .color(palette.text_strong);

    let thinking: Element<'_, Message> = if view_model.show_thinking() {
        Column::with_children(vec![
            text(strings::AGENT_THINKING_PROCESS)
                .size(AGENT_BODY_SIZE)
                .line_height(BODY_RUNG.iced_line_height())
                .color(palette.text_strong)
                .into(),
            text(&view_model.thinking)
                .size(AGENT_BODY_SIZE)
                .line_height(BODY_RUNG.iced_line_height())
                .font(italic_font())
                .color(palette.text_muted)
                .into(),
        ])
        .spacing(VIEWER_SPACING)
        .into()
    } else {
        Column::<Message>::new().into()
    };

    Column::with_children(vec![header.into(), status.into(), thinking])
        .spacing(VIEWER_SPACING)
        .padding(VIEWER_PADDING)
        .into()
}

/// Italic variant of the default UI font — iced's `Text` has no `.italic()`
/// helper, so the style rides on the [`Font`] struct (the same trick as
/// [`super::top::indexing_status_font`]).
fn italic_font() -> iced::Font {
    iced::Font {
        style: iced::font::Style::Italic,
        ..iced::Font::DEFAULT
    }
}
