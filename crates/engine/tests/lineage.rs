//! Lineage in Build's Sources: the synced tables, the model's staged transforms and the types
//! they fill, with each step's rows, time, checks and drift. Against real Postgres, with what the syncs keep written by
//! hand, and the model's `transforms.yaml` in a folder of the test's own. Needs `docker compose up` in `deploy/`.
//!
//! Rosa may manage everything and has Build. Dana has Build too, but isn't cleared for `finance`, so the invoices' table,
//! their step and Invoice are withheld from her, and nothing of them is counted. Clara is a clerk without Build, and
//! lineage is refused to her. A failed check holds the invoices' step, which arrives in Rosa's Decisions.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, lineage, manager};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::path::PathBuf;

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [finance]
object_types:
  Customer:
    meaning: "Someone who buys from us."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Their name." }
    security:
      read: { level: internal }
  Order:
    meaning: "Something a customer ordered."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      value: { type: decimal, meaning: "What it's worth." }
    security:
      read: { level: internal }
  Invoice:
    meaning: "A bill we sent."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
    security:
      read: { level: internal, compartments: [finance] }
"#;

const BINDINGS: &str = r#"
language: "0.1"
sources:
  erp: { connector: postgres }
bindings:
  - object_type: Customer
    from: erp.public.kd_st
    source_key: kdnr
    columns:
      name: nm1
  - object_type: Order
    source: erp
    query: SELECT * FROM transforms.orders
    source_key: belnr
    columns:
      number: { sql: "CAST(belnr AS VARCHAR)" }
      value: { sql: "value_ct / 100.0" }
  - object_type: Invoice
    source: erp
    query: SELECT * FROM transforms.invoices
    source_key: rgnr
    columns:
      number: { sql: "CAST(rgnr AS VARCHAR)" }
"#;

const TRANSFORMS: &str = r#"
transforms:
  - name: order_values
    inputs: [erp.public.auf_p]
    sql: SELECT belnr, sum(mng * pr_ct) AS value_ct FROM erp.public.auf_p GROUP BY belnr
    checks: [{ unique: belnr }]
  - name: orders
    inputs: [erp.public.auf_k, order_values]
    sql: SELECT k.*, v.value_ct FROM erp.public.auf_k k LEFT JOIN order_values v USING (belnr)
  - name: invoices
    inputs: [erp.public.rg_k]
    sql: SELECT * FROM erp.public.rg_k WHERE secret_col IS NOT NULL
    checks: [{ unique: rgnr }]
  - name: unused
    inputs: [erp.public.staff]
    sql: SELECT * FROM erp.public.staff
"#;

/// Two syncs. At the last, `orders` drifted (a column nothing reads was added) and `invoices` failed its check, so
/// Invoice kept the rows it had at the first.
const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version, started_at, stats) VALUES
  ('{version}', now() - interval '2 hours', '{"tables": {"erp.public.kd_st": 40, "erp.public.auf_k": 300, "erp.public.auf_p": 900, "erp.public.rg_k": 777, "erp.public.staff": 9},
     "types": {"Customer": {"seen": 40}, "Order": {"seen": 300}, "Invoice": {"seen": 7770}}}'),
  ('{version}', now() - interval '1 hour', '{"tables": {"erp.public.kd_st": 41, "erp.public.auf_k": 301, "erp.public.auf_p": 903, "erp.public.rg_k": 778, "erp.public.staff": 9},
     "types": {"Customer": {"seen": 41}, "Order": {"seen": 301}}}');
INSERT INTO sepia.transform_runs (sync_id, step, state, why, reason, rows, millis, checks, drift, ran_at) VALUES
  (1, 'order_values', 'done', NULL, NULL, 299, 12, '[{"check": "unique: belnr", "ok": true}]', '[]', now() - interval '2 hours'),
  (1, 'orders', 'done', NULL, NULL, 300, 20, '[]', '[]', now() - interval '2 hours'),
  (1, 'invoices', 'done', NULL, NULL, 7770, 30, '[{"check": "unique: rgnr", "ok": true}]', '[]', now() - interval '2 hours'),
  (1, 'unused', 'done', NULL, NULL, 9, 1, '[]', '[]', now() - interval '2 hours'),
  (2, 'order_values', 'done', NULL, NULL, 300, 11, '[{"check": "unique: belnr", "ok": true}]', '[]', now() - interval '1 hour'),
  (2, 'orders', 'drift', NULL, NULL, 301, 21, '[]', '[{"input": "erp.public.auf_k", "column": "fax", "change": "added", "read": false}]', now() - interval '1 hour'),
  (2, 'invoices', 'held', 'check', 'unique: rgnr failed (3 repeats).', 778, 31, '[{"check": "unique: rgnr", "ok": false, "found": 3}]',
     '[{"input": "erp.public.rg_k", "column": "secret_col", "change": "retyped", "was": "INTEGER", "now": "VARCHAR", "read": true}]', now() - interval '1 hour'),
  (2, 'unused', 'done', NULL, NULL, 9, 1, '[]', '[]', now() - interval '1 hour');
INSERT INTO sepia.roles (id, name, spaces) VALUES ('data', 'Looks after the data', '{build,explore}'), ('desk', 'Works the desk', '{explore}') ON CONFLICT (id) DO NOTHING;
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    dir: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: Some(BINDINGS.to_string()), connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("lineage", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let dir = std::env::temp_dir().join(format!("{name}-model"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ontology.yaml"), MODEL).unwrap();
        std::fs::write(dir.join("bindings.yaml"), BINDINGS).unwrap();
        std::fs::write(dir.join("transforms.yaml"), TRANSFORMS).unwrap();
        Self { compiled, name, dsn, dir }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn worker(&self) -> manager::Worker {
        manager::Worker { program: PathBuf::from("sepia-worker"), python: None, store: self.dsn.clone(), model_dir: self.dir.clone() }
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str], role: Option<&str>) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &compartments, None).unwrap();
        if let Some(role) = role {
            self.client().execute("UPDATE sepia.actors SET role = $2 WHERE id = $1", &[&id, &role]).unwrap();
        }
        e.authenticate(&token).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        store::drop(&self.name);
    }
}

fn node<'v>(reply: &'v Value, id: &str) -> &'v Value {
    reply["nodes"].as_array().unwrap().iter().find(|n| n["id"] == id).unwrap_or_else(|| panic!("no {id} in {reply}"))
}

fn ids(reply: &Value) -> Vec<String> {
    let mut ids: Vec<String> = reply["nodes"].as_array().unwrap().iter().map(|n| n["id"].as_str().unwrap().to_string()).collect();
    ids.sort();
    ids
}

#[test]
fn lineage_shows_each_reader_only_what_fills_a_type_they_may_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let worker = f.worker();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"], Some("data"));
    let dana = f.actor(&mut e, "dana", "restricted", &[], Some("data"));
    let clara = f.actor(&mut e, "clara", "internal", &[], Some("desk"));

    // Cleared for everything: every table, step and type, wired in the order they run.
    let all = lineage::read(&mut e, &rosa, &worker);
    assert!(all.get("error").is_none(), "{all}");
    assert_eq!(
        ids(&all),
        [
            "step:invoices", "step:order_values", "step:orders", "step:unused",
            "table:erp.public.auf_k", "table:erp.public.auf_p", "table:erp.public.kd_st", "table:erp.public.rg_k", "table:erp.public.staff",
            "type:Customer", "type:Invoice", "type:Order",
        ],
        "{all}"
    );
    assert_eq!(all["withheld"], false, "{all}");
    assert_eq!(node(&all, "step:orders")["inputs"], json!(["table:erp.public.auf_k", "step:order_values"]));
    assert_eq!(node(&all, "type:Order")["inputs"], json!(["step:orders"]));
    assert_eq!(node(&all, "type:Customer")["inputs"], json!(["table:erp.public.kd_st"]));
    // Each step's rows, time and state at the last sync, and its last runs, newest first.
    let orders = node(&all, "step:orders");
    assert_eq!((orders["state"].as_str(), orders["rows"].as_i64(), orders["millis"].as_i64()), (Some("drift"), Some(301), Some(21)), "{orders}");
    assert_eq!(orders["drift"][0]["column"], "fax");
    assert_eq!(orders["runs"].as_array().unwrap().len(), 2);
    assert_eq!(node(&all, "table:erp.public.auf_k")["rows"], 301);
    // The failed check holds the step, and Invoice keeps the rows it had when the step last ran clean.
    let invoices = node(&all, "step:invoices");
    assert_eq!((invoices["state"].as_str(), invoices["why"].as_str()), (Some("held"), Some("check")), "{invoices}");
    assert_eq!(invoices["reason"], "unique: rgnr failed (3 repeats).");
    assert_eq!(invoices["checks"], json!(["unique: rgnr"]));
    let invoice = node(&all, "type:Invoice");
    assert_eq!(invoice["held"], true, "{invoice}");
    assert_eq!(invoice["rows"], 7770, "{invoice}");
    assert!(invoice["last_good"].is_string(), "{invoice}");
    assert!(node(&all, "step:orders")["sql"].as_str().unwrap().contains("LEFT JOIN order_values"));

    // Not cleared for finance: the invoices' table, their step and Invoice are withheld, and nothing of them is said or
    // counted. A step that fills no type holds data nobody has classified, so it's withheld from her too.
    let some = lineage::read(&mut e, &dana, &worker);
    assert!(some.get("error").is_none(), "{some}");
    assert_eq!(
        ids(&some),
        ["step:order_values", "step:orders", "table:erp.public.auf_k", "table:erp.public.auf_p", "table:erp.public.kd_st", "type:Customer", "type:Order"],
        "{some}"
    );
    assert_eq!(some["withheld"], true);
    let said = some.to_string();
    for word in ["invoices", "Invoice", "rg_k", "rgnr", "secret_col", "unused", "staff"] {
        assert!(!said.contains(word), "{word} reached Dana: {said}");
    }
    let counted: Vec<i64> = some["nodes"].as_array().unwrap().iter().filter_map(|n| n["rows"].as_i64()).collect();
    assert!(!counted.contains(&778) && !counted.contains(&7770) && !counted.contains(&9), "{counted:?}");
    // What she may see is the same as Rosa sees it.
    assert_eq!(node(&some, "step:orders")["rows"], node(&all, "step:orders")["rows"]);

    // Someone in Build who isn't cleared for the highest level sees the same shape, without how many rows there are,
    // since that counts records raised above them.
    let otto = f.actor(&mut e, "otto", "internal", &[], Some("data"));
    let lower = lineage::read(&mut e, &otto, &worker);
    assert!(lower["nodes"].as_array().is_some_and(|n| !n.is_empty()), "{lower}");
    assert!(lower["nodes"].as_array().unwrap().iter().all(|n| n["rows"].is_null() && n["runs"].as_array().into_iter().flatten().all(|r| r["rows"].is_null())), "{lower}");

    // A clerk without Build gets nothing at all.
    let refused = lineage::read(&mut e, &clara, &worker);
    assert_eq!(refused["error"], "not_a_data_manager", "{refused}");
    assert!(refused.get("nodes").is_none());

    // Every read is on the record, the refusal too.
    let logged: Vec<(String, String)> = f
        .client()
        .query("SELECT actor_id, outcome FROM sepia.audit WHERE tool = 'manager.lineage' ORDER BY id", &[])
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    assert_eq!(logged, [("rosa".to_string(), "ok".to_string()), ("dana".to_string(), "ok".to_string()), ("otto".to_string(), "ok".to_string()), ("clara".to_string(), "refused".to_string())]);
}

#[test]
fn a_held_step_arrives_in_the_data_managers_decisions() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"], Some("data"));
    let reply = e.call(&rosa, "decisions", &json!({ "kind": "data" }));
    assert!(reply.get("error").is_none(), "{reply}");
    let found: Vec<&Value> = reply["choices"].as_array().unwrap().iter().filter(|c| c["kind"] == "data").collect();
    let held = found.iter().find(|c| c["key"] == "data:transform:invoices").unwrap_or_else(|| panic!("no held step in {reply}"));
    assert_eq!(held["problem"], "transform_held", "{held}");
    assert_eq!(held["step"], "invoices");
    // Only the step held for a reason of its own: a drifted step isn't a problem, and one held by what it reads would
    // be the same problem again.
    assert_eq!(found.iter().filter(|c| c["problem"] == "transform_held").count(), 1, "{reply}");
}
