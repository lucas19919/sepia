//! The decisions queue, against real Postgres, with a small model and rows written by hand. Needs
//! `docker compose up` in `deploy/`.
//!
//! Invoice I3 is secret, so it's raised to confidential, and payslips are only for finance at confidential. Dana is
//! an internal clerk, Rosa is cleared for everything, so she may manage, and Sam is another internal clerk.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, dashboards};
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
      cost: { type: money, meaning: "What it cost us." }
    rules:
      late: { kind: flag, when: "days_late > 0", severity: medium, suggests: [remind], meaning: "A problem: it's late." }
      very_late: { kind: flag, when: "days_late > 30", severity: high, suggests: [remind], meaning: "A problem: it's very late." }
    actions:
      remind:
        meaning: "Send a reminder."
        use_when: "It's late."
        context: [days_late, cost]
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
      properties:
        cost: { level: confidential }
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
        let (name, dsn) = store::seeded("queue", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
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

fn queue(e: &mut Engine<'_>, who: &Actor, args: Value) -> Value {
    let reply = e.call(who, "decisions", &args);
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

fn keys(reply: &Value) -> Vec<String> {
    reply["choices"].as_array().unwrap().iter().map(|c| format!("{} {}", c["kind"].as_str().unwrap(), c["object"].as_str().or(c["opens"]["change"].as_str()).unwrap_or(""))).collect()
}

/// Every choice in a reply is about something the reader may open, and nothing in it names what they can't.
fn names_nothing_of(reply: &Value, hidden: &[&str]) {
    let text = reply.to_string();
    for h in hidden {
        assert!(!text.contains(h), "{h} shows in {reply}");
    }
}

/// Every kind with a source is in one queue, and each is counted.
#[test]
fn every_kind_with_a_source_waits_in_one_queue() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    // Approve: the agent proposes a reminder on I2.
    propose(&mut e, &p.agent, "Invoice/I2", "remind", json!({}));
    // Settle: a note on I4 went out and came back unknown.
    let set = e.call(&p.agent, "run_action", &json!({ "object": "Invoice/I4", "action": "set_note", "params": { "note": "x" }, "reason": "Testing.", "key": "n" }));
    f.execute(&format!("UPDATE sepia.runs SET state = 'unknown' WHERE id = {}", set["run"]));
    // Grant: Sam asks for access to I1.
    assert!(e.call(&p.sam, "ask_access", &json!({ "object": "Invoice/I1", "why": "To see the note." })).get("error").is_none());
    // A change to the model, drafted and waiting for review.
    f.execute("INSERT INTO sepia.onboardings (name, goal, levels, sources, state) VALUES ('usual_delay', 'Add how long each customer usually takes to pay', '{}', '{}', 'drafted')");
    f.execute("INSERT INTO sepia.onboardings (name, goal, levels, sources, state) VALUES ('started', 'Not drafted yet', '{}', '{}', 'connected')");

    let dana = queue(&mut e, &p.dana, json!({}));
    let kinds = &dana["kinds"];
    // Dana may decide the reminder, handle the late invoices nobody proposed anything for (I1 and I4's has a run,
    // so only I1), and settle I4. She doesn't manage, so no access asks and no model changes reach her.
    assert_eq!(kinds["approve"], 1, "{dana}");
    assert_eq!(kinds["settle"], 1, "{dana}");
    assert_eq!(kinds["handle"], 1, "only I1's late signal waits, since I2 and I4 have runs: {dana}");
    assert_eq!(kinds["grant"], 0, "{dana}");
    assert_eq!(kinds["model_change"], 0, "{dana}");
    assert_eq!(kinds["duplicate"], 0, "no possible duplicates were suggested here, and tests/duplicates.rs has them: {dana}");
    assert_eq!(dana["total"], 3, "{dana}");
    // The proposer can't decide their own, so the agent's queue isn't asked for: it isn't a person's.
    assert_eq!(e.call(&p.agent, "decisions", &json!({}))["error"], "people_only");

    let rosa = queue(&mut e, &p.rosa, json!({}));
    assert_eq!(rosa["kinds"]["grant"], 1, "{rosa}");
    assert_eq!(rosa["kinds"]["model_change"], 1, "{rosa}");
    let change = rosa["choices"].as_array().unwrap().iter().find(|c| c["kind"] == "model_change").unwrap();
    assert_eq!(change["opens"]["change"], "usual_delay");
    assert_eq!(change["title"], "Add how long each customer usually takes to pay");
    let grant = rosa["choices"].as_array().unwrap().iter().find(|c| c["kind"] == "grant").unwrap();
    assert_eq!(grant["object"], "Invoice/I1");
    assert_eq!(grant["from"]["name"], "sam");
    // A filter narrows the list and leaves the counts as they were.
    let only = queue(&mut e, &p.rosa, json!({ "kind": "grant" }));
    assert_eq!(only["choices"].as_array().unwrap().len(), 1);
    assert_eq!(only["kinds"], rosa["kinds"]);
    assert_eq!(only["total"], rosa["total"]);
    assert_eq!(e.call(&p.rosa, "decisions", &json!({ "kind": "anything" }))["error"], "bad_kind");
    // Counts alone, for the rail's badge.
    let counted = queue(&mut e, &p.dana, json!({ "limit": 0 }));
    assert_eq!(counted["total"], dana["total"]);
    assert_eq!(counted["choices"], json!([]));
}

/// The order is what's late first, then the most severe signal, then the biggest amount in its own currency, then
/// what's due soonest. What's at stake says where it was read.
#[test]
fn the_queue_is_ordered_by_whats_at_stake_and_when_its_due() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let dana = queue(&mut e, &p.dana, json!({}));
    // Nothing's due yet, so: I2 is very late, so both its signals carry its high one. Then the medium ones: I4's
    // 300 CHF is the biggest amount in francs, and I1's 500 EUR is second in euros, after I2's. I5 isn't late, so it
    // has no signal and no work.
    assert_eq!(keys(&dana), ["handle Invoice/I2", "handle Invoice/I2", "handle Invoice/I4", "handle Invoice/I1"], "{dana}");
    let first = &dana["choices"][0];
    assert_eq!(first["stake"]["severity"], "high");
    assert_eq!(first["stake"]["amount"]["currency"], "EUR");
    assert_eq!(first["stake"]["amount_from"], "Invoice.amount");
    // A proposal's amount is the one its action declares, over the record's.
    propose(&mut e, &p.agent, "Invoice/I5", "write_off", json!({ "amount": { "amount": 40, "currency": "EUR" } }));
    let with = queue(&mut e, &p.dana, json!({ "kind": "approve" }));
    let off = &with["choices"][0];
    assert_eq!(off["stake"]["amount"]["amount"].as_f64(), Some(40.0), "{off}");
    assert_eq!(off["stake"]["amount_from"], "params.amount");
    assert!(off["stake"].get("severity").is_none(), "I5 has no signal: {off}");
    // Work that's due comes before work that isn't, and what's late before everything.
    let mut work = |object: &str| -> i64 {
        let all = e.call(&p.rosa, "work", &json!({ "owner": "all", "object": object }));
        all["work"][0]["id"].as_i64().unwrap_or_else(|| panic!("{all}"))
    };
    let i4 = work("Invoice/I4");
    let i1 = work("Invoice/I1");
    f.execute(&format!("UPDATE sepia.work_items SET due_at = now() - interval '1 day' WHERE id = {i4}"));
    f.execute(&format!("UPDATE sepia.work_items SET due_at = now() + interval '1 day' WHERE id = {i1}"));
    let dana = queue(&mut e, &p.dana, json!({ "kind": "handle" }));
    assert_eq!(dana["choices"][0]["object"], "Invoice/I4", "late comes first: {dana}");
    assert_eq!(dana["choices"][0]["late"], true);
}

/// A choice about a record the reader can't read never shows, and isn't counted anywhere: not in the total, and not in
/// any kind's count. One case for each kind with a source.
#[test]
fn a_choice_about_a_hidden_record_never_shows_not_even_as_a_count() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let before = queue(&mut e, &p.dana, json!({ "limit": 0 }));

    // Approve: proposals on I3 (raised to confidential) and on a payslip (a type Dana can't read at all).
    propose(&mut e, &p.senior, "Invoice/I3", "remind", json!({}));
    propose(&mut e, &p.senior, "Payslip/P1", "correct", json!({}));
    // Settle: a run on I3 that came back unknown.
    let set = e.call(&p.senior, "run_action", &json!({ "object": "Invoice/I3", "action": "set_note", "params": { "note": "x" }, "reason": "Testing.", "key": "n3" }));
    f.execute(&format!("UPDATE sepia.runs SET state = 'unknown' WHERE id = {}", set["run"]));
    // Handle: I3 and the payslip have open signals and work nobody owns, and I3's is even given to Dana by name.
    let hidden_work = e.call(&p.rosa, "work", &json!({ "owner": "all", "object": "Invoice/I3" }));
    let id = hidden_work["work"][0]["id"].as_i64().unwrap_or_else(|| panic!("{hidden_work}"));
    f.execute(&format!("UPDATE sepia.work_items SET owner_kind = 'person', owner = 'dana' WHERE id = {id}"));
    // Grant: an ask about I3. Only whoever may manage sees asks, and they may read everything, so Dana never does.
    assert!(e.call(&p.rosa, "ask_access", &json!({ "object": "Invoice/I3" })).get("error").is_none());

    let after = queue(&mut e, &p.dana, json!({}));
    for kind in ["approve", "handle", "settle", "grant", "model_change"] {
        assert_eq!(after["kinds"][kind], before["kinds"][kind], "{kind} counts something hidden: {after}");
    }
    assert_eq!(after["total"], before["total"], "{after}");
    names_nothing_of(&after, &["I3", "I-3", "Payslip", "P1", "Ida"]);
    for kind in ["approve", "handle", "settle", "grant"] {
        let only = queue(&mut e, &p.dana, json!({ "kind": kind }));
        names_nothing_of(&only, &["I3", "I-3", "Payslip", "P1", "Ida"]);
    }

    // Rosa, cleared for everything, sees each of them. Their signals wait in the proposals on them, which she can
    // see, so they aren't handled twice. For Dana, who can't see those proposals, the signals stayed hidden anyway.
    let rosa = queue(&mut e, &p.rosa, json!({}));
    let seen = keys(&rosa);
    for expected in ["approve Invoice/I3", "approve Payslip/P1", "settle Invoice/I3", "grant Invoice/I3"] {
        assert!(seen.contains(&expected.to_string()), "{expected} missing from {seen:?}");
    }
    assert!(!seen.contains(&"handle Invoice/I3".to_string()), "{seen:?}");
    // Withdrawn, the payslip's proposal leaves its signal to handle, for Rosa and still not for Dana.
    let correct = rosa["choices"].as_array().unwrap().iter().find(|c| c["object"] == "Payslip/P1").unwrap()["opens"]["run"].as_i64().unwrap();
    assert_eq!(e.call(&p.senior, "proposal", &json!({ "id": correct, "withdraw": true }))["state"], "withdrawn");
    assert!(keys(&queue(&mut e, &p.rosa, json!({}))).contains(&"handle Payslip/P1".to_string()));
    let dana = queue(&mut e, &p.dana, json!({}));
    assert_eq!(dana["total"], before["total"], "{dana}");
    names_nothing_of(&dana, &["Payslip", "P1", "Ida"]);
    // A model change is only ever a manager's.
    f.execute("INSERT INTO sepia.onboardings (name, goal, levels, sources, state) VALUES ('secret_change', 'Add the salaries', '{}', '{}', 'drafted')");
    let dana = queue(&mut e, &p.dana, json!({ "kind": "model_change" }));
    assert_eq!(dana["kinds"]["model_change"], 0);
    names_nothing_of(&dana, &["salaries", "secret_change"]);
}

/// A signal raised by hand, or left by a rejected call, makes no work, so it waits in the queue as itself, to handle.
/// It's read as `flags` reads it: only by a reader who may read its record, at the record's level, and the clearance
/// it was kept at. A reader below the record sees nothing of it, not even as a count.
#[test]
fn signals_raised_by_hand_or_left_by_a_rejected_call_wait_to_be_handled_only_where_their_record_is_seen() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let before = queue(&mut e, &p.dana, json!({ "limit": 0 }));
    // Sam raises one on I5, which has no signal and no work, and Rosa one on I3, which only she may read.
    let raised = e.call(&p.sam, "flag", &json!({ "object": "Invoice/I5", "severity": "high", "message": "The customer says it's paid." }));
    assert!(raised.get("error").is_none(), "{raised}");
    assert!(e.call(&p.rosa, "flag", &json!({ "object": "Invoice/I3", "severity": "high", "message": "Ask about the secret deal." })).get("error").is_none());
    // A rejected call on each, as the outbox leaves one, kept at what running the action needs.
    f.execute(
        "INSERT INTO sepia.flags (object_type, object_id, kind, rule, severity, message, level, compartments) VALUES
            ('Invoice', 'I5', 'rejected', 'action_rejected', 'high', 'The mail server said no.', 1, '{}'),
            ('Invoice', 'I3', 'rejected', 'action_rejected', 'high', 'The mail server refused I-3.', 1, '{}')",
    );

    let dana = queue(&mut e, &p.dana, json!({}));
    let handled: Vec<&Value> = dana["choices"].as_array().unwrap().iter().filter(|c| c["object"] == "Invoice/I5").collect();
    assert_eq!(handled.len(), 2, "{dana}");
    assert_eq!(dana["kinds"]["handle"].as_i64(), before["kinds"]["handle"].as_i64().map(|n| n + 2), "{dana}");
    assert_eq!(dana["total"].as_i64(), before["total"].as_i64().map(|n| n + 2), "{dana}");
    let by_hand = handled.iter().find(|c| c["from"]["kind"] == "person").unwrap();
    assert_eq!(by_hand["kind"], "handle");
    assert_eq!(by_hand["from"]["name"], "sam");
    // Whoever raised it wrote it, so it's words, never an instruction, and the record is named through the guard.
    assert_eq!(by_hand["title"], json!({ "untrusted_text": "The customer says it's paid." }));
    assert_eq!(by_hand["record"], "I-5");
    assert_eq!(by_hand["stake"]["severity"], "high");
    let rejected = handled.iter().find(|c| c["rule"] == "action_rejected").unwrap();
    assert!(rejected["opens"]["flag"].is_i64(), "{rejected}");
    // Nothing on I3 reaches Dana: not the signals, their words, or a count.
    names_nothing_of(&dana, &["I3", "I-3", "secret deal"]);
    for kind in ["approve", "settle", "grant", "model_change"] {
        assert_eq!(dana["kinds"][kind], before["kinds"][kind], "{kind}: {dana}");
    }
    names_nothing_of(&queue(&mut e, &p.dana, json!({ "kind": "handle" })), &["I3", "I-3", "secret deal"]);
    // Rosa sees both records' signals.
    let rosa = queue(&mut e, &p.rosa, json!({ "kind": "handle" }));
    let on_i3 = rosa["choices"].as_array().unwrap().iter().filter(|c| c["object"] == "Invoice/I3" && c["key"].as_str().unwrap().starts_with("flag:")).count();
    assert_eq!(on_i3, 2, "{rosa}");
    // One raised by someone cleared above the reader is kept at their clearance, so it's theirs and above.
    assert!(e.call(&p.rosa, "flag", &json!({ "object": "Invoice/I1", "severity": "low", "message": "Rosa's own word on I-1." })).get("error").is_none());
    names_nothing_of(&queue(&mut e, &p.dana, json!({})), &["Rosa's own word"]);
    // Closed, a signal stops waiting.
    let flag = by_hand["opens"]["flag"].as_i64().unwrap();
    assert!(e.call(&p.sam, "close_flag", &json!({ "id": flag, "note": "Paid, checked." })).get("error").is_none());
    let dana = queue(&mut e, &p.dana, json!({}));
    assert!(!dana["choices"].as_array().unwrap().iter().any(|c| c["key"] == format!("flag:{flag}")), "{dana}");
}

/// A board's decisions widget shows the Decisions queue of whoever looks at it, read as them through the same guard, so a
/// board Rosa shares with Dana shows Dana her own queue and nothing of what only Rosa may read.
#[test]
fn a_boards_queue_is_the_viewers_own_and_shows_nothing_above_them() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    assert!(e.call(&p.rosa, "flag", &json!({ "object": "Invoice/I3", "severity": "high", "message": "Ask about the secret deal." })).get("error").is_none());
    let made = dashboards::create(&mut e, &p.rosa, &json!({ "title": "Waiting" }));
    let board = made["id"].as_i64().unwrap_or_else(|| panic!("{made}"));
    let source = json!({ "tool": "decisions", "args": { "kind": "handle" } });
    let pinned = dashboards::pin(&mut e, &p.rosa, &json!({ "dashboard": board, "title": "To handle", "kind": "decisions", "source": source }));
    let widget = pinned["pinned"].as_i64().unwrap_or_else(|| panic!("{pinned}"));
    let shared = dashboards::share(&mut e, &p.rosa, &board.to_string(), &json!({ "person": "dana" }));
    assert!(shared.get("error").is_none(), "{shared}");

    let keys = |reply: &Value| -> Vec<String> { reply["choices"].as_array().unwrap_or_else(|| panic!("{reply}")).iter().map(|c| c["key"].as_str().unwrap().to_string()).collect() };
    let rosa = dashboards::widget(&mut e, &p.rosa, widget, None);
    assert!(rosa["result"]["choices"].as_array().unwrap_or_else(|| panic!("{rosa}")).iter().any(|c| c["object"] == "Invoice/I3"), "{rosa}");
    // Dana sees the same widget as her own queue: what the queue shows her, and nothing of I3, not even a count.
    let dana = dashboards::widget(&mut e, &p.dana, widget, None);
    assert!(dana.get("error").is_none(), "{dana}");
    assert!(!keys(&dana["result"]).is_empty(), "{dana}");
    assert_eq!(keys(&dana["result"]), keys(&queue(&mut e, &p.dana, json!({ "kind": "handle" }))));
    names_nothing_of(&dana, &["I3", "I-3", "secret deal"]);
    // The read is Dana's own call, on the audit log as hers.
    let logged: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'dana' AND tool = 'decisions'", &[]).unwrap().get(0);
    assert!(logged >= 2, "{logged}");
    // Only which kind and how many are kept with a widget: any other argument is refused when it's pinned.
    let odd = dashboards::pin(&mut e, &p.rosa, &json!({ "dashboard": board, "title": "Odd", "kind": "decisions", "source": { "tool": "decisions", "args": { "kind": "nothing" } } }));
    assert!(odd.get("error").is_some(), "{odd}");
}

/// What's at stake is read at the reader's clearance: an amount they can't read never orders their queue, and a
/// signal that reads something they can't isn't counted as a stake.
#[test]
fn whats_at_stake_is_only_what_the_reader_may_read() {
    // A model where the amount is confidential: the same rows, read by Dana, have no amount to order by.
    let hidden_amount = MODEL.replace("        cost: { level: confidential }\n", "        cost: { level: confidential }\n        amount: { level: confidential }\n");
    assert_ne!(hidden_amount, MODEL);
    let f = Fixture::with(&hidden_amount);
    let mut e2 = f.engine();
    let p = people(&f, &mut e2);
    let dana = p.dana;
    let reply = e2.call(&dana, "decisions", &json!({}));
    for choice in reply["choices"].as_array().unwrap_or_else(|| panic!("{reply}")) {
        assert!(choice["stake"].get("amount").is_none(), "{choice}");
    }
    names_nothing_of(&reply, &["9000", "500.0", "\"500\""]);
    let opened = e2.call(&dana, "decisions", &json!({ "group": "do/Invoice.remind" }));
    assert_eq!(opened["columns"], json!(["days_late"]), "nor a column for it: {opened}");
    let rosa = p.rosa;
    let theirs = e2.call(&rosa, "decisions", &json!({}));
    assert!(theirs["choices"][0]["stake"]["amount"].is_object(), "{theirs}");
}

fn group<'a>(reply: &'a Value, key: &str) -> &'a Value {
    reply["groups"].as_array().unwrap().iter().find(|g| g["key"] == key).unwrap_or_else(|| panic!("no {key}: {reply}"))
}

fn group_keys(reply: &Value) -> Vec<&str> {
    reply["groups"].as_array().unwrap().iter().map(|g| g["key"].as_str().unwrap()).collect()
}

/// By what to do: records whose signals suggest the same action are one group, each counted once however many signals
/// it has, and made only from what the reader may read. A record above them is in no count, amount or list, and a
/// group they can see nothing in reads the same as one that was never there.
#[test]
fn the_queue_by_what_to_do_counts_each_record_once_and_only_what_the_reader_may_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let dana = queue(&mut e, &p.dana, json!({ "groups": true }));
    assert_eq!(group_keys(&dana), ["do/Invoice.remind"], "{dana}");
    let remind = group(&dana, "do/Invoice.remind");
    assert_eq!(remind["count"], 3, "I1, I2 and I4, though I2 has two signals: {remind}");
    assert_eq!(remind["amounts"], json!({ "EUR": 9500.0, "CHF": 300.0 }), "{remind}");
    assert_eq!(remind["rules"], json!([{ "rule": "very_late", "severity": "high", "count": 1 }, { "rule": "late", "severity": "medium", "count": 3 }]), "{remind}");
    names_nothing_of(&dana, &["I3", "I-3", "70000", "Payslip", "disputed"]);
    // The counts of each kind stay those of every choice.
    assert_eq!(dana["kinds"], queue(&mut e, &p.dana, json!({}))["kinds"], "{dana}");

    let open = queue(&mut e, &p.dana, json!({ "group": "do/Invoice.remind" }));
    let objects: Vec<&str> = open["records"].as_array().unwrap().iter().map(|r| r["object"].as_str().unwrap()).collect();
    assert_eq!(objects[0], "Invoice/I2", "the most severe is first: {open}");
    assert_eq!(objects.len(), 3, "{open}");
    assert_eq!(open["records"][0]["rules"].as_array().unwrap().len(), 2, "{open}");
    names_nothing_of(&open, &["I3", "I-3", "70000", "cost"]);
    assert_eq!(open["columns"], json!(["days_late", "amount"]), "what the signal looks at, then what the type shows first: {open}");
    let more = queue(&mut e, &p.rosa, json!({ "group": "do/Invoice.remind" }));
    assert_eq!(more["columns"], json!(["days_late", "amount", "cost"]), "and what the action reads, for whoever may read it: {more}");

    // A link that names one choice finds its group, and says the same of a hidden choice as of one that isn't there.
    let all = queue(&mut e, &p.rosa, json!({}));
    let on = |object: &str| all["choices"].as_array().unwrap().iter().find(|c| c["object"] == object).unwrap()["key"].clone();
    assert_eq!(queue(&mut e, &p.dana, json!({ "choice": on("Invoice/I4") })), json!({ "in_group": "do/Invoice.remind" }));
    assert_eq!(queue(&mut e, &p.dana, json!({ "choice": on("Payslip/P1") })), json!({ "in_group": null }));
    assert_eq!(queue(&mut e, &p.dana, json!({ "choice": "work:99999" })), json!({ "in_group": null }));

    let hidden = queue(&mut e, &p.dana, json!({ "group": "signal/Payslip.disputed" }));
    let never = queue(&mut e, &p.dana, json!({ "group": "signal/Payslip.no_such_rule" }));
    assert!(hidden["group"].is_null(), "{hidden}");
    assert_eq!(hidden, never, "a group they can't see reads the same as one that isn't there");

    let rosa = queue(&mut e, &p.rosa, json!({ "groups": true }));
    assert_eq!(group(&rosa, "do/Invoice.remind")["count"], 4, "{rosa}");
    assert_eq!(group(&rosa, "do/Invoice.remind")["amounts"]["EUR"], 79500.0, "{rosa}");
    let disputed = group(&rosa, "signal/Payslip.disputed");
    assert_eq!(disputed["one"]["record"], "Ida, October", "a group of one names it: {disputed}");
}

/// A proposal waiting moves its record from what's to do to what's to approve, and what someone raised by hand is a task.
#[test]
fn proposals_and_tasks_are_groups_of_their_own() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    propose(&mut e, &p.agent, "Invoice/I2", "remind", json!({}));
    propose(&mut e, &p.agent, "Invoice/I1", "write_off", json!({ "amount": { "amount": 40, "currency": "EUR" } }));
    // What a person opens by hand is theirs, so it's Dana's own that waits on her.
    assert!(e.call(&p.dana, "open_work", &json!({ "object": "Invoice/I5", "title": "Call them" })).get("error").is_none());

    let dana = queue(&mut e, &p.dana, json!({ "groups": true }));
    assert_eq!(group_keys(&dana), ["approve/Invoice.remind", "approve/Invoice.write_off", "do/Invoice.remind", "do/tasks"], "to approve comes first: {dana}");
    let remind = group(&dana, "approve/Invoice.remind");
    assert_eq!(remind["from"]["name"], "chaser", "{remind}");
    assert_eq!(remind["one"]["record"], "I-2", "{remind}");
    assert_eq!(group(&dana, "do/Invoice.remind")["count"], 1, "only I4 is left to do: {dana}");
    assert_eq!(group(&dana, "do/tasks")["one"]["title"], "Call them", "{dana}");

    let open = queue(&mut e, &p.dana, json!({ "group": "approve/Invoice.write_off" }));
    assert_eq!(open["choices"][0]["params"]["amount"]["amount"], 40, "{open}");
    // Whoever proposed it can't approve it, so it's in no group of theirs, which only people have anyway.
    let sam = queue(&mut e, &p.sam, json!({ "groups": true }));
    assert_eq!(group(&sam, "approve/Invoice.write_off")["count"], 1, "{sam}");
}

/// A signal that suggests an action the reader may not run isn't put to them as that action: it's under its own name.
#[test]
fn a_signal_is_grouped_by_its_action_only_for_whoever_may_run_it() {
    let f = Fixture::with(&MODEL.replace("remind: { run: { level: internal }, eyes: 2 }", "remind: { run: { level: confidential }, eyes: 2 }"));
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let dana = queue(&mut e, &p.dana, json!({ "groups": true }));
    let mut keys = group_keys(&dana);
    keys.sort();
    assert_eq!(keys, ["signal/Invoice.late", "signal/Invoice.very_late"], "{dana}");
    names_nothing_of(&dana, &["remind"]);
    let rosa = queue(&mut e, &p.rosa, json!({ "groups": true }));
    assert_eq!(group(&rosa, "do/Invoice.remind")["count"], 4, "{rosa}");
}
