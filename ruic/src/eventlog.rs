//! Append-only, hash-chained event journal.
//!
//! Every state change is recorded here. Each event carries the SHA-256 of the
//! previous event, so any edit or deletion in the middle of the log is detected
//! by `verify_chain`. Snapshots remain derived views that can always be rebuilt
//! from this journal (plan 5.2, decision 16).

use crate::okf::sha256_hex;
use anyhow::{anyhow, Result};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    #[serde(rename = "type")]
    pub event_type: String,
    pub payload: Value,
    pub at: String,
    /// SHA-256 of the previous event's `hash` (genesis = 64 zeros).
    #[serde(default)]
    pub prev_hash: String,
    /// SHA-256 of this event's canonical material.
    #[serde(default)]
    pub hash: String,
}

impl Event {
    pub fn new(event_type: impl Into<String>, payload: Value) -> Self {
        Self {
            id: String::new(),
            event_type: event_type.into(),
            payload,
            at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            prev_hash: GENESIS_HASH.into(),
            hash: String::new(),
        }
    }

    /// Canonical material bound by the chain: previous hash + identity + type
    /// + compact JSON payload + timestamp.
    fn material(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.prev_hash,
            self.id,
            self.event_type,
            serde_json::to_string(&self.payload).unwrap_or_default(),
            self.at
        )
    }

    pub fn compute_hash(&self) -> String {
        sha256_hex(&self.material())
    }
}

#[derive(Debug, Clone, Default)]
pub struct EventLog {
    pub path: PathBuf,
    events: Vec<Event>,
}

impl EventLog {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut events = Vec::new();
        if path.exists() {
            let text = std::fs::read_to_string(&path)?;
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                if let Ok(e) = serde_json::from_str::<Event>(line) {
                    events.push(e);
                }
            }
        }
        // Renumber defensively so replay is always gap-free, then (re)chain.
        let mut needs_rewrite = false;
        for (i, e) in events.iter_mut().enumerate() {
            e.id = format!("evt-{:06}", i + 1);
            if e.hash.is_empty() || e.prev_hash.is_empty() {
                needs_rewrite = true;
            }
        }
        if needs_rewrite {
            let mut prev = GENESIS_HASH.to_string();
            for e in &mut events {
                e.prev_hash = prev.clone();
                e.hash = e.compute_hash();
                prev = e.hash.clone();
            }
            // Upgrade legacy journals in place so subsequent opens verify.
            Self::write_all(&path, &events)?;
        }
        Ok(Self { path, events })
    }

    pub fn append(&mut self, mut event: Event) -> Result<Event> {
        event.id = format!("evt-{:06}", self.events.len() + 1);
        event.prev_hash = self
            .events
            .last()
            .map(|e| e.hash.clone())
            .unwrap_or_else(|| GENESIS_HASH.into());
        event.hash = event.compute_hash();
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        use std::io::Write;
        writeln!(file, "{}", serde_json::to_string(&event)?)?;
        self.events.push(event.clone());
        Ok(event)
    }

    /// Verify every link and every event hash from genesis to head.
    pub fn verify_chain(&self) -> Result<usize> {
        let mut prev = GENESIS_HASH.to_string();
        for (i, e) in self.events.iter().enumerate() {
            if e.prev_hash != prev {
                return Err(anyhow!(
                    "event {} ({}) breaks the chain: prev_hash={}, expected {}",
                    i + 1,
                    e.id,
                    e.prev_hash,
                    prev
                ));
            }
            let actual = e.compute_hash();
            if actual != e.hash {
                return Err(anyhow!(
                    "event {} ({}) hash mismatch: stored={}, computed={}",
                    i + 1,
                    e.id,
                    e.hash,
                    actual
                ));
            }
            prev = e.hash.clone();
        }
        Ok(self.events.len())
    }

    pub fn head_hash(&self) -> String {
        self.events
            .last()
            .map(|e| e.hash.clone())
            .unwrap_or_else(|| GENESIS_HASH.into())
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn since(&self, id: &str) -> Vec<Event> {
        self.events
            .iter()
            .skip_while(|e| e.id != id)
            .skip(1)
            .cloned()
            .collect()
    }

    fn write_all(path: &Path, events: &[Event]) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut text = String::new();
        for e in events {
            text.push_str(&serde_json::to_string(e)?);
            text.push('\n');
        }
        std::fs::write(path, text)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_and_replay() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("events.jsonl");
        let mut log = EventLog::open(&path).unwrap();
        log.append(Event::new("run.started", serde_json::json!({"runId":"r1"})))
            .unwrap();
        log.append(Event::new("phase.change", serde_json::json!({"phase":"planning"})))
            .unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log.events()[0].id, "evt-000001");
        let reopened = EventLog::open(&path).unwrap();
        assert_eq!(reopened.len(), 2);
        assert_eq!(reopened.since("evt-000001").len(), 1);
        assert_eq!(reopened.verify_chain().unwrap(), 2);
    }

    #[test]
    fn detects_tampering() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("events.jsonl");
        let mut log = EventLog::open(&path).unwrap();
        log.append(Event::new("a", serde_json::json!({"x":1}))).unwrap();
        log.append(Event::new("b", serde_json::json!({"x":2}))).unwrap();
        // Tamper with the middle event's payload on disk.
        let mut lines: Vec<Value> = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        lines[0]["payload"]["x"] = serde_json::json!(99);
        let text = lines
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        std::fs::write(&path, text).unwrap();
        let reopened = EventLog::open(&path).unwrap();
        assert!(reopened.verify_chain().is_err());
    }

    #[test]
    fn legacy_journal_is_upgraded() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("events.jsonl");
        std::fs::write(
            &path,
            "{\"id\":\"evt-000001\",\"type\":\"old\",\"payload\":{},\"at\":\"2026-01-01T00:00:00Z\"}\n",
        )
        .unwrap();
        let log = EventLog::open(&path).unwrap();
        assert_eq!(log.verify_chain().unwrap(), 1);
        assert_ne!(log.head_hash(), GENESIS_HASH);
    }
}
