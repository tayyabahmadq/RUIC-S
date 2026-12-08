//! Universal .okf.md document format: YAML front-matter + Markdown body.
//!
//! Every durable artifact in RUIC is an OKF file. Front-matter carries identity,
//! provenance, sizing, integrity and pack provenance (plan section 5.1).

use anyhow::{anyhow, Result};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub mod types {
    pub const SPECIFICATION: &str = "specification";
    pub const ARCHITECTURE: &str = "architecture";
    pub const CONTRACT: &str = "contract";
    pub const TASK: &str = "task";
    pub const TASK_GRAPH: &str = "task-graph";
    pub const ARTIFACT: &str = "artifact";
    pub const REVIEW: &str = "review";
    pub const DECISION: &str = "decision";
    pub const EVENT: &str = "event";
    pub const SNAPSHOT: &str = "snapshot";
    pub const PACK: &str = "pack";
    pub const SCAFFOLD: &str = "scaffold";
    pub const REPORT: &str = "report";
}

/// Statuses whose documents may never be rewritten (plan 5.2).
pub const IMMUTABLE_STATUSES: [&str; 4] = [
    "approved",
    "immutable",
    "append-only",
    "content-addressed",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SamplerConfig {
    pub temperature: f32,
    pub top_p: f32,
    pub seed: u64,
}

impl Default for SamplerConfig {
    fn default() -> Self {
        Self {
            temperature: 0.2,
            top_p: 0.9,
            seed: 42,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PackVersion {
    pub id: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OkfFrontMatter {
    pub id: String,
    #[serde(rename = "type")]
    pub doc_type: String,
    pub version: u32,
    pub status: String,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub updated: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub tokens: usize,
    #[serde(default)]
    pub content_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampler: Option<SamplerConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pack_versions: Vec<PackVersion>,
    /// Type-specific fields (pack toolchain, question-bank profile, etc.).
    #[serde(default, flatten)]
    pub extra: std::collections::BTreeMap<String, serde_yaml::Value>,
}

impl Default for OkfFrontMatter {
    fn default() -> Self {
        Self::new("unknown", "unknown")
    }
}

impl OkfFrontMatter {
    pub fn new(doc_type: &str, id: &str) -> Self {
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        Self {
            id: id.to_string(),
            doc_type: doc_type.to_string(),
            version: 1,
            status: "draft".to_string(),
            created: now.clone(),
            updated: now,
            agents: Vec::new(),
            dependencies: Vec::new(),
            tokens: 0,
            content_hash: String::new(),
            model_fingerprint: None,
            prompt_version: None,
            sampler: None,
            pack_versions: Vec::new(),
            extra: std::collections::BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct OkfDoc {
    pub front: OkfFrontMatter,
    pub body: String,
}

impl OkfDoc {
    pub fn new(doc_type: &str, id: &str, body: impl Into<String>) -> Self {
        Self {
            front: OkfFrontMatter::new(doc_type, id),
            body: body.into(),
        }
    }

    pub fn is_immutable(&self) -> bool {
        IMMUTABLE_STATUSES.contains(&self.front.status.as_str())
    }

    /// Recompute integrity and sizing fields from the body.
    pub fn finalize(&mut self) {
        self.front.content_hash = sha256_hex(&self.body);
        // English source text averages ~3.5 bytes/token (plan 4.2).
        self.front.tokens = ((self.body.len() as f64) / 3.5).ceil() as usize;
        self.front.updated = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    }

    pub fn approved(mut self) -> Self {
        self.front.status = "approved".to_string();
        self.finalize();
        self
    }
}

pub fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    format!("{:x}", h.finalize())
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

pub fn parse(text: &str) -> Result<OkfDoc> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if !text.starts_with("---") {
        return Ok(OkfDoc::new("unknown", "unknown", text));
    }
    let rest = text.trim_start_matches("---");
    let rest = rest.trim_start_matches(|c| c == '\r' || c == '\n');
    let end = rest
        .find("\n---")
        .ok_or_else(|| anyhow!("OKF document is missing its closing front-matter delimiter"))?;
    let yaml = &rest[..end];
    let body = rest[end + 4..].trim_start_matches(|c| c == '\r' || c == '\n');
    let front: OkfFrontMatter = serde_yaml::from_str(yaml)
        .map_err(|e| anyhow!("invalid OKF front-matter: {e}"))?;
    Ok(OkfDoc {
        front,
        body: body.to_string(),
    })
}

pub fn render(doc: &OkfDoc) -> String {
    let yaml = serde_yaml::to_string(&doc.front).unwrap_or_default();
    format!("---\n{}---\n\n{}", yaml, doc.body)
}

pub fn render_finalized(mut doc: OkfDoc) -> String {
    doc.finalize();
    render(&doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let txt = "---\nid: spec-001\ntype: specification\nversion: 1\nstatus: approved\ncreated: '2026-11-20T00:00:00Z'\nupdated: '2026-11-20T00:00:00Z'\n---\n\n# Body\n";
        let doc = parse(txt).unwrap();
        assert_eq!(doc.front.id, "spec-001");
        assert_eq!(doc.front.doc_type, "specification");
        assert!(doc.body.contains("Body"));
        assert!(doc.is_immutable());
        let out = render(&doc);
        let doc2 = parse(&out).unwrap();
        assert_eq!(doc2.front.id, doc.front.id);
        assert_eq!(doc2.body.trim(), doc.body.trim());
    }

    #[test]
    fn no_frontmatter() {
        let doc = parse("just text").unwrap();
        assert!(doc.body.contains("just text"));
    }

    #[test]
    fn finalize_hashes_body() {
        let mut doc = OkfDoc::new(types::CONTRACT, "c1", "hello world");
        doc.finalize();
        assert_eq!(doc.front.content_hash, sha256_hex("hello world"));
        assert!(doc.front.tokens > 0);
    }
}
