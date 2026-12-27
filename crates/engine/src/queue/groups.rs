//! The queue by what to do: the choices that ask for the same thing, as one group, so a person sees "Ask the supplier
//! for a date, 247 order lines" and not 247 lines, nor the same line three times because three rules raised it.
//!
//! A group is made only from choices the queue already gathered for the reader, so what it counts, adds up and names is
//! what they may read. Its key says where it opens and what's in it:
//! - `approve/Type.action`: proposals that would run the same action on the same type;
//! - `do/Type.action`: records with a signal whose rule suggests that action, if the reader may run it. A record is
//!   counted once, however many signals it has;
//! - `signal/Type.rule`: records with a signal that suggests nothing the reader can do, under the signal's own name;
//! - `do/tasks`: what people raised or opened by hand;
//! - `approve/<kind>` and `check/<kind>`: every other kind of choice.

use super::{money, split};
use crate::engine::{Call, Engine, Refusal};
use sepia_schema::apps::{Reached, reach};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How many records of one group a read names, which is as many as a query can be asked for by id.
const MOST_RECORDS: usize = 500;

/// How many columns a group's records have beside their title.
const MOST_COLUMNS: usize = 4;

/// The kinds of value short enough for a column that tells one record from the next. A yes or no rarely does.
const SHORT: [&str; 8] = ["string", "integer", "decimal", "money", "date", "timestamp", "enum", "place"];

/// Where a group belongs on the screen, in the order it's read.
const SECTIONS: [&str; 3] = ["approve", "do", "check"];

/// The section a kind of choice belongs to.
fn section_of(kind: &str) -> &'static str {
    match kind {
        "approve" | "model_change" | "grant" | "erasure" => "approve",
        "handle" => "do",
        _ => "check",
    }
}

/// Whether a signal is on a group of records, as a threshold's is, rather than on one record that can be opened.
fn on_many(object: &str) -> bool {
    split(object).is_some_and(|(_, id)| id.starts_with('~'))
}

/// The choices that ask for the same thing, in the queue's order.
struct Group {
    key: String,
    section: &'static str,
    kind: String,
    ty: Option<String>,
    action: Option<String>,
    rule: Option<String>,
    /// Whether it's a set of records, each counted once.
    records: bool,
    members: Vec<Value>,
}

impl Engine<'_> {
    /// The action a rule suggests that this reader may run on the record it's on, if it suggests one.
    fn suggested(&self, call: &Call<'_>, ty: &str, rule: &str) -> Option<String> {
        let t = self.object_type(ty)?;
        let suggests = &t.rules.get(rule)?.suggests;
        suggests
            .iter()
            .find(|name| t.actions.get(*name).is_some_and(|a| a.target != "none") && call.actor.clearance.covers(&self.run_need(ty, name)))
            .cloned()
    }

    /// The group a choice belongs to, with nothing in it yet.
    fn group_for(&self, call: &Call<'_>, choice: &Value) -> Group {
        let kind = choice["kind"].as_str().unwrap_or_default().to_string();
        let section = section_of(&kind);
        let object = choice["object"].as_str();
        let ty = object.and_then(split).map(|(t, _)| t.to_string()).or_else(|| choice["type"].as_str().map(str::to_string));
        let empty = |key: String, ty: Option<String>| Group { key, section, kind: kind.clone(), ty, action: None, rule: None, records: false, members: Vec::new() };
        match (kind.as_str(), &ty) {
            ("approve", Some(t)) => {
                let action = choice["action"].as_str().unwrap_or_default().to_string();
                Group { action: Some(action.clone()), ..empty(format!("approve/{t}.{action}"), ty) }
            }
            ("handle", Some(t)) if choice["rule"].is_string() => {
                let rule = choice["rule"].as_str().unwrap_or_default().to_string();
                // A signal on a group of records can't be acted on record by record.
                if object.is_some_and(on_many) {
                    return Group { rule: Some(rule.clone()), ..empty(format!("signal/{t}.{rule}"), ty) };
                }
                match self.suggested(call, t, &rule) {
                    Some(action) => Group { action: Some(action.clone()), records: true, ..empty(format!("do/{t}.{action}"), ty) },
                    None => Group { rule: Some(rule.clone()), records: true, ..empty(format!("signal/{t}.{rule}"), ty) },
                }
            }
            ("handle", _) => empty("do/tasks".to_string(), None),
            _ => empty(format!("{section}/{kind}"), None),
        }
    }

    /// The key of the group a choice belongs to.
    pub(super) fn group_key(&self, call: &Call<'_>, choice: &Value) -> String {
        self.group_for(call, choice).key
    }

    /// The queue's choices by what to do. With `only`, one group in full: its records, each with its signals and the
    /// work on it, or else its choices.
    pub(super) fn by_what_to_do(&mut self, call: &mut Call<'_>, choices: Vec<Value>, more: bool, only: Option<&str>, limit: usize) -> Result<Value, Refusal> {
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut groups: Vec<Group> = Vec::new();
        for choice in choices {
            let group = self.group_for(call, &choice);
            if only.is_some_and(|key| key != group.key) {
                continue;
            }
            let i = *at.entry(group.key.clone()).or_insert_with(|| {
                groups.push(group);
                groups.len() - 1
            });
            groups[i].members.push(choice);
        }
        groups.sort_by_key(|g| SECTIONS.iter().position(|s| *s == g.section));
        for group in groups.iter_mut().filter(|g| g.records) {
            self.as_they_are_now(group)?;
        }
        let mut listed = Vec::new();
        for group in &groups {
            listed.push(self.summary(call, group, more)?);
        }
        if only.is_none() {
            return Ok(json!({ "groups": listed }));
        }
        let Some(group) = groups.into_iter().next() else { return Ok(json!({ "group": null, "choices": [] })) };
        let mut out = json!({ "group": listed.remove(0) });
        if group.records {
            out["columns"] = json!(self.columns(call, &group));
            let (mut order, mut records): (Vec<String>, HashMap<String, Value>) = (Vec::new(), HashMap::new());
            for m in &group.members {
                let object = m["object"].as_str().unwrap_or_default().to_string();
                let record = records.entry(object.clone()).or_insert_with(|| {
                    order.push(object.clone());
                    json!({ "object": object, "rules": [], "work": [], "late": false })
                });
                if let (Some(rules), Some(rule)) = (record["rules"].as_array_mut(), m.get("rule").filter(|r| r.is_string()))
                    && !rules.contains(rule)
                {
                    rules.push(rule.clone());
                }
                if let (Some(work), Some(id)) = (record["work"].as_array_mut(), m["opens"].get("work")) {
                    work.push(id.clone());
                }
                if m["late"] == true {
                    record["late"] = json!(true);
                }
            }
            out["records"] = order.iter().take(MOST_RECORDS).filter_map(|o| records.remove(o)).collect();
        } else {
            let mut choices: Vec<Value> = group.members.into_iter().take(limit).collect();
            for choice in &mut choices {
                self.name_record(call, choice)?;
            }
            out["choices"] = json!(choices);
        }
        Ok(out)
    }

    /// What tells a group's records apart, as columns beside their title, all of it readable to this reader: who or
    /// what the action's context names through a link, such as an order line's supplier; what the group's commonest
    /// signal looks at; what the action reads first and the type shows first; and last, what's at stake.
    fn columns(&self, call: &Call<'_>, group: &Group) -> Vec<String> {
        let Some((name, t)) = group.ty.as_deref().and_then(|name| Some((name, self.object_type(name)?))) else { return Vec::new() };
        let ontology = &self.compiled.ontology;
        let mut raised: BTreeMap<&str, usize> = BTreeMap::new();
        for rule in group.members.iter().filter_map(|m| m["rule"].as_str()) {
            *raised.entry(rule).or_default() += 1;
        }
        let mut raised: Vec<(&str, usize)> = raised.into_iter().collect();
        raised.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let rules: Vec<_> = raised.iter().filter_map(|(rule, _)| t.rules.get(*rule)).collect();
        let context: Vec<&str> = group.action.as_ref().and_then(|a| t.actions.get(a)).map(|a| a.context.iter().map(String::as_str).collect()).unwrap_or_default();
        let short = |path: &str| matches!(reach(ontology, name, path), Ok(Reached::Value(kind)) if SHORT.contains(&kind.as_str())) && self.may_read_path(call, name, path);

        let linked = context.iter().copied().find(|path| {
            path.rsplit_once('.').is_some_and(|(before, last)| {
                matches!(reach(ontology, name, before), Ok(Reached::Records { ty, many: false }) if ontology.object_types.get(&ty).is_some_and(|to| to.title == last))
            }) && short(path)
        });
        let worth = rules.iter().filter_map(|r| r.value.as_deref()).map(str::trim).find(|path| short(path));
        let looked_at = rules.first().and_then(|r| r.when.as_deref()).unwrap_or_default().split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'));
        let key = || t.key_properties.iter().map(String::as_str);
        let mut own: Vec<&str> = Vec::new();
        let room = MOST_COLUMNS - usize::from(linked.is_some()) - usize::from(worth.is_some());
        for path in looked_at.chain(context.iter().copied().filter(|p| key().any(|k| k == *p))).chain(key()).chain(context.iter().copied()) {
            if own.len() == room {
                break;
            }
            if !path.contains('.') && path != t.title && Some(path) != worth && !own.contains(&path) && short(path) {
                own.push(path);
            }
        }
        linked.into_iter().chain(own).chain(worth).map(str::to_string).collect()
    }

    /// Points a group's choices at the records as they are now, so one merged into another since its signal opened
    /// is counted, and opened, as the record it's part of.
    fn as_they_are_now(&mut self, group: &mut Group) -> Result<(), Refusal> {
        let Some(ty) = group.ty.clone() else { return Ok(()) };
        let ids: Vec<String> = group.members.iter().filter_map(|m| m["object"].as_str().and_then(split)).map(|(_, id)| id.to_string()).collect();
        let merged = self.rows("SELECT from_id, into_id FROM sepia.merges WHERE object_type = $1 AND from_id = ANY($2)", &[&ty, &ids])?;
        let into: HashMap<String, String> = merged.iter().map(|r| (r.get(0), r.get(1))).collect();
        for m in &mut group.members {
            if let Some(now) = m["object"].as_str().and_then(split).and_then(|(_, id)| into.get(id)) {
                m["object"] = json!(format!("{ty}/{now}"));
            }
        }
        Ok(())
    }

    /// What a group is and how much is in it: how many, the amounts by currency, who it's from when that's one person
    /// or agent, its signals with the most severe first, and its one choice when it holds only one.
    fn summary(&mut self, call: &mut Call<'_>, group: &Group, more: bool) -> Result<Value, Refusal> {
        let mut amounts: BTreeMap<String, f64> = BTreeMap::new();
        let mut counted: BTreeSet<&str> = BTreeSet::new();
        let mut rules: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for m in &group.members {
            let object = m["object"].as_str().unwrap_or_default();
            if let Some(rule) = m["rule"].as_str() {
                rules.entry(rule).or_default().insert(object);
            }
            // The queue's order puts a record's largest amount first, so that's the one it's counted with.
            if group.records && !counted.insert(object) {
                continue;
            }
            if let Some((amount, currency)) = money(&m["stake"]["amount"]) {
                *amounts.entry(currency).or_default() += amount;
            }
        }
        let count = if group.records { counted.len() } else { group.members.len() };
        let severity = |rule: &str| {
            let declared = group.ty.as_deref().and_then(|t| self.object_type(t)).and_then(|t| t.rules.get(rule)).and_then(|r| r.severity.clone());
            let rank = match declared.as_deref() {
                Some("high") => 3,
                Some("medium") => 2,
                Some("low") => 1,
                _ => 0,
            };
            (rank, declared)
        };
        let mut rules: Vec<(u8, Option<String>, &str, usize)> = rules
            .into_iter()
            .map(|(rule, on)| {
                let (rank, declared) = severity(rule);
                (rank, declared, rule, on.len())
            })
            .collect();
        rules.sort_by(|a, b| b.0.cmp(&a.0).then(b.3.cmp(&a.3)).then(a.2.cmp(b.2)));
        let rules: Vec<Value> = rules.into_iter().map(|(_, severity, rule, count)| json!({ "rule": rule, "severity": severity, "count": count })).collect();
        let from: Vec<&Value> = group.members.iter().map(|m| &m["from"]).collect();
        let first = from.first().copied().cloned().unwrap_or(Value::Null);
        let same = from.iter().all(|f| **f == first);
        let mut out = json!({
            "key": group.key,
            "section": group.section,
            "kind": group.kind,
            "type": group.ty,
            "action": group.action,
            "rule": group.rule,
            "records": group.records,
            "count": count,
            "amounts": amounts,
            "rules": rules,
            "from": if same { first } else { Value::Null },
            "late": group.members.iter().any(|m| m["late"] == true),
            "oldest": group.members.iter().filter_map(|m| m["since"].as_str()).min(),
        });
        // Past what one read gathers, the group may hold more than it counts.
        if more {
            out["more"] = json!(true);
        }
        if count == 1 {
            let mut one = group.members[0].clone();
            self.name_record(call, &mut one)?;
            out["one"] = one;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_in_the_section_its_kind_belongs_to() {
        for (kind, _) in super::super::SOURCES {
            assert!(SECTIONS.contains(&section_of(kind)), "{kind}");
        }
        assert_eq!(section_of("handle"), "do");
        assert!(on_many("Invoice/~late:DE"));
        assert!(!on_many("Invoice/I1"));
    }
}
