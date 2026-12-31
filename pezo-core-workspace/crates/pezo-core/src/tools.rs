use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::process::Command;
use walkdir::WalkDir;

use crate::error::{PezoError, Result};

const MAX_OUTPUT_BYTES: usize = 32 * 1024;

/// Built-in v0.1 tools executed by `pezo-core`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum ToolCall {
    ReadFile {
        path: String,
    },
    WriteFile {
        path: String,
        content: String,
    },
    DeleteFile {
        path: String,
    },
    ListDir {
        #[serde(default = "default_dot")]
        path: String,
        #[serde(default = "default_depth")]
        max_depth: usize,
    },
    SearchFiles {
        query: String,
        #[serde(default = "default_dot")]
        path: String,
    },
    RunShell {
        command: String,
    },
    McpCall {
        server_id: String,
        tool_name: String,
        #[serde(default)]
        arguments: Value,
    },
    WebFetch {
        url: String,
        #[serde(default)]
        render_js: bool,
    },
}

fn default_dot() -> String {
    ".".to_string()
}

fn default_depth() -> usize {
    3
}

impl ToolCall {
    pub fn tool_name(&self) -> &'static str {
        match self {
            ToolCall::ReadFile { .. } => "read_file",
            ToolCall::WriteFile { .. } => "write_file",
            ToolCall::DeleteFile { .. } => "delete_file",
            ToolCall::ListDir { .. } => "list_dir",
            ToolCall::SearchFiles { .. } => "search_files",
            ToolCall::RunShell { .. } => "run_shell",
            ToolCall::McpCall { .. } => "mcp_call",
            ToolCall::WebFetch { .. } => "web_fetch",
        }
    }

    pub fn args_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolOutput {
    pub tool: String,
    pub summary: String,
    pub data: Value,
}

/// Executes workspace-sandboxed file operations and shell commands.
#[derive(Debug, Clone)]
pub struct ToolExecutor {
    workspace_root: PathBuf,
}

impl ToolExecutor {
    pub fn new(workspace_root: PathBuf) -> Self {
        let canonical = workspace_root
            .canonicalize()
            .unwrap_or(workspace_root);
        Self {
            workspace_root: canonical,
        }
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    /// Resolves a path strictly inside `workspace_root`, rejecting `..` escapes.
    pub fn resolve_safe_path(&self, raw: &str) -> Result<PathBuf> {
        let input = Path::new(raw);
        let candidate = if input.is_absolute() {
            input.to_path_buf()
        } else {
            self.workspace_root.join(input)
        };

        // Normalize lexical path components without requiring the target to already exist.
        let mut normalized = PathBuf::new();
        for comp in candidate.components() {
            match comp {
                Component::Prefix(p) => normalized.push(p.as_os_str()),
                Component::RootDir => normalized.push(comp.as_os_str()),
                Component::CurDir => {}
                Component::ParentDir => {
                    normalized.pop();
                }
                Component::Normal(part) => normalized.push(part),
            }
        }

        // If the target exists, also canonicalize to defend against symlinks escaping root.
        let check_path = if normalized.exists() {
            normalized.canonicalize()?
        } else if let Some(parent) = normalized.parent() {
            if parent.exists() {
                parent
                    .canonicalize()?
                    .join(normalized.file_name().unwrap_or_default())
            } else {
                normalized.clone()
            }
        } else {
            normalized.clone()
        };

        if !check_path.starts_with(&self.workspace_root) {
            return Err(PezoError::Tool(format!(
                "path '{raw}' escapes workspace root '{}'",
                self.workspace_root.display()
            )));
        }

        Ok(check_path)
    }

    pub async fn execute(&self, call: &ToolCall) -> Result<ToolOutput> {
        match call {
            ToolCall::ReadFile { path } => self.read_file(path),
            ToolCall::WriteFile { path, content } => self.write_file(path, content),
            ToolCall::DeleteFile { path } => self.delete_file(path),
            ToolCall::ListDir { path, max_depth } => self.list_dir(path, *max_depth),
            ToolCall::SearchFiles { query, path } => self.search_files(query, path),
            ToolCall::RunShell { command } => self.run_shell(command).await,
            ToolCall::McpCall {
                server_id,
                tool_name,
                ..
            } => Err(PezoError::Mcp(format!(
                "MCP tool '{server_id}/{tool_name}' must be dispatched through AgentEngine/McpSandboxManager"
            ))),
            ToolCall::WebFetch { url, .. } => Err(PezoError::Tool(format!(
                "WebFetch for '{url}' must be dispatched through AgentEngine/WebFetcher"
            ))),
        }
    }

    fn read_file(&self, path: &str) -> Result<ToolOutput> {
        let resolved = self.resolve_safe_path(path)?;
        let content = std::fs::read_to_string(&resolved).map_err(|e| {
            PezoError::Tool(format!("failed to read '{}': {e}", resolved.display()))
        })?;
        let truncated = truncate_str(&content, MAX_OUTPUT_BYTES);
        Ok(ToolOutput {
            tool: "read_file".to_string(),
            summary: format!("Read {} bytes from {path}", content.len()),
            data: json!({
                "path": path,
                "bytes": content.len(),
                "content": truncated,
            }),
        })
    }

    fn write_file(&self, path: &str, content: &str) -> Result<ToolOutput> {
        let resolved = self.resolve_safe_path(path)?;
        if let Some(parent) = resolved.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&resolved, content).map_err(|e| {
            PezoError::Tool(format!("failed to write '{}': {e}", resolved.display()))
        })?;
        Ok(ToolOutput {
            tool: "write_file".to_string(),
            summary: format!("Wrote {} bytes to {path}", content.len()),
            data: json!({
                "path": path,
                "bytes": content.len(),
            }),
        })
    }

    fn delete_file(&self, path: &str) -> Result<ToolOutput> {
        let resolved = self.resolve_safe_path(path)?;
        if !resolved.exists() {
            return Err(PezoError::Tool(format!("file '{path}' does not exist")));
        }
        if resolved.is_dir() {
            return Err(PezoError::Tool(format!(
                "refusing to delete directory '{path}' via delete_file"
            )));
        }
        std::fs::remove_file(&resolved)?;
        Ok(ToolOutput {
            tool: "delete_file".to_string(),
            summary: format!("Deleted file {path}"),
            data: json!({ "path": path, "deleted": true }),
        })
    }

    fn list_dir(&self, path: &str, max_depth: usize) -> Result<ToolOutput> {
        let resolved = self.resolve_safe_path(path)?;
        let depth = max_depth.clamp(1, 6);
        let mut entries = Vec::new();
        for entry in WalkDir::new(&resolved)
            .max_depth(depth)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                name != ".git" && name != "target" && name != "node_modules"
            })
            .flatten()
        {
            if entry.path() == resolved {
                continue;
            }
            let rel = entry
                .path()
                .strip_prefix(&self.workspace_root)
                .unwrap_or(entry.path())
                .display()
                .to_string();
            entries.push(json!({
                "path": rel,
                "is_dir": entry.file_type().is_dir(),
            }));
            if entries.len() >= 200 {
                break;
            }
        }

        Ok(ToolOutput {
            tool: "list_dir".to_string(),
            summary: format!("Listed {} entries under {path}", entries.len()),
            data: json!({ "entries": entries }),
        })
    }

    fn search_files(&self, query: &str, path: &str) -> Result<ToolOutput> {
        let resolved = self.resolve_safe_path(path)?;
        let q_lower = query.to_lowercase();
        let mut matches = Vec::new();

        for entry in WalkDir::new(&resolved)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                name != ".git" && name != "target" && name != "node_modules"
            })
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(entry.path()) {
                for (idx, line) in text.lines().enumerate() {
                    if line.to_lowercase().contains(&q_lower) {
                        let rel = entry
                            .path()
                            .strip_prefix(&self.workspace_root)
                            .unwrap_or(entry.path())
                            .display()
                            .to_string();
                        matches.push(json!({
                            "path": rel,
                            "line": idx + 1,
                            "snippet": truncate_str(line.trim(), 200),
                        }));
                        if matches.len() >= 50 {
                            break;
                        }
                    }
                }
            }
            if matches.len() >= 50 {
                break;
            }
        }

        Ok(ToolOutput {
            tool: "search_files".to_string(),
            summary: format!("Found {} matches for '{query}'", matches.len()),
            data: json!({ "query": query, "matches": matches }),
        })
    }

    async fn run_shell(&self, command: &str) -> Result<ToolOutput> {
        let output = Command::new("sh")
            .arg("-c")
            .arg(command)
            .current_dir(&self.workspace_root)
            .output()
            .await
            .map_err(|e| PezoError::Tool(format!("failed to spawn shell: {e}")))?;

        let code = output.status.code().unwrap_or(-1);
        let stdout = truncate_str(&String::from_utf8_lossy(&output.stdout), MAX_OUTPUT_BYTES);
        let stderr = truncate_str(&String::from_utf8_lossy(&output.stderr), MAX_OUTPUT_BYTES);

        if !output.status.success() {
            return Err(PezoError::Tool(format!(
                "shell command exited with code {code}: {}",
                if stderr.is_empty() { stdout } else { stderr }
            )));
        }

        Ok(ToolOutput {
            tool: "run_shell".to_string(),
            summary: format!("Shell command succeeded (exit 0): {command}"),
            data: json!({
                "command": command,
                "exit_code": code,
                "stdout": stdout,
                "stderr": stderr,
            }),
        })
    }
}

fn truncate_str(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) && end > 0 {
        end -= 1;
    }
    format!("{}...[truncated]", &s[..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn file_tools_work_and_block_workspace_escape() {
        let dir = tempdir().unwrap();
        let exec = ToolExecutor::new(dir.path().to_path_buf());

        exec.execute(&ToolCall::WriteFile {
            path: "notes/hello.txt".into(),
            content: "Hello Pezo Core".into(),
        })
        .await
        .unwrap();

        let read = exec
            .execute(&ToolCall::ReadFile {
                path: "notes/hello.txt".into(),
            })
            .await
            .unwrap();
        assert_eq!(read.data["content"], "Hello Pezo Core");

        let search = exec
            .execute(&ToolCall::SearchFiles {
                query: "pezo".into(),
                path: ".".into(),
            })
            .await
            .unwrap();
        assert_eq!(search.data["matches"].as_array().unwrap().len(), 1);

        let escape = exec
            .execute(&ToolCall::ReadFile {
                path: "../../etc/passwd".into(),
            })
            .await;
        assert!(escape.is_err());
    }
}
