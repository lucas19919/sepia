//! Sepia's own things as objects, against real Postgres, with a small model and rows written by hand.
//! Needs the test store from `deploy/`.
//!
//! Invoice I3 is secret, so it's raised to confidential, and payslips are only for finance at confidential. Dana is an
//! internal clerk, and so is Sam. Rosa is cleared for everything, so she may manage. Chaser is an internal agent, and
//! the auditor an agent cleared for everything.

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
    actions:
      send_reminder:
        meaning: "Send a reminder."
        use_when: "It's late."
        context: [days_late]
        effects:
          - set: { note: "'Reminded.'" }
        undo: irreversible
    security:
      read: { level: internal }
      raise:
        - when: "secret"
          to: confidential
      actions:
        send_reminder: { run: { level: internal }, eyes: 2 }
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
INSERT INTO sepia.syncs (version, stats) VALUES ('{version}', '{"types": {"Invoice": {"seen": 4, "created": 4, "changed": 0, "merged": 0, "missing": 0, "quarantined": 1}}}');
INSERT INTO objects."Invoice" (_id, _level, _first_sync, _last_change, number, amount__amount, amount__currency, days_late, secret) VALUES
    ('I1', 1, 1, 1, 'I-1', 500, 'EUR', 10, false),
    ('I2', 1, 1, 1, 'I-2', 9000, 'EUR', 45, false),
    ('I3', 2, 1, 1, 'I-3', 70000, 'EUR', 60, true),
    ('I4', 1, 1, 1, 'I-4', 300, 'EUR', 5, false);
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
        let data = if model == MODEL { DATA.replace("{version}", &compiled.version) } else { String::new() };
        let (name, dsn) = store::seeded("own", &compiled.ontology, &data);
        let f = Self { compiled, name, dsn };
        if model == MODEL {
            let checker = sepia_ontology::check::Checker::new(&f.compiled.ontology, None, &f.compiled.profiles);
            checker.run();
            sepia_actions::flags::refresh(&mut f.client(), &f.compiled, &checker, None).unwrap();
        }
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
    chaser: Actor,
    auditor: Actor,
    /// An agent at Dana's clearance, to show a person and an agent read the same.
    twin: Actor,
}

fn people(f: &Fixture, e: &mut Engine<'_>) -> People {
    let p = People {
        dana: f.actor(e, "dana", "person", "internal", &[]),
        sam: f.actor(e, "sam", "person", "internal", &[]),
        rosa: f.actor(e, "rosa", "person", "restricted", &["finance"]),
        chaser: f.actor(e, "chaser", "agent", "internal", &[]),
        auditor: f.actor(e, "auditor", "agent", "restricted", &["finance"]),
        twin: f.actor(e, "twin", "agent", "internal", &[]),
    };
    for (agent, task) in [("chaser", "Chase late invoices."), ("auditor", "Check payslips and secret invoices."), ("twin", "Read along.")] {
        sepia_engine::agents::set(&mut f.client(), agent, task, &["Invoice.late".to_string()], None).unwrap();
    }
    p
}

fn ok(reply: Value) -> Value {
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

fn propose(e: &mut Engine<'_>, who: &Actor, object: &str, action: &str) -> i64 {
    let reply = e.call(who, "run_action", &json!({ "object": object, "action": action, "params": {}, "reason": "It's late, and nobody has written.", "key": format!("{object}-{action}") }));
    assert_eq!(reply["state"], "waiting", "{reply}");
    reply["run"].as_i64().unwrap()
}

fn decide(e: &mut Engine<'_>, who: &Actor, run: i64, decision: &str, note: &str) {
    ok(e.call(who, "decide", &json!({ "id": run, "decision": decision, "note": note })));
}

fn objects(reply: &Value) -> Vec<String> {
    reply["records"].as_array().unwrap_or_else(|| panic!("{reply}")).iter().map(|r| r["object"].as_str().unwrap().to_string()).collect()
}

/// Nothing in a reply names any of these.
fn names_nothing_of(reply: &Value, hidden: &[&str]) {
    let text = reply.to_string();
    for h in hidden {
        assert!(!text.contains(h), "{h} shows in {reply}");
    }
}

/// Decisions on four invoices and a payslip. Sam declines the reminder on I1 and approves the one on I2. The auditor
/// proposes on I3, which is secret, and on the payslip, and Rosa declines the one on I3. Chaser's reminder on I4 waits, and then I4 is raised out of
/// Dana's reach. Returns the runs on I1, I2, I3, I4 and P1.
fn decisions(f: &Fixture, e: &mut Engine<'_>, p: &People) -> [i64; 5] {
    let i1 = propose(e, &p.chaser, "Invoice/I1", "send_reminder");
    let i2 = propose(e, &p.chaser, "Invoice/I2", "send_reminder");
    let i3 = propose(e, &p.auditor, "Invoice/I3", "send_reminder");
    let i4 = propose(e, &p.chaser, "Invoice/I4", "send_reminder");
    let p1 = propose(e, &p.auditor, "Payslip/P1", "correct");
    decide(e, &p.sam, i1, "decline", "They paid yesterday.");
    decide(e, &p.sam, i2, "approve", "Go ahead.");
    decide(e, &p.rosa, i3, "decline", "Not the secret one, it's under review.");
    f.execute("UPDATE objects.\"Invoice\" SET _level = 2, secret = true WHERE _id = 'I4'");
    [i1, i2, i3, i4, p1]
}

// The done test: Decided is a list, and an agent's record is measures over its decisions.

#[test]
fn decided_is_a_list_and_an_agents_record_is_measures_over_its_decisions() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let [i1, i2, ..] = decisions(&f, &mut e, &p);

    // Decided: every decision Dana may read, with who decided, why, and what happened to the write.
    let decided = ok(e.call(&p.dana, "query", &json!({ "type": "Decision", "fields": ["action", "decision", "state", "decided_by", "note", "record"], "sort": "proposed_at" })));
    assert_eq!(objects(&decided), [format!("Decision/{i1}"), format!("Decision/{i2}")], "only the two on records she may read: {decided}");
    assert_eq!(decided["total"], 2);
    assert_eq!(decided["counts_only_what_you_may_read"], true);
    let first = &decided["records"][0]["fields"];
    assert_eq!(first["decision"], "declined");
    assert_eq!(first["decided_by"], "sam");
    assert_eq!(first["record"], "Invoice/I1");
    assert_eq!(first["note"], json!({ "untrusted_text": "They paid yesterday." }), "what a person wrote is marked as theirs");
    assert_eq!(decided["records"][0]["title"], "send_reminder: I-1");

    // Narrowed the way Explore narrows a list, by clicking how its values spread.
    let declined = ok(e.call(&p.dana, "query", &json!({ "type": "Decision", "filter": "(decision == \"declined\") && month(decided_at) == month(today())" })));
    assert_eq!(objects(&declined), [format!("Decision/{i1}")]);
    let spread = ok(e.call(&p.dana, "spread", &json!({ "type": "Decision", "by": ["decision", "agent"] })));
    assert_eq!(spread["total"], 2);
    let counts: Vec<(Value, Value)> = spread["spreads"][0]["values"].as_array().unwrap().iter().map(|v| (v["value"].clone(), v["count"].clone())).collect();
    assert_eq!(counts, [(json!("approved"), json!(1)), (json!("declined"), json!(1))], "{spread}");
    assert_eq!(spread["spreads"][1]["values"][0]["value"], "Agent/chaser");

    // Outcomes are measures.
    let by = ok(e.call(&p.dana, "metric", &json!({ "name": "Decision.count", "group_by": "decision" })));
    assert_eq!(by["groups_total"], 2, "{by}");
    let rate = ok(e.call(&p.dana, "metric", &json!({ "name": "Decision.approval_rate" })));
    assert_eq!(rate["value"], 0.5);

    // A decision opens as a dossier and a semantic object, through the same read, linked to its record and its agent.
    let read = ok(e.call(&p.dana, "read", &json!({ "object": format!("Decision/{i1}") })));
    assert_eq!(read["identity"]["type"], "Decision");
    assert_eq!(read["identity"]["builtin"], true);
    assert_eq!(read["identity"]["part"], format!("Decision/{i1}#identity"));
    let links: Vec<(String, Value)> = read["links"]["links"].as_array().unwrap().iter().map(|l| (l["link"].as_str().unwrap().to_string(), l["first"][0]["object"].clone())).collect();
    assert_eq!(links, [("record".to_string(), json!("Invoice/I1")), ("agent".to_string(), json!("Agent/chaser"))]);
    assert_eq!(read["links"]["links"][0]["first"][0]["title"], "I-1");
    let kinds: Vec<&str> = read["history"]["events"].as_array().unwrap().iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["finished", "decided", "proposed"], "newest first: {read}");
    for part in sepia_engine::tools::PARTS {
        assert!(read.get(part).is_some(), "a decision has every part: {part}");
    }

    // An agent's record: measures over the decisions the reader may read.
    let chaser = ok(e.call(&p.dana, "read", &json!({ "object": "Agent/chaser", "parts": ["measures", "links"] })));
    let measure = |name: &str| chaser["measures"]["measures"].as_array().unwrap().iter().find(|m| m["name"] == name).unwrap()["value"].clone();
    assert_eq!(measure("decision_count"), 2, "I4's decision is out of her reach now: {chaser}");
    assert_eq!(measure("approved_count"), 1);
    assert_eq!(measure("declined_count"), 1);
    assert_eq!(measure("approval_rate"), 0.5);
    assert_eq!(chaser["links"]["links"][0]["count"], 2);
    // Rosa may read all three of its decisions, including the one still waiting.
    let theirs = ok(e.call(&p.rosa, "query", &json!({ "type": "Agent", "ids": ["chaser"], "fields": ["decision_count", "approval_rate"] })));
    assert_eq!(theirs["records"][0]["fields"]["decision_count"], 3, "{theirs}");
    // An agent's list of decisions is a set that opens in Explore.
    let followed = ok(e.call(&p.dana, "query", &json!({ "type": "Decision", "via": { "type": "Agent", "link": "decisions", "ids": ["chaser"] } })));
    assert_eq!(followed["total"], 2);
    // And the records behind a set of decisions are a set of their own type.
    let behind = ok(e.call(&p.dana, "query", &json!({ "type": "Invoice", "via": { "type": "Decision", "link": "record", "filter": "decision == \"declined\"" } })));
    assert_eq!(objects(&behind), ["Invoice/I1"]);
}

// Guard tests: a decision about a hidden record leaves no trace.

#[test]
fn a_decision_about_a_hidden_record_leaves_no_trace() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let [_, _, i3, i4, p1] = decisions(&f, &mut e, &p);
    let hidden: Vec<String> = [i3, i4, p1].iter().map(|r| format!("Decision/{r}")).collect();
    let hidden_text = ["I-3", "I-4", "Ida", "Payslip", "secret one", "Invoice/I3", "Invoice/I4"];

    // Not in a list, a count, a spread, a search, a metric, or a link.
    let all = ok(e.call(&p.dana, "query", &json!({ "type": "Decision", "fields": ["record", "note", "reason"] })));
    assert_eq!(all["total"], 2);
    names_nothing_of(&all, &hidden_text);
    let counted = ok(e.call(&p.dana, "metric", &json!({ "name": "Decision.count" })));
    assert_eq!(counted["value"], 2);
    let grouped = ok(e.call(&p.dana, "metric", &json!({ "name": "Decision.count", "group_by": "record_type" })));
    assert_eq!(grouped["groups"], json!([{ "group": "Invoice", "value": 2 }]), "no payslip group: {grouped}");
    let spread = ok(e.call(&p.dana, "spread", &json!({ "type": "Decision" })));
    assert_eq!(spread["total"], 2);
    names_nothing_of(&spread, &hidden_text);
    let found = ok(e.call(&p.dana, "search", &json!({ "query": "send_reminder", "type": "Decision" })));
    assert_eq!(found["results"].as_array().unwrap().len(), 2);
    names_nothing_of(&found, &hidden_text);
    for object in &hidden {
        for tool in ["read", "linked", "compute"] {
            let reply = e.call(&p.dana, tool, &json!({ "object": object, "link": "record", "function": "hours_to_decide" }));
            assert_eq!(reply["error"], "not_found", "{tool} {object}: {reply}");
        }
    }
    let titles = ok(e.call(&p.dana, "titles", &json!({ "objects": hidden })));
    assert_eq!(titles["titles"], json!({}));
    let by_id = ok(e.call(&p.dana, "query", &json!({ "type": "Decision", "ids": [i3.to_string(), i4.to_string(), p1.to_string()] })));
    assert_eq!(by_id["total"], 0);
    // The chaser's dossier counts only what she may read of what it did.
    let chaser = ok(e.call(&p.dana, "read", &json!({ "object": "Agent/chaser" })));
    names_nothing_of(&chaser, &hidden_text);
    names_nothing_of(&chaser, &[&format!("Decision/{i4}")]);
    // An agent cleared for more than her doesn't exist for her, and nor do the decisions it made.
    assert_eq!(e.call(&p.dana, "read", &json!({ "object": "Agent/auditor" }))["error"], "not_found");
    let agents = ok(e.call(&p.dana, "query", &json!({ "type": "Agent" })));
    assert_eq!(objects(&agents), ["Agent/chaser", "Agent/twin"]);

    // Rosa may read all of them.
    let rosa = ok(e.call(&p.rosa, "query", &json!({ "type": "Decision" })));
    assert_eq!(rosa["total"], 5);
    let auditor = ok(e.call(&p.rosa, "read", &json!({ "object": "Agent/auditor", "parts": ["measures"] })));
    assert_eq!(auditor["measures"]["measures"][0]["value"], 2, "{auditor}");

    // A person and an agent at the same clearance read the same.
    let twin = ok(e.call(&p.twin, "query", &json!({ "type": "Decision", "fields": ["record", "note", "decision"] })));
    let dana = ok(e.call(&p.dana, "query", &json!({ "type": "Decision", "fields": ["record", "note", "decision"] })));
    assert_eq!(twin, dana);
    let read_twin = ok(e.call(&p.twin, "read", &json!({ "object": "Agent/chaser" })));
    assert_eq!(read_twin, chaser);

    // Every read is on the record.
    let logged: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'dana' AND tool IN ('query', 'read', 'metric', 'spread', 'search')", &[]).unwrap().get(0);
    assert!(logged >= 10, "{logged}");
}

// Speed: a page of decisions reads only that page, and every run is checked as before, so a count, and each
// page of one, names and counts only what the reader may see. A run an import made that needed nobody isn't a decision.

#[test]
fn a_page_of_decisions_counts_and_shows_only_what_the_reader_may_see() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let [i1, i2, _, _, p1] = decisions(&f, &mut e, &p);
    let hidden_text = ["I-3", "I-4", "Ida", "Payslip", "secret one", "Invoice/I3", "Invoice/I4"];
    let page = |e: &mut Engine<'_>, who: &Actor, offset: u64| ok(e.call(who, "query", &json!({ "type": "Decision", "limit": 1, "offset": offset, "fields": ["record", "note", "decision"] })));

    // One at a time, newest first: Dana sees the two she may, and the count is of those alone.
    let (first, second, past) = (page(&mut e, &p.dana, 0), page(&mut e, &p.dana, 1), page(&mut e, &p.dana, 2));
    assert_eq!((&first["total"], objects(&first)), (&json!(2), vec![format!("Decision/{i2}")]), "{first}");
    assert_eq!(objects(&second), [format!("Decision/{i1}")]);
    assert_eq!((&past["total"], &past["returned"]), (&json!(2), &json!(0)));
    for reply in [&first, &second, &past] {
        names_nothing_of(reply, &hidden_text);
    }
    assert_eq!(first["records"][0]["fields"]["decision"], "approved");
    // The page is the one a list of every decision she may see gives, read in full.
    let whole = ok(e.call(&p.dana, "query", &json!({ "type": "Decision", "sort": "proposed_at", "descending": true, "limit": 1, "fields": ["record", "note", "decision"] })));
    assert_eq!(whole["records"], first["records"]);
    // An agent at her clearance reads the same page, and Rosa counts all five.
    assert_eq!(page(&mut e, &p.twin, 0), first);
    assert_eq!(page(&mut e, &p.rosa, 0)["total"], 5);

    // I1 merged into I3, which she can't read, takes its decision out of her reach: in a count, a page and a dossier.
    f.execute("INSERT INTO sepia.merges (object_type, from_id, into_id, sync_id) VALUES ('Invoice', 'I1', 'I3', 1); DELETE FROM objects.\"Invoice\" WHERE _id = 'I1'");
    let merged = page(&mut e, &p.dana, 0);
    assert_eq!((&merged["total"], objects(&merged)), (&json!(1), vec![format!("Decision/{i2}")]), "{merged}");
    assert_eq!(page(&mut e, &p.dana, 1)["returned"], 0);
    assert_eq!(e.call(&p.dana, "read", &json!({ "object": format!("Decision/{i1}") }))["error"], "not_found");
    let chaser = ok(e.call(&p.dana, "query", &json!({ "type": "Agent", "ids": ["chaser"], "fields": ["decision_count"] })));
    assert_eq!(chaser["records"][0]["fields"]["decision_count"], 1, "{chaser}");
    // Rosa reads I3, so for her it's still there, on the record it was merged into.
    assert_eq!(page(&mut e, &p.rosa, 0)["total"], 5);

    // An imported run that needed nobody's approval isn't a decision, in a page, a count or an agent's record. One that
    // waits for a person is, as before.
    f.execute(&format!("UPDATE sepia.runs SET imported = 'invoices.csv', approvals_needed = 0 WHERE id = {i2}; UPDATE sepia.runs SET imported = 'payslips.csv' WHERE id = {p1}"));
    let rosa = page(&mut e, &p.rosa, 0);
    assert_eq!(rosa["total"], 4, "{rosa}");
    assert_ne!(objects(&rosa), [format!("Decision/{i2}")]);
    assert_eq!(ok(e.call(&p.rosa, "metric", &json!({ "name": "Decision.count" })))["value"], 4);
    assert_eq!(e.call(&p.rosa, "read", &json!({ "object": format!("Decision/{i2}") }))["error"], "not_found");
    let auditor = ok(e.call(&p.rosa, "query", &json!({ "type": "Decision", "ids": [p1.to_string()] })));
    assert_eq!(auditor["total"], 1, "a payslip's import waits for a person, so it's a decision: {auditor}");
    let chaser = ok(e.call(&p.rosa, "query", &json!({ "type": "Agent", "ids": ["chaser"], "fields": ["decision_count"] })));
    assert_eq!(chaser["records"][0]["fields"]["decision_count"], 2, "{chaser}");
    let decided = ok(e.call(&p.rosa, "decided", &json!({})));
    assert!(!decided.to_string().contains(&format!("Decision/{i2}\"")), "{decided}");
}

/// Sepia's own types parse filters with their own parser, which has the same limits as the compiler's.
#[test]
fn a_filter_on_sepias_own_things_nested_too_deep_is_refused() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let deep = format!("{}decision == \"declined\"{}", "(".repeat(2000), ")".repeat(2000));
    for key in ["filter", "sort"] {
        let refused = e.call(&p.dana, "query", &json!({ "type": "Decision", key: deep }));
        assert_eq!(refused["error"], "expression_too_big", "{key}: {refused}");
    }
    let fine = format!("{}decision == \"declined\"{}", "(".repeat(60), ")".repeat(60));
    ok(e.call(&p.dana, "query", &json!({ "type": "Decision", "filter": fine })));
}

#[test]
fn what_a_person_wrote_needs_their_clearance_and_cant_be_filtered_by() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    // Rosa declines a reminder Dana may read, writing a note from what only she may read.
    let run = propose(&mut e, &p.chaser, "Invoice/I2", "send_reminder");
    decide(&mut e, &p.rosa, run, "decline", "Same customer as I-3, which is under review.");
    let read = ok(e.call(&p.dana, "read", &json!({ "object": format!("Decision/{run}"), "parts": ["values", "history"] })));
    let note = read["values"]["values"].as_array().unwrap().iter().find(|v| v["name"] == "note").unwrap();
    assert_eq!(note["value"], json!({ "withheld": true }), "{read}");
    names_nothing_of(&read, &["I-3", "under review"]);
    // The chaser's reason is readable to her, and marked as its words.
    assert_eq!(read["values"]["values"].as_array().unwrap().iter().find(|v| v["name"] == "reason").unwrap()["value"], json!({ "untrusted_text": "It's late, and nobody has written." }));

    // A condition on what someone wrote would test what she may not read, so it's refused, and so is sorting by it.
    for (key, value) in [("filter", "note.contains(\"I-3\")"), ("filter", "note == null"), ("sort", "reason")] {
        let reply = e.call(&p.dana, "query", &json!({ "type": "Decision", key: value }));
        assert_eq!(reply["error"], "not_cleared", "{key} {value}: {reply}");
    }
    assert_eq!(e.call(&p.dana, "metric", &json!({ "name": "Decision.count", "group_by": "note" }))["error"], "not_cleared");
    let spread = ok(e.call(&p.dana, "spread", &json!({ "type": "Decision", "by": ["note"] })));
    assert!(spread["spreads"][0].get("cant_spread").is_some(), "{spread}");
    assert_eq!(e.call(&p.dana, "query", &json!({ "type": "Decision", "filter": "record.number == \"I-2\"" }))["error"], "cant_filter");
    assert_eq!(e.call(&p.dana, "query", &json!({ "type": "Decision", "fields": ["record.number"] }))["error"], "unknown_field");
    // Words in a title find a record, but never through what someone wrote.
    let found = ok(e.call(&p.dana, "query", &json!({ "type": "Decision", "text": "under review" })));
    assert_eq!(found["total"], 0);
    // Nothing writes through these types.
    assert_eq!(e.call(&p.dana, "run_action", &json!({ "object": format!("Decision/{run}"), "action": "send_reminder", "reason": "x", "key": "k" }))["error"], "sepias_own");
}

#[test]
fn a_signal_on_a_hidden_record_leaves_no_trace() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let signals = ok(e.call(&p.dana, "query", &json!({ "type": "Signal", "fields": ["rule", "record", "open", "days_open"] })));
    let on: Vec<Value> = signals["records"].as_array().unwrap().iter().map(|r| r["fields"]["record"].clone()).collect();
    assert_eq!(signals["total"], 3, "I1, I2 and I4 are late, and I3 and the payslip are out of reach: {signals}");
    assert!(on.contains(&json!("Invoice/I1")) && !on.contains(&json!("Invoice/I3")), "{signals}");
    names_nothing_of(&signals, &["I-3", "Ida", "disputed"]);
    assert_eq!(ok(e.call(&p.dana, "metric", &json!({ "name": "Signal.open_count" })))["value"], 3);
    let by = ok(e.call(&p.dana, "spread", &json!({ "type": "Signal", "by": ["severity", "record_type"] })));
    assert_eq!(by["spreads"][1]["values"], json!([{ "value": "Invoice", "count": 3 }]), "{by}");
    let hidden: i64 = f.client().query_one("SELECT id FROM sepia.flags WHERE object_id = 'I3'", &[]).unwrap().get(0);
    assert_eq!(e.call(&p.dana, "read", &json!({ "object": format!("Signal/{hidden}") }))["error"], "not_found");

    // A signal opens as a dossier, linked to its record.
    let first = signals["records"][0]["object"].as_str().unwrap().to_string();
    let read = ok(e.call(&p.dana, "read", &json!({ "object": first, "parts": ["links", "history"] })));
    assert_eq!(read["links"]["links"][0]["link"], "record");
    assert_eq!(read["history"]["events"][0]["kind"], "signal_opened");

    // Rosa sees all five, payslip included.
    assert_eq!(ok(e.call(&p.rosa, "metric", &json!({ "name": "Signal.count" })))["value"], 5);
    // When I4 is raised out of Dana's reach, its signal goes too.
    f.execute("UPDATE objects.\"Invoice\" SET _level = 2 WHERE _id = 'I4'");
    assert_eq!(ok(e.call(&p.dana, "metric", &json!({ "name": "Signal.count" })))["value"], 2);
}

#[test]
fn sources_syncs_and_changes_are_only_for_whoever_may_manage() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    f.execute("INSERT INTO sepia.onboardings (name, goal, levels, sources, state) VALUES ('usual_delay', 'Add how long each customer usually takes to pay', '{}', '{}', 'drafted')");

    // For Dana and for an agent, these types don't exist: not in the catalog, nor in any read.
    for who in [&p.dana, &p.chaser, &p.auditor] {
        let catalog = e.call(who, "catalog", &json!({}));
        let names: Vec<&str> = catalog["types"].as_array().map(|t| t.iter().filter_map(|t| t["name"].as_str()).collect()).unwrap_or_default();
        for ty in ["Source", "Sync", "ModelChange"] {
            assert!(!names.contains(&ty), "{ty} for {}", who.id);
            for (tool, args) in [("query", json!({ "type": ty })), ("metric", json!({ "name": format!("{ty}.count") })), ("read", json!({ "object": format!("{ty}/1") }))] {
                assert_eq!(e.call(who, tool, &args)["error"], "unknown_type", "{tool} {ty} for {}", who.id);
            }
        }
        let model = ok(e.call(who, "search_model", &json!({ "query": "change to the model" })));
        names_nothing_of(&model, &["ModelChange", "usual_delay"]);
    }
    // Boards are for people only.
    assert_eq!(e.call(&p.chaser, "query", &json!({ "type": "Board" }))["error"], "unknown_type");

    // Rosa may manage, so she reads them, and data health is a measure over them.
    let changes = ok(e.call(&p.rosa, "query", &json!({ "type": "ModelChange", "filter": "state == \"drafted\"", "fields": ["goal", "kind"] })));
    assert_eq!(objects(&changes), ["ModelChange/usual_delay"]);
    assert_eq!(changes["records"][0]["fields"]["goal"], json!({ "untrusted_text": "Add how long each customer usually takes to pay" }));
    let syncs = ok(e.call(&p.rosa, "query", &json!({ "type": "Sync", "fields": ["quarantined", "created"] })));
    assert_eq!(syncs["records"][0]["fields"], json!({ "quarantined": 1, "created": 4 }));
    assert_eq!(ok(e.call(&p.rosa, "metric", &json!({ "name": "Sync.quarantined_total" })))["value"], 1);
    assert_eq!(ok(e.call(&p.rosa, "query", &json!({ "type": "Source" })))["total"], 0, "this model reads no sources");
    let catalog = ok(e.call(&p.rosa, "catalog", &json!({})));
    let own: Vec<&str> = catalog["types"].as_array().unwrap().iter().filter(|t| t["builtin"] == true).map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(own, ["Decision", "Signal", "Agent", "Source", "Sync", "Document", "Board", "ModelChange"]);
}

#[test]
fn a_board_shows_to_its_owner_and_whoever_it_is_shared_with() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    f.execute("INSERT INTO sepia.dashboards (owner, title, writer_level, writer_compartments) VALUES ('dana', 'Late invoices', 1, '{}'), ('rosa', 'Payroll checks', 3, '{finance}')");
    let dana = ok(e.call(&p.dana, "query", &json!({ "type": "Board", "fields": ["name", "owner", "shared"] })));
    assert_eq!(dana["total"], 1);
    assert_eq!(dana["records"][0]["fields"]["name"], "Late invoices");
    assert_eq!(ok(e.call(&p.sam, "query", &json!({ "type": "Board" })))["total"], 0);
    // Shared with Sam, Rosa's board shows him who it's from, not what she called it.
    f.execute("INSERT INTO sepia.shares (kind, item, person, shared_by, can_edit) SELECT 'board', id, 'sam', 'rosa', false FROM sepia.dashboards WHERE owner = 'rosa'");
    let sam = ok(e.call(&p.sam, "query", &json!({ "type": "Board", "fields": ["name", "shared"] })));
    assert_eq!(sam["records"][0]["fields"], json!({ "name": "Shared by rosa", "shared": true }), "{sam}");
    names_nothing_of(&sam, &["Payroll"]);
}

#[test]
fn a_model_cant_take_the_name_of_one_of_sepias_own_types() {
    let model = MODEL.replace("  Payslip:", "  Decision:");
    let f = Fixture::with(&model);
    let refused = Engine::open(&f.compiled, &f.dsn).err().expect("the engine refuses the model").to_string();
    assert!(refused.contains("Decision") && refused.contains("Rename"), "{refused}");
}
