//! Turns source tables into checked rows, in embedded DuckDB. Each binding becomes a set of good rows
//! and a set of quarantined ones, with the reasons. Types that merge go on to `identity`. Nothing here
//! touches the store.

use crate::Problem;
use crate::identity;
use crate::source::Table;
use duckdb::Connection;
use indexmap::IndexMap;
use sepia_ontology::model::{Binding, Bindings, ObjectType, Ontology};
use sepia_ontology::sql;
use std::collections::{BTreeSet, HashSet};

/// One property a type's bindings fill, as columns of the staged table.
#[derive(Debug, Clone)]
pub struct Bound {
    pub name: String,
    pub ty: String,
}

/// One link a type's bindings fill. `forward` is false when it's bound by the inverse's name, so the row
/// is the target of the declared link rather than its source.
#[derive(Debug, Clone)]
pub struct BoundLink {
    pub column: String,
    pub declared_on: String,
    pub declared_name: String,
    pub target: String,
    pub forward: bool,
    pub one: bool,
    /// Which of the type's bindings fill this link.
    pub bindings: Vec<usize>,
    /// The target's property the link is matched on, if it's matched by value rather than by the target's key. Its
    /// values wait in `m__<link>`, and `l__<link>` gets the matching row's key.
    pub on: Option<String>,
}

impl BoundLink {
    /// Whether a binding that's read this sync fills it, so its column is there.
    pub fn is_read(&self, stage: &Stage) -> bool {
        self.bindings.iter().any(|i| stage.live[*i])
    }
}

#[derive(Debug, Clone)]
pub struct Stage {
    pub ty: String,
    /// The source of each of the type's bindings, in the order they're listed.
    pub sources: Vec<String>,
    /// Whether each binding is read this sync. One from a source that's skipped or not due has no rows, and what it
    /// filled keeps its last values.
    pub live: Vec<bool>,
    pub priorities: Vec<i64>,
    pub properties: Vec<Bound>,
    pub links: Vec<BoundLink>,
    /// For each property, which bindings fill it, and with what priority.
    pub fills: IndexMap<String, Vec<(usize, i64)>>,
    /// Whether rows can become one record. Without `identity` or a second binding, a row is its record.
    pub merging: bool,
    /// The properties a binding over several sources fills. Each of its rows holds, in `p__<property>`, the source row
    /// the value came from, as `billing:cus_1`, so the record can say so.
    pub traced: Vec<String>,
    /// Whether this sync read only rows that changed, so a record that isn't here hasn't gone anywhere.
    pub partial: bool,
}

impl Stage {
    /// Whether a binding read this sync fills the property, so its column is there.
    pub fn reads(&self, property: &str) -> bool {
        self.fills.get(property).is_some_and(|fills| fills.iter().any(|(i, _)| self.live[*i]))
    }
}

#[derive(Debug, Default)]
pub struct Staged {
    pub stages: Vec<Stage>,
    pub links_dropped: u64,
    /// Rows whose link, matched on a property, found two or more different records, so it stayed empty.
    pub links_ambiguous: u64,
    pub invariants_not_checked: BTreeSet<String>,
}

/// The target properties that links are matched on, where the target has a binding that isn't read this sync, or no
/// binding at all, because Sepia owns it, such as an app's client that a billing system's customer links to by its
/// address. Their values come from the store, so a link can still find a record its source didn't give this time, or
/// that no source gives.
pub fn held_needs(ont: &Ontology, bindings: &Bindings, skipped: &HashSet<String>) -> Vec<(String, String)> {
    let mut needs: Vec<(String, String)> = Vec::new();
    for binding in &bindings.bindings {
        for (name, link) in &binding.links {
            let Some(on) = &link.on else { continue };
            // A link matched `on` is a `one` link bound by its own name, so its target is the declared one.
            let Some(target) = ont.object_types.get(&binding.object_type).and_then(|t| t.links.get(name)).map(|l| l.to.clone()) else { continue };
            let held = bindings.bindings.iter().any(|b| b.object_type == target && unread(b, skipped)) || owned(bindings, &target);
            if held && !needs.contains(&(target.clone(), on.clone())) {
                needs.push((target, on.clone()));
            }
        }
    }
    needs
}

/// Whether no binding fills a type, so Sepia owns its records.
pub fn owned(bindings: &Bindings, ty: &str) -> bool {
    !bindings.bindings.iter().any(|b| b.object_type == ty)
}

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn quote_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

pub fn stage_table(prefix: &str, ty: &str) -> String {
    format!("stage.main.{}", quote_ident(&format!("{prefix}_{ty}")))
}

pub fn duckdb_type(ty: &str) -> &'static str {
    match ty {
        "integer" => "BIGINT",
        "decimal" => "DECIMAL(38,10)",
        "money" => "DECIMAL(38,4)",
        "boolean" => "BOOLEAN",
        "date" => "DATE",
        "timestamp" => "TIMESTAMP",
        _ => "VARCHAR",
    }
}

fn error(code: &str, path: &str, message: impl Into<String>, fix: impl Into<String>) -> Problem {
    Problem::new(code, path, message, fix)
}

/// Makes each source table readable by its own name, in a catalog named after the source, so a
/// binding's `query` reads exactly as it would against the real system. After this, DuckDB can read those
/// files and nothing else, because a binding's SQL runs here, and a model may have written it.
pub fn attach(db: &Connection, tables: &[Table], steps: bool) -> Result<(), duckdb::Error> {
    db.execute_batch("ATTACH ':memory:' AS stage")?;
    // A model's staged transforms are made in a catalog of their own, which `transforms.yaml` keeps any source from
    // being called.
    if steps {
        db.execute_batch(&format!("ATTACH ':memory:' AS {}", quote_ident(sepia_schema::transforms::CATALOG)))?;
    }
    let mut sources: Vec<&str> = tables.iter().map(|t| t.source.as_str()).collect();
    sources.sort();
    sources.dedup();
    for source in sources {
        db.execute_batch(&format!("ATTACH ':memory:' AS {}", quote_ident(source)))?;
    }
    for t in tables {
        let file = t.file.to_string_lossy().replace('\\', "/");
        db.execute_batch(&format!(
            "CREATE SCHEMA IF NOT EXISTS {src}.{schema};
             CREATE VIEW {src}.{schema}.{name} AS SELECT * FROM read_parquet({file});",
            src = quote_ident(&t.source),
            schema = quote_ident(&t.schema),
            name = quote_ident(&t.name),
            file = quote_text(&file),
        ))?;
    }
    let allowed: Vec<String> = tables.iter().map(|t| quote_text(&t.file.to_string_lossy().replace('\\', "/"))).collect();
    db.execute_batch(&format!(
        "SET allowed_paths = [{}];
         SET autoinstall_known_extensions = false;
         SET autoload_known_extensions = false;
         SET enable_external_access = false;
         SET lock_configuration = true;",
        allowed.join(", "),
    ))
}

fn key_sql(source: &str, columns: &[String]) -> String {
    let any_null = columns.iter().map(|c| format!("src.{} IS NULL", quote_ident(c))).collect::<Vec<_>>().join(" OR ");
    let joined = columns
        .iter()
        .map(|c| format!("CAST(src.{} AS VARCHAR)", quote_ident(c)))
        .collect::<Vec<_>>()
        .join(" || '|' || ");
    format!("(CASE WHEN {any_null} THEN NULL ELSE {prefix} || {joined} END)", prefix = quote_text(&format!("{source}:")))
}

/// The name a binding's records' IDs start with: its source, or for one over several, their names joined by `+`.
pub fn source_of(binding: &Binding) -> String {
    binding.record_source()
}

/// Whether a binding isn't read this sync: one of its sources is skipped or not due, it failed itself, or it reads a
/// staged transform that was held. A binding over several sources needs every one of them.
pub fn unread(binding: &Binding, skipped: &HashSet<String>) -> bool {
    skipped.contains(&binding.record_source()) || binding.read_sources().iter().any(|s| skipped.contains(s)) || crate::staging::reads_held(binding, skipped)
}

/// The catalog a binding's SQL runs in, so a table named without its source is that source's. A binding over several
/// sources names each table with its source, and runs in the first.
fn catalog_of(binding: &Binding) -> String {
    binding.read_sources().into_iter().next().unwrap_or_default()
}

fn relation(binding: &Binding, source: &str) -> String {
    if let Some(query) = &binding.query {
        return format!("({query}\n)");
    }
    let from = binding.from.as_deref().unwrap_or_default();
    let table = from.splitn(3, '.').skip(1).map(quote_ident).collect::<Vec<_>>().join(".");
    let filter = binding.where_clause.as_ref().map(|w| format!(" WHERE {w}")).unwrap_or_default();
    format!("(SELECT * FROM {}.{table}{filter})", quote_ident(source))
}

fn link_of(ont: &Ontology, ty: &str, name: &str) -> Option<(String, String, String, bool)> {
    if let Some(l) = ont.object_types.get(ty).and_then(|t| t.links.get(name)) {
        return Some((ty.to_string(), name.to_string(), l.to.clone(), true));
    }
    for (owner, t) in &ont.object_types {
        for (declared, l) in &t.links {
            if l.to == ty && l.inverse == name {
                return Some((owner.clone(), declared.clone(), owner.clone(), false));
            }
        }
    }
    None
}

/// Builds one binding's two tables. For a type that merges, required properties and invariants wait for
/// the merged record, because another source may fill what this one leaves empty.
/// Whether an expression on a binding's rows gives a list, so a link matched on it can take any of its values.
fn gives_a_list(db: &Connection, binding: &Binding, source: &str, value: &str) -> bool {
    let describe = format!("DESCRIBE SELECT {value} AS v FROM {} AS src", relation(binding, source));
    db.execute_batch(&format!("USE {};", quote_ident(&catalog_of(binding)))).is_ok()
        && db.prepare(&describe).and_then(|mut s| s.query_row([], |r| r.get::<_, String>(1))).is_ok_and(|ty| ty.ends_with("[]"))
}

/// Builds one binding's tables, or for a binding that isn't read this sync, only says what it fills.
#[allow(clippy::too_many_arguments)]
fn stage_binding(db: &Connection, ont: &Ontology, t: &ObjectType, binding: &Binding, index: usize, live: bool, stage: &mut Stage, staged: &mut Staged) -> Result<(), Problem> {
    let ty = binding.object_type.clone();
    let source = source_of(binding);
    let mut select = vec![
        format!("{} AS _id", key_sql(&source, &binding.source_key)),
        "CAST(to_json(src) AS VARCHAR) AS _row".to_string(),
        format!("{index} AS _binding"),
    ];
    let mut reasons = vec!["CASE WHEN _id IS NULL THEN 'The source key is empty.' END".to_string()];
    reasons.push("CASE WHEN count(*) OVER (PARTITION BY _id) > 1 THEN 'Several source rows share this key.' END".to_string());
    let mut raw_columns = Vec::new();
    for (name, column) in &binding.columns {
        let p = &t.properties[name];
        let raw_expr = match (&column.sql, &column.from) {
            (Some(s), _) => format!("({s})"),
            (_, Some(f)) => format!("src.{}", quote_ident(f)),
            _ => "NULL".to_string(),
        };
        let raw = if column.map.is_empty() {
            raw_expr
        } else {
            // A value with no mapping stays as it is, so it's caught below as not being an allowed value.
            let arms: String = column
                .map
                .iter()
                .map(|(from, to)| format!(" WHEN {} THEN {}", quote_text(from), quote_text(to)))
                .collect();
            format!("(CASE CAST({raw_expr} AS VARCHAR){arms} ELSE CAST({raw_expr} AS VARCHAR) END)")
        };
        let (r, v) = (format!("r__{name}"), format!("v__{name}"));
        select.push(format!("{raw} AS {}", quote_ident(&r)));
        select.push(format!("TRY_CAST({raw} AS {}) AS {}", duckdb_type(&p.ty), quote_ident(&v)));
        raw_columns.push(quote_ident(&r));
        let shown = format!("CAST({} AS VARCHAR)", quote_ident(&r));
        reasons.push(format!(
            "CASE WHEN {r} IS NOT NULL AND {v} IS NULL THEN {prefix} || {shown} || {suffix} END",
            r = quote_ident(&r),
            v = quote_ident(&v),
            prefix = quote_text(&format!("`{name}`: the value '")),
            suffix = quote_text(&format!("' doesn't fit a {}.", p.ty)),
        ));
        if p.ty == "enum" {
            let allowed = p.values.iter().map(|x| quote_text(x)).collect::<Vec<_>>().join(", ");
            reasons.push(format!(
                "CASE WHEN {v} IS NOT NULL AND {v} NOT IN ({allowed}) THEN {prefix} || {v} || {suffix} END",
                v = quote_ident(&v),
                prefix = quote_text(&format!("`{name}`: '")),
                suffix = quote_text("' isn't an allowed value."),
            ));
        }
        if p.ty == "money" {
            // The currency is kept in capitals, so `usd` and `USD` count as the same.
            let currency = match (&column.currency, &column.currency_from) {
                (_, Some(from)) => format!("UPPER(CAST(src.{} AS VARCHAR))", quote_ident(from)),
                (Some(fixed), _) => quote_text(fixed),
                _ => "NULL".to_string(),
            };
            let c = format!("c__{name}");
            select.push(format!("{currency} AS {}", quote_ident(&c)));
            reasons.push(format!(
                "CASE WHEN {v} IS NOT NULL AND {c} IS NULL THEN {reason} END",
                v = quote_ident(&v),
                c = quote_ident(&c),
                reason = quote_text(&format!("`{name}` has an amount but no currency.")),
            ));
        }
        if p.required && !stage.merging {
            reasons.push(format!(
                "CASE WHEN {} IS NULL THEN {} END",
                quote_ident(&v),
                quote_text(&format!("`{name}` is required, but it's empty.")),
            ));
        }
        if !stage.properties.iter().any(|b| &b.name == name) {
            stage.properties.push(Bound { name: name.clone(), ty: p.ty.clone() });
        }
        stage.fills.entry(name.clone()).or_default().push((index, column.priority.unwrap_or(binding.priority)));
        // In a binding over several sources, the row each value came from: the named source's own row, or the joined
        // row for a value worked out from several.
        if binding.joins_sources() {
            let row = match column.source.as_ref().and_then(|s| binding.row_keys.get(s).map(|k| (s, k))) {
                Some((s, key)) => format!(
                    "CASE WHEN src.{key} IS NULL THEN NULL ELSE {prefix} || CAST(src.{key} AS VARCHAR) END",
                    key = quote_ident(key),
                    prefix = quote_text(&format!("{s}:")),
                ),
                None => key_sql(&source, &binding.source_key),
            };
            select.push(format!("{row} AS {}", quote_ident(&format!("p__{name}"))));
            if !stage.traced.contains(name) {
                stage.traced.push(name.clone());
            }
        }
    }
    for (name, link) in &binding.links {
        let Some((declared_on, declared_name, target, forward)) = link_of(ont, &ty, name) else { continue };
        let column = format!("l__{name}");
        if link.on.is_some() {
            // The values to match, always as a list of text, so a column and a list of identifiers read the same.
            let value = match (&link.sql, link.columns.first()) {
                (Some(sql), _) => format!("({sql})"),
                (None, Some(c)) => format!("src.{}", quote_ident(c)),
                _ => "NULL".to_string(),
            };
            let values = if live && gives_a_list(db, binding, &source, &value) {
                format!("CAST({value} AS VARCHAR[])")
            } else {
                format!("(CASE WHEN {value} IS NULL THEN NULL ELSE [CAST({value} AS VARCHAR)] END)")
            };
            select.push(format!("{values} AS {}", quote_ident(&format!("m__{name}"))));
            select.push(format!("CAST(NULL AS VARCHAR) AS {}", quote_ident(&column)));
        } else {
            select.push(format!("{} AS {}", key_sql(&source, &link.columns), quote_ident(&column)));
        }
        if let Some(existing) = stage.links.iter_mut().find(|l| l.column == column) {
            existing.bindings.push(index);
        } else {
            let declared = &ont.object_types[&declared_on].links[&declared_name];
            let one = declared.cardinality == "one";
            stage.links.push(BoundLink { column, declared_on, declared_name, target, forward, one, bindings: vec![index], on: link.on.clone() });
        }
    }
    stage.sources.push(source.clone());
    stage.priorities.push(binding.priority);
    stage.live.push(live);
    if !live {
        return Ok(());
    }
    if !stage.merging {
        for (name, rule) in &t.rules {
            let Some(must) = &rule.must else { continue };
            match sql::translate(ont, &ty, must, &|c| quote_ident(&format!("v__{c}"))) {
                Ok(condition) if condition_is_bound(&condition, &|name| binding.columns.contains_key(name)) => {
                    // A null result passes, as the spec says an invariant does.
                    reasons.push(format!(
                        "CASE WHEN NOT COALESCE({condition}, TRUE) THEN {} END",
                        quote_text(&format!("It breaks `{name}`: {}", rule.meaning)),
                    ));
                }
                Ok(_) => {
                    staged.invariants_not_checked.insert(format!("{ty}.{name}: it reads a property with no binding"));
                }
                Err(why) => {
                    staged.invariants_not_checked.insert(format!("{ty}.{name}: {why}"));
                }
            }
        }
    }
    let use_source = format!("USE {};", quote_ident(&catalog_of(binding)));
    let part = |prefix: &str| stage_table(prefix, &format!("{ty}__{index}"));
    // Raw values are only for the reasons, and two sources can hold them as different types.
    let without = std::iter::once("_reasons".to_string()).chain(raw_columns).collect::<Vec<_>>().join(", ");
    let build = format!(
        "{use_source}
         CREATE OR REPLACE TABLE {typed} AS
         SELECT {select} FROM {relation} AS src;
         CREATE OR REPLACE TABLE {checked} AS
         SELECT *, list_distinct([{reasons}]) AS _reasons FROM {typed};
         CREATE OR REPLACE TABLE {good} AS SELECT * EXCLUDE ({without}) FROM {checked} WHERE len(_reasons) = 0;
         CREATE OR REPLACE TABLE {bad} AS SELECT _id, _reasons, _row FROM {checked} WHERE len(_reasons) > 0;",
        typed = part("typed"),
        checked = part("checked"),
        good = part("good"),
        bad = part("bad"),
        select = select.join(",\n "),
        relation = relation(binding, &source),
        reasons = reasons.join(",\n "),
    );
    db.execute_batch(&build).map_err(|e| {
        let said = e.to_string();
        // A column that's gone is the usual way a source changes shape, so it's said plainly.
        let gone = said.split("does not have a column named \"").nth(1).and_then(|rest| rest.split('"').next());
        // A binding over several sources is left out on its own, and the sources still load what else reads them.
        let lost = if binding.joins_sources() {
            format!("so the {ty} binding over {} didn't run this time", binding.read_sources().join(" and "))
        } else {
            format!("so nothing from `{source}` was loaded this time")
        };
        let problem = if let Some(column) = gone {
            let table = binding.from.as_deref().unwrap_or("its query");
            error(
                "column_gone",
                &format!("bindings: {ty}"),
                format!("The {ty} binding reads `{column}` from {table}, and the source has no such column now, {lost}."),
                "If the column was renamed or moved, change the binding to match, and sync again.",
            )
        } else {
            error(
                "binding_failed",
                &format!("bindings: {ty}"),
                format!("This binding doesn't run against the source, {lost}: {said}"),
                "Fix its columns, `sql` or `query`, because they don't match the source's real tables.",
            )
        };
        problem.from_source(&source)
    })?;
    Ok(())
}

/// Joins a type's bindings into one table of good rows and one of bad rows. A column a binding doesn't
/// fill is empty on its rows. A binding that isn't read this sync has no rows.
fn combine(db: &Connection, stage: &Stage) -> Result<(), duckdb::Error> {
    let ty = &stage.ty;
    let union = |prefix: &str, how: &str| {
        (0..stage.sources.len())
            .filter(|i| stage.live[*i])
            .map(|i| format!("SELECT * FROM {}", stage_table(prefix, &format!("{ty}__{i}"))))
            .collect::<Vec<_>>()
            .join(how)
    };
    db.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {good} AS {goods};
         CREATE OR REPLACE TABLE {bad} AS {bads};",
        good = stage_table("good", ty),
        goods = union("good", " UNION ALL BY NAME "),
        bad = stage_table("bad", ty),
        bads = union("bad", " UNION ALL "),
    ))
}

/// Whether a translated condition only uses columns that are filled. A Sepia-owned property isn't in the
/// source, so a condition on it has to wait until the record exists.
pub fn condition_is_bound(condition: &str, is_bound: &dyn Fn(&str) -> bool) -> bool {
    condition.split("\"v__").skip(1).all(|part| part.split('"').next().is_some_and(is_bound))
}

pub fn exec_count(db: &Connection, sql: &str) -> Result<u64, duckdb::Error> {
    db.execute(sql, []).map(|n| n as u64)
}

/// The store's records of a type, by the properties links are matched on, for a type with a binding that isn't read
/// this sync.
fn held_table(ty: &str) -> String {
    stage_table("held", ty)
}

fn held_values(ty: &str, property: &str) -> String {
    stage_table("held", &format!("{ty}__{property}"))
}

/// A condition that's true when a link column points at a row that made it through, or at a record the store
/// holds from a source that isn't read this sync.
fn target_exists(stages: &[Stage], held: &HashSet<String>, column: &str, other: &str) -> String {
    // A type held by a staged transform keeps its records as they are, so a link to one of them stays as it was given.
    if held.contains(&kept(other)) {
        return "TRUE".to_string();
    }
    let mut found = Vec::new();
    if stages.iter().any(|s| s.ty == other) {
        found.push(format!("{column} IN (SELECT _id FROM {})", stage_table("good", other)));
    }
    if held.contains(other) {
        found.push(format!("{column} IN (SELECT _id FROM {})", held_table(other)));
    }
    if found.is_empty() { "FALSE".to_string() } else { format!("({})", found.join(" OR ")) }
}

/// How a type held by a staged transform is marked among the held types, so a link to it isn't checked. A test run of
/// an app marks the types it copied from the store the same way, among what isn't read.
pub fn kept(ty: &str) -> String {
    format!("{}.{ty}", sepia_schema::transforms::CATALOG)
}

/// Copies the store's values for the properties links are matched on, for the records a sync doesn't read.
fn load_held(db: &Connection, ont: &Ontology, known: &identity::Known) -> Result<HashSet<String>, duckdb::Error> {
    let mut types = HashSet::new();
    for ((ty, property), rows) in &known.held {
        let Some(p) = ont.object_types.get(ty).and_then(|t| t.properties.get(property)) else { continue };
        let values = held_values(ty, property);
        db.execute_batch(&format!("CREATE OR REPLACE TABLE {values} (_id VARCHAR, raw VARCHAR);"))?;
        db.execute_batch("USE stage;")?;
        let name = format!("held_{ty}__{property}");
        let mut appender = db.appender(&name)?;
        for (id, value) in rows {
            appender.append_row(duckdb::params![id, value])?;
        }
        appender.flush()?;
        db.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {values} AS SELECT _id, TRY_CAST(raw AS {kind}) AS val FROM {values} WHERE raw IS NOT NULL;",
            kind = duckdb_type(&p.ty),
        ))?;
        types.insert(ty.clone());
    }
    for ty in &types {
        let parts: Vec<String> = known.held.keys().filter(|(t, _)| t == ty).map(|(t, p)| format!("SELECT _id FROM {}", held_values(t, p))).collect();
        db.execute_batch(&format!("CREATE OR REPLACE TABLE {} AS SELECT DISTINCT _id FROM ({});", held_table(ty), parts.join(" UNION ")))?;
    }
    Ok(types)
}

/// Points each link matched on a property at the row, from any source, whose property holds one of its values. Rows
/// read this sync come first, then records the store holds from a source that isn't read this time. Rows that became
/// one record count once, and values that match two or more records leave the link empty. Returns how many rows
/// that left empty.
fn match_links(db: &Connection, ont: &Ontology, stages: &[Stage], held: &HashSet<String>, known: &identity::Known) -> Result<u64, duckdb::Error> {
    let mut ambiguous = 0;
    for stage in stages {
        let good = stage_table("good", &stage.ty);
        for link in stage.links.iter().filter(|l| l.is_read(stage)) {
            let Some(on) = &link.on else { continue };
            let p = &ont.object_types[&link.target].properties[on];
            let (column, values) = (quote_ident(&link.column), quote_ident(&format!("m__{}", &link.column[3..])));
            let mut candidates = Vec::new();
            if let Some(target) = stages.iter().find(|s| s.ty == link.target).filter(|t| t.reads(on)) {
                let value = quote_ident(&format!("v__{on}"));
                // Rows that are one record share a label once they're grouped.
                let record = if target.merging && table_exists(db, &format!("labels_{}", target.ty))? {
                    format!("COALESCE((SELECT min(l.label) FROM {} l WHERE l._id = t._id), t._id)", stage_table("labels", &target.ty))
                } else {
                    "t._id".to_string()
                };
                candidates.push(format!("SELECT t._id AS target, {record} AS record, t.{value} AS val, 0 AS tier FROM {} t WHERE t.{value} IS NOT NULL", stage_table("good", &target.ty)));
            }
            if held.contains(&link.target) && known.held.contains_key(&(link.target.clone(), on.clone())) {
                candidates.push(format!("SELECT _id AS target, _id AS record, val, 1 AS tier FROM {} WHERE val IS NOT NULL", held_values(&link.target, on)));
            }
            let bindings = link.bindings.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
            exec_count(db, &format!("UPDATE {good} SET {column} = NULL WHERE _binding IN ({bindings})"))?;
            if candidates.is_empty() {
                continue;
            }
            let matches = stage_table("matches", &format!("{}__{}", stage.ty, link.column));
            db.execute_batch(&format!(
                "CREATE OR REPLACE TABLE {matches} AS
                 WITH wanted AS (
                     SELECT DISTINCT _id, _binding, TRY_CAST(v AS {kind}) AS val
                     FROM (SELECT _id, _binding, unnest({values}) AS v FROM {good} WHERE _binding IN ({bindings}) AND {values} IS NOT NULL)
                 ), found AS (
                     SELECT w._id, w._binding, c.target, c.record, c.tier FROM wanted w JOIN ({candidates}) c ON c.val = w.val
                 ), nearest AS (
                     SELECT * FROM found QUALIFY tier = min(tier) OVER (PARTITION BY _id, _binding)
                 )
                 SELECT _id, _binding, min(target) AS target, count(DISTINCT record) AS records FROM nearest GROUP BY 1, 2;
                 UPDATE {good} g SET {column} = m.target FROM {matches} m WHERE m._id = g._id AND m._binding = g._binding AND m.records = 1;",
                kind = duckdb_type(&p.ty),
                candidates = candidates.join(" UNION ALL "),
            ))?;
            ambiguous += db.query_row(&format!("SELECT count(*) FROM {matches} WHERE records > 1"), [], |r| r.get::<_, i64>(0))? as u64;
        }
    }
    Ok(ambiguous)
}

fn table_exists(db: &Connection, name: &str) -> Result<bool, duckdb::Error> {
    db.query_row(
        "SELECT count(*) FROM duckdb_tables() WHERE database_name = 'stage' AND table_name = ?",
        [name],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n > 0)
}

/// A row whose required link has no good target goes to quarantine. A type that merges checks this on the
/// merged record, because another source may fill the link.
fn required_links(db: &Connection, ont: &Ontology, stages: &[Stage], held: &HashSet<String>) -> Result<u64, duckdb::Error> {
    let mut moved = 0;
    for stage in stages.iter().filter(|s| !s.merging) {
        let (good, bad) = (stage_table("good", &stage.ty), stage_table("bad", &stage.ty));
        for link in stage.links.iter().filter(|l| l.forward && l.is_read(stage)) {
            if !ont.object_types[&stage.ty].links[&link.declared_name].required {
                continue;
            }
            let column = quote_ident(&link.column);
            let exists = target_exists(stages, held, &column, &link.target);
            let reason = quote_text(&format!("The required link `{}` has no matching record.", link.declared_name));
            let n = exec_count(db, &format!("INSERT INTO {bad} SELECT _id, [{reason}], _row FROM {good} WHERE {column} IS NULL OR NOT ({exists})"))?;
            if n > 0 {
                exec_count(db, &format!("DELETE FROM {good} WHERE {column} IS NULL OR NOT ({exists})"))?;
                moved += n;
            }
        }
    }
    Ok(moved)
}

/// A link that isn't required just stays empty when its target is missing.
fn clear_dangling_links(db: &Connection, stages: &[Stage], held: &HashSet<String>, which: &dyn Fn(&Stage) -> bool) -> Result<u64, duckdb::Error> {
    let mut cleared = 0;
    for stage in stages.iter().filter(|s| which(s)) {
        let good = stage_table("good", &stage.ty);
        for link in stage.links.iter().filter(|l| l.is_read(stage)) {
            let other = if link.forward { &link.target } else { &link.declared_on };
            let column = quote_ident(&link.column);
            let exists = target_exists(stages, held, &column, other);
            cleared += exec_count(db, &format!("UPDATE {good} SET {column} = NULL WHERE {column} IS NOT NULL AND NOT ({exists})"))?;
        }
    }
    Ok(cleared)
}

/// Stages every binding. One whose source is in `skipped` isn't read: what it fills keeps its last values, and its
/// records aren't marked missing. A binding that doesn't run fails with a problem naming its source, so the caller
/// can skip that source and try again.
pub fn run(db: &Connection, ont: &Ontology, bindings: &Bindings, known: &identity::Known, skipped: &HashSet<String>) -> Result<Staged, Vec<Problem>> {
    let mut staged = Staged::default();
    let mut stages: IndexMap<String, Stage> = IndexMap::new();
    let mut problems = Vec::new();
    for binding in &bindings.bindings {
        let Some(t) = ont.object_types.get(&binding.object_type) else { continue };
        let several = bindings.bindings.iter().filter(|b| b.object_type == binding.object_type).count() > 1;
        let stage = stages.entry(binding.object_type.clone()).or_insert_with(|| Stage {
            ty: binding.object_type.clone(),
            sources: Vec::new(),
            live: Vec::new(),
            priorities: Vec::new(),
            properties: Vec::new(),
            links: Vec::new(),
            fills: IndexMap::new(),
            merging: several || !t.identity.is_empty(),
            traced: Vec::new(),
            partial: false,
        });
        let index = stage.sources.len();
        let live = !unread(binding, skipped);
        if let Err(p) = stage_binding(db, ont, t, binding, index, live, stage, &mut staged) {
            problems.push(p);
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    // A type none of whose bindings are read isn't loaded at all, so its records stay as they are. One held by a staged
    // transform still has them all, so links to it are kept as given.
    let held_by_steps: Vec<String> = stages
        .values()
        .filter(|s| !s.live.iter().any(|l| *l) && bindings.bindings.iter().any(|b| b.object_type == s.ty && crate::staging::reads_held(b, skipped)))
        .map(|s| kept(&s.ty))
        .collect();
    let stages: Vec<Stage> = stages.into_values().filter(|s| s.live.iter().any(|l| *l)).collect();
    let failed = |e: duckdb::Error| vec![error("identity_failed", "bindings", format!("Checking rows failed: {e}"), "This is a bug in the worker. Report it.")];
    for stage in &stages {
        combine(db, stage).map_err(&failed)?;
    }
    identity::load_known(db, &stages, known).map_err(&failed)?;
    let mut held = load_held(db, ont, known).map_err(&failed)?;
    held.extend(held_by_steps);
    held.extend(ont.object_types.keys().map(|ty| kept(ty)).filter(|ty| skipped.contains(ty)));
    let matching = stages.iter().any(|s| s.links.iter().any(|l| l.on.is_some()));
    // Links matched on a property count rows that are one record once, so those are grouped first.
    if matching {
        for stage in stages.iter().filter(|s| s.merging) {
            identity::group(db, ont, stage).map_err(&failed)?;
        }
    }
    // Sending a row to quarantine can leave another row's link empty, or change who matches whom, so
    // this repeats until nothing moves.
    let mut dropped = 0;
    loop {
        if matching {
            staged.links_ambiguous = match_links(db, ont, &stages, &held, known).map_err(&failed)?;
        }
        let mut moved = required_links(db, ont, &stages, &held).map_err(&failed)?;
        dropped += clear_dangling_links(db, &stages, &held, &|s| s.merging).map_err(&failed)?;
        for stage in stages.iter().filter(|s| s.merging) {
            moved += identity::group(db, ont, stage).map_err(&failed)?;
            moved += identity::merge(db, ont, stage, &mut staged.invariants_not_checked).map_err(&failed)?;
        }
        if moved == 0 {
            break;
        }
    }
    dropped += clear_dangling_links(db, &stages, &held, &|_| true).map_err(&failed)?;
    for stage in stages.iter().filter(|s| !s.merging) {
        identity::as_is(db, stage).map_err(&failed)?;
    }
    staged.stages = stages;
    staged.links_dropped = dropped;
    Ok(staged)
}
