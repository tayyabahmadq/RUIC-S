//! Five deterministic verification tiers (plan section 7). The verifier, not
//! the model, is the final authority on what ships.

use crate::contracts::ContractIR;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TierResult {
    pub tier: u8,
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

pub fn command_available(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Tier 1: syntax sanity. A dependency-free stand-in for tree-sitter that
/// checks delimiter balance and rejects stray markdown fences in .rs files.
pub fn syntax_check(project: &Path) -> Result<TierResult> {
    let mut detail = Vec::new();
    let mut ok = true;
    for file in rust_files(project)? {
        let text = std::fs::read_to_string(&file)?;
        let mut braces = 0i32;
        let mut parens = 0i32;
        for c in text.chars() {
            match c {
                '{' => braces += 1,
                '}' => braces -= 1,
                '(' => parens += 1,
                ')' => parens -= 1,
                _ => {}
            }
            if braces < 0 || parens < 0 {
                break;
            }
        }
        if braces != 0 || parens != 0 || text.contains("```") {
            ok = false;
            detail.push(format!("{}: braces={braces} parens={parens}", file.display()));
        }
    }
    Ok(TierResult {
        tier: 1,
        name: "AST/syntax validation",
        ok,
        detail: if ok { "all Rust files syntactically balanced".into() } else { detail.join("; ") },
    })
}

fn rust_files(project: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    for dir in [project.to_path_buf(), project.join("src"), project.join("tests")] {
        if !dir.is_dir() {
            continue;
        }
        for e in std::fs::read_dir(dir)? {
            let p = e?.path();
            if p.is_file() && p.to_string_lossy().ends_with(".rs") {
                out.push(p);
            }
        }
    }
    Ok(out)
}

pub fn cargo_check(project: &Path) -> Result<TierResult> {
    run_cmd(project, 2, "cargo check type-check", "cargo", &["check", "--message-format=json"])
}

pub fn cargo_lint_and_test(project: &Path) -> Result<TierResult> {
    if !command_available("cargo") {
        return Ok(TierResult { tier: 3, name: "clippy + tests", ok: false, detail: "cargo not installed".into() });
    }
    let lint = run_cmd(project, 3, "clippy -D warnings", "cargo", &["clippy", "--all-targets", "--", "-D", "warnings"])?;
    // A missing clippy component is an environment limitation, not a code
    // failure. Record it explicitly and let cargo test carry the tier.
    let lint_skipped = !lint.ok && lint.detail.contains("not installed");
    let test = run_cmd(project, 3, "cargo test", "cargo", &["test", "--no-fail-fast"])?;
    Ok(TierResult {
        tier: 3,
        name: "clippy -D warnings + cargo test",
        ok: (lint.ok || lint_skipped) && test.ok,
        detail: format!(
            "clippy: {}; test: {}",
            if lint_skipped { "unavailable (skipped)".into() } else { lint.detail },
            test.detail
        ),
    })
}

pub fn contract_tests(project: &Path, ir: &ContractIR) -> Result<TierResult> {
    let openapi = project.join("openapi.yaml");
    let mut ok = openapi.exists() && ir.round_trip().unwrap_or(false);
    let mut detail = vec![format!("contract round-trip: {ok}")];
    for f in ["tests/contract_tests.rs", "migrations/0001_init.sql", "src/types.rs"] {
        let present = project.join(f).exists();
        ok &= present;
        detail.push(format!("{f}: {present}"));
    }
    Ok(TierResult { tier: 4, name: "contract tests", ok, detail: detail.join("; ") })
}

pub fn security_tests(project: &Path) -> Result<TierResult> {
    let mut ok = true;
    let mut detail = Vec::new();
    for f in ["SECURITY.okf.md", "src/security.rs", "tests/security_tests.rs"] {
        let present = project.join(f).exists();
        ok &= present;
        detail.push(format!("{f}: {present}"));
    }
    if command_available("semgrep") {
        let r = run_cmd(project, 5, "semgrep OWASP", "semgrep", &["scan", "--config", "p/owasp-top-ten", "--quiet"])?;
        ok &= r.ok;
        detail.push(r.detail);
    } else {
        detail.push("semgrep: not installed (optional)".into());
    }
    Ok(TierResult { tier: 5, name: "security suite", ok, detail: detail.join("; ") })
}

pub fn run_all(project: &Path, ir: &ContractIR) -> Result<Vec<TierResult>> {
    Ok(vec![
        syntax_check(project)?,
        cargo_check(project)?,
        cargo_lint_and_test(project)?,
        contract_tests(project, ir)?,
        security_tests(project)?,
    ])
}

pub fn all_green(results: &[TierResult]) -> bool {
    results.iter().all(|r| r.ok)
}

fn run_cmd(project: &Path, tier: u8, name: &'static str, program: &str, args: &[&str]) -> Result<TierResult> {
    if !command_available(program) {
        return Ok(TierResult { tier, name, ok: false, detail: format!("{program} not installed") });
    }
    let out = Command::new(program).args(args).current_dir(project).output();
    match out {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout).to_string()
                + "\n"
                + &String::from_utf8_lossy(&o.stderr);
            Ok(TierResult {
                tier,
                name,
                ok: o.status.success(),
                detail: if o.status.success() { "green".into() } else { text.chars().take(1200).collect() },
            })
        }
        Err(e) => Ok(TierResult { tier, name, ok: false, detail: e.to_string() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::ContractIR;
    use crate::okf::OkfDoc;

    #[test]
    fn syntax_tier_detects_imbalance() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::write(tmp.path().join("src/a.rs"), "fn a() {").unwrap();
        assert!(!syntax_check(tmp.path()).unwrap().ok);
        std::fs::write(tmp.path().join("src/a.rs"), "fn a() {}").unwrap();
        assert!(syntax_check(tmp.path()).unwrap().ok);
    }

    #[test]
    fn tiers_report_structured_results() {
        let tmp = tempfile::tempdir().unwrap();
        let spec = OkfDoc::new("specification", "s", "# Svc\n- GET /health\n");
        let ir = ContractIR::parse(&spec, None);
        let results = run_all(tmp.path(), &ir).unwrap();
        assert_eq!(results.len(), 5);
        assert_eq!(results[0].tier, 1);
        assert_eq!(results[4].name, "security suite");
    }
}
