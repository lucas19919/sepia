//! Analysis, on the unseen sample's model, with rows written by hand: days to get paid by the
//! customer's segment, this quarter against last, over time, pivoted by city, and each number's records as a set. The
//! guard's cases are here too: a clerk's analysis or pivot neither shows nor counts what's above them, a measure they
//! can't read is withheld, an analysis whose question they can't read is withheld as a whole, on a board as anywhere,
//! and moving boards' shares to `sepia.shares` keeps who may see each board. Needs `docker compose up` in `deploy/`.
//!
//! Nord is in industry, Elb in wholesale, and Main is a key account, which is confidential, and so are its invoices.
//! Paid between 1 October and 1 December: Nord's in 40 and 30 days, Elb's in 60 and Main's in 80, and one of Nord's
//! that was cancelled. Paid between 1 July and 1 September: Nord's in 30 days, Elb's in 40 and Main's in 80. One of
//! Elb's isn't paid.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, dashboards};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, city, country, payment_terms_days, blocked, contact_email, segment) VALUES
    ('erp:1', 'erp', 1, 1, 1, '1', 'Nord Metall GmbH', 'Hamburg', 'DE', 30, false, 'ap@nord.example', 'industry'),
    ('erp:2', 'erp', 1, 1, 1, '2', 'Elb Handel KG', 'Hamburg', 'DE', 60, false, NULL, 'wholesale'),
    ('erp:3', 'erp', 2, 1, 1, '3', 'Main Logistik AG', 'Koeln', 'DE', 60, false, 'ap@main.example', 'key_accounts');
INSERT INTO objects."Invoice" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled, paid_on) VALUES
    ('erp:11', 'erp', 1, 1, 1, '11', '2026-09-01', '2026-10-01', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-11'),
    ('erp:12', 'erp', 1, 1, 1, '12', '2026-09-10', '2026-10-10', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-10'),
    ('erp:13', 'erp', 1, 1, 1, '13', '2026-10-01', '2026-10-15', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, true, '2026-10-05'),
    ('erp:21', 'erp', 1, 1, 1, '21', '2026-09-01', '2026-10-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-31'),
    ('erp:22', 'erp', 1, 1, 1, '22', '2026-10-01', '2026-11-30', 100.00, 'EUR', 0.00, 'EUR', 'EUR', 0, false, NULL),
    ('erp:31', 'erp', 2, 1, 1, '31', '2026-09-01', '2026-10-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-11-20'),
    ('erp:14', 'erp', 1, 1, 1, '14', '2026-06-01', '2026-07-01', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-07-01'),
    ('erp:23', 'erp', 1, 1, 1, '23', '2026-06-01', '2026-07-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-07-11'),
    ('erp:32', 'erp', 2, 1, 1, '32', '2026-06-01', '2026-07-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-08-20');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Invoice', 'customer', 'erp:11', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:12', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:13', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:14', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:21', 'Customer', 'erp:2'),
    ('Invoice', 'customer', 'erp:22', 'Customer', 'erp:2'),
    ('Invoice', 'customer', 'erp:23', 'Customer', 'erp:2'),
    ('Invoice', 'customer', 'erp:31', 'Customer', 'erp:3'),
    ('Invoice', 'customer', 'erp:32', 'Customer', 'erp:3');
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let model = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/ontology.yaml")).unwrap();
        let mail = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/connectors/mail.yaml")).unwrap();
        let compiled = compile_full(&Inputs { ontology: model, bindings: None, connectors: vec![("mail".to_string(), mail)] })
            .unwrap_or_else(|outcome| panic!("unseen's model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("analysis", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn person(&self, e: &mut Engine<'_>, id: &str, level: &str) -> Actor {
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &["finance".to_string()], None).unwrap();
        e.authenticate(&token).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

/// This quarter so far against the same days of the last one, by the customer's segment, by month.
fn question() -> Value {
    json!({
        "measure": "Invoice.days_to_get_paid",
        "by": "customer.segment",
        "period": { "from": "2026-10-01", "to": "2026-12-01" },
        "against": { "from": "2026-07-01", "to": "2026-09-01" },
        "over_time": { "step": "month", "from": "2026-07-01", "to": "2026-12-01" },
    })
}

fn near(value: &Value, expected: f64) -> bool {
    value.as_f64().is_some_and(|v| (v - expected).abs() < 0.01)
}

fn group<'v>(answer: &'v Value, key: &str) -> Option<&'v Value> {
    answer["groups"].as_array().unwrap().iter().find(|g| g["group"] == key)
}

/// How many records a cell's set holds for this person, read again the way Explore reads it.
fn opened(e: &mut Engine<'_>, actor: &Actor, set: &Value) -> i64 {
    let read = e.call(actor, "query", &json!({ "type": "Invoice", "filter": set, "limit": 50 }));
    read["total"].as_i64().unwrap_or_else(|| panic!("the set doesn't read: {read}"))
}

#[test]
fn days_to_get_paid_by_segment_this_quarter_against_last_with_each_cell_a_set() {
    let f = Fixture::new();
    let mut e = f.engine();
    let manager = f.person(&mut e, "ida", "confidential");
    let answer = e.call(&manager, "analysis", &question());
    assert_eq!(answer["counts_only_what_you_may_read"], true, "{answer}");
    assert_eq!(answer["unit"], "days");
    // A measure of how long something took goes over time by when it ended: the day the invoice was paid.
    assert_eq!(answer["dated_by"], "paid_on");
    assert!(answer["dates"].as_array().unwrap().iter().any(|d| d == "invoiced_on"), "{answer}");

    // The whole: four paid this quarter, the cancelled one counted as a record but not in the average.
    assert!(near(&answer["total"]["now"]["value"], 52.5), "{answer}");
    assert_eq!(answer["total"]["now"]["count"], 5);
    assert!(near(&answer["total"]["then"]["value"], 50.0), "{answer}");
    assert_eq!(answer["total"]["then"]["count"], 3);

    // By segment, slowest first.
    let groups: Vec<&str> = answer["groups"].as_array().unwrap().iter().map(|g| g["group"].as_str().unwrap()).collect();
    assert_eq!(groups, ["key_accounts", "wholesale", "industry"]);
    let wholesale = group(&answer, "wholesale").unwrap();
    assert!(near(&wholesale["now"]["value"], 60.0) && near(&wholesale["then"]["value"], 40.0), "{wholesale}");
    let industry = group(&answer, "industry").unwrap();
    assert!(near(&industry["now"]["value"], 35.0) && industry["now"]["count"] == 3, "{industry}");

    // Each number's records open as a set, and the set holds exactly the records the number counts.
    assert_eq!(opened(&mut e, &manager, &answer["total"]["now"]["set"]), 5);
    assert_eq!(opened(&mut e, &manager, &answer["total"]["then"]["set"]), 3);
    assert_eq!(opened(&mut e, &manager, &industry["now"]["set"]), 3);
    assert_eq!(opened(&mut e, &manager, &wholesale["then"]["set"]), 1);

    // Over time, by the month each was paid, for the whole and each segment, and each point is a set too.
    let total: Vec<(String, i64)> = answer["over_time"]["total"].as_array().unwrap().iter().map(|p| (p["at"].as_str().unwrap().to_string(), p["count"].as_i64().unwrap())).collect();
    assert_eq!(total, [("2026-07-01".to_string(), 2), ("2026-08-01".to_string(), 1), ("2026-10-01".to_string(), 4), ("2026-11-01".to_string(), 1)]);
    let october = &answer["over_time"]["total"][2];
    assert_eq!(opened(&mut e, &manager, &october["set"]), 4);
    let lines = answer["over_time"]["groups"].as_array().unwrap();
    assert_eq!(lines.len(), 3);
    let key = lines.iter().find(|l| l["group"] == "key_accounts").unwrap();
    assert_eq!(key["points"].as_array().unwrap().len(), 2, "{key}");

    // Without a breakdown or a comparison, it's one number for the period.
    let plain = e.call(&manager, "analysis", &json!({ "measure": "Invoice.days_to_get_paid", "period": { "from": "2026-10-01", "to": "2026-12-01" } }));
    assert!(near(&plain["total"]["now"]["value"], 52.5) && plain["total"].get("then").is_none() && plain.get("groups").is_none(), "{plain}");

    // Narrowed by a condition, the condition is part of every set.
    let narrowed = e.call(&manager, "analysis", &json!({ "measure": "Invoice.count", "filter": "customer.payment_terms_days == 60", "dated_by": "paid_on", "period": { "from": "2026-10-01", "to": "2026-12-01" } }));
    assert_eq!(narrowed["total"]["now"]["value"], 2, "{narrowed}");
    assert!(narrowed["total"]["now"]["set"].as_str().unwrap().contains("payment_terms_days == 60"), "{narrowed}");
    assert_eq!(opened(&mut e, &manager, &narrowed["total"]["now"]["set"]), 2);

    // A period with nothing in it gives the measure over nothing: no average, and a count of none.
    let quiet = json!({ "from": "2025-01-01", "to": "2025-02-01" });
    let none = e.call(&manager, "analysis", &json!({ "measure": "Invoice.days_to_get_paid", "period": quiet }));
    assert!(none["total"]["now"]["value"].is_null() && none["total"]["now"]["count"] == 0, "{none}");
    let none = e.call(&manager, "analysis", &json!({ "measure": "Invoice.overdue_count", "period": quiet, "dated_by": "paid_on" }));
    assert_eq!(none["total"]["now"]["value"], 0, "{none}");

    // Every read is on the record.
    let logged: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'ida' AND tool = 'analysis'", &[]).unwrap().get(0);
    assert_eq!(logged, 5);
}

#[test]
fn a_clerks_analysis_neither_shows_nor_counts_the_key_accounts_above_them() {
    let f = Fixture::new();
    let mut e = f.engine();
    let clerk = f.person(&mut e, "dana", "internal");
    let answer = e.call(&clerk, "analysis", &question());
    // In totals: only what they may read.
    assert!(near(&answer["total"]["now"]["value"], 130.0 / 3.0), "{answer}");
    assert_eq!(answer["total"]["now"]["count"], 4);
    assert!(near(&answer["total"]["then"]["value"], 35.0), "{answer}");
    assert_eq!(answer["total"]["then"]["count"], 2);
    // In cells: there's no key accounts' group, and nothing of Main's.
    let groups: Vec<&str> = answer["groups"].as_array().unwrap().iter().map(|g| g["group"].as_str().unwrap()).collect();
    assert_eq!(groups, ["wholesale", "industry"]);
    let text = answer.to_string();
    for hidden in ["key_accounts", "erp:3", "erp:31", "erp:32", "Main"] {
        assert!(!text.contains(hidden), "{hidden} is in {text}");
    }
    // Over time, August and November held only key accounts' invoices, so for the clerk they hold nothing.
    let months: Vec<&str> = answer["over_time"]["total"].as_array().unwrap().iter().map(|p| p["at"].as_str().unwrap()).collect();
    assert_eq!(months, ["2026-07-01", "2026-10-01"]);
    // In the sets a cell opens: only their records, and the same set as the manager's reads less for them.
    assert_eq!(opened(&mut e, &clerk, &answer["total"]["now"]["set"]), 4);
    let manager = f.person(&mut e, "ida", "confidential");
    let theirs = e.call(&manager, "analysis", &question());
    assert_eq!(opened(&mut e, &clerk, &theirs["total"]["now"]["set"]), 4);
    assert_eq!(opened(&mut e, &clerk, &group(&theirs, "key_accounts").unwrap()["now"]["set"]), 0);
}

#[test]
fn a_record_whose_group_lies_in_a_record_above_the_reader_is_counted_as_withheld() {
    let f = Fixture::new();
    // An invoice the clerk may read, billed to the key account they may not.
    f.client()
        .batch_execute(
            "INSERT INTO objects.\"Invoice\" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled, paid_on)
             VALUES ('erp:33', 'erp', 1, 1, 1, '33', '2026-10-01', '2026-10-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-20');
             INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ('Invoice', 'customer', 'erp:33', 'Customer', 'erp:3');",
        )
        .unwrap();
    let mut e = f.engine();
    let clerk = f.person(&mut e, "dana", "internal");
    for by in ["customer.segment", "customer"] {
        let answer = e.call(&clerk, "analysis", &json!({ "measure": "Invoice.count", "by": by, "period": { "from": "2026-10-01", "to": "2026-12-01" } }));
        let withheld = answer["groups"].as_array().unwrap().iter().find(|g| g["group"] == json!({ "withheld": true })).unwrap_or_else(|| panic!("{answer}"));
        assert_eq!(withheld["now"]["count"], 1, "{answer}");
        // It can't be opened, because its condition would name what they can't read.
        assert!(withheld["now"]["set"].is_null(), "{withheld}");
        let text = answer.to_string();
        assert!(!text.contains("key_accounts") && !text.contains("erp:3\"") && !text.contains("Main"), "{text}");
    }
}

#[test]
fn a_measure_the_reader_cant_read_shows_as_withheld() {
    let f = Fixture::new();
    let mut e = f.engine();
    let clerk = f.person(&mut e, "dana", "internal");
    let manager = f.person(&mut e, "ida", "confidential");
    // How many customers reminders can go to reads their contacts, which only finance at confidential reads.
    let theirs = e.call(&clerk, "analysis", &json!({ "measure": "Customer.with_reminder_contact" }));
    assert_eq!(theirs["withheld"], true, "{theirs}");
    assert_eq!(theirs["needs"], json!({ "level": "confidential", "compartments": ["finance"] }));
    assert!(theirs.get("total").is_none(), "{theirs}");
    let mine = e.call(&manager, "analysis", &json!({ "measure": "Customer.with_reminder_contact" }));
    assert_eq!(mine["total"]["now"]["value"], 2, "{mine}");

    // On the front page's list, it's there for the clerk, withheld, with what it needs and nothing of what it means.
    let listed = e.call(&clerk, "measures", &json!({}));
    let customer = listed["types"].as_array().unwrap().iter().find(|t| t["type"] == "Customer").unwrap();
    let measure = customer["measures"].as_array().unwrap().iter().find(|m| m["name"] == "with_reminder_contact").unwrap();
    assert_eq!(measure["withheld"], true);
    assert!(measure.get("meaning").is_none(), "{measure}");
    let invoice = listed["types"].as_array().unwrap().iter().find(|t| t["type"] == "Invoice").unwrap();
    let days = invoice["measures"].as_array().unwrap().iter().find(|m| m["name"] == "days_to_get_paid").unwrap();
    assert_eq!(days["dated_by"], "paid_on");
    assert!(invoice["measures"].as_array().unwrap().iter().any(|m| m["name"] == "count"), "{invoice}");
    // A type they can't read isn't named at all.
    let outsider = actors::add(&mut f.client(), &f.compiled.ontology, "olaf", "person", "internal", &[], None).unwrap();
    let outsider = e.authenticate(&outsider).unwrap();
    let listed = e.call(&outsider, "measures", &json!({}));
    assert!(!listed.to_string().contains("Invoice"), "{listed}");
    assert_eq!(e.call(&outsider, "analysis", &json!({ "measure": "Invoice.days_to_get_paid" }))["error"], "unknown_metric");
}

#[test]
fn a_shared_analysis_with_a_condition_the_viewer_cant_read_shows_as_withheld() {
    let f = Fixture::new();
    let mut e = f.engine();
    let clerk = f.person(&mut e, "dana", "internal");
    let manager = f.person(&mut e, "ida", "confidential");
    // A manager's analysis of customers with a contact, and one narrowed to a key account by name, each sent to a clerk
    // as its address.
    let on_contacts = json!({ "measure": "Invoice.count", "filter": "customer.contact_email != null", "period": { "from": "2026-10-01", "to": "2026-12-01" } });
    let on_main = json!({ "measure": "Invoice.count", "filter": "customer == record(\"Customer/erp:3\")" });
    let broken_down = json!({ "measure": "Invoice.count", "by": "customer.contact_email" });
    for question in [&on_contacts, &on_main, &broken_down] {
        let mine = e.call(&manager, "analysis", question);
        assert!(mine["total"]["now"]["value"].is_number(), "{mine}");
        let theirs = e.call(&clerk, "analysis", question);
        assert_eq!(theirs["withheld"], true, "{theirs}");
        assert_eq!(theirs["question_withheld"], true);
        // Nothing of what it asks or gives: no number, no group, no set.
        assert!(theirs.get("total").is_none() && theirs.get("groups").is_none() && theirs.get("meaning").is_none(), "{theirs}");
    }
    // A question they can read runs at their own clearance: Elb's three, and not Main's two.
    let question = json!({ "measure": "Invoice.count", "filter": "customer.payment_terms_days == 60" });
    assert_eq!(e.call(&manager, "analysis", &question)["total"]["now"]["value"], 5);
    let theirs = e.call(&clerk, "analysis", &question);
    assert_eq!(theirs["total"]["now"]["value"], 3, "{theirs}");
}

#[test]
fn an_analysis_opened_lately_is_read_again_and_one_the_reader_cant_read_now_is_left_out() {
    let f = Fixture::new();
    let mut e = f.engine();
    let token = actors::add(&mut f.client(), &f.compiled.ontology, "dana", "person", "internal", &["finance".to_string()], None).unwrap();
    let clerk = e.authenticate(&token).unwrap();
    let mut opened = question();
    opened["ui"] = json!({ "measure": "Invoice.days_to_get_paid", "by": "customer.segment", "period": "this_quarter", "against": "same_days" });
    e.call(&clerk, "analysis", &opened);
    // A card on the front page reads too, but sends no `ui`, so it isn't something they opened.
    e.call(&clerk, "analysis", &json!({ "measure": "Invoice.overdue_count" }));
    let lately = e.call(&clerk, "lately", &json!({}));
    let analyses = lately["analyses"].as_array().unwrap();
    assert_eq!(analyses.len(), 1, "{lately}");
    assert_eq!(analyses[0]["ui"]["by"], "customer.segment");

    // Out of finance now, they can't read invoices, so it's no longer there.
    f.client().execute("UPDATE sepia.actors SET compartments = '{}' WHERE id = 'dana'", &[]).unwrap();
    let clerk = e.authenticate(&token).unwrap();
    assert_eq!(e.call(&clerk, "lately", &json!({}))["analyses"], json!([]));
}

/// Invoices paid this quarter, by the customer's segment and across their city.
fn pivot() -> Value {
    json!({
        "measure": "Invoice.count",
        "by": "customer.segment",
        "across": "customer.city",
        "dated_by": "paid_on",
        "period": { "from": "2026-10-01", "to": "2026-12-01" },
    })
}

fn row<'v>(pivot: &'v Value, key: &Value) -> &'v Value {
    pivot["rows"].as_array().unwrap().iter().find(|r| &r["group"] == key).unwrap_or_else(|| panic!("no row {key} in {pivot}"))
}

fn column_at(pivot: &Value, key: &Value) -> usize {
    pivot["columns"].as_array().unwrap().iter().position(|c| &c["group"] == key).unwrap_or_else(|| panic!("no column {key} in {pivot}"))
}

#[test]
fn a_clerks_pivot_counts_nothing_above_them_in_cells_or_totals() {
    let f = Fixture::new();
    // An invoice the clerk may read, billed to the key account they may not.
    f.client()
        .batch_execute(
            "INSERT INTO objects.\"Invoice\" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled, paid_on)
             VALUES ('erp:33', 'erp', 1, 1, 1, '33', '2026-10-01', '2026-10-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-20');
             INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ('Invoice', 'customer', 'erp:33', 'Customer', 'erp:3');",
        )
        .unwrap();
    let mut e = f.engine();
    let clerk = f.person(&mut e, "dana", "internal");
    let answer = e.call(&clerk, "analysis", &pivot());
    let p = &answer["pivot"];
    // Main's own invoices aren't counted anywhere. The one billed to Main that the clerk may read is counted, in a row
    // and a column that are withheld, since its segment and city lie in Main, and it can't be opened.
    let hidden = json!({ "withheld": true });
    let withheld = row(p, &hidden);
    let at = column_at(p, &hidden);
    assert_eq!(withheld["cells"][at]["count"], 1, "{p}");
    assert!(withheld["cells"][at]["set"].is_null() && withheld["total"]["set"].is_null() && p["columns"][at]["total"]["set"].is_null(), "{p}");
    assert_eq!(row(p, &json!("industry"))["cells"][column_at(p, &json!("Hamburg"))]["count"], 3);
    // In totals: four of Nord's and Elb's, and the one withheld, and every row and column adds up to that.
    assert_eq!(answer["total"]["now"]["count"], 5);
    let cells_sum: i64 = p["rows"].as_array().unwrap().iter().flat_map(|r| r["cells"].as_array().unwrap().iter()).map(|c| c["count"].as_i64().unwrap()).sum();
    let columns_sum: i64 = p["columns"].as_array().unwrap().iter().map(|c| c["total"]["count"].as_i64().unwrap()).sum();
    assert_eq!((cells_sum, columns_sum), (5, 5), "{p}");
    assert_eq!((p["rows_total"].as_i64(), p["columns_total"].as_i64()), (Some(3), Some(2)), "{p}");
    let text = answer.to_string();
    for hidden in ["key_accounts", "Koeln", "erp:3\"", "erp:31", "Main"] {
        assert!(!text.contains(hidden), "{hidden} is in {text}");
    }
    // Opened, a cell of the manager's pivot holds nothing above the clerk.
    let manager = f.person(&mut e, "ida", "confidential");
    let theirs = e.call(&manager, "analysis", &pivot());
    let koeln = column_at(&theirs["pivot"], &json!("Koeln"));
    assert_eq!(opened(&mut e, &clerk, &row(&theirs["pivot"], &json!("key_accounts"))["cells"][koeln]["set"]), 0);
}

/// A board of the manager's, shared with the clerk, with an analysis on it for each of `widgets`.
fn board_with(e: &mut Engine<'_>, manager: &Actor, widgets: &[(&str, Value)]) -> (String, Vec<i64>) {
    let made = dashboards::create(e, manager, &json!({ "title": "Getting paid" }));
    let board = made["id"].as_i64().unwrap_or_else(|| panic!("{made}"));
    let mut ids = Vec::new();
    for (kind, args) in widgets {
        let pinned = dashboards::pin(e, manager, &json!({ "dashboard": board, "title": format!("Ida's {kind}"), "kind": kind, "source": { "tool": "analysis", "args": args } }));
        ids.push(pinned["pinned"].as_i64().unwrap_or_else(|| panic!("{kind}: {pinned}")));
    }
    let shared = e.call(manager, "share", &json!({ "board": board, "person": "dana" }));
    assert_eq!(shared["shares"][0]["person"], "dana", "{shared}");
    (board.to_string(), ids)
}

#[test]
fn an_analysis_on_a_board_is_read_at_each_viewers_clearance_and_withheld_whole_if_it_asks_what_they_cant_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let manager = f.person(&mut e, "ida", "confidential");
    let clerk = f.person(&mut e, "dana", "internal");
    let mut by_segment = question();
    by_segment["ui"] = json!({ "measure": "Invoice.days_to_get_paid", "by": "customer.segment", "view": "table" });
    let mut on_terms = pivot();
    on_terms["filter"] = json!("customer.payment_terms_days >= 30");
    let on_contacts = json!({ "measure": "Invoice.count", "filter": "customer.contact_email != null", "period": "this_quarter" });
    let mut noted = pivot();
    noted["ui"] = json!({ "measure": "Invoice.count", "note": "Main pays late" });
    let named = json!({ "measure": "Invoice.count", "period": "last_12_months", "against": "previous" });
    let mut over_time = question();
    over_time["over_time"] = json!({ "step": "month" });
    let (board, ids) = board_with(
        &mut e,
        &manager,
        &[("table", by_segment), ("table", on_terms), ("number", on_contacts), ("table", noted), ("number", named), ("line", over_time)],
    );

    // The manager sees every one, as written.
    let hers = dashboards::read(&mut e, &manager, &board, None);
    let charts = hers["charts"].as_array().unwrap();
    assert!(charts.iter().all(|c| c.get("withheld").is_none() && c["result"].get("error").is_none()), "{hers}");
    assert_eq!(charts[1]["result"]["pivot"]["rows_total"], 3, "{hers}");

    let theirs = dashboards::read(&mut e, &clerk, &board, None);
    let charts = theirs["charts"].as_array().unwrap();
    // Its conditions show as written and it's read at the clerk's clearance: no key accounts, in cells or totals.
    assert_eq!(charts[0]["source"]["args"]["by"], "customer.segment", "{theirs}");
    assert_eq!(charts[0]["title"], "Days to get paid of invoice, by segment");
    assert_eq!(charts[0]["result"]["total"]["now"]["count"], 4, "{theirs}");
    assert_eq!(charts[1]["source"]["args"]["filter"], "customer.payment_terms_days >= 30");
    assert_eq!(charts[1]["result"]["pivot"]["rows_total"], 2, "{theirs}");
    assert_eq!(charts[1]["result"]["total"]["now"]["count"], 4, "{theirs}");
    // A named period is worked out from today, so the analysis stays the same one from day to day.
    let named = &charts[4]["result"];
    assert!(named["period"]["from"].is_string() && named["against"]["to"] == named["period"]["from"], "{theirs}");
    assert!(charts[5]["result"]["over_time"]["total"].is_array(), "{theirs}");
    // One whose condition names what the clerk can't read is withheld whole, and so is one carrying words of its
    // writer's that aren't an analysis's.
    for at in [2, 3] {
        assert_eq!(charts[at]["withheld"], true, "{theirs}");
        assert_eq!(charts[at]["title"], dashboards::WITHHELD_TITLE);
        assert!(charts[at].get("source").is_none() && charts[at].get("result").is_none(), "{theirs}");
        assert_eq!(dashboards::widget(&mut e, &clerk, ids[at], None)["error"], "withheld");
        assert_eq!(e.call(&clerk, "export", &json!({ "widget": ids[at] }))["error"], "withheld");
    }
    let text = theirs.to_string();
    for hidden in ["contact_email", "Main pays late", "key_accounts", "Koeln", "Ida's"] {
        assert!(!text.contains(hidden), "{hidden} is in {text}");
    }
    // Read on its own or exported, the one they may read counts only what they may read too.
    assert_eq!(dashboards::widget(&mut e, &clerk, ids[1], None)["result"]["total"]["now"]["count"], 4);
    let exported = e.call(&clerk, "export", &json!({ "widget": ids[1] }));
    assert_eq!(exported["result"]["total"]["now"]["count"], 4, "{exported}");
}

#[test]
fn boards_shares_moved_to_sepia_shares_keep_who_may_see_and_change_each_board() {
    let f = Fixture::new();
    let mut e = f.engine();
    let ana = f.person(&mut e, "ana", "confidential");
    let people: Vec<Actor> = ["ben", "cara", "dan", "eve"].iter().map(|id| f.person(&mut e, id, "internal")).collect();
    let mut boards = Vec::new();
    for title in ["Shared with Ben", "Shared with a team", "Not shared", "Ben may change it"] {
        boards.push(dashboards::create(&mut e, &ana, &json!({ "title": title }))["id"].as_i64().unwrap());
    }
    // Shares as they were kept before: in `sepia.dashboard_shares`. Cara is in the team, and Eve is in it and shared
    // with on her own too.
    f.client()
        .batch_execute(&format!(
            "DELETE FROM sepia.shares WHERE kind = 'board';
             INSERT INTO sepia.teams (id, name) VALUES ('ops', 'Ops');
             INSERT INTO sepia.team_members (team_id, person) VALUES ('ops', 'cara'), ('ops', 'eve');
             INSERT INTO sepia.dashboard_shares (dashboard_id, person, team_id, can_edit) VALUES
                 ({0}, 'ben', NULL, false), ({1}, NULL, 'ops', true), ({1}, 'eve', NULL, false), ({2}, 'ben', NULL, true);",
            boards[0], boards[1], boards[3]
        ))
        .unwrap();
    // Who saw and could change each board, read the way boards were read before.
    let before = |client: &mut Client, person: &str, board: i64| -> Option<bool> {
        client
            .query_opt(
                "SELECT COALESCE(bool_or(s.can_edit), false) FROM sepia.dashboards d
                 LEFT JOIN sepia.dashboard_shares s ON s.dashboard_id = d.id
                      AND (s.person = $2 OR s.team_id IN (SELECT team_id FROM sepia.team_members WHERE person = $2))
                 WHERE d.id = $1 GROUP BY d.id, d.owner HAVING d.owner = $2 OR count(s.id) > 0",
                &[&board, &person],
            )
            .unwrap()
            .map(|r| r.get(0))
    };
    let mut client = f.client();
    let was: Vec<Vec<Option<bool>>> = people.iter().map(|p| boards.iter().map(|b| before(&mut client, &p.id, *b)).collect()).collect();
    assert_eq!(was[0], [Some(false), None, None, Some(true)]);
    assert_eq!(was[1], [None, Some(true), None, None]);
    assert_eq!(was[3], [None, Some(true), None, None]);

    // The migration, run on a store that has them. Run once more, it copies nothing twice.
    let migration = sepia_schema::MIGRATIONS.iter().find(|m| m.name == "board_shares").unwrap();
    client.batch_execute(migration.sql).unwrap();
    let copied: i64 = client.query_one("SELECT count(*) FROM sepia.shares WHERE kind = 'board'", &[]).unwrap().get(0);
    client.batch_execute(migration.sql).unwrap();
    let again: i64 = client.query_one("SELECT count(*) FROM sepia.shares WHERE kind = 'board'", &[]).unwrap().get(0);
    assert_eq!((copied, again), (4, 4));

    // Each person now sees exactly the boards they saw, and may change exactly those they could, by every way in.
    for (person, was) in people.iter().zip(&was) {
        let listed = dashboards::list(&mut e, person);
        for (board, was) in boards.iter().zip(was) {
            let read = dashboards::layout(&mut e, person, &board.to_string(), None);
            let now = read.get("error").is_none().then(|| read["can_edit"].as_bool().unwrap());
            assert_eq!(&now, was, "{} on board {board}: {read}", person.id);
            let in_list = listed["dashboards"].as_array().unwrap().iter().any(|d| d["id"] == *board);
            assert_eq!(in_list, was.is_some(), "{} on board {board}: {listed}", person.id);
        }
    }
    // Ana still sees who each is shared with, and stopping one share takes only that one away.
    let shared = dashboards::layout(&mut e, &ana, &boards[1].to_string(), None);
    assert_eq!(shared["shares"].as_array().unwrap().len(), 2, "{shared}");
    let eve_share = shared["shares"].as_array().unwrap().iter().find(|s| s["person"] == "eve").unwrap()["id"].as_i64().unwrap();
    assert_eq!(e.call(&ana, "share", &json!({ "board": boards[1], "remove": eve_share }))["removed"], eve_share);
    assert_eq!(dashboards::layout(&mut e, &people[3], &boards[1].to_string(), None)["can_edit"], true, "Eve is still in the team");
    // A board deleted takes its shares with it.
    assert!(dashboards::remove(&mut e, &ana, &boards[0].to_string()).get("error").is_none());
    let left: i64 = client.query_one("SELECT count(*) FROM sepia.shares WHERE kind = 'board' AND item = $1", &[&boards[0]]).unwrap().get(0);
    assert_eq!(left, 0);
}
