//! A test run of an app before it's installed. The worker reads what the app would into a throwaway database, and each
//! formula, rule and screen is worked out and timed on it here, by the engine the app itself would ask. No action runs.
//! It says counts and times by the model's own names, never a value a source holds.

use super::*;
use sepia_ontology::check::Need;
use sepia_ontology::{Compiled, Inputs, compile_full};
use sepia_schema::{ident, with_database};
use std::time::{Duration, Instant};

/// How many records each formula is worked out on, as many as a table shows at once.
const TRIED: i64 = 50;
/// What takes longer than this is said to be slow.
const SLOW: Duration = Duration::from_secs(2);
/// Nothing more is worked out after this long, and what's left is named.
const LONGEST: Duration = Duration::from_secs(30);
/// Held while a test run goes, so there's one at a time.
const LOCK: i64 = 7364931;

/// What's found as it goes.
#[derive(Default)]
struct Found {
    warnings: Vec<String>,
    not_tried: Vec<String>,
}

/// Runs the worker's `try-app`, and works out what it read. `args` are the worker's.
pub(super) fn run(engine: &mut Engine<'_>, worker: &Worker, args: &[String]) -> Value {
    let free = engine.client.query_one("SELECT pg_try_advisory_lock($1)", &[&LOCK]).is_ok_and(|r| r.get(0));
    if !free {
        return refused_with_fix("test_running", "Another test run is going.", "Try again once it's done, in a minute.");
    }
    let report = finish(&mut engine.client, &worker.store, answer(worker.run(args), "onboard"));
    let _ = engine.client.execute("SELECT pg_advisory_unlock($1)", &[&LOCK]);
    report
}

/// The report on what the worker read, if it read anything, and the throwaway database gone.
pub fn finish(client: &mut postgres::Client, store: &str, mut report: Value) -> Value {
    let Some(trial) = report.as_object_mut().and_then(|r| r.remove("trial")) else { return report };
    let report = tried(store, &trial, &report);
    if let Some(database) = trial["database"].as_str() {
        let _ = client.batch_execute(&format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", ident(database)));
    }
    report
}

/// What came of each formula, rule and screen.
fn tried(store: &str, trial: &Value, read: &Value) -> Value {
    let said = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let texts = |v: &Value| v.as_array().into_iter().flatten().map(said).collect::<Vec<_>>();
    let connectors = trial["connectors"].as_object().into_iter().flatten().map(|(name, profile)| (name.clone(), said(profile))).collect();
    let model = Inputs { ontology: said(&trial["ontology"]), bindings: Some(said(&trial["bindings"])), connectors };
    let mut found = Found { warnings: texts(&read["warnings"]), ..Found::default() };
    let worked = compile_full(&model).map_err(|_| "the model with the app in it doesn't compile".into()).and_then(|compiled| {
        work_out(&compiled, &trial["record"], &with_database(store, &said(&trial["database"])), &texts(&trial["types"]), &read["records"], &mut found)
    });
    let worked = match worked {
        Ok(worked) => worked,
        Err(e) => {
            eprintln!("The test run failed: {e}");
            return refused_with_fix("test_failed", "The test run's own database couldn't be used, so nothing was tried.", "Tell whoever runs Sepia.");
        }
    };
    let next = if found.warnings.is_empty() {
        "Nothing looks wrong. install_pack drafts it for a person to publish."
    } else {
        "Look at each warning, change the pack with save_pack, and test it again."
    };
    json!({
        "ok": found.warnings.is_empty(), "read": true, "tested": read["tested"], "records": read["records"], "formulas": worked["formulas"], "rules": worked["rules"], "screens": worked["screens"],
        "warnings": found.warnings, "not_tried": found.not_tried, "next": next,
    })
}

/// Works out each formula, rule and screen as the app would ask for it, and times it.
fn work_out(compiled: &Compiled, record: &Value, store: &str, types: &[String], records: &Value, found: &mut Found) -> Result<Value, Box<dyn std::error::Error>> {
    let ont = &compiled.ontology;
    let mut engine = Engine::connect(compiled, store)?;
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
    for entry in record["entries"].as_array().into_iter().flatten() {
        let name = entry["name"].as_str().unwrap_or_default();
        let what = format!("The tab {}", entry["label"].as_str().unwrap_or(name));
        let asked = if entry["view"] == "overview" {
            ask(found, &what, "overview", json!({ "app": record["app"], "entry": name }))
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
