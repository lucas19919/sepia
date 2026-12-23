//! Slack: the first carrier of Sepia's channels (`channels`), for work, the one queue, decisions and
//! the copilot where people already are. See docs/slack.md for how a firm sets it up.
//!
//! - **Linking.** A firm names, in settings, the environment variables holding its bot token and signing secret, never
//!   the values, and only variables named `SEPIA_KEY_*` are read (`sepia_gateway::keys`). The token only goes to
//!   Slack's own API, `https://slack.com/api`, or to a local fake where `SEPIA_ALLOW_LOCAL_SERVICES=1` is set. Each
//!   person links their Slack user to their Sepia account with a one-time code from the app. A manager may ask for a
//!   link for someone, which waits until that person confirms it with a code. An unlinked Slack user gets nothing but
//!   how to link.
//! - **Ceilings.** The workspace has a ceiling, a level and its compartments, because what's posted leaves Sepia for
//!   Slack's servers. Everything for a person is read as them, capped at it. A shared channel set up in settings has a
//!   ceiling of its own, never above the workspace's, and what's posted there is read as the channel itself, at its
//!   ceiling. So nothing above either is posted, even to someone cleared for it.
//! - **Notify.** New work for a person or their team, work near due (or a daily digest instead), and a decision
//!   waiting for them come as a direct message. Work past its due time, mentions, watches and agents' questions are
//!   pings (`crate::pings`), which reach each person where and as often as they chose, through this carrier. A decision comes as its decision view: what changes, before
//!   and after, and its cited why. A shared channel gets new work for its team, and decisions waiting, if set to.
//! - **Act.** Buttons take work, mark it waiting, approve or decline, one at a time or a batch of alike decisions,
//!   and open a decision, a piece of work or the queue. They arrive signed, and run as the linked person, capped at the
//!   workspace's ceiling, through the same tools, approvals and audit as anything else. Approving from Slack counts as
//!   that person's eyes only if the firm turned it on. A message in a shared channel is shown again as the channel
//!   reads it, never as whoever pressed; what came of a press goes to them alone.
//! - **Answer.** An agent's question comes with a place to type and a Send answer button, and a reply in its thread
//!   answers it too. Either way the question is found by the key of the message answered, and only the person it was
//!   sent to, linked as the same Slack user, can answer it.
//! - **Ask.** `/sepia QUESTION`, a direct message or a mention asks the copilot as the linked person, capped at the
//!   workspace's ceiling. `/sepia queue` shows their one queue. The answer goes to them alone, by direct message,
//!   never into a channel others read.
//!
//! Everything posted goes through `sepia.slack_messages`, whose keys are unique, so a retried notice or a retried
//! request never posts twice. A post that may have gone out is never tried again (see `send`).

pub(crate) mod render;
mod send;

use crate::actors::{self, Actor};
use crate::channels::common::{self, CarrierTables, ChannelRef, asks_for_queue, hash, header, hex, new_code, now, refused};
use crate::channels::posts;
use crate::channels::{self, Ceiling, Post, Press, Reader, Setup};
use crate::engine::Engine;
use crate::manager::may_manage;
use sepia_gateway::{hosts, keys};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};

pub use send::deliver;

/// How long a request's timestamp is good for, as Slack recommends.
const FRESH_SECONDS: i64 = 300;
/// The only host Sepia sends Slack's token to.
pub const HOSTS: &[&str] = &["slack.com"];
pub(crate) const DEFAULT_API: &str = "https://slack.com/api";
const LONGEST_BODY: u64 = 1024 * 1024;
/// How long a code for linking yourself lasts.
const CODE_MINUTES: i32 = 15;
const TABLES: CarrierTables = CarrierTables { carrier: "slack", links_table: "sepia.slack_links", user_col: "slack_user", messages_table: "sepia.slack_messages", cursor_key: "slack_cursor" };

/// A shared channel Sepia posts to, as settings set it up.
#[derive(Debug, Clone)]
pub struct Shared {
    /// Slack's id for it, such as C012AB3CD.
    pub id: String,
    /// What people call it, such as #buyers, for settings.
    pub name: String,
    /// Its ceiling, already under the workspace's.
    pub ceiling: Ceiling,
    /// The team whose new work it gets, if any.
    pub team: Option<String>,
    /// Whether it gets decisions waiting.
    pub decisions: bool,
}

/// How a firm's Slack is set up. The tokens and secret are only named, by the variables that hold them, or by the slots
/// they're sealed in when pasted in Settings (`sepia_gateway::keys`), which the variables win over.
#[derive(Debug, Clone)]
pub struct Config {
    pub bot_token_env: String,
    /// Only for Slack sending requests to Sepia's address. With an app token, Socket Mode needs none.
    pub signing_secret_env: Option<String>,
    /// The app-level token Socket Mode connects with, so Slack needs no public address for Sepia (`socket`).
    pub app_token_env: Option<String>,
    /// The keys pasted in Settings, opened from their seals for Slack alone as this was read. They never print.
    sealed: SealedKeys,
    /// Sepia's own address, for links in messages.
    pub app_url: String,
    /// Slack's Web API, which tests point at a local fake.
    pub api_url: String,
    /// The one workspace that may talk to Sepia, if named.
    pub team: Option<String>,
    /// Whether approving from Slack counts as the person's eyes. Off unless the firm turns it on.
    pub approve_from_slack: bool,
    /// How close to its due date work counts as near due.
    pub near_due_hours: i64,
    /// The hour, in UTC, after which a day's digest goes out.
    pub digest_hour: i64,
    /// The workspace's ceiling. Until one is set, it's the lowest level with no compartments.
    pub ceiling: Ceiling,
    pub ceiling_set: bool,
    pub channels: Vec<Shared>,
}

/// Slack's keys as sealed in Settings, each for Slack alone.
#[derive(Debug, Clone, Default)]
struct SealedKeys {
    bot_token: Option<keys::Opened>,
    signing_secret: Option<keys::Opened>,
    app_token: Option<keys::Opened>,
}

/// What Slack's sealed keys open for.
pub const USE: &str = "slack";

/// A key's value: its variable where Sepia runs, which wins, or what was sealed for it.
fn either(name: &str, sealed: &Option<keys::Opened>) -> Option<String> {
    keys::value(name).or_else(|| sealed.as_ref().map(|o| o.0.clone()))
}

impl Config {
    /// A shared channel, if it's set up.
    pub fn shared(&self, channel: &str) -> Option<&Shared> {
        self.channels.iter().find(|c| c.id == channel)
    }

    /// The app-level token for Socket Mode, only while the API is Slack's own.
    pub(crate) fn app_token(&self) -> Option<String> {
        if !hosts::allowed(&self.api_url, HOSTS) {
            return None;
        }
        either(self.app_token_env.as_deref()?, &self.sealed.app_token)
    }

    fn setup(&self) -> Setup<'_> {
        Setup { through: "slack", app_url: &self.app_url, decide_here: self.approve_from_slack }
    }

    /// The bot token, read only from a variable named `SEPIA_KEY_*`, and only while the API is Slack's own, so it's
    /// never sent anywhere else, whatever was saved before.
    fn token(&self) -> Option<String> {
        if !hosts::allowed(&self.api_url, HOSTS) {
            return None;
        }
        either(&self.bot_token_env, &self.sealed.bot_token)
    }

    /// Whether Sepia can post here: its token is where settings say.
    pub fn can_post(&self) -> bool {
        self.token().is_some()
    }

    /// The signing secret, read only from a variable named `SEPIA_KEY_*`, so a manager can't name one whose value
    /// they know and sign requests themselves.
    fn secret(&self) -> Option<String> {
        either(self.signing_secret_env.as_deref()?, &self.sealed.signing_secret)
    }
}

/// Slack as a carrier of pings: who's linked, posting once by key, and its ceiling.
impl channels::Carrier for Config {
    fn shape(&self) -> Setup<'_> {
        self.setup()
    }

    fn ceiling(&self) -> &Ceiling {
        &self.ceiling
    }

    fn address(&self, engine: &mut Engine<'_>, person: &str) -> Option<String> {
        engine.client.query_opt("SELECT slack_user FROM sepia.slack_links WHERE person = $1 AND linked_by = person", &[&person]).ok().flatten().map(|r| r.get(0))
    }

    fn queue(&self, engine: &mut Engine<'_>, key: &str, reader: &Actor, to: &str, kind: &str, post: &Post) -> bool {
        queue_post(engine, key, Some(&Reader::Person(reader)), to, kind, post)
    }

    fn queued(&self, engine: &mut Engine<'_>, key: &str) -> bool {
        common::exists(engine, TABLES, key)
    }

    fn digest_hour(&self) -> i64 {
        self.digest_hour
    }

    fn deliver(&self, engine: &mut Engine<'_>) -> usize {
        deliver(engine)
    }
}

/// The question a message Sepia sent this Slack user asked, found by the message's own key.
fn question_sent(engine: &mut Engine<'_>, user: &str, ts: &str) -> Option<i64> {
    if ts.is_empty() {
        return None;
    }
    let row = engine.client.query_opt("SELECT key FROM sepia.slack_messages WHERE ts = $1 AND slack_user = $2 AND kind = 'question' AND state = 'sent'", &[&ts, &user]).ok().flatten()?;
    channels::question_of(&row.get::<_, String>(0))
}

/// A reply in the thread of a question Sepia asked: the person's answer, sent as them. Returns false if the thread
/// isn't a question's, so the reply is read as anything else said to Sepia.
fn replied(engine: &mut Engine<'_>, cfg: &Config, team: &str, user: &str, thread: &str, text: &str, key: &str) -> bool {
    let Some(question) = question_sent(engine, user, thread) else { return false };
    let Some(person) = linked_person(engine, team, user) else {
        queue_text(engine, &format!("how-{key}"), user, None, "how_to_link", HOW_TO_LINK);
        return true;
    };
    let reader = cfg.ceiling.cap(&person);
    let setup = cfg.setup();
    let outcome = channels::answer(engine, &setup, &reader, question, text);
    // The question is shown again as it now stands, with the answer, where it was asked.
    if let Some(post) = posts::question(engine, &setup, &reader, question) {
        let mut body = render::encode(user, &post);
        body["ts"] = json!(thread);
        send::queue(engine, &format!("answered-{key}"), Some(&Reader::Person(&reader)), user, "outcome", "chat.update", &body);
    }
    queue_text(engine, &format!("reply-{key}"), user, Some(&reader), "outcome", &outcome);
    true
}

/// Slack as set up in settings, if it is. A ceiling the model doesn't have any more counts as the lowest, and a
/// channel whose ceiling can't be read isn't posted to.
pub fn config(engine: &mut Engine<'_>) -> Option<Config> {
    let row = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'slack'", &[]).ok().flatten()?;
    let v: Value = row.get(0);
    let ontology = &engine.compiled.ontology;
    let parsed = Ceiling::parse(ontology, &v["ceiling"]).ok();
    let ceiling = parsed.clone().unwrap_or_else(Ceiling::lowest);
    let channels = v["channels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(Shared {
                id: c["id"].as_str()?.to_string(),
                name: c["name"].as_str().unwrap_or_default().to_string(),
                ceiling: Ceiling::parse(ontology, &c["ceiling"]).ok()?.meet(&ceiling),
                team: c["team"].as_str().filter(|t| !t.is_empty()).map(str::to_string),
                decisions: c["decisions"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    let bot_token_env = v["bot_token_env"].as_str()?.to_string();
    let signing_secret_env = v["signing_secret_env"].as_str().filter(|n| !n.is_empty()).map(str::to_string);
    let app_token_env = v["app_token_env"].as_str().filter(|n| !n.is_empty()).map(str::to_string);
    let mut open = |name: Option<&str>| name.and_then(|n| keys::open_sealed(&mut engine.client, n, USE)).map(keys::Opened);
    let sealed = SealedKeys { bot_token: open(Some(&bot_token_env)), signing_secret: open(signing_secret_env.as_deref()), app_token: open(app_token_env.as_deref()) };
    Some(Config {
        bot_token_env,
        signing_secret_env,
        app_token_env,
        sealed,
        app_url: v["app_url"].as_str()?.trim_end_matches('/').to_string(),
        api_url: v["api_url"].as_str().unwrap_or(DEFAULT_API).trim_end_matches('/').to_string(),
        team: v["team"].as_str().filter(|t| !t.is_empty()).map(str::to_string),
        approve_from_slack: v["approve_from_slack"].as_bool().unwrap_or(false),
        near_due_hours: v["near_due_hours"].as_i64().unwrap_or(24),
        digest_hour: v["digest_hour"].as_i64().unwrap_or(7),
        ceiling_set: parsed.is_some(),
        ceiling,
        channels,
    })
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.iter().map(|b| b ^ byte).collect::<Vec<u8>>();
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(message).finalize();
    Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize().into()
}

/// Whether a request is Slack's: signed with the firm's secret over its timestamp and body, and recent, so an old
/// request can't be sent again.
pub fn signed_by_slack(secret: &str, timestamp: &str, body: &str, signature: &str, now: i64) -> bool {
    let Ok(at) = timestamp.trim().parse::<i64>() else { return false };
    if (now - at).abs() > FRESH_SECONDS {
        return false;
    }
    let expected = format!("v0={}", hex(&hmac_sha256(secret.as_bytes(), format!("v0:{timestamp}:{body}").as_bytes())));
    // Compared in full whatever differs first, so the time taken says nothing.
    expected.len() == signature.len() && expected.bytes().zip(signature.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// A form body, as Slack sends commands and button presses.
fn form(body: &str) -> serde_json::Map<String, Value> {
    let decode = |part: &str| {
        let bytes = part.replace('+', " ");
        let bytes = bytes.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            let hexval = |b: u8| (b as char).to_digit(16);
            match (bytes[i], bytes.get(i + 1).copied().and_then(hexval), bytes.get(i + 2).copied().and_then(hexval)) {
                (b'%', Some(h), Some(l)) => {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                }
                (b, _, _) => {
                    out.push(b);
                    i += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    body.split('&').filter_map(|pair| pair.split_once('=')).map(|(k, v)| (decode(k), json!(decode(v)))).collect()
}

// Linking

/// The person a Slack user is linked to, as their account stands now. A disabled account, or one that isn't a
/// person, is as good as unlinked.
/// Only a link the person made themselves, with a code, counts: one someone else made before links waited for a code
/// is as good as unlinked, everywhere Sepia acts as them or posts to them.
pub fn linked_person(engine: &mut Engine<'_>, team: &str, user: &str) -> Option<Actor> {
    let row = engine
        .client
        .query_opt("SELECT person FROM sepia.slack_links WHERE slack_user = $2 AND (slack_team = $1 OR slack_team = '') AND linked_by = person", &[&team, &user])
        .ok()
        .flatten()?;
    let person: String = row.get(0);
    let actor = actors::current(&mut engine.client, &engine.compiled.ontology, &person).ok()?;
    (actor.kind == "person").then_some(actor)
}

fn set_link(engine: &mut Engine<'_>, person: &str, team: &str, user: &str, by: &str) -> Result<(), String> {
    let mut txn = engine.client.transaction().map_err(|e| e.to_string())?;
    txn.execute("DELETE FROM sepia.slack_links WHERE person = $1 OR (slack_user = $3 AND slack_team IN ($2, ''))", &[&person, &team, &user]).map_err(|e| e.to_string())?;
    txn.execute("INSERT INTO sepia.slack_links (person, slack_team, slack_user, linked_by) VALUES ($1, $2, $3, $4)", &[&person, &team, &user, &by]).map_err(|e| e.to_string())?;
    txn.commit().map_err(|e| e.to_string())
}

/// Links whoever sent a code from Slack to the person the code was made for. A code works once.
fn link_with_code(engine: &mut Engine<'_>, team: &str, user: &str, code: &str) -> Result<String, String> {
    let wrong = "That code doesn't work. Codes last 15 minutes and work once. Make a new one in Sepia, under Settings, Slack.";
    let code = code.trim().to_uppercase();
    if code.is_empty() {
        return Err(wrong.to_string());
    }
    let row = engine
        .client
        .query_opt("DELETE FROM sepia.slack_codes WHERE code_hash = $1 RETURNING person, ends_at > now()", &[&hash(&code)])
        .map_err(|e| e.to_string())?;
    let Some((person, true)) = row.map(|r| (r.get::<_, String>(0), r.get::<_, bool>(1))) else {
        channels::audit_line(engine, "slack", None, "link_with_code", &json!({ "slack_user": user, "slack_team": team }), "refused");
        return Err(wrong.to_string());
    };
    set_link(engine, &person, team, user, &person)?;
    channels::linked_with_code(engine, "slack", &person, user);
    Ok(person)
}

const HOW_TO_LINK: &str = "This Slack account isn't linked to Sepia, so Sepia shows you nothing here. To link it, sign in to Sepia, open Settings, then Slack, make a code, and send `/sepia link CODE` here, or message me `link CODE`.";

// Settings

/// Puts a look or a change on the record, as settings do.
fn audit(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value, outcome: &str) -> bool {
    common::audit(engine, "slack", actor, what, args, outcome)
}


/// What Slack's settings show: for anyone, whether it's set up and whether they're linked; for someone who may
/// manage, how it's set up, who's linked, and how sending is going.
pub fn read(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Slack is linked to people.");
    }
    let manager = may_manage(engine, actor);
    if !audit(engine, actor, "read", &json!({}), "ok") {
        return refused("failed", "This couldn't be put on the record, so it isn't shown.");
    }
    let cfg = config(engine);
    let mine = engine.client.query_opt("SELECT slack_user, slack_team, digest FROM sepia.slack_links WHERE person = $1 AND linked_by = person", &[&actor.id]).ok().flatten();
    let ontology = &engine.compiled.ontology;
    let mut out = json!({
        "configured": cfg.is_some(),
        "approve_from_slack": cfg.as_ref().is_some_and(|c| c.approve_from_slack),
        "me": mine.map(|r| json!({ "slack_user": r.get::<_, String>(0), "slack_team": r.get::<_, String>(1), "digest": r.get::<_, bool>(2) })),
        // A link someone asked for, waiting for this person's code.
        "asked": channels::asked_of(engine, "slack", &actor.id),
        "may_manage": manager,
        // What may be posted, so everyone knows Slack may show them less than Sepia does.
        "ceiling": cfg.as_ref().map(|c| c.ceiling.to_json(ontology)),
        "ceiling_is_set": cfg.as_ref().is_some_and(|c| c.ceiling_set),
    });
    if manager {
        out["levels"] = json!(ontology.levels);
        out["compartments"] = json!(ontology.compartments);
        out["setup"] = json!(cfg.as_ref().map(|c| json!({
            "bot_token_env": c.bot_token_env, "token_is_set": c.token().is_some(),
            "signing_secret_env": c.signing_secret_env, "secret_is_set": c.secret().is_some(),
            "app_token_env": c.app_token_env, "app_token_is_set": c.app_token().is_some(),
            "app_url": c.app_url, "api_url": c.api_url, "team": c.team, "approve_from_slack": c.approve_from_slack,
            "near_due_hours": c.near_due_hours, "digest_hour": c.digest_hour,
        })));
        out["channels"] = json!(cfg.as_ref().map(|c| c.channels.iter().map(|ch| json!({
            "id": ch.id, "name": ch.name, "ceiling": ch.ceiling.to_json(ontology), "team": ch.team, "decisions": ch.decisions,
        })).collect::<Vec<_>>()).unwrap_or_default());
        let links = engine.client.query("SELECT person, slack_user, slack_team, digest, linked_by, linked_at::text FROM sepia.slack_links ORDER BY person", &[]).unwrap_or_default();
        out["links"] = json!(links
            .iter()
            .map(|r| json!({ "person": r.get::<_, String>(0), "slack_user": r.get::<_, String>(1), "slack_team": r.get::<_, String>(2), "digest": r.get::<_, bool>(3), "linked_by": r.get::<_, String>(4), "linked_at": r.get::<_, String>(5) }))
            .collect::<Vec<_>>());
        out["asks"] = json!(channels::asks(engine, "slack"));
        let counts = engine.client.query("SELECT state, count(*) FROM sepia.slack_messages GROUP BY state", &[]).unwrap_or_default();
        out["messages"] = Value::Object(counts.iter().map(|r| (r.get::<_, String>(0), json!(r.get::<_, i64>(1)))).collect());
    }
    out
}

/// One change. `do` says which. Anyone: `code` (to link themselves from Slack), `unlink`, `digest`. Someone who may
/// manage: `set_config` (only the fields given change, and `null` removes Slack), `link` (asks for a link, which waits
/// for the person's code) and `unlink` for a person, `set_channel` (a shared channel, its ceiling and what it gets) and
/// `remove_channel`.
pub fn change(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Slack is linked to people.");
    }
    let what = body["do"].as_str().unwrap_or_default().to_string();
    let for_managers = matches!(what.as_str(), "set_config" | "link" | "set_channel" | "remove_channel") || (what == "unlink" && body["person"].as_str().is_some_and(|p| p != actor.id));
    let recorded = channels::on_the_record(body, "slack", &["bot_token_env", "signing_secret_env", "app_token_env"]);
    if for_managers && !may_manage(engine, actor) {
        audit(engine, actor, &what, &recorded, "refused");
        return refused("not_a_manager", "Setting up Slack, and asking to link someone else, are for people who may manage.");
    }
    if !audit(engine, actor, &what, &recorded, "ok") {
        return refused("failed", "This couldn't be put on the record, so it wasn't done.");
    }
    let done: Result<Value, String> = match what.as_str() {
        "code" => (|| {
            let code = new_code()?;
            engine.client.execute("DELETE FROM sepia.slack_codes WHERE person = $1 OR ends_at < now()", &[&actor.id]).map_err(|e| e.to_string())?;
            engine
                .client
                .execute(&format!("INSERT INTO sepia.slack_codes (code_hash, person, ends_at) VALUES ($1, $2, now() + interval '{CODE_MINUTES} minutes')"), &[&hash(&code), &actor.id])
                .map_err(|e| e.to_string())?;
            Ok(json!({ "code": code, "minutes": CODE_MINUTES, "send": format!("/sepia link {code}") }))
        })(),
        "digest" => {
            let on = body["on"].as_bool().unwrap_or(false);
            match engine.client.execute("UPDATE sepia.slack_links SET digest = $2 WHERE person = $1", &[&actor.id, &on]) {
                Ok(1) => Ok(json!({ "digest": on })),
                Ok(_) => Err("Link your Slack account first.".to_string()),
                Err(e) => Err(e.to_string()),
            }
        }
        "unlink" => {
            let person = body["person"].as_str().unwrap_or(&actor.id).to_string();
            channels::drop_ask(engine, "slack", &person);
            engine.client.execute("DELETE FROM sepia.slack_links WHERE person = $1", &[&person]).map(|n| json!({ "unlinked": person, "found": n > 0 })).map_err(|e| e.to_string())
        }
        "link" => (|| {
            let person = body["person"].as_str().unwrap_or_default();
            let user = body["slack_user"].as_str().map(str::trim).unwrap_or_default();
            let team = body["slack_team"].as_str().map(str::trim).unwrap_or_default();
            if user.is_empty() || !user.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err("A Slack user id is letters and digits, such as U012AB3CD. It's under the person's profile, More, Copy member ID.".to_string());
            }
            let is_person = engine.client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person'", &[&person]).map_err(|e| e.to_string())?.is_some();
            if !is_person {
                return Err(format!("There's no person called `{person}`."));
            }
            // Asked, not linked: the person confirms it with a code from that account.
            channels::ask_to_link(engine, "slack", person, user, team, &actor.id)
        })(),
        "set_config" => set_config(engine, &body["slack"]),
        "set_channel" => set_channel(engine, &body["channel"]),
        "remove_channel" => remove_channel(engine, body["id"].as_str().unwrap_or_default()),
        _ => Err("That isn't a change Slack's settings make.".to_string()),
    };
    done.unwrap_or_else(|why| refused("refused", why))
}

pub(crate) fn set_config(engine: &mut Engine<'_>, given: &Value) -> Result<Value, String> {
    if given.is_null() {
        engine.client.execute("DELETE FROM sepia.settings WHERE key = 'slack'", &[]).map_err(|e| e.to_string())?;
        return Ok(json!({ "slack": null }));
    }
    let Some(given) = given.as_object() else { return Err("Give `slack` as an object, or null to remove it.".to_string()) };
    let stored = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'slack'", &[]).map_err(|e| e.to_string())?.map(|r| r.get::<_, Value>(0)).unwrap_or_else(|| json!({}));
    let mut merged = stored.as_object().cloned().unwrap_or_default();
    for (k, v) in given {
        if !["bot_token_env", "signing_secret_env", "app_token_env", "app_url", "found", "api_url", "team", "approve_from_slack", "near_due_hours", "digest_hour", "ceiling"].contains(&k.as_str()) {
            return Err(format!("`{k}` isn't part of Slack's setup. Shared channels are set with `set_channel`."));
        }
        let v = if let Value::String(s) = v { json!(s.trim()) } else { v.clone() };
        merged.insert(k.clone(), v);
    }
    let text = |k: &str| merged.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    if !keys::may_read(&text("bot_token_env")) {
        return Err(keys::why_not("bot_token_env", "SEPIA_KEY_SLACK_BOT_TOKEN"));
    }
    // Slack reaches Sepia one of two ways: by Socket Mode, with an app token, or at Sepia's address, signed.
    for (k, example) in [("signing_secret_env", "SEPIA_KEY_SLACK_SIGNING_SECRET"), ("app_token_env", "SEPIA_KEY_SLACK_APP_TOKEN")] {
        if !text(k).is_empty() && !keys::may_read(&text(k)) {
            return Err(keys::why_not(k, example));
        }
    }
    if text("signing_secret_env").is_empty() && text("app_token_env").is_empty() {
        return Err("Give Slack's app token, for Socket Mode, or its signing secret, for requests to Sepia's address.".to_string());
    }
    let app_url = text("app_url");
    if !channels::sepia_address(&app_url) || app_url.contains(['|', '<', '>', ' ']) {
        return Err("`app_url` is Sepia's own address, with https unless it's on this machine.".to_string());
    }
    if merged.get("api_url").is_some_and(|u| !u.is_null()) && !hosts::allowed(&text("api_url"), HOSTS) {
        return Err(hosts::why_not("api_url", "Slack's Web API", DEFAULT_API));
    }
    if merged.get("approve_from_slack").is_some_and(|v| !v.is_boolean()) {
        return Err("`approve_from_slack` is true or false.".to_string());
    }
    if merged.get("near_due_hours").is_some_and(|v| !v.as_i64().is_some_and(|h| (1..=24 * 14).contains(&h))) {
        return Err("`near_due_hours` is from 1 to 336.".to_string());
    }
    if merged.get("digest_hour").is_some_and(|v| !v.as_i64().is_some_and(|h| (0..24).contains(&h))) {
        return Err("`digest_hour` is an hour of the day in UTC, from 0 to 23.".to_string());
    }
    // The workspace's ceiling is what may leave Sepia for Slack, so Slack isn't set up without one.
    let ceiling = Ceiling::parse(&engine.compiled.ontology, merged.get("ceiling").unwrap_or(&Value::Null))
        .map_err(|why| format!("Give the workspace a `ceiling`: the highest level and the compartments that may be posted to Slack. {why}"))?;
    merged.insert("ceiling".to_string(), ceiling.to_json(&engine.compiled.ontology));
    let value = Value::Object(merged);
    engine
        .client
        .execute("INSERT INTO sepia.settings (key, value) VALUES ('slack', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&value])
        .map_err(|e| e.to_string())?;
    Ok(json!({ "slack": value }))
}

/// Adds a shared channel, or changes one: its id, its name, its ceiling, which can't be above the workspace's, the
/// team whose new work it gets, and whether it gets decisions waiting.
pub(crate) fn set_channel(engine: &mut Engine<'_>, given: &Value) -> Result<Value, String> {
    let Some(cfg) = config(engine) else { return Err("Set Slack up first.".to_string()) };
    let id = given["id"].as_str().map(str::trim).unwrap_or_default().to_string();
    if id.len() < 2 || id.len() > 32 || !id.starts_with(['C', 'G']) || !id.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
        return Err("A channel's id is letters and digits starting with C, such as C012AB3CD. In Slack it's at the bottom of the channel's details.".to_string());
    }
    let name = given["name"].as_str().map(str::trim).unwrap_or_default().to_string();
    if name.chars().count() > 80 {
        return Err("A channel's name is at most 80 characters.".to_string());
    }
    let ontology = &engine.compiled.ontology;
    let ceiling = Ceiling::parse(ontology, &given["ceiling"]).map_err(|why| format!("Give the channel a `ceiling`: what everyone in it may be shown. {why}"))?;
    if !ceiling.within(&cfg.ceiling) {
        return Err(format!(
            "A channel's ceiling can't be above the workspace's, which is {} with {}. Lower the channel's, or raise the workspace's first.",
            ontology.levels.get(cfg.ceiling.level).cloned().unwrap_or_default(),
            if cfg.ceiling.compartments.is_empty() { "no compartments".to_string() } else { cfg.ceiling.compartments.iter().cloned().collect::<Vec<_>>().join(", ") },
        ));
    }
    let team = given["team"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    if let Some(team) = &team {
        let found = engine.client.query_opt("SELECT 1 FROM sepia.teams WHERE id = $1", &[team]).map_err(|e| e.to_string())?.is_some();
        if !found {
            return Err(format!("There's no team called `{team}`."));
        }
    }
    let decisions = match &given["decisions"] {
        Value::Null => false,
        Value::Bool(b) => *b,
        _ => return Err("`decisions` is true or false.".to_string()),
    };
    let channel = json!({ "id": id, "name": name, "ceiling": ceiling.to_json(ontology), "team": team, "decisions": decisions });
    let mut stored = engine.client.query_one("SELECT value FROM sepia.settings WHERE key = 'slack'", &[]).map_err(|e| e.to_string())?.get::<_, Value>(0);
    let mut channels: Vec<Value> = stored["channels"].as_array().cloned().unwrap_or_default().into_iter().filter(|c| c["id"] != json!(id)).collect();
    channels.push(channel.clone());
    stored["channels"] = json!(channels);
    engine.client.execute("UPDATE sepia.settings SET value = $1 WHERE key = 'slack'", &[&stored]).map_err(|e| e.to_string())?;
    Ok(json!({ "channel": channel }))
}

fn remove_channel(engine: &mut Engine<'_>, id: &str) -> Result<Value, String> {
    let Some(row) = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'slack'", &[]).map_err(|e| e.to_string())? else {
        return Err("Slack isn't set up.".to_string());
    };
    let mut stored: Value = row.get(0);
    let before = stored["channels"].as_array().map(Vec::len).unwrap_or(0);
    let channels: Vec<Value> = stored["channels"].as_array().cloned().unwrap_or_default().into_iter().filter(|c| c["id"] != json!(id)).collect();
    let found = channels.len() < before;
    stored["channels"] = json!(channels);
    engine.client.execute("UPDATE sepia.settings SET value = $1 WHERE key = 'slack'", &[&stored]).map_err(|e| e.to_string())?;
    Ok(json!({ "removed": id, "found": found }))
}

// What Slack sends

/// Where the answer to what Slack sent goes: back on the request it came on, or, over Socket Mode (`socket`), into the
/// acknowledgement of its envelope.
pub(crate) enum Answer<'a> {
    Http(tiny_http::Request),
    Socket(&'a mut dyn FnMut(&Value)),
}

fn respond(answer: Answer<'_>, status: u16, body: &Value) {
    match answer {
        Answer::Http(request) => {
            let response = tiny_http::Response::from_string(body.to_string())
                .with_status_code(status)
                .with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").expect("a valid header"));
            let _ = request.respond(response);
        }
        // An envelope is always acknowledged, so Slack doesn't send it again; what the answer says goes with it.
        Answer::Socket(ack) => ack(body),
    }
}

/// A request Slack can't be shown to have sent is on the record as refused, like a call with a bad token.
fn audit_refused(engine: &mut Engine<'_>, what: &str, why: &str) {
    let (version, tool, args) = (engine.compiled.version.clone(), format!("slack.{what}"), json!({ "why": why }));
    let entry = crate::audit::Entry { actor_id: "unknown", level: -1, model_version: &version, tool: &tool, args: &args, outcome: "refused", through: Some("slack"), ..Default::default() };
    let _ = engine.audit(&entry);
}

/// Holds a place for one question, for as long as it runs, as `/api/copilot` does.
struct Place<'c>(&'c AtomicUsize);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What Slack sends to `/api/slack/events`, `/api/slack/commands` and `/api/slack/interactivity`. Nothing is read
/// or done until the request is shown to be Slack's own, for this firm.
pub fn inbound(engine: &mut Engine<'_>, mut http: tiny_http::Request, which: &str, asking: &AtomicUsize, most_asking: usize) {
    let mut body = String::new();
    let read = http.as_reader().take(LONGEST_BODY + 1).read_to_string(&mut body);
    let (timestamp, signature) = (header(&http, "X-Slack-Request-Timestamp").to_string(), header(&http, "X-Slack-Signature").to_string());
    let request = Answer::Http(http);
    if read.is_err() || body.len() as u64 > LONGEST_BODY {
        return respond(request, 400, &json!({ "error": "bad_request" }));
    }
    let Some(cfg) = config(engine) else {
        return respond(request, 404, &json!({ "error": "not_found", "message": "Slack isn't set up here." }));
    };
    let Some(secret) = cfg.secret() else {
        audit_refused(engine, which, "no_secret");
        return respond(request, 503, &json!({ "error": "not_set_up", "message": "Slack's signing secret isn't set where settings say." }));
    };
    if !signed_by_slack(&secret, &timestamp, &body, &signature, now()) {
        audit_refused(engine, which, "bad_signature");
        return respond(request, 401, &json!({ "error": "not_from_slack" }));
    }
    // A request is taken once. Slack signs each one over its own timestamp, so the same signature again is someone
    // sending it again within its five minutes. Slack's own retries come with a new timestamp.
    let first = engine.client.execute("INSERT INTO sepia.slack_requests (signature) VALUES ($1) ON CONFLICT (signature) DO NOTHING", &[&hash(&signature)]).is_ok_and(|n| n == 1);
    if !first {
        audit_refused(engine, which, "replayed");
        return respond(request, 401, &json!({ "error": "seen_before" }));
    }
    match which {
        "events" => events(engine, request, &cfg, &body, asking, most_asking),
        "commands" => command(engine, request, &cfg, &form(&body), asking, most_asking),
        "interactivity" => {
            let payload = form(&body).get("payload").and_then(Value::as_str).and_then(|p| serde_json::from_str::<Value>(p).ok()).unwrap_or(Value::Null);
            interact(engine, request, &cfg, &payload)
        }
        _ => respond(request, 404, &json!({ "error": "not_found" })),
    }
}

/// One envelope from Socket Mode (`socket`), which Slack sends over the connection Sepia opened with its app token, so
/// it's Slack's own without a signature. Each is taken once, by its envelope's id, and acknowledged through `ack`.
pub(crate) fn from_socket(engine: &mut Engine<'_>, cfg: &Config, envelope: &Value, ack: &mut dyn FnMut(&Value), asking: &AtomicUsize, most_asking: usize) {
    let id = envelope["envelope_id"].as_str().unwrap_or_default();
    let kind = envelope["type"].as_str().unwrap_or_default();
    let first = !id.is_empty() && engine.client.execute("INSERT INTO sepia.slack_requests (signature) VALUES ($1) ON CONFLICT (signature) DO NOTHING", &[&hash(&format!("socket {id}"))]).is_ok_and(|n| n == 1);
    if !first {
        if !id.is_empty() {
            audit_refused(engine, kind, "replayed");
        }
        return ack(&json!({}));
    }
    let payload = &envelope["payload"];
    let request = Answer::Socket(ack);
    match kind {
        "events_api" => event(engine, request, cfg, payload, asking, most_asking),
        "slash_commands" => command(engine, request, cfg, &payload.as_object().cloned().unwrap_or_default(), asking, most_asking),
        "interactive" => interact(engine, request, cfg, payload),
        _ => respond(request, 200, &json!({})),
    }
}

fn wrong_team(cfg: &Config, team: &str) -> bool {
    cfg.team.as_deref().is_some_and(|t| t != team)
}

/// A post to someone or somewhere, through the send-once table.
fn queue_post(engine: &mut Engine<'_>, key: &str, reader: Option<&Reader<'_>>, to: &str, kind: &str, post: &Post) -> bool {
    send::queue(engine, key, reader, to, kind, "chat.postMessage", &render::encode(to, post))
}

/// A direct message of Sepia's own words. `person` is whom it's for, when it's for someone linked; text that shows
/// nothing from Sepia, such as how to link, can go to anyone.
fn queue_text(engine: &mut Engine<'_>, key: &str, user: &str, person: Option<&Actor>, kind: &str, text: &str) {
    let reader = person.map(Reader::Person);
    queue_post(engine, key, reader.as_ref(), user, kind, &Post::text(kind, text));
}

fn events(engine: &mut Engine<'_>, request: Answer<'_>, cfg: &Config, body: &str, asking: &AtomicUsize, most_asking: usize) {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return respond(request, 400, &json!({ "error": "bad_request" })) };
    if v["type"] == "url_verification" {
        return respond(request, 200, &json!({ "challenge": v["challenge"] }));
    }
    event(engine, request, cfg, &v, asking, most_asking);
}

/// One event: a direct message or a mention, or a reply in a question's thread.
fn event(engine: &mut Engine<'_>, request: Answer<'_>, cfg: &Config, v: &Value, asking: &AtomicUsize, most_asking: usize) {
    let event = &v["event"];
    let (team, event_id) = (v["team_id"].as_str().unwrap_or_default().to_string(), v["event_id"].as_str().unwrap_or_default().to_string());
    let user = event["user"].as_str().unwrap_or_default().to_string();
    let is_im = event["type"] == "message" && event["channel_type"] == "im";
    // Bots, Sepia included, and edits aren't asked anything.
    let from_a_person = !user.is_empty() && event["bot_id"].is_null() && event["subtype"].is_null();
    // Slack wants an answer within 3 seconds, so it gets one before anything slow.
    respond(request, 200, &json!({}));
    if v["type"] != "event_callback" || event_id.is_empty() || !from_a_person || !(is_im || event["type"] == "app_mention") || wrong_team(cfg, &team) {
        return;
    }
    // A mention starts with the bot's own name, which isn't part of the question.
    let text = event["text"].as_str().unwrap_or_default();
    let text = if text.trim_start().starts_with("<@") { text.trim_start().split_once('>').map(|(_, rest)| rest).unwrap_or_default() } else { text }.trim().to_string();
    // A reply in a question's thread is its answer.
    if is_im
        && let Some(thread) = event["thread_ts"].as_str().filter(|t| Some(*t) != event["ts"].as_str())
        && replied(engine, cfg, &team, &user, thread, &text, &format!("event-{event_id}"))
    {
        deliver(engine);
        return;
    }
    said(engine, cfg, &team, &user, &text, &format!("event-{event_id}"), asking, most_asking);
    deliver(engine);
}

/// Someone wrote to Sepia in Slack: a code to link, the queue, or a question.
#[allow(clippy::too_many_arguments)]
fn said(engine: &mut Engine<'_>, cfg: &Config, team: &str, user: &str, text: &str, key: &str, asking: &AtomicUsize, most_asking: usize) {
    if let Some(code) = text.strip_prefix("link ").or_else(|| text.strip_prefix("Link ")) {
        let reply = match link_with_code(engine, team, user, code) {
            Ok(person) => format!("This Slack account is now linked to Sepia as {person}."),
            Err(why) => why,
        };
        let person = linked_person(engine, team, user);
        return queue_text(engine, &format!("link-{key}"), user, person.as_ref(), "link", &reply);
    }
    let Some(person) = linked_person(engine, team, user) else {
        return queue_text(engine, &format!("how-{key}"), user, None, "how_to_link", HOW_TO_LINK);
    };
    if text.is_empty() {
        return queue_text(engine, &format!("help-{key}"), user, Some(&person), "help", HELP);
    }
    if asks_for_queue(text) {
        return show_queue(engine, cfg, &person, user, &format!("queue-{key}"));
    }
    ask(engine, cfg, &person, user, text, key, asking, most_asking);
}

const HELP: &str = "Ask me anything about what you can read in Sepia, such as `/sepia which orders are late?`, or send `/sepia queue` for what waits on your choice. Answers come to you alone, as a direct message.";

/// A person's one queue, by direct message, read as them capped at the workspace's ceiling.
fn show_queue(engine: &mut Engine<'_>, cfg: &Config, person: &Actor, user: &str, key: &str) {
    let reader = cfg.ceiling.cap(person);
    let post = posts::queue(engine, &cfg.setup(), &reader).unwrap_or_else(|| Post::text("queue", "Your queue couldn't be read just now. Try again, or open Decisions in Sepia."));
    queue_post(engine, key, Some(&Reader::Person(&reader)), user, "queue", &post);
}

/// Asks the copilot as the linked person, capped at the workspace's ceiling, and posts the answer to them alone when
/// it's ready. A request Slack sends again is answered once.
#[allow(clippy::too_many_arguments)]
fn ask(engine: &mut Engine<'_>, cfg: &Config, person: &Actor, user: &str, question: &str, key: &str, asking: &AtomicUsize, most_asking: usize) {
    let reader = cfg.ceiling.cap(person);
    let answer_key = format!("answer-{key}");
    if !send::hold(engine, &answer_key, &reader, user) {
        return;
    }
    if asking.fetch_add(1, Ordering::SeqCst) >= most_asking {
        asking.fetch_sub(1, Ordering::SeqCst);
        let body = render::encode(user, &Post::text("answer", "The copilot is busy with other questions. Ask again in a minute."));
        return send::fill(engine, &answer_key, &reader, &body);
    }
    let _place = Place(asking);
    engine.set_through(Some("slack"));
    let answer = crate::reason::ask(engine, &reader, question, None);
    engine.set_through(None);
    let capped = reader.clearance.level < person.clearance.level || reader.clearance.compartments.len() < person.clearance.compartments.len();
    let note = capped.then_some("Slack may only be shown part of what you can read, so this answer may know less than Sepia does.");
    let body = render::encode(user, &posts::answer(&cfg.app_url, question, &answer, note));
    send::fill(engine, &answer_key, &reader, &body);
}

fn command(engine: &mut Engine<'_>, request: Answer<'_>, cfg: &Config, f: &serde_json::Map<String, Value>, asking: &AtomicUsize, most_asking: usize) {
    let field = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let (team, user, text, trigger) = (field("team_id"), field("user_id"), field("text").trim().to_string(), field("trigger_id"));
    let ephemeral = |text: &str| json!({ "response_type": "ephemeral", "text": text });
    if wrong_team(cfg, &team) || user.is_empty() {
        return respond(request, 200, &ephemeral("This Slack workspace isn't the one Sepia is set up for."));
    }
    if let Some(code) = text.strip_prefix("link ") {
        let reply = match link_with_code(engine, &team, &user, code) {
            Ok(person) => format!("This Slack account is now linked to Sepia as {person}."),
            Err(why) => why,
        };
        return respond(request, 200, &ephemeral(&reply));
    }
    let Some(person) = linked_person(engine, &team, &user) else {
        return respond(request, 200, &ephemeral(HOW_TO_LINK));
    };
    if text.is_empty() || text == "help" {
        return respond(request, 200, &ephemeral(HELP));
    }
    let key = if trigger.is_empty() { format!("command-{}", hash(&format!("{user}{text}{}", now()))) } else { format!("command-{trigger}") };
    if asks_for_queue(&text) {
        respond(request, 200, &ephemeral("Your queue is coming to you as a direct message."));
        show_queue(engine, cfg, &person, &user, &format!("queue-{key}"));
        deliver(engine);
        return;
    }
    respond(request, 200, &ephemeral("Asking Sepia. The answer will come to you as a direct message when it's ready."));
    ask(engine, cfg, &person, &user, &text, &key, asking, most_asking);
    deliver(engine);
}

/// Where a button was pressed: a direct message with Sepia, a shared channel Sepia posts to, or somewhere else.
enum Pressed<'c> {
    Direct,
    Shared(&'c Shared),
    Elsewhere,
}

fn pressed_in<'c>(cfg: &'c Config, channel: &str) -> Pressed<'c> {
    // Slack's direct messages are the only conversations whose ids start with D, and only the person and Sepia are in
    // one.
    if channel.starts_with('D') {
        return Pressed::Direct;
    }
    match cfg.shared(channel) {
        Some(shared) => Pressed::Shared(shared),
        None => Pressed::Elsewhere,
    }
}

/// A button pressed on one of Sepia's messages. It runs as the linked person, capped at the workspace's ceiling,
/// through the same tools and guard as the app. In a direct message, the message is then shown again as it now stands
/// for them, with what happened. In a shared channel, it's shown again as the channel reads it, and what happened goes
/// to them alone. A button that opens something sends it to them alone.
fn interact(engine: &mut Engine<'_>, request: Answer<'_>, cfg: &Config, payload: &Value) {
    let team = payload["team"]["id"].as_str().unwrap_or_default().to_string();
    let user = payload["user"]["id"].as_str().unwrap_or_default().to_string();
    let Some(action) = payload["actions"].as_array().and_then(|a| a.first()).cloned() else {
        return respond(request, 200, &json!({}));
    };
    let pressed = format!("{}-{}", payload["trigger_id"].as_str().unwrap_or_default(), action["action_ts"].as_str().unwrap_or_default());
    if payload["type"] != "block_actions" || user.is_empty() || wrong_team(cfg, &team) {
        return respond(request, 200, &json!({}));
    }
    let Some(person) = linked_person(engine, &team, &user) else {
        respond(request, 200, &json!({}));
        channels::audit_line(engine, "slack", None, "press", &json!({ "why": "not_linked", "slack_user": user, "slack_team": team, "action": action["action_id"] }), "refused");
        queue_text(engine, &format!("how-press-{pressed}"), &user, None, "how_to_link", HOW_TO_LINK);
        deliver(engine);
        return;
    };
    let Some(press) = Press::from_named(action["action_id"].as_str().unwrap_or_default(), action["value"].as_str().unwrap_or_default()) else {
        return respond(request, 200, &json!({}));
    };
    let reader = cfg.ceiling.cap(&person);
    let me = Reader::Person(&reader);
    let setup = cfg.setup();
    let key = format!("press-{pressed}");

    // Opening something sends it to whoever pressed, as they may read it here.
    if !press.changes() {
        respond(request, 200, &json!({}));
        let post = match &press {
            Press::Queue => posts::queue(engine, &setup, &reader),
            Press::Batch(key) => posts::batch(engine, &setup, &reader, key).or_else(|| Some(Post::text("batch", "Nothing in this batch waits on you any more."))),
            Press::Decision(id) => posts::decision(engine, &setup, &me, *id, false),
            Press::Work(id) => posts::work(engine, &setup, &me, *id, posts::Notice::Again),
            _ => None,
        };
        let post = post.unwrap_or_else(|| Post::text("gone", "That isn't there for you any more. It may have been decided, or you may not read it here."));
        queue_post(engine, &key, Some(&me), &user, "opened", &post);
        deliver(engine);
        return;
    }

    // An answer is for the question the pressed message asked, as its key says, and only from whom it was sent to.
    if let Press::Answer(id) = &press
        && question_sent(engine, &user, payload["container"]["message_ts"].as_str().unwrap_or_default()) != Some(*id)
    {
        respond(request, 200, &json!({}));
        queue_text(engine, &key, &user, Some(&reader), "outcome", "That answer couldn't be matched to the question it's for, so it wasn't sent. Answer it in Sepia, under All work.");
        deliver(engine);
        return;
    }
    // What it changes is done before Slack is answered, which is quick, and what's shown again after.
    let outcome = channels::press(engine, &setup, &reader, &press, note_in(payload));
    respond(request, 200, &json!({}));
    let outcome = if outcome.starts_with("Deciding from Slack is turned off") {
        format!("{outcome} {}", render_link(&cfg.app_url))
    } else {
        outcome
    };
    let (channel, ts) = (payload["container"]["channel_id"].as_str().unwrap_or(&user).to_string(), payload["container"]["message_ts"].as_str().unwrap_or_default().to_string());
    let shown = press.shown();
    match pressed_in(cfg, &channel) {
        Pressed::Direct => {
            let again = shown.as_ref().and_then(|s| posts::again(engine, &setup, &me, s, Some(&outcome)));
            match again {
                Some(post) if !ts.is_empty() => {
                    let mut body = render::encode(&channel, &post);
                    body["ts"] = json!(ts);
                    send::queue(engine, &key, Some(&me), &user, "outcome", "chat.update", &body);
                }
                Some(post) => {
                    queue_post(engine, &key, Some(&me), &user, "outcome", &post);
                }
                None => queue_text(engine, &key, &user, Some(&reader), "outcome", &outcome),
            }
        }
        Pressed::Shared(shared) => {
            // Everyone in the channel sees the message, so it's shown again as the channel reads it, never as whoever
            // pressed. What came of it is theirs alone.
            let channel_reader = shared.ceiling.reader("slack", &shared.id);
            let them = Reader::Channel(&channel_reader);
            if !ts.is_empty()
                && let Some(post) = shown.as_ref().and_then(|s| posts::again(engine, &setup, &them, s, None))
            {
                let mut body = render::encode(&shared.id, &post);
                body["ts"] = json!(ts);
                send::queue(engine, &format!("{key}-channel"), Some(&them), &shared.id, "outcome", "chat.update", &body);
            }
            queue_text(engine, &key, &user, Some(&reader), "outcome", &outcome);
        }
        Pressed::Elsewhere => queue_text(engine, &key, &user, Some(&reader), "outcome", &outcome),
    }
    deliver(engine);
}

/// Where in Sepia decisions are made, in Slack's markup, for when deciding from Slack is off.
fn render_link(app_url: &str) -> String {
    format!("Open Decisions: {}", posts::url(app_url, &["decisions"]))
}

/// The note typed beside a decision's buttons, if any.
fn note_in(payload: &Value) -> Option<String> {
    let values = payload["state"]["values"].as_object()?;
    values.values().filter_map(|block| block.get("note")).find_map(|n| n["value"].as_str()).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string)
}

// Notify

/// One round of notices: delegates to [`channels::common::run_round`], then delivers what's queued.
pub fn run_once(engine: &mut Engine<'_>) -> Value {
    let Some(cfg) = config(engine) else { return json!({ "slack": "not_set_up" }) };
    if cfg.token().is_none() {
        return json!({ "slack": "no_token" });
    }
    let _ = engine.client.execute("DELETE FROM sepia.slack_requests WHERE seen_at < now() - interval '1 hour'", &[]);
    let setup = cfg.setup();
    let channels: Vec<ChannelRef<'_>> = cfg.channels.iter().map(|c| ChannelRef { id: &c.id, ceiling: &c.ceiling, team: c.team.as_deref(), decisions: c.decisions }).collect();
    let queued = match common::run_round(
        engine,
        TABLES,
        &setup,
        &cfg.ceiling,
        cfg.near_due_hours,
        cfg.digest_hour,
        &channels,
        |e, key, reader, to, kind, post| queue_post(e, key, Some(reader), to, kind, post),
        send::nothing,
    ) {
        Ok(n) => n,
        Err(err) => return json!({ "slack": err }),
    };
    let sent = deliver(engine);
    json!({ "queued": queued, "sent": sent })
}
