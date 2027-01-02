//! The iced `update` reducer.
//!
//! This is the single place user intent is executed and runtime reports are
//! folded into [`AppState`]. The panels never publish to the command bus
//! themselves — they emit [`Message::Command`] and this reducer performs the
//! publish + execution.
//!
//! # Frame shape
//!
//! [`update`] is `reduce` then `frame_tail::finish_frame`:
//!
//! 1. the channel-specific reducer mutates state and returns any iced
//!    [`Task`]s the transition produced;
//! 2. `finish_frame` runs the per-frame tail — `refresh_tree_cache`,
//!    `AppOrchestrator::handle_file_selection`, `join_finished_batch`, the
//!    incremental view-model flush (`flush_dirty_models`), the
//!    follow-the-stream scroll tasks (`follow_scroll_tasks`) and the persisted
//!    panel-width sync (`sync_persisted_panel_widths`).
//!
//! The four orchestrator drains (`drain_config_bus`,
//! `drain_background_channel`, `process_file_events`,
//! `drain_agent_event_bus`) are **event-driven** here: they run inside the
//! [`Message::Inbound`] reducer (`inbound`), because the only inbound path is
//! the [`subscription::BusReceivers`](crate::ui_iced::subscription::BusReceivers)
//! bridge. `Inbound(FileChanged)` therefore applies the event the message
//! **carries** through `AppOrchestrator::apply_file_changed` rather than
//! re-reading a second bus subscriber — the orchestrator's own
//! `file_event_reader` is left inert for exactly that reason.
//!
//! # Command routing
//!
//! [`Message::Command`] is routed by `command_router::route_command`,
//! published on `user_command_bus`, and drained/executed through
//! `AppOrchestrator::drain_user_command_bus`, with explicit intercepts for
//! confirmation dialogs, window-opening commands, find-dialog gating, and
//! deferred background operations.
//!
//! Unit tests live in the sibling `update_tests.rs` sidecar, with the arms it
//! does not reach split by concern into `update_reducer_tests.rs` (channel
//! reducers) and `update_inbound_tests.rs` (background reports and frame tail).

mod command_router;
mod frame_tail;
mod inbound;
mod menu;
mod overlay;
mod panels;

use iced::Task;

use crate::bus::events::user_command::UserCommand;
use crate::ui_iced::app::{AppState, DirtyModels};
use crate::ui_iced::message::{
    AboutMessage, AgentDebugMessage, AgentMessage, DialogMessage, InboundMessage, LayoutMessage,
    LogsMessage, MenuMessage, Message, OverlayMessage, RenderMessage, SelectionMessage,
    TreeMessage, WindowMessage,
};

use command_router::{dismisses_context_menu, route_command};
use frame_tail::{finish_frame, tick_tooltips};
use inbound::reduce_inbound;
use menu::{close_context_menu, reduce_menu};
use overlay::{
    reduce_about, reduce_agent_debug, reduce_ask_questions, reduce_batch, reduce_dialog,
    reduce_editor, reduce_logs, reduce_movable, reduce_options, reduce_overlay, reduce_tools,
};
use panels::{
    reduce_agent, reduce_boot, reduce_layout, reduce_render, reduce_search, reduce_selection,
    reduce_tab, reduce_theme, reduce_tree, reduce_window,
};

/// Top-level iced reducer.
///
/// `impl UpdateFn ... for T where T: Fn(&mut State, Message) -> C, C:
/// Into<Task<Message>>` (`iced-0.14.0/src/application.rs:609-617`).
pub fn update(state: &mut AppState, message: Message) -> Task<Message> {
    // Pointer motion updates only the root-space anchor point read by menus,
    // dialogs, and pointer-anchored tooltips. No panel view-model reads
    // `overlay.cursor`, and `CursorMoved` never dismisses menus, so skipping
    // `finish_frame` / `rebuild_view_models` avoids full rebuild storms while
    // moving the mouse toward a right-click target.
    if let Message::Layout(LayoutMessage::CursorMoved { point }) = message {
        state.overlay.cursor = Some(point);
        state.overlay.cursor_slot.set(Some(point));
        if state.overlay.tooltip.active_tooltip.is_some() {
            tick_tooltips(state);
        }
        return Task::none();
    }

    // Center document viewer scroll updates only the virtualization snapshot.
    if let Message::Layout(LayoutMessage::DocumentScrolled {
        offset_y,
        viewport_height,
    }) = message
    {
        state.overlay.doc_scroll =
            crate::ui_iced::render::ScrollSnapshot::new(offset_y, viewport_height);
        return Task::none();
    }

    // Left-pane file-tree and search-results scroll updates only their
    // virtualization snapshots on `overlay` and the cached `LeftPanelViewModel`
    // without triggering a full view-model rebuild storm.
    if let Message::Tree(TreeMessage::ScrollReported {
        offset_y,
        viewport_height,
        content_height,
    }) = message
    {
        let snapshot = crate::ui_iced::logs::ScrollSnapshot {
            offset_y,
            viewport_height,
            content_height,
        };
        state.overlay.tree_scroll = Some(snapshot);
        state.models.left.tree_scroll = Some(snapshot);
        return Task::none();
    }
    if let Message::Search(crate::ui_iced::message::SearchMessage::ScrollReported {
        offset_y,
        viewport_height,
        content_height,
    }) = message
    {
        let snapshot = crate::ui_iced::logs::ScrollSnapshot {
            offset_y,
            viewport_height,
            content_height,
        };
        state.overlay.search_scroll = Some(snapshot);
        state.models.left.search_scroll = Some(snapshot);
        return Task::none();
    }

    // Delayed tooltip timer wakes re-evaluate hover visibility without a full
    // view-model rebuild.
    if let Message::Layout(LayoutMessage::TooltipTick { generation }) = message {
        if generation == state.overlay.tooltip.tick_generation {
            tick_tooltips(state);
        }
        return Task::none();
    }

    let mut tasks: Vec<Task<Message>> = Vec::new();
    let dirty_hint = dirty_for_message(&message);
    state.dirty.insert(dirty_hint);

    // A context-menu row carries its own intent message, so the reducer has to
    // dismiss the menu when it handles one — the way a native dropdown closes
    // on selection. The hamburger card already does this itself in
    // [`reduce_menu`]; the tree and tab menus are covered here.
    if dismisses_context_menu(&message) {
        close_context_menu(state);
        state.dirty.insert(DirtyModels::OVERLAY);
    }

    match message {
        Message::Window(message) => tasks.push(reduce_window(state, message)),
        Message::Layout(message) => tasks.extend(reduce_layout(state, message)),
        Message::Command(command) => tasks.extend(route_command(state, command)),
        Message::Tree(message) => tasks.extend(reduce_tree(state, message)),
        Message::Tab(message) => reduce_tab(state, message),
        Message::Editor(message) => tasks.extend(reduce_editor(state, message)),
        Message::Agent(message) => tasks.extend(reduce_agent(state, message)),
        Message::Search(message) => tasks.extend(reduce_search(state, message)),
        Message::Logs(message) => reduce_logs(state, message),
        Message::Theme(message) => reduce_theme(state, message),
        Message::Render(message) => tasks.extend(reduce_render(state, message)),
        Message::Dialog(message) => tasks.extend(reduce_dialog(state, message)),
        Message::About(message) => tasks.extend(reduce_about(state, message)),
        Message::Batch(message) => reduce_batch(state, message),
        Message::Tools(message) => reduce_tools(state, message),
        Message::Options(message) => reduce_options(state, message),
        Message::AskQuestions(message) => reduce_ask_questions(state, message),
        Message::AgentDebug(message) => tasks.extend(reduce_agent_debug(state, message)),
        Message::Inbound(message) => reduce_inbound(state, message),
        Message::Menu(message) => tasks.extend(reduce_menu(state, message)),
        Message::Overlay(message) => reduce_overlay(state, message),
        Message::Movable(message) => tasks.push(reduce_movable(state, message)),
        Message::Boot(message) => tasks.push(reduce_boot(message)),
        Message::Selection(message) => tasks.extend(reduce_selection(state, message)),
    }

    tasks.extend(finish_frame(state));
    Task::batch(tasks)
}

/// Computes the conservative [`DirtyModels`] mask for an incoming [`Message`].
fn dirty_for_message(message: &Message) -> DirtyModels {
    match message {
        Message::Window(WindowMessage::ScaleBaseline(_)) => DirtyModels::NONE,
        Message::Window(WindowMessage::Resized { .. }) => {
            DirtyModels::TOP
                | DirtyModels::LEFT
                | DirtyModels::CENTER
                | DirtyModels::DOCUMENT
                | DirtyModels::OVERLAY
        }
        Message::Window(_) => DirtyModels::ALL,
        Message::Layout(
            LayoutMessage::PaneResized(_) | LayoutMessage::TreeAutoFit | LayoutMessage::TocAutoFit,
        ) => {
            DirtyModels::TOP
                | DirtyModels::LEFT
                | DirtyModels::CENTER
                | DirtyModels::DOCUMENT
                | DirtyModels::OVERLAY
        }
        Message::Layout(_) => DirtyModels::NONE,
        Message::Command(cmd) => dirty_for_command(cmd),
        Message::Tree(TreeMessage::ScrollReported { .. }) => DirtyModels::NONE,
        Message::Tree(TreeMessage::RowEntered { .. } | TreeMessage::RowLeft { .. }) => {
            DirtyModels::LEFT
        }
        Message::Tree(TreeMessage::ContextMenuOpened { .. } | TreeMessage::ContextMenuClosed) => {
            DirtyModels::OVERLAY
        }
        Message::Tree(_) => DirtyModels::ALL,
        Message::Tab(_) | Message::Editor(_) => DirtyModels::OVERLAY,
        Message::Agent(AgentMessage::ScrollReported { .. }) => DirtyModels::NONE,
        Message::Agent(AgentMessage::Submit { .. }) => DirtyModels::ALL,
        Message::Agent(AgentMessage::PromptContextMenuOpened { .. }) => DirtyModels::OVERLAY,
        Message::Agent(
            AgentMessage::PromptCopyRequested { .. }
            | AgentMessage::PromptPasteRequested { .. }
            | AgentMessage::PromptSelectAllRequested,
        ) => DirtyModels::NONE,
        Message::Agent(_) => DirtyModels::AGENT,
        Message::Search(crate::ui_iced::message::SearchMessage::ScrollReported { .. }) => {
            DirtyModels::NONE
        }
        Message::Search(_) => DirtyModels::LEFT,
        Message::Logs(LogsMessage::ScrollReported { .. }) => DirtyModels::NONE,
        Message::Logs(_) => DirtyModels::LOGS | DirtyModels::TOP,
        Message::Theme(_) => DirtyModels::NONE,
        Message::Render(RenderMessage::TaskToggled { .. }) => {
            DirtyModels::DOCUMENT | DirtyModels::FIND
        }
        Message::Render(RenderMessage::CopyCodeRequested { .. }) => DirtyModels::NONE,
        Message::Render(RenderMessage::LinkActivated { .. }) => DirtyModels::ALL,
        Message::Dialog(DialogMessage::Submitted) => DirtyModels::ALL,
        Message::Dialog(_) => DirtyModels::OVERLAY,
        Message::About(AboutMessage::CopyCommitHashRequested) => DirtyModels::NONE,
        Message::About(_) => DirtyModels::ABOUT | DirtyModels::OVERLAY,
        Message::Batch(_) => DirtyModels::BATCH | DirtyModels::OVERLAY,
        Message::Tools(_) => DirtyModels::TOOLS | DirtyModels::OVERLAY,
        Message::Options(_) => DirtyModels::OPTIONS | DirtyModels::OVERLAY,
        Message::AskQuestions(_) => DirtyModels::ASK_QUESTIONS | DirtyModels::OVERLAY,
        Message::AgentDebug(AgentDebugMessage::ScrollReported { .. }) => DirtyModels::NONE,
        Message::AgentDebug(_) => DirtyModels::DEBUG | DirtyModels::OVERLAY,
        Message::Inbound(inbound) => dirty_for_inbound(inbound),
        Message::Menu(
            MenuMessage::Opened
            | MenuMessage::Closed
            | MenuMessage::RowEntered { .. }
            | MenuMessage::RowLeft { .. }
            | MenuMessage::AimExpired { .. }
            | MenuMessage::InteractionIgnored,
        ) => DirtyModels::OVERLAY,
        Message::Menu(_) => DirtyModels::ALL,
        Message::Overlay(OverlayMessage::ModifiersChanged { .. }) => {
            DirtyModels::LEFT | DirtyModels::FIND
        }
        Message::Overlay(OverlayMessage::EscapePressed) => {
            DirtyModels::OVERLAY
                | DirtyModels::FIND
                | DirtyModels::DOCUMENT
                | DirtyModels::TOOLS
                | DirtyModels::OPTIONS
                | DirtyModels::ABOUT
                | DirtyModels::BATCH
                | DirtyModels::ASK_QUESTIONS
                | DirtyModels::DEBUG
        }
        Message::Movable(_) => DirtyModels::LOGS | DirtyModels::DEBUG | DirtyModels::OVERLAY,
        Message::Boot(_) => DirtyModels::NONE,
        Message::Selection(SelectionMessage::ContextMenuOpened { .. }) => DirtyModels::OVERLAY,
        Message::Selection(_) => DirtyModels::NONE,
    }
}

/// Computes the conservative [`DirtyModels`] mask for one [`UserCommand`].
fn dirty_for_command(command: &UserCommand) -> DirtyModels {
    match command {
        UserCommand::OpenFindDialog
        | UserCommand::CloseFindDialog
        | UserCommand::SetFindQuery(_)
        | UserCommand::FindNext
        | UserCommand::FindPrevious => DirtyModels::FIND | DirtyModels::DOCUMENT,
        UserCommand::ToggleBackgroundLogs(_) => {
            DirtyModels::TOP | DirtyModels::LOGS | DirtyModels::OVERLAY
        }
        UserCommand::ToggleDebugWindow(_)
        | UserCommand::ToggleAgentDebugWindow(_)
        | UserCommand::ToggleAgentDebugWindowShortcut
        | UserCommand::ClearDebugEntries
        | UserCommand::SetDebugJsonRows(_)
        | UserCommand::SetDebugSearchText(_)
        | UserCommand::SetDebugAutoScroll(_) => DirtyModels::DEBUG | DirtyModels::OVERLAY,
        UserCommand::OpenAboutDialog => DirtyModels::ABOUT | DirtyModels::OVERLAY,
        UserCommand::OpenOptionsDialog => DirtyModels::OPTIONS | DirtyModels::OVERLAY,
        UserCommand::OpenToolsDialog => DirtyModels::TOOLS | DirtyModels::OVERLAY,
        UserCommand::OpenBatchDialog | UserCommand::CancelBatch => {
            DirtyModels::BATCH | DirtyModels::OVERLAY
        }
        UserCommand::SelectDirectory { .. } => {
            DirtyModels::LEFT | DirtyModels::CENTER | DirtyModels::DOCUMENT
        }
        UserCommand::SelectTagFilter(_) => DirtyModels::TOP | DirtyModels::LEFT,
        UserCommand::CopyPath(_) | UserCommand::ShowInExplorer(_) | UserCommand::SaveAsPdf(_) => {
            DirtyModels::NONE
        }
        _ => DirtyModels::ALL,
    }
}

/// Computes the conservative [`DirtyModels`] mask for one [`InboundMessage`].
fn dirty_for_inbound(message: &InboundMessage) -> DirtyModels {
    match message {
        InboundMessage::Agent(event) => dirty_for_agent_event(event.as_ref()),
        InboundMessage::AgentBatch(events) => {
            events.iter().fold(DirtyModels::NONE, |acc, event| {
                acc | dirty_for_agent_event(event.as_ref())
            })
        }
        InboundMessage::FileChanged(_)
        | InboundMessage::FileChangedBatch(_)
        | InboundMessage::DirectoryChanged(_)
        | InboundMessage::DirectoryChangedBatch(_) => {
            DirtyModels::TOP
                | DirtyModels::LEFT
                | DirtyModels::CENTER
                | DirtyModels::DOCUMENT
                | DirtyModels::FIND
        }
        InboundMessage::EventsDropped { .. } => DirtyModels::AGENT | DirtyModels::LOGS,
        InboundMessage::QuestionsRequested(_) => DirtyModels::ASK_QUESTIONS | DirtyModels::OVERLAY,
        InboundMessage::ConfigArrived(_)
        | InboundMessage::Background(_)
        | InboundMessage::BackgroundBatch(_) => DirtyModels::ALL,
    }
}

/// Computes the minimal [`DirtyModels`] mask for one `AgentEvent`.
fn dirty_for_agent_event(event: &crate::bus::events::AgentEvent) -> DirtyModels {
    use crate::bus::events::AgentEvent;
    match event {
        AgentEvent::ContentDelta { .. }
        | AgentEvent::Thinking { .. }
        | AgentEvent::ToolCallStarted { .. }
        | AgentEvent::ToolResult { .. } => DirtyModels::AGENT,
        AgentEvent::DebugEntry { .. } => DirtyModels::DEBUG,
        AgentEvent::SessionStarted { .. }
        | AgentEvent::Status { .. }
        | AgentEvent::TokenUsage { .. } => DirtyModels::AGENT,
        AgentEvent::SessionFinished { .. } | AgentEvent::Failed { .. } => {
            DirtyModels::AGENT
                | DirtyModels::ASK_QUESTIONS
                | DirtyModels::OVERLAY
                | DirtyModels::TOOLS
        }
        AgentEvent::ToolSideEffect { .. } => DirtyModels::ALL,
    }
}

#[cfg(test)]
use frame_tail::{follow_scroll_tasks, join_finished_batch, refresh_tree_cache};
#[cfg(test)]
use inbound::{apply_background_event, apply_config_arrival};
#[cfg(test)]
use menu::{
    TRIGGER_HAMBURGER_OPEN, TRIGGER_KEY, TRIGGER_ROW_ENTERED, TRIGGER_ROW_PICKED,
    TRIGGER_TAB_CONTEXT_MENU, TRIGGER_TREE_CONTEXT_MENU, anchored_cursor_or_origin,
    dispatch_activation, log_hamburger_open, log_submenu_hover, route_context_key,
    route_context_row,
};
#[cfg(test)]
use overlay::{record_save_outcome, run_recovery};
#[cfg(test)]
use panels::{PRINT_NO_CHANNEL_ERROR_CODE, auto_fit_toc, open_tree_context_menu};

#[cfg(test)]
use {
    crate::bus::events::typed::ProcessEvent,
    crate::ui_iced::app::TooltipId,
    crate::ui_iced::dialogs::MoveDestination,
    crate::ui_iced::editor::{EditorViewModel, LeaveGesture},
    crate::ui_iced::logs::ScrollSnapshot,
    crate::ui_iced::message::{
        BatchDialogMessage, BusSource, EditorMessage, MovableCard, MovableMessage, SearchMessage,
        TabMessage, ThemeMessage, ToolsDialogMessage,
    },
    crate::ui_iced::persisted::{self, UiStateGeometryStorage},
    hoarfrost::focus::FocusState,
    hoarfrost::surface::menu::cascade::{
        CascadeOutcome, IgnoredReason, MenuCascade, MenuKey, MenuTreeKind,
    },
    hoarfrost::surface::menu::model::{Menu, MenuId},
    hoarfrost::surface::modal::Recovery,
    hoarfrost::surface::movable::{GeometryStorage, MovableGeometry},
    iced::{Point, Size},
};

#[cfg(test)]
#[path = "../update_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../update_reducer_tests.rs"]
mod reducer_tests;

#[cfg(test)]
#[path = "../update_inbound_tests.rs"]
mod inbound_tests;
