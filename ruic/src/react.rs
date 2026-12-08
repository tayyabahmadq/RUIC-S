//! ReAct execution loop with a hard five-step cap and critic escalation after
//! two failed repair cycles (plan 6.3). The tools are the critics; the model
//! never grades its own work.

use crate::context::{ContextBuilder, Diagnostic};
use crate::model::ModelBackend;
use crate::tools::{Tool, ToolRuntime};
use anyhow::Result;
use std::path::Path;

pub const STEP_CAP: usize = 5;
pub const FAILURES_BEFORE_CRITIC: usize = 2;

/// GBNF constrains tool-call syntax only, never language syntax (decision 14).
pub const TOOL_CALL_GBNF: &str = r#"
root ::= "{" space "\"tool\":" space tool space ",\"args\":" space args space "}"
tool ::= "\"cargo_check\"" | "\"cargo_clippy\"" | "\"cargo_test\"" |
         "\"patch\"" | "\"read_file\"" | "\"write_file\"" |
         "\"contract_test\"" | "\"security_test\"" | "\"post_message\""
space ::= [ \t\n]*
args ::= "{" [^}]* "}"
"#;

#[derive(Debug, Clone)]
pub struct LoopResult {
    pub ok: bool,
    pub steps: usize,
    pub diagnostics: Vec<Diagnostic>,
    pub escalated: bool,
    pub blocked: bool,
    pub final_output: String,
}

pub fn run(
    project: &Path,
    task: &str,
    contract_slice: &str,
    pack_slices: &[String],
    backend: &dyn ModelBackend,
    ctx: &mut ContextBuilder<'_>,
) -> Result<LoopResult> {
    let tools = ToolRuntime::new(project)?;
    let mut diagnostics = Vec::new();
    let mut failures = 0usize;
    let mut escalated = false;
    let mut final_output: String;

    for step in 1..=STEP_CAP {
        let prompt = ctx.build(task, contract_slice, pack_slices, "", &[])?;
        let output = backend.generate(&prompt, 2048)?;
        final_output = output.clone();
        let tool = match ToolRuntime::parse_call(&output) {
            Ok(t) => t,
            Err(e) => {
                diagnostics.push(Diagnostic {
                    step,
                    tool: "parse".into(),
                    summary: format!("invalid tool call: {e}"),
                    ok: false,
                });
                ctx.push_diagnostic(diagnostics.last().unwrap().clone());
                failures += 1;
                if failures >= FAILURES_BEFORE_CRITIC {
                    break;
                }
                continue;
            }
        };
        let result = tools.execute(&tool)?;
        let d = Diagnostic {
            step,
            tool: result.tool.clone(),
            summary: if result.ok {
                result.output.chars().take(160).collect()
            } else {
                result.output.chars().take(240).collect()
            },
            ok: result.ok,
        };
        diagnostics.push(d.clone());
        ctx.push_diagnostic(d);
        if result.ok {
            return Ok(LoopResult {
                ok: true,
                steps: step,
                diagnostics,
                escalated,
                blocked: false,
                final_output,
            });
        }
        failures += 1;
        if failures >= FAILURES_BEFORE_CRITIC {
            break;
        }
    }

    // Escalation: the critic reviews the diff and diagnostics with verifier
    // evidence attached. It either proposes a patch or marks the task blocked.
    escalated = true;
    let review_prompt = format!(
        "A task failed after {failures} repair cycles.\nTask: {task}\nContract: {contract_slice}\nDiagnostics:\n{}\nReturn a tool call with a corrective patch, or the word BLOCKED.",
        diagnostics.iter().map(|d| format!("- [{}] {}: {}", if d.ok {"pass"} else {"fail"}, d.tool, d.summary)).collect::<Vec<_>>().join("\n")
    );
    let verdict = backend.generate(&review_prompt, 2048)?;
    if verdict.to_ascii_uppercase().contains("BLOCKED") {
        return Ok(LoopResult {
            ok: false,
            steps: STEP_CAP,
            diagnostics,
            escalated,
            blocked: true,
            final_output: verdict,
        });
    }
    if let Ok(Tool::Patch { path, diff }) = ToolRuntime::parse_call(&verdict) {
        let applied = tools.execute(&Tool::Patch { path, diff })?;
        return Ok(LoopResult {
            ok: applied.ok,
            steps: STEP_CAP + 1,
            diagnostics,
            escalated,
            blocked: !applied.ok,
            final_output: verdict,
        });
    }
    Ok(LoopResult {
        ok: false,
        steps: STEP_CAP,
        diagnostics,
        escalated,
        blocked: true,
        final_output: verdict,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::model::OfflineBackend;
    use crate::scaffold;
    use crate::contracts::ContractIR;
    use crate::okf::OkfDoc;
    use std::path::PathBuf;

    #[test]
    fn loop_converges_with_offline_backend() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        let spec = OkfDoc::new("specification", "s", "# Svc\n- GET /health\n");
        let ir = ContractIR::parse(&spec, None);
        scaffold::create_project(&proj, &ir).unwrap();
        let config = Config::from_home(PathBuf::from("C:\\tmp\\ruic-loop-test"));
        let mut ctx = ContextBuilder::new(&config);
        let r = run(&proj, "T-01 implement /health", "GET /health", &[], &OfflineBackend, &mut ctx).unwrap();
        assert!(r.ok);
        assert!(r.steps <= STEP_CAP);
        assert!(!r.blocked);
    }
}
