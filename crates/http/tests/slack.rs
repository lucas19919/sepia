//! Slack: linking, notices, buttons and the copilot, against a local fake of Slack, which signs and sends requests the
//! way Slack does, and a fake model. Bolt is on the credit watch, so it and order O2 are confidential. Dana is cleared
//! for them, Erin isn't, and both are in the buyers team.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::live::Live;
use sepia_chat::slack;
use sepia_engine::{Actor, Engine, actors};
use sepia_http::http;
use sepia_gateway::NewEndpoint;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Once;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const SECRET: &str = "slack-test-signing-secret";

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [procurement, finance]
object_types:
  Supplier:
    meaning: "A firm we buy parts from."
    title: name
    key_properties: [code, on_watch]
    properties:
      name: { type: string, required: true, search: semantic, meaning: "Its name." }
      code: { type: string, search: exact, required: true, meaning: "Our code for it." }
      on_watch: { type: boolean, required: true, meaning: "It's on the credit watch." }
    security:
      read: { level: internal, compartments: [procurement] }
      raise:
        - when: "on_watch"
          to: confidential
  Order:
    meaning: "An order placed with one supplier."
    title: number
    key_properties: [status, value]
    properties:
      number: { type: string, search: exact, required: true, meaning: "Its number." }
      status: { type: enum, values: [open, done], required: true, meaning: "Where it stands." }
      value: { type: money, meaning: "What it costs." }
      note: { type: string, meaning: "A note, owned by Sepia." }
    links:
      supplier: { to: Supplier, cardinality: one, inverse: orders, required: true, meaning: "Who it's with." }
    functions:
      is_open: { returns: boolean, expression: "status == 'open'", meaning: "It's not finished." }
    rules:
      needs_a_look: { kind: flag, when: "is_open && note == null", severity: high, suggests: [note_it], meaning: "Nobody has looked at this open order." }
    actions:
      note_it:
        meaning: "Note something about this order."
        use_when: "Someone has looked at it."
        context: [status]
        params:
          note: { type: string, meaning: "The note." }
        allowed_if: "is_open"
        effects:
          - set: { note: params.note }
        undo: irreversible
    security:
      read: { level: internal, compartments: [procurement] }
      properties:
        value: { level: confidential, compartments: [finance] }
      raise:
        - from: supplier
      actions:
        note_it: { run: { level: internal }, eyes: 2 }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Supplier" (_id, _level, _first_sync, _last_change, name, code, on_watch) VALUES
    ('S1', 1, 1, 1, 'Acme', 'A-1', false),
    ('S2', 2, 1, 1, 'Bolt', 'B-2', true);
INSERT INTO objects."Order" (_id, _level, _first_sync, _last_change, number, status, value__amount, value__currency) VALUES
    ('O1', 1, 1, 1, 'PO-111', 'open', 500, 'USD'),
    ('O2', 2, 1, 1, 'PO-222', 'open', 900, 'USD'),
    ('O4', 1, 1, 1, 'PO-444', 'open', 700, 'USD');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Order', 'supplier', 'O1', 'Supplier', 'S1'),
    ('Order', 'supplier', 'O2', 'Supplier', 'S2'),
    ('Order', 'supplier', 'O4', 'Supplier', 'S1');
"#;

static NEXT: AtomicUsize = AtomicUsize::new(0);
static ENV: Once = Once::new();

fn python() -> Vec<String> {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string()).split_whitespace().map(str::to_string).collect()
}

fn http_call(port: u64, method: &str, path: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
    write!(stream, "{method} {path} HTTP/1.0\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, reply.split("\r\n\r\n").nth(1).unwrap_or_default().to_string())
}

/// A local server from tests/fakes, and the port it says it's on.
fn start_fake(name: &str) -> (Child, u64) {
    let python = python();
    let (program, prefix) = python.split_first().unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fakes").join(name);
    let mut child = Command::new(program).args(prefix).arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port = serde_json::from_str::<Value>(&line).unwrap_or_else(|_| panic!("{name} didn't start: {line}"))["port"].as_u64().unwrap();
    (child, port)
}

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    // Kept for as long as the fixture, so the fake model serves until the test ends.
    #[allow(dead_code)]
    model: FakeModel,
    model_port: u64,
    slack: Child,
    slack_port: u64,
    port: u64,
}

impl Fixture {
    fn new() -> Self {
        ENV.call_once(|| unsafe {
            std::env::set_var("SEPIA_KEY_SLACK_TEST_BOT_TOKEN", "xoxb-fake-token");
            std::env::set_var("SEPIA_KEY_SLACK_TEST_SIGNING_SECRET", SECRET);
            // The fakes are on this machine.
            std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
        });
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("slack", &compiled.ontology, &DATA.replace("{version}", &compiled.version));

        let model = FakeModel::start();
        let model_port = model.port as u64;
        let (slack, slack_port) = start_fake("slack.py");
        let url = format!("http://127.0.0.1:{model_port}/v1");
        let endpoint = NewEndpoint { name: "main", url: &url, model: "fake-model", runs: "inside", highest_level: "confidential", compartments: &compiled.ontology.compartments, key_env: None, dimensions: None, closest_distance: Some(1.5) };
        sepia_gateway::add(&mut Client::connect(&dsn, NoTls).unwrap(), &compiled.ontology.levels, &endpoint).unwrap();
        sepia_gateway::assign(&mut Client::connect(&dsn, NoTls).unwrap(), "copilot", "main").unwrap();

        let live: &'static Live = Box::leak(Box::new(Live::new(None, compile_full(&inputs).unwrap())));
        let server: &'static sepia_http::http::HttpServer = Box::leak(Box::new(sepia_http::http::HttpServer::bind("127.0.0.1:0").unwrap()));
        let port = server.server_addr().port() as u64;
        let served = dsn.clone();
        std::thread::spawn(move || http::serve(server, live, &served, 2, &http::App { dir: None, secure_cookie: false, worker: None, forwarded_for: false }));

        let f = Self { compiled, name, dsn, model, model_port, slack, slack_port, port };
        let mut e = f.engine();
        let boss = f.actor(&mut e, "boss", "restricted", &["procurement", "finance"]);
        let set = slack::change(&mut e, &boss, &json!({ "do": "set_config", "slack": {
            "bot_token_env": "SEPIA_KEY_SLACK_TEST_BOT_TOKEN", "signing_secret_env": "SEPIA_KEY_SLACK_TEST_SIGNING_SECRET",
            "app_url": "https://sepia.example.com", "api_url": format!("http://127.0.0.1:{slack_port}/api"), "team": "T1",
            // As high as the model goes, unless a test lowers it.
            "ceiling": { "level": "restricted", "compartments": ["procurement", "finance"] },
        } }));
        assert!(set.get("error").is_none(), "{set}");
        let mut c = f.client();
        c.batch_execute("INSERT INTO sepia.teams (id, name) VALUES ('buyers', 'Buyers')").unwrap();
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &compartments, None).unwrap();
        e.authenticate(&token).unwrap()
    }

    /// Dana and Erin, both buyers, both linked to Slack.
    fn buyers(&self, e: &mut Engine<'_>) -> (Actor, Actor) {
        let dana = self.actor(e, "dana", "confidential", &["procurement", "finance"]);
        let erin = self.actor(e, "erin", "internal", &["procurement"]);
        self.client().batch_execute("INSERT INTO sepia.team_members (team_id, person) VALUES ('buyers', 'dana'), ('buyers', 'erin')").unwrap();
        self.link(e, "dana", "UDANA");
        self.link(e, "erin", "UERIN");
        (dana, erin)
    }

    fn boss(&self, e: &mut Engine<'_>) -> Actor {
        actors::current(&mut e.client, &self.compiled.ontology, "boss").unwrap()
    }

    /// Links a person as if they'd sent a code from Slack. How linking works is tested on its own.
    fn link(&self, _e: &mut Engine<'_>, person: &str, user: &str) {
        self.client()
            .execute("INSERT INTO sepia.channel_links (provider, person, confirmed, team, external_user, linked_by) VALUES ('slack', $1, true, 'T1', $2, $1)", &[&person, &user])
            .unwrap();
    }

    fn set(&self, e: &mut Engine<'_>, slack: Value) {
        let boss = self.boss(e);
        let set = slack::change(e, &boss, &json!({ "do": "set_config", "slack": slack }));
        assert!(set.get("error").is_none(), "{set}");
    }

    /// Slack sends Sepia something, signed with the firm's secret unless `sign` changes it.
    fn send(&self, kind: &str, body: Value, sign: Value) -> (u16, String) {
        let mut order = json!({ "url": format!("http://127.0.0.1:{}", self.port), "secret": SECRET, "kind": kind, "body": body });
        if let Some(extra) = sign.as_object() {
            for (k, v) in extra {
                order[k] = v.clone();
            }
        }
        let (_, reply) = http_call(self.slack_port, "POST", "/_send", &order.to_string());
        let reply: Value = serde_json::from_str(&reply).unwrap();
        (reply["status"].as_u64().unwrap() as u16, reply["body"].as_str().unwrap_or_default().to_string())
    }

    fn posts(&self) -> Vec<Value> {
        serde_json::from_str(&http_call(self.slack_port, "GET", "/_posts", "").1).unwrap()
    }

    fn posts_to(&self, user: &str) -> Vec<Value> {
        self.posts().into_iter().filter(|p| p["body"]["channel"] == user || p["body"]["channel"] == "D1" && user == "D1").collect()
    }

    fn fail_next(&self, how: Value) {
        http_call(self.slack_port, "POST", "/_fail", &how.to_string());
    }

    /// Waits for Slack to have been sent as many posts as this, since some are sent after Sepia has answered.
    fn wait_for_posts(&self, at_least: usize) -> Vec<Value> {
        let started = Instant::now();
        loop {
            let posts = self.posts();
            if posts.len() >= at_least || started.elapsed() > Duration::from_secs(20) {
                return posts;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn script(&self, turns: Value) {
        http_call(self.model_port, "POST", "/_script", &turns.to_string());
    }

    fn sent_to_model(&self) -> String {
        http_call(self.model_port, "GET", "/_requests", "").1
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }

    fn one(&self, sql: &str) -> Option<String> {
        self.client().query_opt(sql, &[]).unwrap().and_then(|r| r.get(0))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.slack.kill();
        let _ = self.slack.wait();
        store::drop(&self.name);
    }
}

fn press(user: &str, action: &str, value: i64, note: Option<&str>) -> Value {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    json!({
        "type": "block_actions", "team": { "id": "T1" }, "user": { "id": user }, "trigger_id": format!("trigger-{n}"),
        "container": { "type": "message", "channel_id": "D1", "message_ts": "1000.000100" },
        "actions": [{ "action_id": action, "value": value.to_string(), "action_ts": format!("{n}.5") }],
        "state": { "values": { format!("note-{value}"): { "note": { "type": "plain_text_input", "value": note } } } },
    })
}

fn command(user: &str, text: &str) -> Value {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    json!({ "team_id": "T1", "user_id": user, "command": "/sepia", "text": text, "trigger_id": format!("command-{n}") })
}

fn text_of(post: &Value) -> String {
    post["body"].to_string()
}

fn work_state(f: &Fixture, item: i64) -> (String, Option<String>) {
    let row = f.client().query_one("SELECT state, owner FROM sepia.work_items WHERE id = $1", &[&item]).unwrap();
    (row.get(0), row.get(1))
}

// Signatures

#[test]
fn a_request_slack_didnt_sign_is_refused() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.buyers(&mut e);
    let opened = e.call(&dana, "open_work", &json!({ "object": "Order/O1", "title": "Chase it" }));
    let item = opened["work"].as_i64().unwrap();

    // Signed with the wrong secret, or too long ago to be fresh, it does nothing at all.
    let (status, _) = f.send("interactivity", press("UDANA", "take", item, None), json!({ "bad_signature": true }));
    assert_eq!(status, 401);
    let stale = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - 600;
    let (status, _) = f.send("interactivity", press("UDANA", "take", item, None), json!({ "timestamp": stale }));
    assert_eq!(status, 401, "an old request can't be sent again");
    let (status, _) = f.send("commands", command("UDANA", "Which orders are open?"), json!({ "bad_signature": true }));
    assert_eq!(status, 401);
    assert_eq!(work_state(&f, item).0, "open", "nothing was taken");
    assert!(f.posts().is_empty(), "nothing was posted");
    assert!(!f.sent_to_model().contains("Which orders"), "nothing was asked");
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE tool LIKE 'slack.%' AND outcome = 'refused' AND through = 'slack' AND args->>'why' = 'bad_signature'"), 3, "each is on the record");

    // A request without a signature at all gets the same.
    let (status, _) = http_call(f.port, "POST", "/api/slack/interactivity", "payload=%7B%7D");
    assert_eq!(status, 401);

    // Signed rightly, Slack's check of the address gets its challenge back.
    let (status, body) = f.send("events", json!({ "type": "url_verification", "challenge": "abc123" }), json!({}));
    assert_eq!((status, serde_json::from_str::<Value>(&body).unwrap()["challenge"].clone()), (200, json!("abc123")));
}

// Linking

#[test]
fn an_unlinked_slack_user_sees_nothing_but_how_to_link() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.actor(&mut e, "dana", "confidential", &["procurement", "finance"]);
    let opened = e.call(&dana, "open_work", &json!({ "object": "Order/O1", "title": "Chase it" }));
    let item = opened["work"].as_i64().unwrap();

    // A question gets only how to link, and never reaches the model.
    let (status, body) = f.send("commands", command("USTRANGER", "Which orders are open?"), json!({}));
    assert_eq!(status, 200);
    let reply: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(reply["response_type"], "ephemeral");
    assert!(reply["text"].as_str().unwrap().contains("isn't linked to Sepia"), "{reply}");
    assert!(!body.contains("PO-"), "{body}");
    // A direct message, and a button, the same.
    f.send("events", json!({ "type": "event_callback", "team_id": "T1", "event_id": "Ev1", "event": { "type": "message", "channel_type": "im", "user": "USTRANGER", "text": "Show me PO-111" } }), json!({}));
    let (status, _) = f.send("interactivity", press("USTRANGER", "take", item, None), json!({}));
    assert_eq!(status, 200);
    let posts = f.wait_for_posts(2);
    assert_eq!(posts.len(), 2, "{posts:?}");
    for post in &posts {
        assert_eq!(post["body"]["channel"], "USTRANGER");
        assert!(text_of(post).contains("isn't linked to Sepia"), "{post}");
        assert!(!text_of(post).contains("PO-111") && !text_of(post).contains("Chase"), "{post}");
    }
    assert_eq!(work_state(&f, item), ("open".to_string(), Some("dana".to_string())), "the button did nothing");
    assert!(!f.sent_to_model().contains("orders"), "nothing was asked");
    // Notices go only to linked people.
    slack::run_once(&mut e);
    e.call(&dana, "update_work", &json!({ "id": item, "due_days": 0 }));
    slack::run_once(&mut e);
    assert_eq!(f.posts().len(), 2);

    // Dana links herself with a code from the app, which works once.
    let code = slack::change(&mut e, &dana, &json!({ "do": "code" }));
    let code = code["code"].as_str().unwrap_or_else(|| panic!("{code}")).to_string();
    let (_, body) = f.send("commands", command("UDANA", &format!("link {code}")), json!({}));
    assert!(body.contains("now linked to Sepia as dana"), "{body}");
    assert_eq!(f.one("SELECT person FROM sepia.channel_links WHERE provider = 'slack' AND confirmed AND external_user = 'UDANA'").as_deref(), Some("dana"));
    let (_, body) = f.send("commands", command("USTRANGER", &format!("link {code}")), json!({}));
    assert!(body.contains("doesn't work"), "a code works once: {body}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.channel_links WHERE provider = 'slack' AND confirmed"), 1);
    let read = slack::read(&mut e, &dana);
    assert_eq!(read["me"]["slack_user"], "UDANA");
    assert!(read.get("setup").is_none(), "only managers see the setup: {read}");
    // Someone else's link is a manager's to set.
    let refused = slack::change(&mut e, &dana, &json!({ "do": "link", "person": "boss", "slack_user": "UBOSS" }));
    assert_eq!(refused["error"], "not_a_manager");
    // Another workspace is turned away, linked or not.
    let mut other = command("UDANA", "help");
    other["team_id"] = json!("T2");
    let (_, body) = f.send("commands", other, json!({}));
    assert!(body.contains("isn't the one Sepia is set up for"), "{body}");
}

// What a message shows

#[test]
fn a_message_never_shows_what_its_reader_cant_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, erin) = f.buyers(&mut e);
    // The first round starts from now.
    slack::run_once(&mut e);
    let secret = e.call(&dana, "open_work", &json!({ "object": "Order/O2", "title": "Chase Bolt", "owner_kind": "team", "owner": "buyers" }))["work"].as_i64().unwrap();
    let written = e.call(&dana, "open_work", &json!({ "object": "Order/O1", "title": "Dana's private thought", "owner_kind": "team", "owner": "buyers" }))["work"].as_i64().unwrap();
    let proposed = e.call(&dana, "run_action", &json!({ "object": "Order/O1", "action": "note_it", "params": { "note": "Looked at." }, "reason": "Checked it.", "key": "k1" }));
    assert_eq!(proposed["state"], "waiting", "{proposed}");
    let report = slack::run_once(&mut e);
    assert_eq!(report["sent"], 2, "{report}");

    let to_erin: Vec<String> = f.posts_to("UERIN").iter().map(text_of).collect();
    let to_dana: Vec<String> = f.posts_to("UDANA").iter().map(text_of).collect();
    // Dana made both pieces of work, so she isn't told about them, and she can't approve her own proposal.
    assert!(to_dana.is_empty(), "{to_dana:?}");
    // Erin hears of the work she can see and the approval she may give, and nothing about Bolt's order.
    assert_eq!(to_erin.len(), 2, "{to_erin:?}");
    let all = to_erin.join("\n");
    assert!(!all.contains("PO-222") && !all.contains("Bolt") && !all.contains(&format!("\"value\":\"{secret}\"")), "{all}");
    assert!(!all.contains("private thought"), "a title is only shown as written to those cleared as its writer: {all}");
    let work = to_erin.iter().find(|t| t.contains("New work for your team")).unwrap();
    assert!(work.contains("(withheld) on <https://sepia.example.com/explore/Order/O1|PO-111>"), "{work}");
    assert!(work.contains(&format!("\"value\":\"{written}\"")) && work.contains("\"action_id\":\"take\""), "{work}");
    let approval = to_erin.iter().find(|t| t.contains("Waiting for your decision")).unwrap();
    assert!(approval.contains("note it") && approval.contains("PO-111") && !approval.contains("500"), "{approval}");
    // Approving from Slack is off, so the button opens Sepia instead.
    assert!(!approval.contains("\"action_id\":\"approve\"") && approval.contains("Decide in Sepia"), "{approval}");

    // Text from the data can't become a mention or a link.
    let sneaky = e.call(&erin, "open_work", &json!({ "object": "Order/O4", "title": "<!channel> see <https://evil.example|here>", "owner_kind": "person", "owner": "dana" }));
    assert!(sneaky.get("error").is_none(), "{sneaky}");
    slack::run_once(&mut e);
    let to_dana: Vec<String> = f.posts_to("UDANA").iter().map(text_of).collect();
    assert_eq!(to_dana.len(), 1, "{to_dana:?}");
    assert!(to_dana[0].contains("&lt;!channel&gt;") && !to_dana[0].contains("<!channel>") && !to_dana[0].contains("<https://evil"), "{}", to_dana[0]);

    // Someone whose clearance drops before a message goes out doesn't get it.
    e.call(&erin, "open_work", &json!({ "object": "Order/O4", "title": "Look again", "owner_kind": "person", "owner": "dana" }));
    f.client().batch_execute("UPDATE sepia.actors SET level = 'public' WHERE id = 'dana'").unwrap();
    let before = f.posts().len();
    slack::run_once(&mut e);
    assert_eq!(f.posts().len(), before, "she can't read Order/O4 any more");
}

// Buttons

#[test]
fn buttons_take_work_and_mark_it_waiting_as_the_linked_person() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.buyers(&mut e);
    let item = e.call(&dana, "open_work", &json!({ "object": "Order/O1", "title": "Chase it", "owner_kind": "team", "owner": "buyers" }))["work"].as_i64().unwrap();
    let secret = e.call(&dana, "open_work", &json!({ "object": "Order/O2", "title": "Chase Bolt", "owner_kind": "team", "owner": "buyers" }))["work"].as_i64().unwrap();

    let (status, _) = f.send("interactivity", press("UERIN", "take", item, None), json!({}));
    assert_eq!(status, 200);
    assert_eq!(work_state(&f, item), ("in_progress".to_string(), Some("erin".to_string())));
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'erin' AND tool = 'hand_over' AND through = 'slack' AND outcome = 'ok'"), 1, "it's on the record as hers, from Slack");
    let posts = f.wait_for_posts(1);
    assert_eq!(posts[0]["method"], "chat.update");
    assert_eq!((posts[0]["body"]["channel"].clone(), posts[0]["body"]["ts"].clone()), (json!("D1"), json!("1000.000100")));
    assert!(text_of(&posts[0]).contains("You took it"), "{}", posts[0]);

    f.send("interactivity", press("UERIN", "waiting", item, None), json!({}));
    assert_eq!(work_state(&f, item).0, "waiting");

    // Work she can't read is out of reach, and saying so names nothing.
    f.send("interactivity", press("UERIN", "take", secret, None), json!({}));
    assert_eq!(work_state(&f, secret), ("open".to_string(), Some("buyers".to_string())));
    let posts = f.wait_for_posts(3);
    let last = text_of(posts.last().unwrap());
    assert!(last.contains("That didn't happen") && !last.contains("PO-222") && !last.contains("Bolt"), "{last}");
}

#[test]
fn approving_from_slack_works_only_when_turned_on_and_never_for_ones_own() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.buyers(&mut e);
    let proposed = e.call(&dana, "run_action", &json!({ "object": "Order/O1", "action": "note_it", "params": { "note": "Looked at." }, "reason": "Checked it.", "key": "k1" }));
    let run = proposed["run"].as_i64().unwrap();
    let state = |f: &Fixture| f.one(&format!("SELECT state FROM sepia.runs WHERE id = {run}")).unwrap();

    // Off, which it is unless the firm turns it on: pressing approve decides nothing.
    let (status, _) = f.send("interactivity", press("UERIN", "approve", run, None), json!({}));
    assert_eq!(status, 200);
    assert_eq!(state(&f), "waiting");
    assert_eq!(f.count("SELECT count(*) FROM sepia.approvals"), 0);
    let posts = f.wait_for_posts(1);
    assert!(text_of(&posts[0]).contains("Deciding from Slack is turned off"), "{}", posts[0]);
    assert!(!text_of(&posts[0]).contains("\"action_id\":\"approve\""), "{}", posts[0]);

    f.set(&mut e, json!({ "approve_from_slack": true }));
    // Nobody approves their own proposal, from Slack or anywhere.
    f.send("interactivity", press("UDANA", "approve", run, None), json!({}));
    assert_eq!(state(&f), "waiting");
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'dana' AND tool = 'decide' AND through = 'slack' AND outcome = 'refused'"), 1);
    let posts = f.wait_for_posts(2);
    assert!(text_of(&posts[1]).contains("someone else has to decide"), "{}", posts[1]);

    // Erin can, and her note goes with it.
    f.send("interactivity", press("UERIN", "approve", run, Some("Fine by me.")), json!({}));
    assert_eq!(state(&f), "done");
    assert_eq!(f.one("SELECT person_id || ': ' || note FROM sepia.approvals").as_deref(), Some("erin: Fine by me."));
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'erin' AND tool = 'decide' AND through = 'slack' AND outcome = 'ok' AND via IS NULL"), 1);
    assert_eq!(f.one("SELECT note FROM objects.\"Order\" WHERE _id = 'O1'").as_deref(), Some("Looked at."));

    // With it on, a new approval comes with its buttons and a place for a note.
    slack::run_once(&mut e);
    e.call(&dana, "run_action", &json!({ "object": "Order/O4", "action": "note_it", "params": { "note": "Seen." }, "reason": "Checked.", "key": "k2" }));
    slack::run_once(&mut e);
    let to_erin = f.posts_to("UERIN");
    let approval = text_of(to_erin.last().unwrap());
    assert!(approval.contains("\"action_id\":\"approve\"") && approval.contains("\"action_id\":\"decline\"") && approval.contains("\"action_id\":\"note\""), "{approval}");
}

// Sending once

#[test]
fn a_retried_send_posts_once() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (_, erin) = f.buyers(&mut e);
    slack::run_once(&mut e);
    e.call(&erin, "open_work", &json!({ "object": "Order/O1", "title": "First", "owner_kind": "person", "owner": "dana" }));
    // The same notice found in two rounds is posted once.
    slack::run_once(&mut e);
    slack::run_once(&mut e);
    assert_eq!(f.posts().len(), 1);

    // Slack posts it, but its answer never comes back: it's never posted again.
    f.fail_next(json!([{ "drop": true }]));
    e.call(&erin, "open_work", &json!({ "object": "Order/O4", "title": "Second", "owner_kind": "person", "owner": "dana" }));
    slack::run_once(&mut e);
    slack::deliver(&mut e);
    slack::run_once(&mut e);
    assert_eq!(f.posts().len(), 2, "posted once, although Sepia couldn't tell");
    assert_eq!(f.count("SELECT count(*) FROM sepia.channel_messages WHERE state = 'unknown'"), 1);

    // Asked to slow down, it isn't posted, so it's tried again, and posted once.
    f.fail_next(json!([{ "status": 429, "retry_after": 0 }]));
    e.call(&erin, "open_work", &json!({ "object": "Order/O1", "title": "Third", "owner_kind": "person", "owner": "dana" }));
    slack::run_once(&mut e);
    let posts = f.posts();
    assert_eq!(posts.len(), 3);
    assert!(text_of(&posts[2]).contains("Third"));
    assert_eq!(f.one("SELECT state || ' ' || attempts FROM sepia.channel_messages WHERE body::text LIKE '%Third%'").as_deref(), Some("sent 2"));

    // Refused outright, it isn't tried again.
    f.fail_next(json!([{ "error": "channel_not_found" }]));
    e.call(&erin, "open_work", &json!({ "object": "Order/O1", "title": "Fourth", "owner_kind": "person", "owner": "dana" }));
    slack::run_once(&mut e);
    slack::run_once(&mut e);
    assert_eq!(f.posts().len(), 3);
    assert_eq!(f.one("SELECT state FROM sepia.channel_messages WHERE body::text LIKE '%Fourth%'").as_deref(), Some("failed"));

    // Every post carries its key, so Slack's side can be checked.
    assert!(f.posts()[0]["body"]["metadata"]["event_payload"]["key"].as_str().unwrap().starts_with("assigned-"));
}

// Asking

#[test]
fn ask_answers_at_the_askers_clearance() {
    let f = Fixture::new();
    let mut e = f.engine();
    f.buyers(&mut e);
    let open_orders = json!([
        { "calls": [{ "name": "query", "args": { "type": "Order", "filter": "status == 'open'", "sort": "number" } }] },
        { "calls": [{ "name": "give_answer", "args": { "text": "The open orders are [[1]] and [[2]].", "facts": [
            { "id": 1, "call": "c1", "path": "/records/0/title" }, { "id": 2, "call": "c1", "path": "/records/1/title" },
        ] } }] },
    ]);
    f.script(open_orders.clone());
    // Slack gets its answer at once, and the copilot's comes when it's ready.
    let (status, body) = f.send("commands", command("UERIN", "Which orders are open?"), json!({}));
    assert_eq!(status, 200);
    assert!(body.contains("The answer will come to you"), "{body}");
    let posts = f.wait_for_posts(1);
    assert_eq!(posts.len(), 1, "{posts:?}");
    let answer = text_of(&posts[0]);
    assert_eq!(posts[0]["body"]["channel"], "UERIN", "only to the asker");
    assert!(answer.contains("The open orders are PO-111 and PO-444."), "{answer}");
    assert!(answer.contains("<https://sepia.example.com/explore/Order/O1|Order/O1>") && answer.contains("<https://sepia.example.com/explore/Order/O4|Order/O4>"), "citations link into Sepia: {answer}");
    assert!(answer.contains("https://sepia.example.com/copilot/"), "{answer}");
    assert!(!answer.contains("PO-222") && !f.sent_to_model().contains("PO-222"), "Erin's question ran at her clearance");
    assert_eq!(f.one("SELECT level_cap::text FROM sepia.sessions WHERE actor_id = 'erin'").as_deref(), Some("1"));
    assert!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'erin' AND tool = 'query' AND through = 'slack' AND via LIKE 'session:%'") == 1);

    // The same question from Dana, in a direct message, sees her order with Bolt. Slack sending the event again
    // doesn't ask twice.
    f.script(open_orders);
    let event = json!({ "type": "event_callback", "team_id": "T1", "event_id": "Ev42", "event": { "type": "message", "channel_type": "im", "user": "UDANA", "text": "Which orders are open?" } });
    f.send("events", event.clone(), json!({}));
    f.send("events", event, json!({}));
    let posts = f.wait_for_posts(2);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(f.posts().len(), 2, "{posts:?}");
    let answer = text_of(&posts[1]);
    assert_eq!(posts[1]["body"]["channel"], "UDANA");
    assert!(answer.contains("The open orders are PO-111 and PO-222."), "{answer}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.sessions WHERE actor_id = 'dana'"), 1);

    // A mention in a channel is answered by direct message, never in the channel.
    let mention = json!({ "type": "event_callback", "team_id": "T1", "event_id": "Ev43", "event": { "type": "app_mention", "channel": "CGENERAL", "user": "UERIN", "text": "<@USEPIA> anything?" } });
    f.script(json!([{ "calls": [{ "name": "give_answer", "args": { "text": "Nothing needs you.", "facts": [] } }] }]));
    f.send("events", mention, json!({}));
    let posts = f.wait_for_posts(3);
    assert_eq!(posts[2]["body"]["channel"], "UERIN");
    assert!(posts.iter().all(|p| p["body"]["channel"] != "CGENERAL"));
}

// Ceilings, shared channels, the queue and the decision view

/// A press on a message Sepia posted into `channel`, at `ts`.
fn press_in(user: &str, action: &str, value: &str, channel: &str, ts: &str) -> Value {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    json!({
        "type": "block_actions", "team": { "id": "T1" }, "user": { "id": user }, "trigger_id": format!("trigger-{n}"),
        "container": { "type": "message", "channel_id": channel, "message_ts": ts },
        "actions": [{ "action_id": action, "value": value, "action_ts": format!("{n}.5") }],
    })
}

/// The proposal of a note on an order, by someone who may run it.
fn propose_note(e: &mut Engine<'_>, by: &Actor, object: &str, key: &str) -> i64 {
    let ran = e.call(by, "run_action", &json!({ "object": object, "action": "note_it", "params": { "note": "Looked at." }, "reason": "Checked it.", "key": key }));
    assert_eq!(ran["state"], "waiting", "{ran}");
    ran["run"].as_i64().unwrap()
}

fn run_state(f: &Fixture, run: i64) -> String {
    f.one(&format!("SELECT state FROM sepia.runs WHERE id = {run}")).unwrap()
}

#[test]
fn guard_nothing_above_the_workspace_ceiling_is_posted_even_to_someone_cleared_for_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.buyers(&mut e);
    let boss = f.boss(&mut e);
    // Slack may be shown what's internal to procurement, and no more. Dana is cleared for confidential, and finance.
    f.set(&mut e, json!({ "ceiling": { "level": "internal", "compartments": ["procurement"] }, "approve_from_slack": true }));
    // A channel's ceiling can't be above it.
    let refused = slack::change(&mut e, &boss, &json!({ "do": "set_channel", "channel": { "id": "CBUYERS", "ceiling": { "level": "confidential", "compartments": ["procurement"] } } }));
    assert!(refused["message"].as_str().unwrap_or_default().contains("can't be above the workspace's"), "{refused}");
    // Nor can Slack be set up without one.
    f.client().batch_execute("UPDATE sepia.settings SET value = value - 'ceiling' WHERE key = 'slack'").unwrap();
    let refused = slack::change(&mut e, &boss, &json!({ "do": "set_config", "slack": { "approve_from_slack": true } }));
    assert!(refused["message"].as_str().unwrap_or_default().contains("Give the workspace a `ceiling`"), "{refused}");
    f.set(&mut e, json!({ "ceiling": { "level": "internal", "compartments": ["procurement"] } }));
    slack::run_once(&mut e);

    // Work and a decision on Bolt's order, which is confidential, and on Acme's, which isn't.
    e.call(&boss, "open_work", &json!({ "object": "Order/O2", "title": "Chase Bolt", "owner_kind": "person", "owner": "dana" }));
    e.call(&boss, "open_work", &json!({ "object": "Order/O1", "title": "Chase Acme", "owner_kind": "person", "owner": "dana" }));
    let bolt = propose_note(&mut e, &boss, "Order/O2", "b1");
    let acme = propose_note(&mut e, &boss, "Order/O1", "a1");
    // In Sepia she reads both, with Acme's value.
    assert!(e.call(&dana, "decision", &json!({ "id": bolt })).get("error").is_none());
    assert!(e.call(&dana, "decision", &json!({ "id": acme })).to_string().contains("500"));

    slack::run_once(&mut e);
    let to_dana: Vec<String> = f.posts_to("UDANA").iter().map(text_of).collect();
    assert_eq!(to_dana.len(), 2, "only the work and the decision on Acme's order: {to_dana:?}");
    let all = to_dana.join("\n");
    assert!(!all.contains("PO-222") && !all.contains("Bolt") && !all.contains("500"), "{all}");
    let decision = to_dana.iter().find(|t| t.contains("Waiting for your decision")).unwrap();
    assert!(decision.contains("PO-111") && decision.contains("note: nothing → Looked at."), "{decision}");
    assert_eq!(
        f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'dana' AND through = 'slack' AND (level > 1 OR 'finance' = ANY(compartments))"),
        0,
        "every read for her Slack ran at the ceiling"
    );

    // Her queue, asked for in Slack, holds only what's under the ceiling.
    let before = f.posts().len();
    let (_, body) = f.send("commands", command("UDANA", "queue"), json!({}));
    assert!(body.contains("direct message"), "{body}");
    let queue = text_of(f.wait_for_posts(before + 1).last().unwrap());
    assert!(queue.contains("PO-111") && queue.contains(&format!("\"value\":\"{acme}\"")), "{queue}");
    assert!(!queue.contains("PO-222") && !queue.contains(&format!("\"value\":\"{bolt}\"")), "{queue}");

    // A press for Bolt's decision, which was never posted, decides nothing, and says nothing about it.
    let before = f.posts().len();
    f.send("interactivity", press("UDANA", "approve", bolt, None), json!({}));
    assert_eq!(run_state(&f, bolt), "waiting");
    let posts = f.wait_for_posts(before + 1);
    let said = text_of(posts.last().unwrap());
    assert!(said.contains("That didn't happen") && !said.contains("PO-222"), "{said}");
    // Opening it is the same.
    f.send("interactivity", press_in("UDANA", "open_decision", &bolt.to_string(), "D1", "1000.000100"), json!({}));
    let posts = f.wait_for_posts(before + 2);
    let said = text_of(posts.last().unwrap());
    assert!(said.contains("isn't there for you any more") && !said.contains("PO-222"), "{said}");

    // The copilot answers her at the ceiling too, and its model is never sent Bolt's order.
    f.script(json!([
        { "calls": [{ "name": "query", "args": { "type": "Order", "filter": "status == 'open'", "sort": "number" } }] },
        { "calls": [{ "name": "give_answer", "args": { "text": "The open orders are [[1]] and [[2]].", "facts": [
            { "id": 1, "call": "c1", "path": "/records/0/title" }, { "id": 2, "call": "c1", "path": "/records/1/title" },
        ] } }] },
    ]));
    let before = f.posts().len();
    f.send("commands", command("UDANA", "Which orders are open?"), json!({}));
    let answer = text_of(f.wait_for_posts(before + 1).last().unwrap());
    assert!(answer.contains("The open orders are PO-111 and PO-444."), "{answer}");
    assert!(answer.contains("Slack may only be shown part of what you can read"), "{answer}");
    assert!(!f.sent_to_model().contains("PO-222"));
    assert_eq!(f.one("SELECT level_cap::text FROM sepia.sessions WHERE actor_id = 'dana'").as_deref(), Some("1"));

    // A message already waiting to go is checked against the ceiling as it is when it goes.
    f.fail_next(json!([{ "status": 429, "retry_after": 600 }]));
    e.call(&boss, "open_work", &json!({ "object": "Order/O4", "title": "Look again", "owner_kind": "person", "owner": "dana" }));
    slack::run_once(&mut e);
    assert_eq!(f.count("SELECT count(*) FROM sepia.channel_messages WHERE state = 'waiting'"), 1);
    f.set(&mut e, json!({ "ceiling": { "level": "public", "compartments": [] } }));
    f.client().batch_execute("UPDATE sepia.channel_messages SET next_attempt = now() WHERE state = 'waiting'").unwrap();
    let before = f.posts().len();
    slack::deliver(&mut e);
    assert_eq!(f.posts().len(), before, "not posted");
    assert_eq!(f.count("SELECT count(*) FROM sepia.channel_messages WHERE state = 'dropped' AND problem LIKE '%may no longer read it here%'"), 1);
}

#[test]
fn guard_a_shared_channel_is_shown_only_what_its_ceiling_covers() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.buyers(&mut e);
    let boss = f.boss(&mut e);
    f.link(&mut e, "boss", "UBOSS");
    f.set(&mut e, json!({ "approve_from_slack": true }));
    let channel = json!({ "id": "CBUYERS", "name": "#buyers", "ceiling": { "level": "internal", "compartments": ["procurement"] }, "team": "buyers", "decisions": true });
    // Only someone who may manage sets one up.
    assert_eq!(slack::change(&mut e, &dana, &json!({ "do": "set_channel", "channel": channel }))["error"], "not_a_manager");
    let set = slack::change(&mut e, &boss, &json!({ "do": "set_channel", "channel": channel }));
    assert!(set.get("error").is_none(), "{set}");
    assert_eq!(slack::read(&mut e, &boss)["channels"][0]["ceiling"]["level"], "internal");
    slack::run_once(&mut e);

    e.call(&boss, "open_work", &json!({ "object": "Order/O2", "title": "Chase Bolt", "owner_kind": "team", "owner": "buyers" }));
    let work = e.call(&boss, "open_work", &json!({ "object": "Order/O1", "title": "Chase Acme", "owner_kind": "team", "owner": "buyers" }))["work"].as_i64().unwrap();
    let bolt = propose_note(&mut e, &boss, "Order/O2", "b1");
    let acme = propose_note(&mut e, &boss, "Order/O1", "a1");
    slack::run_once(&mut e);

    // The channel hears of Acme's work and decision, read as the channel, so without its value. Not of Bolt's, though
    // Dana, who is in it, is cleared for that.
    let in_channel: Vec<Value> = f.posts().into_iter().filter(|p| p["body"]["channel"] == "CBUYERS").collect();
    let texts: Vec<String> = in_channel.iter().map(text_of).collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    let all = texts.join("\n");
    assert!(!all.contains("PO-222") && !all.contains("Bolt") && !all.contains("500"), "{all}");
    assert!(all.contains("New work for the team buyers") && all.contains("Waiting for a decision"), "{all}");
    assert!(all.contains("\"action_id\":\"approve\""), "anyone there may press, and is checked as themselves: {all}");
    let to_dana = f.posts_to("UDANA").iter().map(text_of).collect::<Vec<_>>().join("\n");
    assert!(to_dana.contains("PO-222") && to_dana.contains("500"), "she hears of it herself: {to_dana}");
    assert!(
        f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'slack:CBUYERS' AND through = 'slack' AND level = 1 AND compartments = '{procurement}'") > 0,
        "the channel reads as itself, on the record"
    );
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'slack:CBUYERS' AND outcome = 'ok' AND tool IN ('decide', 'hand_over', 'update_work')"), 0);
    let decision_ts = in_channel.iter().find(|p| text_of(p).contains("Waiting for a decision")).unwrap()["ts"].as_str().unwrap().to_string();
    let work_ts = in_channel.iter().find(|p| text_of(p).contains("New work")).unwrap()["ts"].as_str().unwrap().to_string();

    // Whoever proposed it can't approve it from the channel either, and is told so alone.
    let before = f.posts().len();
    f.send("interactivity", press_in("UBOSS", "approve", &acme.to_string(), "CBUYERS", &decision_ts), json!({}));
    assert_eq!(run_state(&f, acme), "waiting");
    f.wait_for_posts(before + 1);
    std::thread::sleep(Duration::from_millis(300));
    let after = f.posts()[before..].to_vec();
    let told = after.iter().find(|p| p["body"]["channel"] == "UBOSS").unwrap_or_else(|| panic!("{after:?}"));
    assert!(text_of(told).contains("someone else has to decide"), "{told}");
    assert!(after.iter().filter(|p| p["body"]["channel"] == "CBUYERS").all(|p| !text_of(p).contains("someone else")), "the channel isn't told: {after:?}");

    // Dana approves it there. The channel's message is shown again as the channel reads it, never as her, and what
    // came of it is hers alone.
    let before = f.posts().len();
    f.send("interactivity", press_in("UDANA", "approve", &acme.to_string(), "CBUYERS", &decision_ts), json!({}));
    assert_eq!(f.count(&format!("SELECT count(*) FROM sepia.approvals WHERE run_id = {acme} AND person_id = 'dana'")), 1);
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'dana' AND tool = 'decide' AND through = 'slack' AND outcome = 'ok'"), 1);
    f.wait_for_posts(before + 2);
    let after = f.posts()[before..].to_vec();
    let update = after.iter().find(|p| p["method"] == "chat.update" && p["body"]["channel"] == "CBUYERS").unwrap_or_else(|| panic!("{after:?}"));
    assert_eq!(update["body"]["ts"], json!(decision_ts));
    assert!(!text_of(update).contains("500") && !text_of(update).contains("You approved"), "{update}");
    assert!(after.iter().any(|p| p["body"]["channel"] == "UDANA" && text_of(p).contains("You approved it.")), "{after:?}");

    // Erin presses approve on Bolt's, which she can't read and the channel was never shown: nothing is decided, the
    // channel isn't touched, and she's told nothing about it.
    let before = f.posts().len();
    f.send("interactivity", press_in("UERIN", "approve", &bolt.to_string(), "CBUYERS", &decision_ts), json!({}));
    assert_eq!(run_state(&f, bolt), "waiting");
    f.wait_for_posts(before + 1);
    std::thread::sleep(Duration::from_millis(300));
    let after = f.posts()[before..].to_vec();
    assert!(after.iter().all(|p| p["body"]["channel"] == "UERIN"), "{after:?}");
    assert!(text_of(&after[0]).contains("That didn't happen") && !text_of(&after[0]).contains("PO-222"), "{after:?}");

    // Erin takes the team's work from the channel, as herself.
    f.send("interactivity", press_in("UERIN", "take", &work.to_string(), "CBUYERS", &work_ts), json!({}));
    assert_eq!(work_state(&f, work), ("in_progress".to_string(), Some("erin".to_string())));

    // Someone who isn't linked gets nothing but how to link, and the channel isn't touched.
    std::thread::sleep(Duration::from_millis(300));
    let before = f.posts().len();
    f.send("interactivity", press_in("USTRANGER", "take", &work.to_string(), "CBUYERS", &work_ts), json!({}));
    f.wait_for_posts(before + 1);
    std::thread::sleep(Duration::from_millis(300));
    let after = f.posts()[before..].to_vec();
    assert!(after.len() == 1 && after[0]["body"]["channel"] == "USTRANGER" && text_of(&after[0]).contains("isn't linked to Sepia"), "{after:?}");

    // A channel taken out stops what's queued for it.
    f.fail_next(json!([{ "status": 429, "retry_after": 600 }]));
    f.client().batch_execute("DELETE FROM sepia.channel_links WHERE provider = 'slack' AND confirmed AND person IN ('dana', 'erin')").unwrap();
    e.call(&boss, "open_work", &json!({ "object": "Order/O4", "title": "Look again", "owner_kind": "team", "owner": "buyers" }));
    slack::run_once(&mut e);
    assert_eq!(f.count("SELECT count(*) FROM sepia.channel_messages WHERE state = 'waiting' AND channel = 'CBUYERS'"), 1);
    slack::change(&mut e, &boss, &json!({ "do": "remove_channel", "id": "CBUYERS" }));
    f.client().batch_execute("UPDATE sepia.channel_messages SET next_attempt = now() WHERE state = 'waiting'").unwrap();
    slack::deliver(&mut e);
    assert_eq!(f.count("SELECT count(*) FROM sepia.channel_messages WHERE state = 'dropped' AND channel = 'CBUYERS'"), 1);
}

/// A number an agent cites, as the reasoning loop keeps it.
fn fact(id: i64, object: &str, field: &str, value: Value, shown: &str) -> Value {
    json!({ "id": id, "value": value, "shown": shown, "source": { "call": format!("c{id}"), "tool": "read", "args": { "object": object }, "path": "/values/values/0/value", "objects": [object], "part": format!("{object}#values.{field}") } })
}

#[test]
fn a_decision_opens_in_slack_with_its_before_and_after_and_its_cited_why() {
    let f = Fixture::new();
    let mut e = f.engine();
    f.buyers(&mut e);
    let boss = f.boss(&mut e);
    let token = actors::add(&mut f.client(), &f.compiled.ontology, "scout", "agent", "internal", &["procurement".to_string()], None).unwrap();
    let mut scout = e.authenticate(&token).unwrap();
    // Through a reasoning loop's session, which is how its evidence counts as Sepia's own reading.
    scout.via = Some("session:scout".to_string());
    f.set(&mut e, json!({ "approve_from_slack": true }));
    slack::run_once(&mut e);
    let propose = |e: &mut Engine<'_>, object: &str, reason: &str, facts: Value, read: &str, key: &str| -> i64 {
        let evidence = json!({ "facts": facts, "parts_read": [format!("{read}#values")], "read_at": { read: "2026-11-20 08:12:00+00" } });
        let ran = e.call(&scout, "run_action", &json!({ "object": object, "action": "note_it", "params": { "note": "Looked at." }, "reason": reason, "key": key, "evidence": evidence }));
        assert_eq!(ran["state"], "waiting", "{ran}");
        ran["run"].as_i64().unwrap()
    };
    let cited = propose(&mut e, "Order/O1", "PO-111 is open and nobody has looked at it.", json!([fact(1, "Order/O1", "status", json!("open"), "open")]), "Order/O1", "c1");
    // A number from a record Erin can't read is withheld, and so is the reason that holds it.
    let hidden = propose(&mut e, "Order/O4", "Like PO-222, which is open too.", json!([fact(1, "Order/O2", "number", json!("PO-222"), "PO-222")]), "Order/O2", "c2");
    slack::run_once(&mut e);

    let to_erin: Vec<String> = f.posts_to("UERIN").iter().map(text_of).collect();
    assert_eq!(to_erin.len(), 2, "{to_erin:?}");
    let first = to_erin.iter().find(|t| t.contains(&format!("run-{cited}"))).unwrap();
    // What it is, what changes before and after, and why, with each number and where it was read.
    assert!(first.contains("Waiting for your decision:*") && first.contains("note it on <https://sepia.example.com/explore/Order/O1|PO-111>"), "{first}");
    assert!(first.contains("Note something about this order."), "{first}");
    assert!(first.contains("*What changes*") && first.contains("• note: nothing → Looked at."), "{first}");
    assert!(first.contains("> PO-111 is open and nobody has looked at it."), "{first}");
    assert!(first.contains("[1] open, the status of <https://sepia.example.com/explore/Order/O1|PO-111>"), "{first}");
    assert!(first.contains("Read <https://sepia.example.com/explore/Order/O1|PO-111> (values) at 2026-11-20 08:12"), "{first}");
    assert!(first.contains("It can't be undone") && first.contains("Approvals: 0 of"), "{first}");
    assert!(first.contains("\"action_id\":\"approve\"") && first.contains("\"action_id\":\"note\"") && first.contains("https://sepia.example.com/explore/Decision/"), "{first}");
    let second = to_erin.iter().find(|t| t.contains(&format!("run-{hidden}"))).unwrap();
    assert!(second.contains("[1] (withheld)") && second.contains("> (withheld)") && !second.contains("PO-222"), "{second}");

    // Three more alike, and one on Bolt's order she can't read. Her queue offers them as one batch.
    f.client()
        .batch_execute(
            "INSERT INTO objects.\"Order\" (_id, _level, _first_sync, _last_change, number, status, value__amount, value__currency) VALUES
                ('O5', 1, 1, 1, 'PO-555', 'open', 50, 'USD'), ('O6', 1, 1, 1, 'PO-666', 'open', 60, 'USD'), ('O7', 1, 1, 1, 'PO-777', 'open', 70, 'USD');
             INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
                ('Order', 'supplier', 'O5', 'Supplier', 'S1'), ('Order', 'supplier', 'O6', 'Supplier', 'S1'), ('Order', 'supplier', 'O7', 'Supplier', 'S1');",
        )
        .unwrap();
    let mut others = Vec::new();
    for (object, key) in [("Order/O5", "b1"), ("Order/O6", "b2"), ("Order/O7", "b3")] {
        others.push(propose(&mut e, object, "Checked it.", json!([]), object, key));
    }
    let bolt = propose_note(&mut e, &boss, "Order/O2", "bolt");
    let before = f.posts().len();
    f.send("commands", command("UERIN", "queue"), json!({}));
    let queue = text_of(f.wait_for_posts(before + 1).last().unwrap());
    assert!(queue.contains("5 alike") && queue.contains("\"action_id\":\"open_batch\"") && queue.contains("batch:Order.note_it"), "{queue}");
    assert!(!queue.contains("PO-222") && !queue.contains(&format!("\"value\":\"{bolt}\"")), "{queue}");

    // Opened, the batch names the few to check first, and approving it decides each on its own, as Erin.
    f.send("interactivity", press_in("UERIN", "open_batch", "batch:Order.note_it", "D1", "1000.000100"), json!({}));
    let batch = text_of(f.wait_for_posts(before + 2).last().unwrap());
    assert!(batch.contains("5 alike decisions") && batch.contains("Approve all 5") && batch.contains("Check these first"), "{batch}");
    // The button says which it covers, by the newest of them. One that comes in before she presses it isn't approved
    // with them, and she's told. A button from before they said that covers none.
    let covers = format!("{}:batch:Order.note_it", others.iter().max().unwrap());
    assert!(batch.contains(&format!("\"value\":\"{covers}\"")), "{batch}");
    f.client()
        .batch_execute(
            "INSERT INTO objects.\"Order\" (_id, _level, _first_sync, _last_change, number, status, value__amount, value__currency) VALUES ('O8', 1, 1, 1, 'PO-888', 'open', 80, 'USD');
             INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ('Order', 'supplier', 'O8', 'Supplier', 'S1');",
        )
        .unwrap();
    let later = propose(&mut e, "Order/O8", "Checked it.", json!([]), "Order/O8", "b4");
    f.send("interactivity", press_in("UERIN", "approve_batch", "batch:Order.note_it", "D1", "1000.000100"), json!({}));
    let none = f.wait_for_posts(before + 3).last().cloned().unwrap();
    assert!(text_of(&none).contains("Nothing was decided"), "{none}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.approvals WHERE person_id = 'erin'"), 0);
    f.send("interactivity", press_in("UERIN", "approve_batch", &covers, "D1", "1000.000200"), json!({}));
    let done = f.wait_for_posts(before + 4).last().cloned().unwrap();
    assert_eq!(done["method"], "chat.update");
    assert!(text_of(&done).contains("You approved 5, each on its own. 1 more came in after this message"), "{done}");
    assert_eq!(f.count(&format!("SELECT count(*) FROM sepia.approvals WHERE run_id = {later}")), 0);
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'erin' AND tool = 'decide' AND through = 'slack' AND outcome = 'ok' AND args ? 'batch'"), 5);
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'erin' AND tool = 'decide_batch' AND through = 'slack'"), 1);
    for run in [cited, hidden].into_iter().chain(others) {
        assert_eq!(f.count(&format!("SELECT count(*) FROM sepia.approvals WHERE run_id = {run} AND person_id = 'erin'")), 1);
    }
    assert_eq!(run_state(&f, bolt), "waiting", "what she can't read isn't in her batch");
}

// Which variables Slack may read as a key, where a key may go, and replays

#[test]
fn guard_slack_reads_only_key_variables_and_sends_only_to_slack() {
    let f = Fixture::new();
    let mut e = f.engine();
    let boss = f.boss(&mut e);
    let (dana, _) = f.buyers(&mut e);
    unsafe { std::env::set_var("SEPIA_SOURCE_X_DSN", "postgres://source-login@db/x") };
    let set = |e: &mut Engine<'_>, slack: Value| slack::change(e, &boss, &json!({ "do": "set_config", "slack": slack }));

    // The store's login, a source's, or any variable not named SEPIA_KEY_*, can't be named as the token or secret.
    for (field, name) in [("bot_token_env", "SEPIA_STORE"), ("bot_token_env", "SEPIA_SOURCE_X_DSN"), ("signing_secret_env", "LANG"), ("signing_secret_env", "SEPIA_SOURCE_X_DSN")] {
        let refused = set(&mut e, json!({ field: name }));
        assert!(refused["message"].as_str().unwrap_or_default().contains("SEPIA_KEY_"), "{field} {name}: {refused}");
    }
    // The API is Slack's own host, exactly. A local fake is allowed here only because the tests set
    // SEPIA_ALLOW_LOCAL_SERVICES=1; without it, `sepia_gateway::hosts` refuses one too.
    for url in ["https://evil.example/api", "https://slack.com.evil.example/api", "https://slack.com@evil.example/api", "http://slack.com/api", "http://localhost.evil.example/api"] {
        let refused = set(&mut e, json!({ "api_url": url }));
        assert_eq!(refused["error"], "refused", "{url}: {refused}");
    }
    let refused = set(&mut e, json!({ "app_url": "http://localhost.evil.example" }));
    assert_eq!(refused["error"], "refused", "{refused}");
    assert!(sepia_gateway::hosts::allowed("https://slack.com/api", slack::HOSTS));
    assert!(!sepia_gateway::hosts::allowed_with(&format!("http://127.0.0.1:{}/api", f.slack_port), slack::HOSTS, false), "a local fake needs the operator's say-so");

    // Settings saved before the rule, naming the store's login as the token, send nothing: no post, and the token reads
    // as unset.
    let opened = e.call(&dana, "open_work", &json!({ "object": "Order/O1", "title": "Chase it", "owner_kind": "person", "owner": "erin" }));
    assert!(opened.get("error").is_none(), "{opened}");
    slack::run_once(&mut e);
    let api = format!("http://127.0.0.1:{}/api", f.slack_port);
    let stored_before = |c: &mut Client, token: &str, secret: &str, api: &str| {
        c.execute(
            "UPDATE sepia.settings SET value = value || jsonb_build_object('bot_token_env', $1::text, 'signing_secret_env', $2::text, 'api_url', $3::text) WHERE key = 'slack'",
            &[&token, &secret, &api],
        )
        .unwrap();
    };
    stored_before(&mut f.client(), "SEPIA_STORE", "SEPIA_KEY_SLACK_TEST_SIGNING_SECRET", &api);
    e.call(&dana, "open_work", &json!({ "object": "Order/O4", "title": "Second", "owner_kind": "person", "owner": "erin" }));
    assert_eq!(slack::run_once(&mut e)["slack"], "no_token");
    assert_eq!(slack::deliver(&mut e), 0);
    assert!(f.posts().is_empty(), "{:?}", f.posts());
    assert_eq!(slack::read(&mut e, &boss)["setup"]["token_is_set"], false);
    // The same with a source's login, and with a token rightly named but an API off Slack's host.
    stored_before(&mut f.client(), "SEPIA_SOURCE_X_DSN", "SEPIA_KEY_SLACK_TEST_SIGNING_SECRET", &api);
    assert_eq!(slack::run_once(&mut e)["slack"], "no_token");
    stored_before(&mut f.client(), "SEPIA_KEY_SLACK_TEST_BOT_TOKEN", "SEPIA_KEY_SLACK_TEST_SIGNING_SECRET", "https://evil.example/api");
    assert_eq!(slack::run_once(&mut e)["slack"], "no_token");
    assert!(f.posts().is_empty(), "{:?}", f.posts());

    // A saved signing secret that names a variable that isn't a key, whose value someone knows, signs nothing. A
    // request they sign with that value is refused, and nothing is done.
    stored_before(&mut f.client(), "SEPIA_KEY_SLACK_TEST_BOT_TOKEN", "SEPIA_SOURCE_X_DSN", &api);
    let item = opened["work"].as_i64().unwrap();
    let (status, _) = f.send("interactivity", press("UERIN", "take", item, None), json!({ "secret": "postgres://source-login@db/x" }));
    assert_eq!(status, 503);
    assert_eq!(work_state(&f, item), ("open".to_string(), Some("erin".to_string())), "nothing was taken");
}

#[test]
fn guard_a_link_a_manager_asks_for_waits_until_the_person_confirms_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let boss = f.boss(&mut e);
    let dana = f.actor(&mut e, "dana", "confidential", &["procurement", "finance"]);
    let erin = f.actor(&mut e, "erin", "internal", &["procurement"]);
    f.set(&mut e, json!({ "approve_from_slack": true }));
    let run = propose_note(&mut e, &erin, "Order/O1", "k1");

    // The boss asks to link Dana to the boss's own Slack account. Nothing is linked.
    let asked = slack::change(&mut e, &boss, &json!({ "do": "link", "person": "dana", "slack_user": "UBOSS", "slack_team": "T1" }));
    assert_eq!((asked["asked"].clone(), asked["linked"].clone()), (json!("dana"), json!(false)), "{asked}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.channel_links WHERE provider = 'slack' AND confirmed"), 0);
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'boss' AND tool = 'slack.link' AND args->>'person' = 'dana' AND args->>'slack_user' = 'UBOSS'"), 1, "who asked is on the record");
    // So pressing approve from that account decides nothing as Dana, and it's on the record as a press from someone
    // who isn't linked.
    let (status, _) = f.send("interactivity", press("UBOSS", "approve", run, None), json!({}));
    assert_eq!(status, 200);
    assert_eq!(run_state(&f, run), "waiting");
    assert_eq!(f.count("SELECT count(*) FROM sepia.approvals"), 0);
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE tool = 'slack.press' AND outcome = 'refused' AND args->>'why' = 'not_linked' AND args->>'slack_user' = 'UBOSS'"), 1);
    // Dana sees who asked, and for which account.
    let read = slack::read(&mut e, &dana);
    assert_eq!((read["asked"]["account"].clone(), read["asked"]["asked_by"].clone(), read["me"].clone()), (json!("UBOSS"), json!("boss"), Value::Null), "{read}");
    assert_eq!(slack::read(&mut e, &boss)["asks"][0]["person"], "dana");
    // A code that isn't Dana's links nothing, and is on the record.
    let (_, body) = f.send("commands", command("UBOSS", "link WRONGCODE1"), json!({}));
    assert!(body.contains("doesn't work"), "{body}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE tool = 'slack.link_with_code' AND outcome = 'refused' AND args->>'slack_user' = 'UBOSS'"), 1);

    // Dana confirms the link with a code of her own, sent from her own account, and only then does a press act as her.
    let code = slack::change(&mut e, &dana, &json!({ "do": "code" }))["code"].as_str().unwrap().to_string();
    let (_, body) = f.send("commands", command("UDANA", &format!("link {code}")), json!({}));
    assert!(body.contains("now linked to Sepia as dana"), "{body}");
    assert_eq!(f.one("SELECT external_user || ' by ' || linked_by FROM sepia.channel_links WHERE provider = 'slack' AND confirmed AND person = 'dana'").as_deref(), Some("UDANA by dana"));
    assert_eq!(f.count("SELECT count(*) FROM sepia.channel_links WHERE NOT confirmed"), 0, "her code settles the ask");
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'dana' AND tool = 'slack.linked_with_code' AND args->>'account' = 'UDANA' AND args->>'asked_by' = 'boss'"), 1);
    f.send("interactivity", press("UBOSS", "approve", run, None), json!({}));
    assert_eq!(run_state(&f, run), "waiting", "the boss's account still isn't Dana");
    f.send("interactivity", press("UDANA", "approve", run, None), json!({}));
    assert_eq!(run_state(&f, run), "done");
    assert_eq!(f.one("SELECT person_id FROM sepia.approvals").as_deref(), Some("dana"));

    // Unlinking someone is on the record, with who did it.
    let unlinked = slack::change(&mut e, &boss, &json!({ "do": "unlink", "person": "dana" }));
    assert_eq!(unlinked["found"], true, "{unlinked}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'boss' AND tool = 'slack.unlink' AND args->>'person' = 'dana'"), 1);

    // A link someone else made before links waited for a code counts for nothing: no press acts as Erin through it,
    // and nothing is posted to it.
    f.client().execute("INSERT INTO sepia.channel_links (provider, person, confirmed, team, external_user, linked_by) VALUES ('slack', 'erin', true, 'T1', 'UOLD', 'boss')", &[]).unwrap();
    let second = propose_note(&mut e, &dana, "Order/O4", "k2");
    f.send("interactivity", press("UOLD", "approve", second, None), json!({}));
    assert_eq!(run_state(&f, second), "waiting");
    assert_eq!(slack::read(&mut e, &erin)["me"], Value::Null);
    slack::run_once(&mut e);
    assert!(f.posts_to("UOLD").iter().all(|p| text_of(p).contains("isn't linked to Sepia")), "{:?}", f.posts_to("UOLD"));
}

#[test]
fn guard_a_request_slack_sends_again_is_refused() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.buyers(&mut e);
    let item = e.call(&dana, "open_work", &json!({ "object": "Order/O1", "title": "Chase it", "owner_kind": "team", "owner": "buyers" }))["work"].as_i64().unwrap();
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let taken = press("UERIN", "take", item, None);
    let by_erin = |f: &Fixture| f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'erin' AND through = 'slack' AND tool = 'update_work'");
    // The same signed request, sent again within its five minutes, is taken once.
    let (status, _) = f.send("interactivity", taken.clone(), json!({ "timestamp": at }));
    assert_eq!(status, 200);
    assert_eq!(work_state(&f, item).1.as_deref(), Some("erin"));
    let once = by_erin(&f);
    assert_eq!(once, 1);
    let (status, _) = f.send("interactivity", taken, json!({ "timestamp": at }));
    assert_eq!(status, 401);
    assert_eq!(by_erin(&f), once, "nothing was done again");
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE tool = 'slack.interactivity' AND outcome = 'refused' AND args->>'why' = 'replayed'"), 1);
}
