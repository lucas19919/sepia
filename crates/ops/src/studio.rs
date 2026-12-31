//! Fine-tuning: runners, frozen datasets, training jobs, the model registry and which adapter each clearance gets. A
//! dataset goes only to a runner whose ceiling covers what's in it, runner addresses are checked by
//! `sepia_gateway::check_url`, and promotion needs a passing eval on the live model's version.

use sepia_engine::actors::Actor;
use crate::datasets;
use sepia_engine::Engine;
use sepia_engine::evals;
use sepia_gateway::{Endpoint, NewEndpoint, check_url, keys, sealed};
use sepia_ontology::check::Need;
use serde_json::{Value, json};
use std::time::Duration;

const RUNNER_TIMEOUT: Duration = Duration::from_secs(30);

fn refused(code: &str, message: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into() })
}

fn is_manager(engine: &Engine<'_>, actor: &Actor) -> bool {
    actor.kind == "person"
        && actor.via.is_none()
        && actor.clearance.level + 1 == engine.compiled.ontology.levels.len()
        && engine.compiled.ontology.compartments.iter().all(|c| actor.clearance.compartments.contains(c))
}

fn valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn runner_slot(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' })
        .collect();
    format!("{}RUNNER_{clean}", keys::PREFIX)
}

fn runner_use(name: &str, url: &str) -> String {
    format!("ft_runner:{name}:{url}")
}

fn level_index(levels: &[String], name: &str) -> Option<usize> {
    levels.iter().position(|l| l == name)
}

fn need_from_opt(levels: &[String], level_name: Option<&str>, comps: &[String]) -> Need {
    let level = level_name.and_then(|l| level_index(levels, l)).unwrap_or(0);
    Need { level, compartments: comps.iter().cloned().collect() }
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(RUNNER_TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

fn runner_secret(engine: &mut Engine<'_>, name: &str, url: &str, key_env: Option<&str>) -> Option<String> {
    let slot = key_env.map(str::to_string).unwrap_or_else(|| runner_slot(name));
    keys::secret(&mut engine.client, &slot, &runner_use(name, url))
}

fn call_runner(
    method: &str,
    base_url: &str,
    runs: &str,
    path: &str,
    key: Option<&str>,
    body: Option<&Value>,
) -> Result<Value, String> {
    let clean_base = base_url.trim_end_matches('/');
    check_url(clean_base, runs, key.is_some())?;
    let full = format!("{clean_base}{path}");
    let agent = http_agent();
    let response = if method == "POST" {
        let mut req = agent.post(&full).header("Content-Type", "application/json");
        if let Some(k) = key {
            req = req.header("Authorization", &format!("Bearer {k}"));
        }
        let text = body.map(Value::to_string).unwrap_or_else(|| "{}".to_string());
        req.send(&text)
    } else {
        let mut req = agent.get(&full);
        if let Some(k) = key {
            req = req.header("Authorization", &format!("Bearer {k}"));
        }
        req.call()
    };

    let mut resp = response.map_err(|e| format!("Couldn't reach the training runner: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    if !(200..300).contains(&status) {
        let brief: String = text.chars().take(240).collect();
        return Err(format!("The training runner answered {status}: {brief}"));
    }
    serde_json::from_str(&text).map_err(|_| "The training runner didn't return JSON.".to_string())
}

/// Overview of runners, frozen datasets, training jobs, model registry, and tiered routing,
/// filtered to what the caller is cleared to see. Never returns any runner secret.
pub fn overview(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Only a person can train models.");
    }
    if engine.log_line(actor, "studio", &json!({}), "ok").is_err() {
        return Engine::not_recorded();
    }
    let levels = engine.compiled.ontology.levels.clone();
    let manager = is_manager(engine, actor);

    let runners: Vec<Value> = engine
        .client
        .query(
            "SELECT name, url, runs, highest_level, compartments, key_env, created_by, created_at::text
             FROM sepia.ft_runners ORDER BY name",
            &[],
        )
        .unwrap_or_default()
        .into_iter()
        .map(|r| {
            let name: String = r.get(0);
            let url: String = r.get(1);
            let runs: String = r.get(2);
            let highest_level: String = r.get(3);
            let comps: Vec<String> = r.get(4);
            let key_env: Option<String> = r.get(5);
            let slot = key_env.clone().unwrap_or_else(|| runner_slot(&name));
            let key_state = keys::given(&mut engine.client, &slot, &runner_use(&name, &url)).unwrap_or("none");
            json!({
                "name": name,
                "url": url,
                "runs": runs,
                "highest_level": highest_level,
                "compartments": comps,
                "key_state": key_state,
                "created_by": r.get::<_, String>(6),
                "created_at": r.get::<_, String>(7),
            })
        })
        .collect();

    let datasets_list: Vec<Value> = engine
        .client
        .query(
            "SELECT id, name, job, format, model_version, exported_by, examples, excluded_by_clearance,
                    redacted_values, trained_level, trained_compartments, sha256, created_at::text
             FROM sepia.ft_datasets ORDER BY id DESC LIMIT 100",
            &[],
        )
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| {
            let tl: Option<String> = r.get(9);
            let tc: Vec<String> = r.get(10);
            let need = need_from_opt(&levels, tl.as_deref(), &tc);
            if !actor.clearance.covers(&need) {
                return None;
            }
            Some(json!({
                "id": r.get::<_, i64>(0),
                "name": r.get::<_, String>(1),
                "job": r.get::<_, String>(2),
                "format": r.get::<_, String>(3),
                "model_version": r.get::<_, String>(4),
                "exported_by": r.get::<_, String>(5),
                "examples": r.get::<_, i32>(6),
                "excluded_by_clearance": r.get::<_, i32>(7),
                "redacted_values": r.get::<_, i32>(8),
                "trained_level": tl,
                "trained_compartments": tc,
                "sha256": r.get::<_, String>(11),
                "created_at": r.get::<_, String>(12),
            }))
        })
        .collect();

    let jobs: Vec<Value> = engine
        .client
        .query(
            "SELECT j.id, j.dataset_id, d.name, j.runner_name, j.remote_job_id, j.base_model, j.method,
                    j.state, j.progress, j.artifact, j.error, j.started_by, j.created_at::text, j.finished_at::text,
                    d.trained_level, d.trained_compartments
             FROM sepia.ft_jobs j
             JOIN sepia.ft_datasets d ON d.id = j.dataset_id
             ORDER BY j.id DESC LIMIT 100",
            &[],
        )
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| {
            let tl: Option<String> = r.get(14);
            let tc: Vec<String> = r.get(15);
            let need = need_from_opt(&levels, tl.as_deref(), &tc);
            if !actor.clearance.covers(&need) {
                return None;
            }
            Some(json!({
                "id": r.get::<_, i64>(0),
                "dataset_id": r.get::<_, i64>(1),
                "dataset_name": r.get::<_, String>(2),
                "runner_name": r.get::<_, String>(3),
                "remote_job_id": r.get::<_, Option<String>>(4),
                "base_model": r.get::<_, String>(5),
                "method": r.get::<_, String>(6),
                "state": r.get::<_, String>(7),
                "progress": r.get::<_, f32>(8),
                "artifact": r.get::<_, Option<String>>(9),
                "error": r.get::<_, Option<String>>(10),
                "started_by": r.get::<_, String>(11),
                "created_at": r.get::<_, String>(12),
                "finished_at": r.get::<_, Option<String>>(13),
            }))
        })
        .collect();

    let model_rows = engine
        .client
        .query(
            "SELECT id, name, base_model, job_id, dataset_hash, runner_name, artifact, endpoint_name,
                    trained_level, trained_compartments, eval_run_id, eval_pass_rate, state, promoted_job,
                    created_by, created_at::text, promoted_at::text
             FROM sepia.ft_models ORDER BY id DESC LIMIT 100",
            &[],
        )
        .unwrap_or_default();

    let mut models = Vec::new();
    for r in model_rows {
        let tl: Option<String> = r.get(8);
        let tc: Vec<String> = r.get(9);
        let need = need_from_opt(&levels, tl.as_deref(), &tc);
        if !actor.clearance.covers(&need) {
            continue;
        }
        let endpoint_name: Option<String> = r.get(7);
        let latest_eval = endpoint_name
            .as_deref()
            .and_then(|ep| evals::latest_for_endpoint(engine, actor, ep));
        models.push(json!({
            "id": r.get::<_, i64>(0),
            "name": r.get::<_, String>(1),
            "base_model": r.get::<_, String>(2),
            "job_id": r.get::<_, Option<i64>>(3),
            "dataset_hash": r.get::<_, String>(4),
            "runner_name": r.get::<_, String>(5),
            "artifact": r.get::<_, String>(6),
            "endpoint_name": endpoint_name,
            "trained_level": tl,
            "trained_compartments": tc,
            "eval_run_id": r.get::<_, Option<i64>>(10),
            "eval_pass_rate": r.get::<_, Option<f64>>(11),
            "eval": latest_eval,
            "state": r.get::<_, String>(12),
            "promoted_job": r.get::<_, Option<String>>(13),
            "created_by": r.get::<_, String>(14),
            "created_at": r.get::<_, String>(15),
            "promoted_at": r.get::<_, Option<String>>(16),
        }));
    }

    let tiers: Vec<Value> = engine
        .client
        .query(
            "SELECT j AS job, e.name, e.trained_level, e.trained_compartments, e.created_at::text
             FROM sepia.ai_endpoints e, unnest(e.tier_jobs) AS j
             ORDER BY j, e.created_at DESC",
            &[],
        )
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| {
            let (tl, tc): (Option<String>, Vec<String>) = (r.get(2), r.get(3));
            actor.clearance.covers(&need_from_opt(&levels, tl.as_deref(), &tc)).then(|| {
                json!({
                    "job": r.get::<_, String>(0),
                    "endpoint": r.get::<_, String>(1),
                    "trained_level": tl,
                    "trained_compartments": tc,
                    "added_at": r.get::<_, String>(4),
                })
            })
        })
        .collect();

    json!({
        "can_manage": manager,
        "sealing": sealed::Key::from_env().is_ok(),
        "levels": levels,
        "compartments": engine.compiled.ontology.compartments,
        "runners": runners,
        "datasets": datasets_list,
        "jobs": jobs,
        "models": models,
        "tiers": tiers,
    })
}

/// Registers (or removes) a fine-tuning runner with gateway URL validation and optional sealed API key.
pub fn manage_runner(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    engine.recorded(|engine| change_runner(engine, actor, body))
}

fn change_runner(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if !is_manager(engine, actor) {
        return refused("not_a_manager", "Only someone cleared for the whole model can manage training runners.");
    }
    let action = body["do"].as_str().unwrap_or("add");
    let name = match body["name"].as_str().map(str::trim).filter(|s| valid_slug(s)) {
        Some(n) => n.to_string(),
        None => return refused("bad_name", "`name` must be letters, digits, `-`, `_`, or `.`."),
    };

    if action == "remove" {
        let slot = runner_slot(&name);
        let deleted = engine
            .client
            .execute("DELETE FROM sepia.ft_runners WHERE name = $1", &[&name]);
        match deleted {
            Ok(0) => return refused("not_found", format!("There's no training runner called `{name}`.")),
            Ok(_) => {
                let _ = keys::forget(&mut engine.client, &[slot.as_str()]);
                if engine.log_line(actor, "remove_ft_runner", &json!({ "name": name }), "ok").is_err() {
                    return Engine::not_recorded();
                }
                return json!({ "ok": true, "removed": name });
            }
            Err(_) => {
                return refused(
                    "runner_in_use",
                    format!("`{name}` still has training jobs referencing it."),
                );
            }
        }
    }

    let url = match body["url"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => u.trim_end_matches('/').to_string(),
        None => return refused("missing_argument", "`url` is required."),
    };
    let runs = body["runs"].as_str().unwrap_or("inside");
    if runs != "inside" && runs != "external" {
        return refused("bad_runs", "`runs` must be `inside` or `external`.");
    }
    let highest_level = match body["highest_level"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        Some(l) if engine.compiled.ontology.levels.iter().any(|x| x == l) => l.to_string(),
        _ => return refused("unknown_level", "`highest_level` must name a clearance level in this model."),
    };
    let raw_comps: Vec<String> = body["compartments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let comps = match sepia_gateway::checked_compartments(&engine.compiled.ontology.compartments, &raw_comps) {
        Ok(c) => c,
        Err(why) => return refused("unknown_compartment", why),
    };

    let pasted_key = body["api_key"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let key_env = body["key_env"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    if let Some(env_name) = &key_env
        && !keys::may_read(env_name)
    {
        return refused("bad_key_env", keys::why_not("key_env", "SEPIA_KEY_FT_RUNNER"));
    }

    let has_key = pasted_key.is_some() || key_env.is_some();
    if let Err(why) = check_url(&url, runs, has_key) {
        return refused("bad_url", why);
    }

    let slot = key_env.clone().unwrap_or_else(|| runner_slot(&name));
    if let Some(plain) = pasted_key
        && let Err(why) = keys::seal(&mut engine.client, &slot, &runner_use(&name, &url), plain, &actor.id)
    {
        return refused("sealing_unavailable", why);
    }

    let stored_key_env = if has_key { Some(slot) } else { None };
    if engine
        .client
        .execute(
            "INSERT INTO sepia.ft_runners (name, url, runs, highest_level, compartments, key_env, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (name) DO UPDATE SET url = EXCLUDED.url, runs = EXCLUDED.runs,
               highest_level = EXCLUDED.highest_level, compartments = EXCLUDED.compartments,
               key_env = EXCLUDED.key_env",
            &[&name, &url, &runs, &highest_level, &comps, &stored_key_env, &actor.id],
        )
        .is_err()
    {
        return refused("store_failed", "Couldn't save the training runner.");
    }

    let added = json!({ "name": name, "runs": runs, "highest_level": highest_level, "compartments": comps });
    if engine.log_line(actor, "add_ft_runner", &added, "ok").is_err() {
        return Engine::not_recorded();
    }

    json!({
        "ok": true,
        "runner": {
            "name": name,
            "url": url,
            "runs": runs,
            "highest_level": highest_level,
            "compartments": comps,
        }
    })
}

/// Freezes a clearance-checked dataset into `sepia.ft_datasets` using the guarded exporter.
pub fn freeze_dataset(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    engine.recorded(|engine| freeze(engine, actor, body))
}

fn freeze(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Only a person can freeze a dataset.");
    }
    let name = body["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(120).collect::<String>())
        .unwrap_or_else(|| {
            let job = body["job"].as_str().unwrap_or("all");
            let fmt = body["format"].as_str().unwrap_or("sft");
            format!("{job}-{fmt}")
        });

    let exported = datasets::export(engine, actor, body);
    if exported.get("error").is_some() {
        return exported;
    }

    let m = &exported["manifest"];
    let examples = m["examples"].as_i64().unwrap_or(0) as i32;
    if examples == 0 {
        return refused(
            "empty_dataset",
            "No cleared, qualifying examples matched these filters. Try widening the filters or rating answers first.",
        );
    }

    let lines: Vec<&str> = exported["lines"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let jsonl = format!("{}\n", lines.join("\n"));
    let job = m["job"].as_str().unwrap_or("all");
    let format = m["format"].as_str().unwrap_or("sft");
    let model_version = m["model_version"].as_str().unwrap_or("");
    let excluded = m["excluded_by_clearance"].as_i64().unwrap_or(0) as i32;
    let redacted = m["redacted_values"].as_i64().unwrap_or(0) as i32;
    let trained_level = m["trained_level"].as_str().map(str::to_string);
    let trained_comps: Vec<String> = m["trained_compartments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let sha256 = m["sha256"].as_str().unwrap_or("");

    let Ok(row) = engine.client.query_one(
        "INSERT INTO sepia.ft_datasets (name, job, format, model_version, exported_by, examples, excluded_by_clearance, redacted_values, trained_level, trained_compartments, sha256, jsonl)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         RETURNING id, created_at::text",
        &[&name, &job, &format, &model_version, &actor.id, &examples, &excluded, &redacted, &trained_level, &trained_comps, &sha256, &jsonl],
    ) else {
        return refused("store_failed", "Couldn't store the frozen dataset.");
    };

    let id: i64 = row.get(0);
    let created_at: String = row.get(1);
    let frozen = json!({ "dataset_id": id, "name": name, "examples": examples, "sha256": sha256, "trained_level": trained_level, "trained_compartments": trained_comps });
    if engine.log_line(actor, "freeze_dataset", &frozen, "ok").is_err() {
        return Engine::not_recorded();
    }

    json!({
        "ok": true,
        "dataset": {
            "id": id,
            "name": name,
            "job": job,
            "format": format,
            "model_version": model_version,
            "exported_by": actor.id,
            "examples": examples,
            "excluded_by_clearance": excluded,
            "redacted_values": redacted,
            "trained_level": trained_level,
            "trained_compartments": trained_comps,
            "sha256": sha256,
            "created_at": created_at,
        }
    })
}

/// Starts a training job on a registered runner. Enforces that the runner's clearance ceiling covers
/// the dataset's `(trained_level, trained_compartments)` before uploading any data.
pub fn start_job(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if !is_manager(engine, actor) {
        return refused("not_a_manager", "Only someone cleared for the whole model can start training jobs.");
    }
    let Some(dataset_id) = body["dataset_id"].as_i64() else {
        return refused("missing_argument", "`dataset_id` is required.");
    };
    let Some(runner_name) = body["runner"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
        return refused("missing_argument", "`runner` is required.");
    };
    let Some(base_model) = body["base_model"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
        return refused("missing_argument", "`base_model` is required.");
    };
    let method = body["method"].as_str().unwrap_or("lora");
    if method != "lora" && method != "dpo" {
        return refused("bad_method", "`method` must be `lora` or `dpo`.");
    }
    let params = body.get("params").cloned().unwrap_or_else(|| json!({}));

    let Ok(Some(ds_row)) = engine.client.query_opt(
        "SELECT name, format, trained_level, trained_compartments, sha256, jsonl FROM sepia.ft_datasets WHERE id = $1",
        &[&dataset_id],
    ) else {
        return refused("not_found", "There's no frozen dataset with that id.");
    };
    let ds_level: Option<String> = ds_row.get(2);
    let ds_comps: Vec<String> = ds_row.get(3);
    let ds_hash: String = ds_row.get(4);
    let ds_jsonl: String = ds_row.get(5);
    // Erasing a person empties the datasets that held them (`erased_words.rs`).
    if ds_jsonl.trim().is_empty() {
        return refused("erased", "This dataset held something about a person who has been erased, so what was in it is gone. Freeze a new one, and train on that.");
    }

    let Ok(Some(r_row)) = engine.client.query_opt(
        "SELECT url, runs, highest_level, compartments, key_env FROM sepia.ft_runners WHERE name = $1",
        &[&runner_name],
    ) else {
        return refused("unknown_runner", format!("There's no training runner called `{runner_name}`."));
    };
    let r_url: String = r_row.get(0);
    let r_runs: String = r_row.get(1);
    let r_level: String = r_row.get(2);
    let r_comps: Vec<String> = r_row.get(3);
    let r_key_env: Option<String> = r_row.get(4);

    let levels = engine.compiled.ontology.levels.clone();
    let ds_need = need_from_opt(&levels, ds_level.as_deref(), &ds_comps);
    let runner_cap = need_from_opt(&levels, Some(&r_level), &r_comps);

    // Central rule: a dataset only goes to a runner whose ceiling covers its clearance and compartments.
    if !runner_cap.covers(&ds_need) {
        let asked = json!({ "dataset_id": dataset_id, "runner": runner_name, "reason": "runner_ceiling_exceeded" });
        if engine.log_line(actor, "start_ft_job", &asked, "refused").is_err() {
            return Engine::not_recorded();
        }
        return refused(
            "runner_ceiling_exceeded",
            format!("Runner `{runner_name}` is cleared up to `{r_level}` and doesn't cover this dataset's clearance."),
        );
    }
    if !actor.clearance.covers(&ds_need) {
        return refused("clearance_exceeded", "This dataset is above your clearance.");
    }

    // The dataset leaves Sepia with the next request, so it's on the record before it's sent.
    let sending = json!({ "dataset_id": dataset_id, "runner": runner_name, "base_model": base_model, "method": method });
    if engine.log_line(actor, "start_ft_job", &sending, "asked").is_err() {
        return Engine::not_recorded();
    }
    let key = runner_secret(engine, runner_name, &r_url, r_key_env.as_deref());
    let payload = json!({
        "base_model": base_model,
        "method": method,
        "dataset": ds_jsonl,
        "dataset_hash": ds_hash,
        "params": params,
    });
    let reply = match call_runner("POST", &r_url, &r_runs, "/jobs", key.as_deref(), Some(&payload)) {
        Ok(v) => v,
        Err(why) => return refused("runner_error", why),
    };

    let remote_id = reply["id"].as_str().map(str::to_string).unwrap_or_else(|| "job-1".to_string());
    let state = match reply["state"].as_str().unwrap_or("queued") {
        s @ ("queued" | "training" | "done" | "failed") => s,
        _ => "queued",
    };
    let progress = reply["progress"].as_f64().unwrap_or(0.0) as f32;

    let Ok(row) = engine.client.query_one(
        "INSERT INTO sepia.ft_jobs (dataset_id, runner_name, remote_job_id, base_model, method, params, state, progress, started_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id, created_at::text",
        &[&dataset_id, &runner_name, &remote_id, &base_model, &method, &params, &state, &progress, &actor.id],
    ) else {
        return refused("store_failed", "Couldn't record the training job.");
    };
    let job_id: i64 = row.get(0);
    let created_at: String = row.get(1);

    let _ = engine.client.execute(
        "INSERT INTO sepia.jobs (kind, lane, source_key, job_key, state, payload, created_by, started_at)
         VALUES ('lora_train', 'heavy', $1, $2, $3, $4, $5, now())
         ON CONFLICT (kind, job_key) WHERE job_key IS NOT NULL DO UPDATE SET state = EXCLUDED.state, updated_at = now()",
        &[
            &runner_name,
            &format!("ft-{job_id}"),
            &state,
            &json!({ "ft_job_id": job_id, "dataset_id": dataset_id, "runner": runner_name, "base_model": base_model, "method": method }),
            &actor.id,
        ],
    );

    let started = json!({ "job_id": job_id, "dataset_id": dataset_id, "runner": runner_name, "base_model": base_model, "method": method });
    if engine.log_line(actor, "start_ft_job", &started, "ok").is_err() {
        return refused("audit_failed", "The training job was started, but that couldn't be put on the record. Reload Training to see it.");
    }

    json!({
        "ok": true,
        "job": {
            "id": job_id,
            "dataset_id": dataset_id,
            "runner_name": runner_name,
            "remote_job_id": remote_id,
            "base_model": base_model,
            "method": method,
            "state": state,
            "progress": progress,
            "created_at": created_at,
        }
    })
}

/// Polls the runner for a job's status. Once `done`, fetches its artifact, asks the runner to
/// serve it (`POST /serve`), registers an `ai_endpoints` entry stamped with `(trained_level, trained_compartments)`,
/// and creates a `ready` model record in `sepia.ft_models`.
pub fn sync_job(engine: &mut Engine<'_>, actor: &Actor, job_id: i64) -> Value {
    if !is_manager(engine, actor) {
        return refused("not_a_manager", "Only someone cleared for the whole model can sync training jobs.");
    }
    let Ok(Some(row)) = engine.client.query_opt(
        "SELECT j.dataset_id, j.runner_name, j.remote_job_id, j.base_model, j.state,
                d.sha256, d.trained_level, d.trained_compartments,
                r.url, r.runs, r.highest_level, r.compartments, r.key_env
         FROM sepia.ft_jobs j
         JOIN sepia.ft_datasets d ON d.id = j.dataset_id
         JOIN sepia.ft_runners r ON r.name = j.runner_name
         WHERE j.id = $1",
        &[&job_id],
    ) else {
        return refused("not_found", "There's no training job with that id.");
    };

    let runner_name: String = row.get(1);
    let remote_id: String = row.get::<_, Option<String>>(2).unwrap_or_default();
    let base_model: String = row.get(3);
    let dataset_hash: String = row.get(5);
    let trained_level: Option<String> = row.get(6);
    let trained_comps: Vec<String> = row.get(7);
    let r_url: String = row.get(8);
    let r_runs: String = row.get(9);
    let r_highest: String = row.get(10);
    let r_comps: Vec<String> = row.get(11);
    let r_key_env: Option<String> = row.get(12);

    let key = runner_secret(engine, &runner_name, &r_url, r_key_env.as_deref());
    let status = match call_runner("GET", &r_url, &r_runs, &format!("/jobs/{remote_id}"), key.as_deref(), None) {
        Ok(v) => v,
        Err(why) => return refused("runner_error", why),
    };

    let state = match status["state"].as_str().unwrap_or("training") {
        s @ ("queued" | "training" | "done" | "failed") => s,
        _ => "training",
    };
    let progress = status["progress"].as_f64().unwrap_or(if state == "done" { 1.0 } else { 0.0 }) as f32;
    let err_msg = status["error"].as_str().map(str::to_string);

    let mut artifact: Option<String> = None;
    let mut created_model: Option<Value> = None;

    if state == "done" {
        let art = call_runner("GET", &r_url, &r_runs, &format!("/jobs/{remote_id}/artifact"), key.as_deref(), None)
            .ok()
            .and_then(|v| v["artifact"].as_str().map(str::to_string))
            .unwrap_or_else(|| format!("adapter-{job_id}"));
        artifact = Some(art.clone());

        // Check if we already registered a model for this job.
        let existing = engine
            .client
            .query_opt("SELECT id, name, endpoint_name, state FROM sepia.ft_models WHERE job_id = $1", &[&job_id])
            .ok()
            .flatten();

        if let Some(ex) = existing {
            created_model = Some(json!({
                "id": ex.get::<_, i64>(0),
                "name": ex.get::<_, String>(1),
                "endpoint_name": ex.get::<_, Option<String>>(2),
                "state": ex.get::<_, String>(3),
            }));
        } else {
            let served = match call_runner("POST", &r_url, &r_runs, "/serve", key.as_deref(), Some(&json!({ "artifact": art }))) {
                Ok(v) => v,
                Err(why) => return refused("serve_failed", why),
            };
            let served_url = served["url"].as_str().unwrap_or(&r_url).trim_end_matches('/').to_string();
            let served_model = served["model"].as_str().unwrap_or(&art).to_string();
            let model_name = format!("ft-{job_id}-{}", &dataset_hash[..dataset_hash.len().min(8)]);
            let endpoint_name = model_name.clone();

            let levels = engine.compiled.ontology.levels.clone();
            let ep = NewEndpoint {
                name: &endpoint_name,
                url: &served_url,
                model: &served_model,
                runs: &r_runs,
                highest_level: &r_highest,
                compartments: &r_comps,
                key_env: None,
                dimensions: None,
                closest_distance: Some(1.5),
            };
            if let Err(why) = sepia_gateway::add(&mut engine.client, &levels, &ep) {
                return refused("endpoint_failed", why);
            }
            // Stamp the endpoint with the dataset's training clearance so under-cleared actors can never call it.
            if let Err(why) = sepia_gateway::set_trained_clearance(
                &mut engine.client,
                &levels,
                &engine.compiled.ontology.compartments,
                &endpoint_name,
                trained_level.as_deref(),
                &trained_comps,
            ) {
                return refused("trained_clearance_failed", why);
            }

            if let Ok(m_row) = engine.client.query_one(
                "INSERT INTO sepia.ft_models (name, base_model, job_id, dataset_hash, runner_name, artifact, endpoint_name, trained_level, trained_compartments, state, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'ready', $10) RETURNING id",
                &[&model_name, &base_model, &job_id, &dataset_hash, &runner_name, &art, &endpoint_name, &trained_level, &trained_comps, &actor.id],
            ) {
                let model_id: i64 = m_row.get(0);
                created_model = Some(json!({
                    "id": model_id,
                    "name": model_name,
                    "endpoint_name": endpoint_name,
                    "trained_level": trained_level,
                    "trained_compartments": trained_comps,
                    "state": "ready",
                }));
            }
        }
    }

    let _ = engine.client.execute(
        "UPDATE sepia.ft_jobs
         SET state = $2, progress = $3, artifact = COALESCE($4, artifact), error = $5,
             finished_at = CASE WHEN $2 IN ('done', 'failed') THEN COALESCE(finished_at, now()) ELSE finished_at END
         WHERE id = $1",
        &[&job_id, &state, &progress, &artifact, &err_msg],
    );
    let _ = engine.client.execute(
        "UPDATE sepia.jobs
         SET state = $2, result = CASE WHEN $3::text IS NOT NULL THEN jsonb_build_object('artifact', $3::text) ELSE result END,
             problem = $4, updated_at = now(),
             duration_ms = CASE WHEN $2 IN ('done', 'failed') AND started_at IS NOT NULL THEN GREATEST(0, (extract(epoch FROM now() - started_at) * 1000)::int) ELSE duration_ms END,
             dead_lettered_at = CASE WHEN $2 = 'failed' THEN COALESCE(dead_lettered_at, now()) ELSE dead_lettered_at END,
             finished_at = CASE WHEN $2 IN ('done', 'failed') THEN COALESCE(finished_at, now()) ELSE finished_at END
         WHERE kind = 'lora_train' AND job_key = $1",
        &[&format!("ft-{job_id}"), &state, &artifact, &err_msg],
    );

    json!({
        "ok": true,
        "job": {
            "id": job_id,
            "state": state,
            "progress": progress,
            "artifact": artifact,
            "error": err_msg,
        },
        "model": created_model,
    })
}

/// Promotes a registered fine-tuned model onto a target job (`copilot` or `agent:<id>`), or into
/// clearance-tiered routing (`tiered: true`). Refuses with `eval_required` until the model's endpoint
/// has a passing eval recorded against the live model version.
pub fn promote_model(engine: &mut Engine<'_>, actor: &Actor, model_id: i64, body: &Value) -> Value {
    engine.recorded(|engine| promote(engine, actor, model_id, body))
}

fn promote(engine: &mut Engine<'_>, actor: &Actor, model_id: i64, body: &Value) -> Value {
    if !is_manager(engine, actor) {
        return refused("not_a_manager", "Only someone cleared for the whole model can promote fine-tuned models.");
    }
    let target_job = body["job"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("copilot");
    let tiered = body["tiered"].as_bool().unwrap_or(false);

    let Ok(Some(row)) = engine.client.query_opt(
        "SELECT name, endpoint_name, trained_level, trained_compartments, state FROM sepia.ft_models WHERE id = $1",
        &[&model_id],
    ) else {
        return refused("not_found", "There's no registered model with that id.");
    };
    let name: String = row.get(0);
    let Some(endpoint_name) = row.get::<_, Option<String>>(1) else {
        return refused("not_served", "This model isn't served as an endpoint yet.");
    };
    let trained_level: Option<String> = row.get(2);
    let trained_comps: Vec<String> = row.get(3);

    // A fine-tuned model must pass the evals on the live model's version before it's promoted.
    if !evals::has_passing_eval(engine, &endpoint_name) {
        return refused(
            "eval_required",
            format!("`{name}` hasn't passed an eval on the live model version yet. Run an evaluation first."),
        );
    }

    let latest = evals::latest_for_endpoint(engine, actor, &endpoint_name);
    let eval_run_id = latest.as_ref().and_then(|v| v["id"].as_i64());
    let eval_pass_rate = latest.as_ref().and_then(|v| v["pass_rate"].as_f64());

    if tiered {
        // Bind into clearance-tiered adapter routing (multiple adapters per shared job).
        if engine
            .client
            .execute(
                "UPDATE sepia.ai_endpoints SET tier_jobs = array_append(array_remove(tier_jobs, $1), $1) WHERE name = $2",
                &[&target_job, &endpoint_name],
            )
            .is_err()
        {
            return refused("store_failed", "Couldn't attach this adapter to tiered routing.");
        }
    } else {
        // Retire any previously live non-tiered model for this job so rollback can restore it.
        let _ = engine.client.execute(
            "UPDATE sepia.ft_models SET state = 'retired' WHERE promoted_job = $1 AND state = 'live' AND id <> $2",
            &[&target_job, &model_id],
        );
        if let Err(why) = sepia_gateway::assign(&mut engine.client, target_job, &endpoint_name) {
            return refused("assign_failed", why);
        }
    }

    let _ = engine.client.execute(
        "UPDATE sepia.ft_models
         SET state = 'live', promoted_job = $2, eval_run_id = COALESCE($3, eval_run_id),
             eval_pass_rate = COALESCE($4, eval_pass_rate), promoted_at = now()
         WHERE id = $1",
        &[&model_id, &target_job, &eval_run_id, &eval_pass_rate],
    );

    let promoted = json!({
        "model_id": model_id,
        "name": name,
        "endpoint": endpoint_name,
        "job": target_job,
        "tiered": tiered,
        "trained_level": trained_level,
        "trained_compartments": trained_comps,
        "eval_pass_rate": eval_pass_rate,
    });
    if engine.log_line(actor, "promote_ft_model", &promoted, "ok").is_err() {
        return Engine::not_recorded();
    }

    json!({
        "ok": true,
        "model_id": model_id,
        "name": name,
        "endpoint": endpoint_name,
        "job": target_job,
        "tiered": tiered,
        "eval_pass_rate": eval_pass_rate,
    })
}

/// Rolls back a job to a previously retired/ready fine-tuned model in one step, or removes a tiered adapter.
pub fn rollback_model(engine: &mut Engine<'_>, actor: &Actor, model_id: i64, body: &Value) -> Value {
    engine.recorded(|engine| roll_back(engine, actor, model_id, body))
}

fn roll_back(engine: &mut Engine<'_>, actor: &Actor, model_id: i64, body: &Value) -> Value {
    if !is_manager(engine, actor) {
        return refused("not_a_manager", "Only someone cleared for the whole model can roll back models.");
    }
    let Ok(Some(row)) = engine.client.query_opt(
        "SELECT name, endpoint_name, promoted_job, state FROM sepia.ft_models WHERE id = $1",
        &[&model_id],
    ) else {
        return refused("not_found", "There's no registered model with that id.");
    };
    let name: String = row.get(0);
    let Some(endpoint_name) = row.get::<_, Option<String>>(1) else {
        return refused("not_served", "This model has no endpoint to roll back to.");
    };
    let stored_job: Option<String> = row.get(2);
    let state: String = row.get(3);
    let target_job = body["job"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(stored_job.as_deref())
        .unwrap_or("copilot")
        .to_string();

    // If this model is currently live and the caller rolls it back, remove from ai_endpoints.jobs and restore
    // the most recent retired model on that job (if any).
    if state == "live" {
        let _ = engine
            .client
            .execute("UPDATE sepia.ai_endpoints SET tier_jobs = array_remove(tier_jobs, $1) WHERE name = $2", &[&target_job, &endpoint_name]);
        let _ = engine
            .client
            .execute("UPDATE sepia.ft_models SET state = 'rolled_back' WHERE id = $1", &[&model_id]);

        let previous = engine
            .client
            .query_opt(
                "SELECT id, name, endpoint_name FROM sepia.ft_models
                 WHERE promoted_job = $1 AND state = 'retired' AND endpoint_name IS NOT NULL
                 ORDER BY promoted_at DESC NULLS LAST, id DESC LIMIT 1",
                &[&target_job],
            )
            .ok()
            .flatten();

        let restored = if let Some(prev) = previous {
            let prev_id: i64 = prev.get(0);
            let prev_name: String = prev.get(1);
            let prev_ep: String = prev.get(2);
            let _ = sepia_gateway::assign(&mut engine.client, &target_job, &prev_ep);
            let _ = engine
                .client
                .execute("UPDATE sepia.ft_models SET state = 'live', promoted_at = now() WHERE id = $1", &[&prev_id]);
            Some(json!({ "id": prev_id, "name": prev_name, "endpoint": prev_ep }))
        } else {
            None
        };

        let rolled = json!({ "rolled_back": model_id, "job": target_job, "restored": restored });
        if engine.log_line(actor, "rollback_ft_model", &rolled, "ok").is_err() {
            return Engine::not_recorded();
        }

        return json!({
            "ok": true,
            "rolled_back": model_id,
            "job": target_job,
            "restored": restored,
        });
    }

    // Otherwise, restore this specific retired model to live on `target_job`.
    let _ = engine.client.execute(
        "UPDATE sepia.ft_models SET state = 'retired' WHERE promoted_job = $1 AND state = 'live' AND id <> $2",
        &[&target_job, &model_id],
    );
    if let Err(why) = sepia_gateway::assign(&mut engine.client, &target_job, &endpoint_name) {
        return refused("assign_failed", why);
    }
    let _ = engine.client.execute(
        "UPDATE sepia.ft_models SET state = 'live', promoted_job = $2, promoted_at = now() WHERE id = $1",
        &[&model_id, &target_job],
    );

    let rolled = json!({ "restored_id": model_id, "name": name, "endpoint": endpoint_name, "job": target_job });
    if engine.log_line(actor, "rollback_ft_model", &rolled, "ok").is_err() {
        return Engine::not_recorded();
    }

    json!({
        "ok": true,
        "restored": { "id": model_id, "name": name, "endpoint": endpoint_name },
        "job": target_job,
    })
}

/// Clearance-tiered adapter routing for shared jobs (such as `copilot`):
/// Picks the highest-clearance tiered adapter bound to `job` in `sepia.ai_endpoints.tier_jobs` that `actor`
/// is cleared to use (`actor.clearance >= trained_level` and `trained_compartments ⊆ actor.compartments`).
/// Falls back to the job's default untuned endpoint from `sepia_gateway::for_job` when no adapter fits.
pub fn resolve_endpoint(engine: &mut Engine<'_>, actor: &Actor, job: &str) -> Result<Option<Endpoint>, String> {
    let levels = engine.compiled.ontology.levels.clone();
    let tier_names: Vec<String> = engine
        .client
        .query("SELECT name FROM sepia.ai_endpoints WHERE $1 = ANY(tier_jobs)", &[&job])
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.get(0))
        .collect();

    let mut best: Option<(usize, usize, Endpoint)> = None;
    for ep_name in tier_names {
        let Ok(Some(ep)) = sepia_gateway::load(&mut engine.client, &levels, &ep_name) else {
            continue;
        };
        let level_ok = ep.trained_level.is_none_or(|min| actor.clearance.level >= min);
        let comps_ok = ep.trained_compartments.iter().all(|c| actor.clearance.compartments.contains(c));
        if !level_ok || !comps_ok {
            continue;
        }
        let rank_level = ep.trained_level.unwrap_or(0);
        let rank_comps = ep.trained_compartments.len();
        let better = best
            .as_ref()
            .is_none_or(|(bl, bc, _)| (rank_level, rank_comps) > (*bl, *bc));
        if better {
            best = Some((rank_level, rank_comps, ep));
        }
    }

    if let Some((_, _, ep)) = best {
        return Ok(Some(ep));
    }

    // Fall back to the job's assigned base endpoint (e.g., untuned model for under-cleared actors).
    let base = sepia_gateway::for_job(&mut engine.client, &levels, job)?;
    if let Some(ep) = base {
        let level_ok = ep.trained_level.is_none_or(|min| actor.clearance.level >= min);
        let comps_ok = ep.trained_compartments.iter().all(|c| actor.clearance.compartments.contains(c));
        if level_ok && comps_ok {
            return Ok(Some(ep));
        }
        // Keep base endpoint returned so `reason::run` emits the explicit `trained_above_clearance` refusal.
        return Ok(Some(ep));
    }
    Ok(None)
}
