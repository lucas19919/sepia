//! A test run of an app before it's installed: what it reads is copied into a throwaway database, its own types are
//! read from their sources there, and each formula, rule and screen is worked out and timed. So whoever wrote it, often
//! an AI, hears that a formula is slow, comes back empty or reads a column that isn't there while it can still be fixed.
//! Nothing in the live store changes, and no action runs.
//!
//! What it says is how many and how long, by the model's own names: never a value a source holds.

use super::draft::{reason_for_a_model, sweep_trials};
use super::{Flags, Place, store_problem};
use crate::source;
use crate::{Problem, Stamp};
use indexmap::IndexMap;
use postgres::Client;
use sepia_engine::Engine;
use sepia_engine::actors::Actor;
use sepia_ontology::check::{Checker, Need};
use sepia_ontology::infer::Read;
use sepia_ontology::model::{Bindings, Ontology};
use sepia_ontology::{Compiled, Inputs, compile_full, read_dir};
use sepia_schema::apps::{Installed, Pack};
use sepia_schema::{ident, table, text};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The most a test run copies of what the app reads, in bytes.
const MOST_COPIED: i64 = 1 << 30;
/// How many records each formula is worked out on, as many as a table shows at once.
const TRIED: i64 = 50;
/// How many records are made up of a type Sepia keeps that has none yet.
const MADE_UP: i64 = 5;
/// What takes longer than this is said to be slow.
const SLOW: Duration = Duration::from_secs(2);
/// Nothing more is worked out after this long, and what's left is named.
const LONGEST: Duration = Duration::from_secs(30);

/// Tests the app saved as `app` over the live model in `dir`.
pub(super) fn try_app(client: &mut Client, place: Place, app: &str, flags: &Flags, dir: &Path) -> Result<Value, String> {
    let inputs = read_dir(dir).map_err(|e| format!("Can't read the live model in {}: {e}", dir.display()))?;
    let live_transforms = std::fs::read_to_string(dir.join(sepia_schema::transforms::FILE)).ok().filter(|t| !t.trim().is_empty());
    let review: Value = std::fs::read_to_string(dir.join("review.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let pack = super::worked_out::custom_pack(client, app)?;
    let (installed, transforms) = with_app(client, &inputs, live_transforms.as_deref(), &review, &pack, flags)?;
    let model = Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors: installed.connectors.clone() };
    let compiled = compile_full(&model).map_err(|outcome| {
        let mut said: Vec<String> = outcome.errors.iter().map(|d| format!("{}: {} {}", d.path, d.message, d.fix)).collect();
        said.dedup();
        said.truncate(5);
        format!("With the app installed, the model doesn't compile: {}", said.join(" "))
    })?;
    let free: bool = client.query_one("SELECT pg_try_advisory_lock(7364931)", &[]).map_err(store_problem)?.get(0);
    if !free {
        return Err("Another test run is going. Try again once it's done, in a minute.".to_string());
    }
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    sweep_trials(client, millis);
    let database = format!("sepia_trial_{}_{millis}", std::process::id());
    client.batch_execute(&format!("CREATE DATABASE {database}")).map_err(|e| {
        eprintln!("A throwaway database couldn't be made: {e}");
        "A throwaway database couldn't be made, so nothing was tried. Tell whoever runs Sepia.".to_string()
    })?;
    let files = place.work.join(format!("{database}.files"));
    let run = TestRun { place, compiled, installed, transforms: transforms.filter(|_| pack.transforms.is_some()), files: files.clone(), database: database.clone() };
    let report = run.report(client);
    let _ = client.batch_execute(&format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)"));
    let _ = std::fs::remove_dir_all(&files);
    let _ = client.execute("SELECT pg_advisory_unlock(7364931)", &[]);
    let mut report = report?;
    report["tested"] = json!(app);
    Ok(report)
}

/// The live model with the app in it: installed, or brought up to date if it's installed already. With the staged
/// transforms after it.
fn with_app(client: &mut Client, live: &Inputs, live_transforms: Option<&str>, review: &Value, pack: &Pack, flags: &Flags) -> Result<(Installed, Option<String>), String> {
    let live_bindings = live.bindings.clone().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| "language: \"0.1\"\nsources: {}\nbindings: []\n".to_string());
    let problems = sepia_schema::apps::custom_problems(pack, &live_bindings);
    if !problems.is_empty() {
        return Err(problems.join(" "));
    }
    let joins: Value = match flags.one("joins") {
        Some(given) => serde_json::from_str(&given).map_err(|e| format!("`--joins` isn't JSON: {e}"))?,
        None => Value::Null,
    };
    let apps = sepia_schema::apps::installed(review);
    let needed: Vec<Value> =
        apps.iter().filter(|a| pack.app.get("needs").and_then(serde_norway::Value::as_sequence).into_iter().flatten().any(|n| n.as_str() == a["app"].as_str())).cloned().collect();
    let Some(record) = apps.iter().find(|a| a["app"] == pack.id.as_str()) else {
        let installed = sepia_schema::apps::install_with(&live.ontology, &live_bindings, &live.connectors, pack, &joins, &needed)?;
        return Ok((installed, sepia_schema::apps::install_transforms(live_transforms, pack)?));
    };
    let change = record["change"].as_str().unwrap_or_default();
    let files: Value = client
        .query_opt("SELECT files FROM sepia.app_files WHERE change = $1 AND app = $2", &[&change, &pack.id])
        .map_err(store_problem)?
        .map(|r| r.get(0))
        .ok_or("Sepia didn't keep the files the app was installed from, so an update of it can't be tested. Uninstall it, then test it as a new app.")?;
    let files = files.as_object().into_iter().flatten().filter_map(|(path, text)| Some((path.clone(), text.as_str()?.to_string()))).collect();
    let was = sepia_schema::apps::pack_from_files(&pack.id, &files)?;
    let updated = sepia_schema::apps::update(live, &live_bindings, live_transforms, record, &was, pack, &joins, &needed)?;
    Ok((updated.installed, updated.transforms))
}

struct TestRun {
    place: Place,
    compiled: Compiled,
    installed: Installed,
    transforms: Option<String>,
    files: std::path::PathBuf,
    database: String,
}

/// What's found as it goes.
#[derive(Default)]
struct Found {
    warnings: Vec<String>,
    not_tried: Vec<String>,
}

impl TestRun {
    fn ontology(&self) -> &Ontology {
        &self.compiled.ontology
    }

    /// The app's own types, under the names they have in the model.
    fn types(&self) -> Vec<String> {
        let record = &self.installed.record;
        let added = record["added"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let taken = record["taken_over"].as_object().into_iter().flatten().filter_map(|(_, t)| t.as_str());
        added.chain(taken).filter(|t| self.ontology().object_types.contains_key(*t)).map(str::to_string).collect()
    }

    fn report(&self, client: &mut Client) -> Result<Value, String> {
        let store = with_database(&self.place.store, &self.database);
        let mut trial = sepia_schema::connect_store(&store).map_err(|e| e.message().to_string())?;
        let failed = |e: &dyn std::fmt::Display| {
            eprintln!("The test run failed: {e}");
            "The test run's own database couldn't be used, so nothing was tried. Tell whoever runs Sepia.".to_string()
        };
        trial.batch_execute("SET TIME ZONE 'UTC';").map_err(|e| failed(&e))?;
        sepia_schema::ensure_schema(&mut trial, self.ontology()).map_err(|e| failed(&e))?;
        let types = self.types();
        // Only the app's own types are read from their sources: everything else is in the store.
        let bindings = self.compiled.bindings.as_ref().map(|all| Bindings { bindings: all.bindings.iter().filter(|b| types.contains(&b.object_type)).cloned().collect(), ..all.clone() });
        let bound: BTreeSet<String> = bindings.iter().flat_map(|b| &b.bindings).map(|b| b.object_type.clone()).collect();
        let copied: Vec<String> = self.reaches(&types).into_iter().filter(|t| !bound.contains(t)).collect();
        copy(client, &mut trial, &copied)?;
        let mut found = Found::default();
        let mut records = Map::new();
        if let Some(bindings) = bindings.filter(|b| !b.bindings.is_empty()) {
            let stats = match self.read(&mut trial, &bindings, &copied) {
                Ok(stats) => stats,
                Err(problems) => {
                    let said: Vec<Value> = problems.iter().take(20).map(Problem::to_json).collect();
                    return Ok(json!({ "ok": false, "read": false, "problems": said, "next": "Fix what bindings.yaml reads, save the pack, and test it again. No formula was tried." }));
                }
            };
            for ty in &bound {
                let count = self.loaded(&mut trial, ty, &stats, &mut found).map_err(|e| failed(&e))?;
                records.insert(ty.clone(), count);
            }
        }
        for ty in types.iter().filter(|t| !bound.contains(*t)) {
            let there: i64 = trial.query_one(&format!("SELECT count(*) FROM {}", table(ty)), &[]).map_err(|e| failed(&e))?.get(0);
            let made = if there == 0 { self.make_up(&mut trial, ty).map_err(|e| failed(&e))? } else { 0 };
            records.insert(ty.clone(), if there > 0 { json!({ "records": there }) } else { json!({ "records": made, "made_up": true }) });
        }
        // An app nothing is read for loads nothing, and the engine reads only a store something was loaded into.
        if records.values().all(|r| r.get("links").is_none()) {
            trial
                .batch_execute(&format!(
                    "INSERT INTO sepia.model_versions (version, language, model) VALUES ({v}, '0.2', '{{}}') ON CONFLICT (version) DO NOTHING; INSERT INTO sepia.syncs (version) VALUES ({v});",
                    v = text(&self.compiled.version)
                ))
                .map_err(|e| failed(&e))?;
        }
        // The app's screens are found by the published version they're part of.
        trial
            .execute(
                "INSERT INTO sepia.model_releases (number, version, kind, ontology, bindings, review) VALUES (1, $1, 'app', '', '', $2)",
                &[&self.compiled.version, &json!({ "apps": [self.installed.record] })],
            )
            .map_err(|e| failed(&e))?;
        trial.batch_execute("ANALYZE;").map_err(|e| failed(&e))?;
        drop(trial);
        let tried = self.work_out(&store, &types, &records, &mut found).map_err(|e| failed(&e))?;
        let next = if found.warnings.is_empty() {
            "Nothing looks wrong. install_pack drafts it for a person to publish."
        } else {
            "Look at each warning, change the pack with save_pack, and test it again."
        };
        Ok(json!({
            "ok": found.warnings.is_empty(), "read": true, "records": records, "formulas": tried["formulas"], "rules": tried["rules"], "screens": tried["screens"],
            "warnings": found.warnings, "not_tried": found.not_tried, "next": next,
        }))
    }

    /// Every type the app's types, formulas, rules and links lead to, through the formulas of others too.
    fn reaches(&self, types: &[String]) -> BTreeSet<String> {
        let ont = self.ontology();
        let checker = Checker::new(ont, self.compiled.bindings.as_ref(), &self.compiled.profiles);
        checker.run();
        let inner = checker.reads.borrow();
        let mut out: BTreeSet<String> = types.iter().cloned().collect();
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let mut todo: Vec<(String, String)> = types
            .iter()
            .filter_map(|ty| ont.object_types.get(ty).map(|t| (ty, t)))
            .flat_map(|(ty, t)| t.functions.keys().chain(t.rules.keys()).chain(t.links.keys()).map(|name| (ty.clone(), name.clone())))
            .collect();
        while let Some((ty, name)) = todo.pop() {
            if !seen.insert((ty.clone(), name.clone())) {
                continue;
            }
            out.insert(ty.clone());
            if let Some(link) = ont.object_types.get(&ty).and_then(|t| t.links.get(&name)) {
                out.insert(link.to.clone());
                // The linked record is shown by its title, which may be worked out too.
                if let Some(to) = ont.object_types.get(&link.to) {
                    todo.push((link.to.clone(), to.title.clone()));
                }
            }
            for (owner, t) in &ont.object_types {
                if t.links.values().any(|l| l.to == ty && l.inverse == name) {
                    out.insert(owner.clone());
                }
            }
            for read in inner.get(&format!("{ty}.{name}")).into_iter().flatten() {
                if let Read::Member { ty, name } = read {
                    todo.push((ty.clone(), name.clone()));
                }
            }
        }
        // A link to an interface leads to every type that has it.
        for (ty, t) in &ont.object_types {
            if t.implements.iter().any(|i| out.contains(&i.interface)) {
                out.insert(ty.clone());
            }
        }
        out.retain(|t| ont.object_types.contains_key(t));
        out
    }

    /// Reads the app's own types from their sources and loads them, linked to the records copied from the store.
    fn read(&self, trial: &mut Client, bindings: &Bindings, copied: &[String]) -> Result<Value, Vec<Problem>> {
        let cant = |e: &dyn std::fmt::Display| vec![Problem::new("files_not_written", "test run", format!("The test run's files couldn't be written: {e}"), "Tell whoever runs Sepia.")];
        std::fs::create_dir_all(self.files.join("connectors")).map_err(|e| cant(&e))?;
        for (system, profile) in &self.installed.connectors {
            std::fs::write(self.files.join("connectors").join(format!("{system}.yaml")), profile).map_err(|e| cant(&e))?;
        }
        let connectors = source::Connectors::new(self.place.connectors.python.clone(), self.place.connectors.path.clone(), Some(self.files.join("connectors")));
        let sources: Vec<String> = bindings.sources.keys().cloned().collect();
        let transforms = match &self.transforms {
            Some(steps) => Some(
                sepia_schema::transforms::parse(steps, &sources)
                    .map_err(|found| found.into_iter().map(|p| Problem::new(&p.code, &format!("transforms.yaml: {}", p.path), p.message, p.fix)).collect::<Vec<_>>())?,
            ),
            None => None,
        };
        let extracted = source::extract(&connectors, bindings, &self.files, &Stamp("read".to_string()), &HashMap::new(), &|_| true, transforms.as_ref());
        if !extracted.failed.is_empty() {
            return Err(extracted.failed.into_values().flatten().collect());
        }
        // A link to a type that isn't read here goes to the record the store holds.
        let there: HashSet<String> = copied.iter().map(|ty| crate::transform::kept(ty)).collect();
        Ok(crate::load_tables(trial, &self.compiled, bindings, &extracted.tables, "test", &HashSet::new(), &there, false, transforms.as_ref())?.stats)
    }

    /// How many records of a type were read, with what was left out of it and links that lead nowhere.
    fn loaded(&self, trial: &mut Client, ty: &str, stats: &Value, found: &mut Found) -> Result<Value, postgres::Error> {
        let t = &self.ontology().object_types[ty];
        let records: i64 = trial.query_one(&format!("SELECT count(*) FROM {}", table(ty)), &[])?.get(0);
        let left_out = stats["types"][ty]["quarantined"].as_i64().unwrap_or(0);
        if records == 0 {
            found.warnings.push(format!("{ty} has no records: {}", if left_out > 0 { "every row its source gave was left out." } else { "its source gave none. Check the table and `where` in bindings.yaml." }));
        }
        let mut out = json!({ "records": records });
        if left_out > 0 {
            // Every value is left out of the reasons, whatever it is.
            let all: BTreeSet<String> = t.properties.keys().cloned().collect();
            let rows = trial.query(
                "SELECT r, count(*) FROM sepia.quarantine, jsonb_array_elements_text(reasons) AS r WHERE resolved_sync IS NULL AND object_type = $1 GROUP BY 1 ORDER BY 2 DESC LIMIT 200",
                &[&ty],
            )?;
            let mut why: IndexMap<String, i64> = IndexMap::new();
            for row in &rows {
                *why.entry(reason_for_a_model(row.get(0), Some(&all))).or_default() += row.get::<_, i64>(1);
            }
            let said: Vec<String> = why.iter().take(5).map(|(reason, rows)| format!("{reason} ({rows})")).collect();
            found.warnings.push(format!("{left_out} rows of {ty} are left out, because they don't fit it: {}", said.join(" ")));
            out["left_out"] = json!(left_out);
        }
        let columns: Vec<(&String, String)> =
            t.properties.iter().filter_map(|(name, p)| sepia_schema::columns_of(name, p).first().map(|(column, _)| (name, format!("count({})", ident(column))))).collect();
        if records > 0 && !columns.is_empty() {
            let row = trial.query_one(&format!("SELECT {} FROM {}", columns.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>().join(", "), table(ty)), &[])?;
            let empty: Vec<&str> = columns.iter().enumerate().filter(|(i, _)| row.get::<_, i64>(*i) == 0).map(|(_, (name, _))| name.as_str()).collect();
            if !empty.is_empty() {
                found.warnings.push(format!("{ty}'s {} {} empty on every record: check the columns bindings.yaml reads.", empty.join(", "), if empty.len() == 1 { "is" } else { "are" }));
            }
        }
        for (name, link) in &t.links {
            if !self.ontology().object_types.contains_key(&link.to) {
                continue;
            }
            let nowhere = trial.execute(
                &format!("DELETE FROM sepia.links l WHERE l.from_type = $1 AND l.link = $2 AND NOT EXISTS (SELECT 1 FROM {} t WHERE t._id = l.to_id)", table(&link.to)),
                &[&ty, name],
            )?;
            let with: i64 = trial.query_one("SELECT count(DISTINCT from_id) FROM sepia.links WHERE from_type = $1 AND link = $2", &[&ty, name])?.get(0);
            out["links"][name] = json!(with);
            if records > 0 && with == 0 {
                found.warnings.push(format!("{ty}'s `{name}` finds no {}: check that its column in bindings.yaml holds the {}'s key.", link.to, link.to));
            } else if nowhere > 0 {
                found.warnings.push(format!("{ty}'s `{name}` leads to a {} that isn't there on {nowhere} of {records} records.", link.to));
            }
        }
        Ok(out)
    }

    /// A few records of a type Sepia keeps that has none, so its formulas have something to work on. Each is linked to
    /// the records with the most links, since that's where a formula takes longest.
    fn make_up(&self, trial: &mut Client, ty: &str) -> Result<i64, postgres::Error> {
        let t = &self.ontology().object_types[ty];
        let (mut columns, mut values) = (vec!["_id".to_string(), "_source".into(), "_first_sync".into(), "_last_change".into()], vec!["'sepia:test-' || n".to_string(), "'sepia'".into(), "0".into(), "0".into()]);
        for (name, p) in &t.properties {
            let value = match p.ty.as_str() {
                "string" | "text" | "url" | "email" | "phone" => "'Test ' || n".to_string(),
                "integer" | "decimal" => "n".to_string(),
                "boolean" => "false".to_string(),
                "date" => "CURRENT_DATE".to_string(),
                "timestamp" => "now()".to_string(),
                "enum" => p.values.first().map(|v| text(v)).unwrap_or_else(|| "NULL".to_string()),
                _ => continue,
            };
            if let Some((column, kind)) = sepia_schema::columns_of(name, p).first() {
                columns.push(ident(column));
                values.push(format!("CAST({value} AS {kind})"));
            }
        }
        trial.execute(&format!("INSERT INTO {} ({}) SELECT {} FROM generate_series(1, {MADE_UP}) AS n", table(ty), columns.join(", "), values.join(", ")), &[])?;
        for (name, link) in &t.links {
            if !self.ontology().object_types.contains_key(&link.to) || link.to == *ty {
                continue;
            }
            trial.execute(
                &format!(
                    "INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id)
                     SELECT $1, $2, 'sepia:test-' || row_number() OVER (ORDER BY many DESC, _id), $3, _id FROM (
                         SELECT t._id, (SELECT count(*) FROM sepia.links l WHERE l.to_type = $3 AND l.to_id = t._id) AS many FROM {} t ORDER BY 2 DESC, 1 LIMIT {MADE_UP}) busiest",
                    table(&link.to)
                ),
                &[&ty, name, &link.to],
            )?;
        }
        Ok(MADE_UP)
    }

    /// Works out each formula, rule and screen as the app would ask for it, and times it.
    fn work_out(&self, store: &str, types: &[String], records: &Map<String, Value>, found: &mut Found) -> Result<Value, Box<dyn std::error::Error>> {
        let ont = self.ontology();
        let mut engine = Engine::connect(&self.compiled, store)?;
        let all = Need { level: ont.levels.len().saturating_sub(1), compartments: ont.compartments.iter().cloned().collect() };
        let actor = Actor { id: "test-run".to_string(), kind: "person".to_string(), works_for: None, via: None, clearance: all };
        let started = Instant::now();
        let mut ask = |found: &mut Found, what: &str, tool: &str, args: Value| -> Option<(Value, u128)> {
            if started.elapsed() > LONGEST {
                found.not_tried.push(what.to_string());
                return None;
            }
            let at = Instant::now();
            let answer = engine.call(&actor, tool, &args);
            let took = at.elapsed();
            if let Some(why) = answer.get("error").and(answer["message"].as_str()) {
                found.warnings.push(format!("{what} can't be worked out: {why}"));
                return None;
            }
            if took > SLOW {
                found.warnings.push(format!(
                    "{what} is slow: {:.1} s. Follow fewer links in it, or keep it to a record's own page rather than a table, a sort or a filter.",
                    took.as_secs_f64()
                ));
            }
            Some((answer, took.as_millis()))
        };
        let (mut formulas, mut rules, mut screens) = (Vec::new(), Vec::new(), Vec::new());
        for ty in types {
            let (count, made_up) = (records[ty]["records"].as_i64().unwrap_or(0), records[ty]["made_up"] == true);
            if count == 0 {
                found.not_tried.push(format!("{ty}'s formulas and rules, because it has no records"));
                continue;
            }
            for (name, f) in &ont.object_types[ty].functions {
                let what = format!("{ty}.{name}");
                if f.over == "set" {
                    if let Some((answer, ms)) = ask(found, &what, "analysis", json!({ "measure": what })) {
                        let empty = answer["value"].is_null() && answer["total"].is_null();
                        if empty && !made_up {
                            found.warnings.push(format!("{what} is empty over every record."));
                        }
                        formulas.push(json!({ "name": what, "ms": ms }));
                    }
                    continue;
                }
                let Some((answer, ms)) = ask(found, &what, "query", json!({ "type": ty, "fields": [name], "limit": TRIED })) else { continue };
                let values: Vec<String> =
                    answer["records"].as_array().into_iter().flatten().map(|r| &r["fields"][name.as_str()]).filter(|v| !v.is_null() && **v != json!([])).map(Value::to_string).collect();
                let of = answer["records"].as_array().map_or(0, Vec::len);
                formulas.push(json!({ "name": what, "ms": ms, "filled": values.len(), "of": of }));
                if made_up || of == 0 {
                    continue;
                }
                if values.is_empty() {
                    found.warnings.push(format!("{what} is empty on all {of} records it was tried on."));
                } else if of >= 10 && values.len() == of && values.iter().all(|v| *v == values[0]) {
                    found.warnings.push(format!("{what} comes out the same on all {of} records it was tried on."));
                }
            }
            for (name, rule) in &ont.object_types[ty].rules {
                let Some(when) = &rule.when else { continue };
                let what = format!("{ty}'s rule {name}");
                if let Some((answer, ms)) = ask(found, &what, "query", json!({ "type": ty, "filter": when, "limit": 1 })) {
                    let matches = answer["total"].as_i64().unwrap_or(0);
                    rules.push(json!({ "name": format!("{ty}.{name}"), "ms": ms, "matches": matches, "of": count }));
                    if matches == count && count >= 10 && !made_up {
                        found.warnings.push(format!("{what} flags every one of the {count} records."));
                    }
                }
            }
        }
        for entry in self.installed.record["entries"].as_array().into_iter().flatten() {
            let name = entry["name"].as_str().unwrap_or_default();
            let what = format!("The tab {}", entry["label"].as_str().unwrap_or(name));
            let asked = if entry["view"] == "overview" {
                ask(found, &what, "overview", json!({ "app": self.installed.record["app"], "entry": name }))
            } else if let Some(ty) = entry["type"].as_str() {
                let columns: Vec<&str> = entry["columns"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let mut args = json!({ "type": ty, "limit": TRIED });
                if !columns.is_empty() {
                    args["fields"] = json!(columns);
                }
                if let Some(by) = entry["sort"]["by"].as_str() {
                    args["sort"] = json!(by);
                    args["descending"] = json!(entry["sort"]["descending"] == true);
                }
                ask(found, &what, "query", args)
            } else {
                None
            };
            let Some((answer, ms)) = asked else { continue };
            for widget in answer["widgets"].as_array().into_iter().flatten() {
                if let Some(why) = widget["result"]["message"].as_str().filter(|_| widget["result"].get("error").is_some()) {
                    found.warnings.push(format!("{what}: {} can't be worked out: {why}", widget["label"].as_str().unwrap_or("a widget")));
                }
            }
            screens.push(json!({ "name": name, "ms": ms }));
        }
        Ok(json!({ "formulas": formulas, "rules": rules, "screens": screens }))
    }
}

/// Copies these types' records, and the links between them, from the store into the test run's database.
fn copy(client: &mut Client, trial: &mut Client, types: &[String]) -> Result<(), String> {
    let there: Vec<String> = client
        .query("SELECT relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = 'objects' AND c.relname = ANY($1)", &[&types])
        .map_err(store_problem)?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let size: i64 = client
        .query_one("SELECT COALESCE(sum(pg_relation_size(c.oid)), 0)::bigint FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = 'objects' AND c.relname = ANY($1)", &[&there])
        .map_err(store_problem)?
        .get(0);
    if size > MOST_COPIED {
        return Err(format!("What this app reads is {} MB in the store, and a test run copies at most {} MB. Draft it with install_pack, and look at it once a person has published it.", size >> 20, MOST_COPIED >> 20));
    }
    for ty in &there {
        copy_table(client, trial, "objects", ty, &table(ty), "")?;
    }
    let named = there.iter().map(|t| text(t)).collect::<Vec<_>>().join(", ");
    if !named.is_empty() {
        copy_table(client, trial, "sepia", "links", "sepia.links", &format!(" WHERE from_type IN ({named}) AND to_type IN ({named})"))?;
    }
    Ok(())
}

/// Copies one table's rows, in the columns both have.
fn copy_table(client: &mut Client, trial: &mut Client, schema: &str, name: &str, full: &str, only: &str) -> Result<(), String> {
    let columns = |c: &mut Client| -> Result<Vec<(String, String)>, String> {
        let rows = c.query("SELECT column_name::text, udt_name::text FROM information_schema.columns WHERE table_schema = $1 AND table_name = $2 ORDER BY ordinal_position", &[&schema, &name]);
        Ok(rows.map_err(store_problem)?.iter().map(|r| (r.get(0), r.get(1))).collect())
    };
    let ours = columns(trial)?;
    let both: Vec<String> = columns(client)?.into_iter().filter(|c| ours.contains(c)).map(|(c, _)| ident(&c)).collect();
    let both = both.join(", ");
    let mut from = client.copy_out(&format!("COPY (SELECT {both} FROM {full}{only}) TO STDOUT (FORMAT binary)")).map_err(store_problem)?;
    let mut to = trial.copy_in(&format!("COPY {full} ({both}) FROM STDIN (FORMAT binary)")).map_err(store_problem)?;
    std::io::copy(&mut from, &mut to).map_err(store_problem)?;
    to.finish().map(|_| ()).map_err(store_problem)
}

/// The same store's address with another database, whether it's written as a URL or as `host=... dbname=...`.
fn with_database(store: &str, database: &str) -> String {
    let Some((scheme, rest)) = store.split_once("://") else { return format!("{store} dbname={database}") };
    let (place, options) = rest.split_once('?').map_or((rest, String::new()), |(place, options)| (place, format!("?{options}")));
    // A password may hold a slash, so the database is what follows the one after the host.
    let host = place.rfind('@').map_or(0, |at| at + 1);
    let end = place[host..].find('/').map_or(place.len(), |at| host + at);
    format!("{scheme}://{}/{database}{options}", &place[..end])
}

#[cfg(test)]
mod tests {
    use super::with_database;

    #[test]
    fn the_same_store_with_another_database() {
        assert_eq!(with_database("postgres://a:b/c@host:5432/sepia?sslmode=require", "t"), "postgres://a:b/c@host:5432/t?sslmode=require");
        assert_eq!(with_database("postgresql://host", "t"), "postgresql://host/t");
        assert_eq!(with_database("host=localhost dbname=sepia", "t"), "host=localhost dbname=sepia dbname=t");
    }
}
