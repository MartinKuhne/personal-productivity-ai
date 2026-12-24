//! Unit tests for approval rules, presets, matchers, and config serialization.
//!
//! Sidecar of `rules.rs`.

use super::*;

fn make_req(
    tool_name: &str,
    safety: Safety,
    group: Option<ToolGroupId>,
    requires_user_confirmation: bool,
) -> ToolCallRequest {
    ToolCallRequest {
        call_id: "call_1".to_string(),
        tool_name: tool_name.to_string(),
        arguments: "{}".to_string(),
        safety,
        group,
        requires_user_confirmation,
    }
}

#[test]
fn default_config_is_approve_all() {
    let cfg = ApprovalPolicyConfig::default();
    assert_eq!(cfg.rule_set, ApprovalRuleSet::ApproveAll);
    assert!(cfg.default_action.is_none());
    assert!(cfg.rules.is_empty());

    let policy = ApprovalPolicy::default();
    let req = make_req(
        "send_email",
        Safety::Mutating,
        Some(ToolGroupId::Internal(InternalToolGroup::Email)),
        true,
    );
    let decision = policy.evaluate(&req);
    assert!(decision.is_allow());
    assert_eq!(decision.rule(), Some("approve_all"));
    assert_eq!(decision.reason(), None);
}

#[test]
fn ask_mutating_allows_read_only_and_asks_mutating() {
    let policy = ApprovalPolicy::from_rule_set(ApprovalRuleSet::AskMutating);
    let ro = make_req(
        "read_note",
        Safety::ReadOnly,
        Some(ToolGroupId::Internal(InternalToolGroup::Filesystem)),
        false,
    );
    let rw = make_req(
        "create_note",
        Safety::Mutating,
        Some(ToolGroupId::Internal(InternalToolGroup::Filesystem)),
        false,
    );
    let unknown = make_req("mystery_tool", Safety::Mutating, None, false);

    assert!(policy.evaluate(&ro).is_allow());
    assert!(policy.evaluate(&rw).is_ask());
    assert!(policy.evaluate(&unknown).is_ask());
}

#[test]
fn ask_high_risk_gates_confirmation_mcp_browser_and_mutating_email() {
    let policy = ApprovalPolicy::from_rule_set(ApprovalRuleSet::AskHighRisk);

    let flagged = make_req(
        "custom_op",
        Safety::ReadOnly,
        Some(ToolGroupId::Internal(InternalToolGroup::Filesystem)),
        true,
    );
    let mcp = make_req(
        "github/create_issue",
        Safety::ReadOnly,
        Some(ToolGroupId::Mcp("github".into())),
        false,
    );
    let browser = make_req(
        "browser_click",
        Safety::Mutating,
        Some(ToolGroupId::Internal(InternalToolGroup::Browser)),
        false,
    );
    let email_write = make_req(
        "send_email",
        Safety::Mutating,
        Some(ToolGroupId::Internal(InternalToolGroup::Email)),
        false,
    );
    let email_read = make_req(
        "search_email",
        Safety::ReadOnly,
        Some(ToolGroupId::Internal(InternalToolGroup::Email)),
        false,
    );
    let fs_write = make_req(
        "create_note",
        Safety::Mutating,
        Some(ToolGroupId::Internal(InternalToolGroup::Filesystem)),
        false,
    );

    assert_eq!(
        policy.evaluate(&flagged).rule(),
        Some("requires_user_confirmation")
    );
    assert!(policy.evaluate(&mcp).is_ask());
    assert_eq!(policy.evaluate(&mcp).rule(), Some("ask_high_risk:mcp"));
    assert!(policy.evaluate(&browser).is_ask());
    assert_eq!(
        policy.evaluate(&browser).rule(),
        Some("ask_high_risk:browser")
    );
    assert!(policy.evaluate(&email_write).is_ask());
    assert_eq!(
        policy.evaluate(&email_write).rule(),
        Some("ask_high_risk:email_mutating")
    );
    assert!(policy.evaluate(&email_read).is_allow());
    assert!(policy.evaluate(&fs_write).is_allow());
}

#[test]
fn ask_all_and_deny_mutating_behave_as_documented() {
    let ask_all = ApprovalPolicy::from_rule_set(ApprovalRuleSet::AskAll);
    let ro = make_req(
        "read_note",
        Safety::ReadOnly,
        Some(ToolGroupId::Internal(InternalToolGroup::Filesystem)),
        false,
    );
    let rw = make_req("delete_lines", Safety::Mutating, None, false);

    assert!(ask_all.evaluate(&ro).is_ask());
    assert!(ask_all.evaluate(&rw).is_ask());

    let deny_mut = ApprovalPolicy::from_rule_set(ApprovalRuleSet::DenyMutating);
    assert!(deny_mut.evaluate(&ro).is_allow());
    let denied = deny_mut.evaluate(&rw);
    assert!(denied.is_deny());
    assert!(denied.reason().is_some());
}

#[test]
fn custom_rules_override_preset_and_use_first_match_wins() {
    let cfg = ApprovalPolicyConfig {
        rule_set: ApprovalRuleSet::AskMutating,
        default_action: None,
        rules: vec![
            ApprovalRule {
                name: Some("allow_create_note".into()),
                tool: Some("create_note".into()),
                group: None,
                safety: Some(Safety::Mutating),
                requires_confirmation: None,
                action: ApprovalAction::Allow,
                reason: None,
            },
            ApprovalRule {
                name: Some("deny_deletes".into()),
                tool: Some("delete_*".into()),
                group: None,
                safety: None,
                requires_confirmation: None,
                action: ApprovalAction::Deny,
                reason: Some("destructive".into()),
            },
            ApprovalRule {
                name: Some("fallback_allow_deletes".into()),
                tool: Some("delete_*".into()),
                group: None,
                safety: None,
                requires_confirmation: None,
                action: ApprovalAction::Allow,
                reason: None,
            },
        ],
        approval_timeout_secs: Some(45),
    };

    let policy = ApprovalPolicy::try_from_config(&cfg).expect("valid config");
    assert_eq!(policy.approval_timeout_secs(), Some(45));

    let create_note = make_req("create_note", Safety::Mutating, None, false);
    assert!(policy.evaluate(&create_note).is_allow());
    assert_eq!(
        policy.evaluate(&create_note).rule(),
        Some("allow_create_note")
    );

    let delete_lines = make_req("delete_lines", Safety::Mutating, None, false);
    let d = policy.evaluate(&delete_lines);
    assert!(d.is_deny());
    assert_eq!(d.rule(), Some("deny_deletes"));
    assert_eq!(d.reason(), Some("destructive"));

    let other_mut = make_req("patch_note", Safety::Mutating, None, false);
    assert!(policy.evaluate(&other_mut).is_ask());
}

#[test]
fn custom_rule_set_uses_default_action_when_no_rule_matches() {
    let cfg = ApprovalPolicyConfig {
        rule_set: ApprovalRuleSet::Custom,
        default_action: Some(ApprovalAction::Deny),
        rules: vec![ApprovalRule {
            name: Some("only_read_fs".into()),
            tool: None,
            group: Some("filesystem".into()),
            safety: Some(Safety::ReadOnly),
            requires_confirmation: None,
            action: ApprovalAction::Allow,
            reason: None,
        }],
        approval_timeout_secs: None,
    };

    let policy = ApprovalPolicy::try_from_config(&cfg).expect("valid");
    let fs_ro = make_req(
        "read_note",
        Safety::ReadOnly,
        Some(ToolGroupId::Internal(InternalToolGroup::Filesystem)),
        false,
    );
    let fs_rw = make_req(
        "create_note",
        Safety::Mutating,
        Some(ToolGroupId::Internal(InternalToolGroup::Filesystem)),
        false,
    );
    assert!(policy.evaluate(&fs_ro).is_allow());
    assert!(policy.evaluate(&fs_rw).is_deny());
}

#[test]
fn custom_rule_set_without_default_action_defaults_to_allow() {
    let cfg = ApprovalPolicyConfig {
        rule_set: ApprovalRuleSet::Custom,
        default_action: None,
        rules: vec![],
        approval_timeout_secs: None,
    };
    let policy = ApprovalPolicy::try_from_config(&cfg).unwrap();
    let req = make_req("anything", Safety::Mutating, None, false);
    assert!(policy.evaluate(&req).is_allow());
}

#[test]
fn group_matcher_parses_internal_mcp_and_wildcards() {
    assert!(GroupMatcher::parse("*").unwrap().matches(None));
    assert!(
        GroupMatcher::parse("internal")
            .unwrap()
            .matches(Some(&ToolGroupId::Internal(InternalToolGroup::Web)))
    );
    assert!(
        !GroupMatcher::parse("internal")
            .unwrap()
            .matches(Some(&ToolGroupId::Mcp("srv".into())))
    );
    assert!(
        GroupMatcher::parse("csv_db")
            .unwrap()
            .matches(Some(&ToolGroupId::Internal(InternalToolGroup::CsvDb)))
    );
    assert!(
        GroupMatcher::parse("CSV Database")
            .unwrap()
            .matches(Some(&ToolGroupId::Internal(InternalToolGroup::CsvDb)))
    );
    assert!(
        GroupMatcher::parse("interaction")
            .unwrap()
            .matches(Some(&ToolGroupId::Internal(InternalToolGroup::Interaction)))
    );
    assert!(
        GroupMatcher::parse("mcp")
            .unwrap()
            .matches(Some(&ToolGroupId::Mcp("any".into())))
    );
    let gh = GroupMatcher::parse("mcp:git*").unwrap();
    assert!(gh.matches(Some(&ToolGroupId::Mcp("github".into()))));
    assert!(!gh.matches(Some(&ToolGroupId::Mcp("slack".into()))));

    assert!(GroupMatcher::parse("mcp:").is_err());
    assert!(GroupMatcher::parse("nonexistent_group").is_err());
}

#[test]
fn invalid_group_rule_fails_validate_and_is_ignored_in_from_config() {
    let cfg = ApprovalPolicyConfig {
        rule_set: ApprovalRuleSet::ApproveAll,
        default_action: None,
        rules: vec![ApprovalRule {
            name: Some("bad".into()),
            tool: None,
            group: Some("not_a_group".into()),
            safety: None,
            requires_confirmation: None,
            action: ApprovalAction::Deny,
            reason: None,
        }],
        approval_timeout_secs: None,
    };

    assert!(cfg.validate().is_err());
    assert!(ApprovalPolicy::try_from_config(&cfg).is_err());

    // Infallible from_config skips the broken rule instead of panicking.
    let policy = ApprovalPolicy::from_config(&cfg);
    let req = make_req("read_note", Safety::ReadOnly, None, false);
    assert!(policy.evaluate(&req).is_allow());
}

#[test]
fn rule_set_display_and_from_str_round_trip() {
    for preset in ApprovalRuleSet::ALL {
        let s = preset.to_string();
        assert_eq!(ApprovalRuleSet::from_str(&s).unwrap(), *preset);
        assert_eq!(
            ApprovalRuleSet::from_str(&s.to_ascii_uppercase()).unwrap(),
            *preset
        );
    }
    assert!(ApprovalRuleSet::from_str("bogus").is_err());
}

#[test]
fn yaml_round_trip_and_empty_yaml_defaults_to_approve_all() {
    let empty: ApprovalPolicyConfig = serde_norway::from_str("{}").unwrap();
    assert_eq!(empty, ApprovalPolicyConfig::default());

    let yaml = r#"
rule_set: ask_high_risk
default_action: ask
approval_timeout_secs: 120
rules:
  - name: block_js
    tool: "browser_evaluate_*"
    group: browser
    safety: mutating
    requires_confirmation: true
    action: deny
    reason: "Arbitrary JS disabled"
"#;
    let parsed: ApprovalPolicyConfig = serde_norway::from_str(yaml).unwrap();
    assert_eq!(parsed.rule_set, ApprovalRuleSet::AskHighRisk);
    assert_eq!(parsed.default_action, Some(ApprovalAction::Ask));
    assert_eq!(parsed.approval_timeout_secs, Some(120));
    assert_eq!(parsed.rules.len(), 1);
    assert!(parsed.validate().is_ok());

    let reserialized = serde_norway::to_string(&parsed).unwrap();
    let reparsed: ApprovalPolicyConfig = serde_norway::from_str(&reserialized).unwrap();
    assert_eq!(reparsed, parsed);
}

#[test]
fn wildcard_match_covers_edge_cases() {
    assert!(wildcard_match("", ""));
    assert!(!wildcard_match("", "a"));
    assert!(wildcard_match("*", ""));
    assert!(wildcard_match("*", "anything"));
    assert!(wildcard_match("delete_*", "delete_lines"));
    assert!(wildcard_match("delete_*", "delete_"));
    assert!(!wildcard_match("delete_*", "read_lines"));
    assert!(wildcard_match("a?c", "abc"));
    assert!(!wildcard_match("a?c", "ac"));
    assert!(wildcard_match("*email*", "send_email_now"));
    assert!(wildcard_match("a**b", "axxxb"));
}

#[test]
fn requires_confirmation_matcher_filters_precisely() {
    let cfg = ApprovalPolicyConfig {
        rule_set: ApprovalRuleSet::ApproveAll,
        default_action: None,
        rules: vec![ApprovalRule {
            name: Some("confirm_flagged".into()),
            tool: None,
            group: None,
            safety: None,
            requires_confirmation: Some(true),
            action: ApprovalAction::Ask,
            reason: Some("flagged".into()),
        }],
        approval_timeout_secs: None,
    };
    let policy = ApprovalPolicy::try_from_config(&cfg).unwrap();
    assert!(
        policy
            .evaluate(&make_req("op", Safety::ReadOnly, None, true))
            .is_ask()
    );
    assert!(
        policy
            .evaluate(&make_req("op", Safety::Mutating, None, false))
            .is_allow()
    );
}
