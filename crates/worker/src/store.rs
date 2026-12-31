//! Loads checked rows into Postgres in one transaction: objects, links, history, quarantine and each
//! record's security level. A failed load changes nothing.

use crate::identity::Known;
use crate::transform::{Bound, Stage, Staged, stage_table};
use duckdb::Connection as DuckDb;
use duckdb::arrow::array::{Array, RecordBatch, StringArray};
use duckdb::arrow::util::display::{ArrayFormatter, FormatOptions};
use postgres::{Client, Transaction};
use sepia_ontology::Compiled;
use sepia_ontology::model::Ontology;
use sepia_schema::{Levels, apply_levels, apply_levels_since, columns_of, ensure_schema, ident, merges, table, text};
use serde_json::{Map, Value, json};
use std::error::Error;
use std::fmt::Write as _;
use std::io::Write;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// A condition that's true when `name`, a record's source as its ID starts, is one of `skipped`, which is a SQL text
/// array. A record joined from several sources starts with their names joined by `+`, as `crm+billing`, and needs all
/// of them, so it isn't read when any one is skipped.
fn among_unread(name: &str, skipped: &str) -> String {
    format!("({name} = ANY({skipped}) OR string_to_array({name}, '+') && {skipped})")
}

/// How much of a COPY is put together before it's sent.
const COPY_BYTES: usize = 1 << 20;

/// Adds a cell to a line of COPY's CSV, in quotes, with each quote in it doubled.
fn push_quoted(buffer: &mut String, value: &str) {
    buffer.push('"');
    for (i, part) in value.split('"').enumerate() {
        if i > 0 {
            buffer.push_str("\"\"");
        }
        buffer.push_str(part);
    }
    buffer.push('"');
}

/// Writes Arrow batches as COPY's CSV text. A null is an unquoted `\N`, so it can't be mistaken for text.
fn copy_batches(db: &DuckDb, select: &str, txn: &mut Transaction<'_>, target: &str) -> Result<()> {
    let mut statement = db.prepare(select)?;
    let mut writer = txn.copy_in(&format!("COPY {target} FROM STDIN (FORMAT csv, NULL '\\N')"))?;
    let options = FormatOptions::default();
    let (mut buffer, mut cell) = (String::with_capacity(COPY_BYTES + 4096), String::new());
    for batch in statement.query_arrow([])? {
        let batch: RecordBatch = batch;
        // Nearly every column is text already, and is copied as it is.
        let texts: Vec<Option<&StringArray>> = batch.columns().iter().map(|c| c.as_any().downcast_ref()).collect();
        let formatters: Vec<ArrayFormatter> =
            batch.columns().iter().map(|c| ArrayFormatter::try_new(c.as_ref(), &options)).collect::<std::result::Result<_, _>>()?;
        for row in 0..batch.num_rows() {
            for (i, column) in batch.columns().iter().enumerate() {
                if i > 0 {
                    buffer.push(',');
                }
                if column.is_null(row) {
                    buffer.push_str("\\N");
                } else if let Some(text) = texts[i] {
                    push_quoted(&mut buffer, text.value(row));
                } else {
                    cell.clear();
                    write!(cell, "{}", formatters[i].value(row))?;
                    push_quoted(&mut buffer, &cell);
                }
            }
            buffer.push('\n');
            if buffer.len() >= COPY_BYTES {
                writer.write_all(buffer.as_bytes())?;
                buffer.clear();
            }
        }
    }
    writer.write_all(buffer.as_bytes())?;
    writer.finish()?;
    Ok(())
}

/// The expression for one property's value, for comparing and for history.
fn value_json(prefix: &str, name: &str, p: &Bound) -> String {
    if p.ty == "money" {
        format!(
            "CASE WHEN {prefix}.{a} IS NULL THEN NULL ELSE jsonb_build_object('amount', {prefix}.{a}, 'currency', {prefix}.{c}) END",
            a = ident(&format!("{name}__amount")),
            c = ident(&format!("{name}__currency")),
        )
    } else {
        format!("to_jsonb({prefix}.{})", ident(name))
    }
}

fn bound_columns(properties: &[Bound]) -> Vec<String> {
    properties
        .iter()
        .flat_map(|p| {
            if p.ty == "money" { vec![format!("{}__amount", p.name), format!("{}__currency", p.name)] } else { vec![p.name.clone()] }
        })
        .collect()
}

#[derive(Default)]
struct TypeStats {
    seen: i64,
    created: i64,
    changed: i64,
    unchanged: i64,
    quarantined: i64,
    missing: i64,
    merged: i64,
}

/// What the store knows about the types that merge, so a record keeps its ID from one sync to the next. A
/// record from before a type began merging counts as its own source record.
/// The values of a type Sepia owns are all held, since no source gives any of them.
pub fn load_known(client: &mut Client, ont: &Ontology, merging: &[String], held: &[(String, String)], owned: &[String], skipped: &[String]) -> Result<Known> {
    let mut known = Known::default();
    // The values links are matched on, of records that came from a source this sync doesn't read.
    let identity: bool = client.query_one("SELECT to_regclass('sepia.identity') IS NOT NULL", &[])?.get(0);
    for (ty, property) in held {
        let there: Option<String> = client.query_one("SELECT to_regclass($1)::text", &[&table(ty)])?.get(0);
        let Some(p) = ont.object_types.get(ty).and_then(|t| t.properties.get(property)) else { continue };
        if there.is_none() || p.ty == "money" {
            continue;
        }
        let column = ident(property);
        let through_identity = if identity {
            format!("OR EXISTS (SELECT 1 FROM sepia.identity i WHERE i.object_type = $2 AND i.object_id = o._id AND {})", among_unread("i.source", "$1::text[]"))
        } else {
            String::new()
        };
        let every = if owned.contains(ty) { "OR true" } else { "" };
        let rows = client.query(
            &format!(
                "SELECT o._id, CAST(o.{column} AS text) FROM {t} o
                 WHERE o.{column} IS NOT NULL AND NOT o._source_missing
                   AND ({from_unread} {through_identity} {every})",
                from_unread = among_unread("split_part(o._id, ':', 1)", "$1::text[]"),
                t = table(ty),
            ),
            &[&skipped, ty],
        )?;
        known.held.insert((ty.clone(), property.clone()), rows.iter().map(|r| (r.get(0), r.get(1))).collect());
    }
    let exists: Option<String> = client.query_one("SELECT to_regclass('sepia.identity')::text", &[])?.get(0);
    let folds: bool = client.query_one("SELECT to_regclass('sepia.folds') IS NOT NULL", &[])?.get(0);
    for ty in merging {
        let there: Option<String> = client.query_one("SELECT to_regclass($1)::text", &[&table(ty)])?.get(0);
        if there.is_none() || !ont.object_types.contains_key(ty) {
            continue;
        }
        let sql = if exists.is_some() {
            format!(
                "SELECT i.source_id, i.object_id, o._first_sync FROM sepia.identity i JOIN {t} o ON o._id = i.object_id WHERE i.object_type = $1
                 UNION ALL
                 SELECT o._id, o._id, o._first_sync FROM {t} o
                 WHERE NOT EXISTS (SELECT 1 FROM sepia.identity i WHERE i.object_type = $1 AND i.source_id = o._id)",
                t = table(ty),
            )
        } else {
            format!("SELECT o._id, o._id, o._first_sync FROM {} o WHERE $1::text IS NOT NULL", table(ty))
        };
        let rows = client.query(&sql, &[ty])?;
        known.rows.insert(ty.clone(), rows.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect());
        // Records kept apart after a merge was undone aren't matched on identity again.
        if folds {
            known.apart.insert(ty.clone(), merges::kept_apart(client, ty)?);
        }
    }
    Ok(known)
}

/// Folds records that are now one into the oldest of them, the same way a person's merge does
/// (`sepia_schema::merges::fold`): what's owned by Sepia carries over, links move, the old ID still finds it through
/// `sepia.merges`, and what undoing it needs is kept in `sepia.folds`.
fn apply_merges(txn: &mut Transaction<'_>, db: &DuckDb, ont: &Ontology, stage: &Stage, sync: i64) -> Result<i64> {
    let ty = &stage.ty;
    merges::start_merging(txn)?;
    copy_batches(db, &format!("SELECT from_id, into_id FROM {}", stage_table("merges", ty)), txn, "merging")?;
    merges::fold(txn, ont, ty, &merges::Fold { sync: Some(sync), by: None, duplicate: None })
}

fn load_type(txn: &mut Transaction<'_>, db: &DuckDb, ont: &Ontology, stage: &Stage, sync: i64, skipped: &[String]) -> Result<TypeStats> {
    let ty = &stage.ty;
    let target = table(ty);
    let columns = bound_columns(&stage.properties);

    // Load this sync's records into a temporary table, then compare them with what's there.
    let mut defs = vec!["_id text".to_string(), "_source text".to_string(), "_sources jsonb".to_string(), "_offered jsonb".to_string()];
    let t = &ont.object_types[ty];
    for p in &stage.properties {
        for (column, kind) in columns_of(&p.name, &t.properties[&p.name]) {
            defs.push(format!("{} {kind}", ident(&column)));
        }
        if stage.merging {
            defs.push(format!("{} boolean", ident(&format!("k__{}", p.name))));
        }
    }
    txn.batch_execute(&format!("DROP TABLE IF EXISTS incoming; CREATE TEMP TABLE incoming ({}) ON COMMIT DROP;", defs.join(", ")))?;
    let mut select = vec!["_id".to_string(), "_source".to_string(), "_sources".to_string(), "_offered".to_string()];
    for p in &stage.properties {
        let value = ident(&format!("v__{}", p.name));
        select.push(format!("CAST({value} AS VARCHAR)"));
        if p.ty == "money" {
            select.push(format!("CASE WHEN {value} IS NULL THEN NULL ELSE {} END", ident(&format!("c__{}", p.name))));
        }
        if stage.merging {
            select.push(ident(&format!("k__{}", p.name)));
        }
    }
    copy_batches(db, &format!("SELECT {} FROM {}", select.join(", "), stage_table("merged", ty)), txn, "incoming")?;
    txn.batch_execute("ANALYZE incoming;")?;

    if stage.merging {
        // A property whose source has gone keeps its value, and the record it came from.
        for p in &stage.properties {
            let keep = ident(&format!("k__{}", p.name));
            let copied = columns_of(&p.name, &t.properties[&p.name]).iter().map(|(c, _)| format!("{c} = t.{c}", c = ident(c))).collect::<Vec<_>>().join(", ");
            txn.batch_execute(&format!(
                "UPDATE incoming i SET {copied}, _sources = i._sources || jsonb_build_object({name}, t._sources -> {name})
                 FROM {target} t WHERE t._id = i._id AND i.{keep};",
                name = text(&p.name),
            ))?;
        }
        txn.batch_execute("UPDATE incoming SET _sources = jsonb_strip_nulls(_sources), _offered = NULLIF(jsonb_strip_nulls(_offered), '{}'::jsonb);")?;
    } else if !stage.traced.is_empty() {
        txn.batch_execute("UPDATE incoming SET _sources = jsonb_strip_nulls(_sources);")?;
    }

    // The records that are new or differ, worked out once: everything below is about these alone, so a sync that finds
    // nothing new compares each type once and writes nothing.
    let differs = columns
        .iter()
        .map(|c| ident(c))
        .chain(["_source", "_sources", "_offered"].map(str::to_string))
        .map(|c| format!("t.{c} IS DISTINCT FROM i.{c}"))
        .chain(["t._source_missing".to_string(), "t._quarantined".to_string()])
        .collect::<Vec<_>>()
        .join(" OR ");
    txn.batch_execute(&format!(
        "DROP TABLE IF EXISTS differing;
         CREATE TEMP TABLE differing ON COMMIT DROP AS
           SELECT i.*, t._id IS NULL AS is_new FROM incoming i LEFT JOIN {target} t ON t._id = i._id WHERE t._id IS NULL OR {differs} ORDER BY i._id;
         ANALYZE differing;"
    ))?;
    let row = txn.query_one("SELECT (SELECT count(*) FROM incoming), count(*) FILTER (WHERE is_new), count(*) FILTER (WHERE NOT is_new) FROM differing", &[])?;
    let mut stats = TypeStats { seen: row.get(0), created: row.get(1), changed: row.get(2), ..TypeStats::default() };

    if stats.created + stats.changed > 0 {
        // History records every property that differs, including a record's first values, and which source gave it.
        let values = stage
            .properties
            .iter()
            .map(|p| {
                let source = if stage.merging {
                    format!("split_part(i._sources ->> {}, ':', 1)", text(&p.name))
                } else if stage.traced.contains(&p.name) {
                    // A row joined from several sources names the source of each value.
                    format!("COALESCE(NULLIF(split_part(i._sources ->> {}, ':', 1), ''), i._source)", text(&p.name))
                } else {
                    "i._source".to_string()
                };
                format!("({}, {}, {}, {source})", text(&p.name), value_json("t", &p.name, p), value_json("i", &p.name, p))
            })
            // A row that had gone and has come back is a change too.
            .chain(["('source_missing', CASE WHEN t._source_missing THEN 'true'::jsonb END, CASE WHEN t._source_missing THEN 'false'::jsonb END, i._source)".to_string()])
            .collect::<Vec<_>>()
            .join(", ");
        txn.batch_execute(&format!(
            "INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source)
             SELECT {sync}, {ty_text}, i._id, v.property, v.old_value, v.new_value, v.source
             FROM differing i LEFT JOIN {target} t ON t._id = i._id
             CROSS JOIN LATERAL (VALUES {values}) AS v (property, old_value, new_value, source)
             WHERE v.new_value IS DISTINCT FROM v.old_value;",
            ty_text = text(ty),
        ))?;

        let column_list = columns.iter().map(|c| format!(", {}", ident(c))).collect::<String>();
        let updates = columns.iter().map(|c| format!("{c} = EXCLUDED.{c}, ", c = ident(c))).collect::<String>();
        txn.batch_execute(&format!(
            "INSERT INTO {target} (_id, _source, _sources, _offered, _first_sync, _last_change{column_list})
             SELECT _id, _source, _sources, _offered, {sync}, {sync}{column_list} FROM differing
             ON CONFLICT (_id) DO UPDATE SET {updates}_source = EXCLUDED._source, _sources = EXCLUDED._sources, _offered = EXCLUDED._offered, _last_change = {sync}, _source_missing = false, _quarantined = false;"
        ))?;
    }
    stats.unchanged = stats.seen - stats.created - stats.changed;

    if stage.merging {
        record_identity(txn, db, stage, sync, &mut stats)?;
    }
    load_quarantine(txn, db, stage, sync, &mut stats, skipped)?;
    // A record that came from a source this sync doesn't read hasn't gone anywhere.
    let read = if skipped.is_empty() {
        String::new()
    } else {
        let list = format!("ARRAY[{}]", skipped.iter().map(|s| text(s)).collect::<Vec<_>>().join(", "));
        format!(
            "
                   AND NOT ({}
                     OR EXISTS (SELECT 1 FROM sepia.identity i WHERE i.object_type = {} AND i.object_id = t._id AND {}))",
            among_unread("split_part(t._id, ':', 1)", &list),
            text(ty),
            among_unread("i.source", &list),
        )
    };
    // A record whose rows have all gone stays, marked as missing. A quarantined row hasn't gone, it's just bad. When
    // only rows that changed were read, a record that isn't here hasn't gone, so nothing is marked.
    stats.missing = if stage.partial {
        0
    } else {
        txn
        .execute(
            &format!(
                "UPDATE {target} t SET _source_missing = true, _last_change = {sync}
                 WHERE NOT t._source_missing AND t._source IS NOT NULL
                   AND NOT EXISTS (SELECT 1 FROM incoming i WHERE i._id = t._id)
                   AND NOT EXISTS (SELECT 1 FROM quarantined q WHERE q.object_id = t._id){read}"
            ),
            &[],
        )
        .map(|n| n as i64)?
    };
    if stats.missing > 0 {
        txn.batch_execute(&format!(
            "INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source)
             SELECT {sync}, {ty_text}, t._id, 'source_missing', 'false', 'true', t._source
             FROM {target} t WHERE t._source_missing AND t._last_change = {sync};",
            ty_text = text(ty),
        ))?;
    }
    Ok(stats)
}

/// Remembers which source rows make up each record, so they stay together on the next sync.
fn record_identity(txn: &mut Transaction<'_>, db: &DuckDb, stage: &Stage, sync: i64, stats: &mut TypeStats) -> Result<()> {
    let ty_text = text(&stage.ty);
    txn.batch_execute("DROP TABLE IF EXISTS source_rows; CREATE TEMP TABLE source_rows (source_id text PRIMARY KEY, object_id text) ON COMMIT DROP;")?;
    copy_batches(db, &format!("SELECT _id, object_id FROM {}", stage_table("ids", &stage.ty)), txn, "source_rows")?;
    txn.batch_execute(&format!(
        "INSERT INTO sepia.identity (object_type, source_id, object_id, source, first_sync, last_seen)
         SELECT {ty_text}, source_id, object_id, split_part(source_id, ':', 1), {sync}, {sync} FROM source_rows
         ON CONFLICT (object_type, source_id) DO UPDATE SET object_id = EXCLUDED.object_id, last_seen = {sync};"
    ))?;
    stats.merged = txn.query_one("SELECT count(*) FROM (SELECT object_id FROM source_rows GROUP BY 1 HAVING count(*) > 1) m", &[])?.get(0);
    Ok(())
}

fn load_quarantine(txn: &mut Transaction<'_>, db: &DuckDb, stage: &Stage, sync: i64, stats: &mut TypeStats, skipped: &[String]) -> Result<()> {
    let ty = &stage.ty;
    let target = table(ty);
    // When only rows that changed were read, a row still waiting may just not have been read again, so only one that
    // came back good is settled.
    let mut only_read = if stage.partial { "
           AND EXISTS (SELECT 1 FROM incoming i WHERE i._id = q.object_id)".to_string() } else { String::new() };
    // A row from a source this sync doesn't read is still waiting, as far as anyone knows.
    if !skipped.is_empty() {
        let list = format!("ARRAY[{}]", skipped.iter().map(|s| text(s)).collect::<Vec<_>>().join(", "));
        only_read.push_str(&format!("
           AND NOT {}", among_unread("split_part(q.object_id, ':', 1)", &list)));
    }
    txn.batch_execute("DROP TABLE IF EXISTS quarantined; CREATE TEMP TABLE quarantined (_id text, reasons jsonb, source_row jsonb, object_id text) ON COMMIT DROP;")?;
    let bad = stage_table("bad", ty);
    copy_batches(
        db,
        &format!("SELECT COALESCE(_id, 'no key: ' || md5(_row)), CAST(to_json(_reasons) AS VARCHAR), _row, NULL FROM {bad}"),
        txn,
        "quarantined",
    )?;
    txn.batch_execute("ANALYZE quarantined;")?;
    stats.quarantined = txn.query_one("SELECT count(*) FROM quarantined", &[])?.get(0);
    let ty_text = text(ty);
    // A bad row's record is the one its source row belongs to, if it already has one.
    txn.batch_execute(&format!(
        "UPDATE quarantined q SET object_id = COALESCE((SELECT i.object_id FROM sepia.identity i WHERE i.object_type = {ty_text} AND i.source_id = q._id), q._id);
         UPDATE sepia.identity i SET last_seen = {sync} FROM quarantined q WHERE i.object_type = {ty_text} AND i.source_id = q._id;
         INSERT INTO sepia.quarantine (object_type, object_id, reasons, source_row, first_sync, last_sync)
         SELECT DISTINCT ON (_id) {ty_text}, _id, reasons, source_row, {sync}, {sync} FROM quarantined
         ON CONFLICT (object_type, object_id) DO UPDATE
           SET reasons = EXCLUDED.reasons, source_row = EXCLUDED.source_row, last_sync = {sync}, resolved_sync = NULL;
         UPDATE sepia.quarantine q SET resolved_sync = {sync}
         WHERE q.object_type = {ty_text} AND q.resolved_sync IS NULL
           AND NOT EXISTS (SELECT 1 FROM quarantined b WHERE b._id = q.object_id){only_read};
         UPDATE {target} t SET _quarantined = true WHERE NOT t._quarantined AND EXISTS (SELECT 1 FROM quarantined q WHERE q.object_id = t._id);"
    ))?;
    Ok(())
}

/// Updates the links this stage owns, recording what's added and removed in history. A record's links only
/// change where a row that fills them is present and good: a quarantined or missing one keeps its last good
/// values, and so does a source whose row has gone.
fn load_links(txn: &mut Transaction<'_>, db: &DuckDb, stage: &Stage, stages: &[Stage], sync: i64) -> Result<(i64, i64)> {
    let (mut added, mut removed) = (0, 0);
    let good = stage_table("good", &stage.ty);
    let merging = |ty: &str| stages.iter().any(|s| s.ty == ty && s.merging);
    let matches_kept: bool = txn.query_one("SELECT to_regclass('sepia.matches') IS NOT NULL", &[])?.get(0);
    // The bindings `good_rows` holds the rows of, which most links of a type share.
    let mut good_for: Option<String> = None;
    for link in stage.links.iter().filter(|l| l.is_read(stage)) {
        let column = ident(&link.column);
        let other = if link.forward { &link.target } else { &link.declared_on };
        // A key becomes the record it now belongs to, on either end.
        let (mine, me) = if stage.merging {
            (format!(" LEFT JOIN {} me ON me._id = g._id", stage_table("ids", &stage.ty)), "COALESCE(me.object_id, g._id)".to_string())
        } else {
            (String::new(), "g._id".to_string())
        };
        let mut joins = mine.clone();
        let mut them = format!("g.{column}");
        if merging(other) {
            joins.push_str(&format!(" LEFT JOIN {} them ON them._id = g.{column}", stage_table("ids", other)));
            them = format!("COALESCE(them.object_id, g.{column})");
        }
        let bindings = link.bindings.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
        if good_for.as_ref() != Some(&bindings) {
            txn.batch_execute("DROP TABLE IF EXISTS good_rows; CREATE TEMP TABLE good_rows (_id text) ON COMMIT DROP;")?;
            copy_batches(db, &format!("SELECT DISTINCT {me} FROM {good} g{mine} WHERE g._binding IN ({bindings})"), txn, "good_rows")?;
            txn.batch_execute("ANALYZE good_rows;")?;
            good_for = Some(bindings);
        }
        let (from_type, to_type, from_id, to_id) = if link.forward {
            (&stage.ty, &link.target, me.clone(), them.clone())
        } else {
            (&link.declared_on, &stage.ty, them.clone(), me.clone())
        };
        // When rows merged, a `one` link takes the first in priority order, and a `many` link keeps them all.
        let priorities: String = stage.priorities.iter().enumerate().map(|(i, p)| format!(" WHEN {i} THEN {p}")).collect();
        let choose = if link.one && stage.merging {
            format!("QUALIFY row_number() OVER (PARTITION BY {from_id} ORDER BY CASE g._binding{priorities} END, g._binding, g._id) = 1")
        } else {
            String::new()
        };
        let select = format!("SELECT DISTINCT from_id, to_id FROM (SELECT {from_id} AS from_id, {to_id} AS to_id FROM {good} g{joins} WHERE g.{column} IS NOT NULL {choose})");
        txn.batch_execute("DROP TABLE IF EXISTS incoming_links; CREATE TEMP TABLE incoming_links (from_id text, to_id text) ON COMMIT DROP;")?;
        copy_batches(db, &select, txn, "incoming_links")?;
        txn.batch_execute("ANALYZE incoming_links;")?;
        let (from_text, link_text, to_text) = (text(from_type), text(&link.declared_name), text(to_type));
        // Every binding that fills this link reads the same source for its rows, so name the first.
        let source = text(&stage.sources[link.bindings[0]]);
        let property = text(&format!("link:{}", link.declared_name));
        let owner_column = if link.forward { "l.from_id" } else { "l.to_id" };
        // A link a person made by confirming a possible match stays while the match does, whatever the source says.
        let confirmed = if matches_kept {
            " AND NOT EXISTS (SELECT 1 FROM sepia.matches m WHERE m.state = 'confirmed' AND m.from_type = l.from_type AND m.link = l.link AND m.from_id = l.from_id AND m.to_id = l.to_id)"
        } else {
            ""
        };
        let stale = format!(
            "l.from_type = {from_text} AND l.link = {link_text}
             AND EXISTS (SELECT 1 FROM good_rows g WHERE g._id = {owner_column})
             AND NOT EXISTS (SELECT 1 FROM incoming_links i WHERE i.from_id = l.from_id AND i.to_id = l.to_id){confirmed}"
        );
        removed += txn.execute(
            &format!(
                "WITH gone AS (DELETE FROM sepia.links l WHERE {stale} RETURNING l.from_id, l.to_id)
                 INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source)
                 SELECT {sync}, {from_text}, from_id, {property}, to_jsonb(to_id), NULL, {source} FROM gone"
            ),
            &[],
        )? as i64;
        added += txn.execute(
            &format!(
                "WITH fresh AS (
                     INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id)
                     SELECT {from_text}, {link_text}, i.from_id, {to_text}, i.to_id FROM incoming_links i
                     WHERE NOT EXISTS (SELECT 1 FROM sepia.links l WHERE l.from_type = {from_text} AND l.link = {link_text} AND l.from_id = i.from_id AND l.to_id = i.to_id)
                     ORDER BY i.from_id, i.to_id
                     RETURNING from_id, to_id
                 )
                 INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source)
                 SELECT {sync}, {from_text}, from_id, {property}, NULL, to_jsonb(to_id), {source} FROM fresh"
            ),
            &[],
        )? as i64;
    }
    Ok((added, removed))
}

/// Where each table read by what changed left off: the column its binding tracks, the connector's cursor, and how many
/// reads of changes there have been since the last whole read.
pub struct Mark {
    pub column: String,
    pub high_water: Option<String>,
    pub reads_since_full: i64,
}

/// The cursors, by source and `schema.table`, from `sepia.sync_cursors`.
pub fn read_marks(client: &mut Client) -> Result<std::collections::HashMap<(String, String), Mark>> {
    let mut out = std::collections::HashMap::new();
    if client.query_one("SELECT to_regclass('sepia.sync_cursors') IS NOT NULL", &[])?.get::<_, bool>(0) {
        for row in client.query("SELECT source, entity, track, cursor, reads_since_full FROM sepia.sync_cursors WHERE entity <> '_mail_inbox' AND track <> ''", &[])? {
            out.insert((row.get(0), row.get(1)), Mark { column: row.get(2), high_water: row.get(3), reads_since_full: row.get::<_, i32>(4) as i64 });
        }
    }
    Ok(out)
}

/// Keeps where each table's next read starts, as the connector gave it. A read of changes counts towards the next
/// whole read, and a whole read starts the count again, including one the connector made because its cursor had
/// expired. A read that gave no cursor keeps the last one.
pub fn save_marks(client: &mut Client, reads: &std::collections::HashMap<(String, String), crate::source::Read>, tables: &[crate::source::Table]) -> Result<()> {
    for table in tables {
        let key = crate::source::read_key(&table.source, &format!("{}.{}", table.schema, table.name));
        let Some(read) = reads.get(&key) else { continue };
        let counted: i32 = if table.changes_only { 1 } else { 0 };
        client.execute(
            "INSERT INTO sepia.sync_cursors (source, entity, track, cursor, reads_since_full, read_at, whole_at, expired_at)
             VALUES ($1, $2, $3, $4, 0, now(), CASE WHEN $5 = 0 THEN now() END, CASE WHEN $6 THEN now() END)
             ON CONFLICT (source, entity) DO UPDATE SET track = EXCLUDED.track,
               cursor = COALESCE(EXCLUDED.cursor, sepia.sync_cursors.cursor),
               reads_since_full = CASE WHEN $5 = 1 THEN sepia.sync_cursors.reads_since_full + 1 ELSE 0 END,
               read_at = now(),
               whole_at = COALESCE(EXCLUDED.whole_at, sepia.sync_cursors.whole_at),
               expired_at = COALESCE(EXCLUDED.expired_at, sepia.sync_cursors.expired_at)",
            &[&key.0, &key.1, &read.column, &table.high_water, &counted, &table.expired],
        )?;
    }
    Ok(())
}

/// Compares each synced source table's current `(column, type)` snapshot against the last one recorded in
/// `sepia.sync_cursors`, persists the new snapshot and structured diff, and returns a JSON map of drifted tables
/// (`"source.schema.table": [changes...]`). Contains only column and type names, never stored row values.
pub fn save_schema_drift(client: &mut Client, schemas: &[((String, String), Vec<(String, String)>)]) -> Result<Value> {
    let mut drifted = Map::new();
    for ((source, entity), now_cols) in schemas {
        let prev_json: Option<Value> = client
            .query_opt("SELECT schema_columns FROM sepia.sync_cursors WHERE source = $1 AND entity = $2", &[source, entity])?
            .and_then(|r| r.get(0));
        let before: Vec<(String, String)> = prev_json
            .as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|c| Some((c.get(0)?.as_str()?.to_string(), c.get(1)?.as_str()?.to_string())))
            .collect();
        let changes = if prev_json.is_some() { sepia_core::connectors::diff_schema(&before, now_cols) } else { Vec::new() };
        let cols_json = Value::Array(now_cols.iter().map(|(c, t)| json!([c, t])).collect());
        let drift_json = Value::Array(changes.clone());
        let has_drift = !changes.is_empty();
        client.execute(
            "INSERT INTO sepia.sync_cursors (source, entity, track, schema_columns, schema_drift, drift_at)
             VALUES ($1, $2, '', $3, $4, CASE WHEN $5 THEN now() END)
             ON CONFLICT (source, entity) DO UPDATE SET
               schema_columns = EXCLUDED.schema_columns,
               schema_drift = EXCLUDED.schema_drift,
               drift_at = CASE WHEN $5 THEN now() ELSE NULL END",
            &[source, entity, &cols_json, &drift_json, &has_drift],
        )?;
        if has_drift {
            drifted.insert(format!("{source}.{entity}"), drift_json);
        }
    }
    Ok(Value::Object(drifted))
}

pub fn load(store: &mut Client, db: &DuckDb, compiled: &Compiled, staged: &Staged, raw: &str, skipped: &[String]) -> Result<Value> {
    let mut txn = store.transaction()?;
    // Only one sync can run at a time, because each compares against the last one's result. As it's the only one, it may
    // compare whole types in memory rather than on disk.
    txn.batch_execute("SET LOCAL TIME ZONE 'UTC'; SET LOCAL work_mem = '64MB'; SELECT pg_advisory_xact_lock(7364921);")?;
    ensure_schema(&mut txn, &compiled.ontology)?;
    let language = compiled.ontology.language.clone();
    let model_text = compiled.model.to_string();
    txn.execute(
        "INSERT INTO sepia.model_versions (version, language, model) VALUES ($1, $2, $3::text::jsonb) ON CONFLICT (version) DO NOTHING",
        &[&compiled.version, &language, &model_text],
    )?;
    let sync: i64 = txn
        .query_one("INSERT INTO sepia.syncs (version, raw_path) VALUES ($1, $2) RETURNING id", &[&compiled.version, &raw])?
        .get(0);
    let mut types = Map::new();
    let mut written: Vec<String> = Vec::new();
    let (mut added, mut removed, mut folded) = (0, 0, 0);
    // Records that are now one are folded together first, so everything after sees the final IDs.
    for stage in staged.stages.iter().filter(|s| s.merging) {
        folded += apply_merges(&mut txn, db, &compiled.ontology, stage, sync)?;
    }
    for stage in &staged.stages {
        let s = load_type(&mut txn, db, &compiled.ontology, stage, sync, skipped)?;
        if s.created + s.changed + s.missing + s.merged > 0 {
            written.push(table(&stage.ty));
            // The screens showing this type read it again once the sync commits: only the type's name goes.
            sepia_schema::events::notify(&mut txn, "records", Some(&stage.ty))?;
        }
        types.insert(
            stage.ty.clone(),
            json!({
                "seen": s.seen,
                "created": s.created,
                "changed": s.changed,
                "unchanged": s.unchanged,
                "quarantined": s.quarantined,
                "missing": s.missing,
                "merged": s.merged,
            }),
        );
    }
    for stage in &staged.stages {
        let (a, r) = load_links(&mut txn, db, stage, &staged.stages, sync)?;
        added += a;
        removed += r;
    }
    // The planner's statistics come from autovacuum, which only sees rows once they're committed, so the levels and
    // flags worked out next would plan against tables it thinks are empty. On a first sync that picked plans that ran
    // for minutes. What this sync changed is analysed first, which only reads a sample of each table.
    if added + removed > 0 || folded > 0 {
        written.push("sepia.links".to_string());
    }
    if !written.is_empty() {
        txn.batch_execute(&format!("ANALYZE {}", written.join(", ")))?;
    }
    // Levels are worked out for only what this sync changed when the store's levels are already right for this
    // model: the last sync finished on the same version, and no records were folded together, since folding moves
    // links without writing the records they lead from. Otherwise every record is worked out again.
    let previous = txn.query_opt("SELECT version, stats IS NOT NULL FROM sepia.syncs WHERE id < $1 ORDER BY id DESC LIMIT 1", &[&sync])?;
    let settled = previous.is_some_and(|row| row.get::<_, String>(0) == compiled.version && row.get::<_, bool>(1));
    let levels = if settled && folded == 0 {
        apply_levels_since(&mut txn, &compiled.ontology, sync)?
    } else {
        let changed = apply_levels(&mut txn, &compiled.ontology, Some(sync))?;
        Levels { changed, checked: 0, everything: true }
    };
    let history: i64 = txn.query_one("SELECT count(*) FROM sepia.history WHERE sync_id = $1 AND property <> '_level'", &[&sync])?.get(0);
    let open_quarantine: i64 = txn.query_one("SELECT count(*) FROM sepia.quarantine WHERE resolved_sync IS NULL", &[])?.get(0);
    let stats = json!({
        "sync": sync,
        "version": compiled.version,
        "types": types,
        "links_added": added,
        "links_removed": removed,
        "links_with_no_target": staged.links_dropped,
        "links_matching_several": staged.links_ambiguous,
        "records_folded": folded,
        "levels_changed": levels.changed,
        "levels_worked_out": if levels.everything { json!("every record") } else { json!(levels.checked) },
        "history_rows": history,
        "open_quarantine": open_quarantine,
        "invariants_not_checked": staged.invariants_not_checked,
    });
    let stats_text = stats.to_string();
    txn.execute("UPDATE sepia.syncs SET stats = $1::text::jsonb WHERE id = $2", &[&stats_text, &sync])?;
    sepia_schema::events::notify_model(&mut txn, &compiled.version)?;
    txn.commit()?;
    measure_new_tables(store)?;
    Ok(stats)
}

/// Lets the database measure the tables it never has, so the first screens after a first sync are planned for the rows
/// that are there. From then on it keeps its measures up by itself.
fn measure_new_tables(client: &mut Client) -> Result<()> {
    let new = client.query(
        "SELECT format('%I.%I', n.nspname, c.relname) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE c.relkind = 'r' AND n.nspname IN ('sepia', 'objects') AND c.reltuples < 0 AND pg_relation_size(c.oid) > 0",
        &[],
    )?;
    for row in new {
        client.batch_execute(&format!("ANALYZE {}", row.get::<_, String>(0)))?;
    }
    Ok(())
}

/// Applies a published model to the store without reading any source: each type gets its table and each property its
/// column, every record's level is worked out again under the model, and the server moves to it, since it follows the
/// version of the last sync. A model with types Sepia owns is applied as it's published, because nothing would ever
/// sync them. It's kept as a sync that read nothing, marked `applied_on_publish`, so the next real sync starts from it.
pub fn apply_model(store: &mut Client, compiled: &Compiled) -> Result<Value> {
    let mut txn = store.transaction()?;
    // A sync running now finishes first, because it compares against what the last one left.
    txn.batch_execute("SET LOCAL TIME ZONE 'UTC'; SELECT pg_advisory_xact_lock(7364921);")?;
    ensure_schema(&mut txn, &compiled.ontology)?;
    let model_text = compiled.model.to_string();
    txn.execute(
        "INSERT INTO sepia.model_versions (version, language, model) VALUES ($1, $2, $3::text::jsonb) ON CONFLICT (version) DO NOTHING",
        &[&compiled.version, &compiled.ontology.language, &model_text],
    )?;
    let sync: i64 = txn.query_one("INSERT INTO sepia.syncs (version) VALUES ($1) RETURNING id", &[&compiled.version])?.get(0);
    let levels = apply_levels(&mut txn, &compiled.ontology, Some(sync))?;
    let stats = json!({
        "sync": sync,
        "version": compiled.version,
        "applied_on_publish": true,
        "types": {},
        "owned_types": sepia_schema::owned_types(&compiled.ontology, compiled.bindings.as_ref()),
        "levels_changed": levels,
        "levels_worked_out": "every record",
    });
    let stats_text = stats.to_string();
    txn.execute("UPDATE sepia.syncs SET stats = $1::text::jsonb WHERE id = $2", &[&stats_text, &sync])?;
    sepia_schema::events::notify_model(&mut txn, &compiled.version)?;
    txn.commit()?;
    Ok(stats)
}

/// Keeps each source's own last sync: a source read now has its time, its rows and no problem, and one that failed
/// keeps when it was last read, with what stopped it this time.
pub fn save_source_states(client: &mut Client, sync: Option<i64>, read: &[(String, u64)], failed: &indexmap::IndexMap<String, Vec<crate::Problem>>) -> Result<()> {
    for (source, rows) in read {
        let rows = *rows as i64;
        client.execute(
            "INSERT INTO sepia.source_syncs (source, last_tried, last_read, last_sync, rows, problems) VALUES ($1, now(), now(), $2, $3, NULL)
             ON CONFLICT (source) DO UPDATE SET last_tried = now(), last_read = now(), last_sync = EXCLUDED.last_sync, rows = EXCLUDED.rows, problems = NULL",
            &[source, &sync, &rows],
        )?;
    }
    for (source, problems) in failed {
        let problems = json!(problems.iter().map(|p| json!({ "code": p.code, "path": p.path, "message": p.message, "fix": p.fix })).collect::<Vec<_>>());
        client.execute(
            "INSERT INTO sepia.source_syncs (source, last_tried, problems) VALUES ($1, now(), $2)
             ON CONFLICT (source) DO UPDATE SET last_tried = now(), problems = EXCLUDED.problems",
            &[source, &problems],
        )?;
    }
    Ok(())
}
