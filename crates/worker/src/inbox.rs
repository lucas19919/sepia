//! Email in: replies to mail Sepia sent, read back from each mail system's inbox onto the
//! decision they answer.
//!
//! - **Reading.** Each system whose profile is `type: mail` is read through its connector, whose login comes only from
//!   `SEPIA_SOURCE_<SYSTEM>_DSN` or is sealed, and only if that login names an IMAP port or is a JMAP server's. The
//!   connector only ever reads, from where the last read got to (a UID, or a JMAP account's state), so nothing in the
//!   mailbox changes and each message is read once.
//! - **Matching.** Sepia's message for a call has the outbox's key in its Message-ID, and the key holds a random part,
//!   so it can't be guessed. A reply that names one in its In-Reply-To or References, for a call that was handed to the
//!   server, answers that call's decision. Nothing else matches: not the sender's address, not the subject.
//! - **Held.** A reply that names nothing Sepia sent is held for a person who may manage, at the mail system's level,
//!   and never guessed onto a decision.
//! - **Agents.** A reply to what an agent proposed puts the record back on its list, so it reads the answer.
//!
//! What's kept is what an outsider wrote. The engine shows it marked as untrusted text, at the level of the work it
//! answers, so nobody who can't read the decision learns it exists.
//!
//! **Threads** (Email). A mail system that a thread type's actions send through, such as the Email
//! app's mailbox, is the firm's own mailbox, kept as threads. Its first read goes back [`THREAD_DAYS`] days, and every
//! message it reads is filed into a record of that type, one per thread, rather than held:
//! - A message joins the thread of a message it refers to, by the ids in its In-Reply-To and References, whoever's
//!   they are, or, over JMAP, the thread the server put it in. Sepia itself never joins two messages by their subject
//!   or sender. A message that refers to none of the thread's starts a new one. A reply to Sepia's own still answers
//!   its decision as above, and joins its thread too.
//! - Over JMAP and with Microsoft 365, what the firm sent from its own mailbox, outside Sepia, is read from Sent too:
//!   it joins its thread as the firm's, and if it's the latest, it's their turn. It's never a reply to anything, and it
//!   starts a thread only when someone outside wrote back in it, so the firm's other mail isn't kept.
//! - A thread is linked to whoever wrote, through each of its type's links to a type with an `email`: where exactly one
//!   record has the sender's address, it's linked, and what that record links to, the thread's other links follow,
//!   such as a contact's client. Where only the sender's domain matches a record's address or website, it's a
//!   possible match for a person to confirm or reject in Decisions, never a link of its own. A free mail provider's
//!   domain says nothing, so it's never compared.
//! - A thread's level is raised by what it links to, as its type's `raise` says, so a thread with a client someone
//!   can't read is one they can't read either. Its messages are kept in `sepia.email_messages`, read only through the
//!   engine's `thread` read, at the thread's level and marked as untrusted.
//! - What the firm sends through the outbox in reply joins its thread too, as the outbox finishes it: see [`file_sent`].
//! - Beside its text, a message keeps its HTML, who it was copied to and its attachments by name, and what Sepia found
//!   in it (`sepia_engine::mailsafe`): whether it reads as instructions to whoever handles it, and whether its sender's
//!   domain is made to look like one the firm writes with. A thread with such a message is marked `warned`, where its
//!   type has that, which its pack can flag for a person.
//!
//! **Calendars and address books**. A mail server that keeps them, as the one Sepia runs does, gives its meetings and
//! cards with its mail, and Microsoft 365 its meetings. A meeting is filed into the model's type that is the language's
//! `Schedulable` and keeps an `event_uid`, one record per meeting, linked to whoever comes by their address as a thread
//! is. One that's called off, or goes from its calendar, stays as a record that's gone from its source, and its
//! `called_off` says so, where its type has that. A card whose address no record has yet becomes one of the type that thread links to by address, such as CRM's
//! contacts. Each takes the level of the mailbox it came from, held for that mailbox's readers as its threads are.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use crate::source::Connectors;
use postgres::Client;
use sepia_engine::tools::document_records::settle_kind;
use sepia_ontology::Compiled;
use sepia_ontology::check::Checker;
use sepia_ontology::model::Effect;
use sepia_schema::{ident, table};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// How many reads of one inbox a round makes at most, each of up to the connector's own limit of messages.
const MOST_READS_PER_ROUND: usize = 4;
/// The most meetings one read of a mail system files.
const MOST_MEETINGS: usize = 500;
/// How far back the first read of a mailbox kept as threads goes.
const THREAD_DAYS: i32 = 30;
/// Free mail providers, whose domain says nothing about who wrote.
const FREE_MAIL: [&str; 24] = [
    "gmail.com", "googlemail.com", "outlook.com", "hotmail.com", "hotmail.de", "live.com", "live.de", "msn.com", "yahoo.com", "yahoo.de", "icloud.com", "me.com",
    "mac.com", "aol.com", "gmx.de", "gmx.net", "gmx.at", "gmx.ch", "web.de", "t-online.de", "freenet.de", "proton.me", "protonmail.com", "mail.com",
];
/// How sure a matching domain alone makes Sepia that a thread is with a record: enough to ask a person, never to link.
const SAME_DOMAIN: f64 = 0.6;
/// More records than this with the sender's domain say nothing about which one wrote.
const MOST_WITH_A_DOMAIN: usize = 3;

/// The thread type a mail system's mail is filed into: a type shaped as a thread whose actions send through it.
pub fn thread_type_for(compiled: &Compiled, system: &str) -> Option<String> {
    let ont = &compiled.ontology;
    ont.object_types
        .iter()
        .filter(|(ty, _)| sepia_schema::apps::is_a_thread(ont, ty))
        .find(|(_, t)| t.actions.values().any(|a| a.effects.iter().chain(a.on_done.iter()).any(|e| matches!(e, Effect::Call { system: s, .. } if s == system))))
        .map(|(ty, _)| ty.clone())
}

/// The mail systems the model has, by their profile's type.
fn mail_systems(compiled: &Compiled) -> Vec<(String, String, String)> {
    let mut systems: Vec<(String, String, String)> = compiled
        .profiles
        .iter()
        .filter(|(_, p)| p.connector_type == "mail")
        .map(|(name, p)| (name.clone(), crate::outbox::connector_of(compiled, name), p.level.clone()))
        .collect();
    systems.sort();
    systems
}

/// Reads every mail system's new replies, and says what each read found.
pub fn read_replies(client: &mut Client, compiled: &Compiled, connectors: &Connectors) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    let mut out = Vec::new();
    let checker = Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    checker.run();
    for (system, connector, level) in mail_systems(compiled) {
        let level = compiled.ontology.levels.iter().position(|l| *l == level).unwrap_or(compiled.ontology.levels.len().saturating_sub(1)) as i32;
        let thread = thread_type_for(compiled, &system);
        let mut found = json!({ "system": system, "read": 0, "answered": 0, "held": 0 });
        if thread.is_some() {
            found["filed"] = json!(0);
            found["threads"] = json!(0);
        }
        // The mail server Sepia runs reads every active mailbox on it, and isn't read while it's suspended.
        let managed = managed_accounts(client, &system)?;
        if matches!(&managed, Some(None)) {
            found["off"] = json!(true);
            out.push(found);
            continue;
        }
        let accounts = managed.flatten();
        if let Some(accounts) = &accounts {
            crate::push::watch(connectors, &system, &connector, accounts);
            if accounts.is_empty() {
                out.push(found);
                continue;
            }
        }
        let joined = accounts.as_ref().map(|a| a.join(","));
        for _ in 0..MOST_READS_PER_ROUND {
            // Where the last read got to: an IMAP folder's UIDVALIDITY and last UID, or a cursor the connector gave,
            // such as a JMAP account's state.
            let place = client.query_opt("SELECT validity, last_uid, cursor FROM sepia.mail_inbox WHERE system = $1", &[&system])?;
            let since = place.and_then(|r| match (r.get::<_, Option<i64>>(0), r.get::<_, Option<i64>>(1), r.get::<_, Option<String>>(2)) {
                (_, _, Some(cursor)) if !cursor.is_empty() => Some(cursor),
                (Some(validity), Some(last), _) => Some(format!("{validity}:{last}")),
                _ => None,
            });
            // The first read starts on the day Sepia first sent mail through this system, so an inbox's older mail
            // isn't all held for a person. A mailbox kept as threads goes back a month.
            let after: Option<String> = if since.is_none() && thread.is_some() {
                client.query_one("SELECT to_char((now() - make_interval(days => $1)) AT TIME ZONE 'UTC', 'YYYY-MM-DD')", &[&THREAD_DAYS])?.get(0)
            } else if since.is_none() {
                client
                    .query_one(
                        "SELECT to_char(min(r.created_at) AT TIME ZONE 'UTC', 'YYYY-MM-DD') FROM sepia.outbox o JOIN sepia.runs r ON r.id = o.run_id WHERE o.system = $1",
                        &[&system],
                    )?
                    .get(0)
            } else {
                None
            };
            let read = connectors.read_mail(&system, &connector, since.as_deref(), after.as_deref(), joined.as_deref());
            let read = match read {
                Ok(read) => read,
                Err(problem) => {
                    client.execute(
                        "INSERT INTO sepia.mail_inbox (system, read_at, problem) VALUES ($1, now(), $2)
                         ON CONFLICT (system) DO UPDATE SET read_at = now(), problem = EXCLUDED.problem",
                        &[&system, &problem],
                    )?;
                    found["problem"] = json!(problem);
                    break;
                }
            };
            // A cursor the system had forgotten was read again from a day, and is said, as a sync says it.
            if read["expired"] == true {
                found["cursor_expired"] = json!(true);
            }
            if read["off"] == true {
                found["off"] = json!(true);
                break;
            }
            // A part a mail service wouldn't give, such as its calendar, is said, and what it gave is kept.
            for part in ["sent_problem", "calendar_problem", "contacts_problem"] {
                if let Some(said) = read[part].as_str() {
                    found[part] = json!(said);
                }
            }
            let kept = keep(client, compiled, &checker, &system, level, thread.as_deref(), &read)?;
            // A server that keeps calendars and address books gives them with its mail.
            if read.get("events").is_some() || read.get("cards").is_some() {
                let (meetings, cards) = crate::inbox::file_calendars(client, compiled, &system, accounts.is_some(), &read)?;
                found["meetings"] = json!(found["meetings"].as_i64().unwrap_or(0) + meetings);
                found["cards"] = json!(found["cards"].as_i64().unwrap_or(0) + cards);
            }
            // Every screen showing the thread type's records hears of what was filed.
            if kept.filed > 0
                && let Some(ty) = thread.as_deref()
                && let Err(e) = sepia_schema::events::notify(client, "records", Some(ty))
            {
                eprintln!("sepia: screens weren't told of new mail, so they see it at their next look: {e}");
            }
            found["read"] = json!(found["read"].as_i64().unwrap_or(0) + kept.answered + kept.held + kept.filed_only);
            found["answered"] = json!(found["answered"].as_i64().unwrap_or(0) + kept.answered);
            found["held"] = json!(found["held"].as_i64().unwrap_or(0) + kept.held);
            if thread.is_some() {
                found["filed"] = json!(found["filed"].as_i64().unwrap_or(0) + kept.filed);
                found["threads"] = json!(found["threads"].as_i64().unwrap_or(0) + kept.threads);
            }
            if read["more"] != true {
                break;
            }
        }
        out.push(found);
    }
    Ok(out)
}

/// For a system the mail server Sepia runs: `Some(Some(addresses))`, its active mailboxes, while it runs, and
/// `Some(None)` while it's suspended. `None` for any other mail system.
fn managed_accounts(client: &mut Client, system: &str) -> Result<Option<Option<Vec<String>>>, postgres::Error> {
    let there: bool = client.query_one("SELECT to_regclass('sepia.managed_mailboxes') IS NOT NULL AND to_regclass('sepia.managed_resources') IS NOT NULL", &[])?.get(0);
    if !there {
        return Ok(None);
    }
    let Some(row) = client.query_opt("SELECT state FROM sepia.managed_resources WHERE kind = 'stalwart' AND source = $1 AND state <> 'removed' ORDER BY id DESC LIMIT 1", &[&system])? else {
        return Ok(None);
    };
    if row.get::<_, String>(0) != "running" {
        return Ok(Some(None));
    }
    let rows = client.query("SELECT address FROM sepia.managed_mailboxes WHERE state = 'active' ORDER BY address", &[])?;
    Ok(Some(Some(rows.iter().map(|r| r.get(0)).collect())))
}

/// Gives a thread the level of the mailbox it was filed from: that level, or held for its readers alone when the
/// mailbox is a person's own or names the roles that read it. A mailbox Sepia doesn't know holds it for nobody,
/// so it fails closed.
fn mailbox_floor(txn: &mut postgres::Transaction<'_>, ty: &str, id: &str, mailbox: &str) -> Result<(), postgres::Error> {
    let row = txn.query_opt("SELECT level, kind = 'personal' OR cardinality(reader_roles) > 0 FROM sepia.managed_mailboxes WHERE address = $1", &[&mailbox])?;
    let (level, held): (i32, bool) = row.map(|r| (r.get(0), r.get(1))).unwrap_or((0, true));
    txn.execute(
        "INSERT INTO sepia.level_floors (object_type, object_id, why, level, held) VALUES ($1, $2, 'mailbox:' || $3, $4, $5)
         ON CONFLICT (object_type, object_id, why) DO UPDATE SET level = EXCLUDED.level, held = EXCLUDED.held",
        &[&ty, &id, &mailbox, &level, &held],
    )?;
    Ok(())
}

/// The domains the firm knows, which a lookalike is a letter or two from: those it has written to or from, and those
/// of the addresses its records keep, in any type with an `email`. Never just whoever wrote in, or a lookalike that
/// wrote first would make the real one look like the lookalike.
fn known_domains(txn: &mut postgres::Transaction<'_>, compiled: &Compiled, system: &str) -> Result<Vec<String>, postgres::Error> {
    let mut known: Vec<String> = txn
        .query(
            "SELECT DISTINCT split_part(lower(a), '@', 2) FROM sepia.email_messages m, unnest(array_append(m.recipients, m.sender)) a
             WHERE m.system = $1 AND m.direction = 'out' AND a LIKE '%@%' LIMIT 5000",
            &[&system],
        )?
        .iter()
        .map(|r| r.get(0))
        .collect();
    for (name, t) in &compiled.ontology.object_types {
        if !t.properties.get("email").is_some_and(|p| p.ty == "string") {
            continue;
        }
        let there = txn.query_one("SELECT to_regclass($1) IS NOT NULL", &[&table(name)])?.get::<_, bool>(0);
        if !there {
            continue;
        }
        let rows = txn.query(&format!("SELECT DISTINCT split_part(lower(trim(email)), '@', 2) FROM {} WHERE email LIKE '%@%' LIMIT 5000", table(name)), &[])?;
        known.extend(rows.iter().map(|r| r.get::<_, String>(0)));
    }
    known.sort();
    known.dedup();
    Ok(known)
}

/// Whether a mailbox Sepia runs is held for some readers only: a person's own, one that names its roles, or one Sepia
/// doesn't know, which fails closed.
fn held_mailbox(txn: &mut postgres::Transaction<'_>, mailbox: &str) -> Result<bool, postgres::Error> {
    let row = txn.query_opt("SELECT kind = 'personal' OR cardinality(reader_roles) > 0 FROM sepia.managed_mailboxes WHERE address = $1", &[&mailbox])?;
    Ok(row.map(|r| r.get(0)).unwrap_or(true))
}

/// Keeps what an attachment says, as the connector read it, and its file until any scanned pages are read.
fn keep_passages(txn: &mut postgres::Transaction<'_>, document: &str, said: &Value) -> Result<(), postgres::Error> {
    let pieces: Vec<_> = said["chunks"].as_array().into_iter().flatten().enumerate().filter_map(|(n, p)| sepia_search::passages::Piece::read(p, n)).collect();
    sepia_search::passages::keep(txn, document, &pieces)?;
    let bytes = said["bytes"].as_str().and_then(|b| BASE64.decode(b).ok());
    sepia_search::scan::note(txn, document, said, bytes.as_deref()).map(|_| ())
}

/// Indexes the attachments of a message filed into a thread, as a reply's are: kept at least at the thread's
/// level, and held for nobody's search when the thread is held for its mailbox's readers.
fn persist_thread_attachments(txn: &mut postgres::Transaction<'_>, compiled: &Compiled, system: &str, ty: &str, id: &str, mail_level: i32, message_key: &str, message: &Value) -> Result<(), postgres::Error> {
    let Some(items) = message.get("extracted_attachments").and_then(Value::as_array).filter(|i| !i.is_empty()) else {
        return Ok(());
    };
    let held: bool = txn.query_one("SELECT EXISTS (SELECT 1 FROM sepia.level_floors WHERE object_type = $1 AND object_id = $2 AND held)", &[&ty, &id])?.get(0);
    let checker = Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    let need = checker.read_need(ty);
    let row_level: i32 = txn.query_opt(&format!("SELECT _level FROM {} WHERE _id = $1", table(ty)), &[&id])?.map(|r| r.get(0)).unwrap_or(need.level as i32);
    let level = if held { compiled.ontology.levels.len() as i32 } else { mail_level.max(need.level as i32).max(row_level) };
    let comps: Vec<String> = need.compartments.iter().cloned().collect();
    let digest = format!("{:x}", Sha256::digest(format!("{system}
{message_key}").as_bytes()));
    for item in items {
        let (Some(filename), Some(sha256)) = (item["filename"].as_str(), item["sha256"].as_str()) else { continue };
        let doc_id = format!("thread:{}:{}", &digest[..16], &sha256[..12.min(sha256.len())]);
        let added = txn.execute(
            "INSERT INTO sepia.documents (id, source, filename, mime_type, sha256, page_count, byte_size, level, compartments, title, metadata, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, '{}'::jsonb, 'sepia-worker') ON CONFLICT (id) DO NOTHING",
            &[
                &doc_id,
                &system,
                &filename,
                &item["mime_type"].as_str().unwrap_or("application/octet-stream"),
                &sha256,
                &(item["page_count"].as_i64().unwrap_or(1).max(1) as i32),
                &item["byte_size"].as_i64().unwrap_or(0).max(0),
                &level,
                &comps,
                &item["title"].as_str().unwrap_or(filename),
            ],
        )?;
        txn.execute(
            "INSERT INTO sepia.document_links (document_id, object_type, object_id, role) VALUES ($1, $2, $3, 'mail_attachment') ON CONFLICT (document_id, object_type, object_id) DO NOTHING",
            &[&doc_id, &ty, &id],
        )?;
        if added == 0 {
            continue;
        }
        settle_kind(txn, compiled, &doc_id)?;
        keep_passages(txn, &doc_id, item)?;
    }
    Ok(())
}

/// Stores extracted email attachments (PDF, text, HTML) into the semantic document tables,
/// inheriting at least the linked record's live clearance level and compartments.
fn persist_reply_attachments(
    txn: &mut postgres::Transaction<'_>,
    compiled: &Compiled,
    system: &str,
    reply_id: i64,
    object: &str,
    mail_level: i32,
    message: &Value,
) -> Result<(), postgres::Error> {
    let Some(items) = message.get("extracted_attachments").and_then(Value::as_array) else {
        return Ok(());
    };
    if items.is_empty() {
        return Ok(());
    }
    let Some((ty, oid)) = object.split_once('/') else {
        return Ok(());
    };
    if !compiled.ontology.object_types.contains_key(ty) {
        return Ok(());
    }
    let checker = sepia_ontology::check::Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    let need = checker.read_need(ty);
    let row_level: i32 = txn
        .query_opt(&format!("SELECT _level FROM {} WHERE _id = $1", sepia_schema::table(ty)), &[&oid])?
        .map(|r| r.get(0))
        .unwrap_or(need.level as i32);
    let doc_level = mail_level.max(need.level as i32).max(row_level);
    let comps: Vec<String> = need.compartments.iter().cloned().collect();
    let empty_meta = json!({});

    for item in items {
        let Some(filename) = item.get("filename").and_then(Value::as_str) else { continue };
        let Some(sha256) = item.get("sha256").and_then(Value::as_str) else { continue };
        let mime_type = item.get("mime_type").and_then(Value::as_str).unwrap_or("application/octet-stream");
        let title = item.get("title").and_then(Value::as_str).unwrap_or(filename);
        let page_count = item.get("page_count").and_then(Value::as_i64).unwrap_or(1).max(1) as i32;
        let byte_size = item.get("byte_size").and_then(Value::as_i64).unwrap_or(0).max(0);
        let doc_id = format!("mail:{reply_id}:{}", &sha256[..12.min(sha256.len())]);

        txn.execute(
            "INSERT INTO sepia.documents (id, source, filename, mime_type, sha256, page_count, byte_size, level, compartments, title, reply_id, metadata, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, 'sepia-worker')
             ON CONFLICT (id) DO NOTHING",
            &[&doc_id, &system, &filename, &mime_type, &sha256, &page_count, &byte_size, &doc_level, &comps, &title, &reply_id, &empty_meta],
        )?;
        txn.execute(
            "INSERT INTO sepia.document_links (document_id, object_type, object_id, role)
             VALUES ($1, $2, $3, 'mail_attachment')
             ON CONFLICT (document_id, object_type, object_id) DO NOTHING",
            &[&doc_id, &ty, &oid],
        )?;
        settle_kind(txn, compiled, &doc_id)?;
        if item["chunks"].is_array() {
            keep_passages(txn, &doc_id, item)?;
        }
    }
    Ok(())
}

/// The call a reply names, if it names one of Sepia's that went to the server.
struct Answered {
    run: i64,
    sent_to: Option<String>,
    object: Option<String>,
    action: String,
    proposer: String,
    by_agent: bool,
}

fn answered(txn: &mut postgres::Transaction<'_>, system: &str, keys: &[String]) -> Result<Option<Answered>, postgres::Error> {
    for key in keys {
        // A call that was never handed to the server can't have been answered, whatever a message says.
        let row = txn.query_opt(
            "SELECT o.run_id, o.params->>'to', r.object_type, r.object_id, r.action, r.actor_id, COALESCE(a.kind = 'agent', false)
             FROM sepia.outbox o JOIN sepia.runs r ON r.id = o.run_id LEFT JOIN sepia.actors a ON a.id = r.actor_id
             WHERE o.idempotency_key = $1 AND o.system = $2 AND o.attempts > 0",
            &[key, &system],
        )?;
        if let Some(row) = row {
            let (ty, id): (String, Option<String>) = (row.get(2), row.get(3));
            return Ok(Some(Answered { run: row.get(0), sent_to: row.get(1), object: id.map(|id| format!("{ty}/{id}")), action: row.get(4), proposer: row.get(5), by_agent: row.get(6) }));
        }
    }
    Ok(None)
}

/// What one read kept.
struct Kept {
    answered: i64,
    held: i64,
    /// Filed into a thread, answering nothing Sepia sent.
    filed_only: i64,
    /// Filed into a thread, whatever else became of it.
    filed: i64,
    /// Threads it started.
    threads: i64,
}

/// Keeps one read's messages and where it got to, together, so a read that stops part way is read again and nothing
/// is kept twice. Gives how many it matched, held and filed into threads.
fn keep(client: &mut Client, compiled: &Compiled, checker: &Checker<'_>, system: &str, level: i32, thread: Option<&str>, read: &Value) -> Result<Kept, Box<dyn std::error::Error>> {
    let mut txn = client.transaction()?;
    let validity = read["validity"].as_i64();
    let (mut answered_count, mut held_count) = (0i64, 0i64);
    let mut kept = Kept { answered: 0, held: 0, filed_only: 0, filed: 0, threads: 0 };
    let mut records: Vec<String> = Vec::new();
    let mut touched: Vec<(String, bool)> = Vec::new();
    // Threads filed from one of the server's mailboxes, whose attachments are indexed once their level is worked out.
    let mut held_ids: Vec<String> = Vec::new();
    let known = if thread.is_some() { known_domains(&mut txn, compiled, system)? } else { Vec::new() };
    let mark = sepia_search::index::history_mark(&mut txn)?;
    // The server's threads that someone outside wrote in, in this read: a message the firm sent starts a thread only
    // in one of those, so its own mail to anyone else isn't kept.
    let written_to: HashSet<&str> = read["messages"].as_array().into_iter().flatten().filter(|m| m["own"] != true).filter_map(|m| m["thread"].as_str()).collect();
    for message in read["messages"].as_array().into_iter().flatten() {
        let key = message["message_id"]
            .as_str()
            .or(message["key"].as_str())
            .map(|id| id.chars().take(300).collect::<String>())
            .unwrap_or_else(|| format!("{}:{}", validity.unwrap_or(0), message["uid"]));
        // What the firm sent itself, read from its Sent mailbox, is never a reply to anything: it only joins its thread.
        let own = message["own"] == true;
        let keys: Vec<String> = if own { Vec::new() } else { message["answers"].as_array().into_iter().flatten().filter_map(|k| k.as_str().map(str::to_string)).collect() };
        let found = answered(&mut txn, system, &keys)?;
        if own && thread.is_none() {
            continue;
        }
        // The firm's own mailbox keeps every message in its thread. One that answers nothing Sepia sent is only that.
        if let Some(ty) = thread {
            if let Some((id, new)) = file(&mut txn, system, ty, &key, message, &written_to, &known)? {
                if let Some(mailbox) = message["mailbox"].as_str().map(str::to_lowercase) {
                    txn.execute("UPDATE sepia.email_messages SET mailbox = $3 WHERE system = $1 AND message_key = $2", &[&system, &key, &mailbox])?;
                    mailbox_floor(&mut txn, ty, &id, &mailbox)?;
                    held_ids.push(id.clone());
                } else {
                    persist_thread_attachments(&mut txn, compiled, system, ty, &id, level, &key, message)?;
                }
                kept.filed += 1;
                kept.threads += new as i64;
                records.push(format!("{ty}/{id}"));
                if !touched.iter().any(|(t, _)| *t == id) {
                    touched.push((id, new));
                }
                if found.is_none() {
                    kept.filed_only += 1;
                }
            }
            if found.is_none() {
                continue;
            }
        }
        let text = |name: &str| message[name].as_str().map(str::to_string);
        let flag = |name: &str| message[name].as_bool().unwrap_or(false);
        let state = if found.is_some() { "answered" } else { "held" };
        let kept_level = if found.is_some() { 0 } else { level };
        let sent_at = text("sent_at").filter(|t| !t.is_empty());
        let attachments = message["attachments"].as_i64().unwrap_or(0) as i32;
        let added = txn.query_opt(
            "INSERT INTO sepia.mail_replies (system, message_key, run_id, object, state, sender, sent_to, subject, body, quoted, truncated, automatic, attachments, level, sent_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15::text::timestamptz)
             ON CONFLICT (system, message_key) DO NOTHING RETURNING id",
            &[
                &system,
                &key,
                &found.as_ref().map(|f| f.run),
                &found.as_ref().and_then(|f| f.object.clone()),
                &state,
                &text("from"),
                &found.as_ref().and_then(|f| f.sent_to.clone()),
                &text("subject"),
                &text("text").unwrap_or_default(),
                &flag("quoted"),
                &flag("truncated"),
                &flag("automatic"),
                &attachments,
                &kept_level,
                &sent_at,
            ],
        )?;
        let Some(reply_row) = added else {
            continue;
        };
        let reply_id: i64 = reply_row.get(0);
        match &found {
            Some(f) => {
                answered_count += 1;
                if let Some(object) = &f.object {
                    records.push(object.clone());
                    persist_reply_attachments(&mut txn, compiled, system, reply_id, object, level, message)?;
                    // The agent that proposed it gets the record back on its list, so it reads the answer.
                    if f.by_agent {
                        let why = format!("An email came back answering the {} you proposed. It's on the record's timeline as a reply.", f.action);
                        txn.execute(
                            "INSERT INTO sepia.agent_work (agent, object, reason, why) SELECT $1, $2, 'changed', $3
                             WHERE EXISTS (SELECT 1 FROM sepia.agents WHERE id = $1)
                               AND NOT EXISTS (SELECT 1 FROM sepia.agent_work WHERE agent = $1 AND object = $2 AND state IN ('due', 'running'))",
                            &[&f.proposer, object, &why],
                        )?;
                    }
                }
            }
            None => held_count += 1,
        }
    }
    // A cursor cut short would point nowhere, so one too long to keep isn't kept, and the next read starts from a day.
    // A Microsoft 365 delta link can be a few thousand characters, and its cursor holds one for each of two folders.
    let cursor = read["cursor"].as_str().filter(|c| c.len() <= 16_000).map(str::to_string);
    txn.execute(
        "INSERT INTO sepia.mail_inbox (system, validity, last_uid, cursor, read_at, problem) VALUES ($1, $2, $3, $4, now(), NULL)
         ON CONFLICT (system) DO UPDATE SET validity = EXCLUDED.validity, last_uid = EXCLUDED.last_uid, cursor = EXCLUDED.cursor, read_at = now(), problem = NULL",
        &[&system, &validity, &read["last"].as_i64(), &cursor],
    )?;
    // A thread is linked to whoever wrote, its level follows what it's linked to, and its signals and search follow
    // its level, all in the same step as its messages.
    if let Some(ty) = thread
        && !touched.is_empty()
    {
        for (id, _) in &touched {
            link_thread(&mut txn, compiled, ty, id)?;
        }
        sepia_schema::apply_levels(&mut txn, &compiled.ontology, None)?;
        for message in read["messages"].as_array().into_iter().flatten().filter(|m| m["mailbox"].is_string()) {
            let key = message["message_id"].as_str().or(message["key"].as_str()).map(|id| id.chars().take(300).collect::<String>()).unwrap_or_default();
            let row = txn.query_opt("SELECT thread_id FROM sepia.email_messages WHERE system = $1 AND message_key = $2 AND thread_type = $3", &[&system, &key, &ty])?;
            if let Some(row) = row
                && held_ids.contains(&row.get::<_, String>(0))
            {
                persist_thread_attachments(&mut txn, compiled, system, ty, &row.get::<_, String>(0), level, &key, message)?;
            }
        }
        for (id, _) in &touched {
            sepia_actions::flags::refresh(&mut txn, compiled, checker, Some((ty, id))).map_err(|e| e.to_string())?;
        }
        sepia_search::index::refresh_since(&mut txn, compiled, checker, mark)?;
    }
    kept.answered = answered_count;
    kept.held = held_count;
    // What came in from outside is on the record, under this worker's name, as what goes out is.
    if answered_count + held_count + kept.filed > 0 {
        let mut args = json!({ "system": system, "operation": "inbox", "answered": answered_count, "held": held_count });
        if thread.is_some() {
            args["filed"] = json!(kept.filed);
            args["threads"] = json!(kept.threads);
        }
        let empty: Vec<String> = Vec::new();
        let entry = sepia_engine::audit::Entry { actor_id: "outbox", level: -1, compartments: &empty, model_version: &compiled.version, tool: "inbox", args: &args, outcome: "ok", records: &records, withheld: &empty, ..Default::default() };
        sepia_engine::audit::append(&mut txn, &entry)?;
    }
    txn.commit()?;
    Ok(kept)
}

/// A thread's subject: the message's, without the "Re:" and "Fwd:" a reply puts in front.
fn thread_subject(subject: &str) -> String {
    let mut s = subject.trim();
    loop {
        let lower = s.to_lowercase();
        let cut = ["re:", "aw:", "fw:", "fwd:", "wg:", "wtr:"].iter().find(|p| lower.starts_with(**p)).map(|p| p.len());
        match cut {
            Some(n) => s = s[n..].trim_start(),
            None => break,
        }
    }
    let s: String = s.chars().take(300).collect();
    if s.is_empty() { "(no subject)".to_string() } else { s }
}

/// One change to a thread, on its history as the mailbox's.
fn mail_history(txn: &mut postgres::Transaction<'_>, ty: &str, id: &str, property: &str, old: Option<Value>, new: Option<Value>) -> Result<(), postgres::Error> {
    if old == new {
        return Ok(());
    }
    txn.execute(
        "INSERT INTO sepia.history (object_type, object_id, property, old_value, new_value, source, at) VALUES ($1, $2, $3, $4, $5, 'mail', now())",
        &[&ty, &id, &property, &old, &new],
    )?;
    Ok(())
}

/// Files one message into its thread: the thread of a message it refers to, or of one the server put in the same
/// thread, or a new one. Gives the thread's id and whether it's new, or nothing if the message was filed before, or is
/// the firm's own and in no thread someone outside wrote in (`written_to`).
fn file(txn: &mut postgres::Transaction<'_>, system: &str, ty: &str, key: &str, message: &Value, written_to: &HashSet<&str>, known: &[String]) -> Result<Option<(String, bool)>, postgres::Error> {
    let text = |name: &str| message[name].as_str().map(str::to_string);
    let there = txn.query_opt("SELECT 1 FROM sepia.email_messages WHERE system = $1 AND message_key = $2", &[&system, &key])?;
    if there.is_some() {
        // One Sepia sent, now read back from Sent: the server's thread for it wasn't known until now, and what comes
        // next in that thread joins this one.
        if message["own"] == true
            && let Some(server_thread) = text("thread").filter(|t| !t.is_empty())
        {
            let server_thread: String = server_thread.chars().take(200).collect();
            txn.execute("UPDATE sepia.email_messages SET thread_key = $3 WHERE system = $1 AND message_key = $2 AND thread_key IS NULL", &[&system, &key, &server_thread])?;
        }
        return Ok(None);
    }
    let flag = |name: &str| message[name].as_bool().unwrap_or(false);
    let refers_to: Vec<String> = message["refers_to"].as_array().into_iter().flatten().filter_map(|k| k.as_str()).map(|k| k.chars().take(300).collect()).collect();
    let recipients: Vec<String> = message["to"].as_array().into_iter().flatten().filter_map(|k| k.as_str()).map(str::to_string).collect();
    let sender = text("from").map(|s| s.to_lowercase());
    let automatic = flag("automatic");
    let sent_at: Option<String> = text("sent_at").filter(|t| !t.is_empty());
    let server_thread: Option<String> = text("thread").filter(|t| !t.is_empty()).map(|t| t.chars().take(200).collect());
    let own = flag("own");
    let mut joins: Option<String> = txn
        .query_opt(
            &format!(
                "SELECT m.thread_id FROM sepia.email_messages m JOIN {} t ON t._id = m.thread_id
                 WHERE m.system = $1 AND m.thread_type = $2 AND m.message_key = ANY($3) ORDER BY m.id DESC LIMIT 1",
                table(ty)
            ),
            &[&system, &ty, &refers_to],
        )?
        .map(|r| r.get(0));
    // A server that keeps threads, as JMAP's do, may have put it in one by what it doesn't name, such as its subject.
    if joins.is_none()
        && let Some(server_thread) = &server_thread
    {
        joins = txn
            .query_opt(
                &format!(
                    "SELECT m.thread_id FROM sepia.email_messages m JOIN {} t ON t._id = m.thread_id
                     WHERE m.system = $1 AND m.thread_type = $2 AND m.thread_key = $3 ORDER BY m.id DESC LIMIT 1",
                    table(ty)
                ),
                &[&system, &ty, server_thread],
            )?
            .map(|r| r.get(0));
    }
    let t = table(ty);
    let (id, new) = match joins {
        Some(id) if own => {
            // The firm answered, outside Sepia: if it's the latest, it's their turn now.
            let row = txn.query_one(&format!("SELECT state, message_count, COALESCE($2::text::timestamptz, now()) >= COALESCE(last_message_at, '-infinity') FROM {t} WHERE _id = $1 FOR UPDATE"), &[&id, &sent_at])?;
            let (was_state, was_count, latest): (Option<String>, Option<i64>, bool) = (row.get(0), row.get(1), row.get(2));
            let state = if latest && was_state.as_deref() != Some("closed") { Some("waiting_on_them".to_string()) } else { was_state.clone() };
            let count = was_count.unwrap_or(0) + 1;
            txn.execute(
                &format!("UPDATE {t} SET state = $2, last_message_at = GREATEST(last_message_at, COALESCE($3::text::timestamptz, now())), message_count = $4 WHERE _id = $1"),
                &[&id, &state, &sent_at, &count],
            )?;
            mail_history(txn, ty, &id, "state", was_state.map(Value::from), state.map(Value::from))?;
            mail_history(txn, ty, &id, "message_count", was_count.map(Value::from), Some(json!(count)))?;
            (id, false)
        }
        None if own => {
            // The firm wrote first: a thread only if someone outside wrote back in it.
            if !server_thread.as_deref().is_some_and(|s| written_to.contains(s)) {
                return Ok(None);
            }
            let id = format!("mail-{}", &format!("{:x}", Sha256::digest(format!("{system}\n{key}").as_bytes()))[..20]);
            let subject = thread_subject(&text("subject").unwrap_or_default());
            let to = recipients.first().cloned();
            let last = "(SELECT COALESCE(max(id), 0) FROM sepia.syncs)";
            let added = txn.execute(
                &format!(
                    "INSERT INTO {t} (_id, _first_sync, _last_change, subject, correspondent, state, first_message_at, last_message_at, message_count)
                     VALUES ($1, {last}, {last}, $2, $3, 'waiting_on_them', COALESCE($4::text::timestamptz, now()), COALESCE($4::text::timestamptz, now()), 1) ON CONFLICT (_id) DO NOTHING"
                ),
                &[&id, &subject, &to, &sent_at],
            )?;
            if added == 0 {
                return Ok(None);
            }
            mail_history(txn, ty, &id, "subject", None, Some(json!(subject)))?;
            mail_history(txn, ty, &id, "correspondent", None, to.map(Value::from))?;
            mail_history(txn, ty, &id, "state", None, Some(json!("waiting_on_them")))?;
            mail_history(txn, ty, &id, "message_count", None, Some(json!(1)))?;
            (id, true)
        }
        Some(id) => {
            let row = txn.query_one(&format!("SELECT correspondent, state, message_count, last_message_id FROM {t} WHERE _id = $1 FOR UPDATE"), &[&id])?;
            let (was_from, was_state, was_count, was_id): (Option<String>, Option<String>, Option<i64>, Option<String>) = (row.get(0), row.get(1), row.get(2), row.get(3));
            // An automatic answer, such as someone being away, doesn't make it the firm's turn.
            let state = if automatic { was_state.clone() } else { Some("waiting_on_us".to_string()) };
            let correspondent = if automatic { was_from.clone() } else { sender.clone().or(was_from.clone()) };
            let count = was_count.unwrap_or(0) + 1;
            let last_id = if automatic { was_id.clone() } else { Some(key.to_string()).or(was_id.clone()) };
            txn.execute(
                &format!(
                    "UPDATE {t} SET correspondent = $2, state = $3, last_message_at = GREATEST(last_message_at, COALESCE($4::text::timestamptz, now())),
                     message_count = $5, last_message_id = $6 WHERE _id = $1"
                ),
                &[&id, &correspondent, &state, &sent_at, &count, &last_id],
            )?;
            mail_history(txn, ty, &id, "correspondent", was_from.map(Value::from), correspondent.map(Value::from))?;
            mail_history(txn, ty, &id, "state", was_state.map(Value::from), state.map(Value::from))?;
            mail_history(txn, ty, &id, "message_count", was_count.map(Value::from), Some(json!(count)))?;
            mail_history(txn, ty, &id, "last_message_id", was_id.map(Value::from), last_id.map(Value::from))?;
            (id, false)
        }
        None => {
            let id = format!("mail-{}", &format!("{:x}", Sha256::digest(format!("{system}\n{key}").as_bytes()))[..20]);
            let subject = thread_subject(&text("subject").unwrap_or_default());
            // Mail sent by a machine, such as a newsletter, needs nothing from anyone.
            let state = if automatic { "closed" } else { "waiting_on_us" };
            let last = "(SELECT COALESCE(max(id), 0) FROM sepia.syncs)";
            let added = txn.execute(
                &format!(
                    "INSERT INTO {t} (_id, _first_sync, _last_change, subject, correspondent, state, first_message_at, last_message_at, message_count, last_message_id)
                     VALUES ($1, {last}, {last}, $2, $3, $4, COALESCE($5::text::timestamptz, now()), COALESCE($5::text::timestamptz, now()), 1, $6) ON CONFLICT (_id) DO NOTHING"
                ),
                &[&id, &subject, &sender, &state, &sent_at, &key],
            )?;
            if added == 0 {
                return Ok(None);
            }
            mail_history(txn, ty, &id, "subject", None, Some(json!(subject)))?;
            mail_history(txn, ty, &id, "correspondent", None, sender.clone().map(Value::from))?;
            mail_history(txn, ty, &id, "state", None, Some(json!(state)))?;
            mail_history(txn, ty, &id, "message_count", None, Some(json!(1)))?;
            mail_history(txn, ty, &id, "last_message_id", None, Some(json!(key)))?;
            (id, true)
        }
    };
    let direction = if own { "out" } else { "in" };
    txn.execute(
        "INSERT INTO sepia.email_messages (system, thread_type, thread_id, message_key, refers_to, direction, sender, recipients, subject, body, quoted, truncated, automatic, attachments, sent_at, thread_key)
         VALUES ($1, $2, $3, $4, $5, $15, $6, $7, $8, $9, $10, $11, $12, $13, $14::text::timestamptz, $16) ON CONFLICT (system, message_key) DO NOTHING",
        &[
            &system,
            &ty,
            &id,
            &key,
            &refers_to,
            &sender,
            &recipients,
            &text("subject"),
            &text("text").unwrap_or_default(),
            &flag("quoted"),
            &flag("truncated"),
            &automatic,
            &(message["attachments"].as_i64().unwrap_or(0) as i32),
            &sent_at,
            &direction,
            &server_thread,
        ],
    )?;
    // What the message is beyond its text, and what Sepia found in it.
    let cc: Vec<String> = message["cc"].as_array().into_iter().flatten().filter_map(|k| k.as_str()).take(50).map(str::to_lowercase).collect();
    let html: Option<String> = text("html").filter(|h| !h.trim().is_empty()).map(|h| h.chars().take(300_000).collect());
    let files: Vec<Value> = message["files"]
        .as_array()
        .into_iter()
        .flatten()
        .take(20)
        .map(|f| json!({ "name": f["name"].as_str().unwrap_or("attachment").chars().take(200).collect::<String>(), "type": f["type"].as_str().unwrap_or(""), "size": f["size"].as_i64().unwrap_or(0) }))
        .collect();
    let warnings: Vec<String> = if own {
        Vec::new()
    } else {
        sepia_engine::mailsafe::warnings(&text("subject").unwrap_or_default(), &text("text").unwrap_or_default(), html.as_deref(), sender.as_deref(), known).into_iter().map(str::to_string).collect()
    };
    txn.execute(
        "UPDATE sepia.email_messages SET cc = $3, html = $4, files = $5, warnings = $6 WHERE system = $1 AND message_key = $2",
        &[&system, &key, &cc, &html, &json!(files), &warnings],
    )?;
    if !warnings.is_empty() {
        let has: bool = txn.query_one("SELECT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = 'objects' AND table_name = $1 AND column_name = 'warned')", &[&ty])?.get(0);
        if has {
            let was: Option<bool> = txn.query_one(&format!("SELECT warned FROM {t} WHERE _id = $1"), &[&id])?.get(0);
            if was != Some(true) {
                txn.execute(&format!("UPDATE {t} SET warned = true WHERE _id = $1"), &[&id])?;
                mail_history(txn, ty, &id, "warned", was.map(Value::from), Some(json!(true)))?;
            }
        }
    }
    Ok(Some((id, new)))
}

/// The model's meeting type: the one that is the language's `Schedulable` and keeps the calendar's own id.
fn meeting_type(compiled: &Compiled) -> Option<String> {
    compiled
        .ontology
        .object_types
        .iter()
        .find(|(name, t)| t.properties.contains_key("event_uid") && sepia_schema::apps::interface_problems(&compiled.ontology, name, "Schedulable").is_empty())
        .map(|(name, _)| name.clone())
}

/// The type a meeting or a thread links to by a person's address and name, such as CRM's contacts.
fn person_type(compiled: &Compiled, from: &str) -> Option<(String, String)> {
    let ont = &compiled.ontology;
    let t = ont.object_types.get(from)?;
    let ones: Vec<(&String, &String)> = t.links.iter().filter(|(_, l)| l.cardinality == "one").map(|(n, l)| (n, &l.to)).collect();
    let people: Vec<(String, String)> = ones
        .iter()
        .filter(|(_, to)| {
            ont.object_types.get(*to).is_some_and(|target| ["email", "name"].iter().all(|p| target.properties.get(*p).is_some_and(|x| x.ty == "string")))
        })
        .map(|(n, to)| ((*n).clone(), (*to).clone()))
        .collect();
    // A person works somewhere: of the types with a name and an address, the one that links to another type this one
    // links to is the person's, such as a contact at a client, rather than the client itself.
    let works_somewhere = |to: &str| ont.object_types.get(to).is_some_and(|p| p.links.values().any(|l| l.cardinality == "one" && l.to != to && ones.iter().any(|(_, other)| **other == l.to)));
    people.iter().find(|(_, to)| works_somewhere(to)).or(people.first()).cloned()
}

/// Links a record to the one record of each linked type that has one of these addresses, and then to what that
/// record links to, as a thread is linked to whoever wrote.
fn link_by_addresses(txn: &mut postgres::Transaction<'_>, compiled: &Compiled, ty: &str, id: &str, addresses: &[String]) -> Result<(), postgres::Error> {
    let ont = &compiled.ontology;
    let Some(t) = ont.object_types.get(ty) else { return Ok(()) };
    let ones: Vec<(&String, &sepia_ontology::model::Link)> = t.links.iter().filter(|(_, l)| l.cardinality == "one").collect();
    let linked = |txn: &mut postgres::Transaction<'_>, link: &str| -> Result<Option<String>, postgres::Error> {
        Ok(txn.query_opt("SELECT to_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND from_id = $3 LIMIT 1", &[&ty, &link, &id])?.map(|r| r.get(0)))
    };
    for (name, link) in &ones {
        let has_email = ont.object_types.get(&link.to).and_then(|t| t.properties.get("email")).is_some_and(|p| p.ty == "string");
        if !has_email || linked(txn, name)?.is_some() {
            continue;
        }
        for address in addresses {
            let found = txn.query(&format!("SELECT _id FROM {} WHERE lower(trim(email)) = $1 LIMIT 2", table(&link.to)), &[address])?;
            if found.len() == 1 {
                txn.execute("INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING", &[&ty, name, &id, &link.to, &found[0].get::<_, String>(0)])?;
                break;
            }
        }
    }
    for (name, link) in &ones {
        if linked(txn, name)?.is_some() {
            continue;
        }
        for (from_name, from_link) in &ones {
            let Some(record) = linked(txn, from_name)? else { continue };
            let Some(via) = ont.object_types.get(&from_link.to).and_then(|a| a.links.iter().find(|(_, l)| l.to == link.to && l.cardinality == "one").map(|(n, _)| n.clone())) else { continue };
            let far: Option<String> = txn.query_opt("SELECT to_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND from_id = $3 LIMIT 1", &[&from_link.to, &via, &record])?.map(|r| r.get(0));
            if let Some(far) = far {
                txn.execute("INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING", &[&ty, name, &id, &link.to, &far])?;
                break;
            }
        }
    }
    Ok(())
}

/// A meeting's record id, from the mail system, the mailbox whose calendar it's on and the calendar's own id for it.
fn meeting_id(system: &str, account: &str, uid: &str) -> String {
    format!("meet-{}", &format!("{:x}", Sha256::digest(format!("{system}\n{account}\n{uid}").as_bytes()))[..20])
}

/// Files a mail server's meetings and cards that came with a read of its mail, and says how many of each. `managed`
/// is whether the server is the one Sepia runs, whose mailboxes give each its level.
pub(crate) fn file_calendars(client: &mut Client, compiled: &Compiled, system: &str, managed: bool, read: &Value) -> Result<(i64, i64), Box<dyn std::error::Error>> {
    let (mut meetings, mut cards, mut gone) = (0i64, 0i64, 0i64);
    let mut txn = client.transaction()?;
    let last = "(SELECT COALESCE(max(id), 0) FROM sepia.syncs)";
    // The firm's own addresses, which say nothing about who a meeting is with.
    let own: Vec<String> = if managed { txn.query("SELECT address FROM sepia.managed_mailboxes", &[])?.iter().map(|r| r.get(0)).collect() } else { Vec::new() };
    if let Some(ty) = meeting_type(compiled) {
        let t = &compiled.ontology.object_types[&ty];
        let title = t.title.clone();
        // Cards first, so a meeting with someone they name links to them: a person nobody has a record of yet, in the
        // type meetings link to by address and name.
        if let Some((_, people)) = person_type(compiled, &ty) {
            let pt = &compiled.ontology.object_types[&people];
            for card in read["cards"].as_array().into_iter().flatten().take(1000) {
                let Some(uid) = card["uid"].as_str() else { continue };
                let Some(email) = card["emails"].as_array().and_then(|e| e.iter().filter_map(Value::as_str).next()).map(str::to_lowercase) else { continue };
                let name = card["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(&email).chars().take(200).collect::<String>();
                let account = card["account"].as_str().unwrap_or_default().to_lowercase();
                if own.contains(&email) || !txn.query(&format!("SELECT 1 FROM {} WHERE lower(trim(email)) = $1 LIMIT 1", table(&people)), &[&email])?.is_empty() {
                    continue;
                }
                // A personal address book, or one only some roles read, stays its readers' own: a contact held from
                // everyone else would be in nobody's list, and would hold every thread and meeting linked to it.
                if managed && held_mailbox(&mut txn, &account)? {
                    continue;
                }
                let id = format!("card-{}", &format!("{:x}", Sha256::digest(format!("{system}\n{account}\n{uid}").as_bytes()))[..20]);
                let phone = card["phone"].as_str().filter(|_| pt.properties.contains_key("phone"));
                let columns = if phone.is_some() { "name, email, phone" } else { "name, email" };
                let values = if phone.is_some() { "$2, $3, $4" } else { "$2, $3" };
                let added = if let Some(phone) = phone {
                    txn.execute(&format!("INSERT INTO {} (_id, _first_sync, _last_change, {columns}) VALUES ($1, {last}, {last}, {values}) ON CONFLICT (_id) DO NOTHING", table(&people)), &[&id, &name, &email, &phone])?
                } else {
                    txn.execute(&format!("INSERT INTO {} (_id, _first_sync, _last_change, {columns}) VALUES ($1, {last}, {last}, {values}) ON CONFLICT (_id) DO NOTHING", table(&people)), &[&id, &name, &email])?
                };
                if added == 0 {
                    continue;
                }
                // Its company names the record it works at, where exactly one has that name.
                if let Some(company) = card["company"].as_str().map(str::trim).filter(|c| !c.is_empty())
                    && let Some((works_at, to)) = pt.links.iter().find(|(_, l)| l.cardinality == "one").map(|(n, l)| (n.clone(), l.to.clone()))
                    && let Some(named) = compiled.ontology.object_types.get(&to).map(|t| t.title.clone())
                {
                    let found = txn.query(&format!("SELECT _id FROM {} WHERE lower(trim({})) = lower($1) LIMIT 2", table(&to), ident(&named)), &[&company])?;
                    if found.len() == 1 {
                        txn.execute("INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING", &[&people, &works_at, &id, &to, &found[0].get::<_, String>(0)])?;
                    }
                }
                if managed && !account.is_empty() {
                    mailbox_floor(&mut txn, &people, &id, &account)?;
                }
                cards += 1;
            }
            if cards > 0 {
                sepia_schema::events::notify(&mut txn, "records", Some(&people))?;
            }
        }
        let says_off = t.properties.get("called_off").is_some_and(|p| p.ty == "boolean");
        let mut given: HashSet<String> = HashSet::new();
        for event in read["events"].as_array().into_iter().flatten().take(MOST_MEETINGS) {
            let (Some(uid), Some(starts)) = (event["uid"].as_str(), event["starts_at"].as_str()) else { continue };
            let account = event["account"].as_str().unwrap_or_default().to_lowercase();
            let id = meeting_id(system, &account, uid);
            let attendees: Vec<&Value> = event["attendees"].as_array().into_iter().flatten().take(100).collect();
            let listed = attendees
                .iter()
                .map(|a| {
                    let name = a["name"].as_str().filter(|n| !n.is_empty()).or(a["email"].as_str()).unwrap_or_default();
                    format!("{name} ({})", a["status"].as_str().unwrap_or("needs-action"))
                })
                .collect::<Vec<_>>()
                .join("\n");
            let addresses: Vec<String> = attendees.iter().filter_map(|a| a["email"].as_str()).map(str::to_lowercase).filter(|a| !own.contains(a) && *a != account).collect();
            let mut values: Vec<(String, Value)> = vec![(title.clone(), json!(event["title"].as_str().unwrap_or("(no title)").chars().take(300).collect::<String>()))];
            for (property, value) in [
                ("starts_at", json!(starts)),
                ("ends_at", event["ends_at"].clone()),
                ("location", event["location"].clone()),
                ("calendar", json!(account)),
                ("organizer", event["organizer"].clone()),
                ("attendees", json!(listed)),
                ("event_uid", json!(uid)),
                ("called_off", json!(false)),
            ] {
                if t.properties.contains_key(property) && property != title {
                    values.push((property.to_string(), value));
                }
            }
            // Each value as text, cast to its column's type in the statement.
            let columns: Vec<String> = values.iter().map(|(n, _)| ident(n)).collect();
            let casts: Vec<String> = values
                .iter()
                .enumerate()
                .map(|(i, (n, _))| {
                    let kind = t.properties.get(n).map(|p| p.ty.as_str()).unwrap_or("string");
                    let cast = match kind {
                        "timestamp" => "timestamptz",
                        "boolean" => "boolean",
                        _ => "text",
                    };
                    format!("${}::text::{cast}", i + 2)
                })
                .collect();
            let texts: Vec<Option<String>> = values.iter().map(|(_, v)| if v.is_null() { None } else { Some(v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())) }).collect();
            let mut params: Vec<&(dyn postgres::types::ToSql + Sync)> = vec![&id];
            for text in &texts {
                params.push(text);
            }
            let set: Vec<String> = columns.iter().map(|c| format!("{c} = EXCLUDED.{c}")).collect();
            txn.execute(
                &format!(
                    "INSERT INTO {} (_id, _first_sync, _last_change, {}) VALUES ($1, {last}, {last}, {}) ON CONFLICT (_id) DO UPDATE SET {}",
                    table(&ty),
                    columns.join(", "),
                    casts.join(", "),
                    set.join(", ")
                ),
                &params,
            )?;
            if txn.execute(&format!("UPDATE {} SET _source_missing = false WHERE _id = $1 AND _source_missing", table(&ty)), &[&id])? > 0 {
                mail_history(&mut txn, &ty, &id, "source_missing", Some(json!(true)), Some(json!(false)))?;
                if says_off {
                    mail_history(&mut txn, &ty, &id, "called_off", Some(json!(true)), Some(json!(false)))?;
                }
            }
            given.insert(id.clone());
            link_by_addresses(&mut txn, compiled, &ty, &id, &addresses)?;
            if managed && !account.is_empty() {
                mailbox_floor(&mut txn, &ty, &id, &account)?;
            }
            meetings += 1;
        }
        // Where a calendar was read whole between two times, a meeting kept from it that starts between them and wasn't
        // given has been deleted, called off or made private since.
        let whole = read["events"].as_array().is_some_and(|e| e.len() <= MOST_MEETINGS) && ["starts_at", "event_uid"].iter().all(|p| t.properties.contains_key(*p));
        for calendar in read["calendars"].as_array().into_iter().flatten().filter(|_| whole) {
            let (Some(account), Some(from), Some(to)) = (calendar["account"].as_str().map(str::to_lowercase), calendar["from"].as_str(), calendar["to"].as_str()) else { continue };
            let there = txn.query(
                &format!("SELECT _id, event_uid FROM {} WHERE NOT _source_missing AND event_uid IS NOT NULL AND starts_at >= $1::text::timestamptz AND starts_at < $2::text::timestamptz", table(&ty)),
                &[&from, &to],
            )?;
            for row in there {
                let (id, uid): (String, String) = (row.get(0), row.get(1));
                // Its id says which system's calendar and whose it's from.
                if given.contains(&id) || id != meeting_id(system, &account, &uid) {
                    continue;
                }
                let off = if says_off { ", called_off = true" } else { "" };
                txn.execute(&format!("UPDATE {} SET _source_missing = true{off}, _last_change = {last} WHERE _id = $1", table(&ty)), &[&id])?;
                mail_history(&mut txn, &ty, &id, "source_missing", Some(json!(false)), Some(json!(true)))?;
                if says_off {
                    mail_history(&mut txn, &ty, &id, "called_off", Some(json!(false)), Some(json!(true)))?;
                }
                gone += 1;
            }
        }
        if meetings + gone > 0 {
            sepia_schema::events::notify(&mut txn, "records", Some(&ty))?;
        }
    }
    // Each takes the level its links and its mailbox give it in the same step, so a person's own is never listed.
    if meetings + cards + gone > 0 {
        sepia_schema::apply_levels(&mut txn, &compiled.ontology, None)?;
    }
    txn.commit()?;
    Ok((meetings, cards))
}

/// The domain of an address, or of a website, in lower case.
fn domain_of(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    let host = match text.rsplit_once('@') {
        Some((_, domain)) => domain.to_string(),
        None => {
            let rest = text.split("://").last().unwrap_or_default();
            rest.split(['/', ':', '?', '#']).next().unwrap_or_default().trim_start_matches("www.").to_string()
        }
    };
    (host.contains('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')).then_some(host)
}

/// Links a thread to whoever wrote, through each of its type's links that has none yet: by the sender's address where
/// exactly one record has it, then what that record links to, and otherwise a possible match by the sender's domain,
/// for a person to confirm.
fn link_thread(txn: &mut postgres::Transaction<'_>, compiled: &Compiled, ty: &str, id: &str) -> Result<(), postgres::Error> {
    let ont = &compiled.ontology;
    let Some(t) = ont.object_types.get(ty) else { return Ok(()) };
    let sender: Option<String> = txn.query_one(&format!("SELECT lower(correspondent) FROM {} WHERE _id = $1", table(ty)), &[&id])?.get(0);
    let Some(sender) = sender else { return Ok(()) };
    let linked = |txn: &mut postgres::Transaction<'_>, link: &str| -> Result<Option<String>, postgres::Error> {
        Ok(txn.query_opt("SELECT to_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND from_id = $3 LIMIT 1", &[&ty, &link, &id])?.map(|r| r.get(0)))
    };
    let add = |txn: &mut postgres::Transaction<'_>, link: &str, to: &str, far: &str| -> Result<(), postgres::Error> {
        let added = txn.execute("INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING", &[&ty, &link, &id, &to, &far])?;
        if added > 0 {
            mail_history(txn, ty, id, &format!("link:{link}"), None, Some(json!(far)))?;
        }
        Ok(())
    };
    let ones: Vec<(&String, &sepia_ontology::model::Link)> = t.links.iter().filter(|(_, l)| l.cardinality == "one").collect();
    // By the address: one record with it, no more.
    for (name, link) in &ones {
        let has_email = ont.object_types.get(&link.to).and_then(|t| t.properties.get("email")).is_some_and(|p| p.ty == "string");
        if !has_email || linked(txn, name)?.is_some() {
            continue;
        }
        let found = txn.query(&format!("SELECT _id FROM {} WHERE lower(trim(email)) = $1 LIMIT 2", table(&link.to)), &[&sender])?;
        if found.len() == 1 {
            add(txn, name, &link.to, &found[0].get::<_, String>(0))?;
        }
    }
    // What a linked record links to fills the thread's other links, such as a contact's client.
    for (name, link) in &ones {
        if linked(txn, name)?.is_some() {
            continue;
        }
        for (from_name, from_link) in &ones {
            let Some(record) = linked(txn, from_name)? else { continue };
            let Some(via) = ont.object_types.get(&from_link.to).and_then(|a| a.links.iter().find(|(_, l)| l.to == link.to && l.cardinality == "one").map(|(n, _)| n.clone())) else { continue };
            let far: Option<String> = txn.query_opt("SELECT to_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND from_id = $3 LIMIT 1", &[&from_link.to, &via, &record])?.map(|r| r.get(0));
            if let Some(far) = far {
                add(txn, name, &link.to, &far)?;
                break;
            }
        }
    }
    // By the domain: only ever a possible match, for a person.
    let Some(domain) = domain_of(&sender).filter(|d| !FREE_MAIL.contains(&d.as_str())) else { return Ok(()) };
    for (name, link) in &ones {
        if linked(txn, name)?.is_some() {
            continue;
        }
        let Some(target) = ont.object_types.get(&link.to) else { continue };
        let mut candidates: Vec<(String, &str)> = Vec::new();
        for property in ["email", "website"] {
            if !target.properties.get(property).is_some_and(|p| p.ty == "string") {
                continue;
            }
            let rows = txn.query(&format!("SELECT _id, {p} FROM {} WHERE {p} IS NOT NULL AND {p} ILIKE '%' || $1 || '%' LIMIT 50", table(&link.to), p = ident(property)), &[&domain])?;
            for row in rows {
                let value: String = row.get(1);
                let record: String = row.get(0);
                if domain_of(&value).as_deref() == Some(domain.as_str()) && !candidates.iter().any(|(c, _)| *c == record) {
                    candidates.push((record, property));
                }
            }
        }
        if candidates.is_empty() || candidates.len() > MOST_WITH_A_DOMAIN {
            continue;
        }
        for (record, property) in candidates {
            let reasons = json!([{ "kind": "domain", "side": "both", "from": "correspondent", "to": property, "how": "same_domain", "weight": SAME_DOMAIN }]);
            txn.execute(
                "INSERT INTO sepia.matches (from_type, link, from_id, to_type, to_id, score, reasons) VALUES ($1, $2, $3, $4, $5, $6, $7)
                 ON CONFLICT (from_type, link, from_id, to_id) DO NOTHING",
                &[&ty, name, &id, &link.to, &record, &(SAME_DOMAIN as f32), &reasons],
            )?;
        }
    }
    Ok(())
}

/// Files what the firm sent through the outbox into its thread, once the mail server has taken it: the message as it
/// went, and the thread's count and time. Its state is the action's own to set. Nothing happens for any other call.
pub fn file_sent(txn: &mut postgres::Transaction<'_>, compiled: &Compiled, run: &sepia_actions::Run, system: &str, params: &Value, result: &Value) -> Result<(), postgres::Error> {
    let Some(ty) = thread_type_for(compiled, system).filter(|ty| *ty == run.ty) else { return Ok(()) };
    let Some(id) = run.object_id.as_deref() else { return Ok(()) };
    let key: String = result["message_id"].as_str().map(|m| m.trim().trim_matches(['<', '>']).chars().take(300).collect()).filter(|m: &String| !m.is_empty()).unwrap_or_else(|| format!("sepia-run-{}", run.id));
    let refers_to: Vec<String> = params["in_reply_to"].as_str().map(|r| r.trim().trim_matches(['<', '>']).to_string()).into_iter().collect();
    let recipients: Vec<String> = params["to"].as_str().map(|r| r.to_lowercase()).into_iter().collect();
    // A server that keeps threads says which one it went into.
    let server_thread: Option<String> = result["thread"].as_str().filter(|t| !t.is_empty()).map(|t| t.chars().take(200).collect());
    let added = txn.execute(
        "INSERT INTO sepia.email_messages (system, thread_type, thread_id, message_key, refers_to, direction, recipients, subject, body, run_id, sent_at, thread_key)
         VALUES ($1, $2, $3, $4, $5, 'out', $6, $7, $8, $9, now(), $10) ON CONFLICT (system, message_key) DO NOTHING",
        &[&system, &ty, &id, &key, &refers_to, &recipients, &params["subject"].as_str(), &params["text"].as_str().unwrap_or_default(), &run.id, &server_thread],
    )?;
    if added == 0 {
        return Ok(());
    }
    let t = table(&ty);
    let was: Option<i64> = txn.query_opt(&format!("SELECT message_count FROM {t} WHERE _id = $1 FOR UPDATE"), &[&id])?.and_then(|r| r.get(0));
    txn.execute(&format!("UPDATE {t} SET message_count = COALESCE(message_count, 0) + 1, last_message_at = now() WHERE _id = $1"), &[&id])?;
    mail_history(txn, &ty, id, "message_count", was.map(Value::from), Some(json!(was.unwrap_or(0) + 1)))?;
    Ok(())
}
