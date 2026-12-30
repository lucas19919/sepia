//! Updating an installed app to its pack's newer version. The files it was installed from say what the app itself put in
//! the model, so three versions are compared: the model with the app as it was installed, the live model, and the model
//! with the app's new version. What the app changed comes in, what the firm changed itself stays, and where both
//! changed the same thing the firm's stays.

use super::{Installed, Pack, get, install_transforms, install_with, strings, uninstall, uninstall_bindings, uninstall_connectors, uninstall_transforms, yaml_string};
use serde_json::{Value, json};
use serde_norway::{Mapping, Value as Yaml};
use std::collections::BTreeMap;

/// The parts of a type whose members have security of their own.
const MEMBERS: [&str; 5] = ["properties", "links", "functions", "rules", "actions"];

/// What updating an app makes: what installing its new version makes, with the firm's own changes kept, and the staged
/// transforms after it.
#[derive(Debug)]
pub struct Updated {
    pub installed: Installed,
    pub transforms: Option<String>,
}

/// Whether two packs' files say the same: YAML by what it says, so a comment is no update, and anything else by its text.
pub fn same_files(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> bool {
    let read = |files: &BTreeMap<String, String>| -> BTreeMap<String, Yaml> {
        files
            .iter()
            .filter(|(_, text)| !text.trim().is_empty())
            .map(|(path, text)| {
                let text = text.replace("\r\n", "\n");
                let yaml = path.ends_with(".yaml").then(|| serde_norway::from_str::<Yaml>(&text).ok()).flatten();
                (path.clone(), yaml.unwrap_or(Yaml::String(text)))
            })
            .collect()
    };
    read(a) == read(b)
}

/// The version a pack says it is.
pub fn version_of(pack: &Pack) -> i64 {
    get(&pack.app, "version").and_then(Yaml::as_i64).unwrap_or(1)
}

/// How each of an installed app's types joined the model, as its install recorded it, so its new version joins it the
/// same way. A type only the new version has joins as `more` says.
fn joins_of(record: &Value, pack: &Pack, more: &Value) -> Value {
    let mut joins = serde_json::Map::new();
    for (ty, how) in more.as_object().into_iter().flatten() {
        if record["types"].get(ty).is_none() {
            joins.insert(ty.clone(), how.clone());
        }
    }
    for (ty, went) in record["types"].as_object().into_iter().flatten() {
        if !pack.types.contains_key(ty.as_str()) {
            continue;
        }
        if record["taken_over"].get(ty).is_some() {
            joins.insert(ty.clone(), json!({ "take_over": went }));
            continue;
        }
        let mut join = serde_json::Map::new();
        if went != ty {
            join.insert("as".to_string(), went.clone());
        }
        if let Some(link) = record["links"].as_array().into_iter().flatten().find(|l| l["type"] == *went) {
            join.insert("link".to_string(), link["to"].clone());
            join.insert("link_as".to_string(), link["link"].clone());
            join.insert("inverse".to_string(), link["inverse"].clone());
        }
        joins.insert(ty.clone(), Value::Object(join));
    }
    Value::Object(joins)
}

/// What a member is, which its other parts only fit together with: a property's type, where a link leads, a rule's kind.
fn kind(y: Option<&Yaml>) -> Option<&Yaml> {
    let y = y?;
    ["type", "to", "kind"].iter().find_map(|key| get(y, key))
}

/// One thing the three versions may each have: the app's as it was installed, the live one and the app's new one. `None`
/// when it's gone. What the firm and the new version each added under one name is the firm's, whole, but for the
/// `open` first levels, which only hold others: a type's `links`, say, where each may have added a link of its own.
pub(crate) fn merged(base: Option<&Yaml>, live: Option<&Yaml>, new: Option<&Yaml>, open: usize) -> Option<Yaml> {
    match (live, new) {
        (Some(live), Some(new)) => Some(if live == new || base == Some(new) {
            live.clone()
        } else if base == Some(live) {
            new.clone()
        } else if (base.is_none() && open == 0) || (kind(Some(live)) != kind(Some(new)) && kind(Some(live)) != kind(base)) {
            live.clone()
        } else {
            match (live, new) {
                (Yaml::Mapping(l), Yaml::Mapping(n)) => Yaml::Mapping(merged_maps(base.and_then(Yaml::as_mapping), l, n, open)),
                (Yaml::Sequence(l), Yaml::Sequence(n)) => merged_words(base.and_then(Yaml::as_sequence), l, n).map(Yaml::Sequence).unwrap_or_else(|| live.clone()),
                _ => live.clone(),
            }
        }),
        // The new version hasn't got it: the app's own goes, and what the firm added or changed stays.
        (Some(live), None) => (base != Some(live)).then(|| live.clone()),
        // The firm took it out, and it stays out. Otherwise the new version brings it.
        (None, Some(new)) => base.is_none().then(|| new.clone()),
        (None, None) => None,
    }
}

pub(crate) fn merged_maps(base: Option<&Mapping>, live: &Mapping, new: &Mapping, open: usize) -> Mapping {
    let mut out = Mapping::new();
    for key in live.keys().chain(new.keys().filter(|k| !live.contains_key(*k))) {
        // A type's security names its members a level further down than the type does.
        let open = if key.as_str() == Some("security") { open } else { open.saturating_sub(1) };
        if let Some(value) = merged(base.and_then(|b| b.get(key)), live.get(key), new.get(key), open) {
            out.insert(key.clone(), value);
        }
    }
    out
}

/// A list of plain words, such as a type's other names: the live one, with what the new version added and without what
/// it took out. `None` for any other list, which is one thing and isn't merged.
fn merged_words(base: Option<&Vec<Yaml>>, live: &[Yaml], new: &[Yaml]) -> Option<Vec<Yaml>> {
    let empty = Vec::new();
    let base = base.unwrap_or(&empty);
    if !live.iter().chain(new).chain(base).all(Yaml::is_string) {
        return None;
    }
    let mut out: Vec<Yaml> = live.iter().filter(|w| !base.contains(w) || new.contains(w)).cloned().collect();
    out.extend(new.iter().filter(|w| !base.contains(w) && !live.contains(w)).cloned());
    Some(out)
}

/// A list whose items are named by `key`, merged item by item in the live one's order, with the new version's at its end.
fn merged_list(base: &[Yaml], live: &[Yaml], new: &[Yaml], key: &str) -> Vec<Yaml> {
    let name = |y: &Yaml| get(y, key).and_then(Yaml::as_str).unwrap_or_default().to_string();
    let find = |list: &[Yaml], wanted: &str| list.iter().find(|y| name(y) == wanted).cloned();
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for item in live {
        let this = name(item);
        // A second of the same name is the firm's own, such as a type's binding to another source.
        if seen.contains(&this) {
            out.push(item.clone());
            continue;
        }
        out.extend(merged(find(base, &this).as_ref(), Some(item), find(new, &this).as_ref(), 0));
        seen.push(this);
    }
    for item in new {
        let this = name(item);
        if !seen.contains(&this) && find(base, &this).is_none() {
            out.push(item.clone());
        }
    }
    out
}

/// Keeps a type's security with its members: one that stayed though the app's new version hasn't got it keeps who may
/// read or run it, and what's said of one that's gone goes.
pub(crate) fn keep_security(ty: &mut Yaml, live: Option<&Yaml>, new: &Yaml) {
    let has = |y: Option<&Yaml>, section: &str, name: &str| y.and_then(|y| get(y, section)).and_then(|s| get(s, name)).is_some();
    let said = |y: Option<&Yaml>, section: &str, name: &str| y.and_then(|y| get(y, "security")).and_then(|s| get(s, section)).and_then(|s| get(s, name)).cloned();
    let members: Vec<(&str, Vec<String>)> = MEMBERS
        .iter()
        .map(|section| (*section, get(ty, section).and_then(Yaml::as_mapping).into_iter().flatten().filter_map(|(k, _)| k.as_str()).map(str::to_string).collect()))
        .collect();
    let Some(t) = ty.as_mapping_mut() else { return };
    for (section, names) in members {
        for name in &names {
            if !has(Some(new), section, name)
                && let Some(requirement) = said(live, section, name)
                && let Some(security) = t.entry(yaml_string("security")).or_insert_with(|| Yaml::Mapping(Mapping::new())).as_mapping_mut()
                && let Some(list) = security.entry(yaml_string(section)).or_insert_with(|| Yaml::Mapping(Mapping::new())).as_mapping_mut()
            {
                list.insert(yaml_string(name.clone()), requirement);
            }
        }
        let Some(security) = t.get_mut("security").and_then(Yaml::as_mapping_mut) else { continue };
        if let Some(list) = security.get_mut(section).and_then(Yaml::as_mapping_mut) {
            // Only what's said of a member that went: a link another type declares to this one is named here too.
            list.retain(|k, _| k.as_str().is_some_and(|k| names.iter().any(|n| n == k) || !has(live, section, k)));
            if list.is_empty() {
                security.remove(section);
            }
        }
    }
}

/// Whether a property is required follows the live model in all three versions, since an update itself takes it off a
/// property that's new: it isn't what makes one the firm's own.
fn settle_required(base: &mut Yaml, live: &Yaml, new: &mut Yaml) {
    for (name, property) in get(live, "properties").and_then(Yaml::as_mapping).into_iter().flatten() {
        let required = get(property, "required").cloned();
        if get(base, "properties").and_then(|p| p.as_mapping()?.get(name)).is_none_or(|was| get(was, "required").cloned() == required) {
            continue;
        }
        for ty in [&mut *base, &mut *new] {
            if let Some(p) = ty.get_mut("properties").and_then(|p| p.get_mut(name)).and_then(Yaml::as_mapping_mut) {
                match &required {
                    Some(required) => p.insert(yaml_string("required"), required.clone()),
                    None => p.remove("required"),
                };
            }
        }
    }
}

/// A property a type gains whose records are there already isn't required, since none of them has a value for it.
fn not_required(ty: &mut Yaml, live: &Yaml) {
    let had = |name: &Yaml| get(live, "properties").and_then(Yaml::as_mapping).is_some_and(|m| m.contains_key(name));
    for (name, property) in ty.get_mut("properties").and_then(Yaml::as_mapping_mut).into_iter().flatten() {
        if !had(name)
            && let Some(p) = property.as_mapping_mut()
            && p.get("required").and_then(Yaml::as_bool) == Some(true)
        {
            p.insert(yaml_string("required"), Yaml::Bool(false));
        }
    }
}

fn steps(text: Option<&str>) -> Vec<Yaml> {
    let doc: Yaml = text.and_then(|t| serde_norway::from_str(t).ok()).unwrap_or(Yaml::Null);
    get(&doc, "transforms").and_then(Yaml::as_sequence).cloned().unwrap_or_default()
}

/// Works out the change that updates an installed app: `record` is what its install recorded, `was` the pack it was
/// installed from, and `pack` its new version. Its types keep the names and links they have, and `more` says how any
/// the new version adds join the model. `needed` is what the install of each app it needs recorded.
#[allow(clippy::too_many_arguments)]
pub fn update(live: &sepia_ontology::Inputs, live_bindings: &str, live_transforms: Option<&str>, record: &Value, was: &Pack, pack: &Pack, more: &Value, needed: &[Value]) -> Result<Updated, String> {
    let app_name = record["name"].as_str().unwrap_or(&pack.id).to_string();
    // The model without the app, with everything else as it is now, which both versions of the app are installed into.
    let ontology = uninstall(&live.ontology, record)?;
    let bindings = uninstall_bindings(live_bindings, record)?;
    let connectors = uninstall_connectors(&live.connectors, record, &bindings);
    let transforms = uninstall_transforms(live_transforms, record)?;
    let mut installed = was.clone();
    let mut entries = serde_json::to_value(get(&was.app, "entries")).unwrap_or(Value::Null);
    super::mend_views(&mut entries);
    if let (Some(app), Ok(entries)) = (installed.app.as_mapping_mut(), serde_norway::to_value(&entries)) {
        app.insert(yaml_string("entries"), entries);
    }
    let was = &installed;
    let base = install_with(&ontology, &bindings, &connectors, was, &joins_of(record, was, &Value::Null), needed)
        .map_err(|why| format!("Sepia can't tell what {app_name} put in the model from what was changed since, so it can't be updated: {why} Uninstall it and install it again. Its records stay."))?;
    // A system's profile another app uses too is updated for both, as long as it's still the one this app brought.
    let text = |s: &str| s.replace("\r\n", "\n");
    let of = |p: &Pack, system: &str| p.connectors.iter().find(|(n, _)| n == system).map(|(_, t)| t.clone());
    let to_update: Vec<(String, String)> = connectors
        .iter()
        .map(|(system, profile)| match (of(was, system), of(pack, system)) {
            (Some(old), Some(new)) if text(&old) == text(profile) => (system.clone(), new),
            _ => (system.clone(), profile.clone()),
        })
        .collect();
    let new = install_with(&ontology, &bindings, &to_update, pack, &joins_of(record, pack, more), needed)?;

    let yaml = |text: &str| -> Result<Yaml, String> { serde_norway::from_str(text).map_err(|e| format!("The model isn't YAML: {e}")) };
    let (base_doc, live_doc, mut document) = (yaml(&base.ontology)?, yaml(&live.ontology)?, yaml(&new.ontology)?);
    let types = |doc: &Yaml| get(doc, "object_types").and_then(Yaml::as_mapping).cloned().unwrap_or_default();
    let (base_types, live_types, new_types) = (types(&base_doc), types(&live_doc), types(&document));
    let mut after = Mapping::new();
    // Each type keeps its place, and the new version's own come last. One the new version hasn't got goes.
    for name in live_types.keys().filter(|k| new_types.contains_key(*k)).chain(new_types.keys().filter(|k| !live_types.contains_key(*k))) {
        let (mut was, now, mut next) = (base_types.get(name).cloned(), live_types.get(name), new_types[name].clone());
        if let (Some(was), Some(now)) = (&mut was, now) {
            settle_required(was, now, &mut next);
        }
        // A type the firm took out of the app stays out.
        let Some(mut ty) = merged(was.as_ref(), now, Some(&next), 2) else { continue };
        if let Some(now) = now.filter(|now| *now != &ty) {
            keep_security(&mut ty, Some(now), &next);
            not_required(&mut ty, now);
        }
        after.insert(name.clone(), ty);
    }
    let gone: Vec<String> = new_types.keys().filter(|k| !after.contains_key(*k)).filter_map(Yaml::as_str).map(str::to_string).collect();
    document.as_mapping_mut().ok_or("The live model isn't a map.")?.insert(yaml_string("object_types"), Yaml::Mapping(after));

    let (base_bound, live_bound, mut bound) = (yaml(&base.bindings)?, yaml(live_bindings)?, yaml(&new.bindings)?);
    if let Some(top) = bound.as_mapping_mut() {
        let map = |doc: &Yaml| get(doc, "sources").and_then(Yaml::as_mapping).cloned().unwrap_or_default();
        let list = |doc: &Yaml| get(doc, "bindings").and_then(Yaml::as_sequence).cloned().unwrap_or_default();
        let sources = merged_maps(Some(&map(&base_bound)), &map(&live_bound), &map(&Yaml::Mapping(top.clone())), 1);
        let filled = merged_list(&list(&base_bound), &list(&live_bound), &list(&Yaml::Mapping(top.clone())), "object_type");
        top.insert(yaml_string("sources"), Yaml::Mapping(sources));
        top.insert(yaml_string("bindings"), Yaml::Sequence(filled));
    }

    let find = |list: &[(String, String)], system: &str| list.iter().find(|(n, _)| n == system).map(|(_, t)| text(t));
    let mut profiles: Vec<(String, String)> = Vec::new();
    for (system, profile) in &live.connectors {
        match (find(&base.connectors, system), find(&new.connectors, system)) {
            (Some(old), next) if old == text(profile) => profiles.extend(next.map(|next| (system.clone(), next))),
            _ => profiles.push((system.clone(), profile.clone())),
        }
    }
    profiles.extend(new.connectors.iter().filter(|(system, _)| find(&live.connectors, system).is_none() && find(&base.connectors, system).is_none()).cloned());

    let (base_steps, new_steps) = (install_transforms(transforms.as_deref(), was)?, install_transforms(transforms.as_deref(), pack)?);
    let staged = merged_list(&steps(base_steps.as_deref()), &steps(live_transforms), &steps(new_steps.as_deref()), "name");
    let transforms = if staged.is_empty() {
        None
    } else {
        let mut doc = Mapping::new();
        doc.insert(yaml_string("transforms"), Yaml::Sequence(staged));
        Some(serde_norway::to_string(&doc).map_err(|e| format!("The transforms can't be written: {e}"))?)
    };

    // The app's tabs, with those changed from its settings kept, and who installed it.
    let mut kept = new.record.clone();
    let as_yaml = |v: &Value| serde_norway::to_value(v).unwrap_or(Yaml::Null);
    for key in ["name", "icon", "summary"] {
        if record[key] != base.record[key] {
            kept[key] = record[key].clone();
        }
    }
    for (key, name) in [("entries", "name"), ("agents", "id")] {
        let list = |v: &Value| as_yaml(&v[key]).as_sequence().cloned().unwrap_or_default();
        kept[key] = serde_json::to_value(merged_list(&list(&base.record), &list(record), &list(&new.record), name)).map_err(|e| e.to_string())?;
    }
    if !gone.is_empty() {
        let left: Vec<String> = strings(Some(&as_yaml(&kept["added"]))).into_iter().filter(|t| !gone.contains(t)).collect();
        kept["added"] = json!(left);
        if let Some(types) = kept["types"].as_object_mut() {
            types.retain(|_, went| went.as_str().is_some_and(|w| !gone.iter().any(|g| g == w)));
        }
    }
    for key in ["installed_by", "bindings_removed", "views_changed_by", "views_change"] {
        if !record[key].is_null() {
            kept[key] = record[key].clone();
        }
    }
    kept["updated_from"] = record["version"].clone();

    let ontology = serde_norway::to_string(&document).map_err(|e| format!("The model with the app updated can't be written: {e}"))?;
    let bindings = serde_norway::to_string(&bound).map_err(|e| format!("The bindings can't be written: {e}"))?;
    Ok(Updated { installed: Installed { ontology, bindings, connectors: profiles, record: kept }, transforms })
}

/// What an update changes in the model, in words, for its change's summary: the types it adds, changes and takes out,
/// and its tabs.
pub fn update_changes(live: &str, after: &str, before: &Value, record: &Value) -> Vec<String> {
    let types = |text: &str| -> Mapping { serde_norway::from_str::<Yaml>(text).ok().and_then(|doc| get(&doc, "object_types").and_then(Yaml::as_mapping).cloned()).unwrap_or_default() };
    let (was, now) = (types(live), types(after));
    let names = |list: Vec<&Yaml>| list.into_iter().filter_map(Yaml::as_str).collect::<Vec<_>>().join(", ");
    let mut said = Vec::new();
    let added = names(now.keys().filter(|k| !was.contains_key(*k)).collect());
    let changed = names(now.keys().filter(|k| was.get(*k).is_some_and(|w| *w != now[*k])).collect());
    let gone = names(was.keys().filter(|k| !now.contains_key(*k)).collect());
    for (what, which) in [("adds", added), ("changes", changed), ("takes out", gone)] {
        if !which.is_empty() {
            said.push(format!("{what} {which}"));
        }
    }
    said.extend(super::view_changes(before, record));
    said
}
