//! Types made from several sources: a binding whose query joins two sources, so each record's values come from both at
//! once. On crm, the golden customer joins sales and billing on the account number, and each value says which system
//! and row it came from. A source that can't be read holds the join, so its records keep their last values. On a small
//! model of its own over two databases on the sample ERP, a table a join reads is read whole even when another binding
//! reads it by what changed, and the guard withholds a joined value or record above the reader. Needs the store and
//! the sample ERP from `docker compose up` in `deploy/`.

use crate::merge::{World, repo, reviewer};
use crate::store;
use postgres::{Client, NoTls};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

fn count(client: &mut Client, sql: &str) -> i64 {
    client.query_one(sql, &[]).unwrap().get(0)
}

fn text_of(client: &mut Client, sql: &str) -> Option<String> {
    client.query_opt(sql, &[]).unwrap().and_then(|r| r.get(0))
}

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

/// Syncs the crm sample with the logins given and any more arguments, and returns the verdict.
fn sync_crm(world: &World, billing: &str, more: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
        .current_dir(repo())
        .arg("sync")
        .arg(repo().join("samples/crm"))
        .args(["--store", &world.store, "--python", &python()])
        .arg("--raw")
        .arg(&world.raw)
        .args(more)
        .env("SEPIA_SOURCE_BILLING_DSN", billing)
        .env("SEPIA_SOURCE_CRM_DSN", &world.crm)
        .env("SEPIA_ALLOW_LOCAL_SERVICES", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)))
}

/// The one join on crm, as the sync reported it.
fn golden_join(sync: &Value) -> Value {
    let joins = sync["joins"].as_array().unwrap_or_else(|| panic!("no joins: {sync}"));
    joins.iter().find(|j| j["type"] == "GoldenCustomer").cloned().unwrap_or_else(|| panic!("no golden customer join: {sync}"))
}

const ACME: &str = "crm+billing:SEPIA-001";

#[test]
fn a_golden_customer_takes_each_value_from_the_system_that_owns_it() {
    let world = World::new("joined");
    world.seed("first");
    let first = world.sync();
    let mut store = world.store();

    // The firms both systems hold under one account number: Acme, Cog, Fern, Gale and Hale.
    let ids: Vec<String> = store.query("SELECT _id FROM objects.\"GoldenCustomer\" ORDER BY _id", &[]).unwrap().iter().map(|r| r.get(0)).collect();
    assert_eq!(ids, ["crm+billing:SEPIA-001", "crm+billing:SEPIA-003", "crm+billing:SEPIA-006", "crm+billing:SEPIA-007", "crm+billing:SEPIA-008"], "{first}");
    assert_eq!(golden_join(&first)["state"], "read", "{first}");

    // Who Acme is comes from sales, and what it owes from billing, in one record.
    let row = store
        .query_one(
            "SELECT name, segment, country, billing_email, balance__amount::float8, balance__currency, _source, _sources::text FROM objects.\"GoldenCustomer\" WHERE _id = $1",
            &[&ACME],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Acme Corp");
    assert_eq!(row.get::<_, String>(1), "Customer - Direct");
    assert_eq!(row.get::<_, String>(2), "United States");
    assert_eq!(row.get::<_, String>(3), "ana@acme.example");
    assert_eq!(row.get::<_, f64>(4), 1250.0);
    assert_eq!(row.get::<_, String>(5), "USD");
    assert_eq!(row.get::<_, String>(6), "crm+billing", "the record is no one system's");
    // Each value names its system's own row: the same rows the merged customer took them from.
    let sources: Value = serde_json::from_str(&row.get::<_, String>(7)).unwrap();
    let acme = text_of(&mut store, "SELECT _id FROM objects.\"Customer\" WHERE email = 'ana@acme.example'").unwrap();
    let merged: Value = serde_json::from_str(&text_of(&mut store, &format!("SELECT _sources::text FROM objects.\"Customer\" WHERE _id = '{acme}'")).unwrap()).unwrap();
    assert!(sources["name"].as_str().unwrap().starts_with("crm:"), "{sources}");
    assert_eq!(sources["name"], merged["name"], "sales' account row: {sources} {merged}");
    assert_eq!(sources["segment"], sources["name"]);
    assert!(sources["balance"].as_str().unwrap().starts_with("billing:"), "{sources}");
    assert_eq!(sources["balance"], merged["balance"], "billing's customer row: {sources} {merged}");
    assert_eq!(sources["billing_email"], sources["balance"]);
    // History says which system each first value came from.
    assert_eq!(text_of(&mut store, &format!("SELECT source FROM sepia.history WHERE object_id = '{ACME}' AND property = 'name'")).unwrap(), "crm");
    assert_eq!(text_of(&mut store, &format!("SELECT source FROM sepia.history WHERE object_id = '{ACME}' AND property = 'balance'")).unwrap(), "billing");

    // The golden record leads to the customer merged from both systems, matched on the account number. Its rows
    // aren't anyone's source rows, so it never folds into the customer, and nothing suggests it's a duplicate.
    assert_eq!(text_of(&mut store, &format!("SELECT to_id FROM sepia.links WHERE from_type = 'GoldenCustomer' AND link = 'customer' AND from_id = '{ACME}'")).unwrap(), acme);
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.identity WHERE object_type = 'GoldenCustomer'"), 0);
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.identity WHERE source_id LIKE 'crm+billing:%'"), 0);
    assert!(first["duplicates"].to_string().find("GoldenCustomer").is_none(), "{}", first["duplicates"]);

    // The dossier says each value's system, row and column, and a worked-out one says so.
    let compiled = world.compiled();
    let (mut engine, lena) = reviewer(&world, &compiled);
    let seen = engine.call(&lena, "read", &json!({ "object": format!("GoldenCustomer/{ACME}"), "parts": ["values"] }));
    let value = |name: &str| seen["values"]["values"].as_array().unwrap_or_else(|| panic!("{seen}")).iter().find(|v| v["name"] == name).cloned().unwrap();
    let name = value("name");
    assert_eq!(name["source"]["system"], "crm", "{name}");
    assert_eq!(name["source"]["row"], merged["name"], "{name}");
    assert_eq!(name["source"]["column"], "Name", "{name}");
    let balance = value("balance");
    assert_eq!(balance["source"]["system"], "billing", "{balance}");
    assert_eq!(balance["source"]["row"], merged["balance"], "{balance}");
    assert_eq!(balance["source"]["worked_out"], true, "{balance}");

    // Sales deletes Fern, so its join has no row and it's missing. Dune turns out to be Evergreen, so the two
    // systems now share SEPIA-005, and its golden record appears.
    world.seed("second");
    let second = world.sync();
    assert_eq!(second["types"]["GoldenCustomer"]["missing"], 1, "{second}");
    assert!(store.query_one("SELECT _source_missing FROM objects.\"GoldenCustomer\" WHERE _id = 'crm+billing:SEPIA-006'", &[]).unwrap().get::<_, bool>(0));
    let row = store.query_one("SELECT name, segment, billing_email FROM objects.\"GoldenCustomer\" WHERE _id = 'crm+billing:SEPIA-005'", &[]).unwrap();
    assert_eq!((row.get::<_, String>(0), row.get::<_, String>(1), row.get::<_, String>(2)), ("Evergreen".into(), "Prospect".into(), "eve@evergreen.example".into()));

    // Syncing again changes nothing.
    let again = world.sync();
    assert_eq!(again["history_rows"], 0, "{again}");
}

#[test]
fn a_join_whose_source_cant_be_read_keeps_its_last_values() {
    let world = World::new("joined_skip");
    world.seed("first");
    world.sync();
    let mut store = world.store();
    let segment = |store: &mut Client| text_of(store, &format!("SELECT segment FROM objects.\"GoldenCustomer\" WHERE _id = '{ACME}'")).unwrap();
    let balance_row = text_of(&mut store, &format!("SELECT _sources ->> 'balance' FROM objects.\"GoldenCustomer\" WHERE _id = '{ACME}'")).unwrap();

    // Acme moves segment in sales while billing refuses its key. Sales still syncs, but the join can't run without
    // billing, so no golden record changes or goes missing, and the sync says why.
    world.seed("segment");
    let down = sync_crm(&world, &world.billing.replace("sk_test_fake", "sk_test_refused"), &[]);
    assert_eq!(down["ok"], true, "the rest still syncs: {down}");
    let sync = &down["sync"];
    assert_eq!(sync["sources"]["billing"]["state"], "failed", "{sync}");
    assert_eq!(sync["sources"]["crm"]["state"], "read", "{sync}");
    let join = golden_join(sync);
    assert_eq!((join["state"].as_str(), join["why"].as_str()), (Some("held"), Some("failed")), "{join}");
    assert_eq!(join["because"], json!(["billing"]), "{join}");
    assert!(sync["types"].get("GoldenCustomer").is_none(), "nothing of it is loaded: {sync}");
    assert_eq!(segment(&mut store), "Customer - Direct", "it keeps its last value");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"GoldenCustomer\" WHERE _source_missing"), 0);
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"GoldenCustomer\""), 5);
    assert_eq!(text_of(&mut store, &format!("SELECT _sources ->> 'balance' FROM objects.\"GoldenCustomer\" WHERE _id = '{ACME}'")).unwrap(), balance_row);

    // A sync of sales alone doesn't run it either, because billing isn't due.
    let only = sync_crm(&world, &world.billing, &["--only", "crm"]);
    let join = golden_join(&only["sync"]);
    assert_eq!((join["state"].as_str(), join["why"].as_str()), (Some("held"), Some("not_due")), "{join}");
    assert_eq!(segment(&mut store), "Customer - Direct");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"GoldenCustomer\" WHERE _source_missing"), 0);

    // With both read again, it catches up.
    let back = world.sync();
    assert_eq!(golden_join(&back)["state"], "read", "{back}");
    assert_eq!(segment(&mut store), "Customer - Channel");
    assert_eq!(text_of(&mut store, &format!("SELECT source FROM sepia.history WHERE object_id = '{ACME}' AND property = 'segment' ORDER BY id DESC LIMIT 1")).unwrap(), "crm");
}

// A small model of the test's own, over two databases on the sample ERP: a catalogue and a warehouse.

const SAMPLE_ADMIN: &str = "host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=postgres";

const ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [stock]
object_types:
  Product:
    meaning: "Something we sell, as the catalogue lists it."
    title: name
    properties:
      sku: { type: string, search: exact, required: true, meaning: "Its stock-keeping code." }
      name: { type: string, required: true, meaning: "Its name." }
    security:
      read: { level: internal }
  Stocked:
    meaning: "A product with what the warehouse holds of it, joined on its code."
    title: name
    properties:
      sku: { type: string, search: exact, required: true, meaning: "Its stock-keeping code." }
      name: { type: string, required: true, meaning: "Its name, from the catalogue." }
      on_hand: { type: integer, meaning: "How many the warehouse holds." }
      bin: { type: string, meaning: "Where in the warehouse it is." }
    functions:
      stocked_count: { over: set, returns: integer, expression: "count(records)", meaning: "How many of these there are." }
    security:
      read: { level: internal }
      properties:
        on_hand: { level: confidential, compartments: [stock] }
      raise:
        - when: "bin == 'vault'"
          to: confidential
"#;

const BINDINGS: &str = r#"
language: "0.1"
sources:
  catalog: { connector: postgres }
  warehouse: { connector: postgres }
bindings:
  - object_type: Product
    from: catalog.public.products
    source_key: id
    incremental: { column: changed_at }
    columns:
      sku: sku
      name: name
  - object_type: Stocked
    sources: [catalog, warehouse]
    query: |
      SELECT p.id, p.sku, p.name, s.id AS stock_id, s.on_hand, s.bin
      FROM catalog.public.products p
      JOIN warehouse.public.stock s ON s.sku = p.sku
    source_key: sku
    row_keys: { catalog: id, warehouse: stock_id }
    columns:
      sku: { from: sku, source: catalog }
      name: { from: name, source: catalog }
      on_hand: { from: on_hand, source: warehouse }
      bin: { from: bin, source: warehouse }
"#;

struct Shop {
    name: String,
    store: String,
    raw: PathBuf,
    model: PathBuf,
}

impl Shop {
    fn new(label: &str, bindings: &str) -> Self {
        store::clean(SAMPLE_ADMIN);
        let (name, store) = store::empty(&format!("joined_{label}"));
        let mut admin = Client::connect(SAMPLE_ADMIN, NoTls).expect("the sample ERP isn't running");
        for db in ["catalog", "warehouse"] {
            admin.batch_execute(&format!("DROP DATABASE IF EXISTS {name}_{db} WITH (FORCE)")).unwrap();
            admin.batch_execute(&format!("CREATE DATABASE {name}_{db}")).unwrap();
        }
        let raw = std::env::temp_dir().join(format!("{name}-raw"));
        let model = raw.join("model");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(model.join("ontology.yaml"), ONTOLOGY).unwrap();
        std::fs::write(model.join("bindings.yaml"), bindings).unwrap();
        let shop = Self { name, store, raw, model };
        shop.db("catalog")
            .batch_execute(
                "CREATE TABLE products (id int PRIMARY KEY, sku text, name text, changed_at timestamp);
                 INSERT INTO products VALUES (1, 'A-1', 'Anchor', '2026-01-01'), (2, 'B-2', 'Buoy', '2026-01-01'), (3, 'C-3', 'Cleat', '2026-01-01');",
            )
            .unwrap();
        shop.db("warehouse")
            .batch_execute(
                "CREATE TABLE stock (id int PRIMARY KEY, sku text, on_hand int, bin text);
                 INSERT INTO stock VALUES (10, 'A-1', 40, 'shelf'), (20, 'B-2', 7, 'vault'), (30, 'C-3', 12, 'shelf');",
            )
            .unwrap();
        shop
    }

    fn db(&self, which: &str) -> Client {
        Client::connect(&format!("host=127.0.0.1 port=55441 user=erp password=erp-dev dbname={}_{which}", self.name), NoTls).unwrap()
    }

    fn sync(&self) -> Value {
        let url = |db: &str| format!("postgresql://erp:erp-dev@127.0.0.1:55441/{}_{db}", self.name);
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
            .current_dir(repo())
            .arg("sync")
            .arg(&self.model)
            .args(["--store", &self.store, "--python", &python()])
            .arg("--raw")
            .arg(&self.raw)
            .env("SEPIA_SOURCE_CATALOG_DSN", url("catalog"))
            .env("SEPIA_SOURCE_WAREHOUSE_DSN", url("warehouse"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let verdict: Value = serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)));
        assert_eq!(verdict["ok"], true, "{verdict}");
        assert!(verdict.get("errors").is_none(), "{verdict}");
        verdict["sync"].clone()
    }

    fn store(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    fn compiled(&self) -> sepia_ontology::Compiled {
        compiled(&self.model)
    }
}

impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.raw);
        store::drop(&self.name);
        if let Ok(mut admin) = Client::connect(SAMPLE_ADMIN, NoTls) {
            for db in ["catalog", "warehouse"] {
                let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS {}_{db} WITH (FORCE)", self.name));
            }
        }
    }
}

fn compiled(model: &Path) -> sepia_ontology::Compiled {
    sepia_ontology::compile_full(&sepia_ontology::read_dir(model).unwrap()).unwrap_or_else(|o| panic!("{:#?}", o.errors))
}

impl World {
    pub(crate) fn compiled(&self) -> sepia_ontology::Compiled {
        compiled(&repo().join("samples/crm"))
    }
}

#[test]
fn a_table_a_join_reads_is_read_whole_even_when_bound_by_change() {
    // Without the join, a product changed since the last sync is all the second sync reads of the catalogue.
    let alone = Shop::new("alone", &BINDINGS[..BINDINGS.find("  - object_type: Stocked").unwrap()]);
    alone.sync();
    alone.db("catalog").batch_execute("UPDATE products SET name = 'Anchor II', changed_at = '2026-02-01' WHERE id = 1").unwrap();
    let second = alone.sync();
    assert_eq!(second["changes_only"], json!(["catalog.public.products"]), "{second}");

    // With the join reading the same table, the table is read whole, and the sync says why, so the join never sees
    // part of it and no stocked product goes missing.
    let shop = Shop::new("whole", BINDINGS);
    let first = shop.sync();
    assert_eq!(first["types"]["Stocked"]["created"], 3, "{first}");
    shop.db("catalog").batch_execute("UPDATE products SET name = 'Anchor II', changed_at = '2026-02-01' WHERE id = 1").unwrap();
    let second = shop.sync();
    assert_eq!(second["changes_only"], json!([]), "{second}");
    let whole = &second["read_whole"][0];
    assert_eq!(whole["table"], "catalog.public.products", "{second}");
    assert!(whole["because"].as_str().unwrap().contains("Stocked"), "{whole}");
    assert_eq!(second["types"]["Stocked"]["missing"], 0, "{second}");
    assert_eq!(second["types"]["Stocked"]["changed"], 1, "{second}");
    let mut store = shop.store();
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Stocked\" WHERE NOT _source_missing"), 3);
    assert_eq!(text_of(&mut store, "SELECT name FROM objects.\"Stocked\" WHERE _id = 'catalog+warehouse:A-1'").unwrap(), "Anchor II");
    let sources: Value = serde_json::from_str(&text_of(&mut store, "SELECT _sources::text FROM objects.\"Stocked\" WHERE _id = 'catalog+warehouse:A-1'").unwrap()).unwrap();
    assert_eq!(sources, json!({ "sku": "catalog:1", "name": "catalog:1", "on_hand": "warehouse:10", "bin": "warehouse:10" }));
}

#[test]
fn a_joined_value_or_record_above_the_reader_stays_hidden() {
    let shop = Shop::new("guard", BINDINGS);
    shop.sync();
    let compiled = shop.compiled();
    let mut engine = sepia_engine::Engine::open(&compiled, &shop.store).unwrap();
    let add = |id: &str, level: &str, compartments: &[&str]| {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        sepia_engine::actors::add(&mut shop.store(), &compiled.ontology, id, "person", level, &compartments, None).unwrap()
    };
    let (clerk, keeper) = (add("clerk", "internal", &[]), add("keeper", "confidential", &["stock"]));
    let (clerk, keeper) = (engine.authenticate(&clerk).unwrap(), engine.authenticate(&keeper).unwrap());

    // The warehouse's count is above the clerk: it's counted as withheld, and neither it nor which warehouse row it
    // came from is there. The bin, which the clerk may read, still names its warehouse row.
    let seen = engine.call(&clerk, "read", &json!({ "object": "Stocked/catalog+warehouse:A-1", "parts": ["values"] }));
    let values = seen["values"]["values"].as_array().unwrap_or_else(|| panic!("{seen}"));
    assert!(values.iter().all(|v| v["name"] != "on_hand"), "{seen}");
    assert_eq!(seen["values"]["withheld"], 1, "{seen}");
    assert!(!seen.to_string().contains("on_hand") && values.iter().all(|v| v["value"] != 40), "{seen}");
    let bin = values.iter().find(|v| v["name"] == "bin").unwrap();
    assert_eq!((bin["source"]["system"].clone(), bin["source"]["row"].clone()), (json!("warehouse"), json!("warehouse:10")), "{bin}");
    let opened = engine.call(&clerk, "open", &json!({ "object": "Stocked/catalog+warehouse:A-1" }));
    assert!(opened["value_sources"].get("on_hand").is_none() && opened["value_sources"]["bin"] == "warehouse:10", "{opened}");
    let seen = engine.call(&keeper, "read", &json!({ "object": "Stocked/catalog+warehouse:A-1", "parts": ["values"] }));
    let on_hand = seen["values"]["values"].as_array().unwrap().iter().find(|v| v["name"] == "on_hand").cloned().unwrap();
    assert_eq!((on_hand["value"].clone(), on_hand["source"]["row"].clone()), (json!(40), json!("warehouse:10")), "{on_hand}");

    // The buoy is in the vault, so its joined record is above the clerk: not shown, and not counted.
    let hidden = engine.call(&clerk, "open", &json!({ "object": "Stocked/catalog+warehouse:B-2" }));
    assert_eq!(hidden["error"], "not_found", "{hidden}");
    assert_eq!(hidden, engine.call(&clerk, "open", &json!({ "object": "Stocked/catalog+warehouse:Z-9" })));
    let counted = engine.call(&clerk, "metric", &json!({ "name": "Stocked.stocked_count" }));
    assert_eq!(counted["value"], 2, "{counted}");
    let counted = engine.call(&keeper, "metric", &json!({ "name": "Stocked.stocked_count" }));
    assert_eq!(counted["value"], 3, "{counted}");
    let listed = engine.call(&clerk, "query", &json!({ "type": "Stocked", "fields": ["name"] }));
    assert!(!listed.to_string().contains("Buoy"), "{listed}");
}
