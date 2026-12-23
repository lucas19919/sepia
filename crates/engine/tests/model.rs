//! The model map, on the unseen sample's model and bindings, with a few rows written by hand: each
//! type reads in plain words, each value says which system, table and column it comes from, and a matrix shows what
//! each level and compartment may see. And the guard: a manager not cleared for a type sees it only as withheld, and
//! it isn't counted; a value above the reader doesn't show its source; and someone who may not look after the model
//! gets nothing from it. Needs `docker compose up` in `deploy/`.
//!
//! Rosa is cleared for everything, with no role, so her rail shows Build. Olga looks after the model outside finance:
//! confidential, with a role that gives her Build. Fred looks after it inside finance at internal. Clara is a clerk,
//! with a role without Build.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

/// Three customers, one of them restricted, and one invoice and its order.
const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, contact_email) VALUES
    ('erp:1', 'erp', 1, 1, 1, '1', 'Hansa Antrieb AG', 'ap@hansa.example'),
    ('erp:2', 'erp', 1, 1, 1, '2', 'Kessler GmbH', NULL),
    ('erp:3', 'erp', 3, 1, 1, '3', 'Sealed Holdings', NULL);
INSERT INTO objects."Order" (_id, _source, _level, _first_sync, _last_change, order_number, ordered_on, status) VALUES
    ('erp:50', 'erp', 1, 1, 1, '50', '2026-08-01', 'open');
INSERT INTO objects."Invoice" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, cancelled) VALUES
    ('erp:700', 'erp', 1, 1, 1, '700', '2026-08-01', '2026-09-01', 1200.00, 'EUR', 0.00, 'EUR', 'EUR', false);
INSERT INTO sepia.roles (id, name, spaces) VALUES ('data', 'Data manager', '{build,decisions,explore}'), ('clerk', 'Receivables clerk', '{decisions,explore}');
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let read = |file: &str| std::fs::read_to_string(format!("{}/../../samples/unseen/model/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let inputs = Inputs { ontology: read("ontology.yaml"), bindings: Some(read("bindings.yaml")), connectors: vec![("mail".to_string(), read("connectors/mail.yaml"))] };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("unseen's model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("model", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str], role: Option<&str>) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &compartments, None).unwrap();
        if let Some(role) = role {
            self.client().execute("UPDATE sepia.actors SET role = $1 WHERE id = $2", &[&role, &id]).unwrap();
        }
        e.authenticate(&token).unwrap()
    }

    /// The audit log's lines for this person's reads of the map, as their outcome and what was withheld.
    fn audited(&self, actor: &str) -> Vec<(String, Vec<String>)> {
        let rows = self.client().query("SELECT outcome, withheld FROM sepia.audit WHERE actor_id = $1 AND tool = 'model_map' ORDER BY id", &[&actor]).unwrap();
        rows.iter().map(|r| (r.get(0), r.get(1))).collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn map(e: &mut Engine<'_>, reader: &Actor, args: Value) -> Value {
    let seen = e.call(reader, "model_map", &args);
    assert!(seen.get("error").is_none(), "{seen}");
    seen
}

fn named<'v>(list: &'v Value, name: &str) -> &'v Value {
    list.as_array().unwrap().iter().find(|v| v["name"] == name).unwrap_or_else(|| panic!("no {name} in {list}"))
}

fn names(list: &Value) -> Vec<String> {
    list.as_array().unwrap().iter().map(|v| v["name"].as_str().unwrap().to_string()).collect()
}

/// Every part the matrix's columns name.
fn matrix_parts(ty: &Value) -> Vec<String> {
    ty["matrix"]["columns"].as_array().unwrap().iter().flat_map(|c| c["parts"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string())).collect()
}

#[test]
fn each_type_reads_in_plain_words_with_where_each_value_comes_from_and_who_may_see_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "person", "restricted", &["finance"], None);

    // The map: every type, with what Rosa may read of it, how they link, and the one source they're read from.
    let whole = map(&mut e, &rosa, json!({}));
    assert_eq!(names(&whole["types"]), ["Customer", "Order", "Invoice"]);
    let customer = named(&whole["types"], "Customer");
    assert_eq!(customer["records"], 3);
    assert_eq!(customer["sources"], json!(["erp"]));
    assert_eq!(customer["values"], 9);
    assert_eq!(customer["parts_withheld"], 0);
    assert_eq!(named(&whole["types"], "Invoice")["needs"], json!({ "level": "internal", "compartments": ["finance"] }));
    let links: Vec<(String, String, String)> = whole["links"].as_array().unwrap().iter().map(|l| (l["from"].as_str().unwrap().into(), l["name"].as_str().unwrap().into(), l["to"].as_str().unwrap().into())).collect();
    assert_eq!(links, [("Order".into(), "customer".into(), "Customer".into()), ("Invoice".into(), "order".into(), "Order".into()), ("Invoice".into(), "customer".into(), "Customer".into())]);
    assert_eq!(whole["sources"], json!([{ "name": "erp", "connector": "postgres" }]));

    // An invoice: in plain words, from the model's own meanings, the same every time.
    let invoice = map(&mut e, &rosa, json!({ "type": "Invoice" }));
    let reading = invoice["reading"].as_array().unwrap().iter().map(|s| s.as_str().unwrap()).collect::<Vec<_>>().join(" ");
    assert!(reading.starts_with("A bill we sent a customer for one order."), "{reading}");
    assert!(reading.contains("Each one is a query on `transforms.invoices` in erp, found by its `rgnr`."), "{reading}");
    assert!(reading.contains("Each one has its order and its customer."), "{reading}");
    assert!(reading.contains("Overdue is a signal it raises, of medium severity."), "{reading}");
    assert!(reading.contains("Send reminder is an action people cleared for internal, in finance can take."), "{reading}");
    assert!(reading.contains("In some cases it goes ahead at once, and otherwise one person approves it. It goes out to mail. It can't be undone."), "{reading}");
    assert!(reading.contains("People cleared for internal, in finance read them."), "{reading}");
    assert!(!reading.contains("withheld"), "{reading}");
    assert_eq!(map(&mut e, &rosa, json!({ "type": "Invoice" }))["reading"], invoice["reading"], "it reads the same every time");

    // Each value says which system, table and column it comes from, and how it's read.
    let amount = named(&invoice["values"], "amount");
    assert_eq!(amount["from"], json!([{ "source": "erp", "table": "transforms.invoices", "query": true, "column": null, "sql": "betr_ct / 100.0", "currency_from": "whrg" }]));
    assert_eq!(named(&invoice["values"], "due_date")["from"][0]["column"], "faell_dat");
    // Two are written by Sepia, when a reminder is sent, not read.
    let reminded = named(&invoice["values"], "reminded_at");
    assert_eq!((reminded["from"].clone(), reminded["written_by"].clone()), (json!([]), json!(["send_reminder"])));
    let customer_type = map(&mut e, &rosa, json!({ "type": "Customer" }));
    let name = named(&customer_type["values"], "name");
    assert_eq!(name["from"], json!([{ "source": "erp", "table": "kd_st", "query": false, "column": "nm1", "sql": null }]));
    assert_eq!(named(&customer_type["values"], "contact_email")["needs"], json!({ "level": "confidential", "compartments": ["finance"] }));
    // A link says where it's read, from either side.
    assert_eq!(named(&invoice["links"], "order")["from"][0]["columns"], json!(["belnr"]));
    let orders = named(&customer_type["links"], "orders");
    assert_eq!((orders["inverse_of"].clone(), orders["from"][0]["table"].clone(), orders["from"][0]["columns"].clone()), (json!("customer"), json!("transforms.orders"), json!(["kdnr"])));

    // Its measures, rules and actions, and the questions it's built to answer.
    assert_eq!(named(&invoice["measures"], "overdue_total")["over"], "set");
    assert_eq!(named(&invoice["rules"], "overdue")["severity"], "medium");
    let remind = named(&invoice["actions"], "send_reminder");
    assert_eq!(remind["approval"]["cases"][1], json!({ "when": null, "eyes": 2 }));
    assert_eq!(remind["approval"]["cases"][0]["eyes"], 0);
    assert_eq!(remind["sends"][0]["system"], "mail");
    assert_eq!(remind["sends"][0]["fields_withheld"], 0);
    assert_eq!(remind["afterwards"], json!(["reminded_at", "reminder_message_id"]));
    assert_eq!(invoice["questions"].as_array().unwrap().len(), 4);

    // Who may see what: a row for each level alone and in finance, a column for each clearance a part needs.
    let matrix = &customer_type["matrix"];
    let needs: Vec<&Value> = matrix["columns"].as_array().unwrap().iter().map(|c| &c["needs"]).collect();
    assert_eq!(needs, [&json!({ "level": "internal", "compartments": [] }), &json!({ "level": "internal", "compartments": ["finance"] }), &json!({ "level": "confidential", "compartments": ["finance"] })]);
    let rows = matrix["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 8, "four levels, alone or in finance: {matrix}");
    let row = |level: &str, finance: bool| rows.iter().find(|r| r["level"] == level && (r["compartments"] == json!(["finance"])) == finance).unwrap();
    assert_eq!(row("public", false)["sees"], json!([false, false, false]));
    assert_eq!(row("confidential", false)["sees"], json!([true, false, false]));
    assert_eq!(row("internal", true)["sees"], json!([true, true, false]));
    assert_eq!(row("restricted", true)["sees"], json!([true, true, true]));
    assert_eq!((row("restricted", true)["people"].clone(), row("restricted", true)["you"].clone()), (json!(1), json!(true)));
    // What a customer owes needs finance, because it reads invoices.
    let finance = &matrix["columns"][1]["parts"];
    assert!(finance.as_array().unwrap().iter().any(|p| p["name"] == "overdue_invoice_count"), "{finance}");

    // Nothing in it is a login.
    let all = format!("{whole}{invoice}{customer_type}");
    assert!(!all.contains("SEPIA_SOURCE") && !all.contains("postgres://") && !all.contains("password"), "{all}");
    // Every read is on the record.
    assert!(f.audited("rosa").iter().all(|(outcome, withheld)| outcome == "ok" && withheld.is_empty()));
    assert_eq!(f.audited("rosa").len(), 4);
}

#[test]
fn a_manager_not_cleared_for_a_type_sees_it_withheld_and_it_isnt_counted() {
    let f = Fixture::new();
    let mut e = f.engine();
    let olga = f.actor(&mut e, "olga", "person", "confidential", &[], Some("data"));

    // Invoices are only named as withheld, with what reading them needs: no meaning, count or source.
    let whole = map(&mut e, &olga, json!({}));
    let invoice = named(&whole["types"], "Invoice");
    assert_eq!(invoice, &json!({ "name": "Invoice", "withheld": true, "needs": { "level": "internal", "compartments": ["finance"] } }));
    // Not counted, and not linked: no line on the map leads to it.
    assert_eq!(whole["types"].as_array().unwrap().iter().filter(|t| t.get("withheld").is_none()).count(), 2);
    assert!(whole["links"].as_array().unwrap().iter().all(|l| l["from"] != "Invoice" && l["to"] != "Invoice"), "{whole}");
    let text = whole.to_string();
    for secret in ["rg_k", "transforms.invoices", "A bill we sent", "belnr", "betr_ct"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    // Customers are counted at her clearance: the restricted one isn't.
    let customer = named(&whole["types"], "Customer");
    assert_eq!(customer["records"], 2);
    assert_eq!((customer["values"].clone(), customer["links"].clone(), customer["measures"].clone()), (json!(8), json!(1), json!(1)));

    // Opened, it's the same: withheld, and nothing else.
    let opened = map(&mut e, &olga, json!({ "type": "Invoice" }));
    assert_eq!(opened, *invoice);

    // A customer, as far as she may read it. What it owes and its contact email aren't named, and the email's
    // column isn't shown: they're counted, with what they need. (Its meaning says finance chases its invoices.)
    let customer = map(&mut e, &olga, json!({ "type": "Customer" }));
    let text = customer.to_string();
    for secret in ["ansp_eml", "contact_email", "contact email", "overdue_invoice", "oldest_overdue", "\"invoices\"", "rg_k", "transforms.invoices"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    assert_eq!(names(&customer["links"]), ["orders"]);
    assert_eq!(customer["withheld"]["values"], json!([{ "count": 1, "needs": { "level": "confidential", "compartments": ["finance"] } }]));
    assert_eq!(customer["withheld"]["measures"], json!([{ "count": 3, "needs": { "level": "internal", "compartments": ["finance"] } }, { "count": 1, "needs": { "level": "confidential", "compartments": ["finance"] } }]));
    // The matrix counts what she can't read, and names only what she can.
    assert!(!matrix_parts(&customer).iter().any(|p| p.contains("invoice") || p == "contact_email"), "{customer}");
    let hidden: Vec<i64> = customer["matrix"]["columns"].as_array().unwrap().iter().map(|c| c["withheld"].as_i64().unwrap()).collect();
    assert_eq!(hidden, [0, 4, 2], "the overdue measures and the invoices link need finance, the email and the count of customers with one confidential in finance");
    let reading = customer["reading"].to_string();
    assert!(reading.contains("Some of it needs more than you're cleared for, so it's withheld from you."), "{reading}");
    assert!(!reading.contains("contact email"), "{reading}");

    // The audit log says what was withheld from her.
    let audited = f.audited("olga");
    assert_eq!(audited[0], ("ok".to_string(), vec!["Invoice".to_string()]));
    assert!(audited[2].1.contains(&"Customer.contact_email".to_string()), "{audited:?}");
}

#[test]
fn a_value_above_the_reader_doesnt_show_its_source() {
    let f = Fixture::new();
    let mut e = f.engine();
    // Fred may read invoices, but not a customer's contact email, which needs confidential.
    let fred = f.actor(&mut e, "fred", "person", "internal", &["finance"], Some("data"));
    let customer = map(&mut e, &fred, json!({ "type": "Customer" }));
    assert!(!customer.to_string().contains("ansp_eml"), "{customer}");
    assert!(!names(&customer["values"]).contains(&"contact_email".to_string()));
    assert_eq!(customer["withheld"]["values"][0]["count"], 1);
    // Invoices he may read, and a reminder sends the email without him reading it, so it's counted, not named.
    let invoice = map(&mut e, &fred, json!({ "type": "Invoice" }));
    let remind = named(&invoice["actions"], "send_reminder");
    assert_eq!(remind["sends"][0]["fields_withheld"], 1, "{remind}");
    assert!(!invoice.to_string().contains("contact_email"), "{invoice}");
    assert_eq!(named(&invoice["values"], "amount")["from"][0]["sql"], "betr_ct / 100.0");
}

#[test]
fn someone_who_may_not_look_after_the_model_gets_nothing_from_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let clara = f.actor(&mut e, "clara", "person", "internal", &["finance"], Some("clerk"));
    // Cleared for everything, but her role leaves Build off her rail, so the model isn't her job.
    let rosa = f.actor(&mut e, "rosa", "person", "restricted", &["finance"], Some("clerk"));
    let agent = f.actor(&mut e, "chaser", "agent", "restricted", &["finance"], None);
    let boss = f.actor(&mut e, "boss", "person", "restricted", &["finance"], None);
    // A model working for someone who may.
    let mut copilot = boss.clone();
    copilot.via = Some("copilot".to_string());

    for who in [&clara, &rosa, &agent, &copilot] {
        for args in [json!({}), json!({ "type": "Invoice" }), json!({ "type": "Customer" })] {
            let refused = e.call(who, "model_map", &args);
            assert_eq!(refused["error"], "not_a_model_manager", "{} {args}: {refused}", who.id);
            let text = refused.to_string();
            for secret in ["Customer", "Invoice", "kd_st", "rg_k", "transforms.invoices", "erp"] {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
        }
    }
    // Each refusal is on the record.
    assert_eq!(f.audited("clara"), vec![("refused".to_string(), Vec::new()); 3]);
    // Someone who may, the same moment, is answered.
    assert!(e.call(&boss, "model_map", &json!({})).get("error").is_none());
}

#[test]
fn the_catalog_names_each_types_icon_and_a_type_the_reader_cant_see_brings_none() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "person", "restricted", &["finance"], None);
    let olga = f.actor(&mut e, "olga", "person", "confidential", &[], Some("data"));
    let icons = |e: &mut Engine<'_>, actor: &Actor| -> Vec<(String, Value)> {
        let catalog = e.call(actor, "catalog", &json!({}));
        catalog["types"].as_array().unwrap_or_else(|| panic!("{catalog}")).iter().map(|t| (t["name"].as_str().unwrap().to_string(), t["icon"].clone())).collect()
    };
    let seen = icons(&mut e, &rosa);
    let of = |name: &str| seen.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no {name} in {seen:?}")).1.clone();
    // The model names each of its types' icons; Sepia's own types name none, and the screens draw their own.
    assert_eq!((of("Customer"), of("Order"), of("Invoice")), (json!("users"), json!("shopping_cart"), json!("file_invoice")));
    assert_eq!(of("Decision"), Value::Null);
    // Invoices are finance's: Olga isn't cleared for them, so neither the type nor its icon reaches her.
    let hers = icons(&mut e, &olga);
    assert!(hers.iter().all(|(n, _)| n != "Invoice"), "{hers:?}");
    assert!(hers.iter().any(|(n, icon)| n == "Customer" && icon == "users"), "{hers:?}");
}
