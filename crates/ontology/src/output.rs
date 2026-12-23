//! The compiled model: the ontology with every security requirement worked out, plus the catalog that
//! model search and the agent toolkit read. Storage and query plans are added in later build steps.

use crate::check::{Checker, Need};
use crate::infer::Read;
use crate::model::*;
use serde_json::{Map, Value, json};

fn need_json(c: &Checker<'_>, need: &Need) -> Value {
    json!({
        "level": c.ont.levels.get(need.level).cloned().unwrap_or_default(),
        "compartments": need.compartments.iter().collect::<Vec<_>>(),
    })
}

fn reads_json(reads: &[Read]) -> Value {
    Value::Array(
        reads
            .iter()
            .filter_map(|r| match r {
                Read::Member { ty, name } => Some(Value::String(format!("{ty}.{name}"))),
                Read::Param { .. } => None,
            })
            .collect(),
    )
}

fn eyes_json(eyes: &Eyes) -> Value {
    match eyes {
        Eyes::Fixed(n) => json!(n),
        Eyes::ByLevel(map) => json!(map),
        Eyes::When(cases) => json!(cases
            .iter()
            .map(|c| match &c.when {
                Some(when) => json!({ "when": when, "eyes": eyes_json(&c.eyes) }),
                None => json!({ "eyes": eyes_json(&c.eyes) }),
            })
            .collect::<Vec<_>>()),
    }
}

pub fn model(c: &Checker<'_>, version: &str) -> Value {
    let mut types = Map::new();
    let mut catalog = Vec::new();
    for (ty, t) in &c.ont.object_types {
        types.insert(ty.clone(), object_type(c, ty, t));
        let mut entry = |kind: &str, name: String, meaning: &str, aliases: &[String], need: &Need| {
            catalog.push(json!({
                "kind": kind,
                "name": name,
                "meaning": meaning,
                "aliases": aliases,
                "requires": need_json(c, need),
            }));
        };
        entry("object_type", ty.clone(), &t.meaning, &t.aliases, &c.read_need(ty));
        for (name, p) in &t.properties {
            entry("property", format!("{ty}.{name}"), &p.meaning, &p.aliases, &c.member_need(ty, name));
        }
        for (name, f) in &t.functions {
            let kind = if f.over == "set" { "metric" } else { "function" };
            entry(kind, format!("{ty}.{name}"), &f.meaning, &f.aliases, &c.member_need(ty, name));
        }
        for (name, a) in &t.actions {
            entry("action", format!("{ty}.{name}"), &a.meaning, &a.aliases, &c.run_need(ty, name));
        }
        for (name, r) in &t.rules {
            entry("rule", format!("{ty}.{name}"), &r.meaning, &r.aliases, &c.member_need(ty, name));
        }
        for (name, l) in &t.links {
            entry("link", format!("{ty}.{name}"), &l.meaning, &l.aliases, &c.member_need(ty, name));
            // The other side of a link is worth finding too, and says what it's the other side of.
            let inverse = format!("The {ty} records whose `{name}` is this one. {}", l.meaning);
            entry("link", format!("{}.{}", l.to, l.inverse), &inverse, &[], &c.member_need(&l.to, &l.inverse));
        }
    }
    let mut model = json!({
        "language": c.ont.language,
        "version": version,
        "levels": c.ont.levels,
        "compartments": c.ont.compartments,
        "object_types": types,
        "catalog": catalog,
    });
    // Only a 0.2 model has these, so a 0.1 model reads as it always has.
    if c.ont.is_0_2() {
        model["needs_capability"] = json!(c.ont.needs_capability);
        model["optional_capability"] = json!(c.ont.optional_capability);
        let declared: Map<String, Value> = c
            .ont
            .capabilities
            .iter()
            .map(|(name, cap)| (name.clone(), json!({ "meaning": cap.meaning, "fills": cap.fills, "operations": cap.operations.keys().collect::<Vec<_>>() })))
            .collect();
        model["capabilities"] = Value::Object(declared);
    }
    model
}

/// What a 0.2 action says beyond a 0.1 one, added to its entry only where it says it.
fn app_clauses(entry: &mut Value, a: &Action) {
    if let Some(delay) = a.delay_seconds {
        entry["delay_seconds"] = json!(delay);
    }
    if let Some(f) = &a.freeze {
        entry["freeze"] = json!({ "parts": f.parts, "corrections": f.corrections });
    }
    if let Some(s) = &a.sequence {
        entry["sequence"] = json!({ "property": s.property, "pattern": s.pattern });
    }
    if let Some(r) = &a.render {
        entry["render"] = json!({
            "template": r.template,
            "include": r.include,
            "einvoice": r.einvoice.as_ref().map(|e| json!({ "profile": e.profile, "template": e.template })),
            "file_name": r.file_name,
        });
    }
    if let Some(capability) = &a.archive_to {
        entry["archive_to"] = json!(capability);
    }
    if let Some(p) = &a.public {
        entry["public"] = json!({
            "kind": p.kind,
            "name": p.name,
            "label": p.label,
            "summary": p.summary,
            "signer": { "name": p.signer_name, "email": p.signer_email },
            "shows": p.shows,
            "template": p.template,
            "fields": p.fields.iter().map(|f| json!({ "param": f.param, "label": f.label })).collect::<Vec<_>>(),
            "set": p.set,
        });
    }
    let deletes: Vec<&String> = a.effects.iter().chain(a.on_done.iter()).filter_map(|e| if let Effect::Delete(v) = e { Some(v) } else { None }).collect();
    if !deletes.is_empty() {
        entry["deletes"] = json!(deletes);
    }
}

fn object_type(c: &Checker<'_>, ty: &str, t: &ObjectType) -> Value {
    let reads = c.reads.borrow();
    let properties: Map<String, Value> = t
        .properties
        .iter()
        .map(|(name, p)| {
            (
                name.clone(),
                json!({
                    "type": p.ty,
                    "of": p.of,
                    "values": p.values,
                    "unit": p.unit,
                    "required": p.required,
                    "search": p.search,
                    "personal": p.personal,
                    "untrusted": p.ty == "text",
                    "requires": need_json(c, &c.member_need(ty, name)),
                }),
            )
        })
        .collect();
    let links: Map<String, Value> = t
        .links
        .iter()
        .map(|(name, l)| {
            (
                name.clone(),
                json!({
                    "to": l.to,
                    "cardinality": l.cardinality,
                    "inverse": l.inverse,
                    "inverse_cardinality": l.inverse_cardinality,
                    "required": l.required,
                    "requires": need_json(c, &c.member_need(ty, name)),
                }),
            )
        })
        .collect();
    let functions: Map<String, Value> = t
        .functions
        .iter()
        .map(|(name, f)| {
            let key = format!("{ty}.{name}");
            (
                name.clone(),
                json!({
                    "over": f.over,
                    "returns": f.returns,
                    "of": f.of,
                    "unit": f.unit,
                    "expression": f.expression,
                    "reads": reads_json(reads.get(&key).map(Vec::as_slice).unwrap_or_default()),
                    "requires": need_json(c, &c.member_need(ty, name)),
                }),
            )
        })
        .collect();
    let rules: Map<String, Value> = t
        .rules
        .iter()
        .map(|(name, r)| {
            let key = format!("{ty}.{name}");
            let mut rule = json!({
                "kind": r.kind,
                "condition": r.must.as_ref().or(r.when.as_ref()),
                "severity": r.severity,
                "suggests": r.suggests,
                "reads": reads_json(reads.get(&key).map(Vec::as_slice).unwrap_or_default()),
                "requires": need_json(c, &c.member_need(ty, name)),
            });
            // Only a threshold has these, so the model of every other rule reads as it always has.
            if r.kind == "threshold" {
                rule["measure"] = json!(r.measure);
                rule["by"] = json!(r.by);
                rule["where"] = json!(r.filter);
                rule["above"] = json!(r.above);
                rule["below"] = json!(r.below);
            }
            // Only a flag with a value has this, so every other rule reads as it always has.
            if let Some(value) = &r.value {
                rule["value"] = json!({
                    "expression": value,
                    "reads": reads_json(reads.get(&crate::check::value_key(ty, name)).map(Vec::as_slice).unwrap_or_default()),
                    "requires": need_json(c, &c.value_need(ty, name)),
                });
            }
            (name.clone(), rule)
        })
        .collect();
    let actions: Map<String, Value> = t
        .actions
        .iter()
        .map(|(name, a)| {
            let entry = t.security.actions.get(name);
            let mut action = json!({
                    "use_when": a.use_when,
                    "context": a.context,
                    "allowed_if": a.allowed_if,
                    "target": a.target,
                    "calls": a.effects.iter().find_map(|e| match e {
                        Effect::Call { system, operation, .. } => Some(format!("{system}.{operation}")),
                        _ => None,
                    }),
                    "params": a.params.keys().collect::<Vec<_>>(),
                    "irreversible": matches!(a.undo, Undo::Irreversible),
                    "run": need_json(c, &c.run_need(ty, name)),
                    "eyes": entry.map(|e| eyes_json(&e.eyes)),
            });
            app_clauses(&mut action, a);
            (name.clone(), action)
        })
        .collect();
    let raises: Vec<Value> = t
        .security
        .raise
        .iter()
        .map(|r| match r {
            Raise::When { when, to } => json!({ "when": when, "to": to }),
            Raise::From { link } => json!({ "from": link }),
        })
        .collect();
    json!({
        "title": t.title,
        "icon": t.icon,
        "key_properties": t.key_properties,
        "shows_first": { "parts": t.shows_first.parts, "measures": t.shows_first.measures },
        "when": match &t.when {
            None => serde_json::Value::Null,
            Some(When::At(at)) => serde_json::json!({ "at": at }),
            Some(When::Span { from, to }) => serde_json::json!({ "from": from, "to": to }),
        },
        "identity": t.identity,
        "implements": t.implements.iter().map(|i| &i.interface).collect::<Vec<_>>(),
        "read": need_json(c, &c.read_need(ty)),
        "raise": raises,
        "properties": properties,
        "links": links,
        "functions": functions,
        "rules": rules,
        "actions": actions,
    })
}
