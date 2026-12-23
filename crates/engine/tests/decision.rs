//! The decision view, on the unseen sample's model, with rows written by hand: a reminder an agent
//! proposed, decided from one read that holds its before and after, its cited why, the context the action declares,
//! its impact and the record's history. And the guard: a decision on a record the reader can't read isn't there, and
//! evidence above them stays hidden. Needs `docker compose up` in `deploy/`.
//!
//! The agent's evidence is written here as the reasoning loop writes it (`reasoning.rs` checks the loop itself), so
//! each case can say exactly what the agent read.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const INVOICE: &str = "Invoice/erp:500925";
const OTHER: &str = "Invoice/erp:502253";
const ABOVE: &str = "Invoice/erp:600001";
const EMAIL: &str = "ap-dept@hansa.example";

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, city, country, payment_terms_days, blocked, contact_email) VALUES
    ('erp:10095', 'erp', 1, 1, 1, '10095', 'Hansa Antrieb AG', 'Hamburg', 'DE', 30, false, 'ap-dept@hansa.example');
INSERT INTO objects."Order" (_id, _source, _level, _first_sync, _last_change, order_number, status, ordered_on) VALUES
    ('erp:1', 'erp', 1, 1, 1, '1', 'delivered', '2026-08-20'),
    ('erp:2', 'erp', 1, 1, 1, '2', 'delivered', '2026-06-20'),
    ('erp:3', 'erp', 2, 1, 1, '3', 'delivered', '2026-06-20');
INSERT INTO objects."Invoice" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled) VALUES
    ('erp:500925', 'erp', 1, 1, 1, '500925', '2026-09-01', '2026-10-01', 12400.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:502253', 'erp', 1, 1, 1, '502253', '2026-07-01', '2026-08-01', 8000.00, 'EUR', 0.00, 'EUR', 'EUR', 2, false),
    ('erp:600001', 'erp', 2, 1, 1, '600001', '2026-07-01', '2026-08-01', 9000.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false);
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Invoice', 'customer', 'erp:500925', 'Customer', 'erp:10095'), ('Invoice', 'order', 'erp:500925', 'Order', 'erp:1'),
    ('Invoice', 'customer', 'erp:502253', 'Customer', 'erp:10095'), ('Invoice', 'order', 'erp:502253', 'Order', 'erp:2'),
    ('Invoice', 'customer', 'erp:600001', 'Customer', 'erp:10095'), ('Invoice', 'order', 'erp:600001', 'Order', 'erp:3'),
    ('Order', 'customer', 'erp:1', 'Customer', 'erp:10095'), ('Order', 'customer', 'erp:2', 'Customer', 'erp:10095'), ('Order', 'customer', 'erp:3', 'Customer', 'erp:10095');
INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source) VALUES
    (1, 'Invoice', 'erp:500925', 'invoice_number', NULL, '"500925"', 'erp'),
    (1, 'Invoice', 'erp:500925', 'dunning_level', NULL, '1', 'erp');
INSERT INTO sepia.flags (object_type, object_id, kind, rule, severity, level, compartments) VALUES
    ('Invoice', 'erp:500925', 'rule', 'overdue', 'medium', 1, '{finance}');
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let model = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/ontology.yaml")).unwrap();
        // Its reminder calls the mail system, so the mail profile comes with it.
        let mail = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/connectors/mail.yaml")).unwrap();
        let compiled = compile_full(&Inputs { ontology: model, bindings: None, connectors: vec![("mail".to_string(), mail)] })
            .unwrap_or_else(|outcome| panic!("unseen's model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("decision", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, engine: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &compartments, None).unwrap();
        engine.authenticate(&token).unwrap()
    }

    /// An agent acting through a reasoning loop's session, which is how its evidence counts as Sepia's own reading.
    fn agent(&self, engine: &mut Engine<'_>, id: &str, level: &str) -> Actor {
        let mut agent = self.actor(engine, id, "agent", level, &["finance"]);
        agent.via = Some(format!("session:{id}"));
        agent
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

/// A number the agent cites, as the loop keeps it: what it showed, and the part of the record it was read from.
fn fact(id: i64, object: &str, field: &str, value: Value, shown: &str) -> Value {
    json!({ "id": id, "value": value, "shown": shown, "source": { "call": format!("c{id}"), "tool": "read", "args": { "object": object }, "path": format!("/values/values/0/value"), "objects": [object], "part": format!("{object}#values.{field}") } })
}

/// The agent proposes a reminder on an invoice, with its reason, the numbers it cites and the parts it read.
fn propose(e: &mut Engine<'_>, agent: &Actor, object: &str, reason: &str, facts: Value, parts: Value, key: &str) -> i64 {
    let read_at: serde_json::Map<String, Value> = parts.as_array().unwrap().iter().map(|p| (p.as_str().unwrap().split('#').next().unwrap().to_string(), json!("2026-11-20 08:12:00+00"))).collect();
    let ran = e.call(agent, "run_action", &json!({ "object": object, "action": "send_reminder", "params": {}, "reason": reason, "key": key, "evidence": { "facts": facts, "parts_read": parts, "read_at": read_at } }));
    assert_eq!(ran["state"], "waiting", "{ran}");
    ran["run"].as_i64().unwrap()
}

fn view(e: &mut Engine<'_>, reader: &Actor, id: i64) -> Value {
    let seen = e.call(reader, "decision", &json!({ "id": id }));
    assert!(seen.get("error").is_none(), "{seen}");
    seen
}

fn change<'v>(seen: &'v Value, property: &str) -> &'v Value {
    seen["proposed"]["changes"].as_array().unwrap().iter().find(|c| c["property"] == property).unwrap_or_else(|| panic!("no change to {property}: {seen}"))
}

fn sent<'v>(seen: &'v Value, field: &str) -> &'v Value {
    let with = seen["proposed"]["sends"][0]["with"].as_array().unwrap_or_else(|| panic!("nothing sent: {seen}"));
    &with.iter().find(|w| w["name"] == field).unwrap_or_else(|| panic!("no {field} sent: {seen}"))["value"]
}

#[test]
fn how_many_earlier_decisions_were_looked_at_says_nothing_of_ones_the_reader_cant_see() {
    let f = Fixture::new();
    let mut e = f.engine();
    let chaser = f.agent(&mut e, "chaser", "internal");
    let fiona = f.actor(&mut e, "fiona", "person", "internal", &["finance"]);
    let marta = f.actor(&mut e, "marta", "person", "restricted", &["finance"]);
    let facts = json!([fact(1, INVOICE, "days_overdue", json!(57), "57")]);
    let parts = json!([format!("{INVOICE}#identity")]);
    let earlier = propose(&mut e, &chaser, INVOICE, "This bill is 57 days past due.", facts.clone(), parts.clone(), "k0");
    assert_eq!(e.call(&fiona, "decide", &json!({ "id": earlier, "decision": "decline" }))["state"], "declined");
    let id = propose(&mut e, &chaser, INVOICE, "This bill is 57 days past due, still.", facts, parts, "k1");
    // A hundred and twenty newer ones on an invoice above fiona, all refused by the other system.
    f.client()
        .batch_execute(&format!(
            "INSERT INTO sepia.runs (object_type, object_id, action, model_version, actor_id, run_key, params, reason, writer_level, writer_compartments, approvals_needed, state)
             SELECT object_type, 'erp:600001', action, model_version, actor_id, 'hidden-' || i, params, reason, writer_level, writer_compartments, approvals_needed, 'rejected'
             FROM sepia.runs, generate_series(1, 120) i WHERE id = {earlier}"
        ))
        .unwrap();
    // Fiona is told of the one she may see, as if the others weren't there.
    let seen = view(&mut e, &fiona, id);
    assert_eq!(seen["before"]["similar"]["looked_at"], 1, "{}", seen["before"]);
    assert_eq!(seen["before"]["similar"]["outcomes"], json!({ "declined": 1 }), "{}", seen["before"]);
    assert_eq!(seen["before"]["by_proposer"]["looked_at"], 1);
    // Marta may see them all, and is told of the newest hundred.
    let hers = view(&mut e, &marta, id);
    assert_eq!(hers["before"]["similar"]["looked_at"], 100, "{}", hers["before"]);
}

#[test]
fn a_reminder_is_decided_from_one_view_with_everything_it_needs() {
    let f = Fixture::new();
    let mut e = f.engine();
    let chaser = f.agent(&mut e, "chaser", "internal");
    let fiona = f.actor(&mut e, "fiona", "person", "internal", &["finance"]);
    let marta = f.actor(&mut e, "marta", "person", "restricted", &["finance"]);
    let facts = json!([
        fact(1, INVOICE, "days_overdue", json!(57), "57"),
        fact(2, INVOICE, "outstanding", json!({ "amount": 12400.0, "currency": "EUR" }), "12,400.00 EUR"),
    ]);
    let parts = json!([format!("{INVOICE}#identity"), format!("{INVOICE}#values"), "Customer/erp:10095#measures"]);
    // An earlier reminder on the same invoice, which fiona declined, for the history.
    let earlier = propose(&mut e, &chaser, INVOICE, "This bill is 57 days past due.", facts.clone(), parts.clone(), "k0");
    let declined = e.call(&fiona, "decide", &json!({ "id": earlier, "decision": "decline", "note": "They called, it's being paid." }));
    assert_eq!(declined["state"], "declined", "{declined}");
    let id = propose(&mut e, &chaser, INVOICE, "This bill is 57 days past due, with 12,400.00 EUR still open.", facts, parts, "k1");

    let seen = view(&mut e, &fiona, id);
    assert_eq!(seen["object"], format!("Decision/{id}"));
    assert_eq!(seen["record"]["object"], INVOICE);
    assert_eq!(seen["decision"]["proposed_by"], "chaser");
    assert_eq!(seen["decision"]["proposed_by_kind"], "agent");

    // What changes: the reminder's time and its message, before and after, and what's sent to the mail system.
    assert_eq!(change(&seen, "reminded_at")["before"], Value::Null, "{seen}");
    assert_eq!(change(&seen, "reminded_at")["after"], json!({ "when_done": true }));
    assert_eq!(change(&seen, "reminder_message_id")["after"], json!({ "from_answer": true }));
    assert_eq!(seen["proposed"]["sends"][0]["system"], "mail");
    assert_eq!(seen["proposed"]["sends"][0]["operation"], "payment_reminder");
    assert_eq!(sent(&seen, "invoice_number"), &json!("500925"));
    // The address it goes to is above fiona, so she sees that it's sent, never what it is.
    assert_eq!(sent(&seen, "to"), &json!({ "withheld": true }));

    // Why: the reason, each number with what it's about, the parts read with when, and the open signal.
    let reason = seen["why"]["reason"]["untrusted_text"].as_str().unwrap_or_else(|| panic!("{seen}"));
    assert!(reason.contains("12,400.00 EUR"), "{reason}");
    let cited = seen["why"]["facts"].as_array().unwrap();
    assert_eq!(cited.len(), 2, "{seen}");
    assert_eq!(cited[0]["field"], "days_overdue");
    assert_eq!(cited[0]["shown"], "57");
    assert_eq!(cited[0]["about"]["object"], INVOICE);
    assert_eq!(cited[0]["about"]["title"], "500925");
    let read = seen["why"]["read"].as_array().unwrap();
    assert_eq!(read.iter().map(|r| r["object"].clone()).collect::<Vec<_>>(), vec![json!(INVOICE), json!("Customer/erp:10095")], "{seen}");
    assert_eq!(read[0]["parts"], json!(["identity", "values"]));
    assert_eq!(read[0]["read_at"], "2026-11-20 08:12:00+00");
    assert_eq!(seen["why"]["signals"][0]["rule"], "overdue", "{seen}");

    // Context: what the action declares, read now at fiona's clearance.
    assert_eq!(seen["context"]["dunning_level"], json!(1), "{seen}");
    assert_eq!(seen["context"]["customer.name"], "Hansa Antrieb AG");
    assert_eq!(seen["context"]["customer.contact_email"], json!({ "withheld": true }));

    // Impact: the money, that it can't be undone, where it goes, and that fiona decides it alone.
    assert_eq!(seen["impact"]["amount"]["currency"], "EUR", "{seen}");
    assert_eq!(seen["impact"]["undo"], "irreversible");
    assert_eq!(seen["impact"]["sends_to"], "mail.payment_reminder");
    assert_eq!(seen["impact"]["approvals"]["you_can_decide"], true);
    assert_eq!(seen["impact"]["approvals"]["still_needed"], 1);

    // Before: the earlier reminder in the record's history, and how reminders like it went.
    let events = seen["before"]["events"].as_array().unwrap();
    assert!(events.iter().any(|e| e["kind"] == "decided" && e["decision"] == "declined" && e["run"] == earlier), "{seen}");
    assert!(events.iter().all(|e| e["run"] != id), "this decision isn't its own history");
    assert_eq!(seen["before"]["similar"]["outcomes"]["declined"], 1, "{seen}");
    assert_eq!(seen["before"]["by_proposer"]["looked_at"], 1);
    assert!(!seen.to_string().contains(EMAIL), "the address never reaches fiona");

    // Someone cleared for the address sees it, in what's sent and in the context.
    let full = view(&mut e, &marta, id);
    assert_eq!(sent(&full, "to"), &json!(EMAIL));
    assert_eq!(full["context"]["customer.contact_email"], EMAIL);

    // She decides it from the view, and the view then says it's on its way.
    let decided = e.call(&fiona, "decide", &json!({ "id": id, "decision": "approve" }));
    assert_eq!(decided["state"], "pending", "{decided}");
    let after = view(&mut e, &fiona, id);
    assert_eq!(after["decision"]["state"], "pending");
    assert!(after["impact"]["approvals"].get("you_can_decide").is_none(), "{after}");
    assert_eq!(after["impact"]["approvals"]["approved_by"], json!(["fiona"]));

    // The view is a person's.
    assert_eq!(e.call(&chaser, "decision", &json!({ "id": id }))["error"], "people_only");
}

#[test]
fn guard_a_decision_on_a_record_the_reader_cant_read_isnt_there() {
    let f = Fixture::new();
    let mut e = f.engine();
    let auditor = f.agent(&mut e, "auditor", "confidential");
    let fiona = f.actor(&mut e, "fiona", "person", "internal", &["finance"]);
    let clerk = f.actor(&mut e, "clara", "person", "internal", &[]);
    let above = propose(&mut e, &auditor, ABOVE, "Invoice 600001 is overdue.", json!([]), json!([format!("{ABOVE}#values")]), "a1");
    let below = propose(&mut e, &auditor, INVOICE, "Invoice 500925 is overdue.", json!([]), json!([format!("{INVOICE}#values")]), "a2");

    // A decision about a record fiona can't read looks the same as one that doesn't exist, by number or as an object.
    let missing = e.call(&fiona, "decision", &json!({ "id": 999_999 }));
    assert_eq!(missing["error"], "not_found", "{missing}");
    for args in [json!({ "id": above }), json!({ "object": format!("Decision/{above}") })] {
        let seen = e.call(&fiona, "decision", &args);
        assert_eq!(seen["error"], missing["error"], "{seen}");
        assert_eq!(seen["message"], missing["message"], "{seen}");
        assert!(!seen.to_string().contains("erp:600001"), "{seen}");
    }
    // Someone who can't read invoices at all sees neither.
    for id in [above, below] {
        assert_eq!(e.call(&clerk, "decision", &json!({ "id": id }))["message"], missing["message"]);
    }
    // And the one fiona may see says nothing of the other, though both are on the same customer.
    let seen = view(&mut e, &fiona, below);
    assert!(!seen.to_string().contains("erp:600001"), "{seen}");
    assert!(seen["impact"]["also_open"].as_array().unwrap().is_empty(), "{seen}");
}

#[test]
fn guard_evidence_above_the_reader_stays_hidden() {
    let f = Fixture::new();
    let mut e = f.engine();
    let chaser = f.agent(&mut e, "chaser", "internal");
    let auditor = f.agent(&mut e, "auditor", "confidential");
    let fiona = f.actor(&mut e, "fiona", "person", "internal", &["finance"]);
    let marta = f.actor(&mut e, "marta", "person", "restricted", &["finance"]);

    // An agent cleared above fiona wrote this one: its reason and evidence need its clearance, so she sees neither.
    let secret = "Its sister invoice is above you";
    let high = propose(&mut e, &auditor, INVOICE, secret, json!([fact(1, ABOVE, "days_overdue", json!(118), "118")]), json!([format!("{ABOVE}#values"), format!("{INVOICE}#values")]), "h1");
    let seen = view(&mut e, &fiona, high);
    assert_eq!(seen["why"]["reason"], json!({ "withheld": true }), "{seen}");
    assert_eq!(seen["why"]["evidence"], json!({ "withheld": true }), "{seen}");
    assert!(seen["why"].get("facts").is_none() && seen["why"].get("read").is_none(), "{seen}");
    let text = seen.to_string();
    assert!(!text.contains(secret) && !text.contains("erp:600001") && !text.contains("\"118\""), "{text}");
    // What she may read of the decision itself is still there to decide on, and she declines it.
    assert_eq!(seen["impact"]["approvals"]["you_can_decide"], true);
    assert_eq!(e.call(&fiona, "decide", &json!({ "id": high, "decision": "decline" }))["state"], "declined");

    // An agent at fiona's clearance read two invoices, and one of them has since been raised above her.
    let id = propose(
        &mut e,
        &chaser,
        INVOICE,
        "This bill is 57 days past due, and another of theirs is 118 days past due.",
        json!([fact(1, INVOICE, "days_overdue", json!(57), "57"), fact(2, OTHER, "days_overdue", json!(118), "118")]),
        json!([format!("{INVOICE}#values"), format!("{OTHER}#values"), format!("{OTHER}#signals")]),
        "c1",
    );
    assert_eq!(view(&mut e, &fiona, id)["why"]["facts"].as_array().unwrap().len(), 2, "both readable, both shown");
    f.client().batch_execute(r#"UPDATE objects."Invoice" SET _level = 2 WHERE _id = 'erp:502253'"#).unwrap();
    let seen = view(&mut e, &fiona, id);
    // The number read from it is withheld, and so is the reason that holds it. The record isn't named or counted.
    let cited = seen["why"]["facts"].as_array().unwrap();
    assert_eq!(cited[0]["field"], "days_overdue");
    assert_eq!(cited[1], json!({ "id": 2, "withheld": true }), "{seen}");
    assert_eq!(seen["why"]["reason"], json!({ "withheld": true }));
    assert_eq!(seen["why"]["read"].as_array().unwrap().len(), 1, "{seen}");
    let text = seen.to_string();
    assert!(!text.contains("erp:502253") && !text.contains("\"502253\"") && !text.contains("\"118\""), "{text}");
    // Someone cleared for it sees all of it.
    let full = view(&mut e, &marta, id);
    assert_eq!(full["why"]["facts"][1]["shown"], "118", "{full}");
    assert_eq!(full["why"]["read"].as_array().unwrap().len(), 2);
    assert!(full["why"]["reason"]["untrusted_text"].as_str().unwrap().contains("118"));
}
