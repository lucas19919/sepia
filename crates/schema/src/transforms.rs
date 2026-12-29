//! A model's staged transforms: an optional `transforms.yaml` beside `bindings.yaml`, with DuckDB SQL steps that turn
//! synced tables into tidier ones before the bindings map them to types:
//!
//! ```yaml
//! transforms:
//!   - name: order_values
//!     inputs: [erp.public.auf_p]
//!     sql: SELECT belnr, sum(mng * pr_ct) AS value_ct FROM erp.public.auf_p GROUP BY belnr
//!     checks:
//!       - unique: belnr
//!       - not_null: belnr
//! ```
//!
//! A step reads only synced tables, named `source.schema.table`, and earlier steps, by name. A binding reads it as
//! `transforms.order_values`. This checks the file: a cycle, an unknown input, and DuckDB's file and network functions
//! are refused here. The worker checks each step's SQL again as it runs it (`staging`).

use serde_norway::Value as Yaml;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The file, in a model's folder.
pub const FILE: &str = "transforms.yaml";

/// The DuckDB catalog the steps are made in. A binding's query reads a step as `transforms.<step>`.
pub const CATALOG: &str = "transforms";

/// One thing a step reads.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Input {
    /// A synced table: its source, and `schema.table` as a binding's `from` names it after the source.
    Table { source: String, table: String },
    /// An earlier step, by name.
    Step(String),
}

impl Input {
    /// How it's written in `inputs`, and how the lineage names it.
    pub fn label(&self) -> String {
        match self {
            Input::Table { source, table } => format!("{source}.{table}"),
            Input::Step(name) => name.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    NotNull,
    Unique,
}

impl CheckKind {
    pub fn name(self) -> &'static str {
        match self {
            CheckKind::NotNull => "not_null",
            CheckKind::Unique => "unique",
        }
    }
}

/// A check on a step's rows. `not_null` holds when no row has any of its columns empty, and `unique` when no two rows
/// share all of its columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub kind: CheckKind,
    pub columns: Vec<String>,
}

impl Check {
    pub fn label(&self) -> String {
        format!("{}: {}", self.kind.name(), self.columns.join(", "))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    pub inputs: Vec<Input>,
    pub sql: String,
    /// Whether it's made as a table, which runs its SQL once, rather than a view, which runs it each time it's read.
    pub table: bool,
    pub checks: Vec<Check>,
    /// The level what it makes may be kept at, below the sources it reads, such as a total of salaries by department
    /// (`release: internal`). Without it, what it makes is kept at the highest floor of what it reads.
    pub release: Option<String>,
}

/// The steps, in the order they run: each after every step it reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transforms {
    pub steps: Vec<Step>,
}

impl Transforms {
    pub fn step(&self, name: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// Every synced table the steps read, by source, as `schema.table`, so the sync reads them.
    pub fn tables(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for step in &self.steps {
            for input in &step.inputs {
                if let Input::Table { source, table } = input {
                    out.entry(source.clone()).or_default().insert(table.clone());
                }
            }
        }
        out
    }

    /// The steps that read `name`, directly or through other steps.
    pub fn after(&self, name: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut frontier = vec![name.to_string()];
        while let Some(at) = frontier.pop() {
            for step in &self.steps {
                if step.inputs.iter().any(|i| matches!(i, Input::Step(n) if n.eq_ignore_ascii_case(&at))) && out.insert(step.name.clone()) {
                    frontier.push(step.name.clone());
                }
            }
        }
        out
    }
}

/// The floor of each step: the highest level of the sources it reads, through the steps before it, and which source
/// that is. A step that says `release` is kept at that level instead, if it's lower. Steps reading no source with a
/// floor have none.
fn floors(ont: &sepia_ontology::model::Ontology, bindings: &sepia_ontology::model::Bindings, transforms: &Transforms) -> BTreeMap<String, (usize, String)> {
    let level = |name: &str| ont.levels.iter().position(|l| l == name);
    let mut out: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for step in &transforms.steps {
        let mut floor: Option<(usize, String)> = None;
        for input in &step.inputs {
            let from = match input {
                Input::Table { source, .. } => bindings.sources.get(source).and_then(|s| s.level.as_deref()).and_then(level).map(|l| (l, format!("the source `{source}`"))),
                Input::Step(name) => out.get(&name.to_ascii_lowercase()).cloned(),
            };
            if let Some(from) = from
                && floor.as_ref().is_none_or(|(f, _)| from.0 > *f)
            {
                floor = Some(from);
            }
        }
        if let (Some((at, _)), Some(released)) = (&floor, step.release.as_deref().and_then(level))
            && released < *at
        {
            floor = Some((released, format!("`{}`, which releases what it makes to `{}`", step.name, ont.levels[released])));
        }
        if let Some(floor) = floor {
            out.insert(step.name.to_ascii_lowercase(), floor);
        }
    }
    out
}

/// The steps some of a binding's SQL reads, as `transforms.<step>`, or with DuckDB's own schema,
/// `transforms.main.<step>`. After a step's name can come one of its columns, which is given too, and is no step's.
fn steps_read(sql: &str) -> BTreeSet<String> {
    dotted_names(sql).into_iter().filter(|parts| parts[0] == CATALOG).flat_map(|parts| parts.into_iter().skip(1)).collect()
}

/// The dotted names in SQL, each as its parts in lower case, read as DuckDB reads them: `"Transforms" . main."x"` is
/// `transforms`, `main` and `x`, with or without a comment between them. Nothing in a string or a comment is a name.
fn dotted_names(sql: &str) -> Vec<Vec<String>> {
    let text: Vec<char> = sql.chars().collect();
    let at = |i: usize| text.get(i).copied().unwrap_or('\0');
    let starts = |c: char| c.is_alphabetic() || c == '_' || !c.is_ascii();
    let goes_on = |c: char| starts(c) || c.is_ascii_digit() || c == '$';
    let mut names: Vec<Vec<String>> = Vec::new();
    // Whether the last thing read was a part of a name, and whether a dot has come after it.
    let (mut open, mut dotted) = (false, false);
    let mut i = 0;
    while i < text.len() {
        let c = at(i);
        if c.is_whitespace() {
            i += 1;
        } else if c == '-' && at(i + 1) == '-' {
            while i < text.len() && !matches!(at(i), '\n' | '\r') {
                i += 1;
            }
        } else if c == '/' && at(i + 1) == '*' {
            // One comment can hold another.
            let mut deep = 0;
            while i < text.len() {
                match (at(i), at(i + 1)) {
                    ('/', '*') => (deep, i) = (deep + 1, i + 2),
                    ('*', '/') => (deep, i) = (deep - 1, i + 2),
                    _ => i += 1,
                }
                if deep == 0 {
                    break;
                }
            }
        } else if c == '"' || starts(c) {
            let mut part = String::new();
            if c == '"' {
                i += 1;
                while i < text.len() && !(at(i) == '"' && at(i + 1) != '"') {
                    i += if at(i) == '"' { 2 } else { 1 };
                    part.push(at(i - 1));
                }
                i += 1;
            } else {
                while goes_on(at(i)) {
                    part.push(at(i));
                    i += 1;
                }
                // `E'...'` is a string where a backslash keeps the quote after it from ending it.
                if part.eq_ignore_ascii_case("e") && at(i) == '\'' {
                    i += 1;
                    while i < text.len() && at(i) != '\'' {
                        i += if at(i) == '\\' { 2 } else { 1 };
                    }
                    i += 1;
                    (open, dotted) = (false, false);
                    continue;
                }
            }
            match names.last_mut().filter(|_| dotted) {
                Some(name) => name.push(part.to_lowercase()),
                None => names.push(vec![part.to_lowercase()]),
            }
            (open, dotted) = (true, false);
        } else if c == '.' {
            (open, dotted) = (false, open);
            i += 1;
        } else {
            (open, dotted) = (false, false);
            i += 1;
            if c == '\'' {
                while i < text.len() && at(i) != '\'' {
                    i += 1;
                }
                i += 1;
            } else if c.is_ascii_digit() {
                while goes_on(at(i)) {
                    i += 1;
                }
            } else if c == '$' && !at(i).is_ascii_digit() {
                // `$tag$...$tag$` is a string as well.
                let mut end = i;
                while goes_on(at(end)) && at(end) != '$' {
                    end += 1;
                }
                if at(end) == '$' {
                    let tag = &text[i - 1..=end];
                    i = (end + 1..text.len()).find(|n| text[*n..].starts_with(tag)).map_or(text.len(), |n| n + tag.len());
                }
            }
        }
    }
    names
}

/// What a binding fills from a staged step that's less protected than the sources the step reads, each with its fix.
/// The language refuses a binding filling a type below the floor of a source it reads itself; a step reads
/// sources the binding doesn't name, so each member a binding fills from one needs that step's floor too, unless the
/// step releases what it makes to a lower level, which a person reviews as any change is.
pub fn below_floor(ont: &sepia_ontology::model::Ontology, bindings: &sepia_ontology::model::Bindings, transforms: &Transforms) -> Vec<String> {
    let floors = floors(ont, bindings, transforms);
    let mut problems = Vec::new();
    for binding in &bindings.bindings {
        let ty = &binding.object_type;
        let Some(t) = ont.object_types.get(ty) else { continue };
        let read = ont.levels.iter().position(|l| *l == t.security.read.level).unwrap_or(0);
        // Every member comes from the rows the binding reads, and a member's own SQL can read more.
        let rows: BTreeSet<String> = [&binding.query, &binding.from, &binding.where_clause].into_iter().flatten().flat_map(|sql| steps_read(sql)).collect();
        let columns = binding.columns.iter().map(|(m, c)| (m, t.security.properties.get(m), &c.sql));
        let links = binding.links.iter().map(|(m, l)| (m, t.security.links.get(m), &l.sql));
        for (member, own, sql) in columns.chain(links) {
            let need = own.and_then(|r| ont.levels.iter().position(|l| *l == r.level)).unwrap_or(0).max(read);
            let mut steps = rows.clone();
            steps.extend(sql.iter().flat_map(|sql| steps_read(sql)));
            for step in steps {
                let Some((floor, why)) = floors.get(&step) else { continue };
                if need < *floor {
                    let (kept, below) = (&ont.levels[*floor], &ont.levels[need]);
                    problems.push(format!(
                        "{ty}'s `{member}` is filled from the transform `{step}`, which reads {why}, kept at `{kept}` or above, and reading {ty}'s `{member}` needs only `{below}`. Raise {ty}'s `read`, or `{member}`'s own requirement, to `{kept}`, or, if what the step makes really is less sensitive, such as a total, say `release: {below}` on it, which a person reviews before it's published."
                    ));
                }
            }
        }
    }
    problems
}

/// Something wrong with `transforms.yaml`, with where it is and how to fix it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub code: String,
    pub path: String,
    pub message: String,
    pub fix: String,
}

impl Problem {
    fn new(code: &str, path: &str, message: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { code: code.into(), path: path.into(), message: message.into(), fix: fix.into() }
    }
}

/// Reads a model folder's `transforms.yaml`, if it has one, and checks it against the sources the bindings declare.
pub fn read(dir: &Path, sources: &[String]) -> Result<Option<Transforms>, Vec<Problem>> {
    let path = dir.join(FILE);
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path).map_err(|e| vec![Problem::new("cannot_read", FILE, format!("Can't read {FILE}: {e}"), "Check the file can be read.")])?;
    parse(&text, sources).map(Some)
}

/// A name a step can have: letters, digits and `_`, starting with a letter or `_`, so it needs no quoting.
fn is_a_step_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_') && name.len() <= 63
}

/// Reads and checks `transforms.yaml`'s text. `sources` are the sources `bindings.yaml` declares: a step's table input
/// names one of them first. Every problem is found in one go, and the steps come back in the order they run.
pub fn parse(text: &str, sources: &[String]) -> Result<Transforms, Vec<Problem>> {
    let doc: Yaml = serde_norway::from_str(text).map_err(|e| vec![Problem::new("not_yaml", FILE, format!("{FILE} isn't YAML: {e}"), "Fix the YAML.")])?;
    let mut problems = Vec::new();
    let fix_shape = "Write `transforms:` with a list of steps, each with `name`, `inputs`, `sql` and, if it needs them, `checks`.";
    let Some(top) = doc.as_mapping() else {
        return Err(vec![Problem::new("bad_transforms", FILE, format!("{FILE} should be a mapping with `transforms:`."), fix_shape)]);
    };
    for key in top.keys() {
        let key = key.as_str().unwrap_or_default();
        if key != "transforms" && key != "language" {
            problems.push(Problem::new("unknown_key", key, format!("`{key}` isn't something {FILE} has."), "Remove it. The file holds `transforms:` only."));
        }
    }
    if sources.iter().any(|s| s.eq_ignore_ascii_case(CATALOG)) {
        problems.push(Problem::new(
            "reserved_name",
            &format!("sources.{CATALOG}"),
            format!("A source is called `{CATALOG}`, which is where the steps are made, so a binding couldn't tell them apart."),
            "Rename the source in bindings.yaml.",
        ));
    }
    let list = match doc.get("transforms") {
        Some(Yaml::Sequence(list)) => list.clone(),
        Some(Yaml::Null) | None => Vec::new(),
        Some(_) => {
            problems.push(Problem::new("bad_transforms", "transforms", "`transforms` should be a list of steps.", fix_shape));
            Vec::new()
        }
    };
    let mut steps: Vec<Step> = Vec::new();
    let names: Vec<String> = list.iter().filter_map(|s| s.get("name").and_then(Yaml::as_str)).map(str::to_string).collect();
    for (i, item) in list.iter().enumerate() {
        let at = |key: &str| match item.get("name").and_then(Yaml::as_str) {
            Some(name) => format!("transforms.{name}{}{key}", if key.is_empty() { "" } else { "." }),
            None => format!("transforms[{i}]{}{key}", if key.is_empty() { "" } else { "." }),
        };
        let Some(map) = item.as_mapping() else {
            problems.push(Problem::new("bad_step", &at(""), "A step should be a mapping.", fix_shape));
            continue;
        };
        for key in map.keys() {
            let key = key.as_str().unwrap_or_default();
            if !["name", "inputs", "sql", "checks", "materialize", "release"].contains(&key) {
                problems.push(Problem::new("unknown_key", &at(key), format!("`{key}` isn't something a step has."), "A step has `name`, `inputs`, `sql`, `checks`, `materialize` and `release`."));
            }
        }
        let name = item.get("name").and_then(Yaml::as_str).unwrap_or_default().to_string();
        if name.is_empty() {
            problems.push(Problem::new("no_name", &at("name"), "A step needs a `name`.", "Give it a name, such as `stg_accounts`."));
            continue;
        }
        if !is_a_step_name(&name) {
            problems.push(Problem::new("bad_name", &at("name"), format!("`{name}` can't be a step's name."), "Use letters, digits and `_`, starting with a letter, up to 63 of them."));
        }
        if names.iter().filter(|n| n.eq_ignore_ascii_case(&name)).count() > 1 && steps.iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
            problems.push(Problem::new("duplicate_step", &at("name"), format!("Two steps are called `{name}`."), "Give each step its own name."));
            continue;
        }
        let mut inputs = Vec::new();
        match item.get("inputs") {
            Some(Yaml::Sequence(list)) if !list.is_empty() => {
                for input in list {
                    let Some(written) = input.as_str() else {
                        problems.push(Problem::new("bad_input", &at("inputs"), "Each input is a name.", "Write a source's table as `source.schema.table`, or an earlier step's name."));
                        continue;
                    };
                    match input_of(written, sources, &names) {
                        Ok(input) if inputs.contains(&input) => {
                            problems.push(Problem::new("bad_input", &at("inputs"), format!("`{written}` is listed twice."), "List each input once."));
                        }
                        Ok(Input::Step(s)) if s.eq_ignore_ascii_case(&name) => {
                            problems.push(Problem::new("transform_cycle", &at("inputs"), format!("`{name}` reads itself."), "A step reads synced tables and earlier steps, never itself."));
                        }
                        Ok(input) => inputs.push(input),
                        Err(p) => problems.push(Problem { path: at("inputs"), ..p }),
                    }
                }
            }
            _ => problems.push(Problem::new(
                "no_inputs",
                &at("inputs"),
                format!("`{name}` doesn't say what it reads."),
                "List its `inputs`: the synced tables, as `source.schema.table`, and earlier steps it reads.",
            )),
        }
        let sql = item.get("sql").and_then(Yaml::as_str).map(|s| s.trim().trim_end_matches(';').trim().to_string()).unwrap_or_default();
        if sql.is_empty() {
            problems.push(Problem::new("no_sql", &at("sql"), format!("`{name}` has no `sql`."), "Write the SELECT that makes its rows."));
        } else if let Some(why) = unsafe_sql(&sql) {
            problems.push(Problem::new(
                "unsafe_sql",
                &at("sql"),
                format!("`{name}` can't run: {why}"),
                "A step is one SELECT over its inputs. Read files and other systems through a source in bindings.yaml instead.",
            ));
        }
        let table = match item.get("materialize").map(|m| m.as_str()) {
            None | Some(Some("table")) => true,
            Some(Some("view")) => false,
            Some(_) => {
                problems.push(Problem::new("bad_value", &at("materialize"), "`materialize` is `table` or `view`.", "Write `materialize: view` to run its SQL each time it's read, or leave it out for a table."));
                true
            }
        };
        let mut checks = Vec::new();
        match item.get("checks") {
            None | Some(Yaml::Null) => {}
            Some(Yaml::Sequence(list)) => {
                for check in list {
                    match check_of(check) {
                        Ok(c) => checks.push(c),
                        Err(why) => problems.push(Problem::new("bad_check", &at("checks"), why, "Write each check as `not_null: column` or `unique: column`, or with a list of columns.")),
                    }
                }
            }
            Some(_) => problems.push(Problem::new("bad_check", &at("checks"), "`checks` is a list.", "Write each check as `- not_null: column` or `- unique: column`.")),
        }
        let release = match item.get("release") {
            None | Some(Yaml::Null) => None,
            Some(Yaml::String(level)) if !level.trim().is_empty() => Some(level.trim().to_string()),
            Some(_) => {
                problems.push(Problem::new("bad_value", &at("release"), "`release` is a level.", "Write the level what the step makes may be kept at, such as `release: internal`."));
                None
            }
        };
        steps.push(Step { name, inputs, sql, table, checks, release });
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    order(steps)
}

/// What one written input is: a source's table, if it starts with a source the bindings declare, or an earlier step.
fn input_of(written: &str, sources: &[String], steps: &[String]) -> Result<Input, Problem> {
    let fix = "Write a source's table as `source.schema.table`, as a binding's `from` does, or an earlier step's name.";
    match written.split_once('.') {
        Some((head, rest)) => {
            if head.eq_ignore_ascii_case(CATALOG) && !sources.iter().any(|s| s.eq_ignore_ascii_case(head)) {
                return input_of(rest, sources, steps);
            }
            let Some(source) = sources.iter().find(|s| s.eq_ignore_ascii_case(head)) else {
                return Err(Problem::new("missing_input", "", format!("`{written}` isn't a source's table: the bindings declare no source `{head}`."), fix));
            };
            if rest.is_empty() || rest.split('.').any(str::is_empty) || rest.split('.').count() > 2 {
                return Err(Problem::new("missing_input", "", format!("`{written}` isn't a table's name."), fix));
            }
            Ok(Input::Table { source: source.clone(), table: rest.to_string() })
        }
        None => match steps.iter().find(|s| s.eq_ignore_ascii_case(written)) {
            Some(step) => Ok(Input::Step(step.clone())),
            None => Err(Problem::new("missing_input", "", format!("`{written}` isn't a step, or a source's table."), fix)),
        },
    }
}

fn check_of(check: &Yaml) -> Result<Check, String> {
    let Some(map) = check.as_mapping().filter(|m| m.len() == 1) else {
        return Err(match check.as_str() {
            Some(kind) => format!("`{kind}` needs the columns it checks."),
            None => "A check is `not_null` or `unique`, with its columns.".to_string(),
        });
    };
    let (kind, columns) = map.iter().next().expect("one entry");
    let kind = match kind.as_str() {
        Some("not_null") => CheckKind::NotNull,
        Some("unique") => CheckKind::Unique,
        other => return Err(format!("`{}` isn't a check. A check is `not_null` or `unique`.", other.unwrap_or("?"))),
    };
    let columns: Vec<String> = match columns {
        Yaml::String(c) => vec![c.clone()],
        Yaml::Sequence(list) => list.iter().filter_map(Yaml::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    };
    if columns.is_empty() || columns.iter().any(|c| c.trim().is_empty()) {
        return Err(format!("`{}` needs the columns it checks.", kind.name()));
    }
    Ok(Check { kind, columns })
}

/// Puts the steps in the order they run, each after the steps it reads, and otherwise as written. A cycle is refused,
/// naming the steps in it.
fn order(steps: Vec<Step>) -> Result<Transforms, Vec<Problem>> {
    let mut placed: Vec<Step> = Vec::new();
    let mut waiting = steps;
    while !waiting.is_empty() {
        let ready = waiting.iter().position(|s| {
            s.inputs.iter().all(|i| match i {
                Input::Step(n) => placed.iter().any(|p| p.name.eq_ignore_ascii_case(n)),
                Input::Table { .. } => true,
            })
        });
        match ready {
            Some(i) => placed.push(waiting.remove(i)),
            None => {
                let mut stuck: Vec<String> = waiting.iter().map(|s| s.name.clone()).collect();
                stuck.sort();
                return Err(vec![Problem::new(
                    "transform_cycle",
                    "transforms",
                    format!("These steps read each other in a circle, so none of them can run first: {}.", stuck.join(", ")),
                    "Take one of them out of another's `inputs`, so each runs after the steps it reads.",
                )]);
            }
        }
    }
    Ok(Transforms { steps: placed })
}

/// Functions that read files or other systems, or say how DuckDB is set up. A step reads its inputs and nothing else.
const UNSAFE_FUNCTIONS: [&str; 30] = [
    "glob",
    "sniff_csv",
    "csv_scan",
    "parquet_scan",
    "parquet_metadata",
    "parquet_schema",
    "json_scan",
    "httpfs",
    "http_get",
    "http_post",
    "http_head",
    "delta_scan",
    "iceberg_scan",
    "iceberg_metadata",
    "iceberg_snapshots",
    "getenv",
    "current_setting",
    "duckdb_settings",
    "duckdb_secrets",
    "duckdb_extensions",
    "duckdb_databases",
    "load_aws_credentials",
    "query",
    "query_table",
    "which_secret",
    "system",
    "shell",
    "postgres_execute",
    "sqlite_scan",
    "mysql_execute",
];

/// Starts of function names that read from outside: `read_csv`, `read_parquet`, `postgres_scan` and their kind.
const UNSAFE_PREFIXES: [&str; 6] = ["read_", "postgres_", "mysql_", "sqlite_", "s3_", "azure_"];

/// Ends of function names that read from outside: anything `_scan` or `_attach`.
const UNSAFE_SUFFIXES: [&str; 3] = ["_scan", "_attach", "_query"];

/// Words that start a statement other than a SELECT, wherever they are.
const STATEMENTS: [&str; 22] = [
    "attach", "detach", "copy", "install", "load", "pragma", "set", "reset", "export", "import", "create", "drop", "alter", "insert", "update", "delete", "call", "use",
    "checkpoint", "vacuum", "truncate", "secret",
];

/// Whether a function's name is one a step may not call.
pub fn is_unsafe_function(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    UNSAFE_FUNCTIONS.contains(&name.as_str()) || UNSAFE_PREFIXES.iter().any(|p| name.starts_with(p)) || UNSAFE_SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// Why a step's SQL can't run, if it can't: more than one statement, a statement other than a SELECT, a function that
/// reads files or other systems, or text that names a file or an address, which DuckDB would read in place of a table.
/// The worker checks the parsed SQL again before it runs it, so this is the first of two checks.
pub fn unsafe_sql(sql: &str) -> Option<String> {
    let chars: Vec<char> = sql.chars().collect();
    let mut i = 0;
    let mut first: Option<String> = None;
    let mut ended = false;
    while i < chars.len() {
        let c = chars[i];
        if ended && !c.is_whitespace() {
            return Some("it holds more than one statement.".to_string());
        }
        match c {
            '-' if chars.get(i + 1) == Some(&'-') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
                continue;
            }
            '\'' => {
                let mut text = String::new();
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\'' {
                        if chars.get(i + 1) == Some(&'\'') {
                            text.push('\'');
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    text.push(chars[i]);
                    i += 1;
                }
                if names_a_place(&text) {
                    return Some(format!("'{text}' looks like a file or an address, and a step can't read one."));
                }
            }
            '"' => {
                i += 1;
                while i < chars.len() {
                    if chars[i] == '"' {
                        if chars.get(i + 1) == Some(&'"') {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                first.get_or_insert_with(String::new);
            }
            '$' => return Some("`$` isn't allowed in a step's SQL.".to_string()),
            ';' => ended = true,
            '(' => {
                first.get_or_insert_with(|| "(".to_string());
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect::<String>().to_ascii_lowercase();
                let mut j = i;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                let called = chars.get(j) == Some(&'(');
                if first.is_none() {
                    if !["select", "with", "from", "values"].contains(&word.as_str()) {
                        return Some(format!("it starts with `{word}`, and a step is a SELECT."));
                    }
                    first = Some(word.clone());
                }
                if STATEMENTS.contains(&word.as_str()) {
                    return Some(format!("`{word}` isn't part of a SELECT."));
                }
                if called && is_unsafe_function(&word) {
                    return Some(format!("`{word}` reads from outside its inputs."));
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    if first.is_none() {
        return Some("it's empty.".to_string());
    }
    None
}

/// Whether text in quotes names a file or an address: DuckDB reads `FROM 'orders.csv'` as the file.
fn names_a_place(text: &str) -> bool {
    let t = text.trim().to_ascii_lowercase();
    let file_ends = [".csv", ".tsv", ".parquet", ".json", ".jsonl", ".ndjson", ".txt", ".db", ".duckdb", ".sqlite", ".xlsx", ".gz", ".zst", ".arrow"];
    t.contains("://")
        || t.starts_with('/')
        || t.starts_with("\\\\")
        || t.starts_with('~')
        || t.starts_with("./")
        || t.starts_with("../")
        || (t.len() > 2 && t.as_bytes()[1] == b':' && (t.as_bytes()[2] == b'\\' || t.as_bytes()[2] == b'/'))
        || file_ends.iter().any(|e| t.ends_with(e))
        || t.contains('*') && t.contains('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources() -> Vec<String> {
        vec!["erp".to_string(), "crm".to_string()]
    }

    fn codes(text: &str) -> Vec<String> {
        parse(text, &sources()).err().unwrap_or_default().into_iter().map(|p| p.code).collect()
    }

    #[test]
    fn steps_run_after_what_they_read_whatever_order_they_are_written_in() {
        let t = parse(
            "transforms:
  - name: orders
    inputs: [erp.public.auf_k, order_values]
    sql: SELECT k.*, v.value_ct FROM erp.public.auf_k k LEFT JOIN order_values v USING (belnr)
  - name: order_values
    inputs: [erp.public.auf_p]
    sql: SELECT belnr, sum(mng * pr_ct) AS value_ct FROM erp.public.auf_p GROUP BY belnr
    checks:
      - unique: belnr
      - not_null: [belnr]
    materialize: view
",
            &sources(),
        )
        .unwrap();
        assert_eq!(t.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["order_values", "orders"]);
        assert!(!t.steps[0].table && t.steps[1].table);
        assert_eq!(t.steps[0].checks.iter().map(Check::label).collect::<Vec<_>>(), ["unique: belnr", "not_null: belnr"]);
        assert_eq!(t.tables()["erp"].iter().cloned().collect::<Vec<_>>(), ["public.auf_k", "public.auf_p"]);
        assert_eq!(t.after("order_values").into_iter().collect::<Vec<_>>(), ["orders"]);
    }

    #[test]
    fn a_cycle_is_refused_naming_its_steps() {
        let problems = parse(
            "transforms:
  - { name: a, inputs: [c], sql: SELECT * FROM c }
  - { name: b, inputs: [a], sql: SELECT * FROM a }
  - { name: c, inputs: [b], sql: SELECT * FROM b }
  - { name: d, inputs: [erp.public.x], sql: SELECT * FROM erp.public.x }
",
            &sources(),
        )
        .unwrap_err();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].code, "transform_cycle");
        assert!(problems[0].message.ends_with("a, b, c."), "{}", problems[0].message);
        assert_eq!(codes("transforms:\n  - { name: a, inputs: [a], sql: SELECT 1 }\n"), ["transform_cycle"]);
    }

    #[test]
    fn an_input_that_is_neither_a_source_table_nor_a_step_is_refused() {
        assert_eq!(codes("transforms:\n  - { name: a, inputs: [billing.v1.customers], sql: SELECT 1 }\n"), ["missing_input"]);
        assert_eq!(codes("transforms:\n  - { name: a, inputs: [nowhere], sql: SELECT 1 }\n"), ["missing_input"]);
        assert_eq!(codes("transforms:\n  - { name: a, inputs: [], sql: SELECT 1 }\n"), ["no_inputs"]);
        assert_eq!(codes("transforms:\n  - { name: a, inputs: [erp.a.b.c], sql: SELECT 1 }\n"), ["missing_input"]);
        assert_eq!(codes("transforms:\n  - { name: a, inputs: [erp.x], sql: SELECT 1 }\n  - { name: a, inputs: [erp.y], sql: SELECT 1 }\n"), ["duplicate_step"]);
        assert_eq!(parse("transforms: []\n", &["transforms".to_string()]).unwrap_err()[0].code, "reserved_name");
    }

    #[test]
    fn file_and_network_functions_and_other_statements_are_refused() {
        for sql in [
            "SELECT * FROM read_csv('/etc/passwd')",
            "SELECT * FROM read_csv_auto ('x.csv')",
            "SELECT * FROM read_parquet('raw/1/erp/public.auf_k.parquet')",
            "SELECT * FROM 'orders.csv'",
            "SELECT * FROM 'https://example.com/data.parquet'",
            "SELECT * FROM 's3://bucket/x'",
            "SELECT * FROM 'C:\\data\\x'",
            "SELECT * FROM glob('*')",
            "SELECT getenv('HOME')",
            "SELECT current_setting('allowed_paths')",
            "SELECT * FROM query('SELECT 1')",
            "SELECT * FROM postgres_scan('host=x', 'public', 't')",
            "SELECT * FROM sqlite_scan('x', 't')",
            "SELECT http_get('http://example.com')",
            "INSTALL httpfs",
            "LOAD httpfs",
            "ATTACH 'x.db' AS x",
            "COPY (SELECT 1) TO 'out.csv'",
            "SELECT 1; SELECT 2",
            "SELECT 1; DROP TABLE x",
            "WITH x AS (SELECT 1) SELECT * FROM x; SET enable_external_access = true",
            "PRAGMA version",
            "CREATE TABLE x AS SELECT 1",
            "SELECT $$x$$",
            "SELECT * FROM read_json_auto('x') -- just a comment",
        ] {
            assert!(unsafe_sql(sql).is_some(), "{sql} should be refused");
            let yaml = format!("transforms:\n  - name: a\n    inputs: [erp.public.x]\n    sql: \"{}\"\n", sql.replace('\\', "\\\\"));
            assert_eq!(codes(&yaml), ["unsafe_sql"], "{sql}");
        }
        for sql in [
            "SELECT * FROM erp.public.auf_k",
            "select trim(name) AS name, lower(domain) AS domain, 'read_csv(' AS said FROM crm.public.accounts WHERE deleted IS NOT TRUE;",
            "WITH v AS (SELECT belnr, sum(mng) AS n FROM erp.public.auf_p GROUP BY 1) SELECT * FROM v",
            "SELECT \"update\", \"read_count\" FROM erp.public.x -- update",
            "FROM erp.public.x SELECT *",
            "SELECT read_count, regexp_replace(name, '\\s+', ' ') AS name FROM erp.public.x",
        ] {
            assert_eq!(unsafe_sql(sql), None, "{sql} should run");
        }
    }

    #[test]
    fn checks_name_their_columns() {
        assert_eq!(codes("transforms:\n  - { name: a, inputs: [erp.x], sql: SELECT 1, checks: [not_null] }\n"), ["bad_check"]);
        assert_eq!(codes("transforms:\n  - { name: a, inputs: [erp.x], sql: SELECT 1, checks: [{ positive: n }] }\n"), ["bad_check"]);
        let t = parse("transforms:\n  - { name: a, inputs: [erp.x], sql: SELECT 1, checks: [{ unique: [a, b] }] }\n", &sources()).unwrap();
        assert_eq!(t.steps[0].checks[0], Check { kind: CheckKind::Unique, columns: vec!["a".into(), "b".into()] });
    }

    /// A step reading a source kept at `confidential` can't fill an `internal` type, through however many steps, unless
    /// the step releases what it makes; a binding naming another source doesn't hide it (P39's second gate).
    #[test]
    fn a_step_fills_nothing_below_the_floor_of_what_it_reads_unless_it_releases_it() {
        let ontology = r#"
language: "0.2"
levels: [public, internal, confidential]
object_types:
  Team:
    meaning: "A team."
    title: name
    properties:
      name: { type: string, meaning: "Its name." }
      payroll: { type: decimal, meaning: "What it's paid." }
    security:
      read: { level: internal }
      properties:
        payroll: { level: confidential }
"#;
        let bindings = r#"
language: "0.2"
sources:
  erp: { connector: postgres }
  hr: { connector: postgres, security: { level: confidential } }
bindings:
  - object_type: Team
    source: erp
    query: "SELECT * FROM transforms.teams"
    source_key: id
    columns:
      name: name
      payroll: payroll
"#;
        let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: ontology.into(), bindings: Some(bindings.into()), connectors: Vec::new() }).unwrap_or_else(|o| panic!("{:#?}", o.errors));
        let (ont, bound) = (&compiled.ontology, compiled.bindings.as_ref().unwrap());
        let steps = |release: &str| {
            let text = format!("transforms:
  - {{ name: pay, inputs: [hr.public.salaries], sql: \"SELECT team AS id, sum(salary) AS payroll FROM hr.public.salaries GROUP BY team\"{release} }}
  - {{ name: teams, inputs: [erp.public.teams, pay], sql: \"SELECT * FROM erp.public.teams JOIN pay USING (id)\" }}
");
            parse(&text, &["erp".to_string(), "hr".to_string()]).unwrap()
        };
        let problems = below_floor(ont, bound, &steps(""));
        assert_eq!(problems.len(), 1, "the name, read at internal, is below hr's floor; the payroll isn't: {problems:?}");
        assert!(problems[0].contains("Team's `name`") && problems[0].contains("the source `hr`") && problems[0].contains("release: internal"), "{problems:?}");
        assert_eq!(below_floor(ont, bound, &steps(", release: internal")), Vec::<String>::new(), "a total released to internal may fill it");
        let still = below_floor(ont, bound, &steps(", release: public"));
        assert_eq!(still, Vec::<String>::new());
        // However a query writes the step, it's found, and so is one only a column's own SQL reads.
        for query in ["transforms.\\\"teams\\\"", "\\\"Transforms\\\".main . TEAMS t"] {
            let bindings = bindings.replace("transforms.teams", query);
            let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: ontology.into(), bindings: Some(bindings), connectors: Vec::new() }).unwrap_or_else(|o| panic!("{:#?}", o.errors));
            assert_eq!(below_floor(&compiled.ontology, compiled.bindings.as_ref().unwrap(), &steps("")).len(), 1, "{query}");
        }
    }

    #[test]
    fn the_steps_a_query_reads_are_found_however_its_written() {
        let read = |sql: &str| steps_read(sql).into_iter().collect::<Vec<_>>().join(" ");
        for sql in [
            "SELECT * FROM transforms.pay",
            "SELECT * FROM transforms.\"pay\"",
            "SELECT * FROM \"TRANSFORMS\".\"Pay\"",
            "SELECT * FROM transforms . pay",
            "SELECT * FROM transforms/* a /* deeper */ note */./**/pay",
            "SELECT * FROM transforms -- a note\r.pay",
            "SELECT '--', (SELECT max(id) FROM transforms.pay)",
            "SELECT '/*', 'it''s', (SELECT max(id) FROM transforms.pay), '*/'",
            "SELECT E'\\'', (SELECT max(id) FROM transforms.pay), ''",
            "SELECT $$'$$, $a$'$$$a$, (SELECT max(id) FROM transforms.pay), ''",
        ] {
            assert_eq!(read(sql), "pay", "{sql}");
        }
        assert_eq!(read("SELECT * FROM transforms.main.pay"), "main pay");
        assert_eq!(read("SELECT transforms.pay.id FROM transforms.pay, \"transforms\".teams"), "id pay teams");
        // Another source's schema, a table or a column called that, a string and a comment.
        for sql in ["SELECT * FROM erp.transforms.pay", "SELECT my_transforms.pay", "SELECT 'transforms.pay' -- transforms.pay", "SELECT transforms, pay", "SELECT \"transforms.pay\"", "SELECT 1.5"] {
            assert_eq!(read(sql), "", "{sql}");
        }
    }
}
