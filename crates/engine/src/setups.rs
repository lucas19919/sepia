//! Setups in Settings: Slack, Teams, Discord, Email, the model providers, the sign-in providers and the audit log's
//! sink. Each is one sheet that asks only for what Sepia can't find itself, checks it with the system, and says in
//! plain words what's wrong.
//!
//! - **Sealed.** A key is pasted once and sealed with `SEPIA_SECRETS_KEY`, for the one use it was given for. A variable
//!   that's set wins. Nothing returns, logs or records a key, and what a system says back is kept only as a plain code.
//!   A key goes only to its own system's hosts, or to a local fake where `SEPIA_ALLOW_LOCAL_SERVICES=1` is set. Turning
//!   a setup off deletes its keys.
//! - **Found, not asked:** workspaces, people, tenants, mail servers, models, issuers, and Sepia's own address.
//! - Every read and change is for whoever may manage, and on the audit log.

mod chat;
mod email;
mod models;
mod sign_in;
mod teams_app;

use chat::*;
pub use email::*;
pub(crate) use models::*;
use sign_in::*;
pub use teams_app::*;

use crate::actors::Actor;
use crate::channels::{self, Ceiling};
use crate::engine::Engine;
use crate::manager::may_manage;
use crate::{discord, oidc, slack, teams};
use sepia_gateway::{hosts, keys, sealed};
use serde_json::{Value, json};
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
/// adds with its key, `replace_key` gives it a new one, and `disconnect` removes it with its models. Each is checked
/// with its system before anything is kept, and the record says which setup and fields, never what they held.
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
            let refused = jmap_server(given, "hello@acme.example", "hunter2", |_, _| Ok(())).err().unwrap_or_else(|| panic!("{given} was tried"));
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
