//! Undo windows: an action a pack lets wait goes ahead by itself after its countdown, unless someone
//! who may run it stops it first. Against real Postgres, with a small model and an installed app written by hand, since
//! the language has no `delay_seconds` and a pack declares it in app.yaml. Needs `docker compose up` in `deploy/`.
//!
//! Bolt is on the credit watch, so it and order O2 are confidential.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, waits};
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
    key_properties: [on_watch]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      on_watch: { type: boolean, required: true, meaning: "It's on the credit watch." }
    security:
      read: { level: internal, compartments: [procurement] }
      raise:
        - when: "on_watch"
          to: confidential
  Order:
    meaning: "An order placed with one supplier."
    title: number
    key_properties: [status]
    properties:
      number: { type: string, search: exact, required: true, meaning: "Its number." }
      status: { type: enum, values: [open, done], required: true, meaning: "Where it stands." }
      note: { type: string, meaning: "A note, owned by Sepia." }
      tracking_number: { type: string, meaning: "The carrier's number for it." }
      expedited_at: { type: timestamp, meaning: "When we asked the carrier to hurry." }
      new_eta: { type: date, meaning: "When the carrier now says it will come." }
    links:
      supplier: { to: Supplier, cardinality: one, inverse: orders, required: true, meaning: "Who it's with." }
    functions:
      is_open: { returns: boolean, expression: "status == 'open'", meaning: "It's not finished." }
    actions:
      remind:
        meaning: "Note a reminder on it."
        use_when: "It's been quiet."
        context: [note]
        params:
          note: { type: string, meaning: "The reminder." }
        allowed_if: "is_open"
        effects:
          - set: { note: params.note }
        undo: irreversible
      close:
        meaning: "Close it."
        use_when: "It's finished."
        context: [status]
        allowed_if: "is_open"
        effects:
          - set: { status: done }
        undo: irreversible
      review:
        meaning: "Note that someone looked at it."
        use_when: "Someone looked."
        context: [note]
        params:
          note: { type: string, meaning: "What they found." }
        effects:
          - set: { note: params.note }
        undo: irreversible
      expedite:
        meaning: "Pay the carrier to hurry."
        use_when: "We need it sooner."
        context: [tracking_number]
        params:
          budget: { type: money, meaning: "The most we'll pay." }
        allowed_if: "is_open && expedited_at == null"
        effects:
          - call: carrier.expedite
            with: { tracking: tracking_number, budget: params.budget }
        on_done:
          - set: { expedited_at: now(), new_eta: result.new_eta }
        undo: irreversible
    security:
      read: { level: internal, compartments: [procurement] }
      raise:
        - from: supplier
      actions:
        remind: { run: { level: internal }, eyes: 0 }
        close: { run: { level: internal }, eyes: 0 }
        review: { run: { level: internal }, eyes: 2 }
        expedite: { run: { level: confidential, compartments: [finance] }, eyes: 0 }
      releases:
        - { to: carrier, fields: [tracking_number, params.budget] }
"#;

const CARRIER: &str = r#"
connector: carrier
type: rest
security: { level: public }
operations:
  expedite:
    params:
      tracking: { type: string }
      budget: { type: money }
    returns:
      new_eta: { type: date }
    idempotent: true
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Supplier" (_id, _level, _first_sync, _last_change, name, on_watch) VALUES
    ('S1', 1, 1, 1, 'Acme', false),
    ('S2', 2, 1, 1, 'Bolt', true);
INSERT INTO objects."Order" (_id, _level, _first_sync, _last_change, number, status, tracking_number) VALUES
    ('O1', 1, 1, 1, 'O1', 'open', 'T-1'),
    ('O2', 2, 1, 1, 'O2', 'open', 'T-2'),
    ('O3', 1, 1, 1, 'O3', 'open', 'T-3');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Order', 'supplier', 'O1', 'Supplier', 'S1'),
    ('Order', 'supplier', 'O2', 'Supplier', 'S2'),
    ('Order', 'supplier', 'O3', 'Supplier', 'S1');
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    /// The model, with an app installed that gives `remind`, `review` and `expedite` a window of a minute.
    fn new() -> Self {
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: None, connectors: vec![("carrier".to_string(), CARRIER.to_string())] };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("undo", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn };
        let review = json!({ "apps": [{ "app": "orders", "undo_windows": [
            { "type": "Order", "action": "remind", "delay_seconds": 60 },
            { "type": "Order", "action": "review", "delay_seconds": 60 },
            { "type": "Order", "action": "expedite", "delay_seconds": 60 }
        ] }] });
        f.client()
            .execute("INSERT INTO sepia.model_releases (number, version, kind, ontology, bindings, review) VALUES (1, $1, 'publish', $2, '', $3)", &[&f.compiled.version, &MODEL, &review])
            .unwrap();
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &compartments, None).unwrap();
        e.authenticate(&token).unwrap()
    }

    /// A clerk, cleared for ordinary orders.
    fn clerk(&self, e: &mut Engine<'_>) -> Actor {
        self.actor(e, "clerk", "person", "internal", &["procurement"])
    }

    /// A manager, cleared for everything here.
    fn manager(&self, e: &mut Engine<'_>) -> Actor {
        self.actor(e, "manager", "person", "confidential", &["procurement", "finance"])
    }

    /// An agent that does routine work on ordinary orders.
    fn agent(&self, e: &mut Engine<'_>) -> Actor {
        self.actor(e, "follow_up", "agent", "internal", &["procurement"])
    }

    fn one(&self, sql: &str) -> Option<String> {
        self.client().query_opt(sql, &[]).unwrap().and_then(|r| r.get(0))
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }

    /// Makes the run's time up, as if its minute had passed.
    fn time_up(&self, run: i64) {
        self.client().execute("UPDATE sepia.runs SET goes_at = now() - interval '1 second' WHERE id = $1", &[&run]).unwrap();
    }

    fn note(&self, order: &str) -> Option<String> {
        self.one(&format!("SELECT note FROM objects.\"Order\" WHERE _id = '{order}'"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn run(object: &str, action: &str, key: &str, params: Value) -> Value {
    json!({ "object": object, "action": action, "params": params, "reason": "Testing.", "key": key })
}

fn id_of(reply: &Value) -> i64 {
    reply["run"].as_i64().unwrap_or_else(|| panic!("no run: {reply}"))
}

fn soon(e: &mut Engine<'_>, actor: &Actor) -> Vec<i64> {
    let decisions = e.call(actor, "decisions", &json!({}));
    decisions["going_ahead_soon"].as_array().unwrap_or_else(|| panic!("{decisions}")).iter().map(|r| r["run"].as_i64().unwrap()).collect()
}

// The countdown

#[test]
fn an_action_with_a_window_waits_its_time_then_goes_ahead_by_itself() {
    let f = Fixture::new();
    let mut e = f.engine();
    let agent = f.agent(&mut e);
    let clerk = f.clerk(&mut e);
    let scheduled = e.call(&agent, "run_action", &run("Order/O1", "remind", "k1", json!({ "note": "Chase the supplier." })));
    assert_eq!(scheduled["state"], "scheduled", "{scheduled}");
    let left = scheduled["seconds_left"].as_i64().unwrap();
    assert!((55..=60).contains(&left), "a minute's countdown: {scheduled}");
    assert!(scheduled["goes_at"].is_string());
    // Nothing has happened yet, and the record, Decisions and Home say so.
    assert_eq!(f.note("O1"), None);
    let id = id_of(&scheduled);
    assert_eq!(soon(&mut e, &clerk), [id]);
    let decisions = e.call(&clerk, "decisions", &json!({}));
    assert!(decisions["choices"].as_array().unwrap().iter().all(|c| c["run"] != id), "it waits on nobody's choice: {decisions}");
    let opened = e.call(&clerk, "open", &json!({ "object": "Order/O1" }));
    assert_eq!(opened["proposals"][0]["state"], "scheduled", "{opened}");
    assert_eq!(opened["proposals"][0]["you_can_stop"], true);
    // It can't be hurried, by whoever proposed it or anyone else.
    assert_eq!(e.call(&agent, "go_ahead", &json!({ "id": id }))["error"], "not_yet");
    assert_eq!(e.call(&clerk, "go_ahead", &json!({ "id": id }))["error"], "not_yours");

    // Before its time, Sepia's round leaves it be; after, it goes ahead as whoever proposed it.
    assert_eq!(waits::go_ahead_due(&mut e)["went"], json!([]));
    f.time_up(id);
    let went = waits::go_ahead_due(&mut e);
    assert_eq!(went["went"][0]["state"], "done", "{went}");
    assert_eq!(f.note("O1").as_deref(), Some("Chase the supplier."));
    let after = e.call(&clerk, "proposal", &json!({ "id": id }));
    assert_eq!(after["state"], "done", "{after}");
    assert!(after["went_ahead_at"].is_string() && after["waited_until"].is_string(), "{after}");
    assert_eq!(soon(&mut e, &clerk), Vec::<i64>::new());
    // The early try is on the record too, refused.
    assert_eq!(f.count(&format!("SELECT count(*) FROM sepia.audit WHERE actor_id = 'follow_up' AND tool = 'go_ahead' AND args->>'id' = '{id}'")), 2);
    // It went once.
    assert_eq!(waits::go_ahead_due(&mut e)["went"], json!([]));
}

#[test]
fn stopping_it_means_nothing_happens_and_says_who_stopped_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let agent = f.agent(&mut e);
    let clerk = f.clerk(&mut e);
    let id = id_of(&e.call(&agent, "run_action", &run("Order/O1", "remind", "k1", json!({ "note": "Chase the supplier." }))));
    // Whoever may run the action may stop it, though they didn't propose it.
    let stopped = e.call(&clerk, "stop_run", &json!({ "id": id }));
    assert_eq!(stopped["state"], "stopped", "{stopped}");
    assert_eq!(stopped["stopped_by"], "clerk");
    assert!(stopped["stopped_at"].is_string());
    assert_eq!(f.count(&format!("SELECT count(*) FROM sepia.audit WHERE actor_id = 'clerk' AND tool = 'stop_run' AND args->>'id' = '{id}'")), 1);
    // Its time coming changes nothing.
    f.time_up(id);
    assert_eq!(waits::go_ahead_due(&mut e)["went"], json!([]));
    assert_eq!(f.note("O1"), None);
    // The agent's own record of its runs says so too.
    let seen = e.call(&agent, "proposal", &json!({ "id": id }));
    assert_eq!(seen["state"], "stopped", "{seen}");
    assert_eq!(seen["stopped_by"], "clerk");
    let decided = e.call(&clerk, "decided", &json!({ "outcome": "stopped" }));
    assert!(decided.to_string().contains(&format!("\"run\":{id}")), "{decided}");
    // It can't be stopped twice, and the action can be asked for again.
    assert_eq!(e.call(&clerk, "stop_run", &json!({ "id": id }))["error"], "not_waiting");
    assert_eq!(e.call(&agent, "run_action", &run("Order/O1", "remind", "k2", json!({ "note": "Again." })))["state"], "scheduled");
}

#[test]
fn one_at_a_time_holds_while_it_waits() {
    let f = Fixture::new();
    let mut e = f.engine();
    let agent = f.agent(&mut e);
    let clerk = f.clerk(&mut e);
    e.call(&agent, "run_action", &run("Order/O1", "remind", "k1", json!({ "note": "One." })));
    assert_eq!(e.call(&clerk, "run_action", &run("Order/O1", "remind", "c1", json!({ "note": "Two." })))["error"], "already_running");
}

#[test]
fn only_a_person_can_stop_it_from_their_own_account() {
    let f = Fixture::new();
    let mut e = f.engine();
    let agent = f.agent(&mut e);
    let clerk = f.clerk(&mut e);
    let id = id_of(&e.call(&agent, "run_action", &run("Order/O1", "remind", "k1", json!({ "note": "Chase." }))));
    let mut through = clerk.clone();
    through.via = Some("session:1".to_string());
    assert_eq!(e.call(&through, "proposal", &json!({ "id": id }))["you_can_stop"], false);
    // It only reads, so it can't write at all.
    assert_eq!(e.call(&through, "stop_run", &json!({ "id": id }))["error"], "reads_only");
    // Nor can an agent stop another's, or its own: stopping is a person's check.
    let other = f.actor(&mut e, "other", "agent", "internal", &["procurement"]);
    assert_eq!(e.call(&other, "stop_run", &json!({ "id": id }))["error"], "people_only");
    assert_eq!(e.call(&agent, "stop_run", &json!({ "id": id }))["error"], "people_only");
    assert_eq!(f.one(&format!("SELECT state FROM sepia.runs WHERE id = {id}")).as_deref(), Some("pending"));
}

#[test]
fn an_action_with_no_window_runs_at_once_as_before() {
    let f = Fixture::new();
    let mut e = f.engine();
    let agent = f.agent(&mut e);
    let done = e.call(&agent, "run_action", &run("Order/O1", "close", "k1", json!({})));
    assert_eq!(done["state"], "done", "{done}");
    assert!(done.get("goes_at").is_none());
}

#[test]
fn approvals_still_come_first_and_then_it_goes_ahead_at_once() {
    let f = Fixture::new();
    let mut e = f.engine();
    let agent = f.agent(&mut e);
    let clerk = f.clerk(&mut e);
    let waiting = e.call(&agent, "run_action", &run("Order/O1", "review", "k1", json!({ "note": "Looked." })));
    assert_eq!(waiting["state"], "waiting", "{waiting}");
    assert!(waiting.get("goes_at").is_none(), "{waiting}");
    let approved = e.call(&clerk, "decide", &json!({ "id": id_of(&waiting), "decision": "approve" }));
    assert_eq!(approved["state"], "done", "{approved}");
    assert_eq!(f.note("O1").as_deref(), Some("Looked."));
}

#[test]
fn a_call_to_another_system_goes_to_the_outbox_only_when_its_time_is_up() {
    let f = Fixture::new();
    let mut e = f.engine();
    let manager = f.manager(&mut e);
    let budget = json!({ "amount": 50, "currency": "USD" });
    let scheduled = e.call(&manager, "run_action", &run("Order/O1", "expedite", "k1", json!({ "budget": budget })));
    assert_eq!(scheduled["state"], "scheduled", "{scheduled}");
    let id = id_of(&scheduled);
    assert_eq!(f.count("SELECT count(*) FROM sepia.outbox"), 0, "nothing leaves while it waits");
    f.time_up(id);
    let went = waits::go_ahead_due(&mut e);
    assert_eq!(went["went"][0]["state"], "pending", "it's sent like an approved run: {went}");
    let row = f.client().query_one("SELECT system, operation FROM sepia.outbox WHERE run_id = $1", &[&id]).unwrap();
    assert_eq!((row.get::<_, String>(0), row.get::<_, String>(1)), ("carrier".to_string(), "expedite".to_string()));
    // Once sent, it's a pending run like any other, and can't be stopped.
    let seen = e.call(&manager, "proposal", &json!({ "id": id }));
    assert_eq!(seen["state"], "pending", "{seen}");
    assert_eq!(e.call(&manager, "stop_run", &json!({ "id": id }))["error"], "not_waiting");
}

#[test]
fn what_stopped_being_allowed_while_it_waited_doesnt_go_ahead() {
    let f = Fixture::new();
    let mut e = f.engine();
    let agent = f.agent(&mut e);
    let clerk = f.clerk(&mut e);
    let id = id_of(&e.call(&agent, "run_action", &run("Order/O3", "remind", "k1", json!({ "note": "Chase." }))));
    // Someone closes the order meanwhile, so `is_open` no longer holds.
    f.client().execute("UPDATE objects.\"Order\" SET status = 'done' WHERE _id = 'O3'", &[]).unwrap();
    f.time_up(id);
    waits::go_ahead_due(&mut e);
    let seen = e.call(&clerk, "proposal", &json!({ "id": id }));
    assert_eq!(seen["state"], "stopped", "{seen}");
    assert_eq!(seen["stopped_by"], "sepia");
    assert_eq!(f.note("O3"), None);
}

#[test]
fn a_proposer_who_cant_act_any_more_doesnt_take_it_ahead() {
    let f = Fixture::new();
    let mut e = f.engine();
    let agent = f.agent(&mut e);
    let id = id_of(&e.call(&agent, "run_action", &run("Order/O1", "remind", "k1", json!({ "note": "Chase." }))));
    f.client().execute("UPDATE sepia.actors SET disabled_at = now() WHERE id = 'follow_up'", &[]).unwrap();
    f.time_up(id);
    let went = waits::go_ahead_due(&mut e);
    assert_eq!(went["went"][0]["state"], "stopped", "{went}");
    assert_eq!(f.note("O1"), None);
    assert_eq!(f.one(&format!("SELECT stopped_by FROM sepia.runs WHERE id = {id}")).as_deref(), Some("sepia"));
    assert_eq!(f.count(&format!("SELECT count(*) FROM sepia.audit WHERE actor_id = 'sepia' AND tool = 'go_ahead' AND args->>'id' = '{id}'")), 1);
}

#[test]
fn a_run_whose_record_is_gone_is_stopped_not_tried_for_ever() {
    let f = Fixture::new();
    let mut e = f.engine();
    let agent = f.agent(&mut e);
    let id = id_of(&e.call(&agent, "run_action", &run("Order/O1", "remind", "k1", json!({ "note": "Chase." }))));
    // Its record goes while it waits, as an app's records do when the app is rolled back.
    f.client().execute("DELETE FROM objects.\"Order\" WHERE _id = 'O1'", &[]).unwrap();
    f.time_up(id);
    let went = waits::go_ahead_due(&mut e);
    assert_eq!(went["went"][0]["state"], "stopped", "{went}");
    assert_eq!(f.one(&format!("SELECT stopped_by FROM sepia.runs WHERE id = {id}")).as_deref(), Some("sepia"));
    // Nothing is left to try, and the next round finds nothing.
    assert_eq!(waits::go_ahead_due(&mut e)["went"], json!([]));
    let why = f.one(&format!("SELECT message FROM sepia.runs WHERE id = {id}")).unwrap_or_default();
    assert!(why.starts_with("It couldn't go ahead when its time was up ("), "{why}");
}

// The guard

#[test]
fn guard_a_hidden_run_isnt_listed_and_cant_be_stopped() {
    let f = Fixture::new();
    let mut e = f.engine();
    let manager = f.manager(&mut e);
    let clerk = f.clerk(&mut e);
    // O2 is confidential: the clerk can't see it, so nor the run on it.
    let hidden = id_of(&e.call(&manager, "run_action", &run("Order/O2", "remind", "m1", json!({ "note": "Bolt's late." }))));
    // Expedite needs finance to run, so the clerk can't stop it either, even on an order they can read.
    let finance = id_of(&e.call(&manager, "run_action", &run("Order/O1", "expedite", "m2", json!({ "budget": { "amount": 50, "currency": "USD" } }))));
    assert_eq!(soon(&mut e, &manager), [hidden, finance]);
    assert_eq!(soon(&mut e, &clerk), Vec::<i64>::new());
    let decisions = e.call(&clerk, "decisions", &json!({})).to_string();
    assert!(!decisions.contains("Bolt") && !decisions.contains("O2"), "{decisions}");
    // Stopping one looks just like stopping one that isn't there.
    for id in [hidden, finance] {
        assert_eq!(e.call(&clerk, "stop_run", &json!({ "id": id })), e.call(&clerk, "stop_run", &json!({ "id": 99_999 })));
    }
    assert_eq!(f.count("SELECT count(*) FROM sepia.runs WHERE stopped_by IS NOT NULL"), 0);
    // The manager may stop both.
    assert_eq!(e.call(&manager, "stop_run", &json!({ "id": hidden }))["state"], "stopped");
    assert_eq!(e.call(&manager, "stop_run", &json!({ "id": finance }))["state"], "stopped");
}
