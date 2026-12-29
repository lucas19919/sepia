//! Working out a value of one of Sepia's own records, and finding a type by the words for it.

use super::*;
use crate::tools::own_cel::{self, Ev, Name};

/// A set's value for one of a type's metrics.
pub(super) fn own_set_value(function: &str, set: &[&Own]) -> Value {
    let count = |name: &str, what: &str| set.iter().filter(|o| o.values.get(name).is_some_and(|v| v == what)).count();
    match function {
        "approval_rate" => {
            let (approved, declined) = (count("decision", "approved"), count("decision", "declined"));
            if approved + declined == 0 { Value::Null } else { rounded(approved as f64 / (approved + declined) as f64, 3) }
        }
        "average_hours_to_decide" => {
            let hours: Vec<f64> = set.iter().filter_map(|o| o.measures.get("hours_to_decide").and_then(Value::as_f64)).collect();
            if hours.is_empty() { Value::Null } else { rounded(hours.iter().sum::<f64>() / hours.len() as f64, 1) }
        }
        "closed_rate" => {
            let (closed, open) = (count("effect", "closed"), count("effect", "open"));
            if closed + open == 0 { Value::Null } else { rounded(closed as f64 / (closed + open) as f64, 3) }
        }
        "without_text" => json!(set.iter().filter(|o| o.values.get("has_text") == Some(&json!(false))).count()),
        "open_count" => json!(set.iter().filter(|o| o.values.get("open") == Some(&json!(true))).count()),
        "unhealthy_count" => json!(set.iter().filter(|o| o.values.get("healthy") == Some(&json!(false))).count()),
        "rows_in_quarantine_total" => json!(set.iter().filter_map(|o| o.measures.get("rows_in_quarantine").and_then(Value::as_i64)).sum::<i64>()),
        "quarantined_total" => json!(set.iter().filter_map(|o| o.values.get("quarantined").and_then(Value::as_i64)).sum::<i64>()),
        _ => json!(set.len()),
    }
}

pub(super) fn ev_json(ev: Ev) -> Value {
    match ev {
        Ev::Null => Value::Null,
        Ev::Bool(b) => json!(b),
        Ev::Num(n) => json!(n),
        Ev::Str(s) | Ev::Rec(s) => json!(s),
        Ev::Date(d) => json!(own_cel::date_text(d)),
        Ev::Time(d, _) => json!(own_cel::date_text(d)),
        Ev::List(items) => json!(items.into_iter().map(ev_json).collect::<Vec<_>>()),
    }
}

/// The words a person would type to find a record: its title and the key values nobody wrote, in lower case.
pub(super) fn own_words(t: &OwnType, o: &Own) -> String {
    let mut text = plain(&o.title).unwrap_or_default();
    for k in t.key {
        if t.prop(k).is_some_and(|p| !p.written && matches!(p.ty, "string" | "enum"))
            && let Some(v) = o.values.get(*k).and_then(plain)
        {
            text.push(' ');
            text.push_str(&v);
        }
    }
    text.push(' ');
    text.push_str(&o.id);
    text.to_lowercase()
}

pub(super) fn own_names(t: &OwnType) -> Vec<String> {
    t.props.iter().map(|p| p.name.to_string()).chain(t.measures.iter().map(|m| m.name.to_string())).chain(t.links.iter().map(|l| if l.many { format!("count({})", l.name) } else { l.name.to_string() })).collect()
}

/// A type as the catalog and `search_model` describe it. The catalog also has what a screen lays itself out from.
pub(super) fn own_described(t: &OwnType, for_screens: bool) -> Value {
    let mut members: Vec<Value> = Vec::new();
    for p in t.props {
        let mut m = json!({ "name": p.name, "kind": "property", "type": p.ty, "meaning": p.meaning });
        if !p.values.is_empty() {
            m["values"] = json!(p.values);
            if for_screens && p.values.contains(&"pdf") {
                m["value_labels"] = json!({ "pdf": "PDF" });
            }
        }
        if let Some(unit) = p.unit {
            m["unit"] = json!(unit);
        }
        if p.written {
            m["written"] = json!(true);
        }
        members.push(m);
    }
    for l in t.links {
        let mut m = json!({ "name": l.name, "kind": "link", "cardinality": if l.many { "many" } else { "one" }, "meaning": l.meaning });
        if let Some(to) = l.to {
            m["to"] = json!(to);
        }
        members.push(m);
    }
    for f in t.measures {
        let mut m = json!({ "name": f.name, "kind": "function", "returns": f.returns, "meaning": f.meaning });
        if let Some(unit) = f.unit {
            m["unit"] = json!(unit);
        }
        members.push(m);
    }
    for f in t.metrics.iter().chain(std::iter::once(&Measure { name: "count", returns: "integer", unit: None, meaning: "How many of these records there are." })) {
        members.push(json!({ "name": f.name, "kind": "metric", "returns": f.returns, "meaning": f.meaning }));
    }
    let mut out = json!({ "kind": "type", "name": t.name, "meaning": t.meaning, "aliases": t.aliases, "builtin": true, "members": members, "members_you_cant_read": 0 });
    if for_screens {
        out["title"] = json!("title");
        out["actions"] = json!([]);
        out["rules"] = json!([]);
        out["key_properties"] = json!(t.key);
        out["shows_first"] = json!({ "parts": t.first, "measures": t.measures.iter().take(5).map(|m| m.name).collect::<Vec<_>>() });
        out["questions"] = json!(t.questions);
    }
    out
}

/// What a condition sees of one record, or, with no record, what it may name.
pub(super) struct Fields<'o> {
    pub(super) t: &'static OwnType,
    pub(super) own: Option<&'o Own>,
    pub(super) clock: (i64, f64),
}

impl own_cel::Scope for Fields<'_> {
    fn name(&self, name: &str) -> Option<Name> {
        // A list sorts by its title, as for a model's types.
        if name == "title" || self.t.kind_of(name).is_some() {
            return Some(Name::Value);
        }
        self.t.link(name).map(|l| if l.many { Name::Many } else { Name::One })
    }

    fn refused(&self, name: &str) -> Option<String> {
        self.t.prop(name).filter(|p| p.written).map(|_| "it's written by someone, and can hold what you may not read.".to_string())
    }

    fn value(&self, name: &str) -> Ev {
        let Some(own) = self.own else { return Ev::Null };
        if let Some(l) = self.t.link(name).filter(|l| !l.many) {
            return own.links.get(l.name).and_then(|v| v.first()).map(|o| Ev::Rec(o.clone())).unwrap_or(Ev::Null);
        }
        if name == "title" && self.t.kind_of(name).is_none() {
            return plain(&own.title).map(Ev::Str).unwrap_or(Ev::Null);
        }
        let kind = self.t.kind_of(name).unwrap_or("string");
        own.values.get(name).or_else(|| own.measures.get(name)).map(|v| own_cel::from_json(v, kind)).unwrap_or(Ev::Null)
    }

    fn count(&self, name: &str) -> Ev {
        self.own.map(|o| Ev::Num(o.links.get(name).map_or(0, Vec::len) as f64)).unwrap_or(Ev::Null)
    }

    fn today(&self) -> i64 {
        self.clock.0
    }

    fn now(&self) -> (i64, f64) {
        self.clock
    }
}
