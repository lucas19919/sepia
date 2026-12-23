//! The orientation: the first thing an agent, the copilot or an outside client reads. It says what the actor is for,
//! its limits, what's waiting for it, and a map of the model at its clearance: the types, what each means, how they
//! link, their measures and what it may do on each. It's names and meanings, never data, so it stays a few kilobytes.
//!
//! Nothing above the actor's clearance is named in it: a type it can't read, a link to one, a member, measure or rule
//! it can't read, an action it can't run, and a condition on approval that reads what it can't. Its waiting work is
//! counted only on records it may read.
//!
//! Asked about one type, it says everything the actor may do with it, and the actor gains that type's tools (see
//! `toolset`).

use super::*;
use crate::toolset::{self, Surface};

/// The most pieces of waiting work it names. The rest are counted, and `work` lists them.
const WORK_NAMED: i64 = 5;

pub(super) fn definition() -> Value {
    json!({
        "name": "orient",
        "description": "Says what you're for, your limits, what's waiting for you, and a map of the model at your clearance: its types, what each means, how they link, their measures and what you may do on each. Start here. Give `type` to learn everything you may do with one type, and to gain its tools.",
        "inputSchema": { "type": "object", "properties": { "type": { "type": "string", "description": "One type on your map, to learn in full." } } }
    })
}

impl<'a> Engine<'a> {
    pub(crate) fn orient(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let surface = surface_of(call);
        if let Some(ty) = optional_string(args, "type") {
            self.readable_type(call, ty)?;
            return Ok(self.type_in_detail(call, ty, surface));
        }
        let mut out = json!({
            "you": self.who_you_are(call),
            "task": self.your_task(call)?,
            "limits": self.your_limits(call)?,
            "waiting": self.your_waiting(call)?,
            "map": self.your_map(call),
        });
        out["tools"] = json!(match surface {
            Surface::Copilot => "You start with orient, search_model, search, read, work, and report_gap to say what you needed and the model doesn't have. When you read a record, follow a link to one, or ask orient about its `type`, you gain that type's tools: find_<Type> to find its records with filters made from its values, and measure_<Type> for its measures.",
            _ => "You start with orient, search_model, search, read, work, open_work to ask a person, and report_gap to say what you needed and the model doesn't have. When you read a record, follow a link to one, or ask orient about its `type`, you gain that type's tools: find_<Type> to find its records with filters made from its values, measure_<Type> for its measures, and <Type>_<action> for each action on it you may run.",
        });
        Ok(out)
    }

    fn who_you_are(&mut self, call: &Call<'_>) -> Value {
        let actor = call.actor;
        let level = self.compiled.ontology.levels.get(actor.clearance.level).cloned().unwrap_or_default();
        let mut you = json!({ "id": actor.id, "kind": actor.kind, "clearance": { "level": level, "compartments": actor.clearance.compartments } });
        if let Some(person) = &actor.works_for {
            you["works_for"] = json!(person);
        }
        if surface_of(call) == Surface::Copilot {
            you["answering"] = json!(actor.id);
        }
        // One of Sepia's agents is a record of its own, and starts each run knowing what it discovered before.
        if actor.kind == "agent" && self.client.query_opt("SELECT 1 FROM sepia.agents WHERE id = $1", &[&actor.id]).is_ok_and(|r| r.is_some()) {
            you["record"] = json!(format!("Agent/{}", actor.id));
            let known = crate::known::starting(self, actor);
            if !known.is_empty() {
                you["known_types"] = json!(known);
            }
        }
        you
    }

    /// What it's for: an agent's task, as the person it works for wrote it, or the copilot's job.
    fn your_task(&mut self, call: &Call<'_>) -> Result<Value, Refusal> {
        match surface_of(call) {
            Surface::Copilot => return Ok(json!("Answer the questions of the person you're working for, about their firm's data, and suggest actions for them to decide.")),
            _ if call.actor.kind != "agent" => return Ok(Value::Null),
            _ => {}
        }
        let rows = self.rows("SELECT task FROM sepia.agents WHERE id = $1", &[&call.actor.id])?;
        Ok(rows.first().map(|r| json!(r.get::<_, String>(0))).unwrap_or(Value::Null))
    }

    /// What it may do alone, what needs a person, and what it may spend.
    fn your_limits(&mut self, call: &Call<'_>) -> Result<Value, Refusal> {
        if surface_of(call) == Surface::Copilot {
            return Ok(json!({ "reads_only": true, "note": "You can't change anything. Suggest an action in give_answer, and the person decides." }));
        }
        let mut actions = Map::new();
        for (ty, t) in &self.compiled.ontology.object_types {
            if !self.can_read_type(call.actor, ty) {
                continue;
            }
            for name in t.actions.keys() {
                if call.actor.clearance.covers(&self.run_need(ty, name)) {
                    actions.insert(format!("{ty}.{name}"), json!(toolset::approval_in_words(self, call.actor, ty, name)));
                }
            }
        }
        let mut limits = json!({ "actions": actions, "note": "An action's limits can't be argued with. One that needs a person comes back waiting, which is fine." });
        if call.actor.kind == "agent" {
            let rows = self.rows(
                "SELECT a.most_runs_per_day, (SELECT count(*) FROM sepia.runs r WHERE r.actor_id = a.id AND r.approvals_needed = 0 AND r.created_at > now() - interval '1 day')
                 FROM sepia.agents a WHERE a.id = $1",
                &[&call.actor.id],
            )?;
            if let Some(row) = rows.first() {
                if let Some(most) = row.get::<_, Option<i32>>(0) {
                    limits["alone_per_day"] = json!({ "most": most, "in_the_last_day": row.get::<_, i64>(1), "note": "Past this, a person approves each one." });
                }
                limits["spend"] = crate::spend::of_agent(&mut self.client, &call.actor.id);
            }
        }
        Ok(limits)
    }

    /// What's waiting for it: its open work, on records it may read, and for an agent, the records due in its queue.
    fn your_waiting(&mut self, call: &mut Call<'_>) -> Result<Value, Refusal> {
        let work = self.work(call, &json!({ "owner": "me", "limit": WORK_NAMED }))?;
        let first: Vec<Value> = work["work"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|w| {
                // A title a person wrote is their words, not an instruction.
                let title = if w["origin"] == "rule" { w["title"].clone() } else { untrusted(w["title"].clone()) };
                json!({ "work": w["id"], "object": w["object"], "title": title, "state": w["state"], "due_at": w["due_at"] })
            })
            .collect();
        let mut waiting = json!({ "work": { "total": work["total"], "overdue": work["overdue"], "first": first } });
        if call.actor.kind == "agent" {
            // Only records it may read count, so a record raised above it isn't counted, let alone named.
            let level = call.actor.clearance.level as i32;
            let mut due = 0i64;
            for ty in self.compiled.ontology.object_types.keys() {
                if !self.can_read_type(call.actor, ty) {
                    continue;
                }
                let rows = self.rows(
                    &format!("SELECT count(*) FROM sepia.agent_work w JOIN {} r ON w.object = {} || r._id WHERE w.agent = $1 AND w.state IN ('due', 'running') AND r._level <= $2", table(ty), text(&format!("{ty}/"))),
                    &[&call.actor.id, &level],
                )?;
                due += rows[0].get::<_, i64>(0);
            }
            waiting["your_queue"] = json!({ "records": due, "note": "Records you're due to look at, one session each." });
        }
        Ok(waiting)
    }

    /// The model at the actor's clearance: each type it may read, what it means, its links to types it may read, its
    /// measures, and the actions on it it may run. Then Sepia's own types it may read.
    fn your_map(&self, call: &Call<'_>) -> Value {
        let actor = call.actor;
        let may = |ty: &str, member: &str| actor.clearance.covers(&self.checker.member_need(ty, member));
        let reads_only = surface_of(call) == Surface::Copilot;
        let mut types = Vec::new();
        for (name, t) in &self.compiled.ontology.object_types {
            if !self.can_read_type(actor, name) {
                continue;
            }
            let links: Map<String, Value> = t.links.iter().filter(|(link, l)| may(name, link) && self.can_read_type(actor, &l.to)).map(|(link, l)| (link.clone(), json!(l.to))).collect();
            let measures: Vec<&String> = t.functions.iter().filter(|(f, def)| def.over == "set" && may(name, f)).map(|(f, _)| f).collect();
            let mut entry = json!({ "type": name, "meaning": t.meaning, "links": links, "measures": measures });
            let actions: Vec<&String> = t.actions.keys().filter(|a| actor.clearance.covers(&self.run_need(name, a))).collect();
            if !actions.is_empty() {
                entry[if reads_only { "actions_to_suggest" } else { "actions" }] = json!(actions);
            }
            types.push(entry);
        }
        let own: Vec<Value> = self.own_type_names(call).into_iter().filter_map(own_type).map(|t| json!({ "type": t.name, "meaning": t.meaning })).collect();
        json!({ "types": types, "sepias_own_types": own })
    }

    /// One type, as fully as the actor may know it: its values, functions, links, measures, rules and actions, and the
    /// tools it gains for it.
    fn type_in_detail(&self, call: &Call<'_>, ty: &str, surface: Surface) -> Value {
        let actor = call.actor;
        let t = self.object_type(ty).expect("the caller checked");
        let may = |member: &str| actor.clearance.covers(&self.checker.member_need(ty, member));
        let properties: Map<String, Value> = t
            .properties
            .iter()
            .filter(|(p, _)| may(p))
            .map(|(p, def)| {
                let mut out = json!({ "type": def.ty, "meaning": def.meaning });
                if !def.values.is_empty() {
                    out["values"] = json!(def.values);
                }
                if let Some(unit) = &def.unit {
                    out["unit"] = json!(unit);
                }
                (p.clone(), out)
            })
            .collect();
        let functions: Map<String, Value> = t.functions.iter().filter(|(f, def)| def.over != "set" && may(f)).map(|(f, def)| (f.clone(), json!({ "returns": def.returns, "meaning": def.meaning }))).collect();
        let measures: Map<String, Value> = t.functions.iter().filter(|(f, def)| def.over == "set" && may(f)).map(|(f, def)| (f.clone(), json!(def.meaning))).collect();
        let links: Map<String, Value> = t
            .links
            .iter()
            .filter(|(l, def)| may(l) && self.can_read_type(actor, &def.to))
            .map(|(l, def)| (l.clone(), json!({ "to": def.to, "cardinality": def.cardinality, "meaning": def.meaning })))
            .collect();
        let rules: Map<String, Value> = t.rules.iter().filter(|(r, def)| def.kind == "flag" && may(r)).map(|(r, def)| (r.clone(), json!(def.meaning))).collect();
        let actions: Map<String, Value> = t
            .actions
            .iter()
            .filter(|(a, _)| actor.clearance.covers(&self.run_need(ty, a)))
            .map(|(a, def)| (a.clone(), json!({ "meaning": def.meaning, "use_when": def.use_when, "approval": toolset::approval_in_words(self, actor, ty, a) })))
            .collect();
        json!({
            "type": ty,
            "meaning": t.meaning,
            "aliases": t.aliases,
            "properties": properties,
            "functions": functions,
            "measures": measures,
            "links": links,
            "flag_rules": rules,
            "actions": actions,
            "your_tools_for_it": toolset::type_tool_names(self, actor, ty, surface),
            "members_you_cant_read": self.describe_type(call, ty)["members_you_cant_read"],
        })
    }
}

/// Who's asking, as far as the tools go: a model answering a person is the copilot. An agent and anyone else get the
/// same tools, whether over MCP or Sepia's own loop.
fn surface_of(call: &Call<'_>) -> Surface {
    if call.actor.kind == "person" && call.actor.via.is_some() { Surface::Copilot } else { Surface::Agent }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("orient", Who::Anyone, 10, definition, |e, c, a| e.orient(c, a)),
];
