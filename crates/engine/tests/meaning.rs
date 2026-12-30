//! Search by meaning, with rows written by hand, so each case can say what each clearance must find. It
//! runs the real local model. Needs `docker compose up` in `deploy/`, and `py -3 deploy/get_model.py`.
//!
//! The fixture holds a firm the buyer can't see, Aegis, whose work is military. Order O2 is readable by the
//! buyer but placed with Aegis, so finding that order must not reveal who it's with.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [procurement, finance]
object_types:
  Supplier:
    meaning: "A firm we buy parts from."
    aliases: [vendor]
    title: name
    properties:
      name: { type: string, required: true, search: semantic, meaning: "Its name." }
      code: { type: string, search: exact, meaning: "Our code for it." }
      on_watch: { type: boolean, meaning: "It's on the watch list." }
      credit_note: { type: string, search: semantic, meaning: "Why finance is worried about this firm's ability to pay." }
      rating: { type: integer, meaning: "Our private rating of how well this firm delivers." }
    security:
      read: { level: internal, compartments: [procurement] }
      properties:
        credit_note: { level: confidential, compartments: [finance] }
        rating: { level: confidential, compartments: [finance] }
      raise:
        - when: "on_watch"
          to: confidential
  Part:
    meaning: "Something we buy or make."
    title: name
    properties:
      name: { type: string, required: true, search: semantic, meaning: "Its name." }
    security:
      read: { level: public }
  Order:
    meaning: "An order placed with one supplier."
    title: number
    properties:
      number: { type: string, search: exact, required: true, meaning: "Its number." }
      purpose: { type: string, search: semantic, meaning: "What the order is for." }
    links:
      supplier: { to: Supplier, cardinality: one, inverse: orders, meaning: "Who it's with." }
      part: { to: Part, cardinality: one, inverse: orders, meaning: "What it buys." }
    functions:
      supplier_rating: { returns: integer, expression: "supplier.rating", meaning: "How well the supplier of this order delivers." }
    security:
      read: { level: internal, compartments: [procurement] }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Supplier" (_id, _level, _first_sync, _last_change, name, code, on_watch, credit_note, rating) VALUES
    ('s1', 1, 1, 1, 'Sunrise Bakery Supplies', 'B-1', false, 'They have missed three loan repayments this year', 5),
    ('s2', 2, 1, 1, 'Aegis Military Defence Systems', 'A-2', true, NULL, 1),
    ('s3', 1, 1, 1, 'Riverside Timber Merchants', 'T-3', false, NULL, 3);
INSERT INTO objects."Part" (_id, _level, _first_sync, _last_change, name) VALUES
    ('p1', 0, 1, 1, 'Bicycle chain'),
    ('p2', 0, 1, 1, 'Office chair'),
    ('p3', 0, 1, 1, 'Wheat flour');
INSERT INTO objects."Order" (_id, _level, _first_sync, _last_change, number, purpose) VALUES
    ('o1', 1, 1, 1, 'ORD-1', 'Restocking flour for the canteen kitchen'),
    ('o2', 1, 1, 1, 'ORD-2', 'Replacement parts for the warehouse');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Order', 'supplier', 'o1', 'Supplier', 's1'),
    ('Order', 'supplier', 'o2', 'Supplier', 's2'),
    ('Order', 'part', 'o1', 'Part', 'p3');
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let compiled = compile_full(&Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() })
            .unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("meaning", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn };
        let built = f.index();
        assert!(built.get("problem").is_none(), "{built}");
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn index(&self) -> Value {
        sepia_search::index::update(&mut self.client(), &self.compiled).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, engine: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "agent", level, &compartments, None).unwrap();
        engine.authenticate(&token).unwrap()
    }

    fn viewer(&self, e: &mut Engine<'_>) -> Actor {
        self.actor(e, "viewer", "public", &[])
    }

    fn buyer(&self, e: &mut Engine<'_>) -> Actor {
        self.actor(e, "buyer", "internal", &["procurement"])
    }

    fn controller(&self, e: &mut Engine<'_>) -> Actor {
        self.actor(e, "controller", "confidential", &["procurement", "finance"])
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn found(e: &mut Engine<'_>, actor: &Actor, query: &str) -> Vec<String> {
    let seen = e.call(actor, "search", &json!({ "query": query }));
    seen["results"].as_array().unwrap_or_else(|| panic!("{seen}")).iter().map(|r| r["object"].as_str().unwrap().to_string()).collect()
}

fn first_of<'a>(results: &'a [String], kind: &str) -> Option<&'a String> {
    results.iter().find(|r| r.starts_with(kind))
}

#[test]
fn records_are_found_by_what_they_mean() {
    let f = Fixture::new();
    let mut e = f.engine();
    let viewer = f.viewer(&mut e);
    // None of these words is in the record it should find.
    assert_eq!(first_of(&found(&mut e, &viewer, "something to sit on at a desk"), "Part/").map(String::as_str), Some("Part/p2"));
    assert_eq!(first_of(&found(&mut e, &viewer, "cycling parts"), "Part/").map(String::as_str), Some("Part/p1"));
    // Nor is it in the same language.
    assert_eq!(first_of(&found(&mut e, &viewer, "Fahrradkette"), "Part/").map(String::as_str), Some("Part/p1"));
    assert_eq!(first_of(&found(&mut e, &viewer, "Mehl zum Backen"), "Part/").map(String::as_str), Some("Part/p3"));
    let seen = e.call(&viewer, "search", &json!({ "query": "Fahrradkette" }));
    assert_eq!(seen["results"][0]["matched"], json!(["meaning"]), "{seen}");
    // Something that means nothing near any record finds nothing, rather than the least bad record.
    assert_eq!(found(&mut e, &viewer, "photosynthesis in deep sea algae"), Vec::<String>::new());
}

#[test]
fn while_the_models_load_a_screen_is_told_what_the_words_find_and_then_the_rest() {
    let f = Fixture::new();
    let mut e = f.engine();
    let viewer = f.viewer(&mut e);
    let began = std::time::Instant::now();
    loop {
        let seen = e.call(&viewer, "search", &json!({ "query": "Fahrradkette", "wait": false }));
        let by_meaning = seen["results"].as_array().unwrap().iter().any(|r| r["object"] == "Part/p1");
        assert_eq!(by_meaning, seen["loading"] != true, "{seen}");
        if by_meaning {
            break;
        }
        assert!(began.elapsed().as_secs() < 60, "the models never came");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[test]
fn a_hidden_record_isnt_found_by_meaning_or_by_words() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (viewer, buyer, controller) = (f.viewer(&mut e), f.buyer(&mut e), f.controller(&mut e));
    for query in ["military defence contractor", "Aegis", "aegis military defence systems", "A-2"] {
        assert!(!found(&mut e, &buyer, query).contains(&"Supplier/s2".to_string()), "{query}");
        assert!(!found(&mut e, &viewer, query).contains(&"Supplier/s2".to_string()), "{query}");
        assert!(found(&mut e, &controller, query).contains(&"Supplier/s2".to_string()), "{query}");
        // Nor by what a screen is told while the models load.
        let soon = e.call(&buyer, "search", &json!({ "query": query, "wait": false }));
        assert!(soon["results"].is_array() && !soon.to_string().contains("Supplier/s2"), "{query}: {soon}");
    }
    // Someone without the type's compartment finds none of its records, even visible ones.
    assert!(!found(&mut e, &viewer, "timber merchant").iter().any(|r| r.starts_with("Supplier/")));
    assert!(found(&mut e, &buyer, "timber merchant").contains(&"Supplier/s3".to_string()));
}

#[test]
fn a_record_doesnt_reveal_what_its_linked_to() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = (f.buyer(&mut e), f.controller(&mut e));
    // O2 is readable, but its supplier is hidden, so what's indexed for it leaves the name out.
    let text: String = f.client().query_one("SELECT text FROM sepia.search WHERE object_type = 'Order' AND object_id = 'o2'", &[]).unwrap().get(0);
    assert!(!text.contains("Aegis"), "{text}");
    assert!(!found(&mut e, &buyer, "Aegis").contains(&"Order/o2".to_string()));
    let seen = e.call(&buyer, "search", &json!({ "query": "Aegis Military Defence" }));
    assert!(!seen.to_string().contains("Aegis"), "nothing comes back naming it: {seen}");
    // A link to something readable is what lets a record be found through it.
    let text: String = f.client().query_one("SELECT text FROM sepia.search WHERE object_type = 'Order' AND object_id = 'o1'", &[]).unwrap().get(0);
    assert!(text.contains("Sunrise Bakery Supplies") && text.contains("Wheat flour"), "{text}");
    assert!(found(&mut e, &controller, "orders with Sunrise Bakery").contains(&"Order/o1".to_string()));
}

#[test]
fn a_value_that_needs_more_has_an_entry_at_what_it_needs() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = (f.buyer(&mut e), f.controller(&mut e));
    let mut client = f.client();
    let main: String = client.query_one("SELECT text FROM sepia.search WHERE object_id = 's1' AND part = ''", &[]).unwrap().get(0);
    assert!(!main.contains("loan"), "the record's own entry leaves it out: {main}");
    let row = client.query_one("SELECT level, compartments, text FROM sepia.search WHERE object_id = 's1' AND part = 'credit_note'", &[]).unwrap();
    assert_eq!(row.get::<_, i32>(0), 2);
    let mut needed: Vec<String> = row.get(1);
    needed.sort();
    assert_eq!(needed, ["finance", "procurement"]);
    assert!(row.get::<_, String>(2).contains("loan"));
    // So it can only be found by someone who could read it.
    let query = "a firm that can't repay its debts";
    let seen = found(&mut e, &controller, query);
    assert!(seen.contains(&"Supplier/s1".to_string()), "{seen:?}");
    assert!(!found(&mut e, &buyer, query).contains(&"Supplier/s1".to_string()));
}

#[test]
fn a_record_raised_since_the_index_was_built_stays_hidden() {
    let f = Fixture::new();
    let mut e = f.engine();
    let buyer = f.buyer(&mut e);
    assert!(found(&mut e, &buyer, "timber merchant").contains(&"Supplier/s3".to_string()));
    // A sync has raised it, and the index hasn't caught up yet.
    f.client().batch_execute("UPDATE objects.\"Supplier\" SET _level = 2 WHERE _id = 's3'").unwrap();
    assert!(!found(&mut e, &buyer, "timber merchant").contains(&"Supplier/s3".to_string()));
    let seen = e.call(&buyer, "search", &json!({ "query": "timber merchant", "type": "Supplier" }));
    assert!(!seen.to_string().contains("Riverside"), "{seen}");
}

#[test]
fn search_goes_on_the_record() {
    let f = Fixture::new();
    let mut e = f.engine();
    let buyer = f.buyer(&mut e);
    e.call(&buyer, "search", &json!({ "query": "timber merchant" }));
    let records: Vec<String> = f.client().query_one("SELECT records FROM sepia.audit ORDER BY id DESC LIMIT 1", &[]).unwrap().get(0);
    assert!(records.contains(&"Supplier/s3".to_string()), "{records:?}");
    assert!(!records.contains(&"Supplier/s2".to_string()), "{records:?}");
}
