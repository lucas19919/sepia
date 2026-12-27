//! Email from Sepia to people: a daily digest of what waits on each person's choice, from the
//! one queue. Mail an action sends, such as a payment reminder to a customer, isn't here: that's the action's call,
//! through its approvals and the outbox, like any other write to another system.
//!
//! - **Setup.** Settings name the mail system, which is a profile in the model's `connectors` folder with a `send`
//!   operation, the hour after which a day's digest goes, and Sepia's own address for links. The mail server's login is
//!   only ever in `SEPIA_SOURCE_<SYSTEM>_DSN`, where the outbox worker runs, and never in settings.
//! - **Who gets one.** A person gives their address and turns the digest on in Settings, or a manager does it for them.
//!   Any address will do, their own private one included: where their mail goes is their choice, because what goes is
//!   only what the firm cleared the mail system for, and each change of address is on the audit log.
//! - **What's in it.** The person's decisions queue, read as them through the guard, at their clearance capped at the
//!   mail system's level and the compartments mail's setup names (none unless a manager names them), because what's in
//!   it leaves Sepia. A choice about a record they can't read at that clearance isn't in it, and isn't counted. With
//!   nothing waiting, nothing is sent.
//! - **Sending.** Each message is a row of `sepia.mail_messages` with a unique key, so a day's digest is queued once.
//!   The outbox worker sends it through the mail system's `send` operation, after checking that its reader is still
//!   cleared for what it was rendered at and that the address is still theirs. One that may have gone out is never
//!   sent again.
//! - **A board's weekly digest** goes to each person a board's `digest` names, once a week, in the
//!   first round past the hour. It's the board read as that person through `export`, at their clearance capped at the
//!   mail system's level, never as whoever set it up, so two people get the same board with each their own numbers. A
//!   widget withheld from them is named as withheld, and nothing of it is read. It goes through the same table and the
//!   same outbox, with kind `board`, and only to someone with an address in Settings.
//! - **Replies.** The outbox worker reads replies back in, when the login names an IMAP port, and puts each on the
//!   decision whose message it names (see `worker/src/inbox.rs`). One that names nothing Sepia sent is held here, for
//!   someone who may manage, at the mail system's level: they drop it, or say which decision it answers.

use crate::actors::{self, Actor};
use crate::engine::{Call, Engine, untrusted};
use crate::manager::may_manage;
use crate::channels::posts::{plain, url};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The kinds of choice, as a digest heads them.
const HEADINGS: [(&str, &str); 10] = [
    ("approve", "To approve"),
    ("handle", "To handle"),
    ("settle", "Outcomes to settle"),
    ("differs", "Documents that say something else"),
    ("new_values", "New values from documents"),
    ("duplicate", "Possible duplicates"),
    ("match", "Possible matches"),
    ("data", "Problems with the data, each with a fix"),
    ("model_change", "Changes to the model to review"),
    ("grant", "Access to grant"),
];

/// How many choices of each kind one digest lists. The rest are counted, and Decisions has them all.
const MOST_LISTED: usize = 10;

/// How many held replies the settings list, newest first.
const HELD_SHOWN: i64 = 50;

/// How mail is set up.
#[derive(Debug, Clone)]
pub struct Config {
    /// The system that sends it: a profile in the model's `connectors` folder.
    pub system: String,
    /// Sepia's own address, for links.
    pub app_url: String,
    /// The hour, in UTC, after which a day's digest goes out.
    pub digest_hour: i64,
    /// The compartments mail may carry. None unless a manager names them, as for a model's endpoint.
    pub compartments: BTreeSet<String>,
}

/// Mail as set up in settings, if it is.
pub fn config(client: &mut postgres::Client) -> Option<Config> {
    let row = client.query_opt("SELECT value FROM sepia.settings WHERE key = 'mail'", &[]).ok().flatten()?;
    let v: Value = row.get(0);
    Some(Config {
        system: v["system"].as_str()?.to_string(),
        app_url: v["app_url"].as_str()?.trim_end_matches('/').to_string(),
        digest_hour: v["digest_hour"].as_i64().unwrap_or(7),
        compartments: v["compartments"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
    })
}

/// The highest level the mail system may receive, from its profile. `None` if the model has no such system.
pub fn ceiling(engine: &Engine<'_>, system: &str) -> Option<usize> {
    let profile = engine.compiled.profiles.get(system)?;
    engine.compiled.ontology.levels.iter().position(|l| *l == profile.level)
}

/// The person as a digest reads for them: their own clearance, capped at what the mail system may receive. That's the
/// system profile's level, and the compartments mail's setup names, because a profile has a level and no compartments.
/// As with a model's endpoint, a compartment's values go out by mail only once a manager names it for mail.
pub fn capped(person: &Actor, ceiling: usize, compartments: &BTreeSet<String>) -> Actor {
    let mut reader = person.clone();
    reader.clearance.level = reader.clearance.level.min(ceiling);
    reader.clearance.compartments.retain(|c| compartments.contains(c));
    reader
}

/// Whether this is one email address, which is all a digest goes to.
pub fn is_address(text: &str) -> bool {
    let bad = |c: char| c.is_whitespace() || c.is_control() || "<>,;:\"()[]\\".contains(c);
    let Some((local, domain)) = text.split_once('@') else { return false };
    text.len() <= 254 && !local.is_empty() && !text.chars().any(bad) && !domain.contains('@') && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

fn refused(code: &str, message: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into() })
}

/// Puts a look or a change on the record, as settings do.
fn audit(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value, outcome: &str) -> bool {
    engine.log_helper(actor, &format!("mail.{what}"), args, outcome)
}

/// What mail's settings show: for anyone, whether it's set up and their own address and digest; for someone who may
/// manage, how it's set up, everyone's addresses, and how sending is going.
pub fn read(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Mail settings are a person's.");
    }
    let manager = may_manage(engine, actor);
    if !audit(engine, actor, "read", &json!({}), "ok") {
        return refused("failed", "This couldn't be put on the record, so it isn't shown.");
    }
    let cfg = config(&mut engine.client);
    let mine = engine.client.query_opt("SELECT address, digest FROM sepia.mail_people WHERE person = $1", &[&actor.id]).ok().flatten();
    let mut out = json!({
        "configured": cfg.is_some(),
        "digest_hour": cfg.as_ref().map(|c| c.digest_hour),
        "me": mine.map(|r| json!({ "address": r.get::<_, String>(0), "digest": r.get::<_, bool>(1) })),
        "may_manage": manager,
    });
    if manager {
        let system = cfg.as_ref().map(|c| c.system.clone());
        let ceiling = system.as_deref().and_then(|s| ceiling(engine, s)).map(|l| engine.compiled.ontology.levels[l].clone());
        out["setup"] = json!(cfg.as_ref().map(|c| json!({
            "system": c.system, "app_url": c.app_url, "digest_hour": c.digest_hour, "compartments": c.compartments,
            "login_env": crate::mail::login_env(&c.system), "highest_level": ceiling,
        })));
        // The compartments a manager may name for mail.
        out["compartments"] = json!(engine.compiled.ontology.compartments);
        let people = engine.client.query("SELECT person, address, digest, set_by, set_at::text FROM sepia.mail_people ORDER BY person", &[]).unwrap_or_default();
        out["people"] = json!(people
            .iter()
            .map(|r| json!({ "person": r.get::<_, String>(0), "address": r.get::<_, String>(1), "digest": r.get::<_, bool>(2), "set_by": r.get::<_, String>(3), "set_at": r.get::<_, String>(4) }))
            .collect::<Vec<_>>());
        let counts = engine.client.query("SELECT state, count(*) FROM sepia.mail_messages GROUP BY state", &[]).unwrap_or_default();
        out["messages"] = Value::Object(counts.iter().map(|r| (r.get::<_, String>(0), json!(r.get::<_, i64>(1)))).collect());
        let (inbox, held) = replies_held(engine, actor);
        out["inbox"] = inbox;
        out["held"] = held;
    }
    out
}

/// How reading replies is going, for each mail system, and the replies that named nothing Sepia sent, newest first.
/// A held reply is at its mail system's level, so a manager cleared for less sees only that it's there.
fn replies_held(engine: &mut Engine<'_>, actor: &Actor) -> (Value, Value) {
    let inbox = engine.client.query("SELECT system, read_at::text, problem FROM sepia.mail_inbox ORDER BY system", &[]).unwrap_or_default();
    let inbox: Vec<Value> = inbox.iter().map(|r| json!({ "system": r.get::<_, String>(0), "read_at": r.get::<_, Option<String>>(1), "problem": r.get::<_, Option<String>>(2) })).collect();
    let rows = engine
        .client
        .query(
            "SELECT id, system, sender, subject, body, automatic, received_at::text, level FROM sepia.mail_replies WHERE state = 'held' ORDER BY id DESC LIMIT $1",
            &[&HELD_SHOWN],
        )
        .unwrap_or_default();
    let level = actor.clearance.level as i32;
    let held: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut reply = json!({ "reply": r.get::<_, i64>(0), "system": r.get::<_, String>(1), "received_at": r.get::<_, String>(6) });
            if r.get::<_, i32>(7) <= level {
                reply["from"] = json!(r.get::<_, Option<String>>(2));
                reply["subject"] = untrusted(json!(r.get::<_, Option<String>>(3)));
                reply["text"] = untrusted(json!(r.get::<_, String>(4)));
                reply["automatic"] = json!(r.get::<_, bool>(5));
            } else {
                reply["withheld"] = json!(true);
            }
            reply
        })
        .collect();
    (json!(inbox), json!(held))
}

/// Drops a held reply, or puts it on the decision it answers, which has to be one the person may see that sent mail
/// through the same system.
fn handle_reply(engine: &mut Engine<'_>, actor: &Actor, body: &Value, answers: bool) -> Result<Value, String> {
    let Some(reply) = body["reply"].as_i64() else { return Err("Name the `reply`, by its number.".to_string()) };
    let level = actor.clearance.level as i32;
    let held = engine
        .client
        .query_opt("SELECT system FROM sepia.mail_replies WHERE id = $1 AND state = 'held' AND level <= $2", &[&reply, &level])
        .map_err(|e| e.to_string())?;
    // The same answer for one that isn't held as for one above the person, so trying numbers says nothing.
    let Some(held) = held else { return Err(format!("There's no held reply {reply} you may read. It may have been handled already.")) };
    let system: String = held.get(0);
    if !answers {
        engine
            .client
            .execute("UPDATE sepia.mail_replies SET state = 'dropped', handled_by = $2, handled_at = now() WHERE id = $1", &[&reply, &actor.id])
            .map_err(|e| e.to_string())?;
        return Ok(json!({ "reply": reply, "state": "dropped" }));
    }
    let decision = body["decision"].as_i64().or_else(|| body["decision"].as_str().and_then(|d| d.strip_prefix("Decision/").unwrap_or(d).parse().ok()));
    let Some(decision) = decision else { return Err("Name the `decision` it answers, by its number.".to_string()) };
    let none = || format!("There's no decision {decision} you may see that sent mail through {system}.");
    let run = engine
        .client
        .query_opt(
            "SELECT r.object_type, r.object_id, r.action, o.params->>'to' FROM sepia.runs r JOIN sepia.outbox o ON o.run_id = r.id
             WHERE r.id = $1 AND o.system = $2 AND o.attempts > 0",
            &[&decision, &system],
        )
        .map_err(|e| e.to_string())?;
    let Some(run) = run else { return Err(none()) };
    let (ty, id, action, sent_to): (String, Option<String>, String, Option<String>) = (run.get(0), run.get(1), run.get(2), run.get(3));
    let call = Call::new(actor);
    if !engine.run_visible(&call, &ty, id.as_deref(), &action).unwrap_or(false) {
        return Err(none());
    }
    let object = id.map(|id| format!("{ty}/{id}"));
    engine
        .client
        .execute(
            "UPDATE sepia.mail_replies SET state = 'answered', run_id = $2, object = $3, sent_to = $4, level = 0, handled_by = $5, handled_at = now() WHERE id = $1",
            &[&reply, &decision, &object, &sent_to, &actor.id],
        )
        .map_err(|e| e.to_string())?;
    Ok(json!({ "reply": reply, "state": "answered", "decision": format!("Decision/{decision}") }))
}

/// The environment variable the mail server's login is read from, where the outbox worker runs.
pub fn login_env(system: &str) -> String {
    format!("SEPIA_SOURCE_{}_DSN", system.to_uppercase())
}

/// One change. `do` says which. Anyone: `me`, with `address` and `digest`, and `forget`. Someone who may manage:
/// `person`, the same for someone else, `forget` with `person`, `set_config` (only the fields given change, and
/// `null` turns mail off), and for a held reply, `drop_reply` with `reply`, or `reply_answers` with `reply` and the
/// `decision` it answers.
pub fn change(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Mail settings are a person's.");
    }
    let what = body["do"].as_str().unwrap_or_default().to_string();
    let for_someone_else = body["person"].as_str().is_some_and(|p| p != actor.id);
    let for_managers = what == "set_config" || what == "person" || what == "drop_reply" || what == "reply_answers" || (what == "forget" && for_someone_else);
    if for_managers && !may_manage(engine, actor) {
        audit(engine, actor, &what, body, "refused");
        return refused("not_a_manager", "Setting up mail, and someone else's address, are for people who may manage.");
    }
    let done: Result<Value, String> = match what.as_str() {
        "me" => set_person(engine, &actor.id, body, &actor.id),
        "person" => match body["person"].as_str() {
            Some(person) => set_person(engine, person, body, &actor.id),
            None => Err("Name the `person` whose address this is.".to_string()),
        },
        "forget" => {
            let person = body["person"].as_str().unwrap_or(&actor.id).to_string();
            engine.client.execute("DELETE FROM sepia.mail_people WHERE person = $1", &[&person]).map(|n| json!({ "forgot": person, "found": n > 0 })).map_err(|e| e.to_string())
        }
        "set_config" => set_config(engine, &body["mail"]),
        "drop_reply" => handle_reply(engine, actor, body, false),
        "reply_answers" => handle_reply(engine, actor, body, true),
        _ => Err("That isn't a change mail's settings make. Use `me`, `person`, `forget`, `set_config`, `drop_reply` or `reply_answers`.".to_string()),
    };
    // A change is on the record only once it's been made, so a refused one isn't logged as done.
    match done {
        Ok(value) => {
            if !audit(engine, actor, &what, body, "ok") {
                return refused("failed", "This was done, but couldn't be put on the record. Tell whoever runs Sepia.");
            }
            value
        }
        Err(why) => {
            audit(engine, actor, &what, body, "refused");
            refused("refused", why)
        }
    }
}

/// Sets a person's address and whether they want the digest, from `address` and `digest` in `body`. `by` says who did.
pub fn set_person(engine: &mut Engine<'_>, person: &str, body: &Value, by: &str) -> Result<Value, String> {
    let address = body["address"].as_str().map(str::trim).unwrap_or_default();
    if !is_address(address) {
        return Err("Give one email address, such as dana@firm.example.".to_string());
    }
    let digest = match &body["digest"] {
        Value::Null => false,
        Value::Bool(on) => *on,
        _ => return Err("`digest` is true or false.".to_string()),
    };
    let is_person = engine.client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person'", &[&person]).map_err(|e| e.to_string())?.is_some();
    if !is_person {
        return Err(format!("There's no person called `{person}`."));
    }
    engine
        .client
        .execute(
            "INSERT INTO sepia.mail_people (person, address, digest, set_by) VALUES ($1, $2, $3, $4)
             ON CONFLICT (person) DO UPDATE SET address = EXCLUDED.address, digest = EXCLUDED.digest, set_by = EXCLUDED.set_by, set_at = now()",
            &[&person, &address, &digest, &by],
        )
        .map_err(|e| e.to_string())?;
    Ok(json!({ "person": person, "address": address, "digest": digest }))
}

fn https_or_local(url: &str) -> bool {
    crate::channels::sepia_address(url)
}

/// Sets mail up, from `system`, `app_url`, `digest_hour` and `compartments`, keeping what isn't given. `null` turns it
/// off.
pub fn set_config(engine: &mut Engine<'_>, given: &Value) -> Result<Value, String> {
    if given.is_null() {
        engine.client.execute("DELETE FROM sepia.settings WHERE key = 'mail'", &[]).map_err(|e| e.to_string())?;
        return Ok(json!({ "mail": null }));
    }
    let Some(given) = given.as_object() else { return Err("Give `mail` as an object, or null to turn mail off.".to_string()) };
    let stored = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'mail'", &[]).map_err(|e| e.to_string())?.map(|r| r.get::<_, Value>(0)).unwrap_or_else(|| json!({}));
    let mut merged = stored.as_object().cloned().unwrap_or_default();
    for (k, v) in given {
        if !["system", "app_url", "digest_hour", "compartments"].contains(&k.as_str()) {
            return Err(format!("`{k}` isn't part of mail's setup. It takes `system`, `app_url`, `digest_hour` and `compartments`; the login goes in the environment."));
        }
        let v = if let Value::String(s) = v { json!(s.trim()) } else { v.clone() };
        merged.insert(k.clone(), v);
    }
    let text = |k: &str| merged.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let system = text("system");
    let Some(profile) = engine.compiled.profiles.get(&system) else {
        let known: Vec<&String> = engine.compiled.profiles.keys().collect();
        return Err(format!(
            "`system` names the mail system, a profile in the model's connectors folder, and the model has no `{system}`. It has: {}.",
            if known.is_empty() { "none".to_string() } else { known.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", ") }
        ));
    };
    let send = profile.operations.get("send");
    if !send.is_some_and(|op| ["to", "subject", "text"].iter().all(|p| op.params.contains_key(*p))) {
        return Err(format!("`{system}` needs a `send` operation taking `to`, `subject` and `text` for Sepia's own messages. Add it to connectors/{system}.yaml."));
    }
    let app_url = text("app_url");
    if !https_or_local(&app_url) || app_url.contains(char::is_whitespace) {
        return Err("`app_url` is Sepia's own address, for links, with https unless it's on this machine.".to_string());
    }
    if merged.get("digest_hour").is_some_and(|v| !v.as_i64().is_some_and(|h| (0..24).contains(&h))) {
        return Err("`digest_hour` is an hour of the day in UTC, from 0 to 23.".to_string());
    }
    if let Some(given) = merged.get("compartments").filter(|v| !v.is_null()) {
        let Some(list) = given.as_array().filter(|l| l.iter().all(Value::is_string)) else {
            return Err("`compartments` is a list of the compartments mail may carry, such as [\"finance\"], or [] for none.".to_string());
        };
        let named: Vec<String> = list.iter().filter_map(Value::as_str).map(str::to_string).collect();
        let checked = sepia_gateway::checked_compartments(&engine.compiled.ontology.compartments, &named)?;
        merged.insert("compartments".to_string(), json!(checked));
    }
    let value = Value::Object(merged);
    engine
        .client
        .execute("INSERT INTO sepia.settings (key, value) VALUES ('mail', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&value])
        .map_err(|e| e.to_string())?;
    Ok(json!({ "mail": value, "login_env": login_env(&system) }))
}

/// One line of text, short enough for a list.
fn line(text: &str, most: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= most { flat } else { format!("{}…", flat.chars().take(most).collect::<String>()) }
}

/// One choice as a line of the digest, with a link to it.
fn choice_line(cfg: &Config, choice: &Value) -> String {
    let record = line(&plain(&choice["record"]), 120);
    let object = choice["object"].as_str().unwrap_or_default();
    let on = if !record.is_empty() { record } else { object.to_string() };
    let what = match choice["kind"].as_str() {
        Some("approve") | Some("settle") => {
            let action = choice["meaning"].as_str().map(str::to_string).unwrap_or_else(|| plain(&choice["action"]));
            let from = plain(&choice["from"]["name"]);
            let mut text = line(&action, 160);
            if !on.is_empty() {
                text.push_str(&format!(", on {on}"));
            }
            if !from.is_empty() {
                text.push_str(&format!(", from {}", line(&from, 60)));
            }
            text
        }
        Some("duplicate") | Some("match") => {
            let title = line(&plain(&choice["title"]), 160);
            let records: Vec<String> = choice["records"].as_array().into_iter().flatten().map(|r| line(&plain(&r["title"]), 60)).collect();
            if records.is_empty() { title } else { format!("{title}: {}", records.join(" and ")) }
        }
        _ => {
            let title = line(&plain(&choice["title"]), 160);
            if on.is_empty() { title } else { format!("{title}, on {on}") }
        }
    };
    let mut notes = Vec::new();
    if choice["late"] == true {
        notes.push("late".to_string());
    } else if let Some(due) = choice["due_at"].as_str() {
        notes.push(format!("due {}", due.chars().take(10).collect::<String>()));
    }
    if let Some(severity) = choice["stake"]["severity"].as_str() {
        notes.push(format!("{severity} signal"));
    }
    if !choice["stake"]["amount"].is_null() {
        notes.push(plain(&choice["stake"]["amount"]));
    }
    let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
    let link = match object.split_once('/') {
        Some((ty, id)) => url(&cfg.app_url, &["explore", ty, id]),
        None => url(&cfg.app_url, &["decisions"]),
    };
    format!("- {what}{notes}\n  {link}")
}

/// A person's digest, as its subject and text, read through the guard as they would read it at `reader`'s clearance.
/// `None` when nothing waits on them, or the queue can't be read.
pub fn digest(engine: &mut Engine<'_>, cfg: &Config, reader: &Actor) -> Option<(String, String)> {
    // The counts first, then each kind's most pressing, so a kind with few choices isn't crowded out by one with many.
    let queue = engine.call_through(reader, "mail", "decisions", &json!({ "limit": 0 }));
    if queue.get("error").is_some() {
        return None;
    }
    let total = queue["total"].as_u64().unwrap_or(0);
    if total == 0 {
        return None;
    }
    let mut text = format!("{} waiting on your choice in Sepia, the most pressing first.\n", if total == 1 { "One decision is".to_string() } else { format!("{total} decisions are") });
    for (kind, heading) in HEADINGS {
        let count = queue["kinds"][kind].as_u64().unwrap_or(0);
        if count == 0 {
            continue;
        }
        let listed = engine.call_through(reader, "mail", "decisions", &json!({ "kind": kind, "limit": MOST_LISTED }));
        if listed.get("error").is_some() {
            return None;
        }
        text.push_str(&format!("\n{heading} ({count})\n"));
        let choices = listed["choices"].as_array().cloned().unwrap_or_default();
        for choice in &choices {
            text.push_str(&choice_line(cfg, choice));
            text.push('\n');
        }
        if (choices.len() as u64) < count {
            text.push_str(&format!("  And {} more.\n", count - choices.len() as u64));
        }
    }
    text.push_str(&format!(
        "\nOpen Decisions: {}\n\nYou get this each day because you turned on the digest in Sepia's Settings, under Mail. It shows only what you may read, and less if mail isn't cleared for it. Turn it off there to stop it.\n",
        url(&cfg.app_url, &["decisions"])
    ));
    let subject = if total == 1 { "1 decision waiting for you in Sepia".to_string() } else { format!("{total} decisions waiting for you in Sepia") };
    Some((subject, text))
}

/// How many lines of a breakdown or a table one widget shows in a board's digest. The rest are counted.
const MOST_ROWS: usize = 8;

/// A value as a digest writes it: a number, an amount with its currency, or withheld.
fn value_text(value: &Value) -> String {
    match value {
        Value::Null => "none".to_string(),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(whole), _) => whole.to_string(),
            (None, Some(f)) if f.fract() == 0.0 => format!("{f:.0}"),
            (None, Some(f)) => format!("{f:.2}").trim_end_matches('0').trim_end_matches('.').to_string(),
            _ => n.to_string(),
        },
        Value::Object(o) if o.get("withheld") == Some(&Value::Bool(true)) => "withheld".to_string(),
        Value::Object(o) if o.contains_key("amount") => format!("{} {}", value_text(&o["amount"]), plain(&o["currency"])),
        Value::String(text) => line(text, 60),
        other => line(&plain(other), 60),
    }
}

/// A group of a breakdown as a digest names it: its title if it has one, or its value.
fn group_text(group: &Value) -> String {
    let title = plain(&group["title"]);
    if !title.is_empty() {
        return line(&title, 60);
    }
    match &group["group"] {
        Value::Object(o) if o.get("withheld") == Some(&Value::Bool(true)) => "withheld".to_string(),
        Value::Null => "none".to_string(),
        other => value_text(other),
    }
}

/// What one widget's read says, as lines of a digest: its figure first, then a breakdown's groups. A read that failed
/// says so, without its words, which can echo what was written.
fn widget_lines(kind: &str, result: &Value) -> Vec<String> {
    if result.get("error").is_some() {
        return vec!["couldn't be read this week; open the board to see it".to_string()];
    }
    if result.get("measure").is_some() && result.get("counts_only_what_you_may_read").is_some() {
        if result["withheld"] == true {
            return vec!["withheld".to_string()];
        }
        let total = &result["total"];
        let mut head = value_text(&total["now"]["value"]);
        if !total["then"].is_null() {
            head.push_str(&format!(", against {} before", value_text(&total["then"]["value"])));
        }
        let mut out = vec![head];
        if kind != "number" {
            let groups = result["groups"].as_array().cloned().unwrap_or_default();
            for g in groups.iter().take(MOST_ROWS) {
                out.push(format!("  {}: {}", group_text(g), value_text(&g["now"]["value"])));
            }
            if groups.len() > MOST_ROWS {
                out.push(format!("  And {} more.", groups.len() - MOST_ROWS));
            }
        }
        return out;
    }
    if let Some(groups) = result["groups"].as_array() {
        let mut out: Vec<String> = groups.iter().take(MOST_ROWS).map(|g| format!("  {}: {}", group_text(g), value_text(&g["value"]))).collect();
        let total = result["groups_total"].as_u64().unwrap_or(groups.len() as u64);
        if total > out.len() as u64 {
            out.push(format!("  And {} more.", total - out.len() as u64));
        }
        out.insert(0, String::new());
        return out;
    }
    if let Some(counts) = result["counts"].as_array() {
        let open: i64 = counts.iter().filter_map(|c| c["open"].as_i64()).sum();
        return vec![format!("{open} open")];
    }
    if result.get("value").is_some() {
        return vec![value_text(&result["value"])];
    }
    if let Some(total) = result["total"].as_i64() {
        return vec![format!("{total} records")];
    }
    if let Some(runs) = result["runs"].as_array() {
        return vec![format!("{} waiting", runs.len())];
    }
    vec!["open the board to see it".to_string()]
}

/// A board's weekly digest for one person, as its subject and text: the board read as `reader` through `export`, at
/// their clearance capped at the mail system's level, with every number worked out for them. `None` when they can't
/// open the board any more, or it can't be read.
pub fn board_digest(engine: &mut Engine<'_>, cfg: &Config, reader: &Actor, board: i64, set_by: &str) -> Option<(String, String)> {
    let read = engine.call_through(reader, "mail", "export", &json!({ "board": board }));
    if read.get("error").is_some() {
        return None;
    }
    let title = line(&plain(&read["title"]), 120);
    let level = plain(&read["view"]["level"]);
    let mut text = format!("{title}, this week, as you may read it in Sepia at {level}. Every number was worked out for you alone.\n");
    for chart in read["charts"].as_array().into_iter().flatten() {
        let name = line(&plain(&chart["title"]), 120);
        if chart["withheld"] == true {
            text.push_str(&format!("\n- {name}: withheld\n"));
            continue;
        }
        let kind = chart["kind"].as_str().unwrap_or_default();
        if kind == "heading" {
            text.push_str(&format!("\n{name}\n"));
            continue;
        }
        let lines = widget_lines(kind, &chart["result"]);
        let (first, rest) = lines.split_first().map(|(f, r)| (f.clone(), r.to_vec())).unwrap_or_default();
        text.push_str(&format!("\n- {name}{}\n", if first.is_empty() { String::new() } else { format!(": {first}") }));
        for more in rest {
            text.push_str(&more);
            text.push('\n');
        }
    }
    text.push_str(&format!(
        "\nOpen Sepia: {}\n\nYou get this each week because {} set up this board's digest for you. It shows only what you may read, and less if mail isn't cleared for it. To stop it, ask whoever set it up.\n",
        url(&cfg.app_url, &[]),
        if set_by == reader.id { "you".to_string() } else { set_by.to_string() },
    ));
    Some((format!("{title}: this week in Sepia"), text))
}

/// The week's board digests, each queued once by its key: one for each person each board's `digest` names, read as
/// them. Someone with no address in Settings is left until they have one.
fn board_digests(engine: &mut Engine<'_>, cfg: &Config, ceiling: usize) -> (i64, i64) {
    let Ok(week) = engine.client.query_one("SELECT to_char(now() AT TIME ZONE 'UTC', 'IYYY-IW')", &[]) else { return (0, 0) };
    let week: String = week.get(0);
    let wanting = engine
        .client
        .query(
            "SELECT d.id, d.item, d.person, d.set_by, p.address FROM sepia.digests d JOIN sepia.mail_people p ON p.person = d.person
             WHERE d.kind = 'board' ORDER BY d.id",
            &[],
        )
        .unwrap_or_default();
    let wanting: Vec<(i64, i64, String, String, String)> = wanting.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4))).collect();
    let (mut queued, mut nothing) = (0, 0);
    for (digest, board, person, set_by, address) in wanting {
        let key = format!("board-{digest}-{week}");
        if exists(engine, &key) {
            continue;
        }
        let Ok(actor) = actors::current(&mut engine.client, &engine.compiled.ontology, &person) else { continue };
        if actor.kind != "person" {
            continue;
        }
        let reader = capped(&actor, ceiling, &cfg.compartments);
        let level = reader.clearance.level as i32;
        let compartments: Vec<String> = reader.clearance.compartments.iter().cloned().collect();
        let (state, subject, body, problem) = match board_digest(engine, cfg, &reader, board, &set_by) {
            Some((subject, body)) => ("waiting", Some(subject), Some(body), None),
            None => ("dropped", None, None, Some("The board couldn't be read as its reader, who may no longer open it.")),
        };
        let added = engine.client.execute(
            "INSERT INTO sepia.mail_messages (key, person, address, system, kind, subject, body, level, compartments, state, problem)
             VALUES ($1, $2, $3, $4, 'board', $5, $6, $7, $8, $9, $10) ON CONFLICT (key) DO NOTHING",
            &[&key, &person, &address, &cfg.system, &subject, &body, &level, &compartments, &state, &problem],
        );
        match (added, state) {
            (Ok(1), "waiting") => queued += 1,
            (Ok(1), _) => nothing += 1,
            _ => {}
        }
    }
    (queued, nothing)
}

fn exists(engine: &mut Engine<'_>, key: &str) -> bool {
    engine.client.query_opt("SELECT 1 FROM sepia.mail_messages WHERE key = $1", &[&key]).ok().flatten().is_some()
}

/// One round: the day's digests, once the hour has come, each queued once by its key for the outbox worker to send.
/// Without mail set up, or a system the model has, it does nothing.
pub fn run_once(engine: &mut Engine<'_>) -> Value {
    let Some(cfg) = config(&mut engine.client) else { return json!({ "mail": "not_set_up" }) };
    let Some(ceiling) = ceiling(engine, &cfg.system) else { return json!({ "mail": "no_such_system", "system": cfg.system }) };
    let Ok(today) = engine.client.query_one("SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD'), extract(hour FROM now() AT TIME ZONE 'UTC')::bigint", &[]) else {
        return json!({ "mail": "store_unreachable" });
    };
    let (date, hour): (String, i64) = (today.get(0), today.get(1));
    if hour < cfg.digest_hour {
        return json!({ "queued": 0, "waiting_for_hour": cfg.digest_hour });
    }
    let wanting = engine.client.query("SELECT person, address FROM sepia.mail_people WHERE digest ORDER BY person", &[]).unwrap_or_default();
    let wanting: Vec<(String, String)> = wanting.iter().map(|r| (r.get(0), r.get(1))).collect();
    let (mut queued, mut nothing) = (0, 0);
    for (person, address) in wanting {
        let key = format!("digest-{date}-{person}");
        if exists(engine, &key) {
            continue;
        }
        // A disabled account, or one that isn't a person's, gets nothing.
        let Ok(actor) = actors::current(&mut engine.client, &engine.compiled.ontology, &person) else { continue };
        if actor.kind != "person" {
            continue;
        }
        let reader = capped(&actor, ceiling, &cfg.compartments);
        let level = reader.clearance.level as i32;
        let compartments: Vec<String> = reader.clearance.compartments.iter().cloned().collect();
        let (state, subject, body, problem) = match digest(engine, &cfg, &reader) {
            Some((subject, body)) => ("waiting", Some(subject), Some(body), None),
            // Nothing waiting is noted, so the day isn't looked at again.
            None => ("dropped", None, None, Some("Nothing was waiting.")),
        };
        let added = engine.client.execute(
            "INSERT INTO sepia.mail_messages (key, person, address, system, kind, subject, body, level, compartments, state, problem)
             VALUES ($1, $2, $3, $4, 'digest', $5, $6, $7, $8, $9, $10) ON CONFLICT (key) DO NOTHING",
            &[&key, &person, &address, &cfg.system, &subject, &body, &level, &compartments, &state, &problem],
        );
        match (added, state) {
            (Ok(1), "waiting") => queued += 1,
            (Ok(1), _) => nothing += 1,
            _ => {}
        }
    }
    let (boards, boards_unread) = board_digests(engine, &cfg, ceiling);
    json!({ "queued": queued, "nothing_waiting": nothing, "boards_queued": boards, "boards_unread": boards_unread })
}

#[cfg(test)]
mod tests {
    use super::https_or_local;

    #[test]
    fn its_address_is_https_or_this_machine_exactly() {
        for url in ["https://sepia.example", "http://localhost:8787", "http://127.0.0.1:8787/x"] {
            assert!(https_or_local(url), "{url}");
        }
        for url in ["http://localhost.evil.example", "http://127.0.0.1.evil.example", "http://sepia.example", "ftp://sepia.example"] {
            assert!(!https_or_local(url), "{url}");
        }
    }
}
