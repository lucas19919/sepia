//! What documents and email say, kept ready to search passage by passage.
//!
//! Each passage of a document says which document it's from (`about`), because a clause alone rarely names its
//! contract. An email message is cut into passages here, and each is about the message's subject. Both get their words
//! as they're kept, and their vectors after each sync, or within the minute from the outbox worker.
//!
//! A passage is never above what it's from: `documents_within` and `messages_within` are the one place that says which
//! may be read at a clearance, as the records they belong to are now. The engine asks them for a reader, and
//! `documents_for` for a model that embeds a document or reads it, so what a model may not receive is never sent.

use crate::embed::Embedder;
use crate::index::{embed_entries, embed_missing, fit_columns};
use postgres::{Client, GenericClient};
use sepia_ontology::Compiled;
use sepia_ontology::check::Checker;
use sepia_schema::{table, text};
use serde_json::Value;
use std::error::Error;

/// How long an email's passage is at most, and how much of one the next repeats, in characters. The connectors cut
/// documents the same way (`connectors/sepia_connectors/documents.py`).
const LONGEST: usize = 900;
const OVERLAP: usize = 120;
/// The longest a section's heading is kept.
const LONGEST_SECTION: usize = 200;
/// About the most of each kind one round of the outbox worker embeds, so a long backlog never holds up what's to be
/// sent. A round that reaches it is followed by another at once, and a sync embeds the rest.
pub const MOST_A_ROUND: u64 = 256;

/// A passage of a document, as the extractor gives it.
pub struct Piece {
    pub index: i32,
    pub page: i32,
    pub start: i32,
    pub end: i32,
    pub text: String,
    pub section: Option<String>,
}

impl Piece {
    /// The `nth` passage of a document as the extractor wrote it, or nothing if it has no text.
    pub fn read(passage: &Value, nth: usize) -> Option<Self> {
        let text = passage["text"].as_str()?.to_string();
        let number = |key: &str, otherwise: i64| passage[key].as_i64().unwrap_or(otherwise);
        let start = number("char_start", 0).max(0);
        Some(Self {
            index: number("chunk_index", nth as i64) as i32,
            page: number("page", 1).max(1) as i32,
            start: start as i32,
            end: number("char_end", text.len() as i64).max(start) as i32,
            section: passage["section"].as_str().map(|s| s.trim().chars().take(LONGEST_SECTION).collect::<String>()).filter(|s| !s.is_empty()),
            text,
        })
    }
}

/// The words of a text in each language search reads, as SQL.
fn words(expr: &str) -> String {
    format!("(to_tsvector('simple', {expr}) || to_tsvector('english', {expr}) || to_tsvector('german', {expr}))")
}

/// Keeps a document's passages in place of any it had, each saying what it's from. A quote of a passage that now says
/// something else, or is gone, is given the passage as it was, so it goes on saying what was read.
pub fn keep<C: GenericClient>(client: &mut C, document: &str, pieces: &[Piece]) -> Result<(), postgres::Error> {
    let (places, texts): (Vec<i32>, Vec<&str>) = pieces.iter().map(|p| (p.index, p.text.as_str())).unzip();
    client.execute(
        "UPDATE sepia.run_quotes q SET passage = c.text, passage_page = c.page FROM sepia.document_chunks c
         WHERE q.document_id = $1 AND q.passage IS NULL AND c.document_id = $1 AND c.chunk_index = q.chunk_index
           AND NOT EXISTS (SELECT 1 FROM unnest($2::int[], $3::text[]) AS n (place, said) WHERE n.place = c.chunk_index AND n.said = c.text)",
        &[&document, &places, &texts],
    )?;
    client.execute("DELETE FROM sepia.document_chunks WHERE document_id = $1", &[&document])?;
    // The records it names are looked for again, and what it says is read again.
    client.execute("UPDATE sepia.documents SET named_at = NULL, facts_at = NULL, facts_model = NULL WHERE id = $1", &[&document])?;
    client.execute("DELETE FROM sepia.facts WHERE document_id = $1 AND state = 'found'", &[&document])?;
    for p in pieces {
        client.execute(
            "INSERT INTO sepia.document_chunks (document_id, chunk_index, page, char_start, char_end, text, section) VALUES ($1, $2, $3, $4, $5, $6, $7)",
            &[&document, &p.index, &p.page, &p.start, &p.end, &p.text, &p.section],
        )?;
    }
    name(client, Some(document))?;
    Ok(())
}

/// Says which document each passage is from, where that isn't said yet: in one document, or in all of them.
fn name<C: GenericClient>(client: &mut C, only: Option<&str>) -> Result<u64, postgres::Error> {
    client.execute(
        &format!(
            "UPDATE sepia.document_chunks c SET about = n.about, about_words = {}
             FROM (
                 SELECT c.id, d.filename, concat_ws(' | ', CASE WHEN d.title NOT IN ('', d.filename, f.stem) THEN d.title END, NULLIF(f.stem, ''), NULLIF(o.opening, ''), c.section) AS about
                 FROM sepia.document_chunks c
                 JOIN sepia.documents d ON d.id = c.document_id
                 CROSS JOIN LATERAL (SELECT translate(regexp_replace(d.filename, '\\.[A-Za-z0-9]{{1,5}}$', ''), '_', ' ') AS stem) f
                 CROSS JOIN LATERAL (SELECT left(btrim(regexp_replace(p.text, '\\s+', ' ', 'g')), 240) AS opening FROM sepia.document_chunks p WHERE p.document_id = d.id ORDER BY p.chunk_index LIMIT 1) o
                 WHERE c.about IS NULL AND ($1::text IS NULL OR c.document_id = $1)
             ) n
             WHERE c.id = n.id",
            words("(n.about || ' ' || n.filename)"),
        ),
        &[&only],
    )
}

/// Where each passage of a message starts and ends, in characters. It ends at a paragraph, a line or a sentence where
/// there's one in its last half, and the next starts a little before it, so nothing said across a cut is lost.
fn cut(body: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = body.chars().collect();
    let blank = |from: usize, to: usize| chars[from..to].iter().all(|c| c.is_whitespace());
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let mut end = (start + LONGEST).min(chars.len());
        if end < chars.len() {
            let half = start + LONGEST / 2;
            let last = |ends: &dyn Fn(usize) -> bool| (half..end).rev().find(|i| ends(*i)).map(|i| i + 1);
            end = last(&|i| chars[i] == '\n' && chars[i - 1] == '\n')
                .or_else(|| last(&|i| chars[i] == '\n'))
                .or_else(|| last(&|i| chars[i].is_whitespace() && matches!(chars[i - 1], '.' | '!' | '?')))
                .or_else(|| last(&|i| chars[i].is_whitespace()))
                .unwrap_or(end);
        }
        if !blank(start, end) {
            out.push((start, end));
        }
        if end == chars.len() {
            break;
        }
        // Back to the start of a word.
        let back = end - OVERLAP;
        start = (back..end).find(|i| chars[*i - 1].is_whitespace()).unwrap_or(back);
    }
    // A body of nothing but odd spaces still gets its one passage, so it isn't looked at again on every round.
    if out.is_empty() && !chars.is_empty() {
        out.push((0, chars.len().min(LONGEST)));
    }
    out
}

/// Cuts the messages that have no passages yet, and brings what each passage is about in line with the model.
fn cut_messages(client: &mut Client, compiled: &Compiled, checker: &Checker<'_>) -> Result<(), postgres::Error> {
    let insert = format!(
        "INSERT INTO sepia.message_passages (message_id, part, char_start, char_end, words)
         SELECT m.id, $2, $3, $4, {} FROM (SELECT id, substr(body, $3 + 1, $4 - $3) AS said FROM sepia.email_messages WHERE id = $1) m
         ON CONFLICT (message_id, part) DO NOTHING",
        words("m.said"),
    );
    loop {
        let rows = client.query(
            "SELECT m.id, m.body FROM sepia.email_messages m
             WHERE m.body <> '' AND NOT EXISTS (SELECT 1 FROM sepia.message_passages p WHERE p.message_id = m.id) ORDER BY m.id LIMIT 200",
            &[],
        )?;
        if rows.is_empty() {
            break;
        }
        let mut txn = client.transaction()?;
        for row in &rows {
            let (id, body): (i64, String) = (row.get(0), row.get(1));
            for (part, (start, end)) in cut(&body).into_iter().enumerate() {
                txn.execute(&insert, &[&id, &(part as i32), &(start as i32), &(end as i32)])?;
            }
        }
        txn.commit()?;
    }
    // A subject is only in what's searched where whoever may read the thread may read it too.
    let open: Vec<String> =
        compiled.ontology.object_types.keys().filter(|ty| checker.read_need(ty).covers(&checker.member_need(ty, "subject"))).cloned().collect();
    client.execute(
        &format!(
            "UPDATE sepia.message_passages p SET about = n.about, about_words = {}, embedding = NULL, embedded_with = NULL
             FROM (SELECT p.id, CASE WHEN m.thread_type = ANY($1) THEN NULLIF(btrim(m.subject), '') END AS about
                   FROM sepia.message_passages p JOIN sepia.email_messages m ON m.id = p.message_id) n
             WHERE p.id = n.id AND p.about IS DISTINCT FROM n.about",
            words("n.about"),
        ),
        &[&open],
    )?;
    Ok(())
}

/// Gets everything kept ready to be found by its words. It sends nothing anywhere.
pub fn lay_out(client: &mut Client, compiled: &Compiled, checker: &Checker<'_>) -> Result<(), postgres::Error> {
    name(client, None)?;
    cut_messages(client, compiled, checker)
}

/// The types documents are linked to now.
pub const LINKED_TYPES: &str = "SELECT DISTINCT object_type FROM sepia.document_links";
/// The types messages are filed into now.
pub const THREAD_TYPES: &str = "SELECT DISTINCT thread_type FROM sepia.email_messages";

/// SQL for whether every record a document `d` is linked to may be read now, by someone who may read these `types` and
/// records up to `level`. A link to any other type hides it. The document's own level and compartments are for the
/// caller to check.
pub fn documents_within(types: &[String], level: usize) -> String {
    let arms: Vec<String> = types
        .iter()
        .map(|ty| {
            format!(
                "WHEN {} THEN NOT EXISTS (SELECT 1 FROM {} r WHERE r._level <= {level} AND r._id = COALESCE((SELECT g.into_id FROM sepia.merges g WHERE g.object_type = l.object_type AND g.from_id = l.object_id), l.object_id))",
                text(ty),
                table(ty)
            )
        })
        .collect();
    let hides = if arms.is_empty() { String::new() } else { format!(" AND CASE l.object_type {} ELSE true END", arms.join(" ")) };
    format!("NOT EXISTS (SELECT 1 FROM sepia.document_links l WHERE l.document_id = d.id{hides})")
}

/// SQL for whether the thread a message `m` is filed into may be read now, by someone who may read these `types` and
/// records up to `level`. A thread held for its mailbox's readers is above every level, so nothing in it is found.
pub fn messages_within(types: &[String], level: usize) -> String {
    let arms: Vec<String> =
        types.iter().map(|ty| format!("WHEN {} THEN EXISTS (SELECT 1 FROM {} r WHERE r._id = m.thread_id AND r._level <= {level})", text(ty), table(ty))).collect();
    if arms.is_empty() { "false".to_string() } else { format!("CASE m.thread_type {} ELSE false END", arms.join(" ")) }
}

/// The types a query names, such as `LINKED_TYPES`, that a model may receive: up to `level`, and in these compartments,
/// or in every one where there's no list.
fn types_for<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, sql: &str, level: usize, compartments: Option<&[String]>) -> Result<Vec<String>, postgres::Error> {
    let named: Vec<String> = client.query(sql, &[])?.iter().map(|r| r.get(0)).collect();
    Ok(named
        .into_iter()
        .filter(|ty| compiled.ontology.object_types.contains_key(ty))
        .filter(|ty| {
            let need = checker.read_need(ty);
            need.level <= level && compartments.is_none_or(|held| need.compartments.iter().all(|c| held.contains(c)))
        })
        .collect())
}

/// SQL for whether a document `d` may go to a model now: the document itself, and every record it's filed on, as they
/// are now. The model may receive up to `level`, and these compartments, or every one where there's no list.
pub fn documents_for<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, level: usize, compartments: Option<&[String]>) -> Result<String, postgres::Error> {
    let level = level.min(compiled.ontology.levels.len().saturating_sub(1));
    let linked = types_for(client, compiled, checker, LINKED_TYPES, level, compartments)?;
    let held = compartments
        .map(|held| format!(" AND d.compartments <@ ARRAY[{}]::text[]", held.iter().map(|c| text(c)).collect::<Vec<_>>().join(", ")))
        .unwrap_or_default();
    Ok(format!("d.level <= {level}{held} AND {}", documents_within(&linked, level)))
}

/// The passages that have no vector and that this embedder may receive, as `embed_missing` reads them, for documents
/// and then for messages.
fn waiting(client: &mut Client, compiled: &Compiled, checker: &Checker<'_>, embedder: &Embedder) -> Result<[String; 2], postgres::Error> {
    let top = compiled.ontology.levels.len().saturating_sub(1);
    let level = embedder.highest_level().unwrap_or(top).min(top);
    let threads = types_for(client, compiled, checker, THREAD_TYPES, level, embedder.compartments())?;
    Ok([
        format!(
            "SELECT concat_ws(E'\\n', c.about, c.text), c.id::text, '', '' FROM sepia.document_chunks c JOIN sepia.documents d ON d.id = c.document_id
             WHERE c.embedding IS NULL AND {}",
            documents_for(client, compiled, checker, level, embedder.compartments())?
        ),
        format!(
            "SELECT concat_ws(E'\\n', p.about, substr(m.body, p.char_start + 1, p.char_end - p.char_start)), p.id::text, '', ''
             FROM sepia.message_passages p JOIN sepia.email_messages m ON m.id = p.message_id
             WHERE p.embedding IS NULL AND {}",
            messages_within(&threads, level)
        ),
    ])
}

/// Embeds the passages this embedder may receive that have no vector, up to `most` of each kind.
pub(crate) fn embed(client: &mut Client, compiled: &Compiled, checker: &Checker<'_>, embedder: &Embedder, most: u64) -> Result<u64, Box<dyn Error>> {
    let mut embedded = 0;
    for (kept, select) in ["document_chunks", "message_passages"].iter().zip(waiting(client, compiled, checker, embedder)?) {
        // A vector from another model is useless now.
        client.execute(&format!("UPDATE sepia.{kept} SET embedding = NULL, embedded_with = NULL WHERE embedding IS NOT NULL AND embedded_with IS DISTINCT FROM $1"), &[&embedder.name()])?;
        let update = format!("UPDATE sepia.{kept} SET embedding = $1::text::vector, embedded_with = $2 WHERE id = $3::text::bigint AND $4 = '' AND $5 = ''");
        embedded += embed_missing(client, embedder, &select, &update, most)?;
    }
    Ok(embedded)
}

/// Gets what's been kept since the last sync ready to search, so a new document or message is found within the minute,
/// and when another model was chosen for search, works through what the last one made. With nothing new, no model is
/// loaded and nothing is sent. Returns how many it embedded.
pub fn catch_up(client: &mut Client, compiled: &Compiled, checker: &Checker<'_>) -> Result<u64, Box<dyn Error>> {
    lay_out(client, compiled, checker)?;
    let embedder = Embedder::for_store(client, &compiled.ontology.levels)?;
    let mut any = crate::index::behind(client, &embedder)?;
    for select in waiting(client, compiled, checker, &embedder)? {
        any = any || client.query_one(&format!("SELECT EXISTS ({select})"), &[])?.get::<_, bool>(0);
    }
    if !any {
        return Ok(0);
    }
    fit_columns(client, &embedder)?;
    Ok(embed_entries(client, &embedder, MOST_A_ROUND)? + embed(client, compiled, checker, &embedder, MOST_A_ROUND)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_cut_where_it_pauses_and_nothing_is_lost() {
        assert_eq!(cut("Short enough."), vec![(0, 13)]);
        assert_eq!(cut(""), vec![]);
        assert_eq!(cut("\u{a0}\u{a0}"), vec![(0, 2)]);
        let body = (0..60).map(|i| format!("Zeile {i}: Die Lieferung für Halle {i} kommt später.")).collect::<Vec<_>>().join("\n\n");
        let chars: Vec<char> = body.chars().collect();
        let passages = cut(&body);
        assert!(passages.len() > 2);
        assert_eq!((passages[0].0, passages.last().unwrap().1), (0, chars.len()));
        for pair in passages.windows(2) {
            assert!(pair[1].0 < pair[0].1 && pair[1].0 > pair[0].0, "each starts inside the one before: {pair:?}");
        }
        for (start, end) in &passages {
            assert!(end - start <= LONGEST);
            assert!(*end == chars.len() || chars[end - 1] == '\n', "it ends at a line's end");
        }
        // One long run of letters has nowhere to pause.
        assert!(cut(&"a".repeat(3000)).iter().all(|(s, e)| e - s <= LONGEST));
    }

    #[test]
    fn a_link_to_a_type_that_isnt_named_hides_a_document() {
        assert!(!documents_within(&[], 3).contains("CASE"));
        assert!(documents_within(&["Supplier".to_string()], 1).contains("ELSE true END"));
        assert_eq!(messages_within(&[], 3), "false");
    }
}
