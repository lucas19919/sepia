//! Lane isolation, `FOR UPDATE SKIP LOCKED` concurrent claiming, per-source concurrency caps, stale lease recovery,
//! dead-lettering, and queue metrics on `sepia.jobs`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_core::jobs::{Lane, claim_next, finish_ok, metrics, reclaim_stale, release, retry_or_dead_letter};
use sepia_schema::ensure_system_tables;
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::{Arc, Barrier};

struct Store {
    name: String,
    dsn: String,
}

impl Store {
    fn new() -> Self {
        let (name, dsn) = store::empty("jobs");
        let mut c = Client::connect(&dsn, NoTls).unwrap();
        ensure_system_tables(&mut c).unwrap();
        Self { name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

#[test]
fn lanes_isolate_heavy_from_fast_and_skip_locked_avoids_duplicate_claims() {
    let store = Store::new();
    let mut client = store.client();

    // Queue older heavy jobs first, then newer fast jobs.
    for i in 0..4 {
        client
            .execute(
                "INSERT INTO sepia.jobs (kind, lane, job_key, payload, next_attempt) VALUES ('backup', 'heavy', $1, $2, now() - interval '10 minutes')",
                &[&format!("b-{i}"), &json!({ "i": i })],
            )
            .unwrap();
    }
    for i in 0..8 {
        client
            .execute(
                "INSERT INTO sepia.jobs (kind, lane, job_key, payload, next_attempt) VALUES ('filing', 'fast', $1, $2, now() - interval '1 minute')",
                &[&format!("f-{i}"), &json!({ "i": i })],
            )
            .unwrap();
    }

    // Four concurrent fast-lane workers claim simultaneously: they only ever see fast jobs and never duplicate a claim.
    let barrier = Arc::new(Barrier::new(4));
    let mut handles = Vec::new();
    for w in 0..4 {
        let dsn = store.dsn.clone();
        let b = barrier.clone();
        handles.push(std::thread::spawn(move || {
            let mut c = Client::connect(&dsn, NoTls).unwrap();
            let mut got = Vec::new();
            b.wait();
            while let Some(job) = claim_next(&mut c, Lane::Fast, Some("filing"), "sending", &format!("w-{w}"), 8).unwrap() {
                assert_eq!(job.lane, "fast");
                assert_eq!(job.kind, "filing");
                got.push(job.id);
            }
            got
        }));
    }

    let mut all_claimed = Vec::new();
    for h in handles {
        all_claimed.extend(h.join().unwrap());
    }
    let unique: BTreeSet<i64> = all_claimed.iter().copied().collect();
    assert_eq!(all_claimed.len(), 8, "every fast job claimed exactly once");
    assert_eq!(unique.len(), 8, "no duplicate claims across concurrent SKIP LOCKED workers");

    // Heavy jobs remained untouched by fast workers.
    let heavy_waiting: i64 = client
        .query_one("SELECT count(*) FROM sepia.jobs WHERE lane = 'heavy' AND state = 'waiting'", &[])
        .unwrap()
        .get(0);
    assert_eq!(heavy_waiting, 4);
}

#[test]
fn per_source_concurrency_cap_skips_saturated_source_without_blocking_others() {
    let store = Store::new();
    let mut client = store.client();

    for i in 0..3 {
        client
            .execute(
                "INSERT INTO sepia.jobs (kind, lane, source_key, job_key, payload) VALUES ('filing', 'fast', 'drive-a', $1, $2)",
                &[&format!("a-{i}"), &json!({ "system": "drive-a", "i": i })],
            )
            .unwrap();
    }
    client
        .execute(
            "INSERT INTO sepia.jobs (kind, lane, source_key, job_key, payload) VALUES ('filing', 'fast', 'drive-b', 'b-0', $1)",
            &[&json!({ "system": "drive-b" })],
        )
        .unwrap();

    // Cap = 2 per source: first two claims take drive-a, third skips saturated drive-a and immediately claims drive-b.
    let c1 = claim_next(&mut client, Lane::Fast, Some("filing"), "sending", "w-1", 2).unwrap().unwrap();
    let c2 = claim_next(&mut client, Lane::Fast, Some("filing"), "sending", "w-2", 2).unwrap().unwrap();
    let c3 = claim_next(&mut client, Lane::Fast, Some("filing"), "sending", "w-3", 2).unwrap().unwrap();
    assert_eq!(c1.source_key.as_deref(), Some("drive-a"));
    assert_eq!(c2.source_key.as_deref(), Some("drive-a"));
    assert_eq!(c3.source_key.as_deref(), Some("drive-b"));

    // Fourth claim returns None while drive-a is still at its concurrency cap of 2.
    assert!(claim_next(&mut client, Lane::Fast, Some("filing"), "sending", "w-4", 2).unwrap().is_none());

    // Once one drive-a job finishes, the third drive-a job is claimed immediately.
    finish_ok(&mut client, c1.id, "filed", Some(&json!({ "path": "/ok" })), 42).unwrap();
    let c4 = claim_next(&mut client, Lane::Fast, Some("filing"), "sending", "w-4", 2).unwrap().unwrap();
    assert_eq!(c4.source_key.as_deref(), Some("drive-a"));
}

#[test]
fn workers_claiming_at_once_never_take_a_source_past_its_cap() {
    let store = Store::new();
    let mut client = store.client();
    client.execute("INSERT INTO sepia.jobs (kind, lane, source_key, job_key, payload) SELECT 'filing', 'fast', 'drive', 'd-' || n, '{}' FROM generate_series(1, 20) n", &[]).unwrap();
    let barrier = Arc::new(Barrier::new(8));
    let workers: Vec<_> = (0..8)
        .map(|w| {
            let (barrier, mut c) = (barrier.clone(), store.client());
            std::thread::spawn(move || {
                barrier.wait();
                claim_next(&mut c, Lane::Fast, Some("filing"), "sending", &format!("w-{w}"), 2).unwrap().is_some()
            })
        })
        .collect();
    assert_eq!(workers.into_iter().map(|w| w.join().unwrap()).filter(|took| *took).count(), 2);
}

#[test]
fn retries_dead_letter_reclaim_release_and_metrics() {
    let store = Store::new();
    let mut client = store.client();

    client
        .execute(
            "INSERT INTO sepia.jobs (kind, lane, source_key, job_key, payload, next_attempt)
             VALUES ('filing', 'fast', 'drive-a', 'j-ok', '{}', now() - interval '30 seconds'),
                    ('filing', 'fast', 'drive-a', 'j-dlq', '{}', now() - interval '20 seconds'),
                    ('backup', 'heavy', 's3', 'j-stale', '{}', now() - interval '10 seconds'),
                    ('file_read', 'ingest', 'lake', 'j-wait', '{}', now() - interval '15 seconds')",
            &[],
        )
        .unwrap();

    // Claim and complete j-ok in 120ms.
    let ok_job = claim_next(&mut client, Lane::Fast, Some("filing"), "sending", "w-1", 2).unwrap().unwrap();
    assert_eq!(ok_job.job_key.as_deref(), Some("j-ok"));
    finish_ok(&mut client, ok_job.id, "filed", None, 120).unwrap();

    // Claim j-dlq, release it cleanly (attempts back to 0), re-claim, retry once, then dead-letter it.
    let dlq = claim_next(&mut client, Lane::Fast, Some("filing"), "sending", "w-1", 2).unwrap().unwrap();
    assert_eq!(dlq.job_key.as_deref(), Some("j-dlq"));
    release(&mut client, dlq.id).unwrap();
    let dlq = claim_next(&mut client, Lane::Fast, Some("filing"), "sending", "w-1", 2).unwrap().unwrap();
    assert_eq!(dlq.attempts, 1);
    retry_or_dead_letter(&mut client, dlq.id, Some(0), "failed", "temporary error", 80).unwrap();
    let dlq = claim_next(&mut client, Lane::Fast, Some("filing"), "sending", "w-1", 2).unwrap().unwrap();
    assert_eq!(dlq.attempts, 2);
    retry_or_dead_letter(&mut client, dlq.id, None, "failed", "permanent refusal", 300).unwrap();

    // Claim j-stale, backdate started_at to simulate a crashed worker, then verify reclaim_stale recovers it.
    let stale = claim_next(&mut client, Lane::Heavy, Some("backup"), "running", "dead-worker", 2).unwrap().unwrap();
    client
        .execute("UPDATE sepia.jobs SET started_at = now() - interval '30 minutes' WHERE id = $1", &[&stale.id])
        .unwrap();
    assert_eq!(reclaim_stale(&mut client, "backup", "running", 600.0).unwrap(), 1);
    let reclaimed = claim_next(&mut client, Lane::Heavy, Some("backup"), "running", "live-worker", 2).unwrap().unwrap();
    assert_eq!(reclaimed.id, stale.id);

    // Check lane metrics: lag, durations, running, active_by_source, and dead-letter count.
    let m = metrics(&mut client);
    assert_eq!(m["lanes"]["fast"]["done_last_hour"], 1);
    assert_eq!(m["lanes"]["fast"]["dead_letter"], 1);
    assert!(m["lanes"]["fast"]["avg_duration_ms"].as_i64().unwrap() >= 120);
    assert!(m["lanes"]["fast"]["p95_duration_ms"].as_i64().unwrap() >= 120);
    assert_eq!(m["lanes"]["heavy"]["running"], 1);
    assert_eq!(m["lanes"]["ingest"]["waiting"], 1);
    assert!(m["lanes"]["ingest"]["oldest_waiting_seconds"].as_f64().unwrap() >= 10.0);
    assert_eq!(m["active_by_source"]["s3"], 1);
    assert_eq!(m["dead_letter_total"], 1);

    // Tried again and filed, it's no longer counted as failed.
    client.execute("UPDATE sepia.jobs SET state = 'sending' WHERE id = $1", &[&dlq.id]).unwrap();
    finish_ok(&mut client, dlq.id, "filed", None, 50).unwrap();
    assert_eq!(metrics(&mut client)["dead_letter_total"], 0);
    // Counts that can't be read are said to be missing, not nothing.
    client.batch_execute("ALTER TABLE sepia.jobs RENAME TO jobs_away").unwrap();
    assert!(metrics(&mut client).is_null());
}
