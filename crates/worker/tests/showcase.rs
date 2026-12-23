//! The order-to-cash showcase (samples/unseen/SHOWCASE.md), as close as the tests get to running its script. It takes
//! the steps of `samples/unseen/showcase/run.py` in the same order, through the engine as the same people: Settings, the
//! agent with its limits and holdout, its rounds, the senior's batches, the outbox, the customers paying and a sync. It
//! uses the same stand-in model (`showcase/model.py`) and customers (`showcase/customers.py`), with the fake mail server
//! in `tests/fakes/mail.py`, on a copy of the unseen source. Its measured result is checked against answers.sql's queries
//! 6 and 7, at both clearances the story has: the finance senior counts key accounts, and the clerk counts nothing above
//! them. Needs the containers from `docker compose up` in `deploy/`.
//!
//! It works on a slice of the sample's overdue invoices, so the agent, the senior's batches and the outbox go through
//! about 170 of their 590 and the test runs with the rest: every one whose reminder can go without a person, under
//! 5,000 still open, so the agent still reaches its daily limit, and every sixth of those a person must approve, a few
//! of them key accounts'. The others are taken out of the copy before Sepia first reads it, and the answer key reads
//! the same copy, so what's measured is checked as before.

use crate::mail::{ERP_ADMIN, World, python, repo, run_worker, source};
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, agents, settings};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

const PASSWORD: &str = "showcase-test-password";
const DAYS: &str = "90";
/// The agent's limits, as the script sets them.
const MOST_ALONE_A_DAY: i64 = 25;
/// Every how many of the overdue invoices a person must approve a reminder for the test keeps.
const SLICE: i32 = 6;

/// A helper from the showcase, which prints its ports and runs until its stdin closes.
struct Helper(Child, Value);

impl Helper {
    fn start(script: &str) -> Self {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut child = Command::new(program).args(prefix).arg(repo().join(script)).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let ports = serde_json::from_str(&line).unwrap_or_else(|_| panic!("{script} didn't start: {line}"));
        Self(child, ports)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A copy of the unseen source the customers pay into, dropped with the test.
struct Source {
    name: String,
    dsn: String,
}

impl Drop for Source {
    fn drop(&mut self) {
        store::drop_at(ERP_ADMIN, &self.name);
    }
}

/// Query `number` of answers.sql, with its psql variables filled in.
fn answer_key(number: usize, values: &[(&str, String)]) -> String {
    let text = include_str!("../../../samples/unseen/answers.sql");
    let start = text.find(&format!("-- {number}. ")).unwrap_or_else(|| panic!("answers.sql has no query {number}"));
    let select = start + text[start..].find("SELECT").unwrap();
    let end = select + text[select..].find(';').unwrap();
    let mut sql = text[select..end].to_string();
    for (name, value) in values {
        sql = sql.replace(&format!(":'{name}'"), &format!("'{}'", value.replace('\'', "''")));
    }
    sql
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}

/// The agent's entry in a reader's `value`.
fn chaser(value: &Value) -> Value {
    value["measures"][0]["agents"].as_array().and_then(|a| a.iter().find(|a| a["agent"] == "chaser")).cloned().unwrap_or_else(|| panic!("no chaser in {value}"))
}

#[test]
fn the_showcase_measures_days_to_get_paid_against_its_holdout_as_the_answer_key_does() {
    let world = World::new("showcase");
    let compiled = world.compiled();
    let (name, dsn) = store::copy_at(ERP_ADMIN, "showcase_erp", &source());
    let source = Source { name, dsn };
    // The slice: of the overdue invoices a reminder for needs a person, all but every sixth leave this copy before Sepia
    // first reads it.
    let taken = Client::connect(&source.dsn, NoTls)
        .unwrap()
        .execute("DELETE FROM rg_k WHERE sto_kz = '' AND bez_ct < betr_ct AND faell_dat < CURRENT_DATE AND rgnr % $1 <> 0 AND betr_ct - bez_ct >= 500000", &[&SLICE])
        .unwrap();
    assert!(taken > 0, "the copy had no overdue invoices to slice");
    let raw = std::env::temp_dir().join(format!("{}-raw", source.name));
    let raw = raw.to_string_lossy().to_string();
    let sync = || run_worker("sync", &world.model, &world.store, &["--raw", &raw], &[("SEPIA_SOURCE_ERP_DSN", &source.dsn)]);
    // The store as a fresh install has it: synced from the source as it is today.
    sync();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let finance = ["finance".to_string()];

    // 1. People, the team that owns overdue invoices, and the agent's model, in Settings.
    let token = actors::add(&mut world.client(), &compiled.ontology, "lena", "person", "restricted", &finance, None).unwrap();
    let lena = e.authenticate(&token).unwrap();
    let settle = |e: &mut Engine<'_>, change: Value| {
        let done = settings::change(e, &lena, &change);
        assert!(done.get("error").is_none(), "{change}: {done}");
        done
    };
    for (who, level) in [("ida", "confidential"), ("tom", "internal")] {
        settle(&mut e, json!({ "do": "add_person", "id": who, "level": level, "compartments": finance, "password": PASSWORD }));
    }
    settle(&mut e, json!({ "do": "add_team", "id": "receivables", "name": "Receivables" }));
    for who in ["ida", "tom"] {
        settle(&mut e, json!({ "do": "add_member", "id": "receivables", "person": who }));
    }
    let routed = settle(&mut e, json!({ "do": "set_routing", "rule": "Invoice.overdue", "owner_kind": "team", "owner": "receivables", "due_days": 14 }));
    assert!(routed["assigned"].as_i64().unwrap() > 0, "{routed}");
    let model = Helper::start("samples/unseen/showcase/model.py");
    let url = format!("http://127.0.0.1:{}/v1", model.1["port"]);
    settle(&mut e, json!({ "do": "add_endpoint", "id": "stand-in", "url": url, "model": "stand-in", "runs": "inside", "highest_level": "confidential", "compartments": ["finance"] }));
    settle(&mut e, json!({ "do": "set_price", "id": "stand-in", "input_per_million": 3, "output_per_million": 15 }));
    settle(&mut e, json!({ "do": "set_spend_cap", "currency": "EUR" }));

    // 2. The agent, with its limits.
    let made = agents::create(
        &mut e,
        &lena,
        &json!({
            "id": "chaser", "task": "Send a payment reminder for each overdue invoice whose signal you're given.", "level": "confidential",
            "compartments": finance, "handles": ["Invoice.overdue"], "endpoint": "stand-in", "most_steps": 4,
            "most_runs_per_day": MOST_ALONE_A_DAY, "most_spend_per_month": 40,
            "holdout": { "share": 0.2, "measure": "Invoice.days_to_get_paid" },
        }),
    );
    assert_eq!(made["made"], "chaser", "{made}");
    let person = |id: &str| -> Actor { actors::current(&mut world.client(), &compiled.ontology, id).unwrap() };
    let (ida, tom) = (person("ida"), person("tom"));

    // 3. Before: the senior sees more overdue invoices than the clerk, who doesn't count key accounts'.
    let overdue = |e: &mut Engine<'_>, reader: &Actor| {
        let counts = e.call(reader, "flags", &json!({ "type": "Invoice", "counts": true }));
        counts["counts"].as_array().unwrap().iter().find(|c| c["rule"] == "overdue").map(|c| c["open"].as_i64().unwrap()).unwrap_or(0)
    };
    let (ida_before, tom_before) = (overdue(&mut e, &ida), overdue(&mut e, &tom));
    assert!(tom_before > 0 && ida_before > tom_before, "ida {ida_before}, tom {tom_before}");

    // 4. The agent works through its list, within its limits.
    let mut rounds = 0;
    loop {
        let report = agents::run_once(&mut e);
        let handled = report["handled"].as_array().unwrap();
        assert!(handled.iter().all(|h| h["state"] != "not_started"), "it stopped: {report}");
        if handled.is_empty() {
            break;
        }
        rounds += 1;
        assert!(rounds < 200, "the agent never finished its list");
    }
    let count = |sql: &str| -> i64 { world.client().query_one(sql, &[]).unwrap().get(0) };
    let met = count("SELECT count(*) FROM sepia.holdouts WHERE agent = 'chaser'");
    assert_eq!(met, ida_before, "it met every overdue invoice once");
    let alone = count("SELECT count(*) FROM sepia.runs WHERE actor_id = 'chaser' AND approvals_needed = 0");
    assert!(alone > 0 && alone <= MOST_ALONE_A_DAY, "{alone} went without a person");
    assert!(count("SELECT count(*) FROM sepia.runs WHERE actor_id = 'chaser' AND over_budget") > 0, "its daily limit was reached");
    let left_alone = count("SELECT count(*) FROM sepia.holdouts h JOIN sepia.runs r ON r.object_id = h.object_id AND r.actor_id = 'chaser' WHERE h.agent = 'chaser' AND h.held_out");
    assert_eq!(left_alone, 0, "nothing it left alone has a reminder");
    assert!(count("SELECT count(*) FROM sepia.model_calls WHERE actor_id = 'chaser'") > 0);

    // 5. Ida approves what waits for a person, in batches.
    loop {
        let waiting = e.call(&ida, "batches", &json!({}));
        let Some(batch) = waiting["batches"].as_array().and_then(|b| b.first()).cloned() else { break };
        let ids: Vec<Value> = batch["members"].as_array().unwrap().iter().map(|m| m["run"].clone()).collect();
        let decided = e.call(&ida, "decide_batch", &json!({ "ids": ids, "decision": "approve", "batch": batch["key"], "note": "Checked the samples." }));
        assert_eq!(decided["decided"].as_u64().unwrap() as usize, ids.len(), "{decided}");
    }
    for choice in e.call(&ida, "decisions", &json!({ "kind": "approve", "limit": 100 }))["choices"].as_array().unwrap().clone() {
        if let Some(run) = choice["opens"]["run"].as_i64() {
            e.call(&ida, "decide", &json!({ "id": run, "decision": "approve" }));
        }
    }
    assert_eq!(count("SELECT count(*) FROM sepia.runs WHERE actor_id = 'chaser' AND state = 'waiting'"), 0);

    // 6. The outbox sends the reminders to the fake mail server.
    while world.outbox()["sent"].as_array().is_some_and(|s| !s.is_empty()) {}
    let sent = world.sent().len() as i64;
    assert_eq!(sent, count("SELECT count(*) FROM sepia.runs WHERE actor_id = 'chaser' AND state = 'done'"));

    // 7. Time moves on, the sample's customers pay, and Sepia syncs.
    let python = python();
    let parts: Vec<&str> = python.split_whitespace().collect();
    let (program, prefix) = parts.split_first().unwrap();
    let mail = format!("http://127.0.0.1:{}", world.control);
    let paid = Command::new(program).args(prefix).arg(repo().join("samples/unseen/showcase/customers.py")).args(["--erp", &source.dsn, "--mail", &mail, "--days", DAYS]).output().unwrap();
    assert!(paid.status.success(), "the customers didn't pay: {}", String::from_utf8_lossy(&paid.stderr));
    let paid: Value = serde_json::from_slice(&paid.stdout).unwrap();
    assert_eq!(paid["reminded"], sent, "{paid}");
    assert!(paid["paid_after_a_reminder"].as_i64().unwrap() > 0 && paid["paid_without_one"].as_i64().unwrap() > 0, "{paid}");
    sync();

    // 8. After, at each reader's clearance, as the answer key has it from the source.
    let mut erp = Client::connect(&source.dsn, NoTls).unwrap();
    let mine = e.call(&ida, "value", &json!({}));
    let theirs = e.call(&tom, "value", &json!({}));
    let first_read = mine["measures"][0]["baseline"]["sepia_since"].as_str().unwrap().to_string();
    let mut counted = Vec::new();
    for (reader, value, key_accounts) in [(&ida, &mine, true), (&tom, &theirs, false)] {
        assert_eq!(value["measures"][0]["measure"], "Invoice.days_to_get_paid", "{value}");
        let agent = chaser(value);
        let mut total = 0;
        for part in ["worked", "held_out"] {
            let figure = &agent[part];
            assert_eq!(figure["more"], false, "{figure}");
            let numbers: Vec<String> = figure["ids"].as_array().unwrap().iter().map(|i| i.as_str().unwrap().trim_start_matches("erp:").to_string()).collect();
            let key = answer_key(6, &[("invoices", format!("{{{}}}", numbers.join(","))), ("key_accounts", key_accounts.to_string())]);
            let row = erp.query_one(&format!("SELECT invoices, paid, days_to_get_paid::float8 FROM ({key}) k"), &[]).unwrap();
            assert_eq!(row.get::<_, i64>(0), figure["count"].as_i64().unwrap(), "{}'s {part}: {figure}", reader.id);
            assert!(row.get::<_, i64>(1) > 0, "{}'s {part}: nothing was paid", reader.id);
            match (row.get::<_, Option<f64>>(2), number(&figure["value"])) {
                (Some(days), Some(shown)) => assert!((days - shown).abs() < 0.01, "{}'s {part}: the key says {days}, Sepia {shown}", reader.id),
                (days, shown) => panic!("{}'s {part}: the key says {days:?}, Sepia {shown:?}", reader.id),
            }
            total += figure["count"].as_i64().unwrap();
        }
        let effect = number(&agent["worked"]["value"]).unwrap() - number(&agent["held_out"]["value"]).unwrap();
        assert!((number(&agent["effect"]).unwrap() - effect).abs() < 0.011, "{agent}");
        // The baseline, before Sepia first read the source.
        let before = &value["measures"][0]["baseline"]["before"];
        let key = answer_key(7, &[("first_read", first_read.clone()), ("key_accounts", key_accounts.to_string())]);
        let row = erp.query_one(&format!("SELECT invoices, days_to_get_paid::float8 FROM ({key}) k"), &[]).unwrap();
        assert_eq!(row.get::<_, i64>(0), before["count"].as_i64().unwrap(), "{}'s baseline: {before}", reader.id);
        assert!((row.get::<_, f64>(1) - number(&before["value"]).unwrap()).abs() < 0.01, "{}'s baseline: {before}", reader.id);
        counted.push(total);
    }
    // The clerk counts fewer, and nothing of a key account's: none of their invoices is one.
    assert!(counted[1] < counted[0], "{counted:?}");
    let theirs_text = theirs.to_string();
    let key_accounts: Vec<String> = erp
        .query("SELECT r.rgnr::text FROM rg_k r JOIN auf_k a USING (belnr) JOIN kd_st k ON k.kdnr = a.kdnr WHERE k.kd_grp = 'KA'", &[])
        .unwrap()
        .iter()
        .map(|r| format!("\"erp:{}\"", r.get::<_, String>(0)))
        .collect();
    let mine_text = mine.to_string();
    assert!(key_accounts.iter().all(|id| !theirs_text.contains(id.as_str())), "a key account's invoice reached the clerk");
    assert!(key_accounts.iter().any(|id| mine_text.contains(id.as_str())), "the senior counts key accounts' invoices");
    // Paid invoices closed their signals, so less is overdue now, for each reader.
    let (ida_after, tom_after) = (overdue(&mut e, &ida), overdue(&mut e, &tom));
    assert!(ida_after < ida_before && tom_after < tom_before && tom_after < ida_after, "ida {ida_before} to {ida_after}, tom {tom_before} to {tom_after}");
    let _ = std::fs::remove_dir_all(&raw);
}
