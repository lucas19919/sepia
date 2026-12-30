//! One change for everything people ask of the model: what's asked while a change is open joins it, and a change whose
//! live model moved on is carried over to it, so nobody starts again.
//!
//! What joined is kept beside the change (`joined`), written by whoever asks while a draft may be running, and taken in
//! between runs. The words in it are read at their writer's clearance, as the change's own are.

use super::draft::{compile_draft, run_profile, try_draft};
use super::{Flags, Onboarding, given_sources, may_quote_values, store_problem};
use postgres::Client;
use sepia_ontology::{compile_full, read_dir};
use sepia_schema::carry::{Texts, carry};
use sepia_schema::review::{SHARED, parts_of};
use serde_json::{Map, Value, json};
use std::path::Path;

const WAITING: &str = "waiting";
const IN: &str = "in";
const DRAFTED: &str = "drafted";

fn entries(joined: &Value) -> impl Iterator<Item = &Value> {
    joined.as_array().into_iter().flatten()
}

/// What joined and is in the change, in the words it was asked in.
pub fn goals(joined: &Value) -> Vec<String> {
    entries(joined).filter(|e| e["state"] != WAITING).filter_map(|e| e["goal"].as_str()).map(str::to_string).collect()
}

/// What joined since the last draft, as the model drafting is told it.
pub fn since_last_draft(joined: &Value) -> Option<String> {
    let new: Vec<&Value> = entries(joined).filter(|e| e["state"] == IN).collect();
    if new.is_empty() {
        return None;
    }
    let asked: Vec<&str> = new.iter().filter_map(|e| e["goal"].as_str()).collect();
    let sources: Vec<String> = new
        .iter()
        .flat_map(|e| entries(&e["sources"]))
        .map(|s| format!("`{}` ({})", s["name"].as_str().unwrap_or_default(), s["connector"].as_str().unwrap_or_default()))
        .collect();
    let more = if sources.is_empty() { String::new() } else { format!(" It can read more sources for that now, which the profile holds too: {}. Add each to the bindings' `sources` to use it.", sources.join(", ")) };
    Some(format!(
        "The firm asked for more since: {}{more}\n\nExtend the draft for that, and keep what's in it unless this needs it changed. Something a new source also holds, such as the same customers, is the type that's there already with one more binding, matched by its `identity`, and not a second type.",
        asked.join("\n")
    ))
}

/// What a finished draft assumed, with what the draft before it did: nobody has checked those yet, and more joining
/// doesn't answer them.
pub fn still_assumed(joined: &Value, now: &Value) -> Value {
    let before = entries(joined).filter(|e| e["state"] == IN).find_map(|e| e["before"]["guesses"].as_array()).cloned().unwrap_or_default();
    let mut all: Vec<Value> = Vec::new();
    for guess in before.iter().chain(entries(now)) {
        if !all.contains(guess) {
            all.push(guess.clone());
        }
    }
    Value::Array(all)
}

/// Marks what a finished draft covers. It can't be left out after that, only changed.
pub fn covered(client: &mut Client, job: &mut Onboarding) -> Result<(), String> {
    let mut all: Vec<Value> = entries(&job.joined).cloned().collect();
    for entry in all.iter_mut().filter(|e| e["state"] == IN) {
        entry["state"] = json!(DRAFTED);
        entry["before"] = Value::Null;
    }
    // Something may have joined while it was drafted, so only what this run knew of is marked.
    let known = all.len() as i32;
    client
        .execute(
            "UPDATE sepia.onboardings SET joined = $2::jsonb || COALESCE((SELECT jsonb_agg(e ORDER BY n) FROM jsonb_array_elements(joined) WITH ORDINALITY AS t(e, n) WHERE n > $3), '[]'::jsonb) WHERE name = $1",
            &[&job.name, &Value::Array(all.clone()), &(known as i64)],
        )
        .map_err(store_problem)?;
    job.joined = Value::Array(all);
    Ok(())
}

/// Adds something to an open change: `--goal`, and any `--source`. The change takes it in at once, so it's profiled and
/// drafted next.
pub(super) fn join(client: &mut Client, job: &mut Onboarding, flags: &Flags) -> Result<Value, String> {
    let goal = flags.needed("goal")?;
    let sources = given_sources(flags)?;
    if let Some(taken) = sources.iter().find(|s| job.sources.iter().any(|(n, _)| s["name"] == n.as_str())) {
        return Err(format!("This change already reads a source called `{}`.", taken["name"].as_str().unwrap_or_default()));
    }
    let entry = json!([{ "goal": goal.trim(), "sources": sources, "profiles": [], "by": flags.one("by"), "state": WAITING }]);
    client.execute("UPDATE sepia.onboardings SET joined = joined || $2::jsonb WHERE name = $1", &[&job.name, &entry]).map_err(store_problem)?;
    take_in(client, job, flags.one("from").as_deref().map(Path::new))
}

/// Takes what's waiting into the change: its sources, and what to draft for. The draft as it was is kept, so what joined
/// can be left out again while it isn't drafted.
pub fn take_in(client: &mut Client, job: &mut Onboarding, live: Option<&Path>) -> Result<Value, String> {
    if job.starts_from_live() && !matches!(job.seed["kind"].as_str(), Some("grow")) {
        return Err("Only a change that grows the model takes more in.".to_string());
    }
    let mut txn = client.transaction().map_err(store_problem)?;
    let joined: Value = txn.query_one("SELECT joined FROM sepia.onboardings WHERE name = $1 FOR UPDATE", &[&job.name]).map_err(store_problem)?.get(0);
    let mut all: Vec<Value> = entries(&joined).cloned().collect();
    let open = all.iter().any(|e| e["state"] == IN);
    let mut taken = 0;
    for entry in all.iter_mut().filter(|e| e["state"] == WAITING) {
        if taken == 0 && !open && job.state == "drafted" {
            entry["before"] = json!({
                "ontology": job.ontology, "bindings": job.bindings, "version": job.version, "trial": job.trial, "summary": job.summary,
                "guesses": job.guesses, "saw_values": job.draft_saw_values, "seed": job.seed, "sources": job.sources_json(),
            });
        }
        // One it reads already isn't added twice.
        let new: Vec<Value> = entries(&entry["sources"]).filter(|s| !job.sources.iter().any(|(n, _)| s["name"] == n.as_str())).cloned().collect();
        entry["sources"] = Value::Array(new);
        for source in entries(&entry["sources"]) {
            let name = source["name"].as_str().unwrap_or_default().to_string();
            job.sources.push((name.clone(), source["connector"].as_str().unwrap_or_default().to_string()));
            if let Some(tables) = source["tables"].as_array() {
                job.tables.insert(name, tables.iter().filter_map(Value::as_str).map(str::to_string).collect());
            }
        }
        if job.starts_from_live() {
            for (key, given) in [("added_sources", &entry["sources"]), ("connectors", &entry["profiles"])] {
                let mut list = job.seed[key].as_array().cloned().unwrap_or_default();
                list.extend(entries(given).cloned());
                job.seed[key] = Value::Array(list);
            }
        }
        entry["state"] = json!(IN);
        taken += 1;
    }
    if taken == 0 {
        return Ok(json!({ "joined": 0, "state": job.state }));
    }
    job.joined = Value::Array(all);
    txn.execute("UPDATE sepia.onboardings SET joined = $2, sources = $3 WHERE name = $1", &[&job.name, &job.joined, &job.sources_json()]).map_err(store_problem)?;
    txn.commit().map_err(store_problem)?;
    // It's read and drafted again anyway, so this is when it moves to the live model as it is now.
    if let Some(dir) = live {
        carry_over(client, job, dir)?;
    }
    job.state = "connected".to_string();
    job.save(client)?;
    Ok(json!({ "joined": taken, "state": job.state, "sources": job.sources_json() }))
}

/// Leaves out what joined and isn't drafted yet, such as a source that couldn't be read. A draft that was ready before
/// it joined is ready again, exactly as it was.
pub fn leave_out(client: &mut Client, job: &mut Onboarding) -> Result<Value, String> {
    let all: Vec<Value> = entries(&job.joined).cloned().collect();
    let (kept, out): (Vec<Value>, Vec<Value>) = all.into_iter().partition(|e| e["state"] == DRAFTED);
    if out.is_empty() {
        return Err("Nothing joined this change since it was drafted, so there's nothing to leave out. Ask for changes instead.".to_string());
    }
    let named: Vec<String> = out.iter().flat_map(|e| entries(&e["sources"])).filter_map(|s| s["name"].as_str()).map(str::to_string).collect();
    match out.iter().map(|e| &e["before"]).find(|b| b.is_object()) {
        Some(before) => {
            let text = |key: &str| before[key].as_str().unwrap_or_default().to_string();
            job.ontology = text("ontology");
            job.bindings = text("bindings");
            job.version = before["version"].as_str().map(str::to_string);
            job.trial = before["trial"].clone();
            job.summary = text("summary");
            job.guesses = before["guesses"].clone();
            job.draft_saw_values |= before["saw_values"] == true;
            job.seed = before["seed"].clone();
            job.set_sources(&before["sources"]);
            job.state = "drafted".to_string();
        }
        None => {
            job.sources.retain(|(name, _)| !named.contains(name));
            job.tables.retain(|name, _| !named.contains(name));
            for key in ["added_sources", "connectors"] {
                if let Some(list) = job.seed[key].as_array_mut() {
                    list.retain(|s| !named.iter().any(|n| s["name"] == n.as_str() || s[0] == n.as_str()));
                }
            }
            job.state = "connected".to_string();
        }
    }
    job.joined = Value::Array(kept);
    client.execute("UPDATE sepia.onboardings SET joined = $2, sources = $3 WHERE name = $1", &[&job.name, &job.joined, &job.sources_json()]).map_err(store_problem)?;
    job.save(client)?;
    Ok(json!({ "state": job.state, "left_out": out.len(), "sources": named }))
}

/// What carrying a change over found: whether the live model had moved, and the parts both had changed.
pub struct Moved {
    pub moved: bool,
    pub both: Vec<String>,
}

/// Puts a change on top of the model that's live now, if it started from an earlier one. What people approved, here or
/// for the live model, stays approved where it's still exactly that. Only its text moves: it isn't tried again here.
fn carry_over(client: &mut Client, job: &mut Onboarding, dir: &Path) -> Result<Moved, String> {
    let still = Moved { moved: false, both: Vec::new() };
    let Ok(live) = read_dir(dir) else { return Ok(still) };
    let Ok(compiled) = compile_full(&live) else { return Err(format!("The live model in {} doesn't compile, so a change can't be put on top of it.", dir.display())) };
    if job.seed["version"].as_str() == Some(compiled.version.as_str()) || (!job.starts_from_live() && compiled.ontology.object_types.is_empty()) {
        return Ok(still);
    }
    if compiled.ontology.levels != job.levels {
        return Err("The live model's levels aren't this change's, so it can't be put on top of it. Start again from the live model.".to_string());
    }
    let live_bindings = live.bindings.clone().unwrap_or_default();
    let (was_ontology, was_bindings) = (job.seed["ontology"].as_str().unwrap_or_default().to_string(), job.seed["bindings"].as_str().unwrap_or_default().to_string());
    let base = job.starts_from_live().then_some(Texts { ontology: &was_ontology, bindings: &was_bindings });
    let now = Texts { ontology: &live.ontology, bindings: &live_bindings };
    // One not drafted yet is the model it started from, or nothing.
    let nothing_drafted = job.ontology.trim().is_empty();
    let before: Vec<(String, String)> = if nothing_drafted { Vec::new() } else { parts_of(&job.ontology, &job.bindings)? };
    let (ontology, bindings, both, shared_joined) = if nothing_drafted {
        (live.ontology.clone(), live_bindings.clone(), Vec::new(), false)
    } else {
        let carried = carry(base, now, Texts { ontology: &job.ontology, bindings: &job.bindings })?;
        (carried.ontology, carried.bindings, carried.both, carried.shared_joined)
    };

    let review: Value = std::fs::read_to_string(dir.join("review.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let after = parts_of(&ontology, &bindings)?;
    let hash_now = |part: &str| after.iter().find(|(p, _)| p == part).map(|(_, h)| h.clone());
    let mut approvals: Vec<(String, String, String, Option<String>)> = review["reviewed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| Some((e["part"].as_str()?.to_string(), e["hash"].as_str()?.to_string(), e["by"].as_str()?.to_string(), Some(compiled.version.clone()))))
        .filter(|(part, hash, _, _)| hash_now(part).as_ref() == Some(hash))
        .collect();
    // What the types share holds what both added, each of which somebody approved, so together they're approved too.
    if shared_joined
        && let Some(hash) = hash_now(SHARED)
        && review["reviewed"].as_array().into_iter().flatten().any(|e| e["part"] == SHARED)
        && let Some((_, was)) = before.iter().find(|(p, _)| p == SHARED)
        && let Some(row) = client.query_opt("SELECT reviewed_by, carried_from FROM sepia.onboarding_reviews WHERE name = $1 AND part = $2 AND hash = $3", &[&job.name, &SHARED, was]).map_err(store_problem)?
    {
        approvals.push((SHARED.to_string(), hash, row.get(0), row.get(1)));
    }

    let live_parts: Map<String, Value> = parts_of(&live.ontology, &live_bindings)?.into_iter().map(|(part, hash)| (part, json!(hash))).collect();
    let live_sources: Vec<(String, String)> = compiled.bindings.iter().flat_map(|b| &b.sources).map(|(n, s)| (n.clone(), s.connector.clone())).collect();
    let added: Vec<Value> = if job.starts_from_live() { entries(&job.seed["added_sources"]).cloned().collect() } else { entries(&job.sources_json()).cloned().collect() };
    let added: Vec<Value> = added.into_iter().filter(|s| !live_sources.iter().any(|(n, _)| s["name"] == n.as_str())).collect();
    // The live model's profiles of other systems, and those given for the sources this change adds.
    let mut connectors: Vec<Value> = live.connectors.iter().map(|(system, text)| json!([system, text])).collect();
    connectors.extend(entries(&job.seed["connectors"]).filter(|c| added.iter().any(|s| s["name"] == c[0]) && !live.connectors.iter().any(|(n, _)| c[0] == n.as_str())).cloned());
    let live_goal = review["goal"].as_str().map(str::to_string);
    if job.seed.is_null() {
        job.seed = json!({ "kind": "grow", "wanted": job.goal, "failed": null });
    }
    for (key, value) in [
        ("version", json!(compiled.version)),
        ("live_goal", json!(live_goal)),
        ("parts", Value::Object(live_parts)),
        ("ontology", json!(live.ontology)),
        ("bindings", json!(live_bindings)),
        ("connectors", Value::Array(connectors)),
        ("added_sources", Value::Array(added.clone())),
    ] {
        job.seed[key] = value;
    }
    job.sources = live_sources;
    job.sources.extend(added.iter().map(|s| (s["name"].as_str().unwrap_or_default().to_string(), s["connector"].as_str().unwrap_or_default().to_string())));
    let names: Vec<String> = job.sources.iter().map(|(n, _)| n.clone()).collect();
    job.tables.retain(|name, _| names.contains(name));
    job.ontology = ontology;
    job.bindings = bindings;
    job.version = None;
    job.draft_saw_values |= may_quote_values(client, &review);

    let mut txn = client.transaction().map_err(store_problem)?;
    for (part, hash, by, from) in &approvals {
        txn.execute(
            "INSERT INTO sepia.onboarding_reviews (name, part, hash, reviewed_by, carried_from) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (name, part) DO UPDATE SET hash = EXCLUDED.hash, reviewed_by = EXCLUDED.reviewed_by, carried_from = EXCLUDED.carried_from, reviewed_at = now()
             WHERE onboarding_reviews.hash <> EXCLUDED.hash",
            &[&job.name, part, hash, by, from],
        )
        .map_err(store_problem)?;
    }
    txn.execute("UPDATE sepia.onboardings SET sources = $2 WHERE name = $1", &[&job.name, &job.sources_json()]).map_err(store_problem)?;
    txn.commit().map_err(store_problem)?;
    Ok(Moved { moved: true, both })
}

/// Makes a finished draft one that can be published over the model that's live now: carried over to it, compiled, and
/// tried again where both had changed the same part. Refuses, with the change kept as it now is, when a person or the
/// drafting model has to look first.
pub fn bring_up_to_date(client: &mut Client, job: &mut Onboarding, dir: &Path) -> Result<(), String> {
    let loads_nothing = job.trial["loads_nothing"] == true;
    let trial = job.trial.clone();
    let moved = carry_over(client, job, dir)?;
    if !moved.moved {
        return Ok(());
    }
    // Each part that only one of the two changed was tried with the one that changed it, and what a watch or a type of
    // Sepia's own adds reads no source, so those need no trial.
    let mut outcome = if loads_nothing || moved.both.is_empty() { compile_draft(job) } else { try_draft(client, job) };
    if (loads_nothing || moved.both.is_empty()) && job.compiled_ok() {
        job.trial = trial;
    } else if entries(&outcome["problems"]).any(|p| p["code"] == "table_missing") {
        // The live model reads a source this change never did, so it's read now.
        run_profile(client, job)?;
        job.state = "drafted".to_string();
        outcome = try_draft(client, job);
    }
    if !job.compiled_ok() || job.trial.is_null() {
        let what: Vec<String> = outcome["errors"].as_array().or(outcome["problems"].as_array()).into_iter().flatten().take(10).filter_map(|e| Some(format!("{}: {}", e["at"].as_str()?, e["message"].as_str()?))).collect();
        job.notes = Some(format!("sepia: The live model changed since this was drafted, and the two don't fit together yet. {}", what.join(" ")).trim().to_string());
        job.state = "changes_requested".to_string();
        job.save(client)?;
        return Err("The live model changed since this was drafted, and the two don't fit together yet, so it needs drafting again. Everything in it is kept.".to_string());
    }
    job.save(client)?;
    if !moved.both.is_empty() {
        return Err(format!("Someone else published changes to {} since this was drafted. Both are in this change now, so look at those again, then publish.", said_parts(&moved.both)));
    }
    Ok(())
}

/// Parts by name, as a person reads them.
pub(super) fn said_parts(parts: &[String]) -> String {
    let names: Vec<String> = parts.iter().map(|p| if p == SHARED { "what the types share".to_string() } else { p.clone() }).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.join(""),
    }
}
