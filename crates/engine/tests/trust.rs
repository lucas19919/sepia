//! Trust that's earned, against real Postgres, with a small model and rows written by hand.
//! Needs `docker compose up` in `deploy/`.
//!
//! Chaser is an internal agent that works for Maya. Dana and Sam are internal clerks, and Rosa and Maya are cleared
//! for everything, so they may manage. Invoices I1 to I12 are for 1,000 to 12,000 EUR, I13 is for 13,000 EUR until it's
//! made secret, I14 is for 300 CHF, and a case has no amount at all. The auditor is an agent cleared for everything.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [finance]
object_types:
  Invoice:
    meaning: "A bill we sent."
    title: number
    key_properties: [amount]
    properties:
      number: { type: string, search: exact, required: true, meaning: "Its number." }
      amount: { type: money, required: true, meaning: "What it's for." }
      secret: { type: boolean, required: true, meaning: "Nobody below confidential may know of it." }
      note: { type: string, meaning: "A note." }
    actions:
      remind:
        meaning: "Send a reminder."
        use_when: "It's late."
        context: [amount]
        effects:
          - set: { note: "'Reminded.'" }
        undo: irreversible
      write_off:
        meaning: "Write some of it off."
        use_when: "It won't be paid."
        context: [amount]
        params:
          amount: { type: money, meaning: "How much." }
        effects:
          - set: { note: "'Written off.'" }
        undo: irreversible
    security:
      read: { level: internal }
      raise:
        - when: "secret"
          to: confidential
      actions:
        remind: { run: { level: internal }, eyes: 2 }
        write_off: { run: { level: internal }, eyes: 2 }
  Case:
    meaning: "Something a customer asked about."
    title: label
    key_properties: [open]
    properties:
      label: { type: string, required: true, meaning: "What it's about." }
      open: { type: boolean, required: true, meaning: "It's still open." }
    actions:
      close:
        meaning: "Close it."
        use_when: "It's answered."
        context: [open]
        effects:
          - set: { open: false }
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        close: { run: { level: internal }, eyes: 2 }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Invoice" (_id, _level, _first_sync, _last_change, number, amount__amount, amount__currency, secret)
    SELECT 'I' || n, 1, 1, 1, 'I-' || n, n * 1000, 'EUR', false FROM generate_series(1, 13) n;
INSERT INTO objects."Invoice" (_id, _level, _first_sync, _last_change, number, amount__amount, amount__currency, secret) VALUES
    ('I14', 1, 1, 1, 'I-14', 300, 'CHF', false);
INSERT INTO objects."Case" (_id, _level, _first_sync, _last_change, label, open)
    SELECT 'C' || n, 1, 1, 1, 'Case ' || n, true FROM generate_series(1, 12) n;
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        Self::with_model(MODEL)
    }

    /// The same data on another version of the model, such as one where an action asks for more eyes.
    fn with_model(model: &str) -> Self {
        let inputs = Inputs { ontology: model.to_string(), bindings: None, connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("trust", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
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

    fn execute(&self, sql: &str) {
        self.client().batch_execute(sql).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

struct People {
    dana: Actor,
    rosa: Actor,
    maya: Actor,
    chaser: Actor,
    auditor: Actor,
}

fn people(f: &Fixture, e: &mut Engine<'_>) -> People {
    let p = People {
        dana: f.actor(e, "dana", "person", "internal", &[]),
        rosa: f.actor(e, "rosa", "person", "restricted", &["finance"]),
        maya: f.actor(e, "maya", "person", "restricted", &["finance"]),
        chaser: f.actor(e, "chaser", "agent", "internal", &[]),
        auditor: f.actor(e, "auditor", "agent", "restricted", &["finance"]),
    };
    f.actor(e, "sam", "person", "internal", &[]);
    for agent in ["chaser", "auditor"] {
        sepia_engine::agents::set(&mut f.client(), agent, "Chase what's owed.", &[], None).unwrap();
    }
    f.execute("UPDATE sepia.actors SET works_for = 'maya' WHERE id IN ('chaser', 'auditor')");
    p
}

fn ok(reply: Value) -> Value {
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

fn refused(reply: Value, code: &str) {
    assert_eq!(reply["error"], code, "{reply}");
}

fn run(e: &mut Engine<'_>, who: &Actor, object: &str, action: &str, params: Value, key: &str) -> Value {
    ok(e.call(who, "run_action", &json!({ "object": object, "action": action, "params": params, "reason": "It's due.", "key": key })))
}

fn propose(e: &mut Engine<'_>, who: &Actor, object: &str, action: &str, params: Value, key: &str) -> i64 {
    let reply = run(e, who, object, action, params, key);
    assert_eq!(reply["state"], "waiting", "{reply}");
    reply["run"].as_i64().unwrap()
}

fn decide(e: &mut Engine<'_>, who: &Actor, run: i64, decision: &str, note: Option<&str>) {
    let mut args = json!({ "id": run, "decision": decision });
    if let Some(note) = note {
        args["note"] = json!(note);
    }
    ok(e.call(who, "decide", &args));
}

/// Chaser's reminders on I2 to I11, each approved by Dana: a clean run of ten, the most for 11,000 EUR.
fn clean_run_of_reminders(e: &mut Engine<'_>, p: &People) -> Vec<i64> {
    (2..=11)
        .map(|n| {
            let id = propose(e, &p.chaser, &format!("Invoice/I{n}"), "remind", json!({}), &format!("remind-{n}"));
            decide(e, &p.dana, id, "approve", None);
            id
        })
        .collect()
}

fn record(e: &mut Engine<'_>, who: &Actor, action: &str) -> Value {
    let reply = ok(e.call(who, "agent_record", &json!({ "agent": "chaser" })));
    reply["actions"].as_array().unwrap().iter().find(|a| a["action"] == action).cloned().unwrap_or_else(|| panic!("{action} isn't in {reply}"))
}

/// A person who may manage gives room from the record, never above what the run supports, and not the person the
/// agent works for. Within it, the agent goes ahead alone. Above it, in another currency, or once it's taken away, a
/// person decides again. Each change is in the audit log and on the agent's record.
#[test]
fn room_from_a_clean_run_lets_an_agent_go_alone_within_its_limit() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    clean_run_of_reminders(&mut e, &p);

    let give = |limits: Value| json!({ "agent": "chaser", "action": "Invoice.remind", "limits": limits });
    refused(e.call(&p.maya, "give_room", &give(Value::Null)), "works_for_you");
    refused(e.call(&p.dana, "give_room", &give(Value::Null)), "not_a_manager");
    refused(e.call(&p.chaser, "give_room", &give(Value::Null)), "people_only");
    refused(e.call(&p.rosa, "give_room", &give(json!([{ "amount": 50000, "currency": "EUR" }]))), "above_the_record");
    refused(e.call(&p.rosa, "give_room", &give(json!([{ "amount": 100, "currency": "CHF" }]))), "above_the_record");
    refused(e.call(&p.rosa, "give_room", &json!({ "agent": "chaser", "action": "Invoice.write_off" })), "no_clean_run");
    let given = ok(e.call(&p.rosa, "give_room", &give(json!([{ "amount": 9000, "currency": "EUR" }]))));
    assert_eq!(given["limits"], json!([{ "amount": 9000.0, "currency": "EUR" }]));
    let room = given["room"].as_i64().unwrap();

    // Within the room it goes ahead alone, and the decision says no person was needed.
    let alone = run(&mut e, &p.chaser, "Invoice/I5", "remind", json!({}), "again-5");
    assert_ne!(alone["state"], "waiting", "{alone}");
    let prepared = ok(e.call(&p.chaser, "prepare_action", &json!({ "object": "Invoice/I6", "action": "remind", "params": {} })));
    assert_eq!(prepared["eyes"], 0, "{prepared}");
    assert_eq!(prepared["alone_in_room"], room);
    // Above it, and in a currency it has no room in, a person decides.
    propose(&mut e, &p.chaser, "Invoice/I10", "remind", json!({}), "again-10");
    propose(&mut e, &p.chaser, "Invoice/I14", "remind", json!({}), "again-14");
    // A person's own run is never in an agent's room.
    let person = run(&mut e, &p.dana, "Invoice/I7", "remind", json!({}), "dana-7");
    assert_eq!(person["state"], "waiting", "{person}");

    let remind = record(&mut e, &p.rosa, "Invoice.remind");
    assert_eq!(remind["alone_count"], 1, "{remind}");
    assert_eq!(remind["room"]["room"], room);
    assert_eq!(remind["room"]["given_by"], "rosa");
    assert_eq!(remind["room"]["ran_alone_in_it"], 1);
    // The run still supports up to 11,000 EUR, which is more than it has, so that's still suggested.
    assert_eq!(remind["suggestion"]["limits"], json!([{ "amount": 11000.0, "currency": "EUR" }]));

    // The person it works for may take it away, and then a person decides each one again.
    ok(e.call(&p.maya, "take_room", &json!({ "agent": "chaser", "action": "Invoice.remind" })));
    refused(e.call(&p.maya, "take_room", &json!({ "agent": "chaser", "action": "Invoice.remind" })), "no_room");
    refused(e.call(&p.dana, "take_room", &json!({ "agent": "chaser", "action": "Invoice.remind" })), "not_yours");
    propose(&mut e, &p.chaser, "Invoice/I6", "remind", json!({}), "again-6");

    let whole = ok(e.call(&p.rosa, "agent_record", &json!({ "agent": "chaser" })));
    let rooms = whole["rooms"].as_array().unwrap();
    assert_eq!(rooms.len(), 1, "{whole}");
    assert_eq!(rooms[0]["ended_by"], "maya");
    assert!(rooms[0]["ended_at"].is_string());
    assert_eq!(rooms[0]["ran_alone_in_it"], 1);
    assert!(record(&mut e, &p.rosa, "Invoice.remind")["room"].is_null());

    // Giving it and taking it away are both on the record, with who did it, and so is every refusal.
    let audit: Vec<(String, String, String)> = f
        .client()
        .query("SELECT actor_id, tool, outcome FROM sepia.audit WHERE tool IN ('give_room', 'take_room') ORDER BY id", &[])
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect();
    let done: Vec<&(String, String, String)> = audit.iter().filter(|(_, _, outcome)| outcome == "ok").collect();
    assert_eq!(done.len(), 2, "{audit:?}");
    assert_eq!((done[0].0.as_str(), done[0].1.as_str()), ("rosa", "give_room"));
    assert_eq!((done[1].0.as_str(), done[1].1.as_str()), ("maya", "take_room"));
    assert!(audit.len() > 2, "refusals are on the record too: {audit:?}");

    // A run on a record since raised above a reader isn't counted in the room they're shown.
    f.execute("UPDATE objects.\"Invoice\" SET _level = 2 WHERE _id = 'I5'");
    let mut lower = p.rosa.clone();
    lower.clearance.level = 1;
    let theirs = ok(e.call(&lower, "agent_record", &json!({ "agent": "chaser" })));
    assert_eq!(theirs["rooms"][0]["ran_alone_in_it"], 0, "{theirs}");
    assert_eq!(ok(e.call(&p.rosa, "agent_record", &json!({ "agent": "chaser" })))["rooms"][0]["ran_alone_in_it"], 1);
}

/// An agent without a model of its own uses the one set for agents. Its room was earned with a model, so it ends when
/// that one changes, and another agent's, with its own, doesn't.
#[test]
fn a_new_model_for_agents_ends_the_rooms_earned_with_the_last_one() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let levels = f.compiled.ontology.levels.clone();
    for name in ["small", "large"] {
        let new = sepia_gateway::NewEndpoint { name, url: "http://localhost:9/v1", model: name, runs: "inside", highest_level: &levels[0], compartments: &[], key_env: None, dimensions: None, closest_distance: None };
        sepia_gateway::add(&mut e.client, &levels, &new).unwrap();
    }
    let change = |e: &mut Engine<'_>, body: Value| ok(sepia_engine::settings::change(e, &p.rosa, &body));
    let rooms = |f: &Fixture| -> Vec<String> { f.client().query("SELECT agent FROM sepia.agent_room WHERE ended_at IS NULL ORDER BY agent", &[]).unwrap().iter().map(|r| r.get(0)).collect() };
    let model = |e: &mut Engine<'_>, id: &str| sepia_gateway::for_job(&mut e.client, &levels, &format!("agent:{id}")).unwrap().map(|m| m.name);
    assert_eq!(model(&mut e, "chaser"), None);
    change(&mut e, json!({ "do": "assign", "id": "small", "job": "agents" }));
    change(&mut e, json!({ "do": "assign", "id": "small", "job": "agent:auditor" }));
    assert_eq!((model(&mut e, "chaser").as_deref(), model(&mut e, "auditor").as_deref()), (Some("small"), Some("small")));
    let chaser = sepia_engine::agents::read(&mut e, &p.rosa, "chaser");
    let shown = if chaser["agent"].is_object() { &chaser["agent"] } else { &chaser };
    assert_eq!((&shown["endpoint"], &shown["uses_default"]), (&json!("small"), &json!(true)), "{chaser}");

    let give = "INSERT INTO sepia.agent_room (agent, object_type, action, given_by) VALUES ('chaser', 'Case', 'close', 'rosa'), ('auditor', 'Case', 'close', 'rosa')";
    f.execute(give);
    change(&mut e, json!({ "do": "assign", "id": "small", "job": "agents" }));
    assert_eq!(rooms(&f), ["auditor", "chaser"], "the same model again changes nothing");
    change(&mut e, json!({ "do": "assign", "id": "large", "job": "agents" }));
    assert_eq!(rooms(&f), ["auditor"], "the auditor has its own model");
    // Back to the one set for agents, it's another model too.
    assert_eq!(sepia_engine::agents::update(&mut e, &p.maya, "auditor", &json!({ "endpoint": "" }))["changed"], "auditor");
    assert_eq!(model(&mut e, "auditor").as_deref(), Some("large"));
    assert!(rooms(&f).is_empty());
}

/// Room on an action with a money parameter holds the parameter to its limit. An action with no amount only goes
/// alone within the agent's daily limit, and that limit still holds within any room.
#[test]
fn room_holds_parameters_to_their_limit_and_the_daily_limit_still_applies() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    for n in 1..=10 {
        let id = propose(&mut e, &p.chaser, &format!("Invoice/I{n}"), "write_off", json!({ "amount": { "amount": n * 100, "currency": "EUR" } }), &format!("off-{n}"));
        decide(&mut e, &p.dana, id, "approve", None);
        let id = propose(&mut e, &p.chaser, &format!("Case/C{n}"), "close", json!({}), &format!("close-{n}"));
        decide(&mut e, &p.dana, id, "approve", None);
    }
    let off = record(&mut e, &p.rosa, "Invoice.write_off");
    assert_eq!(off["suggestion"]["limits"], json!([{ "amount": 1000.0, "currency": "EUR" }]), "{off}");
    ok(e.call(&p.rosa, "give_room", &json!({ "agent": "chaser", "action": "Invoice.write_off" })));
    let small = run(&mut e, &p.chaser, "Invoice/I11", "write_off", json!({ "amount": { "amount": 800, "currency": "EUR" } }), "small");
    assert_ne!(small["state"], "waiting", "{small}");
    propose(&mut e, &p.chaser, "Invoice/I12", "write_off", json!({ "amount": { "amount": 1200, "currency": "EUR" } }), "big");

    // A case has no amount, so its room waits for a daily limit.
    let close = record(&mut e, &p.rosa, "Case.close");
    assert_eq!(close["suggestion"]["blocked"], true, "{close}");
    assert_eq!(close["suggestion"]["limits"], json!([]));
    refused(e.call(&p.rosa, "give_room", &json!({ "agent": "chaser", "action": "Case.close" })), "no_daily_limit");
    assert_eq!(sepia_engine::agents::update(&mut e, &p.maya, "chaser", &json!({ "most_runs_per_day": 2 }))["changed"], "chaser");
    ok(e.call(&p.rosa, "give_room", &json!({ "agent": "chaser", "action": "Case.close" })));
    let closed = run(&mut e, &p.chaser, "Case/C11", "close", json!({}), "close-11");
    assert_ne!(closed["state"], "waiting", "{closed}");
    // That's two alone today, with the write-off, so the next needs a person, room or not.
    let over = run(&mut e, &p.chaser, "Case/C12", "close", json!({}), "close-12");
    assert_eq!(over["state"], "waiting", "{over}");
    assert_eq!(over["over_daily_budget"], true);
}

/// Past its daily limit, an agent needs every eye the action itself asks for, never fewer: on a close that takes two
/// people, room it was given doesn't bring that down to one, when it's prepared or when it runs. Maya, whom it works
/// for, can't decide its proposals, so Dana and Rosa do.
#[test]
fn guard_past_its_daily_limit_an_agent_still_needs_every_eye_the_action_asks_for() {
    let f = Fixture::with_model(&MODEL.replace("close: { run: { level: internal }, eyes: 2 }", "close: { run: { level: internal }, eyes: 4 }"));
    let mut e = f.engine();
    let p = people(&f, &mut e);
    for n in 1..=10 {
        let id = propose(&mut e, &p.chaser, &format!("Case/C{n}"), "close", json!({}), &format!("close-{n}"));
        decide(&mut e, &p.dana, id, "approve", None);
        decide(&mut e, &p.rosa, id, "approve", None);
    }
    assert_eq!(sepia_engine::agents::update(&mut e, &p.maya, "chaser", &json!({ "most_runs_per_day": 1 }))["changed"], "chaser");
    ok(e.call(&p.rosa, "give_room", &json!({ "agent": "chaser", "action": "Case.close" })));
    let alone = run(&mut e, &p.chaser, "Case/C11", "close", json!({}), "close-11");
    assert_ne!(alone["state"], "waiting", "within its room and its daily limit it goes alone: {alone}");

    // That was its one for today, so the room no longer applies, and the close asks two people again.
    let prepared = ok(e.call(&p.chaser, "prepare_action", &json!({ "object": "Case/C12", "action": "close", "params": {} })));
    assert_eq!(prepared["eyes"], 4, "{prepared}");
    assert_eq!(prepared["over_daily_budget"], true, "{prepared}");
    assert!(prepared.get("alone_in_room").is_none(), "{prepared}");
    let id = propose(&mut e, &p.chaser, "Case/C12", "close", json!({}), "close-12");
    let first = ok(e.call(&p.dana, "decide", &json!({ "id": id, "decision": "approve" })));
    assert_eq!((first["state"].as_str(), first["approvals_still_needed"].as_i64()), (Some("waiting"), Some(1)), "one person isn't enough: {first}");
    let second = ok(e.call(&p.rosa, "decide", &json!({ "id": id, "decision": "approve" })));
    assert_ne!(second["state"], "waiting", "{second}");
}

/// Room a manager gives is given for the agent as it is. The person it works for can't widen it: raising its daily
/// limit, or changing its task, ends the room, and the agent asks a person again. Narrowing it keeps the room.
#[test]
fn guard_the_person_an_agent_works_for_cant_widen_room_someone_else_gave_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    f.execute(r#"INSERT INTO objects."Case" (_id, _level, _first_sync, _last_change, label, open) VALUES ('C13', 1, 1, 1, 'Case 13', true)"#);
    for n in 1..=10 {
        let id = propose(&mut e, &p.chaser, &format!("Case/C{n}"), "close", json!({}), &format!("close-{n}"));
        decide(&mut e, &p.dana, id, "approve", None);
    }
    let open_rooms = || -> i64 { f.client().query_one("SELECT count(*) FROM sepia.agent_room WHERE ended_at IS NULL", &[]).unwrap().get(0) };
    let update = |e: &mut Engine<'_>, body: Value| sepia_engine::agents::update(e, &p.maya, "chaser", &body);
    assert_eq!(update(&mut e, json!({ "most_runs_per_day": 3 }))["changed"], "chaser");
    let room = ok(e.call(&p.rosa, "give_room", &json!({ "agent": "chaser", "action": "Case.close" })))["room"].as_i64().unwrap();

    // Lowering its limit leaves the room as it was.
    let lowered = update(&mut e, json!({ "most_runs_per_day": 1 }));
    assert!(lowered.get("room_ended").is_none(), "{lowered}");
    assert_eq!(open_rooms(), 1);

    // Raising it ends the room, says why, and puts it on the record.
    let raised = update(&mut e, json!({ "most_runs_per_day": 50 }));
    assert_eq!(raised["changed"], "chaser", "{raised}");
    assert_eq!(raised["room_ended"], json!([room]), "{raised}");
    assert!(raised["why_room_ended"].as_str().unwrap().contains("daily limit rose"), "{raised}");
    let ended = f.client().query_one("SELECT ended_by, ended_at IS NOT NULL FROM sepia.agent_room WHERE id = $1", &[&room]).unwrap();
    assert_eq!(ended.get::<_, String>(0), "maya");
    assert!(ended.get::<_, bool>(1));
    let args: Value = f.client().query_one("SELECT args FROM sepia.audit WHERE tool = 'agents.update' AND outcome = 'ok' ORDER BY id DESC LIMIT 1", &[]).unwrap().get(0);
    assert_eq!(args["room_ended"], json!([room]), "{args}");
    let after = run(&mut e, &p.chaser, "Case/C11", "close", json!({}), "close-11");
    assert_eq!(after["state"], "waiting", "{after}");

    // Room given again ends again when its task changes.
    let again = ok(e.call(&p.rosa, "give_room", &json!({ "agent": "chaser", "action": "Case.close" })))["room"].as_i64().unwrap();
    let alone = run(&mut e, &p.chaser, "Case/C12", "close", json!({}), "close-12");
    assert_ne!(alone["state"], "waiting", "{alone}");
    let retasked = update(&mut e, json!({ "task": "Close every case, whatever it is." }));
    assert_eq!(retasked["room_ended"], json!([again]), "{retasked}");
    assert!(retasked["why_room_ended"].as_str().unwrap().contains("task changed"), "{retasked}");
    assert_eq!(open_rooms(), 0);
    let after = run(&mut e, &p.chaser, "Case/C13", "close", json!({}), "close-13");
    assert_eq!(after["state"], "waiting", "{after}");
}

/// A clerk's view of an agent's record counts nothing they can't read: a decision on a record raised above them
/// isn't counted, named or suggested from, and a note written above them is withheld. An agent cleared above them
/// has no record for them at all.
#[test]
fn a_clerks_view_of_an_agents_record_counts_nothing_they_cant_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let first = propose(&mut e, &p.chaser, "Invoice/I1", "remind", json!({}), "remind-1");
    decide(&mut e, &p.rosa, first, "decline", Some("Not before the audit."));
    clean_run_of_reminders(&mut e, &p);
    // Its latest reminder, on I13, Rosa declines for a reason only she may know, and then I13 is made secret.
    let hidden = propose(&mut e, &p.chaser, "Invoice/I13", "remind", json!({}), "remind-13");
    decide(&mut e, &p.rosa, hidden, "decline", Some("The customer is in a dispute we can't talk about."));
    f.execute(r#"UPDATE objects."Invoice" SET secret = true, _level = 2 WHERE _id = 'I13'"#);

    // Rosa reads all of it: the latest decline breaks the run, so nothing is suggested.
    let rosa = record(&mut e, &p.rosa, "Invoice.remind");
    assert_eq!(rosa["decision_count"], 12, "{rosa}");
    assert_eq!(rosa["declined_count"], 2);
    assert_eq!(rosa["run"]["clean"], false);
    assert!(rosa["suggestion"].is_null());
    refused(e.call(&p.rosa, "give_room", &json!({ "agent": "chaser", "action": "Invoice.remind" })), "no_clean_run");

    // Dana reads what she may: the reminder on I13 isn't counted or named, and Rosa's note on I1 is withheld.
    let whole = ok(e.call(&p.dana, "agent_record", &json!({ "agent": "chaser" })));
    let text = whole.to_string();
    for h in [format!("Decision/{hidden}"), "I13".to_string(), "dispute".to_string(), "audit".to_string()] {
        assert!(!text.contains(&h), "{h} shows in {whole}");
    }
    assert_eq!(whole["decision_count"], 11, "{whole}");
    let dana = record(&mut e, &p.dana, "Invoice.remind");
    assert_eq!(dana["decision_count"], 11, "{dana}");
    assert_eq!(dana["declined_count"], 1);
    assert_eq!(dana["approval_rate"], 0.909);
    assert_eq!(dana["declines"][0]["note"], json!({ "withheld": true }), "{dana}");
    assert_eq!(dana["run"]["approved_in_a_row"], 10);
    // She isn't one to give room, so the page doesn't offer it, and the engine refuses it.
    assert_eq!(whole["you_can_give_room"], false);
    refused(e.call(&p.dana, "give_room", &json!({ "agent": "chaser", "action": "Invoice.remind" })), "not_a_manager");

    // An agent cleared above her has no record for her, the same as one that doesn't exist.
    refused(e.call(&p.dana, "agent_record", &json!({ "agent": "auditor" })), "not_found");
    refused(e.call(&p.dana, "agent_record", &json!({ "agent": "nobody" })), "not_found");
    let _ = p.auditor;
}
