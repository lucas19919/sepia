//! Fine-Tune Studio Phase 0A guard tests:
//! - `trained_level` and `trained_compartments` on an endpoint refuse any actor below that clearance
//!   BEFORE creating a session or sending a request to the model endpoint.
//! - Copilot answer feedback (`rate_answer` / `session_feedback`) is scoped to the session owner,
//!   stored at the writer's clearance, and never leaks to lower-clearance readers.
//! - Pinning a chart from a copilot answer records `widgets.session_id`.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::reason::{self, Job};
use sepia_engine::{Actor, Engine, actors, dashboards};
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
        let (name, dsn) = store::seeded("feedback", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn, model: FakeModel::start() };
        let url = f.model.url();
        let endpoint = NewEndpoint {
            name: "tuned",
            url: &url,
            model: "tuned-7b",
            runs: "inside",
            highest_level: "confidential",
            compartments: &f.compiled.ontology.compartments,
            key_env: None,
            dimensions: None,
            closest_distance: Some(1.5),
        };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &endpoint).unwrap();
        sepia_gateway::set_trained_clearance(
            &mut f.client(),
            &f.compiled.ontology.levels,
            &f.compiled.ontology.compartments,
            "tuned",
            Some("confidential"),
            &["procurement".to_string()],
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

    fn http(&self, method: &str, path: &str, body: Option<&Value>) -> Value {
        let mut s = TcpStream::connect(("127.0.0.1", self.model.port)).unwrap();
        let payload = body.map(|b| b.to_string()).unwrap_or_default();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        )
        .unwrap();
        let mut raw = String::new();
        s.read_to_string(&mut raw).unwrap();
        let (_, json_body) = raw.split_once("\r\n\r\n").unwrap_or(("", "{}"));
        serde_json::from_str(json_body).unwrap_or(json!({}))
    }

    fn script(&self, turns: Value) {
        self.http("POST", "/_script", Some(&turns));
    }

    fn requests(&self) -> Vec<Value> {
        let res = self.http("GET", "/_requests", None);
        res.get("chat").and_then(Value::as_array).cloned().unwrap_or_default()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

#[test]
fn trained_level_blocks_under_cleared_actors_and_feedback_stays_guarded() {
    let f = Fixture::new();
    let mut e = f.engine();
    let all_comps: Vec<&str> = f.compiled.ontology.compartments.iter().map(String::as_str).collect();
    let lead = f.actor(&mut e, "marta", "confidential", &all_comps);
    let buyer = f.actor(&mut e, "ben", "internal", &["procurement"]);
    let _no_comp = f.actor(&mut e, "carla", "confidential", &[]);

    let endpoint = sepia_gateway::load(&mut f.client(), &f.compiled.ontology.levels, "tuned").unwrap().unwrap();
    assert_eq!(endpoint.trained_level, Some(2));
    assert_eq!(endpoint.trained_compartments, vec!["procurement".to_string()]);

    let job_for = |actor_id: &'static str| Job {
        kind: "copilot",
        actor_id,
        endpoint: endpoint.clone(),
        prompt: "Answer concisely.".to_string(),
        question: "How many suppliers exist?".to_string(),
        flag: None,
        work: None,
        most_steps: 4,
        follows: None,
        preview: false,
        clearance: None,
        about: None,
    };

    // 1. Internal actor (level 1 < trained_level 2) is refused BEFORE calling FakeModel!
    let refused_level = reason::run(&mut e, job_for("ben"));
    assert_eq!(refused_level["error"], "trained_above_clearance", "expected refusal for lower level: {refused_level}");
    assert_eq!(f.requests().len(), 0, "FakeModel must never receive a request from an under-cleared actor");

    // 2. Confidential actor missing trained compartment `procurement` is also refused BEFORE calling FakeModel!
    let refused_comp = reason::run(&mut e, job_for("carla"));
    assert_eq!(refused_comp["error"], "trained_above_clearance", "expected refusal for missing compartment: {refused_comp}");
    assert_eq!(f.requests().len(), 0);

    // 3. Cleared actor (`marta`, confidential + procurement) succeeds!
    f.script(json!([{ "content": "There are no overdue issues right now." }]));
    let ok = reason::run(&mut e, job_for("marta"));
    assert!(ok.get("error").is_none(), "cleared actor should succeed: {ok}");
    let session_id = ok["session"].as_i64().unwrap();
    assert!(!f.requests().is_empty(), "cleared actor should reach the model endpoint");

    // 4. Owner rates the answer; another actor cannot rate or view it.
    let rated = e.call(
        &lead,
        "rate_answer",
        &json!({ "session": session_id, "turn": 1, "rating": "wrong", "note": "Missed credit-watch supplier." }),
    );
    assert!(rated.get("error").is_none(), "owner rating failed: {rated}");
    assert_eq!(rated["rating"], "wrong");

    let other_rate = e.call(&buyer, "rate_answer", &json!({ "session": session_id, "turn": 1, "rating": "right" }));
    assert_eq!(other_rate["error"], "not_found");

    // Lower-clearance reader sees 0 feedback rows; owner sees their 1 feedback row.
    let buyer_fb = e.call(&buyer, "session_feedback", &json!({ "session": session_id }));
    assert_eq!(buyer_fb["total"], 0);
    let lead_fb = e.call(&lead, "session_feedback", &json!({ "session": session_id }));
    assert_eq!(lead_fb["total"], 1);
    assert_eq!(lead_fb["feedback"][0]["note"], "Missed credit-watch supplier.");

    // 5. Pinning a widget with `session_id` records provenance on sepia.widgets.
    let pinned = dashboards::pin(
        &mut e,
        &lead,
        &json!({
            "dashboard": "home",
            "title": "Suppliers",
            "kind": "table",
            "source": { "tool": "query", "args": { "type": "Supplier" } },
            "session_id": session_id
        }),
    );
    assert!(pinned.get("error").is_none(), "pin failed: {pinned}");
    let wid = pinned["pinned"].as_i64().unwrap();
    let stored_sid: Option<i64> = f.client().query_one("SELECT session_id FROM sepia.widgets WHERE id = $1", &[&wid]).unwrap().get(0);
    assert_eq!(stored_sid, Some(session_id));
}
