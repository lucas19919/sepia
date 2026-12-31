//! The audit log: writing an entry, sealing entries into a chain, `verify`, and sending them to a SIEM. An entry never
//! holds a secret.
//!
//! Writing an entry takes no lock another entry waits for. It keeps the SHA-256 of its own fields (see [`canonical`]) and
//! puts its id in `sepia.audit_waiting`, in one statement. `seal_pending` then takes what has committed off that list and
//! chains it in `sepia.audit_seals`, where each seal's hash covers the one before it. So entries are sealed in the order
//! they became visible, not the order of their ids, and one from a long transaction is sealed once it commits.

use postgres::{Client, GenericClient, IsolationLevel, SimpleQueryMessage};
use sepia_gateway::hosts;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// The canonical form's name, written first in every entry's content hash.
const FORM: &str = "sepia.audit/2";
/// The form of an entry from before seals, whose hash also covered the entry before it.
const CHAINED_FORM: &str = "sepia.audit/1";
/// The canonical form's name for each batched chain seal in `sepia.audit_seals`.
const SEAL_FORM: &str = "sepia.audit_seal/1";
/// The advisory lock sealers take, so one seals at a time. Nothing else takes it.
const SEAL_LOCK: i64 = 7364940;
/// The `prev_hash` of the first seal in the chain.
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

/// What an entry's content hash is taken over: `sepia.audit/2\n`, id, microseconds since 1970 UTC, and its fields.
pub fn canonical(id: i64, at_micros: i64, entry: &Entry<'_>) -> Vec<u8> {
    let mut out = Vec::with_capacity(512);
    out.extend_from_slice(FORM.as_bytes());
    out.push(b'\n');
    put(&mut out, Some(id.to_string().as_bytes()));
    put(&mut out, Some(at_micros.to_string().as_bytes()));
    out.extend_from_slice(&body(entry));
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
    crate::text::hex_encode(bytes)
}

/// An entry's content hash, computed synchronously on insert without locking `sepia.audit_chain`.
pub fn entry_hash(id: i64, at_micros: i64, entry: &Entry<'_>) -> String {
    hex(&Sha256::digest(canonical(id, at_micros, entry)))
}

/// The hash of an entry from before seals: its fields, then the hash of the entry before it.
pub fn chained_hash(id: i64, at_micros: i64, entry: &Entry<'_>, prev_hash: &str) -> String {
    let mut out = Vec::with_capacity(512);
    out.extend_from_slice(CHAINED_FORM.as_bytes());
    out.push(b'\n');
    put(&mut out, Some(id.to_string().as_bytes()));
    put(&mut out, Some(at_micros.to_string().as_bytes()));
    out.extend_from_slice(&body(entry));
    put(&mut out, Some(prev_hash.as_bytes()));
    hex(&Sha256::digest(out))
}

/// A chain seal's hash, binding `(seq, audit_id, entry_hash)` to the previous seal's `chain_hash`.
pub fn seal_hash(seq: i64, audit_id: i64, entry_hash: &str, prev_hash: &str) -> String {
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(SEAL_FORM.as_bytes());
    out.push(b'\n');
    put(&mut out, Some(seq.to_string().as_bytes()));
    put(&mut out, Some(audit_id.to_string().as_bytes()));
    put(&mut out, Some(entry_hash.as_bytes()));
    put(&mut out, Some(prev_hash.as_bytes()));
    hex(&Sha256::digest(out))
}

/// Appends an entry onto the log inside a transaction the caller holds and commits, lock-free with respect to other
/// readers and writers.
pub fn append<C: GenericClient>(txn: &mut C, entry: &Entry<'_>) -> Result<i64, postgres::Error> {
    append_line(txn, &line(entry))
}

/// The same for entries written as [`line`] writes them, a `;` between them, in one trip. It gives the first one's id.
pub fn append_line<C: GenericClient>(txn: &mut C, line: &str) -> Result<i64, postgres::Error> {
    Ok(added(&txn.simple_query(line)?).expect("lock-free audit insert returns its id"))
}

/// Appends an entry onto the log in a transaction of its own, lock-free with respect to other callers.
pub fn write(client: &mut Client, entry: &Entry<'_>) -> Result<i64, postgres::Error> {
    append_line(client, &line(entry))
}

/// The statement that writes an entry, hashes it in Postgres and puts it on the list to be sealed. What the entry says
/// goes over as hexadecimal, so none of it can be read as SQL.
pub fn line(entry: &Entry<'_>) -> String {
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
        "WITH row_data AS MATERIALIZED (
            SELECT nextval(pg_get_serial_sequence('sepia.audit', 'id')) AS id,
                   (extract(epoch FROM now()) * 1000000)::bigint AS at,
                   convert_from('\\x{says}'::bytea, 'UTF8')::jsonb AS e
         ), added AS (INSERT INTO sepia.audit (id, actor_id, level, compartments, model_version, tool, args, outcome, records, withheld, millis, via, through, disclosed, entry_hash)
         SELECT id, e->>'actor', (e->>'level')::int, {compartments}, e->>'version', e->>'tool', e->'args', e->>'outcome', {records}, {withheld},
                (e->>'millis')::int, e->>'via', e->>'through', e->'disclosed',
                encode(sha256(convert_to(concat('{FORM}', chr(10), length(id::text), ':', id, chr(10), length(at::text), ':', at, chr(10)), 'UTF8')
                    || '\\x{body}'::bytea), 'hex')
         FROM row_data RETURNING id
         ), waits AS (INSERT INTO sepia.audit_waiting (audit_id) SELECT id FROM added)
         SELECT id FROM added",
        says = hex(says.to_string().as_bytes()),
        body = hex(&body(entry)),
        compartments = list("compartments"),
        records = list("records"),
        withheld = list("withheld"),
    )
}

/// The id [`line`] gave its entry.
fn added(said: &[SimpleQueryMessage]) -> Option<i64> {
    said.iter().find_map(|message| match message {
        SimpleQueryMessage::Row(row) => row.get(0)?.parse().ok(),
        _ => None,
    })
}

/// Seals every committed entry that waits, up to 500 in each transaction, and says how many it sealed. Only sealers wait
/// for each other.
pub fn seal_pending(client: &mut Client) -> Result<u64, postgres::Error> {
    let mut total = 0u64;
    loop {
        let mut txn = client.build_transaction().isolation_level(IsolationLevel::ReadCommitted).start()?;
        txn.execute("SELECT pg_advisory_xact_lock($1)", &[&SEAL_LOCK])?;
        txn.execute(
            "INSERT INTO sepia.audit_chain (one, last_seq, last_id, last_hash)
             SELECT true, s.seq, s.audit_id, s.chain_hash
             FROM (SELECT seq, audit_id, chain_hash FROM sepia.audit_seals ORDER BY seq DESC LIMIT 1) s
             RIGHT JOIN (SELECT true AS one) d ON true
             ON CONFLICT (one) DO NOTHING",
            &[],
        )?;
        let head = txn.query_one("SELECT COALESCE(last_seq, 0), COALESCE(last_hash, $1) FROM sepia.audit_chain WHERE one", &[&GENESIS])?;
        let (mut seq, mut prev): (i64, String) = (head.get(0), head.get(1));
        let rows = txn.query(
            "SELECT a.id, a.entry_hash FROM sepia.audit_waiting w JOIN sepia.audit a ON a.id = w.audit_id
             WHERE a.entry_hash IS NOT NULL ORDER BY a.id LIMIT $1",
            &[&BATCH],
        )?;
        if rows.is_empty() {
            txn.commit()?;
            break;
        }
        let n = rows.len();
        let (mut seqs, mut ids, mut prevs, mut chains) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
        let mut last_id = 0i64;
        for row in &rows {
            let audit_id: i64 = row.get(0);
            let ehash: String = row.get(1);
            seq += 1;
            let chain = seal_hash(seq, audit_id, &ehash, &prev);
            seqs.push(seq);
            ids.push(audit_id);
            prevs.push(prev);
            chains.push(chain.clone());
            prev = chain;
            last_id = audit_id;
        }
        txn.execute(
            "INSERT INTO sepia.audit_seals (seq, audit_id, prev_hash, chain_hash)
             SELECT * FROM unnest($1::bigint[], $2::bigint[], $3::text[], $4::text[])",
            &[&seqs, &ids, &prevs, &chains],
        )?;
        txn.execute("DELETE FROM sepia.audit_waiting WHERE audit_id = ANY($1)", &[&ids])?;
        txn.execute(
            "UPDATE sepia.audit_chain SET last_seq = $1, last_id = $2, last_hash = $3 WHERE one",
            &[&seq, &last_id, &prev],
        )?;
        txn.commit()?;
        total += n as u64;
        if (n as i64) < BATCH {
            break;
        }
    }
    Ok(total)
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
    /// How many entries are chained in `sepia.audit_seals`.
    pub chained: u64,
    /// How many entries are written and wait to be sealed.
    pub unsealed: u64,
    pub first: Option<i64>,
    pub last: Option<i64>,
    /// How many entries were written before the chain began, which can't be checked.
    pub before_chain: u64,
    /// Everything wrong, in the order of the log, up to `MOST_BREAKS`.
    pub breaks: Vec<Break>,
}

/// The most breaks `verify` lists, after which the chain is plainly broken anyway.
pub const MOST_BREAKS: usize = 100;
pub const PAGE: i64 = 5000;

impl Verified {
    pub fn holds(&self) -> bool {
        self.breaks.is_empty()
    }

    pub fn report(&self) -> Value {
        json!({
            "holds": self.holds(),
            "chained": self.chained,
            "unsealed": self.unsealed,
            "first": self.first,
            "last": self.last,
            "before_chain": self.before_chain,
            "first_break": self.breaks.first().map(Break::line),
            "breaks": self.breaks.iter().map(Break::line).collect::<Vec<_>>(),
        })
    }
}

/// Walks the sealed chain (`sepia.audit_seals`) and every entry's content hash (`sepia.audit`) in one read-only
/// snapshot of the log, reporting any modification, deletion, unchained insertion, or tail truncation.
pub fn verify(client: &mut Client) -> Result<Verified, postgres::Error> {
    let mut txn = client.build_transaction().read_only(true).isolation_level(IsolationLevel::RepeatableRead).start()?;
    let mut found = Verified::default();
    let first_hashed: Option<i64> = txn.query_one("SELECT min(id) FROM sepia.audit WHERE entry_hash IS NOT NULL", &[])?.get(0);
    let first_sealed: Option<i64> = txn.query_one("SELECT min(audit_id) FROM sepia.audit_seals", &[])?.get(0);
    let first = match (first_hashed, first_sealed) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    let head: Option<(Option<i64>, Option<i64>, Option<String>)> = txn
        .query_opt("SELECT last_seq, last_id, last_hash FROM sepia.audit_chain WHERE one", &[])?
        .map(|r| (r.get(0), r.get(1), r.get(2)));
    let Some(first) = first else {
        found.before_chain = txn.query_one("SELECT count(*) FROM sepia.audit", &[])?.get::<_, i64>(0) as u64;
        if let Some((_, Some(head_id), _)) = head {
            found.breaks.push(Break::CutOff { last: None, head: head_id });
        }
        return Ok(found);
    };
    found.first = Some(first);
    found.before_chain = txn.query_one("SELECT count(*) FROM sepia.audit WHERE id < $1", &[&first])?.get::<_, i64>(0) as u64;
    let note = |found: &mut Verified, b: Break| {
        if found.breaks.len() < MOST_BREAKS {
            found.breaks.push(b);
        }
    };

    // 1. Walk `sepia.audit_seals` in strict `seq` order and verify every seal links to the previous seal and to an
    //    intact row in `sepia.audit`.
    let mut expected_seq = 1i64;
    let mut expected_hash = GENESIS.to_string();
    let mut last_seq: Option<i64> = None;
    let mut last_audit_id: Option<i64> = None;
    let mut last_hash: Option<String> = None;
    let mut from_seq = 1i64;
    let mut prev_present_id: Option<i64> = None;
    let mut pending_missing_after: Option<Option<i64>> = None;
    loop {
        let rows = txn.query(
            "SELECT s.seq, s.audit_id, s.prev_hash, s.chain_hash, a.entry_hash
             FROM sepia.audit_seals s
             LEFT JOIN sepia.audit a ON a.id = s.audit_id
             WHERE s.seq >= $1 ORDER BY s.seq LIMIT $2",
            &[&from_seq, &PAGE],
        )?;
        if rows.is_empty() {
            break;
        }
        for row in &rows {
            let seq: i64 = row.get(0);
            let audit_id: i64 = row.get(1);
            let prev: String = row.get(2);
            let chain: String = row.get(3);
            let stored_entry_hash: Option<String> = row.get(4);
            from_seq = seq + 1;
            if seq != expected_seq || prev != expected_hash {
                note(&mut found, Break::Missing { after: last_audit_id, before: audit_id });
            }
            match stored_entry_hash {
                None => {
                    if pending_missing_after.is_none() {
                        pending_missing_after = Some(prev_present_id);
                    }
                }
                Some(ehash) => {
                    if let Some(after) = pending_missing_after.take() {
                        note(&mut found, Break::Missing { after, before: audit_id });
                    }
                    if seal_hash(seq, audit_id, &ehash, &prev) != chain {
                        note(&mut found, Break::Changed { id: audit_id });
                    }
                    prev_present_id = Some(audit_id);
                    found.chained += 1;
                }
            }
            expected_seq = seq + 1;
            expected_hash = chain.clone();
            last_seq = Some(seq);
            last_audit_id = Some(audit_id);
            last_hash = Some(chain);
        }
    }
    // If trailing sealed rows were deleted from `sepia.audit`, report CutOff at the chain head.
    if pending_missing_after.is_some()
        && let Some(head_id) = head.as_ref().and_then(|(_, id, _)| *id).or(last_audit_id)
    {
        note(&mut found, Break::CutOff { last: prev_present_id, head: head_id });
    }
    found.last = prev_present_id;
    if let Some((Some(head_seq), Some(head_id), head_hash)) = head
        && (Some(head_seq) != last_seq || Some(head_id) != last_audit_id || head_hash != last_hash)
    {
        if last_seq.is_none_or(|l| head_seq > l) {
            note(&mut found, Break::CutOff { last: prev_present_id, head: head_id });
        } else if let Some(l) = last_audit_id {
            note(&mut found, Break::Missing { after: Some(head_id), before: l });
        }
    }

    // 2. Walk every row in `sepia.audit` from `first` onward: verify its content hash matches its columns, detect
    //    any row slipped in without an `entry_hash` (`Unchained`), and count any committed rows still awaiting sealing.
    //    An entry is either sealed or waiting: anything else was put there around Sepia.
    let mut from_id = first;
    let mut chained_to = GENESIS.to_string();
    let mut chained_last: Option<i64> = None;
    loop {
        let rows = txn.query(
            "SELECT a.id, (extract(epoch FROM a.at) * 1000000)::bigint, a.actor_id, a.level, a.compartments, a.model_version, a.tool, a.args, a.outcome, a.records,
                    a.withheld, a.millis, a.via, a.through, a.disclosed, a.entry_hash, (s.audit_id IS NOT NULL), a.prev_hash, (w.audit_id IS NOT NULL)
             FROM sepia.audit a
             LEFT JOIN sepia.audit_seals s ON s.audit_id = a.id
             LEFT JOIN sepia.audit_waiting w ON w.audit_id = a.id
             WHERE a.id >= $1 ORDER BY a.id LIMIT $2",
            &[&from_id, &PAGE],
        )?;
        if rows.is_empty() {
            break;
        }
        for row in &rows {
            let id: i64 = row.get(0);
            from_id = id + 1;
            let stored: Option<String> = row.get(15);
            let Some(stored) = stored else {
                note(&mut found, Break::Unchained { id });
                continue;
            };
            let is_sealed: bool = row.get(16);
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
            // One from before seals is chained to the entry before it too.
            let hashed = match row.get::<_, Option<String>>(17) {
                Some(prev) => {
                    if prev != chained_to {
                        note(&mut found, Break::Missing { after: chained_last, before: id });
                    }
                    chained_to = stored.clone();
                    chained_last = Some(id);
                    chained_hash(id, row.get(1), &entry, &prev)
                }
                None => entry_hash(id, row.get(1), &entry),
            };
            if hashed != stored && !found.breaks.contains(&Break::Changed { id }) {
                note(&mut found, Break::Changed { id });
            }
            if !is_sealed {
                if row.get(18) {
                    found.unsealed += 1;
                } else {
                    note(&mut found, Break::Unchained { id });
                }
            }
        }
    }
    // One that waits but isn't on the log was deleted before it was sealed.
    if let Some(gone) = txn.query_opt("SELECT w.audit_id FROM sepia.audit_waiting w WHERE NOT EXISTS (SELECT 1 FROM sepia.audit a WHERE a.id = w.audit_id) ORDER BY w.audit_id LIMIT 1", &[])? {
        let last = found.last;
        note(&mut found, Break::CutOff { last, head: gone.get(0) });
    }
    txn.commit()?;
    Ok(found)
}

// Out: the export and the sink

/// The columns an entry goes out with, in `event`'s order, and where they come from. Pre-seal entries keep their own
/// `a.prev_hash`; entries written after seals use `s.prev_hash`, `s.seq` and `s.chain_hash` (missing until sealed).
pub const EVENT_COLUMNS: &str = "a.id, to_char(a.at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), a.actor_id, a.level, a.compartments, a.model_version, a.tool, a.args,
    a.outcome, a.records, a.withheld, a.millis, a.via, a.through, a.disclosed, s.prev_hash, a.entry_hash, s.seq, s.chain_hash, a.prev_hash";
pub const EVENTS_FROM: &str = "sepia.audit a LEFT JOIN sepia.audit_seals s ON s.audit_id = a.id";

/// One entry as it goes out of Sepia, as JSON. Pre-seal entries export in their original shape so an upgrade never
/// alters exported history.
pub fn event(row: &postgres::Row) -> Value {
    let legacy_prev: Option<String> = row.get(19);
    let mut out = json!({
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
        "prev_hash": legacy_prev.clone().or_else(|| row.get::<_, Option<String>>(15)),
        "entry_hash": row.get::<_, Option<String>>(16),
    });
    if legacy_prev.is_none()
        && let Some(obj) = out.as_object_mut()
    {
        obj.insert("seq".to_string(), json!(row.get::<_, Option<i64>>(17)));
        obj.insert("chain_hash".to_string(), json!(row.get::<_, Option<String>>(18)));
    }
    out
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
    let mut conn: crate::conn::Conn = if address.https {
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| "tls_failed")?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(address.host.trim_start_matches('[').trim_end_matches(']').to_string()).map_err(|_| "tls_failed")?;
        let client = rustls::ClientConnection::new(Arc::new(config), name).map_err(|_| "tls_failed")?;
        crate::conn::Conn::Tls(Box::new(rustls::StreamOwned::new(client, tcp)))
    } else {
        crate::conn::Conn::Plain(tcp)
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
    seal_pending(client)?;
    let state = client.query_opt("SELECT sent_seq, problem IS NOT NULL AND tried_at > now() - make_interval(secs => $1) FROM sepia.audit_sink WHERE one", &[&WAIT_AFTER_A_PROBLEM_SECONDS])?;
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
    // In the order they were sealed, which has no gaps, so an entry that committed late is never passed over.
    let rows = client.query(&format!("SELECT {EVENT_COLUMNS} FROM {EVENTS_FROM} WHERE s.seq > $1 ORDER BY s.seq LIMIT $2"), &[&sent, &BATCH])?;
    let Some((last, last_seq)) = rows.last().map(|r| (r.get::<_, i64>(0), r.get::<_, i64>(17))) else { return Ok(Value::Null) };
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
            client.execute("UPDATE sepia.audit_sink SET sent_id = $1, sent_seq = $2, sent_at = now(), tried_at = now(), problem = NULL WHERE one AND sent_seq = $3", &[&last, &last_seq, &sent])?;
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
        assert_eq!(entry_hash(7, 1, &entry(&a, &list)), entry_hash(7, 1, &entry(&b, &list)));
    }

    #[test]
    fn every_field_and_the_entry_before_change_the_hash() {
        let args = json!({ "type": "Invoice" });
        let list = vec!["finance".to_string()];
        let base = entry(&args, &list);
        let hash = entry_hash(7, 1, &base);
        assert_eq!(hash.len(), 64);
        assert_ne!(hash, entry_hash(8, 1, &base));
        assert_ne!(hash, entry_hash(7, 2, &base));
        assert_ne!(seal_hash(1, 7, &hash, GENESIS), seal_hash(1, 7, &hash, &hash));
        assert_ne!(hash, entry_hash(7, 1, &Entry { outcome: "refused", ..base.clone() }));
        assert_ne!(hash, entry_hash(7, 1, &Entry { via: Some(""), ..base.clone() }));
        let null = Value::Null;
        assert_ne!(hash, entry_hash(7, 1, &Entry { disclosed: Some(&null), ..base.clone() }));
        // Nothing in one field can pass for another: moving text across a boundary changes the bytes.
        let (one, two) = (vec!["a,b".to_string()], vec!["a".to_string(), "b".to_string()]);
        assert_ne!(canonical(1, 1, &Entry { records: &one, ..base.clone() }), canonical(1, 1, &Entry { records: &two, ..base.clone() }));
        assert_ne!(canonical(1, 1, &Entry { actor_id: "da", tool: "nafind", ..base.clone() }), canonical(1, 1, &Entry { actor_id: "dana", tool: "find", ..base }));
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
