//! Installing an app into the live model and taking it out again: how each of its types joins the firm's, the names
//! that follow a renamed type, and the sources, bindings, profiles, capabilities and transforms it brings.

use super::{Pack, check_pack, get, is_a_plain_name, is_a_type_name, plural, snake, strings, yaml_string};
use serde_json::{Value, json};
use serde_norway::{Mapping, Value as Yaml};
use std::collections::{BTreeMap, BTreeSet};

/// Where a pack's text is prose for people, so a renamed type doesn't change it.
// A template is a file in the pack, named as the pack names it, so it doesn't follow a renamed type.
const PROSE: [&str; 9] = ["meaning", "use_when", "aliases", "question", "values", "label", "summary", "task", "template"];
/// The parts of a type that share one set of names.
const MEMBERS: [&str; 5] = ["properties", "links", "functions", "rules", "actions"];

/// What installing a pack makes: the model's new ontology, bindings and profiles, and what the install did, kept with
/// the published model so the app's screens and uninstalling can find it.
#[derive(Debug)]
pub struct Installed {
    pub ontology: String,
    pub bindings: String,
    /// The profiles the model has with the pack's added, by system.
    pub connectors: Vec<(String, String)>,
    pub record: Value,
}

/// A pack's `transforms.yaml` steps added to the model's, or the model's as they are when it has none. A step can't
/// take a name the model's steps have.
pub fn install_transforms(live: Option<&str>, pack: &Pack) -> Result<Option<String>, String> {
    let Some(theirs) = &pack.transforms else { return Ok(live.map(str::to_string)) };
    let steps = |text: &str| -> Result<Vec<Yaml>, String> {
        let doc: Yaml = serde_norway::from_str(text).map_err(|e| format!("transforms.yaml isn't YAML: {e}"))?;
        Ok(get(&doc, "transforms").and_then(Yaml::as_sequence).cloned().unwrap_or_default())
    };
    let mut all = live.map(steps).transpose()?.unwrap_or_default();
    let name = |s: &Yaml| get(s, "name").and_then(Yaml::as_str).unwrap_or_default().to_ascii_lowercase();
    for step in steps(theirs)? {
        if all.iter().any(|s| name(s) == name(&step)) {
            return Err(format!("The model already has a transform step called `{}`, so {}'s can't be added. Rename the app's step, and the bindings that read it.", name(&step), pack.id));
        }
        all.push(step);
    }
    let mut doc = Mapping::new();
    doc.insert(yaml_string("transforms"), Yaml::Sequence(all));
    serde_norway::to_string(&doc).map(Some).map_err(|e| format!("The transforms can't be written: {e}"))
}

/// The model's `transforms.yaml` without the steps an app's install added, or `None` when none are left.
pub fn uninstall_transforms(live: Option<&str>, record: &Value) -> Result<Option<String>, String> {
    let added: Vec<String> = record["transforms_added"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect();
    let Some(text) = live else { return Ok(None) };
    if added.is_empty() {
        return Ok(Some(text.to_string()));
    }
    let mut doc: Yaml = serde_norway::from_str(text).map_err(|e| format!("transforms.yaml isn't YAML: {e}"))?;
    let mut left = 0;
    if let Some(list) = doc.get_mut("transforms").and_then(Yaml::as_sequence_mut) {
        list.retain(|s| !get(s, "name").and_then(Yaml::as_str).is_some_and(|n| added.contains(&n.to_ascii_lowercase())));
        left = list.len();
    }
    if left == 0 {
        return Ok(None);
    }
    serde_norway::to_string(&doc).map(Some).map_err(|e| format!("The transforms can't be written: {e}"))
}

/// Renames the pack's names in one piece of its text: a type's name and the plain names that come from it, outside
/// quotes, so `client.name` follows `Client` to `Customer` but `'client'` stays as it is.
pub(crate) fn rename_in(text: &str, names: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            out.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            } else if c == q {
                quote = None;
            }
            continue;
        }
        if c == '\'' || c == '"' {
            quote = Some(c);
            out.push(c);
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let mut word = String::from(c);
            while let Some(&n) = chars.peek() {
                if n.is_ascii_alphanumeric() || n == '_' {
                    word.push(n);
                    chars.next();
                } else {
                    break;
                }
            }
            out.push_str(names.get(&word).map(String::as_str).unwrap_or(&word));
            continue;
        }
        out.push(c);
    }
    out
}

/// Renames the pack's names everywhere in it but its prose: every name a type takes, and the names that follow it.
fn rename(y: &Yaml, names: &BTreeMap<String, String>) -> Yaml {
    match y {
        Yaml::String(s) => Yaml::String(rename_in(s, names)),
        Yaml::Sequence(items) => Yaml::Sequence(items.iter().map(|i| rename(i, names)).collect()),
        Yaml::Mapping(m) => {
            let mut out = Mapping::new();
            for (k, v) in m {
                let prose = k.as_str().is_some_and(|k| PROSE.contains(&k));
                let key = match k.as_str() {
                    Some(name) => Yaml::String(names.get(name).cloned().unwrap_or_else(|| name.to_string())),
                    None => k.clone(),
                };
                // What an effect sends another system is named by that system's operation, so only its values follow.
                let value = match (k.as_str(), v) {
                    (Some("with"), Yaml::Mapping(sent)) => Yaml::Mapping(sent.iter().map(|(name, value)| (name.clone(), rename(value, names))).collect()),
                    _ if prose => v.clone(),
                    _ => rename(v, names),
                };
                out.insert(key, value);
            }
            Yaml::Mapping(out)
        }
        other => other.clone(),
    }
}

/// Every name a type's records have: its members, and the inverses other types' links give it.
fn member_names(document: &Yaml, ty: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let types = get(document, "object_types").and_then(Yaml::as_mapping);
    if let Some(t) = types.and_then(|m| m.get(ty)) {
        for section in MEMBERS {
            names.extend(get(t, section).and_then(Yaml::as_mapping).into_iter().flatten().filter_map(|(k, _)| k.as_str()).map(str::to_string));
        }
    }
    for (_, t) in types.into_iter().flatten() {
        for (_, link) in get(t, "links").and_then(Yaml::as_mapping).into_iter().flatten() {
            if get(link, "to").and_then(Yaml::as_str) == Some(ty) {
                names.extend(get(link, "inverse").and_then(Yaml::as_str).map(str::to_string));
            }
        }
    }
    names
}

/// How one of the pack's types joins the firm's model, as the install asked.
#[derive(Debug, Default, Clone)]
struct Join {
    as_name: Option<String>,
    link: Option<String>,
    link_name: Option<String>,
    inverse: Option<String>,
    take_over: Option<String>,
}

fn joins_in(pack: &Pack, given: &Value) -> Result<BTreeMap<String, Join>, String> {
    let mut joins = BTreeMap::new();
    let Some(given) = given.as_object() else {
        return if given.is_null() { Ok(joins) } else { Err("`joins` is a map from each of the app's types to how it joins the model, such as { \"Client\": { \"link\": \"Customer\" } }.".to_string()) };
    };
    for (ty, how) in given {
        if !pack.types.contains_key(ty.as_str()) {
            let theirs: Vec<&str> = pack.types.keys().filter_map(Yaml::as_str).collect();
            return Err(format!("The app has no type `{ty}` to join. Its types are {}.", theirs.join(", ")));
        }
        let field = |key: &str| how.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        if let Some(extra) = how.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).find(|k| !["as", "link", "link_as", "inverse", "take_over"].contains(k)) {
            return Err(format!("How {ty} joins has `{extra}`. Say `link` (and `link_as`, `inverse`), `take_over`, or `as`."));
        }
        let join = Join { as_name: field("as"), link: field("link"), link_name: field("link_as"), inverse: field("inverse"), take_over: field("take_over") };
        if join.take_over.is_some() && (join.link.is_some() || join.as_name.is_some()) {
            return Err(format!("{ty} can take over a type, or be linked to one, but not both. Take over, or link."));
        }
        if let Some(name) = join.as_name.as_deref().filter(|n| !is_a_type_name(n)) {
            return Err(format!("`{name}` isn't a name a type can have. Write it as types are, such as `Deal`."));
        }
        for name in [&join.link_name, &join.inverse].into_iter().flatten() {
            if !is_a_plain_name(name) {
                return Err(format!("`{name}` isn't a name a link can have. Write it in lower-case letters, such as `customer`."));
            }
        }
        joins.insert(ty.clone(), join);
    }
    Ok(joins)
}

/// Who may read a type, as its security says, so an action the install adds to it asks the same.
fn requirement_of(t: &Mapping) -> Yaml {
    t.get("security").and_then(|s| get(s, "read")).cloned().unwrap_or_else(|| {
        let mut m = Mapping::new();
        m.insert(yaml_string("level"), yaml_string("internal"));
        Yaml::Mapping(m)
    })
}

/// Words for a type's records, as a sentence names them: `PurchaseOrder` is "purchase orders".
fn words(ty: &str) -> String {
    plural(&snake(ty)).replace('_', " ")
}

/// Works out the change that installs a pack into the live model, and what it did. `joins` says how each of the pack's
/// types joins the model, by the pack's own name for it: `{ "Client": { "link": "Customer" } }`, `{ "Client":
/// { "take_over": "Customer" } }` or `{ "Opportunity": { "as": "Deal" } }`. A type it doesn't name is added as it is.
/// `needed` is what the install of each app it needs recorded, so the pack's names for their types follow where they
/// went.
pub fn install(live_ontology: &str, live_bindings: &str, pack: &Pack, joins: &Value, needed: &[Value]) -> Result<Installed, String> {
    install_with(live_ontology, live_bindings, &[], pack, joins, needed)
}

/// The same, given the profiles the live model has, which a pack's own are added to.
pub fn install_with(live_ontology: &str, live_bindings: &str, live_connectors: &[(String, String)], pack: &Pack, joins: &Value, needed: &[Value]) -> Result<Installed, String> {
    let shape = check_pack(pack);
    if !shape.is_empty() {
        return Err(format!("The app `{}` can't be installed, because its app.yaml isn't right: {}", pack.id, shape.join(" ")));
    }
    let joins = joins_in(pack, joins)?;
    let mut document: Yaml = serde_norway::from_str(live_ontology).map_err(|e| format!("The live model isn't YAML: {e}"))?;
    let mut bound: Yaml = serde_norway::from_str(live_bindings).map_err(|e| format!("The live bindings aren't YAML: {e}"))?;
    if !bound.is_mapping() && pack.bindings.is_some() {
        bound = serde_norway::from_str("language: \"0.1\"\nsources: {}\nbindings: []\n").map_err(|e| e.to_string())?;
    }
    let filled: BTreeSet<String> = get_bindings(pack).iter().filter_map(|b| get(b, "object_type").and_then(Yaml::as_str)).map(str::to_string).collect();
    let live_types: BTreeSet<String> = get(&document, "object_types").and_then(Yaml::as_mapping).into_iter().flatten().filter_map(|(k, _)| k.as_str()).map(str::to_string).collect();
    let app_name = get(&pack.app, "name").and_then(Yaml::as_str).unwrap_or(&pack.id).to_string();

    // The name each of the pack's types takes, and the plain names that follow it.
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut final_names: BTreeMap<String, String> = BTreeMap::new();
    for key in pack.types.keys().filter_map(Yaml::as_str) {
        let join = joins.get(key).cloned().unwrap_or_default();
        let to = join.take_over.clone().or(join.as_name.clone()).unwrap_or_else(|| key.to_string());
        if let Some(taken) = &join.take_over {
            if filled.contains(key) {
                return Err(format!("{key} is read from a source, so it can't take over `{taken}`: the source would write over what Sepia keeps. Link it to {taken} instead."));
            }
            if !live_types.contains(taken) {
                return Err(format!("{key} can't take over `{taken}`: the model has no type of that name. Pick one of the model's types, or link instead."));
            }
        } else if live_types.contains(&to) {
            return Err(format!(
                "The model already has a type called {to}, so {app_name}'s {key} can't be added under that name. If they're the same thing, let {key} take it over (`take_over: {to}`); if not, install {key} under another name (`as`)."
            ));
        }
        if final_names.values().any(|v| *v == to) {
            return Err(format!("Two of {app_name}'s types would both be {to}. Give each its own name."));
        }
        final_names.insert(key.to_string(), to.clone());
        if to != key {
            names.insert(key.to_string(), to.clone());
            names.insert(snake(key), snake(&to));
            names.insert(plural(&snake(key)), plural(&snake(&to)));
        }
    }
    // The types of the apps it needs, where they were installed under another name. The pack's own come first.
    for record in needed {
        for (theirs, went) in record["types"].as_object().into_iter().flatten() {
            let Some(went) = went.as_str().filter(|w| *w != theirs) else { continue };
            if final_names.contains_key(theirs) {
                continue;
            }
            names.entry(theirs.clone()).or_insert_with(|| went.to_string());
            names.entry(snake(theirs)).or_insert_with(|| snake(went));
            names.entry(plural(&snake(theirs))).or_insert_with(|| plural(&snake(went)));
        }
    }
    let mut renamed: Mapping = Mapping::new();
    for (key, definition) in &pack.types {
        let Some(key) = key.as_str() else { continue };
        let mut definition = rename(definition, &names);
        keep_interfaces(&mut definition, &names);
        renamed.insert(yaml_string(final_names[key].clone()), definition);
    }
    let mut app = rename(&pack.app, &names);
    // A view's name is the app's own, as its tabs and links name it, so it stays whatever its type is called.
    let originals = get(&pack.app, "entries").and_then(Yaml::as_sequence).cloned().unwrap_or_default();
    for (entry, original) in app.get_mut("entries").and_then(Yaml::as_sequence_mut).into_iter().flatten().zip(&originals) {
        if let (Some(m), Some(name)) = (entry.as_mapping_mut(), get(original, "name")) {
            m.insert(yaml_string("name"), name.clone());
        }
    }
    // The joins' own names are the pack's, before any rename.
    let joins: BTreeMap<String, Join> = joins.into_iter().map(|(k, v)| (final_names[&k].clone(), v)).collect();

    let types = document.get_mut("object_types").and_then(Yaml::as_mapping_mut).ok_or("The live model has no `object_types` to add to.")?;
    let mut added = Vec::new();
    let mut merged = serde_json::Map::new();
    let mut taken_over = serde_json::Map::new();
    let mut links = Vec::new();
    for (key, definition) in renamed {
        let ty = key.as_str().unwrap_or_default().to_string();
        let join = joins.get(&ty).cloned().unwrap_or_default();
        let pack_name = final_names.iter().find(|(_, v)| **v == ty).map(|(k, _)| k.clone()).unwrap_or_default();
        if join.take_over.is_some() {
            let existing = types.get_mut(ty.as_str()).and_then(Yaml::as_mapping_mut).ok_or_else(|| format!("The model's {ty} isn't a map."))?;
            let took = take_over(existing, &definition, &ty, &pack_name, &app_name)?;
            merged.insert(ty.clone(), took);
            taken_over.insert(pack_name, json!(ty));
            continue;
        }
        let mut definition = definition;
        if let Some(target) = &join.link {
            if !live_types.contains(target) {
                return Err(format!("{pack_name} can't be linked to `{target}`: the model has no type of that name. Pick one of the model's types."));
            }
            let link_name = join.link_name.clone().unwrap_or_else(|| snake(target));
            let inverse = join.inverse.clone().unwrap_or_else(|| snake(&ty));
            let mut probe = document_with(&definition, &ty);
            if member_names(&probe, &ty).contains(&link_name) {
                return Err(format!("{app_name}'s {ty} already has `{link_name}`, so its link to {target} needs another name. Give it one with `link_as`."));
            }
            let live_members = member_names(&Yaml::Mapping(Mapping::from_iter([(yaml_string("object_types"), Yaml::Mapping(types.clone()))])), target);
            if live_members.contains(&inverse) {
                return Err(format!("The model's {target} already has `{inverse}`, so the link from {ty} needs another name at that end. Give it one with `inverse`."));
            }
            let t = probe.get_mut("object_types").and_then(|m| m.get_mut(ty.as_str())).and_then(Yaml::as_mapping_mut).ok_or("The app's type isn't a map.")?;
            let link: Yaml = serde_norway::to_value(json!({
                "to": target,
                "cardinality": "one",
                "inverse": inverse,
                "inverse_cardinality": "one",
                "meaning": format!("Which of the firm's own {} this {} is, so each shows the other.", words(target), snake(&ty).replace('_', " ")),
            }))
            .map_err(|e| e.to_string())?;
            t.entry(yaml_string("links")).or_insert_with(|| Yaml::Mapping(Mapping::new())).as_mapping_mut().ok_or("The app's links aren't a map.")?.insert(yaml_string(link_name.clone()), link);
            // An action sets it, as any change to a record Sepia keeps is made.
            let action_name = format!("link_{link_name}");
            let action: Yaml = serde_norway::to_value(json!({
                "meaning": format!("Say which of the firm's own {} this {} is.", words(target), snake(&ty).replace('_', " ")),
                "use_when": format!("The {} is one the firm already holds as a {}.", snake(&ty).replace('_', " "), snake(target).replace('_', " ")),
                "context": [],
                "params": { link_name.clone(): { "type": target, "meaning": format!("The firm's own {}.", snake(target).replace('_', " ")) } },
                "effects": [{ "link": { link_name.clone(): format!("params.{link_name}") } }],
                "undo": "irreversible",
            }))
            .map_err(|e| e.to_string())?;
            t.entry(yaml_string("actions")).or_insert_with(|| Yaml::Mapping(Mapping::new())).as_mapping_mut().ok_or("The app's actions aren't a map.")?.insert(yaml_string(action_name.clone()), action);
            let run = requirement_of(t);
            let security = t.entry(yaml_string("security")).or_insert_with(|| Yaml::Mapping(Mapping::new())).as_mapping_mut().ok_or("The app's security isn't a map.")?;
            let mut entry = Mapping::new();
            entry.insert(yaml_string("run"), run);
            entry.insert(yaml_string("eyes"), Yaml::Number(0.into()));
            security.entry(yaml_string("actions")).or_insert_with(|| Yaml::Mapping(Mapping::new())).as_mapping_mut().ok_or("The app's actions' security isn't a map.")?.insert(yaml_string(action_name.clone()), Yaml::Mapping(entry));
            definition = probe.get("object_types").and_then(|m| m.get(ty.as_str())).cloned().unwrap_or(definition);
            links.push(json!({ "type": ty, "link": link_name, "to": target, "inverse": inverse, "action": action_name }));
        }
        types.insert(yaml_string(ty.clone()), definition);
        added.push(ty);
    }

    // A type raised from what it links to is as secret as that: its level follows each record, and the compartments
    // its target needs, which aren't kept per record, it needs too. A target may be another of the pack's types that
    // takes compartments here itself, whatever order the pack lists them in, so this goes round until nothing more is
    // taken: each round takes at least one compartment more, and there are only so many.
    let mut compartments_taken: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    loop {
        let mut took = false;
        for ty in &added {
            let Some(t) = types.get(ty.as_str()) else { continue };
            let froms: Vec<String> = get(t, "security").and_then(|s| get(s, "raise")).and_then(Yaml::as_sequence).into_iter().flatten().filter_map(|r| get(r, "from")).filter_map(Yaml::as_str).map(str::to_string).collect();
            let mut wanted: BTreeSet<String> = BTreeSet::new();
            for link in froms {
                let Some(target) = get(t, "links").and_then(|l| get(l, &link)).and_then(|l| get(l, "to")).and_then(Yaml::as_str) else { continue };
                wanted.extend(types.get(target).and_then(|t| get(t, "security")).and_then(|s| get(s, "read")).map(|r| strings(get(r, "compartments"))).unwrap_or_default());
            }
            let read = types.get_mut(ty.as_str()).and_then(Yaml::as_mapping_mut).and_then(|t| t.get_mut("security")).and_then(Yaml::as_mapping_mut).and_then(|s| s.get_mut("read")).and_then(Yaml::as_mapping_mut);
            let Some(read) = read else { continue };
            let had: BTreeSet<String> = strings(read.get("compartments")).into_iter().collect();
            let more: Vec<String> = wanted.difference(&had).cloned().collect();
            if more.is_empty() {
                continue;
            }
            let all: Vec<Yaml> = had.iter().chain(more.iter()).cloned().map(Yaml::String).collect();
            read.insert(yaml_string("compartments"), Yaml::Sequence(all));
            compartments_taken.entry(ty.clone()).or_default().extend(more);
            took = true;
        }
        if !took {
            break;
        }
    }
    let compartments_taken: serde_json::Map<String, Value> = compartments_taken.into_iter().map(|(ty, taken)| (ty, json!(taken))).collect();

    // A type taken over is Sepia's from now on: no binding fills it, so a sync no longer writes it.
    let taken: BTreeSet<String> = taken_over.values().filter_map(Value::as_str).map(str::to_string).collect();
    let mut bindings_removed = 0;
    if !taken.is_empty() {
        if let Some(list) = bound.get_mut("bindings").and_then(Yaml::as_sequence_mut) {
            let before = list.len();
            list.retain(|b| !get(b, "object_type").and_then(Yaml::as_str).is_some_and(|t| taken.contains(t)));
            bindings_removed = before - list.len();
        }
    }

    // A pack a system fills brings its sources, bindings and profiles, named as its types are installed, and any pack
    // may bring the profile of a system its actions call.
    let (sources_added, bound_types, connectors) = add_bindings(&mut bound, pack, &final_names, &names, live_connectors)?;

    // A pack in language 0.2 says what it means in the language, so the model is read as 0.2 from then on: all a 0.1
    // model says means the same in 0.2. The capabilities the pack needs, may use and declares join the model's.
    let capabilities_added = if pack.is_0_2() { add_capabilities(&mut document, pack)? } else { json!({}) };

    // The app's screens name the types as they're installed.
    if let Some(m) = app.as_mapping_mut() {
        m.remove("joins");
    }
    let entries = serde_json::to_value(get(&app, "entries")).unwrap_or(Value::Null);
    let agents = serde_json::to_value(get(&app, "agents")).unwrap_or(json!([]));
    // What it finalizes and exports, and the templates those are rendered from, reading the names its types took.
    let documents = serde_json::to_value(get(&app, "documents")).ok().filter(|d| !d.is_null()).unwrap_or(json!([]));
    // The actions that wait before they go ahead, with the names their types took.
    let undo_windows = serde_json::to_value(get(&app, "undo_windows")).ok().filter(|d| !d.is_null()).unwrap_or(json!([]));
    // Its parts' grids, with the names their types took.
    let inline_parts = serde_json::to_value(get(&app, "inline_parts")).ok().filter(|d| !d.is_null()).unwrap_or(json!([]));
    let mut exports = serde_json::to_value(get(&app, "exports")).ok().filter(|d| !d.is_null()).unwrap_or(json!([]));
    for (export, original) in exports.as_array_mut().into_iter().flatten().zip(get(&pack.app, "exports").and_then(Yaml::as_sequence).into_iter().flatten()) {
        export["name"] = json!(get(original, "name").and_then(Yaml::as_str));
    }
    // Its pages for people outside, each under the name the app gave it.
    let mut public = serde_json::to_value(get(&app, "public")).ok().filter(|d| !d.is_null()).unwrap_or(json!([]));
    for (page, original) in public.as_array_mut().into_iter().flatten().zip(get(&pack.app, "public").and_then(Yaml::as_sequence).into_iter().flatten()) {
        page["name"] = json!(get(original, "name").and_then(Yaml::as_str));
    }
    let templates: serde_json::Map<String, Value> = pack.templates.iter().map(|(file, text)| (file.clone(), json!(crate::documents::rename_template(text, &names)))).collect();
    let needs: Vec<String> = strings(get(&pack.app, "needs"));
    let record = json!({
        "app": pack.id,
        "name": app_name,
        "needs": needs,
        "icon": get(&app, "icon").and_then(Yaml::as_str),
        "version": get(&app, "version").and_then(Yaml::as_i64).unwrap_or(1),
        "summary": get(&app, "summary").and_then(Yaml::as_str),
        "types": final_names,
        "added": added,
        "taken_over": taken_over,
        "merged": merged,
        "links": links,
        "compartments": compartments_taken,
        "bindings_removed": bindings_removed,
        "sources_added": sources_added,
        "bound": bound_types,
        // Only the profiles this install added, so uninstalling never takes out one the model had already.
        "connectors_added": connectors.iter().map(|(n, _)| n.clone()).filter(|n| !live_connectors.iter().any(|(l, _)| l == n)).collect::<Vec<_>>(),
        "entries": if entries.is_null() { json!([]) } else { entries },
        "agents": if agents.is_null() { json!([]) } else { agents },
        "documents": documents,
        "exports": exports,
        "public": public,
        "undo_windows": undo_windows,
        "inline_parts": inline_parts,
        "templates": templates,
        "language": pack.language,
        "capabilities_added": capabilities_added,
        // The steps its transforms.yaml adds to the model's, so uninstalling takes them out again.
        "transforms_added": pack.transforms.as_deref().map(transform_names).unwrap_or_default(),
        // Each operation of the systems its profiles describe, so the engine knows which a person has to review first
        // when a workspace or an AI wrote it.
        "operations": pack.operations(),
    });
    let ontology = serde_norway::to_string(&document).map_err(|e| format!("The model with the app in it can't be written: {e}"))?;
    let bindings = serde_norway::to_string(&bound).map_err(|e| format!("The bindings can't be written: {e}"))?;
    Ok(Installed { ontology, bindings, connectors, record })
}

/// A type that implements a standard interface keeps fitting it when its members follow a renamed type: Drive's
/// `File.folder`, installed with Folder as Directory, is `directory`, and its `implements` maps the interface's `folder`
/// to it.
fn keep_interfaces(definition: &mut Yaml, names: &BTreeMap<String, String>) {
    let Some(t) = definition.as_mapping_mut() else { return };
    let has = |t: &Mapping, section: &str, name: &str| get(&Yaml::Mapping(t.clone()), section).and_then(|s| get(s, name)).is_some();
    let Some(list) = t.get("implements").and_then(Yaml::as_sequence).cloned() else { return };
    let mut out = Vec::new();
    for item in list {
        let interface = item.as_str().map(str::to_string).or_else(|| get(&item, "interface").and_then(Yaml::as_str).map(str::to_string)).unwrap_or_default();
        let Some(standard) = sepia_ontology::load::standard().0.get(&interface) else {
            out.push(item);
            continue;
        };
        let mut map = get(&item, "map").and_then(Yaml::as_mapping).cloned().unwrap_or_default();
        for (member, section) in standard.properties.keys().map(|m| (m, "properties")).chain(standard.links.keys().map(|m| (m, "links"))) {
            if let Some(went) = names.get(member).filter(|went| !map.contains_key(member.as_str()) && !has(t, section, member) && has(t, section, went)) {
                map.insert(yaml_string(member.clone()), yaml_string(went.clone()));
            }
        }
        if map.is_empty() {
            out.push(item);
        } else {
            let mut entry = Mapping::new();
            entry.insert(yaml_string("interface"), yaml_string(interface));
            entry.insert(yaml_string("map"), Yaml::Mapping(map));
            out.push(Yaml::Mapping(entry));
        }
    }
    t.insert(yaml_string("implements"), Yaml::Sequence(out));
}

/// The names of the steps a `transforms.yaml` holds.
fn transform_names(text: &str) -> Vec<String> {
    let doc: Yaml = serde_norway::from_str(text).unwrap_or(Yaml::Null);
    get(&doc, "transforms").and_then(Yaml::as_sequence).into_iter().flatten().filter_map(|s| get(s, "name").and_then(Yaml::as_str)).map(str::to_string).collect()
}

/// A list a model's top says, given as one name or a list of them.
fn named(top: &Mapping, key: &str) -> Vec<String> {
    match top.get(key) {
        Some(Yaml::String(one)) => vec![one.clone()],
        other => strings(other),
    }
}

fn set_named(top: &mut Mapping, key: &str, names: &[String]) {
    if names.is_empty() {
        top.remove(key);
    } else {
        top.insert(yaml_string(key), Yaml::Sequence(names.iter().cloned().map(Yaml::String).collect()));
    }
}

/// Raises the model to language 0.2 and adds the capabilities a 0.2 pack needs, may use and declares. A capability the
/// model may use already and the pack needs is needed from then on. Says what it added, so uninstalling takes out only
/// that.
fn add_capabilities(document: &mut Yaml, pack: &Pack) -> Result<Value, String> {
    let top = document.as_mapping_mut().ok_or("The live model isn't a map.")?;
    top.insert(yaml_string("language"), yaml_string("0.2"));
    let (needs, optional) = pack.capabilities();
    let (mut have_needs, mut have_optional) = (named(top, "needs_capability"), named(top, "optional_capability"));
    let (mut added_needs, mut added_optional) = (Vec::new(), Vec::new());
    for c in needs {
        if !have_needs.contains(&c) {
            have_optional.retain(|o| *o != c);
            have_needs.push(c.clone());
            added_needs.push(c);
        }
    }
    for c in optional {
        if !have_needs.contains(&c) && !have_optional.contains(&c) {
            have_optional.push(c.clone());
            added_optional.push(c);
        }
    }
    set_named(top, "needs_capability", &have_needs);
    set_named(top, "optional_capability", &have_optional);
    let mut declared = Vec::new();
    if let Some(theirs) = pack.top.get("capabilities").and_then(Yaml::as_mapping) {
        let ours = top.entry(yaml_string("capabilities")).or_insert_with(|| Yaml::Mapping(Mapping::new())).as_mapping_mut().ok_or("The model's capabilities aren't a map.")?;
        for (name, definition) in theirs {
            match ours.get(name) {
                Some(have) if have == definition => {}
                Some(_) => return Err(format!("The model declares a capability `{}` that isn't {}'s. Give one of them another name.", name.as_str().unwrap_or_default(), pack.id)),
                None => {
                    ours.insert(name.clone(), definition.clone());
                    declared.push(name.as_str().unwrap_or_default().to_string());
                }
            }
        }
    }
    Ok(json!({ "needs": added_needs, "optional": added_optional, "declared": declared }))
}

/// Takes the capabilities an app's install added back out of the model. One an action left in the model still files a
/// document in stays, as one the model may use.
fn remove_capabilities(document: &mut Yaml, record: &Value) {
    let added = |key: &str| record["capabilities_added"][key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
    let filed_in: BTreeSet<String> = get(document, "object_types")
        .and_then(Yaml::as_mapping)
        .into_iter()
        .flatten()
        .flat_map(|(_, t)| get(t, "actions").and_then(Yaml::as_mapping).into_iter().flatten())
        .filter_map(|(_, a)| get(a, "archive_to").and_then(Yaml::as_str).map(str::to_string))
        .collect();
    let Some(top) = document.as_mapping_mut() else { return };
    let (gone_needs, gone_optional, gone_declared) = (added("needs"), added("optional"), added("declared"));
    let mut needs = named(top, "needs_capability");
    let mut optional = named(top, "optional_capability");
    needs.retain(|c| !gone_needs.contains(c));
    for c in gone_needs.iter().filter(|c| filed_in.contains(*c) && !needs.contains(*c)) {
        if !optional.contains(c) {
            optional.push(c.clone());
        }
    }
    optional.retain(|c| !gone_optional.contains(c) || filed_in.contains(c));
    set_named(top, "needs_capability", &needs);
    set_named(top, "optional_capability", &optional);
    if let Some(declared) = top.get_mut("capabilities").and_then(Yaml::as_mapping_mut) {
        for name in &gone_declared {
            declared.remove(name.as_str());
        }
        if declared.is_empty() {
            top.remove("capabilities");
        }
    }
}

fn get_bindings(pack: &Pack) -> Vec<Yaml> {
    pack.bindings.as_ref().and_then(|b| get(b, "bindings")).and_then(Yaml::as_sequence).cloned().unwrap_or_default()
}

/// Whether one system's profile is another's with nothing changed and only more in it: more operations, or more parameters
/// a call may leave out. What calls the smaller one works with it as it is. The capabilities each says it meets are left
/// to the caller.
fn says_more(wide: &str, narrow: &str) -> bool {
    let parsed = |text: &str| -> Option<Mapping> { serde_norway::from_str::<Yaml>(text).ok()?.as_mapping().cloned() };
    let (Some(wide), Some(narrow)) = (parsed(wide), parsed(narrow)) else { return false };
    let but = |of: &Mapping, left_out: &[&str]| -> Mapping { of.iter().filter(|(k, _)| k.as_str().is_none_or(|k| !left_out.contains(&k))).map(|(k, v)| (k.clone(), v.clone())).collect() };
    let map = |of: &Mapping, key: &str| -> Mapping { of.get(key).and_then(Yaml::as_mapping).cloned().unwrap_or_default() };
    let operations = map(&wide, "operations");
    but(&wide, &["meets", "operations"]) == but(&narrow, &["meets", "operations"])
        && map(&narrow, "operations").iter().all(|(name, op)| {
            let (Some(op), Some(more)) = (op.as_mapping(), operations.get(name).and_then(Yaml::as_mapping)) else { return false };
            let (params, all) = (map(op, "params"), map(more, "params"));
            but(op, &["params"]) == but(more, &["params"])
                && params.iter().all(|(p, said)| all.get(p) == Some(said))
                && all.iter().all(|(p, said)| params.contains_key(p) || get(said, "required").and_then(Yaml::as_bool) == Some(false))
        })
}

/// Adds a pack's sources, bindings and profiles to the model's, with its types and links named as they're installed.
/// A source the model reads already is used as it is, if it's read by the same connector. A pack with no bindings may
/// still bring profiles, of systems its actions call, such as Email's mailbox. Says which sources it added, which
/// types it fills, and the profiles the model has afterwards.
fn add_bindings(bound: &mut Yaml, pack: &Pack, final_names: &BTreeMap<String, String>, names: &BTreeMap<String, String>, live_connectors: &[(String, String)]) -> Result<(Vec<String>, Vec<String>, Vec<(String, String)>), String> {
    let mut connectors: Vec<(String, String)> = live_connectors.to_vec();
    // A profile that's the same but for the capabilities it says it meets is the same system: one an app installed
    // before language 0.2 said none, and a 0.2 pack's says them, so the 0.2 pack's is kept.
    let without_meets = |text: &str| -> Yaml {
        let mut y: Yaml = serde_norway::from_str(text).unwrap_or(Yaml::Null);
        if let Some(m) = y.as_mapping_mut() {
            m.remove("meets");
        }
        y
    };
    for (system, profile) in &pack.connectors {
        match connectors.iter().position(|(n, _)| n == system) {
            Some(at) if connectors[at].1.replace("\r\n", "\n") == profile.replace("\r\n", "\n") => {}
            Some(at) if without_meets(&connectors[at].1) == without_meets(profile) => {
                if pack.is_0_2() {
                    connectors[at].1 = profile.clone();
                }
            }
            // Two apps can use one system, such as Billing and Email the firm's mailbox, and one of them more of it.
            Some(at) if says_more(&connectors[at].1, profile) => {}
            Some(at) if pack.is_0_2() && says_more(profile, &connectors[at].1) => connectors[at].1 = profile.clone(),
            Some(_) => return Err(format!("The model already has a profile for `{system}` that isn't the app's. Rename the model's system first, by growing the model.")),
            None => connectors.push((system.clone(), profile.clone())),
        }
    }
    let Some(given) = &pack.bindings else { return Ok((Vec::new(), Vec::new(), connectors)) };
    let top = bound.as_mapping_mut().ok_or("The live bindings aren't a map.")?;
    let sources = top.entry(yaml_string("sources")).or_insert_with(|| Yaml::Mapping(Mapping::new()));
    if sources.is_null() {
        *sources = Yaml::Mapping(Mapping::new());
    }
    let sources = sources.as_mapping_mut().ok_or("The live bindings' sources aren't a map.")?;
    let mut added = Vec::new();
    for (name, source) in get(given, "sources").and_then(Yaml::as_mapping).into_iter().flatten() {
        let Some(name) = name.as_str() else { continue };
        let connector = get(source, "connector").and_then(Yaml::as_str).unwrap_or_default();
        match sources.get(name) {
            Some(theirs) if get(theirs, "connector").and_then(Yaml::as_str) == Some(connector) => {}
            Some(theirs) => {
                let their_connector = get(theirs, "connector").and_then(Yaml::as_str).unwrap_or("another");
                return Err(format!("The model already reads a source called `{name}`, with the {their_connector} connector, and the app reads one of that name with the {connector} connector. Rename the model's source first, by growing the model."));
            }
            None => {
                sources.insert(yaml_string(name), source.clone());
                added.push(name.to_string());
            }
        }
    }
    let list = top.entry(yaml_string("bindings")).or_insert_with(|| Yaml::Sequence(Vec::new()));
    if list.is_null() {
        *list = Yaml::Sequence(Vec::new());
    }
    let list = list.as_sequence_mut().ok_or("The live bindings' `bindings` aren't a list.")?;
    let mut filled = Vec::new();
    for binding in get_bindings(pack) {
        let mut binding = binding;
        let Some(m) = binding.as_mapping_mut() else { continue };
        let ty = m.get("object_type").and_then(Yaml::as_str).unwrap_or_default().to_string();
        let to = final_names.get(&ty).cloned().unwrap_or(ty);
        m.insert(yaml_string("object_type"), yaml_string(to.clone()));
        // Its links follow the names their types take, as the pack's own links do. Where it reads from stays.
        if let Some(links) = m.get_mut("links").and_then(Yaml::as_mapping_mut) {
            let renamed: Mapping = links.iter().map(|(k, v)| (k.as_str().and_then(|k| names.get(k)).map(|n| yaml_string(n.clone())).unwrap_or_else(|| k.clone()), v.clone())).collect();
            *links = renamed;
        }
        if list.iter().any(|b| get(b, "object_type").and_then(Yaml::as_str) == Some(to.as_str())) {
            return Err(format!("The model already fills {to} from a source, so the app's {to} can't be read from its own. Install it under another name (`as`)."));
        }
        list.push(binding);
        filled.push(to);
    }
    Ok((added, filled, connectors))
}

/// The bindings without what an app's install added: its bindings, and the sources it added that nothing reads now.
pub fn uninstall_bindings(live_bindings: &str, record: &Value) -> Result<String, String> {
    let mut bound: Yaml = serde_norway::from_str(live_bindings).map_err(|e| format!("The live bindings aren't YAML: {e}"))?;
    let bound_types: Vec<&str> = record["bound"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let added_sources: Vec<&str> = record["sources_added"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if bound_types.is_empty() && added_sources.is_empty() {
        return Ok(live_bindings.to_string());
    }
    let Some(top) = bound.as_mapping_mut() else { return Ok(live_bindings.to_string()) };
    let mut still_read: BTreeSet<String> = BTreeSet::new();
    if let Some(list) = top.get_mut("bindings").and_then(Yaml::as_sequence_mut) {
        list.retain(|b| !get(b, "object_type").and_then(Yaml::as_str).is_some_and(|t| bound_types.contains(&t)));
        for b in list.iter() {
            if let Some(source) = get(b, "source").and_then(Yaml::as_str).or_else(|| get(b, "from").and_then(Yaml::as_str).and_then(|f| f.split('.').next())) {
                still_read.insert(source.to_string());
            }
            for source in strings(get(b, "sources")) {
                still_read.insert(source);
            }
        }
    }
    if let Some(sources) = top.get_mut("sources").and_then(Yaml::as_mapping_mut) {
        for source in added_sources {
            if !still_read.contains(source) {
                sources.remove(source);
            }
        }
    }
    serde_norway::to_string(&bound).map_err(|e| format!("The bindings without the app can't be written: {e}"))
}

/// The profiles without those an app's install added, unless a source the model still reads uses one.
pub fn uninstall_connectors(connectors: &[(String, String)], record: &Value, bindings_after: &str) -> Vec<(String, String)> {
    let added: Vec<&str> = record["connectors_added"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let bound: Yaml = serde_norway::from_str(bindings_after).unwrap_or(Yaml::Null);
    let read: BTreeSet<&str> = get(&bound, "sources").and_then(Yaml::as_mapping).into_iter().flatten().filter_map(|(k, _)| k.as_str()).collect();
    connectors.iter().filter(|(name, _)| !added.contains(&name.as_str()) || read.contains(name.as_str())).cloned().collect()
}

/// A document holding one type, to ask what names it has.
fn document_with(definition: &Yaml, ty: &str) -> Yaml {
    let mut types = Mapping::new();
    types.insert(yaml_string(ty), definition.clone());
    let mut document = Mapping::new();
    document.insert(yaml_string("object_types"), Yaml::Mapping(types));
    Yaml::Mapping(document)
}

/// Adds what the pack's type has and the firm's doesn't to the firm's type, and says what it added. What both have
/// stays the firm's, as long as it's the same kind of thing: a property of the same type, a link to the same type.
fn take_over(existing: &mut Mapping, pack: &Yaml, ty: &str, pack_name: &str, app: &str) -> Result<Value, String> {
    let theirs = Yaml::Mapping(existing.clone());
    let mut taken_names: BTreeMap<String, &str> = BTreeMap::new();
    for section in MEMBERS {
        for name in get(&theirs, section).and_then(Yaml::as_mapping).into_iter().flatten().filter_map(|(k, _)| k.as_str()) {
            taken_names.insert(name.to_string(), section);
        }
    }
    let mut added = serde_json::Map::new();
    for section in MEMBERS {
        let mut put = Vec::new();
        for (name, definition) in get(pack, section).and_then(Yaml::as_mapping).into_iter().flatten() {
            let Some(name) = name.as_str() else { continue };
            match taken_names.get(name) {
                Some(&there) if there == section => {
                    let same = match section {
                        "properties" => get(definition, "type") == get(&theirs, section).and_then(|s| get(s, name)).and_then(|p| get(p, "type")),
                        "links" => get(definition, "to") == get(&theirs, section).and_then(|s| get(s, name)).and_then(|l| get(l, "to")),
                        _ => true,
                    };
                    if !same {
                        return Err(format!(
                            "{app}'s {pack_name} has `{name}`, and so does the model's {ty}, but they aren't the same kind of thing, so {pack_name} can't take {ty} over. Install {pack_name} as a type of its own and link it instead."
                        ));
                    }
                    // What the pack says holds personal data stays personal in the firm's type, so erasing a person
                    // blanks it whichever definition was kept.
                    if section == "properties"
                        && get(definition, "personal").and_then(Yaml::as_bool) == Some(true)
                        && let Some(p) = existing.get_mut("properties").and_then(|s| s.get_mut(name)).and_then(Yaml::as_mapping_mut)
                    {
                        p.insert(yaml_string("personal"), Yaml::Bool(true));
                    }
                }
                Some(there) => {
                    return Err(format!("{app}'s {pack_name} has `{name}` among its {section}, and the model's {ty} has it among its {there}, so {pack_name} can't take {ty} over. Install {pack_name} as a type of its own and link it instead."));
                }
                None => {
                    let mut definition = definition.clone();
                    // The firm's records are already there, and none of them has a value for what's new.
                    if section == "properties"
                        && let Some(m) = definition.as_mapping_mut()
                    {
                        m.insert(yaml_string("required"), Yaml::Bool(false));
                    }
                    existing.entry(yaml_string(section)).or_insert_with(|| Yaml::Mapping(Mapping::new())).as_mapping_mut().ok_or_else(|| format!("The model's {ty}'s {section} aren't a map."))?.insert(yaml_string(name), definition);
                    put.push(name.to_string());
                }
            }
        }
        added.insert(section.to_string(), json!(put));
    }
    // Who may read or run what was added, as the pack says. Who may read the type stays the firm's.
    let security = existing.entry(yaml_string("security")).or_insert_with(|| Yaml::Mapping(Mapping::new())).as_mapping_mut().ok_or_else(|| format!("The model's {ty}'s security isn't a map."))?;
    for section in MEMBERS {
        let Some(given) = get(pack, "security").and_then(|s| get(s, section)).and_then(Yaml::as_mapping) else { continue };
        let put: Vec<String> = added[section].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        for (name, requirement) in given {
            if name.as_str().is_some_and(|n| put.iter().any(|p| p == n)) {
                security.entry(yaml_string(section)).or_insert_with(|| Yaml::Mapping(Mapping::new())).as_mapping_mut().ok_or_else(|| format!("The model's {ty}'s security isn't a map."))?.insert(name.clone(), requirement.clone());
            }
        }
    }
    Ok(Value::Object(added))
}

/// Works out the change that uninstalls an app, from what its install recorded: the types it added go, and so does what
/// it added to a type it took over. A type it took over stays Sepia's, with the records it holds, because a sync would
/// write over whatever was changed in Sepia since. Rows are never dropped, so installing it again finds them.
pub fn uninstall(live_ontology: &str, record: &Value) -> Result<String, String> {
    let mut document: Yaml = serde_norway::from_str(live_ontology).map_err(|e| format!("The live model isn't YAML: {e}"))?;
    let types = document.get_mut("object_types").and_then(Yaml::as_mapping_mut).ok_or("The live model has no `object_types`.")?;
    for ty in record["added"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        types.remove(ty);
    }
    let types = &mut document;
    remove_capabilities(types, record);
    let types = types.get_mut("object_types").and_then(Yaml::as_mapping_mut).ok_or("The live model has no `object_types`.")?;
    for (ty, parts) in record["merged"].as_object().into_iter().flatten() {
        let Some(t) = types.get_mut(ty.as_str()).and_then(Yaml::as_mapping_mut) else { continue };
        for section in MEMBERS {
            let names: Vec<&str> = parts[section].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            if let Some(m) = t.get_mut(section).and_then(Yaml::as_mapping_mut) {
                for name in &names {
                    m.remove(*name);
                }
            }
            if let Some(m) = t.get_mut("security").and_then(|s| s.get_mut(section)).and_then(Yaml::as_mapping_mut) {
                for name in &names {
                    m.remove(*name);
                }
            }
        }
        // A section left with nothing is taken out, as the model was written before.
        for section in MEMBERS {
            if t.get(section).and_then(Yaml::as_mapping).is_some_and(|m| m.is_empty()) {
                t.remove(section);
            }
            if let Some(security) = t.get_mut("security").and_then(Yaml::as_mapping_mut)
                && security.get(section).and_then(Yaml::as_mapping).is_some_and(|m| m.is_empty())
            {
                security.remove(section);
            }
        }
    }
    serde_norway::to_string(&document).map_err(|e| format!("The model without the app can't be written: {e}"))
}

#[cfg(test)]
mod tests {
    use super::says_more;

    #[test]
    fn a_profile_with_only_more_to_leave_out_does_for_the_smaller_one() {
        let small = "connector: mail\nmeets: [mailbox]\noperations:\n  compose:\n    params: { to: { type: string } }\n    idempotent: false\n";
        let more = "connector: mail\nmeets: [mailbox, calendar_store]\noperations:\n  compose:\n    params: { to: { type: string }, cc: { type: string, required: false } }\n    idempotent: false\n  reply:\n    params: { to: { type: string } }\n";
        assert!(says_more(more, small) && !says_more(small, more));
        assert!(!says_more(&more.replace("required: false", "required: true"), small), "a call that doesn't give it would fail");
        assert!(!says_more(&more.replace("connector: mail", "connector: rest"), small), "it's another system");
        assert!(!says_more(&more.replacen("to: { type: string }", "to: { type: text }", 1), small), "a parameter changed");
    }

    #[test]
    fn billing_and_email_share_a_mailbox() {
        let of = |app: &str| std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../samples/apps/{app}/connectors/mailbox.yaml"))).unwrap();
        assert!(says_more(&of("email"), &of("billing")));
    }
}
