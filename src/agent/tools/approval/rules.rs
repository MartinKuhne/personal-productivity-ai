//! Pure rule model and evaluator for human-in-the-loop tool-call approval.
//!
//! Supports built-in rule-set presets ([`ApprovalRuleSet`]) and custom ordered
//! rules ([`ApprovalRule`]) with first-match-wins semantics. The default preset
//! is [`ApprovalRuleSet::ApproveAll`].
//!
//! Unit tests live in the sibling `rules_tests.rs` sidecar.

use crate::tools::Safety;
use crate::tools::registry::groups::{InternalToolGroup, ToolGroupId};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Wildcard token matching zero or more characters in tool/server patterns.
const WILDCARD_ANY: char = '*';
/// Wildcard token matching any single character in tool/server patterns.
const WILDCARD_ONE: char = '?';
/// Prefix identifying MCP server matchers (e.g. `"mcp:github"` or `"mcp:*"`).
const MCP_GROUP_PREFIX: &str = "mcp:";
/// Group token matching any MCP server group.
const GROUP_MCP_ANY: &str = "mcp";
/// Group token matching any built-in internal tool group.
const GROUP_INTERNAL_ANY: &str = "internal";
/// Group token matching any tool group (internal or MCP).
const GROUP_ANY: &str = "*";

/// Action produced when a rule or preset matches a tool call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalAction {
    /// Execute the tool call immediately without prompting.
    #[default]
    Allow,
    /// Pause and request explicit human approval before executing.
    Ask,
    /// Reject the tool call immediately without prompting.
    Deny,
}

/// Built-in approval rule-set presets.
///
/// Defaults to [`ApprovalRuleSet::ApproveAll`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalRuleSet {
    /// Approve every tool call without prompting (default).
    #[default]
    ApproveAll,
    /// Allow `ReadOnly` calls; ask for `Mutating` calls (including unknown tools).
    AskMutating,
    /// Ask for tools flagged `requires_user_confirmation`, any MCP tool, any
    /// Browser tool, and mutating Email tools; allow all others.
    AskHighRisk,
    /// Ask before executing every tool call.
    AskAll,
    /// Allow `ReadOnly` calls; deny `Mutating` calls without prompting.
    DenyMutating,
    /// Evaluate only user-defined rules, falling back to `default_action` (or
    /// [`ApprovalAction::Allow`] when unset).
    Custom,
}

impl ApprovalRuleSet {
    /// Every supported preset in canonical display order.
    pub const ALL: &'static [Self] = &[
        Self::ApproveAll,
        Self::AskMutating,
        Self::AskHighRisk,
        Self::AskAll,
        Self::DenyMutating,
        Self::Custom,
    ];

    /// Stable snake_case identifier matching serde serialization.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApproveAll => "approve_all",
            Self::AskMutating => "ask_mutating",
            Self::AskHighRisk => "ask_high_risk",
            Self::AskAll => "ask_all",
            Self::DenyMutating => "deny_mutating",
            Self::Custom => "custom",
        }
    }

    /// Fallback action when no explicit or preset rule matches.
    pub fn default_action(self) -> ApprovalAction {
        match self {
            Self::ApproveAll | Self::AskMutating | Self::AskHighRisk | Self::Custom => {
                ApprovalAction::Allow
            }
            Self::AskAll => ApprovalAction::Ask,
            Self::DenyMutating => ApprovalAction::Allow,
        }
    }

    /// Evaluate the preset's built-in rule logic for `req`.
    fn evaluate_preset(self, req: &ToolCallRequest) -> Option<PolicyDecision> {
        match self {
            Self::ApproveAll => Some(PolicyDecision::Allow {
                rule: Some(self.as_str().to_string()),
            }),
            Self::AskMutating => {
                if req.safety == Safety::Mutating {
                    Some(PolicyDecision::Ask {
                        rule: Some(self.as_str().to_string()),
                        reason: Some("Tool mutates state.".to_string()),
                    })
                } else {
                    Some(PolicyDecision::Allow {
                        rule: Some(self.as_str().to_string()),
                    })
                }
            }
            Self::AskHighRisk => {
                if req.requires_user_confirmation {
                    return Some(PolicyDecision::Ask {
                        rule: Some("requires_user_confirmation".to_string()),
                        reason: Some("Tool explicitly requires user confirmation.".to_string()),
                    });
                }
                match &req.group {
                    Some(ToolGroupId::Mcp(_)) => Some(PolicyDecision::Ask {
                        rule: Some("ask_high_risk:mcp".to_string()),
                        reason: Some("External MCP tool requires approval.".to_string()),
                    }),
                    Some(ToolGroupId::Internal(InternalToolGroup::Browser)) => {
                        Some(PolicyDecision::Ask {
                            rule: Some("ask_high_risk:browser".to_string()),
                            reason: Some("Browser automation tool requires approval.".to_string()),
                        })
                    }
                    Some(ToolGroupId::Internal(InternalToolGroup::Email))
                        if req.safety == Safety::Mutating =>
                    {
                        Some(PolicyDecision::Ask {
                            rule: Some("ask_high_risk:email_mutating".to_string()),
                            reason: Some("Mutating email tool requires approval.".to_string()),
                        })
                    }
                    _ => Some(PolicyDecision::Allow {
                        rule: Some(self.as_str().to_string()),
                    }),
                }
            }
            Self::AskAll => Some(PolicyDecision::Ask {
                rule: Some(self.as_str().to_string()),
                reason: Some("Rule set requires approval for all tool calls.".to_string()),
            }),
            Self::DenyMutating => {
                if req.safety == Safety::Mutating {
                    Some(PolicyDecision::Deny {
                        rule: Some(self.as_str().to_string()),
                        reason: Some("Mutating tools are denied by rule set.".to_string()),
                    })
                } else {
                    Some(PolicyDecision::Allow {
                        rule: Some(self.as_str().to_string()),
                    })
                }
            }
            Self::Custom => None,
        }
    }
}

impl fmt::Display for ApprovalRuleSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ApprovalRuleSet {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "approve_all" => Ok(Self::ApproveAll),
            "ask_mutating" => Ok(Self::AskMutating),
            "ask_high_risk" => Ok(Self::AskHighRisk),
            "ask_all" => Ok(Self::AskAll),
            "deny_mutating" => Ok(Self::DenyMutating),
            "custom" => Ok(Self::Custom),
            other => Err(format!("Unknown approval rule set: '{other}'")),
        }
    }
}

/// Parsed matcher for [`ToolGroupId`] values in approval rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupMatcher {
    /// Matches any group (including unknown tools with `None`).
    Any,
    /// Matches any built-in internal tool group.
    AnyInternal,
    /// Matches a specific built-in internal tool group.
    Internal(InternalToolGroup),
    /// Matches any MCP server group.
    AnyMcp,
    /// Matches MCP server groups whose name matches the glob pattern.
    McpPattern(String),
}

impl GroupMatcher {
    /// Parse a group matcher expression from configuration text.
    ///
    /// Accepted forms (case-insensitive for keywords and internal group names):
    /// - `"*"` — any group
    /// - `"internal"` — any internal group
    /// - `"filesystem"`, `"web"`, `"browser"`, `"email"`, `"contacts"`,
    ///   `"calendar"`, `"csv_db"`, `"weather"`, `"trello"`, `"interaction"`
    /// - `"mcp"` — any MCP server group
    /// - `"mcp:<pattern>"` — MCP server name matching glob `<pattern>`
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        match lower.as_str() {
            GROUP_ANY => Ok(Self::Any),
            GROUP_INTERNAL_ANY => Ok(Self::AnyInternal),
            GROUP_MCP_ANY => Ok(Self::AnyMcp),
            "filesystem" => Ok(Self::Internal(InternalToolGroup::Filesystem)),
            "web" => Ok(Self::Internal(InternalToolGroup::Web)),
            "browser" => Ok(Self::Internal(InternalToolGroup::Browser)),
            "email" => Ok(Self::Internal(InternalToolGroup::Email)),
            "contacts" => Ok(Self::Internal(InternalToolGroup::Contacts)),
            "calendar" => Ok(Self::Internal(InternalToolGroup::Calendar)),
            "csv_db" | "csvdb" | "csv database" | "csv" => {
                Ok(Self::Internal(InternalToolGroup::CsvDb))
            }
            "weather" => Ok(Self::Internal(InternalToolGroup::Weather)),
            "trello" => Ok(Self::Internal(InternalToolGroup::Trello)),
            "interaction" => Ok(Self::Internal(InternalToolGroup::Interaction)),
            _ if lower.starts_with(MCP_GROUP_PREFIX) => {
                let server_pattern = trimmed[MCP_GROUP_PREFIX.len()..].trim();
                if server_pattern.is_empty() {
                    return Err("MCP group matcher must specify a server name or pattern".into());
                }
                Ok(Self::McpPattern(server_pattern.to_string()))
            }
            _ => Err(format!("Unknown tool group matcher: '{trimmed}'")),
        }
    }

    /// Return whether this matcher accepts `group`.
    pub fn matches(&self, group: Option<&ToolGroupId>) -> bool {
        match (self, group) {
            (Self::Any, _) => true,
            (Self::AnyInternal, Some(ToolGroupId::Internal(_))) => true,
            (Self::Internal(expected), Some(ToolGroupId::Internal(actual))) => expected == actual,
            (Self::AnyMcp, Some(ToolGroupId::Mcp(_))) => true,
            (Self::McpPattern(pattern), Some(ToolGroupId::Mcp(server))) => {
                wildcard_match(pattern, server)
            }
            _ => false,
        }
    }
}

/// Single declarative rule in an approval policy.
///
/// All present matcher fields are combined with logical AND. An omitted field
/// matches any value; a rule with no matcher fields acts as a catch-all.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRule {
    /// Optional human-readable identifier recorded in decisions and logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Optional tool name or `*`/`?` glob pattern (e.g. `"delete_*"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// Optional tool group matcher (e.g. `"email"`, `"mcp"`, `"mcp:github"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Optional safety classification matcher (`read_only` or `mutating`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety: Option<Safety>,
    /// Optional match against `ToolProfile::requires_user_confirmation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_confirmation: Option<bool>,
    /// Action taken when this rule matches.
    pub action: ApprovalAction,
    /// Optional explanation surfaced when prompting or denying.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl ApprovalRule {
    /// Validate any structured matcher fields in this rule.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(group) = &self.group {
            GroupMatcher::parse(group)?;
        }
        Ok(())
    }

    /// Convert into a decision using this rule's `action`, `name`, and `reason`.
    fn to_decision(&self) -> PolicyDecision {
        match self.action {
            ApprovalAction::Allow => PolicyDecision::Allow {
                rule: self.name.clone(),
            },
            ApprovalAction::Ask => PolicyDecision::Ask {
                rule: self.name.clone(),
                reason: self.reason.clone(),
            },
            ApprovalAction::Deny => PolicyDecision::Deny {
                rule: self.name.clone(),
                reason: self.reason.clone(),
            },
        }
    }
}

/// Serializable configuration for the tool-call approval engine.
///
/// Defaults to [`ApprovalRuleSet::ApproveAll`] with no custom rules.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApprovalPolicyConfig {
    /// Named built-in rule set preset (defaults to `approve_all`).
    pub rule_set: ApprovalRuleSet,
    /// Optional override for the fallback action when no rule matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_action: Option<ApprovalAction>,
    /// Custom rules evaluated in order *before* the selected preset.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<ApprovalRule>,
    /// Optional timeout (in seconds) when waiting on a human approval gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_timeout_secs: Option<u64>,
}

impl ApprovalPolicyConfig {
    /// Validate every rule in the configuration.
    pub fn validate(&self) -> Result<(), String> {
        for (idx, rule) in self.rules.iter().enumerate() {
            rule.validate().map_err(|err| {
                let label = rule.name.as_deref().unwrap_or("<unnamed>");
                format!("Invalid approval rule #{idx} ({label}): {err}")
            })?;
        }
        Ok(())
    }
}

/// Metadata describing a single tool call submitted to the policy engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallRequest {
    /// Unique tool-call identifier emitted by the LLM.
    pub call_id: String,
    /// Tool name as registered (e.g. `"create_note"` or `"srv/op"`).
    pub tool_name: String,
    /// Raw JSON arguments string emitted by the LLM.
    pub arguments: String,
    /// Safety classification (`Safety::Mutating` for unknown tools).
    pub safety: Safety,
    /// Owning tool group, if the tool exists in the registry.
    pub group: Option<ToolGroupId>,
    /// Static `ToolProfile::requires_user_confirmation` flag.
    pub requires_user_confirmation: bool,
}

/// Outcome of evaluating a [`ToolCallRequest`] against an [`ApprovalPolicy`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PolicyDecision {
    /// Execute without prompting.
    Allow {
        /// Optional rule or preset name that matched.
        rule: Option<String>,
    },
    /// Prompt the human approval gate before executing.
    Ask {
        /// Optional rule or preset name that matched.
        rule: Option<String>,
        /// Optional explanation shown to the human.
        reason: Option<String>,
    },
    /// Block execution immediately without prompting.
    Deny {
        /// Optional rule or preset name that matched.
        rule: Option<String>,
        /// Optional explanation returned to the LLM/user.
        reason: Option<String>,
    },
}

impl PolicyDecision {
    /// Returns `true` when the decision is [`PolicyDecision::Allow`].
    pub fn is_allow(&self) -> bool {
        matches!(self, Self::Allow { .. })
    }

    /// Returns `true` when the decision is [`PolicyDecision::Ask`].
    pub fn is_ask(&self) -> bool {
        matches!(self, Self::Ask { .. })
    }

    /// Returns `true` when the decision is [`PolicyDecision::Deny`].
    pub fn is_deny(&self) -> bool {
        matches!(self, Self::Deny { .. })
    }

    /// Returns the matching rule or preset identifier, if any.
    pub fn rule(&self) -> Option<&str> {
        match self {
            Self::Allow { rule } | Self::Ask { rule, .. } | Self::Deny { rule, .. } => {
                rule.as_deref()
            }
        }
    }

    /// Returns the explanation attached to `Ask` or `Deny` decisions, if any.
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Allow { .. } => None,
            Self::Ask { reason, .. } | Self::Deny { reason, .. } => reason.as_deref(),
        }
    }
}

/// Pre-compiled representation of a single [`ApprovalRule`].
#[derive(Clone, Debug)]
struct CompiledRule {
    rule: ApprovalRule,
    group_matcher: Option<GroupMatcher>,
}

impl CompiledRule {
    fn matches(&self, req: &ToolCallRequest) -> bool {
        if let Some(pattern) = &self.rule.tool
            && !wildcard_match(pattern, &req.tool_name)
        {
            return false;
        }
        if let Some(matcher) = &self.group_matcher
            && !matcher.matches(req.group.as_ref())
        {
            return false;
        }
        if let Some(safety) = self.rule.safety
            && safety != req.safety
        {
            return false;
        }
        if let Some(required) = self.rule.requires_confirmation
            && required != req.requires_user_confirmation
        {
            return false;
        }
        true
    }
}

/// Compiled, pure evaluator for tool-call approval policies.
#[derive(Clone, Debug)]
pub struct ApprovalPolicy {
    rule_set: ApprovalRuleSet,
    default_action: ApprovalAction,
    rules: Vec<CompiledRule>,
    approval_timeout_secs: Option<u64>,
}

impl Default for ApprovalPolicy {
    fn default() -> Self {
        Self::approve_all()
    }
}

impl ApprovalPolicy {
    /// Policy that approves every tool call without prompting.
    pub fn approve_all() -> Self {
        Self::from_config(&ApprovalPolicyConfig::default())
    }

    /// Policy using a built-in rule set preset with no custom overrides.
    pub fn from_rule_set(rule_set: ApprovalRuleSet) -> Self {
        Self::from_config(&ApprovalPolicyConfig {
            rule_set,
            ..Default::default()
        })
    }

    /// Validate and compile an [`ApprovalPolicyConfig`].
    pub fn try_from_config(config: &ApprovalPolicyConfig) -> Result<Self, String> {
        let mut compiled = Vec::with_capacity(config.rules.len());
        for (idx, rule) in config.rules.iter().enumerate() {
            let group_matcher = match &rule.group {
                Some(raw) => Some(GroupMatcher::parse(raw).map_err(|err| {
                    let label = rule.name.as_deref().unwrap_or("<unnamed>");
                    format!("Invalid approval rule #{idx} ({label}): {err}")
                })?),
                None => None,
            };
            compiled.push(CompiledRule {
                rule: rule.clone(),
                group_matcher,
            });
        }
        Ok(Self {
            rule_set: config.rule_set,
            default_action: config
                .default_action
                .unwrap_or_else(|| config.rule_set.default_action()),
            rules: compiled,
            approval_timeout_secs: config.approval_timeout_secs,
        })
    }

    /// Compile an [`ApprovalPolicyConfig`], logging a warning and treating any
    /// invalid group matcher as non-matching rather than panicking.
    pub fn from_config(config: &ApprovalPolicyConfig) -> Self {
        let mut compiled = Vec::with_capacity(config.rules.len());
        for (idx, rule) in config.rules.iter().enumerate() {
            let group_matcher = match &rule.group {
                Some(raw) => match GroupMatcher::parse(raw) {
                    Ok(m) => Some(m),
                    Err(err) => {
                        tracing::warn!(
                            name = "tool.approval.invalid_rule",
                            rule_index = idx,
                            rule_name = ?rule.name,
                            group = %raw,
                            error = %err,
                            "Ignoring invalid approval rule group matcher."
                        );
                        continue;
                    }
                },
                None => None,
            };
            compiled.push(CompiledRule {
                rule: rule.clone(),
                group_matcher,
            });
        }
        Self {
            rule_set: config.rule_set,
            default_action: config
                .default_action
                .unwrap_or_else(|| config.rule_set.default_action()),
            rules: compiled,
            approval_timeout_secs: config.approval_timeout_secs,
        }
    }

    /// Active rule-set preset.
    pub fn rule_set(&self) -> ApprovalRuleSet {
        self.rule_set
    }

    /// Optional approval timeout in seconds configured by the user.
    pub fn approval_timeout_secs(&self) -> Option<u64> {
        self.approval_timeout_secs
    }

    /// Evaluate `req` purely: custom rules first (first match wins), then the
    /// active preset, then `default_action`.
    pub fn evaluate(&self, req: &ToolCallRequest) -> PolicyDecision {
        for compiled in &self.rules {
            if compiled.matches(req) {
                return compiled.rule.to_decision();
            }
        }
        if let Some(decision) = self.rule_set.evaluate_preset(req) {
            return decision;
        }
        match self.default_action {
            ApprovalAction::Allow => PolicyDecision::Allow { rule: None },
            ApprovalAction::Ask => PolicyDecision::Ask {
                rule: None,
                reason: None,
            },
            ApprovalAction::Deny => PolicyDecision::Deny {
                rule: None,
                reason: None,
            },
        }
    }
}

/// Match `text` against a simple glob `pattern` supporting `*` (zero or more
/// characters) and `?` (any single character). Case-sensitive.
pub(crate) fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == WILDCARD_ONE || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == WILDCARD_ANY {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == WILDCARD_ANY {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
