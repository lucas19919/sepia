//! Microsoft Teams: the second carrier of Sepia's channels (`channels`), through the Bot Framework, on
//! the same shape as Slack. What's posted, whom it's read as, the ceilings and what a press does all belong to the
//! shape. Teams only says how a message looks there (Adaptive Cards, `render`), how it gets there (the Bot Connector,
//! through `sepia.teams_messages`, `send`), and how what Teams sends back is checked (`verify`) and handed to the shape.
//! See docs/teams.md for how a firm sets it up.
//!
//! - **Linking.** A firm names, in settings, the environment variables holding its app id, tenant and client secret,
//!   never the values, and only variables named `SEPIA_KEY_*` are read (`sepia_gateway::keys`). The secret and the
//!   token only go to Microsoft's sign-in and the Bot Connector, and the keys that sign what Teams sends come from the
//!   Bot Framework's own OpenID metadata, which can't be changed; a local fake is allowed only where
//!   `SEPIA_ALLOW_LOCAL_SERVICES=1` is set. Each person links their Teams user, by its Azure AD object id, to their
//!   Sepia account, with a one-time code from the app sent to Sepia in Teams. A manager may ask for a link for someone,
//!   which waits until that person confirms it with a code. An unlinked Teams user gets nothing but how to link.
//! - **Ceilings.** The tenant has a ceiling, a level and its compartments, because what's posted leaves Sepia for
//!   Microsoft's servers. Everything for a person is read as them, capped at it. A shared channel set up in settings
//!   has a ceiling of its own, never above the tenant's, and what's posted there is read as the channel itself, at its
//!   ceiling. So nothing above either is posted, even to someone cleared for it.
//! - **Notify.** New work for a person or their team, work near due (or a daily digest instead), and a decision waiting
//!   for them come in their chat with Sepia. Work past its due time, mentions, watches and agents' questions are pings
//!   (`crate::pings`), which reach each person where and as often as they chose, through this carrier. A shared channel
//!   gets new work for its team, and decisions waiting, if set to.
//! - **Act.** A card's buttons take work, mark it waiting, approve or decline, one at a time or a batch of alike
//!   decisions, and open a decision, a piece of work or the queue. They come back as activities the Bot Framework signs,
//!   and run as the linked person, capped at the tenant's ceiling, through the same tools, approvals and audit as
//!   anything else. Approving from Teams counts as that person's eyes only if the firm turned it on. A card in a shared
//!   channel is shown again as the channel reads it, never as whoever pressed; what came of a press goes to them alone.
//! - **Answer.** An agent's question comes with a place to type and a Send answer button, and a reply to its message
//!   answers it too. Either way the question is found by the id of the message answered, and only the person it was
//!   sent to, linked as the same Teams user, can answer it.
//! - **Ask.** A message to Sepia in its chat, or a mention in a channel, asks the copilot as the linked person, capped
//!   at the tenant's ceiling. `queue` shows their one queue. The answer goes to them alone, in their chat with Sepia,
//!   never into a channel others read.
//!
//! Everything posted goes through `sepia.teams_messages`, whose keys are unique, so a retried notice or an activity
//! Teams sends again never posts twice. A post that may have gone out is never tried again (see `send`).

pub(crate) mod render;
mod send;
pub mod verify;

use crate::actors::{self, Actor};
use crate::channels::common::{self, CarrierTables, ChannelRef, asks_for_queue, hash, header, new_code, refused};
use crate::channels::posts;
use crate::channels::{self, Ceiling, Post, Press, Reader, Setup};
use crate::engine::Engine;
use crate::manager::may_manage;
use sepia_gateway::{hosts, keys};
use send::Target;
use serde_json::{Value, json};
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};

pub use send::deliver;

const LONGEST_BODY: u64 = 1024 * 1024;
/// How long a code for linking yourself lasts.
const CODE_MINUTES: i32 = 15;
const TABLES: CarrierTables = CarrierTables { carrier: "teams", links_table: "sepia.teams_links", user_col: "aad_object_id", messages_table: "sepia.teams_messages", cursor_key: "teams_cursor" };
/// The channel the Bot Framework names Teams by. Anything else it sends, such as Web Chat, isn't Teams.
const MSTEAMS: &str = "msteams";
/// The Bot Framework's OpenID metadata, which names the keys that sign what Teams sends. It's fixed, so no setting can
/// point it at keys someone else holds.
pub const OPENID_URL: &str = "https://login.botframework.com/v1/.well-known/openidconfiguration";
/// Where the OpenID metadata and its keys may be.
pub const OPENID_HOSTS: &[&str] = &["login.botframework.com"];
/// The Bot Connector, the only host the token goes to.
pub const SERVICE_HOSTS: &[&str] = &["smba.trafficmanager.net"];
const DEFAULT_SERVICE: &str = "https://smba.trafficmanager.net/teams";
/// Microsoft's sign-in, the only host the client secret goes to.
pub const LOGIN_HOSTS: &[&str] = &["login.microsoftonline.com"];
pub(crate) const DEFAULT_LOGIN: &str = "https://login.microsoftonline.com";

/// A shared channel Sepia posts to, as settings set it up.
#[derive(Debug, Clone)]
pub struct Shared {
    /// Teams' id for it, such as 19:abc123@thread.tacv2.
    pub id: String,
    /// What people call it, such as Buyers > General, for settings.
    pub name: String,
    /// Its ceiling, already under the tenant's.
    pub ceiling: Ceiling,
    /// The team whose new work it gets, if any.
    pub team: Option<String>,
    /// Whether it gets decisions waiting.
    pub decisions: bool,
}

/// How a firm's Teams is set up. The app id, tenant and client secret are only named, by the variables that hold them.
#[derive(Debug, Clone)]
pub struct Config {
    pub app_id_env: String,
    pub tenant_env: String,
    pub client_secret_env: String,
    /// The app id, tenant and secret pasted in Settings, opened from their seals for Teams alone. They never print.
    sealed: [Option<keys::Opened>; 3],
    /// Sepia's own address, for links in messages.
    pub app_url: String,
    /// The Bot Connector, where messages are posted. Tests point it at a local fake.
    pub service_url: String,
    /// Microsoft's sign-in, where Sepia gets a token as its app.
    pub login_url: String,
    /// The Bot Framework's OpenID metadata, which names the keys it signs activities with.
    pub openid_url: String,
    /// Whether approving from Teams counts as the person's eyes. Off unless the firm turns it on.
    pub approve_from_teams: bool,
    /// How close to its due date work counts as near due.
    pub near_due_hours: i64,
    /// The hour, in UTC, after which a day's digest goes out.
    pub digest_hour: i64,
    /// The tenant's ceiling. Until one is set, it's the lowest level with no compartments.
    pub ceiling: Ceiling,
    pub ceiling_set: bool,
    pub channels: Vec<Shared>,
}

/// What Teams' sealed keys open for.
pub const USE: &str = "teams";

/// A setting's value, read only from a variable named `SEPIA_KEY_*`, which wins, or as it was sealed for Teams.
fn from_env(name: &str, sealed: &Option<keys::Opened>) -> Option<String> {
    keys::value(name).or_else(|| sealed.as_ref().map(|o| o.0.clone()))
}

impl Config {
    /// A shared channel, if it's set up.
    pub fn shared(&self, channel: &str) -> Option<&Shared> {
        self.channels.iter().find(|c| c.id == channel)
    }

    fn setup(&self) -> Setup<'_> {
        Setup { through: "teams", app_url: &self.app_url, decide_here: self.approve_from_teams }
    }

    pub(crate) fn app_id(&self) -> Option<String> {
        from_env(&self.app_id_env, &self.sealed[0])
    }

    pub fn tenant(&self) -> Option<String> {
        from_env(&self.tenant_env, &self.sealed[1])
    }

    /// The client secret, only while sign-in and the Bot Connector are Microsoft's own, so neither it nor the token it
    /// gets is ever sent anywhere else, whatever was saved before.
    fn secret(&self) -> Option<String> {
        if !hosts::allowed(&self.login_url, LOGIN_HOSTS) || !hosts::allowed(&self.service_url, SERVICE_HOSTS) {
            return None;
        }
        from_env(&self.client_secret_env, &self.sealed[2])
    }

    /// Where the keys that sign what Teams sends are named: the Bot Framework's own metadata, or a local fake where
    /// local services are allowed. `None` if settings saved before this rule name anywhere else.
    pub fn openid(&self) -> Option<&str> {
        openid_allowed(&self.openid_url).then_some(self.openid_url.as_str())
    }

    /// Whether Sepia can post here: its app id, tenant and client secret are where settings say.
    pub fn can_post(&self) -> bool {
        self.app_id().is_some() && self.tenant().is_some() && self.secret().is_some()
    }
}

/// Teams as a carrier of pings: who's linked, posting once by key, and its ceiling.
impl channels::Carrier for Config {
    fn shape(&self) -> Setup<'_> {
        self.setup()
    }

    fn ceiling(&self) -> &Ceiling {
        &self.ceiling
    }

    fn address(&self, engine: &mut Engine<'_>, person: &str) -> Option<String> {
        engine.client.query_opt("SELECT aad_object_id FROM sepia.teams_links WHERE person = $1 AND linked_by = person", &[&person]).ok().flatten().map(|r| r.get(0))
    }

    fn queue(&self, engine: &mut Engine<'_>, key: &str, reader: &Actor, to: &str, kind: &str, post: &Post) -> bool {
        queue_post(engine, key, Some(&Reader::Person(reader)), to, Target::default(), kind, post)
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

/// Teams as set up in settings, if it is. A ceiling the model doesn't have any more counts as the lowest, and a
/// channel whose ceiling can't be read isn't posted to.
pub fn config(engine: &mut Engine<'_>) -> Option<Config> {
    let row = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'teams'", &[]).ok().flatten()?;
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
    let url = |k: &str, default: &str| v[k].as_str().unwrap_or(default).trim_end_matches('/').to_string();
    let names = [v["app_id_env"].as_str()?.to_string(), v["tenant_env"].as_str()?.to_string(), v["client_secret_env"].as_str()?.to_string()];
    let sealed = names.clone().map(|n| keys::open_sealed(&mut engine.client, &n, USE).map(keys::Opened));
    let [app_id_env, tenant_env, client_secret_env] = names;
    Some(Config {
        app_id_env,
        tenant_env,
        client_secret_env,
        sealed,
        app_url: v["app_url"].as_str()?.trim_end_matches('/').to_string(),
        service_url: url("service_url", DEFAULT_SERVICE),
        login_url: url("login_url", DEFAULT_LOGIN),
        openid_url: v["openid_url"].as_str().unwrap_or(OPENID_URL).to_string(),
        approve_from_teams: v["approve_from_teams"].as_bool().unwrap_or(false),
        near_due_hours: v["near_due_hours"].as_i64().unwrap_or(24),
        digest_hour: v["digest_hour"].as_i64().unwrap_or(7),
        ceiling_set: parsed.is_some(),
        ceiling,
        channels,
    })
}

/// Whether the OpenID metadata may be read from here: the fixed address, or this machine where local services are
/// allowed.
fn openid_allowed(url: &str) -> bool {
    url == OPENID_URL || (hosts::is_local_url(url) && hosts::allowed(url, &[]))
}

/// Text a person wrote in Teams, as plain words: mentions (`<at>Sepia</at>`) and any HTML taken out.
fn words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // A mention, with its name, isn't part of what was said.
    while let Some(start) = rest.find("<at>") {
        out.push_str(&rest[..start]);
        rest = rest[start..].find("</at>").map(|end| &rest[start + end + 5..]).unwrap_or("");
    }
    out.push_str(rest);
    let mut plain = String::with_capacity(out.len());
    let mut in_tag = false;
    for c in out.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => plain.push(c),
            _ => {}
        }
    }
    plain.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&").trim().to_string()
}

// Linking

/// The person a Teams user is linked to, by their AAD object id, as their account stands now. A disabled account, or
/// one that isn't a person, is as good as unlinked.
/// Only a link the person made themselves, with a code, counts: one someone else made before links waited for a code
/// is as good as unlinked, everywhere Sepia acts as them or posts to them.
pub fn linked_person(engine: &mut Engine<'_>, aad: &str) -> Option<Actor> {
    if aad.is_empty() {
        return None;
    }
    let row = engine.client.query_opt("SELECT person FROM sepia.teams_links WHERE aad_object_id = $1 AND linked_by = person", &[&aad]).ok().flatten()?;
    let person: String = row.get(0);
    let actor = actors::current(&mut engine.client, &engine.compiled.ontology, &person).ok()?;
    (actor.kind == "person").then_some(actor)
}

fn set_link(engine: &mut Engine<'_>, person: &str, aad: &str, chat: Option<(&str, &str)>, by: &str) -> Result<(), String> {
    let (teams_user, conversation) = (chat.map(|c| c.0), chat.map(|c| c.1));
    let mut txn = engine.client.transaction().map_err(|e| e.to_string())?;
    txn.execute("DELETE FROM sepia.teams_links WHERE person = $1 OR aad_object_id = $2", &[&person, &aad]).map_err(|e| e.to_string())?;
    txn.execute(
        "INSERT INTO sepia.teams_links (person, aad_object_id, teams_user, conversation, linked_by) VALUES ($1, $2, $3, $4, $5)",
        &[&person, &aad, &teams_user, &conversation, &by],
    )
    .map_err(|e| e.to_string())?;
    txn.commit().map_err(|e| e.to_string())
}

/// Links whoever sent a code from Teams to the person the code was made for. A code works once.
fn link_with_code(engine: &mut Engine<'_>, aad: &str, chat: Option<(&str, &str)>, code: &str) -> Result<String, String> {
    let wrong = "That code doesn't work. Codes last 15 minutes and work once. Make a new one in Sepia, under Settings, Teams.";
    let code = code.trim().to_uppercase();
    if code.is_empty() || aad.is_empty() {
        return Err(wrong.to_string());
    }
    let row = engine.client.query_opt("DELETE FROM sepia.teams_codes WHERE code_hash = $1 RETURNING person, ends_at > now()", &[&hash(&code)]).map_err(|e| e.to_string())?;
    let Some((person, true)) = row.map(|r| (r.get::<_, String>(0), r.get::<_, bool>(1))) else {
        channels::audit_line(engine, "teams", None, "link_with_code", &json!({ "aad_object_id": aad }), "refused");
        return Err(wrong.to_string());
    };
    set_link(engine, &person, aad, chat, &person)?;
    channels::linked_with_code(engine, "teams", &person, aad);
    Ok(person)
}

/// An Azure AD object id: a GUID, such as 00000000-0000-0000-0000-000000000000.
fn is_object_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.len() == 5 && parts.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| p.len() == n && p.chars().all(|c| c.is_ascii_hexdigit()))
}

const HOW_TO_LINK: &str = "This Teams account isn't linked to Sepia, so Sepia shows you nothing here. To link it, sign in to Sepia, open Settings, then Teams, make a code, and send `link CODE` to Sepia in its chat here.";

const HELP: &str = "Ask me anything about what you can read in Sepia, such as `which orders are late?`, or send `queue` for what waits on your choice. Answers come to you alone, in this chat.";

// Settings

/// Puts a look or a change on the record, as settings do.
fn audit(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value, outcome: &str) -> bool {
    common::audit(engine, "teams", actor, what, args, outcome)
}


/// What Teams' settings show: for anyone, whether it's set up and whether they're linked; for someone who may manage,
/// how it's set up, who's linked, and how sending is going.
pub fn read(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Teams is linked to people.");
    }
    let manager = may_manage(engine, actor);
    if !audit(engine, actor, "read", &json!({}), "ok") {
        return refused("failed", "This couldn't be put on the record, so it isn't shown.");
    }
    let cfg = config(engine);
    let mine = engine.client.query_opt("SELECT aad_object_id, digest FROM sepia.teams_links WHERE person = $1 AND linked_by = person", &[&actor.id]).ok().flatten();
    let ontology = &engine.compiled.ontology;
    let mut out = json!({
        "configured": cfg.is_some(),
        "approve_from_teams": cfg.as_ref().is_some_and(|c| c.approve_from_teams),
        "me": mine.map(|r| json!({ "aad_object_id": r.get::<_, String>(0), "digest": r.get::<_, bool>(1) })),
        // A link someone asked for, waiting for this person's code.
        "asked": channels::asked_of(engine, "teams", &actor.id),
        "may_manage": manager,
        // What may be posted, so everyone knows Teams may show them less than Sepia does.
        "ceiling": cfg.as_ref().map(|c| c.ceiling.to_json(ontology)),
        "ceiling_is_set": cfg.as_ref().is_some_and(|c| c.ceiling_set),
    });
    if manager {
        out["levels"] = json!(ontology.levels);
        out["compartments"] = json!(ontology.compartments);
        out["setup"] = json!(cfg.as_ref().map(|c| json!({
            "app_id_env": c.app_id_env, "app_id_is_set": c.app_id().is_some(),
            "tenant_env": c.tenant_env, "tenant_is_set": c.tenant().is_some(),
            "client_secret_env": c.client_secret_env, "secret_is_set": c.secret().is_some(),
            "app_url": c.app_url, "service_url": c.service_url, "login_url": c.login_url, "openid_url": c.openid_url,
            "approve_from_teams": c.approve_from_teams, "near_due_hours": c.near_due_hours, "digest_hour": c.digest_hour,
            "sign_in_problem": send::sign_in_problem(c),
        })));
        out["channels"] = json!(cfg.as_ref().map(|c| c.channels.iter().map(|ch| json!({
            "id": ch.id, "name": ch.name, "ceiling": ch.ceiling.to_json(ontology), "team": ch.team, "decisions": ch.decisions,
        })).collect::<Vec<_>>()).unwrap_or_default());
        let links = engine.client.query("SELECT person, aad_object_id, conversation IS NOT NULL, digest, linked_by, linked_at::text FROM sepia.teams_links ORDER BY person", &[]).unwrap_or_default();
        out["links"] = json!(links
            .iter()
            .map(|r| json!({ "person": r.get::<_, String>(0), "aad_object_id": r.get::<_, String>(1), "chat_open": r.get::<_, bool>(2), "digest": r.get::<_, bool>(3), "linked_by": r.get::<_, String>(4), "linked_at": r.get::<_, String>(5) }))
            .collect::<Vec<_>>());
        out["asks"] = json!(channels::asks(engine, "teams"));
        let counts = engine.client.query("SELECT state, count(*) FROM sepia.teams_messages GROUP BY state", &[]).unwrap_or_default();
        out["messages"] = Value::Object(counts.iter().map(|r| (r.get::<_, String>(0), json!(r.get::<_, i64>(1)))).collect());
    }
    out
}

/// One change. `do` says which. Anyone: `code` (to link themselves from Teams), `unlink`, `digest`. Someone who may
/// manage: `set_config` (only the fields given change, and `null` removes Teams), `link` (asks for a link, which waits
/// for the person's code) and `unlink` for a person, `set_channel` (a shared channel, its ceiling and what it gets) and
/// `remove_channel`.
pub fn change(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if actor.kind != "person" || actor.via.is_some() {
        return refused("people_only", "Teams is linked to people.");
    }
    let what = body["do"].as_str().unwrap_or_default().to_string();
    let for_managers = matches!(what.as_str(), "set_config" | "link" | "set_channel" | "remove_channel") || (what == "unlink" && body["person"].as_str().is_some_and(|p| p != actor.id));
    let recorded = on_the_record(body);
    if for_managers && !may_manage(engine, actor) {
        audit(engine, actor, &what, &recorded, "refused");
        return refused("not_a_manager", "Setting up Teams, and asking to link someone else, are for people who may manage.");
    }
    if !audit(engine, actor, &what, &recorded, "ok") {
        return refused("failed", "This couldn't be put on the record, so it wasn't done.");
    }
    let done: Result<Value, String> = match what.as_str() {
        "code" => (|| {
            let code = new_code()?;
            engine.client.execute("DELETE FROM sepia.teams_codes WHERE person = $1 OR ends_at < now()", &[&actor.id]).map_err(|e| e.to_string())?;
            engine
                .client
                .execute(&format!("INSERT INTO sepia.teams_codes (code_hash, person, ends_at) VALUES ($1, $2, now() + interval '{CODE_MINUTES} minutes')"), &[&hash(&code), &actor.id])
                .map_err(|e| e.to_string())?;
            Ok(json!({ "code": code, "minutes": CODE_MINUTES, "send": format!("link {code}") }))
        })(),
        "digest" => {
            let on = body["on"].as_bool().unwrap_or(false);
            match engine.client.execute("UPDATE sepia.teams_links SET digest = $2 WHERE person = $1", &[&actor.id, &on]) {
                Ok(1) => Ok(json!({ "digest": on })),
                Ok(_) => Err("Link your Teams account first.".to_string()),
                Err(e) => Err(e.to_string()),
            }
        }
        "unlink" => {
            let person = body["person"].as_str().unwrap_or(&actor.id).to_string();
            channels::drop_ask(engine, "teams", &person);
            engine.client.execute("DELETE FROM sepia.teams_links WHERE person = $1", &[&person]).map(|n| json!({ "unlinked": person, "found": n > 0 })).map_err(|e| e.to_string())
        }
        "link" => (|| {
            let person = body["person"].as_str().unwrap_or_default();
            let aad = body["aad_object_id"].as_str().map(str::trim).unwrap_or_default().to_lowercase();
            if !is_object_id(&aad) {
                return Err("A Teams user is linked by their Azure AD object id, such as 00000000-0000-0000-0000-000000000000. It's the person's Object ID in Microsoft Entra, under Users.".to_string());
            }
            let is_person = engine.client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person'", &[&person]).map_err(|e| e.to_string())?.is_some();
            if !is_person {
                return Err(format!("There's no person called `{person}`."));
            }
            // Asked, not linked: the person confirms it with a code from that account.
            channels::ask_to_link(engine, "teams", person, &aad, "", &actor.id)
        })(),
        "set_config" => set_config(engine, &body["teams"]),
        "set_channel" => set_channel(engine, &body["channel"]),
        "remove_channel" => remove_channel(engine, body["id"].as_str().unwrap_or_default()),
        _ => Err("That isn't a change Teams' settings make.".to_string()),
    };
    done.unwrap_or_else(|why| refused("refused", why))
}

/// A change as the audit log keeps it, without anything pasted where a variable's name goes.
fn on_the_record(body: &Value) -> Value {
    channels::on_the_record(body, "teams", &["app_id_env", "tenant_env", "client_secret_env"])
}

const FIELDS: &[&str] = &["found", "app_id_env", "tenant_env", "client_secret_env", "app_url", "service_url", "login_url", "openid_url", "approve_from_teams", "near_due_hours", "digest_hour", "ceiling"];

pub(crate) fn set_config(engine: &mut Engine<'_>, given: &Value) -> Result<Value, String> {
    if given.is_null() {
        engine.client.execute("DELETE FROM sepia.settings WHERE key = 'teams'", &[]).map_err(|e| e.to_string())?;
        return Ok(json!({ "teams": null }));
    }
    let Some(given) = given.as_object() else { return Err("Give `teams` as an object, or null to remove it.".to_string()) };
    let stored = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'teams'", &[]).map_err(|e| e.to_string())?.map(|r| r.get::<_, Value>(0)).unwrap_or_else(|| json!({}));
    let mut merged = stored.as_object().cloned().unwrap_or_default();
    for (k, v) in given {
        if !FIELDS.contains(&k.as_str()) {
            return Err(format!("`{k}` isn't part of Teams' setup. Shared channels are set with `set_channel`."));
        }
        let v = if let Value::String(s) = v { json!(s.trim()) } else { v.clone() };
        merged.insert(k.clone(), v);
    }
    let text = |k: &str| merged.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    for (k, example) in [("app_id_env", "SEPIA_KEY_TEAMS_APP_ID"), ("tenant_env", "SEPIA_KEY_TEAMS_TENANT_ID"), ("client_secret_env", "SEPIA_KEY_TEAMS_CLIENT_SECRET")] {
        if !keys::may_read(&text(k)) {
            // Said without echoing what was given, in case it's the value itself.
            return Err(keys::why_not(k, example));
        }
    }
    let app_url = text("app_url");
    if !channels::sepia_address(&app_url) || app_url.contains(['|', '<', '>', ' ', '"']) {
        return Err("`app_url` is Sepia's own address, with https unless it's on this machine.".to_string());
    }
    for (k, what, default, allowed) in [("service_url", "the Bot Connector", DEFAULT_SERVICE, SERVICE_HOSTS), ("login_url", "Microsoft's sign-in", DEFAULT_LOGIN, LOGIN_HOSTS)] {
        if merged.get(k).is_some_and(|u| !u.is_null()) && !hosts::allowed(&text(k), allowed) {
            return Err(hosts::why_not(k, what, default));
        }
    }
    // The keys that sign what Teams sends are the Bot Framework's own, so their address can't be changed.
    if merged.get("openid_url").is_some_and(|u| !u.is_null()) && !openid_allowed(&text("openid_url")) {
        return Err(format!("`openid_url` is fixed: the Bot Framework's OpenID metadata, {OPENID_URL}. Leave it out. A local fake, for tests, works only when {}=1 is set where Sepia runs.", hosts::ALLOW_LOCAL));
    }
    if merged.get("approve_from_teams").is_some_and(|v| !v.is_boolean()) {
        return Err("`approve_from_teams` is true or false.".to_string());
    }
    if merged.get("near_due_hours").is_some_and(|v| !v.as_i64().is_some_and(|h| (1..=24 * 14).contains(&h))) {
        return Err("`near_due_hours` is from 1 to 336.".to_string());
    }
    if merged.get("digest_hour").is_some_and(|v| !v.as_i64().is_some_and(|h| (0..24).contains(&h))) {
        return Err("`digest_hour` is an hour of the day in UTC, from 0 to 23.".to_string());
    }
    // The tenant's ceiling is what may leave Sepia for Teams, so Teams isn't set up without one.
    let ceiling = Ceiling::parse(&engine.compiled.ontology, merged.get("ceiling").unwrap_or(&Value::Null))
        .map_err(|why| format!("Give the tenant a `ceiling`: the highest level and the compartments that may be posted to Teams. {why}"))?;
    merged.insert("ceiling".to_string(), ceiling.to_json(&engine.compiled.ontology));
    let value = Value::Object(merged);
    engine
        .client
        .execute("INSERT INTO sepia.settings (key, value) VALUES ('teams', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&value])
        .map_err(|e| e.to_string())?;
    Ok(json!({ "teams": value }))
}

/// Whether this is a Teams channel's id, such as 19:abc123@thread.tacv2.
fn is_channel_id(id: &str) -> bool {
    id.len() > 12 && id.len() <= 200 && id.starts_with("19:") && id.contains("@thread.") && id.chars().all(|c| c.is_ascii_alphanumeric() || ":@._-".contains(c))
}

/// Adds a shared channel, or changes one: its id, its name, its ceiling, which can't be above the tenant's, the team
/// whose new work it gets, and whether it gets decisions waiting.
pub(crate) fn set_channel(engine: &mut Engine<'_>, given: &Value) -> Result<Value, String> {
    let Some(cfg) = config(engine) else { return Err("Set Teams up first.".to_string()) };
    let id = given["id"].as_str().map(str::trim).unwrap_or_default().to_string();
    if !is_channel_id(&id) {
        return Err("A channel's id starts with 19: and ends with @thread.tacv2, such as 19:abc123@thread.tacv2. In Teams, it's in the link from the channel's menu, Get link to channel.".to_string());
    }
    let name = given["name"].as_str().map(str::trim).unwrap_or_default().to_string();
    if name.chars().count() > 80 {
        return Err("A channel's name is at most 80 characters.".to_string());
    }
    let ontology = &engine.compiled.ontology;
    let ceiling = Ceiling::parse(ontology, &given["ceiling"]).map_err(|why| format!("Give the channel a `ceiling`: what everyone in it may be shown. {why}"))?;
    if !ceiling.within(&cfg.ceiling) {
        return Err(format!(
            "A channel's ceiling can't be above the tenant's, which is {} with {}. Lower the channel's, or raise the tenant's first.",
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
    let mut stored = engine.client.query_one("SELECT value FROM sepia.settings WHERE key = 'teams'", &[]).map_err(|e| e.to_string())?.get::<_, Value>(0);
    let mut channels: Vec<Value> = stored["channels"].as_array().cloned().unwrap_or_default().into_iter().filter(|c| c["id"] != json!(id)).collect();
    channels.push(channel.clone());
    stored["channels"] = json!(channels);
    engine.client.execute("UPDATE sepia.settings SET value = $1 WHERE key = 'teams'", &[&stored]).map_err(|e| e.to_string())?;
    Ok(json!({ "channel": channel }))
}

fn remove_channel(engine: &mut Engine<'_>, id: &str) -> Result<Value, String> {
    let Some(row) = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'teams'", &[]).map_err(|e| e.to_string())? else {
        return Err("Teams isn't set up.".to_string());
    };
    let mut stored: Value = row.get(0);
    let before = stored["channels"].as_array().map(Vec::len).unwrap_or(0);
    let channels: Vec<Value> = stored["channels"].as_array().cloned().unwrap_or_default().into_iter().filter(|c| c["id"] != json!(id)).collect();
    let found = channels.len() < before;
    stored["channels"] = json!(channels);
    engine.client.execute("UPDATE sepia.settings SET value = $1 WHERE key = 'teams'", &[&stored]).map_err(|e| e.to_string())?;
    Ok(json!({ "removed": id, "found": found }))
}

// What Teams sends

fn respond(request: tiny_http::Request, status: u16, body: &Value) {
    let response = tiny_http::Response::from_string(body.to_string())
        .with_status_code(status)
        .with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").expect("a valid header"));
    let _ = request.respond(response);
}

/// An activity the Bot Framework can't be shown to have sent, or one for another tenant, is on the record as refused,
/// like a call with a bad token.
fn audit_refused(engine: &mut Engine<'_>, why: &str) {
    let (version, args) = (engine.compiled.version.clone(), json!({ "why": why }));
    let entry = crate::audit::Entry { actor_id: "unknown", level: -1, model_version: &version, tool: "teams.messages", args: &args, outcome: "refused", through: Some("teams"), ..Default::default() };
    let _ = engine.audit(&entry);
}

/// Holds a place for one question, for as long as it runs, as `/api/copilot` does.
struct Place<'c>(&'c AtomicUsize);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One activity Teams sent, as far as Sepia reads it.
struct Activity<'a> {
    v: &'a Value,
    /// Their AAD object id: whom Sepia knows them by.
    aad: String,
    /// The Bot Framework's id for them (29:...).
    user: String,
    conversation: String,
    /// personal, channel or groupChat.
    kind: String,
    /// A key for it, the same each time Teams sends it.
    key: String,
}

impl Activity<'_> {
    fn personal(&self) -> bool {
        self.kind == "personal"
    }

    /// Where to answer someone who isn't linked: in the chat they wrote from if it's theirs alone, or a new one.
    fn to_stranger(&self) -> Target<'_> {
        Target { conversation: self.personal().then_some(self.conversation.as_str()), replaces: None }
    }
}

/// What Teams sends to `/api/teams/messages`, Sepia's messaging endpoint for the Bot Framework. Nothing is read or done
/// until the activity is shown to be the Bot Framework's own, for this bot and this firm's tenant.
pub fn inbound(engine: &mut Engine<'_>, mut request: tiny_http::Request, asking: &AtomicUsize, most_asking: usize) {
    let mut body = String::new();
    if request.as_reader().take(LONGEST_BODY + 1).read_to_string(&mut body).is_err() || body.len() as u64 > LONGEST_BODY {
        return respond(request, 400, &json!({ "error": "bad_request" }));
    }
    let Some(cfg) = config(engine) else {
        return respond(request, 404, &json!({ "error": "not_found", "message": "Teams isn't set up here." }));
    };
    let (Some(app_id), Some(tenant)) = (cfg.app_id(), cfg.tenant()) else {
        audit_refused(engine, "not_set_up");
        return respond(request, 503, &json!({ "error": "not_set_up", "message": "Teams' app id or tenant isn't set where settings say." }));
    };
    let Some(openid) = cfg.openid() else {
        audit_refused(engine, "openid_url_not_allowed");
        return respond(request, 503, &json!({ "error": "not_set_up", "message": "Teams' settings name OpenID metadata other than the Bot Framework's. Remove `openid_url` from Teams' settings." }));
    };
    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let expect = verify::Expect { metadata: openid, app_id: &app_id, service_url: v["serviceUrl"].as_str().unwrap_or_default(), channel: v["channelId"].as_str().unwrap_or_default() };
    if let Err(why) = verify::verify(header(&request, "Authorization"), &expect) {
        audit_refused(engine, why);
        return respond(request, 401, &json!({ "error": "not_from_the_bot_framework" }));
    }
    // Verified, but for this firm's tenant, and from Teams, or it's ignored.
    let from_tenant = v["channelData"]["tenant"]["id"].as_str().or(v["conversation"]["tenantId"].as_str()).unwrap_or_default();
    if !from_tenant.eq_ignore_ascii_case(&tenant) || v["channelId"] != MSTEAMS {
        audit_refused(engine, "wrong_tenant");
        return respond(request, 200, &json!({}));
    }
    let conversation = v["conversation"]["id"].as_str().unwrap_or_default().to_string();
    let activity = Activity {
        v: &v,
        aad: v["from"]["aadObjectId"].as_str().unwrap_or_default().to_lowercase(),
        user: v["from"]["id"].as_str().unwrap_or_default().to_string(),
        key: hash(&format!("{conversation}\n{}", v["id"].as_str().unwrap_or_default()))[..32].to_string(),
        kind: v["conversation"]["conversationType"].as_str().unwrap_or("personal").to_string(),
        conversation,
    };
    // An activity is taken once, as Discord's interactions are. The same one again is someone sending it again.
    let first = v["id"].as_str().is_some_and(|id| !id.is_empty())
        && engine.client.execute("INSERT INTO sepia.teams_activities (key) VALUES ($1) ON CONFLICT (key) DO NOTHING", &[&activity.key]).is_ok_and(|n| n == 1);
    if !first {
        audit_refused(engine, "replayed");
        return respond(request, 401, &json!({ "error": "seen_before" }));
    }
    remember_chat(engine, &activity);
    match v["type"].as_str().unwrap_or_default() {
        "message" if v["value"].is_object() => {
            let data = &v["value"];
            let (name, value) = (data["sepia"].as_str().unwrap_or_default(), data["value"].as_str().unwrap_or_default());
            // What it changes is done before Teams is answered, which is quick, and what's posted after.
            pressed(engine, &cfg, &activity, name, value, data["note"].as_str());
            respond(request, 200, &json!({}));
            deliver(engine);
        }
        "message" => {
            // The Bot Framework doesn't wait long, so it gets its answer before anything slow.
            respond(request, 200, &json!({}));
            message(engine, &cfg, &activity, asking, most_asking);
            deliver(engine);
        }
        // A card's Action.Execute comes as an invoke, which Teams wants answered with what to say.
        "invoke" if v["name"] == "adaptiveCard/action" => {
            let action = &v["value"]["action"];
            let (name, value) = (action["verb"].as_str().unwrap_or_default(), action["data"]["value"].as_str().unwrap_or_default());
            pressed(engine, &cfg, &activity, name, value, action["data"]["note"].as_str());
            respond(request, 200, &json!({ "statusCode": 200, "type": "application/vnd.microsoft.activity.message", "value": "Done. What came of it is in your chat with Sepia." }));
            deliver(engine);
        }
        _ => respond(request, 200, &json!({})),
    }
}

/// A linked person's chat with Sepia, kept from whatever they send there, so Sepia can write to them first.
fn remember_chat(engine: &mut Engine<'_>, activity: &Activity<'_>) {
    if !activity.personal() || activity.aad.is_empty() || activity.conversation.is_empty() || !activity.user.starts_with("29:") {
        return;
    }
    let _ = engine.client.execute(
        "UPDATE sepia.teams_links SET teams_user = $2, conversation = $3 WHERE aad_object_id = $1 AND (conversation IS DISTINCT FROM $3 OR teams_user IS DISTINCT FROM $2)",
        &[&activity.aad, &activity.user, &activity.conversation],
    );
}

/// A post to someone or somewhere, through the send-once table.
fn queue_post(engine: &mut Engine<'_>, key: &str, reader: Option<&Reader<'_>>, to: &str, target: Target<'_>, kind: &str, post: &Post) -> bool {
    send::queue(engine, key, reader, to, target, kind, &render::activity(post))
}

/// A message of Sepia's own words. `person` is whom it's for, when it's for someone linked, and it goes to their chat
/// with Sepia; text that shows nothing from Sepia, such as how to link, can go to anyone.
fn queue_text(engine: &mut Engine<'_>, key: &str, to: &str, target: Target<'_>, person: Option<&Actor>, kind: &str, text: &str) {
    let reader = person.map(Reader::Person);
    queue_post(engine, key, reader.as_ref(), to, target, kind, &Post::text(kind, text));
}

/// The question a message Sepia sent this Teams user asked, found by the message's own id.
fn question_sent(engine: &mut Engine<'_>, aad: &str, activity: &str) -> Option<i64> {
    if activity.is_empty() || aad.is_empty() {
        return None;
    }
    let row = engine.client.query_opt("SELECT key FROM sepia.teams_messages WHERE activity = $1 AND to_user = $2 AND kind = 'question' AND state = 'sent'", &[&activity, &aad]).ok().flatten()?;
    channels::question_of(&row.get::<_, String>(0))
}

/// The message a reply quotes, and what the reply says beside the quote. Teams marks a reply with a quote of the
/// message, `<blockquote itemtype="http://schema.skype.com/Reply" itemid="ID">`, in the HTML it sends with it.
fn quoted(v: &Value) -> Option<(String, String)> {
    let html = v["attachments"].as_array()?.iter().find(|a| a["contentType"] == "text/html")?["content"].as_str()?.to_string();
    let start = html.find("schema.skype.com/Reply")?;
    let from = html[..start].rfind("<blockquote")?;
    let tag_end = from + html[from..].find('>')?;
    let id = html[from..tag_end].split("itemid=\"").nth(1)?.split('"').next()?.to_string();
    let after = html[tag_end..].find("</blockquote>").map(|i| &html[tag_end + i + "</blockquote>".len()..]).unwrap_or("");
    Some((id, words(after)))
}

/// A reply to a question Sepia asked: the person's answer, sent as them. Returns false if it doesn't reply to a
/// question sent to them, so the message is read as anything else said to Sepia.
fn replied(engine: &mut Engine<'_>, cfg: &Config, activity: &Activity<'_>, text: &str) -> bool {
    let (answered, said) = match quoted(activity.v) {
        Some((id, said)) => (id, said),
        None => (activity.v["replyToId"].as_str().unwrap_or_default().to_string(), text.to_string()),
    };
    let Some(question) = question_sent(engine, &activity.aad, &answered) else { return false };
    let key = &activity.key;
    let Some(person) = linked_person(engine, &activity.aad) else {
        queue_text(engine, &format!("how-{key}"), &activity.user, activity.to_stranger(), None, "how_to_link", HOW_TO_LINK);
        return true;
    };
    let reader = cfg.ceiling.cap(&person);
    let setup = cfg.setup();
    let outcome = channels::answer(engine, &setup, &reader, question, &said);
    // The question is shown again as it now stands, with the answer, where it was asked.
    if let Some(post) = posts::question(engine, &setup, &reader, question) {
        let target = Target { conversation: Some(&activity.conversation), replaces: Some(&answered) };
        queue_post(engine, &format!("answered-{key}"), Some(&Reader::Person(&reader)), &activity.aad, target, "outcome", &post);
    }
    queue_text(engine, &format!("reply-{key}"), &activity.aad, Target::default(), Some(&reader), "outcome", &outcome);
    true
}

/// Someone wrote to Sepia: a code to link, a reply to a question, the queue, or a question for the copilot. In a
/// channel or a group chat it's a mention, and is answered in their own chat with Sepia, never where others read.
fn message(engine: &mut Engine<'_>, cfg: &Config, activity: &Activity<'_>, asking: &AtomicUsize, most_asking: usize) {
    if activity.user.starts_with("28:") || activity.aad.is_empty() {
        // Bots, Sepia included, aren't asked anything.
        return;
    }
    let text = words(activity.v["text"].as_str().unwrap_or_default());
    let key = &activity.key;
    if let Some(code) = text.strip_prefix("link ").or_else(|| text.strip_prefix("Link ")) {
        // A code links only from the chat with Sepia, so the chat it's linked with is theirs.
        let chat = activity.personal().then_some((activity.user.as_str(), activity.conversation.as_str()));
        let reply = match link_with_code(engine, &activity.aad, chat, code) {
            Ok(person) => format!("This Teams account is now linked to Sepia as {person}."),
            Err(why) => why,
        };
        return match linked_person(engine, &activity.aad) {
            Some(person) => queue_text(engine, &format!("link-{key}"), &activity.aad, Target::default(), Some(&person), "link", &reply),
            None => queue_text(engine, &format!("link-{key}"), &activity.user, activity.to_stranger(), None, "link", &reply),
        };
    }
    if activity.personal() && replied(engine, cfg, activity, &text) {
        return;
    }
    let Some(person) = linked_person(engine, &activity.aad) else {
        return queue_text(engine, &format!("how-{key}"), &activity.user, activity.to_stranger(), None, "how_to_link", HOW_TO_LINK);
    };
    if text.is_empty() || text.eq_ignore_ascii_case("help") {
        return queue_text(engine, &format!("help-{key}"), &activity.aad, Target::default(), Some(&person), "help", HELP);
    }
    if asks_for_queue(&text) {
        return show_queue(engine, cfg, &person, &activity.aad, &format!("queue-{key}"));
    }
    ask(engine, cfg, &person, &activity.aad, &text, key, asking, most_asking);
}

/// A person's one queue, in their chat with Sepia, read as them capped at the tenant's ceiling.
fn show_queue(engine: &mut Engine<'_>, cfg: &Config, person: &Actor, aad: &str, key: &str) {
    let reader = cfg.ceiling.cap(person);
    let post = posts::queue(engine, &cfg.setup(), &reader).unwrap_or_else(|| Post::text("queue", "Your queue couldn't be read just now. Try again, or open Decisions in Sepia."));
    queue_post(engine, key, Some(&Reader::Person(&reader)), aad, Target::default(), "queue", &post);
}

/// Asks the copilot as the linked person, capped at the tenant's ceiling, and posts the answer to them alone when it's
/// ready. An activity Teams sends again is answered once.
#[allow(clippy::too_many_arguments)]
fn ask(engine: &mut Engine<'_>, cfg: &Config, person: &Actor, aad: &str, question: &str, key: &str, asking: &AtomicUsize, most_asking: usize) {
    let reader = cfg.ceiling.cap(person);
    let answer_key = format!("answer-{key}");
    if !send::hold(engine, &answer_key, &reader, aad) {
        return;
    }
    if asking.fetch_add(1, Ordering::SeqCst) >= most_asking {
        asking.fetch_sub(1, Ordering::SeqCst);
        let body = render::activity(&Post::text("answer", "The copilot is busy with other questions. Ask again in a minute."));
        return send::fill(engine, &answer_key, &reader, &body);
    }
    let _place = Place(asking);
    engine.set_through(Some("teams"));
    let answer = crate::reason::ask(engine, &reader, question, None);
    engine.set_through(None);
    let capped = reader.clearance.level < person.clearance.level || reader.clearance.compartments.len() < person.clearance.compartments.len();
    let note = capped.then_some("Teams may only be shown part of what you can read, so this answer may know less than Sepia does.");
    let body = render::activity(&posts::answer(&cfg.app_url, question, &answer, note));
    send::fill(engine, &answer_key, &reader, &body);
}

/// A button pressed on one of Sepia's cards. It runs as the linked person, capped at the tenant's ceiling, through the
/// same tools and guard as the app. In their chat with Sepia, the card is then shown again as it now stands for them,
/// with what happened. In a shared channel, it's shown again as the channel reads it, and what happened goes to them
/// alone. A button that opens something sends it to them alone.
fn pressed(engine: &mut Engine<'_>, cfg: &Config, activity: &Activity<'_>, name: &str, value: &str, note: Option<&str>) {
    if activity.aad.is_empty() {
        return;
    }
    let key = format!("press-{}", activity.key);
    let Some(person) = linked_person(engine, &activity.aad) else {
        channels::audit_line(engine, "teams", None, "press", &json!({ "why": "not_linked", "aad_object_id": activity.aad, "action": name }), "refused");
        return queue_text(engine, &format!("how-{key}"), &activity.user, activity.to_stranger(), None, "how_to_link", HOW_TO_LINK);
    };
    let Some(press) = Press::from_named(name, value) else { return };
    let reader = cfg.ceiling.cap(&person);
    let me = Reader::Person(&reader);
    let setup = cfg.setup();
    let aad = activity.aad.as_str();
    let card = activity.v["replyToId"].as_str().unwrap_or_default();

    // Opening something sends it to whoever pressed, as they may read it here.
    if !press.changes() {
        let post = match &press {
            Press::Queue => posts::queue(engine, &setup, &reader),
            Press::Batch(key) => posts::batch(engine, &setup, &reader, key).or_else(|| Some(Post::text("batch", "Nothing in this batch waits on you any more."))),
            Press::Decision(id) => posts::decision(engine, &setup, &me, *id, false),
            Press::Work(id) => posts::work(engine, &setup, &me, *id, posts::Notice::Again),
            _ => None,
        };
        let post = post.unwrap_or_else(|| Post::text("gone", "That isn't there for you any more. It may have been decided, or you may not read it here."));
        queue_post(engine, &key, Some(&me), aad, Target::default(), "opened", &post);
        return;
    }

    // An answer is for the question the pressed card asked, as its id says, and only from whom it was sent to.
    if let Press::Answer(id) = &press
        && (!activity.personal() || question_sent(engine, aad, card) != Some(*id))
    {
        return queue_text(engine, &key, aad, Target::default(), Some(&reader), "outcome", "That answer couldn't be matched to the question it's for, so it wasn't sent. Answer it in Sepia, under All work.");
    }
    let note = note.map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    let outcome = channels::press(engine, &setup, &reader, &press, note);
    let outcome = if outcome.starts_with("Deciding from Teams is turned off") { format!("{outcome} Open Decisions: {}", posts::url(&cfg.app_url, &["decisions"])) } else { outcome };
    let shown = press.shown();
    let channel = activity.v["channelData"]["channel"]["id"].as_str().unwrap_or_default();
    let shared = (activity.kind == "channel").then(|| cfg.shared(channel)).flatten();
    if activity.personal() {
        let again = shown.as_ref().and_then(|s| posts::again(engine, &setup, &me, s, Some(&outcome)));
        match again {
            Some(post) if !card.is_empty() => {
                let target = Target { conversation: Some(&activity.conversation), replaces: Some(card) };
                queue_post(engine, &key, Some(&me), aad, target, "outcome", &post);
            }
            Some(post) => {
                queue_post(engine, &key, Some(&me), aad, Target::default(), "outcome", &post);
            }
            None => queue_text(engine, &key, aad, Target::default(), Some(&reader), "outcome", &outcome),
        }
    } else if let Some(shared) = shared {
        // Everyone in the channel sees the card, so it's shown again as the channel reads it, never as whoever
        // pressed. What came of it is theirs alone.
        let channel_reader = shared.ceiling.reader("teams", &shared.id);
        let them = Reader::Channel(&channel_reader);
        if !card.is_empty()
            && let Some(post) = shown.as_ref().and_then(|s| posts::again(engine, &setup, &them, s, None))
        {
            let target = Target { conversation: Some(&activity.conversation), replaces: Some(card) };
            queue_post(engine, &format!("{key}-channel"), Some(&them), &shared.id, target, "outcome", &post);
        }
        queue_text(engine, &key, aad, Target::default(), Some(&reader), "outcome", &outcome);
    } else {
        queue_text(engine, &key, aad, Target::default(), Some(&reader), "outcome", &outcome);
    }
}

// Notify

/// One round of notices: delegates to [`channels::common::run_round`], then delivers what's queued.
pub fn run_once(engine: &mut Engine<'_>) -> Value {
    let Some(cfg) = config(engine) else { return json!({ "teams": "not_set_up" }) };
    if !cfg.can_post() {
        return json!({ "teams": "no_app" });
    }
    let _ = engine.client.execute("DELETE FROM sepia.teams_activities WHERE seen_at < now() - interval '1 day'", &[]);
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
        |e, key, reader, to, kind, p| queue_post(e, key, Some(reader), to, Target::default(), kind, p),
        send::nothing,
    ) {
        Ok(n) => n,
        Err(err) => return json!({ "teams": err }),
    };
    let sent = deliver(engine);
    json!({ "queued": queued, "sent": sent })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_someone_wrote_is_read_as_plain_words() {
        assert_eq!(words("<at>Sepia</at> which orders are late?"), "which orders are late?");
        assert_eq!(words("<p>link ABC&amp;D</p>"), "link ABC&D");
        assert_eq!(words("queue"), "queue");
    }

    #[test]
    fn a_reply_names_the_message_it_quotes() {
        let v = json!({ "attachments": [{ "contentType": "text/html", "content": "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"1700000000123\"><strong>Sepia</strong><p>A question</p></blockquote><p>Yes, on Monday.</p>" }] });
        assert_eq!(quoted(&v), Some(("1700000000123".to_string(), "Yes, on Monday.".to_string())));
        assert_eq!(quoted(&json!({ "text": "hi" })), None);
    }

    #[test]
    fn ids_are_checked_for_their_shape() {
        assert!(is_object_id("6f1c2b3a-0d4e-4f5a-9b8c-7d6e5f4a3b2c"));
        assert!(!is_object_id("U012AB3CD") && !is_object_id("6f1c2b3a-0d4e-4f5a-9b8c"));
        assert!(is_channel_id("19:abc123def@thread.tacv2"));
        assert!(!is_channel_id("C012AB3CD") && !is_channel_id("19:abc def@thread.tacv2"));
    }
}
