//! Copilot answer feedback (Fine-Tune Studio Phase 0): lets a person mark an answer as `right`
//! or `wrong` (with an optional note), stored at the writer's clearance and audited through
//! `Engine::call`. Feedback never leaks across clearances or between users' private sessions.

use super::*;

impl<'a> Engine<'a> {
    /// Records `right` or `wrong` feedback on one turn of a session owned by the caller.
    pub(super) fn rate_answer(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Err(Refusal::new(
                "people_only",
                "Only a person can rate an answer.",
                "Rate answers in Sepia as yourself.",
            ));
        }
        let session = args
            .get("session")
            .and_then(Value::as_i64)
            .ok_or_else(|| Refusal::new("missing_argument", "`session` is required, as a number.", "Give the session id."))?;
        let rating = string_arg(args, "rating")?;
        if rating != "right" && rating != "wrong" {
            return Err(Refusal::new("bad_rating", "`rating` must be `right` or `wrong`.", "Pass `right` or `wrong`."));
        }
        let note = optional_string(args, "note").unwrap_or("").trim().chars().take(1000).collect::<String>();

        let rows = self.rows(
            "SELECT actor_id, level_cap, compartments, COALESCE((SELECT max(n) FROM sepia.session_turns WHERE session_id = $1), 1)
             FROM sepia.sessions WHERE id = $1",
            &[&session],
        )?;
        let Some(row) = rows.first() else {
            return Err(Refusal::not_found());
        };
        let owner: String = row.get(0);
        let cap: i32 = row.get(1);
        let comps: Vec<String> = row.get(2);
        let latest_turn: i32 = row.get(3);
        if owner != call.actor.id || !crate::reason::may_read_again(self, call.actor, session, cap, comps) {
            return Err(Refusal::not_found());
        }

        let turn_n = args.get("turn").and_then(Value::as_i64).map(|n| n as i32).unwrap_or(latest_turn).max(1);
        let writer_level = call.actor.clearance.level as i32;
        let writer_comps: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();

        let inserted = self.client.query_one(
            "INSERT INTO sepia.session_feedback (session_id, turn_n, actor_id, rating, note, writer_level, writer_compartments)
             VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id, created_at::text",
            &[&session, &turn_n, &call.actor.id, &rating, &note, &writer_level, &writer_comps],
        )?;

        Ok(json!({
            "id": inserted.get::<_, i64>(0),
            "session": session,
            "turn": turn_n,
            "rating": rating,
            "note": note,
            "created_at": inserted.get::<_, String>(1),
        }))
    }

    /// Lists feedback rows visible to the caller, enforcing both writer clearance and session clearance.
    pub(super) fn list_feedback(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let session_filter = args.get("session").and_then(Value::as_i64);
        let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(50).clamp(1, 200);
        let actor_level = call.actor.clearance.level as i32;
        let actor_comps: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();

        let rows = match session_filter {
            Some(sid) => self.rows(
                "SELECT f.id, f.session_id, f.turn_n, f.actor_id, f.rating, f.note, f.created_at::text, s.level_cap, s.compartments, s.actor_id
                 FROM sepia.session_feedback f
                 JOIN sepia.sessions s ON s.id = f.session_id
                 WHERE f.session_id = $1
                   AND f.writer_level <= $2 AND f.writer_compartments <@ $3
                   AND s.level_cap <= $2 AND s.compartments <@ $3
                 ORDER BY f.id DESC LIMIT $4",
                &[&sid, &actor_level, &actor_comps, &limit],
            )?,
            None => self.rows(
                "SELECT f.id, f.session_id, f.turn_n, f.actor_id, f.rating, f.note, f.created_at::text, s.level_cap, s.compartments, s.actor_id
                 FROM sepia.session_feedback f
                 JOIN sepia.sessions s ON s.id = f.session_id
                 WHERE f.writer_level <= $1 AND f.writer_compartments <@ $2
                   AND s.level_cap <= $1 AND s.compartments <@ $2
                 ORDER BY f.id DESC LIMIT $3",
                &[&actor_level, &actor_comps, &limit],
            )?,
        };

        let mut items = Vec::new();
        for row in rows {
            let sid: i64 = row.get(1);
            let cap: i32 = row.get(7);
            let comps: Vec<String> = row.get(8);
            let owner: String = row.get(9);
            // Only the session's owner or someone cleared for the whole model (manager) may read feedback on a session.
            let is_manager = call.actor.kind == "person"
                && call.actor.via.is_none()
                && call.actor.clearance.level + 1 == self.compiled.ontology.levels.len()
                && self.compiled.ontology.compartments.iter().all(|c| call.actor.clearance.compartments.contains(c));
            if owner != call.actor.id && !is_manager {
                continue;
            }
            if !crate::reason::may_read_again(self, call.actor, sid, cap, comps) {
                continue;
            }
            items.push(json!({
                "id": row.get::<_, i64>(0),
                "session": sid,
                "turn": row.get::<_, i32>(2),
                "actor_id": row.get::<_, String>(3),
                "rating": row.get::<_, String>(4),
                "note": row.get::<_, String>(5),
                "created_at": row.get::<_, String>(6),
            }));
        }
        let total = items.len();
        Ok(json!({ "feedback": items, "total": total }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("rate_answer", |e, c, a| e.rate_answer(c, a)),
    Tool::unlisted("session_feedback", |e, c, a| e.list_feedback(c, a)),
];
