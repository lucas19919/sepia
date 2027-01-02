//! What a signed-in person or program asks for. Most routes take JSON and answer it, and those are one table
//! (`answer`). The few that answer with a file or a stream, or work differently, are beside it.

use super::request::*;
use super::sign_in::{Who, audit, cookie_header};
use super::{App, files, manage, outside};
use sepia_engine::places::Places;
use sepia_engine::{Actor, Engine, reason};
use serde_json::{Value, json};

pub(super) fn route(engine: &mut Engine<'_>, app: &App, mut request: Request, method: &Method, url: &str, who: Who, places: &Places) {
    let actor = &who.actor;
    // A token is a program working for its person, which the audit log says.
    let through = who.token.as_ref().map(|_| "api");
    // The files on a record: listing them, putting one on, and one's bytes for its preview or download.
    if let Some(rest) = url.strip_prefix("/api/records/") {
        return engine.with_through(through, |engine| files::attachments_route(engine, actor, request, method, rest));
    }
    if let Some(rest) = url.strip_prefix("/api/manager/") {
        return manage::route(engine, app, request, method, rest, actor, through);
    }
    let parts: Vec<&str> = url.trim_start_matches('/').split('/').collect();
    match (method, parts.as_slice()) {
        (Method::Get, ["api", "events"]) => events(engine, request, who),
        (Method::Get, ["api", "files", "download"]) => files::download_file(engine, actor, request),
        (Method::Get, ["api", "sdk"]) => sdk(engine, actor, request, through),
        (Method::Get, ["api", "audit", "export"]) => audit_log(engine, actor, request),
        (Method::Get, ["api", "setups", "teams-app"]) => teams_app(engine, actor, request),
        (_, ["api", "seal", rest @ ..]) => seal(engine, actor, request, method, rest, through),
        (Method::Post, ["api", "sign-out"]) => {
            if let Some(login) = &who.login {
                let _ = engine.sign_out(login);
                audit(engine, Some(actor), &actor.id, "sign_out", &json!({}), "ok");
            }
            reply_with(request, 200, &json!({ "signed_out": true }), vec![cookie_header(app, "", 0)]);
        }
        (Method::Post, ["tools", name]) => tool(engine, request, &who, name, places),
        (Method::Get | Method::Post, ["api", path @ ..]) => {
            let body = match if *method == Method::Post { body_of(&mut request) } else { Ok(json!({})) } {
                Ok(body) => body,
                Err(why) => return reply(request, 400, &why),
            };
            let get = *method == Method::Get;
            let base = outside::base(app, &request);
            let (status, answered) = engine.with_through(through, |engine| {
                in_person(engine, actor, who.token.is_some(), get, path, &body, &base).unwrap_or_else(|| {
                    let answered = answer(engine, actor, places, get, path, request.url(), &body);
                    (status_of(path, &answered), answered)
                })
            });
            reply(request, status, &answered);
        }
        _ => reply(request, 404, &no_route()),
    }
}

/// The status a refusal goes out with. Where a program can only change what it sent, that's a 200 whose answer says so.
fn status_of(path: &[&str], answered: &Value) -> u16 {
    // Setup and access are only ever Sepia's own screens, so what's wrong with what they sent is a 400.
    let given = matches!(path, ["setup" | "access"]);
    match answered["error"].as_str() {
        None => 200,
        Some("no_setup") => 404,
        Some("not_found") if !given => 404,
        Some("not_a_manager" | "people_only" | "clearance_exceeded" | "runner_ceiling_exceeded") => 403,
        Some("busy") => 429,
        Some("store_unavailable" | "audit_failed" | "model_mismatch") => 503,
        Some("failed") if given => 503,
        Some(_) => if given { 400 } else { 200 },
    }
}

/// The routes that take JSON and answer it.
fn answer(engine: &mut Engine<'_>, actor: &Actor, places: &Places, get: bool, path: &[&str], url: &str, body: &Value) -> Value {
    use sepia_chat::{discord, setups, slack, teams};
    use sepia_engine::{agents, dashboards, directory, evals, mail, settings, setup};
    use sepia_ops::studio;
    match (get, path) {
        (true, ["me"]) => me(engine, actor),

        (true, ["agents"]) => agents::list(engine, actor),
        (false, ["agents"]) => agents::create(engine, actor, body),
        (true, ["agents", id]) => agents::read(engine, actor, id),
        (true, ["agents", id, "sessions", session]) => numbered(session, "session", |session| agents::steps(engine, actor, id, session)),
        // Trying an agent, one not made yet or a saved one, on a few signals. Nothing it would do happens.
        (false, ["agents", "preview"]) => in_a_place(places, || agents::preview(engine, actor, None, body)),
        // What one should do, said in words, read into when it starts and its name. Nothing is made.
        (false, ["agents", "new", "words"]) => in_a_place(places, || agents::from_words(engine, actor, body)),
        (false, ["agents", id, "preview"]) => in_a_place(places, || agents::preview(engine, actor, Some(id), body)),
        (false, ["agents", id]) => agents::update(engine, actor, id, body),

        (true, ["copilot"]) => reason::sessions(engine, actor),
        (false, ["copilot"]) => {
            let about = body.get("about").filter(|a| !a.is_null());
            let question = body["question"].as_str().unwrap_or_default();
            in_a_place(places, || reason::ask_about(engine, actor, question, body["session"].as_i64(), about, body["model"].as_str()))
        }
        (true, ["copilot", "models"]) => {
            let listed = reason::models(engine, actor);
            on_record(engine, actor, "copilot_models", json!({}), listed)
        }
        (true, ["copilot", id]) => numbered(id, "session", |id| reason::session(engine, actor, id)),
        (true, ["ai", "endpoints"]) => {
            let listed = endpoints(engine);
            on_record(engine, actor, "ai_endpoints", json!({}), listed)
        }

        // Search was opened, so its models are loaded while the person types. It reads nothing, so there's nothing to log.
        (false, ["search", "ready"]) => json!({ "ready": engine.search_ready() }),

        (true, ["evals"]) => {
            let endpoint = query_param(url, "endpoint");
            let listed = evals::list(engine, actor, endpoint.as_deref(), 50);
            on_record(engine, actor, "evals", json!({ "endpoint": endpoint }), listed)
        }
        (false, ["evals"]) => in_a_place(places, || evals::run_suite(engine, actor, body)),
        (true, ["studio"]) => studio::overview(engine, actor),
        (false, ["studio", "runners"]) => studio::manage_runner(engine, actor, body),
        (false, ["studio", "datasets"]) => studio::freeze_dataset(engine, actor, body),
        (false, ["studio", "jobs"]) => studio::start_job(engine, actor, body),
        (false, ["studio", "jobs", id, "sync"]) => numbered(id, "training job", |id| studio::sync_job(engine, actor, id)),
        (false, ["studio", "models", id, "promote"]) => numbered(id, "registered model", |id| studio::promote_model(engine, actor, id, body)),
        (false, ["studio", "models", id, "rollback"]) => numbered(id, "registered model", |id| studio::rollback_model(engine, actor, id, body)),

        (true, ["settings"]) => settings::read(engine, actor),
        (false, ["settings"]) => settings::change(engine, actor, body),
        (true, ["setup"]) => setup::read(engine, actor),
        (false, ["setup"]) => setup::change(engine, actor, body),
        (true, ["access"]) => directory::read(engine, actor),
        (false, ["access"]) => directory::change(engine, actor, body),
        (true, ["setups"]) => setups::read(engine, actor),
        (false, ["setups"]) => setups::change(engine, actor, body),
        (true, ["mail"]) => mail::read(engine, actor),
        (false, ["mail"]) => mail::change(engine, actor, body),
        (true, ["slack"]) => slack::read(engine, actor),
        (false, ["slack"]) => slack::change(engine, actor, body),
        (true, ["discord"]) => discord::read(engine, actor),
        (false, ["discord"]) => discord::change(engine, actor, body),
        (true, ["teams"]) => teams::read(engine, actor),
        (false, ["teams"]) => teams::change(engine, actor, body),

        // A board about a type is opened on a record, given after `about` as `Type/id` with its parts encoded. Its
        // layout comes first, and then each widget on its own, so one slow read doesn't hold up the rest.
        (true, ["dashboards"]) => dashboards::list(engine, actor),
        (false, ["dashboards"]) => dashboards::create(engine, actor, body),
        (false, ["dashboards", "pin"]) => dashboards::pin(engine, actor, body),
        (true, ["dashboards", which, about @ ..]) if is_about(about) => dashboards::read(engine, actor, which, record(about).as_deref()),
        (false, ["dashboards", which, "rename"]) => dashboards::rename(engine, actor, which, body),
        (false, ["dashboards", which, "delete"]) => dashboards::remove(engine, actor, which),
        (false, ["dashboards", which, "starter"]) => dashboards::starter(engine, actor, which),
        (true, ["boards", which, about @ ..]) if is_about(about) => dashboards::layout(engine, actor, which, record(about).as_deref()),
        (true, ["charts", id, about @ ..]) if is_about(about) => numbered(id, "widget", |id| dashboards::widget(engine, actor, id, record(about).as_deref())),
        (false, ["charts", id]) => numbered(id, "chart", |id| dashboards::arrange(engine, actor, id, body)),
        _ => no_route(),
    }
}

/// What only a person does, signed in to Sepia, and never a program with a token: the tokens and app passwords a person
/// makes for their own AI and phone, Build's connections for BI tools, and everything here that changes something. A
/// program changes things with the tools, which hold back what's a person's own, so a token can't be turned into a
/// sign-in by giving its person a new password.
fn in_person(engine: &mut Engine<'_>, actor: &Actor, token: bool, get: bool, path: &[&str], body: &Value, base: &str) -> Option<(u16, Value)> {
    use crate::external;
    use sepia_engine::{ai_sign_in, ai_tokens};
    use sepia_ops::managed::mail;
    let (message, fix) = match path {
        ["me", "ai-tokens", ..] => ("Tokens for an AI are made and revoked in Sepia, signed in, never with a token.", "Open Settings, Profile, in Sepia."),
        ["me", "ai-sign-in"] => ("An AI is connected in Sepia, signed in, never with a token.", "Open the address your AI gave you in a browser."),
        ["me", "mail", ..] => ("App passwords are made and taken away in Sepia, signed in, never with a token.", "Open Settings, Profile, in Sepia."),
        ["external", ..] => ("BI connections are made and revoked in Sepia, signed in, never with a token.", "Open Build, External tools, in Sepia."),
        ["copilot"] => return None,
        _ if token && !get => ("This is changed in Sepia, signed in, never with a token.", "Do it in Sepia, or use a tool: `/tools/NAME`."),
        _ => return None,
    };
    if token {
        return Some((403, signed_in_only(engine, actor, &path.join("/"), message, fix)));
    }
    let number = |id: &str| id.parse::<i64>().unwrap_or_default();
    Some(match (get, path) {
        (true, ["me", "ai-tokens"]) => (200, ai_tokens::list(engine, actor)),
        (false, ["me", "ai-tokens"]) => ai_tokens::make(engine, actor, body),
        (false, ["me", "ai-tokens", id, "revoke"]) => ai_tokens::revoke(engine, actor, number(id)),
        // An AI that wants to connect: what it is, and the person's yes or no to it.
        (false, ["me", "ai-sign-in"]) => ai_sign_in::answer(engine, actor, base, body),
        (true, ["me", "mail"]) => (200, mail::me(engine, actor)),
        (false, ["me", "mail", "app-passwords"]) => mail::make_app_password(engine, actor, body),
        (false, ["me", "mail", "app-passwords", id, "revoke"]) => mail::revoke_app_password(engine, actor, id),
        (true, ["external"]) => external::read(engine, actor),
        (false, ["external", "accounts"]) => external::make(engine, actor, body),
        (false, ["external", "accounts", id]) => external::change(engine, actor, id, body),
        (false, ["external", "accounts", id, "revoke"]) => external::revoke(engine, actor, id),
        (false, ["external", "tokens", id, "revoke"]) => external::revoke_token(engine, actor, number(id)),
        _ => (404, no_route()),
    })
}

/// The refusal for a token that asks for what's a person's own, on the record.
pub(super) fn signed_in_only(engine: &mut Engine<'_>, actor: &Actor, what: &str, message: &str, fix: &str) -> Value {
    engine.log_helper(actor, "api", &json!({ "path": what.chars().take(200).collect::<String>() }), "signed_in_person_only");
    json!({ "error": "signed_in_person_only", "message": message, "fix": fix })
}

/// What `ask` answers, if there's a place left for what waits on a model.
fn in_a_place(places: &Places, ask: impl FnOnce() -> Value) -> Value {
    match places.take() {
        Some(_place) => ask(),
        None => json!({ "error": "busy", "message": "Sepia is busy running models for others.", "fix": "Try again in a minute." }),
    }
}

/// What's asked for by its number, or that there's no such thing.
fn numbered(id: &str, what: &str, found: impl FnOnce(i64) -> Value) -> Value {
    match id.parse() {
        Ok(id) => found(id),
        Err(_) => json!({ "error": "not_found", "message": format!("There's no such {what}.") }),
    }
}

/// Whether the end of a board's path is empty, or names the record it's opened on.
fn is_about(rest: &[&str]) -> bool {
    matches!(rest, [] | ["about", _, ..])
}

/// The record a board's path names, as `Type/id`.
fn record(about: &[&str]) -> Option<String> {
    about.get(1..).map(|object| percent_decoded(&object.join("/")))
}

/// An answer that's only given once it's on the record.
fn on_record(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: Value, answered: Value) -> Value {
    if engine.log_helper(actor, what, &args, "ok") {
        return answered;
    }
    json!({ "error": "audit_failed", "message": "This couldn't be put on the record, so it isn't shown.", "fix": "Try again in a minute. If it keeps failing, tell whoever runs Sepia." })
}

/// Who someone is, and what every screen is drawn from: the model as they may see it, and the spaces they have.
fn me(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    let levels = engine.compiled.ontology.levels.clone();
    let Ok(spaces) = sepia_engine::settings::spaces(engine, actor) else { return store_unavailable() };
    // No screen can be drawn without the model, so a refusal, as while a change is published, is the whole answer.
    let mut catalog = engine.call(actor, "catalog", &json!({}));
    if catalog.get("error").is_some() {
        // Before the first sync there's nothing to read, so no type is named, and Build still opens to start it.
        if catalog["error"] != "model_mismatch" || !engine.never_loaded() {
            return catalog;
        }
        catalog = json!({ "types": [] });
    }
    json!({
        "id": actor.id,
        // Their name as people read it, if they gave one.
        "name": sepia_engine::people::name_of(&mut engine.client, &actor.id),
        "kind": actor.kind,
        "level": levels.get(actor.clearance.level),
        "compartments": actor.clearance.compartments,
        "levels": levels,
        "may_manage": sepia_engine::manager::may_manage(engine, actor),
        // The spaces the rail shows, from the person's role. Navigation only: the guard decides every read.
        "role": spaces["role"],
        "spaces": spaces["spaces"],
        "model_version": engine.compiled.version,
        // The language the person chose for Sepia's own screens, so it follows them to any device.
        "language": sepia_engine::tools::pings::language(&mut engine.client, &actor.id),
        "catalog": catalog,
        // The guided first-run setup, for its first admin until it's complete: null for anyone else.
        "setup": sepia_engine::setup::state(engine, actor),
        // The workspace's name, as people see it, if setup gave one.
        "workspace": sepia_engine::setup::workspace_name(&mut engine.client),
    })
}

/// The models someone may choose between. Only what choosing one needs, not which variable holds its key, nor which
/// agents use it. One for search or reranking can't answer, so it's no choice.
fn endpoints(engine: &mut Engine<'_>) -> Value {
    let all = sepia_gateway::list(&mut engine.client).unwrap_or_default();
    let jobs = |e: &Value| -> Vec<Value> { e["jobs"].as_array().into_iter().flatten().filter(|j| !j.as_str().unwrap_or_default().starts_with("agent:")).cloned().collect() };
    let chat = all["endpoints"].as_array().into_iter().flatten().filter(|e| e["does"] == "chat");
    let chosen: Vec<Value> = chat.map(|e| json!({ "name": e["name"], "model": e["model"], "runs": e["runs"], "highest_level": e["highest_level"], "jobs": jobs(e) })).collect();
    json!({ "endpoints": chosen })
}

/// `/tools/NAME`: a tool, with its arguments as the body.
fn tool(engine: &mut Engine<'_>, mut request: Request, who: &Who, name: &str, places: &Places) {
    // An import and a dropped PDF carry their file, so they may be as long as a file put on a record.
    let body = if name == "import" || name == "drop_file" { body_upto(&mut request, LONGEST_UPLOAD) } else { body_of(&mut request) };
    let args = match body {
        Ok(args) => args,
        Err(why) => return reply(request, 400, &why),
    };
    let mut call = || match &who.token {
        Some(token) => engine.with_through(Some("api"), |engine| engine.call_with_token(token, name, &args)),
        None => engine.call(&who.actor, name, &args),
    };
    // Replaying an agent runs its model once for each case.
    let answered = if name == "run_agent_eval" { in_a_place(places, call) } else { call() };
    let status = if answered["error"] == "busy" { 429 } else { 200 };
    reply(request, status, &answered);
}

/// Live updates. An open stream holds no thread and no connection to the store.
fn events(engine: &mut Engine<'_>, request: Request, who: Who) {
    use sepia_engine::events::{Credential, open};
    let Some(hub) = engine.events.clone() else { return reply(request, 404, &no_route()) };
    let credential = match (who.token, who.login) {
        (Some(token), _) => Credential::Token(token),
        (None, login) => Credential::Login(login.unwrap_or_default()),
    };
    let over_https = OVER_HTTPS.with(std::cell::Cell::get);
    let stream = match open(engine, &hub, &who.actor, credential) {
        Ok(stream) => stream,
        Err((status, refusal)) => return reply(request, status, &refusal),
    };
    if !request.is_http11_or_newer() {
        stream.cancel();
        return reply(request, 505, &json!({ "error": "old_http", "message": "Live updates need HTTP/1.1.", "fix": "Use a current browser, or a proxy that speaks HTTP/1.1 to Sepia." }));
    }
    request.respond_sse(stream, over_https);
}

/// The typed SDK, as a file to save. Asking for it is the `sdk` tool, through the guard and on the record.
fn sdk(engine: &mut Engine<'_>, actor: &Actor, request: Request, through: Option<&str>) {
    let lang = query_param(request.url(), "lang").unwrap_or_else(|| "ts".to_string());
    let made = engine.with_through(through, |engine| engine.call(actor, "sdk", &json!({ "lang": lang })));
    if let Some(code) = made["error"].as_str() {
        return reply(request, if code == "not_a_model_manager" { 403 } else { 400 }, &made);
    }
    let (file, source) = (made["file"].as_str().unwrap_or("sepia_client.txt"), made["source"].as_str().unwrap_or_default());
    let kind = if file.ends_with(".py") { "text/x-python; charset=utf-8" } else { "text/plain; charset=utf-8" };
    download(request, kind, file, source.as_bytes().to_vec());
}

/// The audit log as NDJSON: for whoever may manage, as themselves, and on the log itself.
fn audit_log(engine: &mut Engine<'_>, actor: &Actor, request: Request) {
    let param = |name: &str| query_param(request.url(), name);
    match sepia_engine::audit::export_of(engine, actor, param("from").as_deref(), param("to").as_deref(), param("actor").as_deref()) {
        Ok(lines) => download(request, "application/x-ndjson", "sepia-audit.ndjson", lines),
        Err(refused) => {
            let status = match refused["error"].as_str() {
                Some("not_a_manager") => 403,
                Some("bad_range") => 400,
                _ => 500,
            };
            reply(request, status, &refused);
        }
    }
}

/// Sepia's app for Teams, to upload in Teams admin: for whoever may manage, and on the record.
fn teams_app(engine: &mut Engine<'_>, actor: &Actor, request: Request) {
    let manager = sepia_engine::manager::may_manage(engine, actor);
    engine.log_helper(actor, "setups.teams_app", &json!({}), if manager { "ok" } else { "refused" });
    if !manager {
        return reply(request, 403, &json!({ "error": "not_a_manager", "message": "Setups are for people who may manage." }));
    }
    let param = |name: &str| query_param(request.url(), name).unwrap_or_default();
    match sepia_chat::setups::teams_app(&param("app_id"), &param("address")) {
        Ok(zipped) => download(request, "application/zip", "sepia-for-teams.zip", zipped),
        Err(why) => reply(request, 400, &json!({ "error": "refused", "message": why })),
    }
}

/// A sealing link's page: for a person who may manage sources, signed in to Sepia, never a token.
fn seal(engine: &mut Engine<'_>, actor: &Actor, mut request: Request, method: &Method, rest: &[&str], through: Option<&str>) {
    let (status, answered) = engine.with_through(through, |engine| match (method, rest) {
        (Method::Get, [link]) => sepia_engine::build::seal_view(engine, actor, link),
        (Method::Post, [link]) => match body_of(&mut request) {
            Ok(body) => sepia_engine::build::seal(engine, actor, link, &body),
            Err(why) => (400, why),
        },
        (Method::Post, [link, "cancel"]) => sepia_engine::build::cancel(engine, actor, link),
        _ => (404, no_route()),
    });
    reply(request, status, &answered);
}
