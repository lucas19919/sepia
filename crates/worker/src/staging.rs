//! Runs a model's staged transforms in the sync's DuckDB, before the bindings read them.
//!
//! Each step of `transforms.yaml` is made, in the order its inputs give, in the `transforms` catalog, from the synced
//! tables and the steps before it. Before it runs, its parsed SQL is checked: it may read only its inputs, through no
//! table function, and call no function that reads files or other systems. DuckDB is already shut off from files and
//! the network by then (`transform::attach`), so this is the second of two locks.
//!
//! A step is held when something it reads wasn't read or was held, when a column it reads has gone, when its SQL fails
//! as it runs, or when one of its checks fails. A held step is dropped, so nothing reads it, and the bindings that read
//! it aren't read this sync: their types keep their last good rows, as a join with a source that wasn't read does. What
//! each step did is kept in `sepia.transform_runs`, in counts and column names, never a row's values.

use crate::Problem;
use crate::source::Table;
use crate::transform::quote_ident;
use duckdb::Connection;
use postgres::Client;
use sepia_ontology::model::Binding;
use sepia_schema::transforms::{CATALOG, CheckKind, Input, Step, Transforms, is_unsafe_function};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Instant;

/// What one step did on this sync.
#[derive(Debug, Clone)]
pub struct StepRun {
    pub step: String,
    /// `done`, `drift` or `held`.
    pub state: &'static str,
    /// What held it: `check`, `column_gone`, `failed` or `upstream`.
    pub why: Option<&'static str>,
    /// What held it, in a sentence of names and counts.
    pub reason: Option<String>,
    pub rows: Option<i64>,
    pub millis: Option<i64>,
    /// Each input's columns and their types, as `[{ "input", "columns": [[name, type], ...] }]`.
    pub inputs: Value,
    pub checks: Value,
    pub drift: Value,
}

impl StepRun {
    pub fn to_json(&self) -> Value {
        json!({ "step": self.step, "state": self.state, "why": self.why, "reason": self.reason, "rows": self.rows, "millis": self.millis, "checks": self.checks, "drift": self.drift })
    }
}

/// What the steps did: each one's run, in the order they ran, and the names of those held.
#[derive(Debug, Clone, Default)]
pub struct Ran {
    pub runs: Vec<StepRun>,
    pub held: BTreeSet<String>,
}

impl Ran {
    /// What goes in `skipped` so the bindings that read a held step aren't read: `transforms.<step>` for each. A
    /// record's ID never starts with a name holding a dot, so these never match one.
    pub fn markers(&self) -> Vec<String> {
        self.held.iter().map(|s| marker(s)).collect()
    }

    /// For the sync's numbers: each step's state, rows and time.
    pub fn summary(&self) -> Value {
        Value::Array(self.runs.iter().map(StepRun::to_json).collect())
    }
}

fn marker(step: &str) -> String {
    format!("{CATALOG}.{}", step.to_ascii_lowercase())
}

/// Whether a binding reads a step `skipped` marks as held: its query names `transforms.<step>`.
pub fn reads_held(binding: &Binding, skipped: &HashSet<String>) -> bool {
    let Some(query) = &binding.query else { return false };
    let prefix = format!("{CATALOG}.");
    let held: Vec<&str> = skipped.iter().filter_map(|s| s.strip_prefix(&prefix)).collect();
    if held.is_empty() {
        return false;
    }
    let read = steps_read(query);
    held.iter().any(|h| read.contains(*h))
}

/// The steps a binding's query reads, as `transforms.<step>`, in lower case.
pub fn steps_read(query: &str) -> BTreeSet<String> {
    let text = query.replace('"', "").to_ascii_lowercase();
    let prefix = format!("{CATALOG}.");
    let mut out = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(at) = text[from..].find(&prefix) {
        let start = from + at;
        let before_ok = start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_' || bytes[start - 1] == b'.');
        let name_start = start + prefix.len();
        let mut end = name_start;
        while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }
        if before_ok && end > name_start {
            out.insert(text[name_start..end].to_string());
        }
        from = end.max(start + 1);
    }
    out
}

/// The columns each step's inputs had when it last ran, to tell what's changed since.
pub fn last_inputs(client: &mut Client) -> HashMap<String, Value> {
    client
        .query(
            "SELECT DISTINCT ON (step) step, inputs FROM sepia.transform_runs WHERE jsonb_array_length(inputs) > 0 ORDER BY step, id DESC",
            &[],
        )
        .map(|rows| rows.iter().map(|r| (r.get::<_, String>(0), r.get::<_, Value>(1))).collect())
        .unwrap_or_default()
}

/// Keeps what each step did, and gives the rows' IDs, so the sync that loads after can be written on them.
pub fn keep(client: &mut Client, ran: &Ran) -> Vec<i64> {
    let mut ids = Vec::new();
    for r in &ran.runs {
        let kept = client.query_one(
            "INSERT INTO sepia.transform_runs (step, state, why, reason, rows, millis, inputs, checks, drift) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
            &[&r.step, &r.state, &r.why, &r.reason, &r.rows, &r.millis, &r.inputs, &r.checks, &r.drift],
        );
        match kept {
            Ok(row) => ids.push(row.get(0)),
            Err(e) => eprintln!("A step's run couldn't be kept: {e}"),
        }
    }
    ids
}

/// Writes the sync that loaded after them on the steps' runs.
pub fn loaded_by(client: &mut Client, ids: &[i64], sync: i64) {
    if let Err(e) = client.execute("UPDATE sepia.transform_runs SET sync_id = $1 WHERE id = ANY($2)", &[&sync, &ids]) {
        eprintln!("The steps' runs couldn't be tied to sync {sync}: {e}");
    }
}

fn refused(code: &str, step: &str, message: String, fix: &str) -> Problem {
    Problem::new(code, &format!("transforms.{step}.sql"), message, fix)
}

/// What a step's parsed SQL names.
#[derive(Default, Debug)]
struct Named {
    tables: Vec<(String, String, String)>,
    functions: Vec<String>,
    table_functions: Vec<String>,
    columns: BTreeSet<String>,
    ctes: BTreeSet<String>,
    statements: usize,
}

fn walk(value: &Value, named: &mut Named) {
    match value {
        Value::Object(map) => {
            let kind = map.get("type").and_then(Value::as_str).unwrap_or_default();
            let class = map.get("class").and_then(Value::as_str).unwrap_or_default();
            let text = |key: &str| map.get(key).and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
            if kind == "BASE_TABLE" {
                named.tables.push((text("catalog_name"), text("schema_name"), text("table_name")));
            }
            if kind == "TABLE_FUNCTION" {
                let name = map.get("function").and_then(|f| f.get("function_name")).and_then(Value::as_str).unwrap_or("a table function");
                named.table_functions.push(name.to_string());
            }
            if class == "FUNCTION" || kind == "FUNCTION" {
                named.functions.push(text("function_name"));
            }
            if class == "COLUMN_REF" {
                if let Some(last) = map.get("column_names").and_then(Value::as_array).and_then(|c| c.last()).and_then(Value::as_str) {
                    named.columns.insert(last.to_ascii_lowercase());
                }
            }
            if let Some(ctes) = map.get("cte_map").and_then(|c| c.get("map")).and_then(Value::as_array) {
                for cte in ctes {
                    if let Some(key) = cte.get("key").and_then(Value::as_str) {
                        named.ctes.insert(key.to_ascii_lowercase());
                    }
                }
            }
            for v in map.values() {
                walk(v, named);
            }
        }
        Value::Array(list) => list.iter().for_each(|v| walk(v, named)),
        _ => {}
    }
}

/// Parses a step's SQL with DuckDB's own parser, and checks what it names. It may read only its inputs and the
/// queries it names itself (`WITH`), through no table function, and call no function that reads from outside.
fn checked(db: &Connection, step: &Step) -> Result<Named, Problem> {
    let fix = "A step is one SELECT that reads its `inputs`, named as they're listed, and calls no function that reads files or other systems.";
    let parsed: String = db
        .query_row("SELECT json_serialize_sql(?::VARCHAR)", [&step.sql], |r| r.get(0))
        .map_err(|e| refused("unsafe_sql", &step.name, format!("`{}`'s SQL couldn't be checked: {e}", step.name), fix))?;
    let tree: Value = serde_json::from_str(&parsed).map_err(|e| refused("unsafe_sql", &step.name, format!("`{}`'s SQL couldn't be checked: {e}", step.name), fix))?;
    if tree["error"] == true {
        let said = tree["error_message"].as_str().unwrap_or("it isn't a SELECT");
        return Err(refused("bad_sql", &step.name, format!("`{}`'s SQL isn't one SELECT DuckDB can read: {said}", step.name), "Fix the SQL. A step is one SELECT over its inputs."));
    }
    let mut named = Named { statements: tree["statements"].as_array().map_or(0, Vec::len), ..Named::default() };
    walk(&tree["statements"], &mut named);
    if named.statements != 1 {
        return Err(refused("unsafe_sql", &step.name, format!("`{}`'s SQL holds {} statements, and a step is one SELECT.", step.name, named.statements), fix));
    }
    if let Some(f) = named.table_functions.first() {
        return Err(refused("unsafe_sql", &step.name, format!("`{}` reads through `{f}`, and a step reads only its inputs.", step.name), fix));
    }
    if let Some(f) = named.functions.iter().find(|f| is_unsafe_function(f)) {
        return Err(refused("unsafe_sql", &step.name, format!("`{}` calls `{f}`, which reads from outside its inputs.", step.name), fix));
    }
    for (catalog, schema, table) in &named.tables {
        let allowed = step.inputs.iter().any(|input| match input {
            Input::Table { source, table: written } => {
                let (want_schema, want_table) = written.rsplit_once('.').map(|(s, t)| (s.to_ascii_lowercase(), t.to_ascii_lowercase())).unwrap_or((String::new(), written.to_ascii_lowercase()));
                catalog.eq_ignore_ascii_case(source) && *schema == want_schema && *table == want_table
            }
            Input::Step(name) => {
                *table == name.to_ascii_lowercase()
                    && ((catalog.is_empty() && (schema.is_empty() || schema == CATALOG)) || (catalog == CATALOG && (schema.is_empty() || schema == "main")))
            }
        }) || (catalog.is_empty() && schema.is_empty() && named.ctes.contains(table));
        if !allowed {
            let written = [catalog.as_str(), schema.as_str(), table.as_str()].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(".");
            return Err(refused(
                "unknown_input",
                &step.name,
                format!("`{}` reads `{written}`, which isn't one of its inputs.", step.name),
                "Add it to the step's `inputs`, written `source.schema.table` for a synced table or by name for an earlier step, and read it by that name.",
            ));
        }
    }
    Ok(named)
}

/// Where an input is, in DuckDB.
fn relation(input: &Input) -> String {
    match input {
        Input::Table { source, table } => std::iter::once(source.as_str()).chain(table.split('.')).map(quote_ident).collect::<Vec<_>>().join("."),
        Input::Step(name) => format!("{}.main.{}", quote_ident(CATALOG), quote_ident(name)),
    }
}

fn columns_of(db: &Connection, relation: &str) -> Result<Vec<(String, String)>, duckdb::Error> {
    let mut statement = db.prepare(&format!("DESCRIBE SELECT * FROM {relation}"))?;
    let rows = statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    rows.collect()
}

/// Whether a table that was read is this input.
fn is_read(input: &Input, tables: &[Table]) -> bool {
    match input {
        Input::Table { source, table } => tables.iter().any(|t| t.source.eq_ignore_ascii_case(source) && format!("{}.{}", t.schema, t.name).eq_ignore_ascii_case(table)),
        Input::Step(_) => true,
    }
}

/// Runs every step in order, in `db`, which `transform::attach` set up with the `transforms` catalog. A step that
/// reads what it may not, or isn't SQL DuckDB can read, stops the sync, as a model that doesn't compile does. Anything
/// else holds the step and those after it, and the rest still run.
pub fn run(db: &Connection, transforms: &Transforms, tables: &[Table], last: &HashMap<String, Value>) -> Result<Ran, Vec<Problem>> {
    let mut ran = Ran::default();
    let mut problems = Vec::new();
    let internal = |e: duckdb::Error| vec![Problem::new("worker_failed", "transforms", format!("The worker failed: {e}"), "This is a bug in the worker. Report it.")];
    for step in &transforms.steps {
        let named = match checked(db, step) {
            Ok(named) => named,
            Err(p) => {
                problems.push(p);
                continue;
            }
        };
        let started = Instant::now();
        let mut run = StepRun { step: step.name.clone(), state: "held", why: None, reason: None, rows: None, millis: None, inputs: json!([]), checks: json!([]), drift: json!([]) };
        let hold = |run: &mut StepRun, why: &'static str, reason: String| {
            run.state = "held";
            run.why = Some(why);
            run.reason = Some(reason);
        };
        // Something it reads wasn't read, or was held.
        let missing = step.inputs.iter().find(|i| match i {
            Input::Step(name) => ran.held.contains(name),
            Input::Table { .. } => !is_read(i, tables),
        });
        if let Some(input) = missing {
            let reason = match input {
                Input::Step(name) => format!("`{name}`, which it reads, was held."),
                other => format!("`{}`, which it reads, wasn't read this sync.", other.label()),
            };
            hold(&mut run, "upstream", reason);
            ran.held.insert(step.name.clone());
            ran.runs.push(run);
            continue;
        }
        // What it reads now, against what it read last time.
        let mut inputs = Vec::new();
        let mut drift = Vec::new();
        let mut gone_and_read = Vec::new();
        let before = last.get(&step.name).and_then(Value::as_array).cloned().unwrap_or_default();
        for input in &step.inputs {
            let now = columns_of(db, &relation(input)).map_err(internal)?;
            let label = input.label();
            inputs.push(json!({ "input": label, "columns": now.iter().map(|(c, t)| json!([c, t])).collect::<Vec<_>>() }));
            let Some(was) = before.iter().find(|b| b["input"].as_str().is_some_and(|i| i.eq_ignore_ascii_case(&label))) else { continue };
            let was: Vec<(String, String)> = was["columns"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| Some((c[0].as_str()?.to_string(), c[1].as_str()?.to_string())))
                .collect();
            let find = |list: &[(String, String)], name: &str| list.iter().find(|(c, _)| c.eq_ignore_ascii_case(name)).map(|(_, t)| t.clone());
            for (column, ty) in &was {
                let read = named.columns.contains(&column.to_ascii_lowercase());
                match find(&now, column) {
                    None => {
                        drift.push(json!({ "input": label, "column": column, "change": "gone", "read": read }));
                        if read {
                            gone_and_read.push(format!("{label}.{column}"));
                        }
                    }
                    Some(now_ty) if now_ty != *ty => drift.push(json!({ "input": label, "column": column, "change": "retyped", "was": ty, "now": now_ty, "read": read })),
                    Some(_) => {}
                }
            }
            for (column, ty) in &now {
                if find(&was, column).is_none() {
                    drift.push(json!({ "input": label, "column": column, "change": "added", "now": ty, "read": false }));
                }
            }
        }
        run.inputs = Value::Array(inputs);
        run.drift = Value::Array(drift.clone());
        if !gone_and_read.is_empty() {
            let reason = format!("{} {} gone, and it reads {}.", gone_and_read.join(", "), if gone_and_read.len() == 1 { "is" } else { "are" }, if gone_and_read.len() == 1 { "it" } else { "them" });
            hold(&mut run, "column_gone", reason);
            run.millis = Some(started.elapsed().as_millis() as i64);
            ran.held.insert(step.name.clone());
            ran.runs.push(run);
            continue;
        }
        let made = format!("{}.main.{}", quote_ident(CATALOG), quote_ident(&step.name));
        let drop = format!("DROP {} IF EXISTS {made};", if step.table { "TABLE" } else { "VIEW" });
        let create = format!("USE {}; CREATE OR REPLACE {} {made} AS {}\n;", quote_ident(CATALOG), if step.table { "TABLE" } else { "VIEW" }, step.sql);
        let rows = db.execute_batch(&create).and_then(|_| db.query_row(&format!("SELECT count(*) FROM {made}"), [], |r| r.get::<_, i64>(0)));
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => {
                // What DuckDB says can quote a value, so it's kept out of what's kept, and only the worker's own output has it.
                eprintln!("The step `{}` failed as it ran: {e}", step.name);
                let _ = db.execute_batch(&drop);
                hold(&mut run, "failed", "Its SQL failed as it ran, so it was held. Run `sepia-worker sync` on the model to see what DuckDB said.".to_string());
                run.millis = Some(started.elapsed().as_millis() as i64);
                ran.held.insert(step.name.clone());
                ran.runs.push(run);
                continue;
            }
        };
        run.rows = Some(rows);
        // Its checks, in counts: how many rows are empty, or how many repeat another.
        let mut checks = Vec::new();
        let mut failed = Vec::new();
        for check in &step.checks {
            let columns: Vec<String> = check.columns.iter().map(|c| quote_ident(c)).collect();
            let sql = match check.kind {
                CheckKind::NotNull => format!("SELECT count(*) FROM {made} WHERE {}", columns.iter().map(|c| format!("{c} IS NULL")).collect::<Vec<_>>().join(" OR ")),
                CheckKind::Unique => format!("SELECT COALESCE(sum(n - 1), 0)::BIGINT FROM (SELECT count(*) AS n FROM {made} GROUP BY {} HAVING count(*) > 1)", columns.join(", ")),
            };
            let label = check.label();
            match db.query_row(&sql, [], |r| r.get::<_, i64>(0)) {
                Ok(0) => checks.push(json!({ "check": label, "ok": true })),
                Ok(n) => {
                    let said = match check.kind {
                        CheckKind::NotNull => format!("{label} failed ({n} empty)"),
                        CheckKind::Unique => format!("{label} failed ({n} {})", if n == 1 { "repeat" } else { "repeats" }),
                    };
                    checks.push(json!({ "check": label, "ok": false, "found": n }));
                    failed.push(said);
                }
                Err(_) => {
                    checks.push(json!({ "check": label, "ok": false, "missing": true }));
                    failed.push(format!("{label} names a column the step doesn't give"));
                }
            }
        }
        run.checks = Value::Array(checks);
        run.millis = Some(started.elapsed().as_millis() as i64);
        if !failed.is_empty() {
            let _ = db.execute_batch(&drop);
            hold(&mut run, "check", format!("{}.", failed.join("; ")));
            ran.held.insert(step.name.clone());
            ran.runs.push(run);
            continue;
        }
        run.state = if drift.is_empty() { "done" } else { "drift" };
        ran.runs.push(run);
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    // A step held for any reason holds those after it, which were held above as they came, since they run in order.
    Ok(ran)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sepia_schema::transforms::parse;

    fn db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "ATTACH ':memory:' AS erp; CREATE SCHEMA erp.public;
             CREATE TABLE erp.public.auf_k AS SELECT * FROM (VALUES (1, 10, 'a'), (2, 10, 'b'), (3, 11, NULL)) v(belnr, kdnr, st);
             CREATE TABLE erp.public.auf_p AS SELECT * FROM (VALUES (1, 2, 100), (1, 1, 50), (2, 3, 10)) v(belnr, mng, pr_ct);
             ATTACH ':memory:' AS transforms;",
        )
        .unwrap();
        db
    }

    fn table(schema: &str, name: &str) -> Table {
        Table { source: "erp".into(), schema: schema.into(), name: name.into(), file: Default::default(), rows: 0, changes_only: false, high_water: None, expired: false }
    }

    fn tables() -> Vec<Table> {
        vec![table("public", "auf_k"), table("public", "auf_p")]
    }

    const TWO_STEPS: &str = "transforms:
  - name: orders
    inputs: [erp.public.auf_k, order_values]
    materialize: view
    sql: SELECT k.belnr, k.kdnr, v.value_ct FROM erp.public.auf_k k LEFT JOIN order_values v USING (belnr)
    checks: [{ unique: belnr }, { not_null: kdnr }]
  - name: order_values
    inputs: [erp.public.auf_p]
    sql: SELECT belnr, sum(mng * pr_ct) AS value_ct FROM erp.public.auf_p GROUP BY belnr
";

    #[test]
    fn steps_run_in_order_and_a_binding_reads_a_view_from_another_catalog() {
        let db = super::tests::db();
        let t = parse(TWO_STEPS, &["erp".to_string()]).unwrap();
        let ran = run(&db, &t, &tables(), &HashMap::new()).unwrap();
        assert!(ran.held.is_empty(), "{ran:?}");
        assert_eq!(ran.runs.iter().map(|r| (r.step.as_str(), r.state, r.rows)).collect::<Vec<_>>(), [("order_values", "done", Some(2)), ("orders", "done", Some(3))]);
        // A binding's query runs in its source's catalog, and reads the steps by their catalog.
        db.execute_batch("USE erp").unwrap();
        let total: i64 = db.query_row("SELECT sum(value_ct)::BIGINT FROM transforms.orders", [], |r| r.get(0)).unwrap();
        assert_eq!(total, 280);
        let view: i64 = db.query_row("SELECT count(*) FROM transforms.order_values", [], |r| r.get(0)).unwrap();
        assert_eq!(view, 2);
    }

    #[test]
    fn a_failed_check_holds_its_step_and_every_step_after_it() {
        let db = super::tests::db();
        let t = parse(
            "transforms:
  - { name: customers, inputs: [erp.public.auf_k], sql: 'SELECT kdnr, st FROM erp.public.auf_k', checks: [{ unique: kdnr }] }
  - { name: named, inputs: [customers], sql: SELECT * FROM customers }
  - { name: lines, inputs: [erp.public.auf_p], sql: SELECT * FROM erp.public.auf_p, checks: [{ not_null: [belnr, mng] }] }
",
            &["erp".to_string()],
        )
        .unwrap();
        let ran = run(&db, &t, &tables(), &HashMap::new()).unwrap();
        let by = |s: &str| ran.runs.iter().find(|r| r.step == s).unwrap().clone();
        assert_eq!((by("customers").state, by("customers").why), ("held", Some("check")));
        assert_eq!(by("customers").reason.as_deref(), Some("unique: kdnr failed (1 repeat)."));
        assert_eq!((by("named").state, by("named").why), ("held", Some("upstream")));
        assert_eq!(by("lines").state, "done");
        assert_eq!(ran.markers(), ["transforms.customers", "transforms.named"]);
        // Held steps are dropped, so nothing reads what failed.
        assert!(db.query_row("SELECT count(*) FROM transforms.customers", [], |r| r.get::<_, i64>(0)).is_err());
    }

    #[test]
    fn a_gone_column_it_reads_holds_it_and_any_other_change_is_drift() {
        let t = parse(TWO_STEPS, &["erp".to_string()]).unwrap();
        let first = run(&db(), &t, &tables(), &HashMap::new()).unwrap();
        let last: HashMap<String, Value> = first.runs.iter().map(|r| (r.step.clone(), r.inputs.clone())).collect();
        // A column nothing reads goes, and one is added: drift, and it still runs.
        let db = super::tests::db();
        db.execute_batch("ALTER TABLE erp.public.auf_k DROP COLUMN st; ALTER TABLE erp.public.auf_k ADD COLUMN fax VARCHAR;").unwrap();
        let ran = run(&db, &t, &tables(), &last).unwrap();
        let orders = ran.runs.iter().find(|r| r.step == "orders").unwrap();
        assert_eq!(orders.state, "drift", "{orders:?}");
        let changes: Vec<(String, String, bool)> = orders.drift.as_array().unwrap().iter().map(|d| (d["column"].as_str().unwrap().to_string(), d["change"].as_str().unwrap().to_string(), d["read"] == true)).collect();
        assert_eq!(changes, [("st".to_string(), "gone".to_string(), false), ("fax".to_string(), "added".to_string(), false)]);
        // A column it reads goes: held, saying which.
        let db2 = super::tests::db();
        db2.execute_batch("ALTER TABLE erp.public.auf_k DROP COLUMN kdnr;").unwrap();
        let ran = run(&db2, &t, &tables(), &last).unwrap();
        let orders = ran.runs.iter().find(|r| r.step == "orders").unwrap();
        assert_eq!((orders.state, orders.why), ("held", Some("column_gone")));
        assert_eq!(orders.reason.as_deref(), Some("erp.public.auf_k.kdnr is gone, and it reads it."));
        // Nothing a step keeps holds a row's values: only names, types and counts.
        let kept = serde_json::to_string(&ran.summary()).unwrap() + &serde_json::to_string(&orders.inputs).unwrap();
        for value in ["'a'", "\"a\"", "\"b\""] {
            assert!(!kept.contains(value), "{kept}");
        }
    }

    #[test]
    fn a_step_reading_what_it_may_not_is_refused_before_it_runs() {
        for (sql, code) in [
            ("SELECT * FROM erp.public.auf_p", "unknown_input"),
            ("SELECT * FROM 'orders.csv'", "unknown_input"),
            ("SELECT * FROM range(3)", "unsafe_sql"),
            ("SELECT * FROM read_text('x')", "unsafe_sql"),
            ("SELECT * FROM erp.public.auf_k WHERE getenv('HOME') IS NULL", "unsafe_sql"),
            ("SELECT * FROM erp.public.auf_k k JOIN transforms.main.other o USING (belnr)", "unknown_input"),
        ] {
            let step = Step { name: "s".into(), inputs: vec![Input::Table { source: "erp".into(), table: "public.auf_k".into() }], sql: sql.into(), table: true, checks: vec![], release: None };
            let problems = run(&db(), &Transforms { steps: vec![step] }, &tables(), &HashMap::new()).unwrap_err();
            assert_eq!(problems[0].code, code, "{sql}: {problems:?}");
        }
        // Its own WITH queries are its to read.
        let step = Step { name: "s".into(), inputs: vec![Input::Table { source: "erp".into(), table: "public.auf_k".into() }], sql: "WITH w AS (SELECT * FROM erp.public.auf_k) SELECT * FROM w".into(), table: true, checks: vec![], release: None };
        assert!(run(&db(), &Transforms { steps: vec![step] }, &tables(), &HashMap::new()).is_ok());
    }

    #[test]
    fn a_binding_reading_a_held_step_is_found_by_its_query() {
        assert_eq!(steps_read("SELECT * FROM transforms.orders o JOIN \"transforms\".\"Lines\" l ON true JOIN x.transforms.no USING (a)").into_iter().collect::<Vec<_>>(), ["lines", "orders"]);
    }
}
