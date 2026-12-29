//! Changes to the model from Build: starting one from the live model, a file, a watch or a rollback, and taking it
//! through its steps.

use super::*;
use crate::{Actor, Engine};
use serde_json::{Value, json};

pub(super) fn onboard(command: &str, name: &str) -> Vec<String> {
    vec!["onboard".to_string(), command.to_string(), name.to_string()]
}

/// An onboarding's name, as the worker takes it. Anything else could be read as one of its flags.
pub(super) fn is_a_plain_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn no_such_onboarding() -> Value {
    refused("not_found", "There's no such onboarding.")
}

pub(super) fn refused_with_fix(code: &str, message: impl Into<String>, fix: &str) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix })
}

/// The next free name for a draft from the live model, such as `fix_3`. Only a number that fits counts, so a name
/// someone gave by hand can't stop it.
pub(super) fn next_name(engine: &mut Engine<'_>, prefix: &str) -> String {
    let pattern = format!("^{prefix}_([0-9]{{1,9}})$");
    let n: i64 = engine
        .client
        .query_one("SELECT COALESCE(max(substring(name FROM $1)::bigint), 0) + 1 FROM sepia.onboardings", &[&pattern])
        .map(|r| r.get(0))
        .unwrap_or(1);
    format!("{prefix}_{n}")
}

/// Starts a draft from the live model: to fix a sync that failed or rows waiting in quarantine, to grow the model for a
/// new goal, or to give agents what they reported they couldn't find (`gap`, with the person's own words in `more`).
/// Its sources are the live model's, so profiling them starts straight away.
fn start_from_live(engine: &mut Engine<'_>, by: Option<&Actor>, worker: &Worker, body: &Value) -> Value {
    let started_by = by.map(|a| a.id.as_str()).unwrap_or(crate::health::SEPIA);
    let adding = match given_sources(engine, body) {
        Ok(adding) => adding,
        Err(no) => return no,
    };
    // The gaps a change from them answers, once it's started.
    let mut answers: Vec<i64> = Vec::new();
    let (prefix, what) = if let Some(fix) = body.get("fix") {
        if let Some(run) = fix["run"].as_i64() {
            ("fix", vec!["--fix-run".to_string(), run.to_string()])
        } else if let Some(ty) = fix["type"].as_str() {
            if !engine.compiled.ontology.object_types.contains_key(ty) {
                return refused_with_fix("bad_type", format!("The live model has no type called {ty}."), "Pick a type from the pipeline's quarantine.");
            }
            ("fix", vec!["--fix-quarantine".to_string(), ty.to_string()])
        } else {
            return refused_with_fix("bad_fix", "Say what to fix.", "Send `fix` with the `run` of a sync that failed, or the `type` whose rows wait in quarantine.");
        }
    } else if let Some(key) = body.get("gap") {
        // A change from gaps is drafted from what the person may see of them, in Sepia's words, written for the model
        // set for modelling. The change keeps the level those words need, so no model below it drafts it.
        let (Some(key), Some(actor)) = (key.as_str(), by) else {
            return refused_with_fix("bad_gap", "Say which gaps to draft a change from.", "Send `gap` with the `key` of a group from Build's list of gaps.");
        };
        let draft = match engine.gap_draft(actor, key) {
            Ok(Some(draft)) => draft,
            Ok(None) => return refused_with_fix("not_found", "There are no such gaps waiting.", "Pick a group from Build's list of gaps."),
            Err(no) => return refused_with_fix(&no.code, no.message, &no.fix),
        };
        let mut goal = draft.goal;
        if let Some(more) = body["more"].as_str().map(str::trim).filter(|m| !m.is_empty()) {
            goal.push_str(&format!("\n\nWhoever started this change adds: {more}"));
        }
        answers = draft.ids;
        ("gap", vec!["--goal".to_string(), goal, "--goal-level".to_string(), draft.level.to_string()])
    } else {
        let goal = body["grow"].as_str().unwrap_or_default().trim();
        if goal.is_empty() {
            return refused_with_fix("missing_goal", "Say what more the model should do.", "Write the new goal in `grow`, the way the firm would say it.");
        }
        // One change is open at a time for what people ask, so what's asked meanwhile joins it.
        if let Some(actor) = by
            && let Some((open, first)) = open_change(engine, actor)
        {
            return join_change(engine, actor, worker, &open, first, goal, &adding);
        }
        let mut args = vec!["--goal".to_string(), goal.to_string()];
        match source_args(engine, &adding) {
            Ok(more) => args.extend(more),
            Err(no) => return no,
        }
        ("grow", args)
    };
    // Two people proposing at once can pick the same name, and the second takes the next.
    let mut tries = 0;
    let (name, mut started) = loop {
        let name = next_name(engine, prefix);
        let mut args = onboard("start", &name);
        args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--by".to_string(), started_by.to_string()]);
        args.extend(what.iter().cloned());
        let started = answer(worker.run(&args), "onboard");
        tries += 1;
        let taken = started["message"].as_str().is_some_and(|m| m.starts_with("There's already an onboarding called"));
        if !taken || tries == 3 {
            break (name, started);
        }
    };
    if started.get("error").is_some() {
        return started;
    }
    if !answers.is_empty() {
        let _ = engine.client.execute("UPDATE sepia.gaps SET change = $2 WHERE id = ANY($1) AND change IS NULL", &[&answers, &name]);
        started["answers_gaps"] = json!(answers.len());
    }
    match by {
        // A person's change is read again and drafted in one go, once a model is set for modelling.
        Some(actor) => {
            keep_starter(engine, actor, &name);
            if let Err(no) = adopt_sources(engine, &name, &adding) {
                return no;
            }
            started["profile"] = start_runs_in_turn(engine, &actor.id, worker, &name);
        }
        None => started["profile"] = start_run_as(engine, started_by, worker, "profile", Some(&name), onboard("profile", &name)),
    }
    started
}

/// The change that's open for what people ask of the model, which more can join: one that grows the live model, or the
/// first model before anything is live. One the person may read no part of isn't said to be there, so theirs starts on
/// its own, and so does one written from gaps, whose words keep a level of their own.
fn open_change(engine: &mut Engine<'_>, actor: &Actor) -> Option<(String, bool)> {
    let rows = engine
        .client
        .query(
            "SELECT o.name, o.seed IS NULL FROM sepia.onboardings o
             WHERE o.state NOT IN ('published', 'abandoned') AND (o.seed->>'kind' = 'grow' OR (o.seed IS NULL AND o.name ~ '^first_[0-9]+$'))
               AND o.seed->>'wanted_level' IS NULL AND NOT EXISTS (SELECT 1 FROM sepia.gaps g WHERE g.change = o.name)
             ORDER BY o.changed_at DESC",
            &[],
        )
        .ok()?;
    rows.iter().map(|r| (r.get::<_, String>(0), r.get::<_, bool>(1))).find(|(name, _)| {
        let Ok(parts) = engine.change_parts(name) else { return false };
        let changed: Vec<_> = parts.iter().filter(|p| p.is_a_change()).collect();
        changed.is_empty() || changed.iter().any(|p| actor.clearance.covers(&p.need))
    })
}

/// Adds what a person asks for to the change that's open. It's kept beside the change, at the person's clearance, and
/// taken in as soon as nothing else is working on it.
fn join_change(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, name: &str, first: bool, goal: &str, adding: &[crate::sources::Given]) -> Value {
    if let Err(no) = source_args(engine, adding) {
        return no;
    }
    if let Some(declared) = adding.iter().find(|g| first && g.profile.is_some()) {
        return no_profile_yet(&declared.name);
    }
    let read: Vec<String> = engine
        .client
        .query(
            "SELECT s->>'name' FROM sepia.onboardings, jsonb_array_elements(sources) s WHERE name = $1
             UNION SELECT s->>'name' FROM sepia.onboardings, jsonb_array_elements(joined) j, jsonb_array_elements(j->'sources') s WHERE name = $1",
            &[&name],
        )
        .map(|rows| rows.iter().filter_map(|r| r.get(0)).collect())
        .unwrap_or_default();
    let live = |source: &str| engine.compiled.bindings.as_ref().is_some_and(|b| b.sources.contains_key(source));
    if let Some(taken) = adding.iter().find(|g| read.contains(&g.name) || live(&g.name)) {
        return refused_with_fix("source_exists", format!("Sepia already reads a source called {}.", taken.name), "Connect it under another name, or sign in to the one that's there again.");
    }
    let sources: Vec<Value> = adding
        .iter()
        .map(|g| match &g.tables {
            Some(tables) => json!({ "name": g.name, "connector": g.connector, "tables": tables }),
            None => json!({ "name": g.name, "connector": g.connector }),
        })
        .collect();
    let profiles: Vec<Value> = adding.iter().filter_map(|g| g.profile.as_ref().map(|p| json!([g.name, p]))).collect();
    let entry = json!({
        "goal": goal,
        "sources": sources,
        "profiles": profiles,
        "by": actor.id,
        "level": actor.clearance.level,
        "compartments": actor.clearance.compartments,
        "state": "waiting",
    });
    let joined = engine.client.execute(
        "UPDATE sepia.onboardings SET joined = joined || jsonb_build_array($2::jsonb || jsonb_build_object('at', now()::text)), changed_at = now() WHERE name = $1 AND state NOT IN ('published', 'abandoned')",
        &[&name, &entry],
    );
    if !matches!(joined, Ok(1)) {
        return refused("failed", "It couldn't be added to the change that's open. Try again.");
    }
    keep_schedules(engine, adding);
    let mut out = json!({ "name": name, "joined": true });
    out["profile"] = start_runs_in_turn(engine, &actor.id, worker, name);
    out
}

fn no_profile_yet(source: &str) -> Value {
    refused_with_fix(
        "needs_a_live_model",
        format!("{source} reads what it can do from a profile, which a model from nothing can't take yet."),
        "Start the model from another source, then add this one to the live model.",
    )
}

/// Starts a rollback of the live version to the one before it, as a change. If nothing in it lets anyone see more than
/// the live model does, and it breaks nothing the person can't read, it's published at once. Otherwise it waits for
/// someone cleared for it to review it, because the version being rolled back may have closed a leak, or broken
/// something only they can see.
fn start_rollback(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let Some(to) = body["roll_back"].as_i64() else {
        return refused_with_fix("bad_version", "Say which version to roll back to.", "Send `roll_back` with the number of the version before the live one.");
    };
    let latest: Option<i32> = engine.client.query_opt("SELECT max(number) FROM sepia.model_releases", &[]).ok().flatten().and_then(|r| r.get(0));
    if latest.map(|l| l as i64 - 1) != Some(to) || to < 1 {
        return refused_with_fix("bad_version", "Only the latest version rolls back, to the version before it.", "Open the latest version's change in Build, and roll it back from there.");
    }
    let name = next_name(engine, "rollback");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--roll-back".to_string(), to.to_string(), "--by".to_string(), actor.id.clone()]);
    if let Some(reason) = body["reason"].as_str().map(str::trim).filter(|r| !r.is_empty()) {
        args.extend(["--reason".to_string(), reason.to_string()]);
    }
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_some() {
        return started;
    }
    keep_starter(engine, actor, &name);
    // A rollback that breaks something above the person waits too, for someone cleared for it.
    let breaks_above = engine.change_breaks_above(actor, &name).unwrap_or(true);
    started["breaks_above_you"] = json!(breaks_above);
    if started["widens"] == 0 && !breaks_above {
        let mut publish = onboard("publish", &name);
        publish.extend(["--by".to_string(), actor.id.clone(), "--out".to_string(), worker.model_dir.display().to_string()]);
        let mut published = answer(worker.run(&publish), "onboard");
        if published.get("error").is_none() {
            read_now(engine, actor, worker, &mut published, false);
        }
        started["published"] = published;
    }
    started
}

/// Starts a change that adds types Sepia keeps, written out whole in `add_types` as YAML, a map from each type's name
/// to its definition. No source fills them, so there's nothing to draft or try: it's reviewed and published like any
/// change, and each type gets its table as it's published.
fn start_adding_types(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let Some(add) = body["add_types"].as_str().map(str::trim).filter(|a| !a.is_empty()) else {
        return refused_with_fix("bad_types", "Say which types to add.", "Send `add_types` as YAML: each new type's name, then its definition, as the model's `object_types` holds them.");
    };
    let name = next_name(engine, "types");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--add-types".to_string(), add.to_string(), "--by".to_string(), actor.id.clone()]);
    if let Some(goal) = body["goal"].as_str().map(str::trim).filter(|g| !g.is_empty()) {
        args.extend(["--goal".to_string(), goal.to_string()]);
    }
    let started = answer(worker.run(&args), "onboard");
    if started.get("error").is_none() {
        keep_starter(engine, actor, &name);
    }
    started
}

/// Starts a change from a dropped file: a new type, as the person left Sepia's draft of it, with who may read it
/// written in (`from_file`), or new fields for a type the file goes into (`add_fields`). Either only adds, and waits to
/// be approved and published like any change. It's logged with the type's name, and never with the file's columns or
/// values.
fn start_from_a_file(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let (given, what) = match body.get("from_file") {
        Some(given) => (given, "onboarding.from_file"),
        None => (&body["add_fields"], "onboarding.add_fields"),
    };
    let logged = json!({ "type": given["type"], "level": given["level"] });
    if let Err(no) = changing(engine, actor, what, &logged) {
        return no;
    }
    let refusal = |r: crate::engine::Refusal| json!({ "error": r.code, "message": r.message, "fix": r.fix });
    if what == "onboarding.from_file" {
        let (ty, add, columns) = match crate::drop::new_type(engine, actor, given) {
            Ok(made) => made,
            Err(r) => return refusal(r),
        };
        let goal = format!("Keep {ty} in Sepia, from a spreadsheet.");
        let mut started = start_adding_types(engine, actor, worker, &json!({ "add_types": add, "goal": goal }));
        if started.get("error").is_none() {
            started["type"] = json!(ty);
            started["columns"] = columns;
        }
        return started;
    }
    let (ty, add, columns) = match crate::drop::new_fields(engine, actor, given) {
        Ok(made) => made,
        Err(r) => return refusal(r),
    };
    let name = next_name(engine, "fields");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--add-fields".to_string(), add.to_string(), "--by".to_string(), actor.id.clone()]);
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_none() {
        keep_starter(engine, actor, &name);
        started["type"] = json!(ty);
        started["columns"] = columns;
    }
    started
}

/// Approves every part of a change Sepia worked out whole and publishes it, as whoever asked, for a one-click install,
/// uninstall or change of an app's tabs. It still keeps the full versioned record in Build's Changes, for rollback.
/// A change of an app's tabs leaves the model as it is, so it approves nothing: its parts keep the approvals they
/// carried, and a part the live model left unreviewed stays so. `None` if the approval didn't go through, so the change
/// waits in Changes.
pub(super) fn approve_and_publish(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, name: &str, approve_parts: bool) -> Option<Value> {
    if approve_parts {
        let mut approve = onboard("approve", name);
        approve.extend(["--by".to_string(), actor.id.clone()]);
        let approved = answer(worker.run(&approve), "onboard");
        if approved.get("error").is_some() {
            return None;
        }
    }
    let mut publish = onboard("publish", name);
    publish.extend(["--by".to_string(), actor.id.clone(), "--out".to_string(), worker.model_dir.display().to_string()]);
    let mut published = answer(worker.run(&publish), "onboard");
    if published.get("error").is_none() {
        keep_admins_cleared(engine, actor, &worker.model_dir);
        read_now(engine, actor, worker, &mut published, false);
    }
    Some(published)
}

/// Reads the sources once a change is published, so what it brings is there without waiting for the next sync's turn.
/// One that only adds what Sepia keeps itself is in the store already (`applied`), and needs no reading.
fn read_now(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, published: &mut Value, reads: bool) {
    if reads || published["applied"]["sync"].is_null() {
        let args = vec!["sync".to_string(), worker.model_dir.display().to_string()];
        let mut started = start_run_as(engine, &actor.id, worker, "sync", None, args.clone());
        // A sync that's going already may have read the model as it was, so one more follows it.
        if started["error"] == "busy" {
            let (worker, by) = (worker.clone(), actor.id.clone());
            std::thread::spawn(move || sync_next(&worker, &by, &args));
            started = json!({ "kind": "sync", "started": true });
        }
        published["sync"] = started;
    }
}

/// Drafts fixes for the problems with the data, as Sepia: starts a fix from the live model for each problem a change to
/// the model can fix that has none yet, and drafts each fix it started once its profile is done. It does nothing
/// until a model is set for modelling. The draft never lets a model see values it isn't cleared for, since only a
/// person can allow that, so a model not cleared for values drafts from what failed by its shape. The server calls
/// this every minute, after the schedule. Each step is on the record in the pipeline's runs, as started by Sepia.
pub fn draft_fixes(engine: &mut Engine<'_>, worker: &Worker) -> Vec<Value> {
    sweep(engine);
    let due = match crate::health::fixes_due(engine) {
        Ok(due) => due,
        Err(_) => return Vec::new(),
    };
    let mut done = Vec::new();
    for step in due {
        if let Some(name) = step["draft"].as_str() {
            done.push(start_run_as(engine, crate::health::SEPIA, worker, "draft", Some(name), onboard("draft", name)));
        } else {
            let mut started = start_from_live(engine, None, worker, &step["start"]);
            started["for"] = step["for"].clone();
            done.push(started);
        }
    }
    done
}

/// Watch, the fourth move: drafts the rule a watch asks for, as the person, through the guard and on the record, and
/// starts the change that adds it to the live model, for whoever looks after the model to review and publish. Anyone
/// who may read what they watch may watch it, without Build. The change, its words and its rule are kept at what the
/// rule names, never more than the person may read, so they show in Build only to someone cleared for all of it.
pub fn watch(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let drafted = engine.call(actor, "watch", body);
    if drafted.get("error").is_some() {
        return drafted;
    }
    if !engine.compiled.bindings.as_ref().is_some_and(|b| !b.bindings.is_empty()) {
        return refused_with_fix("needs_a_live_model", "A watch adds a rule to the live model, and there isn't one yet.", "Ask whoever looks after the model to publish one first.");
    }
    let inputs = match sepia_ontology::read_dir(&worker.model_dir) {
        Ok(inputs) => inputs,
        Err(_) => return refused_with_fix("no_live_model", "Sepia couldn't read the live model to add the rule to.", "Tell whoever runs Sepia."),
    };
    let need = match crate::tools::watch::rule_need(&inputs, &drafted) {
        Ok(need) => need,
        Err(why) => return refused_with_fix("cant_draft", format!("This watch doesn't make a rule the live model can hold. {why}"), "Watch it another way, or ask whoever looks after the model."),
    };
    // What the rule reads was the person's to read already, and nothing it names may be above them either.
    if !actor.clearance.covers(&need) {
        return refused_with_fix("not_cleared", "This watch would name something you can't read.", "Watch only what you can see.");
    }
    let said = drafted["said"].as_str().unwrap_or_default().to_string();
    let rule = drafted["rule"].as_str().unwrap_or_default().to_string();
    let watch = json!({
        "type": drafted["type"],
        "name": drafted["name"],
        "definition": drafted["definition"],
        "security": drafted["security"],
        "goal": format!("Watch: {said}"),
        "summary": "Sepia wrote this rule from a watch, with no model. It adds one rule, which raises signals once it's published, and loads nothing new.",
    });
    let name = next_name(engine, "watch");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--watch".to_string(), watch.to_string(), "--by".to_string(), actor.id.clone()]);
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_some() {
        return started;
    }
    let level = need.level as i32;
    let compartments: Vec<String> = need.compartments.iter().cloned().collect();
    let held: Vec<String> = actor.clearance.compartments.iter().cloned().collect();
    let _ = engine.client.execute("UPDATE sepia.onboardings SET started_by = $2, started_level = $3, started_compartments = $4 WHERE name = $1", &[&name, &actor.id, &level, &compartments]);
    let kept = engine.client.query_one(
        "INSERT INTO sepia.watches (watched_by, level, compartments, about, said, rule, need_level, need_compartments, change) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
        &[&actor.id, &(actor.clearance.level as i32), &held, &drafted["about"], &said, &rule, &level, &compartments, &name],
    );
    let Ok(kept) = kept else {
        return refused_with_fix("store_unavailable", "The watch couldn't be kept.", "Try again, and tell whoever runs Sepia if it keeps happening.");
    };
    let watch: i64 = kept.get(0);
    started["watch"] = json!({ "id": watch, "rule": rule, "said": said, "change": name });
    started
}

/// Starts an onboarding: a name, a goal, and the sources it reads. Their logins have to be where Sepia runs already,
/// because a login is never typed into Sepia. With `fix`, `grow` or `gap`, the draft starts from the live model
/// instead.
pub fn start_onboarding(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    if body.get("roll_back").is_some() {
        if let Err(no) = changing(engine, actor, "onboarding.roll_back", body) {
            return no;
        }
        return start_rollback(engine, actor, worker, body);
    }
    if body.get("add_types").is_some() {
        if let Err(no) = changing(engine, actor, "onboarding.add_types", body) {
            return no;
        }
        return start_adding_types(engine, actor, worker, body);
    }
    if body.get("from_file").is_some() || body.get("add_fields").is_some() {
        return start_from_a_file(engine, actor, worker, body);
    }
    if ["install_app", "update_app", "uninstall_app"].iter().any(|key| body.get(key).is_some()) {
        if let Err(no) = managing_apps(engine, actor, "onboarding.app", body) {
            return no;
        }
        return start_app_change(engine, actor, worker, body);
    }
    let live = engine.compiled.bindings.as_ref().is_some_and(|b| !b.bindings.is_empty());
    // With a model live, every change starts from it. A model from nothing replaces whatever's there, so it's for
    // someone cleared for everything.
    let adds_sources = body["sources"].as_array().is_some_and(|s| !s.is_empty());
    let allowed = if adds_sources {
        sourcing(engine, actor, "onboarding.start", &crate::sources::on_record(body))
    } else if live {
        changing(engine, actor, "onboarding.start", body)
    } else {
        looking(engine, actor, "onboarding.start", body)
    };
    if let Err(no) = allowed {
        return no;
    }
    if body.get("gap").is_some() && !live {
        return refused_with_fix("needs_a_live_model", "A change from gaps grows the live model, and there isn't one yet.", "Start the model from a source first.");
    }
    // An empty workspace has no live model to grow, so a source added to it, as Connect adds one, drafts its first
    // model from nothing instead.
    let first_model = !live && crate::live::is_empty(engine.compiled) && adds_sources && body.get("grow").is_some() && body.get("fix").is_none() && body.get("gap").is_none();
    if !first_model && (body.get("fix").is_some() || body.get("grow").is_some() || body.get("gap").is_some()) {
        return start_from_live(engine, Some(actor), worker, body);
    }
    if first_model && let Some((open, first)) = open_change(engine, actor) {
        let adding = match given_sources(engine, body) {
            Ok(adding) => adding,
            Err(no) => return no,
        };
        let goal = body["grow"].as_str().unwrap_or_default().trim();
        if goal.is_empty() {
            return refused("missing_goal", "Say what the firm wants to achieve, so the draft knows what to model.");
        }
        return join_change(engine, actor, worker, &open, first, goal, &adding);
    }
    let named = if first_model { next_name(engine, "first") } else { body["name"].as_str().unwrap_or_default().trim().to_string() };
    let name = named.as_str();
    let goal = body[if first_model { "grow" } else { "goal" }].as_str().unwrap_or_default().trim();
    if !is_a_plain_name(name) {
        return refused("bad_name", "A name is lowercase letters, digits and underscores, starting with a letter.");
    }
    if goal.is_empty() {
        return refused("missing_goal", "Say what the firm wants to achieve, so the draft knows what to model.");
    }
    // With a model live, a new source grows it: the draft starts from the live model, keeps its approvals, and only
    // what's new needs reviewing. Publishing a new model would replace the live one whole.
    if engine.compiled.bindings.as_ref().is_some_and(|b| !b.bindings.is_empty()) {
        let live: Vec<&String> = engine.compiled.bindings.iter().flat_map(|b| b.sources.keys()).collect();
        let new_sources: Vec<Value> = body["sources"].as_array().into_iter().flatten().filter(|s| !live.iter().any(|l| s["name"].as_str() == Some(l.as_str()))).cloned().collect();
        let adding = match given_sources(engine, &json!({ "sources": new_sources })) {
            Ok(adding) => adding,
            Err(no) => return no,
        };
        let mut args = onboard("start", name);
        args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--goal".to_string(), goal.to_string(), "--by".to_string(), actor.id.clone()]);
        match source_args(engine, &adding) {
            Ok(more) => args.extend(more),
            Err(no) => return no,
        }
        let mut started = answer(worker.run(&args), "onboard");
        if started.get("error").is_some() {
            return started;
        }
        keep_starter(engine, actor, name);
        if let Err(no) = adopt_sources(engine, name, &adding) {
            return no;
        }
        started["grows_live_model"] = json!(true);
        started["profile"] = start_runs_in_turn(engine, &actor.id, worker, name);
        return started;
    }
    let adding = match given_sources(engine, body) {
        Ok(adding) => adding,
        Err(no) => return no,
    };
    // A model from nothing has no profiles to start from, so a source read through one joins once a model is live.
    if let Some(declared) = adding.iter().find(|g| g.profile.is_some()) {
        return no_profile_yet(&declared.name);
    }
    let mut args = onboard("start", name);
    args.extend(["--goal".to_string(), goal.to_string()]);
    match source_args(engine, &adding) {
        Ok(more) => args.extend(more),
        Err(no) => return no,
    }
    // The same levels as the live model, so a person's clearance means the same in the new one.
    args.extend(["--levels".to_string(), engine.compiled.ontology.levels.join(",")]);
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_none() {
        keep_starter(engine, actor, name);
        // The first model, from Connect, is profiled and drafted straight away, as growing a live model is.
        if first_model {
            if let Err(no) = adopt_sources(engine, name, &adding) {
                return no;
            }
            started["first_model"] = json!(true);
            started["profile"] = start_runs_in_turn(engine, &actor.id, worker, name);
        }
    }
    started
}

/// After the first model is published over an empty workspace, whoever may manage the workspace is cleared for the new
/// model's compartments too, so the first admin stays cleared for everything, as they were made. Without it, a first
/// model with compartments would leave nobody able to manage Sepia. Only when an admin publishes it, only an empty
/// workspace's admins, at the top level, and only once, since there's no model to publish over an empty workspace after
/// it. It's on the record, and says who it cleared.
pub fn keep_admins_cleared(engine: &mut Engine<'_>, by: &Actor, model_dir: &std::path::Path) -> Vec<String> {
    if !crate::live::is_empty(engine.compiled) || !may_manage(engine, by) {
        return Vec::new();
    }
    let Ok(published) = crate::live::load(model_dir) else { return Vec::new() };
    let (levels, compartments) = (&published.ontology.levels, &published.ontology.compartments);
    // The first model keeps the empty workspace's levels, so the top means the same in both.
    let Some(top) = engine.compiled.ontology.levels.last().filter(|top| levels.last() == Some(*top)) else { return Vec::new() };
    if compartments.is_empty() {
        return Vec::new();
    }
    let cleared = engine.client.query(
        "UPDATE sepia.actors SET compartments = ARRAY(SELECT DISTINCT unnest(compartments || $2::text[]) ORDER BY 1)
          WHERE kind = 'person' AND disabled_at IS NULL AND level = $1 AND (model_limit IS NULL OR model_limit = $1) AND NOT compartments @> $2::text[]
          RETURNING id",
        &[top, compartments],
    );
    let ids: Vec<String> = match cleared {
        Ok(rows) => rows.iter().map(|r| r.get(0)).collect(),
        Err(e) => {
            eprintln!("sepia: the first model's compartments couldn't be given to the empty workspace's admins, so give them in Settings: {e}");
            return Vec::new();
        }
    };
    if !ids.is_empty() {
        let args = json!({ "people": ids, "compartments": compartments });
        engine.log_helper(by, "first_model.clear_admins", &args, "ok");
    }
    ids
}

/// One onboarding, with what a reviewer needs and how its last step went.
pub fn onboarding(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, name: &str) -> Value {
    if let Err(no) = looking(engine, actor, "onboarding", &json!({ "name": name })) {
        return no;
    }
    if !is_a_plain_name(name) {
        return no_such_onboarding();
    }
    let mut shown = answer(worker.run(&onboard("show", name)), "onboard");
    if shown.get("error").is_some() {
        return shown;
    }
    shown["run"] = engine
        .client
        .query_opt(&format!("SELECT {RUN_COLUMNS} FROM sepia.pipeline_runs WHERE about = $1 ORDER BY id DESC LIMIT 1"), &[&name])
        .ok()
        .flatten()
        .map(|r| run_json(&r))
        .unwrap_or(Value::Null);
    shown["modelling_endpoint"] = engine.client.query_opt("SELECT endpoint FROM sepia.ai_jobs WHERE job = 'modelling'", &[]).ok().flatten().map(|r| json!(r.get::<_, String>(0))).unwrap_or(Value::Null);
    shown
}

/// Why a change can't be published by this person yet, if something above them that it would break holds it: it waits
/// for someone cleared for that, who sees what breaks. The person is told only that there is something, never what or
/// how much.
fn held_for_whats_above(engine: &mut Engine<'_>, actor: &Actor, name: &str) -> Option<Value> {
    match engine.change_breaks_above(actor, name) {
        Ok(false) => None,
        Ok(true) => Some(refused_with_fix(
            "breaks_above_you",
            "Something you aren't cleared for would break if this change were published, so it waits for someone cleared for it to review and publish it.",
            "Ask someone cleared for more of the model to review and publish it.",
        )),
        Err(_) => Some(refused("failed", "What the change would break couldn't be read.")),
    }
}

/// A step of an onboarding: profile, draft, approve, request changes, publish or abandon. The person signed in is the
/// one it's on the record as, so `--by` is no longer only someone's word.
pub fn onboarding_step(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, name: &str, body: &Value) -> Value {
    let step = body["do"].as_str().unwrap_or_default();
    if let Err(no) = changing(engine, actor, &format!("onboarding.{step}"), &json!({ "name": name, "body": body })) {
        return no;
    }
    if !is_a_plain_name(name) {
        return no_such_onboarding();
    }
    // A change all of whose parts are above the person is one they can't see, so they can't act on it either.
    let parts = match engine.change_parts(name) {
        Ok(parts) => parts,
        Err(_) => return refused("failed", "The change couldn't be read."),
    };
    let exists = engine.client.query_opt("SELECT 1 FROM sepia.onboardings WHERE name = $1", &[&name]).ok().flatten().is_some();
    let changed: Vec<_> = parts.iter().filter(|p| p.is_a_change()).collect();
    if !exists || (!changed.is_empty() && !changed.iter().any(|p| actor.clearance.covers(&p.need))) {
        return no_such_onboarding();
    }
    let everything = may_manage(engine, actor);
    let by = || vec!["--by".to_string(), actor.id.clone()];
    match step {
        "profile" => start_run(engine, actor, worker, "profile", Some(name), onboard("profile", name)),
        // Reads its sources and drafts it again, such as after one couldn't be reached.
        "again" => start_runs_in_turn(engine, &actor.id, worker, name),
        "leave_out" => {
            let going = engine.client.query_opt("SELECT 1 FROM sepia.pipeline_runs WHERE about = $1 AND finished_at IS NULL", &[&name]);
            if !matches!(going, Ok(None)) {
                return refused("busy", "Sepia is working on this change. Wait for it to finish.");
            }
            answer(worker.run(&onboard("leave-out", name)), "onboard")
        }
        "draft" => {
            if let Some(endpoint) = body["endpoint"].as_str().filter(|e| !e.is_empty()) {
                let current = engine.client.query_opt("SELECT endpoint FROM sepia.ai_jobs WHERE job = 'modelling'", &[]).ok().flatten().map(|r| r.get::<_, String>(0));
                if current.as_deref() != Some(endpoint) {
                    // Which model drafts is a setting for every change, and what it may receive is set in Build's
                    // Agents.
                    if !everything {
                        return refused_with_fix("not_cleared_for_everything", "Choosing which model drafts changes is for someone cleared for everything.", "Draft with the model set for modelling, or ask someone cleared for everything to choose another.");
                    }
                    if let Err(why) = sepia_gateway::assign(&mut engine.client, "modelling", endpoint) {
                        return refused("bad_endpoint", why);
                    }
                }
            }
            if body["allow_samples"] == true && !everything {
                return refused_with_fix(
                    "not_cleared_for_everything",
                    "Letting a model see values is for someone cleared for everything, because values nobody has classified count as the highest level.",
                    "Draft without it, so the model sees names, statistics and shapes, or ask someone cleared for everything.",
                );
            }
            let mut args = onboard("draft", name);
            if body["allow_samples"] == true {
                args.push("--allow-samples".to_string());
                args.extend(by());
            }
            start_run(engine, actor, worker, "draft", Some(name), args)
        }
        "approve" => {
            // A person approves only what they're cleared to read, all of it, in the live model and the draft.
            let wanted: Vec<String> = body["parts"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            // A part the change takes out isn't in the draft, so there's nothing of it to approve.
            let mine: Vec<String> = parts.iter().filter(|p| !p.is_removed() && actor.clearance.covers(&p.need)).map(|p| p.part.clone()).collect();
            // The app gives the hash of each part as it showed it, so nobody approves what they haven't seen. The
            // command line and a change Sepia worked out whole show nothing first, so they give none.
            let as_shown = |part: &String| body["hashes"].is_null() || parts.iter().any(|p| p.part == *part && body["hashes"][part.as_str()] == p.short_hash());
            if !wanted.iter().chain(mine.iter().filter(|_| wanted.is_empty())).all(as_shown) {
                return refused("changed_since_opened", "This changed since you opened it. Look at it again.");
            }
            if wanted.iter().any(|w| !mine.contains(w)) {
                return refused_with_fix("not_a_part_you_may_review", "That isn't a part of this change you may review.", "Approve the parts the change shows you. Someone cleared for the others reviews them.");
            }
            let approving = if wanted.is_empty() { mine } else { wanted };
            if approving.is_empty() {
                return refused_with_fix("nothing_to_approve", "There's nothing in this change you may review.", "Someone cleared for its parts reviews them.");
            }
            let mut args = onboard("approve", name);
            args.extend(by());
            // Each is given with its hash as it was checked here, in case it's drafted again meanwhile.
            for p in parts.iter().filter(|p| approving.contains(&p.part)) {
                args.extend(["--part".to_string(), p.part.clone(), "--saw".to_string(), format!("{}={}", p.part, p.short_hash())]);
            }
            answer(worker.run(&args), "onboard")
        }
        "request_changes" => {
            let notes = body["notes"].as_str().unwrap_or_default().trim();
            if notes.is_empty() {
                return refused("missing_notes", "Say what should change.");
            }
            let mut args = onboard("request-changes", name);
            args.extend(by());
            args.extend(["--notes".to_string(), notes.to_string()]);
            answer(worker.run(&args), "onboard")
        }
        "publish" => {
            if let Some(held) = held_for_whats_above(engine, actor, name) {
                return held;
            }
            // What it would break is read again once it's on top of what's live now, as it will be published.
            let out = ["--out".to_string(), worker.model_dir.display().to_string()];
            let mut ready = onboard("up-to-date", name);
            ready.extend(out.clone());
            let ready = answer(worker.run(&ready), "onboard");
            let Some(over) = ready["over"].as_str() else { return ready };
            if let Some(held) = held_for_whats_above(engine, actor, name) {
                return held;
            }
            let mut args = onboard("publish", name);
            args.extend(by());
            args.extend(out);
            args.extend(["--over".to_string(), over.to_string()]);
            let reads: bool = engine
                .client
                .query_opt("SELECT COALESCE(seed->>'kind', 'new') IN ('new', 'grow', 'fix') OR COALESCE(jsonb_array_length(seed->'added_sources'), 0) > 0 FROM sepia.onboardings WHERE name = $1", &[&name])
                .ok()
                .flatten()
                .is_some_and(|r| r.get(0));
            let mut published = answer(worker.run(&args), "onboard");
            if published.get("error").is_none() {
                keep_admins_cleared(engine, actor, &worker.model_dir);
                read_now(engine, actor, worker, &mut published, reads);
            }
            published
        }
        "abandon" => answer(worker.run(&onboard("abandon", name)), "onboard"),
        _ => refused("bad_step", "That isn't a step of onboarding."),
    }
}
