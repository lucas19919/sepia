//! Possible matches across types, confirmed as links, and evidence clearance per path, against real Postgres,
//! with a small model of list entries, firms, the parties who hold stakes in them and orders, and rows written by hand,
//! so nothing here knows the samples' businesses. Needs `docker compose up` in `deploy/`.
//!
//! An order is exposed when its firm is listed, or a listed party holds half of it or more. Parties and their stakes are
//! confidential and only for screening, so the rule reads more than internal staff may. Order o1's firm f1 is listed (a
//! path through firms and entries only); party p1, who is listed, holds 60% of order o2's firm f2 (a path through a
//! stake and a party). Entry e3 may be firm f3, which order o3 is with, and entry e4 may be party p2. Nadia is cleared
//! for confidential and screening, Carl for confidential without screening, Tom for internal, and watcher is an agent
//! cleared as Nadia is.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::check::Checker;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [screening]
object_types:
  Entry:
    meaning: "An entry on a list of parties nobody may deal with."
    title: name
    key_properties: [name]
    properties:
      name: { type: string, required: true, meaning: "The name listed." }
    links:
      firm:
        to: Firm
        cardinality: one
        inverse: entries
        meaning: "The firm the entry is about."
      party:
        to: Party
        cardinality: one
        inverse: entries
        meaning: "The party the entry is about."
    security:
      read: { level: internal }
  Firm:
    meaning: "A firm we deal with."
    title: name
    key_properties: [name]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
    links:
      holder:
        to: Party
        cardinality: one
        inverse: holdings
        meaning: "The party who holds the firm."
    functions:
      listed:
        returns: boolean
        expression: "count(entries) > 0"
        meaning: "The firm is listed."
      exposed:
        returns: boolean
        expression: "listed || stakes.exists(s, s.percent >= 50 && s.party.listed)"
        meaning: "The firm is listed, or a listed party holds half or more of it."
    security:
      read: { level: internal }
  Party:
    meaning: "A person who holds firms."
    title: name
    key_properties: [name]
    properties:
      name: { type: string, required: true, meaning: "Their name." }
      passport: { type: string, search: exact, meaning: "Their passport number, only for those who screen parties." }
    functions:
      listed:
        returns: boolean
        expression: "count(entries) > 0"
        meaning: "The party is listed."
    security:
      read: { level: confidential, compartments: [screening] }
      properties:
        passport: { level: confidential, compartments: [screening] }
  Stake:
    meaning: "A party's stake in a firm."
    title: label
    key_properties: [percent]
    properties:
      label: { type: string, required: true, meaning: "Who holds what." }
      percent: { type: decimal, unit: percent, required: true, meaning: "How much of the firm the party holds." }
    links:
      party:
        to: Party
        cardinality: one
        inverse: stakes
        meaning: "The party who holds the stake."
      firm:
        to: Firm
        cardinality: one
        inverse: stakes
        meaning: "The firm the stake is in."
    security:
      read: { level: confidential, compartments: [screening] }
  Order:
    meaning: "An order with a firm."
    title: label
    key_properties: [label]
    properties:
      label: { type: string, required: true, meaning: "Which order." }
      amount: { type: decimal, meaning: "What the order is worth." }
    links:
      firm:
        to: Firm
        cardinality: one
        inverse: orders
        meaning: "The firm the order is with."
    rules:
      exposed_order:
        kind: flag
        when: "firm.exposed == true"
        severity: high
        value: "amount"
        meaning: "The order is with a listed firm, or one a listed party holds."
    security:
      read: { level: internal }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Entry" (_id, _level, _first_sync, _last_change, name) VALUES
    ('list:e1', 1, 1, 1, 'NORTHWIND TRADING'), ('list:e2', 1, 1, 1, 'Pavel GRAY'), ('list:e3', 1, 1, 1, 'SOUTHGATE HOLDINGZ'), ('list:e4', 1, 1, 1, 'Mira SOLLE');
INSERT INTO objects."Firm" (_id, _level, _first_sync, _last_change, name) VALUES
    ('erp:f1', 1, 1, 1, 'Northwind Trading'), ('erp:f2', 1, 1, 1, 'Eastbay Shipping'), ('erp:f3', 1, 1, 1, 'Southgate Holdings');
INSERT INTO objects."Party" (_id, _level, _first_sync, _last_change, name, passport) VALUES
    ('erp:p1', 2, 1, 1, 'Pavel Gray', 'X1234567'), ('erp:p2', 2, 1, 1, 'Mira Sole', 'Y7654321');
INSERT INTO objects."Stake" (_id, _level, _first_sync, _last_change, label, percent) VALUES
    ('erp:s1', 2, 1, 1, 'Pavel Gray in Eastbay Shipping', 60);
INSERT INTO objects."Order" (_id, _level, _first_sync, _last_change, label, amount) VALUES
    ('erp:o1', 1, 1, 1, 'Order one', 100), ('erp:o2', 1, 1, 1, 'Order two', 250), ('erp:o3', 1, 1, 1, 'Order three', 40);
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Entry', 'firm', 'list:e1', 'Firm', 'erp:f1'),
    ('Entry', 'party', 'list:e2', 'Party', 'erp:p1'),
    ('Firm', 'holder', 'erp:f2', 'Party', 'erp:p1'),
    ('Stake', 'party', 'erp:s1', 'Party', 'erp:p1'),
    ('Stake', 'firm', 'erp:s1', 'Firm', 'erp:f2'),
    ('Order', 'firm', 'erp:o1', 'Firm', 'erp:f1'),
    ('Order', 'firm', 'erp:o2', 'Firm', 'erp:f2'),
    ('Order', 'firm', 'erp:o3', 'Firm', 'erp:f3');
INSERT INTO sepia.matches (id, from_type, link, from_id, to_type, to_id, score, reasons, found_sync, seen_sync) VALUES
    (1, 'Entry', 'firm', 'list:e3', 'Firm', 'erp:f3', 0.66, '[{"kind": "name", "from": "name", "to": "name", "how": "similar", "alike": 0.94, "weight": 0.66}]', 1, 1),
    (2, 'Entry', 'party', 'list:e4', 'Party', 'erp:p2', 0.65, '[{"kind": "name", "from": "name", "to": "name", "how": "similar", "alike": 0.93, "weight": 0.65}]', 1, 1);
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("matches", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn };
        f.refresh();
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn refresh(&self) -> Value {
        // As the worker does: running the checker works out what each function and rule reads, and so what it needs.
        let checker = Checker::new(&self.compiled.ontology, None, &self.compiled.profiles);
        checker.run();
        sepia_actions::flags::refresh(&mut self.client(), &self.compiled, &checker, None).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, kind: &str, level: &str, screening: bool) -> Actor {
        let compartments = if screening { vec!["screening".to_string()] } else { Vec::new() };
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &compartments, None).unwrap();
        e.authenticate(&token).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

/// The orders a reader sees the exposure signal on, as `flags` lists them and as its counts count them.
fn exposed(e: &mut Engine<'_>, reader: &Actor) -> (BTreeSet<String>, i64) {
    let listed = e.call(reader, "flags", &json!({ "type": "Order", "rule": "exposed_order" }));
    let seen = listed["flags"].as_array().unwrap_or_else(|| panic!("{listed}")).iter().map(|f| f["object"].as_str().unwrap().to_string()).collect();
    let counts = e.call(reader, "flags", &json!({ "type": "Order", "counts": true }));
    let counted = counts["counts"].as_array().unwrap().iter().filter(|c| c["rule"] == "exposed_order").map(|c| c["open"].as_i64().unwrap()).sum();
    (seen, counted)
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn queue(e: &mut Engine<'_>, reader: &Actor) -> Vec<i64> {
    let q = e.call(reader, "decisions", &json!({ "kind": "match" }));
    q["choices"].as_array().unwrap_or_else(|| panic!("{q}")).iter().map(|c| c["opens"]["match"].as_i64().unwrap()).collect()
}

#[test]
fn a_hit_shows_at_its_paths_clearance_even_when_its_rule_reads_more_and_one_through_an_unreadable_path_is_neither_shown_nor_counted() {
    let f = Fixture::new();
    let mut e = f.engine();
    let nadia = f.actor(&mut e, "nadia", "person", "confidential", true);
    let carl = f.actor(&mut e, "carl", "person", "confidential", false);
    let tom = f.actor(&mut e, "tom", "person", "internal", false);

    // The signals keep the path that explains them, at the path's clearance.
    let mut client = f.client();
    let stored: Vec<(String, i32, Vec<String>, Value)> = client
        .query("SELECT object_id, level, compartments, evidence FROM sepia.flags WHERE rule = 'exposed_order' AND closed_at IS NULL ORDER BY object_id", &[])
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
        .collect();
    assert_eq!(stored.len(), 2, "{stored:?}");
    let (o1, o2) = (&stored[0], &stored[1]);
    assert_eq!((o1.0.as_str(), o1.1, o1.2.is_empty()), ("erp:o1", 1, true), "o1's path runs through firms and entries, all internal: {o1:?}");
    assert_eq!(o1.3["path"].as_array().unwrap().iter().map(|s| s["object"].as_str().unwrap()).collect::<Vec<_>>(), ["Order/erp:o1", "Firm/erp:f1", "Entry/list:e1"]);
    assert_eq!((o2.0.as_str(), o2.1, o2.2.clone()), ("erp:o2", 2, vec!["screening".to_string()]), "o2's runs through a party: {o2:?}");

    // Nadia sees both; Tom sees the one whose path he may read, though the rule reads parties, and not the other, which
    // isn't counted either. Carl, cleared for confidential but not screening, sees only o1 as well.
    assert_eq!(exposed(&mut e, &nadia), (set(&["Order/erp:o1", "Order/erp:o2"]), 2));
    assert_eq!(exposed(&mut e, &tom), (set(&["Order/erp:o1"]), 1));
    assert_eq!(exposed(&mut e, &carl), (set(&["Order/erp:o1"]), 1));
    let listed = e.call(&tom, "flags", &json!({ "type": "Order", "rule": "exposed_order" }));
    assert_eq!(listed["flags"][0]["path"][2]["object"], "Entry/list:e1", "{listed}");

    // The record's own read agrees: o1 shows its signal with its path, and o2 none.
    let o1_read = e.call(&tom, "read", &json!({ "object": "Order/erp:o1", "parts": ["signals"] }));
    assert_eq!(o1_read["signals"]["open"][0]["rule"], "exposed_order", "{o1_read}");
    assert_eq!(o1_read["signals"]["open"][0]["path"][1]["object"], "Firm/erp:f1", "{o1_read}");
    let o2_read = e.call(&tom, "read", &json!({ "object": "Order/erp:o2", "parts": ["signals"] }));
    assert_eq!(o2_read["signals"]["open"], json!([]), "{o2_read}");
    let text = o2_read.to_string();
    assert!(!text.contains("erp:p1") && !text.contains("Pavel"), "nothing of the party reaches Tom: {text}");

    // A reader without screening sees neither a party's passport nor the hit through them.
    let passport = e.call(&carl, "read", &json!({ "object": "Party/erp:p1" }));
    assert!(passport.get("error").is_some(), "{passport}");
    assert!(!passport.to_string().contains("X1234567"));
    let firm = e.call(&carl, "query", &json!({ "type": "Firm", "ids": ["erp:f2"], "fields": ["exposed"] }));
    assert_eq!(firm["records"][0]["fields"]["exposed"], json!({ "withheld": true }), "{firm}");
    let firm = e.call(&nadia, "query", &json!({ "type": "Firm", "ids": ["erp:f2"], "fields": ["exposed", "holder.passport"] }));
    assert_eq!(firm["records"][0]["fields"]["exposed"], true, "{firm}");
    assert_eq!(firm["records"][0]["fields"]["holder.passport"], "X1234567", "{firm}");
}

/// What's at stake on a hit, the rule's `value`, shows on a hit the reader sees through its path, though the rule reads
/// more than they may, and a hit they don't see adds nothing to what they're shown.
#[test]
fn a_rules_value_shows_on_a_hit_seen_through_its_path_and_one_unseen_counts_for_nothing() {
    let f = Fixture::new();
    let mut e = f.engine();
    let nadia = f.actor(&mut e, "nadia", "person", "confidential", true);
    let tom = f.actor(&mut e, "tom", "person", "internal", false);
    let value_of = |listed: &Value, object: &str| -> Value {
        listed["flags"].as_array().unwrap_or_else(|| panic!("{listed}")).iter().find(|f| f["object"] == object).map(|f| f["value"].clone()).unwrap_or(Value::Null)
    };
    let summed = |counts: &Value| -> (Value, Value) {
        let c = counts["counts"].as_array().unwrap_or_else(|| panic!("{counts}")).iter().find(|c| c["rule"] == "exposed_order").cloned().unwrap_or_default();
        (c["value"].clone(), c["valued"].clone())
    };

    // Tom sees o1's hit through firms and entries, and what's at stake on it, o1's amount, which he may read.
    let listed = e.call(&tom, "flags", &json!({ "type": "Order", "rule": "exposed_order" }));
    assert_eq!(value_of(&listed, "Order/erp:o1"), json!(100), "{listed}");
    let counts = e.call(&tom, "flags", &json!({ "type": "Order", "counts": true }));
    assert_eq!(summed(&counts), (json!(100.0), json!(1)), "{counts}");
    // o2's hit runs through a party he can't read, so its 250 is neither shown nor added in.
    for reply in [&listed, &counts] {
        assert!(!reply.to_string().contains("250") && !reply.to_string().contains("350"), "{reply}");
    }
    // Nadia sees both, and both amounts.
    let listed = e.call(&nadia, "flags", &json!({ "type": "Order", "rule": "exposed_order" }));
    assert_eq!((value_of(&listed, "Order/erp:o1"), value_of(&listed, "Order/erp:o2")), (json!(100), json!(250)), "{listed}");
    assert_eq!(summed(&e.call(&nadia, "flags", &json!({ "type": "Order", "counts": true }))), (json!(350.0), json!(2)));
}

#[test]
fn a_possible_match_shows_only_to_someone_who_may_read_both_records_and_only_a_person_confirms_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let nadia = f.actor(&mut e, "nadia", "person", "confidential", true);
    let tom = f.actor(&mut e, "tom", "person", "internal", false);
    let watcher = f.actor(&mut e, "watcher", "agent", "confidential", true);

    // Nadia may read both records of each; Tom can't read parties, so the match with one isn't there for him at all.
    assert_eq!(queue(&mut e, &nadia), vec![1, 2]);
    assert_eq!(queue(&mut e, &tom), vec![1]);
    let hidden = e.call(&tom, "possible_match", &json!({ "id": 2 }));
    assert_eq!(hidden["error"], "not_found", "{hidden}");
    assert!(!hidden.to_string().contains("Mira"));
    let counts = e.call(&tom, "decisions", &json!({}));
    assert_eq!(counts["kinds"]["match"], 1, "a match he can't see isn't counted: {counts}");
    let shown = e.call(&tom, "possible_match", &json!({ "id": 1 }));
    assert_eq!(shown["records"][1]["object"], "Firm/erp:f3", "{shown}");
    assert_eq!(shown["you_can_decide"], true);

    // Only a person confirms or rejects one, never an agent, and confirming says why.
    for decision in ["confirm", "reject"] {
        let refused = e.call(&watcher, "decide_match", &json!({ "id": 1, "decision": decision, "note": "Looks the same." }));
        assert_eq!(refused["error"], "people_only", "{refused}");
    }
    assert_eq!(e.call(&watcher, "possible_match", &json!({ "id": 1 }))["you_can_decide"], false);
    let no_note = e.call(&nadia, "decide_match", &json!({ "id": 1, "decision": "confirm" }));
    assert_eq!(no_note["error"], "missing_argument", "{no_note}");
    let not_his = e.call(&tom, "decide_match", &json!({ "id": 2, "decision": "confirm", "note": "Same person." }));
    assert_eq!(not_his["error"], "not_found", "{not_his}");
    let mut client = f.client();
    assert_eq!(client.query_one("SELECT count(*) FROM sepia.matches WHERE state <> 'open'", &[]).unwrap().get::<_, i64>(0), 0);

    // Tom confirms the one he may read. It becomes the link, with who and why, and screening follows it at once: o3 is
    // exposed now, and Tom sees it, since its path runs through firms and entries.
    let done = e.call(&tom, "decide_match", &json!({ "id": 1, "decision": "confirm", "note": "Same firm; the list misspells it." }));
    assert_eq!(done["state"], "confirmed", "{done}");
    assert_eq!(client.query_one("SELECT count(*) FROM sepia.links WHERE from_type = 'Entry' AND link = 'firm' AND from_id = 'list:e3' AND to_id = 'erp:f3'", &[]).unwrap().get::<_, i64>(0), 1);
    let (by, note): (String, String) = client.query_one("SELECT decided_by, note FROM sepia.matches WHERE id = 1", &[]).map(|r| (r.get(0), r.get(1))).unwrap();
    assert_eq!((by.as_str(), note.as_str()), ("tom", "Same firm; the list misspells it."));
    assert!(exposed(&mut e, &tom).0.contains("Order/erp:o3"));
    let firm = e.call(&tom, "read", &json!({ "object": "Firm/erp:f3", "parts": ["identity"] }));
    assert_eq!(firm["identity"]["confirmed_matches"][0]["by"], "tom", "{firm}");
    assert_eq!(queue(&mut e, &tom), Vec::<i64>::new());
    let again = e.call(&nadia, "decide_match", &json!({ "id": 1, "decision": "reject" }));
    assert_eq!(again["error"], "already_decided", "{again}");

    // Nadia rejects the other, and it's never suggested again.
    let rejected = e.call(&nadia, "decide_match", &json!({ "id": 2, "decision": "reject", "note": "Different people." }));
    assert_eq!(rejected["state"], "rejected", "{rejected}");
    assert_eq!(queue(&mut e, &nadia), Vec::<i64>::new());
    assert_eq!(client.query_one("SELECT count(*) FROM sepia.links WHERE from_type = 'Entry' AND link = 'party'", &[]).unwrap().get::<_, i64>(0), 1);
    let audited = client.query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'decide_match'", &[]).map(|r| r.get::<_, i64>(0)).unwrap_or(-1);
    assert!(audited >= 5, "every decision, refused or not, is in the audit log: {audited}");
}
