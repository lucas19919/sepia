//! Works out which source rows are one record, and what that record holds. Rows match when they hold
//! equal, non-null values for every property of a key, and that carries through a chain of matches. Only
//! exact values match, and if a group then holds two different values for one key, the keys disagree, so
//! the whole group goes to quarantine. A person decides, because guessing here would mix up two customers.

use crate::transform::{Stage, condition_is_bound, exec_count, quote_ident, quote_text, stage_table};
use duckdb::{Connection, params};
use sepia_ontology::model::Ontology;
use sepia_ontology::sql;
use std::collections::{BTreeSet, HashMap};

/// What the store already holds: each source record's object, and when that object first appeared.
#[derive(Default)]
pub struct Known {
    pub rows: HashMap<String, Vec<(String, String, i64)>>,
    /// For links matched on a property, the store's values of that property, by type and property, for records from a
    /// source this sync doesn't read: each record's ID and the value as text.
    pub held: HashMap<(String, String), Vec<(String, String)>>,
    /// For each type, the source rows of records kept apart from another after a merge was undone. They aren't matched
    /// on identity, so they stay with the record they're on.
    pub apart: HashMap<String, Vec<String>>,
}

/// Copies what the store knows into DuckDB. Past merges come from here, so they stay merged, and a record
/// keeps its ID from one sync to the next.
pub fn load_known(db: &Connection, stages: &[Stage], known: &Known) -> Result<(), duckdb::Error> {
    for stage in stages.iter().filter(|s| s.merging) {
        let name = format!("known_{}", stage.ty);
        let apart = format!("apart_{}", stage.ty);
        db.execute_batch(&format!(
            "CREATE OR REPLACE TABLE stage.main.{} (source_id VARCHAR, object_id VARCHAR, first_sync BIGINT);
             CREATE OR REPLACE TABLE stage.main.{} (source_id VARCHAR);",
            quote_ident(&name),
            quote_ident(&apart)
        ))?;
        if let Some(rows) = known.apart.get(&stage.ty).filter(|r| !r.is_empty()) {
            db.execute_batch("USE stage;")?;
            let mut appender = db.appender(&apart)?;
            for source_id in rows {
                appender.append_row(params![source_id])?;
            }
            appender.flush()?;
        }
        let Some(rows) = known.rows.get(&stage.ty) else { continue };
        db.execute_batch("USE stage;")?;
        let mut appender = db.appender(&name)?;
        for (source_id, object_id, first_sync) in rows {
            appender.append_row(params![source_id, object_id, first_sync])?;
        }
        appender.flush()?;
    }
    Ok(())
}

/// The order that decides which row wins a property: its priority, then the binding listed first, then
/// the row's key, so the answer is the same on every sync.
fn order_by(priority: &str) -> String {
    format!("{priority}, g._binding, g._id")
}

fn case_binding(values: impl Iterator<Item = (usize, String)>) -> String {
    let arms: String = values.map(|(i, v)| format!(" WHEN {i} THEN {v}")).collect();
    format!("CASE g._binding{arms} END")
}

/// Groups rows that match, into `ids_<Type>`, and sends any group whose keys disagree to quarantine.
/// Returns how many rows went.
pub fn group(db: &Connection, ont: &Ontology, stage: &Stage) -> Result<u64, duckdb::Error> {
    let ty = &stage.ty;
    let (good, bad, known) = (stage_table("good", ty), stage_table("bad", ty), stage_table("known", ty));
    let (keys, labels, apart) = (stage_table("keys", ty), stage_table("labels", ty), stage_table("apart", ty));
    // A key only counts when a binding read this sync fills it, so its column is there.
    let has = |p: &String| stage.reads(p);
    let mut parts = vec![format!("SELECT g._id, '' AS key_name, k.object_id AS k FROM {good} g JOIN {known} k ON k.source_id = g._id")];
    for key in &ont.object_types[ty].identity {
        // A key no binding fills can't match anything. The compiler warns about it.
        if !key.iter().all(has) {
            continue;
        }
        let all_there = key.iter().map(|p| format!("{} IS NOT NULL", quote_ident(&format!("v__{p}")))).collect::<Vec<_>>().join(" AND ");
        let values = key.iter().map(|p| format!("CAST({} AS VARCHAR)", quote_ident(&format!("v__{p}")))).collect::<Vec<_>>().join(", ");
        // A row of a record kept apart from another after a merge was undone isn't matched on identity, so the two stay
        // apart. It stays with its record through what's known.
        parts.push(format!(
            "SELECT _id, {name} AS key_name, CAST(to_json([{values}]) AS VARCHAR) AS k FROM {good} WHERE {all_there} AND _id NOT IN (SELECT source_id FROM {apart})",
            name = quote_text(&key.join(", ")),
        ));
    }
    db.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {keys} AS SELECT DISTINCT * FROM ({parts});
         CREATE OR REPLACE TABLE {labels} AS SELECT DISTINCT _id, _id AS label FROM {good};",
        parts = parts.join(" UNION ALL "),
    ))?;
    // Every row takes the lowest label among those it shares a key with, until nothing changes. That
    // carries a match through a chain, in as many rounds as the chain is long.
    let wanted = stage_table("wanted", ty);
    loop {
        db.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {wanted} AS
             WITH lowest AS (
                 SELECT k.key_name, k.k, MIN(l.label) AS label FROM {keys} k JOIN {labels} l USING (_id) GROUP BY 1, 2
             )
             SELECT k._id, MIN(w.label) AS label FROM {keys} k JOIN lowest w USING (key_name, k) GROUP BY 1;"
        ))?;
        let changed = exec_count(db, &format!("UPDATE {labels} l SET label = w.label FROM {wanted} w WHERE w._id = l._id AND w.label < l.label"))?;
        if changed == 0 {
            break;
        }
    }
    // A group with two different values for one key can't be trusted as one record.
    let conflicts = stage_table("conflicts", ty);
    db.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {conflicts} AS
         SELECT l.label, min(k.key_name) AS key_name FROM {keys} k JOIN {labels} l USING (_id)
         WHERE k.key_name <> '' GROUP BY l.label, k.key_name HAVING count(DISTINCT k.k) > 1;"
    ))?;
    let moved = exec_count(
        db,
        &format!(
            "INSERT INTO {bad}
             SELECT g._id, [{prefix} || c.key_name || '], so it isn''t sure they''re the same. They are: ' || members.ids || '.'], g._row
             FROM {good} g JOIN {labels} l USING (_id)
             JOIN (SELECT label, min(key_name) AS key_name FROM {conflicts} GROUP BY 1) c USING (label)
             JOIN (SELECT label, string_agg(DISTINCT _id, ', ' ORDER BY _id) AS ids FROM {labels} GROUP BY 1) members USING (label)",
            prefix = quote_text(&format!("These rows look like one {ty}, but they hold different values for [")),
        ),
    )?;
    if moved > 0 {
        exec_count(db, &format!("DELETE FROM {good} WHERE _id IN (SELECT _id FROM {labels} WHERE label IN (SELECT label FROM {conflicts}))"))?;
        exec_count(db, &format!("DELETE FROM {labels} WHERE label IN (SELECT label FROM {conflicts})"))?;
    }
    // A group's record is the oldest it already has, or if it's new, its best row.
    let (ids, merges) = (stage_table("ids", ty), stage_table("merges", ty));
    let best_order = order_by(&case_binding(stage.priorities.iter().enumerate().map(|(i, p)| (i, p.to_string()))));
    db.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {ids} AS
         WITH members AS (
             SELECT l._id, l.label, k.object_id, k.first_sync FROM {labels} l LEFT JOIN {known} k ON k.source_id = l._id
         ), oldest AS (
             SELECT label, arg_min(object_id, struct_pack(s := first_sync, o := object_id)) AS object_id FROM members WHERE object_id IS NOT NULL GROUP BY 1
         ), best AS (
             SELECT l.label, first(g._id ORDER BY {best_order}) AS object_id FROM {good} g JOIN {labels} l USING (_id) GROUP BY 1
         )
         SELECT m._id, m.label, COALESCE(o.object_id, b.object_id) AS object_id
         FROM (SELECT DISTINCT _id, label FROM members) m LEFT JOIN oldest o USING (label) LEFT JOIN best b USING (label);
         CREATE OR REPLACE TABLE {merges} AS
         SELECT DISTINCT k.object_id AS from_id, i.object_id AS into_id
         FROM {ids} i JOIN {known} k ON k.source_id = i._id WHERE k.object_id <> i.object_id;"
    ))?;
    Ok(moved)
}

/// Builds each record from its rows, into `merged_<Type>`: each property takes the first non-null value in
/// priority order. Then checks what could only be checked on the whole record. Returns how many rows went
/// to quarantine.
pub fn merge(db: &Connection, ont: &Ontology, stage: &Stage, not_checked: &mut BTreeSet<String>) -> Result<u64, duckdb::Error> {
    let ty = &stage.ty;
    let t = &ont.object_types[ty];
    let (good, bad, ids, known, merged) = (stage_table("good", ty), stage_table("bad", ty), stage_table("ids", ty), stage_table("known", ty), stage_table("merged", ty));
    let mut select = vec!["i.object_id AS _id".to_string()];
    let best_order = order_by(&case_binding(stage.priorities.iter().enumerate().map(|(i, p)| (i, p.to_string()))));
    let source = case_binding(stage.sources.iter().enumerate().map(|(i, s)| (i, quote_text(s))));
    select.push(format!("first({source} ORDER BY {best_order}) AS _source"));
    let mut sources = Vec::new();
    let mut offered = Vec::new();
    for p in &stage.properties {
        let fills = &stage.fills[&p.name];
        if !stage.reads(&p.name) {
            // Only a binding that isn't read this sync fills it, so the record keeps what it had.
            select.push(format!("CAST(NULL AS {}) AS {}", crate::transform::duckdb_type(&p.ty), quote_ident(&format!("v__{}", p.name))));
            if p.ty == "money" {
                select.push(format!("CAST(NULL AS VARCHAR) AS {}", quote_ident(&format!("c__{}", p.name))));
            }
            let from = quote_ident(&format!("s__{}", p.name));
            select.push(format!("CAST(NULL AS VARCHAR) AS {from}"));
            sources.push(format!("{}, {from}", quote_text(&p.name)));
            select.push(format!("TRUE AS {}", quote_ident(&format!("k__{}", p.name))));
            continue;
        }
        let order = order_by(&case_binding(fills.iter().map(|(i, priority)| (*i, priority.to_string()))));
        let value = quote_ident(&format!("v__{}", p.name));
        let filled = format!("FILTER (WHERE g.{value} IS NOT NULL)");
        select.push(format!("first(g.{value} ORDER BY {order}) {filled} AS {value}"));
        if p.ty == "money" {
            let c = quote_ident(&format!("c__{}", p.name));
            select.push(format!("first(g.{c} ORDER BY {order}) {filled} AS {c}"));
        }
        let from = quote_ident(&format!("s__{}", p.name));
        // The source row a value came from: the row itself, or for a row joined from several sources, the one it names.
        let row = if stage.traced.contains(&p.name) { format!("COALESCE(g.{}, g._id)", quote_ident(&format!("p__{}", p.name))) } else { "g._id".to_string() };
        select.push(format!("first({row} ORDER BY {order}) {filled} AS {from}"));
        sources.push(format!("{}, {from}", quote_text(&p.name)));
        // What each of the record's source rows holds, when more than one holds a value, so it can show each and which won.
        let held = if p.ty == "money" { format!("json_object('amount', g.{value}, 'currency', g.{})", quote_ident(&format!("c__{}", p.name))) } else { format!("to_json(g.{value})") };
        let each = quote_ident(&format!("o__{}", p.name));
        select.push(format!("CASE WHEN count(g.{value}) > 1 THEN to_json(map_from_entries(list({{'k': {row}, 'v': {held}}}) {filled})) END AS {each}"));
        offered.push(format!("{}, {each}", quote_text(&p.name)));
        // When nothing present holds a value, and a source that could has gone, the record keeps its value
        // until another source really fills it.
        let list = fills.iter().map(|(i, _)| i.to_string()).collect::<Vec<_>>().join(", ");
        select.push(format!(
            "(NOT COALESCE(bool_or(g.{value} IS NOT NULL), FALSE) AND count(DISTINCT g._binding) FILTER (WHERE g._binding IN ({list})) < {}) AS {}",
            fills.len(),
            quote_ident(&format!("k__{}", p.name)),
        ));
    }
    db.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {merged} AS
         SELECT *, CAST(json_object({sources}) AS VARCHAR) AS _sources, CAST(json_object({offered}) AS VARCHAR) AS _offered FROM (
             SELECT {select} FROM {good} g JOIN {ids} i USING (_id) GROUP BY i.object_id
         );",
        select = select.join(",\n "),
        sources = if sources.is_empty() { "'none', NULL".to_string() } else { sources.join(", ") },
        offered = if offered.is_empty() { "'none', NULL".to_string() } else { offered.join(", ") },
    ))?;
    // What to check on the record, as (condition that it fails, reason).
    let mut checks: Vec<(String, String)> = Vec::new();
    for p in &stage.properties {
        if t.properties[&p.name].required {
            let (v, k) = (quote_ident(&format!("v__{}", p.name)), quote_ident(&format!("k__{}", p.name)));
            // A record that already exists keeps the value its absent source gave it.
            checks.push((
                format!("{v} IS NULL AND (NOT {k} OR _id NOT IN (SELECT object_id FROM {known}))"),
                format!("`{}` is required, but it's empty.", p.name),
            ));
        }
    }
    for link in stage.links.iter().filter(|l| l.forward && l.is_read(stage)) {
        if t.links[&link.declared_name].required {
            let column = quote_ident(&link.column);
            checks.push((
                format!("_id NOT IN (SELECT i.object_id FROM {good} g JOIN {ids} i USING (_id) WHERE g.{column} IS NOT NULL)"),
                format!("The required link `{}` has no matching record.", link.declared_name),
            ));
        }
    }
    for (name, rule) in &t.rules {
        let Some(must) = &rule.must else { continue };
        match sql::translate(ont, ty, must, &|c| quote_ident(&format!("v__{c}"))) {
            Ok(condition) if condition_is_bound(&condition, &|p| stage.fills.contains_key(p)) => {
                checks.push((format!("NOT COALESCE({condition}, TRUE)"), format!("It breaks `{name}`: {}", rule.meaning)));
            }
            Ok(_) => {
                not_checked.insert(format!("{ty}.{name}: it reads a property with no binding"));
            }
            Err(why) => {
                not_checked.insert(format!("{ty}.{name}: {why}"));
            }
        }
    }
    let mut moved = 0;
    for (fails, reason) in checks {
        let failing = format!("SELECT _id FROM {merged} WHERE {fails}");
        let n = exec_count(
            db,
            &format!(
                "INSERT INTO {bad} SELECT g._id, [{reason}], g._row FROM {good} g JOIN {ids} i USING (_id) WHERE i.object_id IN ({failing})",
                reason = quote_text(&reason),
            ),
        )?;
        if n > 0 {
            exec_count(db, &format!("DELETE FROM {good} WHERE _id IN (SELECT i._id FROM {ids} i WHERE i.object_id IN ({failing}))"))?;
            moved += n;
        }
    }
    Ok(moved)
}

/// A type that doesn't merge: each row is its record, so `merged_<Type>` is its good rows. A row joined from several
/// sources says which source row each value came from, as a merged record does.
pub fn as_is(db: &Connection, stage: &Stage) -> Result<(), duckdb::Error> {
    let sources = if stage.traced.is_empty() {
        "CAST(NULL AS VARCHAR)".to_string()
    } else {
        let pairs = stage.traced.iter().map(|p| format!("{}, {}", quote_text(p), quote_ident(&format!("p__{p}")))).collect::<Vec<_>>().join(", ");
        format!("CAST(json_object({pairs}) AS VARCHAR)")
    };
    db.execute_batch(&format!(
        "CREATE OR REPLACE VIEW {merged} AS SELECT *, {source} AS _source, {sources} AS _sources, CAST(NULL AS VARCHAR) AS _offered FROM {good};",
        merged = stage_table("merged", &stage.ty),
        good = stage_table("good", &stage.ty),
        source = quote_text(&stage.sources[0]),
    ))
}
