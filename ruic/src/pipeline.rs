//! Nine-phase execution pipeline with durable boundaries, three user gates and
//! checkpoint/resume (plan section 6, table 6).

use crate::commons::{CommonsStore, StateContract};
use crate::config::Config;
use crate::contracts::ContractIR;
use crate::context::ContextBuilder;
use crate::eval;
use crate::eventlog::Event;
use crate::memory::{MemoryStore, WriteMode};
use crate::messaging::{Messenger, Signature, TopicBus};
use crate::model::ModelBackend;
use crate::okf::{self, OkfDoc};
use crate::questionary::{self, Profile};
use crate::react;
use crate::report;
use crate::scaffold;
use crate::verify;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Options {
    pub brief: String,
    pub profile: Profile,
    pub workspace: PathBuf,
    pub output: PathBuf,
    pub yes: bool,
    pub resume: bool,
    /// Cooperative cancellation flag used by the GUI's Abort button.
    pub cancel: Option<Arc<AtomicBool>>,
}

#[derive(Debug, Clone)]
pub struct PipelineResult {
    pub ok: bool,
    pub status: String,
    pub report: Value,
}

pub fn run(opts: Options, backend: Arc<dyn ModelBackend>, config: &Config) -> Result<PipelineResult> {
    std::fs::create_dir_all(&opts.workspace)?;
    let store = MemoryStore::new(&opts.workspace);
    let commons = CommonsStore::new(opts.workspace.join("COMMONS"));
    commons.bootstrap(&opts.brief)?;
    // Crew messaging lives in the same Brain. Posting an event through `emit`
    // both journals it and routes it to subscribed model roles.
    let messenger = Messenger { memory: &store, commons: &commons };
    let bus = TopicBus::default();

    // Phase 0 — Doctor.
    let health = crate::doctor::report(config);
    if !health["placement_ok"].as_bool().unwrap_or(false) {
        return Err(anyhow!("placement validator rejected the hardware profile"));
    }
    emit(&store, &messenger, &bus, "phase.change", json!({"entity":"phase","phase":"doctor","ok":true}))?;

    // Phase 1 — Interview.
    let spec = if opts.resume && store.exists("SPECIFICATION.okf.md") {
        store.read("SPECIFICATION.okf.md")?
    } else {
        let ir = questionary::run(opts.profile, &opts.brief, Default::default());
        if !ir.gate() {
            return Err(anyhow!("interview completeness {:.2} below the 0.95 gate", ir.completeness));
        }
        let s = questionary::to_spec(&ir).approved();
        store.write("SPECIFICATION.okf.md", s.clone(), WriteMode::Force)?;
        s
    };
    emit(&store, &messenger, &bus, "phase.change", json!({"entity":"phase","phase":"interview","ok":true}))?;

    // Phase 2 — Architecture: fill the fixed five-domain taxonomy.
    let arch_body = architecture(&opts.brief, &spec.body);
    let arch = OkfDoc::new(okf::types::ARCHITECTURE, "ARCHITECTURE", arch_body).approved();
    store.write("ARCHITECTURE.okf.md", arch.clone(), WriteMode::Force)?;
    emit(&store, &messenger, &bus, "phase.change", json!({"entity":"phase","phase":"architecture","ok":true}))?;

    // Phase 3 — Contracts. Deterministic; no model in the loop.
    let ir = ContractIR::parse(&spec, Some(&arch));
    crate::contracts::write_contracts(&ir, &store)?;
    if !opts.yes {
        store.record("gate.requested", json!({"gate":"security-contract","approved":false}))?;
        return Ok(PipelineResult {
            ok: false,
            status: "awaiting-approval: security contract".into(),
            report: json!({"gate":"security-contract","message":"pass --yes to approve"}),
        });
    }
    emit(&store, &messenger, &bus, "gate.approved", json!({"gate":"security-contract","approved":true,"entity":"gate"}))?;

    // Phase 4 — Scaffold-first.
    let project = if opts.output.is_absolute() {
        opts.output.clone()
    } else {
        opts.workspace.join(&opts.output)
    };
    scaffold::create_project(&project, &ir)?;
    let scaffold_check = verify::cargo_check(&project)?;
    store.write(
        "SCAFFOLD.okf.md",
        OkfDoc::new(
            okf::types::SCAFFOLD,
            "SCAFFOLD",
            format!("# Scaffold\n\nProject: {}\nCargo check: {}\n", project.display(), scaffold_check.ok),
        ),
        WriteMode::Force,
    )?;
    emit(&store, &messenger, &bus, "phase.change", json!({"entity":"phase","phase":"scaffold","ok":scaffold_check.ok}))?;

    // Phase 5 — Planning.
    let tasks = plan_tasks(&ir);
    let graph = render_task_graph(&tasks, &store);
    store.write("TASK_GRAPH.okf.md", OkfDoc::new(okf::types::TASK_GRAPH, "TASK_GRAPH", graph), WriteMode::Force)?;
    emit(&store, &messenger, &bus, "gate.approved", json!({"gate":"task-plan","tasks":tasks.len(),"entity":"gate"}))?;

    // Phase 6 — Execution with per-component checkpoints.
    let mut ctx = ContextBuilder::new(config);
    let _ = ctx.pager.index_dir(&crate::config::data_dir().join("packs"));
    let packs = crate::packs::resolve(&["rust".into(), "axum-sqlx".into()], &config.packs_dir)
        .unwrap_or_default();
    let pack_slices: Vec<String> = packs
        .iter()
        .map(|p| p.slices(&["standards", "idioms", "tool-usage"]))
        .filter(|s| !s.is_empty())
        .collect();
    // Guides are ranked per task by BM25 relevance, not injected newest-first.
    let guides_text = std::fs::read_to_string(commons.root.join("STATE/guides.md")).unwrap_or_default();
    let guide_snippets: Vec<String> = guides_text
        .lines()
        .filter(|l| l.trim_start().starts_with('-'))
        .map(|l| l.trim_start_matches("- ").trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let mut completed = 0usize;
    let mut done_ids = done_task_ids(&store);
    for task in &tasks {
        if let Some(flag) = &opts.cancel {
            if flag.load(Ordering::Relaxed) {
                store.record("run.failed", json!({"entity":"run","error":"aborted"}))?;
                break;
            }
        }
        if opts.resume && done_ids.contains(&task.id) {
            completed += 1;
            continue;
        }
        emit(&store, &messenger, &bus, "presence.update", json!({
            "entity":"presence:engineer",
            "modelId":crate::model::coder().id,
            "role":"engineer",
            "status":"working",
            "taskId":task.id
        }))?;
        let ranked_guides: Vec<String> = ctx
            .pager
            .rank_snippets(&task.spec, &guide_snippets, 2)
            .into_iter()
            .map(|(text, _)| format!("<!-- verified guide (ranked) -->\n{text}"))
            .collect();
        let mut task_packs = pack_slices.clone();
        task_packs.extend(ranked_guides);
        let contract_slice = task.contract.clone();
        let result = react::run(&project, &task.spec, &contract_slice, &task_packs, backend.as_ref(), &mut ctx)?;
        let ok = result.ok && !result.blocked;
        let signature = if ok {
            Some(Signature::new(&crate::model::coder().id, "engineer", &task.id, &result.final_output))
        } else {
            None
        };
        if ok {
            completed += 1;
            done_ids.insert(task.id.clone());
        }
        let contract = StateContract {
            schema_version: crate::commons::SCHEMA_VERSION.into(),
            task_id: task.id.clone(),
            parent_task_id: None,
            status: if ok { "done".to_string() } else { "blocked".to_string() },
            owner: "ruic-coder".into(),
            done: if ok { task.target.clone() } else { String::new() },
            decisions: vec![format!("backend: {}", backend.name())],
            remaining: if ok { vec![] } else { vec![task.target.clone()] },
            artifacts: if ok { vec![task.target.clone()] } else { vec![] },
            updated_at: chrono::Utc::now().to_rfc3339(),
            signatures: signature.clone().into_iter().collect(),
        };
        commons.record_contract(&contract)?;
        if !ok {
            commons.record_trybox(&format!("{{E:{}}}", result.steps), &task.id)?;
        }
        emit(&store, &messenger, &bus, if ok { "task.completed" } else { "task.failed" }, json!({
            "entity":task.id,
            "ok":ok,
            "steps":result.steps,
            "escalated":result.escalated,
            "blocked":result.blocked,
            "signature":signature,
        }))?;
        emit(&store, &messenger, &bus, "presence.update", json!({
            "entity":"presence:engineer",
            "modelId":crate::model::coder().id,
            "role":"engineer",
            "status":"idle",
            "taskId":task.id
        }))?;
        if result.escalated {
            emit(&store, &messenger, &bus, "presence.update", json!({
                "entity":"presence:critic",
                "modelId":crate::model::critic().id,
                "role":"critic",
                "status":"reviewing",
                "taskId":task.id
            }))?;
        }
        // Checkpoint: rewrite the task graph after every component.
        store.write(
            "TASK_GRAPH.okf.md",
            OkfDoc::new(okf::types::TASK_GRAPH, "TASK_GRAPH", render_task_graph(&tasks, &store)),
            WriteMode::Force,
        )?;
    }

    // Phase 7 — Integration verification.
    let tiers = verify::run_all(&project, &ir)?;
    let gates = verify::all_green(&tiers);
    store.write(
        "REVIEW.okf.md",
        report::review_doc(&tiers),
        WriteMode::Force,
    )?;
    emit(&store, &messenger, &bus, "phase.change", json!({"entity":"phase","phase":"integration","ok":gates}))?;

    // Phase 8 — Delivery.
    let notes = json!({
        "backend": backend.name(),
        "tasks": tasks.len(),
        "completed": completed,
        "tiers": tiers.iter().map(|t| json!({"tier":t.tier,"ok":t.ok})).collect::<Vec<_>>(),
        "eval": eval::quick_metrics(),
    });
    let text = report::render(&opts.brief, &ir, &tiers, tasks.len(), completed, Some(&notes));
    report::write(&store, &text)?;
    store.rebuild_snapshot()?;
    commons.sync_from_memory(&store)?;
    emit(&store, &messenger, &bus, "run.completed", json!({"entity":"run","ok":gates,"report":"REPORT.okf.md"}))?;

    let ok = gates && completed == tasks.len();
    Ok(PipelineResult {
        ok,
        status: if ok { "delivered" } else { "delivered-with-findings" }.into(),
        report: json!({
            "ok": ok,
            "status": if ok {"delivered"} else {"delivered-with-findings"},
            "project": project,
            "tasks": tasks.len(),
            "completed": completed,
            "tiers": tiers,
            "report": text,
        }),
    })
}

/// Record an event and route it to subscribed model roles as crew-chat turns.
fn emit(
    store: &MemoryStore,
    messenger: &Messenger<'_>,
    bus: &TopicBus,
    event_type: &str,
    payload: Value,
) -> Result<Event> {
    let event = store.record(event_type, payload)?;
    for message in bus.dispatch(&event) {
        messenger.post(message)?;
    }
    Ok(event)
}

#[derive(Debug, Clone)]
struct Task {
    id: String,
    spec: String,
    contract: String,
    target: String,
}

fn plan_tasks(ir: &ContractIR) -> Vec<Task> {
    let mut tasks = Vec::new();
    for e in &ir.api.endpoints {
        let id = format!("T-{:02}", tasks.len() + 1);
        tasks.push(Task {
            id,
            spec: format!("Implement {} {} with auth={} and validation", e.method, e.path, e.auth),
            contract: format!(
                "{} {}\nrequest: {}\nresponse: {}\nerrors: {}\npermission: {}",
                e.method,
                e.path,
                e.request.clone().unwrap_or_else(|| "none".into()),
                e.response.clone().unwrap_or_else(|| "Unit".into()),
                e.errors.iter().map(|x| x.code.to_string()).collect::<Vec<_>>().join(","),
                e.permission.clone().unwrap_or_else(|| "public".into())
            ),
            target: format!("src/handler.rs#{}", e.operation_id),
        });
    }
    for ent in &ir.entities {
        let id = format!("T-{:02}", tasks.len() + 1);
        tasks.push(Task {
            id,
            spec: format!("Implement repository and migration for {}", ent.name),
            contract: format!(
                "entity {} table {} fields {}",
                ent.name,
                ent.table,
                ent.fields.iter().map(|f| format!("{}:{}", f.name, f.ty)).collect::<Vec<_>>().join(",")
            ),
            target: format!("src/repository.rs#{}", ent.name),
        });
    }
    tasks
}

fn render_task_graph(tasks: &[Task], store: &MemoryStore) -> String {
    let done = done_task_ids(store);
    let mut s = String::from("# Task Graph\n\nPacks: rust, axum-sqlx\n\n");
    for t in tasks {
        s.push_str(&format!(
            "- [{}] {} :: {} [packs: rust, axum-sqlx] -> {}\n",
            if done.contains(&t.id) { "x" } else { " " },
            t.id,
            t.spec,
            t.target
        ));
    }
    s
}

fn done_task_ids(store: &MemoryStore) -> std::collections::BTreeSet<String> {
    store
        .events()
        .into_iter()
        .filter(|e| e.event_type == "task.completed")
        .filter_map(|e| e.payload.get("entity").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .collect()
}

fn architecture(brief: &str, spec_body: &str) -> String {
    let lower = format!("{brief} {spec_body}").to_ascii_lowercase();
    let persistence = lower.contains("database") || lower.contains("postgres") || lower.contains("persist");
    let frontend = lower.contains("frontend") || lower.contains("ui") || lower.contains("web");
    let mut s = String::from("# Architecture\n\nFixed five-domain taxonomy (conditional components omitted).\n\n");
    s.push_str("## 1. System architecture and API layer\nHandlers, middleware, OpenAPI surface, health and metrics endpoints.\n");
    s.push_str("## 2. Domain core and business logic\nServices and invariants derived from the specification.\n");
    if persistence {
        s.push_str("## 3. Persistence and data access\nRepositories, migrations and parameterized transactions.\n");
    } else {
        s.push_str("## 3. Persistence and data access — omitted (no persistence requested)\n");
    }
    if frontend {
        s.push_str("## 4. Frontend\nConsumes the generated OpenAPI contract only (v1 scope).\n");
    } else {
        s.push_str("## 4. Frontend — omitted (backend-only project)\n");
    }
    s.push_str("## 5. Deployment and infrastructure\nRuntime configuration, health probes and deployment instructions.\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OfflineBackend;

    fn opts(workspace: &PathBuf) -> Options {
        Options {
            brief: "build a payment API with JWT auth and Postgres".into(),
            profile: Profile::Backend,
            workspace: workspace.clone(),
            output: PathBuf::from("output/generated-service"),
            yes: true,
            resume: false,
            cancel: None,
        }
    }

    #[test]
    fn full_pipeline_delivers() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = Config::from_home(tmp.path().join("home"));
        let r = run(opts(&tmp.path().to_path_buf()), Arc::new(OfflineBackend), &cfg).unwrap();
        assert!(r.ok, "{}", r.status);
        assert!(r.report["tasks"].as_u64().unwrap() > 0);
        assert!(tmp.path().join("SPECIFICATION.okf.md").exists());
        assert!(tmp.path().join("output/generated-service/openapi.yaml").exists());
        assert!(tmp.path().join("REPORT.okf.md").exists());
        // Orchestration layer: signed crew messages + hash-chained journal.
        let raw = std::fs::read_to_string(tmp.path().join("COMMONS/STATE/messages.json")).unwrap();
        let v: Value = serde_json::from_str(&raw).unwrap();
        assert!(v["messages"].as_array().map(|a| a.len()).unwrap_or(0) > 0);
        let log = crate::eventlog::EventLog::open(tmp.path().join("EVENTS.jsonl")).unwrap();
        assert!(log.verify_chain().is_ok());
        assert!(log.events().iter().any(|e| e.event_type == "message.posted"));
        assert!(log.events().iter().any(|e| e.event_type == "presence.update"));
    }

    #[test]
    fn gate_blocks_without_yes() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = Config::from_home(tmp.path().join("home"));
        let mut o = opts(&tmp.path().to_path_buf());
        o.yes = false;
        let r = run(o, Arc::new(OfflineBackend), &cfg).unwrap();
        assert!(!r.ok);
        assert!(r.status.contains("awaiting-approval"));
    }
}
