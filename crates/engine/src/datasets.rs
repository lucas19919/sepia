//! Guarded Fine-Tune Dataset Export (Fine-Tune Studio Phase 1):
//!
//! Exports cleared agent and copilot sessions into frozen, deterministic OpenAI chat JSONL (SFT)
//! or preference JSONL (DPO) with a SHA-256 manifest and computed `(trained_level, trained_compartments)`:
//! - Enforces caller clearance and live `may_read_again` (`still_readable` + `nothing_raised_since`)
//!   so records or properties whose clearance was raised after the session ran are never exported.
//! - Strips values of columns flagged `sensitive` in profiler metadata (`sepia.onboardings.profile`)
//!   plus standard PII/credential keys and optional caller-specified `strip_fields`.
//! - Reconstructs the exact growing toolset per assistant turn (matching the dynamic tool expansion).
//! - Records every export in `sepia.audit`.

use crate::actors::Actor;
use crate::engine::Engine;
use crate::reason;
use crate::toolset;
use sepia_ontology::check::Need;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;

const DEFAULT_LIMIT: usize = 500;
const MAX_LIMIT: usize = 5000;

const DEFAULT_SENSITIVE_KEYS: &[&str] = &[
    "email",
    "e_mail",
    "email_address",
    "phone",
    "phone_number",
    "mobile",
    "iban",
    "bank_account",
    "account_number",
    "routing_number",
    "ssn",
    "social_security",
    "tax_id",
    "vat_id",
    "passport",
    "national_id",
    "credit_card",
    "card_number",
    "password",
    "secret",
    "token",
    "api_key",
    "birth_date",
    "date_of_birth",
    "dob",
    "street",
    "home_address",
];

fn refused(code: &str, message: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into() })
}

fn is_manager(engine: &Engine<'_>, actor: &Actor) -> bool {
    actor.kind == "person"
        && actor.via.is_none()
        && actor.clearance.level + 1 == engine.compiled.ontology.levels.len()
        && engine.compiled.ontology.compartments.iter().all(|c| actor.clearance.compartments.contains(c))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Collects sensitive field names from the latest profiler metadata (`sepia.onboardings.profile`),
/// mapped bindings properties, built-in PII/credential keys, and caller-supplied `strip_fields`.
fn sensitive_field_names(engine: &mut Engine<'_>, extra: &[String]) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = DEFAULT_SENSITIVE_KEYS.iter().map(|s| s.to_string()).collect();
    for field in extra {
        let trimmed = field.trim().to_ascii_lowercase();
        if !trimmed.is_empty() {
            names.insert(trimmed);
        }
    }

    // Pull any column marked `sensitive` from onboarding profiles and map through live bindings.
    let profiles = engine
        .client
        .query(
            "SELECT profile FROM sepia.onboardings WHERE profile IS NOT NULL ORDER BY changed_at DESC LIMIT 5",
            &[],
        )
        .unwrap_or_default();

    let mut sensitive_cols: BTreeSet<String> = BTreeSet::new();
    for row in profiles {
        let profile: Value = row.get(0);
        for table in profile["tables"].as_array().into_iter().flatten() {
            for col in table["columns"].as_array().into_iter().flatten() {
                if col.get("sensitive").is_some_and(|v| !v.is_null() && *v != Value::Bool(false))
                    && let Some(col_name) = col["name"].as_str()
                {
                    let lc = col_name.to_ascii_lowercase();
                    sensitive_cols.insert(lc.clone());
                    names.insert(lc);
                }
            }
        }
    }

    if !sensitive_cols.is_empty()
        && let Some(bindings) = engine.compiled.bindings.as_ref()
    {
        for binding in &bindings.bindings {
            for (prop, bound) in &binding.columns {
                let matches_from = bound
                    .from
                    .as_deref()
                    .is_some_and(|col| sensitive_cols.contains(&col.to_ascii_lowercase()));
                let matches_sql = bound
                    .sql
                    .as_deref()
                    .is_some_and(|sql| {
                        let lc = sql.to_ascii_lowercase();
                        sensitive_cols.iter().any(|col| lc.contains(col))
                    });
                if matches_from || matches_sql {
                    names.insert(prop.to_ascii_lowercase());
                }
            }
        }
    }

    names
}

fn is_sensitive_key(key: &str, sensitive: &BTreeSet<String>) -> bool {
    let lc = key.to_ascii_lowercase();
    if sensitive.contains(&lc) {
        return true;
    }
    sensitive.iter().any(|s| s.len() >= 4 && (lc.ends_with(&format!("_{s}")) || lc.starts_with(&format!("{s}_"))))
}

/// Recursively replaces values under sensitive keys with `[REDACTED]`, including JSON strings
/// embedded inside `role: "tool"` message contents.
fn scrub_value(value: &Value, sensitive: &BTreeSet<String>, redacted: &mut usize) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if is_sensitive_key(k, sensitive) && !v.is_null() && !matches!(v, Value::Object(_) | Value::Array(_)) {
                    *redacted += 1;
                    out.insert(k.clone(), Value::String("[REDACTED]".to_string()));
                } else {
                    out.insert(k.clone(), scrub_value(v, sensitive, redacted));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|i| scrub_value(i, sensitive, redacted)).collect()),
        Value::String(s) => {
            let trimmed = s.trim();
            let looks_json = (trimmed.starts_with('{') && trimmed.ends_with('}'))
                || (trimmed.starts_with('[') && trimmed.ends_with(']'));
            if looks_json && let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                let before = *redacted;
                let cleaned = scrub_value(&parsed, sensitive, redacted);
                if *redacted > before {
                    return Value::String(cleaned.to_string());
                }
            }
            Value::String(s.clone())
        }
        other => other.clone(),
    }
}

struct SessionRow {
    id: i64,
    kind: String,
    actor_id: String,
    endpoint: String,
    level_cap: i32,
    compartments: Vec<String>,
}

struct SignalSummary {
    has_right: bool,
    has_wrong: bool,
    wrong_notes: Vec<String>,
    has_pinned_widget: bool,
    has_approved_run: bool,
    has_declined_run: bool,
    decline_notes: Vec<String>,
    max_writer_level: i32,
    writer_compartments: BTreeSet<String>,
}

fn load_signals(engine: &mut Engine<'_>, export_actor: &Actor, session_id: i64) -> SignalSummary {
    let mut summary = SignalSummary {
        has_right: false,
        has_wrong: false,
        wrong_notes: Vec::new(),
        has_pinned_widget: false,
        has_approved_run: false,
        has_declined_run: false,
        decline_notes: Vec::new(),
        max_writer_level: 0,
        writer_compartments: BTreeSet::new(),
    };

    // 1. Copilot / session feedback rows within export clearance.
    if let Ok(rows) = engine.client.query(
        "SELECT rating, note, writer_level, writer_compartments
         FROM sepia.session_feedback
         WHERE session_id = $1
         ORDER BY id",
        &[&session_id],
    ) {
        for r in rows {
            let rating: String = r.get(0);
            let note: String = r.get(1);
            let w_level: i32 = r.get(2);
            let w_comps: Vec<String> = r.get(3);
            let need = Need { level: w_level.max(0) as usize, compartments: w_comps.iter().cloned().collect() };
            if !export_actor.clearance.covers(&need) {
                continue;
            }
            summary.max_writer_level = summary.max_writer_level.max(w_level);
            for c in w_comps {
                summary.writer_compartments.insert(c);
            }
            if rating == "right" {
                summary.has_right = true;
            } else if rating == "wrong" {
                summary.has_wrong = true;
                if !note.trim().is_empty() {
                    summary.wrong_notes.push(note);
                }
            }
        }
    }

    // 2. Pinned dashboard widget provenance (`widgets.session_id`).
    if let Ok(row) = engine.client.query_one(
        "SELECT EXISTS (SELECT 1 FROM sepia.widgets WHERE session_id = $1)",
        &[&session_id],
    ) {
        summary.has_pinned_widget = row.get(0);
    }

    // 3. Agent action runs & human approval decisions tied to this session.
    if let Ok(rows) = engine.client.query(
        "SELECT r.id, r.state, a.decision, a.note, a.writer_level, a.writer_compartments
         FROM sepia.runs r
         LEFT JOIN sepia.approvals a ON a.run_id = r.id
         WHERE r.session_id = $1
         ORDER BY r.id",
        &[&session_id],
    ) {
        for r in rows {
            let state: String = r.get(1);
            let decision: Option<String> = r.get(2);
            let note: Option<String> = r.get(3);
            let w_level: Option<i32> = r.get(4);
            let w_comps: Option<Vec<String>> = r.get(5);

            if state == "done" {
                summary.has_approved_run = true;
            } else if state == "declined" || state == "rejected" {
                summary.has_declined_run = true;
            }

            if let Some(dec) = decision {
                let wl = w_level.unwrap_or(0);
                let wc = w_comps.unwrap_or_default();
                let need = Need { level: wl.max(0) as usize, compartments: wc.iter().cloned().collect() };
                if !export_actor.clearance.covers(&need) {
                    continue;
                }
                summary.max_writer_level = summary.max_writer_level.max(wl);
                for c in wc {
                    summary.writer_compartments.insert(c);
                }
                if dec == "approved" {
                    summary.has_approved_run = true;
                } else if dec == "declined" {
                    summary.has_declined_run = true;
                    if let Some(n) = note.filter(|s| !s.trim().is_empty()) {
                        summary.decline_notes.push(n);
                    }
                }
            }
        }
    }

    summary
}

/// Reconstructs a session's scrubbed messages AND per-assistant-turn growing toolsets.
fn build_trace(
    engine: &mut Engine<'_>,
    session: &SessionRow,
    sensitive: &BTreeSet<String>,
    redacted: &mut usize,
) -> Option<(Vec<Value>, Vec<Value>, Vec<Value>)> {
    let rows = engine
        .client
        .query(
            "SELECT message, tool, args, result FROM sepia.session_steps WHERE session_id = $1 ORDER BY n",
            &[&session.id],
        )
        .ok()?;
    if rows.is_empty() {
        return None;
    }

    let is_copilot = session.kind == "copilot";
    let session_actor = Actor {
        id: session.actor_id.clone(),
        kind: if is_copilot { "person".to_string() } else { "agent".to_string() },
        clearance: Need {
            level: session.level_cap.max(0) as usize,
            compartments: session.compartments.iter().cloned().collect(),
        },
        works_for: None,
        via: Some(format!("session:{}", session.id)),
    };

    let mut known: Vec<String> = Vec::new();
    let mut messages: Vec<Value> = Vec::with_capacity(rows.len());
    let mut turn_tools: Vec<Value> = Vec::new();
    let mut assistant_turn = 0usize;

    for row in rows {
        let raw_msg: Value = row.get(0);
        let tool_name: Option<String> = row.get(1);
        let tool_args: Option<Value> = row.get(2);
        let tool_result: Option<Value> = row.get(3);

        if raw_msg["role"].as_str() == Some("assistant") {
            let active_tools = reason::tools_for(engine, &session_actor, &known, is_copilot);
            turn_tools.push(json!({
                "turn": assistant_turn,
                "known_types": known,
                "tools": active_tools,
            }));
            assistant_turn += 1;
        }

        messages.push(scrub_value(&raw_msg, sensitive, redacted));

        if let (Some(t), Some(a), Some(res)) = (tool_name, tool_args, tool_result) {
            for ty in toolset::discovered(engine, &session_actor, &t, &a, &res) {
                if !known.contains(&ty) {
                    known.push(ty);
                }
            }
        }
    }

    let final_tools = reason::tools_for(engine, &session_actor, &known, is_copilot);
    Some((messages, final_tools, turn_tools))
}

/// Exports a clearance-checked, sensitive-stripped, tool-turn-faithful fine-tuning dataset.
///
/// Body parameters:
/// - `job`: `"all"` (default), `"copilot"`, `"agent"`, or `"agent:<id>"`
/// - `format`: `"sft"` (default) or `"dpo"`
/// - `level`: optional clearance cap (must be <= caller's clearance)
/// - `compartments`: optional list of compartments (must be subset of caller's compartments)
/// - `since`: optional ISO timestamp string
/// - `limit`: max sessions to inspect (1..=5000, default 500)
/// - `include_unrated`: bool (default `false`; include unrated `answered` sessions without negative signals)
/// - `strip_fields`: optional extra field names to redact
pub fn export(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Only a person can export a training dataset.");
    }

    let levels = engine.compiled.ontology.levels.clone();
    let job = body["job"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("all");
    let format = body["format"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("sft");
    if format != "sft" && format != "dpo" {
        return refused("bad_format", "`format` must be `sft` or `dpo`.");
    }

    // Resolve requested export clearance cap, never exceeding caller's clearance.
    let requested_level = match body["level"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => match levels.iter().position(|l| l == name) {
            Some(idx) => {
                if idx > actor.clearance.level {
                    return refused(
                        "clearance_exceeded",
                        format!("You can't export at `{name}`, which is above your own clearance."),
                    );
                }
                idx
            }
            None => return refused("unknown_level", format!("There's no clearance level called `{name}`.")),
        },
        None => actor.clearance.level,
    };

    let requested_comps: BTreeSet<String> = match body.get("compartments").and_then(Value::as_array) {
        Some(list) => {
            let mut set = BTreeSet::new();
            for item in list {
                let Some(c) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                    continue;
                };
                if !actor.clearance.compartments.contains(c) {
                    return refused(
                        "clearance_exceeded",
                        format!("You can't export compartment `{c}`, which you aren't cleared for."),
                    );
                }
                set.insert(c.to_string());
            }
            set
        }
        None => actor.clearance.compartments.clone(),
    };

    let mut export_actor = actor.clone();
    export_actor.clearance = Need { level: requested_level, compartments: requested_comps };

    let manager = is_manager(engine, actor);
    let include_unrated = body["include_unrated"].as_bool().unwrap_or(false);
    let limit = body["limit"].as_u64().map(|n| n as usize).unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as i64;
    let since = body["since"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let extra_strip: Vec<String> = body["strip_fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();

    let (kind_filter, actor_filter): (Option<&str>, Option<&str>) = if job == "all" {
        (None, None)
    } else if job == "copilot" {
        (Some("copilot"), None)
    } else if job == "agent" {
        (Some("agent"), None)
    } else if let Some(agent_id) = job.strip_prefix("agent:").filter(|s| !s.is_empty()) {
        (Some("agent"), Some(agent_id))
    } else {
        return refused("bad_job", "`job` must be `all`, `copilot`, `agent`, or `agent:<id>`.");
    };

    let Ok(rows) = engine.client.query(
        "SELECT id, kind, actor_id, endpoint, level_cap, compartments
         FROM sepia.sessions
         WHERE state = 'answered'
           AND ($1::text IS NULL OR kind = $1)
           AND ($2::text IS NULL OR actor_id = $2)
           AND ($3::text IS NULL OR started_at >= $3::timestamptz)
         ORDER BY id ASC
         LIMIT $4",
        &[&kind_filter, &actor_filter, &since, &limit],
    ) else {
        return refused("store_failed", "Couldn't read sessions for dataset export.");
    };

    let sessions: Vec<SessionRow> = rows
        .into_iter()
        .map(|r| SessionRow {
            id: r.get(0),
            kind: r.get(1),
            actor_id: r.get(2),
            endpoint: r.get(3),
            level_cap: r.get(4),
            compartments: r.get(5),
        })
        .collect();

    let sensitive = sensitive_field_names(engine, &extra_strip);
    let mut excluded_by_clearance = 0usize;
    let mut redacted_values = 0usize;
    let mut max_level: Option<usize> = None;
    let mut used_compartments: BTreeSet<String> = BTreeSet::new();

    let mut sft_records: Vec<Value> = Vec::new();
    let mut positives_by_key: Vec<(String, Value)> = Vec::new();
    let mut negatives: Vec<(String, Value, Vec<String>, usize, BTreeSet<String>)> = Vec::new();

    for s in &sessions {
        // Private copilot sessions belong to their owner unless caller is a full manager, and nobody else is told how
        // many there are.
        if s.kind == "copilot" && s.actor_id != actor.id && !manager {
            continue;
        }
        // An agent's sessions hold its task and everything it was asked, so they're exported only to someone who may
        // see the agent itself, as its page is (`agents::may_see`), and they aren't counted for anyone else.
        if s.kind == "agent" {
            let seen = crate::actors::current(&mut engine.client, &engine.compiled.ontology, &s.actor_id).is_ok_and(|agent| crate::agents::may_see(actor, &agent));
            if !seen {
                continue;
            }
        }
        // Live clearance & model-raise re-check (both record levels and property clearances).
        if !reason::may_read_again(engine, &export_actor, s.id, s.level_cap, s.compartments.clone()) {
            excluded_by_clearance += 1;
            continue;
        }

        let signals = load_signals(engine, &export_actor, s.id);
        let is_positive = match s.kind.as_str() {
            "agent" => !signals.has_declined_run && !signals.has_wrong && (signals.has_approved_run || include_unrated),
            _ => !signals.has_wrong && (signals.has_right || signals.has_pinned_widget || include_unrated),
        };
        let is_negative = signals.has_wrong || signals.has_declined_run;

        if format == "sft" && !is_positive {
            continue;
        }
        if format == "dpo" && !is_positive && !is_negative {
            continue;
        }

        let Some((messages, final_tools, turn_tools)) = build_trace(engine, s, &sensitive, &mut redacted_values) else {
            continue;
        };

        let eff_lvl = (s.level_cap.max(signals.max_writer_level).max(0) as usize).min(levels.len().saturating_sub(1));
        let mut eff_comps: BTreeSet<String> = s.compartments.iter().cloned().collect();
        eff_comps.extend(signals.writer_compartments.iter().cloned());

        let record = json!({
            "messages": messages,
            "tools": final_tools,
            "turn_tools": turn_tools,
            "metadata": {
                "session_id": s.id,
                "kind": s.kind,
                "actor_id": s.actor_id,
                "endpoint": s.endpoint,
                "level": levels.get(eff_lvl).cloned().unwrap_or_default(),
                "compartments": eff_comps.iter().cloned().collect::<Vec<_>>(),
                "signals": {
                    "rated_right": signals.has_right,
                    "rated_wrong": signals.has_wrong,
                    "pinned_widget": signals.has_pinned_widget,
                    "approved_run": signals.has_approved_run,
                    "declined_run": signals.has_declined_run,
                },
            }
        });

        if format == "sft" {
            max_level = Some(max_level.map_or(eff_lvl, |cur| cur.max(eff_lvl)));
            used_compartments.extend(eff_comps);
            sft_records.push(record);
        } else {
            let pair_key = format!("{}:{}", s.kind, s.actor_id);
            if is_positive {
                positives_by_key.push((pair_key, record));
            } else if is_negative {
                let mut notes = signals.wrong_notes;
                notes.extend(signals.decline_notes);
                negatives.push((pair_key, record, notes, eff_lvl, eff_comps));
            }
        }
    }

    let exported_records: Vec<Value> = if format == "sft" {
        sft_records
    } else {
        let mut pairs = Vec::with_capacity(negatives.len());
        for (pair_key, neg_rec, notes, neg_lvl, neg_comps) in negatives {
            max_level = Some(max_level.map_or(neg_lvl, |cur| cur.max(neg_lvl)));
            used_compartments.extend(neg_comps);
            let chosen = positives_by_key.iter().find(|(k, _)| k == &pair_key).map(|(_, pos)| {
                if let Some(lvl_name) = pos["metadata"]["level"].as_str()
                    && let Some(idx) = levels.iter().position(|l| l == lvl_name)
                {
                    max_level = Some(max_level.map_or(idx, |cur| cur.max(idx)));
                }
                for c in pos["metadata"]["compartments"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    used_compartments.insert(c.to_string());
                }
                pos["messages"].clone()
            });
            let prompt: Vec<Value> = neg_rec["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .take_while(|m| m["role"].as_str() != Some("assistant"))
                .cloned()
                .collect();
            pairs.push(json!({
                "prompt": prompt,
                "chosen": chosen,
                "rejected": neg_rec["messages"],
                "critique": notes,
                "tools": neg_rec["tools"],
                "turn_tools": neg_rec["turn_tools"],
                "metadata": neg_rec["metadata"],
            }));
        }
        pairs
    };

    let lines: Vec<String> = exported_records.iter().map(|r| r.to_string()).collect();
    let payload = if lines.is_empty() { String::new() } else { format!("{}\n", lines.join("\n")) };
    let sha256 = sha256_hex(payload.as_bytes());
    let trained_level = max_level.and_then(|idx| levels.get(idx).cloned());
    let trained_compartments: Vec<String> = used_compartments.into_iter().collect();
    let model_version = engine.compiled.version.clone();
    let examples = exported_records.len();

    let manifest = json!({
        "format": format,
        "job": job,
        "model_version": model_version,
        "exported_by": actor.id,
        "examples": examples,
        "excluded_by_clearance": excluded_by_clearance,
        "redacted_values": redacted_values,
        "trained_level": trained_level,
        "trained_compartments": trained_compartments,
        "sha256": sha256,
    });

    let logged = engine.log_line(
        actor,
        "export_dataset",
        &json!({
            "job": job,
            "format": format,
            "examples": examples,
            "excluded_by_clearance": excluded_by_clearance,
            "trained_level": trained_level,
            "trained_compartments": trained_compartments,
            "sha256": sha256,
        }),
        "ok",
    );
    if logged.is_err() {
        return Engine::not_recorded();
    }

    json!({
        "ok": true,
        "manifest": manifest,
        "lines": lines,
    })
}

/// Writes `train.jsonl` (or `dpo.jsonl`) and `manifest.json` from an export result into `dir`.
pub fn write_bundle(dir: &Path, result: &Value) -> Result<(String, String), String> {
    if let Some(err) = result["error"].as_str() {
        return Err(format!("{err}: {}", result["message"].as_str().unwrap_or("")));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("couldn't create {}: {e}", dir.display()))?;
    let format = result["manifest"]["format"].as_str().unwrap_or("sft");
    let data_name = if format == "dpo" { "dpo.jsonl" } else { "train.jsonl" };
    let data_path = dir.join(data_name);
    let manifest_path = dir.join("manifest.json");

    let lines: Vec<&str> = result["lines"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let payload = if lines.is_empty() { String::new() } else { format!("{}\n", lines.join("\n")) };
    std::fs::write(&data_path, payload).map_err(|e| format!("couldn't write {}: {e}", data_path.display()))?;
    let manifest_text = serde_json::to_string_pretty(&result["manifest"]).map_err(|e| e.to_string())?;
    std::fs::write(&manifest_path, format!("{manifest_text}\n"))
        .map_err(|e| format!("couldn't write {}: {e}", manifest_path.display()))?;

    Ok((data_path.display().to_string(), manifest_path.display().to_string()))
}
