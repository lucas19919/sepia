//! Sets, Explore and saved work against real Postgres, with a small model and rows written by hand, so each case can
//! say exactly what each clearance must see and count. Needs `docker compose up` in `deploy/`.
//!
//! Bolt (erp:2) is on the credit watch, so it and its orders O3 and O5 are confidential. O6 is Bolt's too but only
//! internal, so a buyer reads O6 and not whom it's with.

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
    title: name
    key_properties: [code, on_watch]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      code: { type: string, search: exact, required: true, meaning: "Our code for it." }
      on_watch: { type: boolean, required: true, meaning: "It's on the credit watch." }
      rating: { type: integer, meaning: "Our private rating of it." }
    security:
      read: { level: internal, compartments: [procurement] }
      properties:
        rating: { level: confidential, compartments: [finance] }
      raise:
        - when: "on_watch"
          to: confidential
  Order:
    meaning: "An order placed with one supplier."
    title: number
    key_properties: [status, quantity]
    properties:
      number: { type: string, search: exact, required: true, meaning: "Its number." }
      status: { type: enum, values: [open, done], required: true, meaning: "Where it stands." }
      value: { type: money, meaning: "What it costs." }
      quantity: { type: integer, meaning: "How many it buys." }
      weight: { type: decimal, meaning: "What it weighs, in kilograms." }
      placed_on: { type: date, meaning: "When we placed it." }
    links:
      supplier: { to: Supplier, cardinality: one, inverse: orders, required: true, meaning: "Who it's with." }
      part: { to: Part, cardinality: one, inverse: orders, required: true, meaning: "What it buys." }
    functions:
      is_open: { returns: boolean, expression: "status == 'open'", meaning: "It's not finished." }
    rules:
      still_open: { kind: flag, when: "is_open", severity: low, meaning: "It's open." }
    security:
      read: { level: internal, compartments: [procurement] }
      properties:
        value: { level: confidential, compartments: [finance] }
  Part:
    meaning: "Something we buy."
    title: name
    key_properties: [number]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      number: { type: string, search: exact, required: true, meaning: "Its number." }
    security:
      read: { level: public }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Supplier" (_id, _level, _first_sync, _last_change, name, code, on_watch, rating) VALUES
    ('erp:1', 1, 1, 1, 'Acme', 'A-1', false, 5),
    ('erp:2', 2, 1, 1, 'Bolt', 'B-2', true, 1),
    ('erp:3', 1, 1, 1, 'Cog', 'C-3', false, NULL);
INSERT INTO objects."Part" (_id, _level, _first_sync, _last_change, name, number) VALUES
    ('erp:10', 0, 1, 1, 'Wheel', 'P-10'),
    ('erp:11', 0, 1, 1, 'Frame', 'P-11'),
    ('erp:12', 0, 1, 1, 'Chain', 'P-12');
INSERT INTO objects."Order" (_id, _level, _first_sync, _last_change, number, status, value__amount, value__currency, quantity, placed_on) VALUES
    ('O1', 1, 1, 1, 'O1', 'open', 500, 'USD', 1, '2026-01-01'),
    ('O2', 1, 1, 1, 'O2', 'done', 2000, 'USD', 2, '2026-02-10'),
    ('O3', 2, 1, 1, 'O3', 'open', 3000, 'USD', 3, '2026-03-20'),
    ('O4', 1, 1, 1, 'O4', 'open', 100, 'EUR', 1, '2026-04-04'),
    ('O5', 2, 1, 1, 'O5', 'done', 40, 'USD', 90, '2026-05-05'),
    ('O6', 1, 1, 1, 'O6', 'done', 60, 'USD', 2, '2026-06-06');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Order', 'supplier', 'O1', 'Supplier', 'erp:1'),
    ('Order', 'supplier', 'O2', 'Supplier', 'erp:1'),
    ('Order', 'supplier', 'O3', 'Supplier', 'erp:2'),
    ('Order', 'supplier', 'O4', 'Supplier', 'erp:3'),
    ('Order', 'supplier', 'O5', 'Supplier', 'erp:2'),
    ('Order', 'supplier', 'O6', 'Supplier', 'erp:2'),
    ('Order', 'part', 'O1', 'Part', 'erp:10'),
    ('Order', 'part', 'O2', 'Part', 'erp:10'),
    ('Order', 'part', 'O3', 'Part', 'erp:12'),
    ('Order', 'part', 'O4', 'Part', 'erp:11'),
    ('Order', 'part', 'O5', 'Part', 'erp:12'),
    ('Order', 'part', 'O6', 'Part', 'erp:11');
INSERT INTO sepia.teams (id, name) VALUES ('buying', 'Buying');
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
        let (name, dsn) = store::seeded("explore", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn person(&self, engine: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &compartments, None).unwrap();
        engine.authenticate(&token).unwrap()
    }

    /// Two people of different clearance: a buyer, who can't read Bolt or what orders cost, and a controller, who can.
    fn two(&self, engine: &mut Engine<'_>) -> (Actor, Actor) {
        (self.person(engine, "buyer", "internal", &["procurement"]), self.person(engine, "controller", "confidential", &["procurement", "finance"]))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn objects(result: &Value) -> Vec<String> {
    result["records"].as_array().unwrap_or_else(|| panic!("no records: {result}")).iter().map(|r| r["object"].as_str().unwrap().to_string()).collect()
}

fn spread_of<'v>(result: &'v Value, by: &str) -> &'v Value {
    result["spreads"].as_array().unwrap_or_else(|| panic!("no spreads: {result}")).iter().find(|s| s["by"] == by).unwrap_or_else(|| panic!("no spread by {by}: {result}"))
}

/// Each value of a spread and how many records hold it.
fn counts(spread: &Value) -> Vec<(Value, i64)> {
    spread["values"].as_array().unwrap().iter().map(|v| (v["value"].clone(), v["count"].as_i64().unwrap())).collect()
}

// Spreads

#[test]
fn a_spread_never_counts_a_hidden_record() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    let by = json!({ "type": "Order", "by": ["status", "supplier", "value", "quantity", "placed_on"] });
    let theirs = e.call(&controller, "spread", &by);
    assert_eq!(theirs["total"], 6, "{theirs}");
    assert_eq!(counts(spread_of(&theirs, "status")), [(json!("done"), 3), (json!("open"), 3)]);
    let mine = e.call(&buyer, "spread", &by);
    assert_eq!(mine["total"], 4, "{mine}");
    assert_eq!(counts(spread_of(&mine, "status")), [(json!("done"), 2), (json!("open"), 2)]);
    // O6 is the buyer's to read, but its supplier isn't: it's counted as withheld, never as having none.
    assert_eq!(counts(spread_of(&mine, "supplier")), [(json!("Supplier/erp:1"), 2), (json!("Supplier/erp:3"), 1), (json!({ "withheld": true }), 1)]);
    assert_eq!(spread_of(&mine, "supplier")["values"][0]["title"], "Acme");
    // What they can't read isn't spread at all.
    assert_eq!(spread_of(&mine, "value")["withheld"], true);
    // Ranges add up to what's counted, and a few whole numbers show one by one.
    let quantity = spread_of(&mine, "quantity");
    assert_eq!(quantity["ranges"].as_array().unwrap().iter().map(|r| r["count"].as_i64().unwrap()).sum::<i64>(), 4);
    assert_eq!(quantity["ranges"][0], json!({ "from": 1, "to": 2, "count": 2 }));
    let placed = spread_of(&mine, "placed_on");
    assert_eq!(placed["ranges"].as_array().unwrap().iter().map(|r| r["count"].as_i64().unwrap()).sum::<i64>(), 4);
    assert!(placed["ranges"][0]["from"].as_str().unwrap().starts_with("20"), "{placed}");
    // Nothing of Bolt or its orders is in what the buyer got, not even as a number.
    let text = mine.to_string();
    for hidden in ["erp:2", "Bolt", "O3", "O5", "90"] {
        assert!(!text.contains(hidden), "{hidden} reached the buyer: {text}");
    }
}

#[test]
fn a_spread_narrows_the_way_its_set_does() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    let open = json!({ "type": "Order", "filter": "is_open", "by": ["status", "part"] });
    assert_eq!(counts(spread_of(&e.call(&buyer, "spread", &open), "status")), [(json!("open"), 2)]);
    assert_eq!(counts(spread_of(&e.call(&controller, "spread", &open), "status")), [(json!("open"), 3)]);
    // A spread can't be used to learn what a condition the actor can't use would say.
    let costly = json!({ "type": "Order", "filter": "value > money(1000, 'USD')", "by": ["status"] });
    assert_eq!(e.call(&buyer, "spread", &costly)["error"], "not_cleared");
    // What can't be counted by value, such as money in several currencies, is passed over, saying why.
    assert!(spread_of(&e.call(&controller, "spread", &json!({ "type": "Order", "by": ["value"] })), "value")["cant_spread"].is_string());
    // Left to choose, it picks what falls into a few values, as far as the actor may read.
    let chosen = e.call(&buyer, "spread", &json!({ "type": "Order" }));
    let names: Vec<&str> = chosen["spreads"].as_array().unwrap().iter().map(|s| s["by"].as_str().unwrap()).collect();
    assert!(names.contains(&"status") && names.contains(&"supplier"), "{chosen}");
}

#[test]
fn counts_say_what_each_list_would_and_never_whats_hidden() {
    let f = Fixture::new();
    let checker = sepia_ontology::check::Checker::new(&f.compiled.ontology, None, &f.compiled.profiles);
    sepia_actions::flags::refresh(&mut f.client(), &f.compiled, &checker, None).unwrap();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    for actor in [&buyer, &controller] {
        let counts = e.call(actor, "counts", &json!({}));
        let types = counts["types"].as_object().unwrap_or_else(|| panic!("{counts}")).clone();
        assert!(types.contains_key("Order") && types.contains_key("Signal"), "{counts}");
        // Each number is the one its list shows, at the same clearance.
        for (ty, total) in &types {
            let list = e.call(actor, "query", &json!({ "type": ty, "limit": 1, "fields": [] }));
            assert_eq!(&list["total"], total, "{ty} for {}: {list}", actor.id);
        }
        let open = e.call(actor, "query", &json!({ "type": "Order", "flagged": "still_open", "limit": 1, "fields": [] }));
        assert_eq!(counts["signals"], json!([{ "type": "Order", "rule": "still_open", "total": open["total"] }]), "{counts}");
    }
    // Bolt and its orders are above the buyer, so they're in neither number, and nothing says some are missing.
    let (theirs, all) = (e.call(&buyer, "counts", &json!({})), e.call(&controller, "counts", &json!({})));
    for number in ["/types/Order", "/types/Supplier", "/signals/0/total"] {
        assert!(theirs.pointer(number).and_then(Value::as_i64) < all.pointer(number).and_then(Value::as_i64), "{number}: {theirs} {all}");
    }
    assert!(!theirs.to_string().contains("withheld"), "{theirs}");
    // Someone without the compartment isn't told the types are there.
    let token = actors::add(&mut f.client(), &f.compiled.ontology, "outsider", "person", "restricted", &[], None).unwrap();
    let outsider = e.authenticate(&token).unwrap();
    let none = e.call(&outsider, "counts", &json!({}));
    assert!(none.get("error").is_none() && !none.to_string().contains("Order") && !none.to_string().contains("Supplier"), "{none}");
}

// Sets

#[test]
fn a_set_carried_from_a_record_is_read_again_at_whoever_holds_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    // "3 orders" on Bolt's dossier, carried to Explore as a set: the orders a link leads to from one record.
    let bolts = json!({ "type": "Order", "via": { "type": "Supplier", "ids": ["erp:2"], "link": "orders" } });
    assert_eq!(objects(&e.call(&controller, "query", &bolts)), ["Order/O3", "Order/O5", "Order/O6"]);
    // The buyer can't read Bolt, so the set starts from nothing: not even how many it held travels.
    let held = e.call(&buyer, "query", &bolts);
    assert_eq!(held["total"], 0, "{held}");
    let nobody = json!({ "type": "Order", "via": { "type": "Supplier", "ids": ["erp:99"], "link": "orders" } });
    assert_eq!(held, e.call(&buyer, "query", &nobody));
    // Picked records carried anywhere are read again too.
    let picked = json!({ "type": "Order", "ids": ["O1", "O3"] });
    assert_eq!(objects(&e.call(&buyer, "query", &picked)), ["Order/O1"]);
    assert_eq!(e.call(&buyer, "spread", &json!({ "type": "Order", "ids": ["O1", "O3"], "by": ["status"] }))["total"], 1);
}

#[test]
fn a_set_seen_keeps_its_question_and_is_counted_for_whoever_reads_it_now() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    let bolts = json!({ "type": "Order", "via": { "type": "Supplier", "ids": ["erp:2"], "link": "orders" } });
    let carried = e.call(&controller, "seen", &json!({ "set": bolts, "from": { "space": "dossier", "object": "Supplier/erp:2", "link": "orders" } }));
    assert_eq!(carried["seen"], true, "{carried}");
    let lately = e.call(&controller, "lately", &json!({}));
    assert_eq!(lately["sets"][0]["total"], 3, "{lately}");
    assert_eq!(lately["sets"][0]["from"]["title"], "Bolt");
    // What's kept is the definition only, never the records or the count.
    let kept: Value = f.client().query_one("SELECT definition || COALESCE(came_from, '{}') FROM sepia.sets_seen", &[]).unwrap().get(0);
    assert!(!kept.to_string().contains("O3") && !kept.to_string().contains("\"total\""), "{kept}");
    // The same set, seen by the buyer: it holds nothing for them, and where it came from isn't named.
    e.call(&buyer, "seen", &json!({ "set": bolts, "from": { "space": "dossier", "object": "Supplier/erp:2", "link": "orders" } }));
    let theirs = e.call(&buyer, "lately", &json!({}));
    assert_eq!(theirs["sets"].as_array().unwrap().len(), 1, "{theirs}");
    assert_eq!(theirs["sets"][0]["total"], 0);
    assert!(!theirs.to_string().contains("Bolt") && !theirs.to_string().contains("erp:2\",\"link"), "{theirs}");
    // Each person's sets are their own.
    assert_eq!(e.call(&controller, "lately", &json!({}))["sets"].as_array().unwrap().len(), 1);
}

#[test]
fn opened_lately_is_only_what_the_person_opened_and_may_still_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, _) = f.two(&mut e);
    let compartments = ["procurement".to_string(), "finance".to_string()];
    let token = actors::add(&mut f.client(), &f.compiled.ontology, "watcher", "person", "confidential", &compartments, None).unwrap();
    let watcher = e.authenticate(&token).unwrap();
    e.call(&buyer, "open", &json!({ "object": "Order/O1" }));
    e.call(&buyer, "open", &json!({ "object": "Order/O3" }));
    e.call(&watcher, "open", &json!({ "object": "Supplier/erp:2" }));
    let lately = e.call(&buyer, "lately", &json!({}));
    assert_eq!(objects(&lately), ["Order/O1"], "{lately}");
    // Home asks for the records alone, and gets the same ones.
    let records = e.call(&buyer, "lately", &json!({ "records_only": true }));
    assert_eq!((objects(&records), records.get("sets")), (vec!["Order/O1".to_string()], None), "{records}");
    assert_eq!(lately["records"][0]["title"], "O1");
    // The app opens a record's page or its sheet. A read alone, as when a link is pointed at, opens nothing.
    e.call(&buyer, "read", &json!({ "object": "Order/O2" }));
    assert_eq!(objects(&e.call(&buyer, "lately", &json!({}))), ["Order/O1"]);
    e.call(&buyer, "read", &json!({ "object": "Order/O2", "parts": ["values", "links"] }));
    assert_eq!(objects(&e.call(&buyer, "lately", &json!({}))), ["Order/O2", "Order/O1"]);
    e.call(&buyer, "mentioned_in", &json!({ "object": "Order/O1" }));
    assert_eq!(objects(&e.call(&buyer, "lately", &json!({}))), ["Order/O1", "Order/O2"]);
    assert_eq!(objects(&e.call(&watcher, "lately", &json!({}))), ["Supplier/erp:2"]);
    // Once the watcher's clearance drops, the supplier they opened is gone from their front page too.
    f.client().execute("UPDATE sepia.actors SET level = 'internal' WHERE id = 'watcher'", &[]).unwrap();
    let lowered = e.authenticate(&token).unwrap();
    assert!(objects(&e.call(&lowered, "lately", &json!({}))).is_empty());
}

// Saved work

#[test]
fn a_shared_list_is_its_question_read_at_each_holders_clearance() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    let kept = e.call(&controller, "keep", &json!({ "title": "Open orders", "query": { "type": "Order", "filter": "is_open", "fields": ["status"] } }));
    let id = kept["id"].as_i64().unwrap_or_else(|| panic!("not kept: {kept}"));
    assert_eq!(e.call(&controller, "lists", &json!({ "counts": true }))["lists"][0]["total"], 3);
    // Before it's shared, the buyer can't open it, and it looks like a list that isn't there.
    assert_eq!(e.call(&buyer, "list", &json!({ "list": id }))["error"], "not_found");
    assert_eq!(e.call(&buyer, "share", &json!({ "list": id, "person": "buyer" }))["error"], "not_found");
    let shared = e.call(&controller, "share", &json!({ "list": id, "person": "buyer", "pin": true }));
    assert_eq!(shared["shares"].as_array().map(Vec::len), Some(1), "{shared}");
    let theirs = e.call(&buyer, "lists", &json!({ "counts": true }));
    let list = &theirs["lists"][0];
    // Its title is words the controller typed, so the buyer, cleared for less, is shown who it's from instead, as for
    // a board.
    assert_eq!((list["title"].clone(), list["total"].clone(), list["mine"].clone(), list["pinned"].clone()), (json!("Shared by controller"), json!(2), json!(false), json!(true)), "{theirs}");
    assert!(!theirs.to_string().contains("Open orders"), "{theirs}");
    assert!(!e.call(&buyer, "list", &json!({ "list": id })).to_string().contains("Open orders"));
    // The conditions show as written.
    assert_eq!(list["query"]["filter"], "is_open");
    assert_eq!(e.call(&buyer, "lists", &json!({ "pinned": true }))["lists"].as_array().unwrap().len(), 1);
    // Only the owner shares it, sees who it's shared with, or forgets it.
    assert!(e.call(&buyer, "list", &json!({ "list": id })).get("shares").is_none());
    assert_eq!(e.call(&buyer, "forget", &json!({ "list": id }))["error"], "not_found");
    // Each exports it as their own view, which says whose it is, and each export is on the record.
    let mine = e.call(&buyer, "export", &json!({ "list": id }));
    assert_eq!(objects(&mine), ["Order/O1", "Order/O4"], "{mine}");
    assert_eq!(mine["title"], "Shared by controller", "{mine}");
    assert_eq!((mine["view"]["by"].clone(), mine["view"]["level"].clone()), (json!("buyer"), json!("internal")));
    let theirs = e.call(&controller, "export", &json!({ "list": id }));
    assert_eq!(objects(&theirs), ["Order/O1", "Order/O3", "Order/O4"]);
    assert_eq!(theirs["title"], "Open orders");
    assert_eq!(theirs["view"]["by"], "controller");
    let logged: Vec<(String, Vec<String>)> = f
        .client()
        .query("SELECT actor_id, records FROM sepia.audit WHERE tool = 'export' AND outcome = 'ok' ORDER BY id", &[])
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    assert_eq!(logged[0], ("buyer".to_string(), vec!["Order/O1".to_string(), "Order/O4".to_string()]));
    assert_eq!(logged[1].0, "controller");
    // So is the share.
    let shares: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'share' AND actor_id = 'controller' AND outcome = 'ok'", &[]).unwrap().get(0);
    assert_eq!(shares, 1);
    // Forgetting it takes it from everyone.
    assert_eq!(e.call(&controller, "forget", &json!({ "list": id }))["forgotten"], id);
    assert!(e.call(&buyer, "lists", &json!({}))["lists"].as_array().unwrap().is_empty());
}

#[test]
fn a_list_asking_about_what_the_holder_cant_read_is_withheld_from_them() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    let costly = e.call(&controller, "keep", &json!({ "title": "Orders over 1,000 USD", "query": { "type": "Order", "filter": "value > money(1000, 'USD')" } }))["id"].as_i64().unwrap();
    let watched = e.call(&controller, "keep", &json!({ "title": "Bolt's orders", "query": { "type": "Order", "via": { "type": "Supplier", "filter": "on_watch", "link": "orders" } } }))["id"].as_i64().unwrap();
    let rated = e.call(&controller, "keep", &json!({ "title": "Orders, by supplier rating", "query": { "type": "Order", "sort": "supplier.rating" } }))["id"].as_i64().unwrap();
    let priced = e.call(&controller, "keep", &json!({ "title": "Orders and what they cost", "query": { "type": "Order", "fields": ["status", "value"] } }))["id"].as_i64().unwrap();
    let grouped = e.call(&controller, "keep", &json!({ "title": "Orders, in groups by value", "query": { "type": "Order", "ui": { "group": "value" } } }))["id"].as_i64().unwrap();
    for id in [costly, watched, rated, priced, grouped] {
        assert!(e.call(&controller, "share", &json!({ "list": id, "team": "buying" })).get("error").is_none());
    }
    f.client().execute("INSERT INTO sepia.team_members (team_id, person) VALUES ('buying', 'buyer')", &[]).unwrap();
    let theirs = e.call(&buyer, "lists", &json!({ "counts": true }));
    let by_id = |id: i64| theirs["lists"].as_array().unwrap().iter().find(|l| l["id"] == id).cloned().unwrap_or_else(|| panic!("{id} isn't in {theirs}"));
    // A condition on what costs money, or a sort or groups the buyer can't use, withholds the whole list: not its name,
    // its conditions, or how many it holds. The on_watch condition is one the buyer may read, so that list isn't.
    for id in [costly, rated, grouped] {
        let list = by_id(id);
        assert_eq!(list["withheld"], true, "{list}");
        assert!(list.get("title").is_none() && list.get("query").is_none() && list.get("total").is_none(), "{list}");
        assert_eq!(e.call(&buyer, "list", &json!({ "list": id }))["withheld"], true);
        assert_eq!(e.call(&buyer, "export", &json!({ "list": id }))["error"], "withheld");
    }
    // The watched suppliers are above the buyer, so the list is theirs to read and holds nothing for them.
    assert_eq!(by_id(watched)["total"], 0);
    // A column they can't read is left out, and counted.
    let list = by_id(priced);
    assert_eq!((list["query"]["fields"].clone(), list["columns_you_cant_read"].clone()), (json!(["status"]), json!(1)), "{list}");
    assert!(!theirs.to_string().contains("1,000") && !theirs.to_string().contains("rating"), "{theirs}");
}

#[test]
fn only_a_person_keeps_shares_and_carries_and_only_what_runs_is_kept() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, _) = f.two(&mut e);
    let token = actors::add(&mut f.client(), &f.compiled.ontology, "chaser", "agent", "confidential", &["procurement".to_string(), "finance".to_string()], None).unwrap();
    let agent = e.authenticate(&token).unwrap();
    assert_eq!(e.call(&agent, "keep", &json!({ "title": "Mine", "query": { "type": "Order" } }))["error"], "people_only");
    assert_eq!(e.call(&agent, "seen", &json!({ "set": { "type": "Order" } }))["error"], "people_only");
    // A list that doesn't run for its keeper isn't kept.
    assert_eq!(e.call(&buyer, "keep", &json!({ "title": "Costly", "query": { "type": "Order", "filter": "value > money(1, 'USD')" } }))["error"], "doesnt_run");
    assert_eq!(e.call(&buyer, "keep", &json!({ "title": "", "query": { "type": "Order" } }))["error"], "bad_title");
    let id = e.call(&buyer, "keep", &json!({ "title": "Mine", "query": { "type": "Order" } }))["id"].as_i64().unwrap();
    assert_eq!(e.call(&buyer, "share", &json!({ "list": id, "person": "nobody" }))["error"], "not_found");
    assert_eq!(e.call(&buyer, "pin", &json!({ "list": id }))["pinned"], true);
    assert_eq!(e.call(&buyer, "lists", &json!({ "pinned": true }))["lists"].as_array().unwrap().len(), 1);
    assert_eq!(e.call(&buyer, "pin", &json!({ "list": id, "pinned": false }))["pinned"], false);
    assert!(e.call(&buyer, "lists", &json!({ "pinned": true }))["lists"].as_array().unwrap().is_empty());
}

#[test]
fn a_shared_list_never_names_a_record_the_holder_cant_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    // Records the controller picked, O3 among them, which is above the buyer.
    let picked = e.call(&controller, "keep", &json!({ "title": "Picked", "query": { "type": "Order", "ids": ["O1", "O3", "O4"] } }))["id"].as_i64().unwrap();
    // A count on two suppliers' records, Bolt among them, kept as a list.
    let carried = e.call(&controller, "keep", &json!({ "title": "Carried", "query": { "type": "Order", "via": { "type": "Supplier", "ids": ["erp:1", "erp:2"], "link": "orders" } } }))["id"].as_i64().unwrap();
    // A condition made by clicking how the supplier link spreads, on Bolt.
    let bolts = e.call(&controller, "keep", &json!({ "title": "Bolt's", "query": { "type": "Order", "filter": "supplier == record(\"Supplier/erp:2\")" } }))["id"].as_i64().unwrap();
    for id in [picked, carried, bolts] {
        assert!(e.call(&controller, "share", &json!({ "list": id, "person": "buyer" })).get("error").is_none());
    }
    // The owner still sees their own question as they kept it.
    assert_eq!(e.call(&controller, "list", &json!({ "list": picked }))["query"]["ids"], json!(["O1", "O3", "O4"]));

    let theirs = e.call(&buyer, "list", &json!({ "list": picked }));
    assert_eq!(theirs["query"]["ids"], json!(["O1", "O4"]), "{theirs}");
    let carried_theirs = e.call(&buyer, "list", &json!({ "list": carried }));
    assert_eq!(carried_theirs["query"]["via"]["ids"], json!(["erp:1"]), "{carried_theirs}");
    assert_eq!(e.call(&buyer, "list", &json!({ "list": bolts }))["withheld"], true);
    let all = e.call(&buyer, "lists", &json!({ "counts": true }));
    let exported = e.call(&buyer, "export", &json!({ "list": picked }));
    assert_eq!(objects(&exported), ["Order/O1", "Order/O4"]);
    assert_eq!(e.call(&buyer, "export", &json!({ "list": bolts }))["error"], "withheld");
    for seen in [theirs, carried_theirs, all, exported] {
        let text = seen.to_string();
        for hidden in ["O3", "erp:2", "Bolt"] {
            assert!(!text.contains(hidden), "{hidden} reached the buyer: {text}");
        }
    }
}

/// Each group of a set's totals: what it's of, how many records it holds, and one of its columns.
fn groups(result: &Value, column: &str) -> Vec<(Value, i64, Value)> {
    let groups = result["groups"].as_array().unwrap_or_else(|| panic!("no groups: {result}"));
    groups.iter().map(|g| (g["value"].clone(), g["count"].as_i64().unwrap(), g["columns"][column]["sum"].clone())).collect()
}

#[test]
fn totals_never_add_what_the_actor_cant_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    let columns = ["status", "quantity", "value", "placed_on", "supplier", "is_open"];
    let mine = e.call(&buyer, "totals", &json!({ "type": "Order", "columns": columns }));
    assert_eq!(mine["total"], 4, "{mine}");
    let of = |column: &str| mine["columns"][column].clone();
    assert_eq!(of("status")["counts"], json!([{ "value": "open", "count": 2 }, { "value": "done", "count": 2 }]));
    assert_eq!((of("quantity")["sum"].clone(), of("quantity")["max"].clone()), (json!(6), json!(2)));
    assert_eq!(of("value"), json!({ "withheld": true }));
    assert_eq!((of("placed_on")["from"].clone(), of("placed_on")["to"].clone()), (json!("2026-01-01"), json!("2026-06-06")));
    // O6 is with a supplier they can't read, which is said to be withheld and isn't one of the different ones.
    assert_eq!((of("supplier")["different"].clone(), of("supplier")["withheld_count"].clone()), (json!(2), json!(1)));
    assert_eq!((of("is_open")["yes"].clone(), of("is_open")["no"].clone()), (json!(2), json!(2)));

    let by = json!({ "type": "Order", "columns": ["quantity", "value"], "by": "supplier", "sort": "quantity" });
    let mine = e.call(&buyer, "totals", &by);
    assert_eq!(groups(&mine, "quantity"), [(json!("Supplier/erp:1"), 2, json!(3)), (json!({ "withheld": true }), 1, json!(2)), (json!("Supplier/erp:3"), 1, json!(1))]);
    assert_eq!((mine["groups"][0]["title"].clone(), mine["groups"][1]["title"].clone()), (json!("Acme"), Value::Null));
    assert_eq!(mine["groups"][0]["columns"]["value"], json!({ "withheld": true }));
    // Nor can they be put in order by it, which would say which is the biggest.
    let theirs = e.call(&controller, "totals", &json!({ "type": "Order", "columns": ["value"], "by": "supplier", "sort": "value" }));
    assert_eq!(groups(&theirs, "value"), [(json!("Supplier/erp:2"), 3, json!(3100)), (json!("Supplier/erp:1"), 2, json!(2500)), (json!("Supplier/erp:3"), 1, json!(100))]);
    // Dollars and euros aren't added.
    assert_eq!((theirs["columns"]["value"]["sum"].clone(), theirs["columns"]["value"]["currencies"].clone()), (Value::Null, json!(2)));
    assert_eq!(e.call(&buyer, "totals", &json!({ "type": "Order", "by": "value" }))["error"], "not_cleared");
    assert_eq!(e.call(&buyer, "totals", &json!({ "type": "Order", "filter": "value > money(1, 'USD')" }))["error"], "not_cleared");
}

#[test]
fn groups_come_a_page_at_a_time_and_months_newest_first() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (_, controller) = f.two(&mut e);
    let page = |e: &mut Engine<'_>, args: Value| e.call(&controller, "totals", &args);
    let second = page(&mut e, json!({ "type": "Order", "columns": ["quantity", "is_open"], "by": "supplier", "limit": 1, "offset": 1 }));
    assert_eq!(groups(&second, "quantity"), [(json!("Supplier/erp:1"), 2, json!(3))]);
    assert_eq!((second["groups_total"].clone(), second["total"].clone(), second["groups"][0]["columns"]["is_open"]["yes"].clone()), (json!(3), json!(6), json!(1)));
    let months = page(&mut e, json!({ "type": "Order", "filter": "is_open", "by": "placed_on" }));
    let names: Vec<&str> = months["groups"].as_array().unwrap().iter().map(|g| g["value"].as_str().unwrap()).collect();
    assert_eq!(names, ["2026-04", "2026-03", "2026-01"]);
    let none = page(&mut e, json!({ "type": "Order", "filter": "quantity > 1000", "columns": ["quantity"], "by": "status" }));
    assert_eq!((none["total"].clone(), none["groups"].clone()), (json!(0), json!([])));
}

#[test]
fn a_spread_can_weigh_and_find_its_values() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    let dollars = json!({ "type": "Order", "ids": ["O1", "O2", "O3", "O5", "O6"], "by": ["supplier"], "weigh": "value" });
    let theirs = e.call(&controller, "spread", &dollars);
    let values = spread_of(&theirs, "supplier")["values"].clone();
    assert_eq!((values[0]["title"].clone(), values[0]["sum"].clone()), (json!("Bolt"), json!({ "amount": 3100, "currency": "USD" })));
    assert_eq!(values[1]["sum"]["amount"], 2500);
    assert_eq!(e.call(&buyer, "spread", &dollars)["error"], "not_cleared");
    let found = |e: &mut Engine<'_>, who: &Actor, words: &str| counts(spread_of(&e.call(who, "spread", &json!({ "type": "Order", "by": ["supplier"], "find": words })), "supplier"));
    assert_eq!(found(&mut e, &controller, "BOL"), [(json!("Supplier/erp:2"), 3)]);
    // A name they can't read isn't found.
    assert_eq!(found(&mut e, &buyer, "bol"), []);
}

#[test]
fn a_list_puts_2_before_10_and_links_by_name() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    f.client().batch_execute("UPDATE objects.\"Order\" SET number = CASE _id WHEN 'O1' THEN '10' WHEN 'O2' THEN '9' WHEN 'O3' THEN '100 / b' WHEN 'O4' THEN '100 / a' ELSE 'Draft' END").unwrap();
    let list = |e: &mut Engine<'_>, who: &Actor, sort: &str, descending: bool| objects(&e.call(who, "query", &json!({ "type": "Order", "sort": sort, "descending": descending })));
    let up = list(&mut e, &controller, "number", false);
    assert_eq!(up, ["Order/O2", "Order/O1", "Order/O4", "Order/O3", "Order/O5", "Order/O6"]);
    assert_eq!(list(&mut e, &controller, "number", true), ["Order/O5", "Order/O6", "Order/O3", "Order/O4", "Order/O1", "Order/O2"]);
    // Acme, then Cog, and one whose supplier they can't read comes last, as an empty one does.
    assert_eq!(list(&mut e, &buyer, "supplier", false), ["Order/O1", "Order/O2", "Order/O4", "Order/O6"]);
}

#[test]
fn a_list_can_bring_the_signals_its_reader_sees() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    let checker = sepia_ontology::check::Checker::new(&f.compiled.ontology, None, &f.compiled.profiles);
    sepia_actions::flags::refresh(&mut f.client(), &f.compiled, &checker, None).unwrap();
    // One signal explained by something the buyer may not read.
    f.client().batch_execute("UPDATE sepia.flags SET level = 2 WHERE object_id = 'O1'").unwrap();
    let signals = |e: &mut Engine<'_>, who: &Actor| -> Vec<(String, Value)> {
        let found = e.call(who, "query", &json!({ "type": "Order", "filter": "is_open", "sort": "number", "signals": true }));
        found["records"].as_array().unwrap().iter().map(|r| (r["object"].as_str().unwrap().to_string(), r["signals"].clone())).collect()
    };
    let one = json!([{ "rule": "still_open", "severity": "low" }]);
    let theirs = signals(&mut e, &controller);
    assert!(theirs.len() > 1 && theirs.iter().all(|(_, s)| *s == one), "{theirs:?}");
    let buyers = signals(&mut e, &buyer);
    assert!(buyers.iter().any(|(o, s)| o == "Order/O1" && s.is_null()) && buyers.iter().any(|(_, s)| *s == one), "{buyers:?}");
    let plain = e.call(&controller, "query", &json!({ "type": "Order" }));
    assert!(plain["records"][0].get("signals").is_none());
    // Added up over the set and its groups, they're the same ones, and a group they can't name still says what's in it.
    let summed = |e: &mut Engine<'_>, who: &Actor| {
        let all = e.call(who, "totals", &json!({ "type": "Order", "filter": "is_open", "by": "supplier", "signals": true }));
        let ungrouped = e.call(who, "totals", &json!({ "type": "Order", "filter": "is_open", "signals": true }));
        assert_eq!(ungrouped["signals"], all["signals"], "{ungrouped}");
        let of = |v: &Value| v["signals"].as_array().unwrap().iter().map(|s| s["count"].as_u64().unwrap()).sum::<u64>();
        (of(&all), all["groups"].as_array().unwrap().iter().map(of).sum::<u64>())
    };
    for (who, listed) in [(&controller, &theirs), (&buyer, &buyers)] {
        let on = listed.iter().filter(|(_, s)| !s.is_null()).count() as u64;
        assert_eq!(summed(&mut e, who), (on, on));
    }
}

#[test]
fn a_spread_of_one_record_gives_one_range() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, _) = f.two(&mut e);
    f.client().batch_execute(r#"UPDATE objects."Order" SET weight = 12.5 WHERE _id = 'O1'; UPDATE objects."Order" SET weight = 2500000000 WHERE _id IN ('O2', 'O4')"#).unwrap();
    let one = e.call(&buyer, "spread", &json!({ "type": "Order", "ids": ["O1"], "by": ["weight", "quantity", "placed_on"] }));
    assert!(one.get("error").is_none(), "{one}");
    assert_eq!(spread_of(&one, "weight")["ranges"], json!([{ "from": 12.5, "to": 13.5, "count": 1 }]));
    assert_eq!(spread_of(&one, "quantity")["ranges"].as_array().unwrap().len(), 1);
    assert_eq!(spread_of(&one, "placed_on")["ranges"][0]["count"], 1);
    // Equal large values too, which once made the edges infinite.
    let same = e.call(&buyer, "spread", &json!({ "type": "Order", "ids": ["O2", "O4"], "by": ["weight"] }));
    assert_eq!(spread_of(&same, "weight")["ranges"][0]["count"], 2, "{same}");
}

#[test]
fn a_shared_lists_title_shows_only_to_a_holder_cleared_for_its_writer() {
    let f = Fixture::new();
    let mut e = f.engine();
    let (buyer, controller) = f.two(&mut e);
    // The buyer's own list, shared up: the controller is cleared for what the buyer was, so reads its title.
    let low = e.call(&buyer, "keep", &json!({ "title": "Chase these", "query": { "type": "Order", "filter": "is_open" } }))["id"].as_i64().unwrap();
    assert!(e.call(&buyer, "share", &json!({ "list": low, "person": "controller" })).get("error").is_none());
    let theirs = e.call(&controller, "lists", &json!({}));
    assert!(theirs["lists"].as_array().unwrap().iter().any(|l| l["id"] == low && l["title"] == "Chase these"), "{theirs}");
    // The controller's, shared down, with a title naming what the buyer can't read: it reaches them nowhere.
    let high = e.call(&controller, "keep", &json!({ "title": "Kestrel is on watch", "query": { "type": "Order", "filter": "is_open" } }))["id"].as_i64().unwrap();
    assert!(e.call(&controller, "share", &json!({ "list": high, "person": "buyer", "pin": true })).get("error").is_none());
    for read in [e.call(&buyer, "lists", &json!({ "counts": true })), e.call(&buyer, "lists", &json!({ "pinned": true })), e.call(&buyer, "list", &json!({ "list": high })), e.call(&buyer, "export", &json!({ "list": high }))] {
        assert!(!read.to_string().contains("Kestrel"), "the title reached the buyer: {read}");
    }
    assert_eq!(e.call(&buyer, "list", &json!({ "list": high }))["title"], "Shared by controller");
    assert_eq!(e.call(&controller, "list", &json!({ "list": high }))["title"], "Kestrel is on watch");
    // A list kept before writers were stamped counts as written by its owner, at their clearance now.
    f.client().execute("UPDATE sepia.views SET writer_level = 1000, writer_compartments = '{}' WHERE id = $1", &[&high]).unwrap();
    assert_eq!(e.call(&buyer, "list", &json!({ "list": high }))["title"], "Shared by controller");
    assert_eq!(e.call(&controller, "list", &json!({ "list": high }))["title"], "Kestrel is on watch");
}
