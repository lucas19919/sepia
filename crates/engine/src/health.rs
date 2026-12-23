//! Data health: whether the data can be trusted right now, as measures over sources and their syncs,
//! and each problem as a choice in the data manager's Decisions, with a fix already drafted.
//!
//! Three kinds of problem, each read from what the syncs keep:
//! - a sync that stopped, so nothing was loaded: the last sync to finish, if it failed;
//! - a source left out of its last sync, because it couldn't be read or has changed shape;
//! - the rows of one type waiting in quarantine, because they failed their checks;
//! - a staged transform held at the last sync, because a check failed, a column it reads is gone or its SQL failed, so
//!   the types it fills kept their last good rows.
//!
//! A problem a change to the model can fix gets a fix drafted from the live model, the same draft "Propose a fix"
//! starts, once a model is set for modelling: `fixes_due` says which to start, and the manager starts them on the
//! server's minute. The draft goes through the worker's own rules for what a model may see, so a model not cleared
//! for values gets what failed by its shape only, and no person's permission to show it values is ever assumed. A
//! problem no change to the model fixes, such as a source that can't be reached, gets its fix in words: what to check,
//! and to sync again.
//!
//! A problem, its source's words and a failed row's reasons can hold anything a source does, so they're only ever for
//! someone whose job is data: who may manage, and whose rail shows Build. Everyone else's queue has none and counts
//! none.

use crate::tools::{Tool, Who};
use crate::engine::{Call, Engine, Refusal, untrusted};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What stops a sync that no change to the model fixes: the same list the worker keeps.
pub const NOT_THE_MODELS: [&str; 6] = ["source_unreachable", "discover_failed", "read_failed", "store_unreachable", "worker_failed", "cannot_read"];

/// How many of a problem's messages, or of a type's reasons, a choice carries. The rest are on Build's own screens.
const MOST_SAID: usize = 3;

/// How many fixes are started on one minute, so a store with many problems doesn't start every profile at once.
const MOST_STARTED_AT_ONCE: usize = 2;

/// Who Sepia's own steps are on the record as, in the pipeline's runs.
pub const SEPIA: &str = "sepia";

/// When a sync last read the sources. Publishing a model with types Sepia owns applies it to the store as a sync that
/// read nothing, and that isn't a read.
pub const LAST_READ: &str = "SELECT max(started_at)::text FROM sepia.syncs WHERE stats->>'applied_on_publish' IS NULL";

/// One problem with the data, as a choice for whoever's job is data.
pub(crate) struct Problem {
    pub key: String,
    /// When it began, as the store says it.
    pub since: String,
    /// The choice as the queue shows it, apart from what it's ordered by.
    pub view: Value,
    /// What a fix from the live model starts with, when a change to the model can fix it: `{"run": N}` or
    /// `{"type": "Order"}`, as the manager's `fix` takes it.
    pub fix_from: Option<Value>,
    /// The change drafted to fix it, if one has been started.
    pub change: Option<String>,
}

/// A change to the model started to fix a problem, and how far it's got.
struct Fix {
    name: String,
    state: String,
    /// When it started, in seconds since 1970.
    started_at: f64,
    sync_run: Option<i64>,
    quarantine: Option<String>,
}

/// Whether a change to the model could fix what a sync said: anything but a source that couldn't be reached or read,
/// or Sepia itself failing, the same as the worker decides.
fn model_can_fix(problems: &[Value]) -> bool {
    !problems.is_empty() && problems.iter().any(|p| !NOT_THE_MODELS.contains(&p["code"].as_str().unwrap_or_default()))
}

/// What a sync said, as a list, whether it kept one problem or many.
fn as_list(problems: &Value) -> Vec<Value> {
    match problems {
        Value::Array(list) => list.clone(),
        Value::Null => Vec::new(),
        one => vec![one.clone()],
    }
}

/// The first few of what a sync said, each with its code and where, and its words marked as a source's: a message can
/// quote what the source holds.
fn said(problems: &[Value]) -> Value {
    json!(
        problems
            .iter()
            .take(MOST_SAID)
            .map(|p| json!({ "code": p["code"], "at": p["path"].as_str().or(p["at"].as_str()), "source": p["source"], "message": untrusted(p["message"].clone()), "fix": p["fix"] }))
            .collect::<Vec<_>>()
    )
}

impl Engine<'_> {
    /// Every problem with the data now, oldest first. It reads only what Sepia keeps about its syncs, and gates nothing:
    /// whoever calls it decides who may see what it gives.
    pub(crate) fn data_problems(&mut self) -> Result<Vec<Problem>, Refusal> {
        let declared: Vec<String> = self.compiled.bindings.iter().flat_map(|b| b.sources.keys().cloned()).collect();
        let fixes: Vec<Fix> = self
            .rows(
                "SELECT name, state, extract(epoch FROM started_at)::float8, (seed->'failed'->>'sync_run')::bigint, seed->'failed'->>'quarantine'
                 FROM sepia.onboardings WHERE seed->>'kind' = 'fix' ORDER BY started_at DESC, name DESC",
                &[],
            )?
            .iter()
            .map(|r| Fix { name: r.get(0), state: r.get(1), started_at: r.get(2), sync_run: r.get(3), quarantine: r.get(4) })
            .collect();
        let mut out = Vec::new();

        // The last sync to finish, if it stopped. The syncs that stopped since the last that didn't are one problem,
        // so a schedule that keeps trying doesn't make a new one, or draft a new fix, each time.
        let stopped = self.rows(
            "SELECT id, result, started_at::text, finished_at::text FROM sepia.pipeline_runs
             WHERE kind = 'sync' AND finished_at IS NOT NULL AND ok = false
               AND id > COALESCE((SELECT max(id) FROM sepia.pipeline_runs WHERE kind = 'sync' AND finished_at IS NOT NULL AND ok), 0)
             ORDER BY id",
            &[],
        )?;
        let last_finished: Option<i64> = self.rows("SELECT max(id) FROM sepia.pipeline_runs WHERE kind = 'sync' AND finished_at IS NOT NULL", &[])?[0].get(0);
        let mut failed_between: (Option<String>, Option<String>) = (None, None);
        if let (Some(first), Some(last)) = (stopped.first(), stopped.last())
            && last_finished == Some(last.get::<_, i64>(0))
        {
            let (first_run, run): (i64, i64) = (first.get(0), last.get(0));
            let result: Value = last.get::<_, Option<Value>>(1).unwrap_or(Value::Null);
            let finished: String = last.get(3);
            // A source those syncs tried is their problem, not another.
            failed_between = (Some(first.get(2)), Some(finished));
            let problems = as_list(&result["errors"]);
            let fixable = model_can_fix(&problems);
            let streak: Vec<i64> = stopped.iter().map(|r| r.get(0)).collect();
            let change = fixes.iter().find(|f| f.sync_run.is_some_and(|r| streak.contains(&r)));
            let sources: Vec<String> = problems.iter().filter_map(|p| p["source"].as_str().map(str::to_string)).collect();
            out.push(self.problem(
                format!("data:sync:{first_run}"),
                first.get(3),
                json!({ "problem": "sync_failed", "title": "The last sync stopped, so nothing was loaded", "run": run, "stopped": streak.len(), "said": said(&problems) }),
                fixable.then(|| json!({ "run": run })),
                change,
                &sources,
            )?);
        }

        // Each source left out of its last sync. One the syncs that stopped tried is that problem, not another.
        let rows = self.rows(
            "SELECT source, last_tried::text, last_read::text, problems, COALESCE(last_tried BETWEEN $1::text::timestamptz AND $2::text::timestamptz, false)
             FROM sepia.source_syncs WHERE problems IS NOT NULL AND problems <> 'null'::jsonb ORDER BY source",
            &[&failed_between.0, &failed_between.1],
        )?;
        for row in &rows {
            let source: String = row.get(0);
            if !declared.contains(&source) || row.get::<_, bool>(4) {
                continue;
            }
            let problems = as_list(&row.get::<_, Value>(3));
            let last_read: Option<String> = row.get(2);
            // The syncs that left it out since it was last read, newest first: a fix is drafted from the last, the way
            // "Propose a fix" does from the pipeline, and one drafted from any of them is its fix.
            let left_out: Vec<i64> = self
                .rows(
                    "SELECT id FROM sepia.pipeline_runs
                     WHERE kind = 'sync' AND finished_at IS NOT NULL AND started_at > COALESCE($2::text::timestamptz, '-infinity')
                       AND (result->'sync'->'sources'->$1->>'state' = 'failed'
                            OR EXISTS (SELECT 1 FROM jsonb_array_elements(CASE WHEN jsonb_typeof(result->'errors') = 'array' THEN result->'errors' ELSE '[]'::jsonb END) e WHERE e->>'source' = $1))
                     ORDER BY id DESC",
                    &[&source, &last_read],
                )?
                .iter()
                .map(|r| r.get(0))
                .collect();
            let run = left_out.first().copied();
            let fixable = run.is_some() && model_can_fix(&problems);
            let change = fixes.iter().find(|f| f.sync_run.is_some_and(|r| left_out.contains(&r)));
            let tried: String = row.get(1);
            out.push(self.problem(
                format!("data:source:{source}"),
                tried.clone(),
                json!({
                    "problem": "source_left_out",
                    "title": format!("{source} was left out of its last sync"),
                    "source": source,
                    "last_tried": tried,
                    "last_read": last_read,
                    "run": run,
                    "said": said(&problems),
                }),
                if fixable { run.map(|run| json!({ "run": run })) } else { None },
                change,
                std::slice::from_ref(&source),
            )?);
        }

        // Each type's rows waiting in quarantine, as one problem. It began when its oldest waiting row did, so rows
        // that keep arriving while it's being fixed don't start another fix.
        let mut reasons: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for row in self.rows(
            "SELECT object_type, reason, count(*) FROM sepia.quarantine, jsonb_array_elements_text(reasons) AS reason WHERE resolved_sync IS NULL GROUP BY 1, 2 ORDER BY 1, 3 DESC, 2",
            &[],
        )? {
            let list = reasons.entry(row.get(0)).or_default();
            if list.len() < MOST_SAID {
                list.push(json!({ "reason": untrusted(json!(row.get::<_, String>(1))), "rows": row.get::<_, i64>(2) }));
            }
        }
        let rows = self.rows(
            "SELECT q.object_type, count(*), min(s.started_at)::text, extract(epoch FROM min(s.started_at))::float8
             FROM sepia.quarantine q JOIN sepia.syncs s ON s.id = q.first_sync
             WHERE q.resolved_sync IS NULL GROUP BY 1 ORDER BY 1",
            &[],
        )?;
        for row in &rows {
            let ty: String = row.get(0);
            let in_model = self.compiled.ontology.object_types.contains_key(&ty);
            let count: i64 = row.get(1);
            let (began, began_at): (String, f64) = (row.get(2), row.get(3));
            let change = fixes.iter().find(|f| f.quarantine.as_deref() == Some(ty.as_str()) && f.started_at >= began_at);
            out.push(self.problem(
                format!("data:quarantine:{ty}"),
                began,
                json!({
                    "problem": "quarantined",
                    "title": format!("{count} {ty} {} in quarantine", if count == 1 { "row waits" } else { "rows wait" }),
                    "type": ty,
                    "rows": count,
                    "reasons": reasons.remove(&ty).unwrap_or_default(),
                }),
                in_model.then(|| json!({ "type": ty })),
                change,
                &[],
            )?);
        }
        // Each staged transform held at the last sync that ran them, for a reason of its own. One held because of
        // what it reads is that problem, not another. It began when the step was first held since it last ran clean.
        let held = self.rows(
            "SELECT t.step, t.why, t.reason,
                    (SELECT min(h.ran_at)::text FROM sepia.transform_runs h
                     WHERE h.step = t.step AND h.id > COALESCE((SELECT max(g.id) FROM sepia.transform_runs g WHERE g.step = t.step AND g.state <> 'held'), 0))
             FROM sepia.transform_runs t
             WHERE t.sync_id = (SELECT max(sync_id) FROM sepia.transform_runs) AND t.state = 'held' AND t.why <> 'upstream'
             ORDER BY t.step",
            &[],
        )?;
        for row in &held {
            let step: String = row.get(0);
            let reason: Option<String> = row.get(2);
            out.push(self.problem(
                format!("data:transform:{step}"),
                row.get::<_, Option<String>>(3).unwrap_or_default(),
                json!({
                    "problem": "transform_held",
                    "title": format!("The transform {step} was held, so what it fills kept its last good rows"),
                    "step": step,
                    "why": row.get::<_, Option<String>>(1),
                    "said": [{ "code": row.get::<_, Option<String>>(1), "at": format!("transforms.{step}"), "message": untrusted(json!(reason)), "fix": "Fix the data in its source, or change transforms.yaml through Changes, then sync again." }],
                }),
                None,
                None,
                &[],
            )?);
        }
        out.sort_by(|a, b| a.since.cmp(&b.since).then(a.key.cmp(&b.key)));
        Ok(out)
    }

    /// One problem, with its fix: the change drafted for it and how far it's got, or what to check when no change to
    /// the model fixes it.
    fn problem(&mut self, key: String, since: String, mut view: Value, fix_from: Option<Value>, change: Option<&Fix>, sources: &[String]) -> Result<Problem, Refusal> {
        let fix = match (&fix_from, change) {
            (Some(_), Some(found)) => {
                // The last step the worker took on it, so a draft that couldn't go on says why.
                let run = self.rows("SELECT kind, ok, finished_at IS NOT NULL, result FROM sepia.pipeline_runs WHERE about = $1 ORDER BY id DESC LIMIT 1", &[&found.name])?;
                let mut fix = json!({ "by": "model", "change": found.name, "state": found.state, "from": fix_from });
                if let Some(r) = run.first() {
                    let (kind, ok, finished): (String, Option<bool>, bool) = (r.get(0), r.get(1), r.get(2));
                    fix["step"] = json!({ "kind": kind, "working": !finished, "ok": ok });
                    if ok == Some(false) {
                        let result: Value = r.get::<_, Option<Value>>(3).unwrap_or(Value::Null);
                        fix["step"]["said"] = untrusted(result["errors"][0]["message"].clone());
                    }
                }
                fix
            }
            (Some(from), None) => {
                let modelling = !self.rows("SELECT 1 FROM sepia.ai_jobs WHERE job = 'modelling'", &[])?.is_empty();
                json!({ "by": "model", "change": null, "from": from, "waiting_for": if modelling { "the_next_minute" } else { "a_model" } })
            }
            (None, _) => {
                let check: Vec<Value> = sources
                    .iter()
                    .map(|s| {
                        let env = format!("SEPIA_SOURCE_{}_DSN", s.to_uppercase());
                        json!({ "source": s, "env": env, "login_set": std::env::var_os(&env).is_some() })
                    })
                    .collect();
                json!({ "by": "source", "check": check })
            }
        };
        view["key"] = json!(key);
        view["kind"] = json!("data");
        view["from"] = json!({ "kind": "sepia" });
        view["fix"] = fix;
        view["opens"] = json!({ "data": key });
        Ok(Problem { key, since, view, fix_from, change: change.map(|c| c.name.clone()) })
    }

    /// Data health in one line, for Build: how many sources read cleanly at their last sync, when the store last
    /// synced, what waits in quarantine, and how many problems wait in Decisions. It's measures over Sepia's own
    /// sources, read as `Source` reads them, so it's the same number Explore gives.
    pub(crate) fn data_health(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" {
            return Err(Refusal::new("people_only", "Data health is for the people who look after the data.", "Read `Source` and `Sync` with `query` and `metric`."));
        }
        if !self.data_is_their_job(call)? {
            return Err(Refusal::new(
                "not_a_data_manager",
                "Data health is for whoever may manage and has Build on their rail, because a failed row can hold anything a source does.",
                "Ask whoever manages Sepia to give you a role with Build, if data is your job.",
            ));
        }
        let mut owns = crate::tools::own::Owns::default();
        self.own_rows(call, &mut owns, "Source")?;
        let sources = owns.rows.get("Source").map(|(rows, _)| rows.clone()).unwrap_or_default();
        let unhealthy: Vec<String> = sources.iter().filter(|s| s.values.get("healthy") == Some(&json!(false))).map(|s| s.id.clone()).collect();
        let waiting: i64 = sources.iter().filter_map(|s| s.measures.get("rows_in_quarantine").and_then(Value::as_i64)).sum();
        let all_waiting: i64 = self.rows("SELECT count(*) FROM sepia.quarantine WHERE resolved_sync IS NULL", &[])?[0].get(0);
        let last_synced: Option<String> = self.rows(LAST_READ, &[])?[0].get(0);
        let problems = self.data_problems()?;
        let ready = problems.iter().filter(|p| p.view["fix"]["state"] == "drafted").count();
        for s in &sources {
            call.records.push(format!("Source/{}", s.id));
        }
        Ok(json!({
            "sources": sources.len(),
            "healthy": sources.len() - unhealthy.len(),
            "unhealthy": unhealthy,
            "last_synced": last_synced,
            // Rows whose source can't be told, such as a row with no key, are counted all the same.
            "in_quarantine": all_waiting.max(waiting),
            "problems": problems.len(),
            "fixes_to_review": ready,
        }))
    }
}

/// What the manager should start next to draft fixes: a fix for each problem a change to the model can fix that has
/// none yet, and the draft of each fix Sepia started once its profile is done. Nothing, until a model is set for
/// modelling. A draft is started only once, whatever came of it, so a draft that couldn't go on isn't tried again
/// every minute: a person tries again from its change.
pub fn fixes_due(engine: &mut Engine<'_>) -> Result<Vec<Value>, Refusal> {
    if engine.rows("SELECT 1 FROM sepia.ai_jobs WHERE job = 'modelling'", &[])?.is_empty() {
        return Ok(Vec::new());
    }
    let mut due = Vec::new();
    let mut started: Vec<Value> = Vec::new();
    for problem in engine.data_problems()? {
        let Some(from) = problem.fix_from else { continue };
        if problem.change.is_some() || started.contains(&from) || started.len() >= MOST_STARTED_AT_ONCE {
            continue;
        }
        due.push(json!({ "start": { "fix": from }, "for": problem.key }));
        started.push(from);
    }
    for row in engine.rows(
        "SELECT o.name FROM sepia.onboardings o
         WHERE o.state = 'profiled' AND o.seed->>'kind' = 'fix'
           AND EXISTS (SELECT 1 FROM sepia.pipeline_runs p WHERE p.about = o.name AND p.kind = 'profile' AND p.started_by = $1 AND p.ok)
           AND NOT EXISTS (SELECT 1 FROM sepia.pipeline_runs p WHERE p.about = o.name AND p.kind IN ('draft', 'profile') AND p.finished_at IS NULL)
           AND NOT EXISTS (SELECT 1 FROM sepia.pipeline_runs p WHERE p.about = o.name AND p.kind = 'draft')
         ORDER BY o.started_at",
        &[&SEPIA],
    )? {
        due.push(json!({ "draft": row.get::<_, String>(0) }));
    }
    Ok(due)
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("data_health", Who::People, 180, data_health_definition, |e, c, a| e.data_health(c, a)),
];

fn data_health_definition() -> Value {
    json!({
        "name": "data_health",
        "description": "Says whether the data can be trusted right now, in one line, if data is your job: how many sources read cleanly at their last sync, when the store last synced, how many rows wait in quarantine, how many problems wait in your Decisions, and how many of their fixes are drafted and ready to review. It's measures over Sepia's own `Source` type.",
        "inputSchema": { "type": "object", "properties": {} }
    })
}
