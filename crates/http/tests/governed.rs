//! Governed views: a SQL client reads them as a service account, at its clearance, and each read is on the
//! record. The client here is the `postgres` crate, which uses both of Postgres's query protocols, against
//! `sepia-engine sql` on a port of its own, over a store written by hand, on the test store.
//!
//! Bolt is on the watch, so it's confidential. Order O5 is confidential by itself. O2 is internal, but its supplier is
//! Bolt, so a client cleared for internal sees O2 with its supplier withheld.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::live::Live;
use sepia_http::wire::{self, Sandboxes};
use sepia_engine::{Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential]
compartments: [finance]
object_types:
  Supplier:
    meaning: "A firm we buy from."
    title: name
    key_properties: [code]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      code: { type: string, search: exact, required: true, meaning: "Our code for it." }
      on_watch: { type: boolean, required: true, meaning: "It's on the watch list." }
      rating: { type: integer, meaning: "Our private rating of it." }
      since: { type: date, meaning: "When we started buying from it." }
    functions:
      order_count: { returns: integer, expression: "count(orders)", meaning: "How many orders it has." }
      watched: { over: set, returns: integer, expression: "count(records.filter(s, s.on_watch))", meaning: "How many of these are on the watch." }
    security:
      read: { level: internal }
      properties:
        rating: { level: confidential, compartments: [finance] }
      raise:
        - when: "on_watch"
          to: confidential
  Order:
    meaning: "An order placed with a supplier."
    title: number
    key_properties: [status]
    properties:
      number: { type: string, search: exact, required: true, meaning: "Its number." }
      status: { type: enum, values: [open, done], required: true, meaning: "Where it stands." }
      value: { type: money, meaning: "What it costs." }
    links:
      supplier: { to: Supplier, cardinality: one, inverse: orders, meaning: "Who it's with." }
    functions:
      supplier_name: { returns: string, expression: "supplier.name", meaning: "Who it's with, by name." }
      is_open: { returns: boolean, expression: "status == 'open'", meaning: "It's not finished." }
      open_count: { over: set, returns: integer, expression: "count(records.filter(o, o.is_open))", meaning: "How many of these are open." }
      total_value: { over: set, returns: money, expression: "sum(records.map(o, o.value))", meaning: "What these cost." }
    security:
      read: { level: internal }
      properties:
        value: { level: confidential, compartments: [finance] }
  Reading:
    meaning: "A meter reading."
    title: label
    key_properties: [label]
    properties:
      label: { type: string, required: true, meaning: "Its label." }
      amount: { type: decimal, meaning: "What it read." }
    security:
      read: { level: internal }
  Contract:
    meaning: "A contract with a supplier."
    title: reference
    key_properties: [reference]
    properties:
      reference: { type: string, required: true, meaning: "Its reference." }
    security:
      read: { level: confidential }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Supplier" (_id, _level, _first_sync, _last_change, name, code, on_watch, rating, since) VALUES
    ('S1', 1, 1, 1, 'Acme', 'A-1', false, 5, '2020-01-01'),
    ('S2', 2, 1, 1, 'Bolt', 'B-2', true, 1, '2021-02-03'),
    ('S3', 1, 1, 1, 'Cog', 'C-3', false, NULL, NULL);
INSERT INTO objects."Order" (_id, _level, _first_sync, _last_change, number, status, value__amount, value__currency) VALUES
    ('O1', 1, 1, 1, 'O1', 'open', 500, 'USD'),
    ('O2', 1, 1, 1, 'O2', 'open', 2000, 'USD'),
    ('O3', 1, 1, 1, 'O3', 'done', 300, 'USD'),
    ('O4', 1, 1, 1, 'O4', 'open', 100, 'USD'),
    ('O5', 2, 1, 1, 'O5', 'open', 9000, 'USD');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Order', 'supplier', 'O1', 'Supplier', 'S1'),
    ('Order', 'supplier', 'O2', 'Supplier', 'S2'),
    ('Order', 'supplier', 'O3', 'Supplier', 'S3'),
    ('Order', 'supplier', 'O4', 'Supplier', 'S1'),
    ('Order', 'supplier', 'O5', 'Supplier', 'S2');
INSERT INTO objects."Reading" (_id, _level, _first_sync, _last_change, label, amount)
    SELECT 'R' || lpad(g::text, 5, '0'), CASE WHEN g % 100 = 0 THEN 2 ELSE 1 END, 1, 1, 'reading ' || g, g * 1.5
    FROM generate_series(1, 1111) g;
INSERT INTO objects."Contract" (_id, _level, _first_sync, _last_change, reference) VALUES ('K1', 2, 1, 1, 'K-1');
"#;

/// Secrets for the test's own accounts, which exist only in its throwaway store.
const BI_SECRET: &str = "test-secret-for-the-bi-service-account-0001";
const FINANCE_SECRET: &str = "test-secret-for-the-finance-service-account-02";

fn compiled() -> Compiled {
    compile_full(&Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() }).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors))
}

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    port: u16,
    agent_token: String,
}

impl Fixture {
    fn new() -> Self {
        let compiled = compiled();
        let (name, dsn) = store::seeded("governed", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let mut client = Client::connect(&dsn, NoTls).unwrap();
        drop(Engine::open(&compiled, &dsn).unwrap());
        actors::add_service(&mut client, &compiled.ontology, "bi", "internal", &[], BI_SECRET).unwrap();
        actors::add_service(&mut client, &compiled.ontology, "finance_bi", "confidential", &["finance".to_string()], FINANCE_SECRET).unwrap();
        let agent_token = actors::add(&mut client, &compiled.ontology, "helper", "agent", "confidential", &["finance".to_string()], None).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (live, store) = (Arc::new(Live::new(None, self::compiled())), dsn.clone());
        std::thread::spawn(move || {
            let _ = wire::serve(listener, live, store);
        });
        Self { compiled, name, dsn, port, agent_token }
    }

    fn store(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn connect(&self, user: &str, secret: &str) -> Result<Client, postgres::Error> {
        Client::connect(&format!("host=127.0.0.1 port={} user={user} password='{secret}' dbname=sepia", self.port), NoTls)
    }

    fn bi(&self) -> Client {
        self.connect("bi", BI_SECRET).expect("bi signs in")
    }

    fn finance(&self) -> Client {
        self.connect("finance_bi", FINANCE_SECRET).expect("finance_bi signs in")
    }

    /// The audit lines for reads of views, newest last.
    fn view_reads(&self, actor: &str) -> Vec<postgres::Row> {
        self.store()
            .query("SELECT args, records, disclosed, through, level, outcome FROM sepia.audit WHERE actor_id = $1 AND tool = 'view' ORDER BY id", &[&actor])
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let mut admin = store::admin();
        let sandboxes = Sandboxes::new(&self.dsn).unwrap();
        // The fixture's accounts, and any a test made in External tools.
        let mut accounts: Vec<String> = ["bi", "finance_bi", "helper"].map(str::to_string).to_vec();
        if let Ok(mut store) = Client::connect(&self.dsn, NoTls) {
            accounts.extend(store.query("SELECT id FROM sepia.actors WHERE id LIKE 'bi\\_%'", &[]).map(|rows| rows.iter().map(|r| r.get::<_, String>(0)).collect::<Vec<_>>()).unwrap_or_default());
        }
        for account in &accounts {
            let sandbox = sandboxes.names(account);
            let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS \"{sandbox}\" WITH (FORCE)"));
            let _ = admin.batch_execute(&format!("DROP ROLE IF EXISTS \"{sandbox}\""));
        }
        store::drop(&self.name);
    }
}

fn ids(client: &mut Client, sql: &str) -> Vec<String> {
    client.query(sql, &[]).unwrap().iter().map(|r| r.get(0)).collect()
}

fn columns(client: &mut Client, view: &str) -> Vec<String> {
    client
        .query("SELECT column_name::text FROM information_schema.columns WHERE table_schema = 'public' AND table_name = $1 ORDER BY ordinal_position", &[&view])
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect()
}

fn views(client: &mut Client) -> Vec<String> {
    client.query("SELECT table_name::text FROM information_schema.views WHERE table_schema = 'public' ORDER BY 1", &[]).unwrap().iter().map(|r| r.get(0)).collect()
}

#[test]
fn a_sql_client_reads_a_governed_view_at_its_clearance() {
    let f = Fixture::new();
    let mut bi = f.bi();
    assert_eq!(ids(&mut bi, r#"SELECT id FROM "Supplier" ORDER BY id"#), ["S1", "S3"]);
    let row = bi.query_one(r#"SELECT name, code, on_watch, since::text, pg_typeof(since)::text, order_count FROM "Supplier" WHERE id = 'S1'"#, &[]).unwrap();
    assert_eq!(row.get::<_, String>(0), "Acme");
    assert_eq!(row.get::<_, String>(1), "A-1");
    assert!(!row.get::<_, bool>(2));
    assert_eq!(row.get::<_, String>(3), "2020-01-01");
    assert_eq!(row.get::<_, String>(4), "date", "a date is a date, not text");
    assert_eq!(row.get::<_, i64>(5), 2);
    let mut finance = f.finance();
    assert_eq!(ids(&mut finance, r#"SELECT id FROM "Supplier" ORDER BY id"#), ["S1", "S2", "S3"]);
    let value = finance.query_one(r#"SELECT value::text, value_currency FROM "Order" WHERE id = 'O5'"#, &[]).unwrap();
    assert_eq!((value.get::<_, String>(0), value.get::<_, String>(1)), ("9000".to_string(), "USD".to_string()));
}

#[test]
fn a_record_above_its_clearance_is_never_returned_or_counted() {
    let f = Fixture::new();
    let mut bi = f.bi();
    assert_eq!(ids(&mut bi, r#"SELECT id FROM "public"."Order" ORDER BY id"#), ["O1", "O2", "O3", "O4"]);
    assert_eq!(bi.query_one(r#"SELECT count(*) FROM "Order""#, &[]).unwrap().get::<_, i64>(0), 4);
    assert_eq!(bi.query_one(r#"SELECT count(*) FROM "Reading""#, &[]).unwrap().get::<_, i64>(0), 1100);
    // A metric's view counts only what the account may read.
    assert_eq!(bi.query_one(r#"SELECT value FROM "Order_open_count""#, &[]).unwrap().get::<_, i64>(0), 3);
    assert_eq!(bi.query_one(r#"SELECT value FROM "Supplier_watched""#, &[]).unwrap().get::<_, i64>(0), 0);
    let mut finance = f.finance();
    assert_eq!(finance.query_one(r#"SELECT value FROM "Order_open_count""#, &[]).unwrap().get::<_, i64>(0), 4);
    assert_eq!(finance.query_one(r#"SELECT value FROM "Supplier_watched""#, &[]).unwrap().get::<_, i64>(0), 1);
    // A type it can't read isn't a view at all.
    assert!(!views(&mut bi).contains(&"Contract".to_string()));
    assert!(bi.query(r#"SELECT * FROM "Contract""#, &[]).is_err());
    assert!(views(&mut finance).contains(&"Contract".to_string()));
}

#[test]
fn a_property_or_measure_it_cant_read_isnt_in_the_view() {
    let f = Fixture::new();
    let mut bi = f.bi();
    let supplier = columns(&mut bi, "Supplier");
    assert_eq!(supplier, ["id", "title", "name", "code", "on_watch", "since", "order_count", "withheld"]);
    let order = columns(&mut bi, "Order");
    assert_eq!(order, ["id", "title", "number", "status", "supplier", "supplier_name", "is_open", "withheld"]);
    assert!(bi.query(r#"SELECT rating FROM "Supplier""#, &[]).is_err());
    // A metric that reads what it can't read isn't a view.
    assert!(!views(&mut bi).contains(&"Order_total_value".to_string()));
    let mut finance = f.finance();
    assert!(columns(&mut finance, "Supplier").contains(&"rating".to_string()));
    assert!(columns(&mut finance, "Order").contains(&"value_currency".to_string()));
    let total = finance.query_one(r#"SELECT value::text, currency FROM "Order_total_value""#, &[]).unwrap();
    assert_eq!((total.get::<_, String>(0), total.get::<_, String>(1)), ("11900".to_string(), "USD".to_string()));
}

#[test]
fn a_value_withheld_in_one_row_is_null_and_named() {
    let f = Fixture::new();
    let mut bi = f.bi();
    let o2 = bi.query_one(r#"SELECT supplier, supplier_name, withheld FROM "Order" WHERE id = 'O2'"#, &[]).unwrap();
    assert_eq!(o2.get::<_, Option<String>>(0), None);
    assert_eq!(o2.get::<_, Option<String>>(1), None);
    assert_eq!(o2.get::<_, Vec<String>>(2), ["supplier", "supplier_name"]);
    let o1 = bi.query_one(r#"SELECT supplier, supplier_name, withheld FROM "Order" WHERE id = 'O1'"#, &[]).unwrap();
    assert_eq!(o1.get::<_, Option<String>>(0).as_deref(), Some("S1"));
    assert_eq!(o1.get::<_, Option<String>>(1).as_deref(), Some("Acme"));
    assert!(o1.get::<_, Vec<String>>(2).is_empty());
}

#[test]
fn every_read_is_on_the_record_as_the_service_account() {
    let f = Fixture::new();
    let mut bi = f.bi();
    bi.query(r#"SELECT id, number FROM "public"."Order""#, &[]).unwrap();
    let reads = f.view_reads("bi");
    assert_eq!(reads.len(), 1, "one query, one view, one read");
    let read = &reads[0];
    let args: serde_json::Value = read.get(0);
    assert_eq!(args["name"], "Order");
    let records: Vec<String> = read.get(1);
    for id in ["Order/O1", "Order/O2", "Order/O3", "Order/O4", "Supplier/S1", "Supplier/S3"] {
        assert!(records.contains(&id.to_string()), "{id} is listed: {records:?}");
    }
    assert!(!records.iter().any(|r| r.contains("O5") || r.contains("S2")), "nothing hidden is listed: {records:?}");
    let disclosed: serde_json::Value = read.get(2);
    assert_eq!(disclosed["view"], "Order");
    assert_eq!(disclosed["rows"], 4);
    assert_eq!(disclosed["ids_listed"], true);
    assert_eq!(disclosed["rows_with_withheld"], 1);
    assert_eq!(disclosed["columns"][0], "id");
    let expected: String = Sha256::digest(b"O1\nO2\nO3\nO4\n").iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(disclosed["ids_sha256"], expected.as_str());
    assert_eq!(read.get::<_, Option<String>>(3).as_deref(), Some("sql"));
    assert_eq!(read.get::<_, i32>(4), 1);
    // Signing in is on the record too.
    let signed_in: i64 = f.store().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'bi' AND tool = 'governed_views' AND outcome = 'ok'", &[]).unwrap().get(0);
    assert_eq!(signed_in, 1);
    // A second query reads again, and is on the record again.
    bi.query(r#"SELECT count(*) FROM "Order""#, &[]).unwrap();
    assert_eq!(f.view_reads("bi").len(), 2);
}

#[test]
fn a_big_view_keeps_its_count_and_hash_not_each_id() {
    let f = Fixture::new();
    let mut bi = f.bi();
    assert_eq!(bi.query_one(r#"SELECT count(*) FROM "Reading""#, &[]).unwrap().get::<_, i64>(0), 1100);
    let read = f.view_reads("bi").pop().unwrap();
    let records: Vec<String> = read.get(1);
    assert!(records.is_empty(), "over 1,000 rows, no id is listed");
    let disclosed: serde_json::Value = read.get(2);
    assert_eq!(disclosed["rows"], 1100);
    assert_eq!(disclosed["ids_listed"], false);
    let mut ids = String::new();
    for g in (1..=1111).filter(|g| g % 100 != 0) {
        ids.push_str(&format!("R{g:05}\n"));
    }
    let expected: String = Sha256::digest(ids.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(disclosed["ids_sha256"], expected.as_str());
}

#[test]
fn power_bis_folded_queries_get_their_rows() {
    let f = Fixture::new();
    let mut bi = f.bi();
    // As Power BI folds a filter and a grouping, naming the schema and an alias.
    let rows = bi.query(r#"select "_"."id", "_"."name" from "public"."Supplier" "_" where "_"."name" = 'Acme'"#, &[]).unwrap();
    assert_eq!(rows.len(), 1);
    let groups = bi
        .query(r#"select "rows"."supplier" as "supplier", count(1) as "c" from (select "_"."supplier" from "public"."Order" "_") "rows" group by "supplier" order by "supplier" nulls first"#, &[])
        .unwrap();
    let counted: Vec<(Option<String>, i64)> = groups.iter().map(|r| (r.get(0), r.get(1))).collect();
    assert_eq!(counted, [(None, 1), (Some("S1".to_string()), 2), (Some("S3".to_string()), 1)]);
    // A join between two views, and a parameter, through the extended protocol.
    let joined = bi
        .query(r#"SELECT o.id, s.name FROM "public"."Order" o JOIN "public"."Supplier" s ON s.id = o.supplier WHERE s.code = $1 ORDER BY o.id"#, &[&"A-1"])
        .unwrap();
    assert_eq!(joined.iter().map(|r| r.get::<_, String>(0)).collect::<Vec<_>>(), ["O1", "O4"]);
    // The simple protocol, with several statements at once.
    let answers = bi.simple_query(r#"SELECT count(*) FROM "Order"; SELECT count(*) FROM "Supplier""#).unwrap();
    let counts: Vec<String> = answers
        .iter()
        .filter_map(|m| match m {
            postgres::SimpleQueryMessage::Row(row) => row.get(0).map(str::to_string),
            _ => None,
        })
        .collect();
    assert_eq!(counts, ["4", "2"]);
    // A catalog query that only names a view doesn't read it.
    let before = f.view_reads("bi").len();
    bi.query("SELECT table_name::text FROM information_schema.tables WHERE table_name = 'Order'", &[]).unwrap();
    assert_eq!(f.view_reads("bi").len(), before);
}

#[test]
fn a_view_that_wasnt_read_first_fails_closed() {
    let f = Fixture::new();
    let mut bi = f.bi();
    // SQL that builds its query as it runs names no view, so nothing is read for it, and the view gives nothing.
    let built = bi.query(r#"SELECT query_to_xml('SELECT * FROM public."Sup' || 'plier"', true, true, '')"#, &[]);
    let error = built.expect_err("a view nobody read gives nothing");
    let words = error.as_db_error().map(|e| e.message().to_string()).unwrap_or_default();
    assert!(words.contains("wasn't read for this query"), "{words}");
    // The rows a query was given are gone by the next one.
    bi.query(r#"SELECT count(*) FROM "Supplier""#, &[]).unwrap();
    let leftover = bi.query("SELECT count(*) FROM pg_temp.sepia_rows_0", &[]);
    assert!(leftover.is_err(), "the last query's rows aren't kept for the next");
    // A transaction carries on after either.
    let mut txn = bi.transaction().unwrap();
    assert_eq!(txn.query_one(r#"SELECT count(*) FROM "Supplier""#, &[]).unwrap().get::<_, i64>(0), 2);
    assert_eq!(txn.query_one(r#"SELECT count(*) FROM "Order""#, &[]).unwrap().get::<_, i64>(0), 4);
    txn.commit().unwrap();
}

#[test]
fn the_clients_own_sql_cant_reach_the_store_or_another_sandbox() {
    let f = Fixture::new();
    let mut bi = f.bi();
    drop(f.finance());
    let sandboxes = Sandboxes::new(&f.dsn).unwrap();
    for sql in [
        r#"SELECT * FROM objects."Supplier""#,
        "SELECT * FROM sepia.audit",
        "SELECT * FROM sepia.actors",
        &format!("SELECT * FROM {}.objects.\"Supplier\"", f.name),
        "CREATE EXTENSION dblink",
        "CREATE EXTENSION postgres_fdw",
        "SELECT pg_read_file('PG_VERSION')",
        "COPY (SELECT 1) TO PROGRAM 'echo'",
        "CREATE TABLE public.mine (x integer)",
        "SET ROLE sepia",
        "ALTER ROLE CURRENT_USER SUPERUSER",
    ] {
        assert!(bi.batch_execute(sql).is_err(), "`{sql}` is refused");
    }
    let me: String = bi.query_one("SELECT current_user::text", &[]).unwrap().get(0);
    assert_eq!(me, sandboxes.names("bi"));
    let can: bool = bi.query_one("SELECT rolsuper OR rolcreaterole OR rolcreatedb FROM pg_roles WHERE rolname = current_user", &[]).unwrap().get(0);
    assert!(!can);
    for database in [f.name.clone(), sandboxes.names("finance_bi")] {
        let open: bool = bi.query_one("SELECT has_database_privilege(current_user, $1, 'CONNECT')", &[&database]).unwrap().get(0);
        assert!(!open, "the sandbox role can't connect to {database}");
    }
    // Another account's views aren't in this sandbox's catalog at all.
    let other_views: i64 = bi.query_one("SELECT count(*) FROM pg_class WHERE relname = 'Contract'", &[]).unwrap().get(0);
    assert_eq!(other_views, 0);
}

#[test]
fn connections_that_never_sign_in_dont_keep_one_that_does_out() {
    use std::io::Read;
    let f = Fixture::new();
    let connect = || std::net::TcpStream::connect(("127.0.0.1", f.port)).unwrap();
    // One address may have so many that haven't signed in, and is told so for one more.
    let held: Vec<_> = (0..32).map(|_| connect()).collect();
    let mut more = connect();
    more.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
    let mut said = Vec::new();
    let _ = more.read_to_end(&mut said);
    assert!(String::from_utf8_lossy(&said).contains("Too many SQL connections are open."), "{}", String::from_utf8_lossy(&said));
    // Once they're gone there's room, and those signed in don't count among them.
    drop(held);
    let started = std::time::Instant::now();
    loop {
        let mut one = connect();
        one.set_read_timeout(Some(std::time::Duration::from_millis(300))).unwrap();
        if matches!(one.read(&mut [0u8; 1]), Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)) {
            break;
        }
        assert!(started.elapsed().as_secs() < 10, "there's still no room");
    }
}

#[test]
fn a_client_sets_only_harmless_start_up_parameters() {
    let f = Fixture::new();
    // `options` is the usual way to set anything at start-up, and statement_timeout and standard_conforming_strings
    // are sent as their own parameters by a hand-made client. None of them reach the sandbox.
    let mut config: postgres::Config = format!("host=127.0.0.1 port={} user=bi password='{BI_SECRET}' dbname=sepia application_name=report", f.port).parse().unwrap();
    config.options("-c statement_timeout=0");
    let mut bi = config.connect(NoTls).expect("bi signs in");
    let setting = |client: &mut Client, name: &str| client.query_one(&format!("SHOW {name}"), &[]).unwrap().get::<_, String>(0);
    assert_eq!(setting(&mut bi, "statement_timeout"), "5min", "the role's timeout holds");
    assert_eq!(setting(&mut bi, "application_name"), "report", "a harmless one is passed on");

    let raw = |parameters: &[(&str, &str)]| {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", f.port)).unwrap();
        let mut body = 196608i32.to_be_bytes().to_vec();
        for (key, value) in [("user", "bi"), ("database", "sepia")].iter().chain(parameters) {
            body.extend(key.as_bytes());
            body.push(0);
            body.extend(value.as_bytes());
            body.push(0);
        }
        body.push(0);
        let mut startup = ((body.len() + 4) as i32).to_be_bytes().to_vec();
        startup.extend(body);
        stream.write_all(&startup).unwrap();
        stream
    };
    // Its own parameters are dropped too.
    let mut stream = raw(&[("statement_timeout", "0"), ("standard_conforming_strings", "off")]);
    let mut asked = [0u8; 9];
    stream.read_exact(&mut asked).unwrap();
    assert_eq!(asked[0], b'R');
    let mut password = BI_SECRET.as_bytes().to_vec();
    password.push(0);
    let mut message = vec![b'p'];
    message.extend(((password.len() + 4) as i32).to_be_bytes());
    message.extend(password);
    stream.write_all(&message).unwrap();
    let mut reply = Vec::new();
    let mut buf = [0u8; 4096];
    while !reply.windows(5).any(|w| w[0] == b'Z' && w[1..5] == 5i32.to_be_bytes()) {
        let n = stream.read(&mut buf).unwrap();
        assert!(n > 0, "the server hung up: {:?}", String::from_utf8_lossy(&reply));
        reply.extend(&buf[..n]);
    }
    let said = String::from_utf8_lossy(&reply);
    assert!(said.contains("standard_conforming_strings on"), "{said}");

    // Before signing in, a password message claiming to be huge is refused without reading it.
    let mut stream = raw(&[]);
    stream.read_exact(&mut asked).unwrap();
    let mut message = vec![b'p'];
    message.extend((512 * 1024 * 1024i32).to_be_bytes());
    stream.write_all(&message).unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
    let mut rest = Vec::new();
    let closed = stream.read_to_end(&mut rest);
    assert!(!closed.as_ref().is_err_and(|e| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)), "the server closes the connection rather than waiting for 512 MB: {closed:?}");
    // And the server still signs others in.
    assert_eq!(ids(&mut f.bi(), r#"SELECT id FROM "Supplier" ORDER BY id"#), ["S1", "S3"]);
}

#[test]
fn only_a_service_account_signs_in_with_its_own_secret() {
    let f = Fixture::new();
    assert!(f.connect("bi", "the-wrong-secret-for-this-account-000000").is_err());
    assert!(f.connect("finance_bi", BI_SECRET).is_err(), "a secret works only for its own account");
    assert!(f.connect("helper", &f.agent_token).is_err(), "an agent can't sign in over SQL");
    let refused: Vec<(String, String)> = f
        .store()
        .query("SELECT actor_id, args->>'user' FROM sepia.audit WHERE tool = 'governed_views' AND outcome = 'refused' ORDER BY id", &[])
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get::<_, Option<String>>(1).unwrap_or_default()))
        .collect();
    assert_eq!(refused, [("unknown".to_string(), "bi".to_string()), ("bi".to_string(), "finance_bi".to_string()), ("helper".to_string(), "helper".to_string())]);
    // Over HTTP or MCP, nobody can read a view, a service account included.
    let compiled = &f.compiled;
    let mut engine = Engine::open(compiled, &f.dsn).unwrap();
    let answer = engine.call_with_token(BI_SECRET, "view", &serde_json::json!({ "name": "Order" }));
    assert_eq!(answer["error"], "sql_only");
}

#[test]
fn a_disabled_account_reads_nothing_from_its_next_query() {
    let f = Fixture::new();
    let mut bi = f.bi();
    assert_eq!(bi.query_one(r#"SELECT count(*) FROM "Order""#, &[]).unwrap().get::<_, i64>(0), 4);
    f.store().execute("UPDATE sepia.actors SET disabled_at = now() WHERE id = 'bi'", &[]).unwrap();
    assert!(bi.query(r#"SELECT count(*) FROM "Order""#, &[]).is_err());
    let last = f.view_reads("bi").pop().map(|r| r.get::<_, String>(5));
    assert_eq!(last.as_deref(), Some("refused"));
}

// Build's External tools: a data manager makes a BI connection at a clearance, sees what it will see, and revokes
// it; the SQL server speaks TLS, and takes no plain connection it's told not to.

mod external_tools {
    use super::*;
    use sepia_engine::actors::Actor;
    use sepia_http::external;
    use sepia_http::wire::{Options, Plain, Tls};
    use serde_json::{Value, json};
    use std::path::PathBuf;

    /// A person at `level` with `compartments`, as the engine sees them.
    fn person(f: &Fixture, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut f.store(), &f.compiled.ontology, id, "person", level, &compartments, None).unwrap();
        Engine::open(&f.compiled, &f.dsn).unwrap().authenticate(&token).unwrap()
    }

    fn make(f: &Fixture, by: &Actor, body: Value) -> (u16, Value) {
        external::make(&mut Engine::open(&f.compiled, &f.dsn).unwrap(), by, &body)
    }

    #[test]
    fn a_connection_made_in_external_tools_reads_only_at_its_clearance_and_its_preview_says_so() {
        let f = Fixture::new();
        let dana = person(&f, "dana", "confidential", &["finance"]);
        let (status, made) = make(&f, &dana, json!({ "name": "Power BI, finance", "level": "internal", "compartments": [] }));
        assert_eq!(status, 200, "{made}");
        assert_eq!(made["username"], "bi_power_bi_finance");
        let password = made["password"].as_str().unwrap().to_string();
        // Only its hash is kept, and the audit line names it without the password.
        let stored: i64 = f.store().query_one("SELECT count(*) FROM sepia.actors WHERE token_hash = $1", &[&password]).unwrap().get(0);
        assert_eq!(stored, 0, "the password itself is never stored");
        let logged: Vec<String> = f.store().query("SELECT args::text FROM sepia.audit WHERE tool = 'service_account.make'", &[]).unwrap().iter().map(|r| r.get(0)).collect();
        assert_eq!(logged.len(), 1);
        assert!(logged[0].contains("bi_power_bi_finance") && !logged[0].contains(&password), "{logged:?}");

        // Over SQL it reads at internal: the confidential supplier isn't there, and nor is the rating column.
        let mut bi = f.connect("bi_power_bi_finance", &password).expect("the new connection signs in");
        assert_eq!(ids(&mut bi, r#"SELECT id FROM "Supplier" ORDER BY id"#), ["S1", "S3"]);
        let seen = columns(&mut bi, "Supplier");
        assert!(!seen.contains(&"rating".to_string()), "{seen:?}");
        // And each read is on the record as the connection.
        assert!(!f.view_reads("bi_power_bi_finance").is_empty());

        // The preview, read through the guard as the manager, says the same before it's made.
        let mut engine = Engine::open(&f.compiled, &f.dsn).unwrap();
        let preview = engine.call(&dana, "governed_preview", &json!({ "level": "internal", "compartments": [] }));
        let supplier = preview["types"].as_array().unwrap().iter().find(|t| t["type"] == "Supplier").cloned().unwrap_or_else(|| panic!("{preview}"));
        assert_eq!(supplier["columns"].as_u64().unwrap() as usize, seen.len(), "{preview}");
        assert!(supplier["withheld"].as_array().unwrap().iter().any(|c| c == "rating"), "{preview}");
        // Listed with its name and clearance, and when it was last used.
        let (_, listed) = external::read(&mut engine, &dana);
        let row = listed["accounts"].as_array().unwrap().iter().find(|a| a["id"] == "bi_power_bi_finance").cloned().unwrap_or_else(|| panic!("{listed}"));
        assert_eq!((row["name"].as_str(), row["level"].as_str(), row["made_by"].as_str()), (Some("Power BI, finance"), Some("internal"), Some("dana")));
        assert!(row["used_at"].is_string(), "{row}");
    }

    #[test]
    fn revoking_a_connection_stops_its_next_query() {
        let f = Fixture::new();
        let dana = person(&f, "dana", "confidential", &["finance"]);
        let (_, made) = make(&f, &dana, json!({ "name": "Metabase", "level": "internal" }));
        let mut bi = f.connect("bi_metabase", made["password"].as_str().unwrap()).unwrap();
        assert_eq!(bi.query_one(r#"SELECT count(*) FROM "Order""#, &[]).unwrap().get::<_, i64>(0), 4);
        let mut engine = Engine::open(&f.compiled, &f.dsn).unwrap();
        assert_eq!(external::revoke(&mut engine, &dana, "bi_metabase").0, 200);
        assert!(bi.query(r#"SELECT count(*) FROM "Order""#, &[]).is_err(), "the next query is refused");
        assert!(f.connect("bi_metabase", made["password"].as_str().unwrap()).is_err(), "and it can't sign in again");
        let (_, listed) = external::read(&mut engine, &dana);
        assert!(!listed.to_string().contains("bi_metabase"), "{listed}");
        assert_eq!(external::revoke(&mut engine, &dana, "bi_metabase").0, 404, "revoking twice finds nothing");
    }

    #[test]
    fn every_connection_says_whose_it_is_and_which_tool() {
        let f = Fixture::new();
        let dana = person(&f, "dana", "confidential", &["finance"]);
        let carl = person(&f, "carl", "internal", &[]);
        let (_, made) = make(&f, &dana, json!({ "name": "Power BI", "level": "internal", "tool": "power_bi", "person": "carl" }));
        assert_eq!((made["tool"].as_str(), made["person"].as_str()), (Some("power_bi"), Some("carl")), "{made}");
        // With no person named it's its maker's, and a tool or person that isn't one is refused before anything is made.
        make(&f, &dana, json!({ "name": "Metabase", "level": "internal", "tool": "metabase" }));
        for (key, bad) in [("tool", "abacus"), ("person", "nobody"), ("person", "bi_metabase")] {
            assert_eq!(make(&f, &dana, json!({ "name": "Wrong", "level": "internal", key: bad })).0, 400, "{key} {bad}");
        }
        let (token_id, token) = actors::make_ai_token(&mut f.store(), "carl", "Laptop").unwrap();
        actors::ai_token_client(&mut f.store(), &token, "cursor-vscode\n");
        let mut engine = Engine::open(&f.compiled, &f.dsn).unwrap();
        let (_, listed) = external::read(&mut engine, &dana);
        let whose = |id: &str| listed["accounts"].as_array().unwrap().iter().find(|a| a["id"] == id).map(|a| (a["tool"].clone(), a["person"].clone())).unwrap();
        assert_eq!(whose("bi_power_bi"), (json!("power_bi"), json!("carl")));
        assert_eq!(whose("bi_metabase"), (json!("metabase"), json!("dana")));
        assert!(!listed.to_string().contains("bi_wrong"));
        // Everyone's AI clients are there, by person and program, without the token.
        assert_eq!(listed["tokens"][0]["client"], "cursor-vscode", "{listed}");
        assert_eq!(listed["tokens"][0]["person"], "carl");
        assert!(!listed.to_string().contains(&token));

        // Giving one to someone else, and ending someone's AI client, are a data manager's.
        assert_eq!(external::change(&mut engine, &carl, "bi_metabase", &json!({ "person": "carl" })).0, 403);
        assert_eq!(external::revoke_token(&mut engine, &carl, token_id).0, 403);
        assert_eq!(external::change(&mut engine, &dana, "bi_metabase", &json!({ "person": "carl" })).0, 200);
        assert_eq!(external::change(&mut engine, &dana, "carl", &json!({ "person": "dana" })).0, 404, "a person isn't a connection");
        let (_, listed) = external::read(&mut engine, &dana);
        let metabase = listed["accounts"].as_array().unwrap().iter().find(|a| a["id"] == "bi_metabase").unwrap();
        assert_eq!((metabase["tool"].as_str(), metabase["person"].as_str(), metabase["made_by"].as_str()), (Some("metabase"), Some("carl"), Some("dana")));
        assert!(engine.authenticate(&token).is_ok());
        assert_eq!(external::revoke_token(&mut engine, &dana, token_id).0, 200);
        assert!(engine.authenticate(&token).is_err(), "its next call is refused");
    }

    #[test]
    fn only_a_data_manager_makes_previews_or_lists_connections() {
        let f = Fixture::new();
        let carl = person(&f, "carl", "internal", &[]);
        let (status, answer) = make(&f, &carl, json!({ "name": "Mine", "level": "public" }));
        assert_eq!((status, answer["error"].as_str()), (403, Some("not_a_manager")));
        let mut engine = Engine::open(&f.compiled, &f.dsn).unwrap();
        assert_eq!(engine.call(&carl, "governed_preview", &json!({ "level": "public" }))["error"], "not_a_manager");
        assert_eq!(external::read(&mut engine, &carl).0, 403);
        // Nor a service account, nor an agent, whatever their clearance.
        for token in [&f.agent_token, &BI_SECRET.to_string()] {
            let actor = engine.authenticate(token).unwrap();
            assert_eq!(engine.call(&actor, "governed_preview", &json!({ "level": "public" }))["error"], "not_a_manager");
        }
        let made: i64 = f.store().query_one("SELECT count(*) FROM sepia.actors WHERE id LIKE 'bi\\_%'", &[]).unwrap().get(0);
        assert_eq!(made, 0);
    }

    // The TLS checks talk Postgres's protocol by hand, since the `postgres` crate needs a TLS library this one hasn't.

    fn packet(tag: Option<u8>, body: &[u8]) -> Vec<u8> {
        let mut out = tag.map(|t| vec![t]).unwrap_or_default();
        out.extend_from_slice(&(body.len() as i32 + 4).to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn read_one(stream: &mut impl Read) -> (u8, Vec<u8>) {
        let mut head = [0u8; 5];
        stream.read_exact(&mut head).unwrap();
        let mut body = vec![0u8; i32::from_be_bytes(head[1..5].try_into().unwrap()) as usize - 4];
        stream.read_exact(&mut body).unwrap();
        (head[0], body)
    }

    /// What a client says first, once any TLS is agreed.
    fn startup(user: &str) -> Vec<u8> {
        let mut startup = 196608i32.to_be_bytes().to_vec();
        startup.extend_from_slice(format!("user\0{user}\0database\0sepia\0\0").as_bytes());
        packet(None, &startup)
    }

    /// Signs in as `user` and runs `sql`, giving back the first column of each row, or the server's error.
    fn sign_in_and_ask(stream: &mut (impl Read + Write), user: &str, password: &str, sql: &str) -> Result<Vec<String>, String> {
        stream.write_all(&startup(user)).unwrap();
        ask(stream, password, sql)
    }

    /// The same, once it has said who it is.
    fn ask(stream: &mut (impl Read + Write), password: &str, sql: &str) -> Result<Vec<String>, String> {
        let mut asked_password = false;
        loop {
            match read_one(stream) {
                (b'R', body) if body[..4] == 3i32.to_be_bytes() => {
                    asked_password = true;
                    stream.write_all(&packet(Some(b'p'), format!("{password}\0").as_bytes())).unwrap();
                }
                (b'E', body) => return Err(String::from_utf8_lossy(&body).to_string()),
                (b'Z', _) => break,
                _ => {}
            }
        }
        assert!(asked_password);
        stream.write_all(&packet(Some(b'Q'), format!("{sql}\0").as_bytes())).unwrap();
        let mut rows = Vec::new();
        loop {
            match read_one(stream) {
                (b'D', body) => {
                    let len = i32::from_be_bytes(body[2..6].try_into().unwrap()) as usize;
                    rows.push(String::from_utf8_lossy(&body[6..6 + len]).to_string());
                }
                (b'E', body) => return Err(String::from_utf8_lossy(&body).to_string()),
                (b'Z', _) => return Ok(rows),
                _ => {}
            }
        }
    }

    #[derive(Debug)]
    struct AnyCertificate(Arc<rustls::crypto::CryptoProvider>);

    impl rustls::client::danger::ServerCertVerifier for AnyCertificate {
        fn verify_server_cert(
            &self,
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &[rustls::pki_types::CertificateDer<'_>],
            _: &rustls::pki_types::ServerName<'_>,
            _: &[u8],
            _: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(&self, message: &[u8], cert: &rustls::pki_types::CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
        }
        fn verify_tls13_signature(&self, message: &[u8], cert: &rustls::pki_types::CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }

    #[test]
    fn over_tls_a_connection_signs_in_and_reads_and_without_it_is_refused() {
        let f = Fixture::new();
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sql-tls");
        let tls = Tls { cert: fixtures.join("cert.pem"), key: fixtures.join("key.pem") };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (live, store) = (Arc::new(Live::new(None, compiled())), f.dsn.clone());
        // As a server on every address would treat another machine: TLS or nothing.
        std::thread::spawn(move || {
            let _ = wire::serve_with(listener, live, store, Options { tls: Some(tls), plain: Plain::Nobody });
        });

        // Without TLS, it says why and signs nobody in.
        let mut plain = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let refused = sign_in_and_ask(&mut plain, "bi", BI_SECRET, "SELECT 1").unwrap_err();
        assert!(refused.contains("only over TLS"), "{refused}");

        // With it: asked for, agreed to, and then the same sign-in and the same guarded rows.
        let agreed = || {
            let mut tcp = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            tcp.write_all(&packet(None, &80877103i32.to_be_bytes())).unwrap();
            let mut answer = [0u8; 1];
            tcp.read_exact(&mut answer).unwrap();
            assert_eq!(&answer, b"S", "the server agrees to TLS");
            tcp
        };
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
            .with_no_client_auth();
        let config = Arc::new(config);
        let connection = || rustls::ClientConnection::new(config.clone(), "localhost".try_into().unwrap()).unwrap();
        let mut secure = rustls::StreamOwned::new(connection(), agreed());
        let rows = sign_in_and_ask(&mut secure, "bi", BI_SECRET, r#"SELECT id FROM "Supplier" ORDER BY id"#).unwrap();
        assert_eq!(rows, ["S1", "S3"], "over TLS it reads at its clearance, as without");

        // A client that says who it is in the same breath as the end of the handshake is heard too.
        let mut eager = connection();
        eager.writer().write_all(&startup("bi")).unwrap();
        let rows = ask(&mut rustls::StreamOwned::new(eager, agreed()), BI_SECRET, r#"SELECT id FROM "Supplier" ORDER BY id"#).unwrap();
        assert_eq!(rows, ["S1", "S3"]);
    }

    #[test]
    fn a_plain_connection_is_taken_only_where_its_told() {
        assert!(Plain::Anyone.allows(false) && Plain::Anyone.allows(true));
        assert!(Plain::Loopback.allows(true) && !Plain::Loopback.allows(false));
        assert!(!Plain::Nobody.allows(true) && !Plain::Nobody.allows(false));
    }
}
