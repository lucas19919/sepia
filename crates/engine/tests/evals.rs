//! Evals of a model endpoint: how cases are graded, that a run recorded at confidential is invisible to an internal
//! reader, and that an agent can't switch to a fine-tuned endpoint that hasn't passed.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, agents, evals};
use sepia_gateway::NewEndpoint;
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Supplier" (_id, _source, _level, _first_sync, _last_change, name, account_number, preferred, active, credit_rating) VALUES
    ('erp:1492', 'erp', 1, 1, 1, 'Bike Parts Co', 'BIKEPA0001', true, true, 1);
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    model: FakeModel,
}

impl Fixture {
    fn new() -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/adventureworks");
        let compiled = compile_full(&read_dir(&dir).unwrap()).unwrap_or_else(|o| panic!("AdventureWorks doesn't compile: {:#?}", o.errors));
        let (name, dsn) = store::seeded("evals", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn, model: FakeModel::start() };
        let url = f.model.url();
        let base = NewEndpoint {
            name: "base",
            url: &url,
            model: "base-model",
            runs: "inside",
            highest_level: "confidential",
            compartments: &f.compiled.ontology.compartments,
            key_env: None,
            dimensions: None,
            closest_distance: Some(1.5),
        };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &base).unwrap();
        let tuned = NewEndpoint { name: "tuned", model: "tuned-7b", ..base };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &tuned).unwrap();
        sepia_gateway::set_trained_clearance(
            &mut f.client(),
            &f.compiled.ontology.levels,
            &f.compiled.ontology.compartments,
            "tuned",
            Some("confidential"),
            &[],
        )
        .unwrap();
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let comps: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &comps, None).unwrap();
        e.authenticate(&token).unwrap()
    }

    fn script(&self, turns: Value) {
        let mut s = TcpStream::connect(("127.0.0.1", self.model.port)).unwrap();
        let payload = turns.to_string();
        write!(
            s,
            "POST /_script HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        )
        .unwrap();
        let mut raw = String::new();
        let _ = s.read_to_string(&mut raw);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

#[test]
fn eval_harness_grades_models_enforces_clearance_and_gates_agent_promotion() {
    let f = Fixture::new();
    let mut e = f.engine();
    let all_comps: Vec<&str> = f.compiled.ontology.compartments.iter().map(String::as_str).collect();
    let lead = f.actor(&mut e, "marta", "confidential", &all_comps);
    let buyer = f.actor(&mut e, "ben", "internal", &["procurement"]);

    // Find a type in AdventureWorks that has at least one declared `tests` question.
    let (test_type, _) = f
        .compiled
        .ontology
        .object_types
        .iter()
        .find(|(_, t)| !t.tests.is_empty())
        .expect("AdventureWorks must have at least one type with declared tests");
    let test_type = test_type.clone();

    // Create an agent on the untuned `base` endpoint first.
    let created = agents::create(
        &mut e,
        &lead,
        &json!({
            "id": "buyer_bot",
            "task": "Watch suppliers and parts.",
            "level": "confidential",
            "compartments": all_comps,
            "trigger": { "goal": true, "every_minutes": 60 },
            "endpoint": "base"
        }),
    );
    assert!(created.get("error").is_none(), "agent create failed: {created}");

    // An agent can't switch to the tuned endpoint before any eval.
    let blocked = agents::update(&mut e, &lead, "buyer_bot", &json!({ "endpoint": "tuned" }));
    assert_eq!(blocked["error"], "eval_required", "expected eval_required before eval passes: {blocked}");

    // An eval fails when the model answers without calling a tool.
    f.script(json!([{ "content": "Everything looks fine." }]));
    let failed_eval = evals::run_suite(&mut e, &lead, &json!({ "endpoint": "tuned", "type": test_type, "limit": 1 }));
    assert!(failed_eval.get("error").is_none(), "eval should run: {failed_eval}");
    assert_eq!(failed_eval["ok"], false);
    assert_eq!(failed_eval["passed"], 0);
    assert_eq!(failed_eval["total"], 1);

    // Still blocked after a failing eval.
    let still_blocked = agents::update(&mut e, &lead, "buyer_bot", &json!({ "endpoint": "tuned" }));
    assert_eq!(still_blocked["error"], "eval_required");

    // One passes when the model calls `orient` on the expected type and its answer is grounded.
    f.script(json!([
        { "calls": [{ "name": "orient", "args": { "type": test_type } }] },
        { "calls": [{ "name": "give_answer", "args": { "text": "Checked the live records and found no overdue items.", "facts": [] } }] }
    ]));
    let passed_eval = evals::run_suite(&mut e, &lead, &json!({ "endpoint": "tuned", "type": test_type, "limit": 1 }));
    assert!(passed_eval.get("error").is_none(), "passing eval failed: {passed_eval}");
    assert_eq!(passed_eval["ok"], true, "expected passing eval: {passed_eval}");
    assert_eq!(passed_eval["passed"], 1);
    assert_eq!(passed_eval["pass_rate"], 1.0);

    // A confidential eval is hidden from the internal buyer and shown to the lead.
    let buyer_evals = e.call(&buyer, "eval_results", &json!({ "endpoint": "tuned" }));
    assert_eq!(buyer_evals["total"], 0, "internal actor must not see confidential eval run: {buyer_evals}");
    let lead_evals = e.call(&lead, "eval_results", &json!({ "endpoint": "tuned" }));
    assert_eq!(lead_evals["total"], 2);

    // Now the agent may switch, and shows its eval.
    let promoted = agents::update(&mut e, &lead, "buyer_bot", &json!({ "endpoint": "tuned" }));
    assert!(promoted.get("error").is_none(), "promotion should succeed after passing eval: {promoted}");
    let agent_view = agents::read(&mut e, &lead, "buyer_bot");
    assert_eq!(agent_view["endpoint"], "tuned");
    assert_eq!(agent_view["eval"]["ok"], true);
    assert_eq!(agent_view["eval"]["passed"], 1);
}
