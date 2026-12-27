//! What documents say about the records they're on: read once a document's text is kept and the records it names are
//! found, and compared with what those records hold whenever they change. The reading and the comparing themselves are
//! `sepia_engine::facts`, and what a person sees and decides is in the engine's `tools/facts.rs`.
//!
//! - **On this machine first.** Labels and plain sentences need no model, and that's all that happens until someone
//!   sets one for documents in Build's Agents.
//! - **Then the model set for documents,** one document at a time, newest first, and only one of a kind the model names
//!   or one filed on a record. It's asked only if it's cleared for the document and what it's asked about, and told no
//!   record's name or value. Each document is sent once, until its text changes.
//! - **Never a change to a record.** What's found is kept beside it, for a person to decide.
//!
//! What many documents of one kind say that the model has no place for goes to Build's gaps, where whoever looks after
//! the model can have a change drafted from it, or set it aside.
//!
//! Documents Sepia made itself, such as a finalized invoice, aren't read: they say what the record said.

use postgres::{Client, Transaction};
use sepia_engine::facts::{self, Fact, Says, Subject, stands};
use sepia_engine::paper::{Passage, passage_at};
use sepia_gateway::{Endpoint, Purpose};
use sepia_ontology::Compiled;
use sepia_ontology::check::{Checker, Need};
use sepia_schema::{ident, table};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Where how far this has compared is kept, in `sepia.settings`.
const COMPARED: &str = "facts_compared";
/// How many documents are read at a time.
const A_ROUND: i64 = 100;
/// How many documents of a kind have to say something before it's missing from the model, and it's at least half of them.
const MOST_SAY: i64 = 3;
/// The most documents a model is asked about before the rest of the reading gets its turn.
const MOST_ASKED: usize = 5;

/// Reads what's new, and compares it and whatever has changed. It stops between documents once `over`. Returns how many
/// documents it read, and whether a model has more to read.
pub fn look(client: &mut Client, compiled: &Compiled, over: &dyn Fn() -> bool) -> Result<(u64, bool), postgres::Error> {
    let checker = Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    let not_about: Vec<String> = sepia_engine::tools::file_types(compiled).into_iter().map(|(ty, _)| ty).collect();
    let (sync, through): (i64, i64) = {
        let row = client.query_one("SELECT COALESCE((SELECT max(id) FROM sepia.syncs), 0)::bigint, COALESCE((SELECT max(id) FROM sepia.history), 0)::bigint", &[])?;
        (row.get(0), row.get(1))
    };
    let mark = json!({ "version": compiled.version, "sync": sync, "through": through, "day": client.query_one("SELECT current_date::text", &[])?.get::<_, String>(0) });
    let kept: Option<Value> = client.query_opt("SELECT value FROM sepia.settings WHERE key = $1", &[&COMPARED])?.map(|r| r.get(0));
    if kept.as_ref().is_none_or(|k| k["version"] != mark["version"]) {
        // Another model calls its properties something else, so what was read here is read again. A model's reading of a
        // property that's still there stays, since it costs a call.
        client.execute("UPDATE sepia.documents SET facts_at = NULL WHERE facts_at IS NOT NULL", &[])?;
    }
    let mut read = 0;
    while !over() {
        // One whose links or names have changed since is read again, since its words may be about another record now.
        let due: Vec<String> = client
            .query(
                &format!(
                    "SELECT d.id FROM sepia.documents d
                     WHERE d.named_at IS NOT NULL
                       AND (d.facts_at IS NULL
                            OR EXISTS (SELECT 1 FROM sepia.document_mentions m WHERE m.document_id = d.id AND GREATEST(m.found_at, m.decided_at) > d.facts_at)
                            OR EXISTS (SELECT 1 FROM sepia.document_links l WHERE l.document_id = d.id AND l.created_at > d.facts_at))
                     ORDER BY d.created_at DESC, d.id LIMIT {A_ROUND}"
                ),
                &[],
            )?
            .iter()
            .map(|r| r.get(0))
            .collect();
        if due.is_empty() {
            break;
        }
        for document in &due {
            if over() {
                break;
            }
            read_one(client, compiled, &not_about, document)?;
            read += 1;
        }
    }
    if read > 0 {
        missing(client, compiled)?;
    }
    let more = if over() { false } else { ask_model(client, compiled, &checker, &not_about, over)? };
    if kept.as_ref() != Some(&mark) || read > 0 {
        compare(client, compiled)?;
        client.execute("INSERT INTO sepia.settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&COMPARED, &mark])?;
    }
    Ok((read, more))
}

/// The records a document is filed on, or names, under the ids they have now.
fn subjects(txn: &mut Transaction<'_>, compiled: &Compiled, not_about: &[String], document: &str) -> Result<Vec<Subject>, postgres::Error> {
    let rows = txn.query(
        "SELECT s.ty, COALESCE(g.into_id, s.id), bool_or(s.filed) FROM (
             SELECT object_type AS ty, object_id AS id, true AS filed FROM sepia.document_links WHERE document_id = $1
             UNION ALL SELECT object_type, object_id, false FROM sepia.document_mentions WHERE document_id = $1 AND state <> 'rejected') s
         LEFT JOIN sepia.merges g ON g.object_type = s.ty AND g.from_id = s.id
         WHERE s.ty <> ALL($2) GROUP BY 1, 2 ORDER BY 1, 2",
        &[&document, &not_about],
    )?;
    Ok(rows.iter().map(|r| Subject { ty: r.get(0), id: r.get(1), filed: r.get(2) }).filter(|s| compiled.ontology.object_types.contains_key(&s.ty)).collect())
}

fn passages(txn: &mut Transaction<'_>, document: &str) -> Result<Vec<Passage>, postgres::Error> {
    let rows = txn.query("SELECT chunk_index, page, char_start, char_end, text FROM sepia.document_chunks WHERE document_id = $1 ORDER BY chunk_index", &[&document])?;
    Ok(rows
        .iter()
        .map(|r| {
            let (start, said): (i32, String) = (r.get(2), r.get(4));
            // A passage kept without its end is as long as its text.
            let end = (r.get::<_, i32>(3)).max(start + said.chars().count() as i32);
            Passage { index: r.get(0), page: r.get(1), start: start.max(0) as usize, end: end.max(0) as usize, text: said }
        })
        .collect())
}

/// Reads one document on this machine, and keeps what it says in place of what it said before. What it still says stays as
/// it was, so a decision somebody has open is still there after the document is read again.
fn read_one(client: &mut Client, compiled: &Compiled, not_about: &[String], document: &str) -> Result<(), postgres::Error> {
    let mut txn = client.transaction()?;
    let ours: bool = txn.query_one("SELECT EXISTS (SELECT 1 FROM sepia.frozen_records WHERE document_id = $1)", &[&document])?.get(0);
    let on = if ours { Vec::new() } else { subjects(&mut txn, compiled, not_about, document)? };
    let pieces = if on.is_empty() { Vec::new() } else { passages(&mut txn, document)? };
    // What a model read about a record it isn't on any more goes too.
    let (types, ids): (Vec<&str>, Vec<&str>) = on.iter().map(|s| (s.ty.as_str(), s.id.as_str())).unzip();
    txn.execute("DELETE FROM sepia.facts WHERE document_id = $1 AND state = 'found' AND (object_type, object_id) NOT IN (SELECT * FROM unnest($2::text[], $3::text[]))", &[&document, &types, &ids])?;
    let says = if pieces.is_empty() { Says::default() } else { facts::read(&compiled.ontology, &on, &pieces) };
    let still = keep(&mut txn, document, &pieces, &says, None)?;
    txn.execute("DELETE FROM sepia.facts WHERE document_id = $1 AND state = 'found' AND read_by = 'sepia' AND id <> ALL($2)", &[&document, &still])?;
    txn.execute("UPDATE sepia.documents SET facts_at = now() WHERE id = $1", &[&document])?;
    txn.commit()
}

/// Keeps what a document says, and gives the rows it's in. What a person decided about the same value stays decided.
fn keep(txn: &mut Transaction<'_>, document: &str, pieces: &[Passage], says: &Says, model: Option<&str>) -> Result<Vec<i64>, postgres::Error> {
    let by = model.unwrap_or("sepia");
    let mut kept: Vec<i64> = Vec::new();
    for f in &says.facts {
        let at = passage_at(pieces, f.at);
        let (chunk, start, end) = at.map_or((None, None, None), |(c, s, e)| (Some(c), Some(s as i32), Some(e as i32)));
        let (label, said, sure) = (clean(&f.label), clean(&f.said), f.sure.map(|s| s as f32));
        // The same value as before is the same row, though it may stand somewhere else in the text now.
        let again = txn.query_opt(
            "UPDATE sepia.facts SET said = $8, chunk_index = $9, quote_start = $10, quote_end = $11, page = $12, confidence = $13, valid_from = $14::text::date, valid_to = $15::text::date, said_on = $16::text::date
             WHERE id = (SELECT id FROM sepia.facts WHERE document_id = $1 AND object_type = $2 AND object_id = $3 AND property IS NOT DISTINCT FROM $4 AND label = $5 AND value = $6 AND state = 'found' AND read_by = $7 AND id <> ALL($17) ORDER BY id LIMIT 1)
             RETURNING id",
            &[&document, &f.ty, &f.id, &f.property, &label, &f.value, &by, &said, &chunk, &start, &end, &f.at.page, &sure, &says.from, &says.to, &says.on, &kept],
        )?;
        let row = match again {
            Some(row) => Some(row),
            None => txn.query_opt(
                "INSERT INTO sepia.facts (document_id, object_type, object_id, property, label, value, said, chunk_index, quote_start, quote_end, page, read_by, confidence, valid_from, valid_to, said_on)
                 SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14::text::date, $15::text::date, $16::text::date
                 WHERE NOT EXISTS (SELECT 1 FROM sepia.facts f WHERE f.document_id = $1 AND f.object_type = $2 AND f.object_id = $3 AND f.property = $4 AND (f.state = 'rejected' OR (f.state <> 'found' AND f.value = $6)))
                 RETURNING id",
                &[&document, &f.ty, &f.id, &f.property, &label, &f.value, &said, &chunk, &start, &end, &f.at.page, &by, &sure, &says.from, &says.to, &says.on],
            )?,
        };
        kept.extend(row.map(|r| r.get::<_, i64>(0)));
    }
    Ok(kept)
}

/// Postgres can't keep a NUL in its text.
fn clean(said: &str) -> String {
    said.replace('\0', "")
}

/// Whether the model may be sent something that needs this. One trained on the firm's own data could repeat it, so it
/// reads only what's at least as secret.
fn cleared(endpoint: &Endpoint, need: &Need) -> bool {
    let holds = Need { level: endpoint.highest_level, compartments: endpoint.compartments.iter().cloned().collect() };
    holds.covers(need) && endpoint.trained_level.is_none_or(|l| l <= need.level) && endpoint.trained_compartments.iter().all(|c| need.compartments.contains(c))
}

/// Has the model set for documents read a few that it hasn't, and says whether there are more.
fn ask_model(client: &mut Client, compiled: &Compiled, checker: &Checker<'_>, not_about: &[String], over: &dyn Fn() -> bool) -> Result<bool, postgres::Error> {
    let Ok(Some(endpoint)) = sepia_gateway::for_job(client, &compiled.ontology.levels, "documents") else { return Ok(false) };
    let kinds: Vec<&str> = compiled.ontology.documents.keys().map(String::as_str).collect();
    let rows = client.query(
        &format!(
            "SELECT d.id, d.level, d.compartments FROM sepia.documents d
             WHERE d.facts_model IS NULL AND d.facts_at IS NOT NULL AND d.level <= $1 AND d.compartments <@ $2 AND d.id NOT LIKE 'dropped:%'
               AND (d.kind = ANY($3) OR EXISTS (SELECT 1 FROM sepia.document_links l WHERE l.document_id = d.id AND l.object_type <> ALL($4)))
               AND NOT EXISTS (SELECT 1 FROM sepia.frozen_records f WHERE f.document_id = d.id)
               AND EXISTS (SELECT 1 FROM sepia.document_chunks c WHERE c.document_id = d.id)
             ORDER BY d.created_at DESC, d.id LIMIT {}",
            MOST_ASKED + 1
        ),
        &[&(endpoint.highest_level as i32), &endpoint.compartments, &kinds, &not_about],
    )?;
    for row in rows.iter().take(MOST_ASKED) {
        if over() {
            return Ok(false);
        }
        let (document, level, compartments): (String, i32, Vec<String>) = (row.get(0), row.get(1), row.get(2));
        let need = Need { level: level.max(0) as usize, compartments: compartments.into_iter().collect() };
        let mut txn = client.transaction()?;
        let on = subjects(&mut txn, compiled, not_about, &document)?;
        let pieces = passages(&mut txn, &document)?;
        let known = known(&mut txn, &document)?;
        txn.commit()?;
        let may = |ty: &str, name: &str| {
            let mut all = need.clone();
            all.join(&checker.read_need(ty));
            all.join(&checker.member_need(ty, name));
            cleared(&endpoint, &all)
        };
        let mut says = None;
        if let Some(messages) = facts::ask(&compiled.ontology, &on, &pieces, &known, &may) {
            let purpose = Purpose { job: "documents".to_string(), actor_id: None, session_id: None, level_cap: Some(need.level as i32) };
            match sepia_engine::llm::chat(client, &purpose, &endpoint, &messages, &[]) {
                Ok(reply) => says = reply.content.as_deref().and_then(|r| facts::answered(&compiled.ontology, &on, &pieces, &known, &may, r)),
                // The model isn't answering, or there's nothing left to spend. It's asked again in the next round.
                Err(_) => return Ok(false),
            }
        }
        let mut txn = client.transaction()?;
        // Its text may have changed while the model read it, and then it's read again.
        let still = passages(&mut txn, &document)?.iter().map(|p| &p.text).eq(pieces.iter().map(|p| &p.text));
        if still {
            if let Some(says) = &says {
                keep(&mut txn, &document, &pieces, says, Some(&endpoint.model))?;
            }
            txn.execute("UPDATE sepia.documents SET facts_model = $2 WHERE id = $1", &[&document, &endpoint.model])?;
        }
        txn.commit()?;
        compare(client, compiled)?;
    }
    Ok(rows.len() > MOST_ASKED)
}

/// Tells whoever looks after the model what at least half of the documents of a kind say that it has no place for, such
/// as the notice period in a firm's contracts. It's a gap like one an agent reports, at the clearance of the documents.
fn missing(client: &mut Client, compiled: &Compiled) -> Result<(), postgres::Error> {
    let rows = client.query(
        "SELECT f.object_type, d.kind, f.label, f.said, f.document_id, d.level, d.compartments, (SELECT count(*) FROM sepia.documents k WHERE k.kind = d.kind)
         FROM sepia.facts f JOIN sepia.documents d ON d.id = f.document_id WHERE f.property IS NULL AND f.state = 'found' AND d.kind IS NOT NULL ORDER BY f.id",
        &[],
    )?;
    struct Said {
        documents: BTreeSet<String>,
        of: i64,
        such_as: String,
        level: i32,
        compartments: BTreeSet<String>,
    }
    let mut said: BTreeMap<(String, String, String), Said> = BTreeMap::new();
    for r in &rows {
        let (ty, kind, name): (String, String, String) = (r.get(0), r.get(1), sepia_engine::drop::snake(r.get(2)));
        let named = name.len() <= 64 && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !named || !compiled.ontology.object_types.contains_key(&ty) {
            continue;
        }
        let one = said.entry((ty, kind, name)).or_insert_with(|| Said { documents: BTreeSet::new(), of: r.get(7), such_as: r.get(3), level: 0, compartments: BTreeSet::new() });
        one.documents.insert(r.get(4));
        one.level = one.level.max(r.get(5));
        one.compartments.extend(r.get::<_, Vec<String>>(6));
    }
    for ((ty, kind, name), one) in said {
        let n = one.documents.len() as i64;
        if n < MOST_SAY || n * 2 < one.of {
            continue;
        }
        let key = format!("value:{ty}:{name}");
        let what = format!("{n} of {} documents of the kind {} say it, such as: {}", one.of, kind.replace('_', " "), one.such_as);
        let compartments: Vec<String> = one.compartments.into_iter().collect();
        // One that's set aside, or being changed already, is settled.
        client.execute(
            "INSERT INTO sepia.gaps (key, kind, object_type, name, what, why, reported_by, reporter_kind, level, compartments, times)
             SELECT $1, 'value', $2, $3, $4, 'What a document says can then be compared with the record, and used.', 'documents', 'documents', $5, $6, $7
             WHERE NOT EXISTS (SELECT 1 FROM sepia.gaps WHERE key = $1 AND reported_by = 'documents')",
            &[&key, &ty, &name, &what, &one.level, &compartments, &(n as i32)],
        )?;
        client.execute(
            "UPDATE sepia.gaps SET what = $2, times = $3, level = $4, compartments = $5, last_reported_at = now()
             WHERE key = $1 AND reported_by = 'documents' AND change IS NULL AND set_aside_at IS NULL AND times <> $3",
            &[&key, &what, &(n as i32), &one.level, &compartments],
        )?;
    }
    Ok(())
}

/// What's kept of a document already, so a model is asked only for the rest.
fn known(txn: &mut Transaction<'_>, document: &str) -> Result<Says, postgres::Error> {
    let rows = txn.query("SELECT object_type, object_id, property, label, value FROM sepia.facts WHERE document_id = $1 AND property IS NOT NULL", &[&document])?;
    let at = sepia_engine::paper::At { page: 1, start: 0, end: 0 };
    let facts = rows.iter().map(|r| Fact { ty: r.get(0), id: r.get(1), property: r.get(2), label: r.get(3), value: r.get(4), said: String::new(), at, sure: None }).collect();
    Ok(Says { facts, ..Says::default() })
}

/// Compares what documents say with what the records hold now. What someone used in a run that then didn't go ahead is to
/// decide again. Of several that say the same thing of a record, the latest one that holds today is compared, and the
/// others are past.
pub fn compare(client: &mut Client, compiled: &Compiled) -> Result<(), postgres::Error> {
    let mut txn = client.transaction()?;
    txn.execute(
        "UPDATE sepia.facts f SET state = 'found', decided_by = NULL, decided_at = NULL, run_id = NULL FROM sepia.runs r
         WHERE f.state = 'accepted' AND r.id = f.run_id AND r.state IN ('declined', 'withdrawn', 'rejected', 'not_done')",
        &[],
    )?;
    let rows = txn.query(
        "SELECT id, object_type, now_id, property, value, state, over, ahead, row_number() OVER (PARTITION BY object_type, now_id, property ORDER BY (over OR ahead), day DESC, id DESC) = 1, stands FROM (
             SELECT f.id, f.object_type, COALESCE(g.into_id, f.object_id) AS now_id, f.property, f.value, f.state, f.stands,
                    COALESCE(f.valid_to < current_date, false) AS over, COALESCE(f.valid_from > current_date, false) AS ahead, COALESCE(f.valid_from, f.said_on, d.created_at::date) AS day
             FROM sepia.facts f JOIN sepia.documents d ON d.id = f.document_id LEFT JOIN sepia.merges g ON g.object_type = f.object_type AND g.from_id = f.object_id
             WHERE f.property IS NOT NULL AND f.state <> 'rejected') s",
        &[],
    )?;
    let mut to: BTreeMap<&'static str, Vec<i64>> = BTreeMap::new();
    let mut gone: Vec<i64> = Vec::new();
    // By type and property: the facts to compare with what each record holds.
    let mut live: BTreeMap<(String, String), Vec<(i64, String, Value, String)>> = BTreeMap::new();
    for r in &rows {
        let (id, ty, record, property, value, state): (i64, String, String, String, Value, String) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
        let (over, ahead, latest, stood): (bool, bool, bool, String) = (r.get(6), r.get(7), r.get(8), r.get(9));
        if !compiled.ontology.object_types.get(&ty).is_some_and(|t| facts::is_read(t, &property)) {
            if state == "found" {
                gone.push(id);
            }
            continue;
        }
        let how = if over || (!latest && !ahead) { Some("past") } else if ahead { Some("later") } else { None };
        match how {
            Some(how) if stood != how => to.entry(how).or_default().push(id),
            Some(_) => {}
            None => live.entry((ty, property)).or_default().push((id, record, value, stood)),
        }
    }
    for ((ty, property), list) in live {
        let p = &compiled.ontology.object_types[&ty].properties[&property];
        let ids: Vec<&str> = list.iter().map(|(_, record, _, _)| record.as_str()).collect::<BTreeSet<_>>().into_iter().collect();
        let column = if p.ty == "money" {
            format!("jsonb_build_object('amount', {}, 'currency', {})", ident(&format!("{property}__amount")), ident(&format!("{property}__currency")))
        } else {
            format!("to_jsonb({})", ident(&property))
        };
        let held: BTreeMap<String, Value> = txn
            .query(&format!("SELECT _id, COALESCE({column}, 'null'::jsonb) FROM {} WHERE _id = ANY($1)", table(&ty)), &[&ids])?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect();
        for (id, record, value, stood) in list {
            // One whose record is gone is compared with nothing.
            let how = held.get(&record).map_or("unsure", |now| stands(p, &value, now));
            if how != stood {
                to.entry(how).or_default().push(id);
            }
        }
    }
    for (how, ids) in to {
        txn.execute("UPDATE sepia.facts SET stands = $1 WHERE id = ANY($2)", &[&how, &ids])?;
    }
    if !gone.is_empty() {
        txn.execute("DELETE FROM sepia.facts WHERE id = ANY($1)", &[&gone])?;
    }
    txn.commit()
}
