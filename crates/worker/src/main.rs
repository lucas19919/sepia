//! The worker's commands. `sync` prints a line of JSON: `ok`, and the numbers or `errors`, each with a `path` and a
//! `fix`. The engine runs `open-file`, `extract-file` and `render-document` itself. Each `--store` is a Postgres
//! connection.

mod check;
mod duplicates;
mod filing;
mod matches;
mod facts;
mod mentions;
mod identity;
mod inbox;
mod lake;
mod logins;
mod modeller;
mod onboard;
mod outbox;
mod stopping;
mod profile;
mod public;
mod push;
mod reading;
mod scans;
mod source;
mod staging;
mod store;
mod transform;
mod webhook;

use sepia_schema::changes::{Changes, Mark};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct Problem {
    pub code: String,
    pub path: String,
    pub message: String,
    pub fix: String,
    /// The source it's about, when the rest can sync without it.
    pub source: Option<String>,
}

impl Problem {
    pub fn new(code: &str, path: &str, message: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { code: code.into(), path: path.into(), message: message.into(), fix: fix.into(), source: None }
    }

    /// Says which source it's about, so that source is skipped and the others still sync.
    pub fn from_source(mut self, source: &str) -> Self {
        self.source = Some(source.to_string());
        self
    }

    fn to_json(&self) -> Value {
        let mut out = json!({ "code": self.code, "path": self.path, "message": self.message, "fix": self.fix });
        if let Some(source) = &self.source {
            out["source"] = json!(source);
        }
        out
    }
}

/// Names one sync's raw files.
pub struct Stamp(pub String);

fn failed(problems: &[Problem]) -> ExitCode {
    let errors: Vec<Value> = problems.iter().map(Problem::to_json).collect();
    println!("{}", json!({ "ok": false, "errors": errors }));
    ExitCode::FAILURE
}

struct Args {
    command: String,
    once: bool,
    model: PathBuf,
    raw: PathBuf,
    store: String,
    connectors: PathBuf,
    python: Vec<String>,
    /// The sources this sync reads, from `--only`. Without it, every source is read.
    only: Option<Vec<String>>,
}

fn parse_args() -> Option<Args> {
    let mut args = std::env::args().skip(1);
    let command = args.next()?;
    if command != "sync" && command != "outbox" {
        return None;
    }
    let model = PathBuf::from(args.next()?);
    let mut once = false;
    let mut raw = PathBuf::from("data/raw");
    let mut store = std::env::var("SEPIA_STORE").ok();
    let mut connectors = PathBuf::from("connectors");
    let mut python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
    let mut only = None;
    while let Some(flag) = args.next() {
        if flag == "--once" && command == "outbox" {
            once = true;
            continue;
        }
        let value = args.next()?;
        match flag.as_str() {
            "--raw" => raw = PathBuf::from(value),
            "--store" => store = Some(value),
            "--connectors" => connectors = PathBuf::from(value),
            "--python" => python = value,
            "--only" if command == "sync" => only = Some(value.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()),
            _ => return None,
        }
    }
    Some(Args {
        command,
        once,
        model,
        raw,
        store: store?,
        connectors,
        python: python.split_whitespace().map(str::to_string).collect(),
        only,
    })
}

/// A Postgres source turns its timestamps into UTC as they're read, whatever zone it's in. The other connectors
/// read services that already give UTC, so a zone on one of them stops here instead of loading wrong times.
pub fn zones_are_supported(bindings: &sepia_ontology::model::Bindings) -> Result<(), Vec<Problem>> {
    for (name, source) in &bindings.sources {
        if let Some(zone) = source.timezone.as_deref().filter(|z| !z.eq_ignore_ascii_case("UTC"))
            && source.connector != "postgres"
        {
            return Err(vec![Problem::new(
                "timezone_not_supported",
                &format!("sources.{name}.timezone"),
                format!("`{name}` is in {zone}, but the {} connector only reads UTC.", source.connector),
                "Set `timezone: UTC`, since this service gives its times in UTC.",
            )]);
        }
    }
    Ok(())
}

/// What a load gave: its numbers, the sources left out because their bindings no longer run against them, what
/// the model's staged transforms did, and the `(column, type)` schema of every read source table.
pub struct Loaded {
    pub stats: Value,
    pub failed: indexmap::IndexMap<String, Vec<Problem>>,
    pub steps: staging::Ran,
    pub table_schemas: Vec<((String, String), Vec<(String, String)>)>,
}

/// The types whose rows can become one record: those with an `identity`, or read by several bindings.
fn merging_types(compiled: &sepia_ontology::Compiled, bindings: &sepia_ontology::model::Bindings) -> Vec<String> {
    compiled
        .ontology
        .object_types
        .iter()
        .filter(|(ty, t)| !t.identity.is_empty() || bindings.bindings.iter().filter(|b| &b.object_type == *ty).count() > 1)
        .map(|(ty, _)| ty.clone())
        .collect()
}

/// Checks tables that have been read, and loads what's good. A sync and a trial of a draft both end here. Sources in
/// `skipped` aren't read, so what came from them stays as it is. With `skip_failing`, a source whose bindings don't
/// run is skipped too, and the rest load. A trial stops instead, so the draft gets fixed. The model's staged transforms,
/// if it has any, run first, and a binding that reads one that was held isn't read either.
#[allow(clippy::too_many_arguments)]
pub fn load_tables(
    client: &mut postgres::Client,
    compiled: &sepia_ontology::Compiled,
    bindings: &sepia_ontology::model::Bindings,
    tables: &[source::Table],
    raw_path: &str,
    partial: &std::collections::HashSet<String>,
    skipped: &std::collections::HashSet<String>,
    skip_failing: bool,
    transforms: Option<&sepia_schema::transforms::Transforms>,
) -> Result<Loaded, Vec<Problem>> {
    let internal = |e: &dyn std::fmt::Display| vec![Problem::new("worker_failed", "worker", format!("The worker failed: {e}"), "This is a bug in the worker. Report it.")];
    let merging = merging_types(compiled, bindings);
    let mut skipped = skipped.clone();
    let mut failed: indexmap::IndexMap<String, Vec<Problem>> = indexmap::IndexMap::new();
    let last = if transforms.is_some() { staging::last_inputs(client) } else { std::collections::HashMap::new() };
    loop {
        let db = duckdb::Connection::open_in_memory().map_err(|e| internal(&e))?;
        let read: Vec<source::Table> = tables.iter().filter(|t| !skipped.contains(&t.source)).cloned().collect();
        transform::attach(&db, &read, transforms.is_some()).map_err(|e| internal(&e))?;
        let steps = match transforms {
            Some(t) => staging::run(&db, t, &read, &last)?,
            None => staging::Ran::default(),
        };
        // A binding that reads a held step isn't read, so its type keeps its last good rows. Its records' source is
        // then counted as not read, as it would be if the source hadn't been: for the records the store already has,
        // and for a type that's loaded from its other bindings, so they aren't marked as gone.
        let mut unread = skipped.clone();
        unread.extend(steps.markers());
        let held: Vec<&sepia_ontology::model::Binding> = bindings.bindings.iter().filter(|b| !transform::unread(b, &skipped) && transform::unread(b, &unread)).collect();
        let mut known_unread: std::collections::BTreeSet<String> = unread.iter().cloned().collect();
        let mut store_unread: std::collections::BTreeSet<String> = skipped.iter().cloned().collect();
        for b in &held {
            known_unread.extend(b.read_sources());
            known_unread.insert(b.record_source());
            if bindings.bindings.iter().any(|o| o.object_type == b.object_type && !transform::unread(o, &unread)) {
                store_unread.extend(b.read_sources());
                store_unread.insert(b.record_source());
            }
        }
        let known_list: Vec<String> = known_unread.into_iter().collect();
        let skipped_list: Vec<String> = store_unread.into_iter().collect();
        let held_needs = transform::held_needs(&compiled.ontology, bindings, &unread);
        let owned: Vec<String> = held_needs.iter().map(|(ty, _)| ty.clone()).filter(|ty| transform::owned(bindings, ty)).collect();
        let known = store::load_known(client, &compiled.ontology, &merging, &held_needs, &owned, &known_list).map_err(|e| internal(&e))?;
        let mut staged = match transform::run(&db, &compiled.ontology, bindings, &known, &unread) {
            Ok(staged) => staged,
            Err(problems) => {
                // A binding that doesn't run says which source it reads. Without one, or in a trial, it stops here.
                if !skip_failing || problems.iter().any(|p| p.source.is_none()) {
                    return Err(problems);
                }
                for p in problems {
                    let source = p.source.clone().unwrap_or_default();
                    skipped.insert(source.clone());
                    failed.entry(source).or_default().push(p);
                }
                if tables.iter().all(|t| skipped.contains(&t.source)) {
                    return Err(failed.into_values().flatten().collect());
                }
                continue;
            }
        };
        for stage in &mut staged.stages {
            stage.partial = partial.contains(&stage.ty);
        }
        let stats = store::load(client, &db, compiled, &staged, raw_path, &skipped_list)
            .map_err(|e| vec![Problem::new("load_failed", "store", format!("The load failed, and nothing changed: {e}"), "Read the message. A failed load leaves the store as it was.")])?;
        let mut table_schemas = Vec::new();
        for t in &read {
            let rel = format!("{}.{}.{}", transform::quote_ident(&t.source), transform::quote_ident(&t.schema), transform::quote_ident(&t.name));
            if let Ok(mut stmt) = db.prepare(&format!("DESCRIBE SELECT * FROM {rel}"))
                && let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            {
                let cols: Vec<(String, String)> = rows.filter_map(Result::ok).collect();
                if !cols.is_empty() {
                    table_schemas.push((source::read_key(&t.source, &format!("{}.{}", t.schema, t.name)), cols));
                }
            }
        }
        return Ok(Loaded { stats, failed, steps, table_schemas });
    }
}

/// The model's staged transforms, read from its folder and checked against the sources its bindings declare.
pub fn read_transforms(dir: &std::path::Path, bindings: &sepia_ontology::model::Bindings) -> Result<Option<sepia_schema::transforms::Transforms>, Vec<Problem>> {
    let sources: Vec<String> = bindings.sources.keys().cloned().collect();
    sepia_schema::transforms::read(dir, &sources).map_err(|problems| problems.into_iter().map(|p| Problem::new(&p.code, &format!("transforms.yaml: {}", p.path), p.message, p.fix)).collect())
}

/// What one sync did with each source: read it, left it out because it failed, or didn't read it because it wasn't due.
fn source_report(bindings: &sepia_ontology::model::Bindings, tables: &[source::Table], failed: &indexmap::IndexMap<String, Vec<Problem>>, due: &dyn Fn(&str) -> bool) -> Value {
    let mut out = serde_json::Map::new();
    for name in bindings.sources.keys() {
        let entry = if let Some(problems) = failed.get(name) {
            json!({ "state": "failed", "problems": problems.iter().map(Problem::to_json).collect::<Vec<_>>() })
        } else if !due(name) {
            json!({ "state": "not_due" })
        } else {
            let read: Vec<&source::Table> = tables.iter().filter(|t| &t.source == name).collect();
            json!({ "state": "read", "tables": read.len(), "rows": read.iter().map(|t| t.rows).sum::<u64>() })
        };
        out.insert(name.clone(), entry);
    }
    Value::Object(out)
}

fn sync(args: &Args) -> Result<(Value, Vec<Problem>), Vec<Problem>> {
    let one = |code: &str, path: &str, message: String, fix: &str| vec![Problem::new(code, path, message, fix)];
    let inputs = sepia_ontology::read_dir(&args.model)
        .map_err(|e| one("cannot_read", &args.model.display().to_string(), format!("Can't read the model: {e}"), "Point at a folder holding ontology.yaml."))?;
    let compiled = sepia_ontology::compile_full(&inputs).map_err(|outcome| {
        outcome.errors.iter().map(|d| Problem::new(&d.code, &d.path, d.message.clone(), d.fix.clone())).collect::<Vec<_>>()
    })?;
    let Some(bindings) = &compiled.bindings else {
        return Err(one("no_bindings", "bindings.yaml", "There's no bindings.yaml, so there's nothing to sync.".to_string(), "Add bindings.yaml."));
    };
    zones_are_supported(bindings)?;
    let transforms = read_transforms(&args.model, bindings)?;
    if let Some(only) = &args.only
        && let Some(unknown) = only.iter().find(|s| !bindings.sources.contains_key(*s))
    {
        let names = bindings.sources.keys().cloned().collect::<Vec<_>>().join(", ");
        return Err(one("unknown_source", "--only", format!("The model reads no source called `{unknown}`."), &format!("Name one of: {names}.")));
    }
    let due = |source: &str| args.only.as_ref().is_none_or(|only| only.iter().any(|s| s == source));
    let mut client = sepia_schema::connect_store(&args.store).map_err(|e| one("store_unreachable", "store", e.message().to_string(), e.fix()))?;
    let internal = |e: &dyn std::fmt::Display| vec![Problem::new("worker_failed", "worker", format!("The worker failed: {e}"), "This is a bug in the worker. Report it.")];
    // Only one sync at a time, from here on, because this one is about to read what the last one left.
    client.batch_execute("SELECT pg_advisory_lock(7364921);").map_err(|e| internal(&e))?;
    sepia_schema::ensure_system_tables(&mut client).map_err(|e| vec![Problem::new("store_not_upgraded", "store", e.message(), e.fix())])?;
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let stamp = Stamp(format!("{millis}"));
    let _files = SyncFiles::begin(&args.raw, &stamp, millis);
    let connectors = source::Connectors::new(args.python.clone(), args.connectors.clone(), Some(args.model.join("connectors")));
    // A table bound incrementally is read by what changed since its last read, and whole every `full_every` syncs.
    let marks = store::read_marks(&mut client).map_err(|e| internal(&e))?;
    let mut reads = std::collections::HashMap::new();
    // A query can't be built from part of a table, so a table a query reads is read whole, even when another binding
    // reads it by what changed.
    let mut read_whole = Vec::new();
    for binding in &bindings.bindings {
        let (Some(from), Some(incremental)) = (binding.from.as_deref(), &binding.incremental) else { continue };
        let Some((source, entity)) = from.split_once('.') else { continue };
        let key = source::read_key(source, entity);
        let queried: Vec<&str> = bindings
            .bindings
            .iter()
            .filter(|b| source::query_tables(b).iter().any(|(s, t)| source::read_key(s, t) == key))
            .map(|b| b.object_type.as_str())
            .collect();
        let since = marks
            .get(&key)
            .filter(|m| m.column == incremental.column && m.reads_since_full + 1 < incremental.full_every)
            .and_then(|m| m.high_water.clone())
            .filter(|_| queried.is_empty());
        // A staged transform reads its tables whole too, since it can't be built from part of one either.
        let stepped: Vec<&str> = transforms
            .iter()
            .flat_map(|t| &t.steps)
            .filter(|s| s.inputs.iter().any(|i| matches!(i, sepia_schema::transforms::Input::Table { source: s, table: t } if source::read_key(s, t) == key)))
            .map(|s| s.name.as_str())
            .collect();
        let since = since.filter(|_| stepped.is_empty());
        if !queried.is_empty() {
            read_whole.push(json!({ "table": from, "because": format!("The query of {} reads it too, and a query can't be built from part of a table, so it's read whole.", queried.join(" and ")) }));
        } else if !stepped.is_empty() {
            read_whole.push(json!({ "table": from, "because": format!("The staged transform {} reads it too, and a transform can't be built from part of a table, so it's read whole.", stepped.join(" and ")) }));
        }
        reads.insert(key, source::Read { column: incremental.column.clone(), since });
    }
    let extracted = source::extract(&connectors, bindings, &args.raw, &stamp, &reads, &due, transforms.as_ref());
    let mut failed = extracted.failed;
    let tables = extracted.tables;
    // With nothing read, there's nothing to load. Each source's failure is still kept on the record.
    let read_sources: Vec<String> = bindings.sources.keys().filter(|s| due(s) && !failed.contains_key(*s)).cloned().collect();
    if tables.is_empty() {
        let _ = store::save_source_states(&mut client, None, &[], &failed);
        let problems: Vec<Problem> = failed.into_values().flatten().collect();
        if problems.is_empty() {
            return Err(one("nothing_to_read", "bindings.yaml", "No binding reads a source that's due, so there's nothing to sync.".to_string(), "Sync without --only, or name a source the bindings read."));
        }
        return Err(problems);
    }
    // A type that came from a table read by what changed only saw some of its records.
    let partial: std::collections::HashSet<String> = bindings
        .bindings
        .iter()
        .filter(|b| {
            b.from.as_deref().and_then(|f| f.split_once('.')).is_some_and(|(source, entity)| {
                tables.iter().any(|t| t.changes_only && source::read_key(&t.source, &format!("{}.{}", t.schema, t.name)) == source::read_key(source, entity))
            })
        })
        .map(|b| b.object_type.clone())
        .collect();
    let skipped: std::collections::HashSet<String> = bindings.sources.keys().filter(|s| !read_sources.contains(*s)).cloned().collect();
    let raw_path = args.raw.join(&stamp.0).to_string_lossy().to_string();
    let loaded = match load_tables(&mut client, &compiled, bindings, &tables, &raw_path, &partial, &skipped, true, transforms.as_ref()) {
        Ok(loaded) => loaded,
        Err(problems) => {
            for p in &problems {
                if let Some(source) = p.source.as_ref().filter(|s| bindings.sources.contains_key(*s)) {
                    failed.entry(source.clone()).or_default().push(p.clone());
                }
            }
            let _ = store::save_source_states(&mut client, None, &[], &failed);
            return Err(problems);
        }
    };
    failed.extend(loaded.failed);
    // What each staged transform did, kept for the lineage and written on the sync that loaded after it.
    let steps = loaded.steps;
    if transforms.is_some() {
        let ids = staging::keep(&mut client, &steps);
        if let Some(sync) = loaded.stats["sync"].as_i64() {
            staging::loaded_by(&mut client, &ids, sync);
        }
    }
    // A binding over several sources that failed on its own is reported with the sync, not as a source's failure,
    // because its sources were read.
    let joins_failed: indexmap::IndexMap<String, Vec<Problem>> = failed.iter().filter(|(name, _)| !bindings.sources.contains_key(*name)).map(|(n, p)| (n.clone(), p.clone())).collect();
    failed.retain(|name, _| bindings.sources.contains_key(name));
    let mut stats = loaded.stats;
    let tables: Vec<source::Table> = tables.into_iter().filter(|t| !failed.contains_key(&t.source)).collect();
    store::save_marks(&mut client, &reads, &tables).map_err(|e| internal(&e))?;
    let table_schemas: Vec<_> = loaded.table_schemas.into_iter().filter(|((s, _), _)| !failed.contains_key(s)).collect();
    let schema_drift = store::save_schema_drift(&mut client, &table_schemas).map_err(|e| internal(&e))?;
    let read_now: Vec<(String, u64)> = read_sources
        .into_iter()
        .filter(|s| !failed.contains_key(s))
        .map(|s| {
            let rows = tables.iter().filter(|t| t.source == s).map(|t| t.rows).sum();
            (s, rows)
        })
        .collect();
    store::save_source_states(&mut client, stats["sync"].as_i64(), &read_now, &failed).map_err(|e| internal(&e))?;
    stats["changes_only"] = json!(tables.iter().filter(|t| t.changes_only).map(|t| format!("{}.{}.{}", t.source, t.schema, t.name)).collect::<Vec<_>>());
    if schema_drift.as_object().is_some_and(|m| !m.is_empty()) {
        stats["schema_drift"] = schema_drift;
    }
    // A cursor its system no longer knew was read whole instead, and is said, so a person sees why a sync took longer.
    let expired: Vec<String> = tables.iter().filter(|t| t.expired).map(|t| format!("{}.{}.{}", t.source, t.schema, t.name)).collect();
    if !expired.is_empty() {
        stats["cursors_expired"] = json!(expired);
    }
    let rows: u64 = tables.iter().map(|t| t.rows).sum();
    stats["source_rows"] = json!(rows);
    // Each table's rows, for the lineage, and what each step did. Counts and names, never a row's values.
    stats["tables"] = json!(tables.iter().map(|t| (format!("{}.{}.{}", t.source, t.schema, t.name), json!(t.rows))).collect::<serde_json::Map<String, Value>>());
    if transforms.is_some() {
        stats["transforms"] = steps.summary();
    }
    if let Some(sync) = stats["sync"].as_i64() {
        let mut more = json!({ "tables": stats["tables"], "transforms": stats["transforms"] });
        if !stats["schema_drift"].is_null() {
            more["schema_drift"] = stats["schema_drift"].clone();
        }
        if let Err(e) = client.execute("UPDATE sepia.syncs SET stats = COALESCE(stats, '{}'::jsonb) || $2 WHERE id = $1", &[&sync, &more]) {
            eprintln!("The sync's tables and steps couldn't be kept with it: {e}");
        }
    }
    stats["sources"] = source_report(bindings, &tables, &failed, &due);
    stats["joins"] = join_report(bindings, &failed, &joins_failed, &due);
    if !read_whole.is_empty() {
        stats["read_whole"] = json!(read_whole);
    }
    // What was loaded stands either way, and the next sync catches the index and the flags up. Where the last sync left
    // both up to date, only what changed since is looked at again.
    let now = Mark::now(&mut client).map_err(|e| internal(&e))?;
    let changes = match Mark::kept(&mut client, &compiled.version, stats["sync"].as_i64()).map_err(|e| internal(&e))? {
        Some(mark) => Some(Changes::since(&mut client, &mark).map_err(|e| internal(&e))?),
        None => None,
    };
    stats["search"] = match sepia_search::index::update_for(&mut client, &compiled, changes.as_ref()) {
        Ok(result) => result,
        Err(e) => json!({ "problem": format!("The search index wasn't updated: {e}") }),
    };
    stats["flags"] = outbox::refresh_flags(&mut client, &compiled, changes.as_ref());
    if let Some(sync) = stats["sync"].as_i64()
        && stats["flags"]["problem"].is_null()
        && stats["search"]["entries_changed"].is_number()
    {
        now.keep(&mut client, sync).map_err(|e| internal(&e))?;
    }
    // Possible duplicates, for people to review in Decisions, worked out after the sync has landed.
    let sync_id = stats["sync"].as_i64();
    stats["duplicates"] = duplicates::suggest(&mut client, &compiled, &merging_types(&compiled, bindings), sync_id);
    // And possible matches across types, such as a list entry and the company it may be about.
    stats["matches"] = matches::suggest(&mut client, &compiled, bindings, sync_id);
    Ok((stats, failed.into_values().chain(joins_failed.into_values()).flatten().collect()))
}

/// The folder a sync's connectors write the tables they read to. It holds the sources' own rows, whatever their level, and
/// nothing reads it once the sync has loaded, so it goes when the sync ends, however it ended.
struct SyncFiles(PathBuf);

/// How long ago a sync's folder must have been started before another sync clears it: longer than any sync runs, since
/// two installs may share the folder these are in.
const LEFT_BEHIND_MS: u128 = 24 * 60 * 60 * 1000;

impl SyncFiles {
    /// Also clears what syncs that were killed left behind, and those of the versions that kept every sync's files.
    fn begin(raw: &std::path::Path, stamp: &Stamp, now: u128) -> Self {
        for entry in std::fs::read_dir(raw).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let started = name.to_str().filter(|n| n.len() == stamp.0.len()).and_then(|n| n.parse::<u128>().ok());
            if started.is_some_and(|started| started + LEFT_BEHIND_MS < now) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        SyncFiles(raw.join(&stamp.0))
    }
}

impl Drop for SyncFiles {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("The files this sync read are still in {}: {e}. Delete that folder.", self.0.display());
        }
    }
}

/// What became of each binding over several sources: it ran, or it was held, because one of its sources wasn't read or
/// it didn't run itself, so its records kept their last values. Each source's line shows the joins it's part of.
fn join_report(
    bindings: &sepia_ontology::model::Bindings,
    failed: &indexmap::IndexMap<String, Vec<Problem>>,
    joins_failed: &indexmap::IndexMap<String, Vec<Problem>>,
    due: &dyn Fn(&str) -> bool,
) -> Value {
    let mut out = Vec::new();
    for binding in bindings.bindings.iter().filter(|b| b.joins_sources()) {
        let sources = binding.read_sources();
        let failing: Vec<&String> = sources.iter().filter(|s| failed.contains_key(*s)).collect();
        let not_due: Vec<&String> = sources.iter().filter(|s| !due(s)).collect();
        let own = joins_failed.get(&binding.record_source()).filter(|p| p.iter().any(|p| p.path == format!("bindings: {}", binding.object_type)));
        let entry = if !failing.is_empty() {
            json!({ "state": "held", "because": failing, "why": "failed" })
        } else if !not_due.is_empty() {
            json!({ "state": "held", "because": not_due, "why": "not_due" })
        } else if let Some(problems) = own {
            json!({ "state": "failed", "problems": problems.iter().map(Problem::to_json).collect::<Vec<_>>() })
        } else {
            json!({ "state": "read" })
        };
        let mut entry = entry;
        entry["type"] = json!(binding.object_type);
        entry["sources"] = json!(sources);
        out.push(entry);
    }
    Value::Array(out)
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("onboard") {
        return match onboard::cli(std::env::args().skip(2).collect()) {
            Some(Ok(result)) => {
                println!("{}", json!({ "ok": true, "onboard": result }));
                ExitCode::SUCCESS
            }
            Some(Err(problems)) => failed(&problems),
            None => {
                eprintln!("{}", onboard::USAGE);
                ExitCode::from(2)
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("check-source") {
        return match check::cli(std::env::args().skip(2).collect()) {
            Some(Ok(result)) => {
                println!("{}", json!({ "ok": true, "check": result }));
                ExitCode::SUCCESS
            }
            Some(Err(problems)) => failed(&problems),
            None => {
                eprintln!("{}", check::USAGE);
                ExitCode::from(2)
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("extract-file") {
        return match filing::extract_cli(std::env::args().skip(2).collect()) {
            Some(result) => {
                println!("{result}");
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("{}", filing::USAGE);
                ExitCode::from(2)
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("render-document") {
        return match filing::render_cli(std::env::args().skip(2).collect()) {
            Some(result) => {
                println!("{result}");
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("{}", filing::USAGE);
                ExitCode::from(2)
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("open-file") {
        return match lake::cli(std::env::args().skip(2).collect()) {
            Some(Ok(result)) => {
                println!("{}", json!({ "ok": true, "open": result }));
                ExitCode::SUCCESS
            }
            Some(Err(problems)) => failed(&problems),
            None => {
                eprintln!("{}", lake::USAGE);
                ExitCode::from(2)
            }
        };
    }
    let Some(args) = parse_args() else {
        eprintln!("usage:
  sepia-worker sync MODEL_DIR --store CONNECTION [--only SOURCE,...] [--raw DIR] [--connectors DIR] [--python COMMAND]
  sepia-worker outbox MODEL_DIR --store CONNECTION [--once] [--connectors DIR] [--python COMMAND]
{}
{}
{}
{}", onboard::USAGE, check::USAGE, lake::USAGE, filing::USAGE);
        return ExitCode::from(2);
    };
    logins::use_store(&args.store);
    if args.command == "outbox" {
        stopping::on_sigterm();
        return match outbox::run(&args) {
            Ok(stats) => {
                println!("{}", json!({ "ok": true, "outbox": stats }));
                ExitCode::SUCCESS
            }
            Err(problems) => failed(&problems),
        };
    }
    let started = SystemTime::now();
    let done = sync(&args);
    // A source that failed is reported beside what the others loaded, so the pipeline shows which one it was.
    let verdict = match &done {
        Ok((stats, problems)) if problems.is_empty() => json!({ "ok": true, "sync": stats }),
        Ok((stats, problems)) => json!({ "ok": true, "sync": stats, "errors": problems.iter().map(Problem::to_json).collect::<Vec<_>>() }),
        Err(problems) => json!({ "ok": false, "errors": problems.iter().map(Problem::to_json).collect::<Vec<_>>() }),
    };
    keep_the_run(&args.store, started, &verdict);
    println!("{verdict}");
    if done.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Keeps a sync started from the command line as a run, the way the manager keeps the ones it starts, so the pipeline
/// shows it, and a sync that stopped can be fixed from there. The manager says when it's keeping the run itself. If
/// the store can't be reached, there's nowhere to keep it, and the verdict says why anyway.
fn keep_the_run(store: &str, started: SystemTime, verdict: &Value) {
    if std::env::var_os("SEPIA_PIPELINE_RUN").is_some() {
        return;
    }
    let Ok(mut client) = postgres::Client::connect(store, postgres::NoTls) else { return };
    if sepia_schema::ensure_system_tables(&mut client).is_err() {
        return;
    }
    let seconds = started.duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let _ = client.execute(
        "INSERT INTO sepia.pipeline_runs (kind, started_by, started_at, finished_at, ok, result) VALUES ('sync', 'the command line', to_timestamp($1), now(), $2, $3)",
        &[&seconds, &(verdict["ok"] == true), verdict],
    );
}
