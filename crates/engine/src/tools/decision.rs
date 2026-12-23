//! The decision view: everything a person needs to decide one choice, in one read, so nobody goes
//! looking. It's the decision's own dossier, for the person deciding:
//! - what's proposed: what changes on the record, as before and after, what it sends to which system, and with what;
//! - why: who proposed it and their reason, the numbers it cites with where each was read, the parts of records the
//!   agent read and when, and the signals open on the record;
//! - context: what the action itself says matters before doing it, read on the record now;
//! - impact: the money involved, other records it names, whether it can be undone, and who else must approve;
//! - before: what happened to the record before, and how earlier decisions on the same action went;
//! - answers: emailed replies to what it sent, such as a customer saying an invoice was paid, which can settle an
//!   outcome nobody knew.
//!
//! It's read through the guard, as the person asking, with the same checks as everywhere a decision shows. A shared
//! channel may read it too, as its own account at its ceiling, so everyone there sees what a person would at that
//! clearance; it never decides. A decision
//! about a record they can't read looks the same as one that doesn't exist. Every value is read at their clearance,
//! so the before of a property they can't read is withheld. The reason and its evidence need the clearance of whoever
//! wrote them, as anywhere a run shows, and on top of that, a number the agent read from a record the person can't
//! read now is withheld, and so is the reason that holds it. A record the agent read that the person can't read now
//! isn't named or counted.

use super::*;
use crate::acting::{VIEW, calls_out, no_such_run};
use sepia_ontology::model::{Action, Effect, Undo};
use std::collections::BTreeMap;

/// How many earlier decisions on the same action are looked at, for how they turned out.
const SIMILAR_LOOKED_AT: i64 = 100;

/// How many events of the record's history come with it.
const BEFORE_EVENTS: u64 = 8;

/// A value an effect writes, said as far as it can be before it happens.
fn after_of(expression: &str, params: &Map<String, Value>) -> Value {
    let e = expression.trim();
    if let Some(name) = e.strip_prefix("params.") {
        return params.get(name).cloned().unwrap_or(Value::Null);
    }
    if e == "now()" || e == "today()" {
        return json!({ "when_done": true });
    }
    if e.starts_with("result.") {
        return json!({ "from_answer": true });
    }
    if e == "true" || e == "false" || e == "null" || e.parse::<f64>().is_ok() {
        return serde_json::from_str(e).unwrap_or(Value::Null);
    }
    if let Some(text) = e.strip_prefix('"').and_then(|t| t.strip_suffix('"')).or_else(|| e.strip_prefix('\'').and_then(|t| t.strip_suffix('\''))) {
        return json!(text);
    }
    json!({ "worked_out": true })
}

/// Whether an expression is only a name or a path along links, which can be read as it stands now.
fn is_path(expression: &str) -> bool {
    let e = expression.trim();
    !e.is_empty() && e.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') && !e.starts_with("params.") && !e.starts_with("result.")
}

/// What one cited number is about: the value's name, from the part it was read from or else its place in the reply.
fn fact_field(fact: &Value) -> Option<String> {
    if let Some(part) = fact["source"]["part"].as_str()
        && let Some((_, item)) = part.split_once('#')
        && let Some((_, name)) = item.split_once('.')
    {
        return Some(name.to_string());
    }
    if let Some(function) = fact["source"]["args"]["function"].as_str() {
        return Some(function.to_string());
    }
    let path = fact["source"]["path"].as_str()?;
    path.rsplit('/').find(|p| !p.is_empty() && p.parse::<usize>().is_err() && !matches!(*p, "value" | "fields" | "values" | "measures" | "records" | "result")).map(str::to_string)
}

/// How a run's decision ended, in a person's words: approved, declined, withdrawn, or not needed.
fn outcome_of(state: &str, needed: i32) -> &'static str {
    match state {
        "declined" => "declined",
        "withdrawn" => "withdrawn",
        _ if needed == 0 => "not_needed",
        _ => "approved",
    }
}

impl<'a> Engine<'a> {
    /// The decision view of one run, for the person deciding it.
    pub(super) fn decision_view(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        // A model working for a person isn't that person deciding, so it reads the run with `proposal` instead. A shared
        // channel reads it at its ceiling to show everyone there, and never decides.
        let channel = call.actor.kind == crate::channels::CHANNEL;
        if (call.actor.kind != "person" && !channel) || call.actor.via.is_some() {
            return Err(Refusal::new("people_only", "The decision view is a person's: what they need to decide.", "Use `proposal` to check a run, and `read` on its records."));
        }
        let id = match (args.get("id").and_then(Value::as_i64), optional_string(args, "object")) {
            (Some(id), _) => id,
            (None, Some(object)) => object.strip_prefix("Decision/").and_then(|n| n.parse().ok()).ok_or_else(|| Refusal::new("bad_object", format!("`{object}` isn't a decision."), "Give `id`, or `object` as Decision/id."))?,
            _ => return Err(Refusal::new("missing_argument", "`id` is required, as a number.", "Give `id`, the decision's number, or `object` as Decision/id.")),
        };
        let rows = self.rows(&format!("SELECT {VIEW} FROM sepia.runs WHERE id = $1"), &[&id])?;
        let row = rows.first().ok_or_else(no_such_run)?;
        let (ty, on, name): (String, Option<String>, String) = (row.get(1), row.get(2), row.get(3));
        if !self.run_visible(call, &ty, on.as_deref(), &name)? {
            return Err(no_such_run());
        }
        let needed: i32 = row.get(11);
        let proposer: String = row.get(5);
        let asked_by: Option<String> = row.get(6);
        let run = self.view_of(call, row)?;
        let action = self.object_type(&ty).and_then(|t| t.actions.get(&name));
        // The record as it's known now: one merged into another since is read as the one it's part of.
        let current = match &on {
            Some(given) => Some(self.current_id(&ty, given)?),
            None => None,
        };
        let object = current.as_ref().map(|i| format!("{ty}/{i}"));
        let params = run["params"].as_object().cloned().unwrap_or_default();

        let mut out = json!({
            "object": format!("Decision/{id}"),
            "decision": run,
            "action": { "name": name, "meaning": action.map(|a| a.meaning.clone()), "use_when": action.map(|a| a.use_when.clone()) },
            "record": match (&object, &run["title"]) {
                (Some(o), title) => json!({ "object": o, "type": ty, "title": title }),
                (None, _) => json!({ "type": ty, "new": true }),
            },
        });
        if run["proposed_by_kind"] == "agent"
            && let Some(agent) = self.agent_title(call, &proposer)?
        {
            out["agent"] = agent;
        }

        if let Some(action) = action {
            out["proposed"] = self.what_changes(call, &ty, current.as_deref(), action, &params)?;
            if let Some(id) = &current {
                out["context"] = Value::Object(self.action_context(call, &ty, id, action)?);
            }
        }
        out["why"] = self.why(call, &run, object.as_deref())?;
        // The reason and its evidence are shown only as `why` says, which can withhold more than the run's own view.
        if let Some(decision) = out["decision"].as_object_mut() {
            decision.remove("reason");
            decision.remove("evidence");
        }
        out["impact"] = self.impact(call, &ty, current.as_deref(), action, &run, id, needed, &proposer, asked_by.as_deref())?;
        out["before"] = self.before(call, &ty, object.as_deref(), &name, id, &proposer)?;
        out["answers"] = self.answers_to(call, id, &ty, &name)?;
        Ok(out)
    }

    /// The agent that proposed it, as a link to its own dossier, if the reader may read it.
    fn agent_title(&mut self, call: &mut Call<'_>, agent: &str) -> Result<Option<Value>, Refusal> {
        let object = format!("Agent/{agent}");
        let titles = self.titles(call, &json!({ "objects": [object] }))?;
        Ok(titles["titles"].get(&object).map(|title| json!({ "object": object, "title": title })))
    }

    /// What the action changes on the record, as before and after, what it links or makes, and what it sends to
    /// which system, with each value read now at the reader's clearance.
    fn what_changes(&mut self, call: &mut Call<'_>, ty: &str, id: Option<&str>, action: &Action, params: &Map<String, Value>) -> Result<Value, Refusal> {
        let object = id.map(|i| format!("{ty}/{i}"));
        let mut changes = Vec::new();
        let mut links = Vec::new();
        let mut sends = Vec::new();
        let mut makes = Vec::new();
        // A value read now from the record, as the reader may read it.
        let now = |e: &mut Self, call: &mut Call<'_>, path: &str| -> Result<Value, Refusal> {
            let (Some(id), Some(object)) = (id, object.as_deref()) else { return Ok(Value::Null) };
            let Ok(column) = e.field(call, ty, path) else { return Ok(json!({ "worked_out": true })) };
            let mut read = e.select_one(call, ty, id, object, std::slice::from_ref(&column))?;
            Ok(read.remove(path).unwrap_or(Value::Null))
        };
        for (when, effects) in [("now", &action.effects), ("once_done", &action.on_done)] {
            for effect in effects {
                match effect {
                    Effect::Set(set) => {
                        for (property, expression) in set {
                            let before = now(self, call, property)?;
                            changes.push(json!({ "property": property, "before": before, "after": after_of(expression, params), "when": when }));
                        }
                    }
                    Effect::Link(link) | Effect::Unlink(link) => {
                        let kind = if matches!(effect, Effect::Link(_)) { "link" } else { "unlink" };
                        for (name, expression) in link {
                            links.push(json!({ "kind": kind, "link": name, "to": after_of(expression, params) }));
                        }
                    }
                    Effect::Create { ty: made, .. } => {
                        if call.actor.clearance.covers(&self.checker.read_need(made)) {
                            makes.push(json!(made));
                        } else {
                            makes.push(withheld());
                        }
                    }
                    Effect::ForEach { path, set } => {
                        changes.push(json!({ "each_of": path, "properties": set.keys().collect::<Vec<_>>(), "when": when }));
                    }
                    Effect::Delete(expression) => {
                        changes.push(json!({ "deletes": after_of(expression, params), "when": when }));
                    }
                    Effect::Call { system, operation, with } => {
                        let mut fields = Vec::new();
                        for (field, expression) in with {
                            let value = if is_path(expression) { now(self, call, expression.trim())? } else { after_of(expression, params) };
                            fields.push(json!({ "name": field, "value": value }));
                        }
                        sends.push(json!({ "system": system, "operation": operation, "with": fields }));
                    }
                }
            }
        }
        Ok(json!({ "changes": changes, "links": links, "makes": makes, "sends": sends }))
    }

    /// Why it was proposed: the reason, each number it cites with what it's about, the parts of records the agent read,
    /// and the signals open on the record. Anything read from a record the reader can't read now is left out, and a
    /// reason holding a number from one is withheld.
    fn why(&mut self, call: &mut Call<'_>, run: &Value, object: Option<&str>) -> Result<Value, Refusal> {
        let mut out = json!({ "reason": run["reason"] });
        let evidence = run.get("evidence").cloned().unwrap_or(Value::Null);
        // Evidence a person gave, or one that isn't Sepia's own reading, is shown as their say-so, and nothing in it
        // is followed.
        if evidence.get("withheld").is_some() {
            out["evidence"] = withheld();
        } else if evidence.get("untrusted_text").is_some() {
            out["evidence"] = json!({ "given": true });
        } else if evidence.is_object() {
            let mut facts = Vec::new();
            let mut hidden_fact = false;
            for fact in evidence["facts"].as_array().into_iter().flatten() {
                let objects: Vec<String> = fact["source"]["objects"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                let titles = self.titles(call, &json!({ "objects": objects }))?;
                if objects.iter().any(|o| titles["titles"].get(o).is_none()) {
                    hidden_fact = true;
                    call.withheld.push(format!("Decision/{}#why.facts.{}", run["run"], fact["id"]));
                    facts.push(json!({ "id": fact["id"], "withheld": true }));
                    continue;
                }
                let about = objects.first().map(|o| json!({ "object": o, "title": titles["titles"][o] }));
                let mut shown = json!({ "id": fact["id"], "shown": fact["shown"], "value": fact["value"], "field": fact_field(fact), "about": about, "tool": fact["source"]["tool"] });
                if let Some(part) = fact["source"]["part"].as_str() {
                    shown["part"] = json!(part);
                }
                if fact["untrusted"] == true {
                    shown["untrusted"] = json!(true);
                }
                facts.push(shown);
            }
            if hidden_fact {
                out["reason"] = withheld();
            }
            // The parts it read, grouped by record, each with when it read it, so it opens as it stood then.
            let mut by_record: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let mut order = Vec::new();
            for part in evidence["parts_read"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                let (record, name) = part.split_once('#').unwrap_or((part, ""));
                if !by_record.contains_key(record) {
                    order.push(record.to_string());
                }
                by_record.entry(record.to_string()).or_default().push(name.to_string());
            }
            let titles = self.titles(call, &json!({ "objects": order }))?;
            let mut read = Vec::new();
            for record in &order {
                let Some(title) = titles["titles"].get(record) else { continue };
                let mut item = json!({ "object": record, "title": title, "parts": by_record[record] });
                if let Some(at) = evidence["read_at"][record].as_str() {
                    item["read_at"] = json!(at);
                }
                read.push(item);
            }
            out["facts"] = json!(facts);
            out["read"] = json!(read);
        }
        // The signals open on the record now, which is what most often started it.
        if let Some(object) = object {
            let seen = self.read_object(call, &json!({ "object": object, "parts": ["signals"] }))?;
            out["signals"] = seen["signals"]["open"].clone();
        }
        Ok(out)
    }

    /// The impact: money involved, other records it names, whether it can be undone, what it sends where, and who
    /// decides.
    #[allow(clippy::too_many_arguments)]
    fn impact(&mut self, call: &mut Call<'_>, ty: &str, id: Option<&str>, action: Option<&Action>, run: &Value, run_id: i64, needed: i32, proposer: &str, asked_by: Option<&str>) -> Result<Value, Refusal> {
        let mut out = json!({});
        // The money involved: the largest money parameter it uses, or else the record's own amount.
        let mut amount: Option<(f64, Value, String)> = None;
        if let Some(action) = action {
            for (param, declared) in &action.params {
                if declared.ty != "money" {
                    continue;
                }
                let value = &run["params"][param];
                let n = value["amount"].as_f64().or_else(|| value["amount"].as_str().and_then(|s| s.parse().ok()));
                if let Some(n) = n
                    && amount.as_ref().is_none_or(|(most, _, _)| n > *most)
                {
                    amount = Some((n, value.clone(), format!("params.{param}")));
                }
            }
        }
        if amount.is_none()
            && let Some(id) = id
            && let Some((value, from)) = self.key_amounts(call, ty, &[id.to_string()])?.remove(id)
        {
            amount = Some((0.0, value, from));
        }
        if let Some((_, value, from)) = amount {
            out["amount"] = value;
            out["amount_from"] = json!(from);
        }
        // Other records its parameters name, as far as the reader may read them.
        let mut records = Vec::new();
        if let Some(action) = action {
            for (param, declared) in &action.params {
                if self.compiled.ontology.object_types.contains_key(&declared.ty)
                    && let Some(other) = run["params"][param].as_str()
                {
                    records.push(json!({ "param": param, "object": other }));
                }
            }
            out["undo"] = match &action.undo {
                Undo::Irreversible => json!("irreversible"),
                Undo::Action { action, .. } => json!(action),
            };
            if let Some(system) = calls_out(action) {
                out["sends_to"] = json!(system);
            }
        }
        out["records"] = json!(records);
        // Who decides: how many approvals it takes, who has approved so far, and whether the reader may.
        let approved: Vec<Value> = run["decisions"].as_array().into_iter().flatten().filter(|d| d["decision"] == "approved").map(|d| d["person"].clone()).collect();
        let mut who = json!({ "needed": needed, "approved_by": approved });
        if run["state"] == "waiting" {
            who["still_needed"] = run["approvals_still_needed"].clone();
            let why_not = if call.actor.kind == crate::channels::CHANNEL {
                Some(Refusal::new("people_only", "A channel doesn't decide. Each person in it decides as themselves.", "Decide as yourself."))
            } else {
                self.why_not_decide(call.actor, run_id, proposer, asked_by)?
            };
            match why_not {
                None => who["you_can_decide"] = json!(true),
                Some(why) => {
                    who["you_can_decide"] = json!(false);
                    who["why_not"] = json!(why.message);
                }
            }
        }
        out["approvals"] = who;
        // What else is waiting or on its way on the same record, which deciding this one may bear on.
        if let Some(id) = id {
            let ids = self.ids_of(ty, id)?;
            let rows = self.rows("SELECT id, action, state FROM sepia.runs WHERE object_type = $1 AND object_id = ANY($2) AND id <> $3 AND state = ANY('{waiting,pending,unknown}') ORDER BY id", &[&ty, &ids, &run_id])?;
            let mut also = Vec::new();
            for r in &rows {
                let action: String = r.get(1);
                if self.run_visible(call, ty, Some(id), &action)? {
                    also.push(json!({ "id": r.get::<_, i64>(0), "action": action, "state": r.get::<_, String>(2) }));
                }
            }
            out["also_open"] = json!(also);
        }
        Ok(out)
    }

    /// What happened before: the record's own history, without this decision, and how earlier decisions on the same
    /// action went, overall and from the same proposer, counting only those the reader may see.
    fn before(&mut self, call: &mut Call<'_>, ty: &str, object: Option<&str>, name: &str, run_id: i64, proposer: &str) -> Result<Value, Refusal> {
        let mut out = json!({});
        if let Some(object) = object {
            let seen = self.read_object(call, &json!({ "object": object, "parts": ["history"], "history": BEFORE_EVENTS + 4 }))?;
            let events: Vec<Value> = seen["history"]["events"].as_array().into_iter().flatten().filter(|e| e["run"].as_i64() != Some(run_id)).take(BEFORE_EVENTS as usize).cloned().collect();
            out["events"] = json!(events);
        }
        // The newest decisions the reader may see, up to SIMILAR_LOOKED_AT. One they can't see is passed over before
        // anything is counted, so how many were looked at says nothing of runs they can't see.
        let mut all: BTreeMap<&'static str, i64> = BTreeMap::new();
        let mut theirs: BTreeMap<&'static str, i64> = BTreeMap::new();
        let (mut counted, mut by_them, mut before) = (0, 0, i64::MAX);
        'pages: loop {
            let rows = self.rows(
                &format!(
                    "SELECT object_id, state, approvals_needed, actor_id, id FROM sepia.runs
                     WHERE object_type = $1 AND action = $2 AND id <> $3 AND id < $4 AND state <> ALL('{{waiting,pending}}') ORDER BY id DESC LIMIT {SIMILAR_LOOKED_AT}"
                ),
                &[&ty, &name, &run_id, &before],
            )?;
            for r in &rows {
                before = r.get(4);
                let on: Option<String> = r.get(0);
                if !self.run_visible(call, ty, on.as_deref(), name)? {
                    continue;
                }
                if counted == SIMILAR_LOOKED_AT {
                    break 'pages;
                }
                let state: String = r.get(1);
                let outcome = outcome_of(&state, r.get(2));
                let mine = r.get::<_, String>(3) == proposer;
                counted += 1;
                *all.entry(outcome).or_default() += 1;
                if mine {
                    by_them += 1;
                    *theirs.entry(outcome).or_default() += 1;
                }
                for (key, ended) in [("done", "done"), ("not_done", "not_done"), ("rejected", "rejected"), ("unknown", "unknown")] {
                    if state == ended {
                        *all.entry(key).or_default() += 1;
                        if mine {
                            *theirs.entry(key).or_default() += 1;
                        }
                    }
                }
            }
            if (rows.len() as i64) < SIMILAR_LOOKED_AT {
                break;
            }
        }
        out["similar"] = json!({ "action": name, "looked_at": counted, "outcomes": all, "counts_only_what_you_may_read": true });
        out["by_proposer"] = json!({ "proposer": proposer, "looked_at": by_them, "outcomes": theirs });
        Ok(out)
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("decision", Who::People, 70, decision_definition, |e, c, a| e.decision_view(c, a)),
];

fn decision_definition() -> Value {
    json!({
        "name": "decision",
        "description": "Everything you need to decide one choice in the queue, in one read: what changes on the record as before and after, and what it sends to which system; why it was proposed, with each number it cites and the parts of records the agent read; what the action says matters; the money involved, whether it can be undone and who else must approve; and what happened to the record before, with how earlier decisions on the same action went. Give `id`, the decision's number, or `object` as Decision/id.",
        "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" }, "object": { "type": "string" } } }
    })
}
