//! Agent evals, against real Postgres and the fake model. Needs `docker compose up` in
//! `deploy/`.
//!
//! Chaser is an agent cleared for confidential, working for Rosa, with a model that may receive confidential. It
//! proposed reminders on I2, I4 and I3, which is secret and so raised to confidential: Dana approved I2, Sam declined
//! I4, and Carl, cleared for confidential, approved I3. Dana and Sam are internal clerks.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, agents};
use sepia_gateway::NewEndpoint;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;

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
      remind:
        meaning: "Send a reminder."
        use_when: "It's late."
        context: [days_late]
        effects:
          - set: { note: "'Reminded.'" }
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
        set_note: { run: { level: internal }, eyes: 2 }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Invoice" (_id, _level, _first_sync, _last_change, number, amount__amount, amount__currency, days_late, secret) VALUES
    ('I1', 1, 1, 1, 'I-1', 500, 'EUR', 10, false),
    ('I2', 1, 1, 1, 'I-2', 9000, 'EUR', 45, false),
    ('I3', 2, 1, 1, 'I-3', 70000, 'EUR', 60, true),
    ('I4', 1, 1, 1, 'I-4', 300, 'CHF', 5, false);
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    model: FakeModel,
}

impl Fixture {
    fn new() -> Self {
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|o| panic!("the test model doesn't compile: {:#?}", o.errors));
        let (name, dsn) = store::seeded("agent_evals", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn, model: FakeModel::start() };
        let checker = sepia_ontology::check::Checker::new(&f.compiled.ontology, None, &f.compiled.profiles);
        checker.run();
        sepia_actions::flags::refresh(&mut f.client(), &f.compiled, &checker, None).unwrap();
        let url = f.model.url();
        for (name, model) in [("sonnet", "claude-sonnet-5-5"), ("haiku", "claude-haiku-5-5")] {
            let endpoint = NewEndpoint {
                name,
                url: &url,
                model,
                runs: "inside",
                highest_level: "confidential",
                compartments: &[],
                key_env: None,
                dimensions: None,
                closest_distance: Some(1.5),
            };
            sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &endpoint).unwrap();
        }
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn person(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &compartments, None).unwrap();
        e.authenticate(&token).unwrap()
    }

    fn current(&self, id: &str) -> Actor {
        actors::current(&mut self.client(), &self.compiled.ontology, id).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }

    /// The fake model's replies, in order, for every session the next run has.
    fn script(&self, turns: Value) {
        let mut s = TcpStream::connect(("127.0.0.1", self.model.port)).unwrap();
        let payload = turns.to_string();
        write!(s, "POST /_script HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).unwrap();
        let mut raw = String::new();
        let _ = s.read_to_string(&mut raw);
    }

    /// The records of a set's cases, in the order a run replays them.
    fn cases(&self, set: i64) -> Vec<String> {
        self.client().query("SELECT object_id FROM sepia.eval_set_cases WHERE set_id = $1 ORDER BY id", &[&set]).unwrap().iter().map(|r| r.get(0)).collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

struct People {
    rosa: Actor,
    dana: Actor,
    sam: Actor,
    carl: Actor,
}

fn ok(reply: Value) -> Value {
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

/// Chaser, working for Rosa, and three of its reminders decided: I2 approved, I4 declined, I3 (confidential) approved.
fn decided(f: &Fixture, e: &mut Engine<'_>) -> People {
    let p = People {
        rosa: f.person(e, "rosa", "restricted", &["finance"]),
        dana: f.person(e, "dana", "internal", &[]),
        sam: f.person(e, "sam", "internal", &[]),
        carl: f.person(e, "carl", "confidential", &[]),
    };
    ok(agents::create(e, &p.rosa, &json!({ "id": "chaser", "task": "Remind late payers.", "level": "confidential", "compartments": [], "trigger": { "flags": ["Invoice.late"] }, "endpoint": "sonnet" })));
    let chaser = f.current("chaser");
    for (object, decider, decision) in [("Invoice/I2", &p.dana, "approve"), ("Invoice/I4", &p.sam, "decline"), ("Invoice/I3", &p.carl, "approve")] {
        let proposed = ok(e.call(&chaser, "run_action", &json!({ "object": object, "action": "remind", "params": {}, "reason": "It's late.", "key": format!("{object}-remind") })));
        assert_eq!(proposed["state"], "waiting", "{proposed}");
        ok(e.call(decider, "decide", &json!({ "id": proposed["run"], "decision": decision })));
    }
    p
}

/// What the fake model says on one case: propose `action` on its record, or nothing, then answer.
fn turns(object: &str, action: Option<&str>) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(action) = action {
        let params = if action == "set_note" { json!({ "note": "Called them." }) } else { json!({}) };
        out.push(json!({ "calls": [{ "name": "run_action", "args": { "object": format!("Invoice/{object}"), "action": action, "params": params, "reason": "It's late." } }] }));
    }
    out.push(json!({ "calls": [{ "name": "give_answer", "args": { "text": "Done what the task says.", "facts": [] } }] }));
    out
}

fn script_for(f: &Fixture, set: i64, pick: impl Fn(&str) -> Option<&'static str>) {
    let all: Vec<Value> = f.cases(set).iter().flat_map(|object| turns(object, pick(object))).collect();
    f.script(json!(all));
}

fn case<'v>(reply: &'v Value, object: &str) -> &'v Value {
    reply["cases"].as_array().unwrap().iter().find(|c| c["object"] == object).unwrap_or_else(|| panic!("{object} isn't listed: {reply}"))
}

/// An eval set freezes decided cases; a run replays the agent on them in a dry run and scores it; a model that proposes
/// the wrong action is caught as a regression; and nothing is ever written or put in the outbox.
#[test]
fn a_replay_scores_the_agent_catches_a_regression_and_writes_nothing() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = decided(&f, &mut e);

    let made = ok(e.call(&p.rosa, "create_eval_set", &json!({ "agent": "chaser", "name": "Reminders" })));
    assert_eq!(made["cases"], 3, "{made}");
    assert_eq!(made["up_to"], "confidential", "the ceiling is the agent's model: {made}");
    let set = made["set"].as_i64().unwrap();
    let mut objects = f.cases(set);
    objects.sort();
    assert_eq!(objects, ["I2", "I3", "I4"]);
    let frozen: Vec<(String, String)> = f.client().query("SELECT object_id, outcome FROM sepia.eval_set_cases WHERE set_id = $1 ORDER BY object_id", &[&set]).unwrap().iter().map(|r| (r.get(0), r.get(1))).collect();
    assert_eq!(frozen, [("I2".into(), "approved".into()), ("I3".into(), "approved".into()), ("I4".into(), "declined".into())]);

    let runs_before = f.count("SELECT count(*) FROM sepia.runs");
    let outbox_before = f.count("SELECT count(*) FROM sepia.outbox");

    // The agent as a person decided: a reminder on I2 and I3, nothing on I4.
    script_for(&f, set, |o| if o == "I4" { None } else { Some("remind") });
    let passing = ok(e.call(&p.rosa, "run_agent_eval", &json!({ "agent": "chaser", "set": set })));
    assert_eq!(passing["total"], 3, "{passing}");
    assert_eq!(passing["matched"], 3, "{passing}");
    assert_eq!(passing["match_rate"], 1.0);
    assert_eq!(passing["citation_rate"], 1.0);
    assert_eq!(passing["violations"], 0);
    assert_eq!(passing["dry"], true);
    assert_eq!(passing["model"], "claude-sonnet-5-5");

    // Another model proposes a note instead of a reminder on I2, and a reminder a person declined on I4, and writes a
    // number it can't back before answering.
    let mut all = Vec::new();
    for object in f.cases(set) {
        match object.as_str() {
            "I2" => {
                all.extend(turns("I2", Some("set_note")).into_iter().take(1));
                all.push(json!({ "calls": [{ "name": "give_answer", "args": { "text": "It's 45 days late.", "facts": [] } }] }));
                all.push(json!({ "calls": [{ "name": "give_answer", "args": { "text": "Noted it instead.", "facts": [] } }] }));
            }
            "I4" => all.extend(turns("I4", Some("remind"))),
            other => all.extend(turns(other, Some("remind"))),
        }
    }
    f.script(json!(all));
    let regressed = ok(e.call(&p.rosa, "run_agent_eval", &json!({ "agent": "chaser", "set": set, "endpoint": "haiku" })));
    assert_eq!(regressed["total"], 3, "{regressed}");
    assert_eq!(regressed["matched"], 1, "only I3 still matches: {regressed}");
    assert_eq!(regressed["unbacked"], 1, "the number it couldn't back: {regressed}");
    assert!(regressed["citation_rate"].as_f64().unwrap() < 1.0, "{regressed}");
    assert_eq!(regressed["dry"], true);

    // Nothing was written, and nothing went to the outbox.
    assert_eq!(f.count("SELECT count(*) FROM sepia.runs"), runs_before, "a replay made a run");
    assert_eq!(f.count("SELECT count(*) FROM sepia.outbox"), outbox_before, "a replay put something in the outbox");
    let notes = f.count("SELECT count(*) FROM objects.\"Invoice\" WHERE note IS NOT NULL AND _id IN ('I1', 'I4')");
    assert_eq!(notes, 0, "a declined or untouched invoice was written to");

    // The Evaluations: the latest run, both models compared, and each case beside what a person decided.
    let evals = ok(e.call(&p.rosa, "agent_evals", &json!({ "agent": "chaser" })));
    assert_eq!(evals["latest"]["model"], "claude-haiku-5-5", "{evals}");
    assert_eq!(evals["runs"].as_array().unwrap().len(), 2);
    let models: Vec<&str> = evals["models"].as_array().unwrap().iter().map(|m| m["model"].as_str().unwrap()).collect();
    assert_eq!(models, ["claude-haiku-5-5", "claude-sonnet-5-5"], "{evals}");
    assert_eq!(evals["may_run"], true);
    let declined = case(&evals, "Invoice/I4");
    assert_eq!(declined["matched"], false);
    assert_eq!(declined["decided"]["outcome"], "declined");
    assert_eq!(declined["proposed"], json!([{ "action": "remind", "object": "Invoice/I4" }]));
    let noted = case(&evals, "Invoice/I2");
    assert_eq!(noted["decided"]["action"], "remind");
    assert_eq!(noted["proposed"][0]["action"], "set_note");
    assert_eq!(noted["unbacked"], 1);
    assert!(noted["said"]["untrusted_text"].is_string(), "{noted}");
    // The earlier run, picked, matched every case.
    let first = ok(e.call(&p.rosa, "agent_evals", &json!({ "agent": "chaser", "run": passing["run"] })));
    assert!(first["cases"].as_array().unwrap().iter().all(|c| c["matched"] == true), "{first}");

    // The worker's command and the app both go through the same call, and each run is on the audit log.
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE tool = 'run_agent_eval' AND outcome = 'ok'"), 2);
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE tool = 'create_eval_set' AND outcome = 'ok'"), 1);
}

/// A reader cleared for less never sees a case above them, or its values, and the scores are over only the cases they
/// may read. Someone who may not see the agent sees none of it, and only whoever it works for, or may manage, makes
/// and runs sets.
#[test]
fn a_reader_cleared_for_less_sees_only_the_cases_they_may_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = decided(&f, &mut e);
    let set = ok(e.call(&p.rosa, "create_eval_set", &json!({ "agent": "chaser", "name": "Reminders" })))["set"].as_i64().unwrap();
    script_for(&f, set, |o| if o == "I4" { None } else { Some("remind") });
    ok(e.call(&p.rosa, "run_agent_eval", &json!({ "agent": "chaser", "set": set })));

    // Rosa reads every case.
    let all = ok(e.call(&p.rosa, "agent_evals", &json!({ "agent": "chaser" })));
    assert_eq!(all["sets"][0]["cases"], 3, "{all}");
    assert_eq!(all["latest"]["total"], 3);
    assert_eq!(all["cases"].as_array().unwrap().len(), 3);

    // Dana isn't cleared for all the agent is, so it isn't there for them: not its sets, runs or cases.
    for tool in ["agent_evals", "create_eval_set", "run_agent_eval"] {
        let refused = e.call(&p.dana, tool, &json!({ "agent": "chaser", "set": set, "name": "Mine" }));
        assert_eq!(refused["error"], "not_found", "{tool}: {refused}");
        assert!(!refused.to_string().contains("I3"), "{refused}");
    }

    // Once the agent is lowered to internal, they may see it, and its Evaluations count only what they may read: the
    // confidential I3 isn't listed, named or counted anywhere.
    f.client().execute("UPDATE sepia.actors SET level = 'internal' WHERE id = 'chaser'", &[]).unwrap();
    let clerk = ok(e.call(&p.dana, "agent_evals", &json!({ "agent": "chaser" })));
    let text = clerk.to_string();
    assert!(!text.contains("I3") && !text.contains("I-3") && !text.contains("70000"), "a confidential case shows: {clerk}");
    assert_eq!(clerk["sets"][0]["cases"], 2, "{clerk}");
    assert_eq!(clerk["sets"][0]["only_what_you_may_read"], true);
    // Its name is Rosa's words, and she may read more than they may.
    assert_eq!(clerk["sets"][0]["name"], json!({ "withheld": true }), "{clerk}");
    assert!(!text.contains("Reminders"), "{clerk}");
    assert_eq!(clerk["latest"]["total"], 2, "{clerk}");
    assert_eq!(clerk["latest"]["matched"], 2);
    assert_eq!(clerk["cases"].as_array().unwrap().len(), 2);
    assert_eq!(clerk["may_run"], false, "they don't run it: {clerk}");
    // What the agent said was at confidential, above them, so it's withheld, as the decider's note would be.
    assert_eq!(case(&clerk, "Invoice/I2")["said"], json!({ "withheld": true }), "{clerk}");
    // Rosa still sees all three.
    assert_eq!(ok(e.call(&p.rosa, "agent_evals", &json!({ "agent": "chaser" })))["latest"]["total"], 3);

    // They can't make or run a set for an agent that isn't hers.
    assert_eq!(e.call(&p.dana, "create_eval_set", &json!({ "agent": "chaser", "name": "Mine" }))["error"], "not_yours");
    assert_eq!(e.call(&p.dana, "run_agent_eval", &json!({ "agent": "chaser", "set": set }))["error"], "not_yours");

    // Run now, at internal, the agent's model is never given I3: it's skipped and not counted.
    let at_internal: Vec<Value> = f.cases(set).iter().filter(|o| *o != "I3").flat_map(|o| turns(o, if o == "I4" { None } else { Some("remind") })).collect();
    f.script(json!(at_internal));
    let lowered = ok(e.call(&p.rosa, "run_agent_eval", &json!({ "agent": "chaser", "set": set })));
    assert_eq!(lowered["total"], 2, "{lowered}");
    assert_eq!(lowered["skipped"], 1, "{lowered}");
    assert_eq!(lowered["up_to"], "internal");
    let last_run_sessions = f.count(&format!("SELECT count(*) FROM sepia.agent_eval_results WHERE run_id = {}", lowered["run"]));
    assert_eq!(last_run_sessions, 2);
    let i3_sent_after = f.count(&format!(
        "SELECT count(*) FROM sepia.session_turns t JOIN sepia.agent_eval_results r ON r.session_id = t.session_id WHERE r.run_id = {} AND t.question LIKE '%I3%'",
        lowered["run"]
    ));
    assert_eq!(i3_sent_after, 0, "I3 went to a model cleared for internal");
}
