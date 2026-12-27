//! In-engine eval harness (Fine-Tune Studio):
//! Runs a model endpoint against the live ontology's declared `tests` questions at the caller's
//! clearance (capped at the endpoint's ceiling), grades each case on completion, grounding, and
//! expected ontology tool usage, stores the results in `sepia.eval_runs` / `sepia.eval_cases`,
//! and provides the promotion gate that blocks switching an agent onto an unevaluated or failing
//! fine-tuned endpoint.
//!
//! Agent evals are in `agents`: an agent replayed on cases people already decided, in a dry run, and scored.

pub(crate) mod agents;

use crate::tools::Tool;
use crate::actors::Actor;
use crate::engine::Engine;
use crate::reason::{self, Job};
use sepia_ontology::check::Need;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const DEFAULT_MIN_PASS_RATE: f64 = 0.8;
const DEFAULT_LIMIT: usize = 20;
const MOST_CASES: usize = 50;

fn refused(code: &str, message: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into() })
}

/// Checks whether the tool calls recorded in a session touched at least one expected ontology type
/// or member from `uses` (or made at least one read tool call when `uses` is empty).
fn used_expected_parts(engine: &mut Engine<'_>, session_id: i64, owner_type: &str, uses: &[String]) -> bool {
    let Ok(rows) = engine.client.query(
        "SELECT tool, args FROM sepia.session_steps WHERE session_id = $1 AND tool IS NOT NULL ORDER BY n",
        &[&session_id],
    ) else {
        return false;
    };
    if rows.is_empty() {
        return false;
    }
    if uses.is_empty() {
        return true;
    }
    let mut expected_types: BTreeSet<String> = BTreeSet::new();
    let mut expected_members: BTreeSet<String> = BTreeSet::new();
    for used in uses {
        let (ty, member) = used.split_once('.').unwrap_or((owner_type, used));
        expected_types.insert(ty.to_lowercase());
        expected_members.insert(member.to_lowercase());
    }
    for row in rows {
        let tool: String = row.get(0);
        let args: Option<Value> = row.get(1);
        let tool_lc = tool.to_lowercase();
        let args_lc = args.map(|v| v.to_string().to_lowercase()).unwrap_or_default();
        if expected_types.iter().any(|t| tool_lc.contains(t) || args_lc.contains(t))
            || expected_members.iter().any(|m| args_lc.contains(m))
        {
            return true;
        }
    }
    false
}

/// Runs the model's declared `tests` suite against `endpoint` in preview mode and records the
/// pass rate in `sepia.eval_runs` and `sepia.eval_cases`.
pub fn run_suite(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Only a person can run an eval suite.");
    }
    let endpoint_name = match body["endpoint"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => name.to_string(),
        None => return refused("missing_argument", "`endpoint` is required."),
    };
    let levels = engine.compiled.ontology.levels.clone();
    let endpoint = match sepia_gateway::load(&mut engine.client, &levels, &endpoint_name) {
        Ok(Some(ep)) => ep,
        Ok(None) => return refused("unknown_endpoint", format!("There's no model endpoint called `{endpoint_name}`.")),
        Err(why) => return refused("bad_endpoint", why),
    };

    // Enforce training clearance before running anything on the endpoint.
    if endpoint.trained_level.is_some_and(|min| actor.clearance.level < min)
        || !endpoint.trained_compartments.iter().all(|c| actor.clearance.compartments.contains(c))
    {
        return refused("trained_above_clearance", "This model was trained on data above your clearance, so you can't evaluate it.");
    }

    let min_pass_rate = body["min_pass_rate"].as_f64().unwrap_or(DEFAULT_MIN_PASS_RATE).clamp(0.0, 1.0);
    let limit = body["limit"].as_u64().map(|n| n as usize).unwrap_or(DEFAULT_LIMIT).clamp(1, MOST_CASES);
    let type_filter = body["type"].as_str().map(str::trim).filter(|s| !s.is_empty());

    // Effective clearance for choosing test questions: intersection of actor and endpoint ceiling.
    let eff_level = actor.clearance.level.min(endpoint.highest_level);
    let eff_comps: BTreeSet<String> = actor
        .clearance
        .compartments
        .iter()
        .filter(|c| endpoint.compartments.contains(c))
        .cloned()
        .collect();
    let effective = Need { level: eff_level, compartments: eff_comps.clone() };

    let mut cases: Vec<(String, String, Vec<String>)> = Vec::new();
    for (ty_name, ty) in &engine.compiled.ontology.object_types {
        if let Some(wanted) = type_filter
            && ty_name != wanted
        {
            continue;
        }
        if !effective.covers(&engine.checker.read_need(ty_name)) {
            continue;
        }
        for test in &ty.tests {
            let allowed = test.uses.iter().all(|used| {
                let (owner, member) = used.split_once('.').unwrap_or((ty_name, used));
                engine.object_type(owner).is_some()
                    && effective.covers(&engine.checker.read_need(owner))
                    && effective.covers(&engine.checker.member_need(owner, member))
            });
            if allowed {
                cases.push((ty_name.clone(), test.question.clone(), test.uses.clone()));
                if cases.len() >= limit {
                    break;
                }
            }
        }
        if cases.len() >= limit {
            break;
        }
    }

    if cases.is_empty() {
        return refused("no_eval_cases", "The live model has no test questions readable at this endpoint's clearance.");
    }

    let mut results = Vec::with_capacity(cases.len());
    let mut passed_count = 0i32;

    for (ty_name, question, uses) in &cases {
        let out = reason::run(
            engine,
            Job {
                kind: "copilot",
                actor_id: &actor.id,
                endpoint: endpoint.clone(),
                prompt: "Answer the question using Sepia's tools and cite every number you read.".to_string(),
                question: question.clone(),
                flag: None,
                work: None,
                most_steps: 6,
                follows: None,
                preview: true,
                clearance: None,
                about: None,
            },
        );
        let session_id = out["session"].as_i64();
        let error = out["error"].as_str().map(str::to_string);
        let problem = out["problem"].as_str().map(str::to_string).or(error);
        let answered = out["state"].as_str() == Some("answered") && problem.is_none();
        let grounded = answered;
        let used = session_id.is_some_and(|sid| used_expected_parts(engine, sid, ty_name, uses));
        let passed = answered && grounded && used;
        if passed {
            passed_count += 1;
        }
        results.push((ty_name.clone(), question.clone(), uses.clone(), session_id, passed, grounded, used, problem));
    }

    let total = results.len() as i32;
    let pass_rate = if total > 0 { f64::from(passed_count) / f64::from(total) } else { 0.0 };
    let ok = pass_rate >= min_pass_rate;
    let eff_level_i32 = eff_level as i32;
    let eff_comps_vec: Vec<String> = eff_comps.into_iter().collect();
    let version = engine.compiled.version.clone();

    let Ok(run_row) = engine.client.query_one(
        "INSERT INTO sepia.eval_runs (endpoint, model, model_version, actor_id, level_cap, compartments, total, passed, pass_rate, min_pass_rate, ok)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING id, finished_at::text",
        &[&endpoint.name, &endpoint.model, &version, &actor.id, &eff_level_i32, &eff_comps_vec, &total, &passed_count, &pass_rate, &min_pass_rate, &ok],
    ) else {
        return refused("store_failed", "The eval run couldn't be recorded.");
    };
    let eval_run_id: i64 = run_row.get(0);
    let finished_at: String = run_row.get(1);

    let mut cases_json = Vec::with_capacity(results.len());
    for (ty_name, question, uses, session_id, passed, grounded, used, problem) in results {
        let _ = engine.client.execute(
            "INSERT INTO sepia.eval_cases (eval_run_id, object_type, question, expected_uses, session_id, passed, grounded, used_expected, problem)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            &[&eval_run_id, &ty_name, &question, &uses, &session_id, &passed, &grounded, &used, &problem],
        );
        cases_json.push(json!({
            "type": ty_name,
            "question": question,
            "expected_uses": uses,
            "session": session_id,
            "passed": passed,
            "grounded": grounded,
            "used_expected": used,
            "problem": problem,
        }));
    }

    let run = json!({ "endpoint": endpoint.name, "total": total, "passed": passed_count, "ok": ok });
    if engine.log_line(actor, "run_eval", &run, "ok").is_err() {
        return Engine::not_recorded();
    }

    json!({
        "id": eval_run_id,
        "endpoint": endpoint.name,
        "model": endpoint.model,
        "model_version": version,
        "total": total,
        "passed": passed_count,
        "pass_rate": pass_rate,
        "min_pass_rate": min_pass_rate,
        "ok": ok,
        "finished_at": finished_at,
        "cases": cases_json,
    })
}

/// Lists eval runs visible at the caller's clearance.
pub fn list(engine: &mut Engine<'_>, actor: &Actor, endpoint: Option<&str>, limit: i64) -> Value {
    let limit = limit.clamp(1, 100);
    let level = actor.clearance.level as i32;
    let comps: Vec<String> = actor.clearance.compartments.iter().cloned().collect();
    let rows = match endpoint {
        Some(ep) => engine
            .client
            .query(
                "SELECT id, endpoint, model, model_version, actor_id, total, passed, pass_rate, min_pass_rate, ok, finished_at::text
                 FROM sepia.eval_runs
                 WHERE endpoint = $1 AND level_cap <= $2 AND compartments <@ $3
                 ORDER BY finished_at DESC, id DESC LIMIT $4",
                &[&ep, &level, &comps, &limit],
            )
            .unwrap_or_default(),
        None => engine
            .client
            .query(
                "SELECT id, endpoint, model, model_version, actor_id, total, passed, pass_rate, min_pass_rate, ok, finished_at::text
                 FROM sepia.eval_runs
                 WHERE level_cap <= $1 AND compartments <@ $2
                 ORDER BY finished_at DESC, id DESC LIMIT $3",
                &[&level, &comps, &limit],
            )
            .unwrap_or_default(),
    };
    let evals: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<_, i64>(0),
                "endpoint": r.get::<_, String>(1),
                "model": r.get::<_, String>(2),
                "model_version": r.get::<_, String>(3),
                "actor_id": r.get::<_, String>(4),
                "total": r.get::<_, i32>(5),
                "passed": r.get::<_, i32>(6),
                "pass_rate": r.get::<_, f64>(7),
                "min_pass_rate": r.get::<_, f64>(8),
                "ok": r.get::<_, bool>(9),
                "finished_at": r.get::<_, String>(10),
            })
        })
        .collect();
    let total = evals.len();
    json!({ "evals": evals, "total": total })
}

/// Latest eval summary for an endpoint on the live model version, visible at `actor`'s clearance.
pub fn latest_for_endpoint(engine: &mut Engine<'_>, actor: &Actor, endpoint: &str) -> Option<Value> {
    let level = actor.clearance.level as i32;
    let comps: Vec<String> = actor.clearance.compartments.iter().cloned().collect();
    let version = engine.compiled.version.as_str();
    let row = engine
        .client
        .query_opt(
            "SELECT id, total, passed, pass_rate, ok, finished_at::text
             FROM sepia.eval_runs
             WHERE endpoint = $1 AND model_version = $2 AND level_cap <= $3 AND compartments <@ $4
             ORDER BY finished_at DESC, id DESC LIMIT 1",
            &[&endpoint, &version, &level, &comps],
        )
        .ok()??;
    Some(json!({
        "id": row.get::<_, i64>(0),
        "total": row.get::<_, i32>(1),
        "passed": row.get::<_, i32>(2),
        "pass_rate": row.get::<_, f64>(3),
        "ok": row.get::<_, bool>(4),
        "finished_at": row.get::<_, String>(5),
    }))
}

/// Whether `endpoint` has a passing eval run recorded against the live model version.
pub fn has_passing_eval(engine: &mut Engine<'_>, endpoint: &str) -> bool {
    let version = engine.compiled.version.as_str();
    engine
        .client
        .query_opt(
            "SELECT ok FROM sepia.eval_runs WHERE endpoint = $1 AND model_version = $2 ORDER BY finished_at DESC, id DESC LIMIT 1",
            &[&endpoint, &version],
        )
        .ok()
        .flatten()
        .is_some_and(|r| r.get::<_, bool>(0))
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("eval_results", |e, c, a| Ok(crate::evals::list(e, c.actor, crate::tools::optional_string(a, "endpoint"), a.get("limit").and_then(Value::as_i64).unwrap_or(20)))),
];
