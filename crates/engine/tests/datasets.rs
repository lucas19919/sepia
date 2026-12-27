//! Fine-Tune Studio Phase 1 tests:
//! - Guarded dataset export enforces caller clearance, excludes sessions above the caller's level
//!   or compartment, and refuses explicit requests above caller clearance (`clearance_exceeded`).
//! - Live record raise (`still_readable`): raising a record's `_level` after a session read it
//!   immediately excludes that session from future dataset exports.
//! - Sensitive values (`email`, `iban`, profiler-marked fields) are scrubbed to `[REDACTED]` before
//!   writing JSONL.
//! - Growing toolset reconstruction (`turn_tools`): Turn 0 has only core tools; after `orient`
//!   discovers a type, Turn 1 gains `find_<Type>` and `measure_<Type>`.
//! - Positive/negative signal routing: `right`-rated and pinned-widget sessions enter SFT;
//!   `wrong`-rated sessions are excluded from SFT and exported with their critique in DPO mode.
//! - Deterministic SHA-256 manifest, computed `(trained_level, trained_compartments)`, bundle
//!   writing, and `export_dataset` audit log entry.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, dashboards, datasets, reason};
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
    ('erp:1492', 'erp', 1, 1, 1, 'Bike Parts Co', 'BIKEPA0001', true, true, 1),
    ('erp:2001', 'erp', 1, 1, 1, 'Summit Metals', 'SUMMIT0001', true, true, 2);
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
        let (name, dsn) = store::seeded("datasets", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn, model: FakeModel::start() };
        let url = f.model.url();
        let ep = NewEndpoint {
            name: "local",
            url: &url,
            model: "local-8b",
            runs: "inside",
            highest_level: "confidential",
            compartments: &f.compiled.ontology.compartments,
            key_env: None,
            dimensions: None,
            closest_distance: Some(1.5),
        };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &ep).unwrap();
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

    fn run_copilot(&self, e: &mut Engine<'_>, actor_id: &str, question: &str) -> i64 {
        let ep = sepia_gateway::load(&mut e.client, &self.compiled.ontology.levels, "local").unwrap().unwrap();
        let out = reason::run(
            e,
            reason::Job {
                kind: "copilot",
                actor_id,
                endpoint: ep,
                prompt: "Answer using Sepia tools.".to_string(),
                question: question.to_string(),
                flag: None,
                work: None,
                most_steps: 5,
                follows: None,
                preview: false,
                clearance: None,
                about: None,
            },
        );
        assert_eq!(out["state"], "answered", "session didn't finish cleanly: {out}");
        out["session"].as_i64().expect("session id")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

#[test]
fn dataset_export_enforces_clearance_scrubs_sensitive_reconstructs_tools_and_supports_dpo() {
    let f = Fixture::new();
    let mut e = f.engine();
    let all_comps: Vec<&str> = f.compiled.ontology.compartments.iter().map(String::as_str).collect();
    let top_level = f.compiled.ontology.levels.last().unwrap().clone();
    let lead = f.actor(&mut e, "marta", &top_level, &all_comps);
    let clerk = f.actor(&mut e, "ben", "internal", &["procurement"]);

    // 1. Clerk session (internal): calls `orient` on Supplier, reads erp:1492, answers -> rated `right`.
    f.script(json!([
        { "calls": [{ "name": "orient", "args": { "type": "Supplier" } }] },
        { "calls": [{ "name": "read", "args": { "object": "Supplier/erp:1492" } }] },
        { "calls": [{ "name": "give_answer", "args": { "text": "Bike Parts Co is active and preferred.", "facts": [] } }] }
    ]));
    let clerk_ok_session = f.run_copilot(&mut e, "ben", "Is Bike Parts Co active?");
    let rated = e.call(&clerk, "rate_answer", &json!({ "session": clerk_ok_session, "rating": "right" }));
    assert!(rated.get("error").is_none(), "rate_answer failed: {rated}");

    // 2. Lead session (confidential, because endpoint cap is confidential): pinned as a widget (no explicit rating).
    f.script(json!([
        { "calls": [{ "name": "orient", "args": { "type": "Supplier" } }] },
        { "calls": [{ "name": "give_answer", "args": { "text": "Two suppliers are active.", "facts": [] } }] }
    ]));
    let lead_pinned_session = f.run_copilot(&mut e, "marta", "How many active suppliers?");
    let pinned = dashboards::pin(
        &mut e,
        &lead,
        &json!({
            "kind": "records",
            "title": "Active suppliers",
            "session_id": lead_pinned_session,
            "source": { "tool": "query", "args": { "type": "Supplier" } }
        }),
    );
    assert!(pinned.get("error").is_none(), "pin widget failed: {pinned}");

    // 3. Clerk session rated `wrong` with a note -> must be excluded from SFT and exported in DPO.
    f.script(json!([
        { "calls": [{ "name": "give_answer", "args": { "text": "No suppliers exist.", "facts": [] } }] }
    ]));
    let clerk_wrong_session = f.run_copilot(&mut e, "ben", "List preferred suppliers");
    let rated_wrong = e.call(
        &clerk,
        "rate_answer",
        &json!({ "session": clerk_wrong_session, "rating": "wrong", "note": "Missed Bike Parts Co." }),
    );
    assert!(rated_wrong.get("error").is_none());

    // Inject a sensitive field into a tool message on `clerk_ok_session` to prove redaction works on nested tool JSON.
    e.client
        .execute(
            "INSERT INTO sepia.session_steps (session_id, n, message)
             VALUES ($1, 99, $2)",
            &[
                &clerk_ok_session,
                &json!({
                    "role": "tool",
                    "tool_call_id": "c_sens",
                    "content": "{\"email\":\"ceo@bikeparts.example\",\"iban\":\"DE89370400440532013000\",\"name\":\"Bike Parts Co\"}"
                }),
            ],
        )
        .unwrap();

    // A. Clerk requesting confidential export is refused.
    let refused = datasets::export(&mut e, &clerk, &json!({ "level": "confidential" }));
    assert_eq!(refused["error"], "clearance_exceeded");

    // B. Clerk exporting SFT sees ONLY their own `internal` right-rated session, NOT lead's confidential session
    //    and NOT their own wrong-rated session.
    let clerk_sft = datasets::export(&mut e, &clerk, &json!({ "job": "copilot", "format": "sft" }));
    assert_eq!(clerk_sft["ok"], true, "clerk sft failed: {clerk_sft}");
    assert_eq!(clerk_sft["manifest"]["examples"], 1);
    assert_eq!(clerk_sft["manifest"]["trained_level"], "internal");
    assert_eq!(clerk_sft["manifest"]["excluded_by_clearance"], 0, "how many private sessions others have isn't said: {clerk_sft}");
    assert!(clerk_sft["manifest"]["redacted_values"].as_u64().unwrap() >= 2);

    // Check JSONL line: sensitive values redacted, growing toolset reconstructed per assistant turn!
    let line_str = clerk_sft["lines"][0].as_str().unwrap();
    assert!(!line_str.contains("ceo@bikeparts.example"), "email leaked into JSONL!");
    assert!(!line_str.contains("DE89370400440532013000"), "iban leaked into JSONL!");
    assert!(line_str.contains("[REDACTED]"));

    let parsed: Value = serde_json::from_str(line_str).unwrap();
    let turn_tools = parsed["turn_tools"].as_array().expect("turn_tools array");
    assert!(turn_tools.len() >= 2, "expected multiple assistant turns: {turn_tools:?}");
    assert_eq!(turn_tools[0]["known_types"], json!([]), "turn 0 should have no discovered types yet");
    assert!(
        turn_tools[1]["known_types"].as_array().unwrap().iter().any(|t| t == "Supplier"),
        "turn 1 should know Supplier after orient: {turn_tools:?}"
    );
    assert!(
        turn_tools[1]["tools"].as_array().unwrap().iter().any(|t| t["function"]["name"] == "find_Supplier"),
        "turn 1 tools should include find_Supplier"
    );

    // C. Manager exporting SFT gets BOTH clerk's right-rated session and lead's pinned-widget session,
    //    with `trained_level` raised to `confidential` and deterministic SHA-256 across repeated exports.
    let lead_sft_1 = datasets::export(&mut e, &lead, &json!({ "job": "copilot", "format": "sft" }));
    let lead_sft_2 = datasets::export(&mut e, &lead, &json!({ "job": "copilot", "format": "sft" }));
    assert_eq!(lead_sft_1["manifest"]["examples"], 2, "expected both right + pinned sessions: {lead_sft_1}");
    assert_eq!(lead_sft_1["manifest"]["trained_level"], "confidential");
    assert_eq!(lead_sft_1["manifest"]["sha256"], lead_sft_2["manifest"]["sha256"]);

    // D. DPO export for clerk produces a preference pair from the wrong-rated session + critique + chosen trace.
    let clerk_dpo = datasets::export(&mut e, &clerk, &json!({ "job": "copilot", "format": "dpo" }));
    assert_eq!(clerk_dpo["ok"], true);
    assert_eq!(clerk_dpo["manifest"]["examples"], 1, "expected 1 DPO pair: {clerk_dpo}");
    let dpo_line: Value = serde_json::from_str(clerk_dpo["lines"][0].as_str().unwrap()).unwrap();
    assert_eq!(dpo_line["critique"], json!(["Missed Bike Parts Co."]));
    assert!(dpo_line["chosen"].is_array(), "expected paired chosen trace from clerk's right session");
    assert!(dpo_line["rejected"].is_array());

    // E. Live record clearance raise (`still_readable`): raise Supplier erp:1492 above internal (to level 2).
    //    `clerk_ok_session` read erp:1492 at level 1, so it MUST now be excluded from export!
    e.client
        .execute(r#"UPDATE objects."Supplier" SET _level = 2 WHERE _id = 'erp:1492'"#, &[])
        .unwrap();
    let after_raise = datasets::export(&mut e, &clerk, &json!({ "job": "copilot", "format": "sft" }));
    assert_eq!(after_raise["manifest"]["examples"], 0, "raised record session must be excluded: {after_raise}");
    assert!(after_raise["manifest"]["excluded_by_clearance"].as_u64().unwrap() >= 1, "{after_raise}");

    // F. Bundle write produces valid train.jsonl + manifest.json and logs `export_dataset` in sepia.audit.
    let tmp_dir = std::env::temp_dir().join(format!("sepia_dataset_test_{}", f.name));
    let (data_path, manifest_path) = datasets::write_bundle(&tmp_dir, &lead_sft_1).unwrap();
    assert!(Path::new(&data_path).is_file());
    assert!(Path::new(&manifest_path).is_file());
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let audited: i64 = e
        .client
        .query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'export_dataset'", &[])
        .unwrap()
        .get(0);
    assert!(audited >= 3, "expected export_dataset audit entries, got {audited}");
}
