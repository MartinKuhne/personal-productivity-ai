//! Human-in-the-loop approval gate trait, built-in gate implementations, and
//! stateful [`ToolApprovalEngine`] with session-scoped approval caching.
//!
//! Unit tests live in the sibling `gate_tests.rs` sidecar.

use super::rules::{ApprovalPolicy, ApprovalPolicyConfig, PolicyDecision, ToolCallRequest};
use crate::strings::{
    ERR_TOOL_APPROVAL_CANCELLED, ERR_TOOL_APPROVAL_CHANNEL_CLOSED, ERR_TOOL_APPROVAL_DENIED_POLICY,
    ERR_TOOL_APPROVAL_DENIED_USER, ERR_TOOL_APPROVAL_TIMEOUT,
};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Default maximum wait time for a human approval response before failing closed.
pub const DEFAULT_APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);

/// Polling interval for checking `cancel_flag` and timeout while waiting on a
/// [`ChannelApprovalGate`] responder.
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Human response returned by a [`ToolApprovalGate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovalOutcome {
    /// Approve only this single invocation.
    ApproveOnce,
    /// Approve this invocation and remember the tool name for the current session.
    ApproveSession,
    /// Deny this invocation, optionally providing a reason.
    Deny {
        /// Optional human-supplied explanation.
        reason: Option<String>,
    },
}

/// Prompt payload delivered to a [`ToolApprovalGate`] when policy yields
/// [`PolicyDecision::Ask`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalPrompt {
    /// Metadata for the tool call awaiting approval.
    pub request: ToolCallRequest,
    /// Name of the rule or preset that triggered approval, if any.
    pub rule: Option<String>,
    /// Optional human-readable explanation of why approval is requested.
    pub reason: Option<String>,
}

/// Final verdict produced by [`ToolApprovalEngine::check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovalVerdict {
    /// Proceed with executing the tool call.
    Allowed,
    /// Block execution and return `message` as the tool error response.
    Denied {
        /// User- and LLM-facing explanation of the denial.
        message: String,
    },
    /// The session was cancelled before or while awaiting approval.
    Cancelled,
}

/// Boundary trait decoupling the approval engine from a UI, bot, or CLI prompt.
pub trait ToolApprovalGate: Send + Sync {
    /// Request a human decision for `prompt`. Implementations SHOULD honor
    /// `cancel_flag` so aborting a session unblocks any pending wait.
    fn request_approval(&self, prompt: ApprovalPrompt, cancel_flag: &AtomicBool)
    -> ApprovalOutcome;
}

/// Default gate that immediately approves every prompt.
#[derive(Clone, Copy, Debug, Default)]
pub struct AutoApproveGate;

impl ToolApprovalGate for AutoApproveGate {
    fn request_approval(
        &self,
        _prompt: ApprovalPrompt,
        _cancel_flag: &AtomicBool,
    ) -> ApprovalOutcome {
        ApprovalOutcome::ApproveOnce
    }
}

/// Gate that immediately denies every prompt (useful for unattended or restricted runs).
#[derive(Clone, Debug, Default)]
pub struct AutoDenyGate {
    reason: Option<String>,
}

impl AutoDenyGate {
    /// Create a gate denying with no custom reason.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a gate denying with an explicit `reason`.
    pub fn with_reason(reason: impl Into<String>) -> Self {
        Self {
            reason: Some(reason.into()),
        }
    }
}

impl ToolApprovalGate for AutoDenyGate {
    fn request_approval(
        &self,
        _prompt: ApprovalPrompt,
        _cancel_flag: &AtomicBool,
    ) -> ApprovalOutcome {
        ApprovalOutcome::Deny {
            reason: self.reason.clone(),
        }
    }
}

/// One pending approval delivered by [`ChannelApprovalGate`].
///
/// Dropping this handle without calling [`PendingApproval::respond`] fails
/// closed as [`ApprovalOutcome::Deny`].
#[derive(Debug)]
pub struct PendingApproval {
    /// Details of the tool call awaiting approval.
    pub prompt: ApprovalPrompt,
    responder: mpsc::SyncSender<ApprovalOutcome>,
}

impl PendingApproval {
    /// Send the human decision back to the waiting approval engine.
    pub fn respond(self, outcome: ApprovalOutcome) {
        let _ = self.responder.try_send(outcome);
    }
}

/// Channel-backed [`ToolApprovalGate`] suitable for async UIs, bots, or CLIs.
///
/// Fails closed (returns [`ApprovalOutcome::Deny`]) when the receiver is
/// disconnected, the pending handle is dropped unanswered, or `timeout` elapses.
#[derive(Clone, Debug)]
pub struct ChannelApprovalGate {
    tx: mpsc::Sender<PendingApproval>,
    timeout: Duration,
}

impl ChannelApprovalGate {
    /// Construct a gate and return the receiving end for the host consumer.
    pub fn new(timeout: Duration) -> (Self, mpsc::Receiver<PendingApproval>) {
        let (tx, rx) = mpsc::channel();
        (Self { tx, timeout }, rx)
    }

    /// Construct a gate around an existing sender.
    pub fn with_sender(tx: mpsc::Sender<PendingApproval>, timeout: Duration) -> Self {
        Self { tx, timeout }
    }
}

impl ToolApprovalGate for ChannelApprovalGate {
    fn request_approval(
        &self,
        prompt: ApprovalPrompt,
        cancel_flag: &AtomicBool,
    ) -> ApprovalOutcome {
        if cancel_flag.load(Ordering::SeqCst) {
            return ApprovalOutcome::Deny {
                reason: Some(ERR_TOOL_APPROVAL_CANCELLED.to_string()),
            };
        }

        let (resp_tx, resp_rx) = mpsc::sync_channel(1);
        let pending = PendingApproval {
            prompt,
            responder: resp_tx,
        };
        if self.tx.send(pending).is_err() {
            return ApprovalOutcome::Deny {
                reason: Some(ERR_TOOL_APPROVAL_CHANNEL_CLOSED.to_string()),
            };
        }

        let deadline = Instant::now() + self.timeout;
        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                return ApprovalOutcome::Deny {
                    reason: Some(ERR_TOOL_APPROVAL_CANCELLED.to_string()),
                };
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return ApprovalOutcome::Deny {
                    reason: Some(ERR_TOOL_APPROVAL_TIMEOUT.to_string()),
                };
            }
            let wait = remaining.min(CANCEL_POLL_INTERVAL);
            match resp_rx.recv_timeout(wait) {
                Ok(outcome) => return outcome,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return ApprovalOutcome::Deny {
                        reason: Some(ERR_TOOL_APPROVAL_CHANNEL_CLOSED.to_string()),
                    };
                }
            }
        }
    }
}

/// Coordinates policy evaluation, human approval prompts, and session-scoped
/// remembered approvals.
pub struct ToolApprovalEngine {
    policy: ApprovalPolicy,
    gate: Arc<dyn ToolApprovalGate>,
    session_approved: Mutex<HashSet<String>>,
}

impl std::fmt::Debug for ToolApprovalEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolApprovalEngine")
            .field("policy", &self.policy)
            .field("gate", &"<dyn ToolApprovalGate>")
            .finish()
    }
}

impl Default for ToolApprovalEngine {
    fn default() -> Self {
        Self::approve_all()
    }
}

impl ToolApprovalEngine {
    /// Engine defaulting to [`ApprovalPolicy::approve_all`] and [`AutoApproveGate`].
    pub fn approve_all() -> Self {
        Self::new(ApprovalPolicy::approve_all(), Arc::new(AutoApproveGate))
    }

    /// Build an engine from a compiled [`ApprovalPolicy`] and gate.
    pub fn new(policy: ApprovalPolicy, gate: Arc<dyn ToolApprovalGate>) -> Self {
        Self {
            policy,
            gate,
            session_approved: Mutex::new(HashSet::new()),
        }
    }

    /// Build an engine from serialized [`ApprovalPolicyConfig`] and gate.
    pub fn from_config(config: &ApprovalPolicyConfig, gate: Arc<dyn ToolApprovalGate>) -> Self {
        Self::new(ApprovalPolicy::from_config(config), gate)
    }

    /// Reference to the compiled approval policy.
    pub fn policy(&self) -> &ApprovalPolicy {
        &self.policy
    }

    /// Clear all tool names remembered via [`ApprovalOutcome::ApproveSession`].
    pub fn reset_session_approvals(&self) {
        if let Ok(mut guard) = self.session_approved.lock() {
            guard.clear();
        }
    }

    /// Evaluate `req`, prompting the gate when policy yields
    /// [`PolicyDecision::Ask`], and return the final [`ApprovalVerdict`].
    pub fn check(&self, req: &ToolCallRequest, cancel_flag: &AtomicBool) -> ApprovalVerdict {
        if cancel_flag.load(Ordering::SeqCst) {
            return ApprovalVerdict::Cancelled;
        }

        let decision = self.policy.evaluate(req);
        match decision {
            PolicyDecision::Allow { rule } => {
                tracing::debug!(
                    name = "tool.approval.decision",
                    tool = %req.tool_name,
                    safety = ?req.safety,
                    decision = "allow",
                    rule = ?rule,
                    "Tool call allowed by policy."
                );
                ApprovalVerdict::Allowed
            }
            PolicyDecision::Deny { rule, reason } => {
                let message = format_denial(ERR_TOOL_APPROVAL_DENIED_POLICY, reason.as_deref());
                tracing::warn!(
                    name = "tool.approval.denied",
                    tool = %req.tool_name,
                    safety = ?req.safety,
                    decision = "deny",
                    rule = ?rule,
                    "Tool call denied by policy."
                );
                ApprovalVerdict::Denied { message }
            }
            PolicyDecision::Ask { rule, reason } => {
                if self.is_session_approved(&req.tool_name) {
                    tracing::info!(
                        name = "tool.approval.session_cached",
                        tool = %req.tool_name,
                        rule = ?rule,
                        "Tool call allowed by session approval cache."
                    );
                    return ApprovalVerdict::Allowed;
                }

                tracing::info!(
                    name = "tool.approval.requested",
                    tool = %req.tool_name,
                    safety = ?req.safety,
                    rule = ?rule,
                    "Requesting human approval for tool call."
                );
                let prompt = ApprovalPrompt {
                    request: req.clone(),
                    rule: rule.clone(),
                    reason,
                };
                let outcome = self.gate.request_approval(prompt, cancel_flag);
                if cancel_flag.load(Ordering::SeqCst) {
                    tracing::info!(
                        name = "tool.approval.cancelled",
                        tool = %req.tool_name,
                        "Tool call approval cancelled."
                    );
                    return ApprovalVerdict::Cancelled;
                }

                match outcome {
                    ApprovalOutcome::ApproveOnce => {
                        tracing::info!(
                            name = "tool.approval.resolved",
                            tool = %req.tool_name,
                            outcome = "approve_once",
                            "Tool call approved once."
                        );
                        ApprovalVerdict::Allowed
                    }
                    ApprovalOutcome::ApproveSession => {
                        self.remember_session_approval(&req.tool_name);
                        tracing::info!(
                            name = "tool.approval.resolved",
                            tool = %req.tool_name,
                            outcome = "approve_session",
                            "Tool call approved for session."
                        );
                        ApprovalVerdict::Allowed
                    }
                    ApprovalOutcome::Deny { reason } => {
                        let message =
                            format_denial(ERR_TOOL_APPROVAL_DENIED_USER, reason.as_deref());
                        tracing::warn!(
                            name = "tool.approval.denied",
                            tool = %req.tool_name,
                            outcome = "deny",
                            rule = ?rule,
                            "Tool call denied by approval gate."
                        );
                        ApprovalVerdict::Denied { message }
                    }
                }
            }
        }
    }

    fn is_session_approved(&self, tool_name: &str) -> bool {
        self.session_approved
            .lock()
            .map(|guard| guard.contains(tool_name))
            .unwrap_or(false)
    }

    fn remember_session_approval(&self, tool_name: &str) {
        if let Ok(mut guard) = self.session_approved.lock() {
            guard.insert(tool_name.to_string());
        }
    }
}

fn format_denial(prefix: &str, reason: Option<&str>) -> String {
    match reason.map(str::trim).filter(|s| !s.is_empty()) {
        Some(detail) => format!("{prefix}: {detail}"),
        None => format!("{prefix}."),
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
