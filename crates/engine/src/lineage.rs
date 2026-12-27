//! Lineage in Build's Sources: the synced tables, the model's staged transforms and the types
//! the bindings fill, wired in the order they run, with each step's rows, time, checks and drift from its last runs.
//!
//! It's for data managers only: a person whose role gives them Build. Each part is shown only to someone who may read a
//! type it fills, directly or through later steps, so a manager not cleared for a compartment sees nothing of the
//! tables, steps and types that only feed what's in it, and nothing of them is counted. A table or step that fills no
//! type at all holds data nobody has classified, which counts as the highest level, so only someone who may manage
//! everything sees it. It never shows a row's values: names, counts, times and column names only. Transforms are
//! changed through Changes, like bindings. This only reads.

use crate::{Actor, Engine};
use crate::manager::{Worker, may_change, may_manage};
use sepia_ontology::model::Binding;
use sepia_schema::transforms::{self, CATALOG, Input, Transforms};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// How many of a step's runs it shows.
const RUNS_SHOWN: i64 = 5;

fn refused(code: &str, message: &str, fix: &str) -> Value {
    json!({ "error": code, "message": message, "fix": fix })
}

/// The tables a query reads after FROM and JOIN, as written: those with a dot. A table this misses isn't drawn.
fn tables_in_query(query: &str) -> Vec<String> {
    let words: Vec<String> = query.replace('"', "").split_whitespace().map(str::to_string).collect();
    let mut tables = Vec::new();
    for pair in words.windows(2) {
        let keyword = pair[0].to_lowercase();
        if (keyword == "from" || keyword == "join") && !pair[1].starts_with('(') {
            let name = pair[1].trim_end_matches([',', ')', ';']).to_string();
            if name.contains('.') && !tables.contains(&name) {
                tables.push(name);
            }
        }
    }
    tables
}

/// What one binding reads: synced tables, as `source.schema.table`, and staged steps, by name.
fn reads_of(binding: &Binding, steps: &Transforms) -> (Vec<String>, Vec<String>) {
    let sources = binding.read_sources();
    if let Some(from) = &binding.from {
        return (vec![from.clone()], Vec::new());
    }
    let Some(query) = &binding.query else { return (Vec::new(), Vec::new()) };
    let mut tables = Vec::new();
    let mut read_steps = Vec::new();
    for table in tables_in_query(query) {
        let parts: Vec<&str> = table.split('.').collect();
        if parts.len() == 2 && parts[0].eq_ignore_ascii_case(CATALOG) {
            if let Some(step) = steps.step(parts[1]) {
                read_steps.push(step.name.clone());
            }
            continue;
        }
        let named = sources.iter().find(|s| parts.len() == 3 && s.eq_ignore_ascii_case(parts[0]));
        let label = match named {
            Some(source) => format!("{source}.{}", parts[1..].join(".")),
            None => format!("{}.{table}", sources.first().cloned().unwrap_or_default()),
        };
        if !tables.contains(&label) {
            tables.push(label);
        }
    }
    (tables, read_steps)
}

/// A node's ID in the graph.
fn id(kind: &str, name: &str) -> String {
    format!("{kind}:{name}")
}

/// Build's lineage, as the person reading it may see it. How many rows a table, step or type has counts every record,
/// raised ones too, so only someone cleared for the highest level is told.
pub fn read(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker) -> Value {
    if !may_change(engine, actor) {
        engine.log_helper(actor, "manager.lineage", &json!({}), "refused");
        return refused(
            "not_a_data_manager",
            "Lineage is for whoever looks after the data, which their role says by giving them Build.",
            "Ask whoever manages Sepia for a role with Build, if data is your job.",
        );
    }
    if !engine.log_helper(actor, "manager.lineage", &json!({}), "ok") {
        return refused("audit_failed", "This couldn't be logged, so it isn't shown.", "Try again once the store is back.");
    }
    let compiled = engine.compiled;
    let Some(bindings) = compiled.bindings.as_ref() else {
        return json!({ "nodes": [], "withheld": false, "problems": [] });
    };
    let sources: Vec<String> = bindings.sources.keys().cloned().collect();
    let (steps, problems) = match transforms::read(&worker.model_dir, &sources) {
        Ok(found) => (found.unwrap_or_default(), Vec::new()),
        // What's wrong with the file is the model's own words, not data.
        Err(problems) => (Transforms::default(), problems.into_iter().map(|p| json!({ "code": p.code, "at": p.path, "message": p.message, "fix": p.fix })).collect::<Vec<_>>()),
    };

    // The graph: each node's inputs.
    let mut inputs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut tables: BTreeSet<String> = BTreeSet::new();
    for step in &steps.steps {
        let mut list = Vec::new();
        for input in &step.inputs {
            match input {
                Input::Table { .. } => {
                    tables.insert(input.label());
                    list.push(id("table", &input.label()));
                }
                Input::Step(name) => list.push(id("step", name)),
            }
        }
        inputs.insert(id("step", &step.name), list);
    }
    let mut types: Vec<String> = Vec::new();
    for binding in &bindings.bindings {
        let (read_tables, read_steps) = reads_of(binding, &steps);
        let into = inputs.entry(id("type", &binding.object_type)).or_default();
        for t in read_tables {
            tables.insert(t.clone());
            if !into.contains(&id("table", &t)) {
                into.push(id("table", &t));
            }
        }
        for s in read_steps {
            if !into.contains(&id("step", &s)) {
                into.push(id("step", &s));
            }
        }
        if !types.contains(&binding.object_type) {
            types.push(binding.object_type.clone());
        }
    }

    // Who may see each node: whoever may read a type it fills. Nothing filled is everyone's to see only if they may
    // manage everything.
    let mut feeds: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for ty in &types {
        let mut frontier = vec![id("type", ty)];
        let mut seen = BTreeSet::new();
        while let Some(at) = frontier.pop() {
            for up in inputs.get(&at).into_iter().flatten() {
                if seen.insert(up.clone()) {
                    feeds.entry(up.clone()).or_default().insert(ty.clone());
                    frontier.push(up.clone());
                }
            }
        }
    }
    let everything = may_manage(engine, actor);
    let readable: BTreeSet<String> = types.iter().filter(|ty| engine.can_read_type(actor, ty)).cloned().collect();
    let visible = |node: &str| -> bool {
        if let Some(ty) = node.strip_prefix("type:") {
            return readable.contains(ty);
        }
        match feeds.get(node) {
            Some(filled) => filled.iter().any(|ty| readable.contains(ty)),
            None => everything,
        }
    };
    let all: Vec<String> = tables.iter().map(|t| id("table", t)).chain(steps.steps.iter().map(|s| id("step", &s.name))).chain(types.iter().map(|t| id("type", t))).collect();
    let withheld = all.iter().any(|n| !visible(n));

    // The numbers: each table's rows at the last sync that read it, each step's last runs, and each type's rows.
    let counted = actor.clearance.level + 1 >= compiled.ontology.levels.len();
    let last_sync = engine.client.query_opt("SELECT id, started_at::text, stats FROM sepia.syncs WHERE stats ? 'tables' ORDER BY id DESC LIMIT 1", &[]).ok().flatten();
    let (sync_id, synced_at, stats): (Option<i64>, Option<String>, Value) = match &last_sync {
        Some(r) => (Some(r.get(0)), Some(r.get(1)), r.get::<_, Option<Value>>(2).unwrap_or(Value::Null)),
        None => (None, None, Value::Null),
    };
    let names: Vec<String> = steps.steps.iter().map(|s| s.name.clone()).collect();
    let mut runs: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    if !names.is_empty()
        && let Ok(rows) = engine.client.query(
            "SELECT step, state, why, reason, rows, millis, checks, drift, ran_at::text, sync_id FROM (
                 SELECT *, row_number() OVER (PARTITION BY step ORDER BY id DESC) AS n FROM sepia.transform_runs WHERE step = ANY($1)
             ) r WHERE n <= $2 ORDER BY step, id DESC",
            &[&names, &RUNS_SHOWN],
        )
    {
        for r in rows {
            runs.entry(r.get(0)).or_default().push(json!({
                "state": r.get::<_, String>(1),
                "why": r.get::<_, Option<String>>(2),
                "reason": r.get::<_, Option<String>>(3),
                "rows": r.get::<_, Option<i64>>(4).filter(|_| counted),
                "millis": r.get::<_, Option<i64>>(5),
                "checks": r.get::<_, Value>(6),
                "drift": r.get::<_, Value>(7),
                "ran_at": r.get::<_, String>(8),
                "sync": r.get::<_, Option<i64>>(9),
            }));
        }
    }
    // When each held step last ran clean, so its types say how old their rows are.
    let mut last_good: BTreeMap<String, String> = BTreeMap::new();
    if !names.is_empty()
        && let Ok(rows) = engine.client.query("SELECT step, max(ran_at)::text FROM sepia.transform_runs WHERE step = ANY($1) AND state <> 'held' GROUP BY step", &[&names])
    {
        for r in rows {
            last_good.insert(r.get(0), r.get(1));
        }
    }
    let state_of = |step: &str| runs.get(step).and_then(|r| r.first()).and_then(|r| r["state"].as_str().map(str::to_string));

    let mut nodes = Vec::new();
    for t in &tables {
        let node = id("table", t);
        if !visible(&node) {
            continue;
        }
        let source = t.split('.').next().unwrap_or_default();
        nodes.push(json!({ "id": node, "kind": "table", "name": t, "source": source, "rows": stats["tables"].get(t).filter(|_| counted), "inputs": [] }));
    }
    for step in &steps.steps {
        let node = id("step", &step.name);
        if !visible(&node) {
            continue;
        }
        let own = inputs.get(&node).cloned().unwrap_or_default();
        let hidden: BTreeSet<String> = own.iter().filter(|i| !visible(i)).cloned().collect();
        let hidden_labels: Vec<String> = hidden.iter().map(|h| h.split_once(':').map(|(_, n)| n.to_string()).unwrap_or_default()).collect();
        let shown: Vec<&String> = own.iter().filter(|i| visible(i)).collect();
        let mut its_runs = runs.get(&step.name).cloned().unwrap_or_default();
        // What names a part that's withheld from this reader is said without it.
        if !hidden.is_empty() {
            for run in &mut its_runs {
                if let Some(drift) = run["drift"].as_array() {
                    run["drift"] = json!(drift.iter().filter(|d| !hidden_labels.iter().any(|h| d["input"].as_str().is_some_and(|i| i.eq_ignore_ascii_case(h)))).cloned().collect::<Vec<_>>());
                }
                let names_hidden = run["reason"].as_str().is_some_and(|r| hidden_labels.iter().any(|h| r.contains(h.as_str())));
                if names_hidden {
                    run["reason"] = json!(match run["why"].as_str() {
                        Some("column_gone") => "A column it reads is gone.",
                        _ => "Something it reads wasn't read this sync, or was held.",
                    });
                }
            }
        }
        let latest = its_runs.first().cloned().unwrap_or(Value::Null);
        nodes.push(json!({
            "id": node,
            "kind": "step",
            "name": step.name,
            "inputs": shown,
            "inputs_withheld": !hidden.is_empty(),
            "materialize": if step.table { "table" } else { "view" },
            "checks": step.checks.iter().map(|c| c.label()).collect::<Vec<_>>(),
            // Its SQL names what it reads, so it's withheld with them.
            "sql": if hidden.is_empty() { Value::String(step.sql.clone()) } else { Value::Null },
            "state": latest["state"].as_str().unwrap_or("not_run"),
            "why": latest["why"],
            "reason": latest["reason"],
            "rows": latest["rows"],
            "millis": latest["millis"],
            "drift": latest["drift"],
            "check_results": latest["checks"],
            "last_good": last_good.get(&step.name),
            "runs": its_runs,
        }));
    }
    for ty in &types {
        let node = id("type", ty);
        if !visible(&node) {
            continue;
        }
        let own = inputs.get(&node).cloned().unwrap_or_default();
        let held_by: Vec<String> = own.iter().filter_map(|i| i.strip_prefix("step:")).filter(|s| state_of(s).as_deref() == Some("held")).map(str::to_string).collect();
        // A held type keeps the rows it had: those from the last sync that loaded it.
        let rows: Option<i64> = engine
            .client
            .query_opt("SELECT (stats->'types'->$1->>'seen')::bigint FROM sepia.syncs WHERE stats->'types' ? $1 ORDER BY id DESC LIMIT 1", &[ty])
            .ok()
            .flatten()
            .and_then(|r| r.get(0));
        let since = held_by.iter().filter_map(|s| last_good.get(s)).min().cloned();
        nodes.push(json!({
            "id": node,
            "kind": "type",
            "name": ty,
            "inputs": own.iter().filter(|i| visible(i)).collect::<Vec<_>>(),
            "inputs_withheld": own.iter().any(|i| !visible(i)),
            "rows": rows.filter(|_| counted),
            "held": !held_by.is_empty(),
            "held_by": held_by,
            "last_good": since,
        }));
    }
    json!({
        "sync": sync_id,
        "synced_at": synced_at,
        "nodes": nodes,
        "withheld": withheld,
        "problems": problems,
    })
}

#[cfg(test)]
mod tests {
    use super::tables_in_query;

    #[test]
    fn a_query_reads_tables_and_steps() {
        assert_eq!(tables_in_query("SELECT * FROM transforms.orders o JOIN public.x USING (a) LEFT JOIN (SELECT 1 FROM y.z) q"), ["transforms.orders", "public.x", "y.z"]);
    }
}
