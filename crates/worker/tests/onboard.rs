//! A connection and a goal become a reviewed model, on a small made-up system with cryptic names and no declared keys.
//! The model is scripted, so this checks what Sepia does with whatever a model says: what it gets to see, what it
//! can't get past, and what a person's review decides.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Engine, actors, manager};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const GOAL: &str = "See which customers owe us money that's overdue, and what orders they still have open.";

const SOURCE: &str = "
CREATE TABLE kd_st (kdnr integer, nm1 text, lkz text, iban text, ansp_eml text, sperr text, ort text);
INSERT INTO kd_st SELECT 1000 + i, 'Firma Geheimnis ' || i, CASE WHEN i % 2 = 0 THEN 'DE' ELSE 'AT' END, 'DE8937040044053201300' || i % 10, 'kontakt' || i || '@firma.example', 'N', 'Köln' FROM generate_series(1, 20) i;
CREATE TABLE auf_k (belnr integer, kdnr integer, bel_dat text, st smallint);
INSERT INTO auf_k SELECT 5000 + i, 1000 + (i % 20) + 1, '2026-0' || (i % 9 + 1) || '-15', CASE WHEN i % 3 = 0 THEN 10 ELSE 30 END FROM generate_series(1, 60) i;
INSERT INTO auf_k VALUES (5999, 1001, 'gestern', 10);
CREATE TABLE auf_p (belnr integer, pos smallint, artnr text, mng integer);
INSERT INTO auf_p SELECT 5000 + i, p * 10, 'ART-' || (100 + i % 5), p FROM generate_series(1, 60) i, generate_series(1, 2) p;
CREATE TABLE ansch (id integer PRIMARY KEY, kd integer);
CREATE TABLE gelesen (id integer PRIMARY KEY, ansch_id integer REFERENCES ansch (id));
CREATE TABLE kunde (id integer);
INSERT INTO kunde SELECT i FROM generate_series(1, 100) i;
CREATE TABLE beleg (id integer, kunde_id integer, st integer);
INSERT INTO beleg SELECT i, CASE WHEN i > 100 THEN i + 500 ELSE i END, CASE WHEN i % 2 = 0 THEN 10 ELSE 30 END FROM generate_series(1, 103) i;
CREATE TABLE lieferung (id integer, beleg_id integer);
INSERT INTO lieferung SELECT i, i * 2 FROM generate_series(1, 20) i;
CREATE TABLE z_log_001 (id serial, msg text);
";

const ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [finance]
object_types:
  Customer:
    meaning: "A firm that buys from us."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      country: { type: string, meaning: "Its country." }
      bank_account: { type: string, meaning: "Its bank account." }
    security:
      read: { level: internal }
  Order:
    meaning: "An order a customer placed."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      status: { type: enum, values: [open, done], meaning: "Whether it's still open." }
      placed_on: { type: date, meaning: "The day it was placed." }
      chased_at: { type: timestamp, meaning: "When we last chased it." }
    links:
      customer: { to: Customer, cardinality: one, inverse: orders, inverse_cardinality: many, meaning: "Who placed it." }
    functions:
      is_open:
        returns: boolean
        expression: "status == 'open'"
        meaning: "Whether it's still open."
    actions:
      chase:
        meaning: "Records that we chased this order."
        use_when: "It's been open too long."
        context: [status]
        effects:
          - set: { chased_at: now() }
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        chase:
          run: { level: internal }
          eyes: 0
"#;

const BINDINGS: &str = r#"
language: "0.1"
sources:
  erp: { connector: postgres, timezone: UTC }
bindings:
  - object_type: Customer
    from: erp.public.kd_st
    source_key: kdnr
    columns:
      name: nm1
      country: lkz
      bank_account: iban
  - object_type: Order
    from: erp.public.auf_k
    source_key: belnr
    columns:
      number: { sql: "CAST(belnr AS VARCHAR)" }
      status:
        from: st
        map: { 10: open, 30: done }
      placed_on: bel_dat
    links:
      customer: { column: kdnr }
"#;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

fn call(name: &str, args: Value) -> Value {
    json!({ "name": name, "args": args })
}

/// A finished draft's script: save it, try it, finish.
fn draft_script(ontology: &str, bindings: &str) -> Value {
    json!([
        { "calls": [call("save_draft", json!({ "ontology": ontology, "bindings": bindings }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "Customers and their orders.", "guesses": ["st 10 means open."] }))] },
    ])
}

struct World {
    name: String,
    store: String,
    source: String,
    work: PathBuf,
    // Kept for as long as the fixture, so the fake model serves until the test ends.
    #[allow(dead_code)]
    model: FakeModel,
    port: u16,
}

impl World {
    fn new(label: &str) -> Self {
        let (name, store) = store::empty(&format!("onboard_{label}"));
        let template = store::template("onboard", SOURCE, |dsn| Client::connect(dsn, NoTls).unwrap().batch_execute(SOURCE).unwrap());
        store::admin().batch_execute(&format!("CREATE DATABASE {name}_src TEMPLATE {template}")).unwrap();
        let source = store::dsn(&format!("{name}_src"));
        let model = FakeModel::start();
        Self { store, source, work: std::env::temp_dir().join(format!("{name}-work")), port: model.port, model, name }
    }

    fn worker(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
        command.current_dir(repo()).env("SEPIA_SOURCE_ERP_DSN", &self.source).env("SEPIA_SOURCE_CRM_DSN", &self.source).env("SEPIA_SOURCE_DESK_DSN", &self.source).env("SEPIA_PYTHON", python());
        command
    }

    fn onboard(&self, args: &[&str]) -> Value {
        let mut command = self.worker();
        command.arg("onboard").args(args).args(["--store", &self.store, "--work"]).arg(&self.work);
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)))
    }

    fn ok(&self, args: &[&str]) -> Value {
        let verdict = self.onboard(args);
        assert_eq!(verdict["ok"], true, "{args:?}: {verdict}");
        verdict["onboard"].clone()
    }

    /// Started and profiled, with a model cleared up to `level`, in the draft's compartment.
    fn ready(&self, level: &str) {
        self.ok(&["start", "firm", "--goal", GOAL, "--source", "erp=postgres"]);
        self.ok(&["profile", "firm"]);
        let url = format!("http://127.0.0.1:{}/v1", self.port);
        self.ok(&["endpoint", "firm", "--endpoint", "fake", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", level, "--compartments", "finance"]);
    }

    fn script(&self, steps: Value) {
        ureq_post(self.port, "/_script", &steps);
    }

    fn sent(&self) -> Value {
        ureq_get(self.port, "/_requests")
    }

    /// Everything that went to the model, as one piece of text.
    fn sent_text(&self) -> String {
        self.sent()["chat"].to_string()
    }

    /// What each tool call came back with, in order.
    fn tool_results(&self) -> Vec<Value> {
        self.tool_results_of("firm")
    }

    fn tool_results_of(&self, onboarding: &str) -> Vec<Value> {
        let mut client = Client::connect(&self.store, NoTls).unwrap();
        client
            .query("SELECT message FROM sepia.onboarding_steps WHERE name = $1 AND message->>'role' = 'tool' ORDER BY n", &[&onboarding])
            .unwrap()
            .iter()
            .map(|r| serde_json::from_str(r.get::<_, Value>(0)["content"].as_str().unwrap()).unwrap())
            .collect()
    }

    /// How many requests have gone to the model so far.
    fn sent_count(&self) -> usize {
        self.sent()["chat"].as_array().unwrap().len()
    }

    /// What went to the model after the first `n` requests, as one piece of text.
    fn sent_since(&self, n: usize) -> String {
        Value::Array(self.sent()["chat"].as_array().unwrap()[n..].to_vec()).to_string()
    }

    /// Where this world publishes its live model.
    fn live(&self) -> PathBuf {
        std::env::temp_dir().join(format!("{}-live", self.name))
    }

    fn sync(&self, model: &Path) -> Value {
        let raw = std::env::temp_dir().join(format!("{}-raw", self.name));
        let output = self.worker().arg("sync").arg(model).args(["--store", &self.store, "--python", &python()]).arg("--raw").arg(&raw).output().unwrap();
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).lines().last().unwrap()).unwrap()
    }

    /// Drafts the usual model, approves the parts named, or all of them, publishes it and syncs it: the live model.
    fn live_model(&self, approve: &[&str]) -> PathBuf {
        self.script(draft_script(ONTOLOGY, BINDINGS));
        self.ok(&["draft", "firm"]);
        if approve.is_empty() {
            self.ok(&["approve", "firm", "--by", "rosa"]);
        }
        for part in approve {
            self.ok(&["approve", "firm", "--by", "rosa", "--part", part]);
        }
        let live = self.live();
        self.ok(&["publish", "firm", "--by", "rosa", "--out", &live.to_string_lossy()]);
        let synced = self.sync(&live);
        assert_eq!(synced["ok"], true, "{synced}");
        live
    }

    /// A sync that stopped, kept the way the manager keeps the runs it starts.
    fn failed_run(&self, verdict: &Value) -> i64 {
        self.client().query_one("INSERT INTO sepia.pipeline_runs (kind, started_by, finished_at, ok, result) VALUES ('sync', 'rosa', now(), false, $1) RETURNING id", &[verdict]).unwrap().get(0)
    }

    fn client(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.work);
        let _ = std::fs::remove_dir_all(self.live());
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("{}-raw", self.name)));
        store::drop(&self.name);
        store::drop(&format!("{}_src", self.name));
    }
}

// A small client, so the tests don't need one as a dependency.
pub(crate) fn http(port: u16, request: String) -> Value {
    use std::io::Read;
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    serde_json::from_str(reply.split("\r\n\r\n").nth(1).unwrap_or("null")).unwrap()
}

pub(crate) fn ureq_post(port: u16, path: &str, body: &Value) -> Value {
    let body = body.to_string();
    http(port, format!("POST {path} HTTP/1.0\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()))
}

pub(crate) fn ureq_get(port: u16, path: &str) -> Value {
    http(port, format!("GET {path} HTTP/1.0\r\nHost: x\r\n\r\n"))
}

fn table<'p>(profile: &'p Value, name: &str) -> &'p Value {
    profile["tables"].as_array().unwrap().iter().find(|t| t["table"] == name).unwrap_or_else(|| panic!("no {name}"))
}

fn column<'t>(table: &'t Value, name: &str) -> &'t Value {
    table["columns"].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("no {name}"))
}

fn saved_profile(world: &World) -> Value {
    world.client().query_one("SELECT profile FROM sepia.onboardings WHERE name = 'firm'", &[]).unwrap().get(0)
}

#[test]
fn a_sensitive_column_never_keeps_its_values() {
    let w = World::new("sensitive");
    w.ready("restricted");
    let profile = saved_profile(&w);
    let customers = table(&profile, "erp.public.kd_st");
    for name in ["iban", "ansp_eml"] {
        let c = column(customers, name);
        assert!(c["sensitive"].is_string(), "{c}");
        for key in ["samples", "top_values", "lowest", "highest", "shapes"] {
            assert!(c.get(key).is_none(), "{name} kept {key}: {c}");
        }
    }
    assert!(!profile.to_string().contains("firma.example"), "an address is in the profile");
    assert!(!profile.to_string().contains("DE893704"), "an account is in the profile");
}

/// A large old table: customer numbers kept with zeros in front there and as plain numbers on the orders, a status only
/// the newest orders have, a sum with more decimals than Parquet keeps, and a copy from last year.
const LARGE: &str = "
    CREATE TABLE kunden_alt AS SELECT lpad((100000 + g)::text, 10, '0') AS kundennr, 'Kunde ' || g AS firma FROM generate_series(1, 30000) g;
    CREATE TABLE auftraege_alt AS SELECT 4000000 + g AS aufnr, (100000 + 1 + (g * 6151::bigint) % 30000)::numeric AS kundennr, CASE WHEN g > 59400 THEN 'S' || g % 6 ELSE 'A' END AS sts, g / 7.0 AS wert FROM generate_series(1, 60000) g;
    CREATE TABLE auftraege_alt_2019 AS SELECT * FROM auftraege_alt LIMIT 9000;
    CREATE TABLE leer_alt (id int, bem text);
";

#[test]
fn a_large_tables_newest_code_and_the_links_into_it_are_found() {
    let w = World::new("large");
    Client::connect(&w.source, NoTls).unwrap().batch_execute(LARGE).unwrap();
    w.ok(&["start", "firm", "--goal", GOAL, "--source", "erp=postgres"]);
    w.ok(&["profile", "firm"]);
    let profile = saved_profile(&w);
    assert_eq!(profile["problems"], json!([]), "every table is read, whatever its numbers");
    let orders = table(&profile, "erp.public.auftraege_alt");
    let (read, holds) = (orders["read"].as_i64().unwrap(), orders["rows"].as_i64().unwrap());
    assert!((10_000..35_000).contains(&read) && (50_000..70_000).contains(&holds), "{read} of {holds}");
    let codes: Vec<&str> = column(orders, "sts")["top_values"].as_array().unwrap().iter().filter_map(|v| v["value"].as_str()).collect();
    assert!(codes.iter().any(|c| c.starts_with('S')), "the status only the newest orders have: {codes:?}");
    // Most of the customers an order names weren't in the sample, and are written another way.
    let link = &column(orders, "kundennr")["looks_like_link_to"][0];
    assert_eq!((link["to"].as_str(), link["written_differently"].is_string()), (Some("erp.public.kunden_alt.kundennr"), true), "{link}");
    assert!(column(table(&profile, "erp.public.kunden_alt"), "kundennr").get("sensitive").is_none(), "a customer's number isn't a phone number");
    assert_eq!(table(&profile, "erp.public.auftraege_alt_2019")["same_columns_as"], "erp.public.auftraege_alt");
    assert_eq!(table(&profile, "erp.public.kunden_alt")["linked_from"], 2);
}

#[test]
fn values_only_reach_a_model_thats_cleared_for_them() {
    let w = World::new("gate");
    w.ready("internal");
    let compare = json!({ "table": "erp.public.beleg", "column": "st", "own_column": "id", "other_table": "erp.public.lieferung", "other_column": "beleg_id" });
    // One row's value stops the whole statement, and DuckDB quotes it when it does.
    let fails_on_a_value = BINDINGS.replace("name: nm1", "name: { sql: \"CAST(CAST(nm1 AS INTEGER) AS VARCHAR)\" }");
    let bad = BINDINGS.replace("placed_on: bel_dat", "placed_on: nm1").replace("from: erp.public.auf_k", "source: erp\n    query: \"SELECT a.*, k.nm1 FROM public.auf_k a JOIN public.kd_st k USING (kdnr)\"");
    w.script(json!([
        { "calls": [call("describe_table", json!({ "table": "erp.public.kd_st" })), call("compare_code", compare)] },
        { "calls": [call("save_draft", json!({ "ontology": ONTOLOGY, "bindings": bad }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("save_draft", json!({ "ontology": ONTOLOGY, "bindings": fails_on_a_value }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("save_draft", json!({ "ontology": ONTOLOGY, "bindings": BINDINGS }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "s", "guesses": [] }))] },
    ]));
    let done = w.ok(&["draft", "firm"]);
    assert_eq!(done["samples_seen"], false);
    let results = w.tool_results();
    assert_eq!(results[1]["error"], "not_cleared", "{}", results[1]);
    // What didn't fit a date is shown by its shape.
    let quarantine = results[3]["quarantine"].to_string();
    assert!(quarantine.contains("AAAAA AAAAAAAAA"), "{quarantine}");
    let failed = results[5]["problems"][0]["message"].as_str().unwrap();
    assert!(failed.contains("isn't shown") && failed.contains("Conversion Error"), "{failed}");
    let sent = w.sent_text();
    assert!(!sent.contains("Geheimnis"), "a name reached a model not cleared for it");
    assert!(!sent.contains("firma.example"));
    assert!(!sent.contains("\"samples\""), "samples went out");
    for held_back in ["top_values", "lowest", "highest", "\"file\""] {
        assert!(results[0].get("columns").is_some() && !results[0].to_string().contains(held_back), "{held_back}: {}", results[0]);
    }
}

/// Cleared for the top level isn't enough: a model gets values only once it may receive every compartment the draft
/// has, and every one the firm's people hold.
#[test]
fn values_only_reach_a_model_cleared_for_every_compartment() {
    let w = World::new("compartments");
    w.ok(&["start", "firm", "--goal", GOAL, "--source", "erp=postgres"]);
    w.ok(&["profile", "firm"]);
    let url = format!("http://127.0.0.1:{}/v1", w.port);
    let endpoint = |level: &str, compartments: &[&str]| {
        let mut args = vec!["endpoint", "firm", "--endpoint", "fake", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", level];
        args.extend(compartments);
        w.ok(&args);
    };
    // A model that sees no values drafts a model with finance in it.
    endpoint("internal", &[]);
    w.script(json!([{ "calls": [call("save_draft", json!({ "ontology": ONTOLOGY, "bindings": BINDINGS }))] }, { "text": "Stuck." }]));
    w.onboard(&["draft", "firm"]);
    // Cleared for the top level, and not for finance, it still sees none.
    endpoint("restricted", &[]);
    let compare = json!({ "table": "erp.public.beleg", "column": "st", "own_column": "id", "other_table": "erp.public.lieferung", "other_column": "beleg_id" });
    w.script(json!([{ "calls": [call("compare_code", compare.clone())] }, { "text": "Stuck." }]));
    let second = w.onboard(&["draft", "firm"]);
    let results = w.tool_results();
    assert_eq!(results.get(1).map(|r| r["error"].clone()), Some(json!("not_cleared")), "{second} {results:?}");
    // Set for finance too, the same model may compare.
    endpoint("restricted", &["--compartments", "finance"]);
    w.script(json!([{ "calls": [call("compare_code", compare)] }, { "text": "Stuck." }]));
    w.onboard(&["draft", "firm"]);
    let results = w.tool_results();
    assert!(results.last().unwrap().get("codes").is_some(), "{results:?}");
}

#[test]
fn a_person_can_let_values_through_and_a_cleared_model_gets_them() {
    let w = World::new("allowed");
    w.ready("internal");
    w.script(json!([{ "calls": [call("describe_table", json!({ "table": "erp.public.kd_st" }))] }, { "text": "Stuck." }]));
    let refused = w.onboard(&["draft", "firm", "--allow-samples"]);
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused["errors"][0]["message"].as_str().unwrap().contains("--by"), "{refused}");

    let compare = json!({ "table": "erp.public.beleg", "column": "st", "own_column": "id", "other_table": "erp.public.lieferung", "other_column": "beleg_id" });
    let email = json!({ "table": "erp.public.kd_st", "column": "ansp_eml", "own_column": "kdnr", "other_table": "erp.public.auf_k", "other_column": "kdnr" });
    let mut steps = vec![json!({ "calls": [call("describe_table", json!({ "table": "erp.public.kd_st" })), call("compare_code", compare), call("compare_code", email)] })];
    steps.extend(draft_script(ONTOLOGY, BINDINGS).as_array().unwrap().iter().cloned());
    w.script(Value::Array(steps));
    let done = w.ok(&["draft", "firm", "--allow-samples", "--by", "rosa"]);
    assert_eq!(done["samples_seen"], true);
    let results = w.tool_results();
    let description = results.iter().find(|r| r.get("columns").is_some()).unwrap().to_string();
    assert!(description.contains("top_values"), "{description}");
    // Even numbers are the 10s here, and only they have deliveries, which says what a code can't.
    let codes = results.iter().find(|r| r.get("codes").is_some()).unwrap();
    assert_eq!(codes["codes"], json!([{ "code": "30", "rows": 52, "with_a_match": 0 }, { "code": "10", "rows": 51, "with_a_match": 20 }]), "{codes}");
    assert_eq!(results.iter().find(|r| r["error"] == "cant_compare").unwrap()["message"], "`ansp_eml` looks sensitive, so its values stay out of this.");
    // Even so, a column that looks sensitive stays out of it.
    let sent = w.sent_text();
    assert!(!sent.contains("firma.example"), "an address went out");
    let shown = w.ok(&["show", "firm"]);
    assert_eq!(shown["samples_allowed_by"], "rosa");
    // That was for one run. The draft may quote what it saw, so this model can't carry on without a person saying so.
    let refused = w.onboard(&["draft", "firm"]);
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused["errors"][0]["message"].as_str().unwrap().contains("saw values"), "{refused}");
}

#[test]
fn the_agent_cant_finish_until_it_compiles_and_loads() {
    let w = World::new("finish");
    w.ready("restricted");
    let mut admin = store::admin();
    admin.batch_execute("DROP DATABASE IF EXISTS sepia_trial_1_1000").unwrap();
    admin.batch_execute("CREATE DATABASE sepia_trial_1_1000").unwrap();
    let unknown_column = BINDINGS.replace("name: nm1", "name: name_that_isnt_there");
    w.script(json!([
        { "calls": [call("finish", json!({ "summary": "Nothing yet.", "guesses": [] }))] },
        { "calls": [call("save_draft", json!({ "ontology": "not: [valid", "bindings": BINDINGS }))] },
        { "calls": [call("finish", json!({ "summary": "Broken.", "guesses": [] }))] },
        { "calls": [call("save_draft", json!({ "ontology": ONTOLOGY, "bindings": unknown_column }))] },
        { "calls": [call("finish", json!({ "summary": "Not tried.", "guesses": [] }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("replace_in_draft", json!({ "file": "bindings", "find": "name_that_isnt_there", "replace": "nm1" }))] },
        { "calls": [call("finish", json!({ "summary": "Changed since the try.", "guesses": [] }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "Customers and their orders.", "guesses": ["st 10 means open."] }))] },
    ]));
    let done = w.ok(&["draft", "firm"]);
    assert_eq!(done["state"], "drafted");
    let results = w.tool_results();
    assert_eq!(results[0]["error"], "doesnt_compile", "{}", results[0]);
    assert_eq!(results[1]["compiles"], false, "{}", results[1]);
    assert_eq!(results[2]["error"], "doesnt_compile", "{}", results[2]);
    assert_eq!(results[3]["compiles"], true, "{}", results[3]);
    assert_eq!(results[4]["error"], "not_tried", "{}", results[4]);
    assert_eq!(results[5]["loaded"], false, "{}", results[5]);
    assert_eq!(results[5]["problems"][0]["code"], "column_gone", "{}", results[5]);
    assert!(results[5]["problems"][0]["message"].as_str().unwrap().contains("name_that_isnt_there"), "{}", results[5]);
    assert_eq!(results[6]["compiles"], true, "{}", results[6]);
    assert_eq!(results[7]["error"], "not_tried", "{}", results[7]);
    // The try says how the real data came out.
    let tried = &results[8];
    assert_eq!(tried["loaded"], true, "{tried}");
    assert_eq!(tried["types"]["Customer"]["records"], 20, "{tried}");
    assert_eq!(tried["types"]["Order"]["records"], 60, "{tried}");
    assert_eq!(tried["types"]["Order"]["quarantined"], 1, "{tried}");
    assert_eq!(tried["types"]["Order"]["functions"]["is_open"]["true_on"], 20, "{tried}");
    assert_eq!(tried["types"]["Order"]["filled"]["placed_on"], 60, "{tried}");
    assert!(tried["links"].as_array().unwrap().iter().any(|l| l["link"] == "Order.customer" && l["links"] == 60), "{tried}");
    assert_eq!(results[9]["accepted"], true, "{}", results[9]);

    // Every call to the model is on the record.
    let logged: i64 = w.client().query_one("SELECT count(*) FROM sepia.model_calls WHERE job = 'modelling'", &[]).unwrap().get(0);
    assert_eq!(logged, 10);
    let stale: i64 = admin.query_one("SELECT count(*) FROM pg_database WHERE datname = 'sepia_trial_1_1000'", &[]).unwrap().get(0);
    assert_eq!(stale, 0, "a crashed trial's database is still there");
}

#[test]
fn a_draft_can_only_read_what_was_connected() {
    let w = World::new("connected");
    w.ready("restricted");
    let other_source = BINDINGS.replace("erp", "hr");
    let other_connector = BINDINGS.replace("connector: postgres", "connector: stripe");
    let other_levels = ONTOLOGY.replace("levels: [public, internal, confidential, restricted]", "levels: [public, internal]");
    let odd_name = ONTOLOGY.replace("chase:", "true:");
    w.script(json!([
        { "calls": [call("save_draft", json!({ "ontology": ONTOLOGY, "bindings": other_source }))] },
        { "calls": [call("save_draft", json!({ "ontology": ONTOLOGY, "bindings": other_connector }))] },
        { "calls": [call("save_draft", json!({ "ontology": other_levels, "bindings": BINDINGS }))] },
        { "calls": [call("save_draft", json!({ "ontology": odd_name, "bindings": BINDINGS }))] },
    ]));
    let verdict = w.onboard(&["draft", "firm"]);
    assert_eq!(verdict["ok"], false, "the script ran out, so it can't have finished: {verdict}");
    let results = w.tool_results();
    assert_eq!(results[0]["errors"][0]["code"], "not_connected", "{}", results[0]);
    assert_eq!(results[1]["errors"][0]["code"], "not_connected", "{}", results[1]);
    assert_eq!(results[2]["errors"][0]["code"], "wrong_levels", "{}", results[2]);
    assert_eq!(results[3]["errors"][0]["code"], "not_a_name", "{}", results[3]);
    assert_eq!(results[3]["errors"][0]["at"], "object_types.Order.actions", "{}", results[3]);
}

/// Tables and columns in the letters their database has: umlauts, spaces, a comma, a dot, a quote, and scripts that
/// aren't Latin.
const OWN_LETTERS: &str = r#"
CREATE TABLE "Aufträge" ("Nr" int PRIMARY KEY, "Straße & Ort" text, "Betrag €" numeric);
INSERT INTO "Aufträge" VALUES (1, 'Hauptstraße 1, München', 1200.50), (2, 'Am Markt 3, Köln', 80);
CREATE TABLE "Kunden, Liste v1.2" ("Kd Nr" int PRIMARY KEY, "Name ""kurz""" text);
INSERT INTO "Kunden, Liste v1.2" VALUES (7, 'Müller');
CREATE TABLE "Клиенты" ("Номер" int PRIMARY KEY, "Имя" text);
INSERT INTO "Клиенты" VALUES (1, 'Пётр Ёлкин'), (2, 'Анна Щукина');
CREATE TABLE "顧客 名簿" ("番号" int PRIMARY KEY, "名前" text);
INSERT INTO "顧客 名簿" VALUES (1, '佐藤花子');
CREATE TABLE "left; DROP TABLE kd_st; --" (id int PRIMARY KEY);
"#;

#[test]
fn tables_and_columns_in_their_databases_own_letters_are_ticked_drafted_and_synced() {
    let w = World::new("letters");
    Client::connect(&w.source, NoTls).unwrap().batch_execute(OWN_LETTERS).unwrap();
    let checked = w.worker().args(["check-source", "erp", "--connector", "postgres", "--python", &python()]).output().unwrap();
    let checked: Value = serde_json::from_str(String::from_utf8_lossy(&checked.stdout).lines().last().unwrap()).unwrap();
    let ticked = ["public.Aufträge", "public.Kunden, Liste v1.2", "public.Клиенты", "public.顧客 名簿", "public.left; DROP TABLE kd_st; --"];
    for table in ticked {
        assert!(checked["check"]["names"].as_array().unwrap().iter().any(|n| n == table), "{table}: {checked}");
    }
    // Connect may tick every one, and gives them to the worker as one argument.
    let given = sepia_engine::sources::given(&json!({ "name": "erp", "connector": "postgres", "tables": ticked }), "public").unwrap();
    assert_eq!(given.tables.unwrap(), ticked);
    let broken = sepia_engine::sources::given(&json!({ "name": "erp", "connector": "postgres", "tables": ["public.a\nb"] }), "public");
    assert_eq!(broken.err().unwrap()["error"], "bad_tables");
    let model = w.live();
    std::fs::create_dir_all(&model).unwrap();
    std::fs::write(model.join("ontology.yaml"), r#"language: "0.1"
levels: [public, internal]
object_types:
  Site:
    meaning: "One site."
    title: name
    properties:
      name: { type: string, meaning: "What it is called." }
    security:
      read: { level: internal }
"#).unwrap();
    std::fs::write(model.join("bindings.yaml"), r#"language: "0.1"
sources:
  crm: { connector: postgres, timezone: UTC }
bindings:
  - object_type: Site
    from: crm.public.kd_st
    source_key: kdnr
    columns: { name: nm1 }
"#).unwrap();
    let live = model.to_string_lossy().to_string();
    w.ok(&["start", "firm", "--from", &live, "--goal", GOAL, "--source", "erp=postgres", "--read", &format!("erp={}", json!(ticked))]);
    w.ok(&["profile", "firm"]);
    let read: Vec<String> = saved_profile(&w)["tables"].as_array().unwrap().iter().map(|t| t["table"].as_str().unwrap().to_string()).collect();
    let read: Vec<&String> = read.iter().filter(|t| t.starts_with("erp.")).collect();
    assert_eq!(read.len(), ticked.len(), "{read:?}");
    assert!(ticked.iter().all(|t| read.contains(&&format!("erp.{t}"))), "{read:?}");

    // A binding reads them by name, and a query with its names quoted.
    let ontology = r#"
language: "0.1"
levels: [public, internal, confidential]
object_types:
  Job:
    meaning: "One job."
    title: place
    properties:
      place: { type: string, meaning: "Where it is." }
      amount: { type: decimal, meaning: "What it costs." }
    security:
      read: { level: internal }
  Client:
    meaning: "One client."
    title: name
    properties:
      name: { type: string, meaning: "Who they are." }
    security:
      read: { level: internal }
"#;
    let bindings = r#"
language: "0.1"
sources:
  erp: { connector: postgres, timezone: UTC }
bindings:
  - object_type: Job
    from: "erp.public.Aufträge"
    source_key: "Nr"
    columns: { place: "Straße & Ort", amount: "Betrag €" }
  - object_type: Client
    from: "erp.public.Kunden, Liste v1.2"
    source_key: "Kd Nr"
    columns: { name: "Name \"kurz\"" }
  - object_type: Client
    source: erp
    query: 'SELECT "Номер" + 100 AS id, "Имя" FROM public."Клиенты"'
    source_key: id
    columns: { name: "Имя" }
  - object_type: Client
    source: erp
    query: 'SELECT "番号" + 200 AS id, "名前" FROM "public"."顧客 名簿"'
    source_key: id
    columns: { name: "名前" }
"#;
    std::fs::write(model.join("ontology.yaml"), ontology).unwrap();
    std::fs::write(model.join("bindings.yaml"), bindings).unwrap();
    let synced = w.sync(&model);
    assert_eq!(synced["ok"], true, "{synced}");
    let names: Vec<String> = w.client().query("SELECT name FROM objects.\"Client\" ORDER BY _id", &[]).unwrap().iter().map(|r| r.get(0)).collect();
    assert_eq!(names, ["Пётр Ёлкин", "Анна Щукина", "佐藤花子", "Müller"], "{synced}");
    let job = w.client().query_one("SELECT place, amount::text FROM objects.\"Job\" WHERE _id = 'erp:1'", &[]).unwrap();
    assert_eq!(job.get::<_, String>(0), "Hauptstraße 1, München");
    assert!(job.get::<_, String>(1).starts_with("1200.5"));
}

#[test]
fn a_binding_cant_read_this_machines_files() {
    let w = World::new("files");
    w.ready("restricted");
    let secret = w.work.join("firm").join("secret.txt");
    std::fs::write(&secret, "the machine's secret").unwrap();
    let path = secret.to_string_lossy().replace('\\', "/");
    let from_sql = BINDINGS.replace("name: nm1", &format!("name: {{ sql: \"(SELECT content FROM read_text('{path}'))\" }}"));
    let from_query = BINDINGS.replace("from: erp.public.kd_st", &format!("source: erp\n    query: \"SELECT k.*, s.content AS nm2 FROM public.kd_st k, read_text('{path}') s\""));
    // A sample of a table this draft doesn't name is there too, and it can't be read that way either.
    let other_sample = w.work.join("firm").join("erp").join("public.ansch.parquet").to_string_lossy().replace('\\', "/");
    let from_parquet = BINDINGS.replace("from: erp.public.kd_st", &format!("source: erp\n    query: \"SELECT k.* FROM public.kd_st k, read_parquet('{other_sample}') s\""));
    w.script(json!([
        { "calls": [call("save_draft", json!({ "ontology": ONTOLOGY, "bindings": from_sql }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("save_draft", json!({ "ontology": ONTOLOGY, "bindings": from_query }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("save_draft", json!({ "ontology": ONTOLOGY, "bindings": from_parquet }))] },
        { "calls": [call("try_draft", json!({}))] },
    ]));
    let _ = w.onboard(&["draft", "firm"]);
    let results = w.tool_results();
    for i in [1, 3, 5] {
        assert_eq!(results[i]["loaded"], false, "{}", results[i]);
        let message = results[i]["problems"][0]["message"].as_str().unwrap();
        // The lockdown refused it, not a missing file or a broken query.
        assert!(message.contains("Permission Error. A binding can only read the source's tables"), "{message}");
    }
    assert!(!w.sent_text().contains("the machine's secret"));
}

#[test]
fn a_changed_part_needs_reviewing_again() {
    let w = World::new("review");
    w.ready("restricted");
    w.script(draft_script(ONTOLOGY, BINDINGS));
    w.ok(&["draft", "firm"]);
    let parts = |shown: &Value| -> Vec<(String, String)> {
        shown["parts"].as_array().unwrap().iter().map(|p| (p["part"].as_str().unwrap().to_string(), p["review"]["state"].as_str().unwrap().to_string())).collect()
    };
    let shown = w.ok(&["show", "firm"]);
    assert_eq!(parts(&shown).len(), 4, "{shown}");
    assert_eq!(parts(&shown)[0].0, "shared");
    assert!(parts(&shown).iter().all(|(_, state)| state == "not_reviewed"), "{shown}");
    assert_eq!(shown["guesses"], json!(["st 10 means open."]));
    assert_eq!(shown["tables_left_out"]["count"], 7, "{}", shown["tables_left_out"]);
    let customer = shown["parts"].as_array().unwrap().iter().find(|p| p["part"] == "Customer").unwrap();
    assert_eq!(customer["trial"]["records"], 20, "{customer}");
    assert_eq!(customer["sensitive_without_protection"][0]["property"], "bank_account", "{customer}");
    assert_eq!(customer["bindings"][0]["columns"]["bank_account"], "iban", "{customer}");

    let wrong = w.onboard(&["approve", "firm", "--by", "rosa", "--part", "Nothing"]);
    assert_eq!(wrong["ok"], false);
    w.ok(&["approve", "firm", "--by", "rosa"]);
    assert!(parts(&w.ok(&["show", "firm"])).iter().all(|(_, state)| state == "approved"));

    // The reviewer asks for one thing, and the agent changes it, and only that needs another look.
    w.ok(&["request-changes", "firm", "--by", "rosa", "--notes", "Protect the bank account."]);
    assert_eq!(w.onboard(&["publish", "firm", "--by", "rosa", "--out", "nowhere"])["ok"], false);
    w.script(json!([
        { "calls": [call("replace_in_draft", json!({ "file": "ontology", "find": "      read: { level: internal }\n  Order:", "replace": "      read: { level: internal }\n      properties:\n        bank_account: { level: confidential, compartments: [finance] }\n  Order:" }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "Now protected.", "guesses": [] }))] },
    ]));
    w.ok(&["draft", "firm"]);
    assert!(w.sent_text().contains("Protect the bank account."), "the agent wasn't told");
    let shown = w.ok(&["show", "firm"]);
    let states = parts(&shown);
    assert!(states.contains(&("Customer".to_string(), "changed_since_approval".to_string())), "{states:?}");
    assert!(states.contains(&("Order".to_string(), "approved".to_string())), "{states:?}");
    assert!(states.contains(&("Order.chase".to_string(), "approved".to_string())), "{states:?}");
    assert!(states.contains(&("shared".to_string(), "approved".to_string())), "{states:?}");
}

#[test]
fn what_nobody_reviewed_goes_out_at_the_top() {
    let w = World::new("publish");
    w.ready("restricted");
    w.script(draft_script(ONTOLOGY, BINDINGS));
    w.ok(&["draft", "firm"]);
    // Only the customers get reviewed, so the orders and the action on them stay at the top. The action was approved,
    // but it goes out raised with its type, so its approval isn't for what's published.
    w.ok(&["approve", "firm", "--by", "rosa", "--part", "Customer"]);
    w.ok(&["approve", "firm", "--by", "rosa", "--part", "Order.chase"]);
    // A folder that holds something else isn't overwritten.
    let elsewhere = std::env::temp_dir().join(format!("{}-elsewhere", w.name));
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("notes.txt"), "mine").unwrap();
    assert_eq!(w.onboard(&["publish", "firm", "--by", "rosa", "--out", &elsewhere.to_string_lossy()])["ok"], false);
    assert_eq!(std::fs::read_to_string(elsewhere.join("notes.txt")).unwrap(), "mine");
    let _ = std::fs::remove_dir_all(&elsewhere);
    let out = std::env::temp_dir().join(format!("{}-model", w.name));
    let published = w.ok(&["publish", "firm", "--by", "rosa", "--out", &out.to_string_lossy()]);
    assert_eq!(published["reviewed"], 1, "{published}");
    assert_eq!(published["not_reviewed"], json!(["shared", "Order", "Order.chase"]), "{published}");
    assert_eq!(published["samples_removed"], true, "{published}");
    assert!(!w.work.join("firm").exists(), "the samples are still there");
    assert!(!saved_profile(&w).to_string().contains("top_values"), "the profile kept its values");
    assert_eq!(w.onboard(&["publish", "firm", "--by", "rosa", "--out", &out.to_string_lossy()])["ok"], false, "it published twice");

    let inputs = sepia_ontology::read_dir(&out).unwrap();
    let compiled = sepia_ontology::compile_full(&inputs).unwrap_or_else(|o| panic!("{:?}", o.errors));
    let order = &compiled.ontology.object_types["Order"];
    assert_eq!(order.security.read.level, "restricted");
    assert_eq!(order.security.actions["chase"].run.level, "restricted");
    assert!(matches!(order.security.actions["chase"].eyes, sepia_ontology::model::Eyes::Fixed(4)));
    assert_eq!(compiled.ontology.object_types["Customer"].security.read.level, "internal");
    let record: Value = serde_json::from_str(&std::fs::read_to_string(out.join("review.json")).unwrap()).unwrap();
    assert_eq!(record["published_by"], "rosa");
    assert_eq!(record["reviewed"][0]["part"], "Customer");
    assert_eq!(record["guesses"], json!(["st 10 means open."]));

    // The normal sync takes it from there, and the engine holds to it.
    let raw = std::env::temp_dir().join(format!("{}-raw", w.name));
    let output = w.worker().arg("sync").arg(&out).args(["--store", &w.store, "--python", &python()]).arg("--raw").arg(&raw).output().unwrap();
    let verdict: Value = serde_json::from_str(String::from_utf8_lossy(&output.stdout).lines().last().unwrap()).unwrap();
    assert_eq!(verdict["ok"], true, "{verdict}");
    assert_eq!(verdict["sync"]["types"]["Order"]["seen"], 60, "{verdict}");

    let mut client = w.client();
    let internal = actors::add(&mut client, &compiled.ontology, "ida", "person", "internal", &[], None).unwrap();
    let top = actors::add(&mut client, &compiled.ontology, "tess", "person", "restricted", &[], None).unwrap();
    let mut e = Engine::open(&compiled, &w.store).unwrap();
    let ida = e.authenticate(&internal).unwrap();
    let tess = e.authenticate(&top).unwrap();
    assert_eq!(e.call(&ida, "query", &json!({ "type": "Customer", "limit": 1 }))["total"], 20);
    let hidden = e.call(&ida, "query", &json!({ "type": "Order", "limit": 1 }));
    assert!(hidden.get("error").is_some(), "{hidden}");
    assert_eq!(e.call(&tess, "query", &json!({ "type": "Order", "limit": 1 }))["total"], 60);
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_dir_all(&raw);
}

#[test]
fn abandoning_deletes_the_samples_and_the_values() {
    let w = World::new("abandon");
    w.ready("restricted");
    assert!(w.work.join("firm").join("erp").read_dir().unwrap().next().is_some());
    let done = w.ok(&["abandon", "firm"]);
    assert_eq!(done["state"], "abandoned");
    assert_eq!(done["samples_removed"], true);
    assert!(!w.work.join("firm").exists());
    let profile = saved_profile(&w);
    assert!(!profile.to_string().contains("Geheimnis") && !profile.to_string().contains("top_values"), "{profile}");
    assert_eq!(table(&profile, "erp.public.kd_st")["rows"], 20, "the statistics stay");
    assert_eq!(w.onboard(&["draft", "firm"])["ok"], false);
}

// Drafts that start from the live model

fn version_of(dir: &Path) -> String {
    sepia_ontology::compile_full(&sepia_ontology::read_dir(dir).unwrap()).unwrap_or_else(|o| panic!("{:?}", o.errors)).version
}

fn part<'s>(shown: &'s Value, name: &str) -> &'s Value {
    shown["parts"].as_array().unwrap().iter().find(|p| p["part"] == name).unwrap_or_else(|| panic!("no part {name}: {shown}"))
}

#[test]
fn a_renamed_column_gets_a_fix_that_keeps_the_live_models_approvals() {
    let w = World::new("fixsync");
    w.ready("restricted");
    // Nobody approved the action, so it went out at the top.
    let live = w.live_model(&["shared", "Customer", "Order"]);
    let from = live.to_string_lossy().to_string();
    let started_from = version_of(&live);
    assert!(w.ok(&["show", "firm"]).get("seed").is_none(), "an onboarding from nothing looks like it started from a live model");
    // A source that can't be reached isn't the model's to fix, and what its connector said can quote its login.
    let login = "connection to server at \"10.0.4.12\" failed: password authentication failed for user \"erp_ro\", password=hunter2";
    let unreachable = json!({ "ok": false, "errors": [{ "code": "source_unreachable", "path": "sources.erp", "message": format!("Can't connect to `erp`: {login}"), "fix": "Check the login." }] });
    let refused = w.onboard(&["start", "nothing", "--from", &from, "--fix-run", &w.failed_run(&unreachable).to_string()]);
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(!refused.to_string().contains("hunter2"), "{refused}");
    // The source renames a column, so the next sync stops, and the manager keeps what it said.
    Client::connect(&w.source, NoTls).unwrap().batch_execute("ALTER TABLE auf_k RENAME COLUMN bel_dat TO beleg_datum; UPDATE auf_k SET beleg_datum = '2026-01-31' WHERE belnr = 5001").unwrap();
    let stopped = w.sync(&live);
    assert_eq!(stopped["errors"][0]["code"], "column_gone", "{stopped}");
    // It ran from the command line, and it's kept as a run all the same, so the manager shows it and it can be fixed.
    let kept = w.client().query_one("SELECT id, ok, result FROM sepia.pipeline_runs WHERE started_by = 'the command line' ORDER BY id DESC LIMIT 1", &[]).unwrap();
    assert_eq!(kept.get::<_, Option<bool>>(1), Some(false));
    assert_eq!(kept.get::<_, Value>(2)["errors"][0]["code"], "column_gone");
    let from_the_command_line = w.ok(&["start", "fix_cli", "--from", &from, "--fix-run", &kept.get::<_, i64>(0).to_string()]);
    assert_eq!(from_the_command_line["kind"], "fix");
    w.ok(&["abandon", "fix_cli"]);
    // The same run couldn't read another table either, the way a connector says it.
    let mut stopped = stopped;
    stopped["errors"].as_array_mut().unwrap().push(json!({ "code": "read_failed", "path": "sources.erp.public.kd_st", "message": format!("Can't read `public.kd_st`: {login}"), "fix": "Check the login can read this table." }));
    let run = w.failed_run(&stopped);
    let ran_ok: i64 = w.client().query_one("INSERT INTO sepia.pipeline_runs (kind, started_by, finished_at, ok, result) VALUES ('sync', 'rosa', now(), true, '{}') RETURNING id", &[]).unwrap().get(0);
    assert_eq!(w.onboard(&["start", "nothing", "--from", &from, "--fix-run", &ran_ok.to_string()])["ok"], false, "a sync that worked has nothing to fix");

    let started = w.ok(&["start", "fix", "--from", &from, "--fix-run", &run.to_string()]);
    assert_eq!(started["kind"], "fix");
    assert_eq!(started["starts_from"], started_from.as_str());
    assert_eq!(started["approvals_carried"], 3, "{started}");
    w.ok(&["profile", "fix"]);
    w.script(json!([
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("replace_in_draft", json!({ "file": "bindings", "find": "placed_on: bel_dat", "replace": "placed_on: beleg_datum" }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "The order date is in beleg_datum now.", "guesses": [] }))] },
    ]));
    w.ok(&["draft", "fix"]);
    // The agent was told what stopped the sync, and that it's working on the live model.
    let sent = w.sent_text();
    assert!(sent.contains("column_gone") && sent.contains("`bel_dat`") && sent.contains("the firm's live model"), "the agent wasn't told: {sent}");
    for held_back in ["erp_ro", "hunter2", "10.0.4.12"] {
        assert!(!sent.contains(held_back), "what a connector said reached the model: {held_back}");
    }
    let results = w.tool_results_of("fix");
    assert_eq!(results[0]["problems"][0]["code"], "column_gone", "{}", results[0]);
    assert_eq!(results[2]["loaded"], true, "{}", results[2]);

    // Only the part that changed needs another look. The rest keep the approvals they had in the live model.
    let shown = w.ok(&["show", "fix"]);
    assert_eq!(shown["seed"]["kind"], "fix");
    assert_eq!(shown["seed"]["failed"]["problems"][0]["code"], "column_gone");
    assert_eq!(part(&shown, "Customer")["review"]["state"], "approved");
    assert_eq!(part(&shown, "Customer")["review"]["by"], "rosa");
    assert_eq!(part(&shown, "Customer")["review"]["carried_from"], started_from.as_str());
    assert_eq!(part(&shown, "Customer")["from_live"], "unchanged");
    assert_eq!(part(&shown, "shared")["review"]["state"], "approved");
    assert_eq!(part(&shown, "Order")["review"]["state"], "changed_since_approval", "{shown}");
    assert_eq!(part(&shown, "Order")["from_live"], "changed");
    assert_eq!(part(&shown, "Order")["live"]["bindings"][0]["columns"]["placed_on"], "bel_dat");
    assert_eq!(part(&shown, "Order")["bindings"][0]["columns"]["placed_on"], "beleg_datum");
    assert_eq!(part(&shown, "Order.chase")["review"]["state"], "not_reviewed");
    assert_eq!(part(&shown, "Order.chase")["from_live"], "unchanged");

    w.ok(&["approve", "fix", "--by", "rosa", "--part", "Order"]);
    let published = w.ok(&["publish", "fix", "--by", "rosa", "--out", &from]);
    assert_eq!(published["not_reviewed"], json!(["Order.chase"]), "{published}");
    let record: Value = serde_json::from_str(&std::fs::read_to_string(live.join("review.json")).unwrap()).unwrap();
    assert_eq!(record["kind"], "fix");
    assert_eq!(record["started_from"], started_from.as_str());
    assert_eq!(record["drafted_with_values"], true);
    // An approval that came along still says who gave it, and that it came with the live model.
    let customer = record["reviewed"].as_array().unwrap().iter().find(|r| r["part"] == "Customer").unwrap();
    assert_eq!(customer["by"], "rosa");
    assert_eq!(customer["carried_from"], started_from.as_str());
    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&live).unwrap()).unwrap();
    assert_eq!(compiled.ontology.object_types["Order"].security.read.level, "internal");
    assert_eq!(compiled.ontology.object_types["Order"].security.actions["chase"].run.level, "restricted");

    // The next sync loads again, from the renamed column.
    let synced = w.sync(&live);
    assert_eq!(synced["ok"], true, "{synced}");
    assert_eq!(synced["sync"]["version"], compiled.version.as_str(), "{synced}");
    let dated: i64 = w.client().query_one(r#"SELECT count(placed_on) FROM objects."Order""#, &[]).unwrap().get(0);
    assert_eq!(dated, 60);
    let moved: String = w.client().query_one(r#"SELECT placed_on::text FROM objects."Order" WHERE number = '5001'"#, &[]).unwrap().get(0);
    assert_eq!(moved, "2026-01-31", "the date didn't come from the renamed column");
}

#[test]
fn what_failed_reaches_a_model_by_shape_and_a_live_model_that_saw_values_needs_a_cleared_one() {
    // A model cleared for values wrote the live model, so the live model may quote them.
    let w = World::new("fixgate");
    w.ready("restricted");
    let live = w.live_model(&[]);
    let from = live.to_string_lossy().to_string();
    let quarantined: i64 = w.client().query_one(r#"SELECT count(*) FROM sepia.quarantine WHERE object_type = 'Order' AND resolved_sync IS NULL"#, &[]).unwrap().get(0);
    assert_eq!(quarantined, 1, "'gestern' isn't a date, so its order should be waiting");
    assert_eq!(w.onboard(&["start", "fix_none", "--from", &from, "--fix-quarantine", "Customer"])["ok"], false, "no customers are waiting");
    w.ok(&["start", "fix_orders", "--from", &from, "--fix-quarantine", "Order"]);
    w.ok(&["profile", "fix_orders"]);
    let shown = w.ok(&["show", "fix_orders"]);
    // The person in the manager reads what failed as it is.
    assert!(shown["seed"]["failed"]["reasons"][0]["reason"].as_str().unwrap().contains("gestern"), "{shown}");

    // A model that may only receive what's internal can't carry on from one that saw values.
    let url = format!("http://127.0.0.1:{}/v1", w.port);
    w.ok(&["endpoint", "fix_orders", "--endpoint", "small", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", "internal"]);
    let refused = w.onboard(&["draft", "fix_orders"]);
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused["errors"][0]["message"].as_str().unwrap().contains("the live model it starts from"), "{refused}");
    // A person can let it, on the record, and even then what failed reaches it by its shape.
    w.script(json!([{ "text": "Stuck." }]));
    let before = w.sent_count();
    let _ = w.onboard(&["draft", "fix_orders", "--allow-samples", "--by", "rosa"]);
    let sent = w.sent_since(before);
    assert!(sent.contains("1 row: `placed_on`: the value 'AAAAAAA' doesn't fit a date."), "{sent}");
    assert!(!sent.contains("gestern"), "a value reached the model: {sent}");
}

#[test]
fn a_model_not_cleared_for_values_fixes_without_seeing_any() {
    // Here the live model's own draft never saw values, so a model that isn't cleared for them can carry on.
    let w = World::new("fixshape");
    w.ready("internal");
    let live = w.live_model(&[]);
    let sync: i64 = w.client().query_one("SELECT max(id) FROM sepia.syncs", &[]).unwrap().get(0);
    // A value from a column that looks sensitive, and a merge that names the records it isn't sure of.
    w.client()
        .execute(
            r#"INSERT INTO sepia.quarantine (object_type, object_id, reasons, source_row, first_sync, last_sync) VALUES
               ('Customer', 'erp:1001', '["`bank_account`: the value ''DE8937040044053201301'' doesn''t fit a integer."]', '{}', $1, $1),
               ('Customer', 'erp:1002', '["These rows look like one Customer, but they hold different values for [name], so it isn''t sure they''re the same. They are: erp:1002, erp:1003."]', '{}', $1, $1)"#,
            &[&sync],
        )
        .unwrap();
    w.ok(&["start", "fix_customers", "--from", &live.to_string_lossy(), "--fix-quarantine", "Customer"]);
    w.ok(&["profile", "fix_customers"]);
    // The agent tries a change that turns every bank account away, so the trial's own reasons would quote them.
    w.script(json!([
        { "calls": [call("replace_in_draft", json!({ "file": "ontology", "find": "bank_account: { type: string", "replace": "bank_account: { type: integer" }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "text": "Stuck." },
    ]));
    let before = w.sent_count();
    let _ = w.onboard(&["draft", "fix_customers"]);
    let sent = w.sent_since(before);
    assert!(sent.contains("Rows of Customer fail their checks"), "the agent wasn't told: {sent}");
    assert!(sent.contains("isn't shown, not even by its shape"), "{sent}");
    assert!(sent.contains("They are several source records."), "{sent}");
    let tried = &w.tool_results_of("fix_customers")[1];
    assert_eq!(tried["types"]["Customer"]["quarantined"], 20, "{tried}");
    for held_back in ["DE893704", "AA99999", "erp:1003", "Geheimnis", "firma.example"] {
        assert!(!sent.contains(held_back), "{held_back} reached a model not cleared for it: {sent}");
    }
    // A person reads what failed as it is while it's being fixed. Once that's over, nothing from the source stays with it.
    assert!(w.ok(&["show", "fix_customers"])["seed"]["failed"].to_string().contains("DE893704"));
    w.ok(&["abandon", "fix_customers"]);
    let kept = w.ok(&["show", "fix_customers"])["seed"]["failed"].to_string();
    assert!(!kept.contains("DE893704") && !kept.contains("AA99999") && !kept.contains("erp:1003"), "{kept}");
    assert!(kept.contains("They are several source records."), "{kept}");
}

/// Waits for the last run of a kind about an onboarding to finish, and gives what came of it.
fn finished(w: &World, kind: &str, about: &str) -> (bool, Value) {
    for _ in 0..1200 {
        let row = w.client().query_opt("SELECT ok, result FROM sepia.pipeline_runs WHERE kind = $1 AND about = $2 AND finished_at IS NOT NULL ORDER BY id DESC LIMIT 1", &[&kind, &about]).unwrap();
        if let Some(row) = row {
            return (row.get::<_, Option<bool>>(0) == Some(true), row.get::<_, Option<Value>>(1).unwrap_or(Value::Null));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the {kind} of {about} didn't finish in two minutes");
}

/// Data health: rows in quarantine arrive in the data manager's Decisions, and Sepia drafts their fix on its own,
/// through the server's worker. The model is cleared only for what's internal, so what failed reaches it by its shape,
/// and no value from the source does. A clerk's Decisions has none of it.
#[test]
fn sepia_drafts_a_fix_on_its_own_and_its_model_gets_nothing_above_it() {
    let w = World::new("autofix");
    // The server's worker runs with the server's environment, where a source's login is set. This source's name is
    // used by no other test, so setting it here changes nothing for them.
    unsafe { std::env::set_var("SEPIA_SOURCE_AUTOFIX_DSN", &w.source) };
    // And it runs from the checkout, where the connectors are, as the server does. Every other test here gives its
    // commands their folder, so this changes nothing for them.
    std::env::set_current_dir(repo()).unwrap();
    let bindings = BINDINGS.replace("erp: {", "autofix: {").replace("from: erp.", "from: autofix.");
    w.ok(&["start", "firm", "--goal", GOAL, "--source", "autofix=postgres"]);
    w.ok(&["profile", "firm"]);
    let url = format!("http://127.0.0.1:{}/v1", w.port);
    w.ok(&["endpoint", "firm", "--endpoint", "fake", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", "internal"]);
    w.script(draft_script(ONTOLOGY, &bindings));
    w.ok(&["draft", "firm"]);
    w.ok(&["approve", "firm", "--by", "rosa"]);
    let live = w.live();
    w.ok(&["publish", "firm", "--by", "rosa", "--out", &live.to_string_lossy()]);
    let synced = w.sync(&live);
    assert_eq!(synced["ok"], true, "{synced}");
    assert_eq!(synced["sync"]["open_quarantine"], 1, "'gestern' isn't a date, so its order waits: {synced}");

    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&live).unwrap()).unwrap_or_else(|o| panic!("{:?}", o.errors));
    let mut e = Engine::open(&compiled, &w.store).unwrap();
    let mut client = w.client();
    let rosa = actors::add(&mut client, &compiled.ontology, "rosa", "person", "restricted", &["finance".to_string()], None).unwrap();
    let ida = actors::add(&mut client, &compiled.ontology, "ida", "person", "internal", &[], None).unwrap();
    let (rosa, ida) = (e.authenticate(&rosa).unwrap(), e.authenticate(&ida).unwrap());
    let worker = manager::Worker { program: PathBuf::from(env!("CARGO_BIN_EXE_sepia-worker")), python: Some(python()), store: w.store.clone(), model_dir: live.clone(), drafts_dir: Some(w.work.clone()) };
    let problem = |e: &mut Engine<'_>| {
        let queue = e.call(&rosa, "decisions", &json!({ "kind": "data" }));
        queue["choices"].as_array().unwrap().iter().find(|c| c["key"] == "data:quarantine:Order").cloned().unwrap_or_else(|| panic!("no problem for the order: {queue}"))
    };
    assert_eq!(problem(&mut e)["fix"]["waiting_for"], "the_next_minute");

    // On the server's minute, Sepia starts a fix from the live model, and its profile runs.
    let started = manager::draft_fixes(&mut e, &worker);
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(started[0]["for"], "data:quarantine:Order", "{started:?}");
    let name = started[0]["name"].as_str().unwrap_or_else(|| panic!("{started:?}")).to_string();
    let (ok, result) = finished(&w, "profile", &name);
    assert!(ok, "{result}");
    // On the next, it drafts it.
    w.script(json!([
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "A day that isn't a date waits in quarantine, as it should.", "guesses": [] }))] },
    ]));
    let before = w.sent_count();
    let drafting = manager::draft_fixes(&mut e, &worker);
    assert_eq!(drafting.len(), 1, "{drafting:?}");
    let (ok, result) = finished(&w, "draft", &name);
    assert!(ok, "{result}");
    let sent = w.sent_since(before);
    assert!(sent.contains("Rows of Order fail their checks"), "the model wasn't told what failed: {sent}");
    for held_back in ["gestern", "Geheimnis", "DE893704", "firma.example"] {
        assert!(!sent.contains(held_back), "{held_back} reached a model not cleared for it: {sent}");
    }
    // Nobody let it see values, and it didn't.
    let row = w.client().query_one("SELECT samples_allowed_by, draft_saw_values, state FROM sepia.onboardings WHERE name = $1", &[&name]).unwrap();
    assert_eq!((row.get::<_, Option<String>>(0), row.get::<_, bool>(1), row.get::<_, String>(2).as_str()), (None, false, "drafted"));

    // The problem carries its drafted fix, which isn't asked as a change of its own as well.
    let fixed = problem(&mut e);
    assert_eq!((fixed["fix"]["change"].as_str(), fixed["fix"]["state"].as_str()), (Some(name.as_str()), Some("drafted")), "{fixed}");
    let all = e.call(&rosa, "decisions", &json!({}));
    assert!(!all["choices"].as_array().unwrap().iter().any(|c| c["opens"]["change"] == json!(name)), "{all}");
    assert_eq!(e.call(&rosa, "data_health", &json!({}))["fixes_to_review"], 1);
    // A clerk's Decisions has none of it, and counts none.
    let clerks = e.call(&ida, "decisions", &json!({}));
    assert_eq!(clerks["kinds"]["data"], 0, "{clerks}");
    assert!(!clerks.to_string().contains("gestern") && !clerks.to_string().contains("quarantine"), "{clerks}");
    // Nothing more is drafted for it.
    assert!(manager::draft_fixes(&mut e, &worker).is_empty());
    let abandoned = manager::onboarding_step(&mut e, &rosa, &worker, &name, &json!({ "do": "abandon" }));
    assert_eq!(abandoned["state"], "abandoned", "{abandoned}");
    assert!(manager::draft_fixes(&mut e, &worker).is_empty(), "an abandoned fix is a person's choice");
}

#[test]
fn growing_the_model_needs_only_whats_new_reviewed_and_an_older_draft_keeps_what_was_published_since() {
    let w = World::new("grow");
    w.ready("restricted");
    let live = w.live_model(&[]);
    let from = live.to_string_lossy().to_string();
    // Only growing brings in another source, and only one the live model doesn't read already.
    assert_eq!(w.onboard(&["start", "nope", "--from", &from, "--fix-quarantine", "Order", "--source", "crm=postgres"])["ok"], false);
    assert_eq!(w.onboard(&["start", "nope", "--from", &from, "--goal", "More.", "--source", "erp=postgres"])["ok"], false);
    let grown = w.ok(&["start", "lines", "--from", &from, "--goal", "Also see what's on each order.", "--source", "crm=postgres"]);
    assert_eq!(grown["approvals_carried"], 4, "{grown}");
    assert_eq!(grown["sources"], json!([{ "name": "erp", "connector": "postgres" }, { "name": "crm", "connector": "postgres" }]));
    w.ok(&["start", "other", "--from", &from, "--goal", "Something else."]);
    w.ok(&["profile", "lines"]);
    w.ok(&["profile", "other"]);
    let order_line = "  OrderLine:\n    meaning: \"One thing on an order.\"\n    title: article\n    properties:\n      article: { type: string, required: true, meaning: \"What was ordered.\" }\n      quantity: { type: integer, meaning: \"How many.\" }\n    security:\n      read: { level: internal }\n";
    let its_binding = "  - object_type: OrderLine\n    from: crm.public.auf_p\n    source_key: [belnr, pos]\n    columns:\n      article: artnr\n      quantity: mng\n";
    w.script(json!([
        { "calls": [
            call("replace_in_draft", json!({ "file": "ontology", "find": "  Order:\n", "replace": format!("{order_line}  Order:\n") })),
            call("replace_in_draft", json!({ "file": "bindings", "find": "      customer: { column: kdnr }\n", "replace": format!("      customer: {{ column: kdnr }}\n{its_binding}") })),
            call("replace_in_draft", json!({ "file": "bindings", "find": "  erp: { connector: postgres, timezone: UTC }\n", "replace": "  erp: { connector: postgres, timezone: UTC }\n  crm: { connector: postgres, timezone: UTC }\n" })),
        ] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "Order lines are in.", "guesses": [] }))] },
    ]));
    let drafted = w.onboard(&["draft", "lines"]);
    assert_eq!(drafted["ok"], true, "{drafted} {:?}", w.tool_results_of("lines"));
    let sent = w.sent_text();
    assert!(sent.contains("The firm wants it to do more: Also see what's on each order."));
    assert!(sent.contains("`crm` (postgres)"), "the agent wasn't told of the new source");
    let results = w.tool_results_of("lines");
    assert_eq!(results[3]["types"]["OrderLine"]["records"], 120, "{}", results[3]);
    let shown = w.ok(&["show", "lines"]);
    assert_eq!(part(&shown, "OrderLine")["from_live"], "new");
    assert_eq!(part(&shown, "OrderLine")["review"]["state"], "not_reviewed");
    for kept in ["Customer", "Order", "Order.chase"] {
        assert_eq!(part(&shown, kept)["review"]["state"], "approved", "{kept}: {shown}");
        assert_eq!(part(&shown, kept)["from_live"], "unchanged", "{kept}: {shown}");
    }
    // A new source is something the types share, so that needs another look too.
    assert_eq!(part(&shown, "shared")["review"]["state"], "changed_since_approval", "{shown}");
    assert_eq!(shown["removed_from_live"], json!([]));

    // The other draft started from the same live model, and changes nothing.
    w.script(json!([{ "calls": [call("try_draft", json!({}))] }, { "calls": [call("finish", json!({ "summary": "Nothing to change.", "guesses": [] }))] }]));
    w.ok(&["draft", "other"]);

    // Nobody looked at the new type, so it goes out at the top, and the rest keep their levels.
    w.ok(&["approve", "lines", "--by", "rosa", "--part", "shared"]);
    let published = w.ok(&["publish", "lines", "--by", "rosa", "--out", &from]);
    assert_eq!(published["not_reviewed"], json!(["OrderLine"]), "{published}");
    // It's for what it was for, and for what it grew for, so a later fix knows both.
    let record: Value = serde_json::from_str(&std::fs::read_to_string(live.join("review.json")).unwrap()).unwrap();
    assert_eq!(record["goal"], format!("{GOAL}\nAlso see what's on each order."));
    assert_eq!(record["kind"], "grow");
    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&live).unwrap()).unwrap();
    assert_eq!(compiled.ontology.object_types["OrderLine"].security.read.level, "restricted");
    assert_eq!(compiled.ontology.object_types["Order"].security.read.level, "internal");
    // The older draft doesn't hold the order lines, and publishing it doesn't take them out: it's put on top of them.
    let later = w.ok(&["publish", "other", "--by", "rosa", "--out", &from]);
    assert_eq!(later["version"], compiled.version.as_str(), "{later}");
    assert_eq!(version_of(&live), compiled.version, "the older draft undid what was published since");
    // The next sync reads the new source too.
    let synced = w.sync(&live);
    assert_eq!(synced["ok"], true, "{synced}");
    assert_eq!(synced["sync"]["types"]["OrderLine"]["seen"], 120, "{synced}");
}

/// The steps that add a type read from one table of `source` to a draft.
fn adds_a_type(ty: &str, source: &str, table: &str, key: &str, column: &str) -> Value {
    let definition = format!("  {ty}:\n    meaning: \"One {ty}.\"\n    title: name\n    properties:\n      name: {{ type: string, required: true, meaning: \"What it's called.\" }}\n    security:\n      read: {{ level: internal }}\n");
    let binding = format!("  - object_type: {ty}\n    from: {source}.public.{table}\n    source_key: {key}\n    columns:\n      name: {column}\n");
    json!([
        { "calls": [
            call("replace_in_draft", json!({ "file": "ontology", "find": "  Order:\n", "replace": format!("{definition}  Order:\n") })),
            call("replace_in_draft", json!({ "file": "bindings", "find": "      customer: { column: kdnr }\n", "replace": format!("      customer: {{ column: kdnr }}\n{binding}") })),
            call("replace_in_draft", json!({ "file": "bindings", "find": "  erp: { connector: postgres, timezone: UTC }\n", "replace": format!("  erp: {{ connector: postgres, timezone: UTC }}\n  {source}: {{ connector: postgres, timezone: UTC }}\n") })),
        ] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": format!("{ty} is in."), "guesses": [format!("Every {ty} has a name.")] }))] },
    ])
}

/// What people ask for while a change waits joins it: the draft carries on with both, and what joined can be left out
/// again until it's drafted, which brings the draft back exactly as it was reviewed.
#[test]
fn a_source_connected_while_a_change_waits_joins_it_and_can_be_left_out() {
    let w = World::new("joins");
    w.ready("restricted");
    let live = w.live_model(&[]);
    let from = live.to_string_lossy().to_string();
    w.ok(&["start", "grow_1", "--from", &from, "--goal", "Also see what's on each order.", "--source", "crm=postgres"]);
    w.ok(&["profile", "grow_1"]);
    w.script(adds_a_type("OrderLine", "crm", "auf_p", "[belnr, pos]", "artnr"));
    let drafted = w.onboard(&["draft", "grow_1"]);
    assert_eq!(drafted["ok"], true, "{drafted} {:?}", w.tool_results_of("grow_1"));
    w.ok(&["approve", "grow_1", "--by", "rosa"]);
    let before = w.ok(&["show", "grow_1"]);

    // A source it reads already, or a change that's over, takes nothing in.
    assert_eq!(w.onboard(&["join", "grow_1", "--goal", "Again.", "--source", "crm=postgres"])["ok"], false);
    assert_eq!(w.onboard(&["join", "firm", "--goal", "More.", "--source", "desk=postgres"])["ok"], false);

    let joined = w.ok(&["join", "grow_1", "--goal", "Also see the deliveries.", "--source", "desk=postgres", "--from", &from, "--by", "tomas"]);
    assert_eq!(joined["sources"], json!([{ "name": "erp", "connector": "postgres" }, { "name": "crm", "connector": "postgres" }, { "name": "desk", "connector": "postgres" }]), "{joined}");
    assert_eq!(w.ok(&["show", "grow_1"])["state"], "connected");
    // It can't go live half done, and leaving out what joined makes it ready again, with every approval.
    assert_eq!(w.onboard(&["publish", "grow_1", "--by", "rosa", "--out", &from])["ok"], false);
    let left = w.ok(&["leave-out", "grow_1"]);
    assert_eq!((left["state"].as_str(), &left["sources"]), (Some("drafted"), &json!(["desk"])), "{left}");
    let back = w.ok(&["show", "grow_1"]);
    assert_eq!((&back["parts"], &back["trial"], &back["goal"]), (&before["parts"], &before["trial"], &before["goal"]));
    assert_eq!(w.onboard(&["leave-out", "grow_1"])["ok"], false, "there's nothing left to leave out");

    // It joins again, and this time it's drafted: the agent is told what's new, and what was there stays.
    w.ok(&["join", "grow_1", "--goal", "Also see the deliveries.", "--source", "desk=postgres", "--from", &from, "--by", "tomas"]);
    w.ok(&["profile", "grow_1"]);
    w.script(adds_a_type("Delivery", "desk", "lieferung", "id", "id"));
    let drafted = w.onboard(&["draft", "grow_1"]);
    assert_eq!(drafted["ok"], true, "{drafted} {:?}", w.tool_results_of("grow_1"));
    let sent = w.sent_text();
    assert!(sent.contains("The firm asked for more since: Also see the deliveries.") && sent.contains("`desk` (postgres)"), "the agent wasn't told what joined");
    let shown = w.ok(&["show", "grow_1"]);
    for (name, state) in [("OrderLine", "approved"), ("Customer", "approved"), ("Delivery", "not_reviewed")] {
        assert_eq!(part(&shown, name)["review"]["state"], state, "{name}: {shown}");
    }
    // Nobody has checked what the first draft assumed, so it's still there to check.
    assert_eq!(shown["guesses"], json!(["Every OrderLine has a name.", "Every Delivery has a name."]));
    // What's drafted is part of the change now, so it's changed by asking, not left out.
    assert_eq!(w.onboard(&["leave-out", "grow_1"])["ok"], false);
    w.ok(&["approve", "grow_1", "--by", "rosa"]);
    w.ok(&["publish", "grow_1", "--by", "rosa", "--out", &from]);
    let record: Value = serde_json::from_str(&std::fs::read_to_string(live.join("review.json")).unwrap()).unwrap();
    assert_eq!(record["goal"], format!("{GOAL}\nAlso see what's on each order.\nAlso see the deliveries."));
    let synced = w.sync(&live);
    assert_eq!((synced["sync"]["types"]["OrderLine"]["seen"].as_i64(), synced["sync"]["types"]["Delivery"]["seen"].as_i64()), (Some(120), Some(20)), "{synced}");
}

/// Two changes from the same live model that touch the same type: the second holds both once the first is published,
/// and waits for a person to look at the type again. One the live model no longer fits goes back to be drafted.
#[test]
fn a_change_whose_type_somebody_else_changed_too_waits_for_another_look() {
    let w = World::new("bothchanged");
    w.ready("restricted");
    let live = w.live_model(&[]);
    let from = live.to_string_lossy().to_string();
    let edit = |find: &str, replace: &str| {
        json!([
            { "calls": [call("replace_in_draft", json!({ "file": "ontology", "find": find, "replace": replace }))] },
            { "calls": [call("try_draft", json!({}))] },
            { "calls": [call("finish", json!({ "summary": "Done.", "guesses": [] }))] },
        ])
    };
    let city = "      country: { type: string, meaning: \"Its country.\" }\n";
    for (name, find, replace) in [
        ("first", "A firm that buys from us.", "Whoever pays us.".to_string()),
        ("second", city, format!("{city}      nickname: {{ type: string, meaning: \"What we call it.\" }}\n")),
        ("third", "    security:\n      read: { level: internal }\n  Order:\n", "    functions:\n      is_local:\n        returns: boolean\n        expression: \"country == 'DE'\"\n        meaning: \"Whether it's in Germany.\"\n    security:\n      read: { level: internal }\n  Order:\n".to_string()),
    ] {
        w.ok(&["start", name, "--from", &from, "--goal", "A change."]);
        w.ok(&["profile", name]);
        w.script(edit(find, &replace));
        let drafted = w.onboard(&["draft", name]);
        assert_eq!(drafted["ok"], true, "{drafted} {:?}", w.tool_results_of(name));
        w.ok(&["approve", name, "--by", "rosa"]);
    }
    w.ok(&["publish", "first", "--by", "rosa", "--out", &from]);
    let live_now = version_of(&live);

    let again = w.onboard(&["publish", "second", "--by", "rosa", "--out", &from]);
    assert_eq!(again["ok"], false, "{again}");
    assert!(again["errors"][0]["message"].as_str().unwrap().contains("published changes to Customer since"), "{again}");
    assert_eq!(version_of(&live), live_now, "it went out without another look");
    let shown = w.ok(&["show", "second"]);
    assert_eq!((shown["state"].as_str(), part(&shown, "Customer")["review"]["state"].as_str()), (Some("drafted"), Some("changed_since_approval")), "{shown}");
    assert_eq!(part(&shown, "Order")["review"]["state"], "approved");
    w.ok(&["approve", "second", "--by", "rosa", "--part", "Customer"]);
    w.ok(&["publish", "second", "--by", "rosa", "--out", &from]);
    let text = std::fs::read_to_string(live.join("ontology.yaml")).unwrap();
    assert!(text.contains("Whoever pays us.") && text.contains("nickname"), "{text}");

    // The country goes from the live model, and the third change counts on it.
    w.ok(&["start", "fourth", "--from", &from, "--goal", "No countries."]);
    w.ok(&["profile", "fourth"]);
    w.script(json!([
        { "calls": [
            call("replace_in_draft", json!({ "file": "ontology", "find": text.lines().skip_while(|l| l.trim() != "country:").take(3).map(|l| format!("{l}\n")).collect::<String>(), "replace": "" })),
            call("replace_in_draft", json!({ "file": "bindings", "find": "      country: lkz\n", "replace": "" })),
        ] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "Done.", "guesses": [] }))] },
    ]));
    let drafted = w.onboard(&["draft", "fourth"]);
    assert_eq!(drafted["ok"], true, "{drafted} {:?}", w.tool_results_of("fourth"));
    w.ok(&["approve", "fourth", "--by", "rosa"]);
    w.ok(&["publish", "fourth", "--by", "rosa", "--out", &from]);
    let live_now = version_of(&live);
    let refused = w.onboard(&["publish", "third", "--by", "rosa", "--out", &from]);
    assert!(refused["errors"][0]["message"].as_str().is_some_and(|m| m.contains("needs drafting again")), "{refused}");
    assert_eq!(version_of(&live), live_now);
    assert_eq!(w.ok(&["show", "third"])["state"], "changes_requested");
}

#[test]
fn a_refused_login_stays_out_of_what_comes_back() {
    let w = World::new("login");
    w.ok(&["start", "firm", "--goal", GOAL, "--source", "erp=postgres"]);
    // A login the database refuses, and one it can't even take apart. Either can be quoted by what the library says.
    for (login, secrets) in [
        (&store::dsn("nothing").replace("user=sepia password=sepia-dev", "user=nobody_here password=hunter2pass"), vec!["nobody_here", "hunter2pass"]),
        (&format!("postgresql://someone:p%zzhunter3@{}:{}/nothing", store::address().0, store::address().1), vec!["someone", "hunter3"]),
    ] {
        let mut command = w.worker();
        command.env("SEPIA_SOURCE_ERP_DSN", login).args(["onboard", "profile", "firm", "--store", &w.store, "--work"]).arg(&w.work);
        let output = command.output().unwrap();
        let said = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        assert!(said.contains("Can't connect to `erp`"), "{said}");
        for secret in secrets {
            assert!(!said.contains(secret), "{secret} came back: {said}");
        }
    }
}

// Change requests: one flow, reviewed part by part at each reviewer's clearance, published and rolled back.

/// A person with a role, which decides the spaces their rail shows.
fn with_role(client: &mut Client, person: &str, role: &str, spaces: &[&str]) {
    let spaces: Vec<String> = spaces.iter().map(|s| s.to_string()).collect();
    client.execute("INSERT INTO sepia.roles (id, name, spaces) VALUES ($1, $1, $2) ON CONFLICT (id) DO NOTHING", &[&role, &spaces]).unwrap();
    client.execute("UPDATE sepia.actors SET role = $2 WHERE id = $1", &[&person, &role]).unwrap();
}

/// Two people ask for something while one change is open, so both are in it. The second asks while the first is still
/// being read and drafted, and is taken in after. Each one's words are read at their own clearance: Olga is told that
/// Rosa added to her change and which source, and nothing of what Rosa wrote.
#[test]
fn what_two_people_ask_for_is_one_change_and_each_reads_only_words_theyre_cleared_for() {
    let w = World::new("together");
    unsafe { std::env::set_var("SEPIA_SOURCE_TOGETHER_DSN", &w.source) };
    unsafe { std::env::set_var("SEPIA_SOURCE_DEPOT_DSN", &w.source) };
    std::env::set_current_dir(repo()).unwrap();
    let bindings = BINDINGS.replace("erp: {", "together: {").replace("from: erp.", "from: together.");
    w.ok(&["start", "firm", "--goal", GOAL, "--source", "together=postgres"]);
    w.ok(&["profile", "firm"]);
    let url = format!("http://127.0.0.1:{}/v1", w.port);
    w.ok(&["endpoint", "firm", "--endpoint", "fake", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", "internal"]);
    w.script(draft_script(ONTOLOGY, &bindings));
    w.ok(&["draft", "firm"]);
    w.ok(&["approve", "firm", "--by", "rosa"]);
    let live = w.live();
    w.ok(&["publish", "firm", "--by", "rosa", "--out", &live.to_string_lossy()]);
    assert_eq!(w.sync(&live)["ok"], true);

    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&live).unwrap()).unwrap_or_else(|o| panic!("{:?}", o.errors));
    let mut e = Engine::open(&compiled, &w.store).unwrap();
    let mut client = w.client();
    let rosa = actors::add(&mut client, &compiled.ontology, "rosa", "person", "restricted", &["finance".to_string()], None).unwrap();
    let olga = actors::add(&mut client, &compiled.ontology, "olga", "person", "internal", &[], None).unwrap();
    with_role(&mut client, "olga", "data", &["home", "build"]);
    let (rosa, olga) = (e.authenticate(&rosa).unwrap(), e.authenticate(&olga).unwrap());
    let worker = manager::Worker { program: PathBuf::from(env!("CARGO_BIN_EXE_sepia-worker")), python: Some(python()), store: w.store.clone(), model_dir: live.clone(), drafts_dir: Some(w.work.clone()) };

    let nothing_more = json!([{ "calls": [call("try_draft", json!({}))] }, { "calls": [call("finish", json!({ "summary": "Nothing to change.", "guesses": [] }))] }]);
    let mut script = nothing_more.as_array().unwrap().clone();
    let edits = adds_a_type("Delivery", "depot", "lieferung", "id", "id").to_string().replace("  erp: {", "  together: {");
    script.extend(serde_json::from_str::<Value>(&edits).unwrap().as_array().unwrap().iter().cloned());
    w.script(Value::Array(script));
    let olgas = manager::start_onboarding(&mut e, &olga, &worker, &json!({ "grow": "Say whether each order still waits for us." }));
    let name = olgas["name"].as_str().unwrap_or_else(|| panic!("{olgas}")).to_string();
    // Rosa asks once Olga's is being drafted. Any sooner, and one draft could take in both.
    let drafting = |client: &mut Client| client.query_opt("SELECT 1 FROM sepia.pipeline_runs WHERE about = $1 AND kind = 'draft'", &[&name]).unwrap().is_some();
    let started = std::time::Instant::now();
    while !drafting(&mut client) {
        assert!(started.elapsed().as_secs() < 120, "Olga's was never drafted");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let rosas = manager::start_onboarding(&mut e, &rosa, &worker, &json!({ "grow": "Deliveries, for the salary review.", "sources": [{ "name": "depot", "connector": "postgres", "every_minutes": 60 }] }));
    assert_eq!((rosas["name"].as_str(), &rosas["joined"]), (Some(name.as_str()), &json!(true)), "{rosas}");
    // The same source can't be added twice, whether it's waiting or live.
    for taken in ["depot", "together"] {
        let refused = manager::start_onboarding(&mut e, &rosa, &worker, &json!({ "grow": "Again.", "sources": [{ "name": taken, "connector": "postgres" }] }));
        assert_eq!(refused["error"], "source_exists", "{refused}");
    }

    // Both are read and drafted in turn, and then nothing waits.
    let mut done = Value::Null;
    for _ in 0..1200 {
        done = e.call(&rosa, "change", &json!({ "name": name }));
        if done["working"].is_null() && done["joined"][0]["open"] == false {
            break;
        }
        assert!(done["failed"].is_null(), "{done} {:?}", w.tool_results_of(&name));
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!((done["state"].as_str(), &done["joined"][0]["open"]), (Some("drafted"), &json!(false)), "{done} {:?}", w.tool_results_of(&name));
    assert_eq!(done["described"], "Say whether each order still waits for us.\nDeliveries, for the salary review.", "{done}");
    let drafts: i64 = client.query_one("SELECT count(*) FROM sepia.pipeline_runs WHERE about = $1 AND kind = 'draft' AND ok", &[&name]).unwrap().get(0);
    assert_eq!(drafts, 2, "one draft for each, one after the other");
    let open = e.call(&rosa, "changes", &json!({}));
    assert_eq!((open["waiting"].as_array().map(Vec::len), &open["waiting"][0]["sources"]), (Some(1), &json!(["depot"])), "{open}");

    let hers = e.call(&olga, "change", &json!({ "name": name }));
    assert_eq!(hers["described"], "Say whether each order still waits for us.", "{hers}");
    assert_eq!((&hers["joined"][0]["said"], &hers["joined"][0]["by"], &hers["joined"][0]["sources"][0]["name"]), (&Value::Null, &json!("rosa"), &json!("depot")), "{hers}");
    for said in [hers.to_string(), e.call(&olga, "changes", &json!({})).to_string()] {
        assert!(!said.contains("salary review"), "words above her reached her: {said}");
    }
}

/// A change described by a data manager outside finance touches orders, which they may read, and customers' bank
/// accounts, which it puts in finance. They see and approve only the orders. Nobody reviews the customers, so they
/// publish at restricted. Someone without Build can't publish or roll back. Rolling it back would let people outside
/// finance see bank accounts again, so the rollback waits for someone in finance to review it, and the store follows.
#[test]
fn a_change_is_reviewed_at_each_reviewers_clearance_and_a_rollback_that_widens_waits_for_review() {
    let w = World::new("change");
    // The server's worker runs with the server's environment, as in the test of Sepia's own fixes, and this source's
    // name is used by no other test.
    unsafe { std::env::set_var("SEPIA_SOURCE_CHANGES_DSN", &w.source) };
    std::env::set_current_dir(repo()).unwrap();
    let bindings = BINDINGS.replace("erp: {", "changes: {").replace("from: erp.", "from: changes.");
    w.ok(&["start", "firm", "--goal", GOAL, "--source", "changes=postgres"]);
    w.ok(&["profile", "firm"]);
    let url = format!("http://127.0.0.1:{}/v1", w.port);
    w.ok(&["endpoint", "firm", "--endpoint", "fake", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", "internal"]);
    w.script(draft_script(ONTOLOGY, &bindings));
    w.ok(&["draft", "firm"]);
    w.ok(&["approve", "firm", "--by", "rosa"]);
    let live = w.live();
    w.ok(&["publish", "firm", "--by", "rosa", "--out", &live.to_string_lossy()]);
    assert_eq!(w.sync(&live)["ok"], true);

    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&live).unwrap()).unwrap_or_else(|o| panic!("{:?}", o.errors));
    let mut e = Engine::open(&compiled, &w.store).unwrap();
    let mut client = w.client();
    let rosa = actors::add(&mut client, &compiled.ontology, "rosa", "person", "restricted", &["finance".to_string()], None).unwrap();
    let olga = actors::add(&mut client, &compiled.ontology, "olga", "person", "internal", &[], None).unwrap();
    let ida = actors::add(&mut client, &compiled.ontology, "ida", "person", "internal", &[], None).unwrap();
    with_role(&mut client, "olga", "data", &["home", "build"]);
    with_role(&mut client, "ida", "clerk", &["home", "decisions"]);
    let (rosa, olga, ida) = (e.authenticate(&rosa).unwrap(), e.authenticate(&olga).unwrap(), e.authenticate(&ida).unwrap());
    let worker = manager::Worker { program: PathBuf::from(env!("CARGO_BIN_EXE_sepia-worker")), python: Some(python()), store: w.store.clone(), model_dir: live.clone(), drafts_dir: Some(w.work.clone()) };

    // Olga describes it, and Sepia reads the sources again and drafts it in one go, with the model set for modelling.
    let protected = "      read: { level: internal }\n      properties:\n        bank_account: { level: internal, compartments: [finance] }\n  Order:\n";
    let waits = "        meaning: \"Whether it's still open.\"\n      waits:\n        returns: boolean\n        expression: \"status == 'open'\"\n        meaning: \"Whether it still waits for us.\"\n    actions:\n";
    w.script(json!([
        { "calls": [
            call("replace_in_draft", json!({ "file": "ontology", "find": "      read: { level: internal }\n  Order:\n", "replace": protected })),
            call("replace_in_draft", json!({ "file": "ontology", "find": "        meaning: \"Whether it's still open.\"\n    actions:\n", "replace": waits })),
        ] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "Bank accounts go to finance, and an order says whether it waits.", "guesses": [] }))] },
    ]));
    let started = manager::start_onboarding(&mut e, &olga, &worker, &json!({ "grow": "Say whether each order still waits for us." }));
    let name = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    let (ok, result) = finished(&w, "profile", &name);
    assert!(ok, "{result}");
    let (ok, result) = finished(&w, "draft", &name);
    assert!(ok, "{result} {:?}", w.tool_results_of(&name));

    // Olga sees the orders' part and nothing of the customers': not named, not counted, and not on the map.
    let hers = e.call(&olga, "change", &json!({ "name": name }));
    let parts: Vec<&str> = hers["parts"].as_array().unwrap_or_else(|| panic!("{hers}")).iter().filter(|p| p["change"] != "unchanged").map(|p| p["part"].as_str().unwrap()).collect();
    assert_eq!(parts, ["Order"], "{hers}");
    assert_eq!(hers["to_review"], 1, "{hers}");
    assert_eq!(hers["described"], "Say whether each order still waits for us.");
    let order = hers["parts"].as_array().unwrap().iter().find(|p| p["part"] == "Order").unwrap();
    assert!(order["lines"].to_string().contains("Waits, worked out"), "{order}");
    let said = hers.to_string();
    // Customers themselves are at internal, so their name is hers to read. What changes about them isn't.
    for hidden in ["bank_account", "Bank account", "finance"] {
        assert!(!said.contains(hidden), "{hidden} reached a reviewer not cleared for it: {said}");
    }
    assert!(hers["drafted"]["summary"].is_null(), "what Sepia wrote is for someone cleared for everything: {hers}");
    let listed = e.call(&olga, "changes", &json!({}));
    let mine = listed["waiting"].as_array().unwrap().iter().find(|c| c["name"] == json!(name)).cloned().unwrap_or_else(|| panic!("{listed}"));
    assert_eq!(mine["parts"], 1, "{mine}");
    // Rosa is cleared for everything, and sees both.
    let rosas = e.call(&rosa, "change", &json!({ "name": name }));
    let customer = rosas["parts"].as_array().unwrap().iter().find(|p| p["part"] == "Customer").cloned().unwrap_or_else(|| panic!("{rosas}"));
    assert!(customer["lines"].to_string().contains("Bank account needs internal, in finance"), "{customer}");
    // Each line says what it was and what it becomes.
    let needs = customer["lines"].as_array().unwrap().iter().find(|l| l["about"] == "Bank account").unwrap_or_else(|| panic!("{customer}"));
    assert_eq!((&needs["was"], &needs["now"]), (&json!({ "needs": "internal" }), &json!({ "needs": "internal, in finance" })), "{needs}");
    let waits = order["lines"].as_array().unwrap().iter().find(|l| l["about"] == "Waits").unwrap_or_else(|| panic!("{order}"));
    assert!(waits["was"].is_null() && waits["now"].is_string(), "{waits}");
    assert!(rosas["drafted"]["summary"].as_str().is_some_and(|s| s.contains("finance")), "{rosas}");
    // The trial counted every row, raised ones included, so its counts are only for someone cleared for everything:
    // Olga gets none, on a part or on the map, and Rosa gets them.
    assert!(order["tried"].is_null(), "{order}");
    assert!(hers["map"]["types"].as_array().unwrap().iter().all(|t| t["records"].is_null()), "{hers}");
    let rosas_order = rosas["parts"].as_array().unwrap().iter().find(|p| p["part"] == "Order").cloned().unwrap();
    assert!(rosas_order["tried"]["records"].as_i64().is_some(), "{rosas_order}");

    // Olga can't approve what she can't read, and approving everything approves only what she can.
    let refused = manager::onboarding_step(&mut e, &olga, &worker, &name, &json!({ "do": "approve", "parts": ["Customer"] }));
    assert_eq!(refused["error"], "not_a_part_you_may_review", "{refused}");
    // Nor what she hasn't seen: the orders are drafted again once she's opened the change, so her approval of what she
    // was shown isn't one of what's there now. Someone who opens it again approves that.
    let as_shown = json!({ "do": "approve", "parts": ["Order"], "hashes": { "Order": order["hash"] } });
    let redrafted = |from: &str, to: &str| w.client().execute("UPDATE sepia.onboardings SET ontology = replace(ontology, $2, $3) WHERE name = $1", &[&name, &from, &to]).unwrap();
    redrafted("Whether it still waits for us.", "Whether it's late.");
    let unseen = manager::onboarding_step(&mut e, &olga, &worker, &name, &as_shown);
    assert_eq!((unseen["error"].as_str(), unseen["message"].as_str()), (Some("changed_since_opened"), Some("This changed since you opened it. Look at it again.")), "{unseen}");
    let none_given = manager::onboarding_step(&mut e, &olga, &worker, &name, &json!({ "do": "approve", "parts": ["Order"], "hashes": {} }));
    assert_eq!(none_given["error"], "changed_since_opened", "{none_given}");
    // The worker checks it too, since it can be drafted again after the engine has looked.
    let raced = w.onboard(&["approve", &name, "--by", "olga", "--part", "Order", "--saw", &format!("Order={}", order["hash"].as_str().unwrap())]);
    assert!(raced["errors"][0]["message"].as_str().is_some_and(|m| m.starts_with("This changed since you opened it.")), "{raced}");
    assert_eq!(w.client().query_one("SELECT count(*) FROM sepia.onboarding_reviews WHERE name = $1 AND reviewed_by = 'olga'", &[&name]).unwrap().get::<_, i64>(0), 0);
    redrafted("Whether it's late.", "Whether it still waits for us.");
    let seen = manager::onboarding_step(&mut e, &olga, &worker, &name, &as_shown);
    assert_eq!(seen["approved"], json!(["Order"]), "{seen}");
    let approved = manager::onboarding_step(&mut e, &olga, &worker, &name, &json!({ "do": "approve" }));
    assert!(!approved["approved"].to_string().contains("Customer"), "{approved}");
    assert!(approved["approved"].to_string().contains("\"Order\""), "{approved}");
    // Nor can she let a model see values, which only someone cleared for everything can.
    let values = manager::onboarding_step(&mut e, &olga, &worker, &name, &json!({ "do": "draft", "allow_samples": true }));
    assert_eq!(values["error"], "not_cleared_for_everything", "{values}");

    // Ida's role has no Build: she can't read it, publish it or roll anything back, and each try is on the record.
    assert_eq!(e.call(&ida, "change", &json!({ "name": name }))["error"], "not_a_model_manager");
    assert_eq!(e.call(&ida, "changes", &json!({}))["error"], "not_a_model_manager");
    assert_eq!(manager::onboarding_step(&mut e, &ida, &worker, &name, &json!({ "do": "publish" }))["error"], "not_a_model_manager");
    assert_eq!(manager::start_onboarding(&mut e, &ida, &worker, &json!({ "roll_back": 1 }))["error"], "not_a_model_manager");
    let tries: i64 = w.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'ida' AND outcome = 'refused' AND tool LIKE 'manager.onboarding.%'", &[]).unwrap().get(0);
    assert_eq!(tries, 2, "every refused step is on the record");

    // A sync goes on through both of what's published below, and may have read the model as it was.
    let going: i64 = w.client().query_one("INSERT INTO sepia.pipeline_runs (kind, started_by) VALUES ('sync', 'olga') RETURNING id", &[]).unwrap().get(0);
    let next = |over: &str| -> i64 { w.client().query_one(&format!("SELECT count(*) FROM sepia.pipeline_runs WHERE kind = 'sync' AND id > $1 {over}"), &[&going]).unwrap().get(0) };
    // Publishing doesn't wait for the part nobody reviewed: it goes out at restricted, and the review says so.
    let published = manager::onboarding_step(&mut e, &olga, &worker, &name, &json!({ "do": "publish" }));
    assert_eq!(published["sync"]["started"], true, "{published}");
    assert_eq!(published["not_reviewed"], json!(["Customer"]), "{published}");
    assert_eq!(published["release"], 2, "the version it replaced was kept as 1: {published}");
    let grown = sepia_ontology::compile_full(&sepia_ontology::read_dir(&live).unwrap()).unwrap();
    assert_eq!(grown.ontology.object_types["Customer"].security.read.level, "restricted");
    assert_eq!(grown.ontology.object_types["Order"].security.read.level, "internal");
    assert!(grown.ontology.object_types["Order"].functions.contains_key("waits"));
    let after = e.call(&olga, "change", &json!({ "name": name }));
    assert_eq!(after["published"]["number"], 2, "{after}");
    assert_eq!(after["roll_back"]["to"], 1, "{after}");

    // Rolling back brings bank accounts back to everyone at internal, and so the customers an order links to, so it
    // waits for review. Olga isn't cleared for what it widens, so she can't see it or act on it.
    let rollback = manager::start_onboarding(&mut e, &olga, &worker, &json!({ "roll_back": 1, "reason": "The orders' new measure is wrong." }));
    assert_eq!(rollback["widens"], 2, "{rollback}");
    assert!(rollback["published"].is_null(), "{rollback}");
    let back = rollback["name"].as_str().unwrap().to_string();
    assert_eq!(e.call(&olga, "change", &json!({ "name": back }))["error"], "not_found");
    assert_eq!(manager::onboarding_step(&mut e, &olga, &worker, &back, &json!({ "do": "publish" }))["error"], "not_found");
    let listed = e.call(&olga, "changes", &json!({}));
    assert!(!listed["waiting"].as_array().unwrap().iter().any(|c| c["name"] == json!(back)), "{listed}");
    // Rosa is, and it can't publish until she's reviewed what widens.
    let waiting = manager::onboarding_step(&mut e, &rosa, &worker, &back, &json!({ "do": "publish" }));
    assert!(waiting["message"].as_str().is_some_and(|m| m.contains("lets people see more")), "{waiting}");
    let rosas = e.call(&rosa, "change", &json!({ "name": back }));
    assert_eq!(rosas["reason"], "The orders' new measure is wrong.");
    let customer = rosas["parts"].as_array().unwrap().iter().find(|p| p["part"] == "Customer").cloned().unwrap_or_else(|| panic!("{rosas}"));
    assert_eq!((customer["widens"].as_bool(), customer["review"]["state"].as_str()), (Some(true), Some("not_reviewed")), "{customer}");
    manager::onboarding_step(&mut e, &rosa, &worker, &back, &json!({ "do": "approve" }));
    // Once Rosa reviews it, it publishes as version 3, which is version 1 again, and the store follows.
    let published = manager::onboarding_step(&mut e, &rosa, &worker, &back, &json!({ "do": "publish" }));
    assert_eq!(published["release"], 3, "{published}");
    assert_eq!(version_of(&live), compiled.version, "it's version 1 again");
    // Once that sync is over, one more reads what's live now.
    assert_eq!(next(""), 0, "two syncs don't go at once");
    w.client().execute("UPDATE sepia.pipeline_runs SET finished_at = now(), ok = true WHERE id = $1", &[&going]).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while next("AND ok") == 0 && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert_eq!((next("AND ok"), next("")), (1, 1), "what was published is read as soon as the sync before it is over, once");
    let synced = w.sync(&live);
    assert_eq!(synced["ok"], true, "{synced}");
    let row = w.client().query_one("SELECT version, rolls_back_to FROM sepia.model_releases WHERE number = 3", &[]).unwrap();
    assert_eq!((row.get::<_, String>(0), row.get::<_, Option<i32>>(1)), (compiled.version.clone(), Some(1)));
    let first = e.call(&olga, "change", &json!({ "name": name }));
    assert_eq!(first["rolled_back"]["number"], 3, "{first}");
}

/// A model somebody wrote by hand has no approvals. A change to it raises only what it changes and nobody approved, and
/// a rollback raises nothing that was live: raising the rest would hide it from everyone who reads it now.
#[test]
fn a_change_leaves_what_it_doesnt_touch_as_its_live_even_if_nobody_approved_it() {
    let w = World::new("byhand");
    w.ready("restricted");
    let live = w.live_model(&[]);
    let from = live.to_string_lossy().to_string();
    std::fs::remove_file(live.join("review.json")).unwrap();
    let kept = |ty: &str| format!("{ty}:\n  meaning: \"Something kept by hand.\"\n  title: said\n  properties:\n    said: {{ type: string, required: true, meaning: \"What it says.\" }}\n  security:\n    read: {{ level: internal }}\n");
    let model = || sepia_ontology::compile_full(&sepia_ontology::read_dir(&live).unwrap()).unwrap().ontology;
    let level = |ty: &str| model().object_types[ty].security.read.level.clone();
    let chase = || format!("{:?}", model().object_types["Order"].security.actions["chase"]);
    let chased = chase();

    // Nobody looked at the note, so only that goes out at the top.
    w.ok(&["start", "notes", "--from", &from, "--add-types", &kept("Note"), "--by", "rosa"]);
    let published = w.ok(&["publish", "notes", "--by", "rosa", "--out", &from]);
    assert_eq!(published["not_reviewed"], json!(["Note"]), "{published}");
    assert_eq!((level("Note"), level("Customer"), level("Order"), chase()), ("restricted".into(), "internal".into(), "internal".into(), chased.clone()));

    // It stays there, and is still said to, when a change leaves it alone.
    w.ok(&["start", "tags", "--from", &from, "--add-types", &kept("Tag"), "--by", "rosa"]);
    w.ok(&["approve", "tags", "--by", "rosa", "--part", "Tag"]);
    let published = w.ok(&["publish", "tags", "--by", "rosa", "--out", &from]);
    assert_eq!(published["not_reviewed"], json!(["Note"]), "{published}");
    assert_eq!((level("Note"), level("Tag"), level("Customer")), ("restricted".into(), "internal".into(), "internal".into()));

    // A customer's country says more, which someone approved, and rolling that back brings it back as it was.
    w.ok(&["start", "abroad", "--from", &from, "--goal", "Say what a customer's country is for."]);
    w.ok(&["profile", "abroad"]);
    w.script(json!([
        { "calls": [call("replace_in_draft", json!({ "file": "ontology", "find": "Its country.", "replace": "The country it's billed in." }))] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "Countries say what they're for.", "guesses": [] }))] },
    ]));
    w.ok(&["draft", "abroad"]);
    w.ok(&["approve", "abroad", "--by", "rosa", "--part", "Customer"]);
    let published = w.ok(&["publish", "abroad", "--by", "rosa", "--out", &from]);
    let before = (published["release"].as_i64().unwrap() - 1).to_string();
    let back = w.ok(&["start", "back", "--from", &from, "--roll-back", &before, "--by", "rosa"]);
    assert_eq!(back["widens"], 0, "{back}");
    let published = w.ok(&["publish", "back", "--by", "rosa", "--out", &from]);
    assert_eq!(published["not_reviewed"], json!(["Note"]), "{published}");
    assert_eq!(model().object_types["Customer"].properties["country"].meaning, "Its country.");
    assert_eq!((level("Note"), level("Customer"), level("Order"), chase()), ("restricted".into(), "internal".into(), "internal".into(), chased));
}

/// Bank accounts are in finance. A change takes that off, and lowers nothing else. Raised to the top because nobody
/// reviewed it, it would still show them to everyone at restricted outside finance, so it waits for a review.
#[test]
fn a_change_that_takes_a_compartment_off_waits_for_a_review() {
    let w = World::new("compartment");
    w.ready("restricted");
    let asks = "      properties:\n        bank_account: { level: internal, compartments: [finance] }\n";
    w.script(draft_script(&ONTOLOGY.replace("      read: { level: internal }\n  Order:\n", &format!("      read: {{ level: internal }}\n{asks}  Order:\n")), BINDINGS));
    w.ok(&["draft", "firm"]);
    w.ok(&["approve", "firm", "--by", "rosa"]);
    let live = w.live();
    let from = live.to_string_lossy().to_string();
    w.ok(&["publish", "firm", "--by", "rosa", "--out", &from]);
    let was = version_of(&live);

    w.ok(&["start", "abroad", "--from", &from, "--goal", "Say what a customer's country is for."]);
    w.ok(&["profile", "abroad"]);
    w.script(json!([
        { "calls": [
            call("replace_in_draft", json!({ "file": "ontology", "find": asks, "replace": "" })),
            call("replace_in_draft", json!({ "file": "ontology", "find": "Its country.", "replace": "The country it's billed in." })),
        ] },
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "Countries say what they're for.", "guesses": [] }))] },
    ]));
    w.ok(&["draft", "abroad"]);
    let refused = w.onboard(&["publish", "abroad", "--by", "olga", "--out", &from]);
    let message = refused["errors"][0]["message"].as_str().unwrap_or_else(|| panic!("it published: {refused}"));
    assert!(message.contains("takes a compartment off"), "{refused}");
    // Whoever publishes it may not be cleared for what that is, so it isn't said.
    for hidden in ["Customer", "bank_account", "finance"] {
        assert!(!message.contains(hidden), "{hidden} is in {message}");
    }
    assert_eq!(version_of(&live), was, "the live model changed");
    // Once someone has reviewed it, it publishes as they approved it.
    w.ok(&["approve", "abroad", "--by", "rosa", "--part", "Customer"]);
    let published = w.ok(&["publish", "abroad", "--by", "olga", "--out", &from]);
    assert_eq!(published["not_reviewed"], json!([]), "{published}");
}

/// Olga's change takes out a measure that a list uses, which she's told. Then Rosa puts customers, whom orders link to,
/// above Olga. On top of that, what Olga's change breaks is above her, so it no longer publishes for her.
#[test]
fn what_a_change_breaks_is_read_on_top_of_whats_live_when_its_published() {
    let w = World::new("breaks");
    std::env::set_current_dir(repo()).unwrap();
    w.ready("restricted");
    let live = w.live_model(&[]);
    let from = live.to_string_lossy().to_string();
    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&live).unwrap()).unwrap_or_else(|o| panic!("{:?}", o.errors));
    let mut e = Engine::open(&compiled, &w.store).unwrap();
    let mut client = w.client();
    let rosa = actors::add(&mut client, &compiled.ontology, "rosa", "person", "restricted", &["finance".to_string()], None).unwrap();
    let olga = actors::add(&mut client, &compiled.ontology, "olga", "person", "internal", &[], None).unwrap();
    with_role(&mut client, "olga", "data", &["home", "build"]);
    let (rosa, olga) = (e.authenticate(&rosa).unwrap(), e.authenticate(&olga).unwrap());
    let worker = manager::Worker { program: PathBuf::from(env!("CARGO_BIN_EXE_sepia-worker")), python: Some(python()), store: w.store.clone(), model_dir: live.clone(), drafts_dir: Some(w.work.clone()) };
    client.execute("INSERT INTO sepia.views (owner, title, type, spec) VALUES ('rosa', 'Still open', 'Order', $1)", &[&json!({ "type": "Order", "filter": "is_open" })]).unwrap();

    let drafts = |name: &str, find: &str, replace: &str| {
        w.ok(&["start", name, "--from", &from, "--goal", "A change."]);
        w.ok(&["profile", name]);
        w.script(json!([
            { "calls": [call("replace_in_draft", json!({ "file": "ontology", "find": find, "replace": replace }))] },
            { "calls": [call("try_draft", json!({}))] },
            { "calls": [call("finish", json!({ "summary": "Done.", "guesses": [] }))] },
        ]));
        w.ok(&["draft", name]);
    };
    drafts("simpler", "    functions:\n      is_open:\n        returns: boolean\n        expression: \"status == 'open'\"\n        meaning: \"Whether it's still open.\"\n", "");
    drafts("closer", "      read: { level: internal }\n  Order:\n", "      read: { level: confidential }\n  Order:\n");
    let hers = e.call(&olga, "change", &json!({ "name": "simpler" }));
    assert_eq!((hers["touches"]["breaks"][0]["kind"].as_str(), hers["touches"]["above"].as_bool()), (Some("list"), Some(false)), "{hers}");

    w.ok(&["approve", "closer", "--by", "rosa"]);
    w.ok(&["publish", "closer", "--by", "rosa", "--out", &from]);
    let closer = version_of(&live);
    let refused = manager::onboarding_step(&mut e, &olga, &worker, "simpler", &json!({ "do": "publish" }));
    assert_eq!(refused["error"], "breaks_above_you", "{refused}");
    assert_eq!(version_of(&live), closer, "it was published all the same");
    // If the live model moves on between the check and the publish, the publish says so.
    let late = w.onboard(&["publish", "simpler", "--by", "olga", "--out", &from, "--over", &compiled.version]);
    assert!(late["errors"][0]["message"].as_str().is_some_and(|m| m.starts_with("Someone else published")), "{late}");
    // Rosa is told what breaks, and publishes it.
    let published = manager::onboarding_step(&mut e, &rosa, &worker, "simpler", &json!({ "do": "publish" }));
    assert!(published.get("error").is_none(), "{published}");
}

/// Nothing the CRM holds may be kept below restricted. A change that reads the customers from a staged step made from
/// it, through a binding that names the ERP, compiles only once they're kept that high, however its query writes the
/// step. One that was fine when it was drafted isn't published if the step has come to read the CRM since.
#[test]
fn a_change_fills_nothing_from_a_staged_step_below_what_the_step_reads() {
    let w = World::new("staged");
    w.ok(&["start", "firm", "--goal", GOAL, "--source", "erp=postgres", "--source", "crm=postgres"]);
    w.ok(&["profile", "firm"]);
    let url = format!("http://127.0.0.1:{}/v1", w.port);
    w.ok(&["endpoint", "firm", "--endpoint", "fake", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", "restricted", "--compartments", "finance"]);
    let bindings = BINDINGS.replace("\"0.1\"", "\"0.2\"").replace("timezone: UTC }\n", "timezone: UTC }\n  crm: { connector: postgres, security: { level: restricted } }\n");
    w.script(draft_script(&ONTOLOGY.replace("\"0.1\"", "\"0.2\""), &bindings));
    w.ok(&["draft", "firm"]);
    w.ok(&["approve", "firm", "--by", "rosa"]);
    let live = w.live();
    let from = live.to_string_lossy().to_string();
    w.ok(&["publish", "firm", "--by", "rosa", "--out", &from]);
    let was = version_of(&live);

    let step_reads = |source: &str| std::fs::write(live.join("transforms.yaml"), format!("transforms:\n  - name: accounts\n    inputs: [{source}.public.kd_st]\n    sql: SELECT * FROM {source}.public.kd_st\n")).unwrap();
    let from_the_step = call("replace_in_draft", json!({ "file": "bindings", "find": "    from: erp.public.kd_st\n", "replace": "    source: erp\n    query: 'SELECT * FROM transforms.\"accounts\"'\n" }));
    let finish = call("finish", json!({ "summary": "Customers come from the accounts.", "guesses": [] }));
    let draft = |name: &str, steps: Value| {
        w.ok(&["start", name, "--from", &from, "--goal", "Read the customers from their accounts."]);
        w.ok(&["profile", name]);
        w.script(steps);
        // As the engine starts it, which says where the live model is.
        let output = w.worker().env("SEPIA_MODEL_DIR", &live).args(["onboard", "draft", name, "--store", &w.store, "--work"]).arg(&w.work).output().unwrap();
        assert!(String::from_utf8_lossy(&output.stdout).contains("\"ok\":true"), "{output:?}");
        w.tool_results_of(name)
    };

    step_reads("crm");
    let raised = call("replace_in_draft", json!({ "file": "ontology", "find": "      read: { level: internal }\n  Order:\n", "replace": "      read: { level: restricted }\n  Order:\n" }));
    let results = draft("kept_high", json!([{ "calls": [from_the_step.clone()] }, { "calls": [raised] }, { "calls": [call("try_draft", json!({}))] }, { "calls": [finish.clone()] }]));
    assert_eq!(results[0]["errors"][0]["code"], "below_source_floor", "{}", results[0]);
    assert!(results[0]["errors"][0]["message"].as_str().is_some_and(|m| m.contains("the transform `accounts`, which reads the source `crm`")), "{}", results[0]);
    assert_eq!(results[1]["compiles"], true, "{}", results[1]);

    step_reads("erp");
    let results = draft("kept_low", json!([{ "calls": [from_the_step] }, { "calls": [call("try_draft", json!({}))] }, { "calls": [finish] }]));
    assert_eq!(results[0]["compiles"], true, "{}", results[0]);
    w.ok(&["approve", "kept_low", "--by", "rosa"]);
    step_reads("crm");
    let refused = w.onboard(&["publish", "kept_low", "--by", "rosa", "--out", &from]);
    assert!(refused["errors"][0]["message"].as_str().is_some_and(|m| m.starts_with("This fills something from a staged transform")), "{refused}");
    assert_eq!(version_of(&live), was, "the live model changed");
    step_reads("erp");
    w.ok(&["publish", "kept_low", "--by", "rosa", "--out", &from]);
}

/// Gaps: two agents say the customers lack their usual delay in paying, one at internal and one cleared for more,
/// whose words name a customer only it may read. Someone who looks after the model drafts a change from them, and the
/// model drafting it, cleared for internal, is told the first and not the second. The change keeps the level its words
/// need, so a model cleared for less can't carry on with it.
#[test]
fn a_change_drafted_from_gaps_tells_the_model_nothing_above_it() {
    let w = World::new("gaps");
    // As in the test of Sepia's own fixes, this source's name is used by no other test.
    unsafe { std::env::set_var("SEPIA_SOURCE_GAPS_DSN", &w.source) };
    std::env::set_current_dir(repo()).unwrap();
    let bindings = BINDINGS.replace("erp: {", "gaps: {").replace("from: erp.", "from: gaps.");
    w.ok(&["start", "firm", "--goal", GOAL, "--source", "gaps=postgres"]);
    w.ok(&["profile", "firm"]);
    let url = format!("http://127.0.0.1:{}/v1", w.port);
    w.ok(&["endpoint", "firm", "--endpoint", "fake", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", "internal"]);
    w.script(draft_script(ONTOLOGY, &bindings));
    w.ok(&["draft", "firm"]);
    w.ok(&["approve", "firm", "--by", "rosa"]);
    let live = w.live();
    w.ok(&["publish", "firm", "--by", "rosa", "--out", &live.to_string_lossy()]);
    assert_eq!(w.sync(&live)["ok"], true);

    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&live).unwrap()).unwrap_or_else(|o| panic!("{:?}", o.errors));
    let mut e = Engine::open(&compiled, &w.store).unwrap();
    let mut client = w.client();
    let rosa = actors::add(&mut client, &compiled.ontology, "rosa", "person", "restricted", &["finance".to_string()], None).unwrap();
    let chaser = actors::add(&mut client, &compiled.ontology, "chaser", "agent", "internal", &[], None).unwrap();
    let auditor = actors::add(&mut client, &compiled.ontology, "auditor", "agent", "restricted", &["finance".to_string()], None).unwrap();
    with_role(&mut client, "rosa", "data", &["home", "build"]);
    let (rosa, chaser, auditor) = (e.authenticate(&rosa).unwrap(), e.authenticate(&chaser).unwrap(), e.authenticate(&auditor).unwrap());
    let worker = manager::Worker { program: PathBuf::from(env!("CARGO_BIN_EXE_sepia-worker")), python: Some(python()), store: w.store.clone(), model_dir: live.clone(), drafts_dir: Some(w.work.clone()) };

    let gap = |why: &str| json!({ "kind": "measure", "type": "Customer", "name": "usual_days_to_pay", "what": "Each customer's usual delay in paying.", "why": why });
    assert!(e.call(&chaser, "report_gap", &gap("To know whom to chase first."))["gap"].is_i64());
    assert!(e.call(&auditor, "report_gap", &gap("Firma Geheimnis 7 is about to go under, so we must chase it first."))["gap"].is_i64());
    let listed = e.call(&rosa, "gaps", &json!({}));
    assert_eq!(listed["open"][0]["reports"], 2, "{listed}");

    // Rosa drafts a change from them, with words of her own, and Sepia reads the sources again and drafts it.
    w.script(json!([
        { "calls": [call("try_draft", json!({}))] },
        { "calls": [call("finish", json!({ "summary": "The sources hold no payments, so there's nothing to add yet.", "guesses": ["Payments aren't read."] }))] },
    ]));
    let before = w.sent_count();
    let started = manager::start_onboarding(&mut e, &rosa, &worker, &json!({ "gap": "measure:Customer:usual_days_to_pay", "more": "Count working days." }));
    assert_eq!(started["answers_gaps"], 2, "{started}");
    let name = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    assert!(name.starts_with("gap_"), "{name}");
    let (ok, result) = finished(&w, "profile", &name);
    assert!(ok, "{result}");
    let (ok, result) = finished(&w, "draft", &name);
    assert!(ok, "{result} {:?}", w.tool_results_of(&name));
    let sent = w.sent_since(before);
    assert!(sent.contains("Add a measure on Customer: usual days to pay"), "{sent}");
    assert!(sent.contains("To know whom to chase first.") && sent.contains("Count working days."), "{sent}");
    assert!(sent.contains("1 more said the same at a clearance above the model"), "{sent}");
    for held_back in ["Geheimnis", "go under"] {
        assert!(!sent.contains(held_back), "{held_back} reached a model not cleared for it: {sent}");
    }

    // The change says it came from the gaps, which now point to it rather than waiting.
    let change = e.call(&rosa, "change", &json!({ "name": name }));
    assert_eq!(change["how"], "gap", "{change}");
    assert_eq!(change["gaps"], json!({ "reports": 2, "reporters": ["chaser", "auditor"] }), "{change}");
    assert_eq!(change["title"], "Add a measure on Customer: usual days to pay");
    let after = e.call(&rosa, "gaps", &json!({}));
    assert_eq!(after["open"], json!([]), "{after}");
    assert_eq!(after["drafted"][0]["change"]["name"], json!(name), "{after}");
    let listed = e.call(&rosa, "changes", &json!({}));
    assert!(listed["waiting"].as_array().unwrap().iter().any(|c| c["name"] == json!(name) && c["how"] == "gap"), "{listed}");

    // Its words were written from what's cleared for internal, so a model cleared only for public can't draft it again.
    w.ok(&["endpoint", &name, "--endpoint", "low", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", "public"]);
    let before = w.sent_count();
    let refused = w.onboard(&["draft", &name]);
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused["errors"][0]["message"].as_str().is_some_and(|m| m.contains("above the model set for modelling")), "{refused}");
    assert_eq!(w.sent_count(), before, "nothing went to the model");
}
