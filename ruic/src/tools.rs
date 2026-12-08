//! Coder tool surface (plan table 7). Every filesystem tool is sandboxed to
//! the generated project directory; no tool can escape it.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "tool", content = "args")]
pub enum Tool {
    #[serde(alias = "cargo_check")]
    CargoCheck,
    #[serde(alias = "cargo_clippy")]
    CargoClippy,
    #[serde(alias = "cargo_test")]
    CargoTest,
    #[serde(alias = "patch")]
    Patch { path: String, diff: String },
    #[serde(alias = "read_file")]
    ReadFile { path: String },
    #[serde(alias = "write_file")]
    WriteFile { path: String, content: String },
    #[serde(alias = "contract_test")]
    ContractTest,
    #[serde(alias = "security_test")]
    SecurityTest,
    #[serde(alias = "post_message")]
    PostMessage { to: String, body: String },
}

#[derive(Debug, Clone)]
pub struct ToolResult {
    pub tool: String,
    pub ok: bool,
    pub output: String,
}

#[derive(Debug, Clone)]
pub struct ToolRuntime {
    pub project: PathBuf,
}

impl ToolRuntime {
    pub fn new(project: impl AsRef<Path>) -> Result<Self> {
        let project = std::fs::canonicalize(project.as_ref())
            .map_err(|e| anyhow!("project directory not found: {e}"))?;
        Ok(Self { project })
    }

    fn safe_path(&self, rel: &str) -> Result<PathBuf> {
        let mut candidate = self.project.clone();
        for c in Path::new(rel).components() {
            match c {
                Component::Normal(p) => candidate.push(p),
                Component::CurDir => {}
                _ => return Err(anyhow!("path escapes the project sandbox: {rel}")),
            }
        }
        // Also reject symlinks that resolve outside the sandbox.
        if let Ok(canon) = std::fs::canonicalize(&candidate) {
            if !canon.starts_with(&self.project) {
                return Err(anyhow!("path escapes the project sandbox: {rel}"));
            }
        }
        Ok(candidate)
    }

    pub fn parse_call(text: &str) -> Result<Tool> {
        let start = text
            .find('{')
            .ok_or_else(|| anyhow!("model output contains no tool-call JSON envelope"))?;
        let end = text.rfind('}').ok_or_else(|| anyhow!("unterminated tool call"))? + 1;
        let v: Value = serde_json::from_str(&text[start..end])?;
        let tool = v
            .get("tool")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("tool call has no 'tool' field"))?;
        let mut obj = serde_json::Map::new();
        obj.insert("tool".into(), Value::String(tool.to_string()));
        obj.insert(
            "args".into(),
            v.get("args").cloned().unwrap_or_else(|| serde_json::json!({})),
        );
        serde_json::from_value(Value::Object(obj)).map_err(|e| anyhow!("unknown tool: {e}"))
    }

    pub fn execute(&self, tool: &Tool) -> Result<ToolResult> {
        match tool {
            Tool::CargoCheck => self.run_command("cargo_check", "cargo", &["check", "--message-format=json"]),
            Tool::CargoClippy => self.run_command("cargo_clippy", "cargo", &["clippy", "--all-targets", "--", "-D", "warnings"]),
            Tool::CargoTest => self.run_command("cargo_test", "cargo", &["test", "--no-fail-fast"]),
            Tool::ReadFile { path } => {
                let p = self.safe_path(path)?;
                let content = std::fs::read_to_string(&p)
                    .map_err(|e| anyhow!("read_file failed for {path}: {e}"))?;
                Ok(ToolResult { tool: "read_file".into(), ok: true, output: content })
            }
            Tool::WriteFile { path, content } => {
                let p = self.safe_path(path)?;
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&p, content)?;
                Ok(ToolResult { tool: "write_file".into(), ok: true, output: format!("wrote {path}") })
            }
            Tool::Patch { path, diff } => {
                let p = self.safe_path(path)?;
                let before = std::fs::read_to_string(&p)
                    .map_err(|e| anyhow!("patch target missing: {path}: {e}"))?;
                let after = apply_unified_diff(&before, diff)?;
                std::fs::write(&p, &after)?;
                Ok(ToolResult { tool: "patch".into(), ok: true, output: format!("patched {path}") })
            }
            Tool::ContractTest => {
                let spec = std::fs::read_to_string(self.project.join("openapi.yaml"))
                    .map_err(|e| anyhow!("contract test: openapi.yaml missing: {e}"))?;
                let v: serde_json::Value = serde_yaml::from_str(&spec)?;
                let paths = v.get("paths").and_then(|x| x.as_object()).map(|m| m.len()).unwrap_or(0);
                Ok(ToolResult {
                    tool: "contract_test".into(),
                    ok: paths > 0,
                    output: format!("OpenAPI 3.1 contract has {paths} paths"),
                })
            }
            Tool::PostMessage { to, body } => {
                let path = self.safe_path("crew-messages.jsonl")?;
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
                writeln!(f, "{}", serde_json::json!({
                    "from":"engineer","to":to,"body":body,"at":chrono::Utc::now().to_rfc3339()
                }))?;
                Ok(ToolResult { tool: "post_message".into(), ok: true, output: format!("note posted to {to}") })
            }
            Tool::SecurityTest => {
                let present = self.project.join("tests/security_tests.rs").exists()
                    && self.project.join("SECURITY.okf.md").exists();
                Ok(ToolResult {
                    tool: "security_test".into(),
                    ok: present,
                    output: if present { "security contract and tests present".into() } else { "security assets missing".into() },
                })
            }
        }
    }

    fn run_command(&self, name: &str, program: &str, args: &[&str]) -> Result<ToolResult> {
        let out = Command::new(program)
            .args(args)
            .current_dir(&self.project)
            .output();
        match out {
            Ok(o) => Ok(ToolResult {
                tool: name.into(),
                ok: o.status.success(),
                output: String::from_utf8_lossy(&o.stdout).chain(String::from_utf8_lossy(&o.stderr)).to_string(),
            }),
            Err(e) => Ok(ToolResult {
                tool: name.into(),
                ok: false,
                output: format!("{program} unavailable: {e}"),
            }),
        }
    }
}

trait ChainString {
    fn chain(self, other: Self) -> Self;
}
impl ChainString for std::borrow::Cow<'_, str> {
    fn chain(self, other: Self) -> Self {
        format!("{self}\n{other}").into()
    }
}

/// Minimal unified-diff applier: context (' '), removal ('-'), addition ('+'),
/// with '@@' hunk headers used only as separators.
pub fn apply_unified_diff(source: &str, diff: &str) -> Result<String> {
    let mut lines: Vec<String> = source.lines().map(|s| s.to_string()).collect();
    let mut out: Vec<String> = Vec::new();
    let mut cursor = 0usize;
    for raw in diff.lines() {
        if raw.starts_with("@@") || raw.starts_with("---") || raw.starts_with("+++") {
            continue;
        }
        match raw.chars().next() {
            Some('+') => out.push(raw[1..].to_string()),
            Some('-') => {
                let target = &raw[1..];
                if cursor >= lines.len() || lines[cursor] != target {
                    return Err(anyhow!("patch context mismatch at line {}: expected {:?}, found {:?}", cursor + 1, target, lines.get(cursor)));
                }
                cursor += 1;
            }
            Some(' ') => {
                let target = &raw[1..];
                if cursor >= lines.len() || lines[cursor] != target {
                    return Err(anyhow!("patch context mismatch at line {}", cursor + 1));
                }
                out.push(target.to_string());
                cursor += 1;
            }
            _ => {}
        }
    }
    out.extend(lines.drain(cursor..));
    Ok(out.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_blocks_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = ToolRuntime::new(tmp.path()).unwrap();
        assert!(rt.safe_path("../../secret").is_err());
        assert!(rt.safe_path("src/main.rs").is_ok());
    }

    #[test]
    fn parses_tool_call() {
        let t = ToolRuntime::parse_call("blah {\"tool\":\"patch\",\"args\":{\"path\":\"a.rs\",\"diff\":\"@@\"}}").unwrap();
        match t {
            Tool::Patch { path, .. } => assert_eq!(path, "a.rs"),
            _ => panic!("wrong tool"),
        }
    }

    #[test]
    fn applies_diff() {
        let src = "fn main() {}\n";
        let diff = "@@\n-fn main() {}\n+fn main() { println!(\"ok\"); }\n";
        assert!(apply_unified_diff(src, diff).unwrap().contains("println!"));
    }
}
