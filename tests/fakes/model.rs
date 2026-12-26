//! A local server shaped like an OpenAI-compatible model endpoint, for tests, running in the test's own process. It
//! does what `model.py` does without `--relay`, so a test needs no Python to talk to a model.
//!
//! For chat, it gives the replies a test scripted, in order, and for embeddings, vectors worked out from the words, so
//! the same words give the same vector and shared words give close ones. For reranking, a passage scores by how many of
//! the question's words it has, or a test names words that put a passage first. It keeps every request, so a test can
//! check exactly what would have left the firm. It can't prove how a real model behaves. Only a real model can.
//!
//! A test drives it over HTTP, as it would `model.py`: `POST /_script` with the turns, `POST /_settings` with
//! `require_key`, `fail_with`, `delay_ms`, `fail_after` or `first`, and `GET /_requests` for what was sent.
#![allow(dead_code)]

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const KEY_NEEDED: &str = "fake-model-key";
const LENGTH: usize = 16;

#[derive(Default)]
struct State {
    script: Vec<Value>,
    requests: Vec<Value>,
    embedded: Vec<Value>,
    reranked: Vec<Value>,
    first: Option<String>,
    require_key: bool,
    fail_with: Option<u16>,
    delay_ms: u64,
    fail_after: Option<i64>,
}

/// The fake model, serving on `port` until it's dropped.
pub struct FakeModel {
    pub port: u16,
    server: Arc<tiny_http::Server>,
}

impl FakeModel {
    pub fn start() -> Self {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("the fake model can't listen"));
        let port = server.server_addr().to_ip().unwrap().port();
        let state = Arc::new(Mutex::new(State::default()));
        let serving = server.clone();
        std::thread::spawn(move || {
            for request in serving.incoming_requests() {
                let state = state.clone();
                // Each request has a thread of its own, so a slow answer doesn't hold up the next.
                std::thread::spawn(move || answer(request, &state));
            }
        });
        Self { port, server }
    }

    /// Where Sepia calls it, as an endpoint's URL.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }
}

impl Drop for FakeModel {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

fn answer(mut request: tiny_http::Request, state: &Mutex<State>) {
    let mut text = String::new();
    let _ = request.as_reader().read_to_string(&mut text);
    let body: Value = if text.is_empty() { json!({}) } else { serde_json::from_str(&text).unwrap_or(json!({})) };
    let method = request.method().as_str().to_string();
    let path = request.url().to_string();
    let authorization = request.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.as_str().to_string());
    let (status, reply) = if method == "GET" { get(&path, state) } else { post(&path, body, authorization.as_deref(), state) };
    let header = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap();
    let _ = request.respond(tiny_http::Response::from_string(dumps(&reply)).with_status_code(status).with_header(header));
}

fn error(message: &str) -> Value {
    json!({ "error": { "message": message } })
}

fn get(path: &str, state: &Mutex<State>) -> (u16, Value) {
    if path == "/_requests" {
        let state = state.lock().unwrap();
        return (200, json!({ "chat": state.requests, "embedded": state.embedded, "reranked": state.reranked }));
    }
    (404, error("no such route"))
}

fn post(path: &str, body: Value, authorization: Option<&str>, state: &Mutex<State>) -> (u16, Value) {
    if path == "/_script" {
        state.lock().unwrap().script = body.as_array().cloned().unwrap_or_default();
        return (200, json!({ "ok": true }));
    }
    if path == "/_settings" {
        let mut state = state.lock().unwrap();
        state.require_key = body["require_key"].as_bool().unwrap_or(false);
        state.fail_with = body["fail_with"].as_u64().filter(|s| *s != 0).map(|s| s as u16);
        state.delay_ms = body["delay_ms"].as_u64().unwrap_or(0);
        state.fail_after = body["fail_after"].as_i64();
        state.first = body["first"].as_str().map(str::to_string);
        return (200, json!({ "ok": true }));
    }
    let (need_key, fail_with) = {
        let state = state.lock().unwrap();
        (state.require_key, state.fail_with)
    };
    if need_key && authorization != Some(&format!("Bearer {KEY_NEEDED}")) {
        return (401, error("That key isn't right."));
    }
    if let Some(status) = fail_with {
        return (status, error("It's not working right now."));
    }
    {
        let mut state = state.lock().unwrap();
        if let Some(left) = state.fail_after {
            if left == 0 {
                return (400, error("It's stopped working."));
            }
            state.fail_after = Some(left - 1);
        }
    }
    if path == "/v1/embeddings" {
        let inputs = body["input"].as_array().cloned().unwrap_or_default();
        state.lock().unwrap().embedded.extend(inputs.iter().cloned());
        let data: Vec<Value> = inputs.iter().enumerate().map(|(i, t)| json!({ "index": i, "embedding": vector_of(t.as_str().unwrap_or_default()) })).collect();
        return (200, json!({ "object": "list", "model": body["model"], "data": data, "usage": { "prompt_tokens": 1, "total_tokens": 1 } }));
    }
    if path == "/v1/rerank" {
        let words = |text: &str| -> Vec<String> { text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect() };
        let first = {
            let mut state = state.lock().unwrap();
            state.reranked.push(body.clone());
            state.first.clone()
        };
        let asked = words(body["query"].as_str().unwrap_or_default());
        let score = |passage: &str| match &first {
            Some(first) if passage.contains(first) => 1.0,
            _ => asked.iter().filter(|w| words(passage).contains(w)).count() as f64 / (asked.len() + 1) as f64,
        };
        let results: Vec<Value> =
            body["documents"].as_array().into_iter().flatten().enumerate().map(|(i, d)| json!({ "index": i, "relevance_score": score(d.as_str().unwrap_or_default()) })).collect();
        return (200, json!({ "model": body["model"], "results": results, "usage": { "total_tokens": 7 } }));
    }
    if path == "/v1/chat/completions" {
        let messages = body["messages"].as_array().cloned().unwrap_or_default();
        // A real endpoint refuses a conversation with a tool call nobody answered.
        let unanswered = unanswered_calls(&messages);
        if !unanswered.is_empty() {
            let listed: Vec<String> = unanswered.iter().map(|id| format!("'{id}'")).collect();
            return (400, error(&format!("An assistant message with tool_calls must be followed by tool messages: [{}]", listed.join(", "))));
        }
        let delay = {
            let mut state = state.lock().unwrap();
            state.requests.push(body.clone());
            state.delay_ms
        };
        std::thread::sleep(Duration::from_millis(delay));
        let step = {
            let mut state = state.lock().unwrap();
            if state.script.is_empty() {
                return (200, completion(json!({ "role": "assistant", "content": "I've run out of things to say." })));
            }
            state.script.remove(0)
        };
        return (200, completion(message_from(&filled_in(&step, &messages))));
    }
    (404, error("no such route"))
}

/// Each word lands on a few places in the vector, so texts sharing words point the same way.
fn vector_of(text: &str) -> Vec<f64> {
    let mut vector = vec![0.0f64; LENGTH];
    let lower = text.to_lowercase();
    for word in lower.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()) {
        let digest = Sha256::digest(word.as_bytes());
        for i in 0..3 {
            vector[digest[i] as usize % LENGTH] += if digest[i + 3] % 2 == 1 { 1.0 } else { -1.0 };
        }
    }
    let mut size = vector.iter().map(|x| x * x).sum::<f64>().sqrt();
    if size == 0.0 {
        size = 1.0;
    }
    if vector.iter().all(|x| *x == 0.0) {
        vector[0] = 1.0;
    }
    vector.iter().map(|x| x / size).collect()
}

/// A model's turn, written shortly as `text`, and `calls` each with a `name` and `args`.
fn message_from(step: &Value) -> Value {
    let mut message = json!({ "role": "assistant", "content": step.get("text").cloned().unwrap_or(Value::Null) });
    let calls: Vec<Value> = step["calls"]
        .as_array()
        .map(|calls| {
            calls
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let arguments = c["raw"].as_str().filter(|r| !r.is_empty()).map(str::to_string).unwrap_or_else(|| dumps(&c["args"]));
                    json!({ "id": format!("call_{i}"), "type": "function", "function": { "name": c["name"], "arguments": arguments } })
                })
                .collect()
        })
        .unwrap_or_default();
    if !calls.is_empty() {
        message["tool_calls"] = Value::Array(calls);
    }
    message
}

fn unanswered_calls(messages: &[Value]) -> Vec<String> {
    let mut missing = Vec::new();
    for (i, message) in messages.iter().enumerate() {
        for call in message["tool_calls"].as_array().into_iter().flatten() {
            let mut answered = false;
            for later in &messages[i + 1..] {
                if later["role"] != "tool" {
                    break;
                }
                answered = answered || later.get("tool_call_id") == call.get("id");
            }
            if !answered {
                missing.push(call["id"].as_str().unwrap_or_default().to_string());
            }
        }
    }
    missing
}

/// A value from the result of an earlier tool call in this conversation, by its reference and a JSON pointer.
fn earlier_result(messages: &[Value], reference: &str, pointer: &str) -> Value {
    for message in messages {
        if message["role"] != "tool" {
            continue;
        }
        let Ok(content) = serde_json::from_str::<Value>(message["content"].as_str().unwrap_or_default()) else { continue };
        if content.is_object() && content["call"] == reference {
            let mut value = content.get("result").cloned().unwrap_or(Value::Null);
            for part in pointer.split('/').skip(1) {
                let part = part.replace("~1", "/").replace("~0", "~");
                value = match &value {
                    Value::Array(items) => part.parse::<usize>().ok().and_then(|n| items.get(n).cloned()).unwrap_or(Value::Null),
                    Value::Object(fields) => fields.get(&part).cloned().unwrap_or(Value::Null),
                    _ => Value::Null,
                };
            }
            return value;
        }
    }
    Value::Null
}

/// A scripted step with each string written `{{c3/changed/0/object}}` replaced by that value from an earlier result,
/// so a script can use what only Sepia knows, such as the id of a record an action just made.
fn filled_in(step: &Value, messages: &[Value]) -> Value {
    match step {
        Value::Object(fields) => Value::Object(fields.iter().map(|(k, v)| (k.clone(), filled_in(v, messages))).collect()),
        Value::Array(items) => Value::Array(items.iter().map(|v| filled_in(v, messages)).collect()),
        Value::String(s) => {
            let reference = s.strip_prefix("{{").and_then(|s| s.strip_suffix("}}")).and_then(|inner| {
                let slash = inner.find('/')?;
                let (call, pointer) = inner.split_at(slash);
                let digits = call.strip_prefix('c')?;
                (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) && !pointer.contains('}')).then_some((call, pointer))
            });
            match reference {
                Some((call, pointer)) => earlier_result(messages, call, pointer),
                None => step.clone(),
            }
        }
        _ => step.clone(),
    }
}

fn completion(message: Value) -> Value {
    json!({
        "id": "chatcmpl-fake", "object": "chat.completion", "model": "fake",
        "choices": [{ "index": 0, "message": message, "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15 },
    })
}

/// JSON written the way Python's `json.dumps` writes it, with a space after each separator and everything beyond
/// ASCII escaped, so what Sepia gets is what it got from `model.py`.
fn dumps(value: &Value) -> String {
    match value {
        Value::String(s) => {
            let mut out = String::from("\"");
            for c in s.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\u{8}' => out.push_str("\\b"),
                    '\u{c}' => out.push_str("\\f"),
                    c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                        let mut units = [0u16; 2];
                        for unit in c.encode_utf16(&mut units) {
                            out.push_str(&format!("\\u{unit:04x}"));
                        }
                    }
                    c => out.push(c),
                }
            }
            out.push('"');
            out
        }
        Value::Array(items) => format!("[{}]", items.iter().map(dumps).collect::<Vec<_>>().join(", ")),
        Value::Object(fields) => format!("{{{}}}", fields.iter().map(|(k, v)| format!("{}: {}", dumps(&Value::String(k.clone())), dumps(v))).collect::<Vec<_>>().join(", ")),
        other => other.to_string(),
    }
}
