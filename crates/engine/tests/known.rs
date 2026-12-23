//! A known world that lasts, and agents reading their own record, on the unseen sample's model, with rows
//! written by hand and a local server shaped like a model's endpoint. Chaser's second run starts with the types its
//! first discovered, a type it hasn't used for ten runs drops out, and its dossier shows what it knows. It reads its own
//! record and says how often its reminders were approved and how many invoices were paid after. The guard's cases are
//! at the end: a type it can't read any more drops out at once, and its own record says only what it may read. Needs
//! `docker compose up` in `deploy/`.
//!
//! Hansa owes three overdue invoices: 12,400 EUR, 800 EUR and 3,000 CHF. A fourth is paid. Chaser chases them.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::reason::{self, Job};
use sepia_engine::{Actor, Engine, actors, agents};
use sepia_gateway::NewEndpoint;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, city, country, payment_terms_days, blocked, contact_email) VALUES
    ('erp:10095', 'erp', 1, 1, 1, '10095', 'Hansa Antrieb AG', 'Hamburg', 'DE', 30, false, 'ap@hansa.example');
INSERT INTO objects."Order" (_id, _source, _level, _first_sync, _last_change, order_number, status, ordered_on) VALUES
    ('erp:1', 'erp', 1, 1, 1, '1', 'delivered', '2026-08-20');
INSERT INTO objects."Invoice" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled) VALUES
    ('erp:500925', 'erp', 1, 1, 1, '500925', '2026-09-01', '2026-10-01', 12400.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:500926', 'erp', 1, 1, 1, '500926', '2026-09-02', '2026-10-02', 800.00, 'EUR', 0.00, 'EUR', 'EUR', 0, false),
    ('erp:500927', 'erp', 1, 1, 1, '500927', '2026-09-03', '2026-10-03', 3000.00, 'CHF', 0.00, 'CHF', 'CHF', 0, false),
    ('erp:500928', 'erp', 1, 1, 1, '500928', '2026-09-04', '2026-10-04', 500.00, 'EUR', 500.00, 'EUR', 'EUR', 0, false);
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Order', 'customer', 'erp:1', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:500925', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:500926', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:500927', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:500928', 'Customer', 'erp:10095'),
    ('Invoice', 'order', 'erp:500925', 'Order', 'erp:1'),
    ('Invoice', 'order', 'erp:500926', 'Order', 'erp:1'),
    ('Invoice', 'order', 'erp:500927', 'Order', 'erp:1'),
    ('Invoice', 'order', 'erp:500928', 'Order', 'erp:1');
INSERT INTO sepia.flags (object_type, object_id, kind, rule, severity, level, compartments) VALUES
    ('Invoice', 'erp:500925', 'rule', 'overdue', 'medium', 1, '{finance}'),
    ('Invoice', 'erp:500926', 'rule', 'overdue', 'medium', 1, '{finance}'),
    ('Invoice', 'erp:500927', 'rule', 'overdue', 'medium', 1, '{finance}');
"#;

const TASK: &str = "Chase overdue invoices with a reminder.";

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    model: FakeModel,
}

impl Fixture {
    fn new() -> Self {
        let model = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/ontology.yaml")).unwrap();
        let mail = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/connectors/mail.yaml")).unwrap();
        let compiled = compile_full(&Inputs { ontology: model, bindings: None, connectors: vec![("mail".to_string(), mail)] })
            .unwrap_or_else(|outcome| panic!("unseen's model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("known", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn, model: FakeModel::start() };
        let url = f.model.url();
        let endpoint = NewEndpoint { name: "main", url: &url, model: "fake-model", runs: "inside", highest_level: "confidential", compartments: &f.compiled.ontology.compartments, key_env: None, dimensions: None, closest_distance: Some(1.5) };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &endpoint).unwrap();
        sepia_gateway::assign(&mut f.client(), "copilot", "main").unwrap();
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn token(&self, id: &str, kind: &str, level: &str, compartments: &[&str]) -> String {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &compartments, None).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str]) -> Actor {
        let token = self.token(id, kind, level, compartments);
        e.authenticate(&token).unwrap()
    }

    /// Chaser, cleared for finance, working for Dana, with the three overdue invoices due in its queue.
    fn chaser(&self, e: &mut Engine<'_>) -> Actor {
        let token = self.token("chaser", "agent", "internal", &["finance"]);
        self.client().execute("UPDATE sepia.actors SET works_for = 'dana' WHERE id = 'chaser'", &[]).unwrap();
        agents::set(&mut self.client(), "chaser", TASK, &["Invoice.overdue".to_string()], Some(8)).unwrap();
        self.client().execute("UPDATE sepia.agents SET most_runs_per_day = 20 WHERE id = 'chaser'", &[]).unwrap();
        self.client()
            .batch_execute("INSERT INTO sepia.agent_work (agent, object, reason, flag_id) SELECT 'chaser', 'Invoice/' || object_id, 'flag', id FROM sepia.flags")
            .unwrap();
        sepia_gateway::assign(&mut self.client(), "agent:chaser", "main").unwrap();
        e.authenticate(&token).unwrap()
    }

    fn script(&self, turns: Value) {
        http(self.model.port, "POST", "/_script", &turns.to_string());
    }

    fn sent(&self) -> Value {
        serde_json::from_str(&http(self.model.port, "GET", "/_requests", "")).unwrap()
    }

    /// The names of the tools each request to the model offered, in order.
    fn offered(&self) -> Vec<Vec<String>> {
        self.sent()["chat"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect())
            .collect()
    }

    /// Runs Chaser once on a question, the way a round runs it.
    fn run_chaser(&self, e: &mut Engine<'_>, question: &str) -> Value {
        self.run_chaser_on(e, "main", question)
    }

    /// Runs Chaser once through one endpoint.
    fn run_chaser_on(&self, e: &mut Engine<'_>, endpoint: &str, question: &str) -> Value {
        let endpoint = sepia_gateway::load(&mut self.client(), &self.compiled.ontology.levels, endpoint).unwrap().unwrap();
        reason::run(
            e,
            Job {
                kind: "agent",
                actor_id: "chaser",
                endpoint,
                prompt: reason::agent_prompt("chaser", TASK),
                question: question.to_string(),
                flag: None,
                work: None,
                most_steps: 8,
                follows: None,
                preview: false,
                clearance: None,
                about: None,
            },
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn http(port: u16, method: &str, path: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    // A server that never answers fails the test rather than holding it.
    stream.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
    write!(stream, "{method} {path} HTTP/1.0\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default()
}

fn tool(name: &str, args: Value) -> Value {
    json!({ "calls": [{ "name": name, "args": args }] })
}

const CORE: [&str; 8] = ["orient", "search_model", "search", "read", "work", "open_work", "report_gap", "give_answer"];

/// A turn that answers with words and no numbers.
fn answer(text: &str) -> Value {
    json!({ "calls": [{ "name": "give_answer", "args": { "text": text } }] })
}

/// Rosa, a person cleared for finance at confidential, who decides what Chaser proposes.
fn rosa(f: &Fixture, e: &mut Engine<'_>) -> Actor {
    let there = f.client().query_one("SELECT count(*) FROM sepia.actors WHERE id = 'rosa'", &[]).unwrap().get::<_, i64>(0) > 0;
    if there {
        return actors::current(&mut f.client(), &f.compiled.ontology, "rosa").unwrap();
    }
    f.actor(e, "rosa", "person", "confidential", &["finance"])
}

/// Chaser, read as a person may read it.
fn chaser_record(f: &Fixture, e: &mut Engine<'_>) -> Value {
    let rosa = rosa(f, e);
    let read = e.call(&rosa, "read", &json!({ "object": "Agent/chaser" }));
    assert!(read.get("error").is_none(), "{read}");
    read
}

fn value<'v>(read: &'v Value, name: &str) -> &'v Value {
    &read["values"]["values"].as_array().unwrap().iter().find(|v| v["name"] == name).unwrap_or_else(|| panic!("no value {name}: {read}"))["value"]
}

fn measure<'v>(read: &'v Value, name: &str) -> &'v Value {
    &read["measures"]["measures"].as_array().unwrap().iter().find(|m| m["name"] == name).unwrap_or_else(|| panic!("no measure {name}: {read}"))["value"]
}

// A known world that lasts

#[test]
fn a_second_run_starts_with_the_types_the_first_discovered() {
    let f = Fixture::new();
    let mut e = f.engine();
    let chaser = f.chaser(&mut e);
    f.script(json!([tool("read", json!({ "object": "Invoice/erp:500926" })), tool("read", json!({ "object": "Customer/erp:10095", "parts": ["identity"] })), answer("I read the invoice and its customer.")]));
    assert_eq!(f.run_chaser(&mut e, "Chase what's overdue for Hansa.")["state"], "answered");
    // The first run started with the core alone.
    assert_eq!(f.offered()[0], CORE);

    let kept = f.client().query("SELECT type, uses, discovered_in = last_used_in FROM sepia.known_types WHERE actor_id = 'chaser' ORDER BY discovered_at, type", &[]).unwrap();
    let kept: Vec<(String, i32, bool)> = kept.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
    let types: Vec<&str> = kept.iter().map(|(t, _, _)| t.as_str()).collect();
    assert_eq!(types.len(), 2, "{kept:?}");
    assert!(types.contains(&"Invoice") && types.contains(&"Customer"), "{kept:?}");
    assert!(kept.iter().all(|(_, uses, same)| *uses == 1 && *same), "{kept:?}");

    // The second starts knowing both, with their tools on its very first turn, and orient says so.
    let before = f.offered().len();
    f.script(json!([tool("orient", json!({})), answer("I know invoices and customers already.")]));
    assert_eq!(f.run_chaser(&mut e, "Check back on what you sent.")["state"], "answered");
    let first = &f.offered()[before];
    assert_eq!(first[..8], CORE);
    for tool in ["linked", "note", "check_again", "find_Invoice", "measure_Invoice", "Invoice_send_reminder", "find_Customer", "measure_Customer"] {
        assert!(first.iter().any(|t| t == tool), "{tool}: {first:?}");
    }
    let oriented = e.call(&chaser, "orient", &json!({}));
    assert_eq!(oriented["you"]["record"], "Agent/chaser");
    let known = oriented["you"]["known_types"].as_array().unwrap_or_else(|| panic!("{oriented}"));
    assert_eq!(known.len(), 2, "{oriented}");
    // Only Chaser's real runs keep anything.
    assert_eq!(f.client().query_one("SELECT count(*) FROM sepia.known_types WHERE actor_id <> 'chaser'", &[]).unwrap().get::<_, i64>(0), 0);
}

// Agents know themselves

/// Chaser proposed three reminders: a person approved the one on 12,400 EUR, it sent the 800 EUR one alone, and a
/// person declined the third, raised to 30,000 CHF so it needs one. Both writes were done, and only the 800 EUR invoice
/// has been paid since.
fn three_reminders(f: &Fixture, e: &mut Engine<'_>, chaser: &Actor) {
    let rosa = rosa(f, e);
    f.client().batch_execute("UPDATE objects.\"Invoice\" SET amount__amount = 30000 WHERE _id = 'erp:500927'").unwrap();
    let mut runs = Vec::new();
    for object in ["Invoice/erp:500925", "Invoice/erp:500926", "Invoice/erp:500927"] {
        let ran = e.call(chaser, "run_action", &json!({ "object": object, "action": "send_reminder", "params": {}, "reason": "It's overdue.", "key": object }));
        assert!(ran.get("error").is_none(), "{ran}");
        runs.push(ran["run"].as_i64().unwrap());
    }
    let (big, small, chf) = (runs[0], runs[1], runs[2]);
    for (run, decision) in [(big, "approve"), (chf, "decline")] {
        let decided = e.call(&rosa, "decide", &json!({ "id": run, "decision": decision, "note": "Checked." }));
        assert!(decided.get("error").is_none(), "{decided}");
    }
    let done = format!("UPDATE sepia.runs SET state = 'done', finished_at = now() - interval '2 days' WHERE id IN ({big}, {small})");
    f.client().batch_execute(&done).unwrap();
    f.client().batch_execute("UPDATE sepia.flags SET opened_at = now() - interval '5 days'; UPDATE sepia.flags SET closed_at = now() - interval '1 day' WHERE object_id = 'erp:500926'").unwrap();
}

// The guard

#[test]
fn a_known_type_the_agent_cant_read_any_more_drops_out_of_its_next_run_and_its_dossier() {
    let f = Fixture::new();
    let mut e = f.engine();
    f.chaser(&mut e);
    f.script(json!([tool("read", json!({ "object": "Invoice/erp:500926" })), tool("read", json!({ "object": "Customer/erp:10095", "parts": ["identity"] })), answer("Read.")]));
    assert_eq!(f.run_chaser(&mut e, "Chase what's overdue for Hansa.")["state"], "answered");
    // Finance is taken from it, so it can't read invoices any more.
    f.client().batch_execute("UPDATE sepia.actors SET compartments = '{}' WHERE id = 'chaser'").unwrap();

    let before = f.offered().len();
    f.script(json!([tool("orient", json!({})), answer("Oriented.")]));
    assert_eq!(f.run_chaser(&mut e, "Look around.")["state"], "answered");
    let offered = f.offered();
    assert!(offered[before].iter().any(|t| t == "find_Customer"), "{:?}", offered[before]);
    for turn in &offered[before..] {
        assert!(!turn.iter().any(|t| t.contains("Invoice")), "{turn:?}");
    }
    let sent: String = f.sent()["chat"].as_array().unwrap()[before..].iter().map(|r| r["tools"].to_string()).collect();
    assert!(!sent.contains("Invoice"), "an invoice is named to the model after finance was taken: {sent}");
    let oriented = f.client().query_one("SELECT result FROM sepia.session_steps WHERE tool = 'orient' ORDER BY session_id DESC LIMIT 1", &[]).unwrap().get::<_, Value>(0);
    assert_eq!(oriented["you"]["known_types"], json!(["Customer"]), "{oriented}");

    // Its dossier, read by someone who may read invoices, still shows only what the agent may read now.
    let read = chaser_record(&f, &mut e);
    assert_eq!(value(&read, "known_types"), "Customer");
    assert_eq!(value(&read, "dropped_types"), &Value::Null);
    let history = read["history"].to_string();
    assert!(!history.contains("\"type\":\"Invoice\""), "{history}");
    // The row stays, so it comes back if finance does.
    assert_eq!(f.client().query_one("SELECT count(*) FROM sepia.known_types WHERE type = 'Invoice'", &[]).unwrap().get::<_, i64>(0), 1);
}

#[test]
fn an_agents_own_record_counts_only_what_it_may_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let chaser = f.chaser(&mut e);
    three_reminders(&f, &mut e, &chaser);
    f.script(json!([tool("read", json!({ "object": "Invoice/erp:500926" })), answer("Read.")]));
    assert_eq!(f.run_chaser(&mut e, "Chase what's overdue for Hansa.")["state"], "answered");

    // The 3,000 CHF invoice is raised above Chaser, so its decision isn't Chaser's to count any more.
    f.client().batch_execute("UPDATE objects.\"Invoice\" SET _level = 2 WHERE _id = 'erp:500927'").unwrap();
    let own = e.call(&chaser, "read", &json!({ "object": "Agent/chaser" }));
    assert!(own.get("error").is_none(), "{own}");
    assert_eq!(measure(&own, "decision_count"), 2, "{own}");
    assert_eq!(own["measures"]["by_action"][0]["decision_count"], 2);
    assert_eq!(own["measures"]["by_action"][0]["declined_count"], 0);
    assert!(!own.to_string().contains("500927"), "{own}");
    // Rosa may read it, and sees all three.
    assert_eq!(measure(&chaser_record(&f, &mut e), "decision_count"), 3);

    // Through a model that may receive only public data, Chaser still reads itself, and its record names no invoice:
    // not a decision, not a signal it takes, not a type it knows. Its task is a person's words, so it stays as written.
    let url = f.model.url();
    let public = NewEndpoint { name: "public", url: &url, model: "fake-model", runs: "inside", highest_level: "public", compartments: &[], key_env: None, dimensions: None, closest_distance: Some(1.5) };
    sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &public).unwrap();
    f.script(json!([tool("read", json!({ "object": "Agent/chaser" })), answer("I read my own record.")]));
    let ended = f.run_chaser_on(&mut e, "public", "How have your proposals gone?");
    assert_eq!(ended["state"], "answered", "{ended}");
    let session = ended["session"].as_i64().unwrap();
    let read: Value = f.client().query_one("SELECT result FROM sepia.session_steps WHERE session_id = $1 AND tool = 'read'", &[&session]).unwrap().get(0);
    assert!(read.get("error").is_none(), "{read}");
    assert_eq!(measure(&read, "decision_count"), 0, "{read}");
    assert_eq!(value(&read, "level"), "public");
    let text = read.to_string();
    for hidden in ["Invoice", "500925", "send_reminder"] {
        assert!(!text.contains(hidden), "{hidden} shows in {text}");
    }
}
