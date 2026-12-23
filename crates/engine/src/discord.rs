//! Discord: the second carrier of Sepia's channels (`channels`), on the same shape as Slack. What's
//! posted, whom it's read as, the ceilings and what a press does all belong to the shape; this file only says how a
//! message looks in Discord, how it gets there, and how what Discord sends back is checked and handed to the shape. See
//! docs/discord.md for how a firm sets it up.
//!
//! - **Linking.** A firm names, in settings, the environment variables holding its bot token and its application's
//!   public key, never the values, and only variables named `SEPIA_KEY_*` are read (`sepia_gateway::keys`). The token
//!   only goes to Discord's own API, `https://discord.com/api`, or to a local fake where `SEPIA_ALLOW_LOCAL_SERVICES=1`
//!   is set. Each person links their Discord user to their Sepia account, with a one-time code from the app
//!   (`/sepia link CODE`). A manager may ask for a link for someone, which waits until that person confirms it with a
//!   code. An unlinked Discord user gets nothing but how to link.
//! - **Ceilings.** The server has a ceiling, because what's posted leaves Sepia for Discord's servers. Everything for a
//!   person is read as them, capped at it. A shared channel set up in settings has a ceiling of its own, never above the
//!   server's, and what's posted there is read as the channel itself. So nothing above either is posted, even to
//!   someone cleared for it.
//! - **Notify.** As on Slack: new work, work near due (or a daily digest), and decisions waiting, as their decision
//!   view, by direct message; a shared channel gets its team's new work and decisions, if set to. Pings
//!   (`crate::pings`) reach each person here too, through the [`channels::Carrier`] this implements.
//! - **Act.** Buttons arrive as interactions, signed by Discord with Ed25519 over the timestamp and the body, and each
//!   interaction is taken once. A press runs as the linked person, capped at the server's ceiling, through
//!   `channels::press`. Discord has no place to type in a message, so a button on a message with a place for a note
//!   opens a box for it first, and the press runs when the box is sent.
//! - **Answer.** An agent's question comes with a Send answer button, which opens a box for the answer, and a reply to
//!   the question's message answers it too: each round reads the replies to the questions still open. Either way the
//!   question is found by the id of the message answered, and only the Discord user it was sent to can answer it.
//! - **Ask.** `/sepia QUESTION` asks the copilot as the linked person, capped at the server's ceiling, and
//!   `/sepia queue` shows their one queue. The answer comes to them alone, by direct message.
//!
//! Everything posted goes through `sepia.discord_messages`, whose keys are unique, so nothing is posted twice.

pub(crate) mod render;
mod send;

use crate::actors::{self, Actor};
use crate::channels::common::{self, CarrierTables, ChannelRef, asks_for_queue, hash, header, new_code, now, refused};
use crate::channels::posts;
use crate::channels::{self, Ceiling, Post, Press, Reader, Setup};
use crate::engine::Engine;
use crate::manager::may_manage;
use sepia_gateway::{hosts, keys};
use send::Edit;
use serde_json::{Value, json};
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};

pub use send::deliver;

/// How long an interaction's timestamp is good for.
const FRESH_SECONDS: i64 = 300;
const LONGEST_BODY: u64 = 1024 * 1024;
/// How long a code for linking yourself lasts.
const CODE_MINUTES: i32 = 15;
const TABLES: CarrierTables = CarrierTables { carrier: "discord", links_table: "sepia.discord_links", user_col: "discord_user", messages_table: "sepia.discord_messages", cursor_key: "discord_cursor" };
/// How long a question's replies are looked for.
const REPLIES_FOR_DAYS: i32 = 14;
pub(crate) const DEFAULT_API: &str = "https://discord.com/api/v10";
/// The only host Sepia sends Discord's token to.
pub const HOSTS: &[&str] = &["discord.com"];

// Discord's interaction and response types.
const PING: i64 = 1;
const COMMAND: i64 = 2;
const COMPONENT: i64 = 3;
const MODAL_SUBMIT: i64 = 5;
const PONG: i64 = 1;
const MESSAGE: i64 = 4;
const ACKNOWLEDGE: i64 = 6;
const MODAL: i64 = 9;
const EPHEMERAL: i64 = 64;

/// A shared channel Sepia posts to, as settings set it up.
#[derive(Debug, Clone)]
pub struct Shared {
    /// Discord's id for it, a number such as 1062347238790283264.
    pub id: String,
    /// What people call it, such as #buyers, for settings.
    pub name: String,
    /// Its ceiling, already under the server's.
    pub ceiling: Ceiling,
    /// The team whose new work it gets, if any.
    pub team: Option<String>,
    /// Whether it gets decisions waiting.
    pub decisions: bool,
}

/// How a firm's Discord is set up. The token and the public key are only named, by the variables that hold them, or by
/// the slots they're sealed in when pasted in Settings (`sepia_gateway::keys`), which the variables win over.
#[derive(Debug, Clone)]
pub struct Config {
    pub bot_token_env: String,
    /// Only for Discord sending interactions to Sepia's address. Over the gateway (`socket`), none is needed.
    pub public_key_env: Option<String>,
    /// The keys pasted in Settings, opened from their seals for Discord alone. They never print.
    sealed_token: Option<keys::Opened>,
    sealed_public_key: Option<keys::Opened>,
    /// Sepia's own address, for links in messages.
    pub app_url: String,
    /// Discord's API, which tests point at a local fake.
    pub api_url: String,
    /// The one server that may talk to Sepia, if named. Direct messages belong to no server.
    pub guild: Option<String>,
    /// Whether approving from Discord counts as the person's eyes. Off unless the firm turns it on.
    pub approve_from_discord: bool,
    /// How close to its due date work counts as near due.
    pub near_due_hours: i64,
    /// The hour, in UTC, after which a day's digest goes out.
    pub digest_hour: i64,
    /// The server's ceiling. Until one is set, it's the lowest level with no compartments.
    pub ceiling: Ceiling,
    pub ceiling_set: bool,
    pub channels: Vec<Shared>,
}

impl Config {
    /// A shared channel, if it's set up.
    pub fn shared(&self, channel: &str) -> Option<&Shared> {
        self.channels.iter().find(|c| c.id == channel)
    }

    fn setup(&self) -> Setup<'_> {
        Setup { through: "discord", app_url: &self.app_url, decide_here: self.approve_from_discord }
    }

    /// The bot token, read only from a variable named `SEPIA_KEY_*`, and only while the API is Discord's own, so it's
    /// never sent anywhere else, whatever was saved before.
    fn token(&self) -> Option<String> {
        if !hosts::allowed(&self.api_url, HOSTS) {
            return None;
        }
        keys::value(&self.bot_token_env).or_else(|| self.sealed_token.as_ref().map(|o| o.0.clone()))
    }

    /// The bot token, for the setup's own checks and the gateway.
    pub(crate) fn bot_token(&self) -> Option<String> {
        self.token()
    }

    /// Whether Sepia can post here: its token is where settings say.
    pub fn can_post(&self) -> bool {
        self.token().is_some()
    }

    /// The application's public key, read only from a variable named `SEPIA_KEY_*`, so a manager can't name one
    /// holding a key of their own and sign interactions themselves.
    fn public_key(&self) -> Option<String> {
        let name = self.public_key_env.as_deref()?;
        keys::value(name).or_else(|| self.sealed_public_key.as_ref().map(|o| o.0.clone()))
    }
}

/// What Discord's sealed keys open for.
pub const USE: &str = "discord";

/// Discord as a carrier of pings: who's linked, posting once by key, and its ceiling.
impl channels::Carrier for Config {
    fn shape(&self) -> Setup<'_> {
        self.setup()
    }

    fn ceiling(&self) -> &Ceiling {
        &self.ceiling
    }

    fn address(&self, engine: &mut Engine<'_>, person: &str) -> Option<String> {
        engine.client.query_opt("SELECT discord_user FROM sepia.discord_links WHERE person = $1 AND linked_by = person", &[&person]).ok().flatten().map(|r| r.get(0))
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

/// Discord as set up in settings, if it is. A ceiling the model doesn't have any more counts as the lowest, and a
/// channel whose ceiling can't be read isn't posted to.
pub fn config(engine: &mut Engine<'_>) -> Option<Config> {
    let row = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'discord'", &[]).ok().flatten()?;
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
    let public_key_env = v["public_key_env"].as_str().filter(|n| !n.is_empty()).map(str::to_string);
    let sealed_token = keys::open_sealed(&mut engine.client, &bot_token_env, USE).map(keys::Opened);
    let sealed_public_key = public_key_env.as_deref().and_then(|n| keys::open_sealed(&mut engine.client, n, USE)).map(keys::Opened);
    Some(Config {
        bot_token_env,
        public_key_env,
        sealed_token,
        sealed_public_key,
        app_url: v["app_url"].as_str()?.trim_end_matches('/').to_string(),
        api_url: v["api_url"].as_str().unwrap_or(DEFAULT_API).trim_end_matches('/').to_string(),
        guild: v["guild"].as_str().filter(|t| !t.is_empty()).map(str::to_string),
        approve_from_discord: v["approve_from_discord"].as_bool().unwrap_or(false),
        near_due_hours: v["near_due_hours"].as_i64().unwrap_or(24),
        digest_hour: v["digest_hour"].as_i64().unwrap_or(7),
        ceiling_set: parsed.is_some(),
        ceiling,
        channels,
    })
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| text.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok())).collect()
}

/// Whether an interaction is Discord's: signed with the application's key, Ed25519 over its timestamp and then its
/// body, and recent, so an old one can't be sent again. (One sent again while still recent is refused by its id, in
/// [`inbound`].)
pub fn signed_by_discord(public_key: &str, timestamp: &str, body: &str, signature: &str, now: i64) -> bool {
    let Ok(at) = timestamp.trim().parse::<i64>() else { return false };
    if (now - at).abs() > FRESH_SECONDS {
        return false;
    }
    let (Some(key), Some(signature)) = (unhex(public_key.trim()), unhex(signature.trim())) else { return false };
    if key.len() != 32 || signature.len() != 64 {
        return false;
    }
    let message = [timestamp.as_bytes(), body.as_bytes()].concat();
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &key).verify(&message, &signature).is_ok()
}

// Linking

/// The person a Discord user is linked to, as their account stands now. A disabled account, or one that isn't a
/// person, is as good as unlinked.
/// Only a link the person made themselves, with a code, counts: one someone else made before links waited for a code
/// is as good as unlinked, everywhere Sepia acts as them or posts to them.
pub fn linked_person(engine: &mut Engine<'_>, user: &str) -> Option<Actor> {
    let row = engine.client.query_opt("SELECT person FROM sepia.discord_links WHERE discord_user = $1 AND linked_by = person", &[&user]).ok().flatten()?;
    let person: String = row.get(0);
    let actor = actors::current(&mut engine.client, &engine.compiled.ontology, &person).ok()?;
    (actor.kind == "person").then_some(actor)
}

fn set_link(engine: &mut Engine<'_>, person: &str, user: &str, by: &str) -> Result<(), String> {
    let mut txn = engine.client.transaction().map_err(|e| e.to_string())?;
    txn.execute("DELETE FROM sepia.discord_links WHERE person = $1 OR discord_user = $2", &[&person, &user]).map_err(|e| e.to_string())?;
    txn.execute("INSERT INTO sepia.discord_links (person, discord_user, linked_by) VALUES ($1, $2, $3)", &[&person, &user, &by]).map_err(|e| e.to_string())?;
    txn.commit().map_err(|e| e.to_string())
}

/// Links whoever sent a code from Discord to the person the code was made for. A code works once.
fn link_with_code(engine: &mut Engine<'_>, user: &str, code: &str) -> Result<String, String> {
    let wrong = "That code doesn't work. Codes last 15 minutes and work once. Make a new one in Sepia, under Settings, Discord.";
    let code = code.trim().to_uppercase();
    if code.is_empty() {
        return Err(wrong.to_string());
    }
    let row = engine
        .client
        .query_opt("DELETE FROM sepia.discord_codes WHERE code_hash = $1 RETURNING person, ends_at > now()", &[&hash(&code)])
        .map_err(|e| e.to_string())?;
    let Some((person, true)) = row.map(|r| (r.get::<_, String>(0), r.get::<_, bool>(1))) else {
        channels::audit_line(engine, "discord", None, "link_with_code", &json!({ "discord_user": user }), "refused");
        return Err(wrong.to_string());
    };
    set_link(engine, &person, user, &person)?;
    channels::linked_with_code(engine, "discord", &person, user);
    Ok(person)
}

const HOW_TO_LINK: &str = "This Discord account isn't linked to Sepia, so Sepia shows you nothing here. To link it, sign in to Sepia, open Settings, then Discord, make a code, and send `/sepia link CODE` here.";

const HELP: &str = "Ask me anything about what you can read in Sepia, such as `/sepia which orders are late?`, or send `/sepia queue` for what waits on your choice. Answers come to you alone, as a direct message.";

// Settings

/// Puts a look or a change on the record, as settings do.
fn audit(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value, outcome: &str) -> bool {
    common::audit(engine, "discord", actor, what, args, outcome)
}


/// Discord's ids, for users, servers and channels, are numbers of 17 to 20 digits.
fn is_snowflake(id: &str) -> bool {
    (5..=25).contains(&id.len()) && id.chars().all(|c| c.is_ascii_digit())
}

/// What Discord's settings show: for anyone, whether it's set up and whether they're linked; for someone who may
/// manage, how it's set up, who's linked, and how sending is going.
pub fn read(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Discord is linked to people.");
    }
    let manager = may_manage(engine, actor);
    if !audit(engine, actor, "read", &json!({}), "ok") {
        return refused("failed", "This couldn't be put on the record, so it isn't shown.");
    }
    let cfg = config(engine);
    let mine = engine.client.query_opt("SELECT discord_user, digest FROM sepia.discord_links WHERE person = $1 AND linked_by = person", &[&actor.id]).ok().flatten();
    let ontology = &engine.compiled.ontology;
    let mut out = json!({
        "configured": cfg.is_some(),
        "approve_from_discord": cfg.as_ref().is_some_and(|c| c.approve_from_discord),
        "me": mine.map(|r| json!({ "discord_user": r.get::<_, String>(0), "digest": r.get::<_, bool>(1) })),
        // A link someone asked for, waiting for this person's code.
        "asked": channels::asked_of(engine, "discord", &actor.id),
        "may_manage": manager,
        // What may be posted, so everyone knows Discord may show them less than Sepia does.
        "ceiling": cfg.as_ref().map(|c| c.ceiling.to_json(ontology)),
        "ceiling_is_set": cfg.as_ref().is_some_and(|c| c.ceiling_set),
    });
    if manager {
        out["levels"] = json!(ontology.levels);
        out["compartments"] = json!(ontology.compartments);
        out["setup"] = json!(cfg.as_ref().map(|c| json!({
            "bot_token_env": c.bot_token_env, "token_is_set": c.token().is_some(),
            "public_key_env": c.public_key_env, "key_is_set": c.public_key().is_some(),
            "app_url": c.app_url, "api_url": c.api_url, "guild": c.guild, "approve_from_discord": c.approve_from_discord,
            "near_due_hours": c.near_due_hours, "digest_hour": c.digest_hour,
        })));
        out["channels"] = json!(cfg.as_ref().map(|c| c.channels.iter().map(|ch| json!({
            "id": ch.id, "name": ch.name, "ceiling": ch.ceiling.to_json(ontology), "team": ch.team, "decisions": ch.decisions,
        })).collect::<Vec<_>>()).unwrap_or_default());
        let links = engine.client.query("SELECT person, discord_user, digest, linked_by, linked_at::text FROM sepia.discord_links ORDER BY person", &[]).unwrap_or_default();
        out["links"] = json!(links
            .iter()
            .map(|r| json!({ "person": r.get::<_, String>(0), "discord_user": r.get::<_, String>(1), "digest": r.get::<_, bool>(2), "linked_by": r.get::<_, String>(3), "linked_at": r.get::<_, String>(4) }))
            .collect::<Vec<_>>());
        out["asks"] = json!(channels::asks(engine, "discord"));
        let counts = engine.client.query("SELECT state, count(*) FROM sepia.discord_messages GROUP BY state", &[]).unwrap_or_default();
        out["messages"] = Value::Object(counts.iter().map(|r| (r.get::<_, String>(0), json!(r.get::<_, i64>(1)))).collect());
    }
    out
}

/// One change. `do` says which. Anyone: `code` (to link themselves from Discord), `unlink`, `digest`. Someone who may
/// manage: `set_config` (only the fields given change, and `null` removes Discord), `link` (asks for a link, which waits
/// for the person's code) and `unlink` for a person, `set_channel` (a shared channel, its ceiling and what it gets) and
/// `remove_channel`.
pub fn change(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Discord is linked to people.");
    }
    let what = body["do"].as_str().unwrap_or_default().to_string();
    let for_managers = matches!(what.as_str(), "set_config" | "link" | "set_channel" | "remove_channel") || (what == "unlink" && body["person"].as_str().is_some_and(|p| p != actor.id));
    let recorded = channels::on_the_record(body, "discord", &["bot_token_env", "public_key_env"]);
    if for_managers && !may_manage(engine, actor) {
        audit(engine, actor, &what, &recorded, "refused");
        return refused("not_a_manager", "Setting up Discord, and asking to link someone else, are for people who may manage.");
    }
    if !audit(engine, actor, &what, &recorded, "ok") {
        return refused("failed", "This couldn't be put on the record, so it wasn't done.");
    }
    let done: Result<Value, String> = match what.as_str() {
        "code" => (|| {
            let code = new_code()?;
            engine.client.execute("DELETE FROM sepia.discord_codes WHERE person = $1 OR ends_at < now()", &[&actor.id]).map_err(|e| e.to_string())?;
            engine
                .client
                .execute(&format!("INSERT INTO sepia.discord_codes (code_hash, person, ends_at) VALUES ($1, $2, now() + interval '{CODE_MINUTES} minutes')"), &[&hash(&code), &actor.id])
                .map_err(|e| e.to_string())?;
            Ok(json!({ "code": code, "minutes": CODE_MINUTES, "send": format!("/sepia link {code}") }))
        })(),
        "digest" => {
            let on = body["on"].as_bool().unwrap_or(false);
            match engine.client.execute("UPDATE sepia.discord_links SET digest = $2 WHERE person = $1", &[&actor.id, &on]) {
                Ok(1) => Ok(json!({ "digest": on })),
                Ok(_) => Err("Link your Discord account first.".to_string()),
                Err(e) => Err(e.to_string()),
            }
        }
        "unlink" => {
            let person = body["person"].as_str().unwrap_or(&actor.id).to_string();
            channels::drop_ask(engine, "discord", &person);
            engine.client.execute("DELETE FROM sepia.discord_links WHERE person = $1", &[&person]).map(|n| json!({ "unlinked": person, "found": n > 0 })).map_err(|e| e.to_string())
        }
        "link" => (|| {
            let person = body["person"].as_str().unwrap_or_default();
            let user = body["discord_user"].as_str().map(str::trim).unwrap_or_default();
            if !is_snowflake(user) {
                return Err("A Discord user id is a number, such as 80351110224678912. With Developer Mode on in Discord, right-click the person and choose Copy User ID.".to_string());
            }
            let is_person = engine.client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person'", &[&person]).map_err(|e| e.to_string())?.is_some();
            if !is_person {
                return Err(format!("There's no person called `{person}`."));
            }
            // Asked, not linked: the person confirms it with a code from that account.
            channels::ask_to_link(engine, "discord", person, user, "", &actor.id)
        })(),
        "set_config" => set_config(engine, &body["discord"]),
        "set_channel" => set_channel(engine, &body["channel"]),
        "remove_channel" => remove_channel(engine, body["id"].as_str().unwrap_or_default()),
        _ => Err("That isn't a change Discord's settings make.".to_string()),
    };
    done.unwrap_or_else(|why| refused("refused", why))
}

pub(crate) fn set_config(engine: &mut Engine<'_>, given: &Value) -> Result<Value, String> {
    if given.is_null() {
        engine.client.execute("DELETE FROM sepia.settings WHERE key = 'discord'", &[]).map_err(|e| e.to_string())?;
        return Ok(json!({ "discord": null }));
    }
    let Some(given) = given.as_object() else { return Err("Give `discord` as an object, or null to remove it.".to_string()) };
    let stored = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'discord'", &[]).map_err(|e| e.to_string())?.map(|r| r.get::<_, Value>(0)).unwrap_or_else(|| json!({}));
    let mut merged = stored.as_object().cloned().unwrap_or_default();
    for (k, v) in given {
        if !["bot_token_env", "public_key_env", "app_url", "found", "api_url", "guild", "approve_from_discord", "near_due_hours", "digest_hour", "ceiling"].contains(&k.as_str()) {
            return Err(format!("`{k}` isn't part of Discord's setup. Shared channels are set with `set_channel`."));
        }
        let v = if let Value::String(s) = v { json!(s.trim()) } else { v.clone() };
        merged.insert(k.clone(), v);
    }
    let text = |k: &str| merged.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    if !keys::may_read(&text("bot_token_env")) {
        return Err(keys::why_not("bot_token_env", "SEPIA_KEY_DISCORD_BOT_TOKEN"));
    }
    // Over the gateway Discord needs no public key; it's only for interactions sent to Sepia's address.
    if !text("public_key_env").is_empty() && !keys::may_read(&text("public_key_env")) {
        return Err(keys::why_not("public_key_env", "SEPIA_KEY_DISCORD_PUBLIC_KEY"));
    }
    let app_url = text("app_url");
    if !channels::sepia_address(&app_url) || app_url.contains(['(', ')', '<', '>', ' ', '[', ']']) {
        return Err("`app_url` is Sepia's own address, with https unless it's on this machine.".to_string());
    }
    if merged.get("api_url").is_some_and(|u| !u.is_null()) && !hosts::allowed(&text("api_url"), HOSTS) {
        return Err(hosts::why_not("api_url", "Discord's API", DEFAULT_API));
    }
    if merged.get("guild").is_some_and(|g| !g.is_null() && !g.as_str().is_some_and(|g| g.is_empty() || is_snowflake(g))) {
        return Err("`guild` is the server's id, a number. With Developer Mode on, right-click the server and choose Copy Server ID.".to_string());
    }
    if merged.get("approve_from_discord").is_some_and(|v| !v.is_boolean()) {
        return Err("`approve_from_discord` is true or false.".to_string());
    }
    if merged.get("near_due_hours").is_some_and(|v| !v.as_i64().is_some_and(|h| (1..=24 * 14).contains(&h))) {
        return Err("`near_due_hours` is from 1 to 336.".to_string());
    }
    if merged.get("digest_hour").is_some_and(|v| !v.as_i64().is_some_and(|h| (0..24).contains(&h))) {
        return Err("`digest_hour` is an hour of the day in UTC, from 0 to 23.".to_string());
    }
    // The server's ceiling is what may leave Sepia for Discord, so Discord isn't set up without one.
    let ceiling = Ceiling::parse(&engine.compiled.ontology, merged.get("ceiling").unwrap_or(&Value::Null))
        .map_err(|why| format!("Give the server a `ceiling`: the highest level and the compartments that may be posted to Discord. {why}"))?;
    merged.insert("ceiling".to_string(), ceiling.to_json(&engine.compiled.ontology));
    let value = Value::Object(merged);
    engine
        .client
        .execute("INSERT INTO sepia.settings (key, value) VALUES ('discord', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&value])
        .map_err(|e| e.to_string())?;
    Ok(json!({ "discord": value }))
}

/// Adds a shared channel, or changes one: its id, its name, its ceiling, which can't be above the server's, the team
/// whose new work it gets, and whether it gets decisions waiting.
pub(crate) fn set_channel(engine: &mut Engine<'_>, given: &Value) -> Result<Value, String> {
    let Some(cfg) = config(engine) else { return Err("Set Discord up first.".to_string()) };
    let id = given["id"].as_str().map(str::trim).unwrap_or_default().to_string();
    if !is_snowflake(&id) {
        return Err("A channel's id is a number, such as 1062347238790283264. With Developer Mode on, right-click the channel and choose Copy Channel ID.".to_string());
    }
    let name = given["name"].as_str().map(str::trim).unwrap_or_default().to_string();
    if name.chars().count() > 100 {
        return Err("A channel's name is at most 100 characters.".to_string());
    }
    let ontology = &engine.compiled.ontology;
    let ceiling = Ceiling::parse(ontology, &given["ceiling"]).map_err(|why| format!("Give the channel a `ceiling`: what everyone in it may be shown. {why}"))?;
    if !ceiling.within(&cfg.ceiling) {
        return Err(format!(
            "A channel's ceiling can't be above the server's, which is {} with {}. Lower the channel's, or raise the server's first.",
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
    let mut stored = engine.client.query_one("SELECT value FROM sepia.settings WHERE key = 'discord'", &[]).map_err(|e| e.to_string())?.get::<_, Value>(0);
    let mut channels: Vec<Value> = stored["channels"].as_array().cloned().unwrap_or_default().into_iter().filter(|c| c["id"] != json!(id)).collect();
    channels.push(channel.clone());
    stored["channels"] = json!(channels);
    engine.client.execute("UPDATE sepia.settings SET value = $1 WHERE key = 'discord'", &[&stored]).map_err(|e| e.to_string())?;
    Ok(json!({ "channel": channel }))
}

fn remove_channel(engine: &mut Engine<'_>, id: &str) -> Result<Value, String> {
    let Some(row) = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'discord'", &[]).map_err(|e| e.to_string())? else {
        return Err("Discord isn't set up.".to_string());
    };
    let mut stored: Value = row.get(0);
    let before = stored["channels"].as_array().map(Vec::len).unwrap_or(0);
    let channels: Vec<Value> = stored["channels"].as_array().cloned().unwrap_or_default().into_iter().filter(|c| c["id"] != json!(id)).collect();
    let found = channels.len() < before;
    stored["channels"] = json!(channels);
    engine.client.execute("UPDATE sepia.settings SET value = $1 WHERE key = 'discord'", &[&stored]).map_err(|e| e.to_string())?;
    Ok(json!({ "removed": id, "found": found }))
}

// What Discord sends

/// Where the answer to an interaction goes: back on the request it came on, or, when it came over the gateway
/// (`socket`), to Discord's callback for it.
pub(crate) enum Answer<'a> {
    Http(tiny_http::Request),
    Gateway(&'a mut dyn FnMut(&Value)),
}

fn respond(answer: Answer<'_>, status: u16, body: &Value) {
    match answer {
        Answer::Http(request) => {
            let response = tiny_http::Response::from_string(body.to_string())
                .with_status_code(status)
                .with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").expect("a valid header"));
            let _ = request.respond(response);
        }
        // Over the gateway only a real answer goes back; a refusal has nobody waiting on it.
        Answer::Gateway(callback) => {
            if status == 200 {
                callback(body)
            }
        }
    }
}

/// Sepia's own words, shown only to whoever sent the interaction. Nothing Sepia read is ever said this way.
fn ephemeral(request: Answer<'_>, text: &str) {
    respond(request, 200, &json!({ "type": MESSAGE, "data": { "content": text, "flags": EPHEMERAL, "allowed_mentions": { "parse": [] } } }));
}

/// Tells Discord the interaction was taken, changing nothing; what comes of it is posted through the outbox.
fn acknowledge(request: Answer<'_>) {
    respond(request, 200, &json!({ "type": ACKNOWLEDGE }));
}

/// An interaction Discord can't be shown to have sent, or sent before, is on the record as refused, like a call with a
/// bad token.
fn audit_refused(engine: &mut Engine<'_>, why: &str) {
    let (version, args) = (engine.compiled.version.clone(), json!({ "why": why }));
    let entry = crate::audit::Entry { actor_id: "unknown", level: -1, model_version: &version, tool: "discord.interaction", args: &args, outcome: "refused", through: Some("discord"), ..Default::default() };
    let _ = engine.audit(&entry);
}

/// Holds a place for one question, for as long as it runs, as `/api/copilot` does.
struct Place<'c>(&'c AtomicUsize);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Who sent an interaction, and from where.
struct From {
    user: String,
    /// The server it came from; none for a direct message with Sepia.
    guild: Option<String>,
    /// The channel it came from.
    channel: String,
    /// The interaction's own id, which names what comes of it.
    id: String,
}

/// What Discord sends to `/api/discord/interactions`. Nothing is read or done until it's shown to be Discord's own,
/// signed with this firm's application's key, recent, and never seen before.
pub fn inbound(engine: &mut Engine<'_>, mut http: tiny_http::Request, asking: &AtomicUsize, most_asking: usize) {
    let mut body = String::new();
    let read = http.as_reader().take(LONGEST_BODY + 1).read_to_string(&mut body);
    let (timestamp, signature) = (header(&http, "X-Signature-Timestamp").to_string(), header(&http, "X-Signature-Ed25519").to_string());
    let request = Answer::Http(http);
    if read.is_err() || body.len() as u64 > LONGEST_BODY {
        return respond(request, 400, &json!({ "error": "bad_request" }));
    }
    let Some(cfg) = config(engine) else {
        return respond(request, 404, &json!({ "error": "not_found", "message": "Discord isn't set up here." }));
    };
    let Some(key) = cfg.public_key() else {
        audit_refused(engine, "no_key");
        return respond(request, 503, &json!({ "error": "not_set_up", "message": "Discord's public key isn't set where settings say." }));
    };
    if !signed_by_discord(&key, &timestamp, &body, &signature, now()) {
        audit_refused(engine, "bad_signature");
        return respond(request, 401, &json!({ "error": "not_from_discord" }));
    }
    let Ok(v) = serde_json::from_str::<Value>(&body) else { return respond(request, 400, &json!({ "error": "bad_request" })) };
    interaction(engine, request, &cfg, &v, asking, most_asking);
}

/// An interaction that came over the gateway (`socket`), on the connection Sepia opened with its bot token, so it's
/// Discord's own without a signature. Its answer goes to Discord's callback for it, through `callback`.
pub(crate) fn from_gateway(engine: &mut Engine<'_>, cfg: &Config, v: &Value, callback: &mut dyn FnMut(&Value), asking: &AtomicUsize, most_asking: usize) {
    interaction(engine, Answer::Gateway(callback), cfg, v, asking, most_asking);
}

/// An interaction known to be Discord's own: taken once, by its id, then a command, a press or a submitted box.
fn interaction(engine: &mut Engine<'_>, request: Answer<'_>, cfg: &Config, v: &Value, asking: &AtomicUsize, most_asking: usize) {
    let id = v["id"].as_str().unwrap_or_default().to_string();
    // Discord sends each interaction once, so one seen before is someone sending it again.
    let first = !id.is_empty() && engine.client.execute("INSERT INTO sepia.discord_interactions (id) VALUES ($1) ON CONFLICT (id) DO NOTHING", &[&id]).is_ok_and(|n| n == 1);
    if !first {
        audit_refused(engine, "replayed");
        return respond(request, 401, &json!({ "error": "seen_before" }));
    }
    let kind = v["type"].as_i64().unwrap_or(0);
    if kind == PING {
        return respond(request, 200, &json!({ "type": PONG }));
    }
    let from = From {
        user: v["member"]["user"]["id"].as_str().or(v["user"]["id"].as_str()).unwrap_or_default().to_string(),
        guild: v["guild_id"].as_str().map(str::to_string),
        channel: v["channel_id"].as_str().or(v["channel"]["id"].as_str()).unwrap_or_default().to_string(),
        id,
    };
    if from.user.is_empty() {
        return acknowledge(request);
    }
    if cfg.guild.as_deref().is_some_and(|g| from.guild.as_deref().is_some_and(|theirs| theirs != g)) {
        return ephemeral(request, "This Discord server isn't the one Sepia is set up for.");
    }
    match kind {
        COMMAND => command(engine, request, cfg, &from, &v["data"], asking, most_asking),
        COMPONENT => component(engine, request, cfg, &from, v),
        MODAL_SUBMIT => submitted(engine, request, cfg, &from, v),
        _ => respond(request, 400, &json!({ "error": "bad_request" })),
    }
}

/// A post to someone or somewhere, through the send-once table.
fn queue_post(engine: &mut Engine<'_>, key: &str, reader: Option<&Reader<'_>>, to: &str, kind: &str, post: &Post) -> bool {
    send::queue(engine, key, reader, to, kind, &render::encode(post), None)
}

/// A direct message of Sepia's own words. `person` is whom it's for, when it's for someone linked.
fn queue_text(engine: &mut Engine<'_>, key: &str, user: &str, person: Option<&Actor>, kind: &str, text: &str) {
    let reader = person.map(Reader::Person);
    queue_post(engine, key, reader.as_ref(), user, kind, &Post::text(kind, text));
}

/// `/sepia TEXT`: a code to link, the queue, help, or a question for the copilot.
fn command(engine: &mut Engine<'_>, request: Answer<'_>, cfg: &Config, from: &From, data: &Value, asking: &AtomicUsize, most_asking: usize) {
    let text = data["options"].as_array().into_iter().flatten().find(|o| o["name"] == "text").and_then(|o| o["value"].as_str()).unwrap_or_default().trim().to_string();
    if let Some(code) = text.strip_prefix("link ").or_else(|| text.strip_prefix("Link ")) {
        let reply = match link_with_code(engine, &from.user, code) {
            Ok(person) => format!("This Discord account is now linked to Sepia as {person}."),
            Err(why) => why,
        };
        return ephemeral(request, &reply);
    }
    let Some(person) = linked_person(engine, &from.user) else {
        return ephemeral(request, HOW_TO_LINK);
    };
    if text.is_empty() || text == "help" {
        return ephemeral(request, HELP);
    }
    let key = format!("command-{}", from.id);
    if asks_for_queue(&text) {
        ephemeral(request, "Your queue is coming to you as a direct message.");
        let reader = cfg.ceiling.cap(&person);
        let post = posts::queue(engine, &cfg.setup(), &reader).unwrap_or_else(|| Post::text("queue", "Your queue couldn't be read just now. Try again, or open Decisions in Sepia."));
        queue_post(engine, &format!("queue-{key}"), Some(&Reader::Person(&reader)), &from.user, "queue", &post);
        deliver(engine);
        return;
    }
    ephemeral(request, "Asking Sepia. The answer will come to you as a direct message when it's ready.");
    ask(engine, cfg, &person, &from.user, &text, &key, asking, most_asking);
    deliver(engine);
}

/// Asks the copilot as the linked person, capped at the server's ceiling, and posts the answer to them alone when
/// it's ready.
#[allow(clippy::too_many_arguments)]
fn ask(engine: &mut Engine<'_>, cfg: &Config, person: &Actor, user: &str, question: &str, key: &str, asking: &AtomicUsize, most_asking: usize) {
    let reader = cfg.ceiling.cap(person);
    let answer_key = format!("answer-{key}");
    if !send::hold(engine, &answer_key, &reader, user) {
        return;
    }
    if asking.fetch_add(1, Ordering::SeqCst) >= most_asking {
        asking.fetch_sub(1, Ordering::SeqCst);
        let body = render::encode(&Post::text("answer", "The copilot is busy with other questions. Ask again in a minute."));
        return send::fill(engine, &answer_key, &reader, &body);
    }
    let _place = Place(asking);
    engine.set_through(Some("discord"));
    let answer = crate::reason::ask(engine, &reader, question, None);
    engine.set_through(None);
    let capped = reader.clearance.level < person.clearance.level || reader.clearance.compartments.len() < person.clearance.compartments.len();
    let note = capped.then_some("Discord may only be shown part of what you can read, so this answer may know less than Sepia does.");
    let body = render::encode(&posts::answer(&cfg.app_url, question, &answer, note));
    send::fill(engine, &answer_key, &reader, &body);
}

/// A button's press from its custom id, and whether it asks for a note first.
fn press_of(custom_id: &str) -> Option<(Press, bool)> {
    let (asks, rest) = match custom_id.strip_prefix(render::ASKS_NOTE) {
        Some(rest) => (true, rest),
        None => (false, custom_id),
    };
    let (name, value) = rest.split_once(':').unwrap_or((rest, ""));
    Press::from_named(name, value).map(|press| (press, asks))
}

/// The question a message Sepia sent this Discord user asked, found by the message's own id.
fn question_sent(engine: &mut Engine<'_>, user: &str, message: &str) -> Option<i64> {
    if message.is_empty() {
        return None;
    }
    let row = engine.client.query_opt("SELECT key FROM sepia.discord_messages WHERE message_id = $1 AND discord_user = $2 AND kind = 'question' AND state = 'sent'", &[&message, &user]).ok().flatten()?;
    channels::question_of(&row.get::<_, String>(0))
}

/// The box a button opens for its note, or for an answer, before it's pressed.
fn modal(custom_id: &str, press: &Press, title: &str) -> Value {
    let (label, required) = match press {
        Press::Answer(_) => ("Your answer", true),
        _ => ("Note (optional)", false),
    };
    json!({ "type": MODAL, "data": {
        "custom_id": custom_id.trim_start_matches(render::ASKS_NOTE), "title": posts::cut(title, 44),
        "components": [{ "type": 1, "components": [{ "type": 4, "custom_id": "note", "style": 2, "label": label, "required": required, "max_length": 2000 }] }],
    } })
}

/// A button pressed on one of Sepia's messages. One that opens something sends it to whoever pressed. One that changes
/// something, on a message with a place for a note, opens a box for it first; otherwise it runs at once, as
/// [`acted`] says.
fn component(engine: &mut Engine<'_>, request: Answer<'_>, cfg: &Config, from: &From, v: &Value) {
    let custom_id = v["data"]["custom_id"].as_str().unwrap_or_default();
    let Some(person) = linked_person(engine, &from.user) else {
        channels::audit_line(engine, "discord", None, "press", &json!({ "why": "not_linked", "discord_user": from.user, "custom_id": custom_id }), "refused");
        return ephemeral(request, HOW_TO_LINK);
    };
    let Some((press, asks_note)) = press_of(custom_id) else { return acknowledge(request) };
    let reader = cfg.ceiling.cap(&person);
    let me = Reader::Person(&reader);
    let setup = cfg.setup();
    let key = format!("press-{}", from.id);

    // Opening something sends it to whoever pressed, as they may read it here.
    if !press.changes() {
        acknowledge(request);
        let post = match &press {
            Press::Queue => posts::queue(engine, &setup, &reader),
            Press::Batch(key) => posts::batch(engine, &setup, &reader, key).or_else(|| Some(Post::text("batch", "Nothing in this batch waits on you any more."))),
            Press::Decision(id) => posts::decision(engine, &setup, &me, *id, false),
            Press::Work(id) => posts::work(engine, &setup, &me, *id, posts::Notice::Again),
            _ => None,
        };
        let post = post.unwrap_or_else(|| Post::text("gone", "That isn't there for you any more. It may have been decided, or you may not read it here."));
        queue_post(engine, &key, Some(&me), &from.user, "opened", &post);
        deliver(engine);
        return;
    }
    let message = v["message"]["id"].as_str().unwrap_or_default().to_string();
    if !matched(engine, &from.user, &press, &message) {
        acknowledge(request);
        return unmatched(engine, &key, &from.user, &reader);
    }
    // A note is asked for first, unless the press can't happen here anyway.
    if asks_note && !(press.decides() && !setup.decide_here) {
        let title = v["message"]["components"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|row| row["components"].as_array().cloned().unwrap_or_default())
            .find(|b| b["custom_id"] == custom_id)
            .and_then(|b| b["label"].as_str().map(str::to_string))
            .unwrap_or_else(|| "Sepia".to_string());
        return respond(request, 200, &modal(custom_id, &press, &title));
    }
    let outcome = channels::press(engine, &setup, &reader, &press, None);
    acknowledge(request);
    acted(engine, cfg, from, &reader, &press, &message, &outcome, &key);
}

/// The box a button opened, sent with its note or answer: the press runs now, with it.
fn submitted(engine: &mut Engine<'_>, request: Answer<'_>, cfg: &Config, from: &From, v: &Value) {
    let Some(person) = linked_person(engine, &from.user) else {
        channels::audit_line(engine, "discord", None, "press", &json!({ "why": "not_linked", "discord_user": from.user, "custom_id": v["data"]["custom_id"] }), "refused");
        return ephemeral(request, HOW_TO_LINK);
    };
    let Some((press, _)) = press_of(v["data"]["custom_id"].as_str().unwrap_or_default()).filter(|(p, _)| p.changes()) else { return acknowledge(request) };
    let note = v["data"]["components"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|row| row["components"].as_array().cloned().unwrap_or_default())
        .find(|c| c["custom_id"] == "note")
        .and_then(|c| c["value"].as_str().map(str::trim).map(str::to_string))
        .filter(|n| !n.is_empty());
    let reader = cfg.ceiling.cap(&person);
    let key = format!("press-{}", from.id);
    let message = v["message"]["id"].as_str().unwrap_or_default().to_string();
    if !matched(engine, &from.user, &press, &message) {
        acknowledge(request);
        return unmatched(engine, &key, &from.user, &reader);
    }
    let outcome = channels::press(engine, &cfg.setup(), &reader, &press, note);
    acknowledge(request);
    acted(engine, cfg, from, &reader, &press, &message, &outcome, &key);
}

/// Whether a press may go ahead as far as this carrier can tell: an answer is for the question the pressed message
/// asked, as its id says, and only from whom it was sent to. Anything else the shape checks.
fn matched(engine: &mut Engine<'_>, user: &str, press: &Press, message: &str) -> bool {
    match press {
        Press::Answer(id) => question_sent(engine, user, message) == Some(*id),
        _ => true,
    }
}

fn unmatched(engine: &mut Engine<'_>, key: &str, user: &str, reader: &Actor) {
    queue_text(engine, key, user, Some(reader), "outcome", "That answer couldn't be matched to the question it's for, so it wasn't sent. Answer it in Sepia, under All work.");
    deliver(engine);
}

/// After a press: in a direct message, the message is shown again as it now stands for whoever pressed, with what
/// happened. In a shared channel, it's shown again as the channel reads it, and what happened goes to them alone.
#[allow(clippy::too_many_arguments)]
fn acted(engine: &mut Engine<'_>, cfg: &Config, from: &From, reader: &Actor, press: &Press, message: &str, outcome: &str, key: &str) {
    let outcome = if outcome.starts_with("Deciding from Discord is turned off") {
        format!("{outcome} Open Decisions: {}", posts::url(&cfg.app_url, &["decisions"]))
    } else {
        outcome.to_string()
    };
    let me = Reader::Person(reader);
    let setup = cfg.setup();
    let shown = press.shown();
    if from.guild.is_none() {
        // A direct message with Sepia, which only the person and Sepia are in.
        let again = shown.as_ref().and_then(|s| posts::again(engine, &setup, &me, s, Some(&outcome)));
        match again {
            Some(post) if !message.is_empty() => {
                send::queue(engine, key, Some(&me), &from.user, "outcome", &render::encode(&post), Some(Edit { channel: &from.channel, message }));
            }
            Some(post) => {
                queue_post(engine, key, Some(&me), &from.user, "outcome", &post);
            }
            None => queue_text(engine, key, &from.user, Some(reader), "outcome", &outcome),
        }
    } else if let Some(shared) = cfg.shared(&from.channel) {
        // Everyone in the channel sees the message, so it's shown again as the channel reads it, never as whoever
        // pressed. What came of it is theirs alone.
        let channel_reader = shared.ceiling.reader("discord", &shared.id);
        let them = Reader::Channel(&channel_reader);
        if !message.is_empty()
            && let Some(post) = shown.as_ref().and_then(|s| posts::again(engine, &setup, &them, s, None))
        {
            send::queue(engine, &format!("{key}-channel"), Some(&them), &shared.id, "outcome", &render::encode(&post), Some(Edit { channel: &shared.id, message }));
        }
        queue_text(engine, key, &from.user, Some(reader), "outcome", &outcome);
    } else {
        queue_text(engine, key, &from.user, Some(reader), "outcome", &outcome);
    }
    deliver(engine);
}

// Replies

/// A reply to a question Sepia asked: the person's answer, sent as them, and the question shown again as it now stands.
fn replied(engine: &mut Engine<'_>, cfg: &Config, user: &str, at: &str, message: &str, text: &str, key: &str) -> bool {
    let Some(question) = question_sent(engine, user, message) else { return false };
    let Some(person) = linked_person(engine, user) else { return false };
    let reader = cfg.ceiling.cap(&person);
    let setup = cfg.setup();
    let outcome = channels::answer(engine, &setup, &reader, question, text);
    if let Some(post) = posts::question(engine, &setup, &reader, question) {
        send::queue(engine, &format!("answered-{key}"), Some(&Reader::Person(&reader)), user, "outcome", &render::encode(&post), Some(Edit { channel: at, message }));
    }
    queue_text(engine, &format!("reply-{key}"), user, Some(&reader), "outcome", &outcome);
    true
}

/// Discord's ids grow with time, so the longer, or else the greater, is the later.
fn later(a: &str, b: &str) -> bool {
    (a.len(), a) > (b.len(), b)
}

/// Reads the replies to each question still open that Sepia asked on Discord, and hands the first from the person it
/// was sent to, replying to that very message, to the shape as their answer. Discord sends a bot the messages people
/// write only over its gateway, so they're read here instead, by the bot, from the person's direct messages with
/// Sepia. Returns how many were answered.
pub fn replies(engine: &mut Engine<'_>) -> usize {
    let Some(cfg) = config(engine) else { return 0 };
    if cfg.token().is_none() {
        return 0;
    }
    let open = engine
        .client
        .query(
            "SELECT m.discord_user, m.at_channel, m.message_id FROM sepia.discord_messages m JOIN sepia.questions q ON m.key = 'question-' || q.id
             WHERE m.kind = 'question' AND m.state = 'sent' AND m.message_id IS NOT NULL AND m.at_channel IS NOT NULL AND q.state = 'asked'
               AND m.sent_at > now() - make_interval(days => $1) ORDER BY m.id LIMIT 200",
            &[&REPLIES_FOR_DAYS],
        )
        .unwrap_or_default();
    let mut answered = 0;
    for row in open {
        let (user, at, message): (String, String, String) = (row.get(0), row.get(1), row.get(2));
        let Some(found) = send::read(&cfg, &format!("/channels/{at}/messages?after={message}&limit=50")) else { continue };
        let first = found
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["author"]["id"] == json!(user) && m["author"]["bot"] != true && m["message_reference"]["message_id"] == json!(message))
            .filter(|m| m["content"].as_str().is_some_and(|c| !c.trim().is_empty()))
            .fold(None::<&Value>, |best, m| match best {
                Some(b) if !later(b["id"].as_str().unwrap_or_default(), m["id"].as_str().unwrap_or_default()) => Some(b),
                _ => Some(m),
            });
        if let Some(reply) = first {
            let (id, text) = (reply["id"].as_str().unwrap_or_default().to_string(), reply["content"].as_str().unwrap_or_default().trim().to_string());
            if !id.is_empty() && replied(engine, &cfg, &user, &at, &message, &text, &id) {
                answered += 1;
            }
        }
    }
    if answered > 0 {
        deliver(engine);
    }
    answered
}

// Notify

/// One round: replies to open questions first, then delegates to [`channels::common::run_round`], then delivers.
pub fn run_once(engine: &mut Engine<'_>) -> Value {
    let Some(cfg) = config(engine) else { return json!({ "discord": "not_set_up" }) };
    if cfg.token().is_none() {
        return json!({ "discord": "no_token" });
    }
    let _ = engine.client.execute("DELETE FROM sepia.discord_interactions WHERE seen_at < now() - interval '1 hour'", &[]);
    let answered = replies(engine);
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
        Err(err) => return json!({ "discord": err }),
    };
    let sent = deliver(engine);
    json!({ "queued": queued, "sent": sent, "answered": answered })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn only_a_fresh_interaction_signed_with_the_applications_key_is_discords() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[7u8; 32]).unwrap();
        let key = common::hex(pair.public_key().as_ref());
        let (at, body) = ("1700000000", r#"{"type":1}"#);
        let signature = common::hex(pair.sign(format!("{at}{body}").as_bytes()).as_ref());
        assert!(signed_by_discord(&key, at, body, &signature, 1_700_000_100));
        assert!(!signed_by_discord(&key, at, r#"{"type":2}"#, &signature, 1_700_000_100), "another body");
        assert!(!signed_by_discord(&key, "1700000001", body, &signature, 1_700_000_100), "another time");
        assert!(!signed_by_discord(&key, at, body, &signature, 1_700_000_400), "too old");
        let other = common::hex(Ed25519KeyPair::from_seed_unchecked(&[8u8; 32]).unwrap().public_key().as_ref());
        assert!(!signed_by_discord(&other, at, body, &signature, 1_700_000_100), "another key");
        assert!(!signed_by_discord(&key, at, body, "zz", 1_700_000_100));
    }

    #[test]
    fn a_press_reads_back_from_its_custom_id() {
        assert_eq!(press_of("approve:12"), Some((Press::Approve(12), false)));
        assert_eq!(press_of("n/answer:7"), Some((Press::Answer(7), true)));
        assert_eq!(press_of("open_batch:batch:Order.note_it"), Some((Press::Batch("batch:Order.note_it".into()), false)));
        assert_eq!(press_of("open_queue"), Some((Press::Queue, false)));
        assert_eq!(press_of("delete:1"), None);
        assert!(later("1062347238790283265", "1062347238790283264") && later("10623472387902832640", "9062347238790283264"));
    }
}
