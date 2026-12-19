//! Human-in-the-loop tool-call approval policy engine.
//!
//! Decouples rule evaluation ([`rules`]) from human interaction ([`gate`]) so
//! callers can configure built-in or custom rule sets while defaulting to
//! [`ApprovalRuleSet::ApproveAll`].
//!
//! Write-path permission checks (e.g. PDF-backed Markdown protection) remain in
//! [`crate::tools::policy`].

pub mod gate;
pub mod rules;

pub use gate::{
    ApprovalOutcome, ApprovalPrompt, ApprovalVerdict, AutoApproveGate, AutoDenyGate,
    ChannelApprovalGate, DEFAULT_APPROVAL_TIMEOUT, PendingApproval, ToolApprovalEngine,
    ToolApprovalGate,
};
pub use rules::{
    ApprovalAction, ApprovalPolicy, ApprovalPolicyConfig, ApprovalRule, ApprovalRuleSet,
    GroupMatcher, PolicyDecision, ToolCallRequest,
};
