//! A Shopify shop and a Jira site as the sources of one model, against the local servers in `tests/fakes`. Each is read
//! whole and then by what changed, and neither login shows in what the worker prints, logs or keeps.

use crate::apps::World;
use crate::billing::Fake;
use crate::mail::http;
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

const ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
object_types:
  Customer:
    meaning: "Somebody who buys from the shop."
    title: name
    properties:
      name: { type: string, meaning: "Their family name." }
    security:
      read: { level: internal }
  Order:
    meaning: "What a customer bought at once."
    title: number
    properties:
      number: { type: string, meaning: "Its number." }
      payment: { type: string, meaning: "Whether it's paid." }
    links:
      customer:
        to: Customer
        cardinality: one
        inverse: orders
        meaning: "Who bought it."
    security:
      read: { level: internal }
  Task:
    meaning: "Something somebody has to do."
    title: summary
    properties:
      summary: { type: string, meaning: "What it is." }
      status: { type: string, meaning: "How far it is." }
      area: { type: decimal, meaning: "How much space it's about, in square metres." }
    security:
      read: { level: internal }
"#;

const BINDINGS: &str = r#"
language: "0.1"
sources:
  shopfront: { connector: shopify, timezone: UTC }
  work: { connector: jira, timezone: UTC }
bindings:
  - object_type: Customer
    from: shopfront.shop.customers
    source_key: id
    incremental: { column: updated_at, full_every: 50 }
    columns: { name: last_name }
  - object_type: Order
    from: shopfront.shop.orders
    source_key: id
    incremental: { column: updated_at, full_every: 50 }
    columns: { number: name, payment: payment_status }
    links:
      customer: { column: customer_id }
  - object_type: Task
    from: work.jira.issues
    source_key: id
    incremental: { column: updated, full_every: 50 }
    columns: { summary: summary, status: status, area: grosse_m2 }
"#;

#[test]
fn a_shop_and_a_jira_site_sync_whole_and_then_by_what_changed() {
    let (shop, jira) = (Fake::start("shopify.py", &[]), Fake::start("jira.py", &[]));
    let (shop_port, jira_port) = (shop.port("shopify"), jira.port("jira"));
    let post = |port: u64, path: &str, body: Value| -> Value { serde_json::from_str(&http(port, "POST", path, &body.to_string())).unwrap() };
    post(shop_port, "/_put", json!({ "customers": [{ "legacyResourceId": "7", "lastName": "Kessler" }] }));
    let orders = post(shop_port, "/_put", json!({ "orders": [
        { "name": "#1001", "displayFinancialStatus": "PENDING", "customer": { "legacyResourceId": "7" } },
        { "name": "#1002", "displayFinancialStatus": "PAID", "customer": { "legacyResourceId": "7" } },
    ] }));
    post(jira_port, "/_field", json!({ "id": "customfield_10010", "name": "Größe (m²)", "schema": { "type": "number" } }));
    let issues = post(jira_port, "/_put", json!({ "issues": [
        { "summary": "Press down", "status": { "name": "To Do" }, "customfield_10010": 84.5 },
        { "summary": "Order ink", "status": { "name": "To Do" } },
        { "summary": "Clean hall 2", "status": { "name": "Done" } },
    ] }));

    let model = std::env::temp_dir().join(format!("sepia-shop-and-work-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&model);
    std::fs::create_dir_all(model.join("connectors")).unwrap();
    std::fs::write(model.join("ontology.yaml"), ONTOLOGY).unwrap();
    std::fs::write(model.join("bindings.yaml"), BINDINGS).unwrap();
    let w = World::new(&model.to_string_lossy(), "");

    let secrets = ["shpss_fake_secret", "jira-fake-token"];
    let sync = || -> Value {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
        let raw = std::env::temp_dir().join(format!("{}-raw", w.name));
        let python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
        command.current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).arg("sync").arg(&w.live).args(["--store", &w.store, "--python", &python]).arg("--raw").arg(&raw);
        command.env("SEPIA_ALLOW_LOCAL_SERVICES", "1");
        command.env("SEPIA_SOURCE_SHOPFRONT_DSN", format!("http://127.0.0.1:{shop_port}?client_id=shop-fake-client&client_secret={}", secrets[0]));
        command.env("SEPIA_SOURCE_WORK_DSN", format!("http://127.0.0.1:{jira_port}?user=mara%40example.com&token={}", secrets[1]));
        let output = command.output().unwrap();
        let _ = std::fs::remove_dir_all(&raw);
        let said = format!("{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        assert!(!secrets.iter().any(|s| said.contains(s)), "the worker showed a login");
        let verdict: Value = serde_json::from_str(String::from_utf8_lossy(&output.stdout).lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {said}"));
        assert_eq!(verdict["ok"], true, "{said}");
        verdict
    };
    let pairs = |sql: &str| -> Vec<(String, String)> { w.client().query(sql, &[]).unwrap().iter().map(|r| (r.get(0), r.get(1))).collect() };
    let paid = "SELECT number, payment FROM objects.\"Order\" WHERE NOT _source_missing ORDER BY 1";
    let tasks = "SELECT summary, status FROM objects.\"Task\" WHERE NOT _source_missing ORDER BY 1";
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());

    let first = sync();
    assert_eq!(first["sync"]["source_rows"], 6, "{first}");
    assert_eq!(pairs(paid), [pair("#1001", "PENDING"), pair("#1002", "PAID")]);
    assert_eq!(w.count("SELECT count(*) FROM sepia.links WHERE from_type = 'Order' AND link = 'customer'"), 2);
    let area: f64 = w.client().query_one("SELECT area::float8 FROM objects.\"Task\" WHERE summary = 'Press down'", &[]).unwrap().get(0);
    assert_eq!(area, 84.5, "a field the firm added is read by its name");

    post(shop_port, "/_touch", json!({ "name": "orders", "id": orders["orders"][0], "change": { "displayFinancialStatus": "PAID" } }));
    post(jira_port, "/_touch", json!({ "id": issues[0], "fields": { "status": { "name": "Done" } } }));
    let second = sync();
    let changed = second["sync"]["changes_only"].as_array().unwrap();
    assert!(changed.contains(&json!("shopfront.shop.orders")) && changed.contains(&json!("work.jira.issues")), "{second}");
    assert_eq!(pairs(paid), [pair("#1001", "PAID"), pair("#1002", "PAID")]);
    assert_eq!(pairs(tasks), [pair("Clean hall 2", "Done"), pair("Order ink", "To Do"), pair("Press down", "Done")], "what didn't change is still there");

    let kept: String = w.client().query_one("SELECT coalesce(string_agg(t::text, ' '), '') FROM (SELECT * FROM sepia.sync_cursors) t", &[]).unwrap().get(0);
    assert!(!secrets.iter().any(|s| kept.contains(s)));
    let _ = std::fs::remove_dir_all(&model);
}
