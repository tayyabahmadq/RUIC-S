//! Virtual context pager: disk-backed ContextPages, an LRU RAM cache and a
//! BM25 ranker over all .okf.md content (plan 4.2).
//!
//! The plan names Tantivy as the production index; this implementation uses a
//! self-contained BM25 scorer so the single binary has no extra native/runtime
//! dependency. The page contract (`ContextPage`) is identical either way, so a
//! Tantivy-backed implementation can be dropped in without touching callers.

use anyhow::Result;
use std::collections::{HashMap, VecDeque};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ContextPage {
    pub id: String,
    pub source: String,
    pub section: String,
    pub text: String,
    pub tokens: usize,
}

impl ContextPage {
    fn estimate_tokens(text: &str) -> usize {
        ((text.len() as f64) / 3.5).ceil() as usize
    }
}

#[derive(Debug)]
pub struct Pager {
    pages: HashMap<String, ContextPage>,
    lru: VecDeque<String>,
    /// 1.5 GB / 4096-token page at ~3.5 bytes/token ≈ 112,000 pages.
    capacity_pages: usize,
    hits: u64,
    misses: u64,
}

impl Default for Pager {
    fn default() -> Self {
        Self::new(112_000)
    }
}

impl Pager {
    pub fn new(capacity_pages: usize) -> Self {
        Self {
            pages: HashMap::new(),
            lru: VecDeque::new(),
            capacity_pages: capacity_pages.max(1),
            hits: 0,
            misses: 0,
        }
    }

    /// Split markdown into heading-delimited pages, then index them.
    pub fn index_file(&mut self, path: &Path) -> Result<usize> {
        let text = std::fs::read_to_string(path)?;
        let doc = crate::okf::parse(&text)?;
        let source = path.to_string_lossy().to_string();
        let mut sections: Vec<(String, String)> = Vec::new();
        let mut current = "(preamble)".to_string();
        let mut buf = String::new();
        for line in doc.body.lines() {
            if line.starts_with('#') && !line.starts_with("####") {
                if !buf.trim().is_empty() {
                    sections.push((current.clone(), buf.trim().to_string()));
                }
                current = line.trim().to_string();
                buf.clear();
            } else {
                buf.push_str(line);
                buf.push('\n');
            }
        }
        if !buf.trim().is_empty() {
            sections.push((current, buf.trim().to_string()));
        }
        if sections.is_empty() {
            sections.push(("(body)".into(), doc.body.clone()));
        }
        let mut added = 0;
        for (section, body) in sections {
            let id = crate::okf::sha256_hex(&format!("{source}::{section}::{body}"));
            if !self.pages.contains_key(&id) {
                self.pages.insert(
                    id.clone(),
                    ContextPage {
                        id: id.clone(),
                        source: source.clone(),
                        section,
                        tokens: ContextPage::estimate_tokens(&body),
                        text: body,
                    },
                );
                added += 1;
            }
            self.touch(&id);
        }
        self.evict();
        Ok(added)
    }

    pub fn index_dir(&mut self, dir: &Path) -> Result<usize> {
        let mut total = 0;
        if !dir.exists() {
            return Ok(0);
        }
        for entry in std::fs::read_dir(dir)? {
            let p = entry?.path();
            if p.is_file() && p.to_string_lossy().ends_with(".okf.md") {
                total += self.index_file(&p)?;
            }
        }
        Ok(total)
    }

    pub fn get(&mut self, id: &str) -> Option<ContextPage> {
        let page = self.pages.get(id).cloned();
        if page.is_some() {
            self.hits += 1;
            self.touch(id);
        } else {
            self.misses += 1;
        }
        page
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }

    /// BM25 top-k retrieval. k1=1.5, b=0.75 are the standard defaults.
    pub fn query(&self, query: &str, k: usize) -> Vec<(String, f64)> {
        let terms = tokenize(query);
        if terms.is_empty() || self.pages.is_empty() {
            return Vec::new();
        }
        let n = self.pages.len() as f64;
        let avgdl = self.pages.values().map(|p| p.tokens).sum::<usize>() as f64 / n;
        let mut scored: Vec<(String, f64)> = self
            .pages
            .values()
            .map(|p| {
                let tf = tokenize(&p.text);
                let dl = p.tokens.max(1) as f64;
                let mut score = 0.0;
                for term in &terms {
                    let freq = tf.iter().filter(|t| *t == term).count() as f64;
                    if freq == 0.0 {
                        continue;
                    }
                    let df = self
                        .pages
                        .values()
                        .filter(|other| tokenize(&other.text).contains(term))
                        .count() as f64;
                    let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                    score += idf * (freq * 2.5) / (freq + 1.5 * (0.25 + 0.75 * dl / avgdl));
                }
                (p.id.clone(), score)
            })
            .filter(|(_, s)| *s > 0.0)
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(k);
        scored
    }

    /// Rank arbitrary text snippets by BM25 relevance to a query. Used for
    /// per-task guide selection instead of newest-first injection.
    pub fn rank_snippets(&self, query: &str, snippets: &[String], k: usize) -> Vec<(String, f64)> {
        let terms = tokenize(query);
        if terms.is_empty() || snippets.is_empty() {
            return Vec::new();
        }
        let n = snippets.len() as f64;
        let avgdl = snippets.iter().map(|s| ContextPage::estimate_tokens(s)).sum::<usize>() as f64 / n;
        let mut scored: Vec<(String, f64)> = snippets
            .iter()
            .map(|s| {
                let tf = tokenize(s);
                let dl = ContextPage::estimate_tokens(s).max(1) as f64;
                let mut score = 0.0;
                for term in &terms {
                    let freq = tf.iter().filter(|t| *t == term).count() as f64;
                    if freq == 0.0 { continue; }
                    let df = snippets.iter().filter(|other| tokenize(other).contains(term)).count() as f64;
                    let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                    score += idf * (freq * 2.5) / (freq + 1.5 * (0.25 + 0.75 * dl / avgdl));
                }
                (s.clone(), score)
            })
            .filter(|(_, s)| *s > 0.0)
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(k);
        scored
    }

    fn touch(&mut self, id: &str) {
        self.lru.retain(|x| x != id);
        self.lru.push_back(id.to_string());
    }

    fn evict(&mut self) {
        while self.pages.len() > self.capacity_pages {
            if let Some(old) = self.lru.pop_front() {
                self.pages.remove(&old);
            } else {
                break;
            }
        }
    }
}

fn tokenize(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() > 1)
        .map(|t| t.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bm25_ranks_relevant_page_first() {
        let mut pager = Pager::new(10);
        pager.pages.insert(
            "a".into(),
            ContextPage {
                id: "a".into(),
                source: "x".into(),
                section: "s".into(),
                text: "JWT authentication middleware validates every request token".into(),
                tokens: 10,
            },
        );
        pager.pages.insert(
            "b".into(),
            ContextPage {
                id: "b".into(),
                source: "y".into(),
                section: "s".into(),
                text: "database migration creates the widgets table".into(),
                tokens: 7,
            },
        );
        let hits = pager.query("jwt authentication", 2);
        assert_eq!(hits[0].0, "a");
        assert!(hits[0].1 > 0.0);
    }

    #[test]
    fn ranks_guides_by_relevance() {
        let p = Pager::new(10);
        let snippets = vec![
            "jwt middleware validates bearer tokens".to_string(),
            "database migration adds widgets table".to_string(),
        ];
        let ranked = p.rank_snippets("jwt bearer validation", &snippets, 2);
        assert_eq!(ranked[0].0, snippets[0]);
    }

    #[test]
    fn lru_evicts_oldest() {
        let mut p = Pager::new(2);
        for id in ["a", "b", "c"] {
            p.pages.insert(
                id.into(),
                ContextPage {
                    id: id.into(),
                    source: "".into(),
                    section: "".into(),
                    text: "text".into(),
                    tokens: 1,
                },
            );
            p.touch(id);
        }
        p.evict();
        assert_eq!(p.len(), 2);
        assert!(!p.pages.contains_key("a"));
    }
}
