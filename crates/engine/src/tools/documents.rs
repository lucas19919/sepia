//! Semantic document engine tools: ingesting extracted documents with page/span chunks, listing
//! documents on an ontology object, searching chunks with citation IDs (`Document/<id>#chunk.<n>`),
//! and reading document passages — all enforced by Sepia's clearance guard.
//!
//! Security guarantees:
//! - A document inherits at least the clearance level and compartments of every ontology object it
//!   links to when ingested, and an actor can never ingest a document above their own clearance.
//! - On every read (`documents`, `search_documents`, `read_document`), Sepia enforces BOTH the
//!   document's stored level/compartments AND re-checks every linked ontology object's live level
//!   so a record raised after ingestion immediately hides any document attached to it.
//! - Document chunk text is always wrapped in `untrusted(...)` so models treat document passages as
//!   outsider words rather than instructions.
//! - Ingesting never writes over a document the caller can't read, and a file `open_file` keeps is
//!   written only by opening the file again, so nobody can put other words in a document's place.

use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const MOST_DOCS: i64 = 100;
const MOST_HITS: i64 = 25;
const MOST_CHUNKS: i64 = 50;

pub fn search_definition() -> Value {
    json!({
        "name": "search_documents",
        "description": "Searches extracted documents (PDFs, email attachments, text) by keywords or exact reference numbers and returns matching passages with page numbers and citation IDs (`Document/<id>#chunk.<n>`). Optionally scope to one record (`object: \"Type/id\"`). Only returns documents you are cleared to read.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Keywords, clause text, or reference numbers (such as an invoice or PO number)." },
                "object": { "type": "string", "description": "Optional record written Type/id to restrict search to documents attached to that record." },
                "limit": { "type": "integer", "description": "At most 25. Defaults to 10." }
            },
            "required": ["query"]
        }
    })
}

pub fn read_definition() -> Value {
    json!({
        "name": "read_document",
        "description": "Reads metadata, linked records, and ordered citation chunks (`Document/<id>#chunk.<n>`) of one document you are cleared to read. Optionally filter by `page` or `chunk_index`.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "The document id (or `Document/<id>`)." },
                "page": { "type": "integer", "description": "Optional 1-based page number to read." },
                "chunk_index": { "type": "integer", "description": "Optional specific chunk index to read." },
                "limit": { "type": "integer", "description": "At most 50. Defaults to 20." }
            },
            "required": ["id"]
        }
    })
}

pub fn list_definition() -> Value {
    json!({
        "name": "documents",
        "description": "Lists documents you are cleared to read, optionally filtered to one ontology record (`object: \"Type/id\"`), linked `types`, or `source`.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": { "type": "string", "description": "Optional record written Type/id." },
                "types": { "type": "array", "items": { "type": "string" }, "description": "Optional list of ontology type names; returns only documents linked to at least one of those types." },
                "source": { "type": "string", "description": "Optional source name such as `files`, `mail`, or `upload`." },
                "limit": { "type": "integer", "description": "At most 100. Defaults to 50." }
            }
        }
    })
}

/// How the ids of the documents `open_file` keeps begin. Only opening the file writes one.
pub(super) const OPENED: &str = "open:";

/// What the ids of documents Sepia keeps itself start with: an opened file's, an attachment's, a finalized record's
/// PDF, a signed copy, and a PDF dropped to make a record from.
const KEPT_BY_SEPIA: [&str; 5] = [OPENED, "attachment:", "finalized:", "signed:", pdfs::DROPPED];

/// An id the caller may not write a document under. It says the same whether or not a document has that id, beyond
/// the caller's sight, so it tells them nothing about one.
fn id_taken() -> Refusal {
    Refusal::new(
        "id_taken",
        "A document can't be kept under that id.",
        "Leave `id` out, and Sepia gives the document an id from its text, or choose another id.",
    )
}

fn no_such_document() -> Refusal {
    Refusal::new(
        "not_found",
        "There's no such document, or you can't read it.",
        "Use `documents` or `search_documents` to find documents you can read.",
    )
}

fn strip_doc_prefix(raw: &str) -> &str {
    raw.strip_prefix("Document/").unwrap_or(raw)
}

fn citation_id(doc_id: &str, chunk_index: i32) -> String {
    format!("Document/{doc_id}#chunk.{chunk_index}")
}

impl<'a> Engine<'a> {
    /// Checks whether a document is readable right now: its own clearance fits the actor AND every
    /// linked ontology object is currently readable by the actor (catching records raised since
    /// ingestion). Returns the visible linked objects when allowed, or `None` when hidden.
    pub(crate) fn document_visible_links(
        &mut self,
        call: &Call<'_>,
        doc_id: &str,
        doc_level: i32,
        doc_compartments: &[String],
    ) -> Result<Option<Vec<Value>>, Refusal> {
        let actor_level = call.actor.clearance.level as i32;
        if doc_level > actor_level {
            return Ok(None);
        }
        if !doc_compartments.iter().all(|c| call.actor.clearance.compartments.contains(c)) {
            return Ok(None);
        }
        // A dropped PDF that isn't a record yet is its dropper's own, until it's sent to Decisions.
        if doc_id.starts_with(pdfs::DROPPED) && !self.dropped_seen(call, doc_id)? {
            return Ok(None);
        }
        let link_rows = self.rows(
            "SELECT object_type, object_id, role FROM sepia.document_links WHERE document_id = $1 ORDER BY object_type, object_id",
            &[&doc_id],
        )?;
        let mut links = Vec::with_capacity(link_rows.len());
        for row in link_rows {
            let (ty, oid, role): (String, String, String) = (row.get(0), row.get(1), row.get(2));
            // If the linked object's type or live row is above the reader, hide the whole document so
            // nothing about a raised record leaks through its attachment.
            if !self.can_read_type(call.actor, &ty) {
                return Ok(None);
            }
            let current = self.current_id(&ty, &oid)?;
            let exists = self.rows(
                &format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(&ty)),
                &[&current, &actor_level],
            )?;
            if exists.is_empty() {
                return Ok(None);
            }
            links.push(json!({ "object": format!("{ty}/{current}"), "type": ty, "id": current, "role": role }));
        }
        Ok(Some(links))
    }

    fn resolve_level_name(&self, raw: &str) -> Result<usize, Refusal> {
        self.compiled
            .ontology
            .levels
            .iter()
            .position(|l| l == raw)
            .ok_or_else(|| Refusal::new("unknown_level", format!("There's no clearance level `{raw}`."), "Use one of the model's clearance levels."))
    }

    /// Ingests an extracted document, its citation chunks, and its object links into the store.
    pub(super) fn ingest_document(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        self.keep_asked(call, args, false, true)
    }

    /// Keeps a document, as `ingest_document` does, or as `open_file` keeps what a file says (`opening`), which alone
    /// writes a document whose id begins `open:`. A document already kept is written over only by someone who may read
    /// it, so nobody replaces what a document above them says.
    pub(super) fn keep_document(&mut self, call: &mut Call<'_>, args: &Value, opening: bool) -> Result<Value, Refusal> {
        self.keep_asked(call, args, opening, false)
    }

    /// The same, saying whether it was asked for through `ingest_document` (`asked`), which never writes under the ids
    /// of documents Sepia keeps itself.
    fn keep_asked(&mut self, call: &mut Call<'_>, args: &Value, opening: bool, asked: bool) -> Result<Value, Refusal> {
        let source = string_arg(args, "source")?;
        let filename = string_arg(args, "filename")?;
        let mime_type = optional_string(args, "mime_type").unwrap_or("application/octet-stream");
        let title = optional_string(args, "title").unwrap_or(filename);
        let page_count = args.get("page_count").and_then(Value::as_i64).unwrap_or(1).clamp(1, 10_000) as i32;
        let byte_size = args.get("byte_size").and_then(Value::as_i64).unwrap_or(0).max(0);
        let reply_id = args.get("reply_id").and_then(Value::as_i64);
        let metadata = args.get("metadata").cloned().unwrap_or_else(|| json!({}));

        let chunks_arr = args
            .get("chunks")
            .and_then(Value::as_array)
            .ok_or_else(|| Refusal::new("missing_argument", "`chunks` is required, as a list of extracted text chunks.", "Pass `chunks` from the document extractor."))?;

        let mut parsed_chunks: Vec<(i32, i32, i32, i32, String)> = Vec::with_capacity(chunks_arr.len());
        let mut content_hasher = Sha256::new();
        for (idx, item) in chunks_arr.iter().enumerate() {
            let text_val = item
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| Refusal::new("bad_chunk", "Each chunk must include a string `text`.", "Check the extracted chunks."))?;
            let chunk_index = item.get("chunk_index").and_then(Value::as_i64).unwrap_or(idx as i64) as i32;
            let page = item.get("page").and_then(Value::as_i64).unwrap_or(1).max(1) as i32;
            let char_start = item.get("char_start").and_then(Value::as_i64).unwrap_or(0).max(0) as i32;
            let char_end = item.get("char_end").and_then(Value::as_i64).unwrap_or(text_val.len() as i64).max(char_start as i64) as i32;
            content_hasher.update(text_val.as_bytes());
            content_hasher.update(b"\n");
            parsed_chunks.push((chunk_index, page, char_start, char_end, text_val.to_string()));
        }

        let sha256 = match optional_string(args, "sha256") {
            Some(s) if !s.trim().is_empty() => s.trim().to_string(),
            _ => format!("{:x}", content_hasher.finalize()),
        };
        let doc_id = match optional_string(args, "id") {
            Some(s) if !s.trim().is_empty() => strip_doc_prefix(s.trim()).to_string(),
            _ => format!("{source}:{}", &sha256[..16.min(sha256.len())]),
        };
        if !opening {
            // Documents Sepia keeps itself, of an opened file, an attachment, a finalized record or a signed copy, are
            // only ever written by Sepia, so nobody can put other words in place of what a signed contract says.
            if doc_id.starts_with(OPENED) || (asked && KEPT_BY_SEPIA.iter().any(|prefix| doc_id.starts_with(prefix))) {
                return Err(id_taken());
            }
            let kept = self.rows("SELECT level, compartments FROM sepia.documents WHERE id = $1", &[&doc_id])?;
            if let Some(row) = kept.first() {
                let (level, compartments): (i32, Vec<String>) = (row.get(0), row.get(1));
                if self.document_visible_links(call, &doc_id, level, &compartments)?.is_none() {
                    return Err(id_taken());
                }
            }
        }

        // Determine requested clearance, capped by actor's own clearance.
        let mut level = match optional_string(args, "level") {
            Some(name) => self.resolve_level_name(name)?,
            None => call.actor.clearance.level,
        };
        let mut compartments: BTreeSet<String> = match args.get("compartments").and_then(Value::as_array) {
            Some(arr) => arr.iter().filter_map(Value::as_str).map(String::from).collect(),
            None => BTreeSet::new(),
        };

        if level > call.actor.clearance.level || !compartments.iter().all(|c| call.actor.clearance.compartments.contains(c)) {
            return Err(Refusal::new(
                "not_cleared",
                "You can't ingest a document above your own clearance.",
                "Use a clearance level and compartments you hold.",
            ));
        }

        // Validate every linked object and raise the document's clearance to cover every linked record.
        let mut resolved_links: Vec<(String, String, String)> = Vec::new();
        if let Some(links_arr) = args.get("links").and_then(Value::as_array) {
            for link in links_arr {
                let obj = link
                    .get("object")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Refusal::new("bad_link", "Each link must include `object` as `Type/id`.", "Pass `{\"object\": \"Type/id\"}`."))?;
                let role = link.get("role").and_then(Value::as_str).unwrap_or("attachment").to_string();
                let (ty, oid) = self.visible(call, obj)?;
                let need = self.checker.read_need(ty);
                let row = self.rows(&format!("SELECT _level FROM {} WHERE _id = $1", table(ty)), &[&oid])?;
                let row_level = row.first().map(|r| r.get::<_, i32>(0) as usize).unwrap_or(need.level);
                level = level.max(need.level).max(row_level);
                for c in &need.compartments {
                    compartments.insert(c.clone());
                }
                resolved_links.push((ty.to_string(), oid, role));
            }
        }

        let comps_vec: Vec<String> = compartments.iter().cloned().collect();
        let level_i32 = level as i32;

        self.client.execute(
            "INSERT INTO sepia.documents (id, source, filename, mime_type, sha256, page_count, byte_size, level, compartments, title, reply_id, metadata, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             ON CONFLICT (id) DO UPDATE SET
               source = EXCLUDED.source,
               filename = EXCLUDED.filename,
               mime_type = EXCLUDED.mime_type,
               sha256 = EXCLUDED.sha256,
               page_count = EXCLUDED.page_count,
               byte_size = EXCLUDED.byte_size,
               level = GREATEST(sepia.documents.level, EXCLUDED.level),
               compartments = (SELECT ARRAY(SELECT DISTINCT unnest(sepia.documents.compartments || EXCLUDED.compartments) ORDER BY 1)),
               title = EXCLUDED.title,
               reply_id = COALESCE(EXCLUDED.reply_id, sepia.documents.reply_id),
               metadata = EXCLUDED.metadata",
            &[&doc_id, &source, &filename, &mime_type, &sha256, &page_count, &byte_size, &level_i32, &comps_vec, &title, &reply_id, &metadata, &call.actor.id],
        )?;

        self.client.execute("DELETE FROM sepia.document_chunks WHERE document_id = $1", &[&doc_id])?;
        for (chunk_index, page, char_start, char_end, text_val) in &parsed_chunks {
            self.client.execute(
                "INSERT INTO sepia.document_chunks (document_id, chunk_index, page, char_start, char_end, text)
                 VALUES ($1, $2, $3, $4, $5, $6)",
                &[&doc_id, chunk_index, page, char_start, char_end, text_val],
            )?;
        }

        for (ty, oid, role) in &resolved_links {
            self.client.execute(
                "INSERT INTO sepia.document_links (document_id, object_type, object_id, role)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT (document_id, object_type, object_id) DO UPDATE SET role = EXCLUDED.role",
                &[&doc_id, ty, oid, role],
            )?;
        }

        call.records.push(format!("Document/{doc_id}"));
        let level_name = self.compiled.ontology.levels.get(level).cloned().unwrap_or_default();
        Ok(json!({
            "id": doc_id,
            "document": format!("Document/{doc_id}"),
            "filename": filename,
            "title": title,
            "mime_type": mime_type,
            "page_count": page_count,
            "chunks": parsed_chunks.len(),
            "level": level_name,
            "compartments": comps_vec,
            "links": resolved_links.iter().map(|(ty, oid, role)| json!({ "object": format!("{ty}/{oid}"), "role": role })).collect::<Vec<_>>(),
        }))
    }

    /// Lists documents visible to the actor, optionally filtered to one ontology record or source.
    pub(super) fn list_documents(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(50).clamp(1, MOST_DOCS);
        let source_filter = optional_string(args, "source");
        let types_filter: Option<Vec<String>> = args.get("types").and_then(Value::as_array).map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter(|ty| self.can_read_type(call.actor, ty))
                .map(str::to_string)
                .collect()
        });
        if types_filter.as_ref().is_some_and(Vec::is_empty) {
            return Ok(json!({ "documents": [], "total": 0 }));
        }
        let object_filter = match optional_string(args, "object") {
            Some(obj) => {
                // If the actor cannot read the target object, return empty without revealing existence.
                match self.visible(call, obj) {
                    Ok((ty, oid)) => Some((ty.to_string(), oid)),
                    Err(_) => return Ok(json!({ "documents": [], "total": 0 })),
                }
            }
            None => None,
        };

        let actor_level = call.actor.clearance.level as i32;
        let actor_comps: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();

        let rows = match (&object_filter, &types_filter, source_filter) {
            (Some((ty, oid)), _, Some(src)) => self.rows(
                "SELECT d.id, d.source, d.filename, d.mime_type, d.page_count, d.byte_size, d.level, d.compartments, d.title, d.reply_id, d.created_at::text,
                        (SELECT count(*) FROM sepia.document_chunks c WHERE c.document_id = d.id)
                 FROM sepia.documents d
                 JOIN sepia.document_links l ON l.document_id = d.id
                 WHERE l.object_type = $1 AND l.object_id = $2 AND d.source = $3 AND d.level <= $4 AND d.compartments <@ $5
                 ORDER BY d.created_at DESC, d.id
                 LIMIT $6",
                &[ty, oid, &src, &actor_level, &actor_comps, &(limit * 3)],
            )?,
            (Some((ty, oid)), _, None) => self.rows(
                "SELECT d.id, d.source, d.filename, d.mime_type, d.page_count, d.byte_size, d.level, d.compartments, d.title, d.reply_id, d.created_at::text,
                        (SELECT count(*) FROM sepia.document_chunks c WHERE c.document_id = d.id)
                 FROM sepia.documents d
                 JOIN sepia.document_links l ON l.document_id = d.id
                 WHERE l.object_type = $1 AND l.object_id = $2 AND d.level <= $3 AND d.compartments <@ $4
                 ORDER BY d.created_at DESC, d.id
                 LIMIT $5",
                &[ty, oid, &actor_level, &actor_comps, &(limit * 3)],
            )?,
            (None, Some(tys), Some(src)) => self.rows(
                "SELECT d.id, d.source, d.filename, d.mime_type, d.page_count, d.byte_size, d.level, d.compartments, d.title, d.reply_id, d.created_at::text,
                        (SELECT count(*) FROM sepia.document_chunks c WHERE c.document_id = d.id)
                 FROM sepia.documents d
                 WHERE EXISTS (SELECT 1 FROM sepia.document_links l WHERE l.document_id = d.id AND l.object_type = ANY($1))
                   AND d.source = $2 AND d.level <= $3 AND d.compartments <@ $4
                 ORDER BY d.created_at DESC, d.id
                 LIMIT $5",
                &[tys, &src, &actor_level, &actor_comps, &(limit * 3)],
            )?,
            (None, Some(tys), None) => self.rows(
                "SELECT d.id, d.source, d.filename, d.mime_type, d.page_count, d.byte_size, d.level, d.compartments, d.title, d.reply_id, d.created_at::text,
                        (SELECT count(*) FROM sepia.document_chunks c WHERE c.document_id = d.id)
                 FROM sepia.documents d
                 WHERE EXISTS (SELECT 1 FROM sepia.document_links l WHERE l.document_id = d.id AND l.object_type = ANY($1))
                   AND d.level <= $2 AND d.compartments <@ $3
                 ORDER BY d.created_at DESC, d.id
                 LIMIT $4",
                &[tys, &actor_level, &actor_comps, &(limit * 3)],
            )?,
            (None, None, Some(src)) => self.rows(
                "SELECT d.id, d.source, d.filename, d.mime_type, d.page_count, d.byte_size, d.level, d.compartments, d.title, d.reply_id, d.created_at::text,
                        (SELECT count(*) FROM sepia.document_chunks c WHERE c.document_id = d.id)
                 FROM sepia.documents d
                 WHERE d.source = $1 AND d.level <= $2 AND d.compartments <@ $3
                 ORDER BY d.created_at DESC, d.id
                 LIMIT $4",
                &[&src, &actor_level, &actor_comps, &(limit * 3)],
            )?,
            (None, None, None) => self.rows(
                "SELECT d.id, d.source, d.filename, d.mime_type, d.page_count, d.byte_size, d.level, d.compartments, d.title, d.reply_id, d.created_at::text,
                        (SELECT count(*) FROM sepia.document_chunks c WHERE c.document_id = d.id)
                 FROM sepia.documents d
                 WHERE d.level <= $1 AND d.compartments <@ $2
                 ORDER BY d.created_at DESC, d.id
                 LIMIT $3",
                &[&actor_level, &actor_comps, &(limit * 3)],
            )?,
        };

        let mut out = Vec::new();
        for row in rows {
            if out.len() >= limit as usize {
                break;
            }
            let id: String = row.get(0);
            let doc_level: i32 = row.get(6);
            let doc_comps: Vec<String> = row.get(7);
            let Some(links) = self.document_visible_links(call, &id, doc_level, &doc_comps)? else {
                continue;
            };
            call.records.push(format!("Document/{id}"));
            let level_name = self.compiled.ontology.levels.get(doc_level as usize).cloned().unwrap_or_default();
            out.push(json!({
                "id": id,
                "document": format!("Document/{id}"),
                "source": row.get::<_, String>(1),
                "filename": row.get::<_, String>(2),
                "mime_type": row.get::<_, String>(3),
                "page_count": row.get::<_, i32>(4),
                "byte_size": row.get::<_, i64>(5),
                "level": level_name,
                "compartments": doc_comps,
                "title": row.get::<_, String>(8),
                "reply_id": row.get::<_, Option<i64>>(9),
                "created_at": row.get::<_, String>(10),
                "chunk_count": row.get::<_, i64>(11),
                "links": links,
            }));
        }

        let total = out.len();
        Ok(json!({ "documents": out, "total": total }))
    }

    /// Searches document chunks visible to the actor using full-text (simple/English/German) plus
    /// exact substring matching for reference numbers, returning exact page and citation IDs.
    pub(super) fn search_documents(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let query = string_arg(args, "query")?.trim();
        if query.is_empty() {
            return Ok(json!({ "hits": [], "total": 0 }));
        }
        let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(10).clamp(1, MOST_HITS);
        let object_filter = match optional_string(args, "object") {
            Some(obj) => match self.visible(call, obj) {
                Ok((ty, oid)) => Some((ty.to_string(), oid)),
                Err(_) => return Ok(json!({ "hits": [], "total": 0 })),
            },
            None => None,
        };

        let actor_level = call.actor.clearance.level as i32;
        let actor_comps: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let like_pattern = format!("%{}%", query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));

        let rows = match &object_filter {
            Some((ty, oid)) => self.rows(
                "SELECT d.id, d.filename, d.title, d.source, d.level, d.compartments,
                        c.chunk_index, c.page, c.char_start, c.char_end, c.text,
                        (
                            ts_rank_cd(c.words, websearch_to_tsquery('simple', $1))
                          + ts_rank_cd(c.words, websearch_to_tsquery('english', $1))
                          + ts_rank_cd(c.words, websearch_to_tsquery('german', $1))
                          + CASE WHEN c.text ILIKE $2 ESCAPE '\\' THEN 0.5 ELSE 0.0 END
                        )::float8 AS score
                 FROM sepia.document_chunks c
                 JOIN sepia.documents d ON d.id = c.document_id
                 JOIN sepia.document_links l ON l.document_id = d.id
                 WHERE l.object_type = $3 AND l.object_id = $4
                   AND d.level <= $5 AND d.compartments <@ $6
                   AND (
                        c.words @@ websearch_to_tsquery('simple', $1)
                     OR c.words @@ websearch_to_tsquery('english', $1)
                     OR c.words @@ websearch_to_tsquery('german', $1)
                     OR c.text ILIKE $2 ESCAPE '\\'
                   )
                 ORDER BY score DESC, d.created_at DESC, c.chunk_index ASC
                 LIMIT $7",
                &[&query, &like_pattern, ty, oid, &actor_level, &actor_comps, &(limit * 3)],
            )?,
            None => self.rows(
                "SELECT d.id, d.filename, d.title, d.source, d.level, d.compartments,
                        c.chunk_index, c.page, c.char_start, c.char_end, c.text,
                        (
                            ts_rank_cd(c.words, websearch_to_tsquery('simple', $1))
                          + ts_rank_cd(c.words, websearch_to_tsquery('english', $1))
                          + ts_rank_cd(c.words, websearch_to_tsquery('german', $1))
                          + CASE WHEN c.text ILIKE $2 ESCAPE '\\' THEN 0.5 ELSE 0.0 END
                        )::float8 AS score
                 FROM sepia.document_chunks c
                 JOIN sepia.documents d ON d.id = c.document_id
                 WHERE d.level <= $3 AND d.compartments <@ $4
                   AND (
                        c.words @@ websearch_to_tsquery('simple', $1)
                     OR c.words @@ websearch_to_tsquery('english', $1)
                     OR c.words @@ websearch_to_tsquery('german', $1)
                     OR c.text ILIKE $2 ESCAPE '\\'
                   )
                 ORDER BY score DESC, d.created_at DESC, c.chunk_index ASC
                 LIMIT $5",
                &[&query, &like_pattern, &actor_level, &actor_comps, &(limit * 3)],
            )?,
        };

        let mut hits = Vec::new();
        for row in rows {
            if hits.len() >= limit as usize {
                break;
            }
            let doc_id: String = row.get(0);
            let doc_level: i32 = row.get(4);
            let doc_comps: Vec<String> = row.get(5);
            let Some(links) = self.document_visible_links(call, &doc_id, doc_level, &doc_comps)? else {
                continue;
            };
            let chunk_index: i32 = row.get(6);
            let page: i32 = row.get(7);
            let char_start: i32 = row.get(8);
            let char_end: i32 = row.get(9);
            let chunk_text: String = row.get(10);
            let score: f64 = row.get(11);
            let part = citation_id(&doc_id, chunk_index);
            call.records.push(format!("Document/{doc_id}"));
            hits.push(json!({
                "part": part,
                "citation": part,
                "document_id": doc_id,
                "document": format!("Document/{doc_id}"),
                "filename": row.get::<_, String>(1),
                "title": row.get::<_, String>(2),
                "source": row.get::<_, String>(3),
                "chunk_index": chunk_index,
                "page": page,
                "char_start": char_start,
                "char_end": char_end,
                "score": score,
                "text": untrusted(json!(chunk_text)),
                "links": links,
            }));
        }

        let total = hits.len();
        Ok(json!({ "hits": hits, "total": total }))
    }

    /// Reads one document and its citation-indexed chunks through the security guard.
    pub(super) fn read_document(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let raw_id = string_arg(args, "id")?;
        let doc_id = strip_doc_prefix(raw_id);
        let page_filter = args.get("page").and_then(Value::as_i64).map(|p| p as i32);
        let chunk_filter = args.get("chunk_index").and_then(Value::as_i64).map(|c| c as i32);
        let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(20).clamp(1, MOST_CHUNKS);

        let rows = self.rows(
            "SELECT id, source, filename, mime_type, sha256, page_count, byte_size, level, compartments, title, reply_id, metadata, created_at::text
             FROM sepia.documents WHERE id = $1",
            &[&doc_id],
        )?;
        let Some(row) = rows.first() else {
            return Err(no_such_document());
        };
        let doc_level: i32 = row.get(7);
        let doc_comps: Vec<String> = row.get(8);
        let Some(links) = self.document_visible_links(call, doc_id, doc_level, &doc_comps)? else {
            return Err(no_such_document());
        };

        let chunk_rows = match (page_filter, chunk_filter) {
            (_, Some(ci)) => self.rows(
                "SELECT chunk_index, page, char_start, char_end, text FROM sepia.document_chunks WHERE document_id = $1 AND chunk_index = $2 ORDER BY chunk_index LIMIT $3",
                &[&doc_id, &ci, &limit],
            )?,
            (Some(pg), None) => self.rows(
                "SELECT chunk_index, page, char_start, char_end, text FROM sepia.document_chunks WHERE document_id = $1 AND page = $2 ORDER BY chunk_index LIMIT $3",
                &[&doc_id, &pg, &limit],
            )?,
            (None, None) => self.rows(
                "SELECT chunk_index, page, char_start, char_end, text FROM sepia.document_chunks WHERE document_id = $1 ORDER BY chunk_index LIMIT $2",
                &[&doc_id, &limit],
            )?,
        };

        let chunks: Vec<Value> = chunk_rows
            .iter()
            .map(|r| {
                let ci: i32 = r.get(0);
                let txt: String = r.get(4);
                json!({
                    "part": citation_id(doc_id, ci),
                    "chunk_index": ci,
                    "page": r.get::<_, i32>(1),
                    "char_start": r.get::<_, i32>(2),
                    "char_end": r.get::<_, i32>(3),
                    "text": untrusted(json!(txt)),
                })
            })
            .collect();

        call.records.push(format!("Document/{doc_id}"));
        let level_name = self.compiled.ontology.levels.get(doc_level as usize).cloned().unwrap_or_default();
        Ok(json!({
            "id": row.get::<_, String>(0),
            "document": format!("Document/{doc_id}"),
            "source": row.get::<_, String>(1),
            "filename": row.get::<_, String>(2),
            "mime_type": row.get::<_, String>(3),
            "sha256": row.get::<_, String>(4),
            "page_count": row.get::<_, i32>(5),
            "byte_size": row.get::<_, i64>(6),
            "level": level_name,
            "compartments": doc_comps,
            "title": row.get::<_, String>(9),
            "reply_id": row.get::<_, Option<i64>>(10),
            "metadata": row.get::<_, Value>(11),
            "created_at": row.get::<_, String>(12),
            "links": links,
            "chunks": chunks,
        }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("ingest_document", |e, c, a| e.ingest_document(c, a)),
    Tool::listed("documents", Who::Anyone, 240, list_definition, |e, c, a| e.list_documents(c, a)),
    Tool::listed("search_documents", Who::Anyone, 250, search_definition, |e, c, a| e.search_documents(c, a)),
    Tool::listed("read_document", Who::Anyone, 260, read_definition, |e, c, a| e.read_document(c, a)),
];
