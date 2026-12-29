//! Which types a file fits, and which column fills which of a type's fields.

use super::*;
use crate::actors::Actor;
use crate::engine::{Engine, Refusal};
use crate::import::{Reading, is_nothing, squashed};
use crate::lexicon::{self, Part};
use crate::sheets::Table;
use sepia_gateway::Purpose;
use sepia_ontology::check::Need;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

// --- Which column fills which field -----------------------------------------------------------------------

/// The kinds of field a cell can be read into.
pub(super) const READ_INTO: [&str; 9] = ["string", "text", "enum", "integer", "decimal", "boolean", "date", "timestamp", "money"];

/// A field of a type a file's column may fill: a parameter of its create action, or a field the action doesn't take
/// yet, which a change can let it take (`new_fields`).
struct Slot<'a> {
    name: &'a str,
    ty: &'a str,
    record: bool,
    aliases: &'a [String],
    meaning: &'a str,
    values: &'a [String],
    taken: bool,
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
fn kind_fits(column: &Column, ty: &str, record: bool) -> bool {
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
fn slots<'a>(ontology: &'a sepia_ontology::model::Ontology, ty: &str, action: &str) -> Vec<Slot<'a>> {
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

/// The most different values of a column whose meaning is looked for among a field's values.
const MOST_VALUES: usize = 50;

/// What each of a column's values means among a field's values, as [`value_meant`] finds it, or nothing.
pub(crate) fn value_map(table: &Table, column: &str, allowed: &[String]) -> BTreeMap<String, Option<String>> {
    distinct_values(table, column, MOST_VALUES).into_iter().filter(|v| allowed.contains(v) || !is_nothing(v, "enum", false)).map(|v| {
        let meant = value_meant(&v, allowed);
        (v, meant)
    }).collect()
}

/// What a model is asked, to fill what Sepia couldn't match in a file: the type, its fields no column fills, with the
/// values a list allows, and the columns that fill none, by their names and shapes. A column's name and a field's are
/// the model's words, not the firm's data. The values of the file's lists that mean none of a field's go only when
/// `may_see_values`, since a cell is the firm's data.
pub fn asked_to_fill(ty: &str, meaning: &str, fields: &[Value], columns: &[&Column], gaps: &BTreeMap<String, Vec<String>>, may_see_values: bool) -> Value {
    let mut asked = json!({ "type": ty, "meaning": meaning, "fields": fields, "columns": columns.iter().map(|c| c.for_a_model()).collect::<Vec<_>>() });
    if may_see_values && !gaps.is_empty() {
        asked["values"] = json!(gaps);
    }
    asked
}

/// What a file fills of a type, as Sepia and the model set for modelling matched it.
pub(crate) struct Matched {
    pub fills: Vec<Fill>,
    /// For each field of a list a column fills, what each of the column's values means among its values, or nothing.
    pub values: BTreeMap<String, BTreeMap<String, Option<String>>>,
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

/// What a new field from a column is called: the model's words where the lists know the column's in English or German,
/// and the header as it's written otherwise.
fn label_for(column: &str) -> String {
    let name = clean_name(column);
    if name == field_name(column) && words(&name).to_lowercase() != column.trim().to_lowercase() { column.trim().to_string() } else { words(&name) }
}

/// A field for a column that fills none, as the person is offered it: its name in the model's words, and its kind.
pub fn offered(column: &Column) -> Value {
    json!({ "column": column.name, "label": label_for(&column.name), "kind": column.kind, "choices": column.choices })
}

impl Engine<'_> {
    /// The types a file fits among those the person may import into: each with its create action and how many of the
    /// file's columns fill its fields, as [`fills`] matches them, best first. A type fits when at least half of the
    /// columns match, or its title's and two more do, and at least two do unless the file has only one: a name and one
    /// other column in a file of many say nothing of what it holds, as a list of patients has a name and a price. A
    /// file named for a type, such as `leads_2026-12-21.csv`, `Interessenten.xlsx` or one of its aliases, fits it
    /// first, even when no column matches: the person says which column is which.
    pub(crate) fn fits(&self, importable: &[(String, String)], columns: &[Column], file: &str) -> Vec<Value> {
        let mut out: Vec<(usize, Value)> = Vec::new();
        for (ty, action_name) in importable {
            let t = &self.compiled.ontology.object_types[ty];
            let matched = fills(&self.compiled.ontology, ty, action_name, columns);
            let titled = matched.iter().any(|f| f.field == t.title);
            let by_name = named_for(file, ty, &t.aliases);
            let headers = columns;
            let enough = if headers.len() == 1 { matched.len() == 1 } else { matched.len() >= 2 && ((titled && matched.len() >= 3) || matched.len() * 2 >= headers.len()) };
            if enough || by_name {
                let score = matched.len() + if by_name { 1000 } else { 0 } + if titled { 1 } else { 0 };
                out.push((score, json!({ "type": ty, "action": action_name, "matched": matched.len() })));
            }
        }
        out.sort_by(|a, b| b.0.cmp(&a.0));
        out.into_iter().map(|(_, v)| v).collect()
    }

    /// The levels a person may give a type they make: none above their own, so they can read what they import.
    pub(super) fn levels_for(&self, actor: &Actor) -> Vec<String> {
        self.compiled.ontology.levels.iter().take(actor.clearance.level + 1).cloned().collect()
    }

    /// Sepia's draft of a new type for a file, as the person dropping it may see it. `may_word` is whether the model
    /// set for drafting may be asked at all: a spreadsheet's column names may go to it, and a PDF's labels only when
    /// it's cleared for the document.
    pub(crate) fn draft_type(&mut self, actor: &Actor, file: &str, table: &Table, reading: Reading<'_>, may_word: bool) -> Result<Value, Refusal> {
        let columns = profile(table, reading);
        let ty = free_name(&type_name(file), |t| self.compiled.ontology.object_types.contains_key(t));
        let levels = self.levels_for(actor);
        let level = levels.get(1).or(levels.first()).cloned().unwrap_or_default();
        // The title: the first short text that's in every row, and unique if one is.
        let texts: Vec<&Column> = columns.iter().filter(|c| c.kind == "string").collect();
        let full = |c: &&&Column| c.filled == table.rows.len();
        let title = texts
            .iter()
            .find(|c| full(c) && c.distinct == c.filled)
            .or_else(|| texts.iter().find(|c| full(c)))
            .or_else(|| texts.first())
            .map(|c| c.name.clone());
        let mut fields: Vec<Value> = Vec::new();
        let mut taken = BTreeSet::new();
        for c in &columns {
            // In the model's words where the lists know the column's, and as the file has it where they don't.
            let clean = clean_name(&c.name);
            let mut name = if taken.contains(&clean) { field_name(&c.name) } else { clean };
            while !taken.insert(name.clone()) {
                name.push_str("_2");
            }
            let label = if name == field_name(&c.name) { c.name.trim().to_string() } else { words(&name) };
            fields.push(json!({
                "column": c.name,
                "name": name,
                "label": label,
                "kind": c.kind,
                "title": title.as_deref() == Some(c.name.as_str()),
                "meaning": "",
                "examples": c.examples,
                "choices": c.choices,
                "filled": c.filled,
            }));
        }
        let suggestions = self.suggested_links(actor, table, &columns, title.as_deref())?;
        let mut link_types: Vec<String> = self.compiled.ontology.object_types.keys().filter(|t| self.can_read_type(actor, t)).cloned().collect();
        link_types.sort();
        let mut draft = json!({
            "type": ty,
            // The file's own word for it, where the type's name can't be written in its letters.
            "label": Some(called(file)).filter(|c| !c.is_ascii() && pascal(c) == ty),
            "meaning": "",
            "level": level,
            "levels": levels,
            "fields": fields,
            "suggestions": suggestions,
            "link_types": link_types,
            "worded_by": "sepia",
        });
        if may_word {
            self.word_with_a_model(actor, &columns, &mut draft);
        }
        Ok(draft)
    }

    /// Links a file's columns suggest: a column named like a type the person may read, or one whose values are titles
    /// of that type's records, as `query` finds them for the person.
    fn suggested_links(&mut self, actor: &Actor, table: &Table, columns: &[Column], title: Option<&str>) -> Result<Vec<Value>, Refusal> {
        let readable: Vec<String> = self.compiled.ontology.object_types.keys().filter(|t| self.can_read_type(actor, t)).cloned().collect();
        let candidates: Vec<&Column> = columns.iter().filter(|c| matches!(c.kind.as_str(), "string" | "enum") && Some(c.name.as_str()) != title && c.distinct >= 1).collect();
        let mut out: Vec<Value> = Vec::new();
        let mut linked: BTreeSet<String> = BTreeSet::new();
        // By name: a column called `Client` or `client_id` names a Client.
        for c in &candidates {
            let said = squashed(&c.name);
            let said = said.trim_end_matches("id").trim_end_matches("name");
            let named = readable.iter().find(|ty| {
                let t = &self.compiled.ontology.object_types[*ty];
                squashed(ty) == said || t.aliases.iter().any(|a| squashed(a) == said)
            });
            if let Some(ty) = named {
                out.push(json!({ "column": c.name, "to": ty, "by": "name" }));
                linked.insert(c.name.clone());
            }
        }
        // By value: most of the column's values are the titles of another type's records, as the person may read them.
        let by_value: Vec<(&Column, Vec<String>)> = candidates
            .iter()
            .filter(|c| !linked.contains(&c.name) && c.distinct >= 2)
            .map(|c| (*c, distinct_values(table, &c.name, MOST_LOOKED_UP)))
            .collect();
        if by_value.is_empty() {
            return Ok(out);
        }
        let mut all: Vec<String> = by_value.iter().flat_map(|(_, v)| v.iter().cloned()).collect();
        all.sort();
        all.dedup();
        let list = all.iter().map(|v| quoted(v)).collect::<Vec<_>>().join(", ");
        let mut best: BTreeMap<String, (usize, String)> = BTreeMap::new();
        for ty in readable.iter().take(MOST_TYPES_COMPARED) {
            let t = &self.compiled.ontology.object_types[ty];
            if t.properties.get(&t.title).is_none_or(|p| p.ty != "string") {
                continue;
            }
            let title = t.title.clone();
            let found = self.call(actor, "query", &json!({ "type": ty, "filter": format!("{title} in [{list}]"), "fields": [title], "limit": 200 }));
            if found.get("error").is_some() {
                continue;
            }
            let titles: BTreeSet<String> = found["records"].as_array().into_iter().flatten().filter_map(|r| r["title"].as_str().map(str::to_string)).collect();
            for (c, values) in &by_value {
                let matched = values.iter().filter(|v| titles.contains(*v)).count();
                // Most of them, and at least two, so a column of a few common words doesn't look like a link.
                if matched >= 2 && matched * 10 >= values.len() * 6 && best.get(&c.name).is_none_or(|(m, _)| matched > *m) {
                    best.insert(c.name.clone(), (matched, ty.clone()));
                }
            }
        }
        for (column, (matched, ty)) in best {
            out.push(json!({ "column": column, "to": ty, "by": "values", "matched": matched }));
        }
        Ok(out)
    }

    /// What a file fills of a type its create action makes: the columns Sepia matches itself, then, if a model is set
    /// for modelling, what it adds where Sepia found nothing, and what each value of a list means among the field's.
    pub(crate) fn matched(&mut self, actor: &Actor, ty: &str, action: &str, table: &Table, columns: &[Column]) -> Matched {
        let compiled = self.compiled;
        let ontology = &compiled.ontology;
        let mut found = fills(ontology, ty, action, columns);
        let lists = |found: &[Fill]| -> BTreeMap<String, BTreeMap<String, Option<String>>> {
            let all = slots(ontology, ty, action);
            found
                .iter()
                .filter_map(|f| all.iter().find(|s| s.name == f.field && s.ty == "enum").map(|s| (f.field.clone(), value_map(table, &f.column, s.values))))
                .collect()
        };
        let mut values = lists(&found);
        let gaps: BTreeMap<String, Vec<String>> =
            values.iter().map(|(field, map)| (field.clone(), map.iter().filter(|(_, v)| v.is_none()).map(|(k, _)| k.clone()).collect::<Vec<_>>())).filter(|(_, left)| !left.is_empty()).collect();
        let (more, said) = self.fill_with_a_model(actor, ty, action, columns, &found, &gaps);
        if !more.is_empty() {
            found.extend(more);
            for (field, map) in lists(&found) {
                values.entry(field).or_insert(map);
            }
        }
        for (field, meant) in said {
            if let Some(map) = values.get_mut(&field) {
                for (value, to) in meant {
                    if let Some(slot) = map.get_mut(&value).filter(|now| now.is_none()) {
                        *slot = Some(to);
                    }
                }
            }
        }
        Matched { fills: found, values }
    }

    /// Asks the model set for modelling, if one is set, which of the types the person may import into a file is for,
    /// when neither its name nor its columns said, such as one in a language the lists don't know. It's sent
    /// the columns' names and those types' names, and nothing else whatever it's cleared for: no cell, no meaning, and
    /// not what the file is called. Only one of those types is ever taken from what it says, and the person sees the
    /// check before anything is made. A model that fails, or says none, changes nothing.
    pub(crate) fn type_with_a_model(&mut self, actor: &Actor, importable: &[(String, String)], columns: &[Column]) -> Option<Value> {
        let headers: Vec<&str> = columns.iter().filter(|c| c.filled > 0).map(|c| c.name.as_str()).collect();
        let types: BTreeSet<&str> = importable.iter().map(|(ty, _)| ty.as_str()).collect();
        if headers.is_empty() || types.is_empty() {
            return None;
        }
        let levels = self.compiled.ontology.levels.clone();
        let endpoint = sepia_gateway::for_job(&mut self.client, &levels, "modelling").ok().flatten()?;
        let messages = vec![
            json!({ "role": "system", "content": "You help a firm bring a spreadsheet into Sepia. You're given its columns' names, in any language, and the names of the types of record it could become. Say which one type each of its rows is, going by all the columns together, and say none when no type clearly is. Answer with JSON only: {\"type\": \"<one of the types>\"} or {\"type\": null}." }),
            json!({ "role": "user", "content": json!({ "columns": headers, "types": types }).to_string() }),
        ];
        let purpose = Purpose { job: "modelling".to_string(), actor_id: Some(actor.id.clone()), session_id: None, level_cap: Some(endpoint.highest_level as i32) };
        let key = format!("type\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}", actor.id, endpoint.name, endpoint.url, endpoint.model, json!(messages));
        let said = match worded(&key) {
            Some(said) => said,
            None => {
                let reply = crate::llm::chat(&mut self.client, &purpose, &endpoint, &messages, &[]).ok()?;
                let said = reply.content.as_deref().and_then(json_in)?;
                keep_worded(key, &said);
                said
            }
        };
        let (ty, action) = importable.iter().find(|(ty, _)| said["type"] == ty.as_str())?;
        Some(json!({ "type": ty, "action": action, "matched": 0, "by": "model" }))
    }

    /// Asks the model set for modelling, if one is set, which of the file's columns Sepia matched to nothing fill which
    /// of the fields nothing fills, and, only when it's cleared for all the person is, what the values of a list Sepia
    /// found no meaning for mean. What it says is checked: a column only to a field its cells can be read into, a
    /// value only to one the field allows. A model that fails or answers badly changes nothing.
    fn fill_with_a_model(&mut self, actor: &Actor, ty: &str, action: &str, columns: &[Column], found: &[Fill], gaps: &BTreeMap<String, Vec<String>>) -> (Vec<Fill>, BTreeMap<String, BTreeMap<String, String>>) {
        let nothing = (Vec::new(), BTreeMap::new());
        let compiled = self.compiled;
        let all = slots(&compiled.ontology, ty, action);
        let free: Vec<&Slot<'_>> = all.iter().filter(|s| !found.iter().any(|f| f.field == s.name)).collect();
        let left: Vec<&Column> = columns.iter().filter(|c| c.kind != "none" && c.filled > 0 && !found.iter().any(|f| f.column == c.name)).collect();
        let columns_to_ask = !free.is_empty() && !left.is_empty();
        if !columns_to_ask && gaps.is_empty() {
            return nothing;
        }
        let levels = compiled.ontology.levels.clone();
        let Ok(Some(endpoint)) = sepia_gateway::for_job(&mut self.client, &levels, "modelling") else { return nothing };
        let cleared = Need { level: endpoint.highest_level, compartments: endpoint.compartments.iter().cloned().collect() };
        let may_see_values = cleared.covers(&actor.clearance);
        if !columns_to_ask && !may_see_values {
            return nothing;
        }
        let fields: Vec<Value> = all
            .iter()
            .filter(|s| free.iter().any(|f| f.name == s.name) || gaps.contains_key(s.name))
            .map(|s| {
                let mut one = json!({ "field": s.name, "kind": if s.record { "record" } else { s.ty }, "meaning": s.meaning });
                if s.ty == "enum" {
                    one["values"] = json!(s.values);
                }
                one
            })
            .collect();
        let t = &compiled.ontology.object_types[ty];
        let no_columns: Vec<&Column> = Vec::new();
        let asked = asked_to_fill(ty, &t.meaning, &fields, if columns_to_ask { &left } else { &no_columns }, gaps, may_see_values);
        let messages = vec![
            json!({ "role": "system", "content": "You help a firm bring a spreadsheet into Sepia, as records of a type. Some of its columns weren't matched to the type's fields. Match a column to a field only when it holds the same thing, in any language, and leave it out when unsure. If you're given values from the file, say for each which of its field's values it means, and leave out any that mean none clearly. Answer with JSON only: {\"columns\": {\"<column>\": \"<field>\"}, \"values\": {\"<field>\": {\"<value from the file>\": \"<one of the field's values>\"}}}." }),
            json!({ "role": "user", "content": asked.to_string() }),
        ];
        let purpose = Purpose { job: "modelling".to_string(), actor_id: Some(actor.id.clone()), session_id: None, level_cap: Some(endpoint.highest_level as i32) };
        let key = format!("fill\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}", actor.id, endpoint.name, endpoint.url, endpoint.model, json!(messages));
        let said = match worded(&key) {
            Some(said) => said,
            None => {
                let Ok(reply) = crate::llm::chat(&mut self.client, &purpose, &endpoint, &messages, &[]) else { return nothing };
                let Some(said) = reply.content.as_deref().and_then(json_in) else { return nothing };
                keep_worded(key, &said);
                said
            }
        };
        let mut more: Vec<Fill> = Vec::new();
        if columns_to_ask {
            for (column, field) in said["columns"].as_object().into_iter().flatten() {
                let (Some(c), Some(field)) = (left.iter().find(|c| c.name == *column), field.as_str()) else { continue };
                let Some(slot) = free.iter().find(|s| s.name == field) else { continue };
                if kind_fits(c, slot.ty, slot.record) && !more.iter().any(|f| f.field == field || f.column == c.name) {
                    more.push(Fill { column: c.name.clone(), field: field.to_string(), taken: slot.taken });
                }
            }
        }
        let mut values: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        if may_see_values {
            for (field, meant) in said["values"].as_object().into_iter().flatten() {
                let (Some(asked), Some(slot)) = (gaps.get(field), all.iter().find(|s| s.name == field)) else { continue };
                for (value, to) in meant.as_object().into_iter().flatten() {
                    if let Some(to) = to.as_str().filter(|to| slot.values.iter().any(|v| v == to)).filter(|_| asked.contains(value)) {
                        values.entry(field.clone()).or_default().insert(value.clone(), to.to_string());
                    }
                }
            }
        }
        (more, values)
    }

    /// Asks the model set for drafting to word the type and its fields, if one is set. It's sent each column's name
    /// and shape, and values only when it's cleared for all the person is. What it says only replaces the words: the
    /// kinds, the links and who may read the type stay Sepia's, as the cells said them. A model that fails or answers
    /// badly changes nothing.
    fn word_with_a_model(&mut self, actor: &Actor, columns: &[Column], draft: &mut Value) {
        let levels = self.compiled.ontology.levels.clone();
        let Ok(Some(endpoint)) = sepia_gateway::for_job(&mut self.client, &levels, "modelling") else { return };
        let cleared = Need { level: endpoint.highest_level, compartments: endpoint.compartments.iter().cloned().collect() };
        let may_see_values = cleared.covers(&actor.clearance);
        let described: Vec<Value> = columns
            .iter()
            .filter(|c| c.kind != "none")
            .map(|c| {
                let mut one = c.for_a_model();
                if may_see_values {
                    one["examples"] = json!(c.examples);
                }
                one
            })
            .collect();
        let asked = json!({ "type": draft["type"], "columns": described });
        let messages = vec![
            json!({ "role": "system", "content": "You help a firm keep its records in Sepia. A spreadsheet's columns are becoming a new type of record. Say in plain English what one record of the type is, and what each column holds, each in one short sentence. Give each column a short label in words. Answer with JSON only: {\"meaning\": \"...\", \"fields\": {\"<column>\": {\"label\": \"...\", \"meaning\": \"...\"}}}." }),
            json!({ "role": "user", "content": asked.to_string() }),
        ];
        let purpose = Purpose { job: "modelling".to_string(), actor_id: Some(actor.id.clone()), session_id: None, level_cap: Some(endpoint.highest_level as i32) };
        let key = format!("{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}", actor.id, endpoint.name, endpoint.url, endpoint.model, json!(messages));
        let said = match worded(&key) {
            Some(said) => said,
            None => {
                let Ok(reply) = crate::llm::chat(&mut self.client, &purpose, &endpoint, &messages, &[]) else { return };
                let Some(said) = reply.content.as_deref().and_then(json_in) else { return };
                keep_worded(key, &said);
                said
            }
        };
        let plain = |v: &Value, most: usize| v.as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= most && !s.contains(['\n', '`'])).map(str::to_string);
        let mut worded = false;
        if let Some(meaning) = plain(&said["meaning"], 300) {
            draft["meaning"] = json!(meaning);
            worded = true;
        }
        for field in draft["fields"].as_array_mut().into_iter().flatten() {
            let column = field["column"].as_str().unwrap_or_default().to_string();
            let given = &said["fields"][&column];
            if let Some(meaning) = plain(&given["meaning"], 300) {
                field["meaning"] = json!(meaning);
                worded = true;
            }
            // A header in the firm's own language stays as they wrote it: only one the lists read as English, or a
            // code, is worded.
            let theirs = !column.is_ascii() || lexicon::find(Part::Fields, &column, true).is_some();
            if let Some(label) = plain(&given["label"], 60).filter(|l| !theirs && !field_name(l).is_empty()) {
                field["label"] = json!(label);
            }
        }
        if worded {
            draft["worded_by"] = json!("model");
        }
    }
}
