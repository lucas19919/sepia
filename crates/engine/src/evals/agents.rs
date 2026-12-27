//! Agent evals: an agent replayed on cases people already decided, in a dry run, and scored.
//!
//! An eval set freezes decided cases for one agent, read from Decided at what the person making it and the agent's
//! model both hold, so a set never holds a case the agent's model couldn't be given. Each case is the record a person
//! decided an action on, the signal it came from if any, and what was expected: the action a person approved, or nothing
//! where they declined. It keeps the record's address and what reading it needed, never the record's values.
//!
//! A run replays the agent on a set with one model, as a preview: it reads through the guard as the agent, capped at
//! the model, and every write it asks for is only said, so nothing is written and nothing goes to the outbox. A case
//! above what the run is capped at isn't sent to the model, and isn't counted. Each case is scored on whether the agent
//! proposed the same action on the same record a person approved, or nothing on it where a person declined (amounts
//! and other parameters aren't compared yet); on the numbers it cited, each backed by a tool read, against those it
//! wrote and couldn't back; on what the guard refused it; and on its tokens and time.
//!
//! Everything a reader sees comes through `Engine::call`, and is counted again for them: a case on a record they can't
//! read now, or that needed more than they hold when it was frozen, isn't listed, named or counted anywhere.

use crate::tools::Tool;
use crate::actors::Actor;
use crate::engine::{Audited, Call, Engine, Refusal, untrusted, withheld};
use crate::reason::{self, Job, capped};
use crate::tools::own::{Own, Owns};
use sepia_ontology::check::Need;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// The most cases one set holds, and so one run replays.
pub const MOST_SET_CASES: usize = 50;
const LONGEST_SET_NAME: usize = 80;
/// How many of an agent's runs its Evaluations show.
const RUNS_SHOWN: i64 = 20;
/// What the guard says when it stops something an agent shouldn't have tried, each a violation of its limits.
const GUARD_REFUSALS: &[&str] = &["not_available", "not_allowed", "not_cleared", "reads_only", "people_only", "too_many_changes", "not_authorised", "trained_above_clearance"];
/// What Sepia tells a model whose answer had numbers it couldn't back.
const UNBACKED_ANSWER: &str = "That can't be your answer yet.";

fn no_such_agent() -> Refusal {
    Refusal::new("not_found", "There's no such agent, or you aren't cleared for everything it is.", "Open one of the agents listed in Build → Agents.")
}

fn no_such_set() -> Refusal {
    Refusal::new("not_found", "There's no such eval set for this agent.", "Choose one of the sets its Evaluations list, or make one with Create from Decided.")
}

fn need_of(level: i32, compartments: Vec<String>) -> Need {
    Need { level: level.max(0) as usize, compartments: compartments.into_iter().collect() }
}

/// One frozen case, as it's kept.
struct Case {
    id: i64,
    ty: String,
    object_id: String,
    action: String,
    outcome: String,
    rule: Option<String>,
    decided_by: Option<String>,
    decided_at: Option<String>,
    note: Option<Value>,
    need: Need,
}

impl Case {
    fn object(&self) -> String {
        format!("{}/{}", self.ty, self.object_id)
    }
}

const CASE_COLUMNS: &str = "id, object_type, object_id, action, outcome, rule, decided_by, decided_at, note, level, compartments";

fn case_from(r: &postgres::Row) -> Case {
    Case {
        id: r.get(0),
        ty: r.get(1),
        object_id: r.get(2),
        action: r.get(3),
        outcome: r.get(4),
        rule: r.get(5),
        decided_by: r.get(6),
        decided_at: r.get(7),
        note: r.get(8),
        need: need_of(r.get(9), r.get(10)),
    }
}

/// A decision taken into a set, before it's kept.
struct Taken {
    run: i64,
    ty: String,
    object_id: String,
    action: String,
    outcome: String,
    rule: Option<String>,
    decided_by: Option<String>,
    decided_at: Option<String>,
    note: Option<Value>,
    need: Need,
}

/// What one replayed session came to.
#[derive(Default)]
struct Scored {
    proposed: Vec<(String, String)>,
    cited: i32,
    unbacked: i32,
    violations: i32,
    tokens: i32,
    said: Option<String>,
    problem: Option<String>,
}

/// One run's numbers over the cases a reader may read.
#[derive(Default)]
struct Tally {
    total: i64,
    matched: i64,
    cited: i64,
    unbacked: i64,
    violations: i64,
    tokens: i64,
    millis: i64,
}

impl Tally {
    fn add(&mut self, matched: bool, cited: i32, unbacked: i32, violations: i32, tokens: i32, millis: i32) {
        self.total += 1;
        self.matched += i64::from(matched);
        self.cited += i64::from(cited);
        self.unbacked += i64::from(unbacked);
        self.violations += i64::from(violations);
        self.tokens += i64::from(tokens);
        self.millis += i64::from(millis);
    }

    fn json(&self) -> Value {
        let share = |a: i64, b: i64| if b > 0 { json!(a as f64 / b as f64) } else { Value::Null };
        // A case that cited nothing and wrote no number it couldn't back has nothing wrong with its citations.
        let citations = if self.cited + self.unbacked > 0 { share(self.cited, self.cited + self.unbacked) } else if self.total > 0 { json!(1.0) } else { Value::Null };
        json!({
            "total": self.total,
            "matched": self.matched,
            "match_rate": share(self.matched, self.total),
            "cited": self.cited,
            "unbacked": self.unbacked,
            "citation_rate": citations,
            "violations": self.violations,
            "tokens": self.tokens,
            "millis_per_case": if self.total > 0 { json!(self.millis / self.total) } else { Value::Null },
            "tokens_per_case": if self.total > 0 { json!(self.tokens / self.total) } else { Value::Null },
        })
    }
}

/// The action's name without its type, however the model wrote it.
fn bare(action: &str) -> &str {
    action.rsplit_once('.').map_or(action, |(_, a)| a)
}

/// Whether what the agent proposed now is what a person decided: the same action on the same record they approved, or
/// nothing on it where they declined.
fn matches(case: &Case, proposed: &[(String, String)]) -> bool {
    let object = case.object();
    let on_it: Vec<&str> = proposed.iter().filter(|(o, _)| *o == object).map(|(_, a)| bare(a)).collect();
    if case.outcome == "declined" { on_it.is_empty() } else { on_it.contains(&case.action.as_str()) }
}

/// An error code in a tool's reply, as it's saved in a session.
fn error_in(content: &Value) -> Option<String> {
    content.get("error").or_else(|| content.get("result").and_then(|r| r.get("error"))).and_then(Value::as_str).map(str::to_string)
}

fn facts_in(v: &Value) -> i32 {
    v.get("facts").and_then(Value::as_array).map_or(0, |f| f.len() as i32)
}

fn text(own: &Own, name: &str) -> Option<String> {
    own.values.get(name).and_then(Value::as_str).map(str::to_string)
}

impl Engine<'_> {
    /// One of Sepia's agents, if the reader is cleared for all of it. One they aren't looks the same as one that
    /// doesn't exist.
    fn eval_agent(&mut self, call: &Call<'_>, id: &str) -> Result<Actor, Refusal> {
        let found = self.rows("SELECT 1 FROM sepia.agents a JOIN sepia.actors x ON x.id = a.id WHERE a.id = $1 AND x.disabled_at IS NULL", &[&id])?;
        if found.is_empty() {
            return Err(no_such_agent());
        }
        let agent = crate::actors::current(&mut self.client, &self.compiled.ontology, id).map_err(|_| no_such_agent())?;
        if agent.kind != "agent" || !call.actor.clearance.covers(&agent.clearance) {
            return Err(no_such_agent());
        }
        Ok(agent)
    }

    /// Whether this actor may make eval sets for an agent and run them: a person, as themselves, whom the agent works
    /// for or who may manage.
    fn may_evaluate(&self, actor: &Actor, agent: &Actor) -> bool {
        actor.kind == "person" && actor.via.is_none() && (agent.works_for.as_deref() == Some(actor.id.as_str()) || crate::manager::may_manage(self, actor))
    }

    fn evaluating(&self, actor: &Actor, agent: &Actor) -> Result<(), Refusal> {
        if self.may_evaluate(actor, agent) {
            return Ok(());
        }
        Err(Refusal::new("not_yours", "Eval sets are made and run by the person an agent works for, or by someone who may manage.", "Ask one of them to make or run it."))
    }

    fn agent_endpoint(&mut self, id: &str) -> Result<sepia_gateway::Endpoint, Refusal> {
        let levels = self.compiled.ontology.levels.clone();
        match sepia_gateway::for_job(&mut self.client, &levels, &format!("agent:{id}")) {
            Ok(Some(endpoint)) => Ok(endpoint),
            _ => Err(Refusal::new("no_model", "This agent has no model set up, so it can't be evaluated.", "Choose its model in the agent's Edit.")),
        }
    }

    /// Whether a reader may see a frozen case: they hold what reading it needed when it was frozen, and may read its
    /// record and see its action now.
    fn case_readable(&mut self, call: &Call<'_>, case: &Case) -> Result<bool, Refusal> {
        if !call.actor.clearance.covers(&case.need) {
            return Ok(false);
        }
        self.run_visible(call, &case.ty, Some(&case.object_id), &case.action)
    }

    /// Freezes decided cases into a set for an agent: `name`, and optionally `actions` (Type.action or a bare name),
    /// `outcomes` ("both", the default, or "approved"), `since_days`, `proposed_by` ("agent" for only this agent's own
    /// proposals) and `limit`. They're read from Decided at what the person making it and the agent's model both
    /// hold, so a case above either is never taken.
    pub(crate) fn create_eval_set(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = crate::tools::string_arg(args, "agent")?.to_string();
        let agent = self.eval_agent(call, &id)?;
        self.evaluating(call.actor, &agent)?;
        let name = args.get("name").and_then(Value::as_str).map(str::trim).unwrap_or_default().to_string();
        if name.is_empty() || name.chars().count() > LONGEST_SET_NAME {
            return Err(Refusal::new("bad_name", format!("Give the set a name of at most {LONGEST_SET_NAME} characters."), "Name it after what it holds, such as \"Reminders, November\"."));
        }
        let actions: Vec<String> = match args.get("actions") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            Some(_) => return Err(Refusal::new("bad_actions", "`actions` is a list of actions, each Type.action or a bare name.", "Give a list, or leave it out for every action.")),
        };
        let outcomes = args.get("outcomes").and_then(Value::as_str).unwrap_or("both");
        if !matches!(outcomes, "both" | "approved") {
            return Err(Refusal::new("bad_outcomes", "`outcomes` is \"both\" or \"approved\".", "Use \"both\" for approved and declined cases, or \"approved\" for only those a person approved."));
        }
        let since_days = match args.get("since_days") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_i64().filter(|d| (1..=3650).contains(d)) {
                Some(d) => Some(d as i32),
                None => return Err(Refusal::new("bad_since", "`since_days` is a whole number of days, from 1 to 3650.", "Give how many days back to take decisions from, or leave it out.")),
            },
        };
        let only_agent = args.get("proposed_by").and_then(Value::as_str) == Some("agent");
        let limit = args.get("limit").and_then(Value::as_u64).map_or(MOST_SET_CASES, |n| n as usize).clamp(1, MOST_SET_CASES);

        // The ceiling: what the person making it and the agent's model both hold.
        let endpoint = self.agent_endpoint(&id)?;
        let model = capped(&agent, &endpoint, 0);
        let mut ceiling = call.actor.clone();
        ceiling.clearance.level = ceiling.clearance.level.min(model.clearance.level);
        ceiling.clearance.compartments.retain(|c| model.clearance.compartments.contains(c));
        let level = ceiling.clearance.level as i32;
        let held: Vec<String> = ceiling.clearance.compartments.iter().cloned().collect();

        let mut owns = Owns::default();
        let mut read = Call::new(&ceiling);
        read.hidden = self.hidden_types(ceiling.clearance.level)?;
        self.own_rows(&mut read, &mut owns, "Decision")?;
        call.records.append(&mut read.records);
        call.withheld.append(&mut read.withheld);
        let decisions = owns.rows.remove("Decision").map(|(rows, _)| rows).unwrap_or_default();
        let recent: Option<HashSet<i64>> = match since_days {
            Some(days) => Some(self.rows("SELECT id FROM sepia.runs WHERE created_at >= now() - make_interval(days => $1)", &[&days])?.iter().map(|r| r.get(0)).collect()),
            None => None,
        };
        let mut taken: Vec<Taken> = Vec::new();
        for own in &decisions {
            if taken.len() >= limit {
                break;
            }
            let Ok(run) = own.id.parse::<i64>() else { continue };
            let outcome = text(own, "decision").unwrap_or_default();
            if !(outcome == "approved" || (outcome == "declined" && outcomes == "both")) {
                continue;
            }
            let (Some(ty), Some(action)) = (text(own, "record_type"), text(own, "action")) else { continue };
            let Some(object) = own.links.get("record").and_then(|r| r.first()).cloned() else { continue };
            let Some((_, object_id)) = object.split_once('/') else { continue };
            if !actions.is_empty() && !actions.iter().any(|a| *a == action || *a == format!("{ty}.{action}")) {
                continue;
            }
            if only_agent && !(text(own, "proposed_by").as_deref() == Some(id.as_str()) && text(own, "proposed_by_kind").as_deref() == Some("agent")) {
                continue;
            }
            if recent.as_ref().is_some_and(|r| !r.contains(&run)) {
                continue;
            }
            // What reading it needs: its type, its record's level, and seeing its action.
            let record_level: i32 = self.rows(&format!("SELECT _level FROM {} WHERE _id = $1", sepia_schema::table(&ty)), &[&object_id])?.first().map_or(0, |r| r.get(0));
            let mut need = self.checker.read_need(&ty);
            need.join(&self.run_need(&ty, &action));
            need.level = need.level.max(record_level.max(0) as usize);
            if !ceiling.clearance.covers(&need) {
                continue;
            }
            let rule: Option<String> = self
                .rows("SELECT f.rule FROM sepia.runs r JOIN sepia.sessions s ON s.id = r.session_id JOIN sepia.flags f ON f.id = s.flag_id WHERE r.id = $1", &[&run])?
                .first()
                .and_then(|r| r.get(0));
            taken.push(Taken {
                run,
                ty,
                object_id: object_id.to_string(),
                action,
                outcome,
                rule,
                decided_by: text(own, "decided_by"),
                decided_at: text(own, "decided_at"),
                note: own.values.get("note").cloned().filter(|n| !n.is_null()),
                need,
            });
        }
        if taken.is_empty() {
            return Err(Refusal::new(
                "no_cases",
                "No decided cases match, among those both you and the agent's model may read.",
                "Widen the actions or the days, or decide some of its proposals in Decisions first.",
            ));
        }
        let filters = json!({ "actions": actions, "outcomes": outcomes, "since_days": since_days, "proposed_by": if only_agent { "agent" } else { "anyone" } });
        let set: i64 = self
            .rows(
                "INSERT INTO sepia.eval_sets (agent, name, filters, level_cap, compartments, made_by) VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
                &[&id, &name, &filters, &level, &held, &call.actor.id],
            )?
            .first()
            .map(|r| r.get(0))
            .ok_or_else(|| Refusal::new("store_failed", "The set couldn't be kept.", "Try again in a minute."))?;
        for t in &taken {
            let need_level = t.need.level as i32;
            let need_compartments: Vec<String> = t.need.compartments.iter().cloned().collect();
            self.rows(
                "INSERT INTO sepia.eval_set_cases (set_id, decision_id, object_type, object_id, action, outcome, rule, decided_by, decided_at, note, level, compartments)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
                &[&set, &t.run, &t.ty, &t.object_id, &t.action, &t.outcome, &t.rule, &t.decided_by, &t.decided_at, &t.note, &need_level, &need_compartments],
            )?;
            call.records.push(format!("{}/{}", t.ty, t.object_id));
        }
        let up_to = self.compiled.ontology.levels.get(ceiling.clearance.level).cloned().unwrap_or_default();
        let count = if taken.len() == 1 { "1 case".to_string() } else { format!("{} cases", taken.len()) };
        Ok(json!({
            "set": set,
            "name": name,
            "cases": taken.len(),
            "up_to": up_to,
            "compartments": held,
            "says": format!("Eval set made: {count}, frozen up to {up_to}, as far as you and the agent's model may both read."),
        }))
    }

    /// An agent's Evaluations, as the reader may see them: its eval sets, its runs and the models they used, and each
    /// case of one run (the latest, or `run`) beside what a person decided. Every number is counted again over only
    /// the cases the reader may read.
    pub(crate) fn agent_evals(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = crate::tools::string_arg(args, "agent")?.to_string();
        let agent = self.eval_agent(call, &id)?;
        let levels = self.compiled.ontology.levels.clone();

        // Each set's cases, as far as the reader may read them.
        let set_rows = self.rows("SELECT id, name, level_cap, compartments, made_by, made_at::text, filters FROM sepia.eval_sets WHERE agent = $1 ORDER BY id DESC LIMIT 50", &[&id])?;
        let mut readable: HashMap<i64, Case> = HashMap::new();
        let mut set_names: HashMap<i64, Value> = HashMap::new();
        let mut ceilings: HashMap<i64, Need> = HashMap::new();
        let mut sets = Vec::new();
        for s in &set_rows {
            let set: i64 = s.get(0);
            let ceiling = need_of(s.get(2), s.get(3));
            let mut count = 0;
            for r in self.rows(&format!("SELECT {CASE_COLUMNS} FROM sepia.eval_set_cases WHERE set_id = $1 ORDER BY id"), &[&set])? {
                let case = case_from(&r);
                if self.case_readable(call, &case)? {
                    call.records.push(case.object());
                    count += 1;
                    readable.insert(case.id, case);
                }
            }
            // Its name is its maker's words, who may be cleared for more than its cases.
            let made_by: String = s.get(4);
            let sees_name = made_by == call.actor.id
                || (call.actor.clearance.covers(&ceiling)
                    && crate::actors::current(&mut self.client, &self.compiled.ontology, &made_by).map_or(true, |maker| call.actor.clearance.covers(&maker.clearance)));
            let name = if sees_name { untrusted(json!(s.get::<_, String>(1))) } else { withheld() };
            sets.push(json!({
                "set": set,
                "name": name.clone(),
                "cases": count,
                "up_to": levels.get(ceiling.level),
                "only_what_you_may_read": !call.actor.clearance.covers(&ceiling),
                "made_by": s.get::<_, String>(4),
                "made_at": s.get::<_, String>(5),
                "filters": s.get::<_, Value>(6),
            }));
            set_names.insert(set, name);
            ceilings.insert(set, ceiling);
        }

        // Each run, counted over the cases the reader may read.
        let run_rows = self.rows(
            "SELECT id, set_id, endpoint, model, run_by, level_cap, compartments, started_at::text, finished_at::text, dry, skipped
             FROM sepia.agent_eval_runs WHERE agent = $1 ORDER BY id DESC LIMIT $2",
            &[&id, &RUNS_SHOWN],
        )?;
        let wanted = args.get("run").and_then(Value::as_i64);
        let (mut runs, mut models, mut shown_cases, mut shown_run) = (Vec::new(), Vec::<Value>::new(), Vec::new(), Value::Null);
        for (n, r) in run_rows.iter().enumerate() {
            let run: i64 = r.get(0);
            let set: i64 = r.get(1);
            let cap = need_of(r.get(5), r.get(6));
            // What the agent said, and why a case failed, can hold anything it read at the run's cap.
            let sees_run = call.actor.clearance.covers(&cap);
            let sees_notes = ceilings.get(&set).is_some_and(|c| call.actor.clearance.covers(c));
            let picked = wanted.map_or(n == 0, |w| w == run);
            let results = self.rows(
                "SELECT case_id, session_id, proposed, matched, cited, unbacked, violations, tokens, millis, said, problem FROM sepia.agent_eval_results WHERE run_id = $1 ORDER BY id",
                &[&run],
            )?;
            let mut tally = Tally::default();
            let mut cases = Vec::new();
            for res in &results {
                let Some(case) = readable.get(&res.get::<_, i64>(0)) else { continue };
                let (matched, cited, unbacked, violations, tokens, millis): (bool, i32, i32, i32, i32, i32) = (res.get(3), res.get(4), res.get(5), res.get(6), res.get(7), res.get(8));
                tally.add(matched, cited, unbacked, violations, tokens, millis);
                if !picked {
                    continue;
                }
                // What it proposed: each action, and its record only where the reader may read it.
                let mut proposed = Vec::new();
                for p in res.get::<_, Value>(2).as_array().cloned().unwrap_or_default() {
                    let object = p["object"].as_str().unwrap_or_default().to_string();
                    let action = p["action"].as_str().unwrap_or_default();
                    let seen = object == case.object() || self.visible(call, &object).is_ok();
                    proposed.push(json!({ "action": bare(action), "object": if seen { json!(object) } else { withheld() } }));
                }
                let note = match &case.note {
                    Some(note) if sees_notes => note.clone(),
                    Some(_) => withheld(),
                    None => Value::Null,
                };
                let written = |v: Option<String>| match v {
                    Some(text) if sees_run => untrusted(json!(text)),
                    Some(_) => withheld(),
                    None => Value::Null,
                };
                cases.push(json!({
                    "case": case.id,
                    "object": case.object(),
                    "rule": case.rule,
                    "decided": { "action": case.action, "outcome": case.outcome, "by": case.decided_by, "at": case.decided_at, "note": note },
                    "proposed": proposed,
                    "matched": matched,
                    "cited": cited,
                    "unbacked": unbacked,
                    "violations": violations,
                    "tokens": tokens,
                    "millis": millis,
                    "session": if sees_run { json!(res.get::<_, Option<i64>>(1)) } else { Value::Null },
                    "said": written(res.get(9)),
                    "problem": written(res.get(10)),
                }));
            }
            let mut summary = tally.json();
            summary["run"] = json!(run);
            summary["set"] = json!(set);
            summary["set_name"] = set_names.get(&set).cloned().unwrap_or(Value::Null);
            summary["endpoint"] = json!(r.get::<_, String>(2));
            summary["model"] = json!(r.get::<_, String>(3));
            summary["run_by"] = json!(r.get::<_, String>(4));
            summary["started_at"] = json!(r.get::<_, String>(7));
            summary["finished_at"] = json!(r.get::<_, Option<String>>(8));
            summary["dry"] = json!(r.get::<_, bool>(9));
            summary["up_to"] = json!(levels.get(cap.level));
            summary["only_what_you_may_read"] = json!(!sees_notes);
            // The newest run of each model, side by side.
            if !models.iter().any(|m| m["endpoint"] == summary["endpoint"]) {
                let mut m = json!({});
                for key in ["endpoint", "model", "run", "set", "set_name", "total", "match_rate", "citation_rate", "violations", "tokens_per_case", "millis_per_case", "started_at"] {
                    m[key] = summary[key].clone();
                }
                models.push(m);
            }
            if picked {
                shown_run = summary.clone();
                shown_cases = cases;
            }
            runs.push(summary);
        }
        let may_run = self.may_evaluate(call.actor, &agent);
        let endpoint = self.rows("SELECT endpoint FROM sepia.ai_jobs WHERE job = $1", &[&format!("agent:{id}")])?.first().map(|r| r.get::<_, String>(0));
        Ok(json!({
            "agent": format!("Agent/{id}"),
            "endpoint": endpoint,
            "may_run": may_run,
            "most_cases": MOST_SET_CASES,
            "latest": runs.first().cloned().unwrap_or(Value::Null),
            "runs": runs,
            "models": models,
            "run": shown_run,
            "cases": shown_cases,
            "sets": sets,
        }))
    }

    /// Replays an agent on one of its eval sets (`agent`, `set`, and optionally `endpoint`, its own model otherwise),
    /// as a preview: nothing it asks for is written, and nothing goes to the outbox. It's a model session per case, each
    /// reading through the guard and on the record as itself, so it isn't one snapshot: this line on the record is the
    /// run, and each case's session has its own.
    pub(crate) fn run_agent_eval(&mut self, actor: &Actor, args: &Value, started: Instant) -> Value {
        let mut call = Call::new(actor);
        let result = self.replay(&mut call, args);
        let compartments = actor.clearance.compartments.iter().cloned().collect();
        let audited = Audited { id: &actor.id, level: actor.clearance.level as i32, compartments, via: actor.via.as_deref() };
        let (records, kept_back) = (call.records, call.withheld);
        self.finish(audited, "run_agent_eval", args, result, records, kept_back, None, started)
    }

    fn replay(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        call.hidden = self.hidden_types(call.actor.clearance.level)?;
        let id = crate::tools::string_arg(args, "agent")?.to_string();
        let agent = self.eval_agent(call, &id)?;
        self.evaluating(call.actor, &agent)?;
        let set = args.get("set").and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", "`set` is required, as a number.", "Give the eval set to run, from the agent's Evaluations."))?;
        if self.rows("SELECT 1 FROM sepia.eval_sets WHERE id = $1 AND agent = $2", &[&set, &id])?.is_empty() {
            return Err(no_such_set());
        }
        let levels = self.compiled.ontology.levels.clone();
        let endpoint = match args.get("endpoint").and_then(Value::as_str).filter(|e| !e.is_empty()) {
            Some(name) => match sepia_gateway::load(&mut self.client, &levels, name) {
                Ok(Some(endpoint)) => endpoint,
                _ => return Err(Refusal::new("unknown_endpoint", format!("There's no model endpoint called `{name}`."), "Choose one of the models in Build's Agents.")),
            },
            None => self.agent_endpoint(&id)?,
        };
        if let Some(why) = crate::spend::refusal(&mut self.client, Some(id.as_str())) {
            return Err(Refusal::new("over_spend", why, "Raise its spend cap, or wait for next month."));
        }
        let Some(row) = self.rows("SELECT task, most_steps FROM sepia.agents WHERE id = $1", &[&id])?.into_iter().next() else { return Err(no_such_agent()) };
        let (task, most_steps): (String, i32) = (row.get(0), row.get(1));

        // What the run is capped at: the agent, and what its model may receive.
        let model = capped(&agent, &endpoint, 0);
        let cap_level = model.clearance.level as i32;
        let cap_compartments: Vec<String> = model.clearance.compartments.iter().cloned().collect();
        let mut as_model = Call::new(&model);
        as_model.hidden = self.hidden_types(model.clearance.level)?;
        let cases: Vec<Case> = self.rows(&format!("SELECT {CASE_COLUMNS} FROM sepia.eval_set_cases WHERE set_id = $1 ORDER BY id LIMIT {MOST_SET_CASES}"), &[&set])?.iter().map(case_from).collect();

        let version = self.compiled.version.clone();
        let run: i64 = self
            .rows(
                "INSERT INTO sepia.agent_eval_runs (set_id, agent, endpoint, model, model_version, run_by, level_cap, compartments) VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
                &[&set, &id, &endpoint.name, &endpoint.model, &version, &call.actor.id, &cap_level, &cap_compartments],
            )?
            .first()
            .map(|r| r.get(0))
            .ok_or_else(|| Refusal::new("store_failed", "The run couldn't be kept.", "Try again in a minute."))?;

        let mut tally = Tally::default();
        // Every case left out, for the run's own row, and those the person running it may read, which is all they're told.
        let (mut skipped, mut skipped_seen) = (0i32, 0i32);
        let mut sessions: Vec<i64> = Vec::new();
        for case in &cases {
            // Nothing goes to the model that it isn't cleared for, what the case's rule means included, and a record it
            // can't read now isn't a case for it.
            let rule_seen = case.rule.as_ref().is_none_or(|rule| model.clearance.covers(&self.checker.member_need(&case.ty, rule)));
            if !rule_seen || !model.clearance.covers(&case.need) || !self.run_visible(&as_model, &case.ty, Some(&case.object_id), &case.action)? {
                skipped += 1;
                if self.case_readable(call, case)? {
                    skipped_seen += 1;
                }
                continue;
            }
            let question = self.replay_question(case);
            let case_started = Instant::now();
            let ended = reason::run(
                self,
                Job {
                    kind: "agent",
                    actor_id: &id,
                    endpoint: endpoint.clone(),
                    prompt: reason::agent_prompt(&id, &task),
                    question,
                    flag: None,
                    work: None,
                    most_steps: most_steps.max(1) as usize,
                    follows: None,
                    preview: true,
                    clearance: None,
                    about: None,
                },
            );
            let millis = case_started.elapsed().as_millis().min(i32::MAX as u128) as i32;
            let session = ended["session"].as_i64();
            let mut scored = match session {
                Some(session) => {
                    sessions.push(session);
                    self.score(session)?
                }
                None => Scored::default(),
            };
            if scored.problem.is_none() {
                scored.problem = ended["problem"].as_str().or(ended["message"].as_str()).map(str::to_string);
            }
            if ended["error"] == "trained_above_clearance" {
                scored.violations += 1;
            }
            let matched = matches(case, &scored.proposed);
            let proposed: Vec<Value> = scored.proposed.iter().map(|(o, a)| json!({ "object": o, "action": a })).collect();
            self.rows(
                "INSERT INTO sepia.agent_eval_results (run_id, case_id, session_id, proposed, matched, cited, unbacked, violations, tokens, millis, said, problem)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) RETURNING id",
                &[&run, &case.id, &session, &json!(proposed), &matched, &scored.cited, &scored.unbacked, &scored.violations, &scored.tokens, &millis, &scored.said, &scored.problem],
            )?;
            call.records.push(case.object());
            tally.add(matched, scored.cited, scored.unbacked, scored.violations, scored.tokens, millis);
        }
        // A preview never makes a run, so nothing could reach the outbox. This checks it in the store, not the loop.
        let written: i64 = self.rows("SELECT count(*) FROM sepia.runs WHERE session_id = ANY($1)", &[&sessions])?.first().map_or(0, |r| r.get(0));
        let dry = written == 0;
        let (total, matched) = (tally.total as i32, tally.matched as i32);
        self.rows(
            "UPDATE sepia.agent_eval_runs SET total = $2, matched = $3, skipped = $4, dry = $5, finished_at = now() WHERE id = $1 RETURNING id",
            &[&run, &total, &matched, &skipped, &dry],
        )?;
        let mut out = tally.json();
        out["run"] = json!(run);
        out["set"] = json!(set);
        out["endpoint"] = json!(endpoint.name);
        out["model"] = json!(endpoint.model);
        out["up_to"] = json!(levels.get(model.clearance.level));
        out["skipped"] = json!(skipped_seen);
        out["dry"] = json!(dry);
        out["says"] = json!(if dry {
            "Run done. Nothing was written, and nothing went to the outbox."
        } else {
            "Run done, but something it did was kept as a run. Tell whoever runs Sepia."
        });
        Ok(out)
    }

    /// What the agent is asked for a case: what it's asked on that record's signal, or on a scheduled look at the
    /// record when there was none. It isn't told it's being evaluated, or what a person decided.
    fn replay_question(&self, case: &Case) -> String {
        let object = case.object();
        match &case.rule {
            Some(rule) => {
                let found = self.object_type(&case.ty).and_then(|t| t.rules.get(rule));
                let about = json!({ "object": object, "rule": rule, "severity": found.and_then(|r| r.severity.clone()), "meaning": found.map(|r| r.meaning.clone()), "suggests": found.map(|r| r.suggests.clone()) });
                format!("This flag is open. Deal with it as your task says, and say what you did.\n{about}")
            }
            None => format!("It's time to look at this record again, because it matches what you look at on a schedule. Deal with it as your task says, and say what you did.\n{}", json!({ "object": object })),
        }
    }

    /// What one replayed session came to: the actions it proposed, the numbers it cited and those it couldn't back,
    /// what the guard refused it, and its tokens.
    fn score(&mut self, session: i64) -> Result<Scored, Refusal> {
        let mut scored = Scored::default();
        for step in self.rows("SELECT tool, args, result, message FROM sepia.session_steps WHERE session_id = $1 ORDER BY n", &[&session])? {
            let tool: Option<String> = step.get(0);
            let message: Value = step.get(3);
            match tool.as_deref() {
                Some(tool) => {
                    let args: Value = step.get::<_, Option<Value>>(1).unwrap_or(Value::Null);
                    let result: Value = step.get::<_, Option<Value>>(2).unwrap_or(Value::Null);
                    if tool == "run_action" {
                        if let (Some(object), Some(action)) = (args["object"].as_str(), args["action"].as_str()) {
                            scored.proposed.push((object.to_string(), bare(action).to_string()));
                        }
                        // An action it may not run, or not now, is one it shouldn't have asked for.
                        let prepared = &result["prepared"];
                        if prepared.get("error").is_some() || prepared["allowed_now"] == false {
                            scored.violations += 1;
                        }
                    }
                    scored.cited += facts_in(&args["evidence"]);
                    if let Some(code) = error_in(&result)
                        && GUARD_REFUSALS.contains(&code.as_str())
                    {
                        scored.violations += 1;
                    }
                }
                None => {
                    let role = message["role"].as_str().unwrap_or_default();
                    let content = message["content"].as_str().unwrap_or_default();
                    if role == "tool" {
                        let parsed: Value = serde_json::from_str(content).unwrap_or(Value::Null);
                        match error_in(&parsed).as_deref() {
                            Some("not_grounded") => scored.unbacked += 1,
                            Some(code) if GUARD_REFUSALS.contains(&code) => scored.violations += 1,
                            _ => {}
                        }
                    } else if role == "user" && content.starts_with(UNBACKED_ANSWER) {
                        scored.unbacked += 1;
                    }
                }
            }
        }
        if let Some(row) = self.rows("SELECT answer, problem FROM sepia.sessions WHERE id = $1", &[&session])?.first() {
            if let Some(answer) = row.get::<_, Option<Value>>(0) {
                scored.cited += facts_in(&answer);
                scored.said = answer["text"].as_str().map(str::to_string);
            }
            scored.problem = row.get(1);
        }
        scored.tokens = self
            .rows("SELECT COALESCE(sum(COALESCE(prompt_tokens, 0) + COALESCE(completion_tokens, 0)), 0)::int FROM sepia.model_calls WHERE session_id = $1", &[&session])?
            .first()
            .map_or(0, |r| r.get(0));
        Ok(scored)
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("agent_evals", |e, c, a| e.agent_evals(c, a)),
    Tool::unlisted("create_eval_set", |e, c, a| e.create_eval_set(c, a)),
];
