//! The master data showcase (samples/crm/SHOWCASE.md), as close as the tests get to running its script. It takes the
//! steps of `samples/crm/showcase/run.py` in the same order, through the engine as the same people, on the crm sample's
//! local sales and billing systems seeded with its `story` step: Settings and routing, an agent that settles which
//! address wins where the two systems disagree, with a holdout, and one that gives billing sales' account number where a
//! firm has no golden record, a person reviewing the possible duplicates, the agents' proposals approved, the outbox
//! writing to both systems, and a sync. Then a board, which follows the systems when they change again (the `later`
//! step) and Sepia syncs. Every figure is checked against `samples/crm/answers.py`, worked out from the two systems' own
//! rows, at both clearances the story has: the steward sees the public sector and what firms owe, and the sales rep
//! neither. It uses the same stand-in model (`showcase/model.py`). Needs the store from `docker compose up` in `deploy/`.

use crate::mail::{python, repo, run_worker};
use crate::merge::World;
use sepia_engine::{Actor, Engine, actors, agents, dashboards, settings};
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

const PASSWORD: &str = "showcase-test-password";
/// The reconciler meets twenty firms and draws which to leave alone. At the script's one in five, one run in 87 left
/// none, and the sales rep, who sees fewer of them, had none to compare more often than that. At one in two, some are always left.
const RECONCILER_LEAVES_ALONE: f64 = 0.5;

/// The stand-in model, which prints its port and runs until its stdin closes.
struct Model(Child, u64);

impl Model {
    fn start() -> Self {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut child = Command::new(program).args(prefix).arg(repo().join("samples/crm/showcase/model.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let port: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("the stand-in didn't start: {line}"));
        Self(child, port["port"].as_u64().unwrap())
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What answers.py says, for a reader cleared for `level`.
fn answers(world: &World, level: &str, reviewed: bool, agreeing: &[String]) -> Value {
    let python = python();
    let parts: Vec<&str> = python.split_whitespace().collect();
    let (program, prefix) = parts.split_first().unwrap();
    let mut run = Command::new(program);
    run.args(prefix).arg(repo().join("samples/crm/answers.py")).args(["--reader", level]);
    if reviewed {
        run.arg("--reviewed");
    }
    if !agreeing.is_empty() {
        run.args(["--agreeing", &agreeing.join(",")]);
    }
    let output = run.env("SEPIA_SOURCE_BILLING_DSN", &world.billing).env("SEPIA_SOURCE_CRM_DSN", &world.crm).env("SEPIA_ALLOW_LOCAL_SERVICES", "1").output().unwrap();
    assert!(output.status.success(), "answers.py: {}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn outbox(world: &World) -> Value {
    run_worker("outbox", &repo().join("samples/crm"), &world.store, &["--once"], &[("SEPIA_SOURCE_BILLING_DSN", &world.billing), ("SEPIA_SOURCE_CRM_DSN", &world.crm), ("SEPIA_ALLOW_LOCAL_SERVICES", "1")])["outbox"].clone()
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str().and_then(|s| s.parse().ok())).or_else(|| value.get("amount").and_then(number)).or_else(|| value.as_array().and_then(|a| a.first()).and_then(number))
}

/// A metric's one number, as a reader reads it.
fn metric(e: &mut Engine<'_>, reader: &Actor, name: &str) -> f64 {
    let read = e.call(reader, "metric", &json!({ "name": name }));
    number(&read["value"]).unwrap_or_else(|| panic!("{} reads no {name}: {read}", reader.id))
}

/// A metric grouped, as each group's key and number.
fn grouped(read: &Value) -> HashMap<String, f64> {
    let groups = read["groups"].as_array().or_else(|| read["rows"].as_array()).unwrap_or_else(|| panic!("no groups: {read}"));
    groups
        .iter()
        .map(|g| {
            let key = g.get("group").or_else(|| g.get("key")).cloned().unwrap_or_default();
            let key = key.as_str().map(str::to_string).or_else(|| key.as_array().and_then(|k| k.first()).and_then(|k| k.as_str()).map(str::to_string)).unwrap_or_else(|| key.to_string());
            (key, number(&g["value"]).unwrap_or_else(|| panic!("a group with no number: {g}")))
        })
        .collect()
}

fn opened(e: &mut Engine<'_>, reader: &Actor, ty: &str, rule: &str) -> Value {
    let counts = e.call(reader, "flags", &json!({ "type": ty, "counts": true }));
    counts["counts"].as_array().unwrap_or_else(|| panic!("{counts}")).iter().find(|c| c["rule"] == rule).cloned().unwrap_or(json!({ "open": 0 }))
}

fn duplicates_waiting(e: &mut Engine<'_>, reader: &Actor) -> Vec<i64> {
    let waiting = e.call(reader, "decisions", &json!({ "kind": "duplicate", "limit": 100 }));
    waiting["choices"].as_array().unwrap_or_else(|| panic!("{waiting}")).iter().filter_map(|c| c["opens"]["duplicate"].as_i64()).collect()
}

/// The two-letter codes billing keeps countries as, by the names sales writes.
fn same_country(a: &Value, b: &Value) -> bool {
    let code = |v: &Value| {
        let text = v.as_str().map(str::to_string).or_else(|| v.get("value").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
        match text.as_str() {
            "Germany" => "DE".to_string(),
            "United Kingdom" => "GB".to_string(),
            "United States" => "US".to_string(),
            "France" => "FR".to_string(),
            "Netherlands" => "NL".to_string(),
            "Sweden" => "SE".to_string(),
            "Norway" => "NO".to_string(),
            other => other.to_string(),
        }
    };
    code(a) == code(b)
}

/// Runs the agents' rounds until they've nothing left, and says how many pieces of work they handled.
fn rounds(e: &mut Engine<'_>) -> usize {
    let mut handled = 0;
    for _ in 0..100 {
        let report = agents::run_once(e);
        let list = report["handled"].as_array().unwrap();
        assert!(list.iter().all(|h| h["state"] != "not_started"), "an agent stopped: {report}");
        if list.is_empty() {
            return handled;
        }
        handled += list.len();
    }
    panic!("the agents never finished their lists");
}

/// The steward approves what waits for her, in batches as Decisions offers them, and the rest one at a time.
fn approve_all(e: &mut Engine<'_>, steward: &Actor) -> i64 {
    let mut approved = 0;
    loop {
        let waiting = e.call(steward, "batches", &json!({}));
        let Some(batch) = waiting["batches"].as_array().and_then(|b| b.first()).cloned() else { break };
        let ids: Vec<Value> = batch["members"].as_array().unwrap().iter().map(|m| m["run"].clone()).collect();
        let decided = e.call(steward, "decide_batch", &json!({ "ids": ids, "decision": "approve", "batch": batch["key"], "note": "Checked the samples." }));
        assert_eq!(decided["decided"].as_u64().unwrap() as usize, ids.len(), "{decided}");
        approved += ids.len() as i64;
    }
    for choice in e.call(steward, "decisions", &json!({ "kind": "approve", "limit": 100 }))["choices"].as_array().unwrap().clone() {
        if let Some(run) = choice["opens"]["run"].as_i64() {
            let done = e.call(steward, "decide", &json!({ "id": run, "decision": "approve" }));
            assert!(done.get("error").is_none(), "{done}");
            approved += 1;
        }
    }
    approved
}

/// What a reader sees of the figures answers.py gives, checked against it.
fn check(e: &mut Engine<'_>, reader: &Actor, key: &Value, when: &str) {
    let who = format!("{}'s {when}", reader.id);
    assert_eq!(metric(e, reader, "GoldenCustomer.golden_count"), key["golden"].as_f64().unwrap(), "{who} golden records");
    assert_eq!(metric(e, reader, "Customer.customer_count"), key["customers"].as_f64().unwrap(), "{who} customers");
    let coverage = metric(e, reader, "Customer.golden_share");
    assert!((coverage - key["coverage"].as_f64().unwrap()).abs() < 0.01, "{who} coverage: Sepia {coverage}, the key {}", key["coverage"]);
    let conflicts = opened(e, reader, "GoldenCustomer", "emails_disagree");
    assert_eq!(conflicts["open"], key["conflicts"], "{who} conflicts: {conflicts}");
    match key["at_stake"].as_f64() {
        Some(stake) => assert!((number(&conflicts["value"]).unwrap_or(0.0) - stake).abs() < 0.01, "{who} at stake: {conflicts}"),
        None => assert!(conflicts.get("value").is_none_or(Value::is_null), "{who}: a reader not cleared for balances sees none: {conflicts}"),
    }
    assert_eq!(opened(e, reader, "Customer", "not_joined")["open"], key["unjoined"], "{who} firms with no golden record");
}

/// A board's charts as a reader reads them, each by the read it shows: its metric, and what it's grouped by. A reader
/// cleared for less than the board's owner sees titles made from the reads, so it's found by those.
fn board(e: &mut Engine<'_>, reader: &Actor, id: &str) -> Vec<Value> {
    let read = dashboards::read(e, reader, id, None);
    read["charts"].as_array().unwrap_or_else(|| panic!("{read}")).clone()
}

fn chart<'v>(charts: &'v [Value], name: &str, by: Option<&str>) -> Option<&'v Value> {
    charts.iter().find(|c| c["source"]["args"]["name"] == name && c["source"]["args"]["group_by"].as_str() == by).map(|c| &c["result"])
}

/// The board's figures, against answers.py's.
fn check_board(e: &mut Engine<'_>, reader: &Actor, id: &str, key: &Value, when: &str) {
    let who = format!("{}'s board {when}", reader.id);
    let charts = board(e, reader, id);
    let golden = chart(&charts, "GoldenCustomer.golden_count", None).unwrap_or_else(|| panic!("{who}: {charts:?}"));
    assert_eq!(number(&golden["value"]), key["golden"].as_f64(), "{who}: {golden}");
    let by_segment = grouped(chart(&charts, "GoldenCustomer.golden_count", Some("segment")).unwrap());
    let want: HashMap<String, f64> = key["golden_by_segment"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_f64().unwrap())).collect();
    assert_eq!(by_segment, want, "{who}");
    let coverage = number(&chart(&charts, "Customer.golden_share", None).unwrap()["value"]).unwrap();
    assert!((coverage - key["coverage"].as_f64().unwrap()).abs() < 0.01, "{who}: coverage {coverage}");
    let signals = charts.iter().find(|c| c["source"]["tool"] == "flags").map(|c| &c["result"]).unwrap();
    let conflicts = signals["counts"].as_array().unwrap().iter().find(|c| c["rule"] == "emails_disagree").map_or(0, |c| c["open"].as_i64().unwrap());
    assert_eq!(Some(conflicts), key["conflicts"].as_i64(), "{who}: {signals}");
    match key["balance_by_segment"].as_object() {
        Some(want) => {
            let owed = grouped(chart(&charts, "GoldenCustomer.total_balance", Some("segment")).unwrap_or_else(|| panic!("{who}: no balance chart")));
            for (segment, amount) in want {
                assert!((owed[segment] - amount.as_f64().unwrap()).abs() < 0.01, "{who}: {segment} owes {} not {amount}", owed[segment]);
            }
        }
        None => {
            assert!(chart(&charts, "GoldenCustomer.total_balance", Some("segment")).is_none(), "{who}: balances reach a reader not cleared for them");
            assert_eq!(charts.iter().filter(|c| c["withheld"] == true).count(), 1, "{who}: the balance chart is withheld");
        }
    }
}

#[test]
fn the_master_data_showcase_reviews_near_matches_settles_conflicts_and_keeps_its_board_right_as_sources_change() {
    let world = World::new("master");
    world.seed("story");
    // The store as a fresh install has it: synced from both systems as they are today.
    world.sync();
    let inputs = read_dir(&repo().join("samples/crm")).unwrap();
    let compiled: Compiled = compile_full(&inputs).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let both = ["sales".to_string(), "finance".to_string()];
    let sales = ["sales".to_string()];

    // 1. People, the revenue operations team, routing, and the agents' model, in Settings.
    let token = actors::add(&mut world.store(), &compiled.ontology, "lena", "person", "restricted", &both, None).unwrap();
    let lena = e.authenticate(&token).unwrap();
    let settle = |e: &mut Engine<'_>, change: Value| {
        let done = settings::change(e, &lena, &change);
        assert!(done.get("error").is_none(), "{change}: {done}");
        done
    };
    settle(&mut e, json!({ "do": "add_person", "id": "nora", "level": "confidential", "compartments": both, "password": PASSWORD }));
    settle(&mut e, json!({ "do": "add_person", "id": "sam", "level": "internal", "compartments": sales, "password": PASSWORD }));
    settle(&mut e, json!({ "do": "add_team", "id": "revenue_ops", "name": "Revenue operations" }));
    for who in ["nora", "sam"] {
        settle(&mut e, json!({ "do": "add_member", "id": "revenue_ops", "person": who }));
    }
    let routed = settle(&mut e, json!({ "do": "set_routing", "rule": "GoldenCustomer.emails_disagree", "owner_kind": "team", "owner": "revenue_ops", "due_days": 5 }));
    assert_eq!(routed["assigned"], 20, "{routed}");
    settle(&mut e, json!({ "do": "set_routing", "rule": "Customer.not_joined", "owner_kind": "person", "owner": "nora", "due_days": 5 }));
    let model = Model::start();
    let url = format!("http://127.0.0.1:{}/v1", model.1);
    settle(&mut e, json!({ "do": "add_endpoint", "id": "stand-in", "url": url, "model": "stand-in", "runs": "inside", "highest_level": "confidential", "compartments": sales }));
    settle(&mut e, json!({ "do": "set_price", "id": "stand-in", "input_per_million": 3, "output_per_million": 15 }));
    settle(&mut e, json!({ "do": "set_spend_cap", "currency": "EUR" }));

    // 2. The agents, with their limits.
    for agent in [
        json!({
            "id": "reconciler", "task": "Where sales and billing write to different addresses, propose the one that wins.", "level": "confidential",
            "compartments": sales, "handles": ["GoldenCustomer.emails_disagree"], "endpoint": "stand-in", "most_steps": 4,
            "most_runs_per_day": 50, "most_spend_per_month": 20, "holdout": { "share": RECONCILER_LEAVES_ALONE, "measure": "GoldenCustomer.agreeing_share" },
        }),
        json!({
            "id": "joiner", "task": "Where a firm is one record in both systems with no golden record, give billing sales' account number.",
            "level": "confidential", "compartments": sales, "handles": ["Customer.not_joined"], "endpoint": "stand-in", "most_steps": 3,
            "most_runs_per_day": 50, "most_spend_per_month": 20,
        }),
    ] {
        let made = agents::create(&mut e, &lena, &agent);
        assert_eq!(made["made"], agent["id"], "{made}");
    }
    let person = |id: &str| -> Actor { actors::current(&mut world.store(), &compiled.ontology, id).unwrap() };
    let (nora, sam) = (person("nora"), person("sam"));
    let readers = [(&nora, "confidential"), (&sam, "internal")];

    // 3. Before: each reader counts what answers.py gives, at their clearance.
    for (reader, level) in readers {
        let key = answers(&world, level, false, &[]);
        check(&mut e, reader, &key, "before");
        let waiting = duplicates_waiting(&mut e, reader);
        let pairs = key["to_merge"].as_array().unwrap().len() + key["to_reject"].as_array().unwrap().len();
        assert_eq!(waiting.len(), pairs, "{}'s possible duplicates: {key}", reader.id);
    }

    // 4. The steward reviews the possible duplicates: one firm where both hold the same country, two where they don't.
    let (mut merged, mut rejected) = (0, 0);
    for id in duplicates_waiting(&mut e, &nora) {
        let view = e.call(&nora, "duplicate", &json!({ "id": id }));
        let country = view["compare"].as_array().or_else(|| view["values"].as_array()).unwrap_or_else(|| panic!("{view}")).iter().find(|r| r["property"] == "country").cloned().unwrap_or_else(|| panic!("no country: {view}"));
        let decision = if same_country(&country["a"], &country["b"]) { "merge" } else { "reject" };
        let done = e.call(&nora, "decide_duplicate", &json!({ "id": id, "decision": decision }));
        assert!(done.get("error").is_none(), "{done}");
        if decision == "merge" { merged += 1 } else { rejected += 1 }
    }
    let key = answers(&world, "confidential", false, &[]);
    assert_eq!((merged, rejected), (key["to_merge"].as_array().unwrap().len(), key["to_reject"].as_array().unwrap().len()));

    // 5 to 7. Sepia syncs, so each merged firm takes its values from its rows, sales' account number first, and finds
    // those with no golden record. The agents propose, the steward approves, the outbox writes to both systems, and Sepia
    // syncs again.
    world.sync();
    let handled = rounds(&mut e);
    assert!(handled > 0);
    let approved = approve_all(&mut e, &nora);
    let mut store = world.store();
    let count = |store: &mut postgres::Client, sql: &str| -> i64 { store.query_one(sql, &[]).unwrap().get(0) };
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.runs WHERE state = 'waiting'"), 0);
    assert!(approved > 0);
    let held = count(&mut store, "SELECT count(*) FROM sepia.holdouts WHERE agent = 'reconciler' AND held_out");
    assert!(held > 0, "the reconciler left some alone");
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.holdouts h JOIN sepia.runs r ON r.object_id = h.object_id AND r.actor_id = 'reconciler' WHERE h.agent = 'reconciler' AND h.held_out"), 0, "nothing it left alone was touched");
    while outbox(&world)["sent"].as_array().is_some_and(|s| !s.is_empty()) {}
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.runs WHERE state = 'done'"), approved, "every approved write went");
    // The address each proposal wrote is the one answers.py says wins.
    let winners = key["winners"].clone();
    for row in store.query("SELECT object_id, action FROM sepia.runs WHERE actor_id = 'reconciler'", &[]).unwrap() {
        let (object, action): (String, String) = (row.get(0), row.get(1));
        let number = object.trim_start_matches("crm+billing:");
        let want = if winners[number] == "billing" { "use_billing_email" } else { "use_sales_email" };
        assert_eq!(action, want, "{number}");
    }
    world.sync();

    // 8. After, at each reader's clearance, as answers.py has it from the two systems now.
    for (reader, level) in readers {
        let key = answers(&world, level, true, &[]);
        check(&mut e, reader, &key, "after");
        assert_eq!(key["unjoined"], 0, "every merged firm has a golden record: {key}");
        assert!(duplicates_waiting(&mut e, reader).is_empty(), "{}'s possible duplicates are all decided", reader.id);
        let value = e.call(reader, "value", &json!({}));
        let measure = value["measures"].as_array().unwrap_or_else(|| panic!("{value}")).iter().find(|m| m["measure"] == "GoldenCustomer.agreeing_share").cloned().unwrap_or_else(|| panic!("{value}"));
        let agent = measure["agents"].as_array().unwrap().iter().find(|a| a["agent"] == "reconciler").cloned().unwrap();
        for (part, want) in [("worked", 100.0), ("held_out", 0.0)] {
            let figure = &agent[part];
            let ids: Vec<String> = figure["ids"].as_array().unwrap().iter().map(|i| i.as_str().unwrap().rsplit(':').next().unwrap().to_string()).collect();
            let key = answers(&world, level, true, &ids);
            assert_eq!(key["agreeing"].as_f64(), Some(want), "{}'s {part}: {figure} {key}", reader.id);
            assert!((number(&figure["value"]).unwrap() - want).abs() < 0.01, "{}'s {part}: {figure}", reader.id);
        }
    }

    // 9. A board, made by the steward and shared with the sales rep, read by each at their clearance.
    let made = dashboards::create(&mut e, &nora, &json!({ "title": "Customer master data" }));
    let id = made["id"].as_i64().unwrap_or_else(|| panic!("{made}")).to_string();
    for (kind, title, source) in [
        ("number", "Golden records", json!({ "tool": "metric", "args": { "name": "GoldenCustomer.golden_count" } })),
        ("bars", "Golden records by segment", json!({ "tool": "metric", "args": { "name": "GoldenCustomer.golden_count", "group_by": "segment" } })),
        ("bars", "What they owe, by segment", json!({ "tool": "metric", "args": { "name": "GoldenCustomer.total_balance", "group_by": "segment" } })),
        ("number", "Customers with one golden record, %", json!({ "tool": "metric", "args": { "name": "Customer.golden_share" } })),
        ("flags", "Open signals", json!({ "tool": "flags", "args": { "counts": true } })),
    ] {
        let pinned = dashboards::pin(&mut e, &nora, &json!({ "dashboard": made["id"], "kind": kind, "title": title, "source": source }));
        assert!(pinned.get("error").is_none(), "{title}: {pinned}");
    }
    let shared = e.call(&nora, "share", &json!({ "board": made["id"], "person": "sam" }));
    assert!(shared.get("error").is_none(), "{shared}");
    for (reader, level) in readers {
        check_board(&mut e, reader, &id, &answers(&world, level, true, &[]), "after the fixes");
    }

    // 10. The systems change again, Sepia syncs, and the board follows.
    world.seed("later");
    world.sync();
    for (reader, level) in readers {
        let key = answers(&world, level, true, &[]);
        check(&mut e, reader, &key, "after the systems changed");
        check_board(&mut e, reader, &id, &key, "after the systems changed");
    }
}
