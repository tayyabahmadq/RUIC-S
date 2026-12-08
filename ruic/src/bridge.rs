//! Loopback bridge that lets the existing Electron Control Deck and the frozen
//! Opus//DECK engine drive the Rust agent WITHOUT changing either project.
//!
//! It implements the subset of Ollama's HTTP API those projects already use
//! (/api/tags, /api/embeddings, /api/chat, /api/generate and OpenAI-compatible
//! /v1/chat/completions), plus RUIC introspection endpoints. Every request is
//! dispatched to the same `ModelBackend` the CLI uses. No external network call
//! is ever made.

use crate::config::Config;
use crate::model::ModelBackend;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

pub fn serve(config: Config, backend: Arc<dyn ModelBackend>) -> Result<()> {
    let listener = TcpListener::bind(config.bridge_addr())?;
    println!("RUIC bridge listening on http://{}", config.bridge_addr());
    println!("  Point the Control Deck / engine at it with: OLLAMA_HOST=http://{}", config.bridge_addr());
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let b = backend.clone();
                let c = config.clone();
                thread::spawn(move || {
                    if let Err(e) = handle(s, b, &c) {
                        eprintln!("bridge request error: {e}");
                    }
                });
            }
            Err(e) => eprintln!("bridge accept error: {e}"),
        }
    }
    Ok(())
}

fn handle(mut stream: TcpStream, backend: Arc<dyn ModelBackend>, config: &Config) -> Result<()> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > 4 * 1024 * 1024 {
            return Err(anyhow!("request header too large"));
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.lines();
    let request = lines.next().ok_or_else(|| anyhow!("empty request"))?;
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let content_len = lines
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    let body_start = head_end + 4;
    while buf.len() < body_start + content_len {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = &buf[body_start..buf.len().min(body_start + content_len)];
    let payload: Value = if body.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(body).unwrap_or_else(|_| json!({}))
    };

    let route = path.split('?').next().unwrap_or("/");
    let (status, content_type, response, extra) = route_request(&method, route, &payload, backend.as_ref(), config)?;
    let mut header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\n",
        response.len()
    );
    for (k, v) in extra {
        header.push_str(&format!("{k}: {v}\r\n"));
    }
    header.push_str("\r\n");
    stream.write_all(header.as_bytes())?;
    stream.write_all(&response)?;
    stream.flush()?;
    Ok(())
}

type Response = (u16, &'static str, Vec<u8>, Vec<(String, String)>);

fn route_request(
    method: &str,
    path: &str,
    body: &Value,
    backend: &dyn ModelBackend,
    config: &Config,
) -> Result<Response> {
    match (method, path) {
        ("GET", "/health") | ("GET", "/api/tags") => Ok(json_response(200, if path == "/health" {
            json!({"status":"ok","backend":backend.name()})
        } else {
            json!({"models":vec![
                json!({"name":"qwen2.5-3b-instruct","model":"qwen2.5-3b-instruct","size":1976000000u64,"digest":"ruic-orchestrator"}),
                json!({"name":"qwen2.5-coder:1.5b","model":"qwen2.5-coder:1.5b","size":1014000000u64,"digest":"ruic-coder"}),
                json!({"name":"qwen2.5-1.5b-instruct","model":"qwen2.5-1.5b-instruct","size":1014000000u64,"digest":"ruic-critic"}),
            ]})
        })),
        ("POST", "/api/embeddings") => {
            let text = body.get("prompt").and_then(Value::as_str)
                .or_else(|| body.get("input").and_then(Value::as_str))
                .or_else(|| body.get("text").and_then(Value::as_str))
                .unwrap_or("");
            let dims = body.get("dimensions").and_then(Value::as_u64).unwrap_or(768) as usize;
            let v = backend.embed(text, dims)?;
            Ok(json_response(200, json!({"embedding":v})))
        }
        ("POST", "/api/generate") => {
            let prompt = body.get("prompt").and_then(Value::as_str).unwrap_or("");
            let out = backend.generate(prompt, 2048)?;
            Ok(json_response(200, json!({
                "model": body.get("model").cloned().unwrap_or(json!("qwen2.5-coder:1.5b")),
                "response": out,
                "done": true,
            })))
        }
        ("POST", "/api/chat") => {
            let prompt = chat_prompt(body);
            let out = backend.generate(&prompt, 2048)?;
            let model = body.get("model").cloned().unwrap_or(json!("qwen2.5-coder:1.5b"));
            let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(true);
            if stream {
                // NDJSON chunks, terminated exactly once (engine rule R21/R24).
                let mut s = String::new();
                for piece in chunk_text(&out, 240) {
                    s.push_str(&serde_json::to_string(&json!({
                        "model": model,
                        "created_at": chrono::Utc::now().to_rfc3339(),
                        "message": {"role":"assistant","content":piece},
                        "done": false
                    }))?);
                    s.push('\n');
                }
                s.push_str(&serde_json::to_string(&json!({
                    "model": model,
                    "created_at": chrono::Utc::now().to_rfc3339(),
                    "message": {"role":"assistant","content":""},
                    "done": true,
                    "done_reason": "stop"
                }))?);
                s.push('\n');
                Ok((200, "application/x-ndjson", s.into_bytes(), vec![]))
            } else {
                Ok(json_response(200, json!({
                    "model": model,
                    "message": {"role":"assistant","content":out},
                    "done": true
                })))
            }
        }
        ("POST", "/v1/chat/completions") | ("POST", "/api/v1/chat/completions") => {
            let prompt = chat_prompt(body);
            let out = backend.generate(&prompt, 2048)?;
            let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
            let model = body.get("model").cloned().unwrap_or(json!("qwen2.5-coder:1.5b"));
            if stream {
                let id = format!("chatcmpl-{}", crate::okf::sha256_hex(&out)[..12].to_string());
                let mut s = String::new();
                for piece in chunk_text(&out, 240) {
                    s.push_str("data: ");
                    s.push_str(&serde_json::to_string(&json!({
                        "id": id, "object":"chat.completion.chunk", "created": 0,
                        "model": model,
                        "choices":[{"index":0,"delta":{"content":piece},"finish_reason":Value::Null}]
                    }))?);
                    s.push_str("\n\n");
                }
                s.push_str("data: ");
                s.push_str(&serde_json::to_string(&json!({
                    "id": id, "object":"chat.completion.chunk", "created": 0,
                    "model": model,
                    "choices":[{"index":0,"delta":{},"finish_reason":"stop"}]
                }))?);
                s.push_str("\n\ndata: [DONE]\n\n");
                Ok((200, "text/event-stream", s.into_bytes(),
                    vec![("Cache-Control".into(),"no-cache".into())]))
            } else {
                Ok(json_response(200, json!({
                    "id":"chatcmpl-ruic","object":"chat.completion","created":0,
                    "model":model,
                    "choices":[{"index":0,"message":{"role":"assistant","content":out},"finish_reason":"stop"}],
                    "usage":{"prompt_tokens":0,"completion_tokens":0,"total_tokens":0}
                })))
            }
        }
        ("GET", "/ruic/v1/status") => Ok(json_response(200, crate::doctor::report(config))),
        ("GET", "/ruic/v1/context") => Ok(json_response(200, json!({
            "coder_ctx": config.coder_ctx(),
            "orchestrator_ctx": config.orchestrator_ctx,
            "placement": crate::model::matrix(),
        }))),
        ("GET", "/ruic/v1/events") => {
            let store = crate::memory::MemoryStore::new(config.state_dir.join("events"));
            Ok(json_response(200, json!({"events":store.events()})))
        }
        ("GET", "/ruic/v1/contracts") => {
            // The pipeline renders openapi.yaml into the workspace root; older
            // installs may keep it under RUIC_HOME/state/contracts. Probe both
            // so this endpoint works without extra configuration.
            let mut candidates = Vec::new();
            if let Ok(ws) = std::env::var("RUIC_WORKSPACE") {
                candidates.push(std::path::PathBuf::from(ws).join("openapi.yaml"));
            }
            if let Ok(cwd) = std::env::current_dir() {
                candidates.push(cwd.join("openapi.yaml"));
            }
            candidates.push(config.state_dir.join("contracts").join("openapi.yaml"));
            let text = candidates
                .iter()
                .find_map(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default();
            Ok(json_response(200, json!({"openapi":text})))
        }
        _ => Ok(json_response(404, json!({"error":"not found","path":path}))),
    }
}

fn json_response(status: u16, value: Value) -> Response {
    let bytes = serde_json::to_vec(&value).unwrap_or_default();
    (status, "application/json", bytes, vec![])
}

fn chat_prompt(body: &Value) -> String {
    let messages = body.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut s = String::new();
    for m in messages {
        let role = m.get("role").and_then(Value::as_str).unwrap_or("user");
        let content = m.get("content").and_then(Value::as_str).unwrap_or("");
        s.push_str(&format!("{}: {}\n", role, content));
    }
    s
}

fn chunk_text(s: &str, size: usize) -> Vec<String> {
    if s.len() <= size {
        return vec![s.to_string()];
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        if cur.len() + word.len() + 1 > size && !cur.is_empty() {
            out.push(cur);
            cur = String::new();
        }
        cur.push_str(word);
        cur.push(' ');
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OfflineBackend;
    use std::path::PathBuf;

    fn cfg() -> Config {
        Config::from_home(PathBuf::from("C:\\tmp\\ruic-bridge-test"))
    }

    #[test]
    fn tags_and_generate() {
        let b = OfflineBackend;
        let (status, ct, body, _) = route_request("GET", "/api/tags", &json!({}), &b, &cfg()).unwrap();
        assert_eq!(status, 200);
        assert_eq!(ct, "application/json");
        assert!(String::from_utf8_lossy(&body).contains("qwen2.5-coder"));

        let (_, _, body, _) = route_request("POST", "/api/generate", &json!({"prompt":"hello"}), &b, &cfg()).unwrap();
        assert!(String::from_utf8_lossy(&body).contains("\"done\":true"));
    }

    #[test]
    fn sse_has_single_done_terminator() {
        let b = OfflineBackend;
        let body = json!({"messages":[{"role":"user","content":"hello"}],"stream":true});
        let (_, _, bytes, _) = route_request("POST", "/v1/chat/completions", &body, &b, &cfg()).unwrap();
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("[DONE]"));
        assert_eq!(s.matches("[DONE]").count(), 1);
    }
}
