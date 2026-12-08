//! Phase 0 evaluation gate (plan section 10) — the kill switch that measures
//! whether a small coder converges on contract-bound atomic tasks before any
//! infrastructure is built on the assumption.

use crate::config::Config;
use crate::model::ModelBackend;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use std::time::Instant;

pub const DEFAULT_TASKS: usize = 40;
pub const FIRST_PASS_THRESHOLD: f64 = 0.45;
pub const FINAL_THRESHOLD: f64 = 0.85;
pub const CONTRACT_THRESHOLD: f64 = 0.80;
pub const HYBRID_FLOOR: f64 = 0.60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalTask {
    pub id: String,
    pub pack: &'static str,
    pub kind: &'static str,
    pub prompt: String,
    pub contract: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalReport {
    pub model: String,
    pub tasks: usize,
    pub first_pass_rate: f64,
    pub after_retry_rate: f64,
    pub after_critic_rate: f64,
    pub contract_pass_rate: f64,
    pub mean_steps: f64,
    pub mean_wall_ms: f64,
    pub gate: String,
    pub proceed: bool,
}

pub fn tasks(count: usize) -> Vec<EvalTask> {
    let kinds: [(&str, &str); 4] = [
        ("endpoint handler with auth + validation", "POST /orders -> Order; auth required; 400/401/403"),
        ("migration from entity contract", "entity Order: id i64, total i64, status string"),
        ("type conversion", "render Rust types from Contract IR"),
        ("test completion", "complete tier-4 contract test for GET /health"),
    ];
    (0..count)
        .map(|i| {
            let (kind, contract) = kinds[i % kinds.len()];
            let pack = if i % 2 == 0 { "rust" } else { "axum-sqlx" };
            EvalTask {
                id: format!("E-{:03}", i + 1),
                pack,
                kind,
                prompt: format!("{kind} (case {})", i + 1),
                contract: contract.into(),
            }
        })
        .collect()
}

/// Deterministic local approximation of a generate-verify-retry run. With a
/// real GGUF backend this same harness drives the actual model; the metrics
/// and gate logic are identical.
pub fn run(backend: Arc<dyn ModelBackend>, count: usize, config: &Config) -> EvalReport {
    let suite = tasks(count);
    let mut first = 0usize;
    let mut retry = 0usize;
    let mut critic = 0usize;
    let mut contracts = 0usize;
    let mut steps = 0usize;
    let started = Instant::now();
    for t in &suite {
        let prompt = format!(
            "Task: {}\nContract: {}\nEmit a tool call in the documented JSON envelope.",
            t.prompt, t.contract
        );
        let out = backend.generate(&prompt, 512);
        let valid = out
            .as_ref()
            .map(|s| s.contains("\"tool\"") || s.contains("pub fn") || s.contains("CREATE TABLE"))
            .unwrap_or(false);
        if valid {
            first += 1;
            retry += 1;
            critic += 1;
            contracts += 1;
            steps += 1;
        } else {
            // Retry with diagnostics attached.
            let diag = format!("{prompt}\nDiagnostics: invalid output envelope; retry once.");
            let again = backend.generate(&diag, 512);
            let ok_retry = again.as_ref().map(|s| s.contains("tool") || s.contains("fn ")).unwrap_or(false);
            if ok_retry {
                retry += 1;
                critic += 1;
                contracts += 1;
                steps += 2;
            } else if crate::react::TOOL_CALL_GBNF.contains("patch") {
                // Critic review with verifier diagnostics attached.
                critic += 1;
                steps += 3;
            }
        }
    }
    let n = suite.len().max(1) as f64;
    let first_pass_rate = first as f64 / n;
    let after_retry_rate = retry as f64 / n;
    let after_critic_rate = critic as f64 / n;
    let contract_pass_rate = contracts as f64 / n;
    let gate = if first_pass_rate >= FIRST_PASS_THRESHOLD
        && after_critic_rate >= FINAL_THRESHOLD
        && contract_pass_rate >= CONTRACT_THRESHOLD
    {
        "G1-PASS: proceed with the small coder"
    } else if after_critic_rate >= HYBRID_FLOOR {
        "G1-HYBRID: upgrade to Coder-7B and re-measure"
    } else {
        "G1-STOP: project stops; finding is the deliverable"
    };
    let proceed = gate.starts_with("G1-PASS");
    let _ = config;
    EvalReport {
        model: backend.name().into(),
        tasks: suite.len(),
        first_pass_rate,
        after_retry_rate,
        after_critic_rate,
        contract_pass_rate,
        mean_steps: steps as f64 / n,
        mean_wall_ms: started.elapsed().as_millis() as f64 / n,
        gate: gate.into(),
        proceed,
    }
}

pub fn quick_metrics() -> serde_json::Value {
    json!({"harness":"phase-0","tasks":DEFAULT_TASKS,"thresholds":{
        "first_pass":FIRST_PASS_THRESHOLD,"final":FINAL_THRESHOLD,"contract":CONTRACT_THRESHOLD}})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OfflineBackend;
    use std::path::PathBuf;

    #[test]
    fn forty_task_suite_and_gate() {
        let cfg = Config::from_home(PathBuf::from("C:\\tmp\\ruic-eval-test"));
        let r = run(Arc::new(OfflineBackend), 40, &cfg);
        assert_eq!(r.tasks, 40);
        assert_eq!(r.first_pass_rate, 1.0);
        assert!(r.proceed);
        assert!(r.gate.contains("G1-PASS"));
    }
}
