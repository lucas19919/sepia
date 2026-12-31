//! What gives an agent its records, and the share of them it leaves alone so its effect can be measured.

use crate::actors::Actor;
use crate::engine::Engine;
use serde_json::{Value, json};

/// How often a schedule may run, in minutes: from every minute to once a month.
pub(super) const EVERY_MINUTES: std::ops::RangeInclusive<i64> = 1..=43_200;

/// What gives an agent its work.
#[derive(Clone, Debug)]
pub enum Trigger {
    /// The open flags of these rules, written `Type.rule`.
    Flags(Vec<String>),
    /// Every so often, the records of a type that match a filter.
    Every { minutes: i64, ty: String, filter: Option<String> },
    /// The records of a type created or changed since it last looked, that match a filter.
    Changed { ty: String, filter: Option<String> },
    /// A standing goal: every so often, at most so many times a day, a run on no one record that explores the data
    /// and records what it finds as work.
    Goal { minutes: i64, most_per_day: i64 },
}

/// How many goal runs a day an agent may have, at most.
pub(super) const GOAL_RUNS_PER_DAY: std::ops::RangeInclusive<i64> = 1..=24;

/// How many of its open items and latest notes a goal run is shown, so it doesn't repeat itself.
pub(super) const GOAL_ITEMS_SHOWN: i64 = 50;

pub(super) const GOAL_NOTES_SHOWN: i64 = 20;

impl Trigger {
    /// An agent's trigger as it's stored. One that isn't set handles flags.
    pub(super) fn stored(trigger: Option<Value>, handles: Vec<String>) -> Trigger {
        trigger.and_then(|v| Trigger::parse(&v).ok()).unwrap_or(Trigger::Flags(handles))
    }

    /// Reads a trigger's shape. What it names is checked against the model and the agent separately.
    pub fn parse(v: &Value) -> Result<Trigger, String> {
        let filter = |v: &Value| v.get("filter").and_then(Value::as_str).map(str::trim).filter(|f| !f.is_empty()).map(str::to_string);
        if let Some(flags) = v.get("flags") {
            let handles: Vec<String> = flags.as_array().ok_or("`flags` is a list of rules, written Type.rule.")?.iter().filter_map(Value::as_str).map(str::to_string).collect();
            return Ok(Trigger::Flags(handles));
        }
        if let Some(goal) = v.get("goal") {
            if goal != &json!(true) {
                return Err("`goal` is true for a standing goal, which runs on no one record.".to_string());
            }
            let minutes = v.get("every_minutes").and_then(Value::as_i64).ok_or("A standing goal says how often it runs, in `every_minutes`.")?;
            let most_per_day = match v.get("most_per_day") {
                None | Some(Value::Null) => 1,
                Some(n) => n.as_i64().ok_or("`most_per_day` is how many goal runs it may have in a day.")?,
            };
            return Ok(Trigger::Goal { minutes, most_per_day });
        }
        if let Some(minutes) = v.get("every_minutes") {
            let minutes = minutes.as_i64().ok_or("`every_minutes` is a whole number of minutes.")?;
            let ty = v.get("type").and_then(Value::as_str).ok_or("Say which `type` of record to look at on the schedule.")?;
            return Ok(Trigger::Every { minutes, ty: ty.to_string(), filter: filter(v) });
        }
        if let Some(ty) = v.get("changed") {
            let ty = ty.as_str().ok_or("`changed` is the type whose changes it looks at.")?;
            return Ok(Trigger::Changed { ty: ty.to_string(), filter: filter(v) });
        }
        Err("A trigger is {\"flags\": [\"Type.rule\"]}, {\"every_minutes\": 60, \"type\": \"Type\", \"filter\": \"...\"}, {\"changed\": \"Type\", \"filter\": \"...\"} or {\"goal\": true, \"every_minutes\": 1440, \"most_per_day\": 1}.".to_string())
    }

    pub fn json(&self) -> Value {
        match self {
            Trigger::Flags(handles) => json!({ "flags": handles }),
            Trigger::Every { minutes, ty, filter } => json!({ "every_minutes": minutes, "type": ty, "filter": filter }),
            Trigger::Changed { ty, filter } => json!({ "changed": ty, "filter": filter }),
            Trigger::Goal { minutes, most_per_day } => json!({ "goal": true, "every_minutes": minutes, "most_per_day": most_per_day }),
        }
    }

    /// The types it gives records of.
    pub fn types(&self) -> Vec<String> {
        match self {
            Trigger::Flags(handles) => {
                let mut types: Vec<String> = handles.iter().filter_map(|h| h.split_once('.')).map(|(t, _)| t.to_string()).collect();
                types.dedup();
                types
            }
            Trigger::Every { ty, .. } | Trigger::Changed { ty, .. } => vec![ty.clone()],
            Trigger::Goal { .. } => Vec::new(),
        }
    }

    /// The flag rules it handles, which is all `handles` holds.
    pub(super) fn handles(&self) -> Vec<String> {
        match self {
            Trigger::Flags(handles) => handles.clone(),
            _ => Vec::new(),
        }
    }
}

/// Says what an agent does, with a trigger of flags. Its account comes from `actors::add`, and its model from AI setup.
pub fn set(client: &mut postgres::Client, id: &str, task: &str, handles: &[String], most_steps: Option<i32>) -> Result<(), String> {
    let found = client.query_opt("SELECT kind FROM sepia.actors WHERE id = $1", &[&id]).map_err(|e| e.to_string())?;
    match found.map(|r| r.get::<_, String>(0)).as_deref() {
        Some("agent") => {}
        Some(_) => return Err(format!("`{id}` isn't an agent's account.")),
        None => return Err(format!("There's no account called `{id}`. Add it first.")),
    }
    let trigger = Trigger::Flags(handles.to_vec()).json();
    client
        .execute(
            "INSERT INTO sepia.agents (id, task, handles, most_steps, trigger) VALUES ($1, $2, $3, COALESCE($4, 15), $5)
             ON CONFLICT (id) DO UPDATE SET task = $2, handles = $3, most_steps = COALESCE($4, sepia.agents.most_steps), trigger = $5",
            &[&id, &task, &handles, &most_steps, &trigger],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Lets a person know what this agent couldn't deal with, because a record it took stays with it otherwise.
pub(super) fn tell_a_person(engine: &mut Engine<'_>, lister: &Actor, object: &str, message: &str, session: &Value) {
    engine.call(lister, "flag", &json!({ "object": object, "severity": "medium", "message": message, "evidence": { "session": session } }));
}

/// Puts a record on an agent's list, unless it's already waiting there.
pub(super) fn add_work(engine: &mut Engine<'_>, agent: &str, object: &str, reason: &str) -> bool {
    engine
        .client
        .execute(
            "INSERT INTO sepia.work_items (kind, owner_kind, owner, object, reason, state, due_at) SELECT 'agent_run', 'agent', $1, $2, $3, 'due', now()
             WHERE NOT EXISTS (SELECT 1 FROM sepia.work_items WHERE kind = 'agent_run' AND owner = $1 AND object = $2 AND state IN ('due', 'running'))",
            &[&agent, &object, &reason],
        )
        .is_ok_and(|n| n > 0)
}

/// An agent's holdout: the share of its items it leaves alone, chosen at random, and the measure its value is judged
/// by. It's the agent's setting, not its model's: the model never sees it, and never learns which group an item fell
/// in.
#[derive(Clone, Debug)]
pub struct Holdout {
    pub share: f64,
    pub measure: Option<String>,
}

/// The most of its items an agent may leave alone. Past half, what it leaves would be the rule and what it works the
/// exception.
pub const MOST_HELD_OUT: f64 = 0.5;

impl Holdout {
    /// A holdout as it's stored. Nothing, or a share of 0, is no holdout.
    pub fn stored(v: Option<Value>) -> Option<Holdout> {
        let v = v?;
        let share = v["share"].as_f64().filter(|s| *s > 0.0 && *s <= MOST_HELD_OUT)?;
        Some(Holdout { share, measure: v["measure"].as_str().map(str::to_string) })
    }

    pub fn json(&self) -> Value {
        json!({ "share": self.share, "measure": self.measure })
    }
}

/// Whether an agent leaves this item alone. The first time it meets an item while it has a holdout, the item falls in
/// one group or the other at random, and that's recorded with when it was chosen. A record stays in the group it first
/// fell in, so a record whose signal closes and opens again isn't counted in both. Without a holdout, nothing is
/// recorded and it works everything.
pub(super) fn held_out(engine: &mut Engine<'_>, agent: &str, holdout: Option<&Holdout>, object: &str, flag: Option<i64>) -> bool {
    let Some(holdout) = holdout else { return false };
    let Some((ty, id)) = object.split_once('/') else { return false };
    // Reading the item needs what its signal needs, or its type's when it came without one.
    let (level, compartments): (i32, Vec<String>) = match flag {
        Some(flag) => match engine.client.query_opt("SELECT level, compartments FROM sepia.flags WHERE id = $1", &[&flag]) {
            Ok(Some(row)) => (row.get(0), row.get(1)),
            _ => return false,
        },
        None => {
            let need = engine.checker.read_need(ty);
            (need.level as i32, need.compartments.into_iter().collect())
        }
    };
    let chosen = engine.client.query_one(
        "WITH earlier AS (SELECT held_out FROM sepia.holdouts WHERE agent = $1 AND object_type = $2 AND object_id = $3 ORDER BY id LIMIT 1),
              this_flag AS (SELECT held_out FROM sepia.holdouts WHERE agent = $1 AND flag_id = $4),
              chosen AS (
                  INSERT INTO sepia.holdouts (agent, object_type, object_id, flag_id, held_out, share, level, compartments)
                  SELECT $1, $2, $3, $4, COALESCE((SELECT held_out FROM earlier), random() < $5), $5, $6, $7
                  WHERE NOT EXISTS (SELECT 1 FROM this_flag) AND ($4::bigint IS NOT NULL OR NOT EXISTS (SELECT 1 FROM earlier))
                  ON CONFLICT (agent, flag_id) DO NOTHING
                  RETURNING held_out
              )
         SELECT COALESCE((SELECT held_out FROM chosen), (SELECT held_out FROM this_flag), (SELECT held_out FROM earlier), false)",
        &[&agent, &ty, &id, &flag, &holdout.share, &level, &compartments],
    );
    chosen.is_ok_and(|r| r.get::<_, bool>(0))
}
