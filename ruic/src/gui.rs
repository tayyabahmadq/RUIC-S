//! Native Control Deck GUI (egui/eframe) — the Rust replacement for Electron.
//!
//! Design system (strict):
//!  - flat zinc/slate surfaces, one brand accent, no gradients or glows
//!  - real drawn line icons, never emoji or decorative glyphs
//!  - operational status only (no meaningless badges)
//!  - flat hierarchy: panels + dividers, never nested cards
//!  - consistent radii: outer panels 14px, inner interactive elements 10px
//!  - proximity grouping for metadata / amounts / timestamps
//!  - no loop animations; only hover/active/load feedback

use crate::config::Config;
use crate::eventlog::Event;
use crate::memory::MemoryStore;
use crate::model::{self, ModelBackend};
use crate::pipeline::{self, Options};
use crate::questionary::Profile;
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

// Flat, restrained palette. Neutral surfaces + one brand accent.
const BG: Color32 = Color32::from_rgb(11, 12, 14);
const SURFACE: Color32 = Color32::from_rgb(17, 18, 21);
const BORDER: Color32 = Color32::from_rgb(39, 42, 48);
const TEXT: Color32 = Color32::from_rgb(231, 233, 236);
const MUTED: Color32 = Color32::from_rgb(139, 144, 154);
const ACCENT: Color32 = Color32::from_rgb(94, 145, 220);
const ACCENT_DIM: Color32 = Color32::from_rgb(29, 41, 59);
// Operational status colours only (settled / pending / failed equivalents).
const OK: Color32 = Color32::from_rgb(78, 201, 176);
const WARN: Color32 = Color32::from_rgb(212, 165, 63);
const FAIL: Color32 = Color32::from_rgb(244, 135, 113);

const OUTER_RADIUS: u8 = 14;
const INNER_RADIUS: u8 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Chat,
    Overview,
    Command,
    Findings,
    Crew,
    CrewChat,
    Preview,
}

impl View {
    fn all() -> [(View, &'static str, Icon); 7] {
        [
            (View::Chat, "Chat", Icon::Chat),
            (View::Overview, "Overview", Icon::Grid),
            (View::Command, "Command", Icon::Terminal),
            (View::Findings, "Findings", Icon::Shield),
            (View::Crew, "Crew", Icon::Users),
            (View::CrewChat, "Crew Chat", Icon::Messages),
            (View::Preview, "Preview", Icon::Frame),
        ]
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Chat,
    Grid,
    Terminal,
    Shield,
    Users,
    Messages,
    Frame,
    Send,
    Stop,
    Play,
    Refresh,
    Check,
    Alert,
    File,
}

fn apply_visuals(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = SURFACE;
    v.window_fill = BG;
    v.extreme_bg_color = BG;
    v.faint_bg_color = SURFACE;
    v.window_corner_radius = egui::CornerRadius::same(OUTER_RADIUS);
    v.menu_corner_radius = egui::CornerRadius::same(INNER_RADIUS);
    v.widgets.noninteractive.corner_radius = egui::CornerRadius::same(INNER_RADIUS);
    v.widgets.inactive.corner_radius = egui::CornerRadius::same(INNER_RADIUS);
    v.widgets.hovered.corner_radius = egui::CornerRadius::same(INNER_RADIUS);
    v.widgets.active.corner_radius = egui::CornerRadius::same(INNER_RADIUS);
    v.widgets.noninteractive.bg_stroke.color = BORDER;
    v.widgets.inactive.bg_stroke.color = BORDER;
    v.widgets.noninteractive.fg_stroke.color = TEXT;
    v.widgets.inactive.fg_stroke.color = TEXT;
    v.selection.bg_fill = ACCENT_DIM;
    ctx.set_visuals(v);
}

/// Draw a 1.5px line icon in a fixed square. No text glyphs, no emoji.
fn icon(ui: &mut egui::Ui, kind: Icon, color: Color32, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
    let p = ui.painter();
    let pt = |x: f32, y: f32| Pos2::new(rect.min.x + rect.width() * x, rect.min.y + rect.height() * y);
    let line = |pts: Vec<Pos2>| {
        p.line(pts, egui::epaint::PathStroke::new(1.5, color));
    };
    match kind {
        Icon::Chat => {
            line(vec![pt(0.12, 0.18), pt(0.88, 0.18), pt(0.88, 0.70), pt(0.40, 0.70), pt(0.22, 0.86), pt(0.22, 0.70), pt(0.12, 0.70), pt(0.12, 0.18)]);
        }
        Icon::Grid => {
            for (x, y) in [(0.14, 0.14), (0.57, 0.14), (0.14, 0.57), (0.57, 0.57)] {
                p.rect_stroke(Rect::from_min_size(pt(x, y), Vec2::splat(0.29 * size)), egui::CornerRadius::same(2), Stroke::new(1.5, color), egui::StrokeKind::Middle);
            }
        }
        Icon::Terminal => {
            line(vec![pt(0.16, 0.22), pt(0.52, 0.50), pt(0.16, 0.78)]);
            line(vec![pt(0.58, 0.74), pt(0.86, 0.74)]);
        }
        Icon::Shield => {
            line(vec![pt(0.50, 0.12), pt(0.84, 0.26), pt(0.80, 0.60), pt(0.50, 0.88), pt(0.20, 0.60), pt(0.16, 0.26), pt(0.50, 0.12)]);
            line(vec![pt(0.50, 0.34), pt(0.50, 0.58)]);
            p.circle_filled(pt(0.50, 0.70), 1.5, color);
        }
        Icon::Users => {
            p.circle_stroke(pt(0.38, 0.32), 0.13 * size, Stroke::new(1.5, color));
            line(vec![pt(0.14, 0.84), pt(0.14, 0.68), pt(0.62, 0.68), pt(0.62, 0.84)]);
            line(vec![pt(0.68, 0.22), pt(0.80, 0.34), pt(0.68, 0.46)]);
        }
        Icon::Messages => {
            line(vec![pt(0.10, 0.20), pt(0.68, 0.20), pt(0.68, 0.58), pt(0.36, 0.58), pt(0.20, 0.74), pt(0.20, 0.58), pt(0.10, 0.58), pt(0.10, 0.20)]);
            line(vec![pt(0.36, 0.42), pt(0.90, 0.42), pt(0.90, 0.80), pt(0.58, 0.80)]);
        }
        Icon::Frame => {
            p.rect_stroke(Rect::from_min_size(pt(0.10, 0.16), Vec2::new(0.80 * size, 0.68 * size)), egui::CornerRadius::same(3), Stroke::new(1.5, color), egui::StrokeKind::Middle);
            line(vec![pt(0.10, 0.34), pt(0.90, 0.34)]);
        }
        Icon::Send => {
            line(vec![pt(0.16, 0.50), pt(0.84, 0.16), pt(0.64, 0.84), pt(0.48, 0.60), pt(0.16, 0.50)]);
            line(vec![pt(0.48, 0.60), pt(0.84, 0.16)]);
        }
        Icon::Stop => {
            p.rect_filled(Rect::from_min_size(pt(0.28, 0.28), Vec2::splat(0.44 * size)), egui::CornerRadius::same(2), color);
        }
        Icon::Play => {
            line(vec![pt(0.28, 0.18), pt(0.82, 0.50), pt(0.28, 0.82), pt(0.28, 0.18)]);
        }
        Icon::Refresh => {
            p.circle_stroke(pt(0.50, 0.50), 0.32 * size, Stroke::new(1.5, color));
            line(vec![pt(0.50, 0.18), pt(0.66, 0.12), pt(0.60, 0.28)]);
        }
        Icon::Check => {
            line(vec![pt(0.18, 0.52), pt(0.42, 0.76), pt(0.84, 0.24)]);
        }
        Icon::Alert => {
            line(vec![pt(0.50, 0.14), pt(0.88, 0.84), pt(0.12, 0.84), pt(0.50, 0.14)]);
            line(vec![pt(0.50, 0.42), pt(0.50, 0.64)]);
            p.circle_filled(pt(0.50, 0.74), 1.4, color);
        }
        Icon::File => {
            line(vec![pt(0.24, 0.12), pt(0.62, 0.12), pt(0.80, 0.30), pt(0.80, 0.88), pt(0.24, 0.88), pt(0.24, 0.12)]);
            line(vec![pt(0.62, 0.12), pt(0.62, 0.30), pt(0.80, 0.30)]);
        }
    }
    response
}

fn status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(7.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.0, color);
}

pub struct DeckApp {
    view: View,
    config: Config,
    workspace: String,
    brief: String,
    goal: String,
    profile: String,
    output: String,
    yes: bool,
    resume: bool,
    events: Vec<Event>,
    running: bool,
    cancel: Arc<AtomicBool>,
    result_rx: Option<mpsc::Receiver<Value>>,
    status: String,
    last_refresh: Instant,
    output_files: Vec<(String, PathBuf)>,
    selected_file: Option<PathBuf>,
    file_content: String,
    review_tiers: Vec<(u8, String, bool)>,
    messages: Vec<crate::messaging::Message>,
    presence: Vec<(String, String, String)>,
    chain_valid: bool,
    bridge_on: bool,
}

impl DeckApp {
    pub fn new() -> Self {
        let config = Config::load().unwrap_or_else(|_| {
            Config::from_home(PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into())).join(".ruic"))
        });
        let workspace = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .to_string_lossy()
            .to_string();
        Self {
            view: View::Chat,
            workspace,
            config,
            brief: String::new(),
            goal: "app builds".into(),
            profile: "backend".into(),
            output: "output/generated-service".into(),
            yes: true,
            resume: false,
            events: Vec::new(),
            running: false,
            cancel: Arc::new(AtomicBool::new(false)),
            result_rx: None,
            status: "engine ready".into(),
            last_refresh: Instant::now(),
            output_files: Vec::new(),
            selected_file: None,
            file_content: String::new(),
            review_tiers: Vec::new(),
            messages: Vec::new(),
            presence: Vec::new(),
            chain_valid: true,
            bridge_on: false,
        }
    }

    fn output_dir(&self) -> PathBuf {
        let p = PathBuf::from(&self.output);
        if p.is_absolute() { p } else { PathBuf::from(&self.workspace).join(p) }
    }

    fn root_events(&self) -> PathBuf {
        PathBuf::from(&self.workspace).join("EVENTS.jsonl")
    }

    fn phase(&self) -> String {
        self.events
            .iter()
            .rev()
            .find(|e| e.event_type == "phase.change")
            .and_then(|e| e.payload.get("phase").and_then(Value::as_str))
            .unwrap_or("idle")
            .to_string()
    }

    fn refresh(&mut self) {
        let store = MemoryStore::new(&self.workspace);
        self.events = store.events();
        self.chain_valid = crate::eventlog::EventLog::open(self.root_events())
            .map(|log| log.verify_chain().is_ok())
            .unwrap_or(false);
        let commons = crate::commons::CommonsStore::new(PathBuf::from(&self.workspace).join("COMMONS"));
        self.messages = crate::messaging::Messenger { memory: &store, commons: &commons }.messages();
        self.presence.clear();
        for e in &self.events {
            if e.event_type == "presence.update" {
                let role = e.payload.get("role").and_then(Value::as_str).unwrap_or("?").to_string();
                let status = e.payload.get("status").and_then(Value::as_str).unwrap_or("?").to_string();
                let task = e.payload.get("taskId").and_then(Value::as_str).unwrap_or("").to_string();
                self.presence.retain(|(r, _, _)| r != &role);
                self.presence.push((role, status, task));
            }
        }
        let out = self.output_dir();
        self.output_files = list_files(&out, &out);
        if let Some(p) = &self.selected_file {
            self.file_content = std::fs::read_to_string(p)
                .unwrap_or_else(|_| "Cannot display this file as UTF-8 text.".into());
        }
        self.review_tiers.clear();
        let review = PathBuf::from(&self.workspace).join("REVIEW.okf.md");
        if let Ok(text) = std::fs::read_to_string(review) {
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("- [") {
                    let ok = rest.starts_with('x');
                    let rest = &rest[3..];
                    let mut parts = rest.splitn(3, ']');
                    let _mark = parts.next();
                    let tier: u8 = parts.next().unwrap_or("0").trim().trim_start_matches("tier ").parse().unwrap_or(0);
                    let name = parts.next().unwrap_or("").trim().trim_start_matches(' ');
                    if tier > 0 && !name.is_empty() {
                        self.review_tiers.push((tier, name.replace(':', ""), ok));
                    }
                }
            }
        }
    }

    fn start_run(&mut self) {
        if self.running || self.brief.trim().is_empty() { return; }
        let (tx, rx) = mpsc::channel();
        self.result_rx = Some(rx);
        self.running = true;
        self.cancel.store(false, Ordering::Relaxed);
        self.status = "run started".into();

        let mut brief = self.brief.trim().to_string();
        let goal = self.goal.trim();
        if !goal.is_empty() && goal != "app builds" {
            brief.push_str(&format!(" Goal: {goal}"));
        }
        let profile = self.profile.clone();
        let output = self.output.clone();
        let workspace = PathBuf::from(&self.workspace);
        let config = self.config.clone();
        let cancel = self.cancel.clone();
        let yes = self.yes;
        let resume = self.resume;

        std::thread::spawn(move || {
            let backend: Arc<dyn ModelBackend> = model::default_backend(config.offline, &config).into();
            let opts = Options {
                brief,
                profile: Profile::from_str(&profile),
                workspace,
                output: PathBuf::from(output),
                yes,
                resume,
                cancel: Some(cancel),
            };
            let result = match pipeline::run(opts, backend, &config) {
                Ok(r) => r.report,
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            };
            let _ = tx.send(result);
        });
    }

    fn abort(&mut self) {
        if self.running {
            self.cancel.store(true, Ordering::Relaxed);
            self.status = "abort requested".into();
        }
    }

    fn start_bridge(&mut self) {
        if self.bridge_on { return; }
        let config = self.config.clone();
        let backend: Arc<dyn ModelBackend> = model::default_backend(config.offline, &config).into();
        std::thread::spawn(move || {
            if let Err(e) = crate::bridge::serve(config, backend) {
                eprintln!("bridge stopped: {e}");
            }
        });
        self.bridge_on = true;
        self.status = format!("bridge on {}", self.config.bridge_addr());
    }
}

impl eframe::App for DeckApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        apply_visuals(ctx);
        if self.running && self.last_refresh.elapsed() >= Duration::from_millis(200) {
            self.refresh();
            self.last_refresh = Instant::now();
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        if let Some(rx) = &self.result_rx {
            if let Ok(result) = rx.try_recv() {
                self.running = false;
                self.result_rx = None;
                self.status = if result.get("ok").and_then(Value::as_bool).unwrap_or(false) {
                    "run delivered".into()
                } else {
                    result.get("error").and_then(Value::as_str).unwrap_or("run delivered with findings").to_string()
                };
                self.refresh();
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Top bar: only operational status, no decorative badges.
        egui::panel::Panel::top("top").show(ui, |ui| {
            ui.horizontal(|ui| {
                icon(ui, Icon::Grid, ACCENT, 16.0);
                ui.label(egui::RichText::new("RUIC / Control Deck").strong());
                ui.separator();
                status_dot(ui, if self.running { WARN } else { MUTED });
                ui.colored_label(TEXT, format!("phase: {}", self.phase()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.bridge_on {
                        status_dot(ui, OK);
                        ui.colored_label(TEXT, "bridge");
                    }
                    status_dot(ui, if self.chain_valid { OK } else { FAIL });
                    ui.colored_label(TEXT, if self.chain_valid { "journal verified" } else { "journal invalid" });
                });
            });
        });

        // Left navigation: line icons + labels, flat sections.
        egui::panel::Panel::left("nav").default_size(186.0).show(ui, |ui| {
            ui.add_space(8.0);
            ui.colored_label(MUTED, egui::RichText::new("WORKSPACE").small().strong());
            ui.separator();
            for (view, label, kind) in View::all() {
                let selected = self.view == view;
                let ir = icon(ui, kind, if selected { ACCENT } else { MUTED }, 16.0);
                let lr = ui.selectable_label(selected, label);
                if ir.clicked() || lr.clicked() {
                    self.view = view;
                }
            }
            ui.add_space(14.0);
            ui.colored_label(MUTED, egui::RichText::new("FIVE DOMAINS").small().strong());
            ui.separator();
            for d in ["Architecture / API", "Domain core", "Persistence", "Frontend", "Deployment"] {
                ui.colored_label(MUTED, egui::RichText::new(d).small());
            }
            ui.add_space(14.0);
            ui.colored_label(MUTED, egui::RichText::new("COMMONS").small().strong());
            ui.separator();
            ui.colored_label(MUTED, egui::RichText::new("BRIEF.md · STATE/ · WORKSPACE/").small());
            ui.colored_label(MUTED, egui::RichText::new("contracts · trybox · guides · vectors").small());
        });

        egui::panel::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                status_dot(ui, if self.chain_valid { OK } else { FAIL });
                ui.colored_label(MUTED, format!("{} events", self.events.len()));
                ui.separator();
                ui.colored_label(MUTED, &self.workspace);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.colored_label(MUTED, &self.status);
                });
            });
        });

        egui::panel::CentralPanel::default().show(ui, |ui| match self.view {
            View::Chat => self.ui_chat(ui),
            View::Overview => self.ui_overview(ui),
            View::Command => self.ui_command(ui),
            View::Findings => self.ui_findings(ui),
            View::Crew => self.ui_crew(ui),
            View::CrewChat => self.ui_crew_chat(ui),
            View::Preview => self.ui_preview(ui),
        });
    }
}

impl DeckApp {
    fn ui_chat(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            icon(ui, Icon::Chat, ACCENT, 18.0);
            ui.heading("Chat");
            ui.separator();
            status_dot(ui, if self.running { WARN } else { MUTED });
            ui.colored_label(MUTED, self.phase());
        });
        ui.separator();

        if self.events.is_empty() {
            ui.add_space(32.0);
            ui.vertical_centered(|ui| {
                ui.colored_label(TEXT, egui::RichText::new("RUIC").size(30.0).strong());
                ui.add_space(6.0);
                ui.label(egui::RichText::new("What should the crew build?").size(16.0));
                ui.add_space(4.0);
                ui.colored_label(MUTED, "One brief in. Contracts render deterministically, the coder fills stubs, and five verification tiers decide what ships.");
            });
            ui.add_space(18.0);
            ui.vertical_centered(|ui| {
                for quick in [
                    "build a payment API with JWT auth and Postgres",
                    "build a trivial greeting service",
                    "write documentation for a calculator app",
                ] {
                    if ui.button(quick).clicked() && !self.running {
                        self.brief = quick.into();
                        self.start_run();
                    }
                }
            });
        }

        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("chat")
            .stick_to_bottom(true)
            .max_height((ui.available_height() - 116.0).max(60.0))
            .show(ui, |ui| {
                for (label, summary, time, color) in self.chat_rows() {
                    ui.horizontal(|ui| {
                        status_dot(ui, color);
                        ui.colored_label(MUTED, egui::RichText::new(label).small().strong());
                        ui.colored_label(MUTED, egui::RichText::new(time).small());
                        ui.label(summary);
                    });
                    ui.separator();
                }
            });

        ui.add_space(6.0);
        ui.separator();
        ui.horizontal(|ui| {
            if self.running {
                let abort_icon = icon(ui, Icon::Stop, FAIL, 14.0);
                if ui.add(egui::Button::new("Abort").fill(FAIL)).clicked() || abort_icon.clicked() {
                    self.abort();
                }
            }
            let send_icon = icon(ui, Icon::Send, ACCENT, 14.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.brief)
                    .hint_text("Describe what to build")
                    .desired_width(ui.available_width() - 96.0),
            );
            let send = ui.add(egui::Button::new("Send").fill(ACCENT));
            let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (send.clicked() || send_icon.clicked() || enter) && !self.running {
                self.start_run();
            }
        });
        ui.colored_label(MUTED, egui::RichText::new("Enter to send · runs are governed · contracts are rendered, never prompted").small());
    }

    fn ui_overview(&mut self, ui: &mut egui::Ui) {
        ui.heading("Overview");
        ui.separator();

        // Flat summary row: dividers, no nested cards.
        let phase = self.phase();
        let done = self.events.iter().filter(|e| e.event_type == "task.completed").count();
        let failed = self.events.iter().filter(|e| e.event_type == "task.failed").count();
        let open_findings = self.review_tiers.iter().filter(|(_, _, ok)| !ok).count();
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.colored_label(MUTED, egui::RichText::new("PHASE").small().strong());
                ui.colored_label(ACCENT, phase);
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.colored_label(MUTED, egui::RichText::new("TASKS").small().strong());
                ui.label(format!("{} done · {} failed", done, failed));
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.colored_label(MUTED, egui::RichText::new("FINDINGS").small().strong());
                ui.colored_label(if open_findings > 0 { FAIL } else { OK }, format!("{}", open_findings));
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.colored_label(MUTED, egui::RichText::new("EVENTS").small().strong());
                ui.label(format!("{}", self.events.len()));
            });
        });
        ui.separator();

        ui.label(egui::RichText::new("Task ledger").strong());
        egui::Grid::new("ledger").num_columns(3).striped(true).show(ui, |ui| {
            ui.colored_label(MUTED, egui::RichText::new("TASK").small().strong());
            ui.colored_label(MUTED, egui::RichText::new("STATUS").small().strong());
            ui.colored_label(MUTED, egui::RichText::new("DETAIL").small().strong());
            ui.end_row();
            for e in self.events.iter().filter(|e| matches!(e.event_type.as_str(), "task.completed" | "task.failed")) {
                let id = e.payload.get("entity").and_then(Value::as_str).unwrap_or("?");
                let ok = e.event_type == "task.completed";
                let status = if ok { "completed" } else { "failed" };
                let sig = e.payload.get("signature");
                let signer = sig.and_then(|s| s.get("modelId")).and_then(Value::as_str).unwrap_or("—");
                let hash = sig.and_then(|s| s.get("outputHash")).and_then(Value::as_str).unwrap_or("");
                let detail = format!(
                    "{} steps · signed by {}{}",
                    e.payload.get("steps").map(|v| v.to_string()).unwrap_or_else(|| "?".into()),
                    signer,
                    if hash.is_empty() { String::new() } else { format!(" · {}", &hash[..10]) }
                );
                ui.label(id);
                ui.horizontal(|ui| {
                    status_dot(ui, if ok { OK } else { FAIL });
                    ui.colored_label(if ok { OK } else { FAIL }, status);
                });
                ui.colored_label(MUTED, detail);
                ui.end_row();
            }
        });
        ui.separator();

        ui.label(egui::RichText::new("Event stream").strong());
        egui::ScrollArea::vertical().max_height(210.0).show(ui, |ui| {
            for (label, summary, time, color) in self.chat_rows().into_iter().rev() {
                ui.horizontal(|ui| {
                    status_dot(ui, color);
                    ui.colored_label(MUTED, egui::RichText::new(label).small().strong());
                    ui.colored_label(MUTED, egui::RichText::new(time).small());
                    ui.label(summary);
                });
            }
        });
    }

    fn ui_command(&mut self, ui: &mut egui::Ui) {
        ui.heading("Command");
        ui.colored_label(MUTED, "Fine-grained control over the Rust pipeline.");
        ui.separator();
        egui::Grid::new("command").num_columns(2).show(ui, |ui| {
            ui.label("Workspace");
            ui.text_edit_singleline(&mut self.workspace);
            ui.end_row();
            ui.label("Brief");
            ui.add(egui::TextEdit::multiline(&mut self.brief).desired_rows(3).desired_width(f32::INFINITY));
            ui.end_row();
            ui.label("Goal state");
            ui.text_edit_singleline(&mut self.goal);
            ui.end_row();
            ui.label("Profile");
            egui::ComboBox::from_id_salt("profile")
                .selected_text(&self.profile)
                .show_ui(ui, |ui| {
                    for p in ["backend", "persistence-heavy", "full-stack"] {
                        ui.selectable_value(&mut self.profile, p.into(), p);
                    }
                });
            ui.end_row();
            ui.label("Output");
            ui.text_edit_singleline(&mut self.output);
            ui.end_row();
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.yes, "Approve gates");
            ui.checkbox(&mut self.resume, "Resume");
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let run_icon = icon(ui, Icon::Play, ACCENT, 14.0);
            let run = ui.add(egui::Button::new("Run pipeline").fill(ACCENT));
            let abort_icon = icon(ui, Icon::Stop, FAIL, 14.0);
            let abort = ui.add(egui::Button::new("Abort").fill(FAIL));
            let refresh = ui.button("Refresh state");
            if (run.clicked() || run_icon.clicked()) && !self.running { self.start_run(); }
            if abort.clicked() || abort_icon.clicked() { self.abort(); }
            if refresh.clicked() { self.refresh(); }
        });
        ui.add_space(10.0);
        ui.colored_label(MUTED, "Laya-style routing is deterministic in Rust; contracts render from IR before any generation task runs.");
    }

    fn ui_findings(&mut self, ui: &mut egui::Ui) {
        ui.heading("Findings");
        ui.colored_label(MUTED, "Verification verdicts and failed tasks from the event log and review document.");
        ui.separator();
        if self.review_tiers.is_empty() {
            ui.colored_label(MUTED, "No review document yet. Run the pipeline to record five verification tiers.");
        } else {
            for (tier, name, ok) in &self.review_tiers {
                ui.horizontal(|ui| {
                    status_dot(ui, if *ok { OK } else { FAIL });
                    ui.label(format!("Tier {tier} · {name}"));
                    ui.colored_label(if *ok { OK } else { FAIL }, if *ok { "Passed" } else { "Failed" });
                });
                ui.separator();
            }
        }
        ui.add_space(12.0);
        ui.label(egui::RichText::new("Task failures").strong());
        for e in self.events.iter().filter(|e| e.event_type == "task.failed") {
            let id = e.payload.get("entity").and_then(Value::as_str).unwrap_or("?");
            let steps = e.payload.get("steps").map(|v| v.to_string()).unwrap_or_else(|| "?".into());
            ui.horizontal(|ui| {
                icon(ui, Icon::Alert, FAIL, 14.0);
                ui.colored_label(FAIL, format!("{id} failed after {steps} steps"));
            });
        }
    }

    fn ui_crew(&mut self, ui: &mut egui::Ui) {
        ui.heading("Crew & hardware");
        ui.colored_label(MUTED, "One orchestrator, one coder, one critic — leased by phase.");
        ui.separator();
        ui.label(egui::RichText::new("Model roster").strong());
        for (label, spec) in [
            ("Orchestrator", model::orchestrator()),
            ("Coder", model::coder()),
            ("Critic", model::critic()),
            ("Tier B coder", model::coder_7b()),
        ] {
            ui.horizontal(|ui| {
                ui.label(label);
                ui.colored_label(MUTED, format!("{} · {} · {} MB · ctx {}", spec.id, spec.quant, spec.weights_mb, spec.n_ctx));
            });
            ui.separator();
        }
        ui.add_space(10.0);
        ui.label(egui::RichText::new("VRAM placement · 4 GB card · 3482 MB usable").strong());
        for b in model::matrix() {
            ui.horizontal(|ui| {
                status_dot(ui, if b.fits { OK } else { FAIL });
                ui.label(format!("{} · {} MB", b.phase, b.peak_mb));
                ui.colored_label(MUTED, b.components.join(" + "));
            });
        }
        ui.add_space(10.0);
        ui.label(egui::RichText::new("Crew health").strong());
        let health = crate::doctor::report(&self.config);
        if let Some(rows) = health["crew_health"].as_array() {
            for h in rows {
                let ok = h["healthy"].as_bool().unwrap_or(false);
                ui.horizontal(|ui| {
                    status_dot(ui, if ok { OK } else { FAIL });
                    ui.label(format!("{} · {}", h["role"].as_str().unwrap_or("?"), h["modelId"].as_str().unwrap_or("?")));
                });
            }
        }
        ui.add_space(10.0);
        ui.label(egui::RichText::new("Bridge").strong());
        if !self.bridge_on {
            if ui.button("Start loopback bridge").clicked() { self.start_bridge(); }
            ui.colored_label(MUTED, "Only needed if legacy clients call the Rust model backend.");
        } else {
            ui.horizontal(|ui| {
                status_dot(ui, OK);
                ui.colored_label(OK, format!("Listening on {}", self.config.bridge_addr()));
            });
        }
    }

    fn ui_crew_chat(&mut self, ui: &mut egui::Ui) {
        ui.heading("Crew Chat");
        ui.colored_label(MUTED, "Signed model turns routed through the shared Brain — no direct model-to-model calls.");
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for (role, status, task) in &self.presence {
                status_dot(ui, if status == "working" || status == "reviewing" { WARN } else { OK });
                ui.colored_label(TEXT, format!("{} · {}{}", role, status, if task.is_empty() { String::new() } else { format!(" · {task}") }));
            }
        });
        ui.separator();
        if self.messages.is_empty() {
            ui.colored_label(MUTED, "No crew turns yet. Run the pipeline to see lead, engineers, security, critic and learning leave signed notes for each other.");
        } else {
            egui::ScrollArea::vertical().id_salt("crewchat").stick_to_bottom(true).show(ui, |ui| {
                for m in &self.messages {
                    ui.horizontal(|ui| {
                        ui.colored_label(ACCENT, egui::RichText::new(format!("{} → {}", m.from_role, m.to_role)).strong());
                        ui.colored_label(MUTED, egui::RichText::new(format!("{} · {}", m.channel, &m.at.get(11..19).unwrap_or("--:--:--"))).small());
                    });
                    ui.indent("bubble", |ui| {
                        ui.label(&m.body);
                        ui.horizontal(|ui| {
                            icon(ui, Icon::Check, OK, 12.0);
                            ui.colored_label(MUTED, egui::RichText::new(format!("signed by {} · {}", m.signature.model_id, &m.signature.output_hash[..12])).small());
                        });
                    });
                    ui.separator();
                }
            });
        }
    }

    fn ui_preview(&mut self, ui: &mut egui::Ui) {
        ui.heading("Preview");
        ui.colored_label(MUTED, "Read-only native text preview of the generated project.");
        ui.separator();
        ui.horizontal(|ui| {
            let refresh_icon = icon(ui, Icon::Refresh, MUTED, 14.0);
            if ui.button("Rescan OUTPUT").clicked() || refresh_icon.clicked() { self.refresh(); }
            ui.colored_label(MUTED, format!("{} files", self.output_files.len()));
        });
        ui.separator();
        egui::ScrollArea::vertical().id_salt("files").max_height(130.0).show(ui, |ui| {
            for (name, path) in &self.output_files {
                ui.horizontal(|ui| {
                    icon(ui, Icon::File, MUTED, 13.0);
                    if ui.selectable_label(self.selected_file.as_ref() == Some(path), name).clicked() {
                        self.selected_file = Some(path.clone());
                        self.file_content = std::fs::read_to_string(path)
                            .unwrap_or_else(|_| "Cannot display this file as UTF-8 text.".into());
                    }
                });
            }
        });
        ui.separator();
        if let Some(p) = &self.selected_file {
            ui.colored_label(MUTED, p.to_string_lossy());
        }
        egui::ScrollArea::both().id_salt("file").show(ui, |ui| {
            ui.monospace(&self.file_content);
        });
    }

    fn chat_rows(&self) -> Vec<(String, String, String, Color32)> {
        self.events
            .iter()
            .map(|e| {
                let (label, color) = match e.event_type.as_str() {
                    "phase.change" => ("PHASE", ACCENT),
                    "task.completed" => ("TASK", OK),
                    "task.failed" => ("TASK", FAIL),
                    "message.posted" => ("CREW", ACCENT),
                    "presence.update" => ("PRESENCE", WARN),
                    "run.completed" => ("RUN", OK),
                    "run.failed" => ("RUN", FAIL),
                    _ => ("EVENT", MUTED),
                };
                let time = e.at.get(11..19).unwrap_or("--:--:--").to_string();
                (label.to_string(), event_summary(e), time, color)
            })
            .collect()
    }
}

fn event_summary(e: &Event) -> String {
    let p = &e.payload;
    match e.event_type.as_str() {
        "phase.change" => format!("phase → {}", p.get("phase").and_then(Value::as_str).unwrap_or("?")),
        "task.completed" => format!(
            "{} completed · {} steps{}",
            p.get("entity").and_then(Value::as_str).unwrap_or("?"),
            p.get("steps").map(|v| v.to_string()).unwrap_or_else(|| "?".into()),
            if p.get("escalated").and_then(Value::as_bool).unwrap_or(false) { " · escalated" } else { "" }
        ),
        "task.failed" => format!(
            "{} failed · {} steps{}",
            p.get("entity").and_then(Value::as_str).unwrap_or("?"),
            p.get("steps").map(|v| v.to_string()).unwrap_or_else(|| "?".into()),
            if p.get("blocked").and_then(Value::as_bool).unwrap_or(false) { " · blocked" } else { "" }
        ),
        "message.posted" => format!(
            "{} ({}) → {} ({}): {}",
            p.get("from").and_then(Value::as_str).unwrap_or("?"),
            p.get("fromRole").and_then(Value::as_str).unwrap_or("?"),
            p.get("to").and_then(Value::as_str).unwrap_or("?"),
            p.get("toRole").and_then(Value::as_str).unwrap_or("?"),
            p.get("body").and_then(Value::as_str).unwrap_or("")
        ),
        "presence.update" => format!(
            "{} is {} on {}",
            p.get("role").and_then(Value::as_str).unwrap_or("?"),
            p.get("status").and_then(Value::as_str).unwrap_or("?"),
            p.get("taskId").and_then(Value::as_str).unwrap_or("—")
        ),
        "memory.written" => format!("wrote {}", p.get("name").and_then(Value::as_str).unwrap_or("?")),
        "gate.approved" => format!("approved gate {}", p.get("gate").and_then(Value::as_str).unwrap_or("?")),
        "gate.requested" => format!("gate requested: {}", p.get("gate").and_then(Value::as_str).unwrap_or("?")),
        "run.completed" => "run completed · deliverable written".into(),
        "run.failed" => format!("run failed: {}", p.get("error").and_then(Value::as_str).unwrap_or("unknown")),
        _ => format!("{} {}", e.event_type, p),
    }
}

fn list_files(dir: &Path, root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if !dir.is_dir() { return out; }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().to_string();
            if path.is_dir() {
                if path.file_name().and_then(|n| n.to_str()) == Some("target") { continue; }
                out.extend(list_files(&path, root));
            } else if path.is_file() {
                out.push((name, path));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_starts_with_defaults() {
        let app = DeckApp::new();
        assert_eq!(app.view, View::Chat);
        assert!(!app.running);
        assert_eq!(app.profile, "backend");
        assert_eq!(OUTER_RADIUS, 14);
        assert_eq!(INNER_RADIUS, 10);
    }

    #[test]
    fn event_summary_is_readable() {
        let e = Event::new("phase.change", json!({"phase":"planning"}));
        assert_eq!(event_summary(&e), "phase → planning");
        let e = Event::new("task.completed", json!({"entity":"T-01","steps":2,"escalated":false}));
        assert!(event_summary(&e).contains("T-01"));
    }

    #[test]
    fn lists_generated_files() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::write(tmp.path().join("src/main.rs"), "fn main(){}").unwrap();
        let files = list_files(tmp.path(), tmp.path());
        assert!(files.iter().any(|(n, _)| n == "src\\main.rs" || n == "src/main.rs"));
    }

    #[test]
    fn palette_has_single_accent() {
        assert_ne!(ACCENT, OK);
        assert_ne!(ACCENT, FAIL);
        assert_eq!(BG.r() < SURFACE.r(), true);
    }
}
