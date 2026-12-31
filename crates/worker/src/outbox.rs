//! Sends what actions call out for. Every attempt is on record before anything leaves, so a call that may have gone
//! out is never sent again by accident. One that's safe to repeat is retried with the same key. Any other that may
//! have gone out is `unknown` at once, which changes nothing and waits for a person.

use crate::Args;
use crate::Problem as Failure;
use crate::source::{Connectors, Written};
use postgres::Client;
use sepia_actions::{Acting, Problem, RUN_FIELDS, Run, Target, flags};
use sepia_ontology::check::Checker;
use sepia_ontology::{Compiled, compile_full, read_dir};
use sepia_schema::changes::{Changes, Mark};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MOST_ATTEMPTS: i32 = 5;
const TICK: Duration = Duration::from_secs(2);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// How many days after it was approved something that was never tried is still sent. What it says may no longer be
/// true, and nobody expects it any more, such as when an install that sent nothing is updated to one that does.
const TOO_LONG_AGO: i32 = 7;

/// How often each mail system's inbox is read for replies.
const READ_INBOX_EVERY: Duration = Duration::from_secs(30);

fn problem(code: &str, message: String, fix: &str) -> Vec<Failure> {
    vec![Failure::new(code, "outbox", message, fix)]
}

/// Checks every flag, or only those that `changes` could have moved. What was loaded or done stands either way, so a
/// failure here is only reported, and the next round catches up.
pub fn refresh_flags(client: &mut Client, compiled: &Compiled, changes: Option<&Changes>) -> Value {
    let checker = Checker::from_compiled(&compiled);
    match flags::refresh_for(client, compiled, &checker, changes) {
        Ok(result) => result,
        Err(e) => json!({ "problem": format!("The flags weren't checked: {e}") }),
    }
}

/// Reads and compiles the model in the folder the worker was given.
fn load(dir: &Path) -> Result<Compiled, Vec<Failure>> {
    let inputs = read_dir(dir).map_err(|e| problem("cannot_read", format!("Can't read the model: {e}"), "Point at a folder holding ontology.yaml."))?;
    compile_full(&inputs).map_err(|outcome| outcome.errors.iter().map(|d| Failure::new(&d.code, &d.path, d.message.clone(), d.fix.clone())).collect::<Vec<_>>())
}

/// How often the folder is looked at again for a model the store was loaded with and the folder didn't hold yet.
const LOOK_AGAIN: Duration = Duration::from_secs(10);

/// How long the search over documents and email waits after it couldn't be brought up to date.
const PASSAGES_AGAIN: Duration = Duration::from_secs(600);

/// What carries over from one model to the next.
struct Rounds {
    /// The newest change an action made that the flags were checked after.
    seen: Option<i64>,
    /// Where in the history they were last checked, and the model's version then.
    checked: Option<(String, Mark)>,
    last_full: Instant,
    first: bool,
    inbox_read: Option<Instant>,
    /// When the search over documents and email may next be brought up to date. It waits longer after a failure, such
    /// as when the embedding model isn't there.
    passages_due: Option<Instant>,
    /// The store's version last looked for in the folder and not found there, and when.
    tried: Option<(String, Instant)>,
    /// The store's version the log last said nothing was sent for, so it says so once rather than every round.
    said: Option<Option<String>>,
}

/// Tells the thread reading files to end once the rounds beside it have, however they did.
struct Ends<'a>(&'a AtomicBool);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// What one model's rounds ended in.
enum Served {
    /// `--once` finished its round.
    Done(Value),
    /// The store was loaded with the model now in the folder, such as when a change was published, so the rounds go on
    /// with that.
    Moved(Box<Compiled>),
}

pub fn run(args: &Args) -> Result<Value, Vec<Failure>> {
    let mut compiled = load(&args.model)?;
    let mut client = sepia_schema::connect_store(&args.store).map_err(|e| problem("store_unreachable", e.message().to_string(), e.fix()))?;
    let failed = |e: &dyn std::fmt::Display| problem("worker_failed", format!("The worker failed: {e}"), "This is a bug in the worker. Report it.");
    client.batch_execute("SET TIME ZONE 'UTC'; SET standard_conforming_strings = on;").map_err(|e| failed(&e))?;
    sepia_schema::ensure_system_tables(&mut client).map_err(|e| problem("store_not_upgraded", e.message().to_string(), e.fix()))?;
    // Only one at a time, because the check that a call hasn't already started relies on it.
    let alone: bool = client.query_one("SELECT pg_try_advisory_lock(7364923)", &[]).map_err(|e| failed(&e))?.get(0);
    if !alone {
        return Err(problem("already_running", "Another outbox worker is running on this store.".to_string(), "Stop it, or leave it to do the work."));
    }
    let connectors = Connectors::new(args.python.clone(), args.connectors.clone(), Some(args.model.join("connectors")));
    let mut rounds = Rounds { seen: None, checked: None, last_full: Instant::now(), first: true, inbox_read: None, passages_due: None, tried: None, said: None };
    loop {
        // Dedicated ingest (file reads) and heavy (OCR scans, passage embeddings) lane threads run beside the fast
        // outbox loop so heavy compute never stalls action delivery, mail, filing, or inbox replies.
        let over = AtomicBool::new(false);
        let served = std::thread::scope(|scope| {
            let _ends = Ends(&over);
            if !args.once {
                scope.spawn(|| crate::reading::keep_reading(args, &compiled, &over));
                scope.spawn(|| crate::scans::keep_reading(args, &compiled, &over));
                scope.spawn(|| keep_embedding(args, &compiled, &over));
            }
            serve(&mut client, args, &compiled, &connectors, &mut rounds)
        });
        match served? {
            Served::Done(result) => return Ok(result),
            Served::Moved(next) => {
                eprintln!("sepia: the outbox now sends with model {}", next.version);
                compiled = *next;
                // The new model's flags and mailboxes are looked at straight away.
                rounds.first = true;
                rounds.inbox_read = None;
                rounds.tried = None;
            }
        }
    }
}

/// The folder's model, if the store was loaded with it: what a publish or a sync leaves once it's done. A version the
/// folder didn't hold is looked for again only after a while, so the folder isn't compiled on every round.
fn moved_to(args: &Args, rounds: &mut Rounds, latest: &str) -> Option<Box<Compiled>> {
    if rounds.tried.as_ref().is_some_and(|(version, at)| version == latest && at.elapsed() < LOOK_AGAIN) {
        return None;
    }
    rounds.tried = Some((latest.to_string(), Instant::now()));
    load(&args.model).ok().filter(|next| next.version == latest).map(Box::new)
}

/// Sends with one model, round after round, until `--once` is done or the store moves to another model.
fn serve(client: &mut Client, args: &Args, compiled: &Compiled, connectors: &Connectors, rounds: &mut Rounds) -> Result<Served, Vec<Failure>> {
    let failed = |e: &dyn std::fmt::Display| problem("worker_failed", format!("The worker failed: {e}"), "This is a bug in the worker. Report it.");
    let checker = Checker::from_compiled(&compiled);
    *checker.diags.borrow_mut() = Default::default();
    let acting = Acting::new(compiled, &checker);
    loop {
        // Told to stop, as `docker stop` does: nothing is being sent between rounds, so it stops here.
        if crate::stopping::requested() {
            return Ok(Served::Done(json!({ "stopped": true })));
        }
        let version: Option<String> = client.query_opt("SELECT version FROM sepia.syncs ORDER BY id DESC LIMIT 1", &[]).map_err(|e| failed(&e))?.map(|r| r.get(0));
        // A model that isn't the one the store was loaded with could have stale levels, so nothing goes out with it. If
        // the folder holds the store's model now, the worker moves to it, with every check the new model makes.
        if version.as_deref() != Some(compiled.version.as_str()) {
            if let Some(next) = version.as_deref().and_then(|latest| moved_to(args, rounds, latest)) {
                return Ok(Served::Moved(next));
            }
            let message = "The store was loaded with a different model, so nothing was sent.".to_string();
            if args.once {
                return Err(problem("model_mismatch", message, "Sync with this model, or run this with the model the store has."));
            }
            // A new install has nothing loaded yet, so there's nothing to say.
            if version.is_some() && rounds.said.as_ref() != Some(&version) {
                eprintln!("sepia: {message}");
                rounds.said = Some(version);
            }
            std::thread::sleep(TICK);
            continue;
        }
        let mut sent = Vec::new();
        let due = client.query("SELECT run_id FROM sepia.outbox WHERE finished_at IS NULL AND next_attempt <= now() ORDER BY run_id", &[]).map_err(|e| failed(&e))?;
        for row in &due {
            // What's being sent is finished first, and what's next waits in the outbox for the next start.
            if crate::stopping::requested() {
                return Ok(Served::Done(json!({ "sent": sent, "stopped": true })));
            }
            let id: i64 = row.get(0);
            match send(client, &acting, connectors, id) {
                Ok(state) => sent.push(json!({ "run": id, "state": state })),
                // It stays in the outbox, and the next round tries again. Stopping would hold up everything else.
                Err(e) => {
                    eprintln!("sepia: run {id} couldn't be handled: {e}");
                    sent.push(json!({ "run": id, "state": "pending", "problem": e.to_string() }));
                }
            }
        }
        // An action can change what other records' flags depend on, and a flag can depend on the date.
        let newest: Option<i64> = client.query_one("SELECT max(id) FROM sepia.history WHERE run_id IS NOT NULL", &[]).map_err(|e| failed(&e))?.get(0);
        let whole = rounds.first || rounds.last_full.elapsed() > DAY;
        let flags = if newest != rounds.seen || whole {
            rounds.seen = newest;
            let now = Mark::now(client).map_err(|e| failed(&e))?;
            // Only what changed since the last check is checked again, by this or by a sync, and everything once a day.
            let since = match rounds.checked.take().filter(|(version, _)| !whole && *version == compiled.version) {
                Some((_, mark)) => Some(mark.later(Mark::kept(client, &compiled.version, None).map_err(|e| failed(&e))?)),
                None => None,
            };
            if since.is_none() {
                rounds.last_full = Instant::now();
                rounds.first = false;
            }
            let result = match &since {
                Some(mark) => flags::refresh_since(client, compiled, &checker, mark),
                None => flags::refresh(client, compiled, &checker, None),
            };
            match result {
                Ok(result) => {
                    rounds.checked = Some((compiled.version.clone(), now));
                    result
                }
                Err(e) => json!({ "problem": format!("The flags weren't checked: {e}") }),
            }
        } else {
            Value::Null
        };
        let mail = send_mail(client, compiled, connectors).map_err(|e| failed(&e))?;
        // Links for people outside: each link, code and signed copy, with its secret made as it's sent.
        let public = crate::public::send_due(client, compiled, connectors).map_err(|e| failed(&e))?;
        // Documents queued to be filed into the firm's file store, each tried again on its own if it fails.
        let filed = crate::filing::file_due(client, compiled, connectors).map_err(|e| failed(&e))?;
        // The audit log, in batches, to the firm's SIEM, where one is set up in Settings.
        let siem = sepia_core::audit::send_to_sink(client).map_err(|e| failed(&e))?;
        // Mail the server pushed is read at once, rather than at the next half minute.
        let replies = if crate::push::pushed() || rounds.inbox_read.is_none_or(|at| at.elapsed() >= READ_INBOX_EVERY) {
            rounds.inbox_read = Some(Instant::now());
            json!(crate::inbox::read_replies(client, compiled, connectors).map_err(|e| failed(&e))?)
        } else {
            Value::Null
        };
        // Files, scans, and embeddings run inline only for `--once`; in daemon mode they run on their own ingest/heavy
        // lane threads so heavy ONNX compute never blocks the fast outbox loop.
        let read = if args.once { json!(crate::reading::read_once(client, compiled, connectors).map_err(|e| failed(&e))?) } else { Value::Null };
        let scans = if args.once { json!(crate::scans::read_once(client, compiled, connectors).map_err(|e| failed(&e))?) } else { Value::Null };
        let passages = if args.once && rounds.passages_due.is_none_or(|due| due <= Instant::now()) {
            rounds.passages_due = Some(Instant::now() + READ_INBOX_EVERY);
            match sepia_search::passages::catch_up(client, compiled, &checker) {
                Ok(embedded) => {
                    if embedded >= sepia_search::passages::MOST_A_ROUND {
                        rounds.passages_due = None;
                    }
                    json!({ "embedded": embedded })
                }
                Err(e) => {
                    rounds.passages_due = Some(Instant::now() + PASSAGES_AGAIN);
                    eprintln!("sepia: new documents and email are found by their words only for now: {e}");
                    json!({ "problem": e.to_string() })
                }
            }
        } else {
            Value::Null
        };
        if args.once {
            return Ok(Served::Done(json!({ "sent": sent, "mail": mail, "read": read, "scans": scans, "passages": passages, "public": public, "filed": filed, "siem": siem, "replies": replies, "flags": flags })));
        }
        std::thread::sleep(TICK);
    }
}

/// Heavy-lane background loop that embeds new document and email passages on its own store connection, so ONNX
/// inference never blocks fast outbox dispatch.
fn keep_embedding(args: &Args, compiled: &Compiled, over: &AtomicBool) {
    let checker = Checker::from_compiled(compiled);
    let over = || over.load(Ordering::SeqCst) || crate::stopping::requested();
    let mut store: Option<Client> = None;
    while !over() {
        let wait = (|| -> Result<Duration, Box<dyn std::error::Error>> {
            let client = match store.as_mut() {
                Some(client) => client,
                None => {
                    let mut client = sepia_schema::connect_store(&args.store).map_err(|e| e.message().to_string())?;
                    client.batch_execute("SET TIME ZONE 'UTC'; SET standard_conforming_strings = on;")?;
                    store.insert(client)
                }
            };
            let loaded: Option<String> = client.query_opt("SELECT version FROM sepia.syncs ORDER BY id DESC LIMIT 1", &[])?.map(|r| r.get(0));
            if loaded.as_deref() != Some(compiled.version.as_str()) {
                return Ok(LOOK_AGAIN);
            }
            match sepia_search::passages::catch_up(client, compiled, &checker) {
                Ok(embedded) if embedded >= sepia_search::passages::MOST_A_ROUND => Ok(Duration::ZERO),
                Ok(_) => Ok(READ_INBOX_EVERY),
                Err(e) => {
                    eprintln!("sepia: new documents and email are found by their words only for now: {e}");
                    Ok(PASSAGES_AGAIN)
                }
            }
        })()
        .unwrap_or_else(|e| {
            eprintln!("sepia: passage embedding paused: {e}");
            store = None;
            PASSAGES_AGAIN
        });
        let since = Instant::now();
        while since.elapsed() < wait && !over() {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// Why a run shouldn't go out now, if it shouldn't. Things may have changed since it was approved, so the
/// limits are checked once more.
fn reason_to_stop(txn: &mut postgres::Transaction<'_>, acting: &Acting<'_>, run: &Run) -> Result<Option<String>, Problem> {
    let Some(action) = acting.action_of(&run.ty, &run.action) else { return Ok(Some("The model no longer has this action, so it wasn't sent.".to_string())) };
    let values = acting.bind(action, &run.params)?;
    let target = Target { ty: &run.ty, id: run.object_id.as_deref(), name: &run.action, action, values };
    if !acting.allowed(txn, &target)? {
        return Ok(Some("It's no longer allowed, so it wasn't sent.".to_string()));
    }
    acting.check_call(txn, &target)?;
    Ok(None)
}

/// Whether a store error will come back every time, like a value that no longer fits, rather than passing, like
/// a lost connection or a deadlock.
fn lasting(error: &postgres::Error) -> bool {
    error.code().is_some_and(|code| !["08", "40", "53", "57", "58"].iter().any(|class| code.code().starts_with(class)))
}

/// Moves one run on, and returns the state it's in afterwards.
fn send(client: &mut Client, acting: &Acting<'_>, connectors: &Connectors, id: i64) -> Result<String, Problem> {
    let compiled = acting.compiled;
    let mut txn = client.transaction()?;
    let row = txn.query_one(&format!("SELECT {RUN_FIELDS}, state FROM sepia.runs WHERE id = $1 FOR UPDATE"), &[&id])?;
    let mut run = Run::from_row(&row);
    run.follow_merges(&mut txn)?;
    let state: String = row.get(5);
    if state != "pending" {
        finish(&mut txn, id)?;
        txn.commit()?;
        return Ok(state);
    }
    // Until it's first tried, the next attempt is due from when it was approved.
    let waiting = txn.query_one("SELECT system, operation, params, idempotency_key, attempts, attempts = 0 AND next_attempt < now() - make_interval(days => $2) FROM sepia.outbox WHERE run_id = $1", &[&id, &TOO_LONG_AGO])?;
    let (system, operation, params, key, attempts): (String, String, Value, String, i32) = (waiting.get(0), waiting.get(1), waiting.get(2), waiting.get(3), waiting.get(4));
    let too_old: bool = waiting.get(5);
    let idempotent = compiled.profiles.get(&system).and_then(|p| p.operations.get(&operation)).is_some_and(|o| o.idempotent);

    // If this can't go ahead, it stops here, rather than holding the action up forever.
    txn.batch_execute("SAVEPOINT checking")?;
    let stop = match reason_to_stop(&mut txn, acting, &run) {
        Ok(None) if too_old => Some(format!("It was approved more than {TOO_LONG_AGO} days ago and never sent, which is too long ago to send it now. Ask for it again if it's still needed.")),
        Ok(stop) => stop,
        Err(Problem::Refused { message, .. }) => {
            txn.batch_execute("ROLLBACK TO SAVEPOINT checking")?;
            Some(format!("It wasn't sent. {message}"))
        }
        Err(Problem::Store(error)) if lasting(&error) => {
            txn.batch_execute("ROLLBACK TO SAVEPOINT checking")?;
            Some("It wasn't sent, because its limits can't be worked out any more.".to_string())
        }
        Err(other) => return Err(other),
    };
    // A finalized record's PDF goes with it if the call asks for it, and only one the system and whoever asked may get.
    let (sent, stop) = match stop {
        Some(why) => (params.clone(), Some(why)),
        None => match with_finalized(&mut txn, compiled, &run, &system, &params) {
            Ok(sent) => (sent, None),
            Err(why) => (params.clone(), Some(format!("It wasn't sent. {why}"))),
        },
    };
    // An attempt on record with no result means this stopped part way through, so it may have gone out.
    let stop = stop.or_else(|| (attempts > 0 && !idempotent).then(|| "The worker stopped while sending this.".to_string()));
    if let Some(why) = stop {
        let state = nothing_sent(&mut txn, acting, &run, attempts, &why)?;
        log_send(&mut txn, compiled, &run, &system, &operation, &params, attempts, &state)?;
        tell(&mut txn, &run)?;
        txn.commit()?;
        return Ok(state);
    }
    txn.execute("UPDATE sepia.outbox SET attempts = attempts + 1 WHERE run_id = $1", &[&id])?;
    // What leaves the firm is on the record before it leaves, including if this stops part way through.
    log_send(&mut txn, compiled, &run, &system, &operation, &params, attempts + 1, "sending")?;
    // The row lock goes with this, and nothing else sends, because only one worker runs.
    txn.commit()?;

    let connector = connector_of(compiled, &system);
    let written = connectors.write(&system, &connector, &operation, &sent, &key);

    let mut txn = client.transaction()?;
    txn.query_one("SELECT 1 FROM sepia.runs WHERE id = $1 FOR UPDATE", &[&id])?;
    // A sync may have merged its record while the call was out.
    run.follow_merges(&mut txn)?;
    let state = match written {
        Written::Done(result) => {
            // Its local changes are tried apart, because the call has happened whatever they do.
            txn.batch_execute("SAVEPOINT applying")?;
            match acting.finish_done(&mut txn, &run, &result) {
                Ok(()) => {
                    finish(&mut txn, id)?;
                    // A reply in a thread joins it, as it went. It has gone whatever happens here, so a failure is
                    // only reported.
                    txn.batch_execute("SAVEPOINT filing")?;
                    if let Err(e) = crate::inbox::file_sent(&mut txn, compiled, &run, &system, &params, &result) {
                        txn.batch_execute("ROLLBACK TO SAVEPOINT filing")?;
                        eprintln!("sepia: run {id} was sent, and couldn't be put in its thread: {}", sepia_actions::Problem::from(e));
                    }
                    "done".to_string()
                }
                Err(e) => {
                    txn.batch_execute("ROLLBACK TO SAVEPOINT applying")?;
                    txn.execute("UPDATE sepia.runs SET result = $2 WHERE id = $1", &[&id, &acting.declared_result(&run, &result)])?;
                    unknown(&mut txn, id, &format!("The other system accepted this, but its local changes couldn't be applied: {e}"))?
                }
            }
        }
        // A no this time says nothing about an earlier attempt, which may have gone through.
        Written::Rejected(message) => nothing_sent(&mut txn, acting, &run, attempts, &message)?,
        Written::Unsure(message) => {
            if idempotent && attempts + 1 < MOST_ATTEMPTS {
                let wait = 2f64.powi(attempts + 1);
                txn.execute("UPDATE sepia.outbox SET next_attempt = now() + make_interval(secs => $2) WHERE run_id = $1", &[&id, &wait])?;
                "pending".to_string()
            } else {
                unknown(&mut txn, id, &message)?
            }
        }
    };
    log_send(&mut txn, compiled, &run, &system, &operation, &params, attempts + 1, &state)?;
    tell(&mut txn, &run)?;
    txn.commit()?;
    Ok(state)
}

/// Tells the screens open on Sepia that a run and its record changed, once this commits. Only the kind of change, the
/// run's type and its record's level go, and the engine passes them only to whoever may read that record.
fn tell(txn: &mut postgres::Transaction<'_>, run: &Run) -> Result<(), Problem> {
    let level: Option<i32> = match &run.object_id {
        Some(id) => txn.query_opt(&format!("SELECT _level FROM {} WHERE _id = $1", sepia_schema::table(&run.ty)), &[id])?.map(|row| row.get(0)),
        None => None,
    };
    for kind in ["runs", "records", "decisions"] {
        sepia_schema::events::notify_at(txn, kind, Some(&run.ty), level)?;
    }
    Ok(())
}

/// The call's parameters with its record's finalized PDF in `attachments`, when it asks for it with `attach_finalized`.
/// The PDF goes only if its record was finalized, the system may receive it (its level is at most the
/// system's, in no compartment) and whoever asked was cleared for it. Its bytes never go in the audit log: the call is
/// logged as it was asked, with `attach_finalized`.
fn with_finalized(txn: &mut postgres::Transaction<'_>, compiled: &Compiled, run: &Run, system: &str, params: &Value) -> Result<Value, String> {
    let asked = matches!(&params["attach_finalized"], Value::Bool(true)) || params["attach_finalized"] == "true";
    let mut sent = params.clone();
    if let Some(map) = sent.as_object_mut() {
        map.remove("attach_finalized");
    }
    if !asked {
        return Ok(sent);
    }
    let missing = "Its record hasn't been finalized, so it has no document to send. Finalize it first.";
    let Some(object) = &run.object_id else { return Err(missing.to_string()) };
    let store = |_: postgres::Error| "Sepia couldn't read its document. Try again in a minute.".to_string();
    let row = txn
        .query_opt(
            "SELECT d.filename, d.mime_type, d.level, d.compartments, d.bytes, r.writer_level, r.writer_compartments
             FROM sepia.frozen_records f
             JOIN sepia.documents d ON d.id = f.document_id
             JOIN sepia.document_links l ON l.document_id = d.id AND l.object_type = f.object_type AND l.object_id = f.object_id
             JOIN sepia.runs r ON r.id = $3
             WHERE f.object_type = $1 AND f.object_id = $2 AND f.part_of_id IS NULL AND d.bytes IS NOT NULL",
            &[&run.ty, object, &run.id],
        )
        .map_err(store)?;
    let Some(row) = row else { return Err(missing.to_string()) };
    let (level, compartments, writer_level, writer_compartments): (i32, Vec<String>, i32, Vec<String>) = (row.get(2), row.get(3), row.get(5), row.get(6));
    let ont = &compiled.ontology;
    let system_level = compiled.profiles.get(system).and_then(|p| ont.levels.iter().position(|l| *l == p.level)).unwrap_or(0) as i32;
    if level > system_level || !compartments.is_empty() {
        return Err(format!("Its document shows more than {system} may receive. Send it another way, or raise what {system} is cleared for in its profile."));
    }
    if level > writer_level || !compartments.iter().all(|c| writer_compartments.contains(c)) {
        return Err("Whoever asked for it isn't cleared for its document. Ask someone who is to send it.".to_string());
    }
    use base64::Engine as _;
    let bytes: Vec<u8> = row.get(4);
    let attachment = json!({
        "filename": row.get::<_, String>(0),
        "mime_type": row.get::<_, String>(1),
        "content_base64": base64::engine::general_purpose::STANDARD.encode(&bytes),
    });
    sent["attachments"] = json!([attachment]);
    Ok(sent)
}

/// This attempt changed nothing. If an earlier one may have, that's for a person to settle, because what stopped
/// this one could be that the earlier one worked. Otherwise it's rejected, and someone hears about it.
fn nothing_sent(txn: &mut postgres::Transaction<'_>, acting: &Acting<'_>, run: &Run, earlier_attempts: i32, why: &str) -> Result<String, Problem> {
    if earlier_attempts > 0 {
        return unknown(txn, run.id, &format!("An earlier attempt may have gone through, so a person needs to check. {why}"));
    }
    acting.finish_rejected(txn, run, why)?;
    finish(txn, run.id)?;
    Ok("rejected".to_string())
}

fn finish(txn: &mut postgres::Transaction<'_>, id: i64) -> Result<(), Problem> {
    txn.execute("UPDATE sepia.outbox SET finished_at = now() WHERE run_id = $1", &[&id])?;
    Ok(())
}

/// Every call to another system goes in the audit log, under this worker's name. Nobody's clearance applies to
/// the worker, so its level is logged as -1.
#[allow(clippy::too_many_arguments)]
fn log_send(txn: &mut postgres::Transaction<'_>, compiled: &Compiled, run: &Run, system: &str, operation: &str, params: &Value, attempt: i32, outcome: &str) -> Result<(), Problem> {
    let args = json!({ "run": run.id, "system": system, "operation": operation, "params": params, "attempt": attempt });
    let records: Vec<String> = run.object_id.iter().map(|id| format!("{}/{id}", run.ty)).collect();
    let empty: Vec<String> = Vec::new();
    let entry = sepia_core::audit::Entry { actor_id: "outbox", level: -1, compartments: &empty, model_version: &compiled.version, tool: "outbox", args: &args, outcome, records: &records, withheld: &empty, ..Default::default() };
    sepia_core::audit::append(txn, &entry)?;
    Ok(())
}

/// The connector that sends for a system: the one its source names, or else its profile's own.
pub(crate) fn connector_of(compiled: &Compiled, system: &str) -> String {
    compiled
        .bindings
        .as_ref()
        .and_then(|b| b.sources.get(system))
        .map(|s| s.connector.clone())
        .or_else(|| compiled.profiles.get(system).map(|p| p.connector.clone()))
        .unwrap_or_else(|| system.to_string())
}

/// How many of Sepia's own messages one round sends at most.
const MOST_MAIL_PER_ROUND: usize = 200;

/// Whether the person a message was rendered for may still be sent it, at this address. Their account is read as it
/// stands now, so disabling it, lowering their clearance, or changing their address since stops it. A day's digest
/// goes only while they want it, and a board's weekly digest only while it still names them: its key, `board-N-week`,
/// says which.
fn still_for(client: &mut Client, compiled: &Compiled, person: &str, address: &str, level: i32, compartments: &[String], kind: &str, key: &str) -> Result<bool, postgres::Error> {
    let row = client.query_opt(
        "SELECT level, model_limit, compartments, mail_address, mail_digest FROM sepia.actors
         WHERE id = $1 AND kind = 'person' AND disabled_at IS NULL AND mail_address IS NOT NULL",
        &[&person],
    )?;
    let Some(row) = row else { return Ok(false) };
    let levels = &compiled.ontology.levels;
    let index = |name: &str| levels.iter().position(|l| l == name);
    let Some(mut effective) = index(&row.get::<_, String>(0)) else { return Ok(false) };
    if let Some(limit) = row.get::<_, Option<String>>(1) {
        let Some(limit) = index(&limit) else { return Ok(false) };
        effective = effective.min(limit);
    }
    let held: Vec<String> = row.get(2);
    let (now_address, digest): (String, bool) = (row.get(3), row.get(4));
    let wanted = if kind == "board" {
        let named = key.strip_prefix("board-").and_then(|rest| rest.split('-').next()).and_then(|n| n.parse::<i64>().ok());
        match named {
            Some(id) => client.query_opt("SELECT 1 FROM sepia.digests WHERE id = $1 AND kind = 'board' AND person = $2", &[&id, &person])?.is_some(),
            None => false,
        }
    } else {
        digest
    };
    Ok(wanted && now_address == address && effective as i32 >= level && compartments.iter().all(|c| held.contains(c)))
}

/// Sends Sepia's own messages that are due, and says what became of each.
fn send_mail(client: &mut Client, compiled: &Compiled, connectors: &Connectors) -> Result<Vec<Value>, postgres::Error> {
    // A claim older than any send can take means this stopped part way, so it may have gone out.
    client.execute(
        "UPDATE sepia.messages SET state = 'unknown', problem = 'The worker stopped while sending this, so it may have gone out. It isn''t sent again.'
         WHERE kind = 'notice' AND state = 'sending' AND next_attempt < now() - interval '5 minutes'",
        &[],
    )?;
    let mut out = Vec::new();
    for _ in 0..MOST_MAIL_PER_ROUND {
        let claimed = client.query_opt(
            "UPDATE sepia.messages SET state = 'sending', attempts = attempts + 1, next_attempt = now()
             WHERE id = (SELECT id FROM sepia.messages WHERE kind = 'notice' AND state = 'waiting' AND next_attempt <= now() ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED)
             RETURNING id, person, address, system, notice_kind, subject, body, level, compartments, attempts, notice_key",
            &[],
        )?;
        let Some(row) = claimed else { break };
        let (id, person, address, system, kind): (i64, String, String, String, String) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4));
        let (subject, body, level, compartments, attempts): (Option<String>, Option<String>, i32, Vec<String>, i32) = (row.get(5), row.get(6), row.get(7), row.get(8), row.get(9));
        let key: String = row.get(10);
        let finish = |client: &mut Client, state: &str, problem: Option<&str>, message_id: Option<&str>| {
            client.execute(
                "UPDATE sepia.messages SET state = $2, problem = $3, message_key = $4, sent_at = CASE WHEN $2 = 'sent' THEN now() END WHERE id = $1",
                &[&id, &state, &problem, &message_id],
            )
        };
        let (Some(subject), Some(body)) = (subject, body) else {
            finish(client, "dropped", Some("There was nothing to send."), None)?;
            out.push(json!({ "mail": id, "state": "dropped" }));
            continue;
        };
        if !still_for(client, compiled, &person, &address, level, &compartments, &kind, &key)? {
            finish(client, "dropped", Some("Its reader may no longer read it, or isn't at this address or wanting it any more."), None)?;
            out.push(json!({ "mail": id, "state": "dropped" }));
            continue;
        }
        // What leaves the firm is on the record before it leaves.
        let logged = |client: &mut Client, outcome: &str| {
            let args = json!({ "mail": id, "kind": kind, "system": system, "operation": "send", "person": person, "attempt": attempts });
            let empty: Vec<String> = Vec::new();
            let entry = sepia_core::audit::Entry { actor_id: "outbox", level: -1, compartments: &empty, model_version: &compiled.version, tool: "outbox", args: &args, outcome, records: &empty, withheld: &empty, ..Default::default() };
            sepia_core::audit::write(client, &entry)
        };
        logged(client, "sending")?;
        let params = json!({ "to": address, "subject": subject, "text": body });
        let written = connectors.write(&system, &connector_of(compiled, &system), "send", &params, &format!("sepia-mail-{id}"));
        let state = match written {
            Written::Done(result) => {
                finish(client, "sent", None, result["message_id"].as_str())?;
                "sent"
            }
            Written::Rejected(why) => {
                finish(client, "failed", Some(&why), None)?;
                "failed"
            }
            Written::Unsure(why) => {
                finish(client, "unknown", Some(&why), None)?;
                "unknown"
            }
        };
        logged(client, state)?;
        out.push(json!({ "mail": id, "state": state }));
    }
    Ok(out)
}

/// It's left for a person to decide, and never retried by itself.
fn unknown(txn: &mut postgres::Transaction<'_>, id: i64, message: &str) -> Result<String, Problem> {
    txn.execute("UPDATE sepia.runs SET state = 'unknown', message = $2 WHERE id = $1", &[&id, &message])?;
    finish(txn, id)?;
    Ok("unknown".to_string())
}
