//! The records around one, and how two are connected, for the graph explorer and for agents. Both read `sepia.links`,
//! and both go through the guard like every other read: a record the actor can't read is never a node, is never
//! counted, and is never walked through. A link they can't read, or one into a type they can't read, isn't named:
//! it's counted in `links_withheld`. A one link they can read, into a record they can't, is a stub that says so.

use super::*;
use std::collections::{HashMap, HashSet};

/// How many records each link shows before it's cut, unless asked for another number, and at most.
const PER_LINK: i64 = 25;
const MOST_PER_LINK: i64 = 100;
/// How many links a path may take, and how many records one step of the search may reach.
const MOST_STEPS: u64 = 4;
const WIDEST_STEP: usize = 5000;

type Node = (String, String);

impl<'a> Engine<'a> {
    /// One record, each link out of it with up to `per_link` of the records it leads to and how many there are in
    /// all, and the flags open on each. A one link into a record the actor can't read comes back as `withheld`, never
    /// as empty. A link they can't read at all is only counted, so neither its name nor its type gives anything away.
    pub(super) fn neighbourhood(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let ty = ty.to_string();
        let object = format!("{ty}/{id}");
        let per_link = args.get("per_link").and_then(Value::as_i64).unwrap_or(PER_LINK).clamp(1, MOST_PER_LINK);
        let only: Option<Vec<String>> = args.get("links").and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect());
        let t = self.object_type(&ty).expect("visible checked");
        let title_column = self.column(call, &ty, "r", "title", &t.title, true)?;
        let title = self.select_one(call, &ty, &id, &object, std::slice::from_ref(&title_column))?.remove("title").unwrap_or(Value::Null);
        let flags = self.flags_on(call, &ty, std::slice::from_ref(&id))?.remove(&id).unwrap_or_default();
        call.records.push(object.clone());

        let mut links = Vec::new();
        let mut links_withheld = 0;
        for name in self.checker.member_names(&ty) {
            let (target, one) = match self.checker.member(&ty, &name) {
                Mem::One(target) => (target, true),
                Mem::Many(target) => (target, false),
                _ => continue,
            };
            if target == "Document" || only.as_ref().is_some_and(|o| !o.contains(&name)) {
                continue;
            }
            let withheld_link = json!({ "link": name, "to": target, "cardinality": if one { "one" } else { "many" }, "withheld": true });
            if !call.actor.clearance.covers(&self.checker.member_need(&ty, &name)) || !call.actor.clearance.covers(&self.checker.read_need(&target)) {
                call.withheld.push(format!("{object}.{name}"));
                links_withheld += 1;
                continue;
            }
            // An empty one link and one into a hidden record must not look the same.
            if one {
                let column = self.column(call, &ty, "r", &name, &name, true)?;
                let value = self.select_one(call, &ty, &id, &object, std::slice::from_ref(&column))?;
                if value.get(&name).is_some_and(Value::is_object) {
                    links.push(withheld_link);
                    continue;
                }
            }
            let translator = Translator::new(&self.compiled.ontology, Mode::Guarded(call.actor.clearance.level), None, &self.next);
            let (_, ids) = translator.link_ids(&ty, &name, &text(&id)).map_err(cant_translate)?;
            let target_type = self.object_type(&target).expect("links point at known types");
            let target_title = self.column(call, &target, "r", "title", &target_type.title, true)?;
            let select: String = Self::select_list(std::slice::from_ref(&target_title)).into_iter().map(|c| format!(", {c}")).collect();
            let wheres = format!("r._id IN ({ids}) AND r._level <= {}", call.actor.clearance.level);
            let rows = self.rows(&format!("SELECT r._id{select} FROM {} r WHERE {wheres} ORDER BY r._id LIMIT {}", table(&target), per_link + 1), &[])?;
            let cut = rows.len() as i64 > per_link;
            let mut shown = Vec::new();
            for row in rows.iter().take(per_link as usize) {
                let found: String = row.get(0);
                let found_object = format!("{target}/{found}");
                let mut values = Self::read_columns(call, &found_object, std::slice::from_ref(&target_title), row, 1)?;
                call.records.push(found_object.clone());
                shown.push((found, found_object, values.remove("title").unwrap_or(Value::Null)));
            }
            let total: i64 = if cut { self.rows(&format!("SELECT count(*) FROM {} r WHERE {wheres}", table(&target)), &[])?[0].get(0) } else { shown.len() as i64 };
            let ids: Vec<String> = shown.iter().map(|(found, _, _)| found.clone()).collect();
            let mut flagged = self.flags_on(call, &target, &ids)?;
            let records: Vec<Value> = shown
                .into_iter()
                .map(|(found, found_object, title)| json!({ "object": found_object, "title": title, "flags": flagged.remove(&found).unwrap_or_default() }))
                .collect();
            links.push(json!({ "link": name, "to": target, "cardinality": if one { "one" } else { "many" }, "total": total, "records": records }));
        }
        links.extend(self.documents_around(call, &ty, &id, per_link as usize, only.as_ref())?);
        let mut out = json!({ "object": object, "type": ty, "title": title, "flags": flags, "links": links });
        if links_withheld > 0 {
            out["links_withheld"] = json!(links_withheld);
        }
        Ok(out)
    }

    /// The flag rules open on some records of one type, by record, for the rules the actor may read.
    pub(super) fn flags_on(&mut self, call: &mut Call<'_>, ty: &str, ids: &[String]) -> Result<HashMap<String, Vec<Value>>, Refusal> {
        let mut open: HashMap<String, Vec<Value>> = HashMap::new();
        if ids.is_empty() {
            return Ok(open);
        }
        let t = self.object_type(ty).expect("the caller checked");
        for (rule, r) in &t.rules {
            let Some(when) = r.when.as_deref().filter(|_| r.kind == "flag") else { continue };
            if !call.actor.clearance.covers(&self.checker.member_need(ty, rule)) {
                continue;
            }
            let Ok(condition) = self.filter_sql(call, ty, when) else { continue };
            let level = call.actor.clearance.level as i32;
            let rows = self.rows(&format!("SELECT r._id FROM {} r WHERE r._id = ANY($1) AND r._level <= $2 AND {condition}", table(ty)), &[&ids, &level])?;
            for row in rows {
                open.entry(row.get(0)).or_default().push(json!({ "rule": rule, "severity": r.severity }));
            }
        }
        Ok(open)
    }

    /// The shortest chain of links between two records, through records the actor may read, at most `max_steps`
    /// long. A hidden record is never a step, so a path never shows that one exists.
    pub(super) fn path(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (from_type, from_id) = self.visible(call, string_arg(args, "from")?)?;
        let start: Node = (from_type.to_string(), from_id);
        let (to_type, to_id) = self.visible(call, string_arg(args, "to")?)?;
        let goal: Node = (to_type.to_string(), to_id);
        let steps = args.get("max_steps").and_then(Value::as_u64).unwrap_or(MOST_STEPS).clamp(1, MOST_STEPS);
        let level = call.actor.clearance.level as i32;

        let mut came_from: HashMap<Node, (Node, String, bool)> = HashMap::new();
        let mut seen: HashSet<Node> = HashSet::from([start.clone()]);
        let mut frontier = vec![start.clone()];
        let mut found = start == goal;
        for _ in 0..steps {
            if found || frontier.is_empty() {
                break;
            }
            let at: HashSet<&Node> = frontier.iter().collect();
            let (types, ids): (Vec<String>, Vec<String>) = frontier.iter().cloned().unzip();
            let rows = self.rows(
                "SELECT from_type, link, from_id, to_type, to_id FROM sepia.links
                 WHERE (from_type, from_id) IN (SELECT * FROM unnest($1::text[], $2::text[]))
                    OR (to_type, to_id) IN (SELECT * FROM unnest($1::text[], $2::text[]))",
                &[&types, &ids],
            )?;
            // Each link touching the frontier, from the record it touches to the one at its other end.
            let mut reached: Vec<(Node, Node, String, bool)> = Vec::new();
            for row in &rows {
                let (a, link, b): (Node, String, Node) = ((row.get(0), row.get(2)), row.get(1), (row.get(3), row.get(4)));
                if self.object_type(&a.0).is_none() || self.object_type(&b.0).is_none() || !call.actor.clearance.covers(&self.checker.member_need(&a.0, &link)) {
                    continue;
                }
                if at.contains(&a) {
                    reached.push((b.clone(), a.clone(), link.clone(), true));
                }
                if at.contains(&b) {
                    reached.push((a, b, link, false));
                }
            }
            // Which of those the actor may read, one query per type.
            let mut by_type: HashMap<String, Vec<String>> = HashMap::new();
            for (node, _, _, _) in &reached {
                if !seen.contains(node) {
                    by_type.entry(node.0.clone()).or_default().push(node.1.clone());
                }
            }
            let mut readable: HashSet<Node> = HashSet::new();
            for (ty, ids) in by_type {
                if !call.actor.clearance.covers(&self.checker.read_need(&ty)) {
                    continue;
                }
                for row in self.rows(&format!("SELECT _id FROM {} WHERE _id = ANY($1) AND _level <= $2", table(&ty)), &[&ids, &level])? {
                    readable.insert((ty.clone(), row.get(0)));
                }
            }
            let mut next = Vec::new();
            for (node, before, link, forward) in reached {
                if seen.contains(&node) || !readable.contains(&node) {
                    continue;
                }
                seen.insert(node.clone());
                came_from.insert(node.clone(), (before, link, forward));
                found |= node == goal;
                next.push(node);
                if next.len() >= WIDEST_STEP {
                    break;
                }
            }
            frontier = next;
        }
        let object_of = |n: &Node| format!("{}/{}", n.0, n.1);
        if !found {
            return Ok(json!({ "from": object_of(&start), "to": object_of(&goal), "found": false, "max_steps": steps }));
        }
        let mut chain = vec![goal.clone()];
        let mut edges = Vec::new();
        while let Some((before, link, forward)) = came_from.get(chain.last().expect("never empty")) {
            let (from, to) = if *forward { (before.clone(), chain.last().unwrap().clone()) } else { (chain.last().unwrap().clone(), before.clone()) };
            edges.push(json!({ "from": object_of(&from), "link": link, "to": object_of(&to) }));
            chain.push(before.clone());
        }
        chain.reverse();
        edges.reverse();
        let mut nodes = Vec::new();
        for (ty, id) in &chain {
            let object = format!("{ty}/{id}");
            let t = self.object_type(ty).expect("checked above");
            let column = self.column(call, ty, "r", "title", &t.title, true)?;
            let title = self.select_one(call, ty, id, &object, std::slice::from_ref(&column))?.remove("title").unwrap_or(Value::Null);
            call.records.push(object.clone());
            nodes.push(json!({ "object": object, "type": ty, "title": title }));
        }
        Ok(json!({ "found": true, "nodes": nodes, "edges": edges }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("neighbourhood", Who::Anyone, 90, neighbourhood_definition, |e, c, a| e.neighbourhood(c, a)),
    Tool::listed("path", Who::Anyone, 100, path_definition, |e, c, a| e.path(c, a)),
];

fn neighbourhood_definition() -> Value {
    json!({
        "name": "neighbourhood",
        "description": "One record and what it's linked to: for each link, up to `per_link` of the records it leads to, how many there are in all, and the flags open on each. Use it to see what surrounds a record before following one link with `linked`. A link you can't read isn't named, only counted in `links_withheld`, and a one link into a record you can't read comes back as {\"withheld\": true}.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": record_param(),
                "links": { "type": "array", "items": { "type": "string" }, "description": "Only these links. All of them when left out." },
                "per_link": { "type": "integer", "description": "At most 100. Defaults to 25." }
            },
            "required": ["object"]
        }
    })
}

fn path_definition() -> Value {
    json!({
        "name": "path",
        "description": "The shortest chain of links between two records, through records you may read, as the records and the links between them. Use it to say how two records are connected. It looks at most `max_steps` links away, four at most.",
        "inputSchema": {
            "type": "object",
            "properties": { "from": record_param(), "to": record_param(), "max_steps": { "type": "integer" } },
            "required": ["from", "to"]
        }
    })
}
