//! Agent context — bundles all inputs (config, channels, file bus, active file/dir, prompt, cancel flag, history) for an agent session.
//! Unit tests live in the sibling `context_tests.rs` sidecar.

use crate::config::AgentConfig;
use crate::events::AgentEventObserver;
use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicBool};
use uuid::Uuid;

/// Consolidated context for running an agent session.
///
/// Construct with the struct literal `AgentContext { ... }`; the previous
/// `AgentContext::new` was a pass-through forwarder (PSD-004) and was removed.
pub struct AgentContext {
    /// Domain-specific configuration for the agent's run loop (LLM,
    /// system prompt, tool groups, MCP, browser, content libraries).
    /// Projected from the global `AppConfig` by the orchestrator via
    /// `AppConfig::to_agent_config`.
    pub agent_config: AgentConfig,
    pub file_observer: std::sync::Arc<dyn crate::tools::observer::OnFileChanged>,
    /// Agent→UI structured observer. The agent calls methods here to emit events.
    pub observer: Arc<dyn AgentEventObserver>,
    pub active_file: Option<PathBuf>,
    pub active_dir: Option<PathBuf>,
    pub selected_files: HashSet<PathBuf>,
    pub prompt: String,
    /// Pre-assembled system-prompt message blocks, built by the caller.
    /// The agent run loop joins these into a single `role=system` message
    /// at the start of a fresh turn (strict chat templates accept at most
    /// one system message, only at index 0).
    pub system_prompts: Vec<String>,
    pub cancel_flag: Arc<AtomicBool>,
    pub history: Option<Vec<Value>>,
    /// Optional model name override. When set, `LLMClient::from_agent_config` uses this model
    /// directly instead of selecting the cheapest available model.
    pub model_name: Option<String>,
    /// Uuid identity for the session — tags every `AgentEvent` on the
    /// `Bus<AgentEvent>` path (FR-008).
    pub session_id: Uuid,
    /// Long-lived headless Firefox session shared with every
    /// mutating browser tool call. Owned by the application
    /// (one instance per app) and handed to the agent thread
    /// via this field. When the `browser` Cargo feature is off
    /// the session is a stub; the `browser_*` tools are not
    /// registered and the field stays unused.
    pub tool_call_policy: std::sync::Arc<dyn crate::tools::policy::ToolCallPolicy>,
    /// Human-in-the-loop gate invoked when the approval policy asks for confirmation.
    pub tool_approval_gate: Arc<dyn crate::tools::approval::ToolApprovalGate>,
    /// Shared PDF-backing tracker — gives tools access to
    /// the set of Markdown files that have a `.pdf` sibling.
    /// Shared tool cache — held as an `Arc` so the executor
    /// constructed from this context can pass it into every
    /// `ToolContext` (which now takes the cache by value).
    /// Today this is the process-wide singleton from
    /// [`crate::tools::registry::cache::cache`], but
    /// the field is independent so a future test or alt
    /// orchestrator can inject a private cache.
    pub cache: Arc<crate::tools::registry::cache::ToolCache>,
    /// Catalog-level bundle. The agent loop, executor, and prompt
    /// builder all snapshot this per turn. Swapped atomically on
    /// `ConfigArrived` and MCP discovery. See
    /// [`crate::AgentToolContext`].
    pub tool_context: std::sync::Arc<arc_swap::ArcSwap<crate::AgentToolContext>>,
    pub uuid_gen: Arc<dyn crate::utils::uuid::UuidGenerator>,
    pub extensions: crate::tools::extensions::Extensions,
    pub start_turn: usize,
    /// Policy controlling historical tool-result compression before LLM requests.
    pub compression_policy: crate::context_compression::CompressionPolicy,
}

impl std::fmt::Debug for AgentContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentContext")
            .field("agent_config", &self.agent_config)
            .field("active_file", &self.active_file)
            .field("active_dir", &self.active_dir)
            .field("selected_files", &self.selected_files)
            .field("prompt", &self.prompt)
            .field("system_prompts", &self.system_prompts)
            .field("cancel_flag", &self.cancel_flag)
            .field("history", &self.history)
            .field("model_name", &self.model_name)
            .field("session_id", &self.session_id)
            .field("cache", &self.cache)
            .field("uuid_gen", &self.uuid_gen)
            .field("extensions", &self.extensions)
            .field("start_turn", &self.start_turn)
            .field("compression_policy", &self.compression_policy)
            .finish_non_exhaustive()
    }
}

pub struct AgentContextBuilder {
    agent_config: AgentConfig,
    session_id: Uuid,
    prompt: String,

    file_observer: Option<std::sync::Arc<dyn crate::tools::observer::OnFileChanged>>,
    observer: Option<Arc<dyn AgentEventObserver>>,
    active_file: Option<PathBuf>,
    active_dir: Option<PathBuf>,
    selected_files: HashSet<PathBuf>,
    cancel_flag: Option<Arc<AtomicBool>>,
    history: Option<Vec<Value>>,
    model_name: Option<String>,
    system_prompts: Option<Vec<String>>,
    tool_call_policy: Option<std::sync::Arc<dyn crate::tools::policy::ToolCallPolicy>>,
    tool_approval_gate: Option<Arc<dyn crate::tools::approval::ToolApprovalGate>>,
    cache: Option<Arc<crate::tools::registry::cache::ToolCache>>,
    tool_context: Option<Arc<arc_swap::ArcSwap<crate::AgentToolContext>>>,
    uuid_gen: Option<Arc<dyn crate::utils::uuid::UuidGenerator>>,
    extensions: crate::tools::extensions::Extensions,
    start_turn: usize,
    compression_policy: crate::context_compression::CompressionPolicy,
}

impl std::fmt::Debug for AgentContextBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentContextBuilder")
            .field("session_id", &self.session_id)
            .field("prompt", &self.prompt)
            .field("active_file", &self.active_file)
            .field("active_dir", &self.active_dir)
            .field("selected_files", &self.selected_files)
            .field("cancel_flag", &self.cancel_flag)
            .field("history", &self.history)
            .field("model_name", &self.model_name)
            .field("system_prompts", &self.system_prompts)
            .field("cache", &self.cache)
            .field("uuid_gen", &self.uuid_gen)
            .field("extensions", &self.extensions)
            .field("start_turn", &self.start_turn)
            .field("compression_policy", &self.compression_policy)
            .finish_non_exhaustive()
    }
}

impl AgentContextBuilder {
    pub fn new(agent_config: AgentConfig, session_id: Uuid, prompt: String) -> Self {
        Self {
            agent_config,
            session_id,
            prompt,
            file_observer: None,
            observer: None,
            active_file: None,
            active_dir: None,
            selected_files: HashSet::new(),
            cancel_flag: None,
            history: None,
            system_prompts: None,
            model_name: None,
            tool_call_policy: None,
            tool_approval_gate: None,
            cache: None,
            tool_context: None,
            uuid_gen: None,
            extensions: crate::tools::extensions::Extensions::new(),
            start_turn: 0,
            compression_policy: crate::context_compression::CompressionPolicy::default(),
        }
    }

    /// Set the file-change observer notified when tool calls modify
    /// files on disk.
    pub fn with_file_observer(
        mut self,
        file_observer: std::sync::Arc<dyn crate::tools::observer::OnFileChanged>,
    ) -> Self {
        self.file_observer = Some(file_observer);
        self
    }

    /// Set the agent event observer receiving lifecycle events.
    pub fn with_observer(mut self, observer: Arc<dyn AgentEventObserver>) -> Self {
        self.observer = Some(observer);
        self
    }

    /// Set the active file and directory the agent operates on.
    pub fn with_active_paths(mut self, file: Option<PathBuf>, dir: Option<PathBuf>) -> Self {
        self.active_file = file;
        self.active_dir = dir;
        self
    }

    /// Set the set of files the user has selected.
    pub fn with_selected_files(mut self, selected_files: HashSet<PathBuf>) -> Self {
        self.selected_files = selected_files;
        self
    }

    /// Set a cancellation flag the agent loop polls between steps.
    pub fn with_cancel_flag(mut self, cancel_flag: Arc<AtomicBool>) -> Self {
        self.cancel_flag = Some(cancel_flag);
        self
    }

    /// Set the conversation history passed to the model.
    pub fn with_history(mut self, history: Option<Vec<Value>>) -> Self {
        self.history = history;
        self
    }

    /// Set the model name to use for the session.
    pub fn with_model_name(mut self, model_name: Option<String>) -> Self {
        self.model_name = model_name;
        self
    }

    /// Set the pre-built system-prompt blocks.
    /// Required at [`Self::build`] time.
    pub fn with_system_prompts(mut self, system_prompts: Vec<String>) -> Self {
        self.system_prompts = Some(system_prompts);
        self
    }

    /// Set the policy deciding whether a tool call is allowed.
    pub fn with_tool_call_policy(
        mut self,
        policy: std::sync::Arc<dyn crate::tools::policy::ToolCallPolicy>,
    ) -> Self {
        self.tool_call_policy = Some(policy);
        self
    }

    /// Set the human-in-the-loop approval gate invoked on `Ask` decisions.
    pub fn with_tool_approval_gate(
        mut self,
        gate: Arc<dyn crate::tools::approval::ToolApprovalGate>,
    ) -> Self {
        self.tool_approval_gate = Some(gate);
        self
    }

    /// Set the tool cache used to memoise repeated tool results.
    pub fn with_cache(mut self, cache: Arc<crate::tools::registry::cache::ToolCache>) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Set the swap-in tool context bundle used by the executor.
    pub fn with_tool_context(
        mut self,
        tool_context: Arc<arc_swap::ArcSwap<crate::AgentToolContext>>,
    ) -> Self {
        self.tool_context = Some(tool_context);
        self
    }

    /// Set the generator used to mint session/run UUIDs.
    pub fn with_uuid_gen(mut self, uuid_gen: Arc<dyn crate::utils::uuid::UuidGenerator>) -> Self {
        self.uuid_gen = Some(uuid_gen);
        self
    }

    /// Add a typed extension to the tool context.
    pub fn with_extension<T: Send + Sync + 'static>(mut self, extension: Arc<T>) -> Self {
        self.extensions.insert(extension);
        self
    }

    /// Merge the given extensions into the extension bag.
    pub fn with_extensions(mut self, extensions: crate::tools::extensions::Extensions) -> Self {
        self.extensions.extend(&extensions);
        self
    }

    /// Set the starting turn number (used for continuation prompts to resume counting).
    pub fn with_start_turn(mut self, start_turn: usize) -> Self {
        self.start_turn = start_turn;
        self
    }

    /// Set the policy controlling historical tool-result compression before LLM requests.
    pub fn with_compression_policy(
        mut self,
        policy: crate::context_compression::CompressionPolicy,
    ) -> Self {
        self.compression_policy = policy;
        self
    }

    pub fn build(self) -> AgentContext {
        AgentContext {
            agent_config: self.agent_config,
            session_id: self.session_id,
            prompt: self.prompt,
            file_observer: self.file_observer.unwrap_or_else(|| {
                std::sync::Arc::new(crate::tools::observer::DefaultFileObserver)
            }),
            observer: self.observer.expect("observer is required"),
            active_file: self.active_file,
            active_dir: self.active_dir,
            tool_call_policy: self.tool_call_policy.unwrap_or_else(|| {
                std::sync::Arc::new(crate::tools::policy::DefaultToolCallPolicy)
            }),
            tool_approval_gate: self
                .tool_approval_gate
                .unwrap_or_else(|| Arc::new(crate::tools::approval::AutoApproveGate)),
            selected_files: self.selected_files,
            system_prompts: self
                .system_prompts
                .expect("system_prompts is required (use with_system_prompts)"),
            cancel_flag: self
                .cancel_flag
                .unwrap_or_else(|| Arc::new(AtomicBool::new(false))),
            history: self.history,
            model_name: self.model_name,
            cache: self
                .cache
                .unwrap_or_else(|| Arc::new(crate::tools::registry::cache::ToolCache::new())),
            tool_context: self.tool_context.unwrap_or_else(|| {
                Arc::new(arc_swap::ArcSwap::from_pointee(
                    crate::AgentToolContext::new(crate::tools::registry::ToolRegistry::new()),
                ))
            }),
            uuid_gen: self
                .uuid_gen
                .unwrap_or_else(|| Arc::new(crate::utils::uuid::SystemUuidGenerator)),
            extensions: self.extensions,
            start_turn: self.start_turn,
            compression_policy: self.compression_policy,
        }
    }
}

#[cfg(test)]
#[path = "context_tests.rs"]
mod tests;
