//! Centralised modal-dialog state — open/closed flags and temporary inputs for every dialog in the application.
//!
//! Unit tests live in the sibling `dialogs_tests.rs` sidecar.

use crate::agent::batch::types::{BatchDialogConfig, BatchHandle};
use std::collections::HashMap;
use std::path::PathBuf;

/// Tracks the OAuth 2.1 authorization-flow state for a single MCP
/// server. Rendered in the Tools dialog to prevent double-spawning
/// and to show an in-progress label on the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthFlowStatus {
    /// A background thread is running the flow.
    InProgress,
}

/// Manager for all modal dialogs in the application.
///
/// Responsibilities:
/// - Owns all dialog state (open/closed flags, temporary inputs)
/// - Provides methods to show each modal type
/// - Handles dialog-specific logic and callbacks
///
/// This extraction reduces `FastMdApp` by ~10 fields and consolidates
/// modal interactions into a single, cohesive module.
pub struct Dialogs {
    // Move dialog
    pub move_dialog_open: bool,
    pub file_to_move: Option<PathBuf>,
    pub selected_move_folder: Option<PathBuf>,

    // Create directory dialog
    pub create_dir_dialog_open: bool,
    pub create_dir_parent: Option<PathBuf>,
    pub create_dir_name: String,

    // Create document dialog
    pub create_document_dialog_open: bool,
    pub create_document_parent: Option<PathBuf>,
    pub create_document_name: String,

    // Rename dialog
    pub rename_dialog_open: bool,
    pub file_to_rename: Option<PathBuf>,
    pub rename_new_name: String,

    // Batch processing dialog
    pub batch_dialog_open: bool,
    pub batch_dialog_config: BatchDialogConfig,
    pub batch_handle: Option<BatchHandle>,
    pub batch_cancel_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,

    // Tools dialog (UI-051)
    pub tools_dialog_open: bool,

    // About dialog
    pub about_dialog_open: bool,

    // Options dialog
    /// Whether the application Options dialog is open.
    pub options_dialog_open: bool,

    // Find dialog (Ctrl+F)
    /// Whether the in-document find dialog is open.
    pub find_dialog_open: bool,
    /// Current search query in the in-document find dialog.
    pub find_query: String,
    /// Zero-based index of the currently active match in the document.
    pub find_match_index: usize,
    /// Whether the find input should request focus on the next frame.
    pub find_focus_requested: bool,

    // OAuth in-flight state (MCP-021)
    /// Per-server OAuth flow status. Present (InProgress) while the
    /// background thread running `McpClients::authenticate` is
    /// alive. Removed when the thread sends `McpAuthEvent::Completed`.
    pub oauth_status: HashMap<String, OAuthFlowStatus>,

    // LLM subscription OAuth state
    /// Per-provider LLM OAuth flow status. Present (`InProgress`) while the
    /// background thread running interactive sign-in is alive. Removed when
    /// `LlmAuthEvent::Completed` arrives.
    pub llm_oauth_status: HashMap<String, OAuthFlowStatus>,
    /// Per-provider cached signed-in flag refreshed on startup, config
    /// arrival, sign-in completion, and sign-out.
    pub llm_signed_in: HashMap<String, bool>,
}

impl Dialogs {
    /// Create a new, empty dialog manager.
    pub fn new() -> Self {
        Self {
            move_dialog_open: false,
            file_to_move: None,
            selected_move_folder: None,

            create_dir_dialog_open: false,
            create_dir_parent: None,
            create_dir_name: String::new(),

            create_document_dialog_open: false,
            create_document_parent: None,
            create_document_name: String::new(),

            rename_dialog_open: false,
            file_to_rename: None,
            rename_new_name: String::new(),

            batch_dialog_open: false,
            batch_dialog_config: BatchDialogConfig::default(),
            batch_handle: None,
            batch_cancel_flag: None,

            tools_dialog_open: false,
            about_dialog_open: false,
            options_dialog_open: false,

            find_dialog_open: false,
            find_query: String::new(),
            find_match_index: 0,
            find_focus_requested: false,

            oauth_status: HashMap::new(),
            llm_oauth_status: HashMap::new(),
            llm_signed_in: HashMap::new(),
        }
    }

    /// Mark the OAuth flow for `server` as in-progress. Called just
    /// before the background thread is spawned.
    pub fn set_oauth_in_progress(&mut self, server: &str) {
        self.oauth_status
            .insert(server.to_owned(), OAuthFlowStatus::InProgress);
    }

    /// Clear the in-progress flag for `server`. Called when the
    /// background thread sends `McpAuthEvent::Completed`.
    pub fn set_oauth_idle(&mut self, server: &str) {
        self.oauth_status.remove(server);
    }

    /// Returns `true` while the OAuth background thread for `server`
    /// is still running.
    pub fn is_oauth_in_progress(&self, server: &str) -> bool {
        matches!(
            self.oauth_status.get(server),
            Some(OAuthFlowStatus::InProgress)
        )
    }

    /// Mark the LLM OAuth flow for `provider` as in-progress. Called just
    /// before the background sign-in thread is spawned.
    pub fn set_llm_oauth_in_progress(&mut self, provider: &str) {
        self.llm_oauth_status
            .insert(provider.to_owned(), OAuthFlowStatus::InProgress);
    }

    /// Clear the in-progress flag for `provider`. Called when the background
    /// thread emits `LlmAuthEvent::Completed`.
    pub fn set_llm_oauth_idle(&mut self, provider: &str) {
        self.llm_oauth_status.remove(provider);
    }

    /// Returns `true` while the LLM OAuth sign-in thread for `provider` is
    /// still running.
    pub fn is_llm_oauth_in_progress(&self, provider: &str) -> bool {
        matches!(
            self.llm_oauth_status.get(provider),
            Some(OAuthFlowStatus::InProgress)
        )
    }

    /// Record whether `provider` currently has a stored LLM OAuth session.
    pub fn set_llm_signed_in(&mut self, provider: &str, signed_in: bool) {
        self.llm_signed_in.insert(provider.to_owned(), signed_in);
    }

    /// Returns `true` when `provider` is known to have a stored LLM OAuth
    /// session.
    pub fn is_llm_signed_in(&self, provider: &str) -> bool {
        self.llm_signed_in.get(provider).copied().unwrap_or(false)
    }
}

impl Default for Dialogs {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "dialogs_tests.rs"]
mod tests;
