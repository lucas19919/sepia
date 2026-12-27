//! Passages: finds what documents and email say, by their words and by what they mean, for `search`,
//! `search_documents` and Search from anywhere.
//!
//! The guard:
//! - What the reader may read is part of every query, as it is now: a document at its own level and compartments and
//!   that of every record it's linked to, and a message at its thread's. So what's hidden is never ranked, never takes a
//!   place from what isn't, and doesn't count towards how rare a word is.
//! - Each passage found is checked again on its own, by the same check that opens it, before anything of it is given.
//! - A thread held for its mailbox's readers is found by nobody here. They read it in their mailbox.
//! - What a passage says is an outsider's words, so it comes back marked as untrusted text.
//!
//! How it ranks: a passage scores for each of the question's words it has, more for a rare word than a common one, and
//! a little less for a word that's only in what the passage is from, such as its document's title. That list and the
//! nearest passages by meaning are mixed evenly, by place rather than by score. Words alone miss a question asked in
//! another language, and meaning alone misses a number. The first few are then sorted by a model that reads each with the
//! question, where there is one. `tests/retrieval.rs` holds it to that.

use super::*;
use sepia_search::passages::{THREAD_TYPES, messages_within};
use sepia_search::rerank::{self, Reranker};
use std::collections::HashMap;

/// How many passages each way of looking puts forward.
const PUT_FORWARD: usize = 60;
/// The most words of a question that are looked for.
const MOST_WORDS: usize = 32;
/// The shortest question looked for as it stands, inside words too, such as part of a reference number.
const SHORTEST_AS_IT_STANDS: usize = 3;

/// Where passages are kept.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Shelf {
    Documents,
    Messages,
}

impl Shelf {
    /// What a passage's number starts with, so one says which shelf it's from.
    fn mark(self) -> char {
        match self {
            Shelf::Documents => 'd',
            Shelf::Messages => 'm',
        }
    }
}

/// What to look for, and where.
pub(super) struct Looking<'q> {
    pub query: &'q str,
    pub shelves: &'q [Shelf],
    /// Only documents linked to this record.
    pub object: Option<(String, String)>,
    /// Only the document with this id.
    pub document: Option<&'q str>,
    /// Whether to look by meaning too, and for the question as it stands in every text, and to sort what's found. Search
    /// from anywhere doesn't, and looks for it in documents' names instead: it asks as someone types, and typing never
    /// sends anything to a model.
    pub thoroughly: bool,
    pub limit: usize,
}

/// A question's words, each once, without the punctuation around them.
fn words_of(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in query.split_whitespace() {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        if !word.is_empty() && !out.contains(&word) {
            out.push(word);
        }
    }
    out.truncate(MOST_WORDS);
    out
}

impl Engine<'_> {
    /// The types a query names that the reader may read.
    pub(super) fn readable_of(&mut self, call: &Call<'_>, sql: &str) -> Result<Vec<String>, Refusal> {
        let named: Vec<String> = self.rows(sql, &[])?.iter().map(|r| r.get(0)).collect();
        Ok(named.into_iter().filter(|ty| self.can_read_type(call.actor, ty)).collect())
    }

    /// A shelf's passages `p` that the reader may read, as what follows `FROM`, and the SQL for a passage's text.
    fn shelf(&mut self, call: &Call<'_>, shelf: Shelf, looking: &Looking<'_>) -> Result<(String, &'static str), Refusal> {
        let level = call.actor.clearance.level;
        Ok(match shelf {
            Shelf::Documents => {
                let mut of = looking
                    .object
                    .as_ref()
                    .map(|(ty, id)| format!(" AND EXISTS (SELECT 1 FROM sepia.document_links o WHERE o.document_id = d.id AND o.object_type = {} AND o.object_id = {})", text(ty), text(id)))
                    .unwrap_or_default();
                if let Some(document) = looking.document {
                    of.push_str(&format!(" AND d.id = {}", text(document)));
                }
                let from = format!(
                    "sepia.document_chunks p JOIN sepia.documents d ON d.id = p.document_id WHERE {}{of}",
                    self.documents_seen(call)?,
                );
                (from, "p.text")
            }
            Shelf::Messages => {
                let types = self.readable_of(call, THREAD_TYPES)?;
                let from = format!("sepia.message_passages p JOIN sepia.email_messages m ON m.id = p.message_id WHERE {}", messages_within(&types, level));
                (from, "substr(m.body, p.char_start + 1, p.char_end - p.char_start)")
            }
        })
    }

    /// The passages that best answer a question among those the reader may read, best first, and whether meaning could
    /// be looked at.
    pub(super) fn find_passages(&mut self, call: &mut Call<'_>, looking: &Looking<'_>) -> Result<(Vec<Value>, bool), Refusal> {
        let words = words_of(looking.query);
        let mut as_it_stands: Vec<(Shelf, i64)> = Vec::new();
        let mut by_words: Vec<(f64, Shelf, i64)> = Vec::new();
        let mut by_meaning: Vec<(f64, Shelf, i64)> = Vec::new();
        let mut understood = true;
        for shelf in looking.shelves {
            let (from, said) = self.shelf(call, *shelf, looking)?;
            let found = self.rows(
                &format!(
                    "WITH asked AS (
                         SELECT w, plainto_tsquery('simple', w) || plainto_tsquery('english', w) || plainto_tsquery('german', w) AS q,
                                numnode(plainto_tsquery('english', w)) > 0 AND numnode(plainto_tsquery('german', w)) > 0 AS says
                         FROM unnest($1::text[]) w
                     ), looked_for AS (
                         SELECT w, q FROM asked WHERE numnode(q) > 0 AND (says OR NOT EXISTS (SELECT 1 FROM asked WHERE says))
                     ), hits AS (
                         SELECT f.id, t.w, f.held FROM looked_for t CROSS JOIN LATERAL (
                             SELECT p.id, CASE WHEN p.words @@ t.q THEN 1.0::float8 ELSE 0.6 END AS held FROM {from} AND (p.words @@ t.q OR p.about_words @@ t.q)
                         ) f
                     ), rare AS (
                         SELECT w, ln(1 + (SELECT count(DISTINCT id) FROM hits)::float8 / count(*)) AS weight FROM hits GROUP BY w
                     )
                     SELECT h.id, sum(h.held * r.weight) AS score FROM hits h JOIN rare r USING (w) GROUP BY h.id ORDER BY score DESC, h.id LIMIT {PUT_FORWARD}"
                ),
                &[&words],
            )?;
            by_words.extend(found.iter().map(|r| (r.get::<_, f64>(1), *shelf, r.get::<_, i64>(0))));
            let pattern = format!("%{}%", looking.query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            let holds_it = match shelf {
                _ if looking.query.chars().count() < SHORTEST_AS_IT_STANDS => None,
                _ if looking.thoroughly => Some(format!("SELECT p.id FROM {from} AND {said} ILIKE $1 ORDER BY p.id")),
                Shelf::Documents => Some(format!("SELECT min(p.id) FROM {from} AND concat_ws(' ', d.title, d.filename) ILIKE $1 GROUP BY d.id ORDER BY max(d.created_at) DESC")),
                Shelf::Messages => None,
            };
            if let Some(holds_it) = holds_it {
                let found = self.rows(&format!("{holds_it} LIMIT {PUT_FORWARD}"), &[&pattern])?;
                as_it_stands.extend(found.iter().map(|r| (*shelf, r.get::<_, i64>(0))));
            }
            if !looking.thoroughly {
                continue;
            }
            let embedder = self.embedder();
            let made_with = embedder.as_ref().map(Embedder::name).unwrap_or_default();
            let there = self.rows(&format!("SELECT 1 FROM {from} AND p.embedding IS NOT NULL AND p.embedded_with = $1 LIMIT 1"), &[&made_with])?;
            if there.is_empty() {
                continue;
            }
            let Some(vector) = self.query_vector(call, embedder.as_ref(), looking.query) else {
                understood = false;
                continue;
            };
            let furthest = embedder.as_ref().map(Embedder::closest_passage).unwrap_or(embed::CLOSEST * embed::FURTHER);
            // One record's or document's few passages are all compared. The index would look among everyone's, and could stop before
            // it reached them.
            let exactly = if looking.object.is_some() || looking.document.is_some() { " + 0" } else { "" };
            let near = self.rows(
                &format!(
                    "SELECT p.id, p.embedding <=> $1::text::vector AS distance FROM {from} AND p.embedding IS NOT NULL AND p.embedded_with = $2
                     ORDER BY (p.embedding <=> $1::text::vector){exactly} LIMIT {PUT_FORWARD}"
                ),
                &[&vector, &made_with],
            )?;
            by_meaning.extend(near.iter().map(|r| (r.get::<_, f64>(1), *shelf, r.get::<_, i64>(0))).filter(|(distance, ..)| *distance < furthest));
        }
        by_words.sort_by(|a, b| b.0.total_cmp(&a.0));
        by_meaning.sort_by(|a, b| a.0.total_cmp(&b.0));
        let key = |shelf: Shelf, id: i64| format!("{}{id}", shelf.mark());
        let as_it_stands: Vec<String> = as_it_stands.into_iter().map(|(shelf, id)| key(shelf, id)).collect();
        let by_words: Vec<String> = by_words.into_iter().map(|(_, shelf, id)| key(shelf, id)).collect();
        let by_meaning: Vec<String> = by_meaning.into_iter().map(|(_, shelf, id)| key(shelf, id)).collect();
        let mut best = fuse(&[(3.0, as_it_stands.clone()), (1.0, by_words.clone()), (1.0, by_meaning.clone())]);
        if looking.thoroughly {
            self.sort_first(call, looking, &mut best)?;
        }
        let mut out = Vec::new();
        for found in best {
            if out.len() >= looking.limit {
                break;
            }
            let id: i64 = found[1..].parse().expect("a passage's number");
            let passage = if found.starts_with('d') { self.document_passage(call, id)? } else { self.message_passage(call, id)? };
            let Some(mut passage) = passage else { continue };
            let mut matched = Vec::new();
            if as_it_stands.contains(&found) || by_words.contains(&found) {
                matched.push("words");
            }
            if by_meaning.contains(&found) {
                matched.push("meaning");
            }
            passage["matched"] = json!(matched);
            out.push(passage);
        }
        Ok((out, understood))
    }

    /// Sorts the first few of what was found with the reranking model, if there is one. What someone asks and what they may
    /// read go only to a model that may receive all they're cleared for, as a query does to be embedded. If it can't run,
    /// what was found stays as it was, and why goes to the server's log, never what the provider wrote back.
    fn sort_first(&mut self, call: &mut Call<'_>, looking: &Looking<'_>, found: &mut [String]) -> Result<(), Refusal> {
        if found.len() < 2 {
            return Ok(());
        }
        let as_found = |why: String| eprintln!("sepia: what a search found isn't sorted by a model: {why}");
        let (reranker, reads) = match Reranker::for_store(&mut self.client, &self.compiled.ontology.levels) {
            Ok(Some(found)) => found,
            Ok(None) => return Ok(()),
            Err(why) => {
                as_found(why);
                return Ok(());
            }
        };
        if !reranker.may_read(call.actor.clearance.level, &call.actor.clearance.compartments) {
            return Ok(());
        }
        let reads = reads.min(found.len());
        let first = &mut found[..reads];
        // Read again as the reader may, so nothing hidden meanwhile is sent.
        let mut says: HashMap<String, String> = HashMap::new();
        for shelf in looking.shelves {
            let mark = shelf.mark();
            let ids: Vec<i64> = first.iter().filter_map(|f| f.strip_prefix(mark)?.parse().ok()).collect();
            if ids.is_empty() {
                continue;
            }
            let (from, said) = self.shelf(call, *shelf, looking)?;
            let rows = self.rows(&format!("SELECT p.id, concat_ws(E'\\n', p.about, {said}) FROM {from} AND p.id = ANY($1)"), &[&ids])?;
            says.extend(rows.iter().map(|r| (format!("{mark}{}", r.get::<_, i64>(0)), r.get(1))));
        }
        let (there, gone): (Vec<String>, Vec<String>) = first.iter().cloned().partition(|f| says.contains_key(f));
        let texts: Vec<String> = there.iter().map(|f| says[f].clone()).collect();
        let (scores, exchange) = reranker.score(looking.query, &texts);
        if let Some(exchange) = exchange {
            let purpose = Purpose { job: "reranking".to_string(), actor_id: Some(call.actor.id.clone()), session_id: None, level_cap: Some(call.actor.clearance.level as i32) };
            call.model_calls.push((purpose, exchange));
        }
        match scores {
            Ok(scores) => {
                let sorted = rerank::order(&scores).into_iter().map(|i| there[i].clone()).chain(gone);
                for (place, passage) in first.iter_mut().zip(sorted) {
                    *place = passage;
                }
            }
            Err(why) => as_found(why),
        }
        Ok(())
    }

    /// A document's passage with its citation, if the reader may open the document.
    fn document_passage(&mut self, call: &mut Call<'_>, id: i64) -> Result<Option<Value>, Refusal> {
        let rows = self.rows(
            "SELECT d.id, d.filename, d.title, d.source, d.level, d.compartments, p.chunk_index, p.page, p.char_start, p.char_end, p.text, p.section, d.page_count
             FROM sepia.document_chunks p JOIN sepia.documents d ON d.id = p.document_id WHERE p.id = $1",
            &[&id],
        )?;
        let Some(row) = rows.first() else { return Ok(None) };
        let document: String = row.get(0);
        let Some(links) = self.document_visible_links(call, &document, row.get(4), &row.get::<_, Vec<String>>(5))? else { return Ok(None) };
        let index: i32 = row.get(6);
        let part = documents::citation_id(&document, index);
        call.records.push(format!("Document/{document}"));
        let mut passage = json!({
            "part": part,
            "citation": part,
            "document_id": document,
            "document": format!("Document/{document}"),
            "filename": row.get::<_, String>(1),
            "title": row.get::<_, String>(2),
            "source": row.get::<_, String>(3),
            "chunk_index": index,
            "page": row.get::<_, i32>(7),
            "page_count": row.get::<_, i32>(12),
            "char_start": row.get::<_, i32>(8),
            "char_end": row.get::<_, i32>(9),
            "text": untrusted(json!(row.get::<_, String>(10))),
            "links": links,
        });
        if let Some(section) = row.get::<_, Option<String>>(11) {
            passage["section"] = untrusted(json!(section));
        }
        Ok(Some(passage))
    }

    /// A message's passage with the thread it's in, if the reader may open the thread. What Sepia warned of in the
    /// message is said with it, as `thread` says it.
    fn message_passage(&mut self, call: &mut Call<'_>, id: i64) -> Result<Option<Value>, Refusal> {
        let rows = self.rows(
            "SELECT m.thread_type, m.thread_id, m.id, m.direction, COALESCE(m.sent_at, m.read_at)::text, m.warnings, substr(m.body, p.char_start + 1, p.char_end - p.char_start)
             FROM sepia.message_passages p JOIN sepia.email_messages m ON m.id = p.message_id WHERE p.id = $1",
            &[&id],
        )?;
        let Some(row) = rows.first() else { return Ok(None) };
        let (ty, thread): (String, String) = (row.get(0), row.get(1));
        let object = format!("{ty}/{thread}");
        if self.plainly_visible(call, &object).is_err() {
            return Ok(None);
        }
        let title = self.title_of(call, &ty, &thread)?;
        call.records.push(object.clone());
        let mut passage = json!({
            "object": object,
            "title": title,
            "message": row.get::<_, i64>(2),
            "direction": row.get::<_, String>(3),
            "at": row.get::<_, Option<String>>(4),
            "text": untrusted(json!(row.get::<_, String>(6))),
        });
        let warnings: Vec<String> = row.get(5);
        if !warnings.is_empty() {
            passage["warnings"] = json!(warnings);
        }
        Ok(Some(passage))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_gives_each_of_its_words_once() {
        assert_eq!(words_of("Wer haftet, wer „zahlt“?"), ["wer", "haftet", "zahlt"]);
        assert_eq!(words_of("PO-4001 (net 30)"), ["po-4001", "net", "30"]);
        assert!(words_of(" ?! ").is_empty());
        assert_eq!(words_of(&(0..100).map(|i| format!("w{i} ")).collect::<String>()).len(), MOST_WORDS);
    }
}
