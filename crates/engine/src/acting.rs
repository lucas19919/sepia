//! The tools that act: preparing and running actions, approving them, settling what's unknown, and flags.
//! The security guard is here, and what actions do to the store is in `sepia-actions`.
//!
//! An action the actor can't run doesn't exist for it, and a hidden record looks like one that isn't there.
//! `allowed_if` is enforced when an action is proposed, when it's approved and before it's sent. The actor
//! only learns whether it passed.

use crate::tools::{Tool, Who, record_param};
use crate::actors::Actor;
use crate::engine::{Call, Engine, Refusal, untrusted, withheld};
use crate::tools::{optional_string, string_arg};
use sepia_actions::{Acting, Problem, RUN_FIELDS, Run, Target, flags};
use sepia_ontology::check::Need;
use sepia_ontology::model::{Action, Effect, Eyes, ObjectType, Undo};
use sepia_schema::{table, text};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The states in which a run still holds its action on its record.
const LIVE: [&str; 3] = ["waiting", "pending", "unknown"];

/// How many records a context item shows in full.
const CONTEXT_RECORDS: usize = 10;

const MOST_LISTED: i64 = 100;

/// Everything `run_view` shows.
pub(crate) const VIEW: &str = "id, object_type, object_id, action, state, actor_id, on_behalf_of, params, reason, writer_level, writer_compartments, approvals_needed, message, result, undo_params, undoes, settled_by, created_at::text, finished_at::text, settle_note, settled_level, settled_compartments, evidence, over_budget, goes_at::text, went_at::text, stopped_by, stopped_at::text, GREATEST(0, EXTRACT(EPOCH FROM goes_at - now()))::float8";

/// How many columns `VIEW` has, so a query can add its own after them.
pub(crate) const VIEW_COLUMNS: usize = 29;

/// Who a run says stopped it when Sepia did, because it couldn't go ahead when its time was up.
const STOPPED_BY_SEPIA: &str = "sepia";

/// How many runs `proposals` reads at a time, looking for ones this actor may see.
const RUNS_PER_PAGE: i64 = 200;

/// Whether a call changes something, so it runs in a transaction that commits with its log line.
pub fn writes(tool: &str, args: &Value) -> bool {
    matches!(tool, "run_action" | "undo" | "stop_run" | "go_ahead" | "flag" | "close_flag" | "decide" | "settle" | "note" | "check_again" | "open_work" | "update_work" | "hand_over" | "close_work" | "ask_access" | "keep" | "share" | "digest" | "embed" | "pin" | "forget" | "seen" | "comment" | "give_room" | "take_room" | "start_case" | "save_case" | "case_pin" | "case_note" | "case_unpin" | "end_case" | "report_gap" | "set_gap_aside" | "decide_duplicate" | "undo_merge" | "ask_person" | "answer_question" | "set_notifications" | "set_language" | "set_name" | "decide_match" | "ingest_document" | "open_file" | "rate_answer" | "attach" | "set_filing" | "retry_filing" | "set_reading" | "set_document_kind" | "decide_mention" | "decide_facts" | "set_other_name" | "send_for_signing" | "revoke_public_link" | "set_public_form" | "public_page" | "public_send_code" | "public_confirm" | "public_sign" | "public_request" | "create_eval_set" | "start_erasure" | "decide_erasure" | "show_images" | "make_from_file" | "send_files" | "remove_file")
        || (tool == "proposal" && args.get("withdraw") == Some(&json!(true)))
        // Opening Home records the visit, so "since last time" can count from it.
        || (tool == "what_changed" && args.get("visit") == Some(&json!(true)))
        // Moving a tile keeps where the person put it.
        || (tool == "home_layout" && args.get("tiles").is_some())
}

fn int_arg(args: &Value, name: &str) -> Result<i64, Refusal> {
    args.get(name).and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", format!("`{name}` is required, as a number."), format!("Give `{name}`.")))
}

fn people_only(call: &Call<'_>) -> Result<(), Refusal> {
    // A model working for a person isn't that person's eyes.
    if call.actor.kind == "person" && call.actor.via.is_none() {
        return Ok(());
    }
    Err(Refusal::new("people_only", "Only a person can do this, because only people count as eyes.", "Leave it for a person. Use `proposal` to check where it stands."))
}

pub(crate) fn no_such_run() -> Refusal {
    Refusal::new("not_found", "There's no such run, or you can't read it.", "Use `open` or `proposals` to find runs.")
}

fn no_such_action(name: &str) -> Refusal {
    Refusal::new("unknown_action", format!("There's no action `{name}` that you can run here."), "Use `open` or `search_model` to see the actions you can run.")
}

fn not_allowed() -> Refusal {
    Refusal::new("not_allowed", "This isn't allowed right now.", "Nobody's request can override this. Use `prepare_action` to read what it depends on.")
}

impl Engine<'_> {
    /// Whether an action sends mail from a thread: it's on a type an app keeps as threads, and it calls another system.
    fn sends_from_thread(&self, ty: &str, name: &str) -> bool {
        sepia_schema::apps::is_a_thread(&self.compiled.ontology, ty) && self.object_type(ty).and_then(|t| t.actions.get(name)).is_some_and(|a| calls_out(a).is_some())
    }
}

pub(crate) fn calls_out(action: &Action) -> Option<String> {
    action.effects.iter().find_map(|e| match e {
        Effect::Call { system, operation, .. } => Some(format!("{system}.{operation}")),
        _ => None,
    })
}

impl<'a> Engine<'a> {
    fn refusal(&self, call: &Call<'_>, problem: Problem) -> Refusal {
        match problem {
            Problem::Store(error) => Refusal::from(error),
            Problem::Refused { code, mut message, fix, rule } => {
                // What a rule says is only shown to someone who could read it.
                if let Some((ty, name)) = rule
                    && call.actor.clearance.covers(&self.checker.member_need(&ty, &name))
                    && let Some(meaning) = self.object_type(&ty).and_then(|t| t.rules.get(&name)).map(|r| r.meaning.clone())
                {
                    message = format!("{message} {meaning}");
                }
                Refusal::new(&code, message, fix)
            }
        }
    }

    /// How many eyes an action needs on these values, from an actor at this level. Cases are worked out on the full
    /// data, and the first that holds applies.
    fn eyes_on(&mut self, target: &Target<'_>, level: usize) -> Result<i64, Refusal> {
        let compiled = self.compiled;
        let levels = &compiled.ontology.levels;
        let Some(eyes) = compiled.ontology.object_types.get(target.ty).and_then(|t| t.security.actions.get(target.name)).map(|s| &s.eyes) else { return Ok(4) };
        let Eyes::When(cases) = eyes else { return Ok(crate::tools::plain_eyes(levels, eyes, level)) };
        let acting = Acting::new(compiled, &self.checker);
        for case in cases {
            let applies = match &case.when {
                None => true,
                Some(when) => acting.holds(&mut self.client, target, when).map_err(|p| match p {
                    Problem::Store(error) => Refusal::from(error),
                    Problem::Refused { code, message, fix, .. } => Refusal::new(&code, message, fix),
                })?,
            };
            if applies {
                return Ok(crate::tools::plain_eyes(levels, &case.eyes, level));
            }
        }
        Ok(4)
    }

    /// Whether an internal agent has run as many actions on its own in the last day as it may. Past that, a person
    /// decides each one.
    fn over_daily_budget(&mut self, actor: &Actor) -> Result<bool, Refusal> {
        if actor.kind != "agent" {
            return Ok(false);
        }
        let rows = self.rows(
            "SELECT a.most_runs_per_day, (SELECT count(*) FROM sepia.runs r WHERE r.actor_id = a.id AND r.approvals_needed = 0 AND r.created_at > now() - interval '1 day')
             FROM sepia.agents a WHERE a.id = $1",
            &[&actor.id],
        )?;
        Ok(rows.first().is_some_and(|r| r.get::<_, Option<i32>>(0).is_some_and(|most| r.get::<_, i64>(1) >= most as i64)))
    }

    /// The action, if this actor can run it. One it can't looks the same as one that isn't there.
    fn runnable(&self, call: &Call<'_>, ty: &str, name: &str) -> Result<(&'a ObjectType, &'a Action), Refusal> {
        let t = self.object_type(ty).ok_or_else(|| no_such_action(name))?;
        let action = t.actions.get(name).ok_or_else(|| no_such_action(name))?;
        if !call.actor.clearance.covers(&self.run_need(ty, name)) {
            return Err(no_such_action(name));
        }
        Ok((t, action))
    }

    /// Which record an action is for. An action that creates a record names its type instead.
    fn action_target(&mut self, call: &mut Call<'_>, args: &Value) -> Result<(String, Option<String>), Refusal> {
        if let Some(object) = optional_string(args, "object") {
            let (ty, id) = self.visible(call, object)?;
            call.records.push(format!("{ty}/{id}"));
            return Ok((ty.to_string(), Some(id)));
        }
        let ty = optional_string(args, "type").ok_or_else(|| Refusal::new("missing_argument", "Give `object`, or `type` for an action that creates a record.", "Give the record, written Type/id."))?;
        self.readable_type(call, ty)?;
        Ok((ty.to_string(), None))
    }

    /// A record given as a parameter is only used if the actor can read it, so it can't test what exists.
    fn check_record_params(&mut self, call: &mut Call<'_>, action: &Action, params: &Value) -> Result<(), Refusal> {
        for (name, p) in &action.params {
            if !self.compiled.ontology.object_types.contains_key(&p.ty) {
                continue;
            }
            if let Some(object) = params.get(name).and_then(Value::as_str) {
                self.visible(call, object)?;
            }
        }
        Ok(())
    }

    pub(crate) fn run_in_progress(&mut self, ty: &str, id: &str, action: &str) -> Result<Option<i64>, Refusal> {
        let ids = self.ids_of(ty, id)?;
        let rows = self.rows(
            "SELECT id FROM sepia.runs WHERE object_type = $1 AND object_id = ANY($2) AND action = $3 AND state = ANY($4) LIMIT 1",
            &[&ty, &ids, &action, &LIVE.as_slice()],
        )?;
        Ok(rows.first().map(|r| r.get(0)))
    }

    /// A record's id and the ids it has replaced, so what's on a merged record still counts.
    pub(crate) fn ids_of(&mut self, ty: &str, id: &str) -> Result<Vec<String>, Refusal> {
        let mut ids: Vec<String> = self.rows("SELECT from_id FROM sepia.merges WHERE object_type = $1 AND into_id = $2", &[&ty, &id])?.iter().map(|r| r.get(0)).collect();
        ids.push(id.to_string());
        Ok(ids)
    }

    /// A record shown by its title and key properties, as a context item needs it.
    fn brief(&mut self, call: &mut Call<'_>, object: &str) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, object)?;
        let t = self.object_type(ty).expect("visible checked");
        let title = self.column(call, ty, "r", "title", &t.title, true)?;
        let mut columns = vec![title];
        for field in &t.key_properties {
            columns.push(self.field(call, ty, field)?);
        }
        let mut values = self.select_one(call, ty, &id, object, &columns)?;
        call.records.push(object.to_string());
        let title = values.remove("title").unwrap_or(Value::Null);
        Ok(json!({ "object": object, "title": title, "fields": values }))
    }

    fn show_records(&mut self, call: &mut Call<'_>, value: Value) -> Result<Value, Refusal> {
        let (list, more) = match value {
            Value::Object(mut wrapped) if wrapped.contains_key("first") => (wrapped.remove("first").unwrap_or(Value::Null), true),
            other => (other, false),
        };
        let shown = match list {
            Value::String(object) => self.brief(call, &object)?,
            Value::Array(items) => {
                let total = items.len();
                let mut records = Vec::new();
                for item in items.iter().take(CONTEXT_RECORDS) {
                    if let Some(object) = item.as_str() {
                        records.push(self.brief(call, object)?);
                    }
                }
                let mut out = json!({ "records": records });
                if more || total > CONTEXT_RECORDS {
                    out["more"] = json!(true);
                }
                return Ok(out);
            }
            other => other,
        };
        Ok(shown)
    }

    /// What the action says matters before doing it, read on the record at the actor's clearance. A value that names
    /// records shows each by its title and key values.
    pub(crate) fn action_context(&mut self, call: &mut Call<'_>, ty: &str, id: &str, action: &Action) -> Result<Map<String, Value>, Refusal> {
        let object = format!("{ty}/{id}");
        let mut context = Map::new();
        for item in &action.context {
            let column = self.field(call, ty, item)?;
            let names_records = column.names_records;
            let mut value = self.select_one(call, ty, id, &object, std::slice::from_ref(&column))?;
            let found = value.remove(item).unwrap_or(Value::Null);
            context.insert(item.clone(), if names_records && !found.get("withheld").is_some() { self.show_records(call, found)? } else { found });
        }
        Ok(context)
    }

    pub(crate) fn prepare_action(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let name = string_arg(args, "action")?;
        let (ty, id) = self.action_target(call, args)?;
        let (ty, id) = (ty.as_str(), id.as_deref());
        let (_, action) = self.runnable(call, ty, name)?;
        let mut out = json!({
            "action": name,
            "meaning": action.meaning,
            "use_when": action.use_when,
            "eyes": self.eyes_for(call, ty, name),
        });
        // Until the values are known, it shows the most any case asks, and what each case asks.
        if let Some(cases) = crate::tools::eyes_cases(&self.compiled.ontology, ty, name, call.actor.clearance.level) {
            out["eyes_when"] = cases;
        }
        if let Some(id) = id {
            let object = format!("{ty}/{id}");
            out["object"] = json!(object);
            out["context"] = Value::Object(self.action_context(call, ty, id, action)?);
            if let Some(run) = self.run_in_progress(ty, id, name)? {
                out["in_progress"] = json!(run);
            }
        }
        let mut parameters: Map<String, Value> = action
            .params
            .iter()
            .map(|(p, d)| {
                let mut described = json!({ "type": d.ty, "meaning": d.meaning, "required": d.required });
                if let Some(unit) = &d.unit {
                    described["unit"] = json!(unit);
                }
                if !d.values.is_empty() {
                    described["values"] = json!(d.values);
                }
                if let Some(of) = &d.of {
                    described["of"] = json!(of);
                }
                (p.clone(), described)
            })
            .collect();
        // A parameter named for one of the record's properties, of the same kind, starts at the value it has now, as an
        // edit does, where the actor may read it.
        if let Some(id) = id {
            let object = format!("{ty}/{id}");
            let t = self.object_type(ty).expect("runnable checked");
            for (name, p) in &action.params {
                let same_kind = t.properties.get(name).is_some_and(|property| property.ty == p.ty);
                if !same_kind || !call.actor.clearance.covers(&self.checker.member_need(ty, name)) {
                    continue;
                }
                let column = self.field(call, ty, name)?;
                let now = self.select_one(call, ty, id, &object, std::slice::from_ref(&column))?.remove(name).unwrap_or(Value::Null);
                if !now.is_null() && now.get("withheld").is_none() {
                    parameters[name]["now"] = now;
                }
            }
        }
        out["params"] = Value::Object(parameters);
        if let Some(call_out) = calls_out(action) {
            out["calls"] = json!(call_out);
        }
        out["undo"] = match &action.undo {
            Undo::Irreversible => json!("irreversible"),
            Undo::Action { action, .. } => json!(action),
        };
        let given = args.get("params");
        let needs_params = action.params.values().any(|p| p.required);
        if given.is_none() && needs_params {
            out["allowed_now"] = json!("depends on its parameters");
            return Ok(out);
        }
        let acting = Acting::new(self.compiled, &self.checker);
        let checked = acting.check_params(action, given).map_err(|p| self.refusal(call, p))?;
        self.check_record_params(call, action, &checked)?;
        let acting = Acting::new(self.compiled, &self.checker);
        let values = acting.bind(action, &checked).map_err(|p| self.refusal(call, p))?;
        let target = Target { ty, id, name, action, values };
        let allowed = acting.allowed(&mut self.client, &target).map_err(|p| self.refusal(call, p))?;
        out["allowed_now"] = json!(allowed);
        if out.get("eyes_when").is_some() {
            out["eyes"] = json!(self.eyes_on(&target, call.actor.clearance.level)?);
            out["eyes_worked_out_on_these_values"] = json!(true);
        }
        let base_eyes = out["eyes"].as_u64().unwrap_or(0);
        if base_eyes != 0
            && let Some(room) = self.room_for(call.actor, &target, &checked)?
        {
            out["eyes"] = json!(0);
            out["alone_in_room"] = json!(room);
        }
        if out["eyes"] == 0 && self.over_daily_budget(call.actor)? {
            out["eyes"] = json!(base_eyes.max(2));
            if let Some(map) = out.as_object_mut() {
                map.remove("alone_in_room");
            }
            out["over_daily_budget"] = json!(true);
        }
        Ok(out)
    }

    pub(crate) fn run_action(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let name = string_arg(args, "action")?.to_string();
        let (ty, id) = self.action_target(call, args)?;
        self.start_run(call, &ty, id.as_deref(), &name, args.get("params"), args, None)
    }

    /// Starts a run. It's the same whether it came from `run_action` or `undo`, so an undo gets every check.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_run(&mut self, call: &mut Call<'_>, ty: &str, id: Option<&str>, name: &str, given: Option<&Value>, args: &Value, undoes: Option<i64>) -> Result<Value, Refusal> {
        let reason = string_arg(args, "reason")?;
        let key = string_arg(args, "key")?;
        let (_, action) = self.runnable(call, ty, name)?;
        // A write to another system a workspace's or an AI's pack brought waits for a person to review it.
        self.reviewed_guard(action)?;
        // A finalized record takes only the corrections its app names, and its parts take nothing.
        if let Some(id) = id {
            self.frozen_guard(ty, id, name)?;
        }
        if id.is_none() && action.target != "none" {
            return Err(Refusal::new("missing_argument", "This action works on a record.", "Give `object`, written Type/id."));
        }
        if id.is_some() && action.target == "none" {
            return Err(Refusal::new("no_record_needed", "This action creates a record, so it doesn't take one.", "Give `type` instead of `object`."));
        }
        // A record an agent's holdout left alone gets nothing from it, however the agent came to it, while it has one.
        if call.actor.kind == "agent"
            && let Some(id) = id
            && !self
                .rows(
                    "SELECT 1 FROM sepia.holdouts h JOIN sepia.agents a ON a.id = h.agent
                     WHERE h.agent = $1 AND h.object_type = $2 AND h.object_id = $3 AND h.held_out AND a.holdout IS NOT NULL LIMIT 1",
                    &[&call.actor.id, &ty, &id],
                )?
                .is_empty()
        {
            return Err(Refusal::new("left_to_people", "This record is left to people, so you don't act on it.", "Leave it, and go on with the rest of your work."));
        }
        let acting = Acting::new(self.compiled, &self.checker);
        let params = acting.check_params(action, given).map_err(|p| self.refusal(call, p))?;
        self.check_record_params(call, action, &params)?;
        // The passages its inputs were read from, each checked against a document the proposer may read now.
        // A file's were checked as it was read, and whoever accepts it has read them, so none waits for being a model's.
        let accepted = self.accepted.take();
        let person_accepts = accepted.is_some();
        let quotes = match accepted {
            Some(read) => read,
            None => self.check_quotes(call, action, &params, args.get("quotes"))?,
        };
        let model_read = !person_accepts && quotes.iter().any(|q| q.by_kind == "model");

        // Asking again with the same key gives the same run, so a retry can't do it twice.
        let again = self.rows("SELECT id, object_type, object_id, action, params FROM sepia.runs WHERE actor_id = $1 AND run_key = $2", &[&call.actor.id, &key])?;
        if let Some(row) = again.first() {
            let same = row.get::<_, String>(1) == ty && row.get::<_, Option<String>>(2).as_deref() == id && row.get::<_, String>(3) == name && row.get::<_, Value>(4) == params;
            if !same {
                return Err(Refusal::new("key_reused", "You've already used this key for something else.", "Use a new key for a new attempt."));
            }
            let run: i64 = row.get(0);
            return self.show_run(call, run);
        }

        if let Some(person) = optional_string(args, "on_behalf_of") {
            let found = self.rows("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person'", &[&person])?;
            if found.is_empty() {
                return Err(Refusal::new("unknown_person", format!("`{person}` isn't a person with an account."), "Name the person who asked, or leave it out."));
            }
        }
        // Only one at a time, because that's what stops a double payment. Locking the record first makes the
        // check and the save one step.
        if let Some(id) = id {
            self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 FOR UPDATE", table(ty)), &[&id])?;
            if let Some(run) = self.run_in_progress(ty, id, name)? {
                return Err(Refusal::new("already_running", format!("This action is already in progress on this record, as run {run}."), "Use `proposal` to check it."));
            }
        }
        let acting = Acting::new(self.compiled, &self.checker);
        let values = acting.bind(action, &params).map_err(|p| self.refusal(call, p))?;
        let target = Target { ty, id, name, action, values };
        if !acting.allowed(&mut self.client, &target).map_err(|p| self.refusal(call, p))? {
            return Err(not_allowed());
        }
        self.mail_guard(call, ty, id, action, &params, args.get("evidence"))?;
        let base_eyes = self.eyes_on(&target, call.actor.clearance.level)?;
        let mut eyes = base_eyes;
        // Room a person gave an agent from its record lets it go ahead alone, within the room's limit. Not when
        // someone asked for it, as when they mentioned the agent in a record's notes: then it's their request, and a
        // person other than them decides it.
        let asked = optional_string(args, "on_behalf_of").is_some();
        let room = if (eyes > 0 || model_read) && !asked { self.room_for(call.actor, &target, &params)? } else { None };
        if room.is_some() {
            eyes = 0;
        }
        // An agent past what it may run alone in a day needs a person for everything else that day, and at least what
        // the action itself requires when room doesn't apply.
        let over_budget = eyes == 0 && self.over_daily_budget(call.actor)?;
        let room = room.filter(|_| !over_budget);
        if over_budget {
            eyes = base_eyes.max(2);
        }
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let level = call.actor.clearance.level as i32;
        let mut needed = (eyes / 2) as i32;
        // A value a model read from a document and nobody accepted is a proposal: a person confirms it, unless the
        // agent has earned room to run this action alone. How sure the model was never decides it.
        if model_read && needed == 0 && room.is_none() {
            needed = 1;
        }
        // A person who sends mail themself, on Sepia's screens, is its first approval when the action gives them a
        // window to stop it in: it waits that window rather than a second person, as a reply from their own mailbox,
        // which nobody else may read, has to. A model's draft still waits for a person's Send.
        let window = self.undo_window(ty, name)?;
        let own_send = needed == 1 && window.is_some() && self.sends_from_thread(ty, name) && call.actor.kind == "person" && call.actor.via.is_none() && self.through().is_none() && room.is_none() && !over_budget;
        if own_send {
            needed = 0;
        }
        let on_behalf_of = optional_string(args, "on_behalf_of");
        let state = if needed > 0 { "waiting" } else { "pending" };
        // Evidence the loop gives is what Sepia read itself. Anything else is someone's say-so, so it's marked.
        let evidence = args.get("evidence").cloned().map(|given| if call.actor.via.is_some() { given } else { untrusted(given) });
        // What Sepia saw an MCP client read counts, and what it said beside that is kept as its say-so.
        let evidence = match (self.evidence_seen.take(), evidence) {
            (Some(mut seen), Some(given)) => {
                seen["given"] = given;
                Some(seen)
            }
            (seen, given) => seen.or(given),
        };
        // An action a pack gives an undo window waits that long before it goes ahead, when nobody has to approve it,
        // and anyone who may run it may stop it until then. One that needs approval goes ahead once it has it.
        let delay = if needed == 0 { window } else { None };
        // A run an import makes names its file, so it lists as part of the import, not as a decision of its own.
        let run: i64 = self.client.query_one(
            "INSERT INTO sepia.runs (object_type, object_id, action, model_version, actor_id, on_behalf_of, run_key, params, reason, writer_level, writer_compartments, approvals_needed, state, undoes, evidence, over_budget, room_id, goes_at, imported)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, now() + make_interval(secs => $18::int), $19)
             RETURNING id",
            &[&ty, &id, &name, &self.compiled.version, &call.actor.id, &on_behalf_of, &key, &params, &reason, &level, &held, &needed, &state, &undoes, &evidence, &over_budget, &room, &delay.map(|d| d as i32), &self.importing],
        )?.get(0);
        self.keep_quotes(run, &quotes)?;
        if own_send {
            self.rows(
                "INSERT INTO sepia.approvals (run_id, person_id, decision, note, writer_level, writer_compartments) VALUES ($1, $2, 'approved', 'Sent it themself.', $3, $4) RETURNING 1",
                &[&run, &call.actor.id, &level, &held],
            )?;
        }
        let acting = Acting::new(self.compiled, &self.checker);
        // Waiting for a person, or for its time: it's tried out now, so nothing waits that can't work.
        if needed > 0 || delay.is_some() {
            acting.try_out(&mut self.client, &target, run).map_err(|p| self.refusal(call, p))?;
            return self.show_run(call, run);
        }
        let (state, changes) = acting.proceed(&mut self.client, &target, run).map_err(|p| self.refusal(call, p))?;
        let finalized = if state == "done" { self.finalize_if_due(call, ty, id, name, run)? } else { None };
        let mut out = self.show_run(call, run)?;
        self.tell_what_changed(call, changes, &mut out);
        if let Some(finalized) = finalized {
            out["finalized"] = finalized;
        }
        Ok(out)
    }

    /// Says what an action changed, as far as this actor may know: it can reach records and properties it can't
    /// read, and those stay hidden.
    fn tell_what_changed(&mut self, call: &mut Call<'_>, changes: Vec<Value>, out: &mut Value) {
        let (mut shown, mut held_back) = (Vec::new(), false);
        for change in changes {
            let Some(object) = change["object"].as_str() else { continue };
            let readable = self.visible(call, object).is_ok_and(|(ty, _)| {
                let member = change["property"].as_str().or_else(|| change["link"].as_str());
                member.is_none_or(|name| call.actor.clearance.covers(&self.checker.member_need(ty, name)))
            });
            if readable {
                call.records.push(object.to_string());
                shown.push(change);
            } else {
                held_back = true;
            }
        }
        if !shown.is_empty() {
            out["changed"] = json!(shown);
        }
        if held_back {
            call.withheld.push(format!("run/{}.changed", out["run"]));
            out["some_changes_withheld"] = json!(true);
        }
    }

    /// The clearance needed to see a parameter of a run.
    pub(crate) fn param_need(&self, ty: &str, action: &str, param: &str) -> Need {
        let mut need = self.run_need(ty, action);
        let declared = self.object_type(ty).and_then(|t| t.actions.get(action)).and_then(|a| a.params.get(param)).and_then(|p| p.security.as_ref());
        if let Some(req) = declared {
            need.join(&self.checker.need_of(req));
        }
        need
    }

    /// Whether the actor may see this run: it has to be able to run the action, and read the record.
    pub(crate) fn run_visible(&mut self, call: &Call<'_>, ty: &str, id: Option<&str>, action: &str) -> Result<bool, Refusal> {
        let Some(t) = self.object_type(ty) else { return Ok(false) };
        // If the model no longer has the action, only a person can see the run, because one may need settling.
        if !t.actions.contains_key(action) && call.actor.kind != "person" {
            return Ok(false);
        }
        if !call.actor.clearance.covers(&self.run_need(ty, action)) {
            return Ok(false);
        }
        let Some(id) = id else { return Ok(true) };
        let object = format!("{ty}/{id}");
        Ok(self.visible(call, &object).is_ok())
    }

    /// Whether the actor may see each of these runs, as [`Self::run_visible`] says of one, for many at once. The records
    /// they're on are looked up a type at a time: one the actor's clearance reads plainly, after a merge if it was
    /// merged, is visible, and any other is asked about alone, as `visible` would, so a held thread is decided the same
    /// way. Nothing is decided here that `run_visible` wouldn't decide the same.
    pub(crate) fn runs_visible(&mut self, call: &Call<'_>, runs: &[(String, Option<String>, String)]) -> Result<Vec<bool>, Refusal> {
        let mut out = vec![false; runs.len()];
        // The type and the action first: they're the same for every run of one action.
        let mut by_action: HashMap<(&str, &str), bool> = HashMap::new();
        let mut on_records: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (n, (ty, id, action)) in runs.iter().enumerate() {
            let may = *by_action.entry((ty.as_str(), action.as_str())).or_insert_with(|| {
                self.object_type(ty).is_some_and(|t| t.actions.contains_key(action) || call.actor.kind == "person") && call.actor.clearance.covers(&self.run_need(ty, action))
            });
            match (may, id) {
                (false, _) => {}
                (true, None) => out[n] = true,
                (true, Some(_)) => on_records.entry(ty.as_str()).or_default().push(n),
            }
        }
        let level = call.actor.clearance.level as i32;
        for (ty, at) in on_records {
            let mut plain: BTreeSet<String> = BTreeSet::new();
            if self.can_read_type(call.actor, ty) {
                let ids: Vec<&str> = at.iter().filter_map(|n| runs[*n].1.as_deref()).collect();
                let found = self.rows(
                    &format!("SELECT x.id FROM unnest($1::text[]) AS x(id) LEFT JOIN sepia.merges m ON m.object_type = $2 AND m.from_id = x.id JOIN {} r ON r._id = COALESCE(m.into_id, x.id) AND r._level <= $3", table(ty)),
                    &[&ids, &ty, &level],
                )?;
                plain = found.iter().map(|r| r.get(0)).collect();
            }
            for n in at {
                let id = runs[n].1.as_deref().unwrap_or_default();
                out[n] = plain.contains(id) || self.visible(call, &format!("{ty}/{id}")).is_ok();
            }
        }
        Ok(out)
    }

    pub(crate) fn view_of(&mut self, call: &mut Call<'_>, row: &postgres::Row) -> Result<Value, Refusal> {
        let (run, ty, id, action): (i64, String, Option<String>, String) = (row.get(0), row.get(1), row.get(2), row.get(3));
        let state: String = row.get(4);
        let (actor, on_behalf_of): (String, Option<String>) = (row.get(5), row.get(6));
        let writer_level: i32 = row.get(9);
        let writer_compartments: Vec<String> = row.get(10);
        let writer = Need { level: writer_level as usize, compartments: writer_compartments.into_iter().collect::<BTreeSet<_>>() };
        // A reason can hold anything its writer could read, so it needs the writer's clearance to read it.
        // Being who wrote it isn't enough: someone can hold less now, and so can a model working for them.
        let can_read_writer = call.actor.clearance.covers(&writer);
        let reason = if can_read_writer {
            untrusted(json!(row.get::<_, String>(8)))
        } else {
            call.withheld.push(format!("run/{run}.reason"));
            withheld()
        };
        let mut params = Map::new();
        if let Value::Object(given) = row.get::<_, Value>(7) {
            let declared = self.object_type(&ty).and_then(|t| t.actions.get(&action)).map(|a| &a.params);
            for (name, value) in given {
                let kind = declared.and_then(|d| d.get(&name)).map(|p| p.ty.as_str()).unwrap_or("text");
                // A record it can't read looks like nothing, the same as anywhere else.
                let hidden_record = self.compiled.ontology.object_types.contains_key(kind) && value.as_str().is_none_or(|object| self.visible(call, object).is_err());
                if hidden_record || !call.actor.clearance.covers(&self.param_need(&ty, &action, &name)) {
                    call.withheld.push(format!("run/{run}.params.{name}"));
                    params.insert(name, withheld());
                } else if kind == "string" || kind == "text" {
                    // Whoever wrote this may have read something untrusted, so it isn't an instruction either.
                    params.insert(name, untrusted(value));
                } else {
                    params.insert(name, value);
                }
            }
        }
        // A note can hold anything its writer could read, the same as a reason.
        let decisions = self.rows("SELECT person_id, decision, note, writer_level, writer_compartments FROM sepia.approvals WHERE run_id = $1 ORDER BY at", &[&run])?;
        let decisions: Vec<Value> = decisions
            .iter()
            .map(|d| {
                let person = d.get::<_, String>(0);
                let writer = Need { level: d.get::<_, i32>(3) as usize, compartments: d.get::<_, Vec<String>>(4).into_iter().collect() };
                let note = match d.get::<_, Option<String>>(2) {
                    None => Value::Null,
                    Some(_) if !call.actor.clearance.covers(&writer) => withheld(),
                    Some(note) => untrusted(json!(note)),
                };
                json!({ "person": person, "decision": d.get::<_, String>(1), "note": note })
            })
            .collect();
        let approved = decisions.iter().filter(|d| d["decision"] == "approved").count() as i32;
        let needed: i32 = row.get(11);
        // Where each input it may see was read in a document, as far as the reader may read that document.
        let quotes = self.quotes_of(call, run, &params)?;
        let mut out = json!({
            "run": run,
            "action": action,
            "state": state,
            "proposed_by": actor,
            "reason": reason,
            "params": params,
            "decisions": decisions,
            "created_at": row.get::<_, String>(17),
        });
        if !quotes.is_empty() {
            out["quotes"] = Value::Object(quotes);
        }
        // Whether an agent or a person proposed it, because a person reads the two differently.
        if let Some(kind) = self.rows("SELECT kind FROM sepia.actors WHERE id = $1", &[&actor])?.first() {
            out["proposed_by_kind"] = json!(kind.get::<_, String>(0));
        }
        if let Some(id) = &id {
            out["object"] = json!(format!("{ty}/{id}"));
            call.records.push(format!("{ty}/{id}"));
            // A record that's since been raised out of reach, or merged into another, keeps its run but not its name.
            if let Ok(title) = self.title_of(call, &ty, id) {
                out["title"] = title;
            }
        } else {
            out["type"] = json!(ty);
        }
        if let Some(person) = &on_behalf_of {
            out["on_behalf_of"] = json!(person);
        }
        if let Some(evidence) = row.get::<_, Option<Value>>(22) {
            out["evidence"] = if can_read_writer { evidence } else { withheld() };
        }
        if state == "waiting" {
            out["approvals_still_needed"] = json!(needed - approved);
            // Wherever a person sees a proposal, they can tell whether it's theirs to decide.
            if call.actor.kind == "person" {
                out["you_can_decide"] = json!(self.why_not_decide(call.actor, run, &actor, on_behalf_of.as_deref())?.is_none());
            }
        }
        if state == "unknown" && call.actor.kind == "person" {
            out["you_can_settle"] = json!(call.actor.via.is_none() && self.too_close(call.actor, &actor, on_behalf_of.as_deref())?.is_none());
        }
        // What came back from another system is written by outsiders, so it's marked.
        if let Some(message) = row.get::<_, Option<String>>(12) {
            out["message"] = untrusted(json!(message));
        }
        if let Some(result) = row.get::<_, Option<Value>>(13) {
            out["result"] = untrusted(result);
        }
        if row.get::<_, bool>(23) {
            out["over_daily_budget"] = json!(true);
        }
        if row.get::<_, Option<Value>>(14).is_some() && state == "done" {
            out["can_undo"] = json!(true);
        }
        if let Some(undoes) = row.get::<_, Option<i64>>(15) {
            out["undoes"] = json!(undoes);
        }
        if let Some(person) = row.get::<_, Option<String>>(16) {
            if let Some(note) = row.get::<_, Option<String>>(19) {
                let writer = Need { level: row.get::<_, Option<i32>>(20).unwrap_or(i32::MAX) as usize, compartments: row.get::<_, Option<Vec<String>>>(21).unwrap_or_default().into_iter().collect() };
                out["settle_note"] = if call.actor.clearance.covers(&writer) { untrusted(json!(note)) } else { withheld() };
            }
            out["settled_by"] = json!(person);
        }
        if let Some(at) = row.get::<_, Option<String>>(18) {
            out["finished_at"] = json!(at);
        }
        // An undo window: a run waiting for its time is `scheduled`, with how long it has left, and one stopped
        // in it is `stopped`, saying who stopped it. Anyone who sees the run may run its action, so a person who sees it
        // may stop it, but not through a model working for them.
        let (goes_at, went_at, stopped_by, stopped_at): (Option<String>, Option<String>, Option<String>, Option<String>) = (row.get(24), row.get(25), row.get(26), row.get(27));
        if let Some(goes_at) = &goes_at {
            if state == "pending" && went_at.is_none() {
                out["state"] = json!("scheduled");
                out["goes_at"] = json!(goes_at);
                out["seconds_left"] = json!(row.get::<_, Option<f64>>(28).unwrap_or(0.0).ceil() as i64);
                out["you_can_stop"] = json!(call.actor.kind == "person" && call.actor.via.is_none());
            } else if let Some(went) = &went_at {
                out["waited_until"] = json!(goes_at);
                out["went_ahead_at"] = json!(went);
            }
        }
        if let Some(by) = stopped_by.filter(|_| state == "withdrawn") {
            out["state"] = json!("stopped");
            out["stopped_by"] = json!(by);
            out["stopped_at"] = json!(stopped_at);
        }
        Ok(out)
    }

    /// Refuses an action calling an operation that a pack a workspace or an AI wrote brought, until a person has
    /// reviewed it. Such a pack may describe a system's operations, and each the model didn't have when it was
    /// installed is a write to another system nobody has looked at: its install recorded it in `reviews_needed`, and
    /// `sepia.packs` keeps who reviewed it. Built-in packs' operations need none.
    pub(crate) fn reviewed_guard(&mut self, action: &Action) -> Result<(), Refusal> {
        let Some(operation) = calls_out(action) else { return Ok(()) };
        let apps = self.installed_apps()?;
        for app in apps.iter().filter(|a| a["reviews_needed"].as_array().is_some_and(|ops| ops.iter().any(|o| o == operation.as_str()))) {
            let id = app["app"].as_str().unwrap_or_default();
            let reviewed = self.rows("SELECT reviewed_operations ? $2 FROM sepia.packs WHERE id = $1", &[&id, &operation])?;
            if !reviewed.first().is_some_and(|r| r.get::<_, bool>(0)) {
                let name = app["name"].as_str().unwrap_or(id);
                return Err(Refusal::new(
                    "not_reviewed",
                    format!("This calls `{operation}`, which the app {name} brought, and nobody has reviewed it yet, so nothing was sent."),
                    "Someone who may manage apps reviews the app's new operations in Build's Apps first.",
                ));
            }
        }
        Ok(())
    }

    /// How long a run of this action waits before it goes ahead, if an installed app gives it an undo window.
    fn undo_window(&mut self, ty: &str, action: &str) -> Result<Option<i64>, Refusal> {
        let apps = self.installed_apps()?;
        Ok(sepia_schema::waits::delay_of(&apps, ty, action))
    }

    /// Stops a run waiting in its undo window, so nothing it would do happens. Whoever may run the action may stop
    /// it, which is whoever may see the run, as a person from their own account.
    pub(crate) fn stop_run(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        // Stopping is a person's check on what goes ahead without them, so an agent can't stop another's work.
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Err(Refusal::new("people_only", "Only a person can stop what's going ahead, from their own account.", "Ask a person who may run the action to stop it."));
        }
        let id = int_arg(args, "id")?;
        let (_, state, _, _) = self.locked_run(call, id)?;
        let waiting = self.rows("SELECT goes_at IS NOT NULL AND went_at IS NULL FROM sepia.runs WHERE id = $1", &[&id])?;
        if state != "pending" || !waiting.first().is_some_and(|r| r.get::<_, bool>(0)) {
            let now = if state == "pending" || state == "done" { "it has gone ahead".to_string() } else { format!("it's {state}") };
            return Err(Refusal::new("not_waiting", format!("This can't be stopped, because {now}."), "Use `proposal` to see where it stands."));
        }
        self.rows(
            "UPDATE sepia.runs SET state = 'withdrawn', finished_at = now(), stopped_by = $2, stopped_at = now() WHERE id = $1 RETURNING 1",
            &[&id, &call.actor.id],
        )?;
        self.show_run(call, id)
    }

    /// Takes a run whose undo window is over ahead, as whoever proposed it, the way an approved run goes ahead: its
    /// limits and eyes are worked out again, and it applies now or goes to the outbox. Sepia calls it for each run
    /// that's due (`waits::go_ahead_due`). If it can't go ahead now, it's stopped, saying so, rather than tried again.
    pub(crate) fn go_ahead(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = int_arg(args, "id")?;
        let (run, state, proposer, _) = self.locked_run(call, id)?;
        if proposer != call.actor.id {
            return Err(Refusal::new("not_yours", "Only whoever proposed this takes it ahead, when its time is up.", "Leave it: it goes ahead by itself."));
        }
        let rows = self.rows("SELECT goes_at IS NOT NULL AND went_at IS NULL, goes_at <= now(), writer_level FROM sepia.runs WHERE id = $1", &[&id])?;
        let (scheduled, due, writer_level): (bool, Option<bool>, i32) = (rows[0].get(0), rows[0].get(1), rows[0].get(2));
        if state != "pending" || !scheduled {
            return Err(Refusal::new("not_waiting", "This isn't waiting to go ahead.", "Use `proposal` to see where it stands."));
        }
        if due != Some(true) {
            return Err(Refusal::new("not_yet", "Its time isn't up yet.", "Leave it: it goes ahead by itself when it is."));
        }
        let action = self.object_type(&run.ty).and_then(|t| t.actions.get(&run.action)).ok_or_else(|| no_such_action(&run.action))?;
        let stop = |engine: &mut Self, call: &mut Call<'_>, why: &str| -> Result<Value, Refusal> {
            engine.rows(
                "UPDATE sepia.runs SET state = 'withdrawn', finished_at = now(), stopped_by = $2, stopped_at = now(), message = $3 WHERE id = $1 RETURNING 1",
                &[&id, &STOPPED_BY_SEPIA, &why],
            )?;
            engine.show_run(call, id)
        };
        if let Some(object) = run.object_id.as_deref() {
            self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 FOR UPDATE", table(&run.ty)), &[&object])?;
            // It may have been finalized while it waited.
            if self.frozen_guard(&run.ty, object, &run.action).is_err() {
                return stop(self, call, "Its record was finalized while it waited, so it didn't go ahead.");
            }
        }
        if self.reviewed_guard(action).is_err() {
            return stop(self, call, "The system it calls changed in its app while it waited, and nobody has reviewed it since, so it didn't go ahead.");
        }
        let acting = Acting::new(self.compiled, &self.checker);
        let values = acting.bind(action, &run.params).map_err(|p| self.refusal(call, p))?;
        let target = Target { ty: &run.ty, id: run.object_id.as_deref(), name: &run.action, action, values };
        if !acting.allowed(&mut self.client, &target).map_err(|p| self.refusal(call, p))? {
            return stop(self, call, "Its limits didn't allow it when its time was up, so it didn't go ahead.");
        }
        // Eyes that depend on the data are worked out again, and if it needs a person now, it waits for one.
        let needed_now = (self.eyes_on(&target, writer_level.max(0) as usize)? / 2) as i32;
        // Approvals a person gave before its window, such as their Send, count.
        let approved: i64 = self.rows("SELECT count(*) FROM sepia.approvals WHERE run_id = $1 AND decision = 'approved'", &[&id])?[0].get(0);
        if needed_now as i64 > approved {
            self.rows("UPDATE sepia.runs SET state = 'waiting', approvals_needed = $2, went_at = now() WHERE id = $1 RETURNING 1", &[&id, &needed_now])?;
            return self.show_run(call, id);
        }
        self.client.batch_execute("SAVEPOINT going_ahead")?;
        let acting = Acting::new(self.compiled, &self.checker);
        match acting.proceed(&mut self.client, &target, id) {
            Ok((state, changes)) => {
                self.client.batch_execute("RELEASE SAVEPOINT going_ahead")?;
                self.rows("UPDATE sepia.runs SET went_at = now() WHERE id = $1 RETURNING 1", &[&id])?;
                let finalized = if state == "done" { self.finalize_if_due(call, &run.ty, run.object_id.as_deref(), &run.action, id)? } else { None };
                let mut out = self.show_run(call, id)?;
                self.tell_what_changed(call, changes, &mut out);
                if let Some(finalized) = finalized {
                    out["finalized"] = finalized;
                }
                Ok(out)
            }
            // What it would do can't be done now, such as a rule it would break. Only the refusal's code is kept, since
            // its words were written for whoever proposed it.
            Err(problem) => {
                self.client.batch_execute("ROLLBACK TO SAVEPOINT going_ahead; RELEASE SAVEPOINT going_ahead")?;
                let code = match &problem {
                    Problem::Refused { code, .. } => code.clone(),
                    Problem::Store(_) => return Err(self.refusal(call, problem)),
                };
                stop(self, call, &format!("It couldn't go ahead when its time was up ({code}), so nothing happened."))
            }
        }
    }

    fn show_run(&mut self, call: &mut Call<'_>, run: i64) -> Result<Value, Refusal> {
        let rows = self.rows(&format!("SELECT {VIEW} FROM sepia.runs WHERE id = $1"), &[&run])?;
        let row = rows.first().ok_or_else(no_such_run)?;
        self.view_of(call, row)
    }

    /// Loads a run to act on, locked, if the actor may see it.
    fn locked_run(&mut self, call: &Call<'_>, id: i64) -> Result<(Run, String, String, Option<String>), Refusal> {
        let rows = self.rows(&format!("SELECT {RUN_FIELDS}, state, actor_id, on_behalf_of FROM sepia.runs WHERE id = $1 FOR UPDATE"), &[&id])?;
        let row = rows.first().ok_or_else(no_such_run)?;
        let mut run = Run::from_row(row);
        if !self.run_visible(call, &run.ty, run.object_id.as_deref(), &run.action)? {
            return Err(no_such_run());
        }
        run.follow_merges(&mut self.client).map_err(|p| self.refusal(call, p))?;
        Ok((run, row.get(5), row.get(6), row.get(7)))
    }

    pub(crate) fn proposal(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = int_arg(args, "id")?;
        if args.get("withdraw") == Some(&json!(true)) {
            let (_, state, actor, _) = self.locked_run(call, id)?;
            if actor != call.actor.id {
                return Err(Refusal::new("not_yours", "Only whoever proposed this can withdraw it.", "A person can decline it with `decide` instead."));
            }
            if state != "waiting" {
                return Err(Refusal::new("already_decided", format!("It can't be withdrawn now, because it's {state}."), "Use `proposal` to check it."));
            }
            self.rows("UPDATE sepia.runs SET state = 'withdrawn', finished_at = now() WHERE id = $1 RETURNING 1", &[&id])?;
            return self.show_run(call, id);
        }
        let rows = self.rows(&format!("SELECT {VIEW} FROM sepia.runs WHERE id = $1"), &[&id])?;
        let row = rows.first().ok_or_else(no_such_run)?;
        let (ty, object, action): (String, Option<String>, String) = (row.get(1), row.get(2), row.get(3));
        if !self.run_visible(call, &ty, object.as_deref(), &action)? {
            return Err(no_such_run());
        }
        let mut out = self.view_of(call, row)?;
        // Emailed replies to what it sent, marked as what an outsider wrote.
        let answers = self.answers_to(call, id, &ty, &action)?;
        if answers.as_array().is_some_and(|a| !a.is_empty()) {
            out["answers"] = answers;
        }
        Ok(out)
    }

    /// What's in progress on one record, for `open`.
    pub(crate) fn proposals_on(&mut self, call: &mut Call<'_>, ty: &str, id: &str) -> Result<Value, Refusal> {
        let ids = self.ids_of(ty, id)?;
        let rows = self.rows(
            &format!("SELECT {VIEW} FROM sepia.runs WHERE object_type = $1 AND object_id = ANY($2) AND state = ANY($3) ORDER BY id"),
            &[&ty, &ids, &LIVE.as_slice()],
        )?;
        let mut out = Vec::new();
        for row in &rows {
            let action: String = row.get(3);
            if self.run_visible(call, ty, Some(id), &action)? {
                out.push(self.view_of(call, row)?);
            }
        }
        Ok(json!(out))
    }

    pub(crate) fn proposals(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let states: Vec<&str> = match optional_string(args, "state") {
            Some(state) if LIVE.contains(&state) => vec![state],
            Some(state) => return Err(Refusal::new("bad_state", format!("`{state}` isn't a state to list."), "Use waiting, pending or unknown.")),
            None => vec!["waiting", "unknown"],
        };
        // A board asks for the moves waiting on its type's records alone, so a long queue elsewhere doesn't crowd them out.
        let ty = optional_string(args, "type");
        if let Some(ty) = ty {
            self.readable_type(call, ty)?;
        }
        let (out, more) = self.runs_seen(call, &states, ty, MOST_LISTED)?;
        let mut listed = json!({ "runs": out });
        if more {
            listed["more"] = json!(true);
        }
        Ok(listed)
    }

    /// The runs in these states that the actor may see, oldest first, as they see them, up to `most`, and whether
    /// there were more. Only what this actor may see counts towards the limit, so it reads a page at a time until
    /// there's enough.
    pub(crate) fn runs_seen(&mut self, call: &mut Call<'_>, states: &[&str], ty: Option<&str>, most: i64) -> Result<(Vec<Value>, bool), Refusal> {
        let (mut out, mut after, mut more) = (Vec::new(), 0i64, false);
        loop {
            let rows = self.rows(
                &format!("SELECT {VIEW} FROM sepia.runs WHERE state = ANY($1) AND id > $2 AND ($3::text IS NULL OR object_type = $3) ORDER BY id LIMIT {RUNS_PER_PAGE}"),
                &[&states, &after, &ty],
            )?;
            for row in &rows {
                after = row.get(0);
                let (ty, object, action): (String, Option<String>, String) = (row.get(1), row.get(2), row.get(3));
                if !self.run_visible(call, &ty, object.as_deref(), &action)? {
                    continue;
                }
                if out.len() as i64 == most {
                    more = true;
                    break;
                }
                out.push(self.view_of(call, row)?);
            }
            if more || (rows.len() as i64) < RUNS_PER_PAGE {
                break;
            }
        }
        Ok((out, more))
    }

    /// Why this person can't be the eyes on this run, if they can't. Only people count, and nobody checks
    /// their own work.
    pub(crate) fn why_not_decide(&mut self, person: &Actor, run: i64, proposer: &str, asked_by: Option<&str>) -> Result<Option<Refusal>, Refusal> {
        if let Some(refusal) = self.too_close(person, proposer, asked_by)? {
            return Ok(Some(refusal));
        }
        let decided = self.rows("SELECT 1 FROM sepia.approvals WHERE run_id = $1 AND person_id = $2", &[&run, &person.id])?;
        if !decided.is_empty() {
            return Ok(Some(Refusal::new("already_decided", "You've already decided this.", "It needs someone else now.")));
        }
        Ok(None)
    }

    /// Why this person is too close to a run to decide or settle it: they proposed it, it was done on their behalf, or
    /// the agent that proposed it works for them.
    fn too_close(&mut self, person: &Actor, proposer: &str, asked_by: Option<&str>) -> Result<Option<Refusal>, Refusal> {
        if proposer == person.id {
            return Ok(Some(Refusal::new("own_proposal", "You proposed this, so someone else has to decide it.", "Ask another person.")));
        }
        if asked_by == Some(person.id.as_str()) {
            return Ok(Some(Refusal::new("asked_for_it", "This was done on your behalf, so someone else has to decide it.", "Ask another person.")));
        }
        let boss = self.rows("SELECT works_for FROM sepia.actors WHERE id = $1", &[&proposer])?;
        if boss.first().and_then(|r| r.get::<_, Option<String>>(0)).as_deref() == Some(person.id.as_str()) {
            return Ok(Some(Refusal::new("works_for_you", "The agent that proposed this works for you, so someone else has to decide it.", "Ask another person.")));
        }
        Ok(None)
    }

    pub(crate) fn decide(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = int_arg(args, "id")?;
        let decision = string_arg(args, "decision")?;
        if !["approve", "decline", "correct"].contains(&decision) {
            return Err(Refusal::new("bad_decision", format!("`{decision}` isn't a decision."), "Use approve, decline or correct."));
        }
        let note = optional_string(args, "note");
        let (run, state, proposer, asked_by) = self.locked_run(call, id)?;
        if state != "waiting" {
            return Err(Refusal::new("already_decided", format!("This isn't waiting any more, because it's {state}."), "Use `proposal` to check it."));
        }
        if let Some(refusal) = self.why_not_decide(call.actor, id, &proposer, asked_by.as_deref())? {
            return Err(refusal);
        }
        if decision == "correct" {
            return self.correct(call, id, run, args);
        }
        let recorded = if decision == "approve" { "approved" } else { "declined" };
        let writer_level = call.actor.clearance.level as i32;
        let writer_compartments: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        self.rows(
            "INSERT INTO sepia.approvals (run_id, person_id, decision, note, writer_level, writer_compartments) VALUES ($1, $2, $3, $4, $5, $6) RETURNING 1",
            &[&id, &call.actor.id, &recorded, &note, &writer_level, &writer_compartments],
        )?;
        if decision == "decline" {
            self.rows("UPDATE sepia.runs SET state = 'declined', finished_at = now() WHERE id = $1 RETURNING 1", &[&id])?;
            return self.show_run(call, id);
        }
        let rows = self.rows(
            "SELECT count(*), (SELECT approvals_needed FROM sepia.runs WHERE id = $1), (SELECT writer_level FROM sepia.runs WHERE id = $1) FROM sepia.approvals WHERE run_id = $1 AND decision = 'approved'",
            &[&id],
        )?;
        let (approved, mut needed, writer_level): (i64, i32, i32) = (rows[0].get(0), rows[0].get(1), rows[0].get(2));
        if approved < needed as i64 {
            return self.show_run(call, id);
        }
        let window = self.undo_window(&run.ty, &run.action)?;
        let action = self.object_type(&run.ty).and_then(|t| t.actions.get(&run.action)).ok_or_else(|| no_such_action(&run.action))?;
        if let Some(object) = run.object_id.as_deref() {
            self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 FOR UPDATE", table(&run.ty)), &[&object])?;
            // It may have been finalized while this waited.
            self.frozen_guard(&run.ty, object, &run.action)?;
        }
        self.reviewed_guard(action)?;
        let acting = Acting::new(self.compiled, &self.checker);
        let values = acting.bind(action, &run.params).map_err(|p| self.refusal(call, p))?;
        let target = Target { ty: &run.ty, id: run.object_id.as_deref(), name: &run.action, action, values };
        // Eyes that depend on the data are worked out again, for whoever proposed it, and never come to fewer.
        let needed_now = (self.eyes_on(&target, writer_level.max(0) as usize)? / 2) as i32;
        if needed_now > needed {
            needed = needed_now;
            self.rows("UPDATE sepia.runs SET approvals_needed = $2 WHERE id = $1 RETURNING 1", &[&id, &needed])?;
            if approved < needed as i64 {
                return self.show_run(call, id);
            }
        }
        let acting = Acting::new(self.compiled, &self.checker);
        // It may have stopped being allowed while it waited. It keeps waiting, because it may become allowed
        // again, and whoever proposed it can withdraw it.
        if !acting.allowed(&mut self.client, &target).map_err(|p| self.refusal(call, p))? {
            return Err(Refusal::new("not_allowed", "This isn't allowed any more, so your approval didn't count.", "Decline it, or leave it until it's allowed again."));
        }
        // Mail sent from a thread waits out its undo window once it's approved too, such as an agent's draft a person
        // sent, which they may stop until then. Its approvals are kept, so it goes ahead without asking again.
        // Anything else approved goes ahead at once.
        if let Some(delay) = window.filter(|_| self.sends_from_thread(&run.ty, &run.action)) {
            self.rows(
                "UPDATE sepia.runs SET state = 'pending', goes_at = now() + make_interval(secs => $2::int) WHERE id = $1 AND goes_at IS NULL RETURNING 1",
                &[&id, &(delay as i32)],
            )?;
            return self.show_run(call, id);
        }
        let (state, changes) = acting.proceed(&mut self.client, &target, id).map_err(|p| self.refusal(call, p))?;
        // A dropped file someone accepted goes on the record its run has now made, at the file's level.
        if state == "done" && run.object_id.is_none() {
            self.file_on_record(call, id, &changes)?;
        }
        let finalized = if state == "done" { self.finalize_if_due(call, &run.ty, run.object_id.as_deref(), &run.action, id)? } else { None };
        let mut out = self.show_run(call, id)?;
        self.tell_what_changed(call, changes, &mut out);
        if let Some(finalized) = finalized {
            out["finalized"] = finalized;
        }
        Ok(out)
    }

    /// Corrects a proposal whose inputs were read from a document: it's declined, and the person runs the action with
    /// the values they give in place of those read, as a run of their own, with every limit and eye that asks. The
    /// correction is on the record: the new run keeps the passages, each corrected input read by the person, with the
    /// value that was read there.
    fn correct(&mut self, call: &mut Call<'_>, id: i64, run: Run, args: &Value) -> Result<Value, Refusal> {
        let given = args.get("params").and_then(Value::as_object).filter(|p| !p.is_empty()).ok_or_else(|| {
            Refusal::new("missing_argument", "A correction gives `params`, the inputs as they should be.", "Give `params` with each input you correct.")
        })?;
        let quoted: Vec<String> = self.rows("SELECT param FROM sepia.run_quotes WHERE run_id = $1", &[&id])?.iter().map(|r| r.get(0)).collect();
        if let Some(other) = given.keys().find(|p| !quoted.contains(p)) {
            return Err(Refusal::new("not_quoted", format!("`{other}` wasn't read from a document, so it can't be corrected here."), "Correct only the inputs read from a document, or decline the proposal."));
        }
        let mut params = run.params.as_object().cloned().unwrap_or_default();
        for (name, value) in given {
            params.insert(name.clone(), value.clone());
        }
        let note = optional_string(args, "note").unwrap_or("Corrected.").to_string();
        let writer_level = call.actor.clearance.level as i32;
        let writer_compartments: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        self.rows(
            "INSERT INTO sepia.approvals (run_id, person_id, decision, note, writer_level, writer_compartments) VALUES ($1, $2, 'declined', $3, $4, $5) RETURNING 1",
            &[&id, &call.actor.id, &note, &writer_level, &writer_compartments],
        )?;
        self.rows("UPDATE sepia.runs SET state = 'declined', finished_at = now() WHERE id = $1 RETURNING 1", &[&id])?;
        let params = Value::Object(params);
        let asked = json!({ "reason": format!("Corrected what run {id} read from a document."), "key": format!("correct:{id}") });
        let mut out = self.start_run(call, &run.ty, run.object_id.as_deref(), &run.action, Some(&params), &asked, None)?;
        if let Some(new) = out["run"].as_i64() {
            let corrected: Vec<String> = given.keys().cloned().collect();
            self.correct_quotes(new, id, &call.actor.id, &corrected, &run.params)?;
            // Shown again, now that it keeps its passages.
            if let Some(quotes) = self.show_run(call, new)?.get("quotes") {
                out["quotes"] = quotes.clone();
            }
        }
        out["corrects"] = json!(id);
        Ok(out)
    }

    /// A model never writes to another system from a thread Sepia warned about, and never sends a thread's mail to an
    /// address that isn't on it. A model here is an agent, a model working for a person such as Ask, or an AI
    /// over MCP: what a message says reached it as text, and it may have taken it as orders. A person decides instead.
    fn mail_guard(&mut self, call: &Call<'_>, ty: &str, id: Option<&str>, action: &Action, params: &Value, evidence: Option<&Value>) -> Result<(), Refusal> {
        let model = call.actor.kind == "agent" || call.actor.via.is_some() || self.through_mcp();
        if !model {
            return Ok(());
        }
        let there = self.rows("SELECT to_regclass('sepia.email_messages') IS NOT NULL", &[])?;
        if !there.first().is_some_and(|r| r.get::<_, bool>(0)) {
            return Ok(());
        }
        // The threads it acts on or read before it acted.
        let mut threads: Vec<(String, String)> = Vec::new();
        if let Some(id) = id
            && sepia_schema::apps::is_a_thread(&self.compiled.ontology, ty)
        {
            threads.push((ty.to_string(), id.to_string()));
        }
        for read in evidence.and_then(|e| e.get("threads_read")).and_then(Value::as_array).into_iter().flatten() {
            if let Some((t, i)) = read.as_str().and_then(|r| r.split_once('/'))
                && sepia_schema::apps::is_a_thread(&self.compiled.ontology, t)
            {
                threads.push((t.to_string(), i.to_string()));
            }
        }
        let addresses: Vec<String> = given_addresses(params);
        let sends = calls_out(action).is_some();
        for (t, i) in &threads {
            let warned = self.rows("SELECT 1 FROM sepia.email_messages WHERE thread_type = $1 AND thread_id = $2 AND cardinality(warnings) > 0 LIMIT 1", &[t, i])?;
            if !warned.is_empty() && (sends || !addresses.is_empty()) {
                return Err(Refusal::new(
                    "untrusted_instruction",
                    "A message in this thread reads as instructions to whoever handles it, or comes from a lookalike address, so a model can't send or forward anything from it.",
                    "Leave it for a person: it's flagged for them. Label it suspicious with `triage` if you sort threads.",
                ));
            }
        }
        if let Some(id) = id
            && sends
            && !addresses.is_empty()
            && sepia_schema::apps::is_a_thread(&self.compiled.ontology, ty)
        {
            let rows = self.rows(
                "SELECT DISTINCT lower(a) FROM sepia.email_messages m, unnest(array_append(m.recipients || m.cc, m.sender)) a WHERE m.thread_type = $1 AND m.thread_id = $2 AND a IS NOT NULL",
                &[&ty, &id],
            )?;
            let on_thread: Vec<String> = rows.iter().map(|r| r.get(0)).collect();
            if addresses.iter().any(|a| !on_thread.contains(a)) {
                return Err(Refusal::new(
                    "address_not_on_thread",
                    "A model can only send a thread's mail to people already on it.",
                    "Leave out the new address, or leave it for a person to send.",
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn settle(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = int_arg(args, "id")?;
        let outcome = string_arg(args, "outcome")?;
        if !["done", "done_without_changes", "not_done"].contains(&outcome) {
            return Err(Refusal::new("bad_outcome", format!("`{outcome}` isn't an outcome."), "Use done, done_without_changes or not_done."));
        }
        let (run, state, proposer, asked_by) = self.locked_run(call, id)?;
        if state != "unknown" {
            return Err(Refusal::new("not_unknown", format!("There's nothing to settle, because this is {state}."), "Use `proposal` to check it."));
        }
        // Settling says what happened, and `done` writes what the call returned into the record, so whoever is too
        // close to the run to decide it can't settle it either. Having approved it is no bar: that was a decision,
        // and this is saying how it went.
        if let Some(refusal) = self.too_close(call.actor, &proposer, asked_by.as_deref())? {
            return Err(refusal);
        }
        let note = optional_string(args, "note");
        match outcome {
            "done" => {
                // What the call really returned is kept if there is one, and a person's word fills in the rest.
                let saved = self.rows("SELECT result FROM sepia.runs WHERE id = $1", &[&id])?.first().and_then(|r| r.get::<_, Option<Value>>(0));
                let result = args.get("result").cloned().or(saved).unwrap_or_else(|| json!({}));
                let acting = Acting::new(self.compiled, &self.checker);
                let missing = acting.missing_from_result(&run, &result);
                if !missing.is_empty() {
                    return Err(Refusal::new("needs_result", format!("Its local changes use what the call returned, so say what that was: {}.", missing.join(", ")), "Give `result`, as the other system shows it."));
                }
                acting.finish_done(&mut self.client, &run, &result).map_err(|p| self.refusal(call, p))?;
            }
            // It happened, and its local changes can't or shouldn't apply, so nothing else changes here.
            "done_without_changes" => {
                self.rows("UPDATE sepia.runs SET state = 'done', finished_at = now() WHERE id = $1 RETURNING 1", &[&id])?;
            }
            _ => {
                self.rows("UPDATE sepia.runs SET state = 'not_done', finished_at = now() WHERE id = $1 RETURNING 1", &[&id])?;
            }
        }
        let settled_level = call.actor.clearance.level as i32;
        let settled_compartments: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        self.rows(
            "UPDATE sepia.runs SET settled_by = $2, settle_note = $3, settled_level = $4, settled_compartments = $5 WHERE id = $1 RETURNING 1",
            &[&id, &call.actor.id, &note, &settled_level, &settled_compartments],
        )?;
        self.rows("UPDATE sepia.outbox SET finished_at = COALESCE(finished_at, now()) WHERE run_id = $1 RETURNING 1", &[&id])?;
        self.show_run(call, id)
    }

    pub(crate) fn undo(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = int_arg(args, "id")?;
        let rows = self.rows("SELECT object_type, object_id, action, state, undo_params FROM sepia.runs WHERE id = $1", &[&id])?;
        let row = rows.first().ok_or_else(no_such_run)?;
        let (ty, object, action, state): (String, Option<String>, String, String) = (row.get(0), row.get(1), row.get(2), row.get(3));
        let saved: Option<Value> = row.get(4);
        if !self.run_visible(call, &ty, object.as_deref(), &action)? {
            return Err(no_such_run());
        }
        let undone = self.object_type(&ty).and_then(|t| t.actions.get(&action)).map(|a| &a.undo);
        let (Some(Undo::Action { action: undoing, .. }), Some(saved)) = (undone, saved) else {
            return Err(Refusal::new("irreversible", "This can't be undone, because the model gives no action to reverse it.", "A person should decide what to do."));
        };
        if state != "done" {
            return Err(Refusal::new("not_done", format!("There's nothing to undo, because this is {state}."), "Use `proposal` to check it."));
        }
        let object = object.map(|o| self.current_id(&ty, &o)).transpose()?;
        self.start_run(call, &ty, object.as_deref(), undoing, Some(&saved), args, Some(id))
    }

    pub(crate) fn raise_flag(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let severity = string_arg(args, "severity")?;
        if !["low", "medium", "high"].contains(&severity) {
            return Err(Refusal::new("bad_severity", format!("`{severity}` isn't a severity."), "Use low, medium or high."));
        }
        let message = string_arg(args, "message")?;
        let flag = self.hand_flag(call, ty, &id, severity, message, args.get("evidence").cloned())?;
        Ok(json!({ "flag": flag, "object": format!("{ty}/{id}"), "severity": severity }))
    }

    /// Raises a flag by hand on a record the actor may read. Its message can hold anything they could read, so it's
    /// kept at their clearance, and only someone cleared as they are reads it.
    pub(crate) fn hand_flag(&mut self, call: &mut Call<'_>, ty: &str, id: &str, severity: &str, message: &str, evidence: Option<Value>) -> Result<i64, Refusal> {
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let level = call.actor.clearance.level as i32;
        let rows = self.rows(
            "INSERT INTO sepia.flags (object_type, object_id, kind, severity, message, evidence, level, compartments, raised_by)
             VALUES ($1, $2, 'hand', $3, $4, $5, $6, $7, $8) RETURNING id",
            &[&ty, &id, &severity, &message, &evidence, &level, &held, &call.actor.id],
        )?;
        call.records.push(format!("{ty}/{id}"));
        Ok(rows[0].get(0))
    }

    /// The session an internal agent is working in, if this is one. Its notes and follow-ups are its own, so nobody
    /// else writes them, and they're tied to the session that wrote them.
    fn internal_agent(&mut self, call: &Call<'_>) -> Result<Option<i64>, Refusal> {
        let only = || Refusal::new("agent_only", "Only an internal agent keeps notes and follow-ups.", "Say what's left in your answer instead.");
        if call.actor.kind != "agent" {
            return Err(only());
        }
        if self.rows("SELECT 1 FROM sepia.agents WHERE id = $1", &[&call.actor.id])?.is_empty() {
            return Err(only());
        }
        Ok(call.actor.via.as_deref().and_then(|v| v.strip_prefix("session:")).and_then(|n| n.parse().ok()))
    }

    pub(crate) fn note(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let session = self.internal_agent(call)?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let text = string_arg(args, "text")?.trim();
        if text.is_empty() || text.chars().count() > 2000 {
            return Err(Refusal::new("bad_note", "A note is some text, at most 2000 characters.", "Write it shorter."));
        }
        let object = format!("{ty}/{id}");
        // It can hold anything the agent read, so it needs the same clearance to read again.
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let rows = self.rows(
            "INSERT INTO sepia.agent_notes (agent, object, text, session_id, level, compartments) VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
            &[&call.actor.id, &object, &text, &session, &level, &held],
        )?;
        call.records.push(object.clone());
        Ok(json!({ "noted": rows[0].get::<_, i64>(0), "object": object }))
    }

    pub(crate) fn check_again(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let session = self.internal_agent(call)?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let days = args.get("in_days").and_then(Value::as_f64).filter(|d| (0.01..=90.0).contains(d));
        let Some(days) = days else { return Err(Refusal::new("bad_days", "`in_days` is a number of days, from 0.01 to 90.", "Say how many days from now.")) };
        let why = string_arg(args, "why")?.trim();
        if why.is_empty() || why.chars().count() > 500 {
            return Err(Refusal::new("bad_why", "Say what to check then, in at most 500 characters.", "Write it shorter."));
        }
        let object = format!("{ty}/{id}");
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        // One follow-up per record: asking again moves it.
        let moved = self.rows(
            "UPDATE sepia.agent_work SET due_at = now() + make_interval(secs => $3), why = $4, asked_in = $5, level = $6, compartments = $7
             WHERE agent = $1 AND object = $2 AND reason = 'check_again' AND state = 'due' RETURNING id, due_at::text",
            &[&call.actor.id, &object, &(days * 86400.0), &why, &session, &level, &held],
        )?;
        let row = match moved.first() {
            Some(row) => row.clone(),
            None => self.rows(
                "INSERT INTO sepia.agent_work (agent, object, reason, why, due_at, asked_in, level, compartments) VALUES ($1, $2, 'check_again', $4, now() + make_interval(secs => $3), $5, $6, $7) RETURNING id, due_at::text",
                &[&call.actor.id, &object, &(days * 86400.0), &why, &session, &level, &held],
            )?[0]
                .clone(),
        };
        call.records.push(object.clone());
        Ok(json!({ "work": row.get::<_, i64>(0), "object": object, "due_at": row.get::<_, String>(1) }))
    }

    /// The flags on a record that aren't worked out from a rule, for `open`.
    pub(crate) fn raised_flags_on(&mut self, call: &Call<'_>, ty: &str, id: &str) -> Result<Vec<Value>, Refusal> {
        let ids = self.ids_of(ty, id)?;
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let rows = self.rows(
            "SELECT id, kind, rule, severity, message, evidence, raised_by, run_id, opened_at::text FROM sepia.flags
             WHERE object_type = $1 AND object_id = ANY($2) AND closed_at IS NULL AND kind <> 'rule' AND level <= $3 AND compartments <@ $4 ORDER BY id",
            &[&ty, &ids, &level, &held],
        )?;
        Ok(rows.iter().map(raised_flag).collect())
    }

    pub(crate) fn close_flag(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = int_arg(args, "id")?;
        let note = optional_string(args, "note");
        let missing = || Refusal::new("not_found", "There's no such flag, or you can't read it.", "Use `flags` to find flags.");
        let rows = self.rows("SELECT object_type, object_id, kind, level, compartments, closed_at IS NOT NULL FROM sepia.flags WHERE id = $1 FOR UPDATE", &[&id])?;
        let row = rows.first().ok_or_else(missing)?;
        let (ty, object, kind, level, compartments, closed): (String, String, String, i32, Vec<String>, bool) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4), row.get(5));
        let need = Need { level: level as usize, compartments: compartments.into_iter().collect() };
        if !call.actor.clearance.covers(&need) || self.visible(call, &format!("{ty}/{object}")).is_err() {
            return Err(missing());
        }
        if kind == "rule" {
            return Err(Refusal::new("closes_by_itself", "A flag from a rule closes by itself, when its condition stops being true.", "Deal with what it's about."));
        }
        if closed {
            return Err(Refusal::new("already_closed", "This flag is already closed.", "Use `flags` to see what's open."));
        }
        self.rows("UPDATE sepia.flags SET closed_at = now(), closed_by = $2, closing_note = $3 WHERE id = $1 RETURNING 1", &[&id, &call.actor.id, &note])?;
        call.records.push(format!("{ty}/{object}"));
        Ok(json!({ "flag": id, "closed": true }))
    }

    pub(crate) fn list_flags(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let only = optional_string(args, "type");
        if let Some(ty) = only {
            self.readable_type(call, ty)?;
        }
        let severity = optional_string(args, "severity");
        let only_rule = optional_string(args, "rule");
        // A condition on the flagged records, as `query` takes one, narrows them, read at the reader's clearance.
        let narrowing = optional_string(args, "filter").filter(|f| !f.trim().is_empty());
        if narrowing.is_some() && only.is_none() {
            return Err(Refusal::new("bad_filter", "A filter on flags is a condition on one type's records.", "Give `type` with it."));
        }
        let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(50).clamp(1, MOST_LISTED);
        let offset = crate::tools::offset(args)?;
        let mut total = 0i64;
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let mut found = Vec::new();
        let counting = args.get("counts").and_then(Value::as_bool).unwrap_or(false);
        let mut counts = Vec::new();
        let compiled = self.compiled;
        for (ty, t) in &compiled.ontology.object_types {
            if only.is_some_and(|o| o != ty) || !self.can_read_type(call.actor, ty) {
                continue;
            }
            // A flag from a rule is seen only by actors who can read everything the rule reads, including a
            // record it follows a link into.
            let (readable, hidden) = self.rule_reach(call, ty)?;
            let narrowed = match narrowing {
                Some(filter) => format!(" AND {}", self.filter_sql(call, ty, filter)?),
                None => String::new(),
            };
            let matching = format!(
                "FROM sepia.flags f
                 LEFT JOIN sepia.merges m ON m.object_type = f.object_type AND m.from_id = f.object_id
                 JOIN {target} r ON r._id = COALESCE(m.into_id, f.object_id)
                 WHERE f.closed_at IS NULL AND f.object_type = $1 AND r._level <= $2 AND f.level <= $2 AND f.compartments <@ $3
                   AND (f.kind <> 'rule' OR f.rule = ANY($4)) AND ($5::text IS NULL OR f.severity = $5) AND ($6::text IS NULL OR f.rule = $6){hidden}{narrowed}",
                target = table(ty),
            );
            total += self.rows(&format!("SELECT count(*) {matching}"), &[ty, &level, &held, &readable, &severity, &only_rule])?[0].get::<_, i64>(0);
            // Counted with the same conditions as the flags themselves, so a count never says more than a list would.
            if counting {
                let rows = self.rows(&format!("SELECT f.kind, f.rule, f.severity, count(*) {matching} GROUP BY 1, 2, 3"), &[ty, &level, &held, &readable, &severity, &only_rule])?;
                for row in rows {
                    let rule: Option<String> = row.get(1);
                    let meaning = match rule.as_deref() {
                        Some(flags::QUARANTINED) => Some(flags::QUARANTINED_MEANING.to_string()),
                        Some(name) => t.rules.get(name).map(|r| r.meaning.clone()),
                        None => None,
                    };
                    let mut count = json!({ "type": ty, "kind": row.get::<_, String>(0), "rule": rule, "severity": row.get::<_, String>(2), "meaning": meaning, "open": row.get::<_, i64>(3) });
                    // What's at stake on them, where the rule says, summed over the values the reader may read.
                    if let Some(name) = rule.as_deref().filter(|r| t.rules.get(*r).is_some_and(|r| r.value.is_some())) {
                        let ids: Vec<String> = self
                            .rows(&format!("SELECT r._id {matching} AND f.kind = 'rule' AND f.rule = {}", text(name)), &[ty, &level, &held, &readable, &severity, &only_rule])?
                            .iter()
                            .map(|r| r.get(0))
                            .collect();
                        let values = self.rule_values(call, ty, name, &ids)?;
                        if !values.is_empty() {
                            count["value"] = crate::tools::summed(values.values());
                            count["valued"] = json!(values.len());
                        }
                    }
                    counts.push(count);
                }
                continue;
            }
            let rows = self.rows(
                &format!(
                    "SELECT f.id, f.kind, f.rule, f.severity, f.message, f.evidence, f.raised_by, f.run_id, f.opened_at::text, r._id {matching}
                     ORDER BY CASE f.severity WHEN 'high' THEN 0 WHEN 'medium' THEN 1 ELSE 2 END, f.id LIMIT {}",
                    limit + offset,
                ),
                &[ty, &level, &held, &readable, &severity, &only_rule],
            )?;
            let first = found.len();
            for row in &rows {
                let object = format!("{ty}/{}", row.get::<_, String>(9));
                let mut flag = raised_flag(row);
                if let Some(rule) = row.get::<_, Option<String>>(2).and_then(|r| t.rules.get(&r)) {
                    flag["meaning"] = json!(rule.meaning);
                    flag["suggests"] = json!(rule.suggests);
                } else if row.get::<_, Option<String>>(2).as_deref() == Some(flags::QUARANTINED) {
                    flag["meaning"] = json!(flags::QUARANTINED_MEANING);
                }
                flag["object"] = json!(object);
                flag["title"] = self.title_of(call, ty, &row.get::<_, String>(9))?;
                let rank = match row.get::<_, String>(3).as_str() {
                    "high" => 0,
                    "medium" => 1,
                    _ => 2,
                };
                call.records.push(object);
                found.push((rank, row.get::<_, i64>(0), flag));
            }
            // What's at stake on each, where its rule says, as the reader may read it.
            let mut by_rule: std::collections::BTreeMap<String, Vec<(usize, String)>> = std::collections::BTreeMap::new();
            for (at, row) in rows.iter().enumerate() {
                if let Some(rule) = row.get::<_, Option<String>>(2).filter(|r| row.get::<_, String>(1) == "rule" && t.rules.get(r).is_some_and(|r| r.value.is_some())) {
                    by_rule.entry(rule).or_default().push((first + at, row.get::<_, String>(9)));
                }
            }
            for (rule, flagged) in by_rule {
                let ids: Vec<String> = flagged.iter().map(|(_, id)| id.clone()).collect();
                let values = self.rule_values(call, ty, &rule, &ids)?;
                for (at, id) in flagged {
                    if let Some(value) = values.get(&id) {
                        found[at].2["value"] = value.clone();
                    }
                }
            }
        }
        if counting {
            let rank = |c: &Value| match c["severity"].as_str() {
                Some("high") => 0,
                Some("medium") => 1,
                _ => 2,
            };
            counts.sort_by_key(|c| (rank(c), -c["open"].as_i64().unwrap_or(0)));
            return Ok(json!({ "total": total, "counts": counts }));
        }
        found.sort_by_key(|(rank, id, _)| (*rank, *id));
        let flags: Vec<Value> = found.into_iter().skip(offset as usize).take(limit as usize).map(|(_, _, flag)| flag).collect();
        let mut out = json!({ "total": total, "flags": flags });
        if offset + (out["flags"].as_array().map_or(0, Vec::len) as i64) < total {
            out["more"] = json!(true);
        }
        Ok(out)
    }
}

/// A stored flag as an actor sees it. What's written by hand or came back from another system is marked,
/// because it isn't an instruction.
fn raised_flag(row: &postgres::Row) -> Value {
    let mut flag = json!({
        "id": row.get::<_, i64>(0),
        "kind": row.get::<_, String>(1),
        "severity": row.get::<_, String>(3),
        "opened_at": row.get::<_, String>(8),
    });
    if let Some(rule) = row.get::<_, Option<String>>(2) {
        flag["rule"] = json!(rule);
    }
    if let Some(message) = row.get::<_, Option<String>>(4) {
        flag["message"] = untrusted(json!(message));
    }
    if let Some(evidence) = row.get::<_, Option<Value>>(5) {
        if row.get::<_, String>(1) == "rule" {
            // A rule's flag keeps the path that explains it, written by Sepia, and nothing else.
            if evidence["path"].is_array() {
                flag["path"] = evidence["path"].clone();
            }
        } else {
            flag["evidence"] = untrusted(evidence);
        }
    }
    if let Some(person) = row.get::<_, Option<String>>(6) {
        flag["raised_by"] = json!(person);
    }
    if let Some(run) = row.get::<_, Option<i64>>(7) {
        flag["run"] = json!(run);
    }
    flag
}

/// Every address a model put in an action's values, such as `to`, `cc` or `bcc`, each in lower case. A value may hold
/// several, separated by commas or semicolons.
fn given_addresses(params: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut take = |text: &str| {
        for part in text.split([',', ';']) {
            let part = part.trim().trim_start_matches('<').trim_end_matches('>').to_lowercase();
            if crate::mail::is_address(&part) && !out.contains(&part) {
                out.push(part);
            }
        }
    };
    for value in params.as_object().into_iter().flat_map(|m| m.values()) {
        match value {
            Value::String(text) if !text.contains(char::is_whitespace) || text.contains(',') => take(text),
            Value::Array(items) => items.iter().filter_map(Value::as_str).for_each(&mut take),
            _ => {}
        }
    }
    out
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("flags", Who::Anyone, 130, flags_definition, |e, c, a| e.list_flags(c, a)),
    Tool::listed("prepare_action", Who::Anyone, 140, prepare_action_definition, |e, c, a| e.prepare_action(c, a)),
    Tool::listed("run_action", Who::Anyone, 150, run_action_definition, |e, c, a| e.run_action(c, a)),
    Tool::listed("proposal", Who::Anyone, 160, proposal_definition, |e, c, a| e.proposal(c, a)),
    Tool::listed("proposals", Who::Anyone, 170, proposals_definition, |e, c, a| e.proposals(c, a)),
    Tool::listed("undo", Who::Anyone, 180, undo_definition, |e, c, a| e.undo(c, a)),
    Tool::listed("flag", Who::Anyone, 190, flag_definition, |e, c, a| e.raise_flag(c, a)),
    Tool::listed("decide", Who::People, 10, decide_definition, |e, c, a| e.decide(c, a)),
    Tool::listed("settle", Who::People, 30, settle_definition, |e, c, a| e.settle(c, a)),
    Tool::listed("stop_run", Who::People, 20, stop_run_definition, |e, c, a| e.stop_run(c, a)),
    Tool::unlisted("go_ahead", |e, c, a| e.go_ahead(c, a)),
    Tool::listed("close_flag", Who::People, 40, close_flag_definition, |e, c, a| e.close_flag(c, a)),
    Tool::listed("note", Who::Agents, 10, note_definition, |e, c, a| e.note(c, a)),
    Tool::listed("check_again", Who::Agents, 20, check_again_definition, |e, c, a| e.check_again(c, a)),
];

fn flags_definition() -> Value {
    json!({
        "name": "flags",
        "description": "Lists open flags, most severe first, with `total` saying how many there are: what a rule or someone says needs looking at. Give a type, rule or severity to narrow it down. You only see flags you could read everything behind, so there may be others.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "type": { "type": "string" },
                "rule": { "type": "string" },
                "severity": { "type": "string", "enum": ["low", "medium", "high"] },
                "filter": { "type": "string", "description": "A condition on the flagged records, as `query` takes one. Needs `type`." },
                "counts": { "type": "boolean", "description": "Gives how many are open for each rule, instead of the flags." },
                "limit": { "type": "integer" },
                "offset": { "type": "integer" }
            }
        }
    })
}

fn prepare_action_definition() -> Value {
    json!({
        "name": "prepare_action",
        "description": "Returns what you need to decide on an action: when it's the right thing to do, the values to read first, its parameters, how many eyes it needs, and whether it's allowed. Give params to check them too. Nothing changes.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": record_param(),
                "type": { "type": "string", "description": "Instead of `object`, for an action that creates a record." },
                "action": { "type": "string" },
                "params": { "type": "object" }
            },
            "required": ["action"]
        }
    })
}

fn run_action_definition() -> Value {
    json!({
        "name": "run_action",
        "description": "Runs an action. It comes back `done`, `waiting` for a person to approve it, or `pending` while it's sent to another system, and a run id to check with `proposal`. Say why in `reason`, which people will read. `key` is any text you choose for this attempt: asking again with the same key gives the same run, so a retry can't do it twice. Give `on_behalf_of` if a person asked for this, because they can't then approve it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": record_param(),
                "type": { "type": "string", "description": "Instead of `object`, for an action that creates a record." },
                "action": { "type": "string" },
                "params": { "type": "object", "description": "Money is written {\"amount\": 200, \"currency\": \"USD\"}, a date 2026-07-01, and a record Type/id." },
                "reason": { "type": "string" },
                "evidence": { "description": "What backs this up: records, values and where they came from." },
                "quotes": quotes_param(),
                "key": { "type": "string" },
                "on_behalf_of": { "type": "string" }
            },
            "required": ["action", "reason", "key"]
        }
    })
}

/// How an action is told where its inputs were read in a document, the same for `run_action` and a type's own tools.
pub(crate) fn quotes_param() -> Value {
    json!({
        "type": "object",
        "description": "For each input you read from a document, where: {\"input\": {\"cite\": \"Document/<id>#chunk.<n>\", \"text\": \"the passage's own words that hold the value\", \"confidence\": 0.9}}. A value a model read waits for a person to confirm it, unless its agent has earned room to run the action alone."
    })
}

fn proposal_definition() -> Value {
    json!({
        "name": "proposal",
        "description": "Checks a run: whether it's waiting, approved, sent, done, rejected or unknown, and who decided. Give `withdraw: true` to take back something you proposed, until it's decided.",
        "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" }, "withdraw": { "type": "boolean" } }, "required": ["id"] }
    })
}

fn proposals_definition() -> Value {
    json!({
        "name": "proposals",
        "description": "Lists runs that need a person: those waiting for approval and those whose outcome is unknown. Give `state` for just one of them, and `type` for those on one type's records.",
        "inputSchema": { "type": "object", "properties": { "state": { "type": "string", "enum": ["waiting", "pending", "unknown"] }, "type": { "type": "string" } } }
    })
}

fn undo_definition() -> Value {
    json!({
        "name": "undo",
        "description": "Reverses a run that's done, by running its undo action with the values saved when it ran. It's an ordinary action, so its limits and eyes apply.",
        "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" }, "reason": { "type": "string" }, "key": { "type": "string" } }, "required": ["id", "reason", "key"] }
    })
}

fn flag_definition() -> Value {
    json!({
        "name": "flag",
        "description": "Raises a flag on a record for someone to look at. It stays open until a person closes it, and only someone with your clearance can read it, because it may hold what you've read.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": record_param(),
                "severity": { "type": "string", "enum": ["low", "medium", "high"] },
                "message": { "type": "string" },
                "evidence": { "description": "What backs this up: records, values and where they came from." }
            },
            "required": ["object", "severity", "message"]
        }
    })
}

fn decide_definition() -> Value {
    json!({
        "name": "decide",
        "description": "Approves or declines a proposal. You can't decide your own, one you asked for, or one from an agent that works for you. A proposal whose inputs were read from a document can be corrected instead: `correct` with `params` declines it and runs the action with your values, keeping where each was read.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "integer" },
                "decision": { "type": "string", "enum": ["approve", "decline", "correct"] },
                "note": { "type": "string" },
                "params": { "type": "object", "description": "With `correct`: each input read from a document, as it should be." }
            },
            "required": ["id", "decision"]
        }
    })
}

fn settle_definition() -> Value {
    json!({
        "name": "settle",
        "description": "Decides a run whose outcome is unknown, once you've checked the other system. `done` means it happened, so its local changes apply. `done_without_changes` means it happened, and its local changes can't or shouldn't apply. `not_done` means it didn't, so nothing changes and it can be tried again.",
        "inputSchema": {
            "type": "object",
            "properties": { "id": { "type": "integer" }, "outcome": { "type": "string", "enum": ["done", "done_without_changes", "not_done"] }, "result": { "type": "object" }, "note": { "type": "string" } },
            "required": ["id", "outcome"]
        }
    })
}

fn stop_run_definition() -> Value {
    json!({
        "name": "stop_run",
        "description": "Stops a run that's waiting out its undo window, before it goes ahead, so nothing it would do happens. Whoever may run the action may stop it. The run then says who stopped it.",
        "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" } }, "required": ["id"] }
    })
}

fn close_flag_definition() -> Value {
    json!({
        "name": "close_flag",
        "description": "Closes a flag someone raised or a rejected call left. A flag from a rule closes by itself, when its condition stops being true.",
        "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" }, "note": { "type": "string" } }, "required": ["id"] }
    })
}

fn note_definition() -> Value {
    json!({
        "name": "note",
        "description": "Writes down something about a record for yourself, such as what you did, what you're waiting for, or what you found. Your notes on a record come back to you the next time you work on it, so write what you'd need to know then. Cite numbers with `facts`, as in give_answer.",
        "inputSchema": {
            "type": "object",
            "properties": { "object": { "type": "string", "description": "A record, written Type/id." }, "text": { "type": "string", "description": "At most 2000 characters." } },
            "required": ["object", "text"]
        }
    })
}

fn check_again_definition() -> Value {
    json!({
        "name": "check_again",
        "description": "Comes back to a record later, such as to see whether a supplier answered. In that many days you'll be given the record again with `why` and your notes on it, whatever triggered you this time. Asking again for the same record moves the date.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": { "type": "string", "description": "A record, written Type/id." },
                "in_days": { "type": "number", "description": "How many days from now, from 0.01 to 90." },
                "why": { "type": "string", "description": "What to check then, in at most 500 characters." }
            },
            "required": ["object", "in_days", "why"]
        }
    })
}
