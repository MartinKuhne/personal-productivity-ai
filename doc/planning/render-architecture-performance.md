# Render Architecture and Performance Deep Dive

**Status:** Implemented on branch `render_architecture_performance` (PR pending user submission)
**Date:** 2026-12-26
**Baseline commit:** `d98f421` (`main`)
**Implementation head:** `8707259` (`render_architecture_performance`, 126 files changed, +15,301 / −6,715 lines)
**Spec impact:** None — zero `SPEC.md` files modified (`[RUST-043]`).

> **Traceability note:** This planning/design record preserves the four-domain swarm audit findings alongside the exact commits, live source paths, benchmark measurements, and deferred follow-ups delivered on `render_architecture_performance`. Aspirational and deferred work is isolated in [Section 5](#5-deferred--aspirational-follow-up-work). Pre-refactor filenames that were split or deleted (`src/app/ui_iced/app.rs`, `src/app/ui_iced/update.rs`, `benches/commonmark_bisect.rs`) are cited in backticks rather than linked.

---

## 1. Executive Summary & Multiplicative Frame-Cost Diagnosis

Prior to `8707259`, FastMD's `iced 0.14.0` / `hoarfrost 0.14.2` / `cosmic-text 0.15.0` rendering stack suffered from **four compounding multipliers** across the Elm loop, panels, markdown renderer, and high-frequency viewers:

1. **3× middle-band `PaneGrid` build** — `layout::middle_band` eagerly invoked `left()`, `center()`, and `right()` by value inside the `PaneGrid::new` callback, constructing and discarding two-thirds of the three-pane widget tree on every `view()` call.
2. **60–1000 Hz idle pointer storm** — Wrapping the full window in `mouse_area(bands).on_move(CursorMoved)` emitted a `Message` on every pixel of pointer motion. Even when `update()` returned `Task::none()` early, `iced_winit` still executed `subscription()`, `view()`, `UserInterface::build()` (`Tree::diff` + layout), and `request_redraw()`. Combined with #1, moving the mouse 1 pixel rebuilt all 3 panes 3 times.
3. **3× keystroke amplification** — `modifiers_to_message` emitted `OverlayMessage::ModifiersChanged { shift }` on every `KeyPressed` and `KeyReleased` even when `shift` did not change, triggering 3 full `update()` → `rebuild_view_models()` → 3× `view()` cycles per character typed.
4. **Monolithic `rebuild_view_models()` + unvirtualized lists** — Every non-`CursorMoved` message rebuilt all 13 view-models unconditionally (including closed dialogs, `O(R)` `RwLock` loops, deep transcript AST clones, eager JSON pretty-printing of collapsed debug rows, and full markdown re-parses when Find was open), and `view()` materialized every row/block across the directory tree, markdown document, agent transcript, 10k-row logs table, and unbounded agent debug list.

### Before (`d98f421`)

```text
1 mouse pixel ──► CursorMoved ──► view() ──► 3× (Left tree + Center doc + Right agent) + Tree::diff + redraw
1 keystroke   ──► Edit + KeyPressed(Mod) + KeyReleased(Mod)
                  └──► 3× rebuild_view_models() (all 13 models) + 9× pane builds + full doc/editor work
```

### After (`8707259`)

```text
1 mouse pixel ──► CursorTracker (AtomicU64 CursorSlot) ──► 0 Elm messages, 0 view(), 0 redraws
1 keystroke   ──► Edit (validate_markdown_live + EditDelta) ──► 1× DirtyModels flush ──► 1× matching pane build
                  (ModifiersChanged fires only on actual modifier edge or window::Event::Unfocused)
Open lists    ──► VirtualMetrics / BlockHeightIndex windowing (tree, search, move, logs, debug, large docs)
Doc changes   ──► Arc<Document> (revision: u64) ──► 3-layer DocumentRenderCache (parse/measure | FTWA | highlights)
```

---

## 2. Render Architecture Map

| Layer | Crate / Module | Role |
| --- | --- | --- |
| Windowing / OS events | `winit 0.30.13` | Window lifecycle, input events, DPI reports, close requests |
| GPU renderer | `wgpu 27.0.1` | Hardware-accelerated primary renderer (`wgpu` feature) |
| Software renderer | `tiny-skia 0.11.4` | CPU fallback renderer (`tiny-skia` feature) |
| Text shaping | `cosmic-text 0.15.0` | Font resolution, glyph shaping, hit-testing; isolated 1-face DB in `FiraSansShaper` |
| UI framework | `iced 0.14.0` / `iced_widget 0.14.2` | Reactive Elm loop on default `futures` `thread-pool` (`iced/tokio` not yet enabled) |
| Design system | `hoarfrost 0.14.2` | External crates.io dependency: tokens, menus, modal frames, movable hosts, `VirtualMetrics` |
| Global allocator | `mimalloc 0.1` | Installed in [main.rs](../../src/app/main.rs) |
| Async timer | [timer.rs](../../src/app/ui_iced/timer.rs) | Shared lazily spawned single-thread min-heap (`Condvar::wait_timeout`) for `menu_aim` and tooltips |

**Runtime & subsystem boundaries (see [ARCHITECTURE_C4.md](../technical-context/ARCHITECTURE_C4.md) and [RUST.md](../technical-context/RUST.md)):**

- **State & view-models:** `AppState` ([app/state.rs](../../src/app/ui_iced/app/state.rs)) wraps framework-free `FastMdApp` (`src/app/ui/`), `pane_grid::State`, `OverlayState` ([app/overlay_state.rs](../../src/app/ui_iced/app/overlay_state.rs)), `DirtyModels`, `TagFilteredTreeCache`, `DocumentRenderCache`, `FindMatchCache`, `BackgroundLogsCache`, `AgentTranscriptCache`, and `ViewModels` ([app/view_models.rs](../../src/app/ui_iced/app/view_models.rs)).
- **Bus ↔ UI bridge:** Background workers and `fastmd-agent` run on Tokio; `iced` currently runs on its default `thread-pool` executor (`iced/tokio` not yet enabled). They meet in [subscription.rs](../../src/app/ui_iced/subscription.rs) via `coalesced_bus_lane` over `SharedReceiver<T>` (capacity 8,192 for `Bus<T>` and `BackgroundEvent`), surfacing `RecvError::Lagged(n)` as `InboundMessage::EventsDropped`.
- **Window layout:** [view.rs](../../src/app/ui_iced/view.rs) mounts a root `Stack` with `base_bands` (wrapped in `CursorTracker`: top toolbar + middle `PaneGrid` with Left tree | Center tabbed markdown | Right agent dialog) at index `0`, followed by fixed positional overlay slots (`empty_slot()` when closed), Band-1 movables ordered by `SurfaceRegistry` (`band1_order`), transient menus, capture layer, and pure `tooltip_layer` at the tail.

---

## 3. Findings & Traceability Matrix

### 3.1 P0 — Critical Bottlenecks

| ID | Finding & Baseline Root Cause (`d98f421`) | Req / Rule | Wave / Commit | Live Implementation | Status |
| --- | --- | --- | --- | --- | --- |
| **P0-1** | **3× eager pane build in `PaneGrid`**: `pane_body(kind, left(), center(), right())` evaluated all 3 closures on every pane callback, discarding 2/3 of the widget tree on every `view()`. | Perf | W1 `f218923` | [layout.rs](../../src/app/ui_iced/layout.rs), [layout_tests.rs](../../src/app/ui_iced/layout_tests.rs) | Implemented |
| **P0-2** | **Full-window `CursorMoved` & idle movable `.on_move` storms**: root `mouse_area.on_move(CursorMoved)` and movable title/grip `.on_move` woke `view()`, `Tree::diff`, layout, and redraw on every pixel of idle pointer movement (60–1000 Hz). | `[FMD-060]`, `[FMD-061]` | W2A `c1dcae9`, W2B `fc692e9` | [pointer_area.rs](../../src/app/ui_iced/pointer_area.rs), [movable_shell.rs](../../src/app/ui_iced/movable_shell.rs), [view.rs](../../src/app/ui_iced/view.rs) | Implemented |
| **P0-3** | **Monolithic `rebuild_view_models()` (zero dirty tracking)**: every non-`CursorMoved` message rebuilt all 13 view-models, reflowed `LICENSE`, cloned 61 `Attribution`s, cloned closed `Batch`/`Options` defaults, cloned skills 3×, locked `pdf_backing_tracker.read()` `O(R)` times, locked `background_manager` twice while closed, and deep-cloned `Vec<TranscriptTurn>`. | Perf | W2A `c1dcae9`, W2B `fc692e9` | [app/state.rs](../../src/app/ui_iced/app/state.rs), [app/view_models.rs](../../src/app/ui_iced/app/view_models.rs), [about.rs](../../src/app/ui_iced/about.rs), [attributions.rs](../../src/app/ui_iced/attributions.rs), [batch_dialog.rs](../../src/app/ui_iced/batch_dialog.rs), [options_dialog.rs](../../src/app/ui_iced/options_dialog.rs), [panels/top.rs](../../src/app/ui_iced/panels/top.rs) | Implemented |
| **P0-4** | **Unvirtualized directory tree (`O(N × depth)` widgets)**: materialized all rows with nested `Stack` + `3 × depth` guide containers, repeated `row_paint`/`indent_geometry` calls, `PathBuf` clones, and `O(N·M)` linear `selected_files.contains()`. | Perf | W2A `c1dcae9`, W2B `fc692e9` | [panels/left.rs](../../src/app/ui_iced/panels/left.rs) (`VirtualMetrics`, `RowStripes`, `HashSet` selection, `Arc<HashSet<PathBuf>>` `pdf_backed`), [dialogs.rs](../../src/app/ui_iced/dialogs.rs) | Implemented |
| **P0-5** | **Unvirtualized markdown document + per-frame deep clones**: off-screen blocks built every frame; `SpanModel`, `CodeBlockModel.content` (2×), and table cells (2× via `body_rows_data()`) cloned every `view()`. | Perf | W2A `2dcaffd`, W2B `fc692e9` | [render/mod.rs](../../src/app/ui_iced/render/mod.rs), [render/code.rs](../../src/app/ui_iced/render/code.rs), [render/table.rs](../../src/app/ui_iced/render/table.rs), [render/inline.rs](../../src/app/ui_iced/render/inline.rs), [render/heading.rs](../../src/app/ui_iced/render/heading.rs), [render/yaml.rs](../../src/app/ui_iced/render/yaml.rs), [panels/center.rs](../../src/app/ui_iced/panels/center.rs) | Implemented |
| **P0-6** | **Agent Debug eager JSON unescape/pretty-print for all rows (incl. collapsed) + unbounded growth**: `debug_entries` grew forever and ran recursive `serde_json::from_str` + `to_string_pretty` on every row every `update()`. | Perf, `[RUST-005]` | W1 `44fb176` | [session.rs](../../src/agent/session.rs) (`MAX_DEBUG_ENTRIES = 500` FIFO + `debug_revision`), [agent_debug.rs](../../src/app/ui_iced/agent_debug.rs) (lazy cached JSON + virtualization) | Implemented |
| **P0-7** | **Non-virtualized 10k-row Logs table + global `Mutex` held across `O(L)` filter**: blocked worker threads in `UiBackgroundLogLayer::on_event`, cloned 10k rows twice (`from_app` + `log_table`), and built up to 30k `Shaping::Advanced` text widgets. | `[FMD-060]`, Perf | W1 `44fb176` | [background/logs.rs](../../src/app/background/logs.rs) (atomic rev/len/vis + ingestion pre-formatting), [logs.rs](../../src/app/ui_iced/logs.rs) (`BackgroundLogsCache` + `VirtualMetrics`) | Implemented |
| **P0-8** | **Silent permanent death of `BackgroundEvent` bridge on lag**: `broadcast::channel(1024)` forwarded via `while let Ok(event) = rx.recv().await` exited silently on `RecvError::Lagged(n)`, permanently dropping future events; wasted an OS thread + Tokio RT; `BackgroundReceiver::hash` collided on `TypeId`. | `[FMD-064]`, `[FMD-067]`, `[FMD-072]` | W1 `f218923` | [background/task.rs](../../src/app/background/task.rs) (`BACKGROUND_EVENT_CAPACITY = 8192`), [subscription.rs](../../src/app/ui_iced/subscription.rs) (`SharedReceiver` + `coalesced_bus_lane`) | Implemented |

### 3.2 P1 — High-Impact Bottlenecks

| ID | Finding & Baseline Root Cause (`d98f421`) | Req / Rule | Wave / Commit | Live Implementation | Status |
| --- | --- | --- | --- | --- | --- |
| **P1-9** | **3× keystroke storm (`modifiers_to_message`)**: emitted `ModifiersChanged` on every `KeyPressed`/`KeyReleased` even when `shift` was unchanged. | `[UI-022]`, Perf | W1 `f218923` | [subscription.rs](../../src/app/ui_iced/subscription.rs) (`ModifiersChanged` + `window::Event::Unfocused`), [subscription_tests.rs](../../src/app/ui_iced/subscription_tests.rs) | Implemented |
| **P1-10** | **1px resize / Find-next blew away full AST + `O(R·k³ + R²·k log k)` table breakpoints**: monolithic `DocumentRenderCache` fused parsing, measurement, breakpoints, FTWA widths, and search highlights into one key; `table_width` computed full breakpoints even when unused. | Perf | W1 `a37bf6e`, W2A `2dcaffd`, W2B `fc692e9` | [table_width/mod.rs](../../src/app/markdown/table_width/mod.rs), [table_layout.rs](../../src/app/markdown/table_layout.rs), [render/mod.rs](../../src/app/ui_iced/render/mod.rs) (3-layer cache + incremental active-match patch) | Implemented |
| **P1-11** | **Inline Editor `O(N)` parse + 101 full-doc snapshots per keystroke**: `validate_markdown` ran discarded `pulldown_cmark::Parser::for_each(drop)` per edit; `EditorHistory` stored up to 101 full-document `String` copies; `is_dirty()` allocated `content.text()`. | Perf | W1 `a37bf6e` | [validation.rs](../../src/app/markdown/validation.rs) (`validate_markdown_live`), [editor.rs](../../src/app/ui_iced/editor.rs) (UTF-8 prefix/suffix `EditDelta` + cached `dirty: bool`) | Implemented |
| **P1-12** | **Up to 6 full markdown parses per Ctrl+F keystroke**: `FindDialogViewModel::from_app` re-parsed markdown on every `update()` while Find was open. | Perf | W2A `2dcaffd`, W2B `fc692e9` | [ui/find_dialog.rs](../../src/app/ui/find_dialog.rs) (`FindMatchCache` + `count_matches_in_events`), [ui_iced/find_dialog.rs](../../src/app/ui_iced/find_dialog.rs) (`from_app_cached`) | Implemented |
| **P1-13** | **Agent Transcript full `O(N)` re-parse + per-update AST clone**: re-parsed entire conversation via `markdown::parse` on every append (`O(N²)` across streaming tokens) and `.to_vec()` cloned turns on every `update()`. | Perf | W1 `44fb176` | [ui/agent/transcript.rs](../../src/app/ui/agent/transcript.rs) (`content_revision`), [ui/agent/agent_render.rs](../../src/app/ui/agent/agent_render.rs) (`format_tool_result_value`), [ui_iced/agent/panel_state.rs](../../src/app/ui_iced/agent/panel_state.rs) (`Arc<Vec<TranscriptTurn>>` + `markdown::Content::push_str`) | Implemented |
| **P1-14** | **UI-thread blocking I/O**: `SaveAsPdf` modal `rfd::FileDialog`, `PdfBackingTracker` per-`.md` `stat()`, sync `save_ui_state` on prompt submit, sync `arboard::Clipboard` in `CopyPath`, plus sync `ConfirmRename` / `SkillListingCache::resolve` / `refresh_llm_auth_status` / `SignOutLlmOAuth`. | `[FMD-060]`, `[FMD-061]` | W2B `fc692e9` | [pdf_backing_tracker.rs](../../src/app/agent/session/pdf_backing_tracker.rs) (`process_discovered_from_events`), [update/command_router.rs](../../src/app/ui_iced/update/command_router.rs) (async `SaveAsPdf`, `iced::clipboard::write`), [persisted.rs](../../src/app/ui_iced/persisted.rs) (`is_in_memory()` fast path + async file-backed saves) | Partially Implemented — Deferred Seams (see [§5](#5-deferred--aspirational-follow-up-work)) |
| **P1-15** | **Unthrottled `snap_to_end` on every `update()` (incl. closed windows)**: `follow_scroll_tasks` fired even with unchanged revisions and kept walking the widget tree for closed Logs/Debug windows. | Perf | W2B `fc692e9` | [update/frame_tail.rs](../../src/app/ui_iced/update/frame_tail.rs) (gated on visibility + follow + revision delta; clears scroll state on close) | Implemented |

### 3.3 P2 — Medium-Impact Bottlenecks

| ID | Finding & Baseline Root Cause (`d98f421`) | Wave / Commit | Live Implementation | Status |
| --- | --- | --- | --- | --- |
| **P2-1** | `parser.rs` `O(N²)` `push_scanned_text` coalescing & 3× table `.clone()`/`.clear()` churn | W1 `a37bf6e` | [parser.rs](../../src/app/markdown/parser.rs) (`pending_text` flush + `std::mem::take`) | Implemented |
| **P2-2** | Second OS font scan (~517 host faces), per-token `Mutex`, fresh `Buffer` per miss, clear-all eviction at 8,192 in `FiraSansShaper` | W1 `a37bf6e`, W2B `fc692e9` | [table_width.rs](../../src/app/ui_iced/table_width.rs) (1-face `fontdb::Database`, scratch `Buffer`, 2-gen 4,096×2 cache, single-lock batch API), [view.rs](../../src/app/ui_iced/view.rs) | Implemented |
| **P2-3** | Triple-parse on file load & `O(M)` `markdown == markdown` cache comparisons | W2A `2dcaffd`, W2B `fc692e9` | [tabs.rs](../../src/app/ui/tabs.rs) (`Arc<Document>` + `doc_revision`), [orchestrator.rs](../../src/app/orchestrator.rs) (`apply_loaded_document`), [editor.rs](../../src/app/ui_iced/editor.rs) (`open_with_document`) | Implemented |
| **P2-4** | Duplicate `Bus<AgentEvent>` subscriber (`receivers.agent` + `orchestrator.agent_event_reader`) | W2B `fc692e9` | [orchestrator.rs](../../src/app/orchestrator.rs) (`apply_agent_event` / `apply_agent_events`; `agent_event_reader = None`), [update/inbound.rs](../../src/app/ui_iced/update/inbound.rs) | Implemented |
| **P2-5** | Blocking `std::thread::sleep` on iced's `ThreadPool` in `menu_aim::wake_task` | W1 `f218923` | [timer.rs](../../src/app/ui_iced/timer.rs), [menu_aim.rs](../../src/app/ui_iced/menu_aim.rs) | Implemented |
| **P2-6** | Unboxed `Message` (~120 B) & per-query `Theme::custom` allocation | W1 `f218923` | [message.rs](../../src/app/ui_iced/message.rs), [user_command.rs](../../src/app/bus/events/user_command.rs) (**120 B → 96 B**), [theme.rs](../../src/app/ui_iced/theme.rs) (`LazyLock`) | Implemented |
| **P2-7** | Tag-filtered `TreeNode` rebuilt on expand/collapse | W2B `fc692e9` | [app/state.rs](../../src/app/ui_iced/app/state.rs) (`TagFilteredTreeCache`), [update/frame_tail.rs](../../src/app/ui_iced/update/frame_tail.rs) | Implemented |
| **P2-8** | `StickyHorizontalScroll::update` traversed off-screen overflowing tables & lacked stable `Id` | W1 `a37bf6e`, W2A `2dcaffd` | [sticky_scroll.rs](../../src/app/ui_iced/render/sticky_scroll.rs), [render/table.rs](../../src/app/ui_iced/render/table.rs) (`md_table_hscroll_{i}`) | Implemented |

### 3.4 Widget-Tree `Tree::diff`, Z-Order, `FocusId` & Runtime Correctness Bugs

| ID | Bug | Rule | Wave / Commit | Live Implementation | Status |
| --- | --- | --- | --- | --- | --- |
| **B-1** | Conditional `Stack` wrapping wiped movable card & `tools_dialog` scroll/focus state on drag/resize start/end | `Tree::diff` | W2A `c1dcae9`, W2B `fc692e9` | [tools_dialog.rs](../../src/app/ui_iced/tools_dialog.rs) (`resize_capture_layer`), [view.rs](../../src/app/ui_iced/view.rs) (tail capture layer) | Implemented |
| **B-2** | Dynamic menu insertion ahead of `mounted_layers()` shifted `Stack` child indices and reset open overlay widget trees | `Tree::diff` | W2B `fc692e9` | [view.rs](../../src/app/ui_iced/view.rs) (fixed positional slots `0..=10` using `Length::Shrink` `empty_slot()`) | Implemented |
| **B-3** | Band-1 click-to-raise updated `SurfaceRegistry`, but `overlay_host` painted `Logs` behind `AgentDebug` in hardcoded order | `UIF-MOV-*` | W2B `fc692e9` | [app/overlay_state.rs](../../src/app/ui_iced/app/overlay_state.rs) (`band1_order`), [view.rs](../../src/app/ui_iced/view.rs) | Implemented |
| **B-4** | Duplicate live widget/focus IDs (`AGENT_DEBUG_COPY_JSON_BUTTON_ID`, `CLOSE_BUTTON_FOCUS_ID`, `action_focus_id`) | `src/app/AGENTS.md` §5 | W1 `44fb176`, W2A `c1dcae9` | [agent_debug.rs](../../src/app/ui_iced/agent_debug.rs), [movable_shell.rs](../../src/app/ui_iced/movable_shell.rs), [tools_dialog.rs](../../src/app/ui_iced/tools_dialog.rs) | Implemented |
| **B-5** | `tooltip_layer` read `TimeMs::now()` inside `view()` with no delay timer (starved unless unrelated `CursorMoved` woke iced) | Pure `view` | W2B `fc692e9` | [view.rs](../../src/app/ui_iced/view.rs), [update/frame_tail.rs](../../src/app/ui_iced/update/frame_tail.rs) (`timer::delay(400ms)` → `TooltipTick`) | Implemented |
| **B-6** | Global `Ctrl+F` leaked behind open Inline Editor | UX correctness | W2B `fc692e9` | [update/command_router.rs](../../src/app/ui_iced/update/command_router.rs) | Implemented |
| **B-7** | `#[cfg(feature = "discord")]` called `tokio::spawn` with no active Tokio runtime in `main()` | Runtime panic | W2B `fc692e9` | [main.rs](../../src/app/main.rs) (dedicated thread + `tokio::runtime::Runtime::new()`) | Implemented |

### 3.5 Build Config, Benchmarks, Modularization & `[RUST-041]` Doc Drift

| ID | Item | Wave / Commit | Live Files | Status |
| --- | --- | --- | --- | --- |
| **H-1** | Split `src/app/ui_iced/app.rs` (3,060 lines) and `src/app/ui_iced/update.rs` (3,352 lines) into cohesive submodules; update `token_lint_gate` paths/counts | W3 `e5345c7` | [app/](../../src/app/ui_iced/app/mod.rs), [update/](../../src/app/ui_iced/update/mod.rs), [token_lint_gate.rs](../../src/app/ui_iced/token_lint_gate.rs), [token_lint_gate_tests.rs](../../src/app/ui_iced/token_lint_gate_tests.rs) | Implemented |
| **H-2** | Move `[profile.release]` (`lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`) into `Cargo.toml`; remove `-C target-cpu=native` from git-tracked `.cargo/config.toml`; drop unused `"tree-view"` from `hoarfrost` features (keep `"virtual-list"`) | W3 `e997b4d` | [Cargo.toml](../../Cargo.toml), [.cargo/config.toml](../../.cargo/config.toml) | Implemented |
| **H-3** | Fix `benches/table_width.rs` to cover deficit regimes (`0.8`, `0.5`) at `n = 10, 100, 1000` with populated breakpoints; delete scratch `benches/commonmark_bisect.rs`; add `benches/render_pipeline.rs` | W3 `e997b4d` | [benches/table_width.rs](../../benches/table_width.rs), [benches/render_pipeline.rs](../../benches/render_pipeline.rs) | Implemented |
| **H-4** | Reconcile all 11 documentation drift items (`hoarfrost 0.14.2`, `notify 8`, `BackgroundLogs`/7 categories, `FiraSansShaper`, sync `font_system().write()`, `src/app/ui/agent/agent_render.rs`, `thinking_block` `hoarfrost` button, 55 `*_tests.rs` sidecars, `.config/nextest.toml`, sidecar conventions, and new architecture) | W3 `e5345c7` | [ui_iced/mod.rs](../../src/app/ui_iced/mod.rs), [ARCHITECTURE_C4.md](../technical-context/ARCHITECTURE_C4.md), [RUST.md](../technical-context/RUST.md) | Implemented |

---

## 4. Quantitative Benchmarks & Verification Evidence

### 4.1 Criterion Timings (`--quick`, median point estimates, commit `e997b4d`)

*(Single-run `--quick` Criterion numbers recorded on the local Windows dev machine after Wave 1–2 optimizations; pre-change baselines were not measured on identical populated-breakpoint fixtures.)*

| Benchmark Group | Case | Median | Throughput |
| --- | --- | --- | --- |
| `table_width_ftwa` (`v1 ProportionalToSlack` / default `HybridMinPenaltyWaterFill`) | `n3` `v120` / `v100` / `v50` | `53.74ns`/`61.60ns`, `59.07ns`/`57.11ns`, `111.47ns`/`110.67ns` | — |
| `table_width_ftwa` | `n10` `v120` / `v100` / `v80` / `v50` | `62.82ns`/`62.65ns`, `63.44ns`/`63.24ns`, `204.74ns`/`123.70ns`, `207.63ns`/`129.08ns` | — |
| `table_width_ftwa` | `n100` `v120` / `v100` / `v80` / `v50` | `268.61ns`/`264.99ns`, `267.00ns`/`264.86ns`, `785.77ns`/`668.16ns`, `919.19ns`/`593.57ns` | — |
| `table_width_ftwa` | `n1000` `v120` / `v80` / `v50` | `2.78µs`/`2.77µs`, `6.64µs`/`6.64µs`, `7.60µs`/`6.74µs` | — |
| `render_pipeline_parse_markdown` | `doc_1k_lines` | `474.48µs` | `55.07 MiB/s` |
| `render_pipeline_parse_markdown` | `doc_10k_lines` | `4.37ms` | `60.33 MiB/s` |
| `render_pipeline_parse_markdown` | `delimiter_heavy_paragraph` | `692.79µs` | `35.07 MiB/s` |
| `render_pipeline_table_layout` (`builder_build`) | `r50_t20` / `r200_t20` / `r50_t60` / `r200_t60` | `158.88µs` / `619.89µs` / `298.03µs` / `1.18ms` | — |
| `render_pipeline_table_layout` (`compute_column_breakpoints`) | `r50_t20` / `r200_t20` / `r50_t60` / `r200_t60` | `56.48µs` / `222.56µs` / `675.36µs` / `2.78ms` | — |
| `render_pipeline_fira_sans` | `warm_cache_single` (64) / `warm_cache_batch` (64) | `2.17µs` / `1.99µs` | — |
| `render_pipeline_fira_sans` | `cold_unique_single` / `cold_unique_batch_16` | `5.12µs` / `69.72µs` | — |
| `render_pipeline_document_cache` | `cold_load_1k_lines` | `270.69µs` | — |
| `render_pipeline_document_cache` | `width_resize_sweep` | `86.10µs` | — |
| `render_pipeline_document_cache` | `active_match_find_next_sweep` | `4.34µs` | — |
| `render_pipeline_editor_insert` | `doc_1k_lines` / `doc_5k_lines` | `1.41ms` / `4.05ms` | `18.56` / `32.53 MiB/s` |

### 4.2 Structural Metric Changes

- **`std::mem::size_of::<Message>()`:** `120 B → 96 B` (−24 B / −20%).
- **`FiraSansShaper` font database faces:** host system scan (~517 faces on dev machine) → `1` face (`FIRA_SANS_REGULAR` only).
- **`AgentState::debug_entries` capacity:** unbounded → `500` entries (FIFO `VecDeque`).
- **`BackgroundEvent` broadcast capacity:** `1,024` (silent death on lag) → `8,192` (resilient `SharedReceiver` + `EventsDropped`).
- **`PaneGrid` builder calls per `view()`:** `3×` per pane → `1×` per pane.
- **Idle pointer motion Elm messages:** `1` per pixel (60–1000 Hz) → `0`.
- **Keystroke modifier messages (non-modifier keys):** `2` extra full `update()`/`view()` cycles per keystroke → `0`.

### 4.3 Final Quality Gate Results (commit `8707259`)

| Check | Result |
| --- | --- |
| `git diff --name-only main...HEAD \| Select-String "SPEC\.md\|spec\.md"` | PASS (0 matches) |
| `cargo check --quiet` | PASS (exit 0) |
| `cargo fmt --check` | PASS (exit 0) |
| `cargo doc --no-deps --quiet` | PASS (exit 0, 0 warnings) |
| `cargo clippy --workspace --lib --bins -- -D warnings` | PASS (exit 0; pre-existing lints remain in unrelated `*_tests.rs` test targets) |
| `cargo bench --no-run` | PASS (exit 0) |
| `cargo nextest run --workspace --status-level fail --show-progress none` | PASS (**4,939/4,939 passed**, 2 slow, 1 pre-existing flaky retry on `ask_questions_end_to_end_answered_with_choice_and_free_text`, 9 skipped) |
| Pre-push hook (`cargo nextest run --profile fast --workspace --all-features`) | PASS (**5,029/5,029 passed**, 1 slow, 1 flaky, 70 skipped) |

---

## 5. Deferred & Aspirational Follow-Up Work

*All items below are **aspirational / future work** and are **not** yet implemented on `render_architecture_performance`:*

1. **Async `ConfirmRename` (`[FMD-060]`):** Currently left synchronous in [command_executor.rs](../../src/app/command_executor.rs) because 5 tests in `command_executor_tests.rs` assert immediate rename/projection state. Migrating to `UserFileOperationWorker` requires updating those test seams to drain the worker result.
2. **Async `SkillListingCache::resolve`, `refresh_llm_auth_status`, and `SignOutLlmOAuth` (`[FMD-060]`):** Currently remain on existing synchronous paths to keep boot and test harnesses deterministic; consider offloading with a background refresh + in-memory test fast path (matching `UiStateStorage::is_in_memory()`).
3. **True token-level SSE streaming in `LLMClient`:** `src/agent/agent_impl.rs` / `llm_client.rs` currently resolve a full turn response before emitting `on_thinking`/`on_content_delta` once per turn. The UI's incremental `markdown::Content::push_str` streaming path is already in place and ready; when token-level streaming lands, pair it with a 16–33 ms coalescing flush if needed.
4. **Measured vs. painted font-metric parity (`[RUST-041]`):** [app/boot.rs](../../src/app/ui_iced/app/boot.rs) does not pin `.default_font(Font::with_name("Fira Sans"))` and `TextMetrics::FASTMD` retains `mono_size: 13.0, line_height: 18.0` vs rendered `14.0 / 20.0` in [render/inline.rs](../../src/app/ui_iced/render/inline.rs). Left unchanged here to preserve existing visual and metric test parity; align in a dedicated visual-baseline PR.
5. **Pre-existing test-target clippy lints:** Clean up pre-existing lints surfaced by `--all-targets` in unrelated test files (`bus/events/agent_tests.rs`, `ui/options_tests.rs`, `ui_iced/panels/center_tests.rs`, `ui_iced/panels/left_tests.rs`, `ui_iced/tools_dialog_tests.rs`, `ui_iced/update_tests.rs`, `live_web_fetch_matrix.rs`, `classify_tests.rs`, `fetch_tests.rs`).
6. **Further modularization:** `src/app/ui_iced/panels/left.rs` and `src/app/ui_iced/message.rs` remain large single files (>70 KB) and are candidates for a future submodule split along the same pattern as `app/` and `update/`.
7. **Unify async runtimes on Tokio:** Enable `iced`'s `"tokio"` feature (dropping `futures::executor::ThreadPool` and retiring [timer.rs](../../src/app/ui_iced/timer.rs) in favor of native `tokio::time::sleep` / `iced::time`), and optionally consolidate the per-subsystem Tokio runtimes ([task.rs](../../src/app/background/task.rs), [tag_manager.rs](../../src/app/background/tag_manager.rs), [tool_executor.rs](../../src/agent/tool_executor.rs), [blocking.rs](../../src/agent/tools/blocking.rs), [main.rs](../../src/app/main.rs) discord feature) onto a shared runtime handle.
