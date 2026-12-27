//! Decided: the record of every decision that's no longer waiting, as a view over Sepia's own
//! `Decision` type. Each one says who proposed it and why, who decided it and what they said, what happened to its
//! write, and its effect once known. It's filtered by person, agent, action and outcome, and each filter counts what
//! the others leave.
//!
//! Nothing here reads the store on its own. Decisions come from the same loader as `query` on `Decision`, so one about
//! a record the reader can't read, or an action they may not see, is never listed or counted, not in the list, not in
//! the filters' counts, and not in the total. A reason or a decider's note is withheld unless the reader is cleared as
//! high as whoever wrote it.
//!
//! The effect is said in the model's own terms, the same for every model: the signals that were open on the record
//! when its write was done, and whether each has closed since. The decision's effect is known once all have closed.
//! Signals come from the same loader as `query` on `Signal`, so one whose rule reads what the reader can't isn't named.

use crate::tools::{Tool, Who};
use super::own::{Own, Owns};
use super::own_cel;
use crate::engine::{Call, Engine, Refusal};
use crate::queue::money;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};

/// What can happen to a decision's write once nobody's waiting on it, in the order a person reads them.
pub const OUTCOMES: [&str; 8] = ["done", "rejected", "unknown", "not_done", "pending", "declined", "withdrawn", "stopped"];

const DEFAULT_LIMIT: usize = 50;
const MOST_LIMIT: usize = 200;

/// The four filters, in the order the screen shows them.
const FILTERS: [&str; 4] = ["person", "agent", "action", "outcome"];

/// A time as seconds since 1970, for comparing two times written differently.
pub(crate) fn seconds(text: &str) -> Option<f64> {
    let (day, secs) = own_cel::parse_time(text)?;
    Some(day as f64 * 86400.0 + secs)
}

fn text<'v>(own: &'v Own, name: &str) -> Option<&'v str> {
    own.values.get(name).and_then(Value::as_str)
}

/// The action a decision is about, as `Type.action`, which names it in every model without clashing.
fn action_of(own: &Own) -> String {
    format!("{}.{}", text(own, "record_type").unwrap_or_default(), text(own, "action").unwrap_or_default())
}

/// The people who decided it, in order, from its history.
fn deciders(own: &Own) -> Vec<&Value> {
    own.history.iter().filter(|(_, _, e)| e["kind"] == "decided").map(|(_, _, e)| e).collect()
}

/// What each filter sees in one decision: who's in it, the agent that proposed it, its action and its outcome.
struct Facets {
    people: Vec<String>,
    agent: Option<String>,
    action: String,
    outcome: String,
}

fn facets(own: &Own) -> Facets {
    let by = text(own, "proposed_by").map(str::to_string);
    let by_agent = text(own, "proposed_by_kind") == Some("agent");
    let mut people: Vec<String> = deciders(own).iter().filter_map(|d| d["by"].as_str().map(str::to_string)).collect();
    if !by_agent && let Some(by) = &by {
        people.insert(0, by.clone());
    }
    people.sort();
    people.dedup();
    Facets { people, agent: by.filter(|_| by_agent), action: action_of(own), outcome: text(own, "state").unwrap_or_default().to_string() }
}

impl Facets {
    fn matches(&self, filter: &str, wanted: &str) -> bool {
        match filter {
            "person" => self.people.iter().any(|p| p == wanted),
            "agent" => self.agent.as_deref() == Some(wanted),
            // A bare action's name matches it on any type.
            "action" => self.action == wanted || self.action.split_once('.').is_some_and(|(_, a)| a == wanted),
            "outcome" => self.outcome == wanted,
            _ => true,
        }
    }

    fn values(&self, filter: &str) -> Vec<String> {
        match filter {
            "person" => self.people.clone(),
            "agent" => self.agent.iter().cloned().collect(),
            "action" => vec![self.action.clone()],
            "outcome" => vec![self.outcome.clone()],
            _ => Vec::new(),
        }
    }
}

/// When it last moved: its write finishing, a person deciding it, or its proposal.
fn latest(own: &Own) -> f64 {
    ["finished_at", "decided_at", "proposed_at"].iter().find_map(|n| text(own, n).and_then(seconds)).unwrap_or(0.0)
}

/// The signals on each record that a decision's write could have closed: all but those another system raised by
/// refusing a write.
pub(crate) fn by_record(signals: &[Own]) -> BTreeMap<&str, Vec<&Own>> {
    let mut out: BTreeMap<&str, Vec<&Own>> = BTreeMap::new();
    for s in signals {
        if text(s, "kind") == Some("rejected") {
            continue;
        }
        if let Some(record) = s.links.get("record").and_then(|r| r.first()) {
            out.entry(record.as_str()).or_default().push(s);
        }
    }
    out
}

impl Engine<'_> {
    pub(crate) fn decided(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let mut wanted: Vec<(&str, String)> = Vec::new();
        for filter in FILTERS {
            match args.get(filter) {
                None | Some(Value::Null) => {}
                Some(Value::String(s)) if !s.is_empty() => wanted.push((filter, s.clone())),
                Some(_) => return Err(Refusal::new("bad_filter", format!("`{filter}` is a name, given as text."), format!("Give `{filter}` as text, or leave it out."))),
            }
        }
        if let Some((_, outcome)) = wanted.iter().find(|(f, _)| *f == "outcome")
            && !OUTCOMES.contains(&outcome.as_str())
        {
            return Err(Refusal::new("bad_outcome", format!("`{outcome}` isn't an outcome."), format!("Use one of {}.", OUTCOMES.join(", "))));
        }
        let limit = args.get("limit").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(DEFAULT_LIMIT).min(MOST_LIMIT);
        let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;

        let mut owns = Owns::default();
        self.own_rows(call, &mut owns, "Decision")?;
        let (all, more) = owns.rows.get("Decision").map(|(rows, more)| (rows.clone(), *more)).unwrap_or_default();
        // Only what's been decided, or went ahead on its own. What still waits is in the queue.
        let mut done: Vec<(Own, Facets)> = all.into_iter().filter(|o| !matches!(text(o, "state"), Some("waiting" | "scheduled"))).map(|o| {
            let f = facets(&o);
            (o, f)
        }).collect();
        done.sort_by(|(a, _), (b, _)| latest(b).total_cmp(&latest(a)).then_with(|| b.id.parse::<i64>().unwrap_or(0).cmp(&a.id.parse::<i64>().unwrap_or(0))));

        // Each filter counts what the other filters leave, so its counts say what choosing a value would give.
        let mut counts: BTreeMap<&str, BTreeMap<String, usize>> = FILTERS.iter().map(|f| (*f, BTreeMap::new())).collect();
        let mut matching = Vec::new();
        for (own, f) in &done {
            let fails: Vec<&str> = wanted.iter().filter(|(filter, value)| !f.matches(filter, value)).map(|(filter, _)| *filter).collect();
            for filter in FILTERS {
                if fails.iter().all(|x| *x == filter) {
                    for value in f.values(filter) {
                        *counts.get_mut(filter).unwrap().entry(value).or_default() += 1;
                    }
                }
            }
            if fails.is_empty() {
                matching.push(own);
            }
        }

        // What a decision's record had open when its write was done, from the signals the reader may see.
        let shown: Vec<&Own> = matching.iter().skip(offset).take(limit).copied().collect();
        let needs_signals = shown.iter().any(|o| text(o, "state") == Some("done"));
        if needs_signals {
            self.own_rows(call, &mut owns, "Signal")?;
        }
        let signals: Vec<Own> = owns.rows.get("Signal").map(|(rows, _)| rows.clone()).unwrap_or_default();
        let by_record = by_record(&signals);

        let amounts = self.amounts_run_with(call, &shown)?;
        let mut listed = Vec::new();
        for own in shown {
            let mut one = self.decided_one(own, &by_record);
            if let Some(amount) = amounts.get(&own.id) {
                one["amount"] = amount.clone();
            }
            listed.push(one);
        }
        let mut filters = Map::new();
        for filter in FILTERS {
            let mut values: Vec<(String, usize)> = counts.remove(filter).unwrap_or_default().into_iter().collect();
            if filter == "outcome" {
                values.sort_by_key(|(v, _)| OUTCOMES.iter().position(|o| o == v).unwrap_or(OUTCOMES.len()));
            } else {
                values.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            }
            let listed: Vec<Value> = values.into_iter().map(|(value, count)| self.filter_value(filter, value, count)).collect();
            filters.insert(filter.to_string(), json!(listed));
        }
        let mut out = json!({
            "total": done.len(),
            "matching": matching.len(),
            "decisions": listed,
            "filters": filters,
        });
        if more {
            out["more"] = json!(true);
        }
        Ok(out)
    }

    /// The largest amount each decision's action was run with, among the inputs the reader may see.
    fn amounts_run_with(&mut self, call: &Call<'_>, shown: &[&Own]) -> Result<HashMap<String, Value>, Refusal> {
        let ids: Vec<i64> = shown.iter().filter_map(|o| o.id.parse().ok()).collect();
        let rows = self.rows("SELECT id, object_type, action, params FROM sepia.runs WHERE id = ANY($1)", &[&ids])?;
        let mut out = HashMap::new();
        for row in &rows {
            let (ty, action, given): (String, String, Value) = (row.get(1), row.get(2), row.get(3));
            let Some(declared) = self.object_type(&ty).and_then(|t| t.actions.get(&action)) else { continue };
            let largest = declared
                .params
                .iter()
                .filter(|(name, p)| p.ty == "money" && call.actor.clearance.covers(&self.param_need(&ty, &action, name)))
                .filter_map(|(name, _)| money(&given[name.as_str()]).map(|(amount, _)| (amount, given[name.as_str()].clone())))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, amount)) = largest {
                out.insert(row.get::<_, i64>(0).to_string(), amount);
            }
        }
        Ok(out)
    }

    /// One value a filter may take, with how many decisions it gives and, for an action, what the model says it does.
    fn filter_value(&self, filter: &str, value: String, count: usize) -> Value {
        let mut out = json!({ "value": value, "count": count });
        if filter == "action"
            && let Some((ty, action)) = value.split_once('.')
            && let Some(a) = self.object_type(ty).and_then(|t| t.actions.get(action))
        {
            out["meaning"] = json!(a.meaning);
        }
        out
    }

    /// One decision as Decided shows it.
    fn decided_one(&self, own: &Own, by_record: &BTreeMap<&str, Vec<&Own>>) -> Value {
        let v = |name: &str| own.values.get(name).cloned().unwrap_or(Value::Null);
        let ty = text(own, "record_type").unwrap_or_default();
        let action = text(own, "action").unwrap_or_default();
        let state = text(own, "state").unwrap_or_default();
        let object = own.links.get("record").and_then(|r| r.first()).cloned();
        let decided: Vec<Value> = deciders(own).iter().map(|d| json!({ "by": d["by"], "decision": d["decision"], "note": d["note"], "at": d["at"] })).collect();
        let mut write = json!({ "state": state, "finished_at": v("finished_at") });
        if let Some((_, _, finished)) = own.history.iter().find(|(id, _, _)| id == "finished") {
            for key in ["message", "settled_by"] {
                if let Some(value) = finished.get(key) {
                    write[key] = value.clone();
                }
            }
        }
        let mut out = json!({
            "decision": format!("Decision/{}", own.id),
            "run": own.id.parse::<i64>().ok(),
            "type": ty,
            "action": action,
            "outcome": v("decision"),
            "proposed_by": { "id": v("proposed_by"), "kind": v("proposed_by_kind") },
            "proposed_at": v("proposed_at"),
            "reason": v("reason"),
            "decided": decided,
            "approvals_needed": v("approvals_needed"),
            "hours_to_decide": own.measures.get("hours_to_decide").cloned().unwrap_or(Value::Null),
            "write": write,
        });
        if let Some(a) = self.object_type(ty).and_then(|t| t.actions.get(action)) {
            out["meaning"] = json!(a.meaning);
        }
        // Emailed replies to what it sent, which its loader read at the decision's level.
        let answers: Vec<&Value> = own.history.iter().filter(|(_, _, e)| e["kind"] == "reply").map(|(_, _, e)| e).collect();
        if !answers.is_empty() {
            out["answers"] = json!(answers);
        }
        if let Some(object) = &object {
            out["object"] = json!(object);
        }
        if state == "done"
            && let Some(finished) = text(own, "finished_at").and_then(seconds)
        {
            out["effect"] = self.effect(ty, object.as_deref(), finished, by_record);
        }
        out
    }

    /// The signals open on the record when the write was done, and whether each has closed since.
    pub(crate) fn effect(&self, ty: &str, object: Option<&str>, finished: f64, by_record: &BTreeMap<&str, Vec<&Own>>) -> Value {
        let mut signals = Vec::new();
        for s in object.and_then(|o| by_record.get(o)).into_iter().flatten() {
            let opened = text(s, "opened_at").and_then(seconds).unwrap_or(f64::MAX);
            let closed = text(s, "closed_at").and_then(seconds);
            if opened > finished || closed.is_some_and(|c| c <= finished) {
                continue;
            }
            let rule = text(s, "rule");
            let mut signal = json!({
                "signal": format!("Signal/{}", s.id),
                "rule": rule,
                "severity": s.values.get("severity").cloned().unwrap_or(Value::Null),
                "closed_at": s.values.get("closed_at").cloned().unwrap_or(Value::Null),
            });
            if let Some(meaning) = rule.and_then(|r| self.object_type(ty).and_then(|t| t.rules.get(r))).map(|r| r.meaning.clone()) {
                signal["meaning"] = json!(meaning);
            }
            if let Some(closed) = closed {
                signal["days_after"] = json!(((closed - finished) / 86400.0 * 10.0).round() / 10.0);
            }
            signals.push(signal);
        }
        let known = !signals.is_empty() && signals.iter().all(|s| !s["closed_at"].is_null());
        json!({ "known": known, "signals": signals })
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("decided", Who::People, 130, decided_definition, |e, c, a| e.decided(c, a)),
];

fn decided_definition() -> Value {
    json!({
        "name": "decided",
        "description": "Lists the record of every decision that's no longer waiting, newest first: who proposed it and why, who decided it and what they said, the largest `amount` it was run with, what happened to its write (done, rejected by the other system, unknown, not done, being sent, declined or withdrawn), and once its write is done, its effect: the signals open on its record then, and whether each has closed since. Filter by `person` (who proposed or decided it), `agent` (which proposed it), `action` (as Type.action) and `outcome`. `filters` counts each filter's values among what the other filters leave.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "person": { "type": "string" },
                "agent": { "type": "string" },
                "action": { "type": "string", "description": "Type.action, or an action's name on any type." },
                "outcome": { "type": "string", "enum": ["done", "rejected", "unknown", "not_done", "pending", "declined", "withdrawn", "stopped"] },
                "limit": { "type": "integer", "description": "At most 200. Defaults to 50." },
                "offset": { "type": "integer" }
            }
        }
    })
}
