//! Fine-Tune Studio Phase 2 guard & lifecycle tests:
//! - Runner ceiling guard: a confidential dataset is refused (`runner_ceiling_exceeded`) before
//!   reaching an internal-only runner, and the runner receives 0 requests.
//! - End-to-end lifecycle with local `FakeRunner` + `FakeModel`:
//!   Freeze dataset -> Start training job -> Sync job (serves adapter & stamps `trained_level`)
//!   -> Promotion refused (`eval_required`) -> Run eval -> Promote -> Rollback.
//! - Clearance-tiered routing (`resolve_endpoint` + `sepia.job_tiers`):
//!   Bind an `internal` adapter and a `confidential` adapter alongside an untuned `public` base
//!   model on `copilot`: confidential actor gets confidential adapter, internal actor gets
//!   internal adapter, and public actor falls back to the untuned base model.
//! - Full audit trail in `sepia.audit`.

use crate::fake_model::FakeModel;
use crate::fake_runner::FakeRunner;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, evals, reason, studio};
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
        let (name, dsn) = store::seeded("studio", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn, model: FakeModel::start() };
        let url = f.model.url();
        let base = NewEndpoint {
            name: "base",
            url: &url,
            model: "base-untuned",
            runs: "inside",
            highest_level: "confidential",
            compartments: &f.compiled.ontology.compartments,
            key_env: None,
            dimensions: None,
            closest_distance: Some(1.5),
        };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &base).unwrap();
        sepia_gateway::assign(&mut f.client(), "copilot", "base").unwrap();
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
        let ep = sepia_gateway::load(&mut e.client, &self.compiled.ontology.levels, "base").unwrap().unwrap();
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
        assert_eq!(out["state"], "answered", "copilot session failed: {out}");
        out["session"].as_i64().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

#[test]
fn studio_enforces_runner_ceiling_gates_promotion_and_routes_tiered_adapters() {
    let f = Fixture::new();
    let mut e = f.engine();
    let all_comps: Vec<&str> = f.compiled.ontology.compartments.iter().map(String::as_str).collect();
    let top_level = f.compiled.ontology.levels.last().unwrap().clone();
    let lead = f.actor(&mut e, "marta", &top_level, &all_comps);
    let buyer = f.actor(&mut e, "ben", "internal", &["procurement"]);
    let guest = f.actor(&mut e, "pat", "public", &[]);

    let runner = FakeRunner::start(f.model.url());
    let low_runner = FakeRunner::start(f.model.url());

    // 1. Register an internal-only runner and a confidential full-compartment runner.
    let r_low = studio::manage_runner(
        &mut e,
        &lead,
        &json!({
            "name": "low-gpu",
            "url": low_runner.url(),
            "runs": "inside",
            "highest_level": "internal",
            "compartments": ["procurement"]
        }),
    );
    assert_eq!(r_low["ok"], true, "register low runner failed: {r_low}");

    let r_high = studio::manage_runner(
        &mut e,
        &lead,
        &json!({
            "name": "eu-gpu",
            "url": runner.url(),
            "runs": "inside",
            "highest_level": top_level,
            "compartments": all_comps
        }),
    );
    assert_eq!(r_high["ok"], true, "register high runner failed: {r_high}");

    // Non-manager cannot register a runner.
    let refused_mgr = studio::manage_runner(
        &mut e,
        &buyer,
        &json!({ "name": "rogue", "url": runner.url(), "runs": "inside", "highest_level": "internal" }),
    );
    assert_eq!(refused_mgr["error"], "not_a_manager");

    // 2. Create two rated copilot sessions: one at `internal` (buyer) and one at `confidential` (lead).
    f.script(json!([
        { "calls": [{ "name": "orient", "args": { "type": "Supplier" } }] },
        { "calls": [{ "name": "give_answer", "args": { "text": "Bike Parts Co is preferred.", "facts": [] } }] }
    ]));
    let s_int = f.run_copilot(&mut e, "ben", "Who is preferred?");
    assert!(e.call(&buyer, "rate_answer", &json!({ "session": s_int, "rating": "right" })).get("error").is_none());

    f.script(json!([
        { "calls": [{ "name": "orient", "args": { "type": "Supplier" } }] },
        { "calls": [{ "name": "give_answer", "args": { "text": "Confidential supplier summary.", "facts": [] } }] }
    ]));
    let s_conf = f.run_copilot(&mut e, "marta", "Supplier confidential status?");
    assert!(e.call(&lead, "rate_answer", &json!({ "session": s_conf, "rating": "right" })).get("error").is_none());

    // 3. Freeze an `internal` dataset AND a `confidential` dataset.
    let ds_int = studio::freeze_dataset(
        &mut e,
        &buyer,
        &json!({ "name": "internal-sft", "job": "copilot", "format": "sft" }),
    );
    assert_eq!(ds_int["ok"], true, "freeze internal dataset failed: {ds_int}");
    assert_eq!(ds_int["dataset"]["trained_level"], "internal");
    let ds_int_id = ds_int["dataset"]["id"].as_i64().unwrap();

    let ds_conf = studio::freeze_dataset(
        &mut e,
        &lead,
        &json!({ "name": "conf-sft", "job": "copilot", "format": "sft" }),
    );
    assert_eq!(ds_conf["ok"], true, "freeze conf dataset failed: {ds_conf}");
    assert_eq!(ds_conf["dataset"]["trained_level"], top_level);
    let ds_conf_id = ds_conf["dataset"]["id"].as_i64().unwrap();

    // 4. Runner ceiling guard: sending `ds_conf` to `low-gpu` MUST be refused and 0 HTTP calls made!
    let blocked_runner = studio::start_job(
        &mut e,
        &lead,
        &json!({ "dataset_id": ds_conf_id, "runner": "low-gpu", "base_model": "qwen2.5-7b", "method": "lora" }),
    );
    assert_eq!(blocked_runner["error"], "runner_ceiling_exceeded", "expected runner ceiling refusal: {blocked_runner}");
    assert_eq!(low_runner.job_count(), 0, "low-clearance runner must never receive confidential dataset!");

    // A dataset an erasure emptied is refused before anything is sent.
    let emptied: i64 = e
        .client
        .query_one(
            "INSERT INTO sepia.ft_datasets (name, job, format, model_version, exported_by, examples, sha256, jsonl)
             SELECT name, job, format, model_version, exported_by, 0, sha256, '' FROM sepia.ft_datasets WHERE id = $1 RETURNING id",
            &[&ds_int_id],
        )
        .unwrap()
        .get(0);
    let blocked = studio::start_job(&mut e, &lead, &json!({ "dataset_id": emptied, "runner": "eu-gpu", "base_model": "qwen2.5-7b", "method": "lora" }));
    assert_eq!(blocked["error"], "erased", "{blocked}");
    assert_eq!(runner.job_count(), 0);

    // 5. Train & sync BOTH models on `eu-gpu`.
    let job_int = studio::start_job(
        &mut e,
        &lead,
        &json!({ "dataset_id": ds_int_id, "runner": "eu-gpu", "base_model": "qwen2.5-7b", "method": "lora" }),
    );
    assert_eq!(job_int["ok"], true, "start internal job failed: {job_int}");
    let synced_int = studio::sync_job(&mut e, &lead, job_int["job"]["id"].as_i64().unwrap());
    assert_eq!(synced_int["ok"], true, "sync internal job failed: {synced_int}");
    let model_int_id = synced_int["model"]["id"].as_i64().unwrap();
    let ep_int = synced_int["model"]["endpoint_name"].as_str().unwrap().to_string();

    let job_conf = studio::start_job(
        &mut e,
        &lead,
        &json!({ "dataset_id": ds_conf_id, "runner": "eu-gpu", "base_model": "qwen2.5-7b", "method": "lora" }),
    );
    assert_eq!(job_conf["ok"], true, "start conf job failed: {job_conf}");
    let synced_conf = studio::sync_job(&mut e, &lead, job_conf["job"]["id"].as_i64().unwrap());
    assert_eq!(synced_conf["ok"], true, "sync conf job failed: {synced_conf}");
    let model_conf_id = synced_conf["model"]["id"].as_i64().unwrap();
    let ep_conf = synced_conf["model"]["endpoint_name"].as_str().unwrap().to_string();
    assert_eq!(runner.job_count(), 2);

    // 6. Promotion gate: promoting `model_conf_id` BEFORE passing eval is refused with `eval_required`!
    let blocked_promote = studio::promote_model(&mut e, &lead, model_conf_id, &json!({ "job": "copilot", "tiered": true }));
    assert_eq!(blocked_promote["error"], "eval_required", "expected eval_required: {blocked_promote}");

    // 7. Run passing evals on BOTH served endpoints against a live ontology test type.
    let (test_type, _) = f
        .compiled
        .ontology
        .object_types
        .iter()
        .find(|(_, t)| !t.tests.is_empty())
        .unwrap();
    let test_type = test_type.clone();

    for ep in [&ep_int, &ep_conf] {
        f.script(json!([
            { "calls": [{ "name": "orient", "args": { "type": test_type } }] },
            { "calls": [{ "name": "give_answer", "args": { "text": "Checked live records.", "facts": [] } }] }
        ]));
        let ev = evals::run_suite(&mut e, &lead, &json!({ "endpoint": ep, "type": test_type, "limit": 1 }));
        assert_eq!(ev["ok"], true, "eval should pass for {ep}: {ev}");
    }

    // 8. Promote BOTH adapters into clearance-tiered routing on `copilot`!
    let prom_int = studio::promote_model(&mut e, &lead, model_int_id, &json!({ "job": "copilot", "tiered": true }));
    assert_eq!(prom_int["ok"], true, "promote internal adapter failed: {prom_int}");
    let prom_conf = studio::promote_model(&mut e, &lead, model_conf_id, &json!({ "job": "copilot", "tiered": true }));
    assert_eq!(prom_conf["ok"], true, "promote conf adapter failed: {prom_conf}");

    // 9. Clearance-tiered routing verification:
    //    - `lead` (restricted + all comps) -> gets `ep_conf` (confidential adapter)
    //    - `buyer` (internal + procurement) -> gets `ep_int` (internal adapter)
    //    - `guest` (public, no comps) -> falls back to untuned `base`!
    let resolved_lead = studio::resolve_endpoint(&mut e, &lead, "copilot").unwrap().unwrap();
    assert_eq!(resolved_lead.name, ep_conf, "lead should route to confidential adapter");

    let resolved_buyer = studio::resolve_endpoint(&mut e, &buyer, "copilot").unwrap().unwrap();
    assert_eq!(resolved_buyer.name, ep_int, "buyer should route to internal adapter");

    let resolved_guest = studio::resolve_endpoint(&mut e, &guest, "copilot").unwrap().unwrap();
    assert_eq!(resolved_guest.name, "base", "public guest must fall back to untuned base model");

    // A reader sees only the tiers they're cleared for, and is told of no other. Opening Studio is on the record.
    let names = |seen: &Value| seen["tiers"].to_string();
    let (hers, his) = (studio::overview(&mut e, &lead), studio::overview(&mut e, &buyer));
    assert!(names(&hers).contains(&ep_conf) && names(&hers).contains(&ep_int), "{hers}");
    assert!(names(&his).contains(&ep_int) && !his.to_string().contains(&ep_conf), "buyer saw the confidential tier: {his}");
    let opened: i64 = e.client.query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'studio' AND actor_id IN ('ben', 'marta')", &[]).unwrap().get(0);
    assert_eq!(opened, 2);

    // 10. Rollback removes `ep_conf` from tiered routing -> `lead` now drops cleanly down to `ep_int`!
    let rolled = studio::rollback_model(&mut e, &lead, model_conf_id, &json!({ "job": "copilot" }));
    assert_eq!(rolled["ok"], true, "rollback failed: {rolled}");
    let after_rb = studio::resolve_endpoint(&mut e, &lead, "copilot").unwrap().unwrap();
    assert_eq!(after_rb.name, ep_int, "after rolling back conf adapter, lead should fall back to internal adapter");

    // 11. Clearance filtering on overview: `buyer` must not see restricted datasets/models!
    let buyer_overview = studio::overview(&mut e, &buyer);
    assert!(
        buyer_overview["datasets"].as_array().unwrap().iter().all(|d| d["trained_level"] != top_level),
        "buyer overview leaked top-level dataset: {buyer_overview}"
    );
    assert!(
        buyer_overview["models"].as_array().unwrap().iter().all(|m| m["trained_level"] != top_level),
        "buyer overview leaked top-level model: {buyer_overview}"
    );

    // 12. Audit log recorded runner, freeze, job, promote, and rollback events.
    let audit_count: i64 = e
        .client
        .query_one(
            "SELECT count(*) FROM sepia.audit WHERE tool IN ('add_ft_runner','freeze_dataset','start_ft_job','promote_ft_model','rollback_ft_model')",
            &[],
        )
        .unwrap()
        .get(0);
    assert!(audit_count >= 7, "expected full studio audit trail, got {audit_count}");
}
