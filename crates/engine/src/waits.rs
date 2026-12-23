//! Undo windows: taking each run whose window is over ahead. A pack gives an action
//! `delay_seconds` in app.yaml (`sepia_schema::waits`), and a run of it that needs nobody's approval waits that long
//! as `scheduled`, which anyone who may run the action may stop (`stop_run`). Once its time is up, it goes ahead here,
//! as whoever proposed it, through `Engine::call`, so their account is checked again and it's on the audit log.
//!
//! `sepia-engine http` does this every few seconds, and `sepia-engine agents` before each round. Two at once can't take
//! one run ahead twice: `go_ahead` locks the run and checks it's still waiting before it does anything.

use crate::actors::{self, Actor};
use crate::engine::Engine;
use serde_json::{Value, json};

/// How many runs one round takes ahead at most. The rest go in the next.
const MOST_PER_ROUND: i64 = 50;

/// How often the server looks for runs whose time is up.
pub const EVERY_SECONDS: u64 = 5;

/// Takes every run whose undo window is over ahead, and says what came of each.
pub fn go_ahead_due(engine: &mut Engine<'_>) -> Value {
    let due = engine.client.query(
        "SELECT id, actor_id, goes_at < now() - interval '1 hour' FROM sepia.runs
         WHERE state = 'pending' AND goes_at IS NOT NULL AND went_at IS NULL AND goes_at <= now() ORDER BY goes_at, id LIMIT $1",
        &[&MOST_PER_ROUND],
    );
    let Ok(due) = due else { return json!({ "error": "cant_read", "message": "The runs waiting to go ahead couldn't be read." }) };
    let mut out = Vec::new();
    for row in &due {
        let (run, proposer, long_overdue): (i64, String, bool) = (row.get(0), row.get(1), row.get(2));
        let went = match actors::current(&mut engine.client, &engine.compiled.ontology, &proposer) {
            Ok(actor) => engine.call(&actor, "go_ahead", &json!({ "id": run })),
            // Whoever proposed it can't act any more, such as an account that was disabled, so it doesn't go ahead.
            Err(_) => stop_as_sepia(engine, run, &proposer, "Whoever proposed it can no longer act, so it didn't go ahead."),
        };
        // A refusal that waiting won't change, such as its record or its action being gone, stops it, so it isn't
        // tried every few seconds for ever. The store failing is tried again, for an hour. Only the code is kept, since
        // a refusal's words were written for whoever proposed it.
        let went = match went.get("error").and_then(Value::as_str) {
            None | Some("not_yet" | "not_waiting") => went,
            Some("cant_run" | "too_slow" | "already_running") if !long_overdue => went,
            Some(code) => {
                let why = format!("It couldn't go ahead when its time was up ({code}), so nothing happened.");
                stop_as_sepia(engine, run, &proposer, &why)
            }
        };
        out.push(json!({ "run": run, "state": went.get("state").cloned().unwrap_or(Value::Null), "error": went.get("error").cloned().unwrap_or(Value::Null) }));
    }
    json!({ "went": out })
}

/// Stops a run that can't go ahead, on the audit log in Sepia's name, saying why in fixed words.
fn stop_as_sepia(engine: &mut Engine<'_>, run: i64, proposer: &str, why: &str) -> Value {
    let sepia = Actor { id: crate::health::SEPIA.to_string(), kind: "sepia".to_string(), works_for: None, via: None, clearance: Default::default() };
    let args = json!({ "id": run, "proposed_by": proposer });
    engine.logged_change(&sepia, "go_ahead", &args, |engine| {
        let stopped = engine.client.execute(
            "UPDATE sepia.runs SET state = 'withdrawn', finished_at = now(), stopped_by = $2, stopped_at = now(), message = $3
             WHERE id = $1 AND state = 'pending' AND went_at IS NULL",
            &[&run, &crate::health::SEPIA, &why],
        );
        match stopped {
            Ok(_) => json!({ "run": run, "state": "stopped" }),
            Err(_) => json!({ "error": "cant_stop", "message": "It couldn't be stopped." }),
        }
    })
}
