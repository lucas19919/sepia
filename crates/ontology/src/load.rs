//! Reads the YAML by hand rather than deriving it, so one run reports every shape problem at once,
//! each with its path and a fix, instead of stopping at the first.

use crate::diag::{Diags, name_fix};
use crate::model::*;
use indexmap::IndexMap;
use serde_norway::{Mapping, Value};
use std::collections::BTreeSet;

pub fn parse_yaml(text: &str, file: &str, d: &mut Diags) -> Option<Value> {
    match serde_norway::from_str::<Value>(text) {
        Ok(v) => Some(v),
        Err(e) => {
            d.error("yaml", file, format!("This isn't valid YAML: {e}"), "Fix the YAML at the line named.");
            None
        }
    }
}

/// `eyes` as one number, or a map from level to number.
fn plain_eyes(v: &Value) -> Eyes {
    match v {
        Value::Mapping(map) => Eyes::ByLevel(map.iter().map(|(k, n)| (key_text(k), n.as_i64().unwrap_or(-1))).collect()),
        n => Eyes::Fixed(n.as_i64().unwrap_or(-1)),
    }
}

fn key_text(k: &Value) -> String {
    scalar_text(k).unwrap_or_default()
}

fn scalar_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Null => Some("null".to_string()),
        _ => None,
    }
}

fn child(path: &str, key: &str) -> String {
    if path.is_empty() { key.to_string() } else { format!("{path}.{key}") }
}

fn mapping<'a>(v: &'a Value, path: &str, d: &mut Diags) -> Option<&'a Mapping> {
    match v {
        Value::Mapping(m) => Some(m),
        _ => {
            d.error("wrong_shape", path, "This should be a map of keys and values.", "Write it as `key: value` pairs.");
            None
        }
    }
}

fn check_keys(m: &Mapping, path: &str, allowed: &[&str], d: &mut Diags) {
    for k in m.keys() {
        let key = key_text(k);
        if !allowed.contains(&key.as_str()) {
            d.error(
                "unknown_key",
                &child(path, &key),
                format!("`{key}` isn't a key here."),
                name_fix(&key, allowed.iter().copied()),
            );
        }
    }
}

fn require_text(m: &Mapping, key: &str, path: &str, d: &mut Diags) -> String {
    match m.get(key) {
        Some(v) => text_value(v, &child(path, key), d),
        None => {
            d.error("missing_key", &child(path, key), format!("`{key}` is required here."), format!("Add `{key}`."));
            String::new()
        }
    }
}

fn text_value(v: &Value, path: &str, d: &mut Diags) -> String {
    scalar_text(v).unwrap_or_else(|| {
        d.error("wrong_shape", path, "This should be a single value.", "Write one value, not a list or a map.");
        String::new()
    })
}

fn optional_text(m: &Mapping, key: &str, path: &str, d: &mut Diags) -> Option<String> {
    m.get(key).map(|v| text_value(v, &child(path, key), d))
}

fn optional_bool(m: &Mapping, key: &str, default: bool, path: &str, d: &mut Diags) -> bool {
    match m.get(key) {
        None => default,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            d.error("wrong_shape", &child(path, key), format!("`{key}` should be true or false."), "Write `true` or `false`.");
            default
        }
    }
}

fn optional_int(m: &Mapping, key: &str, path: &str, d: &mut Diags) -> Option<i64> {
    match m.get(key) {
        None => None,
        Some(v) => match v.as_i64() {
            Some(n) => Some(n),
            None => {
                d.error("wrong_shape", &child(path, key), format!("`{key}` should be a whole number."), "Write a whole number.");
                None
            }
        },
    }
}

fn text_list(m: &Mapping, key: &str, path: &str, d: &mut Diags) -> Vec<String> {
    match m.get(key) {
        None => Vec::new(),
        Some(Value::Sequence(items)) => items.iter().map(|v| text_value(v, &child(path, key), d)).collect(),
        Some(_) => {
            d.error("wrong_shape", &child(path, key), format!("`{key}` should be a list."), "Write it as `[a, b]`.");
            Vec::new()
        }
    }
}

fn entries<'a>(m: &'a Mapping, key: &str, path: &str, d: &mut Diags) -> Vec<(String, &'a Value, String)> {
    let here = child(path, key);
    match m.get(key) {
        None => Vec::new(),
        Some(v) => match mapping(v, &here, d) {
            Some(inner) => inner
                .iter()
                .map(|(k, val)| {
                    let name = key_text(k);
                    let at = child(&here, &name);
                    (name, val, at)
                })
                .collect(),
            None => Vec::new(),
        },
    }
}

fn expression_map(m: &Mapping, key: &str, path: &str, d: &mut Diags) -> IndexMap<String, String> {
    entries(m, key, path, d).into_iter().map(|(name, v, at)| (name, text_value(v, &at, d))).collect()
}

/// Meaning has its own error code, because rule 8 is about what an agent can read.
fn meaning(m: &Mapping, path: &str, d: &mut Diags) -> String {
    match m.get("meaning") {
        Some(v) => {
            let text = text_value(v, &child(path, "meaning"), d);
            if text.trim().is_empty() {
                d.error("missing_meaning", path, "`meaning` is empty.", "Say what this is in a sentence, because an agent reads it.");
            }
            text
        }
        None => {
            d.error("missing_meaning", path, "This has no `meaning`.", "Add `meaning`: what this is, in a sentence. An agent reads it.");
            String::new()
        }
    }
}

fn requirement(v: &Value, path: &str, d: &mut Diags) -> Requirement {
    let Some(m) = mapping(v, path, d) else { return Requirement::default() };
    check_keys(m, path, &["level", "compartments"], d);
    Requirement {
        level: optional_text(m, "level", path, d).unwrap_or_default(),
        compartments: text_list(m, "compartments", path, d).into_iter().collect::<BTreeSet<_>>(),
    }
}

pub fn ontology(v: &Value, d: &mut Diags) -> Ontology {
    let mut out = Ontology::default();
    let Some(m) = mapping(v, "", d) else { return out };
    check_keys(
        m,
        "",
        &["language", "levels", "compartments", "interfaces", "documents", "capabilities", "needs_capability", "optional_capability", "object_types"],
        d,
    );
    out.language = require_text(m, "language", "", d);
    for (name, val, at) in entries(m, "capabilities", "", d) {
        out.capabilities.insert(name, capability(val, &at, d));
    }
    for key in ["needs_capability", "optional_capability"] {
        let names = m.get(key).map(|v| string_or_list(v, key, d)).unwrap_or_default();
        if key == "needs_capability" { out.needs_capability = names } else { out.optional_capability = names }
    }
    out.levels = text_list(m, "levels", "", d);
    if m.get("levels").is_none() {
        d.error("missing_key", "levels", "`levels` is required.", "Add `levels`, lowest first, such as `[internal, confidential]`.");
    }
    out.compartments = text_list(m, "compartments", "", d);
    for (name, val, at) in entries(m, "interfaces", "", d) {
        out.interfaces.insert(name, interface(val, &at, d));
    }
    if let Some(docs) = m.get("documents").and_then(|v| mapping(v, "documents", d)) {
        check_keys(docs, "documents", &["kinds"], d);
        for (name, val, at) in entries(docs, "kinds", "documents", d) {
            out.documents.insert(name, document_kind(val, &at, d));
        }
    }
    if m.get("object_types").is_none() {
        d.error("missing_key", "object_types", "`object_types` is required.", "Add at least one object type.");
    }
    for (name, val, at) in entries(m, "object_types", "", d) {
        out.object_types.insert(name, object_type(val, &at, d));
    }
    out
}

/// A capability's contract: what it's for, the interfaces the types it fills implement, and the operations every
/// system meeting it offers, written as a profile's are.
fn capability(v: &Value, path: &str, d: &mut Diags) -> Capability {
    let Some(m) = mapping(v, path, d) else { return Capability::default() };
    check_keys(m, path, &["meaning", "fills", "operations"], d);
    let mut out = Capability { meaning: meaning(m, path, d), fills: text_list(m, "fills", path, d), ..Capability::default() };
    for (name, val, at) in entries(m, "operations", path, d) {
        let Some(o) = mapping(val, &at, d) else { continue };
        out.operations.insert(name, operation(o, &at, &["params", "returns"], d));
    }
    out
}

/// The standard interfaces and capabilities every `0.2` file has, read once from the language's own text.
pub fn standard() -> &'static (IndexMap<String, Interface>, IndexMap<String, Capability>) {
    static STANDARD: std::sync::OnceLock<(IndexMap<String, Interface>, IndexMap<String, Capability>)> = std::sync::OnceLock::new();
    STANDARD.get_or_init(|| {
        let mut d = Diags::default();
        let v: Value = serde_norway::from_str(crate::STANDARD).expect("the standard interfaces are valid YAML");
        let m = v.as_mapping().expect("the standard interfaces are a map");
        let interfaces = entries(m, "interfaces", "", &mut d).into_iter().map(|(name, val, at)| (name, interface(val, &at, &mut d))).collect();
        let capabilities = entries(m, "capabilities", "", &mut d).into_iter().map(|(name, val, at)| (name, capability(val, &at, &mut d))).collect();
        assert!(d.errors.is_empty(), "the standard interfaces don't load: {:?}", d.errors);
        (interfaces, capabilities)
    })
}

fn document_kind(v: &Value, path: &str, d: &mut Diags) -> DocumentKind {
    let Some(m) = mapping(v, path, d) else { return DocumentKind::default() };
    check_keys(m, path, &["meaning", "aliases", "read"], d);
    let read = match m.get("read") {
        Some(r) => requirement(r, &child(path, "read"), d),
        None => {
            d.error("missing_key", &child(path, "read"), "A document kind needs `read`.", "Add `read: { level: ... }`.");
            Requirement::default()
        }
    };
    DocumentKind { meaning: meaning(m, path, d), read }
}

fn interface(v: &Value, path: &str, d: &mut Diags) -> Interface {
    let mut out = Interface::default();
    let Some(m) = mapping(v, path, d) else { return out };
    check_keys(m, path, &["meaning", "aliases", "properties", "links", "functions", "actions"], d);
    out.meaning = meaning(m, path, d);
    for (name, val, at) in entries(m, "properties", path, d) {
        out.properties.insert(name, property(val, &at, d));
    }
    for (name, val, at) in entries(m, "links", path, d) {
        out.links.insert(name, link(val, &at, d));
    }
    for (name, val, at) in entries(m, "functions", path, d) {
        out.functions.insert(name, function(val, &at, false, d));
    }
    out.actions = match m.get("actions") {
        Some(Value::Mapping(a)) => a.keys().map(key_text).collect(),
        _ => text_list(m, "actions", path, d),
    };
    out
}

fn object_type(v: &Value, path: &str, d: &mut Diags) -> ObjectType {
    let mut out = ObjectType::default();
    let Some(m) = mapping(v, path, d) else { return out };
    check_keys(
        m,
        path,
        &[
            "meaning", "aliases", "title", "icon", "key_properties", "shows_first", "when", "identity", "implements", "properties", "links",
            "functions", "rules", "actions", "security", "tests",
        ],
        d,
    );
    out.meaning = meaning(m, path, d);
    out.aliases = text_list(m, "aliases", path, d);
    out.title = require_text(m, "title", path, d);
    out.icon = optional_text(m, "icon", path, d);
    if let Some(icon) = &out.icon {
        let word = !icon.is_empty() && icon.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !word {
            d.error("bad_icon", &child(path, "icon"), format!("`{icon}` isn't an icon's name."), "Name it as one word in lowercase letters, with underscores between parts, such as `ship` or `file_invoice`.");
        }
    }
    out.key_properties = text_list(m, "key_properties", path, d);
    if let Some(v) = m.get("shows_first") {
        let at = child(path, "shows_first");
        if let Some(inner) = mapping(v, &at, d) {
            check_keys(inner, &at, &["parts", "measures"], d);
            out.shows_first.parts = text_list(inner, "parts", &at, d);
            out.shows_first.measures = text_list(inner, "measures", &at, d);
        }
    }
    if let Some(v) = m.get("when") {
        let at = child(path, "when");
        match v {
            Value::Mapping(inner) => {
                check_keys(inner, &at, &["from", "to"], d);
                out.when = Some(When::Span { from: require_text(inner, "from", &at, d), to: require_text(inner, "to", &at, d) });
            }
            Value::Sequence(_) => d.error(
                "wrong_shape",
                &at,
                "`when` should be one property, or a span with `from` and `to`.",
                "Write `when: happened_at` for a moment, or `when: { from: loaded_on, to: discharged_on }` for a span.",
            ),
            other => out.when = Some(When::At(text_value(other, &at, d))),
        }
    }
    if let Some(identity) = m.get("identity") {
        let at = child(path, "identity");
        match identity {
            Value::Sequence(keys) => {
                for key in keys {
                    match key {
                        Value::Sequence(parts) => out.identity.push(parts.iter().map(|p| text_value(p, &at, d)).collect()),
                        _ => d.error(
                            "wrong_shape",
                            &at,
                            "Each identity key should be a list of properties.",
                            "Write it as `- [carrier, tracking_number]`, even for one property.",
                        ),
                    }
                }
            }
            _ => d.error("wrong_shape", &at, "`identity` should be a list of keys.", "Write `- [vat_number]`."),
        }
    }
    if let Some(Value::Sequence(items)) = m.get("implements") {
        for (i, item) in items.iter().enumerate() {
            let at = format!("{path}.implements[{i}]");
            out.implements.push(match item {
                Value::Mapping(inner) => {
                    check_keys(inner, &at, &["interface", "map"], d);
                    Implements { interface: require_text(inner, "interface", &at, d), map: expression_map(inner, "map", &at, d) }
                }
                other => Implements { interface: text_value(other, &at, d), map: IndexMap::new() },
            });
        }
    }
    if m.get("properties").is_none() {
        d.error("missing_key", &child(path, "properties"), "An object type needs `properties`.", "Add `properties`.");
    }
    for (name, val, at) in entries(m, "properties", path, d) {
        out.properties.insert(name, property(val, &at, d));
    }
    for (name, val, at) in entries(m, "links", path, d) {
        out.links.insert(name, link(val, &at, d));
    }
    for (name, val, at) in entries(m, "functions", path, d) {
        out.functions.insert(name, function(val, &at, true, d));
    }
    for (name, val, at) in entries(m, "rules", path, d) {
        out.rules.insert(name, rule(val, &at, d));
    }
    for (name, val, at) in entries(m, "actions", path, d) {
        out.actions.insert(name, action(val, &at, d));
    }
    match m.get("security") {
        Some(s) => out.security = security(s, &child(path, "security"), d),
        None => d.error(
            "missing_key",
            &child(path, "security"),
            "Every object type needs `security`.",
            "Add `security` with at least `read: { level: ... }`.",
        ),
    }
    if let Some(Value::Sequence(items)) = m.get("tests") {
        for (i, item) in items.iter().enumerate() {
            let at = format!("{path}.tests[{i}]");
            let Some(t) = mapping(item, &at, d) else { continue };
            check_keys(t, &at, &["question", "uses"], d);
            out.tests.push(Test { question: require_text(t, "question", &at, d), uses: text_list(t, "uses", &at, d) });
        }
    }
    out
}

fn enum_values(m: &Mapping, path: &str, d: &mut Diags) -> Vec<String> {
    match m.get("values") {
        None => Vec::new(),
        Some(Value::Mapping(map)) => map.keys().map(key_text).collect(),
        Some(_) => text_list(m, "values", path, d),
    }
}

fn property(v: &Value, path: &str, d: &mut Diags) -> Property {
    let Some(m) = mapping(v, path, d) else { return Property::default() };
    check_keys(m, path, &["type", "meaning", "unit", "aliases", "search", "required", "values", "of", "personal"], d);
    Property {
        ty: require_text(m, "type", path, d),
        meaning: meaning(m, path, d),
        unit: optional_text(m, "unit", path, d),
        aliases: text_list(m, "aliases", path, d),
        search: optional_text(m, "search", path, d).unwrap_or_else(|| "none".to_string()),
        required: optional_bool(m, "required", false, path, d),
        values: enum_values(m, path, d),
        of: optional_text(m, "of", path, d),
        personal: optional_bool(m, "personal", false, path, d),
    }
}

fn link(v: &Value, path: &str, d: &mut Diags) -> Link {
    let Some(m) = mapping(v, path, d) else { return Link::default() };
    check_keys(m, path, &["to", "cardinality", "inverse", "inverse_cardinality", "required", "meaning", "aliases"], d);
    Link {
        to: require_text(m, "to", path, d),
        cardinality: require_text(m, "cardinality", path, d),
        inverse: require_text(m, "inverse", path, d),
        inverse_cardinality: optional_text(m, "inverse_cardinality", path, d).unwrap_or_else(|| "many".to_string()),
        required: optional_bool(m, "required", false, path, d),
        meaning: meaning(m, path, d),
        aliases: text_list(m, "aliases", path, d),
    }
}

fn function(v: &Value, path: &str, with_body: bool, d: &mut Diags) -> Function {
    let Some(m) = mapping(v, path, d) else { return Function::default() };
    check_keys(m, path, &["returns", "of", "expression", "meaning", "over", "unit", "aliases"], d);
    Function {
        returns: require_text(m, "returns", path, d),
        of: optional_text(m, "of", path, d),
        expression: if with_body { require_text(m, "expression", path, d) } else { String::new() },
        meaning: meaning(m, path, d),
        over: optional_text(m, "over", path, d).unwrap_or_else(|| "record".to_string()),
        unit: optional_text(m, "unit", path, d),
        aliases: text_list(m, "aliases", path, d),
    }
}

fn rule(v: &Value, path: &str, d: &mut Diags) -> Rule {
    let Some(m) = mapping(v, path, d) else { return Rule::default() };
    check_keys(m, path, &["kind", "meaning", "must", "when", "severity", "suggests", "aliases", "measure", "by", "where", "above", "below", "value"], d);
    Rule {
        kind: require_text(m, "kind", path, d),
        meaning: meaning(m, path, d),
        must: optional_text(m, "must", path, d),
        when: optional_text(m, "when", path, d),
        severity: optional_text(m, "severity", path, d),
        suggests: text_list(m, "suggests", path, d),
        aliases: text_list(m, "aliases", path, d),
        measure: optional_text(m, "measure", path, d),
        by: optional_text(m, "by", path, d),
        filter: optional_text(m, "where", path, d),
        above: optional_number(m, "above", path, d),
        below: optional_number(m, "below", path, d),
        value: optional_text(m, "value", path, d),
    }
}

fn optional_number(m: &Mapping, key: &str, path: &str, d: &mut Diags) -> Option<f64> {
    match m.get(key) {
        None => None,
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() => Some(n),
            _ => {
                d.error("wrong_shape", &child(path, key), format!("`{key}` should be a number."), "Write a number, such as 55 or 0.5.");
                None
            }
        },
    }
}

fn action(v: &Value, path: &str, d: &mut Diags) -> Action {
    let mut out = Action::default();
    let Some(m) = mapping(v, path, d) else { return out };
    check_keys(
        m,
        path,
        &[
            "meaning", "use_when", "context", "params", "allowed_if", "target", "effects", "on_done", "undo", "aliases", "delay_seconds", "freeze", "sequence",
            "render", "archive_to", "public",
        ],
        d,
    );
    out.delay_seconds = optional_int(m, "delay_seconds", path, d);
    if let Some(v) = m.get("freeze") {
        let at = child(path, "freeze");
        out.freeze = match v {
            Value::Bool(true) => Some(Freeze::default()),
            Value::Mapping(f) => {
                check_keys(f, &at, &["parts", "corrections"], d);
                Some(Freeze { parts: text_list(f, "parts", &at, d), corrections: text_list(f, "corrections", &at, d) })
            }
            _ => {
                d.error(
                    "wrong_shape",
                    &at,
                    "`freeze` should be `true`, or say what's frozen with the record and what may still run on it.",
                    "Write `freeze: true`, or `freeze: { parts: [lines], corrections: [record_payment] }`.",
                );
                None
            }
        };
    }
    if let Some(v) = m.get("sequence") {
        let at = child(path, "sequence");
        if let Some(s) = mapping(v, &at, d) {
            check_keys(s, &at, &["property", "pattern"], d);
            out.sequence = Some(Sequence { property: require_text(s, "property", &at, d), pattern: require_text(s, "pattern", &at, d) });
        }
    }
    if let Some(v) = m.get("render") {
        let at = child(path, "render");
        if let Some(r) = mapping(v, &at, d) {
            check_keys(r, &at, &["template", "include", "einvoice", "file_name"], d);
            let einvoice = r.get("einvoice").and_then(|e| {
                let eat = child(&at, "einvoice");
                let e = mapping(e, &eat, d)?;
                check_keys(e, &eat, &["profile", "template"], d);
                Some(Einvoice { profile: require_text(e, "profile", &eat, d), template: require_text(e, "template", &eat, d) })
            });
            out.render = Some(Render {
                template: require_text(r, "template", &at, d),
                include: text_list(r, "include", &at, d),
                einvoice,
                file_name: optional_text(r, "file_name", &at, d),
            });
        }
    }
    out.archive_to = optional_text(m, "archive_to", path, d);
    if let Some(v) = m.get("public") {
        out.public = public(v, &child(path, "public"), d);
    }
    out.meaning = meaning(m, path, d);
    match m.get("use_when") {
        Some(u) => out.use_when = text_value(u, &child(path, "use_when"), d),
        None => d.error(
            "missing_use_when",
            path,
            "This action has no `use_when`.",
            "Add `use_when`: when it's the right thing to do. An agent decides from it.",
        ),
    }
    if m.get("context").is_none() {
        d.error(
            "missing_key",
            &child(path, "context"),
            "This action has no `context`.",
            "Add `context`: what to read before deciding. Use `[]` if truly nothing.",
        );
    }
    out.context = text_list(m, "context", path, d);
    for (name, val, at) in entries(m, "params", path, d) {
        out.params.insert(name, param(val, &at, d));
    }
    out.allowed_if = optional_text(m, "allowed_if", path, d);
    out.target = optional_text(m, "target", path, d).unwrap_or_else(|| "record".to_string());
    if m.get("effects").is_none() {
        d.error("missing_key", &child(path, "effects"), "This action has no `effects`.", "Add `effects`: what it does.");
    }
    out.effects = effects(m, "effects", path, d);
    out.on_done = effects(m, "on_done", path, d);
    match m.get("undo") {
        None => d.error(
            "missing_key",
            &child(path, "undo"),
            "This action has no `undo`.",
            "Add `undo: irreversible`, or `undo: { action: name }`.",
        ),
        Some(Value::String(s)) if s == "irreversible" => {}
        Some(Value::Mapping(u)) => {
            let at = child(path, "undo");
            check_keys(u, &at, &["action", "with"], d);
            out.undo = Undo::Action { action: require_text(u, "action", &at, d), with: expression_map(u, "with", &at, d) };
        }
        Some(_) => d.error(
            "wrong_shape",
            &child(path, "undo"),
            "`undo` should be `irreversible` or name an action.",
            "Write `undo: irreversible`, or `undo: { action: name, with: { ... } }`.",
        ),
    }
    out.aliases = text_list(m, "aliases", path, d);
    out
}

/// A page people without an account open: `sign` for a frozen record, `request` for a form that makes one.
fn public(v: &Value, path: &str, d: &mut Diags) -> Option<Public> {
    let m = mapping(v, path, d)?;
    check_keys(m, path, &["kind", "name", "label", "summary", "signer", "shows", "template", "fields", "set"], d);
    let mut out = Public {
        kind: require_text(m, "kind", path, d),
        name: require_text(m, "name", path, d),
        label: require_text(m, "label", path, d),
        summary: optional_text(m, "summary", path, d),
        shows: text_list(m, "shows", path, d),
        template: optional_text(m, "template", path, d),
        ..Public::default()
    };
    if let Some(s) = m.get("signer") {
        let at = child(path, "signer");
        if let Some(s) = mapping(s, &at, d) {
            check_keys(s, &at, &["name", "email"], d);
            out.signer_name = optional_text(s, "name", &at, d);
            out.signer_email = optional_text(s, "email", &at, d);
        }
    }
    match m.get("fields") {
        None => {}
        Some(Value::Sequence(items)) => {
            for (i, item) in items.iter().enumerate() {
                let at = format!("{path}.fields[{i}]");
                let Some(f) = mapping(item, &at, d) else { continue };
                check_keys(f, &at, &["param", "label"], d);
                let param = require_text(f, "param", &at, d);
                let label = optional_text(f, "label", &at, d).unwrap_or_else(|| param.clone());
                out.fields.push(PublicField { param, label });
            }
        }
        Some(_) => d.error(
            "wrong_shape",
            &child(path, "fields"),
            "`fields` should be a list.",
            "Write each field as `- { param: name, label: \"Your name\" }`.",
        ),
    }
    for (name, val, at) in entries(m, "set", path, d) {
        let value = match val {
            Value::String(s) => serde_json::Value::String(s.clone()),
            Value::Bool(b) => serde_json::Value::Bool(*b),
            Value::Number(n) => serde_json::from_str(&n.to_string()).unwrap_or(serde_json::Value::Null),
            _ => {
                d.error("wrong_shape", &at, "A form sets a plain value.", "Write one value, such as `website` or `3`, not a list or a map.");
                continue;
            }
        };
        out.set.insert(name, value);
    }
    Some(out)
}

fn param(v: &Value, path: &str, d: &mut Diags) -> Param {
    let Some(m) = mapping(v, path, d) else { return Param::default() };
    check_keys(m, path, &["type", "meaning", "required", "unit", "values", "of", "security", "aliases"], d);
    Param {
        ty: require_text(m, "type", path, d),
        meaning: meaning(m, path, d),
        required: optional_bool(m, "required", true, path, d),
        unit: optional_text(m, "unit", path, d),
        values: enum_values(m, path, d),
        of: optional_text(m, "of", path, d),
        security: m.get("security").map(|s| requirement(s, &child(path, "security"), d)),
    }
}

fn effects(m: &Mapping, key: &str, path: &str, d: &mut Diags) -> Vec<Effect> {
    let mut out = Vec::new();
    let Some(value) = m.get(key) else { return out };
    let Value::Sequence(items) = value else {
        d.error("wrong_shape", &child(path, key), format!("`{key}` should be a list of effects."), "Write each effect as `- set: { ... }`.");
        return out;
    };
    for (i, item) in items.iter().enumerate() {
        let at = format!("{path}.{key}[{i}]");
        let Some(e) = mapping(item, &at, d) else { continue };
        if e.contains_key("call") {
            check_keys(e, &at, &["call", "with"], d);
            let target = require_text(e, "call", &at, d);
            let (system, operation) = target.split_once('.').unwrap_or((target.as_str(), ""));
            if operation.is_empty() {
                d.error("bad_call", &at, format!("`{target}` should be `system.operation`."), "Write it as `carrier.expedite`.");
            }
            out.push(Effect::Call {
                system: system.to_string(),
                operation: operation.to_string(),
                with: expression_map(e, "with", &at, d),
            });
        } else if e.contains_key("create") {
            check_keys(e, &at, &["create", "set", "link"], d);
            out.push(Effect::Create {
                ty: require_text(e, "create", &at, d),
                set: expression_map(e, "set", &at, d),
                link: expression_map(e, "link", &at, d),
            });
        } else if e.contains_key("for_each") {
            check_keys(e, &at, &["for_each", "set"], d);
            out.push(Effect::ForEach { path: require_text(e, "for_each", &at, d), set: expression_map(e, "set", &at, d) });
        } else if e.contains_key("set") {
            check_keys(e, &at, &["set"], d);
            out.push(Effect::Set(expression_map(e, "set", &at, d)));
        } else if e.contains_key("link") {
            check_keys(e, &at, &["link"], d);
            out.push(Effect::Link(expression_map(e, "link", &at, d)));
        } else if e.contains_key("unlink") {
            check_keys(e, &at, &["unlink"], d);
            out.push(Effect::Unlink(expression_map(e, "unlink", &at, d)));
        } else if e.contains_key("delete") {
            check_keys(e, &at, &["delete"], d);
            out.push(Effect::Delete(require_text(e, "delete", &at, d)));
        } else {
            d.error(
                "unknown_effect",
                &at,
                "This effect isn't one the language knows.",
                "Use `set`, `link`, `unlink`, `create`, `call`, `for_each` or `delete`.",
            );
        }
    }
    out
}

fn security(v: &Value, path: &str, d: &mut Diags) -> Security {
    let mut out = Security::default();
    let Some(m) = mapping(v, path, d) else { return out };
    check_keys(m, path, &["read", "properties", "links", "functions", "rules", "raise", "actions", "releases"], d);
    match m.get("read") {
        Some(r) => out.read = requirement(r, &child(path, "read"), d),
        None => d.error("missing_key", &child(path, "read"), "`security` needs `read`.", "Add `read: { level: ... }`."),
    }
    for (name, val, at) in entries(m, "properties", path, d) {
        out.properties.insert(name, requirement(val, &at, d));
    }
    for (name, val, at) in entries(m, "links", path, d) {
        out.links.insert(name, requirement(val, &at, d));
    }
    for (name, val, at) in entries(m, "functions", path, d) {
        out.functions.insert(name, requirement(val, &at, d));
    }
    for (name, val, at) in entries(m, "rules", path, d) {
        out.rules.insert(name, requirement(val, &at, d));
    }
    if let Some(Value::Sequence(items)) = m.get("raise") {
        for (i, item) in items.iter().enumerate() {
            let at = format!("{path}.raise[{i}]");
            let Some(r) = mapping(item, &at, d) else { continue };
            if r.contains_key("from") {
                check_keys(r, &at, &["from"], d);
                out.raise.push(Raise::From { link: require_text(r, "from", &at, d) });
            } else {
                check_keys(r, &at, &["when", "to"], d);
                out.raise.push(Raise::When { when: require_text(r, "when", &at, d), to: require_text(r, "to", &at, d) });
            }
        }
    }
    for (name, val, at) in entries(m, "actions", path, d) {
        let Some(a) = mapping(val, &at, d) else { continue };
        check_keys(a, &at, &["run", "eyes"], d);
        let run = match a.get("run") {
            Some(r) => requirement(r, &child(&at, "run"), d),
            None => {
                d.error("missing_key", &child(&at, "run"), "This action's security needs `run`.", "Add `run: { level: ... }`.");
                Requirement::default()
            }
        };
        let eyes = match a.get("eyes") {
            Some(Value::Sequence(items)) => {
                let mut cases = Vec::new();
                for (i, item) in items.iter().enumerate() {
                    let cat = format!("{at}.eyes[{i}]");
                    let Some(c) = mapping(item, &cat, d) else { continue };
                    check_keys(c, &cat, &["when", "eyes"], d);
                    let when = c.get("when").map(|_| require_text(c, "when", &cat, d));
                    let eyes = match c.get("eyes") {
                        Some(Value::Sequence(_)) => {
                            d.error("nested_eyes", &child(&cat, "eyes"), "A case's `eyes` can't hold more cases.", "Give a number, or a map by level.");
                            Eyes::Fixed(4)
                        }
                        Some(inner) => plain_eyes(inner),
                        None => {
                            d.error("missing_key", &child(&cat, "eyes"), "This case needs `eyes`.", "Add `eyes: 0`, `2` or `4`.");
                            Eyes::Fixed(4)
                        }
                    };
                    cases.push(EyesCase { when, eyes });
                }
                Eyes::When(cases)
            }
            Some(other) => plain_eyes(other),
            None => {
                d.error("missing_key", &child(&at, "eyes"), "This action's security needs `eyes`.", "Add `eyes: 0`, `2` or `4`, or a map by level.");
                Eyes::Fixed(0)
            }
        };
        out.actions.insert(name, ActionSecurity { run, eyes });
    }
    if let Some(Value::Sequence(items)) = m.get("releases") {
        for (i, item) in items.iter().enumerate() {
            let at = format!("{path}.releases[{i}]");
            let Some(r) = mapping(item, &at, d) else { continue };
            check_keys(r, &at, &["to", "fields"], d);
            out.releases.push(Release { to: require_text(r, "to", &at, d), fields: text_list(r, "fields", &at, d) });
        }
    }
    out
}

pub fn bindings(v: &Value, d: &mut Diags) -> Bindings {
    let file = "bindings";
    let mut out = Bindings::default();
    let Some(m) = mapping(v, file, d) else { return out };
    check_keys(m, file, &["language", "sources", "bindings"], d);
    for (name, val, at) in entries(m, "sources", file, d) {
        let Some(s) = mapping(val, &at, d) else { continue };
        check_keys(s, &at, &["connector", "timezone", "security"], d);
        let level = s.get("security").and_then(|v| {
            let sat = child(&at, "security");
            let sec = mapping(v, &sat, d)?;
            check_keys(sec, &sat, &["level"], d);
            Some(require_text(sec, "level", &sat, d))
        });
        out.sources.insert(
            name,
            Source { connector: require_text(s, "connector", &at, d), timezone: optional_text(s, "timezone", &at, d), level },
        );
    }
    match m.get("bindings") {
        Some(Value::Sequence(items)) => {
            for (i, item) in items.iter().enumerate() {
                let at = format!("{file}.bindings[{i}]");
                if let Some(b) = mapping(item, &at, d) {
                    out.bindings.push(binding(b, &at, d));
                }
            }
        }
        None | Some(Value::Null) => {}
        Some(_) => d.error("wrong_shape", &child(file, "bindings"), "This should be a list of bindings.", "Write each one as `- object_type: Type`, with its other keys under it."),
    }
    out
}

fn string_or_list(v: &Value, path: &str, d: &mut Diags) -> Vec<String> {
    match v {
        Value::Sequence(items) => items.iter().map(|x| text_value(x, path, d)).collect(),
        other => vec![text_value(other, path, d)],
    }
}

fn binding(m: &Mapping, path: &str, d: &mut Diags) -> Binding {
    check_keys(
        m,
        path,
        &["object_type", "from", "source", "sources", "query", "source_key", "row_keys", "where", "priority", "authority", "mode", "columns", "links", "incremental"],
        d,
    );
    let mut out = Binding {
        object_type: require_text(m, "object_type", path, d),
        from: optional_text(m, "from", path, d),
        source: optional_text(m, "source", path, d),
        query: optional_text(m, "query", path, d),
        where_clause: optional_text(m, "where", path, d),
        priority: optional_int(m, "priority", path, d).unwrap_or(1),
        authority: optional_text(m, "authority", path, d).unwrap_or_else(|| "source".to_string()),
        mode: optional_text(m, "mode", path, d).unwrap_or_else(|| "copied".to_string()),
        ..Binding::default()
    };
    if let Some(value) = m.get("incremental") {
        let at = child(path, "incremental");
        if let Some(c) = mapping(value, &at, d) {
            check_keys(c, &at, &["column", "full_every"], d);
            let column = require_text(c, "column", &at, d);
            let full_every = optional_int(c, "full_every", &at, d).unwrap_or(24);
            if full_every < 1 {
                d.error("bad_value", &child(&at, "full_every"), "`full_every` is how many syncs go by between full reads, at least 1.", "Leave it out for 24.");
            }
            out.incremental = Some(Incremental { column, full_every });
        }
    }
    if m.get("sources").is_some() {
        out.sources = text_list(m, "sources", path, d);
    }
    for (name, val, at) in entries(m, "row_keys", path, d) {
        out.row_keys.insert(name, text_value(val, &at, d));
    }
    match m.get("source_key") {
        Some(k) => out.source_key = string_or_list(k, &child(path, "source_key"), d),
        None => d.error(
            "missing_key",
            &child(path, "source_key"),
            "A binding needs `source_key`.",
            "Add the column or columns that identify a source record.",
        ),
    }
    if m.get("columns").is_none() {
        d.error("missing_key", &child(path, "columns"), "A binding needs `columns`.", "Add `columns`: property name to source column.");
    }
    for (name, val, at) in entries(m, "columns", path, d) {
        let column = match val {
            Value::Mapping(c) => {
                check_keys(c, &at, &["from", "sql", "map", "currency", "currency_from", "priority", "authority", "source"], d);
                Column {
                    from: optional_text(c, "from", &at, d),
                    sql: optional_text(c, "sql", &at, d),
                    map: expression_map(c, "map", &at, d),
                    currency: optional_text(c, "currency", &at, d),
                    currency_from: optional_text(c, "currency_from", &at, d),
                    priority: optional_int(c, "priority", &at, d),
                    authority: optional_text(c, "authority", &at, d),
                    source: optional_text(c, "source", &at, d),
                }
            }
            other => Column { from: Some(text_value(other, &at, d)), ..Column::default() },
        };
        out.columns.insert(name, column);
    }
    for (name, val, at) in entries(m, "links", path, d) {
        let Some(l) = mapping(val, &at, d) else { continue };
        check_keys(l, &at, &["column", "columns", "sql", "on"], d);
        let columns = if let Some(c) = l.get("column") {
            vec![text_value(c, &at, d)]
        } else if l.get("columns").is_some() {
            text_list(l, "columns", &at, d)
        } else {
            Vec::new()
        };
        let sql = optional_text(l, "sql", &at, d);
        let on = optional_text(l, "on", &at, d);
        match (columns.is_empty(), &sql, &on) {
            (true, None, _) => d.error("missing_key", &at, "A link binding needs `column` or `columns`.", "Add the column holding the target's `source_key`."),
            (false, Some(_), _) => d.error("bad_link_binding", &at, "A link binding takes `column` or `sql`, not both.", "Keep one of them."),
            (_, Some(_), None) => d.error(
                "bad_link_binding",
                &at,
                "`sql` on a link works out a value to match, so it needs `on`.",
                "Add `on` with the target's property it holds, or use `column` for the target's `source_key`.",
            ),
            _ => {}
        }
        if on.is_some() && columns.len() > 1 {
            d.error("bad_link_binding", &at, "A link matched `on` a property takes one `column`.", "Give one column, or `sql` that works out the value.");
        }
        out.links.insert(name, LinkBinding { columns, sql, on });
    }
    out
}

pub fn profile(v: &Value, file: &str, d: &mut Diags) -> Profile {
    let mut out = Profile::default();
    let Some(m) = mapping(v, file, d) else { return out };
    out.connector = require_text(m, "connector", file, d);
    out.connector_type = require_text(m, "type", file, d);
    // The connector reads its own details from a section named after its type, such as `rest` or `mail`, in the
    // profile and in each operation, so the language leaves that section alone. `rest` is always allowed, as before.
    let own = out.connector_type.clone();
    let mut allowed = vec!["connector", "type", "security", "operations", "rest", "meets"];
    let mut in_operation = vec!["params", "returns", "idempotent", "rest"];
    if !own.is_empty() && !allowed.contains(&own.as_str()) && !in_operation.contains(&own.as_str()) {
        allowed.push(&own);
        in_operation.push(&own);
    }
    check_keys(m, file, &allowed, d);
    match m.get("security").and_then(|s| mapping(s, &child(file, "security"), d)) {
        Some(s) => out.level = require_text(s, "level", &child(file, "security"), d),
        None => d.error(
            "missing_key",
            &child(file, "security"),
            "A profile needs `security: { level: ... }`.",
            "Add the system's level. It's what writing down is checked against.",
        ),
    }
    out.meets = m.get("meets").map(|v| string_or_list(v, &child(file, "meets"), d)).unwrap_or_default();
    for (name, val, at) in entries(m, "operations", file, d) {
        let Some(o) = mapping(val, &at, d) else { continue };
        out.operations.insert(name, operation(o, &at, &in_operation, d));
    }
    out
}

/// One operation of a profile, or of a capability's contract.
fn operation(o: &Mapping, at: &str, allowed: &[&str], d: &mut Diags) -> Operation {
    check_keys(o, at, allowed, d);
    let mut op = Operation { idempotent: optional_bool(o, "idempotent", false, at, d), ..Operation::default() };
    for (pname, pval, pat) in entries(o, "params", at, d) {
        let Some(p) = mapping(pval, &pat, d) else { continue };
        check_keys(p, &pat, &["type", "required"], d);
        op.params.insert(pname, OperationParam { ty: require_text(p, "type", &pat, d), required: optional_bool(p, "required", true, &pat, d) });
    }
    for (rname, rval, rat) in entries(o, "returns", at, d) {
        let Some(r) = mapping(rval, &rat, d) else { continue };
        check_keys(r, &rat, &["type"], d);
        op.returns.insert(rname, require_text(r, "type", &rat, d));
    }
    op
}
