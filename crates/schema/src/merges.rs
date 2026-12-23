//! Folding one record into another, and undoing it. The sync folds records whose source rows turn out to be one, from
//! an exact identity, and a person folds two that Sepia suggested might be one. Both go through [`fold`], so a merge is
//! the same whoever made it: what's owned by Sepia carries over, links move, the old id still finds the record through
//! `sepia.merges`, and the history says it happened, and who did it when a person did.
//!
//! Each fold keeps what undoing it needs in `sepia.folds`: the folded record's row as it was, its source rows and its
//! links. [`split`] gives them back. Sepia's own things, such as signals, work and comments, never move when records
//! merge: they keep the id they were made on and follow `sepia.merges` when read, so once the merge is gone they're on
//! their own record again.
//!
//! A merge never lowers what a record needs to be read: `sepia.merges.level` keeps the folded record's level, and
//! [`crate::apply_levels`] never puts the record it's part of below it. Compartments come from a record's type, and both
//! records are of one type, so the merged record already needs both sets.

use crate::{apply_levels, columns_of, ident, table, text};
use postgres::GenericClient;
use sepia_ontology::model::Ontology;
use std::error::Error;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The score from which two records are suggested as a possible duplicate, and below which a reader isn't shown one.
pub const SUGGEST_AT: f64 = 0.6;

/// A score from the weights of what matched: each says how sure that one match alone makes Sepia, and together they
/// make it surer, never past 1.
pub fn score(weights: impl IntoIterator<Item = f64>) -> f64 {
    1.0 - weights.into_iter().fold(1.0, |left, w| left * (1.0 - w.clamp(0.0, 1.0)))
}

/// Who folds: the sync, which says which sync it is, or a person confirming a possible duplicate.
pub struct Fold<'a> {
    pub sync: Option<i64>,
    pub by: Option<&'a str>,
    pub duplicate: Option<i64>,
}

fn or_null(value: Option<&str>) -> String {
    value.map(text).unwrap_or_else(|| "NULL".to_string())
}

/// Makes the temporary table `merging (from_id, into_id)` that [`fold`] reads, empty.
pub fn start_merging<C: GenericClient>(txn: &mut C) -> Result<()> {
    txn.batch_execute("DROP TABLE IF EXISTS merging; CREATE TEMP TABLE merging (from_id text PRIMARY KEY, into_id text) ON COMMIT DROP;")?;
    Ok(())
}

/// Folds each record in `merging` into the one beside it, and returns how many were folded. Levels aren't worked out
/// here: the caller does, in the same transaction, since a sync does it once for everything it changed.
pub fn fold<C: GenericClient>(txn: &mut C, ont: &Ontology, ty: &str, how: &Fold<'_>) -> Result<i64> {
    let count: i64 = txn.query_one("SELECT count(*) FROM merging", &[])?.get(0);
    if count == 0 {
        return Ok(0);
    }
    let (target, ty_text) = (table(ty), text(ty));
    let sync = how.sync.map(|s| s.to_string()).unwrap_or_else(|| "NULL".to_string());
    let by = or_null(how.by);
    let duplicate = how.duplicate.map(|d| d.to_string()).unwrap_or_else(|| "NULL".to_string());

    // What undoing it needs, before anything moves: the folded record's row, its source rows and its links, each link
    // saying whether the record it goes into already has the same one.
    txn.batch_execute(&format!(
        "DROP TABLE IF EXISTS fold_links;
         CREATE TEMP TABLE fold_links ON COMMIT DROP AS
         SELECT m.from_id AS folded, l.from_type, l.link, l.from_id, l.to_type, l.to_id,
                EXISTS (SELECT 1 FROM sepia.links s WHERE s.from_type = l.from_type AND s.link = l.link AND s.from_id = m.into_id AND s.to_id = l.to_id) AS shared
         FROM sepia.links l JOIN merging m ON l.from_type = {ty_text} AND l.from_id = m.from_id
         UNION ALL
         SELECT m.from_id, l.from_type, l.link, l.from_id, l.to_type, l.to_id,
                EXISTS (SELECT 1 FROM sepia.links s WHERE s.from_type = l.from_type AND s.link = l.link AND s.from_id = l.from_id AND s.to_id = m.into_id)
         FROM sepia.links l JOIN merging m ON l.to_type = {ty_text} AND l.to_id = m.from_id;
         INSERT INTO sepia.folds (object_type, from_id, into_id, sync_id, folded_by, duplicate, from_level, into_level, record, rows, links)
         SELECT {ty_text}, m.from_id, m.into_id, {sync}, {by}, {duplicate}, f._level, COALESCE(i._level, 0), to_jsonb(f),
                COALESCE(r.rows, ARRAY[m.from_id]), COALESCE(k.links, '[]'::jsonb)
         FROM merging m JOIN {target} f ON f._id = m.from_id LEFT JOIN {target} i ON i._id = m.into_id
         LEFT JOIN (SELECT d.object_id, array_agg(d.source_id ORDER BY d.source_id) AS rows FROM sepia.identity d JOIN merging m ON d.object_type = {ty_text} AND d.object_id = m.from_id GROUP BY 1) r
                ON r.object_id = m.from_id
         LEFT JOIN (SELECT folded, jsonb_agg(jsonb_build_object('from_type', from_type, 'link', link, 'from_id', from_id, 'to_type', to_type, 'to_id', to_id, 'shared', shared)) AS links
                    FROM fold_links GROUP BY 1) k ON k.folded = m.from_id;"
    ))?;

    let mut carried: Vec<String> = Vec::new();
    for (name, p) in &ont.object_types[ty].properties {
        for (column, _) in columns_of(name, p) {
            carried.push(format!("{c} = COALESCE(s.{c}, l.{c})", c = ident(&column)));
        }
    }
    carried.push("_first_sync = LEAST(s._first_sync, l._first_sync)".to_string());
    carried.push("_sources = COALESCE(l._sources, '{}'::jsonb) || COALESCE(s._sources, '{}'::jsonb)".to_string());
    carried.push("_offered = COALESCE(s._offered, l._offered)".to_string());
    // One at a time, because several can fold into the same record, and an UPDATE only takes one row for each.
    let carry = format!("UPDATE {target} s SET {} FROM {target} l WHERE l._id = $1 AND s._id = $2", carried.join(", "));
    for row in txn.query("SELECT from_id, into_id FROM merging ORDER BY from_id", &[])? {
        let (from, into): (String, String) = (row.get(0), row.get(1));
        txn.execute(&carry, &[&from, &into])?;
    }
    // A person's merge happens between syncs, so it's on the record at its own time. A sync's is at the sync's.
    let at = if how.sync.is_some() { "NULL" } else { "now()" };
    let merged_at = if how.by.is_some() { "now()" } else { "NULL" };
    txn.batch_execute(&format!(
        "DELETE FROM sepia.links a USING merging m
         WHERE a.from_type = {ty_text} AND a.from_id = m.from_id
           AND EXISTS (SELECT 1 FROM sepia.links b WHERE b.from_type = a.from_type AND b.link = a.link AND b.from_id = m.into_id AND b.to_id = a.to_id);
         UPDATE sepia.links a SET from_id = m.into_id FROM merging m WHERE a.from_type = {ty_text} AND a.from_id = m.from_id;
         DELETE FROM sepia.links a USING merging m
         WHERE a.to_type = {ty_text} AND a.to_id = m.from_id
           AND EXISTS (SELECT 1 FROM sepia.links b WHERE b.from_type = a.from_type AND b.link = a.link AND b.from_id = a.from_id AND b.to_id = m.into_id);
         UPDATE sepia.links a SET to_id = m.into_id FROM merging m WHERE a.to_type = {ty_text} AND a.to_id = m.from_id;
         UPDATE sepia.identity i SET object_id = m.into_id FROM merging m WHERE i.object_type = {ty_text} AND i.object_id = m.from_id;
         UPDATE sepia.merges g SET into_id = m.into_id FROM merging m WHERE g.object_type = {ty_text} AND g.into_id = m.from_id;
         INSERT INTO sepia.merges (object_type, from_id, into_id, sync_id, level, merged_by, merged_at)
             SELECT {ty_text}, m.from_id, m.into_id, COALESCE({sync}, (SELECT COALESCE(max(id), 0) FROM sepia.syncs)), f._level, {by}, {merged_at}
             FROM merging m JOIN {target} f ON f._id = m.from_id
             ON CONFLICT (object_type, from_id) DO UPDATE
                 SET into_id = EXCLUDED.into_id, sync_id = EXCLUDED.sync_id, level = EXCLUDED.level, merged_by = EXCLUDED.merged_by, merged_at = EXCLUDED.merged_at;
         INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source, actor, at)
             SELECT {sync}, {ty_text}, into_id, 'merged_from', NULL, to_jsonb(from_id), 'sepia', {by}, {at} FROM merging;
         DELETE FROM {target} t USING merging m WHERE t._id = m.from_id;"
    ))?;
    Ok(count)
}

/// What undoing a merge did.
pub struct Split {
    /// The record the folded one was part of.
    pub from: String,
    /// Whether its row as it was could be put back. A merge from before folds were kept gives only its id and source
    /// rows back, and the next sync fills its values and links in.
    pub restored: bool,
    /// The links that came back, each as its type, link, record and the record at its other end, so a caller can say
    /// only those its reader may read.
    pub links: Vec<RestoredLink>,
}

/// A link an undone merge gave back.
#[derive(Debug, Clone)]
pub struct RestoredLink {
    pub from_type: String,
    pub link: String,
    pub from_id: String,
    pub to_type: String,
    pub to_id: String,
}

/// Undoes the merge of `folded` into the record it's part of now, as the person `by`: the folded record is back with
/// its own row, source rows and links, the values its rows gave are taken off the other, and the old id is its own
/// again. Both records' levels are worked out again, so each is back at its own clearance. The two are then kept
/// apart: the sync and the suggestions never join them again.
pub fn split<C: GenericClient>(txn: &mut C, ont: &Ontology, ty: &str, folded: &str, by: &str) -> Result<Split> {
    let Some(t) = ont.object_types.get(ty) else { return Err(format!("There's no type `{ty}` in the model.").into()) };
    let (target, ty_text) = (table(ty), text(ty));
    let Some(row) = txn.query_opt("SELECT into_id FROM sepia.merges WHERE object_type = $1 AND from_id = $2 FOR UPDATE", &[&ty, &folded])? else {
        return Err("This record isn't merged into another, so there's nothing to undo.".into());
    };
    let into: String = row.get(0);
    let fold = txn.query_opt(
        "SELECT id, rows, record IS NOT NULL, links FROM sepia.folds WHERE object_type = $1 AND from_id = $2 AND undone_at IS NULL ORDER BY id DESC LIMIT 1",
        &[&ty, &folded],
    )?;
    let (fold_id, rows, restored): (Option<i64>, Vec<String>, bool) = match &fold {
        Some(f) => (Some(f.get(0)), f.get(1), f.get(2)),
        None => (None, vec![folded.to_string()], false),
    };
    let rows: Vec<String> = if rows.is_empty() { vec![folded.to_string()] } else { rows };

    // The folded record's own row, or for a merge from before folds were kept, a row holding only its id, at the level
    // of the record it was part of until its values come back with the next sync.
    if restored {
        txn.execute(
            &format!("INSERT INTO {target} SELECT * FROM jsonb_populate_record(NULL::{target}, (SELECT record FROM sepia.folds WHERE id = $1)) ON CONFLICT (_id) DO NOTHING"),
            &[&fold_id],
        )?;
    } else {
        txn.execute(
            &format!(
                "INSERT INTO {target} (_id, _level, _first_sync, _last_change) SELECT $1, c._level, c._first_sync, c._last_change FROM {target} c WHERE c._id = $2
                 ON CONFLICT (_id) DO NOTHING"
            ),
            &[&folded, &into],
        )?;
    }

    // A value the given-back rows gave is taken off the other record: another of its own rows' value if it holds one,
    // and otherwise nothing, until the next sync reads its rows again.
    for (name, p) in &t.properties {
        let columns = columns_of(name, p);
        let mut set: Vec<String> = Vec::new();
        for (column, kind) in &columns {
            let value = if p.ty == "money" {
                if column.ends_with("__amount") { "(o.value ->> 'amount')::numeric".to_string() } else { "(o.value ->> 'currency')".to_string() }
            } else if *kind == "jsonb" {
                "o.value".to_string()
            } else {
                format!("(o.value #>> '{{}}')::{kind}")
            };
            set.push(format!("{} = (SELECT {value} FROM o)", ident(column)));
        }
        let key = text(name);
        txn.execute(
            &format!(
                "WITH o AS (SELECT e.key, e.value FROM {target} c, jsonb_each(CASE WHEN jsonb_typeof(c._offered -> {key}) = 'object' THEN c._offered -> {key} ELSE '{{}}'::jsonb END) e
                            WHERE c._id = $1 AND NOT e.key = ANY($2) ORDER BY e.key LIMIT 1)
                 UPDATE {target} c SET {set},
                     _sources = CASE WHEN EXISTS (SELECT 1 FROM o) THEN jsonb_set(c._sources, ARRAY[{key}], to_jsonb((SELECT key FROM o))) ELSE c._sources - {key} END
                 WHERE c._id = $1 AND c._sources ->> {key} = ANY($2)",
                set = set.join(", "),
            ),
            &[&into, &rows],
        )?;
    }
    txn.execute(
        &format!(
            "UPDATE {target} c SET _offered = NULLIF((SELECT jsonb_object_agg(e.key, CASE WHEN jsonb_typeof(e.value) = 'object' THEN e.value - $2::text[] ELSE e.value END)
                                                     FROM jsonb_each(c._offered) e), '{{}}'::jsonb)
             WHERE c._id = $1 AND jsonb_typeof(c._offered) = 'object'"
        ),
        &[&into, &rows],
    )?;
    txn.execute("UPDATE sepia.identity SET object_id = $3 WHERE object_type = $1 AND object_id = $2 AND source_id = ANY($4)", &[&ty, &into, &folded, &rows])?;

    // Its links come back, with the record at their other end as it's called now. One the other record had too stays
    // there as well.
    let mut links = Vec::new();
    if let Some(id) = fold_id {
        txn.batch_execute(&format!(
            "DROP TABLE IF EXISTS given_back;
             CREATE TEMP TABLE given_back ON COMMIT DROP AS
             WITH s AS (
                 SELECT x.* FROM sepia.folds f, jsonb_to_recordset(f.links) AS x(from_type text, link text, from_id text, to_type text, to_id text, shared boolean) WHERE f.id = {id}
             )
             SELECT s.from_type, s.link, s.to_type, s.shared,
                    CASE WHEN s.from_type = {ty_text} AND s.from_id = {folded} THEN s.from_id ELSE COALESCE(mf.into_id, s.from_id) END AS from_id,
                    CASE WHEN s.to_type = {ty_text} AND s.to_id = {folded} THEN s.to_id ELSE COALESCE(mt.into_id, s.to_id) END AS to_id,
                    CASE WHEN s.from_type = {ty_text} AND s.from_id = {folded} THEN {into} ELSE COALESCE(mf.into_id, s.from_id) END AS held_from,
                    CASE WHEN s.to_type = {ty_text} AND s.to_id = {folded} THEN {into} ELSE COALESCE(mt.into_id, s.to_id) END AS held_to
             FROM s
             LEFT JOIN sepia.merges mf ON mf.object_type = s.from_type AND mf.from_id = s.from_id AND NOT (s.from_type = {ty_text} AND s.from_id = {folded})
             LEFT JOIN sepia.merges mt ON mt.object_type = s.to_type AND mt.from_id = s.to_id AND NOT (s.to_type = {ty_text} AND s.to_id = {folded});
             DELETE FROM sepia.links l USING given_back g
             WHERE NOT g.shared AND l.from_type = g.from_type AND l.link = g.link AND l.from_id = g.held_from AND l.to_id = g.held_to;",
            folded = text(folded),
            into = text(&into),
        ))?;
        links = txn
            .query(
                "INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) SELECT from_type, link, from_id, to_type, to_id FROM given_back
                 ON CONFLICT DO NOTHING RETURNING from_type, link, from_id, to_type, to_id",
                &[],
            )?
            .iter()
            .map(|r| RestoredLink { from_type: r.get(0), link: r.get(1), from_id: r.get(2), to_type: r.get(3), to_id: r.get(4) })
            .collect();
    }

    // Records merged into this one before it was merged go back with it.
    txn.execute(
        "UPDATE sepia.merges g SET into_id = $3 WHERE g.object_type = $1 AND g.into_id = $2
           AND EXISTS (SELECT 1 FROM sepia.folds f WHERE f.object_type = $1 AND f.from_id = g.from_id AND f.into_id = $3 AND f.undone_at IS NULL)",
        &[&ty, &into, &folded],
    )?;
    txn.execute("DELETE FROM sepia.merges WHERE object_type = $1 AND from_id = $2", &[&ty, &folded])?;
    match fold_id {
        Some(id) => {
            txn.execute("UPDATE sepia.folds SET undone_by = $2, undone_at = now() WHERE id = $1", &[&id, &by])?;
            txn.execute("UPDATE sepia.duplicates SET state = 'undone' WHERE id = (SELECT duplicate FROM sepia.folds WHERE id = $1)", &[&id])?;
        }
        None => {
            txn.execute(
                "INSERT INTO sepia.folds (object_type, from_id, into_id, rows, undone_by, undone_at) VALUES ($1, $2, $3, $4, $5, now())",
                &[&ty, &folded, &into, &rows, &by],
            )?;
        }
    }
    txn.batch_execute(&format!(
        "INSERT INTO sepia.history (object_type, object_id, property, old_value, new_value, source, actor, at) VALUES
             ({ty_text}, {into}, 'merge_undone', NULL, to_jsonb({folded}::text), 'sepia', {by}, now()),
             ({ty_text}, {folded}, 'merge_undone', NULL, to_jsonb({into}::text), 'sepia', {by}, now());",
        into = text(&into),
        folded = text(folded),
        by = text(by),
    ))?;
    apply_levels(txn, ont, None)?;
    Ok(Split { from: into, restored, links })
}

/// The source rows of records kept apart from another after a merge was undone, for one type: the sync doesn't match
/// them on identity again, so the two stay apart, while each keeps the rows it has.
pub fn kept_apart<C: GenericClient>(client: &mut C, ty: &str) -> Result<Vec<String>> {
    let rows = client.query(
        "SELECT DISTINCT i.source_id FROM sepia.folds f
         LEFT JOIN sepia.merges mf ON mf.object_type = f.object_type AND mf.from_id = f.from_id
         LEFT JOIN sepia.merges mi ON mi.object_type = f.object_type AND mi.from_id = f.into_id
         JOIN sepia.identity i ON i.object_type = f.object_type AND i.object_id IN (COALESCE(mf.into_id, f.from_id), COALESCE(mi.into_id, f.into_id))
         WHERE f.object_type = $1 AND f.undone_at IS NOT NULL",
        &[&ty],
    )?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}
