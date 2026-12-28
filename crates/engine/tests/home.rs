//! What changed since a person was last on Home, against real Postgres, with the queue's small
//! model and rows written by hand. Needs `docker compose up` in `deploy/`.
//!
//! Invoice I3 is secret, so it's raised to confidential, and payslips are only for finance at confidential. Dana is
//! an internal clerk, Rosa is cleared for everything, so she may manage, and Sam is another internal clerk.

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
        let (name, dsn) = store::seeded("home", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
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

fn propose(e: &mut Engine<'_>, who: &Actor, object: &str, action: &str, params: Value) -> i64 {
    let reply = e.call(who, "run_action", &json!({ "object": object, "action": action, "params": params, "reason": "Testing.", "key": format!("{object}-{action}") }));
    assert_eq!(reply["state"], "waiting", "{reply}");
    reply["run"].as_i64().unwrap()
}

fn changed(e: &mut Engine<'_>, who: &Actor, args: Value) -> Value {
    let reply = e.call(who, "what_changed", &args);
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

/// Each group of choices as `verb by type action-or-rule xcount`.
fn decided(reply: &Value) -> Vec<String> {
    reply["decided"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            format!(
                "{} {} {} {} x{}",
                g["verb"].as_str().unwrap(),
                g["by"]["name"].as_str().unwrap(),
                g["type"].as_str().unwrap(),
                g["action"].as_str().or(g["rule"].as_str()).unwrap_or("-"),
                g["count"]
            )
        })
        .collect()
}

/// Each group of signals as `type rule xcount`.
fn signals(reply: &Value) -> Vec<String> {
    reply["signals"]["groups"].as_array().unwrap().iter().map(|g| format!("{} {} x{}", g["type"].as_str().unwrap(), g["rule"].as_str().unwrap_or("-"), g["count"])).collect()
}

fn names_nothing_of(reply: &Value, hidden: &[&str]) {
    let text = reply.to_string();
    for h in hidden {
        assert!(!text.contains(h), "{h} shows in {reply}");
    }
}

/// The work on a record, read by whoever may manage.
fn work_on(e: &mut Engine<'_>, rosa: &Actor, object: &str) -> i64 {
    let all = e.call(rosa, "work", &json!({ "owner": "all", "object": object }));
    all["work"][0]["id"].as_i64().unwrap_or_else(|| panic!("{all}"))
}

/// A person's last visit, as if it ended this long ago.
fn last_here(f: &Fixture, who: &str, ago: &str) {
    f.execute(&format!(
        "INSERT INTO sepia.visits (actor, began, latest, previous) VALUES ('{who}', now(), now(), now() - interval '{ago}')
         ON CONFLICT (actor) DO UPDATE SET previous = now() - interval '{ago}'"
    ));
}

fn latest(f: &Fixture, who: &str) -> String {
    f.client().query_one("SELECT latest::text FROM sepia.visits WHERE actor = $1", &[&who]).unwrap().get(0)
}

/// A first visit looks back a day. Opens close together are one visit, and the next visit counts from the end of the
/// last. Reading without `visit` records nothing.
#[test]
fn since_last_time_counts_from_the_end_of_the_visit_before() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let first = changed(&mut e, &p.dana, json!({ "visit": true }));
    assert_eq!(first["first_visit"], true, "{first}");
    let since = first["since"].as_str().unwrap().to_string();
    let a_day: bool = f.client().query_one("SELECT $1::text::timestamptz BETWEEN now() - interval '25 hours' AND now() - interval '23 hours'", &[&since]).unwrap().get(0);
    assert!(a_day, "a first visit looks back a day: {first}");
    // Opened again at once: the same visit, still the first.
    assert_eq!(changed(&mut e, &p.dana, json!({ "visit": true }))["since"], first["since"]);
    // Two hours away, and back: since counts from when the last visit ended.
    f.execute("UPDATE sepia.visits SET latest = now() - interval '2 hours', began = now() - interval '3 hours' WHERE actor = 'dana'");
    let ended = latest(&f, "dana");
    let again = changed(&mut e, &p.dana, json!({ "visit": true }));
    assert_eq!(again["first_visit"], false, "{again}");
    assert_eq!(again["since"], json!(ended), "{again}");
    // Read without a visit, it says the same and records nothing.
    let before = latest(&f, "dana");
    assert_eq!(changed(&mut e, &p.dana, json!({}))["since"], json!(ended));
    assert_eq!(latest(&f, "dana"), before);
    // A model working for her may read it, but can't record a visit, and an agent has no Home.
    let mut through = p.dana.clone();
    through.via = Some("session:1".to_string());
    assert_eq!(e.call(&through, "what_changed", &json!({ "visit": true }))["error"], "reads_only");
    assert!(e.call(&through, "what_changed", &json!({})).get("error").is_none());
    assert_eq!(e.call(&p.agent, "what_changed", &json!({}))["error"], "people_only");
    // Each look is on the record.
    let logged: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'what_changed' AND actor_id = 'dana'", &[]).unwrap().get(0);
    assert!(logged >= 4, "{logged}");
}

/// Signals that opened, decisions others and agents made, and work others closed since the last visit are listed and
/// grouped. The reader's own choices and what came before the visit aren't.
#[test]
fn signals_and_others_decisions_since_the_last_visit_are_listed() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    // I4's signal opened before her last visit, so it isn't new.
    f.execute("UPDATE sepia.flags SET opened_at = now() - interval '3 hours' WHERE object_id = 'I4'");
    last_here(&f, "dana", "1 hour");

    // The agent proposes a reminder on I2, and Sam declines it with a note. It writes a note on I1 on its own.
    let remind = propose(&mut e, &p.agent, "Invoice/I2", "remind", json!({}));
    assert_eq!(e.call(&p.sam, "decide", &json!({ "id": remind, "decision": "decline", "note": "They're disputing it." }))["state"], "declined");
    let noted = e.call(&p.agent, "run_action", &json!({ "object": "Invoice/I1", "action": "set_note", "params": { "note": "Called." }, "reason": "Testing.", "key": "n1" }));
    assert_eq!(noted["state"], "done", "{noted}");
    // Sam closes the work on I1's late signal. Dana declines a write-off herself, which isn't news to her.
    let i1 = work_on(&mut e, &p.rosa, "Invoice/I1");
    let closed = e.call(&p.sam, "close_work", &json!({ "id": i1, "outcome": "Paid by phone." }));
    assert!(closed.get("error").is_none(), "{closed}");
    let off = propose(&mut e, &p.agent, "Invoice/I5", "write_off", json!({ "amount": { "amount": 40, "currency": "EUR" } }));
    assert_eq!(e.call(&p.dana, "decide", &json!({ "id": off, "decision": "decline" }))["state"], "declined");

    let reply = changed(&mut e, &p.dana, json!({ "visit": true }));
    assert_eq!(reply["first_visit"], false);
    // I2 is very late, so its high signal comes first. I4's opened before she was last here.
    assert_eq!(signals(&reply), ["Invoice very_late x1", "Invoice late x2"], "{reply}");
    assert_eq!(reply["signals"]["total"], 3);
    let late = &reply["signals"]["groups"][1];
    assert_eq!(late["meaning"], "A problem: it's late.");
    let named: Vec<&str> = late["records"].as_array().unwrap().iter().map(|r| r["object"].as_str().unwrap()).collect();
    assert_eq!(named.len(), 2, "{late}");
    assert!(named.contains(&"Invoice/I1") && named.contains(&"Invoice/I2"), "{late}");
    assert!(late["records"][0]["title"].is_string(), "{late}");

    let seen = decided(&reply);
    assert_eq!(seen.len(), 3, "{seen:?}");
    for expected in ["declined sam Invoice remind x1", "ran chaser Invoice set_note x1", "done sam Invoice late x1"] {
        assert!(seen.contains(&expected.to_string()), "{expected} missing from {seen:?}");
    }
    assert_eq!(reply["decided"]["total"], 3);
    let group = |reply: &Value, verb: &str| reply["decided"]["groups"].as_array().unwrap().iter().find(|g| g["verb"] == verb).cloned().unwrap();
    let declined = group(&reply, "declined");
    assert_eq!(declined["said"], json!({ "untrusted_text": "They're disputing it." }), "{declined}");
    assert_eq!(declined["run"], remind);
    assert_eq!(declined["meaning"], "Send a reminder.");
    let ran = group(&reply, "ran");
    assert_eq!(ran["by"]["kind"], "agent", "{ran}");
    assert_eq!(ran["records"][0]["object"], "Invoice/I1");
    let done = group(&reply, "done");
    assert_eq!(done["work"], i1);
    assert_eq!(done["meaning"], "A problem: it's late.");

    // Two of the same by the same agent are one line.
    let n4 = e.call(&p.agent, "run_action", &json!({ "object": "Invoice/I4", "action": "set_note", "params": { "note": "Called." }, "reason": "Testing.", "key": "n4" }));
    assert_eq!(n4["state"], "done", "{n4}");
    let reply = changed(&mut e, &p.dana, json!({}));
    let ran = group(&reply, "ran");
    assert_eq!(ran["count"], 2, "{ran}");
    assert!(ran.get("run").is_none(), "a group of two opens as a set: {ran}");
    assert_eq!(ran["ids"].as_array().unwrap().len(), 2);
    assert_eq!(reply["decided"]["total"], 4);

    // Two signals raised by hand on one record count it once.
    for message in ["Check the address.", "Check the amount."] {
        let raised = e.call(&p.sam, "flag", &json!({ "object": "Invoice/I5", "severity": "low", "message": message }));
        assert!(raised.get("error").is_none(), "{raised}");
    }
    let reply = changed(&mut e, &p.dana, json!({}));
    let by_hand = reply["signals"]["groups"].as_array().unwrap().iter().find(|g| g["kind"] == "hand").cloned().unwrap_or_else(|| panic!("{reply}"));
    assert_eq!(by_hand["count"], 1, "{by_hand}");
    assert_eq!(by_hand["ids"], json!(["I5"]));
    names_nothing_of(&reply, &["Check the"]);

    // Everything before her last visit is left out.
    last_here(&f, "dana", "0 seconds");
    let quiet = changed(&mut e, &p.dana, json!({}));
    assert_eq!(quiet["signals"]["total"], 0, "{quiet}");
    assert_eq!(quiet["decided"]["total"], 0, "{quiet}");
    // So it has what changed in the week before, which it leaves out while there's something new.
    let before = &quiet["earlier"];
    assert!(signals(before).contains(&"Invoice very_late x1".to_string()), "{quiet}");
    assert_eq!(decided(before).len(), 3, "{quiet}");
    names_nothing_of(&quiet, &["Check the"]);
    assert!(reply.get("earlier").is_none(), "{reply}");
}

/// Something changed on a record the reader can't read is never listed or counted, and neither is a decision about
/// one: a signal, a proposal approved or declined, an action run on its own, or work closed. What a decider wrote
/// above the reader is withheld, though the decision shows.
#[test]
fn a_change_or_decision_on_a_hidden_record_is_never_listed_or_counted() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    last_here(&f, "dana", "1 hour");
    last_here(&f, "sam", "1 hour");
    let before = changed(&mut e, &p.dana, json!({}));

    // On I3 (raised to confidential) and the payslip (a type Dana can't read): proposals declined and approved, an
    // action run on its own, and work closed. Their signals opened with the fixture, after her last visit.
    let i3 = propose(&mut e, &p.senior, "Invoice/I3", "remind", json!({}));
    assert_eq!(e.call(&p.rosa, "decide", &json!({ "id": i3, "decision": "decline", "note": "Ida, October" }))["state"], "declined");
    let p1 = propose(&mut e, &p.senior, "Payslip/P1", "correct", json!({}));
    let approved = e.call(&p.rosa, "decide", &json!({ "id": p1, "decision": "approve" }));
    assert!(approved.get("error").is_none(), "{approved}");
    let ran = e.call(&p.senior, "run_action", &json!({ "object": "Invoice/I3", "action": "set_note", "params": { "note": "secret" }, "reason": "Testing.", "key": "n3" }));
    assert_eq!(ran["state"], "done", "{ran}");
    let work = work_on(&mut e, &p.rosa, "Invoice/I3");
    let closed = e.call(&p.rosa, "close_work", &json!({ "id": work, "outcome": "Settled." }));
    assert!(closed.get("error").is_none(), "{closed}");
    // And on I2, which she can read, Rosa declines with a note written at her own clearance, above Dana's.
    let i2 = propose(&mut e, &p.agent, "Invoice/I2", "remind", json!({}));
    assert_eq!(e.call(&p.rosa, "decide", &json!({ "id": i2, "decision": "decline", "note": "Not before the audit." }))["state"], "declined");

    let after = changed(&mut e, &p.dana, json!({ "visit": true }));
    assert_eq!(after["signals"], before["signals"], "a hidden signal is counted: {after}");
    assert_eq!(decided(&after), ["declined rosa Invoice remind x1"], "only I2's decline is hers to see: {after}");
    assert_eq!(after["decided"]["total"], 1);
    assert_eq!(after["decided"]["groups"][0]["said"], json!({ "withheld": true }), "{after}");
    names_nothing_of(&after, &["I3", "I-3", "Payslip", "P1", "Ida", "secret", "Settled", "audit", "correct"]);
    assert!(after.get("data").is_none(), "data problems aren't hers: {after}");
    // What's told of the week before, when nothing is new, leaves out the same.
    f.execute("UPDATE sepia.visits SET previous = now() WHERE actor = 'dana'");
    let quiet = changed(&mut e, &p.dana, json!({}));
    assert_eq!(decided(&quiet["earlier"]), ["declined rosa Invoice remind x1"], "{quiet}");
    names_nothing_of(&quiet, &["I3", "I-3", "Payslip", "P1", "Ida", "secret", "Settled", "audit", "correct"]);
    // Sam, another clerk, sees the same, from his own visit.
    let sam = changed(&mut e, &p.sam, json!({}));
    assert_eq!(decided(&sam), ["declined rosa Invoice remind x1"]);
    names_nothing_of(&sam, &["I3", "I-3", "Payslip", "P1", "Ida", "secret", "Settled"]);

    // Someone cleared for everything sees all of it.
    let token_sam = sepia_engine::actors::add(&mut f.client(), &f.compiled.ontology, "sam2", "person", "restricted", &["finance".to_string()], None).unwrap();
    let senior_sam = e.authenticate(&token_sam).unwrap();
    last_here(&f, "sam2", "1 hour");
    let all = changed(&mut e, &senior_sam, json!({}));
    let seen = decided(&all);
    for expected in ["declined rosa Invoice remind x2", "approved rosa Payslip correct x1", "ran auditor Invoice set_note x1", "done rosa Invoice"] {
        assert!(seen.iter().any(|s| s.starts_with(expected)), "{expected} missing from {seen:?}");
    }
    // The payslip's correction closed its signal, so only I3's are new to them.
    assert!(all["signals"]["groups"].as_array().unwrap().iter().any(|g| g["ids"].as_array().unwrap().contains(&json!("I3"))), "{all}");
    assert!(all["signals"]["total"].as_i64() > after["signals"]["total"].as_i64(), "{all}");
}

/// Data problems since the last visit are only for people whose job is data: who may manage, and whose rail shows
/// Build.
#[test]
fn data_problems_are_only_for_people_whose_job_is_data() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    last_here(&f, "rosa", "1 hour");
    last_here(&f, "dana", "1 hour");
    // The store is copied from a template that may be older than the last visit, so its sync is made new.
    f.execute(
        "UPDATE sepia.syncs SET started_at = now();
         INSERT INTO sepia.quarantine (object_type, object_id, reasons, source_row, first_sync, last_sync)
           VALUES ('Invoice', 'I9', '[\"status isn''t one the model knows\"]', '{\"number\": \"I-9\"}', 1, 1);
         INSERT INTO sepia.source_syncs (source, last_tried, problems) VALUES ('erp', now(), '[{\"message\": \"The ERP refused the login.\"}]');",
    );
    let rosa = changed(&mut e, &p.rosa, json!({}));
    let data = &rosa["data"];
    assert_eq!(data["quarantine"]["waiting"], 1, "{rosa}");
    assert_eq!(data["quarantine"]["new"], 1, "{rosa}");
    assert_eq!(data["quarantine"]["types"][0]["type"], "Invoice");
    assert_eq!(data["failed"][0]["source"], "erp");
    assert!(data["last_synced"].is_string());
    // What a source said, or a failed row's values, is for Build's own screens, never Home.
    names_nothing_of(&rosa, &["I-9", "refused", "status isn"]);
    // The clerk never sees any of it.
    let dana = changed(&mut e, &p.dana, json!({}));
    assert!(dana.get("data").is_none(), "{dana}");
    // Nor does Rosa once her role leaves Build off her rail, though she may still manage.
    f.execute("INSERT INTO sepia.roles (id, name, spaces) VALUES ('approver', 'Approver', '{decisions}'); UPDATE sepia.actors SET role = 'approver' WHERE id = 'rosa'");
    let rosa = changed(&mut e, &p.rosa, json!({}));
    assert!(rosa.get("data").is_none(), "{rosa}");
    f.execute("INSERT INTO sepia.roles (id, name, spaces) VALUES ('data', 'Data manager', '{build}'); UPDATE sepia.actors SET role = 'data' WHERE id = 'rosa'");
    assert!(changed(&mut e, &p.rosa, json!({})).get("data").is_some());
    // A clerk given Build on their rail still isn't cleared to see a failed row.
    f.execute("UPDATE sepia.actors SET role = 'data' WHERE id = 'dana'");
    assert!(changed(&mut e, &p.dana, json!({})).get("data").is_none());
}

/// How a person arranged Home is theirs alone, holds only tiles' ids and sizes, and goes back to Sepia's own when it's
/// emptied.
#[test]
fn a_person_arranges_their_own_home() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    assert_eq!(e.call(&p.rosa, "home_layout", &json!({})), json!({ "tiles": null }));
    let tiles = json!([{ "id": "needs", "size": "l" }, { "id": "chart:12", "size": "s" }, { "id": "data", "size": "off" }]);
    assert_eq!(e.call(&p.rosa, "home_layout", &json!({ "tiles": tiles }))["tiles"], tiles);
    assert_eq!(e.call(&p.rosa, "home_layout", &json!({}))["tiles"], tiles);
    assert_eq!(e.call(&p.dana, "home_layout", &json!({}))["tiles"], Value::Null, "Dana's is her own");
    for bad in [
        json!("needs"),
        json!([{ "id": "needs", "size": "huge" }]),
        json!([{ "id": "Invoice/I3", "size": "s" }]),
        json!([{ "id": "needs", "size": "s" }, { "id": "needs", "size": "m" }]),
    ] {
        assert_eq!(e.call(&p.rosa, "home_layout", &json!({ "tiles": bad }))["error"], "bad_layout", "{bad}");
    }
    assert_eq!(e.call(&p.rosa, "home_layout", &json!({}))["tiles"], tiles, "a refused one changes nothing");
    assert_eq!(e.call(&p.rosa, "home_layout", &json!({ "tiles": [] }))["tiles"], Value::Null);
}
