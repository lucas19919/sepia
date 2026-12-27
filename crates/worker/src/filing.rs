//! Filing documents into the firm's connected file store (`file_to_drive`), as the engine queued them
//! in `sepia.filings`: a file put on a record, or a document an action generates. Each goes through the store's own
//! `upload` operation, with the store's login, which only this worker opens, and is on the audit log before it leaves.
//!
//! Nothing a filing sends can write over a file, because the store's `upload` refuses a path that's taken. So one that
//! fails, or may have gone, is tried again after 1, 5, 15 and 60 minutes. After the fifth try it's `failed`, with what
//! went wrong in Sepia's words, and Build's Data shows it to whoever may manage, who can try it again.
//!
//! It also reads the text of a file put on a record, for the engine (`sepia-worker extract-file FILE`), as the document
//! engine reads a file a lake holds. That reads only the file it's given, on this machine, and reaches nothing else.

use crate::source::{Connectors, Written};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use postgres::Client;
use sepia_ontology::Compiled;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// How long each try waits after the one before failed, in seconds: 1, 5, 15 and 60 minutes.
pub const BACKOFF: [i64; 4] = [60, 5 * 60, 15 * 60, 60 * 60];
/// How many documents one round files at most.
const MOST_PER_ROUND: usize = 50;

pub const USAGE: &str = "  sepia-worker extract-file FILE [--scans N] [--connectors DIR] [--python COMMAND]
  sepia-worker render-document OUT [--connectors DIR] [--python COMMAND]   (the request on stdin)";

/// The wait before the next try, after `attempts` tries have failed, or `None` once it's time to give up.
pub fn wait_after(attempts: i32) -> Option<i64> {
    usize::try_from(attempts - 1).ok().and_then(|n| BACKOFF.get(n).copied())
}

/// Files what's due, and says what became of each.
pub fn file_due(client: &mut Client, compiled: &Compiled, connectors: &Connectors) -> Result<Vec<Value>, postgres::Error> {
    // A try that stopped part way, as when the worker was stopped, is tried again: it can't have written over anything.
    client.execute("UPDATE sepia.filings SET state = 'waiting' WHERE state = 'sending' AND next_attempt < now() - interval '10 minutes'", &[])?;
    let mut out = Vec::new();
    for _ in 0..MOST_PER_ROUND {
        let claimed = client.query_opt(
            "UPDATE sepia.filings SET state = 'sending', attempts = attempts + 1, next_attempt = now()
             WHERE id = (SELECT id FROM sepia.filings WHERE state = 'waiting' AND next_attempt <= now() ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED)
             RETURNING id, document_id, object_type, object_id, system, folder, name, attempts",
            &[],
        )?;
        let Some(row) = claimed else { break };
        let (id, document, ty, object_id, system): (i64, String, String, String, String) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4));
        let (folder, name, attempts): (String, String, i32) = (row.get(5), row.get(6), row.get(7));
        let records = vec![format!("{ty}/{object_id}"), format!("Document/{document}")];
        let logged = |client: &mut Client, outcome: &str| {
            // What leaves the firm is on the record, as the store's operation and where, never the file.
            let args = json!({ "filing": id, "system": system, "operation": "upload", "document": document, "folder": folder, "name": name, "attempt": attempts });
            let empty: Vec<String> = Vec::new();
            let entry = sepia_engine::audit::Entry { actor_id: "outbox", level: -1, compartments: &empty, model_version: &compiled.version, tool: "file_to_drive", args: &args, outcome, records: &records, withheld: &empty, ..Default::default() };
            sepia_engine::audit::write(client, &entry)
        };
        let stop = |client: &mut Client, state: &str, problem: Option<&str>, path: Option<&str>| {
            client.execute(
                "UPDATE sepia.filings SET state = $2, problem = $3, path = $4, filed_at = CASE WHEN $2 = 'filed' THEN now() END WHERE id = $1",
                &[&id, &state, &problem, &path],
            )
        };

        let Some(found) = client.query_opt(
            "SELECT d.level, d.mime_type, f.bytes FROM sepia.documents d JOIN sepia.attachment_files f ON f.document_id = d.id WHERE d.id = $1",
            &[&document],
        )?
        else {
            stop(client, "failed", Some("The document isn't kept in Sepia any more, so there's nothing to file."), None)?;
            logged(client, "failed")?;
            out.push(json!({ "filing": id, "state": "failed" }));
            continue;
        };
        let (doc_level, kind, bytes): (i32, String, Vec<u8>) = (found.get(0), found.get(1), found.get(2));
        // The record's level now, in case it was raised since this was queued: the store must be cleared for both.
        let record_level: i32 = client
            .query_opt(&format!("SELECT _level FROM {} WHERE _id = $1", sepia_schema::table(&ty)), &[&object_id])
            .ok()
            .flatten()
            .map(|r| r.get(0))
            .unwrap_or(doc_level);
        let levels = &compiled.ontology.levels;
        let store_level = compiled.profiles.get(&system).and_then(|p| levels.iter().position(|l| *l == p.level)).map(|l| l as i32);
        let needed = doc_level.max(record_level);
        if store_level.is_none_or(|cleared| cleared < needed) {
            let level = levels.get(needed as usize).cloned().unwrap_or_default();
            stop(client, "failed", Some(&format!("The file store isn't cleared for {level} documents, so this wasn't filed.")), None)?;
            logged(client, "failed")?;
            out.push(json!({ "filing": id, "state": "failed" }));
            continue;
        }

        logged(client, "sending")?;
        let params = json!({ "folder": folder, "name": name, "content_base64": BASE64.encode(&bytes), "mime_type": kind });
        let connector = crate::outbox::connector_of(compiled, &system);
        let written = connectors.write(&system, &connector, "upload", &params, &format!("sepia-filing-{id}"));
        let state = match written {
            Written::Done(result) => {
                let path = result["path"].as_str().map(str::to_string).unwrap_or_else(|| format!("{folder}/{name}"));
                stop(client, "filed", None, Some(&path))?;
                "filed"
            }
            Written::Rejected(why) | Written::Unsure(why) => match wait_after(attempts) {
                Some(wait) => {
                    client.execute(
                        "UPDATE sepia.filings SET state = 'waiting', problem = $2, next_attempt = now() + make_interval(secs => $3) WHERE id = $1",
                        &[&id, &why, &(wait as f64)],
                    )?;
                    "waiting"
                }
                None => {
                    stop(client, "failed", Some(&why), None)?;
                    "failed"
                }
            },
        };
        logged(client, state)?;
        out.push(json!({ "filing": id, "state": state, "attempt": attempts }));
    }
    Ok(out)
}

/// `sepia-worker extract-file FILE`: the file's text, as the document engine reads it, or `"document": null` and
/// `no_text` for a kind it can't read. With `--scans N`, at most that many pages that are only a picture are read too, by
/// the model chosen for scans in the store `SEPIA_STORE` names. `None` means the arguments couldn't be understood.
pub fn extract_cli(args: Vec<String>) -> Option<Value> {
    let mut args = args.into_iter();
    let file = PathBuf::from(args.next().filter(|m| !m.starts_with("--"))?);
    let mut path = PathBuf::from("connectors");
    let mut python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
    let mut scans = 0;
    while let Some(flag) = args.next() {
        let value = args.next()?;
        match flag.as_str() {
            "--connectors" => path = PathBuf::from(value),
            "--python" => python = value,
            "--scans" => scans = value.parse().ok()?,
            _ => return None,
        }
    }
    let connectors = Connectors::new(python.split_whitespace().map(str::to_string).collect(), path, None);
    if connectors.python.is_empty() {
        return Some(json!({ "ok": false, "errors": [{ "message": "No Python command is set.", "fix": "Set SEPIA_PYTHON, or give --python." }] }));
    }
    let Some(said) = connectors.extract(&file, None) else {
        return Some(json!({ "ok": false, "errors": [{ "message": "The document reader couldn't start.", "fix": "Check Python and the connectors' packages are installed where Sepia runs." }] }));
    };
    if said["ok"] == true {
        let mut document = with_scans(&connectors, &file, &said, scans).unwrap_or(said);
        if let Some(map) = document.as_object_mut() {
            map.remove("ok");
        }
        return Some(json!({ "ok": true, "document": document }));
    }
    // A picture or an archive has no text, and is kept as it is. The reader's own words name nothing of the file.
    Some(json!({ "ok": true, "document": null, "no_text": "Sepia can't read text from this kind of file." }))
}

/// How long whoever dropped a file waits for its scans. What isn't read by then is read after, by the outbox worker.
const WAITS: std::time::Duration = std::time::Duration::from_secs(60);

/// The same file with its first scanned pages read now, or nothing where it has none or there's no model to read them.
fn with_scans(connectors: &Connectors, file: &std::path::Path, said: &Value, most: usize) -> Option<Value> {
    if most == 0 || said["scans"].as_array().is_none_or(Vec::is_empty) {
        return None;
    }
    let mut store = sepia_schema::connect_store(&std::env::var("SEPIA_STORE").ok()?).ok()?;
    let reader = sepia_search::scan::Reader::open(&sepia_search::scan::model(&mut store).ok()??).ok()?;
    crate::scans::read_pages(connectors, &reader, file, said, most, Some(std::time::Instant::now() + WAITS), &|| false).ok()?
}

/// `sepia-worker render-document OUT`: fills an app's template with a finalized record's snapshot, read from stdin, and
/// writes the PDF to OUT, or returns the text for an export. What it says is the renderer's own JSON line, so a
/// template's mistake comes back with how to fix it. `None` means the arguments couldn't be understood.
pub fn render_cli(args: Vec<String>) -> Option<Value> {
    use std::io::{Read, Write};
    let mut args = args.into_iter();
    let out = PathBuf::from(args.next().filter(|m| !m.starts_with("--"))?);
    let mut path = PathBuf::from("connectors");
    let mut python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
    while let Some(flag) = args.next() {
        let value = args.next()?;
        match flag.as_str() {
            "--connectors" => path = PathBuf::from(value),
            "--python" => python = value,
            _ => return None,
        }
    }
    let parts: Vec<&str> = python.split_whitespace().collect();
    let Some((program, prefix)) = parts.split_first() else {
        return Some(json!({ "ok": false, "errors": [{ "message": "No Python command is set.", "fix": "Set SEPIA_PYTHON, or give --python." }] }));
    };
    let mut request = Vec::new();
    if std::io::stdin().read_to_end(&mut request).is_err() {
        return Some(json!({ "ok": false, "errors": [{ "message": "The document's request couldn't be read.", "fix": "Give it as JSON on stdin." }] }));
    }
    // A template and what fills it come from outside, so what renders them is given nothing of Sepia's.
    let mut command = Command::new(program);
    crate::source::without_secrets(&mut command, None);
    let child = command
        .args(prefix)
        .args(["-m", "sepia_connectors", "render", "--out"])
        .arg(&out)
        .env("PYTHONPATH", &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let output = child.and_then(|mut child| {
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&request)?;
        }
        child.wait_with_output()
    });
    let Ok(output) = output else {
        return Some(json!({ "ok": false, "errors": [{ "message": "The document renderer couldn't start.", "fix": "Check Python and the connectors' packages (requirements.txt) are installed where Sepia runs." }] }));
    };
    let said = String::from_utf8_lossy(&output.stdout).lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok());
    Some(said.unwrap_or_else(|| json!({ "ok": false, "errors": [{ "message": "The document renderer stopped without saying why.", "fix": "Check the connectors' packages (requirements.txt) are installed where Sepia runs." }] })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_try_waits_longer_and_the_fifth_is_the_last() {
        assert_eq!((1..=5).map(wait_after).collect::<Vec<_>>(), [Some(60), Some(300), Some(900), Some(3600), None]);
    }
}
