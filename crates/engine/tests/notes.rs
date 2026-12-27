//! Agents in a record's notes: `@` and an agent's id wakes it with the record and the thread, and it
//! answers there, within what both it and the person who asked may read, every number cited. Others in the thread read
//! it if they're cleared for what it was written at, and see it withheld if not. Against
//! real Postgres and the fake model,
//! so these check what Sepia does with what a model says, not how well a model answers. Needs `docker compose up` in
//! `deploy/`.
//!
//! Bolt is on the credit watch, so it and order O2 are confidential, and an order's value needs finance.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, agents};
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
        let (name, dsn) = store::seeded("notes", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let model_server = FakeModel::start();
        let port = model_server.port as u64;
        let f = Self { compiled, name, dsn, model_server, port };
        let url = format!("http://127.0.0.1:{port}/v1");
        let new = NewEndpoint { name: "main", url: &url, model: "fake-model", runs: "inside", highest_level: "confidential", compartments: &f.compiled.ontology.compartments, key_env: None, dimensions: None, closest_distance: Some(1.5) };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &new).unwrap();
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

    /// Dana is cleared for everything here; Pat for ordinary orders, without their values.
    fn people(&self, e: &mut Engine<'_>) -> (Actor, Actor) {
        (self.actor(e, "dana", "person", "confidential", &["procurement", "finance"]), self.actor(e, "pat", "person", "internal", &["procurement"]))
    }

    /// An agent, switched on, with a model unless `model` is false.
    fn agent(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str], model: bool) -> Actor {
        let agent = self.actor(e, id, "agent", level, compartments);
        agents::set(&mut self.client(), id, "Answer questions about orders.", &[], Some(6)).unwrap();
        if model {
            sepia_gateway::assign(&mut self.client(), &format!("agent:{id}"), "main").unwrap();
        }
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

fn answer(text: &str, facts: Value) -> Value {
    turn(vec![tool("give_answer", json!({ "text": text, "facts": facts }))])
}

fn notes(e: &mut Engine<'_>, actor: &Actor, object: &str) -> Vec<Value> {
    let seen = e.call(actor, "read", &json!({ "object": object }));
    seen["history"]["events"].as_array().unwrap_or_else(|| panic!("no history: {seen}")).iter().filter(|e| e["kind"] == "comment" || e["kind"] == "answer").cloned().collect()
}

fn the_answer(e: &mut Engine<'_>, actor: &Actor, object: &str) -> Value {
    notes(e, actor, object).into_iter().find(|n| n["kind"] == "answer").unwrap_or_else(|| panic!("no answer in the notes on {object}"))
}

/// The model reads the order's value and its number, then answers citing both.
fn reads_the_value(f: &Fixture) {
    f.script(json!([
        turn(vec![tool("query", json!({ "type": "Order", "filter": "number == 'PO-111'", "fields": ["value"] }))]),
        answer("[[2]] is worth [[1]].", json!([
            { "id": 1, "call": "c1", "path": "/records/0/fields/value" },
            { "id": 2, "call": "c1", "path": "/records/0/title" }
        ])),
    ]));
}

#[test]
fn an_agent_mentioned_in_the_notes_answers_there_with_every_number_cited() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.people(&mut e);
    f.agent(&mut e, "watcher", "confidential", &["procurement", "finance"], true);
    let written = e.call(&dana, "comment", &json!({ "object": "Order/O1", "text": "@watcher what's this order worth?" }));
    assert_eq!(written["asked"], json!(["watcher"]), "{written}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.agent_work WHERE agent = 'watcher' AND comment_id IS NOT NULL AND asked_by = 'dana' AND state = 'due'"), 1);
    // The comment says the agent is reading until it answers, and a round starts at once for it.
    let asking = notes(&mut e, &dana, "Order/O1");
    assert_eq!(asking[0]["asked"], json!([{ "agent": "watcher", "state": "reading" }]), "{asking:?}");
    assert!(agents::mentioned_waiting(&mut e));

    reads_the_value(&f);
    let report = agents::run_once(&mut e);
    assert_eq!(report["handled"][0]["state"], "answered", "{report}");
    assert!(!agents::mentioned_waiting(&mut e));
    // It was given the record and the thread, with the question marked as the one it answers.
    let sent = f.sent_text();
    assert!(sent.contains("what's this order worth?") && sent.contains("asks_you") && sent.contains("Order/O1"), "{sent}");

    let answered = the_answer(&mut e, &dana, "Order/O1");
    assert_eq!(answered["by"], "watcher");
    assert_eq!(answered["by_kind"], "agent");
    assert_eq!(answered["text"]["untrusted_text"], "[[2]] is worth [[1]].", "{answered}");
    assert!(answered["answers"].as_str().unwrap().ends_with(&format!("c{}", written["comment"])), "{answered}");
    let facts = answered["facts"].as_array().unwrap();
    assert_eq!(facts[0]["shown"], "500 USD", "{answered}");
    assert_eq!(facts[0]["about"]["object"], "Order/O1");
    assert_eq!(facts[1]["shown"], "PO-111");
    assert_eq!(notes(&mut e, &dana, "Order/O1").iter().find(|n| n["kind"] == "comment").unwrap()["asked"][0]["state"], "answered");
    // It answered at what both it and Dana may read.
    assert_eq!(f.count("SELECT count(*) FROM sepia.comments WHERE author = 'watcher' AND level = 2 AND compartments @> '{finance}'"), 1);
}

/// Each question costs its agent's model, out of what everyone shares, so one person can't use it all up.
#[test]
fn one_person_has_a_few_questions_waiting_at_most_and_so_many_a_day() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, pat) = f.people(&mut e);
    f.agent(&mut e, "watcher", "confidential", &["procurement", "finance"], true);
    let ask = |e: &mut Engine<'_>, who: &Actor| e.call(who, "comment", &json!({ "object": "Order/O1", "text": "@watcher anything new?" }));
    for _ in 0..5 {
        assert_eq!(ask(&mut e, &dana)["asked"], json!(["watcher"]));
    }
    let refused = ask(&mut e, &dana);
    assert_eq!(refused["error"], "too_many_questions", "{refused}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.comments WHERE author = 'dana'"), 5, "a refused question isn't kept as a comment");
    // Dana still writes comments, and someone else still asks.
    assert!(e.call(&dana, "comment", &json!({ "object": "Order/O1", "text": "I'll wait." })).get("error").is_none());
    assert_eq!(ask(&mut e, &pat)["asked"], json!(["watcher"]));
    // Once they're answered Dana asks again, until the day's fifty.
    f.client().execute("UPDATE sepia.agent_work SET state = 'done' WHERE asked_by = 'dana'", &[]).unwrap();
    assert_eq!(ask(&mut e, &dana)["asked"], json!(["watcher"]));
    f.client().execute("INSERT INTO sepia.agent_work (agent, object, reason, asked_by, comment_id, state) SELECT agent, object, reason, asked_by, comment_id, 'done' FROM sepia.agent_work, generate_series(1, 44) WHERE id = (SELECT max(id) FROM sepia.agent_work WHERE asked_by = 'dana')", &[]).unwrap();
    assert_eq!(ask(&mut e, &dana)["error"], "too_many_questions");
    f.client().execute("UPDATE sepia.agent_work SET created_at = created_at - interval '1 day' WHERE asked_by = 'dana'", &[]).unwrap();
    assert_eq!(ask(&mut e, &dana)["asked"], json!(["watcher"]), "the next day it starts again");
}

#[test]
fn guard_others_in_the_thread_below_what_the_answer_was_written_at_see_it_withheld() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, pat) = f.people(&mut e);
    let clerkbot = f.agent(&mut e, "clerkbot", "internal", &["procurement"], true);
    f.agent(&mut e, "watcher", "confidential", &["procurement", "finance"], true);
    e.call(&dana, "comment", &json!({ "object": "Order/O1", "text": "@watcher what's this order worth?" }));
    reads_the_value(&f);
    agents::run_once(&mut e);

    // Pat isn't cleared for what it was written at, so he sees it there, withheld: neither its words, which a model
    // wrote from what it read above him, nor its numbers.
    let theirs = the_answer(&mut e, &pat, "Order/O1");
    assert_eq!(theirs["text"], json!({ "withheld": true }), "{theirs}");
    assert_eq!(theirs["facts"], json!([]), "{theirs}");
    let everything = e.call(&pat, "read", &json!({ "object": "Order/O1" })).to_string();
    assert!(!everything.contains("500 USD") && !everything.contains("\"amount\":500"), "{everything}");
    // A model reads none of an answer written above it: neither an agent nor one working for Pat.
    let mut through = pat.clone();
    through.via = Some("session:1".to_string());
    for reader in [&clerkbot, &through] {
        let seen = the_answer(&mut e, reader, "Order/O1");
        assert_eq!(seen["facts"], json!([]), "{seen}");
        assert!(seen["text"]["untrusted_text"].is_null(), "{seen}");
    }
}

#[test]
fn guard_an_agent_asked_by_someone_with_less_answers_within_what_they_may_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, pat) = f.people(&mut e);
    f.agent(&mut e, "watcher", "confidential", &["procurement", "finance"], true);
    e.call(&pat, "comment", &json!({ "object": "Order/O1", "text": "@watcher what's this order worth?" }));
    f.script(json!([
        turn(vec![tool("query", json!({ "type": "Order", "filter": "number == 'PO-111'", "fields": ["value"] }))]),
        answer("I can't see what [[1]] is worth.", json!([{ "id": 1, "call": "c1", "path": "/records/0/title" }])),
    ]));
    assert_eq!(agents::run_once(&mut e)["handled"][0]["state"], "answered");
    // Its session read at Pat's clearance, so the value never reached its model.
    assert_eq!(f.count("SELECT count(*) FROM sepia.sessions WHERE actor_id = 'watcher' AND level_cap = 1 AND NOT ('finance' = ANY(compartments))"), 1);
    let sent = f.sent_text();
    assert!(!sent.contains("500 USD") && !sent.contains("\"amount\": 500") && !sent.contains("\"amount\":500"), "{sent}");
    // Written at Pat's clearance, everyone who may read the record reads all of it.
    for reader in [&pat, &dana] {
        assert_eq!(the_answer(&mut e, reader, "Order/O1")["facts"][0]["shown"], "PO-111");
    }
}

#[test]
fn guard_an_agent_that_couldnt_answer_isnt_mentioned() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, pat) = f.people(&mut e);
    f.agent(&mut e, "watcher", "confidential", &["procurement", "finance"], true);
    f.agent(&mut e, "clerkbot", "internal", &["procurement"], true);
    f.agent(&mut e, "silent", "confidential", &["procurement", "finance"], false);
    let before = f.count("SELECT count(*) FROM sepia.comments");
    // An agent that can't read the record, one with no model, and one that isn't there: all refused alike.
    let refusals: Vec<Value> = ["clerkbot", "silent", "nobody"]
        .iter()
        .map(|who| {
            let mut refused = e.call(&dana, "comment", &json!({ "object": "Order/O2", "text": format!("@{who} what's this worth?") }));
            refused["message"] = refused["message"].as_str().unwrap_or_default().replace(who, "NAME").into();
            refused
        })
        .collect();
    assert_eq!(refusals[0]["error"], "cant_mention", "{:?}", refusals[0]);
    assert!(refusals.iter().all(|r| *r == refusals[0]), "{refusals:?}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.comments"), before);
    assert_eq!(f.count("SELECT count(*) FROM sepia.agent_work"), 0);

    // The @ suggestions name only who could read the record, and agents that could answer the person asking.
    let ids = |e: &mut Engine<'_>, who: &Actor, object: &str| -> Vec<String> {
        let listed = e.call(who, "mentionable", &json!({ "object": object, "prefix": "" }));
        listed["mentionable"].as_array().unwrap_or_else(|| panic!("{listed}")).iter().map(|m| m["id"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(ids(&mut e, &dana, "Order/O2"), ["watcher"]);
    let mut on_o1 = ids(&mut e, &dana, "Order/O1");
    on_o1.sort();
    assert_eq!(on_o1, ["clerkbot", "pat", "watcher"]);
    // Pat can't read O2, so they're told it isn't there, as for a record that doesn't exist.
    assert_eq!(e.call(&pat, "mentionable", &json!({ "object": "Order/O2" }))["error"], e.call(&pat, "mentionable", &json!({ "object": "Order/O99" }))["error"]);
    let mut through = dana.clone();
    through.via = Some("session:1".to_string());
    assert!(e.call(&through, "mentionable", &json!({ "object": "Order/O1" }))["error"].is_string());
}

#[test]
fn an_agent_only_proposes_from_the_notes() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (dana, _) = f.people(&mut e);
    f.agent(&mut e, "watcher", "confidential", &["procurement", "finance"], true);
    e.call(&dana, "comment", &json!({ "object": "Order/O1", "text": "@watcher please note that it's checked." }));
    f.script(json!([
        turn(vec![tool("run_action", json!({ "object": "Order/O1", "action": "note_it", "params": { "note": "Checked." }, "reason": "Asked in the notes.", "key": "n1" }))]),
        answer("I've proposed the note, for a person to approve.", json!([])),
    ]));
    agents::run_once(&mut e);
    // The note waits for a person, as the action says.
    assert_eq!(f.count("SELECT count(*) FROM sepia.runs WHERE actor_id = 'watcher' AND action = 'note_it' AND state = 'waiting'"), 1);
    assert_eq!(f.count("SELECT count(*) FROM objects.\"Order\" WHERE note IS NOT NULL"), 0);
    assert_eq!(f.count("SELECT count(*) FROM sepia.comments WHERE author = 'watcher'"), 1);
}
