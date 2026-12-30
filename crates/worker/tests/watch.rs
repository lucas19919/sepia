//! Watch, the fourth move, and watching a number, on the unseen sample's model with rows written
//! by hand. A watch drafts a rule with no model, which becomes a change in Build, kept at the clearance of whoever
//! watched. Someone cleared for it reviews and publishes it, and its signals then go to whoever watched. The guard's
//! cases are here too: a watch above a data manager isn't shown or counted to them in Build, a clerk's watch can't name
//! or count anything above the clerk, and a threshold's signal reaches only readers cleared for it, worked out at its
//! own clearance, so when it opens or closes says nothing about records above them. Needs `docker compose up` in
//! `deploy/`.
//!
//! Nord is in industry, Elb in wholesale, and Main is a key account, which is confidential, and so are its invoices.
//! Nord's paid invoices took 40, 30 and 30 days, and one was cancelled. Elb's took 60 and 40, and one isn't paid.
//! Main's took 80 and 80. So by segment, days to get paid is 33.3 for industry, 50 for wholesale and, to someone
//! cleared for confidential, 80 for key accounts.
//!
//! Clara is a receivables clerk in finance at internal, and Fiona a senior in finance at confidential. Neither has
//! Build. Olga looks after the model, in finance at internal. Rosa is cleared for everything, and has Build too.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, manager};
use sepia_ontology::check::Checker;
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, city, country, payment_terms_days, blocked, contact_email, segment) VALUES
    ('erp:1', 'erp', 1, 1, 1, '1', 'Nord Metall GmbH', 'Hamburg', 'DE', 30, false, 'ap@nord.example', 'industry'),
    ('erp:2', 'erp', 1, 1, 1, '2', 'Elb Handel KG', 'Hamburg', 'DE', 60, false, NULL, 'wholesale'),
    ('erp:3', 'erp', 2, 1, 1, '3', 'Main Logistik AG', 'Koeln', 'DE', 60, false, 'ap@main.example', 'key_accounts');
INSERT INTO objects."Invoice" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled, paid_on) VALUES
    ('erp:11', 'erp', 1, 1, 1, '11', '2026-09-01', '2026-10-01', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-11'),
    ('erp:12', 'erp', 1, 1, 1, '12', '2026-09-10', '2026-10-10', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-10'),
    ('erp:13', 'erp', 1, 1, 1, '13', '2026-10-01', '2026-10-15', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, true, '2026-10-05'),
    ('erp:14', 'erp', 1, 1, 1, '14', '2026-06-01', '2026-07-01', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-07-01'),
    ('erp:21', 'erp', 1, 1, 1, '21', '2026-09-01', '2026-10-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-31'),
    ('erp:22', 'erp', 1, 1, 1, '22', '2026-10-01', '2099-11-30', 100.00, 'EUR', 0.00, 'EUR', 'EUR', 0, false, NULL),
    ('erp:23', 'erp', 1, 1, 1, '23', '2026-06-01', '2026-07-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-07-11'),
    ('erp:31', 'erp', 2, 1, 1, '31', '2026-09-01', '2026-10-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-11-20'),
    ('erp:32', 'erp', 2, 1, 1, '32', '2026-06-01', '2026-07-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-08-20');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Invoice', 'customer', 'erp:11', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:12', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:13', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:14', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:21', 'Customer', 'erp:2'),
    ('Invoice', 'customer', 'erp:22', 'Customer', 'erp:2'),
    ('Invoice', 'customer', 'erp:23', 'Customer', 'erp:2'),
    ('Invoice', 'customer', 'erp:31', 'Customer', 'erp:3'),
    ('Invoice', 'customer', 'erp:32', 'Customer', 'erp:3');
INSERT INTO sepia.roles (id, name, spaces) VALUES ('data', 'Data manager', '{build,decisions,explore}'), ('clerk', 'Receivables clerk', '{decisions,explore,analyse}');
"#;

/// Runs one worker command on the fixture's store, and returns the line of JSON it printed.
fn onboard(f: &Fixture, args: &[&str]) -> Value {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_sepia-worker")).arg("onboard").args(args).args(["--store", &f.dsn, "--python", &python()]).output().unwrap();
    serde_json::from_str(String::from_utf8_lossy(&output.stdout).lines().last().unwrap_or("{}")).unwrap_or(Value::Null)
}

/// A GET to a local server, as its body. HTTP/1.0, so the server closes the connection once it has answered.
fn http_get(port: u16, path: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
    write!(stream, "GET {path} HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default()
}

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

/// The sample's model, copied to a live folder of this test's own, which publishing writes.
fn live_folder(name: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/unseen/model");
    let to = std::env::temp_dir().join(format!("{name}-live"));
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(to.join("connectors")).unwrap();
    for file in ["ontology.yaml", "bindings.yaml", "transforms.yaml", "review.json", "connectors/mail.yaml"] {
        std::fs::copy(from.join(file), to.join(file)).unwrap();
    }
    to
}

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    live: PathBuf,
}

impl Fixture {
    fn new(suite: &str) -> Self {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/unseen/model");
        let compiled = compile_full(&read_dir(&sample).unwrap()).unwrap_or_else(|o| panic!("unseen's model doesn't compile: {:#?}", o.errors));
        let (name, dsn) = store::seeded(suite, &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let live = live_folder(&name);
        Self { compiled, name, dsn, live }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn worker(&self) -> manager::Worker {
        manager::Worker { program: PathBuf::from(env!("CARGO_BIN_EXE_sepia-worker")), python: Some(python()), store: self.dsn.clone(), model_dir: self.live.clone(), drafts_dir: Some(self.live.with_extension("drafts")) }
    }

    fn person(&self, e: &mut Engine<'_>, id: &str, level: &str, role: Option<&str>) -> Actor {
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &["finance".to_string()], None).unwrap();
        if let Some(role) = role {
            self.client().execute("UPDATE sepia.actors SET role = $2 WHERE id = $1", &[&id, &role]).unwrap();
        }
        e.authenticate(&token).unwrap()
    }

    /// The model the live folder holds now, published or not, registered with the store as synced.
    fn published(&self) -> Compiled {
        let compiled = compile_full(&read_dir(&self.live).unwrap()).unwrap_or_else(|o| panic!("the published model doesn't compile: {:#?}", o.errors));
        self.client().execute("INSERT INTO sepia.model_versions (version, language, model) VALUES ($1, '0.1', '{}') ON CONFLICT DO NOTHING", &[&compiled.version]).unwrap();
        // A sync loads it, as the next one would. A rule adds nothing to load.
        self.client().execute("INSERT INTO sepia.syncs (version) VALUES ($1)", &[&compiled.version]).unwrap();
        compiled
    }

    /// Checks every rule's flags, as a sync does.
    fn refresh(&self, compiled: &Compiled) -> Value {
        let checker = Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
        checker.run();
        sepia_actions::flags::refresh(&mut self.client(), compiled, &checker, None).unwrap()
    }

    /// The open signals of one rule, by what they're on.
    fn open(&self, rule: &str) -> Vec<(i64, String, Value)> {
        let (ty, name) = rule.split_once('.').unwrap();
        self.client()
            .query("SELECT id, object_id, evidence FROM sepia.flags WHERE object_type = $1 AND rule = $2 AND closed_at IS NULL ORDER BY object_id", &[&ty, &name])
            .unwrap()
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get::<_, Option<Value>>(2).unwrap_or(Value::Null)))
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
        let _ = std::fs::remove_dir_all(&self.live);
        let _ = std::fs::remove_dir_all(self.live.with_extension("drafts"));
    }
}

fn near(value: &Value, expected: f64) -> bool {
    value.as_f64().is_some_and(|v| (v - expected).abs() < 0.01)
}

/// Whether a value, however deep, holds this number, as a number or written in its text. A timestamp's digits don't
/// count, since its fraction of a second can hold any of them.
fn holds_number(value: &Value, expected: f64) -> bool {
    match value {
        Value::Array(items) => items.iter().any(|v| holds_number(v, expected)),
        Value::Object(map) => map.iter().any(|(key, v)| !(key == "at" || key.ends_with("_at")) && holds_number(v, expected)),
        Value::String(text) => text.contains(&expected.to_string()),
        _ => near(value, expected),
    }
}

/// Reviews every part of a change Rosa may, and publishes it.
fn publish(e: &mut Engine<'_>, rosa: &Actor, worker: &manager::Worker, change: &str) {
    let approved = manager::onboarding_step(e, rosa, worker, change, &json!({ "do": "approve" }));
    assert!(approved.get("error").is_none(), "{approved}");
    let published = manager::onboarding_step(e, rosa, worker, change, &json!({ "do": "publish" }));
    assert!(published.get("error").is_none(), "{published}");
}

/// The handle choices waiting for someone, with their work.
fn signals(e: &mut Engine<'_>, actor: &Actor) -> Vec<Value> {
    let queue = e.call(actor, "decisions", &json!({}));
    let choices = queue["choices"].as_array().unwrap_or_else(|| panic!("{queue}"));
    choices.iter().filter(|c| c["kind"] == "handle").cloned().collect()
}

#[test]
fn a_watch_on_a_number_is_a_change_only_whoever_is_cleared_for_it_sees_and_its_signal_goes_to_whoever_watched() {
    let f = Fixture::new("watch");
    let worker = f.worker();
    let mut e = Engine::open(&f.compiled, &f.dsn).unwrap();
    let fiona = f.person(&mut e, "fiona", "confidential", Some("clerk"));
    let clara = f.person(&mut e, "clara", "internal", Some("clerk"));
    let olga = f.person(&mut e, "olga", "internal", Some("data"));
    let rosa = f.person(&mut e, "rosa", "restricted", None);

    // Fiona watches days to get paid by segment, with the line at 55, which only key accounts cross.
    let watch = json!({ "about": "number", "measure": "Invoice.days_to_get_paid", "by": "customer.segment", "above": 55 });
    let started = manager::watch(&mut e, &fiona, &worker, &watch);
    let change = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    let rule = started["watch"]["rule"].as_str().unwrap().to_string();
    assert_eq!(rule, "Invoice.days_to_get_paid_by_customer_segment_above_55");
    assert_eq!(started["state"], "drafted", "{started}");
    assert_eq!(started["watch"]["said"], "Tell me when a segment's days to get paid goes above 55 days.");
    // It's on the record, as the watch it was.
    let audited: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'fiona' AND tool = 'watch' AND outcome = 'ok'", &[]).unwrap().get(0);
    assert_eq!(audited, 1);

    // Olga looks after the model, at internal: Fiona's change isn't listed, counted or readable to her.
    let hers = e.call(&olga, "changes", &json!({}));
    assert!(!hers.to_string().contains(&change), "{hers}");
    assert_eq!(hers["waiting"].as_array().unwrap().len(), 0, "{hers}");
    let one = e.call(&olga, "change", &json!({ "name": change }));
    assert!(!one.to_string().contains("days_to_get_paid_by") && !one.to_string().contains("segment"), "{one}");
    // Rosa sees it, as a change Fiona started by watching, with the rule in the plain diff.
    let rosas = e.call(&rosa, "change", &json!({ "name": change }));
    assert_eq!(rosas["how"], "watch", "{rosas}");
    let invoice = rosas["parts"].as_array().unwrap().iter().find(|p| p["part"] == "Invoice").cloned().unwrap_or_else(|| panic!("{rosas}"));
    assert!(invoice["lines"].to_string().contains("a signal when a number crosses a line"), "{invoice}");
    publish(&mut e, &rosa, &worker, &change);

    // Once it's live, it's worked out at Fiona's clearance: key accounts are past the line, and nothing else is.
    let live = f.published();
    let rules = &live.ontology.object_types["Invoice"].rules;
    assert_eq!(rules[rule.split_once('.').unwrap().1].kind, "threshold");
    f.refresh(&live);
    let open = f.open(&rule);
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].1, "~\"key_accounts\"");
    assert!(near(&open[0].2["value"], 80.0), "{:?}", open[0]);
    let mut e = Engine::open(&live, &f.dsn).unwrap();

    // It reaches Fiona in Decisions, as hers, with the number, its line and the set it's about.
    let hers = signals(&mut e, &fiona);
    assert_eq!(hers.len(), 1, "{hers:?}");
    let work = e.call(&fiona, "work", &json!({ "id": hers[0]["opens"]["work"] }));
    assert_eq!(work["owner"], "fiona", "{work}");
    assert_eq!(work["record"], "key accounts", "{work}");
    assert!(near(&work["group"]["value"], 80.0), "{work}");
    assert_eq!(work["group"]["above"], 55.0, "{work}");
    let set = work["group"]["filter"].as_str().unwrap();
    let records = e.call(&fiona, "query", &json!({ "type": "Invoice", "filter": set, "limit": 10 }));
    assert_eq!(records["total"], 2, "{records}");

    // Nobody cleared for less sees it, counts it or can open it, and the model map doesn't count the rule.
    for reader in [&clara, &olga] {
        assert!(signals(&mut e, reader).is_empty());
        let queue = e.call(reader, "decisions", &json!({}));
        assert_eq!(queue["kinds"]["handle"].as_i64().unwrap_or(0), 0, "{queue}");
        let opened = e.call(reader, "work", &json!({ "id": hers[0]["opens"]["work"] }));
        assert_eq!(opened["error"], "not_found", "{opened}");
        let listed = e.call(reader, "work", &json!({ "owner": "all", "state": "all" }));
        assert!(!listed.to_string().contains("key"), "{listed}");
    }
    let map = e.call(&olga, "model_map", &json!({ "type": "Invoice" }));
    assert!(!map.to_string().contains("days_to_get_paid_by"), "{map}");
    assert!(map["withheld"]["rules"].is_null(), "a rule above her is left out, not counted: {map}");
    let map = e.call(&rosa, "model_map", &json!({ "type": "Invoice" }));
    assert!(map.to_string().contains("days_to_get_paid_by_customer_segment_above_55"), "{map}");

    // When key accounts pay faster, it closes by itself, and so does its work.
    f.client().execute("UPDATE objects.\"Invoice\" SET paid_on = invoiced_on + 20 WHERE _id IN ('erp:31', 'erp:32')", &[]).unwrap();
    f.refresh(&live);
    assert!(f.open(&rule).is_empty());
    let state: String = f.client().query_one("SELECT state FROM sepia.work_items WHERE id = $1", &[&hers[0]["opens"]["work"].as_i64().unwrap()]).unwrap().get(0);
    assert_eq!(state, "resolved");
}

#[test]
fn a_clerks_watch_names_and_counts_nothing_above_the_clerk() {
    let f = Fixture::new("watch");
    let worker = f.worker();
    let mut e = Engine::open(&f.compiled, &f.dsn).unwrap();
    let clara = f.person(&mut e, "clara", "internal", Some("clerk"));
    let fiona = f.person(&mut e, "fiona", "confidential", Some("clerk"));
    let olga = f.person(&mut e, "olga", "internal", Some("data"));
    let rosa = f.person(&mut e, "rosa", "restricted", None);

    // A record above her doesn't exist for her, a group she can't see any record of isn't one, and a condition on
    // what she can't read, or naming a record by hand, isn't hers to watch by.
    let refused = |e: &mut Engine<'_>, args: Value| e.call(&clara, "watch", &args)["error"].as_str().unwrap_or_default().to_string();
    assert_eq!(refused(&mut e, json!({ "about": "record", "object": "Customer/erp:3", "value": "payment_terms_days", "changes": true })), "not_found");
    assert_eq!(refused(&mut e, json!({ "about": "number", "measure": "Invoice.days_to_get_paid", "by": "customer.segment", "group": "key_accounts", "above": 55 })), "unknown_group");
    assert_eq!(refused(&mut e, json!({ "about": "set", "type": "Customer", "filter": "contact_email != null" })), "not_cleared");
    assert_eq!(refused(&mut e, json!({ "about": "set", "type": "Invoice", "filter": "customer == record(\"Customer/erp:3\")" })), "names_a_record");
    assert_eq!(refused(&mut e, json!({ "about": "record", "object": "Customer/erp:1", "value": "contact_email", "changes": true })), "unknown_value");
    // None of those left a watch or a change behind.
    let kept: i64 = f.client().query_one("SELECT count(*) FROM sepia.watches", &[]).unwrap().get(0);
    assert_eq!(kept, 0);

    // Her watch on days to get paid by segment, with the line at 45, is kept at her clearance, so Olga reviews it.
    let started = manager::watch(&mut e, &clara, &worker, &json!({ "about": "number", "measure": "Invoice.days_to_get_paid", "by": "customer.segment", "above": 45 }));
    let change = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    let rule = started["watch"]["rule"].as_str().unwrap().to_string();
    let listed = e.call(&olga, "changes", &json!({}));
    assert!(listed.to_string().contains(&change), "{listed}");
    publish(&mut e, &rosa, &worker, &change);
    let live = f.published();
    f.refresh(&live);

    // Worked out at internal, only wholesale is past the line. Key accounts, at 80, aren't counted at all.
    let open = f.open(&rule);
    assert_eq!(open.iter().map(|o| o.1.as_str()).collect::<Vec<_>>(), ["~\"wholesale\""], "{open:?}");
    assert!(near(&open[0].2["value"], 50.0), "{open:?}");
    assert_eq!(open[0].2["records"], 3, "{open:?}");
    let first = open[0].0;

    // A change to what's above her moves nothing: the signal neither closes nor opens again.
    f.client().execute("UPDATE objects.\"Invoice\" SET paid_on = invoiced_on + 5 WHERE _id IN ('erp:31', 'erp:32')", &[]).unwrap();
    f.refresh(&live);
    let still = f.open(&rule);
    assert_eq!(still.len(), 1);
    assert_eq!(still[0].0, first, "the signal changed when only records above its clearance did");
    assert!(near(&still[0].2["value"], 50.0), "{still:?}");

    // Its signal is Clara's, and Fiona, cleared for more, may see it, worked out as Clara could.
    let mut e = Engine::open(&live, &f.dsn).unwrap();
    let hers = signals(&mut e, &clara);
    assert_eq!(hers.len(), 1, "{hers:?}");
    let work = e.call(&fiona, "work", &json!({ "id": hers[0]["opens"]["work"] }));
    assert_eq!(work["owner"], "clara", "{work}");
    assert_eq!(work["record"], "wholesale", "{work}");
    // Key accounts, at 80, are in it neither by name nor by number.
    assert!(!holds_number(&work, 80.0) && !work.to_string().contains("key_accounts"), "{work}");

    // Her own watches say where each stands.
    let watches = e.call(&clara, "watches", &json!({}));
    assert_eq!(watches["watches"][0]["state"], "live", "{watches}");
    assert!(e.call(&fiona, "watches", &json!({}))["watches"].as_array().unwrap().is_empty());
}

#[test]
fn a_watch_on_a_record_raises_a_signal_on_it_when_its_value_changes() {
    let f = Fixture::new("watch");
    let worker = f.worker();
    // The live model was drafted without seeing values, so a model not cleared for them could carry on from it.
    let review_file = f.live.join("review.json");
    let mut review: Value = serde_json::from_str(&std::fs::read_to_string(&review_file).unwrap()).unwrap();
    review["drafted_with_values"] = json!(false);
    std::fs::write(&review_file, review.to_string()).unwrap();
    let mut e = Engine::open(&f.compiled, &f.dsn).unwrap();
    let clara = f.person(&mut e, "clara", "internal", Some("clerk"));
    let rosa = f.person(&mut e, "rosa", "restricted", None);

    let started = manager::watch(&mut e, &clara, &worker, &json!({ "about": "record", "object": "Customer/erp:1", "value": "payment_terms_days", "changes": true }));
    let change = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    let rule = started["watch"]["rule"].as_str().unwrap().to_string();
    assert_eq!(started["watch"]["said"], "Tell me when Nord Metall GmbH's payment terms days changes from 30.", "{started}");
    // A set picked by hand names each of its records.
    let picked = e.call(&clara, "watch", &json!({ "about": "set", "type": "Invoice", "ids": ["erp:11", "erp:12"] }));
    let when = picked["definition"]["when"].as_str().unwrap_or_else(|| panic!("{picked}"));
    assert!(when.contains("record(\"Invoice/erp:11\")") && when.contains("record(\"Invoice/erp:12\")"), "{picked}");

    publish(&mut e, &rosa, &worker, &change);
    // Its rule names a record of the source and a value it held, so the model now counts as written from values, and a
    // change drafted from it later goes only to a model cleared for them.
    let review: Value = serde_json::from_str(&std::fs::read_to_string(&review_file).unwrap()).unwrap();
    assert_eq!(review["drafted_with_values"], true, "{review}");
    let fake = crate::fake_model::FakeModel::start();
    let from = f.live.to_string_lossy().to_string();
    let started = onboard(&f, &["start", "grow_after_watch", "--from", &from, "--goal", "Say which customers pay late."]);
    assert_eq!(started["ok"], true, "{started}");
    // Its sources aren't here to read again, which drafting doesn't need for this.
    f.client().execute("UPDATE sepia.onboardings SET state = 'profiled' WHERE name = 'grow_after_watch'", &[]).unwrap();
    let url = fake.url();
    let endpoint = onboard(&f, &["endpoint", "grow_after_watch", "--endpoint", "small", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", "internal"]);
    assert_eq!(endpoint["ok"], true, "{endpoint}");
    let refused = onboard(&f, &["draft", "grow_after_watch"]);
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused["errors"][0]["message"].as_str().unwrap_or_default().contains("written by someone who saw values"), "{refused}");
    let sent: Value = serde_json::from_str(&http_get(fake.port, "/_requests")).unwrap();
    assert_eq!(sent["chat"].as_array().map(Vec::len), Some(0), "the model was sent something: {sent}");

    let live = f.published();
    f.refresh(&live);
    assert!(f.open(&rule).is_empty(), "nothing has changed yet");
    f.client().execute("UPDATE objects.\"Customer\" SET payment_terms_days = 45 WHERE _id = 'erp:1'", &[]).unwrap();
    f.refresh(&live);
    let open = f.open(&rule);
    assert_eq!(open.iter().map(|o| o.1.as_str()).collect::<Vec<_>>(), ["erp:1"], "{open:?}");
    let mut e = Engine::open(&live, &f.dsn).unwrap();
    let hers = signals(&mut e, &clara);
    assert_eq!(hers.len(), 1, "{hers:?}");
    assert_eq!(hers[0]["object"], "Customer/erp:1", "{hers:?}");
}
