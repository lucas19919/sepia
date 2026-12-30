//! Preparing an action, which says what it would do and what it needs, and running it.

use super::*;
use crate::actors::Actor;
use crate::engine::{Call, Engine, Kept, Refusal, untrusted};
use crate::tools::{optional_string, string_arg};
use sepia_actions::{Acting, Target};
use sepia_ontology::model::{Action, ObjectType, Undo};
use sepia_schema::table;
use serde_json::{Map, Value, json};

impl<'a> Engine<'a> {
    /// Whether an internal agent has run as many actions on its own in the last day as it may. Past that, a person
    /// decides each one.
    pub(super) fn over_daily_budget(&mut self, actor: &Actor) -> Result<bool, Refusal> {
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
                if self.chunk.as_ref().and_then(|chunk| chunk.together.as_ref()).is_some_and(|together| together.readable.contains(object)) {
                    continue;
                }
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
        // The passages its inputs were read from, each checked against a document the proposer may read now. A file's
        // were checked as it was read, and whoever accepts it has read them, so none waits for being a model's.
        let accepted = self.accepted.take();
        let person_accepts = accepted.is_some();
        let quotes = match accepted {
            Some(read) => read,
            None => self.check_quotes(call, action, &params, args.get("quotes"))?,
        };
        let model_read = !person_accepts && quotes.iter().any(|q| q.by_kind == "model");

        // Asking again with the same key gives the same run, so a retry can't do it twice.
        let again = match self.chunk.as_ref().is_some_and(|chunk| chunk.unused.contains(key)) {
            true => Vec::new(),
            false => self.rows("SELECT id, object_type, object_id, action, params FROM sepia.runs WHERE actor_id = $1 AND run_key = $2", &[&call.actor.id, &key])?,
        };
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
        // A row of an import whose rows are written together: what its run makes is known already, so it's answered now.
        if let Some(together) = self.chunk.as_mut().and_then(|chunk| chunk.together.as_mut()) {
            let alone = needed > 0 || delay.is_some() || own_send || over_budget || room.is_some() || on_behalf_of.is_some() || undoes.is_some() || !quotes.is_empty();
            let Some(run) = together.numbers.pop().filter(|_| !alone) else {
                together.apart = true;
                return Err(Refusal::new("goes_alone", "This row can't be made together with others.", "Make it alone."));
            };
            let acting = Acting::new(self.compiled, &self.checker).leaving(self.chunk.as_ref().map(|chunk| &chunk.later));
            let changes = acting.make(&target, &params, run).map_err(|p| self.refusal(call, p))?;
            // Kept only once its record is, so there's never one without the other.
            if let Some(together) = self.chunk.as_mut().and_then(|chunk| chunk.together.as_mut()) {
                together.runs.push(Kept { run, key: key.to_string(), params: params.clone(), reason: reason.to_string(), evidence });
            }
            let mut out = self.imported(call, run, (ty, name), &params);
            self.tell_what_changed(call, changes, &mut out);
            return Ok(out);
        }
        // A run an import makes names its file, so it lists as part of the import, not as a decision of its own.
        let (compiled, importing) = (self.compiled, self.importing.clone());
        let run: i64 = self.rows(
            "INSERT INTO sepia.runs (object_type, object_id, action, model_version, actor_id, on_behalf_of, run_key, params, reason, writer_level, writer_compartments, approvals_needed, state, undoes, evidence, over_budget, room_id, goes_at, imported)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, now() + make_interval(secs => $18::int), $19)
             RETURNING id",
            &[&ty, &id, &name, &compiled.version, &call.actor.id, &on_behalf_of, &key, &params, &reason, &level, &held, &needed, &state, &undoes, &evidence, &over_budget, &room, &delay.map(|d| d as i32), &importing],
        )?[0].get(0);
        self.keep_quotes(run, &quotes)?;
        if own_send {
            self.rows(
                "INSERT INTO sepia.approvals (run_id, person_id, decision, note, writer_level, writer_compartments) VALUES ($1, $2, 'approved', 'Sent it themself.', $3, $4) RETURNING 1",
                &[&run, &call.actor.id, &level, &held],
            )?;
        }
        let acting = Acting::new(self.compiled, &self.checker).leaving(self.chunk.as_ref().map(|chunk| &chunk.later));
        // Waiting for a person, or for its time: it's tried out now, so nothing waits that can't work.
        if needed > 0 || delay.is_some() {
            acting.try_out(&mut self.client, &target, run).map_err(|p| self.refusal(call, p))?;
            return self.show_run(call, run);
        }
        let (state, changes) = acting.proceed(&mut self.client, &target, run).map_err(|p| self.refusal(call, p))?;
        let finalized = if state == "done" { self.finalize_if_due(call, ty, id, name, run)? } else { None };
        let mut out = if self.chunk.is_some() && state == "done" { self.imported(call, run, (ty, name), &params) } else { self.show_run(call, run)? };
        self.tell_what_changed(call, changes, &mut out);
        if let Some(finalized) = finalized {
            out["finalized"] = finalized;
        }
        Ok(out)
    }

    /// All an import needs to know of a run it just made. The record says what the actor couldn't see of it, as for
    /// any other run they're shown.
    fn imported(&self, call: &mut Call<'_>, run: i64, (ty, action): (&str, &str), params: &Value) -> Value {
        for name in params.as_object().into_iter().flat_map(Map::keys) {
            if !call.actor.clearance.covers(&self.param_need(ty, action, name)) {
                call.withheld.push(format!("run/{run}.params.{name}"));
            }
        }
        json!({ "run": run, "state": "done" })
    }

    /// Says what an action changed, as far as this actor may know: it can reach records and properties it can't
    /// read, and those stay hidden.
    pub(super) fn tell_what_changed(&mut self, call: &mut Call<'_>, changes: Vec<Value>, out: &mut Value) {
        let (mut shown, mut held_back) = (Vec::new(), false);
        for change in changes {
            let Some(object) = change["object"].as_str() else { continue };
            // A record an import just made can't have been merged, and its level is known where no rule could raise it.
            let made_at = self.chunk.as_ref().and_then(|chunk| chunk.later.borrow().level_of(object));
            let ty = match (made_at, object.split_once('/')) {
                (Some(level), Some((ty, _))) => (self.can_read_type(call.actor, ty) && level <= call.actor.clearance.level).then_some(ty),
                _ => self.visible(call, object).ok().map(|(ty, _)| ty),
            };
            let readable = ty.is_some_and(|ty| {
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
}
