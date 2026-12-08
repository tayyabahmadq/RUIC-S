//! Model layer: roster, phase-multiplexed VRAM leases, placement validation and
//! two backends (deterministic offline + optional embedded llama.cpp).
//! Implements plan sections 3.1, 3.4 and decision 10.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

/// 85% of a 4 GB card, leaving display-server headroom (plan 3.4).
pub const USABLE_BUDGET_MB: u64 = 3482;
pub const COMPUTE_MB: u64 = 307;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Planning,
    Execution,
    Escalation,
    BothResident,
}

impl Phase {
    pub fn as_str(&self) -> &'static str {
        match self {
            Phase::Planning => "planning",
            Phase::Execution => "execution",
            Phase::Escalation => "escalation",
            Phase::BothResident => "both-resident",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelSpec {
    pub id: &'static str,
    pub quant: &'static str,
    pub weights_mb: u64,
    pub layers: usize,
    pub kv_heads: usize,
    pub head_dim: usize,
    pub n_ctx: usize,
    pub role: &'static str,
}

impl ModelSpec {
    /// Cache bytes/token = 2 (K,V) x layers x KV heads x head dim x bytes.
    /// q8_0 uses 1 byte/element (plan appendix 15.1).
    pub fn kv_bytes_per_token(&self, bytes_per_element: u64) -> u64 {
        2 * self.layers as u64 * self.kv_heads as u64 * self.head_dim as u64 * bytes_per_element
    }

    pub fn kv_mb(&self, bytes_per_element: u64) -> u64 {
        self.kv_bytes_per_token(bytes_per_element) * self.n_ctx as u64 / (1024 * 1024)
    }
}

pub fn orchestrator() -> ModelSpec {
    ModelSpec {
        id: "Qwen2.5-3B-Instruct",
        quant: "Q4_K_M",
        weights_mb: 1976,
        layers: 36,
        kv_heads: 2,
        head_dim: 128,
        n_ctx: 8192,
        role: "orchestrator",
    }
}

pub fn coder() -> ModelSpec {
    ModelSpec {
        id: "Qwen2.5-Coder-1.5B-Instruct",
        quant: "Q4_K_M",
        weights_mb: 1014,
        layers: 28,
        kv_heads: 2,
        head_dim: 128,
        n_ctx: 6144,
        role: "coder",
    }
}

pub fn critic() -> ModelSpec {
    ModelSpec {
        id: "Qwen2.5-1.5B-Instruct",
        quant: "Q4_K_M",
        weights_mb: 1014,
        layers: 28,
        kv_heads: 2,
        head_dim: 128,
        n_ctx: 6144,
        role: "critic",
    }
}

pub fn coder_7b() -> ModelSpec {
    ModelSpec {
        id: "Qwen2.5-Coder-7B-Instruct",
        quant: "Q4_K_M",
        weights_mb: 4792,
        layers: 28,
        kv_heads: 4,
        head_dim: 128,
        n_ctx: 6144,
        role: "coder-tier-b",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseBudget {
    pub phase: String,
    pub components: Vec<String>,
    pub peak_mb: u64,
    pub budget_mb: u64,
    pub fits: bool,
}

pub fn phase_budget(phase: Phase) -> PhaseBudget {
    let o = orchestrator();
    let c = coder();
    let k = critic();
    let (components, peak) = match phase {
        Phase::Planning => (
            vec![format!("{} {}MB", o.id, o.weights_mb), format!("KV {}MB", o.kv_mb(1)), format!("compute {COMPUTE_MB}MB")],
            o.weights_mb + o.kv_mb(1) + COMPUTE_MB,
        ),
        Phase::Execution => (
            vec![format!("{} {}MB", c.id, c.weights_mb), format!("KV {}MB", c.kv_mb(1)), format!("compute {COMPUTE_MB}MB")],
            c.weights_mb + c.kv_mb(1) + COMPUTE_MB,
        ),
        Phase::Escalation => (
            vec![format!("coder {}MB", c.weights_mb), format!("critic {}MB", k.weights_mb), "KV 140MB".into(), format!("compute {COMPUTE_MB}MB")],
            c.weights_mb + k.weights_mb + 140 + COMPUTE_MB,
        ),
        Phase::BothResident => (
            vec!["all three models concurrently".into()],
            o.weights_mb + c.weights_mb + 228 + COMPUTE_MB,
        ),
    };
    PhaseBudget {
        phase: phase.as_str().into(),
        components,
        peak_mb: peak,
        budget_mb: USABLE_BUDGET_MB,
        fits: peak <= USABLE_BUDGET_MB,
    }
}

pub fn matrix() -> Vec<PhaseBudget> {
    vec![
        phase_budget(Phase::Planning),
        phase_budget(Phase::Execution),
        phase_budget(Phase::Escalation),
        phase_budget(Phase::BothResident),
    ]
}

/// Leases are acquired per phase; co-residency is refused on the 4 GB tier.
#[derive(Debug, Default)]
pub struct LeaseManager {
    active: Vec<String>,
}

impl LeaseManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn acquire(&mut self, phase: Phase) -> Result<Vec<String>> {
        let b = phase_budget(phase);
        if !b.fits {
            return Err(anyhow!(
                "placement rejected: {phase:?} peaks at {}MB against a {}MB budget (over by {}MB)",
                b.peak_mb,
                b.budget_mb,
                b.peak_mb.saturating_sub(b.budget_mb)
            ));
        }
        self.active = b.components;
        Ok(self.active.clone())
    }

    pub fn release(&mut self) {
        self.active.clear();
    }

    pub fn active(&self) -> &[String] {
        &self.active
    }
}

/// The single model interface. Every consumer (pipeline, ReAct loop, bridge)
/// talks to this trait, so swapping llama.cpp for Ollama or the offline backend
/// requires no changes above this layer.
pub trait ModelBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn generate(&self, prompt: &str, max_tokens: usize) -> Result<String>;
    fn embed(&self, text: &str, dim: usize) -> Result<Vec<f32>>;
}

/// Deterministic offline backend. It produces auditable, template-based output
/// so the full pipeline (contracts -> scaffold -> tool loop -> verification)
/// runs with zero model files and zero network. This is the backend used by
/// the Phase 0 harness smoke path and by `ruic doctor --offline`.
pub struct OfflineBackend;

impl ModelBackend for OfflineBackend {
    fn name(&self) -> &'static str {
        "offline-deterministic"
    }

    fn generate(&self, prompt: &str, _max_tokens: usize) -> Result<String> {
        let lower = prompt.to_ascii_lowercase();
        if lower.contains("json envelope") || lower.contains("\"tool\"") {
            return Ok(r#"{"tool":"patch","args":{"path":"src/lib.rs","diff":"@@\n+// generated by RUIC offline backend\n"}}"#.into());
        }
        if lower.contains("architecture") || lower.contains("five-domain") {
            return Ok(
                "1. System architecture and API layer: HTTP handlers, middleware, OpenAPI surface.\n\
                 2. Domain core and business logic: services and invariants.\n\
                 3. Persistence and data access: repositories, migrations, transactions.\n\
                 4. Frontend: consumes the generated OpenAPI contract.\n\
                 5. Deployment and infrastructure: runtime configuration and health probes.\n"
                    .into(),
            );
        }
        if lower.contains("task") || lower.contains("decompose") {
            return Ok("- T-01 implement /health handler\n- T-02 implement entity CRUD\n- T-03 add security middleware\n".into());
        }
        Ok("// RUIC offline backend: deterministic placeholder implementation.\npub fn generated() -> &'static str { \"ok\" }\n".into())
    }

    fn embed(&self, text: &str, dim: usize) -> Result<Vec<f32>> {
        // Deterministic hashed embedding: identical text always yields an
        // identical unit vector, which is sufficient for cache gating tests.
        let mut v = vec![0.0f32; dim.max(1)];
        let len = v.len();
        for (i, b) in text.bytes().enumerate() {
            v[i % len] += b as f32 / 255.0;
        }
        let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        for x in &mut v {
            *x /= norm;
        }
        Ok(v)
    }
}

/// Embedded llama.cpp backend. Enabled at runtime by an installed GGUF model
/// and the optional `llama-cpp-2` dependency (documented in README); the
/// default binary build has no native dependency and uses `OfflineBackend`.
pub struct LlamaBackend {
    pub model_path: std::path::PathBuf,
}

impl ModelBackend for LlamaBackend {
    fn name(&self) -> &'static str {
        "llama-cpp"
    }

    fn generate(&self, _prompt: &str, _max_tokens: usize) -> Result<String> {
        if !self.model_path.exists() {
            return Err(anyhow!(
                "model file {} is missing; run `ruic models install` or use the offline backend",
                self.model_path.display()
            ));
        }
        Err(anyhow!(
            "llama.cpp inference requires building with the `llama` feature and the llama-cpp-2 crate (see README)"
        ))
    }

    fn embed(&self, _text: &str, _dim: usize) -> Result<Vec<f32>> {
        Err(anyhow!("embedding requires the llama.cpp backend feature"))
    }
}

pub fn default_backend(offline: bool, config: &crate::config::Config) -> Box<dyn ModelBackend> {
    if !offline {
        let path = config.models_dir.join(format!("{}.gguf", coder().id));
        if path.exists() {
            return Box::new(LlamaBackend { model_path: path });
        }
    }
    Box::new(OfflineBackend)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kv_arithmetic_matches_plan() {
        assert_eq!(orchestrator().kv_mb(1), 144);
        assert_eq!(coder().kv_mb(1), 84);
        assert_eq!(orchestrator().kv_mb(2), 288);
    }

    #[test]
    fn phase_matrix_and_leases() {
        let m = matrix();
        assert_eq!(m.len(), 4);
        assert!(m[0].fits);
        assert!(m[1].fits);
        assert!(m[2].fits);
        assert!(!m[3].fits);
        let mut leases = LeaseManager::new();
        assert!(leases.acquire(Phase::Execution).is_ok());
        assert!(leases.acquire(Phase::BothResident).is_err());
    }

    #[test]
    fn offline_backend_is_deterministic() {
        let b = OfflineBackend;
        assert_eq!(b.generate("architecture", 10).unwrap(), b.generate("architecture", 10).unwrap());
        let e1 = b.embed("hello", 16).unwrap();
        let e2 = b.embed("hello", 16).unwrap();
        assert_eq!(e1, e2);
    }
}
