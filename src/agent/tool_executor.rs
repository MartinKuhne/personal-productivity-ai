//! Tool-call dispatcher — receives tool-call JSON from the LLM,
//! dispatches through the [`AgentToolContext`]'s registry, and
//! feeds results back.
//!
//! Unit tests live in the sibling `tool_executor_tests.rs` sidecar.

use crate::AgentToolContext;
use crate::config::AgentConfig;
use crate::events::ToolSideEffect;
use crate::strings::ERR_TOOL_APPROVAL_CANCELLED;
use crate::tools::Safety;
use crate::tools::approval::{
    ApprovalVerdict, AutoApproveGate, ToolApprovalEngine, ToolCallRequest,
};
use crate::tools::dtos::ToolResponse;
use crate::tools::registry::execute_tool;
use std::path::Path;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Cheap, shallow-clone handle to a shared cache. The
/// `ToolExecutor` does not own a `ToolCache` directly; the
/// cache is a process-wide singleton exposed by
/// [`crate::tools::registry::cache::cache`].
type SharedCache = Arc<crate::tools::registry::cache::ToolCache>;

/// Shared tokio runtime for parallel tool execution.
/// Initialized once on first use to avoid per-call runtime creation overhead.
fn shared_tokio_runtime() -> &'static Arc<tokio::runtime::Runtime> {
    static RT: OnceLock<Arc<tokio::runtime::Runtime>> = OnceLock::new();
    RT.get_or_init(|| {
        Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("failed to create shared tokio runtime for tool execution"),
        )
    })
}

/// Result record for an individual executed tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallRecord {
    /// Unique identifier for the tool call.
    pub call_id: String,
    /// Name of the tool executed.
    pub name: String,
    /// Raw JSON arguments passed to the tool.
    pub arguments: String,
    /// Output result string from the tool execution.
    pub result: String,
}

pub struct ToolExecutor {
    /// Global `AgentConfig` shared with every tool call (used by
    /// the tool context for VFS resolution and integration
    /// clients). Cheap to clone per parallel worker (single
    /// `Arc` refcount bump).
    config: Arc<AgentConfig>,
    file_observer: std::sync::Arc<dyn crate::tools::observer::OnFileChanged>,
    /// When the `browser` Cargo feature is off the session is a
    /// stub that returns `SessionError::Disabled`.
    policy: std::sync::Arc<dyn crate::tools::policy::ToolCallPolicy>,
    approval_engine: Arc<ToolApprovalEngine>,
    cancel_flag: Arc<AtomicBool>,
    cache: SharedCache,
    /// Catalog-level bundle. The executor snapshots this per
    /// parallel worker (`ArcSwap::load`) and per sequential
    /// call, so every dispatch sees a consistent registry view.
    tool_context: std::sync::Arc<arc_swap::ArcSwap<AgentToolContext>>,
    uuid_gen: std::sync::Arc<dyn crate::utils::uuid::UuidGenerator>,
    extensions: crate::tools::extensions::Extensions,
}

impl std::fmt::Debug for ToolExecutor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolExecutor")
            .field("config", &self.config)
            .field("cache", &self.cache)
            .field("uuid_gen", &self.uuid_gen)
            .finish_non_exhaustive()
    }
}

pub struct ToolExecutorBuilder {
    config: Arc<AgentConfig>,
    file_observer: std::sync::Arc<dyn crate::tools::observer::OnFileChanged>,
    cache: SharedCache,
    tool_context: std::sync::Arc<arc_swap::ArcSwap<AgentToolContext>>,
    policy: Option<std::sync::Arc<dyn crate::tools::policy::ToolCallPolicy>>,
    approval_engine: Option<Arc<ToolApprovalEngine>>,
    cancel_flag: Option<Arc<AtomicBool>>,
    uuid_gen: Option<std::sync::Arc<dyn crate::utils::uuid::UuidGenerator>>,
    extensions: crate::tools::extensions::Extensions,
}

impl std::fmt::Debug for ToolExecutorBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolExecutorBuilder")
            .field("config", &self.config)
            .field("cache", &self.cache)
            .field("uuid_gen", &self.uuid_gen)
            .finish_non_exhaustive()
    }
}

impl ToolExecutorBuilder {
    pub fn new(
        config: Arc<AgentConfig>,
        file_observer: std::sync::Arc<dyn crate::tools::observer::OnFileChanged>,
        cache: SharedCache,
        tool_context: std::sync::Arc<arc_swap::ArcSwap<AgentToolContext>>,
    ) -> Self {
        Self {
            config,
            file_observer,
            cache,
            tool_context,
            policy: None,
            approval_engine: None,
            cancel_flag: None,
            uuid_gen: None,
            extensions: crate::tools::extensions::Extensions::default(),
        }
    }

    /// Set the policy deciding whether a tool call is allowed.
    pub fn with_tool_call_policy(
        mut self,
        policy: std::sync::Arc<dyn crate::tools::policy::ToolCallPolicy>,
    ) -> Self {
        self.policy = Some(policy);
        self
    }

    /// Set the human-in-the-loop tool-call approval engine.
    pub fn with_approval_engine(mut self, engine: Arc<ToolApprovalEngine>) -> Self {
        self.approval_engine = Some(engine);
        self
    }

    /// Set the cancellation flag consulted while awaiting human approval.
    pub fn with_cancel_flag(mut self, cancel_flag: Arc<AtomicBool>) -> Self {
        self.cancel_flag = Some(cancel_flag);
        self
    }

    /// Set the generator used to mint run UUIDs.
    pub fn with_uuid_gen(
        mut self,
        uuid_gen: std::sync::Arc<dyn crate::utils::uuid::UuidGenerator>,
    ) -> Self {
        self.uuid_gen = Some(uuid_gen);
        self
    }

    pub fn with_extensions(mut self, extensions: crate::tools::extensions::Extensions) -> Self {
        self.extensions.extend(&extensions);
        self
    }

    pub fn build(self) -> ToolExecutor {
        let approval_engine = self.approval_engine.unwrap_or_else(|| {
            Arc::new(ToolApprovalEngine::from_config(
                self.config.tool_approval(),
                Arc::new(AutoApproveGate),
            ))
        });
        let cancel_flag = self
            .cancel_flag
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        ToolExecutor {
            config: self.config,
            file_observer: self.file_observer,
            policy: self
                .policy
                .unwrap_or_else(|| Arc::new(crate::tools::policy::DefaultToolCallPolicy)),
            approval_engine,
            cancel_flag,
            cache: self.cache,
            tool_context: self.tool_context,
            uuid_gen: self
                .uuid_gen
                .unwrap_or_else(|| Arc::new(crate::utils::uuid::SystemUuidGenerator)),
            extensions: self.extensions,
        }
    }
}

impl ToolExecutor {
    pub fn execute_all(
        &self,
        tool_calls: &[serde_json::Value],
    ) -> (Vec<ToolCallRecord>, Vec<ToolSideEffect>) {
        let mut safe_calls = Vec::new();
        let mut unsafe_calls = Vec::new();
        for tc in tool_calls {
            let func_name = extract_str(tc, &["function", "name"]);
            if self.classify(func_name) == Safety::ReadOnly {
                safe_calls.push(tc.clone());
            } else {
                unsafe_calls.push(tc.clone());
            }
        }

        let mut executed = Vec::new();
        let mut skipped = Vec::new();
        let mut cancelled = self.cancel_flag.load(Ordering::SeqCst);

        // Evaluate approval sequentially before parallel dispatch so the human
        // gate is never flooded by concurrent prompts from worker threads.
        let mut approved_safe = Vec::with_capacity(safe_calls.len());
        for tc in &safe_calls {
            if cancelled {
                skipped.push(cancelled_record(tc));
                continue;
            }
            match self.check_approval(tc) {
                ApprovalVerdict::Allowed => approved_safe.push(tc.clone()),
                ApprovalVerdict::Denied { message } => skipped.push(error_record(tc, message)),
                ApprovalVerdict::Cancelled => {
                    cancelled = true;
                    skipped.push(cancelled_record(tc));
                }
            }
        }

        if !approved_safe.is_empty() {
            executed.extend(self.execute_parallel(&approved_safe));
        }

        for tc in &unsafe_calls {
            if cancelled || self.cancel_flag.load(Ordering::SeqCst) {
                cancelled = true;
                skipped.push(cancelled_record(tc));
                continue;
            }
            match self.check_approval(tc) {
                ApprovalVerdict::Allowed => executed.push(self.execute_one_sequential(tc)),
                ApprovalVerdict::Denied { message } => skipped.push(error_record(tc, message)),
                ApprovalVerdict::Cancelled => {
                    cancelled = true;
                    skipped.push(cancelled_record(tc));
                }
            }
        }

        self.record_tool_errors(&executed);
        let side_effects = self.extract_side_effects(&executed);
        let mut results = skipped;
        results.extend(executed);
        (results, side_effects)
    }

    fn check_approval(&self, tc: &serde_json::Value) -> ApprovalVerdict {
        let call_id = extract_str(tc, &["id"]).to_string();
        let tool_name = extract_str(tc, &["function", "name"]).to_string();
        let arguments = extract_str(tc, &["function", "arguments"]).to_string();
        let (safety, group, requires_user_confirmation) = self
            .tool_context
            .load()
            .registry
            .approval_metadata(&tool_name);
        let req = ToolCallRequest {
            call_id,
            tool_name,
            arguments,
            safety,
            group,
            requires_user_confirmation,
        };
        self.approval_engine.check(&req, &self.cancel_flag)
    }

    /// Per-TOOL-021: record the most recent execution-kind error on
    /// each tool's group, or clear it on success. Called once per
    /// turn after all tool calls have completed. Per-group error
    /// state is what the UI dialog's "needs attention" badge reads.
    fn record_tool_errors(&self, results: &[ToolCallRecord]) {
        use crate::tools::registry::errors::{ToolErrorKind, ToolGroupError};
        for record in results {
            let func_name = &record.name;
            let result = &record.result;
            let group = self.tool_context.load().registry.tool_group(func_name);
            let Some(group) = group else {
                continue;
            };
            let ok = serde_json::from_str::<serde_json::Value>(result)
                .ok()
                .and_then(|v| v.get("status").and_then(|s| s.as_str()).map(str::to_string))
                .as_deref()
                == Some("success");
            self.tool_context.rcu(|ctx| {
                let mut new_ctx = (**ctx).clone();
                if ok {
                    new_ctx.registry.clear_error(&group);
                } else {
                    let msg = serde_json::from_str::<serde_json::Value>(result)
                        .ok()
                        .and_then(|v| {
                            v.get("message")
                                .and_then(|m| m.as_str())
                                .map(str::to_string)
                        })
                        .unwrap_or_else(|| "Tool execution failed.".to_string());
                    new_ctx
                        .registry
                        .record_error(&group, ToolGroupError::now(ToolErrorKind::Execution, msg));
                }
                new_ctx
            });
        }
    }

    /// Look up a tool by name through the registry and ask it for its
    /// [`Safety`] classification. Falls back to [`Safety::Mutating`]
    /// (the conservative choice) when the name is unknown — that way
    /// an LLM-emitted call to a missing tool runs sequentially instead
    /// of in parallel, and the registry returns its normal "tool not
    /// found" error.
    pub fn classify(&self, name: &str) -> Safety {
        self.tool_context.load().registry.safety_of(name)
    }

    fn execute_parallel(&self, calls: &[serde_json::Value]) -> Vec<ToolCallRecord> {
        let rt = shared_tokio_runtime();
        let policy = self.policy.clone();
        let extensions = self.extensions.clone();
        let mut completed = Vec::new();
        rt.block_on(async {
            let mut join_set = tokio::task::JoinSet::new();
            for tc in calls {
                let call_id = extract_str(tc, &["id"]).to_string();
                let func_name = extract_str(tc, &["function", "name"]).to_string();
                let func_args = extract_str(tc, &["function", "arguments"]).to_string();
                let cfg = self.config.clone();
                let bus = self.file_observer.clone();

                let pdf = policy.clone();
                let cache = self.cache.clone();
                let tc_arc = self.tool_context.clone();
                let uuid_gen = self.uuid_gen.clone();
                let extensions = extensions.clone();
                let cancel_flag = self.cancel_flag.clone();
                join_set.spawn_blocking(move || {
                    let snapshot = tc_arc.load();
                    let dispatcher = &snapshot.registry;
                    let ctx = build_tool_ctx(
                        cfg,
                        bus,
                        cache,
                        uuid_gen,
                        pdf,
                        cancel_flag,
                        extensions.clone(),
                    );
                    let result = execute_tool(dispatcher, &ctx, &func_name, &func_args);
                    ToolCallRecord {
                        call_id,
                        name: func_name,
                        arguments: func_args,
                        result,
                    }
                });
            }
            while let Some(res) = join_set.join_next().await {
                if let Ok(data) = res {
                    completed.push(data);
                }
            }
        });
        completed
    }

    fn execute_one_sequential(&self, tc: &serde_json::Value) -> ToolCallRecord {
        let call_id = extract_str(tc, &["id"]).to_string();
        let func_name = extract_str(tc, &["function", "name"]).to_string();
        let func_args = extract_str(tc, &["function", "arguments"]).to_string();

        let pdf = self.policy.clone();
        let snapshot = self.tool_context.load();
        let dispatcher = &snapshot.registry;
        let ctx = build_tool_ctx(
            self.config.clone(),
            self.file_observer.clone(),
            self.cache.clone(),
            self.uuid_gen.clone(),
            pdf,
            self.cancel_flag.clone(),
            self.extensions.clone(),
        );
        let result = execute_tool(dispatcher, &ctx, &func_name, &func_args);
        ToolCallRecord {
            call_id,
            name: func_name,
            arguments: func_args,
            result,
        }
    }

    fn extract_side_effects(&self, results: &[ToolCallRecord]) -> Vec<ToolSideEffect> {
        let mut effects = Vec::new();
        for record in results {
            let func_name = &record.name;
            let func_args_str = &record.arguments;
            let result = &record.result;
            if func_name != "create_note" {
                continue;
            }
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(result) {
                if parsed.get("status").and_then(|s| s.as_str()) != Some("success") {
                    continue;
                }
                let path_owned: String =
                    match serde_json::from_str::<serde_json::Value>(func_args_str) {
                        Ok(v) => match v
                            .get("path")
                            .and_then(|p| p.as_str())
                            .map(|s| s.to_string())
                        {
                            Some(s) => s,
                            None => continue,
                        },
                        Err(_) => continue,
                    };
                let vpath = Path::new(&path_owned);
                let Some((lib_name, rest)) = crate::utils::path::split_library_prefix(vpath) else {
                    continue;
                };
                for lib in self.config.content_libraries() {
                    if lib.name == lib_name {
                        let abs_path = Path::new(&lib.root_folder).join(rest);
                        let tags = crate::utils::tags::extract_tags_from_file(&abs_path);
                        effects.push(ToolSideEffect::FileCreated {
                            path: abs_path,
                            tags,
                        });
                        break;
                    }
                }
            }
        }
        effects
    }
}

/// Build a [`crate::tools::context::ToolContext`] from shared parts.
///
/// Pure helper — single place to change tool-context creation for both
/// parallel and sequential dispatch.
fn build_tool_ctx(
    cfg: Arc<AgentConfig>,
    bus: std::sync::Arc<dyn crate::tools::observer::OnFileChanged>,
    cache: SharedCache,
    uuid_gen: std::sync::Arc<dyn crate::utils::uuid::UuidGenerator>,
    policy: std::sync::Arc<dyn crate::tools::policy::ToolCallPolicy>,
    cancel_flag: Arc<AtomicBool>,
    extensions: crate::tools::extensions::Extensions,
) -> crate::tools::context::ToolContext {
    crate::tools::context::ToolContextBuilder::new(cfg, bus)
        .with_extension(std::sync::Arc::new(crate::tools::context::ToolCacheExt(
            cache,
        )))
        .with_extension(std::sync::Arc::new(
            crate::tools::context::UuidGeneratorExt(uuid_gen),
        ))
        .with_extension(std::sync::Arc::new(crate::tools::context::CancelFlagExt(
            cancel_flag,
        )))
        .with_tool_call_policy(policy)
        .with_extensions(extensions)
        .build()
}

fn error_record(tc: &serde_json::Value, message: String) -> ToolCallRecord {
    let call_id = extract_str(tc, &["id"]).to_string();
    let name = extract_str(tc, &["function", "name"]).to_string();
    let arguments = extract_str(tc, &["function", "arguments"]).to_string();
    let result = serde_json::to_string(&ToolResponse::<serde_json::Value>::Error { message })
        .unwrap_or_else(|_| r#"{"status":"error","message":"Tool call denied"}"#.to_string());
    ToolCallRecord {
        call_id,
        name,
        arguments,
        result,
    }
}

fn cancelled_record(tc: &serde_json::Value) -> ToolCallRecord {
    error_record(tc, ERR_TOOL_APPROVAL_CANCELLED.to_string())
}

fn extract_str<'a>(val: &'a serde_json::Value, path: &[&str]) -> &'a str {
    let mut current = val;
    for key in path {
        match current.get(key) {
            Some(v) => current = v,
            None => return "",
        }
    }
    current.as_str().unwrap_or("")
}

#[cfg(test)]
#[path = "tool_executor_tests.rs"]
mod tool_executor_tests;
