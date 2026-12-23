//! Posting to Slack, at most once. Every message is a row in `sepia.slack_messages` with a unique key, so a notice
//! found twice, or a request Slack sends again, is queued once. A row is claimed before it's posted, and what comes
//! back decides what happens next:
//!
//! - Slack posted it: `sent`, with its timestamp.
//! - It certainly didn't go out (no connection, rate limited, or Slack refused it): tried again later, or `failed`
//!   once Slack has said no or it has been tried enough.
//! - It may have gone out (no reply, a server error, or Sepia stopped part way): `unknown`, and never posted again,
//!   so nobody gets the same message twice. Settings show how many there are.
//!
//! Each message was rendered at its reader's clearance. A message to a person is only posted if they're still linked
//! to the same Slack user, and still cleared for what it was rendered at, capped at the workspace's ceiling as it is
//! now. A post to a shared channel is only posted if the channel is still set up, and its ceiling, under the
//! workspace's as it is now, still covers what it was rendered at. So lowering a ceiling stops what's already queued.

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

/// Queues a message once, to `to`: a Slack user for a direct message, or a shared channel. `reader` is whom it was
/// read as, and `None` only for a message that shows nothing from Sepia, such as how to link. Returns whether it was
/// new.
pub fn queue(engine: &mut Engine<'_>, key: &str, reader: Option<&Reader<'_>>, to: &str, kind: &str, method: &str, body: &Value) -> bool {
    let actor = reader.map(Reader::actor);
    let (level, compartments) = clearance(actor);
    let (person, channel) = match reader {
        Some(Reader::Person(p)) => (Some(p.id.clone()), None),
        Some(Reader::Channel(_)) => (None, Some(to.to_string())),
        None => (None, None),
    };
    engine
        .client
        .execute(
            "INSERT INTO sepia.slack_messages (key, person, slack_user, channel, kind, method, body, level, compartments) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) ON CONFLICT (key) DO NOTHING",
            &[&key, &person, &to, &channel, &kind, &method, body, &level, &compartments],
        )
        .is_ok_and(|n| n == 1)
}

/// Holds a key for a message that isn't ready yet, such as an answer still being worked out. Returns false if the key
/// was already taken, which means this was asked before and is being answered, or has been.
pub fn hold(engine: &mut Engine<'_>, key: &str, person: &Actor, user: &str) -> bool {
    engine
        .client
        .execute(
            "INSERT INTO sepia.slack_messages (key, person, slack_user, kind, method, state) VALUES ($1, $2, $3, 'answer', 'chat.postMessage', 'preparing') ON CONFLICT (key) DO NOTHING",
            &[&key, &person.id, &user],
        )
        .is_ok_and(|n| n == 1)
}

/// Fills in a held message, rendered at the person's clearance now, and makes it ready to post.
pub fn fill(engine: &mut Engine<'_>, key: &str, person: &Actor, body: &Value) {
    let (level, compartments) = clearance(Some(person));
    let _ = engine.client.execute(
        "UPDATE sepia.slack_messages SET body = $2, level = $3, compartments = $4, state = 'waiting', next_attempt = now() WHERE key = $1 AND state = 'preparing'",
        &[&key, body, &level, &compartments],
    );
}

/// Notes that there was nothing to say, so the same key isn't looked at again.
pub fn nothing(engine: &mut Engine<'_>, key: &str, person: &Actor, user: &str, kind: &str) {
    let _ = engine.client.execute(
        "INSERT INTO sepia.slack_messages (key, person, slack_user, kind, method, state, problem) VALUES ($1, $2, $3, $4, 'chat.postMessage', 'dropped', 'Nothing to say.') ON CONFLICT (key) DO NOTHING",
        &[&key, &person.id, &user, &kind],
    );
}

enum Posted {
    Sent(Option<String>),
    /// It didn't go out, and can be tried again after this long.
    Again(String, Duration),
    /// Slack said no, so it didn't go out, and won't if tried again.
    Refused(String),
    /// It may have gone out.
    Unknown(String),
}

fn post(cfg: &Config, token: &str, method: &str, body: &Value) -> Posted {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into();
    let sent = agent
        .post(&format!("{}/{method}", cfg.api_url))
        .header("Content-Type", "application/json; charset=utf-8")
        .header("Authorization", &format!("Bearer {token}"))
        .send(&body.to_string());
    match sent {
        Ok(mut response) => {
            let status = response.status().as_u16();
            let wait = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
            let reply: Value = response.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            if status == 429 {
                return Posted::Again("Slack asked Sepia to slow down.".to_string(), Duration::from_secs(wait.unwrap_or(30)));
            }
            if !(200..300).contains(&status) {
                return Posted::Unknown(format!("Slack answered {status}, so it may have been posted."));
            }
            if reply["ok"] == true {
                return Posted::Sent(reply["ts"].as_str().map(str::to_string));
            }
            let error = reply["error"].as_str().unwrap_or("no_reply").to_string();
            match error.as_str() {
                "ratelimited" => Posted::Again("Slack asked Sepia to slow down.".to_string(), Duration::from_secs(wait.unwrap_or(30))),
                // Slack's own failure may have happened after posting.
                "internal_error" | "fatal_error" | "service_unavailable" | "request_timeout" | "no_reply" => Posted::Unknown(format!("Slack said `{error}`, so it may have been posted.")),
                _ => Posted::Refused(format!("Slack said `{error}`.")),
            }
        }
        // Nothing reached Slack, so it can be tried again.
        Err(ureq::Error::HostNotFound | ureq::Error::ConnectionFailed) => Posted::Again("Slack can't be reached.".to_string(), Duration::from_secs(30)),
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => Posted::Again("Slack can't be reached.".to_string(), Duration::from_secs(30)),
        Err(e) => Posted::Unknown(format!("The post was sent, but no answer came back ({e}), so it may have been posted.")),
    }
}

/// Whether the person a message was rendered for may still be shown it on this Slack account, at the workspace's
/// ceiling as it is now.
fn still_for(engine: &mut Engine<'_>, cfg: &Config, person: &str, user: &str, need: &Need) -> bool {
    let linked = engine.client.query_opt("SELECT 1 FROM sepia.slack_links WHERE person = $1 AND slack_user = $2 AND linked_by = person", &[&person, &user]).ok().flatten().is_some();
    let Ok(actor) = actors::current(&mut engine.client, &engine.compiled.ontology, person) else { return false };
    linked && actor.kind == "person" && cfg.ceiling.cap(&actor).clearance.covers(need)
}

/// Whether a shared channel may still be shown what was rendered for it: it's still set up, and its ceiling as it is
/// now covers it.
fn still_for_channel(cfg: &Config, channel: &str, need: &Need) -> bool {
    cfg.shared(channel).is_some_and(|shared| shared.ceiling.covers(need))
}

/// Posts what's waiting, and returns how many went out.
pub fn deliver(engine: &mut Engine<'_>) -> usize {
    let Some(cfg) = config(engine) else { return 0 };
    let Some(token) = cfg.token() else { return 0 };
    // A claim older than any post can take means Sepia stopped part way, so it may have gone out.
    let _ = engine.client.execute(
        "UPDATE sepia.slack_messages SET state = 'unknown', problem = 'Sepia stopped while posting this, so it may have gone out. It isn''t posted again.'
         WHERE state = 'sending' AND next_attempt < now() - interval '2 minutes'",
        &[],
    );
    let mut sent = 0;
    for _ in 0..MOST_PER_ROUND {
        let claimed = engine.client.query_opt(
            "UPDATE sepia.slack_messages SET state = 'sending', attempts = attempts + 1, next_attempt = now()
             WHERE id = (SELECT id FROM sepia.slack_messages WHERE state = 'waiting' AND next_attempt <= now() ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED)
             RETURNING id, key, person, slack_user, method, body, level, compartments, attempts, channel",
            &[],
        );
        let Ok(Some(row)) = claimed else { break };
        let (id, key, person, user, method): (i64, String, Option<String>, String, String) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4));
        let (body, level, compartments, attempts, channel): (Option<Value>, i32, Vec<String>, i32, Option<String>) = (row.get(5), row.get(6), row.get(7), row.get(8), row.get(9));
        let need = Need { level: level.max(0) as usize, compartments: compartments.iter().cloned().collect() };
        let finish = |engine: &mut Engine<'_>, state: &str, problem: Option<&str>, ts: Option<&str>| {
            let _ = engine.client.execute(
                "UPDATE sepia.slack_messages SET state = $2, problem = $3, ts = $4, sent_at = CASE WHEN $2 = 'sent' THEN now() END WHERE id = $1",
                &[&id, &state, &problem, &ts],
            );
        };
        let Some(mut body) = body else {
            finish(engine, "dropped", Some("There was nothing to post."), None);
            continue;
        };
        if let Some(person) = &person
            && !still_for(engine, &cfg, person, &user, &need)
        {
            finish(engine, "dropped", Some("Its reader isn't linked to this Slack account any more, or may no longer read it here."), None);
            continue;
        }
        if let Some(channel) = &channel
            && !still_for_channel(&cfg, channel, &need)
        {
            finish(engine, "dropped", Some("Its channel isn't set up any more, or its ceiling is now below what it shows."), None);
            continue;
        }
        if person.is_none() && channel.is_none() && level > 0 {
            finish(engine, "dropped", Some("It was read for nobody, so it isn't posted."), None);
            continue;
        }
        if method == "chat.postMessage" {
            // The key goes with it, so whoever looks at Slack's side can tell which message is which.
            body["metadata"] = json!({ "event_type": "sepia_message", "event_payload": { "key": key } });
        }
        match post(&cfg, &token, &method, &body) {
            Posted::Sent(ts) => {
                finish(engine, "sent", None, ts.as_deref());
                sent += 1;
            }
            Posted::Refused(why) => finish(engine, "failed", Some(&why), None),
            Posted::Unknown(why) => finish(engine, "unknown", Some(&why), None),
            Posted::Again(why, _) if attempts >= MOST_ATTEMPTS => finish(engine, "failed", Some(&format!("{why} It was tried {attempts} times.")), None),
            Posted::Again(why, wait) => {
                let _ = engine.client.execute(
                    "UPDATE sepia.slack_messages SET state = 'waiting', problem = $2, next_attempt = now() + make_interval(secs => $3) WHERE id = $1",
                    &[&id, &why, &(wait.as_secs_f64())],
                );
            }
        }
    }
    sent
}
