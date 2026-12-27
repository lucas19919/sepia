//! Documents as records. A contract, an invoice or a letter Sepia keeps is a `Document`, one of Sepia's own types
//! (`own.rs`), so it's listed, filtered, counted, opened and followed like a customer or an order is, and it stands in
//! the graph beside the records it's on.
//!
//! Two links lead from it:
//! - `about` is what it's filed on: the record it was put on, the thread it came with, or the file it's the text of;
//! - `mentions` is what its words name, which the worker found by a number or a name (`sepia.document_mentions`).
//!
//! They're followed back the same way, by the link's whole name: a set of customers leads by `Document.about` to the
//! documents filed on them, and by `Document.mentions` to the ones that name them.
//!
//! The guard:
//! - A document is here only for whoever may read it now, by the one rule every read of a document keeps
//!   (`documents_seen`): its own level and compartments, and every record it's filed on. It's part of each query, so a
//!   count, a page and a total say only what the reader may see.
//! - A mention shows only to someone who may read the record too, and one they can't read isn't counted either. Taking a
//!   mention for right never files the document on the record, which would hide it from whoever can't read that.
//! - Its title and its file's name are whatever somebody outside called it, so they come back marked as untrusted.
//! - A kind can only raise what a document needs, never lower it.

use super::own::{MOST_OWN, Own};
use super::*;
use postgres::GenericClient;
use sepia_ontology::Compiled;
use sepia_search::passages::{LINKED_TYPES, documents_within};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The most records shown as mentioned by one document.
const MOST_MENTIONED: usize = 200;
/// The most documents shown as mentioning one record.
const MOST_NAMING: usize = 50;
/// How many characters are shown either side of the words that name a record.
const MOST_AROUND: usize = 70;
/// The links from a document, as a set of records follows them back.
pub(super) const ABOUT: &str = "Document.about";
pub(super) const MENTIONS: &str = "Document.mentions";

/// What a file is, from its type and its name, in the words a person sorts files by.
pub(super) fn format_of(mime: &str, filename: &str) -> &'static str {
    let ending = filename.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    match ending.as_str() {
        "pdf" => "pdf",
        "docx" | "docm" | "dotx" | "doc" | "gdoc" => "word",
        "xlsx" | "xlsm" | "xltx" | "xls" | "csv" | "gsheet" => "table",
        "pptx" | "pptm" | "ppt" | "gslides" => "slides",
        "txt" | "md" | "html" | "htm" | "json" | "xml" => "text",
        _ if mime.contains("pdf") => "pdf",
        _ if mime.contains("wordprocessing") || mime.contains("msword") || mime.ends_with(".document") => "word",
        _ if mime.contains("spreadsheet") || mime.contains("excel") || mime.contains("csv") => "table",
        _ if mime.contains("presentation") || mime.contains("powerpoint") => "slides",
        _ if mime.starts_with("text/") => "text",
        _ => "other",
    }
}

/// Gives a document the kind its own name says it is, if it says one of the model's kinds and only one, and raises what
/// it needs to what its kind needs. A kind a person gave it stays. Every place that keeps a document calls this in the
/// same transaction, so a document is never there without what its kind needs.
pub fn settle_kind<C: GenericClient>(client: &mut C, compiled: &Compiled, document: &str) -> Result<(), postgres::Error> {
    let kinds = &compiled.ontology.documents;
    if kinds.is_empty() {
        return Ok(());
    }
    let Some(row) = client.query_opt("SELECT filename, title, kind FROM sepia.documents WHERE id = $1", &[&document])? else { return Ok(()) };
    let (filename, title, kept): (String, String, Option<String>) = (row.get(0), row.get(1), row.get(2));
    let kind = match kept.filter(|k| kinds.contains_key(k)) {
        Some(kind) => kind,
        None => {
            let mut said = kinds.keys().filter(|k| crate::drop::named_for(&filename, k, &[]) || crate::drop::named_for(&title, k, &[]));
            match (said.next(), said.next()) {
                (Some(one), None) => one.clone(),
                _ => return Ok(()),
            }
        }
    };
    give_kind(client, compiled, document, &kind, None)
}

/// Gives a document a kind, by a person or by its own name, and raises what it needs to what the kind needs.
fn give_kind<C: GenericClient>(client: &mut C, compiled: &Compiled, document: &str, kind: &str, by: Option<&str>) -> Result<(), postgres::Error> {
    let Some(read) = compiled.ontology.documents.get(kind).map(|k| &k.read) else { return Ok(()) };
    let level = compiled.ontology.levels.iter().position(|l| *l == read.level).unwrap_or(0) as i32;
    let compartments: Vec<String> = read.compartments.iter().cloned().collect();
    client.execute(
        "UPDATE sepia.documents SET kind = $2, kind_by = COALESCE($3, kind_by, 'sepia'), level = GREATEST(level, $4),
                compartments = ARRAY(SELECT DISTINCT unnest(compartments || $5::text[]) ORDER BY 1)
         WHERE id = $1",
        &[&document, &kind, &by, &level, &compartments],
    )?;
    Ok(())
}

impl Engine<'_> {
    /// SQL for whether the reader may read a document `d` now: its own level and compartments, every record it's filed on,
    /// and, for a dropped file, whose it still is. It's the rule `document_visible_links` checks one document by.
    pub(super) fn documents_seen(&mut self, call: &Call<'_>) -> Result<String, Refusal> {
        let level = call.actor.clearance.level;
        let types = self.readable_of(call, LINKED_TYPES)?;
        let held: Vec<String> = call.actor.clearance.compartments.iter().map(|c| text(c)).collect();
        Ok(format!(
            "d.level <= {level} AND d.compartments <@ ARRAY[{}]::text[] AND {} AND {}",
            held.join(", "),
            documents_within(&types, level),
            self.dropped_seen_sql(call.actor),
        ))
    }

    /// SQL that picks out the documents a query names, of those the reader may read: by id, by words in what they're
    /// called, and by the link they're reached along.
    pub(super) fn documents_picked(&mut self, call: &mut Call<'_>, args: &Value) -> Result<String, Refusal> {
        let mut wheres = vec![self.documents_seen(call)?];
        if let Some(ids) = args.get("ids").filter(|v| !v.is_null()) {
            let ids = ids.as_array().ok_or_else(|| Refusal::new("bad_ids", "`ids` is a list of record ids.", "Give `ids` as a list of ids."))?;
            let ids: Vec<String> = ids.iter().filter_map(Value::as_str).map(text).collect();
            wheres.push(format!("d.id = ANY(ARRAY[{}]::text[])", ids.join(", ")));
        }
        for word in optional_string(args, "text").unwrap_or_default().split_whitespace() {
            let pattern = format!("%{}%", word.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            wheres.push(format!("concat_ws(' ', d.title, d.filename, d.kind) ILIKE {}", text(&pattern)));
        }
        if let Some(via) = args.get("via").filter(|v| !v.is_null()) {
            let (to, ids) = self.via_ids(call, via, 1, "Document")?;
            if to != "Document" && !to.is_empty() {
                return Err(Refusal::new("wrong_type", format!("That link leads to {to}, not Document."), format!("Ask for type `{to}`, or follow `{ABOUT}` or `{MENTIONS}` from a record to its documents.")));
            }
            wheres.push(format!("d.id IN (WITH hop AS MATERIALIZED ({ids}) SELECT * FROM hop)"));
        }
        Ok(wheres.join(" AND "))
    }

    /// The documents a set of records leads to, as SQL: those filed on one of them, or those that mention one. `set` is
    /// SQL for the records' ids, of those the reader may read. Whether each document may be read is for the caller.
    pub(super) fn documents_of(link: &str, ty: &str, set: &str) -> Option<String> {
        let (kept, only) = match link {
            ABOUT => ("document_links", ""),
            MENTIONS => ("document_mentions", " AND l.state <> 'rejected'"),
            _ => return None,
        };
        Some(format!(
            "SELECT l.document_id FROM sepia.{kept} l LEFT JOIN sepia.merges g ON g.object_type = l.object_type AND g.from_id = l.object_id
             WHERE l.object_type = {}{only} AND COALESCE(g.into_id, l.object_id) IN ({set})",
            text(ty)
        ))
    }

    /// How many documents a condition on `d` holds for.
    pub(super) fn documents_counted(&mut self, wheres: &str) -> Result<usize, Refusal> {
        Ok(self.rows(&format!("SELECT count(*) FROM sepia.documents d WHERE {wheres}"), &[])?[0].get::<_, i64>(0) as usize)
    }

    /// The documents a condition on `d` holds for, newest first, with what each is about and mentions, as far as the
    /// reader may read those.
    pub(super) fn load_documents(&mut self, call: &Call<'_>, wheres: &str, limit: usize, offset: usize) -> Result<Vec<Own>, Refusal> {
        let rows = self.rows(
            &format!(
                "SELECT d.id, d.title, d.filename, d.source, d.mime_type, d.page_count, d.level, d.kind, d.created_at::text,
                        EXISTS (SELECT 1 FROM sepia.document_chunks c WHERE c.document_id = d.id)
                 FROM sepia.documents d WHERE {wheres} ORDER BY d.created_at DESC, d.id LIMIT {limit} OFFSET {offset}"
            ),
            &[],
        )?;
        let ids: Vec<String> = rows.iter().map(|r| r.get(0)).collect();
        let mut about = self.records_of(call, &ids, false)?;
        let mut mentions = self.records_of(call, &ids, true)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let (id, title, filename, mime): (String, String, String, String) = (r.get(0), r.get(1), r.get(2), r.get(4));
            let mut own = Own::new(id.clone());
            own.title = untrusted(json!(if title.trim().is_empty() { &filename } else { &title }));
            own.set("filename", untrusted(json!(filename)));
            own.set("kind", json!(r.get::<_, Option<String>>(7).filter(|k| self.compiled.ontology.documents.contains_key(k))));
            own.set("format", json!(format_of(&mime, &filename)));
            own.set("source", json!(r.get::<_, String>(3)));
            own.set("pages", json!(r.get::<_, i32>(5)));
            own.set("level", json!(self.compiled.ontology.levels.get(r.get::<_, i32>(6).max(0) as usize)));
            own.set("has_text", json!(r.get::<_, bool>(9)));
            let added: String = r.get(8);
            own.set("added_at", json!(added));
            own.history.push(("added".into(), added.clone(), json!({ "at": added, "kind": "added" })));
            let filed: Vec<String> = about.remove(&id).unwrap_or_default().into_iter().map(|(object, _)| object).collect();
            // What it's filed on needs no finding.
            let named: Vec<(String, Value)> = mentions.remove(&id).unwrap_or_default().into_iter().filter(|(object, _)| !filed.contains(object)).collect();
            if !named.is_empty() {
                own.more.insert("links", Map::from_iter([("mentioned".to_string(), json!(named.iter().map(|(_, how)| how).collect::<Vec<_>>()))]));
            }
            own.links.insert("about", filed);
            own.links.insert("mentions", named.into_iter().map(|(object, _)| object).collect());
            out.push(own);
        }
        Ok(out)
    }

    /// The records each of these documents is filed on, or mentions, that the reader may read, under the id each has now.
    /// A mention also says how it was found and where.
    fn records_of(&mut self, call: &Call<'_>, documents: &[String], mentioned: bool) -> Result<BTreeMap<String, Vec<(String, Value)>>, Refusal> {
        let mut out: BTreeMap<String, Vec<(String, Value)>> = BTreeMap::new();
        if documents.is_empty() {
            return Ok(out);
        }
        let (kept, more) = if mentioned { ("document_mentions", "l.how, l.said, l.page, l.chunk_index, l.state") } else { ("document_links", "NULL::text, NULL::text, NULL::int, NULL::int, NULL::text") };
        let rows = self.rows(
            &format!(
                "SELECT l.document_id, l.object_type, COALESCE(g.into_id, l.object_id), {more}
                 FROM sepia.{kept} l LEFT JOIN sepia.merges g ON g.object_type = l.object_type AND g.from_id = l.object_id
                 WHERE l.document_id = ANY($1){} ORDER BY l.document_id, {}l.object_type, l.object_id",
                if mentioned { " AND l.state <> 'rejected'" } else { "" },
                if mentioned { "l.state = 'accepted' DESC, l.how = 'number' DESC, l.chunk_index NULLS FIRST, " } else { "" },
            ),
            &[&documents],
        )?;
        let level = call.actor.clearance.level as i32;
        let mut by_type: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for r in &rows {
            by_type.entry(r.get(1)).or_default().insert(r.get(2));
        }
        let mut readable: HashSet<(String, String)> = HashSet::new();
        for (ty, ids) in by_type {
            if !self.can_read_type(call.actor, &ty) {
                continue;
            }
            let ids: Vec<String> = ids.into_iter().collect();
            for r in self.rows(&format!("SELECT _id FROM {} WHERE _id = ANY($1) AND _level <= $2", table(&ty)), &[&ids, &level])? {
                readable.insert((ty.clone(), r.get(0)));
            }
        }
        for r in &rows {
            let key: (String, String) = (r.get(1), r.get(2));
            if !readable.contains(&key) {
                continue;
            }
            let (document, object) = (r.get::<_, String>(0), format!("{}/{}", key.0, key.1));
            let list = out.entry(document.clone()).or_default();
            if list.len() >= MOST_MENTIONED || list.iter().any(|(there, _)| *there == object) {
                continue;
            }
            let mut how = Value::Null;
            if mentioned {
                how = json!({ "object": object, "how": r.get::<_, String>(3), "said": untrusted(json!(r.get::<_, String>(4))), "state": r.get::<_, String>(7) });
                if let (Some(page), Some(chunk)) = (r.get::<_, Option<i32>>(5), r.get::<_, Option<i32>>(6)) {
                    how["page"] = json!(page);
                    how["cite"] = json!(super::documents::citation_id(&document, chunk));
                }
            }
            list.push((object, how));
        }
        Ok(out)
    }

    /// One document, if the reader may read it. One they can't looks the same as one that isn't there.
    pub(super) fn one_document(&mut self, call: &Call<'_>, id: &str) -> Result<Own, Refusal> {
        let wheres = format!("d.id = {} AND {}", text(id), self.documents_seen(call)?);
        self.load_documents(call, &wheres, 1, 0)?.pop().ok_or_else(Refusal::not_found)
    }

    /// The documents a query names, before its filter: the newest, up to [`MOST_OWN`], and whether there are more.
    pub(super) fn documents_set(&mut self, call: &mut Call<'_>, args: &Value) -> Result<(Vec<Own>, bool), Refusal> {
        let wheres = self.documents_picked(call, args)?;
        let mut set = self.load_documents(call, &wheres, MOST_OWN + 1, 0)?;
        let more = set.len() > MOST_OWN;
        set.truncate(MOST_OWN);
        Ok((set, more))
    }

    /// What stands around a record in the graph beyond its own links: the documents filed on it, and the ones that
    /// mention it, of those the reader may read.
    pub(super) fn documents_around(&mut self, call: &mut Call<'_>, ty: &str, id: &str, per_link: usize, only: Option<&Vec<String>>) -> Result<Vec<Value>, Refusal> {
        let mut out = Vec::new();
        for (name, link) in [("documents", ABOUT), ("mentioned_in", MENTIONS)] {
            if only.is_some_and(|o| !o.iter().any(|l| l == name)) {
                continue;
            }
            let of = Self::documents_of(link, ty, &text(id)).expect("both are links of a document");
            // One that's filed on the record names it too, and is shown once.
            let filed = if link == MENTIONS { format!(" AND d.id NOT IN ({})", Self::documents_of(ABOUT, ty, &text(id)).expect("it's a link of a document")) } else { String::new() };
            let wheres = format!("{} AND d.id IN ({of}){filed}", self.documents_seen(call)?);
            let total = self.documents_counted(&wheres)?;
            if total == 0 {
                continue;
            }
            let records: Vec<Value> = self
                .load_documents(call, &wheres, per_link, 0)?
                .into_iter()
                .map(|d| {
                    let object = format!("Document/{}", d.id);
                    call.records.push(object.clone());
                    json!({ "object": object, "title": d.title, "flags": [] })
                })
                .collect();
            out.push(json!({ "link": name, "to": "Document", "cardinality": "many", "total": total, "records": records }));
        }
        Ok(out)
    }

    /// The documents whose words name a record and that aren't filed on it, newest first, each with the line that names it
    /// and where that is. One the reader can't read isn't here, and isn't counted.
    pub(super) fn mentioned_in(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let filed = Self::documents_of(ABOUT, ty, &text(&id)).expect("it's a link of a document");
        let seen = self.documents_seen(call)?;
        let rows = self.rows(
            &format!(
                "SELECT d.id, COALESCE(NULLIF(d.title, ''), d.filename), d.kind, d.created_at::text, m.said, m.chunk_index, c.text, m.state
                 FROM sepia.document_mentions m JOIN sepia.documents d ON d.id = m.document_id
                 LEFT JOIN sepia.merges g ON g.object_type = m.object_type AND g.from_id = m.object_id
                 LEFT JOIN sepia.document_chunks c ON c.document_id = m.document_id AND c.chunk_index = m.chunk_index
                 WHERE m.object_type = $1 AND COALESCE(g.into_id, m.object_id) = $2 AND m.state <> 'rejected' AND {seen} AND d.id NOT IN ({filed})
                 ORDER BY d.created_at DESC, d.id, m.object_id LIMIT {}",
                MOST_NAMING + 1
            ),
            &[&ty, &id],
        )?;
        let mut found: Vec<Value> = Vec::new();
        for r in rows.iter().take(MOST_NAMING) {
            let document: String = r.get(0);
            if found.last().is_some_and(|f| f["document"]["id"] == json!(document)) {
                continue;
            }
            let said: String = r.get(4);
            let place = r.get::<_, Option<String>>(6).and_then(|words| line_around(&words, &said));
            let mut one = json!({
                "document": { "id": document, "title": untrusted(json!(r.get::<_, String>(1))), "kind": r.get::<_, Option<String>>(2) },
                "at": r.get::<_, String>(3),
                "said": untrusted(json!(place.as_ref().map_or(&said, |(line, _, _)| line))),
                "state": r.get::<_, String>(7),
            });
            if let (Some(chunk), Some((_, start, end))) = (r.get::<_, Option<i32>>(5), place)
                && let Some(passage) = self.passage_for(call, &document, chunk, Some((start, end)), None)?
            {
                one["passage"] = passage;
            }
            call.records.push(format!("Document/{document}"));
            found.push(one);
        }
        let object = format!("{ty}/{id}");
        call.records.push(object.clone());
        Ok(json!({ "object": object, "mentioned_in": found, "more": rows.len() > MOST_NAMING }))
    }

    /// Says what kind of document one is, by a person who may read it.
    pub(super) fn set_document_kind(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" {
            return Err(Refusal::new("people_only", "A person says what kind of document something is.", "Ask a person who may read it."));
        }
        let kind = string_arg(args, "kind")?;
        let id = strip_document(string_arg(args, "document")?);
        self.one_document(call, id)?;
        let compiled = self.compiled;
        let Some(of) = compiled.ontology.documents.get(kind) else {
            let known: Vec<&str> = compiled.ontology.documents.keys().map(String::as_str).collect();
            let fix = if known.is_empty() { "Add kinds under `documents: kinds:` in the model first.".to_string() } else { format!("Use one of: {}.", known.join(", ")) };
            return Err(Refusal::new("unknown_kind", format!("The model has no kind of document called `{kind}`."), fix));
        };
        // Someone who gave it a kind above themself would lose it from their own sight, and couldn't put it right.
        if !call.actor.clearance.covers(&self.checker.need_of(&of.read)) {
            return Err(Refusal::new("not_cleared", "Documents of that kind need more clearance than you have.", "Ask someone cleared for that kind to say so."));
        }
        let by = call.actor.id.clone();
        give_kind(&mut self.client, compiled, id, kind, Some(&by))?;
        call.records.push(format!("Document/{id}"));
        Ok(json!({ "document": format!("Document/{id}"), "kind": kind }))
    }

    /// Says whether a record a document was found to mention is the right one (`right`), by a person who may read both.
    /// One that isn't is never found there again.
    pub(super) fn decide_mention(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" {
            return Err(Refusal::new("people_only", "A person says whether a document means a record.", "Ask a person who may read both."));
        }
        let right = args.get("right").and_then(Value::as_bool).ok_or_else(|| Refusal::new("missing_argument", "`right` is required, as true or false.", "Give `right: true` if the document means this record, or `right: false` if it doesn't."))?;
        let id = strip_document(string_arg(args, "document")?);
        self.one_document(call, id)?;
        let (ty, record) = self.visible(call, string_arg(args, "object")?)?;
        let object = format!("{ty}/{record}");
        let state = if right { "accepted" } else { "rejected" };
        let changed = self.client.execute(
            "UPDATE sepia.document_mentions m SET state = $4, decided_by = $5, decided_at = now()
             WHERE m.document_id = $1 AND m.object_type = $2
               AND (m.object_id = $3 OR m.object_id IN (SELECT from_id FROM sepia.merges WHERE object_type = $2 AND into_id = $3))",
            &[&id, &ty, &record, &state, &call.actor.id],
        )?;
        if changed == 0 {
            return Err(Refusal::new("not_mentioned", "Sepia didn't find that record in this document.", "Read the document to see the records it mentions."));
        }
        call.records.push(format!("Document/{id}"));
        call.records.push(object.clone());
        Ok(json!({ "document": format!("Document/{id}"), "object": object, "state": state }))
    }
}

/// The line of a passage where some words stand, cut to what reads at a glance, and the words' place in the passage in
/// characters.
fn line_around(passage: &str, said: &str) -> Option<(String, i32, i32)> {
    let at = passage.find(said).filter(|_| !said.is_empty())?;
    let start = passage[..at].chars().count();
    let length = said.chars().count();
    let from = passage[..at].rfind('\n').map_or(0, |n| n + 1);
    let to = passage[at + said.len()..].find('\n').map_or(passage.len(), |n| at + said.len() + n);
    let line: Vec<char> = passage[from..to].chars().collect();
    let here = passage[from..at].chars().count();
    let first = here.saturating_sub(MOST_AROUND);
    let last = (here + length + MOST_AROUND).min(line.len());
    // Cut between words, never inside one.
    let first = if first == 0 { 0 } else { (first..here).find(|i| line[*i].is_whitespace()).map_or(here, |i| i + 1) };
    let last = if last == line.len() { last } else { (here + length..last).rev().find(|i| line[*i].is_whitespace()).unwrap_or(here + length) };
    let words: String = line[first..last].iter().collect();
    let shown = format!("{}{}{}", if first > 0 { "… " } else { "" }, words.trim(), if last < line.len() { " …" } else { "" });
    Some((shown, start as i32, (start + length) as i32))
}

fn strip_document(given: &str) -> &str {
    given.strip_prefix("Document/").unwrap_or(given)
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("mentioned_in", |e, c, a| e.mentioned_in(c, a)),
    Tool::unlisted("set_document_kind", |e, c, a| e.set_document_kind(c, a)),
    Tool::unlisted("decide_mention", |e, c, a| e.decide_mention(c, a)),
];

#[cfg(test)]
mod tests {
    use super::line_around;

    #[test]
    fn the_line_that_names_a_record_is_cut_between_words() {
        let text = "Minutes\nTannbrück Möbel wants the spring order in May\nNext meeting in June";
        let (line, start, end) = line_around(text, "Tannbrück Möbel").unwrap();
        assert_eq!((line.as_str(), start, end), ("Tannbrück Möbel wants the spring order in May", 8, 23));
        let long = format!("{} K-10422 {}", "before ".repeat(20).trim(), "after ".repeat(20).trim());
        let (line, start, end) = line_around(&long, "K-10422").unwrap();
        assert!(line.starts_with("… before") && line.ends_with("after …") && line.contains(" K-10422 "), "{line}");
        assert_eq!(long.chars().skip(start as usize).take((end - start) as usize).collect::<String>(), "K-10422");
        assert_eq!(line_around(text, "Osterkamp"), None);
    }
}
