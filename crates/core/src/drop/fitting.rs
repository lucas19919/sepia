//! Which column of a file fills which field.

use super::*;
use crate::values::squashed;
use std::collections::{BTreeMap, BTreeSet};

/// The kinds of field a cell can be read into.
pub const READ_INTO: [&str; 9] = ["string", "text", "enum", "integer", "decimal", "boolean", "date", "timestamp", "money"];

/// A field of a type a file's column may fill: a parameter of its create action, or a field the action doesn't take
/// yet, which a change can let it take (`new_fields`).
pub struct Slot<'a> {
    pub name: &'a str,
    pub ty: &'a str,
    pub record: bool,
    pub aliases: &'a [String],
    pub meaning: &'a str,
    pub values: &'a [String],
    pub taken: bool,
}

/// A column a file fills a field with.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub column: String,
    pub field: String,
    /// The create action takes it: false for a field it doesn't take yet.
    pub taken: bool,
}

/// Whether a column's cells can be read into a field of a kind.
pub fn kind_fits(column: &Column, ty: &str, record: bool) -> bool {
    match (column.kind.as_str(), ty) {
        ("none", _) => false,
        (_, "string" | "text") => true,
        (k, _) if record => matches!(k, "string" | "enum"),
        ("enum" | "string", "enum") => true,
        ("boolean", "boolean") => true,
        ("date", "date" | "timestamp") => true,
        ("integer", "integer" | "decimal" | "money") | ("decimal", "decimal" | "money") | ("money", "money") => true,
        _ => false,
    }
}

/// The fields of a type its create action makes, which a file's columns may fill.
pub fn slots<'a>(ontology: &'a sepia_ontology::model::Ontology, ty: &str, action: &str) -> Vec<Slot<'a>> {
    let Some(t) = ontology.object_types.get(ty) else { return Vec::new() };
    let Some(a) = t.actions.get(action) else { return Vec::new() };
    let none: &[String] = &[];
    let mut out: Vec<Slot<'a>> = a
        .params
        .iter()
        .map(|(p, def)| Slot {
            name: p,
            ty: &def.ty,
            record: ontology.object_types.contains_key(&def.ty),
            aliases: t.properties.get(p).map(|x| x.aliases.as_slice()).or_else(|| t.links.get(p).map(|l| l.aliases.as_slice())).unwrap_or(none),
            meaning: &def.meaning,
            values: &def.values,
            taken: true,
        })
        .collect();
    // A field the action sets from a parameter of another name is filled through that parameter.
    let set = a.effects.iter().find_map(|e| match e {
        sepia_ontology::model::Effect::Create { ty: made, set, .. } if made == ty => Some(set),
        _ => None,
    });
    for (p, def) in &t.properties {
        let from_params = set.and_then(|s| s.get(p)).is_some_and(|expr| expr.contains("params."));
        if a.params.contains_key(p) || from_params || !READ_INTO.contains(&def.ty.as_str()) {
            continue;
        }
        out.push(Slot { name: p, ty: &def.ty, record: false, aliases: &def.aliases, meaning: &def.meaning, values: &def.values, taken: false });
    }
    out
}

/// How well a column fits a field, from 0 for not at all: its name exactly, or one of the field's aliases, or the same
/// thing in other words, or only a word of the field's meaning.
fn fit(column: &Column, slot: &Slot<'_>) -> u32 {
    let said = squashed(&column.name);
    if said == squashed(slot.name) {
        return 100;
    }
    if slot.aliases.iter().any(|a| squashed(a) == said) {
        return 95;
    }
    if !kind_fits(column, slot.ty, slot.record) {
        return 0;
    }
    let Some((key, whole)) = meant(&column.name) else { return 0 };
    let field_says = std::iter::once(slot.name).chain(slot.aliases.iter().map(String::as_str)).filter_map(meant).collect::<Vec<_>>();
    if let Some((_, field_whole)) = field_says.iter().find(|(k, _)| *k == key) {
        return if whole && *field_whole { 80 } else { 70 };
    }
    if field_says.iter().any(|(k, _)| NEAR_FIELDS.iter().any(|(a, b)| (*a == key && b == k) || (*b == key && a == k))) {
        return 60;
    }
    // A field whose name says nothing the lists know may say it in its meaning: "The firm the client is." for Firma.
    if !field_says.is_empty() {
        return 0;
    }
    let meaning: BTreeSet<&'static str> = snake(slot.meaning).split('_').filter_map(|w| english_of(FIELD_WORDS, w)).filter(|(_, english)| *english).map(|(k, _)| k).collect();
    if whole && meaning.contains(key) { 40 } else { 0 }
}

/// Which of a file's columns fill which fields of a type, as Sepia matches them without a model: by name, by the same
/// thing said in other words or another language, and by a field's aliases and meaning, each column to one field and
/// only to one whose kind its cells can be read into. A type's title that no column fills takes the column that names
/// a firm or a person, as `Firma` names a lead that's a firm.
pub fn fills(ontology: &sepia_ontology::model::Ontology, ty: &str, action: &str, columns: &[Column]) -> Vec<Fill> {
    let slots = slots(ontology, ty, action);
    let mut scored: Vec<(u32, usize, usize)> = Vec::new();
    for (c, column) in columns.iter().enumerate() {
        for (s, slot) in slots.iter().enumerate() {
            let score = fit(column, slot);
            if score > 0 {
                scored.push((score, c, s));
            }
        }
    }
    // The meaning alone only counts when it points one way.
    let by_meaning = |c: usize| scored.iter().filter(|(score, at, _)| *at == c && *score == 40).count();
    let ones: Vec<usize> = (0..columns.len()).filter(|c| by_meaning(*c) > 1).collect();
    scored.retain(|(score, c, _)| *score != 40 || !ones.contains(c));
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut by_column: BTreeMap<usize, usize> = BTreeMap::new();
    let mut by_slot: BTreeMap<usize, usize> = BTreeMap::new();
    for (_, c, s) in scored {
        if by_column.contains_key(&c) || by_slot.contains_key(&s) {
            continue;
        }
        by_column.insert(c, s);
        by_slot.insert(s, c);
    }
    if let Some(t) = ontology.object_types.get(ty) {
        let title = slots.iter().position(|s| s.name == t.title && s.ty == "string");
        let needed = title.is_some_and(|s| {
            let slot = &slots[s];
            if slot.taken { t.actions[action].params[slot.name].required } else { t.properties[slot.name].required }
        });
        if let Some(s) = title.filter(|s| needed && !by_slot.contains_key(s)) {
            let naming = columns.iter().position(|c| c.kind == "string" && matches!(meant(&c.name), Some(("company" | "name", true))));
            if let Some(c) = naming {
                if let Some(old) = by_column.insert(c, s) {
                    by_slot.remove(&old);
                }
                by_slot.insert(s, c);
            }
        }
    }
    by_column.into_iter().map(|(c, s)| Fill { column: columns[c].name.clone(), field: slots[s].name.to_string(), taken: slots[s].taken }).collect()
}
