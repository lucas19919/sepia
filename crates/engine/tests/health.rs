//! Data health: a failed sync, a source left out and a type's rows in quarantine each arrive in the
//! data manager's Decisions with a fix drafted, and health reads as one line. Against real Postgres, with what the
//! syncs keep written by hand. Needs `docker compose up` in `deploy/`.
//!
//! Three sources: `erp`, `lists` and `ledger`. Rosa is cleared for everything, so she may manage, and with no role
//! her rail shows Build. Dana is an internal clerk. What the sources said and the failed rows quote values only Rosa
//! may see, such as `gestern` and `SECRET-7`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, mail};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [finance]
object_types:
  Invoice:
    meaning: "A bill we sent."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      sent_on: { type: date, meaning: "When it was sent." }
    security:
      read: { level: internal }
  Entry:
    meaning: "An entry on a list."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Who it names." }
    security:
      read: { level: internal }
  Posting:
    meaning: "A line in the ledger."
    title: ref
    properties:
      ref: { type: string, required: true, meaning: "Its reference." }
    security:
      read: { level: confidential, compartments: [finance] }
"#;

const BINDINGS: &str = r#"
language: "0.1"
sources:
  erp: { connector: postgres }
  lists: { connector: postgres }
  ledger: { connector: postgres }
bindings:
  - object_type: Invoice
    from: erp.public.invoices
    source_key: id
    columns:
      number: id
      sent_on: sent
  - object_type: Entry
    from: lists.public.entries
    source_key: id
    columns:
      name: name
  - object_type: Posting
    from: ledger.public.postings
    source_key: id
    columns:
      ref: id
"#;

/// What the syncs kept: an earlier sync that left `lists` and `ledger` out, a last sync that stopped, `erp` left out by
/// that last sync too, and two invoices that failed their checks.
const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version, started_at) VALUES ('{version}', now() - interval '3 hours'), ('{version}', now() - interval '1 hour');
INSERT INTO sepia.pipeline_runs (kind, started_by, started_at, finished_at, ok, result) VALUES
  ('sync', 'schedule', now() - interval '2 hours', now() - interval '2 hours' + interval '1 minute', true,
   '{"ok": true, "errors": [{"code": "column_gone", "source": "lists", "path": "lists.public.entries", "message": "The column `ids` holding SECRET-7 is gone."}, {"code": "source_unreachable", "source": "ledger", "message": "Can''t connect to `ledger`."}],
     "sync": {"sources": {"erp": {"state": "read"}, "lists": {"state": "failed"}, "ledger": {"state": "failed"}}}}'),
  ('sync', 'rosa', now() - interval '30 minutes', now() - interval '29 minutes', false,
   '{"ok": false, "errors": [{"code": "binding_failed", "source": "erp", "path": "Invoice", "message": "Conversion Error: could not convert ''SECRET-7'' to DATE"}]}');
INSERT INTO sepia.source_syncs (source, last_tried, last_read, rows, problems) VALUES
  ('lists', now() - interval '2 hours', now() - interval '3 days', 12, '[{"code": "column_gone", "message": "The column `ids` holding SECRET-7 is gone."}]'),
  ('ledger', now() - interval '2 hours', now() - interval '3 days', 5, '[{"code": "source_unreachable", "message": "Can''t connect to `ledger`."}]'),
  ('erp', now() - interval '29 minutes' - interval '30 seconds', now() - interval '2 hours', 40, '[{"code": "binding_failed", "message": "Conversion Error: could not convert ''SECRET-7'' to DATE"}]');
INSERT INTO sepia.quarantine (object_type, object_id, reasons, source_row, first_sync, last_sync) VALUES
  ('Invoice', 'erp:I8', '["`sent_on`: the value ''gestern'' doesn''t fit a date."]', '{"id": "I8", "sent": "gestern"}', 2, 2),
  ('Invoice', 'erp:I9', '["`sent_on`: the value ''gestern'' doesn''t fit a date."]', '{"id": "I9", "sent": "gestern"}', 2, 2);
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: Some(BINDINGS.to_string()), connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("health", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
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

    fn execute(&self, sql: &str) {
        self.client().batch_execute(sql).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn queue(e: &mut Engine<'_>, who: &Actor, args: Value) -> Value {
    let reply = e.call(who, "decisions", &args);
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

fn data_choices(reply: &Value) -> Vec<Value> {
    reply["choices"].as_array().unwrap().iter().filter(|c| c["kind"] == "data").cloned().collect()
}

fn keys(choices: &[Value]) -> Vec<String> {
    let mut keys: Vec<String> = choices.iter().map(|c| c["key"].as_str().unwrap().to_string()).collect();
    keys.sort();
    keys
}

fn choice<'c>(choices: &'c [Value], key: &str) -> &'c Value {
    choices.iter().find(|c| c["key"] == key).unwrap_or_else(|| panic!("no {key} in {choices:?}"))
}

fn names_nothing_of(reply: &Value, words: &[&str]) {
    let text = reply.to_string();
    for word in words {
        assert!(!text.contains(word), "{word} reached them: {text}");
    }
}

/// A fix Sepia started from the live model, as the worker keeps it, with its profile run done.
fn started_fix(f: &Fixture, name: &str, failed: Value, state: &str, by: &str) {
    f.client()
        .execute(
            "INSERT INTO sepia.onboardings (name, goal, levels, sources, state, seed) VALUES ($1, 'Keep the live model loading.', '{public,internal,confidential,restricted}', '[]', $2, $3)",
            &[&name, &state, &json!({ "kind": "fix", "failed": failed })],
        )
        .unwrap();
    f.client()
        .execute("INSERT INTO sepia.pipeline_runs (kind, about, started_by, finished_at, ok) VALUES ('profile', $1, $2, now(), true)", &[&name, &by])
        .unwrap();
}

#[test]
fn each_problem_arrives_in_the_data_managers_decisions_with_a_fix() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let last_run: i64 = f.client().query_one("SELECT max(id) FROM sepia.pipeline_runs", &[]).unwrap().get(0);
    let earlier = last_run - 1;

    let reply = queue(&mut e, &rosa, json!({ "kind": "data" }));
    let found = data_choices(&reply);
    // The ERP's problem is the sync that stopped, so it isn't asked twice.
    let sync_key = format!("data:sync:{last_run}");
    assert_eq!(keys(&found), ["data:quarantine:Invoice".to_string(), "data:source:ledger".to_string(), "data:source:lists".to_string(), sync_key.clone()], "{reply}");
    // The oldest first: the sources left out two hours ago, then the rows from an hour ago, then the sync that stopped.
    let order: Vec<&str> = found.iter().map(|c| c["key"].as_str().unwrap()).collect();
    assert_eq!(order[2..], ["data:quarantine:Invoice", sync_key.as_str()], "{reply}");
    assert_eq!(reply["kinds"]["data"], 4, "{reply}");
    for c in &found {
        assert_eq!(c["from"]["kind"], "sepia", "{c}");
        assert!(c["title"].is_string(), "a problem is said in Sepia's own words: {c}");
        assert!(!c["title"].as_str().unwrap().contains("SECRET") && !c["title"].as_str().unwrap().contains("gestern"), "{c}");
    }

    // The sync that stopped: what it said, as a source's words, and a change to the model to fix it from that run.
    let stopped = choice(&found, &sync_key);
    assert_eq!(stopped["problem"], "sync_failed");
    assert_eq!(stopped["said"][0]["code"], "binding_failed");
    assert!(stopped["said"][0]["message"]["untrusted_text"].as_str().unwrap().contains("SECRET-7"), "{stopped}");
    assert_eq!(stopped["fix"], json!({ "by": "model", "change": null, "from": { "run": last_run }, "waiting_for": "a_model" }), "{stopped}");
    // A source that changed shape is fixed from the sync that left it out.
    let lists = choice(&found, "data:source:lists");
    assert_eq!(lists["problem"], "source_left_out");
    assert_eq!(lists["run"], earlier);
    assert_eq!(lists["fix"]["from"], json!({ "run": earlier }), "{lists}");
    // One that can't be reached isn't fixed by changing the model: it says what to check, never the login itself.
    let ledger = choice(&found, "data:source:ledger");
    assert_eq!(ledger["fix"]["by"], "source", "{ledger}");
    assert_eq!(ledger["fix"]["check"][0]["env"], "SEPIA_SOURCE_LEDGER_DSN", "{ledger}");
    assert_eq!(ledger["fix"]["check"][0]["login_set"], false, "{ledger}");
    // A type's waiting rows are one problem, with their reasons.
    let waiting = choice(&found, "data:quarantine:Invoice");
    assert_eq!(waiting["rows"], 2);
    assert_eq!(waiting["reasons"][0]["rows"], 2);
    assert!(waiting["reasons"][0]["reason"]["untrusted_text"].as_str().unwrap().contains("gestern"));
    assert_eq!(waiting["fix"]["from"], json!({ "type": "Invoice" }));
    assert_eq!(waiting["opens"]["data"], "data:quarantine:Invoice");

    // Once a fix is drafted, the problem carries it, and the change isn't a choice of its own as well. A growth draft
    // still is.
    started_fix(&f, "fix_1", json!({ "quarantine": "Invoice", "reasons": [] }), "drafted", "sepia");
    f.execute("INSERT INTO sepia.onboardings (name, goal, levels, sources, state, seed) VALUES ('grow_1', 'Track payments too.', '{public}', '[]', 'drafted', '{\"kind\": \"grow\"}')");
    let reply = queue(&mut e, &rosa, json!({}));
    let found = data_choices(&reply);
    let fixed = choice(&found, "data:quarantine:Invoice");
    assert_eq!(fixed["fix"]["change"], "fix_1", "{fixed}");
    assert_eq!(fixed["fix"]["state"], "drafted", "{fixed}");
    assert_eq!(fixed["fix"]["step"], json!({ "kind": "profile", "working": false, "ok": true }), "{fixed}");
    let changes: Vec<&Value> = reply["choices"].as_array().unwrap().iter().filter(|c| c["kind"] == "model_change").collect();
    assert_eq!(changes.len(), 1, "{reply}");
    assert_eq!(changes[0]["opens"]["change"], "grow_1");
    assert_eq!(reply["kinds"]["model_change"], 1);
    // The counts add up to what's listed.
    let counted: i64 = reply["kinds"].as_object().unwrap().values().filter_map(Value::as_i64).sum();
    assert_eq!(counted, reply["total"].as_i64().unwrap(), "{reply}");

    // A fix started before the rows now waiting arrived is about rows that have gone, so it isn't theirs.
    f.execute("UPDATE sepia.onboardings SET started_at = (SELECT started_at FROM sepia.syncs WHERE id = 2) - interval '1 hour' WHERE name = 'fix_1'");
    let found = data_choices(&queue(&mut e, &rosa, json!({ "kind": "data" })));
    assert!(choice(&found, "data:quarantine:Invoice")["fix"]["change"].is_null());

    // Health in one line: measures over the sources, with the problems waiting.
    let line = e.call(&rosa, "data_health", &json!({}));
    assert_eq!(line["sources"], 3, "{line}");
    assert_eq!(line["healthy"], 0, "{line}");
    assert_eq!(line["in_quarantine"], 2, "{line}");
    assert_eq!(line["problems"], 4, "{line}");
    assert!(line["last_synced"].is_string(), "{line}");
    // The same numbers as Explore gives, from Sepia's own sources.
    let unhealthy = e.call(&rosa, "metric", &json!({ "name": "Source.unhealthy_count" }));
    assert_eq!(unhealthy["value"], 3, "{unhealthy}");
    let waiting = e.call(&rosa, "metric", &json!({ "name": "Source.rows_in_quarantine_total" }));
    assert_eq!(waiting["value"], 2, "{waiting}");
    let erp = e.call(&rosa, "compute", &json!({ "object": "Source/erp", "function": "rows_in_quarantine" }));
    assert_eq!(erp["value"], 2, "{erp}");

    // Once the problems are gone, so are their choices, and the line says it's healthy.
    f.execute(
        "UPDATE sepia.source_syncs SET problems = NULL, last_read = now(), last_tried = now();
         UPDATE sepia.quarantine SET resolved_sync = 2;
         INSERT INTO sepia.pipeline_runs (kind, started_by, finished_at, ok, result) VALUES ('sync', 'schedule', now(), true, '{\"ok\": true}');",
    );
    assert!(data_choices(&queue(&mut e, &rosa, json!({}))).is_empty());
    let line = e.call(&rosa, "data_health", &json!({}));
    assert_eq!((line["healthy"].as_i64(), line["problems"].as_i64(), line["in_quarantine"].as_i64()), (Some(3), Some(0), Some(0)), "{line}");
}

/// A failed row can hold anything a source does, so a clerk's Decisions has no data problems and counts none, and
/// nor does that of a manager whose rail leaves Build off, or a model working for the data manager that isn't cleared
/// for everything.
#[test]
fn only_whoever_looks_after_the_data_sees_its_problems() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let dana = f.actor(&mut e, "dana", "internal", &[]);
    let secret = ["SECRET", "gestern", "lists", "ledger", "quarantine", "data:"];

    let dana_queue = queue(&mut e, &dana, json!({}));
    assert!(data_choices(&dana_queue).is_empty(), "{dana_queue}");
    assert_eq!(dana_queue["kinds"]["data"], 0, "{dana_queue}");
    names_nothing_of(&dana_queue, &secret);
    let only = queue(&mut e, &dana, json!({ "kind": "data" }));
    assert_eq!((only["matching"].as_i64(), only["total"].as_i64()), (Some(0), dana_queue["total"].as_i64()), "{only}");
    let refused = e.call(&dana, "data_health", &json!({}));
    assert_eq!(refused["error"], "not_a_data_manager", "{refused}");
    names_nothing_of(&refused, &secret);
    // Nor do Sepia's own sources tell her anything.
    assert_eq!(e.call(&dana, "metric", &json!({ "name": "Source.rows_in_quarantine_total" }))["error"], "unknown_type");

    // A clerk given Build on their rail still isn't cleared to see a failed row.
    f.execute("INSERT INTO sepia.roles (id, name, spaces) VALUES ('data', 'Data manager', '{build,decisions}'); UPDATE sepia.actors SET role = 'data' WHERE id = 'dana'");
    let dana_queue = queue(&mut e, &dana, json!({}));
    assert_eq!(dana_queue["kinds"]["data"], 0, "{dana_queue}");
    names_nothing_of(&dana_queue, &secret);

    // Rosa sees them while data is her job, and not once her rail leaves Build off, though she may still manage.
    assert_eq!(queue(&mut e, &rosa, json!({}))["kinds"]["data"], 4);
    f.execute("INSERT INTO sepia.roles (id, name, spaces) VALUES ('approver', 'Approver', '{decisions}'); UPDATE sepia.actors SET role = 'approver' WHERE id = 'rosa'");
    let rosa_queue = queue(&mut e, &rosa, json!({}));
    assert_eq!(rosa_queue["kinds"]["data"], 0, "{rosa_queue}");
    assert!(data_choices(&rosa_queue).is_empty());
    assert_eq!(e.call(&rosa, "data_health", &json!({}))["error"], "not_a_data_manager");
    f.execute("UPDATE sepia.actors SET role = 'data' WHERE id = 'rosa'");
    assert_eq!(queue(&mut e, &rosa, json!({}))["kinds"]["data"], 4);

    // Read for her by something cleared for less than everything, such as mail or a model, it has none and counts none.
    let capped = mail::capped(&rosa, 1, &Default::default());
    let through = e.call_through(&capped, "mail", "decisions", &json!({}));
    assert!(through.get("error").is_none(), "{through}");
    assert_eq!(through["kinds"]["data"], 0, "{through}");
    names_nothing_of(&through, &secret);
}
