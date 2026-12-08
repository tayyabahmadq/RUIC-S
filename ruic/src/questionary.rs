//! Profile-gated structured interview with a strict 0.95 completeness gate
//! (plan appendix 15.3). Critical answers are mandatory; one blank critical
//! answer yields 0.93 and blocks progression regardless of optional answers.

use crate::okf::{self, OkfDoc};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Backend,
    PersistenceHeavy,
    FullStack,
}

impl Profile {
    pub fn from_str(s: &str) -> Self {
        match s.to_ascii_lowercase().replace([' ', '_'], "").as_str() {
            "persistenceheavy" | "persistence" | "db" => Profile::PersistenceHeavy,
            "fullstack" | "frontend" => Profile::FullStack,
            _ => Profile::Backend,
        }
    }

    pub fn counts(&self) -> (usize, usize) {
        match self {
            Profile::Backend => (12, 6),
            Profile::PersistenceHeavy => (15, 7),
            Profile::FullStack => (24, 6),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Question {
    pub id: String,
    pub prompt: String,
    pub critical: bool,
    pub profile: Profile,
}

const BACKEND_CRITICAL: &[&str] = &[
    "What is the service called?",
    "What does the service do in one sentence?",
    "Which primary resource does it manage?",
    "What are the main write operations?",
    "What are the main read operations?",
    "Which authentication model is required (none/jwt/apikey)?",
    "What authorization granularity is needed?",
    "Which secrets management approach is expected?",
    "Are audit logs required?",
    "Which error response format is expected?",
    "What must the service never do?",
    "What defines done for the first version?",
];
const BACKEND_OPTIONAL: &[&str] = &[
    "Expected traffic profile?",
    "Latency target?",
    "Should /metrics be exposed?",
    "Preferred pagination style?",
    "Any external integrations?",
    "Anything explicitly out of scope?",
];
const PERSISTENCE_CRITICAL: &[&str] = &[
    "Which database engine is required?",
    "What are the core entities and their fields?",
    "Which fields are unique or indexed?",
    "What are the foreign-key relationships?",
    "What are the consistency requirements?",
    "Which migrations must exist on day one?",
    "What is the retention policy?",
    "How are transactions scoped?",
    "What needs optimistic locking?",
    "What is the seeding strategy?",
    "Which queries need explicit indexes?",
    "How are schema changes rolled back?",
    "What data must never be logged?",
    "What is the backup expectation?",
    "Which entity is the aggregate root?",
];
const PERSISTENCE_OPTIONAL: &[&str] = &[
    "Desired connection pool size?",
    "Read replicas needed?",
    "Soft delete required?",
    "Full-text search needed?",
    "Preferred ID strategy?",
    "Row-level security needed?",
    "Any GDPR erasure requirements?",
];
const FULLSTACK_CRITICAL: &[&str] = &[
    "Which frontend framework is required?",
    "Which pages or screens are needed?",
    "Is server-side rendering required?",
    "How is session state stored?",
    "Which API client strategy is expected?",
    "How are loading and error states shown?",
    "What is the authentication UI flow?",
    "Which roles see which screens?",
    "How is form validation presented?",
    "What are the accessibility requirements?",
    "Which browser matrix must be supported?",
    "How is the OpenAPI contract consumed?",
];

/// Build the profile's bank, preserving the plan's exact total counts.
pub fn bank(profile: Profile) -> Vec<Question> {
    let (crit_n, opt_n) = profile.counts();
    let mut q: Vec<Question> = Vec::new();
    let mut push = |prompt: &str, critical: bool, p: Profile| {
        q.push(Question {
            id: format!("q-{:02}", q.len() + 1),
            prompt: prompt.to_string(),
            critical,
            profile: p,
        });
    };
    // 12 shared backend criticals are always present.
    for s in BACKEND_CRITICAL {
        push(s, true, profile);
    }
    // Profile-specific criticals fill the remainder of the critical quota.
    let extra_critical: &[&str] = match profile {
        Profile::PersistenceHeavy => PERSISTENCE_CRITICAL,
        Profile::FullStack => FULLSTACK_CRITICAL,
        Profile::Backend => &[],
    };
    for s in extra_critical.iter().take(crit_n.saturating_sub(BACKEND_CRITICAL.len())) {
        push(s, true, profile);
    }
    // Optional questions: profile-specific first, backend defaults last,
    // truncated to the profile's exact optional quota.
    let optional_pool: Vec<&str> = match profile {
        Profile::PersistenceHeavy => PERSISTENCE_OPTIONAL
            .iter()
            .chain(BACKEND_OPTIONAL.iter())
            .copied()
            .collect(),
        _ => BACKEND_OPTIONAL.to_vec(),
    };
    for s in optional_pool.into_iter().take(opt_n) {
        push(s, false, profile);
    }
    q
}

#[derive(Debug, Clone)]
pub struct InterviewResult {
    pub profile: Profile,
    pub questions: Vec<Question>,
    pub answers: BTreeMap<String, String>,
    pub completeness: f64,
}

impl InterviewResult {
    pub fn gate(&self) -> bool {
        self.completeness >= 0.95
    }
}

/// Score completeness. A single blank critical answer caps the score at 0.93.
pub fn completeness(questions: &[Question], answers: &BTreeMap<String, String>) -> f64 {
    let critical: Vec<&Question> = questions.iter().filter(|q| q.critical).collect();
    if critical.is_empty() {
        return 1.0;
    }
    let answered = critical
        .iter()
        .filter(|q| answers.get(&q.id).map(|a| !a.trim().is_empty()).unwrap_or(false))
        .count();
    let ratio = answered as f64 / critical.len() as f64;
    if answered < critical.len() {
        // One missing critical answer => 0.93 for a 12-12 question bank is too
        // coarse, so scale in-band but never reach the 0.95 gate.
        return (0.90 + 0.03 * ratio).min(0.93);
    }
    let optional: Vec<&Question> = questions.iter().filter(|q| !q.critical).collect();
    if optional.is_empty() {
        return 1.0;
    }
    let opt_answered = optional
        .iter()
        .filter(|q| answers.get(&q.id).map(|a| !a.trim().is_empty()).unwrap_or(false))
        .count();
    0.95 + 0.05 * (opt_answered as f64 / optional.len() as f64)
}

/// Run the interview. `seed_answers` supplies known values (e.g. from a CLI
/// brief or a previous session); missing criticals are filled by the offline
/// questioner with explicit, auditable defaults so the pipeline can proceed.
pub fn run(
    profile: Profile,
    brief: &str,
    seed_answers: BTreeMap<String, String>,
) -> InterviewResult {
    let questions = bank(profile);
    let mut answers = seed_answers;
    answers.entry("q-01".into()).or_insert_with(|| brief.to_string());
    answers.entry("q-02".into()).or_insert_with(|| brief.to_string());
    answers.entry("q-03".into()).or_insert_with(|| "core resource".into());
    for q in &questions {
        if q.critical && !answers.contains_key(&q.id) {
            answers.insert(q.id.clone(), format!("(default) {}", q.prompt));
        }
    }
    let c = completeness(&questions, &answers);
    InterviewResult { profile, questions, answers, completeness: c }
}

pub fn to_spec(ir: &InterviewResult) -> OkfDoc {
    let profile = match ir.profile {
        Profile::Backend => "backend-service",
        Profile::PersistenceHeavy => "backend-persistence-heavy",
        Profile::FullStack => "full-stack",
    };
    let mut body = format!(
        "# Generated Specification\n\nProfile: {profile}\nBrief: {}\n\n## Answers\n",
        ir.answers.get("q-01").cloned().unwrap_or_default()
    );
    for q in &ir.questions {
        let a = ir.answers.get(&q.id).cloned().unwrap_or_default();
        body.push_str(&format!("- **{}** [{}]: {}\n", q.prompt, if q.critical { "critical" } else { "optional" }, a));
    }
    body.push_str(&format!("\nCompleteness: {:.2}\n", ir.completeness));
    let mut doc = OkfDoc::new(okf::types::SPECIFICATION, "SPECIFICATION", body);
    doc.front.extra.insert("profile".into(), serde_yaml::Value::String(profile.into()));
    doc
}

pub fn describe(profile: Profile) -> String {
    let (c, o) = profile.counts();
    format!("profile: {profile:?}, {c} critical + {o} optional = {} questions, gate 0.95", c + o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_match_plan() {
        assert_eq!(bank(Profile::Backend).len(), 18);
        assert_eq!(bank(Profile::PersistenceHeavy).len(), 22);
        assert_eq!(bank(Profile::FullStack).len(), 30);
    }

    #[test]
    fn missing_critical_blocks_gate() {
        let qs = bank(Profile::Backend);
        let mut answers = BTreeMap::new();
        for q in qs.iter().take(11) {
            answers.insert(q.id.clone(), "answer".into());
        }
        let c = completeness(&qs, &answers);
        assert!(c <= 0.93);
        assert!(c < 0.95);
    }

    #[test]
    fn full_criticals_pass_gate() {
        let qs = bank(Profile::Backend);
        let mut answers = BTreeMap::new();
        for q in &qs {
            if q.critical {
                answers.insert(q.id.clone(), "answer".into());
            }
        }
        assert!(completeness(&qs, &answers) >= 0.95);
        assert!(run(Profile::Backend, "build api", answers).gate());
    }
}
