//! The dossier as of a date, on the unseen sample's model, with rows written by hand so each case can say what stood
//! when. Needs `docker compose up` in `deploy/`.
//!
//! Invoice 500925 was read last Tuesday a week before: nothing paid, at its first reminder, and overdue. The guard's
//! own cases, a record above the reader then and a value they can't read now, are in `guard.rs`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const INVOICE: &str = "Invoice/erp:500925";

/// Noon last Tuesday, a time well inside the week before this one.
const LAST_TUESDAY: &str = "date_trunc('week', now()) - interval '6 days' + interval '12 hours'";

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, city, country, payment_terms_days, blocked) VALUES
    ('erp:10095', 'erp', 1, 1, 1, '10095', 'Hansa Antrieb AG', 'Hamburg', 'DE', 30, false);
INSERT INTO objects."Order" (_id, _source, _level, _first_sync, _last_change, order_number, status, ordered_on) VALUES
    ('erp:1', 'erp', 1, 1, 1, '1', 'delivered', '2026-08-20');
INSERT INTO objects."Invoice" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled) VALUES
    ('erp:500925', 'erp', 1, 1, 1, '500925', '2026-09-01', '2026-10-01', 1200.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false);
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Invoice', 'customer', 'erp:500925', 'Customer', 'erp:10095'),
    ('Invoice', 'order', 'erp:500925', 'Order', 'erp:1'),
    ('Order', 'customer', 'erp:1', 'Customer', 'erp:10095');
INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source) VALUES
    (1, 'Customer', 'erp:10095', 'name', NULL, '"Hansa Antrieb AG"', 'erp'),
    (1, 'Invoice', 'erp:500925', 'invoice_number', NULL, '"500925"', 'erp'),
    (1, 'Invoice', 'erp:500925', 'invoiced_on', NULL, '"2026-09-01"', 'erp'),
    (1, 'Invoice', 'erp:500925', 'due_date', NULL, '"2026-10-01"', 'erp'),
    (1, 'Invoice', 'erp:500925', 'amount', NULL, '{"amount": 1200.00, "currency": "EUR"}', 'erp'),
    (1, 'Invoice', 'erp:500925', 'paid', NULL, '{"amount": 0.00, "currency": "EUR"}', 'erp'),
    (1, 'Invoice', 'erp:500925', 'currency', NULL, '"EUR"', 'erp'),
    (1, 'Invoice', 'erp:500925', 'dunning_level', NULL, '1', 'erp'),
    (1, 'Invoice', 'erp:500925', 'cancelled', NULL, 'false', 'erp'),
    (1, 'Invoice', 'erp:500925', 'link:customer', NULL, '"erp:10095"', 'erp'),
    (1, 'Invoice', 'erp:500925', 'link:order', NULL, '"erp:1"', 'erp');
INSERT INTO sepia.flags (object_type, object_id, kind, rule, severity, level, compartments, opened_at)
    SELECT 'Invoice', 'erp:500925', 'rule', 'overdue', 'medium', 1, '{finance}', started_at FROM sepia.syncs WHERE id = 1;
"#;

/// The first sync was a week before last Tuesday. It's set on each test's copy, since the template it's copied from is
/// kept between runs.
const FIRST_READ: &str = "UPDATE sepia.syncs SET started_at = {last_tuesday} - interval '7 days' WHERE id = 1;
    UPDATE sepia.flags SET opened_at = (SELECT started_at FROM sepia.syncs WHERE id = 1);";

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let model = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/ontology.yaml")).unwrap();
        // Its reminder calls the mail system, so the mail profile comes with it.
        let mail = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/connectors/mail.yaml")).unwrap();
        let compiled = compile_full(&Inputs { ontology: model, bindings: None, connectors: vec![("mail".to_string(), mail)] })
            .unwrap_or_else(|outcome| panic!("unseen's model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("past", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Client::connect(&dsn, NoTls).unwrap().batch_execute(&FIRST_READ.replace("{last_tuesday}", LAST_TUESDAY)).unwrap();
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, engine: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &compartments, None).unwrap();
        engine.authenticate(&token).unwrap()
    }

    /// The customer pays the invoice in full at a time, written as SQL, and a second reminder goes out: the sync that
    /// read it records both, and the overdue signal closes.
    fn pay(&self, at: &str) {
        self.client()
            .batch_execute(&format!(
                "INSERT INTO sepia.syncs (version, started_at) VALUES ('{version}', {at});
                 INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source) VALUES
                     (currval('sepia.syncs_id_seq'), 'Invoice', 'erp:500925', 'paid', '{{\"amount\": 0.00, \"currency\": \"EUR\"}}', '{{\"amount\": 1200.00, \"currency\": \"EUR\"}}', 'erp'),
                     (currval('sepia.syncs_id_seq'), 'Invoice', 'erp:500925', 'dunning_level', '1', '2', 'erp');
                 UPDATE objects.\"Invoice\" SET paid__amount = 1200.00, dunning_level = 2 WHERE _id = 'erp:500925';
                 UPDATE sepia.flags SET closed_at = (SELECT started_at FROM sepia.syncs ORDER BY id DESC LIMIT 1) WHERE object_id = 'erp:500925';",
                version = self.compiled.version,
            ))
            .unwrap();
    }

    fn time(&self, sql: &str) -> String {
        self.client().query_one(&format!("SELECT ({sql})::text"), &[]).unwrap().get(0)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn read(e: &mut Engine<'_>, actor: &Actor, args: Value) -> Value {
    let seen = e.call(actor, "read", &args);
    assert!(seen.get("error").is_none(), "{seen}");
    seen
}

fn value<'v>(seen: &'v Value, name: &str) -> &'v Value {
    let values = seen["values"]["values"].as_array().unwrap_or_else(|| panic!("no values: {seen}"));
    &values.iter().find(|v| v["name"] == name).unwrap_or_else(|| panic!("no {name} in {seen}"))["value"]
}

#[test]
fn an_invoice_as_of_last_tuesday_shows_its_values_and_signals_as_they_were() {
    let f = Fixture::new();
    f.pay(&format!("{LAST_TUESDAY} + interval '1 day'"));
    let mut e = f.engine();
    let finance = f.actor(&mut e, "fiona", "person", "internal", &["finance"]);
    let tuesday = f.time(LAST_TUESDAY);

    // Today it's paid, at its second reminder, and nothing is open on it.
    let now = read(&mut e, &finance, json!({ "object": INVOICE }));
    assert_eq!(value(&now, "paid")["amount"].as_f64(), Some(1200.0), "{}", now["values"]);
    assert_eq!(value(&now, "dunning_level"), 2);
    assert_eq!(now["signals"]["open"], json!([]), "{}", now["signals"]);
    assert_eq!(now["signals"]["past"][0]["rule"], "overdue");
    assert!(now.get("as_of").is_none());

    // Last Tuesday, nothing was paid, it was at its first reminder, and it was overdue.
    let then = read(&mut e, &finance, json!({ "object": INVOICE, "as_of": tuesday }));
    assert_eq!(then["as_of"], json!(tuesday));
    assert_eq!(value(&then, "paid")["amount"].as_f64(), Some(0.0), "{}", then["values"]);
    assert_eq!(value(&then, "dunning_level"), 1);
    assert_eq!(value(&then, "amount")["amount"].as_f64(), Some(1200.0));
    assert_eq!(then["identity"]["title"], "500925");
    // Its key values are worked out from what it held then: owing all of it, and overdue.
    assert_eq!(then["identity"]["key_values"]["outstanding"]["amount"].as_f64(), Some(1200.0), "{}", then["identity"]);
    assert_eq!(then["identity"]["key_values"]["is_overdue"], true);
    let open = then["signals"]["open"].as_array().unwrap();
    assert_eq!(open.len(), 1, "{}", then["signals"]);
    assert_eq!((open[0]["rule"].clone(), open[0]["part"].clone()), (json!("overdue"), json!("Invoice/erp:500925#signals.overdue")));
    assert_eq!(then["signals"]["past"], json!([]));
    // The timeline stops then: its first values and the signal opening, not the payment.
    let events = then["history"]["events"].as_array().unwrap();
    assert!(events.iter().any(|ev| ev["kind"] == "signal_opened"), "{events:?}");
    assert!(!events.iter().any(|ev| ev["kind"] == "signal_closed" || ev["to"] == 2), "{events:?}");
    assert!(events.iter().all(|ev| ev["at"].as_str().unwrap() <= tuesday.as_str()), "{events:?}");
    let paid = then["values"]["values"].as_array().unwrap().iter().find(|v| v["name"] == "paid").unwrap();
    assert_eq!(paid["first_read"], true, "{paid}");
    // The links it had then come from the history. Its measures and actions are today's, and say so.
    for link in then["links"]["links"].as_array().unwrap() {
        assert_eq!(link["shows"], "then", "{link}");
        assert_eq!(link["count"], 1, "{link}");
    }
    assert_eq!(then["measures"]["shows"], "today");
    assert_eq!(then["actions"]["shows"], "today");

    // Before it was first read, there was nothing to show. Someone who can't read invoices sees nothing either way.
    let before = e.call(&finance, "read", &json!({ "object": INVOICE, "as_of": f.time(&format!("{LAST_TUESDAY} - interval '30 days'")) }));
    assert_eq!(before["error"], "not_then", "{before}");
    let clerk = f.actor(&mut e, "clara", "person", "internal", &[]);
    assert_eq!(e.call(&clerk, "read", &json!({ "object": INVOICE, "as_of": tuesday }))["error"], "not_found");
    assert_eq!(e.call(&clerk, "read", &json!({ "object": "Invoice/erp:404", "as_of": tuesday }))["error"], "not_found");
}
