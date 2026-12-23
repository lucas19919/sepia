//! What per-record security costs: the `_level` comparison, withholding through links, and working levels
//! out on a sync, on generated data in a throwaway database. Needs `docker compose up` in `deploy/`.
//!
//!     cargo run --release -p sepia-engine --example raise_benchmark -- [lines]
//!
//! There's one supplier per 100 lines and one order per 10. 1% of suppliers are raised, and their orders
//! and lines follow.

use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Inputs, compile_full};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const ADMIN: &str = "host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=sepia";

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: []
object_types:
  Supplier:
    meaning: "A firm we buy from."
    title: name
    key_properties: [name]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      code: { type: string, search: exact, required: true, meaning: "Its code." }
      on_watch: { type: boolean, required: true, meaning: "It's on the watch list." }
    functions:
      order_count: { returns: integer, expression: "count(orders)", meaning: "How many orders." }
    security:
      read: { level: internal }
      raise:
        - when: "on_watch"
          to: confidential
  Order:
    meaning: "An order."
    title: number
    key_properties: [status]
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      status: { type: string, required: true, meaning: "Where it stands." }
    links:
      supplier: { to: Supplier, cardinality: one, inverse: orders, required: true, meaning: "Who it's with." }
    functions:
      line_count: { returns: integer, expression: "count(lines)", meaning: "How many lines." }
      open_qty: { returns: integer, expression: "sum(lines.filter(l, l.open).map(l, l.qty))", meaning: "How much is open." }
    security:
      read: { level: internal }
      raise:
        - from: supplier
  Line:
    meaning: "One line of an order."
    title: label
    key_properties: [qty, open]
    properties:
      label: { type: string, required: true, meaning: "Its label." }
      qty: { type: integer, required: true, meaning: "How many." }
      open: { type: boolean, required: true, meaning: "It's open." }
    links:
      order: { to: Order, cardinality: one, inverse: lines, required: true, meaning: "The order." }
    functions:
      supplier_name: { returns: string, expression: "order.supplier.name", meaning: "Who it's bought from." }
      total_open: { over: set, returns: integer, expression: "count(records.filter(l, l.open))", meaning: "How many are open." }
      not_watched: { over: set, returns: integer, expression: "count(records.filter(l, l.order.supplier.on_watch == false))", meaning: "How many aren't with a watched supplier." }
    security:
      read: { level: internal }
      raise:
        - from: order
"#;

fn median(mut runs: Vec<Duration>) -> Duration {
    runs.sort();
    runs[runs.len() / 2]
}

fn show(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms >= 1000.0 { format!("{:.2} s", ms / 1000.0) } else if ms >= 10.0 { format!("{ms:.0} ms") } else { format!("{ms:.1} ms") }
}

fn timed(repeats: usize, mut f: impl FnMut()) -> Duration {
    median((0..repeats).map(|_| {
        let started = Instant::now();
        f();
        started.elapsed()
    }).collect())
}

fn sql_time(client: &mut Client, sql: &str) -> Duration {
    timed(5, || {
        client.query(sql, &[]).unwrap();
    })
}

fn main() {
    let lines: i64 = std::env::args().nth(1).map(|a| a.parse().expect("a number of lines")).unwrap_or(1_000_000);
    let (orders, suppliers) = (lines / 10, lines / 100);
    let name = format!("{}_{}", std::env::var("SEPIA_BENCH_PREFIX").unwrap_or_else(|_| "sepia_bench".to_string()), std::process::id());
    let mut admin = Client::connect(ADMIN, NoTls).expect("the store isn't running: docker compose up in deploy/");
    admin.batch_execute(&format!("CREATE DATABASE {name}")).unwrap();
    let dsn = format!("host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname={name}");
    let result = std::panic::catch_unwind(|| run(&dsn, lines, orders, suppliers));
    let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"));
    let _ = admin.batch_execute("DROP ROLE IF EXISTS sepia_bench_reader");
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

fn run(dsn: &str, lines: i64, orders: i64, suppliers: i64) {
    let compiled = compile_full(&Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() })
        .unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let ont = &compiled.ontology;
    let mut client = Client::connect(dsn, NoTls).unwrap();
    let started = Instant::now();
    {
        let mut txn = client.transaction().unwrap();
        sepia_schema::ensure_schema(&mut txn, ont).unwrap();
        txn.batch_execute(&format!(
            r#"
            INSERT INTO sepia.model_versions (version, language, model) VALUES ('{v}', '0.1', '{{}}');
            INSERT INTO sepia.syncs (version) VALUES ('{v}');
            INSERT INTO objects."Supplier" (_id, _first_sync, _last_change, name, code, on_watch)
                SELECT 's' || i, 1, 1, 'Supplier ' || i, 'S-' || i, i % 100 = 0 FROM generate_series(1, {suppliers}) i;
            INSERT INTO objects."Order" (_id, _first_sync, _last_change, number, status)
                SELECT 'o' || i, 1, 1, 'O-' || i, CASE WHEN i % 5 = 0 THEN 'open' ELSE 'done' END FROM generate_series(1, {orders}) i;
            INSERT INTO objects."Line" (_id, _first_sync, _last_change, label, qty, open)
                SELECT 'l' || i, 1, 1, 'L-' || i, i % 1000, i % 7 = 0 FROM generate_series(1, {lines}) i;
            INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id)
                SELECT 'Order', 'supplier', 'o' || i, 'Supplier', 's' || (i % {suppliers} + 1) FROM generate_series(1, {orders}) i;
            INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id)
                SELECT 'Line', 'order', 'l' || i, 'Order', 'o' || (i % {orders} + 1) FROM generate_series(1, {lines}) i;
            "#,
            v = compiled.version,
        ))
        .unwrap();
        txn.commit().unwrap();
    }
    client.batch_execute("VACUUM ANALYZE").unwrap();
    println!("Loaded {lines} lines, {orders} orders and {suppliers} suppliers in {}.\n", show(started.elapsed()));

    // Working levels out.
    println!("## Working levels out on a sync\n");
    println!("| Case | Records changed | Only what changed | Every record |\n|---|---|---|---|");
    let started = Instant::now();
    let mut txn = client.transaction().unwrap();
    let changed = sepia_schema::apply_levels(&mut txn, ont, None).unwrap();
    txn.commit().unwrap();
    println!("| First time, 1% of suppliers raised | {changed} | | {} |", show(started.elapsed()));
    client.batch_execute("ANALYZE").unwrap();
    // Each case is a sync of its own: the change is written as a sync writes it, then levels are worked out for only
    // what it changed, and then for every record, which must find nothing left to change.
    let mut case = |client: &mut Client, label: &str, change: &str| {
        let sync: i64 = client.query_one(&format!("INSERT INTO sepia.syncs (version) VALUES ('{}') RETURNING id", compiled.version), &[]).unwrap().get(0);
        client.batch_execute(&change.replace("{sync}", &sync.to_string())).unwrap();
        let started = Instant::now();
        let mut txn = client.transaction().unwrap();
        let levels = sepia_schema::apply_levels_since(&mut txn, ont, sync).unwrap();
        txn.commit().unwrap();
        let only = started.elapsed();
        let started = Instant::now();
        let mut txn = client.transaction().unwrap();
        let left = sepia_schema::apply_levels(&mut txn, ont, None).unwrap();
        txn.commit().unwrap();
        assert_eq!(left, 0, "{label}: working out every record changed what working out the changes left");
        println!("| {label} | {} | {} | {} |", levels.changed, show(only), show(started.elapsed()));
    };
    case(&mut client, "Nothing new", "");
    case(&mut client, "One more supplier raised", "UPDATE objects.\"Supplier\" SET on_watch = true, _last_change = {sync} WHERE _id = 's1'");
    case(&mut client, "That supplier lowered again", "UPDATE objects.\"Supplier\" SET on_watch = false, _last_change = {sync} WHERE _id = 's1'");
    case(
        &mut client,
        "An order moved to a raised supplier",
        "UPDATE sepia.links SET to_id = 's100' WHERE from_type = 'Order' AND link = 'supplier' AND from_id = 'o1';
         INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source) VALUES
             ({sync}, 'Order', 'o1', 'link:supplier', '\"s2\"', NULL, 'erp'), ({sync}, 'Order', 'o1', 'link:supplier', NULL, '\"s100\"', 'erp');",
    );
    client.batch_execute("VACUUM ANALYZE").unwrap();
    let raised: i64 = client.query_one("SELECT count(*) FROM objects.\"Line\" WHERE _level > 1", &[]).unwrap().get(0);
    println!("\n{raised} of {lines} lines are raised.\n");

    // The comparison itself, against Postgres row-level security.
    println!("## The comparison itself, in plain SQL\n");
    client
        .batch_execute(
            "DROP ROLE IF EXISTS sepia_bench_reader; CREATE ROLE sepia_bench_reader;
             GRANT USAGE ON SCHEMA objects, sepia TO sepia_bench_reader;
             GRANT SELECT ON ALL TABLES IN SCHEMA objects, sepia TO sepia_bench_reader;",
        )
        .unwrap();
    let cases = [
        ("Count every line", "SELECT count(*) FROM objects.\"Line\" x WHERE TRUE".to_string()),
        ("Count a tenth of the lines", "SELECT count(*) FROM objects.\"Line\" x WHERE x.qty < 100".to_string()),
        ("Look one line up", "SELECT * FROM objects.\"Line\" x WHERE x._id = 'l500000'".to_string()),
        (
            "Join a thousand lines to their orders",
            "SELECT count(*) FROM (SELECT * FROM objects.\"Line\" x WHERE x.qty = 7 LIMIT 1000) x
             JOIN sepia.links l ON l.from_type = 'Line' AND l.link = 'order' AND l.from_id = x._id
             JOIN objects.\"Order\" o ON o._id = l.to_id"
                .to_string(),
        ),
    ];
    let mut rows = Vec::new();
    for (label, sql) in &cases {
        let plain = sql_time(&mut client, sql);
        let guarded = sql_time(&mut client, &guarded_sql(sql));
        rows.push((*label, plain, guarded));
    }
    for t in ["Supplier", "Order", "Line"] {
        client
            .batch_execute(&format!(
                "ALTER TABLE objects.\"{t}\" ENABLE ROW LEVEL SECURITY;
                 CREATE POLICY guard ON objects.\"{t}\" USING (_level <= current_setting('sepia.level')::int);"
            ))
            .unwrap();
    }
    client.batch_execute("SET sepia.level = '1'; SET ROLE sepia_bench_reader;").unwrap();
    println!("| Query | No guard | `_level <= n` in the query | Row-level security |\n|---|---|---|---|");
    for (i, (label, sql)) in cases.iter().enumerate() {
        let policy = sql_time(&mut client, sql);
        println!("| {label} | {} | {} | {} |", show(rows[i].1), show(rows[i].2), show(policy));
    }
    client.batch_execute("RESET ROLE; RESET sepia.level;").unwrap();
    for t in ["Supplier", "Order", "Line"] {
        client.batch_execute(&format!("DROP POLICY guard ON objects.\"{t}\"; ALTER TABLE objects.\"{t}\" DISABLE ROW LEVEL SECURITY;")).unwrap();
    }

    // Through the whole engine.
    println!("\n## Through the engine, one call\n");
    let mut engine = Engine::open(&compiled, dsn).unwrap();
    let make = |engine: &mut Engine<'_>, id: &str, level: &str| -> Actor {
        let token = actors::add(&mut Client::connect(dsn, NoTls).unwrap(), ont, id, "agent", level, &[], None).unwrap();
        engine.authenticate(&token).unwrap()
    };
    let (buyer, controller) = (make(&mut engine, "buyer", "internal"), make(&mut engine, "controller", "confidential"));
    let calls: Vec<(&str, &str, Value, usize)> = vec![
        ("Open one line", "open", json!({ "object": "Line/l5" }), 9),
        ("Open one order, with its links", "open", json!({ "object": "Order/o5" }), 9),
        ("50 lines, plain fields", "query", json!({ "type": "Line" }), 9),
        ("50 lines, filtered on a property", "query", json!({ "type": "Line", "filter": "qty == 7" }), 5),
        ("50 lines, sorted", "query", json!({ "type": "Line", "sort": "qty", "descending": true }), 5),
        ("50 lines, a value two links away", "query", json!({ "type": "Line", "fields": ["supplier_name"] }), 5),
        ("50 orders, counting a many link", "query", json!({ "type": "Order", "fields": ["line_count"] }), 5),
        ("50 suppliers, counting a many link", "query", json!({ "type": "Supplier", "fields": ["order_count"] }), 5),
        ("One function over a many link", "compute", json!({ "object": "Order/o5", "function": "open_qty" }), 9),
        ("Search by title", "search", json!({ "query": "Supplier 42", "type": "Supplier" }), 5),
        ("Metric over every line", "metric", json!({ "name": "Line.total_open" }), 3),
        ("Metric following two links per line", "metric", json!({ "name": "Line.not_watched" }), 1),
        ("Metric on a thousand lines, grouped by supplier", "metric", json!({ "name": "Line.total_open", "filter": "qty == 7", "group_by": "order.supplier" }), 3),
        ("Metric on every line, grouped by supplier", "metric", json!({ "name": "Line.total_open", "group_by": "order.supplier" }), 1),
    ];
    println!("| Call | Below the raised records | Above them, so no withholding checks |\n|---|---|---|");
    for (label, tool, args, repeats) in &calls {
        let mut timing = |actor: &Actor| {
            let mut too_slow = false;
            let time = timed(*repeats, || {
                let reply = engine.call(actor, tool, args);
                too_slow = reply["error"] == "too_slow";
                assert!(too_slow || reply.get("error").is_none(), "{label}: {reply}");
            });
            if too_slow { "over the 30 s limit".to_string() } else { show(time) }
        };
        let below = timing(&buyer);
        let above = timing(&controller);
        println!("| {label} | {below} | {above} |");
    }

    let check = timed(9, || {
        let mut c = Client::connect(dsn, NoTls).unwrap();
        for t in ["Supplier", "Order", "Line"] {
            c.query_one(&format!("SELECT EXISTS (SELECT 1 FROM objects.\"{t}\" WHERE _level > 1)"), &[]).unwrap();
        }
    });
    println!("\nFor scale, connecting and asking all three tables whether they hold anything hidden takes {}.", show(check));
}

/// Adds the guard the engine adds to the rows a query scans.
fn guarded_sql(sql: &str) -> String {
    if sql.contains("WHERE TRUE") {
        sql.replace("WHERE TRUE", "WHERE x._level <= 1")
    } else {
        sql.replace("x WHERE ", "x WHERE x._level <= 1 AND ").replace(" ON o._id = l.to_id", " ON o._id = l.to_id AND o._level <= 1")
    }
}
