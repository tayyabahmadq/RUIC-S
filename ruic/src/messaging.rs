//! Model-to-model messaging and signatures on top of the shared Brain.
//!
//! Models still do not call each other directly: every turn is a typed message
//! posted into COMMONS (`STATE/messages.json`) and mirrored as a `message.posted`
//! event, so the conversation is durable, auditable and replayable by the deck.
//! Declarative topic subscriptions decide which role hears which event.

use crate::commons::{CommonsStore, SCHEMA_VERSION};
use crate::eventlog::Event;
use crate::memory::MemoryStore;
use crate::okf::sha256_hex;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const ROLES: [&str; 6] = ["lead", "engineer", "security", "critic", "learning", "system"];
pub const CHANNELS: [&str; 5] = ["task", "review", "security", "learning", "general"];

/// Default declarative wiring: event type -> interested roles.
pub const DEFAULT_SUBSCRIPTIONS: &[(&str, &[&str])] = &[
    ("phase.change", &["engineer", "security", "learning"]),
    ("task.claimed", &["lead", "security"]),
    ("task.completed", &["lead", "security", "learning"]),
    ("task.failed", &["lead", "critic", "learning"]),
    ("finding.raised", &["engineer", "lead"]),
    ("finding.resolved", &["security", "lead"]),
    ("gate.approved", &["engineer", "security"]),
    ("run.completed", &["lead", "security", "learning"]),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Signature {
    #[serde(rename = "modelId")]
    pub model_id: String,
    pub role: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "outputHash")]
    pub output_hash: String,
    pub at: String,
}

impl Signature {
    pub fn new(model_id: &str, role: &str, task_id: &str, output: &str) -> Self {
        Self {
            model_id: model_id.to_string(),
            role: role.to_string(),
            task_id: task_id.to_string(),
            output_hash: sha256_hex(output),
            at: chrono::Utc::now().to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    #[serde(rename = "fromModel")]
    pub from_model: String,
    #[serde(rename = "fromRole")]
    pub from_role: String,
    #[serde(rename = "toModel")]
    pub to_model: String,
    #[serde(rename = "toRole")]
    pub to_role: String,
    pub channel: String,
    pub body: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    pub at: String,
    pub signature: Signature,
}

#[derive(Debug, Clone)]
pub struct NewMessage {
    pub from_model: String,
    pub from_role: String,
    pub to_model: String,
    pub to_role: String,
    pub channel: String,
    pub body: String,
    pub task_id: String,
    pub output: String,
}

impl NewMessage {
    pub fn simple(from: (&str, &str), to: (&str, &str), channel: &str, task: &str, body: impl Into<String>) -> Self {
        let body = body.into();
        Self {
            from_model: from.0.into(),
            from_role: from.1.into(),
            to_model: to.0.into(),
            to_role: to.1.into(),
            channel: channel.into(),
            body: body.clone(),
            task_id: task.into(),
            output: body,
        }
    }
}

/// Posts messages into the shared Brain and the append-only event log.
pub struct Messenger<'a> {
    pub memory: &'a MemoryStore,
    pub commons: &'a CommonsStore,
}

impl<'a> Messenger<'a> {
    pub fn post(&self, m: NewMessage) -> Result<Message> {
        let raw = self.commons.read_json("STATE/messages.json")?;
        let mut all: Vec<Message> =
            serde_json::from_value(raw.get("messages").cloned().unwrap_or_else(|| json!([])))
                .unwrap_or_default();
        let signature = Signature::new(&m.from_model, &m.from_role, &m.task_id, &m.output);
        let msg = Message {
            id: format!("MSG-{:04}", all.len() + 1),
            from_model: m.from_model,
            from_role: m.from_role,
            to_model: m.to_model,
            to_role: m.to_role,
            channel: m.channel,
            body: m.body,
            task_id: m.task_id,
            at: signature.at.clone(),
            signature,
        };
        all.push(msg.clone());
        self.commons.write_json(
            "STATE/messages.json",
            &json!({"schemaVersion":SCHEMA_VERSION,"messages":all}),
        )?;
        self.memory.record(
            "message.posted",
            json!({
                "entity": msg.id,
                "from": msg.from_model,
                "fromRole": msg.from_role,
                "to": msg.to_model,
                "toRole": msg.to_role,
                "channel": msg.channel,
                "taskId": msg.task_id,
                "body": msg.body,
                "signature": msg.signature,
            }),
        )?;
        self.commons.append_txn("message", &msg.id)?;
        Ok(msg)
    }

    pub fn messages(&self) -> Vec<Message> {
        let raw = self
            .commons
            .read_json("STATE/messages.json")
            .unwrap_or_else(|_| json!({}));
        serde_json::from_value(raw.get("messages").cloned().unwrap_or_else(|| json!([])))
            .unwrap_or_default()
    }
}

/// Declarative topic bus. Roles subscribe to event types; dispatching an event
/// produces crew-chat turns without any model calling another model directly.
pub struct TopicBus {
    subscriptions: Vec<(String, Vec<String>)>,
}

impl Default for TopicBus {
    fn default() -> Self {
        Self {
            subscriptions: DEFAULT_SUBSCRIPTIONS
                .iter()
                .map(|(e, roles)| (e.to_string(), roles.iter().map(|r| r.to_string()).collect()))
                .collect(),
        }
    }
}

impl TopicBus {
    pub fn subscribe(&mut self, topic: &str, role: &str) {
        if let Some((_, roles)) = self.subscriptions.iter_mut().find(|(t, _)| t == topic) {
            if !roles.iter().any(|r| r == role) {
                roles.push(role.to_string());
            }
        } else {
            self.subscriptions
                .push((topic.to_string(), vec![role.to_string()]));
        }
    }

    pub fn subscribers(&self, topic: &str) -> &[String] {
        self.subscriptions
            .iter()
            .find(|(t, _)| t == topic)
            .map(|(_, r)| r.as_slice())
            .unwrap_or(&[])
    }

    /// Turn an event into zero or more crew messages. Specific event kinds get
    /// meaningful from/to role pairs; other subscribed events get a general
    /// announcement from the lead.
    pub fn dispatch(&self, event: &Event) -> Vec<NewMessage> {
        let p = &event.payload;
        let task = p.get("entity").and_then(Value::as_str).unwrap_or("run");
        let mut out = Vec::new();
        match event.event_type.as_str() {
            "task.claimed" => {
                let holder = p.get("holder").and_then(Value::as_str).unwrap_or("engineer");
                out.push(NewMessage::simple(
                    ("lead", "lead"),
                    (holder, "engineer"),
                    "task",
                    task,
                    format!("You own {task}: {}", p.get("file").and_then(Value::as_str).unwrap_or("component")),
                ));
            }
            "task.completed" => {
                let ok = p.get("ok").and_then(Value::as_bool).unwrap_or(true);
                if ok {
                    out.push(NewMessage::simple(
                        ("engineer", "engineer"),
                        ("security", "security"),
                        "review",
                        task,
                        format!("{task} is ready — audit the diff and contract clauses"),
                    ));
                    out.push(NewMessage::simple(
                        ("engineer", "engineer"),
                        ("lead", "lead"),
                        "review",
                        task,
                        format!("{task} complete in {} tool steps", p.get("steps").map(|v| v.to_string()).unwrap_or_else(|| "?".into())),
                    ));
                }
            }
            "task.failed" => {
                out.push(NewMessage::simple(
                    ("engineer", "engineer"),
                    ("lead", "lead"),
                    "review",
                    task,
                    format!(
                        "{task} failed after {} steps{} — please re-scope or escalate",
                        p.get("steps").map(|v| v.to_string()).unwrap_or_else(|| "?".into()),
                        if p.get("escalated").and_then(Value::as_bool).unwrap_or(false) { " (critic reviewed)" } else { "" }
                    ),
                ));
                out.push(NewMessage::simple(
                    ("engineer", "engineer"),
                    ("learning", "learning"),
                    "learning",
                    task,
                    format!("Record failure signature {{E:{}}} in the TRY BOX", p.get("steps").map(|v| v.to_string()).unwrap_or_else(|| "?".into())),
                ));
            }
            "finding.raised" => {
                out.push(NewMessage::simple(
                    ("security", "security"),
                    ("engineer", "engineer"),
                    "security",
                    task,
                    format!(
                        "{} {}: {} at {}:{}",
                        p.get("severity").and_then(Value::as_str).unwrap_or("issue"),
                        p.get("findingId").and_then(Value::as_str).unwrap_or("?"),
                        p.get("message").and_then(Value::as_str).unwrap_or(""),
                        p.get("path").and_then(Value::as_str).unwrap_or("?"),
                        p.get("line").map(|v| v.to_string()).unwrap_or_else(|| "?".into())
                    ),
                ));
            }
            "phase.change" => {
                let phase = p.get("phase").and_then(Value::as_str).unwrap_or("?");
                for role in self.subscribers("phase.change") {
                    if role == "lead" || role == "system" {
                        continue;
                    }
                    out.push(NewMessage::simple(
                        ("lead", "lead"),
                        (role, role),
                        "general",
                        task,
                        format!("Phase is now {phase}"),
                    ));
                }
            }
            _ => {
                for role in self.subscribers(&event.event_type) {
                    if role == "lead" || role == "system" {
                        continue;
                    }
                    out.push(NewMessage::simple(
                        ("lead", "lead"),
                        (role, role),
                        "general",
                        task,
                        format!("{} → {}", event.event_type, compact_payload(p)),
                    ));
                }
            }
        }
        out
    }
}

fn compact_payload(p: &Value) -> String {
    let s = p.to_string();
    if s.len() > 140 {
        format!("{}…", &s[..140])
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eventlog::Event;

    #[test]
    fn signature_binds_model_and_output() {
        let a = Signature::new("coder-1", "engineer", "T-01", "code A");
        let b = Signature::new("coder-1", "engineer", "T-01", "code B");
        assert_ne!(a.output_hash, b.output_hash);
        assert_eq!(a.role, "engineer");
    }

    #[test]
    fn topic_bus_routes_task_completion_to_security() {
        let bus = TopicBus::default();
        let e = Event::new("task.completed", json!({"entity":"T-01","ok":true,"steps":2}));
        let msgs = bus.dispatch(&e);
        assert!(msgs.iter().any(|m| m.to_role == "security"));
        assert!(msgs.iter().any(|m| m.to_role == "lead"));
    }

    #[test]
    fn subscribe_is_additive() {
        let mut bus = TopicBus::default();
        bus.subscribe("run.completed", "auditor");
        let e = Event::new("run.completed", json!({"entity":"run","ok":true}));
        assert!(bus.dispatch(&e).iter().any(|m| m.to_model == "auditor"));
    }
}
