//! Batches: alike decisions decided together, so twenty alike reminders don't take twenty decisions.
//!
//! A batch is read from the queue itself: the proposals waiting on the reader that they may decide, grouped by the
//! action they'd run and the type it runs on. So a batch never holds what the queue wouldn't list, and nothing in it
//! counts a decision the reader couldn't see on its own: one about a record they can't read, one they proposed, or
//! one they've decided already. A few in each batch are named to be checked in full first: the most at stake, the
//! least, and one between them.
//!
//! Deciding a batch decides each of its decisions on its own, as its own `decide` call: through the guard, in its own
//! transaction, on its own terms, and with its own line in the audit log, which names the batch. One that's refused
//! is refused alone, and the others go ahead. The batch is logged too, with what came of each.

use crate::tools::{Tool, Who};
use crate::actors::Actor;
use crate::engine::{Audited, Call, Engine, Refusal};
use crate::tools::optional_string;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::time::Instant;

/// How many alike decisions make a batch. Fewer are as quick to decide one at a time.
pub const BATCH_FROM: usize = 3;

/// How many decisions one batch holds at most. Past it, the rest wait for the next batch.
pub const MOST_IN_BATCH: usize = 100;

/// How many of a batch are named to be checked in full.
const SAMPLES: usize = 3;

/// The longest note a batch's decline may carry, as long as one decision's.
const LONGEST_NOTE: usize = 2000;

/// The few of `n` to check in full, by their place in a batch ordered by what's at stake: the first, the last, and one
/// halfway between.
fn sample_places(n: usize) -> Vec<usize> {
    let mut places = vec![0, n / 2, n.saturating_sub(1)];
    places.sort_unstable();
    places.dedup();
    places.truncate(SAMPLES.min(n));
    places
}

impl Engine<'_> {
    /// The batches waiting on a person: alike proposals they may decide, most at stake first. `key` reads one.
    pub(crate) fn batches(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        // A model working for a person never decides, so it has nothing to decide together.
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Err(Refusal::new("people_only", "Batches are a person's: alike decisions they decide together.", "Use `proposals` to check what's waiting."));
        }
        let only = optional_string(args, "key");
        // The queue's approvals, as the reader may see and decide them, in the queue's order.
        let queue = self.decisions(call, &json!({ "kind": "approve", "limit": 200 }))?;
        let mut groups: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut order: Vec<String> = Vec::new();
        for choice in queue["choices"].as_array().into_iter().flatten() {
            if choice["kind"] != "approve" || choice["opens"]["run"].as_i64().is_none() {
                continue;
            }
            let ty = choice["object"].as_str().and_then(|o| o.split_once('/')).map(|(t, _)| t).or_else(|| choice["type"].as_str()).unwrap_or_default();
            let key = format!("batch:{ty}.{}", choice["action"].as_str().unwrap_or_default());
            if !groups.contains_key(&key) {
                order.push(key.clone());
            }
            groups.entry(key).or_default().push(choice.clone());
        }

        let mut batches = Vec::new();
        for key in order {
            let members = groups.remove(&key).unwrap_or_default();
            if members.len() < BATCH_FROM || only.is_some_and(|k| k != key) {
                continue;
            }
            batches.push(self.batch_of(&key, members));
        }
        if let Some(key) = only
            && batches.is_empty()
        {
            return Err(Refusal::new("no_batch", format!("Nothing waits on you as `{key}`."), "Use `batches` to list what you can decide together."));
        }
        let mut out = json!({ "batches": batches });
        if queue["more"] == true || queue["matching"].as_u64().unwrap_or(0) > 200 {
            out["more"] = json!(true);
        }
        Ok(out)
    }

    /// One batch, from its alike choices in the queue's order.
    fn batch_of(&self, key: &str, mut members: Vec<Value>) -> Value {
        let waiting = members.len();
        members.truncate(MOST_IN_BATCH);
        let first = &members[0];
        let ty = first["object"].as_str().and_then(|o| o.split_once('/')).map(|(t, _)| t.to_string()).or_else(|| first["type"].as_str().map(str::to_string)).unwrap_or_default();
        let name = first["action"].as_str().unwrap_or_default().to_string();
        let action = self.object_type(&ty).and_then(|t| t.actions.get(&name));

        // What's at stake in all of it, in each currency, and who proposed how many.
        let mut totals: BTreeMap<String, f64> = BTreeMap::new();
        let mut from: BTreeMap<String, (Value, usize)> = BTreeMap::new();
        let mut more_eyes = 0;
        for m in &members {
            if let Some(amount) = m["stake"]["amount"].as_object() {
                let value = match &amount["amount"] {
                    Value::Number(n) => n.as_f64(),
                    Value::String(s) => s.parse().ok(),
                    _ => None,
                };
                if let (Some(value), Some(currency)) = (value, amount["currency"].as_str()) {
                    *totals.entry(currency.to_string()).or_default() += value;
                }
            }
            let who = m["from"]["name"].as_str().unwrap_or_default().to_string();
            from.entry(who).or_insert_with(|| (m["from"]["kind"].clone(), 0)).1 += 1;
            if m["approvals_still_needed"].as_i64().unwrap_or(1) > 1 {
                more_eyes += 1;
            }
        }
        let samples: Vec<Value> = sample_places(members.len()).into_iter().map(|i| members[i]["opens"]["run"].clone()).collect();
        let members: Vec<Value> = members
            .into_iter()
            .map(|m| {
                json!({
                    "run": m["opens"]["run"],
                    "key": m["key"],
                    "object": m["object"],
                    "record": m["record"],
                    "from": m["from"],
                    "stake": m["stake"],
                    "since": m["since"],
                    "late": m["late"],
                    "approvals_still_needed": m["approvals_still_needed"],
                })
            })
            .collect();
        let mut out = json!({
            "key": key,
            "kind": "approve",
            "type": ty,
            "action": name,
            "meaning": action.map(|a| a.meaning.clone()),
            "count": members.len(),
            "totals": totals.into_iter().map(|(currency, amount)| json!({ "amount": (amount * 100.0).round() / 100.0, "currency": currency })).collect::<Vec<_>>(),
            "from": from.into_iter().map(|(name, (kind, n))| json!({ "name": name, "kind": kind, "count": n })).collect::<Vec<_>>(),
            "need_more_eyes": more_eyes,
            "samples": samples,
            "members": members,
        });
        if waiting > MOST_IN_BATCH {
            out["more"] = json!(waiting - MOST_IN_BATCH);
        }
        if let Some(action) = action {
            out["undo"] = match &action.undo {
                sepia_ontology::model::Undo::Irreversible => json!("irreversible"),
                sepia_ontology::model::Undo::Action { action, .. } => json!(action),
            };
            if let Some(system) = crate::acting::calls_out(action) {
                out["sends_to"] = json!(system);
            }
        }
        out
    }

    /// Decides a batch: each decision in `ids` as its own `decide` call, so each goes through the guard, is refused
    /// or done on its own terms, and has its own line in the audit log. Then the batch itself is logged, with what
    /// came of each.
    pub(crate) fn decide_batch(&mut self, actor: &Actor, args: &Value, started: Instant) -> Value {
        let outcome = self.decide_each(actor, args);
        let compartments = actor.clearance.compartments.iter().cloned().collect();
        let audited = Audited { id: &actor.id, level: actor.clearance.level as i32, compartments, via: actor.via.as_deref() };
        self.finish(audited, "decide_batch", args, outcome, Vec::new(), Vec::new(), None, started)
    }

    fn decide_each(&mut self, actor: &Actor, args: &Value) -> Result<Value, Refusal> {
        // Only people count as eyes, and a model working for a person only reads.
        if actor.kind != "person" || actor.via.is_some() {
            return Err(Refusal::new("people_only", "Only a person can decide, because only people count as eyes.", "Leave it for a person. Use `proposal` to check where it stands."));
        }
        let decision = optional_string(args, "decision").unwrap_or_default();
        if decision != "approve" && decision != "decline" {
            return Err(Refusal::new("bad_decision", format!("`{decision}` isn't a decision."), "Give `decision` as approve or decline."));
        }
        let ids: Vec<i64> = match args.get("ids").and_then(Value::as_array) {
            Some(ids) if ids.iter().all(Value::is_i64) => ids.iter().filter_map(Value::as_i64).collect(),
            _ => return Err(Refusal::new("missing_argument", "`ids` is required, as a list of decisions' numbers.", "Give `ids`, the numbers of the decisions in the batch.")),
        };
        if ids.is_empty() || ids.len() > MOST_IN_BATCH {
            return Err(Refusal::new("bad_batch", format!("A batch holds from 1 to {MOST_IN_BATCH} decisions, and this one has {}.", ids.len()), format!("Give at most {MOST_IN_BATCH} `ids`, and decide the rest as another batch.")));
        }
        let mut seen = std::collections::BTreeSet::new();
        if !ids.iter().all(|id| seen.insert(*id)) {
            return Err(Refusal::new("bad_batch", "The same decision is named twice in `ids`.", "Name each decision once."));
        }
        let note = optional_string(args, "note");
        if note.is_some_and(|n| n.chars().count() > LONGEST_NOTE) {
            return Err(Refusal::new("note_too_long", format!("A note holds at most {LONGEST_NOTE} characters."), "Write it shorter."));
        }
        let key = optional_string(args, "batch");

        let mut each = Vec::new();
        let (mut done, mut refusals) = (0, 0);
        for id in ids {
            let mut one = Map::new();
            one.insert("id".to_string(), json!(id));
            one.insert("decision".to_string(), json!(decision));
            if let Some(note) = note {
                one.insert("note".to_string(), json!(note));
            }
            if let Some(key) = key {
                one.insert("batch".to_string(), json!(key));
            }
            let answer = self.call(actor, "decide", &Value::Object(one));
            if let Some(code) = answer.get("error") {
                refusals += 1;
                each.push(json!({ "id": id, "error": code, "message": answer["message"], "fix": answer["fix"] }));
            } else {
                done += 1;
                each.push(json!({ "id": id, "state": answer["state"], "approvals_still_needed": answer["approvals_still_needed"] }));
            }
        }
        Ok(json!({ "decision": decision, "decided": done, "refused": refusals, "each": each }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("batches", Who::People, 80, batches_definition, |e, c, a| e.batches(c, a)),
    Tool::run_by_call("decide_batch", Who::People, 90, decide_batch_definition),
];

fn batches_definition() -> Value {
    json!({
        "name": "batches",
        "description": "Lists the alike decisions waiting on you, to decide together: proposals you may decide, grouped by the action they'd run on the same type, most at stake first, when there are at least three alike. Each batch says what's at stake in all of it, who proposed how many, and names a few to check in full with `decision` first: the most at stake, the least, and one between. Give `key` to read one batch.",
        "inputSchema": { "type": "object", "properties": { "key": { "type": "string", "description": "A batch's key, as batch:Type.action." } } }
    })
}

fn decide_batch_definition() -> Value {
    json!({
        "name": "decide_batch",
        "description": "Approves or declines the decisions of a batch together. Each is decided on its own, as its own `decide`: one you may not decide is refused alone, and the others go ahead. The answer says what came of each.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "ids": { "type": "array", "items": { "type": "integer" }, "description": "The decisions' numbers, at most 100." },
                "decision": { "type": "string", "enum": ["approve", "decline"] },
                "note": { "type": "string", "description": "Why, for whoever proposed them. Each decision carries it." },
                "batch": { "type": "string", "description": "The batch's key, so each decision's record names it." }
            },
            "required": ["ids", "decision"]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::sample_places;

    #[test]
    fn the_few_to_check_are_the_most_at_stake_the_least_and_one_between() {
        assert_eq!(sample_places(1), vec![0]);
        assert_eq!(sample_places(2), vec![0, 1]);
        assert_eq!(sample_places(3), vec![0, 1, 2]);
        assert_eq!(sample_places(20), vec![0, 10, 19]);
    }
}
