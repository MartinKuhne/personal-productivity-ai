//! Tests for `AgentPanelState` default construction.

use super::*;

#[test]
fn test_panel_state_defaults() {
    let state = AgentPanelState::new();
    assert!(!state.show_results);
    assert!(!state.show_debug_window);
    assert!(state.debug_auto_scroll);
    assert!(state.debug_search_text.is_empty());
    assert_eq!(state.debug_json_rows, 8);
    assert!(state.command_input.is_empty());
    assert!(state.scroll_to_id.is_none());
    assert!(state.active_session_id.is_none());
}

#[test]
fn test_panel_state_default_eq_new() {
    assert!(AgentPanelState::default().command_input.is_empty());
    assert!(AgentPanelState::default().prompt_history.is_empty());
}

#[test]
fn test_prompt_history_recall_walks_back_and_restores_draft() {
    let mut history = PromptHistory::new();
    assert_eq!(history.recall_previous("draft"), None);
    assert_eq!(history.recall_next(), None);

    history.push("first prompt");
    history.push("second prompt");
    assert_eq!(history.entries(), &["first prompt", "second prompt"]);

    assert_eq!(
        history.recall_previous("live draft"),
        Some("second prompt".to_string())
    );
    assert_eq!(history.cursor(), Some(1));

    assert_eq!(
        history.recall_previous("second prompt edited"),
        Some("first prompt".to_string())
    );
    assert_eq!(history.cursor(), Some(0));

    // At the oldest entry, further ArrowUp is a no-op.
    assert_eq!(history.recall_previous("first prompt"), None);
    assert_eq!(history.cursor(), Some(0));

    // Stored prompts remain unchanged across recalls and edits.
    assert_eq!(history.entries(), &["first prompt", "second prompt"]);

    assert_eq!(history.recall_next(), Some("second prompt".to_string()));
    assert_eq!(history.cursor(), Some(1));

    assert_eq!(history.recall_next(), Some("live draft".to_string()));
    assert_eq!(history.cursor(), None);
    assert_eq!(history.recall_next(), None);
}

#[test]
fn test_prompt_history_push_ignores_blank_and_collapses_consecutive_dupes() {
    let mut history = PromptHistory::new();
    history.push("   ");
    history.push("");
    assert!(history.is_empty());

    history.push("alpha");
    history.push("alpha  ");
    history.push("beta");
    history.push("alpha");
    assert_eq!(history.entries(), &["alpha", "beta", "alpha"]);
}

#[test]
fn test_prompt_history_enforces_max_capacity_and_filters_on_load() {
    let mut entries: Vec<String> = (0..MAX_PROMPT_HISTORY + 10)
        .map(|i| format!("prompt-{i}"))
        .collect();
    entries.insert(0, "   ".to_string());

    let mut history = PromptHistory::from_entries(entries);
    assert_eq!(history.entries().len(), MAX_PROMPT_HISTORY);
    assert_eq!(
        history.entries().first().map(String::as_str),
        Some("prompt-10")
    );
    assert_eq!(
        history.entries().last().map(String::as_str),
        Some("prompt-109")
    );

    history.push("prompt-110");
    assert_eq!(history.entries().len(), MAX_PROMPT_HISTORY);
    assert_eq!(
        history.entries().first().map(String::as_str),
        Some("prompt-11")
    );
    assert_eq!(
        history.entries().last().map(String::as_str),
        Some("prompt-110")
    );
}
