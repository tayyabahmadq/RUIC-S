//! OKF memory store: durable documents, append-only events, derived snapshots.
//! Implements plan section 5 and the bridge to the TypeScript engine's COMMONS.

use crate::eventlog::{Event, EventLog};
use crate::okf::{self, OkfDoc};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteMode {
    /// Only write when the document does not exist.
    Create,
    /// Allow rewriting mutable documents; refuse immutable ones.
    Upsert,
    /// Overwrite even immutable documents (only for derived snapshots).
    Force,
}

pub struct MemoryStore {
    pub root: PathBuf,
    events: Mutex<EventLog>,
}

impl MemoryStore {
    pub fn new(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        let events = EventLog::open(root.join("EVENTS.jsonl")).unwrap_or_default();
        Self {
            root,
            events: Mutex::new(events),
        }
    }

    pub fn write(&self, name: &str, mut doc: OkfDoc, mode: WriteMode) -> Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let path = self.root.join(name);
        if path.exists() && mode != WriteMode::Force {
            let existing = okf::parse(&std::fs::read_to_string(&path)?)?;
            if existing.is_immutable() {
                return Err(anyhow!(
                    "refusing to overwrite immutable document {name} (status: {})",
                    existing.front.status
                ));
            }
        }
        doc.finalize();
        std::fs::write(&path, okf::render(&doc))?;
        self.record(
            "memory.written",
            json!({"name": name, "id": doc.front.id, "type": doc.front.doc_type}),
        )?;
        Ok(())
    }

    pub fn read(&self, name: &str) -> Result<OkfDoc> {
        let text = std::fs::read_to_string(self.root.join(name))
            .map_err(|e| anyhow!("cannot read {name}: {e}"))?;
        okf::parse(&text)
    }

    pub fn exists(&self, name: &str) -> bool {
        self.root.join(name).exists()
    }

    pub fn list(&self, suffix: &str) -> Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        if !self.root.exists() {
            return Ok(out);
        }
        for entry in std::fs::read_dir(&self.root)? {
            let p = entry?.path();
            if p.is_file() && p.to_string_lossy().ends_with(suffix) {
                out.push(p);
            }
        }
        out.sort();
        Ok(out)
    }

    pub fn record(&self, event_type: &str, payload: Value) -> Result<Event> {
        let mut log = self
            .events
            .lock()
            .map_err(|_| anyhow!("event log lock poisoned"))?;
        log.append(Event::new(event_type, payload))
    }

    pub fn events(&self) -> Vec<Event> {
        self.events
            .lock()
            .map(|l| l.events().to_vec())
            .unwrap_or_default()
    }

    pub fn since(&self, id: &str) -> Vec<Event> {
        self.events.lock().map(|l| l.since(id)).unwrap_or_default()
    }

    /// Derive the current-state snapshot by folding event payloads keyed by
    /// `entity` (latest wins). Deleting the snapshot and calling this rebuilds
    /// an identical view — snapshots are never authoritative.
    pub fn rebuild_snapshot(&self) -> Result<Value> {
        let events = self.events();
        let mut state: BTreeMap<String, Value> = BTreeMap::new();
        for e in &events {
            if let Some(entity) = e.payload.get("entity").and_then(|v| v.as_str()) {
                state.insert(entity.to_string(), e.payload.clone());
            }
        }
        let value = json!({
            "schema": "ruic-snapshot/1",
            "eventCount": events.len(),
            "state": state,
        });
        let path = self.root.join("SNAPSHOT.json");
        if path.exists() {
            let _ = std::fs::copy(&path, self.root.join("SNAPSHOT.prev.json"));
        }
        std::fs::write(&path, serde_json::to_string_pretty(&value)?)?;
        Ok(value)
    }

    pub fn snapshot(&self) -> Result<Value> {
        let p = self.root.join("SNAPSHOT.json");
        if p.exists() {
            return Ok(serde_json::from_str(&std::fs::read_to_string(p)?)?);
        }
        self.rebuild_snapshot()
    }

    /// Compare the previous snapshot with the current one. The previous view is
    /// kept alongside the latest so every rebuild is a reviewable diff.
    pub fn diff(&self) -> Result<Value> {
        let current = self.snapshot()?;
        let prev_path = self.root.join("SNAPSHOT.prev.json");
        let previous: Value = if prev_path.exists() {
            serde_json::from_str(&std::fs::read_to_string(prev_path)?)?
        } else {
            json!({"schema":"ruic-snapshot/1","eventCount":0,"state":{}})
        };
        let cur = current.get("state").and_then(Value::as_object);
        let old = previous.get("state").and_then(Value::as_object);
        let mut added = Vec::new();
        let mut removed = Vec::new();
        let mut changed = Vec::new();
        if let Some(c) = cur {
            for (k, v) in c {
                match old.and_then(|o| o.get(k)) {
                    None => added.push(json!({"entity":k,"value":v})),
                    Some(prev) if prev != v => changed.push(json!({"entity":k,"from":prev,"to":v})),
                    _ => {}
                }
            }
        }
        if let Some(o) = old {
            for k in o.keys() {
                if cur.and_then(|c| c.get(k)).is_none() {
                    removed.push(json!({"entity":k}));
                }
            }
        }
        Ok(json!({
            "fromEvents": previous.get("eventCount").cloned().unwrap_or(json!(0)),
            "toEvents": current.get("eventCount").cloned().unwrap_or(json!(0)),
            "added": added,
            "removed": removed,
            "changed": changed,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::okf::types;

    #[test]
    fn write_read_and_immutability() {
        let tmp = tempfile::tempdir().unwrap();
        let store = MemoryStore::new(tmp.path());
        let doc = OkfDoc::new(types::SPECIFICATION, "spec-1", "body").approved();
        store.write("SPECIFICATION.okf.md", doc, WriteMode::Create).unwrap();
        assert!(store.exists("SPECIFICATION.okf.md"));
        let again = OkfDoc::new(types::SPECIFICATION, "spec-1", "changed").approved();
        assert!(store.write("SPECIFICATION.okf.md", again.clone(), WriteMode::Upsert).is_err());
        assert!(store.write("SPECIFICATION.okf.md", again, WriteMode::Force).is_ok());
        assert_eq!(store.events().len(), 2);
    }

    #[test]
    fn snapshot_diff_reports_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let store = MemoryStore::new(tmp.path());
        store.record("phase.change", json!({"entity":"phase","value":"planning"})).unwrap();
        store.rebuild_snapshot().unwrap();
        std::fs::copy(tmp.path().join("SNAPSHOT.json"), tmp.path().join("SNAPSHOT.prev.json")).unwrap();
        store.record("phase.change", json!({"entity":"phase","value":"building"})).unwrap();
        store.rebuild_snapshot().unwrap();
        let d = store.diff().unwrap();
        assert_eq!(d["changed"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn snapshot_from_events() {
        let tmp = tempfile::tempdir().unwrap();
        let store = MemoryStore::new(tmp.path());
        store.record("phase.change", json!({"entity":"phase","value":"planning"})).unwrap();
        store.record("phase.change", json!({"entity":"phase","value":"building"})).unwrap();
        let snap = store.rebuild_snapshot().unwrap();
        assert_eq!(snap["state"]["phase"]["value"], "building");
    }
}
