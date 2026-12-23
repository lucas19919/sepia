//! The read tools on the real AdventureWorks data, at every clearance, checked against SQL written by
//! hand. It needs a store synced with the sample model, and works on a throwaway copy of it:
//! `cargo test -p sepia-engine --test all real:: -- --ignored`.

use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

static NEXT: AtomicUsize = AtomicUsize::new(0);

const ADMIN: &str = "host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=postgres";

struct Copy {
    name: String,
    dsn: String,
}

impl Copy {
    fn new() -> Self {
        let name = format!("sepia_real_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst));
        let mut admin = Client::connect(ADMIN, NoTls).expect("the store isn't running: docker compose up in deploy/");
        admin.batch_execute(&format!("CREATE DATABASE {name} TEMPLATE sepia")).expect("nothing else may be connected to the store while it's copied");
        let dsn = format!("host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname={name}");
        // A store synced moments ago may not have its statistics yet, and without them the hand-written checks can take
        // a plan that runs for an hour.
        Client::connect(&dsn, NoTls).and_then(|mut copy| copy.batch_execute("ANALYZE")).expect("the copy can't be analysed");
        Self { dsn, name }
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        if let Ok(mut admin) = Client::connect(ADMIN, NoTls) {
            let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.name));
        }
    }
}

fn sample() -> Compiled {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/adventureworks");
    compile_full(&read_dir(&dir).unwrap()).unwrap_or_else(|o| panic!("{:#?}", o.errors))
}

fn actor(engine: &mut Engine<'_>, client: &mut Client, compiled: &Compiled, id: &str, level: &str, compartments: &[&str], limit: Option<&str>) -> Actor {
    let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
    let token = actors::add(client, &compiled.ontology, id, "agent", level, &compartments, limit).unwrap();
    engine.authenticate(&token).unwrap()
}

fn cast() -> Vec<(&'static str, usize, Vec<&'static str>, Option<&'static str>)> {
    vec![
        ("viewer", 0, vec![], None),
        ("planner", 1, vec![], None),
        ("buyer", 1, vec!["procurement"], None),
        ("controller", 2, vec!["procurement", "finance"], None),
        ("capped", 1, vec!["procurement", "finance"], Some("internal")),
    ]
}

#[test]
#[ignore = "needs a store synced with the sample model"]
fn each_clearance_on_the_real_data() {
    let copy = Copy::new();
    let compiled = sample();
    let mut engine = Engine::open(&compiled, &copy.dsn).unwrap();
    let mut client = Client::connect(&copy.dsn, NoTls).unwrap();
    client.batch_execute("SET TIME ZONE 'UTC'").unwrap();
    let levels = compiled.ontology.levels.clone();
    for (id, level, compartments, limit) in cast() {
        let name = if limit.is_some() { "confidential" } else { levels[level].as_str() };
        let a = actor(&mut engine, &mut client, &compiled, id, name, &compartments, limit);
        assert_eq!(a.clearance.level, level);
        for (ty, t) in &compiled.ontology.object_types {
            let readable = t.security.read.compartments.iter().all(|c| compartments.contains(&c.as_str())) && levels.iter().position(|l| *l == t.security.read.level).unwrap() <= level;
            let seen = engine.call(&a, "query", &json!({ "type": ty, "limit": 1, "fields": t.key_properties }));
            if !readable {
                assert_eq!(seen["error"], "unknown_type", "{id} shouldn't find {ty}: {seen}");
                continue;
            }
            let want: i64 = client.query_one(&format!("SELECT count(*) FROM objects.\"{ty}\" WHERE _level <= {level}"), &[]).unwrap().get(0);
            assert_eq!(seen["total"], want, "{id} counting {ty}: {seen}");

            // Every function on the type runs for this clearance on a record it can see.
            let object = seen["records"][0]["object"].as_str().unwrap().to_string();
            let opened = engine.call(&a, "open", &json!({ "object": object }));
            assert!(opened.get("error").is_none(), "{id} opening {object}: {opened}");
            for (name, f) in &t.functions {
                let started = Instant::now();
                if f.over == "set" {
                    let result = engine.call(&a, "metric", &json!({ "name": format!("{ty}.{name}") }));
                    assert!(result.get("error").is_none(), "{id} {ty}.{name}: {result}");
                    println!("{id:10} {ty}.{name} = {} in {:?}", result["value"], started.elapsed());
                } else {
                    let result = engine.call(&a, "compute", &json!({ "object": object, "function": name }));
                    assert!(result.get("error").is_none(), "{id} {ty}.{name}: {result}");
                    println!("{id:10} {object}.{name} = {} in {:?}", result["value"], started.elapsed());
                }
            }
        }
    }

    // What the hidden records are, by hand.
    let confidential_suppliers: i64 = client.query_one("SELECT count(*) FROM objects.\"Supplier\" WHERE credit_rating = 5", &[]).unwrap().get(0);
    assert!(confidential_suppliers > 0);
    let raised_orders: i64 = client
        .query_one(
            "SELECT count(*) FROM objects.\"PurchaseOrder\" o JOIN sepia.links l ON l.from_type = 'PurchaseOrder' AND l.link = 'supplier' AND l.from_id = o._id
             JOIN objects.\"Supplier\" s ON s._id = l.to_id WHERE s.credit_rating = 5",
            &[],
        )
        .unwrap()
        .get(0);
    assert!(raised_orders > 0, "the sample should have raised orders");
    println!("raised suppliers: {confidential_suppliers}, raised orders: {raised_orders}");
}

/// The sample's real actions, with values worked out on the real data and checked against SQL written by hand.
#[test]
#[ignore = "needs a store synced with the sample model"]
fn actions_on_the_real_data() {
    let copy = Copy::new();
    let compiled = sample();
    let mut e = Engine::open(&compiled, &copy.dsn).unwrap();
    let mut client = Client::connect(&copy.dsn, NoTls).unwrap();
    client.batch_execute("SET TIME ZONE 'UTC'").unwrap();
    let buyer = actor(&mut e, &mut client, &compiled, "buyer", "internal", &["procurement"], None);
    let controller = actor(&mut e, &mut client, &compiled, "controller", "confidential", &["procurement", "finance"], None);
    let person = |e: &mut Engine<'_>, client: &mut Client, id: &str| {
        let token = actors::add(client, &compiled.ontology, id, "person", "confidential", &["procurement".to_string(), "finance".to_string()], None).unwrap();
        e.authenticate(&token).unwrap()
    };
    let rae = person(&mut e, &mut client, "rae");

    // The flags a sync left are there, and only what this clearance may see.
    let started = Instant::now();
    let checker = sepia_ontology::check::Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    checker.run();
    let again = sepia_actions::flags::refresh(&mut client, &compiled, &checker, None).unwrap();
    println!("checking every flag took {:.1} s: {again}", started.elapsed().as_secs_f64());
    assert_eq!(again["not_checked"], Value::Null, "{again}");
    let late = e.call(&buyer, "flags", &json!({ "type": "OrderLine", "severity": "medium", "limit": 100 }));
    let listed = late["flags"].as_array().unwrap();
    assert!(!listed.is_empty(), "{late}");
    let raised: i64 = client
        .query_one("SELECT count(*) FROM sepia.flags f JOIN objects.\"OrderLine\" l ON l._id = f.object_id WHERE f.closed_at IS NULL AND f.rule = 'delivery_late' AND l._level > 1", &[])
        .unwrap()
        .get(0);
    let seen: Vec<String> = listed.iter().map(|f| f["object"].as_str().unwrap().to_string()).collect();
    for object in &seen {
        let id = object.trim_start_matches("OrderLine/");
        let level: i32 = client.query_one("SELECT _level FROM objects.\"OrderLine\" WHERE _id = $1", &[&id]).unwrap().get(0);
        assert_eq!(level, 1, "the buyer was shown {object}");
    }
    println!("{} late lines shown to the buyer, and {raised} raised ones held back", seen.len());

    // Asking for a date goes straight to the outbox as an email to the supplier's order desk, with the real values,
    // worked out on the full data.
    let object = seen[0].clone();
    let id = object.trim_start_matches("OrderLine/").to_string();
    let prepared = e.call(&buyer, "prepare_action", &json!({ "object": object, "action": "ask_supplier_for_date" }));
    assert_eq!(prepared["allowed_now"], true, "{prepared}");
    assert_eq!(prepared["eyes"], 0);
    let pending = e.call(&buyer, "run_action", &json!({ "object": object, "action": "ask_supplier_for_date", "reason": "It's late.", "key": "ask" }));
    assert_eq!(pending["state"], "pending", "{pending}");
    let sent: Value = client.query_one("SELECT params FROM sepia.outbox", &[]).unwrap().get(0);
    let wanted = client
        .query_one(
            "SELECT s.contact_email, o.order_number, p.product_number, GREATEST(0, l.order_qty - l.received_qty + l.rejected_qty)::float8, l.due_date::text
             FROM objects.\"OrderLine\" l
             JOIN sepia.links lo ON lo.from_type = 'OrderLine' AND lo.link = 'order' AND lo.from_id = l._id
             JOIN objects.\"PurchaseOrder\" o ON o._id = lo.to_id
             JOIN sepia.links ls ON ls.from_type = 'PurchaseOrder' AND ls.link = 'supplier' AND ls.from_id = o._id
             JOIN objects.\"Supplier\" s ON s._id = ls.to_id
             JOIN sepia.links lp ON lp.from_type = 'OrderLine' AND lp.link = 'part' AND lp.from_id = l._id
             JOIN objects.\"Part\" p ON p._id = lp.to_id
             WHERE l._id = $1",
            &[&id],
        )
        .unwrap();
    assert_eq!(sent["to"], wanted.get::<_, String>(0));
    assert!(sent["to"].as_str().unwrap().ends_with("@suppliers.example"), "{sent}");
    assert_eq!(sent["order_number"], wanted.get::<_, String>(1));
    assert_eq!(sent["part_number"], wanted.get::<_, String>(2));
    assert_eq!(sent["open_quantity"].as_f64().unwrap(), wanted.get::<_, f64>(3));
    assert_eq!(sent["due_date"], wanted.get::<_, String>(4));

    // Recording the date a supplier gave changes what the model believes, and can be taken back.
    let day = "2030-06-15";
    let waiting = e.call(&buyer, "run_action", &json!({ "object": object, "action": "record_supplier_date", "params": { "new_date": day }, "reason": "They told us.", "key": "date" }));
    assert_eq!(waiting["state"], "waiting", "{waiting}");
    assert_eq!(e.call(&rae, "decide", &json!({ "id": waiting["run"], "decision": "decline" }))["state"], "declined");
    let done = e.call(&controller, "run_action", &json!({ "object": object, "action": "record_supplier_date", "params": { "new_date": day }, "reason": "They told us.", "key": "date2" }));
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(e.call(&buyer, "compute", &json!({ "object": object, "function": "expected_arrival" }))["value"], day);
    let undone = e.call(&controller, "undo", &json!({ "id": done["run"], "reason": "Wrong line.", "key": "undo" }));
    assert_eq!(undone["state"], "done", "{undone}");
    let stored: Option<String> = client.query_one("SELECT supplier_date::text FROM objects.\"OrderLine\" WHERE _id = $1", &[&id]).unwrap().get(0);
    assert_eq!(stored, None);

    // Expediting needs a real shortage, which this sample's empty stock column can't show, so it gets stock.
    let refused = e.call(&controller, "run_action", &json!({ "object": object, "action": "request_expedite", "params": { "budget": { "amount": 1, "currency": "USD" } }, "reason": "Hurry.", "key": "too-soon" }));
    assert_eq!(refused["error"], "not_allowed", "{refused}");
    client.batch_execute("UPDATE objects.\"Part\" SET stock_on_hand = 0").unwrap();
    let at_risk = e.call(&controller, "query", &json!({ "type": "OrderLine", "filter": "production_at_risk", "fields": ["line_value"], "limit": 1 }));
    let risky = at_risk["records"][0].clone();
    assert!(risky["object"].is_string(), "the sample should have a line at risk: {at_risk}");
    let line = risky["object"].as_str().unwrap();
    let value = risky["fields"]["line_value"]["amount"].as_f64().unwrap();
    let currency = risky["fields"]["line_value"]["currency"].clone();
    // The limit is a tenth of the line's value.
    let over = e.call(&controller, "run_action", &json!({ "object": line, "action": "request_expedite", "params": { "budget": { "amount": value, "currency": currency } }, "reason": "Hurry.", "key": "over" }));
    assert_eq!(over["error"], "not_allowed", "{over}");
    let within = (value * 0.05 * 100.0).round() / 100.0;
    let proposed = e.call(&controller, "run_action", &json!({ "object": line, "action": "request_expedite", "params": { "budget": { "amount": within, "currency": currency } }, "reason": "Hurry.", "key": "within" }));
    assert_eq!(proposed["state"], "waiting", "{proposed}");
    let approved = e.call(&rae, "decide", &json!({ "id": proposed["run"], "decision": "approve" }));
    assert_eq!(approved["state"], "pending", "{approved}");
    let sent: Value = client.query_one("SELECT params FROM sepia.outbox WHERE run_id = $1", &[&approved["run"].as_i64().unwrap()]).unwrap().get(0);
    assert_eq!(sent["budget"]["amount"].as_f64().unwrap(), within);
    assert!(sent["needed_by"].is_string(), "{sent}");
    assert!(sent["supplier_account"].is_string(), "{sent}");

    // A line on a raised supplier is hidden from the buyer. The mail server is cleared to confidential, so a controller
    // can still ask that supplier's own order desk about it.
    let row = client
        .query_one("SELECT l._id FROM sepia.flags f JOIN objects.\"OrderLine\" l ON l._id = f.object_id WHERE f.closed_at IS NULL AND f.rule = 'delivery_late' AND l._level > 1 LIMIT 1", &[])
        .unwrap();
    let hidden = format!("OrderLine/{}", row.get::<_, String>(0));
    assert_eq!(e.call(&buyer, "run_action", &json!({ "object": hidden, "action": "ask_supplier_for_date", "reason": "?", "key": "hidden" }))["error"], "not_found");
    let raised = e.call(&controller, "run_action", &json!({ "object": hidden, "action": "ask_supplier_for_date", "reason": "?", "key": "raised" }));
    assert_eq!(raised["state"], "pending", "{raised}");
    let mailed: Value = client.query_one("SELECT params FROM sepia.outbox WHERE run_id = $1", &[&raised["run"].as_i64().unwrap()]).unwrap().get(0);
    assert!(mailed["to"].as_str().unwrap().ends_with("@suppliers.example"), "{mailed}");
}
