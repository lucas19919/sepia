//! What's listed and installable: the packs in a folder, the apps a published model has installed, whether a pack
//! installs into the live model, and the summaries a model drafts a pack against.

use super::{Installed, Pack, check_pack, check_views, get, install_transforms, install_with, read_pack};
use sepia_ontology::model::Ontology;
use serde_json::{Value, json};
use serde_norway::Value as Yaml;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Installs a pack into the live model without keeping anything, as a check: the install has to work out, the model it
/// makes has to compile, and every view has to fit it. Says what the install would do, or every problem found, each with
/// its fix. `needed` is what the install of each app it needs recorded.
pub fn dry_run(live: &sepia_ontology::Inputs, pack: &Pack, joins: &Value, needed: &[Value]) -> Result<Value, Vec<String>> {
    dry_run_with(live, None, pack, joins, needed)
}

/// The same, given the live model's `transforms.yaml`, which a pack's own steps are added to.
pub fn dry_run_with(live: &sepia_ontology::Inputs, live_transforms: Option<&str>, pack: &Pack, joins: &Value, needed: &[Value]) -> Result<Value, Vec<String>> {
    let live_bindings = live.bindings.clone().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| "language: \"0.1\"\nsources: {}\nbindings: []\n".to_string());
    let shape = check_pack(pack);
    if !shape.is_empty() {
        return Err(shape);
    }
    let installed = install_with(&live.ontology, &live_bindings, &live.connectors, pack, joins, needed).map_err(|why| vec![why])?;
    let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors: installed.connectors.clone() }).map_err(|outcome| {
        outcome.errors.iter().take(10).map(|d| format!("With the app installed, the model doesn't compile at {}: {} {}", d.path, d.message, d.fix)).collect::<Vec<_>>()
    })?;
    let mut problems = installed_problems(&installed, &compiled);
    let transforms = install_transforms(live_transforms, pack).map_err(|why| vec![why])?;
    problems.extend(floor_problems(&compiled, transforms.as_deref()));
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(json!({ "adds": installed.record["added"], "links": installed.record["links"], "taken_over": installed.record["taken_over"], "types": installed.record["types"] }))
}

/// What's wrong with an installed pack against the model it makes, each with its fix: its views, and what it means,
/// whether its app.yaml or the language says it: its documents, public pages, undo windows and grids.
pub fn installed_problems(installed: &Installed, compiled: &sepia_ontology::Compiled) -> Vec<String> {
    let record = crate::meaning::of_record(&installed.record, &compiled.ontology);
    let views = serde_norway::to_value(json!({ "name": record["name"], "icon": record["icon"], "entries": record["entries"], "agents": record["agents"] })).unwrap_or(Yaml::Null);
    let mut problems = check_views(&views, &compiled.ontology);
    problems.extend(crate::documents::check(&record, &compiled.ontology));
    problems.extend(crate::waits::check(&record, &compiled.ontology));
    problems.extend(crate::parts::check(&record, &compiled.ontology));
    problems
}

/// What a model's staged transforms fill that's less protected than the sources they read, as the language refuses for
/// a binding that reads a source directly, each with its fix. Empty without a `transforms.yaml`.
pub fn floor_problems(compiled: &sepia_ontology::Compiled, transforms: Option<&str>) -> Vec<String> {
    let (Some(text), Some(bindings)) = (transforms, compiled.bindings.as_ref()) else { return Vec::new() };
    let sources: Vec<String> = bindings.sources.keys().cloned().collect();
    match crate::transforms::parse(text, &sources) {
        Ok(steps) => crate::transforms::below_floor(&compiled.ontology, bindings, &steps),
        Err(found) => found.into_iter().map(|p| format!("transforms.yaml can't be read at `{}`: {} {}", p.path, p.message, p.fix)).collect(),
    }
}

/// Every pack in a folder, by name. A folder that isn't a pack is left out.
pub fn read_packs(dir: &Path) -> Vec<Result<Pack, String>> {
    let mut found: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join("app.yaml").is_file()).collect();
    found.sort();
    found.iter().map(|p| read_pack(p)).collect()
}

/// The apps a published model has installed, from what its review kept.
pub fn installed(review: &Value) -> Vec<Value> {
    review["apps"].as_array().cloned().unwrap_or_default()
}

/// A short summary of a model's types for a model to draft against: each type's name, which installed app added
/// it, what it means, and its properties with their kinds and an enum's values, its links, actions and flags. It's the
/// model's schema only and never holds a record: nothing here reads the store. Also says how many types it holds and
/// which apps they came from.
pub fn model_summary(ont: &Ontology, installed: &[Value]) -> (String, Value) {
    let mut from_app: BTreeMap<String, (String, String)> = BTreeMap::new();
    for record in installed {
        let id = record["app"].as_str().unwrap_or_default().to_string();
        let name = record["name"].as_str().map(str::to_string).unwrap_or_else(|| id.clone());
        for went in record["types"].as_object().into_iter().flatten().filter_map(|(_, v)| v.as_str()) {
            from_app.insert(went.to_string(), (id.clone(), name.clone()));
        }
    }
    let mut text = String::new();
    let mut apps = BTreeSet::new();
    for (name, t) in &ont.object_types {
        match from_app.get(name) {
            Some((id, app)) => {
                apps.insert(app.clone());
                text.push_str(&format!("{name} (from the app {app}, id `{id}`)"));
            }
            None => text.push_str(name),
        }
        if !t.meaning.trim().is_empty() {
            text.push_str(&format!(": {}", t.meaning.trim()));
        }
        text.push('\n');
        let properties: Vec<String> = t
            .properties
            .iter()
            .map(|(n, p)| if p.ty == "enum" && !p.values.is_empty() { format!("{n} enum [{}]", p.values.join(", ")) } else { format!("{n} {}", p.ty) })
            .collect();
        if !properties.is_empty() {
            text.push_str(&format!("  properties: {}\n", properties.join(", ")));
        }
        let links: Vec<String> = t.links.iter().map(|(n, l)| format!("{n} -> {} ({})", l.to, if l.cardinality.is_empty() { "one" } else { &l.cardinality })).collect();
        if !links.is_empty() {
            text.push_str(&format!("  links: {}\n", links.join(", ")));
        }
        if !t.actions.is_empty() {
            text.push_str(&format!("  actions: {}\n", t.actions.keys().cloned().collect::<Vec<_>>().join(", ")));
        }
        let flags: Vec<&String> = t.rules.iter().filter(|(_, r)| r.kind == "flag").map(|(n, _)| n).collect();
        if !flags.is_empty() {
            text.push_str(&format!("  flags: {}\n", flags.iter().map(|f| f.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }
    let read = json!({ "types": ont.object_types.len(), "from": apps.into_iter().collect::<Vec<_>>(), "records": 0 });
    (text, read)
}

/// What a drafted pack adds, for a person to read before it's saved: its types with what each means, the links
/// from them to the model's types, its tabs, its actions and its rules, and how many of each.
pub fn pack_outline(pack: &Pack) -> Value {
    let own: BTreeSet<&str> = pack.types.keys().filter_map(Yaml::as_str).collect();
    let (mut types, mut links, mut actions, mut rules) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (name, t) in &pack.types {
        let name = name.as_str().unwrap_or_default();
        types.push(json!({ "type": name, "meaning": get(t, "meaning").and_then(Yaml::as_str) }));
        for (link, l) in get(t, "links").and_then(Yaml::as_mapping).into_iter().flatten() {
            let to = get(l, "to").and_then(Yaml::as_str).unwrap_or_default();
            if !own.contains(to) {
                links.push(json!({ "type": name, "link": link.as_str(), "to": to }));
            }
        }
        for (action, _) in get(t, "actions").and_then(Yaml::as_mapping).into_iter().flatten() {
            actions.push(json!({ "type": name, "action": action.as_str() }));
        }
        for (rule, r) in get(t, "rules").and_then(Yaml::as_mapping).into_iter().flatten() {
            rules.push(json!({ "type": name, "rule": rule.as_str(), "meaning": get(r, "meaning").and_then(Yaml::as_str) }));
        }
    }
    let tabs: Vec<Value> = get(&pack.app, "entries")
        .and_then(Yaml::as_sequence)
        .into_iter()
        .flatten()
        .map(|e| json!({ "name": get(e, "name").and_then(Yaml::as_str), "label": get(e, "label").and_then(Yaml::as_str), "view": get(e, "view").and_then(Yaml::as_str), "type": get(e, "type").and_then(Yaml::as_str) }))
        .collect();
    json!({
        "name": get(&pack.app, "name").and_then(Yaml::as_str),
        "counts": { "types": types.len(), "tabs": tabs.len(), "actions": actions.len(), "rules": rules.len() },
        "types": types, "links": links, "tabs": tabs, "actions": actions, "rules": rules,
    })
}
