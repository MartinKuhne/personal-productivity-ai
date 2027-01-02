//! Unit tests for the iced reducer (`src/app/ui_iced/update.rs`).
//!
//! Channel-by-channel coverage of the reducer. The Elm loop's runtime tasks
//! (window close, font load) need
//! a live iced runtime and stay manual-verify items; everything else —
//! state reduction, bus publish/execute,
//! deferred-intent file I/O and the view-model rebuild — is exercised here.
//!
//! [RUST-006]: every filesystem touch runs inside a `tempfile::TempDir`;
//! persistence goes through `InMemoryConfigStorage` /
//! `InMemoryUiStateStorage`. No real user path is ever read or written.

use super::*;
use crate::agent::batch::types::{BatchDialogConfig, PromptInfo};
use crate::bus::core::{Bus, BusReader};
use crate::bus::events::config::ConfigArrived;
use crate::bus::events::messages::LogCategory;
use crate::bus::events::typed::{BackgroundEvent, FsEvent, McpAuthEvent, ProcessEvent};
use crate::bus::events::user_command::UserCommand;
use crate::config::{AppConfig, ContentLibrary, InMemoryConfigStorage};
use crate::error_codes::menu as menu_codes;
use crate::ui::CURRENT_SCHEMA_VERSION;
use crate::ui::panel_layout::{RIGHT_PANEL_MAX_WIDTH_FRACTION, RIGHT_PANEL_MIN_WIDTH};
use crate::ui::tree::flatten::FlatRow;
use crate::ui_iced::app::{AppState, OverlayLayer, ViewModels, build_state};
use crate::ui_iced::batch_dialog::BatchDialogViewModel;
use crate::ui_iced::dialogs::DialogKind;
use crate::ui_iced::menu_surface::log_capture::{Capture, with_capture};
use crate::ui_iced::message::BootMessage;
use crate::ui_iced::os_shell::{OsShell, RecordingOsShell, ShellCall};
use crate::ui_iced::persisted::InMemoryUiStateStorage;
use hoarfrost::surface::menu::model::{Row, submenu_id};
use iced::widget::pane_grid::ResizeEvent;
use iced::{Point, Rectangle, Size};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const VIEWPORT: f32 = 1000.0;

/// A populated persisted snapshot for seeding the booted state.
fn populated_persisted() -> crate::ui::PersistedUiState {
    crate::ui::PersistedUiState {
        schema_version: CURRENT_SCHEMA_VERSION,
        left_panel_width: Some(280.0),
        right_panel_width: Some(200.0),
        window_width: Some(998.0),
        window_height: Some(688.0),
        font_size_scale: Some(1.25),
        ..Default::default()
    }
}

/// A fresh `AppState` over an in-memory UI-state store whose concrete handle
/// is returned alongside (for close/save assertions).
fn fresh_state() -> (AppState, Arc<InMemoryUiStateStorage>) {
    let storage = Arc::new(InMemoryUiStateStorage::new());
    let state = build_state(
        AppConfig::default(),
        &Bus::<ConfigArrived>::new(),
        Arc::new(InMemoryConfigStorage::new()),
        Arc::clone(&storage) as Arc<dyn crate::ui_iced::persisted::UiStateStorage>,
        populated_persisted(),
    );
    (state, storage)
}

/// An extra subscriber on the orchestrator's user-command bus, so a test
/// can see exactly which intents the reducer published.
fn command_spy(state: &AppState) -> BusReader<UserCommand> {
    state.app.orchestrator.user_command_bus.subscribe()
}

/// Drains a spy reader into a `Vec` of the commands it saw.
fn drained(spy: &BusReader<UserCommand>) -> Vec<UserCommand> {
    let mut seen = Vec::new();
    while let Ok(command) = spy.try_recv() {
        seen.push(command);
    }
    seen
}

/// Replaces the state's platform shell with a fresh [`RecordingOsShell`] and
/// hands back the handle to assert on.
///
/// Every reducer test that produces an OS side effect must go through this: the
/// production [`OpenerShell`](crate::ui_iced::os_shell::OpenerShell) would
/// really launch a browser or an editor, which is not test-environment safe
/// ([RUST-006]).
fn record_shell(state: &mut AppState) -> Arc<RecordingOsShell> {
    let shell = Arc::new(RecordingOsShell::new());
    let injected: Arc<dyn OsShell> = shell.clone();
    state.shell = injected;
    shell
}

fn user_file_operation_events(
    state: &AppState,
) -> tokio::sync::broadcast::Receiver<BackgroundEvent> {
    state.app.orchestrator.tx.subscribe()
}

fn receive_user_file_operation(
    receiver: &mut tokio::sync::broadcast::Receiver<BackgroundEvent>,
) -> BackgroundEvent {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime");
    runtime.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                match receiver.recv().await {
                    Ok(
                        event @ BackgroundEvent::Process(ProcessEvent::UserFileOperationCompleted(
                            _,
                        )),
                    ) => break event,
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        panic!("background event bus closed before the operation completed")
                    }
                }
            }
        })
        .await
        .expect("background file operation timed out")
    })
}

fn apply_user_file_operation(state: &mut AppState, event: BackgroundEvent) {
    let _ = update(
        state,
        Message::Inbound(InboundMessage::Background(Arc::new(event))),
    );
}

/// Resizes the state's viewport so width-dependent reductions have a
/// defined geometry.
fn with_viewport(state: &mut AppState, width: f32) {
    state.viewport = Size::new(width, 700.0);
}

/// Seeds the tree with rows **the way the reducer does**: into the
/// `FastMdApp::cached_tree_rows` cache with `tree_dirty` cleared, which is
/// exactly the cache transition `finish_frame` performs.
///
/// Seeding only `models.left.rows` would not survive the view-model rebuild that
/// every `update` runs - the rebuild would re-derive the rows from the real
/// filesystem and the seeded rows would be gone before the message under test is
/// reduced.
fn seed_rows(state: &mut AppState, rows: Vec<FlatRow>) {
    let rows = Arc::new(rows);
    state.app.cached_tree_rows = Some(Arc::clone(&rows));
    state.app.orchestrator.selection.tree_dirty = false;
    state.models.left.rows = rows;
}

fn file_row(path: &str) -> FlatRow {
    FlatRow {
        depth: 0,
        name: PathBuf::from(path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
        path: PathBuf::from(path),
        is_dir: false,
        is_expanded: false,
    }
}

fn dir_row(path: &str) -> FlatRow {
    FlatRow {
        depth: 0,
        name: PathBuf::from(path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
        path: PathBuf::from(path),
        is_dir: true,
        is_expanded: true,
    }
}

/// A prompt candidate identified by `name`, for the batch re-index tests.
fn prompt(name: &str) -> PromptInfo {
    PromptInfo {
        path: PathBuf::from("/prompts").join(name),
        display_name: name.to_string(),
        library_name: "System".to_string(),
        content: format!("{name} body"),
    }
}

// ───────────────────────────── Window ─────────────────────────────

#[test]
fn test_update_window_resized_tracks_viewport() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Window(WindowMessage::Resized {
            id: iced::window::Id::unique(),
            size: Size::new(VIEWPORT, 700.0),
        }),
    );
    assert_eq!(state.viewport, Size::new(VIEWPORT, 700.0));
}

#[test]
fn test_update_window_resized_ignores_zero_minimized_size() {
    let (mut state, _storage) = fresh_state();
    state.viewport = Size::new(1200.0, 700.0);
    let _ = update(
        &mut state,
        Message::Window(WindowMessage::Resized {
            id: iced::window::Id::unique(),
            size: Size::new(0.0, 0.0),
        }),
    );
    assert_eq!(
        state.viewport,
        Size::new(1200.0, 700.0),
        "minimized 0x0 resize must not clobber the valid viewport"
    );
}

#[test]
fn test_update_window_resized_replays_remembered_pane_widths_into_grid() {
    use crate::ui_iced::layout::{PANE_SPACING_PIXELS, apply_pane_widths};

    let (mut state, _storage) = fresh_state();
    state.viewport = Size::new(1000.0, 700.0);
    state.app.layout.set_width(Some(250.0));
    state.app.layout.set_right_width(Some(180.0));
    apply_pane_widths(&mut state.panes, &state.band, &state.app.layout, 1000.0);

    let _ = update(
        &mut state,
        Message::Window(WindowMessage::Resized {
            id: iced::window::Id::unique(),
            size: Size::new(1600.0, 900.0),
        }),
    );

    let regions = state
        .panes
        .layout()
        .pane_regions(PANE_SPACING_PIXELS, 50.0, state.viewport);
    let left_w = regions[&state.band.left].width;
    let right_w = regions[&state.band.right].width;
    assert!(
        (left_w - 250.0).abs() <= 1.0,
        "resizing the window must preserve the remembered 250px left pane, got {left_w}"
    );
    assert!(
        (right_w - 180.0).abs() <= 1.0,
        "resizing the window must preserve the remembered 180px right pane, got {right_w}"
    );
}

#[test]
fn test_update_scale_baseline_stores_os_scale() {
    let (mut state, _storage) = fresh_state();
    assert!(state.os_scale.is_none());
    let _ = update(
        &mut state,
        Message::Window(WindowMessage::ScaleBaseline(1.5)),
    );
    assert_eq!(state.os_scale, Some(1.5));
    assert_eq!(
        state.effective_scale_factor(),
        1.5 * 1.25,
        "on-screen scale is baseline × persisted multiplier"
    );
    assert_eq!(
        state.requested_scale_factor(),
        1.25,
        "the iced request must stay the user multiplier: iced applies the OS factor itself"
    );
}

#[test]
fn test_update_pane_resized_applies_clamped_widths_and_syncs_persisted() {
    let (mut state, _storage) = fresh_state();
    with_viewport(&mut state, VIEWPORT);

    let event = ResizeEvent {
        split: state.band.left_split,
        ratio: 0.25,
    };
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::PaneResized(event)),
    );

    assert_eq!(
        state.app.layout().left_panel_width,
        Some(200.0),
        "25% of 1000 clamps to the 20% cap ([UI-016])"
    );
    assert_eq!(
        state.app.persisted_ui_state.left_panel_width,
        Some(200.0),
        "the persisted snapshot stays in sync for the close-time save"
    );
}

#[test]
fn test_close_snapshot_persists_before_close_reduction() {
    let (mut state, storage) = fresh_state();
    state.app.layout.set_width(Some(184.0));

    let _ = update(
        &mut state,
        Message::Window(WindowMessage::CloseSnapshotCaptured(
            crate::ui_iced::message::WindowSnapshot {
                id: iced::window::Id::unique(),
                minimized: false,
                size: Size::new(1234.0, 567.0),
                position: Some(Point::new(11.0, 22.0)),
            },
        )),
    );

    let json = storage.saved_json().expect("state must be persisted");
    assert!(json.contains("1234"), "saved payload: {json}");
    assert!(json.contains("567"), "saved payload: {json}");
    assert!(
        json.contains("184"),
        "panel width rides the snapshot: {json}"
    );
}

#[test]
fn test_close_metrics_carry_over_expanded_dirs_and_about_stamp() {
    let (mut state, storage) = fresh_state();
    let mut dirs = std::collections::HashSet::new();
    dirs.insert(PathBuf::from("/notes/work"));
    state.app.persisted_ui_state.expanded_dirs = dirs;
    state.app.persisted_ui_state.about_shown_for_version = Some("0.2.0".to_owned());

    let _ = update(
        &mut state,
        Message::Window(WindowMessage::CloseSnapshotCaptured(
            crate::ui_iced::message::WindowSnapshot {
                id: iced::window::Id::unique(),
                minimized: false,
                size: Size::new(500.0, 400.0),
                position: None,
            },
        )),
    );

    let json = storage.saved_json().expect("payload saved");
    assert!(json.contains("notes/work"));
    assert!(json.contains("0.2.0"));
    assert!(json.contains("\"window_x\":null"), "saved payload: {json}");
}

#[test]
fn test_close_snapshot_when_minimized_preserves_prior_window_geometry() {
    let (mut state, storage) = fresh_state();
    state.app.persisted_ui_state.window_width = Some(1200.0);
    state.app.persisted_ui_state.window_height = Some(800.0);
    state.app.persisted_ui_state.window_x = Some(100.0);
    state.app.persisted_ui_state.window_y = Some(50.0);

    let task = update(
        &mut state,
        Message::Window(WindowMessage::CloseSnapshotCaptured(
            crate::ui_iced::message::WindowSnapshot {
                id: iced::window::Id::unique(),
                minimized: true,
                size: Size::new(0.0, 0.0),
                position: Some(Point::new(-25600.0, -25600.0)),
            },
        )),
    );

    assert!(task.units() >= 1, "close task must still be returned");
    let json = storage.saved_json().expect("state must be persisted");
    assert!(json.contains("1200"), "width preserved: {json}");
    assert!(json.contains("800"), "height preserved: {json}");
    assert!(json.contains("100"), "x preserved: {json}");
    assert!(json.contains("50"), "y preserved: {json}");

    // Even if the runtime reports a non-zero size while `minimized: true`,
    // prior normal window geometry must still be preserved.
    let task2 = update(
        &mut state,
        Message::Window(WindowMessage::CloseSnapshotCaptured(
            crate::ui_iced::message::WindowSnapshot {
                id: iced::window::Id::unique(),
                minimized: true,
                size: Size::new(900.0, 650.0),
                position: Some(Point::new(10.0, 10.0)),
            },
        )),
    );
    assert!(task2.units() >= 1, "close task must still be returned");
    assert_eq!(state.app.persisted_ui_state.window_width, Some(1200.0));
    assert_eq!(state.app.persisted_ui_state.window_height, Some(800.0));
    assert_eq!(state.app.persisted_ui_state.window_x, Some(100.0));
    assert_eq!(state.app.persisted_ui_state.window_y, Some(50.0));
}

// ───────────────────────────── Layout ─────────────────────────────

#[test]
fn test_cursor_moved_is_stored_as_the_overlay_anchor_source() {
    let (mut state, _storage) = fresh_state();
    assert!(state.overlay.cursor.is_none());
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::CursorMoved {
            point: Point::new(37.0, 91.0),
        }),
    );
    assert_eq!(state.overlay.cursor, Some(Point::new(37.0, 91.0)));
}

#[test]
fn test_cursor_moved_records_position_without_rebuilding_view_models() {
    let (mut state, _storage) = fresh_state();
    let tabs_before = state.models.center.tabs.len();

    state
        .app
        .orchestrator
        .tabs
        .tabs
        .push(PathBuf::from("/notes/unrebuilt.md"));

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::CursorMoved {
            point: Point::new(42.0, 84.0),
        }),
    );

    assert_eq!(state.overlay.cursor, Some(Point::new(42.0, 84.0)));
    assert_eq!(
        state.models.center.tabs.len(),
        tabs_before,
        "CursorMoved must not run finish_frame / rebuild_view_models"
    );

    let viewport = state.viewport;
    let _ = update(
        &mut state,
        Message::Window(WindowMessage::Resized {
            id: iced::window::Id::unique(),
            size: viewport,
        }),
    );
    assert_eq!(
        state.models.center.tabs.len(),
        tabs_before + 1,
        "a subsequent center-dirtying message must rebuild the center view-model"
    );
}

#[test]
fn test_tree_auto_fit_sets_and_persists_the_left_panel_width() {
    let (mut state, _storage) = fresh_state();
    with_viewport(&mut state, VIEWPORT);
    seed_rows(
        &mut state,
        vec![dir_row("/notes/a-very-long-directory-name-that-needs-room")],
    );

    let _ = update(&mut state, Message::Layout(LayoutMessage::TreeAutoFit));

    let width = state
        .app
        .layout()
        .left_panel_width
        .expect("auto-fit must set a width");
    assert!(width > 0.0, "auto-fit produced {width}");
    assert!(
        width <= VIEWPORT * 0.2 + f32::EPSILON,
        "auto-fit respects the UI-016 20% cap, got {width}"
    );
    assert_eq!(state.app.persisted_ui_state.left_panel_width, Some(width));
}

// The four helpers below pair each auto-fit request with the panel width it
// must not clobber when there is nothing to measure against.

/// Remembers the left panel's width.
fn remember_left_width(state: &mut AppState) {
    state.app.layout.set_width(Some(222.0));
}

/// Remembers the right panel's width.
fn remember_right_width(state: &mut AppState) {
    state.app.layout.set_right_width(Some(222.0));
}

/// Reads the left panel's width back.
fn left_panel_width(state: &AppState) -> Option<f32> {
    state.app.layout().left_panel_width
}

/// Reads the right panel's width back.
fn right_panel_width(state: &AppState) -> Option<f32> {
    state.app.layout().right_panel_width
}

/// Neither auto-fit may clobber a remembered width when there is no viewport to
/// measure against.
#[test]
fn test_auto_fit_on_a_non_positive_viewport_keeps_the_remembered_width() {
    for (case, message, remember, remembered_width) in [
        (
            "tree auto-fit",
            LayoutMessage::TreeAutoFit,
            remember_left_width as fn(&mut AppState),
            left_panel_width as fn(&AppState) -> Option<f32>,
        ),
        (
            "ToC auto-fit",
            LayoutMessage::TocAutoFit,
            remember_right_width as fn(&mut AppState),
            right_panel_width as fn(&AppState) -> Option<f32>,
        ),
    ] {
        let (mut state, _storage) = fresh_state();
        state.viewport = Size::new(0.0, 0.0);
        remember(&mut state);

        let _ = update(&mut state, Message::Layout(message));

        assert_eq!(
            remembered_width(&state),
            Some(222.0),
            "{case}: a zero-width viewport must not clobber the remembered width"
        );
    }
}

// ─────────────────────── right (ToC) panel auto-fit, defect #14 ───────────────

/// A ToC whose single heading is short enough that the fit lands on the
/// right-panel minimum rather than on the content width.
fn short_toc(state: &mut AppState) {
    state.app.orchestrator.tabs.toc = vec![crate::markdown::ToCEntry::new("Intro", 1, "Intro")];
}

#[test]
fn test_toc_auto_fit_sets_and_persists_the_right_panel_width() {
    let (mut state, _storage) = fresh_state();
    with_viewport(&mut state, VIEWPORT);
    short_toc(&mut state);

    let _ = update(&mut state, Message::Layout(LayoutMessage::TocAutoFit));

    let width = state
        .app
        .layout()
        .right_panel_width
        .expect("auto-fit must set a width");
    assert!(
        (width - RIGHT_PANEL_MIN_WIDTH).abs() < 1.0,
        "a one-word ToC should land on the {RIGHT_PANEL_MIN_WIDTH}px floor, got {width}"
    );
    assert_eq!(state.app.persisted_ui_state.right_panel_width, Some(width));
}

#[test]
fn test_toc_auto_fit_respects_the_ui_016_cap() {
    let (mut state, _storage) = fresh_state();
    with_viewport(&mut state, VIEWPORT);
    state.app.orchestrator.tabs.toc = vec![crate::markdown::ToCEntry::new(
        "Implementing the Fair Table Width Algorithm across every renderer in the workspace",
        1,
        "long",
    )];

    let _ = update(&mut state, Message::Layout(LayoutMessage::TocAutoFit));

    let width = state.app.layout().right_panel_width.unwrap_or_default();
    assert!(
        width <= VIEWPORT * RIGHT_PANEL_MAX_WIDTH_FRACTION + f32::EPSILON,
        "auto-fit must not exceed the 30% cap, got {width}"
    );
}

/// Landing a `FileLoaded` result populates the document and ToC without
/// resizing the right (agent) pane.
#[test]
fn test_document_load_fits_the_right_panel_to_its_headings() {
    let (mut state, _storage) = fresh_state();
    with_viewport(&mut state, VIEWPORT);
    state.app.layout.set_right_width(Some(400.0));
    let path = PathBuf::from("/notes/short.md");
    state.app.orchestrator.selection.select_file(path.clone());

    let event = BackgroundEvent::Process(ProcessEvent::FileLoaded {
        path,
        content: Ok("# Intro".to_string()),
    });
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Background(Arc::new(event))),
    );

    assert_eq!(
        state.app.layout().right_panel_width,
        Some(400.0),
        "loading a markdown document must leave the agent right-pane width unchanged"
    );
}

/// A load the orchestrator drops — a file the user has already moved on from —
/// must not re-fit: the fit follows the heading set that is actually on screen,
/// not the mere arrival of a message.
#[test]
fn test_a_dropped_document_load_does_not_refit_the_right_panel() {
    let (mut state, _storage) = fresh_state();
    with_viewport(&mut state, VIEWPORT);
    state.app.layout.set_right_width(Some(400.0));

    let current = PathBuf::from("/notes/current.md");
    state
        .app
        .orchestrator
        .selection
        .select_file(current.clone());
    state.app.orchestrator.pending_file_load = Some(current);

    let event = BackgroundEvent::Process(ProcessEvent::FileLoaded {
        path: PathBuf::from("/notes/abandoned.md"),
        content: Ok("# Intro".to_string()),
    });
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Background(Arc::new(event))),
    );

    assert!(
        state.app.orchestrator.tabs.toc.is_empty(),
        "the fixture assumes the orchestrator dropped this load"
    );
    assert_eq!(
        state.app.layout().right_panel_width,
        Some(400.0),
        "a dropped load changes no headings, so it must not move the pane"
    );
}

// ───────────────────────────── Command ─────────────────────────────

#[test]
fn test_command_channel_publishes_and_executes() {
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    assert!(state.app.tags().selected_tag.is_none());

    let _ = update(
        &mut state,
        Message::Command(UserCommand::SelectTagFilter(Some("iced".to_string()))),
    );

    assert_eq!(
        state.app.tags().selected_tag.as_deref(),
        Some("iced"),
        "the command must be executed via the orchestrator drain"
    );
    assert_eq!(
        drained(&spy),
        vec![UserCommand::SelectTagFilter(Some("iced".to_string()))],
        "the intent must also be observable on the bus"
    );
}

#[test]
fn test_delete_is_intercepted_and_deferred_to_the_confirm_dialog() {
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let path = PathBuf::from("/notes/gone.md");

    let _ = update(
        &mut state,
        Message::Command(UserCommand::Delete(path.clone())),
    );

    assert_eq!(
        state.overlay.dialog.kind(),
        Some(&DialogKind::DeleteConfirm { path: path.clone() }),
        "the iced port asks before deleting (new behaviour)"
    );
    assert_eq!(
        drained(&spy),
        Vec::<UserCommand>::new(),
        "an unconfirmed delete must never reach the executor"
    );

    let _ = update(&mut state, Message::Dialog(DialogMessage::Submitted));

    assert_eq!(
        drained(&spy),
        vec![UserCommand::Delete(path)],
        "confirming publishes the self-contained intent"
    );
    assert!(
        !state.overlay.dialog.is_open(),
        "a completed submit closes the dialog"
    );
}

#[test]
fn test_rename_opens_the_dialog_prefilled_with_the_current_name() {
    let (mut state, _storage) = fresh_state();
    let path = PathBuf::from("/notes/report.md");

    let _ = update(
        &mut state,
        Message::Command(UserCommand::Rename(path.clone())),
    );

    assert_eq!(
        state.overlay.dialog.kind(),
        Some(&DialogKind::Rename { path: path.clone() })
    );
    assert_eq!(
        state.overlay.dialog.pending_name(),
        crate::ui::tree::flatten::initial_rename_value(&path, "report.md"),
        "the rename reducer must pre-fill the dialog field"
    );
}

#[test]
fn test_move_dialog_gets_the_visible_directories_as_destinations() {
    let (mut state, _storage) = fresh_state();
    seed_rows(
        &mut state,
        vec![dir_row("/notes/work"), file_row("/notes/a.md")],
    );

    let _ = update(
        &mut state,
        Message::Command(UserCommand::Move(PathBuf::from("/notes/a.md"))),
    );

    assert_eq!(
        state.overlay.dialog.destinations(),
        &[MoveDestination::from(PathBuf::from("/notes/work"))],
        "only directory rows are move destinations"
    );
}

#[test]
fn test_move_dialog_shows_virtual_paths_for_destinations() {
    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.content_libraries = vec![ContentLibrary {
        name: "Notes".to_string(),
        root_folder: "/notes".to_string(),
        kind: "text".to_string(),
        readonly: false,
        priority: 0,
    }];
    seed_rows(
        &mut state,
        vec![dir_row("/notes/work"), file_row("/notes/a.md")],
    );

    let _ = update(
        &mut state,
        Message::Command(UserCommand::Move(PathBuf::from("/notes/a.md"))),
    );

    let control = state
        .overlay
        .dialog
        .kind()
        .unwrap()
        .input_control(&state.overlay.dialog);
    let hoarfrost::surface::input_dialog::InputControl::FolderList { folders, .. } = control else {
        panic!("expected folder list");
    };
    assert_eq!(
        folders,
        vec!["Notes/work".to_string()],
        "move dialog destination list must display virtual paths instead of real paths"
    );
}

#[test]
fn test_create_commands_open_their_name_entry_dialogs() {
    let (mut state, _storage) = fresh_state();

    let _ = update(
        &mut state,
        Message::Command(UserCommand::CreateDirectory {
            parent: PathBuf::from("/notes"),
        }),
    );
    assert_eq!(
        state.overlay.dialog.kind(),
        Some(&DialogKind::CreateDirectory {
            parent: PathBuf::from("/notes")
        })
    );

    let _ = update(
        &mut state,
        Message::Command(UserCommand::CreateDocument {
            parent: PathBuf::from("/docs"),
        }),
    );
    assert_eq!(
        state.overlay.dialog.kind(),
        Some(&DialogKind::CreateDocument {
            parent: PathBuf::from("/docs")
        })
    );
}

#[test]
fn an_absorbed_card_press_leaves_the_dialog_open_and_unchanged() {
    // UIF-INP-002: the card's hit-capture boundary reports the press it
    // swallowed, and the reducer's answer is deliberately nothing. A
    // click on a disabled `Ok`, on the padding ring, or on dead space
    // between rows must not read as a dismissal.
    //
    // `CreateDirectory` is the fixture precisely because it opens with an
    // empty field: `can_confirm()` is false, so this is the exact state
    // in which a disabled-`Ok` click happens.
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Command(UserCommand::CreateDirectory {
            parent: PathBuf::from("/notes"),
        }),
    );
    let before = state.overlay.dialog.clone();
    assert!(before.is_open());
    assert!(
        !before.can_confirm(),
        "an empty create field must render `Ok` disabled"
    );

    let _ = update(&mut state, Message::Dialog(DialogMessage::Absorbed));

    assert!(
        state.overlay.dialog.is_open(),
        "absorption is not dismissal"
    );
    assert_eq!(state.overlay.dialog, before);
}

#[test]
fn a_blur_message_commits_the_field_through_the_reducer() {
    // The framework field reports `FocusChanged(false)`; the reducer turns
    // that into the commit boundary `UIF-PRIN-009` names, and the card
    // shows what it had been withholding.
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Command(UserCommand::CreateDirectory {
            parent: PathBuf::from("/notes"),
        }),
    );
    assert!(!state.overlay.dialog.is_touched());
    assert!(state.overlay.dialog.painted_error().is_none());

    let _ = update(&mut state, Message::Dialog(DialogMessage::Blurred));

    assert!(state.overlay.dialog.is_touched());
    assert_eq!(
        state.overlay.dialog.painted_error(),
        Some(crate::ui::strings::DIALOG_NAME_EMPTY_ERROR),
        "leaving the field makes the withheld invalid visible"
    );
}

#[test]
fn a_disallowed_character_reaches_the_card_without_a_commit() {
    // The keystroke itself, not any commit boundary, puts the red on the
    // screen: the reducer only stores what the framework said.
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Command(UserCommand::Rename(PathBuf::from("/notes/a.md"))),
    );
    let _ = update(
        &mut state,
        Message::Dialog(DialogMessage::NameChanged {
            text: "a/b".to_string(),
        }),
    );

    assert!(
        !state.overlay.dialog.is_touched(),
        "typing never commits the field"
    );
    assert_eq!(
        state.overlay.dialog.painted_error(),
        Some(crate::ui::strings::DIALOG_NAME_UNSAFE_ERROR),
        "and the card still paints the disallowed-character flag"
    );
    assert!(!state.overlay.dialog.can_confirm());
}

#[test]
fn test_window_opening_commands_open_their_iced_windows() {
    let (mut state, _storage) = fresh_state();

    let _ = update(&mut state, Message::Command(UserCommand::OpenBatchDialog));
    assert!(state.overlay.batch.is_open());

    let _ = update(&mut state, Message::Command(UserCommand::OpenToolsDialog));
    assert!(state.overlay.tools.is_open());

    let _ = update(&mut state, Message::Command(UserCommand::OpenAboutDialog));
    assert!(state.overlay.about.is_about());
}

#[test]
fn test_cancel_batch_closes_the_dialog_after_cancelling() {
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    state.overlay.batch.open(state.models.batch.clone());

    let _ = update(&mut state, Message::Command(UserCommand::CancelBatch));

    assert_eq!(drained(&spy), vec![UserCommand::CancelBatch]);
    assert!(
        !state.overlay.batch.is_open(),
        "CancelBatch dismisses the dialog"
    );
}

#[test]
fn test_clear_debug_entries_collapses_the_expanded_rows() {
    let (mut state, _storage) = fresh_state();
    state.overlay.debug.toggle_entry(3);
    state.overlay.debug.toggle_entry(7);
    assert_eq!(state.overlay.debug.expanded_count(), 2);

    let _ = update(&mut state, Message::Command(UserCommand::ClearDebugEntries));

    assert_eq!(
        state.overlay.debug.expanded_count(),
        0,
        "row ids are positional; a stale expansion would open the wrong entry"
    );
}

#[test]
fn test_open_in_editor_lifts_the_text_buffer_into_an_editor_view_model() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let path = dir.path().join("note.md");
    std::fs::write(&path, "---\ntitle: Hi\n---\nBody text\n").expect("write seed");

    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.inline_editor_enabled = true;
    let mut events = user_file_operation_events(&state);

    let _ = update(
        &mut state,
        Message::Command(UserCommand::OpenInEditor(path.clone())),
    );
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);

    let vm = state.overlay.editor.as_ref().expect("editor must open");
    assert_eq!(vm.path(), path.as_path());
    // `TextBuffer::open` stores `DocumentContent::parse(raw).body`
    // verbatim (`ui/text_buffer.rs:302-304`), and that body keeps the newline the
    // parser leaves after the closing `---`. The front matter is the full fenced
    // block, exactly as `EditorViewModel`'s own contract pins it
    // (`editor_tests::open_shows_only_the_body_and_caches_the_front_matter`).
    assert_eq!(vm.text(), "\nBody text\n");
    assert_eq!(vm.front_matter(), Some("---\ntitle: Hi\n---"));
    assert!(
        !vm.text().contains("title: Hi"),
        "front matter must never reach the editable body"
    );
}

#[test]
fn test_editor_open_then_save_round_trips_the_file_byte_for_byte() {
    // The leading newline is load-bearing, not cosmetic: `DocumentContent`'s
    // `Display` joins front matter and body with NO separator
    // (`markdown/document.rs:64-72`), so stripping it would write
    // `---\ntitle: Hi\n---Body text` back to disk and break the front-matter
    // fence for every other consumer.
    let dir = tempfile::TempDir::new().expect("temp dir");
    let original = "---\ntitle: Hi\n---\nBody text\n";
    let path = dir.path().join("roundtrip.md");
    std::fs::write(&path, original).expect("write seed");

    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.inline_editor_enabled = true;
    let mut events = user_file_operation_events(&state);

    let _ = update(
        &mut state,
        Message::Command(UserCommand::OpenInEditor(path.clone())),
    );
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);
    let _ = update(
        &mut state,
        Message::Editor(EditorMessage::SaveRequested { path: path.clone() }),
    );
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);

    assert_eq!(
        std::fs::read_to_string(&path).expect("read back"),
        original,
        "an untouched open then save must not change a single byte"
    );
}

#[test]
fn editor_save_completes_through_a_background_result() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let path = dir.path().join("deferred-save.md");
    let original = "original";
    std::fs::write(&path, original).expect("write seed");
    let (mut state, _storage) = fresh_state();
    state.overlay.editor = Some(crate::ui_iced::editor::EditorViewModel::open(
        &path, "updated",
    ));
    let mut events = user_file_operation_events(&state);

    let task = update(
        &mut state,
        Message::Editor(EditorMessage::SaveRequested { path: path.clone() }),
    );

    assert_eq!(task.units(), 0, "the reducer only queues background I/O");
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "updated");
}

#[test]
fn test_open_in_editor_does_not_mount_when_background_read_fails() {
    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.inline_editor_enabled = true;
    let mut events = user_file_operation_events(&state);

    let _ = update(
        &mut state,
        Message::Command(UserCommand::OpenInEditor(PathBuf::from("/notes/a.md"))),
    );
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);

    assert!(
        state.overlay.editor.is_none(),
        "a failed background read must not mount an editor"
    );
}

#[test]
fn editor_open_result_for_a_superseded_path_does_not_mount_the_editor() {
    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.inline_editor_enabled = true;
    let old_path = PathBuf::from("/tmp/old-editor.md");
    let current_path = PathBuf::from("/tmp/current-editor.md");
    state.app.orchestrator.pending_editor_open = Some(current_path.clone());

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Background(Arc::new(
            BackgroundEvent::Process(ProcessEvent::UserFileOperationCompleted(
                crate::background::UserFileOperationResult::EditorOpened {
                    path: old_path,
                    content: Ok(Some("stale contents".to_string())),
                },
            )),
        ))),
    );

    assert!(state.overlay.editor.is_none());
    assert_eq!(
        state.app.orchestrator.pending_editor_open,
        Some(current_path)
    );
}

// ───────────────────────────── Tree ─────────────────────────────

/// The visible labels of the mounted context menu's root card, separators
/// excluded — i.e. the rows the user can actually pick.
fn context_menu_labels(state: &AppState) -> Vec<String> {
    let menu = state
        .overlay
        .context_menu
        .as_ref()
        .expect("a context menu is open");
    let root = crate::ui_iced::context_menu::root_id(&menu.target);
    menu.cascade
        .card_menu(&root)
        .expect("the root card is open")
        .rows()
        .iter()
        .filter(|row| !row.is_separator())
        .map(|row| row.label().to_owned())
        .collect()
}

#[test]
fn test_tree_context_menu_is_built_from_the_row_and_anchored_at_the_cursor() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, vec![file_row("/notes/a.md")]);
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::CursorMoved {
            point: Point::new(64.0, 128.0),
        }),
    );

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ContextMenuOpened {
            path: PathBuf::from("/notes/a.md"),
        }),
    );

    let menu = state.overlay.context_menu.as_ref().expect("menu opens");
    assert_eq!(menu.anchor, Point::new(64.0, 128.0));
    assert!(
        !context_menu_labels(&state).is_empty(),
        "a file row always has context-menu rows"
    );
    assert_eq!(state.mounted_layers(), vec![OverlayLayer::ContextMenu]);
}

#[test]
fn test_tree_context_menu_for_an_unknown_row_mounts_nothing() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ContextMenuOpened {
            path: PathBuf::from("/notes/missing.md"),
        }),
    );
    assert_eq!(
        state.mounted_layers(),
        Vec::<OverlayLayer>::new(),
        "an empty menu must not block input"
    );
}

#[test]
fn test_tree_context_menu_closes() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, vec![file_row("/notes/a.md")]);
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ContextMenuOpened {
            path: PathBuf::from("/notes/a.md"),
        }),
    );
    let _ = update(&mut state, Message::Tree(TreeMessage::ContextMenuClosed));
    assert!(state.overlay.context_menu.is_none());
}

/// Regression: picking a context-menu row ran the action but left the card
/// pinned on screen. A menu row carries its own intent, so handling
/// one must also dismiss the menu the way a native dropdown closes.
#[test]
fn test_activating_a_context_menu_row_dismisses_the_menu() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, vec![file_row("/notes/a.md")]);
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ContextMenuOpened {
            path: PathBuf::from("/notes/a.md"),
        }),
    );
    assert!(
        state.overlay.context_menu.is_some(),
        "precondition: the menu is open"
    );

    // An empty multi-select delete is the benign stand-in for a picked row: it
    // rides the same dismissal arm without touching the filesystem.
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::DeleteSelectedRequested { paths: Vec::new() }),
    );

    assert!(
        state.overlay.context_menu.is_none(),
        "picking a row must close the menu"
    );
    assert_eq!(
        state.mounted_layers(),
        Vec::<OverlayLayer>::new(),
        "a dismissed menu must stop blocking input"
    );
}

/// A picked `Message::Command` row dismisses the menu too — that is the channel
/// every application intent in both the tree and the tab menu rides.
#[test]
fn test_command_row_dismisses_the_context_menu() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, vec![file_row("/notes/a.md")]);
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ContextMenuOpened {
            path: PathBuf::from("/notes/a.md"),
        }),
    );

    // `SelectFile` is the in-process, side-effect-free member of the row set.
    let _ = update(
        &mut state,
        Message::Command(UserCommand::SelectFile {
            path: PathBuf::from("/notes/a.md"),
            multi: false,
        }),
    );

    assert!(
        state.overlay.context_menu.is_none(),
        "a command row must close the menu"
    );
}

/// The full row vocabulary the two menu builders emit, pinned against the pure
/// predicate so a newly added menu row kind cannot silently skip dismissal.
#[test]
fn dismisses_context_menu_covers_the_row_message_vocabulary() {
    // Every intent a menu row can carry.
    assert!(dismisses_context_menu(&Message::Command(
        UserCommand::CopyPath(PathBuf::from("/notes/a.md"))
    )));
    assert!(dismisses_context_menu(&Message::Tree(
        TreeMessage::RunAsPromptRequested {
            path: PathBuf::from("/notes/a.md")
        }
    )));
    assert!(dismisses_context_menu(&Message::Tree(
        TreeMessage::SkillRunRequested(Box::new(crate::ui_iced::message::SkillRunRequest {
            skill: PathBuf::from("/skills/s.md"),
            target_dir: None,
            target_file: None,
        }))
    )));
    assert!(dismisses_context_menu(&Message::Tree(
        TreeMessage::PrintRequested {
            path: PathBuf::from("/notes/a.md")
        }
    )));
    assert!(dismisses_context_menu(&Message::Tree(
        TreeMessage::DeleteSelectedRequested {
            paths: vec![PathBuf::from("/notes/a.md")]
        }
    )));

    // Non-activation traffic must leave an open menu alone.
    assert!(!dismisses_context_menu(&Message::Tree(
        TreeMessage::ContextMenuOpened {
            path: PathBuf::from("/notes/a.md")
        }
    )));
    assert!(!dismisses_context_menu(&Message::Tree(
        TreeMessage::ContextMenuClosed
    )));
    assert!(!dismisses_context_menu(&Message::Layout(
        LayoutMessage::CursorMoved {
            point: Point::new(1.0, 2.0)
        }
    )));
    assert!(!dismisses_context_menu(&Message::Menu(MenuMessage::Closed)));

    // Selection and prompt menu activations dismiss the menu.
    assert!(dismisses_context_menu(&Message::Selection(
        SelectionMessage::CopyRequested {
            surface: crate::ui_iced::selectable_text::SelectionSurfaceId::MarkdownViewer,
        }
    )));
    assert!(dismisses_context_menu(&Message::Selection(
        SelectionMessage::SelectAllRequested {
            surface: crate::ui_iced::selectable_text::SelectionSurfaceId::AgentTranscript,
        }
    )));
    assert!(dismisses_context_menu(&Message::Agent(
        AgentMessage::PromptCutRequested { selection: (0, 2) }
    )));
    assert!(dismisses_context_menu(&Message::Agent(
        AgentMessage::PromptCopyRequested { selection: (0, 2) }
    )));
    assert!(dismisses_context_menu(&Message::Agent(
        AgentMessage::PromptPasteRequested {
            selection: None,
            cursor_pos: 0,
        }
    )));
    assert!(dismisses_context_menu(&Message::Agent(
        AgentMessage::PromptSelectAllRequested
    )));

    // Open/clear/receive messages must NOT self-dismiss the context menu.
    assert!(!dismisses_context_menu(&Message::Selection(
        SelectionMessage::ContextMenuOpened {
            surface: crate::ui_iced::selectable_text::SelectionSurfaceId::MarkdownViewer,
        }
    )));
    assert!(!dismisses_context_menu(&Message::Selection(
        SelectionMessage::Cleared
    )));
    assert!(!dismisses_context_menu(&Message::Agent(
        AgentMessage::PromptContextMenuOpened {
            selection: Some((0, 2)),
            cursor_pos: 2,
        }
    )));
    assert!(!dismisses_context_menu(&Message::Agent(
        AgentMessage::PromptPasteReceived {
            text: Some("hi".to_string()),
            selection: None,
            cursor_pos: 0,
        }
    )));
}

#[test]
fn test_run_as_prompt_reads_the_body_and_runs_it_against_the_file() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let path = dir.path().join("prompt.md");
    std::fs::write(&path, "---\ntitle: T\n---\nSummarise this\n").expect("write seed");

    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let mut events = user_file_operation_events(&state);

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RunAsPromptRequested { path: path.clone() }),
    );
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);

    assert_eq!(
        drained(&spy),
        vec![UserCommand::RunSkillPrompt(Box::new(
            crate::bus::events::user_command::RunSkillPromptCommand {
                // the reducer publishes `DocumentContent::parse(&raw).body` verbatim
                // (`ui/tree/render.rs:145`), and that body keeps the newline the
                // parser leaves after the closing `---`.
                content: "\nSummarise this\n".to_string(),
                target_dir: None,
                target_file: Some(path),
            },
        ))],
        "front matter is stripped and the body becomes the prompt"
    );
}

#[test]
fn run_as_prompt_defers_file_read_until_its_background_task_runs() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let path = dir.path().join("deferred-prompt.md");
    std::fs::write(&path, "Read me").expect("write seed");
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let mut events = user_file_operation_events(&state);

    let task = update(
        &mut state,
        Message::Tree(TreeMessage::RunAsPromptRequested { path }),
    );

    assert_eq!(task.units(), 0, "the UI only queues the file read");
    assert!(
        drained(&spy).is_empty(),
        "prompt execution waits for file read"
    );
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);
    assert_eq!(drained(&spy).len(), 1, "prompt command follows file read");
}

#[test]
fn test_run_as_prompt_on_a_missing_file_logs_and_publishes_nothing() {
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let mut events = user_file_operation_events(&state);

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RunAsPromptRequested {
            path: PathBuf::from("/definitely/not/here.md"),
        }),
    );
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);

    assert_eq!(
        drained(&spy),
        Vec::<UserCommand>::new(),
        "a failed read must not publish a half-built prompt"
    );
}

#[test]
fn test_skill_run_carries_its_target_through_to_the_command() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let skill = dir.path().join("skill.md");
    std::fs::write(&skill, "Do the thing").expect("write seed");
    let target = dir.path().join("notes");

    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let mut events = user_file_operation_events(&state);

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::SkillRunRequested(Box::new(
            crate::ui_iced::message::SkillRunRequest {
                skill: skill.clone(),
                target_dir: Some(target.clone()),
                target_file: None,
            },
        ))),
    );
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);

    assert_eq!(
        drained(&spy),
        vec![UserCommand::RunSkillPrompt(Box::new(
            crate::bus::events::user_command::RunSkillPromptCommand {
                content: "Do the thing".to_string(),
                target_dir: Some(target),
                target_file: None,
            },
        ))]
    );
}

#[test]
fn test_print_requested_hands_the_job_to_a_task_not_the_ui_thread() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let path = dir.path().join("doc.md");
    std::fs::write(&path, "# Doc\n").expect("write seed");

    let (mut state, _storage) = fresh_state();
    // There is no `UserCommand::Print`, so nothing may be published. The
    // render-and-open work must ride a lazy iced Task: `units() > 0` proves a
    // real task was produced, and because the reducer never polls it no
    // browser is launched here.
    let spy = command_spy(&state);
    let task = update(
        &mut state,
        Message::Tree(TreeMessage::PrintRequested { path }),
    );
    assert_eq!(drained(&spy), Vec::<UserCommand>::new());
    assert!(task.units() > 0, "print must produce a Task, not none()");
}

#[test]
fn test_print_finished_reports_failure_without_publishing() {
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let task = update(
        &mut state,
        Message::Tree(TreeMessage::PrintFinished {
            path: PathBuf::from("/notes/a.md"),
            result: Err("no background channel".to_owned()),
        }),
    );
    // The failure is logged, never re-routed into a command.
    assert_eq!(task.units(), 0, "settling a print spawns no further work");
    assert_eq!(drained(&spy), Vec::<UserCommand>::new());
}

#[test]
fn test_delete_selected_fans_out_and_clears_the_selection() {
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    state
        .app
        .orchestrator
        .selection
        .selected_files
        .insert(PathBuf::from("/notes/a.md"));
    state
        .app
        .orchestrator
        .selection
        .selected_files
        .insert(PathBuf::from("/notes/b.md"));

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::DeleteSelectedRequested {
            paths: vec![PathBuf::from("/notes/a.md"), PathBuf::from("/notes/b.md")],
        }),
    );

    assert_eq!(
        drained(&spy),
        vec![
            UserCommand::Delete(PathBuf::from("/notes/a.md")),
            UserCommand::Delete(PathBuf::from("/notes/b.md")),
        ],
        "one Delete per selected path, no confirm dialog"
    );
    assert!(state.app.orchestrator.selection.selected_files.is_empty());
    assert!(
        !state.overlay.dialog.is_open(),
        "the multi-select path deliberately bypasses the confirm dialog"
    );
}

// ───────────────────────────── Tab ─────────────────────────────

#[test]
fn test_tab_context_menu_opens_and_closes() {
    let (mut state, _storage) = fresh_state();
    state
        .app
        .orchestrator
        .tabs
        .tabs
        .push(PathBuf::from("/notes/a.md"));
    state.rebuild_view_models();
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::CursorMoved {
            point: Point::new(12.0, 34.0),
        }),
    );

    let _ = update(
        &mut state,
        Message::Tab(TabMessage::ContextMenuOpened { index: 0 }),
    );
    let menu = state.overlay.context_menu.as_ref().expect("menu opens");
    assert_eq!(menu.anchor, Point::new(12.0, 34.0));
    assert!(
        !context_menu_labels(&state).is_empty(),
        "the tab menu must have rows"
    );

    let _ = update(&mut state, Message::Tab(TabMessage::ContextMenuClosed));
    assert!(state.overlay.context_menu.is_none());
}

#[test]
fn test_tab_context_menu_for_a_missing_tab_mounts_nothing() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Tab(TabMessage::ContextMenuOpened { index: 9 }),
    );
    assert_eq!(state.mounted_layers(), Vec::<OverlayLayer>::new());
}

// ───────────────────────────── Menu (hamburger) ─────────────────────────────

/// Picks the root card's `Windows` row.
///
/// Under the framework engine there is no separate "open submenu" message:
/// a submenu card appears because its own row was activated, so this is the
/// one way the tests navigate a level down.
fn open_windows_submenu(state: &mut AppState) {
    use crate::ui_iced::hamburger::{HAMBURGER_MENU_ID, KEY_WINDOWS};
    use hoarfrost::surface::menu::model::MenuId;

    let root = MenuId::new(HAMBURGER_MENU_ID);
    let row = state
        .overlay
        .hamburger_cascade
        .card_menu(&root)
        .expect("the root card is open")
        .rows()
        .iter()
        .position(|row| row.key() == KEY_WINDOWS)
        .expect("the Windows row lives in the root card");
    let _ = update(
        state,
        Message::Menu(MenuMessage::RowPicked { card: root, row }),
    );
}

#[test]
fn test_menu_opened_flips_the_flag() {
    let (mut state, _storage) = fresh_state();
    assert!(!state.overlay.hamburger_open);
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    assert!(state.overlay.hamburger_open, "Opened must show the card");
    assert!(
        state.overlay.hamburger_cascade.is_open(),
        "the cascade must be mounted alongside the flag, not left empty"
    );
}

#[test]
fn test_menu_closed_clears_the_flag() {
    let (mut state, _storage) = fresh_state();
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    open_windows_submenu(&mut state);
    let _ = update(&mut state, Message::Menu(MenuMessage::Closed));
    assert!(
        !state.overlay.hamburger_open,
        "Closed must unmount the card"
    );
    assert!(
        !state.overlay.hamburger_cascade.is_open(),
        "the cascade must be unwound, not merely hidden"
    );
}

#[test]
fn test_submenu_requires_an_open_tree_and_stacks_rather_than_replacing() {
    use crate::ui_iced::hamburger::{HAMBURGER_MENU_ID, KEY_WINDOWS};
    use hoarfrost::surface::menu::model::{MenuId, submenu_id};

    let windows_card = submenu_id(&MenuId::new(HAMBURGER_MENU_ID), KEY_WINDOWS);

    // A row pick naming a card that was never mounted changes nothing: the
    // cascade has no root card to hang a child on.
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Menu(MenuMessage::RowPicked {
            card: windows_card.clone(),
            row: 0,
        }),
    );
    assert!(
        !state.overlay.hamburger_cascade.is_open(),
        "a submenu request cannot open the tree by itself"
    );
    assert!(
        state.overlay.hamburger_rects.is_empty(),
        "nothing is registered while the tree is closed"
    );

    // Picking the root card's Windows row mounts the child card beside the
    // root instead of replacing it.
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    open_windows_submenu(&mut state);
    assert_eq!(
        state.overlay.hamburger_cascade.depth(),
        2,
        "the submenu card stacks above the root"
    );
    assert_eq!(
        state.overlay.hamburger_cascade.open_cards()[1].id(),
        &windows_card,
        "the deep card is the Windows submenu"
    );
    assert!(
        state.overlay.hamburger_open,
        "stepping into a submenu does not dismiss the surface"
    );
}

#[test]
fn test_menu_row_activation_routes_the_command_and_closes() {
    use crate::ui_iced::hamburger::{HAMBURGER_MENU_ID, KEY_ABOUT};
    use hoarfrost::surface::menu::model::MenuId;

    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));

    let root = MenuId::new(HAMBURGER_MENU_ID);
    let row = state
        .overlay
        .hamburger_cascade
        .card_menu(&root)
        .expect("the root card is open")
        .rows()
        .iter()
        .position(|row| row.key() == KEY_ABOUT)
        .expect("the About row lives in the root card");
    let _ = update(
        &mut state,
        Message::Menu(MenuMessage::RowPicked { card: root, row }),
    );

    assert!(
        !state.overlay.hamburger_open,
        "a row pick must close the menu in the same reduction"
    );
    assert!(
        drained(&spy).contains(&UserCommand::OpenAboutDialog),
        "the row's own command must be routed"
    );
}

#[test]
fn test_menu_toggle_routes_its_new_value_and_stays_open() {
    use crate::ui_iced::hamburger::{
        HAMBURGER_MENU_ID, KEY_BACKGROUND_OPERATIONS, KEY_WINDOWS, hamburger_menu,
    };
    use hoarfrost::surface::menu::model::{MenuId, submenu_id};

    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let windows_card = submenu_id(&MenuId::new(HAMBURGER_MENU_ID), KEY_WINDOWS);
    let menu = hamburger_menu(&state.models.top);
    let windows = menu
        .rows()
        .iter()
        .find(|row| row.key() == KEY_WINDOWS)
        .and_then(|row| row.child())
        .expect("the Windows submenu");
    let toggle_row = windows
        .rows()
        .iter()
        .position(|row| row.key() == KEY_BACKGROUND_OPERATIONS)
        .expect("the background-operations row");

    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    open_windows_submenu(&mut state);
    let _ = update(
        &mut state,
        Message::Menu(MenuMessage::RowPicked {
            card: windows_card.clone(),
            row: toggle_row,
        }),
    );

    assert!(
        state.overlay.hamburger_open,
        "a Check row's StayOpen policy keeps the menu open"
    );
    assert_eq!(
        state.overlay.hamburger_cascade.depth(),
        2,
        "the active submenu card stays mounted after a toggle"
    );
    assert_eq!(
        state.overlay.hamburger_cascade.open_cards()[1].id(),
        &windows_card,
        "the toggle must not swap the branch it was picked from"
    );
    assert!(
        state
            .overlay
            .hamburger_cascade
            .card_menu(&windows_card)
            .and_then(|menu| menu.row(toggle_row))
            .is_some_and(|row| row.is_checked()),
        "the cascade committed the new checked value into its own model copy"
    );
    assert!(drained(&spy).contains(&UserCommand::ToggleBackgroundLogs(true)));
}

#[test]
fn test_hamburger_table_wrap_radio_switches_strategy_and_updates_rendered_table() {
    use crate::markdown::table_width::DeficitStrategy;
    use crate::ui_iced::hamburger::{HAMBURGER_MENU_ID, KEY_TABLE_WRAP, strategy_key};
    use crate::ui_iced::layout::apply_pane_widths;
    use hoarfrost::surface::menu::model::{MenuId, submenu_id};
    use std::sync::Mutex;

    let (mut state, _storage) = fresh_state();
    state.viewport = Size::new(1000.0, 700.0);
    state.app.layout.set_width(Some(200.0));
    state.app.layout.set_right_width(Some(150.0));
    apply_pane_widths(&mut state.panes, &state.band, &state.app.layout, 1000.0);

    // Multi-column asymmetric prose table where at least two prose columns must
    // wrap simultaneously inside the ~628px inner center pane width so every
    // FTWA strategy faces a genuine multi-column deficit trade-off.
    state
        .app
        .tabs_mut()
        .open_tab(PathBuf::from("/notes/table.md"));
    state.app.selection_mut().selected_file = Some(PathBuf::from("/notes/table.md"));
    state.app.orchestrator.tabs.current_markdown = "\
| Code | Summary | Detailed Description | Implementation Notes |\n\
| --- | --- | --- | --- |\n\
| A1 | Short summary with several words to wrap cleanly | This column carries a much longer multi word description that wraps cleanly across several lines when compressed | Extra technical remarks covering layout details and edge cases |\n\
| B2 | Another medium length summary entry for comparison | Second row with additional words so column breakpoints differ between columns in the deficit regime | Additional implementation remarks with distinct word lengths |\n"
        .to_string();
    state.rebuild_view_models();

    let root = MenuId::new(HAMBURGER_MENU_ID);
    let submenu_card = submenu_id(&root, KEY_TABLE_WRAP);
    let strategies = [
        DeficitStrategy::ProportionalToSlack,
        DeficitStrategy::BreakpointWaterFill,
        DeficitStrategy::WaterFillRatio,
        DeficitStrategy::LagrangePenalty,
        DeficitStrategy::HybridMinPenaltyWaterFill,
    ];

    let mut measured_widths: Vec<(DeficitStrategy, Vec<f32>)> = Vec::new();
    for strategy in strategies {
        // Open hamburger menu and step into the Table wrap algorithm submenu
        // (picking a radio row closes the menu).
        let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
        let table_wrap_row = state
            .overlay
            .hamburger_cascade
            .card_menu(&root)
            .expect("root hamburger card is open")
            .rows()
            .iter()
            .position(|row| row.key() == KEY_TABLE_WRAP)
            .expect("Table wrap algorithm row lives in the root card");
        let _ = update(
            &mut state,
            Message::Menu(MenuMessage::RowPicked {
                card: root.clone(),
                row: table_wrap_row,
            }),
        );

        let key = strategy_key(strategy);
        let row = state
            .overlay
            .hamburger_cascade
            .card_menu(&submenu_card)
            .expect("Table wrap algorithm submenu opens")
            .rows()
            .iter()
            .position(|r| r.key() == key)
            .unwrap_or_else(|| panic!("missing radio row for {strategy:?}"));

        let _ = update(
            &mut state,
            Message::Menu(MenuMessage::RowPicked {
                card: submenu_card.clone(),
                row,
            }),
        );

        assert!(
            !state.overlay.hamburger_open,
            "picking a strategy radio row must close the hamburger menu"
        );
        assert_eq!(
            state.app.orchestrator.config.deficit_strategy(),
            strategy,
            "picking {strategy:?} must update live config"
        );
        assert_eq!(
            state.models.top.current_strategy, strategy,
            "picking {strategy:?} must update top bar view model"
        );

        // Measure the 4 body cells of the first body row from the live view.
        let containers: Arc<Mutex<Vec<Rectangle>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&containers);
        let mut ui = iced_test::Simulator::with_size(
            iced_test::core::Settings::default(),
            state.viewport,
            crate::ui_iced::view::view(&state),
        );
        let _ = ui.find(move |candidate: iced_test::selector::Candidate<'_>| {
            if let iced_test::selector::Candidate::Container { bounds, .. } = candidate
                && let Ok(mut hits) = sink.lock()
            {
                hits.push(bounds);
            }
            None::<()>
        });

        let rects = containers.lock().expect("collector lock");
        // Filter to containers aligned on the same row with 4 siblings (our 4-col table).
        let mut row_widths: Option<Vec<f32>> = None;
        for window in rects.windows(4) {
            let same_y = window.iter().all(|r| (r.y - window[0].y).abs() < 0.5);
            let strictly_increasing_x = window.windows(2).all(|p| p[1].x > p[0].x + 1.0);
            let positive = window.iter().all(|r| r.width > 10.0 && r.height > 10.0);
            if same_y && strictly_increasing_x && positive {
                row_widths = Some(window.iter().map(|r| r.width).collect());
                break;
            }
        }
        let widths = row_widths.unwrap_or_else(|| {
            panic!("expected 4-column table row containers in live view for {strategy:?}")
        });
        measured_widths.push((strategy, widths));
    }

    // Switching strategies through the hamburger radio submenu must produce
    // genuinely different column widths on the live rendered table.
    let prop = &measured_widths[0].1;
    let water = &measured_widths[1].1;
    let ratio = &measured_widths[2].1;
    let lagrange = &measured_widths[3].1;
    let hybrid = &measured_widths[4].1;
    let differs = |a: &[f32], b: &[f32]| a.iter().zip(b.iter()).any(|(x, y)| (x - y).abs() > 2.0);
    assert!(
        differs(prop, water),
        "BreakpointWaterFill ({water:?}) must differ from ProportionalToSlack ({prop:?})"
    );
    assert!(
        differs(prop, ratio),
        "WaterFillRatio ({ratio:?}) must differ from ProportionalToSlack ({prop:?})"
    );
    assert!(
        differs(prop, lagrange),
        "LagrangePenalty ({lagrange:?}) must differ from ProportionalToSlack ({prop:?})"
    );
    assert!(
        differs(prop, hybrid),
        "HybridMinPenaltyWaterFill ({hybrid:?}) must differ from ProportionalToSlack ({prop:?})"
    );
}

/// Measured geometry of a rendered markdown table inside the live full-window
/// [`crate::ui_iced::view::view`] tree.
struct LiveTableSnapshot {
    viewer_bounds: Rectangle,
    horizontal_scrollables: Vec<(Rectangle, Rectangle)>,
    body_rows: Vec<Vec<Rectangle>>,
}

/// Renders the full live `view(&state)` headless at `state.viewport` and
/// extracts the document-viewer bounds, any nested horizontal table scrollables
/// inside the viewer, and every `n_cols`-wide body row of the rendered table.
fn inspect_live_table(state: &AppState, n_cols: usize) -> LiveTableSnapshot {
    use crate::ui_iced::panels::center::DOCUMENT_VIEWER_SCROLLABLE_ID;
    use iced_test::selector::Candidate;
    use std::sync::Mutex;

    let viewer_id = iced::widget::Id::from(DOCUMENT_VIEWER_SCROLLABLE_ID);
    let viewer_bounds: Arc<Mutex<Option<Rectangle>>> = Arc::new(Mutex::new(None));
    let anonymous_scrollables: Arc<Mutex<Vec<(Rectangle, Rectangle)>>> =
        Arc::new(Mutex::new(Vec::new()));
    let containers: Arc<Mutex<Vec<Rectangle>>> = Arc::new(Mutex::new(Vec::new()));

    let vb_sink = Arc::clone(&viewer_bounds);
    let sc_sink = Arc::clone(&anonymous_scrollables);
    let ct_sink = Arc::clone(&containers);

    let mut ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        state.viewport,
        crate::ui_iced::view::view(state),
    );
    let _ = ui.find(move |candidate: Candidate<'_>| {
        match candidate {
            Candidate::Scrollable {
                id: Some(found),
                bounds,
                ..
            } if *found == viewer_id => {
                if let Ok(mut slot) = vb_sink.lock() {
                    *slot = Some(bounds);
                }
            }
            Candidate::Scrollable {
                id: Some(found),
                bounds,
                content_bounds,
                ..
            } if *found
                == iced::widget::Id::from(crate::ui_iced::render::table::table_scroll_id(0)) =>
            {
                if let Ok(mut list) = sc_sink.lock() {
                    list.push((bounds, content_bounds));
                }
            }
            Candidate::Container { bounds, .. } => {
                if let Ok(mut list) = ct_sink.lock() {
                    list.push(bounds);
                }
            }
            _ => {}
        }
        None::<()>
    });

    let viewer = viewer_bounds
        .lock()
        .expect("viewer lock")
        .expect("document viewer scrollable must be mounted in live view");

    let horizontal_scrollables = anonymous_scrollables
        .lock()
        .expect("scrollables lock")
        .iter()
        .copied()
        .filter(|(bounds, _)| {
            bounds.x >= viewer.x - 1.0
                && bounds.y >= viewer.y - 1.0
                && bounds.x < viewer.x + viewer.width
                && bounds.y < viewer.y + viewer.height
        })
        .collect();

    let all_containers = containers.lock().expect("containers lock").clone();
    let mut rows: Vec<Vec<Rectangle>> = Vec::new();
    let mut i = 0;
    while i + n_cols <= all_containers.len() {
        let slice = &all_containers[i..i + n_cols];
        let in_viewer = slice[0].x >= viewer.x - 1.0
            && slice[0].x < viewer.x + viewer.width
            && slice[0].y >= viewer.y - 1.0;
        let same_y = slice.iter().all(|r| (r.y - slice[0].y).abs() < 0.5);
        let strictly_increasing_x = slice.windows(2).all(|pair| pair[1].x > pair[0].x + 1.0);
        let positive = slice.iter().all(|r| r.width > 5.0 && r.height > 5.0);
        if in_viewer && same_y && strictly_increasing_x && positive {
            rows.push(slice.to_vec());
            i += n_cols;
        } else {
            i += 1;
        }
    }

    let body_rows = if rows.len() > 1 {
        rows.split_off(1)
    } else {
        Vec::new()
    };

    LiveTableSnapshot {
        viewer_bounds: viewer,
        horizontal_scrollables,
        body_rows,
    }
}

/// Opens the hamburger `Table wrap algorithm` submenu and picks `strategy`.
fn pick_table_wrap_strategy(
    state: &mut AppState,
    strategy: crate::markdown::table_width::DeficitStrategy,
) {
    use crate::ui_iced::hamburger::{HAMBURGER_MENU_ID, KEY_TABLE_WRAP, strategy_key};
    use hoarfrost::surface::menu::model::{MenuId, submenu_id};

    let root = MenuId::new(HAMBURGER_MENU_ID);
    let submenu_card = submenu_id(&root, KEY_TABLE_WRAP);

    let _ = update(state, Message::Menu(MenuMessage::Opened));
    let table_wrap_row = state
        .overlay
        .hamburger_cascade
        .card_menu(&root)
        .expect("root hamburger card is open")
        .rows()
        .iter()
        .position(|row| row.key() == KEY_TABLE_WRAP)
        .expect("Table wrap algorithm row lives in the root card");
    let _ = update(
        state,
        Message::Menu(MenuMessage::RowPicked {
            card: root,
            row: table_wrap_row,
        }),
    );

    let key = strategy_key(strategy);
    let row = state
        .overlay
        .hamburger_cascade
        .card_menu(&submenu_card)
        .expect("Table wrap algorithm submenu opens")
        .rows()
        .iter()
        .position(|r| r.key() == key)
        .unwrap_or_else(|| panic!("missing radio row for {strategy:?}"));
    let _ = update(
        state,
        Message::Menu(MenuMessage::RowPicked {
            card: submenu_card,
            row,
        }),
    );
}

#[test]
fn test_big_table_end_to_end_scroll_and_no_scroll_across_resizes() {
    use crate::markdown::table_width::DeficitStrategy;
    use crate::ui_iced::layout::apply_pane_widths;
    use crate::ui_iced::table_width::TextMetrics;

    let fixture_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("test/wiki/Travel/long-table-row.md");
    let markdown = std::fs::read_to_string(&fixture_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", fixture_path.display()));

    let (mut state, _storage) = fresh_state();
    state.viewport = Size::new(800.0, 700.0);
    state.app.layout.set_width(Some(220.0));
    state.app.layout.set_right_width(Some(180.0));
    apply_pane_widths(&mut state.panes, &state.band, &state.app.layout, 800.0);

    let doc_path = PathBuf::from("/wiki/Travel/long-table-row.md");
    state.app.tabs_mut().open_tab(doc_path.clone());
    state.app.selection_mut().selected_file = Some(doc_path);
    state.app.orchestrator.tabs.current_markdown = markdown;
    state.rebuild_view_models();

    let window_id = iced::window::Id::unique();
    let line_h = TextMetrics::FASTMD.line_height;

    // ── Phase 1: available < sum_min → MUST scroll horizontally (all 5 strategies) ──
    for strategy in [
        DeficitStrategy::ProportionalToSlack,
        DeficitStrategy::BreakpointWaterFill,
        DeficitStrategy::WaterFillRatio,
        DeficitStrategy::LagrangePenalty,
        DeficitStrategy::HybridMinPenaltyWaterFill,
    ] {
        pick_table_wrap_strategy(&mut state, strategy);
        let snap = inspect_live_table(&state, 6);
        assert_eq!(
            snap.horizontal_scrollables.len(),
            1,
            "{strategy:?}: available < sum_min must mount a horizontal table scrollable"
        );
        let (scroll_bounds, content_bounds) = snap.horizontal_scrollables[0];
        assert!(
            content_bounds.width > scroll_bounds.width + 1.0,
            "{strategy:?}: horizontal scrollable must overflow viewport so it actually scrolls \
             (content {:.1}px <= viewport {:.1}px)",
            content_bounds.width,
            scroll_bounds.width
        );
        assert!(
            scroll_bounds.x + scroll_bounds.width
                <= snap.viewer_bounds.x + snap.viewer_bounds.width + 1.0,
            "{strategy:?}: table scrollable must stay inside center pane bounds"
        );
        assert_eq!(
            snap.body_rows.len(),
            3,
            "{strategy:?}: all 3 body rows of long-table-row.md must render"
        );
        let tallest_wrapped = snap
            .body_rows
            .iter()
            .flat_map(|row| row.iter())
            .map(|r| r.height)
            .fold(0.0_f32, f32::max);
        assert!(
            tallest_wrapped > 2.0 * line_h,
            "{strategy:?}: multi-word prose columns must still wrap inside horizontal scroll \
             (tallest body cell {tallest_wrapped:.1}px)"
        );
        let max_cell_right = snap
            .body_rows
            .iter()
            .flat_map(|row| row.iter())
            .map(|r| r.x + r.width)
            .fold(0.0_f32, f32::max);
        assert!(
            max_cell_right <= content_bounds.x + content_bounds.width + 1.0,
            "{strategy:?}: every column must be reachable within scrollable content bounds \
             (cell right {max_cell_right:.1}px > content right {:.1}px)",
            content_bounds.x + content_bounds.width
        );
    }

    // ── Phase 2: sum_min <= available < sum_max → NO scroll, columns wrap in pane ──
    let _ = update(
        &mut state,
        Message::Window(WindowMessage::Resized {
            id: window_id,
            size: Size::new(1150.0, 900.0),
        }),
    );
    let medium = inspect_live_table(&state, 6);
    assert!(
        medium.horizontal_scrollables.is_empty(),
        "when sum_min <= available < sum_max the table must fit without horizontal scroll, \
         got {:?}",
        medium.horizontal_scrollables
    );
    assert_eq!(medium.body_rows.len(), 3);
    for (row_idx, row) in medium.body_rows.iter().enumerate() {
        for (col_idx, cell) in row.iter().enumerate() {
            assert!(
                cell.x + cell.width <= medium.viewer_bounds.x + medium.viewer_bounds.width + 1.0,
                "no-scroll deficit row {row_idx} col {col_idx} overflowed center pane \
                 ({:.1}px > {:.1}px)",
                cell.x + cell.width,
                medium.viewer_bounds.x + medium.viewer_bounds.width
            );
        }
    }
    let medium_tallest = medium
        .body_rows
        .iter()
        .flat_map(|row| row.iter())
        .map(|r| r.height)
        .fold(0.0_f32, f32::max);
    assert!(
        medium_tallest > 2.0 * line_h,
        "Cabin Notes must wrap onto multiple lines in the no-scroll deficit regime \
         (got height {medium_tallest:.1}px)"
    );

    // ── Phase 3: available >= sum_max → NO scroll, single-line unwrapped surplus ──
    let _ = update(
        &mut state,
        Message::Window(WindowMessage::Resized {
            id: window_id,
            size: Size::new(2400.0, 900.0),
        }),
    );
    let wide = inspect_live_table(&state, 6);
    assert!(
        wide.horizontal_scrollables.is_empty(),
        "surplus width must never mount a horizontal scrollable"
    );
    assert_eq!(wide.body_rows.len(), 3);
    let wide_tallest = wide
        .body_rows
        .iter()
        .flat_map(|row| row.iter())
        .map(|r| r.height)
        .fold(0.0_f32, f32::max);
    assert!(
        wide_tallest < medium_tallest - line_h,
        "surplus width must unwrap cells back to single-line height \
         (wide {wide_tallest:.1}px vs wrapped {medium_tallest:.1}px)"
    );
}

#[test]
fn test_big_eight_column_table_end_to_end_scroll_and_strategy_switching() {
    use crate::markdown::table_width::DeficitStrategy;
    use crate::ui_iced::layout::apply_pane_widths;
    use crate::ui_iced::table_width::TextMetrics;

    let big_table_md = "\
# Service Matrix\n\n\
| ID | Service | Owner | Region | Summary | Architecture Notes | Failure Modes | Runbook Guidance |\n\
|---|---|---|---|---|---|---|---|\n\
| S1 | Auth Gateway | Platform | us-east-1 | Handles token issuance and OAuth callback validation across tenants | Stateless edge proxies fronting regional signing keys with strict rotation windows | Clock skew, upstream IdP timeouts, and revoked session bursts | Verify JWKS cache freshness then drain affected edge pods |\n\
| S2 | Billing Ledger | Finance | eu-west-1 | Records immutable invoice entries and settlement adjustments daily | Append only journal backed by partitioned storage and async reconciliation jobs | Duplicate webhook retries, currency precision drift, and lag spikes | Pause settlement worker, inspect dead letter queue, replay idempotently |\n\
| S3 | Search Indexer | Discovery | ap-south-1 | Streams document mutations into inverted and vector index shards | Sharded worker pool consuming change feeds with incremental segment merges | Corrupt tokenizer state, disk pressure during compaction, and hot shards | Freeze ingestion queue, rebalance cold segments, trigger shard rebuild |\n";

    let (mut state, _storage) = fresh_state();
    state.viewport = Size::new(900.0, 800.0);
    state.app.layout.set_width(Some(200.0));
    state.app.layout.set_right_width(Some(150.0));
    apply_pane_widths(&mut state.panes, &state.band, &state.app.layout, 900.0);

    let doc_path = PathBuf::from("/notes/service-matrix.md");
    state.app.tabs_mut().open_tab(doc_path.clone());
    state.app.selection_mut().selected_file = Some(doc_path);
    state.app.orchestrator.tabs.current_markdown = big_table_md.to_string();
    state.rebuild_view_models();

    let window_id = iced::window::Id::unique();
    let line_h = TextMetrics::FASTMD.line_height;

    // Narrow viewport (center inner ~528px < sum_min of 8 columns): must scroll + wrap.
    let narrow = inspect_live_table(&state, 8);
    assert_eq!(
        narrow.horizontal_scrollables.len(),
        1,
        "8-column table narrower than sum_min must mount a horizontal scrollable"
    );
    let (scroll_bounds, content_bounds) = narrow.horizontal_scrollables[0];
    assert!(
        content_bounds.width > scroll_bounds.width + 1.0,
        "8-column scroll content ({:.1}px) must exceed viewport ({:.1}px)",
        content_bounds.width,
        scroll_bounds.width
    );
    let narrow_tallest = narrow
        .body_rows
        .iter()
        .flat_map(|row| row.iter())
        .map(|r| r.height)
        .fold(0.0_f32, f32::max);
    assert!(
        narrow_tallest > 2.0 * line_h,
        "prose columns in 8-column table must wrap inside horizontal scroll (got {narrow_tallest:.1}px)"
    );

    // Medium-wide viewport (center inner ~1128px, sum_min <= available < sum_max):
    // must NOT scroll, must wrap inside center pane, and strategies must diverge.
    let _ = update(
        &mut state,
        Message::Window(WindowMessage::Resized {
            id: window_id,
            size: Size::new(1500.0, 900.0),
        }),
    );

    let strategies = [
        DeficitStrategy::ProportionalToSlack,
        DeficitStrategy::BreakpointWaterFill,
        DeficitStrategy::WaterFillRatio,
        DeficitStrategy::LagrangePenalty,
        DeficitStrategy::HybridMinPenaltyWaterFill,
    ];
    let mut widths_by_strategy: Vec<(DeficitStrategy, Vec<f32>)> = Vec::new();
    for strategy in strategies {
        pick_table_wrap_strategy(&mut state, strategy);
        let snap = inspect_live_table(&state, 8);
        assert!(
            snap.horizontal_scrollables.is_empty(),
            "{strategy:?}: 8-column table at 1500px window must wrap without horizontal scroll"
        );
        assert_eq!(snap.body_rows.len(), 3);
        let row0 = &snap.body_rows[0];
        let last = row0.last().expect("8 columns");
        assert!(
            last.x + last.width <= snap.viewer_bounds.x + snap.viewer_bounds.width + 1.0,
            "{strategy:?}: rightmost column must stay inside center pane without scroll"
        );
        widths_by_strategy.push((strategy, row0.iter().map(|r| r.width).collect()));
    }

    let prop = &widths_by_strategy[0].1;
    let differs = |a: &[f32], b: &[f32]| a.iter().zip(b.iter()).any(|(x, y)| (x - y).abs() > 2.0);
    for (strategy, widths) in &widths_by_strategy[1..] {
        assert!(
            differs(prop, widths),
            "{strategy:?} ({widths:?}) must produce distinct widths from ProportionalToSlack ({prop:?})"
        );
    }
}

#[test]
fn test_big_tall_table_sticky_scrollbar_is_draggable_in_live_view_when_bottom_is_offscreen() {
    use crate::ui_iced::layout::apply_pane_widths;
    use crate::ui_iced::panels::center::DOCUMENT_VIEWER_SCROLLABLE_ID;
    use crate::ui_iced::render::sticky_scroll::SCROLLBAR_HEIGHT;
    use iced::mouse;
    use iced_test::selector::Candidate;
    use std::sync::Mutex;

    // Build a tall (20-row), wide (8-column) table whose bottom extends far
    // below the 700px window height while also requiring horizontal scroll.
    let mut md = String::from(
        "# Large Matrix\n\n\
         | ID | Service | Owner | Region | Summary | Architecture | Failure Modes | Runbook |\n\
         |---|---|---|---|---|---|---|---|\n",
    );
    for i in 1..=20 {
        md.push_str(&format!(
            "| S{i:02} | ServiceName{i} | PlatformTeam | us-east-1 | Handles multi tenant traffic routing and validation | Stateless edge proxies with strict key rotation windows | Upstream IdP timeouts and revoked session bursts | Verify JWKS cache freshness then drain affected pods |\n"
        ));
    }

    let (mut state, _storage) = fresh_state();
    state.viewport = Size::new(900.0, 500.0);
    state.app.layout.set_width(Some(200.0));
    state.app.layout.set_right_width(Some(150.0));
    apply_pane_widths(&mut state.panes, &state.band, &state.app.layout, 900.0);

    let doc_path = PathBuf::from("/notes/tall-matrix.md");
    state.app.tabs_mut().open_tab(doc_path.clone());
    state.app.selection_mut().selected_file = Some(doc_path);
    state.app.orchestrator.tabs.current_markdown = md;
    state.rebuild_view_models();

    let viewer_id = iced::widget::Id::from(DOCUMENT_VIEWER_SCROLLABLE_ID);
    let mut ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        state.viewport,
        crate::ui_iced::view::view(&state),
    );

    let viewer_bounds = ui
        .find(move |candidate: Candidate<'_>| match candidate {
            Candidate::Scrollable {
                id: Some(found),
                bounds,
                ..
            } if *found == viewer_id => Some(bounds),
            _ => None,
        })
        .expect("document viewer scrollable must be mounted");

    // Verify the table's bottom is genuinely off-screen below the viewer.
    let table_scroll: Arc<Mutex<Option<(Rectangle, Rectangle)>>> = Arc::new(Mutex::new(None));
    let ts_sink = Arc::clone(&table_scroll);
    let table_id = iced::widget::Id::from(crate::ui_iced::render::table::table_scroll_id(0));
    let table_id_first = table_id.clone();
    let _ = ui.find(move |candidate: Candidate<'_>| {
        if let Candidate::Scrollable {
            id: Some(found),
            bounds,
            content_bounds,
            ..
        } = candidate
            && *found == table_id_first
            && content_bounds.width > bounds.width + 1.0
            && bounds.y >= viewer_bounds.y - 1.0
            && let Ok(mut slot) = ts_sink.lock()
        {
            *slot = Some((bounds, content_bounds));
        }
        None::<()>
    });
    let (table_bounds, content_bounds) = table_scroll
        .lock()
        .expect("table scroll lock")
        .expect("horizontal table scroll must be mounted");
    assert!(
        table_bounds.y + table_bounds.height > viewer_bounds.y + viewer_bounds.height + 100.0,
        "fixture must extend well below the viewer bottom ({:.1} <= {:.1})",
        table_bounds.y + table_bounds.height,
        viewer_bounds.y + viewer_bounds.height
    );
    assert!(content_bounds.width > table_bounds.width + 1.0);

    // Drag the sticky scrollbar at the bottom edge of the visible viewer pane.
    let bar_y = viewer_bounds.y + viewer_bounds.height - SCROLLBAR_HEIGHT / 2.0;
    let start_x = table_bounds.x + 20.0;
    let end_x = table_bounds.x + table_bounds.width * 0.6;
    ui.point_at(Point::new(start_x, bar_y));
    let _ = ui.simulate([iced::Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Left,
    ))]);
    ui.point_at(Point::new(end_x, bar_y));
    let _ = ui.simulate([
        iced::Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(end_x, bar_y),
        }),
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);

    let scrolled_x: Arc<Mutex<f32>> = Arc::new(Mutex::new(0.0));
    let sx_sink = Arc::clone(&scrolled_x);
    let _ = ui.find(move |candidate: Candidate<'_>| {
        if let Candidate::Scrollable {
            id: Some(found),
            bounds,
            content_bounds,
            translation,
            ..
        } = candidate
            && *found == table_id
            && content_bounds.width > bounds.width + 1.0
            && bounds.y >= viewer_bounds.y - 1.0
            && let Ok(mut slot) = sx_sink.lock()
        {
            *slot = translation.x;
        }
        None::<()>
    });

    let final_x = *scrolled_x.lock().expect("scrolled_x lock");
    assert!(
        final_x > 20.0,
        "dragging the sticky scrollbar in the live view must scroll horizontally even \
         when the 20-row table's bottom is off-screen (got translation.x = {final_x:.1})"
    );
}

#[test]
fn test_document_render_cache_skips_rebuilds_on_cursor_moved_and_invalidates_on_changes() {
    use crate::markdown::table_width::DeficitStrategy;
    use crate::ui_iced::layout::apply_pane_widths;

    let (mut state, _storage) = fresh_state();
    state.viewport = Size::new(1000.0, 700.0);
    state.app.layout.set_width(Some(220.0));
    state.app.layout.set_right_width(Some(180.0));
    apply_pane_widths(&mut state.panes, &state.band, &state.app.layout, 1000.0);

    let doc_path = PathBuf::from("/notes/cached-table.md");
    state.app.tabs_mut().open_tab(doc_path.clone());
    state.app.selection_mut().selected_file = Some(doc_path);
    state.app.orchestrator.tabs.current_markdown =
        "| Col A | Col B |\n| --- | --- |\n| alpha beta | gamma delta |\n".to_string();
    state.rebuild_view_models();
    assert_eq!(
        state.document_cache.rebuild_count(),
        1,
        "initial document build populates the render cache once"
    );

    // 50 pointer moves must never re-parse markdown or re-solve tables (TBL-044).
    for i in 0..50 {
        let _ = update(
            &mut state,
            Message::Layout(LayoutMessage::CursorMoved {
                point: Point::new(100.0 + i as f32, 200.0 + i as f32),
            }),
        );
    }
    assert_eq!(
        state.document_cache.rebuild_count(),
        1,
        "CursorMoved must not invalidate or rebuild the cached document layout"
    );

    // Resizing the window changes center pane width -> exactly 1 rebuild.
    let _ = update(
        &mut state,
        Message::Window(WindowMessage::Resized {
            id: iced::window::Id::unique(),
            size: Size::new(1300.0, 700.0),
        }),
    );
    assert_eq!(
        state.document_cache.rebuild_count(),
        2,
        "WindowMessage::Resized must invalidate and rebuild the cached layout"
    );

    // Switching table wrap strategy -> exactly 1 rebuild.
    let next_strategy = if state.app.orchestrator.config.deficit_strategy()
        == DeficitStrategy::ProportionalToSlack
    {
        DeficitStrategy::BreakpointWaterFill
    } else {
        DeficitStrategy::ProportionalToSlack
    };
    pick_table_wrap_strategy(&mut state, next_strategy);
    assert_eq!(
        state.document_cache.rebuild_count(),
        3,
        "switching DeficitStrategy must invalidate and rebuild the cached layout"
    );

    // Changing markdown text -> exactly 1 rebuild.
    state.app.orchestrator.tabs.current_markdown =
        "| Col A | Col B |\n| --- | --- |\n| updated row | new words |\n".to_string();
    state.rebuild_view_models();
    assert_eq!(
        state.document_cache.rebuild_count(),
        4,
        "changed markdown content must invalidate and rebuild the cached layout"
    );
}

#[test]
fn test_menu_opening_dismisses_a_live_context_menu() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, vec![file_row("/notes/a.md")]);
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ContextMenuOpened {
            path: PathBuf::from("/notes/a.md"),
        }),
    );
    assert!(state.overlay.context_menu.is_some());

    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    open_windows_submenu(&mut state);
    assert!(
        state.overlay.context_menu.is_none(),
        "the two menus never share the screen"
    );
}

#[test]
fn test_context_menu_opening_dismisses_the_hamburger() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, vec![file_row("/notes/a.md")]);
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    open_windows_submenu(&mut state);
    assert_eq!(
        state.overlay.hamburger_cascade.depth(),
        2,
        "the fixture has two cards mounted"
    );

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ContextMenuOpened {
            path: PathBuf::from("/notes/a.md"),
        }),
    );
    assert!(
        !state.overlay.hamburger_open,
        "opening a context menu must dismiss the hamburger"
    );
    assert!(
        !state.overlay.hamburger_cascade.is_open(),
        "the whole hamburger tree goes, not only the card on screen"
    );
}

// ─────────────────── Menu hover / aiming corridor (INT-9) ───────────────────

/// Row index of `key` inside the open hamburger root card.
fn root_row_of(state: &AppState, key: &str) -> usize {
    use crate::ui_iced::hamburger::HAMBURGER_MENU_ID;
    use hoarfrost::surface::menu::model::MenuId;

    state
        .overlay
        .hamburger_cascade
        .card_menu(&MenuId::new(HAMBURGER_MENU_ID))
        .expect("the root card is open")
        .rows()
        .iter()
        .position(|row| row.key() == key)
        .expect("the row lives in the root card")
}

/// Reports the pointer arriving at the root card's `key` row.
fn hover_root(state: &mut AppState, key: &str) -> Task<Message> {
    use hoarfrost::surface::menu::model::MenuId;

    let card = MenuId::new(crate::ui_iced::hamburger::HAMBURGER_MENU_ID);
    let row = root_row_of(state, key);
    update(state, Message::Menu(MenuMessage::RowEntered { card, row }))
}

#[test]
fn test_hovering_a_submenu_parent_opens_its_branch_without_a_click() {
    use crate::ui_iced::hamburger::{HAMBURGER_MENU_ID, KEY_CHAT_MODELS};
    use hoarfrost::surface::menu::model::{MenuId, submenu_id};

    let chat_card = submenu_id(&MenuId::new(HAMBURGER_MENU_ID), KEY_CHAT_MODELS);
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    assert_eq!(state.overlay.hamburger_cascade.depth(), 1);

    let _ = hover_root(&mut state, KEY_CHAT_MODELS);

    assert_eq!(
        state.overlay.hamburger_cascade.depth(),
        2,
        "the hover must mount the branch on its own"
    );
    assert_eq!(
        state.overlay.hamburger_cascade.open_cards()[1].id(),
        &chat_card,
        "and the branch it mounts is the one the pointer is on"
    );
    assert!(
        drained(&spy).is_empty(),
        "hovering opens a card; it never publishes a command"
    );
    assert_eq!(
        state.overlay.hamburger_aim.open_trigger(),
        Some(root_row_of(&state, KEY_CHAT_MODELS)),
        "the corridor guards the row that was just hovered"
    );
}

#[test]
fn test_a_sibling_hover_is_held_and_owes_a_wake_up() {
    use crate::ui_iced::hamburger::{KEY_CHAT_MODELS, KEY_WINDOWS};

    let (mut state, _storage) = fresh_state();
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    let _ = hover_root(&mut state, KEY_WINDOWS);
    assert_eq!(state.overlay.hamburger_cascade.depth(), 2);

    let held = hover_root(&mut state, KEY_CHAT_MODELS).units();

    assert_eq!(
        state.overlay.hamburger_cascade.depth(),
        2,
        "the corridor is open, so the branch must not switch yet"
    );
    assert_eq!(
        state.overlay.hamburger_aim.open_trigger(),
        Some(root_row_of(&state, KEY_WINDOWS)),
        "the corridor still guards the branch that is showing"
    );

    // `settle` always appends the focus projection, so the raw task count
    // is not a bare "is a wake owed". The control is the same reduction
    // that owes nothing: the pointer lands back on the row whose branch
    // is already open, so the corridor answers `Preserve` and schedules
    // no wake-up. One extra unit is the wake-up.
    let (mut control, _control_storage) = fresh_state();
    let _ = update(&mut control, Message::Menu(MenuMessage::Opened));
    let _ = hover_root(&mut control, KEY_WINDOWS);
    let owed_nothing = hover_root(&mut control, KEY_WINDOWS).units();

    assert_eq!(
        held,
        owed_nothing + 1,
        "a held switch must schedule its own wake-up, or it only fires \
         when the user jiggles the mouse"
    );
}

#[test]
fn test_the_held_switch_completes_when_the_deadline_message_lands() {
    use crate::ui_iced::hamburger::{HAMBURGER_MENU_ID, KEY_CHAT_MODELS, KEY_WINDOWS};
    use hoarfrost::surface::menu::aim::grace_ms;
    use hoarfrost::surface::menu::model::{MenuId, submenu_id};
    use std::time::Duration;

    let chat_card = submenu_id(&MenuId::new(HAMBURGER_MENU_ID), KEY_CHAT_MODELS);
    let (mut state, _storage) = fresh_state();
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    let _ = hover_root(&mut state, KEY_WINDOWS);

    let _ = hover_root(&mut state, KEY_CHAT_MODELS);
    assert_eq!(
        state.overlay.hamburger_aim.open_trigger(),
        Some(root_row_of(&state, KEY_WINDOWS)),
        "still guarding Windows: the switch is being held"
    );

    // This leg runs on the **real** clock, which is the point: it proves
    // the reducer's `TimeMs::now()` and the corridor's arithmetic agree
    // end to end, not just against a timestamp a test invented.
    std::thread::sleep(Duration::from_millis(grace_ms() + 60));
    let card = MenuId::new(crate::ui_iced::hamburger::HAMBURGER_MENU_ID);
    let _ = update(&mut state, Message::Menu(MenuMessage::AimExpired { card }));

    assert_eq!(
        state.overlay.hamburger_aim.open_trigger(),
        Some(root_row_of(&state, KEY_CHAT_MODELS)),
        "the held switch must mature once the window has elapsed"
    );
    assert_eq!(
        state.overlay.hamburger_cascade.open_cards()[1].id(),
        &chat_card,
        "and the card that ends up mounted is the one the pointer is on"
    );
}

#[test]
fn test_the_pointer_leaving_a_row_never_dismisses_the_menu() {
    use crate::ui_iced::hamburger::{HAMBURGER_MENU_ID, KEY_WINDOWS};
    use hoarfrost::surface::menu::model::{MenuId, submenu_id};

    let windows_card = submenu_id(&MenuId::new(HAMBURGER_MENU_ID), KEY_WINDOWS);
    let (mut state, _storage) = fresh_state();
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    let _ = hover_root(&mut state, KEY_WINDOWS);
    assert_eq!(state.overlay.hamburger_cascade.depth(), 2);

    // Sweep the pointer out of everything without clicking.
    let card = MenuId::new(HAMBURGER_MENU_ID);
    let _ = update(&mut state, Message::Menu(MenuMessage::RowLeft { card }));

    assert!(
        state.overlay.hamburger_open,
        "a pointer-out report must never dismiss the surface"
    );
    assert!(
        state.overlay.hamburger_cascade.is_open(),
        "the tree must still be mounted"
    );
    assert_eq!(
        state.overlay.hamburger_cascade.depth(),
        2,
        "and the open branch must still be there"
    );
    assert!(
        state.overlay.hamburger_cascade.is_card_open(&windows_card),
        "the branch the pointer left is exactly the one that survives"
    );
    assert!(
        !state.overlay.hamburger_rects.is_empty(),
        "the registered geometry is untouched"
    );
}

#[test]
fn test_a_deadline_that_lands_after_the_menu_closed_does_nothing() {
    use crate::ui_iced::hamburger::{HAMBURGER_MENU_ID, KEY_CHAT_MODELS, KEY_WINDOWS};
    use hoarfrost::surface::menu::model::MenuId;

    let (mut state, _storage) = fresh_state();
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    let _ = hover_root(&mut state, KEY_WINDOWS);
    let _ = hover_root(&mut state, KEY_CHAT_MODELS);

    let _ = update(&mut state, Message::Menu(MenuMessage::Closed));
    assert!(!state.overlay.hamburger_open);

    let card = MenuId::new(HAMBURGER_MENU_ID);
    let _ = update(&mut state, Message::Menu(MenuMessage::AimExpired { card }));

    assert!(
        !state.overlay.hamburger_open,
        "a wake-up cannot resurrect a dismissed menu"
    );
    assert!(
        !state.overlay.hamburger_cascade.is_open(),
        "and it must not mount a card under a closed surface"
    );
}

#[test]
fn test_the_hamburger_button_is_still_click_to_open_and_hover_cannot_open_it() {
    use crate::ui_iced::hamburger::{HAMBURGER_MENU_ID, KEY_WINDOWS};
    use hoarfrost::surface::menu::model::MenuId;

    let (mut state, _storage) = fresh_state();

    // A stray hover report while the menu is closed must not open it.
    // Hover drives submenu branches **inside** an open menu and nothing
    // else; opening the ☰ menu stays a click.
    let card = MenuId::new(HAMBURGER_MENU_ID);
    let _ = update(
        &mut state,
        Message::Menu(MenuMessage::RowEntered {
            card: card.clone(),
            row: 2,
        }),
    );
    assert!(
        !state.overlay.hamburger_open,
        "hover cannot open the hamburger from a closed state"
    );
    assert!(!state.overlay.hamburger_cascade.is_open());

    // And the click path is exactly what it was before this increment.
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    assert!(state.overlay.hamburger_open);
    assert_eq!(state.overlay.hamburger_cascade.depth(), 1);

    let row = root_row_of(&state, KEY_WINDOWS);
    let _ = update(
        &mut state,
        Message::Menu(MenuMessage::RowPicked { card, row }),
    );
    assert_eq!(
        state.overlay.hamburger_cascade.depth(),
        2,
        "clicking a submenu parent still opens it exactly as before"
    );
}

#[test]
fn test_reopening_the_hamburger_clears_a_stale_aim_guard() {
    use crate::ui_iced::hamburger::KEY_WINDOWS;

    let (mut state, _storage) = fresh_state();
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    let _ = hover_root(&mut state, KEY_WINDOWS);
    assert!(state.overlay.hamburger_aim.open_trigger().is_some());

    let _ = update(&mut state, Message::Menu(MenuMessage::Closed));
    assert!(
        state.overlay.hamburger_aim.open_trigger().is_none(),
        "closing the tree must drop the corridor's trigger index"
    );

    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    assert_eq!(
        state.overlay.hamburger_aim.open_trigger(),
        None,
        "a reopened menu starts with a clean corridor, or its first hover \
         would be answered Preserve and never open"
    );
}

#[test]
fn test_hovering_a_plain_action_row_opens_nothing() {
    use crate::ui_iced::hamburger::KEY_ABOUT;

    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));

    let _ = hover_root(&mut state, KEY_ABOUT);

    assert_eq!(
        state.overlay.hamburger_cascade.depth(),
        1,
        "a plain action row has no branch behind it to open"
    );
    assert!(
        drained(&spy).is_empty(),
        "hovering is not activation: no command may be published"
    );
    assert!(
        state.overlay.hamburger_open,
        "and hovering an action row must not close the menu either"
    );
}

// ───────────────────────────── Editor ─────────────────────────────

/// Opens an editor over a temp file with the inline editor enabled.
fn open_editor(dir: &tempfile::TempDir) -> (AppState, PathBuf) {
    let path = dir.path().join("edit.md");
    std::fs::write(&path, "---\ntitle: Keep\n---\nOriginal body\n").expect("write seed");
    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.inline_editor_enabled = true;
    state.app.orchestrator.tabs.loaded_path = Some(path.clone());
    let mut events = user_file_operation_events(&state);
    let _ = update(
        &mut state,
        Message::Command(UserCommand::OpenInEditor(path.clone())),
    );
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);
    (state, path)
}

#[test]
fn test_editor_cancel_discards_the_buffer_and_clears_the_loaded_path() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let (mut state, path) = open_editor(&dir);
    assert!(state.overlay.editor.is_some());

    let _ = update(&mut state, Message::Editor(EditorMessage::CancelRequested));

    assert!(state.overlay.editor.is_none());
    assert!(
        !state.app.orchestrator.text_buffer.is_open,
        "the domain open flag must clear too, or a file-change reload stays suppressed"
    );
    assert!(
        state.app.orchestrator.tabs.loaded_path.is_none(),
        "cancelling must clear the loaded path too"
    );
    assert!(path.exists(), "a cancel must never write anything to disk");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read back"),
        "---\ntitle: Keep\n---\nOriginal body\n"
    );
}

#[test]
fn test_editor_save_writes_the_document_and_closes() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let (mut state, path) = open_editor(&dir);
    let mut events = user_file_operation_events(&state);

    let _ = update(
        &mut state,
        Message::Editor(EditorMessage::SaveRequested { path: path.clone() }),
    );
    let event = receive_user_file_operation(&mut events);
    apply_user_file_operation(&mut state, event);

    let written = std::fs::read_to_string(&path).expect("file saved");
    assert!(
        written.contains("title: Keep"),
        "front matter is re-attached on save: {written}"
    );
    assert!(written.contains("Original body"), "saved: {written}");
    assert!(state.overlay.editor.is_none(), "save closes the editor");
    assert!(!state.app.orchestrator.text_buffer.is_open);
}

#[test]
fn test_editor_save_for_a_stale_path_is_ignored() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let (mut state, _path) = open_editor(&dir);
    let other = dir.path().join("other.md");

    let _ = update(
        &mut state,
        Message::Editor(EditorMessage::SaveRequested {
            path: other.clone(),
        }),
    );

    assert!(
        state.overlay.editor.is_some(),
        "a save aimed at another file must not close this buffer"
    );
    assert!(
        !other.exists(),
        "a stale save must not write to the wrong target"
    );
}

#[test]
fn test_editor_without_an_open_buffer_reduces_without_panicking() {
    let (mut state, _storage) = fresh_state();
    let _ = update(&mut state, Message::Editor(EditorMessage::CancelRequested));
    let _ = update(
        &mut state,
        Message::Editor(EditorMessage::SaveRequested {
            path: PathBuf::from("/notes/a.md"),
        }),
    );
    assert!(state.overlay.editor.is_none());
}

// ───────────────────────────── Agent ─────────────────────────────

#[test]
fn test_agent_input_changed_writes_the_command_input() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::InputChanged {
            text: "summarise ".to_string(),
        }),
    );
    assert_eq!(
        state.app.orchestrator.agent_panel_state.command_input,
        "summarise "
    );
}

#[test]
fn test_agent_submit_while_idle_runs_the_parsed_intent_and_clears() {
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);

    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::Submit {
            text: "hello world".to_string(),
        }),
    );

    let seen = drained(&spy);
    assert_eq!(
        seen.first(),
        Some(&UserCommand::RunAgent("hello world".into()))
    );
    assert!(
        seen.contains(&UserCommand::ClearCommandInput),
        "the clear rides with the intent so the reduction is replayable"
    );
}

#[test]
fn test_agent_submit_while_running_queues_instead() {
    let (mut state, _storage) = fresh_state();
    state.app.agent_mut().set_running(true);
    let spy = command_spy(&state);

    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::Submit {
            text: "next thing".to_string(),
        }),
    );

    assert_eq!(
        drained(&spy),
        vec![
            UserCommand::QueueAgentPrompt("next thing".into()),
            UserCommand::ClearCommandInput
        ]
    );
}

#[test]
fn test_agent_submit_of_blank_text_publishes_nothing() {
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::Submit {
            text: "   ".to_string(),
        }),
    );
    assert_eq!(drained(&spy), Vec::<UserCommand>::new());
    assert!(
        state
            .app
            .orchestrator
            .agent_panel_state
            .prompt_history
            .is_empty()
    );
}

#[test]
fn test_agent_prompt_history_recall_persists_and_guards_stale_controller_value() {
    let (mut state, storage) = fresh_state();

    // Submit two prompts — both are recorded and persisted immediately.
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::Submit {
            text: "first prompt".to_string(),
        }),
    );
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::Submit {
            text: "second prompt".to_string(),
        }),
    );
    assert_eq!(
        state
            .app
            .orchestrator
            .agent_panel_state
            .prompt_history
            .entries(),
        &["first prompt", "second prompt"]
    );
    let saved_json = storage
        .saved_json()
        .expect("history must be persisted on submit");
    let restored: crate::ui::PersistedUiState = serde_json::from_str(&saved_json).unwrap();
    assert_eq!(
        restored.agent_prompt_history,
        vec!["first prompt", "second prompt"]
    );

    // Focus tracking toggles the prompt-input focus flag.
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::InputFocusChanged { focused: true }),
    );
    assert!(state.overlay.prompt_input_focused);

    // Type a draft, then recall previous prompts with ArrowUp.
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::InputChanged {
            text: "my draft".to_string(),
        }),
    );
    let _ = update(&mut state, Message::Agent(AgentMessage::HistoryPrevious));
    assert_eq!(
        state.app.orchestrator.agent_panel_state.command_input,
        "second prompt"
    );
    assert!(state.overlay.prompt_recalled);

    // Blur with a stale pre-recall controller value must not overwrite recalled text.
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::InputFocusCommitted {
            text: "my draft".to_string(),
        }),
    );
    assert_eq!(
        state.app.orchestrator.agent_panel_state.command_input,
        "second prompt"
    );

    // ArrowUp again walks to the first prompt; ArrowDown restores second then draft.
    let _ = update(&mut state, Message::Agent(AgentMessage::HistoryPrevious));
    assert_eq!(
        state.app.orchestrator.agent_panel_state.command_input,
        "first prompt"
    );
    let _ = update(&mut state, Message::Agent(AgentMessage::HistoryNext));
    assert_eq!(
        state.app.orchestrator.agent_panel_state.command_input,
        "second prompt"
    );
    let _ = update(&mut state, Message::Agent(AgentMessage::HistoryNext));
    assert_eq!(
        state.app.orchestrator.agent_panel_state.command_input,
        "my draft"
    );

    // Submitting right after recall uses the recalled prompt even if Submit carries stale text.
    // The agent is running from the first submit, so this queues the recalled prompt.
    let spy = command_spy(&state);
    let _ = update(&mut state, Message::Agent(AgentMessage::HistoryPrevious));
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::Submit {
            text: "stale draft".to_string(),
        }),
    );
    assert_eq!(
        drained(&spy).first(),
        Some(&UserCommand::QueueAgentPrompt("second prompt".into()))
    );
    assert!(!state.overlay.prompt_recalled);
    // Stored history remains intact across recalls and session clears.
    let _ = update(&mut state, Message::Command(UserCommand::ClearAgentSession));
    assert_eq!(
        state
            .app
            .orchestrator
            .agent_panel_state
            .prompt_history
            .entries(),
        &["first prompt", "second prompt"]
    );
}

#[test]
fn test_thinking_toggle_lands_in_the_rebuilt_agent_view_model() {
    let (mut state, _storage) = fresh_state();
    assert!(
        state.models.agent.thinking_expanded,
        "the collapsing block starts open"
    );

    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::ThinkingToggled { expanded: false }),
    );

    assert!(!state.overlay.thinking_expanded);
    assert!(
        !state.models.agent.thinking_expanded,
        "the reducer-held disclosure must survive the view-model rebuild, \
         which otherwise re-applies from_app's hardcoded `true`"
    );
}

#[test]
fn test_agent_scroll_report_is_stored_for_the_follow_rule() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::ScrollReported {
            offset_y: 10.0,
            viewport_height: 100.0,
            content_height: 500.0,
        }),
    );
    let snapshot = state.overlay.agent_scroll.expect("snapshot stored");
    assert_eq!(snapshot.max_offset(), 400.0);
    assert!(
        !snapshot.is_at_bottom(),
        "scrolled to 10 of 400 is nowhere near the bottom"
    );
}

// ───────────────────────────── Search ─────────────────────────────

#[test]
fn test_search_query_change_does_not_start_a_scan() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Search(SearchMessage::QueryChanged {
            text: "term".to_string(),
        }),
    );
    assert_eq!(state.overlay.search.query(), "term");
    assert!(
        !state.overlay.search.is_in_progress(),
        "typing must never trigger a workspace scan"
    );
}

#[test]
fn test_search_submit_marks_the_scan_in_progress() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Search(SearchMessage::Submitted {
            query: "needle".to_string(),
        }),
    );
    assert_eq!(state.overlay.search.active_filter(), Some("needle"));
    assert!(state.overlay.search.is_in_progress());
    assert_eq!(
        state.overlay.search.result_count(),
        0,
        "a new term drops the previous results — showing them would be a lie"
    );
}

#[test]
fn test_search_submit_of_blank_text_clears_instead() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Search(SearchMessage::Submitted {
            query: "  ".to_string(),
        }),
    );
    assert!(state.overlay.search.active_filter().is_none());
}

#[test]
fn test_search_results_ready_applies_and_reaches_the_left_panel_model() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Search(SearchMessage::Submitted {
            query: "needle".to_string(),
        }),
    );

    let entry = crate::ui::tree_search::SearchResultEntry {
        path: PathBuf::from("/notes/a.md"),
        file_name: "a.md".to_string(),
        relative_path: "a.md".to_string(),
        snippet: "a needle here".to_string(),
        line_number: 1,
        match_count: 3,
    };
    let _ = update(
        &mut state,
        Message::Search(SearchMessage::ResultsReady {
            query: "needle".to_string(),
            results: Arc::new(vec![entry]),
        }),
    );

    assert_eq!(state.overlay.search.result_count(), 1);
    assert!(!state.overlay.search.is_in_progress());
    assert_eq!(
        state.models.left.results.len(),
        1,
        "the rebuilt left-panel model must show the results"
    );
    assert!(state.models.left.is_searching);
    assert_eq!(state.models.left.query.value, "needle");
}

#[test]
fn test_stale_search_results_are_dropped() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Search(SearchMessage::Submitted {
            query: "second".to_string(),
        }),
    );

    let _ = update(
        &mut state,
        Message::Search(SearchMessage::ResultsReady {
            query: "first".to_string(),
            results: Arc::new(vec![crate::ui::tree_search::SearchResultEntry {
                path: PathBuf::from("/notes/a.md"),
                file_name: "a.md".to_string(),
                relative_path: "a.md".to_string(),
                snippet: String::new(),
                line_number: 0,
                match_count: 1,
            }]),
        }),
    );

    assert_eq!(
        state.overlay.search.result_count(),
        0,
        "a superseded scan must not paint under the newer term"
    );
}

#[test]
fn test_search_cleared_returns_the_tree_view() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Search(SearchMessage::Submitted {
            query: "needle".to_string(),
        }),
    );
    let _ = update(&mut state, Message::Search(SearchMessage::Cleared));

    assert!(state.overlay.search.query().is_empty());
    assert!(!state.models.left.is_searching);
}

#[test]
fn batch_dialog_composition_and_candidates_survive_cancel_and_reopen() {
    let (mut state, _storage) = fresh_state();
    let prompt = PromptInfo {
        path: PathBuf::from("fixture/prompts/selected.md"),
        display_name: "Test / selected.md".to_string(),
        library_name: "Test".to_string(),
        content: "selected prompt body".to_string(),
    };
    let config = &mut state.app.orchestrator.dialogs.batch_dialog_config;
    config.available_dirs = vec![PathBuf::from("fixture/target")];
    config.available_prompts = vec![prompt.clone()];
    config.selected_dir_idx = Some(0);
    config.selected_prompt_idx = Some(0);

    let _ = update(&mut state, Message::Command(UserCommand::OpenBatchDialog));
    let _ = update(
        &mut state,
        Message::Batch(BatchDialogMessage::PatternChanged {
            text: "*.txt".to_string(),
        }),
    );
    let _ = update(
        &mut state,
        Message::Batch(BatchDialogMessage::ModeChanged(
            crate::agent::batch::types::BatchMode::Directory,
        )),
    );
    let _ = update(
        &mut state,
        Message::Batch(BatchDialogMessage::ConcurrencyChanged(7)),
    );
    let _ = update(&mut state, Message::Command(UserCommand::CancelBatch));
    let _ = update(&mut state, Message::Command(UserCommand::OpenBatchDialog));

    assert_eq!(state.models.batch.pattern, "*.txt");
    assert_eq!(
        state.models.batch.mode,
        crate::agent::batch::types::BatchMode::Directory
    );
    assert_eq!(state.models.batch.concurrency, 7);
    assert_eq!(state.models.batch.available_prompts, vec![prompt]);
    assert_eq!(state.models.batch.selected_prompt_idx, Some(0));
}

// ───────────────────────────── Logs ─────────────────────────────

#[test]
fn test_log_filters_write_through_to_the_shared_ring_buffer() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Logs(LogsMessage::SearchChanged {
            text: "index".to_string(),
        }),
    );
    let _ = update(
        &mut state,
        Message::Logs(LogsMessage::CategoryFilterChanged(Some(
            LogCategory::Indexer,
        ))),
    );
    let _ = update(
        &mut state,
        Message::Logs(LogsMessage::AutoScrollToggled(false)),
    );

    let manager = state
        .app
        .orchestrator
        .background_manager
        .lock()
        .expect("logs lock");
    assert_eq!(manager.search_text, "index");
    assert_eq!(manager.filter_category, Some(LogCategory::Indexer));
    assert!(!manager.auto_scroll);
}

#[test]
fn test_log_filters_reach_the_rebuilt_view_model() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Logs(LogsMessage::SearchChanged {
            text: "index".to_string(),
        }),
    );
    assert_eq!(state.models.logs.search_text, "index");
    // `auto_scroll` only ever changes through its checkbox - a search edit
    // leaves it alone - so
    // the toggle, not the search, is what the rebuilt model must reflect.
    let _ = update(
        &mut state,
        Message::Logs(LogsMessage::AutoScrollToggled(false)),
    );
    assert!(
        !state.models.logs.auto_scroll,
        "the rebuilt snapshot must carry the toggled stick-to-bottom preference"
    );
}

#[test]
fn test_logs_cleared_empties_the_buffer() {
    let (mut state, _storage) = fresh_state();
    if let Ok(mut manager) = state.app.orchestrator.background_manager.lock() {
        manager.push_log(crate::bus::events::messages::BackgroundLogEntry::new(
            LogCategory::Watcher,
            "noise".to_string(),
        ));
    }
    // `models.logs` is a snapshot, not a live view - re-snap it the way the
    // end of every `update` does before asserting against it.
    state.rebuild_view_models();
    assert_eq!(state.models.logs.total_entries, 1);

    let _ = update(&mut state, Message::Logs(LogsMessage::Cleared));

    assert_eq!(state.models.logs.total_entries, 0);
}

#[test]
fn test_logs_scroll_report_is_stored() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Logs(LogsMessage::ScrollReported {
            offset_y: 400.0,
            viewport_height: 100.0,
            content_height: 500.0,
        }),
    );
    assert!(
        state.overlay.logs_scroll.expect("stored").is_at_bottom(),
        "400 + 100 == 500 is at the bottom"
    );
}

// ───────────────────────────── Theme ─────────────────────────────

/// One table for every `ScaleChanged` outcome: a usable multiplier is persisted
/// verbatim, while a near-unity value and every unusable value collapse to
/// `None` so a fresh install is never misread.
#[test]
fn test_scale_changed_persists_only_a_usable_multiplier() {
    for (case, multiplier, expected) in [
        ("in range", 1.4_f32, Some(1.4_f32)),
        ("near unity", 1.0_f32, None),
        ("below range", 0.1_f32, None),
        ("above range", 9.0_f32, None),
        ("not a number", f32::NAN, None),
        ("infinite", f32::INFINITY, None),
    ] {
        let (mut state, _storage) = fresh_state();
        let _ = update(
            &mut state,
            Message::Theme(ThemeMessage::ScaleChanged { multiplier }),
        );
        assert_eq!(
            state.app.persisted_ui_state.font_size_scale, expected,
            "{case}: a {multiplier} scale must persist as {expected:?}"
        );
    }
}

// ───────────────────────────── Render ─────────────────────────────

#[test]
fn test_task_toggle_mutates_the_open_document_in_memory_only() {
    let (mut state, _storage) = fresh_state();
    let document = PathBuf::from("/notes/tasks.md");
    state.app.orchestrator.tabs.loaded_path = Some(document.clone());
    state.app.orchestrator.tabs.current_markdown = "- [ ] first\n- [ ] second\n".to_string();

    let _ = update(
        &mut state,
        Message::Render(RenderMessage::TaskToggled {
            document: document.clone(),
            task_index: 1,
            checked: true,
        }),
    );

    assert_eq!(
        state.app.orchestrator.tabs.current_markdown, "- [ ] first\n- [x] second\n",
        "the toggle applies to the in-memory source"
    );
}

#[test]
fn test_task_toggle_for_a_different_document_is_ignored() {
    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.tabs.loaded_path = Some(PathBuf::from("/notes/other.md"));
    state.app.orchestrator.tabs.current_markdown = "- [ ] first\n".to_string();

    let _ = update(
        &mut state,
        Message::Render(RenderMessage::TaskToggled {
            document: PathBuf::from("/notes/stale.md"),
            task_index: 0,
            checked: true,
        }),
    );

    assert_eq!(
        state.app.orchestrator.tabs.current_markdown,
        "- [ ] first\n"
    );
}

#[test]
fn test_copy_code_requested_returns_a_clipboard_task() {
    let (mut state, _storage) = fresh_state();
    let task = update(
        &mut state,
        Message::Render(RenderMessage::CopyCodeRequested {
            content: "fn main() {}".to_string(),
        }),
    );
    assert!(
        task.units() > 0,
        "the clipboard write is a runtime task the reducer must hand back"
    );
}

#[test]
fn test_anchor_link_resolves_against_the_toc() {
    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.tabs.toc = vec![crate::markdown::ToCEntry::new(
        "Getting Started",
        1,
        "getting-started",
    )];

    let _ = update(
        &mut state,
        Message::Render(RenderMessage::LinkActivated {
            url: "#getting-started".to_string(),
            source_file: None,
        }),
    );

    assert_eq!(
        state.app.orchestrator.tabs.scroll_to_header_id.as_deref(),
        Some("getting-started")
    );
}

#[test]
fn test_workspace_markdown_link_selects_the_file_and_carries_the_anchor() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let target = dir.path().join("other.md");
    std::fs::write(&target, "# Other\n").expect("write seed");

    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.content_libraries = vec![ContentLibrary {
        root_folder: dir.path().to_string_lossy().to_string(),
        name: "Workspace".to_string(),
        kind: "text".to_string(),
        readonly: false,
        priority: 0,
    }];
    state.app.orchestrator.workspace.add_file(target.clone());
    let spy = command_spy(&state);

    let _ = update(
        &mut state,
        Message::Render(RenderMessage::LinkActivated {
            url: "other.md#section".to_string(),
            source_file: Some(dir.path().join("index.md")),
        }),
    );

    assert!(
        spy.try_recv()
            .is_ok_and(|command| matches!(command, UserCommand::SelectFile { .. })),
        "a workspace markdown link selects its target"
    );
    assert_eq!(
        state.app.orchestrator.tabs.scroll_to_header_id.as_deref(),
        Some("section")
    );
}

// ───────────────────────────── Dialog ─────────────────────────────

#[test]
fn test_dialog_name_change_clears_a_previous_error() {
    let (mut state, _storage) = fresh_state();
    state.overlay.dialog.open(DialogKind::CreateDirectory {
        parent: PathBuf::from("/notes"),
    });
    let _ = update(&mut state, Message::Dialog(DialogMessage::Submitted));
    assert!(
        state.overlay.dialog.error().is_some(),
        "blank name rejected"
    );

    let _ = update(
        &mut state,
        Message::Dialog(DialogMessage::NameChanged {
            text: "new-folder".to_string(),
        }),
    );
    assert!(
        state.overlay.dialog.error().is_none(),
        "typing hides the stale error"
    );
}

#[test]
fn test_dialog_submit_publishes_the_confirmed_create_command() {
    let (mut state, _storage) = fresh_state();
    state.overlay.dialog.open(DialogKind::CreateDirectory {
        parent: PathBuf::from("/notes"),
    });
    let spy = command_spy(&state);
    let _ = update(
        &mut state,
        Message::Dialog(DialogMessage::NameChanged {
            text: "reports".to_string(),
        }),
    );

    let _ = update(&mut state, Message::Dialog(DialogMessage::Submitted));

    assert_eq!(
        drained(&spy),
        vec![UserCommand::ConfirmCreateDirectory {
            parent: PathBuf::from("/notes"),
            name: "reports".to_string(),
        }]
    );
    assert!(!state.overlay.dialog.is_open());
}

#[test]
fn test_dialog_submit_with_an_unsafe_name_keeps_the_dialog_open() {
    let (mut state, _storage) = fresh_state();
    state.overlay.dialog.open(DialogKind::CreateDirectory {
        parent: PathBuf::from("/notes"),
    });
    let spy = command_spy(&state);
    let _ = update(
        &mut state,
        Message::Dialog(DialogMessage::NameChanged {
            text: "../escape".to_string(),
        }),
    );

    let _ = update(&mut state, Message::Dialog(DialogMessage::Submitted));

    assert!(
        state.overlay.dialog.is_open(),
        "a traversal name is rejected and the dialog stays up"
    );
    assert_eq!(drained(&spy), Vec::<UserCommand>::new());
}

#[test]
fn test_move_submit_uses_the_picked_destination() {
    let (mut state, _storage) = fresh_state();
    state.overlay.dialog.open_move(
        PathBuf::from("/notes/a.md"),
        vec![PathBuf::from("/notes/work")],
    );
    let spy = command_spy(&state);

    let _ = update(
        &mut state,
        Message::Dialog(DialogMessage::DestinationSelected {
            path: PathBuf::from("/notes/work"),
        }),
    );
    let _ = update(&mut state, Message::Dialog(DialogMessage::Submitted));

    assert_eq!(
        drained(&spy),
        vec![UserCommand::ConfirmMove {
            file: PathBuf::from("/notes/a.md"),
            destination: PathBuf::from("/notes/work"),
        }]
    );
}

#[test]
fn test_move_submit_without_a_destination_is_rejected() {
    let (mut state, _storage) = fresh_state();
    state.overlay.dialog.open_move(
        PathBuf::from("/notes/a.md"),
        vec![PathBuf::from("/notes/work")],
    );
    let spy = command_spy(&state);

    let _ = update(&mut state, Message::Dialog(DialogMessage::Submitted));

    assert!(state.overlay.dialog.is_open());
    assert!(state.overlay.dialog.error().is_some());
    assert_eq!(drained(&spy), Vec::<UserCommand>::new());
}

#[test]
fn test_cancel_and_dismiss_both_close_the_dialog_without_publishing() {
    for message in [DialogMessage::Cancelled, DialogMessage::Dismissed] {
        let (mut state, _storage) = fresh_state();
        state.overlay.dialog.open(DialogKind::Rename {
            path: PathBuf::from("/notes/a.md"),
        });
        let spy = command_spy(&state);

        let _ = update(&mut state, Message::Dialog(message.clone()));

        assert!(!state.overlay.dialog.is_open(), "{message:?} must close it");
        assert_eq!(drained(&spy), Vec::<UserCommand>::new());
    }
}

// ───────────────────────────── About / Batch / Tools / Debug ─────────────────────────────

#[test]
fn test_about_repository_press_keeps_the_card_open() {
    let (mut state, _storage) = fresh_state();
    let shell = record_shell(&mut state);
    state.overlay.about.open_about();

    let _ = update(
        &mut state,
        Message::About(AboutMessage::RepositoryOpened {
            url: "https://github.com/dtolnay/anyhow".into(),
        }),
    );

    // The credits list is rendered **inside** the About card, so a row press
    // is a deferred open-in-browser intent and nothing else: it must not
    // switch to a second window and must not dismiss the card.
    assert!(state.overlay.about.is_about());
    assert_eq!(state.mounted_layers(), vec![OverlayLayer::About]);

    // And the open is a *recorded* intent, not a real browser launch: the
    // reducer must hand the exact URL to the injected shell and never reach
    // `opener` from a unit test ([RUST-006]).
    assert_eq!(
        shell.calls(),
        vec![ShellCall::OpenUrl(
            "https://github.com/dtolnay/anyhow".to_string()
        )],
        "the reducer must route the press to the injected shell with the exact URL"
    );
}

/// The `RenderMessage::LinkActivated` twin of
/// [`test_about_repository_press_keeps_the_card_open`]: an external URL in a
/// rendered document resolves to `LinkAction::OpenExternal` and must reach the
/// injected shell, not the OS.
#[test]
fn test_external_link_activation_opens_through_the_injected_shell() {
    let (mut state, _storage) = fresh_state();
    let shell = record_shell(&mut state);

    let _ = update(
        &mut state,
        Message::Render(RenderMessage::LinkActivated {
            url: "https://example.com/release-notes".into(),
            source_file: None,
        }),
    );

    assert_eq!(
        shell.urls(),
        vec!["https://example.com/release-notes".to_string()],
        "an external link must be opened through the seam, exactly once"
    );
}

/// The third OS-shell arm of `open_link`: a known workspace file that is not
/// Markdown is handed to the system editor — through the seam, so a reducer
/// test cannot launch a real editor ([RUST-006]).
#[test]
fn test_non_markdown_workspace_link_goes_to_the_injected_shell_editor() {
    let (mut state, _storage) = fresh_state();
    let shell = record_shell(&mut state);
    let target = PathBuf::from("sheet.csv");
    state.app.workspace_mut().all_files = vec![target.clone()];

    let _ = update(
        &mut state,
        Message::Render(RenderMessage::LinkActivated {
            url: "sheet.csv".into(),
            source_file: None,
        }),
    );

    assert_eq!(
        shell.calls(),
        vec![ShellCall::OpenInSystemEditor(target)],
        "a non-Markdown workspace link must be handed to the editor wrapper"
    );
}

/// An in-page anchor is **not** an OS-shell call: the reducer must scroll, and
/// the seam must stay untouched. This is what keeps the two tests above from
/// passing for the wrong reason (a shell that recorded everything).
#[test]
fn test_anchor_activation_touches_no_shell() {
    let (mut state, _storage) = fresh_state();
    let shell = record_shell(&mut state);

    let _ = update(
        &mut state,
        Message::Render(RenderMessage::LinkActivated {
            url: "#getting-started".into(),
            source_file: None,
        }),
    );

    assert_eq!(
        shell.calls(),
        Vec::<ShellCall>::new(),
        "scrolling to an anchor must not reach the platform shell"
    );
    assert_eq!(
        state.app.orchestrator.tabs.scroll_to_header_id.as_deref(),
        Some("getting-started"),
        "the anchor must still be recorded for the scroll"
    );
}

#[test]
fn test_about_close_hides_the_window() {
    let (mut state, _storage) = fresh_state();
    state.overlay.about.open_about();
    let _ = update(&mut state, Message::About(AboutMessage::CloseRequested));
    assert!(!state.overlay.about.is_open());
    assert_eq!(state.mounted_layers(), Vec::<OverlayLayer>::new());
}

#[test]
fn test_copy_commit_hash_returns_a_clipboard_task() {
    let (mut state, _storage) = fresh_state();
    state.overlay.about.open_about();
    let task = update(
        &mut state,
        Message::About(AboutMessage::CopyCommitHashRequested),
    );
    assert!(task.units() > 0);
}

#[test]
fn test_batch_selection_messages_compose_the_model() {
    let (mut state, _storage) = fresh_state();
    state.overlay.batch.open(BatchDialogViewModel {
        available_dirs: vec![PathBuf::from("/notes"), PathBuf::from("/docs")],
        ..Default::default()
    });

    let _ = update(
        &mut state,
        Message::Batch(BatchDialogMessage::DirectorySelected(Some(1))),
    );
    let _ = update(
        &mut state,
        Message::Batch(BatchDialogMessage::PatternChanged {
            text: "*.txt".to_string(),
        }),
    );
    let _ = update(
        &mut state,
        Message::Batch(BatchDialogMessage::ConcurrencyChanged(6)),
    );

    let model = state.overlay.batch.model();
    assert_eq!(model.selected_dir_idx, Some(1));
    assert_eq!(model.pattern, "*.txt");
    assert_eq!(model.concurrency, 6);
}

#[test]
fn test_batch_open_drops_a_selection_that_no_longer_resolves() {
    let (mut state, _storage) = fresh_state();
    state.overlay.batch.open(BatchDialogViewModel {
        available_dirs: vec![PathBuf::from("/a"), PathBuf::from("/b")],
        selected_dir_idx: Some(1),
        ..Default::default()
    });
    assert_eq!(state.overlay.batch.model().selected_dir_idx, Some(1));

    state.overlay.batch.open(BatchDialogViewModel {
        available_dirs: vec![PathBuf::from("/only")],
        selected_dir_idx: Some(1),
        ..Default::default()
    });

    // `BatchDialogState::open`'s clamping is pinned by its own sidecar
    // (`batch_dialog_tests::open_clamps_selections_that_no_longer_resolve`) to
    // DROP an index that no longer resolves. Clamping it to the last candidate
    // instead would silently select a directory the user never picked, which for
    // a destructive batch run is the wrong failure mode.
    assert_eq!(
        state.overlay.batch.model().selected_dir_idx,
        None,
        "a stale index is dropped, not slid onto an unrelated candidate"
    );
    assert!(
        !state.overlay.batch.can_start(),
        "a dropped pick must disable the Process button"
    );
}

#[test]
fn test_open_batch_dialog_reindexes_the_previous_pick_by_path() {
    let (mut state, _storage) = fresh_state();
    state.overlay.batch.open(BatchDialogViewModel {
        available_dirs: vec![PathBuf::from("/a"), PathBuf::from("/b")],
        selected_dir_idx: Some(1),
        available_prompts: vec![prompt("Alpha"), prompt("Beta")],
        selected_prompt_idx: Some(1),
        ..Default::default()
    });

    // The candidate lists are rebuilt in a different order underneath the dialog.
    state.app.orchestrator.dialogs.batch_dialog_config = BatchDialogConfig {
        available_dirs: vec![PathBuf::from("/b"), PathBuf::from("/a")],
        available_prompts: vec![prompt("Beta"), prompt("Alpha")],
        selected_dir_idx: None,
        selected_prompt_idx: None,
        ..Default::default()
    };
    state.rebuild_view_models();

    let _ = update(&mut state, Message::Command(UserCommand::OpenBatchDialog));

    let model = state.overlay.batch.model();
    assert_eq!(
        model.selected_directory(),
        Some(Path::new("/b")),
        "the directory pick follows the path, not the old position"
    );
    assert_eq!(
        model.selected_prompt().map(|p| p.display_name.as_str()),
        Some("Beta"),
        "the prompt pick follows the prompt path, not the old position"
    );
}

#[test]
fn test_open_batch_dialog_drops_a_previous_pick_that_is_gone() {
    let (mut state, _storage) = fresh_state();
    state.overlay.batch.open(BatchDialogViewModel {
        available_dirs: vec![PathBuf::from("/gone")],
        selected_dir_idx: Some(0),
        ..Default::default()
    });

    state.app.orchestrator.dialogs.batch_dialog_config = BatchDialogConfig {
        available_dirs: vec![PathBuf::from("/fresh")],
        ..Default::default()
    };
    state.rebuild_view_models();

    let _ = update(&mut state, Message::Command(UserCommand::OpenBatchDialog));

    assert_eq!(state.overlay.batch.model().selected_directory(), None);
    assert!(
        !state.overlay.batch.can_start(),
        "a vanished pick leaves the dialog un-startable until the user re-picks"
    );
}

#[test]
fn test_tools_close_requested_hides_the_dialog() {
    let (mut state, _storage) = fresh_state();
    state.overlay.tools.open();
    let _ = update(
        &mut state,
        Message::Tools(ToolsDialogMessage::CloseRequested),
    );
    assert!(!state.overlay.tools.is_open());
}

/// Defect #6 (owner ruling D-3): a drag that settles is written through the
/// injected geometry sink — and only when it settles.
#[test]
fn test_a_settled_tools_resize_is_persisted_through_the_injected_handler() {
    let (mut state, storage) = fresh_state();
    state.viewport = Size::new(1200.0, 800.0);
    let _ = update(&mut state, Message::Command(UserCommand::OpenToolsDialog));
    let start = state.overlay.tools.card_size(state.viewport);

    let _ = update(
        &mut state,
        Message::Tools(ToolsDialogMessage::ResizeGripPressed),
    );
    // Mid-drag nothing has been written: a write per frame is exactly what
    // [NFR-002] forbids.
    assert!(
        storage.saved_json().is_none(),
        "a move must not touch the storage backend"
    );

    let _ = update(
        &mut state,
        Message::Tools(ToolsDialogMessage::ResizeMoved {
            at: Point::new(1_150.0, 780.0),
        }),
    );
    let _ = update(
        &mut state,
        Message::Tools(ToolsDialogMessage::ResizeReleased),
    );

    let size = state
        .overlay
        .tools
        .user_size()
        .expect("the settled drag becomes the user's size");
    assert_ne!(size, start, "the drag must have changed the size");
    assert!(
        size.width <= state.viewport.width - hoarfrost::surface::modal::VIEWPORT_GUTTER,
        "and stayed inside the gutter: {size:?}"
    );

    let key = crate::ui_iced::tools_dialog::resize_storage_key();
    let stored = UiStateGeometryStorage::new(&mut state.app.persisted_ui_state, storage.as_ref())
        .load(&key)
        .expect("the settled size must be in the live model");
    assert_eq!(stored.size, size);
    assert_eq!(
        stored.position,
        Point::ORIGIN,
        "a centred modal has no user-set position"
    );
    let json = storage.saved_json().expect("the settle must write through");
    assert!(
        json.contains(&key),
        "the write must reach the injected handler: {json}"
    );
}

/// The remembered size comes back on the next open, so the card does not jump
/// back to the fill every time the user opens it.
#[test]
fn test_a_reopened_tools_dialog_restores_the_dragged_size() {
    let (mut state, _storage) = fresh_state();
    state.viewport = Size::new(1200.0, 800.0);
    let remembered = Size::new(700.0, 500.0);
    let key = crate::ui_iced::tools_dialog::resize_storage_key();
    state.app.persisted_ui_state.overlay_geometry.insert(
        key,
        MovableGeometry::new(Point::ORIGIN, remembered).encode(),
    );

    let _ = update(&mut state, Message::Command(UserCommand::OpenToolsDialog));

    assert_eq!(state.overlay.tools.user_size(), Some(remembered));
    assert_eq!(state.overlay.tools.card_size(state.viewport), remembered);
}

/// A stored value that cannot be decoded reads as "never dragged", which is the
/// same state a first launch is in — the card opens at the fill rather than
/// collapsing on a corrupt number.
#[test]
fn test_a_corrupt_stored_tools_size_reads_as_never_dragged() {
    let (mut state, _storage) = fresh_state();
    state.viewport = Size::new(1200.0, 800.0);
    state.app.persisted_ui_state.overlay_geometry.insert(
        crate::ui_iced::tools_dialog::resize_storage_key(),
        "nonsense,,,".to_owned(),
    );

    let _ = update(&mut state, Message::Command(UserCommand::OpenToolsDialog));

    assert_eq!(state.overlay.tools.user_size(), None);
    assert_eq!(
        state.overlay.tools.card_size(state.viewport),
        Size::new(960.0, 640.0),
        "and the card is back on the defect #4 fill"
    );
}

#[test]
fn test_debug_entry_toggle_flips_one_row_only() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::AgentDebug(AgentDebugMessage::EntryToggled { id: 2 }),
    );
    let _ = update(
        &mut state,
        Message::AgentDebug(AgentDebugMessage::EntryToggled { id: 5 }),
    );
    assert!(state.overlay.debug.is_expanded(2));
    assert!(state.overlay.debug.is_expanded(5));

    let _ = update(
        &mut state,
        Message::AgentDebug(AgentDebugMessage::EntryToggled { id: 2 }),
    );
    assert!(!state.overlay.debug.is_expanded(2));
    assert!(
        state.overlay.debug.is_expanded(5),
        "rows toggle independently per header"
    );
}

#[test]
fn test_debug_expanded_rows_reach_the_rebuilt_view_model() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::AgentDebug(AgentDebugMessage::EntryToggled { id: 4 }),
    );
    assert!(state.models.debug.expanded.contains(&4));
}

#[test]
fn test_debug_copy_json_returns_a_clipboard_task() {
    let (mut state, _storage) = fresh_state();
    let task = update(
        &mut state,
        Message::AgentDebug(AgentDebugMessage::CopyJsonRequested {
            content: "{}".to_string(),
        }),
    );
    assert!(task.units() > 0);
}

#[test]
fn test_debug_scroll_report_is_stored() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::AgentDebug(AgentDebugMessage::ScrollReported {
            offset_y: 1.0,
            viewport_height: 2.0,
            content_height: 3.0,
        }),
    );
    assert_eq!(
        state.overlay.debug_scroll.map(|s| s.max_offset()),
        Some(1.0)
    );
}

// ───────────────────────────── Inbound ─────────────────────────────

#[test]
fn test_config_arrival_projects_onto_the_orchestrator_and_the_agent() {
    let (mut state, _storage) = fresh_state();
    let mut config = AppConfig::default();
    config.content_libraries.push(ContentLibrary {
        root_folder: "/tmp/library".to_string(),
        name: "Extra".to_string(),
        kind: "text".to_string(),
        readonly: false,
        priority: 1,
    });
    config.inline_editor_enabled = false;

    // Populate the tree cache first so the invalidation below is observable.
    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );
    let before = state
        .app
        .cached_tree_rows
        .clone()
        .expect("the frame tail populated the tree cache");

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::ConfigArrived(Arc::new(config))),
    );

    assert!(
        state
            .app
            .orchestrator
            .content_libraries
            .iter()
            .any(|lib| lib.name == "Extra")
    );
    assert!(!state.app.orchestrator.inline_editor_enabled);
    // The arrival invalidates the tree cache, and `finish_frame` re-derives the
    // rows inside the same reduction - so the observable end state is a NEW
    // cache rather than a lingering `tree_dirty` flag. The frame tail clears
    // that flag before the view ever sees the frame.
    let after = state
        .app
        .cached_tree_rows
        .clone()
        .expect("the frame tail re-derived the tree cache");
    assert!(
        !Arc::ptr_eq(&before, &after),
        "the config arrival must invalidate the flattened tree rows"
    );
    assert!(
        state
            .app
            .orchestrator
            .dialogs
            .batch_dialog_config
            .available_dirs
            .contains(&PathBuf::from("/tmp/library"))
    );
}

#[test]
fn test_config_arrival_labels_the_batch_dirs_with_the_library_names_in_order() {
    // The Batch dialog must show the virtual library name, so the arrival
    // projection has to carry the names alongside the real roots, in the
    // same order, for every library.
    let (mut state, _storage) = fresh_state();
    let config = AppConfig {
        content_libraries: vec![
            ContentLibrary {
                root_folder: r"C:\Users\someone\Documents\MyNotes".to_string(),
                name: "MyNotes".to_string(),
                kind: "text".to_string(),
                readonly: false,
                priority: 0,
            },
            ContentLibrary {
                root_folder: r"D:\vault\work".to_string(),
                name: "Work Vault".to_string(),
                kind: "text".to_string(),
                readonly: true,
                priority: 1,
            },
        ],
        ..Default::default()
    };

    apply_config_arrival(&mut state, &config);

    let dialog = &state.app.orchestrator.dialogs.batch_dialog_config;
    assert_eq!(
        dialog.available_dirs,
        vec![
            PathBuf::from(r"C:\Users\someone\Documents\MyNotes"),
            PathBuf::from(r"D:\vault\work"),
        ],
        "the real roots still travel with the labels"
    );
    assert_eq!(
        dialog.available_dir_labels.len(),
        dialog.available_dirs.len(),
        "labels must stay index-aligned with the directories"
    );
    for (index, library) in config.content_libraries.iter().enumerate() {
        assert_eq!(
            dialog.available_dir_labels[index], library.name,
            "label {index} must be the name of content library {index}"
        );
    }
}

#[test]
fn test_config_arrival_marks_the_tree_dirty() {
    // The projection itself, isolated from the frame tail that consumes the flag.
    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.selection.tree_dirty = false;

    apply_config_arrival(&mut state, &AppConfig::default());

    assert!(
        state.app.orchestrator.selection.tree_dirty,
        "a new config must invalidate the tree so the next frame re-derives it"
    );
}

#[test]
fn test_file_change_inbound_drains_the_workspace() {
    let (mut state, _storage) = fresh_state();
    let event =
        crate::bus::events::file::FileChanged::discovered_one(PathBuf::from("/notes/new.md"));

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::FileChanged(event)),
    );

    assert!(
        state
            .app
            .orchestrator
            .workspace
            .all_files
            .iter()
            .any(|path| path == &PathBuf::from("/notes/new.md")),
        "the inbound trigger must run the per-frame drain"
    );
}

#[test]
fn test_background_process_file_load_populates_the_document() {
    let (mut state, _storage) = fresh_state();
    let path = PathBuf::from("/notes/loaded.md");
    // The reducer only ever sees a load result for the file the user selected
    // (`handle_file_selection` gates the spawn on it), so select first.
    state.app.orchestrator.selection.select_file(path.clone());
    let event = BackgroundEvent::Process(ProcessEvent::FileLoaded {
        path: path.clone(),
        content: Ok("---\ntitle: L\n---\nLoaded body".to_string()),
    });

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Background(Arc::new(event))),
    );

    assert_eq!(state.app.orchestrator.tabs.loaded_path, Some(path));
    // `handle_process_event` stores `Document::new(content).body()`
    // (`orchestrator.rs:537-539`), which keeps the newline after the closing
    // `---`. The viewer renders it as leading whitespace; the reducer must not
    // rewrite what the shared orchestrator produced.
    assert_eq!(
        state.app.orchestrator.tabs.current_markdown,
        "\nLoaded body"
    );
    assert!(state.app.orchestrator.tabs.current_yaml.is_some());
}

/// Regression: a late load result for a file the user has already switched away
/// from must leave the open document and the ToC snapshot untouched. This is the
/// reducer-level guard behind "the ToC pane randomly turns on and off".
#[test]
fn test_background_process_file_load_for_a_deslected_file_is_dropped() {
    let (mut state, _storage) = fresh_state();
    let abandoned = PathBuf::from("/notes/abandoned.md");
    let current = PathBuf::from("/notes/current.md");

    state
        .app
        .orchestrator
        .selection
        .select_file(current.clone());
    state.app.orchestrator.pending_file_load = Some(current.clone());

    let event = BackgroundEvent::Process(ProcessEvent::FileLoaded {
        path: abandoned,
        content: Ok("# Abandoned\n\nMust not appear".to_string()),
    });
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Background(Arc::new(event))),
    );

    assert_eq!(
        state.app.orchestrator.tabs.loaded_path, None,
        "the abandoned read must not repoint the open document"
    );
    assert!(
        state.app.orchestrator.tabs.current_markdown.is_empty(),
        "the abandoned body must not reach the viewer"
    );
    assert!(
        state.app.orchestrator.tabs.toc.is_empty(),
        "the abandoned headings must not light the ToC pane up"
    );
    assert_eq!(
        state.app.orchestrator.pending_file_load,
        Some(current),
        "the load still pending for the current selection must survive"
    );
}

#[test]
fn test_background_fs_event_reduces_without_panicking() {
    let (mut state, _storage) = fresh_state();
    let event = BackgroundEvent::Fs(FsEvent::FileParsed {
        path: PathBuf::from("/notes/a.md"),
        tags: vec!["tag".to_string()],
    });
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Background(Arc::new(event))),
    );
}

#[test]
fn test_background_mcp_auth_event_reduces_without_panicking() {
    let (mut state, _storage) = fresh_state();
    let event = BackgroundEvent::McpAuth(McpAuthEvent::Completed {
        server_name: "srv".to_string(),
        error: None,
    });
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Background(Arc::new(event))),
    );
}

#[test]
fn test_agent_bus_lag_marks_the_transcript_truncated() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::EventsDropped {
            source: BusSource::Agent,
            count: 12,
        }),
    );
    assert!(
        state
            .app
            .orchestrator
            .agent_transcript
            .thinking
            .contains(crate::orchestrator::LAG_TRUNCATION_MARKER),
        "the loss must be visible, not silent"
    );
}

#[test]
fn test_non_agent_bus_lag_does_not_touch_the_transcript() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::EventsDropped {
            source: BusSource::File,
            count: 3,
        }),
    );
    assert!(state.app.orchestrator.agent_transcript.thinking.is_empty());
}

// ───────────────────────────── Boot ─────────────────────────────

#[test]
fn test_boot_reports_reduce_without_panicking() {
    let (mut state, _storage) = fresh_state();
    for message in [
        BootMessage::FontLoadFinished(Some("boom".to_string())),
        BootMessage::FontLoadFinished(None),
    ] {
        let _ = update(&mut state, Message::Boot(message.clone()));
    }
}

// ───────────────────────────── frame tail ─────────────────────────────

#[test]
fn test_frame_tail_populates_the_tree_cache_and_clears_the_dirty_flag() {
    let (mut state, _storage) = fresh_state();
    assert!(state.app.cached_tree_rows.is_none());
    assert!(state.app.orchestrator.selection.tree_dirty);

    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );

    assert!(
        state.app.cached_tree_rows.is_some(),
        "the cache transition must run in the tail"
    );
    assert!(
        !state.app.orchestrator.selection.tree_dirty,
        "a freshly built tree is no longer dirty"
    );
}

#[test]
fn test_frame_tail_adds_new_paths_to_the_existing_tree_index() {
    let (mut state, _storage) = fresh_state();
    let library_root = PathBuf::from("/virtual/library");
    state.app.orchestrator.content_libraries = vec![ContentLibrary {
        root_folder: library_root.to_string_lossy().into_owned(),
        name: "Library".to_string(),
        kind: "text".to_string(),
        readonly: true,
        priority: 0,
    }];
    state
        .app
        .orchestrator
        .selection
        .expanded_dirs
        .insert(library_root.clone());

    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );
    let initial_tree = state
        .app
        .workspace_tree_cache
        .root
        .as_deref()
        .expect("the frame tail builds the tree index") as *const _;

    let docs = library_root.join("docs");
    let note = docs.join("new.md");
    assert!(state.app.orchestrator.workspace.add_dir(docs.clone()));
    assert!(state.app.orchestrator.workspace.add_file(note.clone()));
    state
        .app
        .orchestrator
        .selection
        .expanded_dirs
        .insert(docs.clone());
    state.app.orchestrator.selection.tree_dirty = true;

    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );

    let updated_tree = state
        .app
        .workspace_tree_cache
        .root
        .as_deref()
        .expect("the tree index remains available") as *const _;
    assert_eq!(
        initial_tree, updated_tree,
        "additions must preserve the tree index"
    );
    assert!(state.models.left.rows.iter().any(|row| row.path == docs));
    assert!(state.models.left.rows.iter().any(|row| row.path == note));
}

#[test]
fn test_frame_tail_rebuilds_the_tree_index_after_a_file_removal() {
    let (mut state, _storage) = fresh_state();
    let library_root = PathBuf::from("/virtual/library");
    state.app.orchestrator.content_libraries = vec![ContentLibrary {
        root_folder: library_root.to_string_lossy().into_owned(),
        name: "Library".to_string(),
        kind: "text".to_string(),
        readonly: true,
        priority: 0,
    }];
    let note = library_root.join("old.md");
    assert!(state.app.orchestrator.workspace.add_file(note.clone()));
    state
        .app
        .orchestrator
        .selection
        .expanded_dirs
        .insert(library_root.clone());
    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );
    let initial_reset_revision = state
        .app
        .workspace_tree_cache
        .reset_revision
        .expect("the frame tail records the tree index revision");
    let initial_file_count = state.app.workspace_tree_cache.indexed_file_count;

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::FileChanged(
            crate::bus::events::file::FileChanged::removed_one(note.clone()),
        )),
    );

    assert_eq!(state.app.workspace_tree_cache.indexed_file_count, 0);
    assert_ne!(
        state.app.workspace_tree_cache.reset_revision,
        Some(initial_reset_revision)
    );
    assert_eq!(initial_file_count, 1);
    assert!(
        state.models.left.rows.iter().all(|row| row.path != note),
        "removed files must not remain in the flattened tree"
    );
}

#[test]
fn test_frame_tail_does_not_rebuild_the_tree_while_it_is_clean() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, vec![file_row("/notes/a.md")]);

    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );

    let rows = state.app.cached_tree_rows.clone().expect("cache present");
    assert_eq!(rows.len(), 1);
    assert_eq!(state.models.left.rows.len(), 1);
    assert_eq!(state.models.left.rows[0].path, PathBuf::from("/notes/a.md"));
}

#[test]
fn test_a_dirty_tree_is_re_derived_rather_than_served_from_the_stale_cache() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, vec![file_row("/notes/a.md")]);
    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );
    let before = state.app.cached_tree_rows.clone().expect("cached");

    state.app.orchestrator.selection.tree_dirty = true;
    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );

    let after = state.app.cached_tree_rows.clone().expect("cached again");
    assert!(
        !Arc::ptr_eq(&before, &after),
        "a dirty tree must be re-derived, not served from the stale cache"
    );
    assert!(!state.app.orchestrator.selection.tree_dirty);
}

#[test]
fn test_every_update_rebuilds_the_view_models() {
    let (mut state, _storage) = fresh_state();
    let before = state.models.center.tabs.len();

    state
        .app
        .orchestrator
        .tabs
        .tabs
        .push(PathBuf::from("/notes/a.md"));
    let viewport = state.viewport;
    let _ = update(
        &mut state,
        Message::Window(WindowMessage::Resized {
            id: iced::window::Id::unique(),
            size: viewport,
        }),
    );

    assert_eq!(
        state.models.center.tabs.len(),
        before + 1,
        "a center-dirtying domain update must be visible in the view-model after one message"
    );
}

#[test]
fn test_frame_tail_syncs_panel_widths_into_the_persisted_snapshot() {
    let (mut state, _storage) = fresh_state();
    state.app.layout.set_width(Some(211.0));
    state.app.layout.set_right_width(Some(161.0));

    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );

    assert_eq!(state.app.persisted_ui_state.left_panel_width, Some(211.0));
    assert_eq!(
        state.app.persisted_ui_state.right_panel_width,
        Some(161.0),
        "finish_frame persists the UI state every frame"
    );
}

#[test]
fn test_frame_tail_joins_a_finished_batch_and_drops_the_cancel_flag() {
    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.dialogs.batch_handle = Some(crate::agent::batch::types::BatchHandle {
        thread: finished_batch_handle(),
        cancel_flag: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });

    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );

    assert!(
        state.app.orchestrator.dialogs.batch_handle.is_none(),
        "a finished batch is joined and released"
    );
    assert!(state.app.orchestrator.dialogs.batch_cancel_flag.is_none());
}

/// Spawns an already-finished batch worker and hands its join handle over.
///
/// `JoinHandle::join` consumes the handle, so the only way to give the reducer a
/// handle that reports `is_finished()` without consuming it is to spin on that
/// flag until the worker has exited — which keeps the frame-tail join
/// deterministic instead of racing the thread.
fn finished_batch_handle() -> std::thread::JoinHandle<crate::agent::batch::types::BatchResult> {
    let handle = std::thread::spawn(|| crate::agent::batch::types::BatchResult {
        total_jobs: 1,
        completed: 1,
        failed: 0,
        cancelled: 0,
        duration: std::time::Duration::from_millis(1),
    });
    while !handle.is_finished() {
        std::thread::yield_now();
    }
    handle
}

// --- Overlay channel: Esc dismissal + Shift tracking (UI-056, UI-022) ------

/// `Esc` reduced through the top-level `update` closes the top-most modal
/// and leaves the one beneath alone.
#[test]
fn test_escape_pressed_reduces_to_the_topmost_layer_only() {
    let (mut state, _storage) = fresh_state();
    state.overlay.tools.open();
    state.overlay.batch.open(BatchDialogViewModel::default());

    let _ = update(&mut state, Message::Overlay(OverlayMessage::EscapePressed));

    assert!(
        !state.overlay.batch.is_open(),
        "the batch dialog sat on top and must have closed"
    );
    assert!(
        state.overlay.tools.is_open(),
        "the tools dialog underneath must survive one Esc"
    );
}

/// `Esc` with nothing open is a no-op reduction, not a panic.
#[test]
fn test_escape_pressed_with_nothing_open_is_a_no_op() {
    let (mut state, _storage) = fresh_state();
    let before = state.overlay.hamburger_open;

    let _ = update(&mut state, Message::Overlay(OverlayMessage::EscapePressed));

    assert_eq!(state.overlay.hamburger_open, before);
    assert_eq!(state.overlay.close_topmost(), None);
}

/// The docked log viewer is not in the `Esc` stack: reducing `Esc` with a
/// visible log viewer and nothing else must leave it visible.
#[test]
fn test_escape_pressed_does_not_close_the_docked_logs_panel() {
    let (mut state, _storage) = fresh_state();
    state
        .app
        .orchestrator
        .background_manager
        .lock()
        .expect("background log buffer")
        .set_visible(true);
    state.rebuild_view_models();
    assert!(
        state.models.logs.visible,
        "fixture must show the log viewer"
    );

    let _ = update(&mut state, Message::Overlay(OverlayMessage::EscapePressed));

    assert!(
        state.models.logs.visible,
        "a docked panel is not a modal and must not be Esc-closed"
    );
}

/// Reducing `ModifiersChanged` tracks the reported state in both directions: a
/// press sets the `SHIFT` bit, a release clears it.
#[test]
fn test_modifiers_changed_tracks_the_shift_bit_in_both_directions() {
    for (case, primed, reported, expected) in [
        ("a press sets the bit", false, true, true),
        ("a release clears the bit", true, false, false),
    ] {
        let (mut state, _storage) = fresh_state();
        if primed {
            let _ = update(
                &mut state,
                Message::Overlay(OverlayMessage::ModifiersChanged { shift: true }),
            );
            assert!(
                state.overlay.modifiers.shift(),
                "{case}: priming must set the bit first"
            );
        } else {
            assert!(
                !state.overlay.modifiers.shift(),
                "{case}: a fresh overlay carries no SHIFT bit"
            );
        }

        let _ = update(
            &mut state,
            Message::Overlay(OverlayMessage::ModifiersChanged { shift: reported }),
        );

        assert_eq!(
            state.overlay.modifiers.shift(),
            expected,
            "{case}: reporting shift={reported} must leave the SHIFT bit {expected}"
        );
    }
}

/// Only the `SHIFT` bit is touched: a modifier the lane does not observe is
/// preserved across a Shift update.
#[test]
fn test_modifiers_changed_leaves_other_bits_untouched() {
    let (mut state, _storage) = fresh_state();
    state
        .overlay
        .modifiers
        .insert(iced::keyboard::Modifiers::CTRL);

    let _ = update(
        &mut state,
        Message::Overlay(OverlayMessage::ModifiersChanged { shift: true }),
    );
    assert!(state.overlay.modifiers.control(), "CTRL must survive");

    let _ = update(
        &mut state,
        Message::Overlay(OverlayMessage::ModifiersChanged { shift: false }),
    );
    assert!(
        state.overlay.modifiers.control() && !state.overlay.modifiers.shift(),
        "clearing Shift must not clear CTRL"
    );
}

/// UI-022 end to end at the view-model boundary: a held Shift projects into
/// `left.multi_select`, a released Shift does not.
#[test]
fn test_tracked_shift_propagates_into_left_panel_multi_select() {
    let (mut state, _storage) = fresh_state();

    let _ = update(
        &mut state,
        Message::Overlay(OverlayMessage::ModifiersChanged { shift: true }),
    );
    assert!(
        state.models.left.multi_select,
        "Shift held must project into multi_select"
    );

    let _ = update(
        &mut state,
        Message::Overlay(OverlayMessage::ModifiersChanged { shift: false }),
    );
    assert!(
        !state.models.left.multi_select,
        "Shift released must clear multi_select"
    );
}

/// `ViewModels::from_app` overrides the `false` that
/// `LeftPanelViewModel::from_app` hardcodes, in both directions.
#[test]
fn test_view_models_from_app_overrides_multi_select_from_the_overlay() {
    let (mut state, _storage) = fresh_state();

    state.overlay.modifiers = iced::keyboard::Modifiers::empty();
    let models = ViewModels::from_app(&state.app, &state.overlay);
    assert!(!models.left.multi_select);

    state.overlay.modifiers = iced::keyboard::Modifiers::SHIFT;
    let models = ViewModels::from_app(&state.app, &state.overlay);
    assert!(
        models.left.multi_select,
        "the overlay modifier snapshot must win over from_app's default"
    );
}

/// An `Esc` message must not be mistaken for context-menu-dismissing intent
/// by the pre-match guard — `close_topmost` owns that transition instead.
#[test]
fn test_escape_pressed_is_not_a_context_menu_dismissing_command() {
    assert!(
        !dismisses_context_menu(&Message::Overlay(OverlayMessage::EscapePressed)),
        "the generic dismiss guard must not pre-empt close_topmost"
    );
    assert!(!dismisses_context_menu(&Message::Overlay(
        OverlayMessage::ModifiersChanged { shift: true }
    )));
}

// =========================================================================
// UIF-MOD-002 - the editor's unsaved-edit guard on the scrim / dialog paths
// =========================================================================

/// Open a clean editor buffer on a fixed path.
fn seed_clean_editor(state: &mut AppState) {
    state.overlay.editor = Some(EditorViewModel::open("M:\\lib\\note.md", "body"));
}

/// Dirty the open buffer through the real keystroke path.
fn seed_dirty_editor(state: &mut AppState) {
    seed_clean_editor(state);
    state
        .overlay
        .editor
        .as_mut()
        .expect("editor open")
        .apply_action(iced::widget::text_editor::Action::Edit(
            iced::widget::text_editor::Edit::Paste(Arc::new(" unsaved".to_string())),
        ));
    assert!(
        state.overlay.editor.as_ref().unwrap().is_dirty(),
        "the fixture must leave unsaved edits"
    );
}

/// The buffer's current text, for before/after comparisons.
fn editor_text(state: &AppState) -> String {
    state.overlay.editor.as_ref().expect("editor open").text()
}

/// A scrim click on a **clean** buffer still closes the editor - the
/// guard must not turn every dismissal into a question.
#[test]
fn scrim_dismiss_on_a_clean_editor_closes_it() {
    let (mut state, _storage) = fresh_state();
    seed_clean_editor(&mut state);

    let _ = update(
        &mut state,
        Message::Editor(EditorMessage::DismissRequested {
            cause: LeaveGesture::Scrim,
        }),
    );

    assert!(
        state.overlay.editor.is_none(),
        "a clean buffer must dismiss on a scrim click exactly as before"
    );
    assert!(
        !state.overlay.dialog.is_open(),
        "a clean dismissal must not raise a confirmation"
    );
}

/// The core regression: a scrim click on a **dirty** buffer must not
/// discard it. It raises the discard confirmation instead.
#[test]
fn scrim_dismiss_on_a_dirty_editor_raises_the_confirmation_instead_of_discarding() {
    let (mut state, _storage) = fresh_state();
    seed_dirty_editor(&mut state);
    let before = editor_text(&state);

    let _ = update(
        &mut state,
        Message::Editor(EditorMessage::DismissRequested {
            cause: LeaveGesture::Scrim,
        }),
    );

    assert!(
        state.overlay.editor.is_some(),
        "UIF-MOD-002: a scrim click over unsaved edits must keep the editor open"
    );
    assert_eq!(editor_text(&state), before, "the buffer must be untouched");
    assert_eq!(
        state.overlay.dialog.kind(),
        Some(&DialogKind::DiscardEditorChanges {
            path: PathBuf::from("M:\\lib\\note.md"),
        }),
        "the refusal must ask through the INT-4 discard confirmation"
    );
    assert_eq!(
        state.overlay.dialog.kind().map(DialogKind::button_intent),
        Some(hoarfrost::surface::input_dialog::ButtonIntent::Danger),
        "discarding unsaved work must wear the Danger variant, not a neutral one"
    );
}

/// `Cancel` is the explicit discard the requirement names as its escape
/// hatch: the same dirty buffer the scrim refuses, Cancel closes.
#[test]
fn the_cancel_button_still_closes_a_dirty_editor() {
    let (mut state, _storage) = fresh_state();
    seed_dirty_editor(&mut state);

    let _ = update(&mut state, Message::Editor(EditorMessage::CancelRequested));

    assert!(
        state.overlay.editor.is_none(),
        "Cancel is the user saying throw-it-away explicitly; the guard must not block it"
    );
    assert!(
        !state.overlay.dialog.is_open(),
        "an explicit Cancel must not escalate into a confirmation"
    );
}

/// Answering the confirmation "Discard" closes the buffer.
#[test]
fn confirming_the_discard_closes_the_editor() {
    let (mut state, _storage) = fresh_state();
    seed_dirty_editor(&mut state);
    let _ = update(
        &mut state,
        Message::Editor(EditorMessage::DismissRequested {
            cause: LeaveGesture::Scrim,
        }),
    );
    assert!(state.overlay.dialog.is_open());

    let _ = update(&mut state, Message::Dialog(DialogMessage::Submitted));

    assert!(
        state.overlay.editor.is_none(),
        "Discard must actually discard the buffer"
    );
    assert!(
        !state.overlay.dialog.is_open(),
        "and the question must close with it"
    );
}

/// Answering the confirmation "Cancel" closes only the question. The
/// edits stay exactly where they were.
#[test]
fn cancelling_the_discard_confirmation_leaves_the_editor_open() {
    let (mut state, _storage) = fresh_state();
    seed_dirty_editor(&mut state);
    let before = editor_text(&state);
    let _ = update(
        &mut state,
        Message::Editor(EditorMessage::DismissRequested {
            cause: LeaveGesture::Scrim,
        }),
    );

    let _ = update(&mut state, Message::Dialog(DialogMessage::Cancelled));

    assert!(
        state.overlay.editor.is_some(),
        "backing out of the question must never discard the work it asked about"
    );
    assert_eq!(editor_text(&state), before);
    assert!(!state.overlay.dialog.is_open());
}

/// A press absorbed by the card boundary changes nothing at all - not the
/// buffer, not the overlay, not the dialog (`UIF-INP-002`).
#[test]
fn an_absorbed_press_changes_nothing() {
    let (mut state, _storage) = fresh_state();
    seed_dirty_editor(&mut state);
    let before = editor_text(&state);

    let _ = update(&mut state, Message::Editor(EditorMessage::Absorbed));

    assert_eq!(editor_text(&state), before);
    assert!(!state.overlay.dialog.is_open());
    assert!(state.overlay.editor.is_some());
}

/// `Escape` through the reducer takes the same guarded path as the scrim:
/// a dirty buffer survives it.
#[test]
fn escape_through_the_reducer_does_not_discard_a_dirty_editor() {
    let (mut state, _storage) = fresh_state();
    seed_dirty_editor(&mut state);
    let before = editor_text(&state);

    let _ = update(&mut state, Message::Overlay(OverlayMessage::EscapePressed));

    assert!(
        state.overlay.editor.is_some(),
        "UIF-MOD-002: the reducer's Escape path must not drop unsaved edits either"
    );
    assert_eq!(editor_text(&state), before);
    assert!(state.overlay.dialog.is_open());
}

/// A retry the worker accepted clears the banner: the user must not be
/// left looking at a stale failure after a save that worked.
#[test]
fn recovery_retry_clears_the_banner_when_the_worker_accepts() {
    let (mut state, _storage) = fresh_state();
    seed_dirty_editor(&mut state);
    state
        .overlay
        .editor
        .as_mut()
        .expect("editor open")
        .set_save_error(crate::ui_iced::editor::save_queue_error());
    assert!(
        state
            .overlay
            .editor
            .as_ref()
            .unwrap()
            .save_error()
            .is_some()
    );

    let _ = update(
        &mut state,
        Message::Editor(EditorMessage::RecoveryRequested {
            path: PathBuf::from("M:\\lib\\note.md"),
            recovery: Recovery::Retry,
        }),
    );

    assert!(
        state
            .overlay
            .editor
            .as_ref()
            .unwrap()
            .save_error()
            .is_none(),
        "an accepted retry must clear the failure the banner is showing"
    );
}

/// `Recovery::FocusControl` must produce exactly one runtime task - a
/// recovery affordance that hands back nothing is a button that does
/// nothing.
///
/// Driven through `run_recovery` directly rather than `update`, because
/// `iced::Task` exposes no way to inspect what it carries once it is
/// wrapped; the dispatch's own `Vec` is the last place the count is
/// observable.
#[test]
fn recovery_focus_control_produces_exactly_one_task() {
    let (mut state, _storage) = fresh_state();
    seed_dirty_editor(&mut state);

    let tasks = run_recovery(
        &mut state,
        &PathBuf::from("M:\\lib\\note.md"),
        Recovery::FocusControl(hoarfrost::focus::FocusId::new(
            crate::ui_iced::editor::EDITOR_TEXT_ID,
        )),
    );

    assert_eq!(
        tasks.len(),
        1,
        "the focus recovery must hand iced exactly one operation"
    );
    assert!(
        state
            .overlay
            .editor
            .as_ref()
            .unwrap()
            .save_error()
            .is_none(),
        "focusing the buffer must not touch the banner"
    );
}

/// `Recovery::Retry` re-runs the save rather than focusing anything, so
/// it queues work and returns no task of its own.
#[test]
fn recovery_retry_re_runs_the_save() {
    let (mut state, _storage) = fresh_state();
    seed_dirty_editor(&mut state);

    let tasks = run_recovery(
        &mut state,
        &PathBuf::from("M:\\lib\\note.md"),
        Recovery::Retry,
    );

    assert!(tasks.is_empty(), "the retry is queued, not deferred");
    assert!(
        state
            .overlay
            .editor
            .as_ref()
            .unwrap()
            .save_error()
            .is_none(),
        "an accepted retry must clear the failure the banner is showing"
    );
}

/// `Recovery::Acknowledge` clears the banner without re-running anything.
#[test]
fn recovery_acknowledge_clears_the_banner() {
    let (mut state, _storage) = fresh_state();
    seed_dirty_editor(&mut state);
    state
        .overlay
        .editor
        .as_mut()
        .expect("editor open")
        .set_save_error(crate::ui_iced::editor::save_queue_error());

    let _ = update(
        &mut state,
        Message::Editor(EditorMessage::RecoveryRequested {
            path: PathBuf::from("M:\\lib\\note.md"),
            recovery: Recovery::Acknowledge,
        }),
    );

    assert!(
        state
            .overlay
            .editor
            .as_ref()
            .unwrap()
            .save_error()
            .is_none()
    );
}

/// Both halves of the save-outcome decision, pinned directly: the worker
/// queue has no seam for forcing a refusal, so the refused branch is
/// covered here rather than left assumed.
#[test]
fn record_save_outcome_surfaces_a_refusal_and_clears_an_acceptance() {
    let mut vm = EditorViewModel::open("M:\\lib\\note.md", "body");

    record_save_outcome(&mut vm, true);
    assert!(
        vm.save_error().is_none(),
        "an accepted save must leave no banner behind"
    );

    record_save_outcome(&mut vm, false);
    let error = vm.save_error().expect("a refused save must be surfaced");
    assert_eq!(error.code(), crate::ui_iced::editor::EDITOR_SAVE_ERROR_CODE);
    assert_eq!(error.recovery(), &Recovery::Retry);

    record_save_outcome(&mut vm, true);
    assert!(
        vm.save_error().is_none(),
        "a later accepted save must clear the earlier refusal"
    );
}

// ---------------------------------------------------------------------------
// INT-10 — tree-row hover reduction (UIF-TOK-001 hover rung)
// ---------------------------------------------------------------------------

/// Rows seeded so the hover prune has something to keep.
fn int10_rows() -> Vec<FlatRow> {
    vec![file_row("/ws/alpha.md"), file_row("/ws/beta.md")]
}

#[test]
fn hovering_a_tree_row_records_the_path_and_publishes_no_command() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, int10_rows());
    let spy = command_spy(&state);

    let _tasks = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered {
            path: PathBuf::from("/ws/alpha.md"),
        }),
    );

    assert_eq!(
        state.overlay.hovered_tree_row,
        Some(PathBuf::from("/ws/alpha.md")),
        "the reducer must own the pointer, since the pure view cannot"
    );
    // `iced::Task` carries nothing inspectable once wrapped (see
    // `recovery_focus_control_produces_exactly_one_task`), so "no side
    // effect" is asserted where it is observable: the command bus.
    assert!(
        drained(&spy).is_empty(),
        "hovering a row must not publish anything on the user-command bus"
    );
}

#[test]
fn the_hovered_path_reaches_the_pure_view_model() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, int10_rows());

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered {
            path: PathBuf::from("/ws/beta.md"),
        }),
    );

    // §6: the view branches on the view-model, never on widget state.
    // This projection is the whole bridge from the pointer to the band.
    assert_eq!(
        state.models.left.hovered_row,
        Some(PathBuf::from("/ws/beta.md")),
        "the snapshot the panel renders must carry the hovered path"
    );
}

#[test]
fn leaving_the_hovered_row_clears_it() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, int10_rows());

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered {
            path: PathBuf::from("/ws/alpha.md"),
        }),
    );
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowLeft {
            path: PathBuf::from("/ws/alpha.md"),
        }),
    );

    assert_eq!(
        state.overlay.hovered_tree_row, None,
        "crossing out of the hovered row must clear it"
    );
    assert_eq!(
        state.models.left.hovered_row, None,
        "and the view-model must follow, or the highlight strands"
    );
}

#[test]
fn leaving_a_different_row_cannot_wipe_the_highlight_that_just_arrived() {
    // The upward-move race. iced publishes both crossings in one event
    // pass in tree order, so moving the pointer UP from beta to alpha
    // delivers alpha's RowEntered BEFORE beta's RowLeft. A reducer that
    // cleared unconditionally would erase alpha in the same tick.
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, int10_rows());

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered {
            path: PathBuf::from("/ws/alpha.md"),
        }),
    );
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowLeft {
            path: PathBuf::from("/ws/beta.md"),
        }),
    );

    assert_eq!(
        state.overlay.hovered_tree_row,
        Some(PathBuf::from("/ws/alpha.md")),
        "a stale exit from the row we came from must not clear the new hover"
    );
}

#[test]
fn re_entering_after_leaving_records_the_row_again() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, int10_rows());

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered {
            path: PathBuf::from("/ws/alpha.md"),
        }),
    );
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowLeft {
            path: PathBuf::from("/ws/alpha.md"),
        }),
    );
    assert_eq!(state.overlay.hovered_tree_row, None, "mid-check");

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered {
            path: PathBuf::from("/ws/alpha.md"),
        }),
    );

    assert_eq!(
        state.overlay.hovered_tree_row,
        Some(PathBuf::from("/ws/alpha.md")),
        "re-entry must re-report; a one-shot latch would leave the tree dead"
    );
}

#[test]
fn a_hover_path_naming_a_row_that_no_longer_exists_is_pruned() {
    // The row's `mouse_area` cannot report an exit it no longer has:
    // the file was deleted, or a filter hid it. The prune is what stops
    // the path lingering in the reducer.
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, int10_rows());

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered {
            path: PathBuf::from("/ws/alpha.md"),
        }),
    );
    assert_eq!(
        state.overlay.hovered_tree_row,
        Some(PathBuf::from("/ws/alpha.md"))
    );

    // The tree changes underneath the hover.
    seed_rows(&mut state, vec![file_row("/ws/beta.md")]);
    let _ = update(&mut state, Message::Tree(TreeMessage::ContextMenuClosed));

    assert_eq!(
        state.overlay.hovered_tree_row, None,
        "a hover path the tree cannot render must be pruned, not carried"
    );
}

#[test]
fn the_prune_keeps_a_hover_that_is_still_renderable() {
    // Non-vacuity for the prune above: the same message with the row
    // still present must leave the hover intact.
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, int10_rows());

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered {
            path: PathBuf::from("/ws/alpha.md"),
        }),
    );
    let _ = update(&mut state, Message::Tree(TreeMessage::ContextMenuClosed));

    assert_eq!(
        state.overlay.hovered_tree_row,
        Some(PathBuf::from("/ws/alpha.md")),
        "the prune must not be a blanket clear"
    );
}

#[test]
fn repeated_hover_reports_are_idempotent_and_owe_nothing() {
    // The tree rebuilds every frame. Even if the same enter were
    // delivered repeatedly, the state must not drift or accumulate.
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, int10_rows());
    let spy = command_spy(&state);

    for _ in 0..5 {
        let _tasks = update(
            &mut state,
            Message::Tree(TreeMessage::RowEntered {
                path: PathBuf::from("/ws/alpha.md"),
            }),
        );
    }

    assert_eq!(
        state.overlay.hovered_tree_row,
        Some(PathBuf::from("/ws/alpha.md")),
        "five identical enters leave exactly the same state as one"
    );
    assert!(
        drained(&spy).is_empty(),
        "and still nothing reached the command bus"
    );
}

#[test]
fn hover_survives_a_re_select_because_it_is_not_selection_state() {
    // Hover and selection are independent axes: the row under the
    // cursor stays highlighted while the selection changes elsewhere,
    // and `resolve_style` is what ranks them, not the reducer.
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, int10_rows());

    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered {
            path: PathBuf::from("/ws/beta.md"),
        }),
    );
    let _ = update(
        &mut state,
        Message::Command(UserCommand::SelectFile {
            path: PathBuf::from("/ws/alpha.md"),
            multi: false,
        }),
    );

    assert_eq!(
        state.overlay.hovered_tree_row,
        Some(PathBuf::from("/ws/beta.md")),
        "selecting another file must not steal the pointer's row"
    );
    assert_eq!(
        state.models.left.selected_file,
        Some(PathBuf::from("/ws/alpha.md")),
        "and the selection did land"
    );
}

// ------------------------- observability (NFR-001 / NFR-004) -----------------
//
// Each test forces one menu failure route and asserts the [NFR-004] code and the
// level it was chosen at. The level is part of the contract: [NFR-001] demands
// ERROR for failures, and a benign refusal logged at ERROR would be spam.

/// The trigger label the hamburger open route is expected to report.
const HAMBURGER_TRIGGER: &str = TRIGGER_HAMBURGER_OPEN;

#[test]
fn test_hamburger_open_success_logs_no_error_code() {
    let (mut state, _storage) = fresh_state();
    let capture = Capture::new();
    with_capture(&capture, || {
        let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    });
    assert!(
        state.overlay.hamburger_open,
        "the hamburger must actually open for this to prove silence-on-success"
    );
    assert!(
        capture.codes().is_empty(),
        "a successful open must log no error code, got {:?}",
        capture.codes()
    );
}

#[test]
fn test_hamburger_reopen_is_reported_as_already_open_at_debug() {
    let (mut state, _storage) = fresh_state();
    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    assert!(state.overlay.hamburger_open);

    let capture = Capture::new();
    with_capture(&capture, || {
        let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    });

    let event = capture
        .with_code(menu_codes::HAMBURGER_ALREADY_OPEN)
        .expect("a refused re-open must name itself");
    assert_eq!(
        event.level,
        tracing::Level::DEBUG,
        "an idempotent re-open is not a failure; ERROR here would be spam"
    );
    assert_eq!(event.field("trigger"), Some(HAMBURGER_TRIGGER));
    assert_eq!(event.field("surface"), Some("hamburger"));
    assert!(
        event.field("row_count").is_some(),
        "the line must report how many rows the menu had"
    );
    assert!(
        state.overlay.hamburger_open,
        "the refusal must leave the already-open menu mounted"
    );
}

#[test]
fn test_hamburger_open_with_no_focusable_row_is_reported_as_error() {
    // A real cascade refusal: a card whose every row is a heading or a
    // separator cannot hold the keyboard, so `open` refuses it.
    let menu = Menu::new(
        "menu.obs.no_rows",
        vec![Row::heading("Section"), Row::separator()],
    );
    let mut cascade = MenuCascade::new();
    let mut focus = FocusState::new();
    let outcome = cascade.open(&menu, MenuTreeKind::Fixed, &mut focus);
    assert!(
        !cascade.is_open(),
        "precondition: the cascade must actually refuse this menu"
    );

    let capture = Capture::new();
    with_capture(&capture, || {
        log_hamburger_open(&menu, &outcome, Size::new(1200.0, 800.0));
    });

    let event = capture
        .with_code(menu_codes::HAMBURGER_NO_FOCUSABLE_ROWS)
        .expect("a menu that cannot mount must report ERROR ([NFR-001])");
    assert_eq!(event.level, tracing::Level::ERROR);
    assert_eq!(event.field("trigger"), Some(HAMBURGER_TRIGGER));
    assert_eq!(event.field("viewport_w"), Some("1200.0"));
    assert_eq!(event.field("viewport_h"), Some("800.0"));
    assert_eq!(event.field("row_count"), Some("2"));
}

#[test]
fn test_hamburger_open_refused_by_an_unexpected_reason_is_reported_as_error() {
    // MENU-1003: the builder and the cascade disagree. `open` itself only
    // returns AlreadyOpen / NoFocusableRows, so anything else reaching the
    // reporter is a contradiction and must be loud.
    let menu = Menu::new("menu.obs.contradiction", vec![Row::action("a", "A")]);
    for (reason, label, row) in [
        (
            IgnoredReason::UnknownCard {
                card: MenuId::new("menu.obs.gone"),
            },
            "unknown_card",
            "None",
        ),
        (
            IgnoredReason::RowOutOfRange {
                card: MenuId::new("menu.obs.contradiction"),
                row: 7,
            },
            "row_out_of_range",
            "Some(7)",
        ),
    ] {
        let capture = Capture::new();
        with_capture(&capture, || {
            log_hamburger_open(&menu, &CascadeOutcome::ignored(reason), Size::new(1.0, 1.0));
        });
        let event = capture
            .with_code(menu_codes::HAMBURGER_OPEN_REFUSED)
            .expect("an unexpected refusal must report ERROR ([NFR-001])");
        assert_eq!(event.level, tracing::Level::ERROR);
        assert_eq!(
            event.field("reason"),
            Some(label),
            "the reason must arrive as a stable label"
        );
        assert_eq!(event.field("reason_row"), Some(row));
    }
}

#[test]
fn test_hamburger_open_refusal_never_prints_a_path_bearing_id() {
    // The reporter is menu-agnostic: if a context-menu id ever reaches it,
    // the [NFR-009] redaction still has to hold.
    let marker = "secret-person";
    let menu = Menu::new(
        format!(
            "{}.dir.C:\\Users\\{marker}\\notes",
            crate::ui_iced::context_menu::CONTEXT_MENU_ID_PREFIX
        ),
        vec![Row::action("a", "A")],
    );
    let capture = Capture::new();
    with_capture(&capture, || {
        log_hamburger_open(
            &menu,
            &CascadeOutcome::ignored(IgnoredReason::NothingFocused {
                card: menu.id().clone(),
            }),
            Size::new(1.0, 1.0),
        );
    });
    let rendered = capture
        .events()
        .iter()
        .map(|event| format!("{} {:?}", event.message, event.fields))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        capture
            .with_code(menu_codes::HAMBURGER_OPEN_REFUSED)
            .is_some(),
        "the route under test must actually have fired"
    );
    assert!(
        !rendered.contains(marker),
        "no hamburger log line may carry the user's path, got {rendered}"
    );
}

#[test]
fn test_tree_context_menu_for_unknown_path_is_reported_as_error() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::CursorMoved {
            point: Point::new(40.0, 90.0),
        }),
    );

    let capture = Capture::new();
    with_capture(&capture, || {
        open_tree_context_menu(&mut state, &PathBuf::from("/notes/ghost.md"));
    });

    let event = capture
        .with_code(menu_codes::CONTEXT_TREE_ROW_MISSING)
        .expect("a context menu requested for a missing row must report ERROR");
    assert_eq!(event.level, tracing::Level::ERROR);
    assert_eq!(event.field("trigger"), Some(TRIGGER_TREE_CONTEXT_MENU));
    assert_eq!(event.field("path"), Some("/notes/ghost.md"));
    assert_eq!(event.field("anchor_x"), Some("40.0"));
    assert_eq!(event.field("anchor_y"), Some("90.0"));
    assert!(state.overlay.context_menu.is_none());
}

#[test]
fn test_tab_context_menu_for_unknown_index_is_reported_as_error() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::CursorMoved {
            point: Point::new(12.0, 34.0),
        }),
    );

    let capture = Capture::new();
    with_capture(&capture, || {
        reduce_tab(&mut state, TabMessage::ContextMenuOpened { index: 42 });
    });

    let event = capture
        .with_code(menu_codes::CONTEXT_TAB_MISSING)
        .expect("a tab menu for an out-of-range index must report ERROR");
    assert_eq!(event.level, tracing::Level::ERROR);
    assert_eq!(event.field("trigger"), Some(TRIGGER_TAB_CONTEXT_MENU));
    assert_eq!(event.field("index"), Some("42"));
    assert_eq!(event.field("tab_count"), Some("0"));
}

#[test]
fn test_missing_cursor_anchor_is_reported_as_warn_not_error() {
    let (mut state, _storage) = fresh_state();
    state.overlay.cursor = None;

    let capture = Capture::new();
    let anchor = with_capture(&capture, || {
        anchored_cursor_or_origin(&state, TRIGGER_TREE_CONTEXT_MENU)
    });

    assert_eq!(anchor, Point::default(), "the fallback is unchanged");
    let event = capture
        .with_code(menu_codes::CONTEXT_ANCHOR_MISSING)
        .expect("taking the origin fallback must be visible");
    assert_eq!(
        event.level,
        tracing::Level::WARN,
        "the menu still opens, so this is degraded rather than broken"
    );
    assert_eq!(event.field("trigger"), Some(TRIGGER_TREE_CONTEXT_MENU));
}

#[test]
fn test_reported_cursor_anchor_logs_nothing() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::CursorMoved {
            point: Point::new(7.0, 11.0),
        }),
    );
    let capture = Capture::new();
    let anchor = with_capture(&capture, || {
        anchored_cursor_or_origin(&state, TRIGGER_TREE_CONTEXT_MENU)
    });
    assert_eq!(anchor, Point::new(7.0, 11.0));
    assert!(
        capture.codes().is_empty(),
        "a reported cursor must not warn, got {:?}",
        capture.codes()
    );
}

#[test]
fn test_row_pick_with_no_context_menu_is_reported_as_warn() {
    let (mut state, _storage) = fresh_state();
    state.overlay.hamburger_open = false;
    state.overlay.context_menu = None;

    let capture = Capture::new();
    let tasks = with_capture(&capture, || {
        route_context_row(&mut state, &MenuId::new("menu.ghost"), 3)
    });

    assert!(tasks.is_empty(), "behaviour unchanged: nothing is routed");
    let event = capture
        .with_code(menu_codes::ROW_PICK_NO_SURFACE)
        .expect("a pick against a dismissed surface must name itself");
    assert_eq!(
        event.level,
        tracing::Level::WARN,
        "a stale click during the dismiss race is racy, not broken"
    );
    assert_eq!(event.field("trigger"), Some(TRIGGER_ROW_PICKED));
    assert_eq!(event.field("row"), Some("3"));
}

#[test]
fn test_context_row_missing_from_the_routing_table_is_reported_as_error() {
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, vec![file_row("/notes/a.md")]);
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::CursorMoved {
            point: Point::new(20.0, 30.0),
        }),
    );
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ContextMenuOpened {
            path: PathBuf::from("/notes/a.md"),
        }),
    );

    // Force the builder gap: a live card whose routing table cannot answer.
    let mut menu = state.overlay.context_menu.take().expect("the menu opened");
    let root = crate::ui_iced::context_menu::root_id(&menu.target);
    assert!(
        !menu.routes.is_empty(),
        "precondition: a real menu has routes to strip"
    );
    menu.routes.clear();
    state.overlay.context_menu = Some(menu);

    let capture = Capture::new();
    let tasks = with_capture(&capture, || route_context_row(&mut state, &root, 0));

    assert!(tasks.is_empty(), "behaviour unchanged: nothing is routed");
    let event = capture
        .with_code(menu_codes::ROW_INTENT_MISSING)
        .expect("a live row that resolves to no intent must report ERROR");
    assert_eq!(
        event.level,
        tracing::Level::ERROR,
        "the user clicked a live row and nothing happened: a failure"
    );
    assert_eq!(event.field("trigger"), Some(TRIGGER_ROW_PICKED));
    assert_eq!(event.field("row"), Some("0"));
}

#[test]
fn test_key_navigation_with_no_context_menu_is_reported_as_warn() {
    let (mut state, _storage) = fresh_state();
    state.overlay.context_menu = None;

    let capture = Capture::new();
    let tasks = with_capture(&capture, || {
        route_context_key(&mut state, hoarfrost::surface::menu::cascade::MenuKey::Down)
    });

    assert!(tasks.is_empty(), "behaviour unchanged: the key is dropped");
    let event = capture
        .with_code(menu_codes::KEY_NAV_NO_SURFACE)
        .expect("key nav against a dismissed surface must name itself");
    assert_eq!(event.level, tracing::Level::WARN);
    assert_eq!(event.field("trigger"), Some(TRIGGER_KEY));
}

#[test]
fn test_hamburger_activation_that_resolves_to_no_command_is_reported_as_error() {
    let (mut state, _storage) = fresh_state();
    let menu = Menu::new(
        "menu.obs.dead_row",
        vec![Row::action("no_such_command_key", "Dead row")],
    );
    let mut cascade = MenuCascade::new();
    let mut focus = FocusState::new();
    cascade.open(&menu, MenuTreeKind::Fixed, &mut focus);
    let card = menu.id().clone();
    let outcome = cascade.activate_row(&card, 0, &mut focus);
    assert!(
        outcome.activation().is_some(),
        "precondition: the row must actually activate"
    );

    let snapshot = Some(menu.clone());
    let capture = Capture::new();
    let tasks = with_capture(&capture, || {
        dispatch_activation(&mut state, &snapshot, &outcome, TRIGGER_ROW_PICKED)
    });

    assert!(
        tasks.is_empty(),
        "behaviour unchanged: no command is routed"
    );
    let event = capture
        .with_code(menu_codes::ACTIVATION_UNRESOLVED)
        .expect("an activation with no command must report ERROR");
    assert_eq!(event.level, tracing::Level::ERROR);
    assert_eq!(event.field("trigger"), Some(TRIGGER_ROW_PICKED));
    assert_eq!(event.field("row"), Some("0"));
    assert_eq!(event.field("card_snapshot_present"), Some("true"));
}

#[test]
fn test_non_activating_key_logs_no_unresolved_activation() {
    // The companion guard: `dispatch_activation` must not cry wolf when the
    // outcome simply carried no activation.
    let (mut state, _storage) = fresh_state();
    let outcome = CascadeOutcome::noop();
    let capture = Capture::new();
    let tasks = with_capture(&capture, || {
        dispatch_activation(&mut state, &None, &outcome, TRIGGER_KEY)
    });
    assert!(tasks.is_empty());
    assert!(
        capture.codes().is_empty(),
        "a no-op outcome must log nothing, got {:?}",
        capture.codes()
    );
}

#[test]
fn test_hover_while_hamburger_is_closed_is_reported_as_debug() {
    let (mut state, _storage) = fresh_state();
    state.overlay.hamburger_open = false;

    let capture = Capture::new();
    let tasks = with_capture(&capture, || {
        reduce_menu(
            &mut state,
            MenuMessage::RowEntered {
                card: MenuId::new("menu.ghost"),
                row: 0,
            },
        )
    });

    assert!(
        tasks.is_empty(),
        "behaviour unchanged: the hover is ignored"
    );
    assert!(
        capture.has_code_at(menu_codes::HOVER_WHEN_MENU_CLOSED, tracing::Level::DEBUG),
        "expected a DEBUG {} for the ignored hover, got {:?}",
        menu_codes::HOVER_WHEN_MENU_CLOSED,
        capture.codes()
    );
}

#[test]
fn test_submenu_hover_that_opens_nothing_is_reported_as_debug() {
    let root = MenuId::new("aim.obs");
    let child = Menu::new(submenu_id(&root, "child"), vec![Row::action("c1", "C1")]);
    let menu = Menu::new(
        root.clone(),
        vec![
            Row::action("first", "First"),
            Row::submenu("child", "Child", child),
        ],
    );
    let mut cascade = MenuCascade::new();
    let mut focus = FocusState::new();
    cascade.open(&menu, MenuTreeKind::Fixed, &mut focus);

    let capture = Capture::new();
    with_capture(&capture, || {
        // A submenu parent whose branch did not open: logs.
        log_submenu_hover(&cascade, &root, 1, false, TRIGGER_ROW_ENTERED);
        // A plain action row: nothing to report.
        log_submenu_hover(&cascade, &root, 0, false, TRIGGER_ROW_ENTERED);
        // A submenu parent that did switch: nothing to report.
        log_submenu_hover(&cascade, &root, 1, true, TRIGGER_ROW_ENTERED);
    });

    let codes = capture.codes();
    assert_eq!(
        codes,
        vec![menu_codes::SUBMENU_HOVER_NOT_OPENED.to_string()],
        "only the unopened submenu-parent hover may log"
    );
    assert!(capture.has_code_at(menu_codes::SUBMENU_HOVER_NOT_OPENED, tracing::Level::DEBUG));
    let event = capture
        .with_code(menu_codes::SUBMENU_HOVER_NOT_OPENED)
        .expect("recorded above");
    assert_eq!(event.field("row"), Some("1"));
    assert_eq!(event.field("trigger"), Some(TRIGGER_ROW_ENTERED));
}
#[test]
fn test_context_menu_failure_logs_do_not_leak_the_user_path() {
    // Context-menu `MenuId`s are built as `file.<path>` / `dir.<path>`, so a
    // line that prints the card id verbatim ships the user's path out of the
    // app boundary ([NFR-009]). Every context-menu route must identify the
    // failure without it.
    let marker = "PII-CANARY-should-not-appear";
    let path = format!("/Users/{marker}/a.md");
    let (mut state, _storage) = fresh_state();
    seed_rows(&mut state, vec![file_row(&path)]);
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::CursorMoved {
            point: Point::new(1.0, 2.0),
        }),
    );
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ContextMenuOpened {
            path: PathBuf::from(&path),
        }),
    );

    let mut menu = state.overlay.context_menu.take().expect("the menu opened");
    let root = crate::ui_iced::context_menu::root_id(&menu.target);
    assert!(
        root.to_string().contains(marker),
        "precondition: the card id itself carries the user's path"
    );
    menu.routes.clear();
    state.overlay.context_menu = Some(menu);

    let capture = Capture::new();
    with_capture(&capture, || {
        let _ = route_context_row(&mut state, &root, 0);
        state.overlay.context_menu = None;
        let _ = route_context_row(&mut state, &root, 1);
        let _ = route_context_key(&mut state, MenuKey::Down);
    });

    let rendered = capture
        .events()
        .iter()
        .map(|event| format!("{} {:?}", event.message, event.fields))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        capture.codes().len() >= 2,
        "the routes under test must actually have fired, got {:?}",
        capture.codes()
    );
    assert!(
        !rendered.contains(marker),
        "no context-menu failure route may print the user's path, got:\n{rendered}"
    );
}

// ---------------------------------------------------------------------------
// `Message::Movable` — the Band-1 utility-card pointer lane
// ---------------------------------------------------------------------------
//
// `reduce_movable` owns no drag arithmetic: it picks the host from the
// message, pairs a press with the last cursor the view reported, and hands the
// frame to `MovableHost::on_pointer`. What these tests pin is exactly that
// wiring — which host a gesture drives, that a press is positioned by the move
// lane, and that the only way out of a card is the deferred `UserCommand`.

use hoarfrost::geometry::clamp::ResizeHandle;
use hoarfrost::surface::zorder::SurfaceId;

/// A viewport large enough that a utility card has slack on every side, so a
/// drag or resize is measured against the gesture and not against the clamp.
const ROOMY_VIEWPORT: Size = Size::new(2400.0, 1800.0);

/// Opens the Background Operations Log and syncs its movable host.
fn open_logs_card(state: &mut AppState) {
    if let Ok(mut manager) = state.app.orchestrator.background_manager.lock() {
        manager.set_visible(true);
    }
    state.rebuild_view_models();
    assert!(
        state.overlay.logs_movable.is_some(),
        "the fixture must open the log card's host"
    );
}

/// Opens the Agent Debug Inspector and syncs its movable host.
fn open_debug_card(state: &mut AppState) {
    state.app.orchestrator.agent_panel_state.show_debug_window = true;
    state.rebuild_view_models();
    assert!(
        state.overlay.debug_movable.is_some(),
        "the fixture must open the debug card's host"
    );
}

/// The log card's own host, for a test that has just opened it.
fn logs_host(state: &AppState) -> &hoarfrost::surface::movable::MovableHost {
    state
        .overlay
        .logs_movable
        .as_ref()
        .expect("the log card is open")
}

/// The agent-debug card's own host, for a test that has just opened it.
fn debug_host(state: &AppState) -> &hoarfrost::surface::movable::MovableHost {
    state
        .overlay
        .debug_movable
        .as_ref()
        .expect("the inspector card is open")
}

/// One frame of the pointer lane.
fn pointer(state: &mut AppState, message: MovableMessage) -> Task<Message> {
    update(state, Message::Movable(message))
}

/// Reports a pointer position the way the root mouse area does.
///
/// [`reduce_movable`] positions a press from the overlay's own `cursor` field
/// — `mouse_area::on_press` carries no point in iced 0.14 — and this lane is
/// one of the two writers of that field. The other is the card's own
/// `MovableMessage::Moved`, which is the one that matters over the card: the
/// root area goes silent there because iced levitates the cursor past layers
/// below one that claims a mouse interaction.
fn report_pointer(state: &mut AppState, at: Point) {
    let _ = update(
        state,
        Message::Layout(LayoutMessage::CursorMoved { point: at }),
    );
}

#[test]
fn test_a_movable_event_for_a_card_with_no_host_is_a_no_op() {
    let (mut state, _storage) = fresh_state();
    assert!(
        state.overlay.logs_movable.is_none(),
        "a booted app shows no utility card"
    );

    let baseline = pointer(
        &mut state,
        MovableMessage::Released {
            card: MovableCard::Logs,
        },
    )
    .units();
    let probe = pointer(
        &mut state,
        MovableMessage::TitlePressed {
            card: MovableCard::Logs,
        },
    )
    .units();

    assert_eq!(
        probe, baseline,
        "a gesture for a card that is not open must schedule nothing extra"
    );
    assert!(
        state.overlay.logs_movable.is_none(),
        "and it must not conjure a host for a hidden card"
    );
}

#[test]
fn test_a_move_without_a_press_only_records_the_cursor() {
    let (mut state, _storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_logs_card(&mut state);
    let before = logs_host(&state).card();
    let inside = Point::new(before.x + 400.0, before.y + 300.0);

    report_pointer(&mut state, inside);
    // A bare move reduces in place: it schedules nothing.
    let _ = pointer(
        &mut state,
        MovableMessage::Moved {
            card: MovableCard::Logs,
            at: inside,
        },
    );

    assert_eq!(
        logs_host(&state).card(),
        before,
        "a bare move inside the card moves nothing: it only feeds the press lane"
    );
    assert!(
        !logs_host(&state).is_dragging(),
        "a move alone must not arm a gesture"
    );
}

#[test]
fn test_a_press_outside_the_card_never_reaches_the_host() {
    // The band's own hit-test is the gate (`UIF-MOV-003`): a press the registry
    // routes to the workspace must not start a drag even though the message is
    // addressed to the card.
    let (mut state, _storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_logs_card(&mut state);
    let before = logs_host(&state).card();

    report_pointer(&mut state, Point::new(5.0, 5.0));
    // A press the routing refuses reduces in place: it schedules nothing.
    let _ = pointer(
        &mut state,
        MovableMessage::TitlePressed {
            card: MovableCard::Logs,
        },
    );

    assert!(
        !logs_host(&state).is_dragging(),
        "a title press the registry routes away must not arm a drag"
    );
    assert_eq!(
        logs_host(&state).card(),
        before,
        "and it must not move the card it was addressed to"
    );
}

#[test]
fn test_a_title_bar_drag_moves_the_log_card() {
    let (mut state, _storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_logs_card(&mut state);
    let before = logs_host(&state).card();
    // The host owns the anatomy, so the fixture asks it where the draggable
    // part of the title bar is instead of guessing a pixel height.
    let bar = logs_host(&state).title_bar();
    let grab = Point::new(bar.x + 40.0, bar.y + bar.height / 2.0);

    report_pointer(&mut state, grab);
    // The press arms the drag in place; the gesture is state, not a task.
    let _ = pointer(
        &mut state,
        MovableMessage::TitlePressed {
            card: MovableCard::Logs,
        },
    );
    assert!(
        logs_host(&state).is_dragging(),
        "a title-bar press must arm the drag"
    );

    report_pointer(&mut state, Point::new(grab.x + 100.0, grab.y + 80.0));
    // Each move reduces in place: the card follows the pointer, nothing is scheduled.
    let _ = pointer(
        &mut state,
        MovableMessage::Moved {
            card: MovableCard::Logs,
            at: Point::new(grab.x + 100.0, grab.y + 80.0),
        },
    );
    let mid_drag = logs_host(&state).card();
    assert!(
        mid_drag.x > before.x && mid_drag.y > before.y,
        "the card must follow the pointer while the gesture holds, {before:?} -> {mid_drag:?}"
    );

    // The release settles the drag in place; the geometry is already applied.
    let _ = pointer(
        &mut state,
        MovableMessage::Released {
            card: MovableCard::Logs,
        },
    );

    let after = logs_host(&state).card();
    assert!(
        after.x > before.x && after.y > before.y,
        "dragging the title bar down-right must move the card there, {before:?} -> {after:?}"
    );
    assert_eq!(
        after.size(),
        before.size(),
        "a title-bar drag moves the card, it does not resize it"
    );
    assert!(
        !logs_host(&state).is_dragging() && !logs_host(&state).is_capturing(),
        "the release must end the gesture and drop the pointer capture"
    );
}

#[test]
fn test_a_grip_drag_resizes_the_card_on_its_named_edge() {
    let (mut state, _storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_logs_card(&mut state);
    let before = logs_host(&state).card();
    // Asked of the host, so the point is provably on the grip band rather than
    // a guessed offset from the card's (exclusive) right edge.
    let grip_band = logs_host(&state)
        .resize_grip(ResizeHandle::Right)
        .expect("the right edge exposes a resize grip");
    let grip = Point::new(grip_band.x + 1.0, grip_band.y + grip_band.height / 2.0);

    report_pointer(&mut state, grip);
    // The grip press arms the resize in place; nothing is scheduled.
    let _ = pointer(
        &mut state,
        MovableMessage::GripPressed {
            card: MovableCard::Logs,
            handle: ResizeHandle::Right,
        },
    );
    assert_eq!(
        logs_host(&state).resizing_handle(),
        Some(ResizeHandle::Right),
        "the grip press must arm exactly the edge the message names"
    );

    report_pointer(&mut state, Point::new(grip.x + 80.0, grip.y));
    // Each move reduces in place: the card resizes, nothing is scheduled.
    let _ = pointer(
        &mut state,
        MovableMessage::Moved {
            card: MovableCard::Logs,
            at: Point::new(grip.x + 80.0, grip.y),
        },
    );
    // The release settles the resize in place.
    let _ = pointer(
        &mut state,
        MovableMessage::Released {
            card: MovableCard::Logs,
        },
    );

    let after = logs_host(&state).card();
    assert!(
        after.width > before.width,
        "dragging the right grip outward must widen the card, {before:?} -> {after:?}"
    );
    assert_eq!(
        after.height, before.height,
        "the right grip moves the right edge only"
    );
    assert_eq!(after.x, before.x, "the left edge must stay put");
    assert!(
        logs_host(&state).resizing_handle().is_none(),
        "the release must clear the armed grip"
    );
}

#[test]
fn test_a_body_press_moves_nothing_and_arms_no_gesture() {
    let (mut state, _storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_logs_card(&mut state);
    let before = logs_host(&state).card();
    let body = logs_host(&state).content_viewport();
    report_pointer(
        &mut state,
        Point::new(body.x + body.width / 2.0, body.y + body.height / 2.0),
    );

    let task = pointer(
        &mut state,
        MovableMessage::BodyPressed {
            card: MovableCard::Logs,
        },
    );

    assert_eq!(task.units(), 0, "a body press is fully reduced in place");
    assert_eq!(
        logs_host(&state).card(),
        before,
        "UIF-MOV-003 click-promotion must not move the card it promotes"
    );
    assert!(
        !logs_host(&state).is_dragging(),
        "a body press claimed by no control is not a drag"
    );
}

// ─────────────────── the ◢ gesture, driven through the real view ───────────────────
//
// Tier 2 on purpose. The defect was that the footer *painted* its grip
// somewhere the host would not accept a press, which only shows up once the
// shell's own layout is what is under the pointer: a reducer-level test can
// name any coordinate it likes and passes either way.

/// A pointer-move event at `at`.
fn mouse_move(at: Point) -> iced::Event {
    iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: at })
}

/// A left-button press at wherever the pointer currently is.
fn mouse_press() -> iced::Event {
    iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left))
}

/// A left-button release at wherever the pointer currently is.
fn mouse_release() -> iced::Event {
    iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
        iced::mouse::Button::Left,
    ))
}

/// One frame of the **real** [`view`](crate::ui_iced::view::view), driven by
/// real iced events, with every message the frame produced fed back through
/// [`update`].
///
/// A fresh simulator per batch: the gesture-capture lane is mounted only while
/// a host holds the pointer, so the tree the next batch meets is not the tree
/// the previous one saw.
fn drive_real_frame(
    state: &mut AppState,
    at: Point,
    events: impl IntoIterator<Item = iced::Event>,
) -> Vec<Message> {
    let messages = {
        let mut ui = iced_test::Simulator::with_size(
            iced_test::core::Settings::default(),
            state.viewport,
            crate::ui_iced::view::view(state),
        );
        ui.point_at(at);
        let _ = ui.simulate(events);
        ui.into_messages().collect::<Vec<_>>()
    };
    for message in messages.clone() {
        let _ = update(state, message);
    }
    messages
}

/// The centre of the ◢ the shell actually paints, measured out of a real frame
/// — the pixel the user aims at, not the one a constant implies.
fn painted_grip_centre(state: &AppState) -> Point {
    let mut ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        state.viewport,
        crate::ui_iced::view::view(state),
    );
    ui.find(
        |candidate: iced_test::selector::Candidate<'_>| match candidate {
            iced_test::selector::Candidate::Text {
                content, bounds, ..
            } if content == crate::ui::strings::ICON_RESIZE_GRIP => Some(bounds.center()),
            _ => None,
        },
    )
    .expect("the mounted card paints the ◢ resize grip")
}

/// How far the shared grip gesture drags the handle outward.
const GRIP_DRAG: (f32, f32) = (120.0, 90.0);

/// Presses the painted grip of `card`, drags it outward and releases, all
/// through the real view, and returns the rectangle before the press and the
/// one the release settled on.
///
/// The assertions along the way are the diagnosis, not decoration: each one
/// fails at the exact link in the chain that broke — paint, routing, the
/// host's zone, then the geometry itself.
fn resize_card_by_its_painted_grip(
    state: &mut AppState,
    card: MovableCard,
) -> (Rectangle, Rectangle) {
    let before = movable_host(state, card).card();
    let grab = painted_grip_centre(state);

    assert!(
        movable_host(state, card)
            .resize_grip(ResizeHandle::BottomRight)
            .expect("the bottom-right handle has a grip")
            .contains(grab),
        "{card:?}: the ◢ painted at {grab:?} must sit inside the rectangle the host \
         hit-tests — a press on the visible handle has to be a press the host accepts"
    );

    let pressed = drive_real_frame(state, grab, [mouse_move(grab), mouse_press()]);
    assert!(
        pressed.iter().any(|message| matches!(
            message,
            Message::Movable(MovableMessage::GripPressed {
                card: kind,
                handle: ResizeHandle::BottomRight,
            }) if *kind == card
        )),
        "{card:?}: pressing the painted grip must report a bottom-right grip press, got {pressed:?}"
    );
    assert_eq!(
        movable_host(state, card).resizing_handle(),
        Some(ResizeHandle::BottomRight),
        "{card:?}: a press on the painted grip must arm the resize on that handle"
    );

    let grown = Point::new(grab.x + GRIP_DRAG.0, grab.y + GRIP_DRAG.1);
    let _ = drive_real_frame(state, grown, [mouse_move(grown)]);
    let mid_drag = movable_host(state, card).card();
    assert!(
        mid_drag.width > before.width && mid_drag.height > before.height,
        "{card:?}: dragging the grip outward must grow the card, {before:?} -> {mid_drag:?}"
    );

    let _ = drive_real_frame(state, grown, [mouse_release()]);
    (before, movable_host(state, card).card())
}

/// Defect: the footer's ◢ did nothing. The Background Operations Log now
/// grows from the handle the user can see, and the release persists it.
#[test]
fn test_the_log_cards_painted_grip_resizes_it_and_the_release_persists() {
    let (mut state, storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_logs_card(&mut state);

    let (before, after) = resize_card_by_its_painted_grip(&mut state, MovableCard::Logs);

    assert_eq!(
        after.size(),
        Size::new(before.width + GRIP_DRAG.0, before.height + GRIP_DRAG.1),
        "the card must follow the pointer exactly, {before:?} -> {after:?}"
    );
    assert!(
        !logs_host(&state).is_capturing() && !logs_host(&state).is_dragging(),
        "the release must end the gesture and drop the pointer capture"
    );

    let key = logs_host(&state).storage_key();
    assert_eq!(
        state
            .app
            .persisted_ui_state
            .overlay_geometry
            .get(&key)
            .map(String::as_str),
        Some(logs_host(&state).geometry().encode().as_str()),
        "the settled geometry must be remembered under the card's own key"
    );
    assert!(
        storage.saved_json().is_some(),
        "and settling must write through the injected storage handler, not just the model"
    );
}

/// The same gesture on the second card, so the shared shell is proven shared
/// and not fixed for one caller only.
#[test]
fn test_the_debug_inspectors_painted_grip_resizes_it_and_the_release_persists() {
    let (mut state, storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_debug_card(&mut state);

    let (before, after) = resize_card_by_its_painted_grip(&mut state, MovableCard::AgentDebug);

    assert_eq!(
        after.size(),
        Size::new(before.width + GRIP_DRAG.0, before.height + GRIP_DRAG.1),
        "the card must follow the pointer exactly, {before:?} -> {after:?}"
    );
    assert!(
        !debug_host(&state).is_capturing(),
        "the release must drop the pointer capture"
    );

    let key = debug_host(&state).storage_key();
    assert_eq!(
        state
            .app
            .persisted_ui_state
            .overlay_geometry
            .get(&key)
            .map(String::as_str),
        Some(debug_host(&state).geometry().encode().as_str()),
        "the settled geometry must be remembered under the card's own key"
    );
    assert!(
        storage.saved_json().is_some(),
        "and settling must write through the injected storage handler"
    );
}

/// A `Moved` on its own has to leave the *next* press positioned correctly,
/// because `mouse_area::on_press` carries no coordinate and the base-layer
/// cursor goes silent over the card (iced levitates the cursor past layers
/// below one that claims an interaction). This is the reducer half of the fix.
#[test]
fn test_a_reported_move_positions_the_press_that_follows_it() {
    let (mut state, _storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_logs_card(&mut state);
    // Deliberately wrong: if the reducer still read the stored cursor, the
    // press would land here instead of where the card's own lane reported.
    report_pointer(&mut state, Point::new(5.0, 5.0));

    let grip = logs_host(&state)
        .resize_grip(ResizeHandle::BottomRight)
        .expect("the bottom-right handle has a grip");
    let at = grip.center();

    let _ = pointer(
        &mut state,
        MovableMessage::Moved {
            card: MovableCard::Logs,
            at,
        },
    );
    let _ = pointer(
        &mut state,
        MovableMessage::GripPressed {
            card: MovableCard::Logs,
            handle: ResizeHandle::BottomRight,
        },
    );

    assert_eq!(
        logs_host(&state).resizing_handle(),
        Some(ResizeHandle::BottomRight),
        "the press must be positioned from the move the card itself reported"
    );
}

/// The host of `card`, so one gesture helper can drive either card.
fn movable_host(state: &AppState, card: MovableCard) -> &hoarfrost::surface::movable::MovableHost {
    match card {
        MovableCard::Logs => logs_host(state),
        MovableCard::AgentDebug => debug_host(state),
    }
}

/// The other utility card, for the isolation assertions.
fn other_card(card: MovableCard) -> MovableCard {
    match card {
        MovableCard::Logs => MovableCard::AgentDebug,
        MovableCard::AgentDebug => MovableCard::Logs,
    }
}

/// The card the registry itself says owns `at`.
///
/// Routing is the registry's decision and not the host's (`UIF-MOV-003`: the
/// card owns its inside and nothing outside it), so a gesture test that
/// addresses a card the registry handed to someone else is simply refused.
/// Asking keeps the test honest about the real stacking order instead of
/// hard-coding a guess about it.
fn card_owning(state: &AppState, at: Point) -> Option<MovableCard> {
    let id = state
        .overlay
        .surfaces
        .route_pointer(at)
        .target()
        .surface_id()
        .cloned()?;
    if id == SurfaceId::new(crate::ui_iced::app::SURFACE_ID_LOGS) {
        Some(MovableCard::Logs)
    } else if id == SurfaceId::new(crate::ui_iced::app::SURFACE_ID_AGENT_DEBUG) {
        Some(MovableCard::AgentDebug)
    } else {
        None
    }
}

/// The centre of `card`'s own rectangle — a point that lies inside it.
fn card_centre(state: &AppState, card: MovableCard) -> Point {
    let rect = movable_host(state, card).card();
    Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

/// A point on `card`'s own title bar, far enough from its left edge to be a
/// drag handle and not a control.
fn title_grab(state: &AppState, card: MovableCard) -> Point {
    let bar = movable_host(state, card).title_bar();
    Point::new(bar.x + 40.0, bar.y + bar.height / 2.0)
}

/// Drag `card` by its own title bar through the two lanes the live view uses:
/// the cursor report first, then the press, move and release.
fn drag_title(state: &mut AppState, card: MovableCard, dx: f32, dy: f32) {
    let grab = title_grab(state, card);
    report_pointer(state, grab);
    let _ = update(
        state,
        Message::Movable(MovableMessage::TitlePressed { card }),
    );
    let to = Point::new(grab.x + dx, grab.y + dy);
    report_pointer(state, to);
    let _ = update(
        state,
        Message::Movable(MovableMessage::Moved { card, at: to }),
    );
    let _ = update(state, Message::Movable(MovableMessage::Released { card }));
}

/// Opens both utility cards with the log card **on top** of the inspector.
///
/// Both cards default to the same rectangle, and within a z-band the surface
/// registered last is the topmost one — a host registers when its card is
/// first opened. Opening the inspector first therefore leaves the log card
/// topmost, which is the only arrangement in which a press on the log card's
/// own anatomy is routed to it while both cards are mounted.
fn open_both_cards_logs_on_top(state: &mut AppState) {
    open_debug_card(state);
    open_logs_card(state);
    assert_eq!(
        logs_host(state).card(),
        debug_host(state).card(),
        "precondition: both cards default to the same rectangle, so they overlap completely"
    );
}

/// Two utility cards opened on a fresh viewport default to the *same*
/// rectangle, so the registry — not the reducer — decides which one a press
/// belongs to. The test therefore drives the card the registry itself names,
/// and asserts the card it did not address stayed exactly where it was.
#[test]
fn test_a_gesture_on_one_card_never_moves_the_other() {
    let (mut state, _storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_both_cards_logs_on_top(&mut state);

    let owner = card_owning(&state, card_centre(&state, MovableCard::Logs))
        .expect("both utility cards are registered over the overlap");
    let hidden = other_card(owner);
    let owner_before = movable_host(&state, owner).card();
    let hidden_before = movable_host(&state, hidden).card();

    drag_title(&mut state, owner, 500.0, 400.0);

    let owner_after = movable_host(&state, owner).card();
    assert!(
        owner_after.x > owner_before.x && owner_after.y > owner_before.y,
        "the addressed card must follow its own gesture, \
         {owner_before:?} -> {owner_after:?}"
    );
    assert_eq!(
        movable_host(&state, hidden).card(),
        hidden_before,
        "the reducer picks the host from `card_kind()` alone: a gesture on one \
         card must never drive the other"
    );
}

/// **DEFECT — the routing index drifts after a gesture.**
///
/// A `MovableHost` re-registers its rectangle with the [`SurfaceRegistry`]
/// whenever its geometry settles: on open, on `set_viewport`, on `reopen`, and
/// now also at the end of a drag or a resize (`sync_region`). The index therefore
/// always mirrors `host.card()`.
///
/// The user-visible consequence of the fix: a card that has been dragged away
/// releases the area it vacated, so a card underneath it becomes reachable
/// again. (Before the fix the index kept the **pre-drag** rectangle, the vacated
/// area kept pointing at the card that had moved, and the card beneath was
/// ungrabbable for the rest of the session.)
#[test]
fn a_dragged_card_releases_the_ground_it_vacated() {
    let (mut state, _storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_logs_card(&mut state);
    open_debug_card(&mut state);
    assert_eq!(
        card_owning(&state, card_centre(&state, MovableCard::Logs)),
        Some(MovableCard::AgentDebug),
        "precondition: the inspector was registered last, so it owns the overlap"
    );
    let vacated = title_grab(&state, MovableCard::Logs);
    let debug_before = debug_host(&state).card();

    drag_title(&mut state, MovableCard::AgentDebug, 500.0, 400.0);

    assert!(
        debug_host(&state).card().x > debug_before.x,
        "precondition: the inspector must actually have moved away"
    );
    assert_eq!(
        card_owning(&state, vacated),
        Some(MovableCard::Logs),
        "the inspector has left this area and the index followed it, so the log \
         card underneath now owns the ground it vacated"
    );
    report_pointer(&mut state, vacated);
    let _ = update(
        &mut state,
        Message::Movable(MovableMessage::TitlePressed {
            card: MovableCard::Logs,
        }),
    );
    assert!(
        logs_host(&state).is_dragging(),
        "because the index routes this press to the card that actually owns it, \
         the log card underneath can be grabbed"
    );
}

/// A `Close ×` is only honoured where the registry routes the press to that
/// card, so this fixture stacks the log card on top of the inspector.
#[test]
fn test_a_close_request_defers_the_log_toggle_instead_of_closing_the_card() {
    let (mut state, _storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_both_cards_logs_on_top(&mut state);
    let debug_before = debug_host(&state).card();
    // The `Close x` only fires where the host's own anatomy puts the action
    // cluster: anywhere else in the title bar the same message would be read
    // as the start of a drag and the card would stay open.
    let actions = logs_host(&state).trailing_actions();
    let close_at = Point::new(actions.x + 5.0, actions.y + 5.0);
    assert_eq!(
        card_owning(&state, close_at),
        Some(MovableCard::Logs),
        "precondition: the close press must be routed to the log card, or the \
         host refuses it as another surface's point"
    );
    report_pointer(&mut state, close_at);

    let baseline = pointer(
        &mut state,
        MovableMessage::Released {
            card: MovableCard::Logs,
        },
    )
    .units();
    let task = pointer(
        &mut state,
        MovableMessage::CloseRequested {
            card: MovableCard::Logs,
        },
    );

    assert_eq!(
        task.units(),
        baseline + 1,
        "the close must schedule exactly one deferred command, not reduce in place"
    );
    assert!(
        state.overlay.logs_movable.is_some(),
        "the card stays mounted until the command lands, so the menu entry and the \
         title-bar close share one path out"
    );

    // Feeding the deferred message back is exactly what the runtime does with
    // the returned task.
    let _ = update(
        &mut state,
        Message::Command(UserCommand::ToggleBackgroundLogs(false)),
    );
    assert!(
        state.overlay.logs_movable.is_none(),
        "the toggle command must drop the host on the next rebuild"
    );
    assert_eq!(
        debug_host(&state).card(),
        debug_before,
        "closing the log card must leave the inspector's host where it was"
    );
}

#[test]
fn test_a_close_request_defers_the_debug_toggle_for_the_debug_card() {
    let (mut state, _storage) = fresh_state();
    state.viewport = ROOMY_VIEWPORT;
    open_debug_card(&mut state);
    let actions = debug_host(&state).trailing_actions();
    report_pointer(&mut state, Point::new(actions.x + 5.0, actions.y + 5.0));

    let task = pointer(
        &mut state,
        MovableMessage::CloseRequested {
            card: MovableCard::AgentDebug,
        },
    );
    assert!(
        task.units() >= 1,
        "the debug close must schedule its own deferred command"
    );
    assert!(
        state.overlay.debug_movable.is_some(),
        "the debug card stays mounted until its command lands"
    );

    let _ = update(
        &mut state,
        Message::Command(UserCommand::ToggleDebugWindow(false)),
    );
    assert!(
        state.overlay.debug_movable.is_none(),
        "the debug toggle must drop the debug host"
    );
    assert!(
        state.overlay.logs_movable.is_none(),
        "a card that was never opened must not be conjured by the other card's close"
    );
}
// ───────────────────────── tooltip hover / focus arms ─────────────────────────
//
// `UIF-ATOM-007`: each tooltip-bearing control owns a `HoverController`, and
// the reducer is the only writer of `active_tooltip`. The arms below are pure
// state transitions, so every assertion is timing-independent even though the
// reducer stamps its own clock internally.

#[test]
fn test_tooltip_hover_enter_activates_the_entered_control() {
    let (mut state, _storage) = fresh_state();
    assert_eq!(
        state.overlay.tooltip.active_tooltip, None,
        "a fresh frame shows no tooltip"
    );

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverEnter {
            id: TooltipId::SearchTrigger,
            tooltip_text: None,
        }),
    );
    assert_eq!(
        state.overlay.tooltip.active_tooltip,
        Some(TooltipId::SearchTrigger),
        "hovering the search trigger must make it the active tooltip"
    );

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverEnter {
            id: TooltipId::SearchClear,
            tooltip_text: None,
        }),
    );
    assert_eq!(
        state.overlay.tooltip.active_tooltip,
        Some(TooltipId::SearchClear),
        "hovering a second control moves the active tooltip instead of stacking"
    );
}

/// The tools-error tooltip carries text that only the view knows, so it rides
/// in on the enter message — and an enter without text must not blank it.
#[test]
fn test_tooltip_hover_enter_stores_tools_error_text_only_when_supplied() {
    let (mut state, _storage) = fresh_state();

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverEnter {
            id: TooltipId::ToolsError,
            tooltip_text: Some("MCP server unreachable".to_string()),
        }),
    );
    assert_eq!(
        state.overlay.tooltip.active_tooltip,
        Some(TooltipId::ToolsError),
        "the error marker is the active tooltip while hovered"
    );
    assert_eq!(
        state.overlay.tooltip.tools_error_tooltip.as_deref(),
        Some("MCP server unreachable"),
        "the error text must be stored so the overlay can render it"
    );

    state.overlay.tooltip.active_tooltip = None;
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverEnter {
            id: TooltipId::ToolsError,
            tooltip_text: None,
        }),
    );
    assert_eq!(
        state.overlay.tooltip.tools_error_tooltip.as_deref(),
        Some("MCP server unreachable"),
        "an enter without text keeps the text already on screen"
    );
}

#[test]
fn test_tooltip_hover_exit_clears_only_the_active_control() {
    let (mut state, _storage) = fresh_state();

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverEnter {
            id: TooltipId::SearchTrigger,
            tooltip_text: None,
        }),
    );
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverExit {
            id: TooltipId::SearchTrigger,
        }),
    );
    assert_eq!(
        state.overlay.tooltip.active_tooltip, None,
        "leaving the hovered control hides its tooltip"
    );

    // A stale exit for a *different* control must not hide what is showing.
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverEnter {
            id: TooltipId::SearchClear,
            tooltip_text: None,
        }),
    );
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverExit {
            id: TooltipId::SearchTrigger,
        }),
    );
    assert_eq!(
        state.overlay.tooltip.active_tooltip,
        Some(TooltipId::SearchClear),
        "an exit for a control that is not active must leave the visible tooltip alone"
    );
}

/// Leaving the tools-error marker drops both its text and its anchor, so a
/// re-entry cannot render the previous marker's message at the old position.
#[test]
fn test_tooltip_hover_exit_of_the_tools_error_drops_its_text_and_anchor() {
    let (mut state, _storage) = fresh_state();

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverEnter {
            id: TooltipId::ToolsError,
            tooltip_text: Some("row failed".to_string()),
        }),
    );
    assert_eq!(
        state.overlay.tooltip.tools_error_tooltip.as_deref(),
        Some("row failed")
    );

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverExit {
            id: TooltipId::ToolsError,
        }),
    );
    assert_eq!(
        state.overlay.tooltip.active_tooltip, None,
        "the error marker's tooltip is hidden on exit"
    );
    assert_eq!(
        state.overlay.tooltip.tools_error_tooltip, None,
        "the error text must not outlive the marker it belongs to"
    );
    assert_eq!(
        state.overlay.tooltip.tools_error_anchor, None,
        "the anchor must not outlive the marker it points at"
    );
}

/// Keyboard focus drives the same active-tooltip state as the pointer, so a
/// keyboard-only user sees the same help text.
#[test]
fn test_tooltip_focus_enter_and_exit_mirror_the_hover_behaviour() {
    let (mut state, _storage) = fresh_state();

    for (id, other) in [
        (TooltipId::SearchTrigger, TooltipId::SearchClear),
        (TooltipId::SearchClear, TooltipId::SearchTrigger),
    ] {
        let _ = update(
            &mut state,
            Message::Layout(LayoutMessage::TooltipFocusEnter {
                id,
                tooltip_text: None,
            }),
        );
        assert_eq!(
            state.overlay.tooltip.active_tooltip,
            Some(id),
            "focusing {id:?} must activate its tooltip"
        );

        // Focus loss for another control leaves the focused one visible.
        let _ = update(
            &mut state,
            Message::Layout(LayoutMessage::TooltipFocusExit { id: other }),
        );
        assert_eq!(
            state.overlay.tooltip.active_tooltip,
            Some(id),
            "a focus exit for {other:?} must not hide the {id:?} tooltip"
        );

        let _ = update(
            &mut state,
            Message::Layout(LayoutMessage::TooltipFocusExit { id }),
        );
        assert_eq!(
            state.overlay.tooltip.active_tooltip, None,
            "losing focus of {id:?} hides its tooltip"
        );
    }
}

#[test]
fn test_tooltip_focus_enter_stores_the_tools_error_text() {
    let (mut state, _storage) = fresh_state();

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipFocusEnter {
            id: TooltipId::ToolsError,
            tooltip_text: Some("auth token expired".to_string()),
        }),
    );
    assert_eq!(
        state.overlay.tooltip.active_tooltip,
        Some(TooltipId::ToolsError),
        "focusing the error marker activates it"
    );
    assert_eq!(
        state.overlay.tooltip.tools_error_tooltip.as_deref(),
        Some("auth token expired"),
        "the keyboard path must carry the same text as the pointer path"
    );

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipFocusExit {
            id: TooltipId::ToolsError,
        }),
    );
    assert_eq!(
        state.overlay.tooltip.tools_error_tooltip, None,
        "the focus exit clears the text just like the pointer exit"
    );
}

// ───────────────────────── menu / inbound arms ─────────────────────────

/// An ignored menu interaction is the framework's "nothing happened" signal:
/// the reducer must neither schedule work nor publish an intent ([FMD-068]).
#[test]
fn test_menu_interaction_ignored_schedules_nothing() {
    let (mut state, _storage) = fresh_state();
    let spy = command_spy(&state);

    let task = update(&mut state, Message::Menu(MenuMessage::InteractionIgnored));

    assert_eq!(
        task.units(),
        0,
        "an ignored interaction must schedule no command"
    );
    assert!(
        drained(&spy).is_empty(),
        "an ignored interaction must publish no user command"
    );
}

/// A coalesced burst of file changes applies every event and drains the
/// workspace once, so a storm costs one tree rebuild ([FMD-066]).
#[test]
fn test_inbound_file_changed_batch_applies_every_event() {
    let (mut state, _storage) = fresh_state();
    // Populate the tree cache first so the frame tail's re-derivation is
    // observable (the same setup `test_config_arrival_projects_onto_the_
    // orchestrator_and_the_agent` uses).
    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );
    let before = state
        .app
        .cached_tree_rows
        .clone()
        .expect("the frame tail populated the tree cache");
    let indexed_before = state.app.workspace_tree_cache.indexed_file_count;
    state.app.orchestrator.selection.tree_dirty = false;
    let first = PathBuf::from("/workspace/first.md");
    let second = PathBuf::from("/workspace/second.md");

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::FileChangedBatch(vec![
            crate::bus::events::FileChanged::discovered_one(first.clone()),
            crate::bus::events::FileChanged::discovered_one(second.clone()),
        ])),
    );

    assert!(
        state.app.orchestrator.workspace.all_files.contains(&first),
        "the first discovered file of the burst must be tracked"
    );
    assert!(
        state.app.orchestrator.workspace.all_files.contains(&second),
        "the second discovered file of the burst must be tracked too"
    );
    // The burst marks the tree dirty and `finish_frame` re-derives the rows
    // inside the SAME reduction, so the whole burst costs one rebuild. The
    // observable end state is therefore a NEW cache with the flag already
    // consumed — `tree_dirty` is an internal transition the view never sees
    // (compare `test_a_dirty_tree_is_re_derived_rather_than_served_from_the_stale_cache`).
    let after = state
        .app
        .cached_tree_rows
        .clone()
        .expect("the frame tail re-derived the tree cache");
    assert!(
        !Arc::ptr_eq(&before, &after),
        "the burst must invalidate the flattened tree rows"
    );
    assert!(
        !state.app.orchestrator.selection.tree_dirty,
        "the frame tail must consume the dirty flag the burst set"
    );
    assert_eq!(
        state.app.workspace_tree_cache.indexed_file_count,
        state.app.orchestrator.workspace.all_files.len(),
        "the tree cache must have caught up with the workspace in that one pass"
    );
    assert_eq!(
        state.app.workspace_tree_cache.indexed_file_count,
        indexed_before + 2,
        "one rebuild must index both discovered files of the burst"
    );
}

/// Directory bursts behave the same way, for both the single and the batched
/// arm.
#[test]
fn test_inbound_directory_changed_arms_apply_every_event() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );
    let before = state
        .app
        .cached_tree_rows
        .clone()
        .expect("the frame tail populated the tree cache");
    state.app.orchestrator.selection.tree_dirty = false;
    let single = PathBuf::from("/workspace/single-dir");
    let first = PathBuf::from("/workspace/batch-dir-a");
    let second = PathBuf::from("/workspace/batch-dir-b");

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::DirectoryChanged(
            crate::bus::events::DirectoryChanged {
                path: single.clone(),
                kind: crate::bus::events::DirectoryChangedKind::Added,
            },
        )),
    );
    assert!(
        state.app.orchestrator.workspace.all_dirs.contains(&single),
        "a lone directory change must be projected into the workspace"
    );
    let after_single = state
        .app
        .cached_tree_rows
        .clone()
        .expect("the frame tail re-derived the tree cache");
    assert!(
        !Arc::ptr_eq(&before, &after_single),
        "a lone directory change must invalidate the flattened tree rows"
    );
    assert!(
        !state.app.orchestrator.selection.tree_dirty,
        "the frame tail must consume the dirty flag the directory arm set"
    );

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::DirectoryChangedBatch(vec![
            crate::bus::events::DirectoryChanged {
                path: first.clone(),
                kind: crate::bus::events::DirectoryChangedKind::Added,
            },
            crate::bus::events::DirectoryChanged {
                path: second.clone(),
                kind: crate::bus::events::DirectoryChangedKind::Added,
            },
        ])),
    );

    assert!(
        state.app.orchestrator.workspace.all_dirs.contains(&first),
        "the first directory of the burst must be projected"
    );
    assert!(
        state.app.orchestrator.workspace.all_dirs.contains(&second),
        "the second directory of the burst must be projected"
    );
    // Same frame-tail contract as the file batch: the burst marks the tree
    // dirty and `finish_frame` re-derives the rows in the same reduction, so
    // what is observable afterwards is a NEW cache and a cleared flag.
    let after_batch = state
        .app
        .cached_tree_rows
        .clone()
        .expect("the frame tail re-derived the tree cache");
    assert!(
        !Arc::ptr_eq(&after_single, &after_batch),
        "a burst of directory changes must invalidate the flattened tree rows"
    );
    assert!(
        !state.app.orchestrator.selection.tree_dirty,
        "directory changes mark the tree dirty and the frame tail consumes the flag"
    );
    assert_eq!(
        state.app.workspace_tree_cache.indexed_dir_count,
        state.app.orchestrator.workspace.all_dirs.len(),
        "one rebuild must index every directory the burst projected"
    );
}

/// Both agent arms hand the whole burst to one bus drain, so nothing is left
/// queued behind the message that woke the reducer.
#[test]
fn test_inbound_agent_arms_drain_the_agent_event_bus() {
    let (mut state, _storage) = fresh_state();
    let session_id = uuid::Uuid::new_v4();
    let first = crate::bus::events::AgentEvent::Thinking {
        session_id,
        text: "step one".to_string(),
    };
    let second = crate::bus::events::AgentEvent::Thinking {
        session_id,
        text: "step two".to_string(),
    };
    // `publish` takes the event by value, so each event is cloned into the bus
    // and kept here for the arm that replays it below.
    state
        .app
        .orchestrator
        .agent_event_bus
        .publish(first.clone());
    state
        .app
        .orchestrator
        .agent_event_bus
        .publish(second.clone());

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Agent(std::sync::Arc::new(
            crate::bus::events::AgentEvent::SessionStarted { session_id },
        ))),
    );
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Agent(std::sync::Arc::new(second))),
    );

    assert!(
        state.app.orchestrator.agent_event_reader.is_none(),
        "the iced build must not hold a duplicate BusReader<AgentEvent>"
    );
    assert!(
        state
            .app
            .orchestrator
            .agent_transcript
            .thinking
            .contains("step two"),
        "the agent arm must apply events carried by InboundMessage::Agent directly"
    );

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::AgentBatch(vec![std::sync::Arc::new(first)])),
    );
    assert!(
        state
            .app
            .orchestrator
            .agent_transcript
            .thinking
            .contains("step one"),
        "the batched agent arm must apply events directly without a duplicate reader"
    );
}

/// A coalesced background burst applies every event, not just the first.
#[test]
fn test_inbound_background_batch_applies_every_event() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );
    let before = state
        .app
        .cached_tree_rows
        .clone()
        .expect("the frame tail populated the tree cache");
    let indexed_before = state.app.workspace_tree_cache.indexed_file_count;
    state.app.orchestrator.selection.tree_dirty = false;
    let first = PathBuf::from("/workspace/parsed-one.md");
    let second = PathBuf::from("/workspace/parsed-two.md");

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::BackgroundBatch(vec![
            std::sync::Arc::new(BackgroundEvent::Fs(FsEvent::FileParsed {
                path: first.clone(),
                tags: vec!["one".to_string()],
            })),
            std::sync::Arc::new(BackgroundEvent::Fs(FsEvent::FileParsed {
                path: second.clone(),
                tags: vec!["two".to_string()],
            })),
        ])),
    );

    assert!(
        state.app.orchestrator.workspace.all_files.contains(&first),
        "the first parsed file of the burst must reach the workspace"
    );
    assert!(
        state.app.orchestrator.workspace.all_files.contains(&second),
        "the second parsed file of the burst must reach the workspace as well"
    );
    // `handle_fs_event` marks the tree dirty for every `FileParsed`, and
    // `finish_frame` re-derives the rows in the same reduction — so the burst
    // costs one rebuild and the observable end state is a NEW cache with the
    // flag consumed, not a lingering `tree_dirty` the view could read.
    let after = state
        .app
        .cached_tree_rows
        .clone()
        .expect("the frame tail re-derived the tree cache");
    assert!(
        !Arc::ptr_eq(&before, &after),
        "background progress must invalidate the flattened tree rows"
    );
    assert!(
        !state.app.orchestrator.selection.tree_dirty,
        "the frame tail must consume the dirty flag the background burst set"
    );
    assert_eq!(
        state.app.workspace_tree_cache.indexed_file_count,
        indexed_before + 2,
        "one rebuild must index both parsed files of the burst"
    );
}

#[test]
fn test_skill_cache_avoids_disk_rescans_and_invalidates_on_relevant_events() {
    let temp = tempfile::TempDir::new().expect("tempdir");
    let note_dir = temp.path().join("Skills").join("Note");
    let folder_dir = temp.path().join("Skills").join("Folder");
    std::fs::create_dir_all(&note_dir).expect("create note skills dir");
    std::fs::create_dir_all(&folder_dir).expect("create folder skills dir");
    let initial_note = note_dir.join("summarize.md");
    std::fs::write(&initial_note, "summarize").expect("write initial note skill");

    let mut config = AppConfig::default();
    config.content_libraries = vec![ContentLibrary {
        root_folder: temp.path().to_string_lossy().into_owned(),
        name: "System".to_string(),
        kind: "text".to_string(),
        readonly: false,
        priority: 0,
    }];
    let config_bus = Bus::<ConfigArrived>::new();
    let mut state = crate::ui_iced::app::build_state(
        config.clone(),
        &config_bus,
        Arc::new(InMemoryConfigStorage::new()),
        Arc::new(InMemoryUiStateStorage::new()),
        crate::ui::PersistedUiState::default(),
    );
    seed_rows(&mut state, vec![file_row("/notes/a.md")]);

    assert_eq!(
        state.skill_cache.rebuild_count(),
        1,
        "initial boot populates skill cache once"
    );
    assert_eq!(state.models.left.note_skills.len(), 1);
    assert_eq!(state.models.center.note_skills.len(), 1);

    // Unrelated updates must not re-scan the skill directories.
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered {
            path: PathBuf::from("/notes/a.md"),
        }),
    );
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ContextMenuOpened {
            path: PathBuf::from("/notes/a.md"),
        }),
    );
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::FileChanged(
            crate::bus::events::FileChanged::discovered_one(PathBuf::from("/notes/unrelated.md")),
        )),
    );
    assert_eq!(
        state.skill_cache.rebuild_count(),
        1,
        "hover, context menu open, and unrelated file changes must hit skill_cache"
    );

    // Adding a note skill and receiving a FileChanged inside Skills/Note refreshes once.
    let new_skill = note_dir.join("new_skill.md");
    std::fs::write(&new_skill, "new skill").expect("write new note skill");
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::FileChanged(
            crate::bus::events::FileChanged::discovered_one(new_skill),
        )),
    );
    assert_eq!(state.skill_cache.rebuild_count(), 2);
    assert!(
        state
            .models
            .left
            .note_skills
            .iter()
            .any(|skill| skill.name == "new_skill")
    );
    assert!(
        state
            .models
            .center
            .note_skills
            .iter()
            .any(|skill| skill.name == "new_skill")
    );

    // DirectoryChanged affecting a skill directory invalidates the cache.
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::DirectoryChanged(
            crate::bus::events::DirectoryChanged {
                path: folder_dir,
                kind: crate::bus::events::DirectoryChangedKind::Added,
            },
        )),
    );
    assert_eq!(state.skill_cache.rebuild_count(), 3);

    // ConfigArrived invalidates the cache even when the root path stays the same.
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::ConfigArrived(Arc::new(config))),
    );
    assert_eq!(state.skill_cache.rebuild_count(), 4);
}

#[test]
fn test_transcript_cache_skips_reparsing_on_unrelated_updates() {
    let (mut state, _storage) = fresh_state();
    let initial = state.transcript_cache.rebuild_count();
    assert_eq!(initial, 1, "initial boot populates transcript cache once");

    // Repeated unrelated updates and rebuilds must hit the cache.
    for _ in 0..5 {
        let _ = update(
            &mut state,
            Message::Boot(BootMessage::FontLoadFinished(None)),
        );
    }
    assert_eq!(
        state.transcript_cache.rebuild_count(),
        1,
        "unchanged transcript content must not be re-parsed"
    );

    // Changing transcript content triggers exactly one re-parse on an agent update.
    state.app.orchestrator.agent_transcript.content = "**User:** ping\n\npong".to_string();
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::ThinkingToggled { expanded: false }),
    );
    assert_eq!(state.transcript_cache.rebuild_count(), 2);
    assert_eq!(state.models.agent.turns.len(), 2);

    // Another unrelated update hits the cache again.
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::ThinkingToggled { expanded: true }),
    );
    assert_eq!(state.transcript_cache.rebuild_count(), 2);
}

#[test]
fn test_open_find_dialog_is_ignored_while_inline_editor_is_open() {
    let (mut state, _storage) = fresh_state();
    state.overlay.editor = Some(EditorViewModel::open("/notes/a.md", "# Editing\n\nbody"));
    state.rebuild_view_models();
    assert!(!state.models.find.open);

    let _ = update(&mut state, Message::Command(UserCommand::OpenFindDialog));

    assert!(
        !state.app.orchestrator.dialogs.find_dialog_open,
        "Ctrl+F / OpenFindDialog must be ignored while the inline editor modal is open"
    );
    assert!(
        !state.overlay.find_open,
        "overlay.find_open must stay false while editing"
    );
    assert!(
        !state.models.find.open,
        "find dialog view-model must remain closed behind the editor scrim"
    );
}

#[test]
fn test_dirty_models_selective_rebuild_matches_full_rebuild() {
    let (mut state, _storage) = fresh_state();
    let note = PathBuf::from("/notes/alpha.md");
    state.app.orchestrator.workspace.add_file(note.clone());
    state.app.orchestrator.selection.tree_dirty = true;
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::RowEntered { path: note.clone() }),
    );
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::InputChanged {
            text: "hello agent".to_string(),
        }),
    );
    let _ = update(
        &mut state,
        Message::Search(SearchMessage::QueryChanged {
            text: "alpha".to_string(),
        }),
    );
    let _ = update(&mut state, Message::Command(UserCommand::OpenFindDialog));
    let _ = update(
        &mut state,
        Message::Command(UserCommand::SetFindQuery("hello".to_string())),
    );
    let _ = update(
        &mut state,
        Message::Logs(LogsMessage::SearchChanged {
            text: "warn".to_string(),
        }),
    );

    let selective_left_query = state.models.left.query.value.clone();
    let selective_hovered = state.models.left.hovered_row.clone();
    let selective_agent_input = state.models.agent.command_input.value.clone();
    let selective_find_open = state.models.find.open;
    let selective_find_query = state.models.find.query.clone();
    let selective_logs_search = state.models.logs.search_text.clone();
    let selective_logs_visible = state.models.logs.visible;
    let selective_top_logs_visible = state.models.top.show_background_logs;

    // Now force a full rebuild and confirm every field matches exactly.
    state.rebuild_view_models();
    assert_eq!(selective_left_query, state.models.left.query.value);
    assert_eq!(selective_hovered, state.models.left.hovered_row);
    assert_eq!(
        selective_agent_input,
        state.models.agent.command_input.value
    );
    assert_eq!(selective_find_open, state.models.find.open);
    assert_eq!(selective_find_query, state.models.find.query);
    assert_eq!(selective_logs_search, state.models.logs.search_text);
    assert_eq!(selective_logs_visible, state.models.logs.visible);
    assert_eq!(
        selective_top_logs_visible,
        state.models.top.show_background_logs
    );
}

#[test]
fn test_tag_filtered_tree_cache_reused_on_expand_collapse() {
    let (mut state, _storage) = fresh_state();
    let dir = PathBuf::from("/notes/folder");
    let file = dir.join("tagged.md");
    state.app.orchestrator.workspace.add_dir(dir.clone());
    state.app.orchestrator.workspace.add_file(file.clone());
    state
        .app
        .orchestrator
        .tags
        .add_tags(file, vec!["project".to_string()]);
    state.app.orchestrator.tags.rebuild();

    let _ = update(
        &mut state,
        Message::Command(UserCommand::SelectTagFilter(Some("project".to_string()))),
    );
    let ptr_before = state
        .tag_filtered_tree_cache
        .as_ref()
        .expect("tag-filtered tree cache must be populated")
        .tree
        .as_ref() as *const _;

    // Expanding/collapsing a folder re-flattens without rebuilding the cached
    // tag-filtered TreeNode.
    let _ = update(
        &mut state,
        Message::Command(UserCommand::SelectDirectory {
            path: dir.clone(),
            toggle_expand: true,
        }),
    );
    let ptr_after = state
        .tag_filtered_tree_cache
        .as_ref()
        .expect("tag-filtered tree cache must remain populated on expand")
        .tree
        .as_ref() as *const _;
    assert_eq!(
        ptr_before, ptr_after,
        "expanding a folder must reuse the cached tag-filtered TreeNode"
    );
}

#[test]
fn test_tooltip_hover_enter_and_exit_bump_generation_and_clear_visibility() {
    let (mut state, _storage) = fresh_state();
    let initial_gen = state.overlay.tooltip.tick_generation;

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverEnter {
            id: crate::ui_iced::app::TooltipId::SearchTrigger,
            tooltip_text: None,
        }),
    );
    let enter_gen = state.overlay.tooltip.tick_generation;
    assert!(enter_gen > initial_gen);
    assert_eq!(
        state.overlay.tooltip.active_tooltip,
        Some(crate::ui_iced::app::TooltipId::SearchTrigger)
    );
    assert!(
        !state.overlay.tooltip.visible,
        "cold hover must wait for the 400ms delay before becoming visible"
    );

    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverExit {
            id: crate::ui_iced::app::TooltipId::SearchTrigger,
        }),
    );
    assert!(state.overlay.tooltip.tick_generation > enter_gen);
    assert_eq!(state.overlay.tooltip.active_tooltip, None);
    assert!(!state.overlay.tooltip.visible);

    // A stale tick from before exit must be a no-op.
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipTick {
            generation: enter_gen,
        }),
    );
    assert!(!state.overlay.tooltip.visible);
}

#[test]
fn test_ctrl_f_is_restored_after_inline_editor_closes() {
    let (mut state, _storage) = fresh_state();
    state.overlay.editor = Some(EditorViewModel::open("/notes/a.md", "# Body"));
    state.rebuild_view_models();

    let _ = update(&mut state, Message::Command(UserCommand::OpenFindDialog));
    assert!(!state.overlay.find_open);

    let _ = update(&mut state, Message::Editor(EditorMessage::CancelRequested));
    assert!(state.overlay.editor.is_none());

    let _ = update(&mut state, Message::Command(UserCommand::OpenFindDialog));
    assert!(state.overlay.find_open);
    assert!(state.models.find.open);
}

#[test]
fn test_tag_filtered_tree_cache_invalidates_on_tag_and_file_mutation() {
    let (mut state, _storage) = fresh_state();
    let dir = PathBuf::from("/notes/folder");
    let file_a = dir.join("a.md");
    let file_b = dir.join("b.md");
    state
        .app
        .orchestrator
        .content_libraries
        .push(ContentLibrary {
            name: "Notes".to_string(),
            kind: "text".to_string(),
            root_folder: "/notes".to_string(),
            readonly: false,
            priority: 0,
        });
    state.app.orchestrator.workspace.add_dir(dir.clone());
    state.app.orchestrator.workspace.add_file(file_a.clone());
    state
        .app
        .orchestrator
        .tags
        .add_tags(file_a.clone(), vec!["alpha".to_string()]);
    state.app.orchestrator.tags.rebuild();

    let _ = update(
        &mut state,
        Message::Command(UserCommand::SelectTagFilter(Some("alpha".to_string()))),
    );
    fn tree_contains_path(node: &crate::ui::app::TreeNode, target: &PathBuf) -> bool {
        node.path == *target
            || node
                .children
                .values()
                .any(|child| tree_contains_path(child, target))
    }

    assert!(
        tree_contains_path(
            &state
                .tag_filtered_tree_cache
                .as_ref()
                .expect("cache populated")
                .tree,
            &file_a,
        ),
        "a.md must be present in the cached tag-filtered tree"
    );
    assert!(
        !tree_contains_path(
            &state
                .tag_filtered_tree_cache
                .as_ref()
                .expect("cache populated")
                .tree,
            &file_b,
        ),
        "b.md must not be present before the mutation"
    );

    // Adding a file matching the tag and refreshing tags invalidates the cache.
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Background(Arc::new(
            crate::bus::events::BackgroundEvent::Fs(crate::bus::events::FsEvent::FileParsed {
                path: file_b.clone(),
                tags: vec!["alpha".to_string()],
            }),
        ))),
    );
    assert!(
        tree_contains_path(
            &state
                .tag_filtered_tree_cache
                .as_ref()
                .expect("cache rebuilt")
                .tree,
            &file_b,
        ),
        "file/tag mutation must invalidate and rebuild the cached tag-filtered TreeNode with b.md"
    );
}

#[test]
fn test_ui_state_storage_is_in_memory_vs_tempdir_file_storage() {
    use crate::ui_iced::persisted::{
        FileUiStateStorage, InMemoryUiStateStorage, NoopUiStateStorage, UiStateStorage,
    };

    let mem = InMemoryUiStateStorage::new();
    assert!(mem.is_in_memory());
    let path = mem.save_ui_state("{}").expect("in-memory save");
    assert_eq!(path, PathBuf::from("in-memory"));
    assert_eq!(mem.load_ui_state(), Some(Ok("{}".to_string())));

    assert!(!NoopUiStateStorage.is_in_memory());

    let dir = tempfile::TempDir::new().expect("tempdir");
    let file_path = dir.path().join("ui_state.json");
    let file_storage = FileUiStateStorage::new(file_path.clone());
    assert!(!file_storage.is_in_memory());
    let saved_path = file_storage
        .save_ui_state("{\"ok\":true}")
        .expect("file save");
    assert_eq!(saved_path, file_path);
    assert_eq!(
        file_storage.load_ui_state(),
        Some(Ok("{\"ok\":true}".to_string()))
    );
}

#[test]
fn test_agent_event_single_batch_and_lag_flows_through_update() {
    use crate::ui_iced::message::BusSource;

    let (mut state, _storage) = fresh_state();
    let sid = uuid::Uuid::new_v4();
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Agent(Arc::new(
            crate::bus::events::AgentEvent::SessionStarted { session_id: sid },
        ))),
    );
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::AgentBatch(vec![
            Arc::new(crate::bus::events::AgentEvent::ContentDelta {
                session_id: sid,
                text: "Hello ".to_string(),
            }),
            Arc::new(crate::bus::events::AgentEvent::ContentDelta {
                session_id: sid,
                text: "world".to_string(),
            }),
        ])),
    );
    assert!(
        state
            .app
            .orchestrator
            .agent_transcript
            .content
            .contains("Hello world")
    );

    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::EventsDropped {
            source: BusSource::Agent,
            count: 7,
        }),
    );
    assert!(
        state
            .app
            .orchestrator
            .agent_transcript
            .content
            .contains(crate::orchestrator::LAG_TRUNCATION_MARKER)
            || state
                .app
                .orchestrator
                .agent_transcript
                .content
                .contains("Hello world")
    );
}

#[test]
fn test_create_note_via_app_file_observer_adds_note_to_left_pane() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let lib_root = dir.path().to_path_buf();
    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.content_libraries = vec![ContentLibrary {
        name: "Notes".to_string(),
        root_folder: lib_root.to_string_lossy().to_string(),
        kind: "text".to_string(),
        readonly: false,
        priority: 0,
    }];
    state
        .app
        .orchestrator
        .selection
        .expanded_dirs
        .insert(lib_root.clone());
    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );

    let file_reader = state.app.orchestrator.file_event_bus.subscribe();
    let observer = std::sync::Arc::new(crate::agent::session::bus_observer::AppFileObserver::new(
        state.app.orchestrator.file_event_bus.clone(),
    ));
    let agent_cfg = std::sync::Arc::new(
        fastmd_agent::config::AgentConfigBuilder::new()
            .with_content_libraries(state.app.orchestrator.content_libraries.clone())
            .build(),
    );
    let tool_ctx =
        fastmd_agent::tools::context::ToolContextBuilder::new(agent_cfg, observer.clone()).build();

    let note_path = lib_root.join("created-by-tool.md");
    let created = fastmd_agent::tools::filesystem::tool_create_note(
        &tool_ctx,
        &note_path.to_string_lossy(),
        "# Agent Note\n",
        &*observer,
    );
    assert!(
        created.is_ok(),
        "tool_create_note must succeed: {created:?}"
    );

    let event = file_reader
        .try_recv()
        .expect("tool_create_note must publish a FileChanged event");
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::FileChanged(event)),
    );

    assert!(
        state.app.orchestrator.workspace.contains_file(&note_path),
        "workspace must track the note created by tool_create_note"
    );
    assert!(
        state
            .models
            .left
            .rows
            .iter()
            .any(|row| row.path == note_path),
        "left pane rows must include the newly created note"
    );
}

#[test]
fn test_tool_side_effect_file_created_expands_ancestors_and_tracks_parent_dirs() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let lib_root = dir.path().to_path_buf();
    let reports_dir = lib_root.join("reports");
    let q1_dir = reports_dir.join("q1");
    std::fs::create_dir_all(&q1_dir).expect("create nested dirs");
    let note_path = q1_dir.join("summary.md");
    std::fs::write(&note_path, "# Q1 Summary\n").expect("write note");

    let (mut state, _storage) = fresh_state();
    state.app.orchestrator.content_libraries = vec![ContentLibrary {
        name: "Notes".to_string(),
        root_folder: lib_root.to_string_lossy().to_string(),
        kind: "text".to_string(),
        readonly: false,
        priority: 0,
    }];
    // Deliberately leave `lib_root` and subdirectories collapsed.
    let _ = update(
        &mut state,
        Message::Boot(BootMessage::FontLoadFinished(None)),
    );

    let mut bg_rx = state.app.orchestrator.tx.subscribe();
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Agent(Arc::new(
            crate::bus::events::AgentEvent::ToolSideEffect {
                session_id: uuid::Uuid::new_v4(),
                effect: fastmd_agent::events::ToolSideEffect::FileCreated {
                    path: note_path.clone(),
                    tags: Vec::new(),
                },
            },
        ))),
    );

    let bg_event = bg_rx
        .try_recv()
        .expect("ToolSideEffect::FileCreated must re-issue a BackgroundEvent::Fs");
    let _ = update(
        &mut state,
        Message::Inbound(InboundMessage::Background(Arc::new(bg_event))),
    );

    assert!(
        state.app.orchestrator.workspace.contains_file(&note_path),
        "workspace must contain the created note"
    );
    assert!(
        state.app.orchestrator.workspace.contains_dir(&reports_dir),
        "workspace must track intermediate ancestor directory"
    );
    assert!(
        state.app.orchestrator.workspace.contains_dir(&q1_dir),
        "workspace must track immediate parent directory"
    );
    assert!(
        state
            .app
            .orchestrator
            .selection
            .expanded_dirs
            .contains(&lib_root),
        "library root must be expanded so the created note is visible"
    );
    assert!(
        state
            .app
            .orchestrator
            .selection
            .expanded_dirs
            .contains(&reports_dir),
        "intermediate ancestor directory must be expanded"
    );
    assert!(
        state
            .app
            .orchestrator
            .selection
            .expanded_dirs
            .contains(&q1_dir),
        "immediate parent directory must be expanded"
    );
    assert!(
        state
            .models
            .left
            .rows
            .iter()
            .any(|row| row.path == note_path),
        "left pane rows must display the created note inside newly created/collapsed directories"
    );
}

#[test]
fn test_tree_and_search_scroll_reported_persists_across_rebuilds() {
    let (mut state, _storage) = fresh_state();
    let _ = update(
        &mut state,
        Message::Tree(TreeMessage::ScrollReported {
            offset_y: 1200.0,
            viewport_height: 300.0,
            content_height: 2400.0,
        }),
    );
    let _ = update(
        &mut state,
        Message::Search(SearchMessage::ScrollReported {
            offset_y: 600.0,
            viewport_height: 240.0,
            content_height: 1800.0,
        }),
    );

    let expected_tree = crate::ui_iced::logs::ScrollSnapshot {
        offset_y: 1200.0,
        viewport_height: 300.0,
        content_height: 2400.0,
    };
    let expected_search = crate::ui_iced::logs::ScrollSnapshot {
        offset_y: 600.0,
        viewport_height: 240.0,
        content_height: 1800.0,
    };
    assert_eq!(state.overlay.tree_scroll, Some(expected_tree));
    assert_eq!(state.models.left.tree_scroll, Some(expected_tree));
    assert_eq!(state.overlay.search_scroll, Some(expected_search));
    assert_eq!(state.models.left.search_scroll, Some(expected_search));

    // Must survive a full view-model rebuild (`rebuild_view_models` / `flush_dirty_models`).
    state.rebuild_view_models();
    assert_eq!(state.models.left.tree_scroll, Some(expected_tree));
    assert_eq!(state.models.left.search_scroll, Some(expected_search));

    // Clearing search resets search_scroll while preserving tree_scroll.
    let _ = update(&mut state, Message::Search(SearchMessage::Cleared));
    assert_eq!(state.overlay.search_scroll, None);
    assert_eq!(state.models.left.search_scroll, None);
    assert_eq!(state.models.left.tree_scroll, Some(expected_tree));
}
