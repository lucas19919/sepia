//! The tools that act: preparing and running actions, approving them, settling what's unknown, and flags.
//! The security guard is here, and what actions do to the store is in `sepia-actions`.
//!
//! An action the actor can't run doesn't exist for it, and a hidden record looks like one that isn't there.
//! `allowed_if` is enforced when an action is proposed, when it's approved and before it's sent. The actor
//! only learns whether it passed.

mod deciding;
mod definitions;
mod flagging;
mod running;
mod runs;

pub(crate) use definitions::*;
use flagging::*;

use crate::tools::{Tool, Who};
use crate::engine::{Call, Engine, Refusal};
use sepia_actions::{Acting, Problem, Target};
use sepia_ontology::model::{Action, Effect, Eyes};
use serde_json::{Map, Value, json};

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
    matches!(tool, "run_action" | "undo" | "stop_run" | "go_ahead" | "flag" | "close_flag" | "decide" | "settle" | "note" | "check_again" | "open_work" | "update_work" | "hand_over" | "close_work" | "ask_access" | "keep" | "share" | "digest" | "embed" | "pin" | "forget" | "seen" | "comment" | "give_room" | "take_room" | "report_gap" | "set_gap_aside" | "decide_duplicate" | "undo_merge" | "ask_person" | "answer_question" | "set_notifications" | "set_language" | "set_name" | "decide_match" | "ingest_document" | "open_file" | "rate_answer" | "attach" | "set_filing" | "retry_filing" | "set_reading" | "set_document_kind" | "decide_mention" | "decide_facts" | "set_other_name" | "send_for_signing" | "revoke_public_link" | "set_public_form" | "public_page" | "public_send_code" | "public_confirm" | "public_sign" | "public_request" | "create_eval_set" | "start_erasure" | "decide_erasure" | "show_images" | "make_from_file" | "remove_file")
        || (tool == "proposal" && args.get("withdraw") == Some(&json!(true)))
        // Opening Home records the visit, so "since last time" can count from it.
        || (tool == "what_changed" && args.get("visit") == Some(&json!(true)))
        // Moving a tile keeps where the person put it.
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
