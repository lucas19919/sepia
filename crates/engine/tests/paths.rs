//! Paths against real Postgres (I2): every record within so many steps of one that matches what was
//! asked, each with its chain, through records and links the reader may read. Needs `docker compose up` in `deploy/`.
//!
//! BK1 sails on AL NOUR, which Adalar owns. Kastro holds Adalar and Korvex holds Kastro, each through a stake, and
//! Korvex is on the list. Kemal holds Adalar too: people are confidential and for screening, so a colleague cleared for
//! internal never reaches him. Draco manages AL NOUR, through a link that's confidential, and is listed as well. BK2
//! is AL NOUR's other shipment, bought by Nerissa, who is listed, which a chain from BK1 doesn't reach through BK2.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [screening]
object_types:
  Shipment:
    meaning: "One of our cargo bookings."
    title: number
    key_properties: [cargo]
    properties:
      number: { type: string, search: exact, required: true, meaning: "Its booking number." }
      cargo: { type: string, meaning: "What it carries." }
    links:
      vessel: { to: Vessel, cardinality: one, inverse: shipments, meaning: "The vessel it sails on." }
      buyer: { to: Company, cardinality: one, inverse: bought, meaning: "Who buys the cargo." }
    rules:
      watched: { kind: flag, when: "cargo == 'oil'", severity: high, meaning: "It carries oil." }
    security:
      read: { level: internal }
  Vessel:
    meaning: "A ship."
    title: name
    key_properties: [is_listed]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
    links:
      owner: { to: Company, cardinality: one, inverse: owned, meaning: "Who owns it." }
      manager: { to: Company, cardinality: one, inverse: managed, meaning: "Who manages it." }
    functions:
      is_listed: { returns: boolean, expression: "count(listings) > 0", meaning: "It's on the list." }
    security:
      read: { level: internal }
      links:
        manager: { level: confidential }
  Company:
    meaning: "A company."
    title: name
    key_properties: [is_listed]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
    links:
      holder: { to: Person, cardinality: one, inverse: holdings, meaning: "The person who holds it." }
      segment: { to: Segment, cardinality: one, inverse: members, meaning: "The segment it's in." }
    functions:
      is_listed: { returns: boolean, expression: "count(listings) > 0", meaning: "It's on the list." }
    security:
      read: { level: internal }
  Stake:
    meaning: "One company's stake in another."
    title: label
    key_properties: [percent]
    properties:
      label: { type: string, required: true, meaning: "Who holds what." }
      percent: { type: decimal, meaning: "How much." }
    links:
      holder: { to: Company, cardinality: one, required: true, inverse: stakes_held, meaning: "The company holding it." }
      held: { to: Company, cardinality: one, required: true, inverse: stakes, meaning: "The company it's in." }
    security:
      read: { level: internal }
  Person:
    meaning: "A person who owns companies."
    title: name
    key_properties: [is_listed]
    properties:
      name: { type: string, required: true, meaning: "Their name." }
    functions:
      is_listed: { returns: boolean, expression: "count(listings) > 0", meaning: "They're on the list." }
    security:
      read: { level: confidential, compartments: [screening] }
  Report:
    meaning: "Where a vessel was seen."
    title: label
    properties:
      label: { type: string, required: true, meaning: "Which report." }
    links:
      vessel: { to: Vessel, cardinality: one, inverse: reports, meaning: "The vessel seen." }
    security:
      read: { level: internal }
  Segment:
    meaning: "Companies we deal with alike."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Its name." }
    security:
      read: { level: internal }
  Fleet:
    meaning: "Vessels run together."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Its name." }
    links:
      vessels: { to: Vessel, cardinality: many, inverse: fleet, inverse_cardinality: one, meaning: "Its vessels." }
    security:
      read: { level: internal }
  Entry:
    meaning: "An entry on a sanctions list."
    title: name
    key_properties: [programme]
    properties:
      name: { type: string, required: true, meaning: "The name the list gives." }
      programme: { type: string, meaning: "The programme that lists it." }
    links:
      vessel: { to: Vessel, cardinality: one, inverse: listings, meaning: "Our vessel it's about." }
      company: { to: Company, cardinality: one, inverse: listings, meaning: "Our company it's about." }
      person: { to: Person, cardinality: one, inverse: listings, meaning: "Our person it's about." }
    security:
      read: { level: internal }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Shipment" (_id, _level, _first_sync, _last_change, number, cargo) VALUES
    ('erp:BK1', 1, 1, 1, 'BK1', 'oil'), ('erp:BK2', 1, 1, 1, 'BK2', 'oil');
INSERT INTO objects."Vessel" (_id, _level, _first_sync, _last_change, name) VALUES ('erp:V1', 1, 1, 1, 'AL NOUR');
INSERT INTO objects."Company" (_id, _level, _first_sync, _last_change, name) VALUES
    ('erp:C1', 1, 1, 1, 'Adalar'), ('erp:C2', 1, 1, 1, 'Kastro'), ('erp:C3', 1, 1, 1, 'Korvex'),
    ('erp:C5', 1, 1, 1, 'Nerissa'), ('erp:C9', 1, 1, 1, 'Draco');
INSERT INTO objects."Stake" (_id, _level, _first_sync, _last_change, label, percent) VALUES
    ('erp:S1', 1, 1, 1, 'Kastro in Adalar', 60), ('erp:S2', 1, 1, 1, 'Korvex in Kastro', 75);
INSERT INTO objects."Person" (_id, _level, _first_sync, _last_change, name) VALUES ('erp:P1', 2, 1, 1, 'Kemal Aydinoglu');
INSERT INTO objects."Entry" (_id, _level, _first_sync, _last_change, name, programme) VALUES
    ('lists:E1', 1, 1, 1, 'Kemal AYDINOGLU', 'RUSSIA'), ('lists:E3', 1, 1, 1, 'KORVEX', 'IRAN'),
    ('lists:E5', 1, 1, 1, 'NERISSA', 'IRAN'), ('lists:E9', 1, 1, 1, 'DRACO', 'IRAN');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Shipment', 'vessel', 'erp:BK1', 'Vessel', 'erp:V1'),
    ('Shipment', 'vessel', 'erp:BK2', 'Vessel', 'erp:V1'),
    ('Shipment', 'buyer', 'erp:BK2', 'Company', 'erp:C5'),
    ('Vessel', 'owner', 'erp:V1', 'Company', 'erp:C1'),
    ('Vessel', 'manager', 'erp:V1', 'Company', 'erp:C9'),
    ('Stake', 'holder', 'erp:S1', 'Company', 'erp:C2'),
    ('Stake', 'held', 'erp:S1', 'Company', 'erp:C1'),
    ('Stake', 'holder', 'erp:S2', 'Company', 'erp:C3'),
    ('Stake', 'held', 'erp:S2', 'Company', 'erp:C2'),
    ('Company', 'holder', 'erp:C1', 'Person', 'erp:P1'),
    ('Entry', 'person', 'lists:E1', 'Person', 'erp:P1'),
    ('Entry', 'company', 'lists:E3', 'Company', 'erp:C3'),
    ('Entry', 'company', 'lists:E5', 'Company', 'erp:C5'),
    ('Entry', 'company', 'lists:E9', 'Company', 'erp:C9');
INSERT INTO sepia.flags (object_type, object_id, kind, rule, severity, level, compartments) VALUES
    ('Shipment', 'erp:BK1', 'rule', 'watched', 'high', 1, '{}'), ('Shipment', 'erp:BK2', 'rule', 'watched', 'high', 1, '{}');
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
        let (name, dsn) = store::seeded("paths", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    /// An analyst cleared for screening, and a colleague cleared for internal.
    fn two(&self, engine: &mut Engine<'_>) -> (Actor, Actor) {
        let mut person = |id: &str, level: &str, compartments: &[&str]| {
            let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
            let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &compartments, None).unwrap();
            engine.authenticate(&token).unwrap()
        };
        (person("mara", "confidential", &["screening"]), person("theo", "internal", &[]))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

/// Each chain found, as the record it reaches and how many steps away.
fn reached(found: &Value) -> Vec<(String, u64)> {
    found["chains"].as_array().unwrap_or_else(|| panic!("no chains: {found}")).iter().map(|c| (c["to"]["object"].as_str().unwrap().to_string(), c["steps"].as_u64().unwrap())).collect()
}

fn chain_to<'v>(found: &'v Value, object: &str) -> &'v Value {
    found["chains"].as_array().unwrap().iter().find(|c| c["to"]["object"] == object).unwrap_or_else(|| panic!("no chain to {object}: {found}"))
}

fn records(chain: &Value) -> Vec<&str> {
    chain["records"].as_array().unwrap().iter().map(|r| r["object"].as_str().unwrap()).collect()
}

fn listed(e: &mut Engine<'_>, who: &Actor, steps: u64) -> Value {
    e.call(who, "paths", &json!({ "from": "Shipment/erp:BK1", "to": { "condition": "is_listed" }, "steps": steps }))
}

#[test]
fn what_to_look_for_comes_from_the_model_and_the_default_is_a_value_types_share() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (mara, theo) = f.two(&mut e);
    let offered = e.call(&mara, "path_targets", &json!({}));
    // is_listed is a key property of three types for Mara, so it's the default, and it's offered first.
    assert_eq!(offered["default"], json!({ "condition": "is_listed" }), "{offered}");
    assert_eq!(offered["conditions"][0]["types"], json!(["Vessel", "Company", "Person"]));
    assert_eq!(offered["signals"][0]["to"], json!({ "signal": "watched", "type": "Shipment" }));
    assert!(offered["types"].as_array().unwrap().iter().any(|t| t["type"] == "Entry"));
    // Theo can't read people, so they're neither a type he's offered nor counted among the types with the value.
    let his = e.call(&theo, "path_targets", &json!({}));
    assert_eq!(his["conditions"][0]["types"], json!(["Vessel", "Company"]), "{his}");
    assert!(!his.to_string().contains("Person"), "{his}");
}

#[test]
fn every_record_that_matches_within_n_steps_shows_with_its_chain_nearest_first() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (mara, _) = f.two(&mut e);
    // Draco manages AL NOUR, two steps from BK1. Kemal holds Adalar, three steps. Korvex is three owners above Adalar,
    // through two stakes, which a chain passes through as part of a step: four steps.
    let found = listed(&mut e, &mara, 4);
    assert_eq!(reached(&found), [("Company/erp:C9".to_string(), 2), ("Person/erp:P1".to_string(), 3), ("Company/erp:C3".to_string(), 4)], "{found}");
    assert_eq!(found["found"], 3);
    let korvex = chain_to(&found, "Company/erp:C3");
    assert_eq!(records(korvex), ["Shipment/erp:BK1", "Vessel/erp:V1", "Company/erp:C1", "Stake/erp:S1", "Company/erp:C2", "Stake/erp:S2", "Company/erp:C3"]);
    assert_eq!(korvex["links"][3], json!({ "from": "Stake/erp:S1", "link": "holder", "to": "Company/erp:C2" }));
    assert_eq!(korvex["records"][6]["title"], "Korvex", "{korvex}");
    // Fewer steps find less, and only what's nearer.
    assert_eq!(reached(&listed(&mut e, &mara, 2)), [("Company/erp:C9".to_string(), 2)]);
    // A type: the list entries, each one step past what it lists.
    let entries = e.call(&mara, "paths", &json!({ "from": "Shipment/erp:BK1", "to": { "type": "Entry" }, "steps": 6 }));
    assert_eq!(reached(&entries), [("Entry/lists:E9".to_string(), 3), ("Entry/lists:E1".to_string(), 4), ("Entry/lists:E3".to_string(), 5)], "{entries}");
    // Nerissa is listed and three steps away through BK2, but BK2 is BK1's sibling, so nothing is reached through it.
    assert!(!entries.to_string().contains("E5") && !entries.to_string().contains("C5"), "{entries}");
    // A signal: BK2's, found though it isn't walked through.
    let signals = e.call(&mara, "paths", &json!({ "from": "Shipment/erp:BK1", "to": { "signal": "watched" }, "steps": 4 }));
    assert_eq!(reached(&signals), [("Shipment/erp:BK2".to_string(), 2)], "{signals}");
    let any = e.call(&mara, "paths", &json!({ "from": "Vessel/erp:V1", "to": { "signal": true }, "steps": 1 }));
    assert_eq!(reached(&any), [("Shipment/erp:BK1".to_string(), 1), ("Shipment/erp:BK2".to_string(), 1)], "{any}");
}

#[test]
fn what_to_look_for_is_checked() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (mara, theo) = f.two(&mut e);
    let none = e.call(&mara, "paths", &json!({ "from": "Shipment/erp:BK1", "to": { "condition": "is_big" } }));
    assert_eq!(none["error"], "unknown_condition", "{none}");
    assert_eq!(e.call(&mara, "paths", &json!({ "from": "Shipment/erp:BK1" }))["error"], "missing_argument");
    // A type Theo can't read is the same to him as one that isn't there, and so is a record.
    let people = e.call(&theo, "paths", &json!({ "from": "Shipment/erp:BK1", "to": { "type": "Person" } }));
    assert_eq!(people["error"], "unknown_type", "{people}");
    assert_eq!(e.call(&theo, "paths", &json!({ "from": "Shipment/erp:BK1", "to": { "type": "Nobody" } }))["error"], "unknown_type");
    assert_eq!(e.call(&theo, "paths", &json!({ "from": "Person/erp:P1", "to": { "type": "Entry" } }))["error"], "not_found");
    // Every search is on the record, as a read.
    let logged: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'mara' AND tool = 'paths'", &[]).unwrap().get(0);
    assert_eq!(logged, 2);
}

// The guard

#[test]
fn a_chain_through_a_record_the_reader_cant_read_isnt_drawn_or_counted() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (_, theo) = f.two(&mut e);
    let entries = json!({ "from": "Shipment/erp:BK1", "to": { "type": "Entry" }, "steps": 6 });
    let his = e.call(&theo, "paths", &entries);
    // Kemal's entry is reached only through Kemal, so Theo finds Korvex's alone, and nothing says there was another.
    assert_eq!(reached(&his), [("Entry/lists:E3".to_string(), 5)], "{his}");
    assert_eq!(his["found"], 1);
    for hidden in ["Kemal", "erp:P1", "Person", "E1", "more"] {
        assert!(!his.to_string().contains(hidden), "{hidden} reached Theo: {his}");
    }
    let listed_his = listed(&mut e, &theo, 6);
    // The reply is the same as if Kemal weren't there at all.
    f.client().batch_execute("DELETE FROM sepia.links WHERE from_id = 'erp:P1' OR to_id = 'erp:P1'; DELETE FROM objects.\"Person\";").unwrap();
    assert_eq!(e.call(&theo, "paths", &entries), his);
    assert_eq!(listed(&mut e, &theo, 6), listed_his);
}

#[test]
fn a_chain_through_a_link_the_reader_cant_read_isnt_drawn_either() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (mara, theo) = f.two(&mut e);
    // Mara sees Draco through AL NOUR's manager. Theo may read Draco, but not the link, so it's not walked.
    assert!(reached(&listed(&mut e, &mara, 6)).iter().any(|(o, _)| o == "Company/erp:C9"));
    let his = listed(&mut e, &theo, 6);
    assert_eq!(reached(&his), [("Company/erp:C3".to_string(), 4)], "{his}");
    assert!(!his.to_string().contains("C9") && !his.to_string().contains("manager"), "{his}");
    f.client().execute("DELETE FROM sepia.links WHERE link = 'manager'", &[]).unwrap();
    assert_eq!(listed(&mut e, &theo, 6), his);
}
