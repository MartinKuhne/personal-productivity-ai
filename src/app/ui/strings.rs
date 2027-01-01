//! Centralised user interface text strings and display constants for FastMD.
//!
//! Unit tests live in the sibling `strings_tests.rs` sidecar.

// Top Panel
/// Application title displayed in the top toolbar.
/// The Document + Bolt logo is rendered separately via
/// [`crate::ui_iced::logo::logo_mark`]; the title itself is plain text so it
/// remains searchable and accessible.
pub const APP_TITLE: &str = "FastMD AI";

/// Title of the OS window title bar ("FastMD AI").
/// The three identity strings — the toolbar's [`APP_TITLE`], this window title
/// and the About dialog's [`ABOUT_APP_NAME`] — all read
/// "FastMD AI"; they stay separate constants because each band may one day need
/// its own wording, not because they differ today.
pub const WINDOW_TITLE: &str = "FastMD AI";

/// Label for the batch prompt processing button.
pub const BATCH_BUTTON: &str = "Batch...";

/// Label for the batch prompt processing entry in the hamburger menu.
pub const MENU_BATCH: &str = "Batch...";

/// Label for the tools dialog button.
pub const TOOLS_BUTTON: &str = "Tools...";

/// Label for the tools dialog entry in the hamburger menu.
pub const MENU_TOOLS: &str = "Tools...";

/// Label for the options dialog entry in the hamburger menu ([UI-061e]).
pub const MENU_OPTIONS: &str = "Options...";

/// Title of the tools dialog modal.
pub const TOOLS_DIALOG_TITLE: &str = "Tools";

// ── About Dialog ───────────────────────────────────────────────────────────
/// Label for the about dialog entry in the hamburger menu.
pub const MENU_ABOUT: &str = "About FastMD...";

/// Title of the about dialog modal window.
pub const ABOUT_DIALOG_TITLE: &str = "About FastMD";

/// Application name displayed in the about dialog header.
pub const ABOUT_APP_NAME: &str = "FastMD AI";

/// Copyright notice displayed in the about dialog header.
pub const ABOUT_COPYRIGHT: &str = "Copyright (c) 2026 Martin Kuhne";

/// Label for the build branch in the about dialog.
pub const ABOUT_BRANCH_LABEL: &str = "Branch:";

/// Label for the commit hash in the about dialog.
pub const ABOUT_COMMIT_LABEL: &str = "Commit:";

/// Label for the build date in the about dialog.
pub const ABOUT_DATE_LABEL: &str = "Built:";

/// Header for the license section in the about dialog.
pub const ABOUT_LICENSE_HEADER: &str = "License";

/// Header for the attributions section in the about dialog.
pub const ABOUT_ATTRIBUTIONS_HEADER: &str = "Third-Party Attributions";

/// Tooltip explaining that clicking the commit hash copies the full hash.
pub const ABOUT_COPY_COMMIT_TOOLTIP: &str = "Click to copy full commit hash";

/// Prefix for the commit hash hover tooltip, followed by the full hash.
pub const ABOUT_FULL_COMMIT_PREFIX: &str = "Full commit:";

/// Tooltip notification shown when the commit hash has been copied.
pub const ABOUT_COPIED_NOTIFICATION: &str = "Commit hash copied to clipboard";

/// Fallback string when author metadata is not available.
pub const ABOUT_UNKNOWN_AUTHOR: &str = "Unknown";

/// Column header for crate name in the attributions list.
pub const ABOUT_COL_CRATE: &str = "Crate";

/// Column header for author(s) in the attributions list.
pub const ABOUT_COL_AUTHORS: &str = "Authors";

/// Column header for repository URL in the attributions list.
pub const ABOUT_COL_REPO: &str = "Repository";

/// `on_click` event name fired when the user clicks About FastMD from the hamburger menu.
pub const ABOUT_EVENT: &str = "about_button";

/// Label for the version row in the About window.
pub const ABOUT_VERSION_LABEL: &str = "Version:";

/// One-line product description shown in the About window.
/// Read from the `fastmd` package manifest description so the two can
/// never drift.
pub const ABOUT_DESCRIPTION: &str = env!("CARGO_PKG_DESCRIPTION");

/// Empty-state line for the attributions list.
pub const ABOUT_ATTRIBUTIONS_EMPTY: &str = "No third-party dependencies recorded.";

/// Formats the third-party dependency counter the About card renders above
/// its inline credits list.
pub fn format_attribution_count(count: usize) -> String {
    if count == 1 {
        format!("{count} direct third-party dependency")
    } else {
        format!("{count} direct third-party dependencies")
    }
}

/// Kind label for an internal (built-in) tool group row.
pub const TOOLS_KIND_INTERNAL: &str = "Internal";

/// Kind label for an MCP stdio (local subprocess) server tool group row.
pub const TOOLS_KIND_MCP_STDIO: &str = "MCP (stdio)";

/// Kind label for an MCP remote (SSE/HTTP) server tool group row.
pub const TOOLS_KIND_MCP_REMOTE: &str = "MCP (remote)";

/// Caption for the per-group tools list column header.
pub const TOOLS_LIST_COLUMN: &str = "Tools";

/// Caption for the per-group prompt char count column header.
pub const TOOLS_CHAR_COUNT_COLUMN: &str = "Prompt";

/// Chip shown beside a tool-group row's char count when every tool in the
/// group is `ReadOnly` and therefore parallel-safe ([UI-058], TOOL-020).
/// Informational only — a row without the chip is *not* marked unsafe.
pub const TOOLS_PARALLEL_CHIP: &str = "✓ parallel";

/// Button label that triggers the OAuth flow for an eligible MCP server.
pub const TOOLS_AUTH_BUTTON: &str = "Authenticate";

/// Button label while the OAuth flow is in flight.
pub const TOOLS_AUTH_RUNNING: &str = "Authenticating...";

/// Link on a group row to clear the recorded `last_error`.
pub const TOOLS_RESTART: &str = "Restart";

/// Link on an MCP group row to clear the `needs_auth` flag (i.e.
/// tell the manager to forget that the server once required auth).
pub const TOOLS_FORGET: &str = "Forget";

/// Caption for the tool-group name column header.
pub const TOOLS_GROUP_COLUMN: &str = "Group";

/// Caption for the tool-group kind column header.
pub const TOOLS_KIND_COLUMN: &str = "Kind";

/// Caption for the per-group actions column header.
pub const TOOLS_ACTIONS_COLUMN: &str = "Actions";

/// Marker glyph rendered on a tool-group row that carries a recorded error.
pub const TOOLS_ERROR_ICON: &str = "⚠";

/// Empty-state line shown when no tool group is registered at all.
pub const TOOLS_EMPTY_STATE: &str = "No tool groups registered.";

/// Format template for the Tools card's summary line.
///
/// A template with a named placeholder rather than a positional `{}`, so the
/// placeholder travels with the text and a reworded string cannot silently
/// break the substitution ([RUST-021]).
pub const TOOLS_GROUP_COUNT_TEMPLATE: &str = "{count} groups";

/// Summary line for a Tools card that lists exactly one group.
///
/// Its own constant rather than a de-pluralised template: stripping a
/// trailing `s` is the kind of rule that breaks the first time the copy is
/// reworded.
pub const TOOLS_GROUP_COUNT_ONE: &str = "1 group";

/// Summary line for the Tools card's title band, listing `count` groups.
///
/// Singular for one, plural otherwise. The empty case is *not* this
/// helper's business — the card shows [`TOOLS_EMPTY_STATE`] instead.
#[must_use]
pub fn tools_group_count(count: usize) -> String {
    if count == 1 {
        TOOLS_GROUP_COUNT_ONE.to_string()
    } else {
        TOOLS_GROUP_COUNT_TEMPLATE.replace("{count}", &count.to_string())
    }
}

/// Tooltip on the Tools card's title-band `×` control.
///
/// The [`ICON_CLOSE`] glyph is icon-only, so the tooltip is the only place
/// its label exists (`UIF-ATOM-001`'s icon-only cell).
pub const TOOLS_CLOSE_TOOLTIP: &str = "Close";

/// Formats one recorded tool-group error for display as `Kind: message`.
#[must_use]
pub fn format_tool_group_error(kind: &str, message: &str) -> String {
    format!("{kind}: {message}")
}

/// Banner button that re-runs the action that failed (`UIF-MOD-003`'s
/// `Recovery::Retry`).
pub const TOOLS_RETRY_BUTTON: &str = "Retry";

/// Card-level banner line for a failed MCP authentication, naming the
/// server the flow was for.
#[must_use]
pub fn format_tools_auth_error(server: &str) -> String {
    format!("Authentication for {server} failed.")
}

/// Label for selecting all tags in the tag filter combobox.
pub const TAG_FILTER_ALL: &str = "All";

/// ID salt for the tag filter combobox.
pub const TAG_FILTER_ID_SALT: &str = "tag_combobox";

/// Default label shown when no tag is selected in the tag filter.
pub const TAG_FILTER_DEFAULT: &str = "Filter by Tag: All";

/// Placeholder text for the workspace content search box.
pub const SEARCH_PLACEHOLDER: &str = "Search workspace...";

/// Tooltip for the magnifying glass button that triggers search.
pub const SEARCH_TRIGGER_TOOLTIP: &str = "Search";

/// Tooltip for the button that clears the search query and restores the tree view.
pub const SEARCH_CLEAR_TOOLTIP: &str = "Clear search";

/// Empty-state message when content search yields zero matching files.
pub const SEARCH_NO_RESULTS: &str = "No matching files found";

/// Header label for the search result list.
pub const SEARCH_RESULTS_HEADER: &str = "Search Results";

/// Formats the per-file match counter shown next to a content-search
/// result's file name (UI-050).
///
/// User-facing formatting lives here rather than in a panel.
pub fn format_match_count(match_count: usize) -> String {
    format!("({match_count})")
}

/// Phosphor icon: caret down (U+E136)
pub const ICON_CARET_DOWN: &str = "\u{E136}";

/// Phosphor icon: caret right (U+E13A)
pub const ICON_CARET_RIGHT: &str = "\u{E13A}";

/// Phosphor icon: magnifying glass (U+E30C)
pub const ICON_MAGNIFYING_GLASS: &str = "\u{E30C}";

/// Phosphor icon: x / close (U+E4F6)
pub const ICON_X: &str = "\u{E4F6}";

/// Phosphor icon: copy (U+E1CA)
pub const ICON_COPY: &str = "\u{E1CA}";

/// Hover tooltip for the code-block copy button.
pub const CODE_COPY_BUTTON_TOOLTIP: &str = "Copy code";

/// Phosphor icon: list / hamburger menu (U+E2F0)
pub const ICON_LIST: &str = "\u{E2F0}";

/// Phosphor icon: stop (U+E46C)
pub const ICON_STOP: &str = "\u{E46C}";

/// Phosphor icon: robot (U+E762)
pub const ICON_ROBOT: &str = "\u{E762}";

/// Phosphor icon: lightning (U+E2DE)
pub const ICON_LIGHTNING: &str = "\u{E2DE}";

/// Disclosure glyph for an **expanded** block (the agent thinking panel).
/// U+25BE BLACK DOWN-POINTING SMALL TRIANGLE, chosen over a Phosphor glyph
/// so it resolves through the system symbol font.
pub const ICON_DISCLOSE_EXPANDED: &str = "\u{25BE}";

/// Disclosure glyph for a **collapsed** block (the agent thinking panel).
/// U+25B8 BLACK RIGHT-POINTING SMALL TRIANGLE.
pub const ICON_DISCLOSE_COLLAPSED: &str = "\u{25B8}";

/// The `×` close glyph (U+00D7 MULTIPLICATION SIGN) that titles a close
/// affordance.
///
/// A plain Unicode sign rather than the Phosphor [`ICON_X`], so it resolves
/// through the text font the surrounding title band already uses. It
/// measures below the icon-only floor, so any button drawn with it must
/// carry a tooltip — see [`TOOLS_CLOSE_TOOLTIP`].
pub const ICON_CLOSE: &str = "\u{00D7}";

/// The resize-grip glyph (U+25E2 BLACK LOWER LEFT TRIANGLE) that marks a
/// corner you can drag to change a surface's size.
///
/// A plain Unicode geometric shape rather than a Phosphor glyph, so it
/// resolves through the text font the surrounding footer already uses. It is
/// the same mark the movable shells draw ([`crate::ui_iced::movable_shell`])
/// and the centred modals' footers, so a card that can be resized looks like
/// every other surface that can be resized.
pub const ICON_RESIZE_GRIP: &str = "\u{25E2}";

/// Label for the hamburger menu button in the top toolbar.
pub const HAMBURGER_MENU_BUTTON: &str = "☰";

/// Tooltip for the icon-only hamburger menu button (`UIF-NAV-003`).
///
/// The ☰ glyph carries no readable text, so `UIF-ATOM-001`'s icon-only
/// cell requires the words to live in the tooltip; the framework's
/// `Button::icon_only` constructor makes supplying them a parameter
/// rather than a convention.
pub const HAMBURGER_MENU_TOOLTIP: &str = "Open menu";

/// ID salt for the hamburger menu.
pub const HAMBURGER_MENU_ID_SALT: &str = "top_hamburger_menu";

/// Glyph drawn in the check slot of an active top-bar hamburger menu row
/// (UI-065, UI-066). U+2713 CHECK MARK.
const MENU_CHECK_GLYPH: char = '\u{2713}';

/// ASCII arrow appended to submenu names in the top-bar hamburger menu.
const MENU_SUBMENU_ARROW: &str = ">";

/// Label for returning from a hamburger submenu to the top-level menu.
pub const MENU_BACK_TO_MAIN: &str = "< Main menu";

/// Formats one row of the top-bar hamburger menu.
///
/// The layout is `"<check slot> <submenu> > <label>"`, with the submenu
/// segment omitted for top-level rows. The check slot is always present
/// (blank when unchecked) so checked and unchecked rows stay
/// column-aligned.
pub fn format_menu_row_label(submenu: Option<&str>, label: &str, checked: bool) -> String {
    let mut out = String::with_capacity(label.len() + 16);
    out.push(if checked { MENU_CHECK_GLYPH } else { ' ' });
    out.push(' ');
    if let Some(submenu) = submenu {
        out.push_str(submenu);
        out.push(' ');
        out.push_str(MENU_SUBMENU_ARROW);
        out.push(' ');
    }
    out.push_str(label);
    out
}

/// Formats a top-level submenu button with the visible `>` navigation cue.
#[must_use]
pub fn format_menu_submenu_label(label: &str) -> String {
    format!("{label} {MENU_SUBMENU_ARROW}")
}

/// Submenu label for the Table Wrap Algorithm submenu in the top hamburger menu.
pub const MENU_TABLE_WRAP_ALGORITHM: &str = "Table wrap algorithm";

/// Top-level label for the Windows submenu in the top hamburger menu.
pub const MENU_WINDOWS: &str = "Windows...";

/// Heading shown inside the Windows submenu and in its row descriptions.
pub const MENU_WINDOWS_TITLE: &str = "Windows";

/// Menu item label for opening/toggling the Background Operations (processes/logs) window.
pub const MENU_BACKGROUND_OPERATIONS: &str = "Background operations";

/// Menu item label for opening/toggling the Agent Debug window.
pub const MENU_AGENT_DEBUG: &str = "Agent debug";

/// `on_click` event name fired when the user toggles Background Operations from the menu.
pub const BACKGROUND_OPERATIONS_EVENT: &str = "background_operations";

/// `on_click` event name fired when the user toggles Agent Debug from the menu.
pub const AGENT_DEBUG_EVENT: &str = "agent_debug";

/// Submenu label for the Chat Models submenu in the top hamburger menu.
pub const MENU_CHAT_MODELS: &str = "Chat models";

/// Informational label shown in the Chat Models menu when no models are configured.
pub const NO_CHAT_MODELS_CONFIGURED: &str = "No models configured";

/// Menu item label in the Chat Models submenu to start ChatGPT OAuth sign-in.
pub const MENU_SIGN_IN_CHATGPT: &str = "Sign in with ChatGPT...";

/// Menu item label in the Chat Models submenu while ChatGPT OAuth sign-in is in flight.
pub const MENU_SIGNING_IN_CHATGPT: &str = "Signing in with ChatGPT...";

/// Menu item label in the Chat Models submenu to sign out of ChatGPT OAuth.
pub const MENU_SIGN_OUT_CHATGPT: &str = "Sign out of ChatGPT";

/// Background log entry recorded when interactive ChatGPT OAuth sign-in starts.
pub const LLM_OAUTH_SIGN_IN_STARTED: &str =
    "ChatGPT sign-in started; complete authorization in your browser.";

/// Background log entry recorded when interactive ChatGPT OAuth sign-in succeeds.
pub const LLM_OAUTH_SIGN_IN_COMPLETED: &str = "Signed in to ChatGPT.";

/// Formats the background log entry recorded when ChatGPT OAuth sign-in fails.
#[must_use]
pub fn format_llm_oauth_sign_in_failed(error: &str) -> String {
    format!("ChatGPT sign-in failed: {error}")
}

/// Background log entry recorded when ChatGPT OAuth credentials are cleared on sign-out.
pub const LLM_OAUTH_SIGNED_OUT: &str = "Signed out of ChatGPT.";

/// Formats the background log entry recorded when clearing ChatGPT OAuth credentials fails.
#[must_use]
pub fn format_llm_oauth_sign_out_failed(error: &str) -> String {
    format!("ChatGPT sign-out failed: {error}")
}

/// Error message reported when LLM OAuth sign-in cannot run because no configuration
/// directory is available for token storage.
pub const LLM_OAUTH_NO_CONFIG_DIR: &str =
    "No configuration directory available for LLM OAuth token storage.";

/// `on_click` event name fired when the user selects a chat model from the menu.
pub const CHAT_MODEL_SELECTION_EVENT: &str = "chat_model_selection";

/// Placeholder shown where a model's price is not configured (`cost: None`).
///
/// A missing price means "unknown", not "free"; printing `0` for it reads as a
/// model that costs nothing.
pub const COST_LABEL_UNKNOWN: &str = "unknown";

/// Formats a model entry for the Chat Models dropdown menu.
///
/// A model with no configured price is labelled [`COST_LABEL_UNKNOWN`] rather
/// than `0`, so an unpriced model never reads as a free one.
pub fn format_chat_model_menu_label(name: &str, cost: Option<i32>) -> String {
    match cost {
        Some(cost) => format!("{name} (Cost: {cost})"),
        None => format!("{name} (Cost: {COST_LABEL_UNKNOWN})"),
    }
}

/// Label preceding the table-width-strategy dropdown in the top toolbar.
pub const TABLE_WIDTH_STRATEGY_LABEL: &str = "Table wrap:";

/// ID salt for the table-width-strategy combobox. Kept stable
/// across releases so the widget's persistent id and any open/closed
/// state survive a config save round-trip.
pub const TABLE_WIDTH_STRATEGY_ID_SALT: &str = "table_width_strategy_combobox";

/// Display label for the [`ProportionalToSlack`](crate::markdown::table_width::DeficitStrategy::ProportionalToSlack)
/// deficit strategy in the top-bar dropdown. Fast (O(|S|)) but may
/// produce suboptimal G1 (total wrapped lines) on very wide tables.
pub const TABLE_WIDTH_STRATEGY_PROPORTIONAL: &str = "Proportional";

/// Display label for the [`BreakpointWaterFill`](crate::markdown::table_width::DeficitStrategy::BreakpointWaterFill)
/// deficit strategy in the top-bar dropdown. Greedy marginal-cost
/// water-fill (O(K log |S|)) — minimizes G1 more aggressively.
pub const TABLE_WIDTH_STRATEGY_WATERFILL: &str = "Water-fill";

/// Display label for the [`WaterFillRatio`](crate::markdown::table_width::DeficitStrategy::WaterFillRatio)
/// survey algorithm (doc §2.10) in the top-bar dropdown. Equalizes the
/// `max_j / w_j` ratio across columns — the "fair" baseline that
/// equalizes wrap pressure.
pub const TABLE_WIDTH_STRATEGY_RATIO: &str = "Ratio-equalize";

/// Display label for the [`LagrangePenalty`](crate::markdown::table_width::DeficitStrategy::LagrangePenalty)
/// survey algorithm (doc §2.13) in the top-bar dropdown. Minimizes
/// total wrap via a global Lagrange-multiplier bisection on per-column
/// wrap cost.
pub const TABLE_WIDTH_STRATEGY_LAGRANGE: &str = "Lagrange-penalty";

/// Display label for the [`HybridMinPenaltyWaterFill`](crate::markdown::table_width::DeficitStrategy::HybridMinPenaltyWaterFill)
/// survey algorithm (doc §2.14) in the top-bar dropdown. Per-column
/// "first-wrap boundary" target plus residual water-fill — the
/// production pattern.
pub const TABLE_WIDTH_STRATEGY_HYBRID: &str = "Hybrid (penalty + fill)";

/// `on_click` event name fired by the top-bar table-width-strategy
/// dropdown when the user picks a new strategy. Mirrors the
/// `"batch_button"` / `"tools_button"` event names already used by
/// the top toolbar so the test harness can capture it the same way.
pub const TABLE_WIDTH_STRATEGY_EVENT: &str = "table_width_strategy";

/// `on_click` event name fired when a directory row is clicked in the
/// file tree.
pub const DIR_ROW_EVENT: &str = "dir_row";

/// `on_click` event name fired when a file row is clicked in the file tree.
pub const FILE_ROW_EVENT: &str = "file_row";

/// Format string builder for indexing status when finished.
pub fn build_indexing_finished_text(file_count: usize) -> String {
    format!("Indexing finished ({} files)", file_count)
}

/// Format string builder for indexing status while in progress.
pub fn build_indexing_progress_text(file_count: usize) -> String {
    format!("Indexing workspace (found {} files)...", file_count)
}

// Bottom Panel
/// Hint text for the command input multiline text field.
pub const COMMAND_INPUT_HINT: &str = "Type command (Enter to submit, Shift+Enter for new line)";

/// Menu item label for markdown formatting prompt generation.
pub const FORMAT_MARKDOWN_ACTION: &str = "Format Markdown";

/// Button label to cancel/stop a running agent task.
/// Uses Phosphor [`ICON_STOP`] icon.
pub const STOP_AGENT_BUTTON: &str = "\u{E46C} Stop";

/// Tooltip for the cancel/stop agent button (`UIF-ATOM-001`, `UIF-NAV-003`).
pub const STOP_AGENT_TOOLTIP: &str = "Stop agent";

/// Header text for the available models list output.
pub const MODELS_LIST_HEADER: &str = "Available Models:\n";

/// Message appended when no custom models are configured.
pub const MODELS_LIST_NO_ADDITIONAL: &str = "No additional models configured.\n";

/// Deprecation notice message for the `/model` command.
pub const DEPRECATED_MODEL_MESSAGE: &str = "The /model command is deprecated. Models are now automatically selected based on use case and cost.";

// Left Panel
/// Title header of the left file tree panel.
pub const WORKSPACE_HEADER: &str = "Workspace Files";

/// Default root node display name for the workspace tree.
pub const DEFAULT_WORKSPACE_NAME: &str = "Workspace";

/// Empty state message displayed when no markdown files exist in workspace.
pub const NO_MARKDOWN_FILES: &str = "No markdown files found.";

// Right Panel
/// Title header of the table of contents panel.
pub const TABLE_OF_CONTENTS_HEADER: &str = "Table of Contents";

// Center Panel
/// Header for the agent session view in the center panel.
/// Uses Phosphor [`ICON_ROBOT`] icon.
pub const AGENT_SESSION_HEADER: &str = "\u{E762} FastMD Agent Session";

/// Button label to close the agent session view.
pub const AGENT_SESSION_CLOSE_BUTTON: &str = "Close";

/// Prefix label for agent status text.
pub const AGENT_STATUS_PREFIX: &str = "Status: ";

/// Header for collapsible thinking process block in agent session.
pub const AGENT_THINKING_PROCESS: &str = "Thinking Process";

/// Header for final response section in agent session.
pub const AGENT_RESPONSE: &str = "Response";

/// Placeholder text when agent is actively generating response.
pub const AGENT_THINKING_LABEL: &str = "Agent is thinking...";

/// Label for tool call parameter payload string in agent view.
pub const AGENT_TOOL_CALL_PARAM: &str = "Tool call parameter string";

/// Markdown prefix the orchestrator injects ahead of a user prompt when it
/// appends the prompt to a continuing agent transcript. The agent panel
/// parses this marker back out to render the user turn as themed text
/// rather than assistant markdown (UI-048 turn model).
pub const AGENT_USER_TURN_MARKER: &str = "**User:** ";

/// Send-button label in the agent prompt row.
pub const AGENT_SEND_BUTTON: &str = "Send";

/// Queue-button label shown while the agent is running, behind which the
/// prompt is parked until the current turn finishes.
pub const AGENT_QUEUE_BUTTON: &str = "Queue";

/// Prefix for the queued-prompt count badge in the agent prompt row.
/// Pair with [`format_queued_prompts_label`].
pub const AGENT_QUEUED_PREFIX: &str = "Queued: ";

/// Formats the queued-prompt count badge label
/// (`Queued: 3`) from the number of parked prompts.
#[must_use]
pub fn format_queued_prompts_label(count: usize) -> String {
    format!("{AGENT_QUEUED_PREFIX}{count}")
}

/// Button text for copying rendered agent markdown.
pub const COPY_MARKDOWN_BUTTON: &str = "Copy markdown";

/// Temporary button label after markdown is copied to clipboard.
pub const COPIED_BUTTON: &str = "Copied!";

/// Button label for saving agent response as a file.
pub const SAVE_AS_FILE_BUTTON: &str = "Save as file...";

/// Temporary button label after saving agent response as a file.
pub const SAVED_BUTTON: &str = "Saved!";

/// Button tooltip / label for showing document formatting tools.
pub const SHOW_FORMATTING_TOOLS: &str = "Show formatting tools";

/// Button tooltip / label for hiding document formatting tools.
pub const HIDE_FORMATTING_TOOLS: &str = "Hide formatting tools";

/// Header for document markdown editor view.
pub const MARKDOWN_EDITOR_HEADER: &str = "Markdown Editor";

/// Button label for saving markdown editor content and exiting editor mode.
pub const SAVE_AND_EXIT_BUTTON: &str = "Save & Exit";

/// Generic cancel button label.
pub const CANCEL_BUTTON: &str = "Cancel";

/// Header for document YAML front-matter editor block.
pub const YAML_FRONT_MATTER_HEADER: &str = "YAML Front-Matter";

/// Button label for saving markdown document changes.
pub const SAVE_MARKDOWN_BUTTON: &str = "Save Markdown";

/// Error message prefix when document save fails.
pub const ERROR_SAVING_DOCUMENT_PREFIX: &str = "Error saving document: ";

/// Empty state prompt shown when no document tab is open.
pub const NO_FILE_SELECTED_PROMPT: &str =
    "Select a markdown file from the left pane to view its content";

/// Button label to switch to editor mode for current document.
pub const EDIT_BUTTON: &str = "Edit";

/// Tooltip for tab close button.
pub const CLOSE_TAB_TOOLTIP: &str = "Close";

/// Context menu item to close current tab.
pub const CLOSE_TAB_MENU: &str = "Close Tab";

/// Context menu item to close other open tabs.
pub const CLOSE_OTHERS_MENU: &str = "Close Others";

/// Context menu item to close all open tabs.
pub const CLOSE_ALL_TABS_MENU: &str = "Close All Tabs";

/// Context menu item to open document in system text editor.
pub const OPEN_IN_EDITOR_ACTION: &str = "Open in Editor";

// Modals
/// Window title for move file dialog.
pub const MOVE_FILE_WINDOW: &str = "Move File";

/// Folder selection label in move file dialog.
pub const SELECT_DESTINATION_FOLDER: &str = "Select destination folder:";

/// Generic OK button label.
pub const OK_BUTTON: &str = "Ok";

/// Generic Close button label (the About card footer).
pub const CLOSE_BUTTON: &str = "Close";

/// Window title for create directory dialog.
pub const CREATE_DIRECTORY_WINDOW: &str = "Create Directory";

/// Label prompt in create directory dialog.
pub const ENTER_DIRECTORY_NAME: &str = "Enter directory name:";

/// Window title for create document dialog.
pub const CREATE_DOCUMENT_WINDOW: &str = "New Document";

/// Label prompt in create document dialog.
pub const ENTER_DOCUMENT_NAME: &str = "Enter document name:";

/// Window title for rename dialog.
pub const RENAME_WINDOW: &str = "Rename";

/// Label prompt in rename dialog.
pub const ENTER_NEW_NAME: &str = "Enter new name:";

/// Window title for the delete-confirmation dialog.
pub const DELETE_CONFIRM_WINDOW: &str = "Delete";

/// Delete-confirmation prompt naming the target.
///
/// Formatting helper rather than a bare constant because the target name is
/// interpolated into the sentence.
#[must_use]
pub fn format_delete_confirm_prompt(name: &str) -> String {
    format!("Delete \"{name}\"?")
}

/// Error shown when a name-entry dialog is submitted with no name.
pub const DIALOG_NAME_EMPTY_ERROR: &str = "Name must not be empty.";

/// Error shown when a name-entry dialog holds a name that is not a safe
/// single path segment (separators or `..`).
pub const DIALOG_NAME_UNSAFE_ERROR: &str = "Name contains invalid characters.";

/// Error shown when the move dialog is confirmed with no destination
/// selected.
pub const DIALOG_MOVE_NO_DESTINATION_ERROR: &str = "Select a destination folder.";

/// Error returned when a submit arrives while no dialog is open. Defensive:
/// the view never renders a card when closed.
pub const DIALOG_NOT_OPEN_ERROR: &str = "No dialog is open.";

// Batch Dialog
/// Window title for the batch prompt processing dialog.
pub const BATCH_DIALOG_WINDOW: &str = "Batch Prompt Processing";

/// Label for the directory selector in the batch dialog.
pub const BATCH_DIALOG_DIRECTORY_LABEL: &str = "Directory:";

/// Placeholder text for the directory selector when none is selected.
pub const BATCH_DIALOG_SELECT_DIRECTORY: &str = "Select directory...";

/// Label for the file pattern input in the batch dialog.
pub const BATCH_DIALOG_PATTERN_LABEL: &str = "Pattern:";

/// Placeholder hint for the batch-dialog file pattern input, showing the
/// default markdown glob.
pub const BATCH_DIALOG_PATTERN_HINT: &str = "*.md";

/// Label for the prompt selector in the batch dialog.
pub const BATCH_DIALOG_PROMPT_LABEL: &str = "Prompt:";

/// Placeholder text for the prompt selector when none is selected.
pub const BATCH_DIALOG_SELECT_PROMPT: &str = "Select prompt...";

/// Label for the batch mode selector in the batch dialog.
pub const BATCH_DIALOG_MODE_LABEL: &str = "Mode:";

/// Batch mode option label for processing files matching a pattern.
pub const BATCH_MODE_FILE: &str = "File";

/// Batch mode option label for processing all files in a directory.
pub const BATCH_MODE_DIRECTORY: &str = "Directory";

/// Label for the concurrency selector in the batch dialog.
pub const BATCH_DIALOG_CONCURRENCY_LABEL: &str = "Concurrency:";

/// Button label to start batch processing.
pub const BATCH_PROCESS_BUTTON: &str = "Process";

/// Heading shown in the batch dialog while processing is running.
pub const BATCH_RUNNING_HEADING: &str = "Batch Processing";

/// Status text shown when batch processing has completed.
pub const BATCH_COMPLETED_TEXT: &str = "Batch processing completed.";

/// Status text shown when batch processing was cancelled by the user.
pub const BATCH_CANCELLED_TEXT: &str = "Batch was cancelled by user.";

/// Status text shown while batch processing is running.
pub const BATCH_PROCESSING_TEXT: &str = "Processing...";

/// Hint text shown while batch processing is running.
pub const BATCH_RUNNING_CANCEL_HINT: &str =
    "Click Cancel to stop processing. In-flight jobs will finish.";

/// Button label to close the batch dialog after processing completes.
pub const BATCH_CLOSE_BUTTON: &str = "Close";

/// Helper caption under the wildcard-pattern field while it is editable.
pub const BATCH_PATTERN_FIELD_HELPER: &str = "Glob matched against the chosen directory.";

/// Helper caption under the concurrency selector.
pub const BATCH_CONCURRENCY_HELPER: &str = "Concurrent LLM calls, 1 to 8.";

/// Hint shown on the prompt-candidate field's header row.
pub const BATCH_PROMPT_FIELD_HINT: &str = "Pick one prompt";

/// Validation caption for a wildcard-pattern field left blank in File mode.
pub const BATCH_PATTERN_REQUIRED_ERROR: &str = "A glob pattern is required in File mode.";

/// Validation caption for a wildcard-pattern field that is not a valid glob.
pub const BATCH_PATTERN_INVALID_ERROR: &str = "That is not a valid glob pattern.";

// Tree Widget Actions
/// Context menu item to open file location in OS file explorer.
pub const SHOW_IN_EXPLORER_ACTION: &str = "Show in File Explorer";

/// Context menu item to copy file path to clipboard.
pub const COPY_PATH_ACTION: &str = "Copy path";

// Clipboard / selection actions
/// Context menu item to cut selected text to the clipboard.
pub const CUT_ACTION: &str = "Cut";

/// Context menu item to copy selected text to the clipboard.
pub const COPY_ACTION: &str = "Copy";

/// Context menu item to paste text from the clipboard.
pub const PASTE_ACTION: &str = "Paste";

/// Context menu item to select all text in the active surface or input.
pub const SELECT_ALL_ACTION: &str = "Select All";

/// Context menu item to open rename dialog.
pub const RENAME_ACTION: &str = "Rename";

/// Context menu item to open move file dialog.
pub const MOVE_ACTION: &str = "Move";

/// Context menu item to open create directory dialog.
pub const CREATE_DIRECTORY_ACTION: &str = "Create Directory ...";

/// Context menu item to create a new markdown document.
pub const NEW_DOCUMENT_ACTION: &str = "New document";

/// Context menu item to delete selected file or directory.
pub const DELETE_ACTION: &str = "Delete";

/// Context menu item to merge multiple selected markdown files.
pub const MERGE_ACTION: &str = "Merge";

/// Context menu item to run document content as agent prompt.
pub const RUN_AS_PROMPT_ACTION: &str = "Run as prompt";

/// Context menu item to print document content.
pub const PRINT_ACTION: &str = "Print";

/// Context menu item to export the current Markdown file to PDF via
/// the official `typst` CLI binary. Sits next to `PRINT_ACTION` in the
/// file context menu; dynamically displayed only when `typst` is found
/// in the system PATH.
pub const SAVE_AS_PDF_ACTION: &str = "Save as PDF...";

/// Title of the native "Save as" file dialog used by the Save-as-PDF action.
pub const SAVE_AS_PDF_DIALOG_TITLE: &str = "Save as PDF";

/// File-type filter description shown in the "Save as PDF" dialog.
pub const SAVE_AS_PDF_FILTER_LABEL: &str = "PDF document";

/// File extension accepted by the "Save as PDF" dialog filter.
pub const SAVE_AS_PDF_FILTER_EXTENSION: &str = "pdf";

// Background Logs Window
/// Window title for background logs monitor.
pub const BACKGROUND_PROCESSES_WINDOW: &str = "Background Processes";

/// Search input label in background logs window.
pub const SEARCH_LABEL: &str = "Search:";

/// Category filter label in background logs window.
pub const CATEGORY_LABEL: &str = "Category:";

/// Checkbox label for auto-scrolling log view.
pub const AUTO_SCROLL_CHECKBOX: &str = "Auto-scroll";

/// Button label to clear log entries.
pub const CLEAR_BUTTON: &str = "Clear";

/// Category filter label for all categories.
pub const LOG_CATEGORY_ALL: &str = "All";

/// Category filter label for Indexer logs.
pub const LOG_CATEGORY_INDEXER: &str = "Indexer";

/// Category filter label for Watcher logs.
pub const LOG_CATEGORY_WATCHER: &str = "Watcher";

/// Category filter label for PDF Converter logs.
pub const LOG_CATEGORY_PDF_CONVERTER: &str = "PDF Converter";

/// Category filter label for Image Vision logs.
pub const LOG_CATEGORY_IMAGE_VISION: &str = "Image Vision";

/// Category filter label for LLM Tools logs.
pub const LOG_CATEGORY_LLM_TOOLS: &str = "LLM Tools";

/// Error label when background manager lock fails.
pub const BACKGROUND_MGR_ACCESS_ERROR: &str = "Error: could not access background manager";

/// Format template for a movable card's footer row count (§4.7.1 footer).
///
/// A template with a named placeholder rather than a positional `{}`, so the
/// placeholder travels with the text and a reworded string cannot silently
/// break the substitution ([RUST-021]).
pub const MOVABLE_ROW_COUNT_TEMPLATE: &str = "{count} entries";

/// Footer status text for a movable card that shows `count` rows.
#[must_use]
pub fn movable_row_count(count: usize) -> String {
    MOVABLE_ROW_COUNT_TEMPLATE.replace("{count}", &count.to_string())
}

/// Title of the Background Operations Log's movable Band-1 card
/// (`UIF-MOV-001`, §4.7.1).
///
/// Distinct from [`MENU_BACKGROUND_OPERATIONS`],
/// which is the *menu* entry that opens it. The card's own title bar names
/// the surface, not the command.
pub const BACKGROUND_LOGS_WINDOW: &str = "Background Operations Log";

/// Tooltip on a movable card's title bar, naming the drag affordance
/// (`UIF-MOV-001`).
pub const MOVABLE_TITLE_DRAG_TOOLTIP: &str = "Drag to move";

/// Tooltip on the ◢ resize grip in a movable card's footer
/// (§4.7.1, `UIF-MOV-002`).
pub const MOVABLE_RESIZE_TOOLTIP: &str = "Drag to resize";

/// Tooltip on the `Close` action in a movable card's title bar.
pub const MOVABLE_CLOSE_TOOLTIP: &str = "Close";

// Agent Debug Window
/// Window title for the agent debug window.
pub const AGENT_DEBUG_WINDOW: &str = "Agent Debug";

/// Label for outgoing debug entries.
pub const DEBUG_KIND_OUTGOING: &str = "Outgoing";

/// Label for incoming debug entries.
pub const DEBUG_KIND_INCOMING: &str = "Incoming";

/// Label for tool results debug entries.
pub const DEBUG_KIND_TOOL_RESULTS: &str = "ToolResults";

/// Label for the JSON row count combobox in the agent debug window.
pub const DEBUG_JSON_ROWS_LABEL: &str = "JSON rows:";

/// Label for the copy-JSON button in a debug entry's expanded body.
pub const DEBUG_COPY_JSON_BUTTON: &str = "Copy JSON";

/// Placeholder that replaces a `tools` array an earlier entry in the same
/// session already showed, so the same catalog is not repeated on every
/// turn of the agent debug window.
pub const DEBUG_OMITTED_TOOLS_PLACEHOLDER: &str = "[omitted - see earlier turn]";

// Inline Editor Widget
/// Title-bar text of the inline text editor window.
pub const INLINE_EDITOR_WINDOW_TITLE: &str = "Inline Editor";

/// Save button label in inline text editor.
pub const SAVE_BUTTON: &str = "Save";

/// Error message for the inline editor when opened on a PDF-backed Markdown
/// file. The file is auto-generated from a PDF. Use `write_yaml_header` to
/// modify front-matter.
pub const PDF_BACKED_ERROR: &str = "Cannot modify this file. The system generates the file from a PDF. \
     Use write_yaml_header to modify front-matter.";

/// Badge marking a tree row's file as PDF-backed (`UIF-PANE-003`,
/// §4.3.2 "Single & Range Selection").
///
/// The section requires it because the selection lock strips the row's
/// colour cue: on selection the label repaints `color.text.strong`, so a
/// PDF-backed row and an ordinary row become identical in colour.
///
/// **This string's own survival is not the same as the cue surviving.**
/// The word `[PDF]` does pass through the lock unchanged, but the lock
/// takes its *salience* with it — at rest the mark is `status.danger.text`
/// and on selection it is `text_strong`, i.e. the same ink as the label
/// beside it. What is left is a content difference, not a visual-role one.
/// `§3B.6:883` therefore does not accept a word-only cue: it requires the
/// distinction to be carried by a chip **fill** (`status.danger.fill`
/// behind `text.strong`) precisely so that something other than the glyphs
/// survives the lock. See `left::pdf_badge_colour` for the current
/// rendering and why it does not yet meet that rule.
///
/// **Sentence-case: exempt, and the exemption is the section's own.**
/// `UIF-PRIN-007` capitalises the first word plus "proper nouns or
/// acronyms (`Markdown`, `PDF`, `MCP`, `JSON`)" — it names `PDF` as one
/// of its own examples of the exempt form. So `[PDF]` in caps is the
/// *correct* rendering, not an ALL-CAPS violation.
///
/// **The brackets are rendered literally.** §4.4.1 uses bracketed
/// notations for slots (`[●]`, `[Icon]`, `[×]`), so `[PDF]` could be read
/// as "a badge reading PDF" rather than a literal. It is kept verbatim
/// because the brackets make the mark read as a tag rather than as part
/// of the file name — which is the disambiguation the badge exists to do
/// for a file like `report.pdf.md`.
pub const TREE_PDF_BADGE: &str = "[PDF]";

// Find in Document Dialog
/// Title of the in-document find dialog window.
pub const FIND_DIALOG_TITLE: &str = "Find in Document";

/// Placeholder hint text for the search input field.
pub const FIND_INPUT_HINT: &str = "Search...";

/// Button label for jumping to the next search occurrence.
pub const FIND_NEXT_BUTTON: &str = "Next";

/// Button label for jumping to the previous search occurrence.
pub const FIND_PREV_BUTTON: &str = "Prev";

/// Status label when no matches are found in the document.
pub const FIND_NO_MATCHES: &str = "No matches";

/// Status label when no document is currently open.
pub const FIND_NO_DOCUMENT: &str = "No document open";

/// Format string for displaying current match index and total matches.
pub const FIND_MATCH_STATUS_FORMAT: &str = "{} of {}";

/// Status-bar text in the inline editor showing the cursor position
/// (UI-038), e.g. `Line: 3 | Col: 12`.
pub fn build_editor_status_text(line: usize, column: usize) -> String {
    format!("Line: {line} | Col: {column}")
}

/// Validation-error text shown in the inline editor when the Markdown body
/// cannot be saved (UI-043), e.g.
/// `Markdown validation failed: unterminated code fence (line 3, column 1)`.
pub fn build_editor_validation_error(reason: &str, line: usize, column: usize) -> String {
    format!("Markdown validation failed: {reason} (line {line}, column {column})")
}

/// Validation reason for a fenced code block that is opened and never closed
/// (UI-043, [`MarkdownErrorKind::UnterminatedCodeFence`]).
///
/// [`MarkdownErrorKind::UnterminatedCodeFence`]: crate::markdown::MarkdownErrorKind::UnterminatedCodeFence
pub const EDITOR_ERR_UNTERMINATED_FENCE: &str = "unterminated code fence";

/// Placeholder shown in the inline editor's text area while the body is empty
/// (UI-038).
pub const EDITOR_INPUT_PLACEHOLDER: &str = "Start typing Markdown…";

/// Title of the confirmation raised when the user tries to leave the inline
/// editor with unsaved edits (`UIF-MOD-002`).
pub const DISCARD_CHANGES_WINDOW: &str = "Unsaved Changes";

/// Confirm-button label for [`DISCARD_CHANGES_WINDOW`] — the destructive
/// half of the unsaved-edit guard: throw the buffer away and close.
pub const DISCARD_ACTION: &str = "Discard";

/// Asks the user whether the unsaved edits in `name` should be thrown away,
/// e.g. `Discard unsaved changes to "note.md"?`.
///
/// A formatting helper rather than a bare constant because the file name is
/// interpolated into the sentence — the same shape as
/// [`format_delete_confirm_prompt`].
#[must_use]
pub fn format_discard_changes_prompt(name: &str) -> String {
    format!("Discard unsaved changes to \"{name}\"?")
}

/// Recovery-button label for a validation failure the user must fix in the
/// buffer, e.g. `Fix line 3`.
///
/// The line number is the one the structured error carries
/// (`UIF-MOD-003`'s "where"), so the button says what pressing it is for
/// rather than showing a generic "OK".
#[must_use]
pub fn format_editor_recovery_label(line: u32) -> String {
    format!("Fix line {line}")
}

/// Error surfaced when the editor's save could not even be queued for
/// background execution (`UIF-MOD-003`: a failing action must be shown,
/// not swallowed).
pub const EDITOR_SAVE_QUEUE_ERROR: &str = "Could not queue the save. Try again.";

/// Recovery-button label for a save that failed and can be re-run.
pub const EDITOR_RETRY_LABEL: &str = "Retry";

/// Recovery-button label when the failure names a region rather than a
/// line, so the button still says what it is for.
pub const EDITOR_FIX_LABEL: &str = "Fix the buffer";

/// Marker glyph rendered in front of an unordered markdown list item
/// (U+2022 BULLET).
pub const LIST_BULLET: &str = "\u{2022}";

/// Separator rendered between an ordered list item's ordinal and its text.
pub const ORDERED_LIST_MARKER_SUFFIX: &str = ". ";

// ── Options Dialog ─────────────────────────────────────────────────────────
/// Title of the Options dialog modal.
pub const OPTIONS_DIALOG_TITLE: &str = "Options";

/// Tooltip on the Options dialog header close (`×`) button.
pub const OPTIONS_CLOSE_TOOLTIP: &str = "Close options dialog";

/// Tooltip on the Options dialog footer Save button.
pub const OPTIONS_SAVE_TOOLTIP: &str = "Save options";

/// Tooltip on the Options dialog footer Cancel button.
pub const OPTIONS_CANCEL_TOOLTIP: &str = "Discard changes and close";

/// Footer hint shown when a list item form or removal prompt is open and blocks
/// saving the whole dialog.
pub const OPTIONS_FINISH_ITEM_EDIT_HINT: &str = "Finish or cancel the item edit before saving.";

/// Navigation rail label for the General settings section.
pub const OPTIONS_SECTION_GENERAL: &str = "General";

/// Navigation rail label for the LLM Models settings section.
pub const OPTIONS_SECTION_MODELS: &str = "Models";

/// Navigation rail label for the JMAP Clients settings section.
pub const OPTIONS_SECTION_JMAP: &str = "JMAP";

/// Navigation rail label for the CalDAV Clients settings section.
pub const OPTIONS_SECTION_CALDAV: &str = "CalDAV";

/// Navigation rail label for the Content Libraries settings section.
pub const OPTIONS_SECTION_LIBRARIES: &str = "Libraries";

/// Header hint for optional fields in the Options dialog.
pub const OPTIONS_OPTIONAL_HINT: &str = "Optional";

/// Field label for the SearXNG endpoint URL setting.
pub const OPTIONS_SEARXNG_URL_LABEL: &str = "SearXNG URL";

/// Placeholder shown in the SearXNG URL input.
pub const OPTIONS_SEARXNG_URL_PLACEHOLDER: &str = "http://localhost:8090";

/// Helper caption under the SearXNG URL input.
pub const OPTIONS_SEARXNG_URL_HELPER: &str = "Leave blank to disable SearXNG web search.";

/// Field label for the inline editor setting.
pub const OPTIONS_INLINE_EDITOR_SECTION_LABEL: &str = "Inline Editor";

/// Checkbox label for enabling the built-in inline Markdown editor.
pub const OPTIONS_INLINE_EDITOR_LABEL: &str = "Enable built-in inline Markdown editor";

/// Helper caption under the inline editor checkbox.
pub const OPTIONS_INLINE_EDITOR_HELPER: &str =
    "Edit Markdown files inside FastMD instead of opening an external editor.";

/// Field label for the table-width wrapping strategy setting.
pub const OPTIONS_TABLE_STRATEGY_LABEL: &str = "Table Wrap Algorithm";

/// Helper caption under the table-width wrapping strategy radio group.
pub const OPTIONS_TABLE_STRATEGY_HELPER: &str =
    "Algorithm used when wrapping wide Markdown tables.";

/// Button label to edit an existing list item in the Options dialog.
pub const OPTIONS_EDIT_ITEM_BUTTON: &str = "Edit";

/// Button label to remove an existing list item in the Options dialog.
pub const OPTIONS_REMOVE_ITEM_BUTTON: &str = "Remove";

/// Button label to commit an item Add/Edit sub-form in the Options dialog.
pub const OPTIONS_SAVE_ITEM_BUTTON: &str = "Save Item";

/// Button label to confirm removal of a list item in the Options dialog.
pub const OPTIONS_CONFIRM_REMOVE_BUTTON: &str = "Confirm Remove";

/// Button label to reveal a masked secret input.
pub const OPTIONS_SECRET_SHOW_BUTTON: &str = "Show";

/// Button label to hide a revealed secret input.
pub const OPTIONS_SECRET_HIDE_BUTTON: &str = "Hide";

/// Tooltip on the Show secret button.
pub const OPTIONS_SECRET_SHOW_TOOLTIP: &str = "Show secret value";

/// Tooltip on the Hide secret button.
pub const OPTIONS_SECRET_HIDE_TOOLTIP: &str = "Hide secret value";

/// Tooltip on a list row's Edit button.
pub const OPTIONS_EDIT_ITEM_TOOLTIP: &str = "Edit item";

/// Tooltip on a list row's Remove button.
pub const OPTIONS_REMOVE_ITEM_TOOLTIP: &str = "Remove item";

/// Tooltip on an item sub-form's Save Item button.
pub const OPTIONS_SAVE_ITEM_TOOLTIP: &str = "Apply item changes";

/// Tooltip on an item sub-form's Cancel button.
pub const OPTIONS_ITEM_CANCEL_TOOLTIP: &str = "Cancel item edit";

/// Tooltip on the inline remove-confirmation Confirm Remove button.
pub const OPTIONS_CONFIRM_REMOVE_TOOLTIP: &str = "Confirm removing this item";

/// Formats the inline remove-confirmation prompt for `label`, e.g.
/// `Remove "gpt-4o"?`.
#[must_use]
pub fn format_options_remove_confirm(label: &str) -> String {
    format!("Remove \"{label}\"?")
}

/// Button and form title for adding a new LLM model.
pub const OPTIONS_ADD_MODEL: &str = "Add Model";

/// Form title for editing an existing LLM model.
pub const OPTIONS_EDIT_MODEL: &str = "Edit Model";

/// Tooltip on the Add Model button.
pub const OPTIONS_ADD_MODEL_TOOLTIP: &str = "Add a new LLM model";

/// Empty-state message when no LLM models are configured.
pub const OPTIONS_MODELS_EMPTY: &str = "No models configured. Click Add Model to create one.";

/// Button and form title for adding a new JMAP client.
pub const OPTIONS_ADD_JMAP: &str = "Add JMAP Client";

/// Form title for editing an existing JMAP client.
pub const OPTIONS_EDIT_JMAP: &str = "Edit JMAP Client";

/// Tooltip on the Add JMAP Client button.
pub const OPTIONS_ADD_JMAP_TOOLTIP: &str = "Add a new JMAP email client";

/// Empty-state message when no JMAP clients are configured.
pub const OPTIONS_JMAP_EMPTY: &str =
    "No JMAP clients configured. Click Add JMAP Client to create one.";

/// Button and form title for adding a new CalDAV client.
pub const OPTIONS_ADD_CALDAV: &str = "Add CalDAV Client";

/// Form title for editing an existing CalDAV client.
pub const OPTIONS_EDIT_CALDAV: &str = "Edit CalDAV Client";

/// Tooltip on the Add CalDAV Client button.
pub const OPTIONS_ADD_CALDAV_TOOLTIP: &str = "Add a new CalDAV / CardDAV client";

/// Empty-state message when no CalDAV clients are configured.
pub const OPTIONS_CALDAV_EMPTY: &str =
    "No CalDAV clients configured. Click Add CalDAV Client to create one.";

/// Button and form title for adding a new content library.
pub const OPTIONS_ADD_LIBRARY: &str = "Add Library";

/// Form title for editing an existing content library.
pub const OPTIONS_EDIT_LIBRARY: &str = "Edit Library";

/// Tooltip on the Add Library button.
pub const OPTIONS_ADD_LIBRARY_TOOLTIP: &str = "Add a new content library";

/// Empty-state message when no content libraries are configured.
pub const OPTIONS_LIBRARIES_EMPTY: &str =
    "No content libraries configured. Click Add Library to create one.";

/// Field label for a model's unique alias name.
pub const OPTIONS_MODEL_NAME_LABEL: &str = "Name";

/// Placeholder for a model's unique alias name.
pub const OPTIONS_MODEL_NAME_PLACEHOLDER: &str = "e.g. gemini-flash";

/// Field label for a model's provider model identifier.
pub const OPTIONS_MODEL_ID_LABEL: &str = "Model ID";

/// Placeholder for a model's provider model identifier.
pub const OPTIONS_MODEL_ID_PLACEHOLDER: &str = "e.g. google/gemini-2.5-flash";

/// Field label for a model's API endpoint URL.
pub const OPTIONS_MODEL_API_URL_LABEL: &str = "API URL";

/// Placeholder for a model's API endpoint URL.
pub const OPTIONS_MODEL_API_URL_PLACEHOLDER: &str = "https://openrouter.ai/api/v1";

/// Field label for a model's API key.
pub const OPTIONS_MODEL_API_KEY_LABEL: &str = "API Key";

/// Placeholder for a model's API key.
pub const OPTIONS_MODEL_API_KEY_PLACEHOLDER: &str = "Optional for local endpoints";

/// Field label for a model's optional integer cost.
pub const OPTIONS_MODEL_COST_LABEL: &str = "Cost";

/// Placeholder for a model's optional integer cost.
pub const OPTIONS_MODEL_COST_PLACEHOLDER: &str = "0";

/// Helper caption under a model's optional integer cost input.
pub const OPTIONS_MODEL_COST_HELPER: &str = "Optional integer; leave blank if unset.";

/// Field label for a model's use-case checkboxes.
pub const OPTIONS_MODEL_USE_CASES_LABEL: &str = "Use Cases";

/// Checkbox label for the `"chat"` model use case.
pub const OPTIONS_USE_CASE_CHAT_LABEL: &str = "Chat";

/// Checkbox label for the `"embeddings"` model use case.
pub const OPTIONS_USE_CASE_EMBEDDINGS_LABEL: &str = "Embeddings";

/// Checkbox label for the `"vision"` model use case.
pub const OPTIONS_USE_CASE_VISION_LABEL: &str = "Vision";

/// Formats a caption listing custom model use cases preserved across edits.
#[must_use]
pub fn format_options_extra_use_cases(extra: &[String]) -> String {
    format!("Preserved custom use cases: {}", extra.join(", "))
}

/// Field label for a JMAP or CalDAV account's unique name.
pub const OPTIONS_ACCOUNT_NAME_LABEL: &str = "Account Name";

/// Placeholder for a JMAP account name.
pub const OPTIONS_JMAP_NAME_PLACEHOLDER: &str = "e.g. personal";

/// Field label for a JMAP or CalDAV server URL.
pub const OPTIONS_SERVER_URL_LABEL: &str = "URL";

/// Placeholder for a JMAP server URL.
pub const OPTIONS_JMAP_URL_PLACEHOLDER: &str = "https://api.fastmail.com/jmap/session";

/// Field label for a JMAP bearer token.
pub const OPTIONS_JMAP_TOKEN_LABEL: &str = "Bearer Token";

/// Placeholder for a JMAP bearer token.
pub const OPTIONS_JMAP_TOKEN_PLACEHOLDER: &str = "Enter bearer token";

/// Placeholder for a CalDAV account name.
pub const OPTIONS_CALDAV_NAME_PLACEHOLDER: &str = "e.g. work";

/// Placeholder for a CalDAV server URL.
pub const OPTIONS_CALDAV_URL_PLACEHOLDER: &str = "https://caldav.example.com/dav/";

/// Field label for a CalDAV username.
pub const OPTIONS_CALDAV_USERNAME_LABEL: &str = "Username";

/// Placeholder for a CalDAV username.
pub const OPTIONS_CALDAV_USERNAME_PLACEHOLDER: &str = "user@example.com";

/// Field label for a CalDAV password.
pub const OPTIONS_CALDAV_PASSWORD_LABEL: &str = "Password";

/// Placeholder for a CalDAV password.
pub const OPTIONS_CALDAV_PASSWORD_PLACEHOLDER: &str = "Enter password";

/// Field label for a content library's display name.
pub const OPTIONS_LIBRARY_NAME_LABEL: &str = "Name";

/// Placeholder for a content library's display name.
pub const OPTIONS_LIBRARY_NAME_PLACEHOLDER: &str = "e.g. Notes";

/// Field label for a content library's root folder path.
pub const OPTIONS_LIBRARY_ROOT_FOLDER_LABEL: &str = "Root Folder";

/// Placeholder for a content library's root folder path.
pub const OPTIONS_LIBRARY_ROOT_FOLDER_PLACEHOLDER: &str = "/path/to/library";

/// Field label for a content library's kind.
pub const OPTIONS_LIBRARY_KIND_LABEL: &str = "Kind";

/// Placeholder for a content library's kind.
pub const OPTIONS_LIBRARY_KIND_PLACEHOLDER: &str = "text";

/// Helper caption under a content library's kind input.
pub const OPTIONS_LIBRARY_KIND_HELPER: &str = "Standard kinds: text, image";

/// Field label for a content library's integer priority.
pub const OPTIONS_LIBRARY_PRIORITY_LABEL: &str = "Priority";

/// Placeholder for a content library's integer priority.
pub const OPTIONS_LIBRARY_PRIORITY_PLACEHOLDER: &str = "0";

/// Helper caption under a content library's priority input.
pub const OPTIONS_LIBRARY_PRIORITY_HELPER: &str = "Integer priority (default 0).";

/// Field label for a content library's read-only setting.
pub const OPTIONS_LIBRARY_READONLY_SECTION_LABEL: &str = "Access";

/// Checkbox label for marking a content library read-only.
pub const OPTIONS_LIBRARY_READONLY_LABEL: &str = "Read-only library";

/// Status badge label shown on read-only content library rows.
pub const OPTIONS_LIBRARY_READONLY_BADGE: &str = "Read-only";

// ── Ask Questions Dialog ──────────────────────────────────────────────────
/// Default title of the Ask Questions modal when the request omits one.
pub const ASK_QUESTIONS_DIALOG_TITLE: &str = "Questions";

/// Subtitle hint shown beneath the title when no extra context is provided.
pub const ASK_QUESTIONS_SUBTITLE: &str = "Please answer the following to help the agent continue.";

/// Tooltip on the Ask Questions header close (`×`) button.
pub const ASK_QUESTIONS_CLOSE_TOOLTIP: &str = "Cancel and close questions";

/// Label on the primary submit button in the Ask Questions modal.
pub const ASK_QUESTIONS_SUBMIT_BUTTON: &str = "Submit";

/// Tooltip on the primary submit button in the Ask Questions modal.
pub const ASK_QUESTIONS_SUBMIT_TOOLTIP: &str = "Submit your answers";

/// Tooltip on the Cancel button in the Ask Questions modal.
pub const ASK_QUESTIONS_CANCEL_TOOLTIP: &str = "Cancel and dismiss questions";

/// Label above the free-text input when a question has no preset options.
pub const ASK_QUESTIONS_FREE_TEXT_LABEL: &str = "Your answer";

/// Label above the free-text input when a question also offers preset options.
pub const ASK_QUESTIONS_FREE_TEXT_OTHER_LABEL: &str = "Other / additional details";

/// Placeholder inside the free-text input for a free-text-only question.
pub const ASK_QUESTIONS_FREE_TEXT_PLACEHOLDER: &str = "Type your answer…";

/// Placeholder inside the free-text input when preset options are also shown.
pub const ASK_QUESTIONS_FREE_TEXT_OTHER_PLACEHOLDER: &str = "Optional custom answer or note…";

/// Helper hint shown beside a multi-select question header.
pub const ASK_QUESTIONS_MULTI_HINT: &str = "Select one or more";

/// Helper hint shown beside a single-select question header.
pub const ASK_QUESTIONS_SINGLE_HINT: &str = "Select one";

/// Optional badge hint shown beside the secondary free-text input.
pub const ASK_QUESTIONS_OPTIONAL_HINT: &str = "Optional";

/// Formats the footer answered-count summary, e.g. `1 of 3 answered`.
#[must_use]
pub fn format_ask_questions_progress(answered: usize, total: usize) -> String {
    format!("{answered} of {total} answered")
}

/// Formats the queued-request indicator shown when additional requests wait,
/// e.g. `(2 more waiting)`.
#[must_use]
pub fn format_ask_questions_queued(queued: usize) -> String {
    format!("{queued} more waiting")
}

/// Formats a question prompt, prefixing its 1-based ordinal when the request
/// contains more than one question.
#[must_use]
pub fn format_ask_questions_prompt(index: usize, total: usize, question: &str) -> String {
    if total > 1 {
        format!("{}. {question}", index + 1)
    } else {
        question.to_string()
    }
}

#[cfg(test)]
#[path = "strings_tests.rs"]
mod tests;
