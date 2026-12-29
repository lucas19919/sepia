//! Reading runs: who may see one, what one shows, and the lists of them.

use super::*;
use crate::engine::{Call, Engine, Refusal, untrusted, withheld};
use crate::tools::optional_string;
use sepia_actions::{RUN_FIELDS, Run};
use sepia_ontology::check::Need;
use sepia_ontology::model::Action;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

impl Engine<'_> {
    /// The clearance needed to see a parameter of a run.
    pub(crate) fn param_need(&self, ty: &str, action: &str, param: &str) -> Need {
        let mut need = self.run_need(ty, action);
        let declared = self.object_type(ty).and_then(|t| t.actions.get(action)).and_then(|a| a.params.get(param)).and_then(|p| p.security.as_ref());
        if let Some(req) = declared {
            need.join(&self.checker.need_of(req));
        }
        need
    }

    /// A value given to an action's input, as the reader may see it, or `None` if it's withheld from them.
    pub(crate) fn input_shown(&mut self, call: &Call<'_>, ty: &str, action: &str, param: &str, value: Value) -> Option<Value> {
        let kind = self.object_type(ty).and_then(|t| t.actions.get(action)).and_then(|a| a.params.get(param)).map(|p| p.ty.as_str()).unwrap_or("text");
        // A record they can't read looks like nothing, the same as anywhere else.
        let hidden_record = self.compiled.ontology.object_types.contains_key(kind) && value.as_str().is_none_or(|object| self.visible(call, object).is_err());
        if hidden_record || !call.actor.clearance.covers(&self.param_need(ty, action, param)) {
            return None;
        }
        // Whoever wrote words may have read something untrusted, so they aren't an instruction either.
        Some(if kind == "string" || kind == "text" { untrusted(value) } else { value })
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

    /// Whether the actor may see each of these runs, as [`Self::run_visible`] says of one, for many at once. The
    /// records they're on are looked up a type at a time: one the actor's clearance reads plainly, after a merge if it
    /// was merged, is visible, and any other is asked about alone, as `visible` would, so a held thread is decided the
    /// same way. Nothing is decided here that `run_visible` wouldn't decide the same.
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
        for (ty, at) in on_records {
            let ids: Vec<&str> = at.iter().filter_map(|n| runs[*n].1.as_deref()).collect();
            let plain = self.read_plainly(call, ty, &ids)?;
            for n in at {
                let id = runs[n].1.as_deref().unwrap_or_default();
                out[n] = plain.contains_key(id) || self.visible(call, &format!("{ty}/{id}")).is_ok();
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
            for (name, value) in given {
                let shown = self.input_shown(call, &ty, &action, &name, value).unwrap_or_else(|| {
                    call.withheld.push(format!("run/{run}.params.{name}"));
                    withheld()
                });
                params.insert(name, shown);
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
        let quotes = self.quotes_of(call, run, (&ty, &action), &params)?;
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
        // An undo window: a run waiting for its time is `scheduled`, with how long it has left, and one stopped in it
        // is `stopped`, saying who stopped it. Anyone who sees the run may run its action, so a person who sees it may
        // stop it, but not through a model working for them.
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

    pub(super) fn show_run(&mut self, call: &mut Call<'_>, run: i64) -> Result<Value, Refusal> {
        let rows = self.rows(&format!("SELECT {VIEW} FROM sepia.runs WHERE id = $1"), &[&run])?;
        let row = rows.first().ok_or_else(no_such_run)?;
        self.view_of(call, row)
    }

    /// Loads a run to act on, locked, if the actor may see it.
    pub(super) fn locked_run(&mut self, call: &Call<'_>, id: i64) -> Result<(Run, String, String, Option<String>), Refusal> {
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
        // A board asks for the moves waiting on its type's records alone, so a long queue elsewhere doesn't crowd them
        // out.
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
}
