//! Language / framework / platform packs as data (plan 3.2 and the four rules).
//! A pack is a page source, never a prompt blob: tagged sections are sliced by
//! the context builder to fit the 4,096-token coder input budget.

use crate::okf::{self, OkfDoc};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Toolchain {
    pub check: String,
    pub lint: String,
    pub test: String,
    pub format: String,
    pub lockfile: String,
}

impl Toolchain {
    pub fn verifiers(&self) -> Vec<(&str, &str)> {
        vec![
            ("check", self.check.as_str()),
            ("lint", self.lint.as_str()),
            ("test", self.test.as_str()),
        ]
        .into_iter()
        .filter(|(_, c)| !c.trim().is_empty())
        .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PackMeta {
    pub id: String,
    pub version: String,
    pub model_ref: Option<String>,
    pub toolchain: Toolchain,
    pub verifiers_required: usize,
    pub ast_queries: Vec<String>,
    pub eval_tasks: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TaggedSection {
    pub tag: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Pack {
    pub meta: PackMeta,
    pub sections: Vec<TaggedSection>,
    pub doc: OkfDoc,
}

impl Pack {
    /// Resolve the union of tagged slices needed by a task.
    pub fn slices(&self, tags: &[&str]) -> String {
        self.sections
            .iter()
            .filter(|s| tags.iter().any(|t| s.tag.eq_ignore_ascii_case(t)))
            .map(|s| format!("<!-- pack {} v{} / {} -->\n{}", self.meta.id, self.meta.version, s.tag, s.text))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub fn validate(&self) -> Result<()> {
        // Rule 1: no pack without a real verifier.
        let real = self.meta.toolchain.verifiers();
        let required = self.meta.verifiers_required.max(1);
        if real.len() < required {
            return Err(anyhow!(
                "pack {} violates rule 1: needs at least {required} verifier(s), found {}",
                self.meta.id,
                real.len()
            ));
        }
        // Rule 2: idioms must be pinned to a framework version in the text.
        if self.meta.id.contains('-')
            && !self.sections.iter().any(|s| s.text.contains("pinned") || s.text.contains("0.7"))
        {
            return Err(anyhow!(
                "pack {} violates rule 2: framework idioms are not version-pinned",
                self.meta.id
            ));
        }
        // Rule 4: eval-per-pack.
        if self.meta.eval_tasks.is_empty() {
            return Err(anyhow!(
                "pack {} violates rule 4: no eval_tasks declared",
                self.meta.id
            ));
        }
        Ok(())
    }
}

pub fn parse(text: &str) -> Result<Pack> {
    let doc = okf::parse(text)?;
    let mut meta = PackMeta {
        id: doc.front.id.clone(),
        version: doc.front.version.to_string(),
        ..Default::default()
    };
    if let Some(v) = doc.front.extra.get("pack_semver").and_then(|v| v.as_str()) {
        meta.version = v.to_string();
    } else if let Some(v) = doc.front.extra.get("version").and_then(|v| v.as_str()) {
        meta.version = v.to_string();
    }
    if let Some(v) = doc.front.extra.get("model_ref").and_then(|v| v.as_str()) {
        meta.model_ref = Some(v.to_string());
    }
    if let Some(v) = doc.front.extra.get("toolchain") {
        meta.toolchain = serde_yaml::from_value(v.clone()).unwrap_or_default();
    }
    if let Some(v) = doc.front.extra.get("verifiers_required") {
        meta.verifiers_required = v.as_u64().unwrap_or(1) as usize;
    }
    if let Some(v) = doc.front.extra.get("ast_queries") {
        meta.ast_queries = serde_yaml::from_value(v.clone()).unwrap_or_default();
    }
    if let Some(v) = doc.front.extra.get("eval_tasks") {
        meta.eval_tasks = serde_yaml::from_value(v.clone()).unwrap_or_default();
    }

    let mut sections = Vec::new();
    let mut current_tag: Option<String> = None;
    let mut buf = String::new();
    for line in doc.body.lines() {
        if let Some(tag) = line.strip_prefix("<!-- section:") {
            if let Some(tag) = tag.strip_suffix("-->") {
                if let Some(t) = current_tag.take() {
                    sections.push(TaggedSection { tag: t, text: buf.trim().to_string() });
                }
                current_tag = Some(tag.trim().to_string());
                buf.clear();
                continue;
            }
        }
        buf.push_str(line);
        buf.push('\n');
    }
    if let Some(t) = current_tag {
        sections.push(TaggedSection { tag: t, text: buf.trim().to_string() });
    }
    if sections.is_empty() {
        sections.push(TaggedSection { tag: "standards".into(), text: doc.body.clone() });
    }
    Ok(Pack { meta, sections, doc })
}

/// Load a pack by id from bundled data first, then the user's ~/.ruic/packs.
pub fn load(id: &str, user_dir: &Path) -> Result<Pack> {
    let candidates = [
        crate::config::data_dir().join("packs").join(format!("{id}.okf.md")),
        user_dir.join(format!("{id}.okf.md")),
    ];
    for p in candidates {
        if p.exists() {
            let pack = parse(&std::fs::read_to_string(&p)?)?;
            pack.validate()?;
            return Ok(pack);
        }
    }
    Err(anyhow!("pack '{id}' not found in bundled data or {}", user_dir.display()))
}

/// Resolve the union of packs tagged on an atomic task.
pub fn resolve(ids: &[String], user_dir: &Path) -> Result<Vec<Pack>> {
    ids.iter().map(|id| load(id, user_dir)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> &'static str {
        "---\nid: rust\ntype: pack\nstatus: approved\nversion: 1\ntoolchain:\n  check: cargo check --message-format=json\n  lint: cargo clippy -D warnings\n  test: cargo test --no-fail-fast\n  format: cargo fmt --check\n  lockfile: Cargo.lock\nverifiers_required: 1\neval_tasks:\n  - rust-handler-01\n---\n\n<!-- section:standards -->\nUse parameterized SQL and deny-by-default auth.\n\n<!-- section:idioms -->\nPin axum 0.7 middleware patterns."
    }

    #[test]
    fn parses_and_validates() {
        let p = parse(sample()).unwrap();
        p.validate().unwrap();
        assert_eq!(p.meta.id, "rust");
        assert_eq!(p.meta.toolchain.check, "cargo check --message-format=json");
        assert!(p.slices(&["standards"]).contains("parameterized SQL"));
    }

    #[test]
    fn rejects_pack_without_verifier() {
        let bad = sample().replace("  check: cargo check --message-format=json\n", "");
        let p = parse(&bad).unwrap();
        assert!(p.validate().is_err());
    }
}
