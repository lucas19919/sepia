//! Reading scans: the pages of a PDF that are only a picture, and pictures of a page. Whatever keeps a document says which
//! have some (`sepia_search::scan::note`), and this reads them after, one at a time and beside everything else, with the
//! model chosen for scans in Build's Agents. Nothing leaves this machine to be read.
//!
//! - **Who may see it.** What's read becomes the document's passages. The document's level and links don't change, so every
//!   read of it goes through the guard as before.
//! - **What's on record.** Each scan read is on the audit log, by its document, and never what it says.
//! - **Where the file comes from.** Its bytes, where Sepia keeps them: a file put on a record, or one that came by email,
//!   which is kept until it's read. A file store's file is fetched again, and kept only while it's read.
//! - **A picture with no words** isn't kept as a document, unless somebody put it on a record.
//! - **One that can't be read** is tried again after 1, 5, 15 and 60 minutes, and then left.
//!
//! A dropped PDF is read at once instead, because someone is waiting for it (`sepia-worker extract-file FILE --scans N`).

use crate::Args;
use crate::filing::wait_after;
use crate::source::Connectors;
use postgres::Client;
use sepia_engine::tools::file_types;
use sepia_ontology::Compiled;
use sepia_search::passages::Piece;
use sepia_search::scan::{self, Reader};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How long this waits before it looks again, once every scan has been read.
const LOOK_AGAIN: Duration = Duration::from_secs(10);
/// How long it waits after the file store refused the login, or the model couldn't be loaded.
const LATER: Duration = Duration::from_secs(5 * 60);
/// The most pages of one document that are read.
const MOST_PAGES: usize = 300;
/// How many pages are drawn at a time, so a long document never fills the disk.
const DRAWN: usize = 4;
/// The most scans `--once` reads.
const MOST_ONCE: usize = 100;

/// A document with scans to read, and where its file is.
struct Due {
    document: String,
    sha256: String,
    attempts: i32,
    name: String,
    picture: bool,
    /// Whether Sepia keeps the file itself, as one put on a record.
    kept: bool,
    /// The record of a file store's file, as its type and id.
    file: Option<(String, String)>,
}

/// What became of one.
enum Outcome {
    Read,
    /// There are scans, with no words on them.
    NoWords,
    /// It turned out to have none.
    NoScans,
    /// Its document went, or is of another file by now, which is queued on its own.
    Moved,
    Failed(String),
    /// The file store refused the login, so nothing was asked of this one.
    Refused,
    Stopped,
}

/// A folder for one scan's file and drawn pages, which goes when it's done with.
struct Folder(PathBuf);

impl Folder {
    fn new() -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("sepia-scan-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Reads the scanned pages of a file, at most `most` and as many as there's time for before `until`, and gives what the
/// file says with them, as the connectors do. `said` is what it says without. `None` means it was told to stop.
pub fn read_pages(connectors: &Connectors, reader: &Reader, file: &Path, said: &Value, most: usize, until: Option<Instant>, over: &dyn Fn() -> bool) -> Result<Option<Value>, String> {
    let pages: Vec<i64> = said["scans"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
    let folder = Folder::new().map_err(|_| "There's no room to draw its pages.".to_string())?;
    let mut read = Map::new();
    let late = || until.is_some_and(|until| Instant::now() >= until);
    for some in pages[..pages.len().min(most)].chunks(DRAWN) {
        if over() {
            return Ok(None);
        }
        if late() {
            break;
        }
        let drawn = connectors.draw(file, &folder.0, some).filter(|d| d["ok"] == true).ok_or("Its pages couldn't be drawn.")?;
        for page in drawn["pages"].as_array().into_iter().flatten() {
            if over() {
                return Ok(None);
            }
            if late() {
                break;
            }
            let picture = folder.0.join(page["file"].as_str().unwrap_or_default());
            read.insert(page["page"].to_string(), json!(reader.read(&picture)?));
            let _ = std::fs::remove_file(&picture);
        }
    }
    let given = folder.0.join("read.json");
    std::fs::write(&given, Value::Object(read).to_string()).map_err(|_| "There's no room to put its pages together.".to_string())?;
    let mut said = connectors.extract(file, Some(&given)).filter(|s| s["ok"] == true).ok_or("Its pages couldn't be put together.")?;
    said["scans_read"] = json!(pages.len() <= most && !late());
    Ok(Some(said))
}

/// Reads scans as they're queued, until `over`. It stops between pages, and one it was stopped in the middle of is read
/// again the next time. The model is loaded while there's something to read, and let go of after.
pub fn keep_reading(args: &Args, compiled: &Compiled, over: &AtomicBool) {
    let connectors = Connectors::new(args.python.clone(), args.connectors.clone(), Some(args.model.join("connectors")));
    let over = || over.load(Ordering::SeqCst) || crate::stopping::requested();
    let mut store: Option<Client> = None;
    while !over() {
        let round = (|| -> Result<Duration, Box<dyn std::error::Error>> {
            let client = match store.as_mut() {
                Some(client) => client,
                None => {
                    let mut client = sepia_schema::connect_store(&args.store).map_err(|e| e.message().to_string())?;
                    client.batch_execute("SET TIME ZONE 'UTC'; SET standard_conforming_strings = on;")?;
                    look_back(&mut client)?;
                    store.insert(client)
                }
            };
            Ok(read_due(client, compiled, &connectors, &over, usize::MAX)?.1.unwrap_or(LOOK_AGAIN))
        })();
        let wait = round.unwrap_or_else(|e| {
            eprintln!("sepia: scans couldn't be read: {e}");
            store = None;
            LATER
        });
        let since = Instant::now();
        while since.elapsed() < wait && !over() {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// Everything that's due, once, for `sepia-worker outbox --once`.
pub fn read_once(client: &mut Client, compiled: &Compiled, connectors: &Connectors) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    look_back(client)?;
    Ok(read_due(client, compiled, connectors, &|| false, MOST_ONCE)?.0)
}

/// Queues the files put on records, or dropped, before Sepia read scans: PDFs and pictures it found no text in.
fn look_back(client: &mut Client) -> Result<u64, postgres::Error> {
    client.execute(
        "INSERT INTO sepia.scans (document_id, sha256)
         SELECT d.id, d.sha256 FROM sepia.documents d JOIN sepia.attachment_files f ON f.document_id = d.id
         WHERE (starts_with(d.id, 'attachment:') OR starts_with(d.id, 'dropped:')) AND (d.mime_type = 'application/pdf' OR starts_with(d.mime_type, 'image/'))
           AND NOT EXISTS (SELECT 1 FROM sepia.document_chunks c WHERE c.document_id = d.id)
         ON CONFLICT (document_id) DO NOTHING",
        &[],
    )
}

/// Reads what's due, at most `most` documents, and says what became of each, and how long to wait if it can't go on. Without
/// a model for scans, they stay queued.
fn read_due(client: &mut Client, compiled: &Compiled, connectors: &Connectors, over: &dyn Fn() -> bool, most: usize) -> Result<(Vec<Value>, Option<Duration>), Box<dyn std::error::Error>> {
    let mut out = Vec::new();
    let mut reader: Option<Reader> = None;
    while out.len() < most && !over() {
        // Asked each time, so a model chosen meanwhile reads the next one, and `off` stops here.
        let Some(model) = scan::model(client)? else { break };
        let Some(due) = next(client)? else { break };
        if reader.as_ref().is_none_or(|r| r.model != model) {
            reader = match Reader::open(&model) {
                Ok(reader) => Some(reader),
                Err(why) => {
                    eprintln!("sepia: scans weren't read: {why}");
                    return Ok((out, Some(LATER)));
                }
            };
        }
        let Some(reader) = &reader else { break };
        let state = match read(client, compiled, connectors, reader, &due, over)? {
            Outcome::Stopped => break,
            Outcome::Refused => return Ok((out, Some(LATER))),
            Outcome::Read => "read",
            Outcome::NoWords => "no_words",
            Outcome::NoScans => "none",
            Outcome::Moved => "moved",
            Outcome::Failed(_) => "waiting",
        };
        out.push(json!({ "document": due.document, "state": state }));
    }
    Ok((out, None))
}

/// The next to read: one somebody put on a record before a file store's, a PDF before a picture, and the newest first.
fn next(client: &mut Client) -> Result<Option<Due>, postgres::Error> {
    let row = client.query_opt(
        "SELECT s.document_id, s.sha256, s.attempts, d.filename, starts_with(d.mime_type, 'image/'), f.document_id IS NOT NULL, l.object_type, l.object_id
         FROM sepia.scans s JOIN sepia.documents d ON d.id = s.document_id
         LEFT JOIN sepia.attachment_files f ON f.document_id = d.id
         LEFT JOIN LATERAL (SELECT l.object_type, l.object_id FROM sepia.document_links l WHERE l.document_id = d.id AND l.role = 'contents' LIMIT 1) l ON true
         WHERE s.state = 'waiting' AND s.next_attempt <= now()
         ORDER BY f.document_id IS NULL, starts_with(d.mime_type, 'image/'), d.created_at DESC, d.id LIMIT 1",
        &[],
    )?;
    Ok(row.map(|r| Due {
        document: r.get(0),
        sha256: r.get(1),
        attempts: r.get(2),
        name: r.get(3),
        picture: r.get(4),
        kept: r.get(5),
        file: r.get::<_, Option<String>>(6).zip(r.get::<_, Option<String>>(7)),
    }))
}

/// Puts a scan's file where it can be read, or says why it can't be.
fn fetch(client: &mut Client, compiled: &Compiled, connectors: &Connectors, due: &Due, to: &Path) -> Result<Option<Outcome>, postgres::Error> {
    let bytes: Option<Vec<u8>> = client
        .query_opt("SELECT COALESCE(s.bytes, f.bytes) FROM sepia.scans s LEFT JOIN sepia.attachment_files f ON f.document_id = s.document_id WHERE s.document_id = $1", &[&due.document])?
        .and_then(|r| r.get(0));
    if let Some(bytes) = bytes {
        return Ok(std::fs::write(to, bytes).err().map(|_| Outcome::Failed("There's no room to read it.".to_string())));
    }
    let gone = || Ok(Some(Outcome::Failed("Sepia doesn't keep this file, so there's nothing to read.".to_string())));
    let Some((ty, id)) = &due.file else { return gone() };
    let Some((source, path)) = file_types(compiled).into_iter().filter(|(t, _)| t == ty).find_map(|(_, s)| id.strip_prefix(&format!("{s}:")).map(|p| (s.clone(), p.to_string()))) else { return gone() };
    let connector = crate::outbox::connector_of(compiled, &source);
    Ok(match crate::lake::open_in(connectors, &source, &connector, &path, Some(to)) {
        Ok(_) => None,
        Err(problems) => match problems.first() {
            Some(p) if matches!(p.code.as_str(), "lake_refused" | "login_missing") => Some(Outcome::Refused),
            first => Some(Outcome::Failed(first.map(|p| p.message.clone()).unwrap_or_default())),
        },
    })
}

/// Reads one document's scans, keeps what they say, and says how it went, with a line on the audit log.
fn read(client: &mut Client, compiled: &Compiled, connectors: &Connectors, reader: &Reader, due: &Due, over: &dyn Fn() -> bool) -> Result<Outcome, postgres::Error> {
    let folder = match Folder::new() {
        Ok(folder) => folder,
        Err(_) => return settle(client, compiled, reader, due, Err("There's no room to read it.".to_string())),
    };
    let ext: String = due.name.rsplit_once('.').map(|(_, e)| e.chars().filter(char::is_ascii_alphanumeric).take(8).collect()).unwrap_or_default();
    let file = folder.0.join(format!("scan.{}", if ext.is_empty() { "bin" } else { &ext }));
    match fetch(client, compiled, connectors, due, &file)? {
        None => {}
        Some(Outcome::Failed(why)) => return settle(client, compiled, reader, due, Err(why)),
        Some(outcome) => return Ok(outcome),
    }
    let Some(said) = connectors.extract(&file, None).filter(|s| s["ok"] == true) else {
        return settle(client, compiled, reader, due, Err("The file couldn't be opened.".to_string()));
    };
    if said["sha256"].as_str() != Some(due.sha256.as_str()) {
        return settle(client, compiled, reader, due, Err("The file has changed since. It's read again once a sync finds that.".to_string()));
    }
    if said["scans"].as_array().is_none_or(Vec::is_empty) {
        client.execute("UPDATE sepia.scans SET state = 'none', bytes = NULL, at = now() WHERE document_id = $1 AND sha256 = $2", &[&due.document, &due.sha256])?;
        return Ok(Outcome::NoScans);
    }
    match read_pages(connectors, reader, &file, &said, MOST_PAGES, None, over) {
        Ok(None) => Ok(Outcome::Stopped),
        Ok(Some(said)) => settle(client, compiled, reader, due, Ok(said)),
        Err(why) => settle(client, compiled, reader, due, Err(why)),
    }
}

/// Keeps what a scan says, or when to try it again.
fn settle(client: &mut Client, compiled: &Compiled, reader: &Reader, due: &Due, read: Result<Value, String>) -> Result<Outcome, postgres::Error> {
    let mut txn = client.transaction()?;
    let outcome = match read {
        Ok(said) => {
            let pieces: Vec<Piece> = said["chunks"].as_array().into_iter().flatten().enumerate().filter_map(|(n, c)| Piece::read(c, n)).collect();
            if !scan::keep_read(&mut txn, &due.document, &due.sha256, &reader.model, &pieces)? {
                return Ok(Outcome::Moved);
            }
            if pieces.is_empty() { Outcome::NoWords } else { Outcome::Read }
        }
        Err(why) => {
            let attempts = due.attempts + 1;
            let wait = wait_after(attempts);
            txn.execute(
                "UPDATE sepia.scans SET state = $3::text, attempts = $4, next_attempt = now() + make_interval(secs => $5), problem = $6, bytes = CASE WHEN $3::text = 'failed' THEN NULL ELSE bytes END, at = now() WHERE document_id = $1 AND sha256 = $2",
                &[&due.document, &due.sha256, &if wait.is_some() { "waiting" } else { "failed" }, &attempts, &(wait.unwrap_or_default() as f64), &why],
            )?;
            if wait.is_none() {
                file_stands(&mut txn, due, "failed", Some(&why))?;
            }
            Outcome::Failed(why)
        }
    };
    match outcome {
        Outcome::Read => file_stands(&mut txn, due, "read", None)?,
        Outcome::NoWords => {
            file_stands(&mut txn, due, "no_text", Some("There are no words on it."))?;
            if due.picture && !due.kept {
                txn.execute("DELETE FROM sepia.documents d WHERE d.id = $1 AND NOT EXISTS (SELECT 1 FROM sepia.run_quotes q WHERE q.document_id = d.id)", &[&due.document])?;
            }
        }
        _ => {}
    }
    let said = match &outcome {
        Outcome::Read => "read",
        Outcome::NoWords => "no_text",
        _ => "failed",
    };
    let records = vec![format!("Document/{}", due.document)];
    let args = json!({ "document": records[0], "model": reader.model });
    let empty: Vec<String> = Vec::new();
    let entry = sepia_engine::audit::Entry { actor_id: "outbox", level: -1, compartments: &empty, model_version: &compiled.version, tool: "read_scan", args: &args, outcome: said, records: &records, withheld: &empty, ..Default::default() };
    sepia_engine::audit::append(&mut txn, &entry)?;
    txn.commit()?;
    Ok(outcome)
}

/// Says how a file store's file stands now, where it was only waiting for its scans.
fn file_stands(txn: &mut postgres::Transaction<'_>, due: &Due, state: &str, problem: Option<&str>) -> Result<(), postgres::Error> {
    if let Some((ty, id)) = &due.file {
        txn.execute("UPDATE sepia.file_reads SET state = $3, problem = $4, at = now() WHERE object_type = $1 AND object_id = $2 AND state IN ('waiting', 'no_text') AND next_attempt IS NULL", &[ty, id, &state, &problem])?;
    }
    Ok(())
}
