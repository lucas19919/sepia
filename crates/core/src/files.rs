//! The documents Sepia keeps of a file store's files: which records they're of, and what kind each is.

use postgres::GenericClient;
use sepia_ontology::Compiled;
use sha2::{Digest, Sha256};

/// How the ids of the documents `open_file` keeps begin. Only opening the file writes one.
pub const OPENED: &str = "open:";
/// The connector that reads a lake, whose records have files to open.
const LAKE: &str = "lake";
/// The lake connector's table of files, as a binding reads it. Its folders are records too, but have nothing to open.
const FILES: &str = "lake.files";
/// The setting that says whether the worker reads files before anyone opens them: `{ "on": false }` turns it off.
pub const READING: &str = "reading";
/// The types whose records are files of a file store, each with the source that lists them: a binding filled from the
/// lake connector's table of files, by its path.
pub fn file_types(compiled: &Compiled) -> Vec<(String, String)> {
    let Some(bindings) = compiled.bindings.as_ref() else { return Vec::new() };
    bindings
        .bindings
        .iter()
        .filter(|b| b.source_key.len() == 1)
        .filter_map(|b| {
            let source = b.record_source();
            let lists = b.from.as_deref() == Some(&format!("{source}.{FILES}")) && bindings.sources.get(&source).is_some_and(|s| s.connector == LAKE);
            lists.then(|| (b.object_type.clone(), source))
        })
        .collect()
}

/// The document a file's text is kept as, by the file's record, so reading a file again keeps it in the same place.
pub fn document_of(object: &str) -> String {
    format!("{}{}", OPENED, &format!("{:x}", Sha256::digest(object.as_bytes()))[..20])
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
pub fn give_kind<C: GenericClient>(client: &mut C, compiled: &Compiled, document: &str, kind: &str, by: Option<&str>) -> Result<(), postgres::Error> {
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
