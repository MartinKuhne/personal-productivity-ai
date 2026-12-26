//! Floating-overlay, movable-card, editor, dialog, About, Batch, Tools, Options, AskQuestions, Debug, and Logs reductions.

use std::path::{Path, PathBuf};

use hoarfrost::surface::modal::Recovery;
use hoarfrost::surface::movable::{GeometryStorage, MovableGeometry, PointerPhase, SurfaceTarget};
use hoarfrost::surface::tooltip::{DismissReason, TimeMs};
use iced::{Point, Task};

use crate::bus::events::user_command::UserCommand;
use crate::ui_iced::app::{AppState, DirtyModels, OverlayState, guard_editor_leave};
use crate::ui_iced::ask_questions_dialog::AskQuestionsAction;
use crate::ui_iced::dialogs::{DialogKind, SubmitOutcome};
use crate::ui_iced::editor::{self, EditorViewModel, LeaveGesture, apply_editor_message};
use crate::ui_iced::logs::ScrollSnapshot;
use crate::ui_iced::message::{
    AboutMessage, AgentDebugMessage, AskQuestionsMessage, BatchDialogMessage, DialogMessage,
    EditorMessage, LogsMessage, Message, MovableCard, MovableMessage, OptionsDialogMessage,
    OverlayMessage, ToolsDialogMessage,
};
use crate::ui_iced::options_dialog::OptionsOutcome;
use crate::ui_iced::persisted::UiStateGeometryStorage;

use super::command_router::publish_and_drain;
/// Drive one pointer event through a Band-1 movable card's
/// [`MovableHost`] (`UIF-MOV-001`, `UIF-MOV-002`, INT-6).
///
/// The reducer holds no drag logic of its own: it hands the event to the
/// host and lets the framework decide the zone, apply the clamp and settle
/// the geometry. What this layer owns is *which* host, and the press
/// position — see [`MovableMessage`] for why the press reads the last
/// reported position rather than carrying one.
///
/// # Persistence
///
/// The host calls `save` only when a drag or resize **settles**, never per
/// frame, so the write-through to the injected handler is off the hot path
/// ([NFR-002]).
///
/// [RUST-020]: mutates only the host, the registry and the persisted
/// geometry via the injected handler. Publishes nothing.
pub(super) fn reduce_movable(state: &mut AppState, message: MovableMessage) -> Task<Message> {
    let OverlayState {
        debug_movable,
        logs_movable,
        surfaces,
        utility_focus,
        cursor,
        cursor_slot,
        ..
    } = &mut state.overlay;

    let slot = match message.card_kind() {
        MovableCard::Logs => logs_movable,
        MovableCard::AgentDebug => debug_movable,
    };

    let Some(host) = slot.as_mut() else {
        return Task::none();
    };

    let mut storage =
        UiStateGeometryStorage::new(&mut state.app.persisted_ui_state, state.storage.as_ref());

    // The press position is the last position this card's *own* lane
    // reported. `mouse_area::on_press` carries no point in iced 0.14, so the
    // move lane is the only source of a coordinate (see `MovableMessage`) —
    // and it has to be this lane rather than the base layer's cursor: iced's
    // `Stack` levitates the cursor past every layer below one that claims a
    // mouse interaction (`stack.rs:266-273`), which the title bar's `Grab`
    // and the grip's diagonal-resize cursor both do, so the base layer
    // reports nothing while the pointer sits on the very controls that need
    // positioning. A `Moved` therefore both drives the gesture and refreshes
    // the stored press position.
    let at = match &message {
        MovableMessage::Moved { at: point, .. } => {
            *cursor = Some(*point);
            cursor_slot.set(Some(*point));
            *point
        }
        _ => cursor_slot
            .get()
            .or(*cursor)
            .unwrap_or_else(|| host.card().position()),
    };

    let (phase, target) = match &message {
        MovableMessage::Moved { .. } => (PointerPhase::Moved, SurfaceTarget::Outside),
        MovableMessage::TitlePressed { .. } => (PointerPhase::Pressed, SurfaceTarget::TitleBar),
        MovableMessage::BodyPressed { .. } => (PointerPhase::Pressed, SurfaceTarget::Content),
        MovableMessage::GripPressed { handle, .. } => {
            (PointerPhase::Pressed, SurfaceTarget::Resize(*handle))
        }
        MovableMessage::CloseRequested { .. } => (PointerPhase::Pressed, SurfaceTarget::Close),
        MovableMessage::Released { .. } => (PointerPhase::Released, SurfaceTarget::Outside),
    };

    let response = host.on_pointer(phase, at, target, utility_focus, surfaces, &mut storage);

    // A `Close ×` on a Band-1 card closes the card, but the card's
    // visibility is application state the host does not own. Rather than
    // let the host unmount a card the view-model still reports visible, the
    // close is turned back into the same `UserCommand` the menu entry uses
    // ([FMD-068]); `sync_movable_hosts` then drops the host on the next
    // rebuild, so there is one path out and not two.
    if matches!(message, MovableMessage::CloseRequested { .. }) && !response.stays_open() {
        return close_command(message.card_kind());
    }

    Task::none()
}

/// The [`UserCommand`](crate::bus::events::user_command::UserCommand) that
/// hides a movable card, so the title-bar `Close ×` and the menu entry take
/// exactly the same path ([FMD-068]).
///
/// Deferred by one frame through `Task::perform` on a ready future because
/// the borrow of `state` held by [`reduce_movable`] must end before the
/// command can run against the whole app.
fn close_command(card: MovableCard) -> Task<Message> {
    let command = match card {
        MovableCard::Logs => UserCommand::ToggleBackgroundLogs(false),
        MovableCard::AgentDebug => UserCommand::ToggleDebugWindow(false),
    };
    Task::perform(std::future::ready(()), move |_| Message::Command(command))
}

/// Floating-overlay / keyboard-modifier reductions (UI-056, UI-022).
///
/// Both arms mutate the overlay only — no publish, no I/O — so the whole
/// channel returns no [`Task`].
///
/// * [`OverlayMessage::EscapePressed`] delegates the whole "which layer is
///   on top" decision to [`OverlayState::close_topmost`], keeping the
///   reverse-z-order rule in one unit-testable place instead of spread
///   across the reducer. The return value is deliberately dropped here:
///   there is no user-visible difference between "closed the batch dialog"
///   and "closed the context menu", and the layer name is available to any
///   caller that wants it.
/// * [`OverlayMessage::ModifiersChanged`] sets or clears **only** the
///   `SHIFT` bit. Every other modifier bit is left exactly as it is, so
///   widening the tracked set later cannot silently clobber a modifier this
///   lane does not observe.
pub(super) fn reduce_overlay(state: &mut AppState, message: OverlayMessage) {
    match message {
        OverlayMessage::EscapePressed => {
            // Tooltip dismissal is a pre-pass before z-band escape handling.
            // A tooltip must dismiss itself on Escape and still let the
            // keyboard owner underneath have the key.
            let tooltip = &mut state.overlay.tooltip;
            let _now = TimeMs::now();
            let mut dismissed = false;

            if tooltip.search_trigger_controller.is_active() {
                let _ = tooltip
                    .search_trigger_controller
                    .dismiss(DismissReason::Escape);
                dismissed = true;
            }
            if tooltip.search_clear_controller.is_active() {
                let _ = tooltip
                    .search_clear_controller
                    .dismiss(DismissReason::Escape);
                dismissed = true;
            }
            if tooltip.tools_error_controller.is_active() {
                let _ = tooltip
                    .tools_error_controller
                    .dismiss(DismissReason::Escape);
                dismissed = true;
            }

            if dismissed {
                tooltip.active_tooltip = None;
                tooltip.visible = false;
                tooltip.tick_generation = tooltip.tick_generation.wrapping_add(1);
                tooltip.tools_error_tooltip = None;
                tooltip.tools_error_anchor = None;
                // Suppress until pointer exits - the controllers' suppress flag handles this
            }

            // Then proceed with normal z-band escape handling
            if state.overlay.close_topmost() == Some(crate::ui_iced::app::CLOSED_LAYER_FIND_DIALOG)
            {
                publish_and_drain(state, UserCommand::CloseFindDialog);
            }
        }
        OverlayMessage::ModifiersChanged { shift } => {
            if shift {
                state
                    .overlay
                    .modifiers
                    .insert(iced::keyboard::Modifiers::SHIFT);
            } else {
                state
                    .overlay
                    .modifiers
                    .remove(iced::keyboard::Modifiers::SHIFT);
            }
        }
    }
}

/// Inline editor reductions (UI-042..UI-045, `UIF-MOD-002/003`).
pub(super) fn reduce_editor(state: &mut AppState, message: EditorMessage) -> Vec<Task<Message>> {
    match message {
        EditorMessage::SaveRequested { path } => {
            save_editor(state, &path);
            Vec::new()
        }
        // The footer `Cancel` is the *explicit* discard: `guard_leave`
        // lets it through whatever the buffer holds, because pressing it
        // is the user saying "throw it away" in as many words.
        EditorMessage::CancelRequested => {
            close_editor(state);
            Vec::new()
        }
        // A reflex dismiss — the scrim. Guarded, unlike `Cancel`: on a
        // dirty buffer this closes nothing and raises the confirmation.
        EditorMessage::DismissRequested { cause } => {
            leave_editor(state, cause);
            Vec::new()
        }
        // UIF-INP-002 / UIF-VER-003: the card boundary took the press.
        // Deliberately no state change — a click on the padding ring or a
        // disabled `Save` must leave the editor open and the buffer intact.
        EditorMessage::Absorbed => Vec::new(),
        EditorMessage::RecoveryRequested { path, recovery } => run_recovery(state, &path, recovery),
        other => {
            if let Some(vm) = state.overlay.editor.as_mut() {
                // The changed-flag is not needed: the view-model rebuild at
                // the end of every `update` re-projects the buffer anyway.
                let _changed = apply_editor_message(vm, &other);
            }
            Vec::new()
        }
    }
}

/// Applies `UIF-MOD-002` to one reflex dismiss gesture on the scrim path.
///
/// The `Escape` path applies the same [`guard_leave`] from inside
/// [`OverlayState::close_topmost`]'s rank walk; both call the one rule so
/// the two paths cannot drift into answering differently.
fn leave_editor(state: &mut AppState, gesture: LeaveGesture) {
    let may_close = guard_editor_leave(
        &state.overlay.editor,
        &mut state.overlay.dialog,
        &mut state.overlay.dialog_anchor,
        gesture,
    );

    if may_close {
        close_editor(state);
    }
}

/// Performs the recovery affordance the error banner was showing
/// (`UIF-MOD-003`: a failure must offer a way out, not just a message).
pub(super) fn run_recovery(
    state: &mut AppState,
    path: &Path,
    recovery: Recovery,
) -> Vec<Task<Message>> {
    match recovery {
        Recovery::Retry => {
            save_editor(state, path);
            Vec::new()
        }
        Recovery::FocusControl(_) => vec![focus_editor_buffer_task()],
        Recovery::Acknowledge => {
            if let Some(vm) = state.overlay.editor.as_mut() {
                vm.clear_save_error();
            }
            Vec::new()
        }
    }
}

/// A runtime task that moves focus to the editor's buffer — the action
/// `Recovery::FocusControl([EDITOR_TEXT_ID])` asks for.
///
/// Built directly on iced's focusable operation rather than through
/// [`hoarfrost::bridge::focus_task`], because the bridge projects a
/// `hoarfrost::focus::FocusState` model and the editor card
/// registers no focus group (see the `UIF-MOD-001` note in
/// [`crate::ui_iced::editor`]'s module docs). Naming the widget id is the
/// honest minimum for "put the caret where the error is".
fn focus_editor_buffer_task() -> Task<Message> {
    iced::advanced::widget::operate(
        iced::advanced::widget::operation::focusable::focus::<Message>(iced::widget::Id::from(
            editor::EDITOR_TEXT_ID,
        )),
    )
}

/// Write the buffer (front matter re-attached), publish the update so the
/// tree and tag manager refresh, then close (UI-044, UI-045).
///
/// A save the worker will not accept is **surfaced, not swallowed**
/// (`UIF-MOD-003`): the buffer stays open with a `Recovery::Retry` banner
/// rather than looking saved when it is not.
fn save_editor(state: &mut AppState, path: &Path) {
    let Some(full_text) = state
        .overlay
        .editor
        .as_ref()
        .filter(|vm| vm.path() == path)
        .map(|vm| vm.document().to_string())
    else {
        return;
    };

    let queued = state.app.orchestrator.queue_user_file_operation(
        crate::background::UserFileOperation::SaveEditor {
            path: path.to_path_buf(),
            content: full_text,
        },
    );

    if let Some(vm) = state.overlay.editor.as_mut() {
        record_save_outcome(vm, queued);
    }
}

/// Records the outcome of one save attempt on the buffer (`UIF-MOD-003`).
///
/// Split out so both halves of the outcome are reachable in a test: the
/// worker's submission channel has no seam for forcing a refusal, so
/// `save_editor` itself can only ever be observed taking the accepted
/// branch. Naming the decision as its own pure function is what keeps the
/// refused half covered rather than assumed.
pub(super) fn record_save_outcome(vm: &mut EditorViewModel, queued: bool) {
    if queued {
        vm.clear_save_error();
    } else {
        vm.note_save_failed();
    }
}

/// Discards the editor buffer and clears the domain open flags.
///
/// `text_buffer.is_open` and `tabs.loaded_path` both have to go: the file
/// reload rule in `AppOrchestrator::process_file_events`
/// (`orchestrator.rs:144-152`) only drops a stale loaded document while
/// the editor is closed.
pub(super) fn close_editor(state: &mut AppState) {
    state.overlay.editor = None;
    state.app.orchestrator.text_buffer.is_open = false;
    state.app.orchestrator.tabs.loaded_path = None;
}

/// Background-logs panel reductions (UI-047).
///
/// The filter lives in the shared `BackgroundLogs` ring buffer, so the
/// reducer writes it there and the view-model picks it up on the next
/// rebuild.
pub(super) fn reduce_logs(state: &mut AppState, message: LogsMessage) {
    match message {
        LogsMessage::SearchChanged { text } => {
            if let Ok(mut manager) = state.app.orchestrator.background_manager.lock() {
                manager.set_search_text(text);
                state.logs_cache.sync_from_guard(&manager);
            }
        }
        LogsMessage::CategoryFilterChanged(category) => {
            if let Ok(mut manager) = state.app.orchestrator.background_manager.lock() {
                manager.set_filter_category(category);
                state.logs_cache.sync_from_guard(&manager);
            }
        }
        LogsMessage::AutoScrollToggled(enabled) => {
            if let Ok(mut manager) = state.app.orchestrator.background_manager.lock() {
                manager.set_auto_scroll(enabled);
                state.logs_cache.sync_from_guard(&manager);
            }
        }
        LogsMessage::Cleared => {
            if let Ok(mut manager) = state.app.orchestrator.background_manager.lock() {
                manager.clear_logs();
                state.logs_cache.sync_from_guard(&manager);
            }
        }
        LogsMessage::ScrollReported {
            offset_y,
            viewport_height,
            content_height,
        } => {
            state.overlay.logs_scroll = Some(ScrollSnapshot {
                offset_y,
                viewport_height,
                content_height,
            });
        }
    }
}

/// Small-dialog reductions (UI-011/UI-015).
pub(super) fn reduce_dialog(state: &mut AppState, message: DialogMessage) -> Vec<Task<Message>> {
    match message {
        DialogMessage::NameChanged { text } => {
            state.overlay.dialog.set_name(text);
            Vec::new()
        }
        DialogMessage::Submitted => {
            match state.overlay.dialog.submit() {
                SubmitOutcome::Completed {
                    kind,
                    name,
                    destination,
                } => match kind {
                    // The discard confirmation resolved "yes": the buffer
                    // goes, and with it the guard that raised this dialog.
                    // Nothing is published — see `confirmed_command`.
                    DialogKind::DiscardEditorChanges { .. } => close_editor(state),
                    kind => {
                        if let Some(command) = confirmed_command(&kind, name, destination) {
                            state.tag_filtered_tree_cache = None;
                            publish_and_drain(state, command);
                        }
                    }
                },
                SubmitOutcome::Invalid { message } => {
                    state.overlay.dialog.set_error(message);
                }
            }
            Vec::new()
        }
        DialogMessage::Cancelled | DialogMessage::Dismissed => {
            state.overlay.dialog.cancel();
            Vec::new()
        }
        DialogMessage::Blurred => {
            // Blur is a commit boundary, not a value change: it decides
            // what the card may show from here on (`UIF-PRIN-009`).
            state.overlay.dialog.blur();
            Vec::new()
        }
        DialogMessage::Absorbed => {
            // UIF-INP-002: the card boundary took the press. Deliberately
            // no state change — the whole contract is that a click on a
            // disabled `Ok` or on the card's padding leaves the dialog
            // open and the tree behind it untouched.
            Vec::new()
        }
        DialogMessage::DestinationSelected { path } => {
            state.overlay.dialog.select_destination(path);
            Vec::new()
        }
    }
}

/// The self-contained command a validated dialog submit produces.
///
/// `None` for a kind whose confirmed action is **pure UI state** rather
/// than a workspace mutation: [`DialogKind::DiscardEditorChanges`] drops
/// an in-memory buffer and clears two open-flags, which is exactly what
/// the editor's own `Cancel` path already does. Publishing it as a
/// `UserCommand` would imply an executor and a bus event for something
/// that never leaves the UI thread ([FMD-065]).
fn confirmed_command(
    kind: &DialogKind,
    name: String,
    destination: Option<PathBuf>,
) -> Option<UserCommand> {
    match kind {
        DialogKind::CreateDirectory { parent } => Some(UserCommand::ConfirmCreateDirectory {
            parent: parent.clone(),
            name,
        }),
        DialogKind::CreateDocument { parent } => Some(UserCommand::ConfirmCreateDocument {
            parent: parent.clone(),
            name,
        }),
        DialogKind::Rename { path } => Some(UserCommand::ConfirmRename {
            path: path.clone(),
            new_name: name,
        }),
        DialogKind::Move { path } => Some(UserCommand::ConfirmMove {
            file: path.clone(),
            destination: destination.unwrap_or_default(),
        }),
        DialogKind::DeleteConfirm { path } => Some(UserCommand::Delete(path.clone())),
        DialogKind::DiscardEditorChanges { .. } => None,
    }
}

// ───────────────────────────── about / batch / tools / debug ─────────────────────────────

/// About card reductions — identity metadata and its inline credits list.
pub(super) fn reduce_about(state: &mut AppState, message: AboutMessage) -> Vec<Task<Message>> {
    match message {
        AboutMessage::CopyCommitHashRequested => {
            let hash = state.models.about.commit_hash.to_string();
            vec![iced::clipboard::write::<Message>(hash)]
        }
        AboutMessage::RepositoryOpened { url } => {
            state.shell.open_url(&url);
            Vec::new()
        }
        other => {
            state.overlay.about.apply(other);
            Vec::new()
        }
    }
}

/// Batch dialog selection reductions (BATCH-001..BATCH-014).
pub(super) fn reduce_batch(state: &mut AppState, message: BatchDialogMessage) {
    match message {
        BatchDialogMessage::PromptCandidatesLoaded {
            generation,
            prompts,
        } => {
            if state
                .overlay
                .batch
                .apply_prompt_candidates(generation, prompts.clone())
            {
                let selected_prompt_idx = state.overlay.batch.model().selected_prompt_idx;
                let config = &mut state.app.orchestrator.dialogs.batch_dialog_config;
                config.available_prompts = prompts;
                config.selected_prompt_idx = selected_prompt_idx;
            }
        }
        other => {
            state.overlay.batch.apply(other);
            let model = state.overlay.batch.model();
            let config = &mut state.app.orchestrator.dialogs.batch_dialog_config;
            config.selected_dir_idx = model.selected_dir_idx;
            config.selected_prompt_idx = model.selected_prompt_idx;
            config.pattern.clone_from(&model.pattern);
            config.mode = model.mode;
            config.concurrency = model.concurrency;
        }
    }
}

/// Tools dialog reduction (UI-051..UI-060, defect #6).
///
/// Two passes over the same message, because the channel carries two kinds of
/// event and each owner ignores what it does not hold:
/// [`apply`](crate::ui_iced::tools_dialog::ToolsDialogState::apply) decides
/// visibility,
/// [`apply_resize`](crate::ui_iced::tools_dialog::ToolsDialogState::apply_resize)
/// decides geometry. Neither can be folded into the other without one of them
/// having to know the other's business.
///
/// # Persistence
///
/// The size is written **only when a drag settles**, never per frame
/// ([NFR-002]), and only through the injected handler ([RUST-024]) — the same
/// [`UiStateGeometryStorage`] seam the movable cards write through, so there is
/// one place that decides when overlay geometry reaches disk.
///
/// The value is stored in the framework's own encoded geometry form under
/// [`resize_storage_key`](crate::ui_iced::tools_dialog::resize_storage_key),
/// with the position half pinned to the origin: a centred modal has no
/// user-set position, and reusing [`MovableGeometry`] rather than inventing a
/// second encoding is what keeps the app out of the serialisation business.
pub(super) fn reduce_tools(state: &mut AppState, message: ToolsDialogMessage) {
    let viewport = state.viewport;

    state.overlay.tools.apply(message);
    let effect = state.overlay.tools.apply_resize(message, viewport);

    if let crate::ui_iced::tools_dialog::ToolsResizeEffect::Settled { size } = effect {
        let key = crate::ui_iced::tools_dialog::resize_storage_key();
        let mut storage =
            UiStateGeometryStorage::new(&mut state.app.persisted_ui_state, state.storage.as_ref());
        storage.save(&key, MovableGeometry::new(Point::ORIGIN, size));
    }
}

/// Options dialog reductions: draft editing, list CRUD, and Save/Close.
pub(super) fn reduce_options(state: &mut AppState, message: OptionsDialogMessage) {
    match state.overlay.options.apply(message) {
        OptionsOutcome::Updated => {}
        OptionsOutcome::Close => {
            state.overlay.options.close();
        }
        OptionsOutcome::Save(update) => {
            state.tag_filtered_tree_cache = None;
            state.dirty.insert(
                DirtyModels::TOP
                    | DirtyModels::LEFT
                    | DirtyModels::CENTER
                    | DirtyModels::DOCUMENT
                    | DirtyModels::TOOLS,
            );
            publish_and_drain(state, UserCommand::SaveOptions(update));
            state.overlay.options.close();
        }
    }
}

/// Interactive `ask_questions` modal reductions: draft updates, Submit, and
/// Cancel/queue advancement.
pub(super) fn reduce_ask_questions(state: &mut AppState, message: AskQuestionsMessage) {
    match state.overlay.ask_questions.apply(message) {
        AskQuestionsAction::Updated => {}
        AskQuestionsAction::Submit(pending, answers) => {
            let _ = pending.respond(answers);
        }
        AskQuestionsAction::Cancel(pending) => {
            let _ = pending.cancel();
        }
    }
}

/// Agent debug window reductions (UI-048).
pub(super) fn reduce_agent_debug(
    state: &mut AppState,
    message: AgentDebugMessage,
) -> Vec<Task<Message>> {
    match message {
        AgentDebugMessage::CopyJsonRequested { content } => {
            vec![iced::clipboard::write::<Message>(content)]
        }
        AgentDebugMessage::ScrollReported {
            offset_y,
            viewport_height,
            content_height,
        } => {
            state.overlay.debug_scroll = Some(ScrollSnapshot {
                offset_y,
                viewport_height,
                content_height,
            });
            Vec::new()
        }
        other => {
            state.overlay.debug.apply(other);
            Vec::new()
        }
    }
}
