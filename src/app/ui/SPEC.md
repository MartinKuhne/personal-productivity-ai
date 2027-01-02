# UI Specification

> **GUARDRAIL**: This specification file is managed by the spec-split workflow. Do not edit
> this file directly unless explicitly instructed. Any changes to requirements must be
> reflected in the corresponding implementation code. If drift is detected between
> this spec and the actual code behavior, notify the user immediately.
>
> Part of [`SPEC.md`](../../SPEC.md) (FastMD crate). See the [Requirements Index](../../SPEC.md#requirements-index) for the full REQ-xxx → file map.
>
> Owns UI-001..UI-084, TBL-001..TBL-051. Cross-cutting requirements that also touch this module are listed at the bottom of this file.

## Scope

This module owns the user interface layer: three-pane layout and styling, directory tree, file viewer area (tabbed document interface), read-only text selection and copy/paste, document find bar, inline text editor, Options dialog, interactive agent questions modal, agent prompt history, floating utility windows, and thinking process section. The code lives in `src/app/ui/` and `src/app/ui_iced/`.

## Requirements

### User Interface Layout & Styling

* [UI-001] Pane Structure: The FastMD Viewer shall display a two-band layout consisting of a top toolbar and a three-pane middle workspace: Left Pane (directory tree, tag filter, and content search), Central Pane (tabbed Markdown document viewer), and Right Pane (always-visible Agent dialog with directory/file context line, prompt input, `Send`/`Queue`/`Stop` controls, queued prompt count, and `Clear` button). Both pane splitters shall be user-resizable, persisted across restarts, and replayed on window resize so the Central Pane absorbs viewport width changes. *(The Table of Contents pane and bottom command pane are deprecated and retired.)*
* [UI-002] Dark Color Scheme: The FastMD Viewer shall enforce a dark theme at startup and apply the FastMD brand palette (aligned to `hoarfrost` `Palette::pro()`) to the dark visuals so the dark surface is the source of truth regardless of the host system's reported theme preference. The brand palette includes:
    * Window and panel surface: `RGB(9, 9, 11)` (a near-black neutral with a 1-unit cool bias so the surface reads as a black panel, not a brown one).
    * Primary accent / selection background: `RGB(93, 96, 238)` (aligned with `hoarfrost` `Palette::pro()`).
    * Window corner radius: 8 px. Widget (noninteractive / inactive / hovered / active) corner radius: 4 px.
    * Body text: `RGB(210, 210, 210)` (off-white) for non-interactive and inactive widgets; pure white for hovered and active widgets.
    * Default dark panel fill (`RGB(27, 27, 27)`) shall NOT be used; the FastMD palette above is the only acceptable dark surface.
* [UI-003] UI Responsiveness: While executing disk I/O, compilation, or file system crawls, the FastMD Viewer shall maintain an unblocked, responsive UI thread.

### Left Column / Directory Tree

* [UI-004] When the user clicks on a file, it opens as a new tab in the file viewer area.
* [UI-005] When the user double-clicks on a file, it opens in the system default editor.
* [UI-006] When the user right-clicks on a file or folder in the directory tree, the context menu appears.
* [UI-007] When the user selects [Edit] from the context menu, and the object under the mouse cursor is a file, it opens in the system default editor.
* [UI-008] When the user selects [Delete] from the context menu, the file or folder gets moved to the recycle bin.
* [UI-009] When the user selects [Show in File Explorer] from the context menu, the system opens the system file explorer with the directory that contains the file.
* [UI-010] When the user selects [Move] from the context menu, the system shows a modal dialog containing all the known folders as well as 'Ok' and 'Cancel' buttons. When the user selects a folder and then 'Ok' the system moves the file to that folder, then closes the dialog. When the user selects 'Cancel' the dialog closes and the file is not moved or changed.
* [UI-011] When the user selects [Create Directory ...] from the context menu, the system opens a modal dialog for the user to enter a directory name, as well as 'Ok' and 'Cancel' buttons. The dialog appears next to the mouse cursor when it fits within the window; otherwise it is clamped onto the viewport. When the user enters a valid folder name and then clicks 'Ok' the system creates the directory, then closes the dialog. When the user selects 'Cancel' the dialog closes and no side effects occur.
* [UI-012] When the user selects [Rename] from the context menu, the system shows a modal dialog containing the current file name as well as 'Ok' and 'Cancel' buttons. The dialog appears next to the mouse cursor when it fits within the window; otherwise it is clamped onto the viewport. When the user makes changes to the file name and then clicks 'Ok' or presses the enter key, the system renames the file or folder, then closes the dialog. When the user selects 'Cancel' the dialog closes and the file is not moved or changed.
* [UI-013] When the user selects [Copy path] from the context menu, the system copies the fully qualified file or directory name to the clipboard.
* [UI-014] When the user selects [Print] from the context menu, and the item under the mouse cursor is a file, the system prints the page using the windows system print dialog (implemented via ShellExecute "print" verb).
* [UI-015] When the user selects [New document] from the context menu, and the item under the mouse cursor is a directory, the system opens a modal dialog for the user to enter a document name, as well as 'Ok' and 'Cancel' buttons. The dialog appears next to the mouse cursor when it fits within the window; otherwise it is clamped onto the viewport. When the user enters a valid document name and then clicks 'Ok' or presses Enter, the system creates a document with a yaml markdown header (titled with the entered name) and the file name as entered, appending `.md` when the entered name has no extension. If a file with that name exists, the system adds the current date and time to the document name until a unique file name is generated, then closes the dialog. When the user selects 'Cancel' the dialog closes and no side effects occur.
* [UI-016] The left column shall increase in size to display any one item without line breaks, to use up to 20% of the available width. The system shall re-evaluate the width needed when the user navigates to a new directory.
* [UI-017] On every level of the directory tree, directories appear before files.
* [UI-018] The directory tree should not display folders that contain no markdown files.
* [UI-019] When the user selects [Format Markdown] from the context menu, the system executes the Format Markdown quick task as described elsewhere.
* [UI-020] When the user selects [Run as prompt] from the context menu, and the object under the mouse cursor is a file, the system shall execute the content of the file as an agent prompt.
* [UI-021] Tag Filter Directory Hiding: When filtering by tag, the directory tree shall not display directories that do not contain any files matching the active tag.
* [UI-022] When the user holds the shift key, the system shall allow the user to select multiple documents.
* [UI-023] When the user has selected multiple documents, and they right click on one of the selected documents, the [multi select context menu] is shown.
* [UI-024] When the user selects [Merge] from the [multi select context menu], the system shall run a new LLM prompt instructing the LLM to merge the content into a new document and consolidate the content.
* [UI-025] When the user selects [Delete] from the [multi select context menu], the system shall move all the selected files to the recycle bin.
* [UI-050] Content Search: The left column shall provide a search box at the bottom of the directory tree pane. When the user enters a term and presses the Enter key or clicks the magnifier icon, the system shall filter the directory tree to show only files whose content contains the search term (case-insensitive). While a filter is active, the system shall replace the magnifier icon with a clear (×) icon. When the user clicks the clear icon, the system shall restore the directory tree to show all files. Directories that do not contain any matching files shall not be displayed while the filter is active.

### Middle Column / File Viewer Area

* [UI-026] When the user right-clicks on a document tab in the center panel tab bar, a tab context menu shall appear with the following options:
    * [UI-027] [Close Tab] - Closes the selected tab. If the tab has unsaved changes, prompt for confirmation.
    * [UI-028] [Close Others] - Closes all other tabs except the selected one.
    * [UI-029] [Close All Tabs] - Closes all open tabs. If any have unsaved changes, prompt for confirmation.
    * [UI-030] [Copy path] - Copies the full virtual path of the tab's file to the clipboard.
    * [UI-031] [Show in File Explorer] - Opens the system file explorer with the tab's file selected.
    * [UI-032] [Edit] and [Open in Editor] - Opens the tab's file in the configured editor (`Edit` honors `inline_editor_enabled`; `Open in Editor` opens the system default editor).
    * [UI-033] Discovered `VFS-121` note skills (such as [Format Markdown]) - Executes the corresponding note skill prompt on the tab's file.
* [UI-034] The tab context menu items [Copy path], [Show in File Explorer], [Edit], [Open in Editor], and discovered note skills shall also be available when right-clicking on a file in the directory tree (see UI-007 through UI-019), providing consistent behavior across both UI locations.

### Inline Text Editor

* [UI-035] Inline Editor Toggle: The system shall provide a configuration option `inline_editor_enabled` (default: `false`) in `config.yaml` to enable the built-in inline text editor.
* [UI-036] Edit Behavior Override: When `inline_editor_enabled` is `true`, selecting [Edit] from the file context menu (directory tree or tab bar) shall open the inline editor instead of launching the system default editor.
* [UI-037] Editor Content: The inline editor shall display only the raw Markdown body content of the file, excluding the YAML front-matter header. The front-matter shall remain unchanged on save.
* [UI-038] Editor UI: The inline editor shall appear as a modal dialog or panel overlay with a monospace text editing area, a status bar showing line/column position, and [Save] and [Cancel] buttons.
* [UI-039] Text Selection: The editor shall support standard text selection via mouse drag, double-click to select word, triple-click to select line, and Shift+arrow keys.
* [UI-040] Clipboard Operations: The editor shall support Copy (Ctrl+C), Cut (Ctrl+X), and Paste (Ctrl+V) via keyboard shortcuts and context menu.
* [UI-041] Cursor Navigation: The editor shall support cursor movement by character (←/→), word (Ctrl+←/→), line (↑/↓), line start (Home), line end (End), document start (Ctrl+Home), and document end (Ctrl+End).
* [UI-042] Undo/Redo: The editor shall support Undo (Ctrl+Z) and Redo (Ctrl+Y) with a minimum of 100 history entries.
* [UI-043] Markdown Validation: The inline editor shall validate Markdown with the GFM parser (`pulldown-cmark` with tables, footnotes, strikethrough, and task lists) on open and undo/redo, perform fast live structural validation (such as unterminated code fences) while typing, display any validation error location, and disable [Save] whenever a validation error is present.
* [UI-044] Save Behavior: On successful validation, the editor shall write the new Markdown body combined with the original YAML front-matter back to the file, then close the editor. The file watcher (REQ-403) shall detect the change and hot-reload the view.
* [UI-045] Cancel Behavior: Selecting [Cancel] shall discard all unsaved changes and close the editor without modifying the file.
* [UI-046] The inline text editor shall have an inverted, black text on white background color scheme, to help it stand out from other content.

### Background Process Log & Utility Windows — UI

* [UI-047] Floating Utility Windows: Background operations and Agent debug shall be presented as scrim-free floating, movable, resizable utility windows toggled via `☰ → Windows...`, with persisted geometry across restarts and click-to-raise z-ordering when clicked. Pressing `Escape` shall close `Agent debug` without dismissing `Background operations`; both may be closed via their title-bar close buttons.

### Thinking Process Section

* [UI-048] Thinking Delimiter: Model reasoning/thinking content wrapped in `🤔...🤔` delimiters shall be extracted and displayed in a collapsible "Thinking Process" section separate from the main response.

### Tabbed Document Interface

* [UI-049] Tabbed Document Interface: The center panel shall support multiple open documents as tabs. Clicking a file opens it in a new tab; middle-click or close button closes tabs.
* [UI-067] Deleted File Closes Its Tab: When a file with an open tab is deleted — either via [Delete] from a directory-tree context menu or from outside the application (e.g. through the file system) — the system shall close that file's tab automatically in response to the removal event. If the closed tab was the active document, the viewer shall select the last remaining open tab, or show the empty state if no tabs remain.

### Tools Dialog

* [UI-051] Dialog Trigger: When the user selects "Tools..." from the top-bar hamburger menu (`☰`), the system shall open the Tools dialog as a modal window centered over the main window.
* [UI-052] Row Layout: For every tool group (built-in and MCP server) currently known to the system, the dialog shall display a row containing: an enable checkbox, the group's display name, a kind label ("Internal" or "MCP"), the group's prompt char count (TOOL-015/016), a parallel-safe chip when the group is fully `ReadOnly` (TOOL-020), and an `Authenticate` button when MCP-020 returns `true` for that group.
* [UI-053] Toggle Behaviour: Toggling a row's checkbox shall update application configuration per TOOL-017 / TOOL-018 and persist the change to `config.yaml` immediately.
* [UI-054] Authenticate Action: When the user clicks the `Authenticate` button for an eligible MCP server, the system shall execute authentication on a background thread. The button shall display a disabled "Authenticating..." state until the task completes or fails. A status line shall report success or failure; failure shall not close the dialog.
* [UI-055] Character Count Recomputation: The dialog shall recompute the char count for every row on every open and whenever the underlying tool set changes (e.g. after a successful MCP discovery). Char counts are informational; their exact value is not part of the user contract.
* [UI-056] Close: The dialog shall provide a `Close` action (button and `Esc` keypress via the `Window::open` flag) that hides the dialog without persisting further state.
* [UI-057] Error Indicator: When a group's `last_error` is `Some`, the row shall display a warning indicator (⚠ icon) whose tooltip shows the error kind and message.
* [UI-058] Parallel-Safe Chip: When a group's `parallel_safe` is `true`, the row shall display a "✓ parallel" chip alongside the char count. The chip is informational; its absence does not imply the group is unsafe.
* [UI-059] Authenticate Error State: When an `Authenticate` call fails, the row's status line shall show the error message until the next successful authentication attempt or until the user closes the dialog.
* [UI-060] Clear Error: Each row with an error indicator shall provide a "Restart" action to clear the error state and retry.

### Top Toolbar Hamburger Menu

* [UI-061] The top toolbar shall display a [hamburger menu] button with a three line icon (`☰`) aligned to the far right. 
* [UI-061b] Clicking the [hamburger menu] button opens a dropdown menu containing clickable options and submenus in order: `Batch...`, `Tools...`, `Options...`, `Windows...`, `Chat models`, `Table wrap algorithm`, and `About FastMD...`.
* [UI-061c] The [hamburger menu] shall be rendered using the regular application foreground and background colors.
* [UI-061d] An submenu in the [hamburger menu] shall display a right arrow '>' symbol to indicate clicking the menu opens a submenu.
* [UI-061e] A menu item in the [hamburger menu] that opens a dialog shall display three dots '...' at the end of the menu text.
* [UI-062] Windows Submenu: The top toolbar hamburger menu shall contain a "Windows..." submenu offering toggles for supplementary application windows.
* [UI-063] Window Toggles: The "Windows" submenu shall contain "Background operations" and "Agent debug" items that toggle the visibility of the Background Processes and Agent Debug windows respectively.
* [UI-064] Chat Models Submenu: The top toolbar hamburger menu shall contain a "Chat models" submenu listing all configured chat models by name followed by their cost in the format `<name> (Cost: <cost>)`. 
* [UI-064b] Chat Models Submenu: When no models are configured, an informational placeholder is displayed.
* [UI-065] Chat Model Selection: The "Chat models" submenu shall display a checkmark indicator (`✓`) next to the currently selected active chat model. When the user clicks any model from the list, the system shall set that model as the active chat model while the program operates.
* [UI-065b] ChatGPT OAuth Menu Actions: Where at least one ChatGPT subscription OAuth model is configured, or a ChatGPT sign-in session is active or in progress, the "Chat models" submenu shall display a non-blocking authentication action (`Sign in with ChatGPT...`, `Signing in with ChatGPT...`, or `Sign out of ChatGPT`).
* [UI-066] Table Wrap Algorithm Submenu: The top toolbar hamburger menu shall contain a "Table wrap algorithm" submenu listing all deficit strategies with a checkmark (`✓`) next to the active choice. Selecting an algorithm updates the active table formatting strategy and persists it to configuration.

### Options Dialog

* [UI-068] Options Dialog Entry: Selecting `Options...` from the top-bar hamburger menu shall open a modal Options dialog organized into sections for General (`searxng_url`, `inline_editor_enabled`, `table_width_strategy`), Models, JMAP, CalDAV, and Libraries.
* [UI-069] Consistent List CRUD: Each list-based section (Models, JMAP, CalDAV, Libraries) shall provide a consistent Add, Edit, and Remove workflow with item counts, non-secret item summaries, inline validation (required fields, unique names, HTTP/HTTPS URL format, integer cost/priority), and inline removal confirmation.
* [UI-070] Secret Masking: Secret fields (`api_key`, JMAP `token`, CalDAV `password`) shall be masked by default with a per-field `Show`/`Hide` toggle that resets when switching sections, closing a form, or closing the dialog, and shall never appear in list summaries.
* [UI-071] Save & Live Application: Saving Options shall persist changes immediately via the configured storage handler, apply them live to the running application (including clearing a stale active chat model selection), and preserve all untouched configuration fields.
* [UI-072] Two-Stage Escape: Pressing `Escape` while an inline item editor or removal confirmation is active shall cancel only that sub-editor; pressing `Escape` otherwise shall close the Options dialog and discard unsaved edits.

### Agent Prompt History

* [UI-073] Prompt History Recall: While the agent prompt input is focused and no menu is open, pressing unmodified `Up`/`Down` arrow keys shall cycle through previously submitted prompts (up to 100 entries, trimming whitespace and deduplicating consecutive duplicates) without modifying stored entries, preserving the user's unsent live draft when returning past the newest entry.
* [UI-074] Prompt History Persistence: Submitted prompt history shall persist across application restarts and shall not be erased by clearing the active agent conversation.

### Interactive Agent Questions Modal

* [UI-075] Question Modal Rendering: When the agent invokes `ask_questions`, the system shall open a topmost modal dialog rendering each question's single-choice (radio), multi-choice (checkbox), and/or free-text input controls.
* [UI-076] FIFO Request Queue: If additional `ask_questions` requests arrive while a dialog is open, the system shall queue them in FIFO order and display the pending queue count.
* [UI-077] Question Cancellation Lifecycle: Cancelling via the modal's Cancel, close, or scrim controls shall cancel the active request and advance the queue; pressing `Escape`, stopping the agent, finishing or failing the session, or closing the window shall cancel both the active and all queued question requests so the agent never blocks indefinitely.

### Agent Debug & Document Find

* [UI-078] Agent Debug Retention Cap: The Agent Debug utility window shall retain at most the 500 most recent debug entries (FIFO) to keep memory and rendering bounded.
* [UI-079] Document Viewer Find Bar: Pressing `Ctrl+F` (or `Cmd+F`) while the inline editor modal is closed shall open a modeless find bar that searches the active rendered Markdown document case-insensitively, highlights matches, and navigates previous/next matches (`Shift+Enter`/`Enter`), dismissing on `Escape` or close. While the inline editor modal is open, `Ctrl+F` shall not open the viewer find bar.

### Read-Only Text Selection & Copy/Paste

* [UI-080] Selectable Read-Only Surfaces: The user shall be able to select text with the mouse across the rendered Markdown document viewer (headings, paragraphs, list/task text, code block bodies, table cells, YAML front-matter keys and values), the Agent transcript (Thinking Process body, user turns, assistant Markdown turns), and Agent context chrome (status line, directory prefix, active file label). Selection shall span across multiple blocks, including off-screen blocks in virtualized documents, with at most one read-only surface holding an active selection at a time.
* [UI-081] Selection Gestures & Link Preservation: Read-only surfaces shall support click-and-drag selection, double-click word selection, triple-click line selection, and `Shift+Click` range extension. Clicking a hyperlink without dragging past the drag threshold shall activate the link without creating a selection; dragging past the threshold shall select text without activating the link.
* [UI-082] Clipboard Copy & Formatting: Pressing `Ctrl+C`/`Cmd+C` or selecting `Copy` from the context menu shall copy the active read-only selection as plain text to the system clipboard, formatting table cells and YAML front-matter rows as tab-separated values (`\t` between columns, `\n` between rows) and separating distinct text blocks with blank lines. Pressing `Ctrl+A`/`Cmd+A` shall select all text on the active surface, and pressing `Escape` (when no overlay consumes it) shall clear the selection.
* [UI-083] Read-Only & Prompt Context Menus: Right-clicking a read-only selectable surface shall offer `Copy` (when a selection exists) and `Select All`. Right-clicking the agent prompt input shall offer `Cut` and `Copy` (when a selection exists), `Paste`, and `Select All` (when non-empty).
* [UI-084] Agent Prompt Single-Line Paste Normalization: Pasting into the single-line agent prompt input (via `Ctrl+V`/`Cmd+V` or context menu `Paste`) shall collapse contiguous runs of newlines and tabs into a single space and strip other control characters so multi-line clipboard content pastes cleanly without concatenating adjacent words.

---

## Existing Table Layout Renderer Requirements (TBL-xxx)

### 2. Data Model & Input Specification

* [TBL-001] The System MUST accept input comprising tabular data organized into explicit rows and columns.
* [TBL-002] The System MUST support cell content consisting of arbitrary plain text.
* [TBL-003] The System MUST support formatted text as per the markdown specification.

### 3. Layout and Geometry Calculation

#### 3.1. Sizing Constraints

* [TBL-010] The System MUST accept a maximum available target width ($W_{max}$) from the parent context.
* [TBL-011] The System MUST calculate the intrinsic minimum content width ($W_{min}$) and maximum preferred width ($W_{pref}$) for every column prior to final layout rendering.
* [TBL-012] If $W_{pref, total} \le W_{max}$, the System MUST allocate each column its preferred width $W_{pref}$.
* [TBL-013] If $W_{pref, total} > W_{max}$, the System MUST shrink column widths down to fit $W_{max}$, without reducing any column below its $W_{min}$, unless $W_{max} < W_{min, total}$.

#### 3.2. Overflow and Wrapping

* [TBL-020] When column width allocation is less than cell content length, the System MUST wrap text content onto subsequent lines.
* [TBL-021] The System SHOULD break lines preferentially at whitespace characters.
* [TBL-022] If a single continuous word exceeds the allocated column width, the System MAY fallback to horizontal scrolling.
* [TBL-023] When $W_{max} < W_{min, total}$ and horizontal scrolling is engaged, the System MUST still allocate wrapped column widths down to each column's $W_{min}$ rather than reverting to unwrapped preferred widths.
* [TBL-024] When a horizontally scrollable table extends below the visible viewport, the System MUST pin its horizontal scrollbar to the bottom edge of the table's visible viewport region; when the table's bottom is visible, the scrollbar MUST dock in a reserved gutter below the last row without overlapping cell text. Horizontal wheel and `Shift` + vertical wheel MUST scroll the table horizontally while unmodified vertical wheel continues scrolling the document.

---

### 4. Alignment and Padding

* [TBL-030] The System MUST align horizontal content LEFT.
* [TBL-031] The System MUST align vertical content alignment within cells: TOP.
* [TBL-032] The System MAY have inner cell padding (top, bottom, left, right) on a per-cell, per-column, or global table level.
* [TBL-033] If present, Padding MUST be factored into all column width and row height calculations.

---

### 5. Rendering & Decoration

* [TBL-045] The System MUST render a medium-gray border (1 px width, color approximately RGB 120, 120, 120) around the outer perimeter of every markdown table.
* [TBL-044] The Renderer SHOULD NOT perform redundant re-layout passes if neither table data nor target viewport dimensions have changed.

---

### 6. Performance & Error Handling

* [TBL-50] Malformed input (e.g., inconsistent row lengths, negative padding values) MUST NOT result in undefined behavior or memory corruption. The System SHOULD return a descriptive error or normalize the input gracefully.
* [TBL-51] The system SHOULD use available resources (memory, threads, parallelism etc) to speed up processing.

---

## Cross-cutting references

- UI-004 / UI-034 — File open behaviour coordinates with [`src/app/tab_manager.rs`](../../app/tab_manager.rs) and [`src/app/selection_manager.rs`](../../app/selection_manager.rs).
- UI-016 — Left column width logic lives in [`src/app/panel_layout.rs`](../../app/panel_layout.rs).
- UI-017 / UI-018 — Directory tree rendering and filtering in [`src/ui/tree.rs`](../ui/tree.rs).
- UI-022 / UI-023 / UI-024 / UI-025 — Multi-select handling in [`src/ui/panels/left.rs`](../ui/panels/left.rs) and [`src/app/selection_manager.rs`](../../app/selection_manager.rs).
- UI-035..UI-046 — Inline editor implementation in [`src/editor_egui.rs`](../../editor_egui.rs); validation uses [`src/markdown/parser.rs`](../markdown/parser.rs).
- UI-047 — Background log tab UI in [`src/ui/background_logs.rs`](../ui/background_logs.rs); log buffer owned by [`src/background/`](../background/) (see REQ-460..465 in `src/background/SPEC.md`).
- UI-048 — Thinking delimiter rendering in [`src/ui/panels/center.rs`](../ui/panels/center.rs); delimiter extraction in [`src/agent/response_formatter.rs`](../agent/response_formatter.rs) (AGENT-022).
- UI-049 — Tab management in [`src/app/tab_manager.rs`](../../app/tab_manager.rs).
- UI-050 — Tree content-search state in [`src/app/tree_search.rs`](../../app/tree_search.rs); search box UI in [`src/ui/panels/left.rs`](../ui/panels/left.rs).
- UI-004 / UI-026..UI-034 — Tab context menu and file actions in [`src/ui/panels/center.rs`](../ui/panels/center.rs).
- UI-067 — Tab closure on external file removal is driven by the watcher in [`src/workspace/watcher/`](../workspace/watcher/) through [`src/app/tab_manager.rs`](../../app/tab_manager.rs).