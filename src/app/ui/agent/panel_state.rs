//! UI-owned panel state for the agent panel — widget toggles, scroll target,
//! and command input that live on the UI layer, not the agent domain.
//!
//! Unit tests live in the sibling `panel_state_tests.rs` sidecar.

use uuid::Uuid;

/// Maximum number of submitted prompts retained in [`PromptHistory`].
pub const MAX_PROMPT_HISTORY: usize = 100;

/// Ordered history of previously submitted agent prompts with non-destructive
/// Up/Down recall cursor and preserved live draft.
///
/// Entries are ordered oldest-first so `entries.last()` is the most recently
/// submitted prompt. Recalling never mutates or removes entries from
/// `entries`, and editing the recalled text in the prompt box does not alter
/// the stored entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PromptHistory {
    entries: Vec<String>,
    cursor: Option<usize>,
    draft: String,
}

impl PromptHistory {
    /// Create an empty prompt history.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reconstruct history from persisted entries (oldest first), keeping at
    /// most [`MAX_PROMPT_HISTORY`] of the newest non-empty entries.
    #[must_use]
    pub fn from_entries(entries: Vec<String>) -> Self {
        let mut cleaned: Vec<String> = entries
            .into_iter()
            .filter(|entry| !entry.trim().is_empty())
            .collect();
        if cleaned.len() > MAX_PROMPT_HISTORY {
            let excess = cleaned.len() - MAX_PROMPT_HISTORY;
            cleaned.drain(..excess);
        }
        Self {
            entries: cleaned,
            cursor: None,
            draft: String::new(),
        }
    }

    /// Read-only view of stored prompts, ordered oldest to newest.
    #[must_use]
    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    /// Whether any prompts have been recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Current recall cursor (`None` when editing the live draft).
    #[must_use]
    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    /// Record a submitted prompt and reset recall navigation to the live draft.
    ///
    /// Whitespace-only prompts are ignored. Consecutive duplicates are
    /// collapsed so pressing ArrowUp twice steps to a distinct earlier prompt.
    pub fn push(&mut self, prompt: &str) {
        let trimmed = prompt.trim();
        if !trimmed.is_empty() && self.entries.last().map(String::as_str) != Some(trimmed) {
            self.entries.push(trimmed.to_string());
            if self.entries.len() > MAX_PROMPT_HISTORY {
                let excess = self.entries.len() - MAX_PROMPT_HISTORY;
                self.entries.drain(..excess);
            }
        }
        self.reset_navigation();
    }

    /// Step backward (ArrowUp) to the previous prompt.
    ///
    /// On the first step from the live draft (`cursor == None`), captures
    /// `current_input` so ArrowDown past the newest entry restores it.
    /// Returns `None` when history is empty or already at the oldest entry.
    pub fn recall_previous(&mut self, current_input: &str) -> Option<String> {
        if self.entries.is_empty() {
            return None;
        }
        match self.cursor {
            None => {
                self.draft = current_input.to_string();
                let idx = self.entries.len() - 1;
                self.cursor = Some(idx);
                Some(self.entries[idx].clone())
            }
            Some(0) => None,
            Some(idx) => {
                let next_idx = idx - 1;
                self.cursor = Some(next_idx);
                Some(self.entries[next_idx].clone())
            }
        }
    }

    /// Step forward (ArrowDown) toward newer prompts, restoring the saved draft
    /// when stepping past the newest history entry.
    ///
    /// Returns `None` when not currently browsing history (`cursor == None`).
    pub fn recall_next(&mut self) -> Option<String> {
        let idx = self.cursor?;
        if idx + 1 < self.entries.len() {
            let next_idx = idx + 1;
            self.cursor = Some(next_idx);
            Some(self.entries[next_idx].clone())
        } else {
            self.cursor = None;
            Some(std::mem::take(&mut self.draft))
        }
    }

    /// Reset recall navigation back to the live draft without clearing stored
    /// prompts.
    pub fn reset_navigation(&mut self) {
        self.cursor = None;
        self.draft.clear();
    }
}

/// Pure UI view state for the agent panel, owned by `AppOrchestrator`.
///
/// Keeping these fields here — rather than on the agent-domain structs
/// (`AgentSession` / `AgentState`) — keeps the agent layer free of UI
/// widget state.
pub struct AgentPanelState {
    /// Whether the agent results panel is visible.
    pub show_results: bool,
    /// Whether the debug window is open.
    pub show_debug_window: bool,
    /// Auto-scroll the debug window to the bottom.
    pub debug_auto_scroll: bool,
    /// Search filter text for the debug window.
    pub debug_search_text: String,
    /// The user's command input text.
    pub command_input: String,
    /// History of submitted prompts for Up/Down recall in the prompt field.
    pub prompt_history: PromptHistory,
    /// Stable string id of the heading the agent-results panel should
    /// scroll to. The UI layer maps it to an `Id` at render time.
    pub scroll_to_id: Option<String>,
    /// Number of JSON rows to show in the debug window's expanded entry view.
    pub debug_json_rows: usize,
    /// Active session identity (UI tracks which session to render).
    pub active_session_id: Option<Uuid>,
}

impl Default for AgentPanelState {
    fn default() -> Self {
        Self {
            show_results: false,
            show_debug_window: false,
            debug_auto_scroll: true,
            debug_search_text: String::new(),
            debug_json_rows: 8,
            command_input: String::new(),
            prompt_history: PromptHistory::new(),
            scroll_to_id: None,
            active_session_id: None,
        }
    }
}

impl AgentPanelState {
    /// Create a new `AgentPanelState` with default values.
    pub fn new() -> Self {
        Self::default()
    }
}

// ---------------------------------------------------------------------------
// Tests live in the sibling `panel_state_tests.rs` sidecar.
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "panel_state_tests.rs"]
mod tests;
