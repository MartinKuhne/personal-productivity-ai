# FastMD C4 Architecture Diagram

## Context Diagram (Level 1)

```mermaid
C4Context
  title FastMD System Context

  Person(user, "User", "Views, edits and batch-processes Markdown libraries; drives an AI agent")

  System_Boundary(fb, "FastMD") {
    System(fastmd, "FastMD Desktop", "Rust + iced native Windows app (crate 'fastmd')")
  }

  System_Ext(llm, "OpenAI-compatible LLM", "OpenRouter, Ollama, LM Studio, or any compatible /v1 endpoint")
  System_Ext(chatgpt, "OpenAI / ChatGPT OAuth & Responses API", "ChatGPT subscription via OAuth 2.0 + PKCE and Responses API")
  System_Ext(jmap, "JMAP Server", "Email, calendar, contacts (Rustave Stork AG)")
  System_Ext(caldav, "CalDAV/CardDAV", "Calendar + address-book servers")
  System_Ext(searxng, "SearXNG", "Web search backend (self-hosted)")
  System_Ext(nominatim, "Nominatim / Open-Meteo", "Geocoding + weather")
  System_Ext(playwright, "Chromium via Playwright", "Browser automation sub-system")
  System_Ext(pdf, "PDF Converter CLI", "External command (pdf_converter_command)")
  System_Ext(fs, "Local Filesystem", "Content libraries on disk")

  Rel(user, fastmd, "Uses")
  Rel(user, chatgpt, "Signs in via system browser (OAuth 2.0 + PKCE)")
  Rel(fastmd, llm, "Chat completions / vision / embeddings")
  Rel(fastmd, chatgpt, "OAuth 2.0 + PKCE token exchange & Responses API")
  Rel(fastmd, jmap, "JMAP (email/calendar/contacts)")
  Rel(fastmd, caldav, "CalDAV/CardDAV")
  Rel(fastmd, searxng, "web_search")
  Rel(fastmd, nominatim, "weather tool (geocode + forecast)")
  Rel(fastmd, playwright, "browser_* tools")
  Rel(fastmd, pdf, "PDF rendering worker")
  Rel(fastmd, fs, "Reads/writes content libraries")
```
## Container Diagram (Level 2)

The `fastmd` crate produces a single desktop application. The UI runs on the
**iced 0.14** runtime stack, all of it inside the one native binary:

| Layer | Crate (locked in `Cargo.lock`) | Role |
| --- | --- | --- |
| Windowing / OS event loop | `winit` 0.30 | Window creation, input events, DPI reports, close requests |
| GPU renderer | `wgpu` 27 | Hardware-accelerated paint (the `wgpu` cargo feature) |
| Software renderer | `tiny-skia` 0.11 | CPU paint path when no usable GPU backend is present |
| Text shaping | `cosmic-text` 0.15 | Font resolution, glyph shaping, text layout, hit-testing |
| Elm runtime + widgets | `iced` 0.14 / `iced_widget` 0.14.2 | `boot`/`update`/`view`/`subscription` loop, widget kit, theme/palette plumbing |

The application's own async work (buses, background workers, the agent driver)
runs on `tokio`. `iced` currently uses its default `thread-pool` executor
rather than enabling the `tokio` feature, so the two currently do not share a
runtime and meet at the `ui_iced::subscription` bridge (see the Messaging
diagram below).

```mermaid
C4Container
  title FastMD — Containers

  Container_Boundary(app_crate, "fastmd crate") {
    Container(ui_iced, "ui_iced", "Iced UI subsystem: boot/update/view/subscription, panels, overlays, renderers")
    Container(ui_free, "ui (framework-free)", "Domain view-models, string + palette tokens, tab/selection/tree/persisted state")
    Container(orch, "AppOrchestrator", "Wires config, workspace, tabs, tags, dialogs, agent session, command executor")
    Container(bus, "bus", "Bus<T> broadcast + typed mpsc channels + UserCommand intake")
    Container(bg, "background", "Indexer, file watcher, PDF/image workers, log ring buffer")
    Container(md, "markdown", "GFM parse -> RenderEvent/InlineElem model, Fair Table Width solver")
    Container(ws, "workspace", "Workspace file/directory projection, content libraries, Tags")
    Container(exp, "export", "Print + Typst PDF pipeline")
  }

  Container(agent_crate, "fastmd-agent", "Separate crate: agent turn loop, unified LLMClient (Chat Completions + ChatGPT OAuth / Responses API), shared OAuth 2.1, tool registry + tools")
  Container_Ext(hoarfrost, "hoarfrost (external crate)", "External crates.io dependency v0.14.2, NOT a workspace member: UIF-* design tokens, contrast solver, focus model, menu engine, surface hosts. Since INT-3..INT-8 fastmd renders through its widgets and surfaces, not only its tokens")
  Container(iced_rt, "iced runtime", "winit + wgpu/tiny-skia + cosmic-text under the Elm loop")

  Rel(ui_iced, ui_free, "borrows view-models, strings, palette tokens")
  Rel(ui_iced, bus, "publishes UserCommand; reads buses through the subscription bridge")
  Rel(ui_iced, iced_rt, "builds Elements; the runtime paints and dispatches input")
  Rel(ui_free, hoarfrost, "derives overlapping palette tokens from UIF-TOK-005")
  Rel(ui_iced, hoarfrost, "tokens, framework widgets, menu engine, modal frames, movable hosts, z-order bands")
  Rel(ui_iced, orch, "reducer drives orchestrator state transitions")
  Rel(orch, ws, "file/tag/directory state")
  Rel(orch, agent_crate, "submits AgentPrompt, observes AgentEvent")
  Rel(orch, md, "parses the open document")
  Rel(orch, exp, "print / save-as-PDF jobs")
  Rel(bg, bus, "publishes FileChanged / DirectoryChanged / BackgroundEvent")
  Rel(ws, bus, "consumes separate file and directory event buses")
```

There are two crates in this workspace that matter to the picture above:
`fastmd` (the application, `src/app/`) and `fastmd-agent` (the agent engine,
`src/agent/`). They are wired together — `AppOrchestrator` submits prompts to
and observes events from `fastmd-agent`.

`hoarfrost` is **not** a third workspace crate. It is an external library
dependency published to crates.io from <https://github.com/MartinKuhne/hoarfrost>
and required by version in the root `Cargo.toml` (`0.14.2`), so cargo builds it
as a dependency of `fastmd` and never as a member of this workspace. See
*External Container — `hoarfrost`* further down.

`hoarfrost` is consumed by the application in two distinct ways, and the
distinction is the one thing a reader should carry away from this section.

**Tokens (since INT-1).**

- `src/app/ui/theme.rs` derives every overlapping semantic palette token
  from `hoarfrost::token::color::Palette::dark()` (`UIF-TOK-005`) instead
  of a literal, and delegates the inverted editor set (`bg`, `fg`, `err`,
  `placeholder`) to `hoarfrost::token::color::EditorPalette::inverted()`
  (decision **D-4**, `placeholder` added in `0.14.2`);
- `src/app/ui_iced/theme.rs` maps the framework palette onto the iced
  theme roles and takes the modal scrim from
  `hoarfrost::surface::zorder::scrim_for`;
- `src/app/ui_iced/layout.rs` binds the pane-grid resize leeway to
  `hoarfrost::token::size::SPLITTER_GRAB` (`UIF-TOK-002`).

**Widgets and surfaces (since INT-3, completed through INT-8).** The
framework's claim that the app renders "only as the design token source"
was true at INT-1 and is false now. The table below is the live
integration surface, read from the `hoarfrost::` imports of the production
modules under `src/app/ui_iced/` — not from an intention list.

| App module(s) | Framework subsystem rendered through |
| --- | --- |
| `hamburger.rs`, `context_menu.rs`, `menu_surface.rs` | `surface::menu` — `MenuCascade` openness controller, `model::{Menu, Row}`, `view` row matrix; `geometry::anchor` solves card placement and flips |
| `dialogs.rs` | `surface::input_dialog` — Create / Rename / Move / Delete; `widget::text_input` on the controlled path (`TextInputModel`, `TextInputEmission`), `validation::disallowed` + `validation::punish` |
| `about.rs`, `batch_dialog.rs`, `editor.rs`, `tools_dialog.rs` | `surface::modal` — `ModalSizing` + `ModalFrame` for card geometry, `ResizeFloors` to bound a size the user dragged a card to, `ModalError` / `ErrorLocation` / `Recovery` for error placement and focus restoration |
| `movable_shell.rs`, `agent_debug.rs`, `logs.rs`, `persisted.rs` | `surface::movable` — `MovableHost` / `MovableSpec` drive the title bar, resize handles, follow-scroll geometry and `GeometryStorage` persistence |
| `panels/top.rs`, `panels/left.rs`, `agent/mod.rs`, `agent/prompt_input.rs`, `logs.rs`, `agent_debug.rs`, `batch_dialog.rs` | atoms — `widget::button_widget::Button` (+ `ButtonVariant`), `widget::text_input` (controlled `TextInputModel` / `TextInputEmission` on the agent prompt and left-panel search; callback `TextInput::new` on log/debug search and the Batch wildcard-pattern field, omitted in Directory mode per SPEC `BATCH-007`); Batch prompt candidates are discovered on the iced task executor when the dialog opens, and `StartBatch` carries the selected prompt body snapshot; prompt discovery errors use error code `BATCH-4001` |
| `tools_dialog.rs`, `batch_dialog.rs`, `ask_questions_dialog.rs` | composites, toggles, and status atoms — `composite::list_tile`, `composite::form_field`, `widget::badge`, `widget::toggle`, `widget::toggle_widget::{RadioGroup, Checkbox}`, `widget::progress`; `ask_questions_dialog.rs` pairs with framework-free `ui/ask_questions.rs` and bridges `UserQuestionGate` via `IcedQuestionGate` |
| `attributions.rs` | `widget::hyperlink` (the credits list is a **region of the About card**, not a card of its own: it takes its frame from `about::modal_frame()` and its height from the host) |
| `panels/left.rs` | `composite::tree_row` — row geometry, selection band and the role-based label fill-lock **only** (see *Known integration gaps*) |
| `panels/center.rs` | `composite::tab_strip` — `TabStrip`, `TabStripModel`, `TabItem` for the document tab strip (recessed `surface.sunken` track, `surface.overlay` active tab fill, `2px` top accent bar, `[TAB_MIN_WIDTH, TAB_MAX_WIDTH]` width clamping, `24×24px` close targets, full-path tooltips, and horizontal scrolling) |
| `app/{mod,boot,state,overlay_state,view_models,skill_cache}.rs`, `update/{mod,frame_tail,command_router,inbound,menu,overlay,panels}.rs`, `message.rs` | `surface::zorder` band model + `SurfaceRegistry`, `focus::FocusState`, `bridge::focus_task`, `geometry::clamp::ResizeHandle` |
| every converted surface | `token::{space, size, shape, typography, color, contrast}`, `state::{BaseState, VisualState}` |

The controlled text-input event boundary distinguishes an explicit
`Committed` (Enter or an explicit settle) from `FocusCommitted` (an edit
settled by blur), while both remain members of the commit tier. The mounted
agent prompt field submits only the explicit event; blur synchronizes its
draft without starting an agent run. Name dialogs deliberately route both
events to their existing submit behavior.

No `fastmd` type appears anywhere in `hoarfrost`'s API, so the dependency
stays strictly one-way.

**Still not consumed:** `ModalHost` and `InputDialogHost` (the app takes
their frame, sizing and error semantics but keeps dismiss ownership — see
*The integration contract (INT-3 .. INT-8)* in the *External Container —
`hoarfrost`* section below);
`bridge::tab_task`, so framework-driven `Tab` traversal is not wired;
and the framework's `composite::search_input`, which does not exist. The
six FastMD document/log content tokens stay app-owned literals under
decision **D-2**. Porting what remains is the follow-on work decision
**D-8** describes. See that section further down for what the dependency
provides, what it deliberately does not own, and where
the seams between the two still leak.

## Optional Vector Search

When the `vector-search` feature is enabled, `app/background/vector_search.rs` owns a SahomeDB collection and `app/background/embeddings.rs` builds an OpenAI-compatible embedding client (via `async-openai`) from the user-configured `embeddings` model (AGENT-005); models on `LlmBackendKind::ChatGptOAuth` are skipped with a warning because ChatGPT subscriptions do not expose an embeddings endpoint. `Task` creates the shared service before starting the initial scan, subscribes it to `Bus<FileChanged>` before scan events are published, and injects the service into `AgentSession` through the existing `Extensions` container. Markdown chunks are hashed, embedded, and stored in the local collection; the read-only `vector_search` built-in tool performs searches through that service. The service does not replay file events emitted before its subscription and reports progress through `BackgroundEvent::Process(LogEntry(...))` every 100 processed Markdown files.


### UI Layer (Level 3)

`ui_iced/` renders the desktop app. The UI is one iced Elm loop — `boot`
(builds the state, returns the batched boot `Task` chain), `update` (the
reducer), `view` (pure widget construction) and `subscription` (the inbound
bus bridge) — wired together by `ui_iced::app::launch`. The loop's state is
`AppState` (`ui_iced/app/state.rs`), a **thin wrapper** around the framework-free
`FastMdApp` domain object plus the iced-specific runtime bits: the pane-grid
state, the live bus receivers, the injected UI-state storage, the OS scale
baseline, the last known viewport size, `DirtyModels` selective-rebuild flags,
and the derived caches (`DocumentRenderCache`, `SkillListingCache`,
`AgentTranscriptCache`, `BackgroundLogsCache`, `FindMatchCache`,
`TagFilteredTreeCache`).

The window is a **two-band / three-pane** layout: the top toolbar band and the
middle band. The middle band is an `iced::widget::pane_grid` split
`left | (center | right)` — Left (virtualized file tree & search), Center
(tabbed Markdown document viewer with prefix-sum viewport virtualization), and
Right (always-visible Agent dialog with incremental `markdown::Content::push_str`
streaming). The Table of Contents pane (`ui_iced/panels/right.rs` +
`ui_iced/view.rs::toc_body`) remains in the codebase (and
`LayoutMessage::TocAutoFit` remains testable), but is intentionally not mounted
in the live view and document loads no longer resize the right pane. Pane-grid
resize drags reduce 1:1 onto the pure `PanelLayout` widths, clamped by the
UI-016 min/max constants. Every floating surface (context menu, inline editor,
small dialogs, log viewer, agent debug window, find dialog, tools dialog,
options dialog, About, batch dialog, ask-questions modal) is mounted by a
single **overlay host** in fixed `Stack` slots, with Band-1 utility cards
(`Logs` and `AgentDebug`) ordered dynamically by `band1_order` from
`SurfaceRegistry` so click-to-raise promotes the active card visually, and a
scrim layer that swallows input below blocking modals.

The view holds no state. Each panel is a pure function over an immutable
borrowed view-model snapshot; all snapshots live in `AppState::models` and are
incrementally refreshed by `AppState::flush_dirty_models` (called at the end of
`update` via `frame_tail::finish_frame`, with `rebuild_view_models` available
as a full `DirtyModels::ALL` flush) because several iced widgets (notably
`pick_list`) borrow their option vectors out of the snapshot and cannot own
them inside `view`. Zero-message pointer tracking uses
`CursorTracker` / `CursorSlot` (`ui_iced/pointer_area.rs`) and delayed UI wakes
use the shared non-blocking min-heap timer thread (`ui_iced/timer.rs`) rather
than sleeping on iced's `thread-pool`. All colours flow from
`ui/theme.rs`, the single source of truth for the dark palette (`Palette`,
whose token type is `iced::Color`) and the inverted inline-editor token set
(`EditorColors`); `ui_iced/theme.rs` maps those semantic tokens onto the iced
palette roles and hands the resulting `iced::Theme::custom` to the launch
builder. Repeated iced idioms — the cursor-anchored, viewport-clamped context
menu, the blocking modal card, its corner resize grip and the full-area gesture
lane that carries a drag, the confirm/cancel button pair, the
follow-the-stream scroll rule — live in `ui_iced/overlay.rs` and
`ui_iced/logs.rs`, which the panels, modals, tree and renderers call instead
of hand-rolling the widget tree. Since INT-3..INT-8 the *geometry, frame
and band semantics* behind those idioms come from `hoarfrost` rather than
from local arithmetic, while open/close/dismiss ownership stays with
`OverlayState` — see *The integration contract (INT-3 .. INT-8)* in the
*External Container — `hoarfrost`* section below.

`hoarfrost` is deliberately **not** a node in this diagram: it is an external
container (see *Container Diagram (Level 2)*) and every node here maps to a real
directory or module under `src/app/`. Which framework subsystem each module
renders through is named in the node labels and in the integration table above.
`token_lint_gate` is the one node that is a **checker rather than a runtime
participant**: its single edge records what it reads, not what it calls —
`scan_app()` runs hoarfrost's scanner over the app sources (`src/app`) with Rule
B scoped to `ui_iced/`, i.e. every module in this diagram, and Rule A naming
`ui/theme.rs` as the crate's only colour-definition file. It is driven by its
`#[cfg(test)]` sidecar `token_lint_gate_tests`, never by the running app.

```mermaid
C4Component
  title FastMD — UI Layer (ui_iced)

  Component(app, "app/ ({mod,boot,state,overlay_state,view_models,skill_cache})", "AppState (thin wrapper over FastMdApp) + DirtyModels + caches + ViewModels + OverlayState (hoarfrost SurfaceRegistry + FocusState, derived index only, band1_order); boot/boot_with_persisted (synchronous DEC-009 ConfigArrived publish), window_settings, launch() builder chain")
  Component(update, "update/ ({mod,frame_tail,command_router,inbound,menu,overlay,panels})", "Top-level reducer: DirtyModels tagging, window close/save, pane resize, command_router, inbound bus reductions, menu cascades, overlay/dialog reducers, frame_tail flush_dirty_models")
  Component(view, "view", "Two-band / three-pane layout (top toolbar + middle pane_grid: left tree, center tabbed markdown, right agent dialog) under the overlay host with fixed Stack slots and Band-1 z-order; preserved toc_body stays unmounted")
  Component(sub, "subscription", "Inbound Subscription<Message> lanes via SharedReceiver (Arc-identity Hash): ConfigArrived, FileChanged, DirectoryChanged, AgentEvent, BackgroundEvent (8192 cap), optional PendingQuestions (Lagged(n) surfaced) + window lane")
  Component(msg, "message", "Top-level Message enum: one variant per logical interaction channel (Window, Layout, Command, Tree, Tab, Editor, Agent, Search, Logs, Theme, Render, Dialog, About, Batch, Tools, Options, AskQuestions, AgentDebug, Inbound, Boot)")
  Component(layout, "layout", "Two-band / three-pane pane-grid geometry: Configuration tree, MiddleBandPanes id discovery, resize -> PanelLayout clamping")
  Component(panels, "panels", "Pure pane view functions: top toolbar, virtualized left tree/search, virtualized center tabs/document, right ToC rules (unmounted in live view); hoarfrost button_widget / text_input / combo_box + tokens")
  Component(render, "render", "Markdown viewing path: 3-layer DocumentRenderCache + Arc<Document> revision reuse -> zero-copy borrowed iced widgets (heading, inline, code, table, yaml, sticky_scroll)")
  Component(overlay, "overlay", "Context-menu + blocking-modal primitives: anchor clamping, scrim blocker, confirm/cancel pair; card sizing and frame delegated to hoarfrost modal::ModalSizing / ModalFrame; modal resize grip + gesture lane")
  Component(menuui, "hamburger / context_menu / menu_surface / menu_aim", "Menu rendering through hoarfrost surface::menu (MenuCascade + row view), geometry::anchor placement, and AimCorridor submenu hover aiming corridor driven via timer.rs")
  Component(movui, "movable_shell", "Movable card chrome driven by hoarfrost movable::MovableHost: title bar, resize handles, filter/footer bands, follow-scroll")
  Component(editor, "editor", "Inline Markdown editor modal: text_editor host, DEC-007 undo/redo history stack, pre-save GFM validation, front-matter-preserving save")
  Component(agentui, "agent", "Always-visible right-pane agent dialog (mod.rs, panel_state.rs, transcript.rs, prompt_input.rs): header/status, incremental markdown::Content::push_str streaming transcript, thinking-delimiter gate, prompt input + Send/Queue/Stop")
  Component(windows, "logs / agent_debug / dialogs / about / batch_dialog / tools_dialog / options_dialog / ask_questions_dialog / find_dialog / search", "Overlay cards and pure rules; logs and agent_debug are virtualized over MovableHost; find_dialog uses FindMatchCache (Ctrl+F gated while editor open); ask_questions_dialog bridges IcedQuestionGate. attributions.rs renders inside About")
  Component(persist, "persisted", "PersistedUiState save/restore through the injected UI-state storage handler")
  Component(tablew, "table_width (iced adapter)", "Available width -> FTWA solver inputs -> pinned iced column widths; isolated cosmic-text FiraSansShaper with heuristic fallback for non-Fira faces")
  Component(gate, "token_lint_gate", "App-side token gate: hoarfrost's scanner run over ui_iced under an app Scope (colour owner ui/theme.rs, visual scope ui_iced/, app geometry registry + enumerated allow-list)")
  Component(theme, "theme", "Palette token -> iced palette-role mapping; Theme::custom('FastMD Dark'); scrim colour (UI-002/GUD-003)")
  Component(fonts, "fonts", "Synchronous font_system().write() registration (latched once in build_state) for embedded Phosphor + platform symbol fallback; font_boot_task replays outcome")
  Component(timer, "timer", "Shared non-blocking min-heap timer thread parked on Condvar::wait_timeout for tooltip and menu-aim delays")
  Component(ptr, "pointer_area", "Zero-message CursorTracker / CursorSlot (Arc<AtomicU64>) and PointerPressArea press-coordinate widgets")
  Component(osshell, "os_shell", "Framework-free platform wrappers: open-in-system-editor, reveal-in-file-explorer, open-URL")
  Component(logo, "logo", "The single place the shared logo mark element is constructed")
  Component(helpers, "test_helpers / glyph_resolution (cfg(test))", "Framework-free fixtures (test_app / test_app_state over in-memory storage) and glyph face-resolution probe")

  Rel(app, update, "boot -> update")
  Rel(app, view, "boot -> view")
  Rel(app, sub, ".subscription(receivers)")
  Rel(update, msg, "reduces every channel")
  Rel(update, sub, "Inbound messages originate here")
  Rel(view, panels, "mounts top toolbar + left/center panes")
  Rel(view, agentui, "mounts right-pane agent dialog")
  Rel(view, overlay, "stacks the floating layers")
  Rel(view, render, "renders the open document")
  Rel(panels, msg, "emits Message::Command / panel channels")
  Rel(agentui, msg, "emits Message::Command / Agent channels")
  Rel(panels, overlay, "context menus + modal cards")
  Rel(panels, layout, "pane geometry")
  Rel(render, tablew, "solved column widths")
  Rel(theme, app, ".theme(fastmd_dark_theme)")
  Rel(fonts, app, "font boot task in boot()")
  Rel(update, osshell, "platform side effects")
  Rel(panels, logo, "logo_mark")
  Rel(gate, view, "scans the ui_iced tree view composes")
```

Within `agent/`, `agent/prompt_input.rs` owns the relocated command and context
helpers (`compute_prompt_prefix`, `compute_file_context`, `format_models_list`,
`parse_command_intent`, `submit_commands`, `stop_button_variant`,
`stop_button_color`) and renders the context line (`prompt_prefix` +
`file_context`), full-width controlled prompt input, and `Send`/`Queue`/`Stop`
controls inside the right-pane agent dialog.

Supporting UI types (framework-free, in `ui/`): `TreeNode{name,path,is_dir,children:BTreeMap}`,
`ToCEntry{title,level,id}`, `PersistedUiState{schema_version,left/right_panel_width,window_x/y/width/height,font_size_scale,expanded_dirs}`.

## Component Diagram (Level 3) — Agent Core

`agent/` implements the LLM tool-loop. A single long-lived driver thread
(spawned by `AgentSessionManager`) owns a `Receiver<AgentPrompt>` and blocks
on `recv()`. On each prompt, it builds a per-session `AgentContext` and runs
`run_agent` directly inline (no double-spawn). The agent publishes
`AgentEvent`s on a `Bus<AgentEvent>` (tokio broadcast); the UI subscribes
and drains per frame.

> **Agent↔UI Seam (feature 003, complete)**: `agent/events.rs` defines the
> structured seam types — `AgentPrompt` (UI→agent mpsc input, carries
> `session_id: Uuid` + `cancel_flag: Arc<AtomicBool>`), `AgentEvent`
> (agent→UI `Bus<AgentEvent>` broadcast output, deduplicated session-tagged
> variants), `AgentStatus` (typed status), `ToolSideEffect` (file-creation side
> effect), `DelegateToolCall` (structured web-delegate trace). The old
> `BackgroundEvent::Agent(LegacyAgentEvent)` variant and the
> `tx_gui: Sender<BackgroundEvent>` path have been removed. UI formatting
> lives in `src/app/ui/agent/agent_render.rs`; the agent has zero `ui::render`
> imports. `AgentSessionManager`'s `debug_entries` buffer is a bounded
> `VecDeque` capped at `MAX_DEBUG_ENTRIES = 500` (FIFO eviction tracking
> `debug_evicted`).

```mermaid
C4Component
  title FastMD — Agent Core & LLM Transport (fastmd-agent)

  Component(mgr, "AgentSessionManager", "Owns AgentState, prompt_tx (UI->agent mpsc), event_bus (Bus<AgentEvent>), and driver_handle")
  Component(impl, "agent_impl", "run_agent / run_agent_inner: resolves LLMClient, builds messages, runs turn loop inline")
  Component(ctx, "AgentContext", "Per-session config, prompt, history, cancel_flag, session_id, event & file observers")
  Component(ev, "events", "AgentPrompt, AgentEvent (11 session-tagged variants), AgentStatus, ToolSideEffect, DelegateToolCall")
  Component(llm, "LLMClient", "Unified transport (OpenAiChatCompletions + ChatGptOAuth), parse_usage_block, retry/backoff")
  Component(resp, "llm/responses_api", "Responses API request/response/SSE translation and async HTTP transport")
  Component(llmoauth, "lib/llm_oauth", "ChatGptOAuthClient: interactive sign-in, cached token lookup, proactive & 401 refresh, sign-out")
  Component(oauth, "lib/oauth", "Shared OAuth 2.1 primitives: PKCE S256, loopback redirect, atomic TokenStore, RFC 7591 client, types")
  Component(mcpoauth, "lib/mcp/oauth", "MCP OAuth 2.1 discovery, step-up auth flow, and re-exports over lib/oauth")
  Component(pb, "SystemPromptBuilder", "with_active_file/dir/selected_files; USER.md injection per library; /System/Templates YAML summary injection (app/agent/prompts.rs + app/config/templates.rs)")
  Component(te, "ToolExecutor", "returns (results, Vec<ToolSideEffect>); safe tools parallel / unsafe tools sequential")

  Rel(mgr, impl, "submit_prompt -> run_agent")
  Rel(impl, ctx, "builds per-session context")
  Rel(impl, ev, "publishes AgentEvent on Bus<AgentEvent>")
  Rel(mgr, ev, "owns event_bus: Bus<AgentEvent>")
  Rel(impl, llm, "chat completions")
  Rel(llm, resp, "Responses API transport (ChatGptOAuth)")
  Rel(llm, llmoauth, "Bearer token & 401 refresh")
  Rel(llmoauth, oauth, "PKCE S256, loopback redirect, TokenStore")
  Rel(mcpoauth, oauth, "PKCE S256, loopback redirect, TokenStore")
  Rel(impl, pb, "system prompt")
  Rel(impl, te, "dispatch tools")
```

#### Unified LLM Transport & Shared OAuth 2.1 Layer (`src/agent/`)

- **Shared OAuth 2.1 primitives (`src/agent/lib/oauth/`)**: Extracted from the MCP OAuth implementation into a reusable subsystem (`pkce.rs` RFC 7636 `S256` + CSRF `state` and extra-param URL builders, `redirect.rs` RFC 8252 loopback HTTP callback server and browser opener, `store.rs` atomic JSON `TokenStore` with restrictive OS file permissions and provider metadata, `client.rs` RFC 7591 client resolution, and `types.rs` protocol payloads and `OAuthError`). Reused by both `src/agent/lib/mcp/oauth/` (persisting `mcp-oauth-tokens.json`) and `src/agent/lib/llm_oauth/` (persisting `llm-oauth-tokens.json`).
- **ChatGPT Subscription OAuth (`src/agent/lib/llm_oauth/`)**: `ChatGptOAuthClient` (`openai.rs`) implements the OpenAI / ChatGPT OAuth 2.0 + PKCE sign-in flow (`sign_in`, `get_valid_access_token`, `force_refresh_access_token`, `force_refresh_access_token_if_unchanged`, `sign_out`, `is_signed_in`, `auth_status` -> `LlmAuthStatus`), sharing per-directory instances via `shared_in_dir` so concurrent turns coalesce refreshes behind one lock and persisting any issued `oaiapp_...` dynamic client ID. Interactive sign-in runs asynchronously from the UI (`UserCommand::StartLlmOAuth` -> `BackgroundEvent::LlmAuth(LlmAuthEvent::Completed)`), while background token lookup never launches a browser and fails cleanly with `OAuthError::NotSignedIn` when signed out. Token persistence always uses an injected directory derived from `ConfigStorageHandler::config_dir()` / `config_path` (never hardcoded `%APPDATA%` per `RUST-006` / `RUST-024`), and all token values are redacted in `Debug` output (`NFR-009`).
- **Responses API wire protocol (`src/agent/llm/responses_api.rs`)**: Pure translation helpers (`build_responses_request`, `parse_responses_json`, `parse_responses_sse`) plus `send_responses_request` bridge FastMD's canonical Chat Completions message, multimodal vision (`image_url` <-> `input_image`), tool schema/call, reasoning, and token-usage formats to the OpenAI Responses API (defaulting to `DEFAULT_OPENAI_RESPONSES_URL` = `https://api.openai.com/v1/responses`, with override support for `DEFAULT_CHATGPT_RESPONSES_URL` = `https://chatgpt.com/backend-api/codex/responses`), supporting both JSON and streaming SSE responses.
- **Unified `LLMClient` routing (`src/agent/llm_client.rs`)**: `LLMClient` dispatches over `LlmTransport::{OpenAiChatCompletions, ChatGptOAuth}` constructed from `LlmConfig` (`LlmBackendKind::{OpenAiCompatible, ChatGptOAuth}`) via `LLMClient::from_llm_config` / `LLMClient::from_agent_config`. All five LLM completion consumers route through `LLMClient` transparently:
  - `src/agent/agent_impl.rs` (interactive desktop agent turn loop)
  - `src/app/agent/batch/executor.rs` (`BatchJobExecutor` concurrent batch runs via `spawn_blocking`)
  - `src/agent/tools/web/delegate.rs` (`web_delegate` sub-agent research loop)
  - `src/app/background/vision_processor.rs` (`ImageVisionWorker` multimodal image description)
  - `src/app/integrations/discord/bot.rs` (`DiscordBot` chat mentions and slash commands)

## Component Diagram (Level 3) — Tool System

`tools/` defines the `Tool` trait and a `ToolManager` (formerly
`ToolRegistry`) that owns the catalog of built-in and MCP-discovered
tools, the per-group enable/parallel-safe/error state, and the
[`McpClients`](../../src/agent/lib/mcp/mod.rs). `ToolContext<'a>` is the single
parameter passed to every `Tool::execute`, carrying `&AppConfig` and
`&Bus<FileChanged>`.

```mermaid
C4Component
  title FastMD — Tool System

  Component(reg, "ToolManager", "catalog + per-group state + error tracking + parallel-safety; register_builtin, register_mcp_tool, execute, get_schema, safety_of, parallel_safe_tools, set_group_enabled, record_error, clear_error, refresh_state, refresh_mcp_tools")
  Component(tctx, "ToolContext", "{config, file_event_bus, extensions}; VFS shim over app::vfs::resolve::resolve plus CancelFlagExt and UserQuestionGateExt (defaults to UnavailableQuestionGate)")
  Component(mcp, "McpToolAdapter", "wraps agent::lib::mcp::McpClientManager into a Tool impl; LLM-tool-loop glue in agent/tools/mcp/adapter.rs")
  Component(fs, "filesystem tools", "grep, read_file, read_lines, create_file, insert_lines, replace_text, list_files")
  Component(yaml, "yaml_header", "read_yaml_header, write_yaml_header")
  Component(templates, "templates", "get_template (read-only lookup of /System/Templates via VFS with front-matter stripping; TMPL-4001 on read failure)")
  Component(web, "web", "{mod, security, classify, http_tier, browser_tier, fetch, telemetry, data_uri, search, delegate}; web_fetch (SSRF guard, HTTP/2 Tier 1 -> headless Chrome CDP Tier 2, wall/shell classifier, structured redacted telemetry, pagination/headers/30-min cache), web_search (SearXNG), web_delegate sub-agent")
  Component(csv, "csv_db", "{mod, operations, query (evalexpr), schema}; add_rows, delete_rows, create_csv, list_csv, query; gated by prompt keywords")
  Component(jmap, "jmap", "{client, calendar, contacts, email, tests}; search/get/add/update/delete calendar/email/contact")
  Component(caldav, "caldav", "CalDAV calendar tools")
  Component(carddav, "carddav", "CardDAV contact tools")
  Component(weather, "weather", "Nominatim geocode + Open-Meteo forecast")
  Component(interaction, "interaction", "ask_questions (Safety::Mutating) via UserQuestionGate seam (ChannelQuestionGate / UnavailableQuestionGate / IcedQuestionGate)")
  Component(dtos, "dtos", "Shared tool data-transfer objects")

  Rel(reg, tctx, "passes to each Tool::execute")
  Rel(reg, fs, "registers")
  Rel(reg, yaml, "registers")
  Rel(reg, templates, "registers")
  Rel(reg, web, "registers")
  Rel(reg, csv, "registers (conditional)")
  Rel(reg, jmap, "registers")
  Rel(reg, caldav, "registers")
  Rel(reg, carddav, "registers")
  Rel(reg, weather, "registers (extra)")
  Rel(reg, interaction, "registers (Interaction group)")
  Rel(reg, mcp, "registers each MCP-discovered tool")
  Rel(tctx, fs, "app::vfs::resolve::resolve for read/write")
  Rel(tctx, interaction, "user_question_gate / cancel_flag")
```

```mermaid
C4Component
  title FastMD — Virtual File System (app/vfs/)

  Component(vp, "virtual_path", "VirtualPath, VirtualPathError{EmptyPath,TraversalDetected,InvalidFormat,LibraryNotFound,LibraryNotWritable}; parse/resolve/is_writable; rejects '..' traversal")
  Component(lib, "library", "ContentLibraryExt trait (display_label_for, contains_path, resolve, is_writable, root_path); library_display_label free function")
  Component(res, "resolve", "Pure resolve(vpath, allow_write, libraries) -> Result<Option<(PathBuf,bool)>, String>; resolve_writable helper for mutating tools")
  Component(tctx, "ToolContext (shim)", "resolve_virtual_path / resolve_writable forward to app::vfs::resolve::resolve")
  Component(cl, "ContentLibrary (data type)", "struct ContentLibrary{root_folder, name, kind, readonly, priority} — data shape owned by config/, behaviour owned by app::vfs")

  Rel(tctx, res, "calls resolve(allow_write, libraries) with self.config.content_libraries")
  Rel(res, vp, "VirtualPath::parse, resolve, is_writable")
  Rel(res, lib, "ContentLibraryExt::{is_writable, root_path, resolve} on matched library")
  Rel(lib, cl, "impl ContentLibraryExt for ContentLibrary")
```

Tool inventory (matches `Tools.md` + conditional tools):
- **Core Workspace (12):** `grep`, `read_tags`, `list_files_by_tag`,
  `list_files`, `read_file`, `read_lines`, `create_file`,
  `insert_lines`, `replace_text`, `read_yaml_header`,
  `write_yaml_header`, `get_template`.
- **Web Integration (3):** `web_fetch`, `web_search`, `web_delegate`.
- **JMAP Productivity (11):** `search_calendar`, `get_calendar`,
  `get_calendar_item`, `add_calendar_item`, `update_calendar_item`,
  `delete_calendar_item`, `search_email`, `get_email_by_id`, `send_email`,
  `search_contact`, `get_contact`, `add_contact`.
- **Interaction (1):** `ask_questions` (`InternalToolGroup::Interaction`, `Safety::Mutating`, executed sequentially via the `UserQuestionGate` seam and `CancelFlagExt`; `IcedQuestionGate` bridges onto `OverlayLayer::AskQuestions`).
- **Conditional / extra (6):** `add_rows`, `delete_rows`, `create_csv`,
  `list_csv`, `query` (CSV DB, prompt-keyword gated),
  `weather` (not in SPEC tool table).

> `tools/Spotify.md` is a **proposal** for 25+ `spotify_*` tools via OAuth2
> PKCE; not implemented.

## Component Diagram (Level 3) — Background Workers

`background/` hosts the crawler and long-running workers, coordinated by `background::Task`,
which owns the worker queues, event buses, and the `BackgroundEvent` broadcaster.

```mermaid
C4Component
  title FastMD — Background Workers

  Component(task, "Task", "Owns BackgroundEvent broadcaster, file/directory buses, worker queues, and watcher slot; starts indexing after ConfigArrived or timeout")
  Component(indexer, "Indexer", "Background crawler; publishes file and directory events")
  Component(filebus, "Bus<FileChanged>", "File additions, changes, and deletions")
  Component(dirbus, "Bus<DirectoryChanged>", "Directory additions and deletions")
  Component(bev, "BackgroundEvent", "Background results delivered to the UI through the async bridge")
  Component(tags, "TagManager", "Subscribes to FileChanged; four workers attempt YAML front-matter extraction")
  Component(watcher, "FileWatcher", "notify 8; recursive; auto-watch new dirs")
  Component(pdf, "PdfConverterWorker", "PdfConversionJob queue; pdf_converter_command")
  Component(vision, "ImageVisionWorker", "process_image: base64 data URL -> vision use_case model via unified LLMClient (OpenAiChatCompletions or ChatGptOAuth)")
  Component(router, "BusRouter", "PDF manager subscribes before scan; routes eligible PDFs; image routing is feature-gated")
  Component(bgmgr, "BackgroundLogs", "VecDeque ring buffer MAX_LOG_ENTRIES=10_000; filter/search/auto_scroll/show_background_logs; log persistence to logs/background-process.log; SharedBackgroundLogs = Arc<Mutex<...>>")
  Component(bgmodels, "models", "BackgroundLogEntry, LogCategory{Indexer,Watcher,PDF Converter,Image Vision,LLM Tools,Print,Batch} (7 variants)")

  Rel(task, indexer, "drives")
  Rel(task, tags, "spawns")
  Rel(task, filebus, "owns")
  Rel(task, dirbus, "owns")
  Rel(indexer, filebus, "publishes file discoveries")
  Rel(indexer, dirbus, "publishes directory discoveries")
  Rel(tags, filebus, "subscribes")
  Rel(tags, bev, "publishes tag results")
  Rel(task, watcher, "owns")
  Rel(watcher, filebus, "publishes file changes")
  Rel(watcher, dirbus, "publishes directory changes")
  Rel(task, pdf, "spawns")
  Rel(task, vision, "spawns")
  Rel(task, router, "wires")
  Rel(router, filebus, "subscribes")
  Rel(router, pdf, "queues eligible PDFs")
  Rel(bgmgr, bgmodels, "stores entries")
```

## Component Diagram (Level 3) — Messaging Architecture (`bus/`)

The `bus/` subsystem provides explicit, type-safe event transportation across thread
boundaries in `fastmd`. All cross-thread updates (file modifications, background indexing
progress, agent turn streaming, worker log entries, MCP authentication) flow through either
multi-producer/multi-consumer broadcast buses (`Bus<T>`) or domain-specific typed `mpsc` channels.

```mermaid
C4Component
  title FastMD — Messaging & Event Bus Subsystem

  Component(core, "Bus<T> / BusReader<T>", "Thread-safe MPMC broadcast channel backed by tokio::sync::broadcast (capacity 8192)")
  Component(fev, "FileChanged", "FileChanged{kind Added|Deleted|Changed, files[{path, file_name}]} on Bus<FileChanged> ([REQ-330..334]); FileEventProducer publishes file-only changes")
  Component(dev, "DirectoryChanged", "DirectoryChanged{path, kind Added|Deleted} on Bus<DirectoryChanged> ([REQ-320..322]); DirectoryEventProducer publishes directory-only changes")
  Component(bev, "BackgroundEvent & Sub-Enums", "Typed UI event wrapper: FsEvent, ProcessEvent, McpAuthEvent, LlmAuthEvent (AgentEvent removed — agent events now on Bus<AgentEvent>)")
  Component(cfg_bus, "ConfigArrived & config_bus", "Startup config broadcast; published synchronously by ui_iced::app::build_state (DEC-009); subscribers fall back to AppConfig::default() after CONFIG_ARRIVAL_TIMEOUT (10 s, defense-in-depth)")
  Component(router, "BusRouter", "Subscribes to Bus<FileChanged>; routes eligible .pdf and feature-gated image paths to worker queues")
  Component(tags, "TagManager", "Subscribes to Bus<FileChanged>; a four-thread pool attempts YAML extraction for Added/Changed paths")
  Component(task, "Task", "Owns BackgroundEvent broadcast sender, file_event_bus: Bus<FileChanged>, and dir_event_bus: Bus<DirectoryChanged>")
  Component(ui, "FastMdApp", "UI thread loop; receives Task BackgroundEvents through the iced subscription")

  Rel(fev, core, "uses Bus<FileChanged>")
  Rel(dev, core, "uses Bus<DirectoryChanged>")
  Rel(cfg_bus, core, "uses Bus<ConfigArrived>")
  Rel(router, core, "subscribes to Bus<FileChanged>")
  Rel(tags, core, "subscribes to Bus<FileChanged>")
  Rel(tags, bev, "sends FsEvent tag results")
  Rel(task, tags, "spawns tag workers")
  Rel(task, core, "owns both file and directory buses")
  Rel(ui, task, "receives BackgroundEvent through the async bridge")
  Rel(router, task, "forwards PDF/image paths to worker channels")
```

### Overview & Design Principles

1. **Explicit Thread Communication**: Shared mutable state across thread boundaries is strictly avoided. Subsystems communicate exclusively via event channels.
2. **MPMC Broadcast vs MPSC Channels**:
   - **Multi-Producer Multi-Consumer (`Bus<T>`)**: Used when multiple consumers must independently observe the same event (for example, `FileChanged` is observed by the workspace projection, PDF-backing tracker, `BusRouter`, and vector search; `DirectoryChanged` is observed by the workspace projection).
   - **Multi-Producer Single-Consumer (`mpsc::channel`)**: Used when events target a single recipient (e.g., PDF/image worker queues or `AgentPrompt`). `BackgroundEvent` instead uses its own Tokio broadcast channel before the iced bridge forwards it to the UI.
3. **Non-Blocking UI Integration**: `BusReader` provides non-blocking `try_recv()` and `recv_timeout()` methods wrapped in a `Mutex`. In the iced build the UI never polls them directly: `ui_iced::subscription` turns every bus into an `iced::Subscription<Message>`, so background notifications arrive as messages on the Elm loop and the update/view path never blocks on I/O ([FMD-065]).

### Message Types & Payloads

- **`FileChanged`** (`bus/events/file.rs`, `Bus<FileChanged>`, [REQ-330..334]): one event-level `Kind` (`FileChangedKind::{Added, Deleted, Changed}`) describes the whole `[Files]` list ([REQ-331]); every entry (`FileEntry`) carries a fully qualified `path` ([REQ-333]) and its materialized `file_name` ([REQ-334]). A rename publishes `[Deleted]` then `[Added]` ([REQ-404]). `FileEventProducer` only publishes this file payload.
- **`DirectoryChanged`** (`bus/events/directory.rs`, `Bus<DirectoryChanged>`, [REQ-320..322]): one directory per event — fully qualified `path` ([REQ-321]) and `kind` (`DirectoryChangedKind::{Added, Deleted}`, [REQ-322]). A directory rename publishes `[Deleted]` then `[Added]` ([REQ-404]). `DirectoryEventProducer` only publishes this directory payload.
- **Producers:** `Indexer::scan_libraries` publishes file additions and directory additions as it enumerates entries ([REQ-320]/[REQ-330]); `FileWatcher` publishes file changes and directory lifecycle changes on their distinct buses ([REQ-402]); filesystem commands and agent tools publish file changes through the file producer.
- **`BackgroundEvent`** (`bus/events/typed.rs`): Top-level enum carrying domain-specific asynchronous updates to the UI loop:
  - **`FsEvent`**: `FileParsed { path, tags }`, `DirParsed { path }`, `FileModified { path, tags }`, `FileDeleted { path }`, `Finished`, `FinishedWithoutWatcher`. `DirParsed` has no current crawler producer; directory lifecycle is carried by `Bus<DirectoryChanged>`, while the legacy typed variant and handler remain for compatibility/tests.
  - **`ProcessEvent`**: `LogEntry(BackgroundLogEntry)`, `FileLoaded { path, content }`.
  - **`McpAuthEvent`**: `Completed { server_name, error }`.
  - **`LlmAuthEvent`**: `Completed { provider, error }` (paired with `UserCommand::StartLlmOAuth` / `SignOutLlmOAuth` for non-blocking ChatGPT OAuth sign-in and sign-out).
- **`AgentEvent`** (`agent/events.rs`): Agent→UI `Bus<AgentEvent>` broadcast (tokio, capacity 8192). 11 session-tagged variants: `SessionStarted`, `SessionFinished{history}`, `Status(status: AgentStatus)`, `Thinking`, `ContentDelta`, `ToolCallStarted{id,name,args}`, `ToolResult{id,name,result}`, `ToolSideEffect`, `DebugEntry`, `TokenUsage`, `Failed`. Every variant carries `session_id: Uuid`.
- **`AgentPrompt`** (`agent/events.rs`): UI→agent mpsc input carrying `session_id`, `text`, `active_file/dir`, `selected_files`, `cancel_flag: Arc<AtomicBool>`. The long-lived driver thread blocks on `recv()`.
- **`ConfigArrived`** (`bus/events/config.rs`): Published once at startup carrying `config: AppConfig`. Enables lazy component initialization and prevents race conditions during startup. In the iced build the publish is synchronous inside `ui_iced::app::build_state` (after `BusReceivers::new`), so every subscriber is already live when the event is sent; a 10 s `CONFIG_ARRIVAL_TIMEOUT` fallback covers a delayed or missed publish.
- **`TokenUsageInfo`** (`bus/events/messages.rs`): Detailed LLM token consumption metrics (`prompt_tokens`, `completion_tokens`, `total_tokens`, `cached_tokens`, `reasoning_tokens`).

### Event Routing & Dispatch

1. **`BusRouter` (`bus/router/bus_router.rs`)**:
   - Subscribes to `Bus<FileChanged>` only; directory lifecycle events do not enter the conversion router.
   - Filters for `[FileChanged][Added]` and `[FileChanged][Changed]` events.
   - The production PDF route subscribes before the initial crawler publishes; it filters `.pdf` Added/Changed entries, checks the corresponding `.md` timestamp, and only queues conversion when a converter is configured.
   - With `image-library`, the post-scan image route filters image extensions and forwards paths to `ImageVisionWorker`.
2. **`TagManager` (`background/tag_manager.rs`)**:
   - Subscribes to `Bus<FileChanged>` before the initial scan, ignores deletions, and queues every Added/Changed path for four background YAML-front-matter readers ([REQ-422]).
   - Workers return `FsEvent::FileParsed` / `FsEvent::FileModified` via `BackgroundEvent`; the UI reducer applies tag state, while `AppOrchestrator::is_workspace_file` keeps hidden formats such as PDFs out of the visible workspace ([REQ-451], [FMD-069]).
3. **UI Inbound Bridge (`ui_iced/subscription.rs` + `ui_iced/update/inbound.rs`)**:
    - The bus→`Subscription` bridge owns one `SharedReceiver<T>` stream (hashed by `Arc` address so clones share identity) per bus (`Bus<ConfigArrived>`, `Bus<FileChanged>`, `Bus<DirectoryChanged>`, `Bus<AgentEvent>`) and one directly over `Task.rx_background` (`tokio::sync::broadcast::Receiver<BackgroundEvent>`, capacity `BACKGROUND_EVENT_CAPACITY = 8192`). Each stream maps its payload to `Message::Inbound(InboundMessage::…)` through the pure `bus_event_to_message` mapper. They are merged with `Subscription::batch` alongside the winit **window lane** (`iced::window::close_requests` / `resize_events`, mapped by the pure `close_request_to_message` / `resize_event_to_message` helpers onto `Message::Window`). With `exit_on_close_request: false` the close lane is the only path to the DEC-006 save-and-close reduction and the resize lane keeps `AppState::viewport` in step with real resizes.
   - A `Lagged(n)` error on any bus is not a disconnect: the stream logs the count and forwards `InboundMessage::EventsDropped { source, count }` so the reducer can surface the loss and re-synchronise on the next valid event ([FMD-067], [FMD-072]).
   - `reduce_inbound` in `ui_iced/update/inbound.rs` applies `FileChanged` and `DirectoryChanged` messages to the orchestrator's `Workspace` projection (single inbound path — no duplicate bus readers), applies deduplicated `AgentEvent` batches directly through `apply_agent_event(s)`, routes `Background` through `handle_fs_event` / `handle_process_event` / `handle_mcp_auth_event` / `handle_llm_auth_event`, and applies the config projection for `ConfigArrived`. The subscription bridge is the live inbound path in the iced build ([FMD-065]).
   - UI widget state lives in `AgentPanelState` (`ui/agent/panel_state.rs`) plus the reducer-held `OverlayState` / `ViewModels` (`ui_iced/app/`): `show_results`, `show_debug_window`, `debug_search_text`, `debug_auto_scroll`, `command_input`, `scroll_to_id`, `active_session_id`.

### Messaging Actors & Recipients Summary

| Channel / Bus | Transport Primitive | Payload Type | Producers (Actors) | Consumers (Recipients) |
|---|---|---|---|---|
| `Bus<FileChanged>` | `tokio::sync::broadcast` (8192 cap) via `Bus<T>` | `FileChanged` | `FileWatcher`, `Indexer`, filesystem commands, agent/tool file operations | `Workspace` / `AppOrchestrator`, PDF-backing tracker, `TagManager`, `BusRouter`, vector search |
| `Bus<DirectoryChanged>` | `tokio::sync::broadcast` (8192 cap) via `Bus<T>` | `DirectoryChanged` | `FileWatcher`, `Indexer`, directory commands | `Workspace` / `AppOrchestrator` |
| `BackgroundEvent` | `tokio::sync::broadcast` (8192 cap, `SharedReceiver`) | `BackgroundEvent` (`Fs`, `Process`, `McpAuth`, `LlmAuth`) | `TagManager` workers, Indexer, `PdfConverterWorker`, `ImageVisionWorker`, MCP Auth Flow, LLM OAuth Flow | `FastMdApp` (UI thread loop via `subscription::SharedReceiver`) |
| `Bus<ConfigArrived>` | `tokio::sync::broadcast` (8192 cap) via `Bus<T>` | `ConfigArrived` | `ui_iced::app::build_state` (synchronous, DEC-009) | background `Task` thread, MCP config subscriber, subscription bridge → UI reducer |
| `Bus<AgentEvent>` | `tokio::sync::broadcast` (8192 cap) via `Bus<T>` | `AgentEvent` (11 variants) | Agent driver thread (`run_agent`) | `FastMdApp` (UI frame drain → `AgentTranscript` + `AgentSessionManager`) |
| `AgentPrompt` | `std::sync::mpsc::channel` | `AgentPrompt { session_id, text, cancel_flag, ... }` | `AgentSessionManager::submit_prompt` (UI → agent) | Agent driver thread (`recv()` loop) |
| `PendingQuestions` / `AskQuestionsOutcome` | `futures::channel::mpsc::unbounded` + one-shot `std::sync::mpsc::sync_channel(1)` | `PendingQuestions` / `AskQuestionsOutcome` | `IcedQuestionGate` (agent tool thread) ↔ `AskQuestionsDialogState` (UI reducer) | `ui_iced::subscription` `questions` lane → `OverlayLayer::AskQuestions` modal |
| PDF Worker Queue | `std::sync::mpsc::channel` | `PathBuf` | `BusRouter` (for `.pdf` files) | `PdfConverterWorker` |
| Image Vision Queue | `std::sync::mpsc::channel` | `PathBuf` | `BusRouter` (for image files) | `ImageVisionWorker` |
| Agent Cancel | `std::sync::atomic::AtomicBool` | `bool` | `AgentSessionManager` (UI Stop button) | `run_agent_inner` turn loop |

## Component Diagram (Level 3) — Supporting Modules

Cross-cutting modules that the UI, Agent, Tools and Background all depend on.

```mermaid
C4Component
  title FastMD — Supporting Modules

  Component(cfg, "config", "AppConfig, LlmConfig{model,backend:LlmBackendKind,api_url,api_key,oauth_client_id,cost,use_case}, JmapClient, CalDavClient, CardDavClient, content_libraries: Vec<ContentLibrary>; load_config, get_config_path; Debug redacts secrets; config_bus / ConfigArrived (tokio broadcast) published synchronously by ui_iced::app::build_state to fan the loaded config out to the background Task thread and the MCP config subscriber on startup. VFS types re-exported from app::vfs for backwards compat.")
  Component(ev, "file_events", "Bus<FileChanged> (tokio::sync::broadcast, BUS_CAPACITY=8192); FileChanged and FileEventProducer; file-only payload")
  Component(dev, "directory_events", "Bus<DirectoryChanged> (tokio::sync::broadcast, BUS_CAPACITY=8192); DirectoryChanged and DirectoryEventProducer; directory-only payload")
  Component(ws, "watcher/workspace", "Workspace{file_reader, dir_reader, all_files, all_files_set, all_dirs, all_dirs_set, indexing_finished, indexing_finished_handled}; unified file/directory projection")
  Component(tm, "tag_manager", "TagManager{file_tags:BTreeMap<PathBuf,Vec<String>>, all_tags:BTreeSet<String>, prompt_paths:BTreeSet<PathBuf>, selected_tag}")
  Component(msg, "messages", "TokenUsageInfo{prompt_tokens,completion_tokens,total_tokens,cached_tokens,reasoning_tokens}")
  Component(doc, "document", "DocumentContent{front_matter: Option<String>, body: String}; parse via utils::markdown::parse_front_matter")
  Component(ed, "editor", "Inline editor; EditorColors inverted white-on-black; validation via pulldown-cmark; undo/redo >=100; clipboard; cursor nav; save combines body + original front-matter")
  Component(print, "print", "PrintJob{markdown_path, markdown_content, title}; markdown->HTML via pulldown-cmark; execute_print_blocking")
  Component(browser, "browser", "Playwright async: browser_navigate, browser_get_page_state, click, type, screenshot")
  Component(batch, "batch", "{coordinator, discoverer, executor, file_matcher, prompts, types}; batch prompt processing; concurrency 1-8; File vs Directory modes; dialog UI in ui_iced/batch_dialog.rs")
  Component(utils, "utils", "markdown (parse_front_matter), path, tags (extract_tags_from_file)")
  Component(err, "error", "AgentError")

  Rel(cfg, ev, "ContentLibrary data flows into file events")
  Rel(ev, ws, "feeds file projection")
  Rel(dev, ws, "feeds directory projection")
  Rel(ws, tm, "workspace file changes inform tags")
  Rel(msg, ev, "background messages")
```

## External Container — `hoarfrost` (crates.io dependency)

`hoarfrost` is the widget-library framework `fastmd` renders through. It is
**not a crate in this workspace**: it is an external library dependency published
to crates.io from <https://github.com/MartinKuhne/hoarfrost> and declared in the
root `Cargo.toml` as

```toml
hoarfrost = { version = "0.14.2", features = [ "badge", "button", "combo-box", … ] }
```

Versions track iced's, so `0.14.2` sits beside `iced = "0.14.0"` (the same
framework lineage the old in-tree crate called `0.2.0`). Bumping the framework
means editing that requirement (`cargo update -p hoarfrost` moves within it),
and `cargo nextest run --workspace` here does not run the framework's tests,
because they are not part of this workspace; the framework's own CI is the only
place its suite runs.

Its sources are no longer directories in this repo, so they get no component
diagram here: every diagram node in this document maps to a real directory or
module under `src/app/`. What follows is the container-level contract — what the
dependency provides, what it deliberately does not own, and where the seams
between the two repositories still leak. File citations below without a repo
prefix (`surface/modal.rs:926`, `surface/menu/cascade.rs:1083`) are paths
**inside the upstream crate**, not in this repo.

**Specification.** `hoarfrost` implements the widget-library specification
[`src/hoarfrost/spec.md`](https://github.com/MartinKuhne/hoarfrost/blob/main/src/hoarfrost/spec.md)
in <https://github.com/MartinKuhne/hoarfrost> — co-located with the crate it
governs since commit `edbe04a` (previously `doc/planning/ui-framework.md`) —
whose requirement IDs are `UIF-*`. Those IDs are cited throughout `src/app` and
are owned upstream; this repo no longer carries a copy of the spec.

**Build shape.** Package `hoarfrost`, library name `hoarfrost`, iced 0.14 with
the same renderer features `fastmd` uses plus `advanced` — the only way a custom
widget can reach `iced_core`'s widget-author surface. The library root is
`mod.rs`, not `src/lib.rs`, so the gallery binary is declared explicitly in its
`Cargo.toml`. Every widget module is behind a cargo feature and the crate
declares `default = []`, so a consumer that does not name features compiles zero
widgets; `fastmd` names the widgets it imports rather than taking `all`, and the
modules its own gate drives — `token`, `token_lint`, `geometry` — are
deliberately ungated. The headless test harness (`test_helpers`) is requested
through `[dev-dependencies]` so it stays out of the shipped binary.

**Consumption status (INT-8).** `fastmd` depends on this crate and reads far more
than its tokens: the design-token set (`token::{space, size, shape, typography,
color, contrast}`), the atoms (`widget::button_widget`, `text_input`,
`combo_box`, `badge`, `toggle`, `progress`, `hyperlink`), the composites
(`composite::list_tile`, `form_field`, `tree_row`), the menu engine
(`surface::menu`), modal frames (`surface::modal`), movable hosts
(`surface::movable`), the z-order band model (`surface::zorder`), the focus model
(`focus`, `bridge`) and the geometry solvers (`geometry`) are all live in the
shipped application. The framework's `token_lint` scanner is also what this
repo's own gate runs: `ui_iced::token_lint_gate` drives its `scan_tree` over
`src/app/ui_iced` under an app-supplied `Scope`, and `token_guard_tests` reuses
its `redact_comments_and_strings` / `source_files` helpers. What the crate's own
ledger says is and is not satisfied lives upstream in
[`spec_coverage.rs`](https://github.com/MartinKuhne/hoarfrost/blob/main/src/hoarfrost/spec_coverage.rs);
what the *integration* does and does not take is recorded below, because the
ledger describes the framework and nothing in it describes the host.

**Ownership contract.** No `fastmd` type appears anywhere in `hoarfrost`'s API,
so the dependency points strictly one way — the framework has no knowledge of
this application. The lifecycle split is binding: the framework supplies sizing,
frame and semantics, `OverlayState` owns open / close / dismiss (see *The
integration contract (INT-3 .. INT-8)*). The six FastMD document/log content
tokens stay app-owned literals under decision **D-2**, and what the app still
owns after **D-8** is listed under *What it deliberately does not own*.

### The contract it exposes

* **Tokens, not colours or numbers.** Every visual property a widget paints
  is read from `token::*`; the set is closed and nothing outside `token/`
  declares a visual literal.
* **Pure resolution before paint.** Style resolvers, geometry solvers and
  state machines are functions over values, so every spec matrix and every
  boundary rule is checkable without a window, a renderer or a GPU.
* **A focus model the host can drive.** `focus::FocusState` decides which
  id holds focus; `bridge::tab_operation` / `focus_operation` push that
  answer into iced. A host owns traversal by registering groups and
  pushing traps.
* **A layered-window model as data.** `ZBand::backdrop`, `pointer_rule`,
  `key_disposition` and `escape_rank` are queries, so a host never
  re-derives the spec's §5 table by hand.
* **Injected persistence.** `movable::GeometryStorage` (with `Noop` and
  `Memory` implementations) is the only persistence seam; the crate never
  touches a storage location itself (RUST-024).

### The integration contract (INT-3 .. INT-8)

The whole INT series converged on one division of labour. It is a binding
contract, not a style preference, and it is the rule the next contributor
must not violate: **the framework supplies sizing, frame and semantics;
`OverlayState` owns open / close / dismiss.**

* **Framework supplies** — card geometry and its limits
  (`modal::ModalSizing`, `CONTENT_HEIGHT_MAX`), the frame chrome
  (`ModalFrame`), title-bar and resize-handle rectangles
  (`movable::MovableHost`), menu card placement and flips
  (`geometry::anchor`), the band and escape *rank* a surface belongs to
  (`surface::zorder`), and the semantics of *why* a surface closed
  (`modal::DismissCause`).
* **`OverlayState` owns** — whether a surface is open, the transition in
  and out of it, and the `SurfaceRegistry` index that fixes the order in
  which surfaces unwind.

**Why the host wrappers are not adopted.** `ModalHost::open`
(`surface/modal.rs:926`) and `InputDialogHost::open`
(`surface/input_dialog.rs:1142`) each **self-register** their surface
into a `SurfaceRegistry` *and* push a focus trap on the way in. That
makes them a second writer to the same index
`OverlayState::sync_surfaces` maintains from the authoritative
window-state fields, and a trap the app's reducer cannot pop without
racing the framework. Adopting either would let the registry report a
surface open that `AppState` had already closed, or leave a trap pushed
after the card was gone. Every increment therefore took the frame and
left the host: `ModalFrame` + `ModalSizing` yes, `ModalHost` no.

`MovableHost` is the milder case and **is** adopted. It self-registers
its control roster but pushes **no** focus trap, and `sync_surfaces`
re-registers the same live rectangle from the authoritative field on the
way past, so the two writers converge instead of colliding.

### `SurfaceRegistry` is a derived index

`OverlayState::surfaces` mirrors the reducer-held window-state fields
(`batch`, `about`, `tools`, `debug`, `dialog`, `editor`, `context_menu`,
`hamburger_open`) into the framework's band model: open field →
`register`, closed field → `unregister`. Nothing reads the registry to
decide what to draw, and nothing sets a field from a registry answer. The
registry contributes exactly one thing the fields cannot: the **order**
in which surfaces unwind, consulted only by
`OverlayState::close_topmost`.

**Registration is not closability.** The docked Logs panel is registered
so it participates in z-order and in the escape walk, but the
`SURFACE_ID_LOGS` arm of `ClosableSurfaces::unwind` answers
`UnwindAnswer::Declined(DeclineReason::CannotUnwind)`. `Esc` must never
close the docked log viewer. Two tests pin that
(`app_tests.rs::test_close_topmost_never_closes_the_docked_logs_panel`,
`update_tests.rs::test_escape_pressed_does_not_close_the_docked_logs_panel`)
so a future "everything registered is closable" refactor fails against
them rather than inheriting a flag.

Registration order is the overlay host's own draw order — bottom-first
within each band — so the card actually painted on top is the one that
unwinds first, with no depth parameter anywhere. The two menu surfaces are
registered with their **solved card rectangles** so `route_pointer`
answers `PointerTarget::Surface` inside a menu card; the remaining
surfaces are still registered regionless, which per
`SurfaceRegistry`'s contract means they stack and take part in `Escape`
but are never pointer-hit.

### Known integration gaps

Recorded because each is a place where the description above is smoother than
the code:

1. **`UIF-MOD-001`'s focus trap is not wired app-wide.** Only `Escape`
   reaches the app (`ui_iced/subscription.rs:442`); iced's router owns
   `Tab`, and the app never calls `bridge::tab_task`. The only trap
   actually pushed in the running application is the menu's own
   (`surface/menu/cascade.rs:1083`), scoped to the open hamburger cards.
   "Focus model adopted" must not be read as "focus trapped".
2. **`tree_row` and the tab strip are resolver-only.**
   `composite::tree_row` produces `Layer` rectangles and fill-lock
   decisions, never an `Element` — the gallery's canvas renderer is the
   only code that paints its layers. The app's tree and tab strip consume
   its *geometry* and *colour rules* while still drawing themselves.
3. **`composite::search_input` does not exist.** The left panel now uses
   the controlled `hoarfrost` `TextInput` atom for its query field so Enter
   can submit the live value; the surrounding magnifier/clear row remains
   app-owned because the framework has no search-input composite.
4. **`ValidationRule::Name` accepts `..`.** `check_basename`
   (`surface/input_dialog.rs:464`) rejects an empty value, leading or
   trailing space, and the eight Windows-illegal characters — but `.` is
   not an illegal character, so `..` passes the framework validator
   cleanly. The app is not exposed only because
   `crate::utils::path::is_safe_basename` separately rejects
   `Component::ParentDir`. A host trusting the framework validator alone
   would accept a traversal name.
5. **The thinking-block header uses `hoarfrost::widget::button_widget::Button`.**
   Earlier versions stayed on stock iced `button` because `Button` lacked a
   `.width()` builder; `ui_iced/agent/transcript.rs::thinking_block` now uses
   `hoarfrost::widget::button_widget::Button` (`ButtonVariant` +
   `HEIGHT_COMPACT` / `icon_only`).
6. **The token gate proves provenance, not legality.** `token_lint`, and
   the app-side `ui_iced::token_lint_gate` that reuses it over all of
   `ui_iced/`, proves a constant *reads a token* — not that the value is
   a legal size. `token_guard_tests` checks legality for the converted
   surfaces; nothing yet checks it for the ones still to be converted.
7. **`SPACING` is not a visual-name marker.** `VISUAL_NAME_MARKERS`
   carries `GAP` but not `SPACING`, so constants like
   `agent_debug::CONTROL_SPACING = 6.0` and `CHEVRON_SPACING = 6.0` are
   invisible to Rule B. Widening the marker list would surface more
   off-grid values across both trees; that is a deliberate follow-on
   decision, not something the gate quietly hides.

### What it deliberately does not own (decision D-2, revised by D-8 and D-9)

Framework layer only. Following D-8 (row/cell rendering) and D-9 (composite binding, split
dividers, tab strip, tree search footer, and microcopy gate absorption), all presentation
and layout contracts are framework-owned. The remaining app-owned responsibilities that stay
with `fastmd` are live OS window handles, actual config file persistence, and backend
business domain logic.

### Three decisions a future integrator has to know

1. **Escape rank is not band rank (ledger gap G-13).** §4.1 unwinds menus
   before dialogs while §5 elevates Modal (band 3) above Menu (band 2).
   Both are correct: they answer *"what is the user unwinding"* and *"what
   is painted in front"*. `escape_rank` is `Menu(3) > Modal(2) >
   UtilityOverlay(1) > Workspace(0)`, independent of band rank, so a menu
   opened from inside a dialog sits under that dialog's scrim in z but
   closes on the first `Escape`. **The topmost-painted surface is not the
   first to receive keys** — a host must not assume otherwise.
2. **The focus bridge runs one way: model → router, never the reverse.**
   The router holds a flat positional list and is structurally incapable
   of groups, nested traps or ordinal stability across a rebuild, and any
   widget that registered itself would become a source of truth about
   focus that could move a host against its own trap. Focus read-back
   exists only in the `#[cfg(test)]` harness so production code cannot
   reach it by accident.
3. **Stock iced widgets are not keyboard-reachable in this framework
   (decision D-7, from gap G-10).** Across `iced_widget` 0.14 only
   `text_input` and `text_editor` implement `operation::Focusable`, there
   is no automatic `Tab` traversal and no widget-level focus event. Every
   control that must be keyboard-reachable here is a custom widget built on
   `widget::focusable::Focusable`. Dropping a stock `button` into one of
   these surfaces silently breaks `UIF-PRIN-005`.

### Coverage ledger

Upstream's `spec_coverage.rs` classifies all 92 numbered `UIF-*` ids
(`EXPECTED_SPEC_ID_COUNT`): **89 Implemented, 3 Partial (`UIF-WIN-001`,
`UIF-PANE-002`, `UIF-PANE-003`), 0 NotOwned** —
the 3 `Partial` items track host window lifecycle and multi-pane container composition
while the framework provides pure clamped solvers and split primitives; zero items remain
`NotOwned` following the D-9 framework boundary absorption. The sidecar
test reads the spec at `CARGO_MANIFEST_DIR/spec.md` — upstream's manifest
directory, because the spec has been co-located with the crate it governs since
`edbe04a` — and asserts the two
sets agree in both directions, so adding an id to the spec without
classifying it fails **upstream's** build, not this repo's: `cargo nextest run
--workspace` here does not execute it. The authoritative counts live in
`spec_coverage.rs`, not in this prose. The literal half of `UIF-VER-001`
is automated since INT-8: `token_lint.rs` scans source text for colour
constructors outside `token/color.rs` and for visually-named `pub const
f32`s that read a bare number, and the same scanner runs over
`src/app/ui_iced` through `ui_iced::token_lint_gate` — and that gate **does**
run in this repo's suite, which makes it the one place the framework's lint
engine is still exercised here. What that gate
still cannot see is recorded in its own module doc: inline literals,
non-`pub` constants, indirection, and value legality — `token_guard_tests`
checks legality for the converted surfaces only.

## Test Surface

- **Integration tests** (`tests/`): the CommonMark spec conformance suite
  (`commonmark_spec_test.rs`) and the iced visual-test harness
  (`iced_visual_harness.rs`).
- **Inline `#[cfg(test)]` sidecar modules:** `agent/agent_impl_tests.rs`,
  `tools/jmap/tests.rs`, `bus/core.rs`, `bus/events/file.rs`, `bus/events/typed.rs`, `bus/config.rs`, `bus/router/bus_router.rs`.
- **UI tests — four tiers** (see `doc/distill/iced.md`):
  1. **Pure model** — the per-module `src/app/ui_iced/**/_tests.rs` sidecars
     (55 files): view-model snapshots, message mappers, geometry solvers,
     reducers. No widget tree, no runtime.
  2. **Headless interaction** — `src/app/ui_iced/interaction_tests.rs`,
     driving the real `view` + real `update` through `iced_test::Simulator`
     and asserting the emitted `Message`s.
  3. **Screenshot baselines** — `tests/iced_visual/baselines/` (sha256 of
     the rendered frame), recorded and compared via the harness.
  4. **Recorded session replay** — `tests/iced_visual/ice/*.ice` replayed by
     `iced_test::run`.
  Tiers 3 and 4 are harness-complete but their artifacts await a human
  recording pass. Dev-deps also include `iced_test 0.14`, `proptest`,
  `filetime`, `tempfile`, `tokio` and `wiremock`.
