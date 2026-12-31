//! Audit log export through the engine's guard; core hash-chaining, verification and SIEM sink live in `sepia-core`.

pub use sepia_core::audit::*;

use crate::actors::Actor;
use crate::engine::Engine;
use crate::manager::may_manage;
use postgres::IsolationLevel;
use serde_json::{Value, json};

/// Whether this actor may read the whole log out of Sepia: a person who may manage, as themselves.
fn may_export(engine: &Engine<'_>, actor: &Actor) -> bool {
    actor.kind == "person" && actor.via.is_none() && may_manage(engine, actor)
}

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// `GET /api/audit/export?from=&to=`: the log between two times, `from` included and `to` not, each a date or a time
/// the store can read, as NDJSON, one entry a line, in the order of their ids. Only for whoever may manage, as
/// themselves, and on the log itself before anything is read, refused or not.
pub fn export(engine: &mut Engine<'_>, actor: &Actor, from: Option<&str>, to: Option<&str>) -> Result<Vec<u8>, Value> {
    export_of(engine, actor, from, to, None)
}

/// The same, with only the entries of one actor, such as a BI connection's reads, when `of` names one.
pub fn export_of(engine: &mut Engine<'_>, actor: &Actor, from: Option<&str>, to: Option<&str>, of: Option<&str>) -> Result<Vec<u8>, Value> {
    let (from, to) = (from.map(str::trim).filter(|t| !t.is_empty()), to.map(str::trim).filter(|t| !t.is_empty()));
    let of = of.map(str::trim).filter(|o| !o.is_empty()).map(str::to_string);
    let args = if of.is_some() { json!({ "from": from, "to": to, "actor": of }) } else { json!({ "from": from, "to": to }) };
    if !may_export(engine, actor) {
        engine.log_helper(actor, "audit.export", &args, "refused");
        return Err(no("not_a_manager", "The audit log's export is for people who may manage.", "Ask someone who may manage to export it."));
    }
    let readable = |engine: &mut Engine<'_>, at: Option<&str>| at.is_none_or(|at| at.len() <= 64 && engine.client.query_one("SELECT $1::text::timestamptz", &[&at]).is_ok());
    if !readable(engine, from) || !readable(engine, to) {
        engine.log_helper(actor, "audit.export", &args, "refused");
        return Err(no("bad_range", "From or to isn't a date or time Sepia can read.", "Give dates such as 2026-12-01, or times such as 2026-12-01T09:00:00Z."));
    }
    if !engine.log_helper(actor, "audit.export", &args, "ok") {
        return Err(no("audit_failed", "The export couldn't be put on the record, so nothing was exported.", "Try again in a minute."));
    }
    let failed = |_| no("failed", "The audit log couldn't be read.", "Try again in a minute.");
    let mut txn = engine.client.build_transaction().read_only(true).isolation_level(IsolationLevel::RepeatableRead).start().map_err(failed)?;
    let mut out = Vec::new();
    let mut after: i64 = i64::MIN;
    loop {
        let rows = txn
            .query(
                &format!(
                    "SELECT {EVENT_COLUMNS} FROM {EVENTS_FROM}
                     WHERE a.id > $1 AND ($2::text IS NULL OR a.at >= $2::text::timestamptz) AND ($3::text IS NULL OR a.at < $3::text::timestamptz)
                       AND ($5::text IS NULL OR a.actor_id = $5)
                     ORDER BY a.id LIMIT $4"
                ),
                &[&after, &from, &to, &PAGE, &of],
            )
            .map_err(failed)?;
        let Some(last) = rows.last() else { break };
        after = last.get(0);
        for row in &rows {
            out.extend_from_slice(event(row).to_string().as_bytes());
            out.push(b'\n');
        }
    }
    let _ = txn.commit();
    Ok(out)
}
