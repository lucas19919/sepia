//! The model map: what the live model says, for whoever looks after it. Each type in plain words,
//! where each of its values comes from (which system, table and column), its links, rules and actions, and a matrix
//! of what each level and compartment may see.
//!
//! It's for people with Build on their rail, and it's read at their own clearance, like everything else. A type they
//! can't read shows only as withheld, with what reading it needs: not its meaning, its values, its sources or its
//! count, and it isn't counted with the types they may read. A part of a type they can't read isn't named, and its
//! source isn't shown: it's counted, with what it needs, except a rule, which is left out uncounted. A binding names its system, table and column, and never a
//! login: a source's login is only ever in the environment.
//!
//! The plain reading is put together from the model's own meanings, which onboarding drafts and a person reviews, so
//! it needs no model and reads the same every time.

use super::*;
use sepia_ontology::check::Need;
use sepia_ontology::model::{Binding, Effect, Raise, Undo};
use std::collections::BTreeSet;

/// A part of a type, with what reading it needs.
struct Part {
    kind: &'static str,
    name: String,
    need: Need,
}

impl<'a> Engine<'a> {
    /// The model map, or one type of it with `type`.
    pub(super) fn model_map(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if !self.looks_after_the_model(call)? {
            return Err(Refusal::new(
                "not_a_model_manager",
                "The model map is for people who look after the model, which their role says by giving them Build.",
                "Ask whoever manages Sepia for a role with Build, if the model is your job. What a type means is on its page in Explore.",
            ));
        }
        match optional_string(args, "type") {
            None => self.map_of_the_model(call),
            Some(ty) => self.map_of_a_type(call, ty),
        }
    }

    /// A person, as themselves, with Build on their rail. Build is where the model is looked after, and the rail is
    /// how their job is said. It only narrows: what they read is still what their clearance covers.
    pub(crate) fn looks_after_the_model(&mut self, call: &Call<'_>) -> Result<bool, Refusal> {
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Ok(false);
        }
        let spaces = crate::settings::spaces(self, call.actor)?;
        Ok(spaces["spaces"].as_array().is_some_and(|s| s.iter().any(|s| s == "build")))
    }

    fn need_json(&self, need: &Need) -> Value {
        json!({ "level": self.compiled.ontology.levels.get(need.level), "compartments": need.compartments })
    }

    fn need_words(&self, need: &Need) -> String {
        let level = self.compiled.ontology.levels.get(need.level).map(String::as_str).unwrap_or("any level");
        if need.compartments.is_empty() {
            level.to_string()
        } else {
            format!("{level}, in {}", and_list(&need.compartments.iter().cloned().collect::<Vec<_>>()))
        }
    }

    /// Every type, its links, and the sources it's read from. A type the reader can't read is only named, as withheld.
    fn map_of_the_model(&mut self, call: &mut Call<'_>) -> Result<Value, Refusal> {
        let compiled = self.compiled;
        let level = call.actor.clearance.level as i32;
        let mut types = Vec::new();
        let mut links = Vec::new();
        let mut used: BTreeSet<String> = BTreeSet::new();
        for (name, t) in &compiled.ontology.object_types {
            let need = self.checker.read_need(name);
            if !call.actor.clearance.covers(&need) {
                call.withheld.push(name.clone());
                types.push(json!({ "name": name, "withheld": true, "needs": self.need_json(&need) }));
                continue;
            }
            let records: i64 = self.rows(&format!("SELECT count(*) FROM {} WHERE _level <= $1", table(name)), &[&level])?[0].get(0);
            let parts = self.parts_of(call, name);
            let shown = |kind: &str| parts.iter().filter(|p| p.kind == kind && call.actor.clearance.covers(&p.need)).count();
            let sources: Vec<String> = self.bindings_of(name).iter().map(|b| place_of(b).0).collect::<BTreeSet<_>>().into_iter().collect();
            used.extend(sources.iter().cloned());
            types.push(json!({
                "name": name,
                "meaning": t.meaning,
                "needs": self.need_json(&need),
                "records": records,
                "values": shown("value"),
                "measures": shown("measure"),
                "links": shown("link"),
                "rules": shown("rule"),
                "actions": shown("action"),
                "parts_withheld": parts.iter().filter(|p| !call.actor.clearance.covers(&p.need)).count(),
                "sources": sources,
            }));
            for (link, l) in &t.links {
                if call.actor.clearance.covers(&self.checker.member_need(name, link)) && self.can_read_type(call.actor, &l.to) {
                    links.push(json!({ "from": name, "to": l.to, "name": link, "inverse": l.inverse, "many": l.cardinality != "one" }));
                }
            }
        }
        // Only the sources a type the reader may read comes from, so a source only a withheld type uses isn't named.
        let sources: Vec<Value> = compiled
            .bindings
            .iter()
            .flat_map(|b| b.sources.iter())
            .filter(|(name, _)| used.contains(*name))
            .map(|(name, s)| json!({ "name": name, "connector": s.connector }))
            .collect();
        let live_since: Option<String> = self.rows("SELECT first_seen::text FROM sepia.model_versions WHERE version = $1", &[&compiled.version])?.first().map(|r| r.get(0));
        Ok(json!({
            "version": compiled.version,
            "live_since": live_since,
            "levels": compiled.ontology.levels,
            "compartments": compiled.ontology.compartments,
            "types": types,
            "links": links,
            "sources": sources,
        }))
    }

    /// The bindings a type is read from.
    fn bindings_of(&self, ty: &str) -> Vec<&'a Binding> {
        let compiled = self.compiled;
        compiled.bindings.iter().flat_map(|b| b.bindings.iter()).filter(|b| b.object_type == ty).collect()
    }

    /// Every part of a type: its values, measures and links, both ways, its rules and its actions, each with what
    /// reading it needs. An action needs what running it needs.
    ///
    /// A rule above the reader isn't counted either, only left out: a rule can be kept at the clearance of whoever
    /// drafted it by watching something, and a count of those would say someone above the reader is watching.
    fn parts_of(&self, call: &Call<'_>, ty: &str) -> Vec<Part> {
        let Some(t) = self.object_type(ty) else { return Vec::new() };
        let mut parts = Vec::new();
        for name in self.checker.member_names(ty) {
            let kind = if t.properties.contains_key(&name) {
                "value"
            } else if t.functions.contains_key(&name) {
                "measure"
            } else if matches!(self.checker.member(ty, &name), Mem::One(_) | Mem::Many(_)) {
                "link"
            } else {
                continue;
            };
            parts.push(Part { kind, need: self.checker.member_need(ty, &name), name });
        }
        for name in t.rules.keys() {
            let need = self.checker.member_need(ty, name);
            if call.actor.clearance.covers(&need) {
                parts.push(Part { kind: "rule", name: name.clone(), need });
            }
        }
        for name in t.actions.keys() {
            parts.push(Part { kind: "action", name: name.clone(), need: self.run_need(ty, name) });
        }
        parts
    }

    /// One type in full, as far as the reader may read it.
    fn map_of_a_type(&mut self, call: &mut Call<'_>, ty: &str) -> Result<Value, Refusal> {
        let Some(t) = self.object_type(ty) else {
            return Err(Refusal::new("unknown_type", format!("There's no type `{ty}` in the model."), "Pick a type from the map."));
        };
        let need = self.checker.read_need(ty);
        if !call.actor.clearance.covers(&need) {
            call.withheld.push(ty.to_string());
            return Ok(json!({ "name": ty, "withheld": true, "needs": self.need_json(&need) }));
        }
        let level = call.actor.clearance.level as i32;
        let records: i64 = self.rows(&format!("SELECT count(*) FROM {} WHERE _level <= $1", table(ty)), &[&level])?[0].get(0);
        let parts = self.parts_of(call, ty);
        let hidden: Vec<String> = parts.iter().filter(|p| !call.actor.clearance.covers(&p.need)).map(|p| format!("{ty}.{}", p.name)).collect();
        call.withheld.extend(hidden);
        let can = |p: &Part| call.actor.clearance.covers(&p.need);
        let more = |p: &Part| (p.need != need).then(|| self.need_json(&p.need));

        // Where it's read from.
        let bindings = self.bindings_of(ty);
        let sources: Vec<Value> = bindings
            .iter()
            .map(|b| {
                let (source, table, query) = place_of(b);
                json!({ "source": source, "table": table, "query": query, "key": b.source_key, "where": b.where_clause })
            })
            .collect();

        let mut values = Vec::new();
        let mut measures = Vec::new();
        let mut links = Vec::new();
        for p in parts.iter().filter(|p| can(p)) {
            match p.kind {
                "value" => {
                    let prop = &t.properties[&p.name];
                    let from: Vec<Value> = bindings
                        .iter()
                        .filter_map(|b| b.columns.get(&p.name).map(|c| (b, c)))
                        .map(|(b, c)| {
                            let (source, table, query) = place_of(b);
                            let mut out = json!({ "source": source, "table": table, "query": query, "column": c.from, "sql": c.sql });
                            if !c.map.is_empty() {
                                out["map"] = json!(c.map);
                            }
                            if let Some(currency) = &c.currency {
                                out["currency"] = json!(currency);
                            }
                            if let Some(column) = &c.currency_from {
                                out["currency_from"] = json!(column);
                            }
                            out
                        })
                        .collect();
                    let mut value = json!({ "name": p.name, "meaning": prop.meaning, "type": prop.ty, "from": from, "written_by": self.written_by(call, ty, &p.name) });
                    if let Some(unit) = &prop.unit {
                        value["unit"] = json!(unit);
                    }
                    if !prop.values.is_empty() {
                        value["values"] = json!(prop.values);
                    }
                    if let Some(needs) = more(p) {
                        value["needs"] = needs;
                    }
                    values.push(value);
                }
                "measure" => {
                    let f = &t.functions[&p.name];
                    let mut reads: Vec<String> = Vec::new();
                    for read in self.checker.reads.borrow().get(&format!("{ty}.{}", p.name)).into_iter().flatten() {
                        if let Read::Member { ty: owner, name } = read {
                            let named = if owner == ty { name.clone() } else { format!("{owner}.{name}") };
                            if !reads.contains(&named) {
                                reads.push(named);
                            }
                        }
                    }
                    let mut measure = json!({ "name": p.name, "meaning": f.meaning, "over": if f.over == "set" { "set" } else { "record" }, "returns": f.returns, "reads": reads });
                    if let Some(unit) = &f.unit {
                        measure["unit"] = json!(unit);
                    }
                    if let Some(needs) = more(p) {
                        measure["needs"] = needs;
                    }
                    measures.push(measure);
                }
                "link" => {
                    let (to, many) = match self.checker.member(ty, &p.name) {
                        Mem::One(to) => (to, false),
                        Mem::Many(to) => (to, true),
                        _ => continue,
                    };
                    let mut link = json!({ "name": p.name, "to": to, "many": many });
                    match t.links.get(&p.name) {
                        Some(l) => {
                            link["meaning"] = json!(l.meaning);
                            link["from"] = json!(link_sources(&bindings, &p.name));
                        }
                        // The other side of a link another type declares: it's read where that type's binding reads it.
                        None => {
                            let declared = self.object_type(&to).and_then(|o| o.links.iter().find(|(_, l)| l.to == ty && l.inverse == p.name));
                            if let Some((declared, l)) = declared {
                                link["inverse_of"] = json!(declared);
                                link["meaning"] = json!(l.meaning);
                                link["from"] = json!(link_sources(&self.bindings_of(&to), declared));
                            }
                        }
                    }
                    if let Some(needs) = more(p) {
                        link["needs"] = needs;
                    }
                    links.push(link);
                }
                _ => {}
            }
        }

        let rules: Vec<Value> = parts
            .iter()
            .filter(|p| p.kind == "rule" && can(p))
            .map(|p| {
                let r = &t.rules[&p.name];
                let mut rule = json!({ "name": p.name, "kind": r.kind, "meaning": r.meaning, "severity": r.severity, "when": r.when, "must": r.must, "suggests": r.suggests });
                if r.kind == "threshold" {
                    rule["threshold"] = json!({ "measure": r.measure, "by": r.by, "where": r.filter, "above": r.above, "below": r.below });
                }
                // What's at stake names what it reads, so it's shown only to whoever may read all of that.
                if let Some(value) = r.value.as_ref().filter(|_| call.actor.clearance.covers(&self.checker.value_need(ty, &p.name))) {
                    rule["value"] = json!(value);
                }
                rule
            })
            .collect();
        let actions: Vec<Value> = parts.iter().filter(|p| p.kind == "action" && can(p)).map(|p| self.action_on_map(call, ty, &p.name, &p.need)).collect();

        // What's withheld, counted by what it needs, never named.
        let mut withheld = Map::new();
        for kind in ["value", "measure", "link", "rule", "action"] {
            let mut groups: Vec<(Need, usize)> = Vec::new();
            for p in parts.iter().filter(|p| p.kind == kind && !can(p)) {
                match groups.iter_mut().find(|(n, _)| *n == p.need) {
                    Some(group) => group.1 += 1,
                    None => groups.push((p.need.clone(), 1)),
                }
            }
            if !groups.is_empty() {
                withheld.insert(format!("{kind}s"), json!(groups.iter().map(|(n, count)| json!({ "count": count, "needs": self.need_json(n) })).collect::<Vec<_>>()));
            }
        }

        // The questions it was written to answer, when the reader may read every part each one uses.
        let questions: Vec<String> = t
            .tests
            .iter()
            .filter(|test| {
                test.uses.iter().all(|used| {
                    let (owner, member) = used.split_once('.').unwrap_or((ty, used));
                    self.object_type(owner).is_some() && call.actor.clearance.covers(&self.checker.read_need(owner)) && call.actor.clearance.covers(&self.checker.member_need(owner, member))
                })
            })
            .map(|test| test.question.clone())
            .collect();

        // Records some of whose values raise them above the type's own level. A condition the reader can't read isn't
        // shown, only that there is one.
        let raised: Vec<Value> = t
            .security
            .raise
            .iter()
            .map(|r| match r {
                Raise::When { when, to } => json!({ "when": self.readable_expression(call, ty, when), "to": to }),
                Raise::From { link } => json!({ "from_link": call.actor.clearance.covers(&self.checker.member_need(ty, link)).then_some(link) }),
            })
            .collect();

        let reading = self.reading(call, ty, &parts, &bindings);
        let matrix = self.matrix(call, &parts)?;
        Ok(json!({
            "name": ty,
            "meaning": t.meaning,
            "needs": self.need_json(&need),
            "records": records,
            "reading": reading,
            "questions": questions,
            "sources": sources,
            "values": values,
            "measures": measures,
            "links": links,
            "rules": rules,
            "actions": actions,
            "withheld": withheld,
            "raised": raised,
            "matrix": matrix,
        }))
    }

    /// An expression as written, if the reader may read everything it reads.
    fn readable_expression(&self, call: &Call<'_>, ty: &str, expression: &str) -> Option<String> {
        let checked = self.check(ty, expression).ok()?;
        self.covers(call.actor, ty, &checked.reads).then(|| expression.to_string())
    }

    /// The actions the reader may see that write this value on its own type, or make a record of it.
    fn written_by(&self, call: &Call<'_>, ty: &str, property: &str) -> Vec<String> {
        let mut by = Vec::new();
        for (owner, o) in &self.compiled.ontology.object_types {
            for (name, a) in &o.actions {
                let writes = a.effects.iter().chain(a.on_done.iter()).any(|e| match e {
                    Effect::Set(set) => owner == ty && set.contains_key(property),
                    Effect::Create { ty: made, set, .. } => made == ty && set.contains_key(property),
                    _ => false,
                });
                if writes && call.actor.clearance.covers(&self.run_need(owner, name)) {
                    by.push(if owner == ty { name.clone() } else { format!("{owner}.{name}") });
                }
            }
        }
        by
    }

    /// One action: who may run it, who approves, what it reads first, what goes out and to where, and what it writes.
    fn action_on_map(&self, call: &Call<'_>, ty: &str, name: &str, need: &Need) -> Value {
        let t = self.object_type(ty).expect("the caller found it");
        let a = &t.actions[name];
        let security = t.security.actions.get(name);
        let approval = match security.map(|s| &s.eyes) {
            None => json!({ "eyes": 0 }),
            Some(Eyes::Fixed(n)) => json!({ "eyes": n }),
            Some(Eyes::ByLevel(by)) => json!({ "by_level": by }),
            Some(Eyes::When(cases)) => json!({
                "cases": cases.iter().map(|c| json!({ "when": c.when.as_deref().and_then(|w| self.readable_expression(call, ty, w)), "eyes": c.eyes.most() })).collect::<Vec<_>>()
            }),
        };
        let readable = |path: &str| path.starts_with("params.") || self.readable_expression(call, ty, path).is_some();
        let reads_first: Vec<&String> = a.context.iter().filter(|p| readable(p)).collect();
        let mut sends = Vec::new();
        for effect in &a.effects {
            if let Effect::Call { system, operation, .. } = effect {
                let released: Vec<&String> = t.security.releases.iter().filter(|r| &r.to == system).flat_map(|r| r.fields.iter()).collect();
                let fields: Vec<&&String> = released.iter().filter(|f| readable(f)).collect();
                sends.push(json!({ "system": system, "operation": operation, "fields": fields, "fields_withheld": released.len() - fields.len() }));
            }
        }
        let mut afterwards: Vec<String> = Vec::new();
        for effect in a.effects.iter().chain(a.on_done.iter()) {
            if let Effect::Set(set) = effect {
                for key in set.keys() {
                    if call.actor.clearance.covers(&self.checker.member_need(ty, key)) && !afterwards.contains(key) {
                        afterwards.push(key.clone());
                    }
                }
            }
        }
        let undo = match &a.undo {
            Undo::Irreversible => Value::Null,
            Undo::Action { action, .. } => json!(action),
        };
        json!({
            "name": name,
            "meaning": a.meaning,
            "use_when": a.use_when,
            "runs_at": self.need_json(need),
            "approval": approval,
            "allowed_if": a.allowed_if.as_deref().and_then(|w| self.readable_expression(call, ty, w)),
            "reads_first": reads_first,
            "sends": sends,
            "afterwards": afterwards,
            "undo": undo,
        })
    }

    /// A row for each level, alone or with each set of compartments the type's parts ask for, and a column for each
    /// clearance a part needs. Each column names the parts the reader may read and counts the rest. Each row says how
    /// many people are cleared so, and whether the reader is.
    fn matrix(&mut self, call: &Call<'_>, parts: &[Part]) -> Result<Value, Refusal> {
        let mut needs: Vec<Need> = Vec::new();
        for p in parts {
            if !needs.contains(&p.need) {
                needs.push(p.need.clone());
            }
        }
        needs.sort_by(|a, b| (a.level, a.compartments.len(), &a.compartments).cmp(&(b.level, b.compartments.len(), &b.compartments)));
        let relevant: BTreeSet<String> = needs.iter().flat_map(|n| n.compartments.iter().cloned()).collect();
        let compiled = self.compiled;
        let levels = &compiled.ontology.levels;

        // People, by their level and the compartments that matter here.
        let mut people: Vec<(usize, BTreeSet<String>)> = Vec::new();
        for row in self.rows("SELECT level, compartments FROM sepia.actors WHERE kind = 'person' AND disabled_at IS NULL", &[])? {
            let level: String = row.get(0);
            let held: Vec<String> = row.get(1);
            if let Some(at) = levels.iter().position(|l| *l == level) {
                people.push((at, held.into_iter().filter(|c| relevant.contains(c)).collect()));
            }
        }
        let mut sets: Vec<BTreeSet<String>> = vec![BTreeSet::new()];
        for set in needs.iter().map(|n| n.compartments.clone()).chain(std::iter::once(relevant.clone())).chain(people.iter().map(|(_, c)| c.clone())) {
            if !sets.contains(&set) {
                sets.push(set);
            }
        }
        sets.sort_by(|a, b| (a.len(), a).cmp(&(b.len(), b)));
        let mine: BTreeSet<String> = call.actor.clearance.compartments.iter().filter(|c| relevant.contains(*c)).cloned().collect();

        let columns: Vec<Value> = needs
            .iter()
            .map(|need| {
                let shown: Vec<Value> = parts.iter().filter(|p| p.need == *need && call.actor.clearance.covers(&p.need)).map(|p| json!({ "kind": p.kind, "name": p.name })).collect();
                let withheld = parts.iter().filter(|p| p.need == *need).count() - shown.len();
                json!({ "needs": self.need_json(need), "parts": shown, "withheld": withheld })
            })
            .collect();
        let mut rows = Vec::new();
        for (at, _) in levels.iter().enumerate() {
            for set in &sets {
                let clearance = Need { level: at, compartments: set.clone() };
                rows.push(json!({
                    "level": levels[at],
                    "compartments": set,
                    "sees": needs.iter().map(|n| clearance.covers(n)).collect::<Vec<_>>(),
                    "people": people.iter().filter(|(l, c)| *l == at && c == set).count(),
                    "you": call.actor.clearance.level == at && mine == *set,
                }));
            }
        }
        Ok(json!({ "columns": columns, "rows": rows }))
    }

    /// The type in plain words, from the model's own meanings: what it is, where it's read from, how it links, its
    /// signals and checks, its actions and who approves them, and who reads it. Only what the reader may read is in it.
    fn reading(&self, call: &Call<'_>, ty: &str, parts: &[Part], bindings: &[&Binding]) -> Vec<String> {
        let t = self.object_type(ty).expect("the caller found it");
        let can = |p: &Part| call.actor.clearance.covers(&p.need);
        let mut said = Vec::new();
        if !t.meaning.trim().is_empty() {
            said.push(sentence(&t.meaning));
        }

        let places: Vec<String> = bindings
            .iter()
            .map(|b| {
                let (source, table, query) = place_of(b);
                let key = if b.source_key.is_empty() { String::new() } else { format!(", found by its {}", and_list(&b.source_key.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>())) };
                if query { format!("a query on `{table}` in {source}{key}") } else { format!("a row of `{table}` in {source}{key}") }
            })
            .collect();
        said.push(match places.len() {
            0 => "It isn't read from any source: Sepia keeps it itself.".to_string(),
            1 => format!("Each one is {}.", places[0]),
            _ => format!("Each one is read from {}, and records from each are matched into one.", and_list(&places)),
        });

        let link_words = |many: bool| -> Vec<String> {
            parts
                .iter()
                .filter(|p| p.kind == "link" && can(p))
                .filter(|p| matches!(self.checker.member(ty, &p.name), Mem::Many(_)) == many)
                .map(|p| if many { words_of_name(&p.name) } else { format!("its {}", words_of_name(&p.name)) })
                .collect()
        };
        let (ones, manies) = (link_words(false), link_words(true));
        if !ones.is_empty() {
            said.push(format!("Each one has {}.", and_list(&ones)));
        }
        if !manies.is_empty() {
            said.push(format!("Each one can have many {}.", and_list(&manies)));
        }

        for p in parts.iter().filter(|p| p.kind == "rule" && can(p)) {
            let r = &t.rules[&p.name];
            let label = capitalised(&words_of_name(&p.name));
            let first = match (r.kind.as_str(), r.severity.as_deref()) {
                ("flag", Some(severity)) => format!("{label} is a signal it raises, of {severity} severity."),
                ("flag", None) => format!("{label} is a signal it raises."),
                _ => format!("{label} is a check on each one."),
            };
            said.push(if r.meaning.trim().is_empty() { first } else { format!("{first} {}", sentence(&r.meaning)) });
        }

        for p in parts.iter().filter(|p| p.kind == "action" && can(p)) {
            let a = &t.actions[&p.name];
            let mut words = format!("{} is an action people cleared for {} can take.", capitalised(&words_of_name(&p.name)), self.need_words(&p.need));
            if !a.meaning.trim().is_empty() {
                words.push(' ');
                words.push_str(&sentence(&a.meaning));
            }
            if let Some(approval) = t.security.actions.get(&p.name).map(|s| approval_words(&s.eyes)) {
                words.push(' ');
                words.push_str(&approval);
            }
            let systems: Vec<String> = a.effects.iter().filter_map(|e| if let Effect::Call { system, .. } = e { Some(system.clone()) } else { None }).collect::<BTreeSet<_>>().into_iter().collect();
            if !systems.is_empty() {
                words.push_str(&format!(" It goes out to {}.", and_list(&systems)));
            }
            words.push_str(match &a.undo {
                Undo::Irreversible => " It can't be undone.",
                Undo::Action { .. } => " It can be undone.",
            });
            said.push(words);
        }

        let need = self.checker.read_need(ty);
        let mut who = format!("People cleared for {} read them.", self.need_words(&need));
        let mut higher: Vec<(Need, Vec<String>)> = Vec::new();
        for p in parts.iter().filter(|p| p.kind == "value" && can(p) && p.need != need) {
            match higher.iter_mut().find(|(n, _)| *n == p.need) {
                Some(group) => group.1.push(words_of_name(&p.name)),
                None => higher.push((p.need.clone(), vec![words_of_name(&p.name)])),
            }
        }
        for (n, names) in &higher {
            let verb = if names.len() == 1 { "needs" } else { "need" };
            who.push_str(&format!(" {} {verb} {}.", capitalised(&and_list(names)), self.need_words(n)));
        }
        if parts.iter().any(|p| !can(p)) {
            who.push_str(" Some of it needs more than you're cleared for, so it's withheld from you.");
        }
        said.push(who);
        said
    }
}

/// Where a binding reads from: its source, its table, and whether that table is the first a query reads.
fn place_of(b: &Binding) -> (String, String, bool) {
    if let Some(from) = &b.from {
        let (source, table) = from.split_once('.').unwrap_or(("", from));
        let source = b.source.clone().unwrap_or_else(|| source.to_string());
        return (source, plain_table(table), false);
    }
    let source = b.record_source();
    let table = b.query.as_deref().and_then(first_table).unwrap_or_else(|| "a query".to_string());
    (source, table, true)
}

/// A table without the default schema's name, which says nothing.
fn plain_table(table: &str) -> String {
    table.strip_prefix("public.").unwrap_or(table).to_string()
}

/// The first table a query reads from, outside any subquery in brackets.
fn first_table(query: &str) -> Option<String> {
    let mut depth = 0i32;
    let mut outside = String::new();
    for c in query.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth == 0 => outside.push(c),
            _ => {}
        }
        if c == '(' || c == ')' {
            outside.push(' ');
        }
    }
    let words: Vec<&str> = outside.split_whitespace().collect();
    let at = words.iter().position(|w| w.eq_ignore_ascii_case("from"))?;
    let table = words.get(at + 1)?.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'));
    (!table.is_empty()).then(|| plain_table(table))
}

/// Where a link is read in each binding that reads it.
fn link_sources(bindings: &[&Binding], link: &str) -> Vec<Value> {
    bindings
        .iter()
        .filter_map(|b| b.links.get(link).map(|l| (b, l)))
        .map(|(b, l)| {
            let (source, table, query) = place_of(b);
            json!({ "source": source, "table": table, "query": query, "columns": l.columns, "sql": l.sql, "on": l.on })
        })
        .collect()
}

/// Who approves, in words.
fn approval_words(eyes: &Eyes) -> String {
    let one = |n: i64| match n {
        0 => "it goes ahead at once",
        2 => "one person approves it",
        _ => "two people approve it",
    };
    match eyes {
        Eyes::Fixed(n) => format!("{}.", capitalised(one(*n))),
        Eyes::ByLevel(_) => "How many approve it depends on the level of whoever takes it.".to_string(),
        Eyes::When(cases) => {
            let mut said: Vec<i64> = Vec::new();
            for c in cases {
                let n = c.eyes.most();
                if !said.contains(&n) {
                    said.push(n);
                }
            }
            match said.as_slice() {
                [n] => format!("{}.", capitalised(one(*n))),
                [first, rest @ ..] => {
                    let last = rest.last().copied().unwrap_or(*first);
                    format!("In some cases {}, and otherwise {}.", one(*first), one(last))
                }
                [] => String::new(),
            }
        }
    }
}

fn capitalised(words: &str) -> String {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Text ending in a full stop, as a sentence should.
fn sentence(text: &str) -> String {
    let text = text.trim();
    if text.ends_with(['.', '!', '?']) { text.to_string() } else { format!("{text}.") }
}

fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("model_map", |e, c, a| e.model_map(c, a)),
];
