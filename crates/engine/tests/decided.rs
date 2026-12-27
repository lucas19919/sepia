//! Decided, against real Postgres, with Home's small model and rows written by hand. Needs
//! `docker compose up` in `deploy/`.
//!
//! Invoice I3 is secret, so it's raised to confidential, and payslips are only for finance at confidential. Dana is
//! an internal clerk, Sam is another, and Rosa is cleared for everything. Chaser is an internal agent and the auditor
//! an agent cleared for everything.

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
    key_properties: [amount, days_late]
    properties:
      number: { type: string, search: exact, required: true, meaning: "Its number." }
      amount: { type: money, required: true, meaning: "What it's for." }
      days_late: { type: integer, required: true, meaning: "Days past due." }
      secret: { type: boolean, required: true, meaning: "Nobody below confidential may know of it." }
      note: { type: string, meaning: "A note." }
    rules:
      late: { kind: flag, when: "days_late > 0", severity: medium, meaning: "A problem: it's late." }
      very_late: { kind: flag, when: "days_late > 30", severity: high, meaning: "A problem: it's very late." }
    actions:
      remind:
        meaning: "Send a reminder."
        use_when: "It's late."
        context: [days_late]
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
      set_note:
        meaning: "Change its note."
        use_when: "There's something to say."
        context: [note]
        params:
          note: { type: string, meaning: "The new note." }
        effects:
          - set: { note: params.note }
        undo: irreversible
    security:
      read: { level: internal }
      raise:
        - when: "secret"
          to: confidential
      actions:
        remind: { run: { level: internal }, eyes: 2 }
        write_off: { run: { level: internal }, eyes: 2 }
        set_note: { run: { level: internal }, eyes: 0 }
  Payslip:
    meaning: "What someone was paid one month."
    title: label
    key_properties: [gross]
    properties:
      label: { type: string, required: true, meaning: "Whose and when." }
      gross: { type: money, required: true, meaning: "Before tax." }
      wrong: { type: boolean, required: true, meaning: "Someone says it's wrong." }
    rules:
      disputed: { kind: flag, when: "wrong", severity: high, meaning: "A problem: someone says it's wrong." }
    actions:
      correct:
        meaning: "Correct it."
        use_when: "It's wrong."
        context: [gross]
        effects:
          - set: { wrong: false }
        undo: irreversible
    security:
      read: { level: confidential, compartments: [finance] }
      actions:
        correct: { run: { level: confidential, compartments: [finance] }, eyes: 2 }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Invoice" (_id, _level, _first_sync, _last_change, number, amount__amount, amount__currency, days_late, secret) VALUES
    ('I1', 1, 1, 1, 'I-1', 500, 'EUR', 10, false),
    ('I2', 1, 1, 1, 'I-2', 9000, 'EUR', 45, false),
    ('I3', 2, 1, 1, 'I-3', 70000, 'EUR', 60, true),
    ('I4', 1, 1, 1, 'I-4', 300, 'CHF', 5, false),
    ('I5', 1, 1, 1, 'I-5', 100, 'EUR', 0, false);
INSERT INTO objects."Payslip" (_id, _level, _first_sync, _last_change, label, gross__amount, gross__currency, wrong) VALUES
    ('P1', 2, 1, 1, 'Ida, October', 4000, 'EUR', true);
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        Self::with(MODEL)
    }

    fn with(model: &str) -> Self {
        let inputs = Inputs { ontology: model.to_string(), bindings: None, connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("decided", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn };
        let checker = sepia_ontology::check::Checker::new(&f.compiled.ontology, None, &f.compiled.profiles);
        checker.run();
        sepia_actions::flags::refresh(&mut f.client(), &f.compiled, &checker, None).unwrap();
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
    sam: Actor,
    rosa: Actor,
    agent: Actor,
    senior: Actor,
}

fn people(f: &Fixture, e: &mut Engine<'_>) -> People {
    People {
        dana: f.actor(e, "dana", "person", "internal", &[]),
        sam: f.actor(e, "sam", "person", "internal", &[]),
        rosa: f.actor(e, "rosa", "person", "restricted", &["finance"]),
        agent: f.actor(e, "chaser", "agent", "internal", &[]),
        senior: f.actor(e, "auditor", "agent", "restricted", &["finance"]),
    }
}

fn run(e: &mut Engine<'_>, who: &Actor, object: &str, action: &str, params: Value, reason: &str) -> Value {
    let reply = e.call(who, "run_action", &json!({ "object": object, "action": action, "params": params, "reason": reason, "key": format!("{object}-{action}-{reason}") }));
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

fn propose(e: &mut Engine<'_>, who: &Actor, object: &str, action: &str, params: Value) -> i64 {
    let reply = run(e, who, object, action, params, "Testing.");
    assert_eq!(reply["state"], "waiting", "{reply}");
    reply["run"].as_i64().unwrap()
}

fn decide(e: &mut Engine<'_>, who: &Actor, run: i64, decision: &str, note: Option<&str>) -> Value {
    let mut args = json!({ "id": run, "decision": decision });
    if let Some(note) = note {
        args["note"] = json!(note);
    }
    let reply = e.call(who, "decide", &args);
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

fn decided(e: &mut Engine<'_>, who: &Actor, args: Value) -> Value {
    let reply = e.call(who, "decided", &args);
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

/// Each decision listed as `run what-happened-to-its-write`.
fn listed(reply: &Value) -> Vec<String> {
    reply["decisions"].as_array().unwrap().iter().map(|d| format!("{} {}", d["run"], d["write"]["state"].as_str().unwrap())).collect()
}

/// One filter's values, as `value xcount`.
fn filter(reply: &Value, name: &str) -> Vec<String> {
    reply["filters"][name].as_array().unwrap().iter().map(|v| format!("{} x{}", v["value"].as_str().unwrap(), v["count"])).collect()
}

fn one(reply: &Value, run: i64) -> Value {
    reply["decisions"].as_array().unwrap().iter().find(|d| d["run"] == run).cloned().unwrap_or_else(|| panic!("{run} isn't listed: {reply}"))
}

fn names_nothing_of(reply: &Value, hidden: &[&str]) {
    let text = reply.to_string();
    for h in hidden {
        assert!(!text.contains(h), "{h} shows in {reply}");
    }
}

/// Every decision that's no longer waiting shows who proposed it and why, who decided it and what they said, what
/// happened to its write, and once it's done, its effect: the signals open on its record then, and when each closed.
/// What still waits is the queue's, not Decided's.
#[test]
fn every_decision_shows_who_why_what_happened_and_its_effect() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    // Chaser proposes a reminder on I2, and Dana approves it, so it's done.
    let remind = propose(&mut e, &p.agent, "Invoice/I2", "remind", json!({}));
    assert_eq!(decide(&mut e, &p.dana, remind, "approve", Some("Long overdue."))["state"], "done");
    // It writes a note on I1 on its own, and withdraws a write-off on I5. Sam declines a reminder on I4.
    let noted = run(&mut e, &p.agent, "Invoice/I1", "set_note", json!({ "note": "Called." }), "They asked for a call.");
    assert_eq!(noted["state"], "done", "{noted}");
    let noted = noted["run"].as_i64().unwrap();
    let off = propose(&mut e, &p.agent, "Invoice/I5", "write_off", json!({ "amount": { "amount": 40, "currency": "EUR" } }));
    assert_eq!(e.call(&p.agent, "proposal", &json!({ "id": off, "withdraw": true }))["state"], "withdrawn");
    let declined = propose(&mut e, &p.agent, "Invoice/I4", "remind", json!({}));
    assert_eq!(decide(&mut e, &p.sam, declined, "decline", Some("They're disputing it."))["state"], "declined");
    // And one still waits, on I1.
    let waiting = propose(&mut e, &p.agent, "Invoice/I1", "remind", json!({}));

    let all = decided(&mut e, &p.dana, json!({}));
    assert_eq!(all["total"], 4, "{all}");
    assert_eq!(all["matching"], 4);
    let runs: Vec<i64> = all["decisions"].as_array().unwrap().iter().map(|d| d["run"].as_i64().unwrap()).collect();
    assert!(!runs.contains(&waiting), "what still waits is the queue's: {all}");
    // Newest first, by when each last moved.
    assert_eq!(runs, [declined, off, noted, remind], "{all}");

    let approved = one(&all, remind);
    assert_eq!(approved["decision"], format!("Decision/{remind}"));
    assert_eq!(approved["object"], "Invoice/I2");
    assert_eq!(approved["meaning"], "Send a reminder.");
    assert_eq!(approved["outcome"], "approved");
    assert_eq!(approved["proposed_by"], json!({ "id": "chaser", "kind": "agent" }));
    assert_eq!(approved["reason"], json!({ "untrusted_text": "Testing." }));
    let who: Vec<&str> = approved["decided"].as_array().unwrap().iter().map(|d| d["by"].as_str().unwrap()).collect();
    assert_eq!(who, ["dana"], "{approved}");
    assert_eq!(approved["decided"][0]["note"], json!({ "untrusted_text": "Long overdue." }));
    assert_eq!(approved["write"]["state"], "done");
    assert!(approved["write"]["finished_at"].is_string(), "{approved}");
    // I2 was late and very late when its reminder went, and both are still open, so its effect isn't known yet.
    let effect = &approved["effect"];
    assert_eq!(effect["known"], false, "{approved}");
    let mut rules: Vec<&str> = effect["signals"].as_array().unwrap().iter().map(|s| s["rule"].as_str().unwrap()).collect();
    rules.sort();
    assert_eq!(rules, ["late", "very_late"], "{effect}");
    assert!(effect["signals"].as_array().unwrap().iter().any(|s| s["meaning"] == "A problem: it's late."), "{effect}");

    let alone = one(&all, noted);
    assert_eq!(alone["outcome"], "not_needed", "it went ahead on its own: {alone}");
    assert_eq!(alone["decided"], json!([]));
    assert_eq!(alone["reason"], json!({ "untrusted_text": "They asked for a call." }));
    assert_eq!(one(&all, off)["write"]["state"], "withdrawn");
    assert!(one(&all, off).get("effect").is_none(), "a write that never happened has no effect");
    let no = one(&all, declined);
    assert_eq!(no["outcome"], "declined");
    assert_eq!(no["decided"][0]["note"], json!({ "untrusted_text": "They're disputing it." }));

    // Three days on, I2 is no longer very late, and a day after that it's paid: its effect is known.
    f.execute(&format!("UPDATE sepia.flags x SET closed_at = r.finished_at + interval '3 days' FROM sepia.runs r WHERE r.id = {remind} AND x.object_id = 'I2' AND x.rule = 'very_late'"));
    let later = one(&decided(&mut e, &p.dana, json!({})), remind);
    assert_eq!(later["effect"]["known"], false, "{later}");
    let closed = later["effect"]["signals"].as_array().unwrap().iter().find(|s| s["rule"] == "very_late").cloned().unwrap();
    assert_eq!(closed["days_after"], 3.0, "{closed}");
    f.execute(&format!("UPDATE sepia.flags x SET closed_at = r.finished_at + interval '4 days' FROM sepia.runs r WHERE r.id = {remind} AND x.object_id = 'I2' AND x.rule = 'late'"));
    assert_eq!(one(&decided(&mut e, &p.dana, json!({})), remind)["effect"]["known"], true);

    // Filtered by person, agent, action and outcome, each filter counting what the others leave.
    assert_eq!(filter(&all, "agent"), ["chaser x4"]);
    assert_eq!(filter(&all, "person"), ["dana x1", "sam x1"], "{all}");
    assert_eq!(filter(&all, "action"), ["Invoice.remind x2", "Invoice.set_note x1", "Invoice.write_off x1"]);
    assert_eq!(filter(&all, "outcome"), ["done x2", "declined x1", "withdrawn x1"]);
    assert_eq!(all["filters"]["action"][0]["meaning"], "Send a reminder.");
    let sams = decided(&mut e, &p.dana, json!({ "person": "sam" }));
    assert_eq!(listed(&sams), [format!("{declined} declined")]);
    assert_eq!(filter(&sams, "person"), ["dana x1", "sam x1"], "a filter's own counts ignore it");
    assert_eq!(filter(&sams, "outcome"), ["declined x1"]);
    assert_eq!(filter(&sams, "action"), ["Invoice.remind x1"]);
    let reminders = decided(&mut e, &p.dana, json!({ "action": "Invoice.remind", "outcome": "declined" }));
    assert_eq!(listed(&reminders), [format!("{declined} declined")]);
    assert_eq!(listed(&decided(&mut e, &p.dana, json!({ "action": "remind", "agent": "chaser" }))).len(), 2);
    assert_eq!(decided(&mut e, &p.dana, json!({ "agent": "nobody" }))["matching"], 0);
    assert_eq!(e.call(&p.dana, "decided", &json!({ "outcome": "paid" }))["error"], "bad_outcome");
    // Paged, newest first.
    let page = decided(&mut e, &p.dana, json!({ "limit": 1, "offset": 1 }));
    assert_eq!(listed(&page), [format!("{off} withdrawn")]);
    assert_eq!(page["matching"], 4);
    // Each look is on the record.
    let logged: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'decided' AND actor_id = 'dana'", &[]).unwrap().get(0);
    assert!(logged >= 8, "{logged}");
}

/// Each decision shows the amount it was run with, and only to whoever may see that input.
#[test]
fn a_decision_shows_the_amount_it_was_run_with_only_to_whoever_may_see_it() {
    let hidden = MODEL.replace("amount: { type: money, meaning: \"How much.\" }", "amount: { type: money, security: { level: confidential }, meaning: \"How much.\" }");
    assert_ne!(hidden, MODEL);
    for (model, dana_sees) in [(MODEL, true), (hidden.as_str(), false)] {
        let f = Fixture::with(model);
        let mut e = f.engine();
        let p = people(&f, &mut e);
        let off = propose(&mut e, &p.senior, "Invoice/I2", "write_off", json!({ "amount": { "amount": 40.25, "currency": "EUR" } }));
        decide(&mut e, &p.rosa, off, "decline", None);
        let rosas = one(&decided(&mut e, &p.rosa, json!({})), off);
        assert_eq!(rosas["amount"]["currency"], "EUR", "{rosas}");
        let danas = decided(&mut e, &p.dana, json!({}));
        let one = one(&danas, off);
        assert_eq!(one.get("amount").is_some(), dana_sees, "{one}");
        if !dana_sees {
            names_nothing_of(&danas, &["40.25"]);
        }
    }
}

/// A decided decision on a record the reader can't read is never listed or counted: not in the list, the total, or
/// any filter's counts. A reason or a decider's note written above the reader is withheld, though the decision shows.
#[test]
fn a_decision_on_a_hidden_record_is_never_listed_or_counted() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let before = decided(&mut e, &p.dana, json!({}));
    assert_eq!(before["total"], 0, "{before}");

    // On I3 (raised to confidential) and the payslip (a type Dana can't read): a reminder the auditor proposed and
    // Rosa declined with a note, a correction she declined, and a note the auditor wrote on its own.
    let i3 = propose(&mut e, &p.senior, "Invoice/I3", "remind", json!({}));
    decide(&mut e, &p.rosa, i3, "decline", Some("Ida, October"));
    let p1 = propose(&mut e, &p.senior, "Payslip/P1", "correct", json!({}));
    decide(&mut e, &p.rosa, p1, "decline", None);
    let ran = run(&mut e, &p.senior, "Invoice/I3", "set_note", json!({ "note": "secret" }), "Payroll asked.");
    assert_eq!(ran["state"], "done", "{ran}");
    // On I2, which she can read: Rosa declines chaser's reminder with a note written at her clearance, above Dana's,
    // and writes a note herself with a reason only someone cleared as high may read.
    let i2 = propose(&mut e, &p.agent, "Invoice/I2", "remind", json!({}));
    decide(&mut e, &p.rosa, i2, "decline", Some("Not before the audit."));
    let rosas = run(&mut e, &p.rosa, "Invoice/I2", "set_note", json!({ "note": "Held." }), "The auditor's findings.");
    assert_eq!(rosas["state"], "done", "{rosas}");
    let rosas = rosas["run"].as_i64().unwrap();

    for clerk in [&p.dana, &p.sam] {
        let theirs = decided(&mut e, clerk, json!({}));
        assert_eq!(theirs["total"], 2, "only I2's are theirs to see: {theirs}");
        assert_eq!(theirs["matching"], 2);
        assert_eq!(filter(&theirs, "agent"), ["chaser x1"], "the auditor's hidden work isn't counted: {theirs}");
        assert_eq!(filter(&theirs, "person"), ["rosa x2"]);
        assert_eq!(filter(&theirs, "action"), ["Invoice.remind x1", "Invoice.set_note x1"]);
        assert_eq!(filter(&theirs, "outcome"), ["done x1", "declined x1"]);
        let no = one(&theirs, i2);
        assert_eq!(no["decided"][0]["note"], json!({ "withheld": true }), "{no}");
        assert_eq!(no["reason"], json!({ "untrusted_text": "Testing." }), "chaser wrote at their clearance: {no}");
        assert_eq!(one(&theirs, rosas)["reason"], json!({ "withheld": true }));
        names_nothing_of(&theirs, &["I3", "I-3", "Payslip", "P1", "Ida", "secret", "audit", "Payroll", "correct"]);
        // Asking for what's hidden by name finds nothing, the same as asking for what doesn't exist.
        for args in [json!({ "agent": "auditor" }), json!({ "action": "Payslip.correct" }), json!({ "action": "correct" })] {
            let asked = decided(&mut e, clerk, args.clone());
            assert_eq!(asked["matching"], 0, "{args}: {asked}");
            assert_eq!(asked["decisions"], json!([]));
        }
        assert_eq!(decided(&mut e, clerk, json!({ "person": "rosa" }))["matching"], 2);
    }

    // Someone cleared for everything sees all five, and every note.
    let token = actors::add(&mut f.client(), &f.compiled.ontology, "sam2", "person", "restricted", &["finance".to_string()], None).unwrap();
    let senior = e.authenticate(&token).unwrap();
    let all = decided(&mut e, &senior, json!({}));
    assert_eq!(all["total"], 5, "{all}");
    assert_eq!(filter(&all, "agent"), ["auditor x3", "chaser x1"]);
    assert_eq!(one(&all, i3)["decided"][0]["note"], json!({ "untrusted_text": "Ida, October" }));
    assert_eq!(one(&all, i2)["decided"][0]["note"], json!({ "untrusted_text": "Not before the audit." }));
}
