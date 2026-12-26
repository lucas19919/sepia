//! Attachments on any record: a brief, a contract or a scan put on the record it's about, from its
//! dossier, and filed into the firm's connected file store when the firm has said where.
//!
//! Nothing here knows a business. A file goes on any record the person may read, and becomes a document of the document
//! engine (`documents`), linked to that record and kept at the record's level and its type's compartments, whoever put
//! it there. Its text, where Sepia can read some, is searched and cited like any document's, always marked untrusted. A
//! scan is read just after, by the outbox worker.
//! Its bytes are kept in Sepia's store (`sepia.attachment_files`), and given back only by `attachment_file`, to someone
//! who may read the document and every record it's linked to, now: a record raised since hides its files at once. A
//! file someone may not read looks the same as one that isn't there, in a listing, a count and an error.
//!
//! Filing (`file_to_drive`) is declared, not coded: the firm's filing pattern, set in Build's Data, says which folder a
//! record's documents go to, such as `Clients/{title}`, and the connected file store (a source read by the `lake`
//! connector) is where. A document is queued in `sepia.filings`, and the outbox worker sends it through the store's
//! `upload` operation, retrying on its own. Uploading never replaces a file, so a retry can't write over anything. An
//! attachment is filed as it's put on a record, and a generated document the same way, through `file_to_drive`.

use super::*;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use sha2::{Digest, Sha256};

/// The most a file put on a record may weigh, the same as the file store and the document engine take.
pub const MOST_BYTES: usize = 25 * 1024 * 1024;
/// The source the documents of attached files are kept under.
const UPLOADED: &str = "upload";
/// How the ids of attached files' documents begin.
const ATTACHED: &str = "attachment:";
/// The connector that reads a file store, which a filed document goes to.
const LAKE: &str = "lake";
/// The setting that says where documents are filed: `{ "folder": "...", "types": { "Type": "..." } }`.
pub const FILING: &str = "filing";
/// The longest file name kept.
const LONGEST_NAME: usize = 180;
/// The most documents a record's listing shows.
const MOST_LISTED: i64 = 100;
/// The size of a passage of plain text read without the worker, as the document engine cuts them.
const PASSAGE: usize = 900;

fn no_such_file() -> Refusal {
    Refusal::new("not_found", "There's no such file, or you can't read it.", "List the files on a record you can read, and open one of those.")
}

/// A file's name as Sepia keeps it: its last part, without anything that could end it early or reach another folder.
pub(crate) fn clean_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let kept: String = last.chars().filter(|c| !c.is_control() && !matches!(c, '"' | '<' | '>' | '|' | '*' | '?' | ':')).take(LONGEST_NAME).collect();
    let kept = kept.trim().trim_start_matches('.').trim().to_string();
    if kept.is_empty() { "file".to_string() } else { kept }
}

/// What a file is, from its name, when the browser didn't say.
pub(crate) fn kind_of(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "txt" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "xml" => "application/xml",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

/// A media type as given, if it's one, or what the name says.
fn kind_given(given: Option<&str>, name: &str) -> String {
    match given.map(str::trim) {
        Some(k) if k.contains('/') && k.len() < 120 && k.chars().all(|c| c.is_ascii_graphic()) && !k.contains(';') => k.to_ascii_lowercase(),
        _ => kind_of(name).to_string(),
    }
}

/// Plain text cut into passages, for when the worker isn't here to read a file: only files that are text already.
fn plain_passages(bytes: &[u8], kind: &str) -> Option<Vec<Value>> {
    let texty = kind.starts_with("text/") && kind != "text/html" || kind == "application/json" || kind == "application/xml";
    if !texty {
        return None;
    }
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = (start + PASSAGE).min(chars.len());
        let passage: String = chars[start..end].iter().collect();
        if !passage.trim().is_empty() {
            out.push(json!({ "chunk_index": out.len(), "page": 1, "char_start": start, "char_end": end, "text": passage }));
        }
        start = end;
    }
    Some(out)
}

/// A part of a folder's path, made from a record: no slashes or anything a file store refuses, and never `..`.
fn folder_part(raw: &str) -> String {
    let kept: String = raw.chars().map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '-' } else { c }).take(120).collect();
    let kept = kept.trim().trim_matches('.').trim().to_string();
    if kept.is_empty() { "-".to_string() } else { kept }
}

/// The folder a pattern names for a record, such as `Clients/{title}` for one titled Acme: `Clients/Acme`.
pub(crate) fn folder_for(pattern: &str, ty: &str, id: &str, title: &str) -> String {
    let local = id.split_once(':').map(|(_, rest)| rest).unwrap_or(id);
    pattern
        .split('/')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|part| folder_part(&part.replace("{type}", ty).replace("{title}", title).replace("{id}", local)))
        .collect::<Vec<_>>()
        .join("/")
}

/// The text a title reads as, if it's text.
fn title_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Object(o) => o.get("untrusted_text").and_then(title_text),
        _ => None,
    }
}

impl<'a> Engine<'a> {
    /// The source the firm's file store is read from, if one is connected: the first the model reads with a lake.
    fn file_store(&self) -> Option<String> {
        let bindings = self.compiled.bindings.as_ref()?;
        bindings.sources.iter().find(|(_, s)| s.connector == LAKE).map(|(name, _)| name.clone())
    }

    /// Puts a file on a record: `object`, `name`, `content_base64`, and `mime_type` if known. It's kept at the record's
    /// level and compartments, whoever puts it there, and queued for filing if the firm files this record's documents.
    pub(super) fn attach(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let object = format!("{ty}/{id}");
        let name = clean_name(string_arg(args, "name")?);
        let kind = kind_given(optional_string(args, "mime_type"), &name);
        let given = string_arg(args, "content_base64")?;
        if given.len() > MOST_BYTES / 3 * 4 + 8 {
            return Err(Refusal::new("too_big", "The file is larger than 25 MB, which is the most Sepia keeps on a record.", "Make it smaller, or keep it in the firm's file store and link to it there."));
        }
        let bytes = BASE64
            .decode(given.trim().as_bytes())
            .map_err(|_| Refusal::new("bad_file", "The file couldn't be read: its bytes aren't base64.", "Send the file's bytes as base64 in `content_base64`."))?;
        if bytes.is_empty() {
            return Err(Refusal::new("empty_file", "The file is empty.", "Choose a file that has something in it."));
        }
        if bytes.len() > MOST_BYTES {
            return Err(Refusal::new("too_big", "The file is larger than 25 MB, which is the most Sepia keeps on a record.", "Make it smaller, or keep it in the firm's file store and link to it there."));
        }

        // The record's level now, which the file takes, raised to its type's level if that's higher.
        let row = self.rows(&format!("SELECT _level FROM {} WHERE _id = $1", table(ty)), &[&id])?;
        let level = row.first().map(|r| r.get::<_, i32>(0) as usize).unwrap_or(0).max(self.checker.read_need(ty).level);
        let level_name = self.compiled.ontology.levels.get(level).cloned().unwrap_or_default();

        let sha = format!("{:x}", Sha256::digest(&bytes));
        // One document per record and file, so a file on two records of different levels is two documents, each at its
        // own record's level.
        let doc_id = format!("{ATTACHED}{}", &format!("{:x}", Sha256::digest(format!("{object}\n{sha}").as_bytes()))[..24]);
        let read = self.read_text(&bytes, &name, &kind, 0);
        let (chunks, page_count, mut no_text) = match &read {
            Ok(document) => (self.with_scans(&doc_id, document)?, document["page_count"].as_i64().unwrap_or(1), None),
            Err(why) => (json!([]), 1, Some(why.clone())),
        };
        let kept = self.keep_document(
            call,
            &json!({
                "id": doc_id,
                "source": UPLOADED,
                "filename": name,
                "mime_type": kind,
                "title": name,
                "sha256": sha,
                "page_count": page_count,
                "byte_size": bytes.len(),
                "level": level_name,
                "chunks": chunks,
                "links": [{ "object": object, "role": "attachment" }],
                "metadata": { "attached_by": call.actor.id },
            }),
            false,
        )?;
        self.client.execute(
            "INSERT INTO sepia.attachment_files (document_id, bytes) VALUES ($1, $2) ON CONFLICT (document_id) DO UPDATE SET bytes = EXCLUDED.bytes",
            &[&doc_id, &bytes],
        )?;
        if let Ok(document) = &read {
            let empty = chunks.as_array().is_none_or(Vec::is_empty);
            let stands = self.queue_scans(&doc_id, document, empty)?;
            no_text = stands.filter(|_| empty).map(str::to_string);
        }
        let filing = self.file_to_drive(call, &doc_id, ty, &id, &name)?;
        call.records.push(object.clone());
        Ok(json!({
            "document": kept["document"],
            "id": doc_id,
            "object": object,
            "filename": name,
            "mime_type": kind,
            "byte_size": bytes.len(),
            "page_count": page_count,
            "level": kept["level"],
            "text": no_text.is_none(),
            "no_text": no_text,
            "filing": filing,
        }))
    }

    /// Queues a document's scanned pages for the outbox worker, and says how reading them stands: that some wait, or that
    /// they were read and the document is still `empty`.
    pub(super) fn queue_scans(&mut self, doc_id: &str, document: &Value, empty: bool) -> Result<Option<&'static str>, Refusal> {
        use sepia_search::scan;
        if scan::note(&mut self.client, doc_id, document, None)? {
            // Which model reads scans is a setting, so not knowing it is said as off.
            let read = scan::model(&mut self.client).ok().flatten().is_some();
            return Ok(Some(if read { "Its scanned pages are read in the background. Look again in a minute." } else { "Its pages are scans, and Sepia isn't reading scans." }));
        }
        let scanned = document["scans"].as_array().is_some_and(|s| !s.is_empty());
        Ok((scanned && empty).then_some("It's a scan, and Sepia couldn't read any words on it."))
    }

    /// The passages to keep of a document read from its file again: the ones it has, where its scans have been read since
    /// and the file is the same, because the file by itself says less.
    pub(super) fn with_scans(&mut self, doc_id: &str, document: &Value) -> Result<Value, Refusal> {
        if !sepia_search::scan::was_read(&mut self.client, doc_id, document["sha256"].as_str().unwrap_or_default())? {
            return Ok(document.get("chunks").cloned().unwrap_or_else(|| json!([])));
        }
        let rows = self.rows("SELECT chunk_index, page, char_start, char_end, text, section FROM sepia.document_chunks WHERE document_id = $1 ORDER BY chunk_index", &[&doc_id])?;
        Ok(rows
            .iter()
            .map(|r| json!({ "chunk_index": r.get::<_, i32>(0), "page": r.get::<_, i32>(1), "char_start": r.get::<_, i32>(2), "char_end": r.get::<_, i32>(3), "text": r.get::<_, String>(4), "section": r.get::<_, Option<String>>(5) }))
            .collect())
    }

    /// What a file says, as the document engine reads it: through the worker, which reads PDFs and more, or for plain
    /// text without it. At most `scans` of its scanned pages are read now. `Err` says why there's no text, in Sepia's
    /// words.
    pub(super) fn read_text(&self, bytes: &[u8], name: &str, kind: &str, scans: usize) -> Result<Value, String> {
        if let Some(worker) = self.worker.clone() {
            let ext = name.rsplit_once('.').map(|(_, e)| e.chars().filter(char::is_ascii_alphanumeric).take(8).collect::<String>()).unwrap_or_default();
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let file = std::env::temp_dir().join(format!("sepia-attach-{}-{stamp}.{}", std::process::id(), if ext.is_empty() { "bin" } else { &ext }));
            if std::fs::write(&file, bytes).is_ok() {
                let said = worker.extract_file(&file, scans);
                let _ = std::fs::remove_file(&file);
                if said["ok"] == true && said["document"].is_object() {
                    return Ok(said["document"].clone());
                }
                if said["ok"] == true {
                    return Err("Sepia can't read text from this kind of file, so it's kept as it is.".to_string());
                }
            }
        }
        match plain_passages(bytes, kind) {
            Some(chunks) => Ok(json!({ "chunks": chunks, "page_count": 1 })),
            None => Err("Sepia can't read text from this kind of file here, so it's kept as it is.".to_string()),
        }
    }

    /// Queues a document of a record to be filed into the connected file store, if the firm files that record's
    /// documents and a file store is connected (`file_to_drive`). It goes in the folder the firm's pattern names for
    /// the record, worked out with what the actor may read of it, so a title they can't read is never in a path. The
    /// outbox worker sends it.
    pub(crate) fn file_to_drive(&mut self, call: &mut Call<'_>, document: &str, ty: &str, id: &str, name: &str) -> Result<Value, Refusal> {
        let Some(system) = self.file_store() else { return Ok(Value::Null) };
        let setting = self.rows("SELECT value FROM sepia.settings WHERE key = $1", &[&FILING])?;
        let Some(setting) = setting.first().map(|r| r.get::<_, Value>(0)) else { return Ok(Value::Null) };
        let pattern = setting["types"].get(ty).and_then(Value::as_str).or_else(|| setting["folder"].as_str()).map(str::trim).unwrap_or_default().to_string();
        if pattern.is_empty() {
            return Ok(Value::Null);
        }
        let title = self.title_of(call, ty, id).ok().as_ref().and_then(title_text).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| id.to_string());
        let folder = folder_for(&pattern, ty, id, &title);
        let row = self.rows(
            "INSERT INTO sepia.filings (document_id, object_type, object_id, system, folder, name, created_by) VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
            &[&document, &ty, &id, &system, &folder, &name, &call.actor.id],
        )?;
        let filing: i64 = row[0].get(0);
        Ok(json!({ "id": filing, "state": "waiting", "folder": folder }))
    }

    /// The files on a record the actor may read: every document linked to it that they may read, with whether Sepia
    /// keeps its bytes, and where filing it stands. A record they can't read is refused as one that isn't there.
    pub(super) fn attachments(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let level = call.actor.clearance.level as i32;
        let compartments: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let rows = self.rows(
            "SELECT d.id, d.source, d.filename, d.mime_type, d.page_count, d.byte_size, d.level, d.compartments, d.title, d.created_at::text, d.created_by,
                    (SELECT count(*) FROM sepia.document_chunks c WHERE c.document_id = d.id),
                    EXISTS (SELECT 1 FROM sepia.attachment_files f WHERE f.document_id = d.id),
                    l.role
             FROM sepia.documents d JOIN sepia.document_links l ON l.document_id = d.id
             WHERE l.object_type = $1 AND l.object_id = $2 AND d.level <= $3 AND d.compartments <@ $4
             ORDER BY d.created_at DESC, d.id
             LIMIT $5",
            &[&ty, &id, &level, &compartments, &MOST_LISTED],
        )?;
        // A file's folder is worked out from the record's title as whoever attached it read it, so it's shown only to a
        // reader who may read that title now.
        let sees_title = self.title_of(call, ty, &id).is_ok_and(|title| title.get("withheld").is_none());
        let mut files = Vec::new();
        for row in rows {
            let doc: String = row.get(0);
            let (doc_level, doc_compartments): (i32, Vec<String>) = (row.get(6), row.get(7));
            if self.document_visible_links(call, &doc, doc_level, &doc_compartments)?.is_none() {
                continue;
            }
            let filing = self
                .rows("SELECT state, folder, path, attempts, problem, next_attempt::text FROM sepia.filings WHERE document_id = $1 ORDER BY id DESC LIMIT 1", &[&doc])?
                .first()
                .map(|f| {
                    let (folder, path) = if sees_title { (json!(f.get::<_, String>(1)), json!(f.get::<_, Option<String>>(2))) } else { (withheld(), withheld()) };
                    json!({ "state": f.get::<_, String>(0), "folder": folder, "path": path, "attempts": f.get::<_, i32>(3), "problem": f.get::<_, Option<String>>(4), "next_attempt": f.get::<_, String>(5) })
                });
            call.records.push(format!("Document/{doc}"));
            files.push(json!({
                "id": doc,
                "document": format!("Document/{doc}"),
                "source": row.get::<_, String>(1),
                "filename": row.get::<_, String>(2),
                "mime_type": row.get::<_, String>(3),
                "page_count": row.get::<_, i32>(4),
                "byte_size": row.get::<_, i64>(5),
                "level": self.compiled.ontology.levels.get(doc_level as usize).cloned().unwrap_or_default(),
                "title": row.get::<_, String>(8),
                "created_at": row.get::<_, String>(9),
                "added_by": row.get::<_, String>(10),
                "chunk_count": row.get::<_, i64>(11),
                "file": row.get::<_, bool>(12),
                "role": row.get::<_, String>(13),
                "filing": filing,
            }));
        }
        call.records.push(format!("{ty}/{id}"));
        let total = files.len();
        Ok(json!({ "object": format!("{ty}/{id}"), "files": files, "total": total, "most": MOST_BYTES }))
    }

    /// One file's bytes, as base64, for the dossier's preview and download: only a document Sepia keeps the bytes of,
    /// linked to `object`, which the actor may read, with every record it's linked to. Anything else is no file at all.
    pub(super) fn attachment_file(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let Ok((ty, id)) = self.visible(call, string_arg(args, "object")?) else { return Err(no_such_file()) };
        let doc = string_arg(args, "document")?;
        let doc = doc.strip_prefix("Document/").unwrap_or(doc);
        let rows = self.rows(
            "SELECT d.filename, d.mime_type, d.level, d.compartments, f.bytes
             FROM sepia.documents d
             JOIN sepia.document_links l ON l.document_id = d.id AND l.object_type = $2 AND l.object_id = $3
             JOIN sepia.attachment_files f ON f.document_id = d.id
             WHERE d.id = $1",
            &[&doc, &ty, &id],
        )?;
        let Some(row) = rows.first() else { return Err(no_such_file()) };
        let (doc_level, doc_compartments): (i32, Vec<String>) = (row.get(2), row.get(3));
        if self.document_visible_links(call, doc, doc_level, &doc_compartments)?.is_none() {
            return Err(no_such_file());
        }
        let bytes: Vec<u8> = row.get(4);
        call.records.push(format!("{ty}/{id}"));
        call.records.push(format!("Document/{doc}"));
        Ok(json!({
            "document": format!("Document/{doc}"),
            "filename": row.get::<_, String>(0),
            "mime_type": row.get::<_, String>(1),
            "byte_size": bytes.len(),
            "content_base64": BASE64.encode(&bytes),
        }))
    }

    /// Where the firm's documents are filed, and how filing stands: for whoever may manage, who is cleared for everything,
    /// in Build's Data. `failed` are the ones the outbox gave up on, which can be tried again.
    pub(super) fn filings(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        if !crate::manager::may_manage(self, call.actor) {
            return Err(Refusal::new("not_a_manager", "Filing is for whoever may manage Sepia.", "Ask whoever manages Sepia."));
        }
        let setting = self.rows("SELECT value FROM sepia.settings WHERE key = $1", &[&FILING])?.first().map(|r| r.get::<_, Value>(0)).unwrap_or_else(|| json!({}));
        let rows = self.rows(
            "SELECT f.id, f.document_id, f.object_type, f.object_id, f.folder, f.name, f.state, f.attempts, f.problem, f.next_attempt::text, f.path, f.created_at::text, d.level, d.compartments
             FROM sepia.filings f JOIN sepia.documents d ON d.id = f.document_id
             WHERE f.state <> 'filed' OR f.filed_at > now() - interval '7 days'
             ORDER BY (f.state = 'failed') DESC, f.id DESC
             LIMIT 100",
            &[],
        )?;
        let mut out = Vec::new();
        for row in rows {
            let doc: String = row.get(1);
            let (level, compartments): (i32, Vec<String>) = (row.get(12), row.get(13));
            if self.document_visible_links(call, &doc, level, &compartments)?.is_none() {
                continue;
            }
            out.push(json!({
                "id": row.get::<_, i64>(0),
                "document": format!("Document/{doc}"),
                "object": format!("{}/{}", row.get::<_, String>(2), row.get::<_, String>(3)),
                "folder": row.get::<_, String>(4),
                "name": row.get::<_, String>(5),
                "state": row.get::<_, String>(6),
                "attempts": row.get::<_, i32>(7),
                "problem": row.get::<_, Option<String>>(8),
                "next_attempt": row.get::<_, String>(9),
                "path": row.get::<_, Option<String>>(10),
                "created_at": row.get::<_, String>(11),
            }));
        }
        let reading = self.reading_stands()?;
        Ok(json!({ "store": self.file_store(), "reading": reading, "folder": setting["folder"], "types": setting.get("types").cloned().unwrap_or_else(|| json!({})), "filings": out }))
    }

    /// How reading the file store's files for search stands: whether it's on, how many files have been read, are waiting,
    /// couldn't be read, or have no text Sepia finds. `None` where no file store fills a type.
    fn reading_stands(&mut self) -> Result<Option<Value>, Refusal> {
        let types = super::file_types(self.compiled);
        if types.is_empty() {
            return Ok(None);
        }
        let on = self.rows("SELECT value FROM sepia.settings WHERE key = $1", &[&super::READING])?.first().is_none_or(|r| r.get::<_, Value>(0)["on"] != false);
        let mut counts = [0i64; 4];
        for (ty, _) in &types {
            let rows = self.rows(
                &format!(
                    "SELECT count(*) FILTER (WHERE r.state = 'read'), count(*) FILTER (WHERE r.state IS NULL OR r.state = 'waiting'), count(*) FILTER (WHERE r.state = 'failed'), count(*) FILTER (WHERE r.state IN ('no_text', 'too_big'))
                     FROM {} t LEFT JOIN sepia.file_reads r ON r.object_type = $1 AND r.object_id = t._id WHERE NOT t._source_missing",
                    table(ty)
                ),
                &[ty],
            )?;
            for (n, count) in counts.iter_mut().enumerate() {
                *count += rows.first().map(|r| r.get::<_, i64>(n)).unwrap_or(0);
            }
        }
        Ok(Some(json!({ "on": on, "read": counts[0], "waiting": counts[1], "failed": counts[2], "no_text": counts[3] })))
    }

    /// Sets whether the files of the firm's file store are read before anyone opens them, so search finds what they say
    /// (`on`). Off, a file is read only when somebody opens it, and what has been read stays until its file goes.
    pub(super) fn set_reading(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if !crate::manager::may_manage(self, call.actor) {
            return Err(Refusal::new("not_a_manager", "Reading files for search is for whoever may manage Sepia.", "Ask whoever manages Sepia."));
        }
        let on = args.get("on").and_then(Value::as_bool).ok_or_else(|| Refusal::new("missing_argument", "`on` is required, as true or false.", "Give `on: true` to read files for search, or `on: false` to read them only when they're opened."))?;
        self.client.execute("INSERT INTO sepia.settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&super::READING, &json!({ "on": on })])?;
        Ok(json!({ "on": on }))
    }

    /// Sets where documents are filed: `folder`, a pattern such as `Clients/{title}` for every record, and `types`, a
    /// pattern for each type that files elsewhere, or `""` for one that isn't filed. Empty everywhere, nothing is filed.
    pub(super) fn set_filing(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if !crate::manager::may_manage(self, call.actor) {
            return Err(Refusal::new("not_a_manager", "Filing is for whoever may manage Sepia.", "Ask whoever manages Sepia."));
        }
        let pattern = |raw: &str| -> Result<String, Refusal> {
            let p = raw.trim().trim_matches('/').to_string();
            if p.len() > 300 || p.split('/').any(|part| part.trim() == "..") || p.chars().any(char::is_control) {
                return Err(Refusal::new("bad_pattern", "A folder pattern is a path within the file store, such as Clients/{title}.", "Use folder names and {type}, {title} or {id}, separated by /."));
            }
            Ok(p)
        };
        let folder = pattern(optional_string(args, "folder").unwrap_or_default())?;
        let mut types = serde_json::Map::new();
        if let Some(given) = args.get("types").and_then(Value::as_object) {
            for (ty, p) in given {
                if !self.compiled.ontology.object_types.contains_key(ty) {
                    return Err(Refusal::new("unknown_type", format!("There's no type `{ty}`."), "Name a type of the model."));
                }
                types.insert(ty.clone(), json!(pattern(p.as_str().unwrap_or_default())?));
            }
        }
        let value = json!({ "folder": folder, "types": types });
        self.client.execute("INSERT INTO sepia.settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&FILING, &value])?;
        Ok(value)
    }

    /// Tries a filing the outbox gave up on again, from the start.
    pub(super) fn retry_filing(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if !crate::manager::may_manage(self, call.actor) {
            return Err(Refusal::new("not_a_manager", "Filing is for whoever may manage Sepia.", "Ask whoever manages Sepia."));
        }
        let id = args.get("id").and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", "`id` is required, as a number.", "Give the filing's `id` from `filings`."))?;
        let changed = self.client.execute("UPDATE sepia.filings SET state = 'waiting', attempts = 0, next_attempt = now(), problem = NULL WHERE id = $1 AND state = 'failed'", &[&id])?;
        if changed == 0 {
            return Err(Refusal::new("not_failed", "That filing hasn't failed, so there's nothing to try again.", "Use `filings` to see which have failed."));
        }
        Ok(json!({ "id": id, "state": "waiting" }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("attach", |e, c, a| e.attach(c, a)),
    Tool::unlisted("attachments", |e, c, a| e.attachments(c, a)),
    Tool::unlisted("attachment_file", |e, c, a| e.attachment_file(c, a)),
    Tool::unlisted("filings", |e, c, a| e.filings(c, a)),
    Tool::unlisted("set_filing", |e, c, a| e.set_filing(c, a)),
    Tool::unlisted("retry_filing", |e, c, a| e.retry_filing(c, a)),
    Tool::unlisted("set_reading", |e, c, a| e.set_reading(c, a)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_and_a_folder_never_reach_outside_their_place() {
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("C:\\Users\\x\\brief.pdf"), "brief.pdf");
        assert_eq!(clean_name("..hidden"), "hidden");
        assert_eq!(clean_name("\u{0}\n"), "file");
        assert_eq!(folder_for("Clients/{title}", "Client", "crm:7", "Acme / Sons"), "Clients/Acme - Sons");
        assert_eq!(folder_for("{type}/{title}/../x", "Client", "crm:7", ".."), "Client/-/-/x");
        assert_eq!(folder_for("Records/{id}", "Client", "crm:7", "A"), "Records/7");
    }

    #[test]
    fn plain_text_is_cut_into_passages_and_anything_else_has_none_without_the_worker() {
        let text = "a".repeat(PASSAGE + 10);
        let chunks = plain_passages(text.as_bytes(), "text/plain").unwrap();
        assert_eq!(chunks.len(), 2);
        assert!(plain_passages(b"%PDF-1.4", "application/pdf").is_none());
        assert_eq!(kind_given(Some("image/PNG"), "x.bin"), "image/png");
        assert_eq!(kind_given(Some("text/html; charset=x"), "x.pdf"), "application/pdf");
    }
}
