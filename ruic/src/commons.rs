//! Shared-state adapter for the frozen TypeScript engine's COMMONS directory.
//!
//! The engine and the Rust agent speak the same language through atomic JSON
//! files under `<memoryDir>/STATE/`. This module implements that contract with
//! the same schema version negotiation rule (an unknown major is rejected).

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION: &str = "1.0.0";
pub const CONTRACT_STATE_MAJOR: u32 = 1;

/// Wire-compatible with the engine's `StateContractSchema` (zod). Field names
/// MUST be camelCase and `done` MUST be a string — the engine's ContractStore
/// silently drops rows that fail validation, so a snake_case write would make
/// all Rust-authored contracts invisible to the Brain.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StateContract {
    #[serde(rename = "schemaVersion")]
    pub schema_version: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "parentTaskId")]
    pub parent_task_id: Option<String>,
    pub status: String,
    pub owner: String,
    pub done: String,
    pub decisions: Vec<String>,
    pub remaining: Vec<String>,
    pub artifacts: Vec<String>,
    #[serde(rename = "updatedAt")]
    pub updated_at: String,
    /// Rust-side additive field: model signatures for the work. The engine's
    /// zod schema strips unknown keys, so this stays wire-compatible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signatures: Vec<crate::messaging::Signature>,
}

#[derive(Debug, Clone)]
pub struct CommonsStore {
    pub root: PathBuf,
}

impl CommonsStore {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self { root: root.as_ref().to_path_buf() }
    }

    pub fn bootstrap(&self, brief: &str) -> Result<()> {
        for d in ["STATE", "WORKSPACE", "DELTA", "ARCHIVE", "CREW/personas", "keystores"] {
            std::fs::create_dir_all(self.root.join(d))?;
        }
        std::fs::write(self.root.join("BRIEF.md"), brief)?;
        std::fs::write(
            self.root.join("STATE/digest.md"),
            "# Digest\n\nPUIN: none\n\nRUIC and the Opus//DECK engine share this COMMONS directory.\n",
        )?;
        // Envelope shapes MUST match the engine's readers: ContractStore and
        // TryBox/VectorStore silently ignore files that are bare arrays.
        self.write_json("STATE/tasks.json", &json!([]))?;
        self.write_json("STATE/findings.json", &json!([]))?;
        self.write_json("STATE/state.json", &json!({"tasks":{}}))?;
        self.write_json("STATE/contracts.json", &json!({"schemaVersion":SCHEMA_VERSION,"contracts":[]}))?;
        self.write_json("STATE/vectors.json", &json!({"entries":[]}))?;
        self.write_json("STATE/trybox.json", &json!({"entries":[]}))?;
        self.write_json("STATE/messages.json", &json!({"schemaVersion":SCHEMA_VERSION,"messages":[]}))?;
        self.write_json("STATE/presence.json", &json!({"roles":{}}))?;
        if !self.root.join("DELTA/txn.jsonl").exists() {
            std::fs::write(self.root.join("DELTA/txn.jsonl"), "")?;
        }
        self.append_txn("bootstrap", brief)?;
        Ok(())
    }

    pub fn write_json(&self, rel: &str, value: &Value) -> Result<()> {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&tmp, serde_json::to_string_pretty(value)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn read_json(&self, rel: &str) -> Result<Value> {
        let path = self.root.join(rel);
        if !path.exists() {
            return Ok(json!(null));
        }
        Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
    }

    pub fn append_txn(&self, action: &str, detail: &str) -> Result<()> {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join("DELTA/txn.jsonl"))?;
        writeln!(
            f,
            "{}",
            json!({"action": action, "detail": detail, "at": chrono::Utc::now().to_rfc3339()})
        )?;
        Ok(())
    }

    pub fn record_contract(&self, contract: &StateContract) -> Result<()> {
        if contract.schema_version != SCHEMA_VERSION {
            return Err(anyhow!("unsupported COMMONS schema {}", contract.schema_version));
        }
        let raw = self.read_json("STATE/contracts.json")?;
        let mut all: Vec<StateContract> = serde_json::from_value(
            raw.get("contracts").cloned().unwrap_or_else(|| json!([])),
        )
        .unwrap_or_default();
        all.retain(|c| c.task_id != contract.task_id);
        all.push(contract.clone());
        self.write_json(
            "STATE/contracts.json",
            &json!({"schemaVersion":SCHEMA_VERSION,"contracts":all}),
        )?;
        self.append_txn("contract", &contract.task_id)
    }

    pub fn contracts_with_status(&self, status: &str) -> Vec<StateContract> {
        let raw = self.read_json("STATE/contracts.json").unwrap_or(json!({}));
        let all: Vec<StateContract> = serde_json::from_value(
            raw.get("contracts").cloned().unwrap_or_else(|| json!([])),
        )
        .unwrap_or_default();
        all.into_iter().filter(|c| c.status == status).collect()
    }

    pub fn record_trybox(&self, signature: &str, task: &str) -> Result<()> {
        let raw = self.read_json("STATE/trybox.json")?;
        let mut all: Vec<Value> = serde_json::from_value(
            raw.get("entries").cloned().unwrap_or_else(|| json!([])),
        )
        .unwrap_or_default();
        all.push(json!({
            "signature": signature,
            "taskId": task,
            "method": "ruic-react-loop",
            "errorDetail": "generation or verification failed",
            "at": chrono::Utc::now().to_rfc3339()
        }));
        if all.len() > 500 {
            all.drain(..all.len() - 500);
        }
        self.write_json("STATE/trybox.json", &json!({"entries":all}))
    }

    pub fn write_digest(&self, digest: &str) -> Result<()> {
        std::fs::write(self.root.join("STATE/digest.md"), digest)?;
        self.append_txn("digest", &format!("{} bytes", digest.len()))
    }

    /// Mirror RUIC's immutable events into the engine-visible digest so the
    /// Control Deck's Brain sees generation progress. The engine remains the
    /// authority for its own STATE files; this is an additive projection.
    pub fn sync_from_memory(&self, store: &crate::memory::MemoryStore) -> Result<usize> {
        let events = store.events();
        let mut digest = String::from("# Digest\n\nPUIN: ruic-bridge\n\n");
        for e in events.iter().take(40) {
            digest.push_str(&format!("- {} {}\n", e.id, e.event_type));
        }
        self.write_digest(&digest)?;
        Ok(events.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contract(id: &str) -> StateContract {
        StateContract {
            schema_version: SCHEMA_VERSION.into(),
            task_id: id.into(),
            parent_task_id: None,
            status: "done".into(),
            owner: "ruic".into(),
            done: "src/main.rs".into(),
            decisions: vec!["test contract".into()],
            remaining: vec![],
            artifacts: vec!["src/main.rs".into()],
            updated_at: chrono::Utc::now().to_rfc3339(),
            signatures: Vec::new(),
        }
    }

    #[test]
    fn contract_wire_format_matches_engine_zod_schema() {
        let c = contract("T-09");
        let v = serde_json::to_value(&c).unwrap();
        let o = v.as_object().unwrap();
        for key in ["schemaVersion", "taskId", "parentTaskId", "status", "owner", "done", "decisions", "remaining", "artifacts", "updatedAt"] {
            assert!(o.contains_key(key), "missing engine field {key}");
        }
        assert!(o["done"].is_string());
        assert!(o["decisions"].is_array());
        assert!(!o.contains_key("task_id"));
    }

    #[test]
    fn bootstrap_and_contracts() {
        let tmp = tempfile::tempdir().unwrap();
        let c = CommonsStore::new(tmp.path().join("COMMONS"));
        c.bootstrap("build an api").unwrap();
        assert!(c.root.join("STATE/digest.md").exists());
        assert!(c.root.join("DELTA/txn.jsonl").exists());
        c.record_contract(&contract("T-01")).unwrap();
        assert_eq!(c.contracts_with_status("done").len(), 1);
        let raw = c.read_json("STATE/contracts.json").unwrap();
        assert!(raw.get("contracts").and_then(|v| v.as_array()).is_some());
        assert_eq!(raw["schemaVersion"], SCHEMA_VERSION);
        assert!(c.read_json("STATE/trybox.json").unwrap().get("entries").is_some());
        let mut bad = contract("T-02");
        bad.schema_version = "9.0.0".into();
        assert!(c.record_contract(&bad).is_err());
    }
}
