//! The ontology and pipeline manager, for data managers to work with what fails. It shows the live model, each sync
//! and what it found, and the rows waiting in quarantine, and it runs onboarding from the browser. The worker does the
//! work in its own process, exactly as from the command line, and each long run is kept so its outcome can be read
//! afterwards. Failed rows, profiles and whole drafts can hold anything a source does, at any level, so only someone
//! cleared for everything the live model has sees them here. Every call is on the record.
//!
//! Changes to the model are for whoever looks after the model, which their role says by giving them
//! Build, at their own clearance: they read a change through the engine's `change` tool, part by part, approve only the
//! parts they're cleared for, publish, and roll back. Letting a model see values, or choosing which model drafts, is
//! still for someone cleared for everything, because the values nobody has classified count as the highest level.

use crate::{Actor, Engine};
use postgres::{Client, NoTls};
use sepia_schema::table;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// How long a run can go unfinished before it counts as stopped with the server.
const LONGEST_RUN_HOURS: i32 = 3;

/// How to start the worker here.
#[derive(Clone)]
pub struct Worker {
    pub program: PathBuf,
    /// The command that runs Python, for the connectors.
    pub python: Option<String>,
    pub store: String,
    /// The live model's folder, which publishing writes and a sync reads.
    pub model_dir: PathBuf,
}

impl Worker {
    /// Runs one worker command to its end, and returns the line of JSON it printed.
    fn run(&self, args: &[String]) -> Value {
        self.run_kept_as(args, None)
    }

    /// The same, for a run the manager keeps itself, so a sync doesn't keep itself a second time.
    fn run_kept_as(&self, args: &[String], run: Option<i64>) -> Value {
        self.run_given(args, run, None)
    }

    /// The same, with `input` on its stdin, such as a profile that's too long to be an argument.
    fn run_given(&self, args: &[String], run: Option<i64>, input: Option<&str>) -> Value {
        self.run_given_env(args, run, input, None)
    }

    /// Fetches one file a data lake lists, `path` within the source's bucket, and reads its text. Only the worker opens
    /// a sealed login, so the engine asks it, after the guard has said the file may be opened. `raw`, if given, is where
    /// the file's own bytes are written.
    pub(crate) fn open_file(&self, source: &str, path: &str, raw: Option<&std::path::Path>) -> Value {
        let mut args = vec!["open-file".to_string(), self.model_dir.display().to_string(), "--source".into(), source.to_string()];
        if let Some(raw) = raw {
            args.extend(["--raw".to_string(), raw.display().to_string()]);
        }
        self.run_given(&args, None, Some(&json!({ "path": path }).to_string()))
    }

    /// Reads the text of a file put on a record, as the document engine reads a file a lake holds: `{"document": ...}`,
    /// or `"document": null` with `no_text` for a file it can't read text from. At most `scans` of its scanned pages are
    /// read now. The file is only read, on this machine.
    pub(crate) fn extract_file(&self, file: &std::path::Path, scans: usize) -> Value {
        self.run(&["extract-file".to_string(), file.display().to_string(), "--scans".to_string(), scans.to_string()])
    }

    /// A finalized record's PDF, written to `out`, or an export's text: the request goes on stdin, since it holds the
    /// record's values, which never go in the list of what's running.
    pub(crate) fn render_document(&self, out: &std::path::Path, request: &Value) -> Value {
        self.run_given_env(&["render-document".to_string(), out.display().to_string()], None, Some(&request.to_string()), None)
    }

    /// The same, with one more variable in its environment, such as a login being checked before it's sealed, given
    /// the way the worker gives a connector its login.
    fn run_given_env(&self, args: &[String], run: Option<i64>, input: Option<&str>, extra: Option<(&str, &str)>) -> Value {
        use std::io::Write;
        let mut command = Command::new(&self.program);
        if let Some((name, value)) = extra {
            command.env(name, value);
        }
        // The store goes in the environment, so its login isn't in the list of what's running.
        // The live model's folder, so a trial of a change drafted from it runs its staged transforms too.
        command.args(args).env("SEPIA_STORE", &self.store).env("SEPIA_MODEL_DIR", &self.model_dir).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::null());
        if let Some(run) = run {
            command.env("SEPIA_PIPELINE_RUN", run.to_string());
        }
        if let Some(python) = &self.python {
            command.env("SEPIA_PYTHON", python);
        }
        let started = command.spawn().and_then(|mut child| {
            if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
                stdin.write_all(input.as_bytes())?;
            }
            child.wait_with_output()
        });
        let output = match started {
            Ok(output) => output,
            Err(e) => return stopped(&format!("The worker couldn't be started: {e}"), "Check sepia-worker is built, beside sepia-engine or given with --worker."),
        };
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines().rev().find_map(|line| serde_json::from_str::<Value>(line).ok()).unwrap_or_else(|| stopped("The worker stopped without saying why.", "Run the same step from the command line to see what it says."))
    }
}

fn stopped(message: &str, fix: &str) -> Value {
    json!({ "ok": false, "errors": [{ "message": message, "fix": fix }] })
}

fn refused(code: &str, message: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into() })
}

/// Whether this person may manage the pipeline: cleared for everything the live model has.
pub fn may_manage(engine: &Engine<'_>, actor: &Actor) -> bool {
    let ontology = &engine.compiled.ontology;
    actor.kind == "person" && actor.clearance.level + 1 >= ontology.levels.len() && ontology.compartments.iter().all(|c| actor.clearance.compartments.contains(c))
}

/// Whether this person may change the model: a person, as themselves, whose role gives them Build. What they may read
/// of a change is still only what their clearance covers.
pub fn may_change(engine: &mut Engine<'_>, actor: &Actor) -> bool {
    if actor.kind != "person" || actor.via.is_some() {
        return false;
    }
    crate::settings::spaces(engine, actor).is_ok_and(|spaces| spaces["spaces"].as_array().is_some_and(|s| s.iter().any(|s| s == "build")))
}

/// Checks the person may change the model, and logs the step, before anything is done.
fn changing(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value) -> Result<(), Value> {
    if !may_change(engine, actor) {
        audit(engine, actor, what, args, "refused");
        return Err(refused("not_a_model_manager", "Changes to the model are for people who look after it, which their role says by giving them Build."));
    }
    if !audit(engine, actor, what, args, "ok") {
        return Err(refused("audit_failed", "This couldn't be logged, so it wasn't done."));
    }
    Ok(())
}

/// Whether this person may add or change a source: they may manage, and their role gives them Build. What a source
/// holds is data nobody has classified yet, which counts as the highest level.
pub fn may_source(engine: &mut Engine<'_>, actor: &Actor) -> bool {
    may_manage(engine, actor) && may_change(engine, actor)
}

/// Checks the person may add or change a source, and logs the step, before anything is done.
pub(crate) fn sourcing(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value) -> Result<(), Value> {
    if !may_source(engine, actor) {
        audit(engine, actor, what, args, "refused");
        return Err(refused_with_fix(
            "not_a_data_manager",
            "Adding or changing a source is for whoever may manage and has Build, because a source can hold anything at any level.",
            "Ask whoever manages Sepia to connect it, or for a role with Build if data is your job.",
        ));
    }
    if !audit(engine, actor, what, args, "ok") {
        return Err(refused("audit_failed", "This couldn't be logged, so it wasn't done."));
    }
    Ok(())
}

/// Keeps who started a change and at what clearance, so the words they described it in are read at that clearance.
fn keep_starter(engine: &mut Engine<'_>, actor: &Actor, name: &str) {
    let compartments: Vec<String> = actor.clearance.compartments.iter().cloned().collect();
    let level = actor.clearance.level as i32;
    let _ = engine.client.execute("UPDATE sepia.onboardings SET started_by = $2, started_level = $3, started_compartments = $4 WHERE name = $1", &[&name, &actor.id, &level, &compartments]);
}

/// Puts a call on the record. Nothing it read is a record anyone can open, so it names none.
fn audit(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value, outcome: &str) -> bool {
    engine.log_helper(actor, &format!("manager.{what}"), args, outcome)
}

/// Checks the person may, and logs that they looked, before anything is read.
fn looking(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value) -> Result<(), Value> {
    if !may_manage(engine, actor) {
        audit(engine, actor, what, args, "refused");
        return Err(refused("not_a_data_manager", "The manager is for people cleared for everything in the model, because failed rows and drafts can hold anything a source does."));
    }
    if !audit(engine, actor, what, args, "ok") {
        return Err(refused("audit_failed", "This couldn't be logged, so it isn't shown."));
    }
    Ok(())
}

/// What the worker said, as the API says it.
fn answer(outcome: Value, key: &str) -> Value {
    if outcome["ok"] == true {
        return outcome[key].clone();
    }
    let first = &outcome["errors"][0];
    let fix = first["fix"].as_str().filter(|f| *f != "Read the message.");
    json!({ "error": first["code"].as_str().unwrap_or("refused"), "message": first["message"], "fix": fix })
}

/// The live model: what it is, who published it, and what's in it.
pub fn ontology(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker) -> Value {
    if let Err(no) = looking(engine, actor, "ontology", &json!({})) {
        return no;
    }
    let compiled = engine.compiled;
    let review: Value = std::fs::read_to_string(worker.model_dir.join("review.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let first_seen = engine.client.query_opt("SELECT first_seen::text FROM sepia.model_versions WHERE version = $1", &[&compiled.version]).ok().flatten().map(|r| r.get::<_, String>(0));
    let last_synced = engine.client.query_opt("SELECT max(started_at)::text FROM sepia.syncs WHERE version = $1 AND stats->>'applied_on_publish' IS NULL", &[&compiled.version]).ok().flatten().and_then(|r| r.get::<_, Option<String>>(0));
    let mut types = Vec::new();
    for (name, t) in &compiled.ontology.object_types {
        let records = engine.client.query_one(&format!("SELECT count(*) FROM {}", table(name)), &[]).ok().map(|r| r.get::<_, i64>(0));
        types.push(json!({
            "name": name,
            "meaning": t.meaning,
            "records": records,
            "properties": t.properties.len(),
            "links": t.links.len(),
            // A rule above the reader isn't counted, as on the model map.
            "rules": t.rules.keys().filter(|rule| actor.clearance.covers(&engine.checker.member_need(name, rule))).count(),
            "actions": t.actions.len(),
        }));
    }
    let onboardings = engine
        .client
        .query("SELECT name, goal, state, started_at::text, changed_at::text, COALESCE(seed->>'kind', 'new') FROM sepia.onboardings ORDER BY started_at DESC", &[])
        .map(|rows| {
            rows.iter()
                .map(|r| json!({ "name": r.get::<_, String>(0), "goal": r.get::<_, String>(1), "state": r.get::<_, String>(2), "started_at": r.get::<_, String>(3), "changed_at": r.get::<_, String>(4), "kind": r.get::<_, String>(5) }))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({
        "model": {
            "version": compiled.version,
            "levels": compiled.ontology.levels,
            "compartments": compiled.ontology.compartments,
            "from_onboarding": review["onboarding"],
            "goal": review["goal"],
            "published_by": review["published_by"],
            "reviewed": review["reviewed"].as_array().map(Vec::len),
            "raised_to_the_top": review["not_reviewed_so_raised_to_the_top"],
            "first_seen": first_seen,
            "last_synced": last_synced,
        },
        "types": types,
        "onboardings": onboardings,
        "connectors": crate::connectors::reader_names(),
    })
}

/// A run that's been going longer than any should was left behind by a server that stopped.
fn sweep(engine: &mut Engine<'_>) {
    let left = stopped("The server stopped before this finished, so what it found wasn't kept.", "Run it again.");
    let swept = engine.client.execute(
        "UPDATE sepia.pipeline_runs SET finished_at = now(), ok = false, result = $1 WHERE finished_at IS NULL AND started_at < now() - make_interval(hours => $2)",
        &[&left, &LONGEST_RUN_HOURS],
    );
    if matches!(swept, Ok(n) if n > 0) {
        engine.notice("work", None);
    }
}

fn run_json(r: &postgres::Row) -> Value {
    json!({
        "run": r.get::<_, i64>(0),
        "kind": r.get::<_, String>(1),
        "about": r.get::<_, Option<String>>(2),
        "started_by": r.get::<_, String>(3),
        "started_at": r.get::<_, String>(4),
        "finished_at": r.get::<_, Option<String>>(5),
        "ok": r.get::<_, Option<bool>>(6),
        "result": r.get::<_, Option<Value>>(7),
    })
}

const RUN_COLUMNS: &str = "id, kind, about, started_by, started_at::text, finished_at::text, ok, result";

/// What each source gives: the tables it's read from, each whole or by what changed since its mark, and how many
/// records came from it.
fn with_reads(engine: &mut Engine<'_>, mut sources: Vec<Value>) -> Vec<Value> {
    let marks: Vec<(String, String, Option<String>)> = engine
        .client
        .query(
            "SELECT source, entity, cursor FROM sepia.sync_cursors
             UNION ALL SELECT m.source, m.entity, m.high_water FROM sepia.read_marks m
               WHERE NOT EXISTS (SELECT 1 FROM sepia.sync_cursors c WHERE c.source = m.source AND c.entity = m.entity)",
            &[],
        )
        .map(|rows| rows.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect())
        .unwrap_or_default();
    let compiled = engine.compiled;
    let counts: Vec<String> = compiled.ontology.object_types.keys().map(|ty| format!("SELECT _source, count(*) FROM {} GROUP BY 1", table(ty))).collect();
    let mut records: BTreeMap<String, i64> = BTreeMap::new();
    if !counts.is_empty() {
        for row in engine.client.query_typed(&counts.join(" UNION ALL "), &[]).unwrap_or_default() {
            *records.entry(row.get::<_, Option<String>>(0).unwrap_or_default()).or_default() += row.get::<_, i64>(1);
        }
    }
    for source in &mut sources {
        let name = source["name"].as_str().unwrap_or_default().to_string();
        let mut tables: Vec<Value> = Vec::new();
        for binding in compiled.bindings.iter().flat_map(|b| &b.bindings) {
            match (&binding.from, &binding.source) {
                (Some(from), _) if from.split_once('.').is_some_and(|(s, _)| s == name) => {
                    let entity = from.split_once('.').map(|(_, e)| e.to_string()).unwrap_or_default();
                    let mark = marks.iter().find(|(s, e, _)| s.eq_ignore_ascii_case(&name) && e.eq_ignore_ascii_case(&entity)).and_then(|(_, _, h)| h.clone());
                    tables.push(json!({ "table": entity, "type": binding.object_type, "by_change": binding.incremental.as_ref().map(|i| json!({ "column": i.column, "full_every": i.full_every, "since": mark })) }));
                }
                (None, Some(s)) if *s == name => tables.push(json!({ "table": "a query", "type": binding.object_type, "by_change": null })),
                (None, None) if binding.read_sources().contains(&name) => {
                    let with: Vec<String> = binding.read_sources().into_iter().filter(|s| *s != name).collect();
                    tables.push(json!({ "table": "a query", "type": binding.object_type, "by_change": null, "joined_with": with }));
                }
                _ => {}
            }
        }
        source["tables"] = json!(tables);
        source["records"] = json!(records.get(&name).unwrap_or(&0));
    }
    sources
}

/// Each source's own last sync and schedule: when it was last tried and last read, what stopped it the last time it
/// failed, and how often it syncs, its own way or the model's.
fn with_own_syncs(engine: &mut Engine<'_>, mut sources: Vec<Value>) -> Vec<Value> {
    let default = schedule(&mut engine.client);
    let own = source_schedules(&mut engine.client);
    for source in &mut sources {
        let name = source["name"].as_str().unwrap_or_default().to_string();
        let row = engine
            .client
            .query_opt("SELECT last_tried::text, last_read::text, last_sync, rows, problems FROM sepia.source_syncs WHERE source = $1", &[&name])
            .ok()
            .flatten();
        source["last_tried"] = json!(row.as_ref().map(|r| r.get::<_, String>(0)));
        source["last_read"] = json!(row.as_ref().and_then(|r| r.get::<_, Option<String>>(1)));
        source["last_sync"] = json!(row.as_ref().and_then(|r| r.get::<_, Option<i64>>(2)));
        source["rows_read"] = json!(row.as_ref().and_then(|r| r.get::<_, Option<i64>>(3)));
        source["last_problem"] = row.as_ref().and_then(|r| r.get::<_, Option<Value>>(4)).unwrap_or(Value::Null);
        source["schedule"] = match own.get(&name) {
            Some(every) => json!({ "every_minutes": every, "own": true }),
            None => json!({ "every_minutes": default, "own": false }),
        };
    }
    sources
}

/// The pipeline: its sources, the runs and syncs, and what's waiting in quarantine.
pub fn pipeline(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Err(no) = looking(engine, actor, "pipeline", &json!({})) {
        return no;
    }
    sweep(engine);
    // Only whether a source's login is there, never what it is.
    let sources: Vec<Value> = engine
        .compiled
        .bindings
        .iter()
        .flat_map(|b| &b.sources)
        .map(|(name, s)| (name.clone(), s.connector.clone(), s.timezone.clone()))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|(name, connector, timezone)| {
            let set = crate::logins::given(&mut engine.client, &name).is_some();
            json!({ "name": name, "connector": connector, "timezone": timezone, "login_set": set })
        })
        .collect();
    let sources = with_reads(engine, sources);
    let sources = with_own_syncs(engine, sources);
    let runs = engine.client.query(&format!("SELECT {RUN_COLUMNS} FROM sepia.pipeline_runs ORDER BY id DESC LIMIT 20"), &[]).map(|rows| rows.iter().map(run_json).collect::<Vec<_>>()).unwrap_or_default();
    let syncs = engine
        .client
        .query("SELECT id, version, started_at::text, stats - 'checked' FROM sepia.syncs ORDER BY id DESC LIMIT 10", &[])
        .map(|rows| rows.iter().map(|r| json!({ "sync": r.get::<_, i64>(0), "version": r.get::<_, String>(1), "started_at": r.get::<_, String>(2), "stats": r.get::<_, Option<Value>>(3) })).collect::<Vec<_>>())
        .unwrap_or_default();
    let waiting = engine
        .client
        .query(
            "SELECT object_type, reason, count(*) FROM sepia.quarantine, jsonb_array_elements_text(reasons) AS reason WHERE resolved_sync IS NULL GROUP BY 1, 2 ORDER BY 3 DESC, 1, 2 LIMIT 100",
            &[],
        )
        .map(|rows| rows.iter().map(|r| json!({ "type": r.get::<_, String>(0), "reason": r.get::<_, String>(1), "rows": r.get::<_, i64>(2) })).collect::<Vec<_>>())
        .unwrap_or_default();
    let total = engine.client.query_one("SELECT count(*) FROM sepia.quarantine WHERE resolved_sync IS NULL", &[]).map(|r| r.get::<_, i64>(0)).unwrap_or(0);
    let last_synced = engine.client.query_one(crate::health::LAST_READ, &[]).ok().and_then(|r| r.get::<_, Option<String>>(0));
    json!({
        "model_version": engine.compiled.version,
        "sources": sources,
        "runs": runs,
        "syncs": syncs,
        "quarantine": { "rows": total, "reasons": waiting },
        "last_synced": last_synced,
        "schedule": schedule(&mut engine.client),
    })
}

/// How often syncs run on their own, in minutes, if they do.
pub const SCHEDULES: [i32; 8] = [5, 15, 30, 60, 180, 360, 720, 1440];

pub(crate) fn schedule(client: &mut Client) -> Option<i32> {
    let row = client.query_opt("SELECT value FROM sepia.settings WHERE key = 'sync_schedule'", &[]).ok().flatten()?;
    row.get::<_, Value>(0)["every_minutes"].as_i64().map(|m| m as i32).filter(|m| SCHEDULES.contains(m))
}

/// The sources with a schedule of their own: minutes, or `None` for only when asked.
pub(crate) fn source_schedules(client: &mut Client) -> std::collections::BTreeMap<String, Option<i32>> {
    let row = client.query_opt("SELECT value FROM sepia.settings WHERE key = 'source_schedules'", &[]).ok().flatten();
    let value: Value = row.map(|r| r.get(0)).unwrap_or(Value::Null);
    value
        .as_object()
        .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_i64().map(|m| m as i32).filter(|m| SCHEDULES.contains(m)))).collect())
        .unwrap_or_default()
}

/// Gives one source a schedule of its own, `null` for only when asked, or with `follow`, puts it back on the model's.
fn set_source_schedule(engine: &mut Engine<'_>, source: &str, body: &Value) -> Value {
    if !engine.compiled.bindings.iter().any(|b| b.sources.contains_key(source)) {
        return refused("bad_source", format!("The live model reads no source called {source}."));
    }
    let mut own = source_schedules(&mut engine.client);
    let every = body["every_minutes"].as_i64().map(|m| m as i32);
    if body["follow"] == true {
        own.remove(source);
    } else {
        match every {
            Some(m) if !SCHEDULES.contains(&m) => {
                return refused("bad_schedule", format!("A source syncs every {} minutes, or only when asked.", SCHEDULES.map(|m| m.to_string()).join(", ")));
            }
            _ => {
                own.insert(source.to_string(), every);
            }
        }
    }
    let saved = engine.client.execute(
        "INSERT INTO sepia.settings (key, value) VALUES ('source_schedules', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
        &[&json!(own)],
    );
    match saved {
        Ok(_) => json!({ "source": source, "schedule": if body["follow"] == true { json!({ "every_minutes": schedule(&mut engine.client), "own": false }) } else { json!({ "every_minutes": every, "own": true }) } }),
        Err(_) => refused("failed", "The schedule couldn't be saved."),
    }
}

/// Sets how often the live model syncs on its own, or stops it with `null`. With `source`, it sets that source's own.
pub fn set_schedule(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if let Some(source) = body["source"].as_str() {
        if let Err(no) = sourcing(engine, actor, "source.schedule", body) {
            return no;
        }
        return set_source_schedule(engine, source, body);
    }
    if let Err(no) = looking(engine, actor, "schedule", body) {
        return no;
    }
    let every = body["every_minutes"].as_i64().map(|m| m as i32);
    let done = match every {
        None => engine.client.execute("DELETE FROM sepia.settings WHERE key = 'sync_schedule'", &[]),
        Some(m) if SCHEDULES.contains(&m) => engine.client.execute(
            "INSERT INTO sepia.settings (key, value) VALUES ('sync_schedule', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
            &[&json!({ "every_minutes": m })],
        ),
        Some(_) => return refused("bad_schedule", format!("A sync runs every {} minutes, or only when asked.", SCHEDULES.map(|m| m.to_string()).join(", "))),
    };
    match done {
        Ok(_) => json!({ "schedule": every }),
        Err(_) => refused("failed", "The schedule couldn't be saved."),
    }
}

/// The sources whose schedules say they're due: each was last tried at least its interval ago. A source follows the
/// model's schedule unless it has its own, and one no sync has tried on its own yet goes by when the last sync started.
/// `None` means nothing is due, and an empty list means every source is, or the model names no sources.
pub fn due_sources(engine: &mut Engine<'_>) -> Option<Vec<String>> {
    let default = schedule(&mut engine.client);
    let own = source_schedules(&mut engine.client);
    let sources: Vec<String> = engine.compiled.bindings.iter().flat_map(|b| b.sources.keys().cloned()).collect();
    let since_last = "COALESCE(COALESCE(
                         (SELECT last_tried FROM sepia.source_syncs WHERE source = $2),
                         (SELECT max(started_at) FROM sepia.pipeline_runs WHERE kind = 'sync')
                     ) < now() - make_interval(mins => $1), true)";
    // A model the server knows no sources of goes by the model's schedule and the last sync, as one.
    if sources.is_empty() {
        let every = default?;
        let due: bool = engine.client.query_one(&format!("SELECT {since_last}"), &[&every, &""]).ok()?.get(0);
        return due.then(Vec::new);
    }
    let mut due = Vec::new();
    for source in &sources {
        let Some(every) = own.get(source).copied().unwrap_or(default) else { continue };
        let is_due: bool = engine.client.query_one(&format!("SELECT {since_last}"), &[&every, source]).ok()?.get(0);
        if is_due {
            due.push(source.clone());
        }
    }
    match due.len() {
        0 => None,
        n if n == sources.len() => Some(Vec::new()),
        _ => Some(due),
    }
}

/// Starts a sync of the sources that are due, unless one is running. It's on the record as started by the schedule.
/// The server calls this every minute.
pub fn run_schedule(engine: &mut Engine<'_>, worker: &Worker) -> Option<Value> {
    let only = due_sources(engine)?;
    let mut args = vec!["sync".to_string(), worker.model_dir.display().to_string()];
    if !only.is_empty() {
        args.extend(["--only".to_string(), only.join(",")]);
    }
    Some(start_run_as(engine, "schedule", worker, "sync", None, args))
}

/// The rows of one type waiting in quarantine, raw, as their source gave them.
pub fn quarantined(engine: &mut Engine<'_>, actor: &Actor, ty: &str) -> Value {
    if let Err(no) = looking(engine, actor, "quarantine", &json!({ "type": ty })) {
        return no;
    }
    let rows = engine.client.query(
        "SELECT object_id, reasons, source_row, first_sync, last_sync FROM sepia.quarantine WHERE object_type = $1 AND resolved_sync IS NULL ORDER BY object_id LIMIT 200",
        &[&ty],
    );
    let rows: Vec<Value> = rows
        .map(|rows| rows.iter().map(|r| json!({ "id": r.get::<_, String>(0), "reasons": r.get::<_, Value>(1), "row": r.get::<_, Option<Value>>(2), "first_sync": r.get::<_, i64>(3), "last_sync": r.get::<_, i64>(4) })).collect())
        .unwrap_or_default();
    json!({ "type": ty, "rows": rows })
}

/// What a check of a source can say, all in the worker's own words. Anything else it says isn't passed on.
pub const CHECK_SAYS: [&str; 26] = [
    // A private host that isn't pinned for the source in production, a metadata service, and an SFTP server whose host
    // key isn't the login's.
    "private_not_pinned",
    "off_limits",
    "host_key_mismatch",
    "bad_source",
    "bad_connector",
    "login_missing",
    "login_sealed_elsewhere",
    "no_profile",
    "needs_https",
    "needs_test_key",
    "incomplete_login",
    "bad_key",
    "no_folder",
    "no_answer",
    "cannot_list",
    // What a connector's words are told apart as, in the worker's own words (`sepia_worker::check::KNOWN`).
    "lake_refused",
    "no_bucket",
    "lake_off_limits",
    "local_not_allowed",
    "not_its_host",
    "token_refused",
    "db_off_limits",
    "login_refused",
    "tls_unverified",
    "no_odbc_driver",
    "needs_tls",
];

/// Checks a source before it's connected, or again once it is: whether its login is set where Sepia runs or sealed
/// here, and whether the source answers with it. It says what to fix in Sepia's own words, never the login or anything
/// the source said, and keeps what it found in `sepia.source_checks`, so a source's line shows when it was last checked
/// and how.
pub fn check_source(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    // What's on the record is what was asked: a name, a connector and what to read, none of it secret.
    if let Err(no) = sourcing(engine, actor, "source.check", &crate::sources::on_record(body)) {
        return no;
    }
    let lowest = engine.compiled.ontology.levels.first().cloned().unwrap_or_else(|| "public".to_string());
    let given = match crate::sources::given(body, &lowest) {
        Ok(given) => given,
        Err(no) => return no,
    };
    check_given(engine, actor, worker, &given, None)
}

/// Checks a source someone may add, already on the record: with `candidate`, a login typed in Connect that isn't sealed
/// yet, given to the worker as its variable would be; otherwise with its variable, or the login sealed for it. Besides
/// how many tables it has, a check that answers names them, so Connect can offer them to tick. The names aren't kept.
pub(crate) fn check_given(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, given: &crate::sources::Given, candidate: Option<&str>) -> Value {
    let env = crate::sources::dsn_env(&given.name);
    let login_set = candidate.is_some() || crate::logins::given(&mut engine.client, &given.name).is_some();
    let mut names = Value::Null;
    let mut outcome = if !login_set {
        json!({
            "ok": false,
            "code": "login_missing",
            "message": format!("{} has no login.", given.name),
            "fix": format!("Sign in to it in Build's Connect, or set {env} to its login where Sepia runs and restart Sepia, then check again."),
        })
    } else {
        let mut args = vec!["check-source".to_string(), given.name.clone(), "--connector".to_string(), given.connector.clone()];
        if given.profile.is_some() {
            args.push("--profile-stdin".to_string());
        }
        // A login typed here and not sealed yet goes to the worker as the source's variable, so what it says names
        // Connect and not the variable.
        if candidate.is_some() {
            args.push("--typed".to_string());
        }
        let said = worker.run_given_env(&args, None, given.profile.as_deref(), candidate.map(|login| (env.as_str(), login)));
        if said["ok"] == true {
            let found = &said["check"];
            names = found["names"].clone();
            json!({ "ok": true, "read_only": found["read_only"], "tables": found["tables"], "warnings": found["warnings"] })
        } else {
            let first = &said["errors"][0];
            match first["code"].as_str() {
                Some(code) if CHECK_SAYS.contains(&code) => json!({ "ok": false, "code": code, "message": first["message"], "fix": first["fix"] }),
                _ => json!({ "ok": false, "code": "check_failed", "message": "The check couldn't be made here.", "fix": "Check sepia-worker and Python are set up on Sepia's server, then check again." }),
            }
        }
    };
    outcome["source"] = json!(given.name);
    outcome["connector"] = json!(given.connector);
    outcome["env"] = json!(env);
    outcome["login_set"] = json!(login_set);
    let kept = engine.client.query_one(
        "INSERT INTO sepia.source_checks (source, connector, checked_by, ok, outcome) VALUES ($1, $2, $3, $4, $5) RETURNING checked_at::text",
        &[&given.name, &given.connector, &actor.id, &(outcome["ok"] == true), &outcome],
    );
    match kept {
        Ok(row) => outcome["checked_at"] = json!(row.get::<_, String>(0)),
        Err(_) => return refused("failed", "The check couldn't be kept, so it isn't shown."),
    }
    if names.is_array() {
        outcome["names"] = names;
    }
    outcome
}

/// Starts a long step in the background. Only one runs at a time for each thing, or two drafts could write over each
/// other, and two syncs would wait on each other anyway.
fn start_run(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, kind: &str, about: Option<&str>, args: Vec<String>) -> Value {
    start_run_as(engine, &actor.id, worker, kind, about, args)
}

fn start_run_as(engine: &mut Engine<'_>, started_by: &str, worker: &Worker, kind: &str, about: Option<&str>, args: Vec<String>) -> Value {
    sweep(engine);
    let id = match open_run(&mut engine.client, started_by, kind, about) {
        Ok(Some(id)) => id,
        Ok(None) => return refused("busy", "That's already running. Wait for it to finish."),
        Err(_) => return refused("failed", "It couldn't be started."),
    };
    // The frame of whoever may see it shows it working, and shows it ended.
    engine.notice("work", None);
    let worker = worker.clone();
    // Reading a change's sources and drafting it both write it whole, so one goes at a time.
    let change = about.filter(|_| matches!(kind, "profile" | "draft")).map(str::to_string);
    let by = started_by.to_string();
    std::thread::spawn(move || {
        let held = change.as_deref().and_then(|name| hold(&worker, name));
        run_open(&worker, id, &args);
        drop(held);
        // What joined the change meanwhile is taken in now.
        if let Some(name) = change {
            work_through(&worker, &by, &name, None);
        }
    });
    json!({ "run": id, "kind": kind, "started": true })
}

/// Puts a run on the record as started, unless one of its kind is going for the same thing.
fn open_run(client: &mut Client, started_by: &str, kind: &str, about: Option<&str>) -> Result<Option<i64>, postgres::Error> {
    let mut txn = client.transaction()?;
    txn.execute("SELECT pg_advisory_xact_lock(7364925)", &[])?;
    let busy: bool = txn
        .query_one("SELECT EXISTS (SELECT 1 FROM sepia.pipeline_runs WHERE finished_at IS NULL AND kind = $1 AND about IS NOT DISTINCT FROM $2)", &[&kind, &about])?
        .get(0);
    if busy {
        return Ok(None);
    }
    let id: i64 = txn.query_one("INSERT INTO sepia.pipeline_runs (kind, about, started_by) VALUES ($1, $2, $3) RETURNING id", &[&kind, &about, &started_by])?.get(0);
    txn.commit()?;
    Ok(Some(id))
}

/// Runs what's on the record as started, and keeps how it went.
fn run_open(worker: &Worker, id: i64, args: &[String]) -> bool {
    end_run(worker, id, &worker.run_kept_as(args, Some(id)))
}

fn end_run(worker: &Worker, id: i64, outcome: &Value) -> bool {
    let ok = outcome["ok"] == true;
    if let Ok(mut client) = Client::connect(&worker.store, NoTls) {
        let kind = client.query_opt("UPDATE sepia.pipeline_runs SET finished_at = now(), ok = $2, result = $3 WHERE id = $1 RETURNING kind", &[&id, &ok, outcome]).ok().flatten();
        let _ = sepia_schema::events::notify(&mut client, "work", None);
        // A sync that moved to another model has every open screen read what there is again, or a type that's just come
        // in would only show at the next visit.
        let synced = ok && kind.is_some_and(|k| k.get::<_, String>(0) == "sync");
        let mut moved = || client.query_one("SELECT count(*) < 2 OR count(DISTINCT version) > 1 FROM (SELECT version FROM sepia.syncs ORDER BY id DESC LIMIT 2) s", &[]).is_ok_and(|r| r.get(0));
        if synced && moved() {
            let _ = sepia_schema::events::notify(&mut client, "apps", None);
        }
    }
    ok
}

/// Waits until nothing else is reading or drafting a change, and holds it until what this gives is dropped.
fn hold(worker: &Worker, change: &str) -> Option<Client> {
    let mut client = Client::connect(&worker.store, NoTls).ok()?;
    client.execute("SELECT pg_advisory_lock(7364928, hashtext($1))", &[&change]).ok()?;
    Some(client)
}

/// Syncs the live model's folder. A new version there goes live once this loads it.
pub fn sync(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker) -> Value {
    if let Err(no) = looking(engine, actor, "sync", &json!({})) {
        return no;
    }
    start_run(engine, actor, worker, "sync", None, vec!["sync".to_string(), worker.model_dir.display().to_string()])
}

fn onboard(command: &str, name: &str) -> Vec<String> {
    vec!["onboard".to_string(), command.to_string(), name.to_string()]
}

/// An onboarding's name, as the worker takes it. Anything else could be read as one of its flags.
fn is_a_plain_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn no_such_onboarding() -> Value {
    refused("not_found", "There's no such onboarding.")
}

/// The sources in a request, checked, with the profile each is read with when its connector needs one.
fn given_sources(engine: &Engine<'_>, body: &Value) -> Result<Vec<crate::sources::Given>, Value> {
    let lowest = engine.compiled.ontology.levels.first().cloned().unwrap_or_else(|| "public".to_string());
    body["sources"].as_array().into_iter().flatten().map(|s| crate::sources::given(s, &lowest)).collect()
}

/// The worker's `--source` arguments for the sources a change adds, and `--read` for those to read only some tables of.
/// Their logins have to be there already: in Sepia's environment, or sealed in Connect.
fn source_args(engine: &mut Engine<'_>, given: &[crate::sources::Given]) -> Result<Vec<String>, Value> {
    let mut args = Vec::new();
    for source in given {
        if crate::logins::given(&mut engine.client, &source.name).is_none() {
            let env = crate::sources::dsn_env(&source.name);
            return Err(refused_with_fix(
                "login_missing",
                format!("{} has no login, so it can't be read.", source.name),
                &format!("Sign in to it in Build's Connect, or set {env} to its login where Sepia runs and restart Sepia, then check it again."),
            ));
        }
        args.extend(["--source".to_string(), format!("{}={}", source.name, source.connector)]);
        if let Some(tables) = &source.tables {
            args.extend(["--read".to_string(), format!("{}={}", source.name, json!(tables))]);
        }
    }
    Ok(args)
}

/// Gives a change the profiles of the sources it adds, so it reads them with those and publishing writes them beside
/// the model, and gives each source the schedule it was connected with.
fn adopt_sources(engine: &mut Engine<'_>, name: &str, given: &[crate::sources::Given]) -> Result<(), Value> {
    let profiles: Vec<Value> = given.iter().filter_map(|g| g.profile.as_ref().map(|p| json!([g.name, p]))).collect();
    if !profiles.is_empty() {
        let added = engine.client.execute(
            "UPDATE sepia.onboardings SET seed = jsonb_set(seed, '{connectors}', COALESCE(seed->'connectors', '[]'::jsonb) || $2::jsonb) WHERE name = $1",
            &[&name, &json!(profiles)],
        );
        if !matches!(added, Ok(1)) {
            return Err(refused("failed", "The source's profile couldn't be kept with its change."));
        }
    }
    keep_schedules(engine, given);
    Ok(())
}

/// Gives each source the schedule it was connected with.
fn keep_schedules(engine: &mut Engine<'_>, given: &[crate::sources::Given]) {
    let mut own = source_schedules(&mut engine.client);
    let mut changed = false;
    for source in given {
        if let Some(every) = source.schedule {
            own.insert(source.name.clone(), every);
            changed = true;
        }
    }
    if changed {
        let _ = engine.client.execute(
            "INSERT INTO sepia.settings (key, value) VALUES ('source_schedules', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
            &[&json!(own)],
        );
    }
}

fn refused_with_fix(code: &str, message: impl Into<String>, fix: &str) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix })
}

/// The next free name for a draft from the live model, such as `fix_3`. Only a number that fits counts, so a name
/// someone gave by hand can't stop it.
fn next_name(engine: &mut Engine<'_>, prefix: &str) -> String {
    let pattern = format!("^{prefix}_([0-9]{{1,9}})$");
    let n: i64 = engine
        .client
        .query_one("SELECT COALESCE(max(substring(name FROM $1)::bigint), 0) + 1 FROM sepia.onboardings", &[&pattern])
        .map(|r| r.get(0))
        .unwrap_or(1);
    format!("{prefix}_{n}")
}

/// Starts a draft from the live model: to fix a sync that failed or rows waiting in quarantine, to grow the model for a
/// new goal, or to give agents what they reported they couldn't find (`gap`, with the person's own words in `more`).
/// Its sources are the live model's, so profiling them starts straight away.
fn start_from_live(engine: &mut Engine<'_>, by: Option<&Actor>, worker: &Worker, body: &Value) -> Value {
    let started_by = by.map(|a| a.id.as_str()).unwrap_or(crate::health::SEPIA);
    let adding = match given_sources(engine, body) {
        Ok(adding) => adding,
        Err(no) => return no,
    };
    // The gaps a change from them answers, once it's started.
    let mut answers: Vec<i64> = Vec::new();
    let (prefix, what) = if let Some(fix) = body.get("fix") {
        if let Some(run) = fix["run"].as_i64() {
            ("fix", vec!["--fix-run".to_string(), run.to_string()])
        } else if let Some(ty) = fix["type"].as_str() {
            if !engine.compiled.ontology.object_types.contains_key(ty) {
                return refused_with_fix("bad_type", format!("The live model has no type called {ty}."), "Pick a type from the pipeline's quarantine.");
            }
            ("fix", vec!["--fix-quarantine".to_string(), ty.to_string()])
        } else {
            return refused_with_fix("bad_fix", "Say what to fix.", "Send `fix` with the `run` of a sync that failed, or the `type` whose rows wait in quarantine.");
        }
    } else if let Some(key) = body.get("gap") {
        // A change from gaps is drafted from what the person may see of them, in Sepia's words, written for the model
        // set for modelling. The change keeps the level those words need, so no model below it drafts it.
        let (Some(key), Some(actor)) = (key.as_str(), by) else {
            return refused_with_fix("bad_gap", "Say which gaps to draft a change from.", "Send `gap` with the `key` of a group from Build's list of gaps.");
        };
        let draft = match engine.gap_draft(actor, key) {
            Ok(Some(draft)) => draft,
            Ok(None) => return refused_with_fix("not_found", "There are no such gaps waiting.", "Pick a group from Build's list of gaps."),
            Err(no) => return refused_with_fix(&no.code, no.message, &no.fix),
        };
        let mut goal = draft.goal;
        if let Some(more) = body["more"].as_str().map(str::trim).filter(|m| !m.is_empty()) {
            goal.push_str(&format!("\n\nWhoever started this change adds: {more}"));
        }
        answers = draft.ids;
        ("gap", vec!["--goal".to_string(), goal, "--goal-level".to_string(), draft.level.to_string()])
    } else {
        let goal = body["grow"].as_str().unwrap_or_default().trim();
        if goal.is_empty() {
            return refused_with_fix("missing_goal", "Say what more the model should do.", "Write the new goal in `grow`, the way the firm would say it.");
        }
        // One change is open at a time for what people ask, so what's asked meanwhile joins it.
        if let Some(actor) = by
            && let Some((open, first)) = open_change(engine, actor)
        {
            return join_change(engine, actor, worker, &open, first, goal, &adding);
        }
        let mut args = vec!["--goal".to_string(), goal.to_string()];
        match source_args(engine, &adding) {
            Ok(more) => args.extend(more),
            Err(no) => return no,
        }
        ("grow", args)
    };
    // Two people proposing at once can pick the same name, and the second takes the next.
    let mut tries = 0;
    let (name, mut started) = loop {
        let name = next_name(engine, prefix);
        let mut args = onboard("start", &name);
        args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--by".to_string(), started_by.to_string()]);
        args.extend(what.iter().cloned());
        let started = answer(worker.run(&args), "onboard");
        tries += 1;
        let taken = started["message"].as_str().is_some_and(|m| m.starts_with("There's already an onboarding called"));
        if !taken || tries == 3 {
            break (name, started);
        }
    };
    if started.get("error").is_some() {
        return started;
    }
    if !answers.is_empty() {
        let _ = engine.client.execute("UPDATE sepia.gaps SET change = $2 WHERE id = ANY($1) AND change IS NULL", &[&answers, &name]);
        started["answers_gaps"] = json!(answers.len());
    }
    match by {
        // A person's change is read again and drafted in one go, once a model is set for modelling.
        Some(actor) => {
            keep_starter(engine, actor, &name);
            if let Err(no) = adopt_sources(engine, &name, &adding) {
                return no;
            }
            started["profile"] = start_runs_in_turn(engine, &actor.id, worker, &name);
        }
        None => started["profile"] = start_run_as(engine, started_by, worker, "profile", Some(&name), onboard("profile", &name)),
    }
    started
}

/// Profiles a change's sources, and drafts it straight after if a model is set for modelling, as whoever started it.
/// The draft never lets a model see values it isn't cleared for: only a person cleared for everything can allow that,
/// and they do it with Draft again.
fn start_runs_in_turn(engine: &mut Engine<'_>, by: &str, worker: &Worker, name: &str) -> Value {
    sweep(engine);
    // While something runs on it, this waits its turn, and what's running stays what the change says it's doing.
    let going = engine.client.query_opt("SELECT 1 FROM sepia.pipeline_runs WHERE about = $1 AND finished_at IS NULL", &[&name]);
    let first = match going {
        Ok(Some(_)) => None,
        Ok(None) => match open_run(&mut engine.client, by, "profile", Some(name)) {
            Ok(first) => first,
            Err(_) => return refused("failed", "It couldn't be started."),
        },
        Err(_) => return refused("failed", "It couldn't be started."),
    };
    engine.notice("work", None);
    let (worker, by, name) = (worker.clone(), by.to_string(), name.to_string());
    std::thread::spawn(move || work_through(&worker, &by, &name, first));
    match first {
        Some(id) => json!({ "run": id, "kind": "profile", "started": true }),
        None => json!({ "started": false, "waits": true }),
    }
}

/// Takes in what joined a change, reads its sources and drafts it, and again while more has joined. `first` is the
/// profile already on the record as started. Without it, this only does something when something is waiting.
fn work_through(worker: &Worker, by: &str, name: &str, mut first: Option<i64>) {
    let Some(mut client) = hold(worker, name) else { return };
    loop {
        let waiting: bool = client
            .query_one("SELECT EXISTS (SELECT 1 FROM sepia.onboardings WHERE name = $1 AND state NOT IN ('published', 'abandoned') AND joined @> '[{\"state\": \"waiting\"}]')", &[&name])
            .map(|r| r.get(0))
            .unwrap_or(false);
        if !waiting && first.is_none() {
            return;
        }
        let run = match first.take() {
            Some(run) => run,
            None => match open_run(&mut client, by, "profile", Some(name)) {
                Ok(Some(run)) => run,
                _ => return,
            },
        };
        let _ = sepia_schema::events::notify(&mut client, "work", None);
        if waiting {
            let mut args = onboard("take-in", name);
            args.extend(["--from".to_string(), worker.model_dir.display().to_string()]);
            let taken = worker.run(&args);
            if taken["ok"] != true {
                end_run(worker, run, &taken);
                return;
            }
        }
        if !run_open(worker, run, &onboard("profile", name)) {
            return;
        }
        if client.query_opt("SELECT 1 FROM sepia.ai_jobs WHERE job = 'modelling'", &[]).ok().flatten().is_none() {
            continue;
        }
        let Ok(Some(run)) = open_run(&mut client, by, "draft", Some(name)) else { return };
        let _ = sepia_schema::events::notify(&mut client, "work", None);
        if !run_open(worker, run, &onboard("draft", name)) {
            return;
        }
    }
}

/// The change that's open for what people ask of the model, which more can join: one that grows the live model, or the
/// first model before anything is live. One the person may read no part of isn't said to be there, so theirs starts on
/// its own, and so does one written from gaps, whose words keep a level of their own.
fn open_change(engine: &mut Engine<'_>, actor: &Actor) -> Option<(String, bool)> {
    let rows = engine
        .client
        .query(
            "SELECT o.name, o.seed IS NULL FROM sepia.onboardings o
             WHERE o.state NOT IN ('published', 'abandoned') AND (o.seed->>'kind' = 'grow' OR (o.seed IS NULL AND o.name ~ '^first_[0-9]+$'))
               AND o.seed->>'wanted_level' IS NULL AND NOT EXISTS (SELECT 1 FROM sepia.gaps g WHERE g.change = o.name)
             ORDER BY o.changed_at DESC",
            &[],
        )
        .ok()?;
    rows.iter().map(|r| (r.get::<_, String>(0), r.get::<_, bool>(1))).find(|(name, _)| {
        let Ok(parts) = engine.change_parts(name) else { return false };
        let changed: Vec<_> = parts.iter().filter(|p| p.is_a_change()).collect();
        changed.is_empty() || changed.iter().any(|p| actor.clearance.covers(&p.need))
    })
}

/// Adds what a person asks for to the change that's open. It's kept beside the change, at the person's clearance, and
/// taken in as soon as nothing else is working on it.
fn join_change(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, name: &str, first: bool, goal: &str, adding: &[crate::sources::Given]) -> Value {
    if let Err(no) = source_args(engine, adding) {
        return no;
    }
    if let Some(declared) = adding.iter().find(|g| first && g.profile.is_some()) {
        return no_profile_yet(&declared.name);
    }
    let read: Vec<String> = engine
        .client
        .query(
            "SELECT s->>'name' FROM sepia.onboardings, jsonb_array_elements(sources) s WHERE name = $1
             UNION SELECT s->>'name' FROM sepia.onboardings, jsonb_array_elements(joined) j, jsonb_array_elements(j->'sources') s WHERE name = $1",
            &[&name],
        )
        .map(|rows| rows.iter().filter_map(|r| r.get(0)).collect())
        .unwrap_or_default();
    let live = |source: &str| engine.compiled.bindings.as_ref().is_some_and(|b| b.sources.contains_key(source));
    if let Some(taken) = adding.iter().find(|g| read.contains(&g.name) || live(&g.name)) {
        return refused_with_fix("source_exists", format!("Sepia already reads a source called {}.", taken.name), "Connect it under another name, or sign in to the one that's there again.");
    }
    let sources: Vec<Value> = adding
        .iter()
        .map(|g| match &g.tables {
            Some(tables) => json!({ "name": g.name, "connector": g.connector, "tables": tables }),
            None => json!({ "name": g.name, "connector": g.connector }),
        })
        .collect();
    let profiles: Vec<Value> = adding.iter().filter_map(|g| g.profile.as_ref().map(|p| json!([g.name, p]))).collect();
    let entry = json!({
        "goal": goal,
        "sources": sources,
        "profiles": profiles,
        "by": actor.id,
        "level": actor.clearance.level,
        "compartments": actor.clearance.compartments,
        "state": "waiting",
    });
    let joined = engine.client.execute(
        "UPDATE sepia.onboardings SET joined = joined || jsonb_build_array($2::jsonb || jsonb_build_object('at', now()::text)), changed_at = now() WHERE name = $1 AND state NOT IN ('published', 'abandoned')",
        &[&name, &entry],
    );
    if !matches!(joined, Ok(1)) {
        return refused("failed", "It couldn't be added to the change that's open. Try again.");
    }
    keep_schedules(engine, adding);
    let mut out = json!({ "name": name, "joined": true });
    out["profile"] = start_runs_in_turn(engine, &actor.id, worker, name);
    out
}

fn no_profile_yet(source: &str) -> Value {
    refused_with_fix(
        "needs_a_live_model",
        format!("{source} reads what it can do from a profile, which a model from nothing can't take yet."),
        "Start the model from another source, then add this one to the live model.",
    )
}

/// Starts a rollback of the live version to the one before it, as a change. If nothing in it lets anyone see more than
/// the live model does, and it breaks nothing the person can't read, it's published at once. Otherwise it waits for
/// someone cleared for it to review it, because the version being rolled back may have closed a leak, or broken
/// something only they can see.
fn start_rollback(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let Some(to) = body["roll_back"].as_i64() else {
        return refused_with_fix("bad_version", "Say which version to roll back to.", "Send `roll_back` with the number of the version before the live one.");
    };
    let latest: Option<i32> = engine.client.query_opt("SELECT max(number) FROM sepia.model_releases", &[]).ok().flatten().and_then(|r| r.get(0));
    if latest.map(|l| l as i64 - 1) != Some(to) || to < 1 {
        return refused_with_fix("bad_version", "Only the latest version rolls back, to the version before it.", "Open the latest version's change in Build, and roll it back from there.");
    }
    let name = next_name(engine, "rollback");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--roll-back".to_string(), to.to_string(), "--by".to_string(), actor.id.clone()]);
    if let Some(reason) = body["reason"].as_str().map(str::trim).filter(|r| !r.is_empty()) {
        args.extend(["--reason".to_string(), reason.to_string()]);
    }
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_some() {
        return started;
    }
    keep_starter(engine, actor, &name);
    // A rollback that breaks something above the person waits too, for someone cleared for it.
    let breaks_above = engine.change_breaks_above(actor, &name).unwrap_or(true);
    started["breaks_above_you"] = json!(breaks_above);
    if started["widens"] == 0 && !breaks_above {
        let mut publish = onboard("publish", &name);
        publish.extend(["--by".to_string(), actor.id.clone(), "--out".to_string(), worker.model_dir.display().to_string()]);
        let mut published = answer(worker.run(&publish), "onboard");
        if published.get("error").is_none() {
            read_now(engine, actor, worker, &mut published, false);
        }
        started["published"] = published;
    }
    started
}

/// Starts a change that adds types Sepia keeps, written out whole in `add_types` as YAML, a map from each type's name to
/// its definition. No source fills them, so there's nothing to draft or try: it's reviewed and published like any
/// change, and each type gets its table as it's published.
fn start_adding_types(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let Some(add) = body["add_types"].as_str().map(str::trim).filter(|a| !a.is_empty()) else {
        return refused_with_fix("bad_types", "Say which types to add.", "Send `add_types` as YAML: each new type's name, then its definition, as the model's `object_types` holds them.");
    };
    let name = next_name(engine, "types");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--add-types".to_string(), add.to_string(), "--by".to_string(), actor.id.clone()]);
    if let Some(goal) = body["goal"].as_str().map(str::trim).filter(|g| !g.is_empty()) {
        args.extend(["--goal".to_string(), goal.to_string()]);
    }
    let started = answer(worker.run(&args), "onboard");
    if started.get("error").is_none() {
        keep_starter(engine, actor, &name);
    }
    started
}

/// Starts a change from a dropped file: a new type, as the person left Sepia's draft of it, with who may read it
/// written in (`from_file`), or new fields for a type the file goes into (`add_fields`). Either only adds, and waits to be
/// approved and published like any change. It's logged with the type's name, and never with the file's columns or values.
fn start_from_a_file(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let (given, what) = match body.get("from_file") {
        Some(given) => (given, "onboarding.from_file"),
        None => (&body["add_fields"], "onboarding.add_fields"),
    };
    let logged = json!({ "type": given["type"], "level": given["level"] });
    if let Err(no) = changing(engine, actor, what, &logged) {
        return no;
    }
    let refusal = |r: crate::engine::Refusal| json!({ "error": r.code, "message": r.message, "fix": r.fix });
    if what == "onboarding.from_file" {
        let (ty, add, columns) = match crate::drop::new_type(engine, actor, given) {
            Ok(made) => made,
            Err(r) => return refusal(r),
        };
        let goal = format!("Keep {ty} in Sepia, from a spreadsheet.");
        let mut started = start_adding_types(engine, actor, worker, &json!({ "add_types": add, "goal": goal }));
        if started.get("error").is_none() {
            started["type"] = json!(ty);
            started["columns"] = columns;
        }
        return started;
    }
    let (ty, add, columns) = match crate::drop::new_fields(engine, actor, given) {
        Ok(made) => made,
        Err(r) => return refusal(r),
    };
    let name = next_name(engine, "fields");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--add-fields".to_string(), add.to_string(), "--by".to_string(), actor.id.clone()]);
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_none() {
        keep_starter(engine, actor, &name);
        started["type"] = json!(ty);
        started["columns"] = columns;
    }
    started
}

/// Where the apps' packs are: the folder `SEPIA_APPS` names, or else `samples/apps` in the nearest folder above the
/// program that has one, as a checkout or an install that keeps the samples beside Sepia does.
pub fn packs_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("SEPIA_APPS").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let program = std::env::current_exe().ok()?;
    program.ancestors().map(|a| a.join("samples").join("apps")).find(|p| p.is_dir())
}

/// Whether this person may install and uninstall apps: they may manage, and their role gives them Build, as for
/// connecting a source. An app can take a type over from a source, so it's for whoever may change what's read.
pub fn may_manage_apps(engine: &mut Engine<'_>, actor: &Actor) -> bool {
    may_source(engine, actor)
}

/// Checks the person may install and uninstall apps, and logs the step, before anything is done.
fn managing_apps(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value) -> Result<(), Value> {
    if !may_manage_apps(engine, actor) {
        audit(engine, actor, what, args, "refused");
        return Err(refused_with_fix(
            "not_an_app_manager",
            "Installing and uninstalling apps is for whoever may manage and has Build, as connecting a source is.",
            "Ask whoever manages Sepia to install it.",
        ));
    }
    if !audit(engine, actor, what, args, "ok") {
        return Err(refused("audit_failed", "This couldn't be logged, so it wasn't done."));
    }
    Ok(())
}

/// Starts a change that installs an app (`install_app`, the pack's name, with `joins` saying how each of its types
/// joins the model), updates one to its pack's newer version (`update_app`, with `joins` for the types that adds) or
/// uninstalls one (`uninstall_app`). Each is a change to the live model, reviewed part by part and published like any other, and the person reviews and publishes it in Build's Changes. The worker works it out,
/// and checks the app's views against the model it makes.
fn start_app_change(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let name = next_name(engine, "app");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string()]);
    let update = body.get("update_app").is_some();
    let given = body.get("install_app").or_else(|| body.get("update_app"));
    let is_install = body.get("install_app").is_some();
    let has_take_over = body
        .get("joins")
        .and_then(Value::as_object)
        .is_some_and(|m| m.values().any(|v| v.get("take_over").and_then(Value::as_str).is_some_and(|s| !s.is_empty())));
    if let Some(app) = given {
        let Some(app) = app.as_str().filter(|a| is_a_plain_name(a)) else {
            let (what, key) = if update { ("update", "update_app") } else { ("install", "install_app") };
            return refused_with_fix("bad_app", format!("Say which app to {what}, by its name."), &format!("Send `{key}` with an app's name from Build's Apps, such as `crm`."));
        };
        match packs_dir().map(|d| d.join(app)).filter(|d| d.join("app.yaml").is_file()) {
            Some(pack) => args.extend([if update { "--update-app" } else { "--install-app" }.to_string(), pack.display().to_string()]),
            // An app the workspace wrote is read from the store by the worker, and checked again as it installs.
            None if is_custom_app(engine, app) => args.extend([if update { "--update-custom-app" } else { "--install-custom-app" }.to_string(), app.to_string()]),
            None => return refused_with_fix("no_such_app", format!("There's no app called `{app}`."), "Pick one from Build's Apps."),
        }
        if let Some(joins) = body.get("joins").filter(|j| !j.is_null()) {
            if !joins.is_object() {
                return refused_with_fix("bad_joins", "`joins` says how each of the app's types joins the model.", "Send a map such as { \"Client\": { \"link\": \"Customer\" } }, or leave it out to add every type as it is.");
            }
            args.extend(["--joins".to_string(), joins.to_string()]);
        }
    } else {
        let Some(app) = body["uninstall_app"].as_str().filter(|a| is_a_plain_name(a)) else {
            return refused_with_fix("bad_app", "Say which app to uninstall, by its name.", "Send `uninstall_app` with the name of an installed app, such as `crm`.");
        };
        args.extend(["--uninstall-app".to_string(), app.to_string()]);
    }
    args.extend(["--by".to_string(), actor.id.clone()]);
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_none() {
        keep_starter(engine, actor, &name);
        if let Some(app) = given.and_then(Value::as_str) {
            let _ = engine.client.execute("UPDATE sepia.onboardings SET installs_pack = $2 WHERE name = $1", &[&name, &app]);
        }
        // A clean built-in pack install (no take-overs), update or uninstall requested with `publish: true` by an admin
        // cleared for everything approves and publishes immediately so it takes one click while still keeping the full
        // versioned record in Build's Changes for rollback. An update that lets anyone see or do more with what's there
        // already waits for someone to look at it, and so does an app that sends something nobody has reviewed.
        let lowers = started["lowers"].as_i64().unwrap_or(0) > 0;
        let sends = given.and_then(Value::as_str).is_some_and(|app| !crate::build::writes_waiting(engine, app).is_empty());
        let can_quick_publish = body["publish"] == true && may_manage(engine, actor) && (!is_install || !has_take_over) && !lowers && !sends;
        if can_quick_publish {
            if let Some(published) = approve_and_publish(engine, actor, worker, &name, true) {
                started["published"] = published;
            }
        }
    }
    started
}

/// Approves every part of a change Sepia worked out whole and publishes it, as whoever asked, for a one-click install,
/// uninstall or change of an app's tabs. It still keeps the full versioned record in Build's Changes, for rollback.
/// A change of an app's tabs leaves the model as it is, so it approves nothing: its parts keep the approvals they
/// carried, and a part the live model left unreviewed stays so. `None` if the approval didn't go through, so the change
/// waits in Changes.
fn approve_and_publish(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, name: &str, approve_parts: bool) -> Option<Value> {
    if approve_parts {
        let mut approve = onboard("approve", name);
        approve.extend(["--by".to_string(), actor.id.clone()]);
        let approved = answer(worker.run(&approve), "onboard");
        if approved.get("error").is_some() {
            return None;
        }
    }
    let mut publish = onboard("publish", name);
    publish.extend(["--by".to_string(), actor.id.clone(), "--out".to_string(), worker.model_dir.display().to_string()]);
    let mut published = answer(worker.run(&publish), "onboard");
    if published.get("error").is_none() {
        keep_admins_cleared(engine, actor, &worker.model_dir);
        read_now(engine, actor, worker, &mut published, false);
    }
    Some(published)
}

/// Reads the sources once a change is published, so what it brings is there without waiting for the next sync's turn.
/// One that only adds what Sepia keeps itself is in the store already (`applied`), and needs no reading.
fn read_now(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, published: &mut Value, reads: bool) {
    if reads || published["applied"]["sync"].is_null() {
        let args = vec!["sync".to_string(), worker.model_dir.display().to_string()];
        let mut started = start_run_as(engine, &actor.id, worker, "sync", None, args.clone());
        // A sync that's going already may have read the model as it was, so one more follows it.
        if started["error"] == "busy" {
            let (worker, by) = (worker.clone(), actor.id.clone());
            std::thread::spawn(move || sync_next(&worker, &by, &args));
            started = json!({ "kind": "sync", "started": true });
        }
        published["sync"] = started;
    }
}

/// Syncs once the sync that's going is over, unless another has started by then: that one reads what's published.
fn sync_next(worker: &Worker, by: &str, args: &[String]) {
    let Ok(mut client) = Client::connect(&worker.store, NoTls) else { return };
    let Ok(now) = client.query_one("SELECT COALESCE(max(id), 0) FROM sepia.pipeline_runs", &[]) else { return };
    let last: i64 = now.get(0);
    for _ in 0..LONGEST_RUN_HOURS * 60 * 30 {
        std::thread::sleep(std::time::Duration::from_secs(2));
        match client.query_one("SELECT EXISTS (SELECT 1 FROM sepia.pipeline_runs WHERE kind = 'sync' AND id > $1)", &[&last]) {
            Ok(r) if !r.get::<_, bool>(0) => {}
            _ => return,
        }
        match open_run(&mut client, by, "sync", None) {
            Ok(Some(id)) => {
                let _ = sepia_schema::events::notify(&mut client, "work", None);
                run_open(worker, id, args);
                return;
            }
            Ok(None) => {}
            Err(_) => return,
        }
    }
}

/// Whether the workspace, or an AI, saved an app of this name in Sepia.
fn is_custom_app(engine: &mut Engine<'_>, app: &str) -> bool {
    engine.client.query_opt("SELECT 1 FROM sepia.packs WHERE id = $1 AND origin <> 'builtin'", &[&app]).ok().flatten().is_some()
}

/// A pack's files from what `sepia.packs` keeps, by path.
fn files_of(value: &Value) -> std::collections::BTreeMap<String, String> {
    value.as_object().into_iter().flatten().filter_map(|(path, text)| Some((path.clone(), text.as_str()?.to_string()))).collect()
}

/// The packs a workspace or an AI saved in Sepia, read as a built-in one is, with who saved each and when, and which of
/// their operations a person has reviewed. A pack that can't be read says why instead.
fn custom_packs(engine: &mut Engine<'_>) -> Vec<(Result<sepia_schema::apps::Pack, String>, Value)> {
    let rows = engine
        .client
        .query("SELECT id, files, created_by, updated_at::text, origin, reviewed_operations FROM sepia.packs WHERE origin <> 'builtin' ORDER BY id", &[])
        .unwrap_or_default();
    rows.iter()
        .map(|r| {
            let (id, files): (String, Value) = (r.get(0), r.get(1));
            let files = files_of(&files);
            let pack = sepia_schema::apps::pack_from_files(&id, &files);
            let text = |f: &str| files.get(f).cloned();
            let saved = json!({
                "ontology_yaml": text("ontology.yaml"), "app_yaml": text("app.yaml"), "bindings_yaml": text("bindings.yaml"), "files": files,
                "created_by": r.get::<_, Option<String>>(2), "updated_at": r.get::<_, Option<String>>(3), "origin": r.get::<_, String>(4),
                "reviewed_operations": r.get::<_, Value>(5),
            });
            (pack, saved)
        })
        .collect()
}

/// Keeps the built-in packs Sepia ships in `sepia.packs` too, as they are in their folder, so every pack is in one
/// place in one format. The folder is what installs them, so this only mirrors it.
fn mirror_builtin_packs(engine: &mut Engine<'_>, packs: &[Result<sepia_schema::apps::Pack, String>]) {
    for pack in packs.iter().flatten() {
        let name = pack.app.get("name").and_then(serde_norway::Value::as_str).unwrap_or(&pack.id).to_string();
        let _ = engine.client.execute(
            "INSERT INTO sepia.packs (id, origin, name, language, files, updated_at) VALUES ($1, 'builtin', $2, $3, $4, now())
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, language = EXCLUDED.language, files = EXCLUDED.files, updated_at = now()
             WHERE sepia.packs.origin = 'builtin' AND sepia.packs.files IS DISTINCT FROM EXCLUDED.files",
            &[&pack.id, &name, &pack.language, &json!(pack.files)],
        );
    }
}

/// The version of an installed app and of its pack where the pack's is newer, so it can be updated: the pack says
/// something else than the files the app was installed from, and isn't an earlier version. `None` when there's nothing
/// newer, or Sepia didn't keep those files.
fn newer(engine: &mut Engine<'_>, record: &Value, pack: &sepia_schema::apps::Pack) -> Option<Value> {
    let change = record["change"].as_str()?.to_string();
    let files: Value = engine.client.query_opt("SELECT files FROM sepia.app_files WHERE change = $1 AND app = $2", &[&change, &pack.id]).ok().flatten()?.get(0);
    let (from, to) = (record["version"].as_i64().unwrap_or(1), sepia_schema::apps::version_of(pack));
    (to >= from && !sepia_schema::apps::same_files(&files_of(&files), &pack.files)).then(|| json!({ "from": from, "to": to }))
}

/// The live model's staged transforms, as its folder holds them.
fn live_transforms(worker: &Worker) -> Option<String> {
    std::fs::read_to_string(worker.model_dir.join(sepia_schema::transforms::FILE)).ok().filter(|t| !t.trim().is_empty())
}

/// Saves an app the workspace writes (`POST /api/manager/apps/save`): `id`, and its `files` by path as a pack's folder
/// holds them (`ontology.yaml`, `app.yaml`, and if it has them `bindings.yaml`, `transforms.yaml`,
/// `connectors/<system>.yaml` and `templates/<file>`), or only its `ontology_yaml`, `app_yaml` and `bindings_yaml`.
/// It's the same pack a built-in one is, checked by the same checker, as installing it would be, against the live model,
/// with `joins` if given, before it's kept: its YAML, its types compiled into the model, every view against what that
/// makes, and its three gates (`sepia_schema::apps::custom_problems`): a profile holds no host or secret, a transform
/// fills nothing less protected than its sources, and its templates stay in the sandbox. Saving installs nothing: it's
/// offered in Build's Apps, and installing it is a change like any other. Each operation its profiles bring that the
/// model doesn't have waits for a person's review before it runs, and saving its profiles again empties that review.
pub fn save_custom_app(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    save_pack(engine, actor, worker, body, "workspace")
}

pub(crate) fn save_pack(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value, origin: &str) -> Value {
    let id = body["id"].as_str().unwrap_or_default().trim().to_string();
    if let Err(no) = managing_apps(engine, actor, "apps.save", &json!({ "id": id, "origin": origin })) {
        return no;
    }
    let mut files = files_of(&body["files"]);
    for (key, file) in [("ontology_yaml", "ontology.yaml"), ("app_yaml", "app.yaml"), ("bindings_yaml", "bindings.yaml")] {
        if let Some(text) = body[key].as_str().filter(|t| !t.trim().is_empty() || file != "bindings.yaml") {
            files.insert(file.to_string(), text.to_string());
        }
    }
    if !files.contains_key("ontology.yaml") || !files.contains_key("app.yaml") {
        return refused_with_fix("bad_app", "Give the app's `ontology_yaml` and `app_yaml`.", "Send both as text, as a pack's ontology.yaml and app.yaml hold them, or all its files in `files`.");
    }
    let unsaved = |problems: Vec<String>| json!({ "error": "invalid_app", "message": format!("`{id}` wasn't saved, because {}", problems.first().cloned().unwrap_or_default()), "problems": problems, "fix": "Fix what each problem says, then save again." });
    let pack = match sepia_schema::apps::pack_from_files(&id, &files) {
        Ok(pack) => pack,
        Err(why) => return unsaved(vec![why]),
    };
    if packs_dir().is_some_and(|d| d.join(&id).join("app.yaml").is_file()) {
        return unsaved(vec![format!("Sepia has a built-in app called `{id}`. Give yours another name, such as `{id}_own`.")]);
    }
    let live = match sepia_ontology::read_dir(&worker.model_dir) {
        Ok(live) => live,
        Err(_) => return refused_with_fix("no_live_model", "Sepia couldn't read the live model to check the app against.", "Tell whoever runs Sepia."),
    };
    let problems = sepia_schema::apps::custom_problems(&pack, live.bindings.as_deref().unwrap_or_default());
    if !problems.is_empty() {
        return unsaved(problems);
    }
    // The model the app would install into: the live one, without the app if an earlier save of it is installed, so it
    // doesn't clash with itself.
    let installed = engine.installed_apps().unwrap_or_default();
    let mut model = live.clone();
    let mut transforms = live_transforms(worker);
    if let Some(record) = installed.iter().find(|a| a["app"] == id.as_str()) {
        let bindings = model.bindings.clone().unwrap_or_default();
        match (sepia_schema::apps::uninstall(&model.ontology, record), sepia_schema::apps::uninstall_bindings(&bindings, record), sepia_schema::apps::uninstall_transforms(transforms.as_deref(), record)) {
            (Ok(ontology), Ok(bindings), Ok(without)) => {
                model.connectors = sepia_schema::apps::uninstall_connectors(&model.connectors, record, &bindings);
                model.ontology = ontology;
                model.bindings = Some(bindings);
                transforms = without;
            }
            (Err(why), _, _) | (_, Err(why), _) | (_, _, Err(why)) => return unsaved(vec![why]),
        }
    }
    let needs: Vec<String> = pack.app.get("needs").and_then(serde_norway::Value::as_sequence).into_iter().flatten().filter_map(serde_norway::Value::as_str).map(str::to_string).collect();
    if let Some(missing) = needs.iter().find(|n| !installed.iter().any(|a| a["app"] == n.as_str())) {
        return unsaved(vec![format!("The app needs `{missing}`, which isn't installed. Install it from Build's Apps first, or take it out of `needs`.")]);
    }
    let needed: Vec<Value> = installed.iter().filter(|a| needs.iter().any(|n| a["app"] == n.as_str())).cloned().collect();
    let joins = body.get("joins").cloned().unwrap_or(Value::Null);
    let checked = match sepia_schema::apps::dry_run_with(&model, transforms.as_deref(), &pack, &joins, &needed) {
        Ok(checked) => checked,
        Err(problems) => return unsaved(problems),
    };
    let name = pack.app.get("name").and_then(serde_norway::Value::as_str).unwrap_or(&id).to_string();
    // A review is of an operation as it was: one saved otherwise asks for it again.
    let before = engine.client.query_opt("SELECT files, reviewed_operations FROM sepia.packs WHERE id = $1", &[&id]).ok().flatten();
    let reviewed = match before.as_ref().map(|row| (sepia_schema::apps::pack_from_files(&id, &files_of(&row.get::<_, Value>(0))), row.get::<_, Value>(1))) {
        Some((Ok(was), reviewed)) => sepia_schema::apps::still_reviewed(&reviewed, &was.connectors, &pack.connectors),
        _ => json!({}),
    };
    let saved = engine.client.execute(
        "INSERT INTO sepia.packs (id, origin, name, language, files, reviewed_operations, created_by, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, now())
         ON CONFLICT (id) DO UPDATE SET origin = EXCLUDED.origin, name = EXCLUDED.name, language = EXCLUDED.language, files = EXCLUDED.files,
           reviewed_operations = EXCLUDED.reviewed_operations, created_by = EXCLUDED.created_by, updated_at = now()",
        &[&id, &origin, &name, &pack.language, &json!(pack.files), &reviewed, &actor.id],
    );
    if saved.is_err() {
        return refused_with_fix("failed", "The app couldn't be saved.", "Try again, and tell whoever runs Sepia if it keeps happening.");
    }
    let to_review: Vec<String> = sepia_schema::apps::new_operations(&pack, &model.connectors).into_iter().filter(|op| reviewed.get(op).is_none()).collect();
    json!({ "saved": id, "name": name, "checked": checked, "installed": installed.iter().any(|a| a["app"] == id.as_str()), "to_review": to_review })
}

/// Reviews the new operations a pack a workspace or an AI wrote brings (`POST /api/manager/apps/review`): `id`, and the
/// `operations` reviewed, each written `system.operation`. Each is a write to another system, so only a person who may
/// manage apps reviews it, signed in as themselves, never an agent or a token (decision 6: adding a write to another
/// system always needs a person). From then on, an action calling it runs as any action does, through its approvals and
/// the outbox. Says what's reviewed and what still waits.
pub fn review_operations(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let id = body["id"].as_str().unwrap_or_default().to_string();
    let asked: Vec<String> = body["operations"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    if actor.kind != "person" || actor.via.is_some() {
        audit(engine, actor, "apps.review", &json!({ "id": id, "operations": asked }), "refused");
        return refused_with_fix("people_only", "Only a person reviews what an app sends to another system, signed in as themselves.", "Ask a person who may manage apps to review it in Build's Apps.");
    }
    if let Err(no) = managing_apps(engine, actor, "apps.review", &json!({ "id": id, "operations": asked })) {
        return no;
    }
    let Some(row) = engine.client.query_opt("SELECT files, reviewed_operations FROM sepia.packs WHERE id = $1 AND origin <> 'builtin'", &[&id]).ok().flatten() else {
        return refused_with_fix("no_such_app", format!("There's no app called `{id}` that a workspace or an AI wrote."), "Pick one from Build's Apps. A built-in app's operations need no review.");
    };
    let pack = match sepia_schema::apps::pack_from_files(&id, &files_of(&row.get::<_, Value>(0))) {
        Ok(pack) => pack,
        Err(why) => return refused_with_fix("invalid_app", why, "Save the app again with what's wrong fixed."),
    };
    let offered = pack.operations();
    if asked.is_empty() {
        return refused_with_fix("bad_operations", "Say which operations you reviewed.", &format!("Send `operations`, each written system.operation, from {}.", offered.join(", ")));
    }
    if let Some(unknown) = asked.iter().find(|op| !offered.contains(op)) {
        return refused_with_fix("unknown_operation", format!("The app has no operation `{unknown}`."), &format!("Its operations are {}.", offered.join(", ")));
    }
    let mut reviewed: Value = row.get(1);
    if !reviewed.is_object() {
        reviewed = json!({});
    }
    for op in &asked {
        reviewed[op] = json!({ "by": actor.id, "at": now_text(engine) });
    }
    if engine.client.execute("UPDATE sepia.packs SET reviewed_operations = $2 WHERE id = $1", &[&id, &reviewed]).is_err() {
        return refused_with_fix("failed", "The review couldn't be kept.", "Try again, and tell whoever runs Sepia if it keeps happening.");
    }
    let waiting: Vec<&String> = offered.iter().filter(|op| reviewed.get(op.as_str()).is_none()).collect();
    json!({ "app": id, "reviewed": reviewed, "waiting": waiting })
}

/// The time the store says it is, as text.
fn now_text(engine: &mut Engine<'_>) -> String {
    engine.client.query_one("SELECT now()::text", &[]).map(|r| r.get(0)).unwrap_or_default()
}

/// An installed app's views, for its settings (`GET /api/manager/apps/views/<app>`): its `app.yaml` as it's installed,
/// as JSON and as YAML, and for each type a tab is over, what a column could show and which enums a board could group
/// by. Only whoever may manage apps reads it, and they're cleared for the whole model.
pub fn app_views(engine: &mut Engine<'_>, actor: &Actor, app: &str) -> Value {
    if let Err(no) = managing_apps(engine, actor, "apps.views", &json!({ "app": app })) {
        return no;
    }
    let installed = engine.installed_apps().unwrap_or_default();
    let Some(record) = installed.iter().find(|a| a["app"] == app) else {
        return refused_with_fix("not_found", format!("`{app}` isn't installed."), "Install it from Build's Apps first.");
    };
    let views = sepia_schema::apps::views_of(record);
    let yaml = serde_norway::to_string(&views).unwrap_or_default();
    let ontology = &engine.compiled.ontology;
    let mut types = serde_json::Map::new();
    for ty in views["entries"].as_array().into_iter().flatten().filter_map(|e| e["type"].as_str()) {
        let Some(t) = ontology.object_types.get(ty) else { continue };
        let mut columns: Vec<Value> = t.properties.iter().map(|(n, p)| json!({ "path": n, "kind": p.ty, "meaning": p.meaning })).collect();
        columns.extend(t.functions.iter().filter(|(_, f)| f.over != "set").map(|(n, f)| json!({ "path": n, "kind": f.returns, "meaning": f.meaning })));
        columns.extend(t.links.iter().map(|(n, l)| json!({ "path": n, "kind": "link", "to": l.to, "meaning": l.meaning })));
        let groups: Vec<&String> = t.properties.iter().filter(|(_, p)| p.ty == "enum" && !p.values.is_empty()).map(|(n, _)| n).collect();
        let moves: Vec<&String> = t.actions.keys().collect();
        types.insert(ty.to_string(), json!({ "columns": columns, "group_by": groups, "actions": moves, "title": t.title }));
    }
    json!({ "app": app, "views": views, "app_yaml": yaml, "types": types })
}

/// Changes an installed app's tabs from its settings (`POST /api/manager/apps/edit-views`): `app`, and what its views
/// become, as `app_yaml` text or as `views` (its name, icon and `entries`). It's a change in Build's Changes, checked
/// against the live model as an install is, reviewed and published like any other; with `publish: true`, someone who
/// may manage publishes it at once. The model itself doesn't change.
pub fn edit_app_views(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let app = body["app"].as_str().unwrap_or_default().to_string();
    if let Err(no) = managing_apps(engine, actor, "apps.edit_views", &json!({ "app": app, "publish": body["publish"] })) {
        return no;
    }
    if !is_a_plain_name(&app) {
        return refused_with_fix("bad_app", "Say which app's tabs to change, by its name.", "Send `app` with an installed app's name, such as `crm`.");
    }
    let views: Value = if let Some(text) = body["app_yaml"].as_str() {
        match serde_norway::from_str::<serde_norway::Value>(text) {
            Ok(yaml) => serde_json::to_value(yaml).unwrap_or(Value::Null),
            Err(e) => return json!({ "error": "invalid_app", "message": format!("The app.yaml isn't YAML: {e}."), "problems": [format!("The app.yaml isn't YAML: {e}.")], "fix": "Fix it where the message says, then save again." }),
        }
    } else if body["views"].is_object() {
        body["views"].clone()
    } else {
        return refused_with_fix("bad_views", "Say what the app's tabs become.", "Send `app_yaml` as text, or `views` with its name, icon and entries, as the app's settings read them.");
    };
    let name = next_name(engine, "app");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--edit-views".to_string(), app.clone(), "--views".to_string(), views.to_string(), "--by".to_string(), actor.id.clone()]);
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_some() {
        // What the check found, one problem to a line, so the settings can show each beside the YAML.
        if let Some(message) = started["message"].as_str() {
            started["problems"] = json!([message]);
        }
        return started;
    }
    keep_starter(engine, actor, &name);
    if body["publish"] == true && may_manage(engine, actor) {
        if let Some(published) = approve_and_publish(engine, actor, worker, &name, false) {
            started["published"] = published;
        }
    }
    started
}

/// The model's types a pack's type could join, best first: those whose name or other names match its name or other
/// names, as a reviewer would suggest.
fn suggested_joins(engine: &Engine<'_>, pack_type: &str, definition: &serde_norway::Value) -> Vec<Value> {
    let lower = |s: &str| s.to_lowercase();
    let mut theirs: Vec<String> = vec![lower(pack_type)];
    theirs.extend(definition.get("aliases").and_then(serde_norway::Value::as_sequence).into_iter().flatten().filter_map(serde_norway::Value::as_str).map(lower));
    engine
        .compiled
        .ontology
        .object_types
        .iter()
        .filter(|(name, t)| std::iter::once(lower(name)).chain(t.aliases.iter().map(|a| lower(a))).any(|n| theirs.contains(&n)))
        .map(|(name, t)| json!({ "type": name, "meaning": t.meaning, "owned_by_sepia": engine.owned.contains(name) }))
        .collect()
}

/// Build's Apps: every pack Sepia has, what each adds, which of the model's types its types could join, and whether
/// it's installed. Only whoever may install sees it, so it shows the whole model; each call is on the record.
pub fn app_store(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Err(no) = managing_apps(engine, actor, "apps", &json!({})) {
        return no;
    }
    let installed = engine.installed_apps().unwrap_or_default();
    // The built-in packs, then those the workspace or an AI saved in Sepia, each marked with who saved it and when. The
    // built-in ones are kept in `sepia.packs` too, as their folder has them.
    let builtin_packs = packs_dir().map(|dir| sepia_schema::apps::read_packs(&dir)).unwrap_or_default();
    mirror_builtin_packs(engine, &builtin_packs);
    let mut packs: Vec<(Result<sepia_schema::apps::Pack, String>, Value)> = builtin_packs.into_iter().map(|p| (p, Value::Null)).collect();
    let builtin = !packs.is_empty();
    packs.extend(custom_packs(engine));
    if packs.is_empty() && !builtin {
        return json!({ "apps": [], "problem": "Sepia can't find its apps. Set SEPIA_APPS to the folder that holds them, such as samples/apps." });
    }
    // Which systems with a login meet a capability an app asks for: those whose profile, the model's or the app's own,
    // says it `meets` it. A capability an app declares itself, such as `crm`, is met by the source of its name. A login
    // is given where Sepia runs, or sealed in Build's Connect.
    let sealed: Vec<String> = engine.client.query("SELECT source FROM sepia.source_logins", &[]).unwrap_or_default().into_iter().map(|r| r.get(0)).collect();
    let standard: Vec<String> = sepia_ontology::load::standard().1.keys().cloned().collect();
    let live_meets: Vec<(String, Vec<String>)> = engine.compiled.profiles.iter().map(|(system, p)| (system.clone(), p.meets.clone())).collect();
    let connected_for = |capability: &str, pack: &sepia_schema::apps::Pack| -> Vec<String> {
        let mut systems: std::collections::BTreeSet<String> = live_meets.iter().filter(|(_, meets)| meets.iter().any(|m| m == capability)).map(|(s, _)| s.clone()).collect();
        for (system, text) in &pack.connectors {
            let profile: serde_norway::Value = serde_norway::from_str(text).unwrap_or(serde_norway::Value::Null);
            let meets = match profile.get("meets") {
                Some(serde_norway::Value::String(one)) => vec![one.clone()],
                Some(serde_norway::Value::Sequence(list)) => list.iter().filter_map(serde_norway::Value::as_str).map(str::to_string).collect(),
                _ => Vec::new(),
            };
            if meets.iter().any(|m| m == capability) {
                systems.insert(system.clone());
            }
        }
        if !standard.iter().any(|c| c == capability) {
            systems.insert(capability.to_string());
        }
        systems.into_iter().filter(|s| crate::sources::login_set(s) || sealed.contains(s)).collect()
    };
    let mut apps = Vec::new();
    for (pack, custom) in packs {
        let pack = match pack {
            Ok(pack) => pack,
            Err(why) => {
                apps.push(json!({ "problem": why }));
                continue;
            }
        };
        let app = &pack.app;
        let text = |key: &str| app.get(key).and_then(serde_norway::Value::as_str).map(str::to_string);
        let problems = sepia_schema::apps::check_shape(app);
        let joins: Vec<String> = app.get("joins").and_then(serde_norway::Value::as_sequence).into_iter().flatten().filter_map(serde_norway::Value::as_str).map(str::to_string).collect();
        let mut types = Vec::new();
        let (mut actions, mut flags) = (0, 0);
        for (name, definition) in &pack.types {
            let Some(name) = name.as_str() else { continue };
            let count = |section: &str| definition.get(section).and_then(serde_norway::Value::as_mapping).map(|m| m.len()).unwrap_or(0);
            actions += count("actions");
            flags += definition.get("rules").and_then(serde_norway::Value::as_mapping).into_iter().flatten().filter(|(_, r)| r.get("kind").and_then(serde_norway::Value::as_str) == Some("flag")).count();
            let level = definition.get("security").and_then(|s| s.get("read")).and_then(|r| r.get("level")).and_then(serde_norway::Value::as_str);
            let aliases: Vec<&str> = definition.get("aliases").and_then(serde_norway::Value::as_sequence).into_iter().flatten().filter_map(serde_norway::Value::as_str).collect();
            // `joins` marks a type the pack expects a firm to have already, so the sheet links it by default.
            let mut entry = json!({
                "type": name,
                "meaning": definition.get("meaning").and_then(serde_norway::Value::as_str),
                "aliases": aliases,
                "level": level,
                "in_the_model": engine.compiled.ontology.object_types.contains_key(name),
                "joins": joins.iter().any(|j| j == name),
            });
            if joins.iter().any(|j| j == name) || engine.compiled.ontology.object_types.contains_key(name) {
                entry["could_join"] = json!(suggested_joins(engine, name, definition));
            }
            types.push(entry);
        }
        let was = installed.iter().find(|a| a["app"] == pack.id.as_str());
        let waiting: Option<String> = engine
            .client
            .query_opt("SELECT name FROM sepia.onboardings WHERE $1 IN (seed->'app'->>'install', seed->'app'->>'update') AND state NOT IN ('published', 'abandoned') ORDER BY name DESC LIMIT 1", &[&pack.id])
            .ok()
            .flatten()
            .map(|r| r.get(0));
        // What the app asks to be connected, as capabilities, and whether a system meeting each it needs is.
        let (needs_capability, optional_capability) = pack.capabilities();
        let mut connected_sources: Vec<String> = Vec::new();
        for capability in needs_capability.iter().chain(&optional_capability) {
            for source in connected_for(capability, &pack) {
                if !connected_sources.contains(&source) {
                    connected_sources.push(source);
                }
            }
        }
        let update = was.and_then(|record| newer(engine, record, &pack));
        let source_ready = needs_capability.iter().all(|c| !connected_for(c, &pack).is_empty());
        let needs_source = needs_capability.iter().find(|c| connected_for(c, &pack).is_empty()).or(needs_capability.first()).cloned();
        let optional_source = optional_capability.first().cloned();
        // Each operation a workspace's or an AI's pack brings that the model didn't have, until a person reviews it.
        let to_review: Vec<String> = if custom.is_null() {
            Vec::new()
        } else {
            let pending: Vec<String> = match was {
                Some(record) => record["reviews_needed"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
                None => pack.operations().into_iter().filter(|op| !op.split_once('.').is_some_and(|(system, name)| engine.compiled.profiles.get(system).is_some_and(|p| p.operations.contains_key(name)))).collect(),
            };
            pending.into_iter().filter(|op| custom["reviewed_operations"].get(op.as_str()).is_none()).collect()
        };
        apps.push(json!({
            "app": pack.id,
            "name": text("name"),
            "icon": text("icon"),
            "summary": text("summary"),
            "version": app.get("version").and_then(serde_norway::Value::as_i64).unwrap_or(1),
            "needs": app.get("needs").and_then(serde_norway::Value::as_sequence).into_iter().flatten().filter_map(serde_norway::Value::as_str).collect::<Vec<_>>(),
            // The capability it needs that isn't connected, or else its first, and the first it may use, as the screens
            // ask to connect one.
            "needs_source": needs_source,
            "optional_source": optional_source,
            "needs_capability": needs_capability,
            "optional_capability": optional_capability,
            "language": pack.language,
            "to_review": to_review,
            "source_ready": source_ready,
            "connected_sources": connected_sources,
            "types": types,
            "actions": actions,
            "flags": flags,
            "agents": serde_json::to_value(app.get("agents")).unwrap_or(Value::Null),
            "installed": was.map(|a| json!({ "version": a["version"], "change": a["change"], "by": a["installed_by"], "types": a["types"], "links": a["links"], "taken_over": a["taken_over"] })),
            // The version it can be updated from and to, when the pack is newer than what's installed.
            "update": update,
            "in_review": waiting,
            "problems": problems,
            "custom": if custom.is_null() { Value::Null } else { custom },
        }));
    }
    json!({ "apps": apps })
}

/// Drafts fixes for the problems with the data, as Sepia: starts a fix from the live model for each problem a change to
/// the model can fix that has none yet, and drafts each fix it started once its profile is done. It does nothing
/// until a model is set for modelling. The draft never lets a model see values it isn't cleared for, since only a
/// person can allow that, so a model not cleared for values drafts from what failed by its shape. The server calls
/// this every minute, after the schedule. Each step is on the record in the pipeline's runs, as started by Sepia.
pub fn draft_fixes(engine: &mut Engine<'_>, worker: &Worker) -> Vec<Value> {
    sweep(engine);
    let due = match crate::health::fixes_due(engine) {
        Ok(due) => due,
        Err(_) => return Vec::new(),
    };
    let mut done = Vec::new();
    for step in due {
        if let Some(name) = step["draft"].as_str() {
            done.push(start_run_as(engine, crate::health::SEPIA, worker, "draft", Some(name), onboard("draft", name)));
        } else {
            let mut started = start_from_live(engine, None, worker, &step["start"]);
            started["for"] = step["for"].clone();
            done.push(started);
        }
    }
    done
}

/// Watch, the fourth move: drafts the rule a watch asks for, as the person, through the guard and on the record, and
/// starts the change that adds it to the live model, for whoever looks after the model to review and publish. Anyone
/// who may read what they watch may watch it, without Build. The change, its words and its rule are kept at what the
/// rule names, never more than the person may read, so they show in Build only to someone cleared for all of it.
pub fn watch(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let drafted = engine.call(actor, "watch", body);
    if drafted.get("error").is_some() {
        return drafted;
    }
    if !engine.compiled.bindings.as_ref().is_some_and(|b| !b.bindings.is_empty()) {
        return refused_with_fix("needs_a_live_model", "A watch adds a rule to the live model, and there isn't one yet.", "Ask whoever looks after the model to publish one first.");
    }
    let inputs = match sepia_ontology::read_dir(&worker.model_dir) {
        Ok(inputs) => inputs,
        Err(_) => return refused_with_fix("no_live_model", "Sepia couldn't read the live model to add the rule to.", "Tell whoever runs Sepia."),
    };
    let need = match crate::tools::watch::rule_need(&inputs, &drafted) {
        Ok(need) => need,
        Err(why) => return refused_with_fix("cant_draft", format!("This watch doesn't make a rule the live model can hold. {why}"), "Watch it another way, or ask whoever looks after the model."),
    };
    // What the rule reads was the person's to read already, and nothing it names may be above them either.
    if !actor.clearance.covers(&need) {
        return refused_with_fix("not_cleared", "This watch would name something you can't read.", "Watch only what you can see.");
    }
    let said = drafted["said"].as_str().unwrap_or_default().to_string();
    let rule = drafted["rule"].as_str().unwrap_or_default().to_string();
    let watch = json!({
        "type": drafted["type"],
        "name": drafted["name"],
        "definition": drafted["definition"],
        "security": drafted["security"],
        "goal": format!("Watch: {said}"),
        "summary": "Sepia wrote this rule from a watch, with no model. It adds one rule, which raises signals once it's published, and loads nothing new.",
    });
    let name = next_name(engine, "watch");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--watch".to_string(), watch.to_string(), "--by".to_string(), actor.id.clone()]);
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_some() {
        return started;
    }
    let level = need.level as i32;
    let compartments: Vec<String> = need.compartments.iter().cloned().collect();
    let held: Vec<String> = actor.clearance.compartments.iter().cloned().collect();
    let _ = engine.client.execute("UPDATE sepia.onboardings SET started_by = $2, started_level = $3, started_compartments = $4 WHERE name = $1", &[&name, &actor.id, &level, &compartments]);
    let kept = engine.client.query_one(
        "INSERT INTO sepia.watches (watched_by, level, compartments, about, said, rule, need_level, need_compartments, change) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
        &[&actor.id, &(actor.clearance.level as i32), &held, &drafted["about"], &said, &rule, &level, &compartments, &name],
    );
    let Ok(kept) = kept else {
        return refused_with_fix("store_unavailable", "The watch couldn't be kept.", "Try again, and tell whoever runs Sepia if it keeps happening.");
    };
    let watch: i64 = kept.get(0);
    started["watch"] = json!({ "id": watch, "rule": rule, "said": said, "change": name });
    // A pattern a case found ends the case with its rule, on the record as the person's own call (I6).
    if let Some(case) = drafted["about"]["investigation"].as_i64() {
        let ended = engine.call(actor, "end_case", &json!({ "investigation": case, "how": "rule", "watch": watch }));
        if ended.get("error").is_some() {
            return ended;
        }
        started["ended"] = ended["ended"].clone();
    }
    started
}

/// Starts an onboarding: a name, a goal, and the sources it reads. Their logins have to be where Sepia runs already,
/// because a login is never typed into Sepia. With `fix`, `grow` or `gap`, the draft starts from the live model instead.
pub fn start_onboarding(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    if body.get("roll_back").is_some() {
        if let Err(no) = changing(engine, actor, "onboarding.roll_back", body) {
            return no;
        }
        return start_rollback(engine, actor, worker, body);
    }
    if body.get("add_types").is_some() {
        if let Err(no) = changing(engine, actor, "onboarding.add_types", body) {
            return no;
        }
        return start_adding_types(engine, actor, worker, body);
    }
    if body.get("from_file").is_some() || body.get("add_fields").is_some() {
        return start_from_a_file(engine, actor, worker, body);
    }
    if ["install_app", "update_app", "uninstall_app"].iter().any(|key| body.get(key).is_some()) {
        if let Err(no) = managing_apps(engine, actor, "onboarding.app", body) {
            return no;
        }
        return start_app_change(engine, actor, worker, body);
    }
    let live = engine.compiled.bindings.as_ref().is_some_and(|b| !b.bindings.is_empty());
    // With a model live, every change starts from it. A model from nothing replaces whatever's there, so it's for
    // someone cleared for everything.
    let adds_sources = body["sources"].as_array().is_some_and(|s| !s.is_empty());
    let allowed = if adds_sources {
        sourcing(engine, actor, "onboarding.start", &crate::sources::on_record(body))
    } else if live {
        changing(engine, actor, "onboarding.start", body)
    } else {
        looking(engine, actor, "onboarding.start", body)
    };
    if let Err(no) = allowed {
        return no;
    }
    if body.get("gap").is_some() && !live {
        return refused_with_fix("needs_a_live_model", "A change from gaps grows the live model, and there isn't one yet.", "Start the model from a source first.");
    }
    // An empty workspace has no live model to grow, so a source added to it, as Connect adds one, drafts its first
    // model from nothing instead.
    let first_model = !live && crate::live::is_empty(engine.compiled) && adds_sources && body.get("grow").is_some() && body.get("fix").is_none() && body.get("gap").is_none();
    if !first_model && (body.get("fix").is_some() || body.get("grow").is_some() || body.get("gap").is_some()) {
        return start_from_live(engine, Some(actor), worker, body);
    }
    if first_model && let Some((open, first)) = open_change(engine, actor) {
        let adding = match given_sources(engine, body) {
            Ok(adding) => adding,
            Err(no) => return no,
        };
        let goal = body["grow"].as_str().unwrap_or_default().trim();
        if goal.is_empty() {
            return refused("missing_goal", "Say what the firm wants to achieve, so the draft knows what to model.");
        }
        return join_change(engine, actor, worker, &open, first, goal, &adding);
    }
    let named = if first_model { next_name(engine, "first") } else { body["name"].as_str().unwrap_or_default().trim().to_string() };
    let name = named.as_str();
    let goal = body[if first_model { "grow" } else { "goal" }].as_str().unwrap_or_default().trim();
    if !is_a_plain_name(name) {
        return refused("bad_name", "A name is lowercase letters, digits and underscores, starting with a letter.");
    }
    if goal.is_empty() {
        return refused("missing_goal", "Say what the firm wants to achieve, so the draft knows what to model.");
    }
    // With a model live, a new source grows it: the draft starts from the live model, keeps its approvals, and only
    // what's new needs reviewing. Publishing a new model would replace the live one whole.
    if engine.compiled.bindings.as_ref().is_some_and(|b| !b.bindings.is_empty()) {
        let live: Vec<&String> = engine.compiled.bindings.iter().flat_map(|b| b.sources.keys()).collect();
        let new_sources: Vec<Value> = body["sources"].as_array().into_iter().flatten().filter(|s| !live.iter().any(|l| s["name"].as_str() == Some(l.as_str()))).cloned().collect();
        let adding = match given_sources(engine, &json!({ "sources": new_sources })) {
            Ok(adding) => adding,
            Err(no) => return no,
        };
        let mut args = onboard("start", name);
        args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--goal".to_string(), goal.to_string(), "--by".to_string(), actor.id.clone()]);
        match source_args(engine, &adding) {
            Ok(more) => args.extend(more),
            Err(no) => return no,
        }
        let mut started = answer(worker.run(&args), "onboard");
        if started.get("error").is_some() {
            return started;
        }
        keep_starter(engine, actor, name);
        if let Err(no) = adopt_sources(engine, name, &adding) {
            return no;
        }
        started["grows_live_model"] = json!(true);
        started["profile"] = start_runs_in_turn(engine, &actor.id, worker, name);
        return started;
    }
    let adding = match given_sources(engine, body) {
        Ok(adding) => adding,
        Err(no) => return no,
    };
    // A model from nothing has no profiles to start from, so a source read through one joins once a model is live.
    if let Some(declared) = adding.iter().find(|g| g.profile.is_some()) {
        return no_profile_yet(&declared.name);
    }
    let mut args = onboard("start", name);
    args.extend(["--goal".to_string(), goal.to_string()]);
    match source_args(engine, &adding) {
        Ok(more) => args.extend(more),
        Err(no) => return no,
    }
    // The same levels as the live model, so a person's clearance means the same in the new one.
    args.extend(["--levels".to_string(), engine.compiled.ontology.levels.join(",")]);
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_none() {
        keep_starter(engine, actor, name);
        // The first model, from Connect, is profiled and drafted straight away, as growing a live model is.
        if first_model {
            if let Err(no) = adopt_sources(engine, name, &adding) {
                return no;
            }
            started["first_model"] = json!(true);
            started["profile"] = start_runs_in_turn(engine, &actor.id, worker, name);
        }
    }
    started
}

/// After the first model is published over an empty workspace, whoever may manage the workspace is cleared for the
/// new model's compartments too, so the first admin stays cleared for everything, as they were made. Without it, a first
/// model with compartments would leave nobody able to manage Sepia. Only when an admin publishes it, only an empty
/// workspace's admins, at the top level, and only once, since there's no model to publish over an empty workspace after
/// it. It's on the record, and says who it cleared.
pub fn keep_admins_cleared(engine: &mut Engine<'_>, by: &Actor, model_dir: &std::path::Path) -> Vec<String> {
    if !crate::live::is_empty(engine.compiled) || !may_manage(engine, by) {
        return Vec::new();
    }
    let Ok(published) = crate::live::load(model_dir) else { return Vec::new() };
    let (levels, compartments) = (&published.ontology.levels, &published.ontology.compartments);
    // The first model keeps the empty workspace's levels, so the top means the same in both.
    let Some(top) = engine.compiled.ontology.levels.last().filter(|top| levels.last() == Some(*top)) else { return Vec::new() };
    if compartments.is_empty() {
        return Vec::new();
    }
    let cleared = engine.client.query(
        "UPDATE sepia.actors SET compartments = ARRAY(SELECT DISTINCT unnest(compartments || $2::text[]) ORDER BY 1)
          WHERE kind = 'person' AND disabled_at IS NULL AND level = $1 AND (model_limit IS NULL OR model_limit = $1) AND NOT compartments @> $2::text[]
          RETURNING id",
        &[top, compartments],
    );
    let ids: Vec<String> = match cleared {
        Ok(rows) => rows.iter().map(|r| r.get(0)).collect(),
        Err(e) => {
            eprintln!("sepia: the first model's compartments couldn't be given to the empty workspace's admins, so give them in Settings: {e}");
            return Vec::new();
        }
    };
    if !ids.is_empty() {
        let args = json!({ "people": ids, "compartments": compartments });
        engine.log_helper(by, "first_model.clear_admins", &args, "ok");
    }
    ids
}

/// One onboarding, with what a reviewer needs and how its last step went.
pub fn onboarding(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, name: &str) -> Value {
    if let Err(no) = looking(engine, actor, "onboarding", &json!({ "name": name })) {
        return no;
    }
    if !is_a_plain_name(name) {
        return no_such_onboarding();
    }
    let mut shown = answer(worker.run(&onboard("show", name)), "onboard");
    if shown.get("error").is_some() {
        return shown;
    }
    shown["run"] = engine
        .client
        .query_opt(&format!("SELECT {RUN_COLUMNS} FROM sepia.pipeline_runs WHERE about = $1 ORDER BY id DESC LIMIT 1"), &[&name])
        .ok()
        .flatten()
        .map(|r| run_json(&r))
        .unwrap_or(Value::Null);
    shown["modelling_endpoint"] = engine.client.query_opt("SELECT endpoint FROM sepia.ai_jobs WHERE job = 'modelling'", &[]).ok().flatten().map(|r| json!(r.get::<_, String>(0))).unwrap_or(Value::Null);
    shown
}

/// A step of an onboarding: profile, draft, approve, request changes, publish or abandon. The person signed in is the
/// one it's on the record as, so `--by` is no longer only someone's word.
pub fn onboarding_step(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, name: &str, body: &Value) -> Value {
    let step = body["do"].as_str().unwrap_or_default();
    if let Err(no) = changing(engine, actor, &format!("onboarding.{step}"), &json!({ "name": name, "body": body })) {
        return no;
    }
    if !is_a_plain_name(name) {
        return no_such_onboarding();
    }
    // A change all of whose parts are above the person is one they can't see, so they can't act on it either.
    let parts = match engine.change_parts(name) {
        Ok(parts) => parts,
        Err(_) => return refused("failed", "The change couldn't be read."),
    };
    let exists = engine.client.query_opt("SELECT 1 FROM sepia.onboardings WHERE name = $1", &[&name]).ok().flatten().is_some();
    let changed: Vec<_> = parts.iter().filter(|p| p.is_a_change()).collect();
    if !exists || (!changed.is_empty() && !changed.iter().any(|p| actor.clearance.covers(&p.need))) {
        return no_such_onboarding();
    }
    let everything = may_manage(engine, actor);
    let by = || vec!["--by".to_string(), actor.id.clone()];
    match step {
        "profile" => start_run(engine, actor, worker, "profile", Some(name), onboard("profile", name)),
        // Reads its sources and drafts it again, such as after one couldn't be reached.
        "again" => start_runs_in_turn(engine, &actor.id, worker, name),
        "leave_out" => {
            let going = engine.client.query_opt("SELECT 1 FROM sepia.pipeline_runs WHERE about = $1 AND finished_at IS NULL", &[&name]);
            if !matches!(going, Ok(None)) {
                return refused("busy", "Sepia is working on this change. Wait for it to finish.");
            }
            answer(worker.run(&onboard("leave-out", name)), "onboard")
        }
        "draft" => {
            if let Some(endpoint) = body["endpoint"].as_str().filter(|e| !e.is_empty()) {
                let current = engine.client.query_opt("SELECT endpoint FROM sepia.ai_jobs WHERE job = 'modelling'", &[]).ok().flatten().map(|r| r.get::<_, String>(0));
                if current.as_deref() != Some(endpoint) {
                    // Which model drafts is a setting for every change, and what it may receive is set in Build's Agents.
                    if !everything {
                        return refused_with_fix("not_cleared_for_everything", "Choosing which model drafts changes is for someone cleared for everything.", "Draft with the model set for modelling, or ask someone cleared for everything to choose another.");
                    }
                    if let Err(why) = sepia_gateway::assign(&mut engine.client, "modelling", endpoint) {
                        return refused("bad_endpoint", why);
                    }
                }
            }
            if body["allow_samples"] == true && !everything {
                return refused_with_fix(
                    "not_cleared_for_everything",
                    "Letting a model see values is for someone cleared for everything, because values nobody has classified count as the highest level.",
                    "Draft without it, so the model sees names, statistics and shapes, or ask someone cleared for everything.",
                );
            }
            let mut args = onboard("draft", name);
            if body["allow_samples"] == true {
                args.push("--allow-samples".to_string());
                args.extend(by());
            }
            start_run(engine, actor, worker, "draft", Some(name), args)
        }
        "approve" => {
            // A person approves only what they're cleared to read, all of it, in the live model and the draft.
            let wanted: Vec<String> = body["parts"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            // A part the change takes out isn't in the draft, so there's nothing of it to approve.
            let mine: Vec<String> = parts.iter().filter(|p| !p.is_removed() && actor.clearance.covers(&p.need)).map(|p| p.part.clone()).collect();
            if wanted.iter().any(|w| !mine.contains(w)) {
                return refused_with_fix("not_a_part_you_may_review", "That isn't a part of this change you may review.", "Approve the parts the change shows you. Someone cleared for the others reviews them.");
            }
            let approving = if wanted.is_empty() { mine } else { wanted };
            if approving.is_empty() {
                return refused_with_fix("nothing_to_approve", "There's nothing in this change you may review.", "Someone cleared for its parts reviews them.");
            }
            let mut args = onboard("approve", name);
            args.extend(by());
            for part in approving {
                args.extend(["--part".to_string(), part]);
            }
            answer(worker.run(&args), "onboard")
        }
        "request_changes" => {
            let notes = body["notes"].as_str().unwrap_or_default().trim();
            if notes.is_empty() {
                return refused("missing_notes", "Say what should change.");
            }
            let mut args = onboard("request-changes", name);
            args.extend(by());
            args.extend(["--notes".to_string(), notes.to_string()]);
            answer(worker.run(&args), "onboard")
        }
        "publish" => {
            // Something above the person that this change would break waits for someone cleared for it, who sees what
            // breaks. The person is told only that there is something, never what or how much.
            match engine.change_breaks_above(actor, name) {
                Ok(false) => {}
                Ok(true) => {
                    return refused_with_fix(
                        "breaks_above_you",
                        "Something you aren't cleared for would break if this change were published, so it waits for someone cleared for it to review and publish it.",
                        "Ask someone cleared for more of the model to review and publish it.",
                    );
                }
                Err(_) => return refused("failed", "What the change would break couldn't be read."),
            }
            let mut args = onboard("publish", name);
            args.extend(by());
            args.extend(["--out".to_string(), worker.model_dir.display().to_string()]);
            let reads: bool = engine
                .client
                .query_opt("SELECT COALESCE(seed->>'kind', 'new') IN ('new', 'grow', 'fix') OR COALESCE(jsonb_array_length(seed->'added_sources'), 0) > 0 FROM sepia.onboardings WHERE name = $1", &[&name])
                .ok()
                .flatten()
                .is_some_and(|r| r.get(0));
            let mut published = answer(worker.run(&args), "onboard");
            if published.get("error").is_none() {
                keep_admins_cleared(engine, actor, &worker.model_dir);
                read_now(engine, actor, worker, &mut published, reads);
            }
            published
        }
        "abandon" => answer(worker.run(&onboard("abandon", name)), "onboard"),
        _ => refused("bad_step", "That isn't a step of onboarding."),
    }
}
