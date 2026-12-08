//! Configuration and canonical paths (~/.ruic on the target machine).

use anyhow::Result;
use std::path::{Path, PathBuf};

/// All values can be overridden with RUIC_* environment variables. Nothing in
/// this module performs network I/O.
#[derive(Debug, Clone)]
pub struct Config {
    pub home: PathBuf,
    pub packs_dir: PathBuf,
    pub models_dir: PathBuf,
    pub state_dir: PathBuf,
    pub cache_dir: PathBuf,
    /// Loopback-only Ollama-compatible bridge used by the Control Deck / engine.
    pub bridge_host: String,
    pub bridge_port: u16,
    /// Coder input budget and output reserve (plan 4.1: 4096 + 2048 = 6144).
    pub coder_input_tokens: usize,
    pub coder_output_reserve: usize,
    /// Orchestrator context window (plan 4.1).
    pub orchestrator_ctx: usize,
    /// Pager LRU budget in MB (plan 4.2: 1.5 GB).
    pub pager_cache_mb: u64,
    /// Force the deterministic offline model backend.
    pub offline: bool,
}

impl Config {
    pub fn load() -> Result<Self> {
        let home = match std::env::var("RUIC_HOME") {
            Ok(h) if !h.trim().is_empty() => PathBuf::from(h),
            _ => dirs_home().join(".ruic"),
        };
        Ok(Self::from_home(home))
    }

    pub fn from_home(home: PathBuf) -> Self {
        Self {
            packs_dir: home.join("packs"),
            models_dir: home.join("models"),
            state_dir: home.join("state"),
            cache_dir: home.join("cache"),
            bridge_host: env_or("RUIC_BRIDGE_HOST", "127.0.0.1".to_string()),
            bridge_port: env_or("RUIC_BRIDGE_PORT", 11435),
            coder_input_tokens: env_or("RUIC_CODER_INPUT_TOKENS", 4096),
            coder_output_reserve: env_or("RUIC_CODER_OUTPUT_RESERVE", 2048),
            orchestrator_ctx: env_or("RUIC_ORCHESTRATOR_CTX", 8192),
            pager_cache_mb: env_or("RUIC_PAGER_CACHE_MB", 1536),
            offline: std::env::var("RUIC_OFFLINE")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false),
            home,
        }
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        for p in [
            &self.home,
            &self.packs_dir,
            &self.models_dir,
            &self.state_dir,
            &self.cache_dir,
        ] {
            std::fs::create_dir_all(p)?;
        }
        Ok(())
    }

    pub fn bridge_addr(&self) -> String {
        format!("{}:{}", self.bridge_host, self.bridge_port)
    }

    /// The coder's full context window must equal input + output reserve.
    pub fn coder_ctx(&self) -> usize {
        self.coder_input_tokens + self.coder_output_reserve
    }
}

fn env_or<T: std::str::FromStr>(key: &str, default: T) -> T {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn dirs_home() -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into()))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/root".into()))
    }
}

/// Locate bundled data (packs, question banks, eval sets) relative to the
/// binary, with a source-tree fallback for development.
pub fn data_dir() -> PathBuf {
    // Compile-time crate root is the most reliable source-tree location.
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    if manifest.is_dir() {
        return manifest;
    }
    let exe = std::env::current_exe().ok();
    if let Some(exe) = exe {
        let p = exe.parent().unwrap_or(Path::new(".")).join("data");
        if p.is_dir() {
            return p;
        }
        // target/debug -> crate root
        let p = exe
            .parent()
            .and_then(|d| d.parent())
            .and_then(|d| d.parent())
            .unwrap_or(Path::new("."))
            .join("data");
        if p.is_dir() {
            return p;
        }
    }
    PathBuf::from("data")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn context_arithmetic() {
        let c = Config::from_home(PathBuf::from("C:\\tmp\\ruic-home-test"));
        assert_eq!(c.coder_ctx(), 6144);
        assert_eq!(c.orchestrator_ctx, 8192);
        assert_eq!(c.bridge_port, 11435);
    }
}
