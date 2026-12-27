//! Per-frame reducer tail: tree-cache refresh, hover pruning, batch join, tooltip tick, and scroll follow-up.

use std::path::PathBuf;
use std::sync::Arc;

use hoarfrost::surface::tooltip::TimeMs;
use iced::Task;
use iced::widget::operation;

use crate::ui_iced::agent::transcript::AGENT_TRANSCRIPT_SCROLLABLE_ID;
use crate::ui_iced::agent_debug::DEBUG_SCROLLABLE_ID;
use crate::ui_iced::app::{AppState, DirtyModels, TagFilteredTreeCache, TooltipId};
use crate::ui_iced::logs::{self, LOG_SCROLLABLE_ID};
use crate::ui_iced::message::Message;
/// The per-frame tail that runs after the reduction and before the panels are
/// drawn.
///
/// Order matters: the tree-row cache is refreshed first so the view-model
/// rebuild reads through the cache instead of re-walking the workspace, the
/// file-selection load is kicked off next so a selection change is in flight
/// before the snapshot is taken, the finished batch is joined after that (it
/// changes the batch status the card renders), and only then is every
/// view-model rebuilt.
pub(super) fn finish_frame(state: &mut AppState) -> Vec<Task<Message>> {
    let mut tasks = Vec::new();

    refresh_tree_cache(state);
    if prune_hovered_row(state) {
        state.dirty.insert(DirtyModels::LEFT);
    }
    state.app.orchestrator.handle_file_selection();
    if join_finished_batch(state) {
        state.dirty.insert(DirtyModels::BATCH);
    }

    tick_tooltips(state);

    state.flush_dirty_models();
    tasks.extend(follow_scroll_tasks(state));
    if let Some(scroll_task) = consume_search_scroll_task(state) {
        tasks.push(scroll_task);
    }
    sync_persisted_panel_widths(state);

    tasks
}

/// Ticks all tooltip hover-delay controllers, records warm-handoff state, and
/// caches the active tooltip's visibility on [`TooltipState::visible`] so
/// `view()` never calls `TimeMs::now()`.
pub(super) fn tick_tooltips(state: &mut AppState) {
    let now = TimeMs::now();
    let tooltip = &mut state.overlay.tooltip;
    let search_trigger_vis = tooltip.search_trigger_controller.tick(now);
    let search_clear_vis = tooltip.search_clear_controller.tick(now);
    let tools_error_vis = tooltip.tools_error_controller.tick(now);

    if search_trigger_vis.is_visible() {
        tooltip.warm_session.note_visible(now);
    }
    if search_clear_vis.is_visible() {
        tooltip.warm_session.note_visible(now);
    }
    if tools_error_vis.is_visible() {
        tooltip.warm_session.note_visible(now);
    }

    tooltip.visible = match tooltip.active_tooltip {
        Some(TooltipId::SearchTrigger) => search_trigger_vis.is_visible(),
        Some(TooltipId::SearchClear) => search_clear_vis.is_visible(),
        Some(TooltipId::ToolsError) => tools_error_vis.is_visible(),
        None => false,
    };
}

/// Drop a hover pointer that no longer names a row the tree can render
/// (INT-10).
///
/// Two mechanisms already cover most of this: the row's own `mouse_area`
/// publishes `RowLeft` when the pointer crosses out, and iced re-evaluates
/// hover whenever a row's **bounds** move
/// (`iced_widget-0.14.2/src/mouse_area.rs:342-366`), so a row that
/// shifts under a stationary pointer still reports leaving. What neither
/// covers is the row that simply stops existing — deleted, filtered out,
/// or hidden because the search-result view replaced the tree. Its
/// `mouse_area` is gone before it can say goodbye and the recorded path
/// lingers.
///
/// A lingering path cannot paint a *wrong* highlight: the view compares
/// the hovered path against each row's own file, so a stale path matches
/// nothing. It is pruned anyway so the invariant the tests pin is the
/// strong one — `hovered_tree_row` is `None`, or names a row that is
/// actually renderable — rather than a weak one that only holds by
/// accident of the comparison.
///
/// Runs after [`refresh_tree_cache`] so it reads the rows the panel is
/// about to draw, and before the view-model rebuild that copies the field
/// into the snapshot.
///
/// Purity: mutates only `state.overlay.hovered_tree_row`.
fn prune_hovered_row(state: &mut AppState) -> bool {
    let Some(hovered) = state.overlay.hovered_tree_row.as_deref() else {
        return false;
    };
    let rows = crate::ui_iced::panels::left::tree_rows(&state.app);
    if !rows.iter().any(|row| row.path.as_path() == hovered) {
        state.overlay.hovered_tree_row = None;
        return true;
    }
    false
}

/// Tree-row cache transition: incrementally add newly discovered paths to the
/// persistent hierarchy, flatten it while the visible tree is dirty, and
/// rebuild the hierarchy only after removals or library-root changes.
///
/// The workspace's file and directory vectors append on additions. Their
/// lengths therefore act as cursors: only the suffix added since the last
/// refresh is inserted into the cached tree. A removal revision or changed
/// library roots invalidates that append-only assumption. Tag-filtered rows
/// keep using the existing filtered projection so pruning behavior is
/// unchanged.
pub(super) fn refresh_tree_cache(state: &mut AppState) {
    let selected_tag = state.app.tags().selected_tag.clone();
    let filter_changed = state.app.workspace_tree_cache.row_tag_filter != selected_tag;
    if !state.app.orchestrator.selection.tree_dirty
        && state.app.cached_tree_rows.is_some()
        && !filter_changed
    {
        return;
    }

    let library_roots: Vec<(String, PathBuf)> = state
        .app
        .content_libraries()
        .iter()
        .map(|library| (library.name.clone(), PathBuf::from(&library.root_folder)))
        .collect();
    let (file_count, dir_count, reset_revision) = {
        let workspace = &state.app.orchestrator.workspace;
        (
            workspace.all_files.len(),
            workspace.all_dirs.len(),
            workspace.tree_reset_revision(),
        )
    };

    let rebuild_index = {
        let cache = &state.app.workspace_tree_cache;
        cache.root.is_none()
            || cache.reset_revision != Some(reset_revision)
            || cache.indexed_file_count > file_count
            || cache.indexed_dir_count > dir_count
            || cache.library_roots != library_roots
    };

    if rebuild_index {
        let root = crate::ui_iced::panels::left::build_workspace_tree_index(&state.app);
        let cache = &mut state.app.workspace_tree_cache;
        cache.root = Some(Box::new(root));
    } else {
        let (indexed_file_count, indexed_dir_count) = {
            let cache = &state.app.workspace_tree_cache;
            (cache.indexed_file_count, cache.indexed_dir_count)
        };
        let new_files: Vec<PathBuf> = state
            .app
            .orchestrator
            .workspace
            .all_files
            .iter()
            .skip(indexed_file_count)
            .cloned()
            .collect();
        let new_dirs: Vec<PathBuf> = state
            .app
            .orchestrator
            .workspace
            .all_dirs
            .iter()
            .skip(indexed_dir_count)
            .cloned()
            .collect();
        if !new_files.is_empty() || !new_dirs.is_empty() {
            let libraries = state.app.content_libraries().to_vec();
            let root = state
                .app
                .workspace_tree_cache
                .root
                .as_mut()
                .expect("the tree index exists when it is not being rebuilt");
            for path in &new_files {
                crate::ui_iced::panels::left::insert_path_into_tree(root, &libraries, path, false);
            }
            for path in &new_dirs {
                crate::ui_iced::panels::left::insert_path_into_tree(root, &libraries, path, true);
            }
        }
    }

    {
        let cache = &mut state.app.workspace_tree_cache;
        cache.indexed_file_count = file_count;
        cache.indexed_dir_count = dir_count;
        cache.reset_revision = Some(reset_revision);
        cache.library_roots = library_roots.clone();
    }

    let rows = if selected_tag.is_some() {
        let cache_hit = state
            .tag_filtered_tree_cache
            .as_ref()
            .is_some_and(|cached| {
                cached.selected_tag == selected_tag
                    && cached.file_count == file_count
                    && cached.dir_count == dir_count
                    && cached.reset_revision == reset_revision
                    && cached.library_roots == library_roots
            });
        if !cache_hit {
            let filtered_tree = crate::ui_iced::panels::left::build_workspace_tree(&state.app);
            state.tag_filtered_tree_cache = Some(TagFilteredTreeCache {
                selected_tag: selected_tag.clone(),
                file_count,
                dir_count,
                reset_revision,
                library_roots,
                tree: Box::new(filtered_tree),
            });
        }
        let filtered_tree = state
            .tag_filtered_tree_cache
            .as_ref()
            .expect("tag-filtered tree cache populated above")
            .tree
            .as_ref();
        flatten_workspace_tree(
            filtered_tree,
            &state.app.orchestrator.selection.expanded_dirs,
        )
    } else {
        let root = state
            .app
            .workspace_tree_cache
            .root
            .as_deref()
            .expect("the tree index was built above");
        flatten_workspace_tree(root, &state.app.orchestrator.selection.expanded_dirs)
    };

    state.app.cached_tree_rows = Some(rows);
    state.app.workspace_tree_cache.row_tag_filter = selected_tag;
    state.app.orchestrator.selection.tree_dirty = false;
    state.dirty.insert(DirtyModels::LEFT);
}

fn flatten_workspace_tree(
    root: &crate::ui::TreeNode,
    expanded_dirs: &std::collections::HashSet<PathBuf>,
) -> Arc<Vec<crate::ui::tree::FlatRow>> {
    let mut rows = Vec::new();
    if !root.children.is_empty() {
        crate::ui::tree::flatten_tree(root, 0, expanded_dirs, &mut rows);
    }
    Arc::new(rows)
}

/// Join a batch thread that has finished and drop its cancel flag.
/// Returns `true` when a batch completed and was joined.
pub(super) fn join_finished_batch(state: &mut AppState) -> bool {
    if let Some(handle) = state.app.orchestrator.dialogs.batch_handle.take() {
        if handle.thread.is_finished() {
            let result = handle.join();
            state.app.orchestrator.dialogs.batch_cancel_flag = None;
            tracing::info!(
                name = "ui_iced.batch.joined",
                result = ?result,
                "Batch completed"
            );
            return true;
        } else {
            state.app.orchestrator.dialogs.batch_handle = Some(handle);
        }
    }
    false
}

/// Dispatches stick-to-bottom scroll operations ONLY when the target viewer is
/// visible, follow mode is enabled, AND its content/entry revision changed
/// since the last emitted snap.
pub(super) fn follow_scroll_tasks(state: &mut AppState) -> Vec<Task<Message>> {
    let mut tasks = Vec::new();

    if state.models.logs.visible && state.models.logs.follow_intent(state.overlay.logs_scroll) {
        let rev = state
            .logs_cache
            .live_revision()
            .unwrap_or(state.models.logs.total_entries as u64);
        if state.last_logs_follow_rev != Some(rev) {
            state.last_logs_follow_rev = Some(rev);
            tasks.push(snap_to_end(LOG_SCROLLABLE_ID));
        }
    }

    if state.models.agent.auto_scroll
        && state
            .overlay
            .agent_scroll
            .is_some_and(|snapshot| logs::should_follow(true, Some(snapshot)))
    {
        let rev = state.app.orchestrator.agent_transcript.content_revision;
        if state.last_agent_follow_rev != Some(rev) {
            state.last_agent_follow_rev = Some(rev);
            tasks.push(snap_to_end(AGENT_TRANSCRIPT_SCROLLABLE_ID));
        }
    }

    if state.models.debug.visible && state.models.debug.follow_intent(state.overlay.debug_scroll) {
        let len = state.models.debug.rows.len();
        if state.last_debug_follow_len != Some(len) {
            state.last_debug_follow_len = Some(len);
            tasks.push(snap_to_end(DEBUG_SCROLLABLE_ID));
        }
    }

    tasks
}

/// Snaps one scrollable to its end.
pub(super) fn snap_to_end(id: &'static str) -> Task<Message> {
    operation::snap_to_end(id)
}

/// Consumes a pending [`crate::ui::SearchJump`] once the document markdown is
/// loaded and converts it into a [`operation::snap_to`] task aimed at the
/// document viewer scrollable.
fn consume_search_scroll_task(state: &mut AppState) -> Option<Task<Message>> {
    if state.app.orchestrator.tabs.current_markdown.is_empty() {
        return None;
    }
    let jump = state.app.orchestrator.tabs.scroll_to_search.take()?;
    let ratio = crate::ui::find_dialog::match_scroll_ratio(
        &state.app.orchestrator.tabs.current_markdown,
        &jump.query,
        jump.match_index,
    )?;
    Some(operation::snap_to(
        crate::ui_iced::panels::center::DOCUMENT_VIEWER_SCROLLABLE_ID,
        operation::RelativeOffset { x: 0.0, y: ratio },
    ))
}

/// Keep the persisted snapshot's panel widths in step with the live
/// [`crate::ui::PanelLayout`] so the next close-time save writes current
/// values.
fn sync_persisted_panel_widths(state: &mut AppState) {
    state.app.persisted_ui_state.left_panel_width = state.app.layout.left_panel_width;
    state.app.persisted_ui_state.right_panel_width = state.app.layout.right_panel_width;
}
