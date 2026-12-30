//! The changes Sepia works out whole from the live model, with nothing for a model to draft and, since they load
//! nothing new, nothing to try: a rollback, a watch's rule, types written out whole, and installing, changing or
//! uninstalling an app. Each is reviewed and published like any change.

use postgres::Client;
use sepia_ontology::check::Checker;
use sepia_ontology::{Compiled, Inputs, compile_full, read_dir};
use sepia_schema::review::{SHARED, parts_of};
use serde_json::{Map, Value, json};
use serde_norway::Value as Yaml;
use std::path::Path;

use super::together::said_parts;
use super::{Flags, Onboarding, is_a_plain_name, may_quote_values, store_problem};

/// Starts a rollback: an earlier version's model, as a change to the live one, with nothing to draft and nothing to
/// try, since it was loaded when it was live. Each part keeps the approval it had in that version, unless bringing it
/// back lets anyone see or do more than the live model does: those wait for someone to review them, because the
/// version being rolled back may have closed a leak, and publishing waits for them.
pub(super) fn start_rollback(client: &mut Client, name: &str, flags: &Flags, live: &Compiled, inputs: &Inputs, live_bindings: &str, number: &str) -> Result<Value, String> {
    let number: i32 = number.parse().map_err(|_| format!("`{number}` isn't a version's number."))?;
    let row = client
        .query_opt("SELECT version, ontology, bindings, connectors, review FROM sepia.model_releases WHERE number = $1", &[&number])
        .map_err(store_problem)?
        .ok_or_else(|| format!("There's no version {number} of the model to roll back to."))?;
    let (version, ontology, bindings, connectors, earlier): (String, String, String, Value, Value) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4));
    if version == live.version {
        return Err(format!("Version {number} is the model that's live now, so there's nothing to roll back."));
    }
    let carried: Vec<(String, String)> = connectors.as_array().into_iter().flatten().filter_map(|c| Some((c[0].as_str()?.to_string(), c[1].as_str()?.to_string()))).collect();
    let target = compile_full(&Inputs { ontology: ontology.clone(), bindings: Some(bindings.clone()), connectors: carried })
        .map_err(|_| format!("Version {number} doesn't compile with this version of Sepia, so it can't be rolled back to."))?;
    let before = Checker::new(&live.ontology, live.bindings.as_ref(), &live.profiles);
    before.run();
    let after = Checker::new(&target.ontology, target.bindings.as_ref(), &target.profiles);
    after.run();
    let live_parts: Map<String, Value> = parts_of(&inputs.ontology, live_bindings)?.into_iter().map(|(part, hash)| (part, json!(hash))).collect();
    let parts = parts_of(&ontology, &bindings)?;
    let widens: Vec<String> = parts
        .iter()
        .filter(|(part, hash)| live_parts.get(part).and_then(Value::as_str) != Some(hash.as_str()) && sepia_schema::review::widens(&before, &after, part))
        .map(|(part, _)| part.clone())
        .collect();
    let reason = flags.one("reason").map(|r| r.trim().to_string()).filter(|r| !r.is_empty());
    let seed = json!({
        "kind": "rollback",
        "version": live.version,
        "release": number,
        "reason": reason,
        "widens": widens,
        // What that version had raised because nobody had approved it, which stays raised.
        "raised": earlier["not_reviewed_so_raised_to_the_top"],
        // The apps installed in the version it brings back, which may be fewer or more than are installed now.
        "apps": earlier.get("apps").filter(|a| a.is_array()).cloned().unwrap_or_else(|| json!([])),
        "parts": live_parts,
        "ontology": inputs.ontology,
        "bindings": live_bindings,
        "connectors": connectors,
        "added_sources": [],
    });
    // The staged transforms it was published with, where it kept them.
    let mut seed = seed;
    if let Some(transforms) = earlier.get("transforms") {
        seed["transforms"] = transforms.clone();
    }
    let sources: Vec<Value> = target.bindings.iter().flat_map(|b| &b.sources).map(|(n, s)| json!({ "name": n, "connector": s.connector })).collect();
    let goal = format!("Roll the model back to version {number}.");
    let saw_values = may_quote_values(client, &earlier);
    let trial = json!({ "rollback": number, "loaded_when_live": true });
    let summary = format!("Brings back version {number} of the model, as it was published.");
    let by = flags.one("by");
    let mut txn = client.transaction().map_err(store_problem)?;
    let added = txn
        .execute(
            "INSERT INTO sepia.onboardings (name, goal, levels, sources, state, ontology, bindings, version, trial, summary, seed, draft_saw_values, started_by)
             VALUES ($1, $2, $3, $4, 'drafted', $5, $6, $7, $8, $9, $10, $11, $12) ON CONFLICT (name) DO NOTHING",
            &[&name, &goal, &live.ontology.levels, &Value::Array(sources.clone()), &ontology, &bindings, &target.version, &trial, &summary, &seed, &saw_values, &by],
        )
        .map_err(store_problem)?;
    if added == 0 {
        return Err(format!("There's already an onboarding called `{name}`."));
    }
    let mut kept = 0;
    for entry in earlier["reviewed"].as_array().into_iter().flatten() {
        let (Some(part), Some(hash), Some(reviewer)) = (entry["part"].as_str(), entry["hash"].as_str(), entry["by"].as_str()) else { continue };
        if widens.iter().any(|w| w == part) {
            continue;
        }
        txn.execute(
            "INSERT INTO sepia.onboarding_reviews (name, part, hash, reviewed_by, carried_from) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (name, part) DO NOTHING",
            &[&name, &part, &hash, &reviewer, &version],
        )
        .map_err(store_problem)?;
        kept += 1;
    }
    txn.commit().map_err(store_problem)?;
    Ok(json!({ "name": name, "state": "drafted", "kind": "rollback", "rolls_back_to": number, "starts_from": live.version, "version": target.version, "approvals_carried": kept, "widens": widens.len(), "sources": sources }))
}

/// Starts a change that adds the rule someone drafted by watching something: a record, a set or a number. Sepia
/// writes the rule from the watch itself, so there's nothing for a model to draft, and a rule loads nothing, so there's
/// nothing to try either. It's reviewed and published like any change, and does nothing until it is. `watch` is JSON
/// with the rule's `type`, its `name`, its `definition`, the `security` entry it needs if any, a `goal` and a
/// `summary`, in Sepia's words.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_watch(client: &mut Client, name: &str, flags: &Flags, live: &Compiled, inputs: &Inputs, live_bindings: &str, review: &Value, watch: &str) -> Result<Value, String> {
    let watch: Value = serde_json::from_str(watch).map_err(|e| format!("The watch isn't JSON: {e}"))?;
    let (Some(ty), Some(rule)) = (watch["type"].as_str(), watch["name"].as_str()) else {
        return Err("The watch needs the `type` its rule goes on and the rule's `name`.".to_string());
    };
    if !is_a_plain_name(rule) {
        return Err(format!("`{rule}` isn't a plain name for a rule."));
    }
    let mut document: Yaml = serde_norway::from_str(&inputs.ontology).map_err(|e| format!("The live model isn't YAML: {e}"))?;
    let definition: Yaml = serde_norway::to_value(&watch["definition"]).map_err(|e| format!("The rule can't be written: {e}"))?;
    let of = document.get_mut("object_types").and_then(|t| t.get_mut(ty)).and_then(Yaml::as_mapping_mut).ok_or_else(|| format!("The live model has no type `{ty}`."))?;
    let rules = of.entry(Yaml::from("rules")).or_insert_with(|| Yaml::Mapping(Default::default())).as_mapping_mut().ok_or("The type's rules aren't a map.")?;
    if rules.contains_key(rule) {
        return Err(format!("{ty} already has a rule called `{rule}`."));
    }
    rules.insert(Yaml::from(rule), definition);
    if !watch["security"].is_null() {
        let requirement: Yaml = serde_norway::to_value(&watch["security"]).map_err(|e| format!("The rule's security can't be written: {e}"))?;
        let security = of.entry(Yaml::from("security")).or_insert_with(|| Yaml::Mapping(Default::default())).as_mapping_mut().ok_or("The type's security isn't a map.")?;
        let own = security.entry(Yaml::from("rules")).or_insert_with(|| Yaml::Mapping(Default::default())).as_mapping_mut().ok_or("The type's rules' security isn't a map.")?;
        own.insert(Yaml::from(rule), requirement);
    }
    let ontology = serde_norway::to_string(&document).map_err(|e| format!("The draft can't be written: {e}"))?;
    let drafted = compile_full(&Inputs { ontology: ontology.clone(), bindings: Some(live_bindings.to_string()), connectors: inputs.connectors.clone() }).map_err(|outcome| {
        let errors: Vec<String> = outcome.errors.iter().take(5).map(|d| format!("{}: {} {}", d.path, d.message, d.fix)).collect();
        format!("The rule this watch drafts doesn't compile with the live model: {}", errors.join(" "))
    })?;
    let live_parts: Map<String, Value> = parts_of(&inputs.ontology, live_bindings)?.into_iter().map(|(part, hash)| (part, json!(hash))).collect();
    let goal = watch["goal"].as_str().unwrap_or("Watch something, and raise a signal when it crosses a line.").to_string();
    let summary = watch["summary"].as_str().unwrap_or_default().to_string();
    let seed = json!({
        "kind": "watch",
        "version": live.version,
        "live_goal": review["goal"],
        "watch": { "type": ty, "rule": rule },
        "parts": live_parts,
        "ontology": inputs.ontology,
        "bindings": live_bindings,
        "connectors": inputs.connectors,
        "added_sources": [],
    });
    let sources: Vec<Value> = live.bindings.iter().flat_map(|b| &b.sources).map(|(n, s)| json!({ "name": n, "connector": s.connector })).collect();
    // A rule adds no values to load, and it's checked on the real data once it's live, like every rule.
    let trial = json!({ "watch": true, "loads_nothing": true });
    // A watch's rule quotes what the sources hold: a record's id and title, a value it had, the records picked, or a
    // group's key and an analysis's conditions. So whatever drafts from the model after it has to be cleared for values.
    let saw_values = true;
    let mut txn = client.transaction().map_err(store_problem)?;
    let added = txn
        .execute(
            "INSERT INTO sepia.onboardings (name, goal, levels, sources, state, ontology, bindings, version, trial, summary, seed, draft_saw_values, started_by)
             VALUES ($1, $2, $3, $4, 'drafted', $5, $6, $7, $8, $9, $10, $11, $12) ON CONFLICT (name) DO NOTHING",
            &[&name, &goal, &live.ontology.levels, &Value::Array(sources), &ontology, &live_bindings, &drafted.version, &trial, &summary, &seed, &saw_values, &flags.one("by")],
        )
        .map_err(store_problem)?;
    if added == 0 {
        return Err(format!("There's already an onboarding called `{name}`."));
    }
    // What people approved for the live model holds for each part this leaves as it was.
    let mut carried = 0;
    for entry in review["reviewed"].as_array().into_iter().flatten() {
        let (Some(part), Some(hash), Some(by)) = (entry["part"].as_str(), entry["hash"].as_str(), entry["by"].as_str()) else { continue };
        txn.execute(
            "INSERT INTO sepia.onboarding_reviews (name, part, hash, reviewed_by, carried_from) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (name, part) DO NOTHING",
            &[&name, &part, &hash, &by, &live.version],
        )
        .map_err(store_problem)?;
        carried += 1;
    }
    txn.commit().map_err(store_problem)?;
    Ok(json!({ "name": name, "state": "drafted", "kind": "watch", "starts_from": live.version, "version": drafted.version, "approvals_carried": carried, "rule": format!("{ty}.{rule}") }))
}

/// Starts a change that adds types written out whole, such as the types a person or a pack brings: `add` is YAML, a
/// map from each new type's name to its definition, as `object_types` holds it. The bindings stay the live model's, so
/// no source fills the new types and Sepia owns them. Nothing needs drafting, and nothing new loads, so there's nothing
/// to try either: once it's reviewed and published, each new type gets its table at once. A type the live model has
/// already isn't replaced.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_adding(client: &mut Client, name: &str, flags: &Flags, live: &Compiled, inputs: &Inputs, live_bindings: &str, review: &Value, add: &str) -> Result<Value, String> {
    let added: Yaml = serde_norway::from_str(add).map_err(|e| format!("The types to add aren't YAML: {e}. Write them as `object_types` holds them, each type's name then its definition."))?;
    let added = added.as_mapping().filter(|m| !m.is_empty()).ok_or("Give at least one type to add, as a map from its name to its definition.")?;
    let mut document: Yaml = serde_norway::from_str(&inputs.ontology).map_err(|e| format!("The live model isn't YAML: {e}"))?;
    let types = document
        .get_mut("object_types")
        .and_then(Yaml::as_mapping_mut)
        .ok_or("The live model has no `object_types` to add to.")?;
    let mut names = Vec::new();
    for (key, definition) in added {
        let ty = key.as_str().ok_or("Each type to add is named by text.")?;
        if types.contains_key(key) {
            return Err(format!("The live model already has a type called `{ty}`, so it isn't added again. Change it by growing the model, or give the new one another name."));
        }
        types.insert(key.clone(), definition.clone());
        names.push(ty.to_string());
    }
    let ontology = serde_norway::to_string(&document).map_err(|e| format!("The draft can't be written: {e}"))?;
    let drafted = compile_full(&Inputs { ontology: ontology.clone(), bindings: Some(live_bindings.to_string()), connectors: inputs.connectors.clone() }).map_err(|outcome| {
        let errors: Vec<String> = outcome.errors.iter().take(5).map(|d| format!("{}: {} {}", d.path, d.message, d.fix)).collect();
        format!("The types to add don't compile with the live model: {}", errors.join(" "))
    })?;
    let live_parts: Map<String, Value> = parts_of(&inputs.ontology, live_bindings)?.into_iter().map(|(part, hash)| (part, json!(hash))).collect();
    let goal = flags.one("goal").map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).unwrap_or_else(|| format!("Keep {} in Sepia.", names.join(", ")));
    let summary = format!("Adds {}, which no source fills, so Sepia keeps their records. Each gets its table when this is published, and its records are made and changed only by its actions.", names.join(", "));
    let seed = json!({
        "kind": "add",
        "version": live.version,
        "live_goal": review["goal"],
        "wanted": goal,
        "adds": names,
        "parts": live_parts,
        "ontology": inputs.ontology,
        "bindings": live_bindings,
        "connectors": inputs.connectors,
        "added_sources": [],
    });
    let sources: Vec<Value> = live.bindings.iter().flat_map(|b| &b.sources).map(|(n, s)| json!({ "name": n, "connector": s.connector })).collect();
    // No source fills the new types, so there's nothing to load or try.
    let trial = json!({ "adds": names, "loads_nothing": true });
    let saw_values = may_quote_values(client, review);
    let mut txn = client.transaction().map_err(store_problem)?;
    let inserted = txn
        .execute(
            "INSERT INTO sepia.onboardings (name, goal, levels, sources, state, ontology, bindings, version, trial, summary, seed, draft_saw_values, started_by)
             VALUES ($1, $2, $3, $4, 'drafted', $5, $6, $7, $8, $9, $10, $11, $12) ON CONFLICT (name) DO NOTHING",
            &[&name, &goal, &live.ontology.levels, &Value::Array(sources), &ontology, &live_bindings, &drafted.version, &trial, &summary, &seed, &saw_values, &flags.one("by")],
        )
        .map_err(store_problem)?;
    if inserted == 0 {
        return Err(format!("There's already an onboarding called `{name}`."));
    }
    // What people approved for the live model holds for each part this leaves as it was.
    let mut carried = 0;
    for entry in review["reviewed"].as_array().into_iter().flatten() {
        let (Some(part), Some(hash), Some(by)) = (entry["part"].as_str(), entry["hash"].as_str(), entry["by"].as_str()) else { continue };
        txn.execute(
            "INSERT INTO sepia.onboarding_reviews (name, part, hash, reviewed_by, carried_from) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (name, part) DO NOTHING",
            &[&name, &part, &hash, &by, &live.version],
        )
        .map_err(store_problem)?;
        carried += 1;
    }
    txn.commit().map_err(store_problem)?;
    Ok(json!({ "name": name, "state": "drafted", "kind": "add", "starts_from": live.version, "version": drafted.version, "approvals_carried": carried, "adds": names }))
}

/// Saves a change from the live model that Sepia worked out whole, such as installing an app, so there's nothing to
/// draft or try: it's reviewed part by part and published like any change. What people approved of the live model holds
/// for each part it leaves as it was.
#[allow(clippy::too_many_arguments)]
fn save_worked_out(client: &mut Client, name: &str, flags: &Flags, live: &Compiled, review: &Value, ontology: &str, bindings: &str, version: &str, goal: &str, summary: &str, seed: Value, trial: Value) -> Result<i32, String> {
    let sources: Vec<Value> = live.bindings.iter().flat_map(|b| &b.sources).map(|(n, s)| json!({ "name": n, "connector": s.connector })).collect();
    let saw_values = may_quote_values(client, review);
    if flags.again {
        return save_again(client, name, live, review, ontology, bindings, version, summary, &seed, &trial, &Value::Array(sources), saw_values);
    }
    let mut txn = client.transaction().map_err(store_problem)?;
    let inserted = txn
        .execute(
            "INSERT INTO sepia.onboardings (name, goal, levels, sources, state, ontology, bindings, version, trial, summary, seed, draft_saw_values, started_by)
             VALUES ($1, $2, $3, $4, 'drafted', $5, $6, $7, $8, $9, $10, $11, $12) ON CONFLICT (name) DO NOTHING",
            &[&name, &goal, &live.ontology.levels, &Value::Array(sources), &ontology, &bindings, &version, &trial, &summary, &seed, &saw_values, &flags.one("by")],
        )
        .map_err(store_problem)?;
    if inserted == 0 {
        return Err(format!("There's already an onboarding called `{name}`."));
    }
    let mut carried = 0;
    for entry in review["reviewed"].as_array().into_iter().flatten() {
        let (Some(part), Some(hash), Some(by)) = (entry["part"].as_str(), entry["hash"].as_str(), entry["by"].as_str()) else { continue };
        txn.execute(
            "INSERT INTO sepia.onboarding_reviews (name, part, hash, reviewed_by, carried_from) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (name, part) DO NOTHING",
            &[&name, &part, &hash, &by, &live.version],
        )
        .map_err(store_problem)?;
        carried += 1;
    }
    txn.commit().map_err(store_problem)?;
    Ok(carried)
}

/// Saves a change worked out again over the model that's live now, in place of what it was. What people approved, here
/// or for the live model, stays approved where it's still exactly that.
#[allow(clippy::too_many_arguments)]
fn save_again(
    client: &mut Client,
    name: &str,
    live: &Compiled,
    review: &Value,
    ontology: &str,
    bindings: &str,
    version: &str,
    summary: &str,
    seed: &Value,
    trial: &Value,
    sources: &Value,
    saw_values: bool,
) -> Result<i32, String> {
    let now = parts_of(ontology, bindings)?;
    let mut txn = client.transaction().map_err(store_problem)?;
    let was: Option<(String, String)> = txn
        .query_opt("SELECT ontology, bindings FROM sepia.onboardings WHERE name = $1 AND state = 'drafted' FOR UPDATE", &[&name])
        .map_err(store_problem)?
        .map(|r| (r.get(0), r.get(1)));
    let was = parts_of(&was.as_ref().ok_or("This change isn't waiting to be published any more.")?.0, &was.as_ref().map(|w| w.1.clone()).unwrap_or_default())?;
    txn.execute(
        "UPDATE sepia.onboardings SET sources = $2, ontology = $3, bindings = $4, version = $5, trial = $6, summary = $7, seed = $8,
                draft_saw_values = draft_saw_values OR $9, changed_at = now() WHERE name = $1",
        &[&name, sources, &ontology, &bindings, &version, trial, &summary, seed, &saw_values],
    )
    .map_err(store_problem)?;
    let approved: std::collections::HashMap<&str, (&str, &str)> =
        review["reviewed"].as_array().into_iter().flatten().filter_map(|e| Some((e["part"].as_str()?, (e["hash"].as_str()?, e["by"].as_str()?)))).collect();
    let mut carried = 0;
    for (part, hash) in &now {
        let Some((live_hash, by)) = approved.get(part.as_str()) else { continue };
        // What the types share holds what both added, each of which somebody approved, so together they're approved too.
        let both = part == SHARED && was.iter().find(|(p, _)| p == SHARED).is_some_and(|(_, was)| {
            txn.query_opt("SELECT 1 FROM sepia.onboarding_reviews WHERE name = $1 AND part = $2 AND hash = $3", &[&name, &SHARED, was]).ok().flatten().is_some()
        });
        if live_hash == hash || both {
            txn.execute(
                "INSERT INTO sepia.onboarding_reviews (name, part, hash, reviewed_by, carried_from) VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (name, part) DO UPDATE SET hash = EXCLUDED.hash, reviewed_by = EXCLUDED.reviewed_by, carried_from = EXCLUDED.carried_from, reviewed_at = now()
                 WHERE onboarding_reviews.hash <> EXCLUDED.hash",
                &[&name, part, hash, by, &live.version],
            )
            .map_err(store_problem)?;
            carried += 1;
        }
    }
    txn.commit().map_err(store_problem)?;
    Ok(carried)
}

/// Puts an app's change on top of the model that's live now, if someone published since it was made: the change is
/// worked out again from the same files and choices. So two apps asked for at once both go in, in either order. Refuses,
/// with the change kept as it was, where the two don't fit together, and asks for another look where a part someone
/// approved came out different.
pub(super) fn work_out_again(client: &mut Client, job: &mut Onboarding, dir: &Path) -> Result<(), String> {
    let Ok(inputs) = read_dir(dir) else { return Ok(()) };
    let live = compile_full(&inputs).map_err(|_| format!("The live model in {} doesn't compile, so a change can't be put on top of it.", dir.display()))?;
    let review: Value = std::fs::read_to_string(dir.join("review.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    // A change of an app's tabs keeps the model's version, so which change was published last is looked at too.
    let moved = job.seed["version"] != live.version.as_str() || job.seed.get("apps_from").is_some_and(|from| *from != review["onboarding"]);
    // One made before Sepia kept what it was asked for can't be made again, and publishing says so.
    let asked = job.seed["asked"].clone();
    if !moved || asked.is_null() {
        return Ok(());
    }
    let (name, app) = (job.name.clone(), job.seed["app"].clone());
    let of = |key: &str| app[key].as_str().map(str::to_string);
    let approved = |client: &mut Client, ontology: &str, bindings: &str| -> Result<Vec<String>, String> {
        let reviews = client.query("SELECT part, hash FROM sepia.onboarding_reviews WHERE name = $1", &[&name]).map_err(store_problem)?;
        let reviews: std::collections::HashMap<String, String> = reviews.iter().map(|r| (r.get(0), r.get(1))).collect();
        Ok(parts_of(ontology, bindings)?.into_iter().filter(|(part, hash)| reviews.get(part) == Some(hash)).map(|(part, _)| part).collect())
    };
    let before = approved(client, &job.ontology, &job.bindings)?;
    let by: Option<String> = client.query_one("SELECT started_by FROM sepia.onboardings WHERE name = $1", &[&name]).map_err(store_problem)?.get(0);
    let mut values = std::collections::HashMap::from([("from".to_string(), vec![dir.display().to_string()])]);
    values.extend(by.map(|by| ("by".to_string(), vec![by])));
    for key in ["joins", "views"] {
        values.extend(asked[key].as_str().map(|given| (key.to_string(), vec![given.to_string()])));
    }
    let flags = Flags { positional: Vec::new(), values, allow_samples: false, replace: false, again: true };
    let live_bindings = inputs.bindings.clone().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| "language: \"0.1\"\nsources: {}\nbindings: []\n".to_string());
    let written_in_sepia = asked["written_in_sepia"] == true;
    let made = if let Some(id) = of("install").or_else(|| of("update")) {
        let files: Value = client
            .query_opt("SELECT files FROM sepia.app_files WHERE change = $1 AND app = $2", &[&name, &id])
            .map_err(store_problem)?
            .map(|r| r.get(0))
            .ok_or("Sepia didn't keep the files this app came from, so it can't be put on top of the live model. Install it again.")?;
        let files = files.as_object().into_iter().flatten().filter_map(|(path, text)| Some((path.clone(), text.as_str()?.to_string()))).collect();
        let pack = sepia_schema::apps::pack_from_files(&id, &files)?;
        if of("install").is_some() {
            start_installing(client, &name, &flags, &live, &inputs, &live_bindings, &review, pack, None, written_in_sepia)
        } else {
            start_updating(client, &name, &flags, &live, &inputs, &live_bindings, &review, pack, written_in_sepia)
        }
    } else if let Some(id) = of("edit_views") {
        // Its tabs are given whole, so putting them in would undo what someone else changed of the same app.
        if sepia_schema::apps::installed(&review).into_iter().find(|a| a["app"] == id.as_str()) != Some(asked["was"].clone()) {
            return Err("Someone else changed this app since this change of its tabs started, so publishing it would undo that. Make it again from the app's settings.".to_string());
        }
        start_editing_views(client, &name, &flags, &live, &inputs, &live_bindings, &review, &id)
    } else if let Some(id) = of("uninstall") {
        start_uninstalling(client, &name, &flags, &live, &inputs, &live_bindings, &review, &id)
    } else {
        return Ok(());
    };
    made.map_err(|why| format!("The live model changed since this change was made, and the two don't fit together. {why}"))?;
    job.read_again(client)?;
    let after = approved(client, &job.ontology, &job.bindings)?;
    let there: Vec<String> = parts_of(&job.ontology, &job.bindings)?.into_iter().map(|(part, _)| part).collect();
    let look: Vec<String> = before.into_iter().filter(|part| there.contains(part) && !after.contains(part)).collect();
    if !look.is_empty() {
        return Err(format!("Someone else published changes to {} since this was made. Both are in this change now, so look at those again, then publish.", said_parts(&look)));
    }
    Ok(())
}

/// Starts a change that adds fields to a type Sepia keeps, from a dropped file's columns: each a property of
/// the type and an optional parameter of its create action, which that action sets, so importing the file can fill
/// it. `add` is JSON: the `type`, the `action`, and the `properties`, `params` and `set` to add. Nothing is drafted or
/// tried, since no source fills them: it's reviewed and published like any change, which gives each its column.
pub(super) fn start_adding_fields(client: &mut Client, name: &str, flags: &Flags, live: &Compiled, inputs: &Inputs, live_bindings: &str, review: &Value, add: &str) -> Result<Value, String> {
    let add: Value = serde_json::from_str(add).map_err(|e| format!("The fields to add aren't JSON: {e}."))?;
    let ty = add["type"].as_str().ok_or("Say which type the fields are for, as `type`.")?.to_string();
    let action = add["action"].as_str().ok_or("Say which action makes the type, as `action`.")?.to_string();
    let yaml = |v: &Value| serde_norway::to_value(v).map_err(|e| format!("The fields can't be written: {e}"));
    let mut document: Yaml = serde_norway::from_str(&inputs.ontology).map_err(|e| format!("The live model isn't YAML: {e}"))?;
    let t = document
        .get_mut("object_types")
        .and_then(|types| types.get_mut(ty.as_str()))
        .and_then(Yaml::as_mapping_mut)
        .ok_or_else(|| format!("The live model has no type `{ty}`."))?;
    let mut names = Vec::new();
    {
        let properties = t.entry(Yaml::from("properties")).or_insert_with(|| Yaml::Mapping(Default::default()));
        let properties = properties.as_mapping_mut().ok_or("The type's properties aren't a map.")?;
        for (field, definition) in add["properties"].as_object().into_iter().flatten() {
            if properties.contains_key(field.as_str()) {
                return Err(format!("{ty} already has a field called `{field}`."));
            }
            properties.insert(Yaml::from(field.as_str()), yaml(definition)?);
            names.push(field.clone());
        }
    }
    // A field the type has already may be one the action is only let take, so a change may add no property.
    let taken: Vec<String> = add["params"].as_object().into_iter().flatten().map(|(p, _)| p.clone()).filter(|p| !names.contains(p)).collect();
    if names.is_empty() && taken.is_empty() {
        return Err("Give at least one field to add.".to_string());
    }
    let made = t
        .get_mut("actions")
        .and_then(|actions| actions.get_mut(action.as_str()))
        .and_then(Yaml::as_mapping_mut)
        .ok_or_else(|| format!("{ty} has no action `{action}`."))?;
    {
        let params = made.entry(Yaml::from("params")).or_insert_with(|| Yaml::Mapping(Default::default()));
        let params = params.as_mapping_mut().ok_or("The action's parameters aren't a map.")?;
        for (field, definition) in add["params"].as_object().into_iter().flatten() {
            if params.contains_key(field.as_str()) {
                return Err(format!("`{action}` already has a parameter called `{field}`."));
            }
            params.insert(Yaml::from(field.as_str()), yaml(definition)?);
        }
    }
    let effects = made.get_mut("effects").and_then(Yaml::as_sequence_mut).ok_or_else(|| format!("`{action}` has no effects to set the new fields in."))?;
    let create = effects
        .iter_mut()
        .filter_map(Yaml::as_mapping_mut)
        .find(|e| e.get("create").and_then(Yaml::as_str) == Some(ty.as_str()))
        .ok_or_else(|| format!("`{action}` doesn't make a {ty}, so it can't set the new fields."))?;
    let set = create.entry(Yaml::from("set")).or_insert_with(|| Yaml::Mapping(Default::default()));
    let set = set.as_mapping_mut().ok_or("The action's `set` isn't a map.")?;
    for (field, value) in add["set"].as_object().into_iter().flatten() {
        set.insert(Yaml::from(field.as_str()), yaml(value)?);
    }
    let ontology = serde_norway::to_string(&document).map_err(|e| format!("The draft can't be written: {e}"))?;
    let drafted = compile_full(&Inputs { ontology: ontology.clone(), bindings: Some(live_bindings.to_string()), connectors: inputs.connectors.clone() })
        .map_err(|outcome| format!("The fields to add don't compile with the live model: {}", compile_problems(&outcome)))?;
    let live_parts: Map<String, Value> = parts_of(&inputs.ontology, live_bindings)?.into_iter().map(|(part, hash)| (part, json!(hash))).collect();
    let listed = names.iter().chain(&taken).cloned().collect::<Vec<_>>().join(", ");
    let goal = flags.one("goal").map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).unwrap_or_else(|| format!("Keep {listed} on {ty}, from a spreadsheet."));
    let summary = match (names.is_empty(), taken.is_empty()) {
        (false, true) => format!("Adds {listed} to {ty}, which `{action}` can set, so a spreadsheet's columns can be imported into them."),
        (true, _) => format!("Lets `{action}` set {listed} on {ty}, as it's given, so a spreadsheet's columns can be imported into them."),
        (false, false) => format!("Adds {} to {ty}, and lets `{action}` set them and {}, so a spreadsheet's columns can be imported into them.", names.join(", "), taken.join(", ")),
    };
    let names: Vec<String> = names.into_iter().chain(taken).collect();
    let seed = json!({
        "kind": "add",
        "version": live.version,
        "live_goal": review["goal"],
        "wanted": goal,
        "adds": [ty],
        "fields": names,
        "parts": live_parts,
        "ontology": inputs.ontology,
        "bindings": live_bindings,
        "connectors": inputs.connectors,
        "added_sources": [],
    });
    let trial = json!({ "adds": [ty], "loads_nothing": true });
    let carried = save_worked_out(client, name, flags, live, review, &ontology, live_bindings, &drafted.version, &goal, &summary, seed, trial)?;
    Ok(json!({ "name": name, "state": "drafted", "kind": "add", "starts_from": live.version, "version": drafted.version, "approvals_carried": carried, "fields": names }))
}

/// The compiler's first problems with a model an app change makes, in words, each with its fix.
fn compile_problems(outcome: &sepia_ontology::Outcome) -> String {
    outcome.errors.iter().take(5).map(|d| format!("{}: {} {}", d.path, d.message, d.fix)).collect::<Vec<_>>().join(" ")
}

/// Starts a change that installs an app: the pack in `pack`, joined to the live model as `--joins` says. Its types go
/// in written out whole, linked to the firm's types or taking one over, and its views are checked against the model it
/// makes. Nothing is drafted or tried, since no source fills what it adds: it's reviewed and published like any change,
/// and publishing gives its types their tables at once. A type it takes over loses its bindings, so the rows the store
/// holds from the last sync are where Sepia starts, and a sync no longer writes it.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_installing(client: &mut Client, name: &str, flags: &Flags, live: &Compiled, inputs: &Inputs, live_bindings: &str, review: &Value, pack: sepia_schema::apps::Pack, folder: Option<&Path>, written_in_sepia: bool) -> Result<Value, String> {
    // Every pack is checked by one checker, built in or not: its profiles, templates, transforms and SQL.
    let problems = sepia_schema::apps::custom_problems(&pack, live_bindings);
    if !problems.is_empty() {
        return Err(format!("`{}` isn't installed, because {}", pack.id, problems.join(" ")));
    }
    let mut apps = sepia_schema::apps::installed(review);
    if apps.iter().any(|a| a["app"] == pack.id.as_str()) {
        return Err(format!("{} is installed already. Update it instead, if there's a newer version, or uninstall it first to install it again.", pack.id));
    }
    for needed in pack.app.get("needs").and_then(Yaml::as_sequence).into_iter().flatten().filter_map(Yaml::as_str) {
        if !apps.iter().any(|a| a["app"] == needed) {
            // Each app by the name people see, where the pack it needs is beside it.
            let name = |p: &sepia_schema::apps::Pack| p.app.get("name").and_then(Yaml::as_str).unwrap_or(&p.id).to_string();
            let theirs = folder.and_then(|f| sepia_schema::apps::read_pack(&f.join(needed)).ok()).map(|p| name(&p)).unwrap_or_else(|| needed.to_string());
            let ours = name(&pack);
            return Err(format!("{ours} needs {theirs}, which isn't installed. Install {theirs} first, from Build's Apps, then install {ours}."));
        }
    }
    let joins: Value = match flags.one("joins") {
        Some(given) => serde_json::from_str(&given).map_err(|e| format!("`--joins` isn't JSON: {e}"))?,
        None => Value::Null,
    };
    let needed: Vec<Value> = apps.iter().filter(|a| pack.app.get("needs").and_then(Yaml::as_sequence).into_iter().flatten().any(|n| n.as_str() == a["app"].as_str())).cloned().collect();
    let installed = sepia_schema::apps::install_with(&inputs.ontology, live_bindings, &inputs.connectors, &pack, &joins, &needed)?;
    let app_name = installed.record["name"].as_str().unwrap_or(&pack.id).to_string();
    let drafted = compile_full(&Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors: installed.connectors.clone() })
        .map_err(|outcome| format!("With {app_name} installed, the model doesn't compile, so it isn't installed: {} If a name clashes, install the app's type under another name (`as`) or link it instead.", compile_problems(&outcome)))?;
    let mut entries = installed.record.clone();
    let problems = sepia_schema::apps::installed_problems(&installed, &drafted);
    if !problems.is_empty() {
        return Err(format!("{app_name} isn't installed, because it doesn't fit the model: {} Fix it in the app's files, then install it again.", problems.join(" ")));
    }
    // Its staged transforms join the model's, and fill nothing less protected than the sources they read.
    let live_transforms = flags.one("from").and_then(|dir| std::fs::read_to_string(Path::new(&dir).join(sepia_schema::transforms::FILE)).ok()).filter(|t| !t.trim().is_empty());
    let transforms = sepia_schema::apps::install_transforms(live_transforms.as_deref(), &pack)?;
    let below = sepia_schema::apps::floor_problems(&drafted, transforms.as_deref());
    if !below.is_empty() {
        return Err(format!("{app_name} isn't installed, because {}", below.join(" ")));
    }
    entries["installed_by"] = json!(flags.one("by"));
    entries["change"] = json!(name);
    // An app a workspace or an AI wrote sends nothing through an operation the model didn't have until a person
    // reviews it.
    if written_in_sepia {
        entries["reviews_needed"] = json!(sepia_schema::apps::new_operations(&pack, &inputs.connectors));
    }
    apps.push(entries.clone());
    let added: Vec<&str> = installed.record["added"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let bound: Vec<&str> = installed.record["bound"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let kept: Vec<&str> = added.iter().copied().filter(|t| !bound.contains(t)).collect();
    let mut said = Vec::new();
    if !kept.is_empty() {
        said.push(format!("adds {}, which Sepia keeps", kept.join(", ")));
    }
    if !bound.is_empty() {
        let sources: Vec<String> = installed.record["sources_added"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| format!("`{s}`")).collect();
        let from = if sources.is_empty() { "a source the model reads already".to_string() } else { format!("the source {}, which a sync reads once its login is set", sources.join(" and ")) };
        said.push(format!("adds {}, read from {from}", bound.join(", ")));
    }
    for link in installed.record["links"].as_array().into_iter().flatten() {
        said.push(format!("links {} to the model's {}", link["type"].as_str().unwrap_or_default(), link["to"].as_str().unwrap_or_default()));
    }
    for (theirs, ty) in installed.record["taken_over"].as_object().into_iter().flatten() {
        said.push(format!("lets its {theirs} take over {}, which Sepia keeps from now on: the rows the store holds are where it starts, and a sync no longer writes it", ty.as_str().unwrap_or_default()));
    }
    for (ty, more) in installed.record["compartments"].as_object().into_iter().flatten() {
        let more: Vec<&str> = more.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        said.push(format!("reads {ty} only in {}, as what it's raised from is", more.join(" and ")));
    }
    // A system only its actions call, such as a mailbox, isn't a source: say where its login comes from.
    let sources: Vec<&str> = installed.record["sources_added"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    for system in installed.record["connectors_added"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s| !sources.contains(s)) {
        said.push(format!("adds the system `{system}`, whose login is set where Sepia runs as {} or given once in Sepia, and never comes from the app", crate::source::dsn_env(system)));
    }
    let steps: Vec<String> = installed.record["transforms_added"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| format!("`{s}`")).collect();
    if !steps.is_empty() {
        said.push(format!("stages its sources in the transform steps {}", steps.join(", ")));
    }
    for op in entries["reviews_needed"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        said.push(format!("calls `{op}`, which a person reviews in Build's Apps before anything is sent"));
    }
    let summary = if bound.is_empty() {
        format!("Installs the app {app_name}: it {}. Each type gets its table when this is published, and its records are made and changed only by its actions.", said.join("; it "))
    } else {
        format!("Installs the app {app_name}: it {}. What Sepia keeps gets its table when this is published, and what a source fills gets its records from the next sync.", said.join("; it "))
    };
    let goal = format!("Install {app_name}.");
    let live_parts: Map<String, Value> = parts_of(&inputs.ontology, live_bindings)?.into_iter().map(|(part, hash)| (part, json!(hash))).collect();
    let seed = json!({
        "kind": "app",
        "version": live.version,
        "live_goal": review["goal"],
        "wanted": goal,
        "app": { "install": pack.id, "name": app_name },
        "asked": { "joins": flags.one("joins"), "written_in_sepia": written_in_sepia },
        "apps": apps,
        // The change that published the live model, so publishing this can tell another change published since.
        "apps_from": review["onboarding"],
        "parts": live_parts,
        "ontology": inputs.ontology,
        "bindings": live_bindings,
        "connectors": installed.connectors,
        "added_sources": [],
    });
    let mut seed = seed;
    if pack.transforms.is_some() {
        seed["transforms"] = json!(transforms);
    }
    let trial = json!({ "app": pack.id, "adds": added, "taken_over": installed.record["taken_over"], "reads": installed.record["sources_added"], "loads_nothing": true });
    let carried = save_worked_out(client, name, flags, live, review, &installed.ontology, &installed.bindings, &drafted.version, &goal, &summary, seed, trial)?;
    keep_files(client, name, &pack)?;
    Ok(json!({
        "name": name, "state": "drafted", "kind": "app", "starts_from": live.version, "version": drafted.version, "approvals_carried": carried,
        "installs": pack.id, "adds": added, "links": installed.record["links"], "taken_over": installed.record["taken_over"],
    }))
}

/// Keeps the files a change installs or updates an app from, so a later update can tell what the app put in the model
/// from what the firm changed since.
fn keep_files(client: &mut Client, change: &str, pack: &sepia_schema::apps::Pack) -> Result<(), String> {
    client
        .execute(
            "INSERT INTO sepia.app_files (change, app, files) VALUES ($1, $2, $3) ON CONFLICT (change, app) DO UPDATE SET files = EXCLUDED.files, at = now()",
            &[&change, &pack.id, &json!(pack.files)],
        )
        .map(|_| ())
        .map_err(store_problem)
}

/// Starts a change that updates an installed app to `pack`, its newer version, keeping what the firm changed itself. Its
/// types keep the names and links they have, `--joins` says how any it adds join the model, and it's reviewed and
/// published like an install. Says which parts of the live model it would let anyone see more of, so those are looked
/// at before it's published.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_updating(client: &mut Client, name: &str, flags: &Flags, live: &Compiled, inputs: &Inputs, live_bindings: &str, review: &Value, pack: sepia_schema::apps::Pack, written_in_sepia: bool) -> Result<Value, String> {
    let mut apps = sepia_schema::apps::installed(review);
    let Some(at) = apps.iter().position(|a| a["app"] == pack.id.as_str()) else {
        return Err(format!("`{}` isn't installed, so there's nothing to update. Install it from Build's Apps.", pack.id));
    };
    let record = apps[at].clone();
    let app_name = record["name"].as_str().unwrap_or(&pack.id).to_string();
    let problems = sepia_schema::apps::custom_problems(&pack, live_bindings);
    if !problems.is_empty() {
        return Err(format!("{app_name} isn't updated, because {}", problems.join(" ")));
    }
    let change = record["change"].as_str().unwrap_or_default().to_string();
    let files: Option<Value> = client.query_opt("SELECT files FROM sepia.app_files WHERE change = $1 AND app = $2", &[&change, &pack.id]).map_err(store_problem)?.map(|r| r.get(0));
    let Some(files) = files else {
        return Err(format!("Sepia didn't keep the files {app_name} was installed from, so it can't tell what was changed since. Uninstall {app_name} and install it again: its records stay."));
    };
    let files: std::collections::BTreeMap<String, String> = files.as_object().into_iter().flatten().filter_map(|(path, text)| Some((path.clone(), text.as_str()?.to_string()))).collect();
    let was = sepia_schema::apps::pack_from_files(&pack.id, &files)?;
    if sepia_schema::apps::same_files(&was.files, &pack.files) {
        return Err(format!("{app_name} is up to date already."));
    }
    if sepia_schema::apps::version_of(&pack) < sepia_schema::apps::version_of(&was) {
        return Err(format!("The installed {app_name} is newer than this one, so there's nothing to update. To go back to an earlier version, roll the change that updated it back in Build's Changes."));
    }
    let needs: Vec<&str> = pack.app.get("needs").and_then(Yaml::as_sequence).into_iter().flatten().filter_map(Yaml::as_str).collect();
    if let Some(missing) = needs.iter().find(|n| !apps.iter().any(|a| a["app"] == **n)) {
        return Err(format!("The new version of {app_name} needs `{missing}`, which isn't installed. Install it first, from Build's Apps, then update {app_name}."));
    }
    let needed: Vec<Value> = apps.iter().filter(|a| needs.iter().any(|n| a["app"] == *n)).cloned().collect();
    let joins: Value = match flags.one("joins") {
        Some(given) => serde_json::from_str(&given).map_err(|e| format!("`--joins` isn't JSON: {e}"))?,
        None => Value::Null,
    };
    let live_transforms = flags.one("from").and_then(|dir| std::fs::read_to_string(Path::new(&dir).join(sepia_schema::transforms::FILE)).ok()).filter(|t| !t.trim().is_empty());
    let sepia_schema::apps::Updated { installed, transforms } = sepia_schema::apps::update(inputs, live_bindings, live_transforms.as_deref(), &record, &was, &pack, &joins, &needed)?;
    let drafted = compile_full(&Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors: installed.connectors.clone() })
        .map_err(|outcome| format!("With {app_name} updated, the model doesn't compile, so it isn't updated: {} Something in the model uses what the new version changed. Change that first, by growing the model, then update again.", compile_problems(&outcome)))?;
    let mut problems = sepia_schema::apps::installed_problems(&installed, &drafted);
    problems.extend(sepia_schema::apps::floor_problems(&drafted, transforms.as_deref()));
    // The store keeps a value as the kind it is, so a property its records hold already can't become another.
    for (ty, t) in &drafted.ontology.object_types {
        for (property, p) in &t.properties {
            let was = live.ontology.object_types.get(ty).and_then(|t| t.properties.get(property));
            if was.is_some_and(|was| sepia_schema::columns_of(property, was) != sepia_schema::columns_of(property, p)) {
                problems.push(format!("it changes {ty}'s `{property}` from one kind of value to another, which Sepia can't do to records it holds. Give the new one its own name in the app's files."));
            }
        }
    }
    if !problems.is_empty() {
        return Err(format!("{app_name} isn't updated, because {}", problems.join(" ")));
    }
    let mut entries = installed.record.clone();
    entries["change"] = json!(name);
    entries["updated_by"] = json!(flags.one("by"));
    if written_in_sepia {
        let without = sepia_schema::apps::uninstall_connectors(&inputs.connectors, &record, "{}");
        entries["reviews_needed"] = json!(sepia_schema::apps::new_operations(&pack, &without));
    }
    let said = sepia_schema::apps::update_changes(&inputs.ontology, &installed.ontology, &record, &entries);
    let before = Checker::new(&live.ontology, live.bindings.as_ref(), &live.profiles);
    before.run();
    let after = Checker::new(&drafted.ontology, drafted.bindings.as_ref(), &drafted.profiles);
    after.run();
    let lowers: Vec<String> = parts_of(&installed.ontology, &installed.bindings)?.into_iter().map(|(part, _)| part).filter(|part| sepia_schema::review::lowers(&before, &after, part)).collect();
    apps[at] = entries;
    let mut summary = format!("Updates the app {app_name} to version {}", installed.record["version"]);
    summary.push_str(&if said.is_empty() { ".".to_string() } else { format!(": it {}.", said.join("; it ")) });
    summary.push_str(" What was changed here since it was installed stays, and so do its records.");
    if !lowers.is_empty() {
        summary.push_str(" It lets people see or do more with something they have already, so someone looks at it before it's published.");
    }
    let goal = format!("Update {app_name}.");
    let live_parts: Map<String, Value> = parts_of(&inputs.ontology, live_bindings)?.into_iter().map(|(part, hash)| (part, json!(hash))).collect();
    let mut seed = json!({
        "kind": "app",
        "version": live.version,
        "live_goal": review["goal"],
        "wanted": goal,
        "app": { "update": pack.id, "name": app_name },
        "asked": { "joins": flags.one("joins"), "written_in_sepia": written_in_sepia },
        "apps": apps,
        // The change that published the live model, so publishing this can tell another change published since.
        "apps_from": review["onboarding"],
        "parts": live_parts,
        "ontology": inputs.ontology,
        "bindings": live_bindings,
        "connectors": installed.connectors,
        "added_sources": [],
    });
    if was.transforms.is_some() || pack.transforms.is_some() {
        seed["transforms"] = json!(transforms);
    }
    let trial = json!({ "app": pack.id, "changes": said, "loads_nothing": true });
    let carried = save_worked_out(client, name, flags, live, review, &installed.ontology, &installed.bindings, &drafted.version, &goal, &summary, seed, trial)?;
    keep_files(client, name, &pack)?;
    Ok(json!({
        "name": name, "state": "drafted", "kind": "app", "starts_from": live.version, "version": drafted.version, "approvals_carried": carried,
        "updates": pack.id, "changes": said, "lowers": lowers.len(),
    }))
}

/// A pack a workspace or an AI wrote in Sepia, as `sepia.packs` keeps it: its files, read as a built-in pack's are.
pub(super) fn custom_pack(client: &mut Client, app: &str) -> Result<sepia_schema::apps::Pack, String> {
    let row = client
        .query_opt("SELECT files FROM sepia.packs WHERE id = $1 AND origin <> 'builtin'", &[&app])
        .map_err(store_problem)?
        .ok_or_else(|| format!("There's no app called `{app}` saved in Sepia. Save it in Build's Apps first, then install it."))?;
    let files: Value = row.get(0);
    let files: std::collections::BTreeMap<String, String> = files.as_object().into_iter().flatten().filter_map(|(path, text)| Some((path.clone(), text.as_str()?.to_string()))).collect();
    sepia_schema::apps::pack_from_files(app, &files)
}

/// Starts a change that edits an installed app's views from its settings: its tabs, their order, what each shows and
/// how, in `--views`, as its app.yaml has them with its types under their installed names. The model itself doesn't
/// change, so every part keeps its approval; the change is the app's screens, which publishing keeps with the version,
/// and rolling it back puts them back as they were. The views are checked against the live model as an install's are.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_editing_views(client: &mut Client, name: &str, flags: &Flags, live: &Compiled, inputs: &Inputs, live_bindings: &str, review: &Value, app: &str) -> Result<Value, String> {
    let mut apps = sepia_schema::apps::installed(review);
    let Some(at) = apps.iter().position(|a| a["app"] == app) else {
        return Err(format!("`{app}` isn't installed, so it has no tabs to change. Install it from Build's Apps first."));
    };
    let given: Value = serde_json::from_str(&flags.one("views").ok_or("Say what the app's views become, with --views JSON: its name, icon and entries, as app.yaml has them.")?)
        .map_err(|e| format!("`--views` isn't JSON: {e}"))?;
    let given: Yaml = serde_norway::to_value(&given).map_err(|e| e.to_string())?;
    let before = apps[at].clone();
    let after = sepia_schema::apps::edit_views(&before, &given, &live.ontology).map_err(|problems| format!("The app's tabs weren't changed, because {}", problems.join(" ")))?;
    let app_name = after["name"].as_str().unwrap_or(app).to_string();
    let said = sepia_schema::apps::view_changes(&before, &after);
    if said.is_empty() {
        return Err(format!("This leaves {app_name}'s tabs as they are, so there's nothing to change. Change a tab, a column or a view first."));
    }
    let mut kept = after;
    kept["views_changed_by"] = json!(flags.one("by"));
    kept["views_change"] = json!(name);
    apps[at] = kept;
    let summary = format!("Changes {app_name}'s tabs: it {}. The model itself stays as it is, so nothing is loaded and no part needs reviewing again; publishing shows the tabs to everyone, each at their own clearance.", said.join("; it "));
    let goal = format!("Change {app_name}'s tabs.");
    let live_parts: Map<String, Value> = parts_of(&inputs.ontology, live_bindings)?.into_iter().map(|(part, hash)| (part, json!(hash))).collect();
    let seed = json!({
        "kind": "app",
        "version": live.version,
        "live_goal": review["goal"],
        "wanted": goal,
        "app": { "edit_views": app, "name": app_name },
        "asked": { "views": flags.one("views"), "was": before },
        "apps": apps,
        // The change that published the live model, so publishing this can tell another change published since.
        "apps_from": review["onboarding"],
        "parts": live_parts,
        "ontology": inputs.ontology,
        "bindings": live_bindings,
        "connectors": inputs.connectors,
        "added_sources": [],
    });
    let trial = json!({ "app": app, "views": said, "loads_nothing": true });
    let carried = save_worked_out(client, name, flags, live, review, &inputs.ontology, live_bindings, &live.version, &goal, &summary, seed, trial)?;
    Ok(json!({ "name": name, "state": "drafted", "kind": "app", "starts_from": live.version, "version": live.version, "approvals_carried": carried, "edits_views": app, "changes": said }))
}

/// Starts a change that uninstalls an app, from what its install recorded: the types it added go, and so does what it
/// added to a type it took over. Their rows stay in the store, so nothing Sepia kept is lost, and installing the app
/// again finds them. A type it took over stays Sepia's: giving it back to its source would let a sync write over what
/// was changed in Sepia since, so that's a change of its own, by growing the model.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_uninstalling(client: &mut Client, name: &str, flags: &Flags, live: &Compiled, inputs: &Inputs, live_bindings: &str, review: &Value, app: &str) -> Result<Value, String> {
    let mut apps = sepia_schema::apps::installed(review);
    let Some(at) = apps.iter().position(|a| a["app"] == app) else {
        let names: Vec<&str> = apps.iter().filter_map(|a| a["app"].as_str()).collect();
        return Err(if names.is_empty() { format!("`{app}` isn't installed: no app is.") } else { format!("`{app}` isn't installed. The apps installed are {}.", names.join(", ")) });
    };
    let record = apps.remove(at);
    if let Some(needing) = apps.iter().find(|a| a["needs"].as_array().is_some_and(|n| n.iter().any(|n| n == app))) {
        let (theirs, ours) = (needing["name"].as_str().unwrap_or_default(), record["name"].as_str().unwrap_or(app));
        return Err(format!("{theirs} needs {ours}, so uninstall {theirs} first, then {ours}."));
    }
    let app_name = record["name"].as_str().unwrap_or(app).to_string();
    let ontology = sepia_schema::apps::uninstall(&inputs.ontology, &record)?;
    let bindings = sepia_schema::apps::uninstall_bindings(live_bindings, &record)?;
    let connectors = sepia_schema::apps::uninstall_connectors(&inputs.connectors, &record, &bindings);
    let live_transforms = flags.one("from").and_then(|dir| std::fs::read_to_string(Path::new(&dir).join(sepia_schema::transforms::FILE)).ok()).filter(|t| !t.trim().is_empty());
    let transforms = sepia_schema::apps::uninstall_transforms(live_transforms.as_deref(), &record)?;
    let drafted = compile_full(&Inputs { ontology: ontology.clone(), bindings: Some(bindings.clone()), connectors: connectors.clone() })
        .map_err(|outcome| format!("Without {app_name}, the model doesn't compile, because something else in it uses what {app_name} added: {} Take that out first, by growing the model, then uninstall again.", compile_problems(&outcome)))?;
    let removed: Vec<&str> = record["added"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let kept: Vec<&str> = record["taken_over"].as_object().into_iter().flatten().filter_map(|(_, t)| t.as_str()).collect();
    let mut summary = format!("Uninstalls the app {app_name}: it takes out {}. Their records stay in the store, so installing {app_name} again finds them.", removed.join(", "));
    if !kept.is_empty() {
        summary.push_str(&format!(" {} stays Sepia's, without what {app_name} added to it, and a sync still doesn't write it.", kept.join(", ")));
    }
    let goal = format!("Uninstall {app_name}.");
    let live_parts: Map<String, Value> = parts_of(&inputs.ontology, live_bindings)?.into_iter().map(|(part, hash)| (part, json!(hash))).collect();
    let seed = json!({
        "kind": "app",
        "version": live.version,
        "live_goal": review["goal"],
        "wanted": goal,
        "app": { "uninstall": app, "name": app_name },
        "asked": {},
        "apps": apps,
        // The change that published the live model, so publishing this can tell another change published since.
        "apps_from": review["onboarding"],
        "parts": live_parts,
        "ontology": inputs.ontology,
        "bindings": live_bindings,
        "connectors": connectors,
        "added_sources": [],
    });
    let mut seed = seed;
    if record["transforms_added"].as_array().is_some_and(|a| !a.is_empty()) {
        seed["transforms"] = json!(transforms);
    }
    let trial = json!({ "app": app, "removes": removed, "loads_nothing": true });
    let carried = save_worked_out(client, name, flags, live, review, &ontology, &bindings, &drafted.version, &goal, &summary, seed, trial)?;
    Ok(json!({ "name": name, "state": "drafted", "kind": "app", "starts_from": live.version, "version": drafted.version, "approvals_carried": carried, "uninstalls": app, "removes": removed }))
}
