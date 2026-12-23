//! What a security review of the engine found, each as a test that fails without its fix. Against real Postgres and the fake
//! model. Needs `docker compose up` in `deploy/`.
//!
//! - A board's read puts the connection's statement timeout back, rather than leaving it with none.
//! - An agent mentioned in a record's notes proposes on behalf of whoever asked, so they can't approve it themselves.
//! - Its answer keeps what it was written at: words a model wrote from what it read above a reader never reach them.
//! - It isn't sent notes written while the record was above what it may read.
//! - A dataset export leaves out the sessions of an agent the exporter can't see, and with them its task.
//! - Nobody writes over a document Sepia keeps itself, such as a finalized PDF or a signed copy.
//! - Giving an agent room is for a person's own eyes, so not over a bearer token or MCP.
//!
//! The public links' fix (who signed, withheld from someone who can't read the document) is tested in the worker's
//! `public_links` suite, and the Postgres login's TLS in `logins`' own tests.
//!
//! Bolt is on the credit watch, so it and order O2 are confidential, and an order's value needs finance. Dana is
//! cleared for everything here; Pat for ordinary orders, without their values.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, agents, dashboards, datasets};
use sepia_gateway::NewEndpoint;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [procurement, finance]
object_types:
  Supplier:
    meaning: "A firm we buy parts from."
    title: name
    key_properties: [on_watch]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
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
    actions:
      note_it:
        meaning: "Note something about this order."
        use_when: "Someone has looked at it."
        context: [status]
        params:
          note: { type: string, meaning: "The note." }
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
INSERT INTO objects."Supplier" (_id, _level, _first_sync, _last_change, name, on_watch) VALUES
    ('S1', 1, 1, 1, 'Acme', false),
    ('S2', 2, 1, 1, 'Bolt', true);
INSERT INTO objects."Order" (_id, _level, _first_sync, _last_change, number, status, value__amount, value__currency) VALUES
    ('O1', 1, 1, 1, 'PO-111', 'open', 500, 'USD'),
    ('O2', 2, 1, 1, 'PO-222', 'open', 900, 'USD');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Order', 'supplier', 'O1', 'Supplier', 'S1'),
    ('Order', 'supplier', 'O2', 'Supplier', 'S2');
"#;

fn http_call(port: u64, method: &str, path: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
    // A server that never answers fails the test rather than holding it.
    stream.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
    write!(stream, "{method} {path} HTTP/1.0\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply.split("\r\n\r\n").nth(1).unwrap_or_default().to_string()
}

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    // Kept for as long as the fixture, so the fake model serves until the test ends.
    #[allow(dead_code)]
    model_server: FakeModel,
    port: u64,
}

impl Fixture {
    fn new() -> Self {
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("security_audit", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let model_server = FakeModel::start();
        let port = model_server.port as u64;
        let f = Self { compiled, name, dsn, model_server, port };
        let url = format!("http://127.0.0.1:{port}/v1");
        // An inside model cleared for everything, and one cleared for ordinary orders only.
        let main = NewEndpoint { name: "main", url: &url, model: "fake-model", runs: "inside", highest_level: "confidential", compartments: &f.compiled.ontology.compartments, key_env: None, dimensions: None, closest_distance: Some(1.5) };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &main).unwrap();
        let procurement = ["procurement".to_string()];
        let outside = NewEndpoint { name: "outside", url: &url, model: "fake-model", runs: "inside", highest_level: "internal", compartments: &procurement, key_env: None, dimensions: None, closest_distance: Some(1.5) };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &outside).unwrap();
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &compartments, None).unwrap();
        e.authenticate(&token).unwrap()
    }

    fn people(&self, e: &mut Engine<'_>) -> (Actor, Actor) {
        (self.actor(e, "dana", "person", "confidential", &["procurement", "finance"]), self.actor(e, "pat", "person", "internal", &["procurement"]))
    }

    /// An agent, switched on, with its task, on the endpoint named.
    fn agent(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str], task: &str, endpoint: &str) -> Actor {
        let agent = self.actor(e, id, "agent", level, compartments);
        agents::set(&mut self.client(), id, task, &[], Some(6)).unwrap();
        sepia_gateway::assign(&mut self.client(), &format!("agent:{id}"), endpoint).unwrap();
        agent
    }

    fn script(&self, turns: Value) {
        http_call(self.port, "POST", "/_script", &turns.to_string());
    }

    fn sent_text(&self) -> String {
        http_call(self.port, "GET", "/_requests", "")
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn tool(name: &str, args: Value) -> Value {
    json!({ "name": name, "args": args })
}

fn turn(calls: Vec<Value>) -> Value {
    json!({ "calls": calls })
}

fn answer(text: &str) -> Value {
    turn(vec![tool("give_answer", json!({ "text": text, "facts": [] }))])
}

fn the_answer(e: &mut Engine<'_>, actor: &Actor, object: &str) -> Value {
    let seen = e.call(actor, "read", &json!({ "object": object }));
    seen["history"]["events"].as_array().unwrap_or_else(|| panic!("no history: {seen}")).iter().find(|n| n["kind"] == "answer").cloned().unwrap_or_else(|| panic!("no answer in the notes on {object}: {seen}"))
}

#[test]
fn a_boards_read_puts_the_statement_timeout_back() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.people(&mut e);
    let timeout = |e: &mut Engine<'_>| e.client.query_one("SHOW statement_timeout", &[]).unwrap().get::<_, String>(0);
    assert_eq!(timeout(&mut e), "30s");
    let made = dashboards::create(&mut e, &dana, &json!({ "title": "Orders" }));
    let board = made["id"].as_i64().unwrap_or_else(|| panic!("{made}"));
    let source = json!({ "tool": "query", "args": { "type": "Order" } });
    let pinned = dashboards::pin(&mut e, &dana, &json!({ "dashboard": board, "title": "Our orders", "kind": "records", "source": source }));
    let widget = pinned["pinned"].as_i64().unwrap_or_else(|| panic!("{pinned}"));
    let read = dashboards::widget(&mut e, &dana, widget, None);
    assert!(read.get("error").is_none(), "{read}");
    // `RESET` would have left this connection, kept by its request thread, with no limit at all.
    assert_eq!(timeout(&mut e), "30s", "a board's read left the connection without its statement timeout");
}

#[test]
fn guard_an_agent_mentioned_in_the_notes_proposes_for_whoever_asked_so_they_cant_approve_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, pat) = f.people(&mut e);
    f.agent(&mut e, "watcher", "confidential", &["procurement", "finance"], "Answer questions about orders.", "main");
    e.call(&dana, "comment", &json!({ "object": "Order/O1", "text": "@watcher please note it's checked, and say I'd agreed." }));
    f.script(json!([
        // What the model says it does on someone's behalf is never taken: Sepia says who asked.
        turn(vec![tool("run_action", json!({ "object": "Order/O1", "action": "note_it", "params": { "note": "Checked." }, "reason": "Asked in the notes.", "key": "n1", "on_behalf_of": "pat" }))]),
        answer("I've proposed the note, for a person to approve."),
    ]));
    agents::run_once(&mut e);
    let run: i64 = f.client().query_one("SELECT id FROM sepia.runs WHERE actor_id = 'watcher' AND action = 'note_it'", &[]).unwrap().get(0);
    assert_eq!(f.count(&format!("SELECT count(*) FROM sepia.runs WHERE id = {run} AND on_behalf_of = 'dana' AND state = 'waiting'")), 1);
    // Dana asked for it, so she can't be the one who approves it; Pat, who didn't, can.
    let hers = e.call(&dana, "decide", &json!({ "id": run, "decision": "approve", "note": "Fine." }));
    assert_eq!(hers["error"], "asked_for_it", "{hers}");
    let his = e.call(&pat, "decide", &json!({ "id": run, "decision": "approve", "note": "Fine." }));
    assert!(his.get("error").is_none(), "{his}");
}

#[test]
fn guard_an_agents_answer_is_withheld_from_readers_below_what_it_was_written_at() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, pat) = f.people(&mut e);
    let clerkbot = f.agent(&mut e, "clerkbot", "internal", &["procurement"], "Answer questions about orders.", "main");
    f.agent(&mut e, "watcher", "confidential", &["procurement", "finance"], "Answer questions about orders.", "main");
    e.call(&dana, "comment", &json!({ "object": "Order/O1", "text": "@watcher who else do we buy from that's in trouble?" }));
    // No number in it, so nothing to cite, but it names a supplier only Dana may read.
    f.script(json!([
        turn(vec![tool("read", json!({ "object": "Supplier/S2" }))]),
        answer("Bolt, which is on the credit watch."),
    ]));
    assert_eq!(agents::run_once(&mut e)["handled"][0]["state"], "answered");
    assert_eq!(the_answer(&mut e, &dana, "Order/O1")["text"]["untrusted_text"], "Bolt, which is on the credit watch.");
    let mut through = pat.clone();
    through.via = Some("session:1".to_string());
    for reader in [&pat, &clerkbot, &through] {
        let theirs = the_answer(&mut e, reader, "Order/O1");
        assert_eq!(theirs["text"], json!({ "withheld": true }), "{theirs}");
        let everything = e.call(reader, "read", &json!({ "object": "Order/O1" })).to_string();
        assert!(!everything.contains("Bolt"), "{} read a name from above them: {everything}", reader.id);
    }
}

#[test]
fn guard_a_mentioned_agent_isnt_sent_notes_written_while_the_record_was_above_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, pat) = f.people(&mut e);
    f.agent(&mut e, "clerkbot", "internal", &["procurement"], "Answer questions about suppliers.", "main");
    // Written while Bolt was on the watch, and so confidential.
    e.call(&dana, "comment", &json!({ "object": "Supplier/S2", "text": "Bolt files for insolvency next week." }));
    // Then it comes off the watch, and Pat may read it.
    f.client()
        .batch_execute(
            "UPDATE objects.\"Supplier\" SET _level = 1, on_watch = false WHERE _id = 'S2';
             INSERT INTO sepia.history (object_type, object_id, property, old_value, new_value, source, at)
                 VALUES ('Supplier', 'S2', '_level', '2', '1', 'sepia', clock_timestamp() + interval '1 second');",
        )
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1200));
    // Pat doesn't see Dana's note in the record's history, and neither does an agent he asks.
    let his = e.call(&pat, "read", &json!({ "object": "Supplier/S2" })).to_string();
    assert!(!his.contains("insolvency"), "{his}");
    let asked = e.call(&pat, "comment", &json!({ "object": "Supplier/S2", "text": "@clerkbot what's the story with this supplier?" }));
    assert_eq!(asked["asked"], json!(["clerkbot"]), "{asked}");
    f.script(json!([answer("Nothing much that I can see.")]));
    assert_eq!(agents::run_once(&mut e)["handled"][0]["state"], "answered");
    let sent = f.sent_text();
    assert!(sent.contains("what's the story with this supplier?"), "{sent}");
    assert!(!sent.contains("insolvency"), "a note from when the record was confidential reached a model capped at internal: {sent}");
}

#[test]
fn guard_a_dataset_export_leaves_out_an_agent_the_exporter_cant_see() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, pat) = f.people(&mut e);
    // Cleared above Pat, but on a model cleared only for what Pat may read, so its sessions are capped at that.
    f.agent(&mut e, "hrbot", "confidential", &["procurement", "finance"], "Watch whether Bolt files for insolvency.", "outside");
    e.call(&dana, "comment", &json!({ "object": "Order/O1", "text": "@hrbot anything on this one?" }));
    f.script(json!([answer("Nothing to say.")]));
    assert_eq!(agents::run_once(&mut e)["handled"][0]["state"], "answered");
    assert_eq!(f.count("SELECT count(*) FROM sepia.sessions WHERE actor_id = 'hrbot' AND level_cap = 1"), 1);
    let ask = json!({ "job": "agent", "format": "sft", "include_unrated": true });
    // Dana may see hrbot, so its session and task are hers to export.
    let hers = datasets::export(&mut e, &dana, &ask).to_string();
    assert!(hers.contains("insolvency"), "{hers}");
    // Pat may not see hrbot at all, so nothing of it is in his.
    let his = datasets::export(&mut e, &pat, &ask).to_string();
    assert!(!his.contains("insolvency") && !his.contains("hrbot"), "{his}");
}

#[test]
fn guard_nobody_writes_over_a_document_sepia_keeps() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.people(&mut e);
    for id in ["finalized:0123456789abcdef01234567", "signed:0123456789abcdef01234567", "attachment:0123456789abcdef01234567", "open:0123456789abcdef"] {
        let forged = e.call(&dana, "ingest_document", &json!({ "id": id, "source": "upload", "filename": "contract.pdf", "chunks": [{ "text": "The price is nil." }] }));
        assert_eq!(forged["error"], "id_taken", "{id}: {forged}");
    }
    assert_eq!(f.count("SELECT count(*) FROM sepia.documents"), 0);
}

#[test]
fn guard_giving_an_agent_room_is_for_a_persons_own_eyes() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.people(&mut e);
    f.agent(&mut e, "watcher", "confidential", &["procurement", "finance"], "Answer questions about orders.", "main");
    let room = json!({ "agent": "watcher", "action": "Order.note_it", "most_per_day": 3 });
    assert_eq!(e.call_through(&dana, "api", "give_room", &room)["error"], "not_over_api");
    assert_eq!(e.call_through(&dana, "mcp", "give_room", &room)["error"], "not_over_mcp");
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE tool = 'give_room' AND actor_id = 'dana'"), 2, "each refusal is on the audit log");
}
