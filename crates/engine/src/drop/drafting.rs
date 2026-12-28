//! A new type drafted from a file, or new fields for one there is, which a model may word.

use super::*;
use crate::actors::Actor;
use crate::engine::{Engine, Refusal};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long the drafting model's wording of a file is kept: planning a file and then drafting its type ask the model
/// the same, and a hosted one can take half a minute to answer.
const WORDED_FOR: Duration = Duration::from_secs(600);

/// The most wordings kept at once.
const MOST_WORDED: usize = 16;

/// What the drafting model said, by who asked, which model, and exactly what it was sent. Only the same person sending
/// the same columns to the same model gets it back, so it says nothing they wouldn't have been told again.
static WORDED: Mutex<Vec<(Instant, String, Value)>> = Mutex::new(Vec::new());

pub(super) fn worded(key: &str) -> Option<Value> {
    let mut kept = WORDED.lock().ok()?;
    kept.retain(|(at, _, _)| at.elapsed() < WORDED_FOR);
    kept.iter().find(|(_, k, _)| k == key).map(|(_, _, said)| said.clone())
}

pub(super) fn keep_worded(key: String, said: &Value) {
    let Ok(mut kept) = WORDED.lock() else { return };
    kept.retain(|(at, k, _)| at.elapsed() < WORDED_FOR && *k != key);
    if kept.len() >= MOST_WORDED {
        kept.remove(0);
    }
    kept.push((Instant::now(), key, said.clone()));
}

/// The JSON object in a model's answer, which may come wrapped in words or a code fence.
pub(crate) fn json_in(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(text.get(start..=end)?).ok().filter(Value::is_object)
}

/// A type's name from what a person typed, as each word capitalized: "open lead" is `OpenLead`, and so is `OpenLead`.
/// Words that can't be written in Latin letters give a neutral name, and stay what people read (`type_label`).
pub fn pascal(text: &str) -> String {
    let text = crate::text::clean(text.trim());
    if crate::text::cant_be_latin(&text) {
        return format!("Record{}", neutral(&text));
    }
    // Each word starts with a capital, and the capitals typed inside one stay, so "sales lead" and "SalesLead" are both
    // `SalesLead`.
    let mut out = String::new();
    for word in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let mut starts = true;
        for c in word.chars() {
            let written = if c.is_ascii() { c.to_string() } else { crate::text::romanised(&c.to_string()) };
            let mut letters = written.chars().filter(char::is_ascii_alphanumeric);
            if (starts || (c.is_uppercase() && !c.is_ascii() && word.chars().any(char::is_lowercase)))
                && let Some(first) = letters.next()
            {
                out.push(first.to_ascii_uppercase());
                starts = false;
            }
            out.extend(letters);
        }
    }
    out
}

/// A field as the person left it in the draft: its column, its name in words, its kind, and for a link, its type.
pub(super) struct Given {
    column: String,
    name: String,
    label: String,
    kind: String,
    to: Option<String>,
    choices: Vec<String>,
    meaning: Option<String>,
    title: bool,
    /// What people read, kept as the field's alias when its name can't say it.
    alias: Option<String>,
}

/// The aliases a type's members have, in lower case, since one may point at only one of them.
fn aliases_of(engine: &Engine<'_>, ty: &str) -> BTreeSet<String> {
    let Some(t) = engine.compiled.ontology.object_types.get(ty) else { return BTreeSet::new() };
    let members = t.properties.values().map(|p| &p.aliases).chain(t.links.values().map(|l| &l.aliases)).chain(t.functions.values().map(|f| &f.aliases));
    let rest = t.rules.values().map(|r| &r.aliases).chain(t.actions.values().map(|a| &a.aliases));
    members.chain(rest).flatten().map(|a| a.to_lowercase()).collect()
}

pub(super) fn given_fields(fields: &Value, members: &BTreeSet<String>, mut aliases: BTreeSet<String>) -> Result<Vec<Given>, Refusal> {
    let list = fields.as_array().ok_or_else(|| refused("bad_fields", "Say which fields to add.", "Give `fields`, each with the `column` it comes from and its `kind`."))?;
    let mut taken = members.clone();
    let mut out = Vec::new();
    for f in list {
        let column = f["column"].as_str().unwrap_or_default().to_string();
        let kind = f["kind"].as_str().unwrap_or("string").to_string();
        if kind == "none" {
            continue;
        }
        if !KINDS.contains(&kind.as_str()) && kind != "link" {
            return Err(refused("bad_kind", format!("`{kind}` isn't a kind of field."), format!("Give one of: {}, or link.", KINDS.join(", "))));
        }
        let label = f["label"].as_str().map(str::trim).filter(|l| !l.is_empty()).unwrap_or(column.trim());
        let label = crate::text::clean(label);
        let mut name = field_name(&label);
        while !taken.insert(name.clone()) {
            name.push_str("_2");
        }
        let choices: Vec<String> = f["choices"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        if kind == "enum" && choices.iter().map(|c| value_name(c)).collect::<BTreeSet<_>>().len() != choices.len() {
            return Err(refused("bad_choices", format!("{label} is one of a list, but its values aren't."), "Make it text instead."));
        }
        if kind == "enum" && (choices.is_empty() || choices.iter().any(|c| !value_name(c).starts_with(|ch: char| ch.is_ascii_alphabetic()))) {
            return Err(refused("bad_choices", format!("{label} is one of a list, but its values can't be named."), "Make it text instead."));
        }
        let to = f["to"].as_str().map(str::to_string);
        if kind == "link" && to.is_none() {
            return Err(refused("bad_link", format!("Say which type {label} links to."), "Give `to`, a type you may read."));
        }
        let meaning = f["meaning"].as_str().map(str::trim).filter(|m| !m.is_empty() && m.chars().count() <= 300).map(str::to_string);
        let alias = Some(label.clone()).filter(|l| words(&name).to_lowercase() != l.to_lowercase() && aliases.insert(l.to_lowercase()));
        out.push(Given { column, name, label, kind, to, choices, meaning, title: f["title"].as_bool().unwrap_or(false), alias });
    }
    if out.is_empty() {
        return Err(refused("no_fields", "There's no field to add.", "Keep at least one of the file's columns."));
    }
    Ok(out)
}

/// A field's property, as the ontology writes it.
pub(super) fn property(g: &Given, owner: &str) -> Value {
    let (ty, search) = match g.kind.as_str() {
        "email" => ("string", Some("exact")),
        other => (other, None),
    };
    let meaning = g.meaning.clone().unwrap_or_else(|| format!("The {}'s {}.", words(&snake(&split_camel(owner))).to_lowercase(), g.label.to_lowercase()));
    let mut p = json!({ "type": ty, "meaning": meaning });
    if let Some(alias) = &g.alias {
        p["aliases"] = json!([alias]);
    }
    if let Some(s) = search {
        p["search"] = json!(s);
    }
    if g.kind == "enum" {
        let values: Map<String, Value> = g.choices.iter().map(|c| (value_name(c), json!(format!("{c}.")))).collect();
        p["values"] = Value::Object(values);
        // The words people wrote, where the values' names can't say them.
        let said: Vec<String> = g.choices.iter().filter(|c| words(&value_name(c)).to_lowercase() != c.to_lowercase()).map(|c| format!("{c} ({})", value_name(c))).collect();
        if !said.is_empty() {
            p["meaning"] = json!(format!("{}{VALUES_SAID}{}.", p["meaning"].as_str().unwrap_or_default(), said.join(", ")));
        }
    }
    // What says who a person is, or how to reach them, is blanked when they're erased (GDPR), so it's marked.
    let about_a_person = |text: &str| {
        matches!(meant(text), Some(("email" | "phone" | "fax" | "birthday" | "address" | "street" | "first_name" | "last_name", _))) || ["phone", "telef", "mobil", "handy"].iter().any(|w| text.to_lowercase().contains(w))
    };
    let personal = g.kind == "email" || about_a_person(&g.label) || about_a_person(&g.column);
    if personal {
        p["personal"] = json!(true);
    }
    p
}

/// The same field as an action's parameter.
fn param(g: &Given, p: &Value, required: bool) -> Value {
    let mut out = json!({ "type": p["type"], "required": required, "meaning": p["meaning"] });
    if g.kind == "enum" {
        out["values"] = json!(g.choices.iter().map(|c| value_name(c)).collect::<Vec<_>>());
    }
    out
}

/// Every name a type's members use, which a new one mustn't, and the inverses other types' links give it.
fn members_of(engine: &Engine<'_>, ty: &str) -> BTreeSet<String> {
    let ontology = &engine.compiled.ontology;
    let mut out = BTreeSet::new();
    if let Some(t) = ontology.object_types.get(ty) {
        out.extend(t.properties.keys().cloned());
        out.extend(t.links.keys().cloned());
        out.extend(t.functions.keys().cloned());
        out.extend(t.rules.keys().cloned());
        out.extend(t.actions.keys().cloned());
    }
    for other in ontology.object_types.values() {
        out.extend(other.links.values().filter(|l| l.to == ty).map(|l| l.inverse.clone()));
    }
    out.extend(RESERVED.iter().map(|r| r.to_string()));
    out
}

/// A new type from a dropped file, as the person left Sepia's draft, written out for a change that adds it: its name,
/// its definition as `add_types` takes it, and which column fills each of its create action's parameters. Who may read
/// it is the level they chose, written into the type before anyone approves it.
pub fn new_type(engine: &Engine<'_>, actor: &Actor, given: &Value) -> Result<(String, String, Value), Refusal> {
    let typed = crate::text::clean(given["type"].as_str().unwrap_or_default().trim());
    let ty = pascal(&typed);
    if ty.is_empty() || !ty.starts_with(|c: char| c.is_ascii_alphabetic()) || ty.len() > 60 {
        return Err(refused("bad_type", "Give the new type a name in words, starting with a letter.", "Such as Lead."));
    }
    if engine.compiled.ontology.object_types.contains_key(&ty) || ty == "Document" {
        return Err(refused("type_exists", format!("There's already a type called {ty}."), format!("Give the new one another name, or bring the file into {ty}.")));
    }
    let levels = engine.levels_for(actor);
    let level = given["level"].as_str().unwrap_or_default();
    if !levels.iter().any(|l| l == level) {
        return Err(refused("bad_level", format!("`{level}` isn't a level you can give a type."), format!("Choose one of: {}.", levels.join(", "))));
    }
    let fields = given_fields(&given["fields"], &RESERVED.iter().map(|r| r.to_string()).collect(), BTreeSet::new())?;
    for g in fields.iter().filter(|g| g.kind == "link") {
        let to = g.to.as_deref().unwrap_or_default();
        if !engine.can_read_type(actor, to) {
            return Err(refused("unknown_type", format!("There's no type `{to}` that you can read."), "Link to a type you may read, or keep the column as text."));
        }
    }
    let title = fields
        .iter()
        .find(|g| g.title && matches!(g.kind.as_str(), "string" | "email"))
        .or_else(|| fields.iter().find(|g| g.kind == "string"))
        .or_else(|| fields.iter().find(|g| g.kind == "email"))
        .ok_or_else(|| refused("needs_a_title", "A new type needs a field of text that names each record, such as a name.", "Make one of its fields text."))?;
    // What people read, when the type's name can't say it: an alias, which no other type may have.
    let taken = |alias: &str| engine.compiled.model["catalog"].as_array().into_iter().flatten().any(|e| e["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(alias)) || e["aliases"].as_array().into_iter().flatten().any(|a| a.as_str().is_some_and(|a| a.to_lowercase() == alias.to_lowercase())));
    // A draft sent back as it came gives the name and its label apart.
    let label = crate::text::clean(given["label"].as_str().unwrap_or_default().trim());
    let typed = if typed.is_ascii() && type_label(&ty, std::slice::from_ref(&label)).is_some() { label } else { typed };
    let alias = Some(typed).filter(|t| !t.is_ascii() && !taken(t));
    let one = alias.clone().unwrap_or_else(|| words(&snake(&split_camel(&ty)))).to_lowercase();
    let meaning = given["meaning"].as_str().map(str::trim).filter(|m| !m.is_empty() && m.chars().count() <= 300).map(str::to_string).unwrap_or_else(|| format!("A {one} the firm keeps track of in Sepia."));

    let (mut properties, mut links, mut new_params, mut edit_params) = (Map::new(), Map::new(), Map::new(), Map::new());
    let (mut set, mut link_set, mut edit_set, mut columns) = (Map::new(), Map::new(), Map::new(), Map::new());
    for g in &fields {
        columns.insert(g.name.clone(), json!(g.column));
        if g.kind == "link" {
            let to = g.to.clone().unwrap_or_default();
            let taken = members_of(engine, &to);
            let mut inverse = snake(&plural_words(&ty));
            if taken.contains(&inverse) {
                inverse = format!("{inverse}_by_{}", g.name);
            }
            while taken.contains(&inverse) {
                inverse.push_str("_2");
            }
            let to_words = words(&snake(&split_camel(&to))).to_lowercase();
            let link_meaning = g.meaning.clone().unwrap_or_else(|| format!("The {to_words} the {one} names in {}.", g.label));
            let mut link = json!({ "to": to, "cardinality": "one", "inverse": inverse, "meaning": link_meaning });
            if let Some(alias) = &g.alias {
                link["aliases"] = json!([alias]);
            }
            links.insert(g.name.clone(), link);
            new_params.insert(g.name.clone(), json!({ "type": to, "required": false, "meaning": link_meaning }));
            link_set.insert(g.name.clone(), json!(format!("params.{}", g.name)));
            continue;
        }
        let mut p = property(g, &ty);
        let is_title = g.name == title.name;
        if is_title {
            p["required"] = json!(true);
            p["search"] = json!("semantic");
        }
        new_params.insert(g.name.clone(), param(g, &p, is_title));
        edit_params.insert(g.name.clone(), param(g, &p, false));
        set.insert(g.name.clone(), json!(format!("params.{}", g.name)));
        edit_set.insert(g.name.clone(), json!(format!("params.{n} != null ? params.{n} : {n}", n = g.name)));
        properties.insert(g.name.clone(), p);
    }
    let key_properties: Vec<String> = fields.iter().filter(|g| g.name != title.name && !matches!(g.kind.as_str(), "link" | "text")).take(4).map(|g| g.name.clone()).collect();
    let mut create = json!({ "create": ty, "set": set });
    if !link_set.is_empty() {
        create["link"] = Value::Object(link_set);
    }
    let mut definition = json!({
        "meaning": meaning,
        "title": title.name,
        "key_properties": key_properties,
        "properties": properties,
        "actions": {
            "new": {
                "meaning": format!("Start keeping track of a {one}."),
                "use_when": format!("There's a {one} to keep track of."),
                "context": [],
                "target": "none",
                "params": new_params,
                "effects": [create],
                "undo": "irreversible",
            },
            "edit": {
                "meaning": format!("Change a {one}. What isn't given stays as it is."),
                "use_when": format!("What we know about a {one} has changed."),
                "context": [title.name],
                "params": edit_params,
                "effects": [{ "set": edit_set }],
                "undo": "irreversible",
            },
        },
        "security": {
            "read": { "level": level },
            "actions": { "new": { "run": { "level": level }, "eyes": 0 }, "edit": { "run": { "level": level }, "eyes": 0 } },
        },
    });
    if let Some(alias) = alias {
        definition["aliases"] = json!([alias]);
    }
    if !links.is_empty() {
        definition["links"] = Value::Object(links);
    }
    // JSON is YAML too, so the change takes the type as it's written here.
    let add = json!({ ty.clone(): definition }).to_string();
    Ok((ty, add, Value::Object(columns)))
}

/// New fields for a type a file is going into, as the worker's `--add-fields` takes them: each a property of the type
/// and an optional parameter of its create action, which sets it, so importing can fill it. Only someone who may read
/// the type and run that action is let add them, and only kinds that hold a value, not links.
///
/// A field the type has already, but its create action doesn't take, such as a lead's stage, is given as `field` (PR
/// 132): the action takes it as an optional parameter, and sets it from it when it's given and as it did before when it
/// isn't, so a file can fill it and nothing else changes.
pub fn new_fields(engine: &Engine<'_>, actor: &Actor, given: &Value) -> Result<(String, Value, Value), Refusal> {
    let list = given["fields"].as_array().cloned().unwrap_or_default();
    let (had, fresh): (Vec<Value>, Vec<Value>) = list.into_iter().partition(|f| f.get("field").is_some_and(|x| !x.is_null()));
    if had.is_empty() {
        return add_new_fields(engine, actor, given);
    }
    let mut only_fresh = given.clone();
    only_fresh["fields"] = json!(fresh);
    let (ty, mut add, mut columns) = if fresh.is_empty() {
        let (ty, action) = may_add_fields(engine, actor, given)?;
        (ty.clone(), json!({ "type": ty, "action": action, "properties": {}, "params": {}, "set": {} }), json!({}))
    } else {
        add_new_fields(engine, actor, &only_fresh)?
    };
    let action_name = add["action"].as_str().unwrap_or_default().to_string();
    let t = &engine.compiled.ontology.object_types[&ty];
    let action = &t.actions[&action_name];
    let before = action.effects.iter().find_map(|e| match e {
        sepia_ontology::model::Effect::Create { ty: made, set, .. } if *made == ty => Some(set),
        _ => None,
    });
    for f in &had {
        let field = f["field"].as_str().unwrap_or_default();
        let column = f["column"].as_str().unwrap_or_default();
        let Some(p) = t.properties.get(field) else {
            return Err(refused("unknown_field", format!("{ty} has no field `{field}`."), "Give one of its fields, or add the column as a new field."));
        };
        if action.params.contains_key(field) {
            return Err(refused("already_taken", format!("`{action_name}` takes {field} already."), "Map the column to it, and import."));
        }
        if !READ_INTO.contains(&p.ty.as_str()) {
            return Err(refused("bad_kind", format!("{} can't be filled from a file.", words(field)), "Leave the column out, and fill it in Sepia afterwards."));
        }
        let mut param = json!({ "type": p.ty, "required": false, "meaning": p.meaning });
        if p.ty == "enum" {
            param["values"] = json!(p.values);
        }
        let set = match before.and_then(|s| s.get(field)) {
            Some(old) => format!("params.{field} != null ? params.{field} : ({old})"),
            None => format!("params.{field}"),
        };
        add["params"][field] = param;
        add["set"][field] = json!(set);
        columns[field] = json!(column);
    }
    Ok((ty, add, columns))
}

/// The type and its create action fields may be added for, if the person may add them.
fn may_add_fields(engine: &Engine<'_>, actor: &Actor, given: &Value) -> Result<(String, String), Refusal> {
    let ty = given["type"].as_str().unwrap_or_default().to_string();
    if !engine.can_read_type(actor, &ty) {
        return Err(refused("unknown_type", format!("There's no type `{ty}` that you can read."), "Give one of the types the import lists without a file."));
    }
    if !engine.owned.contains(&ty) {
        return Err(refused("not_owned", format!("{ty} is filled from a source, so fields can't be added to it from a file."), "Add the column to the source instead."));
    }
    let action = given["action"].as_str().unwrap_or_default().to_string();
    if !engine.importable(actor).iter().any(|(t, a)| *t == ty && *a == action) {
        return Err(refused("cant_make", format!("You can't make a {ty} with `{action}`, so fields can't be added to it."), "Give the type's create action that you may run."));
    }
    Ok((ty, action))
}

/// Fields the type doesn't have yet, from columns, as [`new_fields`] adds them.
fn add_new_fields(engine: &Engine<'_>, actor: &Actor, given: &Value) -> Result<(String, Value, Value), Refusal> {
    let (ty, action) = may_add_fields(engine, actor, given)?;
    let fields = given_fields(&given["fields"], &members_of(engine, &ty), aliases_of(engine, &ty))?;
    if fields.iter().any(|g| g.kind == "link") {
        return Err(refused("bad_kind", "A link can't be added from a file yet.", "Add it as text, or prompt a change for the link."));
    }
    let (mut properties, mut params, mut set, mut columns) = (Map::new(), Map::new(), Map::new(), Map::new());
    for g in &fields {
        let p = property(g, &ty);
        params.insert(g.name.clone(), param(g, &p, false));
        set.insert(g.name.clone(), json!(format!("params.{}", g.name)));
        properties.insert(g.name.clone(), p);
        columns.insert(g.name.clone(), json!(g.column));
    }
    let add = json!({ "type": ty, "action": action, "properties": properties, "params": params, "set": set });
    Ok((ty, add, Value::Object(columns)))
}
