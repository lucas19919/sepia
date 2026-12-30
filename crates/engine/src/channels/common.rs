//! Shared primitives and the unified notification round (`run_round`) used by Slack, Teams, and Discord so each
//! carrier stays a thin transport/signature adapter with identical guard, ceiling, and audit guarantees.

use crate::actors::{self, Actor};
use crate::channels::posts::{self, Notice};
use crate::channels::shared::Shared;
use crate::channels::{Ceiling, Post, Reader, Setup};
use crate::engine::Engine;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

pub const OPEN_STATES: &str = "('open', 'in_progress', 'waiting')";

/// Carrier-specific table and column names for the shared notification loop.
#[derive(Clone, Copy)]
pub struct CarrierTables {
    pub carrier: &'static str,
    pub links_table: &'static str,
    pub user_col: &'static str,
    pub messages_table: &'static str,
    pub cursor_key: &'static str,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

pub fn new_code() -> Result<String, String> {
    // No 0, O, 1 or I, so it reads back without mistakes.
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = [0u8; 10];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char).collect())
}

pub fn refused(code: &str, message: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into() })
}

/// Answers a carrier's request with JSON.
pub fn respond(request: tiny_http::Request, status: u16, body: &Value) {
    let json = tiny_http::Header::from_bytes("Content-Type", "application/json").expect("a valid header");
    let _ = request.respond(tiny_http::Response::from_string(body.to_string()).with_status_code(status).with_header(json));
}

pub fn audit(engine: &mut Engine<'_>, carrier: &str, actor: &Actor, what: &str, args: &Value, outcome: &str) -> bool {
    engine.log_helper(actor, &format!("{carrier}.{what}"), args, outcome)
}

pub fn header<'r>(request: &'r tiny_http::Request, name: &str) -> &'r str {
    request.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str()).unwrap_or("")
}

pub fn asks_for_queue(text: &str) -> bool {
    matches!(text.trim().to_lowercase().as_str(), "queue" | "decisions" | "my queue" | "what's waiting" | "whats waiting")
}

/// The people a piece of work reaches: its owner, or everyone in its team.
pub fn recipients(engine: &mut Engine<'_>, kind: &str, owner: &str) -> Vec<String> {
    match kind {
        "person" => vec![owner.to_string()],
        "team" => engine.client.query("SELECT person FROM sepia.team_members WHERE team_id = $1 ORDER BY person", &[&owner]).map(|rows| rows.iter().map(|r| r.get(0)).collect()).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The linked people among `people`, as their accounts stand now and capped at `ceiling`, with their carrier user id
/// and whether they want a daily digest.
pub fn linked(engine: &mut Engine<'_>, tables: CarrierTables, ceiling: &Ceiling, people: &[String]) -> Vec<(Actor, String, bool)> {
    let sql = format!("SELECT person, {}, digest FROM {} WHERE person = ANY($1) AND linked_by = person ORDER BY person", tables.user_col, tables.links_table);
    let rows = engine.client.query(&sql, &[&people]).unwrap_or_default();
    let mut out = Vec::new();
    for row in rows {
        let person: String = row.get(0);
        if let Ok(actor) = actors::current(&mut engine.client, &engine.compiled.ontology, &person)
            && actor.kind == "person"
        {
            out.push((ceiling.cap(&actor), row.get(1), row.get(2)));
        }
    }
    out
}

pub fn exists(engine: &mut Engine<'_>, tables: CarrierTables, key: &str) -> bool {
    let sql = format!("SELECT 1 FROM {} WHERE key = $1", tables.messages_table);
    engine.client.query_opt(&sql, &[&key]).ok().flatten().is_some()
}

/// One round of notices on any carrier: assigned work, work that's nearly due, daily digests and waiting decisions,
/// each read through the guard as its reader, capped at the workspace's and the channel's ceilings, and queued once by
/// its key.
#[allow(clippy::too_many_arguments)]
pub fn run_round(
    engine: &mut Engine<'_>,
    tables: CarrierTables,
    setup: &Setup<'_>,
    ceiling: &Ceiling,
    near_due_hours: i64,
    digest_hour: i64,
    channels: &[Shared],
    mut enqueue: impl FnMut(&mut Engine<'_>, &str, &Reader<'_>, &str, &str, &Post) -> bool,
    mut enqueue_nothing: impl FnMut(&mut Engine<'_>, &str, &Actor, &str, &str),
) -> Result<usize, &'static str> {
    let mut queued = 0;
    let cursor = engine
        .client
        .query_opt("SELECT value FROM sepia.settings WHERE key = $1", &[&tables.cursor_key])
        .ok()
        .flatten()
        .map(|r| r.get::<_, Value>(0));
    let Ok(latest) = engine.client.query_one("SELECT COALESCE((SELECT max(id) FROM sepia.work_events), 0), COALESCE((SELECT max(id) FROM sepia.runs), 0)", &[]) else {
        return Err("store_unreachable");
    };
    let (last_event, last_run): (i64, i64) = (latest.get(0), latest.get(1));
    let (from_event, from_run) = match &cursor {
        Some(c) => (c["events"].as_i64().unwrap_or(last_event), c["runs"].as_i64().unwrap_or(last_run)),
        None => (last_event, last_run),
    };
    let readers: Vec<(Actor, &Shared)> = channels.iter().map(|c| (c.ceiling.reader(tables.carrier, &c.id), c)).collect();

    // New work: an item opened with an owner, or handed to someone. Whoever did it isn't told what they did.
    let assigned = engine
        .client
        .query(
            &format!(
                "SELECT e.id, e.item_id, e.actor, w.owner_kind, w.owner FROM sepia.work_events e JOIN sepia.work_items w ON w.id = e.item_id
                 WHERE e.id > $1 AND e.id <= $2 AND w.state IN {OPEN_STATES} AND w.owner_kind IN ('person', 'team')
                   AND (e.kind = 'opened' OR (e.kind = 'assigned' AND e.text = w.owner_kind || ':' || w.owner)) ORDER BY e.id"
            ),
            &[&from_event, &last_event],
        )
        .unwrap_or_default();
    for row in assigned {
        let (event, item, by, kind, owner): (i64, i64, String, String, String) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4));
        let people = recipients(engine, &kind, &owner);
        for (person, user, _) in linked(engine, tables, ceiling, &people) {
            let key = format!("assigned-{event}-{}", person.id);
            if person.id == by || exists(engine, tables, &key) {
                continue;
            }
            if let Some(post) = posts::work(engine, setup, &Reader::Person(&person), item, Notice::Assigned) {
                queued += enqueue(engine, &key, &Reader::Person(&person), &user, "assigned", &post) as usize;
            }
        }
        for (reader, shared) in &readers {
            if kind != "team" || shared.team.as_deref() != Some(owner.as_str()) {
                continue;
            }
            let key = format!("assigned-{event}-to-{}", shared.id);
            if exists(engine, tables, &key) {
                continue;
            }
            if let Some(post) = posts::work(engine, setup, &Reader::Channel(reader), item, Notice::Assigned) {
                queued += enqueue(engine, &key, &Reader::Channel(reader), &shared.id, "assigned", &post) as usize;
            }
        }
    }

    // Near due. Work past its due time is handled by `crate::pings`.
    let due = engine
        .client
        .query(
            &format!(
                "SELECT id, owner_kind, owner, extract(epoch FROM due_at)::bigint FROM sepia.work_items
                 WHERE state IN {OPEN_STATES} AND owner_kind IN ('person', 'team') AND due_at IS NOT NULL AND due_at >= now() AND due_at < now() + make_interval(hours => $1::int)
                 ORDER BY due_at LIMIT 1000"
            ),
            &[&(near_due_hours as i32)],
        )
        .unwrap_or_default();
    for row in due {
        let (item, kind, owner, due_at): (i64, String, String, i64) = (row.get(0), row.get(1), row.get(2), row.get(3));
        let people = recipients(engine, &kind, &owner);
        for (person, user, digest) in linked(engine, tables, ceiling, &people) {
            let key = format!("due-{item}-{due_at}-{}", person.id);
            if digest || exists(engine, tables, &key) {
                continue;
            }
            if let Some(post) = posts::work(engine, setup, &Reader::Person(&person), item, Notice::Due) {
                queued += enqueue(engine, &key, &Reader::Person(&person), &user, "due", &post) as usize;
            }
        }
    }

    // The day's digests, for whoever asked for them instead.
    let today = engine.client.query_one("SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD'), extract(hour FROM now() AT TIME ZONE 'UTC')::bigint", &[]).ok();
    if let Some(today) = today
        && today.get::<_, i64>(1) >= digest_hour
    {
        let date: String = today.get(0);
        let wanting_sql = format!("SELECT person FROM {} WHERE digest", tables.links_table);
        let wanting: Vec<String> = engine.client.query(&wanting_sql, &[]).map(|rows| rows.iter().map(|r| r.get(0)).collect()).unwrap_or_default();
        for (person, user, _) in linked(engine, tables, ceiling, &wanting) {
            let key = format!("digest-{date}-{}", person.id);
            if exists(engine, tables, &key) {
                continue;
            }
            match posts::digest(engine, setup, &person, &person.id.clone(), near_due_hours) {
                Some(post) => queued += enqueue(engine, &key, &Reader::Person(&person), &user, "digest", &post) as usize,
                None => enqueue_nothing(engine, &key, &person, &user, "digest"),
            }
        }
    }

    // Decisions waiting, as their decision view, for each linked person who may decide them, and each channel that
    // gets decisions and may read them.
    let runs: Vec<i64> = engine
        .client
        .query("SELECT id FROM sepia.runs WHERE id > $1 AND id <= $2 AND state = 'waiting' ORDER BY id", &[&from_run, &last_run])
        .map(|rows| rows.iter().map(|r| r.get(0)).collect())
        .unwrap_or_default();
    if !runs.is_empty() {
        let everyone_sql = format!("SELECT person FROM {}", tables.links_table);
        let everyone: Vec<String> = engine.client.query(&everyone_sql, &[]).map(|rows| rows.iter().map(|r| r.get(0)).collect()).unwrap_or_default();
        let people = linked(engine, tables, ceiling, &everyone);
        for run in runs {
            for (person, user, _) in &people {
                let key = format!("approval-{run}-{}", person.id);
                if exists(engine, tables, &key) {
                    continue;
                }
                if let Some(post) = posts::decision(engine, setup, &Reader::Person(person), run, true) {
                    queued += enqueue(engine, &key, &Reader::Person(person), user, "approval", &post) as usize;
                }
            }
            for (reader, shared) in &readers {
                let key = format!("approval-{run}-to-{}", shared.id);
                if !shared.decisions || exists(engine, tables, &key) {
                    continue;
                }
                if let Some(post) = posts::decision(engine, setup, &Reader::Channel(reader), run, true) {
                    queued += enqueue(engine, &key, &Reader::Channel(reader), &shared.id, "approval", &post) as usize;
                }
            }
        }
    }

    let cursor = json!({ "events": last_event, "runs": last_run });
    let _ = engine.client.execute("INSERT INTO sepia.settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&tables.cursor_key, &cursor]);
    Ok(queued)
}
