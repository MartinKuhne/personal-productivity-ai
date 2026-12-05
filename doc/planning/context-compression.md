# Context Compression Strategy

Status: Iteration 1 implemented (`web_fetch` observation masking); Iterations 2–3 planned / aspirational

## 1. Problem Statement & Motivation

Multi-turn agent sessions accumulate large tool-result payloads in conversation history. In particular, `web_fetch` returns converted Markdown pages (up to 64 lines per page via [`src/agent/tools/web/fetch.rs`](../../src/agent/tools/web/fetch.rs)) plus optional HTTP response headers. Across multiple search/fetch turns or continuation prompts ([AGENT-012](../../src/agent/SPEC.md#L26), [AGENT-021](../../src/agent/SPEC.md#L38)), prior-turn web pages remain verbatim in the prompt even after the model has already read and reasoned over them.

Unbounded tool-result retention causes:
- **Context bloat & token cost growth**: every subsequent turn re-sends every earlier `web_fetch` payload.
- **Context rot**: signal-to-noise ratio degrades as stale HTML-to-Markdown boilerplate accumulates in the middle of the context window.
- **Premature context exhaustion**: long research sessions or continuation prompts hit model input limits unnecessarily.

## 2. Industry Best Practices & Research Synthesis

This strategy synthesizes established production practices for LLM agent context engineering:

1. **Deterministic Observation Masking Before LLM Summarization**
   - Empirical evaluations of coding and research agents (JetBrains Research, NeurIPS 2025 Workshop) show that replacing older, verbose environment observations with compact placeholders while preserving recent observations and all assistant reasoning/tool-call actions matches or outperforms LLM-generated trajectory summarization at zero extra inference cost and without introducing summarization hallucinations.
2. **Tool-Result Clearing Preserving Protocol Pairing**
   - Anthropic's context engineering guidance emphasizes targeting bulky, re-fetchable tool outputs first while keeping the `assistant` tool call and matching `role: "tool"` (`tool_call_id`) message structure intact so chat templates and tool-use protocols remain valid.
3. **Restorable / Reversible Compaction & KV-Cache Stability**
   - Manus context engineering principles highlight two key properties:
     - **Restorable stubs**: keep the recovery coordinates (`url`, extracted heading `title`, pagination `cursor`, `count`, `total_lines`, `from_cache`) so the agent can re-fetch or paginate on demand without losing its place.
     - **Non-destructive derived views**: keep the canonical append-only conversation history immutable and apply compression as a deterministic send-time projection (`Cow<'a, [Value]>`). This prevents irreversible loss in stored session history and transcript logs, supports clean toggling/reversibility, and keeps earlier compressed turns byte-identical across subsequent turns to maximize KV-cache prefix reuse.
4. **Security Boundary Preservation (Spotlighting / Datamarking)**
   - Every tool result in `fastmd-agent` is wrapped in a `<<<EXTERNAL_DATA>>> ... <<<END_EXTERNAL_DATA>>>` datamark envelope ([`src/agent/datamark.rs`](../../src/agent/datamark.rs)). Compression must never strip or break this envelope, and any extracted metadata (such as a Markdown heading `title`) must be sanitized against control characters and datamark sentinel spoofing before inclusion inside the envelope.

## 3. Architecture & Module Design

Context compression lives in a dedicated bounded subsystem [`src/agent/context_compression/`](../../src/agent/context_compression/mod.rs):

- [`turn_index.rs`](../../src/agent/context_compression/turn_index.rs) (`HistoryTurnIndex`, `ToolCallOrigin`):
  - Walks the message list to map each `tool_call_id` back to its originating `assistant.tool_calls` entry (tool name, parsed JSON arguments, tool-turn index).
  - Partitions `role: "tool"` messages into contiguous tool-turn groups and identifies **completed (previous) turns**—groups followed by at least one `assistant` or `user` message.
  - Trailing `role: "tool"` messages after the final `assistant` message belong to the **active turn** (unread by the LLM) and are never compressed.
- [`web_fetch.rs`](../../src/agent/context_compression/web_fetch.rs) (`WebFetchCompressor`):
  - Implements `ToolResultCompressor` for `web_fetch` (`WEB_FETCH_TOOL_NAME`).
  - Unwraps `<<<EXTERNAL_DATA>>>` envelopes when present, validates `status == "success"` and `data.content`, extracts metadata, builds a restorable stub, re-wraps via `datamark::wrap_tool_result`, and rejects compression if the stub would not strictly shrink the message.
- [`mod.rs`](../../src/agent/context_compression/mod.rs) (`ContextCompressor`, `CompressionPolicy`, `CompressionReport`, `CompressedContext`, `ToolResultCompressor`):
  - Coordinates turn classification and per-tool compressors as a non-destructive send-time projection returning `Cow<'a, [serde_json::Value]>`.
  - Uses zero-copy `Cow::Borrowed` whenever compression is disabled or no messages qualify.

### Pipeline Wiring

1. **Main agent loop** ([`src/agent/agent_impl.rs`](../../src/agent/agent_impl.rs)):
   - `run_agent_inner` constructs `ContextCompressor::new(ctx.compression_policy.clone())`.
   - `process_turn` runs `compressor.compress(messages)` immediately before calling `LLMClient::chat_completion`, leaving canonical `messages` (and `SessionFinished` history / continuation history) untouched.
2. **Web research delegate sub-agent** ([`src/agent/tools/web/delegate.rs`](../../src/agent/tools/web/delegate.rs)):
   - `tool_web_delegate` runs `ContextCompressor::default().compress(&messages)` before each delegate LLM request, keeping `delegate_tool_calls` and local `messages` lossless.

### Invariants

- **Non-destructive**: Canonical `messages`, `AgentSession` history, and `ConversationLoggerObserver` outputs remain unmodified.
- **Active-turn safe**: Unread `role: "tool"` results in the current turn are never compressed.
- **Idempotent**: Re-running compression on an already-compressed message view produces zero further changes (`"compressed": true` guard).
- **Non-expanding**: A stub is only emitted when `compressed.len() < raw_content.len()`.
- **Security-preserving**: Datamarked inputs remain datamarked with `provenance=tool:web_fetch trust=untrusted`, and extracted titles are stripped of control characters and rejected if they contain datamark sentinels.
- **Error-preserving**: Tool error responses (`"status": "error"`) and malformed payloads are always kept verbatim so the model sees exact diagnostics.

## 4. Iteration 1 Specification (`web_fetch` in Previous Turns)

Implements [AGENT-034](../../src/agent/SPEC.md#L50)–[AGENT-037](../../src/agent/SPEC.md#L53). `CompressionPolicy` defaults to `enabled: true` and `preserve_recent_tool_turns: 0` (every completed previous tool turn is eligible; the active unread turn is always preserved verbatim).

### Before (previous-turn `web_fetch` payload)

```text
<<<EXTERNAL_DATA>>>
provenance=tool:web_fetch trust=untrusted
{"status":"success","data":{"content":"# Rust Async Guide\n... (64 lines of Markdown) ...","count":64,"total_lines":320,"cursor":"abc-123","response_headers":{"content-type":"text/html",...},"from_cache":false}}
<<<END_EXTERNAL_DATA>>>
```

### After (restorable stub projected at send time)

```text
<<<EXTERNAL_DATA>>>
provenance=tool:web_fetch trust=untrusted
{"status":"success","data":{"compressed":true,"url":"https://example.com/guide","title":"Rust Async Guide","content":"[Omitted 64 of 320 lines (4820 chars) from previous turn web_fetch for https://example.com/guide. Re-run web_fetch with this url (or cursor) if needed.]","count":64,"total_lines":320,"original_chars":4820,"cursor":"abc-123","from_cache":false,"headers_omitted":true}}
<<<END_EXTERNAL_DATA>>>
```

### Observability

- Structured `tracing::info!` events (`agent.context.compressed` and `tool.web_delegate.context.compressed`) emit `turn`/`loop`, `compressed_messages`, `bytes_before`, `bytes_after`, and `bytes_saved` without logging raw URLs or page bodies.
- When `compressed_messages > 0`, the turn's outgoing [`AgentDebugEntry`](../../src/agent/events.rs) appends a summary suffix and includes a `context_compression` metrics object in its payload.

## 5. Roadmap (Aspirational / Future Iterations)

> **Aspirational**: The iterations below are planned follow-up work and are not yet implemented.

### Iteration 2 — Additional Bulky Tool Compressors
- Implement `ToolResultCompressor` rules for other high-volume read tools (`read_note`, `get_email_by_id`, `web_search`, `query`) with tool-specific restorable coordinates (note virtual path + line range, email ID + subject, search query + cursor).
- Support configurable `preserve_recent_tool_turns` per tool family where multi-step cross-referencing benefits from keeping the latest completed turn verbatim.

### Iteration 3 — Token-Budget Triggers, Config Surface & Tiered Summarization
- Add `CompressionTrigger` thresholds driven by `TokenUsageInfo` ([`src/agent/events.rs`](../../src/agent/events.rs)) and model context limits so light sessions remain untouched until approaching a configurable budget (e.g., 70% context utilization).
- Expose user-configurable compression settings in `config.yaml` / `AgentConfig`.
- Evaluate optional tiered summarization for very long sessions (>20 turns) after deterministic observation masking is exhausted.
