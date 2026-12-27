//! Sidecar tests for [`crate::ui_iced::agent::panel_state`] (UI-048).
//!
//! Covers the turn→render-model mapping (user vs assistant, Markdown
//! passthrough, the `**User:** ` marker convention), the UI-048
//! thinking-delimiter gate, and the waiting-for-first-response decision.
//!
//! Fixtures build plain strings and view models directly — no files, no bus,
//! no agent threads and no user paths ([RUST-006]).

use crate::ui::strings;

use super::{
    AgentPanelViewModel, AgentTranscriptCache, TranscriptTurn, TurnRole, split_user_turn,
    thinking_section_visible, transcript_is_empty, turns_from_content, waiting_for_first_response,
};
use crate::ui_iced::agent::test_support::base_vm;

// ---------------------------------------------------------------------------
// split_user_turn
// ---------------------------------------------------------------------------

#[test]
fn split_user_turn_recognises_marker_at_start() {
    let (user, rest) = split_user_turn("**User:** do the thing\n\nAssistant reply").unwrap();
    assert_eq!(user, "do the thing");
    assert_eq!(rest, "Assistant reply");
}

#[test]
fn split_user_turn_with_no_trailing_blank_line() {
    let (user, rest) = split_user_turn("**User:** just a prompt").unwrap();
    assert_eq!(user, "just a prompt");
    assert_eq!(rest, "");
}

#[test]
fn split_user_turn_returns_none_without_marker() {
    assert!(split_user_turn("plain assistant prose").is_none());
}

#[test]
fn split_user_turn_ignores_mid_line_marker() {
    // The marker is not at a paragraph start, so it is not a turn boundary.
    assert!(split_user_turn("see the **User:** field here").is_none());
}

#[test]
fn split_user_turn_trims_the_prompt() {
    let (user, _rest) = split_user_turn("**User:**   padded   \n\nx").unwrap();
    assert_eq!(user, "padded");
}

// ---------------------------------------------------------------------------
// turns_from_content — the turn→render-model mapping
// ---------------------------------------------------------------------------

#[test]
fn turns_from_empty_content_is_empty() {
    assert!(turns_from_content("").is_empty());
    assert!(turns_from_content("   \n\n  ").is_empty());
}

#[test]
fn turns_from_pure_assistant_content_passthrough() {
    let turns = turns_from_content("Hello **world**\n\n- a list");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].role(), TurnRole::Assistant);
    assert_eq!(turns[0].text(), "Hello **world**\n\n- a list");
    // The assistant turn carries parsed items for the view.
    match &turns[0] {
        TranscriptTurn::Assistant { items, markdown } => {
            assert_eq!(markdown, "Hello **world**\n\n- a list");
            assert!(!items.is_empty(), "assistant turn must own parsed items");
        }
        TranscriptTurn::User { .. } => panic!("expected assistant turn"),
    }
}

#[test]
fn turns_from_continuation_splits_user_and_assistant() {
    let content = format!("\n\n{}do it\n\nDone.\n", strings::AGENT_USER_TURN_MARKER);
    let turns = turns_from_content(&content);
    assert_eq!(turns.len(), 2);
    assert!(turns[0].is_user());
    assert_eq!(turns[0].text(), "do it");
    assert_eq!(turns[1].role(), TurnRole::Assistant);
    assert_eq!(turns[1].text(), "Done.\n");
}

#[test]
fn turns_interleave_leading_assistant_then_user_then_assistant() {
    let content = format!(
        "intro line\n\n{}question\n\nanswer",
        strings::AGENT_USER_TURN_MARKER
    );
    let turns = turns_from_content(&content);
    assert_eq!(
        turns.iter().map(|t| t.role()).collect::<Vec<_>>(),
        vec![TurnRole::Assistant, TurnRole::User, TurnRole::Assistant]
    );
    // The leading assistant span keeps the injected separator's newlines —
    // harmless paragraph whitespace for the Markdown renderer.
    assert_eq!(turns[0].text(), "intro line\n\n");
    assert_eq!(turns[1].text(), "question");
    assert_eq!(turns[2].text(), "answer");
}

#[test]
fn turns_drop_blank_assistant_spans() {
    // Two adjacent markers with only whitespace between them produce no
    // empty assistant turn in between.
    let content = format!(
        "{}one\n\n\n\n{}two\n\nend",
        strings::AGENT_USER_TURN_MARKER,
        strings::AGENT_USER_TURN_MARKER
    );
    let turns = turns_from_content(&content);
    // User(one), User(two), Assistant(end) — no blank assistant between.
    assert_eq!(
        turns.iter().map(|t| t.role()).collect::<Vec<_>>(),
        vec![TurnRole::User, TurnRole::User, TurnRole::Assistant]
    );
}

#[test]
fn turns_keep_truncation_marker_in_assistant_span() {
    // The bus-lag truncation marker is ordinary text in the buffer and must
    // ride along inside an assistant span (the bus-lag loss notice).
    let marker = crate::orchestrator::LAG_TRUNCATION_MARKER;
    let turns = turns_from_content(&format!("before\n\n{marker}\n\nafter"));
    assert_eq!(turns.len(), 1);
    assert!(turns[0].text().contains(marker));
}

// ---------------------------------------------------------------------------
// TranscriptTurn helpers
// ---------------------------------------------------------------------------

#[test]
fn transcript_turn_assistant_parses_items() {
    let turn = TranscriptTurn::assistant("**bold** and `code`");
    assert_eq!(turn.role(), TurnRole::Assistant);
    assert!(!turn.is_user());
    match &turn {
        TranscriptTurn::Assistant { items, markdown } => {
            assert_eq!(markdown, "**bold** and `code`");
            assert!(!items.is_empty());
        }
        TranscriptTurn::User { .. } => panic!("expected assistant turn"),
    }
}

#[test]
fn transcript_turn_user_helpers() {
    let turn = TranscriptTurn::User {
        text: "hi".to_string(),
    };
    assert!(turn.is_user());
    assert_eq!(turn.role(), TurnRole::User);
    assert_eq!(turn.text(), "hi");
}

// ---------------------------------------------------------------------------
// UI-048 thinking gate
// ---------------------------------------------------------------------------

#[test]
fn thinking_gate_empty_vs_nonempty() {
    assert!(!thinking_section_visible(""));
    assert!(thinking_section_visible("some reasoning"));
}

#[test]
fn transcript_is_empty_only_when_no_turns_and_no_thinking() {
    assert!(transcript_is_empty(&[], ""));
    assert!(!transcript_is_empty(&[], "thinking"));
    assert!(!transcript_is_empty(
        &[TranscriptTurn::User { text: "q".into() }],
        ""
    ));
}

// ---------------------------------------------------------------------------
// waiting_for_first_response
// ---------------------------------------------------------------------------

#[test]
fn waiting_when_running_with_no_turns() {
    assert!(waiting_for_first_response(&[], true));
}

#[test]
fn waiting_when_running_with_trailing_user_turn() {
    let turns = vec![
        TranscriptTurn::assistant("prior answer"),
        TranscriptTurn::User {
            text: "new question".into(),
        },
    ];
    assert!(waiting_for_first_response(&turns, true));
}

#[test]
fn not_waiting_when_assistant_output_present() {
    let turns = vec![
        TranscriptTurn::User { text: "q".into() },
        TranscriptTurn::assistant("a"),
    ];
    assert!(!waiting_for_first_response(&turns, true));
}

#[test]
fn never_waiting_when_idle() {
    assert!(!waiting_for_first_response(&[], false));
    assert!(!waiting_for_first_response(
        &[TranscriptTurn::User { text: "q".into() }],
        false
    ));
}

// ---------------------------------------------------------------------------
// AgentPanelViewModel helpers (constructed directly, no FastMdApp)
// ---------------------------------------------------------------------------

#[test]
fn vm_show_thinking_tracks_thinking_field() {
    let mut vm = base_vm();
    assert!(!vm.show_thinking());
    vm.thinking = "reasoning".to_string();
    assert!(vm.show_thinking());
}

#[test]
fn vm_is_empty_tracks_turns_and_thinking() {
    let mut vm = base_vm();
    assert!(vm.is_empty());
    std::sync::Arc::make_mut(&mut vm.turns).push(TranscriptTurn::User { text: "q".into() });
    assert!(!vm.is_empty());
}

#[test]
fn vm_waiting_for_response_delegates_to_helper() {
    let mut vm = base_vm();
    vm.running = true;
    assert!(vm.waiting_for_response());
    std::sync::Arc::make_mut(&mut vm.turns).push(TranscriptTurn::assistant("answer"));
    assert!(!vm.waiting_for_response());
}

#[test]
fn vm_with_thinking_expanded_overrides_field() {
    let vm = base_vm().with_thinking_expanded(false);
    assert!(!vm.thinking_expanded);
    let vm = vm.with_thinking_expanded(true);
    assert!(vm.thinking_expanded);
}

// ---------------------------------------------------------------------------
// from_app — always-visible right-pane agent dialog & context snapshot
// ---------------------------------------------------------------------------

#[test]
fn from_app_stays_visible_with_empty_transcript() {
    let mut app = crate::ui::FastMdApp::empty_state(crate::config::AppConfig::default());
    app.orchestrator.agent_panel_state.show_results = false;

    let vm = AgentPanelViewModel::from_app(&app);

    assert!(vm.visible, "the right-pane agent dialog is always visible");
    assert!(vm.turns.is_empty());
    assert!(vm.thinking.is_empty());
    assert_eq!(vm.prompt_prefix, ">");
    assert_eq!(vm.file_context, None);
}

#[test]
fn from_app_populates_transcript_and_context_even_when_show_results_is_false() {
    let mut app = crate::ui::FastMdApp::empty_state(crate::config::AppConfig::default());
    app.orchestrator.agent_panel_state.show_results = false;
    app.orchestrator.agent_transcript.content =
        "**User:** question\n\nAn assistant answer.".to_string();
    app.orchestrator.agent_transcript.thinking = "deep thought".to_string();
    app.selection_mut().selected_dir = Some(std::path::PathBuf::from("workspace/notes"));
    let tab = std::path::PathBuf::from("workspace/notes/note.md");
    app.orchestrator.tabs.tabs.push(tab.clone());
    app.selection_mut().selected_file = Some(tab);

    let vm = AgentPanelViewModel::from_app(&app);

    assert!(vm.visible);
    assert_eq!(vm.turns.len(), 2, "always-visible panel parses both turns");
    assert_eq!(vm.thinking, "deep thought");
    assert!(vm.prompt_prefix.ends_with(" >"));
    assert_eq!(
        vm.file_context,
        Some((
            "note.md".to_string(),
            hoarfrost::token::typography::MIN_SIZE
        ))
    );
}

#[test]
fn from_app_snapshots_command_input_into_the_prompt_model() {
    let mut app = crate::ui::FastMdApp::empty_state(crate::config::AppConfig::default());
    app.orchestrator.agent_panel_state.command_input = "draft prompt".to_string();

    let vm = AgentPanelViewModel::from_app(&app);

    assert_eq!(vm.command_input.value, "draft prompt");
    assert_eq!(vm.command_input.placeholder, strings::COMMAND_INPUT_HINT);
    assert!(!vm.command_input.clearable);
}

#[test]
fn transcript_cache_reuses_parsed_turns_until_content_changes() {
    let mut cache = AgentTranscriptCache::default();
    assert_eq!(cache.rebuild_count(), 0);
    assert_eq!(cache.incremental_update_count(), 0);

    // First empty parse populates the cache once and then hits.
    let empty1 = cache.get_or_parse("");
    assert!(empty1.is_empty());
    assert_eq!(cache.rebuild_count(), 1);
    let empty2 = cache.get_or_parse("");
    assert!(empty2.is_empty());
    assert!(std::sync::Arc::ptr_eq(&empty1, &empty2));
    assert_eq!(cache.rebuild_count(), 1);

    // Transitioning from empty to initial content performs a full build.
    let turns = cache.get_or_parse("**User:** hi\n\nhello **world**");
    assert_eq!(turns.len(), 2);
    assert_eq!(cache.rebuild_count(), 2);
    assert_eq!(cache.incremental_update_count(), 0);

    // Repeated identical content is a cache hit returning the same Arc.
    let turns2 = cache.get_or_parse("**User:** hi\n\nhello **world**");
    assert!(std::sync::Arc::ptr_eq(&turns, &turns2));
    assert_eq!(cache.incremental_update_count(), 0);

    // Returning to empty triggers a full rebuild and clears cached turns.
    assert!(cache.get_or_parse("").is_empty());
    assert_eq!(cache.rebuild_count(), 3);
}

#[test]
fn transcript_cache_streams_tail_incrementally_and_rebuilds_on_rewrite() {
    let mut cache = AgentTranscriptCache::default();

    let first = cache.get_or_parse("**User:** list tasks\n\n- [ ] one");
    assert_eq!(first.len(), 2);
    assert_eq!(cache.rebuild_count(), 1);
    assert_eq!(cache.incremental_update_count(), 0);

    // Streaming token deltas reuse finalized turn and advance only the active tail.
    let streamed = cache.get_or_parse("**User:** list tasks\n\n- [ ] one\n- [ ] two");
    assert_eq!(streamed.len(), 2);
    assert_eq!(cache.rebuild_count(), 1);
    assert_eq!(cache.incremental_update_count(), 1);
    assert_eq!(streamed[0].text(), "list tasks");
    assert_eq!(streamed[1].text(), "- [ ] one\n- [ ] two");

    // In-place rewrite (ApplyTaskToggles) falls back to full rebuild.
    let toggled = cache.get_or_parse("**User:** list tasks\n\n- [x] one\n- [ ] two");
    assert_eq!(toggled.len(), 2);
    assert_eq!(cache.rebuild_count(), 2);
    assert_eq!(toggled[1].text(), "- [x] one\n- [ ] two");

    // Revision-aware hit returns the exact Arc without re-comparing content.
    let r1 = cache.get_or_parse_with_revision(7, "**User:** list tasks\n\n- [x] one\n- [ ] two");
    let r2 = cache.get_or_parse_with_revision(7, "**User:** list tasks\n\n- [x] one\n- [ ] two");
    assert!(std::sync::Arc::ptr_eq(&r1, &r2));
}

#[test]
fn from_app_with_turns_uses_supplied_turns() {
    let mut app = crate::ui::FastMdApp::empty_state(crate::config::AppConfig::default());
    app.orchestrator.agent_transcript.content = "ignored raw content".to_string();

    let supplied = crate::ui_iced::agent::panel_state::share_turns(vec![TranscriptTurn::User {
        text: "supplied".to_string(),
    }]);
    let vm = AgentPanelViewModel::from_app_with_turns(&app, supplied);

    assert_eq!(vm.turns.len(), 1);
    assert!(vm.turns[0].is_user());
    assert_eq!(vm.turns[0].text(), "supplied");
}

#[test]
fn transcript_cache_handles_partial_fences_links_utf8_empty_and_truncation() {
    let mut cache = AgentTranscriptCache::default();

    // Partial fence arriving across chunks.
    let s1 = "Here is code:\n```ru";
    let t1 = cache.get_or_parse(s1);
    assert_eq!(t1.len(), 1);
    let s2 = "Here is code:\n```rust\nlet x = \"café\";\n";
    let t2 = cache.get_or_parse(s2);
    assert_eq!(t2.len(), 1);
    let s3 = "Here is code:\n```rust\nlet x = \"café\";\n```\nSee [doc";
    let t3 = cache.get_or_parse(s3);
    assert_eq!(t3.len(), 1);
    let s4 =
        "Here is code:\n```rust\nlet x = \"café\";\n```\nSee [docs](https://example.com) 日本語";
    let t4 = cache.get_or_parse(s4);
    assert_eq!(t4.len(), 1);
    assert_eq!(t4[0].text(), s4);
    assert!(cache.incremental_update_count() >= 3);

    // Repeating identical chunk is a cache hit.
    let t4_again = cache.get_or_parse(s4);
    assert!(std::sync::Arc::ptr_eq(&t4, &t4_again));

    // Truncation (shorter string) triggers safe full rebuild without panic.
    let before_rebuilds = cache.rebuild_count();
    let shorter = "Short";
    let t5 = cache.get_or_parse(shorter);
    assert_eq!(t5.len(), 1);
    assert_eq!(t5[0].text(), shorter);
    assert_eq!(cache.rebuild_count(), before_rebuilds + 1);
}
