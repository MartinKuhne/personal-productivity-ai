//! Window, layout, tree, tab, agent, search, theme, render, and boot channel reductions.

use std::path::PathBuf;
use std::sync::Arc;

use hoarfrost::surface::tooltip::TimeMs;
use iced::Task;

use crate::bus::events::user_command::UserCommand;
use crate::error_codes::menu as menu_codes;
use crate::ui::strings;
use crate::ui::tree_search::find_search_results_scoped;
use crate::ui_iced::agent::prompt_input::{PROMPT_INPUT_ID, submit_commands};
use crate::ui_iced::app::{AppState, ContextMenu, TooltipId};
use crate::ui_iced::context_menu::{
    ContextGroup, ContextRow, ContextTarget, KEY_COPY, KEY_CUT, KEY_PASTE, KEY_SELECT_ALL,
};
use crate::ui_iced::logs::ScrollSnapshot;
use crate::ui_iced::message::{
    AgentMessage, BootMessage, LayoutMessage, Message, RenderMessage, SearchMessage,
    SelectionMessage, TabMessage, ThemeMessage, TreeMessage, WindowMessage,
};
use crate::ui_iced::panels::left::ROW_TEXT_SIZE;
use crate::ui_iced::persisted;
use crate::ui_iced::selectable_text::{
    SelectionSurfaceId, grapheme_count, normalize_single_line_paste, remove_grapheme_range,
    slice_graphemes, splice_grapheme_range,
};
use crate::ui_iced::table_width::fira_sans_width;

use super::command_router::{publish_and_drain, visible_directories};
use super::frame_tail::tick_tooltips;
use super::menu::{
    TRIGGER_PROMPT_CONTEXT_MENU, TRIGGER_SELECTION_CONTEXT_MENU, TRIGGER_TAB_CONTEXT_MENU,
    TRIGGER_TREE_CONTEXT_MENU, anchored_cursor_or_origin, close_context_menu, close_hamburger_tree,
};
/// NFR-001/NFR-004 error-code name for a failed font registration.
const FONT_LOAD_ERROR_CODE: &str = "ui_iced.boot.font_load_failed";

/// NFR-004 error-code name for a print request with no background channel.
pub(super) const PRINT_NO_CHANNEL_ERROR_CODE: &str = "ui_iced.file.print_no_channel";

/// Hover delay before showing a pointer-triggered tooltip (`UIF-ATOM-007`).
const TOOLTIP_HOVER_DELAY: std::time::Duration = std::time::Duration::from_millis(400);

/// Window-lifecycle reductions.
pub(super) fn reduce_window(state: &mut AppState, message: WindowMessage) -> Task<Message> {
    match message {
        WindowMessage::CloseRequested(id) => {
            // Unblock any waiting `ask_questions` tool call immediately before
            // the window finishes shutting down.
            state.overlay.ask_questions.cancel_if_open();
            // Phase 1: BEFORE closing, report minimized state and the current
            // window metrics through the chained runtime tasks so the next
            // message can persist + close in one reduction.
            iced::window::is_minimized(id).then(move |minimized| {
                iced::window::size(id).then(move |size| {
                    iced::window::position(id).map(move |position| {
                        Message::Window(WindowMessage::CloseSnapshotCaptured(
                            crate::ui_iced::message::WindowSnapshot {
                                id,
                                minimized: minimized.unwrap_or(false),
                                size,
                                position,
                            },
                        ))
                    })
                })
            })
        }
        WindowMessage::CloseSnapshotCaptured(snapshot) => {
            // Phase 2: FIRST persist, THEN close. Panel widths are
            // copied from the live `PanelLayout` right before serialising.
            // When the window is minimized, skip overwriting window bounds so
            // OS minimized dimensions/sentinel coords cannot break the next
            // launch (`UIF-WIN-001`).
            state.app.persisted_ui_state.left_panel_width = state.app.layout.left_panel_width;
            state.app.persisted_ui_state.right_panel_width = state.app.layout.right_panel_width;
            state.app.persisted_ui_state.agent_prompt_history = state
                .app
                .orchestrator
                .agent_panel_state
                .prompt_history
                .entries()
                .to_vec();
            if snapshot.minimized {
                tracing::info!(
                    "Window is minimized on close; preserving last normal window geometry"
                );
            } else {
                persisted::apply_close_metrics(
                    &mut state.app.persisted_ui_state,
                    snapshot.size,
                    snapshot.position,
                );
            }
            match persisted::save_ui_state(state.storage.as_ref(), &state.app.persisted_ui_state) {
                Ok(path) => tracing::info!(?path, "Persisted UI state saved on close"),
                Err(error) => {
                    tracing::error!(
                        name = persisted::UI_STATE_SAVE_ERROR_CODE,
                        %error,
                        "Failed to persist UI state on close"
                    );
                }
            }
            iced::window::close(snapshot.id)
        }
        WindowMessage::ScaleBaseline(baseline) => {
            // Store the OS baseline; `.scale_factor(...)` composes
            // it with the persisted multiplier per frame.
            state.os_scale = Some(baseline);
            Task::none()
        }
        WindowMessage::Resized { size, .. } => {
            // Keep the logical viewport current, ignoring 0×0 / non-finite
            // minimize events that would collapse pane-resize math. Replay any
            // remembered side-panel widths so the center pane absorbs window
            // width changes instead of stretching the side panes by ratio.
            if size.width.is_finite()
                && size.height.is_finite()
                && size.width > 0.0
                && size.height > 0.0
            {
                state.viewport = size;
                crate::ui_iced::layout::apply_pane_widths(
                    &mut state.panes,
                    &state.band,
                    &state.app.layout,
                    size.width,
                );
            }
            Task::none()
        }
    }
}

/// Pane-geometry and cursor reductions.
pub(super) fn reduce_layout(state: &mut AppState, message: LayoutMessage) -> Vec<Task<Message>> {
    match message {
        LayoutMessage::PaneResized(event) => {
            // Reduce the drag onto the UI-016-clamped widths, replay the
            // CLAMPED ratio into the pane grid, and keep the persisted
            // snapshot consistent for the next close-time save.
            if let Some((split, ratio)) = crate::ui_iced::layout::apply_pane_resize(
                &state.band,
                event,
                state.viewport.width,
                &mut state.app.layout,
            ) {
                state.panes.resize(split, ratio);
                state.app.persisted_ui_state.left_panel_width = state.app.layout.left_panel_width;
                state.app.persisted_ui_state.right_panel_width = state.app.layout.right_panel_width;
            }
            Vec::new()
        }
        LayoutMessage::TreeAutoFit => {
            auto_fit_tree(state);
            Vec::new()
        }
        LayoutMessage::TocAutoFit => {
            auto_fit_toc(state);
            Vec::new()
        }
        LayoutMessage::CursorMoved { point } => {
            state.overlay.cursor = Some(point);
            state.overlay.cursor_slot.set(Some(point));
            Vec::new()
        }
        LayoutMessage::DocumentScrolled {
            offset_y,
            viewport_height,
        } => {
            state.overlay.doc_scroll =
                crate::ui_iced::render::ScrollSnapshot::new(offset_y, viewport_height);
            Vec::new()
        }
        LayoutMessage::TooltipTick { generation } => {
            if generation == state.overlay.tooltip.tick_generation {
                tick_tooltips(state);
            }
            Vec::new()
        }
        LayoutMessage::TooltipHoverEnter { id, tooltip_text } => {
            let now = TimeMs::now();
            let tooltip = &mut state.overlay.tooltip;
            tooltip.tick_generation = tooltip.tick_generation.wrapping_add(1);
            let generation = tooltip.tick_generation;
            let warmth = tooltip.warm_session.warmth_for(now);
            match id {
                TooltipId::SearchTrigger => {
                    tooltip
                        .search_trigger_controller
                        .pointer_enter_warm(now, warmth);
                    tooltip.active_tooltip = Some(TooltipId::SearchTrigger);
                }
                TooltipId::SearchClear => {
                    tooltip
                        .search_clear_controller
                        .pointer_enter_warm(now, warmth);
                    tooltip.active_tooltip = Some(TooltipId::SearchClear);
                }
                TooltipId::ToolsError => {
                    tooltip
                        .tools_error_controller
                        .pointer_enter_warm(now, warmth);
                    tooltip.active_tooltip = Some(TooltipId::ToolsError);
                    if let Some(text) = tooltip_text {
                        tooltip.tools_error_tooltip = Some(text);
                    }
                }
            }
            tick_tooltips(state);
            if !state.overlay.tooltip.visible {
                return vec![Task::perform(
                    crate::ui_iced::timer::delay(TOOLTIP_HOVER_DELAY),
                    move |()| Message::Layout(LayoutMessage::TooltipTick { generation }),
                )];
            }
            Vec::new()
        }
        LayoutMessage::TooltipHoverExit { id } => {
            let tooltip = &mut state.overlay.tooltip;
            tooltip.tick_generation = tooltip.tick_generation.wrapping_add(1);
            match id {
                TooltipId::SearchTrigger => {
                    tooltip.search_trigger_controller.pointer_exit();
                    if tooltip.active_tooltip == Some(TooltipId::SearchTrigger) {
                        tooltip.active_tooltip = None;
                        tooltip.visible = false;
                    }
                }
                TooltipId::SearchClear => {
                    tooltip.search_clear_controller.pointer_exit();
                    if tooltip.active_tooltip == Some(TooltipId::SearchClear) {
                        tooltip.active_tooltip = None;
                        tooltip.visible = false;
                    }
                }
                TooltipId::ToolsError => {
                    tooltip.tools_error_controller.pointer_exit();
                    if tooltip.active_tooltip == Some(TooltipId::ToolsError) {
                        tooltip.active_tooltip = None;
                        tooltip.visible = false;
                    }
                    tooltip.tools_error_tooltip = None;
                    tooltip.tools_error_anchor = None;
                }
            }
            Vec::new()
        }
        LayoutMessage::TooltipFocusEnter { id, tooltip_text } => {
            let now = TimeMs::now();
            let tooltip = &mut state.overlay.tooltip;
            tooltip.tick_generation = tooltip.tick_generation.wrapping_add(1);
            match id {
                TooltipId::SearchTrigger => {
                    tooltip.search_trigger_controller.keyboard_focus_enter(now);
                    tooltip.active_tooltip = Some(TooltipId::SearchTrigger);
                }
                TooltipId::SearchClear => {
                    tooltip.search_clear_controller.keyboard_focus_enter(now);
                    tooltip.active_tooltip = Some(TooltipId::SearchClear);
                }
                TooltipId::ToolsError => {
                    tooltip.tools_error_controller.keyboard_focus_enter(now);
                    tooltip.active_tooltip = Some(TooltipId::ToolsError);
                    if let Some(text) = tooltip_text {
                        tooltip.tools_error_tooltip = Some(text);
                    }
                }
            }
            tick_tooltips(state);
            Vec::new()
        }
        LayoutMessage::TooltipFocusExit { id } => {
            let tooltip = &mut state.overlay.tooltip;
            tooltip.tick_generation = tooltip.tick_generation.wrapping_add(1);
            match id {
                TooltipId::SearchTrigger => {
                    tooltip.search_trigger_controller.keyboard_focus_exit();
                    if tooltip.active_tooltip == Some(TooltipId::SearchTrigger) {
                        tooltip.active_tooltip = None;
                        tooltip.visible = false;
                    }
                }
                TooltipId::SearchClear => {
                    tooltip.search_clear_controller.keyboard_focus_exit();
                    if tooltip.active_tooltip == Some(TooltipId::SearchClear) {
                        tooltip.active_tooltip = None;
                        tooltip.visible = false;
                    }
                }
                TooltipId::ToolsError => {
                    tooltip.tools_error_controller.keyboard_focus_exit();
                    if tooltip.active_tooltip == Some(TooltipId::ToolsError) {
                        tooltip.active_tooltip = None;
                        tooltip.visible = false;
                    }
                    tooltip.tools_error_tooltip = None;
                    tooltip.tools_error_anchor = None;
                }
            }
            Vec::new()
        }
    }
}

/// The left panel's auto-fit-on-dirty transition, reduced from an explicit
/// [`LayoutMessage::TreeAutoFit`] so the width change is replayable.
///
/// The measurement uses the real font-metrics measurer [`fira_sans_width`],
/// which shapes against the same Fira Sans bytes iced renders
/// with (`iced_graphics::text::FIRA_SANS_REGULAR`) rather than a
/// character-count average. Faces we hold no bytes for fall back to
/// `heuristic_width` inside the measurer, so the call is total and never
/// measures the wrong face.
fn auto_fit_tree(state: &mut AppState) {
    let viewport = state.viewport.width;
    if viewport <= 0.0 {
        return;
    }
    let rows = state.models.left.rows.clone();
    let width = crate::ui_iced::panels::left::auto_fit_width(&rows, viewport, |text: &str| {
        fira_sans_width(text, iced::Font::DEFAULT, ROW_TEXT_SIZE)
    });
    state.app.layout.set_width(Some(width));
    state.app.persisted_ui_state.left_panel_width = state.app.layout.left_panel_width;
    // The gutter-aware conversion, so the auto-fitted width is the width the
    // grid actually lays out (defect #12).
    let ratio = crate::ui_iced::layout::split_ratio_for_width(
        width,
        viewport,
        crate::ui_iced::layout::PANE_SPACING_PIXELS,
    );
    state.panes.resize(state.band.left_split, ratio);
}

/// The right (ToC) panel's content-fit transition (defect #14), reduced from
/// an explicit [`LayoutMessage::TocAutoFit`] so the width change is replayable.
///
/// **Why the document load and not the startup replay.** [`apply_pane_widths`]
/// (`crate::ui_iced::layout`) replays *remembered* widths onto a freshly built
/// grid; at that moment no document is open, so the heading set is empty and a
/// fit there could only ever measure zero entries and pin the pane to its
/// minimum. The content exists the moment `ProcessEvent::FileLoaded` lands —
/// `AppOrchestrator::handle_process_event` builds `tabs.toc` from the bytes it
/// just read — so the fit belongs to the reducer that applies that event, and
/// it re-fits per document rather than once per process.
///
/// The measurement uses the same production measurer as [`auto_fit_tree`]:
/// [`fira_sans_width`] shapes against the Fira Sans bytes iced renders with,
/// at [`TOC_TEXT_RUNG`] — the rung `view::toc_entry_label` paints the entry at.
///
/// The replay is the gutter-aware one defect #12 established: the right split
/// operates on [`nested_region_width`], not on the viewport, and the ToC is
/// its TRAILING side, so the ratio is `1 - split_ratio_for_width(..)`.
///
/// Purity: mutates `state.app.layout`, the persisted width and the pane grid
/// only; publishes nothing.
pub(super) fn auto_fit_toc(state: &mut AppState) {
    let viewport = state.viewport.width;
    if viewport <= 0.0 {
        return;
    }
    let left = crate::ui_iced::layout::current_left_width(&state.app.layout, viewport);
    let region = crate::ui_iced::layout::nested_region_width(
        viewport,
        left,
        crate::ui_iced::layout::PANE_SPACING_PIXELS,
    );
    if region <= 0.0 {
        return;
    }

    let entries = state.app.orchestrator.tabs.toc.clone();
    let width = crate::ui_iced::panels::right::auto_fit_width(&entries, viewport, |text: &str| {
        fira_sans_width(
            text,
            iced::Font::DEFAULT,
            crate::ui_iced::view::TOC_TEXT_RUNG.size,
        )
    });
    state.app.layout.set_right_width(Some(width));
    state.app.persisted_ui_state.right_panel_width = state.app.layout.right_panel_width;

    let ratio = 1.0
        - crate::ui_iced::layout::split_ratio_for_width(
            width,
            region,
            crate::ui_iced::layout::PANE_SPACING_PIXELS,
        );
    state
        .panes
        .resize(state.band.right_split, ratio.clamp(0.0, 1.0));
}

// ───────────────────────────── tree / tab ─────────────────────────────

/// File-tree panel reductions.
pub(super) fn reduce_tree(state: &mut AppState, message: TreeMessage) -> Vec<Task<Message>> {
    match message {
        TreeMessage::ContextMenuOpened { path } => {
            open_tree_context_menu(state, &path);
            Vec::new()
        }
        TreeMessage::ContextMenuClosed => {
            state.overlay.context_menu = None;
            Vec::new()
        }
        TreeMessage::RowEntered { path } => {
            state.overlay.hovered_tree_row = Some(path);
            Vec::new()
        }
        TreeMessage::RowLeft { path } => {
            // Conditional clear. A row-to-row move publishes both halves
            // in one iced event pass in tree order, so moving *upward*
            // delivers the lower row's `RowEntered` before this row's
            // `RowLeft`. Clearing unconditionally would erase the new
            // row's highlight in the same tick it appeared.
            if state.overlay.hovered_tree_row.as_deref() == Some(path.as_path()) {
                state.overlay.hovered_tree_row = None;
            }
            Vec::new()
        }
        TreeMessage::RunAsPromptRequested { path } => {
            let _queued = state.app.orchestrator.queue_user_file_operation(
                crate::background::UserFileOperation::LoadPrompt {
                    path: path.clone(),
                    target_dir: None,
                    target_file: Some(path.clone()),
                },
            );
            Vec::new()
        }
        TreeMessage::SkillRunRequested(req) => {
            let crate::ui_iced::message::SkillRunRequest {
                skill,
                target_dir,
                target_file,
            } = *req;
            let _queued = state.app.orchestrator.queue_user_file_operation(
                crate::background::UserFileOperation::LoadPrompt {
                    path: skill,
                    target_dir,
                    target_file,
                },
            );
            Vec::new()
        }
        TreeMessage::PrintRequested { path } => vec![print_task(state, path)],
        TreeMessage::PrintFinished { path, result } => {
            if let Err(error) = result {
                tracing::error!(
                    name = PRINT_NO_CHANNEL_ERROR_CODE,
                    path = %path.display(),
                    %error,
                    "Print request could not be handed to the background channel."
                );
            }
            Vec::new()
        }
        TreeMessage::DeleteSelectedRequested { paths } => {
            // Fan out one `Delete` per path and clear the selection.
            // Deliberately un-confirmed — `DialogKind::DeleteConfirm` carries
            // a single path, so a multi-select cannot route through it.
            for path in paths {
                publish_and_drain(state, UserCommand::Delete(path));
            }
            state.app.orchestrator.selection.selected_files.clear();
            Vec::new()
        }
        TreeMessage::ScrollReported {
            offset_y,
            viewport_height,
            content_height,
        } => {
            let snapshot = ScrollSnapshot {
                offset_y,
                viewport_height,
                content_height,
            };
            state.overlay.tree_scroll = Some(snapshot);
            state.models.left.tree_scroll = Some(snapshot);
            Vec::new()
        }
    }
}

/// Builds the row's context-menu rows from the left-panel view-model and
/// anchors them at the last reported cursor position (`UIF-CMENU-001`).
///
/// The hamburger tree is closed **through the cascade** rather than by
/// clearing its `hamburger_open` bool: `close_tree` pops the focus trap the
/// cascade pushed on open, so the two menu surfaces cannot leave a stale trap
/// behind in [`OverlayState::menu_focus`].
pub(super) fn open_tree_context_menu(state: &mut AppState, path: &PathBuf) {
    let anchor = anchored_cursor_or_origin(state, TRIGGER_TREE_CONTEXT_MENU);
    let viewport = state.viewport;
    let opened = state
        .models
        .left
        .rows
        .iter()
        .find(|row| &row.path == path)
        .map(|row| {
            (
                state.models.left.menu_target_for(row),
                state.models.left.menu_items_for(row),
            )
        });

    close_hamburger_tree(state);

    let menu = match opened {
        Some((target, rows)) => ContextMenu::open(target, anchor, &rows, viewport),
        None => {
            tracing::error!(
                error_code = menu_codes::CONTEXT_TREE_ROW_MISSING,
                surface = "context_menu",
                trigger = TRIGGER_TREE_CONTEXT_MENU,
                path = %path.display(),
                row_count = state.models.left.rows.len(),
                anchor_x = anchor.x,
                anchor_y = anchor.y,
                viewport_w = viewport.width,
                viewport_h = viewport.height,
                "Context-menu open refused: the left-panel view-model has no row for this path"
            );
            None
        }
    };
    state.overlay.context_menu = menu;
}

/// Hand the print job to the background channel. There is no
/// `UserCommand::Print`, so the reducer owns it.
///
/// Rendering, the temp-file write and the browser hand-off all block, so they
/// ride an iced [`Task`] instead of running on the UI thread; the outcome
/// comes back as [`TreeMessage::PrintFinished`].
///
/// The laziness of [`Task`] is also what keeps this testable: reducing a
/// [`TreeMessage::PrintRequested`] only *builds* the task, so a unit test never
/// launches a real browser.
fn print_task(state: &AppState, path: PathBuf) -> Task<Message> {
    let tx = state.app.orchestrator.tx.clone();
    let work_path = path.clone();
    Task::perform(
        async move {
            let job = crate::export::print::PrintJob::new(work_path);
            crate::export::print::execute_print_blocking(job, Some(tx))
        },
        move |result| Message::Tree(TreeMessage::PrintFinished { path, result }),
    )
}

/// Tab-strip panel reductions.
pub(super) fn reduce_tab(state: &mut AppState, message: TabMessage) {
    match message {
        TabMessage::ContextMenuOpened { index } => {
            let anchor = anchored_cursor_or_origin(state, TRIGGER_TAB_CONTEXT_MENU);
            let viewport = state.viewport;
            let opened = state.models.center.tabs.get(index).map(|tab| {
                (
                    ContextTarget::Tab {
                        index,
                        path: tab.path.clone(),
                    },
                    state.models.center.menu_items_for(index),
                )
            });

            close_hamburger_tree(state);
            let menu = match opened {
                Some((target, rows)) => ContextMenu::open(target, anchor, &rows, viewport),
                None => {
                    tracing::error!(
                        error_code = menu_codes::CONTEXT_TAB_MISSING,
                        surface = "context_menu",
                        trigger = TRIGGER_TAB_CONTEXT_MENU,
                        index,
                        tab_count = state.models.center.tabs.len(),
                        anchor_x = anchor.x,
                        anchor_y = anchor.y,
                        viewport_w = viewport.width,
                        viewport_h = viewport.height,
                        "Context-menu open refused: the tab strip has no tab at this index"
                    );
                    None
                }
            };
            state.overlay.context_menu = menu;
        }
        TabMessage::ContextMenuClosed => {
            close_context_menu(state);
        }
    }
}

/// Agent panel and command-input reductions (UI-041).
pub(super) fn reduce_agent(state: &mut AppState, message: AgentMessage) -> Vec<Task<Message>> {
    match message {
        AgentMessage::InputChanged { text } => {
            state.app.orchestrator.agent_panel_state.command_input = text;
            state.overlay.prompt_recalled = false;
            Vec::new()
        }
        AgentMessage::InputFocusChanged { focused } => {
            state.overlay.prompt_input_focused = focused;
            Vec::new()
        }
        AgentMessage::InputFocusCommitted { text } => {
            if !state.overlay.prompt_recalled {
                state.app.orchestrator.agent_panel_state.command_input = text;
            }
            Vec::new()
        }
        AgentMessage::HistoryPrevious => {
            let panel = &mut state.app.orchestrator.agent_panel_state;
            let Some(recalled) = panel.prompt_history.recall_previous(&panel.command_input) else {
                return Vec::new();
            };
            panel.command_input = recalled;
            state.overlay.prompt_recalled = true;
            vec![iced::widget::operation::move_cursor_to_end(
                crate::ui_iced::agent::prompt_input::PROMPT_INPUT_ID,
            )]
        }
        AgentMessage::HistoryNext => {
            let panel = &mut state.app.orchestrator.agent_panel_state;
            let Some(recalled) = panel.prompt_history.recall_next() else {
                return Vec::new();
            };
            panel.command_input = recalled;
            state.overlay.prompt_recalled = true;
            vec![iced::widget::operation::move_cursor_to_end(
                crate::ui_iced::agent::prompt_input::PROMPT_INPUT_ID,
            )]
        }
        AgentMessage::Submit { text } => {
            let submitted = if state.overlay.prompt_recalled {
                state
                    .app
                    .orchestrator
                    .agent_panel_state
                    .command_input
                    .clone()
            } else {
                text
            };
            state.overlay.prompt_recalled = false;
            let commands = submit_commands(state.app.agent().state().running, &submitted);
            let mut tasks = Vec::new();
            if !commands.is_empty() {
                state
                    .app
                    .orchestrator
                    .agent_panel_state
                    .prompt_history
                    .push(&submitted);
                state.app.persisted_ui_state.agent_prompt_history = state
                    .app
                    .orchestrator
                    .agent_panel_state
                    .prompt_history
                    .entries()
                    .to_vec();
                if state.storage.is_in_memory() {
                    if let Err(error) = persisted::save_ui_state(
                        state.storage.as_ref(),
                        &state.app.persisted_ui_state,
                    ) {
                        tracing::error!(
                            name = persisted::UI_STATE_SAVE_ERROR_CODE,
                            %error,
                            "Failed to persist agent prompt history"
                        );
                    }
                } else {
                    let storage = Arc::clone(&state.storage);
                    let snapshot = state.app.persisted_ui_state.clone();
                    tasks.push(Task::perform(
                        async move {
                            if let Err(error) =
                                persisted::save_ui_state(storage.as_ref(), &snapshot)
                            {
                                tracing::error!(
                                    name = persisted::UI_STATE_SAVE_ERROR_CODE,
                                    %error,
                                    "Failed to persist agent prompt history"
                                );
                            }
                        },
                        |()| Message::Boot(BootMessage::FontLoadFinished(None)),
                    ));
                }
            }
            for command in commands {
                publish_and_drain(state, command);
            }
            tasks
        }
        AgentMessage::ThinkingToggled { expanded } => {
            state.overlay.thinking_expanded = expanded;
            Vec::new()
        }
        AgentMessage::ScrollReported {
            offset_y,
            viewport_height,
            content_height,
        } => {
            state.overlay.agent_scroll = Some(ScrollSnapshot {
                offset_y,
                viewport_height,
                content_height,
            });
            Vec::new()
        }
        AgentMessage::PromptContextMenuOpened {
            selection,
            cursor_pos,
        } => {
            let anchor = anchored_cursor_or_origin(state, TRIGGER_PROMPT_CONTEXT_MENU);
            let viewport = state.viewport;
            let mut rows = Vec::with_capacity(4);
            if let Some((start, end)) = selection
                && start < end
            {
                rows.push(ContextRow::new(
                    KEY_CUT,
                    strings::CUT_ACTION,
                    ContextGroup::Primary,
                    Message::Agent(AgentMessage::PromptCutRequested {
                        selection: (start, end),
                    }),
                ));
                rows.push(ContextRow::new(
                    KEY_COPY,
                    strings::COPY_ACTION,
                    ContextGroup::Primary,
                    Message::Agent(AgentMessage::PromptCopyRequested {
                        selection: (start, end),
                    }),
                ));
            }
            rows.push(ContextRow::new(
                KEY_PASTE,
                strings::PASTE_ACTION,
                ContextGroup::Primary,
                Message::Agent(AgentMessage::PromptPasteRequested {
                    selection,
                    cursor_pos,
                }),
            ));
            if !state
                .app
                .orchestrator
                .agent_panel_state
                .command_input
                .is_empty()
            {
                rows.push(ContextRow::new(
                    KEY_SELECT_ALL,
                    strings::SELECT_ALL_ACTION,
                    ContextGroup::Primary,
                    Message::Agent(AgentMessage::PromptSelectAllRequested),
                ));
            }
            close_hamburger_tree(state);
            state.overlay.context_menu = ContextMenu::open(
                ContextTarget::AgentPrompt {
                    selection,
                    cursor_pos,
                },
                anchor,
                &rows,
                viewport,
            );
            Vec::new()
        }
        AgentMessage::PromptCopyRequested {
            selection: (start, end),
        } => {
            let sliced = slice_graphemes(
                &state.app.orchestrator.agent_panel_state.command_input,
                start,
                end,
            );
            if sliced.is_empty() {
                Vec::new()
            } else {
                vec![iced::clipboard::write::<Message>(sliced)]
            }
        }
        AgentMessage::PromptCutRequested {
            selection: (start, end),
        } => {
            let current = &state.app.orchestrator.agent_panel_state.command_input;
            let current_len = grapheme_count(current);
            let lo = start.min(end).min(current_len);
            let hi = start.max(end).min(current_len);
            if lo >= hi {
                return Vec::new();
            }
            let sliced = slice_graphemes(current, lo, hi);
            let updated = remove_grapheme_range(current, lo, hi);
            state.app.orchestrator.agent_panel_state.command_input = updated;
            state.overlay.prompt_recalled = false;
            vec![
                iced::clipboard::write::<Message>(sliced),
                iced::widget::operation::focus(PROMPT_INPUT_ID),
                iced::widget::operation::move_cursor_to(PROMPT_INPUT_ID, lo),
            ]
        }
        AgentMessage::PromptPasteRequested {
            selection,
            cursor_pos,
        } => vec![iced::clipboard::read().map(move |text| {
            Message::Agent(AgentMessage::PromptPasteReceived {
                text,
                selection,
                cursor_pos,
            })
        })],
        AgentMessage::PromptPasteReceived {
            text,
            selection,
            cursor_pos,
        } => {
            let Some(raw) = text else {
                return Vec::new();
            };
            let normalized = normalize_single_line_paste(&raw);
            let current = &state.app.orchestrator.agent_panel_state.command_input;
            let current_len = grapheme_count(current);
            let (lo, hi) = match selection {
                Some((start, end)) => (
                    start.min(end).min(current_len),
                    start.max(end).min(current_len),
                ),
                None => {
                    let pos = cursor_pos.min(current_len);
                    (pos, pos)
                }
            };
            if lo == hi && normalized.is_empty() {
                return Vec::new();
            }
            let updated = splice_grapheme_range(current, lo, hi, &normalized);
            let new_cursor_pos = lo + grapheme_count(&normalized);
            state.app.orchestrator.agent_panel_state.command_input = updated;
            state.overlay.prompt_recalled = false;
            vec![
                iced::widget::operation::focus(PROMPT_INPUT_ID),
                iced::widget::operation::move_cursor_to(PROMPT_INPUT_ID, new_cursor_pos),
            ]
        }
        AgentMessage::PromptSelectAllRequested => vec![
            iced::widget::operation::focus(PROMPT_INPUT_ID),
            iced::widget::operation::select_all(PROMPT_INPUT_ID),
        ],
    }
}

/// Shared read-only text-selection reductions.
pub(super) fn reduce_selection(
    state: &mut AppState,
    message: SelectionMessage,
) -> Vec<Task<Message>> {
    match message {
        SelectionMessage::CopyRequested { surface } => {
            if let Some(text) = state.overlay.text_selection.selected_text(surface)
                && !text.is_empty()
            {
                vec![iced::clipboard::write::<Message>(text)]
            } else {
                Vec::new()
            }
        }
        SelectionMessage::SelectAllRequested { surface } => {
            state.overlay.text_selection.select_all(surface);
            Vec::new()
        }
        SelectionMessage::ContextMenuOpened { surface } => {
            let anchor = anchored_cursor_or_origin(state, TRIGGER_SELECTION_CONTEXT_MENU);
            let viewport = state.viewport;
            let mut rows = Vec::with_capacity(2);
            if state.overlay.text_selection.has_selection(surface) {
                rows.push(ContextRow::new(
                    KEY_COPY,
                    strings::COPY_ACTION,
                    ContextGroup::Primary,
                    Message::Selection(SelectionMessage::CopyRequested { surface }),
                ));
            }
            rows.push(ContextRow::new(
                KEY_SELECT_ALL,
                strings::SELECT_ALL_ACTION,
                ContextGroup::Primary,
                Message::Selection(SelectionMessage::SelectAllRequested { surface }),
            ));
            let target = match surface {
                SelectionSurfaceId::MarkdownViewer => ContextTarget::MarkdownViewer,
                SelectionSurfaceId::AgentTranscript | SelectionSurfaceId::AgentContext => {
                    ContextTarget::AgentTranscript
                }
            };
            close_hamburger_tree(state);
            state.overlay.context_menu = ContextMenu::open(target, anchor, &rows, viewport);
            Vec::new()
        }
        SelectionMessage::Cleared => {
            state.overlay.text_selection.clear();
            Vec::new()
        }
    }
}

/// Workspace content-search reductions (UI-050).
pub(super) fn reduce_search(state: &mut AppState, message: SearchMessage) -> Vec<Task<Message>> {
    match message {
        SearchMessage::QueryChanged { text } => {
            state.overlay.search.set_query(text);
            Vec::new()
        }
        SearchMessage::Submitted { query } => {
            state.overlay.search.set_query(query);
            state.overlay.search_scroll = None;
            state.models.left.search_scroll = None;
            let Some(term) = state.overlay.search.submit() else {
                return Vec::new();
            };
            vec![content_scan_task(state, term)]
        }
        SearchMessage::Cleared => {
            state.overlay.search.clear();
            state.overlay.search_scroll = None;
            state.models.left.search_scroll = None;
            Vec::new()
        }
        SearchMessage::ResultsReady { query, results } => {
            state
                .overlay
                .search
                .apply_results(&query, Arc::unwrap_or_clone(results));
            Vec::new()
        }
        SearchMessage::ScrollReported {
            offset_y,
            viewport_height,
            content_height,
        } => {
            let snapshot = ScrollSnapshot {
                offset_y,
                viewport_height,
                content_height,
            };
            state.overlay.search_scroll = Some(snapshot);
            state.models.left.search_scroll = Some(snapshot);
            Vec::new()
        }
    }
}

/// Runs the reused search engine off the UI thread and reports back through
/// [`SearchMessage::ResultsReady`].
///
/// The scan scope is the currently visible tree directories.
fn content_scan_task(state: &AppState, term: String) -> Task<Message> {
    let all_files = state.app.orchestrator.workspace.all_files.clone();
    let libraries = state.app.content_libraries().to_vec();
    let allowed: std::collections::HashSet<PathBuf> = visible_directories(state)
        .into_iter()
        .map(|dest| dest.path)
        .collect();
    let term_lower = term.to_lowercase();

    Task::perform(
        async move { find_search_results_scoped(&all_files, &term_lower, &libraries, Some(&allowed)) },
        move |results| {
            Message::Search(SearchMessage::ResultsReady {
                query: term,
                results: Arc::new(results),
            })
        },
    )
}

/// Theme / UI-scale reductions.
pub(super) fn reduce_theme(state: &mut AppState, message: ThemeMessage) {
    match message {
        ThemeMessage::ScaleChanged { multiplier } => {
            // A near-unity or out-of-range multiplier is stored as `None`
            // so a fresh install carries no redundant value and one
            // corrupt entry self-heals.
            state.app.persisted_ui_state.font_size_scale = sanitise_scale(multiplier);
        }
    }
}

/// Clamp a UI-scale multiplier: keep the value only when it is finite,
/// inside the supported bounds, and not near unity.
fn sanitise_scale(value: f32) -> Option<f32> {
    const MIN: f32 = 0.5;
    const MAX: f32 = 3.0;
    let usable = value.is_finite() && (MIN..=MAX).contains(&value) && (value - 1.0).abs() >= 1e-3;
    usable.then_some(value)
}

// ───────────────────────────── render path ─────────────────────────────

/// Markdown render-path reductions.
pub(super) fn reduce_render(state: &mut AppState, message: RenderMessage) -> Vec<Task<Message>> {
    match message {
        RenderMessage::LinkActivated { url, source_file } => {
            open_link(state, &url, source_file);
            Vec::new()
        }
        RenderMessage::TaskToggled {
            document,
            task_index,
            checked,
        } => {
            // Toggle the open document in memory only; no file write.
            if state.app.orchestrator.tabs.loaded_path.as_deref() == Some(document.as_path()) {
                crate::markdown::document::apply_task_toggle(
                    &mut state.app.orchestrator.tabs.current_markdown,
                    task_index,
                    checked,
                );
                state.app.orchestrator.tabs.sync_document_if_stale();
            }
            Vec::new()
        }
        RenderMessage::CopyCodeRequested { content } => {
            vec![iced::clipboard::write::<Message>(content)]
        }
    }
}

/// Opens an activated link, driven by [`RenderMessage::LinkActivated`]:
/// resolve it against the current file and the content roots, then select,
/// scroll or hand the URL to the OS.
pub(super) fn open_link(state: &mut AppState, link: &str, source_file: Option<PathBuf>) {
    let current_file = source_file.or_else(|| state.app.selection().selected_file().cloned());
    let content_roots: Vec<PathBuf> = state
        .app
        .orchestrator
        .content_libraries
        .iter()
        .map(|lib| PathBuf::from(&lib.root_folder))
        .collect();

    let action = crate::ui::resolve_link(
        link,
        current_file.as_deref(),
        &state.app.orchestrator.workspace.all_files,
        &content_roots,
    );

    match action {
        crate::ui::LinkAction::OpenWorkspaceFile { path, anchor } => {
            let is_md = path.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
            });
            if is_md {
                publish_and_drain(state, UserCommand::SelectFile { path, multi: false });
                if let Some(anchor) = anchor {
                    state.app.orchestrator.tabs.scroll_to_header_id = Some(anchor);
                }
            } else {
                state.shell.open_in_system_editor(&path);
            }
        }
        crate::ui::LinkAction::ScrollToAnchor { anchor } => {
            let heading_ids = state.app.orchestrator.tabs.heading_ids().to_vec();
            let matched = crate::ui_iced::panels::right::resolve_anchor(
                &state.app.orchestrator.tabs.toc,
                &heading_ids,
                &anchor,
            );
            state.app.orchestrator.tabs.scroll_to_header_id = Some(matched);
        }
        crate::ui::LinkAction::OpenExternal(url) => {
            state.shell.open_url(&url);
        }
        crate::ui::LinkAction::NotFound { path } => {
            tracing::warn!(
                path = %path.display(),
                "link target does not exist; nothing opened"
            );
        }
    }
}

/// Boot-infrastructure report reductions.
pub(super) fn reduce_boot(message: BootMessage) -> Task<Message> {
    match message {
        BootMessage::FontLoadFinished(Some(error)) => {
            // NFR-001: a font-registration failure must produce an ERROR
            // log. Non-fatal: iced keeps its default font set.
            tracing::error!(name = FONT_LOAD_ERROR_CODE, %error, "Font registration failed");
            Task::none()
        }
        BootMessage::FontLoadFinished(None) => Task::none(),
    }
}
