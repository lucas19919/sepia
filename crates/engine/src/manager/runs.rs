//! The worker's runs: starting one, keeping it, and which are due by their schedule.

use super::*;
use crate::{Actor, Engine};
use postgres::{Client, NoTls};
use serde_json::{Value, json};

/// A run that's been going longer than any should was left behind by a server that stopped.
pub(super) fn sweep(engine: &mut Engine<'_>) {
    let left = stopped("The server stopped before this finished, so what it found wasn't kept.", "Run it again.");
    let swept = engine.client.execute(
        "UPDATE sepia.pipeline_runs SET finished_at = now(), ok = false, result = $1 WHERE finished_at IS NULL AND started_at < now() - make_interval(hours => $2)",
        &[&left, &LONGEST_RUN_HOURS],
    );
    if matches!(swept, Ok(n) if n > 0) {
        engine.notice("work", None);
    }
}

pub(super) fn run_json(r: &postgres::Row) -> Value {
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

pub(super) const RUN_COLUMNS: &str = "id, kind, about, started_by, started_at::text, finished_at::text, ok, result";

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

/// Starts a long step in the background. Only one runs at a time for each thing, or two drafts could write over each
/// other, and two syncs would wait on each other anyway.
pub(super) fn start_run(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, kind: &str, about: Option<&str>, args: Vec<String>) -> Value {
    start_run_as(engine, &actor.id, worker, kind, about, args)
}

pub(super) fn start_run_as(engine: &mut Engine<'_>, started_by: &str, worker: &Worker, kind: &str, about: Option<&str>, args: Vec<String>) -> Value {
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
pub(super) fn hold(worker: &Worker, change: &str) -> Option<Client> {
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

/// Profiles a change's sources, and drafts it straight after if a model is set for modelling, as whoever started it.
/// The draft never lets a model see values it isn't cleared for: only a person cleared for everything can allow that,
/// and they do it with Draft again.
pub(super) fn start_runs_in_turn(engine: &mut Engine<'_>, by: &str, worker: &Worker, name: &str) -> Value {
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

/// Syncs once the sync that's going is over, unless another has started by then: that one reads what's published.
pub(super) fn sync_next(worker: &Worker, by: &str, args: &[String]) {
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
