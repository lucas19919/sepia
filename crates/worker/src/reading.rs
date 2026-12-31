//! Reads each file a sync found new or changed in a file store, so search finds it by what's in it. It has a
//! connection of its own, so a slow store never holds up the outbox. A file's text is kept at its record's level and
//! compartments, so raising a folder hides what its files say at once. When the store itself fails, no file is blamed.

use crate::Args;
use crate::filing::wait_after;
use crate::source::Connectors;
use postgres::{Client, Transaction};
use sepia_core::files::settle_kind;
use sepia_core::files::{READING, document_of, file_types};
use sepia_ontology::Compiled;
use sepia_ontology::check::Checker;
use sepia_schema::{table, text};
use sepia_search::passages::{Piece, keep};
use sepia_search::scan;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long this waits before it looks again, once everything there is has been read.
const LOOK_AGAIN: Duration = Duration::from_secs(10);
/// How long it waits after the store refused the login, or files kept failing, before it asks the store again.
const STORE_AGAIN: Duration = Duration::from_secs(5 * 60);
/// How many files in a row may fail before it's taken to be the store.
const MOST_FAILING: usize = 3;
/// How many files are looked up at a time.
const A_ROUND: i64 = 50;
/// How long a file that keeps failing waits, in seconds.
const DAILY: i64 = 24 * 60 * 60;
/// How many files are read before the records they name are looked for.
const A_BATCH: usize = 100;
/// The most files `--once` reads.
const MOST_ONCE: usize = 500;

/// The ends of the names of files Sepia finds no text in, which aren't fetched: sound, film, archives, programs,
/// drawings, pictures that are never a page, and the office formats it doesn't read.
const NOT_READ: [&str; 50] = [
    "gif", "svg", "heic", "ico", "psd", "ai", "eps", "raw", "mp3", "wav", "flac", "ogg", "m4a", "aac", "mp4", "mov", "avi", "mkv", "webm", "wmv", "zip", "rar", "7z",
    "gz", "tar", "tgz", "bz2", "iso", "dmg", "exe", "dll", "msi", "apk", "jar", "bin", "dwg", "dxf", "step", "stp", "stl", "ttf", "otf", "woff", "woff2", "doc", "xls", "ppt", "odt", "ods", "odp",
];

/// The ends of the names of pictures, which are read as scans, and not fetched while those aren't read.
const PICTURES: [&str; 7] = ["png", "jpg", "jpeg", "tif", "tiff", "webp", "bmp"];
/// What's said of a picture that wasn't fetched, so it is once scans are read.
const PASSED: &str = "It's a picture, and Sepia isn't reading scans.";

/// A file to read: its record, the source that lists it, and how reading it has gone so far.
struct Due {
    ty: String,
    source: String,
    id: String,
    /// The record's last change, which this reads it at.
    seen: i64,
    attempts: i32,
    /// Whether it has been read here before, so the same file again needs no new passages.
    known: bool,
}

/// What became of one file.
enum Outcome {
    Read,
    /// It's a scan, which `scans` reads next.
    Scan,
    NoText(String),
    TooBig(String),
    Failed(String),
    /// The store refused the login, or there's none: nothing was asked of this file.
    Refused,
}

/// Whether files are read before anyone opens them, which they are until someone turns it off.
fn wanted(client: &mut Client) -> Result<bool, postgres::Error> {
    let kept: Option<Value> = client.query_opt("SELECT value FROM sepia.settings WHERE key = $1", &[&READING])?.map(|r| r.get(0));
    Ok(kept.is_none_or(|v| v["on"] != false))
}

/// Reads files as they're listed and as they change, and looks for the records every new document names, until `over`.
/// It stops between files, and a file it was stopped in the middle of is read the next time.
pub fn keep_reading(args: &Args, compiled: &Compiled, over: &AtomicBool) {
    let files = !file_types(compiled).is_empty();
    let connectors = Connectors::new(args.python.clone(), args.connectors.clone(), Some(args.model.join("connectors")));
    let over = || over.load(Ordering::SeqCst) || crate::stopping::requested();
    let mut store: Option<Client> = None;
    // When the file store may be asked again.
    let mut ask_from = Instant::now();
    while !over() {
        let round = (|| -> Result<Duration, Box<dyn std::error::Error>> {
            let client = match store.as_mut() {
                Some(client) => client,
                None => {
                    let mut client = sepia_schema::connect_store(&args.store).map_err(|e| e.message().to_string())?;
                    client.batch_execute("SET TIME ZONE 'UTC'; SET standard_conforming_strings = on;")?;
                    store.insert(client)
                }
            };
            let loaded: Option<String> = client.query_opt("SELECT version FROM sepia.syncs ORDER BY id DESC LIMIT 1", &[])?.map(|r| r.get(0));
            // Another model could have other levels, so nothing is kept with this one until they're the same again.
            if loaded.as_deref() != Some(compiled.version.as_str()) {
                return Ok(LOOK_AGAIN);
            }
            let mut more = false;
            if files && Instant::now() >= ask_from {
                let (read, pause) = read_due(client, compiled, &connectors, &over, A_BATCH)?;
                more = pause.is_none() && read.len() >= A_BATCH;
                ask_from = Instant::now() + pause.unwrap_or_default();
            }
            crate::mentions::look(client, compiled, &over)?;
            more |= crate::facts::look(client, compiled, &over)?.1;
            Ok(if more { Duration::ZERO } else { LOOK_AGAIN })
        })();
        let wait = round.unwrap_or_else(|e| {
            eprintln!("sepia: files couldn't be read, or looked through for the records they name and what they say: {e}");
            store = None;
            STORE_AGAIN
        });
        let since = Instant::now();
        while since.elapsed() < wait && !over() {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// Everything that's due, once, for `sepia-worker outbox --once`.
pub fn read_once(client: &mut Client, compiled: &Compiled, connectors: &Connectors) -> Result<Vec<Value>, postgres::Error> {
    let read = read_due(client, compiled, connectors, &|| false, MOST_ONCE)?.0;
    crate::mentions::look(client, compiled, &|| false)?;
    while crate::facts::look(client, compiled, &|| false)?.1 {}
    Ok(read)
}

/// Reads what's due, at most `most` files, and says what became of each, and how long to leave the store alone if it
/// isn't answering.
fn read_due(client: &mut Client, compiled: &Compiled, connectors: &Connectors, over: &dyn Fn() -> bool, most: usize) -> Result<(Vec<Value>, Option<Duration>), postgres::Error> {
    let types = file_types(compiled);
    let mut out = Vec::new();
    for (ty, _) in &types {
        out.extend(forget_gone(client, compiled, ty)?);
    }
    if !wanted(client)? {
        return Ok((out, None));
    }
    let scans = match sepia_search::scan::model(client) {
        Ok(model) => model.is_some(),
        Err(e) => {
            eprintln!("sepia: which model reads scans couldn't be told, so pictures wait: {e}");
            false
        }
    };
    let mut failing = 0;
    for (ty, source) in &types {
        pass_over(client, ty, source, scans)?;
        loop {
            let due = due(client, ty, source)?;
            if due.is_empty() {
                break;
            }
            for file in &due {
                if over() || out.len() >= most {
                    return Ok((out, None));
                }
                let state = match read(client, compiled, connectors, file, scans)? {
                    Outcome::Refused => {
                        eprintln!("sepia: files in `{source}` weren't read, because it has no login or refused it. Sign in to it again in Build's Connect.");
                        return Ok((out, Some(STORE_AGAIN)));
                    }
                    Outcome::Failed(_) => {
                        failing += 1;
                        "waiting"
                    }
                    other => {
                        failing = 0;
                        state_of(&other)
                    }
                };
                out.push(json!({ "object": format!("{ty}/{}", file.id), "state": state }));
                if failing >= MOST_FAILING {
                    return Ok((out, Some(STORE_AGAIN)));
                }
            }
        }
    }
    Ok((out, None))
}

fn state_of(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Read => "read",
        Outcome::NoText(_) => "no_text",
        Outcome::TooBig(_) => "too_big",
        Outcome::Scan | Outcome::Failed(_) | Outcome::Refused => "waiting",
    }
}

/// The files to read next: new or changed ones, newest first, and ones whose next try has come.
fn due(client: &mut Client, ty: &str, source: &str) -> Result<Vec<Due>, postgres::Error> {
    let rows = client.query(
        &format!(
            "SELECT t._id, t._last_change, CASE WHEN (r.payload->>'seen')::bigint = t._last_change THEN r.attempts ELSE 0 END, r.id IS NOT NULL
             FROM {} t LEFT JOIN sepia.jobs r ON r.kind = 'file_read' AND r.job_key = $1 || '/' || t._id
             WHERE NOT t._source_missing AND starts_with(t._id, $2)
               AND (r.id IS NULL OR (r.payload->>'seen')::bigint <> t._last_change OR (r.state IN ('waiting', 'failed') AND r.next_attempt <= now()))
             ORDER BY t._last_change DESC, t._id LIMIT {A_ROUND}",
            table(ty)
        ),
        &[&ty, &format!("{source}:")],
    )?;
    Ok(rows.iter().map(|r| Due { ty: ty.to_string(), source: source.to_string(), id: r.get(0), seen: r.get(1), attempts: r.get(2), known: r.get(3) }).collect())
}

/// Marks the files whose kind has no text Sepia reads, without fetching them, and pictures too while scans aren't read.
/// Those are looked at again once they are.
fn pass_over(client: &mut Client, ty: &str, source: &str, scans: bool) -> Result<(), postgres::Error> {
    passed(client, ty, source, &NOT_READ, "Sepia doesn't read text from this kind of file.")?;
    if scans {
        client.execute("DELETE FROM sepia.jobs WHERE kind = 'file_read' AND starts_with(job_key, $1) AND state = 'no_text' AND problem = $2", &[&format!("{ty}/{source}:"), &PASSED])?;
    } else {
        passed(client, ty, source, &PICTURES, PASSED)?;
    }
    Ok(())
}

fn passed(client: &mut Client, ty: &str, source: &str, kinds: &[&str], why: &str) -> Result<u64, postgres::Error> {
    client.execute(
        &format!(
            "INSERT INTO sepia.jobs (kind, lane, source_key, job_key, payload, state, problem, next_attempt, finished_at)
             SELECT 'file_read', 'ingest', $5, $1 || '/' || t._id, jsonb_build_object('object_type', $1::text, 'object_id', t._id, 'seen', t._last_change), 'no_text', $4, NULL, now()
             FROM {} t LEFT JOIN sepia.jobs r ON r.kind = 'file_read' AND r.job_key = $1 || '/' || t._id
             WHERE NOT t._source_missing AND starts_with(t._id, $2) AND lower(substring(t._id FROM '\\.([A-Za-z0-9]+)$')) = ANY($3) AND (r.payload->>'seen')::bigint IS DISTINCT FROM t._last_change
             ON CONFLICT (kind, job_key) WHERE job_key IS NOT NULL DO UPDATE SET lane = 'ingest', source_key = EXCLUDED.source_key, payload = EXCLUDED.payload, state = EXCLUDED.state, problem = EXCLUDED.problem, attempts = 0, next_attempt = NULL, finished_at = now(), updated_at = now()",
            table(ty)
        ),
        &[&ty, &format!("{source}:"), &kinds, &why, &source],
    )
}

/// Fetches one file, keeps what it says, and says how it went, with a line on the audit log.
fn read(client: &mut Client, compiled: &Compiled, connectors: &Connectors, file: &Due, scans: bool) -> Result<Outcome, postgres::Error> {
    let started = Instant::now();
    let connector = crate::outbox::connector_of(compiled, &file.source);
    let path = &file.id[file.source.len() + 1..];
    let opened = crate::lake::open_in(connectors, &file.source, &connector, path, None);
    let mut txn = client.transaction()?;
    let outcome = match &opened {
        Ok(answer) if answer["document"].is_object() => keep_text(&mut txn, compiled, file, answer, scans)?,
        Ok(answer) => Outcome::NoText(answer["no_text"].as_str().unwrap_or("its kind has none").to_string()),
        Err(problems) => {
            let first = problems.first();
            let message = first.map(|p| p.message.clone()).unwrap_or_default();
            match first.map(|p| p.code.as_str()) {
                Some("lake_refused" | "login_missing") => return Ok(Outcome::Refused),
                Some("too_big") => Outcome::TooBig(message),
                _ => Outcome::Failed(message),
            }
        }
    };
    let object = format!("{}/{}", file.ty, file.id);
    // What the file said before is out of date once it's something Sepia can't read, or hasn't yet.
    if matches!(outcome, Outcome::NoText(_) | Outcome::TooBig(_) | Outcome::Scan) {
        keep(&mut txn, &document_of(&object), &[])?;
    }
    let (attempts, wait, problem) = match &outcome {
        Outcome::Failed(why) => (file.attempts + 1, Some(wait_after(file.attempts + 1).unwrap_or(DAILY)), Some(why.as_str())),
        Outcome::NoText(why) | Outcome::TooBig(why) => (0, None, Some(why.as_str())),
        _ => (0, None, None),
    };
    let state = if wait == Some(DAILY) { "failed" } else { state_of(&outcome) };
    let elapsed_ms = started.elapsed().as_millis().min(i32::MAX as u128) as i32;
    mark(&mut txn, file, state, attempts, wait, problem, elapsed_ms)?;
    let mut records = vec![object.clone()];
    if matches!(outcome, Outcome::Read) {
        records.push(format!("Document/{}", document_of(&object)));
    }
    log(&mut txn, compiled, &object, state, &records)?;
    txn.commit()?;
    Ok(outcome)
}

fn mark(txn: &mut Transaction<'_>, file: &Due, state: &str, attempts: i32, wait: Option<i64>, problem: Option<&str>, duration_ms: i32) -> Result<(), postgres::Error> {
    let key = format!("{}/{}", file.ty, file.id);
    let payload = json!({ "object_type": file.ty, "object_id": file.id, "seen": file.seen });
    txn.execute(
        "INSERT INTO sepia.jobs (kind, lane, source_key, job_key, payload, state, attempts, next_attempt, problem, duration_ms, dead_lettered_at, finished_at)
         VALUES ('file_read', 'ingest', $7, $1, $2, $3, $4, now() + make_interval(secs => $5), $6, $8,
                 CASE WHEN $3 = 'failed' THEN now() END,
                 CASE WHEN $3 IN ('read', 'no_text', 'too_big', 'failed') THEN now() END)
         ON CONFLICT (kind, job_key) WHERE job_key IS NOT NULL DO UPDATE SET
           lane = 'ingest', source_key = EXCLUDED.source_key, payload = EXCLUDED.payload, state = EXCLUDED.state,
           attempts = EXCLUDED.attempts, next_attempt = EXCLUDED.next_attempt, problem = EXCLUDED.problem,
           duration_ms = EXCLUDED.duration_ms,
           dead_lettered_at = CASE WHEN EXCLUDED.state = 'failed' THEN COALESCE(sepia.jobs.dead_lettered_at, now()) ELSE NULL END,
           finished_at = CASE WHEN EXCLUDED.state IN ('read', 'no_text', 'too_big', 'failed') THEN now() ELSE NULL END,
           updated_at = now()",
        &[&key, &payload, &state, &attempts, &wait.map(|s| s as f64), &problem, &file.source, &duration_ms],
    )?;
    Ok(())
}

/// Which file was read and how it went, never what it says.
fn log(txn: &mut Transaction<'_>, compiled: &Compiled, object: &str, outcome: &str, records: &[String]) -> Result<(), postgres::Error> {
    let args = json!({ "object": object });
    let empty: Vec<String> = Vec::new();
    let entry = sepia_core::audit::Entry { actor_id: "outbox", level: -1, compartments: &empty, model_version: &compiled.version, tool: "read_file", args: &args, outcome, records, withheld: &empty, ..Default::default() };
    sepia_core::audit::append(txn, &entry).map(|_| ())
}

/// Keeps what a file says as the document `open_file` keeps, at its record's level as it is now, and queues its scanned
/// pages to be read.
fn keep_text(txn: &mut Transaction<'_>, compiled: &Compiled, file: &Due, answer: &Value, scans: bool) -> Result<Outcome, postgres::Error> {
    let (said, about) = (&answer["document"], &answer["file"]);
    let pieces: Vec<Piece> = said["chunks"].as_array().into_iter().flatten().enumerate().filter_map(|(n, c)| Piece::read(c, n)).collect();
    // Held until this is kept, so a sync can't raise the record between the two.
    let level: Option<i32> = txn.query_opt(&format!("SELECT _level FROM {} WHERE _id = $1 AND NOT _source_missing FOR SHARE", table(&file.ty)), &[&file.id])?.map(|r| r.get(0));
    let Some(level) = level else { return Ok(Outcome::Failed("The file's record went while it was being read.".to_string())) };
    let checker = Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    let need = checker.read_need(&file.ty);
    let level = level.max(need.level as i32);
    let compartments: Vec<String> = need.compartments.iter().cloned().collect();
    let object = format!("{}/{}", file.ty, file.id);
    let document = document_of(&object);
    let sha256 = said["sha256"].as_str().unwrap_or_default();
    let name = about["name"].as_str().unwrap_or(&file.id);
    // What was read of its scans is more than the file says by itself, so it stays while the file is the same.
    let was_read = scan::was_read(txn, &document, sha256)?;
    let same: bool = (was_read || file.known && !pieces.is_empty())
        && txn
            .query_one("SELECT EXISTS (SELECT 1 FROM sepia.documents d WHERE d.id = $1 AND d.sha256 = $2 AND EXISTS (SELECT 1 FROM sepia.passages c WHERE c.document_id = d.id))", &[&document, &sha256])?
            .get::<_, bool>(0);
    txn.execute(
        "INSERT INTO sepia.documents (id, source, filename, mime_type, sha256, page_count, byte_size, level, compartments, title, metadata, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 'sepia-worker')
         ON CONFLICT (id) DO UPDATE SET
           source = EXCLUDED.source, filename = EXCLUDED.filename, mime_type = EXCLUDED.mime_type, sha256 = EXCLUDED.sha256, page_count = EXCLUDED.page_count,
           byte_size = EXCLUDED.byte_size, level = EXCLUDED.level, compartments = EXCLUDED.compartments, title = EXCLUDED.title, metadata = EXCLUDED.metadata",
        &[
            &document,
            &file.source,
            &name,
            &said["mime_type"].as_str().or(about["kind"].as_str()).unwrap_or("application/octet-stream"),
            &sha256,
            &(said["page_count"].as_i64().unwrap_or(1).clamp(1, 10_000) as i32),
            &about["size"].as_i64().unwrap_or(0).max(0),
            &level,
            &compartments,
            &said["title"].as_str().unwrap_or(name),
            &json!({ "opened_from": object, "etag": about["etag"] }),
        ],
    )?;
    txn.execute(
        "INSERT INTO sepia.document_links (document_id, object_type, object_id, role) VALUES ($1, $2, $3, 'contents') ON CONFLICT (document_id, object_type, object_id) DO UPDATE SET role = EXCLUDED.role",
        &[&document, &file.ty, &file.id],
    )?;
    settle_kind(txn, compiled, &document)?;
    if !same {
        keep(txn, &document, &pieces)?;
    }
    let waits = scan::note(txn, &document, said, None)?;
    Ok(if same || !pieces.is_empty() {
        Outcome::Read
    } else if waits && scans {
        Outcome::Scan
    } else if waits {
        Outcome::NoText("It's a scan, and Sepia isn't reading scans.".to_string())
    } else {
        Outcome::NoText("There are no words in it.".to_string())
    })
}

/// Takes out what files that have gone from the store said. A document somebody quoted stays, without its text, so the
/// quote is still shown to those who may read it and to nobody else. Any other goes altogether.
fn forget_gone(client: &mut Client, compiled: &Compiled, ty: &str) -> Result<Vec<Value>, postgres::Error> {
    let rows = client.query(
        &format!(
            "SELECT t._id, t._last_change FROM {} t LEFT JOIN sepia.jobs r ON r.kind = 'file_read' AND r.job_key = $1 || '/' || t._id
             WHERE t._source_missing AND r.state IS DISTINCT FROM 'gone'
               AND (r.id IS NOT NULL OR EXISTS (SELECT 1 FROM sepia.document_links l WHERE l.object_type = {} AND l.object_id = t._id AND l.role = 'contents'))
             ORDER BY t._id",
            table(ty),
            text(ty)
        ),
        &[&ty],
    )?;
    let mut out = Vec::new();
    for row in &rows {
        let file = Due { ty: ty.to_string(), source: String::new(), id: row.get(0), seen: row.get(1), attempts: 0, known: true };
        let object = format!("{ty}/{}", file.id);
        let mut txn = client.transaction()?;
        let document = document_of(&object);
        keep(&mut txn, &document, &[])?;
        txn.execute("DELETE FROM sepia.jobs WHERE kind = 'scan' AND job_key = $1", &[&document])?;
        txn.execute("DELETE FROM sepia.documents d WHERE d.id = $1 AND NOT EXISTS (SELECT 1 FROM sepia.run_quotes q WHERE q.document_id = d.id)", &[&document])?;
        mark(&mut txn, &file, "gone", 0, None, None, 0)?;
        log(&mut txn, compiled, &object, "gone", std::slice::from_ref(&object))?;
        txn.commit()?;
        out.push(json!({ "object": object, "state": "gone" }));
    }
    Ok(out)
}
