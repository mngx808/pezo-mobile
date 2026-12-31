use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::tools::ToolCall;

/// Classification of a tool call's operational risk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Safe,
    Moderate,
    Destructive,
}

impl std::fmt::Display for RiskLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RiskLevel::Safe => write!(f, "safe"),
            RiskLevel::Moderate => write!(f, "moderate"),
            RiskLevel::Destructive => write!(f, "destructive"),
        }
    }
}

/// Output of evaluating a tool call against the Safety Gate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafetyAssessment {
    pub risk: RiskLevel,
    pub requires_approval: bool,
    pub reason: String,
}

/// Decision returned by an approval policy when `requires_approval` is true.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    Approved,
    Rejected,
    /// Defer decision by persisting a pending approval record and pausing at checkpoint.
    PauseForAsyncApproval,
}

/// Strategy for handling actions that require explicit human-in-the-loop approval.
#[derive(Clone)]
pub enum ApprovalPolicy {
    /// Persist pending approval in `pezo_brain.db` and pause the task (used by HTTP API).
    PersistAndPause,
    /// Automatically reject any approval-gated action (safe default for unattended runs).
    AutoDeny,
    /// Interactive callback (used by CLI to prompt `[y/N]`).
    Interactive(Arc<dyn Fn(&SafetyAssessment, &ToolCall) -> bool + Send + Sync>),
}

impl ApprovalPolicy {
    pub fn decide(&self, assessment: &SafetyAssessment, call: &ToolCall) -> ApprovalDecision {
        match self {
            ApprovalPolicy::PersistAndPause => ApprovalDecision::PauseForAsyncApproval,
            ApprovalPolicy::AutoDeny => ApprovalDecision::Rejected,
            ApprovalPolicy::Interactive(cb) => {
                if cb(assessment, call) {
                    ApprovalDecision::Approved
                } else {
                    ApprovalDecision::Rejected
                }
            }
        }
    }
}

/// Evaluates file and shell tool calls to enforce the mandatory Safety Gate:
/// read/search operations run automatically, while destructive actions (deleting files,
/// sensitive/non-allowlisted shell commands) require explicit user approval.
#[derive(Debug, Clone)]
pub struct SafetyGate {
    /// When true, `write_file` also prompts for explicit approval.
    pub require_approval_for_writes: bool,
}

impl Default for SafetyGate {
    fn default() -> Self {
        Self {
            require_approval_for_writes: false,
        }
    }
}

impl SafetyGate {
    pub fn new(require_approval_for_writes: bool) -> Self {
        Self {
            require_approval_for_writes,
        }
    }

    pub fn assess(&self, call: &ToolCall) -> SafetyAssessment {
        match call {
            ToolCall::ReadFile { .. }
            | ToolCall::ListDir { .. }
            | ToolCall::SearchFiles { .. }
            | ToolCall::WebFetch { .. } => SafetyAssessment {
                risk: RiskLevel::Safe,
                requires_approval: false,
                reason: "Read-only inspection/fetch is auto-approved (SSRF & workspace boundaries enforced)".to_string(),
            },
            ToolCall::WriteFile { path, .. } => SafetyAssessment {
                risk: RiskLevel::Moderate,
                requires_approval: self.require_approval_for_writes,
                reason: format!("Writes file inside workspace: {path}"),
            },
            ToolCall::DeleteFile { path } => SafetyAssessment {
                risk: RiskLevel::Destructive,
                requires_approval: true,
                reason: format!("Deleting file '{path}' is destructive and requires explicit approval"),
            },
            ToolCall::RunShell { command } => self.assess_shell(command),
            ToolCall::McpCall {
                server_id,
                tool_name,
                ..
            } => self.assess_mcp_call(server_id, tool_name),
        }
    }

    fn assess_mcp_call(&self, server_id: &str, tool_name: &str) -> SafetyAssessment {
        let lower = tool_name.to_lowercase();
        let is_destructive = [
            "delete", "remove", "drop", "destroy", "purge", "erase", "kill", "exec", "shell",
            "push", "force", "reset", "send", "publish",
        ]
        .iter()
        .any(|kw| lower.contains(kw));

        if is_destructive {
            return SafetyAssessment {
                risk: RiskLevel::Destructive,
                requires_approval: true,
                reason: format!(
                    "MCP tool '{server_id}/{tool_name}' may perform destructive or external side-effects and requires explicit approval"
                ),
            };
        }

        let is_readonly = [
            "read", "list", "get", "search", "find", "fetch", "query", "describe", "inspect",
            "echo", "status", "ping", "show", "view",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix) || lower.contains(&format!("_{prefix}")));

        if is_readonly {
            SafetyAssessment {
                risk: RiskLevel::Safe,
                requires_approval: false,
                reason: format!("Read-only MCP tool '{server_id}/{tool_name}' is auto-approved"),
            }
        } else {
            SafetyAssessment {
                risk: RiskLevel::Moderate,
                requires_approval: self.require_approval_for_writes,
                reason: format!("MCP tool '{server_id}/{tool_name}' executes inside an isolated sandbox"),
            }
        }
    }

    fn assess_shell(&self, command: &str) -> SafetyAssessment {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return SafetyAssessment {
                risk: RiskLevel::Destructive,
                requires_approval: true,
                reason: "Empty shell command requires review".to_string(),
            };
        }

        // Any shell chaining, redirection, piping, or subshell expansion requires approval.
        const SHELL_META: &[&str] = &[";", "&&", "||", "|", ">", "<", "$(", "`", "\n", "\r"];
        if SHELL_META.iter().any(|m| trimmed.contains(m)) {
            return SafetyAssessment {
                risk: RiskLevel::Destructive,
                requires_approval: true,
                reason: format!(
                    "Shell command contains chaining/redirection/subshell operators: '{trimmed}'"
                ),
            };
        }

        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        let bin = parts[0];

        // Explicit safe read-only allowlist.
        let is_safe_readonly = match bin {
            "ls" | "pwd" | "echo" | "cat" | "head" | "tail" | "wc" | "whoami" | "uname"
            | "date" | "rg" => true,
            "git" => matches!(
                parts.get(1).copied(),
                Some("status" | "log" | "diff" | "branch" | "show" | "rev-parse")
            ),
            "cargo" | "rustc" => matches!(parts.get(1).copied(), Some("--version" | "-V")),
            "find" => !parts.iter().any(|p| *p == "-delete" || *p == "-exec" || *p == "-execdir"),
            _ => false,
        };

        if is_safe_readonly {
            SafetyAssessment {
                risk: RiskLevel::Safe,
                requires_approval: false,
                reason: format!("Allowlisted read-only shell command: '{bin}'"),
            }
        } else {
            SafetyAssessment {
                risk: RiskLevel::Destructive,
                requires_approval: true,
                reason: format!(
                    "Shell command '{trimmed}' is not in the read-only allowlist and requires explicit user approval"
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_reads_as_safe_and_deletes_as_destructive() {
        let gate = SafetyGate::default();

        let read = gate.assess(&ToolCall::ReadFile {
            path: "README.md".into(),
        });
        assert_eq!(read.risk, RiskLevel::Safe);
        assert!(!read.requires_approval);

        let del = gate.assess(&ToolCall::DeleteFile {
            path: "important.txt".into(),
        });
        assert_eq!(del.risk, RiskLevel::Destructive);
        assert!(del.requires_approval);
    }

    #[test]
    fn shell_gate_allows_readonly_and_blocks_destructive_or_chained() {
        let gate = SafetyGate::default();

        assert!(!gate
            .assess(&ToolCall::RunShell {
                command: "git status".into()
            })
            .requires_approval);

        assert!(gate
            .assess(&ToolCall::RunShell {
                command: "rm -rf /tmp/foo".into()
            })
            .requires_approval);

        assert!(gate
            .assess(&ToolCall::RunShell {
                command: "ls && rm foo".into()
            })
            .requires_approval);

        assert!(gate
            .assess(&ToolCall::RunShell {
                command: "find . -delete".into()
            })
            .requires_approval);
    }
}
