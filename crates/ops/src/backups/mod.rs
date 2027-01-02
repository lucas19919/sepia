//! Backups of the store, the data folder and the managed services' volumes, encrypted with age and sent with restic.
//! Sepia keeps only the public half of the recovery key. The newest backup is also encrypted to a sealed key of its
//! own, for the weekly restore check, so a stolen server can read that one and no older one.

pub mod dest;
pub mod tools;

use sepia_engine::Engine;
use sepia_engine::actors::Actor;
use crate::managed::{self, Problem, Secret, Step};
use sepia_engine::manager;
use dest::Dest;
use sepia_gateway::sealed::{self, Key, Sealed};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tools::{Counts, tools};

/// The connector a destination is read with.
pub const CONNECTOR: &str = "restic";

/// Where Sepia's data folder is, to back up with the store, and the managed services' volumes, mounted read-only.
const DATA_ENV: &str = "SEPIA_BACKUP_DATA";
const MANAGED_DATA_ENV: &str = "SEPIA_BACKUP_MANAGED_DATA";

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// Every table's rows in the store, as backup.sh counts them: `schema.table` to how many, outside Postgres's own.
pub fn count(client: &mut impl postgres::GenericClient) -> Result<Counts, postgres::Error> {
    let tables = client.query(
        "SELECT n.nspname, c.relname FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE c.relkind IN ('r', 'p') AND n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname NOT LIKE 'pg\\_%'
         ORDER BY n.nspname, c.relname",
        &[],
    )?;
    let mut counts = Counts::new();
    for t in tables {
        let (schema, name): (String, String) = (t.get(0), t.get(1));
        let n: i64 = client.query_one(&format!("SELECT count(*) FROM \"{}\".\"{}\"", schema.replace('"', "\"\""), name.replace('"', "\"\"")), &[])?.get(0);
        counts.insert(format!("{schema}.{name}"), n);
    }
    Ok(counts)
}

fn counts_tsv(counts: &Counts) -> String {
    counts.iter().map(|(t, n)| format!("{t}\t{n}\n")).collect()
}

fn read_tsv(text: &str) -> Counts {
    text.lines().filter_map(|l| l.split_once('\t')).filter_map(|(t, n)| Some((t.to_string(), n.trim().parse().ok()?))).collect()
}

fn sha256_file(path: &Path) -> Option<String> {
    use sha2::Digest as _;
    let bytes = std::fs::read(path).ok()?;
    Some(format!("{:x}", sha2::Sha256::digest(&bytes)))
}

// --- Settings --------------------------------------------------------------------------------------------------------

pub struct Settings {
    pub recipient: Option<String>,
    pub daily: i32,
    pub weekly: i32,
    pub monthly: i32,
    pub hour: i32,
    pub check_weekday: i32,
    pub started: bool,
}

pub fn settings(client: &mut postgres::Client) -> Settings {
    let val = client
        .query_opt("SELECT value FROM sepia.settings WHERE key = 'backups'", &[])
        .ok()
        .flatten()
        .map(|r| r.get::<_, Value>(0))
        .unwrap_or_else(|| json!({}));
    Settings {
        recipient: val["recipient"].as_str().map(str::to_string),
        daily: val["keep_daily"].as_i64().unwrap_or(14) as i32,
        weekly: val["keep_weekly"].as_i64().unwrap_or(8) as i32,
        monthly: val["keep_monthly"].as_i64().unwrap_or(12) as i32,
        hour: val["hour"].as_i64().unwrap_or(3) as i32,
        check_weekday: val["check_weekday"].as_i64().unwrap_or(0) as i32,
        started: val["started"].as_bool().unwrap_or(false),
    }
}

fn save_settings(client: &mut postgres::Client, s: &Settings, by: &str) -> Result<u64, postgres::Error> {
    let val = json!({
        "recipient": s.recipient,
        "keep_daily": s.daily,
        "keep_weekly": s.weekly,
        "keep_monthly": s.monthly,
        "hour": s.hour,
        "check_weekday": s.check_weekday,
        "started": s.started,
        "changed_by": by,
    });
    client.execute(
        "INSERT INTO sepia.settings (key, value) VALUES ('backups', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
        &[&val],
    )
}

/// Checks a step that changes backups: a person on Sepia's screens who may manage sources. Logs it either way.
fn changing(engine: &mut Engine<'_>, actor: &Actor, step: &str, asked: &Value) -> Result<(), Value> {
    let screens = actor.kind == "person" && actor.via.is_none() && engine.through().is_none();
    if !screens {
        engine.log_helper(actor, step, asked, "refused");
        return Err(no(
            "signed_in_person_only",
            "Backups are set up, run, checked and changed by a person signed in to Sepia, never an agent or an AI working for them.",
            "Ask the person to do it in Backups, signed in as themselves.",
        ));
    }
    manager::sourcing(engine, actor, step, asked).map_err(|mut e| {
        if e["error"] == "not_a_data_manager" {
            e["message"] = json!("Backups are for whoever may manage sources and has Build, because a backup holds everything.");
        }
        e
    })
}

/// Checks someone may see backups, and logs that they looked.
fn looking(engine: &mut Engine<'_>, actor: &Actor, step: &str) -> Result<(), Value> {
    manager::sourcing(engine, actor, step, &json!({})).map_err(|_| no("not_found", "There's nothing here.", "Ask whoever manages Sepia."))
}

/// `POST /api/backups/key`: `{ "recipient": "age1…" }`, the public half of the recovery key the person's browser made
/// and downloaded. The private half never reaches Sepia.
pub fn set_key(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let recipient = body["recipient"].as_str().unwrap_or_default().trim().to_string();
    if let Err(no) = changing(engine, actor, "backups.key", &json!({ "recipient": recipient })) {
        return no;
    }
    if recipient.starts_with("AGE-SECRET-KEY") {
        return no("private_half", "That's the private half of the key, which never goes to Sepia. It wasn't kept.", "Keep that file off this server. Give only the line that starts with age1.");
    }
    if !dest::is_age_recipient(&recipient) {
        return no("bad_recipient", "That isn't an age public key.", "Give the line from the key file that starts with age1, 62 characters long.");
    }
    let mut s = settings(&mut engine.client);
    s.recipient = Some(recipient.clone());
    match save_settings(&mut engine.client, &s, &actor.id) {
        Ok(_) => json!({ "ok": true, "recipient": recipient }),
        Err(_) => no("not_kept", "The key couldn't be kept.", "Try again in a minute."),
    }
}

/// `POST /api/backups/settings`: `{ "start": true }` starts the nightly backups, and `{ "daily", "weekly", "monthly" }`
/// changes how many are kept.
pub fn set(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let asked = json!({ "start": body["start"], "daily": body["daily"], "weekly": body["weekly"], "monthly": body["monthly"] });
    if let Err(no) = changing(engine, actor, "backups.settings", &asked) {
        return no;
    }
    let now = settings(&mut engine.client);
    let keep = |k: &str, was: i32| match body.get(k) {
        None | Some(Value::Null) => Ok(was),
        Some(v) => v.as_i64().filter(|n| (1..=1000).contains(n)).map(|n| n as i32).ok_or(()),
    };
    let (Ok(daily), Ok(weekly), Ok(monthly)) = (keep("daily", now.daily), keep("weekly", now.weekly), keep("monthly", now.monthly)) else {
        return no("bad_keep", "What's kept is a whole number of backups, from 1.", "Give daily, weekly and monthly as numbers, such as 14, 8 and 12.");
    };
    let start = body["start"].as_bool().unwrap_or(now.started);
    if start && now.recipient.is_none() {
        return no("no_key", "Backups can't start without a recovery key.", "Make the recovery key in Backups first.");
    }
    if start && active(&mut engine.client).is_empty() {
        return no("no_destination", "Backups can't start without somewhere to go.", "Add a destination in Backups first.");
    }
    let mut s = settings(&mut engine.client);
    s.daily = daily;
    s.weekly = weekly;
    s.monthly = monthly;
    s.started = start;
    match save_settings(&mut engine.client, &s, &actor.id) {
        Ok(_) => json!({ "ok": true, "started": start, "keep": { "daily": daily, "weekly": weekly, "monthly": monthly } }),
        Err(_) => no("not_kept", "The change couldn't be kept.", "Try again in a minute."),
    }
}

// --- Destinations ----------------------------------------------------------------------------------------------------

/// The active destinations, by source.
fn active(client: &mut postgres::Client) -> Vec<String> {
    client.query("SELECT source FROM sepia.backup_destinations WHERE active AND removed_at IS NULL ORDER BY added_at", &[]).unwrap_or_default().iter().map(|r| r.get(0)).collect()
}

/// A destination's login, opened.
fn open_dest(client: &mut postgres::Client, source: &str) -> Result<Dest, Problem> {
    let key = Key::from_env().map_err(|why| Problem::new("no_secrets_key", why.message(), sealed::HOW_TO_SET))?;
    let row = client
        .query_opt("SELECT key_id, nonce, sealed FROM sepia.source_logins WHERE source = $1 AND connector = $2", &[&source, &CONNECTOR])
        .ok()
        .flatten()
        .ok_or_else(|| Problem::new("no_login", format!("{source} has no login."), "Add the destination again in Backups."))?;
    let sealed = Sealed { key_id: row.get(0), nonce: row.get(1), sealed: row.get(2) };
    let text = key.open(&sealed::source_login(source, CONNECTOR), &sealed).ok_or_else(|| Problem::new("login_unopened", format!("{source}'s login doesn't open with this server's key."), "Add the destination again in Backups."))?;
    Dest::from_sealed(&text).ok_or_else(|| Problem::new("login_unread", format!("{source}'s login couldn't be read."), "Add the destination again in Backups."))
}

/// Why a destination may not be reached from here: in production, a private host only once it's pinned for its source.
fn refused(client: &mut postgres::Client, source: &str, dest: &Dest) -> Option<Problem> {
    refused_in(client, source, dest, sepia_gateway::hosts::in_production())
}

/// The same, in production or not as `production` says, which a test can't set for the whole process.
pub fn refused_in(client: &mut postgres::Client, source: &str, dest: &Dest, production: bool) -> Option<Problem> {
    let (host, port) = dest.host_port();
    sepia_engine::peers::refused_in(client, source, &host, port, production).map(|why| {
        Problem::new(
            "private_not_pinned",
            format!("This destination can't be used: {why}."),
            format!("Pin {host}:{port} for {source} in Build's Data, signed in, or use an address on the internet."),
        )
    })
}

/// The steps a destination is checked with, as Add destination shows them: reach, sign in, write, read and delete.
pub fn probe(client: &mut postgres::Client, source: &str, dest: &Dest) -> Vec<Step> {
    let t = tools();
    let mut steps = Vec::new();
    let reach = refused(client, source, dest).map(Err).unwrap_or_else(|| t.reach(dest));
    let name = ".sepia-check";
    let checks: [(&'static str, &str); 5] = [("reach", "Reach the address"), ("sign_in", "Sign in"), ("write", "Write a test file"), ("read", "Read it back"), ("delete", "Delete it")];
    let mut outcome = vec![reach];
    for (step, label) in checks {
        let done = match step {
            "reach" => outcome.remove(0),
            "sign_in" => t.sign_in(dest),
            "write" => t.put(dest, name, b"sepia"),
            "read" => t.get(dest, name).and_then(|b| if b == b"sepia" { Ok(()) } else { Err(Problem::new("read", "What came back isn't what was written.", "Check nothing else changes files in the folder.")) }),
            _ => t.delete(dest, name),
        };
        match done {
            Ok(()) => steps.push(Step::passed(step, label)),
            Err(p) => {
                steps.push(Step::failed(step, label, format!("{} {}", p.message, p.fix)));
                break;
            }
        }
    }
    steps
}

/// The next free destination source's name.
pub fn next_source(client: &mut postgres::Client) -> String {
    let n: i64 = client.query_one("SELECT count(*) FROM sepia.backup_destinations", &[]).map(|r| r.get(0)).unwrap_or(0);
    let mut i = n + 1;
    loop {
        let name = format!("backup_{i}");
        let taken = client.query_opt("SELECT 1 FROM sepia.backup_destinations WHERE source = $1 UNION SELECT 1 FROM sepia.source_logins WHERE source = $1", &[&name]).ok().flatten().is_some();
        if !taken {
            return name;
        }
        i += 1;
    }
}

/// Checks a destination with the login typed for it, and seals it if every step passes: what Add destination's Check
/// does, and what a sealing link for a destination does. `active` makes it used at once.
pub fn seal_destination(engine: &mut Engine<'_>, actor: &Actor, source: &str, kind: &str, label: &str, login: &Value, active: bool) -> Value {
    let dest = match Dest::compose(kind, login) {
        Ok(d) => d,
        Err(no) => return no,
    };
    if let Some(p) = refused(&mut engine.client, source, &dest) {
        return p.json();
    }
    let steps = probe(&mut engine.client, source, &dest);
    let ok = steps.iter().all(|s| s.ok);
    let shown: Vec<Value> = steps.iter().map(Step::json).collect();
    if !ok {
        return json!({ "ok": false, "steps": shown, "source": source });
    }
    if let Err(no) = sepia_engine::logins::seal_login(engine, actor, source, CONNECTOR, kind, &dest.sealed_text()) {
        return no;
    }
    let label = if label.trim().is_empty() { dest.line() } else { label.trim().chars().take(80).collect() };
    let kept = engine.client.execute(
        "INSERT INTO sepia.backup_destinations (source, label, kind, active, added_by, last_ok_at) VALUES ($1, $2, $3, $4, $5, now())
         ON CONFLICT (source) DO UPDATE SET label = EXCLUDED.label, kind = EXCLUDED.kind, active = EXCLUDED.active OR sepia.backup_destinations.active, last_ok_at = now(), last_error = NULL, removed_at = NULL",
        &[&source, &label, &kind, &active, &actor.id],
    );
    if kept.is_err() {
        return no("not_kept", "The destination couldn't be kept.", "Try again in a minute.");
    }
    json!({ "ok": true, "sealed": true, "steps": shown, "source": source, "line": dest.line() })
}

/// `POST /api/backups/destinations`: `{ "do": "check", "kind", "label", "login" }` checks and seals one;
/// `{ "do": "add", "source" }` uses it from tonight; `{ "do": "here" }` makes a bucket in the storage on this server
/// and uses it; `{ "do": "remove", "source" }` stops using one.
pub fn destinations(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let step = body["do"].as_str().unwrap_or_default();
    let kind = body["kind"].as_str().unwrap_or_default();
    let asked = json!({ "do": step, "kind": kind, "label": body["label"], "source": body["source"] });
    if let Err(no) = changing(engine, actor, "backups.destination", &asked) {
        return no;
    }
    match step {
        "check" => {
            if kind == "here" || !dest::KINDS.contains(&kind) {
                return no("bad_kind", format!("`{kind}` isn't a kind of destination to sign in to."), "Use s3, sftp, storagebox or webdav, or do: here for the storage on this server.");
            }
            let source = body["source"].as_str().filter(|s| s.starts_with("backup_") && sepia_engine::sources::is_a_plain_name(s)).map(str::to_string).unwrap_or_else(|| next_source(&mut engine.client));
            seal_destination(engine, actor, &source, kind, body["label"].as_str().unwrap_or_default(), &body["login"], false)
        }
        "add" | "remove" => {
            let source = body["source"].as_str().unwrap_or_default();
            let sql = if step == "add" { "UPDATE sepia.backup_destinations SET active = true, removed_at = NULL WHERE source = $1" } else { "UPDATE sepia.backup_destinations SET active = false, removed_at = now() WHERE source = $1" };
            match engine.client.execute(sql, &[&source]) {
                Ok(1) => json!({ "ok": true, "source": source }),
                _ => no("no_such_destination", format!("There's no destination `{source}`."), "Check it first."),
            }
        }
        "here" => here(engine, actor),
        _ => no("bad_step", format!("`{step}` isn't a step for a destination."), "Send do: check, add, here or remove."),
    }
}

/// The storage on this server as a destination: a bucket of its own in Garage, through the Provisioner.
fn here(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if managed::running_for(&mut engine.client, "blob_store").is_none() && managed::resource(&mut engine.client, "garage", "backups").is_none() {
        return no("storage_off", "Storage on this server is off.", "Turn it on in Build's Apps, under Systems, first.");
    }
    let made = managed::turn_on(engine, actor, "garage", &json!({ "name": "backups", "capability": "backup_store" }));
    keep_here(engine, actor, made)
}

/// The storage on this server as a destination, added by an AI over Build's `add_backup_destination`: only once
/// a person has turned that storage on, since it needs no login and gives the server no more space.
pub(crate) fn here_by_ai(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    let made = managed::backups_bucket(engine, actor);
    keep_here(engine, actor, made)
}

/// Uses the bucket Backups was given in the storage on this server, from tonight.
fn keep_here(engine: &mut Engine<'_>, actor: &Actor, made: Value) -> Value {
    if made.get("error").is_some() {
        return made;
    }
    let source = made["resource"]["source"].as_str().unwrap_or("backup_here").to_string();
    let kept = engine.client.execute(
        "INSERT INTO sepia.backup_destinations (source, label, kind, active, added_by, last_ok_at) VALUES ($1, 'Storage on this server', 'here', true, $2, now())
         ON CONFLICT (source) DO UPDATE SET active = true, removed_at = NULL",
        &[&source, &actor.id],
    );
    match kept {
        Ok(_) => json!({ "ok": true, "source": source, "line": "Run by Sepia", "note": "Lost with this server. Keep another destination." }),
        Err(_) => no("not_kept", "The destination couldn't be kept.", "Try again in a minute."),
    }
}

// --- What Backups shows ----------------------------------------------------------------------------------------------

/// `GET /api/backups`: everything Backups shows, for whoever may manage sources. Nobody else is told there's anything.
pub fn overview(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Err(no) = looking(engine, actor, "backups.list") {
        return no;
    }
    let s = settings(&mut engine.client);
    let c = &mut engine.client;
    let backups: Vec<Value> = c
        .query(
            "SELECT b.id, b.stamp, b.state, b.started_at::text, b.finished_at::text, b.contents, b.size_bytes, b.tables, b.rows_counted, b.sent, b.problem,
                    (SELECT json_build_object('id', k.id, 'ok', k.ok, 'at', k.finished_at::text, 'dismissed', k.dismissed_at IS NOT NULL) FROM sepia.backup_checks k WHERE k.backup_id = b.id ORDER BY k.id DESC LIMIT 1)
             FROM sepia.backups b ORDER BY b.id DESC LIMIT 40",
            &[],
        )
        .unwrap_or_default()
        .iter()
        .map(|r| {
            let sent: Value = r.get(9);
            let to = sent.as_object().map(|m| m.values().filter(|v| v["ok"] == true).count()).unwrap_or(0);
            let failed: Vec<Value> = sent.as_object().into_iter().flatten().filter(|(_, v)| v["ok"] != true).map(|(k, v)| json!({ "source": k, "said": v["said"] })).collect();
            json!({
                "id": r.get::<_, i64>(0), "stamp": r.get::<_, String>(1), "state": r.get::<_, String>(2), "started_at": r.get::<_, String>(3), "finished_at": r.get::<_, Option<String>>(4),
                "contents": r.get::<_, Vec<String>>(5), "size": r.get::<_, Option<i64>>(6), "tables": r.get::<_, Option<i32>>(7), "rows": r.get::<_, Option<i64>>(8),
                "sent_to": to, "sent_of": sent.as_object().map(|m| m.len()).unwrap_or(0), "not_sent": failed, "problem": r.get::<_, Option<String>>(10),
                "check": r.get::<_, Option<Value>>(11),
            })
        })
        .collect();
    let dests: Vec<Value> = c
        .query("SELECT source, label, kind, active, last_ok_at::text, last_error, used_bytes FROM sepia.backup_destinations WHERE removed_at IS NULL ORDER BY added_at", &[])
        .unwrap_or_default()
        .iter()
        .map(|r| {
            let source: String = r.get(0);
            json!({ "source": source, "label": r.get::<_, String>(1), "kind": r.get::<_, String>(2), "active": r.get::<_, bool>(3), "last_ok_at": r.get::<_, Option<String>>(4), "last_error": r.get::<_, Option<String>>(5), "used": r.get::<_, Option<i64>>(6) })
        })
        .collect();
    let mut dests = dests;
    for d in &mut dests {
        let source = d["source"].as_str().unwrap_or_default().to_string();
        if let Ok(dest) = open_dest(c, &source) {
            d["line"] = json!(dest.line());
        }
        d["pinned"] = sepia_engine::peers::line(c, &source);
    }
    let last_check = c
        .query_opt("SELECT k.ok, k.finished_at::text, k.tables, k.matched, b.stamp FROM sepia.backup_checks k JOIN sepia.backups b ON b.id = k.backup_id WHERE k.finished_at IS NOT NULL ORDER BY k.id DESC LIMIT 1", &[])
        .ok()
        .flatten()
        .map(|r| json!({ "ok": r.get::<_, Option<bool>>(0), "at": r.get::<_, String>(1), "tables": r.get::<_, Option<i32>>(2), "matched": r.get::<_, Option<i32>>(3), "backup": r.get::<_, String>(4) }));
    let next = c
        .query_one(
            "SELECT (CASE WHEN now() < date_trunc('day', now()) + make_interval(hours => $1) THEN date_trunc('day', now()) ELSE date_trunc('day', now()) + interval '1 day' END + make_interval(hours => $1))::text,
                    (date_trunc('day', now()) + make_interval(days => ((7 + $2 - extract(dow FROM now())::int) % 7)) + make_interval(hours => $1))::text",
            &[&s.hour, &s.check_weekday],
        )
        .map(|r| json!({ "backup": r.get::<_, String>(0), "check": r.get::<_, String>(1) }))
        .unwrap_or(Value::Null);
    let storage = managed::running_for(c, "blob_store").map(|r| json!({ "state": r.state, "details": r.details }));
    json!({
        "recipient": s.recipient,
        "started": s.started,
        "keep": { "daily": s.daily, "weekly": s.weekly, "monthly": s.monthly },
        "hour": s.hour,
        "check_weekday": s.check_weekday,
        "next": if s.started { next } else { Value::Null },
        "backups": backups,
        "last_check": last_check,
        "destinations": dests,
        "storage_here": storage,
        "running": running(c),
    })
}

/// Whether a backup or a check is running now.
fn running(client: &mut postgres::Client) -> bool {
    client
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM sepia.backups WHERE state = 'running' AND started_at > now() - interval '6 hours')
                 OR EXISTS (SELECT 1 FROM sepia.backup_checks WHERE finished_at IS NULL AND started_at > now() - interval '6 hours')",
            &[],
        )
        .map(|r| r.get(0))
        .unwrap_or(false)
}

/// `GET /api/backups/checks/<id>`: one check's steps and tables, for its decision. Counts only, never a row's values.
pub fn check_view(engine: &mut Engine<'_>, actor: &Actor, id: i64) -> Value {
    if let Err(no) = looking(engine, actor, "backups.check.open") {
        return no;
    }
    let row = engine.client.query_opt(
        "SELECT k.id, k.ok, k.started_at::text, k.finished_at::text, k.tables, k.matched, k.mismatched, k.steps, k.problem, k.from_source, b.stamp, b.size_bytes, b.sent, k.dismissed_at IS NOT NULL, b.id
         FROM sepia.backup_checks k JOIN sepia.backups b ON b.id = k.backup_id WHERE k.id = $1",
        &[&id],
    );
    let Ok(Some(r)) = row else { return no("not_found", "There's nothing here.", "Open Backups.") };
    let backup_id: i64 = r.get(14);
    let newer = engine
        .client
        .query_opt("SELECT b.stamp FROM sepia.backup_checks k JOIN sepia.backups b ON b.id = k.backup_id WHERE k.ok AND b.id > $1 ORDER BY b.id DESC LIMIT 1", &[&backup_id])
        .ok()
        .flatten()
        .map(|n| n.get::<_, String>(0));
    let sent: Value = r.get(12);
    json!({
        "id": r.get::<_, i64>(0), "ok": r.get::<_, Option<bool>>(1), "started_at": r.get::<_, String>(2), "finished_at": r.get::<_, Option<String>>(3),
        "tables": r.get::<_, Option<i32>>(4), "matched": r.get::<_, Option<i32>>(5), "mismatched": r.get::<_, Value>(6), "steps": r.get::<_, Value>(7), "problem": r.get::<_, Option<String>>(8),
        "from": r.get::<_, Option<String>>(9), "backup": r.get::<_, String>(10), "size": r.get::<_, Option<i64>>(11),
        "sent_to": sent.as_object().map(|m| m.values().filter(|v| v["ok"] == true).count()).unwrap_or(0), "sent_of": sent.as_object().map(|m| m.len()).unwrap_or(0),
        "dismissed": r.get::<_, bool>(13), "newer_ok": newer,
    })
}

/// `POST /api/backups/checks/<id>/dismiss`: a failed check that's understood, out of Decisions.
pub fn dismiss(engine: &mut Engine<'_>, actor: &Actor, id: i64) -> Value {
    if let Err(no) = changing(engine, actor, "backups.check.dismiss", &json!({ "check": id })) {
        return no;
    }
    match engine.client.execute("UPDATE sepia.backup_checks SET dismissed_at = now(), dismissed_by = $2 WHERE id = $1 AND ok IS NOT TRUE AND dismissed_at IS NULL", &[&id, &actor.id]) {
        Ok(1) => json!({ "ok": true }),
        _ => no("not_found", "There's no failed check waiting with that number.", "Open Backups."),
    }
}

/// What waits in Decisions, for whoever may manage sources: each failed restore check until it's dismissed, with whether a
/// newer backup has passed since, and each backup in the last week that reached no destination, until one does.
pub fn waiting(engine: &mut Engine<'_>, actor: &Actor) -> Vec<Value> {
    if !manager::may_source(engine, actor) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let rows = engine
        .client
        .query(
            "SELECT k.id, k.finished_at::text, b.stamp, k.tables, k.matched, k.problem FROM sepia.backup_checks k JOIN sepia.backups b ON b.id = k.backup_id
             WHERE k.ok = false AND k.dismissed_at IS NULL
             ORDER BY k.id DESC LIMIT 20",
            &[],
        )
        .unwrap_or_default();
    for r in rows {
        let id: i64 = r.get(0);
        out.push(json!({
            "key": format!("backup:check:{id}"),
            "kind": "backup",
            "title": "Restore check failed",
            "since": r.get::<_, Option<String>>(1),
            "backup": r.get::<_, String>(2),
            "tables": r.get::<_, Option<i32>>(3),
            "matched": r.get::<_, Option<i32>>(4),
            "problem": r.get::<_, Option<String>>(5),
            "from": { "kind": "sepia" },
            "opens": { "backup_check": id },
        }));
    }
    let failed = engine
        .client
        .query("SELECT id, started_at::text, stamp, problem FROM sepia.backups WHERE state = 'failed' AND started_at > now() - interval '7 days' ORDER BY id DESC LIMIT 5", &[])
        .unwrap_or_default();
    for r in failed {
        let id: i64 = r.get(0);
        // A later backup that went out settles it.
        let settled = engine.client.query_opt("SELECT 1 FROM sepia.backups WHERE id > $1 AND state = 'done'", &[&id]).ok().flatten().is_some();
        if settled {
            continue;
        }
        out.push(json!({
            "key": format!("backup:run:{id}"),
            "kind": "backup",
            "title": "Backup reached no destination",
            "since": r.get::<_, String>(1),
            "backup": r.get::<_, String>(2),
            "problem": r.get::<_, Option<String>>(3),
            "from": { "kind": "sepia" },
            "opens": { "backup_run": id },
        }));
    }
    out
}

// --- Running a backup ------------------------------------------------------------------------------------------------

/// The store's address, as the engine reads it, for the programs a backup runs.
fn store_config(store: &str) -> Result<postgres::Config, Problem> {
    store.parse::<postgres::Config>().map_err(|_| Problem::new("bad_store", "The store's address couldn't be read.", "Check SEPIA_STORE."))
}

fn dir_of(env: &str) -> Option<PathBuf> {
    std::env::var(env).ok().filter(|d| !d.trim().is_empty()).map(PathBuf::from).filter(|d| d.is_dir())
}

/// What a backup holds besides the store: Sepia's data folder, and each managed service's volumes it's given.
fn contents() -> Vec<String> {
    let mut out = vec!["store".to_string()];
    if dir_of(DATA_ENV).is_some() {
        out.push("files".to_string());
    }
    if let Some(dir) = dir_of(MANAGED_DATA_ENV) {
        let mut found: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
        found.sort();
        for kind in found {
            out.push(match kind.as_str() {
                "garage" => "storage".to_string(),
                "stalwart" => "mail".to_string(),
                other => other.to_string(),
            });
        }
    }
    out
}

/// Makes a backup now and sends it to every active destination, then thins out each. `started_by` is the person who
/// asked, or none for the schedule. Gives the backup's id; what went wrong is kept on its row in Sepia's own words.
fn back_up(client: &mut postgres::Client, store: &str, started_by: Option<&str>) -> Result<i64, Problem> {
    let s = settings(client);
    let recipient = s.recipient.clone().ok_or_else(|| Problem::new("no_key", "There's no recovery key yet.", "Make it in Backups."))?;
    let dests = active(client);
    if dests.is_empty() {
        return Err(Problem::new("no_destination", "There's nowhere to send a backup.", "Add a destination in Backups."));
    }
    let stamp: String = client.query_one("SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYYMMDD\"T\"HH24MISS\"Z\"')", &[]).map(|r| r.get(0)).unwrap_or_default();
    let held = contents();
    let id: i64 = client
        .query_one("INSERT INTO sepia.backups (stamp, started_by, contents) VALUES ($1, $2, $3) RETURNING id", &[&stamp, &started_by, &held])
        .map_err(|_| Problem::new("not_kept", "The backup couldn't be started.", "Try again in a minute."))?
        .get(0);
    let made = make(store, &stamp, &recipient);
    let (archive, counts, check_identity, work) = match made {
        Ok(m) => m,
        Err(p) => {
            let _ = client.execute("UPDATE sepia.backups SET state = 'failed', finished_at = now(), problem = $2 WHERE id = $1", &[&id, &format!("{} {}", p.message, p.fix)]);
            return Err(p);
        }
    };
    let size = std::fs::metadata(&archive).map(|m| m.len() as i64).ok();
    let name = format!("sepia-{stamp}.tar.age");
    let mut sent = serde_json::Map::new();
    for source in &dests {
        let outcome = open_dest(client, source).and_then(|dest| {
            if let Some(p) = refused(client, source, &dest) {
                return Err(p);
            }
            let snapshot = tools().send(&dest, &recipient, &archive, &name)?;
            let _ = tools().forget(&dest, &recipient, s.daily, s.weekly, s.monthly);
            let used = tools().used(&dest, &recipient);
            Ok((snapshot, used))
        });
        match outcome {
            Ok((snapshot, used)) => {
                sent.insert(source.clone(), json!({ "ok": true, "snapshot": snapshot }));
                let _ = client.execute("UPDATE sepia.backup_destinations SET last_ok_at = now(), last_error = NULL, used_bytes = COALESCE($2, used_bytes) WHERE source = $1", &[source, &used]);
            }
            Err(p) => {
                let said = format!("{} {}", p.message, p.fix);
                sent.insert(source.clone(), json!({ "ok": false, "said": said }));
                let _ = client.execute("UPDATE sepia.backup_destinations SET last_error = $2 WHERE source = $1", &[source, &said]);
            }
        }
    }
    drop(work);
    let any = sent.values().any(|v| v["ok"] == true);
    let rows: i64 = counts.values().sum();
    let tables = counts.len() as i32;
    let sha = sha256_file(&archive);
    let key = Key::from_env().ok();
    let sealed_check = key.as_ref().and_then(|k| k.seal(&check_what(id), check_identity.expose()).ok());
    let (kid, nonce, sealed) = match (any, &sealed_check) {
        (true, Some(s)) => (Some(s.key_id.clone()), Some(s.nonce.clone()), Some(s.sealed.clone())),
        _ => (None, None, None),
    };
    let state = if any { "done" } else { "failed" };
    let problem = (!any).then(|| "No destination took the backup. What each said is in Backups.".to_string());
    let _ = client.execute(
        "UPDATE sepia.backups SET state = $2, finished_at = now(), size_bytes = $3, sha256 = $4, tables = $5, rows_counted = $6, counts = $7, sent = $8, problem = $9,
                check_key_id = $10, check_nonce = $11, check_sealed = $12 WHERE id = $1",
        &[&id, &state, &size, &sha, &tables, &rows, &json!(counts), &Value::Object(sent), &problem, &kid, &nonce, &sealed],
    );
    // Only the newest backup keeps a key that opens it.
    if any {
        let _ = client.execute("UPDATE sepia.backups SET check_key_id = NULL, check_nonce = NULL, check_sealed = NULL WHERE id < $1 AND check_sealed IS NOT NULL", &[&id]);
    }
    let _ = std::fs::remove_file(&archive);
    if any { Ok(id) } else { Err(Problem::new("not_sent", "No destination took the backup.", "Check each destination in Backups.")) }
}

fn check_what(backup: i64) -> String {
    format!("sepia backup check key\u{0}{backup}")
}

/// The archive, made in a folder of its own: the store dumped inside one snapshot with every table's rows counted in
/// it, the data folder and the managed volumes packed, every file's checksum, all encrypted to the recovery key and to
/// a check key made for this backup. Gives the archive, the counts, the check key and the folder, removed when dropped.
fn make(store: &str, stamp: &str, recipient: &str) -> Result<(PathBuf, Counts, Secret, tools::tempdir::Dir), Problem> {
    let t = tools();
    let work = tools::tempdir::Dir::new().map_err(|_| Problem::new("no_room", "Sepia couldn't make a folder to work in.", "Check there's room where SEPIA_BACKUP_WORK points, or in the server's temporary folder."))?;
    let config = store_config(store)?;
    // One transaction holds a snapshot while pg_dump reads from it, and the rows are counted in the same one.
    let mut holder = config.connect(postgres::NoTls).map_err(|_| Problem::new("store_unreachable", "Sepia couldn't reach its store to back it up.", "Check the store is running."))?;
    let mut txn = holder.build_transaction().isolation_level(postgres::IsolationLevel::RepeatableRead).read_only(true).start().map_err(|_| Problem::new("store_unreachable", "The store didn't start a snapshot.", "Try again."))?;
    let snapshot: String = txn.query_one("SELECT pg_export_snapshot()", &[]).map_err(|_| Problem::new("store_unreachable", "The store didn't give a snapshot.", "Try again."))?.get(0);
    let counts = count(&mut txn).map_err(|_| Problem::new("count_failed", "The store's rows couldn't be counted.", "Try again."))?;
    t.dump(&config, &snapshot, &work.0.join("store.dump"))?;
    let _ = txn.commit();
    drop(holder);
    std::fs::write(work.0.join("counts.tsv"), counts_tsv(&counts)).map_err(|_| Problem::new("no_room", "No room to work in.", "Make room in the server's temporary folder."))?;
    let mut names = vec!["store.dump", "counts.tsv"];
    if let Some(data) = dir_of(DATA_ENV) {
        t.pack(&data, &work.0.join("data.tar.gz"))?;
        names.push("data.tar.gz");
    }
    if let Some(managed) = dir_of(MANAGED_DATA_ENV) {
        t.pack(&managed, &work.0.join("managed.tar.gz"))?;
        names.push("managed.tar.gz");
    }
    let sums: String = names.iter().map(|n| format!("{}  {n}\n", sha256_file(&work.0.join(n)).unwrap_or_default())).collect();
    std::fs::write(work.0.join("SHA256SUMS"), sums).map_err(|_| Problem::new("no_room", "No room to work in.", "Make room in the server's temporary folder."))?;
    let mut all = vec!["SHA256SUMS"];
    all.extend(names);
    let (check_recipient, check_identity) = t.keygen()?;
    let archive = work.0.join(format!("sepia-{stamp}.tar.age"));
    t.seal(&work.0, &all, &[recipient.to_string(), check_recipient], &archive)?;
    // What isn't encrypted goes at once.
    for n in &all {
        let _ = std::fs::remove_file(work.0.join(n));
    }
    let out = std::env::temp_dir().join(format!("sepia-{stamp}-{}.tar.age", std::process::id()));
    std::fs::rename(&archive, &out).or_else(|_| std::fs::copy(&archive, &out).map(|_| ())).map_err(|_| Problem::new("no_room", "No room to work in.", "Make room in the server's temporary folder."))?;
    Ok((out, counts, check_identity, work))
}

// --- Checking a restore ----------------------------------------------------------------------------------------------

/// Checks the newest backup restores: read back from the first destination that took it, opened with its check key,
/// every checksum checked, the store restored into a scratch database and every table's rows counted against what the
/// backup counted. Gives the check's id; one that fails waits in Decisions.
pub fn check(client: &mut postgres::Client, store: &str, started_by: Option<&str>) -> Result<i64, Problem> {
    let row = client
        .query_opt("SELECT id, stamp, sent, check_key_id, check_nonce, check_sealed FROM sepia.backups WHERE state = 'done' AND check_sealed IS NOT NULL ORDER BY id DESC LIMIT 1", &[])
        .ok()
        .flatten()
        .ok_or_else(|| Problem::new("nothing_to_check", "There's no backup to check yet.", "Back up first."))?;
    let (backup, stamp, sent): (i64, String, Value) = (row.get(0), row.get(1), row.get(2));
    let check_id: i64 = client
        .query_one("INSERT INTO sepia.backup_checks (backup_id, started_by) VALUES ($1, $2) RETURNING id", &[&backup, &started_by])
        .map_err(|_| Problem::new("not_kept", "The check couldn't be started.", "Try again in a minute."))?
        .get(0);
    let mut steps: Vec<Step> = Vec::new();
    let outcome = checking(client, store, backup, &stamp, &sent, &row, &mut steps);
    let shown: Vec<Value> = steps.iter().map(Step::json).collect();
    let (ok, tables, matched, mismatched, from, problem) = match outcome {
        Ok(o) => (o.mismatched.is_empty(), Some(o.tables), Some(o.matched), json!(o.mismatched), Some(o.from), None),
        Err(p) => (false, None, None, json!([]), None, Some(format!("{} {}", p.message, p.fix))),
    };
    let _ = client.execute(
        "UPDATE sepia.backup_checks SET finished_at = now(), ok = $2, tables = $3, matched = $4, mismatched = $5, steps = $6, from_source = $7, problem = $8 WHERE id = $1",
        &[&check_id, &ok, &tables, &matched, &mismatched, &json!(shown), &from, &problem],
    );
    Ok(check_id)
}

struct Checked {
    tables: i32,
    matched: i32,
    mismatched: Vec<Value>,
    from: String,
}

fn checking(client: &mut postgres::Client, store: &str, backup: i64, stamp: &str, sent: &Value, row: &postgres::Row, steps: &mut Vec<Step>) -> Result<Checked, Problem> {
    let t = tools();
    let fail = |steps: &mut Vec<Step>, step: &'static str, label: &str, p: Problem| {
        steps.push(Step::failed(step, label, format!("{} {}", p.message, p.fix)));
        p
    };
    let key = Key::from_env().map_err(|why| Problem::new("no_secrets_key", why.message(), sealed::HOW_TO_SET))?;
    let sealed = Sealed { key_id: row.get(3), nonce: row.get(4), sealed: row.get(5) };
    let identity = key.open(&check_what(backup), &sealed).map(Secret::new).ok_or_else(|| Problem::new("no_check_key", "This backup's check key doesn't open.", "Back up again: the next backup has a key of its own."))?;
    let recipient = settings(client).recipient.unwrap_or_default();
    let work = tools::tempdir::Dir::new().map_err(|_| Problem::new("no_room", "Sepia couldn't make a folder to work in.", "Check there's room where SEPIA_BACKUP_WORK points, or in the server's temporary folder."))?;
    let archive = work.0.join("archive.age");
    // Read back from the first destination that took it.
    let mut from = None;
    for (source, said) in sent.as_object().into_iter().flatten() {
        let Some(snapshot) = said["snapshot"].as_str().filter(|_| said["ok"] == true) else { continue };
        let Ok(dest) = open_dest(client, source) else { continue };
        if refused(client, source, &dest).is_some() {
            continue;
        }
        if t.fetch(&dest, &recipient, snapshot, &format!("sepia-{stamp}.tar.age"), &archive).is_ok() {
            from = Some(source.clone());
            break;
        }
    }
    let Some(from) = from else {
        return Err(fail(steps, "fetch", "Read it back", Problem::new("fetch_failed", "No destination gave the backup back.", "Check each destination in Backups.")));
    };
    steps.push(Step::passed("fetch", "Read it back"));
    let unpacked = work.0.join("open");
    let _ = std::fs::create_dir_all(&unpacked);
    t.open(&archive, &identity, &unpacked).map_err(|p| fail(steps, "open", "Open it", p))?;
    steps.push(Step::passed("open", "Open it"));
    let sums = std::fs::read_to_string(unpacked.join("SHA256SUMS")).unwrap_or_default();
    let all_match = !sums.trim().is_empty()
        && sums.lines().all(|l| l.split_once("  ").is_some_and(|(sum, name)| !name.contains(['/', '\\']) && sha256_file(&unpacked.join(name.trim())).as_deref() == Some(sum.trim())));
    if !all_match {
        return Err(fail(steps, "checksums", "Checksums match", Problem::new("damaged", "The backup's checksums don't match, so it's damaged.", "Back up again, and check the destination.")));
    }
    steps.push(Step::passed("checksums", "Checksums match"));
    let expected = read_tsv(&std::fs::read_to_string(unpacked.join("counts.tsv")).unwrap_or_default());
    let config = store_config(store)?;
    let scratch_name = format!("{}_check", config.get_dbname().unwrap_or("sepia"));
    let quoted = scratch_name.replace('"', "\"\"");
    // Each on its own: Postgres won't make or drop a database inside the transaction a batch of statements is.
    let made = client
        .batch_execute(&format!("DROP DATABASE IF EXISTS \"{quoted}\" WITH (FORCE)"))
        .and_then(|_| client.batch_execute(&format!("CREATE DATABASE \"{quoted}\" TEMPLATE template0")));
    if made.is_err() {
        return Err(fail(steps, "restore", "Restore into a scratch database", Problem::new("no_scratch", "Sepia couldn't make a scratch database to restore into.", "Give Sepia's store user CREATEDB, as deploy/prod's is.")));
    }
    let mut scratch = config.clone();
    scratch.dbname(&scratch_name);
    let restored = t.restore(&scratch, &unpacked.join("store.dump")).and_then(|_| {
        let mut c = scratch.connect(postgres::NoTls).map_err(|_| Problem::new("restore_failed", "The scratch database couldn't be read.", "Check again."))?;
        count(&mut c).map_err(|_| Problem::new("restore_failed", "The scratch database's rows couldn't be counted.", "Check again."))
    });
    let _ = client.batch_execute(&format!("DROP DATABASE IF EXISTS \"{quoted}\" WITH (FORCE)"));
    let restored = restored.map_err(|p| fail(steps, "restore", "Restore into a scratch database", p))?;
    steps.push(Step::passed("restore", "Restore into a scratch database"));
    let mut mismatched = Vec::new();
    let mut matched = 0;
    for (table, n) in &expected {
        match restored.get(table) {
            Some(r) if r == n => matched += 1,
            got => mismatched.push(json!({ "table": table, "backed_up": n, "restored": got })),
        }
    }
    let tables = expected.len() as i32;
    if mismatched.is_empty() {
        steps.push(Step::passed("rows", "Every table's rows match"));
    } else {
        steps.push(Step::failed("rows", "Every table's rows match", format!("{matched} of {tables} tables match.")));
    }
    Ok(Checked { tables, matched, mismatched, from })
}

// --- When ------------------------------------------------------------------------------------------------------------

/// What's due now, if backups are started: a backup once a day after its hour, and on the check's weekday, a check of
/// the newest backup once it's made.
pub fn due(client: &mut postgres::Client) -> Option<&'static str> {
    let s = settings(client);
    if !s.started || running(client) {
        return None;
    }
    let row = client
        .query_one(
            "SELECT now() >= date_trunc('day', now()) + make_interval(hours => $1)
                    AND NOT EXISTS (SELECT 1 FROM sepia.backups WHERE started_at >= date_trunc('day', now()) + make_interval(hours => $1)),
                    extract(dow FROM now())::int = $2
                    AND EXISTS (SELECT 1 FROM sepia.backups b WHERE b.state = 'done' AND b.check_sealed IS NOT NULL AND b.started_at >= date_trunc('day', now())
                                AND NOT EXISTS (SELECT 1 FROM sepia.backup_checks k WHERE k.backup_id = b.id))",
            &[&s.hour, &s.check_weekday],
        )
        .ok()?;
    if row.get::<_, bool>(0) {
        Some("backup")
    } else if row.get::<_, bool>(1) {
        Some("check")
    } else {
        None
    }
}

/// The lock held while a backup or a check runs, by the connection running it. However long one takes, no other starts
/// beside it, and a server that stops lets go of it.
const RUNNING: i64 = 7_364_925;

/// Does `work` unless a backup or a check is running, in this server or another.
fn alone<T>(client: &mut postgres::Client, work: impl FnOnce(&mut postgres::Client) -> T) -> Option<T> {
    let held = client.query_one("SELECT pg_try_advisory_lock($1)", &[&RUNNING]).is_ok_and(|r| r.get(0));
    if !held {
        return None;
    }
    let done = work(client);
    let _ = client.execute("SELECT pg_advisory_unlock($1)", &[&RUNNING]);
    Some(done)
}

/// Runs what's due, as the server's schedule thread does every minute.
pub fn run_due(client: &mut postgres::Client, store: &str) -> Option<String> {
    alone(client, |client| run_due_alone(client, store)).flatten()
}

fn run_due_alone(client: &mut postgres::Client, store: &str) -> Option<String> {
    // Reclaim any backup job orphaned by a crashed worker after 2 hours, then drain queued heavy-lane backup jobs.
    let _ = sepia_core::jobs::reclaim_stale(client, "backup", "running", 2.0 * 3600.0);
    if let Ok(Some(job)) = sepia_core::jobs::claim_next(client, sepia_core::jobs::Lane::Heavy, Some("backup"), "running", "ops:heavy", 1) {
        let what = job.payload["do"].as_str().unwrap_or("backup").to_string();
        let started = std::time::Instant::now();
        let done = if what == "check" { check(client, store, job.created_by.as_deref()) } else { back_up(client, store, job.created_by.as_deref()) };
        let elapsed_ms = started.elapsed().as_millis().min(i32::MAX as u128) as i32;
        return Some(match done {
            Ok(id) => {
                let res = json!({ "id": id });
                let _ = sepia_core::jobs::finish_ok(client, job.id, "done", Some(&res), elapsed_ms);
                if what == "check" { format!("restore check {id} done") } else { format!("backup {id} made") }
            }
            Err(p) => {
                let _ = sepia_core::jobs::retry_or_dead_letter(client, job.id, None, "failed", &p.message, elapsed_ms);
                if what == "check" { format!("a restore check couldn't run: {}", p.message) } else { format!("a backup didn't go out: {}", p.message) }
            }
        });
    }
    match due(client)? {
        "backup" => Some(match back_up(client, store, None) {
            Ok(id) => format!("backup {id} made"),
            Err(p) => format!("a backup didn't go out: {}", p.message),
        }),
        _ => Some(match check(client, store, None) {
            Ok(id) => format!("restore check {id} done"),
            Err(p) => format!("a restore check couldn't run: {}", p.message),
        }),
    }
}

/// `POST /api/backups/run`: `{ "do": "backup" }` or `{ "do": "check" }`, now, in the background. A person's own, on
/// Sepia's screens.
pub fn run_now(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    crate::register();
    let what = body["do"].as_str().unwrap_or("backup").to_string();
    if let Err(no) = changing(engine, actor, if what == "check" { "backups.check" } else { "backups.run" }, &json!({ "do": what })) {
        return no;
    }
    if what != "backup" && what != "check" {
        return no("bad_step", format!("`{what}` isn't something to run."), "Send do: backup or check.");
    }
    if running(&mut engine.client) {
        return no("running", "A backup or a check is running already.", "Wait for it to finish.");
    }
    let s = settings(&mut engine.client);
    if what == "backup" && (s.recipient.is_none() || active(&mut engine.client).is_empty()) {
        return no("not_set_up", "Backups need a recovery key and a destination first.", "Set them up in Backups.");
    }
    let Some(store) = engine.worker.as_ref().map(|w| w.store.clone()) else {
        return no("no_worker", "Backups run beside Sepia's worker, which isn't running here.", "Serve Sepia with its worker.");
    };
    let by = actor.id.clone();
    let wait = body["wait"] == true;
    let job_row_id: Option<i64> = engine
        .client
        .query_opt(
            "INSERT INTO sepia.jobs (kind, lane, state, payload, created_by, claimed_by, started_at, attempts)
             VALUES ('backup', 'heavy', 'running', $1, $2, 'ops:heavy', now(), 1) RETURNING id",
            &[&json!({ "do": what }), &by],
        )
        .ok()
        .flatten()
        .map(|r| r.get(0));
    let job = move || {
        let started = std::time::Instant::now();
        let Ok(mut client) = sepia_engine::connect_store(&store) else { return Value::Null };
        let done = alone(&mut client, |client| if what == "check" { check(client, &store, Some(&by)) } else { back_up(client, &store, Some(&by)) })
            .unwrap_or_else(|| Err(Problem::new("running", "A backup or a check is running already.", "Wait for it to finish.")));
        let elapsed_ms = started.elapsed().as_millis().min(i32::MAX as u128) as i32;
        match done {
            Ok(id) => {
                if let Some(jid) = job_row_id {
                    let res = json!({ "id": id });
                    let _ = sepia_core::jobs::finish_ok(&mut client, jid, "done", Some(&res), elapsed_ms);
                }
                json!({ "ok": true, "id": id })
            }
            Err(p) => {
                if let Some(jid) = job_row_id {
                    let _ = sepia_core::jobs::retry_or_dead_letter(&mut client, jid, None, "failed", &p.message, elapsed_ms);
                }
                p.json()
            }
        }
    };
    if wait {
        return job();
    }
    std::thread::spawn(job);
    json!({ "ok": true, "started": true })
}
