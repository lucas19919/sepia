//! Keeps the search tables up to date after a sync. Each record gets an entry holding its title, and if its
//! type has `search: semantic` properties, those and the names of what it links to. Its type's meaning helps
//! match by meaning, but it stays out of the words, because it says nothing about this one record: otherwise
//! `firm` would find every supplier.
//!
//! An entry only holds what's at or below its own clearance. A property that needs more gets an entry of
//! its own at that clearance, and a linked record above this one's level is left out, so finding a record
//! never reveals what it's linked to. A vector is only rebuilt when its text or the model changes.

use crate::embed::{self, BATCH, Embedder};
use crate::local;
use postgres::types::Type;
use postgres::{Client, GenericClient};
use sepia_ontology::Compiled;
use sepia_ontology::check::{Checker, Mem, Need};
use sepia_ontology::model::ObjectType;
use sepia_query::{Joins, Mode, Translator, V, single_column};
use sepia_schema::changes::Changes;
use sepia_schema::{table, text};
use serde_json::{Value, json};
use std::cell::Cell;
use std::error::Error;

fn compartments_sql(need: &Need) -> String {
    let names: Vec<String> = need.compartments.iter().map(|c| text(c)).collect();
    format!("ARRAY[{}]::text[]", names.join(", "))
}

/// Splits `PurchaseOrder.days_late` into words, so a person's way of saying it can match.
pub fn words_of_name(name: &str) -> String {
    let mut out = String::new();
    let mut previous_lower = false;
    for c in name.chars() {
        if c == '.' || c == '_' {
            out.push(' ');
            previous_lower = false;
            continue;
        }
        if c.is_uppercase() && previous_lower {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
        previous_lower = c.is_lowercase();
    }
    out
}

fn semantic(t: &ObjectType) -> bool {
    t.properties.values().any(|p| p.search == "semantic")
}

/// Adds what a type's records should hold to the `wanted` table, one level at a time, because what a record
/// can say about its links depends on its own level.
/// With `scoped`, only the records named in the `refreshing` table are added.
fn want_type<C: GenericClient>(txn: &mut C, compiled: &Compiled, checker: &Checker<'_>, ty: &str, t: &ObjectType, scoped: bool) -> Result<(), Box<dyn Error>> {
    let ont = &compiled.ontology;
    let read = checker.read_need(ty);
    let target = table(ty);
    let ty_text = text(ty);
    let only = if scoped { format!(" AND r._id IN (SELECT object_id FROM refreshing WHERE object_type = {ty_text})") } else { String::new() };
    let vectors = semantic(t);
    // What else a record is called is found like its title, and needs what its title needs.
    let named = format!(
        " LEFT JOIN (SELECT COALESCE(g.into_id, a.object_id) AS id, string_agg(DISTINCT a.name, ' | ') AS names FROM sepia.aliases a
             LEFT JOIN sepia.merges g ON g.object_type = a.object_type AND g.from_id = a.object_id WHERE a.object_type = {ty_text} GROUP BY 1) named ON named.id = r._id"
    );
    for level in read.level..ont.levels.len() {
        let next = Cell::new(0);
        let root = V::Rec { ty: ty.to_string(), id: "r._id".to_string(), alias: Some("r".to_string()) };
        let read_as = |translator: &Translator<'_>, expression: &str| -> Result<String, String> {
            let value = translator.translate(expression)?;
            Ok(format!("({})::text", single_column(&value)?))
        };
        // Reading every record, the links their pieces follow are joined.
        let joins = Joins::default();
        let translator = Translator::new(ont, Mode::Guarded(level), Some(root.clone()), &next);
        let whole = Translator::new(ont, Mode::Guarded(level), Some(root), &next).joining(&joins);
        let piece = |expression: &str| read_as(if scoped { &translator } else { &whole }, expression);
        let mut pieces = Vec::new();
        if read.covers(&checker.member_need(ty, &t.title)) {
            pieces.push(piece(&t.title)?);
            pieces.push("named.names".to_string());
        }
        for (name, p) in &t.properties {
            if p.search == "semantic" && name != &t.title && read.covers(&checker.member_need(ty, name)) {
                pieces.push(piece(name)?);
            }
        }
        if vectors {
            for (name, l) in &t.links {
                if l.cardinality != "one" || l.to == "Document" {
                    continue;
                }
                let title = &ont.object_types[&l.to].title;
                if read.covers(&checker.member_need(ty, name)) && read.covers(&checker.member_need(&l.to, title)) {
                    pieces.push(piece(&format!("{name}.{title}"))?);
                }
            }
        }
        if !pieces.is_empty() {
            txn.batch_execute(&format!(
                "INSERT INTO wanted (object_type, object_id, part, level, compartments, text, about, vectorised)
                 SELECT {ty_text}, r._id, '', {level}, {compartments}, concat_ws(' | ', {pieces}), {about}, {vectors} FROM {target} r{named}{joined} WHERE r._level = {level}{only};",
                joined = joins.sql(),
                compartments = compartments_sql(&read),
                pieces = pieces.join(", "),
                about = text(&format!("{ty}: {}", t.meaning)),
            ))?;
        }
        // A property that needs more than the record gets its own entry, at what it needs.
        for (name, p) in &t.properties {
            let need = checker.member_need(ty, name);
            let searched = p.search == "semantic" || name == &t.title;
            if !searched || read.covers(&need) || !matches!(checker.member(ty, name), Mem::Property(_)) || p.ty == "money" {
                continue;
            }
            txn.batch_execute(&format!(
                "INSERT INTO wanted (object_type, object_id, part, level, compartments, text, about, vectorised)
                 SELECT {ty_text}, r._id, {part}, {at}, {compartments}, {said}, NULL, {semantic} FROM {target} r{joined}
                 WHERE r._level = {level}{only} AND ({value}) IS NOT NULL;",
                part = text(name),
                at = level.max(need.level),
                compartments = compartments_sql(&need),
                value = read_as(&translator, name)?,
                said = if name == &t.title { format!("concat_ws(' | ', ({})::text, named.names)", read_as(&translator, name)?) } else { format!("({})::text", read_as(&translator, name)?) },
                joined = if name == &t.title { named.as_str() } else { "" },
                semantic = p.search == "semantic",
            ))?;
        }
    }
    Ok(())
}

/// The most records whose entries are built again one by one. Past that, building them all is as quick.
const MOST_SCOPED: i64 = 20_000;

/// Brings the entries in line with what's stored, in one transaction, and returns how many changed and went. With
/// `changes`, only those of the records that changed, and of every record that links to one.
fn update_entries(client: &mut Client, compiled: &Compiled, checker: &Checker<'_>, changes: Option<&Changes>) -> Result<(u64, u64), Box<dyn Error>> {
    let mut txn = client.transaction()?;
    let mut scoped = false;
    if let Some(changes) = changes.filter(|c| !c.unsaid) {
        txn.batch_execute(&format!(
            "DROP TABLE IF EXISTS refreshing;
             CREATE TEMP TABLE refreshing ON COMMIT DROP AS {};
             ANALYZE refreshing;
             INSERT INTO refreshing SELECT DISTINCT l.from_type, l.from_id FROM sepia.links l JOIN refreshing r ON l.to_type = r.object_type AND l.to_id = r.object_id;
             ANALYZE refreshing;",
            changes.records_sql()
        ))?;
        let many: i64 = txn.query_typed_one("SELECT count(*) FROM refreshing", &[])?.get(0);
        if many == 0 {
            return Ok((0, 0));
        }
        scoped = many <= MOST_SCOPED;
    }
    let counted = entries(&mut txn, compiled, checker, scoped)?;
    txn.commit()?;
    Ok(counted)
}

/// Brings entries in line with what's stored, and returns how many changed and went. With `scoped`, only the entries of
/// the records named in the `refreshing` table. It opens no transaction of its own, so it runs inside the caller's,
/// and its table is dropped at the end rather than on commit.
fn entries<C: GenericClient>(txn: &mut C, compiled: &Compiled, checker: &Checker<'_>, scoped: bool) -> Result<(u64, u64), Box<dyn Error>> {
    txn.batch_execute(
        "DROP TABLE IF EXISTS wanted;
         CREATE TEMP TABLE wanted (
             object_type text, object_id text, part text, level integer, compartments text[], text text, about text, vectorised boolean
         );",
    )?;
    for (ty, t) in &compiled.ontology.object_types {
        want_type(txn, compiled, checker, ty, t, scoped)?;
    }
    txn.batch_execute("DELETE FROM wanted WHERE text = ''; CREATE UNIQUE INDEX ON wanted (object_type, object_id, part); ANALYZE wanted;")?;
    let within = if scoped { " AND (s.object_type, s.object_id) IN (SELECT object_type, object_id FROM refreshing)" } else { "" };
    let removed = txn.execute(
        &format!(
            "DELETE FROM sepia.search s WHERE NOT EXISTS (
                 SELECT 1 FROM wanted w WHERE w.object_type = s.object_type AND w.object_id = s.object_id AND w.part = s.part
             ){within}"
        ),
        &[],
    )?;
    // Words without their accents are kept only for text that isn't plain Latin, where they can differ.
    let folded = format!("CASE WHEN octet_length(w.text) > length(w.text) THEN to_tsvector('simple', {}) END", crate::folded("w.text"));
    let changed = txn.execute(
        &format!("UPDATE sepia.search s
         SET level = w.level, compartments = w.compartments, version = $1, vectorised = w.vectorised, text = w.text, about = w.about,
             folded = {folded},
             embedding = CASE WHEN s.text = w.text AND s.about IS NOT DISTINCT FROM w.about AND w.vectorised THEN s.embedding END,
             embedded_with = CASE WHEN s.text = w.text AND s.about IS NOT DISTINCT FROM w.about AND w.vectorised THEN s.embedded_with END
         FROM wanted w
         WHERE w.object_type = s.object_type AND w.object_id = s.object_id AND w.part = s.part
           AND ((s.level, s.compartments, s.version, s.vectorised, s.text, s.about) IS DISTINCT FROM (w.level, w.compartments, $1, w.vectorised, w.text, w.about)
             OR (s.folded IS NULL AND octet_length(s.text) > length(s.text)))"),
        &[&compiled.version],
    )?;
    let added = txn.execute(
        &format!(
            "INSERT INTO sepia.search (object_type, object_id, part, level, compartments, version, vectorised, text, about, folded)
             SELECT w.object_type, w.object_id, w.part, w.level, w.compartments, $1, w.vectorised, w.text, w.about, {folded} FROM wanted w
             ON CONFLICT (object_type, object_id, part) DO NOTHING"
        ),
        &[&compiled.version],
    )?;
    txn.batch_execute("DROP TABLE wanted")?;
    Ok((changed + added, removed))
}

/// The newest line of the history now. Pass it to [`refresh_since`] once levels have been worked out again.
pub fn history_mark<C: GenericClient>(client: &mut C) -> Result<i64, Box<dyn Error>> {
    Ok(client.query_typed_one("SELECT COALESCE(max(id), 0) FROM sepia.history", &[])?.get(0))
}

/// Brings in line the entries of every record whose level moved after history line `mark`, and of every record that
/// links to one. An entry holds the titles of what its record links to at the levels of the last sync, so without this
/// a merge, a match or an action that raises a record would leave its title findable through what links to it until
/// the next sync. An entry whose words change loses its vector, and the next sync embeds it again, so nothing goes to a
/// model from here. Returns how many entries changed or went. It runs inside the caller's transaction, the one that
/// moved the levels, and opens none of its own.
pub fn refresh_since<C: GenericClient>(txn: &mut C, compiled: &Compiled, checker: &Checker<'_>, mark: i64) -> Result<u64, Box<dyn Error>> {
    // Most changes move no record's level, and then there's nothing to build again.
    let moved: bool = txn.query_typed_one("SELECT EXISTS (SELECT 1 FROM sepia.history WHERE id > $1 AND property = '_level')", &[(&mark, Type::INT8)])?.get(0);
    if !moved {
        return Ok(0);
    }
    txn.batch_execute("DROP TABLE IF EXISTS refreshing; CREATE TEMP TABLE refreshing (object_type text NOT NULL, object_id text NOT NULL);")?;
    let moved = txn.execute("INSERT INTO refreshing SELECT DISTINCT object_type, object_id FROM sepia.history WHERE id > $1 AND property = '_level'", &[&mark])?;
    let mut touched = 0;
    if moved > 0 {
        txn.batch_execute(
            "INSERT INTO refreshing SELECT DISTINCT l.from_type, l.from_id FROM sepia.links l JOIN refreshing r ON l.to_type = r.object_type AND l.to_id = r.object_id;
             ANALYZE refreshing;",
        )?;
        let (changed, removed) = entries(txn, compiled, checker, true)?;
        touched = changed + removed;
    }
    txn.batch_execute("DROP TABLE refreshing")?;
    Ok(touched)
}

/// Builds again the entries of the records named, and of every record that links to one, from what they hold now, such
/// as after an erasure blanked their personal values. An entry whose words change loses its vector, and one left
/// with no words goes, so nothing they held stays findable. It runs inside the caller's transaction and opens none of
/// its own. Returns how many entries changed or went.
pub fn refresh_records<C: GenericClient>(txn: &mut C, compiled: &Compiled, checker: &Checker<'_>, records: &[(String, String)]) -> Result<u64, Box<dyn Error>> {
    txn.batch_execute("DROP TABLE IF EXISTS refreshing; CREATE TEMP TABLE refreshing (object_type text NOT NULL, object_id text NOT NULL);")?;
    let (types, ids): (Vec<&str>, Vec<&str>) = records.iter().map(|(t, i)| (t.as_str(), i.as_str())).unzip();
    txn.execute("INSERT INTO refreshing SELECT * FROM unnest($1::text[], $2::text[])", &[&types, &ids])?;
    txn.batch_execute(
        "INSERT INTO refreshing SELECT DISTINCT l.from_type, l.from_id FROM sepia.links l JOIN refreshing r ON l.to_type = r.object_type AND l.to_id = r.object_id;
         ANALYZE refreshing;",
    )?;
    let (changed, removed) = entries(txn, compiled, checker, true)?;
    txn.batch_execute("DROP TABLE refreshing")?;
    Ok(changed + removed)
}

/// Puts the model's catalog in the search tables, once for each version of the model.
fn update_catalog(client: &mut Client, compiled: &Compiled) -> Result<(), Box<dyn Error>> {
    let mut txn = client.transaction()?;
    txn.execute("DELETE FROM sepia.model_search WHERE version <> $1", &[&compiled.version])?;
    let catalog = compiled.model["catalog"].as_array().cloned().unwrap_or_default();
    let levels = &compiled.ontology.levels;
    for entry in &catalog {
        let name = entry["name"].as_str().unwrap_or_default();
        let aliases: Vec<&str> = entry["aliases"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        let words = format!("{}. {} {}", words_of_name(name), entry["meaning"].as_str().unwrap_or_default(), aliases.join(", "));
        let level = levels.iter().position(|l| Some(l.as_str()) == entry["requires"]["level"].as_str()).unwrap_or(0) as i32;
        let compartments: Vec<&str> = entry["requires"]["compartments"].as_array().map(|c| c.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        txn.execute(
            "INSERT INTO sepia.model_search (version, name, level, compartments, text) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (version, name) DO NOTHING",
            &[&compiled.version, &name, &level, &compartments, &words],
        )?;
    }
    txn.commit()?;
    Ok(())
}

/// Embeds whatever needs it, or about `most` of it, in batches, so a long run doesn't hold one transaction. A vector that's the wrong
/// length for the column would fail every time, so that's said plainly.
pub(crate) fn embed_missing(client: &mut Client, embedder: &Embedder, select: &str, update: &str, most: u64) -> Result<u64, Box<dyn Error>> {
    let name = embedder.name();
    let mut embedded = 0;
    loop {
        let rows = client.query_typed(&format!("{select} LIMIT {BATCH}"), &[])?;
        if rows.is_empty() || embedded >= most {
            return Ok(embedded);
        }
        let texts: Vec<String> = rows.iter().map(|r| r.get(0)).collect();
        let (vectors, exchange) = embedder.embed(&texts);
        // What left this machine goes on the record, whether or not it worked.
        if let Some(exchange) = exchange {
            sepia_gateway::log(client, &embed::purpose(), &exchange)?;
        }
        let vectors = vectors?;
        let mut txn = client.transaction()?;
        for (row, vector) in rows.iter().zip(vectors) {
            let (a, b, c): (String, String, String) = (row.get(1), row.get(2), row.get(3));
            txn.execute(update, &[&embed::as_sql(&vector), &name, &a, &b, &c])?;
            embedded += 1;
        }
        txn.commit()?;
    }
}

/// The tables that hold vectors, and the index over each. The model's catalog is small enough to go without one.
const VECTORS: [(&str, Option<&str>); 4] =
    [("search", Some("search_embedding")), ("model_search", None), ("document_chunks", Some("document_chunks_embedding")), ("message_passages", Some("message_passages_embedding"))];

/// How long a table's vectors are now.
fn column_length(client: &mut Client, held_in: &str) -> Result<i32, Box<dyn Error>> {
    Ok(client.query_typed_one(&format!("SELECT atttypmod FROM pg_attribute WHERE attrelid = 'sepia.{held_in}'::regclass AND attname = 'embedding'"), &[])?.get(0))
}

/// The most the vector index takes.
pub const LONGEST_INDEXED: usize = 2000;

/// Makes the vector columns fit this embedder, which empties them, because vectors from another model mean nothing.
pub(crate) fn fit_columns(client: &mut Client, embedder: &Embedder) -> Result<(), Box<dyn Error>> {
    let known = match embedder {
        Embedder::Local(model) => local::length(&model.name),
        Embedder::Hosted(_) => None,
    };
    let wanted = match known {
        Some(length) => length,
        None => {
            let (vectors, exchange) = embedder.embed(&["Sepia".to_string()]);
            if let Some(exchange) = exchange {
                sepia_gateway::log(client, &embed::purpose(), &exchange)?;
            }
            vectors?.first().map(Vec::len).unwrap_or(0)
        }
    };
    if wanted > LONGEST_INDEXED {
        return Err(format!("This model's vectors are {wanted} long, and the index takes at most {LONGEST_INDEXED}. Choose another one for search in Build's Agents.").into());
    }
    for (held_in, index) in VECTORS {
        if column_length(client, held_in)? == wanted as i32 {
            continue;
        }
        let (drop, create) = match index {
            Some(index) => (format!("DROP INDEX IF EXISTS sepia.{index};"), format!("CREATE INDEX {index} ON sepia.{held_in} USING hnsw (embedding vector_cosine_ops);")),
            None => (String::new(), String::new()),
        };
        let mut txn = client.transaction()?;
        txn.batch_execute(&format!(
            "{drop}
             UPDATE sepia.{held_in} SET embedding = NULL, embedded_with = NULL;
             ALTER TABLE sepia.{held_in} ALTER COLUMN embedding TYPE vector({wanted});
             {create}"
        ))?;
        txn.commit()?;
    }
    Ok(())
}

/// The entries of records and of the model's catalog that have no vector and that this embedder may receive, as
/// `embed_missing` reads them. An entry above its limit, or in a compartment it doesn't hold, keeps no vector, so it's
/// found by exact values and words only, and nothing beyond the limit is ever sent.
fn waiting(embedder: &Embedder) -> [String; 2] {
    let mut within = embedder.highest_level().map(|limit| format!(" AND level <= {limit}")).unwrap_or_default();
    if let Some(held) = embedder.compartments() {
        let held: Vec<String> = held.iter().map(|c| text(c)).collect();
        within.push_str(&format!(" AND compartments <@ ARRAY[{}]::text[]", held.join(", ")));
    }
    [
        format!("SELECT concat_ws(' | ', text, about), object_type, object_id, part FROM sepia.search WHERE vectorised AND embedding IS NULL{within}"),
        format!("SELECT text, version, name, '' FROM sepia.model_search WHERE embedding IS NULL{within}"),
    ]
}

/// Whether records or the catalog have anything to embed: entries without a vector, or vectors another model made. Those
/// all go at once, so any one of them says.
pub(crate) fn behind(client: &mut Client, embedder: &Embedder) -> Result<bool, Box<dyn Error>> {
    let made_with = client.query_opt("SELECT embedded_with FROM sepia.search WHERE embedding IS NOT NULL LIMIT 1", &[])?.and_then(|r| r.get::<_, Option<String>>(0));
    if made_with.is_some_and(|by| by != embedder.name()) {
        return Ok(true);
    }
    for select in waiting(embedder) {
        if client.query_one(&format!("SELECT EXISTS ({select})"), &[])?.get(0) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Embeds the entries of records and the catalog that the embedder may receive, up to about `most` of each.
pub(crate) fn embed_entries(client: &mut Client, embedder: &Embedder, most: u64) -> Result<u64, Box<dyn Error>> {
    let name = text(&embedder.name());
    // Any vector from another model is useless now, and one above the limit shouldn't stay at all.
    client.batch_execute(&format!(
        "UPDATE sepia.search SET embedding = NULL, embedded_with = NULL WHERE embedding IS NOT NULL AND embedded_with IS DISTINCT FROM {name};
         UPDATE sepia.model_search SET embedding = NULL, embedded_with = NULL WHERE embedding IS NOT NULL AND embedded_with IS DISTINCT FROM {name};"
    ))?;
    let [records, catalog] = waiting(embedder);
    let records = embed_missing(client, embedder, &records, "UPDATE sepia.search SET embedding = $1::text::vector, embedded_with = $2 WHERE object_type = $3 AND object_id = $4 AND part = $5", most)?;
    let catalog = embed_missing(client, embedder, &catalog, "UPDATE sepia.model_search SET embedding = $1::text::vector, embedded_with = $2 WHERE version = $3 AND name = $4 AND $5 = ''", most)?;
    Ok(records + catalog)
}

/// Embeds everything the current embedder may receive.
fn embed_all(client: &mut Client, compiled: &Compiled, checker: &Checker<'_>) -> Result<u64, Box<dyn Error>> {
    let embedder = Embedder::for_store(client, &compiled.ontology.levels)?;
    fit_columns(client, &embedder)?;
    Ok(embed_entries(client, &embedder, u64::MAX)? + crate::passages::embed(client, compiled, checker, &embedder, u64::MAX)?)
}

/// Brings the index up to date. If the model can't run, what can be found by words is still current, and
/// the failure is said in the result. The next sync catches up.
pub fn update(client: &mut Client, compiled: &Compiled) -> Result<Value, Box<dyn Error>> {
    update_for(client, compiled, None)
}

/// Brings the index up to date with `changes`, for one that was up to date before them, or with everything.
pub fn update_for(client: &mut Client, compiled: &Compiled, changes: Option<&Changes>) -> Result<Value, Box<dyn Error>> {
    let checker = Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    checker.run();
    let (changed, removed) = update_entries(client, compiled, &checker, changes)?;
    update_catalog(client, compiled)?;
    crate::passages::lay_out(client, compiled, &checker)?;
    let (mut embedded, mut problem) = (0, None);
    match embed_all(client, compiled, &checker) {
        Ok(n) => embedded = n,
        Err(e) => problem = Some(e.to_string()),
    }
    let mut out = json!({ "entries_changed": changed, "entries_removed": removed, "embedded": embedded });
    if let Some(problem) = problem {
        out["problem"] = json!(problem);
    }
    Ok(out)
}
