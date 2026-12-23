//! Impact before change: before a change is published, what uses what it touches, what would break,
//! and who would see more or less. It fills the review's "What it touches", read at the reviewer's clearance like the
//! rest of a change.
//!
//! - Only the parts of the change the reviewer may read count as touched, so nothing that uses a part above them is
//!   said to be touched by it.
//! - What uses it: the model's own measures, rules and actions that read what changes, the boards and lists anyone
//!   kept, and the agents whose trigger or room names it. A board, list, agent or part of the model the reviewer can't
//!   read isn't named or counted. It's in the audit log's withheld, as every read keeps what it held back.
//! - What breaks: a board's chart, a list or an agent that names something the change takes out, or whose condition
//!   doesn't work with the changed model, and an agent that would no longer be cleared for what it handles. The model's
//!   own measures, rules and actions can't break, since a draft that doesn't compile can't be published.
//! - Who sees more or less: for each type and part of it whose clearance changes, how many people could read it before
//!   and after. It's only said of parts the reviewer may read, so every level and compartment it names is one they're
//!   cleared for. People are counted, never named. Records raised above their type's level aren't counted yet.

use super::*;
use crate::actors::{self, Actor};
use crate::dashboards::{self, Written};
use sepia_ontology::check::Mem;
use sepia_ontology::infer::{Read, Scope};
use std::collections::BTreeMap;

/// What a change does to a type, or one of its parts. A type itself is keyed with an empty member.
#[derive(Clone, Copy, PartialEq)]
enum Touch {
    /// Taken out of the model.
    Gone,
    /// Read, worked out or written differently.
    Changed,
    /// Kept as it was, with a different clearance.
    Cleared,
}

type Key = (String, String);

/// Something a saved question or an agent names in the model.
enum Use {
    Type(String),
    Member(String, String),
    Rule(String, String),
    Action(String, String),
    /// An expression on a type: a filter, a sort, a column or a group.
    Expr(String, String),
}

/// A checker over a compiled model, run once, with nothing left in its diagnostics.
fn checker(c: &Compiled) -> Checker<'_> {
    let k = Checker::new(&c.ontology, c.bindings.as_ref(), &c.profiles);
    k.run();
    *k.diags.borrow_mut() = Default::default();
    k
}

/// What an expression on a type reads, if it checks against this model.
fn reads_in(k: &Checker<'_>, ty: &str, text: &str) -> Option<Vec<Read>> {
    if !k.ont.object_types.contains_key(ty) || sepia_query::too_big(text).is_some() {
        return None;
    }
    let result = k.expression(text, Scope { ty: Some(ty), ..Default::default() }, "expression");
    let mut diags = k.diags.borrow_mut();
    let failed = !diags.errors.is_empty();
    *diags = Default::default();
    if failed { None } else { result.map(|r| r.1) }
}

fn members_of(reads: &[Read]) -> impl Iterator<Item = Key> + '_ {
    reads.iter().filter_map(|r| match r {
        Read::Member { ty, name } => Some((ty.clone(), name.clone())),
        _ => None,
    })
}

/// "Open order count, on orders".
fn on_type(ty: &str, name: &str) -> String {
    format!("{}, on {}", words(name), plural_words(ty).to_lowercase())
}

/// What a list or a chart's `query` names: its type, columns, condition, sort, signal and the links it was followed
/// along, with their conditions.
fn uses_of_query(spec: &Value, about: Option<&str>) -> Vec<Use> {
    let mut uses = Vec::new();
    let expr = |ty: &str, text: Option<&str>, uses: &mut Vec<Use>| {
        if let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) {
            let text = match about {
                Some(object) => text.replace("$record", &format!("record({})", serde_json::to_string(object).unwrap_or_default())),
                None => text.to_string(),
            };
            uses.push(Use::Expr(ty.to_string(), text));
        }
    };
    let Some(ty) = spec["type"].as_str() else { return uses };
    uses.push(Use::Type(ty.to_string()));
    for field in spec["fields"].as_array().into_iter().flatten() {
        expr(ty, field.as_str(), &mut uses);
    }
    expr(ty, spec["filter"].as_str(), &mut uses);
    expr(ty, spec["sort"].as_str(), &mut uses);
    if let Some(rule) = spec["flagged"].as_str() {
        uses.push(Use::Rule(ty.to_string(), rule.to_string()));
    }
    for row in spec["ui"]["rows"].as_array().into_iter().flatten() {
        expr(ty, row["path"].as_str(), &mut uses);
    }
    let mut via = spec.get("via").filter(|v| v.is_object());
    while let Some(hop) = via {
        if let (Some(from), Some(link)) = (hop["type"].as_str(), hop["link"].as_str()) {
            uses.push(Use::Type(from.to_string()));
            uses.push(Use::Member(from.to_string(), link.to_string()));
            expr(from, hop["filter"].as_str(), &mut uses);
            if let Some(rule) = hop["flagged"].as_str() {
                uses.push(Use::Rule(from.to_string(), rule.to_string()));
            }
        }
        via = hop.get("via").filter(|v| v.is_object());
    }
    uses
}

/// What a chart's read names.
fn uses_of_widget(source: &Value, about: Option<&str>) -> Vec<Use> {
    let args = &source["args"];
    match source["tool"].as_str().unwrap_or_default() {
        "metric" => {
            let Some((ty, function)) = args["name"].as_str().and_then(|n| n.split_once('.')) else { return Vec::new() };
            let mut uses = vec![Use::Type(ty.to_string())];
            if function != "count" {
                uses.push(Use::Member(ty.to_string(), function.to_string()));
            }
            for key in ["group_by", "filter"] {
                if let Some(text) = args[key].as_str().filter(|t| !t.trim().is_empty()) {
                    uses.push(Use::Expr(ty.to_string(), text.to_string()));
                }
            }
            uses
        }
        "query" => uses_of_query(args, about),
        "analysis" => {
            let Some((ty, function)) = args["measure"].as_str().and_then(|n| n.split_once('.')) else { return Vec::new() };
            let mut uses = vec![Use::Type(ty.to_string())];
            if function != "count" {
                uses.push(Use::Member(ty.to_string(), function.to_string()));
            }
            for key in ["filter", "by", "across", "dated_by"] {
                if let Some(text) = args[key].as_str().filter(|t| !t.trim().is_empty()) {
                    uses.push(Use::Expr(ty.to_string(), text.to_string()));
                }
            }
            uses
        }
        "flags" => {
            let mut uses = Vec::new();
            if let Some(ty) = args["type"].as_str() {
                uses.push(Use::Type(ty.to_string()));
                if let Some(rule) = args["rule"].as_str() {
                    uses.push(Use::Rule(ty.to_string(), rule.to_string()));
                }
            }
            uses
        }
        _ => Vec::new(),
    }
}

/// Who may read something, before and after, and how many people that is each way.
struct Sight {
    name: String,
    was: Option<Need>,
    now: Option<Need>,
}

impl<'a> Engine<'a> {
    /// What a change touches, as the reader may read it, from the parts they may read. `above` says whether something
    /// they can't read would break too: it's one line, which names and counts nothing, and while it's so they can't
    /// publish the change, as a rollback that widens who sees something waits for someone cleared for it.
    pub(super) fn what_it_touches(&mut self, call: &mut Call<'_>, s: &Stored, parts: &[Seen]) -> Result<Value, Refusal> {
        let reader = call.actor;
        let visible: Vec<&Seen> = parts.iter().filter(|p| p.is_a_change() && reader.clearance.covers(&p.need)).collect();
        let mut theirs = self.touched(call, s, &visible)?;
        if !theirs.is_null() {
            let above = self.breaks_beyond(s, parts, &theirs)?;
            theirs["above"] = json!(above);
        }
        Ok(theirs)
    }

    /// Whether publishing a change would break something this person can't read, or break it through a part of the
    /// change they can't read.
    pub(crate) fn change_breaks_above(&mut self, actor: &Actor, name: &str) -> Result<bool, Refusal> {
        let Some(s) = self.stored_change(name)? else { return Ok(false) };
        let levels = self.compiled.ontology.levels.clone();
        let parts = compare(&s, &levels).parts;
        let visible: Vec<&Seen> = parts.iter().filter(|p| p.is_a_change() && actor.clearance.covers(&p.need)).collect();
        let mut call = Call::new(actor);
        let theirs = self.touched(&mut call, &s, &visible)?;
        self.breaks_beyond(&s, &parts, &theirs)
    }

    /// Whether what the change breaks, read by someone cleared for everything from every part of it, holds anything
    /// that isn't in what one reader was told breaks. Nothing of it is returned, so its reads are kept from the record.
    fn breaks_beyond(&mut self, s: &Stored, parts: &[Seen], theirs: &Value) -> Result<bool, Refusal> {
        let ontology = &self.compiled.ontology;
        let everything = Actor {
            id: crate::health::SEPIA.to_string(),
            kind: "person".to_string(),
            works_for: None,
            via: None,
            clearance: Need { level: ontology.levels.len().saturating_sub(1), compartments: ontology.compartments.iter().cloned().collect() },
        };
        let all: Vec<&Seen> = parts.iter().filter(|p| p.is_a_change()).collect();
        let mut call = Call::new(&everything);
        let whole = self.touched(&mut call, s, &all)?;
        let told: BTreeSet<&str> = theirs["breaks"].as_array().into_iter().flatten().filter_map(|b| b["key"].as_str()).collect();
        Ok(whole["breaks"].as_array().into_iter().flatten().filter_map(|b| b["key"].as_str()).any(|key| !told.contains(key)))
    }

    /// What a change touches, as the reader may read it. `visible` is each part they may read that the change does
    /// something to. Nothing is said until the draft compiles, since what breaks is read against it.
    fn touched(&mut self, call: &mut Call<'_>, s: &Stored, visible: &[&Seen]) -> Result<Value, Refusal> {
        // A change that isn't drafted yet, or that does nothing the reader may read, touches nothing to tell them of.
        if visible.is_empty() {
            return Ok(Value::Null);
        }
        let Some(draft) = compiled_from(&s.ontology, &s.bindings, &s.connectors) else { return Ok(Value::Null) };
        let live = match (&s.live_ontology, &s.live_bindings) {
            (Some(o), Some(b)) => compiled_from(o, b, &s.connectors),
            _ => None,
        };
        let dk = checker(&draft);
        let lk = live.as_ref().map(checker);
        let levels = self.compiled.ontology.levels.clone();

        // What the change does, part by part, as far as the reviewer may read it.
        let mut touched: BTreeMap<Key, Touch> = BTreeMap::new();
        let mut sights: Vec<Sight> = Vec::new();
        for p in visible {
            if p.part == SHARED {
                continue;
            }
            if let Some((ty, action)) = p.part.split_once('.') {
                let gone = !draft.ontology.object_types.get(ty).is_some_and(|t| t.actions.contains_key(action));
                touched.insert((ty.to_string(), action.to_string()), if gone { Touch::Gone } else { Touch::Changed });
                continue;
            }
            let ty = p.part.as_str();
            let now = draft.ontology.object_types.get(ty);
            let was = live.as_ref().and_then(|c| c.ontology.object_types.get(ty));
            let (Some(w), Some(lk)) = (was, lk.as_ref()) else {
                // A new type: nothing used it before, and everyone cleared for it sees more.
                sights.push(Sight { name: plural_words(ty), was: None, now: Some(dk.read_need(ty)) });
                continue;
            };
            let Some(t) = now else {
                touched.insert((ty.to_string(), String::new()), Touch::Gone);
                for member in w.properties.keys().chain(w.links.keys()).chain(w.functions.keys()).chain(w.rules.keys()) {
                    touched.insert((ty.to_string(), member.clone()), Touch::Gone);
                }
                sights.push(Sight { name: plural_words(ty), was: Some(lk.read_need(ty)), now: None });
                continue;
            };
            if lk.read_need(ty) != dk.read_need(ty) {
                touched.insert((ty.to_string(), String::new()), Touch::Cleared);
                sights.push(Sight { name: plural_words(ty), was: Some(lk.read_need(ty)), now: Some(dk.read_need(ty)) });
            }
            let now_bound = bindings_of(draft.bindings.as_ref(), ty);
            let was_bound = bindings_of(live.as_ref().and_then(|c| c.bindings.as_ref()), ty);
            let links_read = |bound: &[&Binding], link: &str| bound.iter().filter_map(|b| b.links.get(link)).map(|l| format!("{l:?}")).collect::<Vec<_>>().join("|");
            let mut differs: Vec<(String, Option<bool>)> = Vec::new();
            for (name, old) in &w.properties {
                differs.push((name.clone(), t.properties.get(name).map(|p| p.ty != old.ty || p.values != old.values || read_as(&now_bound, name) != read_as(&was_bound, name))));
            }
            for (name, old) in &w.functions {
                differs.push((name.clone(), t.functions.get(name).map(|f| f.expression != old.expression || f.over != old.over || f.returns != old.returns)));
            }
            for (name, old) in &w.links {
                differs.push((name.clone(), t.links.get(name).map(|l| l.to != old.to || l.cardinality != old.cardinality || links_read(&now_bound, name) != links_read(&was_bound, name))));
            }
            for (name, old) in &w.rules {
                differs.push((name.clone(), t.rules.get(name).map(|r| r.kind != old.kind || r.when != old.when || r.must != old.must)));
            }
            for (name, differs) in differs {
                let key = (ty.to_string(), name.clone());
                match differs {
                    None => {
                        touched.insert(key, Touch::Gone);
                        sights.push(Sight { name: on_type(ty, &name), was: Some(lk.member_need(ty, &name)), now: None });
                    }
                    Some(changed) => {
                        let (before, after) = (lk.member_need(ty, &name), dk.member_need(ty, &name));
                        if before != after {
                            sights.push(Sight { name: on_type(ty, &name), was: Some(before), now: Some(after) });
                            touched.insert(key, if changed { Touch::Changed } else { Touch::Cleared });
                        } else if changed {
                            touched.insert(key, Touch::Changed);
                        }
                    }
                }
            }
            for name in t.properties.keys().chain(t.links.keys()).chain(t.functions.keys()).chain(t.rules.keys()) {
                let new = !w.properties.contains_key(name) && !w.links.contains_key(name) && !w.functions.contains_key(name) && !w.rules.contains_key(name);
                // A new part is seen by everyone cleared for it, but it's only worth saying when it needs more than the type.
                if new && dk.member_need(ty, name) != dk.read_need(ty) {
                    sights.push(Sight { name: on_type(ty, name), was: None, now: Some(dk.member_need(ty, name)) });
                }
            }
        }

        // What in the live model reads what changes, through any number of its measures.
        let mut affected: BTreeMap<Key, Vec<Key>> = BTreeMap::new();
        if let (Some(live), Some(lk)) = (live.as_ref(), lk.as_ref()) {
            let reads = lk.reads.borrow().clone();
            loop {
                let mut grew = false;
                for (ty, t) in &live.ontology.object_types {
                    for name in t.functions.keys().chain(t.rules.keys()) {
                        let key = (ty.clone(), name.clone());
                        if touched.contains_key(&key) || affected.contains_key(&key) {
                            continue;
                        }
                        let by: Vec<Key> = reads.get(&format!("{ty}.{name}")).map(|r| members_of(r).filter(|m| touched.contains_key(m) || affected.contains_key(m)).collect()).unwrap_or_default();
                        if !by.is_empty() {
                            affected.insert(key, by);
                            grew = true;
                        }
                    }
                }
                if !grew {
                    break;
                }
            }
        }
        let changes = |key: &Key| touched.contains_key(key) || affected.contains_key(key) || touched.contains_key(&(key.0.clone(), String::new()));
        let reader = call.actor;
        let named = |keys: &[Key]| -> Vec<String> {
            let mut out: Vec<String> = keys.iter().map(|(t, n)| if n.is_empty() { plural_words(t) } else { on_type(t, n) }).collect();
            out.dedup();
            out
        };

        // The model's own measures, rules and actions that read what changes.
        let mut measures = Vec::new();
        let mut rules = Vec::new();
        let mut actions = Vec::new();
        if let (Some(live), Some(lk)) = (live.as_ref(), lk.as_ref()) {
            for ((ty, name), by) in &affected {
                let still = draft.ontology.object_types.get(ty).is_some_and(|t| t.functions.contains_key(name) || t.rules.contains_key(name));
                let mut need = lk.member_need(ty, name);
                if still {
                    need.join(&dk.member_need(ty, name));
                }
                if !reader.clearance.covers(&need) {
                    call.withheld.push(format!("{ty}.{name}"));
                    continue;
                }
                let entry = json!({ "type": ty, "name": name, "said": on_type(ty, name), "reads": named(by) });
                if live.ontology.object_types[ty].functions.contains_key(name) { measures.push(entry) } else { rules.push(entry) }
            }
            for (ty, t) in &live.ontology.object_types {
                for (name, a) in &t.actions {
                    if touched.contains_key(&(ty.clone(), name.clone())) {
                        continue;
                    }
                    let mut by: Vec<Key> = Vec::new();
                    for text in a.context.iter().filter(|c| !c.starts_with("params.")).chain(a.allowed_if.iter()) {
                        by.extend(reads_in(lk, ty, text).iter().flat_map(|r| members_of(r).collect::<Vec<_>>()).filter(|k| changes(k)));
                    }
                    if by.is_empty() {
                        continue;
                    }
                    let mut need = lk.run_need(ty, name);
                    if draft.ontology.object_types.get(ty).is_some_and(|t| t.actions.contains_key(name)) {
                        need.join(&dk.run_need(ty, name));
                    }
                    if !reader.clearance.covers(&need) {
                        call.withheld.push(format!("{ty}.{name}"));
                        continue;
                    }
                    actions.push(json!({ "type": ty, "name": name, "said": on_type(ty, name), "reads": named(&by) }));
                }
            }
        }

        // Whether the reviewer may read everything a use names, in the live model.
        let readable = |engine: &Engine<'_>, uses: &[Use]| {
            uses.iter().all(|u| match u {
                Use::Type(ty) => engine.can_read_type(reader, ty),
                Use::Member(ty, name) | Use::Rule(ty, name) => engine.can_read_type(reader, ty) && reader.clearance.covers(&engine.checker.member_need(ty, name)),
                Use::Action(ty, name) => engine.can_read_type(reader, ty) && reader.clearance.covers(&engine.run_need(ty, name)),
                Use::Expr(ty, text) => engine.can_read_type(reader, ty) && engine.check(ty, text).is_ok_and(|c| engine.covers(reader, ty, &c.reads)),
            })
        };
        // What in the live model a use reads.
        let keys_of = |uses: &[Use]| -> Vec<Key> {
            let mut keys = Vec::new();
            for u in uses {
                match u {
                    Use::Type(ty) => keys.push((ty.clone(), String::new())),
                    Use::Member(ty, name) | Use::Rule(ty, name) | Use::Action(ty, name) => keys.push((ty.clone(), name.clone())),
                    Use::Expr(ty, text) => {
                        keys.push((ty.clone(), String::new()));
                        if let Some(reads) = lk.as_ref().and_then(|lk| reads_in(lk, ty, text)) {
                            keys.extend(members_of(&reads));
                        }
                    }
                }
            }
            keys
        };
        let uses_what_changes = |uses: &[Use]| -> Vec<Key> {
            let mut keys: Vec<Key> = keys_of(uses).into_iter().filter(|k| changes(k)).collect();
            keys.sort();
            keys.dedup();
            keys
        };
        // Why a use wouldn't work with the changed model, if it wouldn't.
        let broken = |uses: &[Use]| -> Vec<String> {
            let mut why: Vec<String> = Vec::new();
            for u in uses {
                let said = match u {
                    Use::Type(ty) => (!draft.ontology.object_types.contains_key(ty)).then(|| format!("{} are taken out of the model", plural_words(ty))),
                    Use::Member(ty, name) => matches!(dk.member(ty, name), Mem::Missing).then(|| format!("{} is taken out", on_type(ty, name))),
                    Use::Rule(ty, name) => (!draft.ontology.object_types.get(ty).is_some_and(|t| t.rules.contains_key(name))).then(|| format!("the signal {} is taken out", on_type(ty, name).to_lowercase())),
                    Use::Action(ty, name) => (!draft.ontology.object_types.get(ty).is_some_and(|t| t.actions.contains_key(name))).then(|| format!("{} is taken out, so nobody can do it", on_type(ty, name))),
                    Use::Expr(ty, text) if draft.ontology.object_types.contains_key(ty) && reads_in(&dk, ty, text).is_none() => {
                        // Say what it reads that's taken out, if that's why.
                        let gone = lk.as_ref().and_then(|lk| reads_in(lk, ty, text)).and_then(|reads| members_of(&reads).find(|k| touched.get(k) == Some(&Touch::Gone)));
                        Some(match gone {
                            Some((t, n)) => format!("{} is taken out", on_type(&t, &n)),
                            None => "a condition or column in it doesn't work with the changed model".to_string(),
                        })
                    }
                    Use::Expr(..) => None,
                };
                if let Some(said) = said.filter(|s| !why.contains(s)) {
                    why.push(said);
                }
            }
            why
        };
        let mut breaks: Vec<Value> = Vec::new();

        // Boards, anyone's: a chart that reads what changes, on a board whose title and chart the reviewer may read.
        let mut boards: Vec<Value> = Vec::new();
        let rows = self.rows(
            "SELECT d.id, d.title, d.owner, d.writer_level, d.writer_compartments, d.about_type, w.id, w.title, w.kind, w.source, w.writer_level, w.writer_compartments
             FROM sepia.widgets w JOIN sepia.dashboards d ON d.id = w.dashboard_id ORDER BY d.id, w.position, w.id",
            &[],
        )?;
        for r in &rows {
            let (board, title, owner): (i64, String, String) = (r.get(0), r.get(1), r.get(2));
            let about: Option<String> = r.get(5);
            let (widget, chart, kind, source): (i64, String, String, Value) = (r.get(6), r.get(7), r.get(8), r.get(9));
            let about_record = about.as_ref().map(|t| format!("{t}/"));
            let uses = uses_of_widget(&source, about_record.as_deref());
            let by = uses_what_changes(&uses);
            if by.is_empty() {
                continue;
            }
            let (board_level, board_compartments) = dashboards::stamp(&mut self.client, &levels, &owner, r.get(3), r.get(4));
            let (chart_level, chart_compartments) = dashboards::stamp(&mut self.client, &levels, &owner, r.get(10), r.get(11));
            let written = Written { writer_level: chart_level, writer_compartments: &chart_compartments, kind: &kind, source: &source };
            if !dashboards::sees_title(reader, board_level, &board_compartments) {
                call.withheld.push(format!("board:{board}"));
                continue;
            }
            if dashboards::withheld(self, reader, &written) || !readable(self, &uses) {
                call.withheld.push(format!("widget:{widget}"));
                continue;
            }
            let chart = dashboards::shown_title(reader, &written, chart);
            let why = broken(&uses);
            if !why.is_empty() {
                breaks.push(json!({ "kind": "board", "id": board, "key": format!("widget:{widget}"), "name": format!("{chart}, on {title}"), "why": why }));
            }
            let at = match boards.iter().position(|b| b["id"] == board) {
                Some(at) => at,
                None => {
                    boards.push(json!({ "id": board, "title": title, "owner": owner, "charts": [] }));
                    boards.len() - 1
                }
            };
            boards[at]["charts"].as_array_mut().expect("made above").push(json!({ "id": widget, "title": chart, "reads": named(&by), "breaks": !why.is_empty() }));
        }
        // Lists, anyone's, kept as their question.
        let mut lists: Vec<Value> = Vec::new();
        let levels = self.compiled.ontology.levels.clone();
        for r in &self.rows("SELECT id, title, owner, spec, writer_level, writer_compartments FROM sepia.views ORDER BY id", &[])? {
            let (id, title, owner, spec): (i64, String, String, Value) = (r.get(0), r.get(1), r.get(2), r.get(3));
            // A list's title is its writer's words, shown as a board's title is.
            let (level, compartments) = dashboards::stamp(&mut self.client, &levels, &owner, r.get(4), r.get(5));
            let title = dashboards::board_title(reader, &owner, level, &compartments, title);
            let uses = uses_of_query(&spec, None);
            let by = uses_what_changes(&uses);
            if by.is_empty() {
                continue;
            }
            if self.question_withheld(reader, &spec) || self.names_hidden_record(call, &spec)? || !readable(self, &uses) {
                call.withheld.push(format!("list/{id}"));
                continue;
            }
            let why = broken(&uses);
            if !why.is_empty() {
                breaks.push(json!({ "kind": "list", "id": id, "key": format!("list:{id}"), "name": title, "why": why }));
            }
            lists.push(json!({ "id": id, "title": title, "owner": owner, "reads": named(&by), "breaks": !why.is_empty() }));
        }

        // Agents: what their trigger looks at, and the actions they've room to take alone.
        let mut agents: Vec<Value> = Vec::new();
        let agent_rows = self.rows(
            "SELECT a.id, a.handles, a.trigger,
                    COALESCE((SELECT array_agg(r.object_type || '.' || r.action) FROM sepia.agent_room r WHERE r.agent = a.id AND r.ended_at IS NULL), '{}')
             FROM sepia.agents a JOIN sepia.actors x ON x.id = a.id WHERE x.disabled_at IS NULL ORDER BY a.id",
            &[],
        )?;
        for r in &agent_rows {
            let (id, handles, trigger, room): (String, Vec<String>, Option<Value>, Vec<String>) = (r.get(0), r.get(1), r.get(2), r.get(3));
            let trigger = trigger.and_then(|v| crate::agents::Trigger::parse(&v).ok()).unwrap_or(crate::agents::Trigger::Flags(handles));
            // Each way the agent uses the model, in words, with what it names.
            let mut ways: Vec<(String, Vec<Use>, Option<Need>)> = Vec::new();
            match &trigger {
                crate::agents::Trigger::Flags(rules) => {
                    for (ty, rule) in rules.iter().filter_map(|h| h.split_once('.')) {
                        let need = draft.ontology.object_types.get(ty).filter(|t| t.rules.contains_key(rule)).map(|_| dk.member_need(ty, rule));
                        ways.push((format!("handles the signal {}", on_type(ty, rule).to_lowercase()), vec![Use::Type(ty.to_string()), Use::Rule(ty.to_string(), rule.to_string())], need));
                    }
                }
                crate::agents::Trigger::Every { ty, filter, .. } | crate::agents::Trigger::Changed { ty, filter } => {
                    let when = match &trigger {
                        crate::agents::Trigger::Every { minutes, .. } => format!("every {minutes} minutes"),
                        _ => "when they change".to_string(),
                    };
                    let mut uses = vec![Use::Type(ty.clone())];
                    if let Some(f) = filter {
                        uses.push(Use::Expr(ty.clone(), f.clone()));
                    }
                    let need = draft.ontology.object_types.contains_key(ty).then(|| dk.read_need(ty));
                    ways.push((format!("looks at {} {when}", plural_words(ty).to_lowercase()), uses, need));
                }
                _ => {}
            }
            for (ty, action) in room.iter().filter_map(|r| r.split_once('.')) {
                ways.push((format!("may {} on its own", on_type(ty, action).to_lowercase()), vec![Use::Type(ty.to_string()), Use::Action(ty.to_string(), action.to_string())], None));
            }
            let touching: Vec<&(String, Vec<Use>, Option<Need>)> = ways.iter().filter(|(_, uses, _)| !uses_what_changes(uses).is_empty()).collect();
            if touching.is_empty() {
                continue;
            }
            let Ok(agent) = actors::current(&mut self.client, &self.compiled.ontology, &id) else { continue };
            if !crate::agents::may_see(reader, &agent) || !touching.iter().all(|(_, uses, _)| readable(self, uses)) {
                call.withheld.push(format!("agent:{id}"));
                continue;
            }
            let mut why: Vec<String> = Vec::new();
            for (said, uses, need) in &touching {
                why.extend(broken(uses).into_iter().map(|w| format!("it {said}, but {w}")));
                if let Some(need) = need.as_ref().filter(|n| !agent.clearance.covers(n)) {
                    why.push(format!("it {said}, which would need {}, more than it's cleared for", need_words(&levels, need)));
                }
            }
            if !why.is_empty() {
                breaks.push(json!({ "kind": "agent", "id": id, "key": format!("agent:{id}"), "name": id, "why": why }));
            }
            let reads: Vec<Key> = touching.iter().flat_map(|(_, uses, _)| uses_what_changes(uses)).collect();
            agents.push(json!({ "id": id, "how": touching.iter().map(|(said, _, _)| said.clone()).collect::<Vec<_>>(), "reads": named(&reads), "breaks": !why.is_empty() }));
        }

        // Who would see more or less: people counted by the clearance they hold now.
        let mut people: Vec<(String, Need)> = Vec::new();
        for r in self.rows("SELECT id, level, compartments FROM sepia.actors WHERE kind = 'person' AND disabled_at IS NULL ORDER BY id", &[])? {
            let level: String = r.get(1);
            if let Some(at) = levels.iter().position(|l| *l == level) {
                people.push((r.get(0), Need { level: at, compartments: r.get::<_, Vec<String>>(2).into_iter().collect() }));
            }
        }
        let sees = |held: &Need, need: &Option<Need>| need.as_ref().is_some_and(|n| held.covers(n));
        let mut more_people: BTreeSet<&str> = BTreeSet::new();
        let mut less_people: BTreeSet<&str> = BTreeSet::new();
        let mut sight_out = Vec::new();
        for sight in &sights {
            let more: Vec<&str> = people.iter().filter(|(_, held)| sees(held, &sight.now) && !sees(held, &sight.was)).map(|(id, _)| id.as_str()).collect();
            let less: Vec<&str> = people.iter().filter(|(_, held)| sees(held, &sight.was) && !sees(held, &sight.now)).map(|(id, _)| id.as_str()).collect();
            if more.is_empty() && less.is_empty() && sight.was.is_some() && sight.now.is_some() {
                continue;
            }
            more_people.extend(more.iter().copied());
            less_people.extend(less.iter().copied());
            sight_out.push(json!({
                "name": sight.name,
                "was": sight.was.as_ref().map(|n| need_words(&levels, n)),
                "now": sight.now.as_ref().map(|n| need_words(&levels, n)),
                "more": more.len(),
                "less": less.len(),
            }));
        }

        Ok(json!({
            "measures": measures,
            "rules": rules,
            "actions": actions,
            "boards": boards,
            "lists": lists,
            "agents": agents,
            "breaks": breaks,
            "sees": sight_out,
            "more": more_people.len(),
            "less": less_people.len(),
        }))
    }
}
