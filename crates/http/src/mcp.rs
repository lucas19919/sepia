//! MCP over stdio: newline-delimited JSON-RPC. One account per process, set by its token when it starts,
//! and checked again on every call.
//!
//! Each record is also a resource, `sepia://Type/id`, holding its semantic object. A client can read it again, or
//! subscribe to it and be told when it changes. A change only counts when the record reads differently at the
//! client's own clearance, so a change it couldn't see is never announced.
//!
//! A client's tools grow as it discovers the model, the same as Sepia's own agents' (see `toolset`): it starts with
//! the core, and when a call discovers a type it may read, its tools change, and it's told so with
//! `notifications/tools/list_changed`. What it discovered lasts as long as its connection.
//!
//! `resources/list` names what's waiting for it, and it's told when that changes (see `resources`). Its prompts are
//! the jobs every client needs, such as deciding a signal (see `prompts`). An action it runs names the parts of records
//! it read on its connection as its evidence, as Sepia's own agents' do.

mod prompts;
mod resources;

use sepia_engine::engine::Engine;
use sepia_engine::tools;
use sepia_engine::toolset::{self, Surface};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// What the audit log's `through` says of a tool called over MCP.
pub const THROUGH: &str = sepia_engine::engine::MCP;

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// How often subscribed records are looked at again: every second, or every `SEPIA_WATCH_EVERY_MS` milliseconds, which
/// the tests shorten so that showing nothing is announced doesn't take seconds.
fn watch_every() -> Duration {
    static EVERY: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *EVERY.get_or_init(|| {
        let ms = std::env::var("SEPIA_WATCH_EVERY_MS").ok().and_then(|v| v.parse::<u64>().ok()).filter(|ms| *ms > 0);
        ms.map(Duration::from_millis).unwrap_or(Duration::from_secs(1))
    })
}

/// MCP's code for a resource that isn't there.
const NO_RESOURCE: i64 = -32002;

const SCHEME: &str = "sepia://";

/// How many records one connection may subscribe to at once. Each is read again whenever anything changes.
const MOST_SUBSCRIPTIONS: usize = 100;

/// What's subscribed to, each with the semantic object as the client last could have read it.
type Watched = BTreeMap<String, Value>;

/// What one connection holds between requests.
#[derive(Clone, Default)]
struct Connection {
    watched: Watched,
    /// The types it discovered, in the order it did.
    known: Vec<String>,
    /// Its tools changed with the last call, so it's to be told.
    tools_changed: bool,
    /// The first page of resources it was last given, once it has listed them, so it's told when that changes.
    listed: Option<Value>,
    /// The parts of records it has read, which an action it runs names as its evidence.
    read: resources::Reads,
    /// It's served over Streamable HTTP at `/api/mcp`, where Sepia only answers requests, so it can't be told later that
    /// a record changed.
    over_http: bool,
}

impl Connection {
    /// Adds what another call on the same session learned while this one's calls ran.
    fn add(&mut self, other: Connection) {
        for ty in other.known {
            if !self.known.contains(&ty) {
                self.known.push(ty);
            }
        }
        if other.listed.is_some() {
            self.listed = other.listed;
        }
        self.read.add(other.read);
    }
}

fn object_of(uri: &str) -> Result<&str, (i64, String)> {
    uri.strip_prefix(SCHEME)
        .filter(|o| o.split_once('/').is_some_and(|(ty, id)| !ty.is_empty() && !id.is_empty()))
        .ok_or((-32602, format!("`{uri}` isn't a record. Write a record as sepia://Type/id, as in sepia://Invoice/erp:500684.")))
}

/// A record as its resource holds it, read at the client's clearance now.
fn read_resource(engine: &mut Engine<'_>, token: &str, uri: &str, through: Option<&str>) -> Result<Value, (i64, String)> {
    let object = object_of(uri)?;
    let args = json!({ "object": object });
    let read = match (through, engine.authenticate(token)) {
        (Some(through), Ok(actor)) => engine.call_through(&actor, through, "read", &args),
        _ => engine.call_with_token(token, "read", &args),
    };
    if read.get("error").is_some() {
        // A refusal never says whether a hidden record exists, so it can be passed on as it is.
        let message = format!("{} {}", read["message"].as_str().unwrap_or_default(), read["fix"].as_str().unwrap_or_default());
        return Err((NO_RESOURCE, message.trim().to_string()));
    }
    Ok(read)
}

/// What a read the client made outside `tools/call` discovered, such as reading a resource or getting a prompt, so its
/// tools grow the same way.
fn learn(engine: &mut Engine<'_>, token: &str, connection: &mut Connection, args: &Value, read: &Value) {
    let Ok(actor) = engine.authenticate(token) else { return };
    for ty in toolset::discovered(engine, &actor, "read", args, read) {
        if !connection.known.contains(&ty) {
            connection.known.push(ty);
            connection.tools_changed = true;
        }
    }
}

fn handle(engine: &mut Engine<'_>, token: &str, method: &str, params: &Value, connection: &mut Connection) -> Result<Value, (i64, String)> {
    match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
            let version = VERSIONS.iter().find(|v| **v == asked).copied().unwrap_or(VERSIONS[0]);
            if let Some(program) = params["clientInfo"]["name"].as_str() {
                sepia_engine::actors::ai_token_client(&mut engine.client, token, program);
            }
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": true }, "resources": { "subscribe": !connection.over_http, "listChanged": !connection.over_http }, "prompts": { "listChanged": false } },
                "serverInfo": { "name": "sepia", "version": env!("CARGO_PKG_VERSION") },
                "instructions": tools::INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => {
            let tools = match engine.authenticate(token) {
                Ok(actor) => {
                    let mut tools = toolset::listed(engine, &actor, &connection.known, Surface::Mcp);
                    // Build's tools, for a person whose role gives them Build: those an AI may use.
                    if actor.kind == "person" && sepia_engine::manager::may_change(engine, &actor) {
                        tools.extend(sepia_engine::build::definitions());
                    }
                    tools
                }
                // An account that can't be used is told so by the first call it makes.
                Err(_) => tools::definitions().as_array().cloned().unwrap_or_default().into_iter().filter(|t| t["name"].as_str().is_some_and(|n| toolset::CORE.contains(&n))).collect(),
            };
            Ok(json!({ "tools": tools }))
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).ok_or((-32602, "`name` is required".to_string()))?;
            let empty = json!({});
            let args = params.get("arguments").unwrap_or(&empty);
            engine.set_evidence_seen(connection.read.evidence(args.get("object").and_then(Value::as_str)));
            // Marked as through MCP, so the audit log says so, and a person's client can't act as their eyes.
            engine.set_through(Some(THROUGH));
            let result = engine.call_with_token(token, name, args);
            engine.set_through(None);
            engine.set_evidence_seen(None);
            if name == "read" {
                connection.read.note(engine, &result);
            }
            if let Ok(actor) = engine.authenticate(token) {
                for ty in toolset::discovered(engine, &actor, name, args, &result) {
                    if !connection.known.contains(&ty) {
                        connection.known.push(ty);
                        connection.tools_changed = true;
                    }
                }
            }
            let failed = result.get("error").is_some();
            Ok(json!({
                "content": [{ "type": "text", "text": result.to_string() }],
                "isError": failed,
            }))
        }
        // There are too many records to list them all, so the list is what's waiting for the client. Any other record is
        // found with the tools, and read as a resource by its address.
        "resources/list" => {
            let cursor = params.get("cursor").and_then(Value::as_str);
            let listed = resources::list(engine, token, cursor)?;
            if cursor.is_none() {
                connection.listed = Some(listed["resources"].clone());
            }
            Ok(listed)
        }
        "resources/templates/list" => Ok(resources::templates(engine, token)),
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).ok_or((-32602, "`uri` is required, as in sepia://Invoice/erp:500684.".to_string()))?;
            let read = read_resource(engine, token, uri, None)?;
            connection.read.note(engine, &read);
            learn(engine, token, connection, &json!({ "object": object_of(uri)? }), &read);
            Ok(json!({ "contents": [{ "uri": uri, "mimeType": "application/json", "text": read.to_string() }] }))
        }
        "resources/subscribe" if connection.over_http => Err((-32601, "Over HTTP, Sepia only answers what it's asked, so it can't tell a client when a record changes. Read the record again, or connect over stdio with `sepia-engine serve` to subscribe.".to_string())),
        "resources/subscribe" => {
            let uri = params.get("uri").and_then(Value::as_str).ok_or((-32602, "`uri` is required, as in sepia://Invoice/erp:500684.".to_string()))?;
            if connection.watched.len() >= MOST_SUBSCRIPTIONS && !connection.watched.contains_key(uri) {
                return Err((-32602, format!("This connection is subscribed to {MOST_SUBSCRIPTIONS} records, the most one may be. Unsubscribe from one you no longer need first.")));
            }
            let read = read_resource(engine, token, uri, Some("subscription"))?;
            connection.watched.insert(uri.to_string(), read);
            Ok(json!({}))
        }
        "resources/unsubscribe" => {
            let uri = params.get("uri").and_then(Value::as_str).ok_or((-32602, "`uri` is required.".to_string()))?;
            connection.watched.remove(uri);
            Ok(json!({}))
        }
        "prompts/list" => Ok(prompts::list()),
        "prompts/get" => prompts::get(engine, token, params, connection),
        _ => Err((-32601, format!("There's no method `{method}`."))),
    }
}

/// Anything that could change what a record reads as: a sync, a run moving on, a decision, a flag, a note, a comment,
/// or any account's clearance changing, the client's own among them. It's cheap, so subscribed records are only read
/// again when it moves.
fn marker(engine: &mut Engine<'_>) -> Option<Value> {
    let row = engine
        .client
        .query_one(
            "SELECT json_build_array(
                (SELECT max(id) FROM sepia.syncs),
                (SELECT json_build_array(count(*), max(id), max(finished_at), count(*) FILTER (WHERE state IN ('waiting', 'pending', 'unknown'))) FROM sepia.runs),
                (SELECT json_build_array(count(*), max(at)) FROM sepia.approvals),
                (SELECT json_build_array(max(id), count(*) FILTER (WHERE closed_at IS NOT NULL)) FROM sepia.flags),
                (SELECT max(id) FROM sepia.agent_notes),
                (SELECT max(id) FROM sepia.comments),
                (SELECT max(id) FROM sepia.history),
                (SELECT md5(string_agg(id || ':' || level || ':' || compartments::text || ':' || (disabled_at IS NULL)::text, ',' ORDER BY id)) FROM sepia.actors))",
            &[],
        )
        .ok()?;
    row.try_get::<_, Value>(0).ok()
}

/// Reads each subscribed record again, and names those that read differently now. One that can't be read any more,
/// because it's gone or the client's clearance dropped, has changed too: reading it says so.
fn changed(engine: &mut Engine<'_>, token: &str, watched: &mut Watched) -> Vec<String> {
    let mut out = Vec::new();
    for (uri, before) in watched.iter_mut() {
        let now = match read_resource(engine, token, uri, Some("subscription")) {
            Ok(read) => read,
            Err((_, message)) => json!({ "error": message }),
        };
        if now != *before {
            *before = now;
            out.push(uri.clone());
        }
    }
    out
}

/// Lists what's waiting for the client again, once it has listed it, and says whether it reads differently now. What it
/// can't read isn't listed, so a change only to that moves nothing.
fn list_changed(engine: &mut Engine<'_>, token: &str, connection: &mut Connection) -> bool {
    let Some(before) = &connection.listed else { return false };
    let Ok(now) = resources::list(engine, token, None) else { return false };
    if now["resources"] == *before {
        return false;
    }
    connection.listed = Some(now["resources"].clone());
    true
}

fn write_line(output: &mut impl Write, value: &Value) -> std::io::Result<()> {
    writeln!(output, "{value}")?;
    output.flush()
}

/// Answers requests until the client closes stdin, and tells it when a record it subscribed to changes.
///
/// Stdin is read on a thread of its own that isn't waited for, so a write to the client that fails ends the serving at
/// once, with that error, rather than when the client next closes stdin.
pub fn serve(engine: &mut Engine<'_>, token: &str, input: impl BufRead + Send + 'static, mut output: impl Write) -> std::io::Result<()> {
    let (lines, received) = channel();
    std::thread::spawn(move || {
        for line in input.lines() {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let mut connection = Connection::default();
    let mut seen = None;
    let mut looked = Instant::now();
    loop {
        let line = match received.recv_timeout(watch_every()) {
            Ok(line) => Some(line?),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        if let Some(line) = line {
            answer(engine, token, &line, &mut connection, &mut output)?;
        }
        if (connection.watched.is_empty() && connection.listed.is_none()) || looked.elapsed() < watch_every() {
            continue;
        }
        looked = Instant::now();
        let now = marker(engine);
        if now.is_none() || now == seen {
            continue;
        }
        seen = now;
        for uri in changed(engine, token, &mut connection.watched) {
            write_line(&mut output, &json!({ "jsonrpc": "2.0", "method": "notifications/resources/updated", "params": { "uri": uri } }))?;
        }
        if list_changed(engine, token, &mut connection) {
            write_line(&mut output, &json!({ "jsonrpc": "2.0", "method": "notifications/resources/list_changed" }))?;
        }
    }
}

fn answer(engine: &mut Engine<'_>, token: &str, line: &str, connection: &mut Connection, output: &mut impl Write) -> std::io::Result<()> {
    if line.trim().is_empty() {
        return Ok(());
    }
    let request: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return write_line(output, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } })),
    };
    // A notification has no id, and gets no answer.
    let Some(id) = request.get("id").cloned() else { return Ok(()) };
    let method = request.get("method").and_then(Value::as_str).unwrap_or_default();
    let empty = json!({});
    let params = request.get("params").unwrap_or(&empty);
    let reply = match handle(engine, token, method, params, connection) {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    };
    write_line(output, &reply)?;
    // A call that discovered a type is answered first, and then the client hears its tools changed.
    if std::mem::take(&mut connection.tools_changed) {
        write_line(output, &json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }))?;
    }
    Ok(())
}

/// MCP over Streamable HTTP, at `/api/mcp`: each request is a POST of one JSON-RPC message, signed in with a
/// bearer token, a person's own or one they made for their AI in Settings' Me, acting as them. `initialize` starts a
/// session, named in `Mcp-Session-Id`, which holds what the connection discovered, as a stdio connection does, and is
/// only ever used with the token that started it. A request with no session is answered on its own.
///
/// Sepia only answers what it's asked here: a client that accepts `text/event-stream` gets its answer as one event,
/// after `notifications/tools/list_changed` when a call changed its tools, and one that doesn't gets plain JSON.
pub mod http {
    use super::{Connection, handle};
    use sepia_engine::engine::Engine;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    /// How long a session lasts with nothing asked of it.
    const IDLE: Duration = Duration::from_secs(60 * 60);

    /// How many sessions the server holds at once. The one used longest ago goes first.
    const MOST_SESSIONS: usize = 500;

    struct Session {
        token_hash: String,
        connection: Connection,
        seen: Instant,
    }

    fn sessions() -> &'static Mutex<HashMap<String, Session>> {
        static SESSIONS: OnceLock<Mutex<HashMap<String, Session>>> = OnceLock::new();
        SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// What a request gets back.
    pub struct Answer {
        pub status: u16,
        /// The session's id, on the answer to `initialize`.
        pub session: Option<String>,
        /// `text/event-stream` or `application/json`, or nothing for 202 and 204.
        pub content_type: Option<&'static str>,
        pub body: String,
    }

    fn plain(status: u16, body: Value) -> Answer {
        Answer { status, session: None, content_type: Some("application/json"), body: body.to_string() }
    }

    /// What a session holds now, for one call to work with, if it's this token's and hasn't ended. The session stays
    /// where it is, so calls that overlap each find it.
    fn of_session(id: &str, token_hash: &str) -> Option<Connection> {
        let mut all = sessions().lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|_, s| s.seen.elapsed() < IDLE);
        let session = all.get_mut(id).filter(|s| s.token_hash == token_hash)?;
        session.seen = Instant::now();
        Some(session.connection.clone())
    }

    /// Adds what a call learned to its session, beside what others learned while it ran. One that ended meanwhile stays
    /// ended.
    fn learned(id: &str, token_hash: &str, connection: Connection) {
        let mut all = sessions().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(session) = all.get_mut(id).filter(|s| s.token_hash == token_hash) {
            session.connection.add(connection);
            session.seen = Instant::now();
        }
    }

    fn keep(id: String, token_hash: String, connection: Connection) {
        let mut all = sessions().lock().unwrap_or_else(|p| p.into_inner());
        if all.len() >= MOST_SESSIONS
            && let Some(oldest) = all.iter().min_by_key(|(_, s)| s.seen).map(|(k, _)| k.clone())
        {
            all.remove(&oldest);
        }
        all.insert(id, Session { token_hash, connection, seen: Instant::now() });
    }

    /// Ends a session, as `DELETE /api/mcp` asks. Only its own token can.
    pub fn end(id: &str, token: &str) -> bool {
        let token_hash = sepia_engine::actors::token_hash(token);
        let mut all = sessions().lock().unwrap_or_else(|p| p.into_inner());
        let ours = all.get(id).is_some_and(|s| s.token_hash == token_hash && s.seen.elapsed() < IDLE);
        ours && all.remove(id).is_some()
    }

    /// Answers one POST to `/api/mcp`. The token has been checked as an account's already.
    pub fn post(engine: &mut Engine<'_>, token: &str, session: Option<&str>, accepts_stream: bool, body: &str) -> Answer {
        let message: Value = match serde_json::from_str(body) {
            Ok(m) => m,
            Err(e) => return plain(400, json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } })),
        };
        if !message.is_object() {
            return plain(400, json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32600, "message": "Send one JSON-RPC message in each request." } }));
        }
        // A notification or a client's answer needs nothing back.
        let Some(id) = message.get("id").cloned().filter(|_| message.get("method").is_some()) else {
            return Answer { status: 202, session: None, content_type: None, body: String::new() };
        };
        let method = message["method"].as_str().unwrap_or_default().to_string();
        let token_hash = sepia_engine::actors::token_hash(token);
        let starting = method == "initialize";
        let mut connection = match (session, starting) {
            (_, true) | (None, _) => Connection { over_http: true, ..Connection::default() },
            (Some(sid), false) => match of_session(sid, &token_hash) {
                Some(connection) => connection,
                // An ended or unknown session is started again with `initialize`, as the protocol says.
                None => return plain(404, json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32001, "message": "This session has ended, or isn't yours. Start a new one with initialize." } })),
            },
        };
        let empty = json!({});
        let params = message.get("params").unwrap_or(&empty);
        engine.client_name = sepia_engine::actors::ai_token_name(&mut engine.client, token);
        let reply = match handle(engine, token, &method, params, &mut connection) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        };
        engine.client_name = None;
        let changed = std::mem::take(&mut connection.tools_changed);
        let new_session = if starting {
            sepia_engine::actors::fresh_token("mcp_session").ok()
        } else {
            None
        };
        match (new_session.clone(), session) {
            (Some(sid), _) => keep(sid, token_hash, connection),
            (None, Some(sid)) => learned(sid, &token_hash, connection),
            (None, None) => {}
        }
        if accepts_stream {
            let mut body = String::new();
            if changed {
                body.push_str(&format!("event: message\ndata: {}\n\n", json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" })));
            }
            body.push_str(&format!("event: message\ndata: {reply}\n\n"));
            return Answer { status: 200, session: new_session, content_type: Some("text/event-stream"), body };
        }
        Answer { status: 200, session: new_session, content_type: Some("application/json"), body: reply.to_string() }
    }

    #[cfg(test)]
    mod tests {
        use super::{Connection, end, keep, learned, of_session};

        /// An AI sends calls side by side. Each finds the session, and what each learned is kept.
        #[test]
        fn calls_that_overlap_share_a_session() {
            let (id, hash) = ("overlap".to_string(), sepia_engine::actors::token_hash("overlap-token"));
            keep(id.clone(), hash.clone(), Connection { known: vec!["Order".to_string()], ..Connection::default() });
            let mut first = of_session(&id, &hash).expect("the first call finds it");
            let mut second = of_session(&id, &hash).expect("one beside it does too");
            assert!(of_session(&id, "someone else's").is_none());
            first.known.push("Supplier".to_string());
            second.known.push("Part".to_string());
            learned(&id, &hash, second);
            learned(&id, &hash, first);
            assert_eq!(of_session(&id, &hash).unwrap().known, ["Order", "Part", "Supplier"]);

            // One that ends while a call runs stays ended when the call is done.
            let late = of_session(&id, &hash).unwrap();
            assert!(!end(&id, "another-token"));
            assert!(end(&id, "overlap-token"));
            learned(&id, &hash, late);
            assert!(of_session(&id, &hash).is_none());
        }
    }
}
