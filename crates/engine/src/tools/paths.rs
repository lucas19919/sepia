//! Paths on the canvas: from one record, every record within so many steps that matches what was
//! asked, each with the chain of links that reaches it. What matches is anything a model gives, never a business:
//! records of a type, records where a yes-or-no value of the model is true, such as `is_listed`, or records with an
//! open signal. `path_targets` offers what the reader's model has, with a default worked out from the model alone.
//!
//! - **Steps** are links between records, as for the shortest path, with one exception: a record that only joins two
//!   others, such as a stake between two companies, is passed through as part of one step. Its type has exactly two
//!   links, both to one record and required, and no type links to it. So a company three owners up is three steps
//!   away, not six, and the stakes are still drawn on the chain.
//! - **A chain doesn't pass through another record of the type it starts from**: a shipment's other shipments are its
//!   siblings, not what connects it. Such a record can still be found, if it matches, but nothing is reached through it.
//! - **A dead end isn't visited** unless it could be what's asked for: a record whose type's one link is its own, to
//!   one record, and no type links to it, such as a vessel's positions or port calls, can't be passed through, so it
//!   would only use up the search. A type that's only linked to, such as a segment many customers share, or whose one
//!   link is to many records, such as a fleet, can be passed through, from one of its records' neighbours to another.
//! - **Through the guard.** A chain only goes through records the reader may read, and links they may read. A record
//!   or link above them is never walked, counted or hinted at, so the reply is the same as if it weren't there: the
//!   search never touches a hidden record's links, and every count counts only records the reader may read.
//! - **Bounded.** It visits at most `MOST_VISITED` records, and says so if it stopped there, with the step it reached.
//!   It returns the nearest chains first, at most `MOST_CHAINS` of them and `MOST_RECORDS` records in all, and says
//!   how many more it found.

use super::*;
use std::collections::{HashMap, HashSet};

/// The most steps a search may take, and how many it takes unless asked.
const MOST_STEPS: u64 = 10;
const STEPS: u64 = 4;
/// The most records a search visits before it stops and says so.
const MOST_VISITED: usize = 5000;
/// The most chains a reply holds, and the most records on them in all, so they fit on a canvas.
const MOST_CHAINS: usize = 25;
const MOST_RECORDS: usize = 120;

type Node = (String, String);

/// What a record found has to be.
enum Target {
    /// A record of this type.
    Type(String),
    /// A record where this condition holds, by type.
    Condition(HashMap<String, String>),
    /// A record with an open signal the reader may see: of one rule, or of any. By type, the rules they may see and
    /// what hides a rule's signal from them.
    Signal { rule: Option<String>, by_type: HashMap<String, (Vec<String>, String)> },
}

impl Target {
    /// Whether a record of this type could be what's asked for.
    fn could_be(&self, ty: &str) -> bool {
        match self {
            Target::Type(t) => t == ty,
            Target::Condition(by_type) => by_type.contains_key(ty),
            Target::Signal { by_type, .. } => by_type.contains_key(ty),
        }
    }
}

fn object_of(n: &Node) -> String {
    format!("{}/{}", n.0, n.1)
}

impl<'a> Engine<'a> {
    /// Whether a type's records are dead ends: the type's one link is its own and to one record, and no type links to
    /// it, so each record touches exactly one other, and a chain can reach one but never pass through it.
    pub(crate) fn dead_end(&self, ty: &str) -> bool {
        let Some(t) = self.object_type(ty) else { return false };
        let linked_to = self.compiled.ontology.object_types.values().any(|other| other.links.values().any(|l| l.to == ty));
        t.links.len() == 1 && t.links.values().all(|l| l.cardinality == "one") && !linked_to
    }

    /// Whether a type's records only join two others: exactly two links, both to one record and required, and no type
    /// links to it. A chain passes through one as part of a single step.
    pub(crate) fn only_joins(&self, ty: &str) -> bool {
        let Some(t) = self.object_type(ty) else { return false };
        t.links.len() == 2
            && t.links.values().all(|l| l.cardinality == "one" && l.required)
            && !self.compiled.ontology.object_types.values().any(|other| other.links.values().any(|l| l.to == ty))
    }

    /// The yes-or-no values of a type the reader may read: its boolean properties, and its functions of one record
    /// that give true or false.
    fn yes_or_no(&self, call: &Call<'_>, ty: &str) -> Vec<String> {
        let Some(t) = self.object_type(ty) else { return Vec::new() };
        let mut out: Vec<String> = t.properties.iter().filter(|(_, p)| p.ty == "boolean").map(|(n, _)| n.clone()).collect();
        out.extend(t.functions.iter().filter(|(_, f)| f.returns == "boolean" && f.over != "set").map(|(n, _)| n.clone()));
        out.retain(|n| call.actor.clearance.covers(&self.checker.member_need(ty, n)));
        out
    }

    /// What a search can look for, from the reader's model: its yes-or-no values, most shared first, signals, and
    /// types. The default is a value two or more types keep among their key properties, or else any open signal.
    pub(super) fn path_targets(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        let compiled = self.compiled;
        let types: Vec<&String> = compiled.ontology.object_types.keys().filter(|ty| self.can_read_type(call.actor, ty)).collect();
        // Each value by name, with the types that have it and how many keep it among their key properties.
        let mut values: Vec<(String, Vec<String>, usize)> = Vec::new();
        for ty in &types {
            let key = &compiled.ontology.object_types[*ty].key_properties;
            for name in self.yes_or_no(call, ty) {
                let at = match values.iter().position(|(n, _, _)| *n == name) {
                    Some(at) => at,
                    None => {
                        values.push((name.clone(), Vec::new(), 0));
                        values.len() - 1
                    }
                };
                values[at].1.push((*ty).clone());
                values[at].2 += usize::from(key.contains(&name));
            }
        }
        values.sort_by(|a, b| (b.2, b.1.len()).cmp(&(a.2, a.1.len())).then_with(|| a.0.cmp(&b.0)));
        let mut signals = Vec::new();
        for ty in &types {
            for (rule, r) in &compiled.ontology.object_types[*ty].rules {
                if r.kind == "flag" && call.actor.clearance.covers(&self.checker.member_need(ty, rule)) {
                    signals.push(json!({ "kind": "signal", "to": { "signal": rule, "type": ty }, "rule": rule, "type": ty, "severity": r.severity }));
                }
            }
        }
        let conditions: Vec<Value> = values
            .iter()
            .map(|(name, of, key)| json!({ "kind": "condition", "to": { "condition": name }, "condition": name, "types": of, "key_in": key }))
            .collect();
        let default = values
            .iter()
            .find(|(_, _, key)| *key >= 2)
            .map(|(name, _, _)| json!({ "condition": name }))
            .or_else(|| (!signals.is_empty()).then(|| json!({ "signal": true })));
        Ok(json!({
            "conditions": conditions,
            "signals": signals,
            "types": types.iter().map(|ty| json!({ "kind": "type", "to": { "type": ty }, "type": ty })).collect::<Vec<_>>(),
            "default": default,
            "most_steps": MOST_STEPS,
            "steps": STEPS,
        }))
    }

    /// What the reader asked a search to find, checked: a type they may read, a condition they may use, or a signal
    /// they may see. `type` beside a condition or a signal keeps to that type.
    fn path_target(&mut self, call: &mut Call<'_>, to: &Value) -> Result<(Target, Value), Refusal> {
        let only = optional_string(to, "type");
        if let Some(ty) = only {
            self.readable_type(call, ty)?;
        }
        let compiled = self.compiled;
        let types: Vec<String> = match only {
            Some(ty) => vec![ty.to_string()],
            None => compiled.ontology.object_types.keys().filter(|ty| self.can_read_type(call.actor, ty)).cloned().collect(),
        };
        if let Some(condition) = optional_string(to, "condition") {
            let mut by_type = HashMap::new();
            if let Some(ty) = only {
                by_type.insert(ty.to_string(), self.filter_sql(call, ty, condition)?);
            } else {
                // A condition with no type is the name of a yes-or-no value, true on any type that has it.
                for ty in &types {
                    if self.yes_or_no(call, ty).iter().any(|n| n == condition) {
                        by_type.insert(ty.clone(), self.filter_sql(call, ty, condition)?);
                    }
                }
                if by_type.is_empty() {
                    return Err(Refusal::new(
                        "unknown_condition",
                        format!("No type you can read has a yes-or-no value called `{condition}`."),
                        "Use one `path_targets` offers, or give `type` with a condition on that type.",
                    ));
                }
            }
            let mut asked = json!({ "condition": condition });
            if let Some(ty) = only {
                asked["type"] = json!(ty);
            }
            return Ok((Target::Condition(by_type), asked));
        }
        if let Some(signal) = to.get("signal").filter(|s| !s.is_null() && **s != json!(false)) {
            let rule = signal.as_str().map(str::to_string);
            let mut by_type = HashMap::new();
            for ty in &types {
                let (readable, hidden) = self.rule_reach(call, ty)?;
                if rule.as_ref().is_some_and(|r| !readable.contains(r) || !compiled.ontology.object_types[ty].rules.contains_key(r)) {
                    continue;
                }
                by_type.insert(ty.clone(), (readable, hidden));
            }
            if let Some(r) = &rule
                && by_type.is_empty()
            {
                return Err(Refusal::new("unknown_rule", format!("There's no rule `{r}` that you can read."), "Use one `path_targets` offers."));
            }
            let mut asked = json!({ "signal": rule.as_deref().map(Value::from).unwrap_or(json!(true)) });
            if let Some(ty) = only {
                asked["type"] = json!(ty);
            }
            return Ok((Target::Signal { rule, by_type }, asked));
        }
        match only {
            Some(ty) => Ok((Target::Type(ty.to_string()), json!({ "type": ty }))),
            None => Err(Refusal::new("missing_argument", "Say what to look for in `to`: a `type`, a `condition` or a `signal`.", "Use one `path_targets` offers.")),
        }
    }

    /// Which of these records, all of one type and all readable, match what was asked.
    fn matching(&mut self, call: &Call<'_>, target: &Target, ty: &str, ids: &[String]) -> Result<HashSet<String>, Refusal> {
        let level = call.actor.clearance.level as i32;
        let ids: Vec<String> = ids.to_vec();
        Ok(match target {
            Target::Type(t) if t == ty => ids.into_iter().collect(),
            Target::Type(_) => HashSet::new(),
            Target::Condition(by_type) => match by_type.get(ty) {
                None => HashSet::new(),
                Some(condition) => self
                    .rows(&format!("SELECT r._id FROM {} r WHERE r._id = ANY($1) AND r._level <= $2 AND {condition}", table(ty)), &[&ids, &level])?
                    .iter()
                    .map(|r| r.get(0))
                    .collect(),
            },
            Target::Signal { rule, by_type } => match by_type.get(ty) {
                None => HashSet::new(),
                Some((readable, hidden)) => {
                    let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
                    // Signals as `flags` lists them, so a match never says more than the list of signals would.
                    let sql = format!(
                        "SELECT DISTINCT r._id FROM sepia.flags f
                         LEFT JOIN sepia.merges m ON m.object_type = f.object_type AND m.from_id = f.object_id
                         JOIN {target} r ON r._id = COALESCE(m.into_id, f.object_id)
                         WHERE f.closed_at IS NULL AND f.object_type = $1 AND r._id = ANY($2) AND r._level <= $3 AND f.level <= $3
                           AND f.compartments <@ $4 AND (f.kind <> 'rule' OR f.rule = ANY($5)) AND ($6::text IS NULL OR f.rule = $6){hidden}",
                        target = table(ty),
                    );
                    self.rows(&sql, &[&ty, &ids, &level, &held, readable, rule])?.iter().map(|r| r.get(0)).collect()
                }
            },
        })
    }

    /// Which of these records the reader may read, remembering the answer for each.
    fn readable_nodes(&mut self, call: &Call<'_>, nodes: &[&Node], known: &mut HashMap<Node, bool>) -> Result<(), Refusal> {
        let level = call.actor.clearance.level as i32;
        let mut by_type: HashMap<String, Vec<String>> = HashMap::new();
        let mut asked: HashSet<&Node> = HashSet::new();
        for n in nodes {
            if !known.contains_key(*n) && asked.insert(*n) {
                by_type.entry(n.0.clone()).or_default().push(n.1.clone());
            }
        }
        for (ty, ids) in by_type {
            let mut readable = HashSet::new();
            if ty != "Document" && self.can_read_type(call.actor, &ty) {
                for row in self.rows(&format!("SELECT _id FROM {} WHERE _id = ANY($1) AND _level <= $2", table(&ty)), &[&ids, &level])? {
                    readable.insert(row.get::<_, String>(0));
                }
            }
            for id in ids {
                let yes = readable.contains(&id);
                known.insert((ty.clone(), id), yes);
            }
        }
        Ok(())
    }

    /// Every record within `steps` of one that matches `to`, each with the chain that reaches it, nearest first.
    pub(super) fn paths(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "from")?)?;
        let start: Node = (ty.to_string(), id);
        let steps = args.get("steps").and_then(Value::as_u64).unwrap_or(STEPS).clamp(1, MOST_STEPS);
        let to = args.get("to").filter(|t| t.is_object()).ok_or_else(|| Refusal::new("missing_argument", "Say what to look for, with `to`.", "Give `to` with a `type`, a `condition` or a `signal`, as `path_targets` offers."))?;
        let (target, asked) = self.path_target(call, to)?;
        let compiled = self.compiled;
        let joins: HashSet<&String> = compiled.ontology.object_types.keys().filter(|t| self.only_joins(t)).collect();
        let dead_ends: HashSet<&String> = compiled.ontology.object_types.keys().filter(|t| self.dead_end(t) && !target.could_be(t)).collect();

        // Each record reached: how many steps away, and the record and link it was reached from, and whether that link
        // runs from that record to this one.
        let mut best: HashMap<Node, (u64, Option<(Node, String, bool)>)> = HashMap::from([(start.clone(), (0, None))]);
        let mut known: HashMap<Node, bool> = HashMap::from([(start.clone(), true)]);
        let mut found: Vec<(u64, Node)> = Vec::new();
        let mut visited = 1usize;
        let mut stopped: Option<u64> = None;
        let mut level: Vec<Node> = vec![start.clone()];
        let mut at = 0u64;
        'search: loop {
            // The records `at` steps away: those reached by a step, and those reached through a joining record.
            let mut settled: Vec<Node> = Vec::new();
            let mut todo = std::mem::take(&mut level);
            let mut next: Vec<Node> = Vec::new();
            while !todo.is_empty() {
                settled.extend(todo.iter().cloned());
                // A record of the start's type, other than the start, is found but not walked through.
                let walked: Vec<&Node> = todo.iter().filter(|n| **n == start || n.0 != start.0).collect();
                let joining: HashSet<&Node> = walked.iter().copied().filter(|n| **n != start && joins.contains(&n.0)).collect();
                if walked.is_empty() || (at == steps && joining.is_empty()) {
                    break;
                }
                let from: Vec<&Node> = walked.iter().copied().filter(|n| at < steps || joining.contains(n)).collect();
                let (types, ids): (Vec<String>, Vec<String>) = from.iter().map(|n| (n.0.clone(), n.1.clone())).unzip();
                let rows = self.rows(
                    "SELECT from_type, link, from_id, to_type, to_id FROM sepia.links
                     WHERE (from_type, from_id) IN (SELECT * FROM unnest($1::text[], $2::text[]))
                        OR (to_type, to_id) IN (SELECT * FROM unnest($1::text[], $2::text[]))
                     ORDER BY from_type, link, from_id, to_type, to_id",
                    &[&types, &ids],
                )?;
                let here: HashSet<&Node> = from.iter().copied().collect();
                // Each link touching these records that the reader may read, from the record it touches to the other.
                let mut reached: Vec<(Node, Node, String, bool)> = Vec::new();
                for row in &rows {
                    let (a, link, b): (Node, String, Node) = ((row.get(0), row.get(2)), row.get(1), (row.get(3), row.get(4)));
                    // Only a link the model still declares, between types it has, that the reader may read.
                    let declared = self.object_type(&a.0).is_some_and(|t| t.links.contains_key(&link)) && self.object_type(&b.0).is_some();
                    if !declared || !call.actor.clearance.covers(&self.checker.member_need(&a.0, &link)) {
                        continue;
                    }
                    if here.contains(&a) && !dead_ends.contains(&b.0) {
                        reached.push((b.clone(), a.clone(), link.clone(), true));
                    }
                    if here.contains(&b) && !dead_ends.contains(&a.0) {
                        reached.push((a, b, link, false));
                    }
                }
                let unknown: Vec<&Node> = reached.iter().map(|(n, ..)| n).filter(|n| !known.contains_key(*n)).collect();
                self.readable_nodes(call, &unknown, &mut known)?;
                let mut more: Vec<Node> = Vec::new();
                for (node, before, link, forward) in reached {
                    if !known.get(&node).copied().unwrap_or(false) {
                        continue;
                    }
                    let cost = if joining.contains(&before) { at } else { at + 1 };
                    if cost > steps {
                        continue;
                    }
                    match best.get(&node) {
                        Some((had, _)) if *had <= cost => continue,
                        Some(_) => next.retain(|n| *n != node),
                        None => visited += 1,
                    }
                    best.insert(node.clone(), (cost, Some((before, link, forward))));
                    if cost == at { more.push(node) } else { next.push(node) }
                    if visited >= MOST_VISITED {
                        stopped = Some(cost);
                        settled.append(&mut more);
                        break;
                    }
                }
                if stopped.is_some() {
                    break;
                }
                todo = more;
            }
            // What matches among the records settled at this step, the start aside.
            let mut by_type: HashMap<String, Vec<String>> = HashMap::new();
            for n in settled.iter().filter(|n| **n != start) {
                by_type.entry(n.0.clone()).or_default().push(n.1.clone());
            }
            let mut types: Vec<&String> = by_type.keys().collect();
            types.sort();
            for ty in types {
                let mut matched: Vec<String> = self.matching(call, &target, ty, &by_type[ty])?.into_iter().collect();
                matched.sort();
                found.extend(matched.into_iter().map(|id| (at, (ty.clone(), id))));
            }
            if stopped.is_some() || next.is_empty() || at >= steps {
                break 'search;
            }
            level = next;
            at += 1;
        }

        // The nearest chains, while they fit on a canvas.
        let mut titles: HashMap<String, Value> = HashMap::new();
        let mut on: HashSet<String> = HashSet::from([object_of(&start)]);
        let mut chains = Vec::new();
        for (cost, node) in &found {
            if chains.len() >= MOST_CHAINS {
                break;
            }
            let mut chain = vec![node.clone()];
            let mut links = Vec::new();
            while let Some((_, Some((before, link, forward)))) = best.get(chain.last().expect("never empty")) {
                let here = chain.last().expect("never empty").clone();
                let (from, to) = if *forward { (before.clone(), here) } else { (here, before.clone()) };
                links.push(json!({ "from": object_of(&from), "link": link, "to": object_of(&to) }));
                chain.push(before.clone());
            }
            chain.reverse();
            links.reverse();
            let objects: Vec<String> = chain.iter().map(object_of).collect();
            let fresh = objects.iter().filter(|o| !on.contains(*o)).count();
            if on.len() + fresh > MOST_RECORDS {
                break;
            }
            on.extend(objects.iter().cloned());
            self.titles_for(call, &objects, &mut titles)?;
            let records: Vec<Value> = objects.iter().map(|o| Self::record_shown(o, &titles)).collect();
            chains.push(json!({ "to": Self::record_shown(&object_of(node), &titles), "steps": cost, "records": records, "links": links }));
        }
        let mut out = json!({ "from": object_of(&start), "to": asked, "steps": steps, "found": found.len(), "chains": chains });
        if found.len() > out["chains"].as_array().map_or(0, Vec::len) {
            out["more"] = json!(found.len() - out["chains"].as_array().map_or(0, Vec::len));
        }
        if let Some(at) = stopped {
            out["stopped"] = json!({ "visited": visited, "at_step": at, "why": format!("It stopped after {MOST_VISITED} records, {at} steps out. Fewer steps, or a narrower `to`, look at less.") });
        }
        Ok(out)
    }

    fn titles_for(&mut self, call: &mut Call<'_>, objects: &[String], titles: &mut HashMap<String, Value>) -> Result<(), Refusal> {
        for object in objects {
            if titles.contains_key(object) {
                continue;
            }
            let (ty, id) = object.split_once('/').unwrap_or_default();
            let title = self.title_of(call, ty, id)?;
            call.records.push(object.clone());
            titles.insert(object.clone(), title);
        }
        Ok(())
    }

    fn record_shown(object: &str, titles: &HashMap<String, Value>) -> Value {
        let ty = object.split_once('/').map(|(t, _)| t).unwrap_or("");
        json!({ "object": object, "type": ty, "title": titles.get(object).cloned().unwrap_or(Value::Null) })
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("paths", |e, c, a| e.paths(c, a)),
    Tool::unlisted("path_targets", |e, c, a| e.path_targets(c, a)),
];
