//! Phase 0 / `ruic doctor`: hardware query, budget validation and the
//! placement matrix (plan table 3, milestone gate G1).

use crate::config::Config;
use crate::model;
use serde_json::{json, Value};
use std::process::Command;

pub fn report(config: &Config) -> Value {
    let matrix: Vec<Value> = model::matrix()
        .into_iter()
        .map(|b| {
            json!({
                "phase": b.phase,
                "components": b.components,
                "peak_mb": b.peak_mb,
                "budget_mb": b.budget_mb,
                "fits": b.fits,
            })
        })
        .collect();
    let mut available = Vec::new();
    for tool in ["cargo", "rustc", "ollama", "semgrep", "node", "npm"] {
        let ok = Command::new(tool)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if ok {
            available.push(tool);
        }
    }
    let installed_models: Vec<String> = std::fs::read_dir(&config.models_dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.ends_with(".gguf"))
                .collect()
        })
        .unwrap_or_default();
    // Probe every crew role, not just the lead. A role is healthy when its
    // backend can serve it: an installed GGUF for embedded mode, or the
    // deterministic offline backend which is always available.
    let backend_ready = config.offline || !installed_models.is_empty();
    let crew_health: Vec<Value> = [
        ("lead", model::orchestrator().id),
        ("engineer", model::coder().id),
        ("security", model::coder().id),
        ("critic", model::critic().id),
        ("learning", model::coder().id),
        ("system", "ruic-runtime"),
    ]
    .iter()
    .map(|(role, id)| json!({"role":role,"modelId":id,"healthy":backend_ready}))
    .collect();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "crew_health": crew_health,
        "host": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        },
        "tools": available,
        "models": {
            "required": [model::orchestrator().id, model::coder().id],
            "critic": model::critic().id,
            "tier_b": model::coder_7b().id,
            "installed": installed_models,
        },
        "context": {
            "coder_input": config.coder_input_tokens,
            "coder_output_reserve": config.coder_output_reserve,
            "coder_ctx": config.coder_ctx(),
            "orchestrator_ctx": config.orchestrator_ctx,
            "valid": crate::context::coder_window_is_valid(config),
        },
        "pager": {
            "cache_mb": config.pager_cache_mb,
            "approx_pages": config.pager_cache_mb * 1024 * 1024 / (4096 * 35 / 10),
        },
        "placement": matrix,
        "placement_ok": model::matrix().iter().take(3).all(|b| b.fits),
        "crew_healthy": crew_health.iter().all(|h| h["healthy"].as_bool().unwrap_or(false)),
        "offline_backend": config.offline || installed_models.is_empty(),
    })
}

pub fn run(config: &Config, as_json: bool) -> anyhow::Result<()> {
    let r = report(config);
    if as_json {
        println!("{}", serde_json::to_string_pretty(&r)?);
        return Ok(());
    }
    println!("RUIC doctor v{}", r["version"].as_str().unwrap_or("?"));
    println!("  host:    {} / {} / {} CPUs", r["host"]["os"], r["host"]["arch"], r["host"]["cpus"]);
    println!("  tools:   {}", r["tools"].as_array().map(|a| a.iter().map(|v| v.as_str().unwrap_or("")).collect::<Vec<_>>().join(", ")).unwrap_or_default());
    println!("  models:  orchestrator {} ({}MB), coder {} ({}MB)",
        model::orchestrator().id, model::orchestrator().weights_mb,
        model::coder().id, model::coder().weights_mb);
    println!("  context: coder {} + {} = {} (valid: {})",
        r["context"]["coder_input"], r["context"]["coder_output_reserve"],
        r["context"]["coder_ctx"], r["context"]["valid"]);
    println!("  VRAM placement matrix (4 GB card, usable {} MB):", model::USABLE_BUDGET_MB);
    for b in model::matrix() {
        println!("    {:15} {:5} MB  {}", b.phase, b.peak_mb, if b.fits { "OK" } else { "REJECTED" });
    }
    println!("  pager:   {} MB LRU ≈ {} pages", r["pager"]["cache_mb"], r["pager"]["approx_pages"]);
    println!("  backend: {}", if r["offline_backend"].as_bool().unwrap_or(false) { "offline deterministic (no GGUF installed)" } else { "embedded llama.cpp" });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn report_is_consistent() {
        let c = Config::from_home(PathBuf::from("C:\\tmp\\ruic-doctor-test"));
        let r = report(&c);
        assert_eq!(r["context"]["coder_ctx"], 6144);
        assert_eq!(r["placement"].as_array().unwrap().len(), 4);
        assert_eq!(r["placement_ok"], true);
    }
}
