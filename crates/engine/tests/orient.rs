//! The orientation and the tools that grow, on the unseen sample's model, with rows written by hand and a local server
//! shaped like a model's endpoint. An agent, the copilot and an MCP client each start with the core, and gain a type's
//! tools when they discover it. The guard's own cases, a type above the reader, are in `guard.rs`. Needs
//! `docker compose up` in `deploy/`.
//!
//! Hansa owes three overdue invoices: 12,400 EUR, 800 EUR and 3,000 CHF. A fourth is paid. Chaser chases them, and
//! three are waiting in its queue.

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
        let (name, dsn) = store::seeded("orient", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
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
        let endpoint = sepia_gateway::load(&mut self.client(), &self.compiled.ontology.levels, "main").unwrap().unwrap();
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

// The orientation

#[test]
fn an_agents_first_read_holds_its_task_limits_waiting_work_and_a_map_in_a_few_kilobytes() {
    let f = Fixture::new();
    let mut e = f.engine();
    let chaser = f.chaser(&mut e);
    let oriented = e.call(&chaser, "orient", &json!({}));
    assert!(oriented.get("error").is_none(), "{oriented}");
    let size = oriented.to_string().len();
    assert!(size < 5_000, "The orientation is {size} bytes: {oriented}");

    assert_eq!(oriented["task"], TASK);
    assert_eq!(oriented["you"]["id"], "chaser");
    assert_eq!(oriented["you"]["works_for"], "dana");
    assert_eq!(oriented["you"]["clearance"], json!({ "level": "internal", "compartments": ["finance"] }));
    // What it may do alone, and what needs a person, in words.
    let reminder = oriented["limits"]["actions"]["Invoice.send_reminder"].as_str().unwrap();
    assert!(reminder.contains("you may run it alone") && reminder.contains("otherwise a person approves it first"), "{reminder}");
    assert_eq!(oriented["limits"]["alone_per_day"]["most"], 20);
    assert!(oriented["limits"]["spend"].is_object(), "{oriented}");
    // Three invoices are waiting.
    assert_eq!(oriented["waiting"]["your_queue"]["records"], 3, "{oriented}");
    // The map: every type, what it means, how they link, their measures and what it may do.
    let types: Vec<&str> = oriented["map"]["types"].as_array().unwrap().iter().map(|t| t["type"].as_str().unwrap()).collect();
    assert_eq!(types, ["Customer", "Order", "Invoice"]);
    let invoice = &oriented["map"]["types"][2];
    assert_eq!(invoice["links"], json!({ "order": "Order", "customer": "Customer" }));
    assert_eq!(invoice["measures"], json!(["overdue_total", "overdue_count", "days_to_get_paid"]));
    assert_eq!(invoice["actions"], json!(["send_reminder"]));
    assert!(oriented["map"]["sepias_own_types"].as_array().unwrap().iter().any(|t| t["type"] == "Decision"), "{oriented}");

    // Asked about one type, it says all it may do with it, and which tools that gives.
    let detail = e.call(&chaser, "orient", &json!({ "type": "Invoice" }));
    assert_eq!(detail["your_tools_for_it"], json!(["find_Invoice", "measure_Invoice", "Invoice_send_reminder"]), "{detail}");
    assert_eq!(detail["properties"]["due_date"]["type"], "date");
}

#[test]
fn an_orientation_without_finance_names_no_invoice() {
    let f = Fixture::new();
    let mut e = f.engine();
    let clerk = f.actor(&mut e, "clerk", "agent", "internal", &[]);
    let oriented = e.call(&clerk, "orient", &json!({}));
    let text = oriented.to_string();
    let types: Vec<&str> = oriented["map"]["types"].as_array().unwrap().iter().map(|t| t["type"].as_str().unwrap()).collect();
    assert_eq!(types, ["Customer", "Order"]);
    for hidden in ["Invoice", "send_reminder", "overdue_total", "contact_email"] {
        assert!(!text.contains(hidden), "{hidden} is named in {text}");
    }
    assert_eq!(oriented["waiting"]["your_queue"]["records"], 0);
    // Asking about it reads the same as asking about a type that isn't there.
    let hidden = e.call(&clerk, "orient", &json!({ "type": "Invoice" }));
    assert_eq!(hidden["error"], "unknown_type");
    assert_eq!(hidden["fix"], e.call(&clerk, "orient", &json!({ "type": "Nothing" }))["fix"]);
}

// Tools that grow

#[test]
fn an_agent_reminds_alone_below_its_limit_and_asks_a_person_above_it_through_the_invoices_own_tool() {
    let f = Fixture::new();
    let mut e = f.engine();
    f.chaser(&mut e);
    f.script(json!([
        tool("read", json!({ "object": "Invoice/erp:500925" })),
        { "calls": [
            { "name": "Invoice_send_reminder", "args": { "object": "Invoice/erp:500925", "params": {}, "reason": "It's overdue." } },
            { "name": "Invoice_send_reminder", "args": { "object": "Invoice/erp:500926", "params": {}, "reason": "It's overdue." } },
        ] },
        { "text": "I sent one reminder, and a person decides the other." },
    ]));
    let ended = f.run_chaser(&mut e, "Chase what's overdue for Hansa.");
    assert_eq!(ended["state"], "answered", "{ended}");
    // Above its limit a person decides, and below it the reminder goes out alone, both on the record as runs.
    let runs = f.client().query("SELECT object_id, state, actor_id, reason, evidence FROM sepia.runs WHERE action = 'send_reminder' ORDER BY object_id", &[]).unwrap();
    let states: Vec<(String, String)> = runs.iter().map(|r| (r.get(0), r.get(1))).collect();
    assert_eq!(states, [("erp:500925".to_string(), "waiting".to_string()), ("erp:500926".to_string(), "pending".to_string())]);
    assert_eq!(runs[0].get::<_, String>(2), "chaser");
    assert_eq!(runs[0].get::<_, String>(3), "It's overdue.");
    let evidence: Value = runs[0].get(4);
    assert!(evidence["parts_read"].to_string().contains("Invoice/erp:500925"), "{evidence}");
    assert_eq!(f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'chaser' AND tool = 'run_action' AND outcome = 'ok'", &[]).unwrap().get::<_, i64>(0), 2);
}

#[test]
fn a_type_tool_is_refused_whatever_it_is_given_beyond_its_filters() {
    let f = Fixture::new();
    let mut e = f.engine();
    let chaser = f.chaser(&mut e);
    let asked = |e: &mut Engine<'_>, tool: &str, args: Value| e.call(&chaser, tool, &args);
    assert_eq!(asked(&mut e, "find_Invoice", json!({ "is_overdue": true }))["total"], 3);
    assert_eq!(asked(&mut e, "find_Invoice", json!({ "is_overdue": false }))["total"], 1);
    assert_eq!(asked(&mut e, "find_Invoice", json!({ "amount_at_least": { "amount": 1000, "currency": "EUR" }, "currency": "EUR" }))["total"], 1);
    assert_eq!(asked(&mut e, "find_Invoice", json!({ "due_date_at_most": "2026-10-02" }))["total"], 2);
    assert_eq!(asked(&mut e, "find_Invoice", json!({ "filter": "true" }))["error"], "unknown_filter");
    assert_eq!(asked(&mut e, "find_Invoice", json!({ "due_date_at_most": "soon" }))["error"], "bad_filter");
    // A value is only ever a value, never part of an expression.
    assert_eq!(asked(&mut e, "find_Invoice", json!({ "invoice_number": "500925\" || true || \"" }))["total"], 0);
    assert_eq!(asked(&mut e, "find_Invoice", json!({ "customer": "Order/erp:1" }))["error"], "bad_filter");
    assert_eq!(asked(&mut e, "find_Invoice", json!({ "sort": "1/0" }))["error"], "bad_sort");
    assert_eq!(asked(&mut e, "measure_Invoice", json!({ "name": "overdue_count" }))["value"], 3);
    assert_eq!(asked(&mut e, "measure_Invoice", json!({ "name": "count", "group_by": "order.customer" }))["error"], "bad_group");
    assert_eq!(asked(&mut e, "Invoice_send_reminder", json!({ "object": "Customer/erp:10095", "reason": "x", "key": "k" }))["error"], "wrong_type");
}

#[test]
fn the_copilot_gains_a_types_reads_and_never_its_actions() {
    let f = Fixture::new();
    let mut e = f.engine();
    let dana = f.actor(&mut e, "dana", "person", "confidential", &["finance"]);
    f.script(json!([
        tool("read", json!({ "object": "Invoice/erp:500925", "parts": ["identity"] })),
        { "text": "It's an invoice." },
    ]));
    let answered = reason::ask(&mut e, &dana, "What's this?", None);
    assert_eq!(answered["state"], "answered", "{answered}");
    let offered = f.offered();
    assert_eq!(offered[0], ["orient", "search_model", "search", "read", "work", "report_gap", "give_answer"]);
    assert!(offered[1].iter().any(|t| t == "find_Invoice") && offered[1].iter().any(|t| t == "measure_Invoice"), "{:?}", offered[1]);
    for acting in ["Invoice_send_reminder", "open_work", "note", "flag", "update_work"] {
        assert!(!offered[1].iter().any(|t| t == acting), "{acting}: {:?}", offered[1]);
    }
    // Its orientation says it only reads.
    let mut through = dana.clone();
    through.via = Some("session:1".to_string());
    let oriented = e.call(&through, "orient", &json!({}));
    assert_eq!(oriented["limits"]["reads_only"], true, "{oriented}");
    assert_eq!(oriented["map"]["types"][2]["actions_to_suggest"], json!(["send_reminder"]));
    assert_eq!(e.call(&through, "Invoice_send_reminder", &json!({ "object": "Invoice/erp:500926", "reason": "x", "key": "k" }))["error"], "unknown_tool");
}
