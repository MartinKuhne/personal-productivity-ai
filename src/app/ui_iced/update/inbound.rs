//! Inbound background-to-UI event reductions and bus-lag handling.

use std::path::PathBuf;

use crate::bus::events::typed::{BackgroundEvent, ProcessEvent};
use crate::bus::events::user_command::UserCommand;
use crate::config::AppConfig;
use crate::ui_iced::app::AppState;
use crate::ui_iced::message::{BusSource, InboundMessage};

use super::command_router::{open_editor_from_buffer, publish_and_drain};
use super::overlay::close_editor;
fn should_cancel_ask_questions(event: &crate::bus::events::AgentEvent) -> bool {
    matches!(
        event,
        crate::bus::events::AgentEvent::SessionFinished { .. }
            | crate::bus::events::AgentEvent::Failed { .. }
    )
}

/// Inbound *background → UI* reductions.
///
/// Each arm runs the orchestrator routine that consumes its bus, triggered
/// by the bridge message that names the bus.
pub(super) fn reduce_inbound(state: &mut AppState, message: InboundMessage) {
    match message {
        InboundMessage::ConfigArrived(config) => {
            apply_config_arrival(state, &config);
        }
        InboundMessage::FileChanged(event) => {
            // The bridge is the single inbound path, so the event the message
            // carries is applied here rather than re-read off a second
            // subscriber. The extra `process_file_events` call keeps the
            // `Workspace` drains (both buses) running.
            for entry in &event.files {
                state.skill_cache.invalidate_if_affects(&entry.path);
            }
            state.tag_filtered_tree_cache = None;
            state.app.orchestrator.apply_file_changed(event);
            state.app.orchestrator.process_file_events();
        }
        InboundMessage::FileChangedBatch(events) => {
            // Same semantics as the single-event arm, with the workspace
            // drain hoisted out of the loop: the whole burst lands in one
            // tree rebuild.
            for event in events {
                for entry in &event.files {
                    state.skill_cache.invalidate_if_affects(&entry.path);
                }
                state.app.orchestrator.apply_file_changed(event);
            }
            state.tag_filtered_tree_cache = None;
            state.app.orchestrator.process_file_events();
        }
        InboundMessage::DirectoryChanged(event) => {
            state.skill_cache.invalidate_if_affects(&event.path);
            state.tag_filtered_tree_cache = None;
            state.app.orchestrator.apply_directory_changed(event);
            state.app.orchestrator.process_file_events();
        }
        InboundMessage::DirectoryChangedBatch(events) => {
            // Same semantics as the single-event arm, with the workspace
            // drain hoisted out of the loop: the whole burst lands in one
            // tree rebuild.
            for event in events {
                state.skill_cache.invalidate_if_affects(&event.path);
                state.app.orchestrator.apply_directory_changed(event);
            }
            state.tag_filtered_tree_cache = None;
            state.app.orchestrator.process_file_events();
        }
        InboundMessage::Agent(event) => {
            // Single inbound path: apply the event carried by the bridge
            // directly instead of draining a duplicate `BusReader<AgentEvent>`.
            state.app.orchestrator.apply_agent_event(event.as_ref());
            if should_cancel_ask_questions(event.as_ref()) {
                state.overlay.ask_questions.cancel_if_open();
            }
        }
        InboundMessage::AgentBatch(events) => {
            state.app.orchestrator.apply_agent_events(&events);
            if events
                .iter()
                .any(|e| should_cancel_ask_questions(e.as_ref()))
            {
                state.overlay.ask_questions.cancel_if_open();
            }
        }
        InboundMessage::Background(event) => {
            apply_background_event(state, event.as_ref());
        }
        InboundMessage::BackgroundBatch(events) => {
            for event in &events {
                apply_background_event(state, event.as_ref());
            }
        }
        InboundMessage::EventsDropped { source, count } => {
            handle_bus_lag(state, source, count);
        }
        InboundMessage::QuestionsRequested(pending) => {
            state.overlay.ask_questions.open(pending);
        }
    }
}

/// Applies one typed background event to the orchestrator — the body the
/// single and batched [`InboundMessage::Background`] arms share.
pub(super) fn apply_background_event(state: &mut AppState, event: &BackgroundEvent) {
    match event {
        BackgroundEvent::Fs(fs_event) => {
            state.tag_filtered_tree_cache = None;
            state.app.orchestrator.handle_fs_event(fs_event.clone());
        }
        BackgroundEvent::Process(ProcessEvent::UserFileOperationCompleted(
            crate::background::UserFileOperationResult::PromptLoaded {
                content: Ok(content),
                target_dir,
                target_file,
            },
        )) => {
            publish_and_drain(
                state,
                UserCommand::RunSkillPrompt(Box::new(
                    crate::bus::events::user_command::RunSkillPromptCommand {
                        content: content.clone(),
                        target_dir: target_dir.clone(),
                        target_file: target_file.clone(),
                    },
                )),
            );
        }
        BackgroundEvent::Process(process_event @ ProcessEvent::UserFileOperationCompleted(_)) => {
            let editor_open = match process_event {
                ProcessEvent::UserFileOperationCompleted(
                    crate::background::UserFileOperationResult::EditorOpened {
                        path,
                        content: Ok(Some(_)),
                    },
                ) if state.app.orchestrator.pending_editor_open.as_ref() == Some(path) => {
                    Some(path.clone())
                }
                _ => None,
            };
            let editor_saved = match process_event {
                ProcessEvent::UserFileOperationCompleted(
                    crate::background::UserFileOperationResult::EditorSaved {
                        path,
                        saved_content,
                        result: Ok(()),
                    },
                ) => Some((path.clone(), saved_content.clone())),
                _ => None,
            };
            state
                .app
                .orchestrator
                .handle_process_event(process_event.clone());

            if let Some(path) = editor_open {
                open_editor_from_buffer(state, &path);
            }
            if let Some((path, saved_content)) = editor_saved
                && state.overlay.editor.as_ref().is_some_and(|editor| {
                    editor.path() == path.as_path()
                        && editor.document().to_string() == saved_content
                })
            {
                close_editor(state);
            }
        }
        BackgroundEvent::Process(process_event) => {
            state
                .app
                .orchestrator
                .handle_process_event(process_event.clone());
        }
        BackgroundEvent::McpAuth(auth_event) => {
            state
                .app
                .orchestrator
                .handle_mcp_auth_event(auth_event.clone());
        }
        BackgroundEvent::LlmAuth(auth_event) => {
            state
                .app
                .orchestrator
                .handle_llm_auth_event(auth_event.clone());
        }
    }
}

/// The iced equivalent of `AppOrchestrator::drain_config_bus`'s projection
/// arm (`orchestrator.rs:309-331`).
///
/// The orchestrator's own `config_reader` is `None` in the iced build (the
/// bridge owns the inbound path), so the projection the drain would have
/// performed has to be applied from the payload the bridge delivered.
pub(super) fn apply_config_arrival(state: &mut AppState, config: &AppConfig) {
    let agent_config = match state.app.orchestrator.config_storage.config_dir() {
        Some(dir) => config.to_agent_config_with_path(dir.join("config.yaml")),
        None => config.to_agent_config(),
    };
    state.app.agent_mut().set_agent_config(agent_config);
    state.app.orchestrator.content_libraries = config.content_libraries.clone();
    state.app.orchestrator.selection.tree_dirty = true;
    state.app.orchestrator.inline_editor_enabled = config.inline_editor_enabled;
    state
        .app
        .orchestrator
        .dialogs
        .batch_dialog_config
        .available_dirs = config
        .content_libraries
        .iter()
        .map(|lib| PathBuf::from(&lib.root_folder))
        .collect();
    // The dialog shows the *virtual* label — the library's own name, which
    // is what `ContentLibraryExt::display_label_for` returns for that
    // library's root — while `available_dirs` keeps the real path the batch
    // runner globs. Same iterator order as above, so the two lists stay
    // index-aligned.
    state
        .app
        .orchestrator
        .dialogs
        .batch_dialog_config
        .available_dir_labels = config
        .content_libraries
        .iter()
        .map(|lib| lib.name.clone())
        .collect();
    state.app.orchestrator.config = config.clone();
    state.app.orchestrator.refresh_llm_auth_status();
    state.skill_cache.invalidate();
    state.tag_filtered_tree_cache = None;
    tracing::info!(
        name = "config.arrived",
        "FastMdApp populated from ConfigArrived event"
    );
}

/// Handle a lagging bus subscriber: report the loss loudly and, for the
/// agent stream, leave the visible truncation marker the transcript reducer
/// owns.
fn handle_bus_lag(state: &mut AppState, source: BusSource, count: u64) {
    tracing::warn!(
        name = "ui_iced.bus.lagged",
        source = ?source,
        count,
        "Subscriber fell behind its bus; events were discarded"
    );
    if source == BusSource::Agent {
        state
            .app
            .orchestrator
            .agent_transcript
            .thinking
            .push_str(crate::orchestrator::LAG_TRUNCATION_MARKER);
    }
}
