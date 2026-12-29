//! `/api/manager/`: what Build's screens show and do, for whoever may manage it.

use super::App;
use super::request::*;
use super::routes::signed_in_only;
use sepia_engine::{Actor, Engine, manager};
use serde_json::json;
use tiny_http::{Method, Request};

/// The changes that are a tool's call, which holds back what's a person's own itself, so a token may ask for them here.
const BY_TOOL: [&str; 8] = ["sources/peer", "apps/save", "apps/review", "apps/edit-views", "mail/dns", "mail/test", "mail/turn-on", "mail/shared"];

pub(super) fn route(engine: &mut Engine<'_>, app: &App, mut request: Request, method: &Method, rest: &str, actor: &Actor, through: Option<&str>) {
    if through.is_some() && *method == Method::Post && !BY_TOOL.contains(&rest) {
        engine.set_through(through);
        let refused = signed_in_only(engine, actor, &format!("manager/{rest}"), "Build is changed in Sepia, signed in, or with its tools, never here with a token.", "Do it in Build, or use a tool: `/tools/NAME`.");
        engine.set_through(None);
        return reply(request, 403, &refused);
    }
    let Some(worker) = &app.worker else {
        return reply(request, 404, &json!({ "error": "not_found", "message": "The manager isn't running here." }));
    };
    // Salesforce, Google and Microsoft send the browser back here once someone has signed in, and the page it
    // lands on says what came of it: the source's name, or what went wrong in Sepia's words. Never the code or
    // a token.
    if *method == Method::Get
        && let Some(system) = rest.strip_prefix("sources/").and_then(|r| r.strip_suffix("/callback")).filter(|s| sepia_engine::signing_in::is_system(s))
    {
        let query = request.url().split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
        let landing = sepia_engine::signing_in::finish(engine, actor, worker, system, &query);
        return reply_with(request, 302, &json!({}), vec![header("Location", &landing.location())]);
    }
    let body = if *method == Method::Post {
        match body_of(&mut request) {
            Ok(body) => body,
            Err(why) => return reply(request, 400, &why),
        }
    } else {
        json!({})
    };
    // A bearer token is a program working for its person, which the audit log says, and which can't do what's
    // only a person's own, such as publishing a change.
    engine.set_through(through);
    let answered = match (method, rest) {
        (Method::Get, "ontology") => manager::ontology(engine, actor, worker),
        (Method::Get, "pipeline") => manager::pipeline(engine, actor),
        (Method::Get, path) if path.starts_with("quarantine/") => manager::quarantined(engine, actor, path.trim_start_matches("quarantine/")),
        (Method::Post, "sync") => manager::sync(engine, actor, worker),
        (Method::Post, "schedule") => manager::set_schedule(engine, actor, &body),
        (Method::Post, "sources/check") => manager::check_source(engine, actor, worker, &body),
        (Method::Post, "sources/login") => sepia_engine::logins::give(engine, actor, worker, &body),
        (Method::Post, "sources/sign-in") => sepia_engine::signing_in::start(engine, actor, &body),
        // Build's operations go through their tools, as an AI's do, so they're checked and logged one way.
        (Method::Post, "sources/peer") => engine.call(actor, "pin_private_host", &json!({ "source": body["name"], "host": body["host"], "port": body["port"] })),
        (Method::Post, "onboardings") => manager::start_onboarding(engine, actor, worker, &body),
        (Method::Post, "watch") => manager::watch(engine, actor, worker, &body),
        // Build's Apps: every pack, and whether it's installed. Installing and uninstalling go through
        // `onboardings`, as changes to the model.
        (Method::Get, "apps") => engine.call(actor, "list_packs", &json!({})),
        // Apps a workspace writes: saving one, checked as an install, and changing an installed app's
        // tabs from its settings, as a change.
        (Method::Post, "apps/save") => engine.call(actor, "save_pack", &body),
        // A person reviews the writes to other systems a workspace's or an AI's app brings.
        (Method::Post, "apps/review") => engine.call(actor, "review_pack_writes", &json!({ "app": body["id"], "operations": body["operations"] })),
        (Method::Post, "apps/edit-views") => engine.call(actor, "edit_pack", &body),
        (Method::Get, path) if path.starts_with("apps/views/") => manager::app_views(engine, actor, path.trim_start_matches("apps/views/")),
        (Method::Get, path) if path.starts_with("onboardings/") => manager::onboarding(engine, actor, worker, path.trim_start_matches("onboardings/")),
        (Method::Post, path) if path.starts_with("onboardings/") && body["do"] == "publish" => engine.call(actor, "publish_change", &json!({ "change": path.trim_start_matches("onboardings/") })),
        (Method::Post, path) if path.starts_with("onboardings/") => manager::onboarding_step(engine, actor, worker, path.trim_start_matches("onboardings/"), &body),
        // Services Sepia runs beside itself: what's there, and turning one on, off or away, which only a
        // person on Sepia's screens does.
        (Method::Get, "managed") => sepia_engine::managed::overview(engine, actor),
        (Method::Post, path) if path.starts_with("managed/") => {
            let rest = path.trim_start_matches("managed/");
            match rest.split_once('/') {
                Some((kind, "change")) => sepia_engine::managed::change(engine, actor, kind, &body),
                Some((kind, "probe")) => sepia_engine::managed::probe(engine, actor, kind, &body),
                None => sepia_engine::managed::turn_on(engine, actor, rest, &body),
                _ => json!({ "error": "not_found", "message": "There's no such route." }),
            }
        }
        // Backups, for whoever may manage sources; anyone else is told there's nothing here.
        (Method::Get, "backups") => sepia_engine::backups::overview(engine, actor),
        (Method::Post, "backups/key") => sepia_engine::backups::set_key(engine, actor, &body),
        (Method::Post, "backups/settings") => sepia_engine::backups::set(engine, actor, &body),
        (Method::Post, "backups/destinations") => sepia_engine::backups::destinations(engine, actor, &body),
        (Method::Post, "backups/run") => sepia_engine::backups::run_now(engine, actor, &body),
        (Method::Get, path) if path.starts_with("backups/checks/") => match path.trim_start_matches("backups/checks/").parse::<i64>() {
            Ok(id) => sepia_engine::backups::check_view(engine, actor, id),
            Err(_) => json!({ "error": "not_found", "message": "There's nothing here." }),
        },
        (Method::Post, path) if path.starts_with("backups/checks/") && path.ends_with("/dismiss") => {
            match path.trim_start_matches("backups/checks/").trim_end_matches("/dismiss").parse::<i64>() {
                Ok(id) => sepia_engine::backups::dismiss(engine, actor, id),
                Err(_) => json!({ "error": "not_found", "message": "There's nothing here." }),
            }
        }
        // Mail on this server, through Build's tools. How mail goes out takes a relay's key, which no
        // tool takes, so it's its own step: the key is checked, sealed and never kept anywhere else.
        (Method::Get, "mail") => engine.call(actor, "mail_server_status", &json!({})),
        (Method::Post, "mail/dns") => engine.call(actor, "check_mail_dns", &json!({})),
        (Method::Post, "mail/test") => engine.call(actor, "test_mail_server", &json!({})),
        (Method::Post, "mail/turn-on") => engine.call(actor, "turn_on_mail_server", &json!({ "domain": body["domain"], "ip": body["ip"], "from": body["from"] })),
        (Method::Post, "mail/shared") => engine.call(actor, "set_shared_mailbox", &json!({ "address": body["address"], "level": body["level"], "roles": body["roles"] })),
        (Method::Post, "mail/sending") => sepia_engine::managed::mail::set_sending(engine, actor, &body),
        _ => json!({ "error": "not_found", "message": "There's no such route." }),
    };
    engine.set_through(None);
    let status = match answered["error"].as_str() {
        Some("not_found") => 404,
        Some("not_a_data_manager" | "not_an_app_manager" | "not_a_model_manager" | "people_only" | "signed_in_person_only") => 403,
        _ => 200,
    };
    reply(request, status, &answered);
}
