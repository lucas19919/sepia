//! Posting to Discord, at most once, as Slack's posts are (`slack::send`). Every message is a row in
//! `sepia.discord_messages` with a unique key, so a notice found twice, or a press handled twice, is queued once. A row
//! is claimed before it's posted, and what comes back decides what happens next:
//!
//! - Discord posted it: `sent`, with where it is (`at_channel`) and its id.
//! - It certainly didn't go out (no connection, rate limited, or Discord refused it): tried again later, or `failed`
//!   once Discord has said no or it has been tried enough.
//! - It may have gone out (no reply, a server error, or Sepia stopped part way): `unknown`, and never posted again.
//!   Each new message also carries a nonce Discord enforces, so a post it already took isn't taken twice.
//!
//! A direct message goes to the person's own channel with Sepia, which Discord opens (or finds) first. Each message was
//! rendered at its reader's clearance. A message to a person is only posted if they're still linked to the same Discord
//! user, and still cleared for what it was rendered at, capped at the server's ceiling as it is now. A post to a shared
//! channel is only posted if the channel is still set up, and its ceiling, under the server's as it is now, still covers
//! what it was rendered at. So lowering a ceiling stops what's already queued.

use super::{Config, config};
use crate::actors::{self, Actor};
use crate::channels::Reader;
use crate::engine::Engine;
use sepia_ontology::check::Need;
use serde_json::{Value, json};
use std::time::Duration;

const MOST_ATTEMPTS: i32 = 8;
const MOST_PER_ROUND: usize = 200;

fn clearance(person: Option<&Actor>) -> (i32, Vec<String>) {
    person.map(|p| (p.clearance.level as i32, p.clearance.compartments.iter().cloned().collect())).unwrap_or((0, Vec::new()))
}

/// A message Sepia already posted, to change: the channel it's in and its id.
pub struct Edit<'e> {
    pub channel: &'e str,
    pub message: &'e str,
}

/// Queues a message once, to `to`: a Discord user for a direct message, or a shared channel's id. `reader` is whom it
/// was read as, and `None` only for a message that shows nothing from Sepia. `edit` is the message it changes, if it
/// isn't new. Returns whether it was new.
pub fn queue(engine: &mut Engine<'_>, key: &str, reader: Option<&Reader<'_>>, to: &str, kind: &str, body: &Value, edit: Option<Edit<'_>>) -> bool {
    let actor = reader.map(Reader::actor);
    let (level, compartments) = clearance(actor);
    let (person, channel) = match reader {
        Some(Reader::Person(p)) => (Some(p.id.clone()), None),
        Some(Reader::Channel(_)) => (None, Some(to.to_string())),
        None => (None, None),
    };
    let (method, edits, at) = match &edit {
        Some(e) => ("edit", Some(e.message), Some(e.channel)),
        None => ("create", None, None),
    };
    engine
        .client
        .execute(
            "INSERT INTO sepia.discord_messages (key, person, discord_user, channel, kind, method, body, level, compartments, edits, at_channel)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) ON CONFLICT (key) DO NOTHING",
            &[&key, &person, &to, &channel, &kind, &method, body, &level, &compartments, &edits, &at],
        )
        .is_ok_and(|n| n == 1)
}

/// Holds a key for a message that isn't ready yet, such as an answer still being worked out. Returns false if the key
/// was already taken, which means this was asked before and is being answered, or has been.
pub fn hold(engine: &mut Engine<'_>, key: &str, person: &Actor, user: &str) -> bool {
    engine
        .client
        .execute(
            "INSERT INTO sepia.discord_messages (key, person, discord_user, kind, method, state) VALUES ($1, $2, $3, 'answer', 'create', 'preparing') ON CONFLICT (key) DO NOTHING",
            &[&key, &person.id, &user],
        )
        .is_ok_and(|n| n == 1)
}

/// Fills in a held message, rendered at the person's clearance now, and makes it ready to post.
pub fn fill(engine: &mut Engine<'_>, key: &str, person: &Actor, body: &Value) {
    let (level, compartments) = clearance(Some(person));
    let _ = engine.client.execute(
        "UPDATE sepia.discord_messages SET body = $2, level = $3, compartments = $4, state = 'waiting', next_attempt = now() WHERE key = $1 AND state = 'preparing'",
        &[&key, body, &level, &compartments],
    );
}

/// Notes that there was nothing to say, so the same key isn't looked at again.
pub fn nothing(engine: &mut Engine<'_>, key: &str, person: &Actor, user: &str, kind: &str) {
    let _ = engine.client.execute(
        "INSERT INTO sepia.discord_messages (key, person, discord_user, kind, method, state, problem) VALUES ($1, $2, $3, $4, 'create', 'dropped', 'Nothing to say.') ON CONFLICT (key) DO NOTHING",
        &[&key, &person.id, &user, &kind],
    );
}

enum Posted {
    /// Posted: the channel it's in, and its id.
    Sent(Option<String>, Option<String>),
    /// It didn't go out, and can be tried again after this long.
    Again(String, Duration),
    /// Discord said no, so it didn't go out, and won't if tried again.
    Refused(String),
    /// It may have gone out.
    Unknown(String),
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into()
}

/// One call to Discord's API, as the bot.
fn call(token: &str, method: &str, url: &str, body: &Value) -> Posted {
    let agent = agent();
    let auth = format!("Bot {token}");
    let sent = match method {
        "PATCH" => agent.patch(url).header("Content-Type", "application/json").header("Authorization", &auth).send(&body.to_string()),
        _ => agent.post(url).header("Content-Type", "application/json").header("Authorization", &auth).send(&body.to_string()),
    };
    match sent {
        Ok(mut response) => {
            let status = response.status().as_u16();
            let header_wait = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<f64>().ok());
            let reply: Value = response.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            if status == 429 {
                let wait = reply["retry_after"].as_f64().or(header_wait).unwrap_or(30.0).clamp(0.0, 3600.0);
                return Posted::Again("Discord asked Sepia to slow down.".to_string(), Duration::from_secs_f64(wait));
            }
            if (200..300).contains(&status) {
                return Posted::Sent(reply["channel_id"].as_str().map(str::to_string), reply["id"].as_str().map(str::to_string));
            }
            if status >= 500 {
                return Posted::Unknown(format!("Discord answered {status}, so it may have been posted."));
            }
            // Discord's own words about its API, such as `Unknown Channel`, never anything Sepia read.
            let code = reply["code"].as_i64().unwrap_or(0);
            let said = crate::channels::posts::cut(reply["message"].as_str().unwrap_or("no reason given"), 200);
            Posted::Refused(format!("Discord answered {status}, code {code}: {said}."))
        }
        // Nothing reached Discord, so it can be tried again.
        Err(ureq::Error::HostNotFound | ureq::Error::ConnectionFailed) => Posted::Again("Discord can't be reached.".to_string(), Duration::from_secs(30)),
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => Posted::Again("Discord can't be reached.".to_string(), Duration::from_secs(30)),
        Err(e) => Posted::Unknown(format!("The post was sent, but no answer came back ({e}), so it may have been posted.")),
    }
}

/// Reads from Discord's API, as the bot. `None` if it can't be read now.
pub fn read(cfg: &Config, path: &str) -> Option<Value> {
    let token = cfg.token()?;
    let mut response = agent().get(&format!("{}{path}", cfg.api_url)).header("Authorization", &format!("Bot {token}")).call().ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok())
}

/// The channel of a person's direct messages with Sepia, which Discord opens, or finds if it's open. Opening it posts
/// nothing, so any failure here can be tried again.
fn direct_channel(cfg: &Config, token: &str, user: &str) -> Result<String, Posted> {
    match call(token, "POST", &format!("{}/users/@me/channels", cfg.api_url), &json!({ "recipient_id": user })) {
        // The direct channel's own id comes back as `id`.
        Posted::Sent(_, Some(id)) => Ok(id),
        Posted::Sent(_, None) => Err(Posted::Again("Discord didn't say which channel to post in.".to_string(), Duration::from_secs(30))),
        Posted::Unknown(why) => Err(Posted::Again(why.replace("so it may have been posted", "so it's tried again"), Duration::from_secs(30))),
        other => Err(other),
    }
}

fn post(cfg: &Config, token: &str, row: &Row, body: &Value) -> Posted {
    if let (Some(channel), Some(message)) = (&row.at_channel, &row.edits) {
        return call(token, "PATCH", &format!("{}/channels/{channel}/messages/{message}", cfg.api_url), body);
    }
    let channel = match &row.channel {
        Some(shared) => shared.clone(),
        None => match direct_channel(cfg, token, &row.user) {
            Ok(id) => id,
            Err(failed) => return failed,
        },
    };
    let mut body = body.clone();
    // Discord takes a message with this nonce once, for a while, so a post sent again isn't posted twice.
    body["nonce"] = json!(format!("sepia{}", row.id));
    body["enforce_nonce"] = json!(true);
    match call(token, "POST", &format!("{}/channels/{channel}/messages", cfg.api_url), &body) {
        Posted::Sent(at, id) => Posted::Sent(at.or(Some(channel)), id),
        other => other,
    }
}

/// Whether the person a message was rendered for may still be shown it on this Discord account, at the server's
/// ceiling as it is now.
fn still_for(engine: &mut Engine<'_>, cfg: &Config, person: &str, user: &str, need: &Need) -> bool {
    let linked = engine.client.query_opt("SELECT 1 FROM sepia.discord_links WHERE person = $1 AND discord_user = $2 AND linked_by = person", &[&person, &user]).ok().flatten().is_some();
    let Ok(actor) = actors::current(&mut engine.client, &engine.compiled.ontology, person) else { return false };
    linked && actor.kind == "person" && cfg.ceiling.cap(&actor).clearance.covers(need)
}

/// Whether a shared channel may still be shown what was rendered for it: it's still set up, and its ceiling as it is
/// now covers it.
fn still_for_channel(cfg: &Config, channel: &str, need: &Need) -> bool {
    cfg.shared(channel).is_some_and(|shared| shared.ceiling.covers(need))
}

struct Row {
    id: i64,
    user: String,
    channel: Option<String>,
    edits: Option<String>,
    at_channel: Option<String>,
}

/// Posts what's waiting, and returns how many went out.
pub fn deliver(engine: &mut Engine<'_>) -> usize {
    let Some(cfg) = config(engine) else { return 0 };
    let Some(token) = cfg.token() else { return 0 };
    // A claim older than any post can take means Sepia stopped part way, so it may have gone out.
    let _ = engine.client.execute(
        "UPDATE sepia.discord_messages SET state = 'unknown', problem = 'Sepia stopped while posting this, so it may have gone out. It isn''t posted again.'
         WHERE state = 'sending' AND next_attempt < now() - interval '2 minutes'",
        &[],
    );
    let mut sent = 0;
    for _ in 0..MOST_PER_ROUND {
        let claimed = engine.client.query_opt(
            "UPDATE sepia.discord_messages SET state = 'sending', attempts = attempts + 1, next_attempt = now()
             WHERE id = (SELECT id FROM sepia.discord_messages WHERE state = 'waiting' AND next_attempt <= now() ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED)
             RETURNING id, person, discord_user, body, level, compartments, attempts, channel, edits, at_channel",
            &[],
        );
        let Ok(Some(r)) = claimed else { break };
        let row = Row { id: r.get(0), user: r.get(2), channel: r.get(7), edits: r.get(8), at_channel: r.get(9) };
        let person: Option<String> = r.get(1);
        let (body, level, compartments, attempts): (Option<Value>, i32, Vec<String>, i32) = (r.get(3), r.get(4), r.get(5), r.get(6));
        let need = Need { level: level.max(0) as usize, compartments: compartments.iter().cloned().collect() };
        let id = row.id;
        let finish = |engine: &mut Engine<'_>, state: &str, problem: Option<&str>, at: Option<&str>, message: Option<&str>| {
            let _ = engine.client.execute(
                "UPDATE sepia.discord_messages SET state = $2, problem = $3, at_channel = COALESCE($4, at_channel), message_id = CASE WHEN $2 = 'sent' THEN COALESCE($5, edits) END,
                 sent_at = CASE WHEN $2 = 'sent' THEN now() END WHERE id = $1",
                &[&id, &state, &problem, &at, &message],
            );
        };
        let Some(body) = body else {
            finish(engine, "dropped", Some("There was nothing to post."), None, None);
            continue;
        };
        if let Some(person) = &person
            && !still_for(engine, &cfg, person, &row.user, &need)
        {
            finish(engine, "dropped", Some("Its reader isn't linked to this Discord account any more, or may no longer read it here."), None, None);
            continue;
        }
        if let Some(channel) = &row.channel
            && !still_for_channel(&cfg, channel, &need)
        {
            finish(engine, "dropped", Some("Its channel isn't set up any more, or its ceiling is now below what it shows."), None, None);
            continue;
        }
        if person.is_none() && row.channel.is_none() && level > 0 {
            finish(engine, "dropped", Some("It was read for nobody, so it isn't posted."), None, None);
            continue;
        }
        match post(&cfg, &token, &row, &body) {
            Posted::Sent(at, message) => {
                finish(engine, "sent", None, at.as_deref(), message.as_deref());
                sent += 1;
            }
            Posted::Refused(why) => finish(engine, "failed", Some(&why), None, None),
            Posted::Unknown(why) => finish(engine, "unknown", Some(&why), None, None),
            Posted::Again(why, _) if attempts >= MOST_ATTEMPTS => finish(engine, "failed", Some(&format!("{why} It was tried {attempts} times.")), None, None),
            Posted::Again(why, wait) => {
                let _ = engine.client.execute(
                    "UPDATE sepia.discord_messages SET state = 'waiting', problem = $2, next_attempt = now() + make_interval(secs => $3) WHERE id = $1",
                    &[&id, &why, &(wait.as_secs_f64())],
                );
            }
        }
    }
    sent
}
