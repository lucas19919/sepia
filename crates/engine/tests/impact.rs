//! Impact before change, on the unseen sample's model with one more signal, and a change written by
//! hand: it takes out an order's delivery date and an invoice's dunning level, counts fewer orders as open, and puts an
//! order's value at confidential. Before it's published, its review lists the boards, lists, agents, measures and rules
//! that use what it touches, what breaks, and who would see more or less. And the guard: a reviewer isn't told of a
//! board, list, agent or rule above their clearance, and who sees more or less names only what they're cleared for.
//! Needs `docker compose up` in `deploy/`.
//!
//! Rosa is cleared for everything, with no role, so her rail shows Build. Olga looks after the model outside finance,
//! at confidential. Fred is in finance at internal, and Clara is a clerk at internal, without Build.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, manager};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO sepia.roles (id, name, spaces) VALUES ('data', 'Data manager', '{build,decisions,explore}'), ('clerk', 'Receivables clerk', '{decisions,explore}');
"#;

/// A signal on invoices that reads whether their order is open, so a change to orders reaches it.
const SIGNAL: &str = "      for_open_order:\n        kind: flag\n        when: \"order.is_open && is_overdue\"\n        severity: low\n        meaning: \"An overdue invoice whose order is still open.\"\n      overdue:\n";

fn read(file: &str) -> String {
    std::fs::read_to_string(format!("{}/../../samples/unseen/model/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn replaced(text: &str, find: &str, with: &str) -> String {
    assert!(text.contains(find), "the sample no longer has {find:?}");
    text.replacen(find, with, 1)
}

struct Fixture {
    compiled: Compiled,
    ontology: String,
    bindings: String,
    mail: String,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let ontology = replaced(&read("ontology.yaml"), "      overdue:\n", SIGNAL);
        let bindings = read("bindings.yaml");
        let mail = read("connectors/mail.yaml");
        let inputs = Inputs { ontology: ontology.clone(), bindings: Some(bindings.clone()), connectors: vec![("mail".to_string(), mail.clone())] };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("impact", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, ontology, bindings, mail, name, dsn }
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

    /// The change, waiting for review, as a person in finance described it.
    fn change(&self) {
        let mut ontology = self.ontology.clone();
        for (find, with) in [
            ("      delivery_date:\n        type: date\n        meaning: \"The delivery date on the order.\"\n", ""),
            ("key_properties: [status, ordered_on, delivery_date, order_value, is_open]", "key_properties: [status, ordered_on, order_value, is_open]"),
            ("status in ['open', 'part_delivered']\"", "status == 'open'\""),
            ("      read: { level: internal }\n      # An order is as secret as its customer.\n", "      read: { level: internal }\n      properties:\n        order_value: { level: confidential }\n      # An order is as secret as its customer.\n"),
            ("      dunning_level:\n        type: integer\n        meaning: \"How many reminders we've sent, from 0 (none) to 3.\"\n        aliases: [Mahnstufe, reminders]\n", ""),
            ("key_properties: [due_date, amount, outstanding, dunning_level, is_overdue]", "key_properties: [due_date, amount, outstanding, is_overdue]"),
            ("context: [due_date, days_overdue, outstanding, dunning_level, reminded_at,", "context: [due_date, days_overdue, outstanding, reminded_at,"),
        ] {
            ontology = replaced(&ontology, find, with);
        }
        let bindings = replaced(&replaced(&self.bindings, "      delivery_date: lief_dat\n", ""), "      dunning_level: mahn\n", "");
        let draft = Inputs { ontology: ontology.clone(), bindings: Some(bindings.clone()), connectors: vec![("mail".to_string(), self.mail.clone())] };
        compile_full(&draft).unwrap_or_else(|outcome| panic!("the change doesn't compile: {:#?}", outcome.errors));
        let seed = json!({
            "kind": "grow",
            "version": self.compiled.version,
            "ontology": self.ontology,
            "bindings": self.bindings,
            "connectors": [["mail", self.mail]],
            "wanted": "Tidy orders and invoices.",
        });
        let levels: Vec<String> = self.compiled.ontology.levels.clone();
        let compartments = vec!["finance".to_string()];
        self.client()
            .execute(
                "INSERT INTO sepia.onboardings (name, goal, levels, sources, state, ontology, bindings, seed, started_by, started_level, started_compartments)
                 VALUES ('tidy', 'Tidy orders and invoices.', $1, '{}', 'drafted', $2, $3, $4, 'rosa', 3, $5)",
                &[&levels, &ontology, &bindings, &seed, &compartments],
            )
            .unwrap();
    }

    fn board(&self, owner: &str, title: &str, level: i32, compartments: &[&str], charts: &[(&str, &str, Value)]) -> i64 {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let mut client = self.client();
        let id: i64 = client
            .query_one("INSERT INTO sepia.dashboards (owner, title, writer_level, writer_compartments) VALUES ($1, $2, $3, $4) RETURNING id", &[&owner, &title, &level, &compartments])
            .unwrap()
            .get(0);
        for (place, (chart, kind, source)) in charts.iter().enumerate() {
            client
                .execute(
                    "INSERT INTO sepia.widgets (dashboard_id, position, title, kind, source, writer_level, writer_compartments) VALUES ($1, $2, $3, $4, $5, $6, $7)",
                    &[&id, &(place as i32), chart, kind, source, &level, &compartments],
                )
                .unwrap();
        }
        id
    }

    fn list(&self, owner: &str, title: &str, spec: Value) -> i64 {
        let ty = spec["type"].as_str().unwrap().to_string();
        self.client().query_one("INSERT INTO sepia.views (owner, title, type, spec) VALUES ($1, $2, $3, $4) RETURNING id", &[&owner, &title, &ty, &spec]).unwrap().get(0)
    }

    fn agent(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str], trigger: Value) {
        self.actor(e, id, "agent", level, compartments, None);
        let handles: Vec<String> = trigger["flags"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        self.client().execute("INSERT INTO sepia.agents (id, task, handles, trigger) VALUES ($1, 'Look after it.', $2, $3)", &[&id, &handles, &trigger]).unwrap();
    }

    /// What the audit log says was withheld from this person's reads of the change.
    fn withheld(&self, actor: &str) -> Vec<String> {
        let rows = self.client().query("SELECT withheld FROM sepia.audit WHERE actor_id = $1 AND tool = 'change' ORDER BY id", &[&actor]).unwrap();
        rows.iter().flat_map(|r| r.get::<_, Vec<String>>(0)).collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn touches(e: &mut Engine<'_>, reader: &Actor) -> Value {
    let seen = e.call(reader, "change", &json!({ "name": "tidy" }));
    assert!(seen.get("error").is_none(), "{seen}");
    seen["touches"].clone()
}

fn said(list: &Value, key: &str) -> Vec<String> {
    list.as_array().unwrap_or_else(|| panic!("not a list: {list}")).iter().map(|v| v[key].as_str().unwrap().to_string()).collect()
}

fn find<'v>(list: &'v Value, key: &str, value: &str) -> &'v Value {
    list.as_array().unwrap().iter().find(|v| v[key] == value).unwrap_or_else(|| panic!("no {value} in {list}"))
}

/// What a change touches, for whoever is cleared for all of it, and for a reviewer outside finance, who isn't told of
/// anything above them: not the board, list, agents or signal only finance may read, and not who in finance sees less.
#[test]
fn a_change_lists_what_uses_what_it_touches_what_breaks_and_who_sees_more_or_less() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "person", "restricted", &["finance"], None);
    let olga = f.actor(&mut e, "olga", "person", "confidential", &[], Some("data"));
    f.actor(&mut e, "fred", "person", "internal", &["finance"], None);
    let clara = f.actor(&mut e, "clara", "person", "internal", &[], Some("clerk"));
    f.change();

    // Olga's board reads a delivery date and how many orders are open. Rosa's, written in finance, reads delivery dates
    // and dunning levels.
    let orders = f.board("olga", "Order book", 2, &[], &[
        ("Deliveries due", "table", json!({ "tool": "query", "args": { "type": "Order", "fields": ["order_number", "delivery_date"] } })),
        ("Open orders", "number", json!({ "tool": "metric", "args": { "name": "Order.open_order_count" } })),
        ("Customers", "number", json!({ "tool": "metric", "args": { "name": "Customer.count" } })),
    ]);
    let close = f.board("rosa", "Finance close", 3, &["finance"], &[
        ("Late deliveries", "table", json!({ "tool": "query", "args": { "type": "Order", "fields": ["delivery_date"] } })),
        ("Dunning", "table", json!({ "tool": "query", "args": { "type": "Invoice", "fields": ["invoice_number", "dunning_level"] } })),
    ]);
    f.list("olga", "Orders by delivery", json!({ "type": "Order", "sort": "delivery_date" }));
    f.list("rosa", "Dunned twice", json!({ "type": "Invoice", "filter": "dunning_level >= 2" }));
    f.list("olga", "Every customer", json!({ "type": "Customer" }));
    f.agent(&mut e, "planner", "internal", &[], json!({ "every_minutes": 60, "type": "Order", "filter": "delivery_date != null" }));
    f.agent(&mut e, "sealed", "restricted", &["finance"], json!({ "changed": "Order", "filter": "delivery_date != null" }));
    f.agent(&mut e, "chaser", "internal", &["finance"], json!({ "flags": ["Invoice.for_open_order"] }));

    // Rosa is cleared for everything, and sees all of it.
    let hers = touches(&mut e, &rosa);
    assert_eq!(said(&hers["measures"], "said"), ["Open orders, on customers", "Open order count, on orders"], "{hers}");
    assert_eq!(said(&hers["rules"], "said"), ["For open order, on invoices"], "{hers}");
    assert_eq!(find(&hers["rules"], "name", "for_open_order")["reads"], json!(["Is open, on orders"]));
    assert_eq!(said(&hers["boards"], "title"), ["Order book", "Finance close"], "{hers}");
    let book = find(&hers["boards"], "title", "Order book");
    assert_eq!(said(&book["charts"], "title"), ["Deliveries due", "Open orders"], "the chart of customers reads nothing that changes: {book}");
    assert_eq!(said(&hers["lists"], "title"), ["Orders by delivery", "Dunned twice"], "{hers}");
    assert_eq!(said(&hers["agents"], "id"), ["chaser", "planner", "sealed"], "{hers}");
    assert_eq!(find(&hers["agents"], "id", "chaser")["how"], json!(["handles the signal for open order, on invoices"]));
    assert_eq!(find(&hers["agents"], "id", "chaser")["breaks"], false);
    // What breaks: everything that reads what's taken out, and why.
    let broken: Vec<String> = said(&hers["breaks"], "name");
    assert_eq!(broken, ["Deliveries due, on Order book", "Late deliveries, on Finance close", "Dunning, on Finance close", "Orders by delivery", "Dunned twice", "planner", "sealed"], "{hers}");
    assert_eq!(find(&hers["breaks"], "name", "Dunned twice")["why"], json!(["Dunning level, on invoices is taken out"]));
    assert_eq!(find(&hers["breaks"], "name", "planner")["why"], json!(["it looks at orders every 60 minutes, but Delivery date, on orders is taken out"]));
    // Who sees less: everyone loses delivery dates, and the two at internal lose an order's value.
    let value = find(&hers["sees"], "name", "Order value, on orders");
    assert_eq!((value["was"].as_str(), value["now"].as_str(), value["less"].as_i64(), value["more"].as_i64()), (Some("internal"), Some("confidential"), Some(2), Some(0)), "{hers}");
    assert_eq!(find(&hers["sees"], "name", "Dunning level, on invoices")["less"], 2, "Rosa and Fred are in finance: {hers}");
    assert_eq!((hers["more"].as_i64(), hers["less"].as_i64()), (Some(0), Some(4)), "{hers}");
    assert_eq!(hers["above"], false, "nothing that breaks is above Rosa: {hers}");

    // Olga sees only what she may read. The orders' part is hers, so what uses it is, where she's cleared for it.
    let hers = touches(&mut e, &olga);
    assert_eq!(said(&hers["measures"], "said"), ["Open orders, on customers", "Open order count, on orders"], "{hers}");
    assert_eq!(hers["rules"], json!([]), "the signal is finance's, so it isn't named or counted: {hers}");
    assert_eq!(said(&hers["boards"], "title"), ["Order book"], "{hers}");
    assert_eq!(said(&hers["lists"], "title"), ["Orders by delivery"], "{hers}");
    assert_eq!(said(&hers["agents"], "id"), ["planner"], "{hers}");
    assert_eq!(said(&hers["breaks"], "name"), ["Deliveries due, on Order book", "Orders by delivery", "planner"], "{hers}");
    let names: Vec<String> = said(&hers["sees"], "name");
    assert_eq!(names, ["Delivery date, on orders", "Order value, on orders"], "invoices aren't hers to read: {hers}");
    assert_eq!(find(&hers["sees"], "name", "Delivery date, on orders")["less"], 4);
    let text = hers.to_string();
    for hidden in ["Finance close", "Late deliveries", "Dunning", "dunning", "Dunned twice", "sealed", "chaser", "for open order", "For open order", "finance", "restricted", "Invoice"] {
        assert!(!text.contains(hidden), "{hidden} reached a reviewer not cleared for it: {text}");
    }
    // What was kept from her is on the record.
    let withheld = f.withheld("olga");
    for kept in [format!("board:{close}"), "agent:sealed".to_string(), "agent:chaser".to_string(), "Invoice.for_open_order".to_string()] {
        assert!(withheld.contains(&kept), "{kept} isn't in what the audit log says was withheld: {withheld:?}");
    }
    assert!(!withheld.contains(&format!("board:{orders}")), "{withheld:?}");

    // Finance's board, list and agent would break too. Olga is told there's something, with no name and no count, and
    // her publish is held. Rosa, who sees all of it, may publish: hers goes on to the worker, which isn't here.
    assert_eq!(hers["above"], true, "{hers}");
    let worker = manager::Worker { program: "no-worker-here".into(), python: None, store: f.dsn.clone(), model_dir: std::env::temp_dir(), drafts_dir: None };
    let held = manager::onboarding_step(&mut e, &olga, &worker, "tidy", &json!({ "do": "publish" }));
    assert_eq!(held["error"], "breaks_above_you", "{held}");
    let said = held.to_string();
    for hidden in ["Finance close", "Dunned twice", "sealed", "chaser", "finance", "2", "3"] {
        assert!(!said.contains(hidden), "{hidden} reached a reviewer not cleared for it: {said}");
    }
    let hers = manager::onboarding_step(&mut e, &rosa, &worker, "tidy", &json!({ "do": "publish" }));
    assert_ne!(hers["error"], "breaks_above_you", "Rosa is cleared for what breaks: {hers}");

    // Someone without Build gets nothing of it.
    assert_eq!(e.call(&clara, "change", &json!({ "name": "tidy" }))["error"], "not_a_model_manager");
}

/// The same on maritime, which knows nothing of orders: taking out a vessel's tonnage breaks a board's chart, the list
/// sorted by it and the agent that looks at heavy vessels. Everything about a vessel reads the sanctions chain, which
/// reaches a restricted value, so only someone cleared for everything may review it, and hiding is tested on unseen.
#[test]
fn on_maritime_taking_out_a_vessels_tonnage_breaks_what_reads_it() {
    let read = |file: &str| std::fs::read_to_string(format!("{}/../../samples/maritime/model/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let (ontology, bindings) = (read("ontology.yaml"), read("bindings.yaml"));
    let compiled = compile_full(&Inputs { ontology: ontology.clone(), bindings: Some(bindings.clone()), connectors: vec![] }).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let data = "INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
        INSERT INTO sepia.syncs (version) VALUES ('{version}');
        INSERT INTO sepia.roles (id, name, spaces) VALUES ('data', 'Data manager', '{build,explore}');".replace("{version}", &compiled.version);
    let (name, dsn) = store::seeded("impact", &compiled.ontology, &data);
    struct Dropped(String);
    impl Drop for Dropped {
        fn drop(&mut self) {
            store::drop(&self.0);
        }
    }
    let _dropped = Dropped(name);
    let mut client = Client::connect(&dsn, NoTls).unwrap();
    let mut e = Engine::open(&compiled, &dsn).unwrap();
    let mut add = |id: &str, kind: &str, level: &str, compartments: &[&str]| {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        actors::add(&mut client, &compiled.ontology, id, kind, level, &compartments, None).unwrap()
    };
    let (rosa, olga) = (add("rosa", "person", "restricted", &["screening"]), add("olga", "person", "confidential", &[]));
    add("heavy", "agent", "internal", &[]);
    let (rosa, olga) = (e.authenticate(&rosa).unwrap(), e.authenticate(&olga).unwrap());
    let mut client = Client::connect(&dsn, NoTls).unwrap();
    client.execute("UPDATE sepia.actors SET role = 'data' WHERE id = 'olga'", &[]).unwrap();

    let draft = replaced(&ontology, "      gross_tonnage:\n        type: integer\n        meaning: \"The vessel's gross tonnage.\"\n", "");
    let draft_bindings = replaced(&bindings, "      gross_tonnage: gt\n", "");
    compile_full(&Inputs { ontology: draft.clone(), bindings: Some(draft_bindings.clone()), connectors: vec![] }).unwrap_or_else(|o| panic!("the change doesn't compile: {:#?}", o.errors));
    let seed = json!({ "kind": "grow", "version": compiled.version, "ontology": ontology, "bindings": bindings, "connectors": [], "wanted": "Drop the tonnage." });
    let levels = compiled.ontology.levels.clone();
    client
        .execute(
            "INSERT INTO sepia.onboardings (name, goal, levels, sources, state, ontology, bindings, seed, started_by, started_level, started_compartments)
             VALUES ('tidy', 'Drop the tonnage.', $1, '{}', 'drafted', $2, $3, $4, 'olga', 2, '{}')",
            &[&levels, &draft, &draft_bindings, &seed],
        )
        .unwrap();
    client.execute("INSERT INTO sepia.views (owner, title, type, spec) VALUES ('olga', 'Biggest first', 'Vessel', $1)", &[&json!({ "type": "Vessel", "sort": "gross_tonnage" })]).unwrap();
    let board: i64 = client.query_one("INSERT INTO sepia.dashboards (owner, title, writer_level, writer_compartments) VALUES ('rosa', 'Screening desk', 3, '{screening}') RETURNING id", &[]).unwrap().get(0);
    client
        .execute(
            "INSERT INTO sepia.widgets (dashboard_id, position, title, kind, source, writer_level, writer_compartments) VALUES ($1, 0, 'Tonnage', 'table', $2, 3, '{screening}')",
            &[&board, &json!({ "tool": "query", "args": { "type": "Vessel", "fields": ["name", "gross_tonnage"] } })],
        )
        .unwrap();
    client.execute("INSERT INTO sepia.agents (id, task, handles, trigger) VALUES ('heavy', 'Look at heavy vessels.', '{}', $1)", &[&json!({ "every_minutes": 1440, "type": "Vessel", "filter": "gross_tonnage > 100000" })]).unwrap();

    let hers = touches(&mut e, &rosa);
    assert_eq!(said(&hers["boards"], "title"), ["Screening desk"], "{hers}");
    assert_eq!(said(&hers["breaks"], "name"), ["Tonnage, on Screening desk", "Biggest first", "heavy"], "{hers}");
    assert_eq!(find(&hers["breaks"], "name", "heavy")["why"], json!(["it looks at vessels every 1440 minutes, but Gross tonnage, on vessels is taken out"]));
    assert_eq!(find(&hers["sees"], "name", "Gross tonnage, on vessels")["less"], 2, "Rosa and Olga could read it: {hers}");
    // Olga isn't cleared for everything a vessel reads, so the change isn't hers to read at all.
    assert_eq!(e.call(&olga, "change", &json!({ "name": "tidy" }))["error"], "not_found");
}
