//! Setups in Settings, each like Connect (the feel's "a normal person does a data engineer's
//! work"): Slack, Teams, Discord and Email on Channels, the model providers in Build's Studio, and the sign-in
//! providers on Access. Each is a tile and one sheet, which asks only for what Sepia can't find itself, checks it with
//! the system, and says in plain words what's wrong.
//!
//! - **Sealed.** A token, key or secret is pasted once and sealed with `SEPIA_SECRETS_KEY` (`sepia_gateway::keys`), in a
//!   slot named like the variable that would hold it, for the one use it was given for. The variable wins when it's
//!   set, so a key already set where Sepia runs keeps working and the sheet doesn't ask for it. Nothing here returns,
//!   logs or records a key: the record of each step names the setup and which fields were given, never their values,
//!   and what a system says back is kept only as a plain code. A key only goes to its own system's hosts, or to a local
//!   fake where `SEPIA_ALLOW_LOCAL_SERVICES=1` is set. Turning a setup off deletes its sealed keys.
//! - **Found, not asked.** Sepia finds the rest: Slack's workspace, channels and people by email from the bot token;
//!   Discord's bot and server; Teams' tenant from the firm's Microsoft domain; the mail server from the address; the
//!   models from a provider's key; a sign-in provider's issuer from its domain; and its own address from the browser.
//!   Only Teams needs Sepia on the internet, so only it checks Sepia's public address.
//! - **For whoever may manage.** Every read and change here is theirs, and on the record. Each person's own link and
//!   digest stay in Me.
//! - **The audit log's sink** is set up the same way on Access: the SIEM's address, pinned to its host and never a
//!   cloud's metadata service or inside the firm, and its bearer token or HMAC key, sealed for that host alone. Its check
//!   sends an empty batch, signed as every batch will be.

use crate::actors::Actor;
use crate::channels::{self, Ceiling};
use crate::engine::Engine;
use crate::manager::may_manage;
use crate::{discord, mail, oidc, slack, teams};
use sepia_gateway::{hosts, keys, sealed};
use sepia_search::embed::Embedder;
use sepia_search::index::LONGEST_INDEXED;
use sepia_search::local;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// The sink on Access that the audit log is sent to (`crate::audit`).
pub const SIEM: &str = "siem";

/// The slots each chat's keys are sealed in, named like the variables that win over them.
const SLACK_BOT: &str = "SEPIA_KEY_SLACK_BOT_TOKEN";
const SLACK_APP: &str = "SEPIA_KEY_SLACK_APP_TOKEN";
const SLACK_SIGNING: &str = "SEPIA_KEY_SLACK_SIGNING_SECRET";
const DISCORD_BOT: &str = "SEPIA_KEY_DISCORD_BOT_TOKEN";
const DISCORD_PUBLIC: &str = "SEPIA_KEY_DISCORD_PUBLIC_KEY";
const TEAMS_APP: &str = "SEPIA_KEY_TEAMS_APP_ID";
const TEAMS_TENANT: &str = "SEPIA_KEY_TEAMS_TENANT_ID";
const TEAMS_SECRET: &str = "SEPIA_KEY_TEAMS_CLIENT_SECRET";

/// What kind of setup it is, which says where its tile is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Chat,
    Mailbox,
    Model,
    SignIn,
    Siem,
}

/// One setup, described once: the keys it takes and the slots they're sealed in, and what checks it, turns it on and
/// turns it off. `change`, `read` and turning a setup off all go by this, so a new setup is one entry in `SETUPS` and
/// its own functions.
struct Setup {
    id: &'static str,
    kind: Kind,
    /// Each key that's pasted, as `(field, slot)`. Turning it on is refused before anything is checked when one is
    /// pasted and there's no `SEPIA_SECRETS_KEY` to seal it with, unless every slot's variable is already set.
    pasted: &'static [(&'static str, &'static str)],
    /// Every slot sealed for it, which turning it off forgets.
    sealed: &'static [&'static str],
    /// Checks what was given with the system, keeping nothing.
    check: Check,
    /// Checks it again, seals its keys and keeps its choices.
    turn_on: TurnOn,
    /// Forgets what it keeps beside its sealed keys. None for a model, which is removed from its row instead.
    clear: Option<Clear>,
    /// What its tile shows, for a chat.
    state: Option<State>,
}

/// Each is given the setup's id and the whole body: `fields`, `choices`, `origin` and Teams' `step`.
type Check = fn(&mut Engine<'_>, &str, &Value) -> Result<Value, Value>;
type TurnOn = fn(&mut Engine<'_>, &Actor, &str, &Value) -> Result<Value, Value>;
type Clear = fn(&mut Engine<'_>) -> Result<(), String>;
type State = fn(&mut Engine<'_>) -> Value;

const fn chat(id: &'static str, pasted: &'static [(&'static str, &'static str)], sealed: &'static [&'static str], check: Check, turn_on: TurnOn, clear: Clear, state: State) -> Setup {
    Setup { id, kind: Kind::Chat, pasted, sealed, check, turn_on, clear: Some(clear), state: Some(state) }
}

const fn model(id: &'static str) -> Setup {
    Setup { id, kind: Kind::Model, pasted: &[], sealed: &[], check: |e, id, body| check_model(e, id, &body["fields"]), turn_on: add_model, clear: None, state: None }
}

const fn sign_in(id: &'static str) -> Setup {
    Setup {
        id,
        kind: Kind::SignIn,
        pasted: &[("client_secret", oidc::SECRET_SLOT)],
        sealed: &[oidc::SECRET_SLOT],
        check: |_, id, body| check_sign_in(id, &body["fields"]),
        turn_on: on_sign_in,
        clear: Some(|engine| oidc::set_config(&mut engine.client, &Value::Null).map(drop)),
        state: None,
    }
}

/// Every setup, chats first, in the order their tiles are.
const SETUPS: [Setup; 25] = [
    chat("slack", &[("bot_token", SLACK_BOT), ("app_token", SLACK_APP)], &[SLACK_BOT, SLACK_APP, SLACK_SIGNING], |e, _, body| check_slack(e, &body["fields"]), |e, a, _, body| on_slack(e, a, body), |e| slack::set_config(e, &Value::Null).map(drop), slack_state),
    chat("teams", &[("app_id", TEAMS_APP), ("client_secret", TEAMS_SECRET)], &[TEAMS_APP, TEAMS_TENANT, TEAMS_SECRET], check_teams_step, |e, a, _, body| on_teams(e, a, body), |e| teams::set_config(e, &Value::Null).map(drop), teams_state),
    chat("discord", &[("bot_token", DISCORD_BOT)], &[DISCORD_BOT, DISCORD_PUBLIC], |e, _, body| check_discord(e, &body["fields"]), |e, a, _, body| on_discord(e, a, body), |e| discord::set_config(e, &Value::Null).map(drop), discord_state),
    chat("email", &[], &[], |e, _, body| check_email(e, &body["fields"]).map(|(found, _)| found), |e, a, _, body| on_email(e, a, body), clear_email, email_state),
    Setup {
        id: "mailbox",
        kind: Kind::Mailbox,
        pasted: &[],
        sealed: &[],
        check: |e, _, body| check_mailbox(e, &body["fields"]).map(|(found, _)| found),
        turn_on: |e, a, _, body| on_mailbox(e, a, body),
        clear: Some(clear_mailbox),
        state: None,
    },
    model("anthropic"),
    model("openai"),
    model("azure"),
    model("gemini"),
    model("mistral"),
    model("fireworks"),
    model("together"),
    model("groq"),
    model("cerebras"),
    model("openrouter"),
    model("deepinfra"),
    model("nebius"),
    model("huggingface"),
    model("ollama"),
    model("other"),
    sign_in("entra"),
    sign_in("okta"),
    sign_in("google"),
    sign_in("oidc"),
    Setup {
        id: SIEM,
        kind: Kind::Siem,
        pasted: &[("token", crate::audit::SINK_SLOT)],
        sealed: &[crate::audit::SINK_SLOT],
        check: |e, _, body| check_siem(e, &body["fields"]).map(|(found, _)| found),
        turn_on: |e, a, _, body| on_siem(e, a, body),
        clear: Some(|e| e.client.execute("DELETE FROM sepia.settings WHERE key = 'siem'", &[]).map(|_| ()).map_err(|_| "The sink couldn't be turned off.".to_string())),
        state: None,
    },
];

fn setup(id: &str) -> Option<&'static Setup> {
    SETUPS.iter().find(|s| s.id == id)
}

/// The ids of every setup of a kind, in the order their tiles are.
fn ids(kind: Kind) -> impl Iterator<Item = &'static str> {
    SETUPS.iter().filter(move |s| s.kind == kind).map(|s| s.id)
}

/// The most characters a pasted field may hold.
const LONGEST_FIELD: usize = 4000;
/// How many channels or people Sepia lists from a chat at most.
const MOST_LISTED: usize = 200;

/// The most models a provider's list is read to. One that passes requests on lists hundreds.
const MOST_MODELS: usize = 1000;

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).http_status_as_error(false).max_redirects(0).build().into()
}

/// What a system answered: its status and its body, read as JSON where it is, and as it came.
struct Answer {
    status: u16,
    body: Value,
    text: String,
}

impl Answer {
    fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// One call to a system. `what` names it in Sepia's words if it can't be reached; nothing the system says is quoted.
fn call(method: &str, url: &str, headers: &[(&str, String)], body: Option<(&str, String)>, what: &str) -> Result<Answer, Value> {
    let agent = agent();
    let unreachable = || no("unreachable", format!("{what} can't be reached from Sepia's server."), "Check Sepia's server can reach the internet, then try again.");
    let mut response = if method == "GET" {
        let mut request = agent.get(url);
        for (k, v) in headers {
            request = request.header(*k, v);
        }
        request.call().map_err(|_| unreachable())?
    } else {
        let mut request = agent.post(url);
        for (k, v) in headers {
            request = request.header(*k, v);
        }
        let (kind, text) = body.unwrap_or(("application/json", "{}".to_string()));
        request.header("Content-Type", kind).send(&text).map_err(|_| unreachable())?
    };
    let status = response.status().as_u16();
    let text = response.body_mut().with_config().limit(4 * 1024 * 1024).read_to_string().unwrap_or_default();
    Ok(Answer { status, body: serde_json::from_str(&text).unwrap_or(Value::Null), text })
}

/// Percent-encodes everything but what an address keeps as it is.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A word a system said, such as `invalid_auth`, kept only if it's a plain code.
fn plain_code(said: &Value) -> String {
    crate::socket::plain_code(said.as_str().unwrap_or_default())
}

/// A field as pasted, trimmed, if it was. A refusal names the field, never what was in it.
fn typed<'f>(fields: &'f Value, name: &str, label: &str) -> Result<Option<&'f str>, Value> {
    let text = fields[name].as_str().map(str::trim).unwrap_or_default();
    if text.is_empty() {
        return Ok(None);
    }
    if text.len() > LONGEST_FIELD || text.chars().any(char::is_control) {
        return Err(no("bad_field", format!("{label} holds characters it can't."), format!("Copy {label} again, whole and on one line.")));
    }
    Ok(Some(text))
}

/// A key: pasted now, or already given (its variable, which wins, or sealed here for this use).
fn key(engine: &mut Engine<'_>, fields: &Value, name: &str, label: &str, slot: &str, used_by: &str) -> Result<Option<String>, Value> {
    if let Some(value) = keys::value(slot) {
        return Ok(Some(value));
    }
    if let Some(text) = typed(fields, name, label)? {
        return Ok(Some(text.to_string()));
    }
    Ok(keys::open_sealed(&mut engine.client, slot, used_by))
}

fn needed(value: Option<String>, label: &str, where_: &str) -> Result<String, Value> {
    value.ok_or_else(|| no("missing_field", format!("Paste the {label}."), where_.to_string()))
}

/// A system's address for this check: its own, or a local fake given for a test where local services are allowed.
fn api_base(fields: &Value, field: &str, default: &str, allowed: &[&str]) -> Result<String, Value> {
    match fields[field].as_str().map(str::trim).filter(|u| !u.is_empty()) {
        None => Ok(default.to_string()),
        Some(url) if hosts::allowed(url, allowed) => Ok(url.trim_end_matches('/').to_string()),
        Some(_) => Err(no("not_its_host", "That isn't the system's own address.", "Leave the address out, so Sepia uses the system's own.")),
    }
}

/// Sepia's own address, as the browser has it.
fn origin(body: &Value) -> Result<String, Value> {
    let origin = body["origin"].as_str().unwrap_or_default().trim().trim_end_matches('/').to_string();
    if !channels::sepia_address(&origin) || origin.contains(['?', '#', '@', ' ', '<', '>', '|', '(', ')', '[', ']']) || origin.matches('/').count() != 2 {
        return Err(no("bad_origin", "Sepia's own address couldn't be read from the browser.", "Open Sepia over https, or on this machine, and try again."));
    }
    Ok(origin)
}

fn ceiling_of(engine: &Engine<'_>, choices: &Value) -> Result<Ceiling, Value> {
    Ceiling::parse(&engine.compiled.ontology, &choices["ceiling"]).map_err(|why| no("bad_ceiling", format!("Choose what it may show. {why}"), "Pick a level, and any compartments."))
}

/// Seals each pasted key in its slot for its use. A key already set by its variable isn't sealed: the variable wins.
fn seal_given(engine: &mut Engine<'_>, actor: &Actor, given: &[(&str, Option<&str>)], used_by: &str) -> Result<(), Value> {
    for (slot, value) in given {
        let Some(value) = value.filter(|v| !v.is_empty()) else { continue };
        if keys::value(slot).is_some() {
            continue;
        }
        keys::seal(&mut engine.client, slot, used_by, value, &actor.id).map_err(|why| no("not_sealed", why, sealed::HOW_TO_SET))?;
    }
    Ok(())
}

/// Refuses to take a key when there's no `SEPIA_SECRETS_KEY` to seal it with, unless its variable already holds it.
fn can_seal(pasted: &[(&str, &str)], fields: &Value) -> Result<(), Value> {
    let typed_any = pasted.iter().any(|(n, _)| fields[*n].as_str().is_some_and(|v| !v.trim().is_empty()));
    let all_set = pasted.iter().all(|(_, s)| keys::value(s).is_some());
    if typed_any && !all_set && let Err(why) = sealed::Key::from_env() {
        return Err(no("no_secrets_key", why.message(), sealed::HOW_TO_SET));
    }
    Ok(())
}

/// What goes on the record of a step: the setup, the step and which fields were given, never what they hold.
fn on_record(body: &Value) -> Value {
    let given: Vec<String> = body["fields"].as_object().map(|f| f.iter().filter(|(_, v)| v.as_str().is_some_and(|s| !s.trim().is_empty())).map(|(k, _)| k.clone()).collect()).unwrap_or_default();
    json!({ "setup": body["setup"], "step": body["step"], "given": given, "model": body["choices"]["model"], "job": body["choices"]["job"], "jobs": body["choices"]["jobs"], "name": body["name"] })
}

// Slack

fn check_slack(engine: &mut Engine<'_>, fields: &Value) -> Result<Value, Value> {
    let api = api_base(fields, "api_url", slack::DEFAULT_API, slack::HOSTS)?;
    let bot = key(engine, fields, "bot_token", "bot token", SLACK_BOT, slack::USE)?;
    let bot = needed(bot, "bot token", "It's on your app's page in Slack, under OAuth & Permissions, and starts xoxb-.")?;
    let app = key(engine, fields, "app_token", "app token", SLACK_APP, slack::USE)?;
    let app = needed(app, "app token", "It's under Basic Information, then App-Level Tokens, and starts xapp-.")?;
    if !bot.starts_with("xoxb-") {
        return Err(no("wrong_token", "That isn't a bot token.", "Paste the token from OAuth & Permissions that starts xoxb-."));
    }
    if !app.starts_with("xapp-") {
        return Err(no("wrong_token", "That isn't an app token.", "Paste the token from App-Level Tokens that starts xapp-, with the connections:write scope."));
    }
    let bearer = |token: &str| vec![("Authorization", format!("Bearer {token}"))];
    let me = call("POST", &format!("{api}/auth.test"), &bearer(&bot), Some(("application/x-www-form-urlencoded", String::new())), "Slack")?;
    if me.body["ok"] != true {
        return Err(no("refused", format!("Slack didn't take the bot token: {}.", plain_code(&me.body["error"])), "Copy it again from OAuth & Permissions, and check the app is installed in your workspace."));
    }
    crate::socket::slack_address(&api, &app).map_err(|why| no("refused", why, "Check the app token has the connections:write scope, and that Socket Mode is on for the app."))?;
    let team = me.body["team"].as_str().unwrap_or("Your workspace").to_string();
    let team_id = me.body["team_id"].as_str().unwrap_or_default().to_string();
    let user = me.body["user"].as_str().unwrap_or("sepia").to_string();
    let channels = call("GET", &format!("{api}/conversations.list?types=public_channel,private_channel&exclude_archived=true&limit={MOST_LISTED}"), &bearer(&bot), None, "Slack")?;
    let places: Vec<Value> = channels.body["channels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| Some(json!({ "id": c["id"].as_str()?, "name": format!("#{}", c["name"].as_str()?) })))
        .take(MOST_LISTED)
        .collect();
    let members = call("GET", &format!("{api}/users.list?limit={MOST_LISTED}"), &bearer(&bot), None, "Slack")?;
    let emails: Vec<(String, String)> = members.body["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["deleted"] != true && m["is_bot"] != true)
        .filter_map(|m| Some((m["profile"]["email"].as_str()?.to_lowercase(), m["id"].as_str()?.to_string())))
        .collect();
    let people = found_by_email(engine, &emails);
    Ok(json!({
        "line": format!("{team}, as @{user}"),
        "team": team_id,
        "places": places,
        "people": { "found": people.len(), "of": person_count(engine), "line": format!("{} of {} found by email", people.len(), person_count(engine)) },
    }))
}

/// The people here whose address matches an account in the chat: each with that account.
fn found_by_email(engine: &mut Engine<'_>, emails: &[(String, String)]) -> Vec<(String, String)> {
    let rows = engine
        .client
        .query("SELECT m.person, lower(m.address) FROM sepia.mail_people m JOIN sepia.actors a ON a.id = m.person WHERE a.kind = 'person' AND a.disabled_at IS NULL", &[])
        .unwrap_or_default();
    rows.iter().filter_map(|r| {
        let address: String = r.get(1);
        emails.iter().find(|(email, _)| *email == address).map(|(_, user)| (r.get::<_, String>(0), user.clone()))
    }).collect()
}

fn person_count(engine: &mut Engine<'_>) -> i64 {
    engine.client.query_one("SELECT count(*) FROM sepia.actors WHERE kind = 'person' AND disabled_at IS NULL", &[]).map(|r| r.get(0)).unwrap_or(0)
}

/// Turns Slack on, over Socket Mode: the keys sealed, the workspace's ceiling, the channels it posts in, and a link
/// asked for each person found by email, which they confirm from their own account.
fn on_slack(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let found = check_slack(engine, fields)?;
    let origin = origin(body)?;
    let ceiling = ceiling_of(engine, &body["choices"])?;
    seal_given(engine, actor, &[(SLACK_BOT, typed(fields, "bot_token", "bot token")?), (SLACK_APP, typed(fields, "app_token", "app token")?)], slack::USE)?;
    let ontology = &engine.compiled.ontology;
    let mut config = json!({
        "bot_token_env": SLACK_BOT, "app_token_env": SLACK_APP, "app_url": origin, "team": found["team"],
        "ceiling": ceiling.to_json(ontology), "found": { "line": found["line"], "people": found["people"]["line"] },
        "approve_from_slack": approves(body),
    });
    if let Some(api) = fields["api_url"].as_str().filter(|u| !u.trim().is_empty()) {
        config["api_url"] = json!(api.trim());
    }
    slack::set_config(engine, &config).map_err(|why| no("refused", why, "Check the choices, then turn it on again."))?;
    let chosen = chosen_places(&body["choices"]);
    for place in found["places"].as_array().into_iter().flatten().filter(|p| chosen.contains(p["id"].as_str().unwrap_or_default())) {
        let channel = json!({ "id": place["id"], "name": place["name"], "ceiling": ceiling.to_json(&engine.compiled.ontology), "decisions": true });
        slack::set_channel(engine, &channel).map_err(|why| no("refused", why, "Choose the channels again."))?;
    }
    ask_found(engine, actor, "slack", &found, fields)?;
    Ok(json!({ "on": "slack", "line": found["line"] }))
}

/// Whether people may approve from the chat, which is off unless it's chosen.
fn approves(body: &Value) -> bool {
    body["choices"]["approve"].as_bool().unwrap_or(false)
}

fn chosen_places(choices: &Value) -> BTreeSet<String> {
    choices["places"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// Asks each person found by email to confirm their link, unless they're linked or asked already.
fn ask_found(engine: &mut Engine<'_>, actor: &Actor, carrier: &str, found: &Value, fields: &Value) -> Result<(), Value> {
    if carrier != "slack" {
        return Ok(());
    }
    let api = api_base(fields, "api_url", slack::DEFAULT_API, slack::HOSTS)?;
    let Some(bot) = key(engine, fields, "bot_token", "bot token", SLACK_BOT, slack::USE)? else { return Ok(()) };
    let members = call("GET", &format!("{api}/users.list?limit={MOST_LISTED}"), &[("Authorization", format!("Bearer {bot}"))], None, "Slack")?;
    let emails: Vec<(String, String)> = members.body["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["deleted"] != true && m["is_bot"] != true)
        .filter_map(|m| Some((m["profile"]["email"].as_str()?.to_lowercase(), m["id"].as_str()?.to_string())))
        .collect();
    let team = found["team"].as_str().unwrap_or_default().to_string();
    for (person, user) in found_by_email(engine, &emails) {
        let linked = engine.client.query_opt("SELECT 1 FROM sepia.slack_links WHERE person = $1", &[&person]).ok().flatten().is_some();
        if !linked && channels::asked_of(engine, carrier, &person).is_none() {
            let _ = channels::ask_to_link(engine, carrier, &person, &user, &team, &actor.id);
        }
    }
    Ok(())
}

// Discord

fn check_discord(engine: &mut Engine<'_>, fields: &Value) -> Result<Value, Value> {
    let api = api_base(fields, "api_url", discord::DEFAULT_API, discord::HOSTS)?;
    let token = key(engine, fields, "bot_token", "bot token", DISCORD_BOT, discord::USE)?;
    let token = needed(token, "bot token", "It's in the Discord Developer Portal: your app, then Bot, then Reset Token.")?;
    let auth = vec![("Authorization", format!("Bot {token}"))];
    let me = call("GET", &format!("{api}/users/@me"), &auth, None, "Discord")?;
    if !me.ok() || me.body["bot"] != true {
        return Err(no("refused", "Discord didn't take the bot token.", "Reset the token under Bot in the Developer Portal, and paste the new one."));
    }
    crate::socket::discord_address(&api, &token).map_err(|why| no("refused", why, "Check the bot token, then try again."))?;
    let bot_id = me.body["id"].as_str().unwrap_or_default().to_string();
    let name = me.body["username"].as_str().unwrap_or("Sepia").to_string();
    let invite = format!("https://discord.com/oauth2/authorize?client_id={}&scope=bot%20applications.commands&permissions=84992", encoded(&bot_id));
    let guilds = call("GET", &format!("{api}/users/@me/guilds"), &auth, None, "Discord")?;
    let guild = guilds.body.as_array().and_then(|g| g.first()).cloned();
    let (guild_id, guild_name) = match &guild {
        Some(g) => (g["id"].as_str().unwrap_or_default().to_string(), g["name"].as_str().unwrap_or_default().to_string()),
        None => (String::new(), String::new()),
    };
    let mut places = Vec::new();
    if !guild_id.is_empty() && guild_id.chars().all(|c| c.is_ascii_digit()) {
        let listed = call("GET", &format!("{api}/guilds/{guild_id}/channels"), &auth, None, "Discord")?;
        places = listed.body.as_array().into_iter().flatten().filter(|c| c["type"] == 0).filter_map(|c| Some(json!({ "id": c["id"].as_str()?, "name": format!("#{}", c["name"].as_str()?) }))).take(MOST_LISTED).collect();
    }
    Ok(json!({
        "line": format!("Signed in as {name}"),
        "bot": bot_id,
        "invite": invite,
        "guild": if guild_id.is_empty() { Value::Null } else { json!({ "id": guild_id, "name": guild_name, "line": format!("Added to {guild_name}") }) },
        "places": places,
        "people": { "line": "Each person links in Me" },
    }))
}

fn on_discord(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let found = check_discord(engine, fields)?;
    let Some(guild) = found["guild"]["id"].as_str().map(str::to_string) else {
        return Err(no("no_server", "Sepia's bot isn't in a server yet.", "Press Add to a server, pick yours in Discord, then check again."));
    };
    let origin = origin(body)?;
    let ceiling = ceiling_of(engine, &body["choices"])?;
    seal_given(engine, actor, &[(DISCORD_BOT, typed(fields, "bot_token", "bot token")?)], discord::USE)?;
    let api = api_base(fields, "api_url", discord::DEFAULT_API, discord::HOSTS)?;
    let mut config = json!({
        "bot_token_env": DISCORD_BOT, "app_url": origin, "guild": guild, "ceiling": ceiling.to_json(&engine.compiled.ontology), "approve_from_discord": approves(body),
        "found": { "line": found["line"], "server": found["guild"]["line"] },
    });
    if fields["api_url"].as_str().is_some_and(|u| !u.trim().is_empty()) {
        config["api_url"] = json!(api);
    }
    discord::set_config(engine, &config).map_err(|why| no("refused", why, "Check the choices, then turn it on again."))?;
    let chosen = chosen_places(&body["choices"]);
    for place in found["places"].as_array().into_iter().flatten().filter(|p| chosen.contains(p["id"].as_str().unwrap_or_default())) {
        let channel = json!({ "id": place["id"], "name": place["name"], "ceiling": ceiling.to_json(&engine.compiled.ontology), "decisions": true });
        discord::set_channel(engine, &channel).map_err(|why| no("refused", why, "Choose the channels again."))?;
    }
    // `/sepia`, so people can ask and link from Discord. Discord keeps it, so it's only sent when turning on.
    if let Some(token) = key(engine, fields, "bot_token", "bot token", DISCORD_BOT, discord::USE)?
        && let Some(bot) = found["bot"].as_str().filter(|b| b.chars().all(|c| c.is_ascii_digit()))
    {
        let command = json!([{ "name": "sepia", "description": "Ask Sepia, see your queue, or link your account", "options": [{ "type": 3, "name": "text", "description": "A question, queue, or link CODE", "required": false }] }]);
        let _ = agent().put(&format!("{api}/applications/{bot}/commands")).header("Authorization", &format!("Bot {token}")).header("Content-Type", "application/json").send(&command.to_string());
    }
    Ok(json!({ "on": "discord", "line": found["line"] }))
}

// Teams

/// The tenant of a firm's Microsoft domain, from Microsoft's own description of it.
fn tenant_of(login: &str, domain: &str) -> Result<String, Value> {
    if domain.is_empty() || !domain.contains('.') || !domain.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err(no("bad_field", "That isn't a domain.", "Give the firm's Microsoft domain, such as acme.example, as in its email addresses."));
    }
    let meta = call("GET", &format!("{login}/{domain}/v2.0/.well-known/openid-configuration"), &[], None, "Microsoft's sign-in")?;
    let issuer = meta.body["issuer"].as_str().unwrap_or_default();
    let tenant = issuer.trim_end_matches('/').trim_end_matches("/v2.0").rsplit('/').next().unwrap_or_default().to_string();
    if !meta.ok() || tenant.len() != 36 || !tenant.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err(no("no_tenant", format!("Microsoft doesn't know {domain}."), "Check the domain is the one in the firm's Microsoft 365 email addresses."));
    }
    Ok(tenant)
}

fn check_teams(engine: &mut Engine<'_>, fields: &Value) -> Result<Value, Value> {
    let login = api_base(fields, "login_url", teams::DEFAULT_LOGIN, teams::LOGIN_HOSTS)?;
    let domain = typed(fields, "domain", "Microsoft domain")?.map(str::to_lowercase);
    let tenant = match domain.as_deref() {
        Some(domain) => tenant_of(&login, domain)?,
        None => needed(key(engine, fields, "", "tenant", TEAMS_TENANT, teams::USE)?, "Microsoft domain", "It's the domain in the firm's email addresses, such as acme.example.")?,
    };
    let app_id = needed(key(engine, fields, "app_id", "app ID", TEAMS_APP, teams::USE)?, "app ID", "It's on your bot's page in Azure: Configuration, Microsoft App ID.")?;
    let secret = needed(key(engine, fields, "client_secret", "client secret", TEAMS_SECRET, teams::USE)?, "client secret", "In Azure, on your bot's app registration: Certificates & secrets, New client secret.")?;
    if app_id.len() != 36 || !app_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err(no("bad_field", "That isn't an app ID.", "Copy the Microsoft App ID from your bot's Configuration in Azure: 36 letters, digits and dashes."));
    }
    let form = format!("grant_type=client_credentials&client_id={}&client_secret={}&scope={}", encoded(&app_id), encoded(&secret), encoded("https://api.botframework.com/.default"));
    let token = call("POST", &format!("{login}/{tenant}/oauth2/v2.0/token"), &[], Some(("application/x-www-form-urlencoded", form)), "Microsoft's sign-in")?;
    if !token.ok() || token.body["access_token"].as_str().is_none_or(str::is_empty) {
        return Err(no("refused", format!("Microsoft didn't take the app ID and secret: {}.", plain_code(&token.body["error"])), "Make a new client secret on the bot's app registration, and paste its value, not its ID."));
    }
    let named = domain.clone().unwrap_or_else(|| "The firm".to_string());
    Ok(json!({ "line": format!("{named}'s tenant, the bot signs in"), "tenant": tenant, "app_id": app_id, "people": { "line": "Each person links in Me" } }))
}

/// Teams' check: Sepia's public address at the `address` step, and its keys otherwise.
fn check_teams_step(engine: &mut Engine<'_>, _: &str, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    if body["step"] == "address" { check_address(&json!({ "address": fields["address"] })) } else { check_teams(engine, fields) }
}

/// Checks Sepia's public address answers as Sepia, over https, from Sepia's own server, which is how Teams reaches it.
fn check_address(body: &Value) -> Result<Value, Value> {
    let address = body["address"].as_str().unwrap_or_default().trim().trim_end_matches('/').to_string();
    let parsed = hosts::parse(&address);
    let local_ok = hosts::local_allowed() && parsed.as_ref().is_some_and(|a| hosts::is_local(&a.host));
    if !parsed.as_ref().is_some_and(|a| a.https || local_ok) || address.matches('/').count() != 2 {
        return Err(no("needs_https", "Teams only reaches Sepia at an https address on the internet.", "Give the address people open Sepia at, such as https://sepia.acme.example."));
    }
    if parsed.as_ref().is_some_and(|a| hosts::is_local(&a.host)) && !local_ok {
        return Err(no("local", "Teams can't reach localhost.", "Put Sepia on an https address on the internet, then give that address."));
    }
    let answer = call("GET", &format!("{address}/api/sign-in/options"), &[], None, "That address")?;
    if !answer.ok() || answer.body["password"].is_null() {
        return Err(no("not_sepia", "Sepia doesn't answer at that address.", "Check the address opens Sepia from outside your network."));
    }
    Ok(json!({ "line": format!("{address} answers"), "address": address }))
}

fn on_teams(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let address = check_address(&json!({ "address": fields["address"] }))?;
    let found = check_teams(engine, fields)?;
    let ceiling = ceiling_of(engine, &body["choices"])?;
    let tenant = found["tenant"].as_str().unwrap_or_default().to_string();
    seal_given(engine, actor, &[(TEAMS_APP, typed(fields, "app_id", "app ID")?), (TEAMS_TENANT, Some(&tenant)), (TEAMS_SECRET, typed(fields, "client_secret", "client secret")?)], teams::USE)?;
    let mut config = json!({
        "app_id_env": TEAMS_APP, "tenant_env": TEAMS_TENANT, "client_secret_env": TEAMS_SECRET, "app_url": address["address"],
        "ceiling": ceiling.to_json(&engine.compiled.ontology), "found": { "line": found["line"], "address": address["line"] },
        "approve_from_teams": approves(body),
    });
    if let Some(login) = fields["login_url"].as_str().filter(|u| !u.trim().is_empty()) {
        config["login_url"] = json!(login.trim());
    }
    for (field, key) in [("service_url", "service_url"), ("openid_url", "openid_url")] {
        if let Some(url) = fields[field].as_str().filter(|u| !u.trim().is_empty()) {
            config[key] = json!(url.trim());
        }
    }
    teams::set_config(engine, &config).map_err(|why| no("refused", why, "Check the choices, then turn it on again."))?;
    Ok(json!({ "on": "teams", "line": found["line"] }))
}

/// Sepia's app for Teams: a manifest naming the bot and Sepia's address, with its two icons, zipped as Teams takes it.
pub fn teams_app(app_id: &str, address: &str) -> Result<Vec<u8>, String> {
    if app_id.len() != 36 || !app_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err("Paste the bot's app ID first.".to_string());
    }
    let host = hosts::parse(address).filter(|a| a.https).map(|a| a.host).ok_or("Give Sepia's public https address first.")?;
    let manifest = json!({
        "$schema": "https://developer.microsoft.com/en-us/json-schemas/teams/v1.17/MicrosoftTeams.schema.json",
        "manifestVersion": "1.17", "version": "1.0.0", "id": app_id,
        "developer": { "name": "Sepia", "websiteUrl": address, "privacyUrl": address, "termsOfUseUrl": address },
        "name": { "short": "Sepia", "full": "Sepia" },
        "description": { "short": "Your decisions and questions, in Teams.", "full": "Sepia brings the work that waits on you into Teams, and answers what you ask at your own clearance." },
        "icons": { "color": "color.png", "outline": "outline.png" }, "accentColor": "#2F6F6A",
        "bots": [{ "botId": app_id, "scopes": ["personal", "team", "groupChat"], "supportsFiles": false, "isNotificationOnly": false }],
        "permissions": ["identity", "messageTeamMembers"], "validDomains": [host],
    });
    let files = [
        ("manifest.json", serde_json::to_vec_pretty(&manifest).map_err(|_| "The app couldn't be written.".to_string())?),
        ("color.png", png(192, [0x2F, 0x6F, 0x6A])),
        ("outline.png", png(32, [0xFF, 0xFF, 0xFF])),
    ];
    Ok(zip(&files))
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A square PNG of one colour, its pixels stored uncompressed.
fn png(size: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut raw = Vec::new();
    for _ in 0..size {
        raw.push(0);
        for _ in 0..size {
            raw.extend_from_slice(&rgb);
        }
    }
    // zlib with stored deflate blocks, then its Adler-32.
    let mut z = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        z.push(u8::from(i + 1 == chunks.len()));
        let len = chunk.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = |kind: &[u8], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend_from_slice(&size.to_be_bytes());
    header.extend_from_slice(&size.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &header);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

/// A zip of files, each stored as it is.
fn zip(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        let head = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central {
                h.extend_from_slice(&20u16.to_le_bytes());
            }
            for v in [20u16, 0, 0, 0, 0x21] {
                h.extend_from_slice(&v.to_le_bytes());
            }
            h.extend_from_slice(&crc.to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            if central {
                for v in [0u16, 0, 0] {
                    h.extend_from_slice(&v.to_le_bytes());
                }
                h.extend_from_slice(&0u32.to_le_bytes());
                h.extend_from_slice(&offset.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend_from_slice(&head(0x0403_4b50, false));
        out.extend_from_slice(data);
        central.extend_from_slice(&head(0x0201_4b50, true));
    }
    let start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    for v in [0u16, 0, files.len() as u16, files.len() as u16] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

// Email

/// A mail server found for an address: who runs it, and how to send through it.
#[derive(Debug, Clone, PartialEq)]
pub struct MailServer {
    pub provider: String,
    pub host: String,
    pub port: u16,
    /// `starttls`, `tls`, or `none` for a server on this machine.
    pub security: String,
    /// How it was found, for the step's result.
    pub found: String,
}

/// The servers of providers known by the domain of an address, without asking anyone.
pub fn known_server(domain: &str) -> Option<MailServer> {
    let (provider, host) = match domain {
        "gmail.com" | "googlemail.com" => ("Google", "smtp.gmail.com"),
        "outlook.com" | "hotmail.com" | "live.com" | "msn.com" => ("Microsoft", "smtp-mail.outlook.com"),
        "icloud.com" | "me.com" | "mac.com" => ("iCloud", "smtp.mail.me.com"),
        "yahoo.com" => ("Yahoo", "smtp.mail.yahoo.com"),
        _ => return None,
    };
    Some(MailServer { provider: provider.to_string(), host: host.to_string(), port: 587, security: "starttls".to_string(), found: format!("{provider}, found from the address") })
}

/// A server given as `host` or `host:port`.
fn given_server(text: &str) -> Result<MailServer, Value> {
    let (host, port) = match text.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().map_err(|_| no("bad_field", "That port isn't a number.", "Give the server as mail.acme.example, or mail.acme.example:587."))?),
        None => (text.to_string(), 587),
    };
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err(no("bad_field", "That isn't a server's name.", "Give the server as mail.acme.example, or mail.acme.example:587."));
    }
    let local = hosts::is_local(&host);
    if local && !hosts::local_allowed() {
        return Err(no("local", "A mail server on this machine isn't allowed here.", "Give the firm's mail server."));
    }
    let security = if local { "none" } else if port == 465 { "tls" } else { "starttls" };
    Ok(MailServer { provider: host.clone(), host: host.clone(), port, security: security.to_string(), found: format!("{host}, as given") })
}

/// Finds the mail server for an address: a known provider, Microsoft 365 for a domain Microsoft knows, the domain's
/// own published settings, or the usual names under it.
fn find_server(domain: &str) -> Option<MailServer> {
    if let Some(known) = known_server(domain) {
        return Some(known);
    }
    if tenant_of(teams::DEFAULT_LOGIN, domain).is_ok() {
        return Some(MailServer { provider: "Microsoft 365".to_string(), host: "smtp.office365.com".to_string(), port: 587, security: "starttls".to_string(), found: "Microsoft 365, found from the address".to_string() });
    }
    if let Ok(answer) = agent().get(&format!("https://autoconfig.{domain}/mail/config-v1.1.xml")).call().map(|mut r| r.body_mut().read_to_string().unwrap_or_default()) {
        if let Some(server) = autoconfig(&answer, domain) {
            return Some(server);
        }
    }
    for name in [format!("smtp.{domain}"), format!("mail.{domain}")] {
        let reachable = (name.as_str(), 587).to_socket_addrs().ok().and_then(|mut a| a.next()).is_some_and(|a| TcpStream::connect_timeout(&a, Duration::from_secs(5)).is_ok());
        if reachable {
            return Some(MailServer { provider: name.clone(), host: name.clone(), port: 587, security: "starttls".to_string(), found: format!("{name}, found from the address") });
        }
    }
    None
}

/// The outgoing server a domain publishes in Thunderbird's format.
fn autoconfig(xml: &str, domain: &str) -> Option<MailServer> {
    let outgoing = &xml[xml.find("<outgoingServer type=\"smtp\"")?..];
    let field = |name: &str| -> Option<String> {
        let start = outgoing.find(&format!("<{name}>"))? + name.len() + 2;
        let end = outgoing[start..].find('<')? + start;
        Some(outgoing[start..end].trim().to_string())
    };
    let host = field("hostname")?.replace("%EMAILDOMAIN%", domain);
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return None;
    }
    let port = field("port")?.parse().ok()?;
    let security = if field("socketType").as_deref() == Some("SSL") { "tls" } else { "starttls" };
    Some(MailServer { provider: host.clone(), host, port, security: security.to_string(), found: format!("{domain}'s mail server, found from the address") })
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Signs in to a mail server as the mailbox and leaves, sending nothing. A refusal says what went wrong without
/// anything the server said, which can quote the address.
pub fn smtp_check(server: &MailServer, user: &str, password: &str) -> Result<(), String> {
    let address = (server.host.as_str(), server.port).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or_else(|| format!("{} couldn't be found.", server.host))?;
    // The address it's sent to, as its name resolved, is checked, so no name can lead the password somewhere else.
    if hosts::is_off_limits(&server.host) || hosts::off_limits_ip(address.ip()) {
        return Err(format!("{} isn't a mail server Sepia may send a password to: it's a cloud's metadata service, or an address no mail server has.", server.host));
    }
    let tcp = TcpStream::connect_timeout(&address, Duration::from_secs(15)).map_err(|_| format!("{} can't be reached from Sepia's server.", server.host))?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(15)));
    let tls = |tcp: TcpStream| -> Result<crate::socket::Conn, String> {
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| "TLS couldn't be set up.".to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(server.host.clone()).map_err(|_| "The server's name can't be checked.".to_string())?;
        let client = rustls::ClientConnection::new(Arc::new(config), name).map_err(|_| "TLS couldn't be set up.".to_string())?;
        Ok(crate::socket::Conn::Tls(Box::new(rustls::StreamOwned::new(client, tcp))))
    };
    let mut conn = if server.security == "tls" { tls(tcp)? } else { crate::socket::Conn::Plain(tcp) };
    fn reply(conn: &mut crate::socket::Conn) -> Result<u16, String> {
        let mut line = Vec::new();
        loop {
            let mut byte = [0u8; 1];
            if conn.read(&mut byte).map_err(|_| "The mail server stopped answering.".to_string())? == 0 {
                return Err("The mail server closed the connection.".to_string());
            }
            if byte[0] == b'\n' {
                let text = String::from_utf8_lossy(&line).to_string();
                if text.len() >= 4 && text.as_bytes()[3] == b'-' {
                    line.clear();
                    continue;
                }
                return text.get(..3).and_then(|c| c.parse().ok()).ok_or_else(|| "The mail server's answer couldn't be read.".to_string());
            }
            if line.len() < 4096 {
                line.push(byte[0]);
            }
        }
    }
    let say = |conn: &mut crate::socket::Conn, text: &str| -> Result<u16, String> {
        conn.write_all(format!("{text}\r\n").as_bytes()).map_err(|_| "The mail server stopped answering.".to_string())?;
        conn.flush().map_err(|_| "The mail server stopped answering.".to_string())?;
        reply(conn)
    };
    if reply(&mut conn)? != 220 {
        return Err("The mail server wouldn't talk to Sepia.".to_string());
    }
    if say(&mut conn, "EHLO sepia")? != 250 {
        return Err("The mail server wouldn't talk to Sepia.".to_string());
    }
    if server.security == "starttls" {
        if say(&mut conn, "STARTTLS")? != 220 {
            return Err("The mail server won't use TLS, so Sepia won't send it a password.".to_string());
        }
        let crate::socket::Conn::Plain(tcp) = conn else { return Err("TLS couldn't be set up.".to_string()) };
        conn = tls(tcp)?;
        if say(&mut conn, "EHLO sepia")? != 250 {
            return Err("The mail server wouldn't talk to Sepia over TLS.".to_string());
        }
    }
    let plain = base64(format!("\0{user}\0{password}").as_bytes());
    let signed_in = say(&mut conn, &format!("AUTH PLAIN {plain}"))?;
    let _ = say(&mut conn, "QUIT");
    if signed_in != 235 {
        return Err("The mail server didn't take the address and password.".to_string());
    }
    Ok(())
}

/// The model's mail system: the profile whose `send` takes `to`, `subject` and `text`.
fn mail_system(engine: &Engine<'_>) -> Option<(String, String)> {
    engine.compiled.profiles.iter().find(|(_, p)| p.operations.get("send").is_some_and(|op| ["to", "subject", "text"].iter().all(|k| op.params.contains_key(*k)))).map(|(name, p)| (name.clone(), p.level.clone()))
}

fn email_parts(fields: &Value) -> Result<(String, String), Value> {
    let address = typed(fields, "address", "Address")?.unwrap_or_default().to_lowercase();
    if !mail::is_address(&address) {
        return Err(no("bad_field", "That isn't an email address.", "Give Sepia's own mailbox, such as finance@acme.example."));
    }
    let domain = address.rsplit_once('@').map(|(_, d)| d.to_string()).unwrap_or_default();
    Ok((address, domain))
}

fn check_email(engine: &mut Engine<'_>, fields: &Value) -> Result<(Value, String), Value> {
    let Some((system, level)) = mail_system(engine) else {
        return Err(no("no_mail_system", "This model has no mail system, so Sepia can't send mail yet.", "Add a mail profile to the model's connectors in Build, then come back."));
    };
    let (address, domain) = email_parts(fields)?;
    let password = typed(fields, "password", "Password")?.ok_or_else(|| no("missing_field", "Give the mailbox's password.", "It's the password Sepia's mailbox signs in with."))?;
    let server = match typed(fields, "server", "Mail server")? {
        Some(given) => given_server(given)?,
        None => find_server(&domain).ok_or_else(|| no("no_server", format!("Sepia couldn't find the mail server for {domain}."), "Give the mail server's name below, such as mail.acme.example."))?,
    };
    smtp_check(&server, &address, password).map_err(|why| no("refused", why, "Check the address and password, or give the mail server below."))?;
    let login = format!("smtp://{}:{}@{}:{}?security={}&from={}", encoded(&address), encoded(password), server.host, server.port, server.security, encoded(&address));
    Ok((json!({ "line": server.found, "system": system, "level": level, "address": address }), login))
}

fn on_email(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let system = mail_system(engine).map(|(s, _)| s).unwrap_or_default();
    if crate::sources::login_set(&system) {
        return Err(no("variable_set", format!("{} is set where Sepia runs, and it wins over a mailbox given here.", crate::sources::dsn_env(&system)), "Remove it where Sepia runs to give the mailbox here."));
    }
    if let Err(why) = sealed::Key::from_env() {
        return Err(no("no_secrets_key", why.message(), sealed::HOW_TO_SET));
    }
    let (found, login) = check_email(engine, fields)?;
    let origin = origin(body)?;
    let ceiling = ceiling_of(engine, &body["choices"])?;
    crate::logins::seal_login(engine, actor, &system, "mail", "typed", &login)?;
    let hour = body["choices"]["digest_hour"].as_i64().filter(|h| (0..24).contains(h)).unwrap_or(7);
    let compartments: Vec<String> = ceiling.compartments.iter().cloned().collect();
    mail::set_config(engine, &json!({ "system": system, "app_url": origin, "digest_hour": hour, "compartments": compartments })).map_err(|why| no("refused", why, "Check the choices, then turn it on again."))?;
    engine.client.execute("UPDATE sepia.settings SET value = value || jsonb_build_object('found', $1::jsonb) WHERE key = 'mail'", &[&json!({ "line": found["line"], "address": found["address"] })]).ok();
    Ok(json!({ "on": "email", "line": found["line"] }))
}

// The firm's mailbox (Email)

/// The mail system an app keeps as threads, such as the Email app's mailbox: a mail profile a thread type's actions
/// send through. Its login is given here, apart from Sepia's own mailbox above.
fn thread_mailbox(engine: &Engine<'_>) -> Option<(String, String)> {
    let ont = &engine.compiled.ontology;
    let threads: Vec<&sepia_ontology::model::ObjectType> = ont.object_types.iter().filter(|(ty, _)| sepia_schema::apps::is_a_thread(ont, ty)).map(|(_, t)| t).collect();
    let mut found: Vec<(String, String)> = engine
        .compiled
        .profiles
        .iter()
        .filter(|(_, p)| p.connector_type == "mail")
        .filter(|(name, _)| {
            threads.iter().any(|t| t.actions.values().any(|a| a.effects.iter().any(|e| matches!(e, sepia_ontology::model::Effect::Call { system, .. } if system == *name))))
        })
        .map(|(name, p)| (name.clone(), p.level.clone()))
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Where a provider known by the SMTP server it was found at reads its mail over IMAP, if not on the same server.
fn imap_host_for(smtp_host: &str) -> String {
    match smtp_host {
        "smtp.gmail.com" => "imap.gmail.com".to_string(),
        "smtp-mail.outlook.com" | "smtp.office365.com" => "outlook.office365.com".to_string(),
        "smtp.mail.me.com" => "imap.mail.me.com".to_string(),
        "smtp.mail.yahoo.com" => "imap.mail.yahoo.com".to_string(),
        other => match other.strip_prefix("smtp.") {
            Some(rest) => format!("imap.{rest}"),
            None => other.to_string(),
        },
    }
}

/// Why a mail server may not be sent a mailbox's password, if it may not: a cloud's metadata service, by its name, its
/// address or what its name resolves to, answers with the machine's own keys, and no mail server is there.
fn mail_host_refused(host: &str, port: u16) -> Option<Value> {
    (hosts::is_off_limits(host) || hosts::resolves_off_limits(host, port))
        .then(|| no("not_a_mail_server", "That isn't a mail server Sepia may send a password to: it's a cloud's metadata service, or an address no mail server has.", "Give the firm's mail server, such as mail.acme.example."))
}

/// A mail server that speaks JMAP, such as Stalwart: its host and port, and the scheme it's reached with.
struct JmapServer {
    host: String,
    port: u16,
    https: bool,
}

/// Whether the server speaks JMAP for this mailbox: its session, read with the mailbox's login, offers mail and
/// sending, and names only its own host to call. `None` if it doesn't answer as a JMAP server would, and a refusal if
/// it does and won't take the login. Only the server's own host is ever sent the login.
fn jmap_server(given: &str, user: &str, password: &str) -> Result<Option<JmapServer>, Value> {
    let (host, port) = match given.rsplit_once(':') {
        Some((h, p)) => (h.to_lowercase(), p.parse::<u16>().ok()),
        None => (given.to_lowercase(), None),
    };
    let local = hosts::is_local(&host) && hosts::local_allowed();
    let https = !local;
    let port = port.unwrap_or(if https { 443 } else { 80 });
    if let Some(no) = mail_host_refused(&host, port) {
        return Err(no);
    }
    let origin = format!("{}://{host}:{port}", if https { "https" } else { "http" });
    let headers = [("Authorization", format!("Basic {}", base64(format!("{user}:{password}").as_bytes())))];
    for path in ["/.well-known/jmap", "/jmap/session"] {
        let Ok(answer) = call("GET", &format!("{origin}{path}"), &headers, None, "The mail server") else {
            return Ok(None);
        };
        if answer.status == 401 || answer.status == 403 {
            return Err(no("refused", "The mail server didn't take the address and password.", "Check the address and password, or give the user it signs in with."));
        }
        if !answer.ok() || !answer.body["capabilities"].get("urn:ietf:params:jmap:mail").is_some_and(|c| !c.is_null()) {
            continue;
        }
        if answer.body["capabilities"].get("urn:ietf:params:jmap:submission").is_none() {
            return Err(no("no_sending", "The mail server reads mail over JMAP but won't send it.", "Turn on JMAP submission for the account on the mail server, then check again."));
        }
        // An address on the session's own host may be given from its path.
        let given_api = answer.body["apiUrl"].as_str().unwrap_or_default();
        let api = if given_api.starts_with('/') && !given_api.starts_with("//") { format!("{origin}{given_api}") } else { given_api.to_string() };
        let named = hosts::parse(&api).filter(|a| a.host == host && a.https == https && a.port.unwrap_or(if a.https { 443 } else { 80 }) == port);
        if named.is_none() {
            return Err(no("not_its_host", "The mail server's JMAP session names another host to call, so Sepia sent it nothing.", "Set the mail server's public address to its own host, then check again."));
        }
        return Ok(Some(JmapServer { host, port, https }));
    }
    Ok(None)
}

/// Asks Gmail or Microsoft 365 whose mailbox an access token opens: its address, as the account has it, and where the
/// mail connector reaches it, `gmails://host` or `m365s://host`. The token only goes to the provider's own host.
pub(crate) fn api_mailbox(kind: &str, fields: &Value, token: &str) -> Result<(String, String), Value> {
    let (who, scheme, base, own, path, needs) = if kind == "gmail" {
        ("Gmail", "gmail", "https://gmail.googleapis.com", ".googleapis.com", "/gmail/v1/users/me/profile", "is valid and has the Gmail scopes gmail.readonly and gmail.send")
    } else {
        ("Microsoft 365", "m365", "https://graph.microsoft.com", ".microsoft.com", "/v1.0/me", "is valid and has the permissions User.Read, Mail.Read, Mail.Send and Calendars.Read")
    };
    let api = api_base(fields, "api_url", base, &[own])?;
    let answer = call("GET", &format!("{api}{path}"), &[("Authorization", format!("Bearer {token}"))], None, who)?;
    if answer.status == 401 || answer.status == 403 {
        return Err(no("refused", format!("{who} refused the access token."), format!("Check the token {needs}.")));
    }
    if !answer.ok() {
        return Err(no("refused", format!("{who} answered {}.", answer.status), "Try again in a minute."));
    }
    let address = ["emailAddress", "mail", "userPrincipalName"].iter().filter_map(|f| answer.body[*f].as_str()).find(|a| a.contains('@') && a.len() <= 320 && a.chars().all(|c| c.is_ascii_graphic()));
    let address = address.ok_or_else(|| no("refused", format!("{who} named no mailbox for this account."), "Sign in with an account that has a mailbox."))?.to_lowercase();
    let parsed = hosts::parse(&api).ok_or_else(|| no("bad_address", format!("{who}'s address couldn't be read."), "Leave the address empty to use its own."))?;
    let port = parsed.port.map(|p| format!(":{p}")).unwrap_or_default();
    Ok((address, format!("{scheme}{}://{}{port}", if parsed.https { "s" } else { "" }, parsed.host)))
}

/// Checks the firm's mailbox signs in, and gives the login to seal (without requiring Email to be installed yet).
/// A server that speaks JMAP, such as Stalwart, is read and sent through over JMAP; any other sends over SMTP and is
/// read over IMAP, on the provider's IMAP server unless one is given. `kind` may say `jmap` or `smtp` to skip trying
/// the other. Nothing in a refusal quotes what was typed.
pub(crate) fn check_mailbox_fields(preset: Option<&str>, fields: &Value) -> Result<(Value, String), Value> {
    if preset == Some("gmail") {
        let (address, _) = email_parts(fields)?;
        let token = typed(fields, "token", "Access token")?.ok_or_else(|| no("missing_field", "Give the Gmail access token.", "Paste an OAuth access token with Gmail read/send scope."))?;
        let (_, at) = api_mailbox("gmail", fields, token)?;
        let login = format!("{at}?access_token={}&from={}", encoded(token), encoded(&address));
        return Ok((json!({ "line": format!("Gmail ({address})"), "address": address, "kind": "gmail" }), login));
    }
    if preset == Some("m365") {
        let (address, _) = email_parts(fields)?;
        let token = typed(fields, "token", "Access token")?.ok_or_else(|| no("missing_field", "Give the Microsoft 365 access token.", "Paste an OAuth access token with the Mail.Read, Mail.Send and Calendars.Read permissions."))?;
        let (_, at) = api_mailbox("m365", fields, token)?;
        let login = format!("{at}?access_token={}&from={}", encoded(token), encoded(&address));
        return Ok((json!({ "line": format!("Microsoft 365 ({address})"), "address": address, "kind": "m365" }), login));
    }
    let (address, domain) = email_parts(fields)?;
    let password = typed(fields, "password", "Password")?.ok_or_else(|| no("missing_field", "Give the mailbox's password.", "It's the password the firm's mailbox signs in with. An app password works where the provider asks for one."))?;
    let kind = typed(fields, "kind", "Kind")?.or(preset).unwrap_or("any");
    if !["any", "jmap", "smtp"].contains(&kind) {
        return Err(no("bad_field", "That isn't a kind of mail server Sepia reads.", "Leave it out, or give jmap or smtp."));
    }
    // A provider Sepia knows by name speaks IMAP and SMTP. Any other server is asked whether it speaks JMAP first.
    if kind != "smtp" && (kind == "jmap" || known_server(&domain).is_none()) {
        let given = typed(fields, "server", "Mail server")?.map(str::to_string).or_else(|| find_server(&domain).map(|s| s.host));
        let Some(given) = given else {
            return Err(no("no_server", format!("Sepia couldn't find the mail server for {domain}."), "Give the mail server's name below, such as mail.acme.example."));
        };
        if !given.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == ':') {
            return Err(no("bad_field", "That isn't a server's name.", "Give the server as mail.acme.example, or mail.acme.example:443."));
        }
        if hosts::is_local(given.rsplit_once(':').map(|(h, _)| h).unwrap_or(&given)) && !hosts::local_allowed() {
            return Err(no("local", "A mail server on this machine isn't allowed here.", "Give the firm's mail server."));
        }
        let user = typed(fields, "user", "User")?.unwrap_or(&address).to_string();
        match jmap_server(&given, &user, password)? {
            Some(server) => {
                let login = format!(
                    "{}://{}:{}@{}:{}?from={}",
                    if server.https { "jmaps" } else { "jmap" },
                    encoded(&user),
                    encoded(password),
                    server.host,
                    server.port,
                    encoded(&address)
                );
                return Ok((json!({ "line": format!("{}, over JMAP", server.host), "address": address, "kind": "jmap" }), login));
            }
            None if kind == "jmap" => {
                return Err(no("no_jmap", "That mail server doesn't speak JMAP.", "Leave the kind out, so Sepia sends over SMTP and reads over IMAP."));
            }
            None => {}
        }
    }
    let server = match typed(fields, "server", "Mail server")? {
        Some(given) => given_server(given)?,
        None => find_server(&domain).ok_or_else(|| no("no_server", format!("Sepia couldn't find the mail server for {domain}."), "Give the mail server's name below, such as mail.acme.example."))?,
    };
    let (imap_host, imap_port) = match typed(fields, "imap_server", "IMAP server")? {
        Some(given) => {
            let imap = given_server(given)?;
            let port = if given.contains(':') { imap.port } else if imap.security == "none" { 143 } else { 993 };
            (imap.host, port)
        }
        None => (imap_host_for(&server.host), 993),
    };
    if let Some(no) = mail_host_refused(&imap_host, imap_port) {
        return Err(no);
    }
    let imap_security = if hosts::is_local(&imap_host) && hosts::local_allowed() { "none" } else { "tls" };
    // Most mailboxes sign in with their address; some with a name of their own.
    let user = typed(fields, "user", "User")?.unwrap_or(&address).to_string();
    smtp_check(&server, &user, password).map_err(|why| no("refused", why, "Check the address and password, or give the mail server below."))?;
    let login = format!(
        "smtp://{}:{}@{}:{}?security={}&from={}&imap={imap_port}&imap_host={imap_host}&imap_security={imap_security}",
        encoded(&user),
        encoded(password),
        server.host,
        server.port,
        server.security,
        encoded(&address)
    );
    Ok((json!({ "line": format!("{}, read at {imap_host}", server.found), "address": address, "kind": "smtp" }), login))
}

fn check_mailbox(engine: &mut Engine<'_>, fields: &Value) -> Result<(Value, String), Value> {
    let Some((system, level)) = thread_mailbox(engine) else {
        return Err(no("no_mailbox", "No app keeps a mailbox as threads in this model.", "Install Email in Build's Apps first, then come back."));
    };
    let (mut found, login) = check_mailbox_fields(None, fields)?;
    found["system"] = json!(system);
    found["level"] = json!(level);
    Ok((found, login))
}

/// Turns the firm's mailbox on: its login is checked, then sealed for the mail system the thread app sends through,
/// which the outbox worker opens to read and send. It's never shown again.
fn on_mailbox(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<Value, Value> {
    let system = thread_mailbox(engine).map(|(s, _)| s).unwrap_or_default();
    if crate::sources::login_set(&system) {
        return Err(no("variable_set", format!("{} is set where Sepia runs, and it wins over a mailbox given here.", crate::sources::dsn_env(&system)), "Remove it where Sepia runs to give the mailbox here."));
    }
    if let Err(why) = sealed::Key::from_env() {
        return Err(no("no_secrets_key", why.message(), sealed::HOW_TO_SET));
    }
    let (found, login) = check_mailbox(engine, &body["fields"])?;
    crate::logins::keep_mailbox(engine, actor, &system, "typed", &found, &login)?;
    Ok(json!({ "on": "mailbox", "system": system, "line": found["line"] }))
}

// Models

/// A model provider: its name, its API's address, the hosts its key may go to, and where it runs.
struct Provider {
    name: &'static str,
    base: &'static str,
    hosts: &'static [&'static str],
    runs: &'static str,
    region: &'static str,
}

fn provider(id: &str) -> Option<Provider> {
    let p = |name, base, hosts, runs, region| Some(Provider { name, base, hosts, runs, region });
    match id {
        "anthropic" => p("Anthropic", "https://api.anthropic.com/v1", &["api.anthropic.com"], "external", "Anthropic, United States"),
        "openai" => p("OpenAI", "https://api.openai.com/v1", &["api.openai.com"], "external", "OpenAI, United States"),
        "gemini" => p("Google Gemini", "https://generativelanguage.googleapis.com/v1beta/openai", &["generativelanguage.googleapis.com"], "external", "Google, United States"),
        "mistral" => p("Mistral", "https://api.mistral.ai/v1", &["api.mistral.ai"], "external", "Mistral, France"),
        "fireworks" => p("Fireworks AI", "https://api.fireworks.ai/inference/v1", &["api.fireworks.ai"], "external", "Fireworks AI, United States"),
        "together" => p("Together AI", "https://api.together.ai/v1", &["api.together.ai", "us-api.together.ai", "api.together.xyz"], "external", "Together AI, United States"),
        "groq" => p("Groq", "https://api.groq.com/openai/v1", &["api.groq.com"], "external", "Groq, United States"),
        "cerebras" => p("Cerebras", "https://api.cerebras.ai/v1", &["api.cerebras.ai"], "external", "Cerebras, United States"),
        "openrouter" => p("OpenRouter", "https://openrouter.ai/api/v1", &["openrouter.ai"], "external", "OpenRouter, which passes it on to whoever runs the model"),
        "deepinfra" => p("DeepInfra", "https://api.deepinfra.com/v1/openai", &["api.deepinfra.com"], "external", "DeepInfra, United States"),
        "nebius" => p("Nebius", "https://api.tokenfactory.nebius.com/v1", &["api.tokenfactory.nebius.com"], "external", "Nebius, Netherlands"),
        "huggingface" => p("Hugging Face", "https://router.huggingface.co/v1", &["router.huggingface.co"], "external", "Hugging Face, which passes it on to whoever runs the model"),
        "azure" => p("Azure OpenAI", "", &[], "external", "Your Azure tenant"),
        "ollama" => p("Ollama", "http://localhost:11434/v1", &[], "inside", "This machine"),
        "other" => p("Any other API", "", &[], "external", "Where its address points"),
        _ => None,
    }
}

/// Whether a provider shows its list of models to anybody, so a list that came back doesn't mean the key works. One of
/// these answers with the model first, before it's added.
fn lists_to_anyone(id: &str) -> bool {
    matches!(id, "openrouter" | "huggingface" | "deepinfra")
}

/// The address a provider's models are called at, from what was given.
fn model_base(id: &str, fields: &Value) -> Result<String, Value> {
    let p = provider(id).ok_or_else(|| no("bad_setup", "That isn't a provider Sepia knows.", "Pick one of the tiles under Add a model."))?;
    let given = |name: &str| fields[name].as_str().map(str::trim).filter(|v| !v.is_empty()).map(|v| v.trim_end_matches('/').to_string());
    match id {
        "azure" => {
            let endpoint = given("endpoint").ok_or_else(|| no("missing_field", "Give the endpoint.", "It's in the Azure portal: your OpenAI resource, Keys and Endpoint."))?;
            let host = hosts::parse(&endpoint).filter(|a| a.https).map(|a| a.host).unwrap_or_default();
            let local = hosts::local_allowed() && hosts::is_local(&host);
            if !(host.ends_with(".openai.azure.com") || host.ends_with(".cognitiveservices.azure.com") || local) {
                return Err(no("not_its_host", "That isn't an Azure OpenAI endpoint.", "It ends in .openai.azure.com: copy it from Keys and Endpoint."));
            }
            Ok(if endpoint.ends_with("/v1") { endpoint } else { format!("{}/openai/v1", endpoint.trim_end_matches("/openai")) })
        }
        "ollama" => Ok(given("address").map(|a| if a.ends_with("/v1") { a } else { format!("{a}/v1") }).unwrap_or_else(|| p.base.to_string())),
        "other" => given("address").ok_or_else(|| no("missing_field", "Give its address.", "It's where the API answers, such as https://models.acme.example/v1.")),
        _ => match given("api_url") {
            Some(url) if hosts::allowed(&url, p.hosts) => Ok(url),
            Some(_) => Err(no("not_its_host", "That isn't the provider's own address.", "Leave the address out, so Sepia uses the provider's own.")),
            None => Ok(p.base.to_string()),
        },
    }
}

/// The provider an address belongs to: one given as any other API is still Google's or OpenAI's when that's its host.
fn whose<'i>(id: &'i str, base: &str) -> &'i str {
    if id != "other" {
        return id;
    }
    let host = hosts::parse(base).map(|a| a.host).unwrap_or_default();
    ids(Kind::Model).find(|i| provider(i).is_some_and(|p| p.hosts.contains(&host.as_str()))).unwrap_or(id)
}

/// The provider one of the models kept is from, as it was added or by its address.
pub(crate) fn provider_of(engine: &mut Engine<'_>, name: &str, url: &str) -> String {
    let given = engine.client.query_opt("SELECT value->>'provider' FROM sepia.settings WHERE key = 'model:' || $1", &[&name]).ok().flatten().and_then(|r| r.get::<_, Option<String>>(0));
    whose(given.as_deref().unwrap_or("other"), url).to_string()
}

/// Who a person knows a provider as: its name, OpenCode for its address, or the host of any other API's.
fn known_as(id: &str, base: &str) -> String {
    let host = hosts::parse(base).map(|a| a.host).unwrap_or_default();
    match whose(id, base) {
        "other" if host == "opencode.ai" => "OpenCode".to_string(),
        "other" if !host.is_empty() => host,
        id => provider(id).map(|p| p.name).unwrap_or("The provider").to_string(),
    }
}

/// Where a provider's models are, and the key that goes with them.
struct Access {
    base: String,
    key: Option<String>,
    /// The variable the key is set in where Sepia runs, when it came from there: another model of the provider's then
    /// reads the same one, and nothing is sealed.
    set_in: Option<String>,
}

/// A provider that's connected already, by the name of one of its models: its address and its key, which opens only
/// for the address it was given for, so it never goes anywhere else.
fn connected(engine: &mut Engine<'_>, name: &str) -> Result<Access, Value> {
    let levels = engine.compiled.ontology.levels.clone();
    let gone = || no("not_found", "That provider isn't connected any more.", "Connect it again under Add a provider.");
    let endpoint = sepia_gateway::load(&mut engine.client, &levels, name).map_err(|_| gone())?.ok_or_else(gone)?;
    let set_in = endpoint.key_env.clone().filter(|slot| keys::value(slot).is_some());
    let key = set_in.as_deref().and_then(keys::value).or_else(|| endpoint.sealed_key.as_ref().map(|k| k.0.clone()));
    if endpoint.key_env.is_some() && key.is_none() {
        return Err(no("no_key", "Its key is missing.", "Give it a new key."));
    }
    Ok(Access { base: endpoint.url, key, set_in })
}

/// Where a provider's models are, and the key that goes with them, checked before anything is sent: as pasted, or with
/// `from`, those of a provider that's connected already.
fn model_access(engine: &mut Engine<'_>, id: &str, fields: &Value) -> Result<Access, Value> {
    if let Some(name) = fields["from"].as_str() {
        return connected(engine, name);
    }
    let base = model_base(id, fields)?;
    let key = typed(fields, "key", "Key")?.map(str::to_string);
    let needs_key = !matches!(id, "ollama" | "other");
    if needs_key && key.is_none() {
        return Err(no("missing_field", "Paste the key.", "Make one in the provider's console, for Sepia alone, so it's easy to stop later."));
    }
    let local = hosts::parse(&base).is_some_and(|a| hosts::is_local(&a.host));
    if !base.starts_with("https://") && !local {
        return Err(no("needs_https", "A key only goes over https.", "Give the address starting https://, unless the model runs on this machine."));
    }
    Ok(Access { base, key, set_in: None })
}

/// The jobs a model can be given as it's added: answers and agents, drafting the firm's model, search, and reranking
/// what search finds. The one for answers is every agent's too, until agents are given another.
const JOBS: [&str; 4] = ["copilot", "modelling", "embeddings", "reranking"];

fn bad_job() -> Value {
    no("bad_job", "That isn't a job a model can be given here.", "Use copilot, modelling, embeddings or reranking.")
}

/// The models Sepia suggests for each job, by provider (or, for any other API, its host), best first: answers and
/// agents, drafting, then search. One is only suggested when the provider lists it, so a list that's out of date
/// suggests nothing rather than a model that isn't there.
const SUGGESTED: [(&str, [&[&str]; 3]); 7] = [
    ("anthropic", [&["claude-sonnet-5-5", "claude-sonnet-4-5", "claude-sonnet-4"], &["claude-opus-5-5", "claude-opus-4-5", "claude-opus-4-1", "claude-sonnet-4-5"], &[]]),
    ("openai", [&["gpt-5.2", "gpt-5.1", "gpt-5", "gpt-4.1"], &["gpt-5.2", "gpt-5.1", "gpt-5", "gpt-4.1"], &["text-embedding-3-small", "text-embedding-3-large"]]),
    ("gemini", [&["gemini-3-pro-preview", "gemini-2.5-pro", "gemini-2.5-flash"], &["gemini-3-pro-preview", "gemini-2.5-pro"], &["gemini-embedding-001", "text-embedding-004"]]),
    ("mistral", [&["mistral-medium-latest", "mistral-large-latest"], &["mistral-large-latest", "mistral-medium-latest"], &["mistral-embed"]]),
    ("fireworks", [&["accounts/fireworks/models/kimi-k3", "accounts/fireworks/models/glm-5p3-flash"], &["accounts/fireworks/models/kimi-k3", "accounts/fireworks/models/glm-5p3-flash"], &["fireworks/qwen3-embedding-8b", "accounts/fireworks/models/qwen3-embedding-8b"]]),
    ("ollama", [&["qwen3", "gpt-oss", "llama3.3", "mistral-small"], &["qwen3", "gpt-oss", "llama3.3"], &["nomic-embed-text", "mxbai-embed-large", "bge-m3"]]),
    ("opencode.ai", [&["kimi-k2.5", "kimi-k2", "glm-4.7", "claude-sonnet-4-5"], &["glm-4.7", "glm-4.6", "kimi-k2.5", "claude-opus-4-5"], &[]]),
];

/// Whether a listed model is the one named: the same, or it with a date (`-20250929`, `-2025-04-14`) or a tag (`:8b`).
fn is_named(listed: &str, name: &str) -> bool {
    let Some(rest) = listed.strip_prefix(name) else { return false };
    rest.is_empty() || rest.starts_with(':') || rest.strip_prefix('-').is_some_and(|r| r.len() >= 4 && r.starts_with("20") && r[..4].bytes().all(|b| b.is_ascii_digit()))
}

/// Whether a model says how well a text answers a question, by its name.
fn reranks(model: &str) -> bool {
    model.to_lowercase().contains("rerank")
}

/// Whether a model turns text into vectors, by its name.
fn embeds(model: &str) -> bool {
    let m = model.to_lowercase();
    // Some list a model under who made it, as in `baai/bge-m3`.
    let own = m.rsplit('/').next().unwrap_or(&m);
    !reranks(&m) && (m.contains("embed") || ["bge-", "all-minilm", "gte-", "e5-"].iter().any(|w| own.starts_with(w)) || own.contains("-e5-"))
}

/// Whether a model can't hold a conversation, by its name: speech, images, moderation, vectors, or reranking.
fn cant_chat(model: &str) -> bool {
    let m = model.to_lowercase();
    embeds(&m) || reranks(&m) || ["tts", "whisper", "dall-e", "moderation", "transcribe", "realtime", "audio", "image", "davinci", "babbage", "sora", "flux", "stable-diffusion"].iter().any(|w| m.contains(w))
}

/// The model Sepia suggests for each job from those listed, where it knows one.
fn suggested(id: &str, base: &str, chat: &[String], vectors: &[String]) -> Value {
    let host = hosts::parse(base).map(|a| a.host).unwrap_or_default();
    let id = whose(id, base);
    let key = if id == "other" { host.as_str() } else { id };
    let Some((_, lists)) = SUGGESTED.iter().find(|(k, _)| *k == key) else { return json!({}) };
    let mut found = serde_json::Map::new();
    for (job, names) in JOBS.iter().zip(lists) {
        let listed = if *job == "embeddings" { vectors } else { chat };
        if let Some(model) = names.iter().find_map(|n| listed.iter().find(|l| is_named(l, n))) {
            found.insert(job.to_string(), json!(model));
        }
    }
    Value::Object(found)
}

fn check_model(engine: &mut Engine<'_>, id: &str, fields: &Value) -> Result<Value, Value> {
    let access = model_access(engine, id, fields)?;
    list_models(id, &access)
}

/// Asks a provider which models its key may use.
fn list_models(id: &str, access: &Access) -> Result<Value, Value> {
    let (base, key) = (&access.base, &access.key);
    let who = known_as(id, base);
    let region = provider(whose(id, base)).map(|p| p.region).unwrap_or("Where its address points");
    let mut headers = Vec::new();
    if let Some(key) = key {
        headers.push(("Authorization", format!("Bearer {key}")));
        headers.extend(sepia_gateway::provider_headers(base, key));
    }
    // Cohere lists twenty at a time unless it's asked for more.
    let all = if hosts::parse(base).is_some_and(|a| a.host == "api.cohere.com") { "?page_size=1000" } else { "" };
    let listed = call("GET", &format!("{base}/models{all}"), &headers, None, &who)?;
    // What the provider said goes behind Details, the key taken out of it.
    let said = || sepia_gateway::scrub(&format!("{} {}", listed.status, listed.text.trim()), key.as_deref());
    if listed.status == 401 || listed.status == 403 {
        let console = if id == "other" && who != "OpenCode" { "where it was made".to_string() } else { format!("{who}'s console") };
        let mut refused = no("refused", "The key was refused.", format!("Copy it again from {console}."));
        refused["said"] = json!(said());
        return Err(refused);
    }
    // Some have no list, such as a server that only reranks. Its model is typed, and tried as it's added.
    if id == "other" && [404, 405, 501].contains(&listed.status) {
        return Ok(json!({ "line": "It has no list of models", "unlisted": true, "models": [], "chat": [], "vectors": [], "rerankers": [], "suggested": {}, "runs": region, "url": base }));
    }
    if !listed.ok() {
        let mut refused = no("refused", format!("{who} didn't list its models."), "Check the address, then try again.");
        refused["said"] = json!(said());
        return Err(refused);
    }
    // Under `data` or `models`, or as Together gives it, the list by itself.
    let models: Vec<String> = listed.body["data"].as_array().or(listed.body["models"].as_array()).or(listed.body.as_array()).into_iter().flatten().filter_map(|m| m["id"].as_str().or(m["name"].as_str()).map(str::to_string)).take(MOST_MODELS).collect();
    if models.is_empty() {
        return Err(no("no_models", format!("{who} lists no models for that key."), "Check the key may use models, or that a model is deployed."));
    }
    let line = if key.is_some() && !lists_to_anyone(whose(id, base)) { format!("Key works · {} models", models.len()) } else { format!("Found {} models", models.len()) };
    let chat: Vec<String> = models.iter().filter(|m| !cant_chat(m)).cloned().collect();
    let vectors: Vec<String> = models.iter().filter(|m| embeds(m)).cloned().collect();
    let rerankers: Vec<String> = models.iter().filter(|m| reranks(m)).cloned().collect();
    let suggested = suggested(id, base, &chat, &vectors);
    Ok(json!({ "line": line, "models": models, "chat": chat, "vectors": vectors, "rerankers": rerankers, "suggested": suggested, "runs": region, "url": base }))
}

/// What a provider's model does, which is what it's tried with and which jobs it's offered for.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Chat,
    Search,
    Rerank,
}

impl Does {
    /// As somebody said, by the jobs it's given, or by its name.
    fn of(model: &str, said: &Value, jobs: &[&str]) -> Self {
        match said.as_str() {
            Some("chat") => Does::Chat,
            Some("search") => Does::Search,
            Some("rerank") => Does::Rerank,
            _ if jobs.contains(&"embeddings") => Does::Search,
            _ if jobs.contains(&"reranking") || reranks(model) => Does::Rerank,
            _ if embeds(model) => Does::Search,
            _ => Does::Chat,
        }
    }

    fn said(self) -> &'static str {
        match self {
            Does::Chat => "chat",
            Does::Search => "search",
            Does::Rerank => "rerank",
        }
    }
}

/// How long a model's vectors are asked to be, when what it gives by itself is longer than the index takes.
const SHORTER: i32 = 1536;

/// Tries a model for search with a few titles of Sepia's own, and measures how close a match has to be with it. One
/// whose vectors are longer than the index takes is asked for shorter ones. Gives the lengths it's asked for and gave.
fn try_search(engine: &mut Engine<'_>, endpoint: &mut sepia_gateway::Endpoint) -> sepia_gateway::Tried {
    let mut tried = sepia_gateway::try_embed(&mut engine.client, endpoint);
    if tried.length.is_some_and(|l| l > LONGEST_INDEXED) {
        endpoint.dimensions = Some(SHORTER);
        tried = sepia_gateway::try_embed(&mut engine.client, endpoint);
    }
    let too_long = |length: usize| format!("Its vectors are {length} long, and Sepia's search takes at most {LONGEST_INDEXED}.");
    if let (None, Some(length)) = (&tried.failed, tried.length)
        && length > LONGEST_INDEXED
    {
        tried.failed = Some(too_long(length));
        tried.outcome = "refused".to_string();
    }
    if tried.failed.is_none() {
        let (scale, exchanges) = sepia_search::scale::measure(&Embedder::Hosted(endpoint.clone()));
        for exchange in exchanges {
            let _ = sepia_gateway::log(&mut engine.client, &sepia_gateway::test_purpose(), &exchange);
        }
        endpoint.closest_distance = scale.ok().map(|s| s.closest);
    }
    tried
}

/// Tries a model with what it does, holding nothing of the firm's.
fn try_it(engine: &mut Engine<'_>, does: Does, endpoint: &mut sepia_gateway::Endpoint) -> sepia_gateway::Tried {
    match does {
        Does::Chat => sepia_gateway::try_chat(&mut engine.client, endpoint),
        Does::Search => try_search(engine, endpoint),
        Does::Rerank => sepia_gateway::try_rerank(&mut engine.client, endpoint),
    }
}

/// A provider's model as it's tried before anything of it is kept.
fn candidate(id: &str, access: &Access, model: &str, name: &str) -> sepia_gateway::Endpoint {
    let local = hosts::parse(&access.base).is_some_and(|a| hosts::is_local(&a.host));
    sepia_gateway::Endpoint {
        key_env: access.key.as_ref().map(|_| access.set_in.clone().unwrap_or_else(|| sepia_gateway::model_slot(name))),
        sealed_key: access.key.clone().map(keys::Opened),
        name: name.to_string(),
        url: access.base.clone(),
        model: model.to_string(),
        runs: if local { "inside" } else { provider(id).map(|p| p.runs).unwrap_or("external") }.to_string(),
        // Nothing of the firm's is sent, so the lowest level is enough.
        highest_level: 0,
        compartments: Vec::new(),
        trained_level: None,
        trained_compartments: Vec::new(),
        dimensions: None,
        closest_distance: None,
    }
}

/// Tries one model for one job with a tiny request that holds nothing of the firm's, before anything is kept. The key
/// as pasted, or as its variable has it, goes only to the provider's own address. Says how long it took to answer, or
/// in plain words why it didn't, with what the provider said, the key taken out, for Details.
fn try_model(engine: &mut Engine<'_>, id: &str, body: &Value) -> Result<Value, Value> {
    let access = model_access(engine, id, &body["fields"])?;
    let model = typed(&body["choices"], "model", "The model")?.ok_or_else(|| no("missing_field", "Pick a model.", "Choose one from the list."))?.to_string();
    let job = body["choices"]["job"].as_str().unwrap_or("copilot");
    if !JOBS.contains(&job) {
        return Err(bad_job());
    }
    let mut endpoint = candidate(id, &access, &model, &endpoint_name(&model));
    let does = match job {
        "embeddings" => Does::Search,
        "reranking" => Does::Rerank,
        _ => Does::Chat,
    };
    let tried = try_it(engine, does, &mut endpoint);
    let seconds = (f64::from(tried.millis) / 100.0).round() / 10.0;
    Ok(match tried.failed {
        None => json!({ "works": true, "seconds": seconds }),
        Some(_) => json!({ "works": false, "why": plainly(&known_as(id, &access.base), &tried), "said": tried.said }),
    })
}

/// Why a model didn't answer, in plain words, from what its provider said: the key refused, a plan that doesn't
/// allow it, no credit, no such model, too busy, or not reached. Anything else gets a general line.
fn plainly(who: &str, tried: &sepia_gateway::Tried) -> String {
    let said = tried.said.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| said.contains(w));
    let status = tried.status.unwrap_or(0);
    match tried.outcome.as_str() {
        // Sepia's own words already, such as a key that may only go over https.
        "no_key" | "refused" => return tried.failed.clone().unwrap_or_default(),
        "gave_up" if tried.status.is_none() => return format!("{who} can't be reached from Sepia's server."),
        "bad_reply" => return format!("{who} answered, but not as this job needs."),
        _ => {}
    }
    if status == 401 || says(&["invalid api key", "invalid_api_key", "incorrect api key", "invalid x-api-key", "authentication"]) {
        format!("{who} refused the key for this model.")
    } else if says(&["coding agent", "coding tool"]) {
        format!("{who} only lets coding tools use this plan.")
    } else if status == 402 || says(&["insufficient_quota", "credit", "balance", "billing"]) {
        format!("The {who} account has no credit left.")
    } else if status == 404 || says(&["model_not_found", "does not exist", "no such model", "unknown model", "not found"]) {
        format!("{who} has no model by that name.")
    } else if status == 403 || says(&["not allowed", "not available", "permission", "plan", "tier", "subscription", "upgrade"]) {
        format!("Your {who} plan doesn't include this model.")
    } else if status == 429 || says(&["rate limit", "rate_limit", "overloaded"]) {
        format!("{who} is busy right now.")
    } else {
        format!("{who} didn't answer.")
    }
}

/// An endpoint's name from its model's: lower case, with anything but letters and digits as a dash. Google lists its
/// models as `models/gemini-…`, and Fireworks as `accounts/fireworks/models/…`, which says nothing.
fn endpoint_name(model: &str) -> String {
    let mut name: String = model.trim_start_matches("accounts/fireworks/").trim_start_matches("models/").to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    while name.contains("--") {
        name = name.replace("--", "-");
    }
    let name = name.trim_matches('-').chars().take(60).collect::<String>();
    if name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) { name } else { format!("m-{name}") }
}

/// The name a model is kept under: its own, unless another provider's model has it already, which then keeps it.
fn free_name(engine: &mut Engine<'_>, name: &str, url: &str) -> Result<String, Value> {
    let taken = |engine: &mut Engine<'_>, name: &str| {
        let row = engine.client.query_opt("SELECT url FROM sepia.ai_endpoints WHERE name = $1", &[&name]).map_err(|_| no("failed", "The model couldn't be added.", "Try again in a minute."))?;
        Ok::<bool, Value>(row.is_some_and(|r| r.get::<_, String>(0) != url.trim_end_matches('/')))
    };
    let mut free = name.to_string();
    let mut n = 2;
    while taken(engine, &free)? {
        free = format!("{name}-{n}");
        n += 1;
    }
    Ok(free)
}

fn add_model(engine: &mut Engine<'_>, actor: &Actor, id: &str, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let access = model_access(engine, id, fields)?;
    let found = list_models(id, &access)?;
    let model = body["choices"]["model"].as_str().unwrap_or_default().trim().to_string();
    if model.is_empty() {
        return Err(no("missing_field", "Pick a model.", "Choose one from the list, or type its name."));
    }
    let unlisted = found["unlisted"] == true;
    if !unlisted && !found["models"].as_array().is_some_and(|m| m.iter().any(|x| x == &json!(model))) {
        return Err(no("bad_model", "Choose one of the models the provider listed.", "Pick it from Model."));
    }
    let ceiling = ceiling_of(engine, &body["choices"])?;
    // The jobs it's given, if any are named, as setup does: each is checked before anything is kept.
    let jobs: Option<Vec<&str>> = body["choices"]["jobs"].as_array().map(|j| j.iter().filter_map(Value::as_str).collect());
    if jobs.as_ref().is_some_and(|j| j.iter().any(|job| !JOBS.contains(job))) {
        return Err(bad_job());
    }
    let does = Does::of(&model, &body["choices"]["does"], jobs.as_deref().unwrap_or_default());
    let name = free_name(engine, &endpoint_name(&model), &access.base)?;
    // One for search is measured, one that reranks has to put the right one of two first, and one no list names, or
    // whose list doesn't show that the key works, has to answer at all.
    let mut tried_as = candidate(id, &access, &model, &name);
    if does != Does::Chat || unlisted || lists_to_anyone(whose(id, &access.base)) {
        let tried = try_it(engine, does, &mut tried_as);
        if tried.failed.is_some() {
            let mut refused = no("refused", plainly(&known_as(id, &access.base), &tried), "Check the model's name and what it does, then add it again.");
            refused["said"] = json!(tried.said);
            return Err(refused);
        }
    }
    let url = access.base;
    let key = access.key.as_deref().filter(|_| access.set_in.is_none());
    let slot = access.set_in.clone().unwrap_or_else(|| sepia_gateway::model_slot(&name));
    if key.is_some() && keys::value(&slot).is_none() && sealed::Key::from_env().is_err() {
        return Err(no("no_secrets_key", sealed::NoKey::NotSet.message(), sealed::HOW_TO_SET));
    }
    let levels = engine.compiled.ontology.levels.clone();
    let compartments: Vec<String> = ceiling.compartments.iter().cloned().collect();
    let new = sepia_gateway::NewEndpoint {
        name: &name,
        url: &url,
        model: &model,
        runs: &tried_as.runs,
        highest_level: &levels[ceiling.level.min(levels.len().saturating_sub(1))],
        compartments: &compartments,
        key_env: access.key.as_ref().map(|_| slot.as_str()),
        dimensions: tried_as.dimensions,
        closest_distance: tried_as.closest_distance,
    };
    sepia_gateway::add(&mut engine.client, &levels, &new).map_err(|why| no("refused", why, "Check the address, then add it again."))?;
    if let Some(key) = key {
        seal_given(engine, actor, &[(slot.as_str(), Some(key))], &sepia_gateway::model_use(&name, &url))?;
    }
    match &jobs {
        Some(jobs) => {
            for job in jobs {
                sepia_gateway::assign(&mut engine.client, job, &name).map_err(|why| no("refused", why, "Add it again."))?;
                if *job == "copilot" {
                    for_agents(engine, &name);
                }
            }
        }
        // Otherwise the first model answers the copilot, so asking works as soon as one's added.
        None if does != Does::Chat || cant_chat(&model) => {}
        None => {
            let copilot = engine.client.query_opt("SELECT 1 FROM sepia.ai_jobs WHERE job = 'copilot'", &[]).ok().flatten().is_some();
            if !copilot {
                let _ = sepia_gateway::assign(&mut engine.client, "copilot", &name);
                for_agents(engine, &name);
            }
        }
    }
    engine.client.execute("INSERT INTO sepia.settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&format!("model:{name}"), &json!({ "provider": id, "does": does.said() })]).ok();
    Ok(json!({ "added": name, "model": model }))
}

/// Gives agents the model that answers, when they have none yet, so a new agent works without choosing one.
fn for_agents(engine: &mut Engine<'_>, name: &str) {
    let set = engine.client.query_opt("SELECT 1 FROM sepia.ai_jobs WHERE job = $1", &[&sepia_gateway::AGENTS]).ok().flatten().is_some();
    if !set {
        let _ = sepia_gateway::assign(&mut engine.client, sepia_gateway::AGENTS, name);
    }
}

/// The models of the provider `name` is one of: those called at the same address.
fn siblings(engine: &mut Engine<'_>, name: &str) -> Result<Vec<String>, Value> {
    let rows = engine
        .client
        .query("SELECT name FROM sepia.ai_endpoints WHERE url = (SELECT url FROM sepia.ai_endpoints WHERE name = $1) ORDER BY name", &[&name])
        .map_err(|_| no("failed", "The provider couldn't be read.", "Try again in a minute."))?;
    if rows.is_empty() {
        return Err(no("not_found", "That provider isn't connected any more.", "Connect it again under Add a provider."));
    }
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// Gives a connected provider a new key, checked with it first, sealed for each of its models.
fn replace_key(engine: &mut Engine<'_>, actor: &Actor, name: &str, fields: &Value) -> Result<Value, Value> {
    let models = siblings(engine, name)?;
    let failed = |_| no("failed", "The key couldn't be kept.", "Try again in a minute.");
    let key = typed(fields, "key", "Key")?.ok_or_else(|| no("missing_field", "Paste the key.", "Make one in the provider's console, for Sepia alone, so it's easy to stop later."))?;
    let row = engine.client.query_one("SELECT e.url, s.value->>'provider' FROM sepia.ai_endpoints e LEFT JOIN sepia.settings s ON s.key = 'model:' || e.name WHERE e.name = $1", &[&name]).map_err(failed)?;
    let (url, id): (String, Option<String>) = (row.get(0), row.get(1));
    let in_place: Vec<Option<String>> = engine.client.query("SELECT key_env FROM sepia.ai_endpoints WHERE name = ANY($1)", &[&models]).map_err(failed)?.iter().map(|r| r.get(0)).collect();
    if in_place.iter().flatten().any(|slot| keys::value(slot).is_some()) {
        return Err(no("set_where_it_runs", "Its key is set where Sepia runs, which wins over one given here.", "Change it there, then restart Sepia."));
    }
    if let Err(why) = sealed::Key::from_env() {
        return Err(no("no_secrets_key", why.message(), sealed::HOW_TO_SET));
    }
    sepia_gateway::check_url(&url, "external", true).map_err(|why| no("needs_https", why, "Connect the provider again at an https address."))?;
    let found = list_models(id.as_deref().unwrap_or("other"), &Access { base: url.clone(), key: Some(key.to_string()), set_in: None })?;
    for model in &models {
        let slot = sepia_gateway::model_slot(model);
        seal_given(engine, actor, &[(slot.as_str(), Some(key))], &sepia_gateway::model_use(model, &url))?;
        engine.client.execute("UPDATE sepia.ai_endpoints SET key_env = $2 WHERE name = $1", &[model, &slot]).map_err(failed)?;
    }
    Ok(json!({ "replaced": models, "line": found["line"] }))
}

/// Disconnects a provider: each of its models goes, and so do the keys sealed for them.
fn disconnect(engine: &mut Engine<'_>, actor: &Actor, name: &str) -> Result<Value, Value> {
    let models = siblings(engine, name)?;
    for model in &models {
        remove_model(engine, actor, model)?;
    }
    Ok(json!({ "disconnected": models }))
}

fn remove_model(engine: &mut Engine<'_>, actor: &Actor, name: &str) -> Result<Value, Value> {
    let failed = |_| no("failed", "The model couldn't be removed.", "Try again in a minute.");
    let found = engine.client.query_opt("SELECT key_env FROM sepia.ai_endpoints WHERE name = $1", &[&name]).map_err(failed)?;
    let Some(row) = found else { return Err(no("not_found", "There's no such model.", "It may have been removed already.")) };
    let slot: Option<String> = row.get(0);
    // An agent it worked for goes on with the default, if there is one, so what it earned with this one ends.
    crate::agents::end_rooms_on(&mut engine.client, name, &actor.id).map_err(failed)?;
    engine.client.execute("DELETE FROM sepia.ai_jobs WHERE endpoint = $1", &[&name]).map_err(failed)?;
    engine.client.execute("DELETE FROM sepia.endpoint_prices WHERE endpoint = $1", &[&name]).map_err(failed)?;
    engine.client.execute("DELETE FROM sepia.ai_endpoints WHERE name = $1", &[&name]).map_err(failed)?;
    engine.client.execute("DELETE FROM sepia.settings WHERE key = $1", &[&format!("model:{name}")]).map_err(failed)?;
    if let Some(slot) = slot.filter(|s| *s == sepia_gateway::model_slot(name)) {
        keys::forget(&mut engine.client, &[&slot]).map_err(|why| no("failed", why, "Try again in a minute."))?;
    }
    Ok(json!({ "removed": name }))
}

// Sign-in

fn sign_in_name(id: &str) -> &'static str {
    match id {
        "entra" => "Microsoft",
        "okta" => "Okta",
        "google" => "Google",
        _ => "your company account",
    }
}

/// The provider's issuer, from what was given: Entra's from the firm's domain, Okta's from its domain, Google's own,
/// or the issuer typed for any other.
fn issuer(id: &str, fields: &Value) -> Result<String, Value> {
    match id {
        "entra" => {
            let login = api_base(fields, "login_url", teams::DEFAULT_LOGIN, teams::LOGIN_HOSTS)?;
            let domain = typed(fields, "domain", "Microsoft domain")?.ok_or_else(|| no("missing_field", "Give the firm's Microsoft domain.", "It's the domain in the firm's email addresses, such as acme.example."))?;
            let tenant = tenant_of(&login, &domain.to_lowercase())?;
            Ok(format!("{login}/{tenant}/v2.0"))
        }
        "okta" => {
            let domain = typed(fields, "domain", "Okta domain")?.ok_or_else(|| no("missing_field", "Give your Okta domain.", "It's the address you sign in to Okta at, such as acme.okta.com."))?;
            let url = if domain.contains("://") { domain.trim_end_matches('/').to_string() } else { format!("https://{}", domain.trim_end_matches('/')) };
            let host = hosts::parse(&url).map(|a| a.host).unwrap_or_default();
            let local = hosts::local_allowed() && hosts::is_local(&host);
            if !(host.ends_with(".okta.com") || host.ends_with(".oktapreview.com") || host.ends_with(".okta-emea.com") || local) {
                return Err(no("not_its_host", "That isn't an Okta domain.", "It ends in .okta.com, such as acme.okta.com."));
            }
            Ok(url)
        }
        "google" => Ok(fields["issuer_url"].as_str().filter(|u| hosts::local_allowed() && hosts::is_local_url(u)).unwrap_or("https://accounts.google.com").trim_end_matches('/').to_string()),
        _ => {
            let url = typed(fields, "issuer", "Issuer address")?.ok_or_else(|| no("missing_field", "Give the issuer address.", "It's in your provider's OpenID Connect settings, starting https://."))?;
            Ok(url.trim_end_matches('/').to_string())
        }
    }
}

fn check_sign_in(id: &str, fields: &Value) -> Result<Value, Value> {
    let issuer = issuer(id, fields)?;
    let parsed = hosts::parse(&issuer);
    if !parsed.as_ref().is_some_and(|a| a.https || (hosts::local_allowed() && hosts::is_local(&a.host))) {
        return Err(no("needs_https", "The issuer has to start with https://.", "Copy it from your provider's OpenID Connect settings."));
    }
    typed(fields, "client_id", "Client ID")?.ok_or_else(|| no("missing_field", "Give the client ID.", "It's on the app you registered for Sepia, in the provider."))?;
    let meta = call("GET", &format!("{issuer}/.well-known/openid-configuration"), &[], None, sign_in_name(id))?;
    if !meta.ok() || meta.body["issuer"].as_str().map(|i| i.trim_end_matches('/')) != Some(issuer.as_str()) {
        return Err(no("refused", format!("{} doesn't answer as that issuer.", sign_in_name(id)), "Check the domain or issuer, then try again."));
    }
    let host = parsed.map(|a| a.host).unwrap_or_default();
    Ok(json!({ "line": format!("{} answers, at {host}", if id == "oidc" { "Your provider" } else { sign_in_name(id) }), "issuer": issuer }))
}

fn on_sign_in(engine: &mut Engine<'_>, actor: &Actor, id: &str, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let found = check_sign_in(id, fields)?;
    let origin = origin(body)?;
    let issuer = found["issuer"].as_str().unwrap_or_default().to_string();
    let secret = typed(fields, "client_secret", "Client secret")?;
    if secret.is_none() && keys::value(oidc::SECRET_SLOT).is_none() && keys::open_sealed(&mut engine.client, oidc::SECRET_SLOT, &oidc::sign_in_use(&issuer)).is_none() {
        return Err(no("missing_field", "Paste the client secret.", "It's on the app you registered for Sepia, in the provider."));
    }
    let config = json!({
        "provider": id, "name": sign_in_name(id), "issuer": issuer, "client_id": typed(fields, "client_id", "Client ID")?, "secret_env": oidc::SECRET_SLOT,
        "claim": "email", "redirect": origin,
    });
    oidc::set_config(&mut engine.client, &config).map_err(|why| no("refused", why, "Check the fields, then turn it on again."))?;
    seal_given(engine, actor, &[(oidc::SECRET_SLOT, secret)], &oidc::sign_in_use(&issuer))?;
    Ok(json!({ "on": id, "line": found["line"] }))
}

// The audit log's sink

fn check_siem(engine: &mut Engine<'_>, fields: &Value) -> Result<(Value, crate::audit::Sink), Value> {
    let fix = "Give the https address your SIEM takes events at, such as https://siem.acme.example/collect.";
    let url = typed(fields, "url", "Address")?.ok_or_else(|| no("missing_field", "Give the SIEM's address.", fix))?.to_string();
    if let Some(why) = crate::audit::sink_refused(&url) {
        let fix = format!("{fix} A SIEM on Sepia's own server or the firm's network needs SEPIA_ALLOW_LOCAL_SERVICES=1 where Sepia runs.");
        return Err(no("refused_address", format!("Sepia won't send the audit log there: {why}."), fix));
    }
    let auth = crate::audit::Auth::parse(fields["auth"].as_str().unwrap_or("bearer")).ok_or_else(|| no("bad_field", "Choose a bearer token or an HMAC key.", "Pick how batches prove they're from Sepia."))?;
    let host = hosts::parse(&url).map(|a| a.host).unwrap_or_default();
    let token = key(engine, fields, "token", "Token", crate::audit::SINK_SLOT, &crate::audit::sink_use(&host))?;
    let token = needed(token, "token", "Paste the token or key your SIEM gave Sepia. A token sealed for another address doesn't go to this one.")?;
    let sink = crate::audit::Sink { url, host: host.clone(), auth };
    match crate::audit::post(&sink, &token, &crate::audit::batch_body(&[])) {
        Ok(status) if (200..300).contains(&status) => Ok((json!({ "line": format!("{host} took a test batch"), "host": host }), sink)),
        Ok(status) => Err(no("not_taken", format!("{host} answered, but didn't take Sepia's test batch ({status})."), "Check the token, and whether it's a bearer token or an HMAC key, then check again.")),
        Err(code) => Err(no(code, format!("{host}: {}", crate::audit::problem_words(code)), "Check the address, and that Sepia's server can reach it, then check again.")),
    }
}

fn on_siem(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let (found, sink) = check_siem(engine, fields)?;
    seal_given(engine, actor, &[(crate::audit::SINK_SLOT, typed(fields, "token", "Token")?)], &crate::audit::sink_use(&sink.host))?;
    let config = json!({ "url": sink.url, "host": sink.host, "auth": sink.auth.name(), "line": found["line"], "set_by": actor.id });
    engine
        .client
        .execute("INSERT INTO sepia.settings (key, value) VALUES ('siem', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&config])
        .map_err(|_| no("failed", "The sink couldn't be kept.", "Try again in a minute."))?;
    Ok(json!({ "on": SIEM, "line": found["line"] }))
}

/// The sink's tile and manage view: where it sends, how batches prove they're from Sepia, how far the log has gone,
/// and how the last try went, as a plain code put in words. Never the token, or what the SIEM said.
fn siem_state(engine: &mut Engine<'_>) -> Value {
    let Some(sink) = crate::audit::sink(&mut engine.client) else {
        return json!({ "on": false, "given": { "token": given(engine, crate::audit::SINK_SLOT, "") } });
    };
    let state = engine.client.query_opt("SELECT sent_id, problem FROM sepia.audit_sink WHERE one", &[]).ok().flatten();
    let (sent, problem): (i64, Option<String>) = state.map(|r| (r.get(0), r.get(1))).unwrap_or((0, None));
    let last: i64 = engine.client.query_one("SELECT coalesce(max(id), 0) FROM sepia.audit", &[]).map(|r| r.get(0)).unwrap_or(0);
    let sent_line = if sent == 0 { "Nothing yet".to_string() } else if sent >= last { format!("Every entry, up to #{sent}") } else { format!("Up to #{sent}, of #{last}") };
    let proof = match sink.auth {
        crate::audit::Auth::Bearer => "A bearer token",
        crate::audit::Auth::Hmac => "An HMAC signature",
    };
    let last_try = problem.as_deref().map(crate::audit::problem_words).unwrap_or(if sent == 0 { "Waiting for the outbox" } else { "Taken" });
    json!({
        "on": true,
        "host": sink.host,
        "auth": sink.auth.name(),
        "summary": sink.host,
        "pairs": [["Sends to", sink.host], ["Proves it with", proof], ["Sent", sent_line], ["Last batch", last_try]],
        "problem": problem.is_some(),
        "given": { "token": given(engine, crate::audit::SINK_SLOT, &crate::audit::sink_use(&sink.host)) },
    })
}

// Reading and changing

fn audit(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value, outcome: &str) -> bool {
    engine.log_helper(actor, &format!("setups.{what}"), args, outcome)
}

fn words(engine: &Engine<'_>, c: &Ceiling) -> String {
    let level = engine.compiled.ontology.levels.get(c.level).cloned().unwrap_or_default();
    if c.compartments.is_empty() { format!("Up to {level}") } else { format!("Up to {level} · {}", c.compartments.iter().cloned().collect::<Vec<_>>().join(", ")) }
}

fn given(engine: &mut Engine<'_>, slot: &str, used_by: &str) -> Value {
    json!(keys::given(&mut engine.client, slot, used_by))
}

fn stored(engine: &mut Engine<'_>, key: &str) -> Value {
    engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = $1", &[&key]).ok().flatten().map(|r| r.get(0)).unwrap_or(Value::Null)
}

/// What one chat's tile and manage view show: whether it's on, its pairs, and where each key comes from.
fn deciding(here: bool, chat: &str) -> String {
    if here { format!("In {chat} too, as each person") } else { "In Sepia".to_string() }
}

fn slack_state(engine: &mut Engine<'_>) -> Value {
    let v = stored(engine, "slack");
    let cfg = slack::config(engine);
    let pairs = cfg.as_ref().map(|c| {
        let places: Vec<String> = c.channels.iter().map(|ch| ch.name.clone()).collect();
        json!([["Connected", v["found"]["line"].as_str().unwrap_or("Slack")], ["Slack may show", words(engine, &c.ceiling)], ["Posts in", if places.is_empty() { "Direct messages only".to_string() } else { places.join(", ") }], ["Deciding", deciding(c.approve_from_slack, "Slack")], ["People", v["found"]["people"].as_str().unwrap_or("Each person links in Me")]])
    });
    let summary = cfg.as_ref().map(|c| { let n = c.channels.len(); if n == 0 { "Direct messages".to_string() } else { c.channels.iter().map(|ch| ch.name.clone()).collect::<Vec<_>>().join(", ") } });
    json!({ "id": "slack", "on": cfg.is_some(), "summary": summary, "pairs": pairs, "given": { "bot_token": given(engine, SLACK_BOT, slack::USE), "app_token": given(engine, SLACK_APP, slack::USE) }, "socket": cfg.as_ref().map(|c| c.app_token_env.is_some()) })
}

fn discord_state(engine: &mut Engine<'_>) -> Value {
    let v = stored(engine, "discord");
    let cfg = discord::config(engine);
    let pairs = cfg.as_ref().map(|c| {
        let places: Vec<String> = c.channels.iter().map(|ch| ch.name.clone()).collect();
        json!([["Connected", v["found"]["line"].as_str().unwrap_or("Discord")], ["Server", v["found"]["server"].as_str().unwrap_or_default()], ["Discord may show", words(engine, &c.ceiling)], ["Posts in", if places.is_empty() { "Direct messages only".to_string() } else { places.join(", ") }], ["Deciding", deciding(c.approve_from_discord, "Discord")]])
    });
    let summary = cfg.as_ref().map(|_| v["found"]["server"].as_str().unwrap_or("On").to_string());
    json!({ "id": "discord", "on": cfg.is_some(), "summary": summary, "pairs": pairs, "given": { "bot_token": given(engine, DISCORD_BOT, discord::USE) } })
}

fn teams_state(engine: &mut Engine<'_>) -> Value {
    let v = stored(engine, "teams");
    let cfg = teams::config(engine);
    let pairs = cfg.as_ref().map(|c| json!([["Connected", v["found"]["line"].as_str().unwrap_or("Teams")], ["Sepia's address", c.app_url.clone()], ["Teams may show", words(engine, &c.ceiling)], ["Deciding", deciding(c.approve_from_teams, "Teams")]]));
    let summary = cfg.as_ref().map(|_| v["found"]["line"].as_str().unwrap_or("On").to_string());
    json!({ "id": "teams", "on": cfg.is_some(), "summary": summary, "pairs": pairs, "given": { "app_id": given(engine, TEAMS_APP, teams::USE), "client_secret": given(engine, TEAMS_SECRET, teams::USE) } })
}

fn email_state(engine: &mut Engine<'_>) -> Value {
    let v = stored(engine, "mail");
    let cfg = mail::config(&mut engine.client);
    let system = mail_system(engine);
    let waiting: i64 = engine.client.query_one("SELECT count(*) FROM sepia.mail_replies WHERE state = 'held'", &[]).map(|r| r.get(0)).unwrap_or(0);
    let pairs = cfg.as_ref().map(|c| {
        let level = system.as_ref().map(|(_, l)| l.clone()).unwrap_or_default();
        let carry = if c.compartments.is_empty() { format!("Up to {level}") } else { format!("Up to {level} · {}", c.compartments.iter().cloned().collect::<Vec<_>>().join(", ")) };
        json!([["Mailbox", v["found"]["address"].as_str().unwrap_or("Set where Sepia runs")], ["Server", v["found"]["line"].as_str().unwrap_or_default()], ["Mail may carry", carry], ["Daily digest", format!("{:02}:00 UTC", c.digest_hour)]])
    });
    let login = system.as_ref().map(|(s, _)| crate::logins::given(&mut engine.client, s));
    json!({
        "id": "email", "on": cfg.is_some(), "summary": cfg.as_ref().map(|_| v["found"]["address"].as_str().unwrap_or("On").to_string()), "pairs": pairs,
        "waiting": waiting, "given": { "password": login.flatten() }, "system": system.as_ref().map(|(s, _)| s.clone()), "level": system.map(|(_, l)| l),
    })
}

/// The models Sepia runs itself, for search, reranking and scans: each, whether its files are there, which are in use where no
/// provider's model has the job, and whether somebody chose them.
fn on_this_machine(engine: &mut Engine<'_>) -> Value {
    let models: Vec<Value> = local::all().iter().map(|m| json!({ "name": m.name, "job": m.does.job(), "there": m.there })).collect();
    let Ok(chosen) = local::chosen(&mut engine.client) else { return json!({ "models": models }) };
    let uses = |does: local::Does| json!({ "model": chosen.local(does).map(|m| m.name), "chosen": chosen.by_somebody(does) });
    json!({ "models": models, "embeddings": uses(local::Does::Search), "reranking": uses(local::Does::Rerank), "scans": uses(local::Does::Scans), "reads": chosen.reads() })
}

/// `GET /api/setups`: every setup's tile, for whoever may manage: on or not, what it shows once on, and where each key
/// comes from (its variable, or sealed here), never the key.
pub fn read(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if !may_manage(engine, actor) || actor.kind != "person" || actor.via.is_some() {
        audit(engine, actor, "read", &json!({}), "refused");
        return no("not_a_manager", "Setups are for people who may manage.", "Ask someone who may manage to set it up.");
    }
    if !audit(engine, actor, "read", &json!({}), "ok") {
        return no("failed", "This couldn't be put on the record, so it isn't shown.", "Try again in a minute.");
    }
    let chats: Vec<Value> = SETUPS.iter().filter_map(|s| s.state).map(|state| state(engine)).collect();
    let rows = engine.client.query("SELECT e.name, e.model, e.highest_level, e.compartments, e.key_env, e.url, s.value->>'provider', e.dimensions IS NOT NULL OR e.closest_distance IS NOT NULL, s.value->>'does' FROM sepia.ai_endpoints e LEFT JOIN sepia.settings s ON s.key = 'model:' || e.name ORDER BY e.name", &[]).unwrap_or_default();
    let mut connections: Vec<(String, Value)> = Vec::new();
    let models: Vec<Value> = rows
        .iter()
        .map(|r| {
            let (name, url): (String, String) = (r.get(0), r.get(5));
            let key_env: Option<String> = r.get(4);
            let key = key_env.as_deref().and_then(|slot| keys::given(&mut engine.client, slot, &sepia_gateway::model_use(&name, &url)));
            let compartments: Vec<String> = r.get(3);
            let level: String = r.get(2);
            let sees = if compartments.is_empty() { format!("Up to {level}") } else { format!("Up to {level} · {}", compartments.join(", ")) };
            let jobs: Vec<String> = engine.client.query("SELECT job FROM sepia.ai_jobs WHERE endpoint = $1 ORDER BY job", &[&name]).map(|rows| rows.iter().map(|r| r.get(0)).collect()).unwrap_or_default();
            let given_by: Option<String> = r.get(6);
            let given_by = given_by.as_deref().map(|id| whose(id, &url).to_string());
            let runs = given_by.as_deref().and_then(provider).map(|p| p.region).unwrap_or("Where its address points");
            let model: String = r.get(1);
            let (search, rerank) = match r.get::<_, Option<String>>(8).as_deref() {
                Some("search") => (true, false),
                Some("rerank") => (false, true),
                Some("chat") => (false, false),
                _ => (r.get::<_, bool>(7) || embeds(&model), reranks(&model)),
            };
            // Models called at one address are one provider's, connected once.
            match connections.iter_mut().find(|(at, _)| *at == url) {
                Some((_, c)) => {
                    if let Some(models) = c["models"].as_array_mut() {
                        models.push(json!(name));
                    }
                    if key.is_none() && key_env.is_some() {
                        c["key"] = Value::Null;
                    }
                }
                None => {
                    let id = given_by.as_deref().unwrap_or("other");
                    let host = hosts::parse(&url).map(|a| a.host).unwrap_or_default();
                    connections.push((url.clone(), json!({ "id": name, "provider": id, "name": known_as(id, &url), "host": host, "key": key, "keyless": key_env.is_none(), "models": [name] })));
                }
            }
            json!({ "name": name, "model": model, "search": search, "rerank": rerank, "chat": !search && !rerank && !cant_chat(&model), "provider": given_by, "sees": sees, "level": level, "compartments": compartments, "key": key, "keyless": key_env.is_none(), "jobs": jobs, "runs": runs })
        })
        .collect();
    // The model each job uses unless an agent has its own.
    let defaults: serde_json::Map<String, Value> =
        engine.client.query("SELECT job, endpoint FROM sepia.ai_jobs WHERE job NOT LIKE 'agent:%'", &[]).unwrap_or_default().iter().map(|r| (r.get(0), json!(r.get::<_, String>(1)))).collect();
    let sign_in = oidc::config(&mut engine.client).map(|c| {
        let secret = c.secret_env.as_deref().and_then(|s| keys::given(&mut engine.client, s, &oidc::sign_in_use(&c.issuer)));
        let host = hosts::parse(&c.issuer).map(|a| a.host).unwrap_or_default();
        json!({ "provider": c.provider, "name": c.name, "pairs": [["Connected", format!("{} answers, at {host}", c.name)], ["Who gets in", "People whose accounts are linked under People"]], "secret": secret })
    });
    // The firm's mailbox, where an app keeps one as threads: which system, and where its login comes from, never what.
    let mailbox = thread_mailbox(engine).map(|(system, level)| {
        let login = crate::logins::line(&mut engine.client, &system);
        let found = stored(engine, "mailbox");
        let found = if found["system"] == system.as_str() && login["from"] == "sealed" { found } else { Value::Null };
        let pairs = if found.is_null() { json!([]) } else { json!([["Mailbox", found["address"]], ["Server", found["line"]]]) };
        json!({ "system": system, "level": level, "login": login, "pairs": pairs })
    });
    let ontology = &engine.compiled.ontology;
    json!({
        "mailbox": mailbox,
        "sealing": sealed::Key::is_set(),
        "how_to_seal": sealed::HOW_TO_SET,
        "levels": ontology.levels,
        "compartments": ontology.compartments,
        "chats": chats,
        "models": models,
        "connections": connections.into_iter().map(|(_, c)| c).collect::<Vec<_>>(),
        "defaults": defaults,
        "local": on_this_machine(engine),
        "providers": ids(Kind::Model).map(|id| { let p = provider(id).expect("each provider is known"); json!({ "id": id, "name": p.name, "runs": p.region }) }).collect::<Vec<_>>(),
        "sign_in": sign_in,
        "siem": siem_state(engine),
    })
}

/// `POST /api/setups`. `do` says which: `check` a step (a setup's pasted keys, or Teams' `address`), `turn_on` a setup
/// with its choices, `turn_off` one, `try_model` for a job before it's added, `add_model` (with its `jobs`, if named)
/// or `remove_model`. A provider that's connected already is named by one of its models: `fields.from` checks, tries or
/// adds with its key, `replace_key` gives it a new one, and `disconnect` removes it with its models. Each is checked with its system before anything is
/// kept, and the record says which setup and fields, never what they held.
pub fn change(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let what = body["do"].as_str().unwrap_or_default().to_string();
    let recorded = on_record(body);
    if !may_manage(engine, actor) || actor.kind != "person" || actor.via.is_some() {
        audit(engine, actor, &what, &recorded, "refused");
        return no("not_a_manager", "Setups are for people who may manage.", "Ask someone who may manage to set it up.");
    }
    let id = body["setup"].as_str().unwrap_or_default().to_string();
    let found = setup(&id);
    if found.is_none() && !["remove_model", "replace_key", "disconnect"].contains(&what.as_str()) {
        audit(engine, actor, &what, &recorded, "refused");
        return no("bad_setup", "That isn't a setup Sepia has.", "Pick one of the tiles.");
    }
    let fields = &body["fields"];
    let done: Result<Value, Value> = match (what.as_str(), found) {
        ("check", Some(s)) => (s.check)(engine, &id, body),
        ("turn_on", Some(s)) => can_seal(s.pasted, fields).and_then(|()| (s.turn_on)(engine, actor, &id, body)),
        ("add_model", Some(s)) if s.kind == Kind::Model => (s.turn_on)(engine, actor, &id, body),
        ("try_model", Some(s)) if s.kind == Kind::Model => try_model(engine, &id, body),
        ("turn_off", Some(s)) => turn_off(engine, s),
        ("remove_model", _) => remove_model(engine, actor, body["name"].as_str().unwrap_or_default()),
        ("replace_key", _) => replace_key(engine, actor, body["name"].as_str().unwrap_or_default(), fields),
        ("disconnect", _) => disconnect(engine, actor, body["name"].as_str().unwrap_or_default()),
        _ => Err(no("bad_change", "That isn't a change setups make.", "Use check, turn_on or turn_off.")),
    };
    let outcome = if done.is_ok() { "ok" } else { "refused" };
    if !audit(engine, actor, &what, &recorded, outcome) {
        return no("failed", "This couldn't be put on the record.", "Try again in a minute.");
    }
    done.unwrap_or_else(|refusal| refusal)
}

/// Turns a setup off: its settings go, and so do the keys sealed for it. Each person's links stay, so turning it on
/// again finds them.
fn turn_off(engine: &mut Engine<'_>, setup: &Setup) -> Result<Value, Value> {
    let failed = |why: String| no("failed", why, "Try again in a minute.");
    let Some(clear) = setup.clear else {
        return Err(no("bad_setup", "That setup can't be turned off here.", "Remove a model from its row under Models."));
    };
    clear(engine).map_err(failed)?;
    if !setup.sealed.is_empty() {
        keys::forget(&mut engine.client, setup.sealed).map_err(failed)?;
    }
    Ok(json!({ "off": setup.id, "message": "Its sealed codes are deleted." }))
}

/// Turns Sepia's own mailbox off: its settings, and the login sealed for the model's mail system.
fn clear_email(engine: &mut Engine<'_>) -> Result<(), String> {
    mail::set_config(engine, &Value::Null)?;
    if let Some((system, _)) = mail_system(engine) {
        engine.client.execute("DELETE FROM sepia.source_logins WHERE source = $1 AND connector = 'mail'", &[&system]).map_err(|_| "The mailbox couldn't be forgotten.".to_string())?;
    }
    Ok(())
}

/// Turns the firm's mailbox off: the login sealed for the thread app's mail system, and what was found.
fn clear_mailbox(engine: &mut Engine<'_>) -> Result<(), String> {
    if let Some((system, _)) = thread_mailbox(engine) {
        engine.client.execute("DELETE FROM sepia.source_logins WHERE source = $1 AND connector = 'mail'", &[&system]).map_err(|_| "The mailbox couldn't be forgotten.".to_string())?;
    }
    engine.client.execute("DELETE FROM sepia.settings WHERE key = 'mailbox'", &[]).map_err(|_| "The mailbox couldn't be forgotten.".to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_names_the_fields_given_never_their_values() {
        let text = on_record(&json!({ "do": "turn_on", "setup": "slack", "fields": { "bot_token": "xoxb-hunter2", "app_token": "", "api_url": "http://localhost:1" } })).to_string();
        assert!(text.contains("bot_token") && !text.contains("hunter2") && !text.contains("app_token"), "{text}");
    }

    #[test]
    fn a_model_is_suggested_for_each_job_only_when_the_provider_lists_it() {
        let listed = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let go = suggested("other", "https://opencode.ai/zen/go/v1", &listed(&["minimax-m2.1", "glm-4.7", "kimi-k2.5"]), &[]);
        assert_eq!(go, json!({ "copilot": "kimi-k2.5", "modelling": "glm-4.7" }));
        let dated = suggested("anthropic", "https://api.anthropic.com/v1", &listed(&["claude-sonnet-4-20250514", "claude-sonnet-4-5-20250929"]), &[]);
        assert_eq!(dated["copilot"], "claude-sonnet-4-5-20250929", "a dated name is the model, and the better one comes first");
        let openai = suggested("openai", "https://api.openai.com/v1", &listed(&["gpt-5-mini", "gpt-4.1"]), &listed(&["text-embedding-3-small"]));
        assert_eq!(openai, json!({ "copilot": "gpt-4.1", "modelling": "gpt-4.1", "embeddings": "text-embedding-3-small" }), "gpt-5 isn't gpt-5-mini");
        assert_eq!(suggested("other", "https://models.acme.example/v1", &listed(&["kimi-k2.5"]), &[]), json!({}), "nothing is suggested for an API Sepia doesn't know");
        assert!(is_named("qwen3:8b", "qwen3") && !is_named("qwen3-coder", "qwen3"));
        assert!(cant_chat("whisper-1") && cant_chat("text-embedding-3-small") && !cant_chat("kimi-k2.5"));
    }

    #[test]
    fn an_endpoint_is_named_from_its_model() {
        assert_eq!(endpoint_name("Claude Sonnet 5.5"), "claude-sonnet-5-5");
        assert_eq!(endpoint_name("models/gemini-embedding-001"), "gemini-embedding-001");
        assert_eq!(endpoint_name("gpt-5 (deployment: sepia)"), "gpt-5-deployment-sepia");
        assert_eq!(endpoint_name("4o"), "m-4o");
        assert!(crate::settings::is_name(&endpoint_name("llama4:scout")));
    }

    /// A mailbox's password never goes to a cloud's metadata service, whichever way the server is given, and nothing
    /// is sent to find out.
    #[test]
    fn a_mailboxs_password_never_goes_to_a_clouds_metadata_service() {
        for given in ["169.254.169.254", "169.254.169.254:443", "metadata.google.internal"] {
            let refused = jmap_server(given, "hello@acme.example", "hunter2").err().unwrap_or_else(|| panic!("{given} was tried"));
            assert_eq!(refused["error"], "not_a_mail_server", "{given}: {refused}");
            assert!(!refused.to_string().contains("hunter2"));
        }
        assert!(mail_host_refused("169.254.169.254", 993).is_some());
        assert!(mail_host_refused("mail.acme.example", 993).is_none());
        let metadata = MailServer { provider: "x".into(), host: "169.254.169.254".into(), port: 587, security: "starttls".into(), found: "x".into() };
        let said = smtp_check(&metadata, "hello@acme.example", "hunter2").unwrap_err();
        assert!(said.contains("metadata"), "{said}");
    }

    #[test]
    fn known_mail_providers_and_published_settings_are_found_without_asking() {
        assert_eq!(known_server("gmail.com").unwrap().host, "smtp.gmail.com");
        assert_eq!(imap_host_for("smtp.gmail.com"), "imap.gmail.com");
        assert_eq!(imap_host_for("smtp.office365.com"), "outlook.office365.com");
        assert_eq!(imap_host_for("smtp.acme.example"), "imap.acme.example");
        assert_eq!(imap_host_for("mail.acme.example"), "mail.acme.example");
        assert!(known_server("acme.example").is_none());
        let xml = r#"<clientConfig><emailProvider id="acme.example"><outgoingServer type="smtp"><hostname>smtp.%EMAILDOMAIN%</hostname><port>465</port><socketType>SSL</socketType></outgoingServer></emailProvider></clientConfig>"#;
        let found = autoconfig(xml, "acme.example").unwrap();
        assert_eq!((found.host.as_str(), found.port, found.security.as_str()), ("smtp.acme.example", 465, "tls"));
        assert!(autoconfig(r#"<outgoingServer type="smtp"><hostname>evil example</hostname><port>1</port></outgoingServer>"#, "x").is_none());
        assert_eq!(base64(b"\0user\0pass"), "AHVzZXIAcGFzcw==");
    }

    #[test]
    fn the_teams_app_is_a_zip_with_its_manifest_and_icons() {
        let zipped = teams_app("00000000-0000-0000-0000-000000000001", "https://sepia.acme.example").unwrap();
        assert_eq!(&zipped[..4], b"PK\x03\x04");
        let text = String::from_utf8_lossy(&zipped);
        assert!(text.contains("manifest.json") && text.contains("color.png") && text.contains("sepia.acme.example"));
        assert!(teams_app("not-an-id", "https://sepia.acme.example").is_err());
        assert!(teams_app("00000000-0000-0000-0000-000000000001", "http://localhost:8787").is_err());
        assert_eq!(&png(4, [1, 2, 3])[1..4], b"PNG");
    }
}
