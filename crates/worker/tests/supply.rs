//! The supply chain showcase (samples/adventureworks/SHOWCASE.md), as close as the tests get to running its script. It
//! takes the steps of `samples/adventureworks/showcase/run.py` in the same order, through the engine as the same people:
//! Settings and routing, an agent that orders what runs low within its limit, an agent that chases late suppliers by
//! email with a holdout, their rounds, the lead's approvals, the outbox to the suppliers' system and the mail server, the
//! suppliers' replies read back over IMAP and their dates recorded, and a sync. It uses the same stand-in model
//! (`showcase/model.py`) and suppliers (`showcase/suppliers.py`), with the fakes in `tests/fakes`, on a copy of
//! AdventureWorks cut down so it takes a few minutes: only open work orders, and only some suppliers' lines late. Its
//! measured result is checked against answers.sql's queries 8 to 10, worked out from that copy, at both clearances the
//! story has: the purchasing lead sees prices and suppliers on credit watch, and the buyer neither. Needs the containers
//! from `docker compose up` in `deploy/`, and AdventureWorks restored with its `seed.sh`.

use crate::mail::{ERP_ADMIN, python, repo, run_worker};
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, agents, settings};
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

const PASSWORD: &str = "showcase-test-password";
/// The buyer's limit is the script's. The chaser meets some thirty lines and draws which to leave alone, so with the
/// script's 25 a day and one line in five, a run could never reach its limit, or leave nothing alone. These always do both.
const BUYER_ALONE_A_DAY: i64 = 40;
const CHASER_ALONE_A_DAY: i64 = 10;
const CHASER_LEAVES_ALONE: f64 = 0.3;

/// AdventureWorks cut down for the test: only open work orders matter to the model, so the others go, and only the late
/// lines of the first suppliers by number, and of those on credit watch, stay late. The rest are due a month on.
const CUT: &str = "
DELETE FROM production.workorderrouting WHERE workorderid IN (SELECT workorderid FROM production.workorder WHERE enddate IS NOT NULL);
DELETE FROM production.workorder WHERE enddate IS NOT NULL;
UPDATE purchasing.purchaseorderdetail d SET duedate = current_date + 30
FROM purchasing.purchaseorderheader h
WHERE h.purchaseorderid = d.purchaseorderid AND h.status IN (1, 2) AND d.duedate < current_date
  AND h.vendorid >= 1530 AND h.vendorid NOT IN (SELECT businessentityid FROM purchasing.vendor WHERE creditrating = 5);
ANALYZE;
";

/// A helper from the showcase or the fakes, which prints its ports and runs until its stdin closes.
struct Helper(Child, Value);

impl Helper {
    fn start(script: &str, args: &[&str]) -> Self {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut child = Command::new(program).args(prefix).arg(repo().join(script)).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let ports = serde_json::from_str(&line).unwrap_or_else(|_| panic!("{script} didn't start: {line}"));
        Self(child, ports)
    }

    fn port(&self, name: &str) -> u64 {
        self.1[name].as_u64().unwrap()
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The copy of the source, dropped with the test, with what syncs and sends need.
struct World {
    erp_name: String,
    erp: String,
    store_name: String,
    store: String,
    model: PathBuf,
    raw: String,
    env: Vec<(String, String)>,
    mail: Helper,
    _supplier: Helper,
}

impl Drop for World {
    fn drop(&mut self) {
        store::drop_at(ERP_ADMIN, &self.erp_name);
        store::drop(&self.store_name);
        let _ = std::fs::remove_dir_all(&self.raw);
    }
}

impl World {
    fn env(&self) -> Vec<(&str, &str)> {
        self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    fn sync(&self) -> Value {
        run_worker("sync", &self.model, &self.store, &["--raw", &self.raw], &self.env())
    }

    fn outbox(&self) -> Value {
        run_worker("outbox", &self.model, &self.store, &["--once"], &self.env())["outbox"].clone()
    }

    fn client(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }

    fn mail_control(&self) -> String {
        format!("http://127.0.0.1:{}", self.mail.port("http"))
    }
}

fn http_get(port: u64, path: &str) -> Value {
    let mut stream = TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
    write!(stream, "GET {path} HTTP/1.0\r\n\r\n").unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    serde_json::from_str(reply.split("\r\n\r\n").nth(1).unwrap_or_default()).unwrap()
}

/// Query `number` of answers.sql, with its psql variables filled in, as rows of JSON.
fn answer_key(erp: &mut Client, number: usize, values: &[(&str, String)]) -> Vec<Value> {
    let text = include_str!("../../../samples/adventureworks/answers.sql");
    let start = text.find(&format!("-- {number}. ")).unwrap_or_else(|| panic!("answers.sql has no query {number}"));
    let mut body = Vec::new();
    for line in text[start..].lines() {
        if body.is_empty() && line.starts_with("--") {
            continue;
        }
        body.push(line);
        if line.trim_end().ends_with(';') {
            break;
        }
    }
    let mut sql = body.join("\n").trim_end().trim_end_matches(';').to_string();
    for (name, value) in values {
        sql = sql.replace(&format!(":'{name}'"), &format!("'{}'", value.replace('\'', "''")));
    }
    let rows = erp.query(&format!("SELECT to_jsonb(k)::text FROM ({sql}) k"), &[]).unwrap();
    rows.iter().map(|r| serde_json::from_str(&r.get::<_, String>(0)).unwrap()).collect()
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str().and_then(|s| s.parse().ok())).or_else(|| value.get("amount").and_then(number))
}

fn array(ids: &[String]) -> String {
    format!("{{{}}}", ids.join(","))
}

/// The open signals of each rule on a type, as a reader counts them.
fn open(e: &mut Engine<'_>, reader: &Actor, ty: &str) -> HashMap<String, Value> {
    let counts = e.call(reader, "flags", &json!({ "type": ty, "counts": true }));
    counts["counts"].as_array().unwrap_or_else(|| panic!("{counts}")).iter().map(|c| (c["rule"].as_str().unwrap_or_default().to_string(), c.clone())).collect()
}

fn opened(counts: &HashMap<String, Value>, rule: &str) -> i64 {
    counts.get(rule).and_then(|c| c["open"].as_i64()).unwrap_or(0)
}

/// Whether a reader counts a line of query 9: the buyer isn't cleared for suppliers on credit watch.
fn sees(lead: bool, row: &Value) -> bool {
    lead || row["raised"] == false
}

fn chaser(value: &Value) -> Value {
    value["measures"][0]["agents"].as_array().and_then(|a| a.iter().find(|a| a["agent"] == "chaser")).cloned().unwrap_or_else(|| panic!("no chaser in {value}"))
}

fn ids(figure: &Value) -> Vec<String> {
    figure["ids"].as_array().unwrap().iter().map(|i| i.as_str().unwrap().rsplit(['/', ':']).next().unwrap().to_string()).collect()
}

/// Runs the agents' rounds until neither has anything left, and says how many pieces of work they handled.
fn rounds(e: &mut Engine<'_>) -> usize {
    let mut handled = 0;
    for _ in 0..200 {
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

/// The lead approves what waits for her, in batches as Decisions offers them, and the rest one at a time.
fn approve_all(e: &mut Engine<'_>, lead: &Actor) -> i64 {
    let mut approved = 0;
    loop {
        let waiting = e.call(lead, "batches", &json!({}));
        let Some(batch) = waiting["batches"].as_array().and_then(|b| b.first()).cloned() else { break };
        let ids: Vec<Value> = batch["members"].as_array().unwrap().iter().map(|m| m["run"].clone()).collect();
        let decided = e.call(lead, "decide_batch", &json!({ "ids": ids, "decision": "approve", "batch": batch["key"], "note": "Checked the samples." }));
        assert_eq!(decided["decided"].as_u64().unwrap() as usize, ids.len(), "{decided}");
        approved += ids.len() as i64;
    }
    for choice in e.call(lead, "decisions", &json!({ "kind": "approve", "limit": 100 }))["choices"].as_array().unwrap().clone() {
        if let Some(run) = choice["opens"]["run"].as_i64() {
            let done = e.call(lead, "decide", &json!({ "id": run, "decision": "approve" }));
            assert!(done.get("error").is_none(), "{done}");
            approved += 1;
        }
    }
    approved
}

fn world() -> World {
    store::clean(ERP_ADMIN);
    let template = store::template_at(ERP_ADMIN, "supply", CUT, Some("adventureworks"), |dsn| Client::connect(dsn, NoTls).unwrap().batch_execute(CUT).unwrap());
    let (erp_name, erp) = store::copy_at(ERP_ADMIN, "supply_erp", &template);
    let (store_name, store) = store::empty("supply");
    let mail = Helper::start("tests/fakes/mail.py", &[]);
    let supplier = Helper::start("tests/fakes/supplier.py", &[]);
    let raw = std::env::temp_dir().join(format!("{store_name}-raw")).to_string_lossy().to_string();
    let env = vec![
        ("SEPIA_SOURCE_ERP_DSN".to_string(), erp.clone()),
        ("SEPIA_SOURCE_SUPPLIER_COMMS_DSN".to_string(), format!("http://127.0.0.1:{}?key=supplier-test-key", supplier.port("port"))),
        ("SEPIA_ALLOW_LOCAL_SERVICES".to_string(), "1".to_string()),
        (
            "SEPIA_SOURCE_MAIL_DSN".to_string(),
            format!(
                "smtp://sepia:mail-test-password@127.0.0.1:{}?security=none&from=purchasing%40adventure-works.example&imap={}&imap_security=none",
                mail.port("smtp"),
                mail.port("imap")
            ),
        ),
    ];
    World { erp_name, erp, store_name, store, model: repo().join("samples/adventureworks"), raw, env, mail, _supplier: supplier }
}

#[test]
fn the_supply_chain_showcase_orders_within_its_limit_chases_by_email_and_measures_dates_against_its_holdout() {
    let world = world();
    let compiled: Compiled = compile_full(&read_dir(&world.model).unwrap()).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    // The store as a fresh install has it: synced from the source as it is today.
    world.sync();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let mut erp = Client::connect(&world.erp, NoTls).unwrap();
    let both = ["procurement".to_string(), "finance".to_string()];
    let procurement = ["procurement".to_string()];

    // 1. People, the purchasing team, routing, and the agents' model, in Settings.
    let token = actors::add(&mut world.client(), &compiled.ontology, "lena", "person", "restricted", &both, None).unwrap();
    let lena = e.authenticate(&token).unwrap();
    let settle = |e: &mut Engine<'_>, change: Value| {
        let done = settings::change(e, &lena, &change);
        assert!(done.get("error").is_none(), "{change}: {done}");
        done
    };
    settle(&mut e, json!({ "do": "add_person", "id": "marta", "level": "confidential", "compartments": both, "password": PASSWORD }));
    settle(&mut e, json!({ "do": "add_person", "id": "ben", "level": "internal", "compartments": procurement, "password": PASSWORD }));
    settle(&mut e, json!({ "do": "add_team", "id": "purchasing", "name": "Purchasing" }));
    for who in ["marta", "ben"] {
        settle(&mut e, json!({ "do": "add_member", "id": "purchasing", "person": who }));
    }
    for (rule, kind, owner, due) in [
        ("Part.below_reorder_point", "team", "purchasing", 3),
        ("OrderLine.delivery_late", "team", "purchasing", 7),
        ("OrderLine.threatens_production", "person", "marta", 2),
    ] {
        let routed = settle(&mut e, json!({ "do": "set_routing", "rule": rule, "owner_kind": kind, "owner": owner, "due_days": due }));
        assert!(routed["assigned"].as_i64().unwrap() > 0, "{rule}: {routed}");
    }
    let model = Helper::start("samples/adventureworks/showcase/model.py", &[]);
    let url = format!("http://127.0.0.1:{}/v1", model.port("port"));
    settle(&mut e, json!({ "do": "add_endpoint", "id": "stand-in", "url": url, "model": "stand-in", "runs": "inside", "highest_level": "confidential", "compartments": both }));
    settle(&mut e, json!({ "do": "set_price", "id": "stand-in", "input_per_million": 3, "output_per_million": 15 }));
    settle(&mut e, json!({ "do": "set_spend_cap", "currency": "EUR" }));

    // 2. The agents, with their limits.
    for agent in [
        json!({
            "id": "buyer", "task": "Order what's short of parts below their reorder point, and send the drafts.", "level": "confidential",
            "compartments": both, "handles": ["Part.below_reorder_point", "PurchaseOrder.not_sent"], "endpoint": "stand-in", "most_steps": 5,
            "most_runs_per_day": BUYER_ALONE_A_DAY, "most_spend_per_month": 40,
        }),
        json!({
            "id": "chaser", "task": "Email late suppliers for a date, and record the date they reply with.", "level": "confidential",
            "compartments": procurement, "handles": ["OrderLine.delivery_late"], "endpoint": "stand-in", "most_steps": 4,
            "most_runs_per_day": CHASER_ALONE_A_DAY, "most_spend_per_month": 40,
            "holdout": { "share": CHASER_LEAVES_ALONE, "measure": "OrderLine.dated_share" },
        }),
    ] {
        let made = agents::create(&mut e, &lena, &agent);
        assert_eq!(made["made"], agent["id"], "{made}");
    }
    let person = |id: &str| -> Actor { actors::current(&mut world.client(), &compiled.ontology, id).unwrap() };
    let (marta, ben) = (person("marta"), person("ben"));

    // 3. Before: the lead and the buyer count what answers.sql gives, each at their clearance.
    let to_order = answer_key(&mut erp, 8, &[]);
    let lines = answer_key(&mut erp, 9, &[("chased", "{}".to_string())]);
    let late_lines = lines.iter().filter(|r| r["late"] == true).count();
    assert!(to_order.len() > 3 && late_lines > 10, "{} parts to order and {late_lines} late lines", to_order.len());
    let mut before = HashMap::new();
    for (reader, lead) in [(&marta, true), (&ben, false)] {
        let parts = open(&mut e, reader, "Part");
        let line_flags = open(&mut e, reader, "OrderLine");
        let want_late = lines.iter().filter(|r| r["late"] == true && sees(lead, r)).count() as i64;
        let want_risk = lines.iter().filter(|r| r["at_risk"] == true && sees(lead, r)).count() as i64;
        assert_eq!(opened(&parts, "below_reorder_point"), to_order.len() as i64, "{}'s parts to order: {parts:?}", reader.id);
        assert_eq!(opened(&line_flags, "delivery_late"), want_late, "{}'s late lines", reader.id);
        assert_eq!(opened(&line_flags, "threatens_production"), want_risk, "{}'s lines putting production at risk", reader.id);
        before.insert(reader.id.clone(), (want_late, want_risk));
    }
    // What's at stake: what ordering costs, for the lead, and nothing the buyer may not read.
    let cost: f64 = to_order.iter().filter_map(|r| r["reorder_cost"].as_f64()).sum();
    let parts = open(&mut e, &marta, "Part");
    assert!((number(&parts["below_reorder_point"]["value"]).unwrap_or_else(|| parts["below_reorder_point"]["value"][0]["amount"].as_f64().unwrap()) - cost).abs() < 0.01, "{parts:?}");
    assert!(open(&mut e, &ben, "Part")["below_reorder_point"].get("value").is_none_or(Value::is_null), "the buyer reads no prices");

    // 4 to 6. The agents work, the lead approves what waits, the outbox drafts what she approved, and the buyer sends
    // those drafts. A draft gets its flags at the outbox's refresh, so the buyer sees them only after it.
    rounds(&mut e);
    let mut approved = approve_all(&mut e, &marta);
    while world.outbox()["sent"].as_array().is_some_and(|s| !s.is_empty()) {}
    rounds(&mut e);
    approved += approve_all(&mut e, &marta);
    assert!(approved > 0);
    assert_eq!(world.count("SELECT count(*) FROM sepia.runs WHERE state = 'waiting'"), 0);
    let alone = world.count("SELECT count(*) FROM sepia.runs WHERE actor_id = 'chaser' AND approvals_needed = 0");
    assert!(alone > 0 && alone <= CHASER_ALONE_A_DAY, "{alone} went without a person");
    assert!(world.count("SELECT count(*) FROM sepia.runs WHERE actor_id = 'chaser' AND over_budget") > 0, "its daily limit was reached");
    let left_alone = world.count("SELECT count(*) FROM sepia.holdouts h JOIN sepia.runs r ON r.object_id = h.object_id AND r.actor_id = 'chaser' WHERE h.agent = 'chaser' AND h.held_out");
    assert_eq!(left_alone, 0, "nothing it left alone was chased");

    // 7. The outbox sends the orders and the requests for a date.
    while world.outbox()["sent"].as_array().is_some_and(|s| !s.is_empty()) {}
    let mails: Vec<Value> = http_get(world.mail.port("http"), "/_sent").as_array().unwrap().clone();
    let asked = world.count("SELECT count(*) FROM sepia.runs WHERE action = 'ask_supplier_for_date' AND state = 'done'");
    assert_eq!(mails.len() as i64, asked, "one email for each request");
    assert!(mails.iter().all(|m| m["to"][0].as_str().unwrap().ends_with("@suppliers.example")), "mail only goes to the suppliers' order desks");
    let sent = world.count("SELECT count(*) FROM sepia.runs WHERE action = 'send_purchase_order' AND state = 'done'");

    // 8. The suppliers answer, the outbox reads their replies back, and the chaser records their dates.
    let python = python();
    let parts_of: Vec<&str> = python.split_whitespace().collect();
    let (program, prefix) = parts_of.split_first().unwrap();
    let answered = Command::new(program).args(prefix).arg(repo().join("samples/adventureworks/showcase/suppliers.py")).args(["--mail", &world.mail_control()]).output().unwrap();
    assert!(answered.status.success(), "the suppliers didn't answer: {}", String::from_utf8_lossy(&answered.stderr));
    let answered: Value = serde_json::from_slice(&answered.stdout).unwrap();
    assert_eq!(answered["asked"], asked, "{answered}");
    world.outbox();
    let replies = world.count("SELECT count(*) FROM sepia.mail_replies WHERE state = 'answered'");
    assert_eq!(replies, answered["answered"].as_i64().unwrap(), "every reply went on the request it answers");
    rounds(&mut e);
    approve_all(&mut e, &marta);
    rounds(&mut e);
    let recorded = world.count("SELECT count(*) FROM sepia.runs WHERE action = 'record_supplier_date' AND state = 'done'");
    assert_eq!(recorded, answered["with_a_date"].as_i64().unwrap(), "each date a supplier gave is recorded");
    world.sync();

    // 9. After, at each reader's clearance, as the answer key has it from the source.
    let mine = e.call(&marta, "value", &json!({}));
    let worked = ids(&chaser(&mine)["worked"]);
    let after = answer_key(&mut erp, 9, &[("chased", array(&worked))]);
    for (reader, lead) in [(&marta, true), (&ben, false)] {
        let value = e.call(reader, "value", &json!({}));
        assert_eq!(value["measures"][0]["measure"], "OrderLine.dated_share", "{value}");
        let agent = chaser(&value);
        for part in ["worked", "held_out"] {
            let figure = &agent[part];
            assert_eq!(figure["more"], false, "{figure}");
            let key = answer_key(&mut erp, 10, &[("chased", array(&ids(figure)))]);
            assert_eq!(key.len() as i64, figure["count"].as_i64().unwrap(), "{}'s {part}: {figure}", reader.id);
            if !lead {
                assert!(key.iter().all(|r| r["supplier"] != 1652), "a line of a supplier on credit watch reached the buyer");
            }
            let dated = key.iter().filter(|r| !r["supplier_date"].is_null()).count() as f64;
            let want = if part == "worked" { 100.0 * dated / key.len() as f64 } else { 0.0 };
            let shown = number(&figure["value"]).unwrap_or_else(|| panic!("{}'s {part} has no value: {figure}", reader.id));
            assert!((shown - want).abs() < 0.01, "{}'s {part}: the key says {want}, Sepia {shown}", reader.id);
        }
        let line_flags = open(&mut e, reader, "OrderLine");
        let want_late = after.iter().filter(|r| r["late"] == true && sees(lead, r)).count() as i64;
        let want_risk = after.iter().filter(|r| r["at_risk"] == true && sees(lead, r)).count() as i64;
        assert_eq!(opened(&line_flags, "delivery_late"), want_late, "{}'s late lines after", reader.id);
        assert_eq!(opened(&line_flags, "threatens_production"), want_risk, "{}'s lines putting production at risk after, from {:?}", reader.id, before[&reader.id]);
        let parts = open(&mut e, reader, "Part");
        assert_eq!(opened(&parts, "below_reorder_point"), to_order.iter().filter(|r| r["supplier"].is_null()).count() as i64, "{}'s parts left to order", reader.id);
    }

    // Each order went to the supplier answers.sql picks, for what was short, alone only within the limit.
    let drafts = world
        .client()
        .query(
            "SELECT lp.to_id, ls.to_id, o.draft_quantity::bigint, o.sent_at IS NOT NULL FROM objects.\"PurchaseOrder\" o
             JOIN sepia.links lp ON lp.from_type = 'PurchaseOrder' AND lp.link = 'part' AND lp.from_id = o._id
             JOIN sepia.links ls ON ls.from_type = 'PurchaseOrder' AND ls.link = 'supplier' AND ls.from_id = o._id",
            &[],
        )
        .unwrap();
    let orderable: Vec<&Value> = to_order.iter().filter(|r| !r["supplier"].is_null()).collect();
    assert_eq!(drafts.len(), orderable.len(), "an order for each part an active supplier can deliver");
    assert_eq!(sent, drafts.len() as i64, "every draft was sent");
    for row in &drafts {
        let (part, supplier, quantity, went): (String, String, i64, bool) = (row.get(0), row.get(1), row.get(2), row.get(3));
        let (part, supplier) = (part.trim_start_matches("erp:").to_string(), supplier.trim_start_matches("erp:").to_string());
        let want = orderable.iter().find(|r| r["part"].to_string() == part).unwrap_or_else(|| panic!("part {part} wasn't to order"));
        assert_eq!((supplier, quantity, went), (want["supplier"].to_string(), want["quantity"].as_i64().unwrap(), true), "{want}");
    }
    let drafted_alone = world.count("SELECT count(*) FROM sepia.runs WHERE action = 'draft_purchase_order' AND approvals_needed = 0 AND state = 'done'");
    assert_eq!(drafted_alone, orderable.iter().filter(|r| r["alone"] == true).count() as i64, "only orders within 2,000 USD went without a person");
}
