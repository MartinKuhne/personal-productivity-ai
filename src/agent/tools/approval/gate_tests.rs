//! Unit tests for `ToolApprovalGate`, `ChannelApprovalGate`, and `ToolApprovalEngine`.
//!
//! Sidecar of `gate.rs`.

use super::*;
use crate::tools::Safety;
use crate::tools::approval::rules::{
    ApprovalAction, ApprovalPolicy, ApprovalPolicyConfig, ApprovalRule, ApprovalRuleSet,
};
use std::sync::atomic::AtomicUsize;

fn make_req(name: &str, safety: Safety) -> ToolCallRequest {
    ToolCallRequest {
        call_id: "c1".into(),
        tool_name: name.into(),
        arguments: "{}".into(),
        safety,
        group: None,
        requires_user_confirmation: false,
    }
}

struct CountingGate {
    calls: Arc<AtomicUsize>,
    outcome: ApprovalOutcome,
}

impl ToolApprovalGate for CountingGate {
    fn request_approval(
        &self,
        _prompt: ApprovalPrompt,
        _cancel_flag: &AtomicBool,
    ) -> ApprovalOutcome {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.outcome.clone()
    }
}

#[test]
fn default_engine_approves_all_without_prompting() {
    let calls = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(CountingGate {
        calls: calls.clone(),
        outcome: ApprovalOutcome::Deny { reason: None },
    });
    let engine = ToolApprovalEngine::new(ApprovalPolicy::approve_all(), gate);
    let cancel = AtomicBool::new(false);

    let verdict = engine.check(&make_req("delete_lines", Safety::Mutating), &cancel);
    assert_eq!(verdict, ApprovalVerdict::Allowed);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn policy_deny_never_calls_gate() {
    let calls = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(CountingGate {
        calls: calls.clone(),
        outcome: ApprovalOutcome::ApproveOnce,
    });
    let engine = ToolApprovalEngine::new(
        ApprovalPolicy::from_rule_set(ApprovalRuleSet::DenyMutating),
        gate,
    );
    let cancel = AtomicBool::new(false);

    let verdict = engine.check(&make_req("create_note", Safety::Mutating), &cancel);
    match verdict {
        ApprovalVerdict::Denied { message } => {
            assert!(message.contains(ERR_TOOL_APPROVAL_DENIED_POLICY));
        }
        other => panic!("expected Denied, got {other:?}"),
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn approve_once_prompts_every_time() {
    let calls = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(CountingGate {
        calls: calls.clone(),
        outcome: ApprovalOutcome::ApproveOnce,
    });
    let engine = ToolApprovalEngine::new(
        ApprovalPolicy::from_rule_set(ApprovalRuleSet::AskMutating),
        gate,
    );
    let cancel = AtomicBool::new(false);
    let req = make_req("create_note", Safety::Mutating);

    assert_eq!(engine.check(&req, &cancel), ApprovalVerdict::Allowed);
    assert_eq!(engine.check(&req, &cancel), ApprovalVerdict::Allowed);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn approve_session_caches_per_tool_and_resets() {
    let calls = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(CountingGate {
        calls: calls.clone(),
        outcome: ApprovalOutcome::ApproveSession,
    });
    let engine = ToolApprovalEngine::new(
        ApprovalPolicy::from_rule_set(ApprovalRuleSet::AskMutating),
        gate,
    );
    let cancel = AtomicBool::new(false);

    assert_eq!(
        engine.check(&make_req("create_note", Safety::Mutating), &cancel),
        ApprovalVerdict::Allowed
    );
    assert_eq!(
        engine.check(&make_req("create_note", Safety::Mutating), &cancel),
        ApprovalVerdict::Allowed
    );
    assert_eq!(
        engine.check(&make_req("delete_lines", Safety::Mutating), &cancel),
        ApprovalVerdict::Allowed
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    engine.reset_session_approvals();
    assert_eq!(
        engine.check(&make_req("create_note", Safety::Mutating), &cancel),
        ApprovalVerdict::Allowed
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[test]
fn auto_deny_gate_formats_reason_and_default_message() {
    let engine_reason = ToolApprovalEngine::new(
        ApprovalPolicy::from_rule_set(ApprovalRuleSet::AskAll),
        Arc::new(AutoDenyGate::with_reason("headless mode")),
    );
    let cancel = AtomicBool::new(false);
    match engine_reason.check(&make_req("read_note", Safety::ReadOnly), &cancel) {
        ApprovalVerdict::Denied { message } => {
            assert!(message.contains(ERR_TOOL_APPROVAL_DENIED_USER));
            assert!(message.contains("headless mode"));
        }
        other => panic!("expected Denied, got {other:?}"),
    }

    let engine_plain = ToolApprovalEngine::new(
        ApprovalPolicy::from_rule_set(ApprovalRuleSet::AskAll),
        Arc::new(AutoDenyGate::new()),
    );
    match engine_plain.check(&make_req("read_note", Safety::ReadOnly), &cancel) {
        ApprovalVerdict::Denied { message } => {
            assert_eq!(message, format!("{ERR_TOOL_APPROVAL_DENIED_USER}."));
        }
        other => panic!("expected Denied, got {other:?}"),
    }
}

#[test]
fn pre_cancelled_flag_returns_cancelled_without_calling_gate() {
    let calls = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(CountingGate {
        calls: calls.clone(),
        outcome: ApprovalOutcome::ApproveOnce,
    });
    let engine =
        ToolApprovalEngine::new(ApprovalPolicy::from_rule_set(ApprovalRuleSet::AskAll), gate);
    let cancel = AtomicBool::new(true);

    assert_eq!(
        engine.check(&make_req("read_note", Safety::ReadOnly), &cancel),
        ApprovalVerdict::Cancelled
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn channel_gate_round_trips_approve_and_deny() {
    let (gate, rx) = ChannelApprovalGate::new(Duration::from_secs(5));
    let cancel = Arc::new(AtomicBool::new(false));
    let engine = Arc::new(ToolApprovalEngine::new(
        ApprovalPolicy::from_rule_set(ApprovalRuleSet::AskMutating),
        Arc::new(gate),
    ));

    let e1 = engine.clone();
    let c1 = cancel.clone();
    let handle =
        std::thread::spawn(move || e1.check(&make_req("send_email", Safety::Mutating), &c1));
    let pending = rx.recv().expect("expected approval prompt");
    assert_eq!(pending.prompt.request.tool_name, "send_email");
    pending.respond(ApprovalOutcome::Deny {
        reason: Some("wrong recipient".into()),
    });
    match handle.join().unwrap() {
        ApprovalVerdict::Denied { message } => assert!(message.contains("wrong recipient")),
        other => panic!("expected Denied, got {other:?}"),
    }
}

#[test]
fn channel_gate_fails_closed_when_pending_dropped_or_receiver_closed() {
    let (gate, rx) = ChannelApprovalGate::new(Duration::from_secs(5));
    let cancel = AtomicBool::new(false);
    let prompt = ApprovalPrompt {
        request: make_req("send_email", Safety::Mutating),
        rule: None,
        reason: None,
    };

    // Dropped unanswered pending handle -> Deny.
    let p_clone = prompt.clone();
    let g_clone = gate.clone();
    let t = std::thread::spawn(move || {
        let cancel = AtomicBool::new(false);
        g_clone.request_approval(p_clone, &cancel)
    });
    let pending = rx.recv().unwrap();
    drop(pending);
    assert_eq!(
        t.join().unwrap(),
        ApprovalOutcome::Deny {
            reason: Some(ERR_TOOL_APPROVAL_CHANNEL_CLOSED.to_string()),
        }
    );

    // Closed receiver -> Deny immediately.
    drop(rx);
    assert_eq!(
        gate.request_approval(prompt, &cancel),
        ApprovalOutcome::Deny {
            reason: Some(ERR_TOOL_APPROVAL_CHANNEL_CLOSED.to_string()),
        }
    );
}

#[test]
fn channel_gate_times_out_fail_closed() {
    let (gate, _rx) = ChannelApprovalGate::new(Duration::from_millis(60));
    let cancel = AtomicBool::new(false);
    let prompt = ApprovalPrompt {
        request: make_req("send_email", Safety::Mutating),
        rule: None,
        reason: None,
    };
    let outcome = gate.request_approval(prompt, &cancel);
    assert_eq!(
        outcome,
        ApprovalOutcome::Deny {
            reason: Some(ERR_TOOL_APPROVAL_TIMEOUT.to_string()),
        }
    );
}

#[test]
fn channel_gate_unblocks_when_cancelled() {
    let (gate, rx) = ChannelApprovalGate::new(Duration::from_secs(10));
    let cancel = Arc::new(AtomicBool::new(false));
    let c_thread = cancel.clone();
    let prompt = ApprovalPrompt {
        request: make_req("send_email", Safety::Mutating),
        rule: None,
        reason: None,
    };

    let t = std::thread::spawn(move || gate.request_approval(prompt, &c_thread));
    let _pending = rx.recv().unwrap();
    cancel.store(true, Ordering::SeqCst);

    let outcome = t.join().unwrap();
    assert_eq!(
        outcome,
        ApprovalOutcome::Deny {
            reason: Some(ERR_TOOL_APPROVAL_CANCELLED.to_string()),
        }
    );
}

#[test]
fn from_config_uses_custom_rules_and_auto_approve_default() {
    let cfg = ApprovalPolicyConfig {
        rule_set: ApprovalRuleSet::Custom,
        default_action: Some(ApprovalAction::Allow),
        rules: vec![ApprovalRule {
            name: Some("block_all_mcp".into()),
            tool: None,
            group: Some("mcp".into()),
            safety: None,
            requires_confirmation: None,
            action: ApprovalAction::Deny,
            reason: Some("no mcp".into()),
        }],
        approval_timeout_secs: None,
    };
    let engine = ToolApprovalEngine::from_config(&cfg, Arc::new(AutoApproveGate));
    let cancel = AtomicBool::new(false);

    let mut req = make_req("github/list", Safety::ReadOnly);
    req.group = Some(crate::tools::registry::groups::ToolGroupId::Mcp(
        "github".into(),
    ));
    match engine.check(&req, &cancel) {
        ApprovalVerdict::Denied { message } => assert!(message.contains("no mcp")),
        other => panic!("expected Denied, got {other:?}"),
    }
}
