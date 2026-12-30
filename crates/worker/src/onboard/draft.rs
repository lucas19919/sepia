//! What a model drafts from, and what it may see of it. The profiler reads the sources, the agent in `modeller` is
//! given its task and calls back here to compile and try what it writes, and every word of a source's on the way to it
//! goes through the checks here first.

use crate::modeller;
use crate::profile::{self, for_a_model, shape_quoted};
use crate::source::{self, Table};
use crate::{Problem, load_tables, zones_are_supported};
use postgres::{Client, NoTls};
use sepia_ontology::model::{Binding, Bindings};
use sepia_ontology::{Compiled, Inputs, compile_full};
use sepia_query::{Kind, Mode, Translator, V, json_sql};
use sepia_schema::{ident, table};
use serde_json::{Map, Value, json};
use serde_norway::Value as Yaml;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Flags, Onboarding, store_problem};

/// Problems that pass on what a database said, which can quote a row.
const FROM_A_DATABASE: [&str; 5] = ["binding_failed", "load_failed", "identity_failed", "worker_failed", "trial_failed"];

/// Problems a sync words itself, from the model's names and the names of the source's tables and columns.
const OWN_WORDS: [&str; 8] = ["column_gone", "table_missing", "timezone_not_supported", "no_bindings", "transform_cycle", "missing_input", "unknown_input", "unsafe_sql"];

/// What a model may read of what a sync said. Anything this doesn't know the words of stays out.
fn problem_for_a_model(code: &str, message: &str) -> String {
    if FROM_A_DATABASE.contains(&code) {
        for_a_model(message)
    } else if OWN_WORDS.contains(&code) {
        shape_quoted(message)
    } else {
        "What it said isn't shown, because it can quote the source or its login.".to_string()
    }
}

fn problems_json(problems: &[Problem]) -> Vec<Value> {
    problems
        .iter()
        .map(|p| json!({ "code": p.code, "at": p.path, "message": problem_for_a_model(&p.code, &p.message), "fix": p.fix }))
        .collect()
}

/// Where a key in the draft isn't plain text, such as `true:` or `1:`. The compiler reads those as names, but nothing
/// here could review or raise them, so a draft can't use them.
fn keys_that_arent_text(value: &Yaml, at: &str, found: &mut Vec<String>) {
    match value {
        Yaml::Mapping(map) => {
            for (key, inner) in map {
                match key.as_str() {
                    Some(name) => keys_that_arent_text(inner, &if at.is_empty() { name.to_string() } else { format!("{at}.{name}") }, found),
                    None => found.push(if at.is_empty() { "the top level".to_string() } else { at.to_string() }),
                }
            }
        }
        Yaml::Sequence(items) => {
            for (i, inner) in items.iter().enumerate() {
                keys_that_arent_text(inner, &format!("{at}[{i}]"), found);
            }
        }
        _ => {}
    }
}

/// Compiles the draft, and says what the agent should fix. Beyond the language, a draft can only read the sources
/// this onboarding connected, or a model could point a binding at any login this machine holds.
pub fn compile_draft(job: &mut Onboarding) -> Value {
    job.version = None;
    let mut compiled = match compile_full(&job.inputs()) {
        Ok(compiled) => compiled,
        Err(outcome) => {
            let total = outcome.errors.len();
            return json!({
                "compiles": false,
                "total_errors": total,
                "errors": outcome.errors.iter().take(40).map(|d| json!({ "code": d.code, "at": d.path, "message": d.message, "fix": d.fix })).collect::<Vec<_>>(),
            });
        }
    };
    let mut errors = Vec::new();
    let mut odd = Vec::new();
    if let Ok(document) = serde_norway::from_str::<Yaml>(&job.ontology) {
        keys_that_arent_text(&document, "", &mut odd);
    }
    for at in odd {
        errors.push(json!({ "code": "not_a_name", "at": at, "message": "A name here isn't plain text, such as `true` or a number.", "fix": "Use a word in snake_case, or PascalCase for a type." }));
    }
    if compiled.ontology.levels != job.levels {
        errors.push(json!({ "code": "wrong_levels", "at": "levels", "message": format!("The levels have to be exactly: {}.", job.levels.join(", ")), "fix": "Use these." }));
    }
    if let Some(bindings) = &compiled.bindings {
        for (name, found) in &bindings.sources {
            if !job.sources.iter().any(|(n, c)| n == name && *c == found.connector) {
                let connected: Vec<String> = job.sources.iter().map(|(n, c)| format!("{n} ({c})")).collect();
                errors.push(json!({ "code": "not_connected", "at": format!("sources.{name}"), "message": format!("`{name}` with `{}` isn't connected here.", found.connector), "fix": format!("Use what's connected: {}.", connected.join(", ")) }));
            }
        }
        if let Err(problems) = zones_are_supported(bindings) {
            errors.extend(problems_json(&problems));
        }
    } else {
        errors.push(json!({ "code": "no_bindings", "at": "bindings", "message": "There are no bindings, so nothing would load.", "fix": "Write the bindings." }));
    }
    // The language checks what a binding reads itself, and not what the staged transforms it reads were made from.
    for problem in sepia_schema::apps::floor_problems(&compiled, transforms_of(job).as_deref()) {
        errors.push(json!({ "code": "below_source_floor", "at": "bindings", "message": problem, "fix": "Raise what it says to raise." }));
    }
    if !errors.is_empty() {
        return json!({ "compiles": false, "total_errors": errors.len(), "errors": errors });
    }
    job.version = Some(std::mem::take(&mut compiled.version));
    json!({
        "compiles": true,
        "warnings": compiled.warnings.iter().take(40).map(|d| json!({ "code": d.code, "at": d.path, "message": d.message })).collect::<Vec<_>>(),
    })
}

/// The live model's folder, for a draft that started from it. The engine says where that is.
fn live_dir(job: &Onboarding) -> Option<PathBuf> {
    std::env::var_os("SEPIA_MODEL_DIR").map(PathBuf::from).filter(|_| job.starts_from_live())
}

/// The staged transforms a draft would be published with: its own, as an app's install has, or else the live model's.
fn transforms_of(job: &Onboarding) -> Option<String> {
    match job.seed.get("transforms") {
        Some(own) => own.as_str().map(str::to_string),
        None => live_dir(job).and_then(|dir| std::fs::read_to_string(dir.join(sepia_schema::transforms::FILE)).ok()).filter(|t| !t.trim().is_empty()),
    }
}

/// The tables a draft needs, from what the profiler already read, so trying again doesn't go back to the source.
fn sampled_tables(job: &Onboarding, bindings: &Bindings, transforms: Option<&sepia_schema::transforms::Transforms>) -> Result<Vec<Table>, Vec<Problem>> {
    let mut problems = Vec::new();
    let mut found = Vec::new();
    let known = job.profile["tables"].as_array().cloned().unwrap_or_default();
    for (source, wanted) in source::needed_tables(bindings, transforms) {
        for name in wanted {
            let label = format!("{source}.{name}");
            let hit = known.iter().find(|t| t["table"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(&label)));
            match hit {
                Some(table) => {
                    let spelled = table["table"].as_str().unwrap_or_default();
                    let mut parts = spelled.splitn(3, '.');
                    let (_, schema, entity) = (parts.next(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
                    found.push(Table {
                        source: source.clone(),
                        schema: schema.to_string(),
                        name: entity.to_string(),
                        file: PathBuf::from(table["file"].as_str().unwrap_or_default()),
                        rows: table["read"].as_u64().unwrap_or(0),
                        changes_only: false,
                        high_water: None,
                        expired: false,
                    });
                }
                None => problems.push(Problem::new("table_missing", &format!("bindings: {label}"), format!("`{source}` has no table `{name}`."), "Use the names list_tables gives, written source.schema.table in `from`, and schema.table in `query`.")),
            }
        }
    }
    if problems.is_empty() { Ok(found) } else { Err(problems) }
}

/// What came of a trial load: how full each type came out, what was turned away and why, and whether the functions
/// and rules run on real records. It holds counts, and shapes in place of values.
fn trial_report(trial: &mut Client, compiled: &Compiled, bindings: &Bindings, tables: &[Table], stats: &Value, profile: &Value) -> Result<Value, String> {
    let mut types = Map::new();
    for (ty, t) in &compiled.ontology.object_types {
        let bound: BTreeSet<&String> = bindings.bindings.iter().filter(|b| &b.object_type == ty).flat_map(|b| b.columns.keys()).collect();
        let columns: Vec<(&String, String)> = bound.iter().filter_map(|name| t.properties.get(*name).map(|p| (*name, if p.ty == "money" { format!("{name}__amount") } else { (*name).clone() }))).collect();
        let counts: Vec<String> = columns.iter().map(|(_, c)| format!("count({})", ident(c))).collect();
        let all = std::iter::once("count(*)".to_string()).chain(counts).collect::<Vec<_>>().join(", ");
        let row = trial.query_one(&format!("SELECT {all} FROM {}", table(ty)), &[]).map_err(store_problem)?;
        let records: i64 = row.get(0);
        let mut filled = Map::new();
        let mut never_filled = Vec::new();
        for (i, (name, _)) in columns.iter().enumerate() {
            let count: i64 = row.get(i + 1);
            if count == 0 && records > 0 {
                never_filled.push(json!(name));
            }
            filled.insert((*name).clone(), json!(count));
        }
        let mut functions = Map::new();
        for (name, function) in t.functions.iter().filter(|(_, f)| f.over != "set") {
            let next = Cell::new(0);
            let root = V::Rec { ty: ty.clone(), id: "r._id".to_string(), alias: Some("r".to_string()) };
            // A true or false always has a value, so what says something is how often it's true.
            let outcome = Translator::new(&compiled.ontology, Mode::Full, Some(root), &next).translate(&function.expression).and_then(|value| {
                let (label, condition) = match &value {
                    V::Scalar { sql, kind: Kind::Bool } => ("true_on", format!("({sql})")),
                    _ => {
                        let sql = json_sql(&value)?;
                        ("has_a_value_on", format!("({sql}) IS NOT NULL AND ({sql}) <> '[]'::jsonb"))
                    }
                };
                let count: i64 = trial.query_one(&format!("SELECT count(*) FILTER (WHERE {condition}) FROM {} r", table(ty)), &[]).map(|r| r.get(0)).map_err(|e| for_a_model(&e.to_string()))?;
                Ok(json!({ label: count }))
            });
            functions.insert(name.clone(), outcome.unwrap_or_else(|why| json!({ "problem": why })));
        }
        let seen = &stats["types"][ty];
        types.insert(ty.clone(), json!({
            "records": records,
            "quarantined": seen["quarantined"],
            "filled": filled,
            "never_filled": never_filled,
            "functions": functions,
        }));
    }
    let links: Vec<Value> = trial
        .query("SELECT from_type, link, count(DISTINCT from_id), count(*) FROM sepia.links GROUP BY 1, 2 ORDER BY 1, 2", &[])
        .map_err(store_problem)?
        .iter()
        .map(|r| json!({ "link": format!("{}.{}", r.get::<_, String>(0), r.get::<_, String>(1)), "records_with_it": r.get::<_, i64>(2), "links": r.get::<_, i64>(3) }))
        .collect();
    let mut reasons: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut withheld: HashMap<String, BTreeSet<String>> = HashMap::new();
    for row in trial.query("SELECT object_type, r, count(*) FROM sepia.quarantine, jsonb_array_elements_text(reasons) AS r WHERE resolved_sync IS NULL GROUP BY 1, 2", &[]).map_err(store_problem)? {
        let ty: String = row.get(0);
        let hidden = withheld.entry(ty.clone()).or_insert_with(|| withheld_properties(bindings, profile, &ty));
        *reasons.entry((ty, reason_for_a_model(row.get(1), Some(hidden)))).or_default() += row.get::<_, i64>(2);
    }
    let mut quarantine: Vec<((String, String), i64)> = reasons.into_iter().collect();
    quarantine.sort_by_key(|(_, count)| -count);
    let shown: Vec<Value> = quarantine.iter().take(30).map(|((ty, reason), count)| json!({ "type": ty, "reason": reason, "rows": count })).collect();
    let flags_result = crate::outbox::refresh_flags(trial, compiled, None);
    let flagged: Vec<Value> = trial
        .query("SELECT object_type, rule, count(*) FROM sepia.flags WHERE closed_at IS NULL GROUP BY 1, 2 ORDER BY 1, 2", &[])
        .map_err(store_problem)?
        .iter()
        .map(|r| json!({ "type": r.get::<_, String>(0), "rule": r.get::<_, Option<String>>(1), "open": r.get::<_, i64>(2) }))
        .collect();
    let known = profile["tables"].as_array().cloned().unwrap_or_default();
    let partly: Vec<Value> = tables
        .iter()
        .filter_map(|t| {
            let label = format!("{}.{}.{}", t.source, t.schema, t.name);
            let table = known.iter().find(|k| k["table"] == label.as_str())?;
            (table["rows"].as_u64() != table["read"].as_u64()).then(|| json!({ "table": label, "read": table["read"], "holds": table["rows"] }))
        })
        .collect();
    let mut report = json!({
        "loaded": true,
        "types": types,
        "links": links,
        "links_with_no_target": stats["links_with_no_target"],
        "quarantine": shown,
        "quarantine_total": stats["open_quarantine"],
        "rules_not_checked_on_load": stats["invariants_not_checked"],
        "flags": flagged,
    });
    if flags_result.get("problem").is_some() {
        report["flags_problem"] = json!(for_a_model(flags_result["problem"].as_str().unwrap_or_default()));
    }
    if !partly.is_empty() {
        report["only_partly_read"] = json!(partly);
        report["note"] = json!("Some tables hold more than was read, so a link can look empty only because its target wasn't read yet.");
    }
    Ok(report)
}

/// A trial that crashed leaves its database behind, with rows in it, so any from more than an hour ago go. No trial
/// takes that long.
pub(super) fn sweep_trials(client: &mut Client, now: u128) {
    let Ok(rows) = client.query("SELECT datname::text FROM pg_database WHERE datname LIKE 'sepia\\_trial\\_%'", &[]) else { return };
    for row in rows {
        let name: String = row.get(0);
        let started = name.rsplit('_').next().and_then(|m| m.parse::<u128>().ok()).unwrap_or(0);
        if now.saturating_sub(started) > 3_600_000 {
            let _ = client.batch_execute(&format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", ident(&name)));
        }
    }
}

/// Loads the draft into a throwaway database, reports on it, and drops it. A sync runs only what a person published.
pub fn try_draft(client: &mut Client, job: &mut Onboarding) -> Value {
    job.trial = Value::Null;
    let compile = compile_draft(job);
    if !job.compiled_ok() {
        return compile;
    }
    let compiled = match compile_full(&job.inputs()) {
        Ok(compiled) => compiled,
        Err(_) => return json!({ "error": "doesnt_compile", "message": "The draft doesn't compile.", "fix": "Use save_draft." }),
    };
    let Some(bindings) = &compiled.bindings else { return json!({ "error": "no_bindings", "message": "There are no bindings.", "fix": "Write them." }) };
    // A change drafted from the live model keeps its staged transforms, which `transforms.yaml` in the live folder
    // holds, so the trial runs them over the samples as a sync would.
    let transforms = match live_dir(job).map(|dir| crate::read_transforms(&dir, bindings)).transpose() {
        Ok(found) => found.flatten(),
        Err(problems) => return json!({ "loaded": false, "problems": problems_json(&problems) }),
    };
    let tables = match sampled_tables(job, bindings, transforms.as_ref()) {
        Ok(tables) => tables,
        Err(problems) => return json!({ "loaded": false, "problems": problems_json(&problems) }),
    };
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    sweep_trials(client, millis);
    let database = format!("sepia_trial_{}_{millis}", std::process::id());
    // What the store says here can name the store, so it goes to the person running this, not to the model.
    if let Err(e) = client.batch_execute(&format!("CREATE DATABASE {database}")) {
        eprintln!("A throwaway database couldn't be made: {e}");
        return json!({ "error": "no_throwaway_store", "message": "A throwaway database couldn't be made.", "fix": "This isn't something you can fix. Stop, and say so." });
    }
    let report = (|| -> Result<Value, Vec<Problem>> {
        let internal = |e: String| {
            eprintln!("The trial failed: {e}");
            vec![Problem::new("trial_failed", "trial", "The throwaway store couldn't be used.", "This isn't something you can fix. Stop, and say so.")]
        };
        let mut config: postgres::Config = job.place.store.parse().map_err(|e: postgres::Error| internal(e.to_string()))?;
        config.dbname(&database);
        let mut trial = config.connect(NoTls).map_err(|e| internal(e.to_string()))?;
        let stats = load_tables(&mut trial, &compiled, bindings, &tables, "trial", &std::collections::HashSet::new(), &std::collections::HashSet::new(), false, transforms.as_ref())?.stats;
        trial_report(&mut trial, &compiled, bindings, &tables, &stats, &job.profile).map_err(internal)
    })();
    let _ = client.batch_execute(&format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)"));
    match report {
        Ok(report) => {
            job.trial = report.clone();
            report
        }
        Err(problems) => json!({ "loaded": false, "problems": problems_json(&problems) }),
    }
}

pub(super) fn binding_tables(binding: &Binding) -> Vec<String> {
    if let Some(from) = &binding.from {
        return vec![from.clone()];
    }
    source::query_tables(binding).into_iter().map(|(source, t)| format!("{source}.{t}")).collect()
}

/// Whether SQL names a column. One whose name isn't a single word, such as `Konto Nummer`, is looked for as it's
/// written, wherever it is.
fn mentions_word(text: &str, word: &str) -> bool {
    let splits = |c: char| !c.is_alphanumeric() && c != '_';
    let word = word.to_lowercase();
    if word.contains(splits) {
        return text.to_lowercase().contains(&word) || text.to_lowercase().contains(&word.replace('"', "\"\""));
    }
    text.split(splits).any(|w| w.to_lowercase() == word)
}

/// Where a type's bindings read a source column that looks sensitive: the property, the column, and why it looks it.
pub(super) fn sensitive_reads<'b>(bindings: &'b Bindings, profile: &Value, ty: &str) -> Vec<(&'b String, String, Value)> {
    let known = profile["tables"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for binding in bindings.bindings.iter().filter(|b| b.object_type == ty) {
        for table_name in binding_tables(binding) {
            let Some(found) = known.iter().find(|t| t["table"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(&table_name))) else { continue };
            for column in found["columns"].as_array().into_iter().flatten().filter(|c| c.get("sensitive").is_some()) {
                let column_name = column["name"].as_str().unwrap_or_default();
                for (property, bound) in &binding.columns {
                    let reads_it = bound.from.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(column_name)) || bound.sql.as_deref().is_some_and(|s| mentions_word(s, column_name));
                    if reads_it {
                        out.push((property, format!("{table_name}.{column_name}"), column["sensitive"].clone()));
                    }
                }
            }
        }
    }
    out
}

/// Properties whose values a model never gets, not even by shape, because they're read from a column that looks
/// sensitive. A query can rename a column, so where a binding's query names one, every property it fills counts.
fn withheld_properties(bindings: &Bindings, profile: &Value, ty: &str) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = sensitive_reads(bindings, profile, ty).into_iter().map(|(property, _, _)| property.clone()).collect();
    let known = profile["tables"].as_array().cloned().unwrap_or_default();
    for binding in bindings.bindings.iter().filter(|b| b.object_type == ty) {
        let Some(query) = &binding.query else { continue };
        let names_one = binding_tables(binding)
            .iter()
            .filter_map(|name| known.iter().find(|t| t["table"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(name))))
            .flat_map(|t| t["columns"].as_array().cloned().unwrap_or_default())
            .any(|c| c.get("sensitive").is_some() && mentions_word(query, c["name"].as_str().unwrap_or_default()));
        if names_one {
            out.extend(binding.columns.keys().cloned());
        }
    }
    out
}

/// What a draft from the live model is for, as the agent reads it. What failed can quote the source, so whatever the
/// model is cleared for, a database's words become the kind of error it was, a value becomes its shape, and a record's
/// key isn't named. A value from a column that looks sensitive keeps no shape either. The profile's tools give a model
/// what it may see.
fn task_for_a_model(job: &Onboarding) -> Option<String> {
    if !job.starts_from_live() {
        return None;
    }
    let built_for = job.seed["live_goal"].as_str().map(|g| format!("The live model was built for this: {g}\n\n")).unwrap_or_default();
    let failed = &job.seed["failed"];
    let task = if let Some(wanted) = job.seed["wanted"].as_str() {
        let wanted = std::iter::once(wanted.to_string()).chain(super::together::goals(&job.joined)).collect::<Vec<_>>().join("\n");
        let added: Vec<String> = job.seed["added_sources"].as_array().into_iter().flatten().map(|s| format!("`{}` ({})", s["name"].as_str().unwrap_or_default(), s["connector"].as_str().unwrap_or_default())).collect();
        let more = if added.is_empty() { String::new() } else { format!(" It can read more sources for that now, which the profile holds too: {}. Add each to the bindings' `sources` to use it.", added.join(", ")) };
        format!("The firm wants it to do more: {wanted}\n\nExtend the model for that.{more}")
    } else if let Some(problems) = failed["problems"].as_array() {
        let said: Vec<String> = problems
            .iter()
            .map(|p| {
                let code = p["code"].as_str().unwrap_or("failed");
                let message = problem_for_a_model(code, p["message"].as_str().unwrap_or_default());
                format!("- `{code}` at {}: {message} {}", p["path"].as_str().unwrap_or("the sync"), p["fix"].as_str().unwrap_or_default()).trim_end().to_string()
            })
            .collect();
        format!("A sync of the live model stopped, so nothing was loaded. It said:\n{}\n\nFind what changed in the source, from what the profile holds now, and fix the model so it loads again.", said.join("\n"))
    } else if let Some(ty) = failed["quarantine"].as_str() {
        let withheld = sensitive_properties(job, ty);
        let mut reasons: BTreeMap<String, i64> = BTreeMap::new();
        for r in failed["reasons"].as_array().into_iter().flatten() {
            *reasons.entry(reason_for_a_model(r["reason"].as_str().unwrap_or_default(), withheld.as_ref())).or_default() += r["rows"].as_i64().unwrap_or(0);
        }
        let mut reasons: Vec<(String, i64)> = reasons.into_iter().collect();
        reasons.sort_by_key(|(_, rows)| -rows);
        let lines: Vec<String> = reasons.iter().take(30).map(|(reason, rows)| format!("- {rows} {}: {reason}", if *rows == 1 { "row" } else { "rows" })).collect();
        format!(
            "Rows of {ty} fail their checks, so they wait in quarantine and aren't in the model:\n{}\n\nA value is shown by its shape, where 9 is a digit and A is a letter. Find out why they fail, from what the profile holds, and change what turns away rows that should load. A row that's really wrong in the source can stay in quarantine, and if you leave some there, say which in `guesses`.",
            lines.join("\n")
        )
    } else {
        "Carry on from where it is.".to_string()
    };
    Some(format!("{built_for}{task}"))
}

/// Properties of a type whose values a model never gets, by the live model's bindings and what the profile says now.
/// `None` means Sepia can't tell, so no value goes, not even by its shape.
fn sensitive_properties(job: &Onboarding, ty: &str) -> Option<BTreeSet<String>> {
    if job.profile["tables"].as_array().is_none_or(|t| t.is_empty()) {
        return None;
    }
    let inputs = Inputs { ontology: job.seed["ontology"].as_str().unwrap_or_default().to_string(), bindings: job.seed["bindings"].as_str().map(str::to_string), connectors: job.connectors() };
    let compiled = compile_full(&inputs).ok()?;
    Some(withheld_properties(compiled.bindings.as_ref()?, &job.profile, ty))
}

/// What failed, once drafting is over: what a sync said and why rows waited, with nothing from the source in it, the
/// same as the profile keeps its statistics but not its values.
pub(super) fn seed_without_values(job: &Onboarding) -> Value {
    if !job.starts_from_live() {
        return Value::Null;
    }
    let mut out = job.seed.clone();
    let withheld = job.seed["failed"]["quarantine"].as_str().and_then(|ty| sensitive_properties(job, ty));
    for problem in out["failed"]["problems"].as_array_mut().into_iter().flatten() {
        let code = problem["code"].as_str().unwrap_or_default().to_string();
        problem["message"] = json!(problem_for_a_model(&code, problem["message"].as_str().unwrap_or_default()));
    }
    for reason in out["failed"]["reasons"].as_array_mut().into_iter().flatten() {
        reason["reason"] = json!(reason_for_a_model(reason["reason"].as_str().unwrap_or_default(), withheld.as_ref()));
    }
    out
}

/// One quarantine reason, for a model. Merging names the records it isn't sure about, and those are a source's keys. A
/// value of a property in `withheld`, or of any property if that's `None`, keeps no shape either.
pub(super) fn reason_for_a_model(reason: &str, withheld: Option<&BTreeSet<String>>) -> String {
    let reason = match reason.find(" They are: ") {
        Some(at) => format!("{} They are several source records.", &reason[..at]),
        None => reason.to_string(),
    };
    let quoting = reason.strip_prefix('`').and_then(|rest| rest.split_once('`')).filter(|(_, after)| after.starts_with(": the value '") || after.starts_with(": '"));
    if let Some((property, _)) = quoting.filter(|(property, _)| withheld.is_none_or(|w| w.contains(*property))) {
        return format!("`{property}`: a value doesn't fit. It isn't shown, not even by its shape, because its column may be sensitive.");
    }
    shape_quoted(&reason)
}

pub(super) fn run_profile(client: &mut Client, job: &mut Onboarding) -> Result<Value, String> {
    // A system that reads what it can do from its profile, such as a `rest` source, is read with the change's own
    // profiles: the live model's, and the one given for a source the change adds. They name what to read, not values.
    let given = job.connectors();
    if !given.is_empty() {
        let profiles = job.profiles();
        if profiles.exists() {
            std::fs::remove_dir_all(&profiles).map_err(|e| format!("Can't clear the last profiles: {e}"))?;
        }
        std::fs::create_dir_all(&profiles).map_err(|e| format!("Can't write the profiles to read with: {e}"))?;
        for (system, text) in &given {
            std::fs::write(profiles.join(format!("{system}.yaml")), text).map_err(|e| format!("Can't write the profile of `{system}`: {e}"))?;
        }
        job.place.connectors.profiles = Some(profiles);
    }
    let mut warnings = Vec::new();
    for (source, connector) in &job.sources {
        let checked = job
            .place
            .connectors
            .probe(source, connector)
            .map_err(|e| format!("Can't connect to `{source}`: {}. Check that {} holds its login.", e["error"].as_str().unwrap_or("it didn't answer"), source::dsn_env(source)))?;
        if checked["read_only"] == false {
            warnings.push(format!("The login for `{source}` can write. Onboarding only reads, but it's safer to give it one that can't."));
        }
    }
    let work = job.work();
    // Tables that have gone since the last profile mustn't leave their rows behind.
    if work.exists() {
        std::fs::remove_dir_all(&work).map_err(|e| format!("Can't clear the last samples: {e}"))?;
    }
    // A source added in Connect reads only the tables that were ticked there.
    job.profile = profile::profile(&job.place.connectors, &job.sources, &job.tables, &work)?;
    job.state = "profiled".to_string();
    job.trial = Value::Null;
    job.save(client)?;
    let sensitive = job.profile["tables"].as_array().into_iter().flatten().flat_map(|t| t["columns"].as_array().into_iter().flatten()).filter(|c| c.get("sensitive").is_some()).count();
    Ok(json!({ "tables": job.profile["table_count"], "rows": job.profile["total_rows"], "sensitive_columns": sensitive, "problems": job.profile["problems"], "warnings": warnings }))
}

/// Every compartment a value could be in: those the draft declares, if it compiles, and those anyone is cleared for.
/// A store that can't be read counts as holding one nobody has heard of, so no endpoint is cleared for it.
fn every_compartment(client: &mut Client, job: &Onboarding) -> BTreeSet<String> {
    let mut all: BTreeSet<String> = compile_full(&job.inputs()).map(|c| c.ontology.compartments.into_iter().collect()).unwrap_or_default();
    match client.query("SELECT DISTINCT unnest(compartments) FROM sepia.actors", &[]) {
        Ok(rows) => all.extend(rows.iter().map(|r| r.get::<_, String>(0))),
        Err(_) => {
            all.insert("(the store couldn't be read)".to_string());
        }
    }
    all
}

pub(super) fn draft(client: &mut Client, job: &mut Onboarding, flags: &Flags) -> Result<Value, String> {
    if job.state == "connected" {
        return Err("Run `onboard profile` first, because the agent works from what it finds.".to_string());
    }
    let endpoint = sepia_gateway::for_job(client, &job.levels, "modelling")?.ok_or("No endpoint is set for modelling. Use `onboard endpoint`.")?;
    // Letting values through holds for this run only, and its model.
    let allowed_by = if flags.allow_samples { Some(flags.needed("by").map_err(|_| "Letting a model see values needs a person to say so, with --by.".to_string())?) } else { None };
    // What the change is for was written from what was read at a level, so a model below that can't be told it.
    if let Some(wanted) = job.seed["wanted_level"].as_u64().map(|l| l as usize)
        && wanted > endpoint.highest_level
    {
        let level = job.levels.get(wanted).cloned().unwrap_or_else(|| wanted.to_string());
        return Err(format!(
            "What this change is for was written from what's cleared for {level}, above the model set for modelling, so that model can't be told it. Set a model cleared for {level} for modelling, or start the change again in your own words."
        ));
    }
    // A value nobody has classified yet counts as the highest level, and as in every compartment there is.
    let cleared = endpoint.highest_level + 1 == job.levels.len() && every_compartment(client, job).iter().all(|c| endpoint.compartments.contains(c));
    let samples_allowed = cleared || allowed_by.is_some();
    if job.draft_saw_values && !samples_allowed && !job.ontology.trim().is_empty() {
        let who = if job.starts_from_live() { "This draft, or the live model it starts from, was written by someone who saw values" } else { "A model that saw values wrote this draft" };
        return Err(format!("{who}, and it may quote them, so only a model cleared for values can carry on with it. Use one, or let this one see values when you draft it again (`--allow-samples --by NAME` on the command line)."));
    }
    job.samples_allowed_by = allowed_by;
    job.draft_saw_values |= samples_allowed;
    let notes = job.notes.clone();
    let task = task_for_a_model(job);
    job.state = "drafting".to_string();
    job.summary.clear();
    job.guesses = json!([]);
    job.save(client)?;
    let result = modeller::run(client, job, &endpoint, samples_allowed, notes, task);
    if result.is_ok() {
        job.state = "drafted".to_string();
        // Someone who asked for changes read what it assumed, so what's left of that is the model's to say.
        if job.notes.is_none() {
            job.guesses = super::together::still_assumed(&job.joined, &job.guesses);
        }
        job.notes = None;
    }
    job.save(client)?;
    if result.is_ok() {
        super::together::covered(client, job)?;
    }
    let mut done = result?;
    done["samples_seen"] = json!(samples_allowed);
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_reaches_a_model_by_shape_and_without_keys() {
        let none = BTreeSet::new();
        assert_eq!(reason_for_a_model("`placed_on`: the value 'gestern' doesn't fit a date.", Some(&none)), "`placed_on`: the value 'AAAAAAA' doesn't fit a date.");
        assert_eq!(reason_for_a_model("`status`: 'lost' isn't an allowed value.", Some(&none)), "`status`: 'AAAA' isn't an allowed value.");
        // A merge names the source records it isn't sure of, and their keys are the source's.
        let merged = reason_for_a_model("These rows look like one Customer, but they hold different values for [email], so it isn't sure they're the same. They are: crm:0031, erp:1492.", Some(&none));
        assert!(!merged.contains("1492") && !merged.contains("crm:"), "{merged}");
        assert!(merged.ends_with("They are several source records."), "{merged}");
        // A value of a column that looks sensitive keeps no shape either.
        let sensitive = BTreeSet::from(["bank_account".to_string()]);
        let hidden = reason_for_a_model("`bank_account`: the value 'DE89370400440532013000' doesn't fit a integer.", Some(&sensitive));
        assert!(!hidden.contains("DE89") && !hidden.contains("AA99"), "{hidden}");
        // Reasons that quote nothing go as they are.
        assert_eq!(reason_for_a_model("`name` is required, but it's empty.", Some(&sensitive)), "`name` is required, but it's empty.");
        assert_eq!(reason_for_a_model("The required link `customer` has no matching record.", Some(&none)), "The required link `customer` has no matching record.");
        // When Sepia can't tell which columns look sensitive, no value goes, not even by its shape.
        let unsure = reason_for_a_model("`placed_on`: the value 'gestern' doesn't fit a date.", None);
        assert!(!unsure.contains("gestern") && !unsure.contains("AAAAAAA"), "{unsure}");
    }

    const ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal]
object_types:
  Customer:
    meaning: "A firm that buys from us."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      bank_account: { type: string, meaning: "Its bank account." }
    security:
      read: { level: internal }
"#;

    fn withheld(bindings: &str) -> BTreeSet<String> {
        let profile = json!({ "tables": [{ "table": "erp.public.kd_st", "columns": [{ "name": "kdnr" }, { "name": "nm1" }, { "name": "iban", "sensitive": "Its name says it's a bank account." }] }] });
        let inputs = Inputs { ontology: ONTOLOGY.to_string(), bindings: Some(bindings.to_string()), connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|o| panic!("{:?}", o.errors));
        withheld_properties(compiled.bindings.as_ref().unwrap(), &profile, "Customer")
    }

    #[test]
    fn a_sensitive_column_is_withheld_even_under_another_name() {
        let head = "language: \"0.1\"\nsources:\n  erp: { connector: postgres, timezone: UTC }\nbindings:\n  - object_type: Customer\n";
        let direct = format!("{head}    from: erp.public.kd_st\n    source_key: kdnr\n    columns:\n      name: nm1\n      bank_account: iban\n");
        assert_eq!(withheld(&direct), BTreeSet::from(["bank_account".to_string()]));
        // A query can rename the column, so everything the binding fills counts.
        let renamed = format!("{head}    source: erp\n    query: \"SELECT kdnr, nm1, iban AS acct FROM public.kd_st\"\n    source_key: kdnr\n    columns:\n      name: nm1\n      bank_account: acct\n");
        assert_eq!(withheld(&renamed), BTreeSet::from(["bank_account".to_string(), "name".to_string()]));
    }
}
