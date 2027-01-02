//! Centralized user intent executor.
//!
//! Drains the `UserCommand` bus and mutates `AppOrchestrator` state.
//! This decouple UI from direct state mutations.
//! Unit tests live in the sibling `command_executor_tests.rs` sidecar.

use crate::bus::events::user_command::UserCommand;
use crate::orchestrator::AppOrchestrator;

impl AppOrchestrator {
    /// Apply one user command. Called from `drain_user_command_bus`.
    ///
    /// Owns *all* side effects of user intent. UI panels publish; this is
    /// the single place that mutates orchestrator state in response.
    #[tracing::instrument(skip_all, name = "executor.apply_user_command", level = "debug")]
    pub fn apply_user_command(&mut self, cmd: UserCommand) {
        match cmd {
            UserCommand::RunAgent(prompt) => self.start_agent_session(prompt),
            UserCommand::ShowModels => {
                self.agent.set_status("Done".to_string());
                let models_response =
                    crate::ui_iced::agent::prompt_input::format_models_list(&self.config.models);
                self.agent.set_response(models_response);
                self.agent_panel_state.show_results = true;
            }
            UserCommand::ShowDeprecatedModelMessage => {
                self.agent.set_status("Error".to_string());
                self.agent
                    .set_response(crate::ui::strings::DEPRECATED_MODEL_MESSAGE.to_string());
                self.agent_panel_state.show_results = true;
            }
            UserCommand::CancelAgent => {
                self.agent.cancel();
            }
            UserCommand::QueueAgentPrompt(prompt) => {
                self.agent.queue_prompt(prompt);
            }
            UserCommand::CloseAllTabs => {
                self.tabs.close_all();
                *self.selection.selected_file_mut() = None;
            }
            UserCommand::CloseTab(idx) => {
                // `Tabs` owns the vector/set/caches; executive closures must
                // not bypass it or the shadow set blocks later re-opens.
                // The close may no-op when the index is stale; the vector is
                // the authority and the selection reconciliation below leaves
                // state consistent either way.
                let _ = self.tabs.close_tab_at(idx);
                if let Some(selected) = self.selection.selected_file_mut().clone() {
                    if !self.tabs.tabs.contains(&selected) {
                        *self.selection.selected_file_mut() = self.tabs.tabs.last().cloned();
                    }
                } else if !self.tabs.tabs.is_empty() {
                    *self.selection.selected_file_mut() = self.tabs.tabs.last().cloned();
                } else {
                    *self.selection.selected_file_mut() = None;
                }
            }
            UserCommand::CloseOtherTabs(idx) => {
                if let Some(keep) = self.tabs.keep_only(idx) {
                    *self.selection.selected_file_mut() = Some(keep);
                }
            }
            UserCommand::ScrollToHeader(entry_id) => {
                self.tabs.scroll_to_header_id = Some(entry_id);
            }
            UserCommand::OpenBatchDialog => {
                self.dialogs.batch_dialog_open = true;
            }
            UserCommand::OpenToolsDialog => {
                self.dialogs.tools_dialog_open = true;
            }
            UserCommand::OpenAboutDialog => {
                self.dialogs.about_dialog_open = true;
            }
            UserCommand::OpenOptionsDialog => {
                self.dialogs.options_dialog_open = true;
            }
            UserCommand::SaveOptions(update) => {
                self.apply_options_update(*update);
            }
            UserCommand::OpenFindDialog => {
                self.dialogs.find_dialog_open = true;
                self.dialogs.find_focus_requested = true;
                if !self.dialogs.find_query.trim().is_empty()
                    && !self.tabs.current_markdown.is_empty()
                {
                    let total = crate::ui::find_dialog::count_document_matches(
                        &self.tabs.current_markdown,
                        &self.dialogs.find_query,
                    );
                    if total > 0 {
                        self.tabs.scroll_to_search = Some(crate::ui::tabs::SearchJump::new(
                            self.dialogs.find_query.clone(),
                            self.dialogs.find_match_index.min(total - 1),
                        ));
                    }
                }
            }
            UserCommand::CloseFindDialog => {
                self.dialogs.find_dialog_open = false;
            }
            UserCommand::SetFindQuery(query) => {
                self.dialogs.find_query = query.clone();
                self.dialogs.find_match_index = 0;
                if !query.trim().is_empty() && !self.tabs.current_markdown.is_empty() {
                    let total = crate::ui::find_dialog::count_document_matches(
                        &self.tabs.current_markdown,
                        &query,
                    );
                    if total > 0 {
                        self.tabs.scroll_to_search =
                            Some(crate::ui::tabs::SearchJump::new(query, 0));
                    }
                }
            }
            UserCommand::FindNext => {
                if !self.dialogs.find_query.trim().is_empty()
                    && !self.tabs.current_markdown.is_empty()
                {
                    let total = crate::ui::find_dialog::count_document_matches(
                        &self.tabs.current_markdown,
                        &self.dialogs.find_query,
                    );
                    if total > 0 {
                        self.dialogs.find_match_index = crate::ui::find_dialog::next_match_index(
                            self.dialogs.find_match_index,
                            total,
                        );
                        self.tabs.scroll_to_search = Some(crate::ui::tabs::SearchJump::new(
                            self.dialogs.find_query.clone(),
                            self.dialogs.find_match_index,
                        ));
                    }
                }
            }
            UserCommand::FindPrevious => {
                if !self.dialogs.find_query.trim().is_empty()
                    && !self.tabs.current_markdown.is_empty()
                {
                    let total = crate::ui::find_dialog::count_document_matches(
                        &self.tabs.current_markdown,
                        &self.dialogs.find_query,
                    );
                    if total > 0 {
                        self.dialogs.find_match_index = crate::ui::find_dialog::prev_match_index(
                            self.dialogs.find_match_index,
                            total,
                        );
                        self.tabs.scroll_to_search = Some(crate::ui::tabs::SearchJump::new(
                            self.dialogs.find_query.clone(),
                            self.dialogs.find_match_index,
                        ));
                    }
                }
            }
            UserCommand::ToggleBackgroundLogs(show) => {
                if let Ok(mut logs) = self.background_manager.lock() {
                    logs.set_visible(show);
                }
            }
            UserCommand::ToggleAgentDebugWindow(show) => {
                self.agent_panel_state.show_debug_window = show;
            }
            UserCommand::ToggleAgentDebugWindowShortcut => {
                self.agent_panel_state.show_debug_window =
                    !self.agent_panel_state.show_debug_window;
            }
            UserCommand::SelectChatModel(model_name) => {
                let mut new_config = self.config.clone();
                if new_config.selected_chat_model.as_deref() != Some(model_name.as_str()) {
                    new_config.selected_chat_model = Some(model_name);
                    let agent_cfg = match self.config_storage.config_dir() {
                        Some(dir) => new_config.to_agent_config_with_path(dir.join("config.yaml")),
                        None => new_config.to_agent_config(),
                    };
                    self.agent.set_agent_config(agent_cfg);
                    self.config = new_config;
                }
            }
            UserCommand::ChangeTableWidthStrategy(strategy) => {
                let new_value = strategy.to_config();
                let mut new_config = self.config.clone();
                if new_config.table_width_strategy != new_value {
                    new_config.table_width_strategy = new_value.to_string();
                    if let Err(e) = self.config_storage.save_config(&new_config) {
                        tracing::error!(
                            error = %e,
                            "failed to persist AppConfig after table-width strategy change"
                        );
                    }
                    self.config = new_config;
                }
            }

            UserCommand::ConfirmMove { file, destination } => {
                self.queue_user_file_operation(crate::background::UserFileOperation::Move {
                    source: file,
                    destination,
                });
            }
            UserCommand::SelectFile { path, multi } => {
                if multi {
                    if self.selection.selected_files.contains(&path) {
                        self.selection.selected_files.remove(&path);
                        if self.selection.selected_file == Some(path.clone()) {
                            self.selection.selected_file =
                                self.selection.selected_files.iter().next().cloned();
                        }
                    } else {
                        self.selection.selected_files.insert(path.clone());
                        self.selection.selected_file = Some(path.clone());
                    }
                } else {
                    self.selection.selected_files.clear();
                    self.selection.selected_files.insert(path.clone());
                    self.selection.selected_file = Some(path.clone());
                }

                self.selection.selected_dir = path.parent().map(|p| p.to_path_buf());

                // Also open the file tab
                self.tabs.open_tab(path);
            }
            UserCommand::SelectDirectory {
                path,
                toggle_expand,
            } => {
                self.selection.tree_dirty = true;
                if toggle_expand {
                    if self.selection.expanded_dirs.contains(&path) {
                        self.selection.expanded_dirs.remove(&path);
                    } else {
                        self.selection.expanded_dirs.insert(path.clone());
                    }
                }

                self.selection.selected_dir = Some(path.clone());
                // Opening a directory clears file selection
                self.selection.selected_files.clear();
                self.selection.selected_file = None;
            }
            UserCommand::OpenInEditor(path) => {
                self.pending_editor_open = Some(path.clone());
                let queued = self.queue_user_file_operation(
                    crate::background::UserFileOperation::OpenEditor {
                        path,
                        inline: self.inline_editor_enabled,
                    },
                );
                if !queued {
                    self.pending_editor_open = None;
                }
            }
            UserCommand::ShowInExplorer(path) => {
                self.queue_user_file_operation(crate::background::UserFileOperation::Reveal {
                    path,
                });
            }
            UserCommand::CopyPath(path) => {
                let path_str = path.to_string_lossy().to_string();
                if let Ok(mut clipboard) = arboard::Clipboard::new() {
                    let _ = clipboard.set_text(path_str);
                } else {
                    tracing::error!("Failed to initialize clipboard for CopyPath");
                }
            }
            UserCommand::SaveAsPdf(path) => {
                if !fastmd_pdf::is_typst_available() {
                    tracing::warn!("SaveAsPdf requested but Typst CLI is not available in PATH");
                    return;
                }
                let path_to_export = path;
                let default_dir = path_to_export.parent().map(|p| p.to_path_buf());
                let default_name = path_to_export
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("document");

                let target_path = rfd::FileDialog::new()
                    .set_directory(default_dir.as_deref().unwrap_or(std::path::Path::new(".")))
                    .set_file_name(default_name)
                    .add_filter("PDF document", &["pdf"])
                    .save_file();

                if let Some(target) = target_path {
                    self.queue_user_file_operation(
                        crate::background::UserFileOperation::SaveAsPdf {
                            markdown_path: path_to_export,
                            output_path: target,
                        },
                    );
                }
            }
            UserCommand::Rename(path) => {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                self.dialogs.file_to_rename = Some(path.clone());
                self.dialogs.rename_new_name =
                    crate::ui::tree::flatten::initial_rename_value(&path, name);
                self.dialogs.rename_dialog_open = true;
            }
            UserCommand::Move(path) => {
                self.dialogs.file_to_move = Some(path);
                self.dialogs.move_dialog_open = true;
            }
            UserCommand::Delete(path) => {
                self.queue_user_file_operation(crate::background::UserFileOperation::Delete {
                    path,
                });
            }
            UserCommand::CreateDirectory { parent } => {
                self.dialogs.create_dir_parent = Some(parent);
                self.dialogs.create_dir_dialog_open = true;
            }
            UserCommand::CreateDocument { parent } => {
                self.dialogs.create_document_parent = Some(parent);
                self.dialogs.create_document_dialog_open = true;
            }
            UserCommand::RunSkillPrompt(cmd) => {
                let crate::bus::events::user_command::RunSkillPromptCommand {
                    content,
                    target_dir,
                    target_file,
                } = *cmd;
                if let Some(f) = target_file {
                    self.selection.selected_files.clear();
                    self.selection.selected_files.insert(f.clone());
                    self.selection.selected_file = Some(f);
                } else if let Some(d) = target_dir {
                    self.selection.selected_dir = Some(d);
                    self.selection.selected_files.clear();
                    self.selection.selected_file = None;
                }
                self.start_agent_session(content);
            }
            UserCommand::MergePrompt(files) => {
                let prompt = crate::ui::tree::handlers::build_merge_prompt(
                    &self.config.content_libraries,
                    &files.into_iter().collect(),
                );
                self.start_agent_session(prompt);
            }
            UserCommand::ConfirmCreateDirectory { parent, name } => {
                self.queue_user_file_operation(
                    crate::background::UserFileOperation::CreateDirectory { parent, name },
                );
            }
            UserCommand::ConfirmCreateDocument { parent, name } => {
                self.queue_user_file_operation(
                    crate::background::UserFileOperation::CreateDocument { parent, name },
                );
            }
            UserCommand::ConfirmRename {
                path: file,
                new_name,
            } => {
                let is_directory = file.is_dir();
                if !crate::utils::path::is_safe_basename(&new_name) {
                    tracing::warn!(
                        name = "ui.file.invalid_rename",
                        name_input = %new_name,
                        "User attempted to rename file with invalid characters. Operation skipped. Operator should advise user of valid names."
                    );
                } else {
                    let ext = file
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| format!(".{e}"))
                        .unwrap_or_default();
                    let new_name_with_ext = format!("{new_name}{ext}");
                    let mut new_path = file.clone();
                    new_path.set_file_name(&new_name_with_ext);
                    if let Err(error) = std::fs::rename(&file, &new_path) {
                        tracing::error!(
                            name = "ui.file.rename_failed",
                            source = %file.display(),
                            destination = %new_path.display(),
                            error = %error,
                            "Failed to rename file. Likely cause: permission denied or file in use. Operator should check file locks."
                        );
                    } else {
                        if is_directory {
                            crate::bus::events::directory::DirectoryEventProducer::new(
                                self.dir_event_bus.clone(),
                            )
                            .publish_rename(&file, &new_path);
                        } else {
                            crate::bus::events::file::FileEventProducer::new(
                                self.file_event_bus.clone(),
                            )
                            .publish_rename(&file, &new_path);
                        }
                        if self.tabs.loaded_path.as_ref() == Some(&file) {
                            self.tabs.loaded_path = Some(new_path.clone());
                        }
                        if self.selection.selected_file.as_ref() == Some(&file) {
                            self.selection.selected_file = Some(new_path.clone());
                        }
                        if self.selection.selected_dir.as_ref() == Some(&file) {
                            self.selection.selected_dir = Some(new_path.clone());
                        }
                        for tab in self.tabs.tabs.iter_mut() {
                            if *tab == file {
                                *tab = new_path.clone();
                            }
                        }
                        if is_directory {
                            self.workspace.remove_dir(&file);
                            self.workspace.add_dir(new_path.clone());
                        } else {
                            self.workspace.remove_file(&file);
                            let ext = new_path.extension().and_then(|e| e.to_str()).unwrap_or("");
                            if ext == "md" || ext == "markdown" {
                                self.workspace.add_file(new_path.clone());
                            }
                            let tags = crate::agent::utils::tags::extract_tags_from_file(&new_path);
                            self.tags.remove_file(&file);
                            self.tags.add_tags(new_path.clone(), tags);
                        }
                        if self.selection.expanded_dirs.remove(&file) {
                            self.selection.expanded_dirs.insert(new_path.clone());
                        }
                    }
                }
            }

            UserCommand::SetToolGroupEnabled { id, enabled } => {
                let mut new_config = self.config.clone();
                match &id {
                    crate::agent::tools::registry::ToolGroupId::Internal(g) => match g {
                        crate::agent::tools::registry::InternalToolGroup::Filesystem => {
                            new_config.tool_groups.filesystem = enabled
                        }
                        crate::agent::tools::registry::InternalToolGroup::Web => {
                            new_config.tool_groups.web = enabled
                        }
                        crate::agent::tools::registry::InternalToolGroup::Browser => {
                            new_config.tool_groups.browser = enabled
                        }
                        crate::agent::tools::registry::InternalToolGroup::Email => {
                            new_config.tool_groups.email = enabled
                        }
                        crate::agent::tools::registry::InternalToolGroup::Contacts => {
                            new_config.tool_groups.contacts = enabled
                        }
                        crate::agent::tools::registry::InternalToolGroup::Calendar => {
                            new_config.tool_groups.calendar = enabled
                        }
                        crate::agent::tools::registry::InternalToolGroup::CsvDb => {
                            new_config.tool_groups.csv_db = enabled
                        }
                        crate::agent::tools::registry::InternalToolGroup::Weather => {
                            new_config.tool_groups.weather = enabled
                        }
                        crate::agent::tools::registry::InternalToolGroup::Trello => {
                            new_config.tool_groups.trello = enabled
                        }
                        crate::agent::tools::registry::InternalToolGroup::Interaction => {
                            new_config.tool_groups.interaction = enabled
                        }
                    },
                    crate::agent::tools::registry::ToolGroupId::Mcp(name) => {
                        if let Some(entry) = new_config.mcp_servers.get_mut(name) {
                            entry.enabled = enabled;
                        }
                    }
                }
                if let Err(e) = self.config_storage.save_config(&new_config) {
                    tracing::error!(
                        error = %e,
                        "failed to persist AppConfig after tool-group toggle"
                    );
                }
                self.config = new_config;
                // The registry stores no enabled state of its own: `groups()`,
                // `group()` and `get_schema()` all derive it from the
                // `AgentConfig` they are handed (`group_enabled`). The live
                // carrier of that projection is the agent session's config
                // provider, so swapping it in is what makes the toggle take
                // effect on the next turn — the same propagation
                // `SelectChatModel` performs. Mutating a throwaway copy of the
                // projection inside `tool_context.rcu` changed nothing.
                self.agent.set_agent_config(self.config.to_agent_config());
            }
            UserCommand::ClearToolGroupError(id) => {
                self.tool_context.rcu(|bundle| {
                    let mut new_bundle = (**bundle).clone();
                    new_bundle.registry.clear_error(&id);
                    new_bundle
                });
            }
            UserCommand::StartMcpAuth(name) => {
                self.dialogs.set_oauth_in_progress(&name);

                // Spawn auth flow
                let server_name = name.clone();
                let tx = self.tx.clone();
                let mgr = self.tool_context.load().registry.mcp_manager();
                std::thread::spawn(move || {
                    let error = match crate::agent::tools::blocking::block_on(async {
                        mgr.authenticate(&server_name).await
                    }) {
                        Ok(()) => {
                            tracing::info!(server = %server_name, "OAuth flow completed");
                            None
                        }
                        Err(e) => {
                            tracing::error!(server = %server_name, error = %e, "OAuth flow failed");
                            Some(e)
                        }
                    };
                    let _ = tx.send(
                        crate::bus::events::typed::McpAuthEvent::Completed { server_name, error }
                            .into(),
                    );
                });
            }
            UserCommand::ForgetMcpAuth(name) => {
                self.tool_context
                    .load()
                    .registry
                    .mcp_manager()
                    .mark_needs_auth(&name, false);
            }
            UserCommand::StartLlmOAuth(provider) => {
                if provider != crate::agent::lib::llm_oauth::OPENAI_CHATGPT_PROVIDER_KEY {
                    tracing::error!(
                        error_code = crate::agent::lib::llm_oauth::ERR_CODE_OAUTH_SIGN_IN_FAILED,
                        provider = %provider,
                        "Unsupported LLM OAuth provider requested"
                    );
                    let _ = self.tx.send(
                        crate::bus::events::typed::LlmAuthEvent::Completed {
                            provider,
                            error: Some("Unsupported LLM OAuth provider".to_string()),
                        }
                        .into(),
                    );
                    return;
                }
                if self.dialogs.is_llm_oauth_in_progress(&provider) {
                    return;
                }
                self.dialogs.set_llm_oauth_in_progress(&provider);
                self.record_llm_auth_log(crate::ui::strings::LLM_OAUTH_SIGN_IN_STARTED.to_string());

                let Some(dir) = self.llm_oauth_token_store_dir() else {
                    tracing::error!(
                        error_code = crate::agent::lib::llm_oauth::ERR_CODE_OAUTH_STORE_FAILED,
                        provider = %provider,
                        "No configuration directory available for LLM OAuth token storage"
                    );
                    let _ = self.tx.send(
                        crate::bus::events::typed::LlmAuthEvent::Completed {
                            provider,
                            error: Some(crate::ui::strings::LLM_OAUTH_NO_CONFIG_DIR.to_string()),
                        }
                        .into(),
                    );
                    return;
                };

                let oauth_cfg = self.chatgpt_oauth_config();
                let tx = self.tx.clone();
                let auth_span =
                    tracing::info_span!("executor.llm_oauth_thread", provider = %provider);
                std::thread::spawn(move || {
                    let _enter = auth_span.entered();
                    let error =
                        match crate::agent::lib::llm_oauth::ChatGptOAuthClient::shared_in_dir(
                            &dir, oauth_cfg,
                        ) {
                            Ok(client) => match crate::agent::tools::blocking::block_on(async {
                                client.sign_in().await
                            }) {
                                Ok(_token) => {
                                    tracing::info!(
                                        provider = %provider,
                                        "LLM OAuth flow completed"
                                    );
                                    None
                                }
                                Err(err) => {
                                    // `ChatGptOAuthClient::sign_in` already emitted the authoritative
                                    // [NFR-004] ERROR log; keep a single warn here for thread context.
                                    tracing::warn!(
                                        provider = %provider,
                                        error = %err,
                                        "LLM OAuth sign-in worker exited with error"
                                    );
                                    Some(err.to_string())
                                }
                            },
                            Err(err) => {
                                tracing::warn!(
                                    provider = %provider,
                                    error = %err,
                                    "LLM OAuth worker could not open token store"
                                );
                                Some(err.to_string())
                            }
                        };
                    let _ = tx.send(
                        crate::bus::events::typed::LlmAuthEvent::Completed { provider, error }
                            .into(),
                    );
                });
            }
            UserCommand::SignOutLlmOAuth(provider) => {
                if provider != crate::agent::lib::llm_oauth::OPENAI_CHATGPT_PROVIDER_KEY {
                    tracing::error!(
                        error_code = crate::agent::lib::llm_oauth::ERR_CODE_OAUTH_STORE_FAILED,
                        provider = %provider,
                        "Unsupported LLM OAuth provider requested for sign-out"
                    );
                    return;
                }
                if let Some(dir) = self.llm_oauth_token_store_dir() {
                    let oauth_cfg = self.chatgpt_oauth_config();
                    match crate::agent::lib::llm_oauth::ChatGptOAuthClient::shared_in_dir(
                        &dir, oauth_cfg,
                    )
                    .and_then(|client| client.sign_out())
                    {
                        Ok(()) => {
                            self.dialogs.set_llm_signed_in(&provider, false);
                            tracing::info!(
                                provider = %provider,
                                "Cleared LLM OAuth credentials on sign-out"
                            );
                            self.record_llm_auth_log(
                                crate::ui::strings::LLM_OAUTH_SIGNED_OUT.to_string(),
                            );
                        }
                        Err(err) => {
                            self.dialogs.set_llm_signed_in(&provider, false);
                            tracing::error!(
                                error_code = crate::agent::lib::llm_oauth::ERR_CODE_OAUTH_STORE_FAILED,
                                provider = %provider,
                                error = %err,
                                "Failed to clear LLM OAuth credentials on sign-out"
                            );
                            self.record_llm_auth_log(
                                crate::ui::strings::format_llm_oauth_sign_out_failed(
                                    &err.to_string(),
                                ),
                            );
                        }
                    }
                } else {
                    self.dialogs.set_llm_signed_in(&provider, false);
                    tracing::info!(
                        provider = %provider,
                        "Signed out of LLM OAuth provider (no token store directory configured)"
                    );
                    self.record_llm_auth_log(crate::ui::strings::LLM_OAUTH_SIGNED_OUT.to_string());
                }
            }
            UserCommand::StartBatch(cmd) => {
                let crate::bus::events::user_command::StartBatchCommand {
                    config,
                    prompt_text,
                } = *cmd;
                if self.dialogs.batch_handle.is_none() {
                    let (coordinator, cancel_flag) = crate::agent::batch::BatchCoordinator::new(
                        config,
                        self.config.clone(),
                        self.tx.clone(),
                        self.file_event_bus.clone(),
                        prompt_text,
                        std::sync::Arc::new(crate::utils::clock::SystemClock),
                    );
                    let handle = coordinator.execute();
                    self.dialogs.batch_handle = Some(handle);
                    self.dialogs.batch_cancel_flag = Some(cancel_flag);
                }
            }
            UserCommand::CancelBatch => {
                self.dialogs.batch_dialog_open = false;
            }
            UserCommand::SelectTagFilter(tag) => {
                self.tags.selected_tag = tag;
            }
            UserCommand::ClearAgentSession => {
                self.agent_panel_state.show_results = false;
                self.agent_panel_state.scroll_to_id = None;
                self.agent.clear_history();
                self.agent.set_response(String::new());
                self.agent.set_thinking(String::new());
                self.agent_transcript.reset();
                if self.agent.state().running {
                    self.agent.cancel();
                }
            }
            UserCommand::ApplyTaskToggles { toggles } => {
                for (idx, checked) in toggles {
                    crate::markdown::apply_task_toggle(
                        &mut self.agent_transcript.content,
                        idx,
                        checked,
                    );
                }
            }
            UserCommand::ClearCommandInput => {
                self.agent_panel_state.command_input.clear();
            }
            UserCommand::ToggleDebugWindow(show) => {
                self.agent_panel_state.show_debug_window = show;
            }
            UserCommand::ClearDebugEntries => {
                self.agent.clear_debug_entries();
            }
            UserCommand::SetDebugJsonRows(rows) => {
                self.agent_panel_state.debug_json_rows = rows;
            }
            UserCommand::SetDebugSearchText(text) => {
                self.agent_panel_state.debug_search_text = text;
            }
            UserCommand::SetDebugAutoScroll(auto) => {
                self.agent_panel_state.debug_auto_scroll = auto;
            }
        }
    }
    /// Apply an [`OptionsUpdate`](crate::ui::options::OptionsUpdate) from the
    /// Options dialog: preserve all untouched configuration fields, clear a
    /// stale chat model selection if its key was removed, persist through the
    /// injected [`ConfigStorageHandler`](crate::config::ConfigStorageHandler)
    /// ([RUST-024]), and propagate live state to subsystems.
    fn apply_options_update(&mut self, update: crate::ui::options::OptionsUpdate) {
        let mut new_config = self.config.clone();
        new_config.models = update.models;
        new_config.searxng_url = update.searxng_url;
        new_config.jmap_clients = update.jmap_clients;
        new_config.caldav_clients = update.caldav_clients;
        new_config.content_libraries = update.content_libraries;
        new_config.inline_editor_enabled = update.inline_editor_enabled;
        new_config.table_width_strategy = update.table_width_strategy;

        if new_config
            .selected_chat_model
            .as_deref()
            .is_some_and(|selected| !new_config.models.contains_key(selected))
        {
            new_config.selected_chat_model = None;
        }

        if let Err(e) = self.config_storage.save_config(&new_config) {
            tracing::error!(
                error_code = crate::error_codes::config::SAVE_FAILED,
                error = %e,
                "failed to persist AppConfig after saving options"
            );
        }

        let previous_roots: std::collections::HashSet<std::path::PathBuf> = self
            .content_libraries
            .iter()
            .map(|lib| std::path::PathBuf::from(&lib.root_folder))
            .collect();

        self.agent.set_agent_config(new_config.to_agent_config());
        self.inline_editor_enabled = new_config.inline_editor_enabled;
        self.content_libraries = new_config.content_libraries.clone();
        let mut watch_errors: Vec<(std::path::PathBuf, String)> = Vec::new();
        if let Some(watcher) = &mut self._watcher {
            use notify::Watcher;
            for lib in &self.content_libraries {
                let root_path = std::path::PathBuf::from(&lib.root_folder);
                if !previous_roots.contains(&root_path)
                    && root_path.is_dir()
                    && let Err(error) = watcher.watch(&root_path, notify::RecursiveMode::Recursive)
                {
                    watch_errors.push((root_path, error.to_string()));
                }
            }
        }
        for (root_path, error) in watch_errors {
            self.log_file_operation_error(
                "FILE-4006",
                &format!("Failed to watch {}", root_path.display()),
                &error,
            );
        }
        self.selection.tree_dirty = true;
        self.dialogs.batch_dialog_config.available_dirs = new_config
            .content_libraries
            .iter()
            .map(|lib| std::path::PathBuf::from(&lib.root_folder))
            .collect();
        self.dialogs.batch_dialog_config.available_dir_labels = new_config
            .content_libraries
            .iter()
            .map(|lib| lib.name.clone())
            .collect();
        self.dialogs.options_dialog_open = false;
        self.config = new_config;
    }
}

#[cfg(test)]
#[path = "command_executor_tests.rs"]
mod tests;
