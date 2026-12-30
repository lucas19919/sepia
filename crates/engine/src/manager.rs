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

mod apps;
mod changes;
mod runs;
mod sources;

pub use apps::*;
pub use changes::*;
pub use runs::*;
pub use sources::*;
use crate::{Actor, Engine};
use sepia_schema::table;
use serde_json::{Value, json};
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
    /// Where drafts keep the samples they read, if not in `data/onboarding`. Two stores can each have a draft of the same
    /// name, so those that run from one folder need a place each.
    pub drafts_dir: Option<PathBuf>,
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
    /// a sealed login, so the engine asks it, after the guard has said the file may be opened. `raw`, if given, is
    /// where the file's own bytes are written.
    pub(crate) fn open_file(&self, source: &str, path: &str, raw: Option<&std::path::Path>) -> Value {
        let mut args = vec!["open-file".to_string(), self.model_dir.display().to_string(), "--source".into(), source.to_string()];
        if let Some(raw) = raw {
            args.extend(["--raw".to_string(), raw.display().to_string()]);
        }
        self.run_given(&args, None, Some(&json!({ "path": path }).to_string()))
    }

    /// Reads the text of a file put on a record, as the document engine reads a file a lake holds: `{"document": ...}`,
    /// or `"document": null` with `no_text` for a file it can't read text from. At most `scans` of its scanned pages
    /// are read now. The file is only read, on this machine.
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
        if let Some(dir) = &self.drafts_dir {
            command.env("SEPIA_DRAFTS_DIR", dir);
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
