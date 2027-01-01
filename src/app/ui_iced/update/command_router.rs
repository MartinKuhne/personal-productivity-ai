//! User-command routing, dialog interception, context-menu dismissal predicates, and editor loading.

use std::path::{Path, PathBuf};

use iced::Task;

use crate::bus::events::user_command::UserCommand;
use crate::markdown::document::DocumentContent;
use crate::ui_iced::app::AppState;
use crate::ui_iced::batch_dialog::{BatchDialogViewModel, index_of_selected};
use crate::ui_iced::dialogs::{DialogKind, MoveDestination};
use crate::ui_iced::editor::EditorViewModel;
use crate::ui_iced::message::{
    AgentMessage, BatchDialogMessage, BootMessage, Message, SelectionMessage, TreeMessage,
};
use crate::ui_iced::persisted::UiStateGeometryStorage;
use hoarfrost::surface::movable::GeometryStorage;
/// Whether `message` is user intent that must dismiss a floating tree or tab
/// context menu even though it did not come from one of the menu's own rows.
///
/// Since INT-3b a row pick no longer arrives here: the row emits
/// [`MenuMessage::RowPicked`](MenuMessage::RowPicked) and the cascade's own
/// `hoarfrost::surface::menu::model::ClosePolicy` closes the
/// tree, so the menu's dismissal is framework-driven. This pre-pass covers the
/// **other** half of the native-dropdown behaviour — an intent raised from
/// somewhere else (a keyboard shortcut, a panel button) while a menu happens
/// to be open still takes the menu down rather than leaving it hanging over
/// its own result.
///
/// The vocabulary is what the two menu builders produce: [`Message::Command`]
/// for every application intent
/// ([`crate::ui_iced::panels::left::context_menu_items`] and
/// [`crate::ui_iced::panels::center::tab_context_menu_items`]) plus the four
/// [`TreeMessage`] kinds that read files or fan out and so cannot ride a
/// `UserCommand`.
///
/// Anything else — pointer motion, an explicit close, an inbound event — leaves
/// the menu alone. [`TreeMessage::ContextMenuOpened`] and
/// [`TreeMessage::ContextMenuClosed`] are deliberately absent: the first
/// replaces the menu and the second closes it through its own arm.
///
/// [RUST-020]: pure.
#[must_use]
pub(super) fn dismisses_context_menu(message: &Message) -> bool {
    match message {
        Message::Command(_) => true,
        Message::Tree(message) => matches!(
            message,
            TreeMessage::RunAsPromptRequested { .. }
                | TreeMessage::SkillRunRequested(_)
                | TreeMessage::PrintRequested { .. }
                | TreeMessage::DeleteSelectedRequested { .. }
        ),
        Message::Selection(message) => matches!(
            message,
            SelectionMessage::CopyRequested { .. } | SelectionMessage::SelectAllRequested { .. }
        ),
        Message::Agent(message) => matches!(
            message,
            AgentMessage::PromptCutRequested { .. }
                | AgentMessage::PromptCopyRequested { .. }
                | AgentMessage::PromptPasteRequested { .. }
                | AgentMessage::PromptSelectAllRequested
        ),
        _ => false,
    }
}

/// Publishes `command` on the user-command bus and drains/executes it.
pub(super) fn publish_and_drain(state: &mut AppState, command: UserCommand) {
    state.app.orchestrator.user_command_bus.publish(command);
    state.app.orchestrator.drain_user_command_bus();
}

/// Routes a user command: intercept the window-opening and confirmation
/// kinds, publish + execute everything else.
///
/// Returns any iced [`Task`]s the routing produced (clipboard writes ride
/// the individual channel reducers; the command path is synchronous).
pub(super) fn route_command(state: &mut AppState, command: UserCommand) -> Vec<Task<Message>> {
    match command {
        // Deletion is confirmed first. The intent is published by
        // `reduce_dialog` once the user confirms.
        UserCommand::Delete(path) => {
            state
                .overlay
                .dialog
                .open(DialogKind::DeleteConfirm { path });
            state.overlay.dialog_anchor = state.overlay.live_cursor();
            Vec::new()
        }
        UserCommand::Rename(path) => {
            publish_and_drain(state, UserCommand::Rename(path.clone()));
            state
                .overlay
                .dialog
                .open(DialogKind::Rename { path: path.clone() });
            let initial = crate::ui::tree::flatten::initial_rename_value(
                &path,
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(""),
            );
            state.overlay.dialog.set_name(initial);
            state.overlay.dialog_anchor = state.overlay.live_cursor();
            Vec::new()
        }
        UserCommand::Move(path) => {
            let destinations = visible_directories(state);
            publish_and_drain(state, UserCommand::Move(path.clone()));
            state.overlay.dialog.open_move(path, destinations);
            state.overlay.dialog_anchor = state.overlay.live_cursor();
            Vec::new()
        }
        UserCommand::CreateDirectory { parent } => {
            publish_and_drain(
                state,
                UserCommand::CreateDirectory {
                    parent: parent.clone(),
                },
            );
            state
                .overlay
                .dialog
                .open(DialogKind::CreateDirectory { parent });
            state.overlay.dialog_anchor = state.overlay.live_cursor();
            Vec::new()
        }
        UserCommand::CreateDocument { parent } => {
            publish_and_drain(
                state,
                UserCommand::CreateDocument {
                    parent: parent.clone(),
                },
            );
            state
                .overlay
                .dialog
                .open(DialogKind::CreateDocument { parent });
            state.overlay.dialog_anchor = state.overlay.live_cursor();
            Vec::new()
        }
        UserCommand::OpenBatchDialog => {
            publish_and_drain(state, UserCommand::OpenBatchDialog);
            let prompt_config = state.app.orchestrator.config.clone();
            let fresh = BatchDialogViewModel::from_config(
                &state.app.orchestrator.dialogs.batch_dialog_config,
            )
            .with_status(state.models.batch.status);
            let model = reindex_batch_selection(state.overlay.batch.model(), fresh);
            state.overlay.batch.open(model);
            vec![batch_prompt_discovery_task(
                prompt_config,
                state.overlay.batch.prompt_load_generation(),
            )]
        }
        UserCommand::OpenToolsDialog => {
            publish_and_drain(state, UserCommand::OpenToolsDialog);
            state.overlay.tools.open();
            // Restore the size the user dragged the card to, if they ever did
            // (defect #6). The read goes through the same injected seam the
            // movable cards use and touches the live model only, so opening
            // never blocks on the storage backend ([NFR-003]); a value that
            // will not decode reads as `None`, which is "never dragged".
            let key = crate::ui_iced::tools_dialog::resize_storage_key();
            let remembered = UiStateGeometryStorage::new(
                &mut state.app.persisted_ui_state,
                state.storage.as_ref(),
            )
            .load(&key)
            .map(|geometry| geometry.size);
            state.overlay.tools.set_user_size(remembered);
            Vec::new()
        }
        UserCommand::OpenAboutDialog => {
            publish_and_drain(state, UserCommand::OpenAboutDialog);
            state.overlay.about.open_about();
            Vec::new()
        }
        UserCommand::OpenOptionsDialog => {
            publish_and_drain(state, UserCommand::OpenOptionsDialog);
            let config = state.app.config().clone();
            state.overlay.options.open(&config);
            Vec::new()
        }
        UserCommand::OpenFindDialog if state.overlay.editor.is_some() => {
            // Ignore Ctrl+F while editing in the modal inline editor so the
            // viewer's find bar does not open behind the modal scrim.
            Vec::new()
        }
        command @ (UserCommand::OpenFindDialog
        | UserCommand::CloseFindDialog
        | UserCommand::SetFindQuery(_)
        | UserCommand::FindNext
        | UserCommand::FindPrevious) => {
            publish_and_drain(state, command);
            state.overlay.find_open = state.app.orchestrator.dialogs.find_dialog_open;
            let mut tasks = Vec::new();
            if state.app.orchestrator.dialogs.find_focus_requested {
                state.app.orchestrator.dialogs.find_focus_requested = false;
                tasks.push(iced::advanced::widget::operate(
                    iced::advanced::widget::operation::focusable::focus::<Message>(
                        iced::widget::Id::from(crate::ui_iced::find_dialog::FIND_DIALOG_INPUT_ID),
                    ),
                ));
            }
            tasks
        }
        UserCommand::CopyPath(path) => {
            vec![iced::clipboard::write::<Message>(
                path.to_string_lossy().into_owned(),
            )]
        }
        UserCommand::SaveAsPdf(path) => {
            if !fastmd_pdf::is_typst_available() {
                tracing::warn!("SaveAsPdf requested but Typst CLI is not available in PATH");
                return Vec::new();
            }
            vec![save_as_pdf_dialog_task(state, path)]
        }
        UserCommand::SelectTagFilter(tag) => {
            state.tag_filtered_tree_cache = None;
            publish_and_drain(state, UserCommand::SelectTagFilter(tag));
            Vec::new()
        }
        UserCommand::ConfirmRename { path, new_name } => {
            state.tag_filtered_tree_cache = None;
            publish_and_drain(state, UserCommand::ConfirmRename { path, new_name });
            Vec::new()
        }
        UserCommand::CancelBatch => {
            publish_and_drain(state, UserCommand::CancelBatch);
            state.overlay.batch.close();
            Vec::new()
        }
        UserCommand::CancelAgent => {
            state.overlay.ask_questions.cancel_if_open();
            publish_and_drain(state, UserCommand::CancelAgent);
            Vec::new()
        }
        UserCommand::ClearDebugEntries => {
            publish_and_drain(state, UserCommand::ClearDebugEntries);
            // Row ids are positional; a stale expansion would open an
            // unrelated new entry after the buffer is wiped.
            state.overlay.debug.collapse_all();
            Vec::new()
        }
        UserCommand::OpenInEditor(path) => {
            publish_and_drain(state, UserCommand::OpenInEditor(path.clone()));
            Vec::new()
        }
        command => {
            publish_and_drain(state, command);
            Vec::new()
        }
    }
}

/// Re-finds the batch dialog's previous directory / prompt picks inside the
/// freshly built candidate lists, so a reopen follows the **value** the user
/// chose rather than a stale positional index.
///
/// A pick that no longer resolves is deliberately left alone so
/// [`BatchDialogState::open`] drops it: silently sliding the selection onto an
/// unrelated candidate would let a batch run against a directory the user never
/// picked.
///
/// [RUST-020]: pure.
#[must_use]
fn reindex_batch_selection(
    previous: &BatchDialogViewModel,
    mut fresh: BatchDialogViewModel,
) -> BatchDialogViewModel {
    let previous_dir = previous
        .selected_dir_idx
        .and_then(|idx| previous.available_dirs.get(idx));

    if let Some(index) = index_of_selected(previous_dir, &fresh.available_dirs) {
        fresh.selected_dir_idx = Some(index);
    }
    // `PromptInfo` is not `PartialEq`, so the prompt pick is re-found by its
    // `path` — the field that identifies the prompt file.
    if let Some(prompt) = previous.selected_prompt() {
        let path = prompt.path.as_path();
        if let Some(index) = fresh
            .available_prompts
            .iter()
            .position(|candidate| candidate.path.as_path() == path)
        {
            fresh.selected_prompt_idx = Some(index);
        }
    }
    fresh
}

/// Discovers prompt candidates on iced's task executor, keeping library I/O
/// off the UI thread (FMD-060..061).
fn batch_prompt_discovery_task(config: crate::config::AppConfig, generation: u64) -> Task<Message> {
    Task::perform(
        async move { crate::agent::batch::prompts::discover_prompts(&config) },
        move |prompts| {
            Message::Batch(BatchDialogMessage::PromptCandidatesLoaded {
                generation,
                prompts,
            })
        },
    )
}

/// Runs the native PDF save-file dialog on a background thread so the UI thread
/// never blocks on modal OS I/O ([FMD-060], [FMD-061]), and submits the export
/// directly to the `UserFileOperationWorker` when the user confirms a target.
fn save_as_pdf_dialog_task(state: &AppState, markdown_path: PathBuf) -> Task<Message> {
    let worker_sender = state.app.orchestrator.user_file_operation_worker.sender();
    Task::perform(
        async move {
            let (done_tx, done_rx) = futures::channel::oneshot::channel();
            std::thread::Builder::new()
                .name("fastmd-pdf-save-dialog".to_string())
                .spawn(move || {
                    let default_dir = markdown_path.parent().map(Path::to_path_buf);
                    let default_name = markdown_path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("document");
                    let target = rfd::FileDialog::new()
                        .set_directory(default_dir.as_deref().unwrap_or(Path::new(".")))
                        .set_file_name(default_name)
                        .add_filter("PDF document", &["pdf"])
                        .save_file();
                    if let Some(output_path) = target {
                        let _ =
                            worker_sender.send(crate::background::UserFileOperation::SaveAsPdf {
                                markdown_path,
                                output_path,
                            });
                    }
                    let _ = done_tx.send(());
                })
                .ok();
            let _ = done_rx.await;
        },
        |()| Message::Boot(BootMessage::FontLoadFinished(None)),
    )
}

/// Lifts the `TextBuffer` the executor just populated into an
/// [`EditorViewModel`], reusing the parsed [`DocumentContent`] directly to
/// avoid a second front-matter parse.
pub(super) fn open_editor_from_buffer(state: &mut AppState, path: &Path) {
    let buffer = &state.app.orchestrator.text_buffer;
    if !buffer.is_open {
        return;
    }
    let document = DocumentContent {
        front_matter: buffer.front_matter.clone(),
        body: buffer.content.clone(),
    };
    state.overlay.editor = Some(EditorViewModel::open_with_document(path, document));
}

/// The directory rows currently visible in the tree — the move dialog's
/// destination candidates and the content search's scope.
///
/// Built from the flattened row snapshot, so collapsed directories are
/// excluded.
pub(super) fn visible_directories(state: &AppState) -> Vec<MoveDestination> {
    let libraries = state.app.content_libraries();
    state
        .models
        .left
        .rows
        .iter()
        .filter(|row| row.is_dir)
        .map(|row| {
            let label = crate::config::library_display_label(libraries, &row.path)
                .unwrap_or_else(|| row.path.to_string_lossy().into_owned());
            MoveDestination::new(row.path.clone(), label)
        })
        .collect()
}
