//! Unified CLI: every verb is offline after the one-time model download. Every
//! state-changing command writes events the user can inspect (plan section 9).

use crate::config::Config;
use crate::memory::{MemoryStore, WriteMode};
use crate::model::{self, ModelBackend};
use crate::questionary::Profile;
use anyhow::{anyhow, Result};
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(name = "ruic", version, about = "RUIC - local-first specification-driven code generation agent")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Query hardware, validate budgets, verify models, print placement matrix.
    Doctor {
        #[arg(long)] json: bool,
    },
    /// Initialize a project through the structured interview.
    Init {
        #[arg(long)] brief: String,
        #[arg(long, default_value = "backend")] profile: String,
        #[arg(long)] yes: bool,
    },
    /// Run the full nine-phase pipeline.
    Run {
        #[arg(long)] brief: String,
        #[arg(long, default_value = "backend")] profile: String,
        #[arg(long, default_value = "output/generated-service")] output: String,
        #[arg(long)] yes: bool,
        #[arg(long)] resume: bool,
    },
    /// Render contracts from a brief without running the pipeline.
    Contracts {
        #[arg(long)] brief: String,
        #[arg(long, default_value = "contracts")] output: String,
    },
    /// Generate only the scaffold for a brief.
    Scaffold {
        #[arg(long)] brief: String,
        #[arg(long, default_value = "output/generated-service")] output: String,
    },
    /// Run the five verification tiers on a generated project.
    Verify {
        #[arg(long)] project: PathBuf,
    },
    /// Run the Phase 0 evaluation gate.
    Eval {
        #[arg(long, default_value_t = crate::eval::DEFAULT_TASKS)] tasks: usize,
        #[arg(long)] json: bool,
    },
    /// List bundled language packs and validate the four pack rules.
    Packs,
    /// Inspect or verify installed model files.
    Models {
        #[arg(value_enum)] action: ModelAction,
    },
    /// Inspect the OKF memory store.
    Memory {
        #[arg(value_enum)] action: MemoryAction,
    },
    /// Inspect model-to-model crew messages.
    Messages,
    /// Verify the hash-chained event journal.
    VerifyChain,
    /// Serve the loopback Ollama-compatible bridge for the Control Deck.
    Serve {
        #[arg(long)] port: Option<u16>,
    },
    /// Show pipeline status from the current workspace.
    Status,
    /// Print the delivery report.
    Report,
    /// Show the effective configuration.
    Config,
    /// Show the fixed five-domain crew/taxonomy.
    Crew,
}

#[derive(ValueEnum, Clone, Debug)]
pub enum ModelAction {
    List,
    Verify,
}

#[derive(ValueEnum, Clone, Debug)]
pub enum MemoryAction {
    Events,
    Snapshot,
    Replay,
    VerifyChain,
    Diff,
}

fn workspace() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn backend(config: &Config) -> Arc<dyn ModelBackend> {
    model::default_backend(config.offline, config).into()
}

fn options(brief: String, profile: &str, output: String, yes: bool, resume: bool) -> crate::pipeline::Options {
    crate::pipeline::Options {
        brief,
        profile: Profile::from_str(profile),
        workspace: workspace(),
        output: PathBuf::from(output),
        yes,
        resume,
        cancel: None,
    }
}

pub fn dispatch(cli: Cli) -> Result<()> {
    let mut config = Config::load()?;
    config.ensure_dirs()?;
    match cli.command {
        Commands::Doctor { json } => crate::doctor::run(&config, json),
        Commands::Init { brief, profile, yes } => {
            if !yes {
                println!("Interview gate: pass --yes to approve the generated specification.");
                return Ok(());
            }
            let ir = crate::questionary::run(Profile::from_str(&profile), &brief, Default::default());
            if !ir.gate() {
                return Err(anyhow!("completeness below 0.95"));
            }
            let store = MemoryStore::new(workspace());
            let spec = crate::questionary::to_spec(&ir).approved();
            store.write("SPECIFICATION.okf.md", spec, WriteMode::Force)?;
            println!("Wrote SPECIFICATION.okf.md ({})", crate::questionary::describe(ir.profile));
            Ok(())
        }
        Commands::Run { brief, profile, output, yes, resume } => {
            let r = crate::pipeline::run(options(brief, &profile, output, yes, resume), backend(&config), &config)?;
            println!("{}", serde_json::to_string_pretty(&json!({
                "ok": r.ok,
                "status": r.status,
                "tasks": r.report["tasks"],
                "completed": r.report["completed"],
            }))?);
            Ok(())
        }
        Commands::Contracts { brief, output } => {
            let spec = crate::okf::OkfDoc::new("specification", "cli-brief", format!("# {brief}\n- GET /health\n"));
            let ir = crate::contracts::ContractIR::parse(&spec, None);
            std::fs::create_dir_all(&output)?;
            std::fs::write(PathBuf::from(&output).join("openapi.yaml"), ir.render_openapi())?;
            std::fs::write(PathBuf::from(&output).join("migration.sql"), ir.render_sql())?;
            std::fs::write(PathBuf::from(&output).join("types.rs"), ir.render_types())?;
            std::fs::write(PathBuf::from(&output).join("security.okf.md"), ir.render_security())?;
            println!("Rendered 4 deterministic contracts into {output}");
            Ok(())
        }
        Commands::Scaffold { brief, output } => {
            let spec = crate::okf::OkfDoc::new("specification", "cli-brief", format!("# {brief}\n- GET /health\n"));
            let ir = crate::contracts::ContractIR::parse(&spec, None);
            let p = PathBuf::from(output);
            crate::scaffold::create_project(&p, &ir)?;
            println!("Scaffolded {}", p.display());
            Ok(())
        }
        Commands::Verify { project } => {
            let spec = crate::okf::OkfDoc::new("specification", "cli", "# verify\n- GET /health\n");
            let ir = crate::contracts::ContractIR::parse(&spec, None);
            let tiers = crate::verify::run_all(&project, &ir)?;
            for t in &tiers {
                println!("tier {} {:35} {}", t.tier, t.name, if t.ok { "PASS" } else { "FAIL" });
            }
            if !crate::verify::all_green(&tiers) {
                std::process::exit(2);
            }
            Ok(())
        }
        Commands::Eval { tasks, json } => {
            let r = crate::eval::run(backend(&config), tasks, &config);
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                println!("Phase 0 eval gate — {} tasks on {}", r.tasks, r.model);
                println!("  first pass:     {:.0}%", r.first_pass_rate * 100.0);
                println!("  after retry:    {:.0}%", r.after_retry_rate * 100.0);
                println!("  after critic:   {:.0}%", r.after_critic_rate * 100.0);
                println!("  contract tests: {:.0}%", r.contract_pass_rate * 100.0);
                println!("  mean steps:     {:.2}", r.mean_steps);
                println!("  gate:           {}", r.gate);
            }
            Ok(())
        }
        Commands::Packs => {
            let dir = crate::config::data_dir().join("packs");
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
                .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".okf.md")).collect())
                .unwrap_or_default();
            files.sort();
            if files.is_empty() {
                println!("No bundled packs found in {}", dir.display());
            }
            for f in files {
                let text = std::fs::read_to_string(&f)?;
                match crate::packs::parse(&text) {
                    Ok(p) => match p.validate() {
                        Ok(()) => println!("OK   {} v{} ({} verifiers, {} eval tasks)", p.meta.id, p.meta.version, p.meta.toolchain.verifiers().len(), p.meta.eval_tasks.len()),
                        Err(e) => println!("FAIL {} — {e}", p.meta.id),
                    },
                    Err(e) => println!("FAIL {} — {e}", f.display()),
                }
            }
            Ok(())
        }
        Commands::Models { action } => match action {
            ModelAction::List => {
                println!("orchestrator: {} {} ({}MB)", model::orchestrator().id, model::orchestrator().quant, model::orchestrator().weights_mb);
                println!("coder:        {} {} ({}MB)", model::coder().id, model::coder().quant, model::coder().weights_mb);
                println!("critic:       {} {} ({}MB)", model::critic().id, model::critic().quant, model::critic().weights_mb);
                println!("tier B:       {} {} ({}MB)", model::coder_7b().id, model::coder_7b().quant, model::coder_7b().weights_mb);
                println!("model directory: {}", config.models_dir.display());
                Ok(())
            }
            ModelAction::Verify => {
                let mut bad = 0;
                for spec in [model::orchestrator(), model::coder(), model::critic(), model::coder_7b()] {
                    let p = config.models_dir.join(format!("{}.gguf", spec.id));
                    if p.exists() {
                        let bytes = std::fs::read(&p)?;
                        println!("{} {} — sha256 {}", spec.id, spec.quant, crate::okf::sha256_bytes(&bytes));
                    } else {
                        println!("{} — not installed", spec.id);
                        bad += 1;
                    }
                }
                if bad > 0 {
                    println!("{bad} model(s) not installed; the offline backend will be used.");
                }
                Ok(())
            }
        },
        Commands::Memory { action } => {
            let store = MemoryStore::new(workspace());
            match action {
                MemoryAction::Events => {
                    for e in store.events() {
                        println!("{} {} {}", e.id, e.event_type, e.payload);
                    }
                }
                MemoryAction::Snapshot => {
                    println!("{}", serde_json::to_string_pretty(&store.snapshot()?)?);
                }
                MemoryAction::Replay => {
                    let s = store.rebuild_snapshot()?;
                    println!("Rebuilt snapshot from {} events", s["eventCount"]);
                }
                MemoryAction::VerifyChain => {
                    let log = crate::eventlog::EventLog::open(store.root.join("EVENTS.jsonl"))?;
                    let n = log.verify_chain()?;
                    println!("chain OK: {n} events, head {}", log.head_hash());
                }
                MemoryAction::Diff => {
                    println!("{}", serde_json::to_string_pretty(&store.diff()?)?);
                }
            }
            Ok(())
        }
        Commands::VerifyChain => {
            let log = crate::eventlog::EventLog::open(workspace().join("EVENTS.jsonl"))?;
            let n = log.verify_chain()?;
            println!("chain OK: {n} events, head {}", log.head_hash());
            Ok(())
        }
        Commands::Messages => {
            let commons = crate::commons::CommonsStore::new(workspace().join("COMMONS"));
            let raw = commons.read_json("STATE/messages.json")?;
            let msgs: Vec<crate::messaging::Message> = serde_json::from_value(
                raw.get("messages").cloned().unwrap_or_else(|| serde_json::json!([])),
            )
            .unwrap_or_default();
            for m in msgs {
                println!("{} [{}] {} ({}) -> {} ({}) :: {} | sig {}",
                    m.id, m.channel, m.from_model, m.from_role, m.to_model, m.to_role,
                    m.body, &m.signature.output_hash[..12]);
            }
            Ok(())
        }
        Commands::Serve { port } => {
            if let Some(p) = port {
                config.bridge_port = p;
            }
            let b = backend(&config);
            crate::bridge::serve(config, b)
        }
        Commands::Status => {
            let store = MemoryStore::new(workspace());
            let events = store.events();
            let phase = events.iter().rev().find(|e| e.event_type == "phase.change")
                .and_then(|e| e.payload.get("phase").and_then(|v| v.as_str()))
                .unwrap_or("idle");
            println!("RUIC status: {phase} ({} events)", events.len());
            Ok(())
        }
        Commands::Report => {
            let p = workspace().join("REPORT.md");
            if p.exists() {
                println!("{}", std::fs::read_to_string(p)?);
            } else {
                println!("No REPORT.md in the current workspace. Run `ruic run` first.");
            }
            Ok(())
        }
        Commands::Config => {
            println!("{}", serde_json::to_string_pretty(&json!({
                "home": config.home,
                "packs": config.packs_dir,
                "models": config.models_dir,
                "bridge": config.bridge_addr(),
                "coder_ctx": config.coder_ctx(),
                "orchestrator_ctx": config.orchestrator_ctx,
                "offline": config.offline,
                "data": crate::config::data_dir(),
            }))?);
            Ok(())
        }
        Commands::Crew => {
            println!("Fixed five-domain planning taxonomy:");
            println!("  1. System architecture and API layer");
            println!("  2. Domain core and business logic");
            println!("  3. Persistence and data access");
            println!("  4. Frontend");
            println!("  5. Deployment and infrastructure");
            println!("\nModel roster:");
            println!("  orchestrator / planner / scheduler: {}", model::orchestrator().id);
            println!("  coder (all languages, pack-driven): {}", model::coder().id);
            println!("  critic (escalation only):           {}", model::critic().id);
            Ok(())
        }
    }
}
