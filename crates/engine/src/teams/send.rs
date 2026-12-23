//! Posting to Teams, at most once, through the Bot Framework's Bot Connector. Every message is a row in
//! `sepia.teams_messages` with a unique key, so a notice found twice, or an activity Teams sends again, is queued once.
//! A row is claimed before it's posted, and what comes back decides what happens next:
//!
//! - Teams posted it: `sent`, with the id Teams gave it.
//! - It certainly didn't go out (no connection, asked to slow down, or Teams refused it): tried again later, or
//!   `failed` once Teams has said no or it has been tried enough.
//! - It may have gone out (no reply, or a server error): `unknown`, and never posted again, so nobody gets the same
//!   message twice. Settings show how many there are.
//!
//! Sepia signs in to the Bot Connector with the client-credentials flow, as its app, with the app id, tenant and client
//! secret read from the environment variables settings name, and keeps the token until shortly before it ends. The
//! token only ever goes to the Bot Connector settings name, never to an address an activity gives.
//!
//! Each message was rendered at its reader's clearance. A message to a person is only posted if they're still linked
//! to the same Teams user, and still cleared for what it was rendered at, capped at the tenant's ceiling as it is now.
//! A post to a shared channel is only posted if the channel is still set up, and its ceiling, under the tenant's as it
//! is now, still covers what it was rendered at. So lowering a ceiling stops what's already queued.

use super::{Config, config};
use crate::actors::{self, Actor};
use crate::channels::Reader;
use crate::engine::Engine;
use sepia_ontology::check::Need;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MOST_ATTEMPTS: i32 = 8;
const MOST_PER_ROUND: usize = 200;
/// The Bot Connector's own scope, which the token is asked for.
const SCOPE: &str = "https://api.botframework.com/.default";

/// The token Sepia signed in with, for whom (app, tenant and sign-in address), and until when it's good.
static TOKEN: Mutex<Option<(String, String, Instant)>> = Mutex::new(None);
/// Why signing in last failed, for each sign-in address and app, for settings, until it next works.
static SIGN_IN_PROBLEMS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn clearance(reader: Option<&Actor>) -> (i32, Vec<String>) {
    reader.map(|p| (p.clearance.level as i32, p.clearance.compartments.iter().cloned().collect())).unwrap_or((0, Vec::new()))
}

/// Where a message goes, beyond whom it's for.
#[derive(Default)]
pub struct Target<'w> {
    /// The conversation to post in, when it's where someone just wrote or pressed, rather than their own chat.
    pub conversation: Option<&'w str>,
    /// The message to replace, in that conversation, such as the card a press was on.
    pub replaces: Option<&'w str>,
}

/// Queues a message once, to `to`: the AAD object id of a person, a shared channel's id, or the Bot Framework's id for
/// someone not linked. `reader` is whom it was read as, and `None` only for a message that shows nothing from Sepia,
/// such as how to link. Returns whether it was new.
pub fn queue(engine: &mut Engine<'_>, key: &str, reader: Option<&Reader<'_>>, to: &str, into: Target<'_>, kind: &str, body: &Value) -> bool {
    let (level, compartments) = clearance(reader.map(Reader::actor));
    let (person, channel) = match reader {
        Some(Reader::Person(p)) => (Some(p.id.clone()), None),
        Some(Reader::Channel(_)) => (None, Some(to.to_string())),
        None => (None, None),
    };
    let method = if into.replaces.is_some() { "update" } else { "send" };
    engine
        .client
        .execute(
            "INSERT INTO sepia.teams_messages (key, person, to_user, channel, conversation, replaces, kind, method, body, level, compartments)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) ON CONFLICT (key) DO NOTHING",
            &[&key, &person, &to, &channel, &into.conversation, &into.replaces, &kind, &method, body, &level, &compartments],
        )
        .is_ok_and(|n| n == 1)
}

/// Holds a key for a message that isn't ready yet, such as an answer still being worked out. Returns false if the key
/// was already taken, which means this was asked before and is being answered, or has been.
pub fn hold(engine: &mut Engine<'_>, key: &str, person: &Actor, to: &str) -> bool {
    engine
        .client
        .execute(
            "INSERT INTO sepia.teams_messages (key, person, to_user, kind, method, state) VALUES ($1, $2, $3, 'answer', 'send', 'preparing') ON CONFLICT (key) DO NOTHING",
            &[&key, &person.id, &to],
        )
        .is_ok_and(|n| n == 1)
}

/// Fills in a held message, rendered at the person's clearance now, and makes it ready to post.
pub fn fill(engine: &mut Engine<'_>, key: &str, person: &Actor, body: &Value) {
    let (level, compartments) = clearance(Some(person));
    let _ = engine.client.execute(
        "UPDATE sepia.teams_messages SET body = $2, level = $3, compartments = $4, state = 'waiting', next_attempt = now() WHERE key = $1 AND state = 'preparing'",
        &[&key, body, &level, &compartments],
    );
}

/// Notes that there was nothing to say, so the same key isn't looked at again.
pub fn nothing(engine: &mut Engine<'_>, key: &str, person: &Actor, to: &str, kind: &str) {
    let _ = engine.client.execute(
        "INSERT INTO sepia.teams_messages (key, person, to_user, kind, method, state, problem) VALUES ($1, $2, $3, $4, 'send', 'dropped', 'Nothing to say.') ON CONFLICT (key) DO NOTHING",
        &[&key, &person.id, &to, &kind],
    );
}

/// Whose sign-in a problem is: the sign-in address and the variable naming the app.
fn signing_in(cfg: &Config) -> String {
    format!("{}|{}", cfg.login_url, cfg.app_id_env)
}

/// Why signing in to the Bot Connector last failed, if it did.
pub fn sign_in_problem(cfg: &Config) -> Option<String> {
    let who = signing_in(cfg);
    SIGN_IN_PROBLEMS.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(w, _)| *w == who).map(|(_, why)| why.clone())
}

fn note_sign_in(cfg: &Config, problem: Option<String>) {
    let who = signing_in(cfg);
    let mut problems = SIGN_IN_PROBLEMS.lock().unwrap_or_else(|p| p.into_inner());
    problems.retain(|(w, _)| *w != who);
    if let Some(why) = problem {
        problems.push((who, why));
    }
}

enum Posted {
    Sent(Option<String>),
    /// It didn't go out, and can be tried again after this long.
    Again(String, Duration),
    /// Teams said no, so it didn't go out, and won't if tried again.
    Refused(String),
    /// It may have gone out.
    Unknown(String),
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into()
}

fn form_encoded(value: &str) -> String {
    value.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A token for the Bot Connector, from the one kept if it's still good, or by signing in as Sepia's app.
fn token(cfg: &Config) -> Result<String, String> {
    let (Some(app_id), Some(tenant), Some(secret)) = (cfg.app_id(), cfg.tenant(), cfg.secret()) else {
        return Err("The app id, tenant or client secret isn't set where settings say.".to_string());
    };
    // A changed secret is a different sign-in, so only a hash of it is kept, to tell.
    let who = format!("{app_id}|{tenant}|{}|{}", cfg.login_url, super::hash(&secret));
    let mut kept = TOKEN.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((for_whom, token, until)) = kept.as_ref()
        && *for_whom == who
        && Instant::now() < *until
    {
        return Ok(token.clone());
    }
    let body = format!("grant_type=client_credentials&client_id={}&client_secret={}&scope={}", form_encoded(&app_id), form_encoded(&secret), form_encoded(SCOPE));
    let url = format!("{}/{}/oauth2/v2.0/token", cfg.login_url, form_encoded(&tenant));
    // What goes wrong is said without the secret, or anything the sign-in service sends back but its error's name.
    let sent = agent().post(&url).header("Content-Type", "application/x-www-form-urlencoded").send(&body);
    let mut response = sent.map_err(|_| "Microsoft's sign-in can't be reached, so nothing was posted. It's tried again shortly.".to_string())?;
    let status = response.status().as_u16();
    let answer: Value = response.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let Some(token) = answer["access_token"].as_str().filter(|_| (200..300).contains(&status)) else {
        let code: String = answer["error"].as_str().unwrap_or("no_reason").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(60).collect();
        return Err(format!("Microsoft's sign-in refused Sepia's app ({code}). Check the app id, tenant and client secret set where Sepia runs, and that the app is registered for the Bot Framework."));
    };
    // Kept until five minutes before it ends.
    let lasts = answer["expires_in"].as_u64().unwrap_or(3600).saturating_sub(300).max(60);
    *kept = Some((who, token.to_string(), Instant::now() + Duration::from_secs(lasts)));
    Ok(token.to_string())
}

fn forget_token() {
    *TOKEN.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

/// A conversation's or a message's id, as one piece of an address.
fn segment(id: &str) -> String {
    form_encoded(id)
}

fn call(cfg: &Config, token: &str, method: &str, path: &str, body: &Value) -> Posted {
    // The token only goes to the Bot Connector, whatever settings were saved before that rule.
    if !sepia_gateway::hosts::allowed(&cfg.service_url, super::SERVICE_HOSTS) {
        return Posted::Refused("Teams' service_url isn't the Bot Connector, so nothing was posted. Remove it from Teams' settings.".to_string());
    }
    let url = format!("{}{path}", cfg.service_url);
    let request = if method == "PUT" { agent().put(&url) } else { agent().post(&url) };
    let sent = request.header("Content-Type", "application/json; charset=utf-8").header("Authorization", &format!("Bearer {token}")).send(&body.to_string());
    match sent {
        Ok(mut response) => {
            let status = response.status().as_u16();
            let wait = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
            let reply: Value = response.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            let code: String = reply["error"]["code"].as_str().unwrap_or("no_reason").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(60).collect();
            match status {
                200..=299 => Posted::Sent(reply["id"].as_str().map(str::to_string)),
                429 => Posted::Again("Teams asked Sepia to slow down.".to_string(), Duration::from_secs(wait.unwrap_or(30))),
                401 => {
                    // The token may have ended early, so the next try signs in again. Nothing was posted.
                    forget_token();
                    Posted::Again(format!("Teams didn't take Sepia's sign-in ({code})."), Duration::from_secs(30))
                }
                408 | 500..=599 => Posted::Unknown(format!("Teams answered {status}, so it may have been posted.")),
                _ => Posted::Refused(format!("Teams said {status} ({code}).")),
            }
        }
        // Nothing reached Teams, so it can be tried again.
        Err(ureq::Error::HostNotFound | ureq::Error::ConnectionFailed) => Posted::Again("Teams can't be reached.".to_string(), Duration::from_secs(30)),
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => Posted::Again("Teams can't be reached.".to_string(), Duration::from_secs(30)),
        Err(e) => Posted::Unknown(format!("The post was sent, but no answer came back ({e}), so it may have been posted.")),
    }
}

/// Opens Sepia's one-to-one chat with a Teams user, or finds the one there is. Opening it twice gives the same chat,
/// so it can always be tried again. `member` is their Bot Framework id (29:...), or their AAD object id.
fn open_chat(cfg: &Config, token: &str, member: &str) -> Result<String, Posted> {
    let (app_id, tenant) = (cfg.app_id().unwrap_or_default(), cfg.tenant().unwrap_or_default());
    let mut who = json!({ "id": member });
    if !member.contains(':') {
        who["aadObjectId"] = json!(member);
    }
    let body = json!({ "bot": { "id": format!("28:{app_id}") }, "members": [who], "channelData": { "tenant": { "id": tenant } }, "tenantId": tenant, "isGroup": false });
    match call(cfg, token, "POST", "/v3/conversations", &body) {
        Posted::Sent(Some(id)) => Ok(id),
        Posted::Sent(None) => Err(Posted::Refused("Teams opened no chat.".to_string())),
        // Opening a chat posts nothing, so whatever happened, the message can be tried again.
        Posted::Unknown(why) => Err(Posted::Again(why, Duration::from_secs(30))),
        other => Err(other),
    }
}

/// The conversation a row goes to: where it was asked to go, a shared channel, or the person's chat with Sepia, opened
/// if it isn't yet.
fn conversation_for(engine: &mut Engine<'_>, cfg: &Config, token: &str, row: &Row) -> Result<String, Posted> {
    if let Some(conversation) = &row.conversation {
        return Ok(conversation.clone());
    }
    if let Some(channel) = &row.channel {
        return Ok(channel.clone());
    }
    let Some(person) = &row.person else { return open_chat(cfg, token, &row.to) };
    let link = engine.client.query_opt("SELECT conversation, teams_user FROM sepia.teams_links WHERE person = $1 AND aad_object_id = $2 AND linked_by = person", &[person, &row.to]).ok().flatten();
    let Some(link) = link else { return Err(Posted::Refused("Its reader isn't linked to this Teams user any more.".to_string())) };
    let (conversation, teams_user): (Option<String>, Option<String>) = (link.get(0), link.get(1));
    if let Some(conversation) = conversation {
        return Ok(conversation);
    }
    let opened = open_chat(cfg, token, teams_user.as_deref().unwrap_or(&row.to))?;
    let _ = engine.client.execute("UPDATE sepia.teams_links SET conversation = $3 WHERE person = $1 AND aad_object_id = $2", &[person, &row.to, &opened]);
    Ok(opened)
}

/// Whether the person a message was rendered for may still be shown it as this Teams user, at the tenant's ceiling as
/// it is now.
fn still_for(engine: &mut Engine<'_>, cfg: &Config, person: &str, user: &str, need: &Need) -> bool {
    let linked = engine.client.query_opt("SELECT 1 FROM sepia.teams_links WHERE person = $1 AND aad_object_id = $2 AND linked_by = person", &[&person, &user]).ok().flatten().is_some();
    let Ok(actor) = actors::current(&mut engine.client, &engine.compiled.ontology, person) else { return false };
    linked && actor.kind == "person" && cfg.ceiling.cap(&actor).clearance.covers(need)
}

/// Whether a shared channel may still be shown what was rendered for it: it's still set up, and its ceiling as it is
/// now covers it.
fn still_for_channel(cfg: &Config, channel: &str, need: &Need) -> bool {
    cfg.shared(channel).is_some_and(|shared| shared.ceiling.covers(need))
}

struct Row {
    person: Option<String>,
    to: String,
    channel: Option<String>,
    conversation: Option<String>,
}

/// Posts what's waiting, and returns how many went out.
pub fn deliver(engine: &mut Engine<'_>) -> usize {
    let Some(cfg) = config(engine) else { return 0 };
    if !cfg.can_post() {
        return 0;
    }
    // A claim older than any post can take means Sepia stopped part way, so it may have gone out.
    let _ = engine.client.execute(
        "UPDATE sepia.teams_messages SET state = 'unknown', problem = 'Sepia stopped while posting this, so it may have gone out. It isn''t posted again.'
         WHERE state = 'sending' AND next_attempt < now() - interval '2 minutes'",
        &[],
    );
    let waiting = engine.client.query_opt("SELECT 1 FROM sepia.teams_messages WHERE state = 'waiting' AND next_attempt <= now() LIMIT 1", &[]).ok().flatten().is_some();
    if !waiting {
        return 0;
    }
    // Without a token nothing can go, and nothing is claimed, so every message waits for the next round.
    let token = match token(&cfg) {
        Ok(token) => {
            note_sign_in(&cfg, None);
            token
        }
        Err(why) => {
            note_sign_in(&cfg, Some(why));
            return 0;
        }
    };
    let mut sent = 0;
    for _ in 0..MOST_PER_ROUND {
        let claimed = engine.client.query_opt(
            "UPDATE sepia.teams_messages SET state = 'sending', attempts = attempts + 1, next_attempt = now()
             WHERE id = (SELECT id FROM sepia.teams_messages WHERE state = 'waiting' AND next_attempt <= now() ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED)
             RETURNING id, person, to_user, channel, conversation, replaces, method, body, level, compartments, attempts",
            &[],
        );
        let Ok(Some(r)) = claimed else { break };
        let id: i64 = r.get(0);
        let row = Row { person: r.get(1), to: r.get(2), channel: r.get(3), conversation: r.get(4) };
        let (replaces, method, body, level, compartments, attempts): (Option<String>, String, Option<Value>, i32, Vec<String>, i32) = (r.get(5), r.get(6), r.get(7), r.get(8), r.get(9), r.get(10));
        let need = Need { level: level.max(0) as usize, compartments: compartments.iter().cloned().collect() };
        let finish = |engine: &mut Engine<'_>, state: &str, problem: Option<&str>, activity: Option<&str>| {
            let _ = engine.client.execute(
                "UPDATE sepia.teams_messages SET state = $2, problem = $3, activity = $4, sent_at = CASE WHEN $2 = 'sent' THEN now() END WHERE id = $1",
                &[&id, &state, &problem, &activity],
            );
        };
        let Some(body) = body else {
            finish(engine, "dropped", Some("There was nothing to post."), None);
            continue;
        };
        if let Some(person) = &row.person
            && !still_for(engine, &cfg, person, &row.to, &need)
        {
            finish(engine, "dropped", Some("Its reader isn't linked to this Teams user any more, or may no longer read it here."), None);
            continue;
        }
        if let Some(channel) = &row.channel
            && !still_for_channel(&cfg, channel, &need)
        {
            finish(engine, "dropped", Some("Its channel isn't set up any more, or its ceiling is now below what it shows."), None);
            continue;
        }
        if row.person.is_none() && row.channel.is_none() && level > 0 {
            finish(engine, "dropped", Some("It was read for nobody, so it isn't posted."), None);
            continue;
        }
        let posted = match conversation_for(engine, &cfg, &token, &row) {
            Err(why) => why,
            Ok(conversation) => match (method.as_str(), &replaces) {
                ("update", Some(replaces)) => match call(&cfg, &token, "PUT", &format!("/v3/conversations/{}/activities/{}", segment(&conversation), segment(replaces)), &body) {
                    Posted::Sent(_) => Posted::Sent(Some(replaces.clone())),
                    other => other,
                },
                _ => call(&cfg, &token, "POST", &format!("/v3/conversations/{}/activities", segment(&conversation)), &body),
            },
        };
        match posted {
            Posted::Sent(activity) => {
                finish(engine, "sent", None, activity.as_deref());
                sent += 1;
            }
            Posted::Refused(why) => finish(engine, "failed", Some(&why), None),
            Posted::Unknown(why) => finish(engine, "unknown", Some(&why), None),
            Posted::Again(why, _) if attempts >= MOST_ATTEMPTS => finish(engine, "failed", Some(&format!("{why} It was tried {attempts} times.")), None),
            Posted::Again(why, wait) => {
                let _ = engine.client.execute(
                    "UPDATE sepia.teams_messages SET state = 'waiting', problem = $2, next_attempt = now() + make_interval(secs => $3) WHERE id = $1",
                    &[&id, &why, &(wait.as_secs_f64())],
                );
            }
        }
    }
    sent
}
