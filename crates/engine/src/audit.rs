//! The audit log an auditor can check: every entry chained to the one before, a check that walks the chain, an export,
//! and a sink that sends the log to the firm's SIEM.
//!
//! **The chain.** An entry is written while holding the one row of `sepia.audit_chain`, so entries are chained one at a
//! time, in the order of their ids:
//!
//! ```text
//! entry_hash = hex(SHA-256(canonical(entry) + prev_hash))
//! ```
//!
//! `prev_hash` is the entry before's hash, or 64 zeros for the first. `canonical` writes `sepia.audit/1\n` and then, in
//! this order: the id, the time in microseconds since 1970 (UTC), the actor, the level, the compartments, the model's
//! version, the tool, the arguments, the outcome, the records, what was withheld, the milliseconds, `via`, `through`,
//! what was disclosed, and `prev_hash`. A value is its length in bytes, `:`, its UTF-8 and a newline. One that's
//! missing is `-` and a newline. A list is its length, `[`, its values and `]`. JSON has its keys sorted and no spaces.
//! So nothing in one field can pass for another. A column added later is chained only once a new form, `sepia.audit/2`,
//! says where it goes.
//!
//! Entries from before migration 51 aren't chained. `verify` walks the chain from there, and names the first entry that
//! was changed, is missing, was written around it, or was cut off its end.
//!
//! **Out.** Whoever may manage can export the log, or set up a sink: an address pinned to its host, never inside the
//! firm or a cloud's metadata service unless local services are allowed. The outbox sends it on in batches. An entry
//! never holds a secret.

use crate::actors::Actor;
use crate::engine::Engine;
use crate::manager::may_manage;
use postgres::{Client, GenericClient, IsolationLevel, SimpleQueryMessage};
use sepia_gateway::hosts;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// The canonical form's name, written first in every entry it hashes.
const FORM: &str = "sepia.audit/1";
/// The `prev_hash` of the first entry chained.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

static NO_ARGS: Value = Value::Null;

/// One entry, as it's written.
#[derive(Debug, Clone)]
pub struct Entry<'a> {
    pub actor_id: &'a str,
    pub level: i32,
    pub compartments: &'a [String],
    pub model_version: &'a str,
    pub tool: &'a str,
    pub args: &'a Value,
    pub outcome: &'a str,
    pub records: &'a [String],
    pub withheld: &'a [String],
    pub millis: i32,
    pub via: Option<&'a str>,
    pub through: Option<&'a str>,
    pub disclosed: Option<&'a Value>,
}

impl Default for Entry<'_> {
    fn default() -> Self {
        Entry {
            actor_id: "",
            level: 0,
            compartments: &[],
            model_version: "",
            tool: "",
            args: &NO_ARGS,
            outcome: "",
            records: &[],
            withheld: &[],
            millis: 0,
            via: None,
            through: None,
            disclosed: None,
        }
    }
}

fn put(out: &mut Vec<u8>, value: Option<&[u8]>) {
    match value {
        Some(bytes) => {
            out.extend_from_slice(bytes.len().to_string().as_bytes());
            out.push(b':');
            out.extend_from_slice(bytes);
            out.push(b'\n');
        }
        None => out.extend_from_slice(b"-\n"),
    }
}

fn put_list(out: &mut Vec<u8>, items: &[String]) {
    out.extend_from_slice(items.len().to_string().as_bytes());
    out.push(b'[');
    for item in items {
        put(out, Some(item.as_bytes()));
    }
    out.extend_from_slice(b"]\n");
}

/// JSON with its keys sorted and no spaces, so the same value is always the same bytes, however the store gave it back.
pub fn canonical_json(value: &Value) -> String {
    fn write(out: &mut String, value: &Value) {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                out.push('{');
                for (i, key) in keys.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&Value::String((*key).clone()).to_string());
                    out.push(':');
                    write(out, &map[*key]);
                }
                out.push('}');
            }
            Value::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write(out, item);
                }
                out.push(']');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(&mut out, value);
    out
}

/// What an entry's hash is taken over, the module's doc says how.
pub fn canonical(id: i64, at_micros: i64, entry: &Entry<'_>, prev_hash: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(512);
    out.extend_from_slice(FORM.as_bytes());
    out.push(b'\n');
    put(&mut out, Some(id.to_string().as_bytes()));
    put(&mut out, Some(at_micros.to_string().as_bytes()));
    out.extend_from_slice(&body(entry));
    put(&mut out, Some(prev_hash.as_bytes()));
    out
}

/// The part of [`canonical`] that the entry says itself, which is known before it's written.
fn body(entry: &Entry<'_>) -> Vec<u8> {
    let mut out = Vec::with_capacity(512);
    put(&mut out, Some(entry.actor_id.as_bytes()));
    put(&mut out, Some(entry.level.to_string().as_bytes()));
    put_list(&mut out, entry.compartments);
    put(&mut out, Some(entry.model_version.as_bytes()));
    put(&mut out, Some(entry.tool.as_bytes()));
    put(&mut out, Some(canonical_json(entry.args).as_bytes()));
    put(&mut out, Some(entry.outcome.as_bytes()));
    put_list(&mut out, entry.records);
    put_list(&mut out, entry.withheld);
    put(&mut out, Some(entry.millis.to_string().as_bytes()));
    put(&mut out, entry.via.map(str::as_bytes));
    put(&mut out, entry.through.map(str::as_bytes));
    put(&mut out, entry.disclosed.map(canonical_json).as_deref().map(str::as_bytes));
    out
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes.iter().flat_map(|b| [DIGITS[(b >> 4) as usize] as char, DIGITS[(b & 15) as usize] as char]).collect()
}

/// An entry's hash.
pub fn entry_hash(id: i64, at_micros: i64, entry: &Entry<'_>, prev_hash: &str) -> String {
    hex(&Sha256::digest(canonical(id, at_micros, entry, prev_hash)))
}

/// Chains an entry onto the log, inside a transaction the caller holds and commits. The head stays taken until then,
/// so the caller commits soon after.
pub fn append<C: GenericClient>(txn: &mut C, entry: &Entry<'_>) -> Result<i64, postgres::Error> {
    append_line(txn, &line(entry))
}

/// The same for entries written as [`line`] writes them, a `;` between them, in one trip. It gives the first one's id.
pub(crate) fn append_line<C: GenericClient>(txn: &mut C, line: &str) -> Result<i64, postgres::Error> {
    if let Some(id) = added(&txn.simple_query(line)?) {
        return Ok(id);
    }
    // The head's row isn't there: the first entry chained makes it, and one that was deleted is put back from the
    // last entry chained, so the chain goes on from there. Two writers at once both try, and one waits for the other.
    txn.execute(
        "INSERT INTO sepia.audit_chain (one, last_id, last_hash)
         SELECT true, max(id), (SELECT entry_hash FROM sepia.audit WHERE entry_hash IS NOT NULL ORDER BY id DESC LIMIT 1)
         FROM sepia.audit WHERE entry_hash IS NOT NULL
         ON CONFLICT DO NOTHING",
        &[],
    )?;
    Ok(added(&txn.simple_query(line)?).expect("the head is there now"))
}

/// Chains an entry onto the log in a transaction of its own. For a client that isn't in a transaction already.
pub fn write(client: &mut Client, entry: &Entry<'_>) -> Result<i64, postgres::Error> {
    match client.simple_query(&format!("BEGIN ISOLATION LEVEL READ COMMITTED; {}; COMMIT", line(entry))) {
        Ok(said) => {
            if let Some(id) = added(&said) {
                return Ok(id);
            }
        }
        Err(e) => {
            // Its transaction is still open, and can only be undone.
            client.batch_execute("ROLLBACK").ok();
            return Err(e);
        }
    }
    let mut txn = client.build_transaction().isolation_level(IsolationLevel::ReadCommitted).start()?;
    let id = append(&mut txn, entry)?;
    txn.commit()?;
    Ok(id)
}

/// The statements that chain an entry, sent together so the head is only held for as long as the store takes to run
/// them. The first takes the head. In read committed, which every transaction Sepia writes the log in is, a writer that
/// waited for it then reads what the one before it left; in a stricter one it fails rather than fork the chain. The
/// store hashes the same bytes as [`canonical`], since the id, the time and the hash before are only known there. What
/// the entry says goes over as hexadecimal, so nothing in it can be read as SQL.
pub(crate) fn line(entry: &Entry<'_>) -> String {
    let mut says = json!({
        "actor": entry.actor_id, "level": entry.level, "compartments": entry.compartments, "version": entry.model_version,
        "tool": entry.tool, "args": entry.args, "outcome": entry.outcome, "records": entry.records, "withheld": entry.withheld,
        "millis": entry.millis, "via": entry.via, "through": entry.through,
    });
    if let Some(disclosed) = entry.disclosed {
        says["disclosed"] = disclosed.clone();
    }
    let list = |name: &str| format!("ARRAY(SELECT x FROM jsonb_array_elements_text(e->'{name}') WITH ORDINALITY AS l(x, n) ORDER BY n)");
    format!(
        "UPDATE sepia.audit_chain SET last_id = last_id WHERE one;
         WITH head AS MATERIALIZED (
            SELECT nextval(pg_get_serial_sequence('sepia.audit', 'id')) AS id, (extract(epoch FROM now()) * 1000000)::bigint AS at,
                   COALESCE(last_hash, '{GENESIS}') AS prev, convert_from('\\x{says}'::bytea, 'UTF8')::jsonb AS e
            FROM sepia.audit_chain WHERE one
         ), added AS (
            INSERT INTO sepia.audit (id, actor_id, level, compartments, model_version, tool, args, outcome, records, withheld, millis, via, through, disclosed, prev_hash, entry_hash)
            SELECT id, e->>'actor', (e->>'level')::int, {compartments}, e->>'version', e->>'tool', e->'args', e->>'outcome', {records}, {withheld},
                   (e->>'millis')::int, e->>'via', e->>'through', e->'disclosed', prev,
                   encode(sha256(convert_to(concat('{FORM}', chr(10), length(id::text), ':', id, chr(10), length(at::text), ':', at, chr(10)), 'UTF8')
                       || '\\x{body}'::bytea || convert_to(concat(octet_length(prev), ':', prev, chr(10)), 'UTF8')), 'hex')
            FROM head RETURNING id, entry_hash
         )
         UPDATE sepia.audit_chain c SET last_id = added.id, last_hash = added.entry_hash FROM added WHERE c.one RETURNING c.last_id",
        says = hex(says.to_string().as_bytes()),
        body = hex(&body(entry)),
        compartments = list("compartments"),
        records = list("records"),
        withheld = list("withheld"),
    )
}

/// The id [`line`] gave its entry, or nothing if there was no head to chain it to.
fn added(said: &[SimpleQueryMessage]) -> Option<i64> {
    said.iter().find_map(|message| match message {
        SimpleQueryMessage::Row(row) => row.get(0)?.parse().ok(),
        _ => None,
    })
}

// Checking the chain

/// Something `verify` found wrong, at the first place it found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Break {
    /// The entry doesn't hash to what it says: something in it was changed after it was written.
    Changed { id: i64 },
    /// The entry doesn't follow the one before it: one or more between them was deleted, or `after` was changed and
    /// hashed again. `after` is `None` when entries are missing before the first one chained.
    Missing { after: Option<i64>, before: i64 },
    /// The entry was written into the chain's span without a hash, around Sepia's own writing.
    Unchained { id: i64 },
    /// The chain's head says it ends further on than the log does: entries were cut off its end.
    CutOff { last: Option<i64>, head: i64 },
}

impl Break {
    /// What it means, in plain words.
    pub fn line(&self) -> String {
        match self {
            Break::Changed { id } => format!("Entry #{id} was changed after it was written: it doesn't match its hash."),
            Break::Missing { after: Some(after), before } => {
                format!("Entries are missing between #{after} and #{before}: #{before} doesn't follow #{after}. One was deleted, or #{after} was changed and hashed again.")
            }
            Break::Missing { after: None, before } => format!("Entries are missing before #{before}, the first one chained: it doesn't start the chain."),
            Break::Unchained { id } => format!("Entry #{id} has no hash: it was written around Sepia, inside the chain's span."),
            Break::CutOff { last: Some(last), head } => format!("Entries after #{last} are missing: the chain's head says it ends at #{head}."),
            Break::CutOff { last: None, head } => format!("Every chained entry is missing: the chain's head says it ends at #{head}."),
        }
    }
}

/// What `verify` found.
#[derive(Debug, Clone, Default)]
pub struct Verified {
    /// How many entries are chained.
    pub chained: u64,
    pub first: Option<i64>,
    pub last: Option<i64>,
    /// How many entries were written before the chain began, which can't be checked.
    pub before_chain: u64,
    /// Everything wrong, in the order of the log, up to `MOST_BREAKS`.
    pub breaks: Vec<Break>,
}

/// The most breaks `verify` lists, after which the chain is plainly broken anyway.
pub const MOST_BREAKS: usize = 100;
const PAGE: i64 = 5000;

impl Verified {
    pub fn holds(&self) -> bool {
        self.breaks.is_empty()
    }

    pub fn report(&self) -> Value {
        json!({
            "holds": self.holds(),
            "chained": self.chained,
            "first": self.first,
            "last": self.last,
            "before_chain": self.before_chain,
            "first_break": self.breaks.first().map(Break::line),
            "breaks": self.breaks.iter().map(Break::line).collect::<Vec<_>>(),
        })
    }
}

/// Walks the chain from its first entry, in one snapshot of the log, and says where it breaks, if it does.
pub fn verify(client: &mut Client) -> Result<Verified, postgres::Error> {
    let mut txn = client.build_transaction().read_only(true).isolation_level(IsolationLevel::RepeatableRead).start()?;
    let mut found = Verified::default();
    let first: Option<i64> = txn.query_one("SELECT min(id) FROM sepia.audit WHERE entry_hash IS NOT NULL", &[])?.get(0);
    let head: Option<(Option<i64>, Option<String>)> = txn.query_opt("SELECT last_id, last_hash FROM sepia.audit_chain WHERE one", &[])?.map(|r| (r.get(0), r.get(1)));
    let Some(first) = first else {
        found.before_chain = txn.query_one("SELECT count(*) FROM sepia.audit", &[])?.get::<_, i64>(0) as u64;
        if let Some((Some(head), _)) = head {
            found.breaks.push(Break::CutOff { last: None, head });
        }
        return Ok(found);
    };
    found.first = Some(first);
    found.before_chain = txn.query_one("SELECT count(*) FROM sepia.audit WHERE id < $1", &[&first])?.get::<_, i64>(0) as u64;
    let mut expected = GENESIS.to_string();
    let mut last: Option<i64> = None;
    let mut last_hash: Option<String> = None;
    let mut from = first;
    let note = |found: &mut Verified, b: Break| {
        if found.breaks.len() < MOST_BREAKS {
            found.breaks.push(b);
        }
    };
    loop {
        let rows = txn.query(
            "SELECT id, (extract(epoch FROM at) * 1000000)::bigint, actor_id, level, compartments, model_version, tool, args, outcome, records,
                    withheld, millis, via, through, disclosed, prev_hash, entry_hash
             FROM sepia.audit WHERE id >= $1 ORDER BY id LIMIT $2",
            &[&from, &PAGE],
        )?;
        if rows.is_empty() {
            break;
        }
        for row in &rows {
            let id: i64 = row.get(0);
            from = id + 1;
            let stored: Option<String> = row.get(16);
            let Some(stored) = stored else {
                note(&mut found, Break::Unchained { id });
                continue;
            };
            let prev: Option<String> = row.get(15);
            let (compartments, records, withheld): (Vec<String>, Vec<String>, Vec<String>) = (row.get(4), row.get(9), row.get(10));
            let (args, disclosed): (Value, Option<Value>) = (row.get(7), row.get(14));
            let (actor_id, model_version, tool, outcome): (String, String, String, String) = (row.get(2), row.get(5), row.get(6), row.get(8));
            let (via, through): (Option<String>, Option<String>) = (row.get(12), row.get(13));
            let entry = Entry {
                actor_id: &actor_id,
                level: row.get(3),
                compartments: &compartments,
                model_version: &model_version,
                tool: &tool,
                args: &args,
                outcome: &outcome,
                records: &records,
                withheld: &withheld,
                millis: row.get(11),
                via: via.as_deref(),
                through: through.as_deref(),
                disclosed: disclosed.as_ref(),
            };
            let prev = prev.unwrap_or_default();
            if prev != expected {
                note(&mut found, Break::Missing { after: last, before: id });
            }
            if entry_hash(id, row.get(1), &entry, &prev) != stored {
                note(&mut found, Break::Changed { id });
            }
            found.chained += 1;
            expected = stored.clone();
            last = Some(id);
            last_hash = Some(stored);
        }
    }
    found.last = last;
    if let Some((Some(head_id), head_hash)) = head
        && (Some(head_id) != last || head_hash != last_hash)
    {
        if last.is_none_or(|l| head_id > l) {
            note(&mut found, Break::CutOff { last, head: head_id });
        } else if let Some(l) = last {
            // The head names an earlier entry than the log's last: the head itself was set back.
            note(&mut found, Break::Missing { after: Some(head_id), before: l });
        }
    }
    txn.commit()?;
    Ok(found)
}

// Out: the export and the sink

/// Whether this actor may read the whole log out of Sepia: a person who may manage, as themselves.
fn may_export(engine: &Engine<'_>, actor: &Actor) -> bool {
    actor.kind == "person" && actor.via.is_none() && may_manage(engine, actor)
}

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// The columns an entry goes out with, in `event`'s order.
const EVENT_COLUMNS: &str = "id, to_char(at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), actor_id, level, compartments, model_version, tool, args,
    outcome, records, withheld, millis, via, through, disclosed, prev_hash, entry_hash";

/// One entry as it goes out of Sepia, as JSON.
fn event(row: &postgres::Row) -> Value {
    json!({
        "id": row.get::<_, i64>(0),
        "at": row.get::<_, String>(1),
        "actor": row.get::<_, String>(2),
        "level": row.get::<_, i32>(3),
        "compartments": row.get::<_, Vec<String>>(4),
        "model_version": row.get::<_, String>(5),
        "tool": row.get::<_, String>(6),
        "args": row.get::<_, Value>(7),
        "outcome": row.get::<_, String>(8),
        "records": row.get::<_, Vec<String>>(9),
        "withheld": row.get::<_, Vec<String>>(10),
        "millis": row.get::<_, i32>(11),
        "via": row.get::<_, Option<String>>(12),
        "through": row.get::<_, Option<String>>(13),
        "disclosed": row.get::<_, Option<Value>>(14),
        "prev_hash": row.get::<_, Option<String>>(15),
        "entry_hash": row.get::<_, Option<String>>(16),
    })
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
                    "SELECT {EVENT_COLUMNS} FROM sepia.audit
                     WHERE id > $1 AND ($2::text IS NULL OR at >= $2::text::timestamptz) AND ($3::text IS NULL OR at < $3::text::timestamptz)
                       AND ($5::text IS NULL OR actor_id = $5)
                     ORDER BY id LIMIT $4"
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

/// The slot a sink's token is sealed in, named like the variable that wins over it.
pub const SINK_SLOT: &str = "SEPIA_KEY_SIEM_TOKEN";
/// How many entries go in one batch.
pub const BATCH: i64 = 500;
/// How long the sink waits after a batch that didn't go before it tries again.
const WAIT_AFTER_A_PROBLEM_SECONDS: f64 = 30.0;

/// What a sink's token opens for: its one host, so a token moved to another address doesn't open.
pub fn sink_use(host: &str) -> String {
    format!("siem:{host}")
}

/// How a batch proves it's from Sepia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auth {
    /// `Authorization: Bearer TOKEN`.
    Bearer,
    /// `X-Sepia-Timestamp` and `X-Sepia-Signature: sha256=HEX`, an HMAC-SHA256 of `TIMESTAMP.BODY` under the token, which
    /// itself never leaves Sepia. The webhook connector signs the same way.
    Hmac,
}

impl Auth {
    pub fn parse(text: &str) -> Option<Auth> {
        match text {
            "bearer" => Some(Auth::Bearer),
            "hmac" => Some(Auth::Hmac),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Auth::Bearer => "bearer",
            Auth::Hmac => "hmac",
        }
    }
}

/// The sink as set up in Settings.
#[derive(Debug, Clone)]
pub struct Sink {
    pub url: String,
    pub host: String,
    pub auth: Auth,
}

/// The sink, if one is set up.
pub fn sink<C: GenericClient>(client: &mut C) -> Option<Sink> {
    let value: Value = client.query_opt("SELECT value FROM sepia.settings WHERE key = 'siem'", &[]).ok().flatten()?.get(0);
    let url = value["url"].as_str()?.to_string();
    let host = hosts::parse(&url)?.host;
    Some(Sink { url, host, auth: Auth::parse(value["auth"].as_str()?)? })
}

/// Why a sink's address can't be used, if it can't: not an http or https address, a cloud's metadata service or an
/// address no service has, this machine or a private network without the operator's say-so, or plain http to anywhere
/// but this machine. Never quotes the address.
pub fn sink_refused(url: &str) -> Option<String> {
    let Some(address) = hosts::parse(url.trim()) else {
        return Some("the SIEM's address has to be an https address, with no name or password in it".to_string());
    };
    if url.contains('#') {
        return Some("the SIEM's address can't hold a #".to_string());
    }
    hosts::outside_refused(&address)
}

/// The one address a batch goes to: the host's, looked up now, once every address it has passed. So a name that
/// answers differently the second time can't move the token somewhere else.
fn pinned(host: &str, port: u16) -> Result<SocketAddr, &'static str> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let found: Vec<SocketAddr> = match bare.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => (bare, port).to_socket_addrs().map_err(|_| "not_found")?.collect(),
    };
    if found.is_empty() {
        return Err("not_found");
    }
    if hosts::is_off_limits(host) || found.iter().any(|a| hosts::off_limits_ip(a.ip())) {
        return Err("refused_address");
    }
    if (hosts::is_local(host) || found.iter().any(|a| hosts::inside_ip(a.ip()))) && !hosts::local_allowed() {
        return Err("refused_address");
    }
    Ok(found[0])
}

/// Posts one batch to the sink, to the address checked as it's sent, following no redirect. Gives the status the SIEM
/// answered with, or a plain code saying why nothing was sent: never the token, the address or what the SIEM said.
pub fn post(sink: &Sink, token: &str, body: &[u8]) -> Result<u16, &'static str> {
    if sink_refused(&sink.url).is_some() {
        return Err("refused_address");
    }
    let address = hosts::parse(&sink.url).ok_or("refused_address")?;
    let port = address.port.unwrap_or(if address.https { 443 } else { 80 });
    let target = pinned(&address.host, port)?;
    let rest = sink.url.split_once("://").map(|(_, r)| r).unwrap_or_default();
    let path = match rest.find(['/', '?']) {
        Some(at) if rest[at..].starts_with('?') => format!("/{}", &rest[at..]),
        Some(at) => rest[at..].to_string(),
        None => "/".to_string(),
    };
    let authority = match address.port {
        Some(p) => format!("{}:{p}", address.host),
        None => address.host.clone(),
    };
    let mut head = format!("POST {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nUser-Agent: sepia\r\n", body.len());
    match sink.auth {
        Auth::Bearer => head.push_str(&format!("Authorization: Bearer {token}\r\n")),
        Auth::Hmac => {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0).to_string();
            let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, token.as_bytes());
            let mut signed = format!("{stamp}.").into_bytes();
            signed.extend_from_slice(body);
            let tag = ring::hmac::sign(&key, &signed);
            head.push_str(&format!("X-Sepia-Timestamp: {stamp}\r\nX-Sepia-Signature: sha256={}\r\n", hex(tag.as_ref())));
        }
    }
    head.push_str("\r\n");
    let tcp = TcpStream::connect_timeout(&target, Duration::from_secs(15)).map_err(|_| "unreachable")?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));
    let mut conn: crate::socket::Conn = if address.https {
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| "tls_failed")?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(address.host.trim_start_matches('[').trim_end_matches(']').to_string()).map_err(|_| "tls_failed")?;
        let client = rustls::ClientConnection::new(Arc::new(config), name).map_err(|_| "tls_failed")?;
        crate::socket::Conn::Tls(Box::new(rustls::StreamOwned::new(client, tcp)))
    } else {
        crate::socket::Conn::Plain(tcp)
    };
    conn.write_all(head.as_bytes()).and_then(|_| conn.write_all(body)).and_then(|_| conn.flush()).map_err(|_| "unreachable")?;
    // Only the status line is read: what the SIEM says beyond it is never kept or shown.
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while line.len() < 256 {
        match conn.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => break,
            Ok(1) => line.push(byte[0]),
            _ => break,
        }
    }
    let line = String::from_utf8_lossy(&line);
    let mut parts = line.split_whitespace();
    match (parts.next(), parts.next().and_then(|s| s.parse::<u16>().ok())) {
        (Some(v), Some(status)) if v.starts_with("HTTP/1.") => Ok(status),
        _ => Err("no_answer"),
    }
}

/// The sink's token: its variable, which wins, or the one sealed in Settings for its host.
fn sink_token<C: GenericClient>(client: &mut C, sink: &Sink) -> Option<String> {
    sepia_gateway::keys::secret(client, SINK_SLOT, &sink_use(&sink.host))
}

/// One batch's body: where it's from, and its entries.
pub fn batch_body(events: &[Value]) -> Vec<u8> {
    json!({ "source": "sepia", "form": FORM, "events": events }).to_string().into_bytes()
}

/// Sends the next batch of the log to the sink, from where it last got to, as the outbox does every round. Nothing,
/// when there's no sink or nothing new. A batch the SIEM doesn't take is tried again, from the same place, after a
/// pause, and what went wrong is kept as a plain code for Settings.
pub fn send_to_sink(client: &mut Client) -> Result<Value, postgres::Error> {
    let Some(sink) = sink(client) else { return Ok(Value::Null) };
    let state = client.query_opt("SELECT sent_id, problem IS NOT NULL AND tried_at > now() - make_interval(secs => $1) FROM sepia.audit_sink WHERE one", &[&WAIT_AFTER_A_PROBLEM_SECONDS])?;
    let (sent, waiting): (i64, bool) = match state {
        Some(row) => (row.get(0), row.get::<_, Option<bool>>(1).unwrap_or(false)),
        // The first round with a sink set up makes the row it keeps its place in.
        None => {
            client.execute("INSERT INTO sepia.audit_sink (one) VALUES (true) ON CONFLICT DO NOTHING", &[])?;
            (0, false)
        }
    };
    if waiting {
        return Ok(Value::Null);
    }
    let rows = client.query(&format!("SELECT {EVENT_COLUMNS} FROM sepia.audit WHERE id > $1 ORDER BY id LIMIT $2"), &[&sent, &BATCH])?;
    let Some(last) = rows.last().map(|r| r.get::<_, i64>(0)) else { return Ok(Value::Null) };
    let outcome = match sink_token(client, &sink) {
        None => Err("no_token"),
        Some(token) => {
            let events: Vec<Value> = rows.iter().map(event).collect();
            match post(&sink, &token, &batch_body(&events)) {
                Ok(status) if (200..300).contains(&status) => Ok(()),
                Ok(_) => Err("not_taken"),
                Err(code) => Err(code),
            }
        }
    };
    match outcome {
        Ok(()) => {
            client.execute("UPDATE sepia.audit_sink SET sent_id = $1, sent_at = now(), tried_at = now(), problem = NULL WHERE one AND sent_id = $2", &[&last, &sent])?;
            Ok(json!({ "sent": rows.len(), "up_to": last }))
        }
        Err(code) => {
            client.execute("UPDATE sepia.audit_sink SET tried_at = now(), problem = $1 WHERE one", &[&code])?;
            Ok(json!({ "sent": 0, "problem": code }))
        }
    }
}

/// What a sink's problem code means, for Settings.
pub fn problem_words(code: &str) -> &'static str {
    match code {
        "no_token" => "Its token is missing. Paste it again.",
        "not_taken" => "The SIEM didn't take the last batch. Check its token.",
        "refused_address" => "Its address points somewhere Sepia won't send to.",
        "not_found" => "Its host couldn't be found.",
        "tls_failed" => "Its certificate couldn't be checked.",
        "no_answer" => "It didn't answer like a web server.",
        _ => "It can't be reached from Sepia's server.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry<'a>(args: &'a Value, list: &'a [String]) -> Entry<'a> {
        Entry { actor_id: "dana", level: 2, compartments: list, model_version: "v1", tool: "find", args, outcome: "ok", records: list, withheld: &[], millis: 3, ..Default::default() }
    }

    #[test]
    fn the_canonical_form_is_the_same_however_the_json_comes_back() {
        let a = json!({ "b": 1, "a": [true, null, "x"], "c": { "z": 0.5, "y": "é" } });
        let b: Value = serde_json::from_str(r#"{"c": {"y": "é", "z": 0.5}, "a": [true, null, "x"], "b": 1}"#).unwrap();
        assert_eq!(canonical_json(&a), canonical_json(&b));
        assert_eq!(canonical_json(&a), r#"{"a":[true,null,"x"],"b":1,"c":{"y":"é","z":0.5}}"#);
        let list = vec!["finance".to_string()];
        assert_eq!(entry_hash(7, 1, &entry(&a, &list), GENESIS), entry_hash(7, 1, &entry(&b, &list), GENESIS));
    }

    #[test]
    fn every_field_and_the_entry_before_change_the_hash() {
        let args = json!({ "type": "Invoice" });
        let list = vec!["finance".to_string()];
        let base = entry(&args, &list);
        let hash = entry_hash(7, 1, &base, GENESIS);
        assert_eq!(hash.len(), 64);
        assert_ne!(hash, entry_hash(8, 1, &base, GENESIS));
        assert_ne!(hash, entry_hash(7, 2, &base, GENESIS));
        assert_ne!(hash, entry_hash(7, 1, &base, &hash));
        assert_ne!(hash, entry_hash(7, 1, &Entry { outcome: "refused", ..base.clone() }, GENESIS));
        assert_ne!(hash, entry_hash(7, 1, &Entry { via: Some(""), ..base.clone() }, GENESIS));
        let null = Value::Null;
        assert_ne!(hash, entry_hash(7, 1, &Entry { disclosed: Some(&null), ..base.clone() }, GENESIS));
        // Nothing in one field can pass for another: moving text across a boundary changes the bytes.
        let (one, two) = (vec!["a,b".to_string()], vec!["a".to_string(), "b".to_string()]);
        assert_ne!(canonical(1, 1, &Entry { records: &one, ..base.clone() }, GENESIS), canonical(1, 1, &Entry { records: &two, ..base.clone() }, GENESIS));
        assert_ne!(canonical(1, 1, &Entry { actor_id: "da", tool: "nafind", ..base.clone() }, GENESIS), canonical(1, 1, &Entry { actor_id: "dana", tool: "find", ..base }, GENESIS));
    }

    #[test]
    fn a_sink_never_goes_to_a_clouds_metadata_service() {
        for url in ["https://169.254.169.254/latest", "https://metadata.google.internal/x", "https://[fe80::1]/x", "https://[fd00:ec2::254]/x", "https://100.100.100.200/x"] {
            assert!(sink_refused(url).is_some_and(|why| why.contains("metadata")), "{url}");
        }
        assert!(sink_refused("ftp://siem.example.com").is_some());
        assert!(sink_refused("https://user:pw@siem.example.com").is_some());
        assert!(sink_refused("http://93.184.216.34/collect").is_some_and(|why| why.contains("https")));
        assert_eq!(sink_refused("https://93.184.216.34/collect"), None);
        let sink = Sink { url: "https://169.254.169.254/latest".into(), host: "169.254.169.254".into(), auth: Auth::Bearer };
        assert_eq!(post(&sink, "hunter2", b"{}"), Err("refused_address"));
    }
}
