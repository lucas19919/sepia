//! Signing in with the system itself, from Build's Connect: Salesforce, Google and Microsoft.
//!
//! Each is the OAuth web-server flow, with PKCE, when its app is set where Sepia runs: a client id and a client secret
//! in `SEPIA_KEY_SALESFORCE_…`, `SEPIA_KEY_GOOGLE_…` or `SEPIA_KEY_MICROSOFT_…`. `start` sends the browser to the system,
//! and `finish` takes it back, trades the code for a login that renews itself, checks the source answers with it, and
//! seals it as a typed one is (`crate::logins`). Without the app, the sheet takes a pasted token instead.
//!
//! The code, the tokens and the app's secret only go to the system's own hosts, which are fixed here. A sign-in is
//! finished once, within ten minutes, by whoever started it, and at the system it was started with. Nothing said, and
//! nothing on the record, holds a code, a token or a secret. What's asked for is only what the source needs: Google
//! Sheets and Excel are read only, a mailbox is read and sent from, and Drive's file store is read and changed.

use crate::logins::{self, address, encoded, no};
use crate::manager::{self, Worker};
use crate::{Actor, Engine};
use sepia_gateway::hosts;
use sepia_gateway::sealed::{self, Key};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;

/// Where Salesforce signs people in, if not `https://login.salesforce.com`: a sandbox's `https://test.salesforce.com`,
/// or a My Domain.
pub const SALESFORCE_LOGIN: &str = "SEPIA_SALESFORCE_LOGIN_URL";
/// Stand-ins for Google and Microsoft, for the tests: where they sign people in, and what's read with it. Only an
/// address on this machine is taken, and only when local services are allowed.
pub const GOOGLE_LOGIN: &str = "SEPIA_GOOGLE_LOGIN_URL";
pub const MICROSOFT_LOGIN: &str = "SEPIA_MICROSOFT_LOGIN_URL";
/// The firm's Microsoft tenant, for an app registered for that tenant alone.
pub const MICROSOFT_TENANT: &str = "SEPIA_KEY_MICROSOFT_TENANT_ID";

/// Salesforce's own hosts, which a Salesforce login and code may go to.
pub(crate) const SALESFORCE_HOSTS: [&str; 1] = [".salesforce.com"];

/// How long a sign-in with a system can take, from start to finish.
const MINUTES_TO_FINISH: i32 = 10;

/// A system that signs people in itself, and the variables its app is set in.
struct System {
    id: &'static str,
    name: &'static str,
    client_id: &'static str,
    client_secret: &'static str,
    /// The tile a sign-in lands on when nothing says which one it was started from.
    tile: &'static str,
}

static SYSTEMS: [System; 3] = [
    System { id: "salesforce", name: "Salesforce", client_id: "SEPIA_KEY_SALESFORCE_CLIENT_ID", client_secret: "SEPIA_KEY_SALESFORCE_CLIENT_SECRET", tile: "salesforce" },
    System { id: "google", name: "Google", client_id: "SEPIA_KEY_GOOGLE_CLIENT_ID", client_secret: "SEPIA_KEY_GOOGLE_CLIENT_SECRET", tile: "google_drive" },
    System { id: "microsoft", name: "Microsoft", client_id: "SEPIA_KEY_MICROSOFT_CLIENT_ID", client_secret: "SEPIA_KEY_MICROSOFT_CLIENT_SECRET", tile: "onedrive" },
];

fn system(id: &str) -> Option<&'static System> {
    SYSTEMS.iter().find(|s| s.id == id)
}

/// Whether `id` is a system that sends the browser back here.
pub fn is_system(id: &str) -> bool {
    system(id).is_some()
}

/// The system that signs people in to this kind of source, if there is one.
fn signs_in_with(connector: &str, preset: Option<&str>) -> Option<&'static System> {
    system(match (connector, preset) {
        ("salesforce", None) => "salesforce",
        ("lake" | "files", Some("google_drive")) | ("mail", Some("gmail")) => "google",
        ("lake" | "files", Some("onedrive")) | ("mail", Some("m365")) => "microsoft",
        _ => return None,
    })
}

/// What's asked of the system for this kind of source, and no more.
fn scopes(connector: &str, preset: Option<&str>) -> &'static [&'static str] {
    match (connector, preset) {
        ("lake", Some("google_drive")) => &["https://www.googleapis.com/auth/drive"],
        ("files", Some("google_drive")) => &["https://www.googleapis.com/auth/drive.readonly"],
        ("mail", Some("gmail")) => &["https://www.googleapis.com/auth/gmail.readonly", "https://www.googleapis.com/auth/gmail.send"],
        ("lake", Some("onedrive")) => &["offline_access", "https://graph.microsoft.com/Files.ReadWrite.All"],
        ("files", Some("onedrive")) => &["offline_access", "https://graph.microsoft.com/Files.Read.All"],
        ("mail", Some("m365")) => &[
            "offline_access",
            "https://graph.microsoft.com/User.Read",
            "https://graph.microsoft.com/Mail.Read",
            "https://graph.microsoft.com/Mail.Send",
            "https://graph.microsoft.com/Calendars.Read",
        ],
        _ => &["api", "refresh_token"],
    }
}

/// The system's app as it's set where Sepia runs, and where it signs people in and gives tokens.
struct App {
    client_id: String,
    client_secret: String,
    authorize: String,
    token: String,
    tenant: Option<String>,
}

fn setting(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().trim_end_matches('/').to_string()).filter(|v| !v.is_empty())
}

/// A stand-in for a system's sign-in on this machine, for the tests.
fn stand_in(name: &str) -> Option<String> {
    setting(name).filter(|url| hosts::local_allowed() && hosts::is_local_url(url))
}

fn app(system: &System) -> Option<App> {
    let client_id = sepia_gateway::keys::value(system.client_id)?;
    let client_secret = sepia_gateway::keys::value(system.client_secret)?;
    let (authorize, token, tenant) = match system.id {
        "google" => match stand_in(GOOGLE_LOGIN) {
            Some(here) => (format!("{here}/o/oauth2/v2/auth"), format!("{here}/token"), None),
            None => ("https://accounts.google.com/o/oauth2/v2/auth".to_string(), "https://oauth2.googleapis.com/token".to_string(), None),
        },
        "microsoft" => {
            let tenant = sepia_gateway::keys::value(MICROSOFT_TENANT).unwrap_or_else(|| "common".to_string());
            if tenant.len() > 100 || !tenant.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
                return None;
            }
            let at = stand_in(MICROSOFT_LOGIN).unwrap_or_else(|| "https://login.microsoftonline.com".to_string());
            (format!("{at}/{tenant}/oauth2/v2.0/authorize"), format!("{at}/{tenant}/oauth2/v2.0/token"), Some(tenant))
        }
        _ => {
            // The code and the app's secret only go to Salesforce's own hosts.
            let at = setting(SALESFORCE_LOGIN).unwrap_or_else(|| "https://login.salesforce.com".to_string());
            let at = address(&at, SALESFORCE_LOGIN, Some(&SALESFORCE_HOSTS)).ok()?;
            (format!("{at}/services/oauth2/authorize"), format!("{at}/services/oauth2/token"), None)
        }
    };
    Some(App { client_id, client_secret, authorize, token, tenant })
}

/// How a system on Connect's board signs people in itself, if it does: with whom, whether its app is set here, the
/// variables that set it, and the fields still asked for beside the button, such as a folder. An account says its own
/// address, so a mailbox asks for nothing.
pub fn offered(connector: &str, preset: Option<&str>, fields: &[(&str, &str)]) -> Value {
    let Some(system) = signs_in_with(connector, preset) else { return Value::Null };
    let fields: Vec<Value> = if matches!(connector, "lake" | "files") { fields.iter().map(|(f, l)| json!([f, l])).collect() } else { Vec::new() };
    json!({ "with": system.name, "set": app(system).is_some(), "needs": [system.client_id, system.client_secret], "fields": fields })
}

/// A login's `name=value` parts, as its connector reads them.
fn parts(given: &[(&str, &str)]) -> String {
    given.iter().map(|(k, v)| format!("{k}={}", encoded(v))).collect::<Vec<_>>().join("&")
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).max_redirects(0).build().into()
}

/// A word a system said, such as `invalid_grant`, kept only if it's a plain code.
fn plain_code(said: &str) -> String {
    let code: String = said.chars().take(60).filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    if code.is_empty() { "no reason".to_string() } else { code }
}

fn said(refusal: &Value) -> String {
    [refusal["message"].as_str(), refusal["fix"].as_str()].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

/// `POST /api/manager/sources/sign-in`: starts signing in with a source's system. Gives the address to send the browser
/// to. `origin` is Sepia's own address as the browser has it, which the system sends the browser back to, and `login`
/// holds only what the button doesn't settle, such as a folder.
pub fn start(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let connector = body["connector"].as_str().unwrap_or_default().trim();
    let preset = body["preset"].as_str().map(str::trim).filter(|p| !p.is_empty());
    let mut asked = json!({ "name": body["name"], "connector": body["connector"] });
    if let Some(preset) = preset {
        asked["preset"] = json!(preset);
    }
    if let Err(no) = manager::sourcing(engine, actor, "source.sign_in", &asked) {
        return no;
    }
    let Some(system) = signs_in_with(connector, preset) else {
        return no("no_sign_in", "This system can't sign you in itself.", "Give its login in Build's Connect instead.");
    };
    let name = if connector == "mail" {
        body["name"].as_str().unwrap_or("mailbox").trim().to_string()
    } else {
        let lowest = engine.compiled.ontology.levels.first().cloned().unwrap_or_else(|| "public".to_string());
        match crate::sources::given(&asked, &lowest) {
            Ok(source) => source.name,
            Err(no) => return no,
        }
    };
    if !crate::sources::is_a_plain_name(&name) {
        return no("bad_source", "A source's name is lowercase letters, digits and underscores, starting with a letter.", "Choose a name such as mailbox.");
    }
    if let Some(no) = logins::variable_wins(&name) {
        return no;
    }
    if let Err(why) = Key::from_env() {
        return no("no_secrets_key", why.message(), sealed::HOW_TO_SET);
    }
    let Some(app) = app(system) else {
        return no(
            "no_sign_in",
            format!("Signing in with {} isn't set up here.", system.name),
            format!("Set {} and {} where Sepia runs to its app, or paste a token.", system.client_id, system.client_secret),
        );
    };
    // Said here rather than once the person is back, so nobody signs in for a folder that can't be one.
    let mut fields = if body["login"].is_object() { body["login"].clone() } else { json!({}) };
    // What a stand-in gives only opens the stand-in, so it's never sent on to the real one.
    let here = match system.id {
        "google" => stand_in(GOOGLE_LOGIN),
        "microsoft" => stand_in(MICROSOFT_LOGIN),
        _ => None,
    };
    let field = if connector == "mail" { "api_url" } else { "address" };
    if let Some(here) = here
        && fields[field].as_str().is_none_or(|a| a.trim().is_empty())
    {
        fields[field] = json!(match (connector, system.id) {
            ("mail", _) => here,
            (_, "google") => format!("{here}/drive/v3"),
            _ => format!("{here}/v1.0"),
        });
    }
    if matches!(connector, "lake" | "files")
        && let Err(no) = logins::drive_login(connector, preset.unwrap_or_default(), &fields, "access_token=x")
    {
        return no;
    }
    let origin = body["origin"].as_str().unwrap_or_default().trim_end_matches('/');
    let plain_origin = hosts::parse(origin).is_some_and(|a| a.https || hosts::is_local(&a.host)) && !origin.contains(['?', '#', '@']) && origin.matches('/').count() == 2;
    if !plain_origin {
        return no("bad_origin", format!("Sepia's address isn't one {} can send you back to.", system.name), "Open Sepia over https, or on this machine, and start again.");
    }
    let redirect = format!("{origin}/api/manager/sources/{}/callback", system.id);
    let (state, verifier) = match (crate::oidc::random(24), crate::oidc::random(48)) {
        (Ok(state), Ok(verifier)) => (state, verifier),
        _ => return no("failed", "A sign-in couldn't be started.", "Try again."),
    };
    let challenge = crate::oidc::base64url(&Sha256::digest(verifier.as_bytes()));
    let kept_fields: serde_json::Map<String, Value> = ["address", "folder", "drive_id", "api_url"].iter().filter_map(|f| fields[*f].as_str().map(|v| (f.to_string(), json!(v)))).collect();
    let kept = json!({ "preset": preset, "login": kept_fields, "setup": body["setup"] == true });
    let inserted = engine
        .client
        .batch_execute(&format!("DELETE FROM sepia.source_sign_ins WHERE started_at < now() - interval '{MINUTES_TO_FINISH} minutes'"))
        .and_then(|_| {
            engine.client.execute(
                "INSERT INTO sepia.source_sign_ins (state, source, connector, verifier, redirect, started_by, asked) VALUES ($1, $2, $3, $4, $5, $6, $7)",
                &[&state, &name, &connector, &verifier, &redirect, &actor.id, &kept],
            )
        });
    if inserted.is_err() {
        return no("failed", "A sign-in couldn't be started.", "Try again in a minute.");
    }
    let scope = scopes(connector, preset).join(" ");
    let mut query = vec![
        ("response_type", "code"),
        ("client_id", app.client_id.as_str()),
        ("redirect_uri", redirect.as_str()),
        ("scope", scope.as_str()),
        ("state", state.as_str()),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
    ];
    match system.id {
        // Google only gives a login that lasts when it's asked for one, and only once unless it asks the person again.
        "google" => query.extend([("access_type", "offline"), ("prompt", "select_account consent")]),
        "microsoft" => query.extend([("response_mode", "query"), ("prompt", "select_account")]),
        _ => {}
    }
    json!({ "location": format!("{}?{}", app.authorize, parts(&query)), "source": name })
}

/// Where the browser lands once a sign-in is finished: the tile it was started from, with the source's name, or what
/// went wrong in Sepia's words. Never the code or a token. One started in the first setup lands on a page of its own,
/// which tells setup, still open beside it.
pub struct Landing {
    tile: String,
    setup: bool,
    source: Option<String>,
    pub came: Result<String, String>,
}

impl Landing {
    pub fn location(&self) -> String {
        let at = if self.setup { "/signed-in".to_string() } else { format!("/build/connect/{}", self.tile) };
        match &self.came {
            Ok(name) => format!("{at}?signed_in={}", encoded(name)),
            Err(why) => format!("{at}?sign_in_problem={}{}", encoded(why), self.source.as_deref().map(|s| format!("&source={}", encoded(s))).unwrap_or_default()),
        }
    }
}

/// A sign-in that was started, as it's kept until it's finished.
struct Started {
    name: String,
    connector: String,
    preset: Option<String>,
    login: Value,
    verifier: String,
    redirect: String,
}

/// `GET /api/manager/sources/<system>/callback`: finishes signing in with a system, in the browser of whoever started
/// it. Seals what the system gave once the source answers with it.
pub fn finish(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, id: &str, query: &str) -> Landing {
    let Some(system) = system(id) else { return Landing { tile: "other".to_string(), setup: false, source: None, came: Err("That isn't a system Sepia signs in with.".to_string()) } };
    let mut landing = Landing { tile: system.tile.to_string(), setup: false, source: None, came: Err(String::new()) };
    let mut record = json!({ "name": Value::Null, "connector": Value::Null, "with": system.id });
    let came = finished(engine, actor, worker, system, query, &mut landing, &mut record);
    if came.is_err() {
        engine.log_helper(actor, "manager.source.signed_in", &record, "refused");
    }
    landing.came = came;
    landing
}

fn finished(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, system: &System, query: &str, landing: &mut Landing, record: &mut Value) -> Result<String, String> {
    let params: Vec<(String, String)> = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (crate::oidc::decoded(k), crate::oidc::decoded(v))).collect();
    let param = |k: &str| params.iter().find(|(name, _)| name == k).map(|(_, v)| v.clone());
    let state = param("state").ok_or_else(|| format!("{} gave no state. Start again.", system.name))?;
    // Each sign-in is finished once, soon after it started, and only by whoever started it.
    let row = engine.client.query_opt(
        &format!("DELETE FROM sepia.source_sign_ins WHERE state = $1 AND started_at > now() - interval '{MINUTES_TO_FINISH} minutes' RETURNING source, connector, verifier, redirect, started_by, asked"),
        &[&state],
    );
    let Ok(Some(row)) = row else { return Err("This sign-in ran out, or was already used. Start again.".to_string()) };
    let asked: Value = row.get::<_, Option<Value>>(5).unwrap_or(Value::Null);
    let started = Started {
        name: row.get(0),
        connector: row.get(1),
        preset: asked["preset"].as_str().map(str::to_string),
        login: if asked["login"].is_object() { asked["login"].clone() } else { json!({}) },
        verifier: row.get(2),
        redirect: row.get(3),
    };
    record["name"] = json!(started.name);
    record["connector"] = json!(started.connector);
    if row.get::<_, String>(4) != actor.id {
        return Err("This sign-in was started by someone else. Start again.".to_string());
    }
    landing.setup = asked["setup"] == true;
    landing.source = Some(started.name.clone());
    let preset = started.preset.as_deref();
    if let Some(tile) = crate::connectors::system_id(&started.connector, preset) {
        landing.tile = tile.to_string();
    }
    // A code is only ever traded with the system it was started with, whoever's address it came back to.
    if signs_in_with(&started.connector, preset).map(|s| s.id) != Some(system.id) {
        return Err(format!("This sign-in wasn't started with {}. Start again.", system.name));
    }
    if let Some(error) = param("error") {
        return Err(format!("{} said no: {}.", system.name, plain_code(&error)));
    }
    let code = param("code").ok_or_else(|| format!("{} gave no code. Start again.", system.name))?;
    manager::sourcing(engine, actor, "source.signed_in", record).map_err(|no| said(&no))?;
    if let Some(no) = logins::variable_wins(&started.name) {
        return Err(said(&no));
    }
    let app = app(system).ok_or_else(|| format!("Signing in with {} isn't set up here any more.", system.name))?;
    let answer = trade(system, &app, &code, &started)?;
    keep(engine, actor, worker, system, &app, &started, &answer)?;
    Ok(started.name)
}

/// Trades the code for what the system gives, with the verifier only Sepia holds.
fn trade(system: &System, app: &App, code: &str, started: &Started) -> Result<Value, String> {
    let form = parts(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("client_id", &app.client_id),
        ("client_secret", &app.client_secret),
        ("redirect_uri", &started.redirect),
        ("code_verifier", &started.verifier),
    ]);
    let mut response = agent()
        .post(&app.token)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(&form)
        .map_err(|_| format!("{} can't be reached from Sepia's server. Try again.", system.name))?;
    let status = response.status().as_u16();
    let answer: Value = serde_json::from_str(&response.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        return Err(format!("{} wouldn't give a token: {}.", system.name, plain_code(answer["error"].as_str().unwrap_or_default())));
    }
    Ok(answer)
}

/// Whether the person let Sepia have everything it asked for. Google lets them untick some of it.
fn gave_everything(answer: &Value, asked: &[&str]) -> bool {
    answer["scope"].as_str().is_none_or(|given| {
        let given: Vec<&str> = given.split_whitespace().collect();
        asked.iter().all(|s| given.contains(s))
    })
}

/// Checks the source answers with what the system gave, then seals the login that renews itself. The check goes with the
/// token that lasts an hour, so the lasting one isn't used up before it's kept.
fn keep(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, system: &System, app: &App, started: &Started, answer: &Value) -> Result<(), String> {
    let name = system.name;
    let (connector, preset) = (started.connector.as_str(), started.preset.as_deref());
    let Some(access) = answer["access_token"].as_str().filter(|t| !t.is_empty()) else {
        return Err(format!("{name} gave no token, so nothing was kept. Start again."));
    };
    let refresh = answer["refresh_token"].as_str().filter(|t| !t.is_empty());
    let scope = scopes(connector, preset).join(" ");
    if system.id == "google" && !gave_everything(answer, scopes(connector, preset)) {
        return Err("Google didn't give Sepia everything it needs. Sign in again, and tick each box Google shows.".to_string());
    }
    let now = parts(&[("access_token", access)]);
    let lasting = match (refresh, &app.tenant) {
        (Some(refresh), None) => parts(&[("refresh_token", refresh), ("client_id", &app.client_id), ("client_secret", &app.client_secret)]),
        (Some(refresh), Some(tenant)) => parts(&[("refresh_token", refresh), ("client_id", &app.client_id), ("client_secret", &app.client_secret), ("tenant", tenant), ("scope", &scope)]),
        // Salesforce gives none when its connected app doesn't allow one. The token then lasts as long as its session.
        (None, _) if system.id == "salesforce" => now.clone(),
        (None, _) => return Err(format!("{name} gave a token that only lasts an hour, so nothing was kept. Start again.")),
    };
    if connector == "mail" {
        let preset = preset.unwrap_or_default();
        let (address, at) = crate::setups::api_mailbox(preset, &started.login, access).map_err(|no| said(&no))?;
        let found = json!({ "line": format!("{} ({address})", if preset == "gmail" { "Gmail" } else { "Microsoft 365" }), "address": address, "kind": preset });
        let login = format!("{at}?{lasting}&{}", parts(&[("from", &address)]));
        return logins::keep_mailbox(engine, actor, &started.name, preset, &found, &login).map_err(|no| said(&no));
    }
    let as_login = |access: &str| -> Result<String, String> {
        if connector == "salesforce" {
            // The token is only ever sent to the org's own Salesforce address.
            let instance = address(answer["instance_url"].as_str().unwrap_or_default(), "The org's address", Some(&SALESFORCE_HOSTS))
                .map_err(|_| "Salesforce named an org address that isn't its own, so nothing was kept.".to_string())?;
            return Ok(format!("{instance}?{access}"));
        }
        logins::drive_login(connector, preset.unwrap_or_default(), &started.login, access).map_err(|no| said(&no))
    };
    let (once, login) = (as_login(&now)?, as_login(&lasting)?);
    let lowest = engine.compiled.ontology.levels.first().cloned().unwrap_or_else(|| "public".to_string());
    let mut asked = json!({ "name": started.name, "connector": connector });
    if let Some(preset) = preset {
        asked["preset"] = json!(preset);
    }
    let source = crate::sources::given(&asked, &lowest).map_err(|no| said(&no))?;
    let checked = manager::check_given(engine, actor, worker, &source, Some(&once));
    if checked["ok"] != true {
        return Err(said(&checked));
    }
    logins::seal_login(engine, actor, &started.name, connector, preset.unwrap_or(connector), &login).map_err(|no| said(&no))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_source_asks_its_own_system_for_only_what_it_needs() {
        let with = |c, p| signs_in_with(c, p).map(|s| s.id);
        assert_eq!(with("salesforce", None), Some("salesforce"));
        assert_eq!(with("files", Some("google_drive")), Some("google"));
        assert_eq!(with("mail", Some("m365")), Some("microsoft"));
        for (connector, preset) in [("postgres", None), ("lake", None), ("lake", Some("webdav")), ("mail", None), ("files", None), ("salesforce", Some("google_drive"))] {
            assert_eq!(with(connector, preset), None, "{connector} {preset:?}");
        }
        // Sheets and workbooks are only read, so nothing that could change a file is asked for.
        assert_eq!(scopes("files", Some("google_drive")), ["https://www.googleapis.com/auth/drive.readonly"]);
        assert!(!scopes("files", Some("onedrive")).iter().any(|s| s.contains("Write")));
        // Microsoft gives a login that lasts only when it's asked for one.
        for (connector, preset) in [("lake", "onedrive"), ("files", "onedrive"), ("mail", "m365")] {
            assert!(scopes(connector, Some(preset)).contains(&"offline_access"));
        }
    }

    #[test]
    fn an_unticked_box_is_noticed() {
        let asked = scopes("mail", Some("gmail"));
        assert!(gave_everything(&json!({ "scope": asked.join(" ") }), asked));
        assert!(gave_everything(&json!({}), asked), "a system that doesn't say gave what was asked");
        assert!(!gave_everything(&json!({ "scope": asked[0] }), asked));
    }

    #[test]
    fn where_it_lands_is_always_a_page_of_sepias() {
        let landing = |setup, came| Landing { tile: "sheets".to_string(), setup, source: Some("sheets".to_string()), came }.location();
        assert_eq!(landing(false, Ok("sheets".to_string())), "/build/connect/sheets?signed_in=sheets");
        assert_eq!(landing(true, Ok("sheets".to_string())), "/signed-in?signed_in=sheets");
        assert_eq!(landing(false, Err("Google said no: a&b.".to_string())), "/build/connect/sheets?sign_in_problem=Google%20said%20no%3A%20a%26b.&source=sheets");
    }
}
