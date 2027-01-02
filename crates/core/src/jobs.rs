//! Lane-aware job scheduling, claiming, retry/dead-letter transitions, and queue metrics over `sepia.jobs`.
//!
//! Jobs are separated into three lanes so heavy compute (OCR, backups, fine-tuning) never starves fast interactive
//! delivery (filing, outbox, notifications):
//! - `fast`: quick external writes and notifications (`filing`)
//! - `ingest`: source file reads and staging (`file_read`)
//! - `heavy`: CPU/GPU/storage intensive work (`scan`, `backup`, `lora_train`)
//!
//! Workers claim work atomically via `FOR UPDATE SKIP LOCKED` with an optional per-source concurrency cap (`source_key`)
//! so one slow or rate-limited external system cannot starve other sources in the same lane.

use postgres::GenericClient;
use serde_json::{Map, Value, json};

/// Default maximum concurrent in-flight jobs per external `source_key`.
pub const DEFAULT_SOURCE_CAP: i64 = 2;

/// The lock a claim takes while it counts what's running.
const CLAIMING: i64 = 7_364_926;

/// Scheduling lane for a job in `sepia.jobs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lane {
    Fast,
    Ingest,
    Heavy,
}

impl Lane {
    pub const ALL: [Lane; 3] = [Lane::Fast, Lane::Ingest, Lane::Heavy];

    pub fn as_str(self) -> &'static str {
        match self {
            Lane::Fast => "fast",
            Lane::Ingest => "ingest",
            Lane::Heavy => "heavy",
        }
    }

    /// Maps a `sepia.jobs.kind` value to its canonical scheduling lane.
    pub fn of_kind(kind: &str) -> Lane {
        match kind {
            "filing" => Lane::Fast,
            "file_read" => Lane::Ingest,
            _ => Lane::Heavy,
        }
    }
}

/// Configured per-source concurrency cap from `SEPIA_JOB_SOURCE_CAP` (clamped to 1..=64, default 2).
pub fn source_cap() -> i64 {
    std::env::var("SEPIA_JOB_SOURCE_CAP")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .map(|n| n.clamp(1, 64))
        .unwrap_or(DEFAULT_SOURCE_CAP)
}

/// A job row claimed atomically by a worker via `FOR UPDATE SKIP LOCKED`.
#[derive(Debug, Clone)]
pub struct Claimed {
    pub id: i64,
    pub kind: String,
    pub lane: String,
    pub job_key: Option<String>,
    pub source_key: Option<String>,
    pub payload: Value,
    pub attempts: i32,
    pub created_by: Option<String>,
}

/// Reclaims jobs stuck in an in-flight state (such as after a worker crash or restart) past `lease_seconds`.
pub fn reclaim_stale<C: GenericClient>(client: &mut C, kind: &str, in_flight_state: &str, lease_seconds: f64) -> Result<u64, postgres::Error> {
    client.execute(
        "UPDATE sepia.jobs
         SET state = 'waiting', claimed_by = NULL, updated_at = now()
         WHERE kind = $1 AND state = $2
           AND COALESCE(started_at, next_attempt, updated_at) < now() - make_interval(secs => $3)",
        &[&kind, &in_flight_state, &lease_seconds],
    )
}

/// Atomically claims the next due job in `lane` (optionally filtered to `kind`) using `FOR UPDATE SKIP LOCKED`.
/// Enforces `max_per_source` active (`running` / `sending`) jobs per non-null `source_key`, skipping saturated sources
/// so another ready source in the same lane runs immediately instead of blocking head-of-line.
pub fn claim_next<C: GenericClient>(
    client: &mut C,
    lane: Lane,
    kind: Option<&str>,
    in_flight_state: &str,
    worker: &str,
    max_per_source: i64,
) -> Result<Option<Claimed>, postgres::Error> {
    let cap = max_per_source.max(1);
    // One claim at a time, so two can't both count a source as under its cap and both take from it.
    let mut txn = client.transaction()?;
    txn.execute("SELECT pg_advisory_xact_lock($1)", &[&CLAIMING])?;
    let row = txn.query_opt(
        "UPDATE sepia.jobs j
         SET state = $3,
             attempts = attempts + 1,
             claimed_by = $4,
             started_at = now(),
             next_attempt = now(),
             updated_at = now()
         WHERE j.id = (
             SELECT cand.id
             FROM sepia.jobs cand
             WHERE cand.lane = $1
               AND ($2::text IS NULL OR cand.kind = $2)
               AND cand.state = 'waiting'
               AND (cand.next_attempt IS NULL OR cand.next_attempt <= now())
               AND (
                   cand.source_key IS NULL
                   OR (
                       SELECT count(*)
                       FROM sepia.jobs active
                       WHERE active.source_key = cand.source_key
                         AND active.state IN ('running', 'sending')
                   ) < $5
               )
             ORDER BY cand.next_attempt NULLS FIRST, cand.id
             LIMIT 1
             FOR UPDATE SKIP LOCKED
         )
         RETURNING j.id, j.kind, j.lane, j.job_key, j.source_key, j.payload, j.attempts, j.created_by",
        &[&lane.as_str(), &kind, &in_flight_state, &worker, &cap],
    )?;
    txn.commit()?;
    Ok(row.map(|r| Claimed {
        id: r.get(0),
        kind: r.get(1),
        lane: r.get(2),
        job_key: r.get(3),
        source_key: r.get(4),
        payload: r.get(5),
        attempts: r.get(6),
        created_by: r.get(7),
    }))
}

/// Marks a claimed job as completed with its terminal state, optional result JSON, and elapsed duration in ms.
pub fn finish_ok<C: GenericClient>(client: &mut C, id: i64, done_state: &str, result: Option<&Value>, duration_ms: i32) -> Result<u64, postgres::Error> {
    client.execute(
        "UPDATE sepia.jobs
         SET state = $2,
             result = COALESCE($3, result),
             problem = NULL,
             dead_lettered_at = NULL,
             claimed_by = NULL,
             duration_ms = $4,
             updated_at = now(),
             finished_at = now()
         WHERE id = $1",
        &[&id, &done_state, &result, &duration_ms.max(0)],
    )
}

/// Requeues a failed attempt with `wait_seconds`, or moves the job to `fail_state` and stamps `dead_lettered_at`
/// when `wait_seconds` is `None` (retries exhausted or permanent refusal).
pub fn retry_or_dead_letter<C: GenericClient>(
    client: &mut C,
    id: i64,
    wait_seconds: Option<i64>,
    fail_state: &str,
    problem: &str,
    duration_ms: i32,
) -> Result<u64, postgres::Error> {
    match wait_seconds {
        Some(wait) => client.execute(
            "UPDATE sepia.jobs
             SET state = 'waiting',
                 problem = $2,
                 claimed_by = NULL,
                 duration_ms = $3,
                 next_attempt = now() + make_interval(secs => $4),
                 updated_at = now()
             WHERE id = $1",
            &[&id, &problem, &duration_ms.max(0), &(wait as f64)],
        ),
        None => client.execute(
            "UPDATE sepia.jobs
             SET state = $2,
                 problem = $3,
                 claimed_by = NULL,
                 duration_ms = $4,
                 dead_lettered_at = now(),
                 finished_at = now(),
                 updated_at = now()
             WHERE id = $1",
            &[&id, &fail_state, &problem, &duration_ms.max(0)],
        ),
    }
}

/// Releases an in-flight job back to `waiting` without counting it as a failure (for example on clean shutdown or
/// temporary source refusal).
pub fn release<C: GenericClient>(client: &mut C, id: i64) -> Result<u64, postgres::Error> {
    client.execute(
        "UPDATE sepia.jobs
         SET state = 'waiting',
             attempts = GREATEST(attempts - 1, 0),
             claimed_by = NULL,
             updated_at = now()
         WHERE id = $1",
        &[&id],
    )
}

/// Per-lane queue lag, duration (avg / p95 over the last 24 hours), active count, dead-letter count, and per-source
/// active breakdown for `/api/manager/pipeline`. Contains only counts, timings, and lane/source names, never stored data.
/// Null when they can't be read, since zeros would say all is well.
pub fn metrics<C: GenericClient>(client: &mut C) -> Value {
    counted(client).unwrap_or(Value::Null)
}

fn counted<C: GenericClient>(client: &mut C) -> Result<Value, postgres::Error> {
    let mut lanes = Map::new();
    for lane in Lane::ALL {
        lanes.insert(
            lane.as_str().to_string(),
            json!({
                "waiting": 0,
                "running": 0,
                "done_last_hour": 0,
                "dead_letter": 0,
                "oldest_waiting_seconds": Value::Null,
                "avg_duration_ms": Value::Null,
                "p95_duration_ms": Value::Null,
            }),
        );
    }

    let lane_rows = client
        .query(
            "SELECT lane,
                    count(*) FILTER (WHERE state = 'waiting') AS waiting,
                    count(*) FILTER (WHERE state IN ('running', 'sending')) AS running,
                    count(*) FILTER (WHERE state IN ('done', 'filed', 'read', 'none', 'no_text') AND finished_at >= now() - interval '1 hour') AS done_last_hour,
                    count(*) FILTER (WHERE state = 'failed') AS dead_letter,
                    extract(epoch FROM (now() - min(COALESCE(next_attempt, created_at)) FILTER (WHERE state = 'waiting' AND COALESCE(next_attempt, created_at) <= now())))::double precision AS oldest_waiting_seconds,
                    avg(duration_ms) FILTER (WHERE duration_ms IS NOT NULL AND updated_at >= now() - interval '24 hours')::double precision AS avg_duration_ms,
                    percentile_cont(0.95) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL AND updated_at >= now() - interval '24 hours')::double precision AS p95_duration_ms
             FROM sepia.jobs
             GROUP BY lane",
            &[],
        )?;

    let mut total_dead_letter: i64 = 0;
    for row in &lane_rows {
        let lane: String = row.get(0);
        let waiting: i64 = row.get(1);
        let running: i64 = row.get(2);
        let done_last_hour: i64 = row.get(3);
        let dead_letter: i64 = row.get(4);
        let oldest_lag: Option<f64> = row.get(5);
        let avg_ms: Option<f64> = row.get(6);
        let p95_ms: Option<f64> = row.get(7);
        total_dead_letter += dead_letter;
        lanes.insert(
            lane,
            json!({
                "waiting": waiting,
                "running": running,
                "done_last_hour": done_last_hour,
                "dead_letter": dead_letter,
                "oldest_waiting_seconds": oldest_lag.map(|s| (s.max(0.0) * 10.0).round() / 10.0),
                "avg_duration_ms": avg_ms.map(|m| m.round() as i64),
                "p95_duration_ms": p95_ms.map(|m| m.round() as i64),
            }),
        );
    }

    let source_rows = client
        .query(
            "SELECT source_key, count(*)
             FROM sepia.jobs
             WHERE source_key IS NOT NULL AND state IN ('running', 'sending')
             GROUP BY source_key
             ORDER BY 2 DESC, 1",
            &[],
        )?;
    let mut active_by_source = Map::new();
    for row in &source_rows {
        active_by_source.insert(row.get::<_, String>(0), json!(row.get::<_, i64>(1)));
    }

    Ok(json!({
        "lanes": lanes,
        "source_cap": source_cap(),
        "active_by_source": active_by_source,
        "dead_letter_total": total_dead_letter,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_map_to_expected_lanes() {
        assert_eq!(Lane::of_kind("filing"), Lane::Fast);
        assert_eq!(Lane::of_kind("file_read"), Lane::Ingest);
        assert_eq!(Lane::of_kind("scan"), Lane::Heavy);
        assert_eq!(Lane::of_kind("backup"), Lane::Heavy);
        assert_eq!(Lane::of_kind("lora_train"), Lane::Heavy);
    }
}
