//! Setups in Settings, against local fakes of each service: a pasted key never reaches a read, the record, an error or
//! any host but its own, opens only for the use it was given for, and is deleted with its setup. Needs the test store
//! from `deploy/`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::live::Live;
use sepia_chat::{setups, socket};
use sepia_engine::{Actor, Engine, actors};
use sepia_gateway::keys;
use sepia_gateway::sealed;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential]
compartments: [finance]
object_types:
  Invoice:
    meaning: "A bill we sent."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
    security:
      read: { level: internal }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
"#;

/// The same key the sources suite seals with, since the variable is the whole process's.
const TEST_KEY: &str = "5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a";
const SLACK_BOT: &str = "xoxb-good-hunter2bot";
const SLACK_APP: &str = "xapp-good-hunter2app";
const DISCORD_BOT: &str = "discord-good-hunter2disc";
const TEAMS_APP: &str = "00000000-0000-0000-0000-00000000a001";
const TEAMS_SECRET: &str = "teams-good-hunter2sec";
const TENANT: &str = "11111111-2222-3333-4444-555555555555";
const MODEL_KEY: &str = "sk-good-hunter2model";
const SIGN_IN_SECRET: &str = "oidc-good-hunter2oidc";
const SECRETS: [&str; 6] = ["hunter2bot", "hunter2app", "hunter2disc", "hunter2sec", "hunter2model", "hunter2oidc"];

static ENV: Once = Once::new();

/// What the fakes were sent, and what their sockets should send.
#[derive(Default)]
struct Seen {
    /// Each HTTP call: method, path, its Authorization header and body.
    calls: Vec<(String, String, String, String)>,
    /// What came back over each socket, as text.
    socket: Vec<Value>,
    /// What the Slack socket sends after its hello, and the Discord gateway after Sepia signs in.
    slack_script: Vec<Value>,
    discord_script: Vec<Value>,
}

struct Fakes {
    http: u16,
    seen: Arc<Mutex<Seen>>,
}

fn reply(stream: &mut TcpStream, status: u16, body: &Value) {
    let text = body.to_string();
    let _ = write!(stream, "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
}

fn answer(method: &str, path: &str, auth: &str, body: &str, http: u16, ws: u16) -> (u16, Value) {
    let path_only = path.split('?').next().unwrap_or_default();
    match (method, path_only) {
        ("POST", "/slack/api/auth.test") if auth == format!("Bearer {SLACK_BOT}") => (200, json!({ "ok": true, "team": "Acme Finance", "team_id": "T1", "user": "sepia" })),
        ("POST", "/slack/api/auth.test") => (200, json!({ "ok": false, "error": "invalid_auth" })),
        ("POST", "/slack/api/apps.connections.open") if auth == format!("Bearer {SLACK_APP}") => (200, json!({ "ok": true, "url": format!("ws://127.0.0.1:{ws}/slack") })),
        ("POST", "/slack/api/apps.connections.open") => (200, json!({ "ok": false, "error": "invalid_auth" })),
        ("GET", "/slack/api/conversations.list") => (200, json!({ "ok": true, "channels": [{ "id": "C1", "name": "receivables" }, { "id": "C2", "name": "buyers" }] })),
        ("GET", "/slack/api/users.list") => (200, json!({ "ok": true, "members": [{ "id": "U1", "profile": { "email": "Dana@acme.example" } }, { "id": "U9", "profile": { "email": "someone@else.example" } }, { "id": "B1", "is_bot": true, "profile": {} }] })),
        ("POST", "/slack/api/chat.postMessage" | "/slack/api/chat.update") => (200, json!({ "ok": true, "ts": "1000.1" })),
        ("GET", "/discord/api/users/@me") if auth == format!("Bot {DISCORD_BOT}") => (200, json!({ "id": "111111111111111111", "username": "Sepia", "bot": true })),
        ("GET", "/discord/api/users/@me") => (401, json!({ "message": "401: Unauthorized" })),
        ("GET", "/discord/api/gateway/bot") if auth == format!("Bot {DISCORD_BOT}") => (200, json!({ "url": format!("ws://127.0.0.1:{ws}/discord") })),
        ("GET", "/discord/api/users/@me/guilds") => (200, json!([{ "id": "222222222222222222", "name": "Acme" }])),
        ("GET", "/discord/api/guilds/222222222222222222/channels") => (200, json!([{ "id": "333333333333333333", "name": "alerts", "type": 0 }, { "id": "334333333333333333", "name": "Voice", "type": 2 }])),
        ("PUT", "/discord/api/applications/111111111111111111/commands") => (200, json!([])),
        ("POST", p) if p.starts_with("/discord/api/interactions/") => (204, json!({})),
        ("POST", p) if p.starts_with("/discord/api/channels/") => (200, json!({ "id": "9" })),
        ("GET", p) if p == "/login/acme.example/v2.0/.well-known/openid-configuration" || p == format!("/login/{TENANT}/v2.0/.well-known/openid-configuration") => {
            (200, json!({ "issuer": format!("http://127.0.0.1:{http}/login/{TENANT}/v2.0"), "token_endpoint": format!("http://127.0.0.1:{http}/login/{TENANT}/oauth2/v2.0/token") }))
        }
        ("GET", p) if p.starts_with("/login/") && p.ends_with("openid-configuration") => (400, json!({ "error": "invalid_tenant" })),
        ("POST", p) if p == format!("/login/{TENANT}/oauth2/v2.0/token") && body.contains("client_secret=teams-good-hunter2sec") => (200, json!({ "access_token": "a-token", "expires_in": 3600 })),
        ("POST", p) if p.starts_with("/login/") => (401, json!({ "error": "invalid_client", "error_description": format!("AADSTS7000215: Invalid client secret provided: {body}") })),
        ("GET", "/models/v1/models") if auth == format!("Bearer {MODEL_KEY}") => (200, json!({ "data": [{ "id": "fake-large" }, { "id": "fake-small" }] })),
        ("GET", "/models/v1/models") => (401, json!({ "error": { "message": format!("Incorrect API key provided: {auth}") } })),
        ("GET", "/go/v1/models") if auth == format!("Bearer {MODEL_KEY}") => {
            let data: Vec<Value> = ["kimi-k2.5", "glm-4.7", "gone", "whisper-1", "fake-embed", "short-embed", "long-embed", "fake-rerank", "backwards-rerank"].iter().map(|id| json!({ "id": id })).collect();
            (200, json!({ "data": data }))
        }
        ("GET", "/go/v1/models") => (401, json!({ "error": { "message": format!("Incorrect API key provided: {auth}") } })),
        ("POST", "/go/v1/chat/completions" | "/go/v1/embeddings" | "/go/v1/rerank") => model_reply(path_only, auth, body),
        // One that shows its list to anybody, as a list by itself.
        ("GET", "/open/v1/models") => (200, json!([{ "id": "kimi-k2.5" }, { "id": "baai/bge-m3" }])),
        ("POST", "/open/v1/chat/completions") => model_reply("/go/v1/chat/completions", auth, body),
        // A server that only reranks has no list of models.
        ("POST", "/solo/v1/rerank") => model_reply("/go/v1/rerank", &format!("Bearer {MODEL_KEY}"), body),
        ("GET", "/api/sign-in/options") => (200, json!({ "password": true, "oidc": null })),
        _ => (404, json!({ "error": "not_found" })),
    }
}

/// A model provider's answers by model: one works, one's plan refuses it (repeating the key, whole and masked), one isn't
/// there, three embedding models, one with vectors longer than the index takes unless it's asked for shorter ones, and two
/// for reranking, one that puts the wrong passage first.
fn model_reply(path: &str, auth: &str, body: &str) -> (u16, Value) {
    let sent = serde_json::from_str::<Value>(body).unwrap_or_default();
    let model = sent["model"].as_str().unwrap_or_default().to_string();
    let vectors = |length: usize| json!({ "data": (0..sent["input"].as_array().map_or(1, Vec::len)).map(|i| json!({ "index": i, "embedding": vec![0.1; length] })).collect::<Vec<_>>() });
    if auth != format!("Bearer {MODEL_KEY}") {
        return (401, json!({ "error": { "message": "Incorrect API key provided: sk-good-****odel" } }));
    }
    match (path, model.as_str()) {
        ("/go/v1/chat/completions", "kimi-k2.5") if body.contains("You read a firm's own website") => {
            let said = json!({ "name": "Kranz", "line": "Building materials, Hamburg", "about": "Sells building materials to trades.\nIt keeps orders." });
            (200, json!({ "choices": [{ "message": { "role": "assistant", "content": said.to_string() } }] }))
        }
        ("/go/v1/chat/completions", "kimi-k2.5") => (200, json!({ "choices": [{ "message": { "role": "assistant", "content": "ok" } }] })),
        ("/go/v1/chat/completions", "glm-4.7") => (400, json!({ "type": "error", "error": { "type": "invalid_request_error", "message": format!("This plan only serves requests from supported coding agents. You sent {auth}, sk-good-****odel.") } })),
        ("/go/v1/embeddings", "fake-embed") => (200, vectors(384)),
        ("/go/v1/embeddings", "short-embed") => (200, vectors(16)),
        ("/go/v1/embeddings", "long-embed") => (200, vectors(sent["dimensions"].as_u64().unwrap_or(3072) as usize)),
        // Voyage's shape, whose list is `data`, and Cohere's, whose list is `results`.
        ("/go/v1/rerank", "fake-rerank") => (200, json!({ "data": [{ "index": 1, "relevance_score": 0.9 }, { "index": 0, "relevance_score": 0.1 }] })),
        ("/go/v1/rerank", "backwards-rerank") => (200, json!({ "results": [{ "index": 0, "relevance_score": 0.9 }, { "index": 1, "relevance_score": 0.1 }] })),
        _ => (404, json!({ "error": { "code": "model_not_found", "message": format!("The model `{model}` does not exist.") } })),
    }
}

fn serve_http(listener: TcpListener, seen: Arc<Mutex<Seen>>, ws: u16) {
    let http = listener.local_addr().unwrap().port();
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let seen = seen.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            if reader.read_line(&mut first).is_err() {
                return;
            }
            let mut parts = first.split_whitespace();
            let (method, path) = (parts.next().unwrap_or_default().to_string(), parts.next().unwrap_or_default().to_string());
            let (mut length, mut auth) = (0usize, String::new());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    match k.trim().to_ascii_lowercase().as_str() {
                        "content-length" => length = v.trim().parse().unwrap_or(0),
                        "authorization" => auth = v.trim().to_string(),
                        _ => {}
                    }
                }
            }
            let mut body = vec![0u8; length];
            let _ = reader.read_exact(&mut body);
            let body = String::from_utf8_lossy(&body).to_string();
            let (status, out) = answer(&method, &path, &auth, &body, http, ws);
            seen.lock().unwrap().calls.push((method, path, auth, body));
            reply(&mut stream, status, &out);
        });
    }
}

fn serve_ws(listener: TcpListener, seen: Arc<Mutex<Seen>>) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let seen = seen.clone();
        std::thread::spawn(move || {
            let mut path = String::new();
            let callback = |request: &tungstenite::handshake::server::Request, response| {
                path = request.uri().path().to_string();
                Ok(response)
            };
            let Ok(mut socket) = tungstenite::accept_hdr(stream, callback) else { return };
            let _ = socket.get_ref().set_read_timeout(Some(Duration::from_millis(200)));
            let send = |socket: &mut tungstenite::WebSocket<TcpStream>, v: &Value| socket.send(tungstenite::Message::Text(v.to_string().into())).is_ok();
            let slack = path.starts_with("/slack");
            if slack {
                send(&mut socket, &json!({ "type": "hello" }));
                let script = std::mem::take(&mut seen.lock().unwrap().slack_script);
                for v in script {
                    send(&mut socket, &v);
                }
            } else {
                send(&mut socket, &json!({ "op": 10, "d": { "heartbeat_interval": 45000 } }));
            }
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(30) {
                match socket.read() {
                    Ok(tungstenite::Message::Text(text)) => {
                        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                        let identify = v["op"] == 2;
                        seen.lock().unwrap().socket.push(v);
                        if identify {
                            let script = std::mem::take(&mut seen.lock().unwrap().discord_script);
                            for v in script {
                                send(&mut socket, &v);
                            }
                        }
                    }
                    Ok(tungstenite::Message::Close(_)) => return,
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                    Err(_) => return,
                }
            }
        });
    }
}

impl Fakes {
    fn start() -> Fakes {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let http = TcpListener::bind("127.0.0.1:0").unwrap();
        let ws = TcpListener::bind("127.0.0.1:0").unwrap();
        let (http_port, ws_port) = (http.local_addr().unwrap().port(), ws.local_addr().unwrap().port());
        let s = seen.clone();
        std::thread::spawn(move || serve_http(http, s, ws_port));
        let s = seen.clone();
        std::thread::spawn(move || serve_ws(ws, s));
        Fakes { http: http_port, seen }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.http)
    }

    /// Everything sent to a fake, as text, with where it went.
    fn sent(&self) -> Vec<(String, String, String, String)> {
        self.seen.lock().unwrap().calls.clone()
    }
}

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    fakes: Fakes,
}

impl Fixture {
    fn new() -> Self {
        ENV.call_once(|| unsafe {
            std::env::set_var(sealed::KEY_ENV, TEST_KEY);
            std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
        });
        let compiled = compile();
        let (name, dsn) = store::seeded("setups", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Fixture { compiled, name, dsn, fakes: Fakes::start() }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn person(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &compartments, None).unwrap();
        e.authenticate(&token).unwrap()
    }

    fn manager(&self, e: &mut Engine<'_>) -> Actor {
        self.person(e, "dana", "confidential", &["finance"])
    }

    /// Everything the store keeps that a person or a log could see: settings, the record, endpoints and the sealed
    /// rows themselves, as text.
    fn kept(&self) -> String {
        let mut client = self.client();
        let mut all = String::new();
        for query in ["SELECT to_jsonb(s)::text FROM sepia.settings s", "SELECT to_jsonb(a)::text FROM sepia.audit a", "SELECT to_jsonb(e)::text FROM sepia.ai_endpoints e", "SELECT slot || used_by || encode(nonce, 'escape') || encode(sealed, 'escape') FROM sepia.sealed_keys", "SELECT to_jsonb(r)::text FROM sepia.channel_links r", "SELECT to_jsonb(m)::text FROM sepia.model_calls m"] {
            for row in client.query(query, &[]).unwrap() {
                all.push_str(&row.get::<_, String>(0));
                all.push('\n');
            }
        }
        all
    }

    fn sealed_slots(&self) -> Vec<(String, String)> {
        self.client().query("SELECT slot, used_by FROM sepia.sealed_keys ORDER BY slot", &[]).unwrap().iter().map(|r| (r.get(0), r.get(1))).collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn compile() -> Compiled {
    compile_full(&Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() }).unwrap()
}

fn says_nothing_secret(what: &str, text: &str) {
    for secret in SECRETS {
        assert!(!text.contains(secret), "{secret} reached {what}: {text}");
    }
}

const ORIGIN: &str = "http://localhost:8787";

fn ceiling(level: &str) -> Value {
    json!({ "level": level, "compartments": [] })
}

fn slack_fields(f: &Fixture) -> Value {
    json!({ "bot_token": SLACK_BOT, "app_token": SLACK_APP, "api_url": f.fakes.url("/slack/api") })
}

/// Waits for something the fakes saw.
fn until(what: &str, mut seen: impl FnMut() -> Option<Value>) -> Value {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(20) {
        if let Some(v) = seen() {
            return v;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("{what} never came");
}

#[test]
fn slack_is_set_up_from_two_pasted_tokens_and_shows_what_sepia_found_but_never_the_tokens() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    f.client().execute("UPDATE sepia.actors SET mail_address = 'dana@acme.example', prefs = jsonb_set(prefs, '{mail}', jsonb_build_object('set_by', 'dana', 'set_at', now()::text)) WHERE id = 'dana'", &[]).unwrap();

    // Checking the tokens finds the workspace, its channels and people by email.
    let checked = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "slack", "fields": slack_fields(&f) }));
    assert_eq!(checked["line"], "Acme Finance, as @sepia", "{checked}");
    assert_eq!(checked["places"].as_array().unwrap().len(), 2);
    assert_eq!(checked["people"]["line"], "1 of 1 found by email");
    says_nothing_secret("a check", &checked.to_string());

    // A wrong token is refused in Sepia's words, without quoting it.
    let wrong = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "slack", "fields": { "bot_token": "xoxb-wrong-hunter2bot", "app_token": SLACK_APP, "api_url": f.fakes.url("/slack/api") } }));
    assert_eq!(wrong["error"], "refused", "{wrong}");
    assert!(wrong["message"].as_str().unwrap().contains("invalid_auth") && wrong["fix"].is_string());
    says_nothing_secret("a refusal", &wrong.to_string());

    // Turning it on seals both tokens for Slack alone, and settings name only their slots.
    let on = setups::change(&mut e, &dana, &json!({ "do": "turn_on", "setup": "slack", "origin": ORIGIN, "fields": slack_fields(&f), "choices": { "ceiling": ceiling("internal"), "places": ["C1"], "approve": true } }));
    assert_eq!(on["on"], "slack", "{on}");
    assert_eq!(f.sealed_slots(), vec![("SEPIA_KEY_SLACK_APP_TOKEN".to_string(), "slack".to_string()), ("SEPIA_KEY_SLACK_BOT_TOKEN".to_string(), "slack".to_string())]);
    let cfg = sepia_chat::slack::config(&mut e).unwrap();
    assert!(cfg.can_post());
    assert!(cfg.approve_from_slack, "approving from Slack was chosen");
    assert_eq!(cfg.channels.len(), 1);
    assert_eq!(cfg.channels[0].name, "#receivables");
    // Dana was found by email, so a link waits for her to confirm from her own Slack account.
    let asked: i64 = f.client().query_one("SELECT count(*) FROM sepia.channel_links WHERE provider = 'slack' AND NOT confirmed AND person = 'dana' AND external_user = 'U1'", &[]).unwrap().get(0);
    assert_eq!(asked, 1);

    // The tile shows it on, with what was found, and where each token comes from, never the token.
    let read = setups::read(&mut e, &dana);
    let slack = read["chats"].as_array().unwrap().iter().find(|c| c["id"] == "slack").unwrap().clone();
    assert_eq!(slack["on"], true);
    assert_eq!(slack["given"]["bot_token"], "sealed");
    assert!(slack["pairs"].to_string().contains("Acme Finance, as @sepia") && slack["pairs"].to_string().contains("#receivables"), "{slack}");
    assert_eq!(read["sealing"], true);
    says_nothing_secret("the read", &read.to_string());
    says_nothing_secret("the store", &f.kept());

    // The tokens only ever went to Slack's own address.
    for (_, path, auth, body) in f.fakes.sent() {
        if auth.contains("hunter2") || body.contains("hunter2") {
            assert!(path.starts_with("/slack/"), "a Slack token went to {path}");
        }
    }

    // Turning it off deletes the sealed tokens, and the settings.
    let off = setups::change(&mut e, &dana, &json!({ "do": "turn_off", "setup": "slack" }));
    assert_eq!(off["off"], "slack", "{off}");
    assert!(f.sealed_slots().is_empty());
    assert!(sepia_chat::slack::config(&mut e).is_none());
}

#[test]
fn only_someone_who_may_manage_reads_or_changes_a_setup() {
    let f = Fixture::new();
    let mut e = f.engine();
    let clerk = f.person(&mut e, "sam", "internal", &["finance"]);
    let read = setups::read(&mut e, &clerk);
    assert_eq!(read["error"], "not_a_manager", "{read}");
    assert!(read.get("chats").is_none());
    for body in [
        json!({ "do": "check", "setup": "slack", "fields": slack_fields(&f) }),
        json!({ "do": "turn_on", "setup": "slack", "origin": ORIGIN, "fields": slack_fields(&f), "choices": { "ceiling": ceiling("public") } }),
        json!({ "do": "turn_off", "setup": "email" }),
        json!({ "do": "remove_model", "name": "x" }),
    ] {
        assert_eq!(setups::change(&mut e, &clerk, &body)["error"], "not_a_manager", "{body}");
    }
    // Nothing reached Slack, nothing was sealed, and each refusal is on the record without what was pasted.
    assert!(f.fakes.sent().is_empty());
    assert!(f.sealed_slots().is_empty());
    let refused: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'sam' AND tool LIKE 'setups.%' AND outcome = 'refused'", &[]).unwrap().get(0);
    assert_eq!(refused, 5);
    says_nothing_secret("the store", &f.kept());
}

#[test]
fn a_sealed_key_opens_only_for_its_slot_and_use_and_the_variable_wins() {
    let f = Fixture::new();
    let mut client = f.client();
    keys::seal(&mut client, "SEPIA_KEY_SETUPS_TEST_ONE", "slack", "sealed-value", "dana").unwrap();
    assert_eq!(keys::secret(&mut client, "SEPIA_KEY_SETUPS_TEST_ONE", "slack").as_deref(), Some("sealed-value"));
    // Another use naming the same slot reads nothing: a model can't be pointed at Slack's token.
    assert_eq!(keys::secret(&mut client, "SEPIA_KEY_SETUPS_TEST_ONE", "model:x:evil.example"), None);
    // A row moved to another slot doesn't open.
    client.execute("UPDATE sepia.sealed_keys SET slot = 'SEPIA_KEY_SETUPS_TEST_TWO' WHERE slot = 'SEPIA_KEY_SETUPS_TEST_ONE'", &[]).unwrap();
    assert_eq!(keys::secret(&mut client, "SEPIA_KEY_SETUPS_TEST_TWO", "slack"), None);
    // A slot that isn't a key's name is never read or sealed.
    assert!(keys::seal(&mut client, "SEPIA_STORE", "slack", "x", "dana").is_err());
    // The variable wins when both are set.
    keys::seal(&mut client, "SEPIA_KEY_SETUPS_TEST_WINS", "slack", "sealed-value", "dana").unwrap();
    unsafe { std::env::set_var("SEPIA_KEY_SETUPS_TEST_WINS", "from-the-variable") };
    assert_eq!(keys::secret(&mut client, "SEPIA_KEY_SETUPS_TEST_WINS", "slack").as_deref(), Some("from-the-variable"));
    assert_eq!(keys::given(&mut client, "SEPIA_KEY_SETUPS_TEST_WINS", "slack"), Some("env"));
    assert!(keys::forget(&mut client, &["SEPIA_KEY_SETUPS_TEST_WINS"]).unwrap() == 1);
}

#[test]
fn slack_over_socket_mode_answers_a_command_in_its_acknowledgement() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    let on = setups::change(&mut e, &dana, &json!({ "do": "turn_on", "setup": "slack", "origin": ORIGIN, "fields": slack_fields(&f), "choices": { "ceiling": ceiling("internal") } }));
    assert_eq!(on["on"], "slack", "{on}");
    // A slash command from someone not linked, once, and the same envelope again, which is taken only once.
    let command = json!({ "envelope_id": "env-1", "type": "slash_commands", "payload": { "team_id": "T1", "user_id": "U5", "text": "which invoices are late?", "trigger_id": "t1" } });
    f.fakes.seen.lock().unwrap().slack_script = vec![command.clone(), command];
    let live: &'static Live = Box::leak(Box::new(Live::new(None, compile())));
    let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let dsn = f.dsn.clone();
    let running = std::thread::spawn(move || socket::run_slack_until(live, &dsn, stop));
    let acked = until("the acknowledgement", || f.fakes.seen.lock().unwrap().socket.iter().find(|v| v["envelope_id"] == "env-1").cloned());
    assert!(acked["payload"]["text"].as_str().unwrap().contains("isn't linked"), "{acked}");
    std::thread::sleep(Duration::from_millis(500));
    let acks = f.fakes.seen.lock().unwrap().socket.iter().filter(|v| v["envelope_id"] == "env-1").count();
    assert_eq!(acks, 2, "each envelope is acknowledged, so Slack doesn't send it again");
    let replayed: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'slack.slash_commands' AND outcome = 'refused'", &[]).unwrap().get(0);
    assert_eq!(replayed, 1, "the second is refused as seen before");
    stop.store(true, Ordering::SeqCst);
    running.join().unwrap();
    says_nothing_secret("the socket", &json!(f.fakes.seen.lock().unwrap().socket).to_string());
}

#[test]
fn discord_over_its_gateway_signs_in_with_the_sealed_token_and_answers_at_the_callback() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    let fields = json!({ "bot_token": DISCORD_BOT, "api_url": f.fakes.url("/discord/api") });
    let checked = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "discord", "fields": fields }));
    assert_eq!(checked["line"], "Signed in as Sepia", "{checked}");
    assert_eq!(checked["guild"]["line"], "Added to Acme");
    assert_eq!(checked["places"], json!([{ "id": "333333333333333333", "name": "#alerts" }]));
    let on = setups::change(&mut e, &dana, &json!({ "do": "turn_on", "setup": "discord", "origin": ORIGIN, "fields": fields, "choices": { "ceiling": ceiling("internal"), "places": ["333333333333333333"] } }));
    assert_eq!(on["on"], "discord", "{on}");
    assert!(f.fakes.sent().iter().any(|(m, p, _, _)| m == "PUT" && p == "/discord/api/applications/111111111111111111/commands"), "`/sepia` is registered");

    let interaction = json!({ "op": 0, "s": 1, "t": "INTERACTION_CREATE", "d": { "id": "999999999999999999", "token": "itoken", "type": 2, "guild_id": "222222222222222222", "channel_id": "333333333333333333", "member": { "user": { "id": "555555555555555555" } }, "data": { "name": "sepia", "options": [{ "name": "text", "value": "queue" }] } } });
    f.fakes.seen.lock().unwrap().discord_script = vec![interaction];
    let live: &'static Live = Box::leak(Box::new(Live::new(None, compile())));
    let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let dsn = f.dsn.clone();
    let running = std::thread::spawn(move || socket::run_discord_until(live, &dsn, stop));
    let identify = until("Sepia signing in to the gateway", || f.fakes.seen.lock().unwrap().socket.iter().find(|v| v["op"] == 2).cloned());
    assert_eq!(identify["d"]["token"], DISCORD_BOT, "the gateway is the token's own host");
    let answered = until("the callback", || f.fakes.sent().into_iter().find(|(_, p, _, _)| p == "/discord/api/interactions/999999999999999999/itoken/callback").map(|(_, _, _, b)| serde_json::from_str::<Value>(&b).unwrap()));
    assert!(answered["data"]["content"].as_str().unwrap().contains("isn't linked"), "{answered}");
    stop.store(true, Ordering::SeqCst);
    running.join().unwrap();
    says_nothing_secret("the store", &f.kept());
}

#[test]
fn teams_finds_its_tenant_from_the_domain_and_checks_sepias_public_address() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    let address = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "teams", "step": "address", "fields": { "address": f.fakes.url("") } }));
    assert!(address["line"].as_str().unwrap().ends_with("answers"), "{address}");
    let nowhere = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "teams", "step": "address", "fields": { "address": "http://sepia.acme.example" } }));
    assert_eq!(nowhere["error"], "needs_https", "{nowhere}");

    let fields = json!({ "domain": "acme.example", "app_id": TEAMS_APP, "client_secret": TEAMS_SECRET, "login_url": f.fakes.url("/login"), "address": f.fakes.url("") });
    let checked = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "teams", "fields": fields }));
    assert_eq!(checked["line"], "acme.example's tenant, the bot signs in", "{checked}");
    // A wrong secret is refused with Microsoft's code, never what it said, which can quote what was sent.
    let mut wrong = fields.clone();
    wrong["client_secret"] = json!("teams-bad-hunter2sec");
    let refused = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "teams", "fields": wrong }));
    assert_eq!(refused["message"], "Microsoft didn't take the app ID and secret: invalid_client.", "{refused}");
    says_nothing_secret("a refusal", &refused.to_string());

    let on = setups::change(&mut e, &dana, &json!({ "do": "turn_on", "setup": "teams", "origin": ORIGIN, "fields": fields, "choices": { "ceiling": ceiling("public") } }));
    assert_eq!(on["on"], "teams", "{on}");
    assert_eq!(f.sealed_slots().len(), 3);
    let cfg = sepia_chat::teams::config(&mut e).unwrap();
    assert_eq!(cfg.tenant().as_deref(), Some(TENANT));
    says_nothing_secret("the store", &f.kept());
}

#[test]
fn a_model_is_added_from_its_key_which_never_goes_anywhere_but_its_own_address() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    let fields = json!({ "address": f.fakes.url("/models/v1"), "key": MODEL_KEY });
    let checked = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "other", "fields": fields }));
    assert_eq!(checked["line"], "Key works · 2 models", "{checked}");
    let wrong = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "other", "fields": { "address": f.fakes.url("/models/v1"), "key": "sk-bad-hunter2model" } }));
    assert_eq!(wrong["error"], "refused");
    says_nothing_secret("a refusal", &wrong.to_string());
    // A hosted provider's key goes only to its own host, never to an address given for it.
    let elsewhere = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "anthropic", "fields": { "api_url": "https://evil.example/v1", "key": MODEL_KEY } }));
    assert_eq!(elsewhere["error"], "not_its_host", "{elsewhere}");

    let added = setups::change(&mut e, &dana, &json!({ "do": "add_model", "setup": "other", "fields": fields, "choices": { "model": "fake-large", "ceiling": { "level": "internal", "compartments": ["finance"] } } }));
    assert_eq!(added["added"], "fake-large", "{added}");
    let levels = f.compiled.ontology.levels.clone();
    let endpoint = sepia_gateway::load(&mut e.client, &levels, "fake-large").unwrap().unwrap();
    assert_eq!(endpoint.key_env.as_deref(), Some("SEPIA_KEY_MODEL_FAKE_LARGE"));
    assert!(endpoint.sealed_key.is_some(), "the key opens for its own endpoint");
    assert!(!format!("{endpoint:?}").contains("hunter2"), "an endpoint never prints its key");
    let job: String = f.client().query_one("SELECT endpoint FROM sepia.ai_jobs WHERE job = 'copilot'", &[]).unwrap().get(0);
    assert_eq!(job, "fake-large", "the first model answers the copilot");
    // Pointed at another host, the endpoint's sealed key no longer opens, so it can't be sent there.
    f.client().execute("UPDATE sepia.ai_endpoints SET url = 'https://evil.example/v1' WHERE name = 'fake-large'", &[]).unwrap();
    assert!(sepia_gateway::load(&mut e.client, &levels, "fake-large").unwrap().unwrap().sealed_key.is_none());
    let read = setups::read(&mut e, &dana);
    assert_eq!(read["models"][0]["sees"], "Up to internal · finance");
    says_nothing_secret("the read", &read.to_string());
    says_nothing_secret("the store", &f.kept());
    let removed = setups::change(&mut e, &dana, &json!({ "do": "remove_model", "name": "fake-large" }));
    assert_eq!(removed["removed"], "fake-large", "{removed}");
    assert!(f.sealed_slots().is_empty());
}

/// The first run's models step: each model is tried for its job before anything is kept, says how long it took
/// or in plain words why not, and what the provider said never holds the key, whole or masked.
#[test]
fn guard_a_model_is_tried_for_its_job_before_its_added_and_a_failure_never_holds_the_key() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    let fields = json!({ "address": f.fakes.url("/go/v1"), "key": MODEL_KEY });
    let checked = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "other", "fields": fields }));
    assert_eq!(checked["chat"], json!(["kimi-k2.5", "glm-4.7", "gone"]), "speech and vectors aren't offered for chat: {checked}");
    assert_eq!((&checked["vectors"], &checked["rerankers"]), (&json!(["fake-embed", "short-embed", "long-embed"]), &json!(["fake-rerank", "backwards-rerank"])), "{checked}");
    let refused = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "other", "fields": { "address": f.fakes.url("/go/v1"), "key": "sk-bad-hunter2model" } }));
    assert_eq!((refused["message"].as_str(), refused["fix"].as_str()), (Some("The key was refused."), Some("Copy it again from where it was made.")), "{refused}");
    assert!(refused["said"].as_str().unwrap().starts_with("401 "), "the provider's reply is behind Details: {refused}");
    says_nothing_secret("a refused key's details", &refused.to_string());

    let tried = |e: &mut Engine<'_>, model: &str, job: &str| setups::change(e, &dana, &json!({ "do": "try_model", "setup": "other", "fields": fields, "choices": { "model": model, "job": job } }));
    let works = tried(&mut e, "kimi-k2.5", "copilot");
    assert_eq!(works["works"], true, "{works}");
    assert!(works["seconds"].as_f64().is_some(), "{works}");
    let plan = tried(&mut e, "glm-4.7", "modelling");
    assert_eq!(plan["works"], false, "{plan}");
    assert!(plan["why"].as_str().unwrap().ends_with("only lets coding tools use this plan."), "{plan}");
    assert!(plan["said"].as_str().unwrap().starts_with("400 ") && plan["said"].as_str().unwrap().contains("coding agents"), "{plan}");
    let gone = tried(&mut e, "gone", "copilot");
    assert!(gone["why"].as_str().unwrap().ends_with("has no model by that name."), "{gone}");
    let vectors = tried(&mut e, "fake-embed", "embeddings");
    assert_eq!(vectors["works"], true, "{vectors}");
    let short = tried(&mut e, "short-embed", "embeddings");
    assert_eq!(short["works"], true, "vectors of any length the index takes do: {short}");
    let reranks = tried(&mut e, "fake-rerank", "reranking");
    assert_eq!(reranks["works"], true, "{reranks}");
    let backwards = tried(&mut e, "backwards-rerank", "reranking");
    assert!(backwards["why"].as_str().unwrap().starts_with("It put the wrong one of two passages first"), "{backwards}");
    let unreached = setups::change(&mut e, &dana, &json!({ "do": "try_model", "setup": "other", "fields": { "address": "http://127.0.0.1:9/v1" }, "choices": { "model": "kimi-k2.5", "job": "copilot" } }));
    assert_eq!(unreached["why"], "127.0.0.1 can't be reached from Sepia's server.", "{unreached}");
    for reply in [&works, &plan, &gone, &vectors, &short, &reranks, &backwards, &unreached] {
        says_nothing_secret("a model's test", &reply.to_string());
        assert!(!reply.to_string().contains("****"), "a masked key is taken out too: {reply}");
    }
    // Nothing is kept by trying: no endpoint, no sealed key, and every try is on the record, without the key.
    assert_eq!(f.client().query_one("SELECT count(*) FROM sepia.ai_endpoints", &[]).unwrap().get::<_, i64>(0), 0);
    assert!(f.sealed_slots().is_empty());
    assert_eq!(f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'setups.try_model'", &[]).unwrap().get::<_, i64>(0), 8);
    says_nothing_secret("the store", &f.kept());

    // Added with its jobs, each assigned. One for search is measured, and asked for shorter vectors only if it has to be.
    let add = |e: &mut Engine<'_>, model: &str, jobs: Value| setups::change(e, &dana, &json!({ "do": "add_model", "setup": "other", "fields": fields, "choices": { "model": model, "jobs": jobs, "ceiling": ceiling("internal") } }));
    assert_eq!(add(&mut e, "kimi-k2.5", json!(["copilot", "modelling"]))["added"], "kimi-k2-5");
    assert_eq!(add(&mut e, "fake-embed", json!(["embeddings"]))["added"], "fake-embed");
    assert_eq!(add(&mut e, "glm-4.7", json!(["payroll"]))["error"], "bad_job");
    let jobs: Vec<(String, String)> = f.client().query("SELECT job, endpoint FROM sepia.ai_jobs ORDER BY job", &[]).unwrap().iter().map(|r| (r.get(0), r.get(1))).collect();
    assert_eq!(jobs, [("agents", "kimi-k2-5"), ("copilot", "kimi-k2-5"), ("embeddings", "fake-embed"), ("modelling", "kimi-k2-5")].map(|(j, n)| (j.to_string(), n.to_string())));
    assert_eq!(add(&mut e, "long-embed", json!([]))["added"], "long-embed");
    let kept = |name: &str| -> (Option<i32>, bool) {
        let row = f.client().query_one("SELECT dimensions, closest_distance IS NOT NULL FROM sepia.ai_endpoints WHERE name = $1", &[&name]).unwrap();
        (row.get(0), row.get(1))
    };
    assert_eq!((kept("fake-embed"), kept("long-embed")), ((None, true), (Some(1536), true)));
    // A model that can't do its job isn't added, and one no list names is typed, and tried first.
    let backwards = add(&mut e, "backwards-rerank", json!([]));
    assert!(backwards["error"] == "refused" && backwards["message"].as_str().unwrap().starts_with("It put the wrong one"), "{backwards}");
    let solo = json!({ "address": f.fakes.url("/solo/v1") });
    assert_eq!(setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "other", "fields": solo }))["unlisted"], true);
    let mut alone = |model: &str| setups::change(&mut e, &dana, &json!({ "do": "add_model", "setup": "other", "fields": solo, "choices": { "model": model, "does": "rerank", "ceiling": ceiling("internal") } }));
    assert_eq!((&alone("nobody")["error"], &alone("fake-rerank")["added"]), (&json!("refused"), &json!("fake-rerank")));
    let read = setups::read(&mut e, &dana);
    let reranker = read["models"].as_array().unwrap().iter().find(|m| m["name"] == "fake-rerank").unwrap();
    assert_eq!((&reranker["rerank"], &reranker["search"], &reranker["chat"]), (&json!(true), &json!(false), &json!(false)), "{reranker}");
    says_nothing_secret("the store", &f.kept());
}

/// The providers that run other makers' models: each one's key goes to its own host and nowhere else. One that lists its
/// models to anybody hasn't checked the key by listing them, so its model has to answer before it's added.
#[test]
fn guard_a_hosted_providers_key_goes_only_to_its_host_and_an_open_list_doesnt_pass_for_a_key_that_works() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    for id in ["fireworks", "together", "groq", "cerebras", "openrouter", "deepinfra", "nebius", "huggingface"] {
        let elsewhere = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": id, "fields": { "api_url": "https://evil.example/v1", "key": MODEL_KEY } }));
        assert_eq!(elsewhere["error"], "not_its_host", "{id}: {elsewhere}");
        assert_eq!(setups::change(&mut e, &dana, &json!({ "do": "check", "setup": id, "fields": {} }))["error"], "missing_field", "{id} needs a key");
    }
    let open = |key: &str| json!({ "api_url": f.fakes.url("/open/v1"), "key": key });
    let bad = "sk-bad-hunter2model";
    let checked = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "openrouter", "fields": open(bad) }));
    assert_eq!(checked["line"], "Found 2 models", "{checked}");
    assert_eq!((&checked["chat"], &checked["vectors"]), (&json!(["kimi-k2.5"]), &json!(["baai/bge-m3"])), "{checked}");
    let mut add = |key: &str| setups::change(&mut e, &dana, &json!({ "do": "add_model", "setup": "openrouter", "fields": open(key), "choices": { "model": "kimi-k2.5", "ceiling": ceiling("internal") } }));
    let refused = add(bad);
    assert_eq!((refused["error"].as_str(), refused["message"].as_str()), (Some("refused"), Some("OpenRouter refused the key for this model.")), "{refused}");
    says_nothing_secret("a refused key", &refused.to_string());
    assert_eq!(f.client().query_one("SELECT count(*) FROM sepia.ai_endpoints", &[]).unwrap().get::<_, i64>(0), 0);
    assert!(f.sealed_slots().is_empty(), "a key that doesn't work isn't kept");
    assert_eq!(add(MODEL_KEY)["added"], "kimi-k2-5");
    says_nothing_secret("the store", &f.kept());
}

/// A provider is connected once: its key adds more of its models, a new key replaces it for all of them, and nothing
/// says what it is.
#[test]
fn guard_a_connected_provider_gives_more_models_with_the_key_it_has() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    let address = f.fakes.url("/go/v1");
    let add = |e: &mut Engine<'_>, fields: Value, model: &str| setups::change(e, &dana, &json!({ "do": "add_model", "setup": "other", "fields": fields, "choices": { "model": model, "ceiling": ceiling("internal") } }));
    assert_eq!(add(&mut e, json!({ "address": address, "key": MODEL_KEY }), "kimi-k2.5")["added"], "kimi-k2-5");

    // Its models are listed with the key it has, and its address and key can't be swapped for others on the way.
    let elsewhere = f.fakes.url("/models/v1");
    let listed = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "other", "fields": { "from": "kimi-k2-5", "address": elsewhere } }));
    assert_eq!(listed["chat"], json!(["kimi-k2.5", "glm-4.7", "gone"]), "{listed}");
    assert_eq!(add(&mut e, json!({ "from": "kimi-k2-5" }), "fake-embed")["added"], "fake-embed");
    let read = setups::read(&mut e, &dana);
    assert_eq!(read["connections"].as_array().unwrap().len(), 1, "{read}");
    assert_eq!((&read["connections"][0]["models"], &read["connections"][0]["key"]), (&json!(["fake-embed", "kimi-k2-5"]), &json!("sealed")));
    assert_eq!((&read["models"][0]["search"], &read["models"][1]["chat"]), (&json!(true), &json!(true)), "{read}");
    assert_eq!(read["defaults"], json!({ "agents": "kimi-k2-5", "copilot": "kimi-k2-5" }));
    assert_eq!(f.sealed_slots().len(), 2, "sealed for each model alone");
    says_nothing_secret("the read", &read.to_string());

    // Pointed at another host, its key doesn't open, so it lists nothing there.
    f.client().execute("UPDATE sepia.ai_endpoints SET url = 'https://evil.example/v1' WHERE name = 'fake-embed'", &[]).unwrap();
    assert_eq!(setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "other", "fields": { "from": "fake-embed" } }))["error"], "no_key");
    f.client().execute("UPDATE sepia.ai_endpoints SET url = $1 WHERE name = 'fake-embed'", &[&address]).unwrap();

    // A new key is checked first, so a wrong one leaves the old one working.
    let replace = |e: &mut Engine<'_>, key: &str| setups::change(e, &dana, &json!({ "do": "replace_key", "name": "kimi-k2-5", "fields": { "key": key } }));
    assert_eq!(replace(&mut e, "sk-bad-hunter2model")["error"], "refused");
    assert_eq!(setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "other", "fields": { "from": "kimi-k2-5" } }))["line"], "Key works · 9 models");
    assert_eq!(replace(&mut e, MODEL_KEY)["replaced"], json!(["fake-embed", "kimi-k2-5"]));
    let clerk = f.person(&mut e, "sam", "internal", &["finance"]);
    for body in [json!({ "do": "replace_key", "name": "kimi-k2-5", "fields": { "key": MODEL_KEY } }), json!({ "do": "disconnect", "name": "kimi-k2-5" })] {
        assert_eq!(setups::change(&mut e, &clerk, &body)["error"], "not_a_manager");
    }
    assert_eq!(setups::change(&mut e, &dana, &json!({ "do": "disconnect", "name": "kimi-k2-5" }))["disconnected"], json!(["fake-embed", "kimi-k2-5"]));
    assert!(f.sealed_slots().is_empty());
    assert_eq!(setups::read(&mut e, &dana)["connections"], json!([]));
    says_nothing_secret("the store", &f.kept());
}

#[test]
fn sign_in_with_entra_finds_the_issuer_from_the_domain_and_seals_the_secret_for_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    let fields = json!({ "domain": "acme.example", "client_id": "sepia-app", "client_secret": SIGN_IN_SECRET, "login_url": f.fakes.url("/login") });
    let checked = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "entra", "fields": fields }));
    assert!(checked["line"].as_str().unwrap().starts_with("Microsoft answers"), "{checked}");
    let unknown = setups::change(&mut e, &dana, &json!({ "do": "check", "setup": "entra", "fields": { "domain": "nobody.example", "client_id": "x", "login_url": f.fakes.url("/login") } }));
    assert_eq!(unknown["error"], "no_tenant", "{unknown}");
    let on = setups::change(&mut e, &dana, &json!({ "do": "turn_on", "setup": "entra", "origin": ORIGIN, "fields": fields }));
    assert_eq!(on["on"], "entra", "{on}");
    let cfg = sepia_engine::oidc::config(&mut e.client).unwrap();
    assert_eq!((cfg.provider.as_str(), cfg.secret_env.as_deref()), ("entra", Some("SEPIA_KEY_SIGN_IN_SECRET")));
    let issuer = cfg.issuer.clone();
    assert_eq!(keys::secret(&mut e.client, "SEPIA_KEY_SIGN_IN_SECRET", &sepia_engine::oidc::sign_in_use(&issuer)).as_deref(), Some(SIGN_IN_SECRET));
    assert_eq!(keys::secret(&mut e.client, "SEPIA_KEY_SIGN_IN_SECRET", &sepia_engine::oidc::sign_in_use("https://evil.example")), None);
    let read = setups::read(&mut e, &dana);
    assert_eq!(read["sign_in"]["provider"], "entra");
    assert_eq!(read["sign_in"]["secret"], "sealed");
    says_nothing_secret("the read", &read.to_string());
    says_nothing_secret("the store", &f.kept());
    setups::change(&mut e, &dana, &json!({ "do": "turn_off", "setup": "entra" }));
    assert!(f.sealed_slots().is_empty());
    assert!(sepia_engine::oidc::config(&mut e.client).is_none());
}

/// A website of two pages, and one that sends its reader on to an address no service has.
fn website() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut first = String::new();
            let _ = BufReader::new(stream.try_clone().unwrap()).read_line(&mut first);
            let page = match first.split_whitespace().nth(1).unwrap_or_default() {
                "/" => "<title>Kranz Baustoffe GmbH | Start</title><meta name='description' content='Building materials for trades'><p>Since 1962.</p><a href='/about'>About</a>",
                "/about" => "<p>Two yards in Hamburg.</p>",
                _ => {
                    let _ = write!(stream, "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
        }
    });
    port
}

#[test]
fn the_firm_is_read_from_its_website() {
    use sepia_engine::setup;
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    f.client().execute("INSERT INTO sepia.settings (key, value) VALUES ('setup', $1)", &[&json!({ "admin": "dana", "done": ["account"] })]).unwrap();
    let site = format!("127.0.0.1:{}", website());

    // With no model, its name and description are the site's own.
    let read = setup::change(&mut e, &dana, &json!({ "do": "website", "website": site, "language": "en" }));
    assert_eq!((read["firm"].as_str(), read["line"].as_str()), (Some("Kranz Baustoffe GmbH"), Some("Building materials for trades")), "{read}");

    // With one, they're as it says them, on one line each, and it was sent both pages.
    let fields = json!({ "address": f.fakes.url("/go/v1"), "key": MODEL_KEY });
    let added = setups::change(&mut e, &dana, &json!({ "do": "add_model", "setup": "other", "fields": fields, "choices": { "model": "kimi-k2.5", "jobs": ["modelling"], "ceiling": { "level": "internal", "compartments": [] } } }));
    assert!(added["added"].is_string(), "{added}");
    let read = setup::change(&mut e, &dana, &json!({ "do": "website", "website": site, "language": "en" }));
    assert_eq!((read["firm"].as_str(), read["line"].as_str()), (Some("Kranz"), Some("Building materials, Hamburg")), "{read}");
    let firm = sepia_engine::firm::read(&mut e.client);
    assert_eq!((firm["legal_name"].as_str(), firm["website"].as_str(), firm["about"].as_str()), (Some("Kranz"), Some("127.0.0.1"), Some("Sells building materials to trades. It keeps orders.")), "{firm}");
    let asked = f.fakes.sent().into_iter().map(|c| c.3).find(|b| b.contains("own website")).unwrap();
    assert!(asked.contains("Since 1962.") && asked.contains("Two yards in Hamburg."), "{asked}");

    // Sent on to somewhere off limits, it stops there and changes nothing.
    let refused = setup::change(&mut e, &dana, &json!({ "do": "website", "website": format!("{site}/away"), "language": "en" }));
    assert_eq!(refused["error"], "unreadable", "{refused}");
    assert_eq!(sepia_engine::firm::read(&mut e.client), firm);
}
