//! Trust that's earned: an agent's record on each action it proposed, as measures over its
//! decisions, and the room a person may give it from that record to go ahead alone, up to a limit.
//!
//! The record is read from the same loader as `query` on `Decision` and as Decided, so it counts only decisions the
//! reader may see: one on a record they can't read, or an action they may not see, is never counted, and a decider's
//! note shows only to someone cleared as high as whoever wrote it. The amounts it names come from the same guarded
//! reads as the queue's, so an amount the reader can't read is never named, and never sets a limit.
//!
//! A clean run is the last `CLEAN_RUN` decisions on one action that a person decided, all approved, with no write
//! the other system refused or that was found not done. After one, Sepia suggests letting the agent run that action
//! alone up to the most a person approved in the run, in each currency. An action that declares no amount is
//! suggested alone within the agent's daily limit, so it can only go alone once it has one.
//!
//! A person decides, in Build. Room is a change to what an agent may do without a person, so whoever gives it must
//! be someone who may manage, and not the person the agent works for, who never counts as eyes on what it proposes.
//! It's given only on a clean run as the giver reads it, never above what the run supports. Giving it and taking it
//! away are calls like any other, so each is in the audit log, and every room an agent had stays on its record.
//!
//! While it holds, an agent's run of that action within the limit needs no approval. What's at stake is worked out
//! on the full data, the way an action's own `eyes` cases are, and the agent's daily limit still applies.

use crate::tools::{Tool, Who};
use super::own::{Own, Owns};
use crate::actors::Actor;
use crate::engine::{Call, Engine, Refusal};
use sepia_actions::{Acting, Problem, Target};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// How many decisions in a row a person must approve before Sepia suggests more room.
pub(crate) const CLEAN_RUN: usize = 10;

/// How many of an action's latest declines its record shows, with what each decider said.
const DECLINES_SHOWN: usize = 3;

/// What an action declares is at stake, the same rule as the queue's: its money parameters, or else the first money
/// value among its record's key values.
enum Stake {
    Params(Vec<String>),
    Record(String),
    Nothing,
}

/// A money value as an amount and a currency, if it is one and isn't withheld.
fn money(value: &Value) -> Option<(f64, String)> {
    let amount = match &value["amount"] {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.parse().ok()?,
        _ => return None,
    };
    Some((amount, value["currency"].as_str()?.to_string()))
}

fn text<'v>(own: &'v Own, name: &str) -> Option<&'v str> {
    own.values.get(name).and_then(Value::as_str)
}

fn share(yes: usize, no: usize) -> Value {
    if yes + no == 0 { Value::Null } else { json!(((yes as f64 / (yes + no) as f64) * 1000.0).round() / 1000.0) }
}

/// Limits as stored: an amount for each currency.
fn limits_of(value: &Value) -> Vec<(f64, String)> {
    value.as_array().into_iter().flatten().filter_map(money).collect()
}

fn limits_json(limits: &[(f64, String)]) -> Value {
    json!(limits.iter().map(|(amount, currency)| json!({ "amount": amount, "currency": currency })).collect::<Vec<_>>())
}

fn no_such_agent() -> Refusal {
    Refusal::new("not_found", "There's no such agent, or you aren't cleared for everything it is.", "Use `query` on `Agent` to find the agents you may read.")
}

fn split_action(action: &str) -> Result<(&str, &str), Refusal> {
    action.split_once('.').ok_or_else(|| Refusal::new("bad_action", format!("`{action}` isn't an action written Type.action."), "Write it as Type.action, such as Invoice.send_reminder."))
}

impl Engine<'_> {
    fn stake_of(&self, ty: &str, name: &str) -> Stake {
        let Some(t) = self.object_type(ty) else { return Stake::Nothing };
        let Some(action) = t.actions.get(name) else { return Stake::Nothing };
        let params: Vec<String> = action.params.iter().filter(|(_, p)| p.ty == "money").map(|(n, _)| n.clone()).collect();
        if !params.is_empty() {
            return Stake::Params(params);
        }
        if action.target == "none" {
            return Stake::Nothing;
        }
        match t.key_properties.iter().find(|k| t.properties.get(*k).is_some_and(|p| p.ty == "money") || t.functions.get(*k).is_some_and(|f| f.returns == "money" && f.over != "set")) {
            Some(name) => Stake::Record(name.clone()),
            None => Stake::Nothing,
        }
    }

    /// One of Sepia's agents, if the reader is cleared for all of it, with its daily limit. One they aren't looks the
    /// same as one that doesn't exist.
    fn trusted_agent(&mut self, call: &Call<'_>, id: &str) -> Result<(Actor, Option<i32>), Refusal> {
        let rows = self.rows("SELECT a.most_runs_per_day FROM sepia.agents a JOIN sepia.actors x ON x.id = a.id WHERE a.id = $1 AND x.disabled_at IS NULL", &[&id])?;
        let Some(row) = rows.first() else { return Err(no_such_agent()) };
        let most: Option<i32> = row.get(0);
        let agent = crate::actors::current(&mut self.client, &self.compiled.ontology, id).map_err(|_| no_such_agent())?;
        if !call.actor.clearance.covers(&agent.clearance) {
            return Err(no_such_agent());
        }
        Ok((agent, most))
    }

    /// Whether this actor may give an agent room, and if not, why.
    fn why_not_give_room(&self, actor: &Actor, agent: &Actor) -> Option<Refusal> {
        if actor.kind != "person" || actor.via.is_some() {
            return Some(Refusal::new("people_only", "Only a person can give an agent room.", "Leave it for a person who may manage, in Build."));
        }
        if !crate::manager::may_manage(self, actor) {
            return Some(Refusal::new("not_a_manager", "Room for an agent is given by someone who may manage.", "Ask someone cleared for everything in the model to decide it in Build."));
        }
        if agent.works_for.as_deref() == Some(actor.id.as_str()) {
            return Some(Refusal::new("works_for_you", "This agent works for you, so you can't count as eyes on what it does.", "Ask someone else who may manage to decide it."));
        }
        None
    }

    /// An agent's record on each action it proposed, as the reader may see it, with the room it has and what Sepia
    /// suggests. `action` narrows it to one, written Type.action.
    pub(crate) fn agent_record(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = super::string_arg(args, "agent")?.to_string();
        let only = super::optional_string(args, "action").map(str::to_string);
        let (agent, most_per_day) = self.trusted_agent(call, &id)?;

        let mut owns = Owns::default();
        self.own_rows(call, &mut owns, "Decision")?;
        let (all, more) = owns.rows.get("Decision").map(|(rows, more)| (rows.clone(), *more)).unwrap_or_default();
        let mine: Vec<Own> = all.into_iter().filter(|o| text(o, "proposed_by") == Some(id.as_str()) && text(o, "proposed_by_kind") == Some("agent")).collect();

        // The signals on each record, for what happened after a write was done, as Decided says it.
        if mine.iter().any(|o| text(o, "state") == Some("done")) {
            self.own_rows(call, &mut owns, "Signal")?;
        }
        let signals: Vec<Own> = owns.rows.get("Signal").map(|(rows, _)| rows.clone()).unwrap_or_default();
        let mut by_record: BTreeMap<&str, Vec<&Own>> = BTreeMap::new();
        for s in &signals {
            if text(s, "kind") == Some("rejected") {
                continue;
            }
            if let Some(record) = s.links.get("record").and_then(|r| r.first()) {
                by_record.entry(record.as_str()).or_default().push(s);
            }
        }

        // Newest first, grouped by action, keeping the order.
        let mut actions: BTreeMap<String, Vec<&Own>> = BTreeMap::new();
        for own in &mine {
            let key = format!("{}.{}", text(own, "record_type").unwrap_or_default(), text(own, "action").unwrap_or_default());
            actions.entry(key).or_default().push(own);
        }
        // Every room it had on an action the reader may see, newest first.
        let rooms = self.rooms(call, &id)?;
        for room in &rooms {
            if let Some(action) = room["action"].as_str() {
                actions.entry(action.to_string()).or_default();
            }
        }
        if let Some(only) = &only {
            actions.retain(|a, _| a == only);
        }

        let mut listed = Vec::new();
        for (action, decisions) in &actions {
            listed.push(self.action_record(call, most_per_day, action, decisions, &by_record, &rooms)?);
        }
        let mut out = json!({
            "agent": format!("Agent/{id}"),
            "works_for": agent.works_for,
            "most_runs_per_day": most_per_day,
            "clean_run": CLEAN_RUN,
            "decision_count": mine.len(),
            "actions": listed,
            "rooms": rooms,
            "you_can_give_room": self.why_not_give_room(call.actor, &agent).is_none(),
        });
        if more {
            out["more"] = json!(true);
        }
        Ok(out)
    }

    /// The rooms an agent has had, newest first, on actions the reader may see.
    fn rooms(&mut self, call: &Call<'_>, agent: &str) -> Result<Vec<Value>, Refusal> {
        let rows = self.rows(
            "SELECT id, object_type, action, limits, given_by, given_at::text, ended_by, ended_at::text
             FROM sepia.agent_room room WHERE agent = $1 ORDER BY id DESC",
            &[&agent],
        )?;
        let mut out = Vec::new();
        for r in rows {
            let (ty, name): (String, String) = (r.get(1), r.get(2));
            if !self.can_read_type(call.actor, &ty) || !call.actor.clearance.covers(&self.run_need(&ty, &name)) {
                continue;
            }
            // Only the runs the reader may see are counted, so a run on a record above them says nothing.
            let room: i64 = r.get(0);
            let mut ran_alone = 0;
            for run in self.rows("SELECT object_type, object_id, action FROM sepia.runs WHERE room_id = $1", &[&room])? {
                let (run_ty, id, action): (String, Option<String>, String) = (run.get(0), run.get(1), run.get(2));
                if self.run_visible(call, &run_ty, id.as_deref(), &action)? {
                    ran_alone += 1;
                }
            }
            out.push(json!({
                "room": r.get::<_, i64>(0),
                "action": format!("{ty}.{name}"),
                "limits": r.get::<_, Value>(3),
                "given_by": r.get::<_, String>(4),
                "given_at": r.get::<_, String>(5),
                "ended_by": r.get::<_, Option<String>>(6),
                "ended_at": r.get::<_, Option<String>>(7),
                "ran_alone_in_it": ran_alone,
            }));
        }
        Ok(out)
    }

    /// One action's record: how its decisions went and what happened to their writes, the run it's on, its room, and
    /// what Sepia suggests.
    #[allow(clippy::too_many_arguments)]
    fn action_record(&mut self, call: &mut Call<'_>, most_per_day: Option<i32>, action: &str, decisions: &[&Own], by_record: &BTreeMap<&str, Vec<&Own>>, rooms: &[Value]) -> Result<Value, Refusal> {
        let (ty, name) = split_action(action)?;
        let count = |field: &str, value: &str| decisions.iter().filter(|o| text(o, field) == Some(value)).count();
        let (approved, declined) = (count("decision", "approved"), count("decision", "declined"));

        // What happened on a done write's record after it: every signal open then has closed, or some are still open.
        let (mut closed, mut open) = (0, 0);
        for own in decisions.iter().filter(|o| text(o, "state") == Some("done")) {
            let Some(finished) = text(own, "finished_at").and_then(super::decided::seconds) else { continue };
            let object = own.links.get("record").and_then(|r| r.first()).map(String::as_str);
            let effect = self.effect(ty, object, finished, by_record);
            if effect["signals"].as_array().is_some_and(|s| !s.is_empty()) {
                if effect["known"] == true { closed += 1 } else { open += 1 }
            }
        }
        let outcomes: Map<String, Value> = ["done", "rejected", "unknown", "not_done", "pending"].iter().map(|s| (s.to_string(), json!(count("state", s)))).collect();
        let declines: Vec<Value> = decisions
            .iter()
            .filter(|o| text(o, "decision") == Some("declined"))
            .take(DECLINES_SHOWN)
            .map(|o| json!({ "decision": format!("Decision/{}", o.id), "by": o.values.get("decided_by"), "note": o.values.get("note"), "at": o.values.get("decided_at") }))
            .collect();

        // The run: decisions a person decided, newest first, approved in a row with no write that failed.
        let decided: Vec<&&Own> = decisions.iter().filter(|o| matches!(text(o, "decision"), Some("approved" | "declined"))).collect();
        let streak: Vec<&&Own> = decided.iter().take_while(|o| text(o, "decision") == Some("approved") && !matches!(text(o, "state"), Some("rejected" | "not_done"))).copied().collect();
        let clean = streak.len() >= CLEAN_RUN;
        let current = rooms.iter().find(|r| r["action"] == action && r["ended_at"].is_null()).cloned();

        let mut run = json!({ "approved_in_a_row": streak.len(), "needed": CLEAN_RUN, "clean": clean });
        let mut suggestion = Value::Null;
        if !clean {
            let n = streak.len();
            run["why_not"] = json!(match decided.get(n) {
                Some(o) if text(o, "decision") == Some("declined") && n == 0 => "A person declined its latest.".to_string(),
                Some(o) if text(o, "decision") == Some("declined") => format!("A person approved its latest {n}, and declined the one before."),
                Some(_) if n == 0 => "Its latest was approved, but its write was refused or not done.".to_string(),
                Some(_) => format!("A person approved its latest {n}, and the one before's write was refused or not done."),
                None => format!("A person has approved {n} in a row, of the {CLEAN_RUN} a clean run needs."),
            });
        } else {
            let stake = self.stake_of(ty, name);
            let limits = self.approved_amounts(call, ty, &stake, &streak)?;
            let had = current.as_ref().map(|r| limits_of(&r["limits"]));
            let words;
            match (&stake, limits.is_empty()) {
                (Stake::Nothing, _) => {
                    // An action with no amount can only be given room once, and only within a daily limit.
                    if had.is_none() {
                        words = match most_per_day {
                            Some(n) => format!("Let it {} alone, at most {n} a day with everything else it does alone.", name.replace('_', " ")),
                            None => "It has no daily limit, so give it one before it runs this alone.".to_string(),
                        };
                        suggestion = json!({ "limits": [], "within_daily_limit": true, "says": words, "blocked": most_per_day.is_none() });
                    }
                }
                (_, true) => run["why_not"] = json!("The amounts it was approved for aren't yours to read."),
                (_, false) => {
                    // Only more than it already has.
                    let more = had.as_ref().is_none_or(|had| limits.iter().any(|(amount, currency)| !had.iter().any(|(h, c)| c == currency && h >= amount)));
                    if more {
                        let named: Vec<String> = limits.iter().map(|(a, c)| format!("{a} {c}")).collect();
                        words = format!("Let it {} alone up to {}, the most a person approved in its run.", name.replace('_', " "), named.join(" or "));
                        suggestion = json!({ "limits": limits_json(&limits), "says": words, "blocked": false });
                    }
                }
            }
            if !suggestion.is_null() {
                suggestion["decisions"] = json!(streak.iter().map(|o| format!("Decision/{}", o.id)).collect::<Vec<_>>());
            }
        }

        let mut out = json!({
            "action": action,
            "decision_count": decisions.len(),
            "approved_count": approved,
            "declined_count": declined,
            "alone_count": count("decision", "not_needed"),
            "waiting_count": count("decision", "waiting"),
            "withdrawn_count": count("decision", "withdrawn"),
            "approval_rate": share(approved, declined),
            "outcomes": outcomes,
            "effect": { "closed": closed, "open": open, "closed_rate": share(closed, open) },
            "declines": declines,
            "run": run,
            "room": current,
            "suggestion": suggestion,
        });
        if let Some(a) = self.object_type(ty).and_then(|t| t.actions.get(name)) {
            out["meaning"] = json!(a.meaning);
        }
        Ok(out)
    }

    /// The most a person approved in a run, in each currency, from what the reader may read: the action's money
    /// parameters as each decision shows them, or else its record's key amount.
    fn approved_amounts(&mut self, call: &mut Call<'_>, ty: &str, stake: &Stake, run: &[&&Own]) -> Result<Vec<(f64, String)>, Refusal> {
        let mut most: BTreeMap<String, f64> = BTreeMap::new();
        let mut note = |amount: f64, currency: String| {
            let best = most.entry(currency).or_insert(amount);
            if amount > *best {
                *best = amount;
            }
        };
        match stake {
            Stake::Nothing => {}
            Stake::Params(params) => {
                let ids: Vec<i64> = run.iter().filter_map(|o| o.id.parse().ok()).collect();
                let rows = self.rows(&format!("SELECT {} FROM sepia.runs WHERE id = ANY($1)", crate::acting::VIEW), &[&ids])?;
                for row in &rows {
                    let view = self.view_of(call, row)?;
                    for p in params {
                        if let Some((amount, currency)) = money(&view["params"][p]) {
                            note(amount, currency);
                        }
                    }
                }
            }
            Stake::Record(_) => {
                let ids: Vec<String> = run.iter().filter_map(|o| o.links.get("record").and_then(|r| r.first())).filter_map(|r| r.split_once('/').map(|(_, id)| id.to_string())).collect();
                for (value, _) in self.key_amounts(call, ty, &ids)?.into_values() {
                    if let Some((amount, currency)) = money(&value) {
                        note(amount, currency);
                    }
                }
            }
        }
        Ok(most.into_iter().map(|(currency, amount)| (amount, currency)).collect())
    }

    /// Gives an agent room on one action, from a clean run as the giver reads it, up to what that run supports.
    pub(crate) fn give_room(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = super::string_arg(args, "agent")?.to_string();
        let action = super::string_arg(args, "action")?.to_string();
        let (ty, name) = split_action(&action)?;
        let (ty, name) = (ty.to_string(), name.to_string());
        let (agent, _) = self.trusted_agent(call, &id)?;
        if let Some(refusal) = self.why_not_give_room(call.actor, &agent) {
            return Err(refusal);
        }
        if !self.object_type(&ty).is_some_and(|t| t.actions.contains_key(&name)) || !agent.clearance.covers(&self.run_need(&ty, &name)) {
            return Err(Refusal::new("unknown_action", format!("`{action}` isn't an action this agent may run."), "Give one from its record, written Type.action."));
        }
        let record = self.agent_record(call, &json!({ "agent": id, "action": action }))?;
        let entry = record["actions"].as_array().and_then(|a| a.first()).cloned().unwrap_or(Value::Null);
        let suggestion = &entry["suggestion"];
        if suggestion.is_null() {
            let why = entry["run"]["why_not"].as_str().map(str::to_string).unwrap_or_else(|| "It already has room for everything its run supports.".to_string());
            return Err(Refusal::new("no_clean_run", format!("There's no room to give it on `{action}` from its record. {why}"), format!("Room comes after {CLEAN_RUN} decisions in a row that a person approved.")));
        }
        if suggestion["blocked"] == true {
            return Err(Refusal::new("no_daily_limit", "This action declares no amount, so it only goes alone within a daily limit, and the agent has none.", "Whoever it works for sets how many it may run alone a day first."));
        }
        let supported = limits_of(&suggestion["limits"]);
        let limits = match args.get("limits").filter(|l| !l.is_null()) {
            None => supported.clone(),
            Some(given) => {
                let Some(list) = given.as_array() else {
                    return Err(Refusal::new("bad_limits", "`limits` is a list of amounts, each with its currency.", "Give it as [{\"amount\": 5000, \"currency\": \"EUR\"}], or leave it out for what's suggested."));
                };
                let mut out = Vec::new();
                for limit in list {
                    let Some((amount, currency)) = money(limit).filter(|(a, _)| *a > 0.0) else {
                        return Err(Refusal::new("bad_limits", "Each limit is an amount above 0 with its currency.", "Give it as {\"amount\": 5000, \"currency\": \"EUR\"}."));
                    };
                    match supported.iter().find(|(_, c)| *c == currency) {
                        Some((most, _)) if amount <= *most => out.push((amount, currency)),
                        Some((most, _)) => return Err(Refusal::new("above_the_record", format!("Its run supports at most {most} {currency}."), format!("Give at most {most} {currency}."))),
                        None => return Err(Refusal::new("above_the_record", format!("Nobody approved it in {currency} in its run."), "Give limits only in the currencies its run has.")),
                    }
                }
                if out.is_empty() && !supported.is_empty() {
                    return Err(Refusal::new("bad_limits", "Give at least one limit.", "Leave `limits` out for what's suggested."));
                }
                out
            }
        };
        let evidence = json!({
            "approved_in_a_row": entry["run"]["approved_in_a_row"],
            "decisions": suggestion["decisions"],
            "decision_count": entry["decision_count"],
            "approval_rate": entry["approval_rate"],
            "suggested": suggestion["limits"],
        });
        self.rows("UPDATE sepia.agent_room SET ended_by = $4, ended_at = now() WHERE agent = $1 AND object_type = $2 AND action = $3 AND ended_at IS NULL RETURNING id", &[&id, &ty, &name, &call.actor.id])?;
        let limits_value = limits_json(&limits);
        let room: i64 = self
            .rows(
                "INSERT INTO sepia.agent_room (agent, object_type, action, limits, evidence, given_by) VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
                &[&id, &ty, &name, &limits_value, &evidence, &call.actor.id],
            )?
            .first()
            .map(|r| r.get(0))
            .unwrap_or_default();
        Ok(json!({ "room": room, "agent": format!("Agent/{id}"), "action": action, "limits": limits_value, "given_by": call.actor.id }))
    }

    /// Takes an agent's room on one action away, so a person decides each one again. Whoever may manage, or the
    /// person it works for, can.
    pub(crate) fn take_room(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = super::string_arg(args, "agent")?.to_string();
        let action = super::string_arg(args, "action")?.to_string();
        let (ty, name) = split_action(&action)?;
        let (ty, name) = (ty.to_string(), name.to_string());
        let (agent, _) = self.trusted_agent(call, &id)?;
        let theirs = agent.works_for.as_deref() == Some(call.actor.id.as_str());
        if call.actor.kind != "person" || call.actor.via.is_some() || !(theirs || crate::manager::may_manage(self, call.actor)) {
            return Err(Refusal::new("not_yours", "Room is taken away by someone who may manage, or the person the agent works for.", "Ask one of them."));
        }
        let ended = self.rows(
            "UPDATE sepia.agent_room SET ended_by = $4, ended_at = now() WHERE agent = $1 AND object_type = $2 AND action = $3 AND ended_at IS NULL RETURNING id",
            &[&id, &ty, &name, &call.actor.id],
        )?;
        let Some(room) = ended.first().map(|r| r.get::<_, i64>(0)) else {
            return Err(Refusal::new("no_room", format!("It has no room on `{action}` to take away."), "Use `agent_record` to see the room it has."));
        };
        Ok(json!({ "ended": room, "agent": format!("Agent/{id}"), "action": action }))
    }

    /// The room an agent has on this run, if it has some and the run is within it. What's at stake is worked out on
    /// the full data, like an action's own `eyes` cases, and the agent only learns whether it's within.
    pub(crate) fn room_for(&mut self, actor: &Actor, target: &Target<'_>, params: &Value) -> Result<Option<i64>, Refusal> {
        if actor.kind != "agent" {
            return Ok(None);
        }
        let rows = self.rows(
            "SELECT room.id, room.limits, a.most_runs_per_day FROM sepia.agent_room room JOIN sepia.agents a ON a.id = room.agent
             WHERE room.agent = $1 AND room.object_type = $2 AND room.action = $3 AND room.ended_at IS NULL ORDER BY room.id DESC LIMIT 1",
            &[&actor.id, &target.ty, &target.name],
        )?;
        let Some(row) = rows.first() else { return Ok(None) };
        let (room, limits, most): (i64, Vec<(f64, String)>, Option<i32>) = (row.get(0), limits_of(&row.get::<_, Value>(1)), row.get(2));
        let within = |amount: f64, currency: &str| limits.iter().any(|(most, c)| c == currency && amount <= *most);
        let inside = match self.stake_of(target.ty, target.name) {
            // Without an amount, room only holds while there's a daily limit.
            Stake::Nothing => limits.is_empty() && most.is_some(),
            Stake::Params(names) => {
                let given: Vec<Option<(f64, String)>> = names.iter().filter(|p| !params[p.as_str()].is_null()).map(|p| money(&params[p.as_str()])).collect();
                !given.is_empty() && given.iter().all(|m| m.as_ref().is_some_and(|(amount, currency)| within(*amount, currency)))
            }
            Stake::Record(name) => {
                let cases: Vec<String> = limits
                    .iter()
                    .filter(|(_, c)| c.chars().all(|ch| ch.is_ascii_alphanumeric()))
                    .map(|(amount, currency)| format!("{name} <= money({amount}, '{currency}')"))
                    .collect();
                if cases.is_empty() || target.id.is_none() {
                    false
                } else {
                    let acting = Acting::new(self.compiled, &self.checker);
                    acting.holds(&mut self.client, target, &cases.join(" || ")).map_err(|p| match p {
                        Problem::Store(error) => Refusal::from(error),
                        Problem::Refused { code, message, fix, .. } => Refusal::new(&code, message, fix),
                    })?
                }
            }
        };
        Ok(inside.then_some(room))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("agent_record", Who::People, 140, agent_record_definition, |e, c, a| e.agent_record(c, a)),
    Tool::listed("give_room", Who::People, 150, give_room_definition, |e, c, a| e.give_room(c, a)),
    Tool::listed("take_room", Who::People, 160, take_room_definition, |e, c, a| e.take_room(c, a)),
];

fn agent_record_definition() -> Value {
    json!({
        "name": "agent_record",
        "description": "An agent's record on each action it proposed, as far as you may read it: how many decisions, how many a person approved or declined and the approval rate, how many it ran alone, what happened to their writes, and once done, whether the signals on the record closed since. It says how many it has had approved in a row, the room it has to act alone and every room it had, and after a clean run, the room Sepia suggests giving it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "agent": { "type": "string", "description": "The agent's name." },
                "action": { "type": "string", "description": "Only this action, as Type.action." }
            },
            "required": ["agent"]
        }
    })
}

fn give_room_definition() -> Value {
    json!({
        "name": "give_room",
        "description": "Lets an agent run one action alone, up to a limit, after a clean run on it. Only someone who may manage gives it, and not the person the agent works for. The limit can't be above what its run supports: leave `limits` out for what's suggested. It's on the agent's record, and replaces any room it had on that action.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "agent": { "type": "string" },
                "action": { "type": "string", "description": "Type.action." },
                "limits": { "type": "array", "items": { "type": "object", "properties": { "amount": { "type": "number" }, "currency": { "type": "string" } } }, "description": "The most it may run alone at, in each currency." }
            },
            "required": ["agent", "action"]
        }
    })
}

fn take_room_definition() -> Value {
    json!({
        "name": "take_room",
        "description": "Takes an agent's room on one action away, so a person decides each one again. Whoever may manage, or the person it works for, can. It stays on its record.",
        "inputSchema": {
            "type": "object",
            "properties": { "agent": { "type": "string" }, "action": { "type": "string", "description": "Type.action." } },
            "required": ["agent", "action"]
        }
    })
}
