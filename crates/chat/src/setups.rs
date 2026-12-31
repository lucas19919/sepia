//! Setting up Slack, Discord and Teams in Settings, beside the setups the engine has.

mod teams_app;

pub use teams_app::teams_app;

use sepia_engine::actors::Actor;
use crate::channels;
use sepia_engine::engine::Engine;
use crate::{discord, slack, teams};
use sepia_gateway::hosts;
use sepia_engine::setups::{self, MOST_LISTED, Setup, agent, api_base, call, ceiling_of, encoded, given, key, needed, no, origin, plain_code, seal_given, stored, tenant_of, typed, words};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The slots each chat's keys are sealed in, named like the variables that win over them.
const SLACK_BOT: &str = "SEPIA_KEY_SLACK_BOT_TOKEN";
const SLACK_APP: &str = "SEPIA_KEY_SLACK_APP_TOKEN";
const SLACK_SIGNING: &str = "SEPIA_KEY_SLACK_SIGNING_SECRET";
const DISCORD_BOT: &str = "SEPIA_KEY_DISCORD_BOT_TOKEN";
const DISCORD_PUBLIC: &str = "SEPIA_KEY_DISCORD_PUBLIC_KEY";
const TEAMS_APP: &str = "SEPIA_KEY_TEAMS_APP_ID";
const TEAMS_TENANT: &str = "SEPIA_KEY_TEAMS_TENANT_ID";
const TEAMS_SECRET: &str = "SEPIA_KEY_TEAMS_CLIENT_SECRET";

/// The chats, in the order their tiles are.
const CHATS: [Setup; 3] = [
    Setup::chat("slack", &[("bot_token", SLACK_BOT), ("app_token", SLACK_APP)], &[SLACK_BOT, SLACK_APP, SLACK_SIGNING], |e, _, body| check_slack(e, &body["fields"]), |e, a, _, body| on_slack(e, a, body), |e| slack::set_config(e, &Value::Null).map(drop), slack_state),
    Setup::chat("teams", &[("app_id", TEAMS_APP), ("client_secret", TEAMS_SECRET)], &[TEAMS_APP, TEAMS_TENANT, TEAMS_SECRET], check_teams_step, |e, a, _, body| on_teams(e, a, body), |e| teams::set_config(e, &Value::Null).map(drop), teams_state),
    Setup::chat("discord", &[("bot_token", DISCORD_BOT)], &[DISCORD_BOT, DISCORD_PUBLIC], |e, _, body| check_discord(e, &body["fields"]), |e, a, _, body| on_discord(e, a, body), |e| discord::set_config(e, &Value::Null).map(drop), discord_state),
];

/// Every setup's tile. See `sepia_engine::setups::read`.
pub fn read(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    setups::read(engine, actor, &CHATS)
}

/// A step of a setup. See `sepia_engine::setups::change`.
pub fn change(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    setups::change(engine, actor, body, &CHATS)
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
        .query("SELECT id, lower(mail_address) FROM sepia.actors WHERE kind = 'person' AND disabled_at IS NULL AND mail_address IS NOT NULL", &[])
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
        let linked = engine.client.query_opt("SELECT 1 FROM sepia.channel_links WHERE provider = 'slack' AND person = $1 AND confirmed", &[&person]).ok().flatten().is_some();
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
        "people": { "line": "Each person links in Notifications" },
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
    Ok(json!({ "line": format!("{named}'s tenant, the bot signs in"), "tenant": tenant, "app_id": app_id, "people": { "line": "Each person links in Notifications" } }))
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

/// What one chat's tile and manage view show: whether it's on, its pairs, and where each key comes from.
fn deciding(here: bool, chat: &str) -> String {
    if here { format!("In {chat} too, as each person") } else { "In Sepia".to_string() }
}

fn slack_state(engine: &mut Engine<'_>) -> Value {
    let v = stored(engine, "slack");
    let cfg = slack::config(engine);
    let pairs = cfg.as_ref().map(|c| {
        let places: Vec<String> = c.channels.iter().map(|ch| ch.name.clone()).collect();
        json!([["Connected", v["found"]["line"].as_str().unwrap_or("Slack")], ["Slack may show", words(engine, &c.ceiling)], ["Posts in", if places.is_empty() { "Direct messages only".to_string() } else { places.join(", ") }], ["Deciding", deciding(c.approve_from_slack, "Slack")], ["People", v["found"]["people"].as_str().unwrap_or("Each person links in Notifications")]])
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
