//! A draft beside the live model, for a person to review part by part, and publishing it: what nobody approved goes
//! out at the top, the model's folder is written whole, the version is kept, and a model with types Sepia owns is
//! applied to the store at once. Nothing here calls a model, so all of it is the same whoever drafted the change.

use crate::profile;
use postgres::Client;
use sepia_ontology::check::Checker;
use sepia_ontology::model::Binding;
use sepia_ontology::{Compiled, Inputs, compile_full, read_dir};
use sepia_schema::review::{SHARED, parts_of, yaml_at};
use serde_json::{Map, Value, json};
use serde_norway::Value as Yaml;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::draft::{binding_tables, sensitive_reads, seed_without_values};
use super::together::bring_up_to_date;
use super::worked_out::work_out_again;
use super::{Onboarding, store_problem};

fn set_level(requirement: &mut Yaml, top: &str) {
    if let Some(map) = requirement.as_mapping_mut() {
        map.insert(Yaml::from("level"), Yaml::from(top));
    }
}

/// Raises what nobody reviewed to the highest level. A type's records can then only be read at that level, and an
/// action on it needs that level and two people's approval.
fn harden(ontology: &str, unreviewed: &[String], top: &str) -> Result<String, String> {
    if unreviewed.is_empty() {
        return Ok(ontology.to_string());
    }
    let mut document: Yaml = serde_norway::from_str(ontology).map_err(|e| format!("The draft isn't YAML: {e}"))?;
    if unreviewed.iter().any(|p| p == SHARED) {
        for (_, kind) in document.get_mut("documents").and_then(|d| d.get_mut("kinds")).and_then(Yaml::as_mapping_mut).into_iter().flatten() {
            if let Some(read) = kind.get_mut("read") {
                set_level(read, top);
            }
        }
    }
    let types = document.get_mut("object_types").and_then(Yaml::as_mapping_mut).ok_or("The draft has no object types.")?;
    for (name, definition) in types.iter_mut() {
        let Some(ty) = name.as_str() else { continue };
        let whole_type = unreviewed.iter().any(|p| p == ty);
        if whole_type && let Some(security) = definition.get_mut("security").and_then(Yaml::as_mapping_mut) {
            if let Some(read) = security.get_mut("read") {
                set_level(read, top);
            }
            for group in ["properties", "links", "functions"] {
                for (_, requirement) in security.get_mut(group).and_then(Yaml::as_mapping_mut).into_iter().flatten() {
                    set_level(requirement, top);
                }
            }
            // A condition can only raise a record above where its type starts, and there's nothing above this.
            if let Some(raises) = security.get_mut("raise").and_then(Yaml::as_sequence_mut) {
                raises.retain(|raise| raise.get("when").is_none());
            }
        }
        let names: Vec<String> = definition.get("actions").and_then(Yaml::as_mapping).into_iter().flatten().filter_map(|(a, _)| a.as_str().map(str::to_string)).collect();
        for action in names.iter().filter(|a| whole_type || unreviewed.iter().any(|p| *p == format!("{ty}.{a}"))) {
            if let Some(entry) = definition.get_mut("security").and_then(|s| s.get_mut("actions")).and_then(|a| a.get_mut(action.as_str())).and_then(Yaml::as_mapping_mut) {
                let run = entry.entry(Yaml::from("run")).or_insert_with(|| Yaml::Mapping(Default::default()));
                set_level(run, top);
                entry.insert(Yaml::from("eyes"), Yaml::from(4));
            }
            let params = definition.get_mut("actions").and_then(|a| a.get_mut(action.as_str())).and_then(|a| a.get_mut("params")).and_then(Yaml::as_mapping_mut);
            for (_, param) in params.into_iter().flatten() {
                if let Some(security) = param.get_mut("security") {
                    set_level(security, top);
                }
            }
        }
    }
    serde_norway::to_string(&document).map_err(|e| e.to_string())
}

/// Source columns that look sensitive and that this draft brings in without anything extra protecting them, so a
/// reviewer sees them first.
fn sensitive_unprotected(compiled: &Compiled, checker: &Checker<'_>, profile: &Value, ty: &str) -> Vec<Value> {
    let Some(bindings) = &compiled.bindings else { return Vec::new() };
    let levels = &compiled.ontology.levels;
    sensitive_reads(bindings, profile, ty)
        .into_iter()
        .filter_map(|(property, column, why)| {
            let need = checker.member_need(ty, property);
            let protected = need.level >= levels.len() / 2 || !need.compartments.is_empty();
            (!protected).then(|| json!({ "property": property, "column": column, "why_it_looks_sensitive": why, "level": levels[need.level] }))
        })
        .collect()
}

/// Who approved each part, of which hash, and for an approval that came with the live model, its version.
struct Review {
    hash: String,
    by: String,
    carried_from: Option<String>,
}

fn reviews_of(client: &mut Client, name: &str) -> Result<HashMap<String, Review>, String> {
    let rows = client.query("SELECT part, hash, reviewed_by, carried_from FROM sepia.onboarding_reviews WHERE name = $1", &[&name]).map_err(store_problem)?;
    Ok(rows.iter().map(|r| (r.get(0), Review { hash: r.get(1), by: r.get(2), carried_from: r.get(3) })).collect())
}

/// How a drafted part stands beside the live model's, by the hash of each: `unchanged`, `changed` or `new`.
fn from_live(live_parts: &Map<String, Value>, part: &str, hash: &str) -> &'static str {
    match live_parts.get(part).and_then(Value::as_str) {
        Some(live) if live == hash => "unchanged",
        Some(_) => "changed",
        None => "new",
    }
}

/// The live model's parts a draft takes out.
fn removed_from_live<'l>(live_parts: &'l Map<String, Value>, drafted: &[(String, String)]) -> Vec<&'l String> {
    live_parts.keys().filter(|p| !drafted.iter().any(|(d, _)| d == *p)).collect()
}

/// What a draft publishes as reviewed, with who approved each part, and the parts that go out at the top because nobody
/// approved them as they are now. An approval holds only for the hash a person saw. A part nobody approved that `stays`
/// as it's live is in neither, since raising it would hide what the change never touched.
fn sort_by_review(drafted: Vec<(String, String)>, reviews: &HashMap<String, Review>, stays: impl Fn(&str, &str) -> bool) -> (Vec<Value>, Vec<String>) {
    let mut reviewed = Vec::new();
    let mut unreviewed = Vec::new();
    let mut staying = Vec::new();
    for (part, hash) in drafted {
        match reviews.get(&part) {
            Some(r) if r.hash == hash => reviewed.push(json!({ "part": part, "by": r.by, "hash": hash, "carried_from": r.carried_from })),
            _ if stays(&part, &hash) => staying.push(part),
            _ => unreviewed.push(part),
        }
    }
    // An action goes out at the top with a type nobody approved, so its own approval isn't for what's published.
    let with_their_type: Vec<String> = reviewed
        .iter()
        .filter_map(|r| r["part"].as_str())
        .chain(staying.iter().map(String::as_str))
        .filter(|part| part.split_once('.').is_some_and(|(ty, _)| unreviewed.iter().any(|u| u == ty)))
        .map(str::to_string)
        .collect();
    reviewed.retain(|r| !with_their_type.iter().any(|p| r["part"] == p.as_str()));
    unreviewed.extend(with_their_type);
    (reviewed, unreviewed)
}

/// A part as the live model has it, written the way the packet writes a draft's.
fn live_definition(document: &Yaml, bound: &Yaml, part: &str) -> Value {
    let value = |y: Option<&Yaml>| serde_json::to_value(y).unwrap_or(Value::Null);
    if part == SHARED {
        let shared: Map<String, Value> = ["compartments", "interfaces", "documents"].iter().map(|key| (key.to_string(), value(document.get(*key)))).chain([("sources".to_string(), value(bound.get("sources")))]).collect();
        return json!({ "definition": shared });
    }
    match part.split_once('.') {
        None => {
            let written: Vec<&Yaml> = bound.get("bindings").and_then(Yaml::as_sequence).into_iter().flatten().filter(|b| b.get("object_type").and_then(Yaml::as_str) == Some(part)).collect();
            json!({ "definition": value(yaml_at(document, &["object_types", part])), "bindings": serde_json::to_value(written).unwrap_or(Value::Null) })
        }
        Some((ty, action)) => json!({
            "definition": value(yaml_at(document, &["object_types", ty, "actions", action])),
            "security": value(yaml_at(document, &["object_types", ty, "security", "actions", action])),
        }),
    }
}

/// Everything a reviewer needs in one place.
pub fn packet(client: &mut Client, job: &Onboarding) -> Result<Value, String> {
    let mut out = json!({
        "name": job.name,
        "goal": job.whole_goal(),
        "state": job.state,
        "summary": job.summary,
        "guesses": job.guesses,
        "notes": job.notes,
        "samples_allowed_by": job.samples_allowed_by,
    });
    if job.starts_from_live() {
        // A person in the manager can read what failed as it is. Only a model gets it by shape.
        out["seed"] = json!({
            "kind": job.seed["kind"],
            "starts_from": job.seed["version"],
            "live_goal": job.seed["live_goal"],
            "wanted": job.seed["wanted"],
            "added_sources": job.seed["added_sources"],
            "failed": job.seed["failed"],
        });
    }
    let tables = job.profile["tables"].as_array().cloned().unwrap_or_default();
    out["profile"] = json!({ "tables": job.profile["table_count"], "rows": job.profile["total_rows"], "problems": job.profile["problems"] });
    if job.ontology.trim().is_empty() {
        return Ok(out);
    }
    let compiled = match compile_full(&job.inputs()) {
        Ok(compiled) => compiled,
        Err(outcome) => {
            out["compiles"] = json!(false);
            out["errors"] = json!(outcome.errors.iter().map(|d| json!({ "at": d.path, "message": d.message })).collect::<Vec<_>>());
            return Ok(out);
        }
    };
    out["compiles"] = json!(true);
    out["warnings"] = json!(compiled.warnings.iter().map(|d| json!({ "at": d.path, "message": d.message })).collect::<Vec<_>>());
    let checker = Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    checker.run();
    let document: Yaml = serde_norway::from_str(&job.ontology).map_err(|e| e.to_string())?;
    let bound: Yaml = serde_norway::from_str(&job.bindings).unwrap_or(Yaml::Null);
    let reviews = reviews_of(client, &job.name)?;
    let live_parts = job.seed["parts"].as_object().cloned().unwrap_or_default();
    let live_document: Yaml = job.seed["ontology"].as_str().and_then(|t| serde_norway::from_str(t).ok()).unwrap_or(Yaml::Null);
    let live_bound: Yaml = job.seed["bindings"].as_str().and_then(|t| serde_norway::from_str(t).ok()).unwrap_or(Yaml::Null);
    let mut parts = Vec::new();
    let mut used: BTreeSet<String> = BTreeSet::new();
    let drafted = parts_of(&job.ontology, &job.bindings)?;
    for (part, hash) in &drafted {
        let part = part.clone();
        let review = match reviews.get(&part) {
            Some(r) if r.hash == *hash => json!({ "state": "approved", "by": r.by, "carried_from": r.carried_from }),
            Some(r) => json!({ "state": "changed_since_approval", "by": r.by, "carried_from": r.carried_from }),
            None => json!({ "state": "not_reviewed" }),
        };
        let mut entry = json!({ "part": part, "review": review });
        if job.starts_from_live() {
            let live = live_parts.get(&part).and_then(Value::as_str);
            entry["from_live"] = json!(from_live(&live_parts, &part, hash));
            // What's live now, beside the draft, so a reviewer sees what changed.
            if live.is_some_and(|live| live != hash) {
                entry["live"] = live_definition(&live_document, &live_bound, &part);
            }
        }
        if part == SHARED {
            entry["definition"] = json!({
                "compartments": serde_json::to_value(document.get("compartments")).unwrap_or(Value::Null),
                "interfaces": serde_json::to_value(document.get("interfaces")).unwrap_or(Value::Null),
                "documents": serde_json::to_value(document.get("documents")).unwrap_or(Value::Null),
                "sources": serde_json::to_value(bound.get("sources")).unwrap_or(Value::Null),
            });
            parts.push(entry);
            continue;
        }
        match part.split_once('.') {
            None => {
                let definition = yaml_at(&document, &["object_types", &part]);
                entry["definition"] = serde_json::to_value(definition).unwrap_or(Value::Null);
                entry["trial"] = job.trial["types"][&part].clone();
                let its: Vec<&Binding> = compiled.bindings.iter().flat_map(|b| &b.bindings).filter(|b| b.object_type == part).collect();
                let read: Vec<String> = its.iter().flat_map(|b| binding_tables(b)).collect();
                used.extend(read.iter().map(|t| t.to_lowercase()));
                entry["source_tables"] = json!(read);
                // Every binding whole, because which column fills which property is what a reviewer checks.
                let written: Vec<&Yaml> = bound.get("bindings").and_then(Yaml::as_sequence).into_iter().flatten().filter(|b| b.get("object_type").and_then(Yaml::as_str) == Some(part.as_str())).collect();
                entry["bindings"] = serde_json::to_value(written).unwrap_or(Value::Null);
                entry["sensitive_without_protection"] = json!(sensitive_unprotected(&compiled, &checker, &job.profile, &part));
            }
            Some((ty, action)) => {
                entry["definition"] = serde_json::to_value(yaml_at(&document, &["object_types", ty, "actions", action])).unwrap_or(Value::Null);
                entry["security"] = serde_json::to_value(yaml_at(&document, &["object_types", ty, "security", "actions", action])).unwrap_or(Value::Null);
            }
        }
        parts.push(entry);
    }
    out["parts"] = json!(parts);
    if job.starts_from_live() {
        out["removed_from_live"] = json!(removed_from_live(&live_parts, &drafted));
    }
    let mut left_out: Vec<&Value> = tables.iter().filter(|t| !used.contains(&t["table"].as_str().unwrap_or_default().to_lowercase())).collect();
    left_out.sort_by_key(|t| -t["rows"].as_i64().unwrap_or(0));
    out["tables_left_out"] = json!({ "count": left_out.len(), "largest": left_out.iter().take(15).map(|t| json!({ "table": t["table"], "rows": t["rows"] })).collect::<Vec<_>>() });
    out["trial"] = json!({ "links": job.trial["links"], "quarantine": job.trial["quarantine"], "quarantine_total": job.trial["quarantine_total"], "flags": job.trial["flags"], "only_partly_read": job.trial["only_partly_read"] });
    Ok(out)
}

/// A person approves parts, or with none named, all of them. `saw` is each part as they were shown it, as PART=HASH
/// with at least 16 characters of its hash, so a part that was drafted again since isn't approved unseen.
pub fn approve(client: &mut Client, job: &Onboarding, by: &str, wanted: &[String], saw: &[String]) -> Result<Value, String> {
    if job.state != "drafted" {
        return Err(format!("There's no finished draft to approve: this onboarding is `{}`.", job.state));
    }
    let parts = parts_of(&job.ontology, &job.bindings)?;
    for shown in saw {
        let (part, hash) = shown.split_once('=').filter(|(_, hash)| hash.len() >= 16).ok_or("Give `--saw` as PART=HASH, with at least 16 characters of the hash.")?;
        if !parts.iter().any(|(p, h)| p == part && h.starts_with(hash)) {
            return Err("This changed since you opened it. Look at it again.".to_string());
        }
    }
    for name in wanted {
        if !parts.iter().any(|(part, _)| part == name) {
            let known: Vec<&str> = parts.iter().map(|(part, _)| part.as_str()).collect();
            return Err(format!("There's no part `{name}`. The parts are: {}.", known.join(", ")));
        }
    }
    let mut approved = Vec::new();
    for (part, hash) in parts.iter().filter(|(part, _)| wanted.is_empty() || wanted.contains(part)) {
        client
            .execute(
                "INSERT INTO sepia.onboarding_reviews (name, part, hash, reviewed_by) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (name, part) DO UPDATE SET hash = $3, reviewed_by = $4, reviewed_at = now(), carried_from = NULL",
                &[&job.name, part, hash, &by],
            )
            .map_err(store_problem)?;
        approved.push(part.clone());
    }
    Ok(json!({ "approved": approved, "by": by }))
}

/// A folder next to `out`, for building the new one in.
fn beside(out: &Path, suffix: &str) -> Result<PathBuf, String> {
    let name = out.file_name().and_then(|n| n.to_str()).ok_or_else(|| format!("Give the folder by name, not as `{}`.", out.display()))?;
    Ok(out.with_file_name(format!("{name}.{suffix}")))
}

/// Whether a path inside a model folder is the model's own, which publishing writes: the ontology, the bindings, the
/// review, and the profiles of the systems it calls.
fn is_the_models(relative: &Path) -> bool {
    let parts: Vec<String> = relative.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    match parts.as_slice() {
        [file] => ["ontology.yaml", "bindings.yaml", "review.json"].contains(&file.as_str()),
        [folder, file] => folder == "connectors" && (file.ends_with(".yaml") || file.ends_with(".yml")),
        _ => false,
    }
}

/// Moves what isn't the model's own, or written by this publish, from the published folder into the new one, so
/// publishing keeps it, whatever it is. Moving doesn't copy, so a big file costs nothing.
fn move_the_rest(out: &Path, building: &Path, written: &[String]) -> Result<(), String> {
    let entries = |dir: &Path| std::fs::read_dir(dir).and_then(|d| d.collect::<Result<Vec<_>, _>>()).map_err(|e| format!("Can't read {}: {e}", dir.display()));
    for entry in entries(out)? {
        let name = entry.file_name();
        // What this publish writes, or takes out, such as an app's transforms, isn't kept from before.
        if is_the_models(Path::new(&name)) || written.iter().any(|w| *w == name.to_string_lossy()) {
            continue;
        }
        if name == "connectors" && entry.path().is_dir() {
            for inner in entries(&entry.path())? {
                let inner_name = inner.file_name();
                if is_the_models(&Path::new("connectors").join(&inner_name)) {
                    continue;
                }
                std::fs::create_dir_all(building.join("connectors")).map_err(|e| format!("Can't write to {}: {e}", building.display()))?;
                std::fs::rename(inner.path(), building.join("connectors").join(&inner_name)).map_err(|e| format!("Can't keep {}: {e}", inner.path().display()))?;
            }
            continue;
        }
        std::fs::rename(entry.path(), building.join(&name)).map_err(|e| format!("Can't keep {}: {e}", entry.path().display()))?;
    }
    Ok(())
}

/// Whether a folder holds an empty workspace, as a new install starts with: a model with no types and no bindings, that
/// nobody published. The first model published replaces it, since there's nothing in it to lose.
fn holds_an_empty_workspace(dir: &Path) -> bool {
    !dir.join("review.json").exists()
        && read_dir(dir).ok().filter(|inputs| inputs.bindings.as_deref().is_none_or(|b| b.trim().is_empty()) && inputs.connectors.is_empty()).and_then(|inputs| compile_full(&inputs).ok()).is_some_and(|c| c.ontology.object_types.is_empty())
}

/// Writes a model folder whole, then puts it in place, so a sync never reads a new ontology beside old bindings.
/// Anything else in the folder, such as notes or a dump, stays. A folder is only written over if an earlier publish
/// wrote it, or it's the live model this draft started from, so pointing at the wrong one can't change it.
fn write_folder(out: &Path, files: &[(String, String)], dropped: &[String], started_from_it: bool) -> Result<(), String> {
    let holds_something = std::fs::read_dir(out).map(|mut entries| entries.next().is_some()).unwrap_or(false);
    if holds_something && !started_from_it && !out.join("review.json").exists() && !holds_an_empty_workspace(out) {
        return Err(format!("{} already holds something that isn't a published model, so nothing was written.", out.display()));
    }
    let building = beside(out, "publishing")?;
    let _ = std::fs::remove_dir_all(&building);
    std::fs::create_dir_all(&building).map_err(|e| format!("Can't write to {}: {e}", building.display()))?;
    for (file, text) in files {
        let path = building.join(file);
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("Can't write to {}: {e}", folder.display()))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("Can't write {file}: {e}"))?;
    }
    if out.exists() {
        let written: Vec<String> = files.iter().map(|(f, _)| f.clone()).chain(dropped.iter().cloned()).collect();
        move_the_rest(out, &building, &written).map_err(|e| format!("{e}. Anything already moved is in {}.", building.display()))?;
        let previous = beside(out, "previous")?;
        let _ = std::fs::remove_dir_all(&previous);
        std::fs::rename(out, &previous).map_err(|e| format!("Can't move the published model aside: {e}. The new one and the rest of the folder are in {}.", building.display()))?;
        std::fs::rename(&building, out).map_err(|e| format!("Can't put the new model in place: {e}. The last one is in {}, and the new one in {}.", previous.display(), building.display()))?;
        let _ = std::fs::remove_dir_all(&previous);
    } else {
        std::fs::rename(&building, out).map_err(|e| format!("Can't put the model in place: {e}"))?;
    }
    Ok(())
}

/// Deletes the samples. They hold rows of every table, so nothing keeps them once drafting is over.
pub(super) fn remove_samples(job: &Onboarding) -> bool {
    let _ = std::fs::remove_dir_all(job.profiles());
    let work = job.work();
    !work.exists() || std::fs::remove_dir_all(&work).is_ok()
}

/// A published version of the model, as `sepia.model_releases` keeps it.
struct Version<'v> {
    version: &'v str,
    change: Option<&'v str>,
    kind: &'v str,
    published_by: Option<&'v str>,
    ontology: &'v str,
    bindings: &'v str,
    connectors: Value,
    review: &'v Value,
    rolls_back_to: Option<i32>,
    reason: Option<&'v str>,
}

/// Keeps a published version under the next number, and says which. Publishes take turns, so two can't take one.
fn keep_version(client: &mut Client, v: &Version<'_>) -> Result<i32, String> {
    let row = client
        .query_one(
            "INSERT INTO sepia.model_releases (number, version, change, kind, published_by, ontology, bindings, connectors, review, rolls_back_to, reason)
             SELECT COALESCE(max(number), 0) + 1, $1, $2, $3, $4, $5, $6, $7, $8, $9, $10 FROM sepia.model_releases RETURNING number",
            &[&v.version, &v.change, &v.kind, &v.published_by, &v.ontology, &v.bindings, &v.connectors, v.review, &v.rolls_back_to, &v.reason],
        )
        .map_err(store_problem)?;
    Ok(row.get(0))
}

/// Keeps the model live in a folder as a version, unless the last version kept is it: a model published before
/// versions were kept, or written by hand, so publishing over it can still be rolled back.
fn keep_live_version(client: &mut Client, dir: &Path) -> Result<(), String> {
    // An empty workspace isn't a version anyone published, so there's nothing to roll back to.
    if holds_an_empty_workspace(dir) {
        return Ok(());
    }
    let Ok(inputs) = read_dir(dir) else { return Ok(()) };
    let Ok(compiled) = compile_full(&inputs) else { return Ok(()) };
    let last: Option<String> = client.query_opt("SELECT version FROM sepia.model_releases ORDER BY number DESC LIMIT 1", &[]).map_err(store_problem)?.map(|r| r.get(0));
    if last.as_deref() == Some(compiled.version.as_str()) {
        return Ok(());
    }
    let review: Value = std::fs::read_to_string(dir.join("review.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
    keep_version(
        client,
        &Version {
            version: &compiled.version,
            change: review["onboarding"].as_str(),
            kind: review["kind"].as_str().unwrap_or("new"),
            published_by: review["published_by"].as_str(),
            ontology: &inputs.ontology,
            bindings: inputs.bindings.as_deref().unwrap_or_default(),
            connectors: json!(inputs.connectors),
            review: &review,
            rolls_back_to: None,
            reason: None,
        },
    )?;
    Ok(())
}

/// One publish at a time, or two drafts from the same live model could both pass the check that it hasn't changed, and
/// write the same folder at once.
fn in_turn<T>(client: &mut Client, publishing: impl FnOnce(&mut Client) -> Result<T, String>) -> Result<T, String> {
    client.batch_execute("SELECT pg_advisory_lock(7364926)").map_err(store_problem)?;
    let done = publishing(client);
    let _ = client.batch_execute("SELECT pg_advisory_unlock(7364926)");
    done
}

/// The version of the live model a draft is on top of, or `nothing`.
fn on_top_of(job: &Onboarding) -> &str {
    job.seed["version"].as_str().unwrap_or("nothing")
}

/// Puts a finished draft on top of the model that's live in `out`, as publishing does first, and says which that is. So
/// whoever publishes it can check what it would break as it will be, and give `publish` the version they checked.
pub fn up_to_date(client: &mut Client, job: &mut Onboarding, out: &Path) -> Result<Value, String> {
    in_turn(client, |client| ready_to_publish(client, job, out, false))?;
    Ok(json!({ "over": on_top_of(job) }))
}

/// Writes the model to a folder for the normal sync to take from there. `over` is the version of the live model it was
/// checked against, if it was.
pub fn publish(client: &mut Client, job: &mut Onboarding, by: &str, out: &Path, replace: bool, over: Option<&str>) -> Result<Value, String> {
    let published = in_turn(client, |client| publish_alone(client, job, by, out, replace, over));
    // The screens open on Sepia read the apps and what they show again. A notice that can't be sent is only
    // missed, since the model is published either way.
    if published.is_ok() {
        let _ = sepia_schema::events::notify(client, "apps", None);
    }
    published
}

/// Refuses a draft that isn't finished, and puts one that is on top of the model that's live now.
fn ready_to_publish(client: &mut Client, job: &mut Onboarding, out: &Path, replace: bool) -> Result<(), String> {
    if job.state != "drafted" {
        return Err(format!("There's no finished draft to publish: this onboarding is `{}`.", job.state));
    }
    // A draft holds the model it started from and its own changes, so publishing it over a later model would undo that
    // one. It's put on top of what's live now first, and a draft from nothing joins it, unless --replace says it takes
    // its place. An app's change is worked out again over it. A rollback says what the whole model becomes, so it's made
    // again by whoever wants it.
    match job.seed["kind"].as_str() {
        Some("app") => work_out_again(client, job, out),
        Some("rollback") => Ok(()),
        _ if replace && !job.starts_from_live() => Ok(()),
        _ => bring_up_to_date(client, job, out),
    }
}

fn publish_alone(client: &mut Client, job: &mut Onboarding, by: &str, out: &Path, replace: bool, over: Option<&str>) -> Result<Value, String> {
    ready_to_publish(client, job, out, replace)?;
    if over.is_some_and(|checked| checked != on_top_of(job)) {
        return Err("Someone else published while this was being checked, so it wasn't published. Look at it again, then publish.".to_string());
    }
    if !job.compiled_ok() || job.trial.is_null() {
        return Err("This draft hasn't compiled and loaded since it last changed, so it can't be published.".to_string());
    }
    // A draft from the live model holds that model and its changes, so if someone published since, this would undo it.
    if let Some(started_from) = job.seed["version"].as_str() {
        let live = live_version(out);
        if live.as_deref() != Some(started_from) {
            return Err(format!(
                "The live model changed since this draft started from it, so publishing it would undo that change. Start again from the live model, which is now {}.",
                live.as_deref().unwrap_or("missing")
            ));
        }
    }
    // A change of an app's tabs keeps the model's version, and an update may, so it checks the change it started from is
    // still the live one's: publishing it after another would undo that one.
    if job.seed["app"]["edit_views"].is_string() || job.seed["app"]["update"].is_string() {
        if live_review(out)["onboarding"] != job.seed["apps_from"] {
            return Err("The live model changed since this change of the app started, so publishing it would undo that change. Make it again from the app in Build's Apps, or from its settings.".to_string());
        }
    }
    let reviews = reviews_of(client, &job.name)?;
    // A rollback that lets anyone see more than the live model doesn't publish until someone has reviewed what does,
    // because the version it rolls back may have closed a leak. Which parts those are isn't said here, since the person
    // publishing may not be cleared for them.
    let drafted = parts_of(&job.ontology, &job.bindings)?;
    let waiting = job.seed["widens"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|part| {
        let hash = drafted.iter().find(|(p, _)| p == *part).map(|(_, h)| h);
        !reviews.get(*part).is_some_and(|r| Some(&r.hash) == hash)
    }).count();
    if waiting > 0 {
        return Err("This rollback lets people see more than the live model does, and that part hasn't been reviewed, so it can't be published yet. Someone cleared for it reviews it first.".to_string());
    }
    // The parts nobody approved as they are now. An action that goes out at the top with its type may have been.
    let unseen: Vec<String> = drafted.iter().filter(|(part, hash)| !reviews.get(part).is_some_and(|r| r.hash == *hash)).map(|(part, _)| part.clone()).collect();
    // What's live already stays as it is, unless it was raised itself: a part this change leaves alone, and one a
    // rollback brings back, since what that would let anyone see has been reviewed above.
    let rollback = job.seed["kind"] == "rollback";
    let live_parts = job.seed["parts"].as_object().cloned().unwrap_or_default();
    let raised = if rollback { job.seed["raised"].clone() } else { live_review(out)["not_reviewed_so_raised_to_the_top"].clone() };
    let raised: Vec<&str> = raised.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let (reviewed, unreviewed) = sort_by_review(drafted, &reviews, |part, hash| (rollback || from_live(&live_parts, part, hash) == "unchanged") && !raised.contains(&part));
    let top = job.levels.last().ok_or("This onboarding has no levels.")?.clone();
    // A change of an app's tabs holds the live model exactly as it is, checked above to still be the live one, so it
    // publishes that as it is: nothing in it widens, and a part the live model left unreviewed stays as it was.
    let hardened = if job.seed["app"]["edit_views"].is_string() { job.ontology.clone() } else { harden(&job.ontology, &unreviewed, &top)? };
    let inputs = Inputs { ontology: hardened.clone(), bindings: Some(job.bindings.clone()), connectors: job.connectors() };
    let compiled = compile_full(&inputs).map_err(|outcome| {
        let errors: Vec<String> = outcome.errors.iter().take(10).map(|d| format!("{}: {}", d.path, d.message)).collect();
        format!("With what nobody reviewed raised to `{top}`, the model doesn't compile. Review these parts, or ask for changes, then publish: {}. It said: {}", unreviewed.join(", "), errors.join(" "))
    })?;
    // Raising a part to the top still lets in everyone at the top, so one that no longer asks for a compartment the
    // live model asks for waits for a review. Which part that is isn't said, as for a rollback.
    if let Some(live) = read_dir(out).ok().and_then(|inputs| compile_full(&inputs).ok())
        && unseen.iter().any(|part| sepia_schema::review::drops_a_compartment(&live.ontology, &compiled.ontology, part))
    {
        return Err(format!(
            "This change takes a compartment off something in the live model, and nobody has reviewed that, so everyone cleared for `{top}` could read it. Someone cleared for it reviews it first, or the change keeps the compartment."
        ));
    }
    // A grown model is for what it was for, and what it grew for.
    let goal = match (job.seed["live_goal"].as_str(), job.seed["wanted"].as_str()) {
        (Some(was), Some(_)) => format!("{was}\n{}", job.whole_goal()),
        _ => job.whole_goal(),
    };
    let transforms_after: Value = match job.seed.get("transforms") {
        Some(given) => given.clone(),
        None => std::fs::read_to_string(out.join(sepia_schema::transforms::FILE)).ok().filter(|t| !t.trim().is_empty()).map(Value::String).unwrap_or(Value::Null),
    };
    // Checked as it was drafted too, but a rollback wasn't, and the live model's transforms may have changed since.
    // What it is isn't said, as above. A change of an app's tabs changes none of it.
    if !job.seed["app"]["edit_views"].is_string() && !sepia_schema::apps::floor_problems(&compiled, transforms_after.as_str()).is_empty() {
        return Err("This fills something from a staged transform that's kept lower than what the transform reads, so it isn't published. Raise it, or say `release` on the transform, then publish.".to_string());
    }
    let record = json!({
        "onboarding": job.name,
        "goal": goal,
        "published_by": by,
        "version": compiled.version,
        "reviewed": reviewed,
        "not_reviewed_so_raised_to_the_top": unreviewed,
        "summary": job.summary,
        "guesses": job.guesses,
        // A draft that starts from this model can only go to a model that may see values if this one may quote them.
        "drafted_with_values": job.draft_saw_values,
        "started_from": job.seed["version"],
        "kind": job.seed["kind"].as_str().unwrap_or("new"),
        "rolls_back_to": job.seed["release"],
        // The apps installed in this version: what an install, an uninstall or a rollback says, or else the live
        // model's, which a change of any other kind keeps.
        "apps": apps_after(job, out),
        // The staged transforms it's published with, so a rollback to it brings them back.
        "transforms": transforms_after,
    });
    let mut files = vec![("ontology.yaml".to_string(), hardened.clone()), ("bindings.yaml".to_string(), job.bindings.clone()), ("review.json".to_string(), serde_json::to_string_pretty(&record).unwrap_or_default())];
    files.extend(job.connectors().into_iter().map(|(system, profile)| (format!("connectors/{system}.yaml"), profile)));
    // A change that says what the transforms are, as an app's install does, writes them, or takes them out.
    let mut dropped = Vec::new();
    match job.seed.get("transforms") {
        Some(Value::String(text)) => files.push((sepia_schema::transforms::FILE.to_string(), text.clone())),
        Some(_) => dropped.push(sepia_schema::transforms::FILE.to_string()),
        None => {}
    }
    // The version this replaces is kept first, if nothing kept it yet, so it can be rolled back to.
    if job.starts_from_live() {
        keep_live_version(client, out)?;
    }
    // Whether the model this replaces has types Sepia owns: it was applied when it was published, so this one must be too,
    // or the server would stay on it until a sync, with types an uninstall or a rollback took out.
    let replaced_owned = read_dir(out).ok().and_then(|inputs| compile_full(&inputs).ok()).is_some_and(|live| !sepia_schema::owned_types(&live.ontology, live.bindings.as_ref()).is_empty());
    // The check above found the folder holds the model this draft started from.
    write_folder(out, &files, &dropped, job.starts_from_live())?;
    let number = keep_version(
        client,
        &Version {
            version: &compiled.version,
            change: Some(&job.name),
            kind: job.seed["kind"].as_str().unwrap_or("new"),
            published_by: Some(by),
            ontology: &hardened,
            bindings: &job.bindings,
            connectors: json!(job.connectors()),
            review: &record,
            rolls_back_to: job.seed["release"].as_i64().map(|n| n as i32),
            reason: job.seed["reason"].as_str(),
        },
    )?;
    job.state = "published".to_string();
    job.profile = profile::without_values(&job.profile);
    job.seed = seed_without_values(job);
    job.save(client)?;
    // The samples were only for drafting, and they hold rows of tables nobody chose to bring in.
    let cleaned = remove_samples(job);
    let mut published = json!({ "published_to": out, "version": compiled.version, "release": number, "reviewed": reviewed.len(), "not_reviewed": record["not_reviewed_so_raised_to_the_top"], "samples_removed": cleaned, "next": "Run `sepia-worker sync` on that folder." });
    // Types Sepia owns are never synced, so a model with any, or one that replaces a model with any, is applied to the
    // store now: their tables are made, and the server moves to it straight away. A sync still reads the sources, as for
    // any model. Applying never drops a table, so the rows of a type taken out stay.
    if replaced_owned || !sepia_schema::owned_types(&compiled.ontology, compiled.bindings.as_ref()).is_empty() {
        published["applied"] = match crate::store::apply_model(client, &compiled) {
            Ok(stats) => {
                let flags = crate::outbox::refresh_flags(client, &compiled, None);
                let search = sepia_search::index::update(client, &compiled).map(|_| json!(true)).unwrap_or_else(|e| json!({ "problem": format!("The search index wasn't updated: {e}") }));
                json!({ "sync": stats["sync"], "owned_types": stats["owned_types"], "flags": flags, "search": search })
            }
            // The model is published either way, and the next sync applies it, as it does any model.
            Err(e) => json!({ "problem": format!("The model is published, but it couldn't be applied to the store yet, so the next sync applies it: {e}") }),
        };
        published["next"] = json!("It's applied to the store already. Run `sepia-worker sync` on that folder to read its sources.");
    }
    Ok(published)
}

/// What the last publish into a folder recorded, or nothing if nobody published there.
fn live_review(dir: &Path) -> Value {
    std::fs::read_to_string(dir.join("review.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// The version of the model in a folder, if it compiles.
fn live_version(dir: &Path) -> Option<String> {
    let inputs = read_dir(dir).ok()?;
    compile_full(&inputs).ok().map(|c| c.version)
}

/// The apps a published model has installed: an install, an uninstall or a rollback says, and any other change keeps the
/// ones in the folder it publishes over.
fn apps_after(job: &Onboarding, out: &Path) -> Value {
    if job.seed["apps"].is_array() {
        return job.seed["apps"].clone();
    }
    if !job.starts_from_live() {
        return json!([]);
    }
    json!(sepia_schema::apps::installed(&live_review(out)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
object_types:
  Customer:
    meaning: "A firm that buys from us."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      country: { type: string, meaning: "Its country." }
    security:
      read: { level: internal }
  Order:
    meaning: "An order a customer placed."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      status: { type: enum, values: [open, done], meaning: "Whether it's still open." }
      chased_at: { type: timestamp, meaning: "When we last chased it." }
    links:
      customer: { to: Customer, cardinality: one, inverse: orders, inverse_cardinality: many, meaning: "Who placed it." }
    actions:
      chase:
        meaning: "Records that we chased this order."
        use_when: "It's been open too long."
        context: [status]
        effects:
          - set: { chased_at: now() }
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        chase:
          run: { level: internal }
          eyes: 0
"#;

    const BINDINGS: &str = r#"
language: "0.1"
sources:
  erp: { connector: postgres, timezone: UTC }
bindings:
  - object_type: Customer
    from: erp.public.kd_st
    source_key: kdnr
    columns:
      name: nm1
      country: lkz
  - object_type: Order
    from: erp.public.auf_k
    source_key: belnr
    columns:
      number: { sql: "CAST(belnr AS VARCHAR)" }
      status:
        from: st
        map: { 10: open, 30: done }
    links:
      customer: { column: kdnr }
"#;

    /// A fixed draft is set beside the live model, sorted by what people approved, and hardened, as publishing does,
    /// with no model and no store: all of it is worked out from the draft's text and the approvals alone.
    #[test]
    fn a_fixed_draft_is_compared_sorted_and_hardened_without_a_model() {
        let drafted = parts_of(ONTOLOGY, BINDINGS).unwrap();

        // The live model has no `country` yet, and a `Region` the draft takes out.
        let live_ontology = format!("{}  Region:\n    meaning: \"Where a customer is.\"\n", ONTOLOGY.replace("      country: { type: string, meaning: \"Its country.\" }\n", ""));
        let live_bindings = BINDINGS.replace("      country: lkz\n", "");
        let live_parts: Map<String, Value> = parts_of(&live_ontology, &live_bindings).unwrap().into_iter().map(|(part, hash)| (part, json!(hash))).collect();
        let stands: BTreeMap<&str, &str> = drafted.iter().map(|(part, hash)| (part.as_str(), from_live(&live_parts, part, hash))).collect();
        assert_eq!(stands, BTreeMap::from([(SHARED, "unchanged"), ("Customer", "changed"), ("Order", "unchanged"), ("Order.chase", "unchanged")]));
        assert_eq!(removed_from_live(&live_parts, &drafted), [&"Region".to_string()]);

        // Rosa approved the customers and the chase as they are now, and what's shared before it changed.
        let hash = |part: &str| drafted.iter().find(|(p, _)| p == part).map(|(_, h)| h.clone()).unwrap();
        let approved = |hash: String| Review { hash, by: "rosa".to_string(), carried_from: None };
        let reviews = HashMap::from([
            ("Customer".to_string(), approved(hash("Customer"))),
            ("Order.chase".to_string(), approved(hash("Order.chase"))),
            (SHARED.to_string(), approved("an older hash".to_string())),
        ]);
        let (reviewed, unreviewed) = sort_by_review(drafted.clone(), &reviews, |_, _| false);
        assert_eq!(reviewed.iter().map(|r| r["part"].as_str().unwrap()).collect::<Vec<_>>(), ["Customer"]);
        assert_eq!(reviewed[0]["by"], "rosa");
        // The chase was approved, but nobody approved its type, so it goes out at the top with it.
        assert_eq!(unreviewed, [SHARED, "Order", "Order.chase"]);
        // What stays as it's live isn't raised, except an action whose type is.
        let unchanged = |part: &str, hash: &str| from_live(&live_parts, part, hash) == "unchanged";
        assert_eq!(sort_by_review(drafted.clone(), &reviews, unchanged).1, Vec::<String>::new());
        assert_eq!(sort_by_review(drafted, &HashMap::new(), |part, _| part == "Order.chase").1, [SHARED, "Customer", "Order", "Order.chase"]);

        let hardened = harden(ONTOLOGY, &unreviewed, "restricted").unwrap();
        let compiled = compile_full(&Inputs { ontology: hardened, bindings: Some(BINDINGS.to_string()), connectors: Vec::new() }).unwrap_or_else(|o| panic!("{:?}", o.errors));
        let order = &compiled.ontology.object_types["Order"];
        assert_eq!(order.security.read.level, "restricted");
        assert_eq!(order.security.actions["chase"].run.level, "restricted");
        assert!(matches!(order.security.actions["chase"].eyes, sepia_ontology::model::Eyes::Fixed(4)));
        assert_eq!(compiled.ontology.object_types["Customer"].security.read.level, "internal");
        // With everything approved, nothing is raised.
        assert_eq!(harden(ONTOLOGY, &[], "restricted").unwrap(), ONTOLOGY);
    }

    /// Raising what nobody reviewed keeps no compartment it takes off, so publishing looks for one: on a type, a part
    /// of it, an action or a link its records are raised from. A lower level is raised, and a compartment moved up is
    /// kept.
    #[test]
    fn a_compartment_a_change_takes_off_is_found_wherever_it_was() {
        let model = |customer: &str, order: &str, chase: &str| {
            let written = ONTOLOGY
                .replace("object_types:\n", "compartments: [finance]\nobject_types:\n")
                .replace("      read: { level: internal }\n  Order:\n", &format!("      read: {customer}\n  Order:\n"))
                .replace("      read: { level: internal }\n      actions:\n", &format!("      read: {order}\n      actions:\n"))
                .replace("run: { level: internal }", &format!("run: {chase}"));
            compile_full(&Inputs { ontology: written, bindings: Some(BINDINGS.to_string()), connectors: Vec::new() }).unwrap_or_else(|o| panic!("{:?}", o.errors)).ontology
        };
        let (open, closed) = ("{ level: internal }", "{ level: internal, compartments: [finance] }");
        let drops = sepia_schema::review::drops_a_compartment;
        let plain = model(open, open, open);
        assert!(drops(&model(closed, open, open), &plain, "Customer"));
        assert!(drops(&model(open, open, closed), &plain, "Order.chase"));
        // An order's link to a customer needs less with the customer, which is the customer's part to review.
        assert!(!drops(&model(closed, open, open), &plain, "Order"));
        let name_only = model(&format!("{open}\n      properties: {{ name: {closed} }}"), open, open);
        assert!(drops(&name_only, &plain, "Customer") && !drops(&name_only, &model(closed, open, open), "Customer"));
        assert!(drops(&model(closed, open, open), &name_only, "Customer"), "the country isn't in finance any more");
        let raised = model(closed, &format!("{open}\n      raise: [{{ from: customer }}]"), open);
        assert!(drops(&raised, &model(closed, open, open), "Order") && !drops(&raised, &raised, "Order"));
        assert!(!drops(&model("{ level: confidential }", open, open), &plain, "Customer"), "a lower level is raised again");
        assert!(!drops(&plain, &model(closed, open, open), "Customer"));
    }
}
