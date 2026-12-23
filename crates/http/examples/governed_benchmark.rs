//! How fast a governed view is, end to end: a SQL client asks `sepia-engine sql`, which reads the view through the
//! guard as a service account, loads it into the client's sandbox session, and runs the client's SQL there.
//!
//!     cargo run --release -p sepia-http --example governed_benchmark -- million [lines]
//!     cargo run --release -p sepia-http --example governed_benchmark -- store MODEL_DIR DSN
//!
//! `million` makes the raise benchmark's store, a million lines by default, in a throwaway database on the dev store,
//! and drops it after. `store` times every view of a store that's already synced, such as a copy of maritime's, with
//! a service account cleared for everything. Both drop the service accounts' sandboxes when they finish.

use postgres::{Client, NoTls};
use sepia_engine::live::Live;
use sepia_http::wire::{self, Sandboxes};
use sepia_engine::{Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

const ADMIN: &str = "host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=sepia";

/// The benchmark's own account, in its own throwaway store or the copy it's given.
const SECRET: &str = "governed-benchmark-secret-not-used-anywhere-else";
const ACCOUNT: &str = "bench_bi";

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
      total_open: { over: set, returns: integer, expression: "count(records.filter(l, l.open))", meaning: "How many are open." }
    security:
      read: { level: internal }
      raise:
        - from: order
"#;

fn show(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms >= 1000.0 { format!("{:.2} s", ms / 1000.0) } else { format!("{ms:.0} ms") }
}

fn median(repeats: usize, mut f: impl FnMut()) -> Duration {
    let mut runs: Vec<Duration> = (0..repeats)
        .map(|_| {
            let started = Instant::now();
            f();
            started.elapsed()
        })
        .collect();
    runs.sort();
    runs[runs.len() / 2]
}

/// Starts the SQL server on a free port, and signs in to it as the benchmark's account.
fn serve(compiled: Compiled, dsn: &str) -> Client {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (live, store) = (Arc::new(Live::new(None, compiled)), dsn.to_string());
    std::thread::spawn(move || {
        let _ = wire::serve(listener, live, store);
    });
    let started = Instant::now();
    let client = Client::connect(&format!("host=127.0.0.1 port={port} user={ACCOUNT} password={SECRET} dbname=sepia"), NoTls).unwrap();
    println!("Signing in, which makes the sandbox the first time: {}.\n", show(started.elapsed()));
    client
}

/// Every row of a query, counted as they come, the way an import reads a view.
fn fetch_all(client: &mut Client, sql: &str) -> usize {
    use postgres::fallible_iterator::FallibleIterator;
    client.query_raw(sql, std::iter::empty::<i32>()).unwrap().count().unwrap()
}

/// Times each view: a count, and reading every row.
fn time_views(client: &mut Client, views: &[String], repeats: usize) {
    println!("| View | Rows | `count(*)` | Every row |\n|---|---|---|---|");
    for view in views {
        let mut rows = 0;
        let counted = median(repeats, || {
            rows = client.query_one(&format!("SELECT count(*) FROM \"public\".\"{view}\""), &[]).unwrap().get::<_, i64>(0);
        });
        let all = median(repeats, || {
            fetch_all(client, &format!("SELECT * FROM \"public\".\"{view}\""));
        });
        println!("| {view} | {rows} | {} | {} |", show(counted), show(all));
    }
}

fn drop_sandbox(dsn: &str) {
    let sandbox = Sandboxes::new(dsn).unwrap().names(ACCOUNT);
    let server = dsn.replace(&format!("dbname={}", dsn.rsplit("dbname=").next().unwrap()), "dbname=postgres");
    if let Ok(mut admin) = Client::connect(&server, NoTls) {
        let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS \"{sandbox}\" WITH (FORCE)"));
        let _ = admin.batch_execute(&format!("DROP ROLE IF EXISTS \"{sandbox}\""));
    }
}

fn million(lines: i64) {
    let (orders, suppliers) = (lines / 10, lines / 100);
    let name = format!("pr45_million_{}", std::process::id());
    let mut admin = Client::connect(ADMIN, NoTls).expect("the store isn't running: docker compose up in deploy/");
    admin.batch_execute(&format!("CREATE DATABASE {name}")).unwrap();
    let dsn = format!("host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname={name}");
    let result = std::panic::catch_unwind(|| {
        let compiled = compile_full(&Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() }).unwrap_or_else(|o| panic!("{:#?}", o.errors));
        let mut client = Client::connect(&dsn, NoTls).unwrap();
        let mut txn = client.transaction().unwrap();
        sepia_schema::ensure_schema(&mut txn, &compiled.ontology).unwrap();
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
        sepia_schema::apply_levels(&mut txn, &compiled.ontology, None).unwrap();
        txn.commit().unwrap();
        client.batch_execute("VACUUM ANALYZE").unwrap();
        drop(Engine::open(&compiled, &dsn).unwrap());
        actors::add_service(&mut client, &compiled.ontology, ACCOUNT, "internal", &[], SECRET).unwrap();
        println!("## {lines} lines, {orders} orders and {suppliers} suppliers, read as a service account cleared for internal\n");
        let mut sql = serve(compile_full(&Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() }).unwrap(), &dsn);
        time_views(&mut sql, &["Supplier".into(), "Order".into(), "Line".into(), "Line_total_open".into()], 3);
        let folded = median(3, || {
            sql.query(r#"select "_"."open", count(1), sum("_"."qty") from "public"."Line" "_" group by "_"."open""#, &[]).unwrap();
        });
        println!("\nA grouping as Power BI folds it, over every line: {}.", show(folded));
        let audit: String = client.query_one("SELECT pg_size_pretty(sum(pg_column_size(t))::bigint) FROM sepia.audit t WHERE tool = 'view'", &[]).unwrap().get(0);
        println!("The audit log's view lines take {audit} in all.");
    });
    drop_sandbox(&dsn);
    let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"));
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

fn store(model_dir: &str, dsn: &str) {
    let compiled = sepia_engine::live::load(std::path::Path::new(model_dir)).unwrap();
    let mut client = Client::connect(dsn, NoTls).unwrap();
    drop(Engine::open(&compiled, dsn).unwrap());
    let top = compiled.ontology.levels.last().unwrap().clone();
    let compartments = compiled.ontology.compartments.clone();
    client.execute("DELETE FROM sepia.actors WHERE id = $1", &[&ACCOUNT]).ok();
    actors::add_service(&mut client, &compiled.ontology, ACCOUNT, &top, &compartments, SECRET).unwrap();
    let mut types: Vec<String> = compiled.ontology.object_types.keys().cloned().collect();
    types.sort();
    println!("## {model_dir}, read as a service account cleared for {top} and every compartment\n");
    let result = std::panic::catch_unwind(move || {
        let mut sql = serve(compiled, dsn);
        time_views(&mut sql, &types, 5);
    });
    drop_sandbox(dsn);
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("million") => million(args.get(1).map(|a| a.parse().expect("a number of lines")).unwrap_or(1_000_000)),
        Some("store") => store(args.get(1).expect("a model's folder"), args.get(2).expect("the store's connection string")),
        _ => eprintln!("usage: governed_benchmark million [lines] | governed_benchmark store MODEL_DIR DSN"),
    }
}
